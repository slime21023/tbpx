use std::fs::File;
use std::io::Read;
use std::path::Path;

use serde::{Deserialize, Serialize};
use tbpx::ingest::{CsvOptions, CsvReader, XlsxOptions, XlsxWorkbook};
use tbpx::ir::{RawRow, RowStream};
use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfile, TableProfiler};
use tbpx::structure::{
    align_row_width, detect_header_row, is_empty_row, normalize_header_names,
    rank_header_candidates, HeaderCandidate, HeaderNormOptions, LookaheadWindow,
    SummaryRowDetector, WidthAlignMode,
};

use crate::error::EngineError;
use crate::spec::{
    ColumnSpec, InputFormat, InputSpec, OutputFormat, OutputSpec, Spec, SpecValueType,
    StructureSpec,
};

/// Options controlling [`inspect_file`].
#[derive(Debug, Clone)]
pub struct InspectOptions {
    pub sheet: Option<String>,
    pub sample_rows: usize,
    pub lookahead_rows: usize,
    /// Optional cap on body rows profiled (`None` = scan entire file).
    pub max_rows: Option<u64>,
    /// When `true`, uses [`ProfilerOptions::fast_type_inference`] for maximum GB-scale speed.
    pub fast: bool,
}

impl Default for InspectOptions {
    fn default() -> Self {
        Self {
            sheet: None,
            sample_rows: 5,
            lookahead_rows: 64,
            max_rows: None,
            fast: false,
        }
    }
}

/// Bounded, Agent-friendly inspection summary of a CSV or `.xlsx` file.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct InspectResult {
    pub format: String,
    pub encoding: Option<String>,
    pub had_bom: Option<bool>,
    pub delimiter: Option<String>,
    pub sheet_names: Vec<String>,
    pub active_sheet: Option<String>,
    pub header_candidates: Vec<HeaderCandidate>,
    pub suggested_header_row: Option<usize>,
    pub suggested_headers: Vec<String>,
    pub sample_rows: Vec<Vec<String>>,
    pub profile: TableProfile,
}

/// Detect format from extension or explicit [`InputFormat`].
pub(crate) fn resolve_input_format(path: &Path, explicit: InputFormat) -> InputFormat {
    if explicit != InputFormat::Auto {
        return explicit;
    }
    match path
        .extension()
        .and_then(|s| s.to_str())
        .map(|s| s.to_ascii_lowercase())
        .as_deref()
    {
        Some("xlsx") => InputFormat::Xlsx,
        _ => InputFormat::Csv,
    }
}

/// Inspect a CSV or `.xlsx` file in bounded memory and produce an [`InspectResult`].
pub fn inspect_file(path: &Path, opts: &InspectOptions) -> Result<InspectResult, EngineError> {
    let format = resolve_input_format(path, InputFormat::Auto);
    match format {
        InputFormat::Xlsx => inspect_xlsx(path, opts),
        InputFormat::Csv | InputFormat::Auto => inspect_csv(path, opts),
    }
}

fn inspect_csv(path: &Path, opts: &InspectOptions) -> Result<InspectResult, EngineError> {
    let file = File::open(path)?;
    inspect_csv_reader(file, opts)
}

/// Inspect any CSV `Read` stream (useful for both files and unit tests).
pub fn inspect_csv_reader<R: Read>(
    reader: R,
    opts: &InspectOptions,
) -> Result<InspectResult, EngineError> {
    let csv = CsvReader::from_reader_auto_encoding(reader, CsvOptions::default())?;
    let det = csv.detected_encoding();
    let delim = (csv.delimiter() as char).to_string();
    let mut res = inspect_stream(csv, opts)?;
    res.format = "csv".to_owned();
    res.encoding = Some(det.encoding.name().to_owned());
    res.had_bom = Some(det.had_bom());
    res.delimiter = Some(delim);
    Ok(res)
}

fn inspect_xlsx(path: &Path, opts: &InspectOptions) -> Result<InspectResult, EngineError> {
    let file = File::open(path)?;
    let mut wb = XlsxWorkbook::open(file)?;
    let sheet_names: Vec<String> = wb.sheet_names().into_iter().map(str::to_owned).collect();
    let active_sheet = match &opts.sheet {
        Some(name) => name.clone(),
        None => sheet_names.first().cloned().unwrap_or_default(),
    };

    let sheet = match &opts.sheet {
        Some(name) => wb.open_sheet_by_name(name, XlsxOptions::default())?,
        None => wb.open_sheet_by_index(0, XlsxOptions::default())?,
    };

    let mut res = inspect_stream(sheet, opts)?;
    res.format = "xlsx".to_owned();
    res.sheet_names = sheet_names;
    res.active_sheet = Some(active_sheet);
    Ok(res)
}

fn inspect_stream<S>(stream: S, opts: &InspectOptions) -> Result<InspectResult, EngineError>
where
    S: RowStream,
    S::Error: Into<EngineError>,
{
    let mut window = LookaheadWindow::fill(stream, opts.lookahead_rows.max(16))
        .map_err(Into::into)?;

    let mut header_candidates = rank_header_candidates(window.peek_rows());
    header_candidates.truncate(5); // Bounded for Agent context windows

    let best_header = detect_header_row(window.peek_rows());
    let (suggested_header_row, suggested_headers) = match best_header {
        Some(cand) => {
            let raw: Vec<String> = window.peek_rows()[cand.row_offset]
                .cells
                .iter()
                .map(|c| c.as_str().to_owned())
                .collect();
            let norm = normalize_header_names(&raw, &HeaderNormOptions::default());
            window
                .skip_rows(cand.row_offset + 1)
                .map_err(Into::into)?;
            (Some(cand.row_index as usize), norm)
        }
        None => (None, Vec::new()),
    };

    let prof_opts = if opts.fast {
        ProfilerOptions::fast_type_inference()
    } else {
        ProfilerOptions::default()
    };

    let mut profiler = if suggested_headers.is_empty() {
        TableProfiler::new(prof_opts)
    } else {
        TableProfiler::with_headers(suggested_headers.clone(), prof_opts)
    };

    let summary_det = SummaryRowDetector::default();
    let target_width = suggested_headers.len();
    let mut sample_rows = Vec::with_capacity(opts.sample_rows);
    let mut row = RawRow::default();
    let mut profiled_rows = 0u64;

    while window.read_row_into(&mut row).map_err(Into::into)? {
        if is_empty_row(&row) || summary_det.is_summary_row(&row) {
            continue;
        }
        if let Some(limit) = opts.max_rows
            && profiled_rows >= limit
        {
            break;
        }
        profiled_rows += 1;

        if target_width > 0 {
            align_row_width(&mut row, target_width, WidthAlignMode::PadAndTruncate);
        }
        if sample_rows.len() < opts.sample_rows {
            sample_rows.push(
                row.cells
                    .iter()
                    .map(|c| c.as_str().to_owned())
                    .collect(),
            );
        }
        profiler.feed_row(&row);
    }

    let profile = profiler.finish();

    Ok(InspectResult {
        format: "unknown".to_owned(),
        encoding: None,
        had_bom: None,
        delimiter: None,
        sheet_names: Vec::new(),
        active_sheet: None,
        header_candidates,
        suggested_header_row,
        suggested_headers,
        sample_rows,
        profile,
    })
}

/// Synthesize an editable draft [`Spec`] from an [`InspectResult`].
pub fn plan_from_inspect(inspect: &InspectResult, output_format: OutputFormat) -> Spec {
    let input_format = match inspect.format.as_str() {
        "xlsx" => InputFormat::Xlsx,
        "csv" => InputFormat::Csv,
        _ => InputFormat::Auto,
    };

    let delimiter = inspect
        .delimiter
        .as_deref()
        .and_then(|d| d.chars().next());

    let columns: Vec<ColumnSpec> = inspect
        .profile
        .columns
        .iter()
        .enumerate()
        .map(|(i, col)| {
            let name = col
                .name
                .clone()
                .unwrap_or_else(|| format!("col_{}", i + 1));
            let mut target_type = SpecValueType::from(col.inference.inferred_type);

            if col.non_null_count > 0 {
                let total = col.non_null_count as f64;
                let date_ratio = col.type_hits.date_hits as f64 / total;
                let roc_ratio = col.dirt.roc_dates as f64 / total;

                // Promote compact 7/8-digit ROC or ISO date columns (e.g. `1151217`) from Int -> Date
                if target_type == SpecValueType::Int
                    && date_ratio >= 0.95
                    && (roc_ratio >= 0.95 || looks_like_date_col_name(&name))
                {
                    target_type = SpecValueType::Date;
                }

                // Protect identifier/code columns with leading zeros (e.g. `"0050"`, tax IDs, zip codes)
                if matches!(target_type, SpecValueType::Int | SpecValueType::Decimal)
                    && (col.dirt.leading_zero_ints > 0 || looks_like_code_col_name(&name))
                {
                    target_type = SpecValueType::Text;
                }
            }

            let decimal_scale = if target_type == SpecValueType::Decimal {
                Some(6)
            } else {
                None
            };
            ColumnSpec {
                name,
                target_type,
                decimal_scale,
                ..ColumnSpec::default()
            }
        })
        .collect();

    Spec {
        input: InputSpec {
            format: input_format,
            sheet: inspect.active_sheet.clone(),
            delimiter,
            ..InputSpec::default()
        },
        structure: StructureSpec {
            header_row: inspect.suggested_header_row,
            ..StructureSpec::default()
        },
        columns,
        output: OutputSpec {
            format: output_format,
            ..OutputSpec::default()
        },
        ..Spec::default()
    }
}

fn looks_like_date_col_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.contains("日期")
        || name.contains("年月日")
        || lower.contains("date")
        || lower == "day"
}

fn looks_like_code_col_name(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    name.contains("代號")
        || name.contains("代碼")
        || name.contains("編號")
        || name.contains("統編")
        || name.contains("電話")
        || name.contains("手機")
        || name.contains("郵遞區號")
        || lower.contains("code")
        || lower.contains("zip")
        || lower.contains("phone")
        || lower.contains("sku")
        || lower == "id"
        || lower.ends_with("_id")
}
