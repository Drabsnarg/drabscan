//! Lists drive letters. Windows already knows which are network drives.

use super::{Drive, Kind, Room};
use std::io;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use windows_sys::Win32::Foundation::NO_ERROR;
use windows_sys::Win32::NetworkManagement::WNet::WNetGetConnectionW;
use windows_sys::Win32::Storage::FileSystem::{
    GetDiskFreeSpaceExW, GetDriveTypeW, GetLogicalDrives,
};
use windows_sys::Win32::System::Diagnostics::Debug::{SEM_FAILCRITICALERRORS, SetThreadErrorMode};

// From winbase.h.
const DRIVE_NO_ROOT_DIR: u32 = 1;
const DRIVE_REMOTE: u32 = 4;

pub fn drives() -> io::Result<Vec<Drive>> {
    let letters = unsafe { GetLogicalDrives() };
    if letters == 0 {
        return Err(io::Error::last_os_error());
    }
    let mut found = Vec::new();
    for bit in 0..26u8 {
        if letters & 1 << bit == 0 {
            continue;
        }
        let root = format!("{}:\\", (b'A' + bit) as char);
        let wide: Vec<u16> = root.encode_utf16().chain([0]).collect();
        // SAFETY: `wide` ends with a zero.
        let kind = match unsafe { GetDriveTypeW(wide.as_ptr()) } {
            DRIVE_NO_ROOT_DIR => continue,
            DRIVE_REMOTE => Kind::Network,
            _ => Kind::Local,
        };
        let source = if kind == Kind::Network { share_of(&root[..2]) } else { None };
        found.push(Drive { path: root.into(), kind, source: source.unwrap_or_default() });
    }
    Ok(found)
}

pub fn room(path: &Path) -> io::Result<Room> {
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let (mut free, mut total, mut mode) = (0, 0, 0);
    // SAFETY: `wide` ends with a zero, and the numbers are only filled in. The
    // mode keeps Windows from asking for a disk when a card reader is empty.
    let done = unsafe {
        SetThreadErrorMode(SEM_FAILCRITICALERRORS, &mut mode);
        let done = GetDiskFreeSpaceExW(wide.as_ptr(), &mut free, &mut total, std::ptr::null_mut());
        SetThreadErrorMode(mode, std::ptr::null_mut());
        done
    };
    // An empty card reader has no room, and that is no reason to fail.
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(Room { free, total }) }
}

/// Notices when a drive letter comes or goes. A share cannot appear inside a
/// local folder here except as a link, and links are never followed.
pub struct Watcher(u32);

impl Watcher {
    pub fn new() -> io::Result<Watcher> {
        Ok(Watcher(unsafe { GetLogicalDrives() }))
    }

    /// The new list, if it changed since the last question.
    pub fn changed(&mut self) -> io::Result<Option<super::Volumes>> {
        let now = unsafe { GetLogicalDrives() };
        if now == self.0 {
            return Ok(None);
        }
        self.0 = now;
        super::Volumes::current().map(Some)
    }
}

/// The share behind a mapped letter such as `Z:`. Answered from Windows' own
/// list, so it works while the server is off.
fn share_of(letter: &str) -> Option<String> {
    let name: Vec<u16> = letter.encode_utf16().chain([0]).collect();
    let mut share = [0u16; 1024];
    let mut len = share.len() as u32;
    // SAFETY: `name` ends with a zero and `len` is the size of `share`.
    let result = unsafe { WNetGetConnectionW(name.as_ptr(), share.as_mut_ptr(), &mut len) };
    let end = share.iter().position(|&c| c == 0)?;
    (result == NO_ERROR && end > 0).then(|| String::from_utf16_lossy(&share[..end]))
}
