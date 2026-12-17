use crate::clean::{to_halfwidth, NullCleaner};
use crate::ir::{ParseOutcome, RawCell};
use crate::parse::{
    parse_bool_with_options, parse_date, parse_datetime, parse_decimal, BoolParseOptions,
    DateParseOptions, NumberParseOptions,
};

use super::dirt::{DirtStats, TypeHits, TypeInference};
use super::numeric::{NumericAccumulator, NumericStats};
use super::sketch::{CardinalityEstimate, CardinalitySketch, TopKItem, TopKSketch};
use super::StreamingProfiler;

/// Configuration for [`ColumnProfiler`] and [`super::TableProfiler`].
#[derive(Debug, Clone)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ProfilerOptions {
    /// Reservoir capacity for approximate quantiles (default `2048`).
    pub reservoir_size: usize,
    /// Distinct count threshold before promoting to 4 KB HyperLogLog (default `4096`).
    pub exact_cardinality_limit: usize,
    /// Number of top frequent items to return (default `20`).
    pub top_k: usize,
    /// Minimum hit ratio required to infer a non-Text type (default `0.8`).
    pub min_type_confidence: f64,
    /// Compute Welford online numeric statistics (default `true`).
    pub enable_numeric_stats: bool,
    /// Compute approximate quantiles via reservoir sampling (default `true`).
    pub enable_quantiles: bool,
    /// Compute exact / HyperLogLog distinct count (default `true`).
    pub enable_cardinality: bool,
    /// Compute Space-Saving Top-K frequent values (default `true`).
    pub enable_top_k: bool,
    pub null_cleaner: NullCleaner,
    pub number_opts: NumberParseOptions,
    pub date_opts: DateParseOptions,
    pub bool_opts: BoolParseOptions,
}

impl Default for ProfilerOptions {
    fn default() -> Self {
        Self {
            reservoir_size: 2048,
            exact_cardinality_limit: 4096,
            top_k: 20,
            min_type_confidence: 0.8,
            enable_numeric_stats: true,
            enable_quantiles: true,
            enable_cardinality: true,
            enable_top_k: true,
            null_cleaner: NullCleaner::commercial(),
            number_opts: NumberParseOptions::commercial(),
            date_opts: DateParseOptions::commercial(),
            bool_opts: BoolParseOptions::commercial(),
        }
    }
}

impl ProfilerOptions {
    /// High-throughput preset for GB-scale type & dirt inference only
    /// (disables quantiles, HLL cardinality, and Top-K sketches).
    pub fn fast_type_inference() -> Self {
        Self {
            enable_numeric_stats: false,
            enable_quantiles: false,
            enable_cardinality: false,
            enable_top_k: false,
            ..Self::default()
        }
    }
}

/// String-length summary for non-null cells in a column (measured in Unicode scalar `char`s).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct StringLengthStats {
    pub min_len: usize,
    pub max_len: usize,
    pub avg_len: f64,
}

/// Finalized EDA profile for a single column.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ColumnProfile {
    pub name: Option<String>,
    pub total_count: u64,
    pub null_count: u64,
    pub empty_count: u64,
    pub whitespace_only_count: u64,
    pub non_null_count: u64,
    pub string_lengths: Option<StringLengthStats>,
    pub dirt: DirtStats,
    pub type_hits: TypeHits,
    pub inference: TypeInference,
    pub numeric: Option<NumericStats>,
    pub cardinality: CardinalityEstimate,
    pub top_k: Vec<TopKItem>,
}

/// Single-pass, bounded-memory, parallel-mergeable profiler for a single column.
#[derive(Debug, Clone)]
pub struct ColumnProfiler {
    name: Option<String>,
    opts: ProfilerOptions,
    total_count: u64,
    null_count: u64,
    empty_count: u64,
    whitespace_only_count: u64,
    non_null_count: u64,
    min_len: usize,
    max_len: usize,
    total_len: u64,
    dirt: DirtStats,
    type_hits: TypeHits,
    numeric: NumericAccumulator,
    cardinality: CardinalitySketch,
    top_k: TopKSketch,
}

impl ColumnProfiler {
    pub fn new(name: Option<String>, opts: ProfilerOptions) -> Self {
        let reservoir_cap = if opts.enable_numeric_stats && opts.enable_quantiles {
            opts.reservoir_size
        } else {
            0
        };
        let numeric = NumericAccumulator::new(reservoir_cap);
        let cardinality = if opts.enable_cardinality {
            CardinalitySketch::new(opts.exact_cardinality_limit)
        } else {
            CardinalitySketch::new(0)
        };
        let top_k = if opts.enable_top_k {
            TopKSketch::new(opts.top_k)
        } else {
            TopKSketch::new(0)
        };
        Self {
            name,
            opts,
            total_count: 0,
            null_count: 0,
            empty_count: 0,
            whitespace_only_count: 0,
            non_null_count: 0,
            min_len: usize::MAX,
            max_len: 0,
            total_len: 0,
            dirt: DirtStats::default(),
            type_hits: TypeHits::default(),
            numeric,
            cardinality,
            top_k,
        }
    }

    #[inline]
    pub fn feed_cell(&mut self, cell: &RawCell) {
        self.feed(cell.as_str());
    }

    pub fn feed_str(&mut self, raw: &str) {
        self.total_count += 1;

        if raw.is_empty() {
            self.empty_count += 1;
        } else if raw.trim().is_empty() {
            self.whitespace_only_count += 1;
        }

        if self.opts.null_cleaner.is_null(raw) {
            self.null_count += 1;
            return;
        }

        self.non_null_count += 1;
        self.dirt.observe_raw(raw);

        let trimmed = raw.trim();
        let char_len = trimmed.chars().count();
        if char_len < self.min_len {
            self.min_len = char_len;
        }
        if char_len > self.max_len {
            self.max_len = char_len;
        }
        self.total_len += char_len as u64;

        if self.opts.enable_cardinality {
            self.cardinality.feed(trimmed);
        }
        if self.opts.enable_top_k {
            self.top_k.feed(trimmed);
        }

        // Probe numeric (Decimal + Int)
        if let ParseOutcome::Parsed(dec) = parse_decimal(trimmed, &self.opts.number_opts) {
            self.type_hits.decimal_hits += 1;
            if dec.fract().is_zero() && i64::try_from(dec).is_ok() {
                self.type_hits.int_hits += 1;
            }
            self.dirt.observe_numeric_dirt(trimmed);
            if self.opts.enable_numeric_stats
                && let Ok(f) = f64::try_from(dec)
            {
                self.numeric.feed(f);
            }
        }

        // Probe datetime / date
        if parse_datetime(trimmed, &self.opts.date_opts).is_parsed() {
            self.type_hits.datetime_hits += 1;
            if looks_like_roc_date(trimmed) {
                self.dirt.roc_dates += 1;
            }
        } else if parse_date(trimmed, &self.opts.date_opts).is_parsed() {
            self.type_hits.date_hits += 1;
            if looks_like_roc_date(trimmed) {
                self.dirt.roc_dates += 1;
            }
        }

        // Probe bool
        if parse_bool_with_options(trimmed, &self.opts.bool_opts).is_parsed() {
            self.type_hits.bool_hits += 1;
        }
    }
}

fn looks_like_roc_date(trimmed: &str) -> bool {
    let hw = to_halfwidth(trimmed);
    let s = hw.trim();
    if s.contains("民國") || s.contains("民国") || s.starts_with("ROC") {
        return true;
    }
    // Check 2-3 digit year before '/', '-', '.', or '年' (e.g. `113/05/01`, `98.12.31`, `１１３／０５／０３`)
    if let Some(prefix) = s.split(['/', '-', '.', '年']).next() {
        let p = prefix.trim();
        if (2..=3).contains(&p.len()) && p.bytes().all(|b| b.is_ascii_digit()) {
            return true;
        }
    }
    // Compact 7-digit ROC date (`1130501`)
    s.len() == 7 && s.bytes().all(|b| b.is_ascii_digit())
}

impl<'a> StreamingProfiler<&'a str> for ColumnProfiler {
    type Output = ColumnProfile;

    fn feed(&mut self, value: &'a str) {
        self.feed_str(value);
    }

    fn merge(&mut self, other: Self) {
        if self.name.is_none() {
            self.name = other.name;
        }
        self.total_count += other.total_count;
        self.null_count += other.null_count;
        self.empty_count += other.empty_count;
        self.whitespace_only_count += other.whitespace_only_count;
        self.non_null_count += other.non_null_count;

        if other.non_null_count > 0 {
            if other.min_len < self.min_len {
                self.min_len = other.min_len;
            }
            if other.max_len > self.max_len {
                self.max_len = other.max_len;
            }
            self.total_len += other.total_len;
        }

        self.dirt.merge(&other.dirt);
        self.type_hits.merge(&other.type_hits);
        self.numeric.merge(&other.numeric);
        self.cardinality.merge(&other.cardinality);
        self.top_k.merge(&other.top_k);
    }

    fn finish(self) -> Self::Output {
        let string_lengths = if self.non_null_count > 0 {
            Some(StringLengthStats {
                min_len: self.min_len,
                max_len: self.max_len,
                avg_len: self.total_len as f64 / self.non_null_count as f64,
            })
        } else {
            None
        };

        let inference = self
            .type_hits
            .infer(self.non_null_count, self.opts.min_type_confidence);

        ColumnProfile {
            name: self.name,
            total_count: self.total_count,
            null_count: self.null_count,
            empty_count: self.empty_count,
            whitespace_only_count: self.whitespace_only_count,
            non_null_count: self.non_null_count,
            string_lengths,
            dirt: self.dirt,
            type_hits: self.type_hits,
            inference,
            numeric: self.numeric.finish(),
            cardinality: self.cardinality.estimate(),
            top_k: self.top_k.top_k(self.opts.top_k),
        }
    }
}
