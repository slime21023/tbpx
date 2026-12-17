use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use tbpx::ir::ValueType;

/// Current specification schema version.
pub const SPEC_SCHEMA_VERSION: &str = "1";

/// Input file format selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum InputFormat {
    #[default]
    Auto,
    Csv,
    Xlsx,
}

/// Output file format selection.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum OutputFormat {
    #[default]
    Csv,
    Jsonl,
    Parquet,
}

/// Schema-serializable logical column value type.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum SpecValueType {
    Null,
    Bool,
    Int,
    Float,
    Decimal,
    Date,
    DateTime,
    #[default]
    Text,
}

impl From<ValueType> for SpecValueType {
    fn from(v: ValueType) -> Self {
        match v {
            ValueType::Null => Self::Null,
            ValueType::Bool => Self::Bool,
            ValueType::Int => Self::Int,
            ValueType::Float => Self::Float,
            ValueType::Decimal => Self::Decimal,
            ValueType::Date => Self::Date,
            ValueType::DateTime => Self::DateTime,
            ValueType::Text => Self::Text,
        }
    }
}

impl From<SpecValueType> for ValueType {
    fn from(v: SpecValueType) -> Self {
        match v {
            SpecValueType::Null => Self::Null,
            SpecValueType::Bool => Self::Bool,
            SpecValueType::Int => Self::Int,
            SpecValueType::Float => Self::Float,
            SpecValueType::Decimal => Self::Decimal,
            SpecValueType::Date => Self::Date,
            SpecValueType::DateTime => Self::DateTime,
            SpecValueType::Text => Self::Text,
        }
    }
}

/// Action taken when a cell fails parsing or violates a constraint.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ErrorPolicy {
    /// Replace the failing cell with `Null` and emit the row.
    Nullify,
    /// Keep the raw text as `TypedValue::Text` and emit the row.
    KeepRaw,
    /// Divert the entire row to the quarantine sink (default).
    #[default]
    QuarantineRow,
    /// Immediately abort execution with a quality-gate error.
    Abort,
}

/// Input ingestion settings.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct InputSpec {
    pub format: InputFormat,
    /// Worksheet name for `.xlsx` files (`None` = first sheet).
    pub sheet: Option<String>,
    /// Explicit single-byte CSV delimiter (`None` = auto-infer).
    pub delimiter: Option<char>,
    /// Expand merged cells in `.xlsx` files via two-pass scan.
    pub expand_merged_cells: bool,
    /// Format Excel numeric serial dates as ISO strings.
    pub format_serial_dates: bool,
}

impl Default for InputSpec {
    fn default() -> Self {
        Self {
            format: InputFormat::Auto,
            sheet: None,
            delimiter: None,
            expand_merged_cells: true,
            format_serial_dates: true,
        }
    }
}

/// Structural normalization settings.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct StructureSpec {
    /// 0-based header row index (`None` = auto-detect inside lookahead window).
    pub header_row: Option<usize>,
    /// Number of consecutive header rows to flatten (`1` = single header row).
    pub header_row_count: usize,
    /// Separator used when flattening multi-row headers.
    pub multi_header_sep: String,
    /// Skip empty / whitespace-only body rows.
    pub skip_empty_rows: bool,
    /// Skip commercial subtotal / total summary rows.
    pub skip_summary_rows: bool,
    /// Extra keywords identifying summary/subtotal rows.
    pub extra_summary_keywords: Vec<String>,
    /// Align ragged rows to the schema column count (pad/truncate).
    pub align_width: bool,
    /// 0-based column indices to apply vertical forward-fill (`ffill`).
    pub ffill_columns: Vec<usize>,
}

impl Default for StructureSpec {
    fn default() -> Self {
        Self {
            header_row: None,
            header_row_count: 1,
            multi_header_sep: "_".to_owned(),
            skip_empty_rows: true,
            skip_summary_rows: true,
            extra_summary_keywords: Vec::new(),
            align_width: true,
            ffill_columns: Vec::new(),
        }
    }
}

/// Built-in per-column constraint validation rules.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ColumnConstraints {
    /// Require the cell to be non-null after cleaning/parsing.
    pub not_null: bool,
    /// Inclusive lower bound for `Int`, `Float`, or `Decimal` values.
    pub min: Option<f64>,
    /// Inclusive upper bound for `Int`, `Float`, or `Decimal` values.
    pub max: Option<f64>,
    /// Minimum character length for `Text` values.
    pub min_len: Option<usize>,
    /// Maximum character length for `Text` values.
    pub max_len: Option<usize>,
    /// Regular expression pattern that `Text` values (or stringified values) must match.
    pub regex: Option<String>,
    /// Whitelist of allowed string values.
    pub allowed_values: Option<Vec<String>>,
}

/// Schema and validation specification for a single column.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ColumnSpec {
    pub name: String,
    pub target_type: SpecValueType,
    /// Fixed decimal scale hint for Parquet `Decimal128(38, scale)` output (default `6`).
    pub decimal_scale: Option<u8>,
    pub constraints: ColumnConstraints,
    /// Optional per-column override of the table-level `on_error` policy.
    pub on_error: Option<ErrorPolicy>,
}

impl Default for ColumnSpec {
    fn default() -> Self {
        Self {
            name: String::new(),
            target_type: SpecValueType::Text,
            decimal_scale: None,
            constraints: ColumnConstraints::default(),
            on_error: None,
        }
    }
}

/// Extensible parsing and nullification rules applied across the table.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct ParseSpec {
    pub extra_null_tokens: Vec<String>,
    pub extra_currency_prefixes: Vec<String>,
    pub extra_currency_suffixes: Vec<String>,
    /// Custom trailing unit multipliers, e.g. `[["K", 1000], ["仟元", 1000]]`.
    pub extra_units: Vec<(String, i64)>,
    pub extra_true_tokens: Vec<String>,
    pub extra_false_tokens: Vec<String>,
    pub allow_roc_dates: bool,
}

impl Default for ParseSpec {
    fn default() -> Self {
        Self {
            extra_null_tokens: Vec::new(),
            extra_currency_prefixes: Vec::new(),
            extra_currency_suffixes: Vec::new(),
            extra_units: Vec::new(),
            extra_true_tokens: Vec::new(),
            extra_false_tokens: Vec::new(),
            allow_roc_dates: true,
        }
    }
}

/// Output writer configuration.
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct OutputSpec {
    pub format: OutputFormat,
    /// Batch size for streaming Parquet RowGroups (default `16384`).
    pub batch_size: usize,
}

impl Default for OutputSpec {
    fn default() -> Self {
        Self {
            format: OutputFormat::Csv,
            batch_size: 16_384,
        }
    }
}

/// Data quality gate thresholds that fail the run (exit code 3) if exceeded.
#[derive(Debug, Clone, Default, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct QualityGateSpec {
    /// Maximum tolerated fraction of quarantined rows (`0.0..=1.0`).
    pub max_error_rate: Option<f64>,
    /// Maximum tolerated absolute count of quarantined rows.
    pub max_quarantined_rows: Option<u64>,
}

/// Top-level declarative preprocessing specification (`spec.json`).
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(default)]
pub struct Spec {
    pub schema_version: String,
    pub input: InputSpec,
    pub structure: StructureSpec,
    pub columns: Vec<ColumnSpec>,
    pub parse: ParseSpec,
    pub on_error: ErrorPolicy,
    pub output: OutputSpec,
    pub quality_gate: QualityGateSpec,
}

impl Default for Spec {
    fn default() -> Self {
        Self {
            schema_version: SPEC_SCHEMA_VERSION.to_owned(),
            input: InputSpec::default(),
            structure: StructureSpec::default(),
            columns: Vec::new(),
            parse: ParseSpec::default(),
            on_error: ErrorPolicy::QuarantineRow,
            output: OutputSpec::default(),
            quality_gate: QualityGateSpec::default(),
        }
    }
}

impl Spec {
    /// Generate the JSON Schema document for [`Spec`] (used by `tbpx schema`).
    pub fn json_schema() -> serde_json::Value {
        let root = schemars::schema_for!(Spec);
        serde_json::to_value(root).expect("schema serialization should not fail")
    }
}
