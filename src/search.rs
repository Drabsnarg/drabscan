//! Finds files and folders by name in the saved index.

use crate::index::NO_DATE;
use crate::report::Selection;
use std::collections::HashSet;

pub struct Hit {
    pub path: Vec<u8>,
    /// `None` for a folder.
    pub size: Option<u64>,
    /// Nanoseconds since 1970, or `NO_DATE`.
    pub modified: i64,
}

/// Words that must all appear in a name, in any order. With `*` or `?` the
/// query describes the whole name instead.
pub struct Query {
    words: Vec<Vec<u8>>,
    pattern: Option<Vec<char>>,
    /// English letters can be compared byte by byte, which is much faster.
    ascii: bool,
}

impl Query {
    pub fn new(text: &str) -> Query {
        let text = text.trim().to_lowercase();
        Query {
            ascii: text.is_ascii(),
            pattern: text.contains(['*', '?']).then(|| text.chars().collect()),
            words: text.split_whitespace().map(|w| w.as_bytes().to_vec()).collect(),
        }
    }

    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }

    pub fn run(&self, selection: &Selection) -> Vec<Hit> {
        let mut hits = Vec::new();
        let mut buffer = Vec::new();
        // Two scans can each hold the same folder; it is still one folder.
        let mut folders = HashSet::new();
        for part in &selection.parts {
            let index = part.index;
            for (id, dir) in index.dirs.iter().enumerate() {
                let id = id as u32;
                // A folder scanned by itself has its name in the scan around it.
                let name = if id == part.base { part.own_name() } else { Some(&*dir.name) };
                let Some(name) = name.filter(|_| part.has_dir(id)) else { continue };
                if self.matches(name, &mut buffer) && folders.insert(index.dir_path(id)) {
                    hits.push(Hit { path: index.dir_path(id), size: None, modified: NO_DATE });
                }
            }
            for file in part.files() {
                if self.matches(index.file_name(file), &mut buffer) {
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

    /// `buffer` is only there to be reused between names.
    fn matches(&self, name: &[u8], buffer: &mut Vec<u8>) -> bool {
        buffer.clear();
        if self.ascii && self.pattern.is_none() {
            buffer.extend(name.iter().map(u8::to_ascii_lowercase));
        } else {
            buffer.extend(String::from_utf8_lossy(name).to_lowercase().bytes());
        }
        match &self.pattern {
            Some(pattern) => {
                let name: Vec<char> = String::from_utf8_lossy(buffer).chars().collect();
                fits(pattern, &name)
            }
            None => self.words.iter().all(|word| contains(buffer, word)),
        }
    }
}

fn contains(name: &[u8], word: &[u8]) -> bool {
    let Some((&first, rest)) = word.split_first() else { return true };
    name.iter().enumerate().any(|(at, &b)| b == first && name[at + 1..].starts_with(rest))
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
