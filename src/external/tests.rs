use crate::api::{Input, Options};
use crate::cancel::{CHECK_INTERVAL, Call, CheckTrip};
use crate::context::Ctx;
use crate::dom::{ParseLimits, parse_document};
use crate::external::justext_rescue;
use crate::settings::{Config, Extractor, Focus, Format};

const SENTENCE: &str =
    "Introductory paragraph with regular prose content that is moderately long. ";

/// An introduction of 299 characters, one `sidebar` block of `message_len` characters (which the
/// main extractor discards and jusText keeps) and a link menu that makes the page large.
fn page(message_len: usize) -> (String, String, String) {
    let intro = SENTENCE.repeat(4).trim_end().to_owned();
    assert_eq!(intro.len(), 299);
    let message = format!(
        "{}z",
        "abcdefghi ".repeat(40).get(..message_len - 1).unwrap_or("")
    );
    let menu: String = (0..200)
        .map(|i| {
            format!("<div class='sidebar'><a href='#'>Menu entry number {i} of the page.</a></div>")
        })
        .collect();
    let doc = format!(
        "<html><body><div id='content'><p>{intro}</p></div><div class='sidebar'>{message}</div>{menu}</body></html>"
    );
    (doc, intro, message)
}

fn extract(doc: &str, focus: Focus, fast: bool) -> String {
    Options::new()
        .focus(focus)
        .fast(fast)
        .build()
        .extract(&Input::text(doc), &Call::default())
        .unwrap()
}

#[test]
fn rescue_accepts_only_above_twice_the_current_text() {
    // oracle: extract(doc, fast=False) on both pages; the candidate is the introduction, a space
    // and the message, so 299 characters give exactly twice the current length
    for focus in [Focus::Balanced, Focus::Recall] {
        let (doc, intro, _) = page(298);
        assert_eq!(extract(&doc, focus, false), intro);
        let (doc, intro, message) = page(299);
        assert_eq!(extract(&doc, focus, false), format!("{intro}\n{message}"));
    }
}

#[test]
fn rescue_runs_in_recall_focus_without_a_retry() {
    // oracle: extract(doc, fast=False, favor_recall=True); fast mode does not escalate in recall
    // focus, and precision never does
    let (doc, intro, message) = page(299);
    assert_eq!(
        extract(&doc, Focus::Recall, false),
        format!("{intro}\n{message}")
    );
    assert_eq!(extract(&doc, Focus::Precision, false), intro);
}

#[test]
fn fast_true_skips_the_rescue() {
    // oracle: extract(doc, fast=True) in each focus
    let (doc, intro, _) = page(299);
    for focus in [Focus::Balanced, Focus::Recall] {
        assert_eq!(extract(&doc, focus, true), intro);
    }
}

#[test]
fn rescue_checks_the_call_over_code_blocks() {
    // code blocks skip tidy_spacing, so only the block loop of `justext_body` itself checks there
    let blocks = 4 * CHECK_INTERVAL;
    let pre = format!("<pre>{}</pre>", SENTENCE.repeat(3));
    let page = format!("<html><body>{}</body></html>", pre.repeat(blocks));
    let tree = parse_document(&page, &ParseLimits::default(), &Call::default()).unwrap();
    let options = Extractor::new(
        Config::default(),
        Format::Txt,
        false,
        false,
        None,
        false,
        false,
        Default::default(),
        Default::default(),
    );
    let trip = CheckTrip::counting();
    let call = Call::default().trip(&trip);
    let ctx = Ctx::new(std::borrow::Cow::Borrowed(&options), &call);
    let candidate = justext_rescue(&tree, tree.root(), &ctx, None, None).unwrap();
    assert_eq!(candidate.tree.children(candidate.body).count(), blocks);
    assert_eq!(trip.checks(), 64);
}
