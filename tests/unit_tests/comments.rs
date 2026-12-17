use super::*;

/// `_formatted_comment_doc(comment)`: six article paragraphs and one comment in a comments section.
fn formatted_comment_doc(comment: &str) -> String {
    let article: String = (0..6)
        .map(|i| {
            format!(
                "<p>Article paragraph number {i} with plenty of text to be extracted properly by the main extractor here.</p>"
            )
        })
        .collect();
    format!(
        "<html><body><article>{article}</article><div id=\"comments\"><div class=\"comment\">{comment}</div></div></body></html>"
    )
}

/// The first `comments` element of an XML output, the element children of it, and the tree.
fn comment_blocks(output: &str) -> (Tree, Vec<NodeId>) {
    let tree = xml_tree(output);
    let comments = tree
        .children(tree.root())
        .find(|&child| tree.tag(child) == "comments")
        .expect("the output has a comments element");
    let blocks = tree.children(comments).collect();
    (tree, blocks)
}

// upstream: unit_tests.py::test_comments_keep_inline_formatting_in_paragraph
// D-1: upstream runs both `fast` values; only fast=True is ported.
// oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_comments_keep_inline_formatting_in_paragraph"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
#[test]
fn test_comments_keep_inline_formatting_in_paragraph() {
    let first = "I really love this post, thanks a lot for sharing it with everybody here.";
    let second = "Another reader also found this article useful and left a separate comment.";
    let document = formatted_comment_doc(&format!(
        "<p>I really  <b>love</b>   this post, <i>thanks</i>  a lot for sharing it with everybody here.</p><p>{second}</p>"
    ));
    for format in [
        ApiFormat::Txt,
        ApiFormat::Markdown,
        ApiFormat::Json,
        ApiFormat::Xml,
    ] {
        let kw = Kw::new().format(format).formatting(true).comments(true);
        let result = extract(&document, &kw).unwrap();
        if format == ApiFormat::Xml {
            let (tree, blocks) = comment_blocks(&result);
            assert_eq!(
                blocks.iter().map(|&b| tree.tag(b)).collect::<Vec<_>>(),
                ["p", "p"]
            );
            assert_eq!(tree.itertext(blocks[0]).collect::<String>(), first);
            assert_eq!(
                tree.children(blocks[0])
                    .map(|child| tree.get(child, "rend"))
                    .collect::<Vec<_>>(),
                [Some("#b"), Some("#i")]
            );
            assert_eq!(tree.node(blocks[1]).text.as_deref(), Some(second));
            continue;
        }
        let (result, expected) = if format == ApiFormat::Json {
            let parsed: serde_json::Value = serde_json::from_str(&result).unwrap();
            (parsed["comments"].as_str().unwrap().to_string(), first)
        } else {
            (
                result,
                "I really **love** this post, *thanks* a lot for sharing it with everybody here.",
            )
        };
        assert_eq!(result.matches(expected).count(), 1, "{format:?}: {result}");
        assert_eq!(result.matches(second).count(), 1, "{format:?}: {result}");
    }
}

// upstream: unit_tests.py::test_comments_preserve_nested_inline_text
// D-1: upstream runs `extract_with_metadata` with the default fast=False; the fast-mode result is the same.
// oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_comments_preserve_nested_inline_text"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
#[test]
fn test_comments_preserve_nested_inline_text() {
    let cases = [
        (
            "<p><b>Really <i>useful</i></b> article for everybody reading it today.</p>",
            "Really useful article for everybody reading it today.",
        ),
        (
            "<p>Hyper<b>link</b>ed words stay connected in this reader comment.</p>",
            "Hyperlinked words stay connected in this reader comment.",
        ),
        (
            "<p>  I really  <b>love</b>   this post, <i>thanks</i>  a lot for sharing it with everybody here.  </p>",
            "I really love this post, thanks a lot for sharing it with everybody here.",
        ),
    ];
    for (comment, expected) in cases {
        let kw = Kw::new().formatting(true).comments(true);
        let document = kw
            .options()
            .with_metadata(true)
            .build()
            .bare_extraction(
                &Input::text(&formatted_comment_doc(comment)),
                &Call::default(),
            )
            .unwrap();
        let tree = document.body_tree();
        let blocks: Vec<NodeId> = tree.children(document.comments_body()).collect();
        assert_eq!(
            blocks.iter().map(|&b| tree.tag(b)).collect::<Vec<_>>(),
            ["p"],
            "{comment}"
        );
        assert_eq!(
            tree.itertext(blocks[0]).collect::<String>(),
            expected,
            "{comment}"
        );
    }
}

// upstream: unit_tests.py::test_comments_without_formatting_still_preserve_text
// D-1: upstream runs with the default fast=False; the fast-mode result is the same.
// oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_comments_without_formatting_still_preserve_text"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
#[test]
fn test_comments_without_formatting_still_preserve_text() {
    let comment = "<p>I really <b>love</b> this post, <i>thanks</i> a lot for sharing it with everybody here.</p>";
    let result = extract(
        &formatted_comment_doc(comment),
        &Kw::new().formatting(false).comments(true),
    )
    .unwrap();
    assert_eq!(
        result
            .matches("I really love this post, thanks a lot for sharing it with everybody here.")
            .count(),
        1,
        "{result}"
    );
}

/// `_ARTICLE_PARAGRAPHS`.
fn article_paragraphs() -> String {
    (0..6)
        .map(|i| {
            format!(
                "<p>Article paragraph {i} carries the actual story with enough words to be kept as main text.</p>"
            )
        })
        .collect()
}

// upstream: unit_tests.py::test_div_text_comments_captured
// D-1: upstream runs `fast` False and True; only fast=True is ported.
// oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_div_text_comments_captured"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
#[test]
fn test_div_text_comments_captured() {
    // comments written straight into divs, with no p or list markup inside the comment
    let replies: String = (0..3)
        .map(|i| {
            format!(
                "<li class='Comments-Comment'><div class='Comments-CommentCore'>\
                 <div class='Comments-User'><span class='Comments-Username'>reader{i}</span>\
                 <span class='Comments-Date'>2 hours ago</span></div>\
                 <div>Reader reply {i} with an opinion about the story above, long enough to count as a comment.</div>\
                 </div></li>"
            )
        })
        .collect();
    let doc = format!(
        "<html><body><article><div class='entry-content'>{}</div>\
         <div id='comments' class='Comments'><div class='Comments-Title'>Comments</div>\
         <ul class='Comments-List'>{replies}</ul></div></article></body></html>",
        article_paragraphs()
    );
    let result = extract(&doc, &Kw::new().format(ApiFormat::Xml).comments(true)).unwrap();
    let (body, comments) = result.split_once("<comments").unwrap();
    assert_eq!(body.matches("Article paragraph").count(), 6, "{result}");
    assert!(!body.contains("Reader reply"), "{result}");
    assert_eq!(comments.matches("Reader reply").count(), 3, "{result}");
    assert!(!result.contains("reader0"), "{result}");
    assert!(!result.contains("2 hours ago"), "{result}");
    assert!(!comments.contains(">Comments<"), "{result}");

    let without = extract(&doc, &Kw::new().comments(false)).unwrap();
    assert!(without.contains("Article paragraph 5"), "{without}");
    assert!(!without.contains("Reader reply"), "{without}");
}
