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

use std::collections::BTreeSet;

use charset_norm::codecs::Errors;
use trafilatura_rust::__internals::{HtmlInput, ParseLimits, Tree, char_len, load_html};
use trafilatura_rust::Call;
#[cfg(feature = "rusty_xml")]
use trafilatura_rust::Parser;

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

/// The adapter's own limits and the polled byte runs under the other parser (`memory_guards.rs`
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
