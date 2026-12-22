//! The Apps view: tick apps, say yes once, and watch them go.

use crate::app::{AMBER, Action, App, DIM};
use crate::apps::{Control, How, InstalledApp, Outcome};
use drabscan::text::{count, size};
use eframe::egui::{self, RichText, Ui};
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
}

pub(crate) struct Running {
    control: Arc<Control>,
    of: usize,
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
        let hint = "Each uninstaller has its own window. drabscan goes on when the app is gone. \
                    Skip it goes on without waiting.";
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

    pub fn ui(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if let Some(running) = &self.running {
            self.progress(ui, running);
            return;
        }
        if let Some(chosen) = &self.confirm {
            ui.heading(format!("Uninstall {}?", count(chosen.len() as u64, "app")));
            ui.label("Each one's own uninstaller runs, one after another. This cannot be undone.");
            let (mut yes, mut no) = (false, false);
            ui.horizontal(|ui| {
                let words = format!("Yes, uninstall these {}", chosen.len());
                yes = ui.button(RichText::new(words).color(AMBER)).clicked();
                no = ui.button("Cancel").clicked();
            });
            ui.separator();
            egui::ScrollArea::vertical().auto_shrink(false).show(ui, |ui| {
                for app in chosen {
                    ui.label(format!("• {}  {}", app.name, app.version));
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
        for line in self.results.iter().rev().take(8).rev() {
            ui.label(line);
        }
        ui.separator();
        let shown = self.shown();
        let total: u64 = shown.iter().filter_map(|a| a.size).sum();
        let many = count(shown.len() as u64, "app");
        let words = format!("{many}, {} where a size is given", size(total));
        ui.label(RichText::new(words).color(DIM));
        let ticked = &mut self.ticked;
        let area = egui::ScrollArea::vertical().auto_shrink(false);
        area.show_rows(ui, 24.0, shown.len(), |ui, rows| {
            for app in &shown[rows] {
                ui.horizontal(|ui| {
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
        let running =
            Running { control: control.clone(), of: chosen.len(), words: "Starting…".into() };
        self.apps.running = Some(running);
        let log = crate::apps::log_file(self.store.folder.clone());
        crate::work::uninstall(self.system.clone(), chosen, control, log, self.back.clone());
    }
}
