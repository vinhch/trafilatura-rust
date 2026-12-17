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

/// One id of `test_thread_page_reply_count`: the `_thread_doc` arguments, the options and `replies`.
struct ThreadPage {
    id: &'static str,
    jsonld: bool,
    reply_tag: &'static str,
    long_intro: bool,
    wrap: bool,
    focus: Focus,
    replies: usize,
}

/// `_thread_doc`: an article intro plus 8 replies in a comments-classed container.
fn thread_doc(page: &ThreadPage, intro: &str) -> String {
    // `_DFP_JSONLD`
    let jsonld = if page.jsonld {
        concat!(
            r#"<script type="application/ld+json">{"@context":"https://schema.org","#,
            r#""@type":"DiscussionForumPosting","headline":"Test thread"}</script>"#
        )
    } else {
        ""
    };
    let tag = page.reply_tag;
    let replies: String = (0..8)
        .map(|i| {
            format!(
                "<{tag} class='comment-body'>Reply number {i} contains substantial discussion \
                 content with plenty of genuine words and enough length to be recognized as real text \
                 by a paragraph density classifier, not boilerplate at all today, said the \
                 commenter.</{tag}>"
            )
        })
        .collect();
    let article = if page.wrap {
        format!("<article>{intro}</article>")
    } else {
        format!("<div>{intro}</div>")
    };
    format!(
        "<html><head>{jsonld}</head><body>{article}<div id='comments' class='comments-area'>{replies}</div></body></html>"
    )
}

// upstream: unit_tests.py::test_thread_page_reply_count
#[test]
fn test_thread_page_reply_count() {
    // D-1: upstream runs the ids without `fast` with `fast=False`; fast mode passes every id too.
    // oracle: scripts/oracle.sh 'from parity.oracle_fast_unit import run; print(run("test_thread_page_reply_count"))' -> recorded in `tests/unit_tests/oracle_fast_cases.rs`
    assert!(
        oracle_value("test_thread_page_reply_count")
            .lines()
            .all(|line| line.starts_with("PASS "))
    );
    let base = ThreadPage {
        id: "",
        jsonld: false,
        reply_tag: "div",
        long_intro: false,
        wrap: true,
        focus: Focus::Balanced,
        replies: 0,
    };
    let forum = ThreadPage {
        jsonld: true,
        replies: 8,
        ..base
    };
    let pages = [
        ThreadPage {
            id: "blog_excludes_comments",
            ..base
        },
        ThreadPage {
            id: "blog_excludes_comments_fast",
            ..base
        },
        ThreadPage {
            id: "forum_keeps_posts",
            ..forum
        },
        ThreadPage {
            id: "blog_comment_leak",
            wrap: false,
            ..base
        },
        ThreadPage {
            id: "blog_comment_leak_fast",
            wrap: false,
            ..base
        },
        ThreadPage {
            id: "dfp_captured_as_comments",
            reply_tag: "p",
            ..forum
        },
        ThreadPage {
            id: "dfp_capture_missed",
            ..forum
        },
        ThreadPage {
            id: "dfp_long_opening_post",
            reply_tag: "p",
            long_intro: true,
            ..forum
        },
        ThreadPage {
            id: "dfp_precision",
            reply_tag: "p",
            focus: Focus::Precision,
            ..forum
        },
        ThreadPage {
            id: "dfp_fast",
            reply_tag: "p",
            ..forum
        },
    ];
    let intro = escalation_intro();
    let long_op = long_opening_post();
    for page in pages {
        let page_intro = if page.long_intro { &long_op } else { &intro };
        let kw = Kw::new()
            .format(ApiFormat::Xml)
            .comments(true)
            .focus(page.focus);
        let id = page.id;
        let result = extract(&thread_doc(&page, page_intro), &kw)
            .unwrap_or_else(|| panic!("{id}: rejected"));
        let (body, comments) = result.split_once("<comments").unwrap_or((&result, ""));
        let first = if page.long_intro {
            "Opening post paragraph"
        } else {
            "Introductory paragraph"
        };
        assert!(body.contains(first), "{id}: {result}");
        assert_eq!(
            body.matches("Reply number").count(),
            page.replies,
            "{id}: {result}"
        );
        assert_eq!(
            comments.matches("Reply number").count(),
            8 - page.replies,
            "{id}: {result}"
        );
    }
}
