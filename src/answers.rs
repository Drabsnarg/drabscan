//! The answers of the command line as JSON, for other programs. Each has a
//! `format` number, which goes up when a field changes its meaning or goes
//! away, and not when one is added.
//!
//! Such an answer may be passed on, to an AI for one. So a network drive that
//! nobody picked is counted here and never named; only `drives`, which is asked
//! for the list itself, names them.

use super::{Breakdown, Failure};
use drabscan::duplicates::Found;
use drabscan::index::{NO_DATE, Store};
use drabscan::job::{self, Status};
use drabscan::json::Json;
use drabscan::media::details;
use drabscan::report::{self, Row, Selection};
use drabscan::search::{Order, Query};
use drabscan::text;
use drabscan::volumes::Volumes;
use std::io::Write;
use std::path::PathBuf;

const FORMAT: u32 = 1;

fn print(
    command: &str,
    more: Vec<(&'static str, Json)>,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let mut fields = vec![
        ("drabscan", env!("CARGO_PKG_VERSION").into()),
        ("format", FORMAT.into()),
        ("command", command.into()),
    ];
    fields.extend(more);
    Ok(writeln!(out, "{}", Json::Object(fields))?)
}

/// `2026-12-24T18:00:00Z`.
fn moment(seconds: i64) -> Json {
    Json::Text(text::utc(seconds).replace(' ', "T") + "Z")
}

/// What an answer is about, how old it is, and what it leaves out.
pub struct About<'a> {
    chosen: &'a Selection<'a>,
    fields: Vec<(&'static str, Json)>,
}

impl<'a> About<'a> {
    pub fn of(chosen: &'a Selection<'a>, volumes: &Volumes, picked_one: bool) -> About<'a> {
        let gaps = report::gaps(chosen, volumes, picked_one);
        let scan = |part: &report::Part| {
            Json::Object(vec![
                ("path", (&*part.index.dir_path(part.base)).into()),
                ("scanned_at", moment(part.index.scanned_at)),
                ("network", part.index.network.into()),
                ("stopped_early", part.index.interrupted.into()),
                ("sizes_outdated", gaps.full_lengths.contains(&part.index.root).into()),
            ])
        };
        let note = |note: &report::Note| {
            Json::Object(vec![
                ("path", (&*note.path).into()),
                ("scanned_at", moment(note.scanned_at)),
                ("why", note.why.short().into()),
            ])
        };
        let not_counted = Json::Object(vec![
            ("unread_folders", gaps.unread.into()),
            ("online_only_folders", gaps.online_only.into()),
            ("network_drives", gaps.network.len().into()),
            ("bytes_taking_no_room", gaps.no_room.into()),
        ]);
        let fields = vec![
            ("scans", chosen.parts.iter().map(scan).collect()),
            ("notes", chosen.notes.iter().map(note).collect()),
            ("not_counted", not_counted),
        ];
        About { chosen, fields }
    }
}

fn row(row: &Row) -> Json {
    Json::Object(vec![
        ("name", (&*row.name).into()),
        ("path", row.path.as_deref().into()),
        ("bytes", row.size.into()),
        ("length", row.length.into()),
        ("files", row.files.into()),
        ("last_change", row.newest.map(moment).into()),
        ("incomplete", row.incomplete.into()),
        ("other", row.other.into()),
    ])
}

/// The first rows, and the sum of those that are left out.
fn rows(all: &[Row], limit: usize) -> Json {
    let shown = if limit == 0 { all.len() } else { limit.min(all.len()) };
    let rest = &all[shown..];
    let left_out = Json::Object(vec![
        ("rows", rest.len().into()),
        ("bytes", rest.iter().fold(0u64, |sum, r| sum.saturating_add(r.size)).into()),
        ("files", rest.iter().map(|r| r.files).sum::<u64>().into()),
    ]);
    Json::Object(vec![("rows", all[..shown].iter().map(row).collect()), ("left_out", left_out)])
}

pub fn drives(store: &Store, volumes: &Volumes, out: &mut impl Write) -> Result<(), Failure> {
    let (indexes, _) = store.load_all()?;
    let drive = |drive: job::DriveRow| {
        let (status, at) = match drive.status {
            Status::Scanned(at) => ("scanned", Some(moment(at))),
            Status::Partly => ("partly scanned", None),
            Status::NotScanned => ("not scanned", None),
        };
        Json::Object(vec![
            ("path", drive.path.as_os_str().as_encoded_bytes().into()),
            ("kind", if drive.network { "network" } else { "local" }.into()),
            ("source", (&*drive.source).into()),
            ("status", status.into()),
            ("scanned_at", at.into()),
            ("free_bytes", drive.room.map(|r| r.free).into()),
            ("total_bytes", drive.room.map(|r| r.total).into()),
        ])
    };
    let list = job::drive_list(&indexes, volumes).into_iter().map(drive).collect();
    print("drives", vec![("drives", list)], out)
}

pub fn report(
    about: About,
    by: Option<Breakdown>,
    depth: u32,
    limit: usize,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let (chosen, mut fields) = (about.chosen, about.fields);
    let (total, files) = chosen.total();
    fields.extend([("total_bytes", total.into()), ("files", files.into())]);
    let wanted = |b: Breakdown| by.is_none_or(|only| only == b);
    if wanted(Breakdown::Codec) {
        fields.push(("by_codec", rows(&report::by_codec(chosen), limit)));
    }
    if wanted(Breakdown::Type) {
        fields.push(("by_type", rows(&report::by_type(chosen), limit)));
    }
    if wanted(Breakdown::Project) {
        fields.push(("by_project", rows(&report::by_project(chosen, depth), limit)));
    }
    if wanted(Breakdown::Age) {
        fields.push(("by_age", rows(&report::by_age(chosen, text::now()), 0)));
    }
    print("report", fields, out)
}

pub fn archive(
    about: About,
    free: u64,
    idle: i64,
    depth: u32,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let plan = report::archive(about.chosen, depth, free, idle, text::now());
    let mut fields = about.fields;
    fields.extend([
        ("target_bytes", free.into()),
        ("idle_days", idle.into()),
        ("enough", plan.enough.into()),
        ("bytes", plan.size.into()),
        ("projects", plan.projects.iter().map(row).collect()),
    ]);
    print("archive", fields, out)
}

pub fn find(
    about: About,
    query: &Query,
    limit: usize,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let limit = if limit == 0 { usize::MAX } else { limit };
    let top = query.top(about.chosen, Order::Largest, limit);
    let hit = |hit: &drabscan::search::Hit| {
        let changed = (hit.modified != NO_DATE).then(|| hit.modified.div_euclid(1_000_000_000));
        let bytes = hit.size.or(hit.holds);
        Json::Object(vec![
            ("path", (&*hit.path).into()),
            ("folder", hit.size.is_none().into()),
            ("bytes", bytes.into()),
            ("length", hit.length.or(hit.size).into()),
            ("last_change", changed.map(moment).into()),
            ("codec", Some(&*hit.codec).filter(|codec| !codec.is_empty()).into()),
        ])
    };
    let mut fields = about.fields;
    fields.push(("found", top.total.into()));
    fields.push(("hits", top.hits.iter().map(hit).collect()));
    print("find", fields, out)
}

/// Files on network drives that nobody named are counted and not listed.
pub fn duplicates(
    about: About,
    found: &Found,
    limit: usize,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let all = &found.groups;
    let shown = if limit == 0 { all.len() } else { limit.min(all.len()) };
    let copy = |copy: &drabscan::duplicates::Copy| {
        let changed = (copy.modified != NO_DATE).then(|| copy.modified.div_euclid(1_000_000_000));
        Json::Object(vec![
            ("path", (&*copy.path).into()),
            ("last_change", changed.map(moment).into()),
            ("more_names", copy.more_names.into()),
        ])
    };
    let group = |group: &drabscan::duplicates::Group| {
        Json::Object(vec![
            ("bytes_each", group.length.into()),
            ("extra_bytes", group.extra().into()),
            ("copies", group.copies.iter().map(copy).collect()),
        ])
    };
    let unread = |(path, reason): &(Vec<u8>, String)| {
        Json::Object(vec![("path", (&**path).into()), ("reason", (&**reason).into())])
    };
    let not_compared = Json::Object(vec![
        ("on_network_drives", found.network.into()),
        ("online_only", found.online_only.into()),
        ("unread", found.unread.iter().map(unread).collect()),
    ]);
    let mut fields = about.fields;
    fields.extend([
        ("photos_only", found.photos_only.into()),
        ("files", found.files.into()),
        ("found", all.len().into()),
        ("extra_bytes", found.extra().into()),
        ("groups", all[..shown].iter().map(group).collect()),
        ("not_compared", not_compared),
    ]);
    print("duplicates", fields, out)
}

pub fn unread(about: About, out: &mut impl Write) -> Result<(), Failure> {
    let parts = about.chosen.parts.iter();
    let folders = parts.flat_map(|part| {
        part.index.unread.iter().filter(|u| part.has_dir(u.dir)).map(|u| {
            Json::Object(vec![("path", (&*u.path).into()), ("reason", (&*u.reason).into())])
        })
    });
    let folders = folders.collect();
    let mut fields = about.fields;
    fields.push(("folders", folders));
    print("unread", fields, out)
}

/// One entry for each file asked about. One that could not be read says why.
pub fn info(files: &[PathBuf], out: &mut impl Write) -> Result<(), Failure> {
    let one = |path: &PathBuf| {
        let (found, problem) = match details::of_file(path) {
            Ok(Some(found)) => (found.json(), None),
            Ok(None) => (Vec::new(), Some("not a video or sound file drabscan knows".into())),
            Err(e) => (Vec::new(), Some(e.to_string())),
        };
        let mut fields = vec![
            ("path", path.as_os_str().as_encoded_bytes().into()),
            ("problem", problem.as_deref().into()),
        ];
        fields.extend(found);
        Json::Object(fields)
    };
    print("info", vec![("files", files.iter().map(one).collect())], out)
}
