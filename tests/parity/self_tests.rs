use super::*;

mod metadata;
mod output;

#[test]
fn gate_skips_only_when_fixtures_are_not_required() {
    assert_eq!(gate(false, false, None), Ok(false));
    assert!(gate(true, false, None).is_err());
    assert!(gate(true, true, Some(0)).is_err());
    assert_eq!(gate(false, true, Some(0)), Ok(true));
    assert_eq!(gate(true, true, Some(3)), Ok(true));
}

#[test]
fn accepted_page_counts_against_the_cap() {
    let ids: Vec<String> = (0..11).map(|i| format!("page{i}")).collect();
    let accepted: Vec<(&str, &str, &str)> =
        ids.iter().map(|id| (id.as_str(), "txt", "D-1")).collect();
    let classed: Vec<&str> = ids.iter().map(String::as_str).collect();
    assert_eq!(
        accepted_failures(&accepted, "txt", &classed, 10),
        ["txt: 11 accepted pages, the cap is 10"]
    );
    assert!(accepted_failures(&accepted[..10], "txt", &classed[..10], 10).is_empty());
}

#[test]
fn stale_accepted_entry_fails() {
    let accepted = [("page", "tree", "D-n")];
    assert_eq!(
        accepted_failures(&accepted, "tree", &[], 10),
        ["tree: stale accepted entry page"]
    );
    assert!(accepted_failures(&accepted, "tree", &["page"], 10).is_empty());
    assert!(accepted_failures(&accepted, "txt", &[], 10).is_empty());
}

#[test]
fn accept_relabels_only_listed_port_bugs() {
    let accepted = [("page", "tree", "D-n")];
    let mut listed = vec!["match", "port-bug"];
    accept(&accepted, "tree", "page", &mut listed);
    assert_eq!(listed, ["match", "accepted"]);
    let mut other_format = vec!["port-bug"];
    accept(&accepted, "txt", "page", &mut other_format);
    let mut other_page = vec!["port-bug"];
    accept(&accepted, "tree", "other", &mut other_page);
    assert_eq!(other_format, ["port-bug"]);
    assert_eq!(other_page, ["port-bug"]);
}

#[test]
fn non_utf8_page_difference_is_port_bug() {
    let expected = Some("html\n  p\n    #text \"bliżej\"\n".to_string());
    let actual = Some("html\n  p\n    #text \"bli¿ej\"\n".to_string());
    assert_eq!(classify_page("p.html", &expected, &actual).0, ["port-bug"]);
    let decoded: Result<String, ExtractError> = Ok("bli¿ej".to_string());
    let case = OutputCase {
        source: "page.html",
        expected: Some("bliżej"),
        upstream_error: false,
        actual: &decoded,
        known_values: &[],
    };
    assert_eq!(classify_output(&case).0, ["port-bug"]);
}

#[test]
fn gate_counts_non_utf8_port_bugs() {
    // The classes decide, not the encoding of the page: a non-UTF-8 page with `port-bug` counts.
    let rows = vec![
        ("first".to_string(), vec!["port-bug"]),
        ("clean".to_string(), vec!["match"]),
        ("mixed".to_string(), vec!["match", "port-bug"]),
    ];
    assert_eq!(gate_port_bugs(rows.into_iter()), ["first", "mixed"]);
}

fn text_page(id: &str, hunk_count: usize) -> Page {
    let expected: String = (0..hunk_count)
        .map(|k| format!("same{k}\nold{k}\n"))
        .collect();
    let actual: String = (0..hunk_count)
        .map(|k| format!("same{k}\nnew{k}\n"))
        .collect();
    let (expected, actual) = (Some(expected), Some(actual));
    let (classes, hunks) = classify_page("p.html", &expected, &actual);
    Page {
        id: id.to_string(),
        classes,
        valid_utf8: true,
        hunks,
        expected,
        actual,
    }
}

fn entry(format: &str, page: &str, class: &'static str, hunk: &str) -> HunkEntry {
    HunkEntry {
        format: format.to_string(),
        page: page.to_string(),
        class,
        hunk: hunk.to_string(),
    }
}

fn listing_dir(name: &str) -> PathBuf {
    std::env::temp_dir().join(format!("parity-hunk-listing-{}-{name}", std::process::id()))
}

#[test]
fn hunk_entries_collect_every_hunk_beyond_the_print_caps() {
    let pages: Vec<Page> = (0..25)
        .map(|i| text_page(&format!("page{i}"), 12))
        .collect();
    assert!(pages.len() > DIFF_PAGES && pages[0].hunks.len() > DIFF_LINES);
    let entries = tree_entries(&pages);
    assert_eq!(entries.len(), 300);
    assert!(
        entries
            .iter()
            .all(|e| e.format == "html" && e.class == "port-bug")
    );
}

#[test]
fn hunk_entries_record_a_whole_page_port_bug() {
    let expected = Some("html\n".to_string());
    let (classes, hunks) = classify_page("p.html", &expected, &None);
    let page = Page {
        id: "p".to_string(),
        classes,
        valid_utf8: true,
        hunks,
        expected,
        actual: None,
    };
    let entries = tree_entries(&[page, text_page("same", 0)]);
    assert_eq!(entries.len(), 1);
    assert_eq!(
        (
            entries[0].page.as_str(),
            entries[0].class,
            entries[0].hunk.as_str()
        ),
        ("p", "port-bug", "whole")
    );
}

#[test]
fn hunk_identity_survives_a_shift_of_the_crate_side_position() {
    let expected = ["k", "old"];
    let early = hunk_identity(
        &expected,
        &["k", "new"],
        &Hunk {
            expected: 1..2,
            actual: 1..2,
        },
    );
    let late = hunk_identity(
        &expected,
        &["x", "y", "z", "w", "k", "new"],
        &Hunk {
            expected: 1..2,
            actual: 5..6,
        },
    );
    assert_eq!(early, late);
    let other = hunk_identity(
        &expected,
        &["k", "other"],
        &Hunk {
            expected: 1..2,
            actual: 1..2,
        },
    );
    assert_ne!(early, other);
    assert!(early.starts_with("-2,1#"));
    assert_eq!(early.len(), "-2,1#".len() + 8);
}

#[test]
fn hunk_listing_is_sorted_and_tab_separated() {
    let dir = listing_dir("sorted");
    let entries = vec![
        entry("txt", "b", "port-bug", "-1,1#00000000"),
        entry("html", "z", "port-bug", "whole"),
        entry("html", "a", "known", "title"),
    ];
    write_hunk_listing("output", entries, &dir).unwrap();
    let text = std::fs::read_to_string(dir.join("hunks-output.tsv")).unwrap();
    assert_eq!(
        text,
        "html\ta\tknown\ttitle\nhtml\tz\tport-bug\twhole\ntxt\tb\tport-bug\t-1,1#00000000\n"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}

#[test]
fn hunk_listing_keeps_port_bug_entries_of_each_report() {
    let dir = listing_dir("reports");
    let output = OutputResult {
        id: "o".to_string(),
        format: "txt",
        classes: vec!["port-bug"],
        valid_utf8: true,
        hunks: vec![],
        expected: Some("a\n".to_string()),
        actual: None,
    };
    let meta = |id: &str, classes: Vec<&'static str>, fields: Vec<MetaField>| MetaPage {
        id: id.to_string(),
        classes,
        valid_utf8: true,
        checked: true,
        fields,
        whole: None,
    };
    let field = MetaField {
        name: "title".to_string(),
        expected: json!("a"),
        actual: json!("b"),
        class: "port-bug",
    };
    let pages = [
        meta("m", vec!["port-bug"], vec![field]),
        meta("n", vec!["port-bug"], vec![]),
        meta("ok", vec!["match"], vec![]),
    ];
    write_hunk_listing("tree", tree_entries(&[text_page("t", 1)]), &dir).unwrap();
    write_hunk_listing("output", output_entries(&[output]), &dir).unwrap();
    write_hunk_listing("metadata", metadata_entries(&pages), &dir).unwrap();
    let read =
        |report: &str| std::fs::read_to_string(dir.join(format!("hunks-{report}.tsv"))).unwrap();
    assert!(read("tree").starts_with("html\tt\tport-bug\t-2,1#"));
    assert_eq!(read("output"), "txt\to\tport-bug\twhole\n");
    assert_eq!(
        read("metadata"),
        "metadata\tm\tport-bug\ttitle\nmetadata\tn\tport-bug\twhole\n"
    );
    std::fs::remove_dir_all(&dir).unwrap();
}
