use super::*;

#[test]
fn url_canonical_relative_and_protocol_relative() {
    // oracle: extract_url(parse_document(html), default_url)
    assert_eq!(
        url_of(
            r#"<meta property="og:url" content="https://example.org/base"><link rel="canonical" href="/p">"#,
            None
        )
        .as_deref(),
        Some("https://example.org/p")
    );
    assert_eq!(
        url_of(
            r#"<meta name="author" content="https://x.example/a"><meta name="twitter:site" content="https://tw.example/b"><link rel="canonical" href="/p?utm_source=a&b=1">"#,
            None
        )
        .as_deref(),
        Some("https://tw.example/p?b=1")
    );
    assert_eq!(
        url_of(
            r#"<link rel="canonical" href="/p">"#,
            Some("https://dflt.example/d")
        )
        .as_deref(),
        Some("https://dflt.example/d")
    );
    assert_eq!(
        url_of(r#"<link rel="canonical" href="//h.example.org/p">"#, None).as_deref(),
        Some("https://h.example.org/p")
    );
}

#[test]
fn url_invalid_canonical_returns_the_default_unvalidated() {
    let head = r#"<link rel="canonical" href="nope">"#;
    // oracle: extract_url(parse_document(html), default_url)
    assert_eq!(
        url_of(head, Some("not valid")).as_deref(),
        Some("not valid")
    );
    assert_eq!(url_of(head, None), None);
    assert_eq!(url_of("", None), None);
    assert_eq!(url_of("", Some("")).as_deref(), Some(""));
}

#[test]
fn url_selectors_in_order() {
    // oracle: extract_url(parse_document(html))
    assert_eq!(
        url_of(
            r#"<link rel="canonical" href=""><base href="https://b.example.org/x">
            <link rel="alternate" hreflang="x-default" href="https://alt.example.org/">"#,
            None
        )
        .as_deref(),
        Some("https://b.example.org/x")
    );
    assert_eq!(
        url_of(
            r#"<link rel="alternate" hreflang="x-default" href="https://alt.example.org/y">"#,
            None
        )
        .as_deref(),
        Some("https://alt.example.org/y")
    );
}

#[test]
fn sitename_needs_a_dot() {
    // oracle: extract_metadata("<html><head><title>" + title + "</title></head><body/></html>").sitename
    for (title, expected) in [
        ("Page - example.org", Some("example.org")),
        ("Page - Example", None),
        ("example.org: Page", None),
        ("a.b - c.d", None),
        ("No separator.com", None),
        ("Page - ex-ample.co.uk", Some("ex-ample.co.uk")),
        ("Page - example.org2", None),
        ("Page - x.1a", None),
    ] {
        assert_eq!(
            sitename_of(&format!("<title>{title}</title>")).as_deref(),
            expected,
            "{title}"
        );
    }
    assert_eq!(sitename_of(""), None);
}

#[test]
fn hostname_regex_follows_the_python_classes() {
    // oracle: extract_metadata("<html><head><title>Page - " + text + "</title></head><body/></html>").sitename
    // for each text: `\w` takes a non-ASCII digit and `_` in a label but no combining mark; the top-level
    // class `[^\W\d_]` takes none of the three; the `xn--` form is lower-case only
    for (text, expected) in [
        ("example.e\u{301}x", None),
        ("ex\u{301}ample.com", None),
        ("example.ab\u{663}", None),
        ("ex\u{663}ample.com", Some("ex\u{663}ample.com")),
        ("example.ab_", None),
        ("ex_ample.com", Some("ex_ample.com")),
        ("example.\u{e9}x", Some("example.\u{e9}x")),
        ("example.xn--p1ai", Some("example.xn--p1ai")),
        ("example.xn--P1ai", None),
        ("example.c\u{301}o", None),
    ] {
        assert_eq!(
            sitename_of(&format!("<title>Page - {text}</title>")).as_deref(),
            expected,
            "{text:?}"
        );
    }
}

#[test]
fn catstags_href_regex_returns_the_raw_texts() {
    // oracle: extract_catstags(metatype, html.fromstring(html)); the empty text and the duplicates stay,
    // `Document.clean_and_trim` drops them (`clean_and_trim_list_items_are_cleaned_and_deduplicated`)
    let links = r#"<div class="entry-meta"><a href="/category/news">News</a> <a href="/categories/Tech">Tech</a>
        <a href="/categories/news">News</a> <a href="/tags/x">Tag X</a> <a href="/category/empty"> </a></div>"#;
    assert_eq!(
        catstags_of("category", "", links),
        owned(&["News", "Tech", "News", ""])
    );
    assert_eq!(
        catstags_of(
            "category",
            "",
            r#"<div class="entry-meta"><a href="/categorys/a">A</a><a href="/categoryies/b">B</a>
            <a href="/categor/c">C</a><a href="/other/d">D</a></div>"#
        ),
        owned(&["C"])
    );
    assert_eq!(
        catstags_of(
            "tag",
            "",
            r#"<div class="meta"><a href="/tag/a">A</a><a href="/tags/b">B</a><a href="/tagy/c">C</a>
            <a href="/tagies/d">D</a><a href="/tags/b">B</a></div>"#
        ),
        owned(&["A", "B", "C", "D", "B"])
    );
}

#[test]
fn catstags_rel_links_are_the_last_resort() {
    // oracle: scripts/oracle.sh, extract_catstags(metatype, load_html(head and body in a page)) per case
    let both = r#"<a rel="nofollow  tag" href="/x">T</a><a rel="category tag" href="/y">C</a>"#;
    for (metatype, head, body, expected) in [
        ("tag", "", r#"<a rel="TAG" href="/x">T</a>"#, vec!["T"]),
        ("tag", "", both, vec!["T"]),
        ("category", "", both, vec!["C"]),
        // no href, an empty text and a rel token that only starts with the type
        (
            "tag",
            "",
            r#"<a rel="tag">no href</a><a rel="tag" href="/z"> </a><a rel="tag" href="/z">Z</a>"#,
            vec!["Z"],
        ),
        ("tag", "", r#"<a rel="tags" href="/z">Z</a>"#, vec![]),
        // the category meta fallback and the href links come first, a link element is no link
        (
            "category",
            r#"<meta property="article:section" content="Sec">"#,
            r#"<a rel="category" href="/z">Z</a>"#,
            vec!["Sec"],
        ),
        (
            "tag",
            "",
            r#"<div class="tags"><a href="/tag/a">A</a></div><a rel="tag" href="/z">Z</a>"#,
            vec!["A"],
        ),
        ("tag", r#"<link rel="tag" href="/z">"#, "<p>x</p>", vec![]),
        // tokens are split on any Python whitespace, duplicates stay
        (
            "tag",
            "",
            "<a rel=\"nofollow\u{a0}tag\" href=\"/x\">T</a>",
            vec!["T"],
        ),
        (
            "tag",
            "",
            r#"<a rel="tag" href="/a">A</a><a rel="tag" href="/a">A</a>"#,
            vec!["A", "A"],
        ),
    ] {
        assert_eq!(
            catstags_of(metatype, head, body),
            owned(&expected),
            "{body}"
        );
    }
}

#[test]
fn catstags_article_section_fallback_is_for_categories_only() {
    // oracle: extract_catstags(metatype, parse_document(html))
    let head = r#"<meta property="article:section" content="Sec"><meta name="my-subject" content="Subj">
        <meta name="subject"><meta property="article:section" content="Sec">"#;
    assert_eq!(
        catstags_of("category", head, "<p>x</p>"),
        owned(&["Sec", "Subj", "Sec"])
    );
    assert_eq!(
        catstags_of(
            "tag",
            r#"<meta property="article:section" content="Sec">"#,
            "<p>x</p>"
        ),
        Vec::<String>::new()
    );
}

#[test]
fn license_rel_and_footer() {
    // oracle: extract_license(parse_document(html))
    for (body, expected) in [
        (
            r#"<a rel="nofollow License" href="https://creativecommons.org/licenses/by-nc/4.0/">x</a>"#,
            Some("CC BY-NC 4.0"),
        ),
        (
            r#"<a rel="license" href="/terms"><b>Our</b> Terms</a>"#,
            Some("Our Terms"),
        ),
        (
            r#"<a rel="licensed" href="/terms">Nope</a><a rel="license" href="/t"> </a>"#,
            None,
        ),
        (
            r#"<footer><a href="/licenses/by-sa/3.0/">x</a></footer>"#,
            Some("CC BY-SA 3.0"),
        ),
        (
            r#"<a rel="license" href="/publicdomain/zero/1.0/">x</a>"#,
            Some("CC ZERO 1.0"),
        ),
        (
            r#"<footer><a href="/x">Terms</a><a href="/y">Licensed under Creative Commons BY-SA 4.0 here</a></footer>"#,
            Some("Creative Commons BY-SA 4.0"),
        ),
        (
            r#"<div class="page-footer"><a href="/y">cc by-nc</a></div>"#,
            Some("cc by-nc"),
        ),
        (
            r#"<div id="myfooter"><a href="/y">CC BY 2.5</a></div>"#,
            Some("CC BY 2.5"),
        ),
        (
            r#"<footer><a href="/x">Terms</a></footer><div class="foot"><a href="/y">CC BY</a></div>"#,
            None,
        ),
        (
            r#"<footer><a href="/y">CC BY 2.5</a></footer><a rel="license" href="/t">Plain</a>"#,
            Some("Plain"),
        ),
    ] {
        assert_eq!(license_of(body).as_deref(), expected, "{body}");
    }
}
