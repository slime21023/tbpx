pub mod csv_writer;
pub mod jsonl_writer;
pub mod parquet_writer;

use std::fs::File;
use std::io::Write;
use std::path::Path;

pub use csv_writer::CsvRowSink;
pub use jsonl_writer::JsonlRowSink;
pub use parquet_writer::ParquetRowSink;

use crate::error::EngineError;
use crate::executor::{
    execute_file_with_sinks, CompiledSpec, JsonlQuarantineWriter, NoopQuarantineSink,
    QuarantineSink, RowSink,
};
use crate::report::ExecutionReport;
use crate::spec::{OutputFormat, Spec};

/// Execute a [`Spec`] against `input_path`, streaming cleaned rows to `output_path`
/// (CSV, JSONL, or Parquet), optionally writing quarantined rows to `quarantine_path`
/// and the JSON [`ExecutionReport`] to `report_path`.
pub fn run_file(
    input_path: &Path,
    spec: &Spec,
    output_path: &Path,
    quarantine_path: Option<&Path>,
    report_path: Option<&Path>,
) -> Result<ExecutionReport, EngineError> {
    let compiled = CompiledSpec::compile(spec)?;
    let headers: Vec<String> = compiled.columns.iter().map(|c| c.name.clone()).collect();

    let out_file = File::create(output_path)?;
    let mut row_sink: Box<dyn RowSink> = match compiled.spec.output.format {
        OutputFormat::Csv => Box::new(CsvRowSink::new(out_file, &headers)?),
        OutputFormat::Jsonl => Box::new(JsonlRowSink::new(out_file, headers)),
        OutputFormat::Parquet => Box::new(ParquetRowSink::new(
            out_file,
            &compiled.columns,
            compiled.spec.output.batch_size,
        )?),
    };

    let mut q_sink: Box<dyn QuarantineSink> = match quarantine_path {
        Some(qp) => Box::new(JsonlQuarantineWriter::new(File::create(qp)?)),
        None => Box::new(NoopQuarantineSink),
    };

    // Bridge `Box<dyn RowSink>` / `Box<dyn QuarantineSink>` to generic `execute_file_with_sinks`
    struct DynRowSink<'a>(&'a mut dyn RowSink);
    impl RowSink for DynRowSink<'_> {
        fn write_row(&mut self, values: &[tbpx::ir::TypedValue]) -> Result<(), EngineError> {
            self.0.write_row(values)
        }
        fn finish(&mut self) -> Result<(), EngineError> {
            self.0.finish()
        }
    }

    struct DynQuarantineSink<'a>(&'a mut dyn QuarantineSink);
    impl QuarantineSink for DynQuarantineSink<'_> {
        fn write_record(&mut self, record: &crate::report::QuarantineRecord) -> Result<(), EngineError> {
            self.0.write_record(record)
        }
        fn finish(&mut self) -> Result<(), EngineError> {
            self.0.finish()
        }
    }

    let report = execute_file_with_sinks(
        input_path,
        &compiled,
        None,
        false,
        &mut DynRowSink(row_sink.as_mut()),
        &mut DynQuarantineSink(q_sink.as_mut()),
    )?;

    if let Some(rp) = report_path {
        let mut rf = File::create(rp)?;
        let json = serde_json::to_string_pretty(&report)?;
        rf.write_all(json.as_bytes())?;
        rf.write_all(b"\n")?;
    }

    Ok(report)
}
