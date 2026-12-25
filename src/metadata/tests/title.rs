use super::super::title::{names_site, split_title, strip_site_suffix, title_from_headline};
use super::*;

#[test]
fn split_title_splits_before_the_last_separator_run() {
    // oracle: split_title(title)
    for (title, expected) in [
        ("A - B - C", Some(("A - B", "C"))),
        ("A | - B", Some(("A", "B"))),
        ("C++ - | Site.com", Some(("C++", "Site.com"))),
        ("A  -  B", Some(("A", "B"))),
        ("A\u{a0}|\u{a0}B", Some(("A", "B"))),
        ("Aaa -\nBbb", Some(("Aaa", "Bbb"))),
        ("A * B", Some(("A", "B"))),
        ("A \u{22c6} B", Some(("A", "B"))),
        ("A \u{ab} B", Some(("A", "B"))),
        ("A < B", Some(("A", "B"))),
        // the last run reaches the end of the title: it is no split, the earlier run is not tried
        ("A | B |", Some(("A", "B |"))),
        ("A | B | ", None),
        ("A |", None),
        ("A - ", None),
        ("A -  B  - ", None),
        // a separator needs whitespace on both sides, and only one character of the class
        ("| A", None),
        ("A|B", None),
        ("A -- B", None),
        ("A _ B", None),
        ("A + B", None),
        ("A / B", None),
    ] {
        assert_eq!(split_title(title), expected, "{title:?}");
    }
}

#[test]
fn names_site_follows_the_squashed_name() {
    // oracle: names_site(name, segment, max_extra)
    for (name, segment, max_extra, expected) in [
        ("", "x", 4, false),
        ("abc", "abc", 4, true),
        ("abc", "abcd", 4, false),
        ("abcd", "abcdefgh", 4, true),
        ("abcd", "abcdefghi", 4, false),
        ("abcd", "bcd", 4, false),
        ("abcd", "bc", 4, false),
        ("abcd", "", 4, false),
        // U+0301 is no word character, `²` is one
        ("Cafe\u{301} Gazette", "cafegazette", 0, true),
        ("Foo\u{b2}bar", "foobar", 0, false),
        ("Foo\u{b2}bar", "foo\u{b2}bar", 0, true),
    ] {
        assert_eq!(
            names_site(name, segment, max_extra),
            expected,
            "{name:?} {segment:?} {max_extra}"
        );
    }
}

fn headline_of(title: &str, body: &str, sitename: Option<&str>) -> Option<String> {
    let tree = document("", body);
    let root = tree.root();
    title_from_headline(title, &tree, root, sitename, &Call::default()).unwrap()
}

#[test]
fn title_from_headline_drops_a_heading_that_squashes_to_the_site_name() {
    // oracle: extract_metadata(page).title for the title "---------- | Rain expected" and the h1
    // "----------": the unset site name squashes to "" like the heading does, so it is not a headline
    let title = "---------- | Rain expected";
    let body = "<h1>----------</h1>";
    assert_eq!(headline_of(title, body, None), None);
    assert_eq!(
        headline_of(title, body, Some("Gazette")).as_deref(),
        Some("----------")
    );
}

#[test]
fn title_from_headline_keeps_a_title_whose_kicker_is_as_long_as_the_headline() {
    // oracle: scripts/oracle.sh 'from trafilatura.metadata import title_from_headline' with
    //   title_from_headline(title, tree) for the h1 "Some headline" (13 characters): the kicker
    //   "Thirteen cha:" (13) leaves the title, "Twelve ch:" (10) takes the headline
    let body = "<h1>Some headline</h1>";
    assert_eq!(headline_of("Thirteen cha: Some headline", body, None), None);
    assert_eq!(
        headline_of("Twelve ch: Some headline", body, None).as_deref(),
        Some("Some headline")
    );
}

#[test]
fn title_from_headline_breaks_a_length_tie_in_document_order() {
    // Both headings fold to the title; upstream sorts a set, so its pick follows the hash seed and
    // no oracle value holds (D-39).
    let title = "Editor's Letter: bye, hi!";
    let (curly, single) = (
        "Editor\u{2019}s Letter: bye, hi!",
        "Editor\u{2018}s Letter: bye, hi!",
    );
    assert_eq!(
        headline_of(title, &format!("<h1>{curly}</h1><h1>{single}</h1>"), None).as_deref(),
        Some(curly)
    );
    assert_eq!(
        headline_of(title, &format!("<h1>{single}</h1><h1>{curly}</h1>"), None).as_deref(),
        Some(single)
    );
    // an `itemprop` content counts in its place among the headings
    let content = format!(r#"<meta itemprop="headline" content="{single}"/>"#);
    assert_eq!(
        headline_of(title, &format!("{content}<h1>{curly}</h1>"), None).as_deref(),
        Some(single)
    );
}

#[test]
fn title_from_headline_stops_when_cancelled() {
    let paragraphs = "<p>x</p>".repeat(600);
    let body = format!("{paragraphs}<h1>Mayor opens new library</h1>");
    let checks = assert_every_check_stops(|call| {
        let tree = document("", &body);
        let root = tree.root();
        title_from_headline(
            "Mayor opens new library | The Express",
            &tree,
            root,
            None,
            call,
        )
    });
    assert!(checks >= 3, "{checks}");
}

#[test]
fn headline_and_name_lengths_count_characters_not_bytes() {
    // oracle: extract_metadata(page).title and names_site(name, segment, 4) with these literals
    let nine = "\u{c4}\u{d6}\u{dc}".repeat(3);
    let ten = format!("{nine}\u{c4}");
    // nine two-byte characters are 18 bytes but under the ten-character floor
    assert_eq!(
        headline_of(
            &format!("{nine} | Rain expected"),
            &format!("<h1>{nine}</h1>"),
            None
        ),
        None
    );
    assert_eq!(
        headline_of(
            &format!("{ten} | Rain expected"),
            &format!("<h1>{ten}</h1>"),
            None
        ),
        Some(ten)
    );
    // a kicker of 8 characters (15 bytes) is shorter than a 12-character headline (12 bytes)
    assert_eq!(
        headline_of(
            "\u{c4}\u{d6}\u{dc}\u{c4}\u{d6}\u{dc}\u{c4}: Headline xyz",
            "<h1>Headline xyz</h1>",
            None
        )
        .as_deref(),
        Some("Headline xyz")
    );
    // a name of four characters (eight bytes) needs a segment of more than three characters
    assert!(!names_site(
        "\u{c4}\u{f6}\u{fc}\u{e4}",
        "\u{e4}\u{f6}\u{fc}",
        4
    ));
    assert!(names_site(
        "\u{c4}\u{f6}\u{fc}\u{e4}",
        "\u{e4}\u{f6}\u{fc}\u{e4}\u{f6}\u{fc}\u{e4}",
        4
    ));
}

#[test]
fn strip_site_suffix_reads_the_host_labels() {
    // oracle: strip_site_suffix(title, None, hostname) for each row
    for (title, hostname, expected) in [
        // `news` is a generic first label, and `example` does not name the segment
        ("Story - News", Some("news.example.com"), "Story - News"),
        ("Story - News", Some("www.news.example.com"), "Story - News"),
        ("Story - News", None, "Story - News"),
        // one leading `www.` is dropped, so the first label is `www` only for a second one
        ("Story - Www", Some("www.example.com"), "Story - Www"),
        ("Story - Www", Some("www.www.example.com"), "Story"),
        ("Story - Mysite", Some("www.mysite.org"), "Story"),
        ("Story - Edition", Some("edition.cnn.com"), "Story"),
        ("Story - Cnn", Some("edition.cnn.com"), "Story"),
        ("Story - Example", Some("EXAMPLE.com"), "Story"),
    ] {
        assert_eq!(
            strip_site_suffix(title, None, hostname),
            expected,
            "{title:?} {hostname:?}"
        );
    }
}
