use crate::clean::{strip_invisible_chars, to_halfwidth};
use crate::ir::{ParseFailReason, ParseOutcome};

const TRUE_ASCII: &[&str] = &["true", "t", "yes", "y", "1", "on", "v"];
const FALSE_ASCII: &[&str] = &["false", "f", "no", "n", "0", "off"];

const TRUE_CJK: &[&str] = &["是", "對", "对", "有", "真", "✓", "✔", "○"];
const FALSE_CJK: &[&str] = &["否", "錯", "错", "無", "无", "假", "✗", "✘", "×"];

/// Configuration for dirty boolean parsing with user-extensible domain tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct BoolParseOptions {
    pub match_default_ascii: bool,
    pub match_default_cjk: bool,
    pub extra_true: Vec<String>,
    pub extra_false: Vec<String>,
}

impl Default for BoolParseOptions {
    fn default() -> Self {
        Self::commercial()
    }
}

impl BoolParseOptions {
    pub const fn commercial() -> Self {
        Self {
            match_default_ascii: true,
            match_default_cjk: true,
            extra_true: Vec::new(),
            extra_false: Vec::new(),
        }
    }

    pub fn with_extra_true<I, S>(mut self, tokens: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_true.extend(tokens.into_iter().map(Into::into));
        self
    }

    pub fn with_extra_false<I, S>(mut self, tokens: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_false.extend(tokens.into_iter().map(Into::into));
        self
    }
}

/// Parse a dirty boolean string using default commercial-report English & CJK tokens.
pub fn parse_bool(input: &str) -> ParseOutcome<bool> {
    parse_bool_with_options(input, &BoolParseOptions::commercial())
}

/// Parse a dirty boolean string using configurable [`BoolParseOptions`].
pub fn parse_bool_with_options(input: &str, opts: &BoolParseOptions) -> ParseOutcome<bool> {
    let stripped = strip_invisible_chars(input);
    let normalized = to_halfwidth(&stripped);
    let s = normalized.trim();

    if s.is_empty() {
        return ParseOutcome::Null;
    }

    if (opts.match_default_ascii && TRUE_ASCII.iter().any(|t| s.eq_ignore_ascii_case(t)))
        || (opts.match_default_cjk && TRUE_CJK.contains(&s))
        || opts.extra_true.iter().any(|t| s.eq_ignore_ascii_case(t))
    {
        return ParseOutcome::Parsed(true);
    }

    if (opts.match_default_ascii && FALSE_ASCII.iter().any(|t| s.eq_ignore_ascii_case(t)))
        || (opts.match_default_cjk && FALSE_CJK.contains(&s))
        || opts.extra_false.iter().any(|t| s.eq_ignore_ascii_case(t))
    {
        return ParseOutcome::Parsed(false);
    }

    ParseOutcome::Failed {
        raw: input.to_owned(),
        reason: ParseFailReason::InvalidBool,
    }
}
