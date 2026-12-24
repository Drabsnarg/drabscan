//! Looking for a newer version, with made-up releases and no internet.

use drabscan::index::Store;
use drabscan_window::app::{App, Tab};
use drabscan_window::apps::System;
use drabscan_window::update::{Releases, Version};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const BOX: &str = "Check for updates when drabscan opens";
const NOW: &str = "Check now";

struct Pretend {
    newest: Result<Version, String>,
    asked: AtomicUsize,
    shown: Mutex<Vec<Version>>,
}

impl Releases for Pretend {
    fn newest(&self) -> Result<Version, String> {
        self.asked.fetch_add(1, Ordering::SeqCst);
        self.newest.clone()
    }

    fn show(&self, version: Version) -> std::io::Result<()> {
        self.shown.lock().unwrap().push(version);
        Ok(())
    }
}

struct Setup {
    keep: tempfile::TempDir,
    releases: Arc<Pretend>,
}

impl Setup {
    fn new(newest: Result<Version, String>) -> Setup {
        let (asked, shown) = (AtomicUsize::new(0), Mutex::default());
        let releases = Arc::new(Pretend { newest, asked, shown });
        Setup { keep: tempfile::tempdir().unwrap(), releases }
    }

    fn window(&self) -> Harness<'static, App> {
        let store = Store { folder: self.keep.path().join("data") };
        let releases = self.releases.clone();
        let mut window = Harness::builder().with_size([1280.0, 800.0]).build_eframe(move |cc| {
            App::with(cc.egui_ctx.clone(), store, Arc::new(System::default()), releases)
        });
        settle(&mut window);
        window
    }

    fn asked(&self) -> usize {
        self.releases.asked.load(Ordering::SeqCst)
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

fn click(window: &mut Harness<'static, App>, label: &str) {
    window.get_by_label(label).click();
    window.run_steps(3);
    settle(window);
}

fn newer() -> Version {
    let here = Version::here();
    Version(here.0, here.1 + 1, 0)
}

#[test]
fn nothing_is_asked_until_the_person_wants_it() {
    let s = Setup::new(Ok(newer()));
    let mut window = s.window();
    click(&mut window, "Updates");
    window.get_by_label(BOX);
    window.get_by_label_contains(&format!("You have {}", Version::here()));
    assert_eq!(s.asked(), 0);
}

#[test]
fn a_tick_asks_at_once_and_again_at_the_next_opening() {
    let s = Setup::new(Ok(newer()));
    let mut window = s.window();
    click(&mut window, "Updates");
    click(&mut window, BOX);
    assert_eq!(s.asked(), 1);
    window.get_by_label_contains(&format!("drabscan {} is out", newer()));
    drop(window);
    let mut window = s.window();
    assert_eq!(s.asked(), 2);
    window.get_by_label_contains(&format!("drabscan {} is out", newer()));
    // And without the tick, no longer.
    click(&mut window, "Updates");
    click(&mut window, BOX);
    drop(window);
    drop(s.window());
    assert_eq!(s.asked(), 2);
}

#[test]
fn checking_by_hand_asks_once_and_ticks_nothing() {
    let s = Setup::new(Ok(newer()));
    let mut window = s.window();
    click(&mut window, "Updates");
    click(&mut window, NOW);
    assert_eq!(s.asked(), 1);
    drop(window);
    drop(s.window());
    assert_eq!(s.asked(), 1);
}

#[test]
fn the_offer_shows_the_page_only_when_it_is_taken() {
    let s = Setup::new(Ok(newer()));
    let mut window = s.window();
    click(&mut window, "Updates");
    click(&mut window, NOW);
    assert!(s.releases.shown.lock().unwrap().is_empty());
    click(&mut window, "Open the download page");
    assert_eq!(*s.releases.shown.lock().unwrap(), [newer()]);
}

#[test]
fn not_now_puts_the_offer_away() {
    let s = Setup::new(Ok(newer()));
    let mut window = s.window();
    click(&mut window, "Updates");
    click(&mut window, NOW);
    click(&mut window, "Not now");
    assert!(window.query_by_label_contains(" is out").is_none());
}

#[test]
fn the_same_or_an_older_version_is_not_offered() {
    for newest in [Version::here(), Version(0, 9, 9)] {
        let s = Setup::new(Ok(newest));
        let mut window = s.window();
        click(&mut window, "Updates");
        click(&mut window, NOW);
        window.get_by_label_contains(", the newest.");
        assert!(window.query_by_label_contains(" is out").is_none());
    }
}

#[test]
fn a_check_that_fails_says_why_only_where_it_was_asked() {
    let s = Setup::new(Err("no answer from GitHub".into()));
    let mut window = s.window();
    click(&mut window, "Updates");
    click(&mut window, BOX);
    window.get_by_label_contains("no answer from GitHub");
    drop(window);
    // At an opening it stays out of the way.
    let mut window = s.window();
    assert!(window.query_by_label_contains("no answer from GitHub").is_none());
    click(&mut window, "Updates");
    window.get_by_label_contains("no answer from GitHub");
}

/// Each window has its own copy of the settings, and may only write what was
/// changed in it.
#[test]
fn another_open_window_does_not_bring_a_tick_back() {
    let s = Setup::new(Ok(newer()));
    let mut first = s.window();
    click(&mut first, "Updates");
    click(&mut first, BOX);
    let mut second = s.window();
    click(&mut first, BOX);
    let asked = s.asked();
    second.state_mut().show(Tab::Find);
    second.run_steps(2);
    click(&mut second, "Tiles");
    drop((first, second));
    drop(s.window());
    assert_eq!(s.asked(), asked);
}

/// Draws the offer at the smallest size of the window, for looking at. Needs a
/// graphics adapter: `DRABSCAN_SHOT=out.png cargo test -p drabscan-window
/// --test updates -- --ignored`
#[test]
#[ignore]
fn picture() {
    let out = std::env::var_os("DRABSCAN_SHOT").expect("set DRABSCAN_SHOT");
    let s = Setup::new(Ok(newer()));
    let media = s.keep.path().join("media");
    std::fs::create_dir(&media).unwrap();
    std::fs::write(media.join("a.txt"), "made up").unwrap();
    let store = Store { folder: s.keep.path().join("data") };
    let releases = s.releases.clone();
    let mut window = Harness::builder().with_size([900.0, 560.0]).wgpu().build_eframe(move |cc| {
        App::with(cc.egui_ctx.clone(), store, Arc::new(System::default()), releases)
    });
    window.state_mut().scan(vec![media], false);
    settle(&mut window);
    click(&mut window, "Updates");
    click(&mut window, BOX);
    window.render().unwrap().save(out).unwrap();
}
