use crate::ir::{CellFlags, RawCell, RawRow};

/// Strategy for aligning a ragged [`RawRow`] to a target column count.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum WidthAlignMode {
    /// Pad short rows with empty cells and truncate overly wide rows.
    PadAndTruncate,
    /// Only pad short rows; leave wider rows untouched.
    PadOnly,
    /// Only truncate wider rows; leave shorter rows untouched.
    TruncateOnly,
}

/// Summary returned by [`align_row_width`] so upper-level engines can track ragged rows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct AlignResult {
    pub original_width: usize,
    pub final_width: usize,
    pub padded_count: usize,
    pub truncated_count: usize,
}

impl AlignResult {
    #[inline]
    pub const fn was_ragged(self) -> bool {
        self.padded_count > 0 || self.truncated_count > 0
    }
}

/// Align `row` to `target_width` according to `mode`.
pub fn align_row_width(
    row: &mut RawRow,
    target_width: usize,
    mode: WidthAlignMode,
) -> AlignResult {
    let original_width = row.len();
    let mut padded_count = 0;
    let mut truncated_count = 0;

    if original_width < target_width
        && matches!(mode, WidthAlignMode::PadAndTruncate | WidthAlignMode::PadOnly)
    {
        padded_count = target_width - original_width;
        row.cells.resize_with(target_width, RawCell::empty);
    } else if original_width > target_width
        && matches!(
            mode,
            WidthAlignMode::PadAndTruncate | WidthAlignMode::TruncateOnly
        )
    {
        truncated_count = original_width - target_width;
        row.cells.truncate(target_width);
    }

    AlignResult {
        original_width,
        final_width: row.len(),
        padded_count,
        truncated_count,
    }
}

/// Stateful streaming operator for vertical forward-fill (`ffill`) on selected columns.
///
/// Useful for grouped commercial reports where category/date values are only printed on
/// the first row of each group. Filled cells are marked with [`CellFlags::WAS_FILLED`].
#[derive(Debug, Clone)]
pub struct ForwardFiller {
    columns: Vec<usize>,
    last_values: Vec<Option<String>>,
    /// Reset remembered values when encountering an empty row.
    pub reset_on_empty_row: bool,
}

impl ForwardFiller {
    /// Create a forward-filler operating on the given 0-based column indices.
    pub fn new(columns: impl IntoIterator<Item = usize>) -> Self {
        let columns: Vec<usize> = columns.into_iter().collect();
        let len = columns.len();
        Self {
            columns,
            last_values: vec![None; len],
            reset_on_empty_row: false,
        }
    }

    pub const fn with_reset_on_empty_row(mut self, reset: bool) -> Self {
        self.reset_on_empty_row = reset;
        self
    }

    /// Clear all remembered column values.
    pub fn reset(&mut self) {
        self.last_values.fill(None);
    }

    /// Apply forward-fill to `row` in-place. Returns the number of cells filled.
    pub fn apply(&mut self, row: &mut RawRow) -> usize {
        if self.reset_on_empty_row && super::filter::is_empty_row(row) {
            self.reset();
            return 0;
        }

        let mut filled = 0;
        for (slot_idx, &col_idx) in self.columns.iter().enumerate() {
            let Some(cell) = row.cells.get_mut(col_idx) else {
                continue;
            };
            if cell.as_str().trim().is_empty() {
                if let Some(ref prev) = self.last_values[slot_idx] {
                    cell.text.clear();
                    cell.text.push_str(prev);
                    cell.flags.insert(CellFlags::WAS_FILLED);
                    filled += 1;
                }
            } else {
                self.last_values[slot_idx] = Some(cell.text.clone());
            }
        }
        filled
    }
}

/// Fill empty cells in `row` from their nearest non-empty left neighbor,
/// marking filled cells with [`CellFlags::WAS_FILLED`]. Returns the number of cells filled.
pub fn horizontal_fill_row(row: &mut RawRow) -> usize {
    let mut last: Option<String> = None;
    let mut filled = 0;

    for cell in &mut row.cells {
        if cell.as_str().trim().is_empty() {
            if let Some(ref prev) = last {
                cell.text.clear();
                cell.text.push_str(prev);
                cell.flags.insert(CellFlags::WAS_FILLED);
                filled += 1;
            }
        } else {
            last = Some(cell.text.clone());
        }
    }

    filled
}
