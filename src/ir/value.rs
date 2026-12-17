use std::fmt;

pub use rust_decimal::Decimal;

/// Lightweight proleptic Gregorian calendar date.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SimpleDate {
    pub year: i32,
    pub month: u8,
    pub day: u8,
}

impl SimpleDate {
    /// Construct a validated calendar date. Returns `None` if month/day is out of range.
    pub fn new(year: i32, month: u8, day: u8) -> Option<Self> {
        if !(1..=12).contains(&month) {
            return None;
        }
        let max_day = days_in_month(year, month);
        if day == 0 || day > max_day {
            return None;
        }
        Some(Self { year, month, day })
    }

    /// Construct a date from Republic of China (民國) year (`roc_year + 1911`).
    ///
    /// Accepts `roc_year >= 1` (1912 CE onward).
    pub fn from_roc(roc_year: i32, month: u8, day: u8) -> Option<Self> {
        if roc_year < 1 {
            return None;
        }
        Self::new(roc_year.checked_add(1911)?, month, day)
    }

    /// Convert to Republic of China (民國) year if `year >= 1912`.
    #[inline]
    pub const fn roc_year(self) -> Option<i32> {
        if self.year >= 1912 {
            Some(self.year - 1911)
        } else {
            None
        }
    }
}

impl fmt::Display for SimpleDate {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:04}-{:02}-{:02}", self.year, self.month, self.day)
    }
}

/// Lightweight calendar date + wall-clock time (naive, no timezone attached).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SimpleDateTime {
    pub date: SimpleDate,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
    pub nanosecond: u32,
}

impl SimpleDateTime {
    pub fn new(
        date: SimpleDate,
        hour: u8,
        minute: u8,
        second: u8,
        nanosecond: u32,
    ) -> Option<Self> {
        if hour > 23 || minute > 59 || second > 59 || nanosecond >= 1_000_000_000 {
            return None;
        }
        Some(Self {
            date,
            hour,
            minute,
            second,
            nanosecond,
        })
    }
}

impl fmt::Display for SimpleDateTime {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "{}T{:02}:{:02}:{:02}",
            self.date, self.hour, self.minute, self.second
        )?;
        if self.nanosecond > 0 {
            let frac = format!("{:09}", self.nanosecond);
            write!(f, ".{}", frac.trim_end_matches('0'))?;
        }
        Ok(())
    }
}

/// Discriminant enum representing the logical type of a [`TypedValue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ValueType {
    Null,
    Bool,
    Int,
    Float,
    Decimal,
    Date,
    DateTime,
    Text,
}

/// Strongly-typed value produced after cleaning and parsing a [`super::RawCell`].
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum TypedValue {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Decimal(Decimal),
    Date(SimpleDate),
    DateTime(SimpleDateTime),
    Text(String),
}

impl TypedValue {
    #[inline]
    pub const fn value_type(&self) -> ValueType {
        match self {
            Self::Null => ValueType::Null,
            Self::Bool(_) => ValueType::Bool,
            Self::Int(_) => ValueType::Int,
            Self::Float(_) => ValueType::Float,
            Self::Decimal(_) => ValueType::Decimal,
            Self::Date(_) => ValueType::Date,
            Self::DateTime(_) => ValueType::DateTime,
            Self::Text(_) => ValueType::Text,
        }
    }

    #[inline]
    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }
}

#[inline]
pub(crate) const fn is_leap_year(year: i32) -> bool {
    (year % 4 == 0 && year % 100 != 0) || (year % 400 == 0)
}

#[inline]
pub(crate) const fn days_in_month(year: i32, month: u8) -> u8 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap_year(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Parse 1..N ASCII digits representing fractional seconds into nanoseconds (truncating beyond 9 digits).
pub(crate) fn parse_fractional_nanos(frac_s: &str) -> Option<u32> {
    if frac_s.is_empty() || !frac_s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let mut nanos: u32 = 0;
    let mut mult: u32 = 100_000_000;
    for b in frac_s.bytes().take(9) {
        nanos += u32::from(b - b'0') * mult;
        mult /= 10;
    }
    Some(nanos)
}

#[cfg(feature = "serde")]
mod iso_serde {
    use super::{parse_fractional_nanos, SimpleDate, SimpleDateTime};
    use serde::{de, Deserialize, Deserializer, Serialize, Serializer};

    fn parse_iso_date(s: &str) -> Option<SimpleDate> {
        let (ym, d_s) = s.trim().rsplit_once('-')?;
        let (y_s, m_s) = ym.rsplit_once('-')?;
        let year: i32 = y_s.parse().ok()?;
        let month: u8 = m_s.parse().ok()?;
        let day: u8 = d_s.parse().ok()?;
        SimpleDate::new(year, month, day)
    }

    fn parse_iso_datetime(s: &str) -> Option<SimpleDateTime> {
        let s = s.trim();
        let (d_s, t_s) = s
            .split_once('T')
            .or_else(|| s.split_once('t'))
            .or_else(|| s.split_once(' '))?;
        let date = parse_iso_date(d_s)?;
        let t_s = t_s.strip_suffix('Z').or_else(|| t_s.strip_suffix('z')).unwrap_or(t_s);
        let mut parts = t_s.split(':');
        let hour: u8 = parts.next()?.parse().ok()?;
        let minute: u8 = parts.next()?.parse().ok()?;
        let sec_part = parts.next()?;
        if parts.next().is_some() {
            return None;
        }
        let (second, nanosecond) = if let Some((sec_s, frac_s)) = sec_part.split_once('.') {
            (sec_s.parse().ok()?, parse_fractional_nanos(frac_s)?)
        } else {
            (sec_part.parse().ok()?, 0)
        };
        SimpleDateTime::new(date, hour, minute, second, nanosecond)
    }

    impl Serialize for SimpleDate {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_str(&self.to_string())
        }
    }

    impl<'de> Deserialize<'de> for SimpleDate {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let s = String::deserialize(deserializer)?;
            parse_iso_date(&s)
                .ok_or_else(|| de::Error::custom(format!("invalid ISO date: {s:?}")))
        }
    }

    impl Serialize for SimpleDateTime {
        fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
            serializer.serialize_str(&self.to_string())
        }
    }

    impl<'de> Deserialize<'de> for SimpleDateTime {
        fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
            let s = String::deserialize(deserializer)?;
            parse_iso_datetime(&s)
                .ok_or_else(|| de::Error::custom(format!("invalid ISO datetime: {s:?}")))
        }
    }
}
