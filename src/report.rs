//! Adds up space by codec, project and age, and answers the archive question.

use crate::index::{Index, NO_DATE, SkipReason, codec};
use crate::text::printable;
use std::collections::HashMap;

const DAY: i64 = 86_400;
/// Files without a real date often claim 1970 or 1980.
const FIRST_REAL_DATE: i64 = 315_619_200; // 1980-01-02

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Row {
    pub name: String,
    pub size: u64,
    pub files: u64,
    /// Seconds since 1970 of the latest change to any file, if any has a usable date.
    pub newest: Option<i64>,
    /// Part of it could not be read, or was skipped, so the real size may be larger.
    pub incomplete: bool,
}

impl Row {
    fn new(name: impl Into<String>) -> Row {
        Row { name: name.into(), size: 0, files: 0, newest: None, incomplete: false }
    }

    fn add(&mut self, index: &Index, file: usize) {
        self.size += index.files.size[file];
        self.files += 1;
        self.newest = self.newest.max(date(index.files.modified[file]));
    }

    pub fn is_other(&self) -> bool {
        self.name.starts_with("Other")
    }
}

fn date(modified: i64) -> Option<i64> {
    let seconds = modified.div_euclid(1_000_000_000);
    (modified != NO_DATE && seconds >= FIRST_REAL_DATE).then_some(seconds)
}

/// The scans, or the part of one, that a question is about.
pub struct Selection<'a> {
    pub parts: Vec<Part<'a>>,
}

pub struct Part<'a> {
    pub index: &'a Index,
    pub base: u32,
    /// How far each folder is below `base`, or `OUTSIDE`.
    depth: Vec<u32>,
}

const OUTSIDE: u32 = u32::MAX;

impl<'a> Part<'a> {
    fn new(index: &'a Index, base: u32) -> Part<'a> {
        let mut depth = vec![OUTSIDE; index.dirs.len()];
        depth[base as usize] = 0;
        // Parents come before their children, so one pass is enough.
        for (id, dir) in index.dirs.iter().enumerate().skip(base as usize + 1) {
            if depth[dir.parent as usize] != OUTSIDE {
                depth[id] = depth[dir.parent as usize] + 1;
            }
        }
        Part { index, base, depth }
    }

    pub fn has_dir(&self, dir: u32) -> bool {
        self.depth[dir as usize] != OUTSIDE
    }

    pub fn files(&self) -> impl Iterator<Item = usize> {
        (0..self.index.files.len()).filter(|&f| self.has_dir(self.index.files.dir[f]))
    }
}

impl<'a> Selection<'a> {
    pub fn whole(index: &'a Index) -> Selection<'a> {
        Selection { parts: vec![Part::new(index, 0)] }
    }

    /// One folder of a scan, with everything in it.
    pub fn inside(index: &'a Index, path: &[u8]) -> Option<Selection<'a>> {
        Some(Selection { parts: vec![Part::new(index, index.find_dir(path)?)] })
    }

    /// Several scans together. One that is already part of another is left out,
    /// or its files would count twice.
    pub fn all(indexes: &'a [Index]) -> Selection<'a> {
        let covered = |at: usize| {
            indexes.iter().enumerate().any(|(other, i)| other != at && i.covers(&indexes[at].root))
        };
        let parts = (0..indexes.len()).filter(|&at| !covered(at));
        Selection { parts: parts.map(|at| Part::new(&indexes[at], 0)).collect() }
    }

    /// Size and number of files.
    pub fn total(&self) -> (u64, u64) {
        self.parts
            .iter()
            .flat_map(|p| p.files().map(|f| p.index.files.size[f]))
            .fold((0, 0), |(size, files), s| (size + s, files + 1))
    }
}

/// Largest first, with the "Other" rows at the end.
fn sort(rows: &mut [Row]) {
    rows.sort_by(|a, b| (a.is_other(), b.size, &a.name).cmp(&(b.is_other(), a.size, &b.name)));
}

pub fn by_codec(selection: &Selection) -> Vec<Row> {
    let mut rows = vec![Row::new(codec::FIXED[codec::NOT_MEDIA as usize])];
    let mut places = HashMap::from([(rows[0].name.clone(), 0)]);
    for part in &selection.parts {
        let index = part.index;
        let mut row_of = vec![None; codec::FIXED.len() + index.codecs.len()];
        for file in part.files() {
            let number = index.files.codec[file];
            let row = *row_of[number as usize].get_or_insert_with(|| {
                let name = index.codec_name(number);
                *places.entry(name.to_string()).or_insert_with(|| {
                    rows.push(Row::new(name));
                    rows.len() - 1
                })
            });
            rows[row].add(index, file);
        }
    }
    sort(&mut rows);
    rows
}

/// Space per project, where a project is a folder `depth` levels down.
pub fn by_project(selection: &Selection, depth: u32) -> Vec<Row> {
    let depth = depth.max(1);
    let mut rows = vec![Row::new("Other: not in a project folder")];
    for part in &selection.parts {
        let index = part.index;
        let name = |dir: u32| {
            let path = match selection.parts.len() {
                1 => index.path_below(part.base, dir),
                _ => index.dir_path(dir),
            };
            printable(&path)
        };
        let mut row_of = vec![0; index.dirs.len()];
        for (id, dir) in index.dirs.iter().enumerate() {
            row_of[id] = match part.depth[id] {
                OUTSIDE | 0 => 0,
                below if below > depth => row_of[dir.parent as usize],
                below => {
                    let name = name(id as u32);
                    let is_project = below == depth;
                    rows.push(Row::new(if is_project {
                        name
                    } else {
                        format!("Other: loose files in {name}")
                    }));
                    rows.len() - 1
                }
            };
        }
        for file in part.files() {
            rows[row_of[index.files.dir[file] as usize]].add(index, file);
        }
        let skipped = index.skipped.iter().filter(|s| s.reason != SkipReason::System);
        for dir in index.unread.iter().map(|u| u.dir).chain(skipped.map(|s| s.dir)) {
            if part.has_dir(dir) {
                rows[row_of[dir as usize]].incomplete = true;
            }
        }
    }
    let mut at = 0;
    rows.retain(|r| {
        at += 1;
        at == 1 || r.files > 0 || (r.incomplete && !r.is_other())
    });
    sort(&mut rows);
    rows
}

pub fn by_age(selection: &Selection, now: i64) -> Vec<Row> {
    // The last row also takes files dated in the future, allowing for a clock
    // that runs a little ahead.
    let limits = [
        ("Under 30 days", 30),
        ("30 days to 6 months", 182),
        ("6 to 12 months", 365),
        ("1 to 2 years", 730),
        ("2 to 5 years", 1826),
        ("Over 5 years", i64::MAX),
    ];
    let mut rows: Vec<_> = limits.iter().map(|(name, _)| Row::new(*name)).collect();
    rows.push(Row::new("Other: no usable date"));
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
        !r.is_other()
            && r.size > 0
            && r.newest.is_some_and(|d| now - d >= idle_days.saturating_mul(DAY))
    });
    idle.sort_by(|a, b| (a.newest, b.size, &a.name).cmp(&(b.newest, a.size, &b.name)));
    let mut size = 0;
    let mut count = 0;
    while size < target && count < idle.len() {
        size += idle[count].size;
        count += 1;
    }
    idle.truncate(count);
    Archive { projects: idle, size, enough: size >= target }
}
