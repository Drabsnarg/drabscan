//! A short record of past scans and of changes to files, kept beside the saved scans and never sent
//! anywhere. It names folders, so it is as private as the scans are.

use crate::index::{Index, SkipReason};
use crate::text::{count, printable, size, utc};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::PathBuf;

/// At this size a new log starts and the last one is kept, so the two together
/// stay near 2 MB. One scan adds at most a few hundred lines.
const FULL: u64 = 1_000_000;
/// How many problems of one kind a scan writes out.
const MOST: usize = 100;

pub struct Log {
    folder: PathBuf,
}

impl Log {
    pub fn new(folder: PathBuf) -> Log {
        Log { folder }
    }

    pub fn started(&self, root: &[u8]) -> io::Result<()> {
        self.write(&[format!("scan started: {}", printable(root))])
    }

    pub fn failed(&self, reason: &str) -> io::Result<()> {
        self.write(&[format!("scan failed: {}", printable(reason.as_bytes()))])
    }

    pub fn finished(&self, index: &Index, opened: usize) -> io::Result<()> {
        let mut lines = Vec::new();
        let skipped = index.skipped.iter().filter_map(|s| {
            let what = match s.reason {
                SkipReason::Network => "network drive, not picked",
                SkipReason::InCloud => "stored online only",
                SkipReason::System => return None,
            };
            Some(format!("skipped: {} ({what})", printable(&s.path)))
        });
        most(&mut lines, skipped.collect(), "skipped");
        let unread = index.unread.iter().map(|u| {
            let reason = printable(u.reason.as_bytes());
            format!("could not read: {} ({reason})", printable(&u.path))
        });
        most(&mut lines, unread.collect(), "could not read");
        let end = if index.interrupted { "scan stopped early" } else { "scan finished" };
        lines.push(format!(
            "{end}: {}, {}, {}, opened {}",
            printable(&index.root),
            count(index.files.len() as u64, "file"),
            size(index.total_size()),
            count(opened as u64, "media file")
        ));
        self.write(&lines)
    }

    /// One line about something else that was done.
    pub fn note(&self, line: &str) -> io::Result<()> {
        self.write(&[printable(line.as_bytes())])
    }

    fn write(&self, lines: &[String]) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        let path = self.folder.join("drabscan.log");
        if fs::metadata(&path).is_ok_and(|d| d.is_file() && d.len() >= FULL) {
            fs::rename(&path, self.folder.join("drabscan.old.log"))?;
        }
        let now = utc(crate::text::now());
        let text: String = lines.iter().map(|line| format!("{now} UTC  {line}\n")).collect();
        // One write, so that two scans at once do not mix their lines.
        OpenOptions::new().create(true).append(true).open(path)?.write_all(text.as_bytes())
    }
}

fn most(lines: &mut Vec<String>, mut found: Vec<String>, what: &str) {
    let more = found.len().saturating_sub(MOST);
    found.truncate(MOST);
    lines.append(&mut found);
    if more > 0 {
        lines.push(format!("{what} {more} more"));
    }
}
