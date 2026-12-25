//! Files that are there more than once, byte for byte the same.
//!
//! This only finds them. Files are opened for reading, and nothing is changed.
//! The saved scan says which files have the same length; only those are read,
//! and most that differ are told apart by their first block.

use crate::index::{Index, key};
use crate::report::Selection;
use crate::scan::is_in_cloud;
use crate::text::{count, number, size};
use crate::volumes::{Volumes, Watcher, exact, is_inside, path_key, stored_path};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::collections::hash_map::Entry;
use std::fs::{self, File};
use std::io::{self, Read};
use std::path::Path;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, PoisonError, mpsc};
use std::time::{Duration, Instant};

/// Pictures as cameras, phones and scanners write them, raw ones included.
const PHOTOS: &str = "jpg jpeg jpe jfif png gif bmp tif tiff webp heic heif hif avif jxl \
    dng raw arw srf sr2 cr2 cr3 crw nef nrw orf raf rw2 rwl pef srw 3fr fff iiq mef mos erf x3f \
    kdc dcr";

/// How much of each file is read before it is read whole.
const FIRST: usize = 64 * 1024;
const BLOCK: usize = 1024 * 1024;
/// How many first blocks are read at once, as in a scan. Files are read whole
/// one at a time, which suits spinning disks and leaves a share some room.
const READERS: usize = 8;
const READERS_ON_NETWORK: usize = 4;
const TICK: Duration = Duration::from_millis(200);

pub fn is_photo(name: &[u8]) -> bool {
    // `._name.jpg` is what a Mac keeps beside a photo on other systems' drives.
    let dot = name.iter().rposition(|&b| b == b'.').filter(|&at| at > 0);
    let Some(dot) = dot.filter(|_| !name.starts_with(b"._")) else { return false };
    PHOTOS.split_whitespace().any(|known| known.as_bytes().eq_ignore_ascii_case(&name[dot + 1..]))
}

pub struct Copy {
    pub path: Vec<u8>,
    /// Nanoseconds since 1970, or `NO_DATE`.
    pub modified: i64,
    /// How many further names (hard links) of this same file were found.
    pub more_names: usize,
}

impl Copy {
    /// Why deleting this one alone would free nothing, if so.
    pub fn names_words(&self) -> Option<String> {
        let more = count(self.more_names as u64, "more name");
        (self.more_names > 0).then(|| format!("this file has {more}, not counted as a copy"))
    }
}

/// Two or more files with the same content, the longest unchanged first.
pub struct Group {
    /// How long each of them is.
    pub length: u64,
    pub copies: Vec<Copy>,
}

impl Group {
    /// The length of all copies but one.
    pub fn extra(&self) -> u64 {
        self.length.saturating_mul(self.copies.len().saturating_sub(1) as u64)
    }
}

#[derive(Default)]
pub struct Found {
    /// The most extra space first.
    pub groups: Vec<Group>,
    /// How many files were considered. Empty ones are not.
    pub files: usize,
    /// Whether only photos were considered.
    pub photos_only: bool,
    /// Those that could not be compared, and why.
    pub unread: Vec<(Vec<u8>, String)>,
    /// Left alone, because reading them would download them.
    pub online_only: usize,
    /// Left alone, because they are on a network drive that was not picked.
    pub network: usize,
}

impl Found {
    pub fn extra(&self) -> u64 {
        self.groups.iter().fold(0, |sum, group| sum.saturating_add(group.extra()))
    }

    /// Some of what was looked at, such as `2 photos`.
    pub fn count(&self, files: usize) -> String {
        count(files as u64, if self.photos_only { "photo" } else { "file" })
    }

    pub fn words(&self) -> String {
        let looked = self.count(self.files - self.network);
        let these = self.count(self.groups.len());
        let have = match self.groups.len() {
            0 => {
                let thing = if self.photos_only { "photo" } else { "file" };
                return format!("No {thing} is there twice, of {looked} looked at.");
            }
            1 => "has",
            _ => "have",
        };
        let extra = size(self.extra());
        format!("{these} {have} copies, of {looked} looked at. The extra ones add up to {extra}.")
    }

    pub fn network_words(&self) -> String {
        let were = if self.network == 1 { "was" } else { "were" };
        format!("{} on network drives {were} not read", self.count(self.network))
    }

    pub fn online_words(&self) -> String {
        let were = if self.online_only == 1 { "was" } else { "were" };
        format!("{} stored online only {were} not compared", self.count(self.online_only))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Progress {
    /// Reading the first block of each, counted in files.
    Starting { done: usize, total: usize },
    /// Reading the rest of those that may still be the same, in bytes.
    Reading { done: u64, total: u64 },
}

impl Progress {
    pub fn words(&self) -> String {
        match *self {
            Progress::Starting { done, total } => {
                format!("Looking at files: {} of {}", number(done as u64), number(total as u64))
            }
            Progress::Reading { done, total } => {
                format!("Comparing files: {} of {}", size(done), size(total))
            }
        }
    }
}

/// Says whether the drives changed since it was last asked, and to what.
pub type Changes<'a> = dyn FnMut() -> io::Result<Option<Volumes>> + Send + 'a;

pub struct Options<'a> {
    pub volumes: Volumes,
    /// Asked before each file is read, so that a share connected meanwhile is
    /// left alone too.
    pub changes: Option<&'a mut Changes<'a>>,
    /// Folders on network drives that may be read. All others are left alone.
    pub picked: &'a [Vec<u8>],
    /// Look at pictures only, and not at every file.
    pub photos_only: bool,
    /// Set this to stop.
    pub cancel: Option<&'a AtomicBool>,
    pub progress: Option<&'a mut dyn FnMut(Progress)>,
}

impl<'a> Options<'a> {
    pub fn new(volumes: Volumes) -> Options<'a> {
        Options {
            volumes,
            changes: None,
            picked: &[],
            photos_only: false,
            cancel: None,
            progress: None,
        }
    }
}

/// `find` with the drives of this computer, watched while it runs.
pub fn look(
    selection: &Selection,
    picked: &[Vec<u8>],
    photos_only: bool,
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(Progress),
) -> io::Result<Option<Found>> {
    // Watching starts before the list is read, so no change can fall in between.
    let mut watcher = Watcher::new()?;
    let volumes = Volumes::current()?;
    let mut changes = || watcher.changed();
    Ok(find(
        selection,
        Options {
            volumes,
            changes: Some(&mut changes),
            picked,
            photos_only,
            cancel,
            progress: Some(progress),
        },
    ))
}

struct Candidate<'a> {
    index: &'a Index,
    /// Its number in the index.
    at: usize,
    path: Vec<u8>,
    length: u64,
    modified: i64,
    more_names: usize,
}

type Hash = [u8; 32];
type Start = Result<(Hash, Option<Id>), Not>;
/// The same for two names of one file.
type Id = (u64, u64);

/// Compares the files of a selection. `None` if it was stopped.
pub fn find(selection: &Selection, options: Options) -> Option<Found> {
    let Options { volumes, changes, picked, photos_only, cancel, progress } = options;
    let mut found = Found { photos_only, ..Found::default() };
    let files = same_length(selection, &volumes, picked, &mut found);
    let drives = Drives { volumes: Some(Arc::new(volumes)), times: 0, changes };
    let reader = Reader { drives: Mutex::new(drives), picked, cancel };
    let mut said = Said { progress, last: None };

    // The start of each, which for a small file is all of it.
    let mut starts = first_blocks(&reader, &files, &mut said);
    let mut started: Vec<(Candidate, Hash)> = Vec::new();
    let mut ids: HashMap<(Id, u64, Hash), usize> = HashMap::new();
    for (file, start) in files.into_iter().zip(&mut starts) {
        let (hash, id) = match start.take() {
            Some(Ok(read)) => read,
            None | Some(Err(Not::Stopped)) => return None,
            Some(Err(why)) => {
                found.leave_out(file, why);
                continue;
            }
        };
        if let Some(id) = id {
            // With the content, as not every server numbers its files truthfully.
            match ids.entry((id, file.length, hash)) {
                Entry::Occupied(first) => {
                    let first = &mut started[*first.get()].0;
                    first.more_names += 1;
                    // Known by the first of its names in the alphabet.
                    if file.path < first.path {
                        first.path = file.path;
                    }
                    continue;
                }
                Entry::Vacant(new) => new.insert(started.len()),
            };
        }
        started.push((file, hash));
    }
    let mut alike: HashMap<(u64, Hash), usize> = HashMap::new();
    for (file, hash) in &started {
        *alike.entry((file.length, *hash)).or_default() += 1;
    }
    started.retain(|(file, hash)| alike[&(file.length, *hash)] > 1);

    // The whole of those that are still alike, in the order they lie on the disk.
    let total = started.iter().fold(0u64, |sum, (file, _)| sum.saturating_add(file.length));
    let mut done = 0u64;
    let mut same: HashMap<(u64, Hash), Vec<Copy>> = HashMap::new();
    let mut hand = Hand::default();
    for (file, mut hash) in started {
        let before = done;
        said.say(Progress::Reading { done, total }, false);
        if file.length > FIRST as u64 {
            let mut more = |bytes| {
                done += bytes;
                said.say(Progress::Reading { done, total }, false);
            };
            hash = match reader.read(&mut hand, &file, u64::MAX, &mut more) {
                Ok((hash, _)) => hash,
                Err(Not::Stopped) => return None,
                Err(why) => {
                    done = before.saturating_add(file.length);
                    found.leave_out(file, why);
                    continue;
                }
            };
        }
        done = before.saturating_add(file.length);
        let Candidate { path, length, modified, more_names, .. } = file;
        same.entry((length, hash)).or_default().push(Copy { path, modified, more_names });
    }
    said.say(Progress::Reading { done, total }, true);

    let groups = same.into_iter().filter(|(_, copies)| copies.len() > 1);
    found.groups = groups.map(|((length, _), copies)| Group { length, copies }).collect();
    for group in &mut found.groups {
        group.copies.sort_by(|a, b| (a.modified, &a.path).cmp(&(b.modified, &b.path)));
    }
    found.groups.sort_by(|a, b| {
        b.extra().cmp(&a.extra()).then_with(|| a.copies[0].path.cmp(&b.copies[0].path))
    });
    Some(found)
}

/// The hash of the first block of each file, read by several at once. One that
/// is missing was not read, because it was stopped.
fn first_blocks(reader: &Reader, files: &[Candidate], said: &mut Said) -> Vec<Option<Start>> {
    let total = files.len();
    let mut starts: Vec<Option<Start>> = std::iter::repeat_with(|| None).take(total).collect();
    if total == 0 {
        return starts;
    }
    said.say(Progress::Starting { done: 0, total }, false);
    let next = AtomicUsize::new(0);
    let readers = if reader.picked.is_empty() { READERS } else { READERS_ON_NETWORK };
    let (send, results) = mpsc::sync_channel(1024);
    std::thread::scope(|scope| {
        for _ in 0..readers.min(total) {
            let (send, next) = (send.clone(), &next);
            scope.spawn(move || {
                let mut hand = Hand::default();
                while !reader.stopped() {
                    let at = next.fetch_add(1, Ordering::Relaxed);
                    let Some(file) = files.get(at) else { break };
                    let read = reader.read(&mut hand, file, FIRST as u64, &mut |_| ());
                    if send.send((at, read)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(send);
        for (done, (at, read)) in results.iter().enumerate() {
            starts[at] = Some(read);
            said.say(Progress::Starting { done: done + 1, total }, false);
        }
    });
    starts
}

/// The files that share their length with another one that may be read.
fn same_length<'a>(
    selection: &Selection<'a>,
    volumes: &Volumes,
    picked: &[Vec<u8>],
    found: &mut Found,
) -> Vec<Candidate<'a>> {
    let mut files = Vec::new();
    let mut lengths: HashMap<u64, usize> = HashMap::new();
    for part in &selection.parts {
        let index = part.index;
        // Files of one folder sit next to each other, so each is asked about once.
        let mut folder = None;
        for file in part.files() {
            let length = index.length(file);
            if length == 0 || (found.photos_only && !is_photo(index.file_name(file))) {
                continue;
            }
            found.files += 1;
            let dir = index.files.dir[file];
            let may = match folder {
                Some((last, may)) if last == dir => may,
                _ => {
                    let path = index.dir_path(dir);
                    // By name only: links are looked at when the file is read.
                    let near = |path: &Path| !volumes.is_network(path);
                    let may = may_read(index, &path, volumes, picked, near);
                    folder = Some((dir, may));
                    may
                }
            };
            if may {
                *lengths.entry(length).or_default() += 1;
                files.push((index, file, length));
            } else {
                found.network += 1;
            }
        }
    }
    files.retain(|(_, _, length)| lengths[length] > 1);
    let candidate = |(index, file, length): (&'a Index, usize, u64)| Candidate {
        index,
        at: file,
        path: index.file_path(file),
        length,
        modified: index.files.modified[file],
        more_names: 0,
    };
    files.into_iter().map(candidate).collect()
}

/// Whether a path of a scan may be read: it is on this computer, or below a
/// folder of the same network drive that was picked.
fn may_read(
    index: &Index,
    path: &[u8],
    volumes: &Volumes,
    picked: &[Vec<u8>],
    near: impl Fn(&Path) -> bool,
) -> bool {
    // A name that cannot be written as a path cannot be read either, and the
    // reader says so.
    let Some(full) = stored_path(path) else { return !index.network };
    if !index.network && near(&full) {
        return true;
    }
    let drive = |path: &Path| volumes.containing(path).map(|drive| path_key(&drive.path));
    picked.iter().any(|pick| {
        let Some(pick_path) = stored_path(pick) else { return false };
        is_inside(&key(path), &key(pick))
            && drive(&full) == drive(&pick_path)
            // A folder of this computer picks nothing on a network drive.
            && if index.network {
                is_inside(&key(pick), &key(&index.root))
            } else {
                volumes.leads_to_network(&pick_path)
            }
    })
}

/// Why a file was not compared.
enum Not {
    Stopped,
    Picked,
    Here,
    Read(String),
}

impl From<io::Error> for Not {
    fn from(error: io::Error) -> Not {
        Not::Read(error.to_string())
    }
}

impl Found {
    fn leave_out(&mut self, file: Candidate, why: Not) {
        match why {
            Not::Stopped => {}
            Not::Picked => self.network += 1,
            Not::Here => self.online_only += 1,
            Not::Read(why) => self.unread.push((file.path, why)),
        }
    }
}

/// The drives as they were last heard of.
struct Drives<'a> {
    /// `None` once the system could not say which it has.
    volumes: Option<Arc<Volumes>>,
    /// Counts the changes.
    times: u64,
    changes: Option<&'a mut Changes<'a>>,
}

struct Reader<'a> {
    drives: Mutex<Drives<'a>>,
    picked: &'a [Vec<u8>],
    cancel: Option<&'a AtomicBool>,
}

/// What one thread keeps from file to file.
#[derive(Default)]
struct Hand {
    buffer: Vec<u8>,
    /// Whether the folder it read last may be read, and as of which change of
    /// the drives. Files of one folder come after each other.
    folder: Option<(*const Index, Vec<u8>, u64, bool)>,
}

impl Reader<'_> {
    fn drives(&self) -> Result<(Arc<Volumes>, u64), Not> {
        let mut drives = self.drives.lock().unwrap_or_else(PoisonError::into_inner);
        let news = drives.changes.as_mut().map_or(Ok(None), |changes| changes());
        match news {
            Ok(None) => {}
            Ok(Some(volumes)) => {
                drives.volumes = Some(Arc::new(volumes));
                drives.times += 1;
            }
            Err(_) => drives.volumes = None,
        }
        match &drives.volumes {
            Some(volumes) => Ok((volumes.clone(), drives.times)),
            None => Err(Not::Read("the system did not say which drives it has".into())),
        }
    }

    /// Whether a file may be read, going by the folder it is in. The file itself
    /// is no link: that is looked at before it is opened.
    fn may_read(&self, hand: &mut Hand, file: &Candidate) -> Result<bool, Not> {
        let (volumes, times) = self.drives()?;
        let folder = file.index.dir_path(file.index.files.dir[file.at]);
        if let Some((index, last, as_of, may)) = &hand.folder
            && (*index, last, *as_of) == (std::ptr::from_ref(file.index), &folder, times)
        {
            return Ok(*may);
        }
        let near = |path: &Path| !volumes.leads_to_network(path);
        let may = may_read(file.index, &folder, &volumes, self.picked, near);
        hand.folder = Some((file.index, folder, times, may));
        Ok(may)
    }

    /// The hash of the first `most` bytes of a file, and which file it is.
    fn read(
        &self,
        hand: &mut Hand,
        candidate: &Candidate,
        most: u64,
        more: &mut dyn FnMut(u64),
    ) -> Start {
        if self.stopped() {
            return Err(Not::Stopped);
        }
        if !self.may_read(hand, candidate)? {
            return Err(Not::Picked);
        }
        let path = stored_path(&candidate.path)
            .ok_or_else(|| Not::Read("its name cannot be passed to the system".into()))?;
        let path = exact(&path);
        // Asked before it is opened, as opening could already download it.
        let details = fs::symlink_metadata(&path)?;
        let changed = || Not::Read("changed since the scan".into());
        if !details.is_file() || details.len() != candidate.length {
            return Err(changed());
        }
        if is_in_cloud(&details) {
            return Err(Not::Here);
        }
        let mut file = File::open(&path)?;
        let id = id(&file);
        let mut hash = Sha256::new();
        let wanted = most.min(candidate.length);
        let mut read = 0;
        hand.buffer.resize(BLOCK.min(wanted as usize).max(hand.buffer.len()), 0);
        while read < wanted {
            if self.stopped() {
                return Err(Not::Stopped);
            }
            let block = (wanted - read).min(BLOCK as u64) as usize;
            match file.read(&mut hand.buffer[..block]) {
                Ok(0) => return Err(changed()),
                Ok(bytes) => {
                    hash.update(&hand.buffer[..bytes]);
                    read += bytes as u64;
                    more(bytes as u64);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        // It may have grown while it was read.
        if file.metadata()?.len() != candidate.length {
            return Err(changed());
        }
        Ok((hash.finalize().into(), id))
    }

    fn stopped(&self) -> bool {
        self.cancel.is_some_and(|cancel| cancel.load(Ordering::Relaxed))
    }
}

struct Said<'a> {
    progress: Option<&'a mut dyn FnMut(Progress)>,
    last: Option<Instant>,
}

impl Said<'_> {
    fn say(&mut self, now: Progress, always: bool) {
        if let Some(progress) = &mut self.progress
            && (always || self.last.is_none_or(|last| last.elapsed() >= TICK))
        {
            self.last = Some(Instant::now());
            progress(now);
        }
    }
}

#[cfg(unix)]
fn id(file: &File) -> Option<Id> {
    use std::os::unix::fs::MetadataExt;
    file.metadata().ok().map(|details| (details.dev(), details.ino()))
}

/// A server may give every file the number 0, which then says nothing.
#[cfg(windows)]
fn id(file: &File) -> Option<Id> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::Storage::FileSystem::{
        BY_HANDLE_FILE_INFORMATION, GetFileInformationByHandle,
    };
    // SAFETY: every field of it is a number, for which zero is a value.
    let mut about: BY_HANDLE_FILE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: the handle is open and `about` outlives the call.
    let done = unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut about) };
    let number = u64::from(about.nFileIndexHigh) << 32 | u64::from(about.nFileIndexLow);
    (done != 0 && number != 0).then_some((about.dwVolumeSerialNumber.into(), number))
}
