//! # `tbpx` — Tabular Dirty Data Preprocessing Primitives
//!
//! `tbpx` is a lightweight, framework-agnostic, pure-Rust library of low-level
//! primitives for cleaning, normalizing, parsing, and profiling dirty tabular data,
//! with first-class support for CJK / Taiwanese commercial reports (CSV and `.xlsx`).
//!
//! ## Design Philosophy
//!
//! - **Primitives over Framework**: Composable detectors, cleaners, parsers, and
//!   streaming adapters rather than an opinionated black-box pipeline.
//! - **Streaming-First & GB-Scale**: Constant-memory [`RowStream`] with buffer reuse
//!   ([`RowStream::read_row_into`]), bounded lookahead ([`structure::LookaheadWindow`]),
//!   and two-pass streaming `.xlsx` with live merged-cell expansion.
//! - **Exact Financial Precision**: Uses [`rust_decimal::Decimal`] directly in [`TypedValue`].
//! - **CJK Commercial Reports First-Class**: Big5/GBK transcoding, full-width/half-width,
//!   ROC calendar (`民國113年5月1日`, `113/05/01`), accounting negatives `(1,234)`, and
//!   CJK numeric units (`萬`, `億`, `兆`).
//!
//! ## Modules
//!
//! - [`ir`] — Lightweight two-layer IR (`RawCell`/`RawRow` and `TypedValue`),
//!   [`RowStream`], [`RowStreamExt`], and typed outcomes.
//! - [`ingest`] *(features: `csv`, `encoding`, `xlsx`)* — Streaming encoding detection/transcoding,
//!   fault-tolerant CSV reader, and two-pass streaming `.xlsx` workbook reader.
//! - [`structure`] — Bounded lookahead/trailing windows, header detection, multi-header
//!   flattening, empty/summary row filtering, width alignment, and forward-fill.
//! - [`clean`] — Invisible/control character stripping, whitespace normalization,
//!   full-width to half-width conversion, and localized null-token matching.
//! - [`parse`] — Dirty number, date/ROC, and boolean parsers plus schema-driven [`parse::CellParser`].
//! - [`profile`] — Single-pass, bounded-memory, parallel-mergeable streaming EDA profilers.
//!
//! ## Quick Example
//!
//! ```rust
//! use std::str::FromStr;
//! use tbpx::clean::{CellCleaner, CleanChain};
//! use tbpx::ir::{Decimal, ParseOutcome, SimpleDate, TypedValue, ValueType};
//! use tbpx::parse::{parse_as, ParseConfig};
//!
//! // 1. Clean invisible/full-width text and detect localized null tokens
//! let cleaner = CleanChain::default_commercial();
//! assert_eq!(cleaner.clean("\u{FEFF}\u{3000}Ｎ／Ａ ").as_str(), None);
//!
//! // 2. Parse dirty commercial values with exact Decimal precision and ROC calendar
//! let cfg = ParseConfig::default();
//! assert_eq!(
//!     parse_as("(NT$ 1,250.50)", ValueType::Decimal, &cfg),
//!     ParseOutcome::Parsed(TypedValue::Decimal(Decimal::from_str("-1250.5").unwrap()))
//! );
//! assert_eq!(
//!     parse_as("民國113年5月1日", ValueType::Date, &cfg),
//!     ParseOutcome::Parsed(TypedValue::Date(SimpleDate::new(2024, 5, 1).unwrap()))
//! );
//! ```
//!
//! ## Cargo Feature Flags
//!
//! | Feature | Default | Purpose |
//! | :--- | :---: | :--- |
//! | `encoding` | Yes | UTF-8/BOM/Big5/GBK/UTF-16 detection and streaming transcoding |
//! | `csv` | Yes | Zero-dependency fault-tolerant streaming CSV reader |
//! | `xlsx` | No | Two-pass streaming `.xlsx` reader with live merged-cell expansion |
//! | `serde` | No | `Serialize`/`Deserialize` on IR, profiles, and option structs (ISO strings for dates) |
//! | `chrono` | No | Bidirectional conversions between `SimpleDate`/`SimpleDateTime` and `chrono` |

pub mod clean;
#[cfg(any(feature = "csv", feature = "encoding", feature = "xlsx"))]
pub mod ingest;
pub mod ir;
pub mod parse;
pub mod profile;
pub mod structure;

pub use ir::{
    CellFlags, CleanOutcome, Decimal, ParseFailReason, ParseOutcome, RawCell, RawRow, RowBatch,
    RowStream, RowStreamExt, SimpleDate, SimpleDateTime, TbpxError, TypedValue, ValueType,
};
