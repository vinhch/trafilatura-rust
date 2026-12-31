//! `Parser::RustyXml` against the default parser.

use super::*;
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
        dump(&document("<p>a\0b</p>", Parser::RustyXml).unwrap()),
        "p\n  #text \"ab\"\n"
    );
}
