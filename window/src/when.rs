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

#[cfg(not(windows))]
fn offset(_: i64) -> i64 {
    0
}
