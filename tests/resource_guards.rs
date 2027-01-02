#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Guards for the resource changes that swap an expression for a cheaper one with the same value.
//! The corpus half runs on the fixtures and returns early without them. The synthetic half checks the
//! page builders at small sizes; the tests that build pages up to the 64 MiB input cap are `#[ignore]`d
//! and run by hand with `--include-ignored`. Everything here needs `--features __internals`.

#[allow(dead_code)]
mod measure;

use std::borrow::Cow;
use std::collections::{BTreeSet, HashSet};
use std::time::{Duration, Instant};

use charset_norm::codecs::Errors;
use trafilatura_rust::__internals::{
    Below, Config, Ctx, Extractor, Format, HtmlInput, Measures, NodeId, ParseLimits, Tree,
    char_len, delete_element, load_html, prune_unwanted_sections, remove_unlikely_candidates,
    summary, transform_misused_divs_into_paragraphs, trim,
};
use trafilatura_rust::{Call, Input, Options, Parser};

/// Whether `PARITY_REQUIRE_FIXTURES` is set and non-empty, as `common::require_fixtures` reads it.
/// Not imported from `common`: `measure` already loads that module, and a second `mod` is refused.
fn require_fixtures() -> bool {
    std::env::var_os("PARITY_REQUIRE_FIXTURES").is_some_and(|value| !value.is_empty())
}

/// Asserts that `char_len` of every node of `tree` equals the character count of its
/// `text_content`, the expression `html_processing.rs` used before `char_len`. Returns the number
/// of nodes checked, so a caller can tell a vacuous run from a passing one.
fn assert_char_len_matches_text_content(tree: &Tree, page: &str) -> usize {
    let mut checked = 0;
    for node in tree.iter(tree.root(), &[]) {
        assert_eq!(
            char_len(tree, node),
            tree.text_content(node).chars().count(),
            "{page}: node {node:?}"
        );
        checked += 1;
    }
    checked
}

#[test]
fn char_len_equals_text_content_chars_on_corpus_pages() {
    let Some(pages) = measure::corpus() else {
        assert!(
            !require_fixtures(),
            "PARITY_REQUIRE_FIXTURES is set but the fixtures or the upstream checkout are missing"
        );
        eprintln!("resource_guards: fixtures or the upstream checkout are missing; skipped");
        return;
    };
    let mut pages_checked = 0;
    let mut nodes_checked = 0;
    for page in &pages {
        let bytes = std::fs::read(&page.path).unwrap();
        // A page that fails to load gives no tree and no count; the corpus run reports those.
        if let Ok(tree) = measure::load(&bytes) {
            nodes_checked += assert_char_len_matches_text_content(&tree, &page.source);
            pages_checked += 1;
        }
    }
    assert!(pages_checked > 0, "no corpus page loaded");
    eprintln!("resource_guards: {pages_checked} corpus pages, {nodes_checked} nodes checked");
}

#[test]
#[ignore = "builds the synthetic pages, the largest 64 MiB; run with --include-ignored"]
fn char_len_equals_text_content_chars_on_synthetic_pages() {
    // The synthetic pages probe the limits, so the parse limits are lifted here: the guard checks
    // the counts on the tree a page builds, not whether the page is accepted.
    let limits = ParseLimits {
        max_nodes: None,
        max_input_bytes: None,
        ..ParseLimits::default()
    };
    let mut nodes_checked = 0;
    for page in measure::synthetic() {
        let tree = load_html(
            HtmlInput::Bytes(&page.input),
            usize::MAX,
            &limits,
            &Call::default(),
        )
        .unwrap();
        nodes_checked += assert_char_len_matches_text_content(&tree, page.name);
    }
    assert!(nodes_checked > 0, "no synthetic node was checked");
    eprintln!("resource_guards: synthetic pages, {nodes_checked} nodes checked");
}

const MIB: usize = 1 << 20;

#[test]
fn every_synthetic_page_has_a_unique_name() {
    let names: Vec<&str> = measure::synthetic_names().collect();
    let unique: BTreeSet<&str> = names.iter().copied().collect();
    assert_eq!(names.len(), unique.len(), "{names:?}");
}

#[test]
fn synthetic_named_builds_the_page_it_is_listed_under() {
    let page = measure::synthetic_named("node_limit").unwrap();
    assert_eq!(page.name, "node_limit");
    assert!(measure::synthetic_named("no_such_page").is_none());
}

#[test]
fn input_cap_matches_the_default_parse_limit() {
    assert_eq!(
        ParseLimits::default().max_input_bytes,
        Some(measure::INPUT_CAP)
    );
}

#[test]
fn dense_json_page_runs_loads() {
    // {"articleBody": DENSE_SENTINEL, "x": [1,1,...]}: "articleBody" is a JSON_HOOKS key, so `loads`
    // runs; 1 MiB is enough for the property and keeps the test cheap on every run
    for metadata in [false, true] {
        let page = measure::dense_json_page(MIB, metadata);
        let output = page.extract().unwrap();
        assert!(
            output.contains(measure::DENSE_SENTINEL),
            "metadata {metadata}"
        );
    }
}

#[test]
fn markup_json_ld_page_reaches_render_text() {
    let page = measure::markup_json_ld_page(2);
    assert!(page.extract().unwrap().contains(measure::MARKUP_SENTINEL));
}

#[test]
fn deep_list_page_indents_the_innermost_items() {
    let page = measure::deep_list_page("deep_list", 3);
    let output = page.extract().unwrap();
    let indent = " ".repeat(2 * (measure::DEEP_LIST_DEPTH - 1));
    assert!(output.contains(&format!("{indent}- w2x")), "{output:.200}");
}

#[test]
fn byte_run_pages_have_their_expected_outcome() {
    for name in measure::byte_run_names() {
        let page = measure::byte_run_page(name, 100_000);
        assert_eq!(page.input.len(), 100_000, "{name}");
        assert_eq!(
            measure::outcome(&page.extract()),
            page.expect.outcome(),
            "{name}"
        );
    }
}

/// The adapter's own limits and the byte-run pages under the other parser (`memory_guards.rs`
/// holds its heap bounds).
#[cfg(feature = "rusty_xml")]
#[test]
fn rusty_xml_byte_run_and_node_limit_pages_have_their_expected_outcome() {
    let byte_runs = measure::byte_run_names().map(|name| measure::byte_run_page(name, 100_000));
    let node_limit = measure::synthetic_named("node_limit").unwrap();
    for page in byte_runs.chain([node_limit]) {
        assert_eq!(
            measure::outcome(&page.extract_with(Parser::RustyXml)),
            page.expect.outcome(),
            "{}",
            page.name
        );
    }
}

#[test]
fn legacy_single_byte_page_decodes_to_text() {
    let page = measure::synthetic_named("legacy_single_byte").unwrap();
    assert!(std::str::from_utf8(&page.input).is_err());
    assert!(
        page.extract()
            .unwrap()
            .contains("la raison ne connaît point, déjà dit à l'été.")
    );
}

/// The head and tail sample `detect_encoding_with` judges first (`src/utils.rs`): the first and the last
/// 5,000 bytes of an input of 10,000 bytes or more.
fn sample_as_detect_encoding_takes(bytes: &[u8]) -> Vec<u8> {
    [&bytes[..5000], &bytes[bytes.len() - 5000..]].concat()
}

/// The multi-byte codecs charset-norm tries (`utf_16`, `utf_32` and `utf_7` only with a BOM, which the
/// page has none of) that strictly decode all of `bytes`.
fn candidates_decoding_whole_payload(bytes: &[u8]) -> Vec<&'static str> {
    charset_norm::encoding::supported_encodings()
        .iter()
        .copied()
        .filter(|name| !matches!(*name, "utf_16" | "utf_32" | "utf_7"))
        .filter(|name| charset_norm::encoding::is_multi_byte_encoding(name))
        .filter(|name| charset_norm::codecs::decode(bytes, name, Errors::Strict).is_ok())
        .collect()
}

#[test]
#[ignore = "12 MiB strict decodes; run by task 1 step 4 and the measure runs"]
fn non_utf8_detect_page_takes_whole_input_detection() {
    // 12 MiB: above charset-norm's TOO_BIG_SEQUENCE (10,000,000); the property does not depend on size
    let bytes = measure::non_utf8_detect_bytes(12 * MIB);
    assert!(std::str::from_utf8(&bytes).is_err());
    let sampled = charset_norm::from_bytes(&sample_as_detect_encoding_takes(&bytes));
    eprintln!(
        "sample from_bytes: {:?}",
        sampled.iter().map(|m| m.encoding()).collect::<Vec<_>>()
    );
    assert!(sampled.is_empty());
    let whole = candidates_decoding_whole_payload(&bytes);
    let found = charset_norm::from_bytes(&bytes);
    eprintln!(
        "whole-input from_bytes: {:?}",
        found.iter().map(|m| m.encoding()).collect::<Vec<_>>()
    );
    eprintln!("whole-payload strict decodes: {whole:?}");
    assert!(whole.len() >= 2, "{whole:?}");
    // not a binary file (D-12): no magic number starts it, and `html` is in its first 200 bytes
    assert!(bytes.starts_with(b"<html>"));
    assert!(bytes.len() <= measure::INPUT_CAP);
}

#[test]
#[ignore = "timing helper; run in release with --nocapture and read the printed time"]
fn charset_norm_call_time_at_the_input_cap() {
    let bytes = measure::non_utf8_detect_bytes(measure::CAP_BYTES);
    let start = std::time::Instant::now();
    let found = charset_norm::from_bytes(&bytes);
    let elapsed = start.elapsed();
    eprintln!(
        "charset_norm::from_bytes on {} bytes: {elapsed:?}, matches {:?}",
        bytes.len(),
        found.iter().map(|m| m.encoding()).collect::<Vec<_>>()
    );
}

/// `extract` in slow mode over `body`, failing past the hang-guard bound of `AGENTS.md`.
fn assert_slow_mode_is_linear(name: &str, body: &str) {
    let page = format!("<html><body>{body}</body></html>");
    let extractor = Options::new().fast(false).max_nodes(None).build();
    let start = Instant::now();
    let result = extractor.extract(&Input::text(&page), &Call::default());
    let elapsed = start.elapsed();
    eprintln!(
        "resource_guards: {name}: {elapsed:?}, ok={}",
        result.is_ok()
    );
    assert!(result.is_ok(), "{name}: {result:?}");
    assert!(elapsed < Duration::from_secs(10), "{name}: {elapsed:?}");
}

// Every block and candidate sums the text of every link below it: walking each link's subtree per
// query is cubic in the nesting depth. Only `summary`, which the cache serves, is timed.
#[test]
fn slow_mode_nested_links_are_linear() {
    let paragraph = "word ".repeat(4_000);
    let links = format!("<a href=\"x\"><div><p>{paragraph}</p>").repeat(120);
    let page = format!("<html><body>{links}</body></html>");
    let call = Call::default();
    let mut tree = load_html(
        HtmlInput::Bytes(page.as_bytes()),
        usize::MAX,
        &ParseLimits::default(),
        &call,
    )
    .unwrap();
    let root = tree.root();
    let start = Instant::now();
    let result = summary(&mut tree, root, None, &call);
    let elapsed = start.elapsed();
    eprintln!("resource_guards: nested_links: {elapsed:?}");
    assert!(result.is_ok(), "{result:?}");
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

// Every nested block runs the link density test over all the links below it: rebuilding each link's
// text per test costs the depth squared times the text.
#[test]
fn nested_link_density_tests_are_linear() {
    let paragraph = format!("<p>{}</p>", "word ".repeat(200));
    let page = format!(
        "<html><body>{}{}</body></html>",
        "<a href=\"x\"><div>".repeat(120),
        paragraph.repeat(1_200)
    );
    let extractor = Options::new().build();
    let start = Instant::now();
    let result = extractor.extract(&Input::text(&page), &Call::default());
    let elapsed = start.elapsed();
    eprintln!("resource_guards: nested_link_density: {elapsed:?}");
    assert!(result.is_ok(), "{result:?}");
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

// The table pass tests every enclosing table over the same nested links: a length memo that does not
// outlive one table walks each link once per table.
#[test]
fn nested_table_link_density_tests_are_linear() {
    let page = format!(
        "<html><body>{}{}{}</body></html>",
        "<table><tr><td>".repeat(50),
        "<ref>".repeat(90),
        "word ".repeat(600_000)
    );
    let call = Call::default();
    let mut tree = load_html(
        HtmlInput::Bytes(page.as_bytes()),
        usize::MAX,
        &ParseLimits::default(),
        &call,
    )
    .unwrap();
    let root = tree.root();
    let options = Extractor::new(
        Config::default(),
        Format::Txt,
        false,
        false,
        None,
        false,
        false,
        HashSet::new(),
        HashSet::new(),
    );
    let ctx = Ctx::new(Cow::Borrowed(&options), &call);
    let start = Instant::now();
    prune_unwanted_sections(&mut tree, root, &["table"], &ctx, true).unwrap();
    let elapsed = start.elapsed();
    eprintln!("resource_guards: nested_table_link_density: {elapsed:?}");
    // every table is link-dense: the pass ran its test on each
    assert!(tree.find(root, "table").is_none());
    assert!(elapsed < Duration::from_secs(10), "{elapsed:?}");
}

// An image-only div has no text, so the conditional clean reads its nearest non-empty sibling.
#[test]
fn slow_mode_empty_sibling_runs_are_linear() {
    let text = format!("<p>{}</p>", "Some words, and more of them. ".repeat(20));
    let run = "<div><img src=\"a.jpg\"></div>".repeat(40_000);
    let body = format!("<div id=\"content\">{text}{text}{run}{text}</div>");
    assert_slow_mode_is_linear("empty_sibling_runs", &body);
}

// A dropped element hands its tail to the sibling before it: dropping a run in reverse document order
// copies the growing tail once per drop.
fn assert_dropped_tails_are_linear(name: &str, parser: Parser, element: &str, run: &str) {
    let text = format!("<p>{}</p>", "Some words, and more of them. ".repeat(20));
    let run = run.repeat(80_000);
    let page = format!(
        "<html><body><article>{text}<{element}><p>x</p>{run}</{element}></article></body></html>"
    );
    let extractor = Options::new()
        .fast(false)
        .max_nodes(None)
        .parser(parser)
        .build();
    let start = Instant::now();
    let result = extractor.extract(&Input::text(&page), &Call::default());
    let elapsed = start.elapsed();
    eprintln!("resource_guards: {name}: {elapsed:?}");
    assert!(result.is_ok(), "{name}: {result:?}");
    assert!(elapsed < Duration::from_secs(10), "{name}: {elapsed:?}");
}

#[test]
fn slow_mode_dropped_block_tails_are_linear() {
    assert_dropped_blocks_are_linear("dropped_block_tails", Parser::default());
}

#[cfg(feature = "rusty_xml")]
#[test]
fn slow_mode_dropped_block_tails_are_linear_with_rusty_xml() {
    assert_dropped_blocks_are_linear("dropped_block_tails_rusty_xml", Parser::RustyXml);
}

// The conditional clean drops every `<ul>`.
fn assert_dropped_blocks_are_linear(name: &str, parser: Parser) {
    let run = format!("<ul></ul>{}", "w".repeat(64));
    assert_dropped_tails_are_linear(name, parser, "section", &run);
}

// The div-to-paragraph transform drops every `<br>`; a blank tail is not wrapped, so it moves on.
fn assert_blank_br_tails_are_linear(name: &str, parser: Parser) {
    let run = format!("<br>{}", " ".repeat(64));
    assert_dropped_tails_are_linear(name, parser, "div", &run);
}

#[test]
fn slow_mode_blank_br_tails_are_linear() {
    assert_blank_br_tails_are_linear("blank_br_tails", Parser::default());
}

#[cfg(feature = "rusty_xml")]
#[test]
fn slow_mode_blank_br_tails_are_linear_with_rusty_xml() {
    assert_blank_br_tails_are_linear("blank_br_tails_rusty_xml", Parser::RustyXml);
}

/// `len(trim(text_content))`, the walk `Measures` replays.
fn naive_len(tree: &Tree, node: NodeId) -> usize {
    trim(&tree.text_content(node)).chars().count()
}

/// Asserts that the cached measure of `node` equals the walks it replaces.
fn assert_measure_matches(measures: &mut Measures, tree: &Tree, node: NodeId, at: &str) {
    assert_measure_equals_walks(measures, tree, tree, node, at);
}

/// Asserts that the cached measure of `node` in `measured` equals the walks over it in `tree`.
fn assert_measure_equals_walks(
    measures: &mut Measures,
    measured: &Tree,
    tree: &Tree,
    node: NodeId,
    at: &str,
) {
    let measure = measures.get(measured, node, &Call::default()).unwrap();
    let at = format!("{at}: node {node:?} <{}>", tree.tag(node));
    assert_eq!(measure.trimmed_len(), naive_len(tree, node), "{at}");
    assert_eq!(
        measure.commas(),
        tree.text_content(node).matches(',').count(),
        "{at}"
    );
    let links: usize = tree
        .iterdescendants(node, &["a"])
        .map(|link| naive_len(tree, link))
        .sum();
    assert_eq!(measure.link_len(), links, "{at}");
    let counts = ["p", "img", "li", "a", "embed", "input"]
        .map(|tag| tree.iterdescendants(node, &[tag]).count());
    assert_eq!(measure.tag_counts().map(|n| n as usize), counts, "{at}");
    let hidden = tree
        .iterdescendants(node, &["input"])
        .filter(|&input| tree.get(input, "type") == Some("hidden"))
        .count();
    assert_eq!(measure.hidden_inputs() as usize, hidden, "{at}");
}

fn assert_all_measures_match(measures: &mut Measures, tree: &Tree, at: &str) {
    for node in tree.iter(tree.root(), &[]) {
        assert_measure_matches(measures, tree, node, at);
    }
}

/// The nearest sibling with text on one side, walked as `sanitize` upstream walks it.
fn naive_nearest(tree: &Tree, node: NodeId, forward: bool) -> usize {
    std::iter::successors(Some(node), |&id| {
        let data = tree.node(id);
        if forward {
            data.next_sibling()
        } else {
            data.prev_sibling()
        }
    })
    .skip(1)
    .map(|sibling| naive_len(tree, sibling))
    .find(|&length| length != 0)
    .unwrap_or(0)
}

fn assert_below_matches(tree: &Tree, root: NodeId, at: &str) {
    let below = Below::new(tree, root, &Call::default()).unwrap();
    // `address article aside audio blockquote dl div img ol p table ul`, matched as prefixes
    let blocks = [
        "address",
        "article",
        "aside",
        "audio",
        "blockquote",
        "dl",
        "div",
        "img",
        "ol",
        "p",
        "table",
        "ul",
    ];
    for node in tree.iter(root, &[]) {
        let has_block = tree
            .iterdescendants(node, &[])
            .any(|inner| blocks.iter().any(|tag| tree.tag(inner).starts_with(tag)));
        assert_eq!(below.has_block(node), has_block, "{at}: {node:?}");
        let has_link = tree.iterdescendants(node, &["a"]).next().is_some();
        assert_eq!(below.has_link(node), has_link, "{at}: {node:?}");
    }
}

fn first(tree: &Tree, tag: &str) -> NodeId {
    tree.iter(tree.root(), &[tag]).next().unwrap()
}

/// Each kind of change `summary` makes to a measured tree, checked after every one.
#[test]
fn measure_matches_text_content_after_every_mutation() {
    let page = "<html><body><div id=\"a\"> lead, <script>x, y</script>scripted tail, \
        <div class=\"sidebar\">aside, <a href=\"#\">link one</a></div> joined\
        <div>inner <a href=\"#\">link, <b>two</b> <a href=\"#\">nested</a></a><br>after br,</div> \
        <h2>head <a href=\"#\">er</a></h2><form><input type=\"hidden\"><input></form>\
        <iframe src=\"https://youtube.com/x\"></iframe><ul><li>one</li><li> </li></ul>\
        <div><img src=\"a\"><embed></div><p>wo</p><p>rd</p></div></body></html>";
    let mut tree = load_html(
        HtmlInput::Bytes(page.as_bytes()),
        usize::MAX,
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    let root = tree.root();
    assert_below_matches(&tree, root, "parsed");
    let mut measures = Measures::default();
    assert_all_measures_match(&mut measures, &tree, "parsed");

    let drop = |tree: &mut Tree, measures: &mut Measures, node: NodeId, at: &str| {
        measures.forget(tree, tree.node(node).parent());
        delete_element(tree, node, true);
        assert_all_measures_match(measures, tree, at);
    };
    let script = first(&tree, "script");
    drop(&mut tree, &mut measures, script, "script");
    let unlikely = tree
        .iter(root, &["div"])
        .find(|&div| tree.get(div, "class") == Some("sidebar"))
        .unwrap();
    drop(&mut tree, &mut measures, unlikely, "unlikely");

    let inner = first(&tree, "br");
    let inner = tree.node(inner).parent().unwrap();
    measures.forget(&tree, tree.node(inner).parent());
    tree.set_name(inner, "p");
    assert_all_measures_match(&mut measures, &tree, "rename");

    let outer = first(&tree, "div");
    measures.forget(&tree, Some(outer));
    let text = tree.node_mut(outer).text.take();
    let paragraph = tree.new_element("p");
    tree.node_mut(paragraph).text = text;
    tree.insert(outer, 0, paragraph);
    assert_all_measures_match(&mut measures, &tree, "inserted first");

    let heading = first(&tree, "h2");
    measures.forget(&tree, Some(outer));
    let tail = tree.node_mut(inner).tail.take();
    let paragraph = tree.new_element("p");
    tree.node_mut(paragraph).text = tail;
    tree.add_next(inner, paragraph);
    assert_all_measures_match(&mut measures, &tree, "inserted after");

    let br = first(&tree, "br");
    drop(&mut tree, &mut measures, br, "br");

    let article = tree.new_element("div");
    measures.forget(&tree, tree.node(heading).parent());
    tree.append(article, heading);
    assert_measure_matches(&mut measures, &tree, article, "moved");
    assert_all_measures_match(&mut measures, &tree, "moved from");

    let iframe = first(&tree, "iframe");
    measures.forget(&tree, Some(iframe));
    tree.node_mut(iframe).text = Some("VIDEO".into());
    assert_all_measures_match(&mut measures, &tree, "video");

    for tag in ["form", "ul", "img"] {
        let node = first(&tree, tag);
        drop(&mut tree, &mut measures, node, tag);
    }
}

/// The tree of a page after the removals and the paragraph transform, as the conditional clean
/// meets it.
fn prepared(bytes: &[u8], at: &str) -> Option<Tree> {
    let mut tree = measure::load(bytes).ok()?;
    let call = Call::default();
    let root = tree.root();
    let unread: Vec<NodeId> = tree
        .iter(root, &["script", "style", "fencedframe"])
        .collect();
    for element in unread {
        delete_element(&mut tree, element, true);
    }
    remove_unlikely_candidates(&mut tree, root, &call).unwrap();
    assert_below_matches(&tree, root, at);
    transform_misused_divs_into_paragraphs(&mut tree, root, None, &call).unwrap();
    Some(tree)
}

/// Marks every `step`-th block in reverse document order, as the conditional clean does, and checks
/// the measures against `removed`, a second tree of the page whose blocks are removed at once. Then
/// removes the marked blocks in document order and compares the two trees. Returns how many.
fn assert_marks_match_removal(bytes: &[u8], step: Option<usize>, at: &str) -> usize {
    let (Some(mut tree), Some(mut removed)) = (prepared(bytes, at), prepared(bytes, at)) else {
        return 0;
    };
    let call = Call::default();
    let root = tree.root();
    let mut measures = Measures::default();
    assert_all_measures_match(&mut measures, &tree, at);

    let blocks: Vec<NodeId> = tree
        .iter(
            root,
            &["table", "ul", "div", "aside", "header", "footer", "section"],
        )
        .collect();
    // a sample by default: every naive check walks the subtree again
    let step = step.unwrap_or((blocks.len() / 20).max(1));
    let mut count = 0;
    for (index, &block) in blocks.iter().enumerate().rev() {
        for forward in [true, false] {
            assert_eq!(
                measures.nearest_len(&tree, block, forward, &call).unwrap(),
                naive_nearest(&removed, block, forward),
                "{at}: {block:?}"
            );
        }
        if index % step != 0 || tree.node(block).parent().is_none() {
            continue;
        }
        measures.mark_dropped(&tree, block);
        let mut current = removed.node(block).parent();
        delete_element(&mut removed, block, true);
        count += 1;
        while let Some(node) = current {
            assert_measure_equals_walks(&mut measures, &tree, &removed, node, at);
            current = removed.node(node).parent();
        }
    }
    for block in blocks {
        if measures.is_dropped(block) {
            delete_element(&mut tree, block, true);
        }
    }
    assert_eq!(
        tree.tostring(root, false, true),
        removed.tostring(removed.root(), false, true),
        "{at}"
    );
    count
}

// Every block marked: nested drops, runs of dropped siblings, and tails with and without a sibling
// before them.
#[test]
fn marked_blocks_measure_and_remove_like_dropped_ones() {
    let page = "<html><body><div> lead, <ul><li>a</li></ul> one, <section>in, <ul></ul> two \
        <div><table></table>deep,</div> three</section> four<ul></ul>, five<aside>x</aside></div> \
        <footer></footer> six <div><img src=\"a\"></div><div></div> seven </body></html>";
    assert!(assert_marks_match_removal(page.as_bytes(), Some(1), "nested") > 5);
    assert!(assert_marks_match_removal(page.as_bytes(), Some(2), "every other") > 2);
}

/// The measures of every corpus page after the removals and the paragraph transform, then with
/// blocks marked as the conditional clean marks them.
#[test]
fn measure_matches_text_content_on_the_corpus() {
    let Some(pages) = measure::corpus() else {
        assert!(
            !require_fixtures(),
            "PARITY_REQUIRE_FIXTURES is set but the fixtures or the upstream checkout are missing"
        );
        eprintln!("resource_guards: fixtures or the upstream checkout are missing; skipped");
        return;
    };
    let mut removed = 0;
    for page in &pages {
        let bytes = std::fs::read(&page.path).unwrap();
        removed += assert_marks_match_removal(&bytes, None, &page.source);
    }
    assert!(removed > 0, "no block was removed");
}
