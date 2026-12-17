use crate::clean::{char_to_halfwidth, is_invisible_or_control};
use crate::ir::ValueType;

/// Counts of dirty data patterns observed across non-null cells in a column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct DirtStats {
    pub leading_or_trailing_ws: u64,
    pub invisible_or_control: u64,
    pub fullwidth_chars: u64,
    pub cjk_chars: u64,
    pub thousands_sep: u64,
    pub currency_symbols: u64,
    pub accounting_parens: u64,
    pub percent_signs: u64,
    pub cjk_numeric_units: u64,
    pub roc_dates: u64,
    /// Count of pure-digit strings of length >= 2 starting with `'0'` (e.g. `"0050"`, `"01234567"`).
    /// Signals identifier/code columns that should not be coerced to integers.
    pub leading_zero_ints: u64,
}

impl DirtStats {
    pub fn observe_raw(&mut self, raw: &str) {
        if raw.trim().len() != raw.len() {
            self.leading_or_trailing_ws += 1;
        }
        if raw.chars().any(is_invisible_or_control) {
            self.invisible_or_control += 1;
        }
        if raw.chars().any(|c| char_to_halfwidth(c, true) != c) {
            self.fullwidth_chars += 1;
        }
        if raw.chars().any(is_cjk_char) {
            self.cjk_chars += 1;
        }
    }

    pub fn observe_numeric_dirt(&mut self, trimmed: &str) {
        if trimmed.contains(',') || trimmed.contains('，') {
            self.thousands_sep += 1;
        }
        if trimmed.contains('$')
            || trimmed.contains('＄')
            || trimmed.contains('¥')
            || trimmed.contains('￥')
            || trimmed.contains('€')
            || trimmed.contains('£')
            || trimmed.contains('元')
            || trimmed.contains("NT")
            || trimmed.contains("USD")
            || trimmed.contains("新台幣")
        {
            self.currency_symbols += 1;
        }
        if (trimmed.starts_with('(') && trimmed.ends_with(')'))
            || (trimmed.starts_with('（') && trimmed.ends_with('）'))
        {
            self.accounting_parens += 1;
        }
        if trimmed.contains('%') || trimmed.contains('％') {
            self.percent_signs += 1;
        }
        if trimmed.contains('萬')
            || trimmed.contains('万')
            || trimmed.contains('億')
            || trimmed.contains('亿')
            || trimmed.contains('兆')
        {
            self.cjk_numeric_units += 1;
        }
        if trimmed.len() >= 2
            && trimmed.starts_with('0')
            && trimmed.bytes().all(|b| b.is_ascii_digit())
        {
            self.leading_zero_ints += 1;
        }
    }

    pub fn merge(&mut self, other: &Self) {
        self.leading_or_trailing_ws += other.leading_or_trailing_ws;
        self.invisible_or_control += other.invisible_or_control;
        self.fullwidth_chars += other.fullwidth_chars;
        self.cjk_chars += other.cjk_chars;
        self.thousands_sep += other.thousands_sep;
        self.currency_symbols += other.currency_symbols;
        self.accounting_parens += other.accounting_parens;
        self.percent_signs += other.percent_signs;
        self.cjk_numeric_units += other.cjk_numeric_units;
        self.roc_dates += other.roc_dates;
        self.leading_zero_ints += other.leading_zero_ints;
    }
}

#[inline]
fn is_cjk_char(c: char) -> bool {
    matches!(
        c,
        '\u{4E00}'..='\u{9FFF}' | '\u{3400}'..='\u{4DBF}' | '\u{F900}'..='\u{FAFF}'
    )
}

/// Candidate type hit counts across non-null cells in a column.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TypeHits {
    pub int_hits: u64,
    pub decimal_hits: u64,
    pub bool_hits: u64,
    pub date_hits: u64,
    pub datetime_hits: u64,
}

/// Inferred dominant type and confidence score (`0.0..=1.0`).
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct TypeInference {
    pub inferred_type: ValueType,
    pub confidence: f64,
}

impl TypeHits {
    pub fn merge(&mut self, other: &Self) {
        self.int_hits += other.int_hits;
        self.decimal_hits += other.decimal_hits;
        self.bool_hits += other.bool_hits;
        self.date_hits += other.date_hits;
        self.datetime_hits += other.datetime_hits;
    }

    /// Infer the dominant [`ValueType`] given `non_null_count` and a minimum confidence threshold.
    pub fn infer(&self, non_null_count: u64, min_confidence: f64) -> TypeInference {
        if non_null_count == 0 {
            return TypeInference {
                inferred_type: ValueType::Null,
                confidence: 1.0,
            };
        }

        let total = non_null_count as f64;
        let int_ratio = self.int_hits as f64 / total;
        let dec_ratio = self.decimal_hits as f64 / total;
        let dt_ratio = self.datetime_hits as f64 / total;
        let date_ratio = self.date_hits as f64 / total;
        let bool_ratio = self.bool_hits as f64 / total;

        // If every decimal hit is an integer and passes threshold -> Int
        if int_ratio >= min_confidence && self.int_hits == self.decimal_hits {
            return TypeInference {
                inferred_type: ValueType::Int,
                confidence: int_ratio,
            };
        }

        if dec_ratio >= min_confidence {
            return TypeInference {
                inferred_type: ValueType::Decimal,
                confidence: dec_ratio,
            };
        }

        if dt_ratio >= min_confidence {
            return TypeInference {
                inferred_type: ValueType::DateTime,
                confidence: dt_ratio,
            };
        }

        if date_ratio >= min_confidence {
            return TypeInference {
                inferred_type: ValueType::Date,
                confidence: date_ratio,
            };
        }

        if bool_ratio >= min_confidence {
            return TypeInference {
                inferred_type: ValueType::Bool,
                confidence: bool_ratio,
            };
        }

        TypeInference {
            inferred_type: ValueType::Text,
            confidence: 1.0,
        }
    }
}
