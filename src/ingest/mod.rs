//! Fault-tolerant streaming tabular readers and encoding transcoders.
//!
//! Enabled via feature flags:
//! - `encoding`: [`encoding::detect_encoding`] and constant-memory [`encoding::TranscodingReader`]
//!   (UTF-8/BOM, Big5, GBK, UTF-16LE/BE, Shift-JIS).
//! - `csv`: Delimiter inference ([`csv::infer_delimiter`]) and zero-dependency fault-tolerant
//!   [`csv::CsvReader`] supporting broken quotes, ragged rows, and buffer reuse.
//! - `xlsx`: Two-pass streaming [`xlsx::XlsxWorkbook`] / [`xlsx::XlsxSheetReader`] with
//!   live merged-cell expansion and Excel serial date formatting.

#[cfg(feature = "csv")]
pub mod csv;
#[cfg(feature = "encoding")]
pub mod encoding;
#[cfg(feature = "xlsx")]
pub mod xlsx;

#[cfg(feature = "csv")]
pub use csv::{infer_delimiter, CsvOptions, CsvReader, CANDIDATE_DELIMITERS};
#[cfg(feature = "encoding")]
pub use encoding::{
    detect_encoding, DetectedEncoding, Encoding, TranscodingReader, DEFAULT_DETECT_SAMPLE_BYTES,
};
#[cfg(feature = "xlsx")]
pub use xlsx::{
    format_excel_serial_date, parse_cell_ref, MergeRange, SheetInfo, XlsxOptions, XlsxSheetReader,
    XlsxWorkbook,
};
