use std::borrow::Cow;

use crate::ir::CleanOutcome;

use super::pipeline::CellCleaner;

/// Returns `true` for control characters and invisible formatting characters
/// frequently found in exported CSV/Excel reports (BOM, ZWSP, ZWNJ, ZWJ, soft hyphen, etc.).
#[inline]
pub fn is_invisible_or_control(c: char) -> bool {
    if c.is_control() {
        return !matches!(c, '\t' | '\n' | '\r');
    }
    matches!(
        c,
        '\u{00AD}' // Soft hyphen
            | '\u{200B}' // Zero-width space
            | '\u{200C}' // Zero-width non-joiner
            | '\u{200D}' // Zero-width joiner
            | '\u{200E}' // Left-to-right mark
            | '\u{200F}' // Right-to-left mark
            | '\u{202A}'..='\u{202E}' // Bidi embedding/override
            | '\u{2060}' // Word joiner
            | '\u{FEFF}' // BOM / zero-width no-break space
    )
}

/// Strip invisible and control characters (zero-copy when none are present).
pub fn strip_invisible_chars(input: &str) -> Cow<'_, str> {
    if !input.chars().any(is_invisible_or_control) {
        return Cow::Borrowed(input);
    }
    let cleaned: String = input
        .chars()
        .filter(|&c| !is_invisible_or_control(c))
        .collect();
    Cow::Owned(cleaned)
}

/// Collapse consecutive whitespace runs (including `\u{3000}` and `\u{00A0}`) into a single ASCII `' '`.
fn collapse_whitespace(input: &str) -> Cow<'_, str> {
    let needs_collapse =
        input.chars().any(|c| c.is_whitespace() && c != ' ') || input.contains("  ");
    if !needs_collapse {
        return Cow::Borrowed(input);
    }

    let mut out = String::with_capacity(input.len());
    let mut prev_space = false;
    for c in input.chars() {
        if c.is_whitespace() {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else {
            out.push(c);
            prev_space = false;
        }
    }
    Cow::Owned(out)
}

/// Normalize whitespace: trims leading/trailing whitespace (including `\u{3000}` and `\u{00A0}`)
/// and collapses consecutive internal whitespace runs into a single ASCII space `' '`.
pub fn normalize_whitespace(input: &str) -> Cow<'_, str> {
    collapse_whitespace(input.trim())
}

/// Configurable whitespace and invisible-character cleaner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct WhitespaceCleaner {
    pub strip_invisible: bool,
    pub trim: bool,
    pub collapse_internal: bool,
}

impl Default for WhitespaceCleaner {
    fn default() -> Self {
        Self {
            strip_invisible: true,
            trim: true,
            collapse_internal: true,
        }
    }
}

/// Apply a `Cow`-returning text step onto an existing `Cow<'a, str>` without losing borrowing.
fn apply_step<'a>(
    current: Cow<'a, str>,
    modified: &mut bool,
    step: impl for<'s> FnOnce(&'s str) -> Cow<'s, str>,
) -> Cow<'a, str> {
    match current {
        Cow::Borrowed(b) => match step(b) {
            Cow::Borrowed(next) => {
                if next.len() != b.len() {
                    *modified = true;
                }
                Cow::Borrowed(next)
            }
            Cow::Owned(next) => {
                *modified = true;
                Cow::Owned(next)
            }
        },
        Cow::Owned(s) => match step(&s) {
            Cow::Borrowed(next) if next.len() == s.len() => Cow::Owned(s),
            Cow::Borrowed(next) => {
                *modified = true;
                Cow::Owned(next.to_owned())
            }
            Cow::Owned(next) => {
                *modified = true;
                Cow::Owned(next)
            }
        },
    }
}

impl CellCleaner for WhitespaceCleaner {
    fn clean<'a>(&self, input: &'a str) -> CleanOutcome<'a> {
        let mut current: Cow<'a, str> = Cow::Borrowed(input);
        let mut modified = false;

        if self.strip_invisible {
            current = apply_step(current, &mut modified, strip_invisible_chars);
        }
        if self.trim {
            current = apply_step(current, &mut modified, |s| Cow::Borrowed(s.trim()));
        }
        if self.collapse_internal {
            current = apply_step(current, &mut modified, collapse_whitespace);
        }

        if modified {
            CleanOutcome::Cleaned(current)
        } else {
            CleanOutcome::Unchanged(input)
        }
    }
}
