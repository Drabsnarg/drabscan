//! Views, filters and the clicks that lead to a list of files.

use drabscan::index::Store;
use drabscan_window::app::{App, Tab, View};
use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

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

fn scanned() -> (tempfile::TempDir, Harness<'static, App>) {
    let keep = tempfile::tempdir().unwrap();
    let media = keep.path().join("media");
    let fixtures = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
    for (to, sample) in [
        ("Harbor Film/a.mov", "prores_hq.mov"),
        ("Night Market/b.mp4", "h264.mp4"),
        ("Night Market/c.mp4", "h264.mp4"),
    ] {
        let to = media.join(to);
        fs::create_dir_all(to.parent().unwrap()).unwrap();
        fs::copy(fixtures.join(sample), to).unwrap();
    }
    fs::write(media.join("loose.txt"), "made up").unwrap();
    let store = Store { folder: keep.path().join("data") };
    let mut window = Harness::builder()
        .with_size([1280.0, 800.0])
        .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store));
    settle(&mut window);
    window.state_mut().scan(vec![media], false);
    settle(&mut window);
    (keep, window)
}

fn click_row(window: &mut Harness<'static, App>, tab: Tab, words: &str) {
    window.state_mut().show(tab);
    window.run_steps(3);
    window.get_by_label_contains(words).click();
    window.run_steps(3);
    settle(window);
}

#[test]
fn a_codec_project_or_age_row_leads_to_its_files() {
    let (_keep, mut window) = scanned();
    click_row(&mut window, Tab::Codec, "H.264");
    assert_eq!(window.state().tab(), Tab::Find);
    assert_eq!(window.state().found(), 2);
    click_row(&mut window, Tab::Project, "Harbor Film");
    assert_eq!(window.state().found(), 1);
    click_row(&mut window, Tab::Project, "not in a project folder");
    assert_eq!(window.state().found(), 1);
    click_row(&mut window, Tab::Age, "Under 30 days");
    assert!(window.state().found() >= 1);
    window.get_by_label("Clear filters").click();
    window.run_steps(3);
    settle(&mut window);
    // With nothing asked for, everything is listed: four files and two folders.
    assert_eq!(window.state().found(), 6);
}

#[test]
fn a_type_row_leads_to_its_files_and_can_be_let_go() {
    let (_keep, mut window) = scanned();
    click_row(&mut window, Tab::Type, "Video");
    assert_eq!(window.state().tab(), Tab::Find);
    assert_eq!(window.state().found(), 3);
    click_row(&mut window, Tab::Type, "Documents");
    assert_eq!(window.state().found(), 1);
    window.get_by_label("Documents  ×").click();
    window.run_steps(3);
    settle(&mut window);
    assert_eq!(window.state().found(), 6, "everything again");
}

/// Programs make up endings by the thousand, and the list is laid out anew for
/// every picture of the window.
#[test]
fn a_very_long_list_of_types_is_cut_and_exported_whole() {
    let (keep, mut window) = scanned();
    let odd = keep.path().join("odd");
    fs::create_dir_all(&odd).unwrap();
    for n in 0..600 {
        fs::write(odd.join(format!("a.odd{n}")), "made up").unwrap();
    }
    window.state_mut().scan(vec![odd], false);
    settle(&mut window);
    let sheet = keep.path().join("types.csv");
    window.state_mut().show(Tab::Type);
    window.run_steps(3);
    let rows = window.state().rows();
    // Two known types, the odd ones, and the row for no type.
    assert_eq!(rows.len(), 502, "500 types, the sum of the rest, and the other row");
    assert!(rows[500].starts_with("102 smaller types"), "{}", rows[500]);
    window.state_mut().export_to(&sheet);
    settle(&mut window);
    let text = fs::read_to_string(sheet).unwrap();
    assert_eq!(text.lines().filter(|l| l.starts_with(".odd")).count(), 600);
    assert!(!text.contains("smaller types"));
}

#[test]
fn filter_boxes_narrow_the_list_without_any_words() {
    let (_keep, mut window) = scanned();
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    assert!(window.query_by_label("Type").is_none(), "the boxes wait behind Advanced");
    window.get_by_label("Advanced").click();
    window.run_steps(3);
    window.get_by_label("Type").focus();
    window.run_steps(2);
    window.get_by_label("Type").type_text("mp4");
    window.run_steps(2);
    settle(&mut window);
    assert_eq!(window.state().found(), 2);
}

#[test]
fn the_folder_in_the_ring_can_be_listed() {
    let (_keep, mut window) = scanned();
    window.get_by_label("List these files").click();
    window.run_steps(3);
    settle(&mut window);
    assert_eq!(window.state().tab(), Tab::Find);
    assert_eq!(window.state().found(), 6, "two folders and four files");
}

#[test]
fn each_view_can_fill_the_window_or_share_it() {
    let (_keep, mut window) = scanned();
    let has = |window: &Harness<'static, App>, label: &str| window.query_by_label(label).is_some();
    let pick = |window: &mut Harness<'static, App>, view: View| {
        window.state_mut().set_view(view);
        window.run_steps(3);
    };
    assert!(has(&window, "List these files") && has(&window, "Codec"), "split is the start");
    pick(&mut window, View::Folders);
    assert!(has(&window, "List these files") && !has(&window, "Codec"));
    pick(&mut window, View::Files);
    assert!(!has(&window, "List these files") && has(&window, "Codec"));
    window.get_by_label("Split").click();
    window.run_steps(3);
    assert!(has(&window, "List these files") && has(&window, "Codec"));
}

#[test]
fn a_kind_button_and_saved_filters_need_no_typing() {
    let (keep, mut window) = scanned();
    let click = |window: &mut Harness<'static, App>, label: &str| {
        window.get_by_label(label).click();
        window.run_steps(3);
        settle(window);
    };
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    click(&mut window, "Video");
    assert_eq!(window.state().found(), 3);
    click(&mut window, "Advanced");
    window.get_by_label("Save as").focus();
    window.run_steps(2);
    window.get_by_label("Save as").type_text("Footage");
    window.run_steps(2);
    click(&mut window, "Save these filters");
    click(&mut window, "Clear filters");
    assert_eq!(window.state().found(), 6);
    click(&mut window, "Saved: Footage");
    assert_eq!(window.state().found(), 3);

    let store = Store { folder: keep.path().join("data") };
    let mut again = Harness::builder()
        .with_size([1280.0, 800.0])
        .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store));
    settle(&mut again);
    again.state_mut().show(Tab::Find);
    again.run_steps(3);
    again.get_by_label("Saved: Footage");
}

#[test]
fn kind_buttons_can_be_pressed_together() {
    let (_keep, mut window) = scanned();
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    for (button, found) in
        [("Video", 3), ("Documents", 4), ("Folders", 6), ("Video", 3), ("Everything", 6)]
    {
        // The view switcher at the top has a "Folders" of its own.
        window.get_all_by_label(button).last().unwrap().click();
        window.run_steps(3);
        settle(&mut window);
        assert_eq!(window.state().found(), found, "after {button}");
    }
}

fn press(window: &mut Harness<'static, App>, label: &str) {
    window.get_by_label(label).click();
    window.run_steps(3);
    settle(window);
}

#[test]
fn the_list_goes_up_a_level_at_a_time() {
    let (keep, mut window) = scanned();
    let media = keep.path().join("media");
    fs::create_dir_all(media.join("Night Market/raw")).unwrap();
    fs::write(media.join("Night Market/raw/d.txt"), "made up").unwrap();
    window.state_mut().scan(vec![media], false);
    settle(&mut window);
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    assert_eq!(window.state().found(), 8, "everything");
    press(&mut window, "This folder only");
    assert_eq!(window.state().found(), 3, "two folders and a file at the top");
    window.get_all_by_label_contains("Night Market").next().unwrap().click();
    window.run_steps(3);
    press(&mut window, "List its files");
    assert_eq!(window.state().found(), 3, "raw, b.mp4 and c.mp4");
    window.get_all_by_label_contains("raw").next().unwrap().click();
    window.run_steps(3);
    press(&mut window, "List its files");
    assert_eq!(window.state().found(), 1);
    press(&mut window, "⬆ Up a level");
    assert_eq!(window.state().found(), 3, "back in Night Market");
    press(&mut window, "⬆ Up a level");
    assert_eq!(window.state().found(), 3, "the top of the scan");
}

#[test]
fn folders_can_be_listed_with_or_without_their_files() {
    let (_keep, mut window) = scanned();
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    press(&mut window, "Show files");
    assert_eq!(window.state().found(), 2, "folders and subfolders, no files");
    press(&mut window, "This folder only");
    assert_eq!(window.state().found(), 2);
    press(&mut window, "Show files");
    assert_eq!(window.state().found(), 3, "two folders and the file beside them");
    press(&mut window, "With subfolders");
    assert_eq!(window.state().found(), 6);
}

#[test]
fn hiding_files_sets_the_filters_about_files_aside() {
    let (_keep, mut window) = scanned();
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    press(&mut window, "Advanced");
    window.get_by_label("Bigger than").focus();
    window.run_steps(2);
    window.get_by_label("Bigger than").type_text("1GB");
    window.run_steps(2);
    settle(&mut window);
    assert_eq!(window.state().found(), 0, "no made-up file is that big");
    press(&mut window, "Show files");
    assert_eq!(window.state().found(), 2, "the folders, not nothing");
}

#[test]
fn up_from_a_folder_that_was_also_scanned_alone_stays_in_the_outer_scan() {
    let (keep, mut window) = scanned();
    let inner = keep.path().join("media").join("Night Market");
    // And a scan somewhere else, which going up must not wander into.
    let other = keep.path().join("other");
    fs::create_dir_all(&other).unwrap();
    fs::write(other.join("e.txt"), "made up").unwrap();
    window.state_mut().scan(vec![inner, other], false);
    settle(&mut window);
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    press(&mut window, "This folder only");
    // The row, not the line at the foot that says it was scanned.
    window.get_all_by_label_contains("Night Market, ").next().unwrap().click();
    window.run_steps(3);
    press(&mut window, "List its files");
    assert_eq!(window.state().found(), 2);
    press(&mut window, "⬆ Up a level");
    assert_eq!(window.state().found(), 3, "the media folder");
}

fn key(window: &mut Harness<'static, App>, modifiers: Modifiers, key: Key) {
    window.key_press_modifiers(modifiers, key);
    window.run_steps(3);
    settle(window);
}

#[test]
fn the_list_can_be_used_from_the_keyboard() {
    let (_keep, mut window) = scanned();
    window.state_mut().show(Tab::Project);
    window.run_steps(3);
    key(&mut window, Modifiers::COMMAND, Key::F);
    assert_eq!(window.state().tab(), Tab::Find);
    assert!(window.get_by_label("Name").is_focused());
    window.get_by_label("Name").type_text("type:folder");
    window.run_steps(2);
    settle(&mut window);
    assert_eq!(window.state().found(), 2);

    // Night Market is the larger of the two folders.
    let chosen = |window: &Harness<'static, App>| window.state().chosen_name();
    assert_eq!(chosen(&window), None);
    key(&mut window, Modifiers::NONE, Key::ArrowDown);
    let first = chosen(&window).unwrap();
    key(&mut window, Modifiers::NONE, Key::ArrowDown);
    let second = chosen(&window).unwrap();
    assert_ne!(first, second);
    key(&mut window, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(chosen(&window), Some(second), "it stops at the end");
    key(&mut window, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(chosen(&window), Some(first.clone()));

    key(&mut window, Modifiers::NONE, Key::Enter);
    let inside = if first == "Harbor Film" { 1 } else { 2 };
    assert_eq!(window.state().found(), inside, "Enter goes into the folder");
    key(&mut window, Modifiers::ALT, Key::ArrowUp);
    assert_eq!(window.state().found(), 6, "the whole media folder");
}

#[test]
fn tiles_are_walked_in_rows_and_columns() {
    let (_keep, mut window) = scanned();
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    press(&mut window, "Tiles");
    key(&mut window, Modifiers::NONE, Key::ArrowDown);
    let first = window.state().chosen_name();
    assert!(first.is_some());
    key(&mut window, Modifiers::NONE, Key::ArrowRight);
    let second = window.state().chosen_name();
    assert_ne!(first, second);
    key(&mut window, Modifiers::NONE, Key::ArrowUp);
    assert_eq!(window.state().chosen_name(), second, "nothing is above the top row");
    key(&mut window, Modifiers::NONE, Key::ArrowLeft);
    assert_eq!(window.state().chosen_name(), first);
}

#[test]
fn a_chosen_line_out_of_sight_is_brought_into_view() {
    let (keep, mut window) = scanned();
    let media = keep.path().join("media");
    for n in 0..200 {
        fs::write(media.join(format!("n{n:03}.txt")), "made up").unwrap();
    }
    window.state_mut().scan(vec![media], false);
    settle(&mut window);
    window.state_mut().set_view(View::Files);
    key(&mut window, Modifiers::COMMAND, Key::F);
    window.get_by_label("Name").type_text("type:file n");
    window.run_steps(2);
    settle(&mut window);
    for _ in 0..80 {
        window.key_press(Key::ArrowDown);
        window.step();
    }
    window.run_steps(10);
    let name = window.state().chosen_name().unwrap();
    assert!(
        window.query_all_by_label_contains(&format!("{name}, ")).next().is_some(),
        "{name} is on screen"
    );
}

#[test]
fn keys_that_belong_to_another_box_are_left_to_it() {
    let (_keep, mut window) = scanned();
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    press(&mut window, "Advanced");
    window.get_by_label("Type").focus();
    window.run_steps(2);
    key(&mut window, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(window.state().chosen_name(), None);
}

#[test]
fn two_boxes_ask_for_the_files_changed_between_two_dates() {
    let (_keep, mut window) = scanned();
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    press(&mut window, "Advanced");
    let write = |window: &mut Harness<'static, App>, label: &str, text: &str| {
        window.get_by_label(label).focus();
        window.run_steps(2);
        window.get_by_label(label).type_text(text);
        window.run_steps(2);
        settle(window);
    };
    write(&mut window, "Changed from", "2020-01-01");
    assert_eq!(window.state().found(), 4, "all four files, and no folders");
    write(&mut window, "to", "2021");
    assert_eq!(window.state().found(), 0);
    press(&mut window, "Clear filters");
    write(&mut window, "to", "tomorrow");
    window.get_by_label_contains("is not a date");
}

/// Moving past files on a share must not read them. A click asks for one.
#[test]
fn the_keys_never_open_a_file_on_a_share() {
    let (keep, window) = scanned();
    drop(window);
    let store = Store { folder: keep.path().join("data") };
    let mut index = store.load_all().unwrap().0.remove(0);
    index.network = true;
    store.save(&index).unwrap();
    let mut window = Harness::builder()
        .with_size([1280.0, 800.0])
        .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store));
    settle(&mut window);
    window.state_mut().set_view(View::Files);
    key(&mut window, Modifiers::COMMAND, Key::F);
    window.get_by_label("Name").type_text("loose");
    window.run_steps(2);
    settle(&mut window);
    // Long enough for the pause after a key, and for the reading thread.
    let wait = |window: &mut Harness<'static, App>| {
        for _ in 0..60 {
            window.step();
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    key(&mut window, Modifiers::NONE, Key::ArrowDown);
    assert_eq!(window.state().chosen_name().unwrap(), "loose.txt");
    wait(&mut window);
    assert!(window.query_by_label("made up").is_none(), "read without a click");
    window.get_by_label_contains("loose.txt, ").click();
    wait(&mut window);
    window.get_by_label("made up");
}

#[test]
fn a_chosen_video_shows_what_it_says_about_itself() {
    let (_keep, mut window) = scanned();
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    window.run_steps(3);
    assert!(window.query_by_label("10-bit 4:2:2").is_none());
    window.get_all_by_label_contains("a.mov").next().unwrap().click();
    // It is read on a thread of its own.
    let button = |window: &Harness<'static, App>| {
        window.query_by_label("Show in folder").map(|button| button.rect())
    };
    let (start, mut before) = (Instant::now(), Vec::new());
    while window.query_by_label("10-bit 4:2:2").is_none() {
        assert!(start.elapsed() < Duration::from_secs(20), "no details came");
        window.step();
        before.extend(button(&window));
    }
    window.get_by_label("64 × 64, 25 fps, progressive");
    // Whoever is about to press a button must not have it move away. The list
    // over the buttons takes a few frames to find its own width.
    if before.len() > 5 {
        assert_eq!(Some(before[before.len() - 2]), button(&window));
    }
}
