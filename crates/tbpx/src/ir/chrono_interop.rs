use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};

use super::error::{ParseFailReason, TbpxError};
use super::value::{SimpleDate, SimpleDateTime};

impl SimpleDate {
    /// Convert to [`chrono::NaiveDate`], returning `None` if out of `chrono`'s supported range.
    #[inline]
    pub fn to_chrono_naive_date(self) -> Option<NaiveDate> {
        NaiveDate::from_ymd_opt(self.year, u32::from(self.month), u32::from(self.day))
    }
}

impl From<NaiveDate> for SimpleDate {
    #[inline]
    fn from(d: NaiveDate) -> Self {
        Self {
            year: d.year(),
            month: d.month() as u8,
            day: d.day() as u8,
        }
    }
}

impl TryFrom<SimpleDate> for NaiveDate {
    type Error = TbpxError;

    fn try_from(d: SimpleDate) -> Result<Self, Self::Error> {
        d.to_chrono_naive_date().ok_or_else(|| TbpxError::Parse {
            reason: ParseFailReason::InvalidDate,
            raw: d.to_string(),
        })
    }
}

impl SimpleDateTime {
    /// Convert to [`chrono::NaiveDateTime`], returning `None` if out of `chrono`'s supported range.
    #[inline]
    pub fn to_chrono_naive_datetime(self) -> Option<NaiveDateTime> {
        self.date.to_chrono_naive_date()?.and_hms_nano_opt(
            u32::from(self.hour),
            u32::from(self.minute),
            u32::from(self.second),
            self.nanosecond,
        )
    }
}

impl From<NaiveDateTime> for SimpleDateTime {
    #[inline]
    fn from(dt: NaiveDateTime) -> Self {
        // Clamp leap-second nanoseconds (>= 1_000_000_000) to stay within 0..1_000_000_000
        let nanosecond = dt.nanosecond().min(999_999_999);
        Self {
            date: SimpleDate::from(dt.date()),
            hour: dt.hour() as u8,
            minute: dt.minute() as u8,
            second: dt.second() as u8,
            nanosecond,
        }
    }
}

impl TryFrom<SimpleDateTime> for NaiveDateTime {
    type Error = TbpxError;

    fn try_from(dt: SimpleDateTime) -> Result<Self, Self::Error> {
        dt.to_chrono_naive_datetime()
            .ok_or_else(|| TbpxError::Parse {
                reason: ParseFailReason::InvalidTime,
                raw: dt.to_string(),
            })
    }
}
