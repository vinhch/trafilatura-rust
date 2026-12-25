use super::*;
use crate::cancel::{CHECK_INTERVAL, CheckTrip};

#[test]
fn tree_readers_stop_when_cancelled() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let tree = document("<title>a</title>", "<h1>Heading</h1><p>x</p>");
    let root = tree.root();
    assert_eq!(
        extract_title(&tree, root, &call),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        title_hostname(&tree, root, &call),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        extract_url(&tree, root, None, &call),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        extract_author(&tree, root, &call),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        extract_catstags("tag", &tree, root, &call),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        extract_license(&tree, root, &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn tree_field_patterns_compile() {
    assert!(LICENSE_REGEX.is_some());
    assert!(TEXT_LICENSE_REGEX.is_some());
    assert!(META_URL.is_some());
    assert!(TITLE_SPLIT.is_some());
    assert!(NON_WORD.is_some());
    assert!(TITLE_AFTER_HEADLINE.is_some());
    assert!(TITLE_BEFORE_HEADLINE.is_some());
    assert!(HOSTNAME_REGEX.is_some());
}

#[test]
fn title_element_separators() {
    // oracle: TITLE_SEPARATORS code points; examine_title_element(parse_document(html))[1:]
    for code in [
        0x2013, 0x2022, 0xb7, 0x2014, 0x7c, 0x2044, 0x2a, 0x22c6, 0x7e, 0x2039, 0xab, 0x3c, 0x203a,
        0xbb, 0x3e, 0x3a, 0x2d,
    ] {
        let separator = char::from_u32(code).unwrap();
        let tree = document(&format!("<title>Aa {separator} Bb</title>"), "");
        assert_eq!(
            examine_title_element(&tree, tree.root(), &Call::default())
                .unwrap()
                .1
                .as_deref(),
            Some("Aa"),
            "{code:x}"
        );
    }
    for code in [0x2f, 0x2b, 0x2c, 0x5f, 0x2212, 0x2015] {
        let separator = char::from_u32(code).unwrap();
        let tree = document(&format!("<title>Aa {separator} Bb</title>"), "");
        assert_eq!(
            examine_title_element(&tree, tree.root(), &Call::default())
                .unwrap()
                .1,
            None,
            "{code:x}"
        );
    }
}

#[test]
fn title_element_parts_follow_the_last_separator_and_need_both_sides() {
    // oracle: examine_title_element(parse_document(html))
    for (title, expected) in [
        (
            "Aa - Bb - Cc",
            ("Aa - Bb - Cc", Some("Aa - Bb"), Some("Cc")),
        ),
        ("- Bb", ("- Bb", None, None)),
        ("Aa -", ("Aa -", None, None)),
    ] {
        let tree = document(&format!("<title>{title}</title>"), "");
        let (full, first, second) =
            examine_title_element(&tree, tree.root(), &Call::default()).unwrap();
        assert_eq!(
            (full.as_str(), first.as_deref(), second.as_deref()),
            expected,
            "{title}"
        );
    }
}

#[test]
fn title_element_outside_the_head_is_ignored() {
    // oracle: examine_title_element(parse_document(html))
    let tree = document("", "<title>Aa - Bb</title>");
    assert_eq!(
        examine_title_element(&tree, tree.root(), &Call::default()).unwrap(),
        (String::new(), None, None)
    );
}

#[test]
fn catstags_rel_links_are_checked_every_check_interval() {
    // Links that no selector or href pattern takes reach the rel fallback. Each collected link adds
    // the check of its own text walk and one check per CHECK_INTERVAL links to the loop's count; the
    // same links with a rel that does not match add neither.
    let links = 3 * CHECK_INTERVAL;
    let count = |rel: &str| {
        let body = format!(r#"<a rel="{rel}" href="/x">t</a>"#).repeat(links);
        let tree = document("", &body);
        let counting = CheckTrip::counting();
        let found =
            extract_catstags("tag", &tree, tree.root(), &Call::default().trip(&counting)).unwrap();
        (found.len(), counting.checks())
    };
    let (taken, taken_checks) = count("tag");
    let (skipped, skipped_checks) = count("nofollow");
    assert_eq!((taken, skipped), (links, 0));
    assert_eq!(taken_checks, skipped_checks + links + 3);

    let tree = document("", &r#"<a rel="tag" href="/x">t</a>"#.repeat(links));
    assert_every_check_stops(|call| extract_catstags("tag", &tree, tree.root(), call));
}
