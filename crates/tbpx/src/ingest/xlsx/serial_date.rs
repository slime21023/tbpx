use crate::ir::{SimpleDate, SimpleDateTime};

/// 0-based inclusive rectangular merged-cell range.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct MergeRange {
    pub start_row: u64,
    pub start_col: usize,
    pub end_row: u64,
    pub end_col: usize,
}

/// Parse an A1-style Excel cell reference (e.g. `"AB12"`) into `(0-based row, 0-based col)`.
pub fn parse_cell_ref(cell_ref: &str) -> Option<(u64, usize)> {
    let bytes = cell_ref.trim().as_bytes();
    let mut col: usize = 0;
    let mut i = 0;

    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
        let upper = bytes[i].to_ascii_uppercase();
        col = col
            .checked_mul(26)?
            .checked_add(usize::from(upper - b'A') + 1)?;
        i += 1;
    }
    if col == 0 || i == bytes.len() {
        return None;
    }

    let row_1based: u64 = std::str::from_utf8(&bytes[i..]).ok()?.parse().ok()?;
    if row_1based == 0 {
        return None;
    }
    Some((row_1based - 1, col - 1))
}

/// Parse an Excel range reference (e.g. `"A1:C3"`) into a [`MergeRange`].
pub(crate) fn parse_merge_ref(range_ref: &str) -> Option<MergeRange> {
    let (start_s, end_s) = range_ref.split_once(':')?;
    let (start_row, start_col) = parse_cell_ref(start_s)?;
    let (end_row, end_col) = parse_cell_ref(end_s)?;
    Some(MergeRange {
        start_row: start_row.min(end_row),
        start_col: start_col.min(end_col),
        end_row: start_row.max(end_row),
        end_col: start_col.max(end_col),
    })
}

/// Convert an Excel serial date number to an ISO date or datetime string.
pub fn format_excel_serial_date(serial: f64, is_date1904: bool) -> Option<String> {
    if !serial.is_finite() || serial < 0.0 {
        return None;
    }

    let mut whole_days = serial.trunc() as i64;
    let frac = serial.fract();
    let mut total_secs = (frac * 86_400.0).round() as u32;
    if total_secs >= 86_400 {
        total_secs = 0;
        whole_days += 1;
    }

    let unix_days = if is_date1904 {
        // 1904-01-01 is -24107 days from 1970-01-01
        whole_days - 24_107
    } else if whole_days >= 61 {
        // Account for Excel's phantom 1900-02-29 (serial 60): epoch 1899-12-30 (-25569)
        whole_days - 25_569
    } else if whole_days >= 1 {
        // 1900-01-01 (serial 1) through 1900-02-28 (serial 59): epoch 1899-12-31 (-25568)
        whole_days - 25_568
    } else {
        return None;
    };

    let (y, m, d) = civil_from_unix_days(unix_days);
    let date = SimpleDate::new(y, m, d)?;

    if total_secs == 0 {
        Some(date.to_string())
    } else {
        let hour = (total_secs / 3600) as u8;
        let minute = ((total_secs % 3600) / 60) as u8;
        let second = (total_secs % 60) as u8;
        let dt = SimpleDateTime::new(date, hour, minute, second, 0)?;
        Some(dt.to_string())
    }
}

/// Howard Hinnant's exact O(1) conversion from Unix epoch days (`1970-01-01 = 0`) to Gregorian `(Y, M, D)`.
fn civil_from_unix_days(z: i64) -> (i32, u8, u8) {
    let z = z + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = (yoe as i64) + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = y + if m <= 2 { 1 } else { 0 };
    (year as i32, m as u8, d as u8)
}
