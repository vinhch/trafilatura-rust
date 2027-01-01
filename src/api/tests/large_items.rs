//! Input past libxml2's 10,000,000-byte cap on one item is kept (D-44): upstream loses the item
//! and what follows it.

use super::*;

/// Past the cap by 1%: upstream still keeps a text node, script or comment one byte past it.
const ITEM_BYTES: usize = 10_100_000;

const TAIL: &str = "TAILMARK paragraph with enough words to be kept as text too.";

/// A page with each kind of item, longer than the cap, before `TAIL`.
fn keeps_what_follows(parser: Parser) {
    let big = "x".repeat(ITEM_BYTES);
    let items = [
        ("text", format!("<p>{big}</p>")),
        ("script", format!("<script>{big}</script>")),
        ("comment", format!("<!--{big}-->")),
        (
            "attribute",
            format!("<p>See <a href=\"https://example.org/{big}\">this page</a> for more.</p>"),
        ),
    ];
    let extractor = Options::new()
        .fast(true)
        .format(Format::Markdown)
        .links(true)
        .parser(parser)
        .build();
    for (kind, item) in items {
        let html = format!(
            "<html><body><article><p>Intro paragraph with enough words to be kept as text.</p>\
             {item}<p>{TAIL}</p></article></body></html>"
        );
        let text = extractor
            .extract(&Input::text(&html), &Call::default())
            .unwrap();
        assert!(text.contains(TAIL), "{kind}: the tail is lost");
        // a script and a comment are never output
        if matches!(kind, "text" | "attribute") {
            assert!(text.contains(&big), "{kind}: the item is cut");
        }
    }
}

#[test]
fn items_past_the_libxml2_cap_are_kept() {
    keeps_what_follows(Parser::Libxml2);
}

#[cfg(feature = "rusty_xml")]
#[test]
fn items_past_the_libxml2_cap_are_kept_by_rusty_xml() {
    keeps_what_follows(Parser::RustyXml);
}
