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
use std::collections::BTreeMap;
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
    /// Copied to another drive.
    MovedByCopy(PathBuf, Original),
    Trashed,
    /// Windows asked whether to, as it was too big for the bin, and was told yes.
    DeletedForGood,
}

/// Where the original of a copy is now.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Original {
    InBin,
    DeletedForGood,
    /// In its place, and why.
    Stays(String),
}

/// What became of something handed to the bin.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Binned {
    InBin,
    /// The person told the system itself to delete it instead.
    ForGood,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Done {
    pub from: PathBuf,
    pub result: Result<Did, String>,
}

pub enum Step<'a> {
    /// Counted from 0.
    Started(usize, &'a Path),
    /// How much of the present item has been copied. The last of these comes
    /// when all of it has been.
    Copied(u64),
    /// The result, before the next one starts.
    Ended(&'a Done),
}

/// Where deleted files go, so that tests need not use the real one.
pub trait Bin: Send + Sync + 'static {
    /// Puts it in the bin whole, or leaves it where it is and says why.
    fn take(&self, path: &Path) -> Result<Binned, String>;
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

/// Whether a name that answers is only another way to write the first one. On a
/// disk that tells case apart, or for two hard links, both are listed.
fn same(from: &Path, to: &Path) -> bool {
    #[cfg(unix)]
    if identity(from).is_none() || identity(from) != identity(to) {
        return false;
    }
    let Some(entries) = from.parent().and_then(|f| fs::read_dir(exact(f)).ok()) else {
        return false;
    };
    let mut names = entries.map(|e| e.map(|e| e.file_name()));
    // An entry that cannot be read might be the one.
    exists(from) && !names.any(|n| n.map_or(true, |n| Some(&*n) == to.file_name()))
}

#[cfg(unix)]
fn identity(path: &Path) -> Option<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    fs::symlink_metadata(path).map(|d| (d.dev(), d.ino())).ok()
}

/// Whether `into` is `folder` or lies in it, also when it is reached another way.
fn lies_in(into: &Path, folder: &Path) -> bool {
    #[cfg(unix)]
    if let Some(folder) = identity(folder)
        && into.ancestors().any(|p| identity(p) == Some(folder))
    {
        return true;
    }
    is_inside(&path_key(into), &path_key(folder))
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
    if item.folder && lies_in(into, &from) {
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
        step(Step::Ended(&done[at]));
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
        Change::Trash => bin.take(from).map(|binned| match binned {
            Binned::InBin => Did::Trashed,
            Binned::ForGood => Did::DeletedForGood,
        }),
        Change::Rename(name) => {
            let to = from.with_file_name(name);
            // Windows changes the case of a name without being told to replace.
            let renamed = if cfg!(unix) && only_case_differs(from, &to) {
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
            Ok(Did::MovedByCopy(
                to,
                match binned {
                    Ok(Binned::InBin) => Original::InBin,
                    Ok(Binned::ForGood) => Original::DeletedForGood,
                    Err(why) => Original::Stays(why),
                },
            ))
        }
    }
}

fn worded(error: &io::Error) -> String {
    match error.kind() {
        // It names the file in a folder that it is about.
        _ if error.get_ref().is_some() => format!("could not be changed: {error}"),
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
        replace_reserved(from, to, |from, to| fs::rename(from, to))
    } else if fs::hard_link(from, to).is_ok() {
        // A second name never replaces anything. Then the first one goes.
        drop_first_name(from, to, |path| fs::remove_file(path))
    } else {
        fs::OpenOptions::new().write(true).create_new(true).open(to)?;
        replace_reserved(from, to, |from, to| fs::rename(from, to))
    }
}

/// Renames over the empty thing that holds the name. After an error that is
/// taken away again, but only while the old name shows that it is still ours.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn replace_reserved(
    from: &Path,
    to: &Path,
    rename: impl Fn(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    let Err(error) = rename(from, to) else { return Ok(()) };
    if !exists(from) {
        // It was renamed, and only the answer went wrong.
        return Ok(());
    }
    match fs::symlink_metadata(to) {
        // Only an empty folder can be removed like this.
        Ok(details) if details.is_dir() => drop(fs::remove_dir(to)),
        Ok(details) if details.is_file() && details.len() == 0 => drop(fs::remove_file(to)),
        _ => {}
    }
    Err(error)
}

/// Ends a rename of a file that has both names by now. The new one is never
/// taken away again: after an error nobody can be sure that the old one is left.
#[cfg(any(target_os = "linux", target_os = "macos"))]
fn drop_first_name(
    from: &Path,
    to: &Path,
    remove: impl Fn(&Path) -> io::Result<()>,
) -> io::Result<()> {
    let Err(error) = remove(from) else { return Ok(()) };
    if !exists(from) {
        // It was removed, and only the answer went wrong.
        return Ok(());
    }
    let to = to.display();
    Err(io::Error::new(error.kind(), format!("it has both names now, also {to}: {error}")))
}

/// How often a long copy says how far it is.
const TICK: Duration = Duration::from_millis(200);

struct Copying<'a> {
    cancel: &'a AtomicBool,
    copied: AtomicU64,
    /// Waits until a copied file is on the drive, and says if it is not.
    settle: fn(fs::File) -> io::Result<()>,
}

impl<'a> Copying<'a> {
    fn new(cancel: &'a AtomicBool) -> Copying<'a> {
        Copying { cancel, copied: AtomicU64::new(0), settle: on_the_drive }
    }

    fn stopped(&self) -> io::Result<()> {
        if self.cancel.load(Ordering::Relaxed) {
            return Err(io::Error::other("you stopped it"));
        }
        Ok(())
    }
}

/// Something in a folder that is copied, as it was at one moment.
#[derive(Debug, PartialEq, Eq)]
struct Seen {
    stamp: Stamp,
    /// When anything about it last changed, which nobody can set back.
    touched: Option<(i64, i64)>,
    /// Where a link leads.
    leads: Option<PathBuf>,
}

/// Everything in it by its path below `top`, with `top` itself first.
type Census = BTreeMap<PathBuf, Seen>;

fn census(top: &Path, copying: &Copying) -> io::Result<Census> {
    let mut seen = Census::new();
    let mut left = vec![PathBuf::new()];
    while let Some(below) = left.pop() {
        copying.stopped()?;
        let path = exact(&inside(top, &below));
        let details = fs::symlink_metadata(&path).map_err(|e| named(&path, e))?;
        if details.is_dir() {
            for entry in fs::read_dir(&path).map_err(|e| named(&path, e))? {
                left.push(below.join(entry.map_err(|e| named(&path, e))?.file_name()));
            }
        }
        let leads = details.is_symlink().then(|| fs::read_link(&path)).transpose()?;
        #[cfg(unix)]
        let touched = {
            use std::os::unix::fs::MetadataExt;
            Some((details.ctime(), details.ctime_nsec()))
        };
        #[cfg(not(unix))]
        let touched = None;
        seen.insert(below, Seen { stamp: stamp(&details), touched, leads });
    }
    Ok(seen)
}

/// Joining nothing would add a separator.
fn inside(top: &Path, below: &Path) -> PathBuf {
    if below.as_os_str().is_empty() { top.into() } else { top.join(below) }
}

/// Says which one of many files an error is about.
fn named(path: &Path, error: io::Error) -> io::Error {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    io::Error::new(error.kind(), format!("{name}: {error}"))
}

/// Copies under a name of our own, and gives the copy its real name only when it
/// is whole, on the drive, and still the same as the original. A copy that fails
/// is removed, and nothing else ever is.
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
        let copy = scope.spawn(|| {
            let before = census(from, copying)?;
            copy_all(from, &own, &before, copying)?;
            Ok(before)
        });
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
    step(Step::Copied(copying.copied.load(Ordering::Relaxed)));
    let placed = copied.and_then(|before| {
        // Work saved meanwhile would be missing from the copy, however deep it is.
        if census(from, copying)? != before {
            return Err(io::Error::other("something in it changed while it was copied"));
        }
        finish_folders(from, &own, &before)?;
        let to = place(&own, into, name, folder, keep_both)?;
        sync_folder(into);
        Ok(to)
    });
    placed.map_err(|e| match remove_own(&own) {
        Ok(()) => worded(&e),
        Err(_) => format!("{}. An unfinished copy is left in {}", worded(&e), own.display()),
    })
}

fn remove_own(own: &Path) -> io::Result<()> {
    let own = &exact(own);
    match fs::symlink_metadata(own) {
        Ok(details) if details.is_dir() => {
            // A copy of a read-only folder would not let go of what is in it.
            #[cfg(unix)]
            open_up(own)?;
            fs::remove_dir_all(own)
        }
        Ok(_) => fs::remove_file(own),
        Err(_) => Ok(()),
    }
}

#[cfg(unix)]
fn open_up(folder: &Path) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    fs::set_permissions(folder, fs::Permissions::from_mode(0o700))?;
    for entry in fs::read_dir(folder)? {
        let entry = entry?;
        if entry.file_type()?.is_dir() {
            open_up(&entry.path())?;
        }
    }
    Ok(())
}

/// Copies what the census lists and nothing else, so that a copy can never run
/// into itself. Folders come before what is in them.
fn copy_all(from: &Path, own: &Path, seen: &Census, copying: &Copying) -> io::Result<()> {
    for below in seen.keys() {
        copying.stopped()?;
        let path = exact(&inside(from, below));
        copy_one(&path, &exact(&inside(own, below)), copying).map_err(|e| named(&path, e))?;
    }
    Ok(())
}

fn copy_one(from: &Path, to: &Path, copying: &Copying) -> io::Result<()> {
    let details = fs::symlink_metadata(from)?;
    if details.is_symlink() {
        return copy_link(from, to);
    }
    if details.is_dir() {
        return private_folder(to);
    }
    if !details.is_file() {
        return Err(io::Error::other("it is not a file, a folder or a link"));
    }
    if online_only(from) {
        return Err(io::Error::other("it is kept online only, and is not downloaded"));
    }
    copy_file(from, to, &details, copying)?;
    if fs::symlink_metadata(to)?.len() != details.len() {
        return Err(io::Error::other("the copy is not as long as the original"));
    }
    Ok(())
}

/// Nobody else looks in before it has the permissions of the original.
#[cfg(unix)]
fn private_folder(path: &Path) -> io::Result<()> {
    use std::os::unix::fs::DirBuilderExt;
    fs::DirBuilder::new().mode(0o700).create(path)
}

#[cfg(not(unix))]
fn private_folder(path: &Path) -> io::Result<()> {
    fs::create_dir(path)
}

/// Gives copied folders the permissions and dates of the originals, from the
/// inside out, as a read-only one takes nothing more.
#[cfg(unix)]
fn finish_folders(from: &Path, own: &Path, seen: &Census) -> io::Result<()> {
    for (below, _) in seen.iter().rev().filter(|(_, seen)| seen.stamp.folder) {
        let details = fs::symlink_metadata(inside(from, below))?;
        let copy = inside(own, below);
        sync_folder(&copy);
        if let (Ok(folder), Ok(modified)) = (fs::File::open(&copy), details.modified()) {
            drop(folder.set_modified(modified));
        }
        // Some network drives refuse, and the contents are what counts.
        drop(fs::set_permissions(&copy, details.permissions()));
    }
    Ok(())
}

#[cfg(not(unix))]
fn finish_folders(_: &Path, _: &Path, _: &Census) -> io::Result<()> {
    Ok(())
}

/// Asks for the names in a folder to be written too, where that is possible.
fn sync_folder(folder: &Path) {
    if cfg!(unix)
        && let Ok(folder) = fs::File::open(folder)
    {
        drop(folder.sync_all());
    }
}

/// Waits for the drive. A full share or a drive that was pulled out shows here
/// or when the file is closed, and nowhere else.
fn on_the_drive(copy: fs::File) -> io::Result<()> {
    #[cfg(target_os = "macos")]
    if let Err(error) = copy.sync_all() {
        use std::os::fd::AsRawFd;
        // Not every network drive knows the thorough way. Any other error counts.
        let unknown = [libc::ENOTSUP, libc::ENOTTY, libc::EINVAL];
        if !error.raw_os_error().is_some_and(|e| unknown.contains(&e)) {
            return Err(error);
        }
        // SAFETY: the file is open until the call is over.
        if unsafe { libc::fsync(copy.as_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
    }
    #[cfg(not(target_os = "macos"))]
    copy.sync_all()?;
    #[cfg(unix)]
    {
        use std::os::fd::IntoRawFd;
        // Dropping it would drop the error too.
        // SAFETY: it was ours, and nothing uses it after this.
        if unsafe { libc::close(copy.into_raw_fd()) } != 0 {
            return Err(io::Error::last_os_error());
        }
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
    use std::io::{Read, Seek, SeekFrom, Write};
    use std::os::unix::fs::{MetadataExt, OpenOptionsExt};
    let mut source = fs::File::open(from)?;
    // Nobody else reads it before it has the permissions of the original.
    let mut copy = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(to)?;
    let holes = details.blocks() * 512 < details.len();
    let mut length = 0;
    let mut block = vec![0; 1 << 20];
    loop {
        copying.stopped()?;
        let read = source.read(&mut block)?;
        if read == 0 {
            break;
        }
        length += read as u64;
        if holes && block[..read].iter().all(|&b| b == 0) {
            copy.seek(SeekFrom::Current(read as i64))?;
        } else {
            copy.write_all(&block[..read])?;
        }
        copying.copied.fetch_add(read as u64, Ordering::Relaxed);
    }
    if holes {
        copy.set_len(length)?;
    }
    // Some network drives refuse one or both, and the contents are what counts.
    drop(copy.set_permissions(details.permissions()));
    if let Ok(modified) = details.modified() {
        drop(copy.set_modified(modified));
    }
    // The one that was written to, as only that hears of every error.
    (copying.settle)(copy)
}

/// The system's own copy, which also keeps tags and other extras. It cannot be
/// stopped inside a file, only between two.
#[cfg(target_os = "macos")]
fn copy_file(from: &Path, to: &Path, details: &Metadata, copying: &Copying) -> io::Result<()> {
    fs::copy(from, to)?;
    let copy = fs::File::open(to)?;
    if let Ok(modified) = details.modified() {
        drop(copy.set_modified(modified));
    }
    copying.copied.fetch_add(details.len(), Ordering::Relaxed);
    (copying.settle)(copy)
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
        return settle_copy(to, copying);
    }
    let error = io::Error::last_os_error();
    copying.stopped()?;
    Err(error)
}

/// Windows flushes only what may be written to.
#[cfg(windows)]
#[allow(clippy::permissions_set_readonly_false)]
fn settle_copy(copy: &Path, copying: &Copying) -> io::Result<()> {
    let given = fs::symlink_metadata(copy)?.permissions();
    if given.readonly() {
        let mut open = given.clone();
        open.set_readonly(false);
        fs::set_permissions(copy, open)?;
    }
    let settled = fs::OpenOptions::new().write(true).open(copy).and_then(copying.settle);
    if given.readonly() {
        fs::set_permissions(copy, given)?;
    }
    settled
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

    /// As when a network share is full, which shows only once the drive is asked.
    #[test]
    fn a_copy_that_did_not_reach_the_drive_is_no_copy() {
        struct NoBin;
        impl Bin for NoBin {
            fn take(&self, path: &Path) -> Result<Binned, String> {
                panic!("{} was to be binned", path.display());
            }
        }
        let keep = tempfile::tempdir().unwrap();
        let (from, into) = (keep.path().join("a.mov"), keep.path().join("into"));
        fs::write(&from, "made up").unwrap();
        fs::create_dir(&into).unwrap();
        let item = Item { path: from.clone(), folder: false, bytes: None };
        let care = Care::with(Volumes::current().unwrap(), Vec::new());
        let checked = check(Change::Copy(into.clone()), vec![item], &care);
        let cancel = AtomicBool::new(false);
        let full = |_: fs::File| Err(io::ErrorKind::StorageFull.into());
        let copying = Copying { settle: full, ..Copying::new(&cancel) };
        let (ready, change) = (&checked.ready[0], &checked.change);
        let done = one(ready, change, false, &care, &NoBin, &copying, &mut |_| {});
        assert!(done.is_err(), "{done:?}");
        assert!(from.exists() && fs::read_dir(&into).unwrap().next().is_none());
    }

    /// A share can do what it was asked and lose the answer on the way.
    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn an_error_while_renaming_never_takes_both_names() {
        let keep = tempfile::tempdir().unwrap();
        let (from, to) = (keep.path().join("a.mov"), keep.path().join("b.mov"));
        let named_twice = || {
            fs::write(&from, "made up").unwrap();
            fs::hard_link(&from, &to).unwrap();
        };
        named_twice();
        let lost_answer = |path: &Path| {
            fs::remove_file(path)?;
            Err(io::Error::from_raw_os_error(libc::EIO))
        };
        let result = drop_first_name(&from, &to, lost_answer);
        assert_eq!(fs::read_to_string(&to).unwrap(), "made up");
        assert!(result.is_ok(), "it has its new name: {result:?}");
        fs::remove_file(&to).unwrap();
        // Nothing was removed, so it has two names and that is said.
        named_twice();
        let refused = |_: &Path| Err(io::ErrorKind::PermissionDenied.into());
        let error = drop_first_name(&from, &to, refused).unwrap_err();
        assert!(error.to_string().contains("both names"), "{error}");
        assert!(from.exists() && to.exists());
    }

    #[cfg(any(target_os = "linux", target_os = "macos"))]
    #[test]
    fn a_rename_whose_answer_is_lost_is_not_undone() {
        let keep = tempfile::tempdir().unwrap();
        let at = |name: &str| keep.path().join(name);
        // Empty ones look just like what holds the name.
        fs::write(at("a"), "").unwrap();
        fs::write(at("b"), "").unwrap();
        fs::create_dir(at("a folder")).unwrap();
        fs::create_dir(at("b folder")).unwrap();
        let lost_answer = |from: &Path, to: &Path| {
            fs::rename(from, to)?;
            Err(io::Error::from_raw_os_error(libc::EIO))
        };
        let file = replace_reserved(&at("a"), &at("b"), lost_answer);
        let folder = replace_reserved(&at("a folder"), &at("b folder"), lost_answer);
        assert!(at("b").exists(), "the file is gone");
        assert!(at("b folder").exists(), "the folder is gone");
        assert!(file.is_ok() && folder.is_ok(), "{file:?} {folder:?}");
        // Nothing was renamed, so the name is given back.
        fs::write(at("a"), "made up").unwrap();
        let refused = |_: &Path, _: &Path| Err(io::ErrorKind::PermissionDenied.into());
        assert!(replace_reserved(&at("a"), &at("b"), refused).is_err());
        assert!(at("a").exists() && !at("b").exists());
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
