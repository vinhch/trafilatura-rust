#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Arena facts of the DOM: `size_of::<Node>()`, nodes per input byte over the corpus (median and
//! maximum) and the arena reallocations of one parse. A measurement, not a test: it runs only with
//! `TRAFILATURA_MEASURE=1` (`scripts/measure.sh --arena`) and writes `<version>-rust-arena.json`.
//!
//! A parse only pushes: `Tree::new` starts the arena at capacity 1 and nothing reserves or shrinks it
//! while parsing. Reallocations are therefore derived from `Tree::len` with the growth of `Vec::push`
//! as the std of the build implements it (the capacity doubles, never below 4), not read from the
//! arena, so a std that grows differently changes the count.

#[allow(dead_code)]
mod measure;

use serde_json::json;
use trafilatura_rust::__internals::Node;

/// Capacity of the arena right after `Tree::new` (`vec![root]`).
const INITIAL_CAPACITY: usize = 1;
/// Smallest capacity `Vec::push` grows an empty-or-small vector to, for elements up to 1 KiB.
const MIN_GROWN_CAPACITY: usize = 4;

/// Longest `text` or `tail` counted as inline (short enough to live in the node), in bytes.
const INLINE_TEXT_BYTES: usize = 24;

/// Reallocations of a vector that starts at `INITIAL_CAPACITY` and pushes until it holds `len`.
fn parse_reallocations(len: usize) -> usize {
    let mut capacity = INITIAL_CAPACITY;
    let mut count = 0;
    while capacity < len {
        capacity = (capacity * 2).max(MIN_GROWN_CAPACITY);
        count += 1;
    }
    count
}

fn median(sorted: &[f64]) -> f64 {
    let mid = sorted.len() / 2;
    if sorted.len().is_multiple_of(2) {
        (sorted[mid - 1] + sorted[mid]) / 2.0
    } else {
        sorted[mid]
    }
}

fn main() {
    if !measure::requested("measure_arena") {
        return;
    }
    let pages = measure::corpus().expect("upstream checkout or fixtures missing");
    let mut rows = Vec::new();
    let mut ratios = Vec::new();
    let mut failed = 0usize;
    for page in &pages {
        let bytes = std::fs::read(&page.path).unwrap();
        // A page that does not load builds no tree: it has no node count
        let Ok(tree) = measure::load(&bytes) else {
            failed += 1;
            continue;
        };
        let nodes = tree.len();
        let ratio = nodes as f64 / bytes.len().max(1) as f64;
        ratios.push(ratio);
        let mut text_count = 0usize;
        let mut text_inline_count = 0usize;
        let mut text_bytes = 0usize;
        let mut text_inline_bytes = 0usize;
        for id in tree.all_nodes() {
            let node = tree.node(id);
            for text in [&node.text, &node.tail].into_iter().flatten() {
                text_count += 1;
                text_bytes += text.len();
                if text.len() <= INLINE_TEXT_BYTES {
                    text_inline_count += 1;
                    text_inline_bytes += text.len();
                }
            }
        }
        assert!(text_inline_count <= text_count);
        assert!(text_inline_bytes <= text_bytes);
        assert!(tree.capacity() >= nodes);
        rows.push(json!({
            "page": page.id,
            "input_bytes": bytes.len(),
            "nodes": nodes,
            "nodes_per_byte": ratio,
            "reallocations": parse_reallocations(nodes),
            "capacity": tree.capacity(),
            "text_count": text_count,
            "text_inline_count": text_inline_count,
            "text_bytes": text_bytes,
            "text_inline_bytes": text_inline_bytes,
        }));
    }
    assert!(!ratios.is_empty(), "no corpus page loaded");
    ratios.sort_by(f64::total_cmp);
    let node_bytes = size_of::<Node>();
    let ratio_median = median(&ratios);
    let ratio_max = ratios[ratios.len() - 1];
    let mut reallocations: Vec<usize> = rows
        .iter()
        .map(|row| row["reallocations"].as_u64().unwrap() as usize)
        .collect();
    reallocations.sort_unstable();
    let realloc_median = reallocations[reallocations.len() / 2];
    let realloc_max = reallocations[reallocations.len() - 1];

    let document = json!({
        "size_of_node": node_bytes,
        "pages": rows.len(),
        "load_failures": failed,
        "nodes_per_byte_median": ratio_median,
        "nodes_per_byte_max": ratio_max,
        "reallocations_median": realloc_median,
        "reallocations_max": realloc_max,
        "per_page": rows,
    });
    let path = measure::output_path("arena");
    std::fs::write(&path, serde_json::to_string_pretty(&document).unwrap()).unwrap();
    println!("size_of::<Node>() = {node_bytes} bytes");
    println!(
        "{} pages ({failed} did not load): nodes per input byte median {ratio_median:.6}, max {ratio_max:.6}",
        ratios.len()
    );
    println!("arena reallocations per parse: median {realloc_median}, max {realloc_max}");
    println!("wrote {}", path.display());
}
