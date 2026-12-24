//! Sizes are the room files take on the disk, and not how long they say they are.

use drabscan::index::Index;
use drabscan::report::{self, Selection};
use drabscan::scan::{self, Options, Summary};
use drabscan::volumes::{Drive, Kind, Volumes, resolve};
use std::fs;
use std::path::{Path, PathBuf};

const LONG: u64 = 50_000_000;

fn folder() -> (tempfile::TempDir, PathBuf) {
    let keep = tempfile::tempdir().unwrap();
    let root = resolve(keep.path()).unwrap();
    (keep, root)
}

fn scan_of(root: &Path, volumes: &Volumes, old: Option<&Index>) -> (Index, Summary) {
    scan::run(Options { old, ..Options::new(root, volumes) }).unwrap()
}

fn plain(root: &Path) -> Index {
    scan_of(root, &Volumes::default(), None).0
}

fn network(root: &Path) -> Volumes {
    let source = "//nas.example/media".into();
    Volumes { drives: vec![Drive { path: root.into(), kind: Kind::Network, source }] }
}

fn file(index: &Index, name: &str) -> usize {
    (0..index.files.len()).find(|&f| index.file_name(f) == name.as_bytes()).unwrap()
}

/// A long file that takes little room: sparse, or on Windows compressed.
fn hollow(path: &Path) {
    if cfg!(windows) {
        fs::write(path, vec![0; LONG as usize]).unwrap();
        let done =
            std::process::Command::new("compact").args(["/c", "/f"]).arg(path).output().unwrap();
        assert!(done.status.success(), "{done:?}");
    } else {
        fs::File::create(path).unwrap().set_len(LONG).unwrap();
    }
}

#[test]
fn a_file_with_several_hard_links_counts_once() {
    let (_keep, root) = folder();
    for name in ["b", "a", "c"] {
        fs::create_dir(root.join(name)).unwrap();
    }
    fs::write(root.join("b/two.bin"), [1; 5000]).unwrap();
    fs::hard_link(root.join("b/two.bin"), root.join("a/one.bin")).unwrap();
    fs::hard_link(root.join("b/two.bin"), root.join("c/three.bin")).unwrap();
    fs::write(root.join("c/other.bin"), [1; 5000]).unwrap();
    // Whichever reader is first, the same name counts every time.
    for _ in 0..10 {
        let index = plain(&root);
        assert_eq!((index.files.len(), index.total_size()), (4, 10_000));
        assert_eq!(index.files.size[file(&index, "one.bin")], 5000);
        assert_eq!(index.files.size[file(&index, "two.bin")], 0);
        assert_eq!(index.length(file(&index, "two.bin")), 5000);
        assert_eq!(index.length(file(&index, "one.bin")), 5000);
    }
}

#[test]
fn a_link_whose_other_name_is_outside_the_scan_still_counts() {
    let (_keep, root) = folder();
    fs::create_dir(root.join("in")).unwrap();
    fs::write(root.join("out.bin"), [1; 5000]).unwrap();
    fs::hard_link(root.join("out.bin"), root.join("in/in.bin")).unwrap();
    assert_eq!(plain(&root.join("in")).total_size(), 5000);
}

#[test]
fn a_mostly_empty_file_counts_for_what_it_takes() {
    let (_keep, root) = folder();
    hollow(&root.join("disk.img"));
    fs::write(root.join("full.bin"), [1; 5000]).unwrap();
    let index = plain(&root);
    let disk = file(&index, "disk.img");
    assert!(index.files.size[disk] < LONG / 10, "{}", index.files.size[disk]);
    assert_eq!(index.length(disk), LONG);
    assert_eq!(index.files.size[file(&index, "full.bin")], 5000);

    let selection = Selection::whole(&index);
    let gaps = report::gaps(&selection, &Volumes::default(), true);
    assert_eq!(gaps.no_room, LONG + 5000 - index.total_size());
    assert_eq!(selection.total().0, index.total_size());

    let saved = root.join("index");
    index.save(&saved).unwrap();
    assert_eq!(Index::load(&saved).unwrap(), index);
}

/// Windows takes paths this long only when they are written a certain way.
#[test]
fn a_mostly_empty_file_far_down_counts_the_same() {
    let (_keep, root) = folder();
    hollow(&root.join("disk.img"));
    let deep = (0..6).fold(root.join("in"), |path, _| path.join("a long folder name".repeat(3)));
    let deep = deep.join("end");
    fs::create_dir_all(&deep).unwrap();
    fs::rename(root.join("disk.img"), deep.join("disk.img")).unwrap();
    assert!(deep.as_os_str().len() > 300);
    let index = plain(&root);
    assert_eq!((index.files.len(), index.unread.len()), (1, 0));
    assert!(index.total_size() < LONG / 10, "{}", index.total_size());
}

/// What a server says about room and links is not dependable: some say 0.
#[test]
fn on_a_network_drive_a_file_counts_at_its_full_length() {
    let (_keep, root) = folder();
    hollow(&root.join("disk.img"));
    fs::write(root.join("a.bin"), [1; 5000]).unwrap();
    fs::hard_link(root.join("a.bin"), root.join("b.bin")).unwrap();
    let (index, _) = scan_of(&root, &network(&root), None);
    assert_eq!(index.total_size(), LONG + 10_000);
}

#[test]
fn a_second_name_of_a_media_file_is_not_opened_again_either() {
    let (_keep, root) = folder();
    let sample = Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/prores_hq.mov");
    fs::copy(sample, root.join("a.mov")).unwrap();
    fs::hard_link(root.join("a.mov"), root.join("b.mov")).unwrap();
    let first = plain(&root);
    let (again, summary) = scan_of(&root, &Volumes::default(), Some(&first));
    assert_eq!((summary.opened, summary.reused), (0, 2));
    assert_eq!(again.codec_label(file(&again, "b.mov")), first.codec_label(0));
}

/// Up to 0.4.2 a saved scan held only full lengths. It still opens, so that a
/// new scan can take the codecs from it, and the reports say what it is.
#[test]
fn a_scan_saved_before_sizes_were_room_still_opens_and_says_so() {
    let (_keep, root) = folder();
    fs::write(root.join("a.bin"), [1; 5000]).unwrap();
    let mut index = plain(&root);
    let saved = root.join("index");
    let as_before = |index: &Index| {
        index.save(&saved).unwrap();
        let now = fs::read(&saved).unwrap();
        // The older layout is the same without the last list, empty here.
        let body = &now[16..now.len() - 8];
        let mut hash = crc32fast::Hasher::new();
        hash.update(&4u32.to_le_bytes());
        hash.update(body);
        let head = [&now[..8], &4u32.to_le_bytes(), &hash.finalize().to_le_bytes()].concat();
        fs::write(&saved, [&head, body].concat()).unwrap();
        Index::load(&saved).unwrap()
    };
    let said = |index: &Index| {
        let gaps = report::gaps(&Selection::whole(index), &Volumes::default(), true);
        gaps.full_lengths
    };
    assert!(said(&index).is_empty());
    let older = as_before(&index);
    assert_eq!(older.files, index.files);
    assert_eq!(said(&older), std::slice::from_ref(&index.root));
    // On a network drive nothing changed, so there is nothing to say.
    index.network = true;
    assert!(said(&as_before(&index)).is_empty());
}
