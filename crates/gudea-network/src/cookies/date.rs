//! Cookie date parsing per RFC 6265 §5.1.1.
//!
//! **Status: Implemented and tested** (documented subset).
//!
//! `std` has no date parser and the workspace forbids third-party
//! dependencies, so this is a first-party implementation of the RFC 6265
//! §5.1.1 algorithm restricted to the standard cookie-date shapes:
//! `Wdy, DD Mon YYYY HH:MM:SS GMT` and close variants (optional comma and
//! dashes, optional seconds, 2-digit years, any time-zone token — the zone
//! is ignored, as the RFC mandates). Unparseable dates yield `None`, which
//! callers handle per §5.2.2 ("ignore the attribute").

use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Parse a cookie-date into an absolute [`SystemTime`].
///
/// Dates before the Unix epoch or outside the validated ranges yield
/// `None`.
pub fn parse_cookie_date(input: &str) -> Option<SystemTime> {
    // §5.1.1 step 2: the date-value ends at the first ';'.
    let date_value = input.split(';').next().unwrap_or("");
    let mut hour: Option<u32> = None;
    let mut minute: Option<u32> = None;
    let mut second: Option<u32> = None;
    let mut day: Option<u32> = None;
    let mut month: Option<u32> = None;
    let mut year: Option<i64> = None;

    for token in date_value.split(|c: char| !(c.is_ascii_alphanumeric() || c == ':')) {
        if token.is_empty() {
            continue;
        }
        if token.contains(':') {
            let parts: Vec<&str> = token.split(':').collect();
            let (h, m, s) = match parts.as_slice() {
                [h, m, s] => (*h, *m, *s),
                [h, m] => (*h, *m, "0"), // seconds are optional
                _ => return None,
            };
            hour = h.parse().ok();
            minute = m.parse().ok();
            second = s.parse().ok();
            if hour.is_none() || minute.is_none() || second.is_none() {
                return None;
            }
        } else if let Some(m) = month_from_name(token) {
            month = Some(m);
        } else if token.bytes().all(|b| b.is_ascii_digit()) {
            let n: i64 = token.parse().ok()?;
            if token.len() == 4 {
                year = Some(n);
            } else if day.is_none() && (1..=31).contains(&n) {
                day = Some(n as u32);
            } else if year.is_none() && (70..=99).contains(&n) {
                year = Some(1900 + n);
            } else if year.is_none() && (0..=69).contains(&n) {
                year = Some(2000 + n);
            }
        }
        // anything else (weekday names, time zones) is ignored
    }

    let year = year?;
    let month = month?;
    let day = day?;
    if year < 1601 || day < 1 || day > days_in_month(year, month) {
        return None;
    }
    let hour = hour?;
    let minute = minute?;
    let second = second?;
    if hour > 23 || minute > 59 || second > 59 {
        return None;
    }
    let days = days_from_civil(year, month, day);
    let secs = days * 86_400 + i64::from(hour) * 3_600 + i64::from(minute) * 60 + i64::from(second);
    if secs < 0 {
        return None;
    }
    UNIX_EPOCH.checked_add(Duration::from_secs(secs as u64))
}

/// Format a [`SystemTime`] as an RFC 6265 cookie-date (`Wdy, DD Mon YYYY
/// HH:MM:SS GMT`), inverse of [`parse_cookie_date`] for post-epoch times.
pub fn format_cookie_date(t: SystemTime) -> Option<String> {
    let secs = t.duration_since(UNIX_EPOCH).ok()?.as_secs() as i64;
    let days = secs.div_euclid(86_400);
    let rem = secs.rem_euclid(86_400);
    let (year, month, day) = civil_from_days(days);
    let weekday = (days + 4).rem_euclid(7); // 1970-01-01 was a Thursday
    Some(format!(
        "{}, {:02} {} {} {:02}:{:02}:{:02} GMT",
        WEEKDAYS[weekday as usize],
        day,
        MONTHS[(month - 1) as usize],
        year,
        rem / 3_600,
        (rem % 3_600) / 60,
        rem % 60
    ))
}

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];

fn month_from_name(token: &str) -> Option<u32> {
    if token.len() < 3 {
        return None;
    }
    let head = &token[..3];
    for (i, name) in MONTHS.iter().enumerate() {
        if head.eq_ignore_ascii_case(name) {
            return Some(i as u32 + 1);
        }
    }
    None
}

fn is_leap(year: i64) -> bool {
    (year % 4 == 0 && year % 100 != 0) || year % 400 == 0
}

fn days_in_month(year: i64, month: u32) -> u32 {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if is_leap(year) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

/// Days since 1970-01-01 for a civil date (proleptic Gregorian).
fn days_from_civil(year: i64, month: u32, day: u32) -> i64 {
    let y = if month <= 2 { year - 1 } else { year };
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = if month > 2 { month - 3 } else { month + 9 } as i64;
    let doy = (153 * mp + 2) / 5 + i64::from(day) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

/// Inverse of [`days_from_civil`] (days since 1970-01-01).
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    (if m <= 2 { y + 1 } else { y }, m as u32, d as u32)
}
