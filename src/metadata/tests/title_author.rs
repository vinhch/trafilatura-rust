use super::*;

#[test]
fn title_single_h1_wins() {
    // oracle: extract_title(parse_document(html))
    assert_eq!(
        title_of(
            "<title>Site | Page</title>",
            "<h1>Only  Heading</h1><h2>Two</h2>"
        )
        .as_deref(),
        Some("Only Heading")
    );
}

#[test]
fn title_from_title_element_parts() {
    // oracle: extract_title(parse_document(html)) and examine_title_element(parse_document(html))
    for (title, expected) in [
        ("Some Article - Example.com", "Some Article"),
        ("Example.com - Fine Title", "Fine Title"),
        ("A.b - C.d", "A.b - C.d"),
        ("Plain Title", "Plain Title"),
    ] {
        assert_eq!(
            title_of(&format!("<title>{title}</title>"), "<p>x</p>").as_deref(),
            Some(expected),
            "{title}"
        );
    }
    let tree = document("<title>Some Article - Example.com</title>", "");
    assert_eq!(
        examine_title_element(&tree, tree.root(), &Call::default()).unwrap(),
        (
            "Some Article - Example.com".to_owned(),
            Some("Some Article".to_owned()),
            Some("Example.com".to_owned())
        )
    );
    let tree = document("<title>Plain Title</title>", "");
    assert_eq!(
        examine_title_element(&tree, tree.root(), &Call::default()).unwrap(),
        ("Plain Title".to_owned(), None, None)
    );
}

#[test]
fn title_falls_back_to_first_h2() {
    let head = "<title>x.y - z.w</title>";
    // oracle: extract_title(parse_document(html))
    assert_eq!(
        title_of(
            head,
            "<h1></h1><h1> </h1><h2>Second  Head</h2><h2>Other</h2>"
        )
        .as_deref(),
        Some("Second Head")
    );
    assert_eq!(title_of(head, "<h1></h1><h1> </h1>"), None);
    assert_eq!(title_of(head, "<h1></h1>"), None);
    assert_eq!(
        title_of(head, "<h1></h1><h1>Second H</h1>").as_deref(),
        Some("Second H")
    );
    assert_eq!(
        title_of("<title>Ti Tle</title>", "<h1>First H</h1><h1>Second H</h1>").as_deref(),
        Some("Ti Tle")
    );
}

#[test]
fn metainfo_length_bounds() {
    // oracle: extract_metainfo(parse_document(html), [XPath(".//p")]) with an 'é' and n-1 'a'
    for (length, expected) in [(2, false), (3, true), (199, true), (200, false)] {
        let text = format!("é{}", "a".repeat(length - 1));
        let tree = document("", &format!("<p>{text}</p>"));
        let found =
            extract_metainfo(&tree, tree.root(), &[paragraphs], 200, &Call::default()).unwrap();
        assert_eq!(found, expected.then_some(text), "length {length}");
    }
    // oracle: extract_metainfo(tree, [XPath(".//p")], len_limit=120) for 120 and 119 'a'
    for (length, expected) in [(120, false), (119, true)] {
        let text = "a".repeat(length);
        let tree = document("", &format!("<p>{text}</p>"));
        let found =
            extract_metainfo(&tree, tree.root(), &[paragraphs], 120, &Call::default()).unwrap();
        assert_eq!(
            found,
            expected.then_some(text),
            "limit 120, length {length}"
        );
    }
}

#[test]
fn metainfo_joins_the_text_pieces_with_spaces() {
    // oracle: extract_metainfo(parse_document("<p>ab<i></i>c</p>"), [XPath(".//p")])
    let tree = document("", "<p>ab<i></i>c</p>");
    assert_eq!(
        extract_metainfo(&tree, tree.root(), &[paragraphs], 200, &Call::default())
            .unwrap()
            .as_deref(),
        Some("ab c")
    );
}

fn short_bold(tree: &Tree, root: NodeId, call: &Call<'_>) -> Result<Vec<NodeId>, ExtractError> {
    collect_nodes(tree, root, call, |node| tree.tag(node) == "b")
}

thread_local! {
    // A selector is a fn pointer and cannot capture the test's token; each test thread has its own.
    static STOP_AFTER_SELECT: CancelToken = CancelToken::new();
}

/// Selects the paragraphs with the call still live, then cancels it. The stop lands after the
/// selection, so the only check that can see it is the one before the match is joined.
fn cancel_after_paragraphs(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<Vec<NodeId>, ExtractError> {
    let found = paragraphs(tree, root, call)?;
    STOP_AFTER_SELECT.with(CancelToken::cancel);
    Ok(found)
}

#[test]
fn metainfo_checks_the_call_before_each_match_is_joined() {
    // The first match is too short, so the loop moves on to the second expression; its match is
    // joined only after the call was cancelled.
    let tree = document("", "<b>a</b><p>valid text</p>");
    let token = STOP_AFTER_SELECT.with(|token| token.clone());
    let call = Call::default().cancel(&token);
    assert_eq!(
        extract_metainfo(
            &tree,
            tree.root(),
            &[short_bold, cancel_after_paragraphs],
            200,
            &call
        ),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn author_discards_comment_sections() {
    let tree = document(
        "",
        r#"<div class="comments"><span class="author">Troll Person</span></div>
        <time class="author">Time Author</time><p class="byline">By Real Author</p>"#,
    );
    let (before, size) = (tree.tostring(tree.root(), false, true), tree.len());
    // oracle: extract_author(tree); tostring(tree) is the same afterwards
    assert_eq!(
        extract_author(&tree, tree.root(), &Call::default())
            .unwrap()
            .as_deref(),
        Some("Real Author")
    );
    assert_eq!(tree.tostring(tree.root(), false, true), before);
    assert_eq!(tree.len(), size);

    let tree = document(
        "",
        r#"<div class="comments"><span class="author">Troll Person</span></div>
        <time class="author">Time Author</time>"#,
    );
    // oracle: extract_author(tree)
    assert_eq!(
        extract_author(&tree, tree.root(), &Call::default()).unwrap(),
        None
    );
}
