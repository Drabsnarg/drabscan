//! Scanning real folders: totals, network drives, unreadable folders and rescans.

use drabscan::index::{Index, SkipReason, codec};
use drabscan::report::{self, Selection};
use drabscan::scan::{self, Options, Summary};
use drabscan::volumes::{Drive, Kind, Volumes, resolve};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

struct Folder {
    _keep: tempfile::TempDir,
    root: PathBuf,
}

impl Folder {
    fn new() -> Folder {
        let keep = tempfile::tempdir().unwrap();
        let root = resolve(keep.path()).unwrap();
        Folder { _keep: keep, root }
    }

    fn write(&self, path: &str, bytes: &[u8]) -> PathBuf {
        let path = self.root.join(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        path
    }

    fn sample(&self, path: &str, sample: &str) -> PathBuf {
        let from = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures").join(sample);
        self.write(path, &fs::read(from).unwrap())
    }
}

fn scan(root: &Path, volumes: &Volumes, old: Option<&Index>) -> (Index, Summary) {
    scan::run(Options { old, ..Options::new(root, volumes) }).unwrap()
}

fn plain(root: &Path) -> Index {
    scan(root, &Volumes::default(), None).0
}

fn names(index: &Index) -> Vec<String> {
    let mut all: Vec<_> = (0..index.files.len())
        .map(|f| String::from_utf8_lossy(index.file_name(f)).into_owned())
        .collect();
    all.sort();
    all
}

fn codec_of(index: &Index, name: &str) -> String {
    let file = (0..index.files.len()).find(|&f| index.file_name(f) == name.as_bytes()).unwrap();
    index.codec_label(file).to_string()
}

#[test]
fn counts_every_file_and_byte() {
    let f = Folder::new();
    f.write("a.txt", &[1; 10]);
    f.write("empty", &[]);
    f.write(".hidden/b", &[1; 200]);
    f.write("deep/er/and/deeper/c.bin", &[1; 3000]);
    f.write("name with spaces/\u{e9}t\u{e9}.txt", &[1; 7]);
    fs::create_dir(f.root.join("empty folder")).unwrap();
    let index = plain(&f.root);
    assert_eq!(index.files.len(), 5);
    assert_eq!(index.total_size(), 3217);
    assert!(index.unread.is_empty());
}

#[test]
fn many_folders_are_all_found_with_many_readers() {
    let f = Folder::new();
    for a in 0..12 {
        for b in 0..12 {
            f.write(&format!("d{a}/e{b}/f"), &[0; 3]);
        }
    }
    let index = plain(&f.root);
    assert_eq!((index.files.len(), index.total_size()), (144, 432));
    for (id, dir) in index.dirs.iter().enumerate().skip(1) {
        assert!((dir.parent as usize) < id, "parents come first");
    }
}

#[test]
fn a_network_drive_inside_the_folder_is_skipped_and_named() {
    let f = Folder::new();
    f.write("local.txt", &[1; 5]);
    f.write("mnt/nas/secret.txt", &[1; 900]);
    f.write("mnt/nas2/also local.txt", &[1; 6]);
    let volumes = Volumes {
        drives: vec![
            Drive { path: f.root.clone(), kind: Kind::Local, source: String::new() },
            Drive {
                path: f.root.join("mnt").join("nas"),
                kind: Kind::Network,
                source: "//nas.example/media".into(),
            },
        ],
    };
    let (index, _) = scan(&f.root, &volumes, None);
    assert_eq!(names(&index), ["also local.txt", "local.txt"]);
    assert_eq!(index.skipped.len(), 1);
    assert_eq!(index.skipped[0].reason, SkipReason::Network);
    assert_eq!(index.skipped[0].source, "//nas.example/media");
}

#[test]
fn a_picked_network_drive_is_scanned_but_not_the_one_inside_it() {
    let f = Folder::new();
    f.write("one/a.txt", &[1; 5]);
    f.write("one/two/b.txt", &[1; 6]);
    f.write("other/c.txt", &[1; 7]);
    let network = |path: PathBuf| Drive { path, kind: Kind::Network, source: String::new() };
    let volumes = Volumes {
        drives: vec![
            network(f.root.join("one")),
            network(f.root.join("one").join("two")),
            network(f.root.join("other")),
        ],
    };
    let (index, _) = scan(&f.root.join("one"), &volumes, None);
    assert_eq!(names(&index), ["a.txt"]);
    assert_eq!(index.skipped.len(), 1);
}

#[test]
fn system_folders_such_as_proc_are_not_disk_space() {
    let f = Folder::new();
    f.write("proc/kcore", &[1; 500]);
    f.write("a", &[1; 5]);
    let volumes = Volumes {
        drives: vec![Drive {
            path: f.root.join("proc"),
            kind: Kind::System,
            source: "proc".into(),
        }],
    };
    let (index, _) = scan(&f.root, &volumes, None);
    assert_eq!(index.total_size(), 5);
    assert_eq!(index.skipped[0].reason, SkipReason::System);
}

#[cfg(unix)]
#[test]
fn links_are_not_followed_and_a_link_to_a_network_drive_is_named() {
    let f = Folder::new();
    f.write("real/a.txt", &[1; 5]);
    let link = |to: &Path, name: &str| std::os::unix::fs::symlink(to, f.root.join(name)).unwrap();
    link(&f.root.join("real"), "again");
    link(&f.root, "loop");
    link(Path::new("/made-up/nas/show"), "to nas");
    let volumes = Volumes {
        drives: vec![Drive {
            path: "/made-up/nas".into(),
            kind: Kind::Network,
            source: "//nas.example/show".into(),
        }],
    };
    let (index, _) = scan(&f.root, &volumes, None);
    assert_eq!(index.total_size(), 5);
    assert_eq!(index.links, 3);
    assert_eq!(index.skipped.len(), 1);
    assert_eq!(index.skipped[0].reason, SkipReason::Network);
}

#[cfg(windows)]
#[test]
fn junctions_are_not_followed() {
    let f = Folder::new();
    f.write("real/a.txt", &[1; 5]);
    let made = std::process::Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(f.root.join("again"))
        .arg(f.root.join("real"))
        .output()
        .unwrap();
    if !f.root.join("again").exists() {
        eprintln!("cannot make a junction here, nothing tested: {made:?}");
        return;
    }
    let index = plain(&f.root);
    assert_eq!((index.total_size(), index.links), (5, 1));
}

#[cfg(unix)]
#[test]
fn every_unreadable_folder_is_listed() {
    use std::os::unix::fs::PermissionsExt;
    let f = Folder::new();
    f.write("ok/a.txt", &[1; 5]);
    for dir in ["locked 1", "ok/locked 2"] {
        f.write(&format!("{dir}/hidden.txt"), &[1; 50]);
        fs::set_permissions(f.root.join(dir), fs::Permissions::from_mode(0o0)).unwrap();
    }
    let index = plain(&f.root);
    let listed: Vec<_> =
        index.unread.iter().map(|u| String::from_utf8_lossy(&u.path).into_owned()).collect();
    for dir in ["locked 1", "ok/locked 2"] {
        fs::set_permissions(f.root.join(dir), fs::Permissions::from_mode(0o755)).unwrap();
    }
    if unsafe { libc::geteuid() } == 0 {
        eprintln!("running as root, which can read everything: nothing tested");
        return;
    }
    let mut want = ["locked 1", "ok/locked 2"].map(|d| f.root.join(d).display().to_string());
    let mut listed = listed;
    listed.sort();
    want.sort();
    assert_eq!(listed, want);
    assert_eq!(index.total_size(), 5);
}

#[test]
fn a_missing_folder_is_an_error_not_an_empty_report() {
    let f = Folder::new();
    let volumes = Volumes::default();
    assert!(scan::run(Options::new(&f.root.join("nope"), &volumes)).is_err());
}

#[test]
fn codecs_are_named_and_fakes_are_not() {
    let f = Folder::new();
    f.sample("a.MOV", "prores_hq.mov");
    f.sample("b.mxf", "dnxhr_lb.mxf");
    f.sample("c.mp4", "h264.mp4");
    f.sample("d.mp4", "hevc.mp4");
    f.sample("e.mov", "fake.mov");
    f.write("f.dpx", &[0; 20]);
    f.write("g.txt", &[0; 20]);
    let index = plain(&f.root);
    assert_eq!(codec_of(&index, "a.MOV"), "ProRes 422 HQ");
    assert_eq!(codec_of(&index, "b.mxf"), "DNxHR LB");
    assert_eq!(codec_of(&index, "c.mp4"), "H.264");
    assert_eq!(codec_of(&index, "d.mp4"), "HEVC (H.265)");
    assert_eq!(codec_of(&index, "e.mov"), "Other: media, codec not recognized");
    assert_eq!(codec_of(&index, "f.dpx"), "Frames: DPX");
    assert_eq!(codec_of(&index, "g.txt"), "Other: not media");
}

#[test]
fn a_rescan_opens_only_the_files_that_changed() {
    let f = Folder::new();
    for n in 0..200 {
        f.sample(&format!("show {}/clip{n}.mp4", n % 7), "h264.mp4");
    }
    let (first, summary) = scan(&f.root, &Volumes::default(), None);
    assert_eq!((summary.opened, summary.reused), (200, 0));

    // One percent changes: one gets new content, one only a new date.
    f.sample("show 3/clip3.mp4", "hevc.mp4");
    let touched = fs::File::options().write(true).open(f.root.join("show 4/clip4.mp4")).unwrap();
    touched.set_modified(SystemTime::now() - Duration::from_secs(500_000)).unwrap();
    drop(touched);

    let (second, summary) = scan(&f.root, &Volumes::default(), Some(&first));
    assert_eq!((summary.opened, summary.reused), (2, 198));
    assert_eq!(codec_of(&second, "clip3.mp4"), "HEVC (H.265)");
    assert_eq!(codec_of(&second, "clip5.mp4"), "H.264");
}

#[test]
fn recheck_opens_everything_again() {
    let f = Folder::new();
    f.sample("a.mp4", "h264.mp4");
    let volumes = Volumes::default();
    let first = plain(&f.root);
    let options = Options { old: Some(&first), recheck: true, ..Options::new(&f.root, &volumes) };
    assert_eq!(scan::run(options).unwrap().1.opened, 1);
}

#[test]
fn an_interrupted_scan_carries_on_where_it_stopped() {
    let f = Folder::new();
    for n in 0..50 {
        f.sample(&format!("clip{n}.mp4"), "h264.mp4");
    }
    // Keep what a scan saves along the way, as if it had been stopped there.
    let volumes = Volumes::default();
    let dir = tempfile::tempdir().unwrap();
    let saved = dir.path().join("partial");
    let mut calls = 0;
    let mut checkpoint = |index: &Index| {
        calls += 1;
        // The first save comes before any codec is read.
        if calls == 2 {
            index.save(&saved).unwrap();
        }
    };
    let options = Options {
        checkpoint: Some(&mut checkpoint),
        checkpoint_every: Duration::ZERO,
        ..Options::new(&f.root, &volumes)
    };
    scan::run(options).unwrap();

    let partial = Index::load(&saved).unwrap();
    assert!(partial.interrupted);
    assert_eq!(partial.files.len(), 50, "the file list is complete from the first save");
    let (finished, summary) = scan(&f.root, &volumes, Some(&partial));
    let left = partial.files.codec.iter().filter(|&&c| c == codec::NOT_CHECKED).count();
    assert!(left > 0 && left < 50, "{left} files left");
    assert_eq!((summary.opened, summary.reused), (left, 50 - left));
    assert!(!finished.interrupted);
}

#[test]
fn an_index_survives_saving_and_loading() {
    let f = Folder::new();
    f.sample("show/a.mov", "prores_hq.mov");
    f.write("b.txt", &[1; 9]);
    let index = plain(&f.root);
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index");
    index.save(&path).unwrap();
    assert_eq!(Index::load(&path).unwrap(), index);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1, "no leftovers");
}

#[test]
fn a_damaged_index_is_refused() {
    let f = Folder::new();
    f.sample("show/a.mov", "prores_hq.mov");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("index");
    plain(&f.root).save(&path).unwrap();
    let good = fs::read(&path).unwrap();
    for at in 0..good.len() {
        let mut bad = good.clone();
        bad[at] ^= 0x41;
        fs::write(&path, &bad).unwrap();
        assert!(Index::load(&path).is_err(), "byte {at}");
        fs::write(&path, &good[..at]).unwrap();
        assert!(Index::load(&path).is_err(), "cut at {at}");
    }
}

#[test]
fn every_breakdown_adds_up_to_the_full_size() {
    let f = Folder::new();
    f.sample("Harbor Film/a.mov", "prores_hq.mov");
    f.sample("Harbor Film/audio/tone.wav", "tone.wav");
    f.sample("Night Market/b.mxf", "dnxhr_lb.mxf");
    f.write("Night Market/notes.txt", &[1; 321]);
    f.write("loose.txt", &[1; 123]);
    let future = f.write("future.txt", &[1; 77]);
    let file = fs::File::options().write(true).open(future).unwrap();
    file.set_modified(SystemTime::now() + Duration::from_secs(90 * 86_400)).unwrap();
    drop(file);

    let index = plain(&f.root);
    let selection = Selection::whole(&index);
    let now = drabscan::text::now();
    for rows in [
        report::by_codec(&selection),
        report::by_project(&selection, 1),
        report::by_project(&selection, 2),
        report::by_age(&selection, now),
    ] {
        assert_eq!(rows.iter().map(|r| r.size).sum::<u64>(), index.total_size(), "{rows:?}");
        assert_eq!(rows.iter().map(|r| r.files).sum::<u64>(), 6);
        assert!(rows.iter().any(|r| r.name.starts_with("Other")), "{rows:?}");
    }
}

/// A list of drives that changes after it was asked for `after` times.
fn changes_after(after: usize, to: Volumes) -> impl Fn() -> std::io::Result<Option<Volumes>> {
    let asked = std::sync::atomic::AtomicUsize::new(0);
    move || {
        let now = asked.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        Ok((now == after).then(|| to.clone()))
    }
}

fn network(path: PathBuf) -> Drive {
    Drive { path, kind: Kind::Network, source: "//nas.example/media".into() }
}

#[test]
fn a_share_connected_during_a_scan_is_left_alone() {
    let f = Folder::new();
    f.write("nas/deep/secret.mov", &[1; 900]);
    let local = Drive { path: f.root.clone(), kind: Kind::Local, source: String::new() };
    let before = Volumes { drives: vec![local.clone()] };
    let after = Volumes { drives: vec![local, network(f.root.join("nas"))] };
    // Whenever it is connected, the outcome has to be the same: before, during
    // and after its folder is listed, and before its file is opened.
    for moment in 1..6 {
        let changes = changes_after(moment, after.clone());
        let options =
            Options { changes: Some(&changes), readers: 1, ..Options::new(&f.root, &before) };
        let (index, _) = scan::run(options).unwrap();
        let named = index.skipped.iter().any(|s| s.reason == SkipReason::Network);
        assert!(named || index.interrupted, "moment {moment}: {index:?}");
        assert!(index.codecs.is_empty() && !index.files.codec.contains(&codec::UNKNOWN));
    }
}

#[test]
fn a_share_that_disconnects_during_its_scan_is_an_error() {
    let f = Folder::new();
    f.write("a/b.txt", &[1; 9]);
    let before = Volumes { drives: vec![network(f.root.clone())] };
    let changes = changes_after(2, Volumes::default());
    let options = Options { changes: Some(&changes), ..Options::new(&f.root, &before) };
    assert!(scan::run(options).is_err());
}

#[test]
fn a_share_connected_over_a_picked_local_folder_was_not_picked() {
    let f = Folder::new();
    f.write("a.txt", &[1; 9]);
    let changes = changes_after(0, Volumes { drives: vec![network(f.root.clone())] });
    let volumes = Volumes::default();
    let options = Options { changes: Some(&changes), ..Options::new(&f.root, &volumes) };
    assert!(scan::run(options).is_err());
}

/// Windows normally drops a dot or space at the end of a name, so these folders
/// can be listed but not opened in the usual way. Macs and Linux make them.
#[cfg(windows)]
#[test]
fn names_that_windows_itself_struggles_with_are_counted() {
    let f = Folder::new();
    let exact = PathBuf::from(format!(r"\\?\{}", f.root.display()));
    for name in ["trail.", "space ", "aux"] {
        fs::create_dir(exact.join(name)).unwrap();
        fs::write(exact.join(name).join("clip.mov."), [1; 50]).unwrap();
        fs::write(exact.join(name).join("a.mov"), [1; 7]).unwrap();
    }
    let index = plain(&f.root);
    let unread = &index.unread;
    let (files, size) = (index.files.len(), index.total_size());
    for name in ["trail.", "space ", "aux"] {
        fs::remove_dir_all(exact.join(name)).unwrap();
    }
    assert_eq!((files, size), (6, 171), "{unread:?}");
    assert!(unread.is_empty(), "{unread:?}");
    assert!(!index.file_path(0).starts_with(br"\\?\"), "paths are stored the way people type them");
}

/// The scan has already passed the empty folder when a share is mounted on it.
#[test]
fn a_share_connected_behind_the_scan_is_still_named() {
    let f = Folder::new();
    fs::create_dir_all(f.root.join("mnt/nas")).unwrap();
    f.write("a.txt", &[1; 9]);
    let before = Volumes::default();
    let after = Volumes { drives: vec![network(f.root.join("mnt").join("nas"))] };
    // Asked once at the start, twice for each of three folders, once at the end.
    for moment in 1..=7 {
        let changes = changes_after(moment, after.clone());
        let options =
            Options { changes: Some(&changes), readers: 1, ..Options::new(&f.root, &before) };
        let (index, _) = scan::run(options).unwrap();
        assert_eq!(index.skipped.len(), 1, "moment {moment}: {:?}", index.skipped);
        assert_eq!(index.total_size(), 9);
    }
}

/// The same NAS can be connected by name one day and by address the next.
#[test]
fn a_share_reconnected_under_another_address_is_the_same_drive() {
    let f = Folder::new();
    f.write("show/a.txt", &[1; 5]);
    let at = |source: &str| Volumes {
        drives: vec![Drive { path: f.root.clone(), kind: Kind::Network, source: source.into() }],
    };
    let (mut inner, _) = scan(&f.root.join("show"), &at("//nas.example/far"), None);
    inner.scanned_at -= 100;
    f.write("show/b.txt", &[1; 6]);
    let (outer, _) = scan(&f.root, &at("//192.0.2.7/far/"), None);
    let scans = [inner, outer];
    assert_eq!(Selection::all(&scans).total(), (11, 2));
}
