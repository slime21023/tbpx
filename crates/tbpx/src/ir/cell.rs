use std::borrow::Cow;

use super::error::ParseFailReason;

/// Compact bitflags recording provenance and anomaly metadata on a [`RawCell`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CellFlags(u8);

impl CellFlags {
    pub const NONE: Self = Self(0);
    /// Cell value was expanded from an Excel merged-cell region.
    pub const FROM_MERGED_CELL: Self = Self(1 << 0);
    /// Original cell contained control or invisible characters.
    pub const HAS_CONTROL_CHARS: Self = Self(1 << 1);
    /// Row or cell was truncated during alignment.
    pub const WAS_TRUNCATED: Self = Self(1 << 2);
    /// Cell was populated by forward/horizontal fill.
    pub const WAS_FILLED: Self = Self(1 << 3);

    #[inline]
    pub const fn bits(self) -> u8 {
        self.0
    }

    #[inline]
    pub const fn is_empty(self) -> bool {
        self.0 == 0
    }

    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }

    #[inline]
    pub const fn union(self, other: Self) -> Self {
        Self(self.0 | other.0)
    }
}

/// Raw, unparsed cell representation preserving original text and provenance flags.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RawCell {
    pub text: String,
    pub flags: CellFlags,
}

impl RawCell {
    #[inline]
    pub fn new(text: impl Into<String>) -> Self {
        Self {
            text: text.into(),
            flags: CellFlags::NONE,
        }
    }

    #[inline]
    pub fn with_flags(text: impl Into<String>, flags: CellFlags) -> Self {
        Self {
            text: text.into(),
            flags,
        }
    }

    #[inline]
    pub fn empty() -> Self {
        Self::default()
    }

    #[inline]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    #[inline]
    pub fn clear(&mut self) {
        self.text.clear();
        self.flags = CellFlags::NONE;
    }
}

impl From<&str> for RawCell {
    fn from(value: &str) -> Self {
        Self::new(value)
    }
}

impl From<String> for RawCell {
    fn from(value: String) -> Self {
        Self::new(value)
    }
}

/// Outcome returned by cell-level text cleaning operators.
///
/// Allows upper-level engines to track modifications and nullifications without
/// coupling `tbpx` to a reporting framework.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CleanOutcome<'a> {
    /// Input required no modification.
    Unchanged(&'a str),
    /// Input was normalized or cleaned.
    Cleaned(Cow<'a, str>),
    /// Input matched a null token or became empty under nullification rules.
    Nullified,
}

impl<'a> CleanOutcome<'a> {
    #[inline]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::Unchanged(s) => Some(s),
            Self::Cleaned(s) => Some(s.as_ref()),
            Self::Nullified => None,
        }
    }

    #[inline]
    pub fn into_owned(self) -> Option<String> {
        match self {
            Self::Unchanged(s) => Some(s.to_owned()),
            Self::Cleaned(s) => Some(s.into_owned()),
            Self::Nullified => None,
        }
    }

    #[inline]
    pub const fn is_nullified(&self) -> bool {
        matches!(self, Self::Nullified)
    }

    #[inline]
    pub const fn was_modified(&self) -> bool {
        !matches!(self, Self::Unchanged(_))
    }
}

/// Outcome returned by dirty-value parsers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParseOutcome<T> {
    Parsed(T),
    Null,
    Failed {
        raw: String,
        reason: ParseFailReason,
    },
}

impl<T> ParseOutcome<T> {
    #[inline]
    pub const fn is_parsed(&self) -> bool {
        matches!(self, Self::Parsed(_))
    }

    #[inline]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    #[inline]
    pub const fn is_failed(&self) -> bool {
        matches!(self, Self::Failed { .. })
    }

    #[inline]
    pub fn into_option(self) -> Option<T> {
        match self {
            Self::Parsed(v) => Some(v),
            Self::Null | Self::Failed { .. } => None,
        }
    }

    #[inline]
    pub fn map<U>(self, f: impl FnOnce(T) -> U) -> ParseOutcome<U> {
        match self {
            Self::Parsed(v) => ParseOutcome::Parsed(f(v)),
            Self::Null => ParseOutcome::Null,
            Self::Failed { raw, reason } => ParseOutcome::Failed { raw, reason },
        }
    }
}
