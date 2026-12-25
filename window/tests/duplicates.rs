//! The list of duplicates in the window, with made-up files.

use drabscan::index::Store;
use drabscan_window::app::{App, Tab};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const FIND: &str = "Find duplicates";

struct Setup {
    keep: tempfile::TempDir,
}

impl Setup {
    fn new() -> Setup {
        let s = Setup { keep: tempfile::tempdir().unwrap() };
        s.photo("Trips/harbor.jpg", 7);
        s.photo("Phone/IMG_0001.jpg", 7);
        s.photo("Phone/IMG_0002.jpg", 8);
        s
    }

    fn media(&self) -> PathBuf {
        self.keep.path().join("media")
    }

    fn photo(&self, name: &str, byte: u8) {
        let path = self.media().join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, [byte; 3000]).unwrap();
    }

    fn store(&self) -> Store {
        Store { folder: self.keep.path().join("data") }
    }

    /// A window that shows the tab, over a scan of the photos.
    fn window(&self) -> Harness<'static, App> {
        let store = self.store();
        let mut window = Harness::builder()
            .with_size([1280.0, 800.0])
            .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store));
        settle(&mut window);
        window.state_mut().show(Tab::Duplicates);
        window.run_steps(2);
        window
    }

    fn scanned(&self) -> Harness<'static, App> {
        let mut window = self.window();
        window.state_mut().scan(vec![self.media()], false);
        settle(&mut window);
        window
    }

    /// As if the folder had been on a share when it was scanned.
    fn scanned_as_a_share(&self) -> Harness<'static, App> {
        drop(self.scanned());
        let store = self.store();
        let mut index = store.load_all().unwrap().0.remove(0);
        index.network = true;
        store.save(&index).unwrap();
        self.window()
    }
}

/// Waits for the background work, then draws.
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

fn click(window: &mut Harness<'static, App>, label: &str) {
    window.get_by_label_contains(label).click();
    window.run_steps(2);
    settle(window);
}

fn shows(window: &Harness<'static, App>, label: &str) -> bool {
    window.query_all_by_label_contains(label).next().is_some()
}

#[test]
fn copies_are_listed_only_once_asked_for() {
    let s = Setup::new();
    let mut window = s.scanned();
    assert!(!shows(&window, "IMG_0001.jpg"));
    click(&mut window, FIND);
    window.get_by_label_contains("1 file has copies");
    window.get_by_label_contains("2 copies of");
    assert!(shows(&window, "harbor.jpg") && shows(&window, "IMG_0001.jpg"));
    assert!(!shows(&window, "IMG_0002.jpg"));
}

#[test]
fn it_looks_at_every_file_or_only_at_photos() {
    let s = Setup::new();
    for name in ["a.txt", "b.txt"] {
        s.photo(name, 5);
    }
    let mut window = s.scanned();
    click(&mut window, FIND);
    assert!(shows(&window, "a.txt") && shows(&window, "harbor.jpg"));
    click(&mut window, "Photos only");
    click(&mut window, FIND);
    assert!(!shows(&window, "a.txt") && shows(&window, "harbor.jpg"));
}

#[test]
fn a_right_click_on_a_copy_offers_nothing_that_changes_it() {
    let s = Setup::new();
    let mut window = s.scanned();
    click(&mut window, FIND);
    let copies: Vec<_> = window.get_all_by_label_contains("last change").collect();
    assert_eq!(copies.len(), 2);
    copies[0].click_secondary();
    window.run_steps(3);
    window.get_by_label("Show in folder");
    window.get_by_label("Copy path");
    for word in ["Delete", "Rename", "Move", "Recycle", "Trash"] {
        assert!(!shows(&window, word), "{word}");
    }
}

#[test]
fn a_network_drive_is_read_only_when_it_is_ticked() {
    let s = Setup::new();
    let mut window = s.scanned_as_a_share();
    click(&mut window, FIND);
    window.get_by_label_contains("3 files on network drives were not read");
    assert!(!shows(&window, "harbor.jpg"));
    click(&mut window, "Also read");
    assert!(!shows(&window, "harbor.jpg"), "a tick alone reads nothing");
    click(&mut window, FIND);
    assert!(shows(&window, "harbor.jpg"));
}

#[test]
fn the_list_can_be_saved_with_a_line_for_each_copy() {
    let s = Setup::new();
    let mut window = s.scanned();
    click(&mut window, FIND);
    let to = s.keep.path().join("copies.csv");
    window.state_mut().export_to(&to);
    settle(&mut window);
    let text = fs::read_to_string(to).unwrap();
    let copies: Vec<_> = text.lines().filter(|l| l.contains(".jpg")).collect();
    assert_eq!(copies.len(), 2, "{text}");
    assert!(copies.iter().all(|l| l.contains(",3000,") && l.contains("Set 1 of 1")), "{text}");
}

#[test]
fn an_answer_from_before_a_new_scan_says_so() {
    let s = Setup::new();
    let mut window = s.scanned();
    click(&mut window, FIND);
    assert!(!shows(&window, "scanned again since"));
    window.state_mut().scan(vec![s.media()], false);
    settle(&mut window);
    window.get_by_label_contains("scanned again since");
    assert!(shows(&window, "harbor.jpg"), "the answer stays");
}
