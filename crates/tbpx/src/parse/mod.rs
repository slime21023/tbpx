//! Dirty commercial-report value parsers (numbers, dates/ROC calendar, booleans)
//! and schema-driven [`CellParser`] abstractions.
//!
//! - [`number`]: Thousands separators, currency symbols (`NT$`, `$`, `新台幣`, `元`, plus custom),
//!   accounting parentheses `(1,234)`, percentages, and CJK units (`萬`, `億`, `兆`, plus custom).
//! - [`date`]: ISO, delimited (`YYYY/M/D`, `MM/DD/YYYY`), compact (`20240501`, `1130501`),
//!   CJK (`2024年5月1日`), and Republic of China calendar (`113/05/01`, `民國113年5月1日`).
//! - [`mod@bool`]: English & CJK boolean tokens (`是/否`, `Y/N`, `✓/✗`) plus custom domain tokens.
//! - [`typed`]: Unified [`parse_as`] dispatcher and [`CellParser`] trait for schema-driven pipelines.
//!
//! ## Example
//!
//! ```rust
//! use std::str::FromStr;
//! use tbpx::ir::{Decimal, ParseOutcome};
//! use tbpx::parse::{parse_decimal, NumberParseOptions};
//!
//! let opts = NumberParseOptions::commercial().with_extra_units([("K", 1_000)]);
//! assert_eq!(
//!     parse_decimal("NT$ 12.5K", &opts),
//!     ParseOutcome::Parsed(Decimal::from_str("12500").unwrap())
//! );
//! ```

pub mod bool;
pub mod date;
pub mod number;
pub mod typed;

pub use bool::{parse_bool, parse_bool_with_options, BoolParseOptions};
pub use date::{parse_date, parse_datetime, DateParseOptions};
pub use number::{parse_decimal, parse_f64, parse_i64, NumberParseOptions};
pub use typed::{parse_as, CellParser, ParseConfig, TypedCellParser};
