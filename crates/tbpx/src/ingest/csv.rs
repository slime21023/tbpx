use std::io::{ErrorKind, Read};

use crate::ir::{CellFlags, RawCell, RawRow, RowStream, TbpxError};

const DEFAULT_BUF_SIZE: usize = 64 * 1024;
const DEFAULT_MAX_FIELD_BYTES: usize = 16 * 1024 * 1024; // 16 MB runaway-quote guard

/// Candidate delimiters evaluated by [`infer_delimiter`].
pub const CANDIDATE_DELIMITERS: &[u8] = b",\t;|";

/// Configuration for [`CsvReader`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct CsvOptions {
    /// Explicit field delimiter, or `None` to auto-infer from the leading buffer.
    pub delimiter: Option<u8>,
    /// Quote character (default `b'"'`).
    pub quote: u8,
    /// Interpret `""` inside quoted fields as a literal `"` (default `true`).
    pub escape_quote_doubling: bool,
    /// Recover gracefully from broken quotes, stray characters after closing quotes,
    /// and unclosed quotes at EOF instead of returning an error (default `true`).
    pub fault_tolerant_quotes: bool,
    /// Maximum byte length of a single field before truncation (`CellFlags::WAS_TRUNCATED`).
    /// Protects GB-scale streams from OOM when encountering an unclosed quote.
    pub max_field_bytes: usize,
    /// Internal read buffer size in bytes (default 64 KB).
    pub buffer_size: usize,
}

impl Default for CsvOptions {
    fn default() -> Self {
        Self {
            delimiter: None,
            quote: b'"',
            escape_quote_doubling: true,
            fault_tolerant_quotes: true,
            max_field_bytes: DEFAULT_MAX_FIELD_BYTES,
            buffer_size: DEFAULT_BUF_SIZE,
        }
    }
}

impl CsvOptions {
    pub const fn with_delimiter(mut self, delimiter: u8) -> Self {
        self.delimiter = Some(delimiter);
        self
    }

    pub const fn with_max_field_bytes(mut self, max_bytes: usize) -> Self {
        self.max_field_bytes = max_bytes;
        self
    }
}

/// Infer the most likely CSV delimiter (`,`, `\t`, `;`, `|`) from a leading byte sample.
///
/// Respects quoted regions so delimiters inside `"..."` are ignored.
/// Defaults to `b','` when no delimiter is clearly dominant.
pub fn infer_delimiter(sample: &[u8], quote: u8) -> u8 {
    let mut best_delim = b',';
    let mut best_score: u64 = 0;

    for &cand in CANDIDATE_DELIMITERS {
        let mut counts: Vec<usize> = Vec::with_capacity(32);
        let mut in_quotes = false;
        let mut line_count: usize = 0;
        let mut line_has_bytes = false;

        let mut i = 0;
        while i < sample.len() && counts.len() < 32 {
            let b = sample[i];
            if in_quotes {
                if b == quote {
                    if i + 1 < sample.len() && sample[i + 1] == quote {
                        i += 2;
                        continue;
                    }
                    in_quotes = false;
                }
            } else if b == quote {
                in_quotes = true;
                line_has_bytes = true;
            } else if b == cand {
                line_count += 1;
                line_has_bytes = true;
            } else if b == b'\n' || b == b'\r' {
                if b == b'\r' && i + 1 < sample.len() && sample[i + 1] == b'\n' {
                    i += 1;
                }
                if line_has_bytes {
                    counts.push(line_count);
                    line_count = 0;
                    line_has_bytes = false;
                }
            } else if !b.is_ascii_whitespace() {
                line_has_bytes = true;
            }
            i += 1;
        }

        if line_has_bytes && counts.len() < 32 {
            counts.push(line_count);
        }

        let non_zero: Vec<usize> = counts.iter().copied().filter(|&c| c > 0).collect();
        if non_zero.is_empty() {
            continue;
        }

        // Find modal delimiter count among lines that have at least one delimiter
        let mut mode_freq: usize = 0;
        for &c in &non_zero {
            let freq = non_zero.iter().filter(|&&x| x == c).count();
            if freq > mode_freq {
                mode_freq = freq;
            }
        }

        // Score rewards consistency across lines and number of matching lines
        let total = counts.len().max(1) as u64;
        let consistency = (mode_freq as u64 * 1000) / total;
        let score = consistency * (mode_freq as u64) + (non_zero.len() as u64);

        if score > best_score {
            best_score = score;
            best_delim = cand;
        }
    }

    best_delim
}

/// Fault-tolerant, constant-memory streaming CSV reader.
///
/// Implements [`RowStream`] with an allocation-reusing [`RowStream::read_row_into`]
/// suitable for GB-scale dirty CSV files.
pub struct CsvReader<R> {
    inner: R,
    opts: CsvOptions,
    delimiter: u8,
    buf: Vec<u8>,
    pos: usize,
    len: usize,
    eof: bool,
    row_index: u64,
    field_buf: Vec<u8>,
}

impl<R: Read> CsvReader<R> {
    /// Create a streaming CSV reader over any `Read` source (assumed UTF-8 or lossy UTF-8).
    pub fn new(mut inner: R, opts: CsvOptions) -> Result<Self, TbpxError> {
        let buf_size = opts.buffer_size.max(4096);
        let mut buf = vec![0u8; buf_size];
        let mut len = 0;
        let mut eof = false;

        // Fill initial buffer (needed for delimiter inference and fast start)
        while len < buf_size {
            match inner.read(&mut buf[len..]) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => len += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(TbpxError::Io(e)),
            }
        }

        // Strip UTF-8 BOM if caller passed raw UTF-8 stream without TranscodingReader
        let pos = if len >= 3 && &buf[..3] == b"\xEF\xBB\xBF" {
            3
        } else {
            0
        };

        let delimiter = match opts.delimiter {
            Some(d) => d,
            None => infer_delimiter(&buf[pos..len], opts.quote),
        };

        Ok(Self {
            inner,
            opts,
            delimiter,
            buf,
            pos,
            len,
            eof,
            row_index: 0,
            field_buf: Vec::with_capacity(256),
        })
    }

    /// Return the active delimiter (either explicitly configured or auto-inferred).
    #[inline]
    pub const fn delimiter(&self) -> u8 {
        self.delimiter
    }

    #[inline]
    pub fn into_inner(self) -> R {
        self.inner
    }

    #[inline]
    fn fill_buf(&mut self) -> Result<usize, TbpxError> {
        if self.pos < self.len {
            return Ok(self.len - self.pos);
        }
        if self.eof {
            return Ok(0);
        }
        self.pos = 0;
        self.len = 0;
        loop {
            match self.inner.read(&mut self.buf) {
                Ok(0) => {
                    self.eof = true;
                    return Ok(0);
                }
                Ok(n) => {
                    self.len = n;
                    return Ok(n);
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(TbpxError::Io(e)),
            }
        }
    }

    #[inline]
    fn peek_byte(&mut self) -> Result<Option<u8>, TbpxError> {
        if self.pos < self.len || self.fill_buf()? > 0 {
            Ok(Some(self.buf[self.pos]))
        } else {
            Ok(None)
        }
    }

    #[inline]
    fn next_byte(&mut self) -> Result<Option<u8>, TbpxError> {
        if self.pos < self.len || self.fill_buf()? > 0 {
            let b = self.buf[self.pos];
            self.pos += 1;
            Ok(Some(b))
        } else {
            Ok(None)
        }
    }

    #[inline]
    fn push_field_byte(&mut self, b: u8, flags: &mut CellFlags) {
        if b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r') {
            flags.insert(CellFlags::HAS_CONTROL_CHARS);
        }
        if self.field_buf.len() < self.opts.max_field_bytes {
            self.field_buf.push(b);
        } else {
            flags.insert(CellFlags::WAS_TRUNCATED);
        }
    }

    fn commit_cell(&mut self, out: &mut RawRow, col_idx: usize, flags: CellFlags) {
        let cell = if col_idx < out.cells.len() {
            let c = &mut out.cells[col_idx];
            c.text.clear();
            c.flags = flags;
            c
        } else {
            out.cells.push(RawCell::with_flags(String::new(), flags));
            out.cells.last_mut().expect("just pushed")
        };

        match std::str::from_utf8(&self.field_buf) {
            Ok(s) => cell.text.push_str(s),
            Err(_) => {
                let lossy = String::from_utf8_lossy(&self.field_buf);
                cell.text.push_str(&lossy);
            }
        }
        self.field_buf.clear();
    }

    /// Consume a trailing `\n` following `\r` (CRLF handling).
    #[inline]
    fn consume_lf_if_present(&mut self) -> Result<(), TbpxError> {
        if self.peek_byte()? == Some(b'\n') {
            let _ = self.next_byte()?;
        }
        Ok(())
    }

    /// Read bytes into `field_buf` until the active delimiter, newline, or EOF.
    /// Returns `Ok(true)` if the row ended (newline or EOF), or `Ok(false)` if ended by delimiter.
    fn read_until_field_end(&mut self, flags: &mut CellFlags) -> Result<bool, TbpxError> {
        let delim = self.delimiter;
        loop {
            let Some(b) = self.next_byte()? else {
                return Ok(true);
            };
            if b == delim {
                return Ok(false);
            }
            if b == b'\n' {
                return Ok(true);
            }
            if b == b'\r' {
                self.consume_lf_if_present()?;
                return Ok(true);
            }
            self.push_field_byte(b, flags);
        }
    }

    /// Read a quoted field (after the opening quote has already been consumed).
    /// Returns `Ok(true)` if the row ended immediately after this field.
    fn read_quoted_field(
        &mut self,
        row_index: u64,
        flags: &mut CellFlags,
    ) -> Result<bool, TbpxError> {
        let delim = self.delimiter;
        let quote = self.opts.quote;

        loop {
            let Some(b) = self.next_byte()? else {
                if !self.opts.fault_tolerant_quotes {
                    return Err(TbpxError::Structure(format!(
                        "unclosed quote at row {row_index}"
                    )));
                }
                return Ok(true);
            };

            if b != quote {
                self.push_field_byte(b, flags);
                continue;
            }

            match self.peek_byte()? {
                Some(next) if next == quote && self.opts.escape_quote_doubling => {
                    let _ = self.next_byte()?;
                    self.push_field_byte(quote, flags);
                }
                Some(next) if next == delim => {
                    let _ = self.next_byte()?;
                    return Ok(false);
                }
                Some(b'\n') => {
                    let _ = self.next_byte()?;
                    return Ok(true);
                }
                Some(b'\r') => {
                    let _ = self.next_byte()?;
                    self.consume_lf_if_present()?;
                    return Ok(true);
                }
                None => return Ok(true),
                Some(_) => {
                    if !self.opts.fault_tolerant_quotes {
                        return Err(TbpxError::Structure(format!(
                            "unexpected character after closing quote at row {row_index}"
                        )));
                    }
                    // Leniently append stray characters until delimiter or newline
                    return self.read_until_field_end(flags);
                }
            }
        }
    }
}

#[cfg(feature = "encoding")]
impl<R: Read> CsvReader<super::encoding::TranscodingReader<R>> {
    /// Convenience constructor combining auto encoding detection/transcoding (UTF-8/Big5/GBK)
    /// with fault-tolerant streaming CSV reading.
    pub fn from_reader_auto_encoding(inner: R, opts: CsvOptions) -> Result<Self, TbpxError> {
        let transcoded = super::encoding::TranscodingReader::new(inner)?;
        Self::new(transcoded, opts)
    }

    /// Return the encoding detected by the underlying [`super::encoding::TranscodingReader`].
    #[inline]
    pub fn detected_encoding(&self) -> super::encoding::DetectedEncoding {
        self.inner.detected_encoding()
    }
}

impl<R: Read> RowStream for CsvReader<R> {
    type Error = TbpxError;

    fn next_row(&mut self) -> Result<Option<RawRow>, Self::Error> {
        let mut row = RawRow::default();
        if self.read_row_into(&mut row)? {
            Ok(Some(row))
        } else {
            Ok(None)
        }
    }

    fn read_row_into(&mut self, out: &mut RawRow) -> Result<bool, Self::Error> {
        if self.peek_byte()?.is_none() {
            out.clear();
            return Ok(false);
        }

        out.row_index = self.row_index;
        self.row_index += 1;

        let delim = self.delimiter;
        let quote = self.opts.quote;
        let mut col_idx: usize = 0;

        loop {
            self.field_buf.clear();
            let mut flags = CellFlags::NONE;

            let Some(first) = self.next_byte()? else {
                // Reached EOF immediately after a delimiter (e.g. `a,b,`)
                if col_idx > 0 {
                    self.commit_cell(out, col_idx, flags);
                    col_idx += 1;
                }
                break;
            };

            if first == b'\n' || first == b'\r' {
                if first == b'\r' {
                    self.consume_lf_if_present()?;
                }
                if col_idx > 0 {
                    // Trailing delimiter before newline (`a,b,\n`); blank lines stay 0 cells
                    self.commit_cell(out, col_idx, flags);
                    col_idx += 1;
                }
                break;
            }

            if first == delim {
                self.commit_cell(out, col_idx, flags);
                col_idx += 1;
                continue;
            }

            let row_done = if first == quote {
                self.read_quoted_field(out.row_index, &mut flags)?
            } else {
                self.push_field_byte(first, &mut flags);
                self.read_until_field_end(&mut flags)?
            };

            self.commit_cell(out, col_idx, flags);
            col_idx += 1;
            if row_done {
                break;
            }
        }

        out.cells.truncate(col_idx);
        Ok(true)
    }
}
