use crate::api::{Input, Options};
use crate::cancel::{CHECK_INTERVAL, Call, CheckTrip, assert_every_check_stops};
use crate::context::Ctx;
use crate::deduplication::DedupCache;
use crate::dom::{ParseLimits, Tree, dump, parse_document};
use crate::error::ExtractError;
use crate::external::{
    compare_extraction, justext_gate, justext_rescue, justext_wins, prefer_readability,
};
use crate::extraction::{Source, internal_extraction};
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

fn parsed(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).unwrap()
}

fn options(focus: Focus) -> Extractor {
    let mut options = Extractor::new(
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
    options.focus = focus;
    options.fast = false;
    options
}

#[test]
fn prefer_readability_length_rules() {
    // (len_text, len_algo, algo_text) -> preferred, on a body with a paragraph and no table
    let body_tree = parsed("<html><body><p>own text</p></body></html>");
    let body = body_tree.find(body_tree.root(), "body").unwrap();
    let prefers = |len_text, len_algo, algo_text: &str| {
        let algo = parsed(&format!("<div>{algo_text}</div>"));
        prefer_readability(
            &body_tree,
            body,
            &algo,
            algo.root(),
            len_text,
            len_algo,
            &options(Focus::Balanced),
        )
    };
    assert!(!prefers(100, 0, ""));
    assert!(!prefers(100, 100, "a"));
    assert!(!prefers(201, 100, "a"));
    assert!(prefers(0, 10, "a"));
    assert!(prefers(10, 21, "a"));
    assert!(!prefers(10, 21, "{"));
}

/// Whether jusText replaces a body of `len_text` characters by a candidate of `len_jt`, with the
/// default `min_extracted_size` of 250.
fn overrides(body_html: &str, len_text: usize, len_jt: usize) -> bool {
    let tree = parsed(&format!("<html>{body_html}</html>"));
    let body = tree.find(tree.root(), "body").unwrap();
    justext_gate(&tree, body, len_text, 250)
        .is_some_and(|unclean| justext_wins(len_text, len_jt, unclean, false))
}

// upstream: unit_tests.py::test_compare_extraction_justext_override
#[test]
fn test_compare_extraction_justext_override() {
    // upstream patches the jusText candidate and gives the own text; here the two lengths are the
    // inputs of the accept rule
    for (unclean, own_len, jt_len, expect_jt) in [
        (true, 350, 100, false),
        (true, 250, 100, true),
        (false, 150, 149, false),
        (false, 150, 300, true),
    ] {
        let body = if unclean {
            "<body><p>text</p><aside>x</aside></body>"
        } else {
            "<body><p>text</p></body>"
        };
        assert_eq!(
            overrides(body, own_len, jt_len),
            expect_jt,
            "{own_len} {jt_len}"
        );
    }
}

#[test]
fn justext_override_needs_an_unclean_or_short_body() {
    // a clean body of at least `min_extracted_size` never runs jusText, however long the candidate
    assert!(!overrides("<body><p>text</p></body>", 250, 10_000));
    assert!(overrides("<body><p>text</p></body>", 249, 250));
    // an unclean body keeps its images unless jusText adds text
    assert!(!justext_wins(300, 200, true, true));
    assert!(justext_wins(300, 301, true, true));
}

/// `compare_extraction` on the tree of `page` with an empty own body.
fn compared(page: &str, focus: Focus, call: &Call<'_>) -> Result<String, ExtractError> {
    let mut tree = parsed(page);
    let root = tree.root();
    let body = tree.new_element("body");
    let options = options(focus);
    let ctx = Ctx::new(std::borrow::Cow::Borrowed(&options), call);
    compare_extraction(
        &mut tree,
        root,
        body,
        String::new(),
        &ctx,
        None,
        &ParseLimits::default(),
    )
    .map(|(_, text)| text)
}

const FOX: &str = "The quick brown fox jumps over the lazy dog, and then rests for a while.";

#[test]
fn compare_extraction_precision_prunes_the_readability_input() {
    // oracle: compare_extraction(html.fromstring(page), Element("body"), "", options)
    let page = format!(
        "<html><body><div id=\"content\">{}</div><div class=\"related-posts\">{}</div></body></html>",
        format!("<p>{FOX}</p>").repeat(6),
        format!("<p>Related: {FOX}</p>").repeat(12),
    );
    for (focus, len, related) in [(Focus::Balanced, 1421, 12), (Focus::Precision, 437, 0)] {
        let text = compared(&page, focus, &Call::default()).unwrap();
        assert_eq!(text.chars().count(), len, "{focus:?}");
        assert_eq!(text.matches("Related").count(), related, "{focus:?}");
    }
}

/// A page whose `article` the main extractor takes and whose `story` block only readability
/// reaches, with markup characters and a control character in the attributes of the latter.
fn story_page() -> String {
    let own: String = (0..4).map(|i| format!("<p>Own {i}. {FOX}</p>")).collect();
    let story: String = (0..8)
        .map(|i| {
            format!(
                "<p>{i}. {FOX} {FOX} <a href=\"/x?a=1&amp;b=&lt;2&quot;\u{1}\" title=\"t&amp;&lt;&quot;\">link {i}</a> &amp; &lt;tag&gt;</p>"
            )
        })
        .collect();
    format!("<html><body><article>{own}</article><div class=\"story\">{story}</div></body></html>")
}

#[test]
fn readability_winner_survives_reparse_of_escaped_attributes() {
    // oracle: extract(page, include_links=True)
    let own: Vec<String> = (0..4).map(|i| format!("Own {i}. {FOX}")).collect();
    let story: Vec<String> = (0..8)
        .map(|i| format!("{i}. {FOX} {FOX} [link {i}](</x?a=1&b=\\<2\">) & <tag>"))
        .collect();
    let text = Options::new()
        .fast(false)
        .links(true)
        .build()
        .extract(&Input::text(&story_page()), &Call::default())
        .unwrap();
    assert_eq!(text, format!("{}\n{}", own.join("\n"), story.join("\n")));
}

#[test]
fn slow_mode_caller_tree_matches_string_input() {
    let page = story_page();
    let tree = parsed(&page);
    let before = dump(&tree);
    let options = options(Focus::Balanced);
    let call = Call::default();
    let ctx = Ctx::new(std::borrow::Cow::Borrowed(&options), &call);
    let limits = ParseLimits::default();
    let from = |source: Source<'_>| {
        internal_extraction(source, None, &ctx, &limits)
            .unwrap()
            .text
            .unwrap()
    };
    let from_tree = from(Source::Tree(&tree, tree.root()));
    let from_text = from(Source::Input(crate::utils::HtmlInput::Str(&page)));
    assert_eq!(from_tree, from_text);
    assert!(from_tree.contains("7. "));
    assert_eq!(dump(&tree), before);
}

#[test]
fn slow_mode_page_without_body_keeps_own_result() {
    // oracle: extract(page) for each; readability fails on the second, whose root it removes
    let extract = |page: &str| {
        Options::new()
            .fast(false)
            .build()
            .extract(&Input::text(page), &Call::default())
    };
    for class in ["", " class=\"comment\""] {
        let page = format!("<div{class}><p>{FOX}</p><p>{FOX}</p></div>");
        assert_eq!(extract(&page).unwrap(), FOX, "{class}");
    }
    let frameset =
        format!("<html><frameset><noframes><div><p>{FOX}</p></div></noframes></frameset></html>");
    assert!(extract(&frameset).is_err());
}

#[test]
fn slow_mode_dedup_counts_each_text_once() {
    // oracle: four extract(page, deduplicate=True) calls in one process: 1631 characters, then None
    let cache = DedupCache::new(4096).unwrap();
    let extractor = Options::new().fast(false).build();
    let page = story_page();
    for call_number in 0..4 {
        let result = extractor.extract(&Input::text(&page), &Call::default().dedup(&cache));
        if call_number < 3 {
            assert_eq!(result.unwrap().chars().count(), 1631, "call {call_number}");
        } else {
            assert!(result.is_err(), "call {call_number}");
        }
    }
}

#[test]
fn slow_mode_stops_when_cancelled() {
    // readability, the reparse and jusText all run: the own body is empty
    let page = format!(
        "<html><body><div id=\"content\">{}</div><aside>{FOX}</aside></body></html>",
        format!("<p>{FOX}</p>").repeat(2)
    );
    let checks = assert_every_check_stops(|call| compared(&page, Focus::Balanced, call));
    assert!(checks > 10, "{checks}");
}

#[test]
fn prefer_readability_structure_and_recall_rules() {
    // oracle: _prefer_readability(body, algo, algo_text, len_text, len_algo, options) with
    // min_extracted_size 250; `head` is appended, as the HTML parser drops it
    const TABLE: &str = "<table><row><cell>x</cell></row></table>";
    let one_table = format!("<p>t</p>{TABLE}");
    let two_tables = format!("<p>t</p>{TABLE}{TABLE}");
    let (text, no_p) = ("<p>t</p>", "<div>t</div>");
    let (plain, h2) = ("<div>a</div>", "<div><h2>a</h2></div>");
    let (balanced, recall) = (Focus::Balanced, Focus::Recall);
    for (focus, body, has_head, algo, len_text, len_algo, expected) in [
        // own extraction structurally deficient
        (balanced, text, false, plain, 400, 600, false),
        (balanced, no_p, false, plain, 400, 600, true),
        (balanced, "<p></p>", false, plain, 400, 600, true),
        (balanced, two_tables.as_str(), false, plain, 400, 600, true),
        (balanced, one_table.as_str(), false, plain, 400, 600, false),
        (balanced, no_p, false, plain, 400, 500, false),
        (balanced, no_p, false, plain, 400, 501, true),
        // recall: substantially longer
        (recall, text, true, plain, 100, 151, true),
        (recall, text, true, plain, 100, 150, false),
        (recall, text, true, "<div>{</div>", 100, 151, false),
        (balanced, text, true, plain, 100, 151, false),
        // recall: a headed article
        (recall, text, false, h2, 100, 101, true),
        (recall, text, false, "<div><h3>a</h3></div>", 100, 101, true),
        (recall, text, false, "<div><h4>a</h4></div>", 100, 101, true),
        (
            recall,
            text,
            false,
            "<div><h5>a</h5></div>",
            100,
            101,
            false,
        ),
        (recall, text, true, h2, 100, 101, false),
        (recall, text, false, h2, 100, 99, false),
        (balanced, text, false, h2, 100, 101, false),
    ] {
        let mut body_tree = parsed(&format!("<html><body>{body}</body></html>"));
        let body_node = body_tree.find(body_tree.root(), "body").unwrap();
        if has_head {
            let head = body_tree.new_element("head");
            body_tree.append(body_node, head);
        }
        let algo_tree = parsed(&format!("<html><body>{algo}</body></html>"));
        let preferred = prefer_readability(
            &body_tree,
            body_node,
            &algo_tree,
            algo_tree.root(),
            len_text,
            len_algo,
            &options(focus),
        );
        assert_eq!(
            preferred, expected,
            "{focus:?} {body} {has_head} {algo} {len_text} {len_algo}"
        );
    }
}

#[test]
fn recall_keeps_an_own_text_over_ten_times_the_minimum() {
    // oracle: compare_extraction on both lengths, recall focus; readability finds 5839 characters
    let page = format!(
        "<html><body><div id=\"content\">{}</div></body></html>",
        format!("<p>{FOX}</p>").repeat(80)
    );
    for (own_len, expected_len) in [(2500, 5839), (2501, 2501)] {
        let call = Call::default();
        let mut tree = parsed(&page);
        let root = tree.root();
        let body = tree.new_element("body");
        let options = options(Focus::Recall);
        let ctx = Ctx::new(std::borrow::Cow::Borrowed(&options), &call);
        let (_, text) = compare_extraction(
            &mut tree,
            root,
            body,
            "a".repeat(own_len),
            &ctx,
            None,
            &ParseLimits::default(),
        )
        .unwrap();
        assert_eq!(text.chars().count(), expected_len, "{own_len}");
    }
}
