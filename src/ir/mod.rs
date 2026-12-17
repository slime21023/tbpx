//! Lightweight two-layer Intermediate Representation (IR), streaming traits, and errors.
//!
//! - **Raw layer**: [`RawCell`], [`CellFlags`], [`RawRow`], [`RowBatch`] — preserves raw
//!   text, provenance flags, and ragged column counts before schema normalization.
//! - **Typed layer**: [`TypedValue`], [`ValueType`], [`Decimal`], [`SimpleDate`],
//!   [`SimpleDateTime`] — strongly-typed values after cleaning and parsing.
//! - **Streaming**: [`RowStream`] and [`RowStreamExt`] (`.filter_rows()`, `.map_rows()`,
//!   `.batches()`) for constant-memory GB-scale pipelines.
//! - **Outcomes**: [`CleanOutcome`] and [`ParseOutcome`] expose cell-level status so
//!   upper-level services can implement custom auditing or quarantine without coupling `tbpx`
//!   to a reporting framework.

pub mod cell;
#[cfg(feature = "chrono")]
pub mod chrono_interop;
pub mod error;
pub mod row;
pub mod value;

pub use cell::{CellFlags, CleanOutcome, ParseOutcome, RawCell};
pub use error::{ParseFailReason, TbpxError};
pub use row::{FilterRows, MapRows, RawRow, RowBatch, RowBatchStream, RowStream, RowStreamExt};
pub use value::{Decimal, SimpleDate, SimpleDateTime, TypedValue, ValueType};
