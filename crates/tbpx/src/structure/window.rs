use std::collections::VecDeque;

use crate::ir::{RawRow, RowStream};

/// Bounded lookahead buffer over any [`RowStream`].
///
/// Reads up to `capacity` leading rows so upper-level engines can inspect preamble lines,
/// detect headers, or run initial profiling, then seamlessly continues streaming all
/// remaining rows in constant memory.
pub struct LookaheadWindow<S> {
    inner: S,
    buffer: Vec<RawRow>,
    cursor: usize,
}

impl<S: RowStream> LookaheadWindow<S> {
    /// Fill a lookahead window with up to `max_rows` from `inner`.
    pub fn fill(mut inner: S, max_rows: usize) -> Result<Self, S::Error> {
        let mut buffer = Vec::with_capacity(max_rows.min(1024));
        for _ in 0..max_rows {
            match inner.next_row()? {
                Some(row) => buffer.push(row),
                None => break,
            }
        }
        Ok(Self {
            inner,
            buffer,
            cursor: 0,
        })
    }

    /// Inspect all currently buffered (unconsumed) rows.
    #[inline]
    pub fn peek_rows(&self) -> &[RawRow] {
        &self.buffer[self.cursor..]
    }

    /// Number of unconsumed rows remaining in the lookahead buffer.
    #[inline]
    pub fn buffered_len(&self) -> usize {
        self.buffer.len().saturating_sub(self.cursor)
    }

    /// Skip `count` rows from the front of the window (and from `inner` if `count` exceeds
    /// the buffered rows). Returns the actual number of rows skipped.
    pub fn skip_rows(&mut self, count: usize) -> Result<usize, S::Error> {
        let avail = self.buffered_len();
        if count <= avail {
            self.cursor += count;
            if self.cursor == self.buffer.len() {
                self.buffer.clear();
                self.cursor = 0;
            }
            return Ok(count);
        }

        // Exhaust buffer first, then skip directly on inner stream
        let mut skipped = avail;
        self.buffer.clear();
        self.cursor = 0;

        let mut scratch = RawRow::default();
        while skipped < count {
            if !self.inner.read_row_into(&mut scratch)? {
                break;
            }
            skipped += 1;
        }
        Ok(skipped)
    }

    #[inline]
    pub fn into_inner(self) -> S {
        self.inner
    }
}

impl<S: RowStream> RowStream for LookaheadWindow<S> {
    type Error = S::Error;

    fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error> {
        if self.cursor < self.buffer.len() {
            let row = std::mem::take(&mut self.buffer[self.cursor]);
            self.cursor += 1;
            if self.cursor == self.buffer.len() {
                self.buffer.clear();
                self.cursor = 0;
            }
            return Ok(Some(row));
        }
        self.inner.next_row()
    }

    fn read_row_into(&mut self, buf: &mut RawRow) -> Result<bool, Self::Error> {
        if self.cursor < self.buffer.len() {
            *buf = std::mem::take(&mut self.buffer[self.cursor]);
            self.cursor += 1;
            if self.cursor == self.buffer.len() {
                self.buffer.clear();
                self.cursor = 0;
            }
            return Ok(true);
        }
        self.inner.read_row_into(buf)
    }
}

/// Bounded trailing-row ring buffer over a [`RowStream`].
///
/// Delays emission by `trailing_size` rows so upper-level engines can inspect or discard
/// footer/summary/note rows at the end of a GB-scale file without loading the entire file.
pub struct TrailingWindow<S> {
    inner: S,
    trailing_size: usize,
    ring: VecDeque<RawRow>,
    eof: bool,
}

impl<S: RowStream> TrailingWindow<S> {
    /// Wrap `inner` and buffer up to `trailing_size` rows before emitting.
    pub fn new(inner: S, trailing_size: usize) -> Self {
        Self {
            inner,
            trailing_size,
            ring: VecDeque::with_capacity(trailing_size.saturating_add(1)),
            eof: false,
        }
    }

    /// Pull the next non-trailing row. Returns `Ok(None)` once EOF is reached;
    /// the final `<= trailing_size` rows remain accessible via [`trailing_rows`](Self::trailing_rows)
    /// or [`into_trailing_rows`](Self::into_trailing_rows).
    pub fn next_body_row(&mut self) -> Result<Option<RawRow>, S::Error> {
        if self.eof {
            return Ok(None);
        }

        while self.ring.len() <= self.trailing_size {
            match self.inner.next_row()? {
                Some(row) => self.ring.push_back(row),
                None => {
                    self.eof = true;
                    return Ok(None);
                }
            }
        }

        Ok(self.ring.pop_front())
    }

    /// Inspect the currently buffered trailing rows (valid once [`next_body_row`](Self::next_body_row) returns `None`).
    #[inline]
    pub fn trailing_rows(&self) -> &VecDeque<RawRow> {
        &self.ring
    }

    /// Consume the window and return the buffered trailing rows.
    #[inline]
    pub fn into_trailing_rows(self) -> VecDeque<RawRow> {
        self.ring
    }
}
