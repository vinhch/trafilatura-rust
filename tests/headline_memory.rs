#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! The memory the headline step of `extract_metadata` holds at its peak: nested `h1` elements that each
//! hold a one-megabyte leaf must not leave a copy of the heading text per level behind. One test, as
//! the heap counters are global to the binary.

use trafilatura_rust::{Call, Input, Options};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

#[test]
fn nested_headings_over_a_large_leaf_do_not_pile_up_their_texts() {
    let levels = 100;
    let leaf = "word ".repeat(200_000);
    let mut page = String::from(
        r#"<html><head><meta property="og:title" content="Some page title | Site"/></head><body>"#,
    );
    for level in 0..levels {
        page.push_str(&format!("<h1>level{level} "));
    }
    page.push_str(&format!("<b>{leaf}</b>"));
    page.push_str(&"</h1>".repeat(levels));
    page.push_str("</body></html>");
    let extractor = Options::new().fast(true).with_metadata(true).build();
    // one warm-up call builds the lazily compiled statics
    extractor
        .bare_extraction(
            &Input::text("<html><body><p>x</p></body></html>"),
            &Call::default(),
        )
        .ok();

    let _profiler = dhat::Profiler::builder().testing().build();
    let document = extractor
        .bare_extraction(&Input::text(&page), &Call::default())
        .unwrap();
    let peak = dhat::HeapStats::get().max_bytes;
    assert_eq!(document.title.as_deref(), Some("Some page title | Site"));
    // The input is 1 MB. A distinct text per level, held twice, is about 200 MB.
    println!("peak bytes {peak}");
    assert!(peak < 60_000_000, "peak {peak} bytes");
}
