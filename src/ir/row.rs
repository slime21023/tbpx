use super::cell::RawCell;

/// A single raw row from a tabular source, allowing ragged column counts.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RawRow {
    /// 0-based original row index in the source file (`u64` supports GB-scale files).
    pub row_index: u64,
    pub cells: Vec<RawCell>,
}

impl RawRow {
    #[inline]
    pub fn new(row_index: u64, cells: Vec<RawCell>) -> Self {
        Self { row_index, cells }
    }

    pub fn from_strs<I, S>(row_index: u64, iter: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            row_index,
            cells: iter.into_iter().map(RawCell::new).collect(),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.cells.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.cells.is_empty()
    }

    #[inline]
    pub fn get(&self, col_idx: usize) -> Option<&RawCell> {
        self.cells.get(col_idx)
    }

    #[inline]
    pub fn push(&mut self, cell: RawCell) {
        self.cells.push(cell);
    }

    #[inline]
    pub fn clear(&mut self) {
        self.row_index = 0;
        self.cells.clear();
    }
}

/// Fixed-size or bounded batch of raw rows for chunked streaming pipelines.
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct RowBatch {
    pub rows: Vec<RawRow>,
}

impl RowBatch {
    #[inline]
    pub fn with_capacity(capacity: usize) -> Self {
        Self {
            rows: Vec::with_capacity(capacity),
        }
    }

    #[inline]
    pub fn len(&self) -> usize {
        self.rows.len()
    }

    #[inline]
    pub fn is_empty(&self) -> bool {
        self.rows.is_empty()
    }

    #[inline]
    pub fn clear(&mut self) {
        self.rows.clear();
    }
}

/// Streaming source of [`RawRow`] records.
///
/// Implemented by CSV, XLSX, and custom adapters. Provides [`read_row_into`](RowStream::read_row_into)
/// so GB-scale pipelines can reuse row buffers and minimize heap allocations.
pub trait RowStream {
    type Error;

    /// Read the next row, returning `Ok(None)` at EOF.
    fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error>;

    /// Read the next row into an existing buffer, returning `Ok(true)` if a row was read
    /// or `Ok(false)` at EOF.
    fn read_row_into(&mut self, buf: &mut RawRow) -> Result<bool, Self::Error> {
        match self.next_row()? {
            Some(row) => {
                *buf = row;
                Ok(true)
            }
            None => {
                buf.clear();
                Ok(false)
            }
        }
    }
}

/// Extension combinators for composing [`RowStream`] pipelines ergonomically.
pub trait RowStreamExt: RowStream + Sized {
    /// Keep only rows matching `predicate` (reuses row buffers in `read_row_into`).
    fn filter_rows<F>(self, predicate: F) -> FilterRows<Self, F>
    where
        F: FnMut(&RawRow) -> bool,
    {
        FilterRows {
            inner: self,
            predicate,
        }
    }

    /// Mutate each row in-place as it streams through (zero extra row allocation).
    fn map_rows<F>(self, f: F) -> MapRows<Self, F>
    where
        F: FnMut(&mut RawRow),
    {
        MapRows { inner: self, f }
    }

    /// Group streamed rows into fixed-size [`RowBatch`] chunks (for batch or parallel processing).
    fn batches(self, batch_size: usize) -> RowBatchStream<Self> {
        RowBatchStream {
            inner: self,
            batch_size: batch_size.max(1),
            done: false,
        }
    }
}

impl<S: RowStream> RowStreamExt for S {}

/// Streaming adapter created by [`RowStreamExt::filter_rows`].
pub struct FilterRows<S, F> {
    inner: S,
    predicate: F,
}

impl<S, F> RowStream for FilterRows<S, F>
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

/// Streaming adapter created by [`RowStreamExt::map_rows`].
pub struct MapRows<S, F> {
    inner: S,
    f: F,
}

impl<S, F> RowStream for MapRows<S, F>
where
    S: RowStream,
    F: FnMut(&mut RawRow),
{
    type Error = S::Error;

    fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error> {
        match self.inner.next_row()? {
            Some(mut row) => {
                (self.f)(&mut row);
                Ok(Some(row))
            }
            None => Ok(None),
        }
    }

    fn read_row_into(&mut self, buf: &mut RawRow) -> Result<bool, Self::Error> {
        if self.inner.read_row_into(buf)? {
            (self.f)(buf);
            Ok(true)
        } else {
            Ok(false)
        }
    }
}

/// Chunked batch reader created by [`RowStreamExt::batches`].
pub struct RowBatchStream<S> {
    inner: S,
    batch_size: usize,
    done: bool,
}

impl<S: RowStream> RowBatchStream<S> {
    /// Read the next [`RowBatch`] of up to `batch_size` rows, returning `Ok(None)` at EOF.
    pub fn next_batch(&mut self) -> Result<Option<RowBatch>, S::Error> {
        if self.done {
            return Ok(None);
        }
        let mut batch = RowBatch::with_capacity(self.batch_size);
        for _ in 0..self.batch_size {
            match self.inner.next_row()? {
                Some(row) => batch.rows.push(row),
                None => {
                    self.done = true;
                    break;
                }
            }
        }
        if batch.is_empty() {
            Ok(None)
        } else {
            Ok(Some(batch))
        }
    }
}
