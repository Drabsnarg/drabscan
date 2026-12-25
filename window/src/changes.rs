//! Changes to the person's own files: a new name, a copy, a move, and the
//! Recycle Bin or Trash. Each is checked first, then confirmed, then checked
//! once more just before it is done.
//!
//! Two rules hold throughout. Nothing that exists is ever replaced, and nothing
//! of the person's is ever deleted for good: the only thing deleted here is a
//! copy of our own that could not be finished.

use crate::art::online_only;
use drabscan::text::size;
use drabscan::volumes::{Kind, Volumes, exact, is_inside, path_key, resolve};
use std::ffi::{OsStr, OsString};
use std::fs::{self, Metadata};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime};

/// What this system calls the place that deleted files wait in.
pub const BIN: &str = if cfg!(windows) { "Recycle Bin" } else { "Trash" };

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Change {
    /// A new name in the same folder.
    Rename(String),
    Copy(PathBuf),
    Move(PathBuf),
    Trash,
}

/// Something in the list that was chosen.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    pub path: PathBuf,
    pub folder: bool,
    /// What the scan says it takes.
    pub bytes: Option<u64>,
}

/// What a file or folder looked like when the question was asked.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Stamp {
    folder: bool,
    length: u64,
    modified: Option<SystemTime>,
}

#[derive(Debug, Clone)]
pub struct Ready {
    pub item: Item,
    /// Whether something else has its name in the folder it is to go to.
    pub taken: bool,
    stamp: Stamp,
}

/// What a yes would do, and what it would not.
#[derive(Debug, Clone)]
pub struct Checked {
    pub change: Change,
    pub ready: Vec<Ready>,
    /// Left out, and why.
    pub refused: Vec<(PathBuf, String)>,
    /// What the person should know before saying yes.
    pub notes: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Did {
    Renamed(PathBuf),
    Copied(PathBuf),
    Moved(PathBuf),
    /// Copied to another drive. The original is in the bin, or still in its
    /// place for the reason given.
    MovedByCopy(PathBuf, Option<String>),
    Trashed,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub from: PathBuf,
    pub result: Result<Did, String>,
}

pub enum Step<'a> {
    /// Counted from 0.
    Started(usize, &'a Path),
    /// How much of the present item has been copied.
    Copied(u64),
}

/// Where deleted files go, so that tests need not use the real one.
pub trait Bin: Send + Sync + 'static {
    /// Puts it in the bin whole, or leaves it where it is and says why.
    fn take(&self, path: &Path) -> Result<(), String>;
}

/// What must stay where it is.
pub struct Care {
    pub volumes: Volumes,
    /// Neither these nor a folder around them is moved, renamed or deleted.
    keep: Vec<PathBuf>,
    /// Nor is anything in these.
    system: Vec<PathBuf>,
}

impl Care {
    pub fn with(volumes: Volumes, keep: Vec<PathBuf>) -> Care {
        Care { volumes, keep, system: Vec::new() }
    }

    /// This computer as it is now. `data` is where drabscan keeps its scans.
    pub fn current(data: &Path) -> io::Result<Care> {
        let mut care = Care::with(Volumes::current()?, vec![data.into()]);
        care.keep.extend(std::env::home_dir());
        // The same folders by their real names, as a scan gives them.
        let real: Vec<_> = care.keep.iter().filter_map(|p| resolve(p).ok()).collect();
        care.keep.extend(real);
        if cfg!(windows) {
            let named = ["SystemRoot", "ProgramFiles", "ProgramFiles(x86)", "ProgramData"];
            care.system.extend(named.iter().filter_map(std::env::var_os).map(PathBuf::from));
        } else {
            let named = [
                "/bin",
                "/boot",
                "/dev",
                "/etc",
                "/lib",
                "/lib64",
                "/proc",
                "/sbin",
                "/sys",
                "/usr",
                "/System",
                "/Library",
                "/private/etc",
            ];
            care.system.extend(named.map(PathBuf::from));
        }
        Ok(care)
    }

    fn is_network(&self, path: &Path) -> bool {
        self.volumes.leads_to_network(path)
    }

    /// Why this may not leave its place, if it may not.
    fn holds_back(&self, path: &Path) -> Option<&'static str> {
        let key = path_key(path);
        let holds = |other: &PathBuf| is_inside(&path_key(other), &key);
        if path.parent().is_none() || self.volumes.drives.iter().any(|d| path_key(&d.path) == key) {
            Some("is a whole drive")
        } else if !self.volumes.below(path).is_empty() {
            Some("has another drive connected inside it")
        } else if self.system.iter().any(|s| holds(s) || is_inside(&key, &path_key(s))) {
            Some("belongs to the system")
        } else if self.keep.iter().any(holds) {
            Some("is your own folder or holds what drabscan keeps")
        } else {
            None
        }
    }
}

fn stamp(details: &Metadata) -> Stamp {
    let folder = details.is_dir();
    // What a folder says of its own length means nothing.
    let length = if folder { 0 } else { details.len() };
    Stamp { folder, length, modified: details.modified().ok() }
}

/// Looks at one item where it is now, and never through a link.
fn look(item: &Item, change: &Change, care: &Care) -> Result<Stamp, String> {
    let leaves = !matches!(change, Change::Copy(_));
    if leaves && let Some(why) = care.holds_back(&item.path) {
        return Err(format!("{why}, so it stays where it is"));
    }
    if *change == Change::Trash && care.is_network(&item.path) {
        return Err(format!(
            "is on a network drive, where there may be no {BIN}, so drabscan does not delete it"
        ));
    }
    let details = fs::symlink_metadata(exact(&item.path)).map_err(|e| match e.kind() {
        io::ErrorKind::NotFound => "is not there any more".to_string(),
        _ => format!("cannot be looked at: {e}"),
    })?;
    if details.is_symlink() || !(details.is_dir() || details.is_file()) {
        return Err("is a link or something else that is not a file or folder".into());
    }
    if details.is_dir() != item.folder {
        return Err("is something else now than when it was scanned".into());
    }
    if *change == Change::Trash && online_only(&item.path) {
        return Err("is kept online only. Delete it in the app that keeps it".into());
    }
    if matches!(change, Change::Copy(_)) {
        // The question of a drive inside it matters for copies too.
        if item.folder && !care.volumes.below(&item.path).is_empty() {
            return Err("has another drive connected inside it".into());
        }
    }
    Ok(stamp(&details))
}

/// Why a file cannot have this name, if it cannot.
fn bad_name(name: &str) -> Option<&'static str> {
    if name.trim().is_empty() {
        return Some("Type a name.");
    }
    if name == "." || name == ".." || name.contains(['/', '\0']) {
        return Some("A name cannot hold a slash or be only dots.");
    }
    if cfg!(windows) {
        if name.contains(|c: char| r#"\:*?"<>|"#.contains(c) || c < ' ') {
            return Some(r#"Windows does not allow \ / : * ? " < > | in a name."#);
        }
        if name.ends_with(['.', ' ']) {
            return Some("Windows does not allow a dot or a space at the end of a name.");
        }
        let stem = name.split('.').next().unwrap_or_default().trim_end().to_uppercase();
        let numbered = |kind: &str| {
            let rest = stem.strip_prefix(kind).unwrap_or_default();
            rest.chars().count() == 1 && rest.contains(|c: char| "123456789¹²³".contains(c))
        };
        if ["CON", "PRN", "AUX", "NUL"].contains(&&*stem) || numbered("COM") || numbered("LPT") {
            return Some("Windows keeps this name for itself.");
        }
    }
    None
}

fn exists(path: &Path) -> bool {
    // An answer other than "not found" counts as taken.
    !matches!(fs::symlink_metadata(exact(path)), Err(e) if e.kind() == io::ErrorKind::NotFound)
}

/// Whether two paths are names of one place that differ in case alone.
fn only_case_differs(from: &Path, to: &Path) -> bool {
    let lower = |p: &Path| p.file_name().map(|n| n.to_string_lossy().to_lowercase());
    from != to && from.parent() == to.parent() && lower(from) == lower(to) && same(from, to)
}

#[cfg(unix)]
fn same(a: &Path, b: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    let id = |p: &Path| fs::symlink_metadata(p).map(|d| (d.dev(), d.ino())).ok();
    // Two hard links are two names, and only a disk that ignores case has one.
    let listed = |p: &Path| {
        let entries = p.parent().and_then(|f| fs::read_dir(f).ok());
        entries
            .is_some_and(|mut e| e.any(|e| e.is_ok_and(|e| Some(&*e.file_name()) == p.file_name())))
    };
    id(a).is_some() && id(a) == id(b) && !listed(b)
}

#[cfg(not(unix))]
fn same(_: &Path, _: &Path) -> bool {
    // Windows compares names without case, unless a folder was told otherwise,
    // and then the rename itself finds the name taken.
    true
}

/// Finds out what a change would do. This reads names and dates and changes
/// nothing.
pub fn check(change: Change, items: Vec<Item>, care: &Care) -> Checked {
    let mut checked =
        Checked { change: change.clone(), ready: Vec::new(), refused: Vec::new(), notes: vec![] };
    let into = match &change {
        Change::Copy(into) | Change::Move(into) => {
            if !fs::metadata(exact(into)).is_ok_and(|d| d.is_dir()) {
                let why = "The folder to put it in is not there.".to_string();
                checked.refused.push((into.clone(), why));
                return checked;
            }
            Some(resolve(into).unwrap_or(into.clone()))
        }
        Change::Rename(name) => {
            if let Some(why) = bad_name(name) {
                let path = items.first().map(|i| i.path.clone()).unwrap_or_default();
                checked.refused.push((path, why.into()));
                return checked;
            }
            None
        }
        Change::Trash => None,
    };
    let folders: Vec<_> = items.iter().filter(|i| i.folder).map(|i| path_key(&i.path)).collect();
    for item in items {
        let key = path_key(&item.path);
        // What lies in a folder that was chosen too goes along with it.
        if folders.iter().any(|f| *f != key && is_inside(&key, f)) {
            continue;
        }
        match look(&item, &change, care)
            .and_then(|stamp| Ok((goes(&item, &change, into.as_deref())?, stamp)))
        {
            Ok((taken, stamp)) => checked.ready.push(Ready { item, taken, stamp }),
            Err(why) => checked.refused.push((item.path, why)),
        }
    }
    checked.notes = notes(&checked, into.as_deref(), care);
    checked
}

/// Whether the name is taken where the item is to go, or why it cannot go there.
fn goes(item: &Item, change: &Change, into: Option<&Path>) -> Result<bool, String> {
    if let Change::Rename(name) = change {
        let to = item.path.with_file_name(name);
        if to == item.path {
            return Err("has that name already".into());
        }
        if exists(&to) && !only_case_differs(&item.path, &to) {
            return Err(format!("keeps its name, as there is a “{name}” already"));
        }
        return Ok(false);
    }
    let Some(into) = into else { return Ok(false) };
    let from = resolve(&item.path).unwrap_or(item.path.clone());
    if item.folder && is_inside(&path_key(into), &path_key(&from)) {
        return Err("cannot go into itself".into());
    }
    let here = from.parent().is_some_and(|p| path_key(p) == path_key(into));
    if here && matches!(change, Change::Move(_)) {
        return Err("is in that folder already".into());
    }
    Ok(exists(&into.join(item.path.file_name().unwrap_or_default())))
}

fn notes(checked: &Checked, into: Option<&Path>, care: &Care) -> Vec<String> {
    let mut notes = Vec::new();
    let paths = || checked.ready.iter().map(|r| &*r.item.path);
    if checked.ready.is_empty() {
        return notes;
    }
    if let Change::Rename(name) = &checked.change
        && let Some(item) = checked.ready.first().map(|r| &r.item)
        && !item.folder
    {
        let ending = |name: &Path| name.extension().map(|e| e.to_string_lossy().into_owned());
        let (old, new) = (ending(&item.path), ending(Path::new(name)));
        if old != new {
            let words = |e: Option<String>| e.map_or("none".into(), |e| format!(".{e}"));
            notes.push(format!(
                "Its ending changes from {} to {}, so other programs may not open it.",
                words(old),
                words(new)
            ));
        }
    }
    let from_network = paths().any(|p| care.is_network(p));
    if from_network && !matches!(checked.change, Change::Copy(_))
        || into.is_some_and(|i| care.is_network(i))
    {
        notes.push(
            "This changes a network drive. Others may be using these files, and there may be \
             no way to undo it there."
                .into(),
        );
    }
    let Some(into) = into else { return notes };
    let drive = |p: &Path| care.volumes.containing(p).map(|d| path_key(&d.path));
    let crosses = |p: &Path| drive(p) != drive(into);
    if matches!(checked.change, Change::Move(_)) && paths().any(crosses) {
        notes.push(format!(
            "That is another drive. Each item is copied, and then its original goes to the {BIN}, \
             so its room is free once you empty that."
        ));
        if from_network {
            notes.push(format!(
                "Originals on a network drive stay where they are, as there may be no {BIN} there."
            ));
        }
    }
    let copies = matches!(checked.change, Change::Copy(_));
    let coming = checked.ready.iter().filter(|r| copies || crosses(&r.item.path));
    let coming: u64 = coming.filter_map(|r| r.item.bytes).sum();
    let home = care.volumes.containing(into).filter(|d| d.kind == Kind::Local);
    if let Some(room) = home.and_then(|d| care.volumes.room(d))
        && coming > room.free
    {
        let (coming, free) = (size(coming), size(room.free));
        notes.push(format!("There may not be enough room: {coming} to copy and {free} free."));
    }
    notes
}

/// Does what was confirmed, one item after another. An item that is not as it
/// was when the question was asked is left alone.
pub fn run(
    checked: &Checked,
    keep_both: bool,
    care: &Care,
    bin: &dyn Bin,
    cancel: &AtomicBool,
    step: &mut dyn FnMut(Step),
) -> Vec<Done> {
    let mut done = Vec::new();
    for (at, ready) in checked.ready.iter().enumerate() {
        let from = ready.item.path.clone();
        if !cancel.load(Ordering::Relaxed) {
            step(Step::Started(at, &from));
        }
        let result = if cancel.load(Ordering::Relaxed) {
            Err("was not started, because you stopped".into())
        } else {
            let again = look(&ready.item, &checked.change, care);
            again.and_then(|now| {
                if now != ready.stamp {
                    return Err("changed after you were asked, so it was left alone".into());
                }
                one(ready, &checked.change, keep_both, care, bin, &Copying::new(cancel), step)
            })
        };
        done.push(Done { from, result });
    }
    done
}

fn one(
    ready: &Ready,
    change: &Change,
    keep_both: bool,
    care: &Care,
    bin: &dyn Bin,
    copying: &Copying,
    step: &mut dyn FnMut(Step),
) -> Result<Did, String> {
    let from = &ready.item.path;
    let folder = ready.item.folder;
    let name = from.file_name().ok_or("has no name")?;
    match change {
        Change::Trash => bin.take(from).map(|()| Did::Trashed),
        Change::Rename(name) => {
            let to = from.with_file_name(name);
            let renamed = if only_case_differs(from, &to) {
                fs::rename(exact(from), exact(&to))
            } else {
                rename_new(from, &to)
            };
            renamed.map_err(|e| worded(&e)).map(|()| Did::Renamed(to))
        }
        Change::Copy(into) => {
            copy_new(ready, into, name, keep_both, copying, step).map(Did::Copied)
        }
        Change::Move(into) => {
            match place(from, into, name, folder, keep_both) {
                Ok(to) => return Ok(Did::Moved(to)),
                Err(e) if e.kind() == io::ErrorKind::CrossesDevices => {}
                Err(e) => return Err(worded(&e)),
            }
            let to = copy_new(ready, into, name, keep_both, copying, step)?;
            let binned = if care.is_network(from) {
                Err(format!("it is on a network drive, where there may be no {BIN}"))
            } else {
                bin.take(from)
            };
            Ok(Did::MovedByCopy(to, binned.err()))
        }
    }
}

fn worded(error: &io::Error) -> String {
    match error.kind() {
        io::ErrorKind::AlreadyExists => "was left alone, as its name is taken there".into(),
        io::ErrorKind::PermissionDenied => "could not be changed: permission denied".into(),
        io::ErrorKind::StorageFull => "does not fit: the drive is full".into(),
        io::ErrorKind::NotFound => "is not there any more".into(),
        _ => format!("could not be changed: {error}"),
    }
}

/// `a.mov`, then `a (2).mov` and so on. A folder's name has no ending.
pub(crate) fn numbered(name: &OsStr, folder: bool, number: usize) -> OsString {
    if number == 1 {
        return name.into();
    }
    let whole = Path::new(name);
    let (stem, ending) = match (whole.file_stem(), whole.extension()) {
        (Some(stem), Some(ending)) if !folder => (stem, Some(ending)),
        _ => (name, None),
    };
    let mut out = stem.to_os_string();
    out.push(format!(" ({number})"));
    if let Some(ending) = ending {
        out.push(".");
        out.push(ending);
    }
    out
}

/// Moves `from` into a folder on the same drive, under its own name or, if both
/// are to be kept, the first free one.
fn place(
    from: &Path,
    into: &Path,
    name: &OsStr,
    folder: bool,
    keep_both: bool,
) -> io::Result<PathBuf> {
    let most = if keep_both { 1000 } else { 1 };
    for number in 1..=most {
        let to = into.join(numbered(name, folder, number));
        match rename_new(from, &to) {
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {}
            result => return result.map(|()| to),
        }
    }
    Err(io::ErrorKind::AlreadyExists.into())
}

/// Renames, and fails if the new name is taken, also when it is taken at the
/// very same moment.
#[cfg(any(target_os = "linux", target_os = "macos"))]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let name = |p: &Path| std::ffi::CString::new(p.as_os_str().as_bytes());
    let (old, new) = (name(from)?, name(to)?);
    // SAFETY: both names end in zero and live until the call is over.
    #[cfg(target_os = "linux")]
    let failed = unsafe {
        let here = libc::AT_FDCWD;
        libc::renameat2(here, old.as_ptr(), here, new.as_ptr(), libc::RENAME_NOREPLACE)
    };
    // SAFETY: as above.
    #[cfg(target_os = "macos")]
    let failed = unsafe { libc::renamex_np(old.as_ptr(), new.as_ptr(), libc::RENAME_EXCL) };
    if failed == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    match error.raw_os_error() {
        // Some network drives do not know the question.
        Some(libc::EINVAL | libc::ENOSYS | libc::ENOTSUP) => rename_reserved(from, to),
        _ => Err(error),
    }
}

#[cfg(windows)]
pub(crate) fn rename_new(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::MoveFileExW;
    let wide = |p: &Path| exact(p).as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (old, new) = (wide(from), wide(to));
    // Without flags it neither replaces a file nor copies to another drive.
    // SAFETY: both names end in zero and live until the call is over.
    let moved = unsafe { MoveFileExW(old.as_ptr(), new.as_ptr(), 0) };
    if moved != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    // For a folder, Windows may call a taken name a lack of permission.
    if error.kind() == io::ErrorKind::PermissionDenied && exists(to) {
        return Err(io::ErrorKind::AlreadyExists.into());
    }
    Err(error)
}

/// The same where the system has no such rename: takes the name with something
/// empty of our own first, and then replaces only that.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn rename_reserved(from: &Path, to: &Path) -> io::Result<()> {
    if fs::symlink_metadata(from)?.is_dir() {
        fs::create_dir(to)?;
        // A folder replaces only an empty one.
        fs::rename(from, to).inspect_err(|_| drop(fs::remove_dir(to)))
    } else {
        fs::OpenOptions::new().write(true).create_new(true).open(to)?;
        fs::rename(from, to).inspect_err(|_| {
            if fs::symlink_metadata(to).is_ok_and(|d| d.is_file() && d.len() == 0) {
                drop(fs::remove_file(to));
            }
        })
    }
}

/// How often a long copy says how far it is.
const TICK: Duration = Duration::from_millis(200);

struct Copying<'a> {
    cancel: &'a AtomicBool,
    copied: AtomicU64,
}

impl<'a> Copying<'a> {
    fn new(cancel: &'a AtomicBool) -> Copying<'a> {
        Copying { cancel, copied: AtomicU64::new(0) }
    }

    fn stopped(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("you stopped it"));
        }
        Ok(())
    }
}

/// Copies under a name of our own, and gives the copy its real name only when it
/// is whole. A copy that fails is removed, and nothing else ever is.
fn copy_new(
    ready: &Ready,
    into: &Path,
    name: &OsStr,
    keep_both: bool,
    copying: &Copying,
    step: &mut dyn FnMut(Step),
) -> Result<PathBuf, String> {
    let (from, folder) = (&ready.item.path, ready.item.folder);
    if !keep_both && exists(&into.join(name)) {
        return Err(worded(&io::ErrorKind::AlreadyExists.into()));
    }
    let moment = SystemTime::now().duration_since(SystemTime::UNIX_EPOCH).unwrap_or_default();
    let own = into.join(format!(".drabscan-copy-{}-{}", std::process::id(), moment.as_nanos()));
    if exists(&own) {
        return Err("could not be copied. Try again".into());
    }
    // A thread of its own, so that this one can say how far it is.
    let copied = std::thread::scope(|scope| {
        let copy = scope.spawn(|| copy_tree(from, &own, copying));
        let mut last = Instant::now();
        while !copy.is_finished() {
            std::thread::sleep(Duration::from_millis(2));
            if last.elapsed() >= TICK {
                last = Instant::now();
                step(Step::Copied(copying.copied.load(Ordering::Relaxed)));
            }
        }
        copy.join().unwrap_or_else(|_| Err(io::Error::other("the copy broke off")))
    });
    let placed = copied.and_then(|()| {
        // One that is still being written to would make a copy of two halves.
        let now = fs::symlink_metadata(exact(from)).map(|d| stamp(&d))?;
        if now != ready.stamp {
            return Err(io::Error::other("it changed while it was copied"));
        }
        place(&own, into, name, folder, keep_both)
    });
    placed.map_err(|e| {
        let own = exact(&own);
        let removed = match fs::symlink_metadata(&own) {
            Ok(d) if d.is_dir() => fs::remove_dir_all(&own),
            Ok(_) => fs::remove_file(&own),
            Err(_) => Ok(()),
        };
        let left = match removed {
            Ok(()) => String::new(),
            Err(_) => format!(". An unfinished copy is left in {}", own.display()),
        };
        format!("{}{left}", worded(&e))
    })
}

fn copy_tree(from: &Path, to: &Path, copying: &Copying) -> io::Result<()> {
    copying.stopped()?;
    let from = &exact(from);
    let details = fs::symlink_metadata(from)?;
    let named = |e: io::Error| {
        let name = from.file_name().unwrap_or_default().to_string_lossy();
        io::Error::new(e.kind(), format!("{name}: {e}"))
    };
    if details.is_symlink() {
        return copy_link(from, to).map_err(named);
    }
    if details.is_dir() {
        fs::create_dir(exact(to))?;
        for entry in fs::read_dir(from).map_err(named)? {
            let entry = entry?;
            copy_tree(&entry.path(), &to.join(entry.file_name()), copying)?;
        }
        #[cfg(unix)]
        fs::set_permissions(to, details.permissions())?;
        return Ok(());
    }
    if !details.is_file() {
        return Err(named(io::Error::other("it is not a file, a folder or a link")));
    }
    if online_only(from) {
        return Err(named(io::Error::other("it is kept online only, and is not downloaded")));
    }
    copy_file(from, &exact(to), &details, copying).map_err(named)?;
    if fs::symlink_metadata(exact(to))?.len() != details.len() {
        return Err(named(io::Error::other("the copy is not as long as the original")));
    }
    Ok(())
}

#[cfg(unix)]
fn copy_link(from: &Path, to: &Path) -> io::Result<()> {
    std::os::unix::fs::symlink(fs::read_link(from)?, to)
}

#[cfg(not(unix))]
fn copy_link(_: &Path, _: &Path) -> io::Result<()> {
    Err(io::Error::other("it is a link, which drabscan does not copy on Windows"))
}

/// Contents, permissions and date.
#[cfg(target_os = "linux")]
fn copy_file(from: &Path, to: &Path, details: &Metadata, copying: &Copying) -> io::Result<()> {
    use std::io::{Read, Write};
    let mut source = fs::File::open(from)?;
    let mut copy = fs::OpenOptions::new().write(true).create_new(true).open(to)?;
    let mut block = vec![0; 1 << 20];
    loop {
        copying.stopped()?;
        let read = source.read(&mut block)?;
        if read == 0 {
            break;
        }
        copy.write_all(&block[..read])?;
        copying.copied.fetch_add(read as u64, Ordering::Relaxed);
    }
    // Some network drives refuse one or both, and the contents are what counts.
    drop(copy.set_permissions(details.permissions()));
    if let Ok(modified) = details.modified() {
        drop(copy.set_modified(modified));
    }
    Ok(())
}

/// The system's own copy, which also keeps tags and other extras. It cannot be
/// stopped inside a file, only between two.
#[cfg(target_os = "macos")]
fn copy_file(from: &Path, to: &Path, details: &Metadata, copying: &Copying) -> io::Result<()> {
    fs::copy(from, to)?;
    if let (Ok(modified), Ok(copy)) = (details.modified(), fs::File::open(to)) {
        drop(copy.set_modified(modified));
    }
    copying.copied.fetch_add(details.len(), Ordering::Relaxed);
    Ok(())
}

/// The system's own copy, which also keeps the date, the attributes and any
/// further streams.
#[cfg(windows)]
fn copy_file(from: &Path, to: &Path, _: &Metadata, copying: &Copying) -> io::Result<()> {
    use std::ffi::c_void;
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Foundation::HANDLE;
    use windows_sys::Win32::Storage::FileSystem::{COPY_FILE_FAIL_IF_EXISTS, CopyFileExW};

    struct Told<'a> {
        copying: &'a Copying<'a>,
        before: u64,
    }
    unsafe extern "system" fn told(
        _: i64,
        copied: i64,
        _: i64,
        _: i64,
        _: u32,
        _: u32,
        _: HANDLE,
        _: HANDLE,
        data: *const c_void,
    ) -> u32 {
        const GO_ON: u32 = 0;
        const CANCEL: u32 = 1;
        // SAFETY: this is the `Told` below, which outlives the copy.
        let told = unsafe { &*data.cast::<Told>() };
        told.copying.copied.store(told.before + copied as u64, Ordering::Relaxed);
        if told.copying.stopped().is_err() { CANCEL } else { GO_ON }
    }

    let wide = |p: &Path| p.as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (old, new) = (wide(from), wide(to));
    let data = Told { copying, before: copying.copied.load(Ordering::Relaxed) };
    // SAFETY: the names end in zero, and they and `data` outlive the call.
    let copied = unsafe {
        CopyFileExW(
            old.as_ptr(),
            new.as_ptr(),
            Some(told),
            (&raw const data).cast(),
            std::ptr::null_mut(),
            COPY_FILE_FAIL_IF_EXISTS,
        )
    };
    if copied != 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    copying.stopped()?;
    Err(error)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_second_copy_is_numbered_before_its_ending() {
        let name = |name: &str, folder| numbered(name.as_ref(), folder, 2);
        assert_eq!(name("a.mov", false), "a (2).mov");
        assert_eq!(name("Take 1.5", true), "Take 1.5 (2)");
        assert_eq!(name(".hidden", false), ".hidden (2)");
        assert_eq!(numbered("a.mov".as_ref(), false, 1), "a.mov");
    }

    /// The way round for drives that cannot rename without replacing.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_name_that_was_reserved_first_is_never_someone_elses() {
        let keep = tempfile::tempdir().unwrap();
        let at = |name: &str| keep.path().join(name);
        for name in ["a", "b"] {
            fs::write(at(name), name).unwrap();
            fs::create_dir(at(&format!("{name} folder"))).unwrap();
        }
        assert!(rename_reserved(&at("a"), &at("b")).is_err());
        assert!(rename_reserved(&at("a folder"), &at("b folder")).is_err());
        assert_eq!(fs::read_to_string(at("b")).unwrap(), "b");
        rename_reserved(&at("a"), &at("c")).unwrap();
        rename_reserved(&at("a folder"), &at("c folder")).unwrap();
        assert_eq!(fs::read_to_string(at("c")).unwrap(), "a");
        assert!(at("c folder").is_dir() && !at("a").exists() && !at("a folder").exists());
        // One that fails gives the name back.
        assert!(rename_reserved(&at("c folder"), &at("c folder/inside")).is_err());
        assert!(!at("c folder/inside").exists());
    }
}
