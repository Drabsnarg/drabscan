//! Questions answered from a saved index, on made-up data.

use drabscan::index::{Builder, Index, NewFile};
use drabscan::report::{self, Selection};
use drabscan::search::Query;

const DAY: i64 = 86_400;
const NOW: i64 = 1_790_000_000;

/// Builds an index from `(path, size, days old)`.
fn index(files: &[(&str, u64, i64)]) -> Index {
    let mut b = Builder::new(b"/data".to_vec(), NOW);
    let mut dirs = std::collections::HashMap::from([(String::new(), 0u32)]);
    for (path, size, days) in files {
        let (folder, name) = path.rsplit_once('/').unwrap_or(("", path));
        let mut at = String::new();
        let mut dir = 0;
        for part in folder.split('/').filter(|p| !p.is_empty()) {
            at = format!("{at}/{part}");
            dir = *dirs.entry(at.clone()).or_insert_with(|| b.add_dir(dir, part.as_bytes()));
        }
        let modified = (NOW - days * DAY) * 1_000_000_000;
        b.add_file(dir, NewFile { name: name.as_bytes(), size: *size, modified, codec: 0 });
    }
    b.finish()
}

fn rows(rows: &[report::Row]) -> Vec<(&str, u64)> {
    rows.iter().map(|r| (r.name.as_str(), r.size)).collect()
}

fn sample() -> Index {
    index(&[
        ("loose.txt", 1, 900),
        ("Harbor/raw/a.mov", 500, 800),
        ("Harbor/b.txt", 20, 700),
        ("Market/a.mov", 300, 1000),
        ("Market/new.txt", 5, 3),
        ("Orbit/a.mov", 100, 1500),
        ("Pier/a.mov", 1000, 400),
    ])
}

#[test]
fn projects_are_top_level_folders_largest_first() {
    let i = sample();
    let all = report::by_project(&Selection::whole(&i), 1);
    assert_eq!(
        rows(&all),
        [
            ("Pier", 1000),
            ("Harbor", 520),
            ("Market", 305),
            ("Orbit", 100),
            ("Other: not in a project folder", 1)
        ]
    );
}

#[test]
fn projects_can_be_deeper_folders() {
    let i = sample();
    let all = report::by_project(&Selection::whole(&i), 2);
    assert!(rows(&all).contains(&("Harbor/raw", 500)), "{all:?}");
    assert!(rows(&all).contains(&("Other: loose files in Harbor", 20)), "{all:?}");
}

#[test]
fn a_report_can_look_at_one_folder_of_a_scan() {
    let i = sample();
    let harbor = Selection::inside(&i, b"/data/Harbor").unwrap();
    assert_eq!(harbor.total(), (520, 2));
    assert_eq!(
        rows(&report::by_project(&harbor, 1)),
        [("raw", 500), ("Other: not in a project folder", 20)]
    );
    assert!(Selection::inside(&i, b"/data/Nope").is_none());
    assert!(Selection::inside(&i, b"/dat").is_none());
}

#[test]
fn age_groups_by_last_change() {
    let i = index(&[
        ("a", 1, 2),
        ("b", 2, 100),
        ("c", 4, 200),
        ("d", 8, 500),
        ("e", 16, 1000),
        ("f", 32, 3000),
        ("g", 64, -90),
    ]);
    assert_eq!(
        rows(&report::by_age(&Selection::whole(&i), NOW)),
        [
            ("Under 30 days", 1),
            ("30 days to 6 months", 2),
            ("6 to 12 months", 4),
            ("1 to 2 years", 8),
            ("2 to 5 years", 16),
            ("Over 5 years", 32),
            ("Other: no usable date", 64)
        ]
    );
}

#[test]
fn archive_picks_the_longest_untouched_projects_until_there_is_enough() {
    let i = sample();
    let plan = report::archive(&Selection::whole(&i), 1, 600, 180, NOW);
    // Orbit was last touched 1500 days ago, Harbor 700. Market has a new file.
    assert_eq!(rows(&plan.projects), [("Orbit", 100), ("Harbor", 520)]);
    assert_eq!(plan.size, 620);
    assert!(plan.enough);
}

#[test]
fn archive_says_when_there_is_not_enough() {
    let i = sample();
    let plan = report::archive(&Selection::whole(&i), 1, 5000, 180, NOW);
    assert_eq!(rows(&plan.projects), [("Orbit", 100), ("Harbor", 520), ("Pier", 1000)]);
    assert!(!plan.enough);
}

fn found(i: &Index, query: &str) -> Vec<String> {
    let mut hits: Vec<_> = Query::new(query)
        .run(&Selection::whole(i))
        .iter()
        .map(|h| String::from_utf8_lossy(&h.path).into_owned())
        .collect();
    hits.sort();
    hits
}

#[test]
fn search_ignores_case_and_finds_folders_too() {
    let i = sample();
    assert_eq!(found(&i, "HARBOR"), ["/data/Harbor"]);
    assert_eq!(found(&i, "b.TXT"), ["/data/Harbor/b.txt"]);
}

#[test]
fn every_word_must_match_in_any_order() {
    let i = index(&[("Final cut 2.mov", 1, 1), ("cut.mov", 1, 1)]);
    assert_eq!(found(&i, "2 cut"), ["/data/Final cut 2.mov"]);
}

#[test]
fn stars_match_whole_names() {
    let i = index(&[("a.mov", 1, 1), ("a.mov.txt", 1, 1), ("ab.mov", 1, 1)]);
    assert_eq!(found(&i, "a*.MOV"), ["/data/a.mov", "/data/ab.mov"]);
    assert_eq!(found(&i, "?.mov"), ["/data/a.mov"]);
}

#[test]
fn search_ignores_case_beyond_english() {
    let i = index(&[("\u{c9}t\u{e9}.mov", 1, 1)]);
    assert_eq!(found(&i, "\u{e9}t\u{c9}").len(), 1);
}

#[test]
fn search_stays_inside_the_chosen_folder() {
    let i = sample();
    let harbor = Selection::inside(&i, b"/data/Harbor").unwrap();
    assert_eq!(Query::new("mov").run(&harbor).len(), 1);
}
