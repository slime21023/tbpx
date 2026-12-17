use std::fmt;

use tbpx::TbpxError;

/// Top-level error type for `tbpx-engine`.
#[derive(Debug)]
pub enum EngineError {
    Io(std::io::Error),
    Tbpx(TbpxError),
    InvalidSpec(String),
    QualityGateFailed {
        message: String,
        row_index: Option<u64>,
    },
    Serialization(String),
}

impl EngineError {
    /// Stable machine-readable error code for Agent-first CLI JSON envelopes.
    pub const fn code(&self) -> &'static str {
        match self {
            Self::Io(_) => "IO_ERROR",
            Self::Tbpx(_) => "TBPX_ERROR",
            Self::InvalidSpec(_) => "INVALID_SPEC",
            Self::QualityGateFailed { .. } => "QUALITY_GATE_FAILED",
            Self::Serialization(_) => "SERIALIZATION_ERROR",
        }
    }

    /// Suggested deterministic CLI exit code (`1` = spec/config, `2` = I/O, `3` = quality gate).
    pub const fn exit_code(&self) -> i32 {
        match self {
            Self::InvalidSpec(_) | Self::Serialization(_) => 1,
            Self::Io(_) | Self::Tbpx(_) => 2,
            Self::QualityGateFailed { .. } => 3,
        }
    }

    /// Actionable hint helping an AI agent decide how to recover.
    pub fn hint(&self) -> &'static str {
        match self {
            Self::Io(_) => "Verify the input/output file path and permissions.",
            Self::Tbpx(_) => "Inspect the file with `tbpx inspect` to check encoding, format, or sheet names.",
            Self::InvalidSpec(_) => "Run `tbpx schema` to inspect valid spec fields and fix the spec JSON.",
            Self::QualityGateFailed { .. } => "Inspect sample errors or quarantine rows, then adjust column types, custom units, constraints, or quality_gate thresholds.",
            Self::Serialization(_) => "Check that JSON input/output is valid UTF-8.",
        }
    }
}

impl fmt::Display for EngineError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(e) => write!(f, "I/O error: {e}"),
            Self::Tbpx(e) => write!(f, "tbpx error: {e}"),
            Self::InvalidSpec(msg) => write!(f, "invalid spec: {msg}"),
            Self::QualityGateFailed { message, row_index } => match row_index {
                Some(r) => write!(f, "quality gate failed at row {r}: {message}"),
                None => write!(f, "quality gate failed: {message}"),
            },
            Self::Serialization(msg) => write!(f, "serialization error: {msg}"),
        }
    }
}

impl std::error::Error for EngineError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(e) => Some(e),
            Self::Tbpx(e) => Some(e),
            _ => None,
        }
    }
}

impl From<std::io::Error> for EngineError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e)
    }
}

impl From<TbpxError> for EngineError {
    fn from(e: TbpxError) -> Self {
        Self::Tbpx(e)
    }
}

impl From<serde_json::Error> for EngineError {
    fn from(e: serde_json::Error) -> Self {
        Self::Serialization(e.to_string())
    }
}
