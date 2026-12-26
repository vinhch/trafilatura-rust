use super::*;
use crate::xpaths::select;

#[test]
fn recover_scan_cap_counts_code_points() {
    // oracle: [len(trim("".join(el.itertext()))) for el in body] is [149999, 99] after
    // recover_wild_text(html.fromstring(page), etree.Element("body"), Extractor(recall=True)) with
    // page = <html><body><div>FILLER</div><div>CONTAINER</div><div>DUP</div></body></html>, the
    // filler 3000 times 49 "é" and a space: 150000 code points, 297000 bytes (over
    // DEDUPE_SCAN_CAP), so the duplicate is dropped only when the cap counts code points
    let container = "The quick brown fox jumps over the lazy dog while the sun was setting slowly over the meadow today.";
    let duplicate = "quick brown fox jumps over the lazy dog while the sun was setting slowly";
    let filler = format!("{} ", "\u{e9}".repeat(49)).repeat(3000);
    assert!(filler.len() > DEDUPE_SCAN_CAP && filler.chars().count() < DEDUPE_SCAN_CAP);
    let page = format!(
        "<html><body><div>{filler}</div><div>{container}</div><div>{duplicate}</div></body></html>"
    );
    let mut tree = parse_document(&page, &ParseLimits::default(), &Call::default()).unwrap();
    let root = tree.root();
    let body = tree.new_element("body");
    let options = options_with_recall(true);
    let call = Call::default();
    recover_wild_text(&mut tree, root, body, &ctx_for(&options, &call), None, None).unwrap();
    let lengths: Vec<usize> = tree
        .children(body)
        .map(|el| elem_text(&tree, el).chars().count())
        .collect();
    assert_eq!(lengths, [149_999, 99]);
}

#[test]
fn prune_checks_cancellation() {
    let mut tree = xml("<div><p>a</p></div>");
    let root = tree.root();
    let options = options();
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    assert_eq!(
        prune_unwanted_sections(
            &mut tree,
            root,
            TAG_CATALOG,
            &ctx_for(&options, &call),
            false
        ),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn prune_precision_drops_trailing_titles_with_their_tails() {
    // oracle: for each source, prune_unwanted_sections(html.fromstring(source) with h1 renamed head,
    // {"p", "head"}, Extractor(precision=True)) then etree.tostring
    let precision = Extractor::new(
        Config::default(),
        Format::Python,
        true,
        false,
        None,
        false,
        false,
        Default::default(),
        Default::default(),
    );
    let call = Call::default();
    let pruned = |source: &str| {
        let mut tree = xml(source);
        let root = tree.root();
        prune_unwanted_sections(
            &mut tree,
            root,
            &["p", "head"],
            &ctx_for(&precision, &call),
            false,
        )
        .unwrap();
        show(&tree, root)
    };
    assert_eq!(
        pruned("<div><p>text</p><head>t1</head><head>t2</head></div>"),
        "<div><p>text</p></div>"
    );
    assert_eq!(
        pruned("<div><p>text</p><head>t1</head>tail<head>t2</head></div>"),
        "<div><p>text</p></div>"
    );
    assert_eq!(
        pruned("<div><head>t0</head><p>text</p><head>t1</head><head>t2</head></div>"),
        "<div><head>t0</head><p>text</p></div>"
    );
}

#[test]
fn recover_recall_selects_lb_list_code_and_div() {
    // oracle: recover_wild_text(html.fromstring(source), etree.Element("body"), Extractor(recall=True))
    // for source = <div><list><item>entry one text</item></list><lb/>loose tail text<code>x = 1</code>
    // <div>block text</div></div> gives <body><list><item>entry one text</item></list>
    // <p>loose tail text</p><code>x = 1</code><p>block text</p></body>
    let mut tree = xml(concat!(
        "<div><list><item>entry one text</item></list><lb/>loose tail text<code>x = 1</code>",
        "<div>block text</div></div>"
    ));
    let root = tree.root();
    let body = tree.new_element("body");
    let options = options_with_recall(true);
    let call = Call::default();
    recover_wild_text(&mut tree, root, body, &ctx_for(&options, &call), None, None).unwrap();
    assert_eq!(
        show(&tree, body),
        concat!(
            "<body><list><item>entry one text</item></list><p>loose tail text</p>",
            "<code>x = 1</code><p>block text</p></body>"
        )
    );
}

#[test]
fn test_paragraph_text_threshold() {
    // The markups follow upstream test_paragraph_text_threshold, whose minimums the test below feeds
    // through `extract_content`; the pairs are derived
    // from that test and checked by hand against `//p//text()`, not from an oracle run:
    // (bool(texts), len("".join(texts))) with texts = etree.fromstring(markup).xpath("//p//text()")
    // for each markup below. The comment and the processing instruction of the seventh markup are
    // not nodes of this crate's tree, so its three text pieces are one piece of the same length.
    let cases = [
        ("<root/>", (false, 0)),
        ("<root><p/></root>", (false, 0)),
        ("<root><p>abc</p><p>def</p></root>", (true, 6)),
        (
            "<root><p>A<hi>B</hi>C<hi>D</hi>E</p>outside</root>",
            (true, 5),
        ),
        ("<root><p>α中🙂</p><p>text</p></root>", (true, 7)),
        (
            "<root><p>A<p>B<hi>C</hi>D</p>E</p><p>F</p></root>",
            (true, 6),
        ),
        ("<root><p>ABC</p></root>", (true, 3)),
        (
            "<root><div><p>long enough paragraph</p></div><article><p>x</p></article></root>",
            (true, 22),
        ),
    ];
    let call = Call::default();
    for (markup, expected) in cases {
        let tree = xml(markup);
        let root = tree.root();
        for subtree in std::iter::once(root).chain(tree.children(root).last()) {
            let pair = paragraph_text(&tree, tree.root_of(subtree), &call).unwrap();
            assert_eq!(pair, expected, "{markup}");
        }
    }
}

#[test]
fn paragraph_text_length_decides_whether_div_is_extracted() {
    // oracle: scripts/oracle.sh with extract_content(html.fromstring(page), o)[1] where
    // o = Extractor(**kw) with o.min_extracted_size = 60 and
    // page = <html><body><article><div>Divtext here.</div><p>x * n</p></article></body></html>;
    // "Divtext" in the text is True at n = 59, 60 and 179 and False at 180 and 181 (balanced, the
    // minimum times 3), and for precision (factor 1) True at n = 59 and False at 60, 179, 180, 181
    for (precision, cases) in [
        (
            false,
            [
                (59, true),
                (60, true),
                (179, true),
                (180, false),
                (181, false),
            ],
        ),
        (
            true,
            [
                (59, true),
                (60, false),
                (179, false),
                (180, false),
                (181, false),
            ],
        ),
    ] {
        let mut options = Extractor::new(
            Config::default(),
            Format::Python,
            precision,
            false,
            None,
            false,
            false,
            Default::default(),
            Default::default(),
        );
        options.min_extracted_size = 60;
        let call = Call::default();
        for (length, has_div) in cases {
            let page = format!(
                "<html><body><article><div>Divtext here.</div><p>{}</p></article></body></html>",
                "x".repeat(length)
            );
            let mut tree = parse_document(&page, &ParseLimits::default(), &call).unwrap();
            let root = tree.root();
            let (_, text) = extract_content(&mut tree, root, &ctx_for(&options, &call)).unwrap();
            assert_eq!(
                text.contains("Divtext"),
                has_div,
                "precision {precision}, {length} characters"
            );
        }
    }
}

/// The text `extract_content` returns for `page` parsed as `html.fromstring` does,
/// in balanced focus with `min_extracted_size` set to 60.
fn rescued_text(page: &str) -> String {
    let mut tree = parse_document(page, &ParseLimits::default(), &Call::default()).unwrap();
    let root = tree.root();
    let mut options = options();
    options.min_extracted_size = 60;
    let call = Call::default();
    let (_, text) = extract_content(&mut tree, root, &ctx_for(&options, &call)).unwrap();
    text
}

const COLON_INTRO: &str = "We collect the following:";
const COLON_LIST: &str = "<list><item>apple one</item><item>pear two</item></list>";

#[test]
fn colon_intro_ends_at_xpath_whitespace_only() {
    // oracle: extract_content(html.fromstring(page), o)[1] with o = Extractor(fast=True) and
    // o.min_extracted_size = 60, for page = "<body><div><p>We collect the following:" + sep +
    // "</p><list><item>apple one</item><item>pear two</item></list><p>short close</p></div></body>"
    // -> 'We collect the following: apple one pear two short close' for sep = " " and
    // 'We collect the following: short close' for sep = "&nbsp;" and "&#8195;": normalize-space
    // trims space, tab, CR and LF only, so the list after a no-break space is not recovered
    for (separator, expected) in [
        (
            " ",
            "We collect the following: apple one pear two short close",
        ),
        ("&nbsp;", "We collect the following: short close"),
        ("&#8195;", "We collect the following: short close"),
    ] {
        let page = format!(
            "<body><div><p>{COLON_INTRO}{separator}</p>{COLON_LIST}<p>short close</p></div></body>"
        );
        assert_eq!(rescued_text(&page), expected, "separator {separator:?}");
    }
}

#[test]
fn rescue_lists_count_once_the_rest_reaches_the_minimum_size() {
    // oracle: same call for page = "<body><div><p>We collect the following:</p>" + list + "<p>" +
    // "c" * n + "</p></div></body>" -> the text with the list for n = 33 (the rest is 25 + 1 + 33 =
    // 59 code points) and without it for n = 34 (60 = min_extracted_size)
    let rescued = |n: usize| {
        rescued_text(&format!(
            "<body><div><p>{COLON_INTRO}</p>{COLON_LIST}<p>{}</p></div></body>",
            "c".repeat(n)
        ))
    };
    assert_eq!(
        rescued(33),
        format!(
            "We collect the following: apple one pear two {}",
            "c".repeat(33)
        )
    );
    assert_eq!(
        rescued(34),
        format!("We collect the following: {}", "c".repeat(34))
    );
}

#[test]
fn rescue_length_counts_the_tail_of_an_unmarked_block() {
    // oracle: same call for page = "<body><div><p>We collect the following:</p>" + list + "<p>" +
    // "c" * 19 + "</p>" + tail + "</div></body>" -> 'We collect the following: apple one pear two
    // ccccccccccccccccccc' for tail = "" (45 code points outside the list) and 'We collect the
    // following: ccccccccccccccccccc ten chars here' for tail = " ten chars here" (45 + 1 + 14)
    let cs = "c".repeat(19);
    let rescued = |tail: &str| {
        rescued_text(&format!(
            "<body><div><p>{COLON_INTRO}</p>{COLON_LIST}<p>{cs}</p>{tail}</div></body>"
        ))
    };
    assert_eq!(
        rescued(""),
        format!("We collect the following: apple one pear two {cs}")
    );
    assert_eq!(
        rescued(" ten chars here"),
        format!("We collect the following: {cs} ten chars here")
    );
}

#[test]
fn rescue_length_counts_a_list_the_body_already_holds() {
    // oracle: same call for page = "<body><article><p>Intro text here.</p><list><item>kiwi three
    // </item><item>plum four</item></list></article><div><p>We collect the following:</p>" + list +
    // "<p>cccccccccc</p></div></body>" -> 'Intro text here. kiwi three plum four We collect the
    // following: cccccccccc': with the unmarked list the rest is 73 code points, without it 53
    let page = format!(
        "<body><article><p>Intro text here.</p><list><item>kiwi three</item><item>plum four</item>\
         </list></article><div><p>{COLON_INTRO}</p>{COLON_LIST}<p>cccccccccc</p></div></body>"
    );
    assert_eq!(
        rescued_text(&page),
        "Intro text here. kiwi three plum four We collect the following: cccccccccc"
    );
}

const GRAPHIC_TAGS: &[&str] = &[
    "code", "del", "head", "hi", "lb", "list", "p", "quote", "graphic",
];

/// `recover_wild_text` over `<wild>` with `<res>` as the body, the dump of `<res>` after.
fn recovered_dump(wild: &str, body: &str, recover: RecoverFn) -> String {
    let mut tree = xml(&format!("<doc><wild>{wild}</wild><res>{body}</res></doc>"));
    let root = tree.root();
    let mut children = tree.children(root);
    let (wild, res) = (children.next().unwrap(), children.next().unwrap());
    drop(children);
    let options = options();
    let call = Call::default();
    recover(
        &mut tree,
        wild,
        res,
        &ctx_for(&options, &call),
        Some(GRAPHIC_TAGS),
    )
    .unwrap();
    dump_from(&tree, res)
}

type RecoverFn =
    fn(&mut Tree, NodeId, NodeId, &Ctx<'_>, Option<&[&str]>) -> Result<(), ExtractError>;

fn recover_current(
    tree: &mut Tree,
    root: NodeId,
    body: NodeId,
    ctx: &Ctx<'_>,
    tags: Option<&[&str]>,
) -> Result<(), ExtractError> {
    recover_wild_text(tree, root, body, ctx, tags, None)
}

fn recover_reference(
    tree: &mut Tree,
    root: NodeId,
    body: NodeId,
    ctx: &Ctx<'_>,
    tags: Option<&[&str]>,
) -> Result<(), ExtractError> {
    recover_wild_text_reference(tree, root, body, ctx, tags)
}

fn graphic_sources_reference<'t>(
    tree: &'t Tree,
    node: NodeId,
    call: &Call<'_>,
) -> Result<HashSet<Option<&'t str>>, ExtractError> {
    let mut visited = 0usize;
    let mut sources = HashSet::new();
    for graphic in tree.iter(node, &["graphic"]) {
        tick(&mut visited, call)?;
        sources.insert(tree.get(graphic, "src"));
    }
    Ok(sources)
}

/// The body of `recover_wild_text` before the graphic sources of `result_body` were kept in one
/// set. The documents it is fed have no list, so the colon test is not copied.
fn recover_wild_text_reference(
    tree: &mut Tree,
    root: NodeId,
    result_body: NodeId,
    ctx: &Ctx<'_>,
    potential_tags: Option<&[&str]>,
) -> Result<(), ExtractError> {
    let call = ctx.call;
    let potential_tags: Vec<&str> = potential_tags.unwrap_or(TAG_CATALOG).to_vec();
    prune_unwanted_sections(tree, root, &potential_tags, ctx, true)?;
    let candidates = select::descendants(tree, root, call, |tree, node| {
        matches!(tree.tag(node), "code" | "p" | "quote" | "table")
    })?;
    let mut visited = 0usize;
    let mut elem_texts: Vec<String> = Vec::new();
    for element in tree.children(result_body) {
        tick(&mut visited, call)?;
        elem_texts.push(elem_text(tree, element));
    }
    let mut existing = String::new();
    let mut existing_len = 0usize;
    for text in elem_texts.iter().filter(|text| !text.is_empty()) {
        if !existing.is_empty() {
            existing.push('\n');
            existing_len += 1;
        }
        existing.push_str(text);
        existing_len += text.chars().count();
    }
    let mut existing_elems: HashSet<String> = elem_texts.into_iter().collect();
    let mut handled: HashSet<NodeId> = HashSet::new();
    for subelem in candidates {
        tick(&mut visited, call)?;
        if tree
            .iterancestors(subelem, &[])
            .any(|ancestor| handled.contains(&ancestor))
        {
            continue;
        }
        let Some(processed) = handle_textelem(tree, subelem, &potential_tags, ctx)? else {
            continue;
        };
        if processed == subelem {
            handled.insert(subelem);
        }
        let text = elem_text(tree, processed);
        if text.is_empty() {
            let images = graphic_sources_reference(tree, processed, call)?;
            if !images.is_empty()
                && images.is_subset(&graphic_sources_reference(tree, result_body, call)?)
            {
                continue;
            }
        }
        let under_cap = existing_len <= DEDUPE_SCAN_CAP;
        let tail = tree.node(processed).tail.as_deref();
        let fragment = if text_chars_test(tail) {
            trim_owned(format!("{text}{}", tail.unwrap_or_default()))
        } else {
            String::new()
        };
        if !text.is_empty()
            && (existing_elems.contains(&text)
                || (under_cap
                    && ((text.chars().count() > MIN_DUPLICATE_LENGTH && existing.contains(&text))
                        || (!fragment.is_empty() && existing.contains(&fragment)))))
        {
            continue;
        }
        tree.append(result_body, processed);
        if under_cap {
            let added = if fragment.is_empty() {
                &text
            } else {
                &fragment
            };
            existing.push('\n');
            existing.push_str(added);
            existing_len += 1 + added.chars().count();
        }
        existing_elems.insert(text);
    }
    Ok(())
}

/// Each case is checked against the current function and the reference copy.
fn assert_recovered(wild: &str, body: &str, expected: &str) {
    assert_eq!(recovered_dump(wild, body, recover_current), expected);
    assert_eq!(recovered_dump(wild, body, recover_reference), expected);
}

#[test]
fn recover_image_only_skips_source_in_body() {
    assert_recovered(
        r#"<p><graphic src="a.jpg"/></p>"#,
        r#"<p><graphic src="a.jpg"/></p>"#,
        "res\n  p\n    graphic src=\"a.jpg\"\n",
    );
}

#[test]
fn recover_image_only_skips_source_appended_earlier() {
    assert_recovered(
        r#"<p><graphic src="a.jpg"/></p><p><graphic src="a.jpg"/></p>"#,
        "",
        "res\n  p\n    graphic src=\"a.jpg\"\n",
    );
}

#[test]
fn recover_image_only_without_src() {
    assert_recovered("<p><graphic/></p><p><graphic/></p>", "", "res\n");
}

#[test]
fn recover_image_only_keeps_partly_new_block() {
    assert_recovered(
        r#"<p><graphic src="a.jpg"/><graphic src="b.jpg"/></p>"#,
        r#"<p><graphic src="a.jpg"/></p>"#,
        "res\n  p\n    graphic src=\"a.jpg\"\n  p\n    graphic src=\"a.jpg\"\n    graphic src=\"b.jpg\"\n",
    );
}

#[test]
fn recover_image_only_nested_graphics() {
    assert_recovered(
        r#"<p><graphic src="a.jpg"><graphic src="b.jpg"/></graphic></p><p><graphic src="b.jpg"/></p>"#,
        "",
        "res\n  p\n    graphic src=\"a.jpg\"\n    graphic src=\"b.jpg\"\n",
    );
}

#[test]
fn recover_wild_text_matches_reference() {
    let mut rng = crate::test_rng::Xorshift(0x9E37_79B9_7F4A_7C15);
    let sources = ["a", "b", "c", "d", "e", "f"];
    let graphic = |rng: &mut crate::test_rng::Xorshift| match rng.below(7) {
        6 => "<graphic/>".to_string(),
        n => format!(r#"<graphic src="{}.jpg"/>"#, sources[n as usize]),
    };
    for case in 0..2_000 {
        let mut body = String::new();
        for _ in 0..rng.below(6) {
            if rng.below(4) == 0 {
                body.push_str(&format!("<p>body text {}</p>", rng.below(4)));
            } else {
                body.push_str(&format!("<p>{}</p>", graphic(&mut rng)));
            }
        }
        let mut wild = String::new();
        for _ in 0..rng.below(31) {
            match rng.below(6) {
                0 => wild.push_str(&format!("<p>wild text {}</p>", rng.below(6))),
                1 => wild.push_str(&format!(
                    "<p>{}</p>",
                    format_args!(
                        "<graphic src=\"{}.jpg\">{}</graphic>",
                        sources[rng.below(6) as usize],
                        graphic(&mut rng)
                    )
                )),
                _ => {
                    wild.push_str("<p>");
                    for _ in 0..=rng.below(3) {
                        wild.push_str(&graphic(&mut rng));
                    }
                    wild.push_str("</p>");
                }
            }
        }
        assert_eq!(
            recovered_dump(&wild, &body, recover_current),
            recovered_dump(&wild, &body, recover_reference),
            "case {case}: wild {wild} body {body}"
        );
    }
}
