//! Adds up space by codec, type of file, project and age, and answers the archive question.

use crate::index::{Index, NO_DATE, SkipReason, codec, key};
use crate::kinds;
use crate::text::printable;
use crate::volumes::{Kind, Volumes, is_inside};
use std::collections::HashMap;

pub(crate) const DAY: i64 = 86_400;
/// The rows of the age breakdown, and the days each one stops short of.
pub(crate) const AGES: [(&str, i64); 6] = [
    ("Under 30 days", 30),
    ("30 days to 6 months", 182),
    ("6 to 12 months", 365),
    ("1 to 2 years", 730),
    ("2 to 5 years", 1826),
    ("Over 5 years", i64::MAX),
];
pub(crate) const NO_USABLE_DATE: &str = "Other: no usable date";
/// Files without a real date often claim 1970 or 1980.
const FIRST_REAL_DATE: i64 = 315_619_200; // 1980-01-02

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub size: u64,
    /// All file lengths together, which is more when some take less room.
    pub length: u64,
    pub files: u64,
    /// Seconds since 1970 of the latest change to any file, if any has a usable date.
    pub newest: Option<i64>,
    /// Part of it could not be read, or was skipped, so the real size may be larger.
    pub incomplete: bool,
    /// Holds what fits no other row.
    pub other: bool,
    /// The folder a project row stands for.
    pub path: Option<Vec<u8>>,
}

impl Row {
    fn new(name: impl Into<String>) -> Row {
        Row {
            name: name.into(),
            size: 0,
            length: 0,
            files: 0,
            newest: None,
            incomplete: false,
            other: false,
            path: None,
        }
    }

    fn other(name: impl Into<String>) -> Row {
        Row { other: true, ..Row::new(name) }
    }

    fn add(&mut self, index: &Index, file: usize) {
        self.size = self.size.saturating_add(index.files.size[file]);
        self.length = self.length.saturating_add(index.length(file));
        self.files += 1;
        self.newest = self.newest.max(date(index.files.modified[file]));
    }
}

pub(crate) fn date(modified: i64) -> Option<i64> {
    let seconds = modified.div_euclid(1_000_000_000);
    (modified != NO_DATE && seconds >= FIRST_REAL_DATE).then_some(seconds)
}

/// The scans, or the part of one, that a question is about.
pub struct Selection<'a> {
    /// The folders asked about. Projects are counted from these.
    pub views: Vec<Vec<u8>>,
    pub parts: Vec<Part<'a>>,
    /// Where it was not certain which scan to believe.
    pub notes: Vec<Note>,
}

/// An older scan of a folder that a newer scan around it does not simply replace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Note {
    pub path: Vec<u8>,
    /// When that older scan was made.
    pub scanned_at: i64,
    pub why: Why,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Why {
    /// The newer scan did not read the drive: disconnected or unplugged. The
    /// older scan still counts.
    NotSeen,
    /// The same place was connected to something else, which may or may not be
    /// the same files under another address. Counting both could count every
    /// file twice, so only the newer scan counts.
    OtherSource { was: String, now: String },
}

impl Why {
    pub fn short(&self) -> &'static str {
        match self {
            Why::NotSeen => "not seen",
            Why::OtherSource { .. } => "other source",
        }
    }
}

pub struct Part<'a> {
    pub index: &'a Index,
    pub base: u32,
    pub(crate) view: usize,
    /// The folder names between the view and `base`. Not empty when a folder
    /// was scanned again by itself after the scan around it.
    pub(crate) lead: Vec<Vec<u8>>,
    /// How far each folder is below the view, or `OUTSIDE`.
    depth: Vec<u32>,
}

const OUTSIDE: u32 = u32::MAX;

impl<'a> Part<'a> {
    /// `replaced` are the folders that a newer scan covers.
    fn new(index: &'a Index, base: u32, view: usize, lead: Vec<Vec<u8>>, replaced: &[u32]) -> Self {
        let mut depth = vec![OUTSIDE; index.dirs.len()];
        // Parents come before their children, so one pass is enough.
        for (id, dir) in index.dirs.iter().enumerate().skip(base as usize) {
            depth[id] = if replaced.contains(&(id as u32)) {
                OUTSIDE
            } else if id == base as usize {
                lead.len() as u32
            } else {
                depth[dir.parent as usize].saturating_add(1)
            };
        }
        Part { index, base, view, lead, depth }
    }

    pub fn has_dir(&self, dir: u32) -> bool {
        self.depth[dir as usize] != OUTSIDE
    }

    pub fn files(&self) -> impl Iterator<Item = usize> {
        (0..self.index.files.len()).filter(|&f| self.has_dir(self.index.files.dir[f]))
    }

    /// Directly in the folder asked about, so in no project folder.
    pub(crate) fn is_top(&self, dir: u32) -> bool {
        self.depth[dir as usize] == 0
    }

    /// The name of `base`, when the view goes further up.
    pub fn own_name(&self) -> Option<&[u8]> {
        self.lead.last().map(|name| &**name)
    }

    /// The path of `dir` below the view, cut to `depth` names.
    fn path(&self, dir: u32, depth: usize) -> Vec<u8> {
        let below = self.index.path_below(self.base, dir);
        let below = (!below.is_empty()).then_some(&*below);
        let names = self.lead.iter().map(|name| &**name).chain(below);
        // Only ever cuts inside `lead`: deeper folders are asked for by themselves.
        names.take(depth).collect::<Vec<_>>().join(&self.index.separator())
    }
}

impl<'a> Selection<'a> {
    pub fn whole(index: &'a Index) -> Selection<'a> {
        Selection::all(std::slice::from_ref(index))
    }

    /// One folder of a scan, with everything in it.
    pub fn inside(index: &'a Index, path: &[u8]) -> Option<Selection<'a>> {
        Selection::at(std::slice::from_ref(index), path)
    }

    /// Several scans together, each file counted once. Where they overlap, the
    /// newest scan of a folder is the one that counts.
    pub fn all(indexes: &'a [Index]) -> Selection<'a> {
        let current = current(indexes);
        let mut selection = Selection::empty();
        for index in &current {
            // Inside another scan's folder, whether or not that scan read it.
            let nested = current.iter().any(|i| names_between(i, 0, index).is_some());
            if !nested {
                selection.add_view(index, 0, index.root.clone(), &current);
            }
        }
        // A scan of a drive that the scan around it did not see has no view of
        // its own, but is part of that view. See `add_view`.
        selection.notes = notes(indexes, &current);
        selection
    }

    /// One folder, taken from the scans that hold it.
    pub fn at(indexes: &'a [Index], path: &[u8]) -> Option<Selection<'a>> {
        let current = current(indexes);
        let holding: Vec<_> = current
            .iter()
            .filter_map(|index| {
                let base = index.find_dir(path)?;
                let mut up = base;
                let replaced = replaced(index, &current);
                while up != 0 && !replaced.contains(&up) {
                    up = index.dirs[up as usize].parent;
                }
                (up == 0).then_some((*index, base))
            })
            .collect();
        // A scan of a drive knows more about it than one that never saw it.
        let outside =
            |index: &Index| holding.iter().any(|(c, _)| !saw(index, c) && index.covers(&c.root));
        let inside = holding.iter().filter(|(index, _)| !outside(index));
        let &(index, base) = inside.max_by_key(|(index, _)| index.scanned_at)?;
        let mut selection = Selection::empty();
        let view = index.dir_path(base);
        selection.add_view(index, base, view, &current);
        // Files the scan around it found in the same folder are other files.
        let around = holding.iter().filter(|(index, _)| outside(index));
        if let Some(&(other, base)) = around.max_by_key(|(index, _)| index.scanned_at) {
            let part = Part::new(other, base, 0, Vec::new(), &replaced(other, &current));
            if part.files().next().is_some() {
                selection.parts.push(part);
            }
        }
        let asked = key(path);
        selection.notes = notes(indexes, &current);
        selection.notes.retain(|n| {
            let noted = key(&n.path);
            is_inside(&noted, &asked) || is_inside(&asked, &noted)
        });
        Some(selection)
    }

    fn empty() -> Selection<'a> {
        Selection { views: Vec::new(), parts: Vec::new(), notes: Vec::new() }
    }

    /// Adds a folder of `index`, and the other scans of folders inside it.
    fn add_view(&mut self, index: &'a Index, base: u32, path: Vec<u8>, current: &[&'a Index]) {
        let view = self.views.len();
        self.parts.push(Part::new(index, base, view, Vec::new(), &replaced(index, current)));
        for inner in current {
            if !std::ptr::eq(*inner, index)
                && let Some(lead) = names_between(index, base, inner)
            {
                self.parts.push(Part::new(inner, 0, view, lead, &replaced(inner, current)));
            }
        }
        self.views.push(path);
    }

    /// Size and number of files.
    pub fn total(&self) -> (u64, u64) {
        let sizes = self.parts.iter().flat_map(|p| p.files().map(|f| p.index.files.size[f]));
        sizes.fold((0, 0), |(size, files), s| (s.saturating_add(size), files + 1))
    }
}

/// Whether a scan by `by` of a folder around `index` read the drive that
/// `index` is on. It never goes onto a network drive below it, and a drive that
/// has been disconnected leaves an empty folder or none.
///
/// This one question decides which scan counts:
/// - yes: the newer of the two counts for that folder.
/// - no: they looked at different files, so both count.
fn saw(by: &Index, index: &Index) -> bool {
    by.drives.contains(&index.drives[0])
}

/// The scans that still say something: a scan is dropped once a newer one has
/// covered all of it.
fn current(indexes: &[Index]) -> Vec<&Index> {
    let mut kept = Vec::new();
    for (at, index) in indexes.iter().enumerate() {
        if replacement(indexes, at).is_none() {
            kept.push(index);
        }
    }
    kept
}

/// The newest scan that makes the one at `at` out of date.
fn replacement(indexes: &[Index], at: usize) -> Option<&Index> {
    let index = &indexes[at];
    let newer = indexes.iter().enumerate().filter(|&(other, by)| {
        let newer = by.scanned_at > index.scanned_at;
        // The same folder under two names, scanned in the same second.
        let twin = by.scanned_at == index.scanned_at && other < at && index.covers(&by.root);
        other != at && saw(by, index) && by.covers(&index.root) && (newer || twin)
    });
    newer.map(|(_, by)| by).max_by_key(|by| by.scanned_at)
}

/// What the person should be told about scans that overlap.
fn notes(indexes: &[Index], current: &[&Index]) -> Vec<Note> {
    let mut notes = Vec::new();
    for (at, index) in indexes.iter().enumerate() {
        let note = |why| Note { path: index.root.clone(), scanned_at: index.scanned_at, why };
        if let Some(by) = replacement(indexes, at) {
            // The same drive, but connected to something with another name.
            if by.drives[0] == index.drives[0] && by.source != index.source {
                let (was, now) = (index.source.clone(), by.source.clone());
                notes.push(note(Why::OtherSource { was, now }));
            }
        } else if current
            .iter()
            .any(|by| by.scanned_at > index.scanned_at && !saw(by, index) && by.covers(&index.root))
        {
            notes.push(note(Why::NotSeen));
        }
    }
    notes
}

/// The folders of `index` that another current scan has newer facts about.
fn replaced(index: &Index, current: &[&Index]) -> Vec<u32> {
    let others = current
        .iter()
        .filter(|i| !std::ptr::eq(**i, index) && saw(index, i) && index.covers(&i.root));
    others.filter_map(|i| index.find_dir(&i.root)).collect()
}

/// The names on the way from folder `base` of `outer` down to the root of
/// `inner`, or `None` if that is not below it.
fn names_between(outer: &Index, base: u32, inner: &Index) -> Option<Vec<Vec<u8>>> {
    let below = outer.path_below(0, base);
    let is_separator = |b: &u8| *b == b'/' || (cfg!(windows) && *b == b'\\');
    let names = |path: &[u8]| -> Vec<Vec<u8>> {
        path.split(is_separator).filter(|n| !n.is_empty()).map(<[u8]>::to_vec).collect()
    };
    [&outer.root, &outer.typed].into_iter().find_map(|root| {
        let mut from = root.clone();
        if !below.is_empty() {
            from.push(outer.separator());
            from.extend_from_slice(&below);
        }
        let (from, to) = (key(&from), key(&inner.root));
        if !is_inside(&to, &from) || to == from {
            return None;
        }
        let mut all = names(&inner.root);
        Some(all.split_off(all.len() - names(&to[from.len()..]).len()))
    })
}

/// Largest first, with the "Other" rows at the end.
fn sort(rows: &mut [Row]) {
    rows.sort_by(|a, b| (a.other, b.size, &a.name).cmp(&(b.other, a.size, &b.name)));
}

pub fn by_codec(selection: &Selection) -> Vec<Row> {
    let mut rows = vec![Row::other(codec::FIXED[codec::NOT_MEDIA as usize])];
    let mut places = HashMap::from([(rows[0].name.clone(), 0)]);
    for part in &selection.parts {
        let index = part.index;
        let mut row_of = vec![None; codec::FIXED.len() + index.codecs.len()];
        for file in part.files() {
            let number = index.files.codec[file];
            let row = *row_of[number as usize].get_or_insert_with(|| {
                let name = index.codec_name(number);
                *places.entry(name.to_string()).or_insert_with(|| {
                    let other = number < codec::FIRST_NAMED;
                    rows.push(Row { other, ..Row::new(name) });
                    rows.len() - 1
                })
            });
            rows[row].add(index, file);
        }
    }
    sort(&mut rows);
    rows
}

/// Space per type of file, going by the names alone.
pub fn by_type(selection: &Selection) -> Vec<Row> {
    let mut rows = vec![Row::other(kinds::NO_TYPE)];
    let mut places = HashMap::from([(rows[0].name.clone(), 0)]);
    for part in &selection.parts {
        // Endings as they are written, so that each is only looked up once.
        let mut row_of = HashMap::new();
        for file in part.files() {
            let ending = kinds::ending(part.index.file_name(file));
            let row = *row_of.entry(ending).or_insert_with(|| {
                *places.entry(kinds::of_ending(ending)).or_insert_with_key(|name| {
                    rows.push(Row::new(name));
                    rows.len() - 1
                })
            });
            rows[row].add(part.index, file);
        }
    }
    sort(&mut rows);
    rows
}

/// Space per project, where a project is a folder `depth` levels down.
pub fn by_project(selection: &Selection, depth: u32) -> Vec<Row> {
    let depth = depth.max(1);
    let mut rows = vec![Row::other("Other: not in a project folder")];
    // One project can be spread over a scan and a newer scan of a folder in it.
    let mut places = HashMap::new();
    for part in &selection.parts {
        let index = part.index;
        let mut row_for = |dir: u32| {
            let mut path = part.path(dir, depth as usize);
            if selection.views.len() > 1 {
                let view = &selection.views[part.view];
                // A drive's own path, such as `/` or `D:\\`, already ends in one.
                let view = view.strip_suffix(&[index.separator()]).unwrap_or(view);
                path = [view, &path].join(&index.separator());
            }
            let is_project = part.depth[dir as usize] >= depth;
            *places.entry((is_project, key(&path))).or_insert_with(|| {
                let name = printable(&path);
                rows.push(if is_project {
                    let mut full = path.clone();
                    if selection.views.len() == 1 {
                        let view = &selection.views[part.view];
                        let view = view.strip_suffix(&[index.separator()]).unwrap_or(view);
                        full = [view, &path].join(&index.separator());
                    }
                    Row { path: Some(full), ..Row::new(name) }
                } else {
                    Row::other(format!("Other: loose files in {name}"))
                });
                rows.len() - 1
            })
        };
        let mut row_of = vec![0; index.dirs.len()];
        for (id, dir) in index.dirs.iter().enumerate() {
            row_of[id] = match part.depth[id] {
                OUTSIDE | 0 => 0,
                below if below > depth && id as u32 != part.base => row_of[dir.parent as usize],
                _ => row_for(id as u32),
            };
        }
        for file in part.files() {
            rows[row_of[index.files.dir[file] as usize]].add(index, file);
        }
        let skipped = index.skipped.iter().filter(|s| s.reason != SkipReason::System);
        // Left out of this scan, but counted from a scan of its own.
        let counted = |path: &[u8]| selection.parts.iter().any(|p| key(&p.index.root) == key(path));
        let skipped = skipped.filter(|s| !counted(&s.path));
        for dir in index.unread.iter().map(|u| u.dir).chain(skipped.map(|s| s.dir)) {
            if part.has_dir(dir) {
                rows[row_of[dir as usize]].incomplete = true;
            }
        }
    }
    let mut at = 0;
    rows.retain(|r| {
        at += 1;
        at == 1 || r.files > 0 || (r.incomplete && !r.other)
    });
    sort(&mut rows);
    rows
}

pub fn by_age(selection: &Selection, now: i64) -> Vec<Row> {
    // The last row also takes files dated in the future, allowing for a clock
    // that runs a little ahead.
    let limits = AGES;
    let mut rows: Vec<_> = limits.iter().map(|(name, _)| Row::new(*name)).collect();
    rows.push(Row::other(NO_USABLE_DATE));
    for part in &selection.parts {
        for file in part.files() {
            let days = date(part.index.files.modified[file]).map(|d| (now - d).div_euclid(DAY));
            let row = match days {
                Some(days) if days >= -1 => limits.iter().position(|(_, limit)| days < *limit),
                _ => None,
            };
            rows[row.unwrap_or(limits.len())].add(part.index, file);
        }
    }
    rows
}

pub struct Archive {
    /// Longest untouched first.
    pub projects: Vec<Row>,
    pub size: u64,
    pub enough: bool,
}

/// The projects to archive to free `target` bytes: those that nobody has
/// changed for `idle_days`, longest untouched first, until there is enough.
pub fn archive(
    selection: &Selection,
    depth: u32,
    target: u64,
    idle_days: i64,
    now: i64,
) -> Archive {
    let mut idle = by_project(selection, depth);
    idle.retain(|r| {
        !r.other && r.size > 0 && r.newest.is_some_and(|d| now - d >= idle_days.saturating_mul(DAY))
    });
    idle.sort_by(|a, b| (a.newest, b.size, &a.name).cmp(&(b.newest, a.size, &b.name)));
    let mut size = 0;
    let mut count = 0;
    while size < target && count < idle.len() {
        size = idle[count].size.saturating_add(size);
        count += 1;
    }
    idle.truncate(count);
    Archive { projects: idle, size, enough: size >= target }
}

pub const NO_ROOM: &str =
    "Online-only, compressed or partly empty files, and second names of a file.";
pub const FULL_LENGTHS: &str = "An older drabscan made this scan and counted some files too \
    large. Scan it again.";

/// What the numbers leave out.
pub struct Gaps {
    /// Scans that were stopped before every codec was read.
    pub stopped_early: Vec<Vec<u8>>,
    /// Network drives that nobody picked, and what each is connected to.
    pub network: Vec<(Vec<u8>, String)>,
    pub online_only: usize,
    pub unread: usize,
    /// How much shorter the total is than all file lengths together, for files
    /// that take less room than that and further names of a file.
    pub no_room: u64,
    /// Scans from a version that counted every file at its full length.
    pub full_lengths: Vec<Vec<u8>>,
}

/// Asked about one folder, only drives inside it matter; asked about
/// everything, so do the other network drives of this computer.
pub fn gaps(chosen: &Selection, volumes: &Volumes, picked_one: bool) -> Gaps {
    let mut gaps = Gaps {
        stopped_early: Vec::new(),
        network: Vec::new(),
        online_only: 0,
        unread: 0,
        no_room: 0,
        full_lengths: Vec::new(),
    };
    for part in &chosen.parts {
        for skipped in part.index.skipped.iter().filter(|s| part.has_dir(s.dir)) {
            match skipped.reason {
                SkipReason::Network => {
                    gaps.network.push((skipped.path.clone(), skipped.source.clone()));
                }
                SkipReason::InCloud => gaps.online_only += 1,
                SkipReason::System => {}
            }
        }
        gaps.unread += part.index.unread.iter().filter(|u| part.has_dir(u.dir)).count();
        for (file, more) in part.index.shorter() {
            if part.has_dir(part.index.files.dir[file]) {
                gaps.no_room = gaps.no_room.saturating_add(more);
            }
        }
        // Network drives are still counted that way.
        if part.index.full_lengths && !part.index.network {
            gaps.full_lengths.push(part.index.root.clone());
        }
        if part.index.interrupted {
            gaps.stopped_early.push(part.index.root.clone());
        }
    }
    if !picked_one {
        for drive in volumes.drives.iter().filter(|d| d.kind == Kind::Network) {
            let path = drive.path.as_os_str().as_encoded_bytes().to_vec();
            gaps.network.push((path, drive.source.clone()));
        }
    }
    let scanned = |path: &[u8]| chosen.parts.iter().any(|p| p.index.covers(path));
    gaps.network.retain(|(path, source)| !scanned(path) && !scanned(source.as_bytes()));
    gaps.network.sort();
    gaps.network.dedup();
    gaps
}
