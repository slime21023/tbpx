use crate::clean::{strip_invisible_chars, to_halfwidth};
use crate::ir::{ParseFailReason, ParseOutcome, SimpleDate, SimpleDateTime};

/// Configuration for dirty date and datetime parsing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
#[cfg_attr(feature = "serde", serde(default))]
pub struct DateParseOptions {
    /// Support Republic of China (民國) years, e.g. `113/05/01`, `1130501`, `民國113年5月1日`.
    pub allow_roc: bool,
    /// Support compact 8-digit (`YYYYMMDD`) and 7-digit ROC (`YYYMMDD`) dates.
    pub allow_compact: bool,
    /// Support CJK date syntax (`2024年5月1日`, `民國113年5月1日`).
    pub allow_cjk: bool,
    /// When parsing ambiguous `A/B/YYYY` dates where both `A` and `B` are `<= 12`,
    /// interpret as `MM/DD/YYYY` when `true`, or `DD/MM/YYYY` when `false`.
    pub prefer_mdy: bool,
    /// Normalize full-width digits and separators before parsing.
    pub allow_fullwidth: bool,
}

impl Default for DateParseOptions {
    fn default() -> Self {
        Self::commercial()
    }
}

impl DateParseOptions {
    pub const fn commercial() -> Self {
        Self {
            allow_roc: true,
            allow_compact: true,
            allow_cjk: true,
            prefer_mdy: true,
            allow_fullwidth: true,
        }
    }
}

const ROC_PREFIXES: &[&str] = &["中華民國", "中华民国", "民國", "民国", "民", "ROC"];

fn strip_roc_prefix(s: &str) -> (&str, bool) {
    let trimmed = s.trim_start();
    for prefix in ROC_PREFIXES {
        if trimmed.len() >= prefix.len() && trimmed.is_char_boundary(prefix.len()) {
            let (head, tail) = trimmed.split_at(prefix.len());
            if head.eq_ignore_ascii_case(prefix) {
                return (tail.trim_start(), true);
            }
        }
    }
    (trimmed, false)
}

fn parse_cjk_ymd(s: &str, explicit_roc: bool, allow_roc: bool) -> Option<SimpleDate> {
    let (y_str, rest) = s.split_once('年')?;
    let (m_str, rest) = rest.split_once('月')?;
    let d_str = rest
        .strip_suffix('日')
        .or_else(|| rest.strip_suffix('號'))
        .or_else(|| rest.strip_suffix('号'))
        .unwrap_or(rest)
        .trim();

    let year: i32 = y_str.trim().parse().ok()?;
    let month: u8 = m_str.trim().parse().ok()?;
    let day: u8 = d_str.parse().ok()?;

    if explicit_roc || (allow_roc && (1..=250).contains(&year)) {
        SimpleDate::from_roc(year, month, day)
    } else if (1000..=9999).contains(&year) {
        SimpleDate::new(year, month, day)
    } else {
        None
    }
}

fn parse_delimited_date(
    s: &str,
    explicit_roc: bool,
    opts: &DateParseOptions,
) -> Option<SimpleDate> {
    let delim = if s.contains('-') {
        '-'
    } else if s.contains('/') {
        '/'
    } else if s.contains('.') {
        '.'
    } else {
        return None;
    };

    let mut parts = s.split(delim);
    let p1 = parts.next()?.trim();
    let p2 = parts.next()?.trim();
    let p3 = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }

    let n1: i32 = p1.parse().ok()?;
    let n2: i32 = p2.parse().ok()?;
    let n3: i32 = p3.parse().ok()?;

    if explicit_roc {
        return SimpleDate::from_roc(n1, u8::try_from(n2).ok()?, u8::try_from(n3).ok()?);
    }

    // YYYY-MM-DD / YYYY/M/D / YYYY.M.D
    if p1.len() == 4 && (1000..=9999).contains(&n1) {
        return SimpleDate::new(n1, u8::try_from(n2).ok()?, u8::try_from(n3).ok()?);
    }

    // MM/DD/YYYY or DD/MM/YYYY
    if p3.len() == 4 && (1000..=9999).contains(&n3) {
        let a = u8::try_from(n1).ok()?;
        let b = u8::try_from(n2).ok()?;
        return if a > 12 {
            SimpleDate::new(n3, b, a)
        } else if b > 12 || opts.prefer_mdy {
            SimpleDate::new(n3, a, b)
        } else {
            SimpleDate::new(n3, b, a)
        };
    }

    // ROC year: YYY/MM/DD or YY/MM/DD (e.g. `113/05/01`, `98.12.31`)
    if opts.allow_roc && (1..=3).contains(&p1.len()) && (1..=250).contains(&n1) {
        return SimpleDate::from_roc(n1, u8::try_from(n2).ok()?, u8::try_from(n3).ok()?);
    }

    None
}

fn parse_compact_date(s: &str, explicit_roc: bool, allow_roc: bool) -> Option<SimpleDate> {
    if !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match s.len() {
        8 if !explicit_roc => {
            let y: i32 = s[0..4].parse().ok()?;
            let m: u8 = s[4..6].parse().ok()?;
            let d: u8 = s[6..8].parse().ok()?;
            SimpleDate::new(y, m, d)
        }
        7 if explicit_roc || allow_roc => {
            let y: i32 = s[0..3].parse().ok()?;
            let m: u8 = s[3..5].parse().ok()?;
            let d: u8 = s[5..7].parse().ok()?;
            SimpleDate::from_roc(y, m, d)
        }
        6 if explicit_roc => {
            let y: i32 = s[0..2].parse().ok()?;
            let m: u8 = s[2..4].parse().ok()?;
            let d: u8 = s[4..6].parse().ok()?;
            SimpleDate::from_roc(y, m, d)
        }
        _ => None,
    }
}

fn parse_date_inner(s: &str, opts: &DateParseOptions) -> Option<SimpleDate> {
    let (s, explicit_roc) = if opts.allow_roc {
        strip_roc_prefix(s)
    } else {
        (s, false)
    };

    if opts.allow_cjk && s.contains('年') {
        return parse_cjk_ymd(s, explicit_roc, opts.allow_roc);
    }

    if let Some(d) = parse_delimited_date(s, explicit_roc, opts) {
        return Some(d);
    }

    if opts.allow_compact {
        return parse_compact_date(s, explicit_roc, opts.allow_roc);
    }

    None
}

/// Parse a dirty date string into a validated [`SimpleDate`].
pub fn parse_date(input: &str, opts: &DateParseOptions) -> ParseOutcome<SimpleDate> {
    let stripped = strip_invisible_chars(input);
    let normalized = if opts.allow_fullwidth {
        to_halfwidth(&stripped)
    } else {
        stripped
    };

    let s = normalized.trim();
    if s.is_empty() {
        return ParseOutcome::Null;
    }

    match parse_date_inner(s, opts) {
        Some(date) => ParseOutcome::Parsed(date),
        None => ParseOutcome::Failed {
            raw: input.to_owned(),
            reason: ParseFailReason::InvalidDate,
        },
    }
}

fn parse_time_part(s: &str) -> Option<(u8, u8, u8, u32)> {
    let mut s = s.trim();

    // Strip optional trailing 'Z'
    if let Some(rest) = s.strip_suffix('Z').or_else(|| s.strip_suffix('z')) {
        s = rest.trim_end();
    }

    // Handle optional AM/PM or 上午/下午 markers
    let mut meridiem: Option<bool> = None; // Some(true) = PM, Some(false) = AM
    if let Some(rest) = s.strip_prefix("下午") {
        meridiem = Some(true);
        s = rest.trim_start();
    } else if let Some(rest) = s.strip_prefix("上午") {
        meridiem = Some(false);
        s = rest.trim_start();
    } else if s.len() >= 2 {
        let tail = &s[s.len() - 2..];
        if tail.eq_ignore_ascii_case("pm") {
            meridiem = Some(true);
            s = s[..s.len() - 2].trim_end();
        } else if tail.eq_ignore_ascii_case("am") {
            meridiem = Some(false);
            s = s[..s.len() - 2].trim_end();
        }
    }

    let mut parts = s.split(':');
    let h_str = parts.next()?.trim();
    let m_str = parts.next()?.trim();
    let sec_part = parts.next();
    if parts.next().is_some() {
        return None;
    }

    let mut hour: u8 = h_str.parse().ok()?;
    let minute: u8 = m_str.parse().ok()?;

    let (second, nanosecond) = match sec_part {
        None => (0u8, 0u32),
        Some(sp) => {
            let sp = sp.trim();
            if let Some((sec_s, frac_s)) = sp.split_once('.') {
                let sec: u8 = sec_s.parse().ok()?;
                let nanos = crate::ir::value::parse_fractional_nanos(frac_s)?;
                (sec, nanos)
            } else {
                (sp.parse().ok()?, 0)
            }
        }
    };

    if let Some(is_pm) = meridiem {
        if hour == 0 || hour > 12 {
            return None;
        }
        hour = match (is_pm, hour) {
            (false, 12) => 0,
            (false, h) => h,
            (true, 12) => 12,
            (true, h) => h + 12,
        };
    }

    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    Some((hour, minute, second, nanosecond))
}

/// Parse a dirty datetime string into a validated [`SimpleDateTime`].
pub fn parse_datetime(input: &str, opts: &DateParseOptions) -> ParseOutcome<SimpleDateTime> {
    let stripped = strip_invisible_chars(input);
    let normalized = if opts.allow_fullwidth {
        to_halfwidth(&stripped)
    } else {
        stripped
    };

    let s = normalized.trim();
    if s.is_empty() {
        return ParseOutcome::Null;
    }

    // Split on 'T'/'t' (ISO 8601) or first whitespace between date and time
    let split = s
        .split_once('T')
        .or_else(|| s.split_once('t'))
        .or_else(|| {
            // Avoid splitting immediately after `ROC ` prefix
            let (_, has_roc) = strip_roc_prefix(s);
            if has_roc {
                // Find the last whitespace before a time-like token containing ':'
                let colon_pos = s.find(':')?;
                let ws_pos = s[..colon_pos].rfind(char::is_whitespace)?;
                let (d, t) = s.split_at(ws_pos);
                // If `t` is prefixed by `上午`/`下午`, step back one more whitespace
                let d_trimmed = d.trim_end();
                if let Some(d_before) = d_trimmed
                    .strip_suffix("上午")
                    .or_else(|| d_trimmed.strip_suffix("下午"))
                {
                    let meridiem = &d_trimmed[d_before.len()..];
                    return Some((d_before.trim_end(), &s[d_before.len()..][..meridiem.len() + t.len()]));
                }
                Some((d_trimmed, t.trim_start()))
            } else {
                let idx = s.find(char::is_whitespace)?;
                Some((&s[..idx], s[idx..].trim_start()))
            }
        });

    let Some((date_str, time_str)) = split else {
        return ParseOutcome::Failed {
            raw: input.to_owned(),
            reason: ParseFailReason::InvalidTime,
        };
    };

    let Some(date) = parse_date_inner(date_str.trim(), opts) else {
        return ParseOutcome::Failed {
            raw: input.to_owned(),
            reason: ParseFailReason::InvalidDate,
        };
    };

    let Some((h, m, sec, ns)) = parse_time_part(time_str) else {
        return ParseOutcome::Failed {
            raw: input.to_owned(),
            reason: ParseFailReason::InvalidTime,
        };
    };

    match SimpleDateTime::new(date, h, m, sec, ns) {
        Some(dt) => ParseOutcome::Parsed(dt),
        None => ParseOutcome::Failed {
            raw: input.to_owned(),
            reason: ParseFailReason::InvalidTime,
        },
    }
}
