//! Looks for a newer drabscan. It asks GitHub which release is the newest, and
//! offers to show that release's page. It downloads and installs nothing: the
//! downloads are not signed, so nothing here could tell a good one from a bad.

use crate::open;
use drabscan::text::printable;
use std::fmt;
use std::process::Command;

const RELEASES: &str = "https://github.com/Drabsnarg/drabscan/releases";

/// A released version, such as 1.2.0.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(pub u32, pub u32, pub u32);

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}.{}.{}", self.0, self.1, self.2)
    }
}

impl Version {
    pub fn read(words: &str) -> Option<Version> {
        let mut parts = words.split('.').map(|part| {
            // `parse` alone would take a plus sign too.
            let digits = part.bytes().all(|b| b.is_ascii_digit());
            part.parse().ok().filter(|_| digits)
        });
        let version = Version(parts.next()??, parts.next()??, parts.next()??);
        parts.next().is_none().then_some(version)
    }

    /// The one that is running.
    pub fn here() -> Version {
        Version::read(env!("CARGO_PKG_VERSION")).expect("the version in Cargo.toml is plain")
    }

    /// The page its downloads are on.
    pub fn page(self) -> String {
        format!("{RELEASES}/tag/v{self}")
    }
}

/// Where releases are, so that tests can go without the internet.
pub trait Releases: Send + Sync {
    /// The newest full release, or why that is not known.
    fn newest(&self) -> Result<Version, String>;
    /// Opens the page of a release in the browser.
    fn show(&self, version: Version) -> std::io::Result<()>;
}

pub struct GitHub;

impl Releases for GitHub {
    fn newest(&self) -> Result<Version, String> {
        let output = question().output().map_err(|e| match e.kind() {
            std::io::ErrorKind::NotFound => "this needs curl, which is not installed".into(),
            _ => format!("curl could not be started: {e}"),
        })?;
        if output.status.success() {
            return answer(&String::from_utf8_lossy(&output.stdout));
        }
        let said = String::from_utf8_lossy(&output.stderr);
        let said = said.lines().next().unwrap_or("curl did not say why");
        Err(printable(said.trim_start_matches("curl: ").as_bytes()))
    }

    fn show(&self, version: Version) -> std::io::Result<()> {
        // The address is made here from three numbers, never taken from an answer.
        open::web_page(&version.page())
    }
}

/// Asks where the newest release is, with the curl that Windows and macOS come
/// with. GitHub answers with the address of that release, so nothing is
/// fetched, and the question holds nothing about this computer or its files.
fn question() -> Command {
    #[cfg(windows)]
    let mut command = {
        use std::os::windows::process::CommandExt;
        let mut command = Command::new(crate::apps::windows_program("curl.exe"));
        // No terminal flashes up.
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
        command
    };
    #[cfg(target_os = "macos")]
    let mut command = Command::new("/usr/bin/curl");
    #[cfg(not(any(windows, target_os = "macos")))]
    let mut command = Command::new("curl");
    command
        // Without the person's own curl settings. This has to come first.
        .arg("--disable")
        .args(["--silent", "--show-error", "--head"])
        .args(["--proto", "=https", "--max-time", "15", "--user-agent", "drabscan"])
        .args(["--output", if cfg!(windows) { "NUL" } else { "/dev/null" }])
        .args(["--write-out", "%{http_code} %{redirect_url}"])
        .arg(format!("{RELEASES}/latest"));
    command
}

/// Reads the status and the address that GitHub pointed to.
fn answer(said: &str) -> Result<Version, String> {
    let (status, address) = said.trim().split_once(' ').unwrap_or((said.trim(), ""));
    let version = address
        .strip_prefix(RELEASES)
        .and_then(|rest| rest.strip_prefix("/tag/v"))
        .and_then(Version::read);
    version
        .ok_or_else(|| format!("GitHub gave no version (status {})", printable(status.as_bytes())))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_release_number_is_a_version() {
        assert_eq!(Version::read("1.2.0"), Some(Version(1, 2, 0)));
        assert_eq!(Version::read("10.0.13"), Some(Version(10, 0, 13)));
        for wrong in ["", "1.2", "1.2.3.4", "1.2.x", "1.2.0-beta", "+1.2.0", "1.2.0&calc", "1..0"] {
            assert_eq!(Version::read(wrong), None, "{wrong}");
        }
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(Version(1, 10, 0) > Version(1, 9, 9));
        assert!(Version(2, 0, 0) > Version(1, 99, 99));
        assert_eq!(Version::here().to_string(), env!("CARGO_PKG_VERSION"));
    }

    #[test]
    fn the_newest_is_read_from_where_github_points() {
        let to = |url: &str| answer(&format!("302 {url}"));
        assert_eq!(to(&format!("{RELEASES}/tag/v1.2.0")), Ok(Version(1, 2, 0)));
        assert_eq!(to(&Version(3, 4, 5).page()), Ok(Version(3, 4, 5)));
        // Anywhere else, or anything but a version there, is not an answer.
        for wrong in [
            "https://example.com/Drabsnarg/drabscan/releases/tag/v9.0.0",
            "http://github.com/Drabsnarg/drabscan/releases/tag/v9.0.0",
            "https://github.com/Drabsnarg/drabscan/releases/tag/nightly",
            "https://github.com/Drabsnarg/drabscan/releases/tag/v9.0.0/../../x",
            "https://github.com/Drabsnarg/drabscan/releases",
            "",
        ] {
            assert!(to(wrong).is_err(), "{wrong}");
        }
        assert!(answer("").is_err());
        assert!(answer("429 ").unwrap_err().contains("429"));
    }

    /// The whole of what is sent. A change to it is a change to what the README
    /// promises.
    #[test]
    fn the_question_says_nothing_about_the_computer() {
        let question = question();
        let args: Vec<_> = question.get_args().map(|a| a.to_str().unwrap()).collect();
        // First, or the person's own curl settings are read.
        assert_eq!(args[0], "--disable");
        assert_eq!(args.last(), Some(&"https://github.com/Drabsnarg/drabscan/releases/latest"));
        let after = |name: &str| args[args.iter().position(|a| *a == name).unwrap() + 1];
        assert_eq!(after("--user-agent"), "drabscan");
        assert_eq!(after("--proto"), "=https");
        assert!(args.contains(&"--head"));
        assert!(args.contains(&"--max-time"));
        for more in ["--location", "--data", "--header", "--cookie", "--insecure"] {
            assert!(!args.contains(&more), "{more}");
        }
        // By its full path wherever the system always has it in one place.
        #[cfg(any(windows, target_os = "macos"))]
        assert!(std::path::Path::new(question.get_program()).is_absolute());
    }

    /// Asks the real GitHub: `cargo test -p drabscan-window -- --ignored github`
    #[test]
    #[ignore]
    fn github_answers() {
        assert!(GitHub.newest().unwrap() >= Version(1, 1, 0));
    }
}
