//! Asking about a change to files, showing how it goes, and what came of it.

use crate::app::App;
use crate::changes::{BIN, Change, Checked, Did, Done, Item, Original, Ready};
use crate::open::system_path;
use crate::theme::{DIM, LAMP, LIVE};
use crate::work;
use drabscan::search::Hit;
use drabscan::text::{count, printable, size};
use drabscan::volumes::{is_inside, path_key};
use eframe::egui::{self, Button, Key, RichText, Ui};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

/// What a click or a key asks to do with the chosen items.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Wish {
    Rename,
    Copy,
    Move,
    Trash,
}

const WISHES: [Wish; 4] = [Wish::Rename, Wish::Copy, Wish::Move, Wish::Trash];

impl Wish {
    fn words(self) -> String {
        match self {
            Wish::Rename => "Rename…".into(),
            Wish::Copy => "Copy to…".into(),
            Wish::Move => "Move to…".into(),
            Wish::Trash => format!("Move to {BIN}…"),
        }
    }
}

/// The question or answer that lies over the window.
enum Sheet {
    Name { item: Item, name: String, fresh: bool },
    Checking,
    Confirm { checked: Box<Checked>, keep_both: bool },
    Told { title: String, lines: Vec<String> },
}

struct Running {
    cancel: Arc<AtomicBool>,
    words: String,
}

#[derive(Default)]
pub(crate) struct Changing {
    sheet: Option<Sheet>,
    running: Option<Running>,
    /// What is no longer where the list says, and when it left.
    gone: BTreeMap<Vec<u8>, i64>,
    /// Folders whose saved scan is out of date by what was done here.
    pub touched: BTreeSet<PathBuf>,
}

impl Changing {
    /// Whether something is being looked at or done.
    pub fn busy(&self) -> bool {
        self.running.is_some() || matches!(self.sheet, Some(Sheet::Checking))
    }

    /// Whether a question lies over the window.
    pub fn asking(&self) -> bool {
        self.sheet.is_some()
    }

    fn free(&self) -> bool {
        self.sheet.is_none() && self.running.is_none()
    }

    pub fn is_gone(&self, path: &[u8]) -> bool {
        let held = |gone: &Vec<u8>| is_inside(path, gone);
        !self.gone.is_empty() && self.gone.keys().any(held)
    }

    /// Forgets what a newer scan knows better.
    pub fn rescanned(&mut self, newer: impl Fn(&[u8], i64) -> bool) {
        self.gone.retain(|path, when| !newer(path, *when));
    }
}

/// The same choices in every place that offers them.
pub(crate) fn offers(ui: &mut Ui, many: usize, free: bool, mut wish: impl FnMut(Wish)) {
    for offer in WISHES {
        let ready = free && many > 0 && (offer != Wish::Rename || many == 1);
        if ui.add_enabled(ready, Button::new(offer.words())).clicked() {
            wish(offer);
            ui.close();
        }
    }
}

fn shown(path: &Path) -> String {
    printable(path.as_os_str().as_encoded_bytes())
}

fn name(path: &Path) -> String {
    path.file_name().map_or_else(|| shown(path), |n| printable(n.as_encoded_bytes()))
}

fn title(checked: &Checked) -> String {
    let many = match checked.ready.as_slice() {
        [one] => format!("“{}”", name(&one.item.path)),
        more => count(more.len() as u64, "item"),
    };
    match &checked.change {
        Change::Rename(new) => format!("Rename {many} to “{}”?", printable(new.as_bytes())),
        Change::Copy(into) => format!("Copy {many} to {}?", shown(into)),
        Change::Move(into) => format!("Move {many} to {}?", shown(into)),
        Change::Trash => format!("Move {many} to the {BIN}?"),
    }
}

fn yes(change: &Change, many: usize) -> String {
    match change {
        Change::Rename(_) => "Yes, rename it".into(),
        Change::Copy(_) => format!("Yes, copy {many}"),
        Change::Move(_) => format!("Yes, move {many}"),
        Change::Trash => format!("Yes, move {many} to the {BIN}"),
    }
}

/// One line for the bottom of the window when everything went as asked.
fn told(done: &[Done]) -> String {
    let many = count(done.len() as u64, "item");
    match done.first().map(|d| &d.result) {
        Some(Ok(Did::Renamed(to))) => format!("Renamed to {}.", name(to)),
        Some(Ok(Did::Copied(_))) => format!("Copied {many}."),
        Some(Ok(Did::Trashed)) => format!("Moved {many} to the {BIN}."),
        _ => format!("Moved {many}."),
    }
}

impl App {
    /// The chosen items that are in the list, in its order. One that a filter
    /// hides is never changed.
    pub fn selection(&self) -> Vec<Vec<u8>> {
        self.selected().iter().map(|hit| hit.path.clone()).collect()
    }

    fn selected(&self) -> Vec<&Hit> {
        if self.marked.is_empty() {
            return Vec::new();
        }
        let hits = self.found.iter().flat_map(|f| &f.hits);
        hits.filter(|h| self.marked.contains(&h.path) && !self.changing.is_gone(&h.path)).collect()
    }

    /// How many are chosen, and what can be done with them.
    pub(crate) fn chosen_bar(&mut self, ui: &mut Ui, wishes: &mut Vec<Wish>) {
        let selected = self.selected();
        if selected.is_empty() {
            return;
        }
        let bytes: u64 = selected.iter().filter_map(|h| h.size.or(h.holds)).sum();
        let words = format!("{} chosen, {}", selected.len(), size(bytes));
        ui.label(RichText::new(words).color(DIM));
        offers(ui, selected.len(), self.changing.free(), |wish| wishes.push(wish));
    }

    fn items(&mut self) -> Vec<Item> {
        let mut items = Vec::new();
        let mut unsayable = 0;
        for hit in self.selected() {
            match system_path(&hit.path) {
                Some(path) => {
                    let bytes = hit.length.or(hit.size).or(hit.holds);
                    items.push(Item { path, folder: hit.size.is_none(), bytes });
                }
                None => unsayable += 1,
            }
        }
        if unsayable > 0 {
            let many = count(unsayable, "item");
            self.messages.push(format!("{many} left out: the system cannot be told the name."));
        }
        items
    }

    /// Starts on what was asked for. Nothing is changed before a yes.
    pub(crate) fn wish(&mut self, wish: Wish) {
        if !self.changing.free() {
            return;
        }
        match wish {
            Wish::Rename => {
                if let [item] = self.items().as_slice() {
                    // Only a name that is valid text can be typed over.
                    let name = item.path.file_name().and_then(|n| n.to_str()).unwrap_or_default();
                    let (item, name) = (item.clone(), name.to_string());
                    self.changing.sheet = Some(Sheet::Name { item, name, fresh: true });
                }
            }
            Wish::Copy | Wish::Move => {
                let title = if wish == Wish::Copy { "Copy to" } else { "Move to" };
                if let Some(into) = rfd::FileDialog::new().set_title(title).pick_folder() {
                    self.put_into(into, wish == Wish::Copy);
                }
            }
            Wish::Trash => {
                let items = self.items();
                self.ask(Change::Trash, items);
            }
        }
    }

    /// Asks about copying or moving what is chosen into a folder.
    pub fn put_into(&mut self, into: PathBuf, copy: bool) {
        let items = self.items();
        self.ask(if copy { Change::Copy(into) } else { Change::Move(into) }, items);
    }

    fn ask(&mut self, change: Change, items: Vec<Item>) {
        if items.is_empty() || self.changing.running.is_some() {
            return;
        }
        self.changing.sheet = Some(Sheet::Checking);
        work::check(self.store.folder.clone(), change, items, self.back.clone());
    }

    pub(crate) fn checked(&mut self, checked: Checked) {
        // One that was put away meanwhile is not asked about any more.
        if !matches!(self.changing.sheet, Some(Sheet::Checking)) {
            return;
        }
        self.changing.sheet = Some(if checked.ready.is_empty() {
            let line = |(path, why): &(PathBuf, String)| format!("{}: {why}", name(path));
            let lines = checked.refused.iter().map(line).collect();
            Sheet::Told { title: "Nothing was changed".into(), lines }
        } else {
            Sheet::Confirm { checked: Box::new(checked), keep_both: false }
        });
    }

    pub(crate) fn change_step(&mut self, words: String) {
        if let Some(running) = &mut self.changing.running {
            running.words = words;
        }
    }

    pub(crate) fn changed(&mut self, change: &Change, done: Vec<Done>, now: i64) {
        self.changing.running = None;
        self.art.forget_files();
        if let Change::Copy(into) | Change::Move(into) = change
            && done.iter().any(|d| d.result.is_ok())
        {
            self.changing.touched.insert(into.clone());
        }
        let mut lines = Vec::new();
        for Done { from, result } in &done {
            let left = match result {
                Ok(Did::Copied(_)) => continue,
                Ok(Did::MovedByCopy(_, Original::Stays(why))) => {
                    lines.push(format!("{}: copied, but the original stays: {why}", name(from)));
                    continue;
                }
                Err(why) => {
                    lines.push(format!("{}: {why}", name(from)));
                    continue;
                }
                Ok(did) => {
                    let for_good = Did::DeletedForGood == *did
                        || matches!(did, Did::MovedByCopy(_, Original::DeletedForGood));
                    if for_good {
                        lines
                            .push(format!("{}: deleted for good, as you told Windows", name(from)));
                    }
                    from
                }
            };
            self.changing.gone.insert(left.as_os_str().as_encoded_bytes().to_vec(), now);
            self.changing.touched.extend(left.parent().map(Path::to_path_buf));
        }
        if lines.is_empty() {
            self.messages.push(told(&done));
        } else {
            let failed = done.iter().filter(|d| d.result.is_err()).count();
            let title = format!("{} of {} done", done.len() - failed, done.len());
            self.changing.sheet = Some(Sheet::Told { title, lines });
        }
        self.after_change();
    }

    /// The bar at the bottom while files are being changed.
    pub(crate) fn changing_bar(&self, ui: &mut Ui) {
        let Some(running) = &self.changing.running else { return };
        ui.horizontal(|ui| {
            ui.spinner();
            ui.label(&running.words);
            if ui.button("Stop changing files").clicked() {
                running.cancel.store(true, Ordering::Relaxed);
            }
        });
    }

    /// The question that lies over everything else, if there is one.
    pub(crate) fn sheet(&mut self, ctx: &egui::Context) {
        let Some(mut sheet) = self.changing.sheet.take() else { return };
        let mut answer = None;
        let modal = egui::Modal::new(egui::Id::unique("change files")).show(ctx, |ui| {
            ui.set_width(520.0_f32.min(ctx.content_rect().width() - 60.0));
            match &mut sheet {
                Sheet::Name { name, fresh, .. } => naming(ui, name, fresh),
                Sheet::Checking => {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label("Looking at the files…");
                    });
                    ui.button("Cancel").clicked().then_some(false)
                }
                Sheet::Confirm { checked, keep_both } => confirm(ui, checked, keep_both),
                Sheet::Told { title, lines } => {
                    ui.heading(&*title);
                    let area = egui::ScrollArea::vertical().max_height(300.0);
                    area.show(ui, |ui| {
                        for line in lines {
                            ui.add(egui::Label::new(&*line).wrap());
                        }
                    });
                    ui.button("OK").clicked().then_some(false)
                }
            }
        });
        answer = answer.or(modal.inner);
        // Escape is a no. A click beside the question is not an answer.
        if answer.is_none() && ctx.input_mut(|i| i.consume_key(egui::Modifiers::NONE, Key::Escape))
        {
            answer = Some(false);
        }
        match (answer, sheet) {
            (None, sheet) => self.changing.sheet = Some(sheet),
            (Some(true), Sheet::Name { item, name, .. }) => {
                self.ask(Change::Rename(name), vec![item]);
            }
            (Some(true), Sheet::Confirm { checked, keep_both }) => {
                self.start_change(*checked, keep_both);
            }
            _ => {}
        }
    }

    fn start_change(&mut self, checked: Checked, keep_both: bool) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.changing.running =
            Some(Running { cancel: cancel.clone(), words: "Starting…".into() });
        self.messages.clear();
        let (store, bin) = (self.store.folder.clone(), self.bin.clone());
        work::change(store, checked, keep_both, bin, cancel, self.back.clone());
    }

    /// Brings the saved scans of this computer's drives up to date after a
    /// change. A network drive waits for its own button, and the list says so.
    fn after_change(&mut self) {
        let touched = std::mem::take(&mut self.changing.touched);
        let Some(data) = &self.data else { return };
        let holds = |root: &Path| {
            let root = path_key(root);
            touched.iter().any(|t| is_inside(&path_key(t), &root))
        };
        let due: Vec<_> = data.refreshable.iter().filter(|r| holds(r)).cloned().collect();
        let waits = data.scans.iter().any(|s| {
            system_path(&s.root).is_some_and(|root| {
                holds(&root) && !due.iter().any(|d| is_inside(&path_key(&root), &path_key(d)))
            })
        });
        if waits {
            let words =
                "The list still shows the last scan of that drive. Refresh it under Drives.";
            self.messages.push(words.into());
        }
        self.refresh_again(due);
    }
}

fn naming(ui: &mut Ui, name: &mut String, fresh: &mut bool) -> Option<bool> {
    ui.heading("Rename");
    let label = ui.label("New name");
    let edit = egui::TextEdit::singleline(name).desired_width(f32::INFINITY);
    let mut output = edit.show(ui);
    let response = output.response.response.clone().labelled_by(label.id);
    if std::mem::take(fresh) {
        response.request_focus();
        // The ending is left out of what typing replaces.
        let stem =
            Path::new(name.as_str()).file_stem().map_or(0, |s| s.to_string_lossy().chars().count());
        let range = egui::text::CCursorRange::two(
            egui::text::CCursor::new(0),
            egui::text::CCursor::new(stem),
        );
        output.state.cursor.set_char_range(Some(range));
        output.state.store(ui.ctx(), response.id);
    }
    let entered = response.lost_focus() && ui.input(|i| i.key_pressed(Key::Enter));
    ui.horizontal(|ui| {
        let yes = ui.button("Next").clicked() || entered;
        let no = ui.button("Cancel").clicked();
        if yes { Some(true) } else { no.then_some(false) }
    })
    .inner
}

fn confirm(ui: &mut Ui, checked: &Checked, keep_both: &mut bool) -> Option<bool> {
    ui.add(egui::Label::new(RichText::new(title(checked)).heading()).wrap());
    for note in &checked.notes {
        ui.add(egui::Label::new(RichText::new(note).color(LAMP)).wrap());
    }
    let copying = matches!(checked.change, Change::Copy(_) | Change::Move(_));
    let taken = checked.ready.iter().filter(|r| r.taken).count();
    if copying {
        if taken > 0 {
            let words =
                format!("{} already there under the same name.", count(taken as u64, "item"));
            ui.label(RichText::new(words).color(LAMP));
        }
        ui.checkbox(keep_both, "Where a name is taken, keep both by adding a number");
        ui.label(RichText::new("Nothing that is there already is replaced.").color(DIM));
    }
    let row = |ui: &mut Ui, ready: &Ready, keep_both: bool| {
        let item = &ready.item;
        let bytes = item.bytes.map_or(String::new(), |b| format!("  ·  {}", size(b)));
        let kind = if item.folder { "  ·  folder with all in it" } else { "" };
        let mut words = format!("• {}{bytes}{kind}", shown(&item.path));
        if ready.taken && !keep_both {
            words.push_str("  ·  name taken, left alone");
        }
        ui.add(egui::Label::new(words).wrap());
    };
    ui.separator();
    egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
        for ready in &checked.ready {
            row(ui, ready, *keep_both);
        }
        if !checked.refused.is_empty() {
            ui.label(RichText::new("Left out").strong());
        }
        for (path, why) in &checked.refused {
            let words = RichText::new(format!("{}: {why}", name(path))).color(DIM);
            ui.add(egui::Label::new(words).wrap());
        }
    });
    ui.separator();
    let many = if *keep_both { checked.ready.len() } else { checked.ready.len() - taken };
    ui.horizontal(|ui| {
        let words = RichText::new(yes(&checked.change, many)).color(LIVE);
        let yes = ui.add_enabled(many > 0, Button::new(words)).clicked();
        let no = ui.button("Cancel").clicked();
        if yes { Some(true) } else { no.then_some(false) }
    })
    .inner
}
