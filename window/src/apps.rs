//! The programs installed on this computer, and their own uninstallers.
//! Nothing here deletes an app's files: it starts what the app registered, or
//! on a Mac has Finder move the app to the Trash.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    /// Tells two apps apart. The registry key, the Store package's full name,
    /// or the path of a Mac app.
    pub key: String,
    pub name: String,
    pub version: String,
    pub publisher: String,
    pub size: Option<u64>,
    /// `2026-01-02`, or empty.
    pub installed: String,
    pub how: How,
    /// The file that holds its icon, or empty.
    pub icon: String,
}

/// How an app is uninstalled.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum How {
    /// The command the app registered.
    Command(String),
    /// A Windows Installer product code.
    Msi(String),
    /// A Microsoft Store package.
    Store(String),
    /// A Mac app bundle's identifier. The bundle is moved to the Trash.
    Bundle(String),
    /// Nothing was registered.
    None,
}

impl How {
    /// What a yes would run, in full, for the person who has to say it.
    pub fn runs(&self) -> String {
        match self {
            How::Command(command) => command.clone(),
            How::Msi(code) => format!("msiexec.exe /x{code}"),
            How::Store(full) => format!("Remove-AppxPackage {full}"),
            How::Bundle(_) => String::new(),
            How::None => "nothing, as it registered no uninstaller".into(),
        }
    }
}

pub trait Apps: Send + Sync + 'static {
    /// The apps, and anything that could not be read.
    fn list(&self) -> (Vec<InstalledApp>, Vec<String>);
    /// Starts the app's own uninstaller and waits for it to end.
    fn uninstall(&self, app: &InstalledApp) -> Result<(), String>;
    /// Whether the app is still listed as installed.
    fn present(&self, app: &InstalledApp) -> bool;
    /// Whether it is still listed as it was when it was chosen, so that what
    /// would run now is what was agreed to.
    fn unchanged(&self, app: &InstalledApp) -> bool {
        self.present(app)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outcome {
    Removed,
    StillThere,
    /// Skipped before its uninstaller had ended.
    LeftOpen,
    /// It was not listed as before any more, so nothing was run.
    Gone,
    Failed(String),
    NotRun,
}

impl Outcome {
    pub fn words(&self) -> String {
        match self {
            Outcome::Removed => "uninstalled".into(),
            Outcome::StillThere => "still installed".into(),
            Outcome::LeftOpen if cfg!(target_os = "macos") => {
                "skipped while Finder was still moving it".into()
            }
            Outcome::LeftOpen => "skipped while its uninstaller was still open".into(),
            Outcome::Gone => "no longer listed as it was, so nothing was run. Press Refresh".into(),
            Outcome::Failed(why) => format!("not uninstalled, {why}"),
            Outcome::NotRun => "not started".into(),
        }
    }
}

/// What the person can say while a batch runs.
#[derive(Default)]
pub struct Control {
    /// Stop waiting for the current app.
    pub skip: AtomicBool,
    /// Start no more.
    pub stop: AtomicBool,
}

pub enum Step<'a> {
    Started(usize, &'a InstalledApp),
    /// The uninstaller has ended and the app is still listed.
    Waiting(&'a InstalledApp),
    Ended(&'a InstalledApp, Outcome),
}

/// Uninstalls one app after another, so that only one uninstaller is open.
pub fn batch(
    apps: &Arc<dyn Apps>,
    chosen: &[InstalledApp],
    control: &Control,
    mut say: impl FnMut(Step),
) {
    for (at, app) in chosen.iter().enumerate() {
        if control.stop.load(Ordering::Relaxed) {
            say(Step::Ended(app, Outcome::NotRun));
            continue;
        }
        say(Step::Started(at, app));
        control.skip.store(false, Ordering::Relaxed);
        let outcome = one(apps, app, control, &mut say);
        say(Step::Ended(app, outcome));
    }
}

fn one(
    apps: &Arc<dyn Apps>,
    app: &InstalledApp,
    control: &Control,
    say: &mut impl FnMut(Step),
) -> Outcome {
    if !apps.unchanged(app) {
        return Outcome::Gone;
    }
    // Asking about a Store app starts PowerShell, so it is asked less often.
    let store = matches!(app.how, How::Store(_));
    let (send, ended) = channel();
    let (runner, mine) = (apps.clone(), app.clone());
    std::thread::spawn(move || send.send(runner.uninstall(&mine)));
    let pause = Duration::from_millis(300);
    let (mut done, mut told) = (false, false);
    let mut gone_since: Option<Instant> = None;
    loop {
        if done {
            std::thread::sleep(if store { pause * 6 } else { pause });
        } else {
            match ended.recv_timeout(pause) {
                Ok(Ok(())) => done = true,
                Ok(Err(why)) => return Outcome::Failed(why),
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => {
                    return Outcome::Failed("its uninstaller could not be run".into());
                }
            }
        }
        // A launcher, such as a game store, may stay open long after the app has gone.
        if !done && !store {
            if apps.present(app) {
                gone_since = None;
            } else if gone_since.get_or_insert_with(Instant::now).elapsed() > pause * 10 {
                return Outcome::Removed;
            }
        }
        if done {
            // Many uninstallers hand over to a copy of themselves and end at once.
            if !apps.present(app) {
                return Outcome::Removed;
            }
            if !told {
                told = true;
                say(Step::Waiting(app));
            }
        }
        if control.skip.swap(false, Ordering::Relaxed) {
            return match (apps.present(app), done) {
                (false, _) => Outcome::Removed,
                (true, true) => Outcome::StillThere,
                (true, false) => Outcome::LeftOpen,
            };
        }
    }
}

/// The program and the rest of an uninstall command as apps register them,
/// which is often a path with spaces and no quotes.
pub fn split(command: &str) -> (String, String) {
    split_with(command, &|path| std::path::Path::new(path).is_file())
}

/// [`split`], with the question of what is a file left to the caller.
pub fn split_with(command: &str, is_file: &dyn Fn(&str) -> bool) -> (String, String) {
    let command = command.trim();
    let unopened = command.trim_start_matches('"');
    let quotes = command.len() - unopened.len();
    if quotes > 0 {
        // Quotes with nothing between them name no program. What follows them
        // must not be taken for one.
        if quotes > 1 && unopened.chars().next().is_none_or(char::is_whitespace) {
            return (String::new(), unopened.trim().into());
        }
        let (program, mut more) = unopened.split_once('"').unwrap_or((unopened, ""));
        // Some are registered with every quote doubled.
        for _ in 1..quotes {
            more = more.strip_prefix('"').unwrap_or(more);
        }
        return (program.trim().into(), more.trim().into());
    }
    let lower = command.to_ascii_lowercase();
    let ends_a_word = |end: &usize| lower[*end..].chars().next().is_none_or(char::is_whitespace);
    let mut ends: Vec<usize> = [".exe", ".cmd", ".bat", ".com"]
        .iter()
        .flat_map(|kind| lower.match_indices(kind).map(|(at, _)| at + 4))
        .filter(ends_a_word)
        .collect();
    ends.sort_unstable();
    // A full path with no such ending is taken whole. It may fail, but it
    // cannot run a different program named by its first word.
    let full_path = matches!(lower.get(1..3), Some(":\\" | ":/")) || lower.starts_with(r"\\");
    // A folder may be called `Foo.exe old`, so the longest one on disk wins.
    let on_disk =
        full_path.then(|| ends.iter().rev().find(|&&end| is_file(&command[..end]))).flatten();
    let program = on_disk.or(ends.first()).copied();
    let space = command.find(char::is_whitespace).filter(|_| !full_path);
    let end = program.or(space).unwrap_or(command.len());
    (command[..end].into(), command[end..].trim().into())
}

/// [`split`], for running: a command that names no program is an error.
pub fn program_of(command: &str) -> Result<(String, String), String> {
    let (program, rest) = split(command);
    if program.is_empty() {
        return Err("its uninstall command names no program".into());
    }
    Ok((program, rest))
}

/// The log of what batches did, beside the saved scans.
pub fn log_file(folder: PathBuf) -> PathBuf {
    folder.join("uninstall.log")
}

#[cfg(windows)]
pub use windows::System;

#[cfg(windows)]
pub(crate) use windows::system as windows_program;

#[cfg(windows)]
mod windows {
    use super::{Apps, How, InstalledApp, program_of};
    use std::os::windows::process::CommandExt;
    use std::path::Path;
    use std::process::Command;
    use windows_sys::Win32::Foundation::CloseHandle;
    use windows_sys::Win32::System::SystemInformation::GetSystemDirectoryW;
    use windows_sys::Win32::System::Threading::{INFINITE, WaitForSingleObject};
    use windows_sys::Win32::UI::Shell::{
        SEE_MASK_NOASYNC, SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW,
    };
    use winreg::RegKey;
    use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ};

    const UNINSTALL: &str = r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall";
    const UNINSTALL_32: &str = r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall";
    const NO_WINDOW: u32 = 0x0800_0000;

    fn hive_of(name: &str) -> RegKey {
        RegKey::predef(if name == "HKLM" { HKEY_LOCAL_MACHINE } else { HKEY_CURRENT_USER })
    }

    /// What this computer has installed.
    pub struct System {
        /// Where apps register themselves: `HKLM` or `HKCU`, and a key in it.
        roots: Vec<(&'static str, String)>,
        store: bool,
    }

    impl Default for System {
        fn default() -> System {
            System {
                roots: vec![
                    ("HKLM", UNINSTALL.into()),
                    ("HKLM", UNINSTALL_32.into()),
                    ("HKCU", UNINSTALL.into()),
                ],
                store: true,
            }
        }
    }

    impl System {
        /// Reads only one key of this user's registry, for tests.
        pub fn under(key: &str) -> System {
            System { roots: vec![("HKCU", key.into())], store: false }
        }

        fn entry(&self, hive: &str, path: &str) -> Option<InstalledApp> {
            let key = hive_of(hive).open_subkey_with_flags(path, KEY_READ).ok()?;
            let text = |name: &str| key.get_value::<String, _>(name).unwrap_or_default();
            let number = |name: &str| key.get_value::<u32, _>(name).ok();
            let name = text("DisplayName");
            if name.is_empty()
                || number("SystemComponent") == Some(1)
                || !text("ParentKeyName").is_empty()
            {
                return None;
            }
            let code = path.rsplit('\\').next().unwrap_or_default();
            let command = text("UninstallString");
            let how = if number("WindowsInstaller") == Some(1) && is_product_code(code) {
                How::Msi(code.into())
            } else if command.trim().is_empty() {
                How::None
            } else {
                How::Command(command)
            };
            let date = text("InstallDate");
            let installed = match (date.get(..4), date.get(4..6), date.get(6..8)) {
                (Some(y), Some(m), Some(d)) if date.len() == 8 => format!("{y}-{m}-{d}"),
                _ => String::new(),
            };
            Some(InstalledApp {
                key: format!(r"{hive}\{path}"),
                name,
                version: text("DisplayVersion"),
                publisher: text("Publisher"),
                size: number("EstimatedSize").filter(|&kb| kb > 0).map(|kb| u64::from(kb) * 1024),
                installed,
                how,
                // Registered as a file, sometimes quoted, sometimes with `,0` after it.
                icon: expand(text("DisplayIcon").rsplit_once(',').map_or(
                    text("DisplayIcon").as_str(),
                    |(path, at)| {
                        if at.trim().parse::<i32>().is_ok() { path } else { "" }
                    },
                ))
                .trim()
                .trim_matches('"')
                .to_string(),
            })
        }
    }

    /// `{8-4-4-4-12}` in hex and nothing else, since it goes to Windows Installer.
    fn is_product_code(code: &str) -> bool {
        let Some(inner) = code.strip_prefix('{').and_then(|c| c.strip_suffix('}')) else {
            return false;
        };
        let groups = inner.split('-').map(str::len);
        groups.eq([8, 4, 4, 4, 12]) && inner.chars().all(|c| c == '-' || c.is_ascii_hexdigit())
    }

    fn powershell(script: &str) -> Result<String, String> {
        let setup =
            "$ErrorActionPreference='Stop'; [Console]::OutputEncoding=[Text.Encoding]::UTF8;";
        let output = Command::new(system(r"WindowsPowerShell\v1.0\powershell.exe"))
            .args(["-NoProfile", "-NonInteractive", "-Command"])
            .arg(format!("{setup} {script}"))
            .creation_flags(NO_WINDOW)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            Ok(String::from_utf8_lossy(&output.stdout).into_owned())
        } else {
            let said = String::from_utf8_lossy(&output.stderr);
            Err(said.lines().next().unwrap_or("Windows would not say why").to_string())
        }
    }

    /// Package names go into a command, so only the characters they are made of.
    fn package(name: &str) -> Result<&str, String> {
        let fits = |c: char| c.is_ascii_alphanumeric() || "._-~".contains(c);
        if name.chars().all(fits) { Ok(name) } else { Err("its package name is not usable".into()) }
    }

    /// A program that comes with Windows, by its full path. By its name alone,
    /// one in the current folder could be started in its place.
    pub fn system(name: &str) -> String {
        let mut folder = [0u16; 260];
        // SAFETY: the length given is that of `folder`.
        let length = unsafe { GetSystemDirectoryW(folder.as_mut_ptr(), folder.len() as u32) };
        match folder.get(..length as usize) {
            Some(folder) if length > 0 => format!(r"{}\{name}", String::from_utf16_lossy(folder)),
            _ => format!(r"C:\Windows\System32\{name}"),
        }
    }

    /// The full path of a program that is given by its name alone, which has to
    /// be one of Windows' own. Any other would be searched for, and what is
    /// found first need not be the right one.
    fn whole(program: String) -> Result<String, String> {
        if program.contains(['\\', '/', ':']) {
            return Ok(program);
        }
        let named = Path::new(&program).extension().is_some();
        let name = if named { program.clone() } else { format!("{program}.exe") };
        // Some very old uninstallers are in the Windows folder itself.
        let places = [system(&name), system(&format!(r"..\{name}"))];
        let own = places.into_iter().find(|place| Path::new(place).is_file());
        own.ok_or_else(|| format!("its uninstall command does not say where {program} is"))
    }

    /// Starts a program as a double click would, so that one needing an
    /// administrator can ask for one, and waits for it to end.
    fn run_and_wait(program: &str, rest: &str) -> Result<(), String> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (file, parameters) = (wide(program), wide(rest));
        // SAFETY: the struct is plain data, and both strings outlive the call.
        unsafe {
            let mut info: SHELLEXECUTEINFOW = std::mem::zeroed();
            info.cbSize = std::mem::size_of::<SHELLEXECUTEINFOW>() as u32;
            info.fMask = SEE_MASK_NOCLOSEPROCESS | SEE_MASK_NOASYNC;
            info.lpFile = file.as_ptr();
            info.lpParameters = parameters.as_ptr();
            info.nShow = 1;
            if ShellExecuteExW(&mut info) == 0 {
                let why = std::io::Error::last_os_error();
                return Err(format!("its uninstaller did not start: {why}"));
            }
            if !info.hProcess.is_null() {
                WaitForSingleObject(info.hProcess, INFINITE);
                CloseHandle(info.hProcess);
            }
        }
        Ok(())
    }

    /// Fills in `%NAME%` as Windows would.
    fn expand(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('%') {
            out.push_str(before);
            match after.split_once('%').map(|(name, more)| (std::env::var(name), more)) {
                Some((Ok(value), more)) => {
                    out.push_str(&value);
                    rest = more;
                }
                _ => {
                    out.push('%');
                    rest = after;
                }
            }
        }
        out + rest
    }

    const STORE_APPS: &str = "Get-AppxPackage | Where-Object { -not $_.IsFramework -and \
        -not $_.IsResourcePackage -and -not $_.NonRemovable -and $_.SignatureKind -ne 'System' } | \
        ForEach-Object { $_.PackageFullName, $_.Name, $_.Version, \
        ($_.Publisher -replace '^CN=([^,]+).*','$1') -join \"`t\" }";

    impl Apps for System {
        fn list(&self) -> (Vec<InstalledApp>, Vec<String>) {
            let mut apps = Vec::new();
            let mut problems = Vec::new();
            for (hive, path) in &self.roots {
                let Ok(root) = hive_of(hive).open_subkey_with_flags(path, KEY_READ) else {
                    continue;
                };
                for name in root.enum_keys().filter_map(Result::ok) {
                    apps.extend(self.entry(hive, &format!(r"{path}\{name}")));
                }
            }
            if self.store {
                match powershell(STORE_APPS) {
                    Ok(text) => apps.extend(text.lines().filter_map(|line| {
                        let mut cells = line.split('\t').map(str::to_string);
                        let full = cells.next()?;
                        Some(InstalledApp {
                            how: How::Store(full.clone()),
                            key: full,
                            name: cells.next()?,
                            version: cells.next()?,
                            publisher: cells.next()?,
                            size: None,
                            installed: String::new(),
                            icon: String::new(),
                        })
                    })),
                    Err(e) => problems.push(format!("Store apps could not be read: {e}")),
                }
            }
            (apps, problems)
        }

        fn uninstall(&self, app: &InstalledApp) -> Result<(), String> {
            if matches!(app.how, How::Msi(_) | How::Command(_)) && !self.unchanged(app) {
                return Err("its entry changed since it was listed. Press Refresh".into());
            }
            match &app.how {
                How::Msi(code) => run_and_wait(&system("msiexec.exe"), &format!("/x{code}")),
                How::Command(command) => {
                    let (program, rest) = program_of(&expand(command))?;
                    run_and_wait(&whole(program)?, &rest)
                }
                How::Store(full) => {
                    let full = package(full)?;
                    powershell(&format!("Remove-AppxPackage -Package '{full}'")).map(|_| ())
                }
                How::None => Err("it registered no uninstaller".into()),
                How::Bundle(_) => Err("a Mac app cannot be uninstalled here".into()),
            }
        }

        fn present(&self, app: &InstalledApp) -> bool {
            if let How::Store(full) = &app.how {
                let Ok(full) = package(full) else { return true };
                let script =
                    format!("@(Get-AppxPackage | Where-Object PackageFullName -eq '{full}').Count");
                return powershell(&script).map_or(true, |n| n.trim() != "0");
            }
            let Some((hive, path)) = app.key.split_once('\\') else { return true };
            self.entry(hive, path).is_some()
        }

        fn unchanged(&self, app: &InstalledApp) -> bool {
            // A Store package's full name is itself what gets removed.
            if matches!(app.how, How::Store(_)) {
                return self.present(app);
            }
            let Some((hive, path)) = app.key.split_once('\\') else { return false };
            self.entry(hive, path).is_some_and(|now| now.name == app.name && now.how == app.how)
        }
    }
}

/// Mac apps are bundles: folders named `*.app`. Only [`System`] on a Mac touches
/// the real ones; the rest is told where to look, so it can be tried anywhere.
pub mod mac {
    use super::{Apps, How, InstalledApp};
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fs;
    use std::io::ErrorKind;
    use std::path::{Path, PathBuf};

    /// A property list as XML text, or `None` if it cannot be read.
    pub type ReadPlist = dyn Fn(&Path) -> Option<String> + Send + Sync;
    /// Moves one bundle to the Trash.
    pub type Trash = dyn Fn(&Path) -> Result<(), String> + Send + Sync;

    /// A bundle with more files than this is listed with no size.
    const MOST_FILES: usize = 200_000;

    pub struct Bundles {
        pub folders: Vec<PathBuf>,
        pub read: Box<ReadPlist>,
        pub trash: Box<Trash>,
        /// The running program, so that its own bundle is left out.
        pub own: Option<PathBuf>,
    }

    impl Apps for Bundles {
        fn list(&self) -> (Vec<InstalledApp>, Vec<String>) {
            list(&self.folders, &*self.read, self.own.as_deref())
        }

        fn uninstall(&self, app: &InstalledApp) -> Result<(), String> {
            if !self.unchanged(app) {
                return Err("the app changed since it was listed. Press Refresh".into());
            }
            (self.trash)(Path::new(&app.key))
        }

        fn present(&self, app: &InstalledApp) -> bool {
            let path = Path::new(&app.key);
            match fs::symlink_metadata(path) {
                Err(e) => e.kind() != ErrorKind::NotFound,
                // A list that cannot be read is not proof that the app has gone.
                Ok(_) => identifier(path, &*self.read).is_none_or(|id| app.how == How::Bundle(id)),
            }
        }

        fn unchanged(&self, app: &InstalledApp) -> bool {
            let path = Path::new(&app.key);
            // Finder would follow a link, and trash what it points to.
            fs::symlink_metadata(path).is_ok_and(|m| m.is_dir())
                && identifier(path, &*self.read).is_some_and(|id| app.how == How::Bundle(id))
        }
    }

    fn info(bundle: &Path) -> PathBuf {
        bundle.join("Contents").join("Info.plist")
    }

    fn identifier(bundle: &Path, read: &ReadPlist) -> Option<String> {
        strings(&read(&info(bundle))?).remove("CFBundleIdentifier").filter(|id| !id.is_empty())
    }

    /// The apps in these folders and one level of folders inside them, and what
    /// could not be read. Links are not followed. Apple's own apps and drabscan
    /// are left out.
    pub fn list(
        folders: &[PathBuf],
        read: &ReadPlist,
        own: Option<&Path>,
    ) -> (Vec<InstalledApp>, Vec<String>) {
        let own = own.and_then(|path| fs::canonicalize(path).ok());
        let mut apps = Vec::new();
        let mut problems = Vec::new();
        for folder in folders {
            look(folder, true, read, own.as_deref(), &mut apps, &mut problems);
        }
        (apps, problems)
    }

    fn look(
        folder: &Path,
        deeper: bool,
        read: &ReadPlist,
        own: Option<&Path>,
        apps: &mut Vec<InstalledApp>,
        problems: &mut Vec<String>,
    ) {
        let entries = match fs::read_dir(folder) {
            Ok(entries) => entries,
            // Many people have no Applications folder of their own.
            Err(e) if e.kind() == ErrorKind::NotFound => return,
            Err(e) => {
                problems.push(format!("{} could not be read: {e}", folder.display()));
                return;
            }
        };
        for entry in entries.filter_map(Result::ok) {
            // The type of the entry itself, so a link is neither file nor folder.
            if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
                continue;
            }
            let path = entry.path();
            let is_app = path.extension().is_some_and(|e| e.eq_ignore_ascii_case("app"));
            if !is_app {
                if deeper {
                    look(&path, false, read, own, apps, problems);
                }
                continue;
            }
            let stem = path.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let mine = own.is_some_and(|own| {
                fs::canonicalize(&path).is_ok_and(|bundle| own.starts_with(bundle))
            });
            // With no list there is no telling what it is, so it is not offered.
            if mine || stem.eq_ignore_ascii_case("drabscan") || !info(&path).is_file() {
                continue;
            }
            let mut told = read(&info(&path)).map(|text| strings(&text)).unwrap_or_default();
            let mut take = |key: &str| told.remove(key).filter(|value| !value.is_empty());
            let Some(id) = take("CFBundleIdentifier") else {
                problems.push(format!("{} could not be read", path.display()));
                continue;
            };
            let lower = id.to_ascii_lowercase();
            if lower.starts_with("com.apple.") || lower.split('.').any(|part| part == "drabscan") {
                continue;
            }
            // The path is how it is found again, so it must survive being text.
            let Some(key) = path.to_str() else { continue };
            apps.push(InstalledApp {
                key: key.into(),
                // The system reads the icon out of the bundle.
                icon: key.into(),
                name: take("CFBundleDisplayName").or_else(|| take("CFBundleName")).unwrap_or(stem),
                version: take("CFBundleShortVersionString")
                    .or_else(|| take("CFBundleVersion"))
                    .unwrap_or_default(),
                publisher: String::new(),
                size: size_of(&path),
                installed: String::new(),
                how: How::Bundle(id),
            });
        }
    }

    /// The lengths of the files in a bundle, following no links.
    fn size_of(bundle: &Path) -> Option<u64> {
        let mut folders = vec![bundle.to_path_buf()];
        let (mut total, mut files) = (0, 0);
        while let Some(folder) = folders.pop() {
            for entry in fs::read_dir(folder).ok()? {
                let entry = entry.ok()?;
                let kind = entry.file_type().ok()?;
                if kind.is_dir() {
                    folders.push(entry.path());
                } else if kind.is_file() {
                    total += entry.metadata().ok()?.len();
                    files += 1;
                    if files > MOST_FILES {
                        return None;
                    }
                }
            }
        }
        Some(total)
    }

    /// The text values of the outermost dictionary of an XML property list.
    fn strings(xml: &str) -> HashMap<String, String> {
        let mut found = HashMap::new();
        let mut depth = 0;
        let mut key = None;
        let mut rest = xml;
        while let Some((_, after)) = rest.split_once('<') {
            let Some((tag, after)) = after.split_once('>') else { break };
            rest = after;
            let text = || decode(after.split_once('<').map_or(after, |(text, _)| text));
            match tag {
                "dict" | "array" => depth += 1,
                "/dict" | "/array" => depth -= 1,
                "key" if depth == 1 => key = Some(text()),
                "string" if depth == 1 => {
                    if let Some(key) = key.take() {
                        found.insert(key, text());
                    }
                }
                // Another kind of value uses up the key.
                "/key" | "/string" => {}
                _ => key = None,
            }
        }
        found
    }

    fn decode(text: &str) -> String {
        let mut out = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once('&') {
            out.push_str(before);
            let known = after.split_once(';').and_then(|(name, more)| {
                let letter = match name {
                    "amp" => '&',
                    "lt" => '<',
                    "gt" => '>',
                    "quot" => '"',
                    "apos" => '\'',
                    _ => {
                        let number = name.strip_prefix('#')?;
                        let code = match number.strip_prefix('x') {
                            Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                            None => number.parse().ok()?,
                        };
                        char::from_u32(code)?
                    }
                };
                Some((letter, more))
            });
            let (letter, more) = known.unwrap_or(('&', after));
            out.push(letter);
            rest = more;
        }
        out + rest
    }

    /// What `osascript` is given. The path is an argument of the script and is
    /// never part of its text.
    pub fn trash_args(bundle: &Path) -> Vec<OsString> {
        let script = [
            "on run argv",
            "set target to POSIX file (item 1 of argv) as alias",
            "tell application \"Finder\" to delete target",
            "end run",
        ];
        let mut args: Vec<OsString> =
            script.iter().flat_map(|line| ["-e".into(), OsString::from(line)]).collect();
        args.push(bundle.into());
        args
    }

    /// Why Finder did not move it, from what `osascript` said.
    pub fn trash_error(said: &str) -> String {
        if said.contains("-1743") {
            "drabscan may not ask Finder. Allow it in System Settings, Privacy & Security, \
             Automation"
                .into()
        } else if said.contains("-128") {
            "it was cancelled".into()
        } else {
            let why = said.lines().next().unwrap_or("it would not say why");
            format!("Finder could not move it to the Trash: {why}")
        }
    }
}

#[cfg(target_os = "macos")]
pub use macos::System;

/// The thin part that only a Mac can run.
#[cfg(target_os = "macos")]
mod macos {
    use super::mac::{Bundles, trash_args, trash_error};
    use super::{Apps, InstalledApp};
    use std::path::{Path, PathBuf};
    use std::process::Command;

    /// What this computer has installed.
    pub struct System(Bundles);

    impl Default for System {
        fn default() -> System {
            let mut folders = vec![PathBuf::from("/Applications")];
            let home = std::env::var_os("HOME").map(PathBuf::from);
            folders.extend(home.filter(|h| h.is_absolute()).map(|h| h.join("Applications")));
            System(Bundles {
                folders,
                read: Box::new(plutil),
                trash: Box::new(finder),
                own: std::env::current_exe().ok(),
            })
        }
    }

    /// Turns a property list, binary or not, into XML.
    fn plutil(plist: &Path) -> Option<String> {
        let output = Command::new("/usr/bin/plutil")
            .args(["-convert", "xml1", "-o", "-", "--"])
            .arg(plist)
            .output()
            .ok()?;
        output.status.success().then(|| String::from_utf8_lossy(&output.stdout).into_owned())
    }

    fn finder(bundle: &Path) -> Result<(), String> {
        let output = Command::new("/usr/bin/osascript")
            .args(trash_args(bundle))
            .output()
            .map_err(|e| format!("Finder could not be asked: {e}"))?;
        if output.status.success() {
            Ok(())
        } else {
            Err(trash_error(&String::from_utf8_lossy(&output.stderr)))
        }
    }

    impl Apps for System {
        fn list(&self) -> (Vec<InstalledApp>, Vec<String>) {
            self.0.list()
        }

        fn uninstall(&self, app: &InstalledApp) -> Result<(), String> {
            self.0.uninstall(app)
        }

        fn present(&self, app: &InstalledApp) -> bool {
            self.0.present(app)
        }

        fn unchanged(&self, app: &InstalledApp) -> bool {
            self.0.unchanged(app)
        }
    }
}

/// Uninstalling is only done on Windows and macOS for now.
#[cfg(not(any(windows, target_os = "macos")))]
#[derive(Default)]
pub struct System {}

#[cfg(not(any(windows, target_os = "macos")))]
impl Apps for System {
    fn list(&self) -> (Vec<InstalledApp>, Vec<String>) {
        let why = "Listing and uninstalling apps works on Windows and macOS only for now.";
        (Vec::new(), vec![why.into()])
    }

    fn uninstall(&self, _: &InstalledApp) -> Result<(), String> {
        Err("this works on Windows and macOS only for now".into())
    }

    fn present(&self, _: &InstalledApp) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::split;

    #[test]
    fn uninstall_commands_are_taken_apart() {
        let expected = |p: &str, r: &str| (p.to_string(), r.to_string());
        assert_eq!(split(r#""C:\A b\un.exe" /S"#), expected(r"C:\A b\un.exe", "/S"));
        assert_eq!(
            split(r"C:\Program Files\un.exe /S"),
            expected(r"C:\Program Files\un.exe", "/S")
        );
        assert_eq!(split(r"C:\a.exerun\un.EXE"), expected(r"C:\a.exerun\un.EXE", ""));
        assert_eq!(split("rundll32 dfshim.dll,x"), expected("rundll32", "dfshim.dll,x"));
        let batch = r"C:\Program Files\Foo\uninstall.cmd";
        assert_eq!(split(&format!("{batch} /S")), expected(batch, "/S"));
        // Cut at the first space, this would run some other program.
        let odd = r"C:\Program Files\Foo\remove me";
        assert_eq!(split(odd), expected(odd, ""));
        for whole in ["C:/Program Files/Foo/remove me", r"\\srv\My Tools\remove"] {
            assert_eq!(split(whole), expected(whole, ""));
        }
    }
}
