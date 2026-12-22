//! Everything slow runs here, on threads of its own, so the window keeps
//! answering while a drive is slow to.

use drabscan::index::{Index, NO_DATE, Store};
use drabscan::job::{self, DriveRow, Event, Request};
use drabscan::log::Log;
use drabscan::map::Map;
use drabscan::report::{self, Gaps, Row, Selection};
use drabscan::scan::Progress;
use drabscan::search::{Hit, Query};
use drabscan::text::{self, age, count, number, printable, size};
use drabscan::volumes::Volumes;
use eframe::egui;
use std::cmp::Reverse;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender};

/// The most search results put on screen. Saving the list writes all of them.
pub const SHOWN: usize = 2000;

/// All that the window shows, worked out once from the saved scans.
pub struct Data {
    pub scans: Arc<Vec<Index>>,
    pub map: Map,
    pub codecs: Vec<Row>,
    pub projects: Vec<Row>,
    pub ages: Vec<Row>,
    pub drives: Vec<DriveRow>,
    pub gaps: Gaps,
    pub unread: Vec<(Vec<u8>, String)>,
    pub problems: Vec<String>,
}

pub struct Found {
    pub text: String,
    pub total: usize,
    pub hits: Vec<Hit>,
}

pub enum Message {
    Loaded(Box<Data>),
    Found(Found),
    Scan(Event),
    /// One folder of the queue has ended.
    Scanned(PathBuf, Result<String, job::Failed>),
    ScansEnded,
    Saved(Result<PathBuf, String>),
}

/// Sends an answer back and asks the window to draw again.
#[derive(Clone)]
pub struct Back {
    pub send: Sender<Message>,
    pub ctx: egui::Context,
}

impl Back {
    pub fn send(&self, message: Message) {
        if self.send.send(message).is_ok() {
            self.ctx.request_repaint();
        }
    }
}

pub fn channel(ctx: egui::Context) -> (Back, Receiver<Message>) {
    let (send, receive) = std::sync::mpsc::channel();
    (Back { send, ctx }, receive)
}

pub fn load(store: Store, back: Back) {
    std::thread::spawn(move || back.send(Message::Loaded(Box::new(read(&store)))));
}

fn read(store: &Store) -> Data {
    let mut problems = Vec::new();
    let scans = match store.load_all() {
        Ok((scans, damaged)) => {
            let again = |p: String| format!("Ignored {p}. Scan that folder again.");
            problems.extend(damaged.into_iter().map(again));
            scans
        }
        Err(e) => {
            problems.push(format!("The saved scans could not be read: {e}"));
            Vec::new()
        }
    };
    let volumes = Volumes::current().unwrap_or_else(|e| {
        problems.push(format!("The system did not say which drives it has: {e}"));
        Volumes::default()
    });
    let scans = Arc::new(scans);
    let now = text::now();
    let selection = Selection::all(&scans);
    let mut unread = Vec::new();
    for part in &selection.parts {
        let list = part.index.unread.iter().filter(|u| part.has_dir(u.dir));
        unread.extend(list.map(|u| (u.path.clone(), u.reason.clone())));
    }
    Data {
        map: Map::new(scans.clone()),
        codecs: report::by_codec(&selection),
        projects: report::by_project(&selection, 1),
        ages: report::by_age(&selection, now),
        drives: job::drive_list(&scans, &volumes),
        gaps: report::gaps(&selection, &volumes, false),
        unread,
        problems,
        scans: scans.clone(),
    }
}

/// Folders first, then files from large to small.
fn matches(scans: &[Index], text: &str) -> Vec<Hit> {
    let mut hits = Query::new(text).run(&Selection::all(scans));
    hits.sort_by(|a, b| {
        let order = |h: &Hit| (h.size.is_some(), Reverse(h.size));
        order(a).cmp(&order(b)).then_with(|| a.path.cmp(&b.path))
    });
    hits
}

pub fn find(scans: Arc<Vec<Index>>, text: String, back: Back) {
    std::thread::spawn(move || {
        let mut hits = matches(&scans, &text);
        let total = hits.len();
        hits.truncate(SHOWN);
        hits.shrink_to_fit();
        back.send(Message::Found(Found { text, total, hits }));
    });
}

/// What a list to be saved is made from.
pub enum Export {
    Rows(Vec<Vec<String>>),
    /// Every match, not only those on screen.
    Search(Arc<Vec<Index>>, String),
}

pub const HEADERS: [&str; 4] = ["Name", "Path", "Bytes", "Details"];

pub fn save(export: Export, to: PathBuf, back: Back) {
    std::thread::spawn(move || {
        let rows = match export {
            Export::Rows(rows) => rows,
            Export::Search(scans, text) => {
                let now = text::now();
                matches(&scans, &text).iter().map(|hit| hit_cells(hit, now)).collect()
            }
        };
        let text = drabscan::export::csv(&HEADERS, rows);
        let saved = drabscan::export::save_new(&to, &text);
        back.send(Message::Saved(saved.map_err(|e| format!("Could not save the list: {e}"))));
    });
}

fn hit_cells(hit: &Hit, now: i64) -> Vec<String> {
    let path = printable(&hit.path);
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    let bytes = hit.size.map_or(String::new(), |s| s.to_string());
    vec![name, path, bytes, hit_details(hit, now)]
}

pub fn hit_details(hit: &Hit, now: i64) -> String {
    match (hit.size, hit.modified) {
        (None, _) => "folder".into(),
        (_, NO_DATE) => String::new(),
        (_, nanos) => age(now, nanos.div_euclid(1_000_000_000)),
    }
}

pub struct Scan {
    pub paths: Vec<PathBuf>,
    pub replace: bool,
    pub cancel: Arc<AtomicBool>,
}

/// Scans one folder after another.
pub fn scan(store: Store, scan: Scan, back: Back) {
    std::thread::spawn(move || {
        let log = Log::new(store.folder.clone());
        for path in scan.paths {
            if scan.cancel.load(std::sync::atomic::Ordering::Relaxed) {
                break;
            }
            let request = Request {
                path: &path,
                recheck: false,
                readers: 8,
                replace: scan.replace,
                cancel: Some(&scan.cancel),
            };
            // A window has no use for every step, only for a few each second.
            let mut events = |event| back.send(Message::Scan(event));
            let result = job::scan(&store, &log, request, &mut events).map(|done| {
                let bytes = size(done.index.total_size());
                let files = count(done.index.files.len() as u64, "file");
                let early = if done.index.interrupted { " Stopped early." } else { "" };
                format!("{files}, {bytes}.{early}")
            });
            back.send(Message::Scanned(path, result));
        }
        back.send(Message::ScansEnded);
    });
}

pub fn progress_words(progress: &Progress) -> String {
    match *progress {
        Progress::Listing { files, size: bytes } => {
            format!("Listing files: {}, {}", number(files as u64), size(bytes))
        }
        Progress::ReadingCodecs { done, total } => {
            format!("Reading codecs: {} of {}", number(done as u64), number(total as u64))
        }
    }
}
