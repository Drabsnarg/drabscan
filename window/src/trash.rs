//! The system's own Recycle Bin or Trash. Each of these either takes the whole
//! item or leaves it where it is. None falls back to deleting it.

use crate::changes::{Bin, Binned};
use std::path::Path;

#[cfg(not(any(windows, target_os = "macos")))]
pub struct Trash {
    /// The folder that holds `Trash`.
    pub data_home: std::path::PathBuf,
}

#[cfg(not(any(windows, target_os = "macos")))]
pub fn of_this_system() -> Trash {
    let named = std::env::var_os("XDG_DATA_HOME").map(std::path::PathBuf::from);
    let usual = || std::env::home_dir().unwrap_or_default().join(".local/share");
    Trash { data_home: named.filter(|p| p.is_absolute()).unwrap_or_else(usual) }
}

#[cfg(any(windows, target_os = "macos"))]
pub struct Trash;

#[cfg(any(windows, target_os = "macos"))]
pub fn of_this_system() -> Trash {
    Trash
}

impl Bin for Trash {
    fn take(&self, path: &Path) -> Result<Binned, String> {
        system::take(self, path)
    }
}

/// As freedesktop.org's Trash specification says, so that the file manager shows
/// what is in it and can put it back.
#[cfg(not(any(windows, target_os = "macos")))]
mod system {
    use super::Trash;
    use crate::changes::{Binned, numbered, rename_new};
    use std::ffi::OsStr;
    use std::fs::{self, DirBuilder, OpenOptions};
    use std::io::{self, Write};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::{DirBuilderExt, MetadataExt};
    use std::path::Path;

    pub fn take(trash: &Trash, path: &Path) -> Result<Binned, String> {
        bin(trash, path)
            .map(|()| Binned::InBin)
            .map_err(|e| format!("could not go to the Trash: {e}"))
    }

    /// Makes a folder for this account alone, or takes one that is.
    fn private(folder: &Path, owner: u32) -> io::Result<()> {
        match DirBuilder::new().mode(0o700).create(folder) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => return Err(e),
            _ => {}
        }
        let details = fs::symlink_metadata(folder)?;
        if !details.is_dir() || details.uid() != owner {
            return Err(io::Error::other(format!("{} is not yours", folder.display())));
        }
        Ok(())
    }

    fn bin(trash: &Trash, path: &Path) -> io::Result<()> {
        // SAFETY: only asks which account this is.
        let owner = unsafe { libc::getuid() };
        let device = fs::symlink_metadata(path)?.dev();
        fs::create_dir_all(&trash.data_home)?;
        let (folder, written) = if fs::metadata(&trash.data_home)?.dev() == device {
            (trash.data_home.join("Trash"), path)
        } else {
            // Each other drive has one of its own, at its top.
            let on_it = |p: &&Path| fs::symlink_metadata(p).is_ok_and(|d| d.dev() == device);
            let top = path.ancestors().take_while(on_it).last().unwrap_or(path);
            let below = path.strip_prefix(top).unwrap_or(path);
            (top.join(format!(".Trash-{owner}")), below)
        };
        private(&folder, owner)?;
        let (files, info) = (folder.join("files"), folder.join("info"));
        private(&files, owner)?;
        private(&info, owner)?;
        let now = drabscan::clock::local(drabscan::text::now()).replace(' ', "T");
        let told = format!("[Trash Info]\nPath={}\nDeletionDate={now}:00\n", escaped(written));
        let is_folder = fs::symlink_metadata(path)?.is_dir();
        for number in 1..10_000 {
            let name = numbered(path.file_name().unwrap_or(OsStr::new("file")), is_folder, number);
            let mut note = name.clone();
            note.push(".trashinfo");
            let note = info.join(note);
            // Making the note is what takes the name.
            let mut file = match OpenOptions::new().write(true).create_new(true).open(&note) {
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                file => file?,
            };
            let moved =
                file.write_all(told.as_bytes()).and_then(|()| rename_new(path, &files.join(&name)));
            match moved {
                Ok(()) => return Ok(()),
                Err(e) => {
                    drop(fs::remove_file(&note));
                    if e.kind() != io::ErrorKind::AlreadyExists {
                        return Err(e);
                    }
                }
            }
        }
        Err(io::Error::other("it holds too many of that name"))
    }

    fn escaped(path: &Path) -> String {
        let mut out = String::new();
        for &byte in path.as_os_str().as_bytes() {
            if byte.is_ascii_alphanumeric() || b"/-_.~".contains(&byte) {
                out.push(byte as char);
            } else {
                out.push_str(&format!("%{byte:02X}"));
            }
        }
        out
    }
}

#[cfg(target_os = "macos")]
mod system {
    use super::Trash;
    use crate::changes::Binned;
    use objc2_foundation::{NSFileManager, NSString, NSURL};
    use std::path::Path;

    pub fn take(_: &Trash, path: &Path) -> Result<Binned, String> {
        let name = path.to_str().ok_or("has a name that cannot be passed to the Trash")?;
        objc2::rc::autoreleasepool(|_| {
            let url = NSURL::fileURLWithPath(&NSString::from_str(name));
            // Where a drive has no Trash this fails, and deletes nothing.
            NSFileManager::defaultManager()
                .trashItemAtURL_resultingItemURL_error(&url, None)
                .map(|()| Binned::InBin)
                .map_err(|e| format!("could not go to the Trash: {}", e.localizedDescription()))
        })
    }
}

#[cfg(windows)]
mod system {
    use super::Trash;
    use crate::changes::Binned;
    use std::cell::Cell;
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;
    use std::rc::Rc;
    use windows::Win32::Foundation::E_ABORT;
    use windows::Win32::System::Com::{
        CLSCTX_ALL, COINIT_APARTMENTTHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
    };
    use windows::Win32::UI::Shell::{
        FOF_NOCONFIRMATION, FOF_WANTNUKEWARNING, FOFX_ADDUNDORECORD, FOFX_RECYCLEONDELETE,
        FileOperation, IFileOperation, IFileOperationProgressSink, IFileOperationProgressSink_Impl,
        IShellItem, SHCreateItemFromParsingName, TSF_DELETE_RECYCLE_IF_POSSIBLE,
    };
    use windows::core::{HRESULT, PCWSTR, Ref, Result as Answer, implement};

    pub fn take(_: &Trash, path: &Path) -> Result<Binned, String> {
        // Windows would drop the dot or space and take the file without it.
        let odd = |part: &std::ffi::OsStr| {
            let part = part.to_string_lossy();
            part.ends_with(['.', ' '])
        };
        if !path.is_absolute() || path.iter().any(odd) {
            return Err("has a name that the Recycle Bin cannot take".into());
        }
        let path = path.to_path_buf();
        // The shell wants a thread that is set up for it.
        std::thread::spawn(move || {
            // SAFETY: first on its own thread, and undone at its end only if it worked.
            let ready = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
            let result = recycle(&path);
            if ready.is_ok() {
                // SAFETY: as above, and everything made in between is gone.
                unsafe { CoUninitialize() };
            }
            result
        })
        .join()
        .unwrap_or_else(|_| Err("could not go to the Recycle Bin".into()))
    }

    fn recycle(path: &Path) -> Result<Binned, String> {
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        let seen = Rc::new(Seen::default());
        let sink: IFileOperationProgressSink = Sink(seen.clone()).into();
        // SAFETY: the name ends in zero and outlives the calls.
        let ran = unsafe {
            (|| -> Answer<bool> {
                let work: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
                // Windows itself warns before it deletes what is too big for the bin.
                work.SetOperationFlags(
                    FOFX_RECYCLEONDELETE
                        | FOFX_ADDUNDORECORD
                        | FOF_NOCONFIRMATION
                        | FOF_WANTNUKEWARNING,
                )?;
                let item: IShellItem = SHCreateItemFromParsingName(PCWSTR(name.as_ptr()), None)?;
                work.DeleteItem(&item, &sink)?;
                work.PerformOperations()?;
                Ok(work.GetAnyOperationsAborted()?.as_bool())
            })()
        };
        if seen.no_bin.get() {
            return Err("was left alone, as its drive has no Recycle Bin".into());
        }
        match ran {
            Err(e) => Err(format!("could not go to the Recycle Bin: {}", e.message())),
            Ok(true) => Err("was left alone, as it was stopped in Windows' own window".into()),
            Ok(false) => match seen.ended.get() {
                Some(result) if result.is_ok() && seen.in_bin.get() => Ok(Binned::InBin),
                Some(result) if result.is_ok() => Ok(Binned::ForGood),
                Some(result) => {
                    Err(format!("could not go to the Recycle Bin: {}", result.message()))
                }
                None => Err("could not go to the Recycle Bin".into()),
            },
        }
    }

    #[derive(Default)]
    struct Seen {
        /// Windows was about to delete it for good.
        no_bin: Cell<bool>,
        ended: Cell<Option<HRESULT>>,
        /// Windows named the item that it made in the bin.
        in_bin: Cell<bool>,
    }

    /// Hears what Windows is about to do, and stops it when that is not the bin.
    #[implement(IFileOperationProgressSink)]
    struct Sink(Rc<Seen>);

    type Item<'a> = Ref<'a, IShellItem>;

    impl IFileOperationProgressSink_Impl for Sink_Impl {
        fn PreDeleteItem(&self, flags: u32, _: Item) -> Answer<()> {
            if flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
                self.0.no_bin.set(true);
                return Err(E_ABORT.into());
            }
            Ok(())
        }
        fn PostDeleteItem(&self, _: u32, _: Item, result: HRESULT, made: Item) -> Answer<()> {
            self.0.in_bin.set(made.is_some());
            self.0.ended.set(Some(result));
            Ok(())
        }
        fn StartOperations(&self) -> Answer<()> {
            Ok(())
        }
        fn FinishOperations(&self, _: HRESULT) -> Answer<()> {
            Ok(())
        }
        fn PreRenameItem(&self, _: u32, _: Item, _: &PCWSTR) -> Answer<()> {
            Ok(())
        }
        fn PostRenameItem(&self, _: u32, _: Item, _: &PCWSTR, _: HRESULT, _: Item) -> Answer<()> {
            Ok(())
        }
        fn PreMoveItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Answer<()> {
            Ok(())
        }
        fn PostMoveItem(
            &self,
            _: u32,
            _: Item,
            _: Item,
            _: &PCWSTR,
            _: HRESULT,
            _: Item,
        ) -> Answer<()> {
            Ok(())
        }
        fn PreCopyItem(&self, _: u32, _: Item, _: Item, _: &PCWSTR) -> Answer<()> {
            Ok(())
        }
        fn PostCopyItem(
            &self,
            _: u32,
            _: Item,
            _: Item,
            _: &PCWSTR,
            _: HRESULT,
            _: Item,
        ) -> Answer<()> {
            Ok(())
        }
        fn PreNewItem(&self, _: u32, _: Item, _: &PCWSTR) -> Answer<()> {
            Ok(())
        }
        fn PostNewItem(
            &self,
            _: u32,
            _: Item,
            _: &PCWSTR,
            _: &PCWSTR,
            _: u32,
            _: HRESULT,
            _: Item,
        ) -> Answer<()> {
            Ok(())
        }
        fn UpdateProgress(&self, _: u32, _: u32) -> Answer<()> {
            Ok(())
        }
        fn ResetTimer(&self) -> Answer<()> {
            Ok(())
        }
        fn PauseTimer(&self) -> Answer<()> {
            Ok(())
        }
        fn ResumeTimer(&self) -> Answer<()> {
            Ok(())
        }
    }
}
