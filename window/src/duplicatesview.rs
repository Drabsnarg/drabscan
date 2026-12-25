//! The list of files that are there more than once. It only shows them: the
//! right-click menu here is the one that changes nothing.

use crate::app::{Action, App, Line, ROW, row};
use crate::theme::{DIM, FOAM, LAMP};
use crate::work;
use drabscan::duplicates::Found;
use drabscan::index::NO_DATE;
use drabscan::text::{age, now, number, printable, size};
use eframe::egui::{self, RichText, Ui};
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// The most sets of copies put on screen. Saving the list writes all of them.
const SHOWN: usize = 5_000;

#[derive(Default)]
pub(crate) struct Duplicates {
    photos_only: bool,
    running: Option<Running>,
    /// Scans of network drives that may be read, by their root. None at first.
    picked: BTreeSet<Vec<u8>>,
    answer: Option<Answer>,
    problem: Option<String>,
}

struct Running {
    cancel: Arc<AtomicBool>,
    words: String,
    /// Which loading of the saved scans it goes by.
    loaded: u64,
}

struct Answer {
    found: Found,
    /// Made once, as there can be many.
    lines: Vec<Line>,
    loaded: u64,
}

impl Duplicates {
    pub fn running(&self) -> bool {
        self.running.is_some()
    }

    pub fn step(&mut self, words: String) {
        if let Some(running) = &mut self.running {
            running.words = words;
        }
    }

    pub fn ended(&mut self, result: Result<Option<Found>, String>) {
        let Some(Running { loaded, .. }) = self.running.take() else { return };
        match result {
            Ok(Some(found)) => {
                self.answer = Some(Answer { lines: lines(&found), found, loaded });
            }
            Ok(None) => self.problem = Some("Stopped before the end.".into()),
            Err(e) => self.problem = Some(e),
        }
    }

    /// One line for each copy, for a file.
    pub fn cells(&self) -> Vec<Vec<String>> {
        let Some(Answer { found, .. }) = &self.answer else { return Vec::new() };
        let sets = found.groups.len();
        let mut cells = Vec::new();
        for (at, group) in found.groups.iter().enumerate() {
            for copy in &group.copies {
                let set = format!("Set {} of {sets}", at + 1);
                let details = [Some(set), copy.names_words()];
                cells.push(vec![
                    name(&copy.path),
                    printable(&copy.path),
                    group.length.to_string(),
                    drabscan::clock::file(copy.modified),
                    details.into_iter().flatten().collect::<Vec<_>>().join(", "),
                    String::new(),
                ]);
            }
        }
        cells
    }
}

/// The name and the folder of a path.
fn split(path: &[u8]) -> (String, String) {
    let separator = |b: &u8| *b == b'/' || (cfg!(windows) && *b == b'\\');
    let at = path.iter().rposition(separator).map_or(0, |at| at + 1);
    (printable(&path[at..]), printable(&path[..at]))
}

fn name(path: &[u8]) -> String {
    split(path).0
}

fn lines(found: &Found) -> Vec<Line> {
    let now = now();
    let most = found.groups.first().map_or(1, |group| group.extra()).max(1) as f32;
    let mut lines = Vec::new();
    for group in found.groups.iter().take(SHOWN) {
        let copies = group.copies.len();
        lines.push(Line {
            title: format!("{copies} copies of {}", name(&group.copies[0].path)),
            detail: format!("{} each, {} extra", size(group.length), size(group.extra())),
            bytes: Some(group.extra()),
            place: None,
            share: group.extra() as f32 / most,
            pick: None,
        });
        for copy in &group.copies {
            let (name, folder) = split(&copy.path);
            let changed = match copy.modified {
                NO_DATE => "unknown".into(),
                nanos => age(now, nanos.div_euclid(1_000_000_000)),
            };
            let mut detail = format!("{folder}, last change {changed}");
            if let Some(more) = copy.names_words() {
                detail = format!("{detail}, {more}");
            }
            lines.push(Line {
                title: format!("      {name}"),
                detail: format!("        {detail}"),
                bytes: None,
                place: Some((copy.path.clone(), false)),
                share: 0.0,
                pick: None,
            });
        }
    }
    lines
}

impl App {
    fn find_duplicates(&mut self) {
        let Some(data) = &self.data else { return };
        let cancel = Arc::new(AtomicBool::new(false));
        let scans = data.scans.clone();
        let picked = self.duplicates.picked.iter().cloned().collect();
        self.duplicates.answer = None;
        self.duplicates.problem = None;
        self.duplicates.running = Some(Running {
            cancel: cancel.clone(),
            words: "Starting…".into(),
            loaded: self.loaded,
        });
        let photos_only = self.duplicates.photos_only;
        work::compare(scans, picked, photos_only, cancel, self.back.clone());
    }

    pub(crate) fn duplicates(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.heading("Which files are there twice?");
        let what = "drabscan compares the files it has scanned and lists those with exactly \
                    the same content, whatever their names. It is only a list: nothing is moved, \
                    renamed or deleted. Programs keep copies on purpose, so a copy in one of \
                    their folders is best left alone.";
        ui.add(egui::Label::new(RichText::new(what).color(DIM)).wrap());
        let running = self.duplicates.running();
        let Some(data) = &self.data else { return };
        let on_network = data.scans.iter().filter(|scan| {
            let root = drabscan::volumes::stored_path(&scan.root);
            scan.network || root.is_some_and(|root| data.volumes.is_network(&root))
        });
        ui.add_enabled_ui(!running, |ui| {
            ui.horizontal(|ui| {
                let only = &mut self.duplicates.photos_only;
                ui.selectable_value(only, false, "All files");
                ui.selectable_value(only, true, "Photos only");
            });
            for scan in on_network {
                let mut on = self.duplicates.picked.contains(&scan.root);
                let words = format!("Also read {}, a network drive", printable(&scan.root));
                if ui.checkbox(&mut on, words).changed() {
                    if on {
                        self.duplicates.picked.insert(scan.root.clone());
                    } else {
                        self.duplicates.picked.remove(&scan.root);
                    }
                }
            }
        });
        let scanned = !data.scans.is_empty();
        ui.horizontal(|ui| {
            let button = egui::Button::new("Find duplicates");
            if ui.add_enabled(scanned && !running, button).clicked() {
                self.find_duplicates();
            }
            if let Some(running) = &self.duplicates.running {
                if ui.button("Stop").clicked() {
                    running.cancel.store(true, Ordering::Relaxed);
                }
                ui.label(RichText::new(&running.words).color(DIM));
            }
        });
        if !scanned {
            ui.label(RichText::new("Scan a folder or a drive first.").color(DIM));
        }
        if let Some(problem) = &self.duplicates.problem {
            ui.label(problem);
        }
        let Some(Answer { found, lines, loaded }) = &self.duplicates.answer else { return };
        let label = |ui: &mut Ui, words: RichText| ui.add(egui::Label::new(words).wrap());
        label(ui, RichText::new(found.words()).color(FOAM));
        if found.groups.len() > SHOWN {
            let words = format!("The first {} are shown.", number(SHOWN as u64));
            label(ui, RichText::new(words).color(DIM));
        }
        if *loaded != self.loaded {
            let words = "Drives were scanned again since. Look again to bring this up to date.";
            label(ui, RichText::new(words).color(LAMP));
        }
        if found.network > 0 {
            let words = format!("{}. Tick a drive above to include it.", found.network_words());
            label(ui, RichText::new(words).color(DIM));
        }
        if found.online_only > 0 {
            label(ui, RichText::new(format!("{}.", found.online_words())).color(DIM));
        }
        if let Some((path, why)) = found.unread.first() {
            let files = found.count(found.unread.len());
            let first = printable(path);
            let words = format!("Could not compare {files}. The first is {first}: {why}.");
            label(ui, RichText::new(words).color(DIM));
        }
        let bottom = (ui.available_height() - 34.0).max(ROW);
        egui::ScrollArea::vertical()
            .id_salt("duplicates")
            .auto_shrink(false)
            .max_height(bottom)
            .show_rows(ui, ROW, lines.len(), |ui, shown| {
                for line in &lines[shown] {
                    row(ui, line, actions);
                }
            });
        let exportable = !lines.is_empty() && !self.saving;
        if ui.add_enabled(exportable, egui::Button::new("Export list…")).clicked() {
            actions.push(Action::Export);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use drabscan::duplicates::{Copy, Group};

    #[test]
    fn a_very_long_list_is_cut_on_screen_and_saved_whole() {
        let copy = |name: String| Copy { path: name.into(), modified: NO_DATE, more_names: 0 };
        let group = |n: usize| Group {
            length: 1,
            copies: ["a", "b"].map(|side| copy(format!("/made-up/{side}/{n}"))).into(),
        };
        let groups: Vec<_> = (0..SHOWN + 10).map(group).collect();
        let found = Found { files: groups.len() * 2, groups, ..Found::default() };
        assert_eq!(lines(&found).len(), SHOWN * 3);
        let answer = Some(Answer { lines: Vec::new(), found, loaded: 0 });
        let view = Duplicates { answer, ..Duplicates::default() };
        assert_eq!(view.cells().len(), (SHOWN + 10) * 2);
    }
}
