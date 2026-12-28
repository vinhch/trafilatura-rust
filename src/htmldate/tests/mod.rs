//! Tests of the htmldate port: settings, utils, validators, extractors, the page-text search, the tree examiners
//! and `find_date`. Expected values in the generated `*_cases.rs` tables come from `scripts/oracle.sh`; a
//! `// oracle:` comment names the probe that gave a hand-written value.

use std::sync::{LazyLock, mpsc};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;

use super::core::{
    THREE_LOOSE_CATCH, YEAR_PATTERN, date_candidates, examine_abbr_elements, examine_elements,
    examine_header, examine_text, examine_time_elements, find_date, search_page, select_candidate,
    title_h1_elements,
};
use super::examine_cases::{EXAMINE_CASES, Expected};
use super::extractor_cases::{
    EXTRACT_URL_DATE_CASES, IDIOSYNCRASIES_CASES, PATTERN_SEARCH_CASES, REGEX_PARSE_CASES,
    TRY_DATE_EXPR_CASES,
};
use super::extractors::{
    JSON_MODIFIED, JSON_PUBLISHED, date_cores, discard_unwanted, external_date, extract_url_date,
    free_text_expressions, idiosyncrasies_search, img_search, json_search, pattern_search,
    regex_parse, try_date_expr,
};
use super::find_date_cases::FIND_DATE_CASES;
use super::search_cases::{
    EXAMINE_TEXT_CASES, SEARCH_PAGE_CASES, SEARCH_PAGE_MAX_2045_CASES, W3_RUN_CASE,
};
use super::settings::{CLEANING_LIST, MIN_DATE};
use super::utils::{Extractor, NotAfter, Pattern, clean_html, remove_if_attached, trim_text};
use super::validator_cases::{COMPARE_VALUES_CASES, FILTER_YMD_CASES, IS_VALID_DATE_STR_CASES};
use super::validators::{
    Counter, Format, compare_values, correct_year, end_of_utc_day, filter_ymd_candidate,
    get_max_date, is_valid_date_str, plausible_year_filter, update_reference, validate_and_convert,
};
use crate::cancel::{Call, CancelToken, assert_every_check_stops};
use crate::dom::{ParseLimits, Tree, parse_document};
use crate::error::ExtractError;
use crate::pydatetime::DateTime;
use crate::settings::DateParams;
use crate::test_rng::Xorshift;

mod examine_elements;

/// `max_date` "2024-01-31", midnight, naive.
const LATEST: DateTime = DateTime {
    year: 2024,
    month: 1,
    day: 31,
    hour: 0,
    minute: 0,
    second: 0,
    microsecond: 0,
    offset: None,
};

fn parse(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).expect("the page parses")
}

#[test]
fn is_valid_date_str_matches_python() {
    for &(text, expected) in IS_VALID_DATE_STR_CASES {
        assert_eq!(
            is_valid_date_str(text, &MIN_DATE, &LATEST),
            expected,
            "{text:?}"
        );
    }
}

#[test]
fn compare_values_matches_python() {
    for &(reference, attempt, original, expected) in COMPARE_VALUES_CASES {
        let options = Extractor {
            extensive: false,
            max: LATEST,
            min: MIN_DATE,
            original,
        };
        assert_eq!(
            compare_values(reference, attempt, &options),
            expected,
            "{attempt:?} original {original}"
        );
    }
}

#[test]
fn filter_ymd_candidate_matches_python() {
    for &(bestmatch, copyear, expected) in FILTER_YMD_CASES {
        let groups = bestmatch.map(|groups| groups.map(Some));
        assert_eq!(
            filter_ymd_candidate(groups, copyear, &MIN_DATE, &LATEST),
            Ok(expected.map(str::to_owned)),
            "{bestmatch:?} copyear {copyear}"
        );
    }
}

#[test]
fn trim_text_matches_python() {
    // oracle: trim_text("\x1c a  b\n") is "a b"
    assert_eq!(trim_text("\x1c a  b\n"), "a b");
}

#[test]
fn correct_year_matches_python() {
    // oracle: correct_year(89), (90), (99), (100)
    for (year, expected) in [(89, 2089), (90, 1990), (99, 1999), (100, 100)] {
        assert_eq!(correct_year(year), expected, "{year}");
    }
}

#[test]
fn get_max_date_default_is_end_of_utc_day() {
    for input in [None, Some("garbage"), Some(""), Some("2024-1-31")] {
        let max = get_max_date(input);
        assert_eq!(
            (
                max.hour,
                max.minute,
                max.second,
                max.microsecond,
                max.offset
            ),
            (23, 59, 59, 999_999, None),
            "{input:?}"
        );
        assert!(max.year >= 2026, "{max:?}");
    }
}

#[test]
fn get_max_date_keeps_aware_bound() {
    assert_eq!(
        get_max_date(Some("2024-01-31T10:00+02:00")),
        DateTime {
            year: 2024,
            month: 1,
            day: 31,
            hour: 10,
            minute: 0,
            second: 0,
            microsecond: 0,
            offset: Some(7_200_000_000),
        }
    );
    assert_eq!(get_max_date(Some("2024-01-31")), LATEST);
}

#[test]
fn clean_html_stops_like_lxml() {
    // oracle: clean_html(tree, CLEANING_LIST), then lxml.html.tostring of the root
    let mut tree = parse("<object><audio></audio></object><video>v</video>");
    let root = tree.root();
    clean_html(&mut tree, root, CLEANING_LIST, &Call::default()).expect("not cancelled");
    assert_eq!(
        tree.tostring_html(root, true),
        "<span><video>v</video></span>"
    );
}

#[test]
fn plausible_year_filter_keeps_first_occurrence_order() {
    // oracle: plausible_year_filter with these patterns and bounds 1995-01-01 and 2024-01-31 gives
    // [("2021-01-01", 2), ("2020-05-05", 3)]: the count order would put 2020-05-05 first
    static DATE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})").ok());
    static YEAR: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(\d{4})").ok());
    let pattern = Pattern {
        regex: &DATE,
        not_after: None,
    };
    let yearpat = Pattern {
        regex: &YEAR,
        not_after: None,
    };
    let text = "2021-01-01 2020-05-05 2021-01-01 1990-01-01 2050-01-01 2020-05-05 2020-05-05";
    let counts = plausible_year_filter(
        text,
        &pattern,
        &yearpat,
        &MIN_DATE,
        &LATEST,
        &Call::default(),
    )
    .expect("not cancelled");
    assert_eq!(
        counts.iter().collect::<Vec<_>>(),
        [("2021-01-01", 2), ("2020-05-05", 3)]
    );
}

#[test]
fn plausible_year_filter_drops_non_year_items() {
    // oracle: plausible_year_filter(htmlstring=text, pattern=DATE, yearpat=(\d{4})-06, earliest=1995-01-01,
    // latest=2024-01-31) gives [("2021-06-01", 2), ("2020-06-15", 1)]: "2019-01-01" has no match of yearpat
    // (its month is 01), so it is dropped with its count of 3; "2050-06-01" is out of range
    static DATE: LazyLock<Option<Regex>> =
        LazyLock::new(|| Regex::new(r"(\d{4}-\d{2}-\d{2})").ok());
    static YEAR_OF_JUNE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(\d{4})-06").ok());
    let pattern = Pattern {
        regex: &DATE,
        not_after: None,
    };
    let yearpat = Pattern {
        regex: &YEAR_OF_JUNE,
        not_after: None,
    };
    let text = "2021-06-01 2019-01-01 2021-06-01 2050-06-01 2020-06-15 2019-01-01 2019-01-01";
    let counts = plausible_year_filter(
        text,
        &pattern,
        &yearpat,
        &MIN_DATE,
        &LATEST,
        &Call::default(),
    )
    .expect("not cancelled");
    assert_eq!(
        counts.iter().collect::<Vec<_>>(),
        [("2021-06-01", 2), ("2020-06-15", 1)]
    );
}

#[test]
fn update_reference_tie_keeps_reference() {
    // oracle: update_reference(a, b, original) with a = 2020-01-15T10:00:00+01:00 and b = 2020-01-15T10:00:00-05:00
    // returns a for original True and False; with the two swapped it returns the reference again
    let east = DateTime::from_isoformat("2020-01-15T10:00:00+01:00").expect("a datetime");
    let west = DateTime::from_isoformat("2020-01-15T10:00:00-05:00").expect("a datetime");
    for original in [true, false] {
        assert_eq!(
            update_reference(Some(east), west, original),
            east,
            "original {original}, reference east"
        );
        assert_eq!(
            update_reference(Some(west), east, original),
            west,
            "original {original}, reference west"
        );
    }
}

#[test]
fn pattern_not_after_retries_one_code_point_later() {
    // oracle: re.findall(r"(?<!w3.org)(\d+)", "w3.org2020 x2020 w3.org2021") is these five values
    static DIGITS: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"(\d+)").ok());
    static W3_ORG: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\A(?:w3.org)\z").ok());
    let pattern = Pattern {
        regex: &DIGITS,
        not_after: Some(NotAfter {
            anchored: &W3_ORG,
            width: 6,
        }),
    };
    let found = pattern
        .findall("w3.org2020 x2020 w3.org2021", &Call::default())
        .expect("not cancelled");
    assert_eq!(found, ["3", "020", "2020", "3", "021"]);
}

#[test]
fn remove_if_attached_drops_the_tail() {
    // oracle: lxml's parent.remove(p) on <div><p>a</p>TAIL<span>s</span></div>, the root serialized
    let mut tree = parse("<div><p>a</p>TAIL<span>s</span></div>");
    let root = tree.root();
    let p = tree.iter(root, &["p"]).next().expect("a p");
    remove_if_attached(&mut tree, p);
    assert_eq!(tree.tostring_html(root, true), "<div><span>s</span></div>");
}

#[test]
fn validate_and_convert_matches_python() {
    // oracle: validate_and_convert with the bounds 1995-01-01 and 2024-01-31
    let inside = DateTime {
        year: 2020,
        month: 1,
        day: 15,
        hour: 10,
        minute: 20,
        second: 30,
        microsecond: 0,
        offset: None,
    };
    assert_eq!(
        validate_and_convert(Some(&inside), Format::Ymd, &MIN_DATE, &LATEST),
        Some("2020-01-15".to_owned())
    );
    let outside = DateTime {
        year: 2025,
        ..inside
    };
    assert_eq!(
        validate_and_convert(Some(&outside), Format::Ymd, &MIN_DATE, &LATEST),
        None
    );
    let aware = DateTime {
        microsecond: 7,
        offset: Some(0),
        ..inside
    };
    assert_eq!(
        validate_and_convert(Some(&aware), Format::Reference, &MIN_DATE, &LATEST),
        Some("2020-01-15T10:20:30.000007+0000".to_owned())
    );
}

/// The options of the string extractors: the bounds of the generated tables, no output format.
fn search_options() -> Extractor {
    Extractor {
        extensive: false,
        max: LATEST,
        min: MIN_DATE,
        original: false,
    }
}

#[test]
fn try_date_expr_matches_python() {
    for &(text, format, extensive, expected) in TRY_DATE_EXPR_CASES {
        assert_eq!(
            try_date_expr(
                Some(text),
                format,
                extensive,
                &MIN_DATE,
                &LATEST,
                &Call::default()
            ),
            Ok(expected.map(str::to_owned)),
            "{text:?} {format:?} extensive {extensive}"
        );
    }
}

#[test]
fn regex_parse_matches_python() {
    for &(text, expected) in REGEX_PARSE_CASES {
        assert_eq!(
            regex_parse(text, &Call::default()),
            Ok(expected),
            "{text:?}"
        );
    }
}

// Hang guard, the 10 s floor: each case takes a few milliseconds in CI (5.9 ms at most on windows, 6.5 ms on
// ubuntu), so only a hang trips it.
const HANG_GUARD: Duration = Duration::from_secs(10);

#[test]
fn long_text_month_word_hang() {
    // oracle: scripts/oracle.sh, upstream regex_parse. re.I does not fold U+0345, U+A7CB or U+A7DC into a
    // letter of a month word. Each call runs on a thread, so a hang fails this test instead of the suite.
    let cases: &[(&str, Option<DateTime>)] = &[
        ("Janu\u{345}ary 5, 2020", None),
        (
            "Janu\u{345}ary 5, 2020 January 6, 2020",
            DateTime::new(2020, 1, 6),
        ),
        ("abc\u{345}January 5, 2020", DateTime::new(2020, 1, 5)),
        (
            "5 of Ocak\u{345} 2019 and 12. Mart 2011",
            DateTime::new(2011, 3, 12),
        ),
        (
            "Mar\u{345}t 12, 2011 and 12. Mart 2011",
            DateTime::new(2011, 3, 12),
        ),
        ("xyzU\u{345}January 5, 2020", DateTime::new(2020, 1, 5)),
        ("Janu\u{345}ary 5, 2020 Janu\u{345}ary 6, 2020", None),
        (
            "January 5, 2020 Janu\u{345}ary 6, 2020",
            DateTime::new(2020, 1, 5),
        ),
        ("Ocak\u{345} 1 2019 Ocak 2 2019", DateTime::new(2019, 1, 2)),
        ("Janu\u{A7CB}ary 5, 2020", None),
        (
            "January 5, 2020 Janu\u{A7CB}ary 6, 2020",
            DateTime::new(2020, 1, 5),
        ),
        ("Janu\u{A7DC}ary 5, 2020", None),
        (
            "January 5, 2020 Janu\u{A7DC}ary 6, 2020",
            DateTime::new(2020, 1, 5),
        ),
        ("January 5TH, 2020", DateTime::new(2020, 1, 5)),
        ("5 OF JANUARY 2020", DateTime::new(2020, 1, 5)),
        ("5TH JANUARY 2020", DateTime::new(2020, 1, 5)),
    ];
    for &(text, expected) in cases {
        let owned = text.to_owned();
        let (sender, receiver) = mpsc::channel();
        let started = Instant::now();
        thread::spawn(move || {
            let _ = sender.send(regex_parse(&owned, &Call::default()));
        });
        let got = receiver
            .recv_timeout(HANG_GUARD)
            .unwrap_or_else(|_| panic!("no result within the hang guard for {text:?}"));
        println!(
            "TIMING long_text_month_word_hang {text:?}: {:?}",
            started.elapsed()
        );
        assert_eq!(got, Ok(expected), "{text:?}");
    }
}

#[test]
fn extract_url_date_matches_python() {
    for &(testurl, expected) in EXTRACT_URL_DATE_CASES {
        assert_eq!(
            extract_url_date(testurl, &search_options()).as_deref(),
            expected,
            "{testurl:?}"
        );
    }
}

#[test]
fn idiosyncrasies_search_matches_python() {
    for (index, &(text, expected)) in IDIOSYNCRASIES_CASES.iter().enumerate() {
        assert_eq!(
            idiosyncrasies_search(text, &search_options(), &Call::default()),
            Ok(expected.map(str::to_owned)),
            "case {index}"
        );
    }
}

#[test]
fn pattern_search_matches_python() {
    for &(text, published, expected) in PATTERN_SEARCH_CASES {
        let pattern = Pattern {
            regex: if published {
                &JSON_PUBLISHED
            } else {
                &JSON_MODIFIED
            },
            not_after: None,
        };
        assert_eq!(
            pattern_search(text, &pattern, &search_options(), &Call::default()),
            Ok(expected.map(str::to_owned)),
            "{text:?} published {published}"
        );
    }
}

#[test]
fn regex_parse_long_letter_run_is_linear() {
    // oracle: regex_parse("a" * 200000 + " 5, 2020") is None, and regex_parse("a" * 200000 + "March 5, 2020")
    // is datetime(2020, 3, 5): the month word is the longest known suffix of the run
    let run = "a".repeat(200_000);
    assert_eq!(
        regex_parse(&format!("{run} 5, 2020"), &Call::default()),
        Ok(None)
    );
    assert_eq!(
        regex_parse(&format!("{run}March 5, 2020"), &Call::default()),
        Ok(DateTime::new(2020, 3, 5))
    );
}

#[test]
fn idiosyncrasies_core_cap() {
    // oracle: idiosyncrasies_search("01.09.2017 " * 1500 + "date: 02.09.2017") is "2017-09-02": past the
    // 1,000-core cap the search runs unbounded; "01.09.2017 " * 1500 with no cue is None
    let cores = "01.09.2017 ".repeat(1500);
    assert_eq!(
        idiosyncrasies_search(
            &format!("{cores}date: 02.09.2017"),
            &search_options(),
            &Call::default()
        ),
        Ok(Some("2017-09-02".to_owned()))
    );
    assert_eq!(
        idiosyncrasies_search(&cores, &search_options(), &Call::default()),
        Ok(None)
    );
}

#[test]
fn idiosyncrasies_search_cap_boundary() {
    // the 1,000-core cap: a core after the 1,000th makes the search unbounded, so a cue beyond the probed
    // windows is found only then
    let core = "01.09.2017 ";
    let search = |text: &str| idiosyncrasies_search(text, &search_options(), &Call::default());
    let some = |date: &str| Ok(Some(date.to_owned()));
    assert_eq!(search(&core.repeat(999)), Ok(None));
    assert_eq!(search(&core.repeat(1000)), Ok(None));
    assert_eq!(search(&core.repeat(1001)), Ok(None));
    // the gap puts the cue outside the window of the last core before it
    let gap = " ".repeat(100);
    // the cue's core is the 1,000th: the window probe finds it
    assert_eq!(
        search(&format!("{}{gap}date: 02.09.2017", core.repeat(999))),
        some("2017-09-02")
    );
    // the cue's core is the 1,001st: only the whole-text search finds it
    assert_eq!(
        search(&format!("{}{gap}date: 02.09.2017", core.repeat(1000))),
        some("2017-09-02")
    );
    assert_eq!(
        search(&format!("{}date: 02.09.2017", core.repeat(5))),
        some("2017-09-02")
    );
    assert_eq!(search(&"var a = [1, 2, 3];\n".repeat(1000)), Ok(None));
    assert_eq!(search(""), Ok(None));
}

#[test]
fn external_date_gives_none() {
    // D-13: dateparser is not ported, so no string gives a date from the external parser
    assert_eq!(external_date("15 de marzo de 2017"), None);
    assert_eq!(external_date("March 5, 2020"), None);
}

#[test]
fn cancelled_call_stops_regex_parse() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let text = "Foo 5, 2020 ".repeat(1000);
    assert_eq!(regex_parse(&text, &call), Err(ExtractError::Cancelled));
}

#[test]
fn examine_text_matches_python() {
    for &(text, expected) in EXAMINE_TEXT_CASES {
        assert_eq!(
            examine_text(text, &search_options(), &Call::default()),
            Ok(expected.map(str::to_owned)),
            "{text:?}"
        );
    }
}

#[test]
fn search_page_matches_python() {
    for &(htmlstring, original, expected) in SEARCH_PAGE_CASES {
        let options = Extractor {
            original,
            ..search_options()
        };
        assert_eq!(
            search_page(htmlstring, &options, &Call::default()),
            Ok(expected.map(str::to_owned)),
            "{htmlstring:?} original {original}"
        );
    }
}

#[test]
fn search_page_max_2045_matches_python() {
    let max = DateTime::new(2045, 12, 31).expect("a valid date");
    for &(htmlstring, original, expected) in SEARCH_PAGE_MAX_2045_CASES {
        let options = Extractor {
            max,
            original,
            ..search_options()
        };
        assert_eq!(
            search_page(htmlstring, &options, &Call::default()),
            Ok(expected.map(str::to_owned)),
            "{htmlstring:?} original {original}"
        );
    }
}

#[test]
fn simple_pattern_w3_run_is_linear() {
    // Each "w3.org/2020/" is rejected by the lookbehind and retried one code point later; the search then
    // returns the year after the run.
    let page = "w3.org/2020/ ".repeat(20_000) + " 2021 ";
    assert_eq!(
        search_page(&page, &search_options(), &Call::default()),
        Ok(W3_RUN_CASE.map(str::to_owned))
    );
}

#[test]
fn cancelled_call_stops_search_page() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    assert_eq!(
        search_page("<p>May 12, 2019</p>", &search_options(), &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn every_search_page_check_stops_the_call() {
    // No date and no copyright year: every stage of `search_page` runs and none returns a date.
    let page = "<html><body><p>nothing dated here</p></body></html>";
    assert_eq!(
        search_page(page, &search_options(), &Call::default()),
        Ok(None)
    );
    let total = assert_every_check_stops(|call| search_page(page, &search_options(), call));
    assert_eq!(total, 20);
}

/// The date the examiner `function` returns on `tree`, as `examine_cases` names it.
fn examine_date(
    function: &str,
    tree: &Tree,
    options: &Extractor,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let root = tree.root();
    match function {
        "header" => examine_header(tree, root, options, call),
        "json" => json_search(tree, root, options, call),
        "abbr" => examine_abbr_elements(tree, root, options, call),
        "time" => examine_time_elements(tree, root, options, call),
        "elements" => {
            let candidates = date_candidates(tree, root, options.extensive, call)?;
            examine_elements(tree, &candidates, options, call)
        }
        "title_h1" => {
            let elements = title_h1_elements(tree, root, call)?;
            examine_elements(tree, &elements, options, call)
        }
        "img" => img_search(tree, root, options, call),
        other => panic!("no examiner named {other}"),
    }
}

#[test]
fn examine_cases_match_python() {
    for (index, case) in EXAMINE_CASES.iter().enumerate() {
        let tree = parse(case.html);
        let options = Extractor {
            extensive: case.extensive,
            original: case.original,
            ..search_options()
        };
        let context = format!(
            "case {index} {} original {} extensive {}",
            case.function, case.original, case.extensive
        );
        match &case.result {
            Expected::Texts(expected) => {
                let got = free_text_expressions(&tree, tree.root(), &Call::default())
                    .expect("not cancelled");
                assert_eq!(got.as_slice(), *expected, "{context}");
            }
            Expected::Date(expected) => {
                let got = examine_date(case.function, &tree, &options, &Call::default())
                    .expect("not cancelled");
                assert_eq!(got.as_deref(), *expected, "{context}");
            }
        }
    }
}

#[test]
fn free_text_expressions_keeps_document_order() {
    let tree = parse("<div><p>a</p><p>b</p><p>c</p></div>");
    let got = free_text_expressions(&tree, tree.root(), &Call::default()).expect("not cancelled");
    assert_eq!(got, ["a", "b", "c"]);
}

#[test]
fn discard_unwanted_drops_tail() {
    // oracle: scripts/oracle.sh 'from htmldate.extractors import discard_unwanted; from trafilatura.utils
    // import get_html_parser; from lxml.html import fromstring, tostring; t = fromstring(<page>, parser=get_html_parser());
    // discard_unwanted(t); print(tostring(t, encoding="unicode"))', with <page> the div below: the wm-ipp div and its tail "TAIL" go
    let mut tree = parse(r#"<div><div id="wm-ipp">x</div>TAIL<p>a</p></div>"#);
    let root = tree.root();
    discard_unwanted(&mut tree, root, &Call::default()).expect("not cancelled");
    assert_eq!(tree.tostring_html(root, true), "<div><p>a</p></div>");
}

#[test]
fn cancelled_call_stops_examine_header() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let tree = parse(r#"<html><head><meta name="date" content="2020-01-15"></head></html>"#);
    assert_eq!(
        examine_header(&tree, tree.root(), &search_options(), &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn find_date_matches_python() {
    for &(html, url, original, extensive, expected) in FIND_DATE_CASES {
        let tree = parse(html);
        let params = DateParams {
            original_date: original,
            extensive_search: extensive,
            max_date: Some("2024-01-31".to_owned()),
        };
        assert_eq!(
            find_date(&tree, tree.root(), &params, url, &Call::default()),
            Ok(expected.map(str::to_owned)),
            "{html:?} url {url:?} original {original} extensive {extensive}"
        );
    }
}

#[test]
fn cancelled_call_stops_find_date() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let tree = parse("<html><body><p>May 12, 2019</p></body></html>");
    let params = DateParams {
        original_date: false,
        extensive_search: true,
        max_date: None,
    };
    assert_eq!(
        find_date(&tree, tree.root(), &params, None, &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn find_date_extensive_skips_segments_at_the_length_bounds() {
    // oracle: scripts/oracle.sh 'from htmldate import find_date; print(find_date(<page>, extensive_search=True,
    // original_date=False, max_date="2024-01-31"))': the 6 and 52 code point segments are not read, so the
    // 5/5/2020 segment is the only reference
    let params = DateParams {
        original_date: false,
        extensive_search: true,
        max_date: Some("2024-01-31".to_owned()),
    };
    let long = format!("{:x<52}", "3/3/2023 ");
    assert_eq!(long.chars().count(), 52);
    for newer in ["3/3/23", long.as_str()] {
        let tree = parse(&format!(
            "<html><body><p>{newer}</p><p>5/5/2020 and more</p></body></html>"
        ));
        assert_eq!(
            find_date(&tree, tree.root(), &params, None, &Call::default()),
            Ok(Some("2020-05-05".to_owned())),
            "{newer:?}"
        );
    }
}

#[test]
fn examine_abbr_elements_reads_text_longer_than_ten() {
    // oracle: examine_abbr_elements(parse(html), options) with the first text at 10 code points and the second at
    // 14: only the second is a reference, so the newer first date loses
    let tree = parse(
        r#"<div><abbr class="published">2023-03-03</abbr><abbr class="published">2020-05-05 abc</abbr></div>"#,
    );
    assert_eq!(
        examine_abbr_elements(&tree, tree.root(), &search_options(), &Call::default()),
        Ok(Some("2020-05-05".to_owned()))
    );
}

#[test]
fn examine_time_elements_text_needs_more_than_six() {
    // oracle: examine_time_elements(parse(html), options): a 6 code point text is no reference
    let tree = parse("<div><time>3/3/23</time></div>");
    assert_eq!(
        examine_time_elements(&tree, tree.root(), &search_options(), &Call::default()),
        Ok(None)
    );
}

#[test]
fn examine_time_elements_datetime_needs_more_than_six() {
    // oracle: examine_time_elements(parse(html), options): a 6 code point datetime is skipped for the text
    let tree = parse(r#"<div><time datetime="3/3/23">5/5/2020</time></div>"#);
    assert_eq!(
        examine_time_elements(&tree, tree.root(), &search_options(), &Call::default()),
        Ok(Some("2020-05-05".to_owned()))
    );
}

#[test]
fn examine_time_elements_original_shortcut_attributes() {
    // oracle: examine_time_elements(parse(html), options) with original=True: the first element's date returns at
    // once, though the second is older
    let options = Extractor {
        original: true,
        ..search_options()
    };
    for attributes in [r#"pubdate="pubdate""#, r#"class="entry-date""#] {
        let tree = parse(&format!(
            r#"<div><time datetime="2022-02-02" {attributes}></time><time datetime="2020-02-02"></time></div>"#
        ));
        assert_eq!(
            examine_time_elements(&tree, tree.root(), &options, &Call::default()),
            Ok(Some("2022-02-02".to_owned())),
            "{attributes}"
        );
    }
}

#[test]
fn select_candidate_drops_years_outside_the_bounds() {
    // oracle: select_candidate(Counter(candidates), THREE_LOOSE_CATCH, YEAR_PATTERN, options).groups()
    let pick = |candidates: &[(&str, usize)]| {
        let mut counter = Counter::default();
        for &(key, count) in candidates {
            counter.add(key, count);
        }
        select_candidate(
            &counter,
            &THREE_LOOSE_CATCH,
            &YEAR_PATTERN,
            &search_options(),
            &Call::default(),
        )
    };
    let groups = |year: &str, month: &str, day: &str| {
        Ok(Some([year, month, day].map(|group| Some(group.to_owned()))))
    };
    // the runner-up year is before the minimum: the frequent newer candidate stays
    assert_eq!(
        pick(&[("2023-03-03", 3), ("1990-01-01", 2)]),
        groups("2023", "03", "03")
    );
    // the larger year is after the maximum: the plausible runner-up wins the tie
    assert_eq!(
        pick(&[("2030-01-01", 1), ("2020-05-05", 1)]),
        groups("2020", "05", "05")
    );
}

#[test]
fn end_of_utc_day_is_the_last_instant_of_the_same_utc_day() {
    // epoch seconds from the Python oracle (datetime(..., tzinfo=timezone.utc).timestamp())
    for (seconds, expected_day) in [
        (1_790_899_199, (2026, 10, 1)), // 2026-10-01 23:59:59
        (1_790_899_200, (2026, 10, 2)), // 2026-10-02 00:00:00
        (1_790_859_600, (2026, 10, 1)), // 2026-10-01 13:00:00
    ] {
        let end = end_of_utc_day(seconds);
        assert_eq!((end.year, end.month, end.day), expected_day, "{seconds}");
        assert_eq!(
            (
                end.hour,
                end.minute,
                end.second,
                end.microsecond,
                end.offset
            ),
            (23, 59, 59, 999_999, None),
            "{seconds}"
        );
    }
}

#[test]
fn get_max_date_default_is_the_current_utc_day() {
    // the clock is read around the call, so a midnight crossing between the reads is allowed
    let utc_day = || {
        let seconds = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("the clock is after 1970")
            .as_secs();
        let day = DateTime::from_timestamp_utc(i64::try_from(seconds).expect("fits"))
            .expect("a current timestamp converts");
        (day.year, day.month, day.day)
    };
    let before = utc_day();
    let max = get_max_date(None);
    let after = utc_day();
    let got = (max.year, max.month, max.day);
    assert!(
        got == before || got == after,
        "{got:?} not {before:?}..{after:?}"
    );
}

#[test]
fn date_cores_match_the_core_pattern() {
    let Ok(pattern) = Regex::new(r"[0-9]{1,4}[./][0-9]{1,2}[./][0-9]{2,4}") else {
        panic!("the reference pattern does not compile");
    };
    let check = |text: &str| {
        let expected: Vec<(usize, usize)> = pattern
            .find_iter(text)
            .map(|core| (core.start(), core.end()))
            .collect();
        assert_eq!(date_cores(text).collect::<Vec<_>>(), expected, "{text:?}");
    };
    // the run bounds (4 digits, 2 in the middle, 2 at the end) and matches that would overlap
    for text in [
        "12345.6.7890123",
        "1.234.56",
        "1.2.3",
        "1.2.34.5.67",
        "1/2/345678.9.10",
        "..1.2..3/4/56",
        "é1.2.20é/3.4.5",
    ] {
        check(text);
    }
    let alphabet = ['0', '1', '2', '3', '4', '5', '.', '/', 'a', 'é'];
    let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15);
    for _ in 0..50_000 {
        let length = rng.below(40);
        let text: String = (0..length)
            .filter_map(|_| {
                let index = usize::try_from(rng.below(alphabet.len() as u64)).ok()?;
                alphabet.get(index).copied()
            })
            .collect();
        check(&text);
    }
}
