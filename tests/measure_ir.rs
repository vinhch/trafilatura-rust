#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Instruction counts per page: every extraction runs inside `measured_page`, the one function
//! callgrind collects, so `scripts/measure.sh --callgrind` gets one dump per call. A measurement, not
//! a test: it runs only with `TRAFILATURA_MEASURE=1`. The manifest `<version>-rust-ir-pages.json`
//! lists the calls in dump order, the page groups and the `--only` value (empty for a full run).

#[allow(dead_code)]
mod measure;

use std::hint::black_box;

use serde_json::{Value, json};
use trafilatura_rust::ExtractError;

use measure::{CorpusPage, Synthetic};

/// One extraction of a page.
type Extract = fn(&[u8]) -> Result<String, ExtractError>;

/// The extractions of a set on `@sample` and both groups, by set name.
const CORPUS_SETS: [(&str, Extract); 5] = [
    ("txt", measure::extract),
    ("rich_md", measure::extract_rich_md),
    ("rich_html", measure::extract_rich_html),
    ("meta_txt", measure::extract_meta_txt),
    ("links_html", measure::extract_links_html),
];

/// Callgrind starts collecting when this function is entered and dumps when it returns. Non-generic
/// and never inlined: one symbol, so the toggle pattern and the dump name match every call.
#[inline(never)]
fn measured_page(call: &mut dyn FnMut()) {
    call();
}

/// One extraction of `bytes` inside `measured_page`, its result dropped there.
fn measure_corpus_call(extract: Extract, bytes: &[u8]) {
    measured_page(&mut || drop(black_box(extract(black_box(bytes)))));
}

/// One extraction of a synthetic page with its own options; the outcome word, read after the call.
fn measure_synthetic_call(page: &Synthetic) -> String {
    let mut outcome = String::new();
    measured_page(&mut || {
        let result = black_box(page.extract());
        outcome = measure::outcome(&result);
    });
    outcome
}

fn read(page: &CorpusPage) -> Vec<u8> {
    std::fs::read(&page.path).unwrap()
}

fn ids(pages: &[&CorpusPage]) -> Vec<String> {
    pages.iter().map(|page| page.id.clone()).collect()
}

/// The synthetic pages the run measures, each built when the iterator reaches it: all of `synthetic()`
/// and `date_candidates_page()`, or the one that `TRAFILATURA_MEASURE_ONLY=synthetic:<name>` names; none
/// for a `group:<name>` run. Nothing else is selectable here.
fn synthetic_pages(only: &str) -> Box<dyn Iterator<Item = Synthetic>> {
    if only.is_empty() {
        // valgrind would multiply the time of the superlinear Phase 25 pages
        return Box::new(
            measure::synthetic()
                .filter(|page| !measure::phase25_trigger_page(page.name))
                .chain(std::iter::once_with(measure::date_candidates_page)),
        );
    }
    if only.starts_with(measure::ONLY_GROUP_PREFIX) {
        return Box::new(std::iter::empty());
    }
    let name = only
        .strip_prefix(measure::ONLY_SYNTHETIC_PREFIX)
        .unwrap_or_else(|| {
            panic!("measure_ir: unsupported TRAFILATURA_MEASURE_ONLY value {only:?}")
        });
    let page = measure::synthetic_named(name)
        .or_else(|| (name == "date_candidates").then(measure::date_candidates_page));
    Box::new(std::iter::once(page.unwrap_or_else(|| {
        panic!("measure_ir: no synthetic page {name:?}")
    })))
}

fn main() {
    if !measure::requested("measure_ir") {
        return;
    }
    let only = std::env::var("TRAFILATURA_MEASURE_ONLY").unwrap_or_default();
    let group = only.strip_prefix(measure::ONLY_GROUP_PREFIX);
    let corpus_run = only.is_empty() || group.is_some();
    let mut manifest = Vec::new();
    let mut groups = json!({ "non_latin": [], "short_txt": [] });

    if corpus_run {
        let all = measure::corpus().expect("upstream checkout or fixtures missing");
        let sample = measure::sample(&all);
        let non_latin = measure::group_pages(&all, "non_latin");
        let short_txt = measure::group_pages(&all, "short_txt");
        for page in &short_txt {
            let chars = measure::fixture_txt(page).map(|txt| txt.chars().count());
            assert!(
                chars.is_some_and(|chars| (1..measure::SHORT_TXT_BELOW).contains(&chars)),
                "short_txt page {} has {chars:?} fixture TXT chars",
                page.id
            );
        }
        groups = json!({ "non_latin": ids(&non_latin), "short_txt": ids(&short_txt) });

        // A group run measures that group's pages with the corpus sets and skips `tei`
        let grouped: Vec<&CorpusPage> = match group {
            Some(name) => measure::group_pages(&all, name),
            None => sample
                .iter()
                .chain(&non_latin)
                .chain(&short_txt)
                .copied()
                .collect(),
        };
        let tei_pages = if group.is_some() {
            &[][..]
        } else {
            &sample[..]
        };
        let sets = CORPUS_SETS
            .iter()
            .map(|(name, extract)| (*name, *extract, &grouped[..]))
            .chain([("tei", measure::extract_tei as Extract, tei_pages)]);
        for (set, extract, pages) in sets {
            let Some(first) = pages.first() else { continue };
            // Fills the statics and caches this page reaches; see the one-time costs in docs/parity-harness.md
            drop(black_box(extract(&read(first))));
            for page in pages {
                let bytes = read(page);
                measure_corpus_call(extract, &bytes);
                manifest.push(json!({ "set": set, "page": page.id }));
            }
            println!("set {set}: {} pages", pages.len());
        }
    }

    // Each page is built as the iterator reaches it and dropped before the next; the first one also
    // warms the statics and caches with its options
    let mut mismatches = Vec::new();
    let mut warmed_up = false;
    for page in synthetic_pages(&only) {
        if !std::mem::replace(&mut warmed_up, true) {
            let warm_up = "<html><body><p>Short page text.</p></body></html>";
            drop(black_box(page.options.build().extract(
                &trafilatura_rust::Input::text(warm_up),
                &trafilatura_rust::Call::default(),
            )));
        }
        let outcome = measure_synthetic_call(&page);
        println!("synthetic {} {outcome}", page.name);
        if outcome != page.expect.outcome() {
            mismatches.push(page.name);
        }
        manifest.push(json!({ "set": "synthetic", "page": page.name }));
    }
    let document: Value = json!({ "pages": manifest, "groups": groups, "only": only });
    let path = measure::output_path("ir-pages");
    std::fs::write(&path, serde_json::to_string_pretty(&document).unwrap()).unwrap();
    println!("wrote {} calls to {}", manifest.len(), path.display());
    assert!(mismatches.is_empty(), "unexpected outcomes: {mismatches:?}");
}
