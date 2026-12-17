use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::Path;
use std::time::Instant;

use tbpx::clean::{CellCleaner, NullCleaner, WhitespaceCleaner, WidthCleaner};
use tbpx::ingest::{CsvOptions, CsvReader, XlsxOptions, XlsxWorkbook};
use tbpx::ir::{ParseOutcome, RawRow, RowStream, TypedValue, ValueType};
use tbpx::parse::{
    parse_as, BoolParseOptions, DateParseOptions, NumberParseOptions, ParseConfig,
};
use tbpx::structure::{
    align_row_width, detect_header_row, flatten_multi_headers, is_empty_row,
    normalize_header_names, ForwardFiller, HeaderNormOptions, LookaheadWindow, SummaryRowDetector,
    WidthAlignMode,
};

use crate::constraints::CompiledConstraints;
use crate::error::EngineError;
use crate::inspect::resolve_input_format;
use crate::report::{
    CellViolation, ColumnExecutionStats, ExecutionReport, QuarantineRecord, SampleCellError,
};
use crate::spec::{ErrorPolicy, InputFormat, Spec, SpecValueType, SPEC_SCHEMA_VERSION};

const MAX_SAMPLE_ERRORS_PER_COL: usize = 5;

/// Output sink receiving cleaned and validated [`TypedValue`] rows.
pub trait RowSink {
    fn write_row(&mut self, values: &[TypedValue]) -> Result<(), EngineError>;
    fn finish(&mut self) -> Result<(), EngineError>;
}

/// No-op sink used during `dry-run`.
#[derive(Debug, Default)]
pub struct NoopRowSink;

impl RowSink for NoopRowSink {
    fn write_row(&mut self, _values: &[TypedValue]) -> Result<(), EngineError> {
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
}

/// Sink receiving quarantined (dead-letter) rows.
pub trait QuarantineSink {
    fn write_record(&mut self, record: &QuarantineRecord) -> Result<(), EngineError>;
    fn finish(&mut self) -> Result<(), EngineError>;
}

/// No-op quarantine sink used when no quarantine file is configured.
#[derive(Debug, Default)]
pub struct NoopQuarantineSink;

impl QuarantineSink for NoopQuarantineSink {
    fn write_record(&mut self, _record: &QuarantineRecord) -> Result<(), EngineError> {
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EngineError> {
        Ok(())
    }
}

/// JSONL writer emitting one [`QuarantineRecord`] per line.
pub struct JsonlQuarantineWriter<W: Write> {
    writer: BufWriter<W>,
}

impl<W: Write> JsonlQuarantineWriter<W> {
    pub fn new(inner: W) -> Self {
        Self {
            writer: BufWriter::new(inner),
        }
    }
}

impl<W: Write> QuarantineSink for JsonlQuarantineWriter<W> {
    fn write_record(&mut self, record: &QuarantineRecord) -> Result<(), EngineError> {
        serde_json::to_writer(&mut self.writer, record)?;
        self.writer.write_all(b"\n")?;
        Ok(())
    }

    fn finish(&mut self) -> Result<(), EngineError> {
        self.writer.flush()?;
        Ok(())
    }
}

#[derive(Debug, Clone)]
pub struct CompiledColumn {
    pub name: String,
    pub target_type: SpecValueType,
    pub decimal_scale: u8,
    pub constraints: CompiledConstraints,
    pub on_error: ErrorPolicy,
}

/// Pre-compiled, validated representation of a [`Spec`] ready for constant-memory streaming.
#[derive(Debug, Clone)]
pub struct CompiledSpec {
    pub spec: Spec,
    pub columns: Vec<CompiledColumn>,
    pub parse_config: ParseConfig,
    pub summary_detector: SummaryRowDetector,
}

impl CompiledSpec {
    /// Validate and compile a [`Spec`]. Fails fast on invalid regexes, bounds, or schema version.
    pub fn compile(spec: &Spec) -> Result<Self, EngineError> {
        if spec.schema_version != SPEC_SCHEMA_VERSION {
            return Err(EngineError::InvalidSpec(format!(
                "unsupported schema_version {:?} (expected {:?})",
                spec.schema_version, SPEC_SCHEMA_VERSION
            )));
        }
        if spec.structure.header_row_count == 0 {
            return Err(EngineError::InvalidSpec(
                "structure.header_row_count must be >= 1".to_owned(),
            ));
        }
        if spec.output.batch_size == 0 {
            return Err(EngineError::InvalidSpec(
                "output.batch_size must be >= 1".to_owned(),
            ));
        }
        if let Some(rate) = spec.quality_gate.max_error_rate
            && !(0.0..=1.0).contains(&rate)
        {
            return Err(EngineError::InvalidSpec(format!(
                "quality_gate.max_error_rate must be within 0.0..=1.0, got {rate}"
            )));
        }

        let mut columns = Vec::with_capacity(spec.columns.len());
        for col in &spec.columns {
            let constraints = CompiledConstraints::compile(&col.name, &col.constraints)?;
            columns.push(CompiledColumn {
                name: col.name.clone(),
                target_type: col.target_type,
                decimal_scale: col.decimal_scale.unwrap_or(6),
                constraints,
                on_error: col.on_error.unwrap_or(spec.on_error),
            });
        }

        let null_cleaner =
            NullCleaner::commercial().with_extra_tokens(spec.parse.extra_null_tokens.clone());
        let number = NumberParseOptions::commercial()
            .with_extra_currency_prefixes(spec.parse.extra_currency_prefixes.clone())
            .with_extra_currency_suffixes(spec.parse.extra_currency_suffixes.clone())
            .with_extra_units(spec.parse.extra_units.clone());
        let mut date = DateParseOptions::commercial();
        date.allow_roc = spec.parse.allow_roc_dates;
        let bool_opts = BoolParseOptions::commercial()
            .with_extra_true(spec.parse.extra_true_tokens.clone())
            .with_extra_false(spec.parse.extra_false_tokens.clone());

        let parse_config = ParseConfig {
            null_cleaner,
            number,
            date,
            bool_opts,
        };

        let summary_detector = SummaryRowDetector::default()
            .with_extra_keywords(spec.structure.extra_summary_keywords.clone());

        Ok(Self {
            spec: spec.clone(),
            columns,
            parse_config,
            summary_detector,
        })
    }
}

/// Execute a compiled [`Spec`] over any [`RowStream`] into `sink` and `quarantine`.
pub fn execute_stream<S, O, Q>(
    stream: S,
    compiled: &CompiledSpec,
    row_limit: Option<u64>,
    dry_run: bool,
    sink: &mut O,
    quarantine: &mut Q,
) -> Result<ExecutionReport, EngineError>
where
    S: RowStream,
    S::Error: Into<EngineError>,
    O: RowSink,
    Q: QuarantineSink,
{
    let start = Instant::now();
    let st = &compiled.spec.structure;

    let lookahead_cap = st
        .header_row
        .unwrap_or(0)
        .saturating_add(st.header_row_count)
        .saturating_add(32)
        .max(64);
    let mut window = LookaheadWindow::fill(stream, lookahead_cap).map_err(Into::into)?;

    // Locate header row(s) and skip preamble + headers
    let header_offset = match st.header_row {
        Some(h) => Some(h),
        None => detect_header_row(window.peek_rows()).map(|c| c.row_offset),
    };

    let active_columns: Vec<CompiledColumn> = if !compiled.columns.is_empty() {
        if let Some(off) = header_offset {
            window
                .skip_rows(off + st.header_row_count)
                .map_err(Into::into)?;
        }
        compiled.columns.clone()
    } else if let Some(off) = header_offset {
        let peek = window.peek_rows();
        let end = (off + st.header_row_count).min(peek.len());
        let header_refs: Vec<&RawRow> = peek[off..end].iter().collect();
        let flat = flatten_multi_headers(&header_refs, &st.multi_header_sep);
        let names = normalize_header_names(&flat, &HeaderNormOptions::default());
        window
            .skip_rows(off + st.header_row_count)
            .map_err(Into::into)?;

        names
            .into_iter()
            .map(|name| CompiledColumn {
                name,
                target_type: SpecValueType::Text,
                decimal_scale: 6,
                constraints: CompiledConstraints::compile("", &Default::default())
                    .expect("default constraints always valid"),
                on_error: compiled.spec.on_error,
            })
            .collect()
    } else {
        Vec::new()
    };

    let col_stats: Vec<ColumnExecutionStats> = active_columns
        .iter()
        .map(|c| ColumnExecutionStats::new(c.name.clone(), c.target_type))
        .collect();
    let mut report = ExecutionReport::new(dry_run, col_stats);

    let ws_cleaner = WhitespaceCleaner::default();
    let width_cleaner = WidthCleaner::default();
    let mut ffill = if st.ffill_columns.is_empty() {
        None
    } else {
        Some(ForwardFiller::new(st.ffill_columns.iter().copied()))
    };

    let target_width = active_columns.len();
    let mut row = RawRow::default();
    let mut typed_row: Vec<TypedValue> = Vec::with_capacity(target_width);
    let mut violations: Vec<CellViolation> = Vec::new();
    let mut processed_body_rows: u64 = 0;

    while window.read_row_into(&mut row).map_err(Into::into)? {
        report.rows_read += 1;

        if st.skip_empty_rows && is_empty_row(&row) {
            report.rows_skipped_empty += 1;
            continue;
        }
        if st.skip_summary_rows && compiled.summary_detector.is_summary_row(&row) {
            report.rows_skipped_summary += 1;
            continue;
        }

        if let Some(limit) = row_limit
            && processed_body_rows >= limit
        {
            break;
        }
        processed_body_rows += 1;

        if st.align_width && target_width > 0 {
            let align = align_row_width(&mut row, target_width, WidthAlignMode::PadAndTruncate);
            if align.was_ragged() {
                report.rows_ragged_aligned += 1;
            }
        }

        if let Some(ref mut filler) = ffill {
            filler.apply(&mut row);
        }

        typed_row.clear();
        violations.clear();
        let mut quarantine_this_row = false;

        for (col_idx, col) in active_columns.iter().enumerate() {
            let raw_str = row.get(col_idx).map(|c| c.as_str()).unwrap_or("");
            let stats = &mut report.columns[col_idx];

            // Track whether text needed whitespace/width cleanup
            if ws_cleaner.clean(raw_str).was_modified() || width_cleaner.clean(raw_str).was_modified()
            {
                stats.cleaned_count += 1;
            }

            let target: ValueType = col.target_type.into();
            let parsed = parse_as(raw_str, target, &compiled.parse_config);

            let value = match parsed {
                ParseOutcome::Parsed(v) => v,
                ParseOutcome::Null => TypedValue::Null,
                ParseOutcome::Failed { raw, reason } => {
                    stats.parse_error_count += 1;
                    let kind = format!("parse:{reason}");
                    let msg = format!("failed to parse as {:?}: {reason}", col.target_type);
                    stats.record_sample(
                        MAX_SAMPLE_ERRORS_PER_COL,
                        SampleCellError {
                            row_index: row.row_index,
                            raw: raw.clone(),
                            kind: kind.clone(),
                            message: msg.clone(),
                        },
                    );
                    match col.on_error {
                        ErrorPolicy::Nullify => TypedValue::Null,
                        ErrorPolicy::KeepRaw => TypedValue::Text(raw),
                        ErrorPolicy::QuarantineRow => {
                            quarantine_this_row = true;
                            violations.push(CellViolation {
                                col_index: col_idx,
                                col_name: col.name.clone(),
                                raw,
                                kind,
                                message: msg,
                            });
                            TypedValue::Null
                        }
                        ErrorPolicy::Abort => {
                            return Err(EngineError::QualityGateFailed {
                                message: format!("column {:?} {msg}", col.name),
                                row_index: Some(row.row_index),
                            });
                        }
                    }
                }
            };

            // Validate constraints if this cell didn't already trigger quarantine on parse failure
            let final_value = if !quarantine_this_row {
                match col.constraints.validate(&value) {
                    Ok(()) => value,
                    Err(v) => {
                        stats.constraint_violation_count += 1;
                        let kind = format!("constraint:{}", v.kind.as_str());
                        stats.record_sample(
                            MAX_SAMPLE_ERRORS_PER_COL,
                            SampleCellError {
                                row_index: row.row_index,
                                raw: raw_str.to_owned(),
                                kind: kind.clone(),
                                message: v.message.clone(),
                            },
                        );
                        match col.on_error {
                            ErrorPolicy::Nullify => TypedValue::Null,
                            ErrorPolicy::KeepRaw => TypedValue::Text(raw_str.to_owned()),
                            ErrorPolicy::QuarantineRow => {
                                quarantine_this_row = true;
                                violations.push(CellViolation {
                                    col_index: col_idx,
                                    col_name: col.name.clone(),
                                    raw: raw_str.to_owned(),
                                    kind,
                                    message: v.message,
                                });
                                TypedValue::Null
                            }
                            ErrorPolicy::Abort => {
                                return Err(EngineError::QualityGateFailed {
                                    message: format!("column {:?} {}", col.name, v.message),
                                    row_index: Some(row.row_index),
                                });
                            }
                        }
                    }
                }
            } else {
                value
            };

            if final_value.is_null() {
                stats.null_count += 1;
            } else {
                stats.non_null_count += 1;
            }
            typed_row.push(final_value);
        }

        if quarantine_this_row {
            report.rows_quarantined += 1;
            let rec = QuarantineRecord {
                row_index: row.row_index,
                raw_cells: row.cells.iter().map(|c| c.as_str().to_owned()).collect(),
                violations: std::mem::take(&mut violations),
            };
            quarantine.write_record(&rec)?;

            if let Some(max_q) = compiled.spec.quality_gate.max_quarantined_rows
                && report.rows_quarantined > max_q
            {
                return Err(EngineError::QualityGateFailed {
                    message: format!(
                        "quarantined rows ({}) exceeded max_quarantined_rows ({max_q})",
                        report.rows_quarantined
                    ),
                    row_index: Some(row.row_index),
                });
            }
        } else {
            report.rows_emitted += 1;
            sink.write_row(&typed_row)?;
        }
    }

    sink.finish()?;
    quarantine.finish()?;

    let denom = report.rows_emitted + report.rows_quarantined;
    report.error_rate = if denom > 0 {
        report.rows_quarantined as f64 / denom as f64
    } else {
        0.0
    };
    report.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;

    if let Some(max_rate) = compiled.spec.quality_gate.max_error_rate
        && report.error_rate > max_rate
    {
        return Err(EngineError::QualityGateFailed {
            message: format!(
                "error_rate ({:.4}) exceeded max_error_rate ({max_rate:.4})",
                report.error_rate
            ),
            row_index: None,
        });
    }

    Ok(report)
}

/// Run a `dry-run` against a CSV or `.xlsx` file without writing cleaned output files.
pub fn dry_run_file(
    path: &Path,
    spec: &Spec,
    row_limit: Option<u64>,
) -> Result<ExecutionReport, EngineError> {
    let compiled = CompiledSpec::compile(spec)?;
    let mut sink = NoopRowSink;
    let mut quarantine = NoopQuarantineSink;
    execute_file_with_sinks(path, &compiled, row_limit, true, &mut sink, &mut quarantine)
}

/// Execute a compiled [`Spec`] against a file path, routing output to caller-provided sinks.
pub fn execute_file_with_sinks<O: RowSink, Q: QuarantineSink>(
    path: &Path,
    compiled: &CompiledSpec,
    row_limit: Option<u64>,
    dry_run: bool,
    sink: &mut O,
    quarantine: &mut Q,
) -> Result<ExecutionReport, EngineError> {
    let fmt = resolve_input_format(path, compiled.spec.input.format);
    match fmt {
        InputFormat::Xlsx => {
            let file = File::open(path)?;
            let mut wb = XlsxWorkbook::open(file)?;
            let xlsx_opts = XlsxOptions {
                expand_merged_cells: compiled.spec.input.expand_merged_cells,
                format_serial_dates: compiled.spec.input.format_serial_dates,
                emit_empty_rows: true,
            };
            let sheet = match &compiled.spec.input.sheet {
                Some(name) => wb.open_sheet_by_name(name, xlsx_opts)?,
                None => wb.open_sheet_by_index(0, xlsx_opts)?,
            };
            execute_stream(sheet, compiled, row_limit, dry_run, sink, quarantine)
        }
        InputFormat::Csv | InputFormat::Auto => {
            let file = File::open(path)?;
            let mut csv_opts = CsvOptions::default();
            if let Some(d) = compiled.spec.input.delimiter {
                if !d.is_ascii() {
                    return Err(EngineError::InvalidSpec(format!(
                        "CSV delimiter must be a single ASCII byte, got {d:?}"
                    )));
                }
                csv_opts.delimiter = Some(d as u8);
            }
            let reader = CsvReader::from_reader_auto_encoding(file, csv_opts)?;
            execute_stream(reader, compiled, row_limit, dry_run, sink, quarantine)
        }
    }
}
