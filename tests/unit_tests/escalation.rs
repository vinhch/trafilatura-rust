//! Upstream's recall-escalation tests that compare fast mode with the jusText candidate.

use super::*;

/// Long enough to clear the minimum extraction size.
// upstream: unit_tests.py::_ESCALATION_INTRO
fn escalation_intro() -> String {
    "Introductory paragraph with regular prose content that is moderately long and clearly \
     meaningful, providing enough text to exceed the minimum extraction size threshold used \
     by the extractor. "
        .repeat(2)
}

// upstream: unit_tests.py::test_recall_escalation_justext
#[test]
fn test_recall_escalation_justext() {
    // The recall escalation also tries justext, which reaches content the rule-based retry cannot:
    // 'sidebar'-classed divs are discarded by the main extractor and readability, but justext
    // classifies them on paragraph density alone and keeps them.
    let messages: Vec<String> = (0..8)
        .map(|i| {
            format!(
                "Message number {i} contains substantial discussion content with \
                 plenty of genuine words and enough length to be recognized as real text by a paragraph \
                 density classifier, not boilerplate at all today, said the author."
            )
        })
        .collect();
    let divs: String = messages
        .iter()
        .map(|message| format!("<div class='sidebar'>{message}</div>"))
        .collect();
    let intro = format!("<p>{}</p>", escalation_intro());
    let text = escalation_intro().trim().to_owned();
    let mut with_messages = vec![text.clone()];
    with_messages.extend(messages);
    for focus in [Focus::Balanced, Focus::Recall, Focus::Precision] {
        for intro_html in [intro.clone(), format!("<div id='content'>{intro}</div>")] {
            let doc = format!("<html><body>{intro_html}{divs}</body></html>");
            let result = extract(&doc, &Kw::new().fast(false).focus(focus));
            let expected = if focus == Focus::Precision {
                text.clone()
            } else {
                with_messages.join("\n")
            };
            assert_eq!(result, Some(expected), "{focus:?} {intro_html}");
        }
    }
}

// upstream: unit_tests.py::test_recall_escalation_rejected_justext
#[test]
fn test_recall_escalation_rejected_justext() {
    // Short menu entries are rejected. Upstream also counts the calls of the candidates; the
    // recall focus running no retry is pinned beside stage 4 (`src/extraction/tests/escalate.rs`).
    let menus: String = (0..200)
        .map(|i| format!("<div class='sidebar'>Menu entry number {i} of the page.</div>"))
        .collect();
    let doc = format!(
        "<html><body><div id='content'><p>{}</p></div>{menus}</body></html>",
        escalation_intro()
    );
    for fast in [false, true] {
        for focus in [Focus::Balanced, Focus::Recall, Focus::Precision] {
            let result = extract(&doc, &Kw::new().fast(fast).focus(focus));
            assert_eq!(
                result.as_deref(),
                Some(escalation_intro().trim()),
                "{fast} {focus:?}"
            );
        }
    }
}
