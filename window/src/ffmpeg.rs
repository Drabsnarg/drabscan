//! Finds FFmpeg where the person installed it, and starts it in a way that is
//! safe for a file nobody vouches for. drabscan does not come with FFmpeg: it is
//! a separate program, started as one, and only for a file the person chose.

use drabscan::volumes::Volumes;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Where people get FFmpeg.
pub const PAGE: &str = "https://ffmpeg.org/download.html";

/// The only kinds of file FFmpeg may take one for, by its own names for them.
/// Playlists and scripts are not among them, since those name other files.
const FORMATS: &str = "aac,ac3,aiff,asf,avi,caf,dv,flac,flv,m4v,matroska,mov,mp3,mpeg,mpegts,\
    mpegvideo,mxf,ogg,w64,wav";

/// The two programs of FFmpeg that drabscan uses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ffmpeg {
    ffmpeg: PathBuf,
    ffprobe: PathBuf,
}

impl Ffmpeg {
    /// Looks through the folders the system looks for programs in. A folder on a
    /// network drive is passed over, as nobody clicked it, and so is a link to one.
    pub fn find() -> Option<Ffmpeg> {
        let volumes = Volumes::current().ok()?;
        let path = std::env::var_os("PATH").unwrap_or_default();
        let folders = std::env::split_paths(&path).chain(usual_places());
        Ffmpeg::among(folders.filter(|f| f.is_absolute()), |path| !volumes.leads_to_network(path))
    }

    /// The first folder that has both programs, among what `near` lets be read.
    fn among(
        folders: impl Iterator<Item = PathBuf>,
        near: impl Fn(&Path) -> bool,
    ) -> Option<Ffmpeg> {
        let fits = |program: &Path| near(program) && is_program(program);
        let end = std::env::consts::EXE_SUFFIX;
        folders
            .map(|folder| Ffmpeg {
                ffmpeg: folder.join(format!("ffmpeg{end}")),
                ffprobe: folder.join(format!("ffprobe{end}")),
            })
            .find(|found| fits(&found.ffmpeg) && fits(&found.ffprobe))
    }

    /// `ffmpeg`, reading `file` and no other. The arguments in `before` are about
    /// how it is read. What to make of it is for the caller to add.
    pub fn ffmpeg(&self, before: &[&str], file: &Path) -> Command {
        let mut command = quiet(&self.ffmpeg);
        command.arg("-nostdin").args(before);
        reading(&mut command, file);
        command
    }

    /// `ffprobe`, reading `file` and no other.
    pub fn ffprobe(&self, questions: &[&str], file: &Path) -> Command {
        let mut command = quiet(&self.ffprobe);
        command.args(questions);
        reading(&mut command, file);
        command
    }
}

/// Whether the system would start this file.
fn is_program(path: &Path) -> bool {
    let Ok(about) = std::fs::metadata(path) else { return false };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        about.is_file() && about.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    about.is_file()
}

/// Folders that a program opened from an icon may not be told about.
fn usual_places() -> Vec<PathBuf> {
    if cfg!(target_os = "macos") {
        ["/opt/homebrew/bin", "/usr/local/bin", "/opt/local/bin"].map(PathBuf::from).into()
    } else if cfg!(windows) {
        // Where winget puts it, which the PATH has only after signing in again.
        let local = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
        local.map(|l| l.join("Microsoft").join("WinGet").join("Links")).into_iter().collect()
    } else {
        Vec::new()
    }
}

fn quiet(program: &Path) -> Command {
    let mut command = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // No terminal flashes up.
        command.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    command.args(["-hide_banner", "-loglevel", "error"]);
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    command
}

fn reading(command: &mut Command, file: &Path) {
    // `file:` keeps a name with a colon or a dash in it from meaning anything else.
    let mut name = OsString::from("file:");
    name.push(file);
    command.args(["-protocol_whitelist", "file", "-format_whitelist", FORMATS, "-i"]).arg(name);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_counts_only_with_both_programs() {
        let keep = tempfile::tempdir().unwrap();
        let end = std::env::consts::EXE_SUFFIX;
        let (half, whole) = (keep.path().join("half"), keep.path().join("whole"));
        for (folder, program) in [(&half, "ffmpeg"), (&whole, "ffmpeg"), (&whole, "ffprobe")] {
            std::fs::create_dir_all(folder).unwrap();
            make(&folder.join(format!("{program}{end}")));
        }
        let found = Ffmpeg::among([half.clone(), whole.clone()].into_iter(), |_| true).unwrap();
        assert_eq!(found.ffmpeg.parent().unwrap(), whole);
        assert_eq!(Ffmpeg::among([half].into_iter(), |_| true), None);
        // As when one of them is a link to a network drive.
        let near = |path: &Path| !path.ends_with(format!("ffprobe{end}"));
        assert_eq!(Ffmpeg::among([whole].into_iter(), near), None);
    }

    /// An empty file that counts as a program.
    fn make(path: &Path) {
        std::fs::write(path, "").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755)).unwrap();
        }
    }

    #[cfg(unix)]
    #[test]
    fn a_file_that_cannot_be_started_does_not_hide_one_that_can() {
        let keep = tempfile::tempdir().unwrap();
        let (bad, good) = (keep.path().join("bad"), keep.path().join("good"));
        for folder in [&bad, &good] {
            std::fs::create_dir(folder).unwrap();
        }
        for program in ["ffmpeg", "ffprobe"] {
            std::fs::write(bad.join(program), "").unwrap();
            make(&good.join(program));
        }
        let found = Ffmpeg::among([bad, good.clone()].into_iter(), |_| true).unwrap();
        assert_eq!(found.ffmpeg.parent().unwrap(), good);
    }

    #[test]
    fn a_file_name_is_never_taken_for_an_option_or_an_address() {
        let tools = Ffmpeg { ffmpeg: "ffmpeg".into(), ffprobe: "ffprobe".into() };
        let command = tools.ffmpeg(&["-ss", "1"], Path::new("-y http:a.mov"));
        let args: Vec<_> = command.get_args().map(|a| a.to_str().unwrap()).collect();
        assert_eq!(args.last(), Some(&"file:-y http:a.mov"));
        let at = |what| args.iter().position(|a| *a == what).unwrap();
        assert!(at("-protocol_whitelist") < at("-i") && at("-ss") < at("-i"));
        assert_eq!(args[at("-protocol_whitelist") + 1], "file");
    }
}
