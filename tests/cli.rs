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
fn scan_then_report_shows_all_four_breakdowns() {
    let s = scanned();
    let out = s.ok(&["report"]);
    for part in [
        "By codec",
        "By file type",
        "By project",
        "By age",
        "ProRes 422 HQ",
        "H.264",
        "Documents",
        "Harbor Film",
        "Other",
    ] {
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

fn index_file(s: &Setup) -> std::path::PathBuf {
    let mut files = fs::read_dir(s.keep.path().join("data")).unwrap().map(|e| e.unwrap().path());
    files.find(|p| p.extension().is_some_and(|e| e == "drabscan")).unwrap()
}

/// What an unmounted share looks like: its folder is there, and empty.
#[test]
fn a_folder_that_became_empty_does_not_replace_a_good_scan() {
    let s = scanned();
    fs::remove_dir_all(s.media()).unwrap();
    fs::create_dir(s.media()).unwrap();
    let out = s.run(&["scan", "media"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("--replace"), "{out:?}");
    assert!(s.ok(&["report"]).contains("Harbor Film"));
    s.ok(&["scan", "media", "--replace"]);
    assert!(!s.ok(&["report"]).contains("Harbor Film"));
}

#[test]
fn a_share_that_is_no_longer_connected_does_not_replace_a_good_scan() {
    let s = scanned();
    let file = index_file(&s);
    let mut index = drabscan::index::Index::load(&file).unwrap();
    index.network = true;
    index.save(&file).unwrap();
    fs::remove_dir_all(s.media().join("Harbor Film")).unwrap();
    let out = s.run(&["scan", "media"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("not connected"), "{out:?}");
    assert!(s.ok(&["report"]).contains("Harbor Film"));
}

#[test]
fn an_index_from_a_newer_version_is_left_alone() {
    let s = scanned();
    let file = index_file(&s);
    let mut bytes = fs::read(&file).unwrap();
    bytes[8..12].copy_from_slice(&900u32.to_le_bytes());
    fs::write(&file, &bytes).unwrap();
    let out = s.run(&["scan", "media"]);
    assert_eq!(out.status.code(), Some(1), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("newer drabscan"));
    assert_eq!(fs::read(&file).unwrap(), bytes);
}

#[test]
fn files_left_by_a_killed_scan_are_cleaned_up_and_nothing_else_is() {
    let s = scanned();
    let data = s.keep.path().join("data");
    let name = index_file(&s).file_stem().unwrap().to_str().unwrap().to_string();
    let hours = |n: u64| std::time::SystemTime::now() - std::time::Duration::from_secs(n * 3600);
    let put = |name: &str, modified| {
        let file = fs::File::create(data.join(name)).unwrap();
        file.set_modified(modified).unwrap();
    };
    put(&format!("{name}.tmp4242"), hours(2));
    // Perhaps being written right now by another scan.
    put(&format!("{name}.tmp4243"), hours(0));
    put("notes.tmp1", hours(2));
    put(&format!("{name}.tmpx"), hours(2));
    s.ok(&["scan", "media"]);
    let mut left: Vec<_> = fs::read_dir(&data)
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    left.sort();
    let mut want = [
        format!("{name}.drabscan"),
        format!("{name}.tmp4243"),
        format!("{name}.tmpx"),
        "notes.tmp1".into(),
        "drabscan.log".into(),
    ];
    want.sort();
    assert_eq!(left, want);
}

fn log(s: &Setup) -> String {
    fs::read_to_string(s.keep.path().join("data/drabscan.log")).unwrap()
}

#[test]
fn the_log_says_what_was_scanned_and_how_it_went() {
    let s = scanned();
    let text = log(&s);
    let lines: Vec<_> = text.lines().collect();
    assert_eq!(lines.len(), 2, "{text}");
    assert!(lines[0].contains("UTC  scan started: ") && lines[0].contains("media"), "{text}");
    assert!(lines[1].contains("scan finished: ") && lines[1].contains("3 files"), "{text}");
    s.ok(&["report"]);
    s.ok(&["find", "harbor"]);
    assert_eq!(log(&s), text, "only scans are logged");
}

#[test]
fn the_log_records_scans_that_fail() {
    let s = scanned();
    fs::remove_dir_all(s.media()).unwrap();
    s.run(&["scan", "media"]);
    assert!(log(&s).lines().last().unwrap().contains("scan failed: "), "{}", log(&s));
}

#[test]
fn the_log_stays_small() {
    let s = scanned();
    let data = s.keep.path().join("data");
    let filler = "an old line\n".repeat(100_000);
    fs::write(data.join("drabscan.old.log"), "the oldest").unwrap();
    fs::write(data.join("drabscan.log"), &filler).unwrap();
    s.ok(&["scan", "media"]);
    assert_eq!(fs::read_to_string(data.join("drabscan.old.log")).unwrap(), filler);
    assert_eq!(log(&s).lines().count(), 2);
}

/// A log is worth less than a scan.
#[test]
fn a_log_that_cannot_be_written_does_not_stop_a_scan() {
    let s = Setup::new();
    s.write("a.txt", b"x");
    fs::create_dir_all(s.keep.path().join("data/drabscan.log")).unwrap();
    let out = s.run(&["scan", "media"]);
    assert!(out.status.success(), "{out:?}");
    assert!(String::from_utf8_lossy(&out.stderr).contains("log"), "{out:?}");
    assert!(s.ok(&["report"]).contains("1 file"));
}

#[cfg(unix)]
#[test]
fn the_log_lists_errors_up_to_a_limit() {
    use std::os::unix::fs::PermissionsExt;
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("running as root, which can read everything: nothing tested");
        return;
    }
    let s = Setup::new();
    let mode = |n: usize, mode| {
        let dir = s.media().join(format!("locked\n{n}"));
        fs::set_permissions(dir, fs::Permissions::from_mode(mode)).unwrap();
    };
    for n in 0..150 {
        s.write(&format!("locked\n{n}/x"), b"x");
        mode(n, 0o0);
    }
    s.ok(&["scan", "media"]);
    (0..150).for_each(|n| mode(n, 0o755));
    let text = log(&s);
    assert_eq!(text.matches("could not read: ").count(), 100, "{text}");
    assert!(text.contains("could not read 50 more"), "{text}");
    assert!(text.lines().all(|l| l.contains(" UTC  ")), "a name cannot fake a line: {text}");
}

#[test]
fn find_takes_a_word_to_leave_out() {
    let keep = tempfile::tempdir().unwrap();
    let media = keep.path().join("media");
    std::fs::create_dir_all(&media).unwrap();
    std::fs::write(media.join("take.txt"), "a").unwrap();
    std::fs::write(media.join("take_proxy.txt"), "a").unwrap();
    let run = |args: &[&std::ffi::OsStr]| {
        let out = std::process::Command::new(env!("CARGO_BIN_EXE_drabscan"))
            .arg("--data")
            .arg(keep.path().join("data"))
            .args(args)
            .output()
            .unwrap();
        (out.status.success(), String::from_utf8_lossy(&out.stdout).into_owned())
    };
    assert!(run(&["scan".as_ref(), media.as_os_str()]).0);
    let (ok, said) = run(&["find", "--limit", "5", "--", "take", "-proxy"].map(AsRef::as_ref));
    assert!(ok && said.contains("take.txt") && !said.contains("take_proxy"), "{said}");
}

fn json(s: &Setup, args: &[&str]) -> serde_json::Value {
    let text = s.ok(args);
    serde_json::from_str(&text).unwrap_or_else(|e| panic!("{e}: {text}"))
}

#[test]
fn drives_say_how_much_is_free() {
    let s = Setup::new();
    let listed = s.ok(&["drives"]);
    assert!(listed.contains(" free of "), "{listed}");
    let drives = json(&s, &["drives", "--json"]);
    assert_eq!((&drives["format"], &drives["command"]), (&1.into(), &"drives".into()));
    let rows = drives["drives"].as_array().unwrap();
    let local = rows.iter().find(|d| d["total_bytes"].is_u64()).expect("a drive with a size");
    assert!(local["free_bytes"].as_u64() <= local["total_bytes"].as_u64());
    assert_eq!((&local["kind"], &local["status"]), (&"local".into(), &"not scanned".into()));
    assert!(local["scanned_at"].is_null());
}

#[test]
fn a_report_as_json_has_the_same_numbers_in_full() {
    let s = scanned();
    let out = json(&s, &["report", "--json"]);
    assert_eq!(out["files"], 3);
    let total = out["total_bytes"].as_u64().unwrap();
    for by in ["by_codec", "by_type", "by_project", "by_age"] {
        let rows = out[by]["rows"].as_array().unwrap();
        let sum: u64 = rows.iter().map(|r| r["bytes"].as_u64().unwrap()).sum();
        assert_eq!(sum, total, "{by}");
    }
    let scan = &out["scans"][0];
    let at = scan["scanned_at"].as_str().unwrap();
    assert!(at.len() == 20 && at.ends_with('Z') && at.contains('T'), "{at}");
    assert_eq!(scan["network"], false);
    assert_eq!(out["not_counted"]["unread_folders"], 0);

    let short = json(&s, &["report", "--json", "--by", "codec", "--limit", "1"]);
    assert!(short.get("by_age").is_none());
    let codecs = &short["by_codec"];
    let rows = codecs["rows"].as_array().unwrap();
    let sum: u64 = rows.iter().map(|r| r["bytes"].as_u64().unwrap()).sum();
    assert_eq!(codecs["left_out"]["rows"], 2);
    assert_eq!(sum + codecs["left_out"]["bytes"].as_u64().unwrap(), total, "it still adds up");
}

#[test]
fn space_by_type_is_the_same_in_words_in_json_and_in_a_search() {
    let s = scanned();
    let words = s.ok(&["report", "--by", "type"]);
    assert!(words.contains("Documents") && !words.contains("By codec"), "{words}");
    let out = json(&s, &["report", "--json", "--by", "type"]);
    assert!(out.get("by_codec").is_none());
    let rows = out["by_type"]["rows"].as_array().unwrap();
    let row = |name: &str| rows.iter().find(|r| r["name"] == name).unwrap();
    assert_eq!((&row("Documents")["bytes"], &row("Documents")["files"]), (&50.into(), &1.into()));
    let found = json(&s, &["find", "type:video", "--json"]);
    assert_eq!(found["found"], row("Video")["files"]);
}

#[test]
fn found_files_as_json_carry_their_codec_and_exact_size() {
    let s = scanned();
    let out = json(&s, &["find", "a.mov", "--json"]);
    assert_eq!(out["found"], 1);
    let hit = &out["hits"][0];
    assert!(hit["path"].as_str().unwrap().ends_with("a.mov"));
    assert_eq!((&hit["folder"], &hit["codec"]), (&false.into(), &"ProRes 422 HQ".into()));
    assert!(hit["bytes"].as_u64().unwrap() > 0 && hit["last_change"].is_string());
    let folder = json(&s, &["find", "harbor", "--json"]);
    assert_eq!(folder["hits"][0]["folder"], true);
    assert_eq!(folder["hits"][0]["bytes"], hit["bytes"], "what the folder holds");
    let none = json(&s, &["find", "no such name", "--json"]);
    assert_eq!((none["found"].as_u64(), none["hits"].as_array().unwrap().len()), (Some(0), 0));
    let some = json(&s, &["find", "type:file", "--json", "--limit", "2"]);
    assert_eq!((some["found"].as_u64(), some["hits"].as_array().unwrap().len()), (Some(3), 2));
}

#[test]
fn archive_and_unread_answer_in_json_too() {
    let s = scanned();
    let out = json(&s, &["archive", "1KB", "--idle", "0d", "--json"]);
    assert_eq!((&out["target_bytes"], &out["idle_days"]), (&1000.into(), &0.into()));
    assert_eq!(out["enough"], true);
    assert!(out["projects"][0]["path"].is_string() && out["bytes"].is_u64(), "{out}");
    assert_eq!(json(&s, &["unread", "--json"])["folders"], serde_json::json!([]));
}

/// An answer can end up in another program, so it must not carry the names of
/// drives that nobody picked.
#[test]
fn json_answers_count_unpicked_network_drives_and_do_not_name_them() {
    use drabscan::index::{Index, SkipReason, Skipped};
    let s = scanned();
    let file = index_file(&s);
    let mut index = Index::load(&file).unwrap();
    index.skipped.push(Skipped {
        path: [&*index.root, b"/hush share"].concat(),
        dir: 0,
        reason: SkipReason::Network,
        source: "//secret.example/hush".into(),
    });
    index.save(&file).unwrap();
    assert!(s.ok(&["report", "media"]).contains("hush"), "people are told which");
    for args in [
        &["report", "media", "--json"][..],
        &["find", "a", "--in", "media", "--json"],
        &["archive", "1KB", "media", "--json"],
        &["unread", "media", "--json"],
    ] {
        let text = s.ok(args);
        assert!(!text.contains("hush") && !text.contains("secret"), "{args:?}: {text}");
    }
    let out = json(&s, &["report", "media", "--json"]);
    assert_eq!(out["not_counted"]["network_drives"], 1);
}

#[cfg(unix)]
#[test]
fn an_odd_file_name_cannot_break_the_json() {
    let s = Setup::new();
    let name = "a\"b\\c\n\u{1b}[2J\u{202e}\u{e9}.txt";
    s.write(name, b"x");
    s.ok(&["scan", "media"]);
    let text = s.ok(&["find", "type:file", "--json"]);
    assert!(!text.contains(['\u{1b}', '\u{202e}']), "nothing that steers a terminal");
    let out: serde_json::Value = serde_json::from_str(&text).unwrap();
    assert!(out["hits"][0]["path"].as_str().unwrap().ends_with(name), "and yet the exact name");
}

#[test]
fn info_tells_what_a_file_says_about_itself_without_a_scan() {
    let s = Setup::new();
    s.sample("a.mov", "camera.mov");
    s.sample("b.mp4", "hdr.mp4");
    s.write("notes.txt", b"made up");
    let one = s.ok(&["info", "media/a.mov"]);
    for part in ["ProRes 422 HQ", "64 × 64, 29.97 fps", "10-bit 4:2:2", "10:00:00;00", "stereo"] {
        assert!(one.contains(part), "{part} is missing from:\n{one}");
    }
    let both = s.ok(&["info", "media/a.mov", "media/b.mp4"]);
    assert!(both.contains("a.mov\n") && both.contains("b.mp4\n"), "{both}");
    // What can be read is shown, and what cannot is named.
    let mixed = s.run(&["info", "media/notes.txt", "media", "media/b.mp4"]);
    assert_eq!(mixed.status.code(), Some(1));
    assert!(String::from_utf8_lossy(&mixed.stdout).contains("PQ (HDR)"));
    let said = String::from_utf8_lossy(&mixed.stderr).into_owned();
    assert!(said.contains("notes.txt: not a video") && said.contains("this is a folder"), "{said}");
}

#[test]
fn info_as_json_has_plain_numbers() {
    let s = Setup::new();
    s.sample("a.mov", "camera.mov");
    let out = json(&s, &["info", "media/a.mov", "media/gone.mov", "--json"]);
    let file = &out["files"][0];
    assert_eq!(file["picture"]["frames_per_second"], 29.97);
    assert_eq!(file["picture"]["width"], 64);
    assert_eq!(file["picture"]["hdr"], false);
    assert_eq!(file["sounds"][0]["hertz"], 48000);
    assert_eq!(file["timecode"], "10:00:00;00");
    assert!(file["problem"].is_null() && out["files"][1]["problem"].is_string());
}

/// Three photos of which two are the same, and one that only looks like it.
fn photos() -> Setup {
    let s = Setup::new();
    s.write("Trips/harbor.jpg", &[7; 3000]);
    s.write("Phone/IMG_0001.jpg", &[7; 3000]);
    s.write("Phone/IMG_0002.jpg", &[8; 3000]);
    s.ok(&["scan", "media"]);
    s
}

#[test]
fn duplicates_lists_every_copy_and_leaves_the_files_alone() {
    let s = photos();
    let out = s.ok(&["duplicates"]);
    assert!(out.contains("1 file has copies"), "{out}");
    assert!(out.contains("2 copies, 3.0 KB each"), "{out}");
    assert!(out.contains("harbor.jpg") && out.contains("IMG_0001.jpg"), "{out}");
    assert!(!out.contains("IMG_0002.jpg"), "{out}");
    for (name, byte) in [("Trips/harbor", 7), ("Phone/IMG_0001", 7), ("Phone/IMG_0002", 8)] {
        assert_eq!(fs::read(s.media().join(format!("{name}.jpg"))).unwrap(), [byte; 3000]);
    }
    let out = s.ok(&["duplicates", "media/Phone"]);
    assert!(out.contains("No file is there twice"), "{out}");
}

#[test]
fn duplicates_says_what_it_did_not_show_or_read() {
    let s = photos();
    for name in ["a", "b"] {
        s.write(&format!("More/{name}.png"), &[9; 5000]);
        s.write(&format!("Gone/{name}.png"), &[1; 6000]);
    }
    s.ok(&["scan", "media"]);
    fs::remove_dir_all(s.media().join("Gone")).unwrap();
    let out = s.ok(&["duplicates", "--limit", "1"]);
    assert!(out.contains("2 files have copies") && out.contains("8.0 KB"), "{out}");
    assert!(out.contains("a.png") && !out.contains("harbor.jpg"), "{out}");
    assert!(out.contains("1 more") && out.contains("--limit 0"), "{out}");
    assert!(out.contains("Could not compare 2 files"), "{out}");
}

#[test]
fn duplicates_leaves_a_network_drive_alone_until_it_is_named() {
    let s = photos();
    // As if the folder had been on a share when it was scanned.
    let file = index_file(&s);
    let mut index = drabscan::index::Index::load(&file).unwrap();
    index.network = true;
    index.save(&file).unwrap();
    let out = s.ok(&["duplicates"]);
    assert!(out.contains("3 files on network drives were not read"), "{out}");
    assert!(!out.contains("harbor.jpg"), "{out}");
    let answer = json(&s, &["duplicates", "--json"]);
    assert_eq!(answer["not_compared"]["on_network_drives"], 3);
    assert_eq!(answer["groups"].as_array().unwrap().len(), 0);
    assert!(s.ok(&["duplicates", "media"]).contains("harbor.jpg"));
}

#[test]
fn duplicates_can_be_asked_of_photos_alone() {
    let s = photos();
    s.write("a.txt", b"made-up words");
    s.write("b.txt", b"made-up words");
    s.ok(&["scan", "media"]);
    assert!(s.ok(&["duplicates"]).contains("a.txt"));
    let out = s.ok(&["duplicates", "--photos"]);
    assert!(out.contains("1 photo has copies") && !out.contains("a.txt"), "{out}");
}

#[test]
fn duplicates_answer_in_json_too() {
    let s = photos();
    let answer = json(&s, &["duplicates", "--json"]);
    assert_eq!(answer["command"], "duplicates");
    assert_eq!((&answer["files"], &answer["found"]), (&3.into(), &1.into()));
    assert_eq!(answer["extra_bytes"], 3000);
    let group = &answer["groups"][0];
    assert_eq!((&group["bytes_each"], &group["extra_bytes"]), (&3000.into(), &3000.into()));
    let copies = group["copies"].as_array().unwrap();
    assert_eq!(copies.len(), 2);
    assert!(copies.iter().all(|c| c["path"].as_str().unwrap().ends_with(".jpg")), "{answer}");
}
