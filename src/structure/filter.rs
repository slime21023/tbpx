use crate::clean::{normalize_whitespace, strip_invisible_chars, to_halfwidth};
use crate::ir::{RawRow, RowStream};

/// Returns `true` if the row has no cells or every cell is empty / whitespace-only.
#[inline]
pub fn is_empty_row(row: &RawRow) -> bool {
    row.cells.iter().all(|c| c.as_str().trim().is_empty())
}

/// Default CJK and English keywords indicating commercial-report summary/subtotal rows.
pub const DEFAULT_SUMMARY_KEYWORDS: &[&str] = &[
    "合計",
    "總計",
    "小計",
    "共計",
    "累計",
    "合计",
    "总计",
    "小计",
    "共计",
    "累计",
    "total",
    "subtotal",
    "sub-total",
    "grand total",
    "sum",
];

/// Configurable detector for commercial-report summary / subtotal / grand-total rows.
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct SummaryRowDetector {
    /// Check normalized first non-empty cell for exact or prefix keyword match.
    pub match_prefix: bool,
    extra_keywords: Vec<String>,
}

impl Default for SummaryRowDetector {
    fn default() -> Self {
        Self {
            match_prefix: true,
            extra_keywords: Vec::new(),
        }
    }
}

impl SummaryRowDetector {
    pub fn with_extra_keywords<I, S>(mut self, keywords: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        self.extra_keywords
            .extend(keywords.into_iter().map(Into::into));
        self
    }

    /// Returns `true` if `row` appears to be a summary/subtotal/total row.
    pub fn is_summary_row(&self, row: &RawRow) -> bool {
        let Some(first_cell) = row
            .cells
            .iter()
            .map(|c| c.as_str())
            .find(|s| !s.trim().is_empty())
        else {
            return false;
        };

        let stripped = strip_invisible_chars(first_cell);
        let hw = to_halfwidth(&stripped);
        let norm = normalize_whitespace(&hw);
        // Also collapse internal spaces to catch spaced CJK headers like `"合 計"` / `"總 計"`
        let compact: String = norm.chars().filter(|c| !c.is_whitespace()).collect();
        let norm_lower = norm.to_ascii_lowercase();
        let compact_lower = compact.to_ascii_lowercase();

        let matches_kw = |kw: &str| {
            let kw_lower = kw.to_ascii_lowercase();
            if norm_lower == kw_lower || compact_lower == kw_lower {
                return true;
            }
            if !self.match_prefix {
                return false;
            }
            for target in [&norm_lower, &compact_lower] {
                if let Some(rest) = target.strip_prefix(&kw_lower) {
                    // Require boundary punctuation/space/paren after prefix to avoid false positives
                    // like `"total_cost"` or `"summary"`
                    if rest.is_empty()
                        || rest.starts_with([':', '(', '[', ' ', '-', '/'])
                        || rest.starts_with('（')
                        || rest.starts_with('【')
                    {
                        return true;
                    }
                }
            }
            false
        };

        DEFAULT_SUMMARY_KEYWORDS.iter().any(|&kw| matches_kw(kw))
            || self.extra_keywords.iter().any(|kw| matches_kw(kw))
    }
}

/// Streaming [`RowStream`] adapter that keeps only rows satisfying `predicate`.
///
/// Reuses the caller's [`RawRow`] buffer during [`read_row_into`](RowStream::read_row_into).
pub struct RowFilterStream<S, F> {
    inner: S,
    predicate: F,
}

impl<S, F> RowFilterStream<S, F>
where
    S: RowStream,
    F: FnMut(&RawRow) -> bool,
{
    #[inline]
    pub fn new(inner: S, predicate: F) -> Self {
        Self { inner, predicate }
    }

    #[inline]
    pub fn into_inner(self) -> S {
        self.inner
    }
}

impl<S, F> RowStream for RowFilterStream<S, F>
where
    S: RowStream,
    F: FnMut(&RawRow) -> bool,
{
    type Error = S::Error;

    fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error> {
        let mut row = RawRow::default();
        if self.read_row_into(&mut row)? {
            Ok(Some(row))
        } else {
            Ok(None)
        }
    }

    fn read_row_into(&mut self, buf: &mut RawRow) -> Result<bool, Self::Error> {
        while self.inner.read_row_into(buf)? {
            if (self.predicate)(buf) {
                return Ok(true);
            }
        }
        buf.clear();
        Ok(false)
    }
}
