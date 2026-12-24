//! Dates and times by this computer's own clock.

use crate::index::NO_DATE;
use crate::text;

/// `2026-12-22 11:40`, in local time where the system can say it.
pub fn local(seconds: i64) -> String {
    let shifted = seconds + offset(seconds);
    text::utc(shifted).chars().take(16).collect()
}

/// The same from a file's time, which is in nanoseconds and may be unknown.
pub fn file(modified: i64) -> String {
    if modified == NO_DATE {
        return String::new();
    }
    local(modified.div_euclid(1_000_000_000))
}

/// The seconds since 1970 at which a day began here. Days count from 1970.
fn midnight(day: i64) -> i64 {
    let utc = day * 86_400;
    // The clock may have been changed since, so ask again nearer the answer.
    let near = utc - offset(utc);
    utc - offset(near)
}

/// Days since 1970 of a date, if there is such a day.
fn day_number(year: i64, month: i64, day: i64) -> Option<i64> {
    // Counts from 1 March, which puts the leap day at the end of a year.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = 365 * y + y / 4 - y / 100 + y / 400 + (153 * m + 2) / 5 + day - 1 - 719_468;
    let back = text::utc(days * 86_400);
    back.starts_with(&format!("{year:04}-{month:02}-{day:02} ")).then_some(days)
}

/// The first day of `2026-01-31`, `2026-01` or `2026`, and the day after it.
fn days(typed: &str) -> Option<(i64, i64)> {
    let mut parts = Vec::new();
    for (at, part) in typed.split(['-', '/']).enumerate() {
        let long = if at == 0 { part.len() == 4 } else { (1..=2).contains(&part.len()) };
        if !long || !part.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        parts.push(part.parse::<i64>().ok()?);
    }
    match parts[..] {
        [year] => Some((day_number(year, 1, 1)?, day_number(year + 1, 1, 1)?)),
        [year, month] => {
            let next = if month == 12 { (year + 1, 1) } else { (year, month + 1) };
            Some((day_number(year, month, 1)?, day_number(next.0, next.1, 1)?))
        }
        [year, month, day] => day_number(year, month, day).map(|d| (d, d + 1)),
        _ => None,
    }
}

/// When a span of time starts and the moment it is over, in seconds since 1970.
pub type Span = (Option<i64>, Option<i64>);

/// Reads `2026-01-31`, `2026-01`, `2026`, two of them with `..` between, or one
/// after `>` or `<`. Both ends of a range count in full.
pub fn span(typed: &str) -> Result<Span, String> {
    let read = |one: &str| {
        let one = one.trim();
        days(one)
            .ok_or_else(|| format!("\"{one}\" is not a date. Try 2026-01-31, 2026-01 or 2026."))
    };
    if let Some(after) = typed.strip_prefix('>') {
        return Ok((Some(midnight(read(after)?.1)), None));
    }
    if let Some(before) = typed.strip_prefix('<') {
        return Ok((None, Some(midnight(read(before)?.0))));
    }
    let (first, last) = typed.split_once("..").unwrap_or((typed, typed));
    let end = |one: &str| if one.trim().is_empty() { Ok(None) } else { read(one).map(Some) };
    let (first, last) = (end(first)?, end(last)?);
    if let (Some(first), Some(last)) = (first, last)
        && first.0 >= last.1
    {
        return Err("The first date is after the second.".into());
    }
    Ok((first.map(|d| midnight(d.0)), last.map(|d| midnight(d.1))))
}

/// Seconds that local time is ahead of universal time at that moment.
#[cfg(windows)]
fn offset(seconds: i64) -> i64 {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{
        FileTimeToSystemTime, SystemTimeToFileTime, SystemTimeToTzSpecificLocalTime,
    };
    // Windows counts tenths of a microsecond from 1601.
    const TO_1970: i64 = 11_644_473_600;
    let Some(ticks) = seconds.checked_add(TO_1970).and_then(|s| s.checked_mul(10_000_000)) else {
        return 0;
    };
    let ticks = ticks as u64;
    let utc = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    // SAFETY: plain structs that the calls only read or fill.
    unsafe {
        let mut parts: SYSTEMTIME = std::mem::zeroed();
        let mut local: SYSTEMTIME = std::mem::zeroed();
        let mut back = FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 };
        if FileTimeToSystemTime(&utc, &mut parts) == 0
            || SystemTimeToTzSpecificLocalTime(std::ptr::null(), &parts, &mut local) == 0
            || SystemTimeToFileTime(&local, &mut back) == 0
        {
            return 0;
        }
        let back = (u64::from(back.dwHighDateTime) << 32) | u64::from(back.dwLowDateTime);
        // Milliseconds are dropped on the way, so round to whole minutes.
        let away = (back as i64 - ticks as i64) / 10_000_000;
        (away + 30).div_euclid(60) * 60
    }
}

#[cfg(unix)]
fn offset(seconds: i64) -> i64 {
    // `time_t` is not as wide on every system.
    let Some(time) = libc::time_t::try_from(seconds).ok() else {
        return 0;
    };
    // SAFETY: a plain struct that the call only fills, read only if it did.
    unsafe {
        let mut parts: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&time, &mut parts).is_null() {
            return 0;
        }
        parts.tm_gmtoff as i64
    }
}

#[cfg(not(any(windows, unix)))]
fn offset(_: i64) -> i64 {
    0
}

#[cfg(all(test, unix))]
mod tests {
    /// The system reads `TZ` when it first needs it, and other tests share this
    /// process, so this one runs itself again in a zone of its own.
    #[test]
    fn the_clock_is_local_on_unix() {
        const AGAIN: &str = "DRABSCAN_ZONE_TEST";
        if std::env::var_os(AGAIN).is_some() {
            // Five hours behind in winter, four in summer.
            assert_eq!(super::local(0), "1969-12-31 19:00");
            assert_eq!(super::local(16_891_200), "1970-07-15 08:00");
            return;
        }
        let run = std::process::Command::new(std::env::current_exe().unwrap())
            .args(["--exact", "clock::tests::the_clock_is_local_on_unix"])
            .env(AGAIN, "1")
            // The rule is spelled out, so that no zone files are needed.
            .env("TZ", "EST5EDT,M3.2.0,M11.1.0")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
    }
}
