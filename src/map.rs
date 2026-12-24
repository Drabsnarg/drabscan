//! The scans as one tree of folders with their sizes, and the ring drawn from it.

use crate::index::{Index, key};
use crate::report::Selection;
use crate::text::printable;
use crate::volumes::is_inside;
use std::collections::HashMap;
use std::ops::Range;
use std::sync::Arc;

/// What one slice of the ring stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Item {
    Folder(usize),
    File {
        scan: usize,
        file: usize,
    },
    /// Everything in `folder` too small to draw on its own.
    Rest {
        folder: usize,
        count: u64,
    },
}

#[derive(Debug, Clone, Copy)]
pub struct Slice {
    /// 1 is the ring next to the centre.
    pub level: usize,
    /// Parts of a full turn, from 0 to 1.
    pub start: f64,
    pub end: f64,
    pub size: u64,
    pub item: Item,
    /// Which level 1 slice this is in, so that a branch can share a colour.
    pub top: usize,
}

#[derive(Default)]
struct Node {
    parent: Option<usize>,
    /// The name, or the whole path for a folder that was scanned.
    name: Vec<u8>,
    size: u64,
    files: u64,
    folders: Vec<usize>,
    /// The files directly in this folder, by scan.
    own: Vec<(usize, Range<usize>)>,
}

/// How many of the largest are drawn when thin ones make up most of a folder.
const AT_LEAST: usize = 120;
/// The least part of a turn that a scanned place gets among several, so that a
/// small one, such as a network share, can still be seen and clicked.
const PLACE: f64 = 0.015;

pub struct Map {
    scans: Arc<Vec<Index>>,
    /// Parents come before their children.
    nodes: Vec<Node>,
    /// The folders that stand for a scanned folder, whose name is a whole path.
    views: Vec<usize>,
}

/// What stays the same while one ring is worked out.
struct Ring {
    levels: usize,
    smallest: f64,
    slices: Vec<Slice>,
}

/// The part of a turn that each of these sizes gets. Every place has at least
/// `PLACE`, and the others share what is left in proportion.
fn places(sizes: &[u64]) -> Vec<f64> {
    let least = PLACE.min(1.0 / sizes.len() as f64);
    let mut small = vec![false; sizes.len()];
    loop {
        let floored = small.iter().filter(|&&s| s).count();
        let rest = 1.0 - least * floored as f64;
        let big: f64 = sizes.iter().zip(&small).filter(|p| !*p.1).map(|p| *p.0 as f64).sum();
        let mut again = false;
        for (at, &size) in sizes.iter().enumerate() {
            if !small[at] && rest * (size as f64 / big) < least {
                small[at] = true;
                again = true;
            }
        }
        if !again {
            let share = |(&size, &small): (&u64, &bool)| {
                if small { least } else { rest * (size as f64 / big) }
            };
            return sizes.iter().zip(&small).map(share).collect();
        }
    }
}

impl Map {
    pub fn new(scans: Arc<Vec<Index>>) -> Map {
        let mut map = Map { scans: scans.clone(), nodes: Vec::new(), views: Vec::new() };
        let selection = Selection::all(&scans);
        let alone = selection.views.len() == 1;
        if !alone {
            map.nodes.push(Node::default());
        }
        for view in &selection.views {
            let id = map.nodes.len();
            let parent = (!alone).then_some(0);
            map.nodes.push(Node { parent, name: view.clone(), ..Node::default() });
            if !alone {
                map.nodes[0].folders.push(id);
            }
            map.views.push(id);
        }
        // Two scans can hold the same folder, which is still one folder here.
        let mut children = HashMap::new();
        for part in &selection.parts {
            let index = part.index;
            let scan = scans.iter().position(|i| std::ptr::eq(i, index)).unwrap_or(0);
            let mut node_of = vec![None; index.dirs.len()];
            let mut base = map.views[part.view];
            for name in &part.lead {
                base = map.child(&mut children, base, name);
            }
            node_of[part.base as usize] = Some(base);
            for (id, dir) in index.dirs.iter().enumerate().skip(part.base as usize + 1) {
                if part.has_dir(id as u32)
                    && let Some(parent) = node_of[dir.parent as usize]
                {
                    node_of[id] = Some(map.child(&mut children, parent, &dir.name));
                }
            }
            let mut start = 0;
            for run in index.files.dir.chunk_by(|a, b| a == b) {
                let range = start..start + run.len();
                start = range.end;
                if let Some(node) = node_of[run[0] as usize] {
                    let node = &mut map.nodes[node];
                    for file in range.clone() {
                        node.size = node.size.saturating_add(index.files.size[file]);
                    }
                    node.files += range.len() as u64;
                    node.own.push((scan, range));
                }
            }
        }
        for id in (1..map.nodes.len()).rev() {
            let (size, files) = (map.nodes[id].size, map.nodes[id].files);
            if let Some(parent) = map.nodes[id].parent {
                let parent = &mut map.nodes[parent];
                parent.size = parent.size.saturating_add(size);
                parent.files += files;
            }
        }
        map
    }

    fn child(
        &mut self,
        children: &mut HashMap<(usize, Vec<u8>), usize>,
        parent: usize,
        name: &[u8],
    ) -> usize {
        *children.entry((parent, key(name))).or_insert_with(|| {
            let id = self.nodes.len();
            let node = Node { parent: Some(parent), name: name.to_vec(), ..Node::default() };
            self.nodes.push(node);
            self.nodes[parent].folders.push(id);
            id
        })
    }

    pub fn scans(&self) -> &Arc<Vec<Index>> {
        &self.scans
    }

    pub fn size(&self, folder: usize) -> u64 {
        self.nodes.get(folder).map_or(0, |n| n.size)
    }

    pub fn files(&self, folder: usize) -> u64 {
        self.nodes.get(folder).map_or(0, |n| n.files)
    }

    pub fn parent(&self, folder: usize) -> Option<usize> {
        self.nodes.get(folder)?.parent
    }

    pub fn folders(&self, folder: usize) -> impl Iterator<Item = usize> {
        self.nodes.get(folder).into_iter().flat_map(|n| n.folders.iter().copied())
    }

    pub fn name(&self, folder: usize) -> String {
        match self.nodes.get(folder) {
            Some(node) if !node.name.is_empty() => printable(&node.name),
            _ => "All scans".into(),
        }
    }

    /// `None` for the centre that stands for several scans.
    pub fn path(&self, folder: usize) -> Option<Vec<u8>> {
        let mut names = Vec::new();
        let mut at = folder;
        while !self.views.contains(&at) {
            let node = self.nodes.get(at)?;
            names.push(&*node.name);
            at = node.parent?;
        }
        let mut path = self.nodes.get(at)?.name.clone();
        let separator = self.scans.first()?.separator();
        for name in names.iter().rev() {
            if path.last() != Some(&separator) {
                path.push(separator);
            }
            path.extend_from_slice(name);
        }
        Some(path)
    }

    /// The folder with this path, as `path` gives it.
    pub fn find(&self, path: &[u8]) -> Option<usize> {
        let wanted = key(path);
        let here = |folder: usize| self.path(folder).map(|p| key(&p));
        let around = |f: &usize| here(*f).is_some_and(|p| is_inside(&wanted, &p));
        let mut at = self.views.iter().copied().find(around)?;
        while here(at)? != wanted {
            at = self.folders(at).find(around)?;
        }
        Some(at)
    }

    pub fn item_name(&self, item: Item) -> String {
        match item {
            Item::Folder(folder) => self.name(folder),
            Item::File { scan, file } => printable(self.scans[scan].file_name(file)),
            Item::Rest { count, .. } => crate::text::count(count, "smaller item"),
        }
    }

    /// For the rest of a folder, the folder.
    pub fn item_path(&self, item: Item) -> Option<Vec<u8>> {
        match item {
            Item::Folder(folder) | Item::Rest { folder, .. } => self.path(folder),
            Item::File { scan, file } => Some(self.scans[scan].file_path(file)),
        }
    }

    /// The slices around `focus`, `levels` rings deep. What would be thinner
    /// than `smallest` of a turn is put together in one slice, unless that would
    /// hide most of the first ring.
    pub fn arcs(&self, focus: usize, levels: usize, smallest: f64) -> Vec<Slice> {
        let mut ring = Ring { levels, smallest, slices: Vec::new() };
        if self.size(focus) > 0 {
            self.fill(&mut ring, focus, 1, (0.0, 1.0), None);
        }
        ring.slices
    }

    /// This folder's slices go from `from.0` over `from.1` of a turn.
    fn fill(
        &self,
        ring: &mut Ring,
        folder: usize,
        level: usize,
        from: (f64, f64),
        top: Option<usize>,
    ) {
        let node = &self.nodes[folder];
        let (start, span) = from;
        let total = node.size.max(1) as f64;
        let turn = |size: u64| span * (size as f64 / total);
        // The centre of several scans: its folders are the places scanned.
        let several = !self.views.contains(&folder) && node.parent.is_none();
        let mut items = Vec::new();
        let (mut rest, mut rest_count) = (0u64, 0u64);
        // The first ring is sorted whole, in case nearly all of it is thin.
        let thinnest = if level == 1 { 0.0 } else { ring.smallest };
        let mut keep = |size: u64, item: Item| {
            if size > 0 && (several || turn(size) >= thinnest) {
                items.push((size, item));
            } else if size > 0 {
                rest = rest.saturating_add(size);
                rest_count += 1;
            }
        };
        for &child in &node.folders {
            keep(self.nodes[child].size, Item::Folder(child));
        }
        for (scan, range) in &node.own {
            for file in range.clone() {
                keep(self.scans[*scan].files.size[file], Item::File { scan: *scan, file });
            }
        }
        items.sort_by_key(|&(size, _)| std::cmp::Reverse(size));
        if level == 1 && !several {
            let mut wide = items.partition_point(|&(size, _)| turn(size) >= ring.smallest);
            // Hundreds of folders of a like size would otherwise be one grey band.
            let shown = items[..wide].iter().fold(0u64, |sum, &(size, _)| sum.saturating_add(size));
            if turn(shown) < 0.5 {
                wide = wide.max(AT_LEAST.min(items.len()));
            }
            for (size, _) in items.split_off(wide) {
                rest = rest.saturating_add(size);
                rest_count += 1;
            }
        }
        if rest_count > 0 {
            items.push((rest, Item::Rest { folder, count: rest_count }));
        }
        let widths: Vec<f64> = if several {
            places(&items.iter().map(|&(size, _)| size).collect::<Vec<_>>())
        } else {
            items.iter().map(|&(size, _)| turn(size)).collect()
        };
        let mut at_turn = start;
        for (at, ((size, item), width)) in items.into_iter().zip(widths).enumerate() {
            let top = top.unwrap_or(at);
            let end = at_turn + width;
            ring.slices.push(Slice { level, start: at_turn, end, size, item, top });
            if let Item::Folder(child) = item
                && level < ring.levels
            {
                self.fill(ring, child, level + 1, (at_turn, width), Some(top));
            }
            at_turn = end;
        }
    }
}
