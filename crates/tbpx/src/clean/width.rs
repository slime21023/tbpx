use std::borrow::Cow;

use crate::ir::CleanOutcome;

use super::pipeline::CellCleaner;

/// Convert a full-width ASCII character (`！`..=`～`) or full-width space (`\u{3000}`)
/// to its half-width ASCII equivalent.
#[inline]
pub const fn char_to_halfwidth(c: char, convert_space: bool) -> char {
    match c {
        '\u{FF01}'..='\u{FF5E}' => {
            // Safe: 0xFF01 - 0xFEE0 = 0x21 ('!'), 0xFF5E - 0xFEE0 = 0x7E ('~')
            match char::from_u32((c as u32) - 0xFEE0) {
                Some(ascii) => ascii,
                None => c,
            }
        }
        '\u{3000}' if convert_space => ' ',
        '\u{FFE5}' => '¥',
        _ => c,
    }
}

/// Convert full-width ASCII digits and punctuation (`０-９`, `，`, `．`, `／`, `－`, `（`, `）`, `％`, `＄`, `：`)
/// to half-width, leaving full-width letters untouched.
#[inline]
pub const fn char_numeric_punct_to_halfwidth(c: char) -> char {
    match c {
        '\u{FF10}'..='\u{FF19}' => char_to_halfwidth(c, false), // ０-９
        '\u{FF0C}' | '\u{FF0E}' | '\u{FF0F}' | '\u{FF0D}' | '\u{FF0B}' | '\u{FF08}'
        | '\u{FF09}' | '\u{FF05}' | '\u{FF04}' | '\u{FF1A}' => char_to_halfwidth(c, false),
        '\u{FFE5}' => '¥',
        _ => c,
    }
}

/// Convert full-width ASCII characters and `\u{3000}` to half-width (zero-copy if unchanged).
pub fn to_halfwidth(input: &str) -> Cow<'_, str> {
    let needs_conv = input
        .chars()
        .any(|c| char_to_halfwidth(c, true) != c);
    if !needs_conv {
        return Cow::Borrowed(input);
    }
    let out: String = input
        .chars()
        .map(|c| char_to_halfwidth(c, true))
        .collect();
    Cow::Owned(out)
}

/// Scope of full-width to half-width conversion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum WidthMode {
    /// Convert all full-width ASCII (`！`..=`～`), `￥`, and optionally `\u{3000}`.
    AllAscii,
    /// Convert only full-width digits and numeric/date punctuation (`０-９`, `，`, `．`, `／`, `－`, `（`, `）`, `％`, `＄`, `：`, `￥`).
    NumericAndPunctuation,
}

/// Configurable full-width to half-width cleaner.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct WidthCleaner {
    pub mode: WidthMode,
    pub convert_fullwidth_space: bool,
}

impl Default for WidthCleaner {
    fn default() -> Self {
        Self {
            mode: WidthMode::AllAscii,
            convert_fullwidth_space: true,
        }
    }
}

impl CellCleaner for WidthCleaner {
    fn clean<'a>(&self, input: &'a str) -> CleanOutcome<'a> {
        let map_char = |c: char| match self.mode {
            WidthMode::AllAscii => char_to_halfwidth(c, self.convert_fullwidth_space),
            WidthMode::NumericAndPunctuation => {
                if c == '\u{3000}' && self.convert_fullwidth_space {
                    ' '
                } else {
                    char_numeric_punct_to_halfwidth(c)
                }
            }
        };

        if !input.chars().any(|c| map_char(c) != c) {
            return CleanOutcome::Unchanged(input);
        }

        let out: String = input.chars().map(map_char).collect();
        CleanOutcome::Cleaned(Cow::Owned(out))
    }
}
