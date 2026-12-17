//! # `tbpx-engine` — Declarative Tabular Preprocessing Engine
//!
//! Built on top of [`tbpx`], providing:
//! - Declarative JSON [`Spec`] with self-describing JSON Schema ([`Spec::json_schema`])
//! - Bounded-memory file inspection ([`inspect_file`]) and draft spec synthesis ([`plan_from_inspect`])
//! - Pre-compiled per-column constraint validation (`not_null`, `min`/`max`, `min_len`/`max_len`, `regex`, `allowed_values`)
//! - Streaming execution with per-column error policies (`nullify`, `keep_raw`, `quarantine_row`, `abort`),
//!   JSONL quarantine dead-letter output, quality gates, and structured [`ExecutionReport`]

pub mod constraints;
pub mod error;
pub mod executor;
pub mod inspect;
pub mod report;
pub mod spec;
pub mod writer;

pub use constraints::{CompiledConstraints, ConstraintViolation, ViolationKind};
pub use error::EngineError;
pub use executor::{
    dry_run_file, execute_file_with_sinks, execute_stream, CompiledColumn, CompiledSpec,
    JsonlQuarantineWriter, NoopQuarantineSink, NoopRowSink, QuarantineSink, RowSink,
};
pub use inspect::{inspect_csv_reader, inspect_file, plan_from_inspect, InspectOptions, InspectResult};
pub use report::{
    CellViolation, ColumnExecutionStats, ExecutionReport, QuarantineRecord, SampleCellError,
};
pub use spec::{
    ColumnConstraints, ColumnSpec, ErrorPolicy, InputFormat, InputSpec, OutputFormat, OutputSpec,
    ParseSpec, QualityGateSpec, Spec, SpecValueType, StructureSpec, SPEC_SCHEMA_VERSION,
};
pub use writer::{run_file, CsvRowSink, JsonlRowSink, ParquetRowSink};
pub use tbpx;
