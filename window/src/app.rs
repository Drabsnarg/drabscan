//! What the window shows and what a click does.

use crate::apps::{Apps, System};
use crate::appsview::AppsView;
use crate::ring::{self, Geometry, LEVELS};
use crate::saved::{self, KINDS, Narrow, Saved};
use crate::work::{self, Back, Criteria, Data, Export, Found, Message, Scan, Sort};
use crate::{icon, open};
use drabscan::index::Store;
use drabscan::job::Event;
use drabscan::map::{Item, Slice};
use drabscan::report::{self, Row, Selection};
use drabscan::text::{self, count, number, printable, size};
use eframe::egui::{
    self, Align, Color32, CornerRadius, FontId, Key, Layout, Rect, RichText, Role, Sense, Stroke,
    TextStyle, Ui, WidgetInfo, pos2, vec2,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

const INK: Color32 = Color32::from_rgb(22, 24, 32);
const PANEL: Color32 = Color32::from_rgb(30, 33, 43);
pub(crate) const AMBER: Color32 = Color32::from_rgb(240, 171, 68);
const PAPER: Color32 = Color32::from_rgb(236, 232, 222);
pub(crate) const DIM: Color32 = Color32::from_rgb(150, 152, 164);
const ROW: f32 = 40.0;
/// Slices thinner than this part of a turn are drawn together.
const SMALLEST: f64 = 0.004;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Find,
    Codec,
    Project,
    Age,
    Archive,
    LeftOut,
}

/// What fills the window.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum View {
    Folders,
    Files,
    Split,
    Apps,
}

const VIEWS: [(View, &str); 4] = [
    (View::Folders, "Folders"),
    (View::Files, "Files"),
    (View::Split, "Split"),
    (View::Apps, "Apps"),
];

const SORTS: [(Sort, &str); 4] = [
    (Sort::Largest, "Largest first"),
    (Sort::Newest, "Newest first"),
    (Sort::Oldest, "Oldest first"),
    (Sort::Name, "By name"),
];

/// What a click on a row of a breakdown, or on a folder, asks to see.
#[derive(Debug, Clone)]
pub(crate) enum Pick {
    Codec(String),
    Age(String),
    Folder(Vec<u8>),
    Loose,
}

const TABS: [(Tab, &str); 6] = [
    (Tab::Find, "Find"),
    (Tab::Codec, "Codec"),
    (Tab::Project, "Project"),
    (Tab::Age, "Age"),
    (Tab::Archive, "Archive"),
    (Tab::LeftOut, "Left out"),
];

/// One line of a list.
struct Line {
    title: String,
    detail: String,
    bytes: Option<u64>,
    /// Where it is, and whether that is a folder.
    place: Option<(Vec<u8>, bool)>,
    /// How much of the whole this is, from 0 to 1.
    share: f32,
    /// What a click on it lists.
    pick: Option<Pick>,
}

/// Something a click asks for, carried out once the frame is drawn.
pub(crate) enum Action {
    Reveal(Vec<u8>, bool),
    Copy(String),
    Export,
    Focus(usize),
    ChooseFolder,
    ScanTicked,
    Cancel,
    Retry,
    List(Box<Pick>),
    SaveFilter,
    UseFilter(usize),
    ForgetFilter(usize),
    ReadApps,
    Uninstall,
}

pub struct App {
    pub(crate) store: Store,
    pub(crate) back: Back,
    pub(crate) system: Arc<dyn Apps>,
    pub(crate) apps: AppsView,
    view: View,
    narrow: Narrow,
    sort: Sort,
    saved: Vec<Saved>,
    save_as: String,
    inbox: Receiver<Message>,
    data: Option<Data>,
    loading: bool,

    tab: Tab,
    focus: usize,
    slices: Vec<Slice>,
    slices_of: Option<usize>,
    /// Where the ring was last drawn.
    shape: Option<Geometry>,
    /// What the last right-click on the ring was on.
    picked: Option<Item>,

    drives_open: bool,
    ticked: BTreeSet<PathBuf>,

    query: String,
    found: Option<Found>,
    searching: bool,

    free: String,
    idle: String,
    archive: Option<(String, Vec<Row>)>,

    cancel: Option<Arc<AtomicBool>>,
    progress: String,
    messages: Vec<String>,
    /// Folders whose result looked like a drive had gone away.
    refused: Vec<PathBuf>,
    saving: bool,
}

fn style(ctx: &egui::Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.all_styles_mut(|style| {
        let v = &mut style.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = INK;
        v.override_text_color = Some(PAPER);
        v.selection.bg_fill = Color32::from_rgb(104, 76, 34);
        v.selection.stroke = Stroke::new(1.0, AMBER);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0, AMBER);
        for widget in [&mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active] {
            widget.corner_radius = CornerRadius::same(2);
        }
        style.spacing.item_spacing = vec2(8.0, 6.0);
        style.spacing.button_padding = vec2(10.0, 4.0);
    });
}

impl App {
    pub fn new(ctx: egui::Context, store: Store) -> App {
        App::with_apps(ctx, store, Arc::new(System::default()))
    }

    /// With the apps read from somewhere else, so that tests uninstall nothing real.
    pub fn with_apps(ctx: egui::Context, store: Store, system: Arc<dyn Apps>) -> App {
        style(&ctx);
        let (back, inbox) = work::channel(ctx);
        let store_folder = store.folder.clone();
        let mut app = App {
            store,
            back,
            system,
            apps: AppsView::default(),
            view: View::Split,
            narrow: Narrow::default(),
            sort: Sort::default(),
            saved: saved::load(&store_folder),
            save_as: String::new(),
            inbox,
            data: None,
            loading: false,
            tab: Tab::Project,
            focus: 0,
            slices: Vec::new(),
            slices_of: None,
            shape: None,
            picked: None,
            drives_open: true,
            ticked: BTreeSet::new(),
            query: String::new(),
            found: None,
            searching: false,
            free: "500 GB".into(),
            idle: "6m".into(),
            archive: None,
            cancel: None,
            progress: String::new(),
            messages: Vec::new(),
            refused: Vec::new(),
            saving: false,
        };
        app.reload();
        app
    }

    /// Whether anything is still being worked on.
    pub fn busy(&self) -> bool {
        let apps = self.apps.loading || self.apps.running.is_some();
        self.loading || self.searching || self.saving || self.cancel.is_some() || apps
    }

    pub fn files_shown(&self) -> u64 {
        self.data.as_ref().map_or(0, |d| d.map.files(0))
    }

    pub fn found(&self) -> usize {
        self.found.as_ref().map_or(0, |f| f.total)
    }

    pub fn ticked(&self) -> &BTreeSet<PathBuf> {
        &self.ticked
    }

    pub fn show(&mut self, tab: Tab) {
        self.tab = tab;
        if matches!(self.view, View::Folders | View::Apps) {
            self.view = View::Split;
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn set_view(&mut self, view: View) {
        self.view = view;
        if view == View::Apps && self.apps.list.is_none() {
            self.read_apps();
        }
    }

    /// The name of the folder in the middle of the ring.
    pub fn focus_name(&self) -> String {
        self.data.as_ref().map_or(String::new(), |d| d.map.name(self.focus))
    }

    /// A point on the screen in ring `level`, `turn` of the way round from the
    /// top. Level 0 is the middle.
    pub fn ring_point(&self, turn: f32, level: usize) -> Option<egui::Pos2> {
        let shape = self.shape.as_ref()?;
        let radius = match level {
            0 => 0.0,
            _ => shape.hole + shape.width * (level as f32 - 0.5),
        };
        Some(shape.point(turn, radius))
    }

    fn reload(&mut self) {
        // Let go of the old answers first, so two sets are never held at once.
        self.data = None;
        self.found = None;
        self.archive = None;
        self.slices_of = None;
        self.picked = None;
        self.focus = 0;
        self.loading = true;
        work::load(self.store.clone_folder(), self.back.clone());
    }

    /// Scans these folders one after another. Naming a network drive here is
    /// what picks it.
    pub fn scan(&mut self, paths: Vec<PathBuf>, replace: bool) {
        if paths.is_empty() || self.cancel.is_some() {
            return;
        }
        let cancel = Arc::new(AtomicBool::new(false));
        self.cancel = Some(cancel.clone());
        self.messages.clear();
        self.refused.clear();
        self.progress = "Starting…".into();
        work::scan(self.store.clone_folder(), Scan { paths, replace, cancel }, self.back.clone());
    }

    fn receive(&mut self) {
        while let Ok(message) = self.inbox.try_recv() {
            match message {
                Message::Loaded(data) => {
                    self.loading = false;
                    self.messages.extend(data.problems.iter().cloned());
                    // With something to look at, the drive list gets out of the way.
                    self.drives_open = data.scans.is_empty();
                    self.data = Some(*data);
                    self.search();
                }
                Message::Found(found) => {
                    self.searching = false;
                    self.found = Some(*found);
                    // The box may have changed while this was being looked for.
                    self.search();
                }
                Message::Scan(Event::Progress(p)) => self.progress = work::progress_words(&p),
                Message::Scan(Event::Network(shown)) => self
                    .messages
                    .push(format!("Scanning {shown}, a network drive, because you picked it.")),
                Message::Scan(Event::StartingOver(why)) => {
                    self.messages.push(format!("Starting over: {why}."));
                }
                Message::Scan(Event::LogProblem(e)) => {
                    self.messages.push(format!("Could not write to the log: {e}"));
                }
                Message::Scanned(path, Ok(words)) => {
                    let shown = printable(path.as_os_str().as_encoded_bytes());
                    self.messages.push(format!("Scanned {shown}: {words}"));
                }
                Message::Scanned(path, Err(failed)) => {
                    if failed.can_replace {
                        self.refused.push(path);
                    }
                    self.messages.push(if failed.cancelled {
                        "Scan cancelled. Earlier scans are kept.".into()
                    } else {
                        failed.message
                    });
                }
                Message::ScansEnded => {
                    self.cancel = None;
                    self.progress.clear();
                    self.reload();
                }
                Message::Apps(list, problems) => self.apps.loaded(list, problems),
                Message::Uninstalling(words) => {
                    if let Some(running) = &mut self.apps.running {
                        running.words = words;
                    }
                }
                Message::Uninstalled(name, outcome) => self.apps.ended(&name, &outcome),
                Message::BatchEnded => {
                    self.apps.running = None;
                    self.apps.loading = true;
                }
                Message::Saved(result) => {
                    self.saving = false;
                    self.messages.push(match result {
                        Ok(path) => format!("Saved {}", path.display()),
                        Err(e) => e,
                    });
                }
            }
        }
    }

    /// What the box and the filters ask for, if anything.
    fn criteria(&self) -> Option<Criteria> {
        let text = self.query.trim().to_string();
        let (filter, _) = self.narrow.filter();
        let asked = !text.is_empty() || filter.asks();
        asked.then_some(Criteria { text, filter, sort: self.sort })
    }

    /// Looks for it, one search at a time.
    fn search(&mut self) {
        let Some(criteria) = self.criteria() else {
            self.found = None;
            return;
        };
        let Some(data) = &self.data else { return };
        if self.searching || self.found.as_ref().is_some_and(|f| f.criteria == criteria) {
            return;
        }
        self.searching = true;
        work::find(data.scans.clone(), criteria, self.back.clone());
    }

    /// Shows the files a row of a breakdown, or a folder, stands for.
    fn list(&mut self, pick: Pick) {
        self.narrow = Narrow::default();
        self.query.clear();
        match pick {
            Pick::Codec(name) => self.narrow.codec = Some(name),
            Pick::Age(row) => self.narrow.age = Some(row),
            Pick::Folder(path) => self.narrow.folder = Some(path),
            Pick::Loose => self.narrow.loose = true,
        }
        self.show(Tab::Find);
        self.search();
    }

    // ------------------------------------------------------------- lists

    fn lines(&self) -> Vec<Line> {
        let Some(data) = &self.data else { return Vec::new() };
        let now = text::now();
        let total = data.map.size(0).max(1) as f32;
        let share = |bytes: u64| bytes as f32 / total;
        let from_row = |row: &Row| {
            let mut detail = count(row.files, "file");
            if let Some(newest) = row.newest {
                detail = format!("{detail}, last change {}", text::age(now, newest));
            }
            if row.incomplete {
                detail.push_str(", part of it was not read");
            }
            Line {
                title: row.name.clone(),
                detail,
                bytes: Some(row.size),
                place: row.path.clone().map(|p| (p, true)),
                share: share(row.size),
                pick: match (self.tab, &row.path) {
                    (Tab::Codec, _) => Some(Pick::Codec(row.name.clone())),
                    (Tab::Age, _) => Some(Pick::Age(row.name.clone())),
                    (_, Some(path)) => Some(Pick::Folder(path.clone())),
                    (Tab::Project, None) if row.other => Some(Pick::Loose),
                    _ => None,
                },
            }
        };
        let plain = |title: String, detail: String, place: Option<(Vec<u8>, bool)>| Line {
            title,
            detail,
            bytes: None,
            place,
            share: 0.0,
            pick: None,
        };
        match self.tab {
            Tab::Codec => data.codecs.iter().map(from_row).collect(),
            Tab::Project => data.projects.iter().map(from_row).collect(),
            Tab::Age => data.ages.iter().map(from_row).collect(),
            Tab::Archive => self.archive.iter().flat_map(|(_, rows)| rows).map(from_row).collect(),
            Tab::Find => {
                let hits = self.found.iter().flat_map(|f| &f.hits);
                hits.map(|hit| {
                    let path = printable(&hit.path);
                    let name = path.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
                    let detail = format!("{}  ·  {path}", work::hit_details(hit, now));
                    Line {
                        title: name,
                        detail,
                        bytes: hit.size,
                        place: Some((hit.path.clone(), hit.size.is_none())),
                        share: share(hit.size.unwrap_or(0)),
                        pick: hit.size.is_none().then(|| Pick::Folder(hit.path.clone())),
                    }
                })
                .collect()
            }
            Tab::LeftOut => {
                let gaps = &data.gaps;
                let mut lines = Vec::new();
                for (path, source) in &gaps.network {
                    let from = printable(source.as_bytes());
                    lines.push(plain(
                        printable(path),
                        format!("Network drive, not picked  ·  {from}"),
                        None,
                    ));
                }
                for root in &gaps.stopped_early {
                    let why = "The scan stopped early. Scan it again to finish.";
                    lines.push(plain(printable(root), why.into(), Some((root.clone(), true))));
                }
                if gaps.online_only > 0 {
                    let folders = count(gaps.online_only as u64, "folder");
                    lines.push(plain(folders, "Stored online only, not opened".into(), None));
                }
                for (path, reason) in &data.unread {
                    let detail = format!("Could not be read: {reason}");
                    lines.push(plain(printable(path), detail, Some((path.clone(), true))));
                }
                lines
            }
        }
    }

    /// The list on screen as cells for a file.
    fn export(&self) -> Option<Export> {
        if self.tab == Tab::Find {
            let data = self.data.as_ref()?;
            let found = self.found.as_ref()?;
            return Some(Export::Search(data.scans.clone(), Box::new(found.criteria.clone())));
        }
        let cells = |line: Line| {
            let path = line.place.map_or(String::new(), |(p, _)| printable(&p));
            let bytes = line.bytes.map_or(String::new(), |b| b.to_string());
            vec![line.title, path, bytes, line.detail]
        };
        Some(Export::Rows(self.lines().into_iter().map(cells).collect()))
    }

    /// Saves the list on screen. An existing file is never replaced.
    pub fn export_to(&mut self, to: &Path) {
        if let Some(export) = self.export() {
            self.saving = true;
            work::save(export, to.into(), self.back.clone());
        }
    }

    fn suggest(&mut self) {
        let Some(data) = &self.data else { return };
        let free = text::parse_size(&self.free);
        let idle = text::parse_days(&self.idle);
        let (free, idle) = match (free, idle) {
            (Ok(free), Ok(idle)) => (free, idle),
            (Err(e), _) | (_, Err(e)) => {
                self.archive = Some((e, Vec::new()));
                return;
            }
        };
        let plan = report::archive(&Selection::all(&data.scans), 1, free, idle, text::now());
        let projects = count(plan.projects.len() as u64, "project");
        let words = if plan.enough {
            format!("Archiving {projects} frees {}.", size(plan.size))
        } else {
            format!(
                "Not enough: {projects} unchanged that long add up to {}. Try a shorter time.",
                size(plan.size)
            )
        };
        self.archive = Some((words, plan.projects));
    }

    // ----------------------------------------------------------- drawing

    fn header(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.horizontal(|ui| {
            let (rect, _) = ui.allocate_exact_size(vec2(22.0, 22.0), Sense::hover());
            paint_mark(ui, rect);
            ui.label(RichText::new("drabscan").size(18.0).strong());
            ui.add_space(12.0);
            for (view, name) in VIEWS {
                if ui.selectable_label(self.view == view, name).clicked() {
                    self.set_view(view);
                }
            }
            ui.separator();
            if ui.button("Scan a folder…").clicked() {
                actions.push(Action::ChooseFolder);
            }
            ui.toggle_value(&mut self.drives_open, "Drives");
            if let Some(data) = &self.data
                && !data.scans.is_empty()
            {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let files = count(data.map.files(0), "file");
                    ui.label(format!("{} in {files}", size(data.map.size(0))));
                });
            }
        });
    }

    fn footer(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if self.cancel.is_some() {
            ui.horizontal(|ui| {
                ui.spinner();
                ui.label(&self.progress);
                if ui.button("Cancel").clicked() {
                    actions.push(Action::Cancel);
                }
            });
        }
        for message in self.messages.iter().rev().take(4).rev() {
            ui.label(message);
        }
        if !self.refused.is_empty() && self.cancel.is_none() {
            ui.horizontal(|ui| {
                ui.label("If what was found is right:");
                if ui.button("Scan again and replace").clicked() {
                    actions.push(Action::Retry);
                }
            });
        }
        if self.cancel.is_none() && self.messages.is_empty() {
            let promise = if self.view == View::Apps {
                "Only apps you tick and confirm are uninstalled, by their own uninstallers."
            } else {
                "drabscan never changes, moves or deletes your files."
            };
            ui.label(RichText::new(promise).color(DIM));
        }
    }

    fn drives(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.heading("Drives");
        ui.label(RichText::new("Nothing is read until you tick it and scan.").color(DIM));
        let Some(data) = &self.data else { return };
        let now = text::now();
        let scanning = self.cancel.is_some();
        egui::ScrollArea::vertical().max_height(ui.available_height() - 40.0).show(ui, |ui| {
            for drive in &data.drives {
                let mut on = self.ticked.contains(&drive.path);
                let name = printable(drive.path.as_os_str().as_encoded_bytes());
                if ui.checkbox(&mut on, name).changed() {
                    if on {
                        self.ticked.insert(drive.path.clone());
                    } else {
                        self.ticked.remove(&drive.path);
                    }
                }
                let kind = if drive.network { "network" } else { "local" };
                let from = printable(drive.source.as_bytes());
                let detail = format!("{kind}, {}  {from}", drive.status.words(now));
                ui.indent(&drive.path, |ui| ui.label(RichText::new(detail).color(DIM).small()));
            }
        });
        let ready = !self.ticked.is_empty() && !scanning;
        if ui.add_enabled(ready, egui::Button::new("Scan ticked drives")).clicked() {
            actions.push(Action::ScanTicked);
        }
    }

    fn centre(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let Some(data) = &self.data else {
            ui.centered_and_justified(|ui| ui.label("Opening the saved scans…"));
            return;
        };
        if data.map.size(0) == 0 {
            ui.centered_and_justified(|ui| {
                ui.label("Nothing to show yet.\nScan a folder, or tick a drive and scan it.")
            });
            return;
        }
        let map = &data.map;
        ui.horizontal_wrapped(|ui| {
            let mut trail = vec![self.focus];
            while let Some(parent) = map.parent(trail[trail.len() - 1]) {
                trail.push(parent);
            }
            for (at, &folder) in trail.iter().enumerate().rev() {
                if ui.selectable_label(at == 0, map.name(folder)).clicked() {
                    actions.push(Action::Focus(folder));
                }
                if at > 0 {
                    ui.label(RichText::new("›").color(DIM));
                }
            }
        });
        if ui.button("List these files").clicked()
            && let Some(path) = map.item_path(Item::Folder(self.focus))
        {
            actions.push(Action::List(Box::new(Pick::Folder(path))));
        }
        if self.slices_of != Some(self.focus) {
            self.slices = map.arcs(self.focus, LEVELS, SMALLEST);
            self.slices_of = Some(self.focus);
        }
        let (response, painter) = ui.allocate_painter(ui.available_size(), Sense::click());
        let radius = response.rect.size().min_elem() / 2.0 - 8.0;
        if radius < 40.0 {
            return;
        }
        let shape = Geometry::fitting(response.rect.center(), radius);
        self.shape = Some(shape);
        let Some(shape) = &self.shape else { return };
        let pointer = response.hover_pos();
        let under = pointer.and_then(|at| shape.hit(&self.slices, at));
        let menu_open = response.context_menu_opened();
        let marked = if menu_open { self.picked } else { under.map(|s| s.item) };
        ring::paint(&painter, shape, &self.slices, marked, PANEL);

        // The centre says what the pointer is on, or else what the ring shows.
        let (name, bytes) = match under {
            Some(slice) => (map.item_name(slice.item), slice.size),
            None => (map.name(self.focus), map.size(self.focus)),
        };
        let short = shorten(&name, (shape.hole / 4.5) as usize);
        let text = |dy: f32, what: &str, points: f32, colour: Color32| {
            let at = shape.centre + vec2(0.0, dy);
            let font = FontId::proportional(points);
            painter.text(at, egui::Align2::CENTER_CENTER, what, font, colour);
        };
        text(-20.0, &short, 14.0, PAPER);
        text(4.0, &size(bytes), 22.0, AMBER);
        let share = bytes as f64 * 100.0 / map.size(self.focus).max(1) as f64;
        match (under, map.parent(self.focus)) {
            (Some(_), _) => text(28.0, &format!("{share:.1}%"), 12.0, DIM),
            (None, Some(_)) => text(28.0, "click to go back", 12.0, DIM),
            (None, None) => {}
        }

        if response.clicked()
            && let Some(at) = response.interact_pointer_pos()
        {
            if shape.in_hole(at) {
                if let Some(parent) = map.parent(self.focus) {
                    actions.push(Action::Focus(parent));
                }
            } else if let Some(Slice { item: Item::Folder(folder), .. }) =
                shape.hit(&self.slices, at)
            {
                actions.push(Action::Focus(folder));
            }
        }
        if response.secondary_clicked() {
            self.picked = under.map(|s| s.item);
        }
        if let Some(slice) = under
            && !menu_open
        {
            let tip = format!("{}\n{}", map.item_name(slice.item), size(slice.size));
            response.clone().on_hover_text_at_pointer(tip);
        }
        if let Some(item) = self.picked {
            let place = map.item_path(item).map(|p| (p, !matches!(item, Item::File { .. })));
            response.context_menu(|ui| menu(ui, &map.item_name(item), &place, false, actions));
        }
    }

    /// The filter buttons and boxes above the list of files. Nothing here
    /// needs to be typed as a search word.
    fn filters(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let mut changed = false;
        let narrow = &mut self.narrow;
        ui.horizontal_wrapped(|ui| {
            for (at, (name, _)) in KINDS.iter().enumerate() {
                changed |= ui.selectable_value(&mut narrow.kind, at, *name).changed();
            }
        });
        ui.horizontal_wrapped(|ui| {
            let mut entry = |ui: &mut Ui, name: &str, hint: &str, width: f32, text: &mut String| {
                let label = ui.label(name);
                let edit = egui::TextEdit::singleline(text).hint_text(hint).desired_width(width);
                changed |= ui.add(edit).labelled_by(label.id).changed();
            };
            entry(ui, "Type", "mov, mxf", 80.0, &mut narrow.types);
            entry(ui, "Bigger than", "1GB", 56.0, &mut narrow.over);
            entry(ui, "Smaller than", "10GB", 56.0, &mut narrow.under_size);
        });
        let data = self.data.as_ref();
        ui.horizontal_wrapped(|ui| {
            let codecs = data.iter().flat_map(|d| d.codecs.iter().map(|r| r.name.as_str()));
            changed |= choice(ui, "codec", "Any codec", codecs, &mut narrow.codec);
            let ages = data.iter().flat_map(|d| d.ages.iter().map(|r| r.name.as_str()));
            changed |= choice(ui, "age", "Any date", ages, &mut narrow.age);
            let shown = narrow.folder.as_ref().map(|f| shorten(&printable(f), 28));
            let shown = shown.unwrap_or_else(|| "All drives and folders".into());
            egui::ComboBox::from_id_salt("where").selected_text(shown).show_ui(ui, |ui| {
                changed |= ui
                    .selectable_value(&mut narrow.folder, None, "All drives and folders")
                    .changed();
                for scan in data.iter().flat_map(|d| d.scans.iter()) {
                    let root = Some(scan.root.clone());
                    changed |= ui
                        .selectable_value(&mut narrow.folder, root, printable(&scan.root))
                        .changed();
                }
            });
            let now = SORTS.iter().find(|s| s.0 == self.sort).map_or("", |s| s.1);
            egui::ComboBox::from_id_salt("sort").selected_text(now).show_ui(ui, |ui| {
                for (sort, name) in SORTS {
                    changed |= ui.selectable_value(&mut self.sort, sort, name).changed();
                }
            });
        });
        ui.horizontal_wrapped(|ui| {
            changed |= ui.checkbox(&mut narrow.match_case, "Match case").changed();
            changed |= ui.checkbox(&mut narrow.whole_word, "Whole word").changed();
            changed |= ui.checkbox(&mut narrow.match_path, "Search folder names too").changed();
        });
        if narrow.loose && ui.button("Not in a project folder  ×").clicked() {
            narrow.loose = false;
            changed = true;
        }
        ui.horizontal_wrapped(|ui| {
            if ui.button("Clear filters").clicked() {
                *narrow = Narrow::default();
                self.query.clear();
                changed = true;
            }
            let label = ui.label("Save as");
            let edit = egui::TextEdit::singleline(&mut self.save_as).desired_width(100.0);
            ui.add(edit).labelled_by(label.id);
            let ready = !self.save_as.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new("Save these filters")).clicked() {
                actions.push(Action::SaveFilter);
            }
        });
        if !self.saved.is_empty() {
            ui.horizontal_wrapped(|ui| {
                ui.label("Saved:");
                for (at, filter) in self.saved.iter().enumerate() {
                    let button = ui.button(&filter.name);
                    if button.clicked() {
                        actions.push(Action::UseFilter(at));
                    }
                    button.context_menu(|ui| {
                        if ui.button("Forget this filter").clicked() {
                            actions.push(Action::ForgetFilter(at));
                            ui.close();
                        }
                    });
                }
            });
        }
        if changed {
            self.search();
        }
    }

    fn keep_saved(&mut self) {
        if let Err(e) = saved::store(&self.store.folder, &self.saved) {
            self.messages.push(format!("Could not keep the saved filters: {e}"));
        }
    }

    fn side(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.horizontal_wrapped(|ui| {
            for (tab, name) in TABS {
                ui.selectable_value(&mut self.tab, tab, name);
            }
        });
        ui.separator();
        match self.tab {
            Tab::Find => {
                ui.horizontal(|ui| {
                    let label = ui.label("Name");
                    let edit = egui::TextEdit::singleline(&mut self.query)
                        .hint_text("words in the name, or a pattern such as *.mov")
                        .desired_width(f32::INFINITY);
                    if ui.add(edit).labelled_by(label.id).changed() {
                        self.search();
                    }
                });
                self.filters(ui, actions);
                let typed = self.found.as_ref().and_then(|f| f.problem.clone());
                let problem = self.narrow.filter().1.or(typed);
                let note = match &self.found {
                    _ if self.searching => "Looking…".into(),
                    _ if problem.is_some() => problem.unwrap_or_default(),
                    Some(f) if f.total > f.hits.len() => format!(
                        "{} found, the largest {} shown",
                        number(f.total as u64),
                        number(f.hits.len() as u64)
                    ),
                    Some(f) => format!("{} found", number(f.total as u64)),
                    None => String::new(),
                };
                ui.label(RichText::new(note).color(DIM));
            }
            Tab::Archive => {
                ui.horizontal(|ui| {
                    let label = ui.label("Free up");
                    let free = egui::TextEdit::singleline(&mut self.free).desired_width(70.0);
                    let free = ui.add(free).labelled_by(label.id);
                    let label = ui.label("unchanged for");
                    let idle = egui::TextEdit::singleline(&mut self.idle).desired_width(40.0);
                    let idle = ui.add(idle).labelled_by(label.id);
                    let entered = (free.lost_focus() || idle.lost_focus())
                        && ui.input(|i| i.key_pressed(Key::Enter));
                    if ui.button("Suggest").clicked() || entered {
                        self.suggest();
                    }
                });
                if let Some((words, _)) = &self.archive {
                    ui.label(RichText::new(words).color(DIM));
                }
            }
            _ => {}
        }
        let lines = self.lines();
        let bottom = ui.available_height() - 34.0;
        egui::ScrollArea::vertical()
            .id_salt(format!("{:?}", self.tab))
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

    fn act(&mut self, ctx: &egui::Context, action: Action) {
        match action {
            Action::Reveal(path, folder) => {
                if let Err(e) = open::reveal(&path, folder) {
                    self.messages.push(format!("Could not show it: {e}"));
                }
            }
            Action::Copy(text) => ctx.copy_text(text),
            Action::Export => {
                let chosen = rfd::FileDialog::new()
                    .set_title("Export list")
                    .set_file_name("drabscan list.csv")
                    .add_filter("Comma separated", &["csv"])
                    .save_file();
                if let Some(to) = chosen {
                    self.export_to(&to);
                }
            }
            Action::Focus(folder) => self.focus = folder,
            Action::ChooseFolder => {
                if self.cancel.is_none()
                    && let Some(folder) = rfd::FileDialog::new().set_title("Scan").pick_folder()
                {
                    self.scan(vec![folder], false);
                }
            }
            Action::ScanTicked => {
                let ticked = std::mem::take(&mut self.ticked);
                self.scan(ticked.into_iter().collect(), false);
            }
            Action::Cancel => {
                if let Some(cancel) = &self.cancel {
                    cancel.store(true, Ordering::Relaxed);
                    self.progress = "Cancelling…".into();
                }
            }
            Action::List(pick) => self.list(*pick),
            Action::SaveFilter => {
                let name = self.save_as.trim().to_string();
                self.saved.retain(|s| s.name != name);
                let (text, narrow) = (self.query.clone(), self.narrow.clone());
                self.saved.push(Saved { name, text, narrow });
                self.save_as.clear();
                self.keep_saved();
            }
            Action::UseFilter(at) => {
                if let Some(saved) = self.saved.get(at) {
                    self.query = saved.text.clone();
                    self.narrow = saved.narrow.clone();
                    self.search();
                }
            }
            Action::ForgetFilter(at) => {
                if at < self.saved.len() {
                    self.saved.remove(at);
                    self.keep_saved();
                }
            }
            Action::ReadApps => self.read_apps(),
            Action::Uninstall => self.uninstall(),
            Action::Retry => {
                let refused = std::mem::take(&mut self.refused);
                self.scan(refused, true);
            }
        }
    }
}

impl eframe::App for App {
    fn ui(&mut self, ui: &mut Ui, _: &mut eframe::Frame) {
        self.receive();
        let mut actions = Vec::new();
        egui::Panel::top("header").show(ui, |ui| self.header(ui, &mut actions));
        egui::Panel::bottom("footer").show(ui, |ui| self.footer(ui, &mut actions));
        if self.drives_open && self.view != View::Apps {
            egui::Panel::left("drives")
                .default_size(220.0)
                .show(ui, |ui| self.drives(ui, &mut actions));
        }
        match self.view {
            View::Split => {
                egui::Panel::right("side")
                    .default_size(480.0)
                    .size_range(300.0..=900.0)
                    .show(ui, |ui| self.side(ui, &mut actions));
                egui::CentralPanel::default().show(ui, |ui| self.centre(ui, &mut actions));
            }
            View::Folders => {
                egui::CentralPanel::default().show(ui, |ui| self.centre(ui, &mut actions));
            }
            View::Files => {
                egui::CentralPanel::default().show(ui, |ui| self.side(ui, &mut actions));
            }
            View::Apps => {
                egui::CentralPanel::default().show(ui, |ui| self.apps.ui(ui, &mut actions));
            }
        }
        for action in actions {
            self.act(ui.ctx(), action);
        }
    }
}

/// The only things a right-click offers. None of them changes a file.
fn menu(
    ui: &mut Ui,
    name: &str,
    place: &Option<(Vec<u8>, bool)>,
    can_export: bool,
    actions: &mut Vec<Action>,
) {
    if let Some((path, folder)) = place {
        let words = if *folder { "Open folder" } else { "Show in folder" };
        if ui.button(words).clicked() {
            actions.push(Action::Reveal(path.clone(), *folder));
            ui.close();
        }
        if *folder && ui.button("List its files").clicked() {
            actions.push(Action::List(Box::new(Pick::Folder(path.clone()))));
            ui.close();
        }
        if ui.button("Copy path").clicked() {
            actions.push(Action::Copy(printable(path)));
            ui.close();
        }
    } else if ui.button("Copy name").clicked() {
        actions.push(Action::Copy(name.into()));
        ui.close();
    }
    if can_export && ui.button("Export this list…").clicked() {
        actions.push(Action::Export);
        ui.close();
    }
}

fn row(ui: &mut Ui, line: &Line, actions: &mut Vec<Action>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    let bytes = line.bytes.map_or(String::new(), size);
    let spoken = format!("{}, {bytes}, {}", line.title, line.detail);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
    let painter = ui.painter_at(rect);
    if response.hovered() || response.context_menu_opened() {
        painter.rect_filled(rect, 2.0, Color32::from_rgb(46, 50, 64));
    }
    // How much of everything this is, as a thin bar under the line.
    let bar = (rect.width() - 8.0) * line.share.clamp(0.0, 1.0);
    let at = pos2(rect.left() + 4.0, rect.bottom() - 3.0);
    painter.rect_filled(Rect::from_min_size(at, vec2(bar, 2.0)), 0.0, AMBER);

    let body = TextStyle::Body.resolve(ui.style());
    let small = TextStyle::Small.resolve(ui.style());
    let number = painter.layout_no_wrap(bytes, body.clone(), AMBER);
    let number_width = number.size().x;
    painter.galley(pos2(rect.right() - 6.0 - number_width, rect.top() + 5.0), number, AMBER);
    let left = |y: f32, text: &str, font: FontId, colour: Color32, room: f32| {
        let mut job = egui::text::LayoutJob::simple_singleline(text.into(), font, colour);
        job.wrap = egui::text::TextWrapping::truncate_at_width(room.max(20.0));
        let galley = painter.layout_job(job);
        painter.galley(pos2(rect.left() + 6.0, rect.top() + y), galley, colour);
    };
    left(5.0, &line.title, body, PAPER, rect.width() - number_width - 24.0);
    left(22.0, &line.detail, small, DIM, rect.width() - 12.0);

    let response = response.on_hover_text(format!("{}\n{}", line.title, line.detail));
    if response.clicked()
        && let Some(pick) = &line.pick
    {
        actions.push(Action::List(Box::new(pick.clone())));
    }
    response.context_menu(|ui| menu(ui, &line.title, &line.place, true, actions));
}

/// A drop-down where the first entry means no filter.
fn choice<'a>(
    ui: &mut Ui,
    id: &str,
    any: &str,
    names: impl Iterator<Item = &'a str>,
    chosen: &mut Option<String>,
) -> bool {
    let before = chosen.clone();
    let shown = chosen.as_deref().unwrap_or(any).to_string();
    egui::ComboBox::from_id_salt(id).selected_text(shown).show_ui(ui, |ui| {
        ui.selectable_value(chosen, None, any);
        for name in names {
            ui.selectable_value(chosen, Some(name.to_string()), name);
        }
    });
    *chosen != before
}

fn shorten(name: &str, most: usize) -> String {
    let most = most.max(8);
    if name.chars().count() <= most {
        return name.into();
    }
    // The end of a path says more than its start.
    let tail: Vec<_> = name.chars().rev().take(most - 1).collect();
    std::iter::once('…').chain(tail.into_iter().rev()).collect()
}

fn paint_mark(ui: &Ui, rect: Rect) {
    let size = icon::SIZE as usize;
    let id = egui::Id::unique("mark");
    let texture: egui::TextureHandle = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_else(|| {
        let image =
            egui::ColorImage::from_rgba_unmultiplied([size, size], &icon::pixels(icon::SIZE));
        let texture = ui.ctx().load_texture("mark", image, egui::TextureOptions::LINEAR);
        ui.ctx().data_mut(|d| d.insert_temp(id, texture.clone()));
        texture
    });
    let whole = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
    ui.painter().image(texture.id(), rect, whole, Color32::WHITE);
}

trait CloneFolder {
    fn clone_folder(&self) -> Store;
}

impl CloneFolder for Store {
    fn clone_folder(&self) -> Store {
        Store { folder: self.folder.clone() }
    }
}
