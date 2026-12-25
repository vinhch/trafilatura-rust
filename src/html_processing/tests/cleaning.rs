use super::*;

/// `<html><body><p>a <math ...>...</math>{tail}</p></body></html>` with `math` a plain element, the
/// shape libxml2 gives upstream; returns the tree and the `p`.
fn math_page(math_attrs: &[(&str, &str)], tex: Option<&str>, tail: &str) -> (Tree, NodeId) {
    let name = |n: &str| LocalName::from(n);
    let mut tree = Tree::new(name("html"), Box::default());
    let body = tree.add_child(tree.root(), name("body"), Box::default());
    let p = tree.add_child(body, name("p"), Box::default());
    tree.add_text(p, "a ");
    let math = tree.add_child(p, name("math"), attrs(math_attrs));
    match tex {
        Some(tex) => {
            let semantics = tree.add_child(math, name("semantics"), Box::default());
            let annotation = tree.add_child(
                semantics,
                name("annotation"),
                attrs(&[("encoding", "application/x-tex")]),
            );
            tree.add_text(annotation, tex);
        }
        None => {
            let mi = tree.add_child(math, name("mi"), Box::default());
            tree.add_text(mi, "q");
        }
    }
    tree.add_text(p, tail);
    (tree, p)
}

/// The text of the paragraph of `math_page` after `tree_cleaning`, and whether a `math` is left.
fn cleaned_paragraph(math_attrs: &[(&str, &str)], tex: Option<&str>, tail: &str) -> (String, bool) {
    let (mut tree, p) = math_page(math_attrs, tex, tail);
    let options = options();
    let call = Call::default();
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let root = tree.root();
    tree_cleaning(&mut tree, root, &ctx).unwrap();
    (tree.text_content(p), tree.find(root, "math").is_some())
}

#[test]
fn recover_math_on_plain_math() {
    // the annotation holds the original LaTeX and takes precedence over alttext
    let (text, has_math) = cleaned_paragraph(&[("alttext", "rendered")], Some("x^2"), " b");
    assert_eq!(text, "a \\(x^2\\) b");
    assert!(!has_math);
    // alttext is used when there is no LaTeX annotation
    let (text, _) = cleaned_paragraph(&[("alttext", "y_1")], None, " b");
    assert_eq!(text, "a \\(y_1\\) b");
    // display="block" yields block delimiters
    let (text, _) = cleaned_paragraph(&[("display", "block"), ("alttext", "z")], None, "");
    assert_eq!(text, "a \\[z\\]");
    // nothing to recover: the element is dropped
    let (text, has_math) = cleaned_paragraph(&[], None, " b");
    assert_eq!(text, "a  b");
    assert!(!has_math);
    // the tail of the formula survives alongside the recovered source
    let (text, _) = cleaned_paragraph(&[("alttext", "u")], None, " tail");
    assert_eq!(text, "a \\(u\\) tail");
}

#[test]
fn cleaning_removes_every_match_like_strip_elements() {
    let mut tree = parse_document(
        "<aside><aside>in</aside></aside><aside>after</aside><p>x</p>",
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    let options = options();
    let call = Call::default();
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let root = tree.root();
    tree_cleaning(&mut tree, root, &ctx).unwrap();
    // oracle: etree.tostring(tree_cleaning(html.fromstring(html), Extractor())) -> b'<div><p>x</p></div>'
    let expected = "div\n  p\n    #text \"x\"\n";
    assert_eq!(dump(&tree), expected);
}

#[test]
fn cleaning_keeps_a_root_that_is_the_only_match() {
    let mut tree = parse_document(
        "<html><body><aside><p>x</p></aside><p>keep</p></body></html>",
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    let options = options();
    let call = Call::default();
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let document = tree.root();
    let aside = tree.find(document, "aside").unwrap();
    let returned = tree_cleaning_with(&mut tree, aside, &ctx, &["aside"], &[]).unwrap();
    // oracle: MANUALLY_CLEANED = ["aside"]; MANUALLY_STRIPPED = []; d = html.fromstring(html);
    // r = tree_cleaning(d.find(".//aside"), Extractor()); etree.tostring(d) -> the input unchanged:
    // the root of the call is never removed; r is not d.find(".//aside") and
    // etree.tostring(r) -> b'<aside><p>x</p></aside>', the restored copy
    assert_ne!(returned, aside);
    assert_eq!(tree.tag(returned), "aside");
    assert_eq!(tree.text_content(returned), "x");
    assert_eq!(tree.iter(returned, &["p"]).count(), 1);
    let expected =
        "html\n  body\n    aside\n      p\n        #text \"x\"\n    p\n      #text \"keep\"\n";
    assert_eq!(dump(&tree), expected);
}

/// `.//div[@class='widget']`
fn widget_divs(tree: &Tree, context: NodeId, call: &Call<'_>) -> Result<Vec<NodeId>, ExtractError> {
    descendants(tree, context, call, |tree, id| {
        tree.tag(id) == "div" && tree.get(id, "class") == Some("widget")
    })
}

/// Whether `prune_unwanted_nodes(body, [widget_divs], with_backup=True)` removes the widgets of
/// `<body><p>{kept}</p>{widgets}</body>`.
fn backup_prunes(kept: usize, widgets: &str) -> bool {
    let html = format!(
        "<html><body><p>{}</p>{widgets}</body></html>",
        "k".repeat(kept)
    );
    let call = Call::default();
    let mut tree = parse_document(&html, &ParseLimits::default(), &call).unwrap();
    let root = tree.root();
    let body = tree.find(root, "body").unwrap();
    let before = tree.text_content(body);
    prune_unwanted_nodes(&mut tree, body, &[widget_divs], true, &call).unwrap();
    tree.text_content(body) != before
}

#[test]
fn backup_guard_boundary() {
    // pruned only when `old_len - removed > old_len / 7`, a float division: old_len 70 gives 10.0
    // (kept == 10 is not enough), old_len 71 gives 10.14 (kept == 10 is not enough either)
    // oracle: prune_unwanted_nodes(body, [XPath(".//div[@class='widget']")], with_backup=True) over
    // parse_document("<html><body><p>" + "k" * kept + "</p><div class='widget'>" + "w" * widget
    // + "</div></body></html>"), true when body.text_content() changed
    for (kept, widget, pruned) in [
        (10, 60, false), // old_len 70: exactly old_len - old_len / 7 removed
        (11, 59, true),  // one character less removed
        (9, 61, false),  // one character more removed
        (10, 61, false), // old_len 71
        (11, 60, true),
        (12, 59, true),
    ] {
        let widgets = format!("<div class='widget'>{}</div>", "w".repeat(widget));
        assert_eq!(
            backup_prunes(kept, &widgets),
            pruned,
            "kept {kept}, widget {widget}"
        );
    }
}

#[test]
fn backup_counts_nested_match_once() {
    // A widget inside a widget is deleted with its outer match, so its text counts once: 59 removed
    // of 70 leaves 11 > 10.0 and prunes; counting the inner text twice would remove 89 and keep.
    // oracle: same expression as backup_guard_boundary with the widget
    // "<div class='widget'>" + "o" * outer + "<div class='widget'>" + "n" * inner + "</div></div>"
    for (kept, outer, inner, pruned) in [(11, 30, 29, true), (11, 0, 59, true), (10, 30, 30, false)]
    {
        let widgets = format!(
            "<div class='widget'>{}<div class='widget'>{}</div></div>",
            "o".repeat(outer),
            "n".repeat(inner)
        );
        assert_eq!(
            backup_prunes(kept, &widgets),
            pruned,
            "kept {kept}, outer {outer}, inner {inner}"
        );
    }
    // the outer match is the only deletion: nothing of the nested one is left to find
    let call = Call::default();
    let html = "<html><body><p>keep keep</p><div class='widget'>a<div class='widget'>b</div></div></body></html>";
    let mut tree = parse_document(html, &ParseLimits::default(), &call).unwrap();
    let root = tree.root();
    let body = tree.find(root, "body").unwrap();
    prune_unwanted_nodes(&mut tree, body, &[widget_divs], true, &call).unwrap();
    assert_eq!(tree.text_content(body), "keep keep");
    assert!(tree.find(body, "div").is_none());
}

#[test]
fn template_with_empty_shadowroot_attribute_kept() {
    // an attribute counts as present when its value is empty; only a bare template is deleted
    // oracle: tree_cleaning(load_html(page), Extractor()) with page =
    // "<html><body><div><p>lead</p><template{attr}><p>inner</p></template>tail</div></body></html>"
    // -> `<div><p>lead</p>tail</div>` for no attribute and `<div><p>lead</p><p>inner</p>tail</div>`
    // for shadowrootmode="", shadowroot="" and shadowrootmode="open"
    for (attr, kept) in [
        ("", false),
        (" shadowrootmode=\"\"", true),
        (" shadowroot=\"\"", true),
        (" shadowrootmode=\"open\"", true),
    ] {
        let page = format!(
            "<html><body><div><p>lead</p><template{attr}><p>inner</p></template>tail</div></body></html>"
        );
        let call = Call::default();
        let mut tree = parse_document(&page, &ParseLimits::default(), &call).unwrap();
        let options = options();
        let ctx = Ctx {
            base_budget: None,
            options: Cow::Borrowed(&options),
            call: &call,
        };
        let root = tree.root();
        tree_cleaning(&mut tree, root, &ctx).unwrap();
        let inner = if kept {
            "      p\n        #text \"inner\"\n"
        } else {
            ""
        };
        let expected = format!(
            "html\n  body\n    div\n      p\n        #text \"lead\"\n{inner}      #text \"tail\"\n"
        );
        assert_eq!(dump(&tree), expected, "attribute {attr:?}");
    }
}

/// Whether the undo rule of `tree_cleaning_with(["aside"], [])` restores the `aside` of
/// `<html><body><aside><p>x</p></aside><div>{div}</div></body></html>`: cleaning removes the only
/// paragraph, so the words left in the `div` decide.
fn undo_restores_aside(div: &str) -> bool {
    let page = format!("<html><body><aside><p>x</p></aside><div>{div}</div></body></html>");
    let call = Call::default();
    let mut tree = parse_document(&page, &ParseLimits::default(), &call).unwrap();
    let options = options();
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let root = tree.root();
    let returned = tree_cleaning_with(&mut tree, root, &ctx, &["aside"], &[]).unwrap();
    tree.find(returned, "aside").is_some()
}

#[test]
fn undo_counts_a_word_split_across_text_pieces_twice() {
    // oracle: MANUALLY_CLEANED = ["aside"]; MANUALLY_STRIPPED = []; r = tree_cleaning(
    // html.fromstring(page), Extractor()); b"<aside>" in etree.tostring(r) for page =
    // "<html><body><aside><p>x</p></aside><div>" + "a<b>b</b> " * n + "</div></body></html>"
    // -> True for n = 24 and False for n = 25: each repeat is 2 words (pieces "a", "b", " ")
    for (repeats, restored) in [(24, true), (25, false)] {
        assert_eq!(
            undo_restores_aside(&"a<b>b</b> ".repeat(repeats)),
            restored,
            "{repeats} repeats"
        );
    }
}

#[test]
fn undo_stops_counting_at_fifty_words() {
    // oracle: same call with the div text "w " * n -> True for n = 49, False for n = 50 and 200
    for (words, restored) in [(49, true), (50, false), (200, false)] {
        assert_eq!(
            undo_restores_aside(&"w ".repeat(words)),
            restored,
            "{words} words"
        );
    }
}

#[test]
fn undo_splits_words_on_python_whitespace() {
    // oracle: same call with the div text separator * n, "w" + separator per word -> True for
    // n = 49 and False for n = 50, for U+00A0 and for U+001C (both split `str.split()`)
    for separator in ["\u{a0}", "\u{1c}"] {
        for (words, restored) in [(49, true), (50, false)] {
            assert_eq!(
                undo_restores_aside(&format!("w{separator}").repeat(words)),
                restored,
                "{words} words split by {separator:?}"
            );
        }
    }
}

#[test]
fn undo_word_count_checks_the_call_every_interval() {
    // `3 * CHECK_INTERVAL` whitespace-only pieces leave 0 words, so balanced and recall both
    // restore; balanced alone runs the word count, which checks at pieces 0, 256 and 512
    let checks = |focus: Focus| {
        crate::cancel::assert_every_check_stops(|call| {
            let page = format!(
                "<html><body><aside><p>x</p></aside><div>{}</div></body></html>",
                "<b> </b>".repeat(3 * CHECK_INTERVAL)
            );
            let mut tree = parse_document(&page, &ParseLimits::default(), call)?;
            let mut options = options();
            options.focus = focus;
            let ctx = Ctx {
                base_budget: None,
                options: Cow::Borrowed(&options),
                call,
            };
            let root = tree.root();
            tree_cleaning_with(&mut tree, root, &ctx, &["aside"], &[])
        })
    };
    assert_eq!(checks(Focus::Balanced) - checks(Focus::Recall), 3);
}

#[test]
fn head_cell_retagging_checks_the_call_every_interval() {
    // `3 * CHECK_INTERVAL` `td` of one head row are retagged, and the same count of `th` are not, so
    // the totals differ by the cell ticks only: the cells take the visited counts 1 to 768 after the
    // row's own tick, which checks at 256, 512 and 768
    let checks = |cell: &str| {
        crate::cancel::assert_every_check_stops(|call| {
            let page = format!(
                "<html><body><table><thead><tr>{}</tr></thead></table></body></html>",
                format!("<{cell}>x</{cell}>").repeat(3 * CHECK_INTERVAL)
            );
            let mut tree = parse_document(&page, &ParseLimits::default(), call)?;
            let mut options = options();
            options.tables = true;
            let ctx = Ctx {
                base_budget: None,
                options: Cow::Borrowed(&options),
                call,
            };
            let root = tree.root();
            tree_cleaning(&mut tree, root, &ctx)
        })
    };
    assert_eq!(checks("td") - checks("th"), 3);
}

/// The markup of `<html><body>{body}</body></html>` after `tree_cleaning` with `images` on.
fn cleaned_with_images(body: &str) -> String {
    let call = Call::default();
    let mut tree = parse_document(
        &format!("<html><body>{body}</body></html>"),
        &ParseLimits::default(),
        &call,
    )
    .unwrap();
    let mut options = options();
    options.images = true;
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let root = tree.root();
    let returned = tree_cleaning(&mut tree, root, &ctx).unwrap();
    tree.tostring(returned, false, false)
}

#[test]
fn noscript_images_are_keyed_per_parent_and_inserted_into_it() {
    // the second noscript under the first div sees the image lifted before it; the other div has
    // its own set
    // oracle: etree.tostring(tree_cleaning(html.fromstring(page), Extractor(images=True))) for
    // page = "<html><body><div><noscript><img src=\"a.jpg\"></noscript><noscript><img
    // src=\"a.jpg\"></noscript><noscript><img src=\"b.jpg\"></noscript></div><div><noscript><img
    // src=\"a.jpg\"></noscript></div><p>t</p></body></html>"
    let body = concat!(
        r#"<div><noscript><img src="a.jpg"></noscript><noscript><img src="a.jpg"></noscript>"#,
        r#"<noscript><img src="b.jpg"></noscript></div>"#,
        r#"<div><noscript><img src="a.jpg"></noscript></div><p>t</p>"#
    );
    assert_eq!(
        cleaned_with_images(body),
        r#"<html><body><div><img src="a.jpg"/><img src="b.jpg"/></div><div><img src="a.jpg"/></div><p>t</p></body></html>"#
    );
}

#[test]
fn noscript_lifting_checks_the_call_in_each_walk() {
    // derived from the walk sizes: with `images` on, the lift adds the noscript walk (html, body,
    // noscript, img and the 600 `i`: 3 checks), 1 check for the one noscript, the walk of its
    // parent's images (body and below: 3 checks) and the walk of its own images (1 check)
    let checks = |images: bool| {
        crate::cancel::assert_every_check_stops(|call| {
            let page = format!(
                r#"<html><body><noscript><img src="a.jpg"></noscript>{}</body></html>"#,
                "<i>x</i>".repeat(600)
            );
            let mut tree = parse_document(&page, &ParseLimits::default(), call)?;
            let mut options = options();
            options.images = images;
            let ctx = Ctx {
                base_budget: None,
                options: Cow::Borrowed(&options),
                call,
            };
            let root = tree.root();
            tree_cleaning(&mut tree, root, &ctx)
        })
    };
    assert_eq!(checks(true) - checks(false), 8);
}

#[test]
fn noscript_image_loses_its_tail_when_lifted() {
    // oracle: etree.tostring(tree_cleaning(html.fromstring(page), Extractor(images=True))) for
    // page = "<html><body><div><p>a</p><noscript><img src=\"a.png\">caption</noscript></div>
    // </body></html>" -> b'<html><body><div><p>a</p><img src="a.png"/></div></body></html>'
    assert_eq!(
        cleaned_with_images(r#"<div><p>a</p><noscript><img src="a.png">caption</noscript></div>"#),
        r#"<html><body><div><p>a</p><img src="a.png"/></div></body></html>"#
    );
}

/// The markup of `page` after `tree_cleaning_with` over the given lists, `tables` on or off.
fn cleaned_with_lists(page: &str, cleaned: &[&str], stripped: &[&str], tables: bool) -> String {
    let call = Call::default();
    let mut tree = parse_document(page, &ParseLimits::default(), &call).unwrap();
    let mut options = options();
    options.tables = tables;
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let root = tree.root();
    let returned = tree_cleaning_with(&mut tree, root, &ctx, cleaned, stripped).unwrap();
    tree.tostring(returned, false, false)
}

#[test]
fn undo_restores_a_copy_with_the_stripped_tags_gone() {
    // oracle: MANUALLY_CLEANED = ["aside"]; MANUALLY_STRIPPED = ["font"]; etree.tostring(
    // tree_cleaning(html.fromstring(page), Extractor())) for page = "<html><body><aside><p>short
    // <font>x</font> text</p></aside></body></html>"
    // -> b'<html><body><aside><p>short x text</p></aside></body></html>'
    assert_eq!(
        cleaned_with_lists(
            "<html><body><aside><p>short <font>x</font> text</p></aside></body></html>",
            &["aside"],
            &["font"],
            false
        ),
        "<html><body><aside><p>short x text</p></aside></body></html>"
    );
}

#[test]
fn head_cells_are_renamed_only_below_a_head_row() {
    // oracle: MANUALLY_CLEANED = ["aside"]; MANUALLY_STRIPPED = ["thead"]; etree.tostring(
    // tree_cleaning(html.fromstring(page), Extractor(tables=True))) for page = "<html><body><table>
    // <thead><div><td>x</td></div></thead><tbody><tr><td>y</td></tr></tbody></table></body></html>"
    // -> b'<html><body><table><div><td>x</td></div><tbody><tr><td>y</td></tr></tbody></table>
    // </body></html>'; libxml2 keeps the div between thead and td
    assert_eq!(
        cleaned_with_lists(
            "<html><body><table><thead><div><td>x</td></div></thead><tbody><tr><td>y</td></tr></tbody></table></body></html>",
            &["aside"],
            &["thead"],
            true
        ),
        "<html><body><table><div><td>x</td></div><tbody><tr><td>y</td></tr></tbody></table></body></html>"
    );
}

#[test]
fn noscript_lifting_is_linear_in_the_noscripts_of_one_parent() {
    let count = 100_000;
    let body: String = (0..count)
        .map(|n| format!(r#"<noscript><img src="/i{n}.jpg"></noscript>"#))
        .collect();
    let started = std::time::Instant::now();
    let cleaned = cleaned_with_images(&body);
    // hang guard only: a walk of the parent per noscript makes about 2 * count * count node visits
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    assert_eq!(cleaned.matches("<img ").count(), count);
}
