use std::io::{self, ErrorKind, Read};

pub use encoding_rs::Encoding;
use encoding_rs::{CoderResult, Decoder, UTF_8};

/// Default byte sample size (64 KB) used for encoding detection.
pub const DEFAULT_DETECT_SAMPLE_BYTES: usize = 64 * 1024;
const STREAM_RAW_BUF_SIZE: usize = 16 * 1024;
const STREAM_UTF8_BUF_SIZE: usize = 32 * 1024;

/// Result of encoding detection over a byte sample.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectedEncoding {
    pub encoding: &'static Encoding,
    /// Number of leading BOM bytes to strip (`0`, `2`, or `3`).
    pub bom_len: usize,
}

impl DetectedEncoding {
    #[inline]
    pub const fn had_bom(self) -> bool {
        self.bom_len > 0
    }
}

/// Detect text encoding from a leading byte sample.
///
/// Detection order:
/// 1. Explicit BOM (`UTF-8`, `UTF-16LE`, `UTF-16BE`)
/// 2. Valid UTF-8 fast path (tolerating an incomplete multi-byte sequence at the end of the sample)
/// 3. Statistical detection via `chardetng` (strong support for Big5, GBK, Shift-JIS, Windows-1252)
pub fn detect_encoding(sample: &[u8]) -> DetectedEncoding {
    if let Some((enc, bom_len)) = Encoding::for_bom(sample) {
        return DetectedEncoding {
            encoding: enc,
            bom_len,
        };
    }

    if sample.is_empty() {
        return DetectedEncoding {
            encoding: UTF_8,
            bom_len: 0,
        };
    }

    // Fast path: valid UTF-8 (allowing a truncated trailing character at sample boundary)
    if !sample.contains(&0) {
        match std::str::from_utf8(sample) {
            Ok(_) => {
                return DetectedEncoding {
                    encoding: UTF_8,
                    bom_len: 0,
                };
            }
            Err(err) if err.error_len().is_none() => {
                return DetectedEncoding {
                    encoding: UTF_8,
                    bom_len: 0,
                };
            }
            Err(_) => {}
        }
    }

    let mut detector = chardetng::EncodingDetector::new();
    detector.feed(sample, false);
    let encoding = detector.guess(None, true);
    DetectedEncoding {
        encoding,
        bom_len: 0,
    }
}

/// Streaming `Read` adapter that detects (or uses an explicit) encoding, strips any BOM,
/// and emits UTF-8 bytes in constant memory.
///
/// When the input is already UTF-8, this reader bypasses the decoder completely after draining
/// the initial peek buffer.
pub struct TranscodingReader<R> {
    inner: R,
    detected: DetectedEncoding,
    raw_buf: Vec<u8>,
    raw_pos: usize,
    raw_len: usize,
    eof: bool,
    decoder: Option<Decoder>,
    decoder_flushed: bool,
    utf8_buf: Vec<u8>,
    utf8_pos: usize,
    utf8_len: usize,
}

impl<R: Read> TranscodingReader<R> {
    /// Create a transcoding reader that auto-detects encoding using the default 64 KB sample.
    pub fn new(inner: R) -> io::Result<Self> {
        Self::with_sample_size(inner, DEFAULT_DETECT_SAMPLE_BYTES)
    }

    /// Create a transcoding reader that auto-detects encoding using a custom sample size.
    pub fn with_sample_size(mut inner: R, sample_size: usize) -> io::Result<Self> {
        let cap = sample_size.max(STREAM_RAW_BUF_SIZE);
        let mut raw_buf = vec![0u8; cap];
        let mut raw_len = 0;
        let mut eof = false;

        while raw_len < sample_size {
            match inner.read(&mut raw_buf[raw_len..sample_size]) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => raw_len += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }

        let detected = detect_encoding(&raw_buf[..raw_len]);
        let raw_pos = detected.bom_len.min(raw_len);
        let (decoder, utf8_buf) = if detected.encoding == UTF_8 {
            (None, Vec::new())
        } else {
            (
                Some(detected.encoding.new_decoder_without_bom_handling()),
                vec![0u8; STREAM_UTF8_BUF_SIZE],
            )
        };

        Ok(Self {
            inner,
            detected,
            raw_buf,
            raw_pos,
            raw_len,
            eof,
            decoder,
            decoder_flushed: false,
            utf8_buf,
            utf8_pos: 0,
            utf8_len: 0,
        })
    }

    /// Create a transcoding reader with an explicitly specified encoding (still strips matching BOM).
    pub fn with_encoding(mut inner: R, encoding: &'static Encoding) -> io::Result<Self> {
        let mut raw_buf = vec![0u8; STREAM_RAW_BUF_SIZE];
        let mut raw_len = 0;
        let mut eof = false;

        // Read up to 4 bytes to check for a BOM
        while raw_len < 4 {
            match inner.read(&mut raw_buf[raw_len..4]) {
                Ok(0) => {
                    eof = true;
                    break;
                }
                Ok(n) => raw_len += n,
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }

        let bom_len = match Encoding::for_bom(&raw_buf[..raw_len]) {
            Some((bom_enc, len)) if bom_enc == encoding => len,
            _ => 0,
        };
        let detected = DetectedEncoding { encoding, bom_len };
        let raw_pos = bom_len.min(raw_len);
        let (decoder, utf8_buf) = if encoding == UTF_8 {
            (None, Vec::new())
        } else {
            (
                Some(encoding.new_decoder_without_bom_handling()),
                vec![0u8; STREAM_UTF8_BUF_SIZE],
            )
        };

        Ok(Self {
            inner,
            detected,
            raw_buf,
            raw_pos,
            raw_len,
            eof,
            decoder,
            decoder_flushed: false,
            utf8_buf,
            utf8_pos: 0,
            utf8_len: 0,
        })
    }

    #[inline]
    pub const fn detected_encoding(&self) -> DetectedEncoding {
        self.detected
    }

    #[inline]
    pub fn into_inner(self) -> R {
        self.inner
    }

    fn refill_raw(&mut self) -> io::Result<()> {
        // Preserve any unread tail bytes (e.g. incomplete multi-byte character)
        let leftover = self.raw_len - self.raw_pos;
        if leftover > 0 && self.raw_pos > 0 {
            self.raw_buf.copy_within(self.raw_pos..self.raw_len, 0);
        }
        self.raw_pos = 0;
        self.raw_len = leftover;

        if self.raw_len == self.raw_buf.len() {
            self.raw_buf.resize(self.raw_buf.len() * 2, 0);
        }

        loop {
            match self.inner.read(&mut self.raw_buf[self.raw_len..]) {
                Ok(0) => {
                    self.eof = true;
                    return Ok(());
                }
                Ok(n) => {
                    self.raw_len += n;
                    return Ok(());
                }
                Err(e) if e.kind() == ErrorKind::Interrupted => continue,
                Err(e) => return Err(e),
            }
        }
    }
}

impl<R: Read> Read for TranscodingReader<R> {
    fn read(&mut self, out: &mut [u8]) -> io::Result<usize> {
        if out.is_empty() {
            return Ok(0);
        }

        // Fast path: UTF-8 passthrough (zero transcoding overhead)
        if self.decoder.is_none() {
            if self.raw_pos < self.raw_len {
                let avail = self.raw_len - self.raw_pos;
                let n = avail.min(out.len());
                out[..n].copy_from_slice(&self.raw_buf[self.raw_pos..self.raw_pos + n]);
                self.raw_pos += n;
                return Ok(n);
            }
            if self.eof {
                return Ok(0);
            }
            return self.inner.read(out);
        }

        // Transcoding path
        loop {
            if self.utf8_pos < self.utf8_len {
                let avail = self.utf8_len - self.utf8_pos;
                let n = avail.min(out.len());
                out[..n].copy_from_slice(&self.utf8_buf[self.utf8_pos..self.utf8_pos + n]);
                self.utf8_pos += n;
                return Ok(n);
            }

            self.utf8_pos = 0;
            self.utf8_len = 0;

            if self.raw_pos == self.raw_len && !self.eof {
                self.refill_raw()?;
            }

            if self.raw_pos == self.raw_len && self.eof && self.decoder_flushed {
                return Ok(0);
            }

            let decoder = self.decoder.as_mut().expect("decoder initialized");
            let (result, read, written, _had_errors) = decoder.decode_to_utf8(
                &self.raw_buf[self.raw_pos..self.raw_len],
                &mut self.utf8_buf,
                self.eof,
            );
            self.raw_pos += read;
            self.utf8_len = written;

            if self.eof && result == CoderResult::InputEmpty {
                self.decoder_flushed = true;
            }

            if self.utf8_len > 0 {
                continue;
            }

            if self.eof && self.decoder_flushed {
                return Ok(0);
            }

            // Decoder consumed 0 or partial bytes without producing output (split multi-byte char)
            if !self.eof {
                self.refill_raw()?;
            }
        }
    }
}
