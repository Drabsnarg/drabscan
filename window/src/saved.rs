//! The filter controls of Find, and the sets of them a person keeps.

use drabscan::search::{Age, Codec, Filter, Only};
use drabscan::text;
use std::io;
use std::path::Path;

/// The kind buttons, and the file types each one stands for.
pub const KINDS: [(&str, &str); 8] = [
    ("Everything", ""),
    ("Video", "mov mp4 mxf m4v mkv avi mpg mpeg mts m2ts ts webm wmv flv r3d braw dv vob"),
    ("Audio", "wav aif aiff mp3 m4a aac flac ogg opus wma bwf w64"),
    ("Pictures", "jpg jpeg png tif tiff gif bmp webp heic psd dpx exr raw cr2 cr3 nef arw dng"),
    ("Documents", "pdf doc docx xls xlsx ppt pptx txt md rtf csv odt ods odp"),
    ("Archives", "zip 7z rar tar gz bz2 xz iso dmg"),
    ("Programs", "exe msi msix appx bat cmd ps1 dll"),
    ("Folders", ""),
];
const FOLDERS: usize = 7;

/// The filters that have controls of their own.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Narrow {
    /// A place in `KINDS`.
    pub kind: usize,
    pub types: String,
    pub over: String,
    pub under_size: String,
    pub codec: Option<String>,
    /// The name of a row of the age breakdown.
    pub age: Option<String>,
    pub folder: Option<Vec<u8>>,
    pub loose: bool,
    pub match_case: bool,
    pub whole_word: bool,
    pub match_path: bool,
}

impl Narrow {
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
        // Types that were typed say more than the button does.
        let kind = KINDS.get(self.kind).map_or("", |k| k.1);
        let types = if self.types.trim().is_empty() { kind } else { &self.types };
        let types = types.split([',', ' ']).map(|t| t.trim_start_matches(['*', '.']));
        let filter = Filter {
            extensions: types.filter(|t| !t.is_empty()).map(str::to_lowercase).collect(),
            min_size,
            max_size,
            codec: self.codec.clone().map(Codec::Is),
            age: self.age.as_deref().and_then(Age::of_row),
            under: self.folder.clone(),
            loose: self.loose,
            only: (self.kind == FOLDERS).then_some(Only::Folders),
            match_case: self.match_case,
            whole_word: self.whole_word,
            match_path: self.match_path,
            ..Filter::default()
        };
        (filter, problem)
    }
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
    let flags: String =
        [('l', n.loose), ('c', n.match_case), ('w', n.whole_word), ('p', n.match_path)]
            .iter()
            .filter_map(|&(letter, on)| on.then_some(letter))
            .collect();
    let folder = n.folder.as_deref().map(String::from_utf8_lossy).unwrap_or_default();
    let cells = [
        &saved.name,
        &saved.text,
        &n.kind.to_string(),
        &n.types,
        &n.over,
        &n.under_size,
        n.codec.as_deref().unwrap_or_default(),
        n.age.as_deref().unwrap_or_default(),
        &folder,
        &flags,
    ];
    cells.map(|c| c.replace(['\t', '\r', '\n'], " ")).join("\t")
}

fn read(line: &str) -> Option<Saved> {
    let cells: Vec<_> = line.split('\t').collect();
    let [name, text, kind, types, over, under, codec, age, folder, flags] = cells[..] else {
        return None;
    };
    let some = |s: &str| (!s.is_empty()).then(|| s.to_string());
    Some(Saved {
        name: name.into(),
        text: text.into(),
        narrow: Narrow {
            kind: kind.parse().unwrap_or(0),
            types: types.into(),
            over: over.into(),
            under_size: under.into(),
            codec: some(codec),
            age: some(age),
            folder: some(folder).map(String::into_bytes),
            loose: flags.contains('l'),
            match_case: flags.contains('c'),
            whole_word: flags.contains('w'),
            match_path: flags.contains('p'),
        },
    })
}
