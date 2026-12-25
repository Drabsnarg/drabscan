//! Finds files and folders in the saved index, by name and by what they are.

use crate::clock;
use crate::index::{Index, NO_DATE, key};
use crate::kinds::{self, KINDS};
use crate::report::{AGES, DAY, NO_USABLE_DATE, Part, Selection, date};
use crate::text::{self, parse_days, parse_size};
use crate::volumes::is_inside;
use std::collections::{HashMap, HashSet};

#[derive(Debug, Clone)]
pub struct Hit {
    pub path: Vec<u8>,
    /// `None` for a folder.
    pub size: Option<u64>,
    /// How long the file says it is, when it takes less room than that.
    pub length: Option<u64>,
    /// Nanoseconds since 1970, or `NO_DATE`. For a folder, the latest change
    /// to a file in it, which only `Query::top` works out.
    pub modified: i64,
    /// All that a folder holds, which only `Query::top` works out.
    pub holds: Option<u64>,
    /// The codec of a media file, and otherwise empty. Only `Query::top` fills it in.
    pub codec: String,
}

/// The order `Query::top` gives its hits in. Folders always come first.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Order {
    #[default]
    Largest,
    Smallest,
    Newest,
    Oldest,
    Name,
    NameBack,
}

/// The first of the matches in an order, and how many there are in all.
pub struct Top {
    pub total: usize,
    pub hits: Vec<Hit>,
}

/// A match without its path, so that millions of them can be put in order.
struct Found<'a> {
    file: bool,
    size: u64,
    modified: i64,
    name: &'a [u8],
    part: u32,
    id: u32,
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
    /// Any of these will do, and none means any age.
    pub ages: Vec<Age>,
    /// Seconds since 1970 that a file must have changed at or after.
    pub from: Option<i64>,
    /// And before.
    pub until: Option<i64>,
    /// Any of these will do, and none means any codec.
    pub codecs: Vec<Codec>,
    /// Any of these rows of the type breakdown will do, and none means any type.
    pub types: Vec<String>,
    /// Only what is inside one of these folders.
    pub under: Vec<Vec<u8>>,
    /// Only what is directly in those folders, or with none chosen, directly in
    /// each folder that was scanned. Nothing from their subfolders.
    pub direct: bool,
    /// Only files that are in no project folder.
    pub loose: bool,
    /// Words that must be somewhere in the folder's path. Of each group, any
    /// one will do.
    pub path_words: Vec<Vec<String>>,
    /// Words that must not be in the name.
    pub exclude: Vec<String>,
    pub only: Option<Only>,
    /// Folders are wanted as well as files of the chosen types.
    pub folders_too: bool,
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
            || !self.under.is_empty()
            || self.direct
            || self.only.is_some()
            || !self.path_words.is_empty()
            || !self.exclude.is_empty()
    }

    /// Whether it asks something that only a file can answer.
    fn files_only(&self) -> bool {
        (!self.extensions.is_empty() && !self.folders_too)
            || self.min_size.is_some()
            || self.max_size.is_some()
            || !self.ages.is_empty()
            || self.from.is_some()
            || self.until.is_some()
            || !self.codecs.is_empty()
            || !self.types.is_empty()
            || self.loose
            || self.only == Some(Only::Files)
    }

    /// Takes in one typed filter such as `ext:mov`. `None` if it is just a word.
    fn read(&mut self, token: &str) -> Option<Result<(), String>> {
        let (name, value) = token.split_once(':')?;
        let value = value.trim();
        if !is_filter(token) {
            return None;
        }
        let name = name.to_ascii_lowercase();
        // Still being typed.
        if matches!(value, "" | ">" | "<" | "..") {
            return Some(Ok(()));
        }
        let lower = value.to_lowercase();
        let any = || lower.split(EITHER).filter(|v| !v.is_empty()).map(str::to_string);
        Some(match name.as_str() {
            "ext" => {
                let each = lower
                    .split([',', EITHER])
                    .map(|e| e.trim_start_matches(['*', '.']).to_string());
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
                    self.ages = vec![Age::Days { min, max }];
                })
            }
            "date" => clock::span(value).map(|(from, until)| {
                (self.from, self.until) = (from, until);
            }),
            "codec" => {
                self.codecs = any().map(Codec::Has).collect();
                Ok(())
            }
            "in" => {
                self.path_words.push(any().collect());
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
                _ => any().try_for_each(|asked| {
                    let kind = KINDS.iter().find(|(kind, _)| kind.eq_ignore_ascii_case(&asked));
                    let Some((kind, _)) = kind else {
                        let known = KINDS.map(|(kind, _)| kind.to_lowercase()).join(", ");
                        return Err(format!(
                            "\"{asked}\" is not a type. Try file, folder, {known}, or ext:{asked}."
                        ));
                    };
                    self.types.push(kind.to_string());
                    Ok(())
                }),
            },
        })
    }
}

/// Stands between words of which any one will do.
const EITHER: char = '|';

/// A word as it was typed.
#[derive(Default)]
struct Token {
    text: String,
    quoted: bool,
    /// Any one of this word and the one before it will do.
    either: bool,
}

/// Words split at spaces and bars, keeping what is inside quotes together. A
/// bar inside a filter such as `ext:mov|mxf` is left to the filter.
fn tokens(text: &str) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    let (mut token, mut inside) = (Token::default(), false);
    for c in text.chars() {
        let bar = c == EITHER && !inside && (token.quoted || !is_filter(&token.text));
        if c == '"' {
            inside = !inside;
            token.quoted |= token.text.is_empty();
        } else if bar || (c.is_whitespace() && !inside) {
            if token.text.is_empty() {
                // A bar with spaces around it still joins the words it is between.
                token = Token { either: token.either || bar, ..Token::default() };
            } else {
                out.push(std::mem::replace(&mut token, Token { either: bar, ..Token::default() }));
            }
        } else {
            token.text.push(c);
        }
    }
    if !token.text.is_empty() {
        out.push(token);
    }
    // A bar before the first word joins nothing.
    if let Some(first) = out.first_mut() {
        first.either = false;
    }
    out
}

const FILTERS: [&str; 7] = ["ext", "size", "age", "date", "codec", "in", "type"];

fn is_filter(text: &str) -> bool {
    text.split_once(':')
        .is_some_and(|(name, _)| FILTERS.iter().any(|f| f.eq_ignore_ascii_case(name)))
}

/// One thing asked of a name.
enum Term {
    /// It is somewhere in the name.
    Has(Vec<u8>),
    /// With `*` or `?`, it describes the whole name.
    Fits(Vec<char>),
}

/// Words that must all appear in a name, in any order, and filters. With `*`
/// or `?` the words describe the whole name instead. Of words joined by a bar
/// any one will do, and each of those is taken by itself.
pub struct Query {
    /// Of each group any one will do.
    groups: Vec<Vec<Term>>,
    patterns: bool,
    filter: Filter,
    problem: Option<String>,
    now: i64,
    /// English letters can be compared byte by byte, which is much faster.
    ascii: bool,
}

#[derive(Clone, Copy, PartialEq)]
enum Asked {
    Word,
    Excluded,
    Filter,
}

impl Query {
    pub fn new(text: &str) -> Query {
        Query::filtered(text, Filter::default(), text::now())
    }

    /// Typed filters are added to the ones given.
    pub fn filtered(text: &str, mut filter: Filter, now: i64) -> Query {
        let mut words: Vec<Vec<String>> = Vec::new();
        let mut problem = None;
        // A type that was typed says more than one chosen beforehand.
        let chosen = std::mem::take(&mut filter.extensions);
        let mut before = None;
        for Token { text, quoted, either } in tokens(text) {
            let excluded = text.strip_prefix('-').filter(|_| !quoted);
            let kind = match excluded {
                Some(_) => Asked::Excluded,
                None if !quoted && is_filter(&text) => Asked::Filter,
                None => Asked::Word,
            };
            if either && (kind == Asked::Filter || before == Some(Asked::Filter)) {
                problem = problem.or(Some("\"|\" goes between words, not beside a filter.".into()));
            }
            // What is joined to a word left out is left out as well.
            let kind =
                if either && before == Some(Asked::Excluded) { Asked::Excluded } else { kind };
            before = Some(kind);
            match kind {
                Asked::Filter => problem = problem.or(filter.read(&text).and_then(Result::err)),
                Asked::Excluded => {
                    let word = excluded.unwrap_or(&text);
                    if !word.is_empty() {
                        filter.exclude.push(word.to_string());
                    }
                }
                Asked::Word if either => match words.last_mut() {
                    Some(group) => group.push(text),
                    None => words.push(vec![text]),
                },
                Asked::Word => words.push(vec![text]),
            }
        }
        if filter.extensions.is_empty() {
            filter.extensions = chosen;
        }
        if !filter.match_case {
            words.iter_mut().flatten().for_each(|w| *w = w.to_lowercase());
            filter.exclude.iter_mut().for_each(|w| *w = w.to_lowercase());
        }
        let wild = |word: &String| word.contains(['*', '?']);
        let patterns = words.iter().flatten().any(wild);
        if patterns && words.iter().all(|group| group.len() == 1) {
            // Without a bar, all the words together are one pattern.
            words = vec![vec![words.concat().join(" ")]];
        }
        let every = || words.iter().flatten().chain(&filter.exclude);
        let ascii = every().all(|w| w.is_ascii());
        let term = |word: String| {
            if wild(&word) { Term::Fits(word.chars().collect()) } else { Term::Has(word.into()) }
        };
        let groups = words.into_iter().map(|g| g.into_iter().map(term).collect()).collect();
        Query { groups, patterns, ascii, filter, problem, now }
    }

    /// Why a typed filter could not be read.
    pub fn problem(&self) -> Option<&str> {
        self.problem.as_deref()
    }

    pub fn is_empty(&self) -> bool {
        self.groups.is_empty() && !self.filter.asks()
    }

    /// Every match, folders of each scan before its files.
    pub fn run(&self, selection: &Selection) -> Vec<Hit> {
        let mut hits = Vec::new();
        self.walk(selection, |found| {
            let index = selection.parts[found.part as usize].index;
            hits.push(if found.file {
                let file = found.id as usize;
                Hit {
                    path: index.file_path(file),
                    size: Some(found.size),
                    length: longer(index, file),
                    modified: found.modified,
                    holds: None,
                    codec: String::new(),
                }
            } else {
                Hit {
                    path: index.dir_path(found.id),
                    size: None,
                    length: None,
                    modified: NO_DATE,
                    holds: None,
                    codec: String::new(),
                }
            });
        });
        hits
    }

    /// The first `limit` matches in an order. Paths are only put together for
    /// those, so that asking for everything stays quick on millions of files.
    pub fn top(&self, selection: &Selection, order: Order, limit: usize) -> Top {
        // What each folder holds, and the latest change in it.
        let totals = totals(selection);
        let compare = |a: &Found, b: &Found| {
            let by_name = || {
                let a = a.name.iter().map(u8::to_ascii_lowercase);
                a.cmp(b.name.iter().map(u8::to_ascii_lowercase))
            };
            let asked = match order {
                Order::Largest => b.size.cmp(&a.size),
                Order::Smallest => a.size.cmp(&b.size),
                Order::Newest => b.modified.cmp(&a.modified),
                Order::Oldest => a.modified.cmp(&b.modified),
                Order::Name => by_name(),
                Order::NameBack => by_name().reverse(),
            };
            a.file.cmp(&b.file).then(asked).then_with(|| (a.part, a.id).cmp(&(b.part, b.id)))
        };
        // Only twice the limit is ever held, however many match.
        let keep = |all: &mut Vec<Found>| {
            if all.len() > limit {
                all.select_nth_unstable_by(limit, compare);
                all.truncate(limit);
            }
        };
        let (mut all, mut total) = (Vec::new(), 0);
        self.walk(selection, |mut found| {
            if !found.file {
                (found.size, found.modified) = totals[found.part as usize][found.id as usize];
            }
            total += 1;
            all.push(found);
            if all.len() >= limit.saturating_mul(2).max(64) {
                keep(&mut all);
            }
        });
        keep(&mut all);
        all.sort_unstable_by(compare);
        let hits = all
            .into_iter()
            .map(|found| {
                let index = selection.parts[found.part as usize].index;
                let id = found.id as usize;
                let (path, size, holds) = if found.file {
                    (index.file_path(id), Some(found.size), None)
                } else {
                    (index.dir_path(found.id), None, Some(found.size))
                };
                let media = found.file && index.files.codec[id] != crate::index::codec::NOT_MEDIA;
                let codec = if media { index.codec_label(id).to_string() } else { String::new() };
                let length = if found.file { longer(index, id) } else { None };
                Hit { path, size, length, modified: found.modified, holds, codec }
            })
            .collect();
        Top { total, hits }
    }

    fn walk<'s>(&self, selection: &'s Selection, mut take: impl FnMut(Found<'s>)) {
        if self.problem.is_some() {
            return;
        }
        let mut buffer = Vec::new();
        // Two scans can each hold the same folder; it is still one folder.
        let mut folders = HashSet::new();
        // Only scans that overlap can hold the same folder twice.
        let overlaps: Vec<bool> = selection
            .parts
            .iter()
            .enumerate()
            .map(|(at, part)| {
                let root = key(&part.index.root);
                selection.parts.iter().enumerate().any(|(other, p)| {
                    let theirs = key(&p.index.root);
                    other != at && (is_inside(&root, &theirs) || is_inside(&theirs, &root))
                })
            })
            .collect();
        let under: Vec<_> = self.filter.under.iter().map(|u| key(u)).collect();
        // The folders whose own contents are asked for, when nothing deeper is.
        let parents: HashSet<Vec<u8>> = match (self.filter.direct, under.is_empty()) {
            (false, _) => HashSet::new(),
            (true, true) => selection.views.iter().map(|v| key(v)).collect(),
            (true, false) => under.iter().cloned().collect(),
        };
        let directly_in = |folder: &[u8]| {
            // Elsewhere a backslash is an ordinary letter of a name.
            let separator = |b: &u8| *b == b'/' || (cfg!(windows) && *b == b'\\');
            parents.iter().any(|parent| {
                is_inside(folder, parent) && {
                    let below = &folder[parent.len()..];
                    let below =
                        below.strip_prefix(&below[..below.first().is_some_and(separator) as usize]);
                    below.is_some_and(|b| !b.is_empty() && !b.iter().any(separator))
                }
            })
        };
        for (at, part) in selection.parts.iter().enumerate() {
            let index: &'s Index = part.index;
            // Worked out once for each folder, not for each file in it.
            let allowed: Vec<bool> = (0..index.dirs.len() as u32)
                .map(|id| part.has_dir(id) && self.folder_allows(index, id, &under))
                .collect();
            if !self.filter.files_only() {
                for (id, dir) in index.dirs.iter().enumerate() {
                    let id = id as u32;
                    // A folder scanned by itself has its name in the scan around it.
                    let name: &'s [u8] = if id == part.base {
                        match part.own_name() {
                            Some(own) => own,
                            None => continue,
                        }
                    } else {
                        &dir.name
                    };
                    if !allowed[id as usize] {
                        continue;
                    }
                    if self.filter.direct {
                        if !directly_in(&key(&index.dir_path(id))) {
                            continue;
                        }
                    // A folder is not inside itself.
                    // One chosen inside another chosen one is listed all the same.
                    } else if !under.is_empty() {
                        let path = key(&index.dir_path(id));
                        let chosen = under.contains(&path);
                        if chosen && !under.iter().any(|u| *u != path && is_inside(&path, u)) {
                            continue;
                        }
                    }
                    if self.matches_either(name, || index.dir_path(id), &mut buffer)
                        && (!overlaps[at] || folders.insert(index.dir_path(id)))
                    {
                        take(Found {
                            file: false,
                            size: 0,
                            modified: NO_DATE,
                            name,
                            part: at as u32,
                            id,
                        });
                    }
                }
            }
            if self.filter.only == Some(Only::Folders) {
                continue;
            }
            let codecs = self.codecs(index);
            // Which folders' files are wanted, worked out once for each folder.
            let allowed: Vec<bool> = if self.filter.direct {
                (0..index.dirs.len() as u32)
                    .map(|id| allowed[id as usize] && parents.contains(&key(&index.dir_path(id))))
                    .collect()
            } else {
                allowed
            };
            // Whether files with an ending are of a type that is asked for.
            let mut types = HashMap::new();
            for file in part.files() {
                if allowed[index.files.dir[file] as usize]
                    && self.file_allows(part, file, &codecs)
                    && self.type_allows(index.file_name(file), &mut types)
                    && self.matches_file(index, file, &mut buffer)
                {
                    take(Found {
                        file: true,
                        size: index.files.size[file],
                        modified: index.files.modified[file],
                        name: index.file_name(file),
                        part: at as u32,
                        id: file as u32,
                    });
                }
            }
        }
    }

    fn folder_allows(&self, index: &Index, dir: u32, under: &[Vec<u8>]) -> bool {
        if under.is_empty() && self.filter.path_words.is_empty() {
            return true;
        }
        let path = index.dir_path(dir);
        let words = String::from_utf8_lossy(&path).to_lowercase();
        (under.is_empty() || under.iter().any(|u| is_inside(&key(&path), u)))
            && self.filter.path_words.iter().all(|g| g.iter().any(|w| words.contains(w.as_str())))
    }

    /// Which of this index's codec numbers are asked for.
    fn codecs(&self, index: &Index) -> Vec<bool> {
        if self.filter.codecs.is_empty() {
            return Vec::new();
        }
        let known = crate::index::codec::FIXED.len() + index.codecs.len();
        (0..known as u16)
            .map(|number| {
                let name = index.codec_name(number);
                self.filter.codecs.iter().any(|wanted| match wanted {
                    Codec::Is(whole) => name == whole,
                    Codec::Has(part) => name.to_lowercase().contains(part.as_str()),
                })
            })
            .collect()
    }

    fn file_allows(&self, part: &Part, file: usize, codecs: &[bool]) -> bool {
        let filter = &self.filter;
        let files = &part.index.files;
        let size = files.size[file];
        if filter.min_size.is_some_and(|least| size < least)
            || filter.max_size.is_some_and(|most| size > most)
            || (!filter.codecs.is_empty() && !codecs[files.codec[file] as usize])
            || (filter.loose && !part.is_top(files.dir[file]))
        {
            return false;
        }
        if !filter.ages.is_empty() {
            let days = date(files.modified[file])
                .map(|d| (self.now - d).div_euclid(DAY))
                .filter(|days| *days >= -1);
            let fits = |age: &Age| match (*age, days) {
                (Age::NoDate, None) => true,
                (Age::Days { min, max }, Some(days)) => days >= min && days < max,
                _ => false,
            };
            if !filter.ages.iter().any(fits) {
                return false;
            }
        }
        if filter.from.is_some() || filter.until.is_some() {
            let Some(changed) = date(files.modified[file]) else { return false };
            if filter.from.is_some_and(|from| changed < from)
                || filter.until.is_some_and(|until| changed >= until)
            {
                return false;
            }
        }
        if !filter.extensions.is_empty() {
            let name = String::from_utf8_lossy(part.index.file_name(file)).to_lowercase();
            let Some((_, extension)) = name.rsplit_once('.') else { return false };
            return filter.extensions.iter().any(|e| e == extension);
        }
        true
    }

    fn type_allows<'s>(&self, name: &'s [u8], known: &mut HashMap<Option<&'s [u8]>, bool>) -> bool {
        let wanted = &self.filter.types;
        wanted.is_empty() || {
            let ending = kinds::ending(name);
            *known.entry(ending).or_insert_with(|| wanted.contains(&kinds::of_ending(ending)))
        }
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
        } else if self.patterns {
            // A pattern such as `take*` describes a name, or a whole path.
            self.matches(name, buffer) || self.matches(&path(), buffer)
        } else {
            self.matches(&path(), buffer)
        }
    }

    /// `buffer` is only there to be reused between names.
    fn matches(&self, name: &[u8], buffer: &mut Vec<u8>) -> bool {
        if self.groups.is_empty() && self.filter.exclude.is_empty() {
            return true;
        }
        buffer.clear();
        if self.filter.match_case {
            buffer.extend_from_slice(name);
        } else if self.ascii && !self.patterns {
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
        let letters: Vec<char> = if self.patterns {
            String::from_utf8_lossy(buffer).chars().collect()
        } else {
            Vec::new()
        };
        self.groups.iter().all(|group| {
            group.iter().any(|term| match term {
                Term::Has(word) => has(word),
                Term::Fits(pattern) => fits(pattern, &letters),
            })
        })
    }
}

fn longer(index: &Index, file: usize) -> Option<u64> {
    Some(index.length(file)).filter(|&length| length > index.files.size[file])
}

/// What each folder holds and the latest change in it, by part and folder. A
/// folder that was scanned again by itself counts in the folders around it.
fn totals(selection: &Selection) -> Vec<Vec<(u64, i64)>> {
    let add = |total: &mut (u64, i64), more: (u64, i64)| {
        total.0 = total.0.saturating_add(more.0);
        total.1 = total.1.max(more.1);
    };
    let parts = &selection.parts;
    let mut totals: Vec<Vec<(u64, i64)>> = parts
        .iter()
        .map(|part| {
            let index = part.index;
            let mut totals = vec![(0u64, NO_DATE); index.dirs.len()];
            for file in part.files() {
                let more = (index.files.size[file], index.files.modified[file]);
                add(&mut totals[index.files.dir[file] as usize], more);
            }
            // Parents come before their children, so one pass backwards adds them up.
            for id in (1..index.dirs.len()).rev() {
                let more = totals[id];
                add(&mut totals[index.dirs[id].parent as usize], more);
            }
            totals
        })
        .collect();
    // The deepest first, so that each has all of its own before it is passed up.
    let paths: Vec<_> = parts.iter().map(|p| key(&p.index.dir_path(p.base))).collect();
    let mut deepest: Vec<usize> = (0..parts.len()).collect();
    deepest.sort_by_key(|&at| std::cmp::Reverse(paths[at].len()));
    for at in deepest {
        // The closest scan around this one.
        let around = (0..parts.len())
            .filter(|&other| paths[other].len() < paths[at].len())
            .filter(|&other| is_inside(&paths[at], &paths[other]))
            .max_by_key(|&other| paths[other].len());
        let Some(around) = around else { continue };
        let index = parts[around].index;
        let mut path = paths[at].clone();
        // Up to the nearest folder that the outer scan counts.
        let found = loop {
            if let Some(id) = index.find_dir(&path).filter(|&id| parts[around].has_dir(id)) {
                break Some(id);
            }
            let Some(cut) = path.iter().rposition(|&b| b == b'/' || b == b'\\') else {
                break None;
            };
            path.truncate(cut);
        };
        let Some(mut id) = found else { continue };
        let more = totals[at][parts[at].base as usize];
        loop {
            add(&mut totals[around][id as usize], more);
            if id == parts[around].base {
                break;
            }
            id = index.dirs[id as usize].parent;
        }
    }
    totals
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
