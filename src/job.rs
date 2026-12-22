//! A scan from start to saved, with the rules that protect the last good one.
//! The terminal and the window both go through here.

use crate::index::{Index, Store};
use crate::log::Log;
use crate::scan::{self, Options, Progress, Summary};
use crate::text::{self, printable};
use crate::volumes::{Kind, Volumes, Watcher, plain_bytes, resolve};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

pub struct Request<'a> {
    pub path: &'a Path,
    pub recheck: bool,
    /// `None` picks a number that suits the drive.
    pub readers: Option<usize>,
    /// Accept the result even if it looks like the drive went away.
    pub replace: bool,
    /// Set this to stop the scan.
    pub cancel: Option<&'a AtomicBool>,
}

pub enum Event {
    /// The folder is on a network drive. It is read because it was named.
    Network(String),
    /// The saved scan could not be used.
    StartingOver(String),
    Progress(Progress),
    /// The scan goes on, but the log could not be written.
    LogProblem(String),
}

pub struct Done {
    pub index: Index,
    pub summary: Summary,
    pub volumes: Volumes,
}

#[derive(Debug)]
pub struct Failed {
    pub message: String,
    /// Scanning again with `replace` would accept what was found.
    pub can_replace: bool,
    pub cancelled: bool,
}

impl From<String> for Failed {
    fn from(message: String) -> Failed {
        Failed { message, can_replace: false, cancelled: false }
    }
}

impl std::fmt::Debug for Done {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        write!(f, "a scan of {} files", self.index.files.len())
    }
}

pub fn scan(
    store: &Store,
    log: &Log,
    request: Request,
    events: &mut dyn FnMut(Event),
) -> Result<Done, Failed> {
    let result = attempt(store, log, &request, events);
    if let Err(failed) = &result
        && let Err(e) = log.failed(&failed.message)
    {
        events(Event::LogProblem(e.to_string()));
    }
    result
}

fn attempt(
    store: &Store,
    log: &Log,
    request: &Request,
    events: &mut dyn FnMut(Event),
) -> Result<Done, Failed> {
    let typed = request.path;
    let shown = printable(typed.as_os_str().as_encoded_bytes());
    let cancelled = || request.cancel.is_some_and(|c| c.load(Ordering::Relaxed));
    // Watching starts before the list is read, so no change can fall in between.
    let watched = Watcher::new().and_then(|watcher| Ok((watcher, Volumes::current()?)));
    let (watcher, volumes) = match watched {
        Ok((watcher, volumes)) => (Mutex::new(watcher), volumes),
        Err(e) => return Err(format!("The system did not say which drives it has: {e}").into()),
    };
    let root = resolve(typed).map_err(|e| format!("Cannot open {shown}: {e}"))?;
    if volumes.is_network(&root) {
        events(Event::Network(shown.clone()));
    }
    let saved = store.file_for(root.as_os_str().as_encoded_bytes());
    let old = match Index::load(&saved) {
        Ok(index) => Some(index),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {
            return Err(format!(
                "Cannot scan {shown}: {e}. Use that version, or --data for a separate place."
            )
            .into());
        }
        Err(e) => {
            events(Event::StartingOver(e.to_string()));
            None
        }
    };
    let keeps = |message: String| Failed { message, can_replace: true, cancelled: false };
    // The folder a share is mounted on stays when the share goes, and looks empty.
    if !request.replace && old.as_ref().is_some_and(|i| i.network) && !volumes.is_network(&root) {
        return Err(keeps(format!(
            "{shown} was a network drive before and is not connected now. The previous scan is kept."
        )));
    }
    store.remove_leftovers();
    if let Err(e) = log.started(&plain_bytes(&root)) {
        events(Event::LogProblem(e.to_string()));
    }
    let typed = std::path::absolute(typed).unwrap_or(root.clone());

    let mut progress = |now: Progress| events(Event::Progress(now));
    // Losing one of these saves costs nothing yet, and the last one reports its error.
    let mut checkpoint = |index: &Index| drop(store.save(index));
    let result = scan::run(Options {
        typed: &typed,
        changes: Some(&|| watcher.lock().unwrap().changed()),
        old: old.as_ref(),
        recheck: request.recheck,
        readers: readers_for(volumes.is_network(&root), request.readers),
        cancel: request.cancel,
        checkpoint: Some(&mut checkpoint),
        progress: Some(&mut progress),
        ..Options::new(&root, &volumes)
    });
    let (index, summary) = match result {
        Ok(done) => done,
        Err(e) => {
            let kept = if old.is_some() { " The previous scan is kept." } else { "" };
            return Err(Failed {
                message: format!("Cannot scan {shown}: {e}.{kept}"),
                can_replace: false,
                cancelled: cancelled(),
            });
        }
    };
    if !request.replace && index.files.is_empty() && old.is_some_and(|i| !i.files.is_empty()) {
        return Err(keeps(format!(
            "{shown} had files before and is empty now. The previous scan is kept."
        )));
    }
    if let Err(e) = store.save(&index) {
        return Err(format!(
            "The scan worked but could not be saved in {}: {e}",
            store.folder.display()
        )
        .into());
    }
    if let Err(e) = log.finished(&index, summary.opened) {
        events(Event::LogProblem(e.to_string()));
    }
    Ok(Done { index, summary, volumes })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Seconds since 1970 of that scan.
    Scanned(i64),
    Partly,
    NotScanned,
}

impl Status {
    pub fn words(&self, now: i64) -> String {
        match self {
            Status::Scanned(at) => format!("scanned {}", text::age(now, *at)),
            Status::Partly => "partly scanned".into(),
            Status::NotScanned => "not scanned".into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct DriveRow {
    pub path: PathBuf,
    pub network: bool,
    pub source: String,
    pub status: Status,
}

/// Every drive that holds files, from the system's own list and the saved
/// scans. No drive is touched.
pub fn drive_list(indexes: &[Index], volumes: &Volumes) -> Vec<DriveRow> {
    // Only for comparing: a name that is not valid text loses some detail here.
    let stored = |path: &[u8]| PathBuf::from(&*String::from_utf8_lossy(path));
    let drives = volumes.drives.iter().filter(|d| d.kind != Kind::System);
    drives
        .map(|drive| {
            let path = drive.path.as_os_str().as_encoded_bytes();
            let on_drive = |i: &Index| {
                let by_name = volumes.containing(&stored(&i.typed));
                by_name.or(volumes.containing(&stored(&i.root))) == Some(drive)
            };
            let status = match indexes.iter().find(|i| i.covers(path)) {
                Some(index) => Status::Scanned(index.scanned_at),
                None if indexes.iter().any(on_drive) => Status::Partly,
                None => Status::NotScanned,
            };
            DriveRow {
                path: drive.path.clone(),
                network: drive.kind == Kind::Network,
                source: drive.source.clone(),
                status,
            }
        })
        .collect()
}

/// How many folders or files are read at once when the person does not say.
/// A network drive gets fewer, to leave room for everyone else using it.
pub fn readers_for(network: bool, asked: Option<usize>) -> usize {
    asked.unwrap_or(if network { 4 } else { 8 })
}

#[cfg(test)]
mod tests {
    use super::readers_for;

    #[test]
    fn a_network_drive_is_read_more_gently_unless_the_person_says_otherwise() {
        assert_eq!(readers_for(false, None), 8);
        assert_eq!(readers_for(true, None), 4);
        assert_eq!(readers_for(true, Some(16)), 16);
        assert_eq!(readers_for(false, Some(1)), 1);
    }
}
