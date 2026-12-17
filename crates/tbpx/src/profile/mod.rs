//! Single-pass, bounded-memory, parallel-mergeable streaming EDA profilers.
//!
//! Designed for GB-scale tables where loading all rows into memory is infeasible:
//! - Completeness (`total`, `null`, `empty`, `whitespace_only`) and string-length stats
//! - Dominant [`crate::ir::ValueType`] inference with confidence score and [`DirtStats`]
//! - $O(1)$ Welford numeric stats with Chan's parallel `merge` and bounded reservoir quantiles
//! - Exact-to-HyperLogLog (4 KB) cardinality estimation and Space-Saving Top-K frequent items
//! - Feature toggles in [`ProfilerOptions`] (including [`ProfilerOptions::fast_type_inference`])
//!
//! ## Example
//!
//! ```rust
//! use tbpx::ir::{RawRow, ValueType};
//! use tbpx::profile::{ProfilerOptions, StreamingProfiler, TableProfiler};
//!
//! let mut profiler = TableProfiler::with_headers(["日期", "金額"], ProfilerOptions::default());
//! profiler.feed_row(&RawRow::from_strs(0, ["113/05/01", "NT$ 1,200.50"]));
//! profiler.feed_row(&RawRow::from_strs(1, ["113/05/02", "(200.50)"]));
//!
//! let profile = profiler.finish();
//! assert_eq!(profile.columns[0].inference.inferred_type, ValueType::Date);
//! assert_eq!(profile.columns[1].inference.inferred_type, ValueType::Decimal);
//! assert_eq!(profile.columns[1].numeric.unwrap().sum, 1000.0);
//! ```

pub mod column;
pub mod dirt;
pub mod numeric;
pub mod sketch;
pub mod table;

pub use column::{ColumnProfile, ColumnProfiler, ProfilerOptions, StringLengthStats};
pub use dirt::{DirtStats, TypeHits, TypeInference};
pub use numeric::{NumericAccumulator, NumericStats, Quantiles};
pub use sketch::{CardinalityEstimate, CardinalitySketch, TopKItem, TopKSketch};
pub use table::{TableProfile, TableProfiler};

/// Common interface for streaming, parallel-mergeable EDA accumulators.
pub trait StreamingProfiler<T> {
    type Output;

    /// Feed a single observation into the accumulator.
    fn feed(&mut self, value: T);

    /// Merge another accumulator (e.g. from a parallel chunk) into `self`.
    fn merge(&mut self, other: Self);

    /// Finalize and produce the summary output.
    fn finish(self) -> Self::Output;
}
