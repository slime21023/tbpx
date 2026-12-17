//! Cell-level text normalization and localized null-token detection operators.
//!
//! All cleaners implement [`CellCleaner`] and use zero-copy fast paths ([`crate::ir::CleanOutcome::Unchanged`])
//! when input cells are already clean.
//!
//! ## Example
//!
//! ```rust
//! use tbpx::clean::{CellCleaner, CleanChain};
//! use tbpx::ir::CleanOutcome;
//!
//! let chain = CleanChain::default_commercial();
//! assert_eq!(chain.clean("already clean"), CleanOutcome::Unchanged("already clean"));
//! assert_eq!(chain.clean("　ＮＴ＄　１，０００ ").as_str(), Some("NT$ 1,000"));
//! assert_eq!(chain.clean("不適用"), CleanOutcome::Nullified);
//! ```

pub mod null;
pub mod pipeline;
pub mod whitespace;
pub mod width;

pub use null::{NullCleaner, DEFAULT_ASCII_NULL_TOKENS, DEFAULT_CJK_NULL_TOKENS};
pub use pipeline::{CellCleaner, CleanChain};
pub use whitespace::{
    is_invisible_or_control, normalize_whitespace, strip_invisible_chars, WhitespaceCleaner,
};
pub use width::{
    char_numeric_punct_to_halfwidth, char_to_halfwidth, to_halfwidth, WidthCleaner, WidthMode,
};
