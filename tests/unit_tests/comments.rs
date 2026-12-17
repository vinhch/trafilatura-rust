use super::*;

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
