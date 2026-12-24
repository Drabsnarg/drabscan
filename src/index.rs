//! The saved list of files that every answer comes from.
//!
//! Names are kept as raw bytes, because a file name does not have to be valid
//! text. Files of one folder sit next to each other, and a folder always comes
//! after its parent; the rest of the program relies on both.

use crate::volumes::{is_inside, path_key};
use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

const MAGIC: &[u8; 8] = b"DRABSCAN";
const VERSION: u32 = 5;
/// The oldest layout that still opens. It held only full lengths.
const OLDEST: u32 = 4;
const HEADER: usize = 16;

/// Stands in for a date the system could not give.
pub const NO_DATE: i64 = i64::MIN;

/// Codec numbers with a fixed meaning. Numbers from `FIRST_NAMED` up refer to
/// the index's own list of names.
pub mod codec {
    pub const NOT_MEDIA: u16 = 0;
    pub const UNKNOWN: u16 = 1;
    pub const UNREADABLE: u16 = 2;
    pub const IN_CLOUD: u16 = 3;
    pub const NOT_CHECKED: u16 = 4;
    pub const FIXED: [&str; 5] = [
        "Other: not media",
        "Other: media, codec not recognized",
        "Other: media, could not be opened",
        "Other: media stored online only, not opened",
        "Other: media, not checked yet",
    ];
    pub const FIRST_NAMED: u16 = FIXED.len() as u16;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Dir {
    pub parent: u32,
    pub name: Box<[u8]>,
}

/// One entry per file in each list.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Files {
    pub dir: Vec<u32>,
    /// The room each takes on the disk. See `Index::length`.
    pub size: Vec<u64>,
    /// Nanoseconds since 1970, or `NO_DATE`.
    pub modified: Vec<i64>,
    pub codec: Vec<u16>,
    name_end: Vec<u32>,
    names: Vec<u8>,
    /// The full length of each file that takes less room than that, by file.
    longer: Vec<(u32, u64)>,
}

impl Files {
    pub fn len(&self) -> usize {
        self.dir.len()
    }

    pub fn is_empty(&self) -> bool {
        self.dir.is_empty()
    }

    /// Notes files that take less room than their length: sparse or compressed
    /// ones, ones that are only online, and further names of a counted file.
    /// Before this, `size` is the length. To be called once.
    pub(crate) fn take_less(&mut self, mut rooms: Vec<(u32, u64)>) {
        // Named twice, the smaller room is the right one.
        rooms.sort_unstable();
        rooms.dedup_by_key(|(file, _)| *file);
        for (file, room) in rooms {
            let size = &mut self.size[file as usize];
            if room < *size {
                self.longer.push((file, *size));
                *size = room;
            }
        }
        self.longer.shrink_to_fit();
    }
}

/// A folder (or, rarely, a file) that the system would not let us read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Unread {
    pub path: Vec<u8>,
    /// The closest folder that is in the index.
    pub dir: u32,
    pub reason: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkipReason {
    Network,
    System,
    /// A folder whose contents live online and would be downloaded by looking.
    InCloud,
}

/// A place that was left alone on purpose.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub path: Vec<u8>,
    pub dir: u32,
    pub reason: SkipReason,
    pub source: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Index {
    pub root: Vec<u8>,
    /// The root as the user typed it, which can differ: `Z:\` for `\\nas\media`.
    pub typed: Vec<u8>,
    /// Seconds since 1970.
    pub scanned_at: i64,
    /// On a network drive when it was scanned.
    pub network: bool,
    /// Where the drives whose files it read were mounted. The first one holds
    /// the root; the others are drives of this computer mounted below it.
    pub drives: Vec<Vec<u8>>,
    /// What the root's drive was connected to, such as `//nas/media`.
    pub source: String,
    /// Saved partway through reading codecs.
    pub interrupted: bool,
    /// Saved by a version that counted every file at its full length.
    pub full_lengths: bool,
    /// Links that were seen and not followed.
    pub links: u64,
    pub dirs: Vec<Dir>,
    pub files: Files,
    pub codecs: Vec<String>,
    pub unread: Vec<Unread>,
    pub skipped: Vec<Skipped>,
}

pub struct NewFile<'a> {
    pub name: &'a [u8],
    pub size: u64,
    pub modified: i64,
    pub codec: u16,
}

pub struct Builder {
    index: Index,
}

impl Builder {
    pub fn new(root: Vec<u8>, scanned_at: i64) -> Builder {
        Builder {
            index: Index {
                typed: root.clone(),
                root,
                scanned_at,
                network: false,
                drives: vec![Vec::new()],
                source: String::new(),
                interrupted: false,
                full_lengths: false,
                links: 0,
                // Folder 0 is the root. It is its own parent and has no name.
                dirs: vec![Dir { parent: 0, name: Box::default() }],
                files: Files::default(),
                codecs: Vec::new(),
                unread: Vec::new(),
                skipped: Vec::new(),
            },
        }
    }

    pub fn index(&mut self) -> &mut Index {
        &mut self.index
    }

    pub fn add_dir(&mut self, parent: u32, name: &[u8]) -> u32 {
        self.index.dirs.push(Dir { parent, name: name.into() });
        (self.index.dirs.len() - 1) as u32
    }

    /// Files of one folder must be added together.
    pub fn add_file(&mut self, dir: u32, file: NewFile) {
        let files = &mut self.index.files;
        files.dir.push(dir);
        files.size.push(file.size);
        files.modified.push(file.modified);
        files.codec.push(file.codec);
        files.names.extend_from_slice(file.name);
        files.name_end.push(files.names.len() as u32);
    }

    /// Whether another folder of ordinary size might not fit the file format,
    /// which holds 4 GB of names. That is over 100 million files.
    pub fn is_full(&self) -> bool {
        const LIMIT: usize = u32::MAX as usize - (1 << 28);
        self.index.files.names.len() > LIMIT || self.index.dirs.len() > LIMIT
    }

    pub fn finish(self) -> Index {
        self.index
    }
}

impl Index {
    pub fn file_name(&self, file: usize) -> &[u8] {
        let start = if file == 0 { 0 } else { self.files.name_end[file - 1] as usize };
        &self.files.names[start..self.files.name_end[file] as usize]
    }

    /// How long the file says it is, which can be more than the room it takes.
    pub fn length(&self, file: usize) -> u64 {
        let longer = &self.files.longer;
        match longer.binary_search_by_key(&(file as u32), |(file, _)| *file) {
            Ok(at) => longer[at].1,
            Err(_) => self.files.size[file],
        }
    }

    /// The files that take less room than their length, and how much less.
    pub fn shorter(&self) -> impl Iterator<Item = (usize, u64)> {
        let longer = self.files.longer.iter();
        longer.map(|&(file, length)| (file as usize, length - self.files.size[file as usize]))
    }

    pub fn total_size(&self) -> u64 {
        self.files.size.iter().fold(0, |sum, &size| sum.saturating_add(size))
    }

    pub fn separator(&self) -> u8 {
        if self.root.first() == Some(&b'/') { b'/' } else { b'\\' }
    }

    /// The path of `dir` below `base`, without a leading separator.
    pub fn path_below(&self, base: u32, mut dir: u32) -> Vec<u8> {
        let mut parts = Vec::new();
        while dir != base && dir != 0 {
            let d = &self.dirs[dir as usize];
            parts.push(&*d.name);
            dir = d.parent;
        }
        parts.reverse();
        parts.join(&self.separator())
    }

    pub fn dir_path(&self, dir: u32) -> Vec<u8> {
        self.join(self.root.clone(), &self.path_below(0, dir))
    }

    pub fn file_path(&self, file: usize) -> Vec<u8> {
        self.join(self.dir_path(self.files.dir[file]), self.file_name(file))
    }

    fn join(&self, mut path: Vec<u8>, more: &[u8]) -> Vec<u8> {
        if !more.is_empty() {
            if path.last() != Some(&self.separator()) {
                path.push(self.separator());
            }
            path.extend_from_slice(more);
        }
        path
    }

    /// The folder at `path`, if this index covers it.
    pub fn find_dir(&self, path: &[u8]) -> Option<u32> {
        let path = key(path);
        [&self.root, &self.typed].into_iter().find_map(|root| {
            let root = key(root);
            if !is_inside(&path, &root) {
                return None;
            }
            path[root.len()..]
                .split(|&b| b == b'/' || (cfg!(windows) && b == b'\\'))
                .filter(|part| !part.is_empty())
                .try_fold(0u32, |at, part| {
                    let child = self.dirs.iter().enumerate().skip(1);
                    let mut child = child.filter(|(_, d)| d.parent == at && key(&d.name) == part);
                    child.next().map(|(id, _)| id as u32)
                })
        })
    }

    /// Whether this index already counts everything a scan of `path` would.
    pub fn covers(&self, path: &[u8]) -> bool {
        let path = key(path);
        [&self.root, &self.typed].iter().any(|root| is_inside(&path, &key(root)))
            && !self.skipped.iter().any(|s| is_inside(&path, &key(&s.path)))
    }

    pub fn codec_name(&self, codec: u16) -> &str {
        match codec.checked_sub(codec::FIRST_NAMED) {
            Some(named) => &self.codecs[named as usize],
            None => codec::FIXED[codec as usize],
        }
    }

    pub fn codec_label(&self, file: usize) -> &str {
        self.codec_name(self.files.codec[file])
    }

    /// The number for a codec name, adding it to the list when it is new.
    pub fn codec_number(&mut self, name: &str) -> u16 {
        let at = self.codecs.iter().position(|c| c == name).unwrap_or_else(|| {
            // Damaged files can make up any number of codes. Real ones are few.
            if self.codecs.len() < 5000 {
                self.codecs.push(name.into());
                self.codecs.len() - 1
            } else {
                usize::MAX
            }
        });
        u16::try_from(at).map_or(codec::UNKNOWN, |at| codec::FIRST_NAMED + at)
    }

    /// Writes a temporary file and moves it into place, so a crash or a full
    /// disk leaves the previous index as it was.
    pub fn save(&self, path: &Path) -> io::Result<()> {
        let body = self.encode();
        let mut hash = crc32fast::Hasher::new();
        hash.update(&VERSION.to_le_bytes());
        hash.update(&body);
        let temporary = path.with_extension(format!("tmp{}", std::process::id()));
        let written = File::create(&temporary).and_then(|mut file| {
            file.write_all(MAGIC)?;
            file.write_all(&VERSION.to_le_bytes())?;
            file.write_all(&hash.finalize().to_le_bytes())?;
            file.write_all(&body)?;
            file.sync_all()
        });
        let moved = written.and_then(|()| fs::rename(&temporary, path));
        if moved.is_err() {
            let _ = fs::remove_file(&temporary);
        }
        moved
    }

    pub fn load(path: &Path) -> io::Result<Index> {
        let bytes = fs::read(path)?;
        let damaged = || io::Error::new(io::ErrorKind::InvalidData, "the saved index is damaged");
        if bytes.len() < HEADER || &bytes[..8] != MAGIC {
            return Err(damaged());
        }
        let version = u32::from_le_bytes(bytes[8..12].try_into().unwrap());
        // Numbers beyond this are damage and not a version anyone released.
        if (VERSION + 1..1000).contains(&version) {
            return Err(io::Error::new(
                io::ErrorKind::Unsupported,
                "the saved index was made by a newer drabscan",
            ));
        }
        if (1..OLDEST).contains(&version) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidData,
                "the saved index was made by an older drabscan",
            ));
        }
        let mut hash = crc32fast::Hasher::new();
        hash.update(&bytes[8..12]);
        hash.update(&bytes[HEADER..]);
        if !(OLDEST..=VERSION).contains(&version) || hash.finalize().to_le_bytes() != bytes[12..16]
        {
            return Err(damaged());
        }
        Index::decode(&mut Reader(&bytes[HEADER..]), version).ok_or_else(damaged)
    }

    fn encode(&self) -> Vec<u8> {
        let f = &self.files;
        let mut out =
            Vec::with_capacity(f.names.len() + f.len() * 26 + self.dirs.len() * 32 + 4096);
        put(&mut out, &self.root);
        put(&mut out, &self.typed);
        out.extend(self.scanned_at.to_le_bytes());
        out.push(self.network as u8);
        out.extend((self.drives.len() as u64).to_le_bytes());
        self.drives.iter().for_each(|drive| put(&mut out, drive));
        put(&mut out, self.source.as_bytes());
        out.push(self.interrupted as u8);
        out.extend(self.links.to_le_bytes());

        out.extend((self.codecs.len() as u64).to_le_bytes());
        for name in &self.codecs {
            put(&mut out, name.as_bytes());
        }
        out.extend((self.dirs.len() as u64).to_le_bytes());
        for dir in &self.dirs {
            out.extend(dir.parent.to_le_bytes());
            put(&mut out, &dir.name);
        }
        out.extend((f.len() as u64).to_le_bytes());
        f.dir.iter().for_each(|v| out.extend(v.to_le_bytes()));
        f.size.iter().for_each(|v| out.extend(v.to_le_bytes()));
        f.modified.iter().for_each(|v| out.extend(v.to_le_bytes()));
        f.codec.iter().for_each(|v| out.extend(v.to_le_bytes()));
        f.name_end.iter().for_each(|v| out.extend(v.to_le_bytes()));
        put(&mut out, &f.names);

        out.extend((self.unread.len() as u64).to_le_bytes());
        for u in &self.unread {
            put(&mut out, &u.path);
            out.extend(u.dir.to_le_bytes());
            put(&mut out, u.reason.as_bytes());
        }
        out.extend((self.skipped.len() as u64).to_le_bytes());
        for s in &self.skipped {
            put(&mut out, &s.path);
            out.extend(s.dir.to_le_bytes());
            out.push(s.reason as u8);
            put(&mut out, s.source.as_bytes());
        }
        out.extend((f.longer.len() as u64).to_le_bytes());
        for (file, length) in &f.longer {
            out.extend(file.to_le_bytes());
            out.extend(length.to_le_bytes());
        }
        out
    }

    fn decode(r: &mut Reader, version: u32) -> Option<Index> {
        let root = r.bytes()?.to_vec();
        let typed = r.bytes()?.to_vec();
        let scanned_at = i64::from_le_bytes(r.array()?);
        let network = r.array::<1>()?[0] != 0;
        let drives =
            (0..r.count(8)?).map(|_| r.bytes().map(<[u8]>::to_vec)).collect::<Option<Vec<_>>>()?;
        let source = r.string()?;
        let interrupted = r.array::<1>()?[0] != 0;
        let links = u64::from_le_bytes(r.array()?);
        let codecs = (0..r.count(8)?).map(|_| r.string()).collect::<Option<Vec<_>>>()?;
        let dirs = (0..r.count(12)?)
            .map(|id| {
                let parent = u32::from_le_bytes(r.array()?);
                let in_order = (parent as usize) < id || (id == 0 && parent == 0);
                in_order.then_some(Dir { parent, name: r.bytes()?.into() })
            })
            .collect::<Option<Vec<_>>>()?;
        let count = r.count(26)?;
        let mut files = Files {
            dir: r.column(count, u32::from_le_bytes)?,
            size: r.column(count, u64::from_le_bytes)?,
            modified: r.column(count, i64::from_le_bytes)?,
            codec: r.column(count, u16::from_le_bytes)?,
            name_end: r.column(count, u32::from_le_bytes)?,
            names: r.bytes()?.to_vec(),
            longer: Vec::new(),
        };
        let unread = (0..r.count(20)?)
            .map(|_| {
                Some(Unread {
                    path: r.bytes()?.to_vec(),
                    dir: u32::from_le_bytes(r.array()?),
                    reason: r.string()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;
        let skipped = (0..r.count(21)?)
            .map(|_| {
                Some(Skipped {
                    path: r.bytes()?.to_vec(),
                    dir: u32::from_le_bytes(r.array()?),
                    reason: match r.array::<1>()?[0] {
                        0 => SkipReason::Network,
                        1 => SkipReason::System,
                        2 => SkipReason::InCloud,
                        _ => return None,
                    },
                    source: r.string()?,
                })
            })
            .collect::<Option<Vec<_>>>()?;

        if version > OLDEST {
            files.longer = (0..r.count(12)?)
                .map(|_| Some((u32::from_le_bytes(r.array()?), u64::from_le_bytes(r.array()?))))
                .collect::<Option<Vec<_>>>()?;
        }

        // Every number that points somewhere has to point at something real.
        let known_dir = |dir: &u32| (*dir as usize) < dirs.len();
        let sound = files.dir.iter().all(known_dir)
            && unread.iter().all(|u| known_dir(&u.dir))
            && skipped.iter().all(|s| known_dir(&s.dir))
            && !drives.is_empty()
            && files.codec.iter().all(|&c| (c as usize) < codec::FIXED.len() + codecs.len())
            && files.name_end.is_sorted()
            && files.name_end.last().map_or(0, |&e| e as usize) == files.names.len()
            && files.longer.is_sorted_by(|a, b| a.0 < b.0)
            && files.longer.iter().all(|&(file, length)| {
                files.size.get(file as usize).is_some_and(|&size| size < length)
            })
            && r.0.is_empty();
        sound.then_some(Index {
            root,
            typed,
            scanned_at,
            network,
            drives,
            source,
            interrupted,
            full_lengths: version == OLDEST,
            links,
            dirs,
            files,
            codecs,
            unread,
            skipped,
        })
    }
}

fn put(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend((bytes.len() as u64).to_le_bytes());
    out.extend_from_slice(bytes);
}

struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, len: usize) -> Option<&'a [u8]> {
        let (taken, rest) = self.0.split_at_checked(len)?;
        self.0 = rest;
        Some(taken)
    }

    fn array<const N: usize>(&mut self) -> Option<[u8; N]> {
        self.take(N)?.try_into().ok()
    }

    /// How many items follow. Each takes at least `smallest` bytes, so a wrong
    /// count cannot ask for more memory than the file could fill.
    fn count(&mut self, smallest: usize) -> Option<usize> {
        let count = usize::try_from(u64::from_le_bytes(self.array()?)).ok()?;
        (count <= self.0.len() / smallest).then_some(count)
    }

    fn bytes(&mut self) -> Option<&'a [u8]> {
        let len = self.count(1)?;
        self.take(len)
    }

    fn string(&mut self) -> Option<String> {
        String::from_utf8(self.bytes()?.to_vec()).ok()
    }

    fn column<T, const N: usize>(
        &mut self,
        count: usize,
        read: fn([u8; N]) -> T,
    ) -> Option<Vec<T>> {
        let bytes = self.take(count.checked_mul(N)?)?;
        Some(bytes.as_chunks::<N>().0.iter().map(|c| read(*c)).collect())
    }
}

/// `path_key` for a path that is stored as bytes.
pub(crate) fn key(path: &[u8]) -> Vec<u8> {
    if cfg!(windows) {
        path_key(Path::new(&*String::from_utf8_lossy(path)))
    } else {
        let end = path.iter().rposition(|&b| b != b'/').map_or(path.len().min(1), |at| at + 1);
        path[..end].to_vec()
    }
}

/// The folder where indexes are kept, one file per scanned folder.
pub struct Store {
    pub folder: PathBuf,
}

impl Store {
    /// The place each system sets aside for a program's own data.
    pub fn default_folder() -> Option<PathBuf> {
        let from = |name: &str| std::env::var_os(name).filter(|v| !v.is_empty()).map(PathBuf::from);
        if let Some(chosen) = from("DRABSCAN_DATA") {
            return Some(chosen);
        }
        let base = if cfg!(windows) {
            from("LOCALAPPDATA")
        } else if cfg!(target_os = "macos") {
            from("HOME").map(|home| home.join("Library/Application Support"))
        } else {
            from("XDG_DATA_HOME").or_else(|| from("HOME").map(|home| home.join(".local/share")))
        };
        Some(base?.join("drabscan"))
    }

    pub fn file_for(&self, root: &[u8]) -> PathBuf {
        // FNV-1a, 64 bits: the name only has to be stable and different per folder.
        let hash = key(root).iter().fold(0xcbf2_9ce4_8422_2325u64, |hash, &b| {
            (hash ^ b as u64).wrapping_mul(0x0100_0000_01b3)
        });
        self.folder.join(format!("{hash:016x}.drabscan"))
    }

    pub fn save(&self, index: &Index) -> io::Result<()> {
        fs::create_dir_all(&self.folder)?;
        index.save(&self.file_for(&index.root))
    }

    /// Removes half-written files that a killed scan left behind. A save takes
    /// seconds, so one that is an hour old belongs to nobody any more.
    pub fn remove_leftovers(&self) {
        let is_leftover = |path: &Path| {
            let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("");
            let name = path.file_stem().and_then(|n| n.to_str()).unwrap_or("");
            ext.strip_prefix("tmp")
                .is_some_and(|id| !id.is_empty() && id.bytes().all(|b| b.is_ascii_digit()))
                && name.len() == 16
                && name.bytes().all(|b| b.is_ascii_hexdigit())
        };
        for entry in fs::read_dir(&self.folder).into_iter().flatten().flatten() {
            let old = entry
                .metadata()
                .and_then(|d| d.modified())
                .is_ok_and(|t| t.elapsed().is_ok_and(|age| age.as_secs() > 3600));
            if old && is_leftover(&entry.path()) {
                let _ = fs::remove_file(entry.path());
            }
        }
    }

    /// Every index that can be read, and a message for each that cannot.
    pub fn load_all(&self) -> io::Result<(Vec<Index>, Vec<String>)> {
        let mut found = Vec::new();
        let mut problems = Vec::new();
        let entries = match fs::read_dir(&self.folder) {
            Ok(entries) => entries,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok((found, problems)),
            Err(e) => return Err(e),
        };
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|e| e == "drabscan") {
                match Index::load(&path) {
                    Ok(index) => found.push(index),
                    Err(e) => problems.push(format!("{}: {e}", path.display())),
                }
            }
        }
        found.sort_by(|a, b| a.root.cmp(&b.root));
        Ok((found, problems))
    }
}
