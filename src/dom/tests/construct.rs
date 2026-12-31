use super::*;
use crate::dom::AttrValue;
use crate::error::TreeLimit;
use lean_string::LeanString;

fn max_depth(tree: &Tree) -> usize {
    let mut deepest = 0;
    let mut stack = vec![(tree.root(), 1)];
    while let Some((id, depth)) = stack.pop() {
        deepest = deepest.max(depth);
        stack.extend(tree.children(id).map(|child| (child, depth + 1)));
    }
    deepest
}

#[test]
fn dump_matches_python_format() {
    // Input of tools/parity test_dump_tree_format; the comment is not a node and libxml2 adds no head
    // for a document without head content, so the expected text is the python text unchanged.
    let html = r#"<html><body><div b="2" a="1">x<!--c--><p> </p>tail</div><svg><path d="M0"/></svg></body></html>"#;
    let python = concat!(
        "html\n",
        "  body\n",
        "    div a=\"1\" b=\"2\"\n",
        "      #text \"x\"\n",
        "      p\n",
        "        #text \" \"\n",
        "      #text \"tail\"\n",
        "    svg@svg\n",
        "      path@svg d=\"M0\"\n",
    );
    assert_eq!(dump(&parse(html)), python);

    // The same tree built by hand, without the implied head, gives the Python string verbatim.
    let name = |n: &str| LocalName::from(n);
    let attr = |k: &str, v: &str| (name(k), AttrValue::from(v));
    let mut tree = Tree::new(name("html"), Box::default());
    let body = tree.add_child(tree.root(), name("body"), Box::default());
    let div = tree.add_child(
        body,
        name("div"),
        Box::from([attr("b", "2"), attr("a", "1")]),
    );
    tree.add_text(div, "x");
    let p = tree.add_child(div, name("p"), Box::default());
    tree.add_text(p, " ");
    tree.add_text(div, "tail");
    let svg = tree.add_child(body, name("svg"), Box::default());
    tree.add_child(svg, name("path"), Box::from([attr("d", "M0")]));
    assert_eq!(dump(&tree), python);
}

#[test]
fn dump_tags_plain_svg_by_ancestor() {
    let name = |n: &str| LocalName::from(n);
    let mut tree = Tree::new(name("html"), Box::default());
    let body = tree.add_child(tree.root(), name("body"), Box::default());
    let svg = tree.add_child(body, name("svg"), Box::default());
    let path = tree.add_child(svg, name("path"), Box::default());
    let math = tree.add_child(body, name("math"), Box::default());
    tree.add_child(math, name("mi"), Box::default());
    let outer = tree.add_child(body, name("svg"), Box::default());
    let inner = tree.add_child(outer, name("math"), Box::default());
    tree.add_child(inner, name("mn"), Box::default());
    // The outermost name wins, as `foreign = foreign or ...` in treedump.
    let expected = concat!(
        "html\n  body\n",
        "    svg@svg\n      path@svg\n",
        "    math@math\n      mi@math\n",
        "    svg@svg\n      math@svg\n        mn@svg\n",
    );
    assert_eq!(dump(&tree), expected);
    // The dump root starts with no inherited tag; ancestors above it are not looked at.
    assert_eq!(dump_from(&tree, path), "path\n");
}

#[test]
fn text_and_tail_follow_lxml() {
    let tree = parse("<p>a<b>b</b>c</p>");
    let p = tree.node(find(&tree, "p"));
    let b = tree.node(find(&tree, "b"));
    assert_eq!(p.text.as_deref(), Some("a"));
    assert_eq!(b.text.as_deref(), Some("b"));
    assert_eq!(b.tail.as_deref(), Some("c"));
}

fn root_with_child() -> (Tree, NodeId, NodeId) {
    let mut tree = Tree::new(LocalName::from("a"), Box::default());
    let root = tree.root();
    let child = tree.add_child(root, LocalName::from("b"), Box::default());
    (tree, root, child)
}

#[test]
fn add_text_owned_moves_into_empty_target() {
    let mut tree = Tree::new(LocalName::from("a"), Box::default());
    let root = tree.root();
    let text = LeanString::from("x".repeat(100));
    let ptr = text.as_ptr();
    tree.add_text_owned(root, text);
    let stored = tree.node(root).text.as_ref().unwrap();
    assert_eq!(stored.len(), 100);
    assert_eq!(stored.as_ptr(), ptr);
}

#[test]
fn add_text_owned_appends_to_last_child_tail() {
    let (mut tree, root, child) = root_with_child();
    tree.add_text(root, "a");
    tree.add_text_owned(root, "b".into());
    assert_eq!(tree.node(child).tail.as_deref(), Some("ab"));
    assert_eq!(tree.node(root).text, None);
}

#[test]
fn add_text_owned_ignores_empty_text() {
    let mut tree = Tree::new(LocalName::from("a"), Box::default());
    let root = tree.root();
    tree.add_text_owned(root, LeanString::default());
    assert_eq!(tree.node(root).text, None);
}

#[test]
fn add_text_owned_drops_spare_capacity() {
    let mut tree = Tree::new(LocalName::from("a"), Box::default());
    let root = tree.root();
    let mut text = LeanString::with_capacity(256);
    text.push_str(&"x".repeat(100));
    tree.add_text_owned(root, text);
    let stored = tree.node(root).text.as_ref().unwrap();
    assert_eq!(stored.len(), 100);
    assert!(stored.capacity() < 256);
}

#[test]
fn short_run_is_stored_inline() {
    for (len, heap) in [(16, false), (17, true)] {
        let mut tree = Tree::new(LocalName::from("a"), Box::default());
        let root = tree.root();
        tree.add_text_owned(root, "x".repeat(len).into());
        let stored = tree.node(root).text.as_ref().unwrap();
        assert_eq!(stored.is_heap_allocated(), heap, "{len} bytes");
    }
}

#[test]
fn short_attribute_value_is_stored_inline() {
    for (len, shared) in [(16, false), (17, true)] {
        let value = AttrValue::from("x".repeat(len).as_str());
        let copy = value.clone();
        assert_eq!(&*copy, "x".repeat(len), "{len} bytes");
        // A long value shares its buffer with the clone; an inline one is copied.
        assert_eq!(copy.as_ptr() == value.as_ptr(), shared, "{len} bytes");
    }
}

#[test]
fn text_lengths_round_trip_through_copy() {
    for len in [15, 16, 17, 32, 33] {
        let text = "y".repeat(len);
        let mut tree = Tree::new(LocalName::from("a"), Box::default());
        let root = tree.root();
        tree.add_text_owned(root, text.as_str().into());
        let child = tree.add_child(root, LocalName::from("b"), Box::default());
        let copy = tree.copy(root, &Call::default()).unwrap();
        assert_eq!(
            tree.node(copy).text.as_deref(),
            Some(text.as_str()),
            "{len}"
        );
        tree.add_text_owned(root, text.as_str().into());
        assert_eq!(
            tree.node(child).tail.as_deref(),
            Some(text.as_str()),
            "{len}"
        );
        let copy = tree.copy(child, &Call::default()).unwrap();
        assert_eq!(
            tree.node(copy).tail.as_deref(),
            Some(text.as_str()),
            "{len}"
        );
    }
}

/// How often the capacity of the stored text changed while 10,000 pieces of 8 bytes were appended.
fn capacity_changes(mut append: impl FnMut(&str) -> usize) -> usize {
    let mut changes = 0;
    let mut last = 0;
    for _ in 0..10_000 {
        let capacity = append("abcdefgh");
        if capacity != last {
            changes += 1;
            last = capacity;
        }
    }
    changes
}

#[test]
fn add_text_owned_appends_amortized() {
    let mut tree = Tree::new(LocalName::from("a"), Box::default());
    let root = tree.root();
    let changes = capacity_changes(|piece| {
        tree.add_text_owned(root, piece.into());
        tree.node(root)
            .text
            .as_ref()
            .map_or(0, |text| text.capacity())
    });
    assert!(changes <= 40, "{changes}");
    assert_eq!(
        tree.node(root).text.as_ref().map(|text| text.len()),
        Some(80_000)
    );
}

#[test]
fn join_appends_amortized() {
    let mut slot = None;
    let changes = capacity_changes(|piece| {
        crate::dom::mutate::join(&mut slot, Some(lean_string::LeanString::from(piece)));
        slot.as_ref()
            .map_or(0, |text: &lean_string::LeanString| text.capacity())
    });
    assert!(changes <= 40, "{changes}");
    assert_eq!(slot.as_ref().map(|text| text.len()), Some(80_000));
}

#[test]
fn table_root_gets_no_implied_tbody_or_head() {
    // oracle: fromstring("<table><tr><td>x</td></tr></table>") is the table itself, with no tbody or head
    let tree = parse("<table><tr><td>x</td></tr></table>");
    let text = dump(&tree);
    assert_eq!(text, "table\n  tr\n    td\n      #text \"x\"\n");
}

#[test]
fn depth_limit_cuts_and_drops_rest() {
    let html = format!("{}<p>after</p>", "<div>".repeat(300));
    let tree = parse(&html);
    // oracle: the body has one child, so fromstring returns the first div as the root; the cut at
    // 256 elements of the document (html and body included) leaves 254 divs
    assert_eq!(max_depth(&tree), 254);
    let text = dump(&tree);
    assert!(!text.contains("after"), "{text}");
}

#[test]
fn max_nodes_rejects() {
    let html = "<span></span>".repeat(10_000);
    let limits = ParseLimits {
        max_nodes: Some(1000),
        ..ParseLimits::default()
    };
    let err = parse_document(&html, &limits, &Call::default()).unwrap_err();
    assert_eq!(
        err,
        ExtractError::Rejected(Rejection::TreeTooLarge(TreeLimit::MaxNodes))
    );
    let unlimited = ParseLimits {
        max_nodes: None,
        ..ParseLimits::default()
    };
    let tree = parse_document(&html, &unlimited, &Call::default()).unwrap();
    assert!(tree.len() > 10_000);
}

#[test]
fn default_limit_is_the_default_max_nodes() {
    assert_eq!(ParseLimits::default().max_nodes, Some(DEFAULT_MAX_NODES));
}

#[test]
fn formatting_element_input_is_linear_by_default() {
    // Each `<p>` closes the one before it, and libxml2 never rebuilds the 200 `<b>` above.
    // oracle: fromstring builds 10,203 elements for this input
    let mut html = String::from("<html><body><p>");
    for i in 0..200 {
        html.push_str(&format!("<b id={i}>"));
    }
    html.push_str(&"<p>x".repeat(10_000));
    let tree = parse_document(&html, &ParseLimits::default(), &Call::default()).unwrap();
    assert_eq!(tree.len(), 10_203);
}

#[test]
fn cancelled_before_parse() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let err = parse_document("<p>x</p>", &ParseLimits::default(), &call).unwrap_err();
    assert_eq!(err, ExtractError::Cancelled);

    let past = Instant::now().checked_sub(Duration::from_secs(1)).unwrap();
    let call = Call::default().deadline(past);
    let err = parse_fragment("<p>x</p>", &ParseLimits::default(), &call).unwrap_err();
    assert_eq!(err, ExtractError::DeadlineExceeded);

    // Cancel wins when both apply.
    let call = Call::default().cancel(&token).deadline(past);
    assert_eq!(call.check(), Err(ExtractError::Cancelled));
}

#[test]
fn fragment_root_is_the_div_context() {
    let tree = parse_fragment("a<b>b</b>c", &ParseLimits::default(), &Call::default()).unwrap();
    let root = tree.node(tree.root());
    assert_eq!(&*root.name, "div");
    assert_eq!(root.text.as_deref(), Some("a"));
    let b = tree.node(tree.children(tree.root()).next().unwrap());
    assert_eq!(b.tail.as_deref(), Some("c"));
}

#[test]
fn dump_keeps_invalid_names_and_characters() {
    let tree = parse("<div @click=\"x\" :href=\"y\" id=\"z\">a\u{1}b</div>");
    let exact = dump(&tree);
    assert!(
        exact.contains("div :href=\"y\" @click=\"x\" id=\"z\"\n"),
        "{exact}"
    );
    assert!(exact.contains("#text \"a\\u0001b\""), "{exact}");
}

#[test]
fn dump_writes_clark_attribute_name_by_local_part() {
    // libxml2 keeps `{count}` as a name; lxml reads it as namespace `count` with no local name, and
    // treedump.py writes that empty local name. Attributes still sort by their full name.
    let tree = parse("<a href=\"h\" {count}=\"\" class=\"c\">x</a>");
    let exact = dump(&tree);
    assert!(
        exact.contains("a class=\"c\" href=\"h\" =\"\"\n"),
        "{exact}"
    );
}

#[test]
fn dump_from_detached_copy() {
    let mut tree = parse("<div id=\"x\">t<p class=\"a\">a<b>b</b>c</p>tail<i>i</i></div>tail2");
    // oracle: the text after the div keeps the body from being one element, so fromstring returns the
    // body as a `div` holding the `div id="x"`, which is the root's first child
    let div = tree.first_child(tree.root()).unwrap();
    let copy = tree.copy(div, &Call::default()).unwrap();
    assert_eq!(tree.node(copy).parent(), None);
    // the copy is the root of its dump and its tail is left out
    let expected = concat!(
        "div id=\"x\"\n",
        "  #text \"t\"\n",
        "  p class=\"a\"\n",
        "    #text \"a\"\n",
        "    b\n",
        "      #text \"b\"\n",
        "    #text \"c\"\n",
        "  #text \"tail\"\n",
        "  i\n",
        "    #text \"i\"\n",
    );
    assert_eq!(dump_from(&tree, copy), expected);
    assert_eq!(dump_from(&tree, div), expected);
    // the root as `id` is `dump`
    assert_eq!(dump_from(&tree, tree.root()), dump(&tree));
}

#[test]
fn tree_is_send_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Tree>();
    assert_send_sync::<CancelToken>();
    assert_send_sync::<ExtractError>();
}

#[test]
fn max_nodes_counts_the_elements_of_formatting_input() {
    // oracle: fromstring builds 2,053 elements for this input: the limit is exact at that count
    let mut html = String::from("<html><body><p>");
    for i in 0..50 {
        html.push_str(&format!("<b id={i}>"));
    }
    html.push_str(&"<p>x".repeat(2000));
    let limited = |max_nodes| ParseLimits {
        max_nodes: Some(max_nodes),
        ..ParseLimits::default()
    };
    let err = parse_document(&html, &limited(2_052), &Call::default()).unwrap_err();
    assert_eq!(
        err,
        ExtractError::Rejected(Rejection::TreeTooLarge(TreeLimit::MaxNodes))
    );
    let tree = parse_document(&html, &limited(2_053), &Call::default()).unwrap();
    assert_eq!(tree.len(), 2_053);
}
