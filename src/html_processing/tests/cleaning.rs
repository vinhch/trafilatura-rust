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
