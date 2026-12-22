//! What past uninstall runs did, read back from the log.

use std::path::Path;

/// The last thing the log says about one app in one run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Seconds since 1970.
    pub when: i64,
    pub app: String,
    pub result: String,
}

impl Entry {
    pub fn removed(&self) -> bool {
        self.result == "uninstalled"
    }
}

const STARTED: &str = "uninstaller started";
/// How each result in the log begins. An app's own name may hold a colon.
const RESULTS: [&str; 7] = [
    STARTED,
    "uninstalled",
    "still installed",
    "skipped while",
    "no longer listed",
    "not uninstalled",
    "not started",
];

/// Newest first. A missing log means nothing has been uninstalled yet.
pub fn read(log: &Path) -> Vec<Entry> {
    parse(&std::fs::read_to_string(log).unwrap_or_default())
}

fn parse(text: &str) -> Vec<Entry> {
    let mut entries: Vec<Entry> = Vec::new();
    for line in text.lines() {
        let Some((stamp, rest)) = line.split_once(" UTC  ") else { continue };
        let Some(when) = seconds(stamp) else { continue };
        let cut = RESULTS.iter().filter_map(|r| rest.find(&format!(": {r}"))).min();
        let Some(cut) = cut else { continue };
        let (app, result) = (rest[..cut].to_string(), rest[cut + 2..].to_string());
        // A result takes the place of the line that said it had started.
        let started = entries.iter().rposition(|e| e.app == app && e.result == STARTED);
        match started {
            Some(at) if result != STARTED => entries[at] = Entry { when, app, result },
            _ => entries.push(Entry { when, app, result }),
        }
    }
    for entry in &mut entries {
        if entry.result == STARTED {
            entry.result = "started, and no result was recorded".into();
        }
    }
    entries.reverse();
    entries
}

/// Reads `2026-12-22 04:45:08` as universal time.
fn seconds(stamp: &str) -> Option<i64> {
    let mut numbers = stamp.split(['-', ' ', ':']).map(|n| n.parse::<i64>().ok());
    let mut next = || numbers.next().flatten();
    let (year, month, day) = (next()?, next()?, next()?);
    let (hour, minute, second) = (next()?, next()?, next()?);
    // Counts from 1 March, which puts the leap day at the end of a year.
    let year = if month <= 2 { year - 1 } else { year };
    let month = if month <= 2 { month + 9 } else { month - 3 };
    let era = year.div_euclid(400);
    let of_era = year.rem_euclid(400);
    let of_year = (153 * month + 2) / 5 + day - 1;
    let days = era * 146_097 + of_era * 365 + of_era / 4 - of_era / 100 + of_year - 719_468;
    Some(days * 86_400 + hour * 3600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_app_of_a_run_is_told_once_newest_first() {
        let log = "2026-01-02 03:04:05 UTC  Paint Demo: uninstaller started\n\
                   2026-01-02 03:04:09 UTC  Paint Demo: uninstalled\n\
                   not a line of the log\n\
                   2026-01-02 03:05:00 UTC  Tool: The Sequel: uninstaller started\n\
                   2026-01-02 03:06:00 UTC  Tool: The Sequel: not uninstalled, why: none\n\
                   2026-01-03 00:00:00 UTC  Half Done: uninstaller started\n";
        let entries = parse(log);
        let told: Vec<_> = entries.iter().map(|e| (e.app.as_str(), e.result.as_str())).collect();
        assert_eq!(
            told,
            [
                ("Half Done", "started, and no result was recorded"),
                ("Tool: The Sequel", "not uninstalled, why: none"),
                ("Paint Demo", "uninstalled"),
            ]
        );
        assert!(entries[2].removed());
        assert_eq!(drabscan::text::utc(entries[2].when), "2026-01-02 03:04:09");
    }
}
