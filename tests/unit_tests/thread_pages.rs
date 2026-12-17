use super::*;
use xml_output::oracle_value;

/// `_ESCALATION_INTRO`: long enough to clear the minimum extraction size.
fn escalation_intro() -> String {
    format!(
        "<p>{}</p>",
        "Introductory paragraph with regular prose content that is moderately long and clearly \
         meaningful, providing enough text to exceed the minimum extraction size threshold used \
         by the extractor. "
            .repeat(2)
    )
}

/// `_LONG_OP`: an opening post longer than the escalation length gate.
fn long_opening_post() -> String {
    (0..16)
        .map(|i| {
            format!(
                "<p>Opening post paragraph {i} lays out the question in full detail, with context, \
                 history and several worked examples that make the thread starter alone longer than \
                 the escalation length gate, so no rescue pass can be relied upon for the replies.</p>"
            )
        })
        .collect()
}

/// `_thread_doc` with `jsonld=_DFP_JSONLD`, `wrap=True` and `p` replies: an article intro plus 8
/// replies in a comments-classed container.
fn forum_thread_doc(intro: &str) -> String {
    let replies: String = (0..8)
        .map(|i| {
            format!(
                "<p class='comment-body'>Reply number {i} contains substantial discussion \
                 content with plenty of genuine words and enough length to be recognized as real text \
                 by a paragraph density classifier, not boilerplate at all today, said the \
                 commenter.</p>"
            )
        })
        .collect();
    let jsonld = concat!(
        r#"<script type="application/ld+json">{"@context":"https://schema.org","#,
        r#""@type":"DiscussionForumPosting","headline":"Test thread"}</script>"#
    );
    format!(
        "<html><head>{jsonld}</head><body><article>{intro}</article><div id='comments' class='comments-area'>{replies}</div></body></html>"
    )
}

// upstream: unit_tests.py::test_thread_page_reply_count
#[test]
fn test_thread_page_reply_count() {
    // Only the four ids whose replies are `p` elements; the six ids that depend on the div comment
    // retag of `extract_comments` (`77c715b`) are ported with 21e. D-1: upstream runs the ids
    // without `fast` with `fast=False`; fast mode passes every id too.
    // oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_thread_page_reply_count"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
    assert!(
        oracle_value("test_thread_page_reply_count")
            .lines()
            .all(|line| line.starts_with("PASS "))
    );
    let intro = escalation_intro();
    let long_op = long_opening_post();
    let cases = [
        ("dfp_captured_as_comments", &intro, Focus::Balanced),
        ("dfp_long_opening_post", &long_op, Focus::Balanced),
        ("dfp_precision", &intro, Focus::Precision),
        ("dfp_fast", &intro, Focus::Balanced),
    ];
    for (id, page_intro, focus) in cases {
        let kw = Kw::new().format(ApiFormat::Xml).comments(true).focus(focus);
        let result = extract(&forum_thread_doc(page_intro), &kw).unwrap_or_default();
        let (body, comments) = result.split_once("<comments").unwrap_or((&result, ""));
        let first = if page_intro == &long_op {
            "Opening post paragraph"
        } else {
            "Introductory paragraph"
        };
        assert!(body.contains(first), "{id}: {result}");
        assert_eq!(body.matches("Reply number").count(), 8, "{id}: {result}");
        assert_eq!(
            comments.matches("Reply number").count(),
            0,
            "{id}: {result}"
        );
    }
}
