//! Walks a folder with several readers at once, then reads codecs from the
//! media files that are new or changed.

use crate::index::{Builder, Index, NO_DATE, NewFile, SkipReason, Skipped, Unread, codec, key};
use crate::media::{self, FileKind, source::Source};
use crate::room::{self, Names};
use crate::volumes::{Drive, Kind, Volumes, exact, is_inside, path_key, plain_bytes};
use std::collections::{HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, File, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, mpsc};
use std::time::{Duration, Instant, UNIX_EPOCH};

pub enum Progress {
    Listing { files: usize, size: u64 },
    ReadingCodecs { done: usize, total: usize },
}

/// Says whether the drives changed since it was last asked, and to what.
pub type Changes<'a> = dyn Fn() -> io::Result<Option<Volumes>> + Sync + 'a;

pub struct Options<'a> {
    pub root: &'a Path,
    /// The same folder as the user typed it, so that it can be found by that name too.
    pub typed: &'a Path,
    pub volumes: &'a Volumes,
    /// Asked before and after each folder is read, so that a share connected
    /// during the scan is left alone too.
    pub changes: Option<&'a Changes<'a>>,
    /// The previous scan of the same folder. Unchanged files keep their codec from it.
    pub old: Option<&'a Index>,
    /// Open every media file, even if it looks unchanged.
    pub recheck: bool,
    /// Set this to stop the scan. Stopped while listing, it ends in an error;
    /// stopped while reading codecs, what is known so far is returned.
    pub cancel: Option<&'a AtomicBool>,
    /// How many folders or files are read at once. Most of a network scan is
    /// waiting for answers, so this is about overlap and not processor cores.
    pub readers: usize,
    /// Called now and then with everything known so far, so it can be saved.
    pub checkpoint: Option<&'a mut dyn FnMut(&Index)>,
    pub checkpoint_every: Duration,
    pub progress: Option<&'a mut dyn FnMut(Progress)>,
}

impl<'a> Options<'a> {
    pub fn new(root: &'a Path, volumes: &'a Volumes) -> Options<'a> {
        Options {
            root,
            typed: root,
            volumes,
            changes: None,
            old: None,
            recheck: false,
            cancel: None,
            readers: 8,
            checkpoint: None,
            checkpoint_every: Duration::from_secs(15),
            progress: None,
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct Summary {
    pub opened: usize,
    pub reused: usize,
}

const TICK: Duration = Duration::from_millis(200);

pub fn run(mut options: Options) -> io::Result<(Index, Summary)> {
    // Fail now, before a previous index could be replaced by an empty one.
    // This also makes an automatic mount appear, before the drives are looked at.
    let exact_root = exact(options.root);
    let root = if fs::read_dir(&exact_root).is_ok() { exact_root } else { options.root.into() };
    fs::read_dir(&root)?;
    let guard = Guard::new(&options)?;

    let mut builder = Builder::new(plain_bytes(options.root), crate::text::now());
    builder.index().typed = plain_bytes(options.typed);
    builder.index().network = guard.is_network;
    if let Some(home) = &guard.home {
        builder.index().drives = vec![path_key(&home.path)];
        builder.index().source = home.source.clone();
    }
    // Drives of this computer mounted below are read as part of the scan.
    let below = options.volumes.below(options.root).into_iter();
    let read = below.filter(|d| d.kind == Kind::Local).map(|d| path_key(&d.path));
    builder.index().drives.extend(read);
    if let Some(old) = options.old {
        // Keeps codec numbers the same, so they can be copied over as they are.
        builder.index().codecs = old.codecs.clone();
    }
    let walk = walk(&mut options, &guard, &root, builder)?;
    // A share that dropped out partway would look like a sudden loss of files.
    fs::read_dir(&root)?;
    if guard.lost_root()? {
        return Err(io::Error::other("the drive was disconnected during the scan"));
    }

    let mut index = walk.builder.finish();
    let mut less = walk.less;
    less.extend(further_names(&index, walk.named));
    index.files.take_less(less);
    guard.name_late_drives(&mut index)?;
    let summary = Summary { opened: walk.to_open.len(), reused: walk.reused };
    read_codecs(&mut options, &guard, &mut index, walk.to_open);
    Ok((index, summary))
}

/// Keeps the readers off drives that were not picked, including those that are
/// connected while the scan runs.
struct Guard<'a> {
    root: &'a Path,
    changes: Option<&'a Changes<'a>>,
    drives: Mutex<Arc<Drives>>,
    /// The drive that holds the scanned folder.
    home: Option<Drive>,
    is_network: bool,
}

/// The drives at one moment.
struct Drives {
    volumes: Volumes,
    /// Drives mounted below the scanned folder, by path key.
    mounts: HashMap<Vec<u8>, Drive>,
    /// The folders those drives are mounted in, so the others need no lookup.
    around_mounts: HashSet<Vec<u8>>,
    changed: bool,
}

impl Drives {
    fn new(volumes: Volumes, root: &Path, changed: bool) -> Drives {
        let below: Vec<_> = volumes.below(root).into_iter().cloned().collect();
        Drives {
            volumes,
            around_mounts: below.iter().filter_map(|d| Some(path_key(d.path.parent()?))).collect(),
            mounts: below.into_iter().map(|d| (path_key(&d.path), d)).collect(),
            changed,
        }
    }
}

impl<'a> Guard<'a> {
    fn new(options: &Options<'a>) -> io::Result<Guard<'a>> {
        let was_network = options.volumes.is_network(options.root);
        let mut guard = Guard {
            root: options.root,
            changes: options.changes,
            drives: Mutex::new(Arc::new(Drives::new(options.volumes.clone(), options.root, false))),
            home: None,
            is_network: false,
        };
        let drives = guard.drives()?;
        guard.home = drives.volumes.containing(options.root).cloned();
        guard.is_network = drives.volumes.is_network(options.root);
        if guard.is_network && !was_network {
            return Err(io::Error::other(
                "a network drive was just connected there. Scan it again if you want to pick it",
            ));
        }
        Ok(guard)
    }

    /// The drives as they are right now.
    fn drives(&self) -> io::Result<Arc<Drives>> {
        let mut drives = self.drives.lock().unwrap();
        if let Some(volumes) = self.changes.map_or(Ok(None), |changes| changes())? {
            *drives = Arc::new(Drives::new(volumes, self.root, true));
        }
        Ok(drives.clone())
    }

    /// The drive that now holds `path`, if it is one to stay away from.
    /// Drives known from the start are skipped before their path gets this far.
    fn intruder(&self, drives: &Drives, path: &Path) -> Option<(SkipReason, String)> {
        if !drives.changed {
            return None;
        }
        let drive = drives.volumes.containing(path)?;
        let reason = skip_reason(drive.kind)?;
        (Some(drive) != self.home.as_ref()).then(|| (reason, drive.source.clone()))
    }

    /// Adds the drives that were connected after the scan had passed their
    /// folder. Nothing on them was read, and the report has to say so.
    fn name_late_drives(&self, index: &mut Index) -> io::Result<()> {
        let drives = self.drives()?;
        if !drives.changed {
            return Ok(());
        }
        for (place, drive) in &drives.mounts {
            let Some(reason) = skip_reason(drive.kind) else { continue };
            if index.skipped.iter().any(|s| is_inside(place, &key(&s.path))) {
                continue;
            }
            let mut above = drive.path.ancestors().skip(1);
            let dir = above.find_map(|path| index.find_dir(&plain_bytes(path))).unwrap_or(0);
            let (path, source) = (plain_bytes(&drive.path), drive.source.clone());
            index.skipped.push(Skipped { path, dir, reason, source });
        }
        Ok(())
    }

    fn lost_root(&self) -> io::Result<bool> {
        let drives = self.drives()?;
        Ok(drives.changed && drives.volumes.containing(self.root) != self.home.as_ref())
    }

    /// Whether a media file may still be opened.
    fn may_open(&self, path: &Path) -> bool {
        self.drives().is_ok_and(|drives| {
            self.intruder(&drives, path).is_none()
                && (!drives.changed || drives.volumes.containing(self.root) == self.home.as_ref())
        })
    }
}

fn skip_reason(kind: Kind) -> Option<SkipReason> {
    match kind {
        Kind::Network => Some(SkipReason::Network),
        Kind::System => Some(SkipReason::System),
        Kind::Local => None,
    }
}

/// Shared by the readers while they work through the folders.
struct Walk {
    builder: Builder,
    queue: Vec<(u32, PathBuf)>,
    /// Folders being read right now. The walk ends when this is 0 and the queue is empty.
    busy: usize,
    size: u64,
    reused: usize,
    to_open: Vec<(usize, PathBuf)>,
    /// The room of files that take less than their length.
    less: Vec<(u32, u64)>,
    /// Files that may have another name in this scan.
    named: Vec<(room::Id, u32)>,
    full: bool,
}

/// What one reader found in one folder.
#[derive(Default)]
struct Listing {
    names: Vec<u8>,
    files: Vec<ListedFile>,
    folders: Vec<(OsString, PathBuf)>,
    unread: Vec<(PathBuf, io::Error)>,
    skipped: Vec<(PathBuf, SkipReason, String)>,
    links: u64,
    reused: usize,
}

struct ListedFile {
    name_end: usize,
    length: u64,
    room: u64,
    id: Option<room::Id>,
    modified: i64,
    codec: u16,
    open: Option<PathBuf>,
}

fn walk(options: &mut Options, guard: &Guard, root: &Path, builder: Builder) -> io::Result<Walk> {
    let context = Context {
        guard,
        old: options.old.filter(|_| !options.recheck).map(OldCodecs::new),
        rooms: !guard.is_network,
        names: !guard.is_network && Names::can_repeat(root),
    };
    let shared = Mutex::new(Walk {
        builder,
        queue: vec![(0, root.into())],
        busy: 0,
        size: 0,
        reused: 0,
        to_open: Vec::new(),
        less: Vec::new(),
        named: Vec::new(),
        full: false,
    });
    let changed = Condvar::new();
    let cancel = options.cancel;
    let finished = |w: &Walk| w.full || stopped(cancel) || (w.busy == 0 && w.queue.is_empty());

    std::thread::scope(|scope| {
        for _ in 0..options.readers.max(1) {
            scope.spawn(|| {
                let mut walk = shared.lock().unwrap();
                loop {
                    if finished(&walk) {
                        changed.notify_all();
                        return;
                    }
                    let Some((id, path)) = walk.queue.pop() else {
                        walk = changed.wait(walk).unwrap();
                        continue;
                    };
                    walk.busy += 1;
                    drop(walk);
                    let listing = context.list(&path);
                    walk = shared.lock().unwrap();
                    walk.busy -= 1;
                    walk.add(id, listing);
                    changed.notify_all();
                }
            });
        }
        let mut walk = shared.lock().unwrap();
        while !finished(&walk) {
            let now =
                Progress::Listing { files: walk.builder.index().files.len(), size: walk.size };
            drop(walk);
            if let Some(progress) = &mut options.progress {
                progress(now);
            }
            walk = shared.lock().unwrap();
            let start = Instant::now();
            while !finished(&walk) && start.elapsed() < TICK {
                walk = changed.wait_timeout(walk, TICK).unwrap().0;
            }
        }
        // Wakes the readers that wait for work which is not coming.
        changed.notify_all();
    });
    if stopped(cancel) {
        return Err(io::Error::other("the scan was cancelled"));
    }
    let walk = shared.into_inner().unwrap();
    if walk.full {
        return Err(io::Error::other("this folder holds more files than one index can"));
    }
    Ok(walk)
}

/// The names of files that are counted under another name already. Of all names
/// the first in the alphabet counts, so that every scan picks the same one.
fn further_names(index: &Index, mut named: Vec<(room::Id, u32)>) -> Vec<(u32, u64)> {
    named.sort_unstable();
    let mut further = Vec::new();
    for names in named.chunk_by(|a, b| a.0 == b.0).filter(|names| names.len() > 1) {
        let counted = names.iter().min_by_key(|(_, file)| index.file_path(*file as usize));
        further.extend(names.iter().filter(|name| Some(*name) != counted).map(|n| (n.1, 0)));
    }
    further
}

fn stopped(cancel: Option<&AtomicBool>) -> bool {
    cancel.is_some_and(|c| c.load(Ordering::Relaxed))
}

impl Walk {
    fn add(&mut self, id: u32, listing: Listing) {
        let mut start = 0;
        for file in listing.files {
            let at = self.builder.index().files.len();
            self.builder.add_file(
                id,
                NewFile {
                    name: &listing.names[start..file.name_end],
                    size: file.length,
                    modified: file.modified,
                    codec: file.codec,
                },
            );
            start = file.name_end;
            self.size = self.size.saturating_add(file.room);
            if file.room < file.length {
                self.less.push((at as u32, file.room));
            }
            if let Some(id) = file.id {
                self.named.push((id, at as u32));
            }
            if let Some(path) = file.open {
                self.to_open.push((at, path));
            }
        }
        for (name, path) in listing.folders {
            let child = self.builder.add_dir(id, name.as_encoded_bytes());
            self.queue.push((child, path));
        }
        self.reused += listing.reused;
        self.full = self.builder.is_full();
        let index = self.builder.index();
        index.links += listing.links;
        index.unread.extend(listing.unread.into_iter().map(|(path, error)| Unread {
            path: plain_bytes(&path),
            dir: id,
            reason: reason(&error),
        }));
        index.skipped.extend(listing.skipped.into_iter().map(|(path, reason, source)| Skipped {
            path: plain_bytes(&path),
            dir: id,
            reason,
            source,
        }));
    }
}

fn reason(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::PermissionDenied => "permission denied".into(),
        // Usually deleted since its folder was listed. It can also be a name the
        // system cannot open, so it is listed instead of being dropped quietly.
        io::ErrorKind::NotFound => "not found, perhaps deleted during the scan".into(),
        _ => error.to_string(),
    }
}

/// What the readers need while listing folders.
struct Context<'a> {
    guard: &'a Guard<'a>,
    old: Option<OldCodecs<'a>>,
    /// Ask what each file takes on the disk.
    rooms: bool,
    /// Look for files with several names.
    names: bool,
}

impl Context<'_> {
    /// Lists one folder, unless it turns out to be on a drive nobody picked.
    fn list(&self, folder: &Path) -> Listing {
        let only = |unread, skipped| Listing { unread, skipped, ..Listing::default() };
        let not_ours = |drives: &Drives| {
            let (reason, source) = self.guard.intruder(drives, folder)?;
            Some(only(vec![], vec![(folder.into(), reason, source)]))
        };
        let drives = match self.guard.drives() {
            Ok(drives) => drives,
            Err(e) => return only(vec![(folder.into(), e)], vec![]),
        };
        if let Some(skipped) = not_ours(&drives) {
            return skipped;
        }
        let listing = self.read(folder, &drives);
        // A share may have taken this folder's place just before it was read.
        match self.guard.drives() {
            Ok(drives) => not_ours(&drives).unwrap_or(listing),
            Err(e) => only(vec![(folder.into(), e)], vec![]),
        }
    }

    fn read(&self, folder: &Path, drives: &Drives) -> Listing {
        let mut listing = Listing::default();
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            Err(e) => {
                listing.unread.push((folder.into(), e));
                return listing;
            }
        };
        let check_mounts =
            !drives.mounts.is_empty() && drives.around_mounts.contains(&path_key(folder));
        let mut old = None;
        let mut names = None;
        for entry in entries {
            let entry = match entry {
                Ok(entry) => entry,
                Err(e) => {
                    listing.unread.push((folder.into(), e));
                    break;
                }
            };
            // This comes before any question about the entry itself, because
            // asking would already contact the server behind a network drive.
            if check_mounts {
                let path = entry.path();
                if let Some(drive) = drives.mounts.get(&path_key(&path))
                    && let Some(reason) = skip_reason(drive.kind)
                {
                    listing.skipped.push((path, reason, drive.source.clone()));
                    continue;
                }
            }
            let kind = match entry.file_type() {
                Ok(kind) => kind,
                Err(e) => {
                    listing.unread.push((entry.path(), e));
                    continue;
                }
            };
            if kind.is_symlink() {
                note_link(&mut listing, entry.path(), &drives.volumes);
            } else if kind.is_dir() {
                let path = entry.path();
                if folder_is_in_cloud(&entry) {
                    listing.skipped.push((path, SkipReason::InCloud, String::new()));
                } else {
                    listing.folders.push((entry.file_name(), path));
                }
            } else if kind.is_file() {
                match entry.metadata() {
                    Ok(details) => {
                        let old = old.get_or_insert_with(|| {
                            self.old.as_ref().map(|o| o.folder(folder)).unwrap_or_default()
                        });
                        let room = if !self.rooms {
                            details.len()
                        } else if is_in_cloud(&details) {
                            // Not looked up: the question itself could bring it back.
                            0
                        } else {
                            room::taken(&entry, &details)
                        };
                        let id = if self.names {
                            let names = names.get_or_insert_with(|| Names::of(folder));
                            names.id(&entry.file_name(), &details)
                        } else {
                            None
                        };
                        listing.add_file(&entry, &details, old, room, id);
                    }
                    Err(e) => listing.unread.push((entry.path(), e)),
                }
            }
            // Anything else is a pipe, a socket or a device and holds no space.
        }
        listing
    }
}

/// Links are never followed: the target is either counted where it really is,
/// or lies outside the folder that was picked.
fn note_link(listing: &mut Listing, path: PathBuf, volumes: &Volumes) {
    listing.links += 1;
    if let Ok(target) = fs::read_link(&path)
        && target.is_absolute()
        && volumes.is_network(&target)
    {
        let source = match volumes.containing(&target) {
            Some(drive) if !drive.source.is_empty() => drive.source.clone(),
            _ => target.to_string_lossy().into_owned(),
        };
        listing.skipped.push((path, SkipReason::Network, source));
    }
}

impl Listing {
    fn add_file(
        &mut self,
        entry: &fs::DirEntry,
        details: &Metadata,
        old: &OldFolder,
        room: u64,
        id: Option<room::Id>,
    ) {
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        let length = details.len();
        let modified = modified(details);
        let mut open = None;
        let codec = match media::kind_from_name(name) {
            FileKind::NotMedia => codec::NOT_MEDIA,
            // Opening one of these would download it.
            _ if is_in_cloud(details) => codec::IN_CLOUD,
            // The codec list is shared, so the name is turned into a number later.
            FileKind::ByName(_) => codec::NOT_CHECKED,
            FileKind::NeedsProbe => match old.get(name) {
                Some(&(s, m, codec)) if (s, m) == (length, modified) && m != NO_DATE => {
                    self.reused += 1;
                    codec
                }
                _ => {
                    open = Some(entry.path());
                    codec::NOT_CHECKED
                }
            },
        };
        self.names.extend_from_slice(name);
        let name_end = self.names.len();
        self.files.push(ListedFile { name_end, length, room, id, modified, codec, open });
    }
}

fn modified(details: &Metadata) -> i64 {
    let Ok(time) = details.modified() else { return NO_DATE };
    let nanos = match time.duration_since(UNIX_EPOCH) {
        Ok(after) => i64::try_from(after.as_nanos()),
        Err(before) => i64::try_from(before.duration().as_nanos()).map(|n| -n),
    };
    nanos.unwrap_or(NO_DATE)
}

/// Whether the contents are only online, as OneDrive and iCloud do to save space.
#[cfg(windows)]
pub(crate) fn is_in_cloud(details: &Metadata) -> bool {
    use std::os::windows::fs::MetadataExt;
    const OFFLINE: u32 = 0x1000;
    const RECALL_ON_OPEN: u32 = 0x4_0000;
    const RECALL_ON_DATA_ACCESS: u32 = 0x40_0000;
    details.file_attributes() & (OFFLINE | RECALL_ON_OPEN | RECALL_ON_DATA_ACCESS) != 0
}

#[cfg(target_os = "macos")]
pub(crate) fn is_in_cloud(details: &Metadata) -> bool {
    use std::os::macos::fs::MetadataExt;
    const SF_DATALESS: u32 = 0x4000_0000;
    details.st_flags() & SF_DATALESS != 0
}

#[cfg(not(any(windows, target_os = "macos")))]
pub(crate) fn is_in_cloud(_: &Metadata) -> bool {
    false
}

/// Linux has no such folders, so there it does not cost a question per folder.
fn folder_is_in_cloud(entry: &fs::DirEntry) -> bool {
    cfg!(any(windows, target_os = "macos")) && entry.metadata().is_ok_and(|d| is_in_cloud(&d))
}

/// Length, date and codec of each media file in one folder of the previous scan.
type OldFolder<'a> = HashMap<&'a [u8], (u64, i64, u16)>;

struct OldCodecs<'a> {
    index: &'a Index,
    folders: HashMap<Vec<u8>, std::ops::Range<usize>>,
}

impl<'a> OldCodecs<'a> {
    fn new(index: &'a Index) -> OldCodecs<'a> {
        let mut folders = HashMap::new();
        let mut start = 0;
        for files in index.files.dir.chunk_by(|a, b| a == b) {
            let range = start..start + files.len();
            start = range.end;
            if range.clone().any(|f| can_reuse(index.files.codec[f])) {
                folders.insert(index.dir_path(files[0]), range);
            }
        }
        OldCodecs { index, folders }
    }

    fn folder(&self, path: &Path) -> OldFolder<'a> {
        let range = self.folders.get(&plain_bytes(path)).cloned();
        let files = &self.index.files;
        range
            .unwrap_or_default()
            .filter(|&f| can_reuse(files.codec[f]))
            .map(|f| {
                (self.index.file_name(f), (self.index.length(f), files.modified[f], files.codec[f]))
            })
            .collect()
    }
}

fn can_reuse(codec: u16) -> bool {
    codec == codec::UNKNOWN || codec >= codec::FIRST_NAMED
}

/// The second half of a scan, and on a network share the slow one. The list of
/// files is complete by now, so saving it along the way means a stopped scan
/// only has the remaining files left to open.
fn read_codecs(
    options: &mut Options,
    guard: &Guard,
    index: &mut Index,
    to_open: Vec<(usize, PathBuf)>,
) {
    name_frames(index);
    if to_open.is_empty() {
        return;
    }
    index.interrupted = true;
    let mut every = options.checkpoint_every;
    let mut save = |index: &Index| {
        if let Some(checkpoint) = &mut options.checkpoint {
            let start = Instant::now();
            checkpoint(index);
            // A huge index on a slow disk must not spend its time saving.
            every = every.max(start.elapsed() * 20);
        }
        (Instant::now(), every)
    };
    let (mut last_save, mut wait) = save(index);
    let mut last_progress = Instant::now();

    let next = AtomicUsize::new(0);
    let cancel = options.cancel;
    let mut read = 0;
    let total = to_open.len();
    let (send, results) = mpsc::sync_channel(1024);
    std::thread::scope(|scope| {
        for _ in 0..options.readers.clamp(1, total) {
            let send = send.clone();
            let (next, to_open) = (&next, &to_open);
            scope.spawn(move || {
                while !stopped(cancel)
                    && let Some((file, path)) = to_open.get(next.fetch_add(1, Ordering::Relaxed))
                {
                    if !guard.may_open(path) {
                        continue;
                    }
                    let codec = File::open(path)
                        .and_then(Source::from_file)
                        .and_then(|mut source| media::probe(&mut source));
                    if send.send((*file, codec)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        for (done, (file, codec)) in results.iter().enumerate() {
            read += 1;
            index.files.codec[file] = match codec {
                Ok(Some(name)) => index.codec_number(&name),
                Ok(None) => codec::UNKNOWN,
                Err(_) => codec::UNREADABLE,
            };
            if done + 1 < total && last_save.elapsed() >= wait {
                (last_save, wait) = save(index);
            }
            if last_progress.elapsed() >= TICK {
                last_progress = Instant::now();
                if let Some(progress) = &mut options.progress {
                    progress(Progress::ReadingCodecs { done: done + 1, total });
                }
            }
        }
    });
    // Cancelled, or left out because a drive changed.
    index.interrupted = read < total;
}

/// Gives frame sequences their codec, which the file name alone decides.
fn name_frames(index: &mut Index) {
    for file in 0..index.files.len() {
        if index.files.codec[file] == codec::NOT_CHECKED
            && let FileKind::ByName(name) = media::kind_from_name(index.file_name(file))
        {
            index.files.codec[file] = index.codec_number(name);
        }
    }
}
