use super::*;

fn rejected(rejection: Rejection) -> ExtractError {
    ExtractError::Rejected(rejection)
}

#[test]
fn extract_python_format_rejects_after_extraction() {
    let options = bare_options(Format::Python, true);
    // oracle: core.extract(page, options=Extractor(output_format="python", fast=True, dedup=False))
    //   raises ValueError("'python' format only usable in bare_extraction() function")
    assert_eq!(
        internal_page(&main_page(""), None, &options).unwrap_err(),
        rejected(Rejection::InvalidValue)
    );
    // oracle: core.extract(x, options=<same>) is None for x = "" and x = a page with an empty body
    assert_eq!(
        internal_page("", None, &options).unwrap_err(),
        rejected(Rejection::EmptyTree)
    );
    assert_eq!(
        internal_page(&full_page("", ""), None, &options).unwrap_err(),
        rejected(Rejection::TooShort {
            text_chars: 0,
            comments_chars: 0
        })
    );
}

#[test]
fn max_tree_size_rejects() {
    let hi = "<p><hi rend=\"#i\">abc</hi></p>";
    let plain = "<p>abc</p>";
    // oracle: scripts/oracle.sh 'from trafilatura import core
    //   from trafilatura.settings import Extractor
    //   from trafilatura.utils import load_html
    //   from lxml import etree
    //   p = lambda t, n: "".join("%s sentence number %d says something quite different about its subject. " % (t, i) for i in range(n))
    //   mk = lambda **k: (lambda o: ([setattr(o, a, b) for a, b in k.items()], o)[1])(Extractor(output_format="python", fast=True, dedup=False))
    //   hi = "<p><hi rend=\"#i\">abc</hi></p>"
    //   pl = "<p>abc</p>"
    //   pg = lambda u, n: "<html><head><title>T</title></head><body>" + u * n + "</body></html>"
    //   print([(n, f, l, [None if d is None else len(d.body) for d in (core.bare_extraction(x, options=mk(formatting=f, max_tree_size=l)) for x in (pg(u, n), load_html(pg(u, n))))]) for u, n, f, l in [(hi, 499, True, 500), (hi, 501, True, 500), (hi, 501, True, 0), (hi, 501, True, None), (pl, 50, False, 500), (pl, 500, False, 500), (pl, 501, False, 500)]])'
    //   prints per row the children of the body, None when rejected, for the string and the loaded tree
    // (unit, count, formatting, limit, children of the body, None when rejected)
    let rows = [
        (hi, 499, true, Some(500), Some(499)),
        (hi, 501, true, Some(500), None),
        (hi, 501, true, Some(0), Some(501)),
        (hi, 501, true, None, Some(501)),
        (plain, 50, false, Some(500), Some(50)),
        (plain, 500, false, Some(500), Some(500)),
        (plain, 501, false, Some(500), None),
    ];
    for (unit, count, formatting, limit, children) in rows {
        let page = full_page(&unit.repeat(count), "");
        let mut options = bare_options(Format::Python, true);
        options.formatting = formatting;
        options.max_tree_size = limit;
        let tree = load(&page);
        let root = tree.root();
        for (kind, result) in [
            ("string", bare_page(&page, &options)),
            ("tree", bare(Source::Tree(&tree, root), &options)),
        ] {
            let label = format!("{count} x {unit} limit {limit:?} {kind}");
            match (children, result) {
                (Some(n), Ok(doc)) => assert_eq!(doc.tree.child_count(doc.body), n, "{label}"),
                // each unit is one child of the body, so the count after the strip is `count`
                (None, Err(error)) => assert_eq!(
                    error,
                    rejected(Rejection::TreeTooLarge(TreeLimit::MaxTreeSize {
                        children: count
                    })),
                    "{label}"
                ),
                (_, result) => panic!("{label}: {:?}", result.map(|doc| doc.raw_text)),
            }
        }
    }
}

/// An element with `text`, `tail` and `children`.
fn node(
    tree: &mut Tree,
    name: &str,
    text: Option<&str>,
    tail: Option<&str>,
    children: &[NodeId],
) -> NodeId {
    let id = element(tree, name, text, tail);
    for &child in children {
        tree.append(id, child);
    }
    id
}

#[test]
fn max_tree_size_strips_hi_before_counting() {
    // (limit, children as built, `Ok` or the error's count after the strip, the body afterwards)
    // oracle: scripts/oracle.sh 'from trafilatura import core
    //   from trafilatura.settings import Extractor
    //   from trafilatura.utils import load_html
    //   from lxml import etree
    //   p = lambda t, n: "".join("%s sentence number %d says something quite different about its subject. " % (t, i) for i in range(n))
    //   mk = lambda **k: (lambda o: ([setattr(o, a, b) for a, b in k.items()], o)[1])(Extractor(output_format="python", fast=True, dedup=False))
    //   run = lambda xml, lim: (lambda body: (setattr(core, "trafilatura_sequence", lambda tree, o, url=None: (body, "some text", etree.Element("body"), "")), (core.bare_extraction("<html><body><p>x</p></body></html>", options=mk(max_tree_size=lim)) is not None, etree.tostring(body, encoding="unicode", with_tail=False)))[1])(etree.fromstring(xml))
    //   print([(lim, run(xml, lim)) for xml, lim in [("<body><hi>a</hi><hi>b</hi><hi>c</hi></body>", 2), ("<body><hi>a</hi><hi>b</hi><hi>c</hi></body>", 3), ("<body><p>x</p><hi>a<hi>b</hi></hi><p>y</p></body>", 2), ("<body><p>1</p><p>2</p><p>3</p><hi><p>a</p><p>b</p></hi></body>", 3), ("<body><p>1</p><p>2</p><p>3</p><hi><p>a</p><p>b</p></hi></body>", 4), ("<body><p>1</p><p>2</p><p>3</p><hi><p>a</p><p>b</p></hi></body>", 0), ("<body><p>x</p><hi>a</hi>tail<p>y</p></body>", 2)]])'
    //   trafilatura_sequence is stubbed to return the body, per row `(limit, (d is not None, tostring(body)))`
    type Build = fn(&mut Tree) -> NodeId;
    let flat: Build = |tree| {
        let hi = ["a", "b", "c"].map(|text| element(tree, "hi", Some(text), None));
        node(tree, "body", None, None, &hi)
    };
    let mixed: Build = |tree| {
        let inner = element(tree, "hi", Some("b"), None);
        let outer = node(tree, "hi", Some("a"), None, &[inner]);
        let (x, y) = (
            element(tree, "p", Some("x"), None),
            element(tree, "p", Some("y"), None),
        );
        node(tree, "body", None, None, &[x, outer, y])
    };
    let stuck: Build = |tree| {
        let mut children: Vec<NodeId> = ["1", "2", "3"]
            .map(|text| element(tree, "p", Some(text), None))
            .into();
        let posts = ["a", "b"].map(|text| element(tree, "p", Some(text), None));
        children.push(node(tree, "hi", None, None, &posts));
        node(tree, "body", None, None, &children)
    };
    let tail: Build = |tree| {
        let (x, y) = (
            element(tree, "p", Some("x"), None),
            element(tree, "p", Some("y"), None),
        );
        let hi = element(tree, "hi", Some("a"), Some("tail"));
        node(tree, "body", None, None, &[x, hi, y])
    };
    let unchanged_stuck = "<body><p>1</p><p>2</p><p>3</p><hi><p>a</p><p>b</p></hi></body>";
    let rows: [(Build, usize, Result<(), ExtractError>, &str); 7] = [
        (flat, 2, Ok(()), "<body>abc</body>"),
        (
            flat,
            3,
            Ok(()),
            "<body><hi>a</hi><hi>b</hi><hi>c</hi></body>",
        ),
        (mixed, 2, Ok(()), "<body><p>x</p>ab<p>y</p></body>"),
        (
            stuck,
            3,
            Err(rejected(Rejection::TreeTooLarge(TreeLimit::MaxTreeSize {
                children: 5,
            }))),
            "<body><p>1</p><p>2</p><p>3</p><p>a</p><p>b</p></body>",
        ),
        (stuck, 4, Ok(()), unchanged_stuck),
        (stuck, 0, Ok(()), unchanged_stuck),
        (tail, 2, Ok(()), "<body><p>x</p>atail<p>y</p></body>"),
    ];
    for (build, limit, expected, xml) in rows {
        let mut tree = Tree::new(LocalName::from("html"), Box::default());
        let body = build(&mut tree);
        let outcome = check_tree_size(&mut tree, body, Some(limit));
        assert_eq!(outcome, expected, "limit {limit}");
        assert_eq!(tree.tostring(body, false, false), xml, "limit {limit}");
    }
}

#[test]
fn too_short_rejected() {
    let tiny = "<article><p>Short text only.</p></article>";
    let reply = "<div id=\"comments\"><p>One comment here</p></div>";
    // oracle: scripts/oracle.sh 'from trafilatura import core
    //   from trafilatura.settings import Extractor
    //   from trafilatura.utils import load_html
    //   from lxml import etree
    //   p = lambda t, n: "".join("%s sentence number %d says something quite different about its subject. " % (t, i) for i in range(n))
    //   mk = lambda **k: (lambda o: ([setattr(o, a, b) for a, b in k.items()], o)[1])(Extractor(output_format="python", fast=True, dedup=False))
    //   fp = lambda b, h="": "<html><head><title>T</title>" + h + "</head><body>" + b + "</body></html>"
    //   tiny = "<article><p>Short text only.</p></article>"
    //   reply = "<div id=\"comments\"><p>One comment here</p></div>"
    //   print([(mo, mc, (lambda d: None if d is None else d.text)(core.bare_extraction(fp(b), options=mk(min_output_size=mo, min_output_comm_size=mc)))) for b, mo, mc in [("", 1, 1), (tiny, 1, 1), (tiny, 200, 1), (tiny + reply, 200, 1), (tiny + reply, 200, 100), (tiny, 16, 1), (tiny, 17, 1)]])'
    //   prints (min_output_size, min_output_comm_size, text kept or None) per row below
    // (page, min_output_size, min_output_comm_size, the text kept, None when rejected)
    let rows = [
        // an empty body under the default minimums of 1
        (full_page("", ""), 1, 1, None),
        (full_page(tiny, ""), 1, 1, Some("Short text only.")),
        (full_page(tiny, ""), 200, 1, None),
        // the text is short but the comments are long enough for their minimum; the reply is in
        // `comments`, not in the text of the rescue (oracle: text "Short text only.", comments "One comment here")
        (
            full_page(&format!("{tiny}{reply}"), ""),
            200,
            1,
            Some("Short text only."),
        ),
        (full_page(&format!("{tiny}{reply}"), ""), 200, 100, None),
        // the minimum is exclusive: a text of 16 characters passes 16 and fails 17
        (full_page(tiny, ""), 16, 1, Some("Short text only.")),
        (full_page(tiny, ""), 17, 1, None),
    ];
    for (page, min_output, min_comments, kept) in rows {
        let mut options = bare_options(Format::Python, true);
        options.min_output_size = min_output;
        options.min_output_comm_size = min_comments;
        let result = bare_page(&page, &options);
        let label = format!("min {min_output} {min_comments} {kept:?}");
        match kept {
            Some(text) => assert_eq!(result.unwrap().text.as_deref(), Some(text), "{label}"),
            None => assert!(
                matches!(
                    result,
                    Err(ExtractError::Rejected(Rejection::TooShort { .. }))
                ),
                "{label}"
            ),
        }
    }
}

#[test]
fn too_short_reports_char_counts() {
    // The article text has 27 chars and 33 UTF-8 bytes; the comment has 11 chars and 13 bytes.
    // The baseline rescue skips the captured reply, so the text is the article alone: 27 chars.
    // oracle: bare_extraction(page, options=Extractor(output_format="python", fast=True,
    // comments=True, with_metadata=False, config=config with MIN_OUTPUT_SIZE and MIN_OUTPUT_COMM_SIZE
    // 100)) returns None and logs "text and comments not long enough: 27 11 None"
    let text = "Café déjà vu, naïve résumé.";
    let reply = "<div id=\"comments\"><p>Réponse ici</p></div>";
    let mut options = bare_options(Format::Python, true);
    options.min_output_size = 100;
    options.min_output_comm_size = 100;
    let page = full_page(&format!("<article><p>{text}</p></article>{reply}"), "");
    assert_eq!(
        bare_page(&page, &options).unwrap_err(),
        rejected(Rejection::TooShort {
            text_chars: 27,
            comments_chars: 11
        })
    );
}

#[test]
fn wrong_html_lang_rejected() {
    let meta = |name: &str, content: &str| {
        let key = if name == "og:locale" {
            "property"
        } else {
            "http-equiv"
        };
        format!("<meta {key}=\"{name}\" content=\"{content}\">")
    };
    let page = |head: &str| {
        full_page(
            &format!("<article><p>{}</p></article>", prose("Main", 5)),
            head,
        )
    };
    let html_lang = format!(
        "<html lang=\"de\"><head><title>T</title></head><body><article><p>{}</p></article></body></html>",
        prose("Main", 5)
    );
    let de = meta("content-language", "de");
    // oracle: scripts/oracle.sh 'from trafilatura import core
    //   from trafilatura.settings import Extractor
    //   from trafilatura.utils import load_html
    //   from lxml import etree
    //   p = lambda t, n: "".join("%s sentence number %d says something quite different about its subject. " % (t, i) for i in range(n))
    //   ml = lambda n, c: "<meta " + ("property" if n == "og:locale" else "http-equiv") + "=\"" + n + "\" content=\"" + c + "\">"
    //   body = "<article><p>" + p("Main", 5) + "</p></article>"
    //   fp = lambda h: "<html><head><title>T</title>" + h + "</head><body>" + body + "</body></html>"
    //   de = ml("content-language", "de")
    //   html_lang = "<html lang=\"de\"><head><title>T</title></head><body>" + body + "</body></html>"
    //   rows = [(fp(de), "en"), (fp(de), "de"), (fp(ml("content-language", "en-US")), "en"), (fp(""), "en"), (html_lang, "en"), (fp(ml("og:locale", "fr_FR")), "en"), (fp(ml("content-language", "en") + ml("og:locale", "de_DE")), "en"), (fp(de), None)]
    //   print([core.bare_extraction(h, options=Extractor(output_format="python", fast=True, dedup=False, lang=t)) is not None for h, t in rows])'
    //   prints whether a Document came back, per row below; check_html_lang is called with strict=False
    // (page, target language, accepted)
    let rows = [
        (page(&de), Some("en"), false),
        (page(&de), Some("de"), true),
        (page(&meta("content-language", "en-US")), Some("en"), true),
        (page(""), Some("en"), true),
        // the `html` lang attribute is read only when strict
        (html_lang, Some("en"), true),
        (page(&meta("og:locale", "fr_FR")), Some("en"), false),
        // the first attribute with a match decides: http-equiv before og:locale
        (
            page(&format!(
                "{}{}",
                meta("content-language", "en"),
                meta("og:locale", "de_DE")
            )),
            Some("en"),
            true,
        ),
        (page(&de), None, true),
    ];
    for (html, target, accepted) in rows {
        let mut options = bare_options(Format::Python, true);
        options.lang = target.map(str::to_owned);
        let result = bare_page(&html, &options);
        let label = format!("{target:?}");
        if accepted {
            assert!(result.is_ok(), "{label}");
        } else {
            assert_eq!(
                result.unwrap_err(),
                rejected(Rejection::WrongHtmlLang),
                "{label}"
            );
        }
    }
}

#[test]
fn unparsable_base_href_rejects_the_page_without_a_url() {
    // oracle: extract(page, fast=True) is None for page = '<html><head><title>T</title><base
    // href="http://["></head><body><article><p>Another long sentence follows here with enough words
    // to pass the size filters easily today.</p></article></body></html>' (also bare_extraction
    // with output_format="txt"), and not None with href="http://example.org/"
    let options = bare_options(Format::Txt, true);
    let article = "<article><p>Another long sentence follows here with enough words to pass the size filters easily today.</p></article>";
    assert_eq!(
        internal_page(
            &full_page(article, r#"<base href="http://[">"#),
            None,
            &options
        )
        .unwrap_err(),
        rejected(Rejection::InvalidValue)
    );
    assert!(
        internal_page(
            &full_page(article, r#"<base href="http://example.org/">"#),
            None,
            &options
        )
        .is_ok()
    );
}
