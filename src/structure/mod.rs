//! Streaming-friendly structural normalization operators for dirty commercial reports.
//!
//! - [`window`]: Bounded [`LookaheadWindow`] (for preamble/header inspection) and
//!   [`TrailingWindow`] (for footer/summary inspection) over any [`crate::ir::RowStream`].
//! - [`header`]: Heuristic header detection ([`detect_header_row`]), multi-row header
//!   flattening ([`flatten_multi_headers`]), and column name normalization/deduplication
//!   ([`normalize_header_names`]).
//! - [`filter`]: Empty-row check ([`is_empty_row`]) and commercial subtotal/total row
//!   detection ([`SummaryRowDetector`]).
//! - [`align`]: Ragged-row width alignment ([`align_row_width`]), streaming vertical
//!   forward-fill ([`ForwardFiller`]), and horizontal fill ([`horizontal_fill_row`]).
//!
//! ## Example
//!
//! ```rust
//! use tbpx::ir::RawRow;
//! use tbpx::structure::{flatten_multi_headers, normalize_header_names, HeaderNormOptions};
//!
//! let r0 = RawRow::from_strs(0, ["品項", "Q1", ""]);
//! let r1 = RawRow::from_strs(1, ["品項", "營收", "成本"]);
//! let flat = flatten_multi_headers(&[&r0, &r1], "_");
//! let norm = normalize_header_names(&flat, &HeaderNormOptions::default());
//! assert_eq!(norm, vec!["品項", "Q1_營收", "Q1_成本"]);
//! ```

pub mod align;
pub mod filter;
pub mod header;
pub mod window;

pub use align::{align_row_width, horizontal_fill_row, AlignResult, ForwardFiller, WidthAlignMode};
pub use filter::{is_empty_row, RowFilterStream, SummaryRowDetector, DEFAULT_SUMMARY_KEYWORDS};
pub use header::{
    detect_header_row, flatten_multi_headers, normalize_header_names, rank_header_candidates,
    HeaderCandidate, HeaderNormOptions,
};
pub use window::{LookaheadWindow, TrailingWindow};
