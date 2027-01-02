#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Peak heap from dhat: of one parse as a multiple of the input size, of the jusText fallback, and of
//! slow mode as a multiple of fast mode.
//! A binary of its own: the dhat
//! allocator counts every thread of the process, so each test here holds `PROFILER` from before its
//! input is built. Needs `--features __internals`. dhat counts a `realloc` as its size change, so the
//! figures are below the process peak.

#[allow(dead_code)]
mod measure;

use std::borrow::Cow;
use std::sync::{Mutex, PoisonError};

use trafilatura_rust::__internals::{
    Config, Ctx, Extractor, Format, ParseLimits, parse_document, try_justext,
};
use trafilatura_rust::{Call, ExtractError, Input, Options, Parser};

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

// The bounds below are above what rusty_xml 0.11.5 takes, so that a release that copies more fails.
// The comment page takes about 113%, so one more copy of its input takes it past 200%.
#[cfg(feature = "rusty_xml")]
mod rusty_xml {
    use super::*;

    #[test]
    fn cr_input_is_copied_once() {
        assert_parse_peak(Parser::RustyXml, "<script>", "a\r\n", 200);
    }

    #[test]
    fn a_comment_holding_a_nul_stays_under_its_bound() {
        assert_parse_peak(Parser::RustyXml, "<p>x<!--\0", "-", 200);
    }

    #[test]
    fn a_text_run_of_references_stays_under_its_bound() {
        assert_parse_peak(Parser::RustyXml, "<p>", "&amp;", 200);
    }
}

/// jusText reopens the inline elements open at a block's start. A link that nests another goes into
/// one block only, so its address is not copied into every block (D-43).
#[test]
fn a_nesting_link_is_not_copied_into_each_block() {
    let _guard = PROFILER.lock().unwrap_or_else(PoisonError::into_inner);
    let html = format!(
        "<html><body><a href=\"http://e.org/{}\"><div><a href=\"/y\"></a></div>{}</a></body></html>",
        "x".repeat(100_000),
        format!("<div>{}</div>", "abcdefghi ".repeat(20)).repeat(400)
    );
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
    options.links = true;
    let call = Call::default();
    let ctx = Ctx::new(Cow::Borrowed(&options), &call);
    let tree = parse_document(&html, &ParseLimits::default(), &call).unwrap();
    let _profiler = dhat::Profiler::builder().testing().build();
    let (out, body) = try_justext(&tree, tree.root(), &ctx, None, None).unwrap();
    let peak = dhat::HeapStats::get().max_bytes;
    assert_eq!(out.children(body).count(), 400);
    eprintln!("memory_guards: nesting link: peak {peak}");
    // 400 copies of the address are 40 MB
    assert!(peak < 2_000_000, "peak {peak} bytes");
}

/// The heap peak of one call over what was live before it, and the call's outcome.
fn extract_peak(extract: impl Fn() -> Result<String, ExtractError>) -> (usize, String) {
    let _profiler = dhat::Profiler::builder().testing().build();
    let result = extract();
    let peak = dhat::HeapStats::get().max_bytes;
    (peak, measure::outcome(&result))
}

/// Fails when slow mode's peak passes three times fast mode's; returns the slow and fast peaks. Slow mode runs first, so a regex
/// built on first use is charged to it and never raises the fast figure; on a page with a tiny peak
/// that alone passes the bound, and then both are measured again.
fn assert_within_three_times_fast(
    name: &str,
    fast: impl Fn() -> Result<String, ExtractError>,
    slow: impl Fn() -> Result<String, ExtractError>,
) -> (usize, usize) {
    let measure_both = || (extract_peak(&slow), extract_peak(&fast));
    let mut peaks = measure_both();
    if peaks.0.0 > peaks.1.0.saturating_mul(3) {
        peaks = measure_both();
    }
    let ((slow_peak, slow_outcome), (fast_peak, fast_outcome)) = peaks;
    eprintln!(
        "memory_guards: {name}: fast {fast_peak} ({fast_outcome}), slow {slow_peak} ({slow_outcome})"
    );
    assert_eq!(slow_outcome, fast_outcome, "{name}");
    assert!(
        slow_peak <= fast_peak.saturating_mul(3),
        "{name}: slow peak {slow_peak} bytes, fast peak {fast_peak}"
    );
    (slow_peak, fast_peak)
}

/// The page loop is split so that nextest runs the parts in parallel processes.
const PEAK_PARTS: usize = 4;

/// Every `PEAK_PARTS`th synthetic page from `part` on.
fn assert_synthetic_peaks(part: usize) {
    for name in measure::synthetic_names().skip(part).step_by(PEAK_PARTS) {
        let _guard = PROFILER.lock().unwrap_or_else(PoisonError::into_inner);
        let page = measure::synthetic_named(name).unwrap();
        assert_within_three_times_fast(name, || page.extract(), || page.extract_slow());
    }
}

// `.cargo/mutants.toml` skips these by their common name prefix.
#[test]
fn slow_mode_peak_is_within_three_times_fast_part_0() {
    assert_synthetic_peaks(0);
}

#[test]
fn slow_mode_peak_is_within_three_times_fast_part_1() {
    assert_synthetic_peaks(1);
}

#[test]
fn slow_mode_peak_is_within_three_times_fast_part_2() {
    assert_synthetic_peaks(2);
}

#[test]
fn slow_mode_peak_is_within_three_times_fast_part_3() {
    assert_synthetic_peaks(3);
}

/// Bare `&` is one byte in the input and five in the article that readability serializes and
/// reparses.
fn assert_escape_heavy_peak(parser: Parser) {
    let _guard = PROFILER.lock().unwrap_or_else(PoisonError::into_inner);
    let mut html = String::from("<html><body><p>");
    html.push_str(&"&".repeat(measure::CAP_BYTES - html.len()));
    let run = |fast: bool| {
        Options::new()
            .fast(fast)
            .parser(parser)
            .build()
            .extract(&Input::text(&html), &Call::default())
    };
    let (slow_peak, fast_peak) = assert_within_three_times_fast(
        &format!("escape_heavy {parser:?}"),
        || run(true),
        || run(false),
    );
    // the serialized article is several times the input: a rejected readability pass would not reach
    // this, and would pass the bound above without running that path
    if parser == Parser::Libxml2 {
        assert!(
            slow_peak > fast_peak + measure::CAP_BYTES,
            "slow {slow_peak}, fast {fast_peak}"
        );
    }
}

#[test]
fn escape_heavy_slow_mode_peak_is_bounded() {
    assert_escape_heavy_peak(Parser::Libxml2);
    #[cfg(feature = "rusty_xml")]
    assert_escape_heavy_peak(Parser::RustyXml);
}
