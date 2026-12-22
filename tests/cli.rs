//! The program as people run it.

use std::fs;
use std::path::Path;
use std::process::{Command, Output};

struct Setup {
    keep: tempfile::TempDir,
}

impl Setup {
    fn new() -> Setup {
        Setup { keep: tempfile::tempdir().unwrap() }
    }

    fn media(&self) -> std::path::PathBuf {
        self.keep.path().join("media")
    }

    fn sample(&self, to: &str, sample: &str) {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(sample);
        self.write(to, &fs::read(from).unwrap());
    }

    fn write(&self, to: &str, bytes: &[u8]) {
        let to = self.media().join(to);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::write(to, bytes).unwrap();
    }

    fn run(&self, args: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_drabscan"))
            .args(args)
            .env("DRABSCAN_DATA", self.keep.path().join("data"))
            .current_dir(self.keep.path())
            .output()
            .unwrap()
    }

    fn ok(&self, args: &[&str]) -> String {
        let out = self.run(args);
        assert!(out.status.success(), "{args:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8(out.stdout).unwrap()
    }
}

fn scanned() -> Setup {
    let s = Setup::new();
    s.sample("Harbor Film/a.mov", "prores_hq.mov");
    s.sample("Night Market/b.mp4", "h264.mp4");
    s.write("notes.txt", &[1; 50]);
    let out = s.ok(&["scan", "media"]);
    assert!(out.contains("3 files"), "{out}");
    s
}

#[test]
fn scan_then_report_shows_all_three_breakdowns() {
    let s = scanned();
    let out = s.ok(&["report"]);
    for part in
        ["By codec", "By project", "By age", "ProRes 422 HQ", "H.264", "Harbor Film", "Other"]
    {
        assert!(out.contains(part), "{part} is missing from:\n{out}");
    }
    let one = s.ok(&["report", "--by", "codec"]);
    assert!(one.contains("ProRes 422 HQ") && !one.contains("By project"), "{one}");
}

#[test]
fn a_short_list_still_adds_up_and_keeps_the_other_row() {
    let s = scanned();
    s.sample("Orbit/c.mp4", "hevc.mp4");
    s.ok(&["scan", "media"]);
    let out = s.ok(&["report", "--by", "codec", "--limit", "1"]);
    assert!(out.contains("2 more rows") && out.contains("Other: not media"), "{out}");
    assert!(!out.lines().any(|l| l.ends_with(' ')), "no trailing spaces: {out:?}");
}

#[test]
fn a_report_works_after_the_folder_is_gone() {
    let s = scanned();
    fs::remove_dir_all(s.media()).unwrap();
    assert!(s.ok(&["report", "media"]).contains("Harbor Film"));
    assert!(s.ok(&["report", "media/Harbor Film"]).contains("ProRes 422 HQ"));
}

#[test]
fn a_second_scan_says_how_few_files_it_opened() {
    let s = scanned();
    let out = s.ok(&["scan", "media"]);
    assert!(out.contains("Opened 0 media files to read"), "{out}");
    assert!(out.contains("2 unchanged"), "{out}");
}

#[test]
fn find_prints_paths() {
    let s = scanned();
    let out = s.ok(&["find", "harbor"]);
    assert!(out.contains("Harbor Film"), "{out}");
    assert!(s.ok(&["find", "no such name"]).contains("Nothing"));
}

#[test]
fn archive_leaves_recent_projects_alone_and_says_so() {
    let s = scanned();
    let out = s.ok(&["archive", "1KB"]);
    assert!(out.contains("Not enough"), "{out}");
    let out = s.ok(&["archive", "1KB", "--idle", "0d"]);
    assert!(out.contains("Harbor Film") || out.contains("Night Market"), "{out}");
}

#[test]
fn nothing_is_scanned_until_a_folder_is_picked() {
    let s = Setup::new();
    let out = s.run(&["scan"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(String::from_utf8_lossy(&out.stderr).contains("Pick"), "{out:?}");
    assert!(!s.keep.path().join("data").exists());
    let listed = s.ok(&["drives"]);
    assert!(listed.contains("not scanned"), "{listed}");
    assert!(!s.keep.path().join("data").exists());
}

#[test]
fn a_report_before_any_scan_says_what_to_do() {
    let s = Setup::new();
    let out = s.run(&["report"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&out.stderr).contains("drabscan scan"));
}

#[test]
fn a_folder_that_was_never_scanned_is_not_reported_as_empty() {
    let s = scanned();
    fs::create_dir(s.keep.path().join("elsewhere")).unwrap();
    let out = s.run(&["report", "elsewhere"]);
    assert_eq!(out.status.code(), Some(1));
    assert!(out.stdout.is_empty());
}

#[test]
fn a_damaged_index_does_not_block_a_new_scan() {
    let s = scanned();
    for entry in fs::read_dir(s.keep.path().join("data")).unwrap() {
        fs::write(entry.unwrap().path(), b"nonsense").unwrap();
    }
    assert_eq!(s.run(&["report"]).status.code(), Some(1));
    assert!(s.ok(&["scan", "media"]).contains("3 files"));
    assert!(s.ok(&["report"]).contains("Harbor Film"));
}

#[test]
fn scans_of_a_folder_and_its_parent_do_not_count_twice() {
    let s = scanned();
    let once = s.ok(&["report", "--by", "codec"]);
    s.ok(&["scan", "media/Harbor Film"]);
    let twice = s.ok(&["report", "--by", "codec"]);
    let total = |text: &str| text.lines().find(|l| l.contains("Total")).unwrap().to_string();
    assert_eq!(total(&once), total(&twice));
}

#[cfg(unix)]
#[test]
fn a_closed_pipe_is_not_an_error() {
    use std::process::Stdio;
    let s = Setup::new();
    for n in 0..5000 {
        s.write(&format!("file {n}"), b"");
    }
    s.ok(&["scan", "media"]);
    let mut child = Command::new(env!("CARGO_BIN_EXE_drabscan"))
        .args(["find", "file", "--limit", "5000"])
        .env("DRABSCAN_DATA", s.keep.path().join("data"))
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let out = child.wait_with_output().unwrap();
    assert!(out.status.success(), "{out:?}");
    assert!(out.stderr.is_empty(), "{out:?}");
}

#[cfg(unix)]
#[test]
fn unread_lists_every_folder() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("running as root, which can read everything: nothing tested");
        return;
    }
    let s = Setup::new();
    let mode = |n: usize, mode| {
        let dir = s.media().join(format!("locked {n}"));
        fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
    };
    for n in 0..30 {
        s.write(&format!("locked {n}/x"), b"x");
        mode(n, 0o0);
    }
    let scan = s.ok(&["scan", "media"]);
    let report = s.ok(&["report"]);
    let all = s.ok(&["unread"]);
    (0..30).for_each(|n| mode(n, 0o755));
    assert!(scan.contains("30 folders") && report.contains("30 folders"), "{scan}{report}");
    for n in 0..30 {
        assert!(all.lines().any(|l| l.contains(&format!("locked {n} "))), "{n}: {all}");
    }
}
