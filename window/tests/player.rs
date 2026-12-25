//! Playing a film from the list. With FFmpeg installed it plays; without, the
//! window says what is missing. GitHub's checks have it on Linux.

use drabscan::index::Store;
use drabscan_window::app::{App, Tab, View};
use eframe::egui::{Key, Modifiers};
use egui_kittest::Harness;
use egui_kittest::kittest::Queryable;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

fn until(window: &mut Harness<'static, App>, what: &str, done: impl Fn(&Harness<App>) -> bool) {
    let start = Instant::now();
    while !done(window) {
        assert!(start.elapsed() < Duration::from_secs(60), "waited too long for: {what}");
        std::thread::sleep(Duration::from_millis(5));
        window.step();
    }
    window.run_steps(2);
}

fn has(window: &Harness<App>, words: &str) -> bool {
    window.query_by_label_contains(words).is_some()
}

/// A window that lists the files of `media`, with the one called `name` clicked.
fn chosen(keep: &Path, name: &str) -> Harness<'static, App> {
    let store = Store { folder: keep.join("data") };
    let mut window = Harness::builder()
        .with_size([1280.0, 800.0])
        .build_eframe(move |cc| App::new(cc.egui_ctx.clone(), store));
    until(&mut window, "loading", |w| !w.state().busy());
    window.state_mut().scan(vec![keep.join("media")], false);
    until(&mut window, "the scan", |w| !w.state().busy());
    window.state_mut().set_view(View::Files);
    window.state_mut().show(Tab::Find);
    until(&mut window, "the list", |w| !w.state().busy() && has(w, &format!("{name}, ")));
    window.get_by_label_contains(&format!("{name}, ")).click();
    window.run_steps(3);
    window
}

fn installed() -> bool {
    let found =
        ["ffmpeg", "ffprobe"].iter().all(|p| Command::new(p).arg("-version").output().is_ok());
    assert!(found || std::env::var_os("DRABSCAN_NEEDS_FFMPEG").is_none());
    found
}

#[test]
fn a_film_plays_steps_and_closes() {
    let keep = tempfile::tempdir().unwrap();
    let media = keep.path().join("media");
    std::fs::create_dir(&media).unwrap();
    let film = media.join("harbor.mov");
    let ready = installed();
    if ready {
        let source = "testsrc2=size=640x360:rate=25";
        let made = Command::new("ffmpeg")
            .args(["-v", "error", "-f", "lavfi", "-i", source, "-frames:v", "100"])
            .args(["-c:v", "prores_ks"])
            .arg(&film)
            .status();
        assert!(made.unwrap().success());
    } else {
        let samples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
        std::fs::copy(samples.join("prores_hq.mov"), &film).unwrap();
    }
    let mut window = chosen(keep.path(), "harbor.mov");
    assert!(!has(&window, "Back to the files"), "nothing plays by itself");
    window.get_by_label("Play").click();
    window.run_steps(2);
    if !ready {
        until(&mut window, "the advice", |w| has(w, "Get FFmpeg"));
        return;
    }
    until(&mut window, "a picture", |w| has(w, "frame 5 "));
    window.get_by_label("Pause").click();
    window.run_steps(3);
    assert!(has(&window, "Play") && has(&window, "0:00:00 of 0:00:04"));
    if let Some(folder) = std::env::var_os("DRABSCAN_PICTURES") {
        window.render().unwrap().save(PathBuf::from(folder).join("player.png")).unwrap();
    }
    let press = |window: &mut Harness<'static, App>, key| {
        window.key_press_modifiers(Modifiers::NONE, key);
        window.run_steps(2);
    };
    // Five seconds on is past the end, which is the last picture.
    press(&mut window, Key::ArrowRight);
    until(&mut window, "the last picture", |w| has(w, "frame 99 "));
    press(&mut window, Key::Comma);
    until(&mut window, "one back", |w| has(w, "frame 98 "));
    press(&mut window, Key::ArrowLeft);
    until(&mut window, "the first", |w| has(w, "frame 0 "));
    // What changes files belongs to the list, which is not there now.
    press(&mut window, Key::F2);
    press(&mut window, Key::Delete);
    press(&mut window, Key::Escape);
    assert!(!has(&window, "Back to the files"));
    assert_eq!(window.state().chosen_name().unwrap(), "harbor.mov", "the list is as it was");
    window.run_steps(3);
    assert!(!has(&window, "New name") && !has(&window, "Move “harbor.mov”"));
    press(&mut window, Key::F2);
    assert!(has(&window, "New name"), "the keys are back");
}

#[test]
fn only_media_can_be_played_and_another_view_closes_the_player() {
    let keep = tempfile::tempdir().unwrap();
    let media = keep.path().join("media");
    std::fs::create_dir(&media).unwrap();
    std::fs::write(media.join("notes.txt"), "made up").unwrap();
    std::fs::write(media.join("broken.mov"), "this is not a movie").unwrap();
    let samples = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../tests/fixtures");
    std::fs::copy(samples.join("h264.mp4"), media.join("clip.mp4")).unwrap();
    let mut window = chosen(keep.path(), "notes.txt");
    assert!(window.query_by_label("Play").is_none());
    window.get_by_label_contains("broken.mov, ").click();
    window.run_steps(3);
    assert!(window.query_by_label("Play").is_none());
    window.get_by_label_contains("clip.mp4, ").click();
    window.run_steps(3);
    window.get_by_label("Play").click();
    window.run_steps(3);
    assert!(has(&window, "Open in your usual player"));
    window.state_mut().set_view(View::Folders);
    window.run_steps(3);
    assert!(!has(&window, "Open in your usual player"));
}
