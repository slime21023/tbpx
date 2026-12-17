use crate::ir::RawRow;

use super::column::{ColumnProfile, ColumnProfiler, ProfilerOptions};
use super::StreamingProfiler;

/// Finalized EDA profile for an entire table.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TableProfile {
    pub row_count: u64,
    pub columns: Vec<ColumnProfile>,
}

/// Multi-column streaming EDA profiler coordinating per-column [`ColumnProfiler`]s.
///
/// Automatically expands when encountering ragged rows wider than previously seen,
/// and supports parallel chunk profiling via [`StreamingProfiler::merge`].
#[derive(Debug, Clone)]
pub struct TableProfiler {
    opts: ProfilerOptions,
    row_count: u64,
    columns: Vec<ColumnProfiler>,
}

impl TableProfiler {
    /// Create an empty table profiler that discovers column count dynamically.
    pub fn new(opts: ProfilerOptions) -> Self {
        Self {
            opts,
            row_count: 0,
            columns: Vec::new(),
        }
    }

    /// Create a table profiler pre-initialized with column header names.
    pub fn with_headers<I, S>(headers: I, opts: ProfilerOptions) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        let columns = headers
            .into_iter()
            .map(|h| ColumnProfiler::new(Some(h.into()), opts.clone()))
            .collect();
        Self {
            opts,
            row_count: 0,
            columns,
        }
    }

    /// Feed a single [`RawRow`] into the profiler.
    ///
    /// If `row` is shorter than the known column count, missing trailing cells are counted
    /// as empty/null. If `row` is wider, new anonymous column profilers are created.
    pub fn feed_row(&mut self, row: &RawRow) {
        if row.len() > self.columns.len() {
            let new_cols = row.len() - self.columns.len();
            for _ in 0..new_cols {
                let mut col = ColumnProfiler::new(None, self.opts.clone());
                // Backfill prior rows as empty for the newly discovered column
                for _ in 0..self.row_count {
                    col.feed_str("");
                }
                self.columns.push(col);
            }
        }

        for (idx, col) in self.columns.iter_mut().enumerate() {
            match row.get(idx) {
                Some(cell) => col.feed_cell(cell),
                None => col.feed_str(""),
            }
        }

        self.row_count += 1;
    }

    #[inline]
    pub const fn row_count(&self) -> u64 {
        self.row_count
    }

    #[inline]
    pub fn column_count(&self) -> usize {
        self.columns.len()
    }
}

impl<'a> StreamingProfiler<&'a RawRow> for TableProfiler {
    type Output = TableProfile;

    fn feed(&mut self, value: &'a RawRow) {
        self.feed_row(value);
    }

    fn merge(&mut self, mut other: Self) {
        // Align column counts before merging
        if other.columns.len() > self.columns.len() {
            let extra = other.columns.len() - self.columns.len();
            for _ in 0..extra {
                let mut col = ColumnProfiler::new(None, self.opts.clone());
                for _ in 0..self.row_count {
                    col.feed_str("");
                }
                self.columns.push(col);
            }
        } else if self.columns.len() > other.columns.len() {
            let extra = self.columns.len() - other.columns.len();
            for _ in 0..extra {
                let mut col = ColumnProfiler::new(None, other.opts.clone());
                for _ in 0..other.row_count {
                    col.feed_str("");
                }
                other.columns.push(col);
            }
        }

        for (dst, src) in self.columns.iter_mut().zip(other.columns) {
            dst.merge(src);
        }
        self.row_count += other.row_count;
    }

    fn finish(self) -> Self::Output {
        let columns = self.columns.into_iter().map(StreamingProfiler::finish).collect();
        TableProfile {
            row_count: self.row_count,
            columns,
        }
    }
}
