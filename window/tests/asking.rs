//! Changing files from the window: nothing happens without a yes.

use drabscan::index::Store;
use drabscan_window::app::{App, Tab, View};
use drabscan_window::changes::Bin;
use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// A folder of its own in place of the real Trash.
struct Aside(PathBuf);

impl Bin for Aside {
    fn take(&self, path: &Path) -> Result<(), String> {
        fs::create_dir_all(&self.0).unwrap();
        fs::rename(path, self.0.join(path.file_name().unwrap())).map_err(|e| e.to_string())
    }
}

fn settle(window: &mut Harness<'static, App>) {
    let start = Instant::now();
    loop {
        window.step();
        if !window.state().busy() {
            break;
        }
        assert!(start.elapsed() < Duration::from_secs(60), "still busy");
        std::thread::sleep(Duration::from_millis(5));
    }
    window.run_steps(3);
}

struct Setup {
    keep: tempfile::TempDir,
    window: Harness<'static, App>,
}

impl Setup {
    /// The Files view of three files in one scanned folder, largest first, which
    /// is also A to Z.
    fn new() -> Setup {
        let keep = tempfile::tempdir().unwrap();
        fs::create_dir_all(keep.path().join("media")).unwrap();
        fs::create_dir_all(keep.path().join("other")).unwrap();
        for (name, blocks) in [("a.txt", 3), ("b.txt", 2), ("c.txt", 1)] {
            let words = name.repeat(blocks * 5000);
            fs::write(keep.path().join("media").join(name), words).unwrap();
        }
        let store = Store { folder: keep.path().join("data") };
        let bin = Arc::new(Aside(keep.path().join("bin")));
        let window = Harness::builder()
            .with_size([1280.0, 800.0])
            .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store).with_bin(bin));
        let mut s = Setup { keep, window };
        settle(&mut s.window);
        let media = s.at("media");
        s.window.state_mut().scan(vec![media], false);
        settle(&mut s.window);
        s.window.state_mut().set_view(View::Files);
        s.window.state_mut().show(Tab::Find);
        settle(&mut s.window);
        assert_eq!(s.window.state().found(), 3);
        s
    }

    fn at(&self, path: &str) -> PathBuf {
        self.keep.path().join(path)
    }

    fn there(&self, path: &str) -> bool {
        self.at(path).exists()
    }

    fn click(&mut self, label: &str) {
        self.window.get_by_label(label).click();
        self.window.run_steps(3);
        settle(&mut self.window);
    }

    fn row(&mut self, name: &str, held: Modifiers) {
        let label = format!("{name}, ");
        self.window.get_by_label_contains(&label).click_modifiers(held);
        self.window.run_steps(3);
    }

    fn press(&mut self, key: Key) {
        self.window.key_press(key);
        self.window.run_steps(3);
        settle(&mut self.window);
    }

    fn says(&self, words: &str) -> bool {
        self.window.query_all_by_label_contains(words).next().is_some()
    }

    fn chosen(&self) -> Vec<String> {
        let name =
            |p: &Vec<u8>| String::from_utf8_lossy(p).rsplit(['/', '\\']).next().map(String::from);
        let mut names: Vec<_> = self.window.state().selection().iter().filter_map(name).collect();
        names.sort();
        names
    }
}

fn trash() -> String {
    format!("Move to {}…", drabscan_window::changes::BIN)
}

#[test]
fn several_can_be_chosen_as_in_a_file_manager() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    assert_eq!(s.chosen(), ["a.txt"]);
    s.row("c.txt", Modifiers::COMMAND);
    assert_eq!(s.chosen(), ["a.txt", "c.txt"]);
    s.row("a.txt", Modifiers::COMMAND);
    assert_eq!(s.chosen(), ["c.txt"]);
    s.row("b.txt", Modifiers::NONE);
    assert_eq!(s.chosen(), ["b.txt"]);
}

#[test]
fn a_click_with_shift_chooses_all_in_between() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    s.row("c.txt", Modifiers::SHIFT);
    assert_eq!(s.chosen(), ["a.txt", "b.txt", "c.txt"]);
    // The next one starts from the same place.
    s.row("b.txt", Modifiers::SHIFT);
    assert_eq!(s.chosen(), ["a.txt", "b.txt"]);
}

#[test]
fn delete_asks_first_and_a_no_changes_nothing() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    s.press(Key::Delete);
    assert!(s.says("Move “a.txt” to the"));
    s.click("Cancel");
    assert!(s.there("media/a.txt") && !s.there("bin"));
    s.press(Key::Delete);
    s.press(Key::Escape);
    assert!(!s.says("Move “a.txt” to the"));
    assert!(s.there("media/a.txt") && !s.there("bin"));
}

#[test]
fn a_yes_bins_what_was_chosen_and_the_list_follows() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    s.row("b.txt", Modifiers::COMMAND);
    s.click(&trash());
    assert!(s.says("Move 2 items to the"));
    s.window.get_by_label_contains("Yes, move 2").click();
    s.window.run_steps(3);
    settle(&mut s.window);
    assert!(s.there("bin/a.txt") && s.there("bin/b.txt") && s.there("media/c.txt"));
    assert_eq!(s.window.state().found(), 1, "the folder was scanned again");
    let log = fs::read_to_string(s.at("data/drabscan.log")).unwrap();
    assert!(log.contains("a.txt") && log.contains("moved to the"), "{log}");
}

#[test]
fn delete_in_the_search_box_is_for_its_letters() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    s.window.get_by_label("Name").focus();
    s.window.run_steps(2);
    s.press(Key::Delete);
    assert!(!s.says("Move “a.txt” to the"));
}

#[test]
fn a_new_name_is_typed_and_confirmed() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    s.press(Key::F2);
    // The name without its ending is there to be typed over.
    s.window.get_by_label("New name").type_text("harbor");
    s.window.run_steps(3);
    s.click("Next");
    assert!(s.says("Rename “a.txt” to “harbor.txt”?"));
    assert!(s.there("media/a.txt"));
    s.click("Yes, rename it");
    assert!(s.there("media/harbor.txt") && !s.there("media/a.txt"));
    assert_eq!(s.window.state().found(), 3);
    assert!(s.says("harbor.txt, "));
}

#[test]
fn a_taken_name_is_told_and_can_be_kept_beside() {
    let mut s = Setup::new();
    fs::write(s.at("other/a.txt"), "was here").unwrap();
    s.row("a.txt", Modifiers::NONE);
    let other = s.at("other");
    s.window.state_mut().put_into(other.clone(), true);
    settle(&mut s.window);
    assert!(s.says("name taken, left alone"));
    s.click("Where a name is taken, keep both by adding a number");
    s.click("Yes, copy 1");
    assert_eq!(fs::read_to_string(other.join("a.txt")).unwrap(), "was here");
    let copy = fs::read(other.join("a (2).txt")).unwrap();
    assert_eq!(copy, fs::read(s.at("media/a.txt")).unwrap());
    assert!(s.there("media/a.txt"));
}

#[test]
fn what_a_filter_hides_is_not_changed() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    s.row("b.txt", Modifiers::COMMAND);
    s.window.get_by_label("Name").focus();
    s.window.run_steps(2);
    s.window.get_by_label("Name").type_text("b.txt");
    s.window.run_steps(2);
    settle(&mut s.window);
    assert_eq!(s.chosen(), ["b.txt"]);
}

#[test]
fn what_could_not_be_done_is_told() {
    let mut s = Setup::new();
    s.row("a.txt", Modifiers::NONE);
    fs::remove_file(s.at("media/a.txt")).unwrap();
    s.press(Key::Delete);
    assert!(s.says("Nothing was changed") && s.says("is not there any more"));
    s.click("OK");
    assert!(!s.says("Nothing was changed"));
}

/// Draws the question to the file named in DRABSCAN_SHOT, with made-up files.
#[test]
#[ignore]
fn picture() {
    let out = std::env::var_os("DRABSCAN_SHOT").expect("set DRABSCAN_SHOT");
    let keep = tempfile::tempdir().unwrap();
    let media = keep.path().join("Made up projects");
    for (at, name) in ["Harbor Film", "Night Market", "Paper Boats"].iter().enumerate() {
        fs::create_dir_all(media.join(name)).unwrap();
        for take in 1..5 {
            let to = media.join(name).join(format!("{name} take {take}.mov"));
            fs::write(to, vec![0; 400_000 * (take + at)]).unwrap();
        }
    }
    let other = keep.path().join("Archive");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("Night Market take 4.mov"), "was here").unwrap();
    let store = Store { folder: keep.path().join("data") };
    let mut window = Harness::builder()
        .with_size([1100.0, 700.0])
        .wgpu()
        .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store));
    settle(&mut window);
    window.state_mut().scan(vec![media], false);
    settle(&mut window);
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    settle(&mut window);
    window.get_by_label_contains("Night Market take 4.mov, ").click();
    window.run_steps(2);
    window.get_by_label_contains("Night Market take 3.mov, ").click_modifiers(Modifiers::COMMAND);
    window.run_steps(2);
    window.state_mut().put_into(other, false);
    settle(&mut window);
    window.render().unwrap().save(&out).unwrap();
    window.get_by_label("Cancel").click();
    window.run_steps(3);
    let chosen = std::path::Path::new(&out).with_extension("chosen.png");
    window.render().unwrap().save(chosen).unwrap();
}
