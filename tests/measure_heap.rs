#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Heap of `load_html` (decode + parse) and of `extract` (which includes both) per corpus page, of the
//! rich option set (metadata, images, links) in Markdown and HTML, and of each synthetic page but the
//! ordered lists: allocation count and bytes, retained heap and peak, from dhat. A measurement, not a
//! test: it runs only with `TRAFILATURA_MEASURE=1` (see `scripts/measure.sh`). The dhat allocator slows
//! every allocation, so the timings come from `measure_time`, which also times the ordered lists (dhat
//! would multiply their minutes). With `TRAFILATURA_MEASURE_DHAT=1` and `--only`, each profiled call
//! writes its dhat profile (untrimmed backtraces) to the dhat folder of `measure::dhat_file` and no
//! measurement file is written. With `TRAFILATURA_MEASURE_OPTIN=1` the sets `meta_txt`, `links_html`, `tei`
//! and `xml` are measured as well, with a `<set>_digest` each, into `<version>-rust-heap-optin.json`; the
//! other files are unchanged. Every file carries the `tree` key from `TRAFILATURA_MEASURE_TREE`.

#[allow(dead_code)]
mod measure;

use std::path::PathBuf;

use serde_json::{Value, json};
use trafilatura_rust::ExtractError;

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

/// Heap of one call, as `measure_page` and `measure_synthetic` report it.
struct Heap {
    outcome: Result<(), ExtractError>,
    alloc_bytes: u64,
    alloc_count: u64,
    retained_bytes: usize,
    retained_blocks: usize,
    peak_bytes: usize,
}

/// A fresh profiler per call (dhat allows one at a time): its peak, `max_bytes`, covers only this
/// call. The input is already read, as on the Python side. With `warm_up`, one unprofiled call
/// comes first, so lazily built statics (compiled regexes, the extractors) are not charged to the
/// first page. With `file`, the profile is written there when the call ends; otherwise nothing is.
fn profiled<T>(
    warm_up: bool,
    file: Option<PathBuf>,
    call: impl Fn() -> Result<T, ExtractError>,
) -> Heap {
    if warm_up {
        drop(call());
    }
    let profiler = match file {
        // The default trims a backtrace to its first 10 frames, which would cut the callers off
        Some(path) => dhat::Profiler::builder()
            .file_name(path)
            .trim_backtraces(None)
            .build(),
        None => dhat::Profiler::builder().testing().build(),
    };
    let before = dhat::HeapStats::get();
    let result = call();
    let after = dhat::HeapStats::get();
    let outcome = result.map(drop);
    drop(profiler);
    Heap {
        outcome,
        alloc_bytes: after.total_bytes.saturating_sub(before.total_bytes),
        alloc_count: after.total_blocks.saturating_sub(before.total_blocks),
        retained_bytes: after.curr_bytes.saturating_sub(before.curr_bytes),
        retained_blocks: after.curr_blocks.saturating_sub(before.curr_blocks),
        peak_bytes: after.max_bytes,
    }
}

fn measure_page(id: &str, bytes: &[u8]) -> Value {
    let load = profiled(true, measure::dhat_file(id, "load"), || {
        measure::load(bytes)
    });
    let extract = profiled(true, measure::dhat_file(id, "extract"), || {
        measure::extract(bytes)
    });
    let slow = profiled(true, measure::dhat_file(id, "slow-txt"), || {
        measure::extract_slow_txt(bytes)
    });
    let md = profiled(true, measure::dhat_file(id, "rich-md"), || {
        measure::extract_rich_md(bytes)
    });
    let html = profiled(true, measure::dhat_file(id, "rich-html"), || {
        measure::extract_rich_html(bytes)
    });
    json!({
        "loaded": load.outcome.is_ok(),
        "alloc_bytes": load.alloc_bytes,
        "alloc_count": load.alloc_count,
        "retained_bytes": load.retained_bytes,
        "retained_blocks": load.retained_blocks,
        "peak_bytes": load.peak_bytes,
        "extract_ok": extract.outcome.is_ok(),
        "extract_alloc_bytes": extract.alloc_bytes,
        "extract_alloc_count": extract.alloc_count,
        "extract_peak_bytes": extract.peak_bytes,
        "slow_txt_alloc_bytes": slow.alloc_bytes,
        "slow_txt_alloc_count": slow.alloc_count,
        "slow_txt_peak_bytes": slow.peak_bytes,
        "rich_md_alloc_bytes": md.alloc_bytes,
        "rich_md_alloc_count": md.alloc_count,
        "rich_md_peak_bytes": md.peak_bytes,
        "rich_html_alloc_bytes": html.alloc_bytes,
        "rich_html_alloc_count": html.alloc_count,
        "rich_html_peak_bytes": html.peak_bytes,
    })
}

/// One extraction of a page.
type Extract = fn(&[u8]) -> Result<String, ExtractError>;

/// The opt-in sets: the name of its keys, of its dhat profile and the extraction.
const OPTIN_SETS: [(&str, &str, Extract); 4] = [
    ("meta_txt", "meta-txt", measure::extract_meta_txt),
    ("links_html", "links-html", measure::extract_links_html),
    ("tei", "tei", measure::extract_tei),
    ("xml", "xml", measure::extract_xml),
];

/// The heap of each opt-in set on one page: `<set>_ok`, `<set>_alloc_bytes`, `<set>_alloc_count` and
/// `<set>_peak_bytes`, plus `<set>_digest` of one unprofiled call.
fn measure_optin_page(id: &str, bytes: &[u8]) -> Value {
    let mut page = serde_json::Map::new();
    for (set, run, extract) in OPTIN_SETS {
        let heap = profiled(true, measure::dhat_file(id, run), || extract(bytes));
        page.insert(format!("{set}_ok"), json!(heap.outcome.is_ok()));
        page.insert(format!("{set}_alloc_bytes"), json!(heap.alloc_bytes));
        page.insert(format!("{set}_alloc_count"), json!(heap.alloc_count));
        page.insert(format!("{set}_peak_bytes"), json!(heap.peak_bytes));
        page.insert(
            format!("{set}_digest"),
            json!(measure::digest_of(&extract(bytes))),
        );
    }
    Value::Object(page)
}

/// One profiled run, no warm-up.
fn measure_synthetic(page: &measure::Synthetic) -> Value {
    let extract = profiled(false, measure::dhat_file(page.name, "extract"), || {
        page.extract()
    });
    let slow = profiled(false, measure::dhat_file(page.name, "slow-txt"), || {
        page.extract_slow()
    });
    json!({
        "slow_txt_outcome": measure::outcome(&slow.outcome),
        "slow_txt_alloc_bytes": slow.alloc_bytes,
        "slow_txt_alloc_count": slow.alloc_count,
        "slow_txt_peak_bytes": slow.peak_bytes,
        "outcome": measure::outcome(&extract.outcome),
        "alloc_bytes": extract.alloc_bytes,
        "alloc_count": extract.alloc_count,
        "peak_bytes": extract.peak_bytes,
    })
}

fn main() {
    if !measure::requested("measure_heap") {
        return;
    }
    // One profile per call, so a run without `--only` would write one per page of the corpus.
    let only = std::env::var("TRAFILATURA_MEASURE_ONLY").unwrap_or_default();
    if measure::dhat_requested() && only.is_empty() {
        println!("measure_heap: TRAFILATURA_MEASURE_DHAT needs --only; skipped");
        return;
    }
    measure::run_all(
        "heap",
        json!({ "peak_scope": "page" }),
        measure_page,
        // dhat would multiply the time of the superlinear Phase 25 pages; the salvage peak pages stay
        |name| {
            !name.starts_with("ordered_list")
                && (name == measure::FORUM_SALVAGE_POSTS_PAGE
                    || name == measure::FORUM_SALVAGE_ARTICLE_PAGE
                    || !measure::phase25_trigger_page(name))
        },
        measure_synthetic,
    );
    if measure::optin_requested() {
        measure::run_corpus(
            "heap-optin",
            json!({ "peak_scope": "page" }),
            measure_optin_page,
        );
    }
}
