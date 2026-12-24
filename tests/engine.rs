//! What the window needs from the engine: the ring, the scan rules, exports.

use drabscan::export;
use drabscan::index::{Builder, Index, NewFile, Store, codec};
use drabscan::job::{self, Request};
use drabscan::log::Log;
use drabscan::map::{Item, Map};
use drabscan::report::{self, Selection};
use drabscan::volumes::Volumes;
use std::fs;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;

fn root() -> &'static str {
    if cfg!(windows) { r"D:\media" } else { "/made-up/media" }
}

fn file(b: &mut Builder, dir: u32, name: &str, size: u64) {
    b.add_file(dir, NewFile { name: name.as_bytes(), size, modified: 0, codec: codec::NOT_MEDIA });
}

/// Big/(a 600, sub/b 300), Small/c 1, loose 99.
fn made_up() -> Index {
    let mut b = Builder::new(root().into(), 1_000);
    let big = b.add_dir(0, b"Big");
    let sub = b.add_dir(big, b"sub");
    let small = b.add_dir(0, b"Small");
    file(&mut b, 0, "loose", 99);
    file(&mut b, big, "a", 600);
    file(&mut b, sub, "b", 300);
    file(&mut b, small, "c", 1);
    b.finish()
}

fn map() -> Map {
    Map::new(Arc::new(vec![made_up()]))
}

fn child(map: &Map, at: usize, name: &str) -> usize {
    map.folders(at).find(|&c| map.name(c) == name).expect(name)
}

#[test]
fn every_folder_adds_up() {
    let map = map();
    assert_eq!((map.size(0), map.files(0)), (1000, 4));
    let big = child(&map, 0, "Big");
    assert_eq!((map.size(big), map.files(big)), (900, 2));
    assert_eq!(map.size(child(&map, big, "sub")), 300);
    assert_eq!(map.parent(big), Some(0));
    assert_eq!(map.parent(0), None);
}

#[test]
fn folders_have_full_paths() {
    let map = map();
    let sub = child(&map, child(&map, 0, "Big"), "sub");
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(map.path(sub).unwrap(), format!("{}{sep}Big{sep}sub", root()).into_bytes());
}

#[test]
fn two_scans_share_one_centre_without_a_path() {
    let mut other = Builder::new(if cfg!(windows) { r"E:\x" } else { "/x" }.into(), 2_000);
    file(&mut other, 0, "d", 1000);
    let mut other = other.finish();
    other.drives = vec![b"other".to_vec()];
    let map = Map::new(Arc::new(vec![made_up(), other]));
    assert_eq!((map.size(0), map.folders(0).count()), (2000, 2));
    assert_eq!(map.path(0), None);
}

#[test]
fn a_newer_scan_of_a_folder_replaces_it_in_the_ring() {
    let big = format!("{}{}Big", root(), std::path::MAIN_SEPARATOR);
    let mut newer = Builder::new(big.into(), 5_000);
    file(&mut newer, 0, "new", 50);
    let map = Map::new(Arc::new(vec![made_up(), newer.finish()]));
    assert_eq!(map.size(0), 150);
    assert_eq!(map.size(child(&map, 0, "Big")), 50);
}

#[test]
fn ring_slices_fill_their_parent_and_merge_the_tiny_ones() {
    let map = map();
    let arcs = map.arcs(0, 3, 0.01);
    let first: Vec<_> = arcs.iter().filter(|a| a.level == 1).collect();
    // Largest first: Big, then the loose file, then Small, too thin to show alone.
    assert_eq!(first.len(), 3);
    assert_eq!((first[0].start, first[0].end), (0.0, 0.9));
    assert!(matches!(first[1].item, Item::File { .. }));
    assert_eq!(first[2].item, Item::Rest { folder: 0, count: 1 });
    assert!((first[2].end - 1.0).abs() < 1e-9);
    // Inside Big: file a and folder sub, within Big's share of the circle.
    let second: Vec<_> = arcs.iter().filter(|a| a.level == 2).collect();
    assert_eq!(second.iter().map(|a| a.size).collect::<Vec<_>>(), [600, 300]);
    assert!(second.iter().all(|a| a.end <= 0.9 + 1e-9 && a.top == 0));
    assert_eq!(arcs.iter().filter(|a| a.level == 3).count(), 1);
}

#[test]
fn a_file_slice_knows_its_name_and_path() {
    let map = map();
    let arcs = map.arcs(0, 1, 0.01);
    let item = arcs.iter().find(|a| matches!(a.item, Item::File { .. })).unwrap().item;
    assert_eq!(map.item_name(item), "loose");
    assert!(map.item_path(item).unwrap().ends_with(b"loose"));
}

#[test]
fn an_empty_map_has_no_slices() {
    let map = Map::new(Arc::new(Vec::new()));
    assert_eq!(map.size(0), 0);
    assert!(map.arcs(0, 4, 0.01).is_empty());
}

#[test]
fn a_project_row_carries_the_folder_it_stands_for() {
    let index = made_up();
    let rows = report::by_project(&Selection::whole(&index), 1);
    let big = rows.iter().find(|r| r.name == "Big").unwrap();
    let sep = std::path::MAIN_SEPARATOR;
    assert_eq!(big.path.as_deref(), Some(format!("{}{sep}Big", root()).as_bytes()));
    assert_eq!(rows.iter().find(|r| r.other).unwrap().path, None);
}

#[test]
fn an_exported_list_opens_safely_in_a_spreadsheet() {
    let text = export::csv(
        &["Name", "Bytes"],
        [vec!["plain".into(), "5".into()], vec!["=cmd,\"x\"".into(), "1".into()]],
    );
    assert_eq!(text, "\u{FEFF}Name,Bytes\r\nplain,5\r\n\"'=cmd,\"\"x\"\"\",1\r\n");
}

#[test]
fn exporting_never_replaces_a_file() {
    let folder = tempfile::tempdir().unwrap();
    let wanted = folder.path().join("list.csv");
    fs::write(&wanted, "mine").unwrap();
    let written = export::save_new(&wanted, "new").unwrap();
    assert_eq!(written, folder.path().join("list (2).csv"));
    assert_eq!(fs::read_to_string(&wanted).unwrap(), "mine");
    assert_eq!(fs::read_to_string(written).unwrap(), "new");
}

struct Scan {
    keep: tempfile::TempDir,
}

impl Scan {
    fn new() -> Scan {
        let keep = tempfile::tempdir().unwrap();
        fs::create_dir(keep.path().join("media")).unwrap();
        fs::write(keep.path().join("media/a.txt"), "abc").unwrap();
        Scan { keep }
    }

    fn run(&self, replace: bool, cancel: bool) -> Result<job::Done, job::Failed> {
        let store = Store { folder: self.keep.path().join("data") };
        let cancel = AtomicBool::new(cancel);
        job::scan(
            &store,
            &Log::new(store.folder.clone()),
            Request {
                path: &self.keep.path().join("media"),
                recheck: false,
                readers: Some(2),
                replace,
                cancel: Some(&cancel),
                refresh: false,
            },
            &mut |_| {},
        )
    }

    fn media(&self) -> std::path::PathBuf {
        self.keep.path().join("media")
    }

    fn indexes(&self) -> Vec<Index> {
        Store { folder: self.keep.path().join("data") }.load_all().unwrap().0
    }

    /// What the window does by itself when it opens.
    fn refresh(&self, root: &std::path::Path) -> Result<job::Done, job::Failed> {
        let store = Store { folder: self.keep.path().join("data") };
        let request = Request {
            path: root,
            recheck: false,
            readers: Some(2),
            replace: false,
            cancel: None,
            refresh: true,
        };
        job::scan(&store, &Log::new(store.folder.clone()), request, &mut |_| {})
    }

    fn saved(&self) -> usize {
        Store { folder: self.keep.path().join("data") }.load_all().unwrap().0.len()
    }
}

#[test]
fn a_scan_job_saves_what_it_found() {
    let s = Scan::new();
    let done = s.run(false, false).unwrap();
    assert_eq!(done.index.files.len(), 1);
    assert_eq!(s.saved(), 1);
}

#[test]
fn a_cancelled_scan_saves_nothing_and_says_so() {
    let s = Scan::new();
    let failed = s.run(false, true).unwrap_err();
    assert!(failed.cancelled, "{}", failed.message);
    assert_eq!(s.saved(), 0);
}

#[test]
fn a_folder_that_emptied_keeps_its_old_scan_until_told_otherwise() {
    let s = Scan::new();
    s.run(false, false).unwrap();
    fs::remove_file(s.keep.path().join("media/a.txt")).unwrap();
    assert!(s.run(false, false).unwrap_err().can_replace);
    assert_eq!(s.run(true, false).unwrap().index.files.len(), 0);
}

#[test]
fn a_status_is_given_for_every_drive_without_touching_any() {
    let rows = job::drive_list(&[], &Volumes::current().unwrap());
    assert!(!rows.is_empty());
    assert!(rows.iter().all(|r| r.status == job::Status::NotScanned));
}

#[test]
fn a_scan_cancelled_while_reading_codecs_keeps_what_it_has() {
    let fixtures = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures");
    let volumes = Volumes::current().unwrap();
    let cancel = AtomicBool::new(false);
    // The first save comes after listing and before any file is opened.
    let mut at_first_save = |_: &Index| cancel.store(true, std::sync::atomic::Ordering::Relaxed);
    let (index, _) = drabscan::scan::run(drabscan::scan::Options {
        cancel: Some(&cancel),
        checkpoint: Some(&mut at_first_save),
        ..drabscan::scan::Options::new(&fixtures, &volumes)
    })
    .unwrap();
    assert!(index.interrupted);
    assert!(index.files.codec.contains(&codec::NOT_CHECKED));
}

#[test]
fn many_equal_folders_still_show_as_a_ring_and_not_one_grey_band() {
    let mut b = Builder::new(root().into(), 1_000);
    for project in 0..500 {
        let dir = b.add_dir(0, format!("p{project}").as_bytes());
        file(&mut b, dir, "a", 10);
    }
    let map = Map::new(Arc::new(vec![b.finish()]));
    let arcs = map.arcs(0, 2, 0.004);
    let first: Vec<_> = arcs.iter().filter(|a| a.level == 1).collect();
    // The largest are drawn however thin, and the others are summed.
    assert_eq!(first.len(), 121);
    assert_eq!(first[120].item, Item::Rest { folder: 0, count: 380 });
    assert!((first[120].end - 1.0).abs() < 1e-9);
}

#[test]
fn a_small_scanned_place_still_has_its_own_slice() {
    // A network share is often tiny beside the computer's own disks.
    let scan = |root: &str, size| {
        let mut b = Builder::new(root.into(), 1);
        let file = NewFile { name: b"a.mov", size, modified: 0, codec: 0 };
        b.add_file(0, file);
        b.finish()
    };
    let map = Map::new(Arc::new(vec![scan("/big", 1_000_000_000), scan("/share", 1_000)]));
    let slices = map.arcs(0, 4, 0.004);
    let share = child(&map, 0, "/share");
    let own = slices.iter().find(|s| s.item == Item::Folder(share)).expect("its own slice");
    assert_eq!(own.size, 1_000);
    assert!(own.end - own.start > 0.01, "wide enough to see and click");
    let level_one: f64 = slices.iter().filter(|s| s.level == 1).map(|s| s.end - s.start).sum();
    assert!((level_one - 1.0).abs() < 1e-9, "the ring is still one whole turn");
    // What is inside the small place stays within its slice.
    let inside = slices.iter().filter(|s| s.level == 2 && s.start >= own.start);
    assert!(inside.clone().count() == 1 && inside.clone().all(|s| s.end <= own.end + 1e-9));
}

#[test]
fn a_local_scan_is_refreshed_and_keeps_the_name_it_was_given() {
    let s = Scan::new();
    s.run(false, false).unwrap();
    let mut index = s.indexes().remove(0);
    index.typed = b"as it was typed".to_vec();
    Store { folder: s.keep.path().join("data") }.save(&index).unwrap();
    fs::write(s.media().join("b.txt"), "new").unwrap();
    let roots = job::refreshable(&s.indexes(), &Volumes::current().unwrap());
    assert_eq!(roots.len(), 1);
    let done = s.refresh(&roots[0]).unwrap();
    assert_eq!(done.index.files.len(), 2);
    assert_eq!(done.index.typed, b"as it was typed");
}

/// The rule that matters most: nothing on a network drive is read unasked.
#[test]
fn network_scans_and_drives_that_changed_are_never_refreshed() {
    let s = Scan::new();
    s.run(false, false).unwrap();
    let volumes = Volumes::current().unwrap();
    let with = |change: &dyn Fn(&mut Index)| {
        let mut index = s.indexes().remove(0);
        change(&mut index);
        job::refreshable(&[index], &volumes).len()
    };
    assert_eq!(with(&|_| {}), 1);
    assert_eq!(with(&|i| i.network = true), 0, "it was a network drive");
    assert_eq!(with(&|i| i.drives = vec![b"/gone".to_vec()]), 0, "its drive is not there now");

    let mut shared = volumes.clone();
    let here = shared.containing(&s.media()).unwrap().path.clone();
    shared.drives.push(drabscan::volumes::Drive {
        path: here,
        kind: drabscan::volumes::Kind::Network,
        source: "//nas.example/media".into(),
    });
    assert!(job::refreshable(&s.indexes(), &shared).is_empty(), "a share is there now");
}

#[test]
fn a_scan_inside_another_one_is_refreshed_with_it() {
    let s = Scan::new();
    s.run(false, false).unwrap();
    let outer = s.indexes().remove(0);
    let mut inner = Builder::new([&*outer.root, b"/deep"].concat(), 2_000).finish();
    inner.drives = outer.drives.clone();
    let root = outer.root.clone();
    let roots = job::refreshable(&[inner, outer], &Volumes::current().unwrap());
    assert_eq!(roots.len(), 1);
    assert_eq!(roots[0].as_os_str().as_encoded_bytes(), root);
}

/// Two USB disks can take turns at one drive letter.
#[test]
fn a_refresh_does_not_replace_the_scan_of_another_disk() {
    let s = Scan::new();
    s.run(false, false).unwrap();
    fs::remove_file(s.media().join("a.txt")).unwrap();
    fs::write(s.media().join("other.txt"), "another disk").unwrap();
    fs::create_dir(s.media().join("System Volume Information")).unwrap();
    let failed = s.refresh(&s.media()).unwrap_err();
    assert!(failed.message.contains("another disk") && failed.can_replace, "{}", failed.message);
    assert_eq!(s.indexes()[0].file_name(0), b"a.txt");
    // A person who asks for it gets it.
    assert_eq!(s.run(false, false).unwrap().index.file_name(0), b"other.txt");
}

#[test]
fn a_refresh_never_starts_on_a_folder_that_was_not_scanned() {
    let s = Scan::new();
    assert!(s.refresh(&s.media()).is_err());
    assert_eq!(s.saved(), 0);
}

#[test]
fn a_local_drive_says_how_full_it_is_and_a_network_drive_is_not_asked() {
    use drabscan::volumes::{Drive, Kind};
    let volumes = Volumes::current().unwrap();
    let here = volumes.containing(&std::env::temp_dir()).unwrap().clone();
    let room = volumes.room(&Drive { kind: Kind::Local, ..here.clone() }).expect("room");
    assert!(room.total > 0 && room.free <= room.total, "{room:?}");
    let share = Drive { kind: Kind::Network, ..here.clone() };
    assert_eq!(volumes.room(&share), None);
    // A disk hidden under a share: asking for it would ask the share.
    let hidden = Volumes { drives: vec![here.clone(), share] };
    assert_eq!(hidden.room(&here), None);
}

#[test]
fn a_folder_in_the_ring_is_found_again_by_its_path() {
    let map = map();
    let sub = child(&map, child(&map, 0, "Big"), "sub");
    assert_eq!(map.find(&map.path(sub).unwrap()), Some(sub));
    assert_eq!(map.find(root().as_bytes()), Some(0));
    assert_eq!(map.find(b"/no such place"), None);
}

/// A share can be scanned through a link in a local folder. It is still a share.
#[test]
fn a_share_never_counts_as_a_scan_of_a_local_drive() {
    use drabscan::volumes::{Drive, Kind};
    let drive = |path: &str, kind| Drive { path: path.into(), kind, source: "made up".into() };
    let mut linked = Builder::new(b"/nas/media".to_vec(), 1_000).finish();
    linked.network = true;
    linked.typed = b"/home/films".to_vec();
    linked.drives = vec![b"/nas".to_vec()];
    let mut volumes =
        Volumes { drives: vec![drive("/", Kind::Local), drive("/nas", Kind::Network)] };
    let scans = [linked];
    let rows = job::drive_list(&scans, &volumes);
    assert!(rows[0].scans.is_empty(), "{:?}", rows[0]);
    assert_eq!(rows[0].status, job::Status::NotScanned);
    assert_eq!(rows[1].scans, [std::path::PathBuf::from("/home/films")]);
    assert!(job::off_list(&scans, &volumes).is_empty());
    // Unmounted, its folder is on the local drive, and its scan is not.
    volumes.drives.pop();
    assert!(job::drive_list(&scans, &volumes)[0].scans.is_empty());
    assert_eq!(job::off_list(&scans, &volumes).len(), 1);
}

/// A scan of a folder can hold files of a disk that is mounted in it. Without
/// the disk, a new scan would lose them.
#[test]
fn a_scan_waits_while_one_of_its_disks_is_not_connected() {
    let s = Scan::new();
    s.run(false, false).unwrap();
    let mut index = s.indexes().remove(0);
    index.drives.push(b"/gone".to_vec());
    assert!(job::refreshable(&[index], &Volumes::current().unwrap()).is_empty());
    let mut index = s.indexes().remove(0);
    index.drives.push(b"/gone".to_vec());
    Store { folder: s.keep.path().join("data") }.save(&index).unwrap();
    let failed = s.refresh(&s.media()).unwrap_err();
    assert!(failed.can_replace && failed.message.contains("not connected"), "{}", failed.message);
}
