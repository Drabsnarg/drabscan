//! A scan from start to saved, with the rules that protect the last good one.
//! The terminal and the window both go through here.

use crate::index::{Index, Store, key};
use crate::log::Log;
use crate::scan::{self, Options, Progress, Summary};
use crate::text::{self, printable};
use crate::volumes::{
    Drive, Kind, Room, Volumes, Watcher, exact, path_key, plain_bytes, resolve, stored_path,
};
use std::collections::HashSet;
use std::io;
use std::path::{Component, Path, PathBuf};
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
    /// Nobody asked for this scan: the program is bringing an earlier one of a
    /// drive of this computer up to date. It never reads a network drive, and
    /// never a place that was not scanned before.
    pub refresh: bool,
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

/// Whether a path is on a network drive once its links are followed. Each link
/// is read on this computer and judged by where it says it goes, so that the
/// network drive is not even asked whether the path exists.
fn leads_to_network(path: &Path, volumes: &Volumes) -> bool {
    let mut path = std::path::absolute(path).unwrap_or(path.into());
    // As many links as systems follow themselves.
    for _ in 0..40 {
        if volumes.is_network(&path) {
            return true;
        }
        let mut from_top: Vec<_> = path.ancestors().collect();
        from_top.reverse();
        let mut link = None;
        for part in from_top {
            // A network drive can be mounted anywhere on the way.
            if volumes.is_network(part) {
                return true;
            }
            if let Ok(target) = std::fs::read_link(part) {
                link = Some((part, target));
                break;
            }
        }
        let Some((part, target)) = link else { return false };
        let rest = path.strip_prefix(part).unwrap_or(Path::new(""));
        let mut next = part.parent().unwrap_or(part).to_path_buf();
        // Everything above the link is real, so `..` means the folder around it.
        for step in target.components() {
            match step {
                Component::ParentDir => drop(next.pop()),
                Component::CurDir => {}
                step => next.push(step),
            }
        }
        path = next.join(rest);
    }
    false
}

fn waits(shown: &str) -> Failed {
    format!("{shown} is on a network drive, so it waits until you scan it.").into()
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
    if request.refresh && leads_to_network(typed, &volumes) {
        return Err(waits(&shown));
    }
    let root = resolve(typed).map_err(|e| format!("Cannot open {shown}: {e}"))?;
    if request.refresh && volumes.is_network(&root) {
        return Err(waits(&shown));
    }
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
    let mut typed = std::path::absolute(typed).unwrap_or(root.clone());
    if request.refresh {
        let Some(old) = &old else {
            return Err(format!("{shown} has no scan to bring up to date.").into());
        };
        if looks_like_another_disk(old, &root) {
            return Err(keeps(format!(
                "{shown} looks like another disk than the one scanned before. The previous scan is kept."
            )));
        }
        if !all_here(old, &volumes) {
            return Err(keeps(format!(
                "The scan of {shown} also holds a disk that is not connected now. The previous scan is kept."
            )));
        }
        typed = stored_path(&old.typed).unwrap_or(typed);
    }
    store.remove_leftovers();
    if let Err(e) = log.started(&plain_bytes(&root)) {
        events(Event::LogProblem(e.to_string()));
    }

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
    /// How full it is, for a drive of this computer.
    pub room: Option<Room>,
    /// The scans of it, or of folders on it, by the names they were given.
    pub scans: Vec<PathBuf>,
}

/// For comparing only: a name that is not valid text loses some detail here.
fn stored(path: &[u8]) -> PathBuf {
    PathBuf::from(&*String::from_utf8_lossy(path))
}

/// The drive a scan is of. One of a share is never taken for one of a local
/// drive, as when a link leads to the share, or its mount folder is empty now.
fn drive_of<'v>(index: &Index, volumes: &'v Volumes) -> Option<&'v Drive> {
    let kind = if index.network { Kind::Network } else { Kind::Local };
    let names = [&index.typed, &index.root].into_iter();
    names.filter_map(|name| volumes.containing(&stored(name))).find(|drive| drive.kind == kind)
}

/// Whether every drive a scan was made of is here, and is on this computer.
fn all_here(index: &Index, volumes: &Volumes) -> bool {
    let local = |wanted: &Vec<u8>| {
        // A later mount hides an earlier one on the same folder.
        let mut there = volumes.drives.iter().rev().filter(|d| path_key(&d.path) == *wanted);
        there.next().is_some_and(|d| d.kind == Kind::Local)
    };
    index.drives.iter().all(local)
}

/// Every drive that holds files, from the system's own list and the saved
/// scans. Drives of this computer are asked how full they are, and network
/// drives are not touched.
pub fn drive_list(indexes: &[Index], volumes: &Volumes) -> Vec<DriveRow> {
    let drives = volumes.drives.iter().filter(|d| d.kind != Kind::System);
    drives
        .map(|drive| {
            let path = drive.path.as_os_str().as_encoded_bytes();
            let on_drive = |i: &Index| drive_of(i, volumes) == Some(drive);
            let scans = indexes.iter().filter(|i| on_drive(i));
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
                room: volumes.room(drive),
                scans: scans.filter_map(|i| stored_path(&i.typed)).collect(),
            }
        })
        .collect()
}

/// The saved scans that are on no drive of that list, such as a share that was
/// picked by its address, or a disk that is not connected.
pub fn off_list<'i>(indexes: &'i [Index], volumes: &Volumes) -> Vec<&'i Index> {
    indexes.iter().filter(|i| drive_of(i, volumes).is_none()).collect()
}

/// The scanned folders that can be brought up to date without asking anyone:
/// those on drives of this computer, as long as they are the drives that were
/// there before. No drive is touched to find out.
pub fn refreshable(indexes: &[Index], volumes: &Volumes) -> Vec<PathBuf> {
    let local = |index: &&Index| {
        let root = stored(&index.root);
        let drive = volumes.containing(&root);
        !index.network
            && !volumes.is_network(&root)
            && drive.is_some_and(|d| index.drives.first() == Some(&path_key(&d.path)))
            // Without one of its disks, the new scan would lose what is on it.
            && all_here(index, volumes)
    };
    let local: Vec<_> = indexes.iter().filter(local).collect();
    let within = |inner: &Index, outer: &Index| {
        outer.covers(&inner.root) && outer.drives.contains(&inner.drives[0])
    };
    let wanted = local.iter().enumerate().filter(|&(at, index)| {
        // A scan of the folder around it takes care of this one.
        !local.iter().enumerate().any(|(other, outer)| {
            other != at && within(index, outer) && (other < at || !within(outer, index))
        })
    });
    wanted.filter_map(|(_, index)| stored_path(&index.root)).collect()
}

/// Whether none of what was at the top of a scan is there any more, as when
/// another disk has taken its drive letter.
fn looks_like_another_disk(old: &Index, root: &Path) -> bool {
    // Systems put these on every disk.
    const EVERYWHERE: [&str; 9] = [
        "system volume information",
        "$recycle.bin",
        "desktop.ini",
        "lost+found",
        ".trashes",
        ".fseventsd",
        ".spotlight-v100",
        ".ds_store",
        ".temporaryitems",
    ];
    let telling = |name: &[u8]| {
        let name = String::from_utf8_lossy(name).to_lowercase();
        !EVERYWHERE.contains(&&*name)
    };
    let folders = old.dirs.iter().skip(1).filter(|d| d.parent == 0).map(|d| &*d.name);
    let files = (0..old.files.len()).filter(|&f| old.files.dir[f] == 0);
    let names = folders.chain(files.map(|f| old.file_name(f)));
    let before: HashSet<_> = names.filter(|name| telling(name)).map(key).collect();
    // A folder that cannot be listed is for the scan to report.
    let Ok(now) = std::fs::read_dir(exact(root)) else { return false };
    !before.is_empty()
        && !now.flatten().any(|e| before.contains(&key(e.file_name().as_encoded_bytes())))
}

/// How many folders or files are read at once when the person does not say.
/// A network drive gets fewer, to leave room for everyone else using it.
pub fn readers_for(network: bool, asked: Option<usize>) -> usize {
    asked.unwrap_or(if network { 4 } else { 8 })
}

#[cfg(test)]
mod tests {
    use super::readers_for;

    #[cfg(unix)]
    #[test]
    fn a_link_into_a_share_is_known_without_asking_the_share() {
        use super::leads_to_network;
        use crate::volumes::{Drive, Kind, Volumes};
        let keep = tempfile::tempdir().unwrap();
        let top = keep.path().canonicalize().unwrap();
        let link = |to: &str, name: &str| std::os::unix::fs::symlink(to, top.join(name)).unwrap();
        std::fs::create_dir(top.join("real")).unwrap();
        // None of what is on the share exists, so any answer comes from names.
        link(top.join("share/films").to_str().unwrap(), "direct");
        link("../share/films", "real/relative");
        link("direct", "twice");
        link("real", "local");
        link("loop", "loop");
        let drive =
            |path: &std::path::Path, kind| Drive { path: path.into(), kind, source: "".into() };
        let volumes = Volumes {
            drives: vec![
                drive("/".as_ref(), Kind::Local),
                drive(&top.join("share"), Kind::Network),
            ],
        };
        let leads = |name: &str| leads_to_network(&top.join(name), &volumes);
        for name in ["share", "direct/a", "real/relative", "twice/b", "local/relative/c"] {
            assert!(leads(name), "{name}");
        }
        for name in ["real", "local", "loop", "missing/a"] {
            assert!(!leads(name), "{name}");
        }
    }

    #[test]
    fn a_network_drive_is_read_more_gently_unless_the_person_says_otherwise() {
        assert_eq!(readers_for(false, None), 8);
        assert_eq!(readers_for(true, None), 4);
        assert_eq!(readers_for(true, Some(16)), 16);
        assert_eq!(readers_for(false, Some(1)), 1);
    }
}
