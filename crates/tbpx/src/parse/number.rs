use std::str::FromStr;

use crate::clean::{strip_invisible_chars, to_halfwidth};
use crate::ir::{Decimal, ParseFailReason, ParseOutcome};

/// Configuration for dirty commercial-report number parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct NumberParseOptions {
    /// Strip thousands grouping commas (`1,234,567.89`).
    pub allow_thousands_sep: bool,
    /// Strip leading/trailing currency symbols (`NT$`, `$`, `¥`, `USD`, `元`, `新台幣`, etc.).
    pub allow_currency: bool,
    /// Interpret accounting parentheses as negative (`(1,234.50)` -> `-1234.50`).
    pub allow_accounting_parens: bool,
    /// Parse trailing percentage (`12.5%` -> `0.125`).
    pub allow_percent: bool,
    /// Parse trailing CJK magnitude units (`百`, `千`, `萬`/`万`, `億`/`亿`, `兆`).
    pub allow_cjk_units: bool,
    /// Normalize full-width digits and punctuation before parsing.
    pub allow_fullwidth: bool,
    /// Additional leading currency prefixes (matched case-insensitively for ASCII).
    pub extra_currency_prefixes: Vec<String>,
    /// Additional trailing currency suffixes (matched case-insensitively for ASCII).
    pub extra_currency_suffixes: Vec<String>,
    /// Additional trailing unit multipliers, e.g. `("K", 1_000)`, `("千元", 1_000)`, `("M", 1_000_000)`.
    pub extra_units: Vec<(String, i64)>,
}

impl Default for NumberParseOptions {
    fn default() -> Self {
        Self::commercial()
    }
}

impl NumberParseOptions {
    /// Default preset for Taiwanese / CJK commercial and financial reports.
    pub const fn commercial() -> Self {
        Self {
            allow_thousands_sep: true,
            allow_currency: true,
            allow_accounting_parens: true,
            allow_percent: true,
            allow_cjk_units: true,
            allow_fullwidth: true,
            extra_currency_prefixes: Vec::new(),
            extra_currency_suffixes: Vec::new(),
            extra_units: Vec::new(),
        }
    }

    /// Strict preset: only plain numbers (optional sign and decimal point).
    pub const fn strict() -> Self {
        Self {
            allow_thousands_sep: false,
            allow_currency: false,
            allow_accounting_parens: false,
            allow_percent: false,
            allow_cjk_units: false,
            allow_fullwidth: false,
            extra_currency_prefixes: Vec::new(),
            extra_currency_suffixes: Vec::new(),
            extra_units: Vec::new(),
        }
    }

    /// Register custom currency prefixes (e.g. `"SGD"`, `"台幣(仟)"`).
    pub fn with_extra_currency_prefixes<I, S>(mut self, prefixes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_currency_prefixes
            .extend(prefixes.into_iter().map(Into::into));
        self
    }

    /// Register custom currency suffixes (e.g. `"仟元"`, `"SGD"`).
    pub fn with_extra_currency_suffixes<I, S>(mut self, suffixes: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_currency_suffixes
            .extend(suffixes.into_iter().map(Into::into));
        self
    }

    /// Register custom trailing unit multipliers (e.g. `[("K", 1_000), ("千元", 1_000)]`).
    pub fn with_extra_units<I, S>(mut self, units: I) -> Self
    where
        I: IntoIterator<Item = (S, i64)>,
        S: Into<String>,
    {
        self.extra_units
            .extend(units.into_iter().map(|(u, m)| (u.into(), m)));
        self
    }
}

const CURRENCY_PREFIXES: &[&str] = &[
    "新台幣",
    "新臺幣",
    "台幣",
    "臺幣",
    "人民幣",
    "人民币",
    "NT$",
    "US$",
    "HK$",
    "NTD",
    "TWD",
    "USD",
    "RMB",
    "CNY",
    "JPY",
    "EUR",
    "GBP",
    "HKD",
    "$",
    "¥",
    "€",
    "£",
];

const CURRENCY_SUFFIXES: &[&str] = &[
    "新台幣",
    "新臺幣",
    "台幣",
    "臺幣",
    "元整",
    "圓整",
    "元",
    "圓",
    "塊",
    "块",
    "NTD",
    "TWD",
    "USD",
    "RMB",
    "CNY",
    "JPY",
    "EUR",
];

fn strip_currency_prefix<'a>(s: &'a str, extra: &[String]) -> &'a str {
    let mut cur = s.trim_start();
    loop {
        let mut matched = false;
        for prefix in extra.iter().map(String::as_str).chain(CURRENCY_PREFIXES.iter().copied()) {
            if let Some(rest) = strip_prefix_ignore_ascii_case(cur, prefix) {
                cur = rest.trim_start();
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    cur
}

fn strip_currency_suffix<'a>(s: &'a str, extra: &[String]) -> &'a str {
    let mut cur = s.trim_end();
    loop {
        let mut matched = false;
        for suffix in extra.iter().map(String::as_str).chain(CURRENCY_SUFFIXES.iter().copied()) {
            if let Some(rest) = strip_suffix_ignore_ascii_case(cur, suffix) {
                cur = rest.trim_end();
                matched = true;
                break;
            }
        }
        if !matched {
            break;
        }
    }
    cur
}

fn strip_prefix_ignore_ascii_case<'a>(s: &'a str, prefix: &str) -> Option<&'a str> {
    if s.len() < prefix.len() || !s.is_char_boundary(prefix.len()) {
        return None;
    }
    let (head, tail) = s.split_at(prefix.len());
    if head.eq_ignore_ascii_case(prefix) {
        Some(tail)
    } else {
        None
    }
}

fn strip_suffix_ignore_ascii_case<'a>(s: &'a str, suffix: &str) -> Option<&'a str> {
    if s.len() < suffix.len() {
        return None;
    }
    let split = s.len() - suffix.len();
    if !s.is_char_boundary(split) {
        return None;
    }
    let (head, tail) = s.split_at(split);
    if tail.eq_ignore_ascii_case(suffix) {
        Some(head)
    } else {
        None
    }
}

fn strip_cjk_unit(s: &str) -> (&str, Option<i64>) {
    let trimmed = s.trim_end();
    if let Some(rest) = trimmed.strip_suffix('兆') {
        (rest.trim_end(), Some(1_000_000_000_000))
    } else if let Some(rest) = trimmed.strip_suffix('億').or_else(|| trimmed.strip_suffix('亿')) {
        (rest.trim_end(), Some(100_000_000))
    } else if let Some(rest) = trimmed.strip_suffix('萬').or_else(|| trimmed.strip_suffix('万')) {
        (rest.trim_end(), Some(10_000))
    } else if let Some(rest) = trimmed.strip_suffix('千') {
        (rest.trim_end(), Some(1_000))
    } else if let Some(rest) = trimmed.strip_suffix('百') {
        (rest.trim_end(), Some(100))
    } else {
        (trimmed, None)
    }
}

fn strip_sign(s: &str) -> (&str, Option<bool>) {
    let s = s.trim_start();
    if let Some(rest) = s.strip_prefix('-').or_else(|| s.strip_prefix('−')) {
        (rest.trim_start(), Some(true))
    } else if let Some(rest) = s.strip_prefix('+') {
        (rest.trim_start(), Some(false))
    } else {
        (s, None)
    }
}

/// Validate and remove thousands separators (`,`) from the integer part of a numeric string.
fn strip_thousands_commas(s: &str) -> Option<String> {
    if !s.contains(',') {
        return Some(s.to_owned());
    }
    // Commas are only valid in the integer part (before `.`, `e`, or `E`).
    let split_idx = s.find(['.', 'e', 'E']).unwrap_or(s.len());
    let (int_part, rest) = s.split_at(split_idx);
    if rest.contains(',') {
        return None;
    }
    if int_part.starts_with(',') || int_part.ends_with(',') || int_part.contains(",,") {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    for ch in int_part.chars() {
        if ch != ',' {
            out.push(ch);
        }
    }
    out.push_str(rest);
    Some(out)
}

struct StrippedNumber<'a> {
    core: &'a str,
    is_negative: bool,
    is_percent: bool,
    multiplier: Option<i64>,
}

/// Peel accounting parentheses, signs, currency prefixes/suffixes, percent, and CJK units.
fn strip_number_decorations<'a>(mut s: &'a str, opts: &NumberParseOptions) -> StrippedNumber<'a> {
    let mut is_negative = false;
    let mut sign_seen = false;

    if opts.allow_accounting_parens && s.starts_with('(') && s.ends_with(')') && s.len() >= 2 {
        is_negative = true;
        sign_seen = true;
        s = s[1..s.len() - 1].trim();
    }

    if !sign_seen {
        let (rest, sign) = strip_sign(s);
        if let Some(neg) = sign {
            is_negative = neg;
            sign_seen = true;
            s = rest;
        }
    }

    if opts.allow_currency {
        s = strip_currency_prefix(s, &opts.extra_currency_prefixes);
    }

    if !sign_seen {
        let (rest, sign) = strip_sign(s);
        if let Some(neg) = sign {
            is_negative = neg;
            s = rest;
        }
    }

    let mut is_percent = false;
    if opts.allow_percent
        && let Some(rest) = s.strip_suffix('%')
    {
        is_percent = true;
        s = rest.trim_end();
    }

    // Check user-defined trailing units before stripping generic currency suffixes (e.g. `"仟元"` vs `"元"`)
    let mut multiplier = None;
    for (unit_str, mult) in &opts.extra_units {
        if let Some(rest) = strip_suffix_ignore_ascii_case(s.trim_end(), unit_str) {
            multiplier = Some(*mult);
            s = rest.trim_end();
            break;
        }
    }

    if opts.allow_currency {
        s = strip_currency_suffix(s, &opts.extra_currency_suffixes);
    }

    if multiplier.is_none() && opts.allow_cjk_units {
        let (rest, unit) = strip_cjk_unit(s);
        if unit.is_some() {
            multiplier = unit;
            s = rest;
            if opts.allow_currency {
                s = strip_currency_prefix(s, &opts.extra_currency_prefixes);
            }
        }
    }

    StrippedNumber {
        core: s,
        is_negative,
        is_percent,
        multiplier,
    }
}

/// Parse a dirty commercial-report numeric string into an exact [`Decimal`].
pub fn parse_decimal(input: &str, opts: &NumberParseOptions) -> ParseOutcome<Decimal> {
    let stripped = strip_invisible_chars(input);
    let normalized = if opts.allow_fullwidth {
        to_halfwidth(&stripped)
    } else {
        stripped
    };

    let s = normalized.trim();
    if s.is_empty() {
        return ParseOutcome::Null;
    }

    let dec = strip_number_decorations(s, opts);

    let numeric_str = if opts.allow_thousands_sep {
        match strip_thousands_commas(dec.core) {
            Some(clean) => clean,
            None => {
                return ParseOutcome::Failed {
                    raw: input.to_owned(),
                    reason: ParseFailReason::InvalidNumber,
                };
            }
        }
    } else {
        dec.core.to_owned()
    };

    if numeric_str.is_empty()
        || !numeric_str.chars().any(|c| c.is_ascii_digit())
        || numeric_str.starts_with('+')
        || numeric_str.starts_with('-')
    {
        return ParseOutcome::Failed {
            raw: input.to_owned(),
            reason: ParseFailReason::InvalidNumber,
        };
    }

    let parsed = if numeric_str.contains(['e', 'E']) {
        Decimal::from_scientific(&numeric_str)
    } else {
        Decimal::from_str(&numeric_str)
    };

    let mut value = match parsed {
        Ok(d) => d,
        Err(rust_decimal::Error::ExceedsMaximumPossibleValue)
        | Err(rust_decimal::Error::LessThanMinimumPossibleValue) => {
            return ParseOutcome::Failed {
                raw: input.to_owned(),
                reason: ParseFailReason::Overflow,
            };
        }
        Err(_) => {
            return ParseOutcome::Failed {
                raw: input.to_owned(),
                reason: ParseFailReason::InvalidNumber,
            };
        }
    };

    if let Some(mult) = dec.multiplier {
        match value.checked_mul(Decimal::from(mult)) {
            Some(v) => value = v,
            None => {
                return ParseOutcome::Failed {
                    raw: input.to_owned(),
                    reason: ParseFailReason::Overflow,
                };
            }
        }
    }

    if dec.is_percent {
        match value.checked_div(Decimal::from(100)) {
            Some(v) => value = v,
            None => {
                return ParseOutcome::Failed {
                    raw: input.to_owned(),
                    reason: ParseFailReason::Overflow,
                };
            }
        }
    }

    if dec.is_negative && !value.is_zero() {
        value = -value;
    }

    ParseOutcome::Parsed(value.normalize())
}

/// Parse a dirty numeric string into `i64`. Fails with [`ParseFailReason::InvalidNumber`]
/// if the parsed value has a non-zero fractional part, or [`ParseFailReason::Overflow`] if out of range.
pub fn parse_i64(input: &str, opts: &NumberParseOptions) -> ParseOutcome<i64> {
    match parse_decimal(input, opts) {
        ParseOutcome::Null => ParseOutcome::Null,
        ParseOutcome::Failed { raw, reason } => ParseOutcome::Failed { raw, reason },
        ParseOutcome::Parsed(d) => {
            if !d.fract().is_zero() {
                return ParseOutcome::Failed {
                    raw: input.to_owned(),
                    reason: ParseFailReason::InvalidNumber,
                };
            }
            match i64::try_from(d) {
                Ok(v) => ParseOutcome::Parsed(v),
                Err(_) => ParseOutcome::Failed {
                    raw: input.to_owned(),
                    reason: ParseFailReason::Overflow,
                },
            }
        }
    }
}

/// Parse a dirty numeric string into `f64`.
pub fn parse_f64(input: &str, opts: &NumberParseOptions) -> ParseOutcome<f64> {
    match parse_decimal(input, opts) {
        ParseOutcome::Null => ParseOutcome::Null,
        ParseOutcome::Failed { raw, reason } => ParseOutcome::Failed { raw, reason },
        ParseOutcome::Parsed(d) => match f64::try_from(d) {
            Ok(v) if v.is_finite() => ParseOutcome::Parsed(v),
            _ => ParseOutcome::Failed {
                raw: input.to_owned(),
                reason: ParseFailReason::Overflow,
            },
        },
    }
}
