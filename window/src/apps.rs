//! The programs installed on this computer, and their own uninstallers.
//! Nothing here deletes an app's files: it only starts what the app registered.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{RecvTimeoutError, channel};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstalledApp {
    /// Tells two apps apart. The registry key, or the Store package's full name.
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
    /// Nothing was registered.
    None,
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
    let command = command.trim();
    if let Some(rest) = command.strip_prefix('"') {
        let (program, more) = rest.split_once('"').unwrap_or((rest, ""));
        return (program.into(), more.trim().into());
    }
    let lower = command.to_ascii_lowercase();
    let ends_a_word = |end: &usize| lower[*end..].chars().next().is_none_or(char::is_whitespace);
    let program = [".exe", ".cmd", ".bat", ".com"]
        .iter()
        .flat_map(|kind| lower.match_indices(kind).map(|(at, _)| at + 4))
        .filter(ends_a_word)
        .min();
    // A full path with no such ending is taken whole. It may fail, but it
    // cannot run a different program named by its first word.
    let full_path = lower.get(1..3) == Some(":\\");
    let space = command.find(char::is_whitespace).filter(|_| !full_path);
    let end = program.or(space).unwrap_or(command.len());
    (command[..end].into(), command[end..].trim().into())
}

/// The log of what batches did, beside the saved scans.
pub fn log_file(folder: PathBuf) -> PathBuf {
    folder.join("uninstall.log")
}

#[cfg(windows)]
pub use windows::System;

#[cfg(windows)]
mod windows {
    use super::{Apps, How, InstalledApp, split};
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    use windows_sys::Win32::Foundation::CloseHandle;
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
        let output = Command::new("powershell.exe")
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
                How::Msi(code) => run_and_wait("msiexec.exe", &format!("/x{code}")),
                How::Command(command) => {
                    let (program, rest) = split(&expand(command));
                    run_and_wait(&program, &rest)
                }
                How::Store(full) => {
                    let full = package(full)?;
                    powershell(&format!("Remove-AppxPackage -Package '{full}'")).map(|_| ())
                }
                How::None => Err("it registered no uninstaller".into()),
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

/// Uninstalling is only done on Windows for now.
#[cfg(not(windows))]
#[derive(Default)]
pub struct System;

#[cfg(not(windows))]
impl Apps for System {
    fn list(&self) -> (Vec<InstalledApp>, Vec<String>) {
        (Vec::new(), vec!["Listing and uninstalling apps works on Windows only for now.".into()])
    }

    fn uninstall(&self, _: &InstalledApp) -> Result<(), String> {
        Err("this works on Windows only for now".into())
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
    }
}
