//! Finds files and folders in the saved index, by name and by what they are.

use crate::index::{Index, NO_DATE, key};
use crate::report::{AGES, DAY, NO_USABLE_DATE, Part, Selection, date};
use crate::text::{self, parse_days, parse_size};
use crate::volumes::is_inside;
use std::collections::HashSet;

pub struct Hit {
    pub path: Vec<u8>,
    /// `None` for a folder.
    pub size: Option<u64>,
    /// Nanoseconds since 1970, or `NO_DATE`.
    pub modified: i64,
}

/// How long ago a file last changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Age {
    /// At least `min` days and under `max`.
    Days {
        min: i64,
        max: i64,
    },
    NoDate,
}

impl Age {
    /// The age that a row of the age breakdown stands for.
    pub fn of_row(name: &str) -> Option<Age> {
        if name == NO_USABLE_DATE {
            return Some(Age::NoDate);
        }
        let mut min = -1;
        for (row, max) in AGES {
            if row == name {
                return Some(Age::Days { min, max });
            }
            min = max;
        }
        None
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Codec {
    /// The whole name, as a row of the codec breakdown has it.
    Is(String),
    /// Part of the name, as a person types it.
    Has(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Only {
    Files,
    Folders,
}

/// What a search is narrowed by, besides words in the name.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Filter {
    /// File types without the dot, any of which will do.
    pub extensions: Vec<String>,
    pub min_size: Option<u64>,
    pub max_size: Option<u64>,
    pub age: Option<Age>,
    pub codec: Option<Codec>,
    /// Only what is inside this folder.
    pub under: Option<Vec<u8>>,
    /// Only files that are in no project folder.
    pub loose: bool,
    /// Words that must be somewhere in the folder's path.
    pub path_words: Vec<String>,
    /// Words that must not be in the name.
    pub exclude: Vec<String>,
    pub only: Option<Only>,
    /// Capital and small letters must be as typed.
    pub match_case: bool,
    /// Each word must stand on its own, between spaces or punctuation.
    pub whole_word: bool,
    /// Words may be in the folder names too, not only in the name.
    pub match_path: bool,
}

impl Filter {
    /// Whether it asks for anything by itself. How words are matched does not.
    pub fn asks(&self) -> bool {
        self.files_only()
            || self.under.is_some()
            || self.only.is_some()
            || !self.path_words.is_empty()
            || !self.exclude.is_empty()
    }

    /// Whether it asks something that only a file can answer.
    fn files_only(&self) -> bool {
        !self.extensions.is_empty()
            || self.min_size.is_some()
            || self.max_size.is_some()
            || self.age.is_some()
            || self.codec.is_some()
            || self.loose
            || self.only == Some(Only::Files)
    }

    /// Takes in one typed filter such as `ext:mov`. `None` if it is just a word.
    fn read(&mut self, token: &str) -> Option<Result<(), String>> {
        let (name, value) = token.split_once(':')?;
        let value = value.trim();
        let name = name.to_ascii_lowercase();
        if !matches!(name.as_str(), "ext" | "size" | "age" | "codec" | "in" | "type") {
            return None;
        }
        // Still being typed.
        if value.is_empty() || value == ">" || value == "<" {
            return Some(Ok(()));
        }
        let lower = value.to_lowercase();
        Some(match name.as_str() {
            "ext" => {
                let each = lower.split(',').map(|e| e.trim_start_matches(['*', '.']).to_string());
                self.extensions.extend(each.filter(|e| !e.is_empty()));
                Ok(())
            }
            "size" => match value.strip_prefix('<') {
                Some(most) => parse_size(most).map(|n| self.max_size = Some(n)),
                None => parse_size(value.trim_start_matches('>')).map(|n| self.min_size = Some(n)),
            },
            "age" => {
                let newer = value.starts_with('<');
                parse_days(value.trim_start_matches(['<', '>'])).map(|days| {
                    let (min, max) = if newer { (-1, days) } else { (days, i64::MAX) };
                    self.age = Some(Age::Days { min, max });
                })
            }
            "codec" => {
                self.codec = Some(Codec::Has(lower));
                Ok(())
            }
            "in" => {
                self.path_words.push(lower);
                Ok(())
            }
            _ => match lower.as_str() {
                "file" | "files" => {
                    self.only = Some(Only::Files);
                    Ok(())
                }
                "folder" | "folders" => {
                    self.only = Some(Only::Folders);
                    Ok(())
                }
                _ => Err(format!("\"{value}\" is not a type. Try file or folder.")),
            },
        })
    }
}

/// Words split at spaces, keeping what is inside quotes together.
fn tokens(text: &str) -> Vec<(String, bool)> {
    let mut out = Vec::new();
    let (mut token, mut inside, mut quoted) = (String::new(), false, false);
    for c in text.chars() {
        if c == '"' {
            inside = !inside;
            quoted |= token.is_empty();
        } else if c.is_whitespace() && !inside {
            if !token.is_empty() {
                out.push((std::mem::take(&mut token), quoted));
            }
            quoted = false;
        } else {
            token.push(c);
        }
    }
    if !token.is_empty() {
        out.push((token, quoted));
    }
    out
}

/// Words that must all appear in a name, in any order, and filters. With `*`
/// or `?` the words describe the whole name instead.
pub struct Query {
    words: Vec<Vec<u8>>,
    pattern: Option<Vec<char>>,
    filter: Filter,
    problem: Option<String>,
    now: i64,
    /// English letters can be compared byte by byte, which is much faster.
    ascii: bool,
}

impl Query {
    pub fn new(text: &str) -> Query {
        Query::filtered(text, Filter::default(), text::now())
    }

    /// Typed filters are added to the ones given.
    pub fn filtered(text: &str, mut filter: Filter, now: i64) -> Query {
        let mut words = Vec::new();
        let mut problem = None;
        // A type that was typed says more than one chosen beforehand.
        let chosen = std::mem::take(&mut filter.extensions);
        for (token, quoted) in tokens(text) {
            if !quoted {
                if let Some(read) = filter.read(&token) {
                    problem = problem.or(read.err());
                    continue;
                }
                if let Some(word) = token.strip_prefix('-') {
                    if !word.is_empty() {
                        filter.exclude.push(word.to_string());
                    }
                    continue;
                }
            }
            words.push(token);
        }
        if filter.extensions.is_empty() {
            filter.extensions = chosen;
        }
        if !filter.match_case {
            words.iter_mut().for_each(|w| *w = w.to_lowercase());
            filter.exclude.iter_mut().for_each(|w| *w = w.to_lowercase());
        }
        let joined = words.join(" ");
        Query {
            ascii: joined.is_ascii() && filter.exclude.iter().all(|w| w.is_ascii()),
            pattern: joined.contains(['*', '?']).then(|| joined.chars().collect()),
            words: words.into_iter().map(String::into_bytes).collect(),
            filter,
            problem,
            now,
        }
    }

    /// Why a typed filter could not be read.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty() && !self.filter.asks()
    }

    pub fn run(&self, selection: &Selection) -> Vec<Hit> {
        let mut hits = Vec::new();
        if self.problem.is_some() {
            return hits;
        }
        let mut buffer = Vec::new();
        // Two scans can each hold the same folder; it is still one folder.
        let mut folders = HashSet::new();
        let under = self.filter.under.as_deref().map(key);
        for part in &selection.parts {
            let index = part.index;
            // Worked out once for each folder, not for each file in it.
            let allowed: Vec<bool> = (0..index.dirs.len() as u32)
                .map(|id| part.has_dir(id) && self.folder_allows(index, id, under.as_deref()))
                .collect();
            if !self.filter.files_only() {
                for (id, dir) in index.dirs.iter().enumerate() {
                    let id = id as u32;
                    // A folder scanned by itself has its name in the scan around it.
                    let name = if id == part.base { part.own_name() } else { Some(&*dir.name) };
                    let Some(name) = name.filter(|_| allowed[id as usize]) else { continue };
                    let path = index.dir_path(id);
                    // A folder is not inside itself.
                    if under.as_deref().is_some_and(|u| key(&path) == u) {
                        continue;
                    }
                    if self.matches_either(name, || path.clone(), &mut buffer)
                        && folders.insert(path.clone())
                    {
                        hits.push(Hit { path, size: None, modified: NO_DATE });
                    }
                }
            }
            if self.filter.only == Some(Only::Folders) {
                continue;
            }
            let codecs = self.codecs(index);
            for file in part.files() {
                if allowed[index.files.dir[file] as usize]
                    && self.file_allows(part, file, &codecs)
                    && self.matches_file(index, file, &mut buffer)
                {
                    hits.push(Hit {
                        path: index.file_path(file),
                        size: Some(index.files.size[file]),
                        modified: index.files.modified[file],
                    });
                }
            }
        }
        hits
    }

    fn folder_allows(&self, index: &Index, dir: u32, under: Option<&[u8]>) -> bool {
        if under.is_none() && self.filter.path_words.is_empty() {
            return true;
        }
        let path = index.dir_path(dir);
        let words = String::from_utf8_lossy(&path).to_lowercase();
        under.is_none_or(|u| is_inside(&key(&path), u))
            && self.filter.path_words.iter().all(|w| words.contains(w.as_str()))
    }

    /// Which of this index's codec numbers are asked for.
    fn codecs(&self, index: &Index) -> Vec<bool> {
        let Some(wanted) = &self.filter.codec else { return Vec::new() };
        let known = crate::index::codec::FIXED.len() + index.codecs.len();
        (0..known as u16)
            .map(|number| {
                let name = index.codec_name(number);
                match wanted {
                    Codec::Is(whole) => name == whole,
                    Codec::Has(part) => name.to_lowercase().contains(part.as_str()),
                }
            })
            .collect()
    }

    fn file_allows(&self, part: &Part, file: usize, codecs: &[bool]) -> bool {
        let filter = &self.filter;
        let files = &part.index.files;
        let size = files.size[file];
        if filter.min_size.is_some_and(|least| size < least)
            || filter.max_size.is_some_and(|most| size > most)
            || (filter.codec.is_some() && !codecs[files.codec[file] as usize])
            || (filter.loose && !part.is_top(files.dir[file]))
        {
            return false;
        }
        if let Some(age) = filter.age {
            let days = date(files.modified[file])
                .map(|d| (self.now - d).div_euclid(DAY))
                .filter(|days| *days >= -1);
            match (age, days) {
                (Age::NoDate, None) => {}
                (Age::Days { min, max }, Some(days)) if days >= min && days < max => {}
                _ => return false,
            }
        }
        if !filter.extensions.is_empty() {
            let name = String::from_utf8_lossy(part.index.file_name(file)).to_lowercase();
            let Some((_, extension)) = name.rsplit_once('.') else { return false };
            return filter.extensions.iter().any(|e| e == extension);
        }
        true
    }

    fn matches_file(&self, index: &Index, file: usize, buffer: &mut Vec<u8>) -> bool {
        self.matches_either(index.file_name(file), || index.file_path(file), buffer)
    }

    /// The name, or with `match_path` the whole path.
    fn matches_either(
        &self,
        name: &[u8],
        path: impl FnOnce() -> Vec<u8>,
        buffer: &mut Vec<u8>,
    ) -> bool {
        if !self.filter.match_path {
            self.matches(name, buffer)
        } else if self.pattern.is_some() {
            // A pattern such as `take*` describes a name, or a whole path.
            self.matches(name, buffer) || self.matches(&path(), buffer)
        } else {
            self.matches(&path(), buffer)
        }
    }

    /// `buffer` is only there to be reused between names.
    fn matches(&self, name: &[u8], buffer: &mut Vec<u8>) -> bool {
        if self.words.is_empty() && self.filter.exclude.is_empty() {
            return true;
        }
        buffer.clear();
        if self.filter.match_case {
            buffer.extend_from_slice(name);
        } else if self.ascii && self.pattern.is_none() {
            buffer.extend(name.iter().map(u8::to_ascii_lowercase));
        } else {
            buffer.extend(String::from_utf8_lossy(name).to_lowercase().bytes());
        }
        let has = |word: &[u8]| {
            if self.filter.whole_word {
                contains_word(buffer, word)
            } else {
                contains(buffer, word)
            }
        };
        if self.filter.exclude.iter().any(|word| has(word.as_bytes())) {
            return false;
        }
        match &self.pattern {
            Some(pattern) => {
                let name: Vec<char> = String::from_utf8_lossy(buffer).chars().collect();
                fits(pattern, &name)
            }
            None => self.words.iter().all(|word| has(word)),
        }
    }
}

fn contains(name: &[u8], word: &[u8]) -> bool {
    let Some((&first, rest)) = word.split_first() else { return true };
    name.iter().enumerate().any(|(at, &b)| b == first && name[at + 1..].starts_with(rest))
}

/// The word with no letter or digit on either side of it.
fn contains_word(name: &[u8], word: &[u8]) -> bool {
    if word.is_empty() {
        return true;
    }
    let edge = |at: Option<&u8>| at.is_none_or(|b| b.is_ascii() && !b.is_ascii_alphanumeric());
    name.windows(word.len()).enumerate().any(|(at, window)| {
        window == word
            && edge(at.checked_sub(1).and_then(|before| name.get(before)))
            && edge(name.get(at + word.len()))
    })
}

/// `*` stands for any run of characters and `?` for exactly one.
fn fits(pattern: &[char], name: &[char]) -> bool {
    let (mut p, mut n) = (0, 0);
    // The last star, and how much of the name it has swallowed so far.
    let mut star = None;
    while n < name.len() {
        if p < pattern.len() && pattern[p] == '*' {
            star = Some((p, n));
            p += 1;
        } else if p < pattern.len() && (pattern[p] == '?' || pattern[p] == name[n]) {
            p += 1;
            n += 1;
        } else if let Some((at, swallowed)) = star {
            star = Some((at, swallowed + 1));
            p = at + 1;
            n = swallowed + 1;
        } else {
            return false;
        }
    }
    pattern[p..].iter().all(|&c| c == '*')
}
