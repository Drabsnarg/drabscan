//! The drives on this computer, and which of them are network drives.
//!
//! Nothing here reads a network drive. The list comes from the system's own
//! mount table, so a NAS that is offline cannot slow it down.

#[cfg(target_os = "linux")]
#[path = "linux.rs"]
mod system;
#[cfg(target_os = "macos")]
#[path = "macos.rs"]
mod system;
#[cfg(windows)]
#[path = "windows.rs"]
mod system;

pub use system::Watcher;

use std::io;
use std::path::{Component, Path, PathBuf, Prefix};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Local,
    /// On another computer, or not provably on this one. Scanned only when picked.
    Network,
    /// Not disk space at all, such as /proc, or a second view of a local disk.
    System,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Drive {
    pub path: PathBuf,
    pub kind: Kind,
    /// Where it comes from: a share such as `//nas/media`, or a device.
    pub source: String,
}

/// How full a drive is, in bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Room {
    /// What this account can still use.
    pub free: u64,
    pub total: u64,
}

#[derive(Debug, Clone, Default)]
pub struct Volumes {
    pub drives: Vec<Drive>,
}

impl Volumes {
    pub fn current() -> io::Result<Volumes> {
        Ok(Volumes { drives: system::drives()? })
    }

    /// The drive that holds `path`, judged by its name alone.
    pub fn containing(&self, path: &Path) -> Option<&Drive> {
        let key = path_key(path);
        // A later mount on the same folder hides the earlier one, so ties go to the last.
        self.drives
            .iter()
            .filter(|d| is_inside(&key, &path_key(&d.path)))
            .max_by_key(|d| path_key(&d.path).len())
    }

    /// How full a drive of this computer is. A network drive is not asked, nor
    /// is a disk that lies under one, as the question would reach the server.
    pub fn room(&self, drive: &Drive) -> Option<Room> {
        let key = path_key(&drive.path);
        let shares = self.drives.iter().filter(|d| d.kind == Kind::Network);
        let under_a_share = shares.into_iter().any(|d| is_inside(&key, &path_key(&d.path)));
        if drive.kind != Kind::Local || under_a_share {
            return None;
        }
        system::room(&drive.path).ok().filter(|room| room.total > 0)
    }

    pub fn is_network(&self, path: &Path) -> bool {
        is_share_name(path) || self.containing(path).is_some_and(|d| d.kind == Kind::Network)
    }

    /// The drives mounted somewhere below `root`, not counting the one holding it.
    pub fn below(&self, root: &Path) -> Vec<&Drive> {
        let root = path_key(root);
        self.drives
            .iter()
            .enumerate()
            .filter(|(at, d)| {
                let key = path_key(&d.path);
                key != root
                    && is_inside(&key, &root)
                    && !self.drives[at + 1..].iter().any(|later| path_key(&later.path) == key)
            })
            .map(|(_, d)| d)
            .collect()
    }
}

/// `\\server\share\...` on Windows.
fn is_share_name(path: &Path) -> bool {
    matches!(
        path.components().next(),
        Some(Component::Prefix(p)) if matches!(p.kind(), Prefix::UNC(..) | Prefix::VerbatimUNC(..))
    )
}

/// A path in the form drabscan compares and stores: no trailing separator, and
/// on Windows in lower case, because `D:\Media` and `d:\media` are one folder.
pub fn path_key(path: &Path) -> Vec<u8> {
    let mut key = plain_bytes(path);
    if cfg!(windows)
        && let Ok(text) = std::str::from_utf8(&key)
    {
        key = text.replace('/', "\\").to_lowercase().into_bytes();
    }
    while key.len() > 1 && is_separator(key[key.len() - 1]) {
        key.pop();
    }
    key
}

/// Whether one path key is the same folder as another, or below it.
pub fn is_inside(child: &[u8], parent: &[u8]) -> bool {
    child.strip_prefix(parent).is_some_and(|rest| {
        rest.is_empty() || is_separator(rest[0]) || parent.last().is_some_and(|&b| is_separator(b))
    })
}

fn is_separator(byte: u8) -> bool {
    byte == b'/' || (cfg!(windows) && byte == b'\\')
}

/// The real, absolute location of a folder, in the form people type.
pub fn resolve(path: &Path) -> io::Result<PathBuf> {
    // Some network drivers cannot resolve a path that they can read fine.
    let full = std::fs::canonicalize(path).or_else(|_| std::path::absolute(path))?;
    Ok(without_verbatim_prefix(full))
}

/// A stored path as the system takes it, if it can be written that way.
pub fn stored_path(path: &[u8]) -> Option<PathBuf> {
    #[cfg(unix)]
    {
        use std::os::unix::ffi::OsStrExt;
        Some(std::ffi::OsStr::from_bytes(path).into())
    }
    #[cfg(not(unix))]
    {
        std::str::from_utf8(path).ok().map(PathBuf::from)
    }
}

/// A path as drabscan stores and shows it.
pub fn plain_bytes(path: &Path) -> Vec<u8> {
    let bytes = path.as_os_str().as_encoded_bytes();
    if cfg!(windows) {
        if let Some(share) = bytes.strip_prefix(br"\\?\UNC\") {
            return [br"\\", share].concat();
        }
        if let Some(plain) = bytes.strip_prefix(br"\\?\") {
            return plain.to_vec();
        }
    }
    bytes.to_vec()
}

/// The form of a path that Windows takes literally. Without it, Windows drops a
/// dot or space at the end of a name and then cannot find the folder it listed.
#[cfg(windows)]
pub fn exact(path: &Path) -> PathBuf {
    match path.to_str() {
        Some(text) if text.starts_with(r"\\?\") => path.into(),
        Some(text) => match text.strip_prefix(r"\\") {
            Some(share) => format!(r"\\?\UNC\{share}").into(),
            None => format!(r"\\?\{text}").into(),
        },
        None => path.into(),
    }
}

#[cfg(not(windows))]
pub fn exact(path: &Path) -> PathBuf {
    path.into()
}

#[cfg(windows)]
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    let Some(text) = path.to_str() else { return path };
    if let Some(share) = text.strip_prefix(r"\\?\UNC\") {
        return PathBuf::from(format!(r"\\{share}"));
    }
    match text.strip_prefix(r"\\?\") {
        Some(plain) if plain.as_bytes().get(1) == Some(&b':') => PathBuf::from(plain),
        _ => path,
    }
}

#[cfg(not(windows))]
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    path
}

#[cfg(test)]
mod tests {
    use super::*;

    fn drive(path: &str, kind: Kind) -> Drive {
        Drive { path: path.into(), kind, source: String::new() }
    }

    #[test]
    fn a_path_belongs_to_the_closest_drive() {
        let v = Volumes { drives: vec![drive("/", Kind::Local), drive("/mnt/nas", Kind::Network)] };
        assert!(v.is_network(Path::new("/mnt/nas/show/a.mov")));
        assert!(v.is_network(Path::new("/mnt/nas")));
        assert!(!v.is_network(Path::new("/mnt/nas2")));
        assert!(!v.is_network(Path::new("/home")));
    }

    #[test]
    fn a_share_mounted_over_a_local_drive_counts_as_the_share() {
        let v =
            Volumes { drives: vec![drive("/media", Kind::Local), drive("/media", Kind::Network)] };
        assert!(v.is_network(Path::new("/media/x")));
    }

    #[test]
    fn drives_below_a_folder_leave_out_the_folder_itself() {
        let v = Volumes {
            drives: vec![
                drive("/", Kind::Local),
                drive("/mnt/a", Kind::Network),
                drive("/mnt/a/b", Kind::Network),
                drive("/mnt/ab", Kind::Network),
            ],
        };
        let below: Vec<_> = v.below(Path::new("/mnt/a")).iter().map(|d| &d.path).collect();
        assert_eq!(below, [Path::new("/mnt/a/b")]);
        assert_eq!(v.below(Path::new("/")).len(), 3);
    }

    #[test]
    fn this_computer_has_a_local_or_known_drive_for_the_current_folder() {
        let here = std::env::current_dir().unwrap();
        let v = Volumes::current().unwrap();
        assert!(v.containing(&here).is_some(), "{v:?}");
    }

    #[cfg(windows)]
    #[test]
    fn share_names_are_network_even_without_a_drive_letter() {
        let v = Volumes::default();
        assert!(v.is_network(Path::new(r"\\nas\media\show")));
        assert!(v.is_network(Path::new(r"\\?\UNC\nas\media")));
        assert!(!v.is_network(Path::new(r"C:\media")));
        assert!(!v.is_network(Path::new(r"\\?\C:\media")));
    }

    #[cfg(windows)]
    #[test]
    fn windows_paths_compare_without_case_and_lose_the_long_path_prefix() {
        assert_eq!(path_key(Path::new(r"D:\Media\")), path_key(Path::new("d:/media")));
        assert_eq!(without_verbatim_prefix(r"\\?\C:\a".into()), Path::new(r"C:\a"));
        assert_eq!(without_verbatim_prefix(r"\\?\UNC\nas\m".into()), Path::new(r"\\nas\m"));
    }
}
