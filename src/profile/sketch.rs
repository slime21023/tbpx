use std::collections::{HashMap, HashSet};

/// Deterministic 64-bit hash (FNV-1a + SplitMix64 finalizer) so sketches merged across
/// threads/processes always hash identical strings to identical buckets.
#[inline]
pub(crate) fn deterministic_hash64(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    // SplitMix64 avalanche finalizer for uniform HLL leading-zero distribution
    h ^= h >> 30;
    h = h.wrapping_mul(0xBF58_476D_1CE4_E5B9);
    h ^= h >> 27;
    h = h.wrapping_mul(0x94D0_49BB_1331_11EB);
    h ^ (h >> 31)
}

/// Cardinality estimate returned by [`CardinalitySketch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct CardinalityEstimate {
    pub count: u64,
    /// `true` when distinct values stayed within the exact set limit; `false` when estimated via HLL.
    pub is_exact: bool,
}

const HLL_P: u32 = 12; // 2^12 = 4096 registers (4 KB memory, ~1.6% std error)
const HLL_M: usize = 1 << HLL_P;

#[derive(Debug, Clone)]
enum CardinalityState {
    Exact(HashSet<u64>),
    HyperLogLog(Vec<u8>),
}

/// Bounded-memory distinct-count estimator: exact `HashSet` up to `exact_limit`,
/// automatically promoting to a 4 KB HyperLogLog sketch beyond that threshold.
#[derive(Debug, Clone)]
pub struct CardinalitySketch {
    exact_limit: usize,
    state: CardinalityState,
}

impl CardinalitySketch {
    pub fn new(exact_limit: usize) -> Self {
        Self {
            exact_limit,
            state: CardinalityState::Exact(HashSet::with_capacity(exact_limit.min(256))),
        }
    }

    pub fn feed(&mut self, value: &str) {
        let hash = deterministic_hash64(value.as_bytes());
        self.feed_hash(hash);
    }

    fn feed_hash(&mut self, hash: u64) {
        match &mut self.state {
            CardinalityState::Exact(set) => {
                set.insert(hash);
                if set.len() > self.exact_limit {
                    self.promote_to_hll();
                }
            }
            CardinalityState::HyperLogLog(regs) => {
                hll_insert(regs, hash);
            }
        }
    }

    fn promote_to_hll(&mut self) {
        if let CardinalityState::Exact(set) = &self.state {
            let mut regs = vec![0u8; HLL_M];
            for &h in set {
                hll_insert(&mut regs, h);
            }
            self.state = CardinalityState::HyperLogLog(regs);
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.exact_limit = self.exact_limit.max(other.exact_limit);
        match (&mut self.state, &other.state) {
            (CardinalityState::Exact(a), CardinalityState::Exact(b)) => {
                a.extend(b.iter().copied());
                if a.len() > self.exact_limit {
                    self.promote_to_hll();
                }
            }
            (CardinalityState::HyperLogLog(regs), CardinalityState::Exact(b)) => {
                for &h in b {
                    hll_insert(regs, h);
                }
            }
            (CardinalityState::Exact(_), CardinalityState::HyperLogLog(b_regs)) => {
                self.promote_to_hll();
                if let CardinalityState::HyperLogLog(a_regs) = &mut self.state {
                    for (a, &b) in a_regs.iter_mut().zip(b_regs.iter()) {
                        if b > *a {
                            *a = b;
                        }
                    }
                }
            }
            (CardinalityState::HyperLogLog(a_regs), CardinalityState::HyperLogLog(b_regs)) => {
                for (a, &b) in a_regs.iter_mut().zip(b_regs.iter()) {
                    if b > *a {
                        *a = b;
                    }
                }
            }
        }
    }

    pub fn estimate(&self) -> CardinalityEstimate {
        match &self.state {
            CardinalityState::Exact(set) => CardinalityEstimate {
                count: set.len() as u64,
                is_exact: true,
            },
            CardinalityState::HyperLogLog(regs) => CardinalityEstimate {
                count: hll_estimate(regs),
                is_exact: false,
            },
        }
    }
}

#[inline]
fn hll_insert(regs: &mut [u8], hash: u64) {
    let idx = (hash >> (64 - HLL_P)) as usize;
    let remaining = (hash << HLL_P) | (1u64 << (HLL_P - 1));
    let rho = (remaining.leading_zeros() + 1) as u8;
    if rho > regs[idx] {
        regs[idx] = rho;
    }
}

fn hll_estimate(regs: &[u8]) -> u64 {
    let m = HLL_M as f64;
    // Standard alpha_m constant for m = 4096
    let alpha_m = 0.7213 / (1.0 + 1.079 / m);

    let mut inv_sum = 0.0f64;
    let mut zeros = 0usize;
    for &r in regs {
        if r == 0 {
            zeros += 1;
        }
        inv_sum += 2.0f64.powi(-(i32::from(r)));
    }

    let raw = alpha_m * m * m / inv_sum;

    // Small-range linear counting correction
    let est = if raw <= 2.5 * m && zeros > 0 {
        m * (m / (zeros as f64)).ln()
    } else {
        raw
    };

    est.round().max(0.0) as u64
}

/// Frequent-item entry returned by [`TopKSketch`].
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TopKItem {
    pub value: String,
    pub count: u64,
    /// Upper bound on overestimation error (`0` when all distinct items fit within tracking capacity).
    pub max_error: u64,
}

/// Bounded-memory Space-Saving sketch for tracking the most frequent values in a column.
///
/// Useful for discovering categorical domains as well as hidden dirty placeholders
/// (e.g. `"待補"`, `"--"`, `"詳見備註"`).
#[derive(Debug, Clone)]
pub struct TopKSketch {
    max_entries: usize,
    entries: HashMap<String, (u64, u64)>, // value -> (count, error)
}

impl TopKSketch {
    /// Create a sketch tracking up to `k * 4` (minimum 16) internal counters for accurate top-`k`.
    pub fn new(k: usize) -> Self {
        let max_entries = if k == 0 { 0 } else { (k * 4).max(16) };
        Self {
            max_entries,
            entries: HashMap::with_capacity(max_entries.min(128)),
        }
    }

    pub fn feed(&mut self, value: &str) {
        if self.max_entries == 0 {
            return;
        }

        if let Some((count, _)) = self.entries.get_mut(value) {
            *count += 1;
            return;
        }

        if self.entries.len() < self.max_entries {
            self.entries.insert(value.to_owned(), (1, 0));
            return;
        }

        // Replace the minimum-count entry (Space-Saving algorithm)
        if let Some((min_key, min_count)) = self
            .entries
            .iter()
            .min_by_key(|&(_, &(cnt, _))| cnt)
            .map(|(k, &(cnt, _))| (k.clone(), cnt))
        {
            self.entries.remove(&min_key);
            self.entries
                .insert(value.to_owned(), (min_count + 1, min_count));
        }
    }

    pub fn merge(&mut self, other: &Self) {
        if other.entries.is_empty() || self.max_entries == 0 {
            return;
        }

        for (k, &(cnt, err)) in &other.entries {
            self.entries
                .entry(k.clone())
                .and_modify(|(c, e)| {
                    *c += cnt;
                    *e += err;
                })
                .or_insert((cnt, err));
        }

        // Prune back to `max_entries` keeping the heaviest hitters
        if self.entries.len() > self.max_entries {
            let mut items: Vec<(String, u64, u64)> = self
                .entries
                .drain()
                .map(|(k, (c, e))| (k, c, e))
                .collect();
            items.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
            items.truncate(self.max_entries);
            for (k, c, e) in items {
                self.entries.insert(k, (c, e));
            }
        }
    }

    /// Return the top `k` most frequent items sorted by descending count.
    pub fn top_k(&self, k: usize) -> Vec<TopKItem> {
        let mut items: Vec<TopKItem> = self
            .entries
            .iter()
            .map(|(value, &(count, max_error))| TopKItem {
                value: value.clone(),
                count,
                max_error,
            })
            .collect();
        items.sort_by(|a, b| {
            b.count
                .cmp(&a.count)
                .then_with(|| a.value.cmp(&b.value))
        });
        items.truncate(k);
        items
    }
}
