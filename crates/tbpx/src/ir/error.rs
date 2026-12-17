use std::fmt;

/// Structured reason explaining why a dirty cell value failed to parse.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ParseFailReason {
    Empty,
    InvalidNumber,
    Overflow,
    InvalidDate,
    InvalidTime,
    InvalidBool,
    UnsupportedFormat,
}

impl fmt::Display for ParseFailReason {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let msg = match self {
            Self::Empty => "empty input",
            Self::InvalidNumber => "invalid number syntax",
            Self::Overflow => "numeric overflow",
            Self::InvalidDate => "invalid date",
            Self::InvalidTime => "invalid time",
            Self::InvalidBool => "invalid boolean token",
            Self::UnsupportedFormat => "unsupported format",
        };
        f.write_str(msg)
    }
}

/// Top-level error type for `tbpx` operations.
#[derive(Debug)]
pub enum TbpxError {
    Io(std::io::Error),
    Parse {
        reason: ParseFailReason,
        raw: String,
    },
    Structure(String),
    Encoding(String),
}

impl fmt::Display for TbpxError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(err) => write!(f, "I/O error: {err}"),
            Self::Parse { reason, raw } => write!(f, "parse error ({reason}): {raw:?}"),
            Self::Structure(msg) => write!(f, "structure error: {msg}"),
            Self::Encoding(msg) => write!(f, "encoding error: {msg}"),
        }
    }
}

impl std::error::Error for TbpxError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(err) => Some(err),
            _ => None,
        }
    }
}

impl From<std::io::Error> for TbpxError {
    fn from(err: std::io::Error) -> Self {
        Self::Io(err)
    }
}
