use std::borrow::Cow;

use super::*;
use crate::cancel::CHECK_INTERVAL;
use crate::cancel::CheckTrip;
use crate::dom::parse_fragment;
use crate::settings::Document;

fn tree(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).expect("parses")
}

/// `textfilter` of a `<p>` with this text and tail.
fn filtered(text: Option<&str>, tail: Option<&str>) -> bool {
    let mut tree =
        parse_fragment("<p></p>", &ParseLimits::default(), &Call::default()).expect("parses");
    let p = tree.children(tree.root()).next().expect("p");
    let node = tree.node_mut(p);
    node.text = text.map(Into::into);
    node.tail = tail.map(Into::into);
    textfilter(&tree, p)
}

type Row = (
    String,
    Vec<(String, String)>,
    Option<String>,
    Option<String>,
);

fn row(tag: &str, attrs: &[(&str, &str)], text: Option<&str>, tail: Option<&str>) -> Row {
    (
        tag.to_string(),
        attrs
            .iter()
            .map(|(k, v)| (k.to_string(), v.to_string()))
            .collect(),
        text.map(String::from),
        tail.map(String::from),
    )
}

/// Every element of `html` after `sanitize_tree`, as (tag, attributes, text, tail). The
/// libxml2 (the oracle) makes no empty `head` for this markup, so none is left out.
fn sanitized(html: &str) -> Vec<Row> {
    let mut tree = tree(&format!("<html><body>{html}</body></html>"));
    let root = tree.root();
    sanitize_tree(&mut tree, root, &Call::default()).expect("not cancelled");
    tree.iter(root, &[])
        .filter(|&id| &*tree.node(id).name != "head")
        .map(|id| {
            let node = tree.node(id);
            (
                node.name.to_string(),
                node.attrs
                    .iter()
                    .map(|(k, v)| (k.to_string(), v.to_string()))
                    .collect(),
                node.text.as_deref().map(str::to_owned),
                node.tail.as_deref().map(str::to_owned),
            )
        })
        .collect()
}

#[test]
fn text_patterns_compile() {
    assert!(RE_FILTER.is_some());
    assert!(IMAGE_EXTENSION.is_some());
    assert!(RE_HTML_LANG.is_some());
}

#[test]
fn trim_uses_python_whitespace() {
    // oracle: trim("\tTest  "), trim("\t\tTest  Test\r\n")
    assert_eq!(trim("\tTest  "), "Test");
    assert_eq!(trim("\t\tTest  Test\r\n"), "Test Test");
    // oracle: trim("a\x1cb\xa0c" + chr(0x200b) + "d")
    assert_eq!(trim("a\x1cb\u{a0}c\u{200b}d"), "a b c\u{200b}d");
    // oracle: trim(""), trim(" \x1c "), trim("\xa0a\tb\n\nc "), trim("one")
    assert_eq!(trim(""), "");
    assert_eq!(trim(" \x1c "), "");
    assert_eq!(trim("\u{a0}a\tb\n\nc "), "a b c");
    assert_eq!(trim("one"), "one");
}

#[test]
fn trim_borrows_clean_input() {
    for clean in [
        "",
        "one",
        "a b c",
        "caf\u{e9} \u{65e5}\u{672c}",
        "a\u{200b}b",
    ] {
        assert!(matches!(trim(clean), Cow::Borrowed(_)), "{clean:?}");
    }
    for dirty in [" ", " a", "a ", "a  b", "a\tb", "a\u{a0}b", "a\u{1c}b"] {
        assert!(matches!(trim(dirty), Cow::Owned(_)), "{dirty:?}");
    }
    assert_eq!(trim_owned(String::from("a b")), "a b");
    assert_eq!(trim_owned(String::from(" a  b ")), "a b");
}

#[test]
fn trim_collapses_every_whitespace_run() {
    // oracle: trim(s) for each input; U+2003 and U+3000 are Python whitespace, U+200B is not
    for (input, expected) in [
        ("", ""),
        ("   \t\n", ""),
        ("  lead", "lead"),
        ("trail  ", "trail"),
        ("a  b", "a b"),
        ("a\tb", "a b"),
        ("a\nb", "a b"),
        ("a\u{a0}b", "a b"),
        ("a \u{2003}b", "a b"),
        ("\u{3000}a\u{3000}", "a"),
        ("a b c", "a b c"),
        (
            "caf\u{e9} na\u{ef}ve \u{65e5}\u{672c}",
            "caf\u{e9} na\u{ef}ve \u{65e5}\u{672c}",
        ),
        ("caf\u{e9}  \u{65e5}\u{672c}", "caf\u{e9} \u{65e5}\u{672c}"),
    ] {
        assert_eq!(trim(input), expected, "{input:?}");
    }
}

#[test]
fn line_processing_matches_python() {
    // oracle: line_processing(*args)
    let table: &[(&str, bool, bool, Option<&str>)] = &[
        ("a\nb", false, false, Some("a b")),
        ("a.\nb", false, false, Some("a. b")),
        ("p\nq", false, false, Some("p q")),
        ("P\nQ", false, false, Some("P Q")),
        ("{\nz", false, false, Some("{ z")),
        ("}\nz", false, false, Some("} z")),
        ("x>\ny", false, false, Some("x> y")),
        ("a\n\nb", false, false, Some("a b")),
        ("p\n\nq", false, false, Some("p q")),
        ("&nbsp;x", false, false, Some("x")),
        ("  \x1c ", false, false, None),
        ("", false, false, None),
        ("&#13;&#10;a&#10;b", false, false, Some("a b")),
        ("a\nb", true, false, Some("a\nb")),
        ("a\nb", false, true, Some("a b")),
        (" a ", false, true, Some(" a ")),
        (" a ", true, true, Some(" a ")),
        ("\u{a0}a\n", false, true, Some(" a ")),
        ("a\0b", false, false, Some("ab")),
        ("  x  \n  y ", false, false, Some("x y")),
        ("\n", false, false, None),
        ("   ", false, true, None),
        ("a\x1cb", true, false, Some("a\x1cb")),
        ("a\u{200b}b", false, false, Some("ab")),
    ];
    for &(line, preserve, trailing, expected) in table {
        assert_eq!(
            line_processing(line, preserve, trailing).as_deref(),
            expected,
            "{line:?} {preserve} {trailing}"
        );
    }
}

#[test]
fn sanitize_matches_python() {
    // oracle: sanitize(*args)
    let table: &[(&str, bool, bool, Option<&str>)] = &[
        (
            "Hello\nworld\u{2424}\n\u{85}c\n  \n d  e ",
            false,
            false,
            Some("Hello\nworld\nc\nd e"),
        ),
        ("a\nb", false, true, Some("a b")),
        ("  a\n b ", true, false, Some("  a\n b ")),
        ("x\u{2424}y", false, false, Some("xy")),
        ("", false, false, Some("")),
        ("  ", false, true, None),
        ("a\n\n  b\x0bc", false, false, Some("a\nb\nc")),
        ("a\r\nb\rc", false, false, Some("a\nb\nc")),
        ("&nbsp;a\n&#10;b", false, false, Some("a\nb")),
        ("Test&nbsp;Text", false, false, Some("Test Text")),
        ("  a b  ", true, true, Some("  a b  ")),
        ("\ta\n", true, false, Some("\ta")),
        // oracle: sanitize("a\n␤\nb"), sanitize("x &nbsp;y\n&#13;")
        ("a\n\u{2424}\nb", false, false, Some("a\n\nb")),
        ("x &nbsp;y\n&#13;", false, false, Some("x y")),
    ];
    for &(text, preserve, trailing, expected) in table {
        assert_eq!(
            sanitize(text, preserve, trailing, &Call::default())
                .unwrap()
                .as_deref(),
            expected,
            "{text:?} {preserve} {trailing}"
        );
    }
}

#[test]
fn control_characters_follow_python_printable_and_space() {
    // oracle: remove_control_characters(s)
    let table = [
        ("abc", "abc"),
        ("a\0b\x1fc\x7fd\u{200b}e\u{ad}f", "ab\x1fcdef"),
        ("a\tb\nc\u{a0}d\x1c", "a\tb\nc\u{a0}d\x1c"),
        ("\u{feff}x", "x"),
        ("a\u{e000}b\u{10ffff}c", "abc"),
        ("", ""),
        ("\u{2028}x\u{2029}", "\u{2028}x\u{2029}"),
        // oracle: remove_control_characters("a‌b‍c"), remove_control_characters("a‌b\x07‍c")
        ("a\u{200c}b\u{200d}c", "a\u{200c}b\u{200d}c"),
        ("a\u{200c}b\x07\u{200d}c", "a\u{200c}b\u{200d}c"),
    ];
    for (input, expected) in table {
        assert_eq!(remove_control_characters(input), expected, "{input:?}");
    }
    // Clean input is borrowed, not copied.
    assert!(matches!(remove_control_characters("abc"), Cow::Borrowed(_)));
    // oracle: return_printables_and_spaces(c)
    let kept: Vec<Option<char>> = [
        'a', '\0', ' ', '\x1c', '\u{ad}', '\u{a0}', '\u{200c}', '\u{200d}',
    ]
    .into_iter()
    .map(return_printables_and_spaces)
    .collect();
    assert_eq!(
        kept,
        [
            Some('a'),
            None,
            Some(' '),
            Some('\x1c'),
            None,
            Some('\u{a0}'),
            Some('\u{200c}'),
            Some('\u{200d}')
        ]
    );
}

#[test]
fn test_remove_control_characters() {
    for text in ["plain text", "a\nb\tc\u{a0}d\u{2028}e", ""] {
        assert_eq!(remove_control_characters(text), text);
    }
    assert_eq!(remove_control_characters("a\nb\x07c\u{200b}d"), "a\nbcd");
    assert_eq!(remove_control_characters("\x00\x07"), "");
    // zero-width non-joiner and joiner are kept (Persian, Indic scripts, emoji)
    for text in [
        "\u{646}\u{6af}\u{627}\u{647}\u{200c}\u{647}\u{627}",
        "\u{915}\u{94d}\u{200d}\u{937}",
        "\u{1f469}\u{200d}\u{1f4bb}",
    ] {
        assert_eq!(remove_control_characters(text), text);
    }
    assert_eq!(
        remove_control_characters("a\u{200c}b\x07\u{200d}c"),
        "a\u{200c}b\u{200d}c"
    );
}

#[test]
fn test_line_processing() {
    let table: &[(&str, bool, bool, Option<&str>)] = &[
        ("  Test \t text\n", false, false, Some("Test text")),
        ("a\nb.\nc", false, false, Some("a b. c")),
        ("a&nbsp;b&#10;c&#13;d", false, false, Some("a b c d")),
        ("a\u{2028}b\u{a0}c\u{3000}d", false, false, Some("a b c d")),
        ("a\x07b\u{200b}c", false, false, Some("abc")),
        (" \t\n\u{a0}", false, false, None),
        ("&nbsp;", false, false, None),
        ("\x07", false, false, None),
        (
            "  keep \n  spacing\x07 ",
            true,
            false,
            Some("  keep \n  spacing "),
        ),
        ("&nbsp;x&#10;", true, false, Some("\u{a0}x\n")),
        (" a  b\n", false, true, Some(" a b ")),
        ("a  b", false, true, Some("a b")),
        ("\ta b", false, true, Some(" a b")),
        (" ", false, true, None),
        // text made only of zero-width joiners is dropped
        ("\u{200c}\u{200d}", false, false, None),
        ("\u{200c} \u{200d}", false, false, None),
        (
            "\u{646}\u{6af}\u{627}\u{647}\u{200c}\u{647}\u{627}",
            false,
            false,
            Some("\u{646}\u{6af}\u{627}\u{647}\u{200c}\u{647}\u{627}"),
        ),
        ("\u{200c}\u{200d}", true, false, None),
        ("  \u{200c}\u{200d}  ", true, false, None),
    ];
    for &(line, preserve, trailing, expected) in table {
        assert_eq!(
            line_processing(line, preserve, trailing).as_deref(),
            expected,
            "{line:?} {preserve} {trailing}"
        );
    }
}

#[test]
fn text_chars_test_matches_python() {
    // oracle: text_chars_test(s) for None, "", " ", "\x1c\n", " a ", "\xa0", "‌‍",
    // "‌ a", " ‍ ", "‌a"
    let results: Vec<bool> = [
        None,
        Some(""),
        Some(" "),
        Some("\x1c\n"),
        Some(" a "),
        Some("\u{a0}"),
        Some("\u{200c}\u{200d}"),
        Some("\u{200c} a"),
        Some(" \u{200d} "),
        Some("\u{200c}a"),
    ]
    .into_iter()
    .map(text_chars_test)
    .collect();
    assert_eq!(
        results,
        [
            false, false, false, false, true, false, false, true, false, true
        ]
    );
}

#[test]
fn textfilter_matches_python() {
    // oracle: textfilter(element) with the text set; a text lxml cannot hold ("\x1c") is
    // evaluated with the body of upstream's `textfilter` on the string
    let table: &[(&str, bool)] = &[
        ("Mehr zum Thema:", true),
        ("More on this topic", true),
        ("Print", true),
        ("\x1c", true),
        ("PR\u{130}NT", true),
        ("P\u{131}nterest", true),
        ("Faceboo\u{212a}", true),
        ("Test Text", false),
        ("Instagram", true),
        ("\t\t", true),
        ("More on this", true),
        ("More on this 123456789", false),
        ("More on this 12345678", false),
        ("  Print", true),
        ("Share\nPrint", true),
        ("Print\nShare", true),
        ("E-Mail", true),
        ("EMAIL", true),
        ("Mehr zum Thema", true),
        ("\u{b2}Print", false),
        ("Print\u{b2}", false),
        ("Xing\u{345}", false),
        ("\u{345}Xing", true),
        ("Pocket\x1c", true),
        ("Linkedin", true),
        ("LINKEDIN", true),
        ("\u{17f}ina", false),
        ("Twitter", true),
        ("Drucken!", false),
        ("!!Drucken", true),
        ("Pdf", true),
        ("QQ", true),
        ("x\u{2028}Print", true),
        ("Print\x1cx", true),
        ("More on this\u{85}", true),
    ];
    for &(text, expected) in table {
        assert_eq!(filtered(Some(text), None), expected, "{text:?}");
    }
}

#[test]
fn textfilter_reads_tail_only_without_text() {
    // oracle: textfilter(element) with text/tail set
    assert!(filtered(None, Some("Print")));
    assert!(filtered(None, None));
    assert!(!filtered(Some("x"), Some("Print")));
    assert!(filtered(None, Some(" ")));
}

#[test]
fn is_image_file_matches_python() {
    let long = |tail: usize| format!("{}.jpg", "x".repeat(tail));
    // oracle: is_image_file(s)
    let table: Vec<(Option<String>, bool)> = vec![
        (Some("a.jpg?x=1".into()), true),
        (Some("a.jpgx".into()), false),
        (Some("a.jpg\u{b2}".into()), false),
        (Some(long(8189)), false), // 8193 characters
        (Some(long(8188)), true),  // 8192 characters
        (Some(long(8190)), false),
        (None, false),
        (Some(String::new()), false),
        (Some("A.JPG".into()), true),
        (Some("a.jpeg".into()), true),
        (Some("a.heic".into()), true),
        (Some("a.hei\u{131}".into()), false),
        (Some("a.AV\u{130}F".into()), true),
        (Some("a.png".into()), true),
        (Some(".png".into()), false),
        (Some(" .png".into()), false),
        (Some("a b.png".into()), true),
        (Some("a.png.txt".into()), true),
        (Some("a.png.".into()), true),
        (Some("a.png_".into()), false),
        (Some("a.png-".into()), true),
        (Some("a.webp\u{e9}".into()), false),
        (Some("a.gif\x1c".into()), true),
        (Some("a.bmp\u{200b}".into()), true),
        (Some("x.jpg\u{345}".into()), true),
        (Some("a.webP\u{212a}".into()), false),
        (Some("\u{17f}.JPG".into()), true),
    ];
    for (src, expected) in table {
        let shown: String = src.iter().flat_map(|s| s.chars().take(40)).collect();
        assert_eq!(is_image_file(src.as_deref()), expected, "{shown:?}");
    }
}

#[test]
fn image_src_matches_python() {
    let img = |attrs: &str| {
        let tree = parse_fragment(
            &format!("<img {attrs}>"),
            &ParseLimits::default(),
            &Call::default(),
        )
        .expect("parses");
        let img = tree.children(tree.root()).next().expect("img");
        image_src(&tree, img).map(String::from)
    };
    // oracle: image_src(lxml.html.fromstring("<img ...>")) with the attributes in this order
    let table: &[(&str, Option<&str>)] = &[
        (r#"data-src="a.jpg" src="b.png""#, Some("a.jpg")),
        (r#"data-src="a.txt" src="b.png""#, Some("b.png")),
        (r#"src="b.txt" data-srcset="c.webp 2x""#, Some("c.webp")),
        (
            r#"src="b.txt" data-srcset="c.txt" data-src2="d.gif""#,
            Some("d.gif"),
        ),
        ("", None),
        (r#"data-src="a.txt""#, None),
        (r#"src="b.png" data-src-x="c.png""#, Some("b.png")),
        // two valid data-src* values: the first in attribute order wins, not the first by name
        (r#"data-src-b="b.jpg" data-src-a="a.jpg""#, Some("b.jpg")),
        (r#"data-src-a="a.jpg" data-src-b="b.jpg""#, Some("a.jpg")),
        (r#"data-lazy-src="l.jpg" src="b.png""#, Some("l.jpg")),
        (r#"data-original="o.jpg" src="b.png""#, Some("o.jpg")),
        (
            r#"data-src="a.txt" data-lazy-src="l.jpg" data-original="o.jpg""#,
            Some("l.jpg"),
        ),
        (
            r#"data-original="o.jpg" data-lazy-src="l.jpg""#,
            Some("l.jpg"),
        ),
        (r#"data-src="  a.jpg  ""#, Some("a.jpg")),
        (r#"src="  b.png  ""#, Some("b.png")),
        (r#"src="b.png" data-lazy-src="  l.jpg ""#, Some("l.jpg")),
        (r#"srcset="a.jpg 1x, b.jpg 2x""#, Some("a.jpg")),
        (r#"srcset="a.txt, b.jpg 2x""#, Some("b.jpg")),
        (r#"srcset="a.jpg, b.jpg 2x""#, Some("a.jpg")),
        (
            r#"srcset="https://cdn/x?w=100 100w, /y.jpg 200w""#,
            Some("/y.jpg"),
        ),
        (r#"srcset="/y.jpg, /z.jpg""#, Some("/y.jpg")),
        (r#"data-srcset="d.png 1x" srcset="s.png 1x""#, Some("d.png")),
        (r#"srcset="s.png 1x" data-srcset="d.png 1x""#, Some("d.png")),
        (
            r#"srcset="s.png 1x" data-srcset-webp="w.webp 1x""#,
            Some("s.png"),
        ),
        (r#"data-srcset-webp="w.webp 1x""#, Some("w.webp")),
        (
            r#"data-srcset-webp="w.webp 1x" srcset="s.png 1x""#,
            Some("s.png"),
        ),
        (r#"data-src-set="x.png""#, Some("x.png")),
        (r#"data-src="t.txt" data-srcset="a.png 1x""#, Some("a.png")),
        (r#"src="blank.gif""#, Some("blank.gif")),
        (r#"src="dummy.png""#, Some("dummy.png")),
        (r#"src="spacer.png""#, Some("spacer.png")),
        (r#"src="placeholder.jpg""#, Some("placeholder.jpg")),
        (r#"src="pixel.gif""#, Some("pixel.gif")),
        (r#"src="1x1.gif""#, Some("1x1.gif")),
        (r#"src="transparent.png""#, Some("transparent.png")),
        (r#"src="/img/Blank.GIF?v=1""#, Some("/img/Blank.GIF?v=1")),
        (
            r#"src="/img/track-spacer.jpg""#,
            Some("/img/track-spacer.jpg"),
        ),
        (r#"src="/blank/photo.jpg""#, Some("/blank/photo.jpg")),
        (r#"src="blank.gif" srcset="real.jpg 1x""#, Some("real.jpg")),
        (
            r#"src="dummy.png" data-srcset="real.jpg 1x""#,
            Some("real.jpg"),
        ),
        (r#"src="spacer.png" data-src1="real.jpg""#, Some("real.jpg")),
        (
            r#"src="placeholder.jpg" srcset="a.txt""#,
            Some("placeholder.jpg"),
        ),
        (r#"src="pixel.gif" data-src="real.png""#, Some("real.png")),
        (
            r#"src="1x1.gif" data-lazy-src="real.png""#,
            Some("real.png"),
        ),
        (
            r#"src="transparent.png" data-original="real.png""#,
            Some("real.png"),
        ),
        (
            r#"src="blank.gif" data-src-x="blank.png""#,
            Some("blank.png"),
        ),
        (r#"src="blank.gif" srcset="a.txt 1x""#, Some("blank.gif")),
        (r#"src="blank.gif" src2="x""#, Some("blank.gif")),
    ];
    for (attrs, expected) in table {
        assert_eq!(img(attrs).as_deref(), *expected, "{attrs}");
    }
}

#[test]
fn check_html_lang_matches_python() {
    let page = |meta: &str, html_attrs: &str| {
        format!("<html{html_attrs}><head>{meta}</head><body><p>Some text here</p></body></html>")
    };
    let og = |content: &str| {
        page(
            &format!(r#"<meta property="og:locale" content="{content}">"#),
            "",
        )
    };
    // oracle: check_html_lang(load_html(page), target, strict)
    let table: Vec<(String, &str, bool, bool)> = vec![
        (og("de_DE"), "de", false, true),
        (og("de_DE"), "en", false, false),
        (og("de_DE"), "de_de", false, false),
        (og("en"), "e", false, false),
        (og("eng"), "g", false, true),
        (og("eng"), "en", false, true),
        (og("EN-us"), "us", false, true),
        (og("en"), "", false, true),
        (og("e"), "", false, false),
        (og(""), "", false, true),
        (og(""), "de", false, false),
        (
            page(
                r#"<meta http-equiv="content-language" content="fr, en"><meta property="og:locale" content="de">"#,
                "",
            ),
            "de",
            false,
            false,
        ),
        (
            page(
                r#"<meta http-equiv="content-language" content="fr, en"><meta property="og:locale" content="de">"#,
                "",
            ),
            "en",
            false,
            true,
        ),
        (
            page(
                r#"<meta http-equiv="Content-Language" content="fr"><meta property="og:locale" content="de">"#,
                "",
            ),
            "de",
            false,
            true,
        ),
        (
            page(r#"<meta property="og:locale">"#, ""),
            "de",
            false,
            true,
        ),
        (
            page(
                r#"<meta property="og:locale" content="fr"><meta property="og:locale" content="de">"#,
                "",
            ),
            "de",
            false,
            true,
        ),
        (page("", r#" lang="de-DE""#), "de", true, true),
        (page("", r#" lang="de-DE""#), "en", true, false),
        (page("", r#" lang="de-DE""#), "en", false, true),
        (page("", ""), "en", true, true),
        (page("", r#" lang="""#), "en", true, false),
        (page("", r#" lang="""#), "", true, true),
        (
            page(
                r#"<meta property="og:locale" content="de">"#,
                r#" lang="en""#,
            ),
            "en",
            true,
            false,
        ),
        (og("\u{130}de"), "de", false, true),
        // oracle: scripts/oracle.sh, `//html[@lang]` finds the second document-level html:
        // check_html_lang(fromstring(page, parser=get_html_parser()), target, True) gives True for "de", False for "en"
        (
            r#"<p>a</p></html><html lang="de"><p>b</p>"#.to_owned(),
            "de",
            true,
            true,
        ),
        (
            r#"<p>a</p></html><html lang="de"><p>b</p>"#.to_owned(),
            "en",
            true,
            false,
        ),
    ];
    for (html, target, strict, expected) in table {
        let tree = tree(&html);
        assert_eq!(
            check_html_lang(&tree, tree.root(), target, strict),
            expected,
            "{html} {target:?} {strict}"
        );
    }
}

#[test]
fn check_html_lang_lowercases_like_python_str_lower() {
    // Python 3.13 leaves U+10D50 unchanged; Rust's to_lowercase maps it to U+10D70.
    // oracle: check_html_lang(load_html('<html lang="\U00010d50">...'), target, True)
    let html = "<html lang=\"\u{10d50}\"><head></head><body><p>Some text here</p></body></html>";
    let tree = tree(html);
    assert!(!check_html_lang(&tree, tree.root(), "\u{10d70}", true));
    assert!(check_html_lang(&tree, tree.root(), "\u{10d50}", true));
}

#[test]
fn check_html_lang_from_a_later_document_root_reads_every_html() {
    // `//html[@lang]` is absolute in XPath: lxml finds the first html's lang from a context in the second
    let tree = tree(r#"<html lang="de"><p>a</p></html><html><p>b</p>"#);
    let later = tree.document_roots[1];
    assert!(check_html_lang(&tree, later, "de", true));
    assert!(!check_html_lang(&tree, later, "en", true));
}

#[test]
fn language_filter_stub_keeps_text() {
    let mut document = Document::new();
    assert!(!language_filter(
        "text",
        "comments",
        Some("de"),
        &mut document
    ));
    assert!(!language_filter("text", "comments", None, &mut document));
}

#[test]
fn language_filter_keeps_the_markup_language_without_a_detector() {
    let mut document = Document::new();
    document.language = Some("de".into());
    // oracle: language_filter("text", "comments", "en", Document(language="de")) -> (False, language "de", same document)
    assert!(!language_filter(
        "text",
        "comments",
        Some("en"),
        &mut document
    ));
    assert_eq!(document.language.as_deref(), Some("de"));
}

#[test]
fn sanitize_tree_keeps_space_in_code() {
    // oracle: sanitize_tree(load_html(page)) then (tag, attrib, text, tail) for tree.iter()
    assert_eq!(
        sanitized("<p>a  b<code> x  y </code></p>"),
        [
            row("html", &[], None, None),
            row("body", &[], None, None),
            row("p", &[], Some("a b"), None),
            row("code", &[], Some(" x  y "), None),
        ]
    );
}

#[test]
fn sanitize_tree_trims_by_protected_tags() {
    assert_eq!(
        sanitized(
            "<p>  a  <b> b  </b>  c\n d </p><pre>  l1\n  l2  </pre><div> x  y </div>\
             <ul><li> i <a href='u'> r </a> </li></ul>"
        ),
        [
            row("html", &[], None, None),
            row("body", &[], None, None),
            row("p", &[], Some(" a "), None),
            row("b", &[], Some(" b "), Some(" c d ")),
            row("pre", &[], Some("  l1\n  l2  "), None),
            row("div", &[], Some("x y"), None),
            row("ul", &[], None, None),
            row("li", &[], Some("i"), None),
            row("a", &[("href", "u")], Some("r"), Some("")),
        ]
    );
    assert_eq!(
        sanitized(
            "<blockquote> q  </blockquote><h2> h  </h2><p>x <span> y </span> z</p>\
             <p> <b>k</b> <i> m </i> </p>"
        ),
        [
            row("html", &[], None, None),
            row("body", &[], None, None),
            row("blockquote", &[], Some("q"), None),
            row("h2", &[], Some("h"), None),
            row("p", &[], Some("x "), None),
            row("span", &[], Some(" y "), Some(" z")),
            row("p", &[], None, None),
            row("b", &[], Some("k"), None),
            row("i", &[], Some(" m "), None),
        ]
    );
    assert_eq!(
        sanitized(
            "<p>a\u{2424}b\x1c c&nbsp;d</p><code>\n x\n\ty </code><div><code> a </code> t </div>"
        ),
        [
            row("html", &[], None, None),
            row("body", &[], None, None),
            row("p", &[], Some("a\u{2424}b c d"), None),
            row("code", &[], Some("\n x\n\ty "), None),
            row("div", &[], None, None),
            row("code", &[], Some(" a "), Some(" t ")),
        ]
    );
}

#[test]
fn sanitize_tree_drops_attributes_with_a_colon() {
    // The tree declares no namespace, as lxml's `nsmap` is empty for a parsed page.
    assert_eq!(
        sanitized(r#"<p xlink:href="a" data-x="1" foo:bar="" lang="en">t</p>"#),
        [
            row("html", &[], None, None),
            row("body", &[], None, None),
            row("p", &[("data-x", "1"), ("lang", "en")], Some("t"), None),
        ]
    );
}

#[test]
fn sanitize_tree_stops_when_cancelled() {
    let token = crate::cancel::CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let mut tree = tree("<html><body><p>a  b</p></body></html>");
    let root = tree.root();
    assert_eq!(
        sanitize_tree(&mut tree, root, &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn document_base_url_stops_when_cancelled() {
    // the walk checks at its first node, so a cancelled token stops it before any `base` is read
    let token = crate::cancel::CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let tree = tree("<html><head><base href=\"/docs/\"></head><body></body></html>");
    let root = tree.root();
    assert_eq!(
        document_base_url(&tree, root, Some(PAGE), &call),
        Err(ExtractError::Cancelled)
    );
}

const PAGE: &str = "https://example.org/a/b/page.html";

/// A head markup, a page URL and the expected result.
type BaseCase<'a> = (
    &'a str,
    Option<&'a str>,
    Result<Option<&'a str>, ExtractError>,
);

#[test]
fn document_base_url_matches_python() {
    let rejected = Err(ExtractError::Rejected(Rejection::InvalidValue));
    // (head markup, page URL, result)
    let cases: Vec<BaseCase> = vec![
        // oracle: document_base_url(fromstring('<html><head><base href="/docs/">...'), "https://example.org/a/b/page.html")
        (
            "<base href=\"/docs/\">",
            Some(PAGE),
            Ok(Some("https://example.org/docs/")),
        ),
        // oracle: same call with `<base href="../">`
        (
            "<base href=\"../\">",
            Some(PAGE),
            Ok(Some("https://example.org/a/")),
        ),
        // oracle: same call with `<base href="https://cdn.example.net/docs/">`
        (
            "<base href=\"https://cdn.example.net/docs/\">",
            Some(PAGE),
            Ok(Some("https://cdn.example.net/docs/")),
        ),
        // oracle: same call with `<base href="//cdn.example.net/x/">`
        (
            "<base href=\"//cdn.example.net/x/\">",
            Some(PAGE),
            Ok(Some("https://cdn.example.net/x/")),
        ),
        // oracle: same markup, url None
        (
            "<base href=\"https://cdn.example.net/docs/\">",
            None,
            Ok(Some("https://cdn.example.net/docs/")),
        ),
        // oracle: same call with `<base href="  https://cdn.example.net/docs/  ">`, url None
        (
            "<base href=\"  https://cdn.example.net/docs/  \">",
            None,
            Ok(Some("https://cdn.example.net/docs/")),
        ),
        // oracle: same call with a no-break space before the URL, url None (`str.strip` removes it)
        (
            "<base href=\"\u{a0}https://cdn.example.net/docs/\">",
            None,
            Ok(Some("https://cdn.example.net/docs/")),
        ),
        // oracle: same call with `<base href="http://cdn.example.net">`, url None
        (
            "<base href=\"http://cdn.example.net\">",
            None,
            Ok(Some("http://cdn.example.net")),
        ),
        // oracle: same call with `<base href="/docs/">`, url None: no host, so no URL
        ("<base href=\"/docs/\">", None, Ok(None)),
        // oracle: same call with `<base href="javascript:void(0)">`
        (
            "<base href=\"javascript:void(0)\">",
            Some(PAGE),
            Ok(Some(PAGE)),
        ),
        ("<base href=\"javascript:void(0)\">", None, Ok(None)),
        // oracle: same call with `<base href="ftp://x.org/">`
        ("<base href=\"ftp://x.org/\">", Some(PAGE), Ok(Some(PAGE))),
        // oracle: same call with `<base href="http:///x">`: no host
        ("<base href=\"http:///x\">", Some(PAGE), Ok(Some(PAGE))),
        ("<base href=\"http:///x\">", None, Ok(None)),
        // oracle: same call with `<base href="">`
        ("<base href=\"\">", Some(PAGE), Ok(Some(PAGE))),
        ("<base href=\"\">", None, Ok(None)),
        // oracle: same call with `<base href="http://[">` and `<base href="http://[zz]/">`, url None: ValueError
        ("<base href=\"http://[\">", None, rejected.clone()),
        ("<base href=\"http://[zz]/\">", None, rejected),
        // oracle: same call with `<base href="http://[">` and a page URL: the page URL
        ("<base href=\"http://[\">", Some(PAGE), Ok(Some(PAGE))),
        // oracle: same call with `<base target="_blank">`
        ("<base target=\"_blank\">", Some(PAGE), Ok(Some(PAGE))),
        // oracle: same call with `<base target="_blank"><base href="/docs/">`
        (
            "<base target=\"_blank\"><base href=\"/docs/\">",
            Some(PAGE),
            Ok(Some("https://example.org/docs/")),
        ),
        // oracle: same call with `<base href="/first/"><base href="/second/">`: the first wins
        (
            "<base href=\"/first/\"><base href=\"/second/\">",
            Some(PAGE),
            Ok(Some("https://example.org/first/")),
        ),
        // oracle: same call with no base: the page URL, or None, or "" for ""
        ("", Some(PAGE), Ok(Some(PAGE))),
        ("", None, Ok(None)),
        ("", Some(""), Ok(Some(""))),
    ];
    for (head, url, expected) in cases {
        let tree = tree(&format!(
            "<html><head>{head}</head><body><p>x</p></body></html>"
        ));
        let result = document_base_url(&tree, tree.root(), url, &Call::default());
        assert_eq!(
            result,
            expected.map(|base| base.map(str::to_owned)),
            "{head} with {url:?}"
        );
    }
}

#[test]
fn language_code_matches_python() {
    // oracle: language_code(value) for each value, run at the pinned commit
    let cases: [(&str, Option<&str>); 17] = [
        ("en-US", Some("en")),
        ("de_DE", Some("de")),
        ("utf-8", None),
        ("eng", None),
        ("fr, en", Some("fr")),
        ("", None),
        // `\s` is Unicode whitespace: NBSP, NEL, U+1680, U+2028, U+001F
        ("\u{a0}en", Some("en")),
        ("\u{85}pt", Some("pt")),
        ("\u{1680}es", Some("es")),
        ("en\u{2028}de", Some("en")),
        ("x\u{1f}it", Some("it")),
        // the code is lowercased first, then must be two ASCII letters
        ("EN_us", Some("en")),
        ("\u{212a}a", Some("ka")),
        ("\u{e9}\u{e9}-x", None),
        ("e\u{301}", None),
        ("\u{130}a", None),
        // an empty primary subtag skips the part; the next part is tried
        ("_en", None),
    ];
    for (value, expected) in cases {
        assert_eq!(language_code(value).as_deref(), expected, "{value:?}");
    }
    for (value, expected) in [("; ;de", Some("de")), ("x-y de", Some("de")), ("a1", None)] {
        assert_eq!(language_code(value).as_deref(), expected, "{value:?}");
    }
}

#[test]
fn sanitize_checks_the_call_between_lines() {
    let text = "a\n".repeat(4 * CHECK_INTERVAL);
    let trip = CheckTrip::counting();
    let call = Call::default().trip(&trip);
    sanitize(&text, true, false, &call).unwrap();
    assert_eq!(trip.checks(), 3);

    let trip = CheckTrip::counting();
    let call = Call::default().trip(&trip);
    sanitize(&"a\n".repeat(CHECK_INTERVAL), true, false, &call).unwrap();
    assert_eq!(trip.checks(), 0, "a short text costs no check");

    let trip = CheckTrip::at(2);
    let call = Call::default().trip(&trip);
    let stopped = sanitize(&text, true, false, &call);
    assert!(matches!(stopped, Err(ExtractError::Cancelled)));
}
