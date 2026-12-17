use crate::ir::CleanOutcome;

use super::pipeline::CellCleaner;

/// Default ASCII null tokens (matched case-insensitively).
pub const DEFAULT_ASCII_NULL_TOKENS: &[&str] = &[
    "null",
    "nil",
    "none",
    "nan",
    "na",
    "n/a",
    "#n/a",
    "#na",
    "#null!",
    "#div/0!",
    "#value!",
    "#ref!",
    "#name?",
    "-",
    "--",
    "---",
];

/// Default CJK / localized commercial-report null tokens.
pub const DEFAULT_CJK_NULL_TOKENS: &[&str] = &[
    "—",
    "——",
    "–",
    "－",
    "無",
    "无",
    "空白",
    "不適用",
    "不适用",
    "從缺",
    "暫缺",
    "待補",
    "未知",
];

/// Matcher that identifies null/missing-value placeholders in dirty tabular cells.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct NullCleaner {
    pub treat_empty_as_null: bool,
    pub trim_before_match: bool,
    pub match_default_ascii: bool,
    pub match_default_cjk: bool,
    extra_tokens: Vec<String>,
}

impl Default for NullCleaner {
    fn default() -> Self {
        Self::commercial()
    }
}

impl NullCleaner {
    /// Commercial-report preset: empty strings, standard ASCII/Excel errors, and CJK null tokens.
    pub fn commercial() -> Self {
        Self {
            treat_empty_as_null: true,
            trim_before_match: true,
            match_default_ascii: true,
            match_default_cjk: true,
            extra_tokens: Vec::new(),
        }
    }

    /// Minimal preset: only empty strings and standard ASCII null tokens.
    pub fn minimal() -> Self {
        Self {
            treat_empty_as_null: true,
            trim_before_match: true,
            match_default_ascii: true,
            match_default_cjk: false,
            extra_tokens: Vec::new(),
        }
    }

    /// Add custom null tokens (matched case-insensitively for ASCII).
    pub fn with_extra_tokens<I, S>(mut self, tokens: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_tokens
            .extend(tokens.into_iter().map(Into::into));
        self
    }

    /// Returns `true` if `input` represents a null/missing value.
    pub fn is_null(&self, input: &str) -> bool {
        let s = if self.trim_before_match {
            input.trim()
        } else {
            input
        };

        if s.is_empty() {
            return self.treat_empty_as_null;
        }

        if self.match_default_ascii
            && DEFAULT_ASCII_NULL_TOKENS
                .iter()
                .any(|tok| s.eq_ignore_ascii_case(tok))
        {
            return true;
        }

        if self.match_default_cjk && DEFAULT_CJK_NULL_TOKENS.contains(&s) {
            return true;
        }

        self.extra_tokens
            .iter()
            .any(|tok| s.eq_ignore_ascii_case(tok))
    }
}

impl CellCleaner for NullCleaner {
    fn clean<'a>(&self, input: &'a str) -> CleanOutcome<'a> {
        if self.is_null(input) {
            CleanOutcome::Nullified
        } else {
            CleanOutcome::Unchanged(input)
        }
    }
}
