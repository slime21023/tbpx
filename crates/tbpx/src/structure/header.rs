use std::collections::{HashMap, HashSet};

use crate::clean::{CellCleaner, WhitespaceCleaner, WidthCleaner};
use crate::ir::RawRow;
use crate::parse::{parse_date, parse_decimal, DateParseOptions, NumberParseOptions};

/// Scored candidate for the primary header row inside a lookahead window.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct HeaderCandidate {
    /// 0-based offset inside the inspected `rows` slice.
    pub row_offset: usize,
    /// Original 0-based `row_index` from [`RawRow`].
    pub row_index: u64,
    /// Composite heuristic score (higher is more likely to be the header row).
    pub score: f64,
    /// Number of non-empty cells in this row.
    pub non_empty_count: usize,
    /// Fraction of non-empty cells that are textual (not pure numbers or dates).
    pub text_ratio: f64,
    /// Fraction of unique non-empty cell values in this row.
    pub unique_ratio: f64,
}

fn is_numeric_or_date(cell: &str) -> bool {
    let trimmed = cell.trim();
    if trimmed.is_empty() {
        return false;
    }
    let num_opts = NumberParseOptions::commercial();
    if parse_decimal(trimmed, &num_opts).is_parsed() {
        return true;
    }
    let date_opts = DateParseOptions::commercial();
    parse_date(trimmed, &date_opts).is_parsed()
}

fn row_non_empty_count(row: &RawRow) -> usize {
    row.cells
        .iter()
        .filter(|c| !c.as_str().trim().is_empty())
        .count()
}

/// Rank all candidate header rows in `rows` (highest score first).
///
/// Designed for dirty commercial reports with preamble titles, blank lines, and metadata blocks:
/// rewards rows whose non-empty width matches the table body, whose cells are predominantly
/// unique text labels, and which are followed by data-like rows.
pub fn rank_header_candidates(rows: &[RawRow]) -> Vec<HeaderCandidate> {
    if rows.is_empty() {
        return Vec::new();
    }

    // Estimate target table width from rows having >= 2 non-empty cells
    let mut width_freq: HashMap<usize, usize> = HashMap::new();
    let mut max_width: usize = 0;
    for r in rows {
        let w = row_non_empty_count(r);
        if w > max_width {
            max_width = w;
        }
        if w >= 2 {
            *width_freq.entry(w).or_insert(0) += 1;
        }
    }

    let target_width = width_freq
        .into_iter()
        .max_by_key(|&(w, freq)| (freq, w))
        .map(|(w, _)| w)
        .unwrap_or(max_width)
        .max(1);

    let mut candidates = Vec::with_capacity(rows.len());

    for (offset, row) in rows.iter().enumerate() {
        let non_empty: Vec<&str> = row
            .cells
            .iter()
            .map(|c| c.as_str().trim())
            .filter(|s| !s.is_empty())
            .collect();

        let non_empty_count = non_empty.len();
        if non_empty_count == 0 {
            continue;
        }

        let text_count = non_empty
            .iter()
            .filter(|&&s| !is_numeric_or_date(s))
            .count();
        let text_ratio = text_count as f64 / non_empty_count as f64;

        let unique_set: HashSet<&str> = non_empty.iter().copied().collect();
        let unique_ratio = unique_set.len() as f64 / non_empty_count as f64;

        // Width coverage relative to inferred table body width (capped at 1.0)
        let width_ratio = (non_empty_count as f64 / target_width as f64).min(1.0);

        // Transition bonus: next non-empty row has more numeric/date cells than this row
        let transition_bonus = rows[offset + 1..]
            .iter()
            .find(|r| row_non_empty_count(r) > 0)
            .map(|next| {
                let next_ne: Vec<&str> = next
                    .cells
                    .iter()
                    .map(|c| c.as_str().trim())
                    .filter(|s| !s.is_empty())
                    .collect();
                if next_ne.is_empty() {
                    return 0.0;
                }
                let next_data_ratio = next_ne
                    .iter()
                    .filter(|&&s| is_numeric_or_date(s))
                    .count() as f64
                    / next_ne.len() as f64;
                if text_ratio >= 0.7 && next_data_ratio > 0.0 {
                    0.35 * next_data_ratio
                } else {
                    0.0
                }
            })
            .unwrap_or(0.0);

        // Slight preference for earlier rows on near-ties
        let position_tiebreak = 1.0 / (1.0 + (offset as f64) * 0.01);

        let score =
            (width_ratio * 0.45) + (text_ratio * 0.30) + (unique_ratio * 0.25) + transition_bonus
                + (position_tiebreak * 0.02);

        candidates.push(HeaderCandidate {
            row_offset: offset,
            row_index: row.row_index,
            score,
            non_empty_count,
            text_ratio,
            unique_ratio,
        });
    }

    candidates.sort_by(|a, b| {
        b.score
            .partial_cmp(&a.score)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a.row_offset.cmp(&b.row_offset))
    });

    candidates
}

/// Detect the single most likely header row in `rows`.
pub fn detect_header_row(rows: &[RawRow]) -> Option<HeaderCandidate> {
    rank_header_candidates(rows).into_iter().next()
}

/// Flatten multi-row commercial headers (e.g. parent category row + child metric row)
/// into single column names joined by `separator`.
///
/// - For all rows except the bottom-most header row, empty cells inherit from their
///   nearest non-empty left neighbor (handling horizontally merged parent headers).
/// - Consecutive identical segments along a column (vertically merged headers) are deduplicated.
pub fn flatten_multi_headers(header_rows: &[&RawRow], separator: &str) -> Vec<String> {
    if header_rows.is_empty() {
        return Vec::new();
    }

    let max_cols = header_rows.iter().map(|r| r.len()).max().unwrap_or(0);
    if max_cols == 0 {
        return Vec::new();
    }

    let row_count = header_rows.len();
    let mut grid: Vec<Vec<String>> = Vec::with_capacity(row_count);

    for (r_idx, row) in header_rows.iter().enumerate() {
        let mut level = Vec::with_capacity(max_cols);
        let mut last_non_empty = String::new();
        let is_parent_row = r_idx + 1 < row_count;

        for c_idx in 0..max_cols {
            let val = row
                .get(c_idx)
                .map(|c| c.as_str().trim())
                .unwrap_or("");
            if !val.is_empty() {
                last_non_empty = val.to_owned();
                level.push(val.to_owned());
            } else if is_parent_row {
                level.push(last_non_empty.clone());
            } else {
                level.push(String::new());
            }
        }
        grid.push(level);
    }

    let mut out = Vec::with_capacity(max_cols);
    for c_idx in 0..max_cols {
        let mut parts: Vec<&str> = Vec::with_capacity(row_count);
        for level in &grid {
            let seg = level[c_idx].as_str();
            if !seg.is_empty() && parts.last().copied() != Some(seg) {
                parts.push(seg);
            }
        }
        out.push(parts.join(separator));
    }

    out
}

/// Options for [`normalize_header_names`].
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct HeaderNormOptions {
    /// Prefix used for empty/unnamed columns (e.g. `"col"` -> `"col_1"`, `"col_2"`).
    pub empty_prefix: String,
    /// Separator used when disambiguating duplicate column names (e.g. `"_"` -> `"金額_2"`).
    pub dedup_separator: String,
    /// Convert full-width ASCII/spaces in header names to half-width.
    pub to_halfwidth: bool,
    /// Replace internal spaces with underscores (`"Unit Price"` -> `"Unit_Price"`).
    pub replace_spaces_with_underscore: bool,
}

impl Default for HeaderNormOptions {
    fn default() -> Self {
        Self {
            empty_prefix: "col".to_owned(),
            dedup_separator: "_".to_owned(),
            to_halfwidth: true,
            replace_spaces_with_underscore: false,
        }
    }
}

/// Clean, fill empty names, and deduplicate column header names.
pub fn normalize_header_names<S: AsRef<str>>(
    raw_names: &[S],
    opts: &HeaderNormOptions,
) -> Vec<String> {
    let ws = WhitespaceCleaner::default();
    let width = WidthCleaner::default();
    let mut seen: HashMap<String, usize> = HashMap::with_capacity(raw_names.len());
    let mut out = Vec::with_capacity(raw_names.len());

    for (idx, raw) in raw_names.iter().enumerate() {
        let mut name = ws.clean(raw.as_ref()).into_owned().unwrap_or_default();
        if opts.to_halfwidth {
            name = width.clean(&name).into_owned().unwrap_or_default();
        }
        if opts.replace_spaces_with_underscore {
            name = name.replace(' ', "_");
        }
        if name.is_empty() {
            name = format!("{}_{}", opts.empty_prefix, idx + 1);
        }

        let count = seen.entry(name.clone()).or_insert(0);
        *count += 1;
        if *count == 1 {
            out.push(name);
        } else {
            // Ensure disambiguated name does not collide with an already-emitted name
            let mut suffix = *count;
            let mut candidate = format!("{}{}{}", name, opts.dedup_separator, suffix);
            while seen.contains_key(&candidate) {
                suffix += 1;
                candidate = format!("{}{}{}", name, opts.dedup_separator, suffix);
            }
            seen.insert(candidate.clone(), 1);
            out.push(candidate);
        }
    }

    out
}
