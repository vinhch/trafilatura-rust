//! The stack contract: `extract`, `bare_extraction` and `html2txt` fit a 512 KiB thread in a debug
//! build on input nested past the depth bound, one shape at a time, so every recursive walk the
//! pipeline reaches runs at its bound. The recall pages put a frame around the shape that triggers
//! the script-text rerun.

use super::*;
use crate::cancel::Call;
use crate::dom::MAX_DEPTH;
use crate::error::{Rejection, TreeLimit};
use crate::settings::Focus;
use std::sync::atomic::{AtomicUsize, Ordering};

/// The smallest stack a host may give a thread; the contract's bound.
const STACK_BYTES: usize = 512 * 1024;

/// Past the depth the parser keeps, so the walks run at their bound.
const LEVELS: usize = MAX_DEPTH + 16;

/// The formats that walk the tree on the way out.
pub(crate) const TREE_FORMATS: [Format; 7] = [
    Format::Txt,
    Format::Markdown,
    Format::Xml,
    Format::XmlTei,
    Format::Json,
    Format::Csv,
    Format::Html,
];

/// One recursive shape of the input. Each level carries text.
#[derive(Clone, Copy, Debug)]
enum Shape {
    Div,
    /// `ul > li`: nested lists.
    List,
    Blockquote,
    /// `table > tr > td`: nested tables in cells.
    Table,
    /// `b` and `i` alternate: inline emphasis, which becomes `hi`.
    Emphasis,
    /// `b` and `a` alternate: a link inside emphasis inside a link.
    Reference,
}

const SHAPES: [Shape; 6] = [
    Shape::Div,
    Shape::List,
    Shape::Blockquote,
    Shape::Table,
    Shape::Emphasis,
    Shape::Reference,
];

impl Shape {
    /// The open tag of `level` and the close tag that matches it.
    fn tags(self, level: usize) -> (String, &'static str) {
        match self {
            Shape::Div => ("<div>".to_owned(), "</div>"),
            Shape::List => ("<ul><li>".to_owned(), "</li></ul>"),
            Shape::Blockquote => ("<blockquote>".to_owned(), "</blockquote>"),
            Shape::Table => ("<table><tr><td>".to_owned(), "</td></tr></table>"),
            Shape::Emphasis if level.is_multiple_of(2) => ("<b>".to_owned(), "</b>"),
            Shape::Emphasis => ("<i>".to_owned(), "</i>"),
            Shape::Reference if level.is_multiple_of(2) => ("<b>".to_owned(), "</b>"),
            Shape::Reference => (format!("<a href=\"https://example.org/{level}\">"), "</a>"),
        }
    }
}

/// `levels` nested copies of `shape`, each with its own sentence of text, closed innermost first.
fn nest(shape: Shape, levels: usize) -> String {
    let mut html = String::new();
    let mut closing = Vec::with_capacity(levels);
    for level in 0..levels {
        let (open, close) = shape.tags(level);
        html.push_str(&open);
        html.push_str(&format!(" Level {level} keeps this sentence of prose. "));
        closing.push(close);
    }
    for close in closing.iter().rev() {
        html.push_str(close);
    }
    html
}

/// One input page and the options its extraction runs with.
struct Page {
    name: String,
    html: String,
    /// The recall frame: `Focus::Recall` and the default `drop_script_text`.
    recall: bool,
}

impl Page {
    /// The options of this page for `format`. With metadata off, `drop_script_text` is on, which
    /// the recall frame needs for its script-text rerun (`api.rs`, `Options::build`).
    fn extractor(&self, format: Format, fast: bool) -> Extractor {
        Options::new()
            .fast(fast)
            .format(format)
            .focus(if self.recall {
                Focus::Recall
            } else {
                Focus::Balanced
            })
            .with_metadata(!self.recall)
            .formatting(true)
            .links(true)
            .tables(true)
            .images(true)
            .build()
    }
}

/// Each shape as a plain page, and the same shape inside the `recall_page` frame of
/// `tests/measure/mod.rs`: a form, an aside, a `div` before the shape, and a bare `script` after it.
fn pages() -> Vec<Page> {
    let mut pages = Vec::new();
    for shape in SHAPES {
        pages.push(Page {
            name: format!("{shape:?}"),
            html: format!(
                "<html><head><title>Deep page</title></head><body>{}</body></html>",
                nest(shape, LEVELS)
            ),
            recall: false,
        });
        let html = format!(
            "<html><head><title>Deep page</title></head><body>\
             <form><aside><p>Short aside paragraph here.</p></aside>\
             <div>{}</div></form><div>{}</div><script>{}</script><div>{}</div></body></html>",
            "Form body sentence with several words in it. ".repeat(8),
            "Outside text that is part of the page as well. ".repeat(3),
            "var a = 1;".repeat(4),
            nest(shape, LEVELS),
        );
        // the frame's script is not a type upstream reads, so the parse drops its text; it comes
        // before the shape, because the parser stops at the depth bound and reads nothing past it
        let page = Page {
            name: format!("{shape:?} in the recall frame"),
            html,
            recall: true,
        };
        pages.push(page);
    }
    pages
}

/// Runs `check` on a thread with the contract's stack, and rethrows what it panicked with.
pub(crate) fn on_small_stack(check: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
}

/// Every deep page in every tree format on `parser`, on a 512 KiB stack.
fn extract_deep_pages(parser: Parser, fast: bool) {
    on_small_stack(move || {
        for page in pages() {
            for format in TREE_FORMATS {
                let reruns = AtomicUsize::new(0);
                let mut extractor = page.extractor(format, fast);
                extractor.limits.parser = parser;
                let result = extractor.extract(
                    &Input::text(&page.html),
                    &Call::default().count_reruns(&reruns),
                );
                // upstream slow mode raises on these pages too: its XML-TEI reparse stops at 256 levels
                if !fast
                    && format == Format::XmlTei
                    && matches!(
                        page.name.as_str(),
                        "List"
                            | "Blockquote"
                            | "Emphasis"
                            | "Emphasis in the recall frame"
                            | "Reference"
                    )
                {
                    let too_deep = Rejection::TreeTooLarge(TreeLimit::XmlDepth);
                    assert_eq!(
                        result,
                        Err(ExtractError::Rejected(too_deep)),
                        "{}",
                        page.name
                    );
                    continue;
                }
                let text =
                    result.unwrap_or_else(|error| panic!("{}, {format:?}: {error:?}", page.name));
                assert!(!text.is_empty(), "{}, {format:?}: empty output", page.name);
                // upstream slow mode keeps this many levels of the framed quotes, in every format.
                // Balanced focus (the plain page) takes readability's result, which keeps the quotes
                // nested. Recall focus (this page) skips readability when the own extraction passes
                // ten times `min_extracted_size`, so the quotes stay flat
                if !fast && page.name == "Blockquote in the recall frame" {
                    assert_eq!(text.matches("Level ").count(), 253, "{format:?}");
                }
                if page.recall {
                    // `extract` runs `bare_extraction_pass` once outside the rerun (one call chain:
                    // `internal_extraction`, `bare_extraction`), so one count is the whole rerun.
                    // XmlTei forces metadata (`settings.rs`), which keeps the script text on the
                    // first parse and frees it after the metadata, so every format reruns.
                    let expected = 1;
                    assert_eq!(
                        reruns.load(Ordering::SeqCst),
                        expected,
                        "{} {format:?}",
                        page.name
                    );
                }
            }
        }
    });
}

#[test]
fn extract_deep_html_fits_512k_stack() {
    extract_deep_pages(Parser::Libxml2, true);
}

#[cfg(feature = "rusty_xml")]
#[test]
fn extract_deep_html_rusty_xml_fits_512k_stack() {
    extract_deep_pages(Parser::RustyXml, true);
}

#[test]
fn slow_mode_deep_page_fits_512k_stack() {
    extract_deep_pages(Parser::Libxml2, false);
    #[cfg(feature = "rusty_xml")]
    extract_deep_pages(Parser::RustyXml, false);
}

#[test]
fn bare_extraction_deep_html_fits_512k_stack() {
    on_small_stack(|| {
        for page in pages() {
            let reruns = AtomicUsize::new(0);
            let document = page
                .extractor(Format::Python, true)
                .bare_extraction(
                    &Input::text(&page.html),
                    &Call::default().count_reruns(&reruns),
                )
                .unwrap_or_else(|error| panic!("{}: {error:?}", page.name));
            assert!(
                document
                    .text
                    .as_deref()
                    .is_some_and(|text| !text.is_empty()),
                "{}: empty text",
                page.name
            );
            if page.recall {
                // Python output keeps the script text on no pass, so a recall page takes its one rerun.
                assert_eq!(reruns.load(Ordering::SeqCst), 1, "{}", page.name);
            }
        }
    });
}

/// Slow mode keeps the nested quotes that fast mode flattens: every level the parser keeps gets its
/// prefix, and the output walk has no depth limit of its own. XML-TEI rejects the page at the
/// reparse, as upstream does.
#[test]
fn slow_mode_deep_blockquote_outcomes_fit_512k_stack() {
    on_small_stack(|| {
        let page = pages()
            .into_iter()
            .find(|page| page.name == "Blockquote")
            .unwrap();
        let input = Input::text(&page.html);
        // oracle: extract(page, output_format=f, fast=False, with_metadata=True, include_formatting=True,
        // include_links=True, include_images=True, include_tables=True) for f = "txt", "markdown"
        // and "csv": 254 quote lines, one level deeper each
        let quotes: Vec<String> = (0..254)
            .map(|level| {
                format!(
                    "{}Level {level} keeps this sentence of prose.",
                    "> ".repeat(level + 1)
                )
            })
            .collect();
        let quotes = quotes.join(" \n");
        let call = Call::default().max_date("2027-01-02");
        for format in TREE_FORMATS {
            let result = page.extractor(format, false).extract(&input, &call);
            match format {
                Format::Txt | Format::Markdown => {
                    let expected = format!(
                        "---\ntitle: Deep page\nfingerprint: a731efcef87e7feb\n\
                         filedate: \"2027-01-02\"\n---\n{quotes}"
                    );
                    assert_eq!(result, Ok(expected), "{format:?}");
                }
                Format::Csv => {
                    let field = format!("\t\"{quotes}\n\"\t");
                    assert!(result.is_ok_and(|text| text.contains(&field)), "{format:?}");
                }
                Format::XmlTei => {
                    let too_deep = Rejection::TreeTooLarge(TreeLimit::XmlDepth);
                    assert_eq!(result, Err(ExtractError::Rejected(too_deep)), "{format:?}");
                }
                _ => assert!(result.is_ok_and(|text| !text.is_empty()), "{format:?}"),
            }
        }
        let document = page
            .extractor(Format::Python, false)
            .bare_extraction(&input, &call)
            .unwrap();
        assert_eq!(document.text, Some(quotes + "\n"));
    });
}

#[test]
fn html2txt_deep_html_fits_512k_stack() {
    on_small_stack(|| {
        for page in pages() {
            for clean in [true, false] {
                let text = html2txt(&Input::text(&page.html), clean, &Call::default())
                    .unwrap_or_else(|error| panic!("{}, clean {clean}: {error:?}", page.name));
                assert!(!text.is_empty(), "{}, clean {clean}: empty text", page.name);
            }
        }
    });
}
