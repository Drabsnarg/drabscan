//! The Apps view: tick apps, say yes once, and watch them go.

use crate::app::{Action, App};
use crate::apps::{Control, How, InstalledApp, Outcome};
use crate::art::{Art, Want};
use crate::history::{self, Entry};
use crate::theme::{CARD, DIM, LAMP, LIVE};
use drabscan::clock as when;
use drabscan::text::{count, size};
use eframe::egui::{self, CornerRadius, RichText, Ui, vec2};
use std::cmp::Reverse;
use std::collections::BTreeSet;
use std::sync::Arc;
use std::sync::atomic::Ordering;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) enum AppSort {
    #[default]
    Size,
    Name,
    Newest,
}

const SORTS: [(AppSort, &str); 3] =
    [(AppSort::Size, "Largest"), (AppSort::Name, "A to Z"), (AppSort::Newest, "Installed last")];

#[derive(Default)]
pub(crate) struct AppsView {
    /// `None` until they have been read.
    pub list: Option<Vec<InstalledApp>>,
    pub loading: bool,
    ticked: BTreeSet<String>,
    filter: String,
    sort: AppSort,
    /// Waiting for a yes.
    confirm: Option<Vec<InstalledApp>>,
    pub running: Option<Running>,
    results: Vec<String>,
    /// The history is showing instead of the installed apps.
    pub past: bool,
    /// What the log says, newest first.
    pub history: Vec<Entry>,
}

/// Whether these are Mac apps, which are moved to the Trash.
fn all_bundles(apps: &[InstalledApp]) -> bool {
    apps.iter().all(|a| matches!(a.how, How::Bundle(_)))
}

pub(crate) struct Running {
    control: Arc<Control>,
    of: usize,
    /// Every one of them goes to the Trash rather than running an uninstaller.
    trash: bool,
    pub words: String,
}

impl AppsView {
    pub fn loaded(&mut self, mut apps: Vec<InstalledApp>, problems: Vec<String>) {
        apps.sort_by_key(|a| a.name.to_lowercase());
        self.ticked.retain(|key| apps.iter().any(|a| &a.key == key));
        self.list = Some(apps);
        self.loading = false;
        self.results.extend(problems);
    }

    pub fn ended(&mut self, name: &str, outcome: &Outcome) {
        self.results.push(format!("{name}: {}", outcome.words()));
    }

    fn shown(&self) -> Vec<InstalledApp> {
        let filter = self.filter.to_lowercase();
        let fits = |a: &&InstalledApp| {
            a.name.to_lowercase().contains(&filter) || a.publisher.to_lowercase().contains(&filter)
        };
        let mut apps: Vec<_> = self.list.iter().flatten().filter(fits).cloned().collect();
        match self.sort {
            AppSort::Size => apps.sort_by_key(|a| Reverse(a.size)),
            AppSort::Name => {}
            AppSort::Newest => apps.sort_by(|a, b| b.installed.cmp(&a.installed)),
        }
        apps
    }

    fn progress(&self, ui: &mut Ui, running: &Running) {
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(&running.words);
        });
        let hint = if running.trash {
            "Finder moves each app to the Trash, and may ask for your permission or password. \
             Skip it goes on without waiting."
        } else {
            "Each uninstaller has its own window. drabscan goes on when the app is gone. \
             Skip it goes on without waiting."
        };
        ui.label(RichText::new(hint).color(DIM));
        ui.horizontal(|ui| {
            if ui.button("Skip it").clicked() {
                running.control.skip.store(true, Ordering::Relaxed);
            }
            if running.of > 1 && ui.button("Stop after this one").clicked() {
                running.control.stop.store(true, Ordering::Relaxed);
            }
        });
        for line in &self.results {
            ui.label(line);
        }
    }

    pub fn read_history(&mut self, log: &std::path::Path) {
        self.history = history::read(log);
    }

    fn past_runs(&self, ui: &mut Ui) {
        if self.history.is_empty() {
            ui.label("Nothing has been uninstalled from here yet.");
            return;
        }
        let area = egui::ScrollArea::vertical().id_salt("history").auto_shrink(false);
        area.show_rows(ui, 22.0, self.history.len(), |ui, rows| {
            for entry in &self.history[rows] {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(when::local(entry.when)).monospace().color(DIM));
                    let (mark, colour) = if entry.removed() { ("OK", LIVE) } else { ("!", LAMP) };
                    ui.label(RichText::new(mark).color(colour).strong());
                    ui.label(&entry.app);
                    ui.label(RichText::new(&entry.result).color(colour));
                });
            }
        });
    }

    /// What the run that just ended did, until it is dismissed.
    fn last_run(&mut self, ui: &mut Ui) {
        if self.results.is_empty() {
            return;
        }
        let mut dismissed = false;
        egui::Frame::new().fill(CARD).corner_radius(CornerRadius::same(8)).inner_margin(10).show(
            ui,
            |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.heading("What just happened");
                    dismissed = ui.button("Dismiss").clicked();
                });
                egui::ScrollArea::vertical().id_salt("last run").max_height(140.0).show(ui, |ui| {
                    for line in &self.results {
                        ui.label(line);
                    }
                });
            },
        );
        if dismissed {
            self.results.clear();
        }
    }

    pub fn ui(&mut self, ui: &mut Ui, art: &mut Art, actions: &mut Vec<Action>) {
        if let Some(running) = &self.running {
            self.progress(ui, running);
            return;
        }
        if let Some(chosen) = &self.confirm {
            ui.heading(format!("Uninstall {}?", count(chosen.len() as u64, "app")));
            let trash = all_bundles(chosen);
            ui.label(if trash {
                "Each one is moved to the Trash by Finder, one after another. You can put it \
                 back from there until the Trash is emptied."
            } else {
                "Each one's own uninstaller runs, one after another. This cannot be undone."
            });
            let (mut yes, mut no) = (false, false);
            ui.horizontal(|ui| {
                let words = if trash {
                    format!("Yes, move {} to the Trash", chosen.len())
                } else {
                    format!("Yes, uninstall these {}", chosen.len())
                };
                yes = ui.button(RichText::new(words).color(LIVE)).clicked();
                no = ui.button("Cancel").clicked();
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for app in chosen {
                    let by = match app.publisher.as_str() {
                        // A Mac app gives none; where it is says which it is.
                        _ if matches!(app.how, How::Bundle(_)) => app.key.as_str(),
                        "" => "no publisher given",
                        publisher => publisher,
                    };
                    ui.label(format!("• {}  {}  ·  {by}", app.name, app.version));
                    let runs = app.how.runs();
                    if !runs.is_empty() {
                        let words = RichText::new(format!("Runs: {runs}")).small().color(DIM);
                        ui.indent(&app.key, |ui| ui.add(egui::Label::new(words).wrap()));
                    }
                }
            });
            if yes {
                actions.push(Action::Uninstall);
            }
            if no {
                self.confirm = None;
            }
            return;
        }
        if self.list.is_none() {
            ui.label("Reading the installed apps…");
            return;
        }
        ui.horizontal(|ui| {
            ui.selectable_value(&mut self.past, false, "Installed apps");
            let words = format!("History ({})", self.history.len());
            ui.selectable_value(&mut self.past, true, words);
        });
        self.last_run(ui);
        if self.past {
            self.past_runs(ui);
            return;
        }
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Look for");
            let edit = egui::TextEdit::singleline(&mut self.filter).desired_width(220.0);
            ui.add(edit).labelled_by(label.id);
            for (sort, name) in SORTS {
                ui.selectable_value(&mut self.sort, sort, name);
            }
            if ui.button("Refresh").clicked() {
                actions.push(Action::ReadApps);
            }
            let ticked = self.ticked.len();
            let words = format!("Uninstall {}…", count(ticked as u64, "app"));
            if ui.add_enabled(ticked > 0, egui::Button::new(words)).clicked() {
                let all = self.list.iter().flatten();
                self.confirm =
                    Some(all.filter(|a| self.ticked.contains(&a.key)).cloned().collect());
            }
            if ticked > 0 && ui.button("Untick all").clicked() {
                self.ticked.clear();
            }
        });
        ui.separator();
        let shown = self.shown();
        let total: u64 = shown.iter().filter_map(|a| a.size).sum();
        let many = count(shown.len() as u64, "app");
        let words = format!("{many}, {} where a size is given", size(total));
        ui.label(RichText::new(words).color(DIM));
        let ticked = &mut self.ticked;
        let area = egui::ScrollArea::vertical().auto_shrink(false);
        area.show_rows(ui, 26.0, shown.len(), |ui, rows| {
            for app in &shown[rows] {
                ui.horizontal(|ui| {
                    let (spot, _) = ui.allocate_exact_size(vec2(22.0, 22.0), egui::Sense::hover());
                    let own = (!app.icon.is_empty()).then(|| Want::Own(app.icon.clone().into()));
                    let like = if matches!(app.how, How::Bundle(_)) { "app" } else { "exe" };
                    let plain = Want::Kind { extension: like.into(), folder: false };
                    let texture = own.and_then(|w| art.picture(&w)).or_else(|| art.picture(&plain));
                    if let Some(texture) = texture {
                        egui::Image::new(&texture).paint_at(ui, spot);
                    }
                    let mut on = ticked.contains(&app.key);
                    let tick = egui::Checkbox::new(&mut on, &app.name);
                    if ui.add_enabled(app.how != How::None, tick).changed() {
                        if on {
                            ticked.insert(app.key.clone());
                        } else {
                            ticked.remove(&app.key);
                        }
                    }
                    let mut about = vec![app.size.map_or(String::new(), size)];
                    about.extend([&app.installed, &app.publisher, &app.version].map(String::clone));
                    about.retain(|a| !a.is_empty());
                    ui.label(RichText::new(about.join("  ·  ")).color(DIM).small());
                });
            }
        });
    }
}

impl App {
    pub(crate) fn read_apps(&mut self) {
        if !self.apps.loading && self.apps.running.is_none() {
            self.apps.loading = true;
            crate::work::read_apps(self.system.clone(), self.back.clone());
        }
    }

    /// Runs the batch that was just confirmed.
    pub(crate) fn uninstall(&mut self) {
        let Some(chosen) = self.apps.confirm.take() else { return };
        let control = Arc::new(Control::default());
        self.apps.results.clear();
        self.apps.ticked.clear();
        self.apps.past = false;
        let running = Running {
            control: control.clone(),
            of: chosen.len(),
            trash: all_bundles(&chosen),
            words: "Starting…".into(),
        };
        self.apps.running = Some(running);
        let log = crate::apps::log_file(self.store.folder.clone());
        crate::work::uninstall(self.system.clone(), chosen, control, log, self.back.clone());
    }
}
