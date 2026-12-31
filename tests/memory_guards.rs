#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Peak heap of one parse, as a multiple of the input size, from dhat. A binary of its own: the dhat
//! allocator counts every thread of the process, so each test here holds `PROFILER` from before its
//! input is built. Needs `--features __internals`. dhat counts a `realloc` as its size change, so the
//! figures are below the process peak.

use std::sync::{Mutex, PoisonError};

use trafilatura_rust::__internals::{ParseLimits, parse_document};
use trafilatura_rust::{Call, Parser};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

static PROFILER: Mutex<()> = Mutex::new(());

const INPUT_BYTES: usize = 4 << 20;

/// Parses `prefix` followed by `unit` up to `INPUT_BYTES`, and fails when the heap peak over what
/// was live before the parse passes `max_percent` of the input size.
fn assert_parse_peak(parser: Parser, prefix: &str, unit: &str, max_percent: usize) {
    let _guard = PROFILER.lock().unwrap_or_else(PoisonError::into_inner);
    let mut html = prefix.to_owned();
    html.push_str(&unit.repeat(INPUT_BYTES / unit.len()));
    let limits = ParseLimits {
        parser,
        ..ParseLimits::default()
    };
    let _profiler = dhat::Profiler::builder().testing().build();
    let tree = parse_document(&html, &limits, &Call::default()).unwrap();
    let peak = dhat::HeapStats::get().max_bytes;
    drop(tree);
    eprintln!(
        "memory_guards: {parser:?} {prefix:?} {unit:?}: peak {peak} of {} input bytes",
        html.len()
    );
    assert!(
        peak <= html.len() / 100 * max_percent,
        "{parser:?} {prefix:?} {unit:?}: peak {peak} bytes for {} input bytes",
        html.len()
    );
}

/// The tokenizer's run (1x) and the tree's text, each NUL three bytes (3x). A copy between the two
/// takes it to 9x.
#[test]
fn a_text_run_of_nuls_is_held_once_beside_its_replacement() {
    assert_parse_peak(Parser::Libxml2, "<p>", "\0", 500);
}

// The bounds below are above what rusty_xml 0.11.4 takes, so that a release that copies more fails.
#[cfg(feature = "rusty_xml")]
mod rusty_xml {
    use super::*;

    #[test]
    fn cr_input_is_copied_once() {
        assert_parse_peak(Parser::RustyXml, "<script>", "a\r\n", 200);
    }

    #[test]
    fn a_comment_holding_a_nul_stays_under_its_bound() {
        assert_parse_peak(Parser::RustyXml, "<p>x<!--\0", "-", 250);
    }

    #[test]
    fn a_text_run_of_references_stays_under_its_bound() {
        assert_parse_peak(Parser::RustyXml, "<p>", "&amp;", 200);
    }
}
