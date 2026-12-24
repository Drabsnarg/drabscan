//! What a scan looks like while it runs: the mark's rings with a beam sweeping
//! round, and the numbers as they climb. Drawn thirty times a second and only
//! while scanning, so it costs the scan next to nothing.

use crate::theme::{self, CREAM, DEPTH, DIM, FOAM, LINE, LIVE, SHOAL};
use drabscan::scan::Progress;
use drabscan::text::{number, size};
use eframe::egui::{self, Color32, CornerRadius, Mesh, Pos2, Rect, Shape, Stroke, Ui, pos2, vec2};
use std::f32::consts::TAU;
use std::time::Duration;

const HEIGHT: f32 = 92.0;

fn at(centre: Pos2, turn: f32, radius: f32) -> Pos2 {
    let (sin, cos) = (turn * TAU).sin_cos();
    centre + vec2(sin, -cos) * radius
}

fn fade(colour: Color32, alpha: f32) -> Color32 {
    colour.gamma_multiply(alpha.clamp(0.0, 1.0))
}

fn radar(ui: &Ui, centre: Pos2, radius: f32, seconds: f32) {
    let painter = ui.painter();
    for (part, colour) in [(1.0, FOAM), (0.68, SHOAL), (0.36, DEPTH)] {
        painter.circle_stroke(centre, radius * part, Stroke::new(1.5, fade(colour, 0.55)));
    }
    // The beam: brightest at its leading edge, fading behind it.
    let head = (seconds * 0.55).fract();
    let mut beam = Mesh::default();
    const STEPS: u32 = 24;
    beam.colored_vertex(centre, fade(LIVE, 0.30));
    for step in 0..=STEPS {
        let behind = step as f32 / STEPS as f32;
        let colour = fade(LIVE, 0.55 * (1.0 - behind));
        beam.colored_vertex(at(centre, head - behind * 0.28, radius), colour);
        if step > 0 {
            beam.add_triangle(0, step, step + 1);
        }
    }
    painter.add(Shape::mesh(beam));
    let pulse = (seconds * 2.4).sin() * 0.5 + 0.5;
    painter.circle_filled(centre, 5.0 + pulse * 3.0, fade(LIVE, 0.25));
    painter.circle_filled(centre, 4.0, LIVE);
    painter.circle_filled(centre, 1.6, CREAM);
}

/// Returns true if Cancel was pressed.
pub(crate) fn show(ui: &mut Ui, progress: Option<&Progress>, words: &str) -> bool {
    ui.ctx().request_repaint_after(Duration::from_millis(33));
    let seconds = ui.input(|i| i.time) as f32;
    let width = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(width, HEIGHT), egui::Sense::hover());
    radar(ui, pos2(rect.left() + 46.0, rect.center().y), 38.0, seconds);

    let painter = ui.painter_at(rect);
    let left = rect.left() + 100.0;
    let say = |y: f32, text: &str, font: egui::FontId, colour: Color32| {
        let at = pos2(left, rect.top() + y);
        painter.text(at, egui::Align2::LEFT_CENTER, text, font, colour)
    };
    let small = egui::FontId::proportional(12.0);
    let (title, figures, done) = match progress {
        Some(&Progress::Listing { files, size: bytes }) => {
            ("LISTING FILES", format!("{}  ·  {}", number(files as u64), size(bytes)), None)
        }
        Some(&Progress::ReadingCodecs { done, total }) => (
            "READING CODECS",
            format!("{} of {}", number(done as u64), number(total as u64)),
            Some(done as f32 / total.max(1) as f32),
        ),
        None => ("SCANNING", words.to_string(), None),
    };
    say(16.0, title, small, DIM);
    say(44.0, &figures, theme::display(32.0), CREAM);

    let track = Rect::from_min_max(
        pos2(left, rect.top() + 70.0),
        pos2(rect.right() - 110.0, rect.top() + 74.0),
    );
    if track.width() > 20.0 {
        painter.rect_filled(track, CornerRadius::same(2), LINE);
        let filled = match done {
            Some(part) => Rect::from_min_size(track.min, vec2(track.width() * part, 4.0)),
            // With no end known, a light runs along the track.
            None => {
                let long = track.width() * 0.22;
                let start = track.left() - long + (seconds * 0.45).fract() * (track.width() + long);
                Rect::from_min_size(pos2(start, track.top()), vec2(long, 4.0)).intersect(track)
            }
        };
        painter.rect_filled(filled, CornerRadius::same(2), LIVE);
    }
    let button =
        Rect::from_min_size(pos2(rect.right() - 92.0, rect.top() + 30.0), vec2(84.0, 30.0));
    ui.put(button, egui::Button::new("Cancel")).clicked()
}
