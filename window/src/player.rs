//! The player: one film or sound file over the whole window, until it is closed.

use crate::art;
use crate::ffmpeg::{Ffmpeg, PAGE};
use crate::film::{self, Film, Picture};
use crate::open;
use crate::theme::{self, CREAM, DIM, FOAM, TALLY};
use drabscan::search::Hit;
use drabscan::text::printable;
use eframe::egui::{
    self, Align2, Color32, CornerRadius, FontId, Key, Modifiers, Rect, RichText, Sense, Ui, pos2,
    vec2,
};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, channel};

/// How far the arrow keys jump, in seconds.
const JUMP: f64 = 5.0;

/// Whether there is a film or sound in it to play, going by the scan.
pub fn plays(hit: &Hit) -> bool {
    let codec = &hit.codec;
    hit.size.is_some()
        && !codec.is_empty()
        && !codec.starts_with("Other:")
        && !codec.starts_with("Frames:")
}

enum Stage {
    /// Looking into the file, on a thread of its own.
    Opening(Receiver<Result<(Ffmpeg, film::About), Refusal>>),
    Playing(Box<Film>),
    Refused(Refusal),
}

enum Refusal {
    NoFfmpeg,
    /// Why this file cannot be played.
    Because(String),
}

pub struct Player {
    name: String,
    file: PathBuf,
    stage: Stage,
    stop: Arc<AtomicBool>,
    screen: Option<egui::TextureHandle>,
    /// Where the slider was dragged to, until it is let go.
    dragged: Option<f64>,
    /// What went wrong with the usual player.
    trouble: Option<String>,
}

impl Player {
    pub fn open(ctx: egui::Context, path: &[u8]) -> Player {
        let name = printable(path);
        let name = name.rsplit(['/', '\\']).next().unwrap_or(&name).to_string();
        let stop = Arc::new(AtomicBool::new(false));
        let file = open::system_path(path);
        let stage = match &file {
            None => Stage::Refused(Refusal::Because("its name cannot be passed on".into())),
            Some(file) => {
                let (send, answer) = channel();
                let (file, stop) = (file.clone(), stop.clone());
                std::thread::spawn(move || {
                    let _ = send.send(look(&file, &stop, Ffmpeg::find));
                    ctx.request_repaint();
                });
                Stage::Opening(answer)
            }
        };
        let file = file.unwrap_or_default();
        Player { name, file, stage, stop, screen: None, dragged: None, trouble: None }
    }

    /// Draws it. `false` once it is to be closed.
    pub fn ui(&mut self, ui: &mut Ui, volume: &mut f32) -> bool {
        let mut stay = !ui.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape));
        ui.horizontal(|ui| {
            if ui.button("Back to the files").clicked() {
                stay = false;
            }
            if open::has_player(&self.file)
                && ui.button("Open in your usual player").clicked()
                && self.hand_over()
            {
                stay = false;
            }
            ui.add(egui::Label::new(RichText::new(&self.name).strong()).truncate());
        });
        if let Some(trouble) = &self.trouble {
            ui.colored_label(TALLY, format!("Could not open it there: {trouble}"));
        }
        if let Stage::Opening(answer) = &self.stage
            && let Ok(answer) = answer.try_recv()
        {
            self.stage = match answer {
                Ok((tools, about)) => match Film::new(tools, self.file.clone(), about, *volume) {
                    Ok(film) => Stage::Playing(Box::new(film)),
                    Err(why) => Stage::Refused(Refusal::Because(why)),
                },
                Err(refusal) => Stage::Refused(refusal),
            };
        }
        match &mut self.stage {
            Stage::Opening(_) => {
                ui.label(RichText::new("Opening…").color(DIM));
            }
            Stage::Refused(refusal) => refused(ui, refusal),
            Stage::Playing(film) => {
                let film = film.as_mut();
                let done = film
                    .tick()
                    .map(|picture| put(ui.ctx(), &mut self.screen, picture))
                    .and_then(|()| controls(ui, film, &mut self.screen, &mut self.dragged, volume));
                if let Err(why) = done {
                    self.stage = Stage::Refused(Refusal::Because(why));
                    ui.ctx().request_repaint();
                }
            }
        }
        stay
    }

    fn hand_over(&mut self) -> bool {
        let done = if art::online_only(&self.file) {
            Err(ONLINE.into())
        } else {
            open::in_player(&self.file).map_err(|e| e.to_string())
        };
        self.trouble = done.err();
        self.trouble.is_none()
    }
}

impl Drop for Player {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
    }
}

const ONLINE: &str = "it is kept online only, and playing it would download it";

fn look(
    file: &Path,
    stop: &AtomicBool,
    find: impl FnOnce() -> Option<Ffmpeg>,
) -> Result<(Ffmpeg, film::About), Refusal> {
    let because = |why: &str| Err(Refusal::Because(why.into()));
    match std::fs::symlink_metadata(file) {
        Err(e) => return because(&e.to_string()),
        Ok(about) if !about.is_file() => return because("it is no longer a file"),
        Ok(_) if art::online_only(file) => return because(ONLINE),
        Ok(_) => {}
    }
    let tools = find().ok_or(Refusal::NoFfmpeg)?;
    let about = film::look(&tools, file, stop).map_err(Refusal::Because)?;
    Ok((tools, about))
}

fn refused(ui: &mut Ui, refusal: &Refusal) {
    ui.add_space(12.0);
    match refusal {
        Refusal::Because(why) => {
            ui.label(format!("This cannot be played here: {why}."));
        }
        Refusal::NoFfmpeg => {
            ui.label("To play films here, drabscan needs FFmpeg.");
            let words = "FFmpeg is a free program that reads nearly every kind of film, ProRes, \
                DNxHR and MXF among them. It is not part of drabscan. Install it once, start \
                drabscan again, and films play here.";
            ui.label(RichText::new(words).color(DIM));
            if ui.button("Get FFmpeg").on_hover_text(PAGE).clicked() {
                let _ = open::web_page(PAGE);
            }
        }
    }
}

fn put(ctx: &egui::Context, screen: &mut Option<egui::TextureHandle>, picture: Option<Picture>) {
    let Some(picture) = picture else { return };
    let image = egui::ColorImage::from_rgb([picture.width, picture.height], &picture.rgb);
    match screen {
        Some(screen) => screen.set(image, egui::TextureOptions::LINEAR),
        None => *screen = Some(ctx.load_texture("film", image, egui::TextureOptions::LINEAR)),
    }
}

/// Hours, minutes and seconds.
fn time(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    format!("{}:{:02}:{:02}", whole / 3600, whole / 60 % 60, whole % 60)
}

fn controls(
    ui: &mut Ui,
    film: &mut Film,
    screen: &mut Option<egui::TextureHandle>,
    dragged: &mut Option<f64>,
    volume: &mut f32,
) -> Result<(), String> {
    const BAR: f32 = 62.0;
    let place = vec2(ui.available_width(), (ui.available_height() - BAR).max(40.0));
    let (rect, _) = ui.allocate_exact_size(place, Sense::hover());
    ui.painter().rect_filled(rect, CornerRadius::same(4), theme::DEEP);
    match (screen.as_ref(), &film.about.video) {
        (Some(screen), Some(_)) => {
            let given = screen.resolution_vec2();
            let scale = (rect.width() / given.x).min(rect.height() / given.y);
            let shown = Rect::from_center_size(rect.center(), given * scale);
            let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            ui.painter().image(screen.id(), shown, whole, Color32::WHITE);
        }
        (_, None) => {
            let font = FontId::proportional(15.0);
            ui.painter().text(rect.center(), Align2::CENTER_CENTER, "Sound only", font, DIM);
        }
        _ => {}
    }

    let length = film.about.length;
    let here = film.position();
    let mut go_to = None;
    if let Some(length) = length {
        ui.spacing_mut().slider_width = ui.available_width();
        let mut at = dragged.unwrap_or(here).min(length);
        let slider = egui::Slider::new(&mut at, 0.0..=length).show_value(false);
        let response = ui.add(slider);
        response.widget_info(|| egui::WidgetInfo::slider(true, at, "Where in the film"));
        if response.dragged() {
            *dragged = Some(at);
        } else if response.drag_stopped() || response.changed() {
            *dragged = None;
            go_to = Some(at);
        }
        // The keys below are for the film, wherever the last click was.
        response.surrender_focus();
    }

    let pressed = |key| ui.input_mut(|i| i.consume_key(Modifiers::NONE, key));
    let (mut toggle, mut step) = (pressed(Key::Space), None);
    if pressed(Key::ArrowLeft) {
        go_to = Some(here - JUMP);
    }
    if pressed(Key::ArrowRight) {
        go_to = Some(here + JUMP);
    }
    if pressed(Key::Comma) {
        step = Some(false);
    }
    if pressed(Key::Period) {
        step = Some(true);
    }
    let has_video = film.about.video.is_some();
    let mut track = film.sound;
    ui.horizontal(|ui| {
        let words = if film.playing() { "Pause" } else { "Play" };
        let button = |words: &str| egui::Button::new(words.to_string());
        let play = ui.add(button(words).min_size(vec2(64.0, 0.0))).on_hover_text("Space");
        toggle |= play.clicked();
        play.surrender_focus();
        if has_video {
            for (words, key, forward) in
                [("Back one frame", ",", false), ("On one frame", ".", true)]
            {
                let response = ui.add(button(words)).on_hover_text(key);
                if response.clicked() {
                    step = Some(forward);
                }
                response.surrender_focus();
            }
        }
        let mut words = time(dragged.unwrap_or(here));
        if let Some(length) = length {
            words = format!("{words} of {}", time(length));
        }
        ui.label(RichText::new(words).monospace().color(FOAM));
        if let (Some(video), Some(at)) = (&film.about.video, film.picture()) {
            let rate = format!("{:.3}", video.rate());
            let rate = rate.trim_end_matches('0').trim_end_matches('.');
            let words = format!("frame {at} · {rate} a second");
            ui.label(RichText::new(words).monospace().color(DIM));
        }
        if film.audible() {
            if film.about.sounds.len() > 1 {
                egui::ComboBox::from_id_salt("sound track")
                    .selected_text(&film.about.sounds[track])
                    .show_ui(ui, |ui| {
                        for (at, name) in film.about.sounds.iter().enumerate() {
                            ui.selectable_value(&mut track, at, name);
                        }
                    });
            }
            ui.label(RichText::new("Volume").color(CREAM));
            ui.spacing_mut().slider_width = 90.0;
            let slider = egui::Slider::new(volume, 0.0..=1.0).show_value(false);
            let response = ui.add(slider);
            if response.changed() {
                film.volume(*volume);
            }
            response.surrender_focus();
        } else if film.about.sounds.is_empty() {
            ui.label(RichText::new("No sound in this file").color(DIM));
        } else {
            ui.label(RichText::new("No loudspeaker found").color(DIM));
        }
    });

    if track != film.sound {
        film.sound = track;
        go_to = go_to.or(Some(here));
    }
    if let Some(to) = go_to {
        film.seek(to)?;
    }
    if toggle {
        film.play(!film.playing())?;
    }
    if let Some(forward) = step {
        put(ui.ctx(), screen, film.step(forward)?);
    }
    if let Some(rest) = film.rest() {
        ui.ctx().request_repaint_after(rest);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_file_with_a_known_film_or_sound_can_be_played() {
        let hit = |codec: &str, size| Hit {
            path: b"/a.mov".to_vec(),
            size,
            length: None,
            modified: 0,
            holds: None,
            codec: codec.into(),
        };
        assert!(plays(&hit("ProRes 422 HQ", Some(1))));
        assert!(plays(&hit("Audio: PCM", Some(1))));
        assert!(!plays(&hit("Other: media, codec not recognized", Some(1))));
        assert!(!plays(&hit("Frames: DPX", Some(1))));
        assert!(!plays(&hit("", Some(1))));
        assert!(!plays(&hit("", None)));
    }

    #[test]
    fn the_file_is_looked_at_before_anything_reads_it() {
        let keep = tempfile::tempdir().unwrap();
        let file = keep.path().join("a.mov");
        let stop = AtomicBool::new(false);
        let gone = look(&file, &stop, || panic!("there is no file"));
        assert!(matches!(gone, Err(Refusal::Because(_))));
        std::fs::write(&file, "made up").unwrap();
        assert!(matches!(look(&file, &stop, || None), Err(Refusal::NoFfmpeg)));
    }

    #[test]
    fn times_read_as_hours_minutes_and_seconds() {
        assert_eq!(time(3725.9), "1:02:05");
        assert_eq!(time(-1.0), "0:00:00");
    }
}
