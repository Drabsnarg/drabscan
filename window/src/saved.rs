//! The filter controls of Find, and the sets of them a person keeps.

use drabscan::clock;
use drabscan::kinds;
use drabscan::search::{Age, Codec, Filter, Only};
use drabscan::text;
use std::io;
use std::path::Path;

/// The kind buttons, and the file types each one stands for.
pub const KINDS: [(&str, &str); 8] = [
    ("Everything", ""),
    kinds::KINDS[0],
    kinds::KINDS[1],
    kinds::KINDS[2],
    kinds::KINDS[3],
    kinds::KINDS[4],
    kinds::KINDS[5],
    ("Folders", ""),
];
const FOLDERS: usize = 7;

/// Parts one choice of a filter from the next in a saved line.
const AND: char = '\u{1f}';

/// The filters that have controls of their own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrow {
    /// The kind buttons pressed, a bit for each place in `KINDS`. None
    /// pressed means everything.
    pub kinds: u16,
    pub types: String,
    pub over: String,
    pub under_size: String,
    /// The first and the last day a file may have been changed on.
    pub changed_from: String,
    pub changed_to: String,
    pub codecs: Vec<String>,
    /// Names of rows of the type breakdown.
    pub type_rows: Vec<String>,
    /// Names of rows of the age breakdown.
    pub ages: Vec<String>,
    pub folders: Vec<Vec<u8>>,
    pub loose: bool,
    /// Only what is directly in the folder, nothing from its subfolders.
    pub direct: bool,
    /// Folders without the files in them.
    pub no_files: bool,
    pub match_case: bool,
    pub whole_word: bool,
    pub match_path: bool,
}

impl Narrow {
    pub fn pressed(&self, kind: usize) -> bool {
        self.kinds & (1 << kind) != 0
    }

    /// Presses or releases a kind button. `Everything` releases the others.
    pub fn press(&mut self, kind: usize) {
        self.kinds = if kind == 0 { 0 } else { self.kinds ^ (1 << kind) };
    }

    /// What the engine is asked, and why a box could not be read.
    pub fn filter(&self) -> (Filter, Option<String>) {
        let mut problem = None;
        let mut bytes = |typed: &str| {
            if typed.trim().is_empty() {
                return None;
            }
            text::parse_size(typed).map_err(|e| problem = Some(e)).ok()
        };
        let (min_size, max_size) = (bytes(&self.over), bytes(&self.under_size));
        let (mut from, mut until) = (None, None);
        if !self.no_files {
            match span(&self.changed_from, &self.changed_to) {
                Ok(span) => (from, until) = span,
                Err(e) => problem = Some(e),
            }
        }
        // Types that were typed say more than the button does.
        let kinds = KINDS.iter().enumerate().filter(|(at, _)| self.pressed(*at));
        let kinds = kinds.map(|k| k.1.1).collect::<Vec<_>>().join(" ");
        let typed = !self.types.trim().is_empty();
        let types = if typed { &self.types } else { &kinds };
        let types = types.split([',', ' ']).map(|t| t.trim_start_matches(['*', '.']));
        let folders = self.pressed(FOLDERS);
        let extensions: Vec<String> =
            types.filter(|t| !t.is_empty()).map(str::to_lowercase).collect();
        // With files hidden, the types of file say nothing.
        let extensions = if self.no_files { Vec::new() } else { extensions };
        let folders_alone = self.no_files || (folders && extensions.is_empty());
        let mut filter = Filter {
            // Folders pressed with nothing else asks for folders alone.
            only: folders_alone.then_some(Only::Folders),
            folders_too: folders,
            direct: self.direct,
            extensions,
            min_size,
            max_size,
            from,
            until,
            codecs: self.codecs.iter().cloned().map(Codec::Is).collect(),
            types: self.type_rows.clone(),
            ages: self.ages.iter().filter_map(|row| Age::of_row(row)).collect(),
            under: self.folders.clone(),
            loose: self.loose,
            match_case: self.match_case,
            whole_word: self.whole_word,
            match_path: self.match_path,
            ..Filter::default()
        };
        // A folder has no size, codec or date of its own to be asked about, so
        // what is asked of files waits until they are shown again.
        if self.no_files {
            (filter.min_size, filter.max_size, filter.loose) = (None, None, false);
            filter.codecs.clear();
            filter.types.clear();
            filter.ages.clear();
        }
        (filter, problem)
    }
}

/// Both boxes as one span of time. An empty one leaves its end open.
fn span(from: &str, to: &str) -> Result<clock::Span, String> {
    if from.trim().is_empty() && to.trim().is_empty() {
        return Ok((None, None));
    }
    clock::span(&format!("{}..{}", from.trim(), to.trim()))
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Saved {
    pub name: String,
    pub text: String,
    pub narrow: Narrow,
}

const FILE: &str = "filters.txt";

/// One filter to a line, cells parted by tabs. A missing file means none yet.
pub fn load(folder: &Path) -> Vec<Saved> {
    let text = std::fs::read_to_string(folder.join(FILE)).unwrap_or_default();
    text.lines().filter_map(read).collect()
}

pub fn store(folder: &Path, saved: &[Saved]) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let lines: String = saved.iter().map(|s| write(s) + "\n").collect();
    std::fs::write(folder.join(FILE), lines)
}

fn write(saved: &Saved) -> String {
    let n = &saved.narrow;
    let flags: String = [
        ('l', n.loose),
        ('c', n.match_case),
        ('w', n.whole_word),
        ('p', n.match_path),
        ('d', n.direct),
        ('f', n.no_files),
    ]
    .iter()
    .filter_map(|&(letter, on)| on.then_some(letter))
    .collect();
    let join = |all: &[String]| all.join(&AND.to_string());
    let folders: Vec<_> =
        n.folders.iter().map(|f| String::from_utf8_lossy(f).into_owned()).collect();
    let cells = [
        &saved.name,
        &saved.text,
        // The sign tells this from the single kind that 0.2.0 saved.
        &format!("+{}", n.kinds),
        &n.types,
        &n.over,
        &n.under_size,
        &join(&n.codecs),
        &join(&n.ages),
        &join(&folders),
        &flags,
    ];
    let mut line = cells.map(|c| cell(c)).join("\t");
    // 1.0.0 passes over lines that are longer, so only those that need it are.
    let typed = !n.type_rows.is_empty();
    if typed || !n.changed_from.is_empty() || !n.changed_to.is_empty() {
        line += &format!("\t{}\t{}", cell(&n.changed_from), cell(&n.changed_to));
    }
    // And 1.2.0 passes over lines longer than that.
    if typed {
        line += &format!("\t{}", cell(&join(&n.type_rows)));
    }
    line
}

fn cell(text: &str) -> String {
    text.replace(['\t', '\r', '\n'], " ")
}

fn read(line: &str) -> Option<Saved> {
    let mut cells: Vec<_> = line.split('\t').collect();
    let type_rows = if cells.len() == 13 { cells.pop().unwrap_or_default() } else { "" };
    let dates = if cells.len() == 12 { cells.split_off(10) } else { vec![""; 2] };
    let [name, text, kind, types, over, under, codec, age, folder, flags] = cells[..] else {
        return None;
    };
    let each = |s: &str| {
        s.split(AND).filter(|part| !part.is_empty()).map(str::to_string).collect::<Vec<_>>()
    };
    let kinds = match kind.strip_prefix('+') {
        Some(mask) => mask.parse().unwrap_or(0),
        None => match kind.parse::<u16>() {
            Ok(one @ 1..=15) => 1 << one,
            _ => 0,
        },
    };
    Some(Saved {
        name: name.into(),
        text: text.into(),
        narrow: Narrow {
            kinds,
            types: types.into(),
            over: over.into(),
            under_size: under.into(),
            changed_from: dates[0].into(),
            changed_to: dates[1].into(),
            codecs: each(codec),
            type_rows: each(type_rows),
            ages: each(age),
            folders: each(folder).into_iter().map(String::into_bytes).collect(),
            loose: flags.contains('l'),
            direct: flags.contains('d'),
            no_files: flags.contains('f'),
            match_case: flags.contains('c'),
            whole_word: flags.contains('w'),
            match_path: flags.contains('p'),
        },
    })
}

/// How the list of files is shown.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Shape {
    #[default]
    Details,
    Tiles,
    Icons,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Density {
    Compact,
    #[default]
    Normal,
    Roomy,
}

pub const SHAPES: [(Shape, &str); 3] =
    [(Shape::Details, "Details"), (Shape::Tiles, "Tiles"), (Shape::Icons, "Icons")];
pub const DENSITIES: [(Density, &str); 3] =
    [(Density::Compact, "Compact"), (Density::Normal, "Normal"), (Density::Roomy, "Roomy")];

/// The choices about looks, kept from one run to the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Looks {
    pub shape: Shape,
    pub density: Density,
    pub preview: bool,
    /// Whether opening the window rescans the drives of this computer.
    pub refresh: bool,
    /// Whether opening the window asks GitHub for a newer version.
    pub updates: bool,
}

impl Default for Looks {
    fn default() -> Looks {
        Looks {
            shape: Shape::default(),
            density: Density::default(),
            preview: true,
            refresh: true,
            // Nothing goes on the internet until it is asked for.
            updates: false,
        }
    }
}

impl Looks {
    /// These settings with only what was changed since `before` put in place, so
    /// that a window does not undo what another one has saved in the meantime.
    pub fn with_changes(self, before: Looks, now: Looks) -> Looks {
        fn pick<T: PartialEq>(saved: T, before: T, now: T) -> T {
            if now == before { saved } else { now }
        }
        Looks {
            shape: pick(self.shape, before.shape, now.shape),
            density: pick(self.density, before.density, now.density),
            preview: pick(self.preview, before.preview, now.preview),
            refresh: pick(self.refresh, before.refresh, now.refresh),
            updates: pick(self.updates, before.updates, now.updates),
        }
    }
}

const LOOKS: &str = "view.txt";

pub fn load_looks(folder: &Path) -> Looks {
    let text = std::fs::read_to_string(folder.join(LOOKS)).unwrap_or_default();
    let mut looks = Looks::default();
    for word in text.split_whitespace() {
        if let Some(found) = SHAPES.iter().find(|s| s.1 == word) {
            looks.shape = found.0;
        }
        if let Some(found) = DENSITIES.iter().find(|d| d.1 == word) {
            looks.density = found.0;
        }
        if word == "no-preview" {
            looks.preview = false;
        }
        if word == "no-refresh" {
            looks.refresh = false;
        }
        if word == "updates" {
            looks.updates = true;
        }
    }
    looks
}

pub fn store_looks(folder: &Path, looks: Looks) -> io::Result<()> {
    std::fs::create_dir_all(folder)?;
    let shape = SHAPES.iter().find(|s| s.0 == looks.shape).map_or("", |s| s.1);
    let density = DENSITIES.iter().find(|d| d.0 == looks.density).map_or("", |d| d.1);
    let preview = if looks.preview { "preview" } else { "no-preview" };
    let refresh = if looks.refresh { "refresh" } else { "no-refresh" };
    let updates = if looks.updates { "updates" } else { "no-updates" };
    let words = format!("{shape} {density} {preview} {refresh} {updates}\n");
    std::fs::write(folder.join(LOOKS), words)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_saved_filter_keeps_its_dates_and_older_lines_still_read() {
        let mut saved = read("mine\tharbor\t+2\tmov\t1GB\t\t\t\t\tl").unwrap();
        assert_eq!(saved.narrow.changed_from, "");
        // Written as 1.0.0 did, so that it can still read it.
        assert_eq!(write(&saved).split('\t').count(), 10);
        saved.narrow.changed_from = "2025-01".into();
        saved.narrow.changed_to = "2025-06-30".into();
        assert_eq!(read(&write(&saved)), Some(saved));
    }

    #[test]
    fn a_saved_filter_keeps_the_type_it_was_made_from() {
        let mut saved = read("mine\tharbor\t+2\tmov\t1GB\t\t\t\t\tl").unwrap();
        assert!(saved.narrow.type_rows.is_empty());
        saved.narrow.type_rows = vec!["Pictures".into(), ".vmdk files".into()];
        assert_eq!(read(&write(&saved)), Some(saved.clone()));
        saved.narrow.changed_to = "2025-06-30".into();
        assert_eq!(read(&write(&saved)), Some(saved));
    }

    #[test]
    fn hiding_the_files_puts_the_types_aside() {
        let types = vec!["Pictures".into()];
        let mut narrow = Narrow { type_rows: types.clone(), ..Narrow::default() };
        assert_eq!(narrow.filter().0.types, types);
        narrow.no_files = true;
        assert!(narrow.filter().0.types.is_empty());
    }

    #[test]
    fn looking_for_updates_is_off_until_it_is_chosen() {
        let keep = tempfile::tempdir().unwrap();
        assert!(!load_looks(keep.path()).updates);
        // As 1.1.0 wrote it.
        std::fs::write(keep.path().join(LOOKS), "details medium preview refresh\n").unwrap();
        assert!(!load_looks(keep.path()).updates);
        for updates in [true, false] {
            let looks = Looks { updates, ..Looks::default() };
            store_looks(keep.path(), looks).unwrap();
            assert!(load_looks(keep.path()) == looks);
        }
    }

    #[test]
    fn only_what_was_changed_here_replaces_what_is_saved() {
        let before = Looks { updates: true, ..Looks::default() };
        let saved = Looks { updates: false, refresh: false, ..before };
        let now = Looks { preview: false, ..before };
        let kept = saved.with_changes(before, now);
        assert_eq!(kept, Looks { preview: false, ..saved });
        // A change made here counts, whatever the file says.
        let now = Looks { updates: false, ..before };
        assert!(!before.with_changes(before, now).updates);
    }

    #[test]
    fn hiding_the_files_puts_the_dates_aside() {
        let mut narrow = Narrow { changed_from: "2025".into(), ..Narrow::default() };
        assert!(narrow.filter().0.from.is_some());
        narrow.no_files = true;
        assert!(narrow.filter().0.from.is_none());
        narrow.changed_to = "soon".into();
        assert_eq!(narrow.filter().1, None);
    }
}
