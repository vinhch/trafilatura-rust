#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! `Parser::RustyXml` against the default parser on every page of the parity corpus.

#[allow(dead_code)]
mod common;

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use trafilatura_rust::{Call, Extractor, Focus, Format, Input, Options, Parser};

/// Pages whose output differs between the parsers: (page id, D-42 item). A listed page that no
/// longer differs fails the test.
const EXPECTED: &[(&str, u8)] = &[];

/// Every format `extract` returns, with the defaults (slow mode); Markdown and XML also with links
/// and images, text with the metadata header, the `rich`, `precision` and `recall` sets of the
/// slow-mode parity check, and XML in fast mode.
fn option_sets() -> Vec<(&'static str, Options)> {
    let format = |format| Options::new().format(format);
    let rich = |f| format(f).links(true).images(true);
    vec![
        ("txt", format(Format::Txt)),
        ("markdown", format(Format::Markdown)),
        ("html", format(Format::Html)),
        ("xml", format(Format::Xml)),
        ("xmltei", format(Format::XmlTei)),
        ("json", format(Format::Json)),
        ("csv", format(Format::Csv)),
        ("markdown+links+images", rich(Format::Markdown)),
        ("xml+links+images", rich(Format::Xml)),
        ("txt+metadata", format(Format::Txt).with_metadata(true)),
        ("markdown+rich", rich(Format::Markdown).with_metadata(true)),
        ("html+rich", rich(Format::Html).with_metadata(true)),
        ("txt+precision", format(Format::Txt).focus(Focus::Precision)),
        ("xml+precision", format(Format::Xml).focus(Focus::Precision)),
        ("txt+recall", format(Format::Txt).focus(Focus::Recall)),
        ("xml+recall", format(Format::Xml).focus(Focus::Recall)),
        ("xml+fast", format(Format::Xml).fast(true)),
    ]
}

/// The index of the corpus, or `None` when the test skips.
fn load_corpus() -> Option<(std::path::PathBuf, Value)> {
    let found = common::fixture_dir().zip(common::upstream_root());
    let Some((fixtures, upstream)) = found else {
        assert!(
            !common::require_fixtures(),
            "PARITY_REQUIRE_FIXTURES is set but the fixtures or the upstream checkout are missing"
        );
        eprintln!("rusty_xml: fixtures or the upstream checkout are missing; skipped");
        return None;
    };
    let text = std::fs::read_to_string(fixtures.join("index.json")).unwrap();
    Some((upstream, serde_json::from_str(&text).unwrap()))
}

#[test]
fn rusty_xml_output_matches_default() {
    let Some((upstream, index)) = load_corpus() else {
        return;
    };
    let pages = index["pages"].as_array().unwrap();
    assert!(
        !pages.is_empty() || !common::require_fixtures(),
        "no pages in index.json"
    );
    let max_date = index["max_date"].as_str().unwrap();
    let call = Call::default().max_date(max_date);
    let extractors: Vec<(&str, Extractor, Extractor)> = option_sets()
        .into_iter()
        .map(|(name, options)| {
            let rusty = options.clone().parser(Parser::RustyXml).build();
            (name, options.build(), rusty)
        })
        .collect();

    let mut differing: BTreeMap<&str, Vec<&str>> = BTreeMap::new();
    for entry in pages {
        let id = entry["id"].as_str().unwrap();
        let bytes = std::fs::read(upstream.join(entry["source"].as_str().unwrap())).unwrap();
        let page = Input::bytes(&bytes);
        for (name, default, rusty) in &extractors {
            if default.extract(&page, &call) != rusty.extract(&page, &call) {
                differing.entry(id).or_default().push(name);
            }
        }
    }

    let expected: BTreeSet<&str> = EXPECTED.iter().map(|(id, _)| *id).collect();
    let unlisted: Vec<_> = differing
        .iter()
        .filter(|(id, _)| !expected.contains(*id))
        .collect();
    let stale: Vec<_> = expected
        .iter()
        .filter(|id| !differing.contains_key(*id))
        .collect();
    assert!(
        unlisted.is_empty() && stale.is_empty(),
        "{} unlisted pages differ: {unlisted:?}; stale entries: {stale:?}",
        unlisted.len()
    );
}
