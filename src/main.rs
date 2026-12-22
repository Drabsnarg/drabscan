//! The command line.

use clap::{Parser, Subcommand, ValueEnum};
use drabscan::index::{Index, NO_DATE, SkipReason, Store};
use drabscan::log::Log;
use drabscan::report::{self, Row, Selection, Why};
use drabscan::scan::{self, Options, Progress};
use drabscan::search::Query;
use drabscan::text::{self, age, count, number, printable, size};
use drabscan::volumes::{Kind, Volumes, Watcher, plain_bytes, resolve};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Mutex;

/// Shows what is using your disk space, by codec, project and age.
///
/// Scan a folder or drive once, then ask questions about it. Answers come from
/// the saved scan, so they are quick and do not touch the drive again.
/// drabscan never changes, moves or deletes your files, and it never scans a
/// network drive unless you pick it.
#[derive(Parser)]
#[command(version, arg_required_else_help = true)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Keep saved scans in this folder instead of the usual place
    #[arg(long, global = true, value_name = "FOLDER")]
    data: Option<PathBuf>,
}

#[derive(Subcommand)]
enum Command {
    /// List this computer's drives and whether each has been scanned
    Drives,
    /// Scan a folder, a drive or a network share, and save the result
    Scan {
        /// What to scan. Naming a network drive here is what picks it
        path: Option<PathBuf>,
        /// Open every media file again, even those that look unchanged
        #[arg(long)]
        recheck: bool,
        /// How many folders or files to read at once
        #[arg(long, default_value_t = 8, value_parser = clap::value_parser!(u16).range(1..=64))]
        readers: u16,
        /// Accept the result even if a folder that had files is now empty
        #[arg(long)]
        replace: bool,
    },
    /// Show space by codec, project and age
    Report {
        /// A scanned folder, or any folder inside one [default: everything scanned]
        path: Option<PathBuf>,
        /// Show only one breakdown
        #[arg(long)]
        by: Option<Breakdown>,
        /// How many folders down a project is
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        depth: u32,
        /// How many rows to show in each breakdown. 0 shows all
        #[arg(long, default_value_t = 20)]
        limit: usize,
    },
    /// Suggest which projects to archive to free some space
    Archive {
        /// How much to free, such as 500GB or 10TB
        #[arg(value_parser = text::parse_size)]
        free: u64,
        /// A scanned folder, or any folder inside one [default: everything scanned]
        path: Option<PathBuf>,
        /// Leave out projects changed more recently than this
        #[arg(long, default_value = "6m", value_parser = text::parse_days)]
        idle: i64,
        /// How many folders down a project is
        #[arg(long, default_value_t = 1, value_parser = clap::value_parser!(u32).range(1..))]
        depth: u32,
    },
    /// Find files and folders by name
    Find {
        /// Words that must all be in the name, or a pattern such as "*.mov"
        #[arg(required = true)]
        name: Vec<String>,
        /// Look only in this folder
        #[arg(long = "in", value_name = "PATH")]
        path: Option<PathBuf>,
        /// How many results to show, largest first. 0 shows all
        #[arg(long, default_value_t = 100)]
        limit: usize,
    },
    /// List every folder that could not be read
    Unread {
        /// A scanned folder, or any folder inside one [default: everything scanned]
        path: Option<PathBuf>,
    },
}

#[derive(Clone, Copy, PartialEq, ValueEnum)]
enum Breakdown {
    Codec,
    Project,
    Age,
}

/// An error that is the user's to fix, or one from the system.
enum Failure {
    Message(String),
    Usage(String),
    Output(io::Error),
}

impl From<io::Error> for Failure {
    fn from(error: io::Error) -> Failure {
        Failure::Output(error)
    }
}

fn fail<T>(message: impl Into<String>) -> Result<T, Failure> {
    Err(Failure::Message(message.into()))
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    let mut out = io::BufWriter::new(io::stdout().lock());
    let result = run(cli, &mut out).and_then(|()| Ok(out.flush()?));
    let (code, message) = match result {
        Ok(()) => return ExitCode::SUCCESS,
        // Whoever was reading, such as `head`, has seen enough.
        Err(Failure::Output(e)) if e.kind() == io::ErrorKind::BrokenPipe => {
            return ExitCode::SUCCESS;
        }
        Err(Failure::Output(e)) => (1, e.to_string()),
        Err(Failure::Message(m)) => (1, m),
        Err(Failure::Usage(m)) => (2, m),
    };
    let _ = writeln!(io::stderr(), "{message}");
    ExitCode::from(code)
}

fn run(cli: Cli, out: &mut impl Write) -> Result<(), Failure> {
    let Some(folder) = cli.data.or_else(Store::default_folder) else {
        return fail("There is no home folder to keep scans in. Choose one with --data.");
    };
    let store = Store { folder };
    let volumes = match Volumes::current() {
        Ok(volumes) => volumes,
        // Without this list a network drive could be scanned by accident.
        Err(e) => return fail(format!("The system did not say which drives it has: {e}")),
    };
    match cli.command {
        Command::Drives => drives(&store, &volumes, out),
        Command::Scan { path: Some(path), recheck, readers, replace } => {
            let log = Log::new(store.folder.clone());
            let result = run_scan(&store, &log, &path, recheck, readers as usize, replace, out);
            if let Err(Failure::Message(reason)) = &result {
                logged(log.failed(reason));
            }
            result
        }
        Command::Scan { path: None, .. } => {
            let mut list = Vec::new();
            drives(&store, &volumes, &mut list)?;
            Err(Failure::Usage(format!(
                "Pick what to scan, for example: drabscan scan {}\n\n{}",
                if cfg!(windows) { r"D:\" } else { "/path/to/folder" },
                String::from_utf8_lossy(&list).trim_end()
            )))
        }
        Command::Report { path, by, depth, limit } => {
            let indexes = load(&store)?;
            let chosen = select(&indexes, &volumes, path.as_deref())?;
            print_report(&chosen, by, depth, limit, out)?;
            print_gaps(&chosen, &volumes, path.is_some(), out)
        }
        Command::Archive { free, path, idle, depth } => {
            let indexes = load(&store)?;
            let chosen = select(&indexes, &volumes, path.as_deref())?;
            print_archive(&chosen, free, idle, depth, out)?;
            print_gaps(&chosen, &volumes, path.is_some(), out)
        }
        Command::Find { name, path, limit } => {
            let query = Query::new(&name.join(" "));
            if query.is_empty() {
                return Err(Failure::Usage("Give at least one word to look for.".into()));
            }
            let indexes = load(&store)?;
            let chosen = select(&indexes, &volumes, path.as_deref())?;
            print_hits(&chosen, &query, limit, out)?;
            print_gaps(&chosen, &volumes, path.is_some(), out)
        }
        Command::Unread { path } => {
            let indexes = load(&store)?;
            print_unread(&select(&indexes, &volumes, path.as_deref())?, out)
        }
    }
}

// ---------------------------------------------------------------- drives

fn drives(store: &Store, volumes: &Volumes, out: &mut impl Write) -> Result<(), Failure> {
    let (indexes, _) = store.load_all()?;
    let now = text::now();
    let mut rows = Vec::new();
    for drive in volumes.drives.iter().filter(|d| d.kind != Kind::System) {
        let path = drive.path.as_os_str().as_encoded_bytes();
        let on_drive = |i: &&Index| {
            volumes.containing(&stored_path(&i.typed)).or(volumes.containing(&stored_path(&i.root)))
                == Some(drive)
        };
        let status = match indexes.iter().find(|i| i.covers(path)) {
            Some(index) => format!("scanned {}", age(now, index.scanned_at)),
            None if indexes.iter().any(|i| on_drive(&i)) => "partly scanned".into(),
            None => "not scanned".into(),
        };
        let kind = if drive.kind == Kind::Network { "network" } else { "local" };
        rows.push([printable(path), kind.into(), status, printable(drive.source.as_bytes())]);
    }
    let width = |at: usize| rows.iter().map(|r| r[at].chars().count()).max().unwrap_or(0);
    let widths = [width(0), width(1), width(2)];
    for [path, kind, status, source] in &rows {
        let line = format!(
            "{path:<0$}  {kind:<1$}  {status:<2$}  {source}",
            widths[0], widths[1], widths[2]
        );
        writeln!(out, "{}", line.trim_end())?;
    }
    if rows.iter().any(|r| r[1] == "network") {
        writeln!(out, "\nA network drive is scanned only when you name it: drabscan scan <drive>")?;
    }
    Ok(())
}

/// Only for comparing: a name that is not valid text loses some detail here.
fn stored_path(path: &[u8]) -> PathBuf {
    PathBuf::from(&*String::from_utf8_lossy(path))
}

// ------------------------------------------------------------------ scan

/// A log that cannot be written is worth a word, but not a failed scan.
fn logged(result: io::Result<()>) {
    if let Err(e) = result {
        let _ = writeln!(io::stderr(), "Could not write to the log: {e}");
    }
}

fn run_scan(
    store: &Store,
    log: &Log,
    typed: &Path,
    recheck: bool,
    readers: usize,
    replace: bool,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let shown = printable(typed.as_os_str().as_encoded_bytes());
    // Watching starts before the list is read, so no change can fall in between.
    let watched = Watcher::new().and_then(|watcher| Ok((watcher, Volumes::current()?)));
    let (watcher, volumes) = match watched {
        Ok((watcher, volumes)) => (Mutex::new(watcher), &volumes.clone()),
        Err(e) => return fail(format!("The system did not say which drives it has: {e}")),
    };
    let root = match resolve(typed) {
        Ok(root) => root,
        Err(e) => return fail(format!("Cannot open {shown}: {e}")),
    };
    if volumes.is_network(&root) {
        writeln!(out, "Scanning {shown}, a network drive, because you picked it.")?;
        out.flush()?;
    }
    let root_bytes = root.as_os_str().as_encoded_bytes();
    let saved = store.file_for(root_bytes);
    let old = match Index::load(&saved) {
        Ok(index) => Some(index),
        Err(e) if e.kind() == io::ErrorKind::NotFound => None,
        Err(e) if e.kind() == io::ErrorKind::Unsupported => {
            return fail(format!(
                "Cannot scan {shown}: {e}. Use that version, or --data for a separate place."
            ));
        }
        Err(e) => {
            writeln!(out, "Starting over: {e}.")?;
            None
        }
    };
    // The folder a share is mounted on stays when the share goes, and looks empty.
    let advice = "The previous scan is kept. If this is right, scan again with --replace";
    if !replace && old.as_ref().is_some_and(|i| i.network) && !volumes.is_network(&root) {
        return fail(format!(
            "{shown} was a network drive before and is not connected now. {advice}."
        ));
    }
    store.remove_leftovers();
    logged(log.started(&plain_bytes(&root)));
    let typed = std::path::absolute(typed).unwrap_or(root.clone());

    let show_progress = io::stderr().is_terminal();
    let mut progress = |now: Progress| {
        let line = match now {
            Progress::Listing { files, size: bytes } => {
                format!("Listing files: {}, {}", number(files as u64), size(bytes))
            }
            Progress::ReadingCodecs { done, total } => {
                format!("Reading codecs: {} of {}", number(done as u64), number(total as u64))
            }
        };
        let _ = write!(io::stderr(), "\r{line:<60}");
    };
    // Losing one of these saves costs nothing yet, and the last one reports its error.
    let mut checkpoint = |index: &Index| drop(store.save(index));
    let result = scan::run(Options {
        typed: &typed,
        changes: Some(&|| watcher.lock().unwrap().changed()),
        old: old.as_ref(),
        recheck,
        readers,
        checkpoint: Some(&mut checkpoint),
        progress: show_progress.then_some(&mut progress),
        ..Options::new(&root, volumes)
    });
    if show_progress {
        let _ = write!(io::stderr(), "\r{:<60}\r", "");
    }
    let (index, summary) = match result {
        Ok(done) => done,
        Err(e) => {
            let kept = if old.is_some() { " The previous scan is kept." } else { "" };
            return fail(format!("Cannot scan {shown}: {e}.{kept}"));
        }
    };
    if !replace && index.files.is_empty() && old.is_some_and(|i| !i.files.is_empty()) {
        return fail(format!("{shown} had files before and is empty now. {advice}."));
    }
    if let Err(e) = store.save(&index) {
        return fail(format!(
            "The scan worked but could not be saved in {}: {e}",
            store.folder.display()
        ));
    }

    logged(log.finished(&index, summary.opened));

    writeln!(
        out,
        "{}, {} in {}.",
        count(index.files.len() as u64, "file"),
        exact_size(index.total_size()),
        count(index.dirs.len() as u64, "folder")
    )?;
    writeln!(
        out,
        "Opened {} to read the codec, {} unchanged since the last scan.",
        count(summary.opened as u64, "media file"),
        number(summary.reused as u64)
    )?;
    if index.links > 0 {
        writeln!(out, "Links not followed: {}", number(index.links))?;
    }
    print_gaps(&Selection::whole(&index), volumes, true, out)?;
    writeln!(out, "\nNext: drabscan report")?;
    Ok(())
}

// --------------------------------------------------------------- answers

fn load(store: &Store) -> Result<Vec<Index>, Failure> {
    let (indexes, problems) = store.load_all()?;
    for problem in &problems {
        let _ = writeln!(io::stderr(), "Ignored {problem}. Scan that folder again.");
    }
    if indexes.is_empty() {
        return fail("Nothing has been scanned yet. Start with: drabscan scan <folder>");
    }
    Ok(indexes)
}

fn select<'a>(
    indexes: &'a [Index],
    volumes: &Volumes,
    path: Option<&Path>,
) -> Result<Selection<'a>, Failure> {
    let Some(path) = path else { return Ok(Selection::all(indexes)) };
    let at = |path: &Path| Selection::at(indexes, path.as_os_str().as_encoded_bytes());
    let full = std::path::absolute(path).unwrap_or(path.into());
    // By name first, and on a network drive only by name: resolving the path
    // would contact the server.
    let found = at(&full)
        .or_else(|| if volumes.is_network(&full) { None } else { at(&resolve(path).ok()?) });
    match found {
        Some(selection) => Ok(selection),
        None => {
            let shown = printable(path.as_os_str().as_encoded_bytes());
            fail(format!("{shown} is not in any scan. Scan it first: drabscan scan <folder>"))
        }
    }
}

fn exact_size(bytes: u64) -> String {
    if bytes < 1000 { size(bytes) } else { format!("{} ({} bytes)", size(bytes), number(bytes)) }
}

fn print_report(
    chosen: &Selection,
    by: Option<Breakdown>,
    depth: u32,
    limit: usize,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let now = text::now();
    for part in &chosen.parts {
        let path = printable(&part.index.dir_path(part.base));
        writeln!(out, "{path}, scanned {}", age(now, part.index.scanned_at))?;
    }
    let (total, files) = chosen.total();
    writeln!(out, "Total: {} in {}", exact_size(total), count(files, "file"))?;
    let wanted = |b: Breakdown| by.is_none_or(|only| only == b);
    if wanted(Breakdown::Codec) {
        table("By codec", report::by_codec(chosen), total, limit, None, out)?;
    }
    if wanted(Breakdown::Project) {
        table("By project", report::by_project(chosen, depth), total, limit, Some(now), out)?;
    }
    if wanted(Breakdown::Age) {
        table("By age of last change", report::by_age(chosen, now), total, 0, None, out)?;
    }
    Ok(())
}

fn sum(rows: &[Row]) -> Row {
    Row {
        name: format!("{} more rows (show them with --limit 0)", number(rows.len() as u64)),
        size: rows.iter().fold(0, |sum, r| r.size.saturating_add(sum)),
        files: rows.iter().map(|r| r.files).sum(),
        newest: rows.iter().filter_map(|r| r.newest).max(),
        incomplete: rows.iter().any(|r| r.incomplete),
        other: rows.iter().all(|r| r.other),
    }
}

/// Prints rows that always add up: what does not fit is summed in a last row.
/// With `now` set, each row also says when it last changed.
fn table(
    title: &str,
    mut rows: Vec<Row>,
    total: u64,
    limit: usize,
    now: Option<i64>,
    out: &mut impl Write,
) -> io::Result<()> {
    // The "Other" rows come last. The first stays visible however long the list is.
    let named = rows.iter().take_while(|r| !r.other).count();
    if limit > 0 && named > limit {
        let rest: Vec<_> = rows.drain(limit..named).collect();
        rows.insert(limit, sum(&rest));
    }
    let others = rows.iter().take_while(|r| !r.other).count();
    if limit > 0 && rows.len() - others > limit {
        let rest = rows.split_off(others + limit);
        rows.push(sum(&rest));
    }
    let changed = if now.is_some() { "Last change     " } else { "" };
    writeln!(out, "\n{title}\n{:>10}  {:>6}  {:>11}  {changed}Name", "Size", "Share", "Files")?;
    for row in &rows {
        let share = if total == 0 { 0.0 } else { row.size as f64 * 100.0 / total as f64 };
        let mark = if row.incomplete { " *" } else { "" };
        write!(out, "{:>10}  {share:>5.1}%  {:>11}  ", size(row.size), number(row.files))?;
        if let Some(now) = now {
            let changed = row.newest.map_or("unknown".into(), |d| age(now, d));
            write!(out, "{changed:<14}  ")?;
        }
        writeln!(out, "{}{mark}", row.name)?;
    }
    if rows.iter().any(|r| r.incomplete) {
        writeln!(out, "* Part of this was not read, so it may be larger.")?;
    }
    Ok(())
}

fn print_archive(
    chosen: &Selection,
    free: u64,
    idle: i64,
    depth: u32,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let now = text::now();
    let plan = report::archive(chosen, depth, free, idle, now);
    let projects = plan.projects.len() as u64;
    if plan.enough {
        writeln!(
            out,
            "Archive {} to free {}. Each has been unchanged for at least {idle} days.",
            if projects == 1 {
                "this project".into()
            } else {
                format!("these {}", count(projects, "project"))
            },
            size(plan.size)
        )?;
    } else {
        writeln!(
            out,
            "Not enough: projects unchanged for at least {idle} days add up to {}, not {}.",
            size(plan.size),
            size(free)
        )?;
        writeln!(out, "Include newer ones with a shorter time, such as --idle 30d.")?;
    }
    if projects > 0 {
        let total = plan.size;
        table("Longest unchanged first", plan.projects, total, 0, Some(now), out)?;
    }
    Ok(())
}

fn print_hits(
    chosen: &Selection,
    query: &Query,
    limit: usize,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let now = text::now();
    let mut hits = query.run(chosen);
    if hits.is_empty() {
        writeln!(out, "Nothing has that name.")?;
        return Ok(());
    }
    let found = hits.len();
    // Folders first, then files from large to small.
    let order = |h: &drabscan::search::Hit| (h.size.is_some(), std::cmp::Reverse(h.size));
    if limit > 0 && found > limit {
        hits.select_nth_unstable_by_key(limit, order);
        hits.truncate(limit);
    }
    hits.sort_by(|a, b| order(a).cmp(&order(b)).then_with(|| a.path.cmp(&b.path)));
    for hit in &hits {
        let bytes = hit.size.map_or("folder".into(), size);
        let changed = match hit.modified {
            NO_DATE => String::new(),
            nanos => age(now, nanos.div_euclid(1_000_000_000)),
        };
        writeln!(out, "{bytes:>10}  {changed:<14}  {}", printable(&hit.path))?;
    }
    if found > hits.len() {
        writeln!(out, "\n{} more. Show all with --limit 0.", number((found - hits.len()) as u64))?;
    }
    Ok(())
}

fn print_unread(chosen: &Selection, out: &mut impl Write) -> Result<(), Failure> {
    let mut any = false;
    for part in &chosen.parts {
        for unread in part.index.unread.iter().filter(|u| part.has_dir(u.dir)) {
            any = true;
            writeln!(out, "{}  ({})", printable(&unread.path), unread.reason)?;
        }
    }
    if !any {
        writeln!(out, "Every folder could be read.")?;
    }
    Ok(())
}

/// Says what the numbers above leave out.
fn print_gaps(
    chosen: &Selection,
    volumes: &Volumes,
    picked_one: bool,
    out: &mut impl Write,
) -> Result<(), Failure> {
    let mut network = Vec::new();
    let mut online = 0;
    let mut unread = 0;
    for part in &chosen.parts {
        for skipped in part.index.skipped.iter().filter(|s| part.has_dir(s.dir)) {
            match skipped.reason {
                SkipReason::Network => network.push((skipped.path.clone(), skipped.source.clone())),
                SkipReason::InCloud => online += 1,
                SkipReason::System => {}
            }
        }
        unread += part.index.unread.iter().filter(|u| part.has_dir(u.dir)).count();
        if part.index.interrupted {
            let root = printable(&part.index.root);
            writeln!(out, "\nThe scan of {root} was stopped early. Scan it again to finish.")?;
        }
    }
    // Asked about everything, so drives elsewhere on this computer matter too.
    if !picked_one {
        for drive in volumes.drives.iter().filter(|d| d.kind == Kind::Network) {
            network
                .push((drive.path.as_os_str().as_encoded_bytes().to_vec(), drive.source.clone()));
        }
    }
    let scanned = |path: &[u8]| chosen.parts.iter().any(|p| p.index.covers(path));
    network.retain(|(path, source)| !scanned(path) && !scanned(source.as_bytes()));
    network.sort();
    network.dedup();
    if !network.is_empty() {
        writeln!(out, "\nNetwork drives not included, because they were not picked:")?;
        for (path, source) in &network {
            let from = if source.is_empty() {
                String::new()
            } else {
                format!("  ({})", printable(source.as_bytes()))
            };
            writeln!(out, "  {}{from}", printable(path))?;
        }
    }
    // A scan's own result is about one scan only.
    let now = text::now();
    for note in &chosen.notes {
        let path = printable(&note.path);
        let when = age(now, note.scanned_at);
        match &note.why {
            Why::NotSeen => writeln!(
                out,
                "\n{path} was not connected when the folder around it was scanned. Its files are from the scan {when}."
            )?,
            Why::OtherSource { was, now } => writeln!(
                out,
                "\n{path} was scanned {when} as {}, and since then as {}. Only the newer scan is counted. Scan {path} again if these are different drives.",
                printable(was.as_bytes()),
                printable(now.as_bytes())
            )?,
        }
    }
    if online > 0 {
        writeln!(out, "\nStored online only, so not opened: {}.", count(online, "folder"))?;
    }
    if unread > 0 {
        let folders = count(unread as u64, "folder");
        writeln!(
            out,
            "\n{folders} could not be read, so the real total may be larger. List them with: drabscan unread"
        )?;
    }
    Ok(())
}
