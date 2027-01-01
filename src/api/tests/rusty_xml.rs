//! Extraction with `Parser::RustyXml` returns what the default parser returns.

use std::num::NonZeroUsize;

use super::*;
use crate::api::{BatchEnd, BatchOptions};

/// The `extract` results of both parsers, with metadata, in `format`.
fn both(input: &Input<'_>, format: Format) -> (String, String) {
    let extract = |parser| {
        Options::new()
            .fast(true)
            .format(format)
            .with_metadata(true)
            .parser(parser)
            .build()
            .extract(input, &Call::default())
            .unwrap()
    };
    (extract(Parser::Libxml2), extract(Parser::RustyXml))
}

const JSON_LD: &str = concat!(
    "<script type=\"application/ld+json\">{\"@context\":\"https://schema.org\",",
    "\"@type\":\"Article\",\"headline\":\"Title\",\"articleBody\":",
    "\"<p>The body from the linked data is long enough to be kept as the text of this page, ",
    "with <b>tags</b> in it.</p><p>It has a second paragraph too, so there is no doubt.</p>\"}",
    "</script>"
);

#[test]
fn rusty_xml_extract_matches_default() {
    let article = format!(
        "<html><head><title>Title</title>{JSON_LD}</head><body><article><h1>Title</h1>\
         <p>First paragraph with <b>bold</b> words inside a longer sentence that reads like prose.</p>\
         <p>Second paragraph says something else entirely, so there are two distinct blocks.</p>\
         </article><div class=\"comments\"><div class=\"comment\"><p>A reader leaves a comment here.</p>\
         </div></div></body></html>"
    );
    let linked_data_only =
        format!("<html><head><title>Title</title>{JSON_LD}</head><body></body></html>");
    for (page, kept) in [
        (article, "First paragraph"),
        (linked_data_only, "body from the linked data"),
    ] {
        for format in [Format::Txt, Format::Markdown] {
            let (libxml2, rusty) = both(&Input::text(&page), format);
            assert!(libxml2.contains(kept), "{libxml2}");
            assert_eq!(rusty, libxml2);
        }
    }
    let options = Options::new().fast(true).parser(Parser::RustyXml).build();
    assert_eq!(options.limits.parser, Parser::RustyXml);
}

#[test]
fn rusty_xml_decodes_bytes_once() {
    let page: &[u8] = b"<html><head><meta charset=\"windows-1252\"><title>T</title></head><body><article>\
        <p>The caf\xe9 served a cr\xe8me br\xfbl\xe9e that \x93everyone\x94 in the town talked about.</p>\
        <p>Nobody had expected it, and the queue reached the corner of the street by noon.</p>\
        </article></body></html>";
    let (libxml2, rusty) = both(&Input::bytes(page), Format::Txt);
    assert!(libxml2.contains("caf\u{e9}"), "{libxml2}");
    assert_eq!(rusty, libxml2);
}

#[test]
fn rusty_xml_batch_matches_single() {
    let extractor = Options::new().fast(true).parser(Parser::RustyXml).build();
    let pages: Vec<String> = (0..8)
        .map(|index| PAGE.replace("First paragraph", &format!("Paragraph {index}")))
        .collect();
    let single = |page: &String, call: &Call<'_>| extractor.extract(&Input::text(page), call);

    let mut results = Vec::new();
    let end = extractor.extract_batch(
        pages.iter().enumerate(),
        BatchOptions::new(NonZeroUsize::new(4).unwrap()),
        &Call::default(),
        |(_, page): (usize, &String), call: &Call<'_>| single(page, call),
        |index, result| results.push((index, result)),
    );
    results.sort_by_key(|(index, _)| *index);

    let expected: Vec<_> = pages
        .iter()
        .enumerate()
        .map(|(index, page)| (index, Ok(single(page, &Call::default()))))
        .collect();
    assert_eq!(end, Ok(BatchEnd::Completed));
    assert!(
        expected
            .iter()
            .all(|(_, result)| matches!(result, Ok(Ok(_))))
    );
    assert_eq!(results, expected);
}
