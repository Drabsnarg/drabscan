//! Shows a file or folder in the system's own file manager. A file is shown in
//! its folder and not opened, so nothing can be run by accident. The one that is
//! opened is a film or sound the person chose to play, in their usual player.

use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;

/// A stored path as the system takes it, if it can be written that way.
pub fn system_path(path: &[u8]) -> Option<PathBuf> {
    drabscan::volumes::stored_path(path)
}

/// The program and its arguments, which on Windows are one ready-made string.
pub fn command(path: &Path, folder: bool) -> Command {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // Explorer reads its own command line, and wants the quotes inside.
        // A Windows name cannot contain a quote, so none can end them early.
        let mut argument = std::ffi::OsString::from(if folder { "\"" } else { "/select,\"" });
        argument.push(path);
        argument.push("\"");
        let mut command = Command::new("explorer.exe");
        command.raw_arg(argument);
        command
    }
    #[cfg(target_os = "macos")]
    {
        let mut command = Command::new("open");
        // `-R` shows an item without opening it. A folder that is an app
        // bundle must not be opened either, so only real folders are.
        if !folder || path.extension().is_some() {
            command.arg("-R");
        }
        command.arg("--").arg(path);
        command
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let mut command = Command::new("xdg-open");
        // No common way to select a file, so its folder is opened.
        let target = if folder { path } else { path.parent().unwrap_or(path) };
        command.arg(target);
        command
    }
}

/// Opens a page of drabscan's own in the browser.
pub fn web_page(address: &str) -> io::Result<()> {
    start(browser(address))
}

fn browser(address: &str) -> Command {
    let program = if cfg!(windows) {
        "explorer.exe"
    } else if cfg!(target_os = "macos") {
        "open"
    } else {
        "xdg-open"
    };
    let mut command = Command::new(program);
    command.arg(address);
    command
}

pub fn reveal(path: &[u8], folder: bool) -> io::Result<()> {
    let path = system_path(path)
        .ok_or_else(|| io::Error::other("this name cannot be passed to the file manager"))?;
    // Explorer given a file that has since become something else would open it.
    let folder = folder && path.is_dir();
    start(command(&path, folder))
}

/// Endings that mean a film or a sound on every system. `.ts` is left out, as it
/// is also a kind of program, and so is anything that could be one.
const PLAYED: &str = "3g2 3gp aac ac3 aif aiff asf avi bwf caf dv f4v flac flv m2ts m2v m4a m4v \
    mka mkv mov mp2 mp3 mp4 mpeg mpg mts mxf oga ogg ogv opus vob w64 wav webm wma wmv";

/// Whether a file may be handed to the usual player, judged by its name.
pub fn has_player(path: &Path) -> bool {
    let ending = path.extension().and_then(|e| e.to_str()).map(str::to_ascii_lowercase);
    ending.is_some_and(|ending| PLAYED.split_whitespace().any(|known| known == ending))
}

/// Opens a film or sound in the player the person usually uses.
pub fn in_player(path: &Path) -> io::Result<()> {
    // A link could lead to anything, so only a real file will do.
    if !has_player(path) || !std::fs::symlink_metadata(path)?.is_file() {
        return Err(io::Error::other("it is not a film or sound file"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::ffi::OsStrExt;
        use windows::Win32::UI::Shell::ShellExecuteW;
        use windows::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;
        use windows::core::{PCWSTR, w};
        let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: the name ends in zero and outlives the call.
        let answer = unsafe {
            let name = PCWSTR(name.as_ptr());
            ShellExecuteW(None, w!("open"), name, PCWSTR::null(), PCWSTR::null(), SW_SHOWNORMAL)
        };
        // Up to 32 is an error, says Windows. 31 is that no program is set for it.
        match answer.0 as isize {
            33.. => Ok(()),
            31 => Err(io::Error::other("Windows has no player set for this type of file")),
            code => Err(io::Error::other(format!("Windows said no, with code {code}"))),
        }
    }
    #[cfg(not(windows))]
    start(player(path))
}

#[cfg(not(windows))]
fn player(path: &Path) -> Command {
    let mac = cfg!(target_os = "macos");
    let mut command = Command::new(if mac { "open" } else { "xdg-open" });
    if mac {
        command.arg("--");
    }
    command.arg(path);
    command
}

fn start(mut command: Command) -> io::Result<()> {
    let mut child = command.spawn()?;
    // Collects the finished program, so that none are left behind.
    std::thread::spawn(move || child.wait());
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(command: &Command) -> String {
        let args: Vec<_> = command.get_args().map(|a| a.to_string_lossy()).collect();
        format!("{} {}", command.get_program().to_string_lossy(), args.join(" "))
    }

    #[test]
    fn a_page_goes_to_the_browser_as_it_is() {
        let page = "https://github.com/Drabsnarg/drabscan/releases/tag/v1.2.0";
        let browser = browser(page);
        assert_eq!(browser.get_args().collect::<Vec<_>>(), [page]);
    }

    #[test]
    fn only_a_real_film_is_handed_to_the_player() {
        let keep = tempfile::tempdir().unwrap();
        for name in ["run.exe", "run.sh", "a.mov.lnk", "page.html", "code.ts", "mov"] {
            let file = keep.path().join(name);
            std::fs::write(&file, "").unwrap();
            assert!(in_player(&file).is_err(), "{name}");
        }
        // A folder can be called anything, and on a Mac it can be a program.
        let folder = keep.path().join("folder.mov");
        std::fs::create_dir(&folder).unwrap();
        assert!(in_player(&folder).is_err());
        assert!(in_player(&keep.path().join("missing.mov")).is_err());
        assert!(has_player(Path::new("A001.MXF")));
    }

    #[cfg(not(windows))]
    #[test]
    fn the_player_is_given_the_file_itself() {
        let given = words(&player(Path::new("/a/x y.mov")));
        let wanted =
            if cfg!(target_os = "macos") { "open -- /a/x y.mov" } else { "xdg-open /a/x y.mov" };
        assert_eq!(given, wanted);
    }

    #[cfg(windows)]
    #[test]
    fn explorer_selects_a_file_and_opens_a_folder() {
        let file = command(Path::new(r"D:\a, b\x.exe"), false);
        assert_eq!(words(&file), r#"explorer.exe /select,"D:\a, b\x.exe""#);
        let folder = command(Path::new(r"D:\a b"), true);
        assert_eq!(words(&folder), r#"explorer.exe "D:\a b""#);
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn finder_reveals_a_file_and_an_app() {
        assert_eq!(words(&command(Path::new("/a/x.sh"), false)), "open -R -- /a/x.sh");
        assert_eq!(words(&command(Path::new("/a/x.app"), true)), "open -R -- /a/x.app");
        assert_eq!(words(&command(Path::new("/a/b"), true)), "open -- /a/b");
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn a_file_is_never_handed_to_the_opener() {
        assert_eq!(words(&command(Path::new("/a/x.sh"), false)), "xdg-open /a");
        assert_eq!(words(&command(Path::new("/a/b"), true)), "xdg-open /a/b");
    }
}
