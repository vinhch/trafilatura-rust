use super::*;

// Reading a cfg file is upstream API (`use_config`, `settingsfile=`) that this crate does not offer,
// so the file-based assertions are not ported; `NEW_CONFIG` is built from the values of
// `newsettings.cfg`. The `extract_with_metadata` line is `test_config_loading_metadata_lines`.
#[test]
fn test_config_loading() {
    // a partial settings file: the key it sets overrides, the others keep their default
    let config = Config {
        min_extracted_size: 9999,
        ..Config::default()
    };
    let options = Extractor::new(
        config,
        Format::Txt,
        false,
        false,
        None,
        false,
        false,
        HashSet::new(),
        HashSet::new(),
    );
    assert_eq!(options.min_extracted_size, 9999);
    assert_eq!(options.min_output_size, Config::default().min_output_size);
    assert_eq!(options.min_output_size, 1);

    // the `settingsfile` argument is the same as a `config` here: newsettings.cfg sets
    // MIN_OUTPUT_SIZE and MIN_EXTRACTED_SIZE far above this doc's length
    let html =
        "<html><body><article><p>Short paragraph of content here.</p></article></body></html>";
    assert!(extract(html, &Kw::new()).is_some());
    assert!(extract(html, &Kw::new().config(new_config())).is_none());
}

// The metadata line of `test_config_loading`.
#[test]
fn test_config_loading_metadata_lines() {
    let html =
        "<html><body><article><p>Short paragraph of content here.</p></article></body></html>";
    assert!(extract_with_metadata(html, &Kw::new().config(new_config()), None).is_none());
}

// The first assert uses `method="html"`, which writes the same as the XML method on this input.
// The metadata lines are `test_html_conversion_metadata_lines`.
#[test]
fn test_html_conversion() {
    let source = r##"<xml>
    <list>
        <item>Item 1</item>
        <item>Item 2</item>
    </list>
    <p>Text</p>
    <head rend="h1">Heading 1</head>
    <head rend="h2">Heading 2</head>
    <head>No attribute</head>
    <hi rend="#i">Italic</hi>
    <hi rend="#b">Bold</hi>
    <hi>No rend</hi>
    <ref target="https://example.com">Link</ref>
    <ref>No href</ref>
</xml>"##;
    let mut tree = xml_tree(source);
    let root = tree.root();
    let copied = tree.copy(root, &Call::default()).unwrap();
    let html_tree = convert_to_html(&mut tree, copied, &Call::default()).unwrap();
    let expected_html = r#"<html><body>
    <ul>
        <li>Item 1</li>
        <li>Item 2</li>
    </ul>
    <p>Text</p>
    <h1>Heading 1</h1>
    <h2>Heading 2</h2>
    <h3>No attribute</h3>
    <i>Italic</i>
    <strong>Bold</strong>
    <i>No rend</i>
    <a href="https://example.com">Link</a>
    <a href="">No href</a>
</body></html>"#;
    assert_eq!(tree.tostring(html_tree, false, false), expected_html);

    let html = "<html><body><article><h1>Title</h1><p>Text.</p></article></body></html>";
    let expected_html = "<html>
  <body>
    <h1>Title</h1>
    <p>Text.</p>
  </body>
</html>";
    assert_eq!(
        extract(html, &Kw::zero().html()).as_deref(),
        Some(expected_html)
    );

    // end-to-end: an image reaches HTML output as <img> (not <graphic>)
    let doc = r#"<html><body><article><p>Body text here.</p><img src="pic.jpg" alt="a"/></article></body></html>"#;
    let out = extract(doc, &Kw::zero().html().images(true)).unwrap();
    assert!(out.contains(r#"<img src="pic.jpg" alt="a"/>"#));
    assert!(!out.contains("<graphic"));

    // ordered lists stay ordered in HTML output
    // oracle: etree.tostring(convert_to_html(etree.fromstring(list_xml))) -> the string asserted below
    let list_xml = r#"<body><list rend="ol"><item>a</item></list><list rend="ul"><item>b</item></list></body>"#;
    let mut tree = xml_tree(list_xml);
    let root = tree.root();
    let html_tree = convert_to_html(&mut tree, root, &Call::default()).unwrap();
    assert_eq!(
        tree.tostring(html_tree, false, false),
        "<html><body><ol><li>a</li></ol><ul><li>b</li></ul></body></html>"
    );
    // oracle: extract(doc, output_format="html", config=zero_config, fast=True) -> the <ol> block asserted
    // below inside <p>Body text here.</p>
    let doc = "<html><body><article><p>Body text here.</p><ol><li>first</li><li>second</li></ol></article></body></html>";
    let out = extract(doc, &Kw::zero().html()).unwrap();
    assert!(out.contains("<ol>\n      <li>first</li>\n      <li>second</li>\n    </ol>"));
}

// Upstream runs `extract` here with the default `fast=False`; this port takes the fast-mode value
// (D-1): the fast-mode oracle run of the test passes with the same assertions.
#[test]
fn test_html_output_comments_option() {
    let source = r#"<html><body><article><p>Body text.</p></article><div class="comments"><p>A reader comment.</p></div></body></html>"#;
    for include_comments in [false, true] {
        let result = extract(source, &Kw::zero().html().comments(include_comments)).unwrap();
        assert_eq!(
            result.contains(r#"<section class="comments">"#),
            include_comments,
            "{result}"
        );
        if include_comments {
            assert!(
                result.contains(
                    "<section class=\"comments\">\n      <p>A reader comment.</p>\n    </section>"
                ),
                "{result}"
            );
        }
    }
}

// The metadata lines of `test_html_conversion`. Upstream reads the local date for `filedate`: a
// fixed `max_date` stands in (D-15). The `language` line runs under `LANGID_FLAG` only (OI-4).
#[test]
fn test_html_conversion_metadata_lines() {
    let html = "<html><body><article><h1>Title 1</h1><p>Text.</p></article></body></html>";
    let expected_html = r#"<html>
  <head>
    <meta name="title" content="Title 1"/>
    <meta name="fingerprint" content="f6fd180b8fbe3670"/>
    <meta name="filedate" content="2026-11-11"/>
  </head>
  <body>
    <h1>Title 1</h1>
    <p>Text.</p>
  </body>
</html>"#;
    let call = Call::default().max_date("2026-11-11");
    let options = Kw::zero().html().options().with_metadata(true).build();
    assert_eq!(
        or_none(options.extract(&Input::text(html), &call)).as_deref(),
        Some(expected_html)
    );

    // list-valued metadata (tags, categories) is joined as in the XML output
    let html = r#"<html><head><meta name="keywords" content="k1"/><meta property="article:tag" content="k2"/></head><body><article><h1>Title 1</h1><p>Text.</p></article></body></html>"#;
    assert!(
        extract_with_metadata(html, &Kw::zero().html(), None)
            .unwrap()
            .contains(r#"<meta name="tags" content="k1;k2"/>"#)
    );
}

#[test]
fn test_tree_cleaning_recall_keeps_paragraphs() {
    // The deletions are undone when they would remove every paragraph, outside recall only if
    // almost no text is left.
    let call = Call::default();
    let mut options = default_options();
    let has_paragraph = |options: &Extractor, doc: &str, cleaned: &[&str]| {
        let (mut tree, root) = lxml_fromstring(doc);
        let ctx = ctx_for(options, &call);
        let root = tree_cleaning_with(&mut tree, root, &ctx, cleaned, MANUALLY_STRIPPED).unwrap();
        tree.find(root, "p").is_some()
    };
    let words = "word ".repeat(60);
    // (page, restored under balanced, restored under recall)
    // oracle: tree_cleaning(html.fromstring(page), Extractor(**kw)).find(".//p") is not None for each
    // page, kw = {} (balanced) and {"recall": True}, with `words` = "word " * 60: True/True,
    // True/True, False/False, True/True, False/True in the order below
    let page_shapes = [
        // a page swallowed by an unclosed aside or button
        (
            "<html><body><aside><p>only text</p></aside></body></html>".to_string(),
            true,
            true,
        ),
        (
            "<html><body><button>Menu<div><p>only text</p><p>more text</p></div></button></body></html>"
                .to_string(),
            true,
            true,
        ),
        // fallback copy: its paragraphs do not count as removed content
        (
            "<html><body><noscript><p>only text</p></noscript></body></html>".to_string(),
            false,
            false,
        ),
        (
            "<html><body><noscript><p>Enable JS</p></noscript><aside><p>only text</p></aside></body></html>"
                .to_string(),
            true,
            true,
        ),
        // enough text survives outside the paragraphs
        (
            format!("<html><body><div>{words}</div><aside><p>only text</p></aside></body></html>"),
            false,
            true,
        ),
    ];
    for (doc, balanced, recall) in &page_shapes {
        options.focus = Focus::Balanced;
        assert_eq!(
            has_paragraph(&options, doc, MANUALLY_CLEANED),
            *balanced,
            "balanced: {doc}"
        );
        options.focus = Focus::Recall;
        assert_eq!(
            has_paragraph(&options, doc, MANUALLY_CLEANED),
            *recall,
            "recall: {doc}"
        );
    }
    options.focus = Focus::Recall;
    // a later paragraph survives: nothing to undo
    // oracle: tree_cleaning(html.fromstring(doc), Extractor(recall=True)).find(".//aside") is None
    let doc = "<html><body><aside><p>only text</p></aside><p>kept</p></body></html>";
    let (mut tree, root) = lxml_fromstring(doc);
    let ctx = ctx_for(&options, &call);
    let root =
        tree_cleaning_with(&mut tree, root, &ctx, MANUALLY_CLEANED, MANUALLY_STRIPPED).unwrap();
    assert!(tree.find(root, "aside").is_none());
    // a user-added "p" deletes the paragraphs themselves
    // (upstream monkeypatches MANUALLY_CLEANED to ["p"])
    // oracle: htmlprocessing.MANUALLY_CLEANED = ["p"]; tree_cleaning(html.fromstring(doc),
    // Extractor(recall=True)).find(".//p") is not None -> True
    let doc = "<html><body><div><p>only text</p></div></body></html>";
    assert!(has_paragraph(&options, doc, &["p"]));
}

#[test]
fn test_tree_cleaning_undo_without_tables() {
    // Outside recall, the restored copy keeps the cell paragraphs but not the table markup.
    // oracle: r = tree_cleaning(html.fromstring(doc), Extractor(tables=False, **kw)); the counts of
    // r.iter("p") and r.iter("table") are 2 and 0 for balanced and precision, 2 and 1 for recall
    let call = Call::default();
    let doc = "<html><body><table><tr><td><p>cell one</p></td><td><p>cell two</p></td></tr></table></body></html>";
    for (focus, tables_kept) in [
        (Focus::Balanced, 0),
        (Focus::Precision, 0),
        (Focus::Recall, 1),
    ] {
        let mut options = default_options();
        options.tables = false;
        options.focus = focus;
        let (mut tree, root) = lxml_fromstring(doc);
        let ctx = ctx_for(&options, &call);
        let root =
            tree_cleaning_with(&mut tree, root, &ctx, MANUALLY_CLEANED, MANUALLY_STRIPPED).unwrap();
        assert_eq!(tree.iter(root, &["p"]).count(), 2, "{focus:?}");
        assert_eq!(
            tree.iter(root, &["table"]).count(),
            tables_kept,
            "{focus:?}"
        );
    }
}

#[test]
fn undo_word_count_boundary() {
    // The undo needs fewer than 50 words left after the deletions. oracle:
    // len(" ".join(tree_cleaning(html.fromstring(doc), Extractor()).itertext()).split()) for
    // "<html><body><div>" + "w " * n + "</div><aside><p>only text</p></aside></body></html>":
    // the paragraph is restored for n = 49 and not for n = 50
    let call = Call::default();
    let options = default_options();
    for (words, restored) in [(49, true), (50, false)] {
        let doc = format!(
            "<html><body><div>{}</div><aside><p>only text</p></aside></body></html>",
            "w ".repeat(words)
        );
        let (mut tree, root) = lxml_fromstring(&doc);
        let ctx = ctx_for(&options, &call);
        let root =
            tree_cleaning_with(&mut tree, root, &ctx, MANUALLY_CLEANED, MANUALLY_STRIPPED).unwrap();
        assert_eq!(tree.find(root, "p").is_some(), restored, "{words} words");
    }
}

#[test]
fn test_tree_cleaning_same_tag_after_nested() {
    // A nested same-tag element must not end the deletion walk before later matches.
    let call = Call::default();
    let options = default_options();
    let doc = "<html><body><div><aside>one<aside>inner</aside></aside>tail1<p>text</p><aside>two</aside>tail2</div></body></html>";
    let (mut tree, root) = lxml_fromstring(doc);
    let ctx = ctx_for(&options, &call);
    let root =
        tree_cleaning_with(&mut tree, root, &ctx, MANUALLY_CLEANED, MANUALLY_STRIPPED).unwrap();
    assert!(tree.find(root, "aside").is_none());
    assert_eq!(tree.itertext(root).collect::<String>(), "tail1texttail2");
}

#[test]
fn test_convert_tags_links_off_keeps_contained_links() {
    // Without links, only links inside div, li, p (or tables) stay as ref, the tree root does not count.
    let doc = "<div><a>root</a><span><a>loose</a></span><p><a>para</a></p><table><tr><td><a>cell</a></td></tr></table></div>";
    let call = Call::default();
    let mut options = default_options();
    options.links = false;
    options.tables = true;
    let ref_texts = |options: &Extractor| {
        let (mut tree, root) = lxml_fromstring(doc);
        convert_tags(&mut tree, root, &ctx_for(options, &call), None).unwrap();
        tree.iter(root, &["ref"])
            .map(|link| tree.node(link).text.clone().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(ref_texts(&options), ["para", "cell"]);
    options.tables = false;
    assert_eq!(ref_texts(&options), ["para"]);
}

#[test]
fn test_template_content_dropped() {
    // A <template> is inert and never shown, except a declarative shadow root, which is rendered in
    // place.
    let article = format!(
        "<p>{}</p>",
        "This is the actual article body with enough text to be extracted. ".repeat(4)
    );
    let page = format!(
        "<html><body><div>{article}<template><p>Hidden template row</p></template>tail text\
         <div><template shadowrootmode=\"open\"><p>Shadow root text</p></template></div></div></body></html>"
    );
    let call = Call::default();
    let options = Kw::zero().settings();
    let mut tree = load_html(
        HtmlInput::Str(&page),
        MAX_FILE_SIZE,
        &ParseLimits::default(),
        &call,
    )
    .unwrap();
    let root = tree.root();
    let cleaned = tree_cleaning(&mut tree, root, &ctx_for(&options, &call)).unwrap();
    let text = tree.text_content(cleaned);
    assert!(!text.contains("Hidden template row"));
    assert!(text.contains("tail text"));
    assert!(text.contains("Shadow root text"));
    assert!(
        !extract(&page, &Kw::zero())
            .unwrap()
            .contains("Hidden template row")
    );
}

// upstream: unit_tests.py::test_inline_quotation_stays_in_its_paragraph
// D-1: upstream extracts with fast=False; the fast-mode output satisfies every assertion.
// oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_inline_quotation_stays_in_its_paragraph"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
#[test]
fn test_inline_quotation_stays_in_its_paragraph() {
    // An inline <q> is unwrapped, so its sentence stays in one paragraph in every output format.
    for (id, body, expected) in [
        (
            "plain",
            "<p>He said <q>hello there</q> loudly.</p>",
            "He said hello there loudly.",
        ),
        (
            "formatted",
            "<p>See <q>a <b>bold</b> claim</q> here.</p>",
            "See a **bold** claim here.",
        ),
        (
            "nested",
            "<p>She wrote <q>he said <q>no</q> twice</q> today.</p>",
            "She wrote he said no twice today.",
        ),
        (
            "site-marks-kept",
            "<p>He said \u{201C}<q>hello there</q>\u{201D} loudly.</p>",
            "He said \u{201C}hello there\u{201D} loudly.",
        ),
    ] {
        let markdown = md_inline(body, Kw::zero());
        assert!(
            markdown.lines().any(|line| line == expected),
            "{id}: {markdown}"
        );
        let txt = extract_doc(body, true, &Kw::zero()).unwrap();
        let plain = expected.replace("**", "");
        assert!(txt.lines().any(|line| line == plain), "{id}: {txt}");
    }
}

#[test]
fn test_prefixed_tag_unwrapped() {
    // A prefixed tag such as Word's <o:p> is unwrapped and its text kept instead of losing the
    // document (#1010).
    for (body, unwrapped) in [
        (
            "<ul><li>x <o:p>y</o:p> z</li></ul>",
            "<ul><li>x y z</li></ul>",
        ),
        (
            "<blockquote>x <o:p>y</o:p> z</blockquote>",
            "<blockquote>x y z</blockquote>",
        ),
        ("<pre>x <fb:like>y</fb:like> z</pre>", "<pre>x y z</pre>"),
    ] {
        for format in [ApiFormat::Txt, ApiFormat::Xml, ApiFormat::Markdown] {
            let kw = Kw::zero().format(format);
            let result = extract_doc(body, true, &kw);
            assert!(result.is_some(), "{body} as {format:?}");
            assert_eq!(
                result,
                extract_doc(unwrapped, true, &kw),
                "{body} as {format:?}"
            );
        }
    }
}

#[test]
fn test_prefixed_tag_in_paragraph_xml_output() {
    // A prefixed tag kept in a paragraph made the XML output check fail on its undeclared namespace.
    let text = "Some article text. ".repeat(30);
    let result = extract(
        &format!(
            "<html><body><article><p>{text}</p><div>x <o:p>y</o:p> z</div></article></body></html>"
        ),
        &Kw::new().format(ApiFormat::Xml),
    )
    .unwrap();
    assert!(result.contains("<p>x y z</p>"), "{result}");
}

#[test]
fn nested_templates_deleted_with_their_content() {
    // oracle: etree.tostring(tree_cleaning(load_html(page), Extractor())) for each page
    let call = Call::default();
    let options = Kw::zero().settings();
    for (page, expected) in [
        (
            "<p>lead</p><template><template>a</template>b</template>tail",
            "<div><p>lead</p>tail</div>",
        ),
        (
            "<div><template>x<template>y</template>z</template>after</div><p>text that is long enough to survive</p>",
            "<div><div>after</div><p>text that is long enough to survive</p></div>",
        ),
        // a template inside a tfoot, with tables on
        (
            "<table><tbody><tr><td>c</td></tr></tbody><tfoot><tr><td><template>t</template>f</td></tr></tfoot></table>",
            "<table><tr><td>c</td></tr><tr><td>f</td></tr></table>",
        ),
    ] {
        let mut tree = load_html(
            HtmlInput::Str(page),
            MAX_FILE_SIZE,
            &ParseLimits::default(),
            &call,
        )
        .unwrap();
        let root = tree.root();
        let cleaned = tree_cleaning(&mut tree, root, &ctx_for(&options, &call)).unwrap();
        assert_eq!(tree.tostring(cleaned, false, false), expected, "{page}");
    }
}
