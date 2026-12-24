//! Shows a file or folder in the system's own file manager. A file is only ever
//! shown in its folder, never opened, so nothing can be run by accident.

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
