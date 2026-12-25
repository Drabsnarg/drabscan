//! What the window shows and what a click does.

use crate::apps::{Apps, System};
use crate::appsview::AppsView;
use crate::art::Art;
use crate::browse::search_box;
use crate::changes::Bin;
use crate::changesview::{Changing, Wish};
use crate::duplicatesview::Duplicates;
use crate::player::Player;
use crate::ring::{self, Geometry, LEVELS};
use crate::saved::{self, KINDS, Looks, Narrow, Saved};
use crate::theme::{self, CREAM as PAPER, DIM, FOAM, PANEL, SHOAL};
use crate::trash;
use crate::update::{GitHub, Releases, Version};
use crate::work::{self, Back, Criteria, Data, Export, Found, Message, Scan};
use crate::{icon, open, scanfx};
use drabscan::index::Store;
use drabscan::job::Event;
use drabscan::map::{Item, Slice};
use drabscan::report::{self, Row, Selection};
use drabscan::scan::Progress;
use drabscan::search::Order;
use drabscan::text::{self, count, number, printable, size};
use drabscan::volumes::{Room, path_key};
use eframe::egui::containers::menu::{MenuButton, MenuConfig};
use eframe::egui::{
    self, Align, Color32, FontId, Key, Layout, Modifiers, PopupCloseBehavior, Rect, RichText, Role,
    Sense, TextStyle, Ui, WidgetInfo, pos2, vec2,
};
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;

pub(crate) const ROW: f32 = 40.0;
const UP: &str = "⬆ Up a level";
/// Slices thinner than this part of a turn are drawn together.
const SMALLEST: f64 = 0.004;
/// The most types of file listed one by one. The rest are summed in a row.
const TYPES: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Find,
    Codec,
    Type,
    Project,
    Age,
    Archive,
    Duplicates,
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

const SORTS: [(Order, &str); 6] = [
    (Order::Largest, "Largest first"),
    (Order::Smallest, "Smallest first"),
    (Order::Newest, "Newest first"),
    (Order::Oldest, "Oldest first"),
    (Order::Name, "A to Z"),
    (Order::NameBack, "Z to A"),
];

/// What a click on a row of a breakdown, or on a folder, asks to see.
#[derive(Debug, Clone)]
pub(crate) enum Pick {
    Codec(String),
    Type(String),
    Age(String),
    Folder(Vec<u8>),
    Loose,
}

const TABS: [(Tab, &str); 8] = [
    (Tab::Find, "Find"),
    (Tab::Codec, "Codec"),
    (Tab::Type, "File type"),
    (Tab::Project, "Project"),
    (Tab::Age, "Age"),
    (Tab::Archive, "Free up space"),
    (Tab::Duplicates, "Duplicates"),
    (Tab::LeftOut, "Not scanned"),
];

/// One line of a list.
pub(crate) struct Line {
    pub title: String,
    pub detail: String,
    pub bytes: Option<u64>,
    /// Where it is, and whether that is a folder.
    pub place: Option<(Vec<u8>, bool)>,
    /// How much of the whole this is, from 0 to 1.
    pub share: f32,
    /// What a click on it lists.
    pub pick: Option<Pick>,
}

/// How a click adds to what is chosen already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Choice {
    /// This one instead of the others.
    Only,
    /// This one too, or no longer.
    Toggle,
    /// All from the last one to this one.
    Range,
}

/// Something a click asks for, carried out once the frame is drawn.
pub(crate) enum Action {
    Reveal(Vec<u8>, bool),
    Copy(String),
    Export,
    Focus(usize),
    ChooseFolder,
    /// Again, and whether to refuse whatever turns out to be a network drive.
    Scan(Vec<PathBuf>, bool),
    ScanTicked,
    Cancel,
    Retry,
    List(Box<Pick>),
    SaveFilter,
    UseFilter(usize),
    ForgetFilter(usize),
    ReadApps,
    Uninstall,
    Choose(Vec<u8>, Choice),
    Change(Wish),
    Order(Order),
    Up,
    CheckUpdates,
    ShowUpdate(Version),
    /// Plays a film or sound file, which reads it.
    Play(Vec<u8>),
}

/// The scan that opening the window starts by itself, of drives of this
/// computer only.
enum Refresh {
    /// It starts as soon as nothing else is scanning.
    Due,
    Running {
        cancel: Arc<AtomicBool>,
        /// Whether any folder of it has been saved.
        changed: bool,
        paths: Vec<PathBuf>,
    },
    Done,
}

/// What is known about newer versions of drabscan.
#[derive(Default)]
struct Updates {
    checking: bool,
    newest: Option<Result<Version, String>>,
    /// Whether the offer was put away until the next opening.
    put_away: bool,
}

impl Updates {
    /// The version to offer.
    fn newer(&self) -> Option<Version> {
        let newest = self.newest.as_ref()?.as_ref().ok()?;
        (*newest > Version::here()).then_some(*newest)
    }
}

pub struct App {
    pub(crate) store: Store,
    pub(crate) back: Back,
    pub(crate) system: Arc<dyn Apps>,
    releases: Arc<dyn Releases>,
    updates: Updates,
    pub(crate) apps: AppsView,
    view: View,
    narrow: Narrow,
    pub(crate) order: Order,
    pub(crate) looks: Looks,
    /// The same as they were last read or saved.
    kept_looks: Looks,
    pub(crate) art: Art,
    /// What is being played, in place of the views.
    player: Option<Player>,
    /// How loud, from 0 to 1.
    volume: f32,
    /// The path of the item in the list that was clicked.
    pub(crate) chosen: Option<Vec<u8>>,
    /// Every chosen path, that one included.
    pub(crate) marked: BTreeSet<Vec<u8>>,
    pub(crate) changing: Changing,
    pub(crate) bin: Arc<dyn Bin>,
    /// The line to scroll to, when the keys moved the choice.
    pub(crate) bring: Option<usize>,
    /// When they last did, on the window's clock.
    pub(crate) moved: Option<f64>,
    /// The item that was clicked last, if the keys have not moved on since.
    pub(crate) clicked: Option<Vec<u8>>,
    /// How many items stand side by side in the list.
    pub(crate) across: usize,
    /// Whether the search box is to be typed in next.
    to_search: bool,
    /// Whether the less used filters are showing.
    advanced: bool,
    saved: Vec<Saved>,
    save_as: String,
    inbox: Receiver<Message>,
    pub(crate) data: Option<Data>,
    loading: bool,
    /// Counts the times the saved scans were loaded.
    pub(crate) loaded: u64,

    tab: Tab,
    focus: usize,
    slices: Vec<Slice>,
    slices_of: Option<usize>,
    /// Where the ring was last drawn.
    shape: Option<Geometry>,
    /// What the last right-click on the ring was on.
    picked: Option<Item>,

    drives_open: bool,
    /// Whether the next loading may close the drive list.
    tidy: bool,
    ticked: BTreeSet<PathBuf>,

    query: String,
    pub(crate) found: Option<Found>,
    searching: bool,

    free: String,
    idle: String,
    archive: Option<(String, Vec<Row>)>,
    pub(crate) duplicates: Duplicates,

    cancel: Option<Arc<AtomicBool>>,
    refresh: Refresh,
    /// Scans that a change made here has put out of date.
    stale: BTreeSet<PathBuf>,
    /// Asked for while a refresh was running, and next in turn.
    next: Option<Scan>,
    progress: String,
    step: Option<Progress>,
    pub(crate) messages: Vec<String>,
    /// Folders whose result looked like a drive had gone away.
    refused: Vec<PathBuf>,
    pub(crate) saving: bool,
}

impl App {
    pub fn new(ctx: egui::Context, store: Store) -> App {
        App::with_apps(ctx, store, Arc::new(System::default()))
    }

    /// With the apps read from somewhere else, so that tests uninstall nothing real.
    pub fn with_apps(ctx: egui::Context, store: Store, system: Arc<dyn Apps>) -> App {
        App::with(ctx, store, system, Arc::new(GitHub))
    }

    /// With the releases read from somewhere else too.
    pub fn with(
        ctx: egui::Context,
        store: Store,
        system: Arc<dyn Apps>,
        releases: Arc<dyn Releases>,
    ) -> App {
        theme::apply(&ctx);
        let art = Art::new(ctx.clone());
        let (back, inbox) = work::channel(ctx);
        let store_folder = store.folder.clone();
        let looks = saved::load_looks(&store_folder);
        let mut app = App {
            store,
            back,
            system,
            releases,
            updates: Updates::default(),
            apps: AppsView::default(),
            view: View::Split,
            narrow: Narrow::default(),
            order: Order::default(),
            looks,
            kept_looks: looks,
            art,
            player: None,
            volume: 1.0,
            chosen: None,
            marked: BTreeSet::new(),
            changing: Changing::default(),
            bin: Arc::new(trash::of_this_system()),
            bring: None,
            moved: None,
            clicked: None,
            across: 1,
            to_search: false,
            advanced: false,
            saved: saved::load(&store_folder),
            save_as: String::new(),
            inbox,
            data: None,
            loading: false,
            loaded: 0,
            tab: Tab::Project,
            focus: 0,
            slices: Vec::new(),
            slices_of: None,
            shape: None,
            picked: None,
            drives_open: true,
            tidy: true,
            ticked: BTreeSet::new(),
            query: String::new(),
            found: None,
            searching: false,
            free: "500 GB".into(),
            idle: "6m".into(),
            archive: None,
            duplicates: Duplicates::default(),
            cancel: None,
            refresh: Refresh::Due,
            stale: BTreeSet::new(),
            next: None,
            progress: String::new(),
            step: None,
            messages: Vec::new(),
            refused: Vec::new(),
            saving: false,
        };
        app.reload();
        if app.looks.updates {
            app.check_updates();
        }
        app
    }

    /// With another place for deleted files, so that tests leave the real one alone.
    pub fn with_bin(mut self, bin: Arc<dyn Bin>) -> App {
        self.bin = bin;
        self
    }

    /// Whether anything is still being worked on.
    pub fn busy(&self) -> bool {
        let apps = self.apps.loading || self.apps.running.is_some();
        self.loading
            || self.searching
            || self.saving
            || self.scanning()
            || self.refreshing()
            || self.updates.checking
            || self.changing.busy()
            || self.duplicates.running()
            || apps
    }

    /// Asks GitHub which version is the newest. Runs when the window opens only
    /// if the person ticked that, and otherwise only on a click.
    fn check_updates(&mut self) {
        if !self.updates.checking {
            self.updates = Updates { checking: true, ..Updates::default() };
            work::newest(self.releases.clone(), self.back.clone());
        }
    }

    /// Whether a scan that was asked for is running.
    fn scanning(&self) -> bool {
        self.cancel.is_some() || self.next.is_some()
    }

    /// Whether the drives of this computer are being brought up to date.
    pub fn refreshing(&self) -> bool {
        matches!(self.refresh, Refresh::Running { .. })
    }

    /// The name of the line that is chosen in the list of files.
    pub fn chosen_name(&self) -> Option<String> {
        let path = printable(self.chosen.as_ref()?);
        path.rsplit(['/', '\\']).next().map(str::to_string)
    }

    /// Puts this folder in the middle of the ring, if it was scanned.
    pub fn go_to(&mut self, folder: &[u8]) {
        if let Some(found) = self.data.as_ref().and_then(|d| d.map.find(folder)) {
            self.focus = found;
        }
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
        self.player = None;
        self.tab = tab;
        if matches!(self.view, View::Folders | View::Apps) {
            self.view = View::Split;
        }
    }

    pub fn tab(&self) -> Tab {
        self.tab
    }

    pub fn set_view(&mut self, view: View) {
        self.player = None;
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

    /// Reads the saved scans again. What is shown stays until they are here.
    fn reload(&mut self) {
        self.loading = true;
        work::load(self.store.clone_folder(), self.back.clone());
    }

    /// Scans these folders one after another. Naming a network drive here is
    /// what picks it.
    pub fn scan(&mut self, paths: Vec<PathBuf>, replace: bool) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.start_scan(Scan { paths, replace, refresh: false, cancel });
    }

    fn start_scan(&mut self, scan: Scan) {
        if scan.paths.is_empty() || self.scanning() {
            return;
        }
        if let Refresh::Running { cancel, .. } = &self.refresh {
            // What was asked for goes first, and the refresh starts over after.
            cancel.store(true, Ordering::Relaxed);
            self.next = Some(scan);
            return;
        }
        self.cancel = Some(scan.cancel.clone());
        self.messages.clear();
        self.refused.clear();
        self.progress = "Starting…".into();
        self.step = None;
        work::scan(self.store.clone_folder(), scan, self.back.clone());
    }

    /// Stops the scan or refresh that is running, and one that waits for it.
    pub fn stop(&mut self) {
        self.next = None;
        let running = match &self.refresh {
            Refresh::Running { cancel, .. } => Some(cancel),
            _ => self.cancel.as_ref(),
        };
        if let Some(cancel) = running {
            cancel.store(true, Ordering::Relaxed);
            self.progress = "Cancelling…".into();
        }
    }

    /// Brings the drives of this computer up to date, once for each opening of
    /// the window. Network drives wait for their own button.
    fn start_refresh(&mut self) {
        if !matches!(self.refresh, Refresh::Due) || self.scanning() {
            return;
        }
        let paths = self.data.as_ref().map_or(Vec::new(), |d| d.refreshable.clone());
        if !self.looks.refresh || paths.is_empty() {
            self.refresh = Refresh::Done;
            self.refresh_again(Vec::new());
            return;
        }
        self.stale.clear();
        self.refresh_these(paths);
    }

    /// Scans these again in the background, after a change that was made here.
    /// Whatever is being scanned now goes first.
    pub(crate) fn refresh_again(&mut self, paths: Vec<PathBuf>) {
        self.stale.extend(paths);
        let waits = matches!(self.refresh, Refresh::Due | Refresh::Running { .. });
        if self.stale.is_empty() || self.scanning() || self.loading || waits {
            return;
        }
        let paths = std::mem::take(&mut self.stale);
        self.refresh_these(paths.into_iter().collect());
    }

    fn refresh_these(&mut self, paths: Vec<PathBuf>) {
        let cancel = Arc::new(AtomicBool::new(false));
        self.refresh =
            Refresh::Running { cancel: cancel.clone(), changed: false, paths: paths.clone() };
        self.progress = "Starting…".into();
        let scan = Scan { paths, replace: false, refresh: true, cancel };
        work::scan(self.store.clone_folder(), scan, self.back.clone());
    }

    /// Takes over a new reading of the saved scans, and keeps the place in the
    /// ring and in the lists.
    fn loaded(&mut self, data: Data) {
        self.loading = false;
        for problem in &data.problems {
            if !self.messages.contains(problem) {
                self.messages.push(problem.clone());
            }
        }
        let before = self.data.replace(data);
        // Only now, so that no search of the old scans passes for one of these.
        self.loaded += 1;
        let place = |d: &Data| d.map.item_path(Item::Folder(self.focus));
        // The very top stays the top, whatever is under it now.
        let folder = before.as_ref().filter(|_| self.focus != 0).and_then(place);
        self.focus = 0;
        if let Some(folder) = folder {
            self.go_to(&folder);
        }
        let scans = self.data.as_ref().map(|d| d.scans.clone()).unwrap_or_default();
        self.changing
            .rescanned(|path, when| scans.iter().any(|s| s.scanned_at > when && s.covers(path)));
        self.slices_of = None;
        self.picked = None;
        if self.archive.is_some() {
            self.suggest();
        }
        self.search();
        self.start_refresh();
        self.refresh_again(Vec::new());
    }

    fn receive(&mut self) {
        while let Ok(message) = self.inbox.try_recv() {
            match message {
                Message::Loaded(data) => {
                    // With something to look at, the drive list gets out of the way.
                    if self.tidy {
                        self.drives_open = data.scans.is_empty();
                        self.tidy = false;
                    }
                    self.loaded(*data);
                }
                Message::Found(found) => {
                    self.searching = false;
                    self.found = Some(*found);
                    // The box may have changed while this was being looked for.
                    self.search();
                }
                Message::Scan(Event::Progress(p)) => {
                    self.progress = work::progress_words(&p);
                    self.step = Some(p);
                }
                Message::Scan(Event::Network(shown)) => self
                    .messages
                    .push(format!("Scanning {shown}, a network drive, because you picked it.")),
                Message::Scan(Event::StartingOver(why)) => {
                    self.messages.push(format!("Starting over: {why}."));
                }
                Message::Scan(Event::LogProblem(e)) => {
                    self.messages.push(format!("Could not write to the log: {e}"));
                }
                // Stopped by its button or by another scan, and nothing was lost.
                Message::Scanned(_, Err(failed)) if failed.cancelled && self.refreshing() => {}
                Message::Scanned(_, Ok(_)) if self.refreshing() => {
                    if let Refresh::Running { changed, .. } = &mut self.refresh {
                        *changed = true;
                    }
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
                    self.progress.clear();
                    self.step = None;
                    if let Refresh::Running { changed, paths, .. } = &mut self.refresh {
                        let (changed, paths) = (*changed, std::mem::take(paths));
                        self.refresh = Refresh::Done;
                        if let Some(scan) = self.next.take() {
                            self.stale.extend(paths);
                            self.refresh = Refresh::Due;
                            self.start_scan(scan);
                        } else if changed {
                            self.reload();
                        } else {
                            self.refresh_again(Vec::new());
                        }
                    } else {
                        self.cancel = None;
                        self.tidy = true;
                        self.reload();
                    }
                }
                Message::Apps(list, problems) => {
                    self.apps.loaded(list, problems);
                    self.read_history();
                }
                Message::Uninstalling(words) => {
                    if let Some(running) = &mut self.apps.running {
                        running.words = words;
                    }
                }
                Message::Uninstalled(name, outcome) => {
                    self.apps.ended(&name, &outcome);
                    self.read_history();
                }
                Message::BatchEnded => {
                    self.apps.running = None;
                    self.apps.loading = true;
                }
                Message::Newest(newest) => {
                    self.updates.checking = false;
                    self.updates.newest = Some(newest);
                }
                Message::Checked(checked) => self.checked(*checked),
                Message::Changing(words) => self.change_step(words),
                Message::Changed(change, done, problems) => {
                    self.messages.extend(problems);
                    self.changed(&change, done, text::now());
                }
                Message::Comparing(words) => self.duplicates.step(words),
                Message::Compared(result) => self.duplicates.ended(result),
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

    fn read_history(&mut self) {
        let log = crate::apps::log_file(self.store.folder.clone());
        self.apps.read_history(&log);
    }

    /// What the box and the filters ask for.
    fn criteria(&self) -> Option<Criteria> {
        let text = self.query.trim().to_string();
        let (filter, _) = self.narrow.filter();
        // Nothing asked for lists everything.
        Some(Criteria { text, filter, sort: self.order, loaded: self.loaded })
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
        // Going into a folder keeps how folders are shown.
        let kept = match pick {
            Pick::Folder(_) => (self.narrow.direct, self.narrow.no_files),
            _ => (false, false),
        };
        self.narrow = Narrow { direct: kept.0, no_files: kept.1, ..Narrow::default() };
        self.query.clear();
        match pick {
            Pick::Codec(name) => self.narrow.codecs = vec![name],
            Pick::Type(row) => self.narrow.type_rows = vec![row],
            Pick::Age(row) => self.narrow.ages = vec![row],
            Pick::Folder(path) => self.narrow.folders = vec![path],
            Pick::Loose => self.narrow.loose = true,
        }
        self.show(Tab::Find);
        self.search();
    }

    /// Lists the folder around the one that is listed, or from the top of a
    /// scan, everything again.
    fn up(&mut self) {
        let [folder] = self.narrow.folders.as_slice() else { return };
        let same = |a: &Vec<u8>, b: &Vec<u8>| {
            let key = |p: &[u8]| open::system_path(p).map(|p| path_key(&p));
            key(a) == key(b)
        };
        // The folder around it, as long as some scan holds that one.
        let scanned = |parent: &Vec<u8>| {
            let mut scans = self.data.iter().flat_map(|d| d.scans.iter());
            scans.any(|s| s.find_dir(parent).is_some())
        };
        let parent = parent_of(folder).filter(|p| !same(p, folder) && scanned(p));
        self.narrow.folders = parent.into_iter().collect();
        self.search();
    }

    // ------------------------------------------------------------- lists

    /// What the list shows. Of the types of file it has the first `types`, and
    /// the others as one line.
    fn lines(&self, types: usize) -> Vec<Line> {
        let Some(data) = &self.data else { return Vec::new() };
        let now = text::now();
        let total = data.map.size(0).max(1) as f32;
        let share = |bytes: u64| bytes as f32 / total;
        let from_row = |row: &Row| {
            let mut detail = count(row.files, "file");
            if let Some(newest) = row.newest {
                detail = format!("{detail}, last change {}", text::age(now, newest));
            }
            if row.length > row.size {
                detail = format!("{detail}, full length {}", size(row.length));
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
                    (Tab::Type, _) => Some(Pick::Type(row.name.clone())),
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
            Tab::Type => {
                let named = data.types.iter().take_while(|r| !r.other).count();
                let shown = named.min(types);
                let mut lines: Vec<_> = data.types[..shown].iter().map(from_row).collect();
                let rest = &data.types[shown..named];
                if !rest.is_empty() {
                    let bytes = rest.iter().fold(0u64, |sum, r| sum.saturating_add(r.size));
                    let files = count(rest.iter().map(|r| r.files).sum(), "file");
                    let title = format!("{} together", count(rest.len() as u64, "smaller type"));
                    lines.push(Line {
                        bytes: Some(bytes),
                        share: share(bytes),
                        ..plain(title, format!("{files}. Export this list to see each"), None)
                    });
                }
                lines.extend(data.types[named..].iter().map(from_row));
                lines
            }
            Tab::Project => data.projects.iter().map(from_row).collect(),
            Tab::Age => data.ages.iter().map(from_row).collect(),
            Tab::Archive => self.archive.iter().flat_map(|(_, rows)| rows).map(from_row).collect(),
            // Drawn by `browse`, which only words the rows on screen.
            Tab::Find => Vec::new(),
            // Kept by `duplicatesview`, as there can be very many.
            Tab::Duplicates => Vec::new(),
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
                if gaps.no_room > 0 {
                    let title = format!("{} not in the total", size(gaps.no_room));
                    lines.push(plain(title, report::NO_ROOM.into(), None));
                }
                for root in &gaps.full_lengths {
                    let place = Some((root.clone(), true));
                    lines.push(plain(printable(root), report::FULL_LENGTHS.into(), place));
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

    /// The titles of the rows on screen.
    pub fn rows(&self) -> Vec<String> {
        self.lines(TYPES).into_iter().map(|line| line.title).collect()
    }

    /// The list on screen as cells for a file.
    fn export(&self) -> Option<Export> {
        if self.tab == Tab::Find {
            let data = self.data.as_ref()?;
            let found = self.found.as_ref()?;
            return Some(Export::Search(data.scans.clone(), Box::new(found.criteria.clone())));
        }
        if self.tab == Tab::Duplicates {
            return Some(Export::Rows(self.duplicates.cells()));
        }
        let cells = |line: Line| {
            let path = line.place.map_or(String::new(), |(p, _)| printable(&p));
            let bytes = line.bytes.map_or(String::new(), |b| b.to_string());
            vec![line.title, path, bytes, String::new(), line.detail, String::new()]
        };
        Some(Export::Rows(self.lines(usize::MAX).into_iter().map(cells).collect()))
    }

    /// What the list on screen is of: the places chosen, or every scan.
    fn places(&self) -> Vec<Vec<u8>> {
        let chosen = self.found.as_ref().filter(|_| self.tab == Tab::Find);
        match chosen.map(|f| &f.criteria.filter.under) {
            Some(under) if !under.is_empty() => under.clone(),
            _ => self.data.iter().flat_map(|d| d.scans.iter()).map(|s| s.root.clone()).collect(),
        }
    }

    /// Saves the list on screen. An existing file is never replaced.
    pub fn export_to(&mut self, to: &Path) {
        if let Some(export) = self.export() {
            self.saving = true;
            work::save(export, self.places(), to.into(), self.back.clone());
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
            let (rect, _) = ui.allocate_exact_size(vec2(28.0, 28.0), Sense::hover());
            paint_mark(ui, rect);
            ui.scope(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                for (half, colour) in [("DRAB", PAPER), ("SCAN", SHOAL)] {
                    ui.label(RichText::new(half).font(theme::display(25.0)).color(colour));
                }
            });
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
            // A click inside must leave it open, for the answer to be seen.
            let config = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
            MenuButton::new("Updates").config(config).ui(ui, |ui| self.updates_menu(ui, actions));
            if let Some(data) = &self.data
                && !data.scans.is_empty()
            {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let files = count(data.map.files(0), "file");
                    let words = format!("{} in {files}", size(data.map.size(0)));
                    // Cut short in a narrow window, and never over the buttons.
                    let words = RichText::new(words).monospace().color(DIM);
                    ui.add(egui::Label::new(words).truncate());
                    // Of several scans, the one that is most out of date.
                    if let Some(oldest) = data.scans.iter().map(|s| s.scanned_at).min() {
                        let what = if data.scans.len() == 1 { "scanned" } else { "oldest scan" };
                        let words = format!("{what} {}  · ", text::age(text::now(), oldest));
                        let words = RichText::new(words).color(DIM).small();
                        ui.add(egui::Label::new(words).truncate());
                    }
                });
            }
        });
    }

    fn updates_menu(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.set_width(330.0);
        let here = Version::here();
        let words = match &self.updates.newest {
            _ if self.updates.checking => "Asking GitHub…".into(),
            None => format!("You have {here}."),
            Some(Err(e)) => format!("You have {here}. Could not check for a newer one: {e}."),
            Some(Ok(_)) => match self.updates.newer() {
                Some(newer) => format!("You have {here}, and {newer} can be downloaded."),
                None => format!("You have {here}, the newest."),
            },
        };
        ui.add(egui::Label::new(words).wrap());
        ui.horizontal(|ui| {
            // A menu draws its buttons as plain words otherwise.
            let button = |words| egui::Button::new(words).fill(theme::MURK);
            if ui.add_enabled(!self.updates.checking, button("Check now")).clicked() {
                actions.push(Action::CheckUpdates);
            }
            if let Some(newer) = self.updates.newer()
                && ui.add(button("See the new version")).clicked()
            {
                actions.push(Action::ShowUpdate(newer));
            }
        });
        let words = "Check for updates when drabscan opens";
        if ui.checkbox(&mut self.looks.updates, words).changed() {
            self.keep_looks();
            if self.looks.updates {
                actions.push(Action::CheckUpdates);
            }
        }
        let promise = "A check asks GitHub for the newest version number and sends nothing about \
                       you or your files. drabscan never installs an update by itself.";
        ui.add(egui::Label::new(RichText::new(promise).color(DIM).small()).wrap());
    }

    fn footer(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        if self.cancel.is_some() && scanfx::show(ui, self.step.as_ref(), &self.progress) {
            actions.push(Action::Cancel);
        }
        if self.refreshing() {
            ui.horizontal(|ui| {
                let words =
                    format!("Bringing this computer's drives up to date. {}", self.progress);
                ui.label(RichText::new(words).color(DIM));
                if ui.small_button("Stop").clicked() {
                    actions.push(Action::Cancel);
                }
            });
        }
        self.changing_bar(ui);
        if let Some(newer) = self.updates.newer().filter(|_| !self.updates.put_away) {
            ui.horizontal(|ui| {
                let words = format!("drabscan {newer} is out. You have {}.", Version::here());
                ui.label(RichText::new(words).color(theme::LAMP));
                if ui.button("Open the download page").clicked() {
                    actions.push(Action::ShowUpdate(newer));
                }
                if ui.button("Not now").clicked() {
                    self.updates.put_away = true;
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
            let promise = if self.view == View::Apps && cfg!(target_os = "macos") {
                "Only apps you tick and confirm are moved to the Trash."
            } else if self.view == View::Apps {
                "Only apps you tick and confirm are uninstalled, by their own uninstallers."
            } else {
                "Your files are only changed when you ask for it and confirm."
            };
            ui.label(RichText::new(promise).color(DIM));
        }
    }

    fn drives(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        ui.heading("Drives");
        let rule = "A drive is first read when you tick it and scan. \
                    A network drive is only ever read when you ask.";
        ui.add(egui::Label::new(RichText::new(rule).color(DIM)).wrap());
        let Some(data) = &self.data else { return };
        let now = text::now();
        let scanning = self.scanning();
        let mut again = |ui: &mut Ui, scans: &[PathBuf], local: bool| {
            let button = egui::Button::new("Refresh").small();
            if ui.add_enabled(!scanning, button).on_hover_text("Scan it again").clicked() {
                actions.push(Action::Scan(scans.to_vec(), local));
            }
        };
        egui::ScrollArea::vertical().max_height(ui.available_height() - 90.0).show(ui, |ui| {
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
                ui.indent(&drive.path, |ui| {
                    ui.label(RichText::new(detail).color(DIM).small());
                    if let Some(room) = &drive.room {
                        fullness(ui, room);
                    }
                    if !drive.scans.is_empty() {
                        again(ui, &drive.scans, !drive.network);
                    }
                });
            }
            if !data.elsewhere.is_empty() {
                ui.add_space(6.0);
                ui.label(RichText::new("Scanned, but not in the list above").color(DIM));
            }
            for scan in &data.elsewhere {
                ui.label(printable(scan.path.as_os_str().as_encoded_bytes()));
                let kind = if scan.network { "network" } else { "not connected" };
                let detail = format!("{kind}, scanned {}", text::age(now, scan.scanned_at));
                ui.indent(&scan.path, |ui| {
                    ui.label(RichText::new(detail).color(DIM).small());
                    again(ui, std::slice::from_ref(&scan.path), !scan.network);
                });
            }
        });
        let words = "Refresh this computer's drives when drabscan opens";
        if ui.checkbox(&mut self.looks.refresh, words).changed() {
            self.keep_looks();
        }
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
                ui.vertical_centered(|ui| {
                    ui.add_space((ui.available_height() / 2.0 - 40.0).max(0.0));
                    ui.label(RichText::new("Know what is down there.").font(theme::display(26.0)));
                    let what = "Nothing to show yet. Scan a folder, or tick a drive and scan it.";
                    ui.label(RichText::new(what).color(DIM));
                })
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
        ui.horizontal(|ui| {
            let parent = map.parent(self.focus);
            if ui.add_enabled(parent.is_some(), egui::Button::new(UP)).clicked()
                && let Some(parent) = parent
            {
                actions.push(Action::Focus(parent));
            }
            if ui.button("List these files").clicked()
                && let Some(path) = map.item_path(Item::Folder(self.focus))
            {
                actions.push(Action::List(Box::new(Pick::Folder(path))));
            }
        });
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
        text(4.0, &size(bytes), 22.0, FOAM);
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

    /// The filters above the list of files. The kind buttons are always there
    /// and the rest sit behind Advanced. Any mix of them can be chosen.
    fn filters(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) {
        let mut changed = false;
        let narrow = &mut self.narrow;
        ui.horizontal_wrapped(|ui| {
            let inside = narrow.folders.len() == 1;
            if ui.add_enabled(inside, egui::Button::new(UP)).clicked() {
                actions.push(Action::Up);
            }
            ui.separator();
            changed |= ui.selectable_value(&mut narrow.direct, false, "With subfolders").changed();
            changed |= ui.selectable_value(&mut narrow.direct, true, "This folder only").changed();
            ui.separator();
            let mut files = !narrow.no_files;
            if ui.checkbox(&mut files, "Show files").changed() {
                narrow.no_files = !files;
                changed = true;
            }
            if inside {
                let name = shorten(&printable(&narrow.folders[0]), 40);
                ui.label(RichText::new(name).color(DIM));
            }
        });
        ui.horizontal_wrapped(|ui| {
            for (at, (name, _)) in KINDS.iter().enumerate() {
                let on = if at == 0 { narrow.kinds == 0 } else { narrow.pressed(at) };
                if ui.selectable_label(on, *name).clicked() {
                    narrow.press(at);
                    changed = true;
                }
            }
            ui.separator();
            // Says how many are set, so a filter out of sight is not forgotten.
            let beyond = Narrow {
                kinds: narrow.kinds,
                direct: narrow.direct,
                no_files: narrow.no_files,
                ..Narrow::default()
            };
            let words = if *narrow == beyond { "Advanced" } else { "Advanced •" };
            ui.toggle_value(&mut self.advanced, words);
            if (*narrow != Narrow::default() || !self.query.is_empty())
                && ui.button("Clear filters").clicked()
            {
                *narrow = Narrow::default();
                self.query.clear();
                changed = true;
            }
            if narrow.loose && ui.button("Not in a project folder  ×").clicked() {
                narrow.loose = false;
                changed = true;
            }
            narrow.type_rows.retain(|row| {
                let kept = !ui.button(format!("{row}  ×")).clicked();
                changed |= !kept;
                kept
            });
        });
        if !self.saved.is_empty() {
            ui.horizontal_wrapped(|ui| {
                for (at, filter) in self.saved.iter().enumerate() {
                    let button = ui.button(format!("Saved: {}", filter.name));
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
        if self.advanced {
            changed |= self.advanced_filters(ui, actions);
        }
        if changed {
            self.search();
        }
    }

    fn advanced_filters(&mut self, ui: &mut Ui, actions: &mut Vec<Action>) -> bool {
        let mut changed = false;
        let narrow = &mut self.narrow;
        let data = self.data.as_ref();
        ui.horizontal_wrapped(|ui| {
            let codecs = data.iter().flat_map(|d| d.codecs.iter().map(|r| r.name.as_str()));
            changed |= several(ui, "codec", "Any codec", codecs, &mut narrow.codecs);
            let ages = data.iter().flat_map(|d| d.ages.iter().map(|r| r.name.as_str()));
            changed |= several(ui, "age", "Any date", ages, &mut narrow.ages);
            changed |= places(ui, data, &mut narrow.folders);
            let now = SORTS.iter().find(|s| s.0 == self.order).map_or("", |s| s.1);
            egui::ComboBox::from_id_salt("sort").selected_text(now).show_ui(ui, |ui| {
                for (order, name) in SORTS {
                    changed |= ui.selectable_value(&mut self.order, order, name).changed();
                }
            });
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
        // Folders have no date of their own to ask about.
        ui.add_enabled_ui(!narrow.no_files, |ui| {
            ui.horizontal_wrapped(|ui| {
                let mut entry = |ui: &mut Ui, name: &str, hint: &str, text: &mut String| {
                    let label = ui.label(name);
                    let edit = egui::TextEdit::singleline(text).hint_text(hint).desired_width(96.0);
                    changed |= ui.add(edit).labelled_by(label.id).changed();
                };
                entry(ui, "Changed from", "2025-01-31", &mut narrow.changed_from);
                entry(ui, "to", "2025-06", &mut narrow.changed_to);
            });
        });
        ui.horizontal_wrapped(|ui| {
            changed |= ui.checkbox(&mut narrow.match_case, "Match case").changed();
            changed |= ui.checkbox(&mut narrow.whole_word, "Whole word").changed();
            changed |= ui.checkbox(&mut narrow.match_path, "Search folder names too").changed();
        });
        ui.horizontal_wrapped(|ui| {
            let label = ui.label("Save as");
            let edit = egui::TextEdit::singleline(&mut self.save_as).desired_width(100.0);
            ui.add(edit).labelled_by(label.id);
            let ready = !self.save_as.trim().is_empty();
            if ui.add_enabled(ready, egui::Button::new("Save these filters")).clicked() {
                actions.push(Action::SaveFilter);
            }
        });
        changed
    }

    pub(crate) fn keep_looks(&mut self) {
        // Another window may have saved something since.
        let saved = saved::load_looks(&self.store.folder);
        let looks = saved.with_changes(self.kept_looks, self.looks);
        match saved::store_looks(&self.store.folder, looks) {
            Ok(()) => (self.looks, self.kept_looks) = (looks, looks),
            Err(e) => self.messages.push(format!("Could not keep the view: {e}")),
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
                        .id(search_box())
                        .hint_text(
                            "Search everything: words in the name, or a pattern such as *.mov",
                        )
                        .margin(egui::Margin::symmetric(10, 7))
                        .desired_width(f32::INFINITY);
                    let edit = ui.add(edit).labelled_by(label.id);
                    if std::mem::take(&mut self.to_search) {
                        edit.request_focus();
                    }
                    if edit.changed() {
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
                        "{} found, the first {} shown",
                        number(f.total as u64),
                        number(f.hits.len() as u64)
                    ),
                    Some(f) => format!("{} found", number(f.total as u64)),
                    None => String::new(),
                };
                self.toolbar(ui, &note);
                let found = self.found.as_ref().is_some_and(|f| f.total > 0);
                let exportable = found && !self.saving;
                egui::Panel::bottom("export").show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        if ui.add_enabled(exportable, egui::Button::new("Export list…")).clicked()
                        {
                            actions.push(Action::Export);
                        }
                        let mut wishes = Vec::new();
                        self.chosen_bar(ui, &mut wishes);
                        actions.extend(wishes.into_iter().map(Action::Change));
                    });
                });
                self.browse(ui, actions);
                return;
            }
            Tab::Duplicates => return self.duplicates(ui, actions),
            Tab::Archive => {
                ui.heading("Which old projects could you move off?");
                let what = "Say how much room you need and how long a project must have sat \
                            untouched. drabscan lists the project folders that would free it. \
                            It is only a suggestion: nothing is moved or deleted.";
                ui.add(egui::Label::new(RichText::new(what).color(DIM)).wrap());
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
                    ui.label(RichText::new(words).color(FOAM));
                }
                ui.label(RichText::new("Here be large files.").color(DIM).small());
            }
            _ => {}
        }
        let lines = self.lines(TYPES);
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
                    .set_file_name(work::file_name(&self.places(), text::now()))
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
            Action::Scan(paths, refresh) => {
                let cancel = Arc::new(AtomicBool::new(false));
                self.start_scan(Scan { paths, replace: false, refresh, cancel });
            }
            Action::ScanTicked => {
                let ticked = std::mem::take(&mut self.ticked);
                self.scan(ticked.into_iter().collect(), false);
            }
            Action::Cancel => self.stop(),
            Action::List(pick) => self.list(*pick),
            Action::Up => self.up(),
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
            Action::CheckUpdates => self.check_updates(),
            Action::ShowUpdate(version) => {
                if let Err(e) = self.releases.show(version) {
                    let page = version.page();
                    self.messages.push(format!("Could not open the browser: {e}. See {page}"));
                }
            }
            Action::ReadApps => self.read_apps(),
            Action::Uninstall => self.uninstall(),
            Action::Choose(path, choice) => self.choose(path, choice),
            Action::Change(wish) => self.wish(wish),
            Action::Play(path) => {
                self.player = Some(Player::open(ctx.clone(), &path));
            }
            Action::Order(order) => {
                self.order = order;
                self.search();
            }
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
        self.art.receive(ui.ctx());
        let mut actions = Vec::new();
        let playing = self.player.is_some();
        if !playing && ui.input_mut(|i| i.consume_key(Modifiers::COMMAND, Key::F)) {
            self.show(Tab::Find);
            self.to_search = true;
        }
        let list = matches!(self.view, View::Files | View::Split) && self.tab == Tab::Find;
        if list && !playing && !self.changing.asking() {
            self.keys(ui, &mut actions);
        }
        egui::Panel::top("header").show(ui, |ui| self.header(ui, &mut actions));
        egui::Panel::bottom("footer").show(ui, |ui| self.footer(ui, &mut actions));
        if let Some(player) = &mut self.player {
            let stay =
                egui::CentralPanel::default().show(ui, |ui| player.ui(ui, &mut self.volume)).inner;
            if !stay {
                self.player = None;
            }
            for action in actions {
                self.act(ui.ctx(), action);
            }
            return;
        }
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
                egui::CentralPanel::default()
                    .show(ui, |ui| self.apps.ui(ui, &mut self.art, &mut actions));
            }
        }
        for action in actions {
            self.act(ui.ctx(), action);
        }
        let ctx = ui.ctx().clone();
        self.sheet(&ctx);
    }
}

/// What a right-click offers everywhere. None of it changes a file.
pub(crate) fn menu(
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

pub(crate) fn row(ui: &mut Ui, line: &Line, actions: &mut Vec<Action>) {
    let width = ui.available_width();
    let (rect, response) = ui.allocate_exact_size(vec2(width, ROW), Sense::click());
    let bytes = line.bytes.map_or(String::new(), size);
    let spoken = format!("{}, {bytes}, {}", line.title, line.detail);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, true, &spoken));
    let painter = ui.painter_at(rect);
    if response.hovered() || response.context_menu_opened() {
        painter.rect_filled(rect, 4.0, theme::MURK);
    }
    // How much of everything this is, as a thin bar under the line.
    let bar = (rect.width() - 8.0) * line.share.clamp(0.0, 1.0);
    let at = pos2(rect.left() + 4.0, rect.bottom() - 3.0);
    painter.rect_filled(Rect::from_min_size(at, vec2(bar, 2.0)), 0.0, SHOAL);

    let body = TextStyle::Body.resolve(ui.style());
    let small = TextStyle::Small.resolve(ui.style());
    let number = painter.layout_no_wrap(bytes, body.clone(), FOAM);
    let number_width = number.size().x;
    painter.galley(pos2(rect.right() - 6.0 - number_width, rect.top() + 5.0), number, FOAM);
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

/// A drop-down of ticks: any number of them, and none means no filter.
fn several<'a>(
    ui: &mut Ui,
    id: &str,
    any: &str,
    names: impl Iterator<Item = &'a str>,
    chosen: &mut Vec<String>,
) -> bool {
    let shown = match chosen.as_slice() {
        [] => any.to_string(),
        [one] => one.clone(),
        more => format!("{} {id}s", more.len()),
    };
    let mut changed = false;
    egui::ComboBox::from_id_salt(id)
        .selected_text(shown)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            if ui.selectable_label(chosen.is_empty(), any).clicked() {
                changed |= !chosen.is_empty();
                chosen.clear();
            }
            for name in names {
                let mut on = chosen.iter().any(|c| c == name);
                if ui.checkbox(&mut on, name).changed() {
                    chosen.retain(|c| c != name);
                    if on {
                        chosen.push(name.to_string());
                    }
                    changed = true;
                }
            }
        });
    changed
}

/// The same for the scanned drives and folders.
fn places(ui: &mut Ui, data: Option<&Data>, chosen: &mut Vec<Vec<u8>>) -> bool {
    let shown = match chosen.as_slice() {
        [] => "All drives and folders".to_string(),
        [one] => shorten(&printable(one), 28),
        more => format!("{} places", more.len()),
    };
    let mut changed = false;
    egui::ComboBox::from_id_salt("where")
        .selected_text(shown)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            if ui.selectable_label(chosen.is_empty(), "All drives and folders").clicked() {
                changed |= !chosen.is_empty();
                chosen.clear();
            }
            for scan in data.iter().flat_map(|d| d.scans.iter()) {
                let mut on = chosen.contains(&scan.root);
                if ui.checkbox(&mut on, printable(&scan.root)).changed() {
                    chosen.retain(|c| c != &scan.root);
                    if on {
                        chosen.push(scan.root.clone());
                    }
                    changed = true;
                }
            }
        });
    changed
}

/// A bar of how much of a drive is taken, and the figures.
fn fullness(ui: &mut Ui, room: &Room) {
    let (rect, _) = ui.allocate_exact_size(vec2(ui.available_width(), 4.0), Sense::hover());
    let taken = 1.0 - room.free as f32 / room.total as f32;
    let round = egui::CornerRadius::same(2);
    ui.painter().rect_filled(rect, round, theme::LINE);
    let part = vec2(rect.width() * taken.clamp(0.0, 1.0), rect.height());
    // Nearly full is worth a warning.
    let colour = if taken > 0.9 { theme::LAMP } else { SHOAL };
    ui.painter().rect_filled(Rect::from_min_size(rect.min, part), round, colour);
    let words = format!("{} free of {}", size(room.free), size(room.total));
    ui.label(RichText::new(words).color(DIM).small());
}

/// The folder that a path is in. `C:\` and `/` keep their last separator.
fn parent_of(path: &[u8]) -> Option<Vec<u8>> {
    // Elsewhere a backslash is an ordinary letter of a name.
    let separator = |b: &u8| *b == b'/' || (cfg!(windows) && *b == b'\\');
    let end = path.iter().rposition(|b| !separator(b))? + 1;
    let cut = path[..end].iter().rposition(separator)?;
    let bare = cut == 0 || path[cut - 1] == b':';
    Some(path[..cut + usize::from(bare)].to_vec())
}

pub(crate) fn shorten(name: &str, most: usize) -> String {
    let most = most.max(8);
    if name.chars().count() <= most {
        return name.into();
    }
    // The end of a path says more than its start.
    let tail: Vec<_> = name.chars().rev().take(most - 1).collect();
    std::iter::once('…').chain(tail.into_iter().rev()).collect()
}

fn paint_mark(ui: &Ui, rect: Rect) {
    // At the size it has on this screen, as small sizes are drawn differently.
    let size = (rect.width() * ui.ctx().pixels_per_point()).round().clamp(16.0, 256.0) as u32;
    let id = egui::Id::unique("mark").with(size);
    let texture: egui::TextureHandle = ui.ctx().data(|d| d.get_temp(id)).unwrap_or_else(|| {
        let side = size as usize;
        let image = egui::ColorImage::from_rgba_unmultiplied([side, side], &icon::pixels(size));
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stop_also_drops_the_scan_that_waits_behind_a_refresh() {
        let keep = tempfile::tempdir().unwrap();
        let mut app = App::new(egui::Context::default(), Store { folder: keep.path().into() });
        let cancel = Arc::new(AtomicBool::new(false));
        app.refresh =
            Refresh::Running { cancel: cancel.clone(), changed: false, paths: Vec::new() };
        app.scan(vec![keep.path().into()], false);
        assert!(app.next.is_some() && cancel.load(Ordering::Relaxed));
        app.stop();
        app.back.send(Message::ScansEnded);
        app.receive();
        assert!(!app.scanning() && !app.refreshing());
    }

    /// A search can be typed while the saved scans are being read again.
    #[test]
    fn a_search_of_the_old_scans_is_asked_again_of_the_new_ones() {
        let keep = tempfile::tempdir().unwrap();
        let mut app = App::new(egui::Context::default(), Store { folder: keep.path().into() });
        let settle = |app: &mut App| {
            while app.busy() {
                app.receive();
                std::thread::sleep(std::time::Duration::from_millis(2));
            }
        };
        settle(&mut app);
        let old = Arc::as_ptr(&app.data.as_ref().unwrap().scans);
        app.reload();
        app.query = "harbor".into();
        app.search();
        let asked = app.loaded;
        settle(&mut app);
        assert_ne!(Arc::as_ptr(&app.data.as_ref().unwrap().scans), old);
        assert_ne!(app.found.unwrap().criteria.loaded, asked, "the old answer was kept");
    }
}
