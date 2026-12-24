//! Asks the system for its mount table with getfsstat(2).

use super::{Drive, Kind, Room};
use std::ffi::{CStr, CString, OsStr};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::Path;

pub fn drives() -> io::Result<Vec<Drive>> {
    // MNT_NOWAIT returns what the system already knows, without asking any server.
    let count = unsafe { libc::getfsstat(std::ptr::null_mut(), 0, libc::MNT_NOWAIT) };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    // Room for a few drives that may appear between the two calls.
    let mut table: Vec<libc::statfs> = Vec::with_capacity(count as usize + 8);
    let bytes = table.capacity() * size_of::<libc::statfs>();
    let count = unsafe { libc::getfsstat(table.as_mut_ptr(), bytes as _, libc::MNT_NOWAIT) };
    if count < 0 {
        return Err(io::Error::last_os_error());
    }
    // SAFETY: the system filled in `count` entries, and never more than fit.
    unsafe { table.set_len((count as usize).min(table.capacity())) };
    Ok(table.iter().map(drive).collect())
}

pub fn room(path: &Path) -> io::Result<Room> {
    let path = CString::new(path.as_os_str().as_bytes())?;
    // SAFETY: a plain struct, which the call fills if it succeeds.
    let mut found: libc::statfs = unsafe { std::mem::zeroed() };
    // SAFETY: the path ends with a zero.
    if unsafe { libc::statfs(path.as_ptr(), &mut found) } != 0 {
        return Err(io::Error::last_os_error());
    }
    let block = found.f_bsize as u64;
    let bytes = |blocks: u64| blocks.saturating_mul(block);
    Ok(Room { free: bytes(found.f_bavail as u64), total: bytes(found.f_blocks as u64) })
}

/// Notices when something is mounted or unmounted, by comparing the short list
/// that the system keeps in memory.
pub struct Watcher(Vec<Drive>);

impl Watcher {
    pub fn new() -> io::Result<Watcher> {
        Ok(Watcher(drives()?))
    }

    /// The new list, if it changed since the last question.
    pub fn changed(&mut self) -> io::Result<Option<super::Volumes>> {
        let now = drives()?;
        if now == self.0 {
            return Ok(None);
        }
        self.0.clone_from(&now);
        Ok(Some(super::Volumes { drives: now }))
    }
}

fn drive(entry: &libc::statfs) -> Drive {
    // SAFETY: the system ends each of these fixed-size names with a zero byte.
    let text = |field: &[libc::c_char]| unsafe { CStr::from_ptr(field.as_ptr()) }.to_bytes();
    let path = OsStr::from_bytes(text(&entry.f_mntonname));
    let fs = String::from_utf8_lossy(text(&entry.f_fstypename)).into_owned();
    let is_local = entry.f_flags as u64 & libc::MNT_LOCAL as u64 != 0;
    Drive {
        path: path.into(),
        kind: kind(path.as_bytes(), &fs, is_local),
        source: String::from_utf8_lossy(text(&entry.f_mntfromname)).into_owned(),
    }
}

fn kind(path: &[u8], fs: &str, is_local: bool) -> Kind {
    if fs == "devfs" || path.starts_with(b"/System/Volumes/") {
        // The user's files show up both here and in their usual place, such as /Users.
        Kind::System
    } else if !is_local || fs == "autofs" || fs.contains("fuse") {
        Kind::Network
    } else {
        Kind::Local
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sorts_mounts_into_kinds() {
        assert_eq!(kind(b"/", "apfs", true), Kind::Local);
        assert_eq!(kind(b"/Volumes/USB", "exfat", true), Kind::Local);
        assert_eq!(kind(b"/Volumes/edit", "smbfs", false), Kind::Network);
        assert_eq!(kind(b"/Volumes/box", "macfuse", true), Kind::Network);
        assert_eq!(kind(b"/dev", "devfs", true), Kind::System);
        assert_eq!(kind(b"/System/Volumes/Data", "apfs", true), Kind::System);
        assert_eq!(kind(b"/System/Volumes/Data/home", "autofs", false), Kind::System);
    }
}
