//! `Parser::RustyXml` against the default parser.

use super::*;
use crate::cancel::{CHECK_INTERVAL, CancelToken, CheckTrip, assert_every_check_stops};
use crate::dom::dump;

fn limits(parser: Parser) -> ParseLimits {
    ParseLimits {
        parser,
        ..ParseLimits::default()
    }
}

fn document(html: &str, parser: Parser) -> Result<Tree, ExtractError> {
    parse_document(html, &limits(parser), &Call::default())
}

fn fragment(html: &str, parser: Parser) -> Result<Tree, ExtractError> {
    parse_fragment(html, &limits(parser), &Call::default())
}

/// The `parse_document` dumps of the default parser and of `rusty_xml`.
fn both(html: &str) -> (String, String) {
    (
        dump(&document(html, Parser::Libxml2).unwrap()),
        dump(&document(html, Parser::RustyXml).unwrap()),
    )
}

const COMMON: [&str; 8] = [
    "<p>one<p>two<ul><li>a<li>b</ul>",
    "<table><tr><td>a</td><td>b<tr><td>c</table>after",
    "<input disabled value><div hidden data-x xml:lang=en xlink:href=u>d</div>",
    "<div id=a id=b CLASS=c>x</div>",
    "<!DOCTYPE html><!-- c --><html><head><title>T</title></head><body><?pi x?>y</body></html>",
    "<p>a\r\nb\rc</p>\r\n<pre>\r\n d</pre>",
    "<head><meta charset=utf-8></head> <body> <b>bold</b> tail </body>",
    "text &amp; &eacute; <br/> more <span/> end",
];

#[test]
fn same_tree_on_common_markup() {
    for html in COMMON {
        let (libxml2, rusty) = both(html);
        assert_eq!(rusty, libxml2, "{html:?}");
    }
}

#[test]
fn same_fragment_on_common_markup() {
    for html in COMMON {
        let libxml2 = fragment(html, Parser::Libxml2).map(|tree| dump(&tree));
        let rusty = fragment(html, Parser::RustyXml).map(|tree| dump(&tree));
        assert_eq!(rusty, libxml2, "{html:?}");
    }
}

const VOID_SOURCE: &str = "<video><source src=a><p>x</p></video>";

#[test]
fn fragment_uses_the_selected_parser() {
    assert_eq!(
        dump(&fragment(VOID_SOURCE, Parser::RustyXml).unwrap()),
        "div\n  video\n    source src=\"a\"\n    p\n      #text \"x\"\n"
    );
    assert_eq!(
        dump(&fragment(VOID_SOURCE, Parser::Libxml2).unwrap()),
        "div\n  video\n    source src=\"a\"\n      p\n        #text \"x\"\n"
    );
}

#[test]
fn empty_input_is_rejected_alike() {
    for html in ["", "   ", "<!-- c -->", "<!DOCTYPE html>"] {
        let libxml2 = document(html, Parser::Libxml2).map(|tree| dump(&tree));
        let rusty = document(html, Parser::RustyXml).map(|tree| dump(&tree));
        assert_eq!(rusty, libxml2, "{html:?}");
    }
}

#[test]
fn boms_are_stripped_once() {
    for html in ["\u{feff}<p>x</p>", "\u{feff}\u{feff}<p>x</p>"] {
        let (libxml2, rusty) = both(html);
        assert_eq!(rusty, libxml2, "{html:?}");
    }
}

#[test]
fn unread_script_text_is_dropped() {
    let html = "<head><style>a{}</style><script>var a;</script>\
                <script type=application/ld+json>{}</script></head><body><script/>t<p>x</p></body>";
    let parse = |parser| {
        let limits = ParseLimits {
            drop_script_text: true,
            ..limits(parser)
        };
        let tree = parse_document(html, &limits, &Call::default()).unwrap();
        (tree.dropped_script_text, dump(&tree))
    };
    let libxml2 = parse(Parser::Libxml2);
    assert!(libxml2.0);
    assert_eq!(parse(Parser::RustyXml), libxml2);
}

#[test]
fn void_source_follows_libxml2_2_15() {
    let (libxml2, rusty) = both(VOID_SOURCE);
    // The one element passed in is the root.
    assert_eq!(rusty, "video\n  source src=\"a\"\n  p\n    #text \"x\"\n");
    assert_eq!(
        libxml2,
        "video\n  source src=\"a\"\n    p\n      #text \"x\"\n"
    );
}

#[test]
fn nul_in_text_is_dropped() {
    assert_eq!(
        dump(&document("<p>a\0b</p>", Parser::Libxml2).unwrap()),
        "p\n  #text \"a\u{FFFD}b\"\n"
    );
    assert_eq!(
        dump(&document("<p>a\0b</p>", Parser::RustyXml).unwrap()),
        "p\n  #text \"ab\"\n"
    );
}

/// The `parse_document` result of both parsers under `limits`, asserted equal.
fn same_result(html: &str, limits: ParseLimits) -> Result<String, ExtractError> {
    let parse = |parser| {
        let limits = ParseLimits { parser, ..limits };
        parse_document(html, &limits, &Call::default()).map(|tree| dump(&tree))
    };
    let libxml2 = parse(Parser::Libxml2);
    assert_eq!(parse(Parser::RustyXml), libxml2);
    libxml2
}

fn too_large(limit: TreeLimit) -> ExtractError {
    ExtractError::Rejected(Rejection::TreeTooLarge(limit))
}

#[test]
fn tag_attribute_limit_matches() {
    // The tag sits under `html` and `body`: at depth 3, then at depth 256.
    for wrappers in [0, 253] {
        let page = |count: usize| {
            let attributes: String = (0..count).map(|index| format!(" a{index}=v")).collect();
            format!(
                "<html><body>{}<div{attributes}>x</div>",
                "<div>".repeat(wrappers)
            )
        };
        let kept = same_result(&page(1_000), ParseLimits::default()).unwrap();
        assert!(kept.contains("a999=\"v\""), "{wrappers} wrappers");
        assert_eq!(
            same_result(&page(1_001), ParseLimits::default()),
            Err(too_large(TreeLimit::TagAttributes)),
            "{wrappers} wrappers"
        );
    }
}

#[test]
fn max_nodes_matches() {
    let limits = ParseLimits {
        max_nodes: Some(10),
        ..ParseLimits::default()
    };
    // `html` and `body` are two of the elements.
    let page = |elements: usize| format!("<html><body>{}", "<br>".repeat(elements - 2));
    assert!(same_result(&page(10), limits).is_ok());
    assert_eq!(
        same_result(&page(11), limits),
        Err(too_large(TreeLimit::MaxNodes))
    );
}

#[test]
fn attribute_budget_matches() {
    let limits = ParseLimits {
        max_nodes: Some(10),
        ..ParseLimits::default()
    };
    let page = |count: usize| {
        let attributes: String = (0..count).map(|index| format!(" a{index}=v")).collect();
        format!("<div{attributes}>x</div>")
    };
    assert!(same_result(&page(100), limits).is_ok());
    assert_eq!(
        same_result(&page(101), limits),
        Err(too_large(TreeLimit::MaxNodes))
    );
}

#[test]
fn depth_cut_matches() {
    let html = format!("{}{}<p>x</p>", "<div>".repeat(300), "</div>".repeat(300));
    let nested = format!("{}<p>x</p>", "<div>".repeat(300));
    for max_depth in [0, 1, 3, 256] {
        let limits = ParseLimits {
            max_depth,
            ..ParseLimits::default()
        };
        for html in [&html, &nested] {
            let result = same_result(html, limits);
            assert_eq!(result.is_ok(), max_depth > 0, "{max_depth}: {result:?}");
        }
    }
}

#[test]
fn depth_cut_tag_attributes_count_toward_the_budget() {
    let limits = ParseLimits {
        max_depth: 3,
        max_nodes: Some(10),
        ..ParseLimits::default()
    };
    // The second `div` is the tag the depth cut drops; the budget is 100.
    let html = format!("<html><body><div><div{}>x", attributes(101));
    assert_eq!(
        same_result(&html, limits),
        Err(too_large(TreeLimit::MaxNodes))
    );
}

#[test]
fn cancelled_call_is_reported() {
    let token = CancelToken::new();
    token.cancel();
    let result = parse_document(
        "<p>x</p>",
        &limits(Parser::RustyXml),
        &Call::default().cancel(&token),
    );
    assert_eq!(result.map(|tree| dump(&tree)), Err(ExtractError::Cancelled));
}

#[test]
fn every_check_stops_the_parse() {
    let html = "<p>x</p>".repeat(2_000);
    let checks = assert_every_check_stops(|call| {
        parse_document(&html, &limits(Parser::RustyXml), call).map(|tree| tree.len())
    });
    // More than the check on entry: the parse itself is polled.
    assert!(checks > 1, "{checks}");
}

/// The number of cancellation checks one `rusty_xml` parse of `html` makes.
fn checks_of(html: &str) -> usize {
    let counting = CheckTrip::counting();
    let _ = parse_document(
        html,
        &limits(Parser::RustyXml),
        &Call::default().trip(&counting),
    );
    counting.checks()
}

#[test]
fn run_of_unmatched_end_tags_is_polled() {
    let checks = checks_of(&"</x>".repeat(262_144));
    assert!(checks >= 32, "{checks}");
}

#[test]
fn inside_of_a_long_comment_is_polled() {
    let checks = checks_of(&format!("<p>x<!--{}", "-x".repeat(524_288)));
    assert!(checks >= 32, "{checks}");
}

#[test]
fn run_of_elements_is_polled_per_callback() {
    let checks = checks_of(&"<p>".repeat(30_000));
    assert!(checks >= 100, "{checks}");
}

fn attributes(count: usize) -> String {
    (0..count).map(|index| format!(" a{index}=v")).collect()
}

#[test]
fn end_tag_attributes_are_not_limited() {
    let html = format!("<p>x</p{}>", attributes(1_001));
    assert_eq!(
        document(&html, Parser::Libxml2).map(|tree| dump(&tree)),
        Err(too_large(TreeLimit::TagAttributes))
    );
    assert_eq!(
        document(&html, Parser::RustyXml).map(|tree| dump(&tree)),
        Ok("p\n  #text \"x\"\n".to_owned())
    );
}

#[test]
fn discarded_tag_attributes_leave_the_budget() {
    // The budget is 100 kept attributes; each page carries 120 on tags that are not kept.
    let repeated = |tag: &str| format!("<{tag}{}>", attributes(60)).repeat(2);
    let pages = [
        format!("<body><p>x</p>{}", repeated("body")),
        format!("<html><body><p>x</p>{}", repeated("html")),
        // Cut off by the end of input.
        format!("<html><body><p>x</p><div{}", attributes(120)),
    ];
    for html in pages {
        let parse = |parser| {
            let limits = ParseLimits {
                max_nodes: Some(10),
                ..limits(parser)
            };
            parse_document(&html, &limits, &Call::default()).map(|tree| dump(&tree))
        };
        assert_eq!(
            parse(Parser::Libxml2),
            Err(too_large(TreeLimit::MaxNodes)),
            "{html}"
        );
        assert!(parse(Parser::RustyXml).is_ok(), "{html}");
    }
}

#[test]
fn wide_tag_over_the_budget_is_a_tag_attribute_rejection() {
    let html = format!("<html><body><p{}>text</p>", attributes(1_001));
    let parse = |parser| {
        let limits = ParseLimits {
            max_nodes: Some(50),
            ..limits(parser)
        };
        parse_document(&html, &limits, &Call::default()).map(|tree| dump(&tree))
    };
    assert_eq!(parse(Parser::Libxml2), Err(too_large(TreeLimit::MaxNodes)));
    assert_eq!(
        parse(Parser::RustyXml),
        Err(too_large(TreeLimit::TagAttributes))
    );
}

#[test]
fn first_failure_is_the_one_reported() {
    let wide = format!("<p{}>", attributes(1_001));
    // Trips the call at the last check of a parse with `elements` elements before the wide tag.
    let at_last_check = |elements: usize| {
        let html = format!("{}{wide}", "<br>".repeat(elements));
        let trip = CheckTrip::at(checks_of(&html));
        parse_document(
            &html,
            &limits(Parser::RustyXml),
            &Call::default().trip(&trip),
        )
        .map(|tree| tree.len())
    };
    // For one element count the periodic check falls right after the tag is refused, so the call
    // is cancelled with the rejection already recorded.
    assert!(
        (0..CHECK_INTERVAL)
            .any(|elements| at_last_check(elements) == Err(too_large(TreeLimit::TagAttributes)))
    );
}

#[test]
fn long_names_are_cut() {
    // `é` would end at byte 101: the default parser skips it and keeps the `b` after it.
    let prefix = "a".repeat(99);
    let (libxml2, rusty) = both(&format!("<{prefix}éb>x"));
    assert_eq!(libxml2, format!("{prefix}b\n  #text \"x\"\n"));
    assert_eq!(rusty, format!("{prefix}\n  #text \"x\"\n"));
}
