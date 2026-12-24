//! How much of the disk a file really takes, and which names are one file.
//!
//! Only asked about the disks of this computer. What a server answers is not
//! dependable: some say that every file takes no room at all.

use std::fs::{DirEntry, Metadata};
use std::path::Path;

/// The same for two names of one file, and different for two files.
pub type Id = (u64, u64);

/// The room a file takes, and never more than its length: the last block is
/// rarely full, and that space is not held against the file.
#[cfg(unix)]
pub fn taken(_: &DirEntry, details: &Metadata) -> u64 {
    use std::os::unix::fs::MetadataExt;
    details.len().min(details.blocks().saturating_mul(512))
}

#[cfg(windows)]
pub fn taken(entry: &DirEntry, details: &Metadata) -> u64 {
    use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
    use windows_sys::Win32::Foundation::{GetLastError, NO_ERROR, SetLastError};
    use windows_sys::Win32::Storage::FileSystem::{
        FILE_ATTRIBUTE_COMPRESSED, FILE_ATTRIBUTE_SPARSE_FILE, GetCompressedFileSizeW,
        INVALID_FILE_SIZE,
    };
    let len = details.len();
    // The rest take their length, which saves a question for nearly every file.
    if details.file_attributes() & (FILE_ATTRIBUTE_COMPRESSED | FILE_ATTRIBUTE_SPARSE_FILE) == 0 {
        return len;
    }
    let wide: Vec<u16> = entry.path().as_os_str().encode_wide().chain([0]).collect();
    let mut high = 0;
    // SAFETY: `wide` ends with a zero and `high` outlives the call.
    let (low, error) = unsafe {
        SetLastError(NO_ERROR);
        (GetCompressedFileSizeW(wide.as_ptr(), &mut high), GetLastError())
    };
    if low == INVALID_FILE_SIZE && error != NO_ERROR {
        return len;
    }
    len.min(u64::from(high) << 32 | u64::from(low))
}

/// Tells which files of a folder may have more names elsewhere.
#[cfg(unix)]
pub struct Names;

#[cfg(unix)]
impl Names {
    pub fn can_repeat(_: &Path) -> bool {
        true
    }

    pub fn of(_: &Path) -> Names {
        Names
    }

    pub fn id(&self, _: &std::ffi::OsStr, details: &Metadata) -> Option<Id> {
        use std::os::unix::fs::MetadataExt;
        (details.nlink() > 1).then(|| (details.dev(), details.ino()))
    }
}

/// Windows does not say how many names a file has unless it is opened. The
/// numbers of all files in a folder come in one go, so those are compared.
#[cfg(windows)]
pub struct Names(std::collections::HashMap<std::ffi::OsString, Id>);

#[cfg(windows)]
impl Names {
    /// Whether the disk that holds `root` can give a file several names. Where
    /// it cannot, the numbers may not even be different for every file.
    pub fn can_repeat(root: &Path) -> bool {
        use std::os::windows::io::AsRawHandle;
        use std::ptr::null_mut;
        use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationByHandleW;
        const SUPPORTS_HARD_LINKS: u32 = 0x0040_0000;
        let Ok(folder) = open_folder(root) else { return false };
        let mut flags = 0;
        // SAFETY: the handle is open, and every answer but `flags` is declined.
        let done = unsafe {
            GetVolumeInformationByHandleW(
                folder.as_raw_handle(),
                null_mut(),
                0,
                null_mut(),
                null_mut(),
                &mut flags,
                null_mut(),
                0,
            )
        };
        done != 0 && flags & SUPPORTS_HARD_LINKS != 0
    }

    /// Without an answer, each name counts as a file of its own.
    pub fn of(folder: &Path) -> Names {
        use std::os::windows::{ffi::OsStringExt, io::AsRawHandle};
        use windows_sys::Win32::Storage::FileSystem::{
            FILE_ID_EXTD_DIR_INFO, FileIdExtdDirectoryInfo, GetFileInformationByHandleEx,
        };
        const NAME: usize = std::mem::offset_of!(FILE_ID_EXTD_DIR_INFO, FileName);
        let mut names = Names(Default::default());
        let Ok(folder) = open_folder(folder) else { return names };
        // 64 KB of u64, because the entries in it start at multiples of 8.
        let mut buffer = vec![0u64; 8192];
        let bytes = buffer.len() * 8;
        loop {
            // SAFETY: the handle is open and `buffer` holds `bytes` bytes.
            let more = unsafe {
                GetFileInformationByHandleEx(
                    folder.as_raw_handle(),
                    FileIdExtdDirectoryInfo,
                    buffer.as_mut_ptr().cast(),
                    bytes as u32,
                )
            };
            if more == 0 {
                return names;
            }
            let mut at = 0;
            while at + size_of::<FILE_ID_EXTD_DIR_INFO>() <= bytes {
                // SAFETY: an entry starts at `at` and its fixed part ends inside
                // `buffer`. Reading it unaligned asks nothing of the offset.
                let entry: FILE_ID_EXTD_DIR_INFO = unsafe {
                    buffer
                        .as_ptr()
                        .cast::<u8>()
                        .add(at)
                        .cast::<FILE_ID_EXTD_DIR_INFO>()
                        .read_unaligned()
                };
                let length = entry.FileNameLength as usize / 2;
                if at + NAME + length * 2 > bytes {
                    break;
                }
                let name: Vec<u16> = (0..length)
                    // SAFETY: the name was just checked to end inside `buffer`.
                    .map(|i| unsafe {
                        buffer
                            .as_ptr()
                            .cast::<u8>()
                            .add(at + NAME + i * 2)
                            .cast::<u16>()
                            .read_unaligned()
                    })
                    .collect();
                let id = u128::from_le_bytes(entry.FileId.Identifier);
                // All zeros or all ones stand for no number.
                if id != 0 && id != u128::MAX && id != u128::from(u64::MAX) {
                    let id = ((id >> 64) as u64, id as u64);
                    names.0.insert(std::ffi::OsString::from_wide(&name), id);
                }
                if entry.NextEntryOffset == 0 {
                    break;
                }
                at += entry.NextEntryOffset as usize;
            }
        }
    }

    pub fn id(&self, name: &std::ffi::OsStr, _: &Metadata) -> Option<Id> {
        self.0.get(name).copied()
    }
}

#[cfg(windows)]
fn open_folder(path: &Path) -> std::io::Result<std::fs::File> {
    use std::os::windows::fs::OpenOptionsExt;
    use windows_sys::Win32::Storage::FileSystem::FILE_FLAG_BACKUP_SEMANTICS;
    std::fs::File::options().read(true).custom_flags(FILE_FLAG_BACKUP_SEMANTICS).open(path)
}
