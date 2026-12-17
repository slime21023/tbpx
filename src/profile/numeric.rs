/// Approximate quantiles estimated from a bounded streaming reservoir.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct Quantiles {
    pub p25: f64,
    pub p50: f64,
    pub p75: f64,
    pub p95: f64,
    pub p99: f64,
    /// `true` when total observed values fit within the reservoir (exact quantiles).
    pub is_exact: bool,
}

/// Finalized numeric summary statistics for a column.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct NumericStats {
    pub count: u64,
    pub min: f64,
    pub max: f64,
    pub sum: f64,
    pub mean: f64,
    /// Population variance (`M2 / count`).
    pub variance: f64,
    /// Population standard deviation (`sqrt(variance)`).
    pub std_dev: f64,
    pub quantiles: Option<Quantiles>,
}

/// Lightweight deterministic SplitMix64 PRNG for zero-dependency reservoir sampling.
#[derive(Debug, Clone)]
struct SplitMix64 {
    state: u64,
}

impl SplitMix64 {
    const fn new(seed: u64) -> Self {
        Self { state: seed }
    }

    #[inline]
    fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    #[inline]
    fn gen_range(&mut self, upper_exclusive: u64) -> u64 {
        if upper_exclusive <= 1 {
            return 0;
        }
        self.next_u64() % upper_exclusive
    }
}

/// Single-pass $O(1)$ Welford numeric accumulator + bounded reservoir sampler.
///
/// Supports exact parallel merging via Chan's parallel variance formula.
#[derive(Debug, Clone)]
pub struct NumericAccumulator {
    count: u64,
    min: f64,
    max: f64,
    sum: f64,
    mean: f64,
    m2: f64,
    reservoir_cap: usize,
    reservoir: Vec<f64>,
    rng: SplitMix64,
}

impl NumericAccumulator {
    pub fn new(reservoir_cap: usize) -> Self {
        Self {
            count: 0,
            min: f64::INFINITY,
            max: f64::NEG_INFINITY,
            sum: 0.0,
            mean: 0.0,
            m2: 0.0,
            reservoir_cap,
            reservoir: Vec::with_capacity(reservoir_cap.min(256)),
            rng: SplitMix64::new(0x7462_7078_0000_0001),
        }
    }

    #[inline]
    pub const fn count(&self) -> u64 {
        self.count
    }

    /// Feed a finite numeric value into the accumulator. Non-finite values are ignored.
    pub fn feed(&mut self, x: f64) {
        if !x.is_finite() {
            return;
        }

        self.count += 1;
        if x < self.min {
            self.min = x;
        }
        if x > self.max {
            self.max = x;
        }
        self.sum += x;

        // Welford's online update
        let delta = x - self.mean;
        self.mean += delta / (self.count as f64);
        let delta2 = x - self.mean;
        self.m2 += delta * delta2;

        // Algorithm R reservoir sampling
        if self.reservoir_cap > 0 {
            if self.reservoir.len() < self.reservoir_cap {
                self.reservoir.push(x);
            } else {
                let slot = self.rng.gen_range(self.count);
                if (slot as usize) < self.reservoir_cap {
                    self.reservoir[slot as usize] = x;
                }
            }
        }
    }

    /// Merge another [`NumericAccumulator`] into `self` using Chan's parallel variance formula.
    pub fn merge(&mut self, other: &Self) {
        if other.count == 0 {
            return;
        }
        if self.count == 0 {
            *self = other.clone();
            return;
        }

        let n_a = self.count as f64;
        let n_b = other.count as f64;
        let total = self.count + other.count;
        let total_f = total as f64;

        let delta = other.mean - self.mean;
        self.mean += delta * (n_b / total_f);
        self.m2 += other.m2 + delta * delta * (n_a * n_b / total_f);
        self.sum += other.sum;
        if other.min < self.min {
            self.min = other.min;
        }
        if other.max > self.max {
            self.max = other.max;
        }

        // Merge reservoirs while staying bounded to `reservoir_cap`
        let cap = self.reservoir_cap.max(other.reservoir_cap);
        self.reservoir_cap = cap;
        if cap > 0 {
            if self.reservoir.len() + other.reservoir.len() <= cap {
                self.reservoir.extend_from_slice(&other.reservoir);
            } else {
                // Weighted subsample proportional to population counts
                let mut merged = Vec::with_capacity(cap);
                let mut i = 0usize;
                let mut j = 0usize;
                let mut rem_a = self.count;
                let mut rem_b = other.count;

                while merged.len() < cap && (i < self.reservoir.len() || j < other.reservoir.len())
                {
                    if i >= self.reservoir.len() {
                        merged.push(other.reservoir[j]);
                        j += 1;
                    } else if j >= other.reservoir.len() {
                        merged.push(self.reservoir[i]);
                        i += 1;
                    } else {
                        let pick = self.rng.gen_range(rem_a.saturating_add(rem_b).max(1));
                        if pick < rem_a {
                            merged.push(self.reservoir[i]);
                            i += 1;
                            rem_a = rem_a.saturating_sub(1);
                        } else {
                            merged.push(other.reservoir[j]);
                            j += 1;
                            rem_b = rem_b.saturating_sub(1);
                        }
                    }
                }
                self.reservoir = merged;
            }
        }

        self.count = total;
    }

    /// Finalize into [`NumericStats`]. Returns `None` if no numeric values were observed.
    pub fn finish(&self) -> Option<NumericStats> {
        if self.count == 0 {
            return None;
        }

        let variance = (self.m2 / (self.count as f64)).max(0.0);
        let std_dev = variance.sqrt();

        let quantiles = if self.reservoir.is_empty() {
            None
        } else {
            let mut sorted = self.reservoir.clone();
            sorted.sort_by(|a, b| a.total_cmp(b));
            let is_exact = (self.count as usize) <= self.reservoir_cap;
            Some(Quantiles {
                p25: percentile_sorted(&sorted, 0.25),
                p50: percentile_sorted(&sorted, 0.50),
                p75: percentile_sorted(&sorted, 0.75),
                p95: percentile_sorted(&sorted, 0.95),
                p99: percentile_sorted(&sorted, 0.99),
                is_exact,
            })
        };

        Some(NumericStats {
            count: self.count,
            min: self.min,
            max: self.max,
            sum: self.sum,
            mean: self.mean,
            variance,
            std_dev,
            quantiles,
        })
    }
}

fn percentile_sorted(sorted: &[f64], q: f64) -> f64 {
    debug_assert!(!sorted.is_empty());
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = q.clamp(0.0, 1.0) * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    sorted[lo] + (sorted[hi] - sorted[lo]) * frac
}
