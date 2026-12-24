//! The title tests of upstream `tests/metadata_tests.py` that read the last title segment:
//! `test_title_site_suffix` and `test_title_adjacent_separators`.

use super::sitename::head_page;
use super::*;

#[test]
fn test_title_site_suffix() {
    // A last title segment naming the site is removed, other segments stay.
    #[rustfmt::skip]
    let cases: [(&str, Option<&str>, Option<&str>, &str); 19] = [
        ("Best Tutors | Bold.org", Some("Bold.org"), None, "Best Tutors"),
        ("Best Tutors | Guide", Some("Bold.org"), None, "Best Tutors | Guide"),
        ("Bold.org", Some("Bold.org"), None, "Bold.org"),
        // a last segment inside the site name needs more than 3 characters
        ("Best Tutors | Bold", Some("Bold.org"), None, "Best Tutors"),
        ("Best Tutors | Bol", Some("Bold.org"), None, "Best Tutors | Bol"),
        // separator characters belonging to the title stay
        ("Who is A* | Bold.org", Some("Bold.org"), None, "Who is A*"),
        ("Arrow -> | Bold.org", Some("Bold.org"), None, "Arrow ->"),
        // the host, its subdomain or its registered domain name the site
        ("Release notes - Example", None, Some("https://www.example.org/a"), "Release notes"),
        ("Release notes - Example", None, Some("https://example.blog.org/a"), "Release notes"),
        ("Release notes - Example", None, Some("https://edition.example.org/a"), "Release notes"),
        // a short last segment found inside the hostname is not a site name
        ("Fast and Furious - X", None, Some("https://example.com/a"), "Fast and Furious - X"),
        // a host label inside the segment or the segment inside a host label
        ("Azure Functions | Microsoft Azure", None, Some("https://azure.microsoft.com/a"), "Azure Functions"),
        ("Hooks at a Glance – React", None, Some("https://legacy.reactjs.org/a"), "Hooks at a Glance"),
        // a generic first host label does not name the site
        ("Election results - live news", None, Some("https://news.bbc.co.uk/a"), "Election results - live news"),
        ("Election results - live news", None, Some("https://NEWS.bbc.co.uk/a"), "Election results - live news"),
        ("Election results - BBC", None, Some("https://news.bbc.co.uk/a"), "Election results"),
        // the site name plus a short word names the site, plus more words it does not
        ("Release notes - Example Blog", Some("Example"), None, "Release notes"),
        ("Release notes - Example Media", Some("Example"), None, "Release notes - Example Media"),
        ("Python 3.14 - What is new in Python", Some("Python"), None, "Python 3.14 - What is new in Python"),
    ];
    for (title, sitename, url, expected) in cases {
        let site = sitename
            .map(|name| format!(r#"<meta property="og:site_name" content="{name}"/>"#))
            .unwrap_or_default();
        let page = head_page(&format!(
            r#"<meta property="og:title" content="{title}"/>{site}"#
        ));
        let metadata = common::metadata(&page, url, true, &[]).unwrap();
        assert_eq!(metadata.title.as_deref(), Some(expected), "{title}");
    }
}

#[test]
fn test_title_adjacent_separators() {
    let metadata = extract(&head_page("<title>C++ - | Site.com</title>"));
    assert_eq!(metadata.title.as_deref(), Some("C++"));
    assert_eq!(metadata.sitename.as_deref(), Some("Site.com"));
}

#[test]
fn title_site_name_comparison_uses_python_word_characters() {
    // oracle: extract_metadata(head_page(og:title + og:site_name)).title. The two Python edges that
    // Rust's `\w` gets wrong: a combining mark and `²` or an Arabic-Indic digit with it.
    let cases = [
        // U+0301 is no word character, so it drops out of both names
        (
            "Rain expected | Cafe\u{301} Gazette",
            "Cafe Gazette",
            "Rain expected",
        ),
        // `²` (U+00B2) and the Arabic-Indic digit three (U+0663) are word characters: six of them are
        // more than the four extra characters a site name allows
        (
            "Rain expected | Foobar\u{b2}\u{b2}\u{b2}\u{b2}\u{b2}\u{b2}",
            "Foobar",
            "Rain expected | Foobar\u{b2}\u{b2}\u{b2}\u{b2}\u{b2}\u{b2}",
        ),
        (
            "Rain expected | Foobar\u{663}\u{663}\u{663}\u{663}\u{663}\u{663}",
            "Foobar",
            "Rain expected | Foobar\u{663}\u{663}\u{663}\u{663}\u{663}\u{663}",
        ),
        ("Rain expected | Foobar\u{b2}", "Foobar", "Rain expected"),
        ("Rain expected | Foobar\u{663}", "Foobar", "Rain expected"),
        // `_` is a word character, so `foo_bar` is not `foobar`
        (
            "Rain expected | foo_bar",
            "Foo Bar",
            "Rain expected | foo_bar",
        ),
    ];
    for (title, sitename, expected) in cases {
        let page = head_page(&format!(
            r#"<meta property="og:title" content="{title}"/><meta property="og:site_name" content="{sitename}"/>"#
        ));
        let metadata = common::metadata(&page, None, true, &[]).unwrap();
        assert_eq!(metadata.title.as_deref(), Some(expected), "{title:?}");
    }
}
