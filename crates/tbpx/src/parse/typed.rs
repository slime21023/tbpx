use crate::clean::{CellCleaner, NullCleaner, WhitespaceCleaner};
use crate::ir::{ParseOutcome, TypedValue, ValueType};

use super::bool::{parse_bool_with_options, BoolParseOptions};
use super::date::{parse_date, parse_datetime, DateParseOptions};
use super::number::{parse_decimal, parse_f64, parse_i64, NumberParseOptions};

/// Unified configuration bundle for schema-driven cell parsing via [`parse_as`] or [`TypedCellParser`].
#[derive(Debug, Clone, Default)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct ParseConfig {
    pub null_cleaner: NullCleaner,
    pub number: NumberParseOptions,
    pub date: DateParseOptions,
    pub bool_opts: BoolParseOptions,
}

/// Trait for extensible cell-level parsers producing [`TypedValue`].
///
/// Upper-level engines can mix built-in [`TypedCellParser`] with custom domain parsers
/// (e.g. tax IDs, phone numbers, custom codes) in a single schema vector.
pub trait CellParser: Send + Sync {
    fn parse(&self, input: &str) -> ParseOutcome<TypedValue>;
}

/// Parse a dirty cell string into a [`TypedValue`] according to `target` [`ValueType`].
pub fn parse_as(input: &str, target: ValueType, config: &ParseConfig) -> ParseOutcome<TypedValue> {
    if config.null_cleaner.is_null(input) {
        return ParseOutcome::Null;
    }

    match target {
        ValueType::Null => ParseOutcome::Null,
        ValueType::Bool => parse_bool_with_options(input, &config.bool_opts).map(TypedValue::Bool),
        ValueType::Int => parse_i64(input, &config.number).map(TypedValue::Int),
        ValueType::Float => parse_f64(input, &config.number).map(TypedValue::Float),
        ValueType::Decimal => parse_decimal(input, &config.number).map(TypedValue::Decimal),
        ValueType::Date => parse_date(input, &config.date).map(TypedValue::Date),
        ValueType::DateTime => parse_datetime(input, &config.date).map(TypedValue::DateTime),
        ValueType::Text => {
            let ws = WhitespaceCleaner::default();
            match ws.clean(input).into_owned() {
                Some(s) if !s.is_empty() => ParseOutcome::Parsed(TypedValue::Text(s)),
                _ => ParseOutcome::Null,
            }
        }
    }
}

/// Built-in [`CellParser`] backed by [`parse_as`].
#[derive(Debug, Clone)]
pub struct TypedCellParser {
    pub target: ValueType,
    pub config: ParseConfig,
}

impl TypedCellParser {
    pub fn new(target: ValueType, config: ParseConfig) -> Self {
        Self { target, config }
    }
}

impl CellParser for TypedCellParser {
    fn parse(&self, input: &str) -> ParseOutcome<TypedValue> {
        parse_as(input, self.target, &self.config)
    }
}
