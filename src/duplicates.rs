//! Photos that are there more than once, byte for byte the same.
//!
//! This only finds them. Files are opened for reading, and nothing is changed.
//! The saved scan says which photos have the same length; only those are read,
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
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

/// Pictures as cameras, phones and scanners write them, raw ones included.
const PHOTOS: &str = "jpg jpeg jpe jfif png gif bmp tif tiff webp heic heif hif avif jxl \
    dng raw arw srf sr2 cr2 cr3 crw nef nrw orf raf rw2 rwl pef srw 3fr fff iiq mef mos erf x3f \
    kdc dcr";

/// How much of each photo is read before it is read whole.
const FIRST: usize = 64 * 1024;
const BLOCK: usize = 1024 * 1024;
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
    /// How many photos were considered.
    pub photos: usize,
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

    pub fn words(&self) -> String {
        let photos = count((self.photos - self.network) as u64, "photo");
        match self.groups.len() as u64 {
            0 => format!("No photo is there twice, of {photos} looked at."),
            n => {
                let have = if n == 1 { "has" } else { "have" };
                let extra = size(self.extra());
                let these = count(n, "photo");
                format!(
                    "{these} {have} copies, of {photos} looked at. The extra ones add up to {extra}."
                )
            }
        }
    }

    pub fn network_words(&self) -> String {
        let n = self.network as u64;
        let were = if n == 1 { "was" } else { "were" };
        format!("{} on network drives {were} not read", count(n, "photo"))
    }

    pub fn online_words(&self) -> String {
        let n = self.online_only as u64;
        let were = if n == 1 { "was" } else { "were" };
        format!("{} stored online only {were} not compared", count(n, "photo"))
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
                format!("Looking at photos: {} of {}", number(done as u64), number(total as u64))
            }
            Progress::Reading { done, total } => {
                format!("Comparing photos: {} of {}", size(done), size(total))
            }
        }
    }
}

/// Says whether the drives changed since it was last asked, and to what.
pub type Changes<'a> = dyn FnMut() -> io::Result<Option<Volumes>> + 'a;

pub struct Options<'a> {
    pub volumes: Volumes,
    /// Asked before each photo is read, so that a share connected meanwhile is
    /// left alone too.
    pub changes: Option<&'a mut Changes<'a>>,
    /// Folders on network drives that may be read. All others are left alone.
    pub picked: &'a [Vec<u8>],
    /// Set this to stop.
    pub cancel: Option<&'a AtomicBool>,
    pub progress: Option<&'a mut dyn FnMut(Progress)>,
}

impl<'a> Options<'a> {
    pub fn new(volumes: Volumes) -> Options<'a> {
        Options { volumes, changes: None, picked: &[], cancel: None, progress: None }
    }
}

/// `find` with the drives of this computer, watched while it runs.
pub fn look(
    selection: &Selection,
    picked: &[Vec<u8>],
    cancel: Option<&AtomicBool>,
    progress: &mut dyn FnMut(Progress),
) -> io::Result<Option<Found>> {
    // Watching starts before the list is read, so no change can fall in between.
    let mut watcher = Watcher::new()?;
    let volumes = Volumes::current()?;
    let mut changes = || watcher.changed();
    Ok(find(
        selection,
        Options { volumes, changes: Some(&mut changes), picked, cancel, progress: Some(progress) },
    ))
}

struct Photo<'a> {
    index: &'a Index,
    path: Vec<u8>,
    length: u64,
    modified: i64,
    more_names: usize,
}

type Hash = [u8; 32];
/// The same for two names of one file.
type Id = (u64, u64);

/// Compares the photos of a selection. `None` if it was stopped.
pub fn find(selection: &Selection, options: Options) -> Option<Found> {
    let Options { volumes, changes, picked, cancel, progress } = options;
    let mut found = Found::default();
    let photos = same_length(selection, &volumes, picked, &mut found);
    let mut reader =
        Reader { volumes: Some(volumes), changes, picked, cancel, buffer: vec![0; BLOCK] };
    let mut said = Said { progress, last: None };

    // The start of each, which for a small photo is all of it.
    let total = photos.len();
    let mut started: Vec<(Photo, Hash)> = Vec::new();
    let mut files: HashMap<(Id, u64, Hash), usize> = HashMap::new();
    for (done, photo) in photos.into_iter().enumerate() {
        said.say(Progress::Starting { done, total }, false);
        let (hash, id) = match reader.read(&photo, FIRST as u64, &mut |_| ()) {
            Ok(read) => read,
            Err(Not::Stopped) => return None,
            Err(why) => {
                found.leave_out(photo, why);
                continue;
            }
        };
        if let Some(id) = id {
            // With the content, as not every server numbers its files truthfully.
            match files.entry((id, photo.length, hash)) {
                Entry::Occupied(first) => {
                    let first = &mut started[*first.get()].0;
                    first.more_names += 1;
                    // Known by the first of its names in the alphabet.
                    if photo.path < first.path {
                        first.path = photo.path;
                    }
                    continue;
                }
                Entry::Vacant(new) => new.insert(started.len()),
            };
        }
        started.push((photo, hash));
    }
    let mut alike: HashMap<(u64, Hash), usize> = HashMap::new();
    for (photo, hash) in &started {
        *alike.entry((photo.length, *hash)).or_default() += 1;
    }
    started.retain(|(photo, hash)| alike[&(photo.length, *hash)] > 1);

    // The whole of those that are still alike, in the order they lie on the disk.
    let total = started.iter().fold(0u64, |sum, (photo, _)| sum.saturating_add(photo.length));
    let mut done = 0u64;
    let mut same: HashMap<(u64, Hash), Vec<Copy>> = HashMap::new();
    for (photo, mut hash) in started {
        let before = done;
        said.say(Progress::Reading { done, total }, false);
        if photo.length > FIRST as u64 {
            let mut more = |bytes| {
                done += bytes;
                said.say(Progress::Reading { done, total }, false);
            };
            hash = match reader.read(&photo, u64::MAX, &mut more) {
                Ok((hash, _)) => hash,
                Err(Not::Stopped) => return None,
                Err(why) => {
                    done = before.saturating_add(photo.length);
                    found.leave_out(photo, why);
                    continue;
                }
            };
        }
        done = before.saturating_add(photo.length);
        let Photo { path, length, modified, more_names, .. } = photo;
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

/// The photos that share their length with another one that may be read.
fn same_length<'a>(
    selection: &Selection<'a>,
    volumes: &Volumes,
    picked: &[Vec<u8>],
    found: &mut Found,
) -> Vec<Photo<'a>> {
    let mut photos = Vec::new();
    let mut lengths: HashMap<u64, usize> = HashMap::new();
    for part in &selection.parts {
        let index = part.index;
        // Files of one folder sit next to each other, so each is asked about once.
        let mut folder = None;
        for file in part.files() {
            let length = index.length(file);
            if length == 0 || !is_photo(index.file_name(file)) {
                continue;
            }
            found.photos += 1;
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
                photos.push((index, file, length));
            } else {
                found.network += 1;
            }
        }
    }
    photos.retain(|(_, _, length)| lengths[length] > 1);
    let photo = |(index, file, length): (&'a Index, usize, u64)| Photo {
        index,
        path: index.file_path(file),
        length,
        modified: index.files.modified[file],
        more_names: 0,
    };
    photos.into_iter().map(photo).collect()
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

/// Why a photo was not compared.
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
    fn leave_out(&mut self, photo: Photo, why: Not) {
        match why {
            Not::Stopped => {}
            Not::Picked => self.network += 1,
            Not::Here => self.online_only += 1,
            Not::Read(why) => self.unread.push((photo.path, why)),
        }
    }
}

struct Reader<'a> {
    /// `None` once the system could not say which drives it has.
    volumes: Option<Volumes>,
    changes: Option<&'a mut Changes<'a>>,
    picked: &'a [Vec<u8>],
    cancel: Option<&'a AtomicBool>,
    buffer: Vec<u8>,
}

impl Reader<'_> {
    /// The hash of the first `most` bytes of a photo, and which file it is.
    fn read(
        &mut self,
        photo: &Photo,
        most: u64,
        more: &mut dyn FnMut(u64),
    ) -> Result<(Hash, Option<Id>), Not> {
        if self.stopped() {
            return Err(Not::Stopped);
        }
        if let Some(changes) = &mut self.changes {
            match changes() {
                Ok(None) => {}
                Ok(volumes) => self.volumes = volumes,
                Err(_) => self.volumes = None,
            }
        }
        let Some(volumes) = &self.volumes else {
            return Err(Not::Read("the system did not say which drives it has".into()));
        };
        let near = |path: &Path| !volumes.leads_to_network(path);
        if !may_read(photo.index, &photo.path, volumes, self.picked, near) {
            return Err(Not::Picked);
        }
        let path = stored_path(&photo.path)
            .ok_or_else(|| Not::Read("its name cannot be passed to the system".into()))?;
        let path = exact(&path);
        // Asked before it is opened, as opening could already download it.
        let details = fs::symlink_metadata(&path)?;
        let changed = || Not::Read("changed since the scan".into());
        if !details.is_file() || details.len() != photo.length {
            return Err(changed());
        }
        if is_in_cloud(&details) {
            return Err(Not::Here);
        }
        let mut file = File::open(&path)?;
        let id = id(&file);
        let mut hash = Sha256::new();
        let wanted = most.min(photo.length);
        let mut read = 0;
        while read < wanted {
            if self.stopped() {
                return Err(Not::Stopped);
            }
            let block = (wanted - read).min(BLOCK as u64) as usize;
            match file.read(&mut self.buffer[..block]) {
                Ok(0) => return Err(changed()),
                Ok(bytes) => {
                    hash.update(&self.buffer[..bytes]);
                    read += bytes as u64;
                    more(bytes as u64);
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e.into()),
            }
        }
        // It may have grown while it was read.
        if file.metadata()?.len() != photo.length {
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
