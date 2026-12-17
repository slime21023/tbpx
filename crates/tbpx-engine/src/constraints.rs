use std::collections::HashSet;

use regex::Regex;
use tbpx::ir::TypedValue;

use crate::error::EngineError;
use crate::spec::ColumnConstraints;

/// Category of constraint violation on a cell.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ViolationKind {
    NotNull,
    BelowMin,
    AboveMax,
    TooShort,
    TooLong,
    RegexMismatch,
    NotInAllowedValues,
}

impl ViolationKind {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::NotNull => "not_null",
            Self::BelowMin => "below_min",
            Self::AboveMax => "above_max",
            Self::TooShort => "too_short",
            Self::TooLong => "too_long",
            Self::RegexMismatch => "regex_mismatch",
            Self::NotInAllowedValues => "not_in_allowed_values",
        }
    }
}

/// Structured constraint violation detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConstraintViolation {
    pub kind: ViolationKind,
    pub message: String,
}

/// Pre-compiled per-column constraint evaluator.
#[derive(Debug, Clone)]
pub struct CompiledConstraints {
    not_null: bool,
    min: Option<f64>,
    max: Option<f64>,
    min_len: Option<usize>,
    max_len: Option<usize>,
    regex: Option<Regex>,
    allowed_values: Option<HashSet<String>>,
}

impl CompiledConstraints {
    /// Compile and validate [`ColumnConstraints`] once before streaming.
    pub fn compile(col_name: &str, c: &ColumnConstraints) -> Result<Self, EngineError> {
        if let (Some(lo), Some(hi)) = (c.min, c.max)
            && lo > hi
        {
            return Err(EngineError::InvalidSpec(format!(
                "column {col_name:?}: min ({lo}) > max ({hi})"
            )));
        }
        if let (Some(lo), Some(hi)) = (c.min_len, c.max_len)
            && lo > hi
        {
            return Err(EngineError::InvalidSpec(format!(
                "column {col_name:?}: min_len ({lo}) > max_len ({hi})"
            )));
        }

        let regex = match &c.regex {
            Some(pat) => Some(Regex::new(pat).map_err(|e| {
                EngineError::InvalidSpec(format!(
                    "column {col_name:?}: invalid regex {pat:?}: {e}"
                ))
            })?),
            None => None,
        };

        let allowed_values = c
            .allowed_values
            .as_ref()
            .map(|vals| vals.iter().cloned().collect());

        Ok(Self {
            not_null: c.not_null,
            min: c.min,
            max: c.max,
            min_len: c.min_len,
            max_len: c.max_len,
            regex,
            allowed_values,
        })
    }

    /// Validate a parsed [`TypedValue`]. Returns `Ok(())` or the first [`ConstraintViolation`].
    pub fn validate(&self, val: &TypedValue) -> Result<(), ConstraintViolation> {
        if matches!(val, TypedValue::Null) {
            if self.not_null {
                return Err(ConstraintViolation {
                    kind: ViolationKind::NotNull,
                    message: "value is null but column has not_null constraint".to_owned(),
                });
            }
            return Ok(());
        }

        // Numeric range checks
        if self.min.is_some() || self.max.is_some() {
            let num = match val {
                TypedValue::Int(i) => Some(*i as f64),
                TypedValue::Float(f) => Some(*f),
                TypedValue::Decimal(d) => f64::try_from(*d).ok(),
                _ => None,
            };
            if let Some(n) = num {
                if let Some(lo) = self.min
                    && n < lo
                {
                    return Err(ConstraintViolation {
                        kind: ViolationKind::BelowMin,
                        message: format!("value {n} is below min {lo}"),
                    });
                }
                if let Some(hi) = self.max
                    && n > hi
                {
                    return Err(ConstraintViolation {
                        kind: ViolationKind::AboveMax,
                        message: format!("value {n} exceeds max {hi}"),
                    });
                }
            }
        }

        // String length, regex, and enum checks
        if self.min_len.is_some()
            || self.max_len.is_some()
            || self.regex.is_some()
            || self.allowed_values.is_some()
        {
            let text = typed_value_as_str(val);
            let char_len = text.chars().count();

            if let Some(lo) = self.min_len
                && char_len < lo
            {
                return Err(ConstraintViolation {
                    kind: ViolationKind::TooShort,
                    message: format!("length {char_len} is below min_len {lo}"),
                });
            }
            if let Some(hi) = self.max_len
                && char_len > hi
            {
                return Err(ConstraintViolation {
                    kind: ViolationKind::TooLong,
                    message: format!("length {char_len} exceeds max_len {hi}"),
                });
            }
            if let Some(ref re) = self.regex
                && !re.is_match(&text)
            {
                return Err(ConstraintViolation {
                    kind: ViolationKind::RegexMismatch,
                    message: format!("value {text:?} does not match pattern {:?}", re.as_str()),
                });
            }
            if let Some(ref allowed) = self.allowed_values
                && !allowed.contains(text.as_ref())
            {
                return Err(ConstraintViolation {
                    kind: ViolationKind::NotInAllowedValues,
                    message: format!("value {text:?} is not in allowed_values"),
                });
            }
        }

        Ok(())
    }
}

fn typed_value_as_str(val: &TypedValue) -> std::borrow::Cow<'_, str> {
    match val {
        TypedValue::Text(s) => std::borrow::Cow::Borrowed(s.as_str()),
        TypedValue::Null => std::borrow::Cow::Borrowed(""),
        TypedValue::Bool(b) => std::borrow::Cow::Borrowed(if *b { "true" } else { "false" }),
        TypedValue::Int(i) => std::borrow::Cow::Owned(i.to_string()),
        TypedValue::Float(f) => std::borrow::Cow::Owned(f.to_string()),
        TypedValue::Decimal(d) => std::borrow::Cow::Owned(d.to_string()),
        TypedValue::Date(d) => std::borrow::Cow::Owned(d.to_string()),
        TypedValue::DateTime(dt) => std::borrow::Cow::Owned(dt.to_string()),
    }
}
