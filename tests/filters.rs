//! Narrowing a search, on made-up data.

use drabscan::index::{Builder, Index, NewFile};
use drabscan::report::{self, Selection};
use drabscan::search::{Age, Codec, Filter, Only, Order, Query};

const DAY: i64 = 86_400;
const NOW: i64 = 1_790_000_000;

fn index() -> Index {
    let mut b = Builder::new(b"/data".to_vec(), NOW);
    let harbor = b.add_dir(0, b"Harbor Film");
    let proxy = b.add_dir(harbor, b"proxy");
    let market = b.add_dir(0, b"Market");
    let prores = b.index().codec_number("ProRes 422");
    let h264 = b.index().codec_number("H.264");
    let add = |b: &mut Builder, dir, name: &str, size, days: i64, codec| {
        let modified = (NOW - days * DAY) * 1_000_000_000;
        b.add_file(dir, NewFile { name: name.as_bytes(), size, modified, codec });
    };
    add(&mut b, 0, "notes.txt", 1, 900, 0);
    add(&mut b, harbor, "take1.mov", 5_000_000_000, 400, prores);
    add(&mut b, proxy, "take1_proxy.mp4", 200_000_000, 400, h264);
    add(&mut b, market, "promo.MP4", 2_000_000_000, 10, h264);
    b.finish()
}

fn names(filter: Filter, text: &str) -> Vec<String> {
    let index = index();
    let mut names: Vec<_> = Query::filtered(text, filter, NOW)
        .run(&Selection::whole(&index))
        .iter()
        .map(|h| String::from_utf8_lossy(&h.path).rsplit('/').next().unwrap().to_string())
        .collect();
    names.sort();
    names
}

fn typed(text: &str) -> Vec<String> {
    names(Filter::default(), text)
}

#[test]
fn typed_filters_narrow_by_type_size_age_and_codec() {
    assert_eq!(typed("ext:mov,mp4"), ["promo.MP4", "take1.mov", "take1_proxy.mp4"]);
    assert_eq!(typed("size:>1GB"), ["promo.MP4", "take1.mov"]);
    assert_eq!(typed("size:<1GB ext:mp4"), ["take1_proxy.mp4"]);
    assert_eq!(typed("age:>6m ext:mp4"), ["take1_proxy.mp4"]);
    assert_eq!(typed("age:<30d"), ["promo.MP4"]);
    assert_eq!(typed("codec:prores"), ["take1.mov"]);
}

#[test]
fn words_can_be_left_out_quoted_or_asked_of_the_folder() {
    assert_eq!(typed("take1 -proxy"), ["take1.mov"]);
    assert_eq!(typed("in:\"harbor film\" ext:mov"), ["take1.mov"]);
    assert_eq!(typed("\"harbor film\""), ["Harbor Film"]);
    assert_eq!(typed("type:folder pro"), ["proxy"]);
    assert_eq!(typed("type:file pro"), ["promo.MP4", "take1_proxy.mp4"]);
}

#[test]
fn a_folder_limits_the_answer_to_what_is_inside_it() {
    let filter = Filter { under: vec![b"/data/Harbor Film".to_vec()], ..Filter::default() };
    assert_eq!(names(filter.clone(), ""), ["proxy", "take1.mov", "take1_proxy.mp4"]);
    assert_eq!(names(filter, "codec:h.264"), ["take1_proxy.mp4"]);
    let loose = Filter { loose: true, ..Filter::default() };
    assert_eq!(names(loose, ""), ["notes.txt"]);
}

#[test]
fn a_row_of_a_breakdown_lists_exactly_its_files() {
    let index = index();
    let whole = Selection::whole(&index);
    let check = |filter: Filter, row: &report::Row| {
        let hits = Query::filtered("", filter, NOW).run(&whole);
        let files: Vec<_> = hits.iter().filter_map(|h| h.size).collect();
        assert_eq!(
            (files.len() as u64, files.iter().sum::<u64>()),
            (row.files, row.size),
            "{}",
            row.name
        );
    };
    for row in report::by_codec(&whole) {
        let codec = Some(Codec::Is(row.name.clone()));
        check(
            Filter {
                codecs: codec.into_iter().collect(),
                only: Some(Only::Files),
                ..Filter::default()
            },
            &row,
        );
    }
    for row in report::by_age(&whole, NOW).iter().filter(|r| r.files > 0) {
        let age = Age::of_row(&row.name);
        assert!(age.is_some(), "{}", row.name);
        check(Filter { ages: age.into_iter().collect(), ..Filter::default() }, row);
    }
}

#[test]
fn a_filter_that_cannot_be_read_is_said_and_finds_nothing() {
    let query = Query::filtered("size:huge", Filter::default(), NOW);
    assert!(query.problem().unwrap().contains("huge"));
    assert!(typed("size:huge").is_empty());
}

#[test]
fn matching_can_be_made_stricter_or_take_in_the_folder_names() {
    let case = Filter { match_case: true, ..Filter::default() };
    assert_eq!(names(case, "MP4"), ["promo.MP4"]);
    let whole = Filter { whole_word: true, ..Filter::default() };
    assert_eq!(names(whole.clone(), "take"), Vec::<String>::new());
    assert_eq!(names(whole, "take1"), ["take1.mov", "take1_proxy.mp4"]);
    let path = Filter { match_path: true, only: Some(Only::Files), ..Filter::default() };
    assert_eq!(names(path, "harbor take1"), ["take1.mov", "take1_proxy.mp4"]);
}

#[test]
fn a_typed_type_wins_over_the_types_already_chosen() {
    let video = Filter { extensions: vec!["mov".into(), "mp4".into()], ..Filter::default() };
    assert_eq!(names(video.clone(), "ext:mov"), ["take1.mov"]);
    assert_eq!(names(video, "ext:txt"), ["notes.txt"]);
}

#[test]
fn a_pattern_still_fits_names_when_folders_are_searched_too() {
    let path = Filter { match_path: true, ..Filter::default() };
    assert_eq!(names(path, "take1*"), ["take1.mov", "take1_proxy.mp4"]);
}

#[test]
fn asking_for_nothing_lists_everything_folders_first() {
    let index = index();
    let query = Query::filtered("", Filter::default(), NOW);
    let top = query.top(&Selection::whole(&index), Order::Largest, 100);
    assert_eq!(top.total, 7);
    let first = &top.hits[0];
    assert_eq!(first.size, None);
    assert_eq!(first.holds, Some(5_200_000_000));
    assert!(first.path.ends_with(b"Harbor Film"));
    assert_eq!(top.hits.iter().filter(|h| h.size.is_none()).count(), 3);
}

#[test]
fn a_limit_keeps_the_first_in_order_and_still_counts_all() {
    let index = index();
    let filter = Filter { only: Some(Only::Files), ..Filter::default() };
    let query = Query::filtered("", filter, NOW);
    let top = query.top(&Selection::whole(&index), Order::Smallest, 2);
    assert_eq!(top.total, 4);
    let sizes: Vec<_> = top.hits.iter().map(|h| h.size).collect();
    assert_eq!(sizes, [Some(1), Some(200_000_000)]);
}

#[test]
fn several_choices_of_one_filter_are_any_of_them() {
    let filter = Filter {
        codecs: vec![Codec::Is("ProRes 422".into()), Codec::Is("H.264".into())],
        ages: vec![Age::Days { min: -1, max: 30 }, Age::Days { min: 365, max: 730 }],
        ..Filter::default()
    };
    assert_eq!(names(filter, ""), ["promo.MP4", "take1.mov", "take1_proxy.mp4"]);
    let under = vec![b"/data/Market".to_vec(), b"/data/Harbor Film/proxy".to_vec()];
    let filter = Filter { under, ..Filter::default() };
    assert_eq!(names(filter, ""), ["promo.MP4", "take1_proxy.mp4"]);
}

#[test]
fn folders_can_be_asked_for_beside_types_of_file() {
    let filter = Filter { extensions: vec!["mov".into()], folders_too: true, ..Filter::default() };
    assert_eq!(names(filter, ""), ["Harbor Film", "Market", "proxy", "take1.mov"]);
}

#[test]
fn a_folder_scanned_again_by_itself_still_counts_around_it() {
    let scan = |root: &str, at: i64, files: &[(&str, &str, u64)]| {
        let mut b = Builder::new(root.into(), at);
        let mut dirs = std::collections::HashMap::new();
        for &(folder, name, size) in files {
            let mut parent = 0;
            let mut path = String::new();
            for part in folder.split('/') {
                path = format!("{path}/{part}");
                parent =
                    *dirs.entry(path.clone()).or_insert_with(|| b.add_dir(parent, part.as_bytes()));
            }
            let modified = at * 1_000_000_000;
            b.add_file(parent, NewFile { name: name.as_bytes(), size, modified, codec: 0 });
        }
        b.finish()
    };
    let old = [("a", "one", 1), ("a/zed", "big", 10), ("other", "half", 500)];
    let mut scans = vec![scan("/e", NOW - 100, &old), scan("/e/a/zed", NOW, &[])];
    scans[1].files = Default::default();
    let mut newer = Builder::new(b"/e/a/zed".to_vec(), NOW);
    let file = NewFile { name: b"big", size: 1000, modified: NOW * 1_000_000_000, codec: 0 };
    newer.add_file(0, file);
    scans[1] = newer.finish();
    let selection = Selection::all(&scans);
    let query = Query::filtered("", Filter { only: Some(Only::Folders), ..Filter::default() }, NOW);
    let listed = |order| {
        let top = query.top(&selection, order, 100);
        let name = |p: &[u8]| String::from_utf8_lossy(p).rsplit('/').next().unwrap().to_string();
        top.hits.iter().map(|h| (name(&h.path), h.holds.unwrap())).collect::<Vec<_>>()
    };
    let as_told =
        |all: &[(&str, u64)]| all.iter().map(|&(n, s)| (n.to_string(), s)).collect::<Vec<_>>();
    assert_eq!(listed(Order::Largest), as_told(&[("a", 1001), ("zed", 1000), ("other", 500)]));
    assert_eq!(listed(Order::Name), as_told(&[("a", 1001), ("other", 500), ("zed", 1000)]));
}

#[test]
fn a_folder_can_be_listed_without_what_is_in_its_subfolders() {
    let here = |under: &[&str]| Filter {
        direct: true,
        under: under.iter().map(|u| u.as_bytes().to_vec()).collect(),
        ..Filter::default()
    };
    assert_eq!(names(here(&["/data/Harbor Film"]), ""), ["proxy", "take1.mov"]);
    // With nothing chosen, it is the top of each scan.
    assert_eq!(names(here(&[]), ""), ["Harbor Film", "Market", "notes.txt"]);
    let folders = Filter { only: Some(Only::Folders), ..here(&[]) };
    assert_eq!(names(folders, ""), ["Harbor Film", "Market"]);
    let all_folders = Filter { only: Some(Only::Folders), ..Filter::default() };
    assert_eq!(names(all_folders, ""), ["Harbor Film", "Market", "proxy"]);
}

#[test]
fn a_bar_between_words_means_either_of_them() {
    assert_eq!(typed("promo|notes"), ["notes.txt", "promo.MP4"]);
    assert_eq!(typed("promo | notes"), ["notes.txt", "promo.MP4"], "with air around it");
    // The other words must still be there.
    assert_eq!(typed("take1 proxy|promo"), ["take1_proxy.mp4"]);
    assert_eq!(typed("\"harbor film\"|market"), ["Harbor Film", "Market"]);
    assert_eq!(typed("take1|promo -proxy|promo"), ["take1.mov"], "neither of the ones left out");
    // Still being typed.
    assert_eq!(typed("promo|"), ["promo.MP4"]);
    // In quotes it is an ordinary letter of a name.
    assert!(typed("\"promo|notes\"").is_empty());
}

#[test]
fn either_can_be_a_pattern_of_the_whole_name() {
    assert_eq!(typed("*.mov|notes"), ["notes.txt", "take1.mov"]);
    assert_eq!(typed("*.mov|*.txt"), ["notes.txt", "take1.mov"]);
    assert_eq!(typed("take1.*|promo mp4"), ["promo.MP4"]);
}

#[test]
fn a_bar_works_inside_the_filters_that_name_things_and_is_refused_beside_one() {
    assert_eq!(typed("ext:mov|txt"), ["notes.txt", "take1.mov"]);
    assert_eq!(typed("codec:prores|h.264"), ["promo.MP4", "take1.mov", "take1_proxy.mp4"]);
    assert_eq!(typed("in:market|proxy ext:mp4"), ["promo.MP4", "take1_proxy.mp4"]);
    for text in ["promo | ext:mov", "ext:mov | promo"] {
        let query = Query::filtered(text, Filter::default(), NOW);
        assert!(query.problem().unwrap().contains("between words"), "{text}");
    }
}

/// `NOW` is 21 September 2026, and the files are 10, 400, 400 and 900 days old.
#[test]
fn files_can_be_asked_for_between_two_dates() {
    assert_eq!(typed("date:2026-09-01..2026-09-30"), ["promo.MP4"]);
    assert_eq!(typed("date:2025-01-01..2026-12-31"), ["promo.MP4", "take1.mov", "take1_proxy.mp4"]);
    assert_eq!(typed("date:2026"), ["promo.MP4"]);
    assert_eq!(typed("date:2025-08"), ["take1.mov", "take1_proxy.mp4"]);
    assert_eq!(typed("date:2024..2025"), ["notes.txt", "take1.mov", "take1_proxy.mp4"]);
    assert_eq!(typed("date:>2026-01-01"), ["promo.MP4"]);
    assert_eq!(typed("date:<2025-01-01"), ["notes.txt"]);
    assert_eq!(typed("date:2026-01-01.."), ["promo.MP4"]);
    assert_eq!(typed("date:..2024-12-31"), ["notes.txt"]);
}

#[test]
fn both_days_of_a_range_count_in_full() {
    let day = drabscan::clock::local(NOW - 10 * DAY)[..10].to_string();
    assert_eq!(typed(&format!("date:{day}")), ["promo.MP4"]);
    assert_eq!(typed(&format!("date:{day}..{day}")), ["promo.MP4"]);
    assert_eq!(typed(&format!("date:>{day}")), Vec::<String>::new(), "after that day");
    assert_eq!(typed(&format!("date:<{day} ext:mp4")), ["take1_proxy.mp4"], "before that day");
}

#[test]
fn a_date_that_cannot_be_read_says_so() {
    for bad in ["2026-02-30", "1/31/2026", "soon", "2026-13", "2026-1-1-1", "26", "2026..2025"] {
        let query = Query::filtered(&format!("date:{bad}"), Filter::default(), NOW);
        assert!(query.problem().is_some(), "{bad}");
    }
    for unfinished in ["", ">", "<", ".."] {
        let query = Query::filtered(&format!("date:{unfinished}"), Filter::default(), NOW);
        assert_eq!(query.problem(), None, "{unfinished}");
    }
}

#[test]
fn a_type_can_be_typed_by_its_name() {
    assert_eq!(typed("type:video"), ["promo.MP4", "take1.mov", "take1_proxy.mp4"]);
    assert_eq!(typed("type:Documents"), ["notes.txt"]);
    assert_eq!(typed("type:documents|video").len(), 4);
    let problem = |text| Query::new(text).problem().map(str::to_string);
    assert_eq!(problem("type:video"), None);
    // An ending is not a type, so the answer says how to ask for one.
    assert!(problem("type:mov").unwrap().contains("ext:mov"));
    assert!(problem("type:video|mov").is_some());
}
