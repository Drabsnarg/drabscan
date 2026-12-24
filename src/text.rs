//! Sizes, ages and names, the way people read and type them.

use std::time::{SystemTime, UNIX_EPOCH};

/// Seconds since 1970.
pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64)
}

const UNITS: [&str; 6] = ["KB", "MB", "GB", "TB", "PB", "EB"];

/// Decimal units, as printed on drives: 1 TB is 1,000,000,000,000 bytes.
pub fn size(bytes: u64) -> String {
    if bytes < 1000 {
        return format!("{bytes} B");
    }
    let mut value = bytes as f64 / 1000.0;
    let mut unit = 0;
    // 999.95 would print as 1000.0.
    while value >= 999.95 && unit + 1 < UNITS.len() {
        value /= 1000.0;
        unit += 1;
    }
    format!("{value:.1} {}", UNITS[unit])
}

/// Reads `10TB`, `1.5 tb`, `500g`, `2TiB` or a plain number of bytes.
pub fn parse_size(text: &str) -> Result<u64, String> {
    let text = text.trim();
    let end = text.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(text.len());
    let help = || format!("\"{text}\" is not a size. Try 500GB or 10TB.");
    let number: f64 = text[..end].parse().map_err(|_| help())?;
    let unit = text[end..].trim().to_ascii_lowercase();
    let (letter, base) = match unit.strip_suffix("ib") {
        Some(letter) => (letter, 1024f64),
        None => (unit.strip_suffix('b').unwrap_or(&unit), 1000f64),
    };
    let power = match letter {
        "" => 0,
        "k" => 1,
        "m" => 2,
        "g" => 3,
        "t" => 4,
        "p" => 5,
        _ => return Err(help()),
    };
    let bytes = number * base.powi(power);
    if bytes < 1.0 || bytes >= u64::MAX as f64 {
        return Err(help());
    }
    Ok(bytes as u64)
}

/// Reads `90d`, `6m`, `2y` or a plain number of days.
pub fn parse_days(text: &str) -> Result<i64, String> {
    let text = text.trim().to_ascii_lowercase();
    let (number, days) = match text.char_indices().last() {
        Some((at, 'd')) => (&text[..at], 1.0),
        Some((at, 'w')) => (&text[..at], 7.0),
        Some((at, 'm')) => (&text[..at], 365.0 / 12.0),
        Some((at, 'y')) => (&text[..at], 365.0),
        _ => (&*text, 1.0),
    };
    match number.trim().parse::<f64>() {
        Ok(n) if (0.0..=10_000.0).contains(&n) => Ok((n * days).round() as i64),
        _ => Err(format!("\"{text}\" is not a length of time. Try 90d, 6m or 2y.")),
    }
}

/// How long ago `then` was, both in seconds since 1970.
pub fn age(now: i64, then: i64) -> String {
    let count = |n: i64, unit: &str| format!("{} ago", count(n as u64, unit));
    match (now - then) / 60 {
        m if m < -1440 => "in the future".into(),
        ..1 => "just now".into(),
        m @ 1..60 => count(m, "minute"),
        m @ 60..2880 => count(m / 60, "hour"),
        m if m < 1440 * 60 => count(m / 1440, "day"),
        m if m < 1440 * 730 => count((m as f64 / (1440.0 * 365.25 / 12.0)).round() as i64, "month"),
        m => format!("{:.1} years ago", m as f64 / (1440.0 * 365.25)),
    }
}

/// Seconds since 1970 as `2026-12-22 04:45:08`, in universal time.
pub fn utc(seconds: i64) -> String {
    let (days, time) = (seconds.div_euclid(86_400), seconds.rem_euclid(86_400));
    // Counts from 1 March 0000, which puts the leap day at the end of a year.
    let days = days + 719_468;
    let era = days.div_euclid(146_097);
    let day = days.rem_euclid(146_097);
    let year = (day - day / 1460 + day / 36_524 - day / 146_096) / 365;
    let day = day - (365 * year + year / 4 - year / 100);
    let month = (5 * day + 2) / 153;
    let day = day - (153 * month + 2) / 5 + 1;
    let (month, next) = if month < 10 { (month + 3, 0) } else { (month - 9, 1) };
    let year = era * 400 + year + next;
    let (hour, minute, second) = (time / 3600, time / 60 % 60, time % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02}")
}

/// `1234567` as `1,234,567`.
pub fn number(n: u64) -> String {
    let digits = n.to_string();
    let mut out = String::new();
    for (at, c) in digits.chars().enumerate() {
        if at > 0 && (digits.len() - at).is_multiple_of(3) {
            out.push(',');
        }
        out.push(c);
    }
    out
}

/// `1 file`, `2 files`.
pub fn count(n: u64, thing: &str) -> String {
    format!("{} {thing}{}", number(n), if n == 1 { "" } else { "s" })
}

/// Whether a letter would recolour or clear a terminal, or turn text around.
/// All of them fit in four hexadecimal digits.
pub(crate) fn steers(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{200E}' | '\u{200F}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
}

/// A name that is safe to print. A file name may hold anything, including
/// codes that would recolour or clear the terminal.
pub fn printable(name: &[u8]) -> String {
    String::from_utf8_lossy(name).replace(steers, "\u{FFFD}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_print_in_decimal_units() {
        assert_eq!(size(0), "0 B");
        assert_eq!(size(999), "999 B");
        assert_eq!(size(1000), "1.0 KB");
        assert_eq!(size(999_999), "1.0 MB");
        assert_eq!(size(10_000_000_000_000), "10.0 TB");
        assert_eq!(size(u64::MAX), "18.4 EB");
    }

    #[test]
    fn sizes_are_read_with_or_without_units() {
        assert_eq!(parse_size("10TB"), Ok(10_000_000_000_000));
        assert_eq!(parse_size(" 1.5 tb "), Ok(1_500_000_000_000));
        assert_eq!(parse_size("500g"), Ok(500_000_000_000));
        assert_eq!(parse_size("1KiB"), Ok(1024));
        assert_eq!(parse_size("42"), Ok(42));
        for bad in ["", "TB", "-5GB", "10XB", "0", "1.2.3GB", "99999999PB", "\u{e9}"] {
            assert!(parse_size(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn lengths_of_time() {
        assert_eq!(parse_days("90"), Ok(90));
        assert_eq!(parse_days("90d"), Ok(90));
        assert_eq!(parse_days("6m"), Ok(183));
        assert_eq!(parse_days("2Y"), Ok(730));
        for bad in ["", "d", "soon", "-3d", "nan", "1e99y", "\u{e9}"] {
            assert!(parse_days(bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn ages_read_naturally() {
        let day = 86_400;
        assert_eq!(age(1000, 1000), "just now");
        assert_eq!(age(3600, 0), "1 hour ago");
        assert_eq!(age(5 * day, 0), "5 days ago");
        assert_eq!(age(90 * day, 0), "3 months ago");
        assert_eq!(age(1100 * day, 0), "3.0 years ago");
        assert_eq!(age(0, 9 * day), "in the future");
    }

    #[test]
    fn dates_in_universal_time() {
        assert_eq!(utc(0), "1970-01-01 00:00:00");
        assert_eq!(utc(-1), "1969-12-31 23:59:59");
        assert_eq!(utc(951_782_400), "2000-02-29 00:00:00");
        assert_eq!(utc(1_709_251_199), "2024-02-29 23:59:59");
        assert_eq!(utc(4_107_542_400), "2100-03-01 00:00:00");
        assert_eq!(utc(1_798_761_599), "2026-12-31 23:59:59");
    }

    #[test]
    fn numbers_get_commas() {
        assert_eq!(["0", "999", "1,000", "1,234,567"], [0, 999, 1000, 1_234_567].map(number));
    }

    #[test]
    fn one_of_a_thing_is_singular() {
        assert_eq!(count(1, "file"), "1 file");
        assert_eq!(count(0, "file"), "0 files");
        assert_eq!(count(1200, "folder"), "1,200 folders");
    }

    #[test]
    fn names_cannot_control_the_terminal() {
        assert_eq!(printable(b"a\x1b[2Jb\n"), "a\u{FFFD}[2Jb\u{FFFD}");
        assert_eq!(printable("caf\u{e9}".as_bytes()), "caf\u{e9}");
        assert_eq!(printable(b"\xFFx"), "\u{FFFD}x");
    }
}
