use serde::{Deserialize, Serialize};

use crate::spec::{SpecValueType, SPEC_SCHEMA_VERSION};

/// Detailed violation or parse failure recorded on a single cell.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CellViolation {
    pub col_index: usize,
    pub col_name: String,
    pub raw: String,
    pub kind: String,
    pub message: String,
}

/// One quarantined (dead-letter) row written as a JSONL line.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct QuarantineRecord {
    pub row_index: u64,
    pub raw_cells: Vec<String>,
    pub violations: Vec<CellViolation>,
}

/// Bounded error sample included inside [`ColumnExecutionStats`] for Agent diagnostics.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SampleCellError {
    pub row_index: u64,
    pub raw: String,
    pub kind: String,
    pub message: String,
}

/// Per-column execution statistics aggregated during `dry-run` or `run`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnExecutionStats {
    pub name: String,
    pub target_type: SpecValueType,
    pub non_null_count: u64,
    pub null_count: u64,
    pub cleaned_count: u64,
    pub parse_error_count: u64,
    pub constraint_violation_count: u64,
    pub sample_errors: Vec<SampleCellError>,
}

impl ColumnExecutionStats {
    pub fn new(name: String, target_type: SpecValueType) -> Self {
        Self {
            name,
            target_type,
            non_null_count: 0,
            null_count: 0,
            cleaned_count: 0,
            parse_error_count: 0,
            constraint_violation_count: 0,
            sample_errors: Vec::new(),
        }
    }

    pub fn record_sample(&mut self, max_samples: usize, sample: SampleCellError) {
        if self.sample_errors.len() < max_samples {
            self.sample_errors.push(sample);
        }
    }
}

/// Structured audit report emitted by `dry-run` and `run`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ExecutionReport {
    pub schema_version: String,
    pub dry_run: bool,
    pub rows_read: u64,
    pub rows_emitted: u64,
    pub rows_quarantined: u64,
    pub rows_skipped_empty: u64,
    pub rows_skipped_summary: u64,
    pub rows_ragged_aligned: u64,
    pub error_rate: f64,
    pub elapsed_ms: f64,
    pub columns: Vec<ColumnExecutionStats>,
}

impl ExecutionReport {
    pub fn new(dry_run: bool, columns: Vec<ColumnExecutionStats>) -> Self {
        Self {
            schema_version: SPEC_SCHEMA_VERSION.to_owned(),
            dry_run,
            rows_read: 0,
            rows_emitted: 0,
            rows_quarantined: 0,
            rows_skipped_empty: 0,
            rows_skipped_summary: 0,
            rows_ragged_aligned: 0,
            error_rate: 0.0,
            elapsed_ms: 0.0,
            columns,
        }
    }
}
