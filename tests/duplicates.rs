//! Files that are there more than once.

use drabscan::duplicates::{Found, Options, Progress, find};
use drabscan::index::Index;
use drabscan::report::Selection;
use drabscan::scan;
use drabscan::volumes::{Drive, Kind, Volumes, resolve};
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, UNIX_EPOCH};

struct Setup {
    _keep: tempfile::TempDir,
    root: PathBuf,
}

impl Setup {
    fn new() -> Setup {
        let keep = tempfile::tempdir().unwrap();
        // As a scan names it: the temporary folder may go by a second name.
        let root = resolve(keep.path()).unwrap();
        Setup { _keep: keep, root }
    }

    /// A made-up file, last changed on the given day after 2020 began.
    fn file(&self, name: &str, bytes: &[u8], day: u64) -> PathBuf {
        let path = self.root.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(&path, bytes).unwrap();
        let date = UNIX_EPOCH + Duration::from_secs(1_577_836_800 + day * 86_400);
        File::options().write(true).open(&path).unwrap().set_modified(date).unwrap();
        path
    }

    fn scan(&self) -> Index {
        self.scan_of(&self.root, &self.local())
    }

    fn scan_of(&self, root: &Path, volumes: &Volumes) -> Index {
        scan::run(scan::Options::new(root, volumes)).unwrap().0
    }

    fn local(&self) -> Volumes {
        Volumes { drives: vec![drive(&self.root, Kind::Local)] }
    }

    /// With a network drive in one of the folders.
    fn with_share(&self, folder: &str) -> Volumes {
        let share = drive(&self.root.join(folder), Kind::Network);
        Volumes { drives: vec![drive(&self.root, Kind::Local), share] }
    }

    fn names(&self, found: &Found) -> Vec<Vec<String>> {
        let name = |path: &[u8]| {
            let path = PathBuf::from(String::from_utf8(path.to_vec()).unwrap());
            path.strip_prefix(&self.root).unwrap().to_str().unwrap().replace('\\', "/")
        };
        let groups = found.groups.iter();
        groups.map(|g| g.copies.iter().map(|c| name(&c.path)).collect()).collect()
    }
}

fn drive(path: &Path, kind: Kind) -> Drive {
    Drive { path: path.into(), kind, source: String::new() }
}

fn key(path: &Path) -> Vec<u8> {
    path.as_os_str().as_encoded_bytes().to_vec()
}

fn look(index: &Index, volumes: Volumes, picked: &[Vec<u8>]) -> Found {
    find(&Selection::whole(index), Options { picked, ..Options::new(volumes) }).unwrap()
}

#[test]
fn files_with_the_same_content_are_listed_together_oldest_first() {
    let s = Setup::new();
    s.file("Phone/harbor copy.JPG", b"harbor at dawn", 9);
    s.file("Trips/harbor.jpg", b"harbor at dawn", 2);
    s.file("Old/IMG_0001.jpeg", b"harbor at dawn", 5);
    // As long as the others, and another picture.
    s.file("Trips/market.jpg", b"market at dusk", 1);
    let found = look(&s.scan(), s.local(), &[]);
    let names = ["Trips/harbor.jpg", "Old/IMG_0001.jpeg", "Phone/harbor copy.JPG"];
    assert_eq!(s.names(&found), [names]);
    assert_eq!((found.groups[0].length, found.groups[0].extra()), (14, 28));
    assert_eq!(found.files, 4);
    assert!(found.unread.is_empty());
}

/// Cameras write uncompressed photos that all have one length and like starts.
#[test]
fn photos_that_differ_only_far_inside_are_not_copies() {
    let s = Setup::new();
    let one = vec![7u8; 3_000_000];
    let mut other = one.clone();
    *other.last_mut().unwrap() = 8;
    s.file("a.dng", &one, 1);
    s.file("b.dng", &other, 2);
    s.file("c.dng", &one, 3);
    assert_eq!(s.names(&look(&s.scan(), s.local(), &[])), [["a.dng", "c.dng"]]);
}

#[test]
fn the_most_extra_space_comes_first() {
    let s = Setup::new();
    for (name, bytes) in [("a1.png", 10), ("a2.png", 10), ("b1.png", 900), ("b2.png", 900)] {
        s.file(name, &vec![1; bytes], 1);
    }
    for name in ["c1.png", "c2.png", "c3.png"] {
        s.file(name, &[2; 500], 1);
    }
    let found = look(&s.scan(), s.local(), &[]);
    assert_eq!(found.groups.iter().map(|g| g.extra()).collect::<Vec<_>>(), [1000, 900, 10]);
    assert_eq!(found.extra(), 1910);
}

#[test]
fn every_kind_of_file_counts_or_only_photos() {
    let s = Setup::new();
    for name in ["a", "b"] {
        s.file(&format!("{name}.txt"), b"the same words", 1);
        s.file(&format!("{name}.mov"), b"the same film", 1);
        s.file(name, b"no ending", 1);
        s.file(&format!("{name}.jpg"), b"the same picture", 1);
        s.file(&format!("empty {name}.jpg"), b"", 1);
        // What a Mac keeps beside a photo on other systems' drives.
        s.file(&format!("._{name}.jpg"), b"some notes", 1);
    }
    let index = s.scan();
    let found = look(&index, s.local(), &[]);
    assert_eq!((found.groups.len(), found.files), (5, 10), "{:?}", s.names(&found));
    let options = Options { photos_only: true, ..Options::new(s.local()) };
    let found = find(&Selection::whole(&index), options).unwrap();
    assert_eq!((s.names(&found), found.files), (vec![vec!["a.jpg".into(), "b.jpg".into()]], 2));
}

/// Several are read at once, and each answer has to end up with its own file.
#[test]
fn many_files_are_each_put_with_their_own_copies() {
    let s = Setup::new();
    for n in 0..300u32 {
        s.file(&format!("one/{n:03}.dat"), &(n % 100).to_le_bytes(), n.into());
    }
    let found = look(&s.scan(), s.local(), &[]);
    let mut names = s.names(&found);
    names.sort();
    let expected = (0..100).map(|n| [n, n + 100, n + 200].map(|n| format!("one/{n:03}.dat")));
    assert_eq!(names, expected.map(Vec::from).collect::<Vec<_>>());
}

/// Deleting one of them would free nothing.
#[test]
fn two_names_of_one_file_are_not_two_copies() {
    let s = Setup::new();
    let first = s.file("a.jpg", b"harbor at dawn", 1);
    fs::hard_link(first, s.root.join("b.jpg")).unwrap();
    assert!(look(&s.scan(), s.local(), &[]).groups.is_empty());
    s.file("c.jpg", b"harbor at dawn", 2);
    let found = look(&s.scan(), s.local(), &[]);
    assert_eq!(s.names(&found), [["a.jpg", "c.jpg"]]);
    let more: Vec<_> = found.groups[0].copies.iter().map(|c| c.more_names).collect();
    assert_eq!((more, found.extra()), (vec![1, 0], 14));
}

#[test]
fn a_photo_that_changed_or_went_since_the_scan_is_named_and_not_called_a_copy() {
    let s = Setup::new();
    let changed = s.file("changed.jpg", b"harbor at dawn", 1);
    let gone = s.file("gone.jpg", b"harbor at dawn", 1);
    s.file("a.jpg", b"harbor at dawn", 1);
    s.file("b.jpg", b"harbor at dawn", 2);
    let index = s.scan();
    fs::write(&changed, b"harbor at dawn, cropped").unwrap();
    fs::remove_file(&gone).unwrap();
    let found = look(&index, s.local(), &[]);
    assert_eq!(s.names(&found), [["a.jpg", "b.jpg"]]);
    let mut unread: Vec<_> = found.unread.iter().map(|(path, _)| path.clone()).collect();
    unread.sort();
    assert_eq!(unread, [key(&changed), key(&gone)]);
}

/// The photos on the pretend share are gone, so reading one would show as unread.
#[test]
fn a_scanned_network_drive_is_read_only_when_it_is_picked() {
    let s = Setup::new();
    s.file("nas/a.jpg", b"harbor at dawn", 1);
    s.file("nas/b.jpg", b"harbor at dawn", 2);
    let share = s.root.join("nas");
    let volumes = s.with_share("nas");
    let index = s.scan_of(&share, &volumes);
    assert!(index.network);
    let found = look(&index, volumes.clone(), &[key(&share)]);
    assert_eq!(s.names(&found), [["nas/a.jpg", "nas/b.jpg"]]);
    fs::remove_dir_all(&share).unwrap();
    // The folder around it is not the share itself.
    for picked in [vec![], vec![key(&s.root)]] {
        let found = look(&index, volumes.clone(), &picked);
        assert_eq!((found.network, found.unread.len()), (2, 0));
    }
    // Not connected now, and still a network drive's scan.
    let found = look(&index, s.local(), &[]);
    assert_eq!((found.network, found.unread.len()), (2, 0));
}

#[test]
fn a_share_connected_over_a_scanned_folder_is_left_alone() {
    let s = Setup::new();
    s.file("a.jpg", b"harbor at dawn", 1);
    s.file("b.jpg", b"harbor at dawn", 1);
    s.file("late/c.jpg", b"harbor at dawn", 1);
    let index = s.scan();
    fs::remove_dir_all(s.root.join("late")).unwrap();
    let found = look(&index, s.with_share("late"), &[key(&s.root)]);
    assert_eq!((found.network, found.unread.len()), (1, 0));
    // The same when it is connected only once the reading has begun.
    let mut later = Some(s.with_share("late"));
    let mut changes = || Ok(later.take());
    let options = Options { changes: Some(&mut changes), ..Options::new(s.local()) };
    let found = find(&Selection::whole(&index), options).unwrap();
    assert_eq!((found.network, found.unread.len()), (1, 0));
    assert_eq!(s.names(&found), [["a.jpg", "b.jpg"]]);
}

/// Without a list of the drives, any of them might be a network drive.
#[test]
fn nothing_is_read_once_the_drives_are_unknown() {
    let s = Setup::new();
    s.file("a.jpg", b"harbor at dawn", 1);
    s.file("b.jpg", b"harbor at dawn", 1);
    let mut changes = || Err(std::io::Error::other("no answer"));
    let options = Options { changes: Some(&mut changes), ..Options::new(s.local()) };
    let found = find(&Selection::whole(&s.scan()), options).unwrap();
    assert_eq!((found.groups.len(), found.unread.len()), (0, 2));
}

#[cfg(unix)]
#[test]
fn a_photo_replaced_by_a_link_is_not_followed() {
    let s = Setup::new();
    let a = s.file("a.jpg", b"harbor at dawn", 1);
    let b = s.file("b.jpg", b"harbor at dawn", 1);
    let index = s.scan();
    fs::remove_file(&b).unwrap();
    std::os::unix::fs::symlink(a, &b).unwrap();
    let found = look(&index, s.local(), &[]);
    assert_eq!((found.groups.len(), found.unread.len()), (0, 1));
}

#[test]
fn it_can_be_stopped_and_says_how_far_it_is() {
    let s = Setup::new();
    let photo = vec![1; 200_000];
    s.file("a.jpg", &photo, 1);
    s.file("b.jpg", &photo, 1);
    let index = s.scan();
    let all = Selection::whole(&index);
    let mut last = None;
    let mut progress = |now: Progress| last = Some(now);
    find(&all, Options { progress: Some(&mut progress), ..Options::new(s.local()) }).unwrap();
    assert_eq!(last, Some(Progress::Reading { done: 400_000, total: 400_000 }));
    // Stopped from the first step on, as a button would.
    let cancel = AtomicBool::new(false);
    let mut stop = |_: Progress| cancel.store(true, Ordering::Relaxed);
    let options =
        Options { progress: Some(&mut stop), cancel: Some(&cancel), ..Options::new(s.local()) };
    assert!(find(&all, options).is_none());
}
