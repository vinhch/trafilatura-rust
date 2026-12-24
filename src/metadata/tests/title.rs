use super::super::title::{names_site, split_title};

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
