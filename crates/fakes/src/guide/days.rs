//! Guide-capture stand-in (interim, dev only, FRAGMENT_DEV_GUIDE_PROVIDERS): fictional data for tutorial captures; replace with FIN-1137 scenario deploys.
//!
//! Dates for the fakes whose data is "tomorrow at ten": the calendar, the
//! mailbox and the issue tracker the dev stack's guide providers answer
//! (`xtask dev`, `FRAGMENT_DEV_GUIDE_PROVIDERS`). UTC days, so a fake's
//! data moves with the clock and a screenshot never shows a past week.

const WEEKDAYS: [&str; 7] = ["Thu", "Fri", "Sat", "Sun", "Mon", "Tue", "Wed"];
const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];

/// Seconds since the epoch, now.
pub fn now_secs() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs() as i64
}

/// The (year, month, day) of `days` since the epoch (Hinnant's civil_from_days).
fn civil(days: i64) -> (i64, u64, u64) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    (y + i64::from(month <= 2), month, day)
}

/// The guide person's offset from UTC, in seconds: America/New_York in
/// winter (`-05:00`).
pub const OFFSET_S: i64 = -5 * 3600;
pub const OFFSET: &str = "-05:00";

/// Today, in days since the epoch, where the person lives.
fn today() -> i64 {
    (now_secs() + OFFSET_S).div_euclid(86_400)
}

/// Days since the epoch of a civil date (Hinnant's days_from_civil).
fn days_from_civil(y: i64, m: u64, d: u64) -> i64 {
    let y = y - i64::from(m <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

/// An RFC 3339 time (or a bare `YYYY-MM-DD`, at midnight where the person
/// lives) as seconds since the epoch. A `+` that a query's decoding turned
/// into a space is read as the `+` it was.
pub fn parse_rfc3339(text: &str) -> Option<i64> {
    let text = text.trim();
    let num = |a: usize, b: usize| text.get(a..b)?.parse::<i64>().ok();
    let (y, m, d) = (num(0, 4)?, num(5, 7)? as u64, num(8, 10)? as u64);
    let base = days_from_civil(y, m, d) * 86_400;
    if text.len() == 10 {
        return Some(base - OFFSET_S);
    }
    let (hh, mm, ss) = (num(11, 13)?, num(14, 16)?, num(17, 19).unwrap_or(0));
    let mut rest = text.get(19..)?;
    if rest.starts_with('.') {
        rest = rest.trim_start_matches(|c: char| c == '.' || c.is_ascii_digit());
    }
    let offset = match rest.chars().next() {
        None | Some('Z') | Some('z') => 0,
        Some(sign @ ('+' | '-' | ' ')) => {
            let (h, m) = (rest.get(1..3)?.parse::<i64>().ok()?, rest.get(4..6).and_then(|m| m.parse::<i64>().ok()).unwrap_or(0));
            (h * 3600 + m * 60) * if sign == '-' { -1 } else { 1 }
        }
        _ => return None,
    };
    Some(base + hh * 3600 + mm * 60 + ss - offset)
}

/// `YYYY-MM-DD`, `offset` days from today (UTC).
pub fn ymd(offset: i64) -> String {
    let (y, m, d) = civil(today() + offset);
    format!("{y:04}-{m:02}-{d:02}")
}

/// An RFC 3339 time, `offset` days from today, at `hh:mm` in the person's
/// zone (`OFFSET`: the guide's fictional person lives in New York, in winter).
pub fn at(offset: i64, hh_mm: &str) -> String {
    format!("{}T{hh_mm}:00{OFFSET}", ymd(offset))
}

/// An RFC 3339 instant in UTC, `ago_s` seconds before now.
pub fn iso_ago(ago_s: i64) -> String {
    let t = now_secs() - ago_s;
    let (y, m, d) = civil(t.div_euclid(86_400));
    let rem = t.rem_euclid(86_400);
    format!("{y:04}-{m:02}-{d:02}T{:02}:{:02}:{:02}.000Z", rem / 3600, rem % 3600 / 60, rem % 60)
}

/// An email's `Date` header, `ago_s` seconds before now (UTC).
pub fn rfc2822_ago(ago_s: i64) -> String {
    let t = now_secs() - ago_s;
    let days = t.div_euclid(86_400);
    let (y, m, d) = civil(days);
    let rem = t.rem_euclid(86_400);
    format!("{}, {d} {} {y} {:02}:{:02}:{:02} +0000", WEEKDAYS[days.rem_euclid(7) as usize], MONTHS[(m - 1) as usize], rem / 3600, rem % 3600 / 60, rem % 60)
}

/// Milliseconds since the epoch, `ago_s` seconds before now.
pub fn ms_ago(ago_s: i64) -> i64 {
    (now_secs() - ago_s) * 1000
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dates_are_shaped_and_ordered() {
        assert_eq!(civil(0), (1970, 1, 1));
        assert_eq!(civil(20_454), (2026, 1, 1));
        assert_eq!(ymd(0).len(), 10);
        assert!(ymd(1) > ymd(0) || ymd(1).starts_with("0"), "tomorrow follows today");
        assert!(at(1, "09:30").ends_with("T09:30:00-05:00"));
        assert_eq!(parse_rfc3339("1970-01-02T00:00:00Z"), Some(86_400));
        assert_eq!(parse_rfc3339("2026-12-08T10:00:00-05:00"), parse_rfc3339("2026-12-08T15:00:00Z"));
        assert_eq!(parse_rfc3339("2026-12-08T10:00:00 05:00"), parse_rfc3339("2026-12-08T05:00:00Z"), "a decoded plus");
        assert_eq!(parse_rfc3339("2026-12-08"), parse_rfc3339("2026-12-08T00:00:00-05:00"));
        assert_eq!(parse_rfc3339("2026-12-08T10:00:00.250Z"), parse_rfc3339("2026-12-08T10:00:00Z"));
        assert!(rfc2822_ago(0).ends_with("+0000"));
        assert!(iso_ago(60) <= iso_ago(0));
    }
}
