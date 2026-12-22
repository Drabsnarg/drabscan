//! A date and time as this computer writes its own clock.

use drabscan::index::NO_DATE;

/// `2026-12-22 11:40`, in local time where the system can say it.
pub fn local(seconds: i64) -> String {
    let shifted = seconds + offset(seconds);
    drabscan::text::utc(shifted).chars().take(16).collect()
}

/// The same from a file's time, which is in nanoseconds and may be unknown.
pub fn file(modified: i64) -> String {
    if modified == NO_DATE {
        return String::new();
    }
    local(modified.div_euclid(1_000_000_000))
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
            .args(["--exact", "when::tests::the_clock_is_local_on_unix"])
            .env(AGAIN, "1")
            // The rule is spelled out, so that no zone files are needed.
            .env("TZ", "EST5EDT,M3.2.0,M11.1.0")
            .output()
            .unwrap();
        let said = String::from_utf8_lossy(&run.stdout);
        assert!(run.status.success() && said.contains("1 passed"), "{said}");
    }
}
