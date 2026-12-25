//! Renaming, copying, moving and the Trash, only ever on throwaway files.

use drabscan::volumes::{Drive, Kind, Volumes};
use drabscan_window::changes::{
    Bin, Binned, Care, Change, Checked, Did, Done, Item, Step, check, run,
};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, Ordering};

/// A bin that is only a list, or that refuses everything.
#[derive(Default)]
struct Pretend {
    taken: Mutex<Vec<PathBuf>>,
    refuses: bool,
    /// As when Windows was told to delete something too big for the bin.
    for_good: bool,
}

impl Bin for Pretend {
    fn take(&self, path: &Path) -> Result<Binned, String> {
        if self.refuses {
            return Err("this drive has no bin".into());
        }
        self.taken.lock().unwrap().push(path.into());
        Ok(if self.for_good { Binned::ForGood } else { Binned::InBin })
    }
}

struct Place {
    _keep: tempfile::TempDir,
    top: PathBuf,
    care: Care,
    bin: Pretend,
}

impl Place {
    fn new() -> Place {
        let keep = tempfile::tempdir().unwrap();
        let top = drabscan::volumes::resolve(keep.path()).unwrap();
        for folder in ["from/deep", "to", "nas", "data"] {
            fs::create_dir_all(top.join(folder)).unwrap();
        }
        for (file, words) in [("from/a.mov", "first"), ("from/b.mov", "second")] {
            fs::write(top.join(file), words).unwrap();
        }
        fs::write(top.join("from/deep/c.txt"), "third").unwrap();
        let mut volumes = Volumes::current().unwrap();
        let nas = Drive { path: top.join("nas"), kind: Kind::Network, source: "//nas/x".into() };
        volumes.drives.push(nas);
        let care = Care::with(volumes, vec![top.join("data")]);
        Place { _keep: keep, top, care, bin: Pretend::default() }
    }

    fn at(&self, path: &str) -> PathBuf {
        // Step by step, so that Windows gets its own separators.
        path.split('/').filter(|step| !step.is_empty()).fold(self.top.clone(), |p, s| p.join(s))
    }

    fn check(&self, change: Change, paths: &[&str]) -> Checked {
        let item = |path: &&str| {
            let path = self.at(path);
            Item { folder: path.is_dir(), bytes: None, path }
        };
        check(change, paths.iter().map(item).collect(), &self.care)
    }

    fn run(&self, checked: &Checked, keep_both: bool) -> Vec<Done> {
        let cancel = AtomicBool::new(false);
        run(checked, keep_both, &self.care, &self.bin, &cancel, &mut |_| {})
    }

    fn change(&self, change: Change, paths: &[&str]) -> Vec<Done> {
        self.run(&self.check(change, paths), false)
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.at(path)).unwrap()
    }

    fn names(&self, folder: &str) -> Vec<String> {
        let entries = fs::read_dir(self.at(folder)).unwrap();
        let mut names: Vec<_> =
            entries.map(|e| e.unwrap().file_name().into_string().unwrap()).collect();
        names.sort();
        names
    }
}

fn renamed(to: &str) -> Change {
    Change::Rename(to.into())
}

#[test]
fn a_file_and_a_folder_get_a_new_name() {
    let p = Place::new();
    let done = p.change(renamed("z.mov"), &["from/a.mov"]);
    assert_eq!(done[0].result, Ok(Did::Renamed(p.at("from/z.mov"))));
    assert_eq!(p.read("from/z.mov"), "first");
    p.change(renamed("deeper"), &["from/deep"]);
    assert_eq!(p.names("from"), ["b.mov", "deeper", "z.mov"]);
}

#[test]
fn a_new_name_that_is_taken_changes_nothing() {
    let p = Place::new();
    assert!(p.check(renamed("b.mov"), &["from/a.mov"]).ready.is_empty());
    // Taken only after the question was asked.
    let checked = p.check(renamed("new.mov"), &["from/a.mov"]);
    fs::write(p.at("from/new.mov"), "someone else's").unwrap();
    assert!(p.run(&checked, false)[0].result.is_err());
    assert!(p.run(&checked, true)[0].result.is_err());
    assert_eq!(p.read("from/new.mov"), "someone else's");
    assert_eq!(p.read("from/a.mov"), "first");
}

#[test]
fn a_name_can_change_only_its_case() {
    let p = Place::new();
    let done = p.change(renamed("A.mov"), &["from/a.mov"]);
    assert!(done[0].result.is_ok(), "{done:?}");
    assert_eq!(p.names("from"), ["A.mov", "b.mov", "deep"]);
}

#[test]
fn a_name_that_leads_elsewhere_is_refused() {
    let p = Place::new();
    for name in ["", " ", ".", "..", "../out.mov", "deep/a.mov", "a\0b"] {
        assert!(p.check(renamed(name), &["from/a.mov"]).ready.is_empty(), "{name:?}");
    }
    #[cfg(windows)]
    for name in ["a:b", "a\\b", "what?", "dot.", "space ", "NUL", "com1.txt"] {
        assert!(p.check(renamed(name), &["from/a.mov"]).ready.is_empty(), "{name:?}");
    }
}

#[test]
fn a_new_ending_is_pointed_out() {
    let p = Place::new();
    assert!(p.check(renamed("z.mov"), &["from/a.mov"]).notes.is_empty());
    let notes = p.check(renamed("a.txt"), &["from/a.mov"]).notes;
    assert!(notes[0].contains(".mov") && notes[0].contains(".txt"), "{notes:?}");
}

#[test]
fn a_copy_keeps_the_original_its_folders_and_its_date() {
    let p = Place::new();
    let old = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(1_500_000_000);
    let file = fs::File::options().write(true).open(p.at("from/deep/c.txt")).unwrap();
    file.set_modified(old).unwrap();
    drop(file);
    let done = p.change(Change::Copy(p.at("to")), &["from/a.mov", "from/deep"]);
    assert_eq!(done[0].result, Ok(Did::Copied(p.at("to/a.mov"))));
    assert_eq!(done[1].result, Ok(Did::Copied(p.at("to/deep"))));
    assert_eq!((p.read("to/a.mov"), p.read("from/a.mov")), ("first".into(), "first".into()));
    assert_eq!(fs::metadata(p.at("to/deep/c.txt")).unwrap().modified().unwrap(), old);
    assert_eq!(p.names("to"), ["a.mov", "deep"], "nothing half made is left");
}

#[test]
fn a_taken_name_is_left_alone_or_both_are_kept() {
    let p = Place::new();
    fs::write(p.at("to/a.mov"), "was here").unwrap();
    for change in [Change::Copy(p.at("to")), Change::Move(p.at("to"))] {
        let checked = p.check(change, &["from/a.mov"]);
        assert!(checked.ready[0].taken);
        assert!(p.run(&checked, false)[0].result.is_err());
        assert_eq!(p.names("to"), ["a.mov"]);
        assert_eq!(p.read("from/a.mov"), "first");
    }
    let checked = p.check(Change::Move(p.at("to")), &["from/a.mov"]);
    assert_eq!(p.run(&checked, true)[0].result, Ok(Did::Moved(p.at("to/a (2).mov"))));
    assert_eq!((p.read("to/a.mov"), p.read("to/a (2).mov")), ("was here".into(), "first".into()));
}

#[test]
fn a_copy_beside_the_original_gets_another_name() {
    let p = Place::new();
    let checked = p.check(Change::Copy(p.at("from")), &["from/a.mov", "from/deep"]);
    p.run(&checked, true);
    assert_eq!(p.names("from"), ["a (2).mov", "a.mov", "b.mov", "deep", "deep (2)"]);
}

#[test]
fn two_of_one_name_do_not_replace_each_other() {
    let p = Place::new();
    fs::write(p.at("from/deep/a.mov"), "other").unwrap();
    let done = p.change(Change::Move(p.at("to")), &["from/a.mov", "from/deep/a.mov"]);
    assert!(done[0].result.is_ok() && done[1].result.is_err());
    assert_eq!((p.read("to/a.mov"), p.read("from/deep/a.mov")), ("first".into(), "other".into()));
}

#[test]
fn a_move_on_one_drive_needs_no_bin() {
    let p = Place::new();
    let done = p.change(Change::Move(p.at("to")), &["from/a.mov", "from/deep"]);
    assert_eq!(done[0].result, Ok(Did::Moved(p.at("to/a.mov"))));
    assert_eq!(p.read("to/deep/c.txt"), "third");
    assert_eq!(p.names("from"), ["b.mov"]);
    assert!(p.bin.taken.lock().unwrap().is_empty());
}

#[test]
fn a_folder_does_not_go_into_itself_nor_to_where_it_is() {
    let p = Place::new();
    for change in [Change::Copy(p.at("from/deep")), Change::Move(p.at("from/deep"))] {
        let checked = p.check(change, &["from"]);
        assert!(checked.ready.is_empty(), "{:?}", checked.refused);
    }
    assert!(p.check(Change::Move(p.at("from")), &["from/a.mov"]).ready.is_empty());
    assert!(p.check(Change::Move(p.at("nowhere")), &["from/a.mov"]).ready.is_empty());
}

#[test]
fn what_lies_in_a_chosen_folder_goes_with_it_once() {
    let p = Place::new();
    let checked = p.check(Change::Trash, &["from/deep/c.txt", "from/deep", "from/a.mov"]);
    let ready: Vec<_> = checked.ready.iter().map(|r| r.item.path.clone()).collect();
    assert_eq!(ready, [p.at("from/deep"), p.at("from/a.mov")]);
}

#[test]
fn the_bin_gets_what_was_confirmed() {
    let p = Place::new();
    let done = p.change(Change::Trash, &["from/a.mov", "from/deep"]);
    assert!(done.iter().all(|d| d.result == Ok(Did::Trashed)), "{done:?}");
    assert_eq!(*p.bin.taken.lock().unwrap(), [p.at("from/a.mov"), p.at("from/deep")]);
}

#[test]
fn a_file_that_changed_after_the_question_is_left_alone() {
    let p = Place::new();
    let checked = p.check(Change::Trash, &["from/a.mov", "from/b.mov"]);
    fs::write(p.at("from/a.mov"), "now something else").unwrap();
    fs::remove_file(p.at("from/b.mov")).unwrap();
    let done = p.run(&checked, false);
    assert!(done.iter().all(|d| d.result.is_err()), "{done:?}");
    assert!(p.bin.taken.lock().unwrap().is_empty());
}

#[test]
fn what_the_scan_remembers_wrongly_is_refused() {
    let p = Place::new();
    let gone = Item { path: p.at("from/gone.mov"), folder: false, bytes: None };
    let was_file = Item { path: p.at("from/deep"), folder: false, bytes: None };
    let checked = check(Change::Trash, vec![gone, was_file], &p.care);
    assert_eq!((checked.ready.len(), checked.refused.len()), (0, 2));
}

#[test]
fn nothing_on_a_network_drive_is_deleted() {
    let p = Place::new();
    fs::write(p.at("nas/show.mov"), "shared").unwrap();
    let checked = p.check(Change::Trash, &["nas/show.mov"]);
    assert!(checked.ready.is_empty());
    assert!(checked.refused[0].1.contains("network drive"), "{:?}", checked.refused);
    // Not even if it was a local one when the question was asked.
    let mut local = Place::new();
    let checked = local.check(Change::Trash, &["from/a.mov"]);
    let share = Drive { path: local.at("from"), kind: Kind::Network, source: "//nas/late".into() };
    local.care.volumes.drives.push(share);
    assert!(local.run(&checked, false)[0].result.is_err());
    assert!(local.bin.taken.lock().unwrap().is_empty());
}

#[test]
fn a_change_on_a_network_drive_is_pointed_out() {
    let p = Place::new();
    fs::write(p.at("nas/show.mov"), "shared").unwrap();
    let says = |checked: Checked| checked.notes.iter().any(|n| n.contains("network drive"));
    assert!(says(p.check(renamed("b.mov"), &["nas/show.mov"])));
    assert!(says(p.check(Change::Copy(p.at("nas")), &["from/a.mov"])));
    assert!(!says(p.check(Change::Copy(p.at("to")), &["from/a.mov"])));
}

#[test]
fn a_drive_a_home_and_what_drabscan_keeps_stay_where_they_are() {
    let p = Place::new();
    // `top` holds both the pretend share and drabscan's own folder.
    for path in ["data", "nas", ""] {
        for change in [Change::Trash, Change::Move(p.at("to")), renamed("other")] {
            assert!(p.check(change, &[path]).ready.is_empty(), "{path}");
        }
    }
    let care = Care::current(&p.at("data")).unwrap();
    let mut never = vec![PathBuf::from(if cfg!(windows) { "C:\\" } else { "/" })];
    never.extend(std::env::home_dir());
    never.push(if cfg!(windows) { "C:\\Windows\\System32" } else { "/usr/bin" }.into());
    for path in never {
        let item = Item { path: path.clone(), folder: true, bytes: None };
        assert!(check(Change::Trash, vec![item], &care).ready.is_empty(), "{path:?}");
    }
}

#[cfg(unix)]
#[test]
fn links_are_copied_as_links_and_never_followed() {
    let p = Place::new();
    std::os::unix::fs::symlink("../a.mov", p.at("from/deep/link")).unwrap();
    p.change(Change::Copy(p.at("to")), &["from/deep"]);
    assert_eq!(fs::read_link(p.at("to/deep/link")).unwrap(), Path::new("../a.mov"));
    // One that took the place of a scanned folder is not acted on.
    std::os::unix::fs::symlink(p.at("from"), p.at("fake")).unwrap();
    assert!(p.check(Change::Trash, &["fake"]).ready.is_empty());
}

#[cfg(unix)]
#[test]
fn a_folder_that_cannot_be_copied_whole_leaves_nothing_behind() {
    let p = Place::new();
    let made = std::process::Command::new("mkfifo").arg(p.at("from/deep/pipe")).status().unwrap();
    assert!(made.success());
    let done = p.change(Change::Copy(p.at("to")), &["from/deep"]);
    assert!(done[0].result.is_err());
    assert!(p.names("to").is_empty());
}

#[test]
fn stopping_leaves_no_half_copy_and_does_not_start_the_rest() {
    let p = Place::new();
    let checked = p.check(Change::Copy(p.at("to")), &["from/a.mov", "from/b.mov"]);
    let cancel = AtomicBool::new(false);
    let mut stop = |step: Step| {
        if matches!(step, Step::Started(1, _)) {
            cancel.store(true, Ordering::Relaxed);
        }
    };
    let done = run(&checked, false, &p.care, &p.bin, &cancel, &mut stop);
    assert!(done[0].result.is_ok() && done[1].result.is_err());
    assert_eq!(p.names("to"), ["a.mov"]);
}

/// Copies `from`, and lets `meddle` loose once all of it has been read.
fn meddled(p: &Place, change: Change, meddle: impl Fn(&Place)) -> Vec<Done> {
    let checked = p.check(change, &["from"]);
    let cancel = AtomicBool::new(false);
    let mut step = |step: Step| {
        if matches!(step, Step::Copied(_)) {
            meddle(p);
        }
    };
    run(&checked, false, &p.care, &p.bin, &cancel, &mut step)
}

#[test]
fn work_saved_during_a_copy_is_never_missed() {
    type Meddle = fn(&Place);
    let edits: [(&str, Meddle); 4] = [
        ("an edit", |p| fs::write(p.at("from/deep/c.txt"), "newer work").unwrap()),
        ("a new file", |p| fs::write(p.at("from/deep/new.txt"), "newer work").unwrap()),
        ("a file less", |p| drop(fs::remove_file(p.at("from/deep/c.txt")))),
        ("a folder less", |p| drop(fs::remove_dir_all(p.at("from/deep")))),
    ];
    for (what, meddle) in edits {
        let p = Place::new();
        let done = meddled(&p, Change::Copy(p.at("to")), meddle);
        assert!(done[0].result.is_err(), "{what}: {done:?}");
        assert!(p.names("to").is_empty(), "{what}");
    }
}

#[test]
fn each_result_is_told_as_it_happens() {
    let p = Place::new();
    let checked = p.check(Change::Trash, &["from/a.mov", "from/b.mov"]);
    let cancel = AtomicBool::new(false);
    let mut heard = Vec::new();
    let mut step = |step: Step| match step {
        Step::Started(at, _) => heard.push(format!("start {at}")),
        Step::Ended(done) => heard.push(format!("end {}", done.result.is_ok())),
        Step::Copied(_) => {}
    };
    run(&checked, false, &p.care, &p.bin, &cancel, &mut step);
    assert_eq!(heard, ["start 0", "end true", "start 1", "end true"]);
}

#[test]
fn what_windows_deleted_for_good_is_not_said_to_be_in_the_bin() {
    let mut p = Place::new();
    p.bin.for_good = true;
    let done = p.change(Change::Trash, &["from/a.mov"]);
    assert_eq!(done[0].result, Ok(Did::DeletedForGood));
}

/// Two files whose names differ in case alone, where the disk can hold both.
#[test]
fn another_file_that_differs_only_in_case_is_not_replaced() {
    let p = Place::new();
    let strict = p.at("strict");
    fs::create_dir(&strict).unwrap();
    #[cfg(windows)]
    {
        let mut ask = std::process::Command::new("fsutil");
        ask.args(["file", "setCaseSensitiveInfo"]).arg(&strict).arg("enable");
        let answer = ask.output().unwrap();
        println!("fsutil: {}", String::from_utf8_lossy(&answer.stdout));
    }
    fs::write(strict.join("a.mov"), "lower").unwrap();
    // Taken when asked, and taken only afterwards.
    let before = p.check(renamed("A.mov"), &["strict/a.mov"]);
    fs::write(strict.join("A.mov"), "upper").unwrap();
    if fs::read_to_string(strict.join("a.mov")).unwrap() != "lower" {
        // GitHub's Windows can, and there the test has to count.
        let must = cfg!(windows) && std::env::var_os("GITHUB_ACTIONS").is_some();
        assert!(!must, "the folder does not tell case apart");
        return;
    }
    assert!(p.check(renamed("A.mov"), &["strict/a.mov"]).ready.is_empty());
    assert!(p.run(&before, false)[0].result.is_err());
    let read = |name: &str| fs::read_to_string(strict.join(name)).unwrap();
    assert_eq!((read("a.mov"), read("A.mov")), ("lower".into(), "upper".into()));
}

#[cfg(unix)]
#[test]
fn a_read_only_folder_is_copied_and_cleaned_up() {
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path, mode| fs::set_permissions(p, fs::Permissions::from_mode(mode)).unwrap();
    let p = Place::new();
    mode(&p.at("from/deep"), 0o555);
    // It fails after everything was copied, so all of the copy has to go.
    let edit = |p: &Place| fs::write(p.at("from/deep/c.txt"), "newer work").unwrap();
    let done = meddled(&p, Change::Copy(p.at("to")), edit);
    assert!(done[0].result.is_err() && p.names("to").is_empty(), "{done:?}");
    let done = p.change(Change::Copy(p.at("to")), &["from"]);
    assert!(done[0].result.is_ok(), "{done:?}");
    let copied = fs::metadata(p.at("to/from/deep")).unwrap();
    assert_eq!(copied.permissions().mode() & 0o777, 0o555);
    let original = fs::metadata(p.at("from/deep")).unwrap();
    assert_eq!(copied.modified().unwrap(), original.modified().unwrap());
    for folder in ["from/deep", "to/from/deep"] {
        mode(&p.at(folder), 0o755);
    }
}

#[cfg(target_os = "linux")]
#[test]
fn a_file_with_holes_stays_small() {
    use std::io::{Seek, SeekFrom, Write};
    use std::os::unix::fs::MetadataExt;
    let p = Place::new();
    let mut file = fs::File::create(p.at("from/holes.img")).unwrap();
    file.seek(SeekFrom::Start(20_000_000)).unwrap();
    file.write_all(b"end").unwrap();
    file.set_len(40_000_000).unwrap();
    drop(file);
    p.change(Change::Copy(p.at("to")), &["from/holes.img"]);
    let copy = fs::metadata(p.at("to/holes.img")).unwrap();
    assert_eq!(copy.len(), 40_000_000);
    assert!(copy.blocks() * 512 < 5_000_000, "{}", copy.blocks());
    assert!(fs::read(p.at("to/holes.img")).unwrap() == fs::read(p.at("from/holes.img")).unwrap());
}

/// Needs a second real drive, which Linux always has in /dev/shm.
#[cfg(target_os = "linux")]
mod another_drive {
    use super::*;
    use drabscan_window::changes::Original;

    fn there() -> Option<tempfile::TempDir> {
        use std::os::unix::fs::MetadataExt;
        let there = tempfile::tempdir_in("/dev/shm").ok()?;
        let here = tempfile::tempdir().unwrap();
        let dev = |p: &Path| fs::metadata(p).unwrap().dev();
        (dev(there.path()) != dev(here.path())).then_some(there)
    }

    #[test]
    fn a_move_copies_and_then_bins_the_original() {
        let (p, Some(there)) = (Place::new(), there()) else { return };
        let checked = p.check(Change::Move(there.path().into()), &["from/a.mov", "from/deep"]);
        assert!(checked.notes.iter().any(|n| n.contains("another drive")), "{:?}", checked.notes);
        let done = p.run(&checked, false);
        let to = there.path().join("a.mov");
        assert_eq!(done[0].result, Ok(Did::MovedByCopy(to.clone(), Original::InBin)));
        assert_eq!(fs::read_to_string(to).unwrap(), "first");
        assert_eq!(*p.bin.taken.lock().unwrap(), [p.at("from/a.mov"), p.at("from/deep")]);
    }

    #[test]
    fn newer_work_is_never_binned_with_the_original() {
        let (p, Some(there)) = (Place::new(), there()) else { return };
        let edit = |p: &Place| fs::write(p.at("from/deep/c.txt"), "newer work").unwrap();
        let done = meddled(&p, Change::Move(there.path().into()), edit);
        assert!(done[0].result.is_err(), "{done:?}");
        assert_eq!(p.read("from/deep/c.txt"), "newer work");
        assert!(p.bin.taken.lock().unwrap().is_empty());
        assert_eq!(fs::read_dir(there.path()).unwrap().count(), 0);
    }

    #[test]
    fn an_original_that_no_bin_takes_stays() {
        let (mut p, Some(there)) = (Place::new(), there()) else { return };
        p.bin.refuses = true;
        let done = p.change(Change::Move(there.path().into()), &["from/a.mov"]);
        assert!(
            matches!(&done[0].result, Ok(Did::MovedByCopy(_, Original::Stays(why))) if why.contains("no bin"))
        );
        assert_eq!(p.read("from/a.mov"), "first");
    }

    #[test]
    fn an_original_on_a_network_drive_is_never_binned() {
        let (p, Some(there)) = (Place::new(), there()) else { return };
        fs::write(p.at("nas/show.mov"), "shared").unwrap();
        let done = p.change(Change::Move(there.path().into()), &["nas/show.mov"]);
        assert!(matches!(&done[0].result, Ok(Did::MovedByCopy(_, Original::Stays(_)))), "{done:?}");
        assert_eq!(p.read("nas/show.mov"), "shared");
        assert!(p.bin.taken.lock().unwrap().is_empty());
    }
}

/// The system's own Trash. On Linux it is a throwaway one.
#[cfg(target_os = "linux")]
#[test]
fn the_linux_trash_can_put_things_back() {
    use drabscan_window::trash::Trash;
    let p = Place::new();
    let bin = Trash { data_home: p.at("home") };
    fs::write(p.at("from/50% é.mov"), "odd").unwrap();
    fs::create_dir(p.at("from/deep/again")).unwrap();
    bin.take(&p.at("from/50% é.mov")).unwrap();
    bin.take(&p.at("from/deep")).unwrap();
    fs::create_dir(p.at("from/deep")).unwrap();
    bin.take(&p.at("from/deep")).unwrap();
    assert_eq!(p.names("from"), ["a.mov", "b.mov"]);
    assert_eq!(p.names("home/Trash/files"), ["50% é.mov", "deep", "deep (2)"]);
    let info = p.read("home/Trash/info/50% é.mov.trashinfo");
    let path = format!("Path={}/from/50%25%20%C3%A9.mov\n", p.top.display());
    assert!(info.starts_with("[Trash Info]\n") && info.contains(&path), "{info}");
    let date = info.lines().find_map(|l| l.strip_prefix("DeletionDate=")).unwrap();
    assert!(date.len() == 19 && date.as_bytes()[10] == b'T', "{date}");
}

/// On another drive than the home folder the Trash is on that drive, so that
/// nothing is copied and nothing is lost.
#[cfg(target_os = "linux")]
#[test]
fn another_drive_has_a_trash_of_its_own() {
    use drabscan_window::trash::Trash;
    use std::os::unix::fs::MetadataExt;
    let p = Place::new();
    let Ok(there) = tempfile::tempdir_in("/dev/shm") else { return };
    let dev = |path: &Path| fs::metadata(path).unwrap().dev();
    if dev(there.path()) == dev(&p.top) {
        return;
    }
    let file = there.path().join("drabscan made up.mov");
    fs::write(&file, "made up").unwrap();
    Trash { data_home: p.at("home") }.take(&file).unwrap();
    assert!(!file.exists());
    let own = PathBuf::from(format!("/dev/shm/.Trash-{}", dev_owner(there.path())));
    let info = own.join("info/drabscan made up.mov.trashinfo");
    let told = fs::read_to_string(&info).unwrap();
    let relative = there.path().file_name().unwrap().to_str().unwrap();
    assert!(told.contains(&format!("Path={relative}/drabscan%20made%20up.mov\n")), "{told}");
    fs::remove_file(own.join("files/drabscan made up.mov")).unwrap();
    fs::remove_file(info).unwrap();
}

#[cfg(target_os = "linux")]
fn dev_owner(path: &Path) -> u32 {
    std::os::unix::fs::MetadataExt::uid(&fs::metadata(path).unwrap())
}

/// Puts one small made-up file in the real Recycle Bin or Trash.
#[cfg(any(windows, target_os = "macos"))]
#[test]
fn the_system_takes_a_file_and_a_folder() {
    let p = Place::new();
    let bin = drabscan_window::trash::of_this_system();
    let odd = p.at("from/drabscan made up é.txt");
    fs::write(&odd, "made up").unwrap();
    bin.take(&odd).unwrap();
    assert!(!odd.exists());
    bin.take(&p.at("from/deep")).unwrap();
    assert!(!p.at("from/deep").exists());
    assert!(bin.take(&p.at("from/gone.txt")).is_err());
}
