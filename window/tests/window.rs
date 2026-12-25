//! The window as people use it, run without opening one on screen.

use drabscan::index::Store;
use drabscan_window::app::{App, Tab, View};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

struct Setup {
    keep: tempfile::TempDir,
}

impl Setup {
    fn new() -> Setup {
        let s = Setup { keep: tempfile::tempdir().unwrap() };
        s.sample("Harbor Film/a.mov", "prores_hq.mov");
        s.sample("Night Market/b.mp4", "h264.mp4");
        s
    }

    fn media(&self) -> PathBuf {
        self.keep.path().join("media")
    }

    fn sample(&self, to: &str, sample: &str) {
        let from = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures").join(sample);
        let to = self.media().join(to);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(from, to).unwrap();
    }

    /// A window that has only just been opened.
    fn opening(&self) -> Harness<'static, App> {
        let store = Store { folder: self.keep.path().join("data") };
        Harness::builder()
            .with_size([1280.0, 800.0])
            .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store))
    }

    fn window(&self) -> Harness<'static, App> {
        let mut window = self.opening();
        settle(&mut window);
        window
    }

    fn scanned(&self) -> Harness<'static, App> {
        let mut window = self.window();
        window.state_mut().scan(vec![self.media()], false);
        settle(&mut window);
        window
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

#[test]
fn a_new_window_offers_drives_and_has_ticked_none() {
    let s = Setup::new();
    let window = s.window();
    window.get_by_label("Scan a folder…");
    window.get_by_label("Scan ticked drives");
    assert!(window.state().ticked().is_empty());
}

#[test]
fn a_scan_fills_the_ring_and_the_lists() {
    let s = Setup::new();
    let mut window = s.scanned();
    assert_eq!(window.state().files_shown(), 2);
    window.get_by_label("Project").click();
    window.run_steps(3);
    window.get_by_label_contains("Harbor Film");
    window.get_by_label("Codec").click();
    window.run_steps(3);
    window.get_by_label_contains("ProRes");
}

/// Two names of one file, so that the list is the same on every system.
#[test]
fn a_file_that_takes_less_room_than_its_length_is_explained() {
    let s = Setup::new();
    let second = s.media().join("Night Market/again.mov");
    fs::hard_link(s.media().join("Harbor Film/a.mov"), second).unwrap();
    let mut window = s.scanned();
    window.state_mut().show(Tab::Project);
    window.run_steps(2);
    window.get_by_label_contains("full length");
    window.state_mut().show(Tab::LeftOut);
    window.run_steps(2);
    window.get_by_label_contains("not in the total");
}

#[test]
fn typing_a_name_finds_it() {
    let s = Setup::new();
    let mut window = s.scanned();
    window.state_mut().show(Tab::Find);
    window.run_steps(2);
    window.get_by_label("Name").focus();
    window.run_steps(2);
    window.get_by_label("Name").type_text("a.mov");
    window.run_steps(2);
    settle(&mut window);
    assert_eq!(window.state().found(), 1);
}

#[test]
fn a_right_click_offers_folder_copy_and_export_but_nothing_that_changes_files() {
    let s = Setup::new();
    let mut window = s.scanned();
    window.state_mut().show(Tab::Project);
    window.run_steps(2);
    window.get_by_label_contains("Harbor Film").click_secondary();
    window.run_steps(3);
    window.get_by_label("Open folder");
    window.get_by_label("Copy path");
    window.get_by_label("Export this list…");
    for word in ["Delete", "Rename", "Move"] {
        assert!(window.query_by_label_contains(word).is_none(), "{word}");
    }
}

#[test]
fn the_list_on_screen_can_be_saved() {
    let s = Setup::new();
    let mut window = s.scanned();
    window.state_mut().show(Tab::Project);
    window.run_steps(2);
    let to = s.keep.path().join("projects.csv");
    window.state_mut().export_to(&to);
    settle(&mut window);
    let text = fs::read_to_string(to).unwrap();
    assert!(text.trim_start_matches('\u{FEFF}').starts_with("Drive,"), "{text}");
    assert!(text.contains("Saved,20"), "{text}");
    assert!(text.contains("Harbor Film") && text.contains("Night Market"), "{text}");
}

#[test]
fn a_saved_search_names_the_codec_of_each_file() {
    let s = Setup::new();
    let mut window = s.scanned();
    window.state_mut().show(Tab::Find);
    settle(&mut window);
    let to = s.keep.path().join("found.csv");
    window.state_mut().export_to(&to);
    settle(&mut window);
    let text = fs::read_to_string(to).unwrap();
    // Last, so that the columns before it stay where they were.
    assert!(text.contains("Name,Path,Bytes,Modified,Details,Codec\r\n"), "{text}");
    let line = |name: &str| text.lines().find(|l| l.starts_with(name)).unwrap().to_string();
    assert!(line("a.mov").ends_with(",ProRes 422 HQ"), "{text}");
    assert!(line("b.mp4").ends_with(",H.264"), "{text}");
    assert!(line("Harbor Film").ends_with("folder,"), "{text}");
}

#[test]
fn opening_the_window_brings_a_local_scan_up_to_date() {
    let s = Setup::new();
    drop(s.scanned());
    s.sample("Night Market/new.mp4", "h264.mp4");
    let window = s.window();
    assert_eq!(window.state().files_shown(), 3);
}

#[test]
fn a_network_scan_waits_for_its_refresh_button() {
    let s = Setup::new();
    drop(s.scanned());
    // As if the folder had been on a share when it was scanned.
    let store = Store { folder: s.keep.path().join("data") };
    let mut index = store.load_all().unwrap().0.remove(0);
    index.network = true;
    store.save(&index).unwrap();
    s.sample("Night Market/new.mp4", "h264.mp4");
    let mut window = s.window();
    assert_eq!(window.state().files_shown(), 2, "not read again by itself");
    window.get_by_label("Drives").click();
    window.run_steps(3);
    // By its label, as a long list of drives can push it out of sight.
    window.get_by_label("Refresh").click_accesskit();
    window.run_steps(3);
    settle(&mut window);
    // Read now, and refused because it is no network drive any more.
    window.get_by_label_contains("was a network drive before");
}

#[test]
fn refreshing_on_open_can_be_turned_off_and_stays_off() {
    let s = Setup::new();
    let mut window = s.scanned();
    window.get_by_label("Drives").click();
    window.run_steps(3);
    window.get_by_label_contains("Refresh this computer").click();
    window.run_steps(3);
    drop(window);
    s.sample("Night Market/new.mp4", "h264.mp4");
    assert_eq!(s.window().state().files_shown(), 2);
}

/// The answers of the last scan are there to be used while a new one runs, and
/// the place in the ring is kept when they are swapped.
#[test]
fn a_refresh_does_not_get_in_the_way() {
    let s = Setup::new();
    drop(s.scanned());
    let mut window = s.opening();
    let start = Instant::now();
    while window.state().files_shown() == 0 {
        assert!(start.elapsed() < Duration::from_secs(60));
        window.step();
    }
    // As the scan names it: the temporary folder may go by a second name.
    let film = drabscan::volumes::resolve(&s.media().join("Harbor Film")).unwrap();
    window.state_mut().go_to(film.as_os_str().as_encoded_bytes());
    settle(&mut window);
    window.state_mut().scan(vec![s.media()], false);
    settle(&mut window);
    assert_eq!(window.state().focus_name(), "Harbor Film");
    window.get_by_label_contains("scanned just now");
}

#[test]
fn a_scan_that_is_asked_for_goes_before_a_refresh() {
    let s = Setup::new();
    drop(s.scanned());
    s.sample("Night Market/new.mp4", "h264.mp4");
    let other = s.keep.path().join("other");
    fs::create_dir(&other).unwrap();
    fs::write(other.join("c.txt"), "made up").unwrap();
    let mut window = s.opening();
    let start = Instant::now();
    while window.state().files_shown() == 0 {
        assert!(start.elapsed() < Duration::from_secs(60));
        window.step();
    }
    window.state_mut().scan(vec![other], false);
    settle(&mut window);
    // The scan that was asked for, and the refresh, which was not forgotten.
    assert_eq!(window.state().files_shown(), 4);
}

#[test]
fn drives_show_how_full_they_are() {
    let s = Setup::new();
    let window = s.window();
    assert!(window.query_all_by_label_contains(" free of ").next().is_some());
}

#[test]
fn an_empty_window_says_what_it_is_for() {
    let s = Setup::new();
    let window = s.window();
    window.get_by_label("Know what is down there.");
}

#[test]
fn saved_scans_are_there_when_the_window_opens_again() {
    let s = Setup::new();
    drop(s.scanned());
    assert_eq!(s.window().state().files_shown(), 2);
}

/// Draws the window to a picture, for looking at. Needs a graphics adapter:
/// `DRABSCAN_SHOT=out.png cargo test -p drabscan-window -- --ignored`
#[test]
#[ignore]
fn picture() {
    let out = std::env::var_os("DRABSCAN_SHOT").expect("set DRABSCAN_SHOT");
    let data = std::env::var_os("DRABSCAN_SHOT_DATA").expect("set DRABSCAN_SHOT_DATA");
    let tab = std::env::var("DRABSCAN_SHOT_TAB").unwrap_or_default();
    let store = Store { folder: data.into() };
    let start = Instant::now();
    let mut window = Harness::builder()
        .with_size([1280.0, 800.0])
        .wgpu()
        .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store));
    settle(&mut window);
    println!("opened in {:?}", start.elapsed());
    match &*tab {
        "codec" => window.state_mut().show(Tab::Codec),
        "type" => window.state_mut().show(Tab::Type),
        "files" => {
            window.state_mut().set_view(View::Files);
            window.state_mut().show(Tab::Find);
            window.run_steps(2);
            window.get_by_label("Video").click();
            window.run_steps(2);
            settle(&mut window);
        }
        "apps" => {
            window.state_mut().set_view(View::Apps);
            settle(&mut window);
        }
        "find" => {
            window.state_mut().show(Tab::Find);
            window.run_steps(2);
            window.get_by_label("Name").focus();
            window.run_steps(2);
            window.get_by_label("Name").type_text("P0007_footage");
            let start = Instant::now();
            window.run_steps(2);
            settle(&mut window);
            println!("searched in {:?}, {} found", start.elapsed(), window.state().found());
        }
        shape @ ("details" | "tiles" | "icons" | "narrow") => {
            window.state_mut().set_view(if shape == "narrow" { View::Split } else { View::Files });
            window.state_mut().show(Tab::Find);
            window.run_steps(2);
            let button = match shape {
                "tiles" => "Tiles",
                "icons" => "Icons",
                _ => "Details",
            };
            window.get_by_label(button).click();
            window.run_steps(2);
            settle(&mut window);
            if let Some(name) = std::env::var_os("DRABSCAN_SHOT_PICK") {
                let name = name.to_string_lossy().into_owned();
                window.get_all_by_label_contains(&name).next().unwrap().click();
                window.run_steps(2);
            }
        }
        "advanced" => {
            window.state_mut().set_view(View::Files);
            window.state_mut().show(Tab::Find);
            window.run_steps(2);
            window.get_by_label("Advanced").click();
        }
        "drives" => window.get_by_label("Drives").click(),
        "duplicates" => {
            window.state_mut().show(Tab::Duplicates);
            window.run_steps(2);
            window.get_by_label("Find duplicates").click();
            window.run_steps(2);
            settle(&mut window);
        }
        "archive" => window.state_mut().show(Tab::Archive),
        "scanning" => {
            let folder = std::env::var_os("DRABSCAN_SHOT_SCAN").expect("set DRABSCAN_SHOT_SCAN");
            window.state_mut().scan(vec![folder.into()], false);
            window.run_steps(1);
        }
        "menu" => {
            window.state_mut().show(Tab::Project);
            window.run_steps(2);
            window.get_all_by_label_contains("Project 0").next().unwrap().click_secondary();
        }
        _ => {}
    }
    window.run_steps(4);
    // Icons and thumbnails arrive on their own time.
    for _ in 0..150 {
        std::thread::sleep(Duration::from_millis(10));
        {
            window.step();
        }
    }
    window.render().unwrap().save(out).unwrap();
}

#[test]
fn a_click_goes_into_a_slice_and_the_middle_goes_back() {
    let s = Setup::new();
    let mut window = s.scanned();
    let top = window.state().focus_name();
    let click = |window: &mut Harness<'static, App>, level| {
        // Just past the top of the ring, where the largest slice starts.
        let at = window.state().ring_point(0.01, level).unwrap();
        window.hover_at(at);
        window.step();
        window.drag_at(at);
        window.drop_at(at);
        window.run_steps(3);
    };
    click(&mut window, 1);
    assert_eq!(window.state().focus_name(), "Harbor Film");
    click(&mut window, 0);
    assert_eq!(window.state().focus_name(), top);
}

#[test]
fn a_button_takes_the_ring_up_a_level() {
    let s = Setup::new();
    let mut window = s.scanned();
    window.state_mut().set_view(View::Folders);
    window.run_steps(3);
    let top = window.state().focus_name();
    let at = window.state().ring_point(0.01, 1).unwrap();
    window.hover_at(at);
    window.step();
    window.drag_at(at);
    window.drop_at(at);
    window.run_steps(3);
    assert_eq!(window.state().focus_name(), "Harbor Film");
    window.get_by_label("⬆ Up a level").click();
    window.run_steps(3);
    assert_eq!(window.state().focus_name(), top);
}
