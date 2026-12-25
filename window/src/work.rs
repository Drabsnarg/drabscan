//! Everything slow runs here, on threads of its own, so the window keeps
//! answering while a drive is slow to.

use crate::apps::{Apps, Control, InstalledApp, Outcome, Step, batch};
use crate::changes::{
    self, Bin, Care, Change, Checked, Did, Done, Item, Original, Step as Changing,
};
use crate::update::{Releases, Version};
use drabscan::duplicates;
use drabscan::index::{Index, NO_DATE, Store};
use drabscan::job::{self, DriveRow, Event, Request};
use drabscan::log::Log;
use drabscan::map::Map;
use drabscan::report::{self, Gaps, Row, Selection};
use drabscan::scan::Progress;
use drabscan::search::{Filter, Hit, Order, Query, Top};
use drabscan::text::{self, age, count, number, printable, size};
use drabscan::volumes::{Volumes, stored_path};
use eframe::egui;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::AtomicBool;
use std::sync::mpsc::{Receiver, Sender};

/// The most search results put on screen. Saving the list writes all of them.
pub const SHOWN: usize = 10_000;

/// All that the window shows, worked out once from the saved scans.
pub struct Data {
    pub scans: Arc<Vec<Index>>,
    pub map: Map,
    pub codecs: Vec<Row>,
    pub types: Vec<Row>,
    pub projects: Vec<Row>,
    pub ages: Vec<Row>,
    pub drives: Vec<DriveRow>,
    /// The drives as they were when this was read.
    pub volumes: Volumes,
    /// Scans of places that are on none of those drives.
    pub elsewhere: Vec<Elsewhere>,
    /// Folders that may be brought up to date without being asked for.
    pub refreshable: Vec<PathBuf>,
    pub gaps: Gaps,
    pub unread: Vec<(Vec<u8>, String)>,
    pub problems: Vec<String>,
}

/// A scan of a share picked by its address, or of a disk that is not connected.
pub struct Elsewhere {
    pub path: PathBuf,
    pub network: bool,
    pub scanned_at: i64,
}

/// Everything that decides what a search answers.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Criteria {
    pub text: String,
    pub filter: Filter,
    pub sort: Order,
    /// Which loading of the saved scans was asked.
    pub loaded: u64,
}

pub struct Found {
    pub criteria: Criteria,
    pub problem: Option<String>,
    pub total: usize,
    pub hits: Vec<Hit>,
}

pub enum Message {
    Loaded(Box<Data>),
    Found(Box<Found>),
    Scan(Event),
    /// One folder of the queue has ended.
    Scanned(PathBuf, Result<String, job::Failed>),
    ScansEnded,
    Saved(Result<PathBuf, String>),
    Apps(Vec<InstalledApp>, Vec<String>),
    Uninstalling(String),
    Uninstalled(String, Outcome),
    BatchEnded,
    Newest(Result<Version, String>),
    Checked(Box<Checked>),
    Changing(String),
    Changed(Change, Vec<Done>, Vec<String>),
    /// How far the comparing of files is.
    Comparing(String),
    /// `None` if it was stopped.
    Compared(Result<Option<duplicates::Found>, String>),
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
    let gaps = report::gaps(&selection, &volumes, false);
    for root in &gaps.full_lengths {
        problems.push(format!("{}: {}", printable(root), report::FULL_LENGTHS));
    }
    Data {
        map: Map::new(scans.clone()),
        codecs: report::by_codec(&selection),
        types: report::by_type(&selection),
        projects: report::by_project(&selection, 1),
        ages: report::by_age(&selection, now),
        drives: job::drive_list(&scans, &volumes),
        elsewhere: job::off_list(&scans, &volumes)
            .into_iter()
            .filter_map(|i| {
                let (network, scanned_at) = (i.network, i.scanned_at);
                Some(Elsewhere { path: stored_path(&i.typed)?, network, scanned_at })
            })
            .collect(),
        refreshable: job::refreshable(&scans, &volumes),
        gaps,
        unread,
        problems,
        scans: scans.clone(),
        volumes,
    }
}

/// The first `limit` of what matches, folders first, and how many there are.
fn matches(scans: &[Index], criteria: &Criteria, limit: usize) -> (Top, Option<String>) {
    let query = Query::filtered(&criteria.text, criteria.filter.clone(), text::now());
    let top = query.top(&Selection::all(scans), criteria.sort, limit);
    (top, query.problem().map(str::to_string))
}

pub fn find(scans: Arc<Vec<Index>>, criteria: Criteria, back: Back) {
    std::thread::spawn(move || {
        let (Top { total, hits }, problem) = matches(&scans, &criteria, SHOWN);
        back.send(Message::Found(Box::new(Found { criteria, problem, total, hits })));
    });
}

pub fn newest(releases: Arc<dyn Releases>, back: Back) {
    std::thread::spawn(move || back.send(Message::Newest(releases.newest())));
}

pub fn read_apps(apps: Arc<dyn Apps>, back: Back) {
    std::thread::spawn(move || {
        let (list, problems) = apps.list();
        back.send(Message::Apps(list, problems));
    });
}

/// Runs the batch, noting each result in the log, then reads the apps again.
pub fn uninstall(
    apps: Arc<dyn Apps>,
    chosen: Vec<InstalledApp>,
    control: Arc<Control>,
    log: PathBuf,
    back: Back,
) {
    std::thread::spawn(move || {
        let note = |line: String| {
            let written = log
                .parent()
                .map_or(Ok(()), std::fs::create_dir_all)
                .and_then(|()| std::fs::OpenOptions::new().create(true).append(true).open(&log))
                .and_then(|mut file| {
                    writeln!(file, "{} UTC  {}", text::utc(text::now()), printable(line.as_bytes()))
                });
            if let Err(e) = written {
                back.send(Message::Uninstalling(format!("Could not write the log: {e}")));
            }
        };
        let of = chosen.len();
        batch(&apps, &chosen, &control, |step| match step {
            Step::Started(at, app) => {
                note(format!("{}: uninstaller started", app.name));
                let words = format!("{} of {of}: uninstalling {}", at + 1, app.name);
                back.send(Message::Uninstalling(words));
            }
            Step::Waiting(app) => {
                let words = format!(
                    "{} is still listed. If you cancelled it, or it has finished, press Skip it.",
                    app.name
                );
                back.send(Message::Uninstalling(words));
            }
            Step::Ended(app, outcome) => {
                note(format!("{}: {}", app.name, outcome.words()));
                back.send(Message::Uninstalled(app.name.clone(), outcome));
            }
        });
        back.send(Message::BatchEnded);
        let (list, problems) = apps.list();
        back.send(Message::Apps(list, problems));
    });
}

/// Finds out what a change to files would do.
pub fn check(data: PathBuf, change: Change, items: Vec<Item>, back: Back) {
    std::thread::spawn(move || {
        let checked = match Care::current(&data) {
            Ok(care) => changes::check(change, items, &care),
            Err(e) => {
                let why = format!("the system did not say which drives it has: {e}");
                let refused = items.into_iter().map(|i| (i.path, why.clone())).collect();
                Checked { change, ready: Vec::new(), refused, notes: Vec::new() }
            }
        };
        back.send(Message::Checked(Box::new(checked)));
    });
}

/// Looks for files with the same content. Network drives are read only below
/// the folders in `picked`.
pub fn compare(
    scans: Arc<Vec<Index>>,
    picked: Vec<Vec<u8>>,
    photos_only: bool,
    cancel: Arc<AtomicBool>,
    back: Back,
) {
    std::thread::spawn(move || {
        let mut progress = |now: duplicates::Progress| back.send(Message::Comparing(now.words()));
        let all = Selection::all(&scans);
        let result = duplicates::look(&all, &picked, photos_only, Some(&cancel), &mut progress);
        let result = result.map_err(|e| format!("The system did not say which drives it has: {e}"));
        back.send(Message::Compared(result));
    });
}

const COPIED: &str = ", copied ";

/// What the log says about one item.
fn change_line(done: &Done) -> String {
    let shown = |path: &std::path::Path| printable(path.as_os_str().as_encoded_bytes());
    let from = shown(&done.from);
    match &done.result {
        Ok(Did::Renamed(to)) => format!("renamed: {from} to {}", shown(to)),
        Ok(Did::Copied(to)) => format!("copied: {from} to {}", shown(to)),
        Ok(Did::Moved(to)) => format!("moved: {from} to {}", shown(to)),
        Ok(Did::MovedByCopy(to, original)) => {
            let (what, original) = match original {
                Original::InBin => ("moved", format!("original in the {}", changes::BIN)),
                Original::DeletedForGood => ("moved", "original deleted for good".into()),
                Original::Stays(why) => ("copied", format!("original stays: {why}")),
            };
            format!("{what}: {from} to {}, {original}", shown(to))
        }
        Ok(Did::Trashed) => format!("moved to the {}: {from}", changes::BIN),
        Ok(Did::DeletedForGood) => format!("deleted for good, as Windows was told: {from}"),
        Err(why) => format!("not changed: {from}: {why}"),
    }
}

/// Does what was confirmed, and writes each result in the log.
pub fn change(
    data: PathBuf,
    checked: Checked,
    keep_both: bool,
    bin: Arc<dyn Bin>,
    cancel: Arc<AtomicBool>,
    back: Back,
) {
    std::thread::spawn(move || {
        let shown = |path: &std::path::Path| printable(path.as_os_str().as_encoded_bytes());
        let of = checked.ready.len();
        let doing = match &checked.change {
            Change::Rename(_) => "Renaming",
            Change::Copy(_) => "Copying",
            Change::Move(_) => "Moving",
            Change::Trash => "Moving to the bin",
        };
        let log = Log::new(data.clone());
        let mut problems = Vec::new();
        let mut now = String::new();
        let mut step = |step: Changing| {
            now = match step {
                Changing::Started(at, path) => {
                    format!("{doing} {} of {of}: {}", at + 1, shown(path))
                }
                Changing::Copied(bytes) => {
                    let what = now.split(COPIED).next().unwrap_or_default();
                    format!("{what}{COPIED}{}", size(bytes))
                }
                // At once, so that the log is right even if the next one ends badly.
                Changing::Ended(done) => {
                    if let Err(e) = log.note(&change_line(done)) {
                        problems = vec![format!("Could not write to the log: {e}")];
                    }
                    return;
                }
            };
            back.send(Message::Changing(now.clone()));
        };
        let done = match Care::current(&data) {
            Ok(care) => changes::run(&checked, keep_both, &care, &*bin, &cancel, &mut step),
            Err(e) => {
                let why = format!("the system did not say which drives it has: {e}");
                let left = |r: &changes::Ready| Done {
                    from: r.item.path.clone(),
                    result: Err(why.clone()),
                };
                checked.ready.iter().map(left).collect()
            }
        };
        back.send(Message::Changed(checked.change, done, problems));
    });
}

/// What a list to be saved is made from.
pub enum Export {
    Rows(Vec<Vec<String>>),
    /// Every match, not only those on screen.
    Search(Arc<Vec<Index>>, Box<Criteria>),
}

/// New columns go at the end, so that a sheet made for the old ones still works.
pub const HEADERS: [&str; 6] = ["Name", "Path", "Bytes", "Modified", "Details", "Codec"];

/// A drive as its own label and letter say it, such as `Media (E:\)`.
fn drive_name(root: &[u8]) -> String {
    let path = printable(root);
    match volume_label(&path) {
        Some(label) => format!("{label} ({path})"),
        None => path,
    }
}

#[cfg(windows)]
fn volume_label(root: &str) -> Option<String> {
    use windows_sys::Win32::Storage::FileSystem::GetVolumeInformationW;
    // Only a whole drive has a label.
    if root.len() != 3 || !root.ends_with(":\\") {
        return None;
    }
    let root: Vec<u16> = root.encode_utf16().chain([0]).collect();
    let mut name = [0u16; 64];
    let none = std::ptr::null_mut();
    // SAFETY: the root ends in zero and the buffer is as long as is said.
    let got = unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            name.as_mut_ptr(),
            name.len() as u32,
            none,
            none,
            none,
            std::ptr::null_mut(),
            0,
        )
    };
    let end = name.iter().position(|&c| c == 0).unwrap_or(0);
    (got != 0 && end > 0).then(|| String::from_utf16_lossy(&name[..end]))
}

#[cfg(not(windows))]
fn volume_label(_: &str) -> Option<String> {
    None
}

/// The name offered for a saved list: which places, and when.
pub fn file_name(places: &[Vec<u8>], now: i64) -> String {
    let short = |place: &Vec<u8>| {
        let words = printable(place);
        let parts: Vec<_> =
            words.split(|c: char| r#"\/:*?"<>|"#.contains(c)).filter(|p| !p.is_empty()).collect();
        parts.join(" ")
    };
    let mut places = places.iter().map(short).collect::<Vec<_>>().join("+");
    if places.is_empty() || places.chars().count() > 60 {
        places = "all drives".into();
    }
    let when = drabscan::clock::local(now).replace(':', "");
    format!("drabscan {places} {when}.csv")
}

/// Saves the list under two lines that say what it is of and when.
pub fn save(export: Export, places: Vec<Vec<u8>>, to: PathBuf, back: Back) {
    std::thread::spawn(move || {
        let now = text::now();
        // Rows are made one at a time: a whole drive is millions of them.
        let rows: Box<dyn Iterator<Item = Vec<String>>> = match export {
            Export::Rows(rows) => Box::new(rows.into_iter()),
            Export::Search(scans, criteria) => {
                let hits = matches(&scans, &criteria, usize::MAX).0.hits;
                Box::new(hits.into_iter().map(move |hit| hit_cells(&hit, now)))
            }
        };
        let drives = places.iter().map(|p| drive_name(p)).collect::<Vec<_>>().join("; ");
        let head = [
            vec!["Saved".to_string(), drabscan::clock::local(text::now())],
            Vec::new(),
            HEADERS.map(str::to_string).to_vec(),
        ];
        let text = drabscan::export::csv(&["Drive", &drives], head.into_iter().chain(rows));
        let saved = drabscan::export::save_new(&to, &text);
        back.send(Message::Saved(saved.map_err(|e| format!("Could not save the list: {e}"))));
    });
}

fn hit_cells(hit: &Hit, now: i64) -> Vec<String> {
    let path = printable(&hit.path);
    let name = path.rsplit(['/', '\\']).next().unwrap_or_default().to_string();
    let bytes = hit.size.or(hit.holds).map_or(String::new(), |s| s.to_string());
    let details = [Some(hit_details(hit, now)), less_room(hit)];
    let details = details.into_iter().flatten().filter(|d| !d.is_empty()).collect::<Vec<_>>();
    vec![
        name,
        path,
        bytes,
        drabscan::clock::file(hit.modified),
        details.join(", "),
        hit.codec.clone(),
    ]
}

pub fn hit_details(hit: &Hit, now: i64) -> String {
    match (hit.size, hit.modified) {
        (None, _) => "folder".into(),
        (_, NO_DATE) => String::new(),
        (_, nanos) => age(now, nanos.div_euclid(1_000_000_000)),
    }
}

/// Why a size is smaller than the file, for a file where it is.
pub fn less_room(hit: &Hit) -> Option<String> {
    let length = size(hit.length?);
    Some(format!("{length} long, but takes less room here or is counted under another name"))
}

pub struct Scan {
    pub paths: Vec<PathBuf>,
    pub replace: bool,
    /// Nobody asked for it: see `Request::refresh`.
    pub refresh: bool,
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
                readers: None,
                replace: scan.replace,
                cancel: Some(&scan.cancel),
                refresh: scan.refresh,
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

#[cfg(test)]
mod tests {
    #[test]
    fn a_saved_list_is_named_for_its_drives_and_the_time() {
        let name = super::file_name(&[b"E:\\".to_vec(), b"T:\\Media".to_vec()], 0);
        assert!(name.starts_with("drabscan E+T Media 19"), "{name}");
        assert!(name.ends_with(".csv") && !name.contains(':'), "{name}");
        assert!(super::file_name(&[], 0).starts_with("drabscan all drives "));
    }
}
