//! The 512 KiB stack tests of the output walks.

use super::{text_of, xml};
use crate::cancel::Call;
use crate::dom::{AttrValue, LocalName, MAX_DEPTH, Tree};
use crate::error::{ExtractError, Rejection, TreeLimit};
use crate::html_processing::build_html_output;
use crate::xml::control::remove_blank_text;
use crate::xml::xml_to_text;

type Level = (
    &'static str,
    &'static [(&'static str, &'static str)],
    Option<&'static str>,
);

/// A chain of `levels` nested elements, each with the name, attributes and text `level` gives.
fn chain(levels: usize, level: impl Fn(usize) -> Level) -> Tree {
    let make_attrs = |attrs: &[(&str, &str)]| -> Box<[(LocalName, AttrValue)]> {
        attrs
            .iter()
            .map(|(key, value)| (LocalName::from(*key), AttrValue::from(*value)))
            .collect()
    };
    let (name, attrs, text) = level(0);
    let mut tree = Tree::new(LocalName::from(name), make_attrs(attrs));
    let mut parent = tree.root();
    tree.node_mut(parent).text = text.map(Into::into);
    for index in 1..levels {
        let (name, attrs, text) = level(index);
        parent = tree.add_child(parent, LocalName::from(name), make_attrs(attrs));
        tree.node_mut(parent).text = text.map(Into::into);
    }
    tree
}

/// `(length, "- " count, "x" count, "[" count, "]" count)` of the output.
type Counts = (usize, usize, usize, usize, usize);

/// `(length, "<ul>", "<li>", "<strong>", "<a " and "x" counts)` of the HTML output.
type HtmlCounts = (usize, usize, usize, usize, usize, usize);

/// A shape of the depth test: its name, its level at an index, the levels its expected text has in
/// TXT and in Markdown, whether one level more is rejected in each, the counts for both text modes
/// and the counts of the HTML output.
type Shape = (
    &'static str,
    fn(usize) -> Level,
    [usize; 2],
    [bool; 2],
    [Counts; 2],
    HtmlCounts,
);

fn html_counts(html: &str) -> HtmlCounts {
    (
        html.chars().count(),
        html.matches("<ul>").count(),
        html.matches("<li>").count(),
        html.matches("<strong>").count(),
        html.matches("<a ").count(),
        html.matches('x').count(),
    )
}

fn counts(text: &str) -> Counts {
    (
        text.chars().count(),
        text.matches("- ").count(),
        text.matches('x').count(),
        text.matches('[').count(),
        text.matches(']').count(),
    )
}

#[test]
fn output_deep_nesting_fits_512k_stack() {
    // one tree per shape, on the smallest stack a host may give its threads, in a debug build. The
    // recursive parts of the text walks (the inline walk, and the formatting passes in Markdown) run
    // at `MAX_DEPTH` steps and reject the next one (D-32). The output walk and the HTML builder are
    // iterative and run past that depth.
    let levels = MAX_DEPTH + 16;
    let text_levels = MAX_DEPTH + 1;
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || {
            let shapes: [Shape; 4] = [
                (
                    "list > item",
                    |index| {
                        if index % 2 == 0 {
                            ("list", &[], None)
                        } else {
                            ("item", &[], Some("x"))
                        }
                    },
                    [text_levels; 2],
                    [false, true],
                    // oracle: for fmt in (False, True): t = xml.xmltotxt(nest(kinds), fmt); (len(t), t.count("- "), t.count("x"), t.count("["), t.count("]")), with nest building 257 nested SubElement levels: a list at the even ones, an item with text x at the odd ones
                    [(16767, 128, 128, 0, 0), (16768, 128, 128, 0, 0)],
                    // oracle: for the same nest(kinds): out = build_html_output(doc, False) with doc.body = nest(kinds); (len(out), out.count("<ul>"), out.count("<li>"), out.count("<strong>"), out.count("<a "), out.count("x"))
                    (2613, 135, 136, 0, 0, 136),
                ),
                (
                    "hi chain",
                    |_| ("hi", &[("rend", "#b")], Some("x")),
                    [text_levels; 2],
                    [true, true],
                    // oracle: the same counts for 257 nested hi rend="#b", each with text x
                    [(257, 0, 257, 0, 0), (1285, 0, 257, 0, 0)],
                    // oracle: the same html counts for the hi chain
                    (4909, 0, 0, 271, 0, 272),
                ),
                (
                    "ref in hi",
                    |index| {
                        if index % 2 == 0 {
                            ("hi", &[("rend", "#b")], Some("x"))
                        } else {
                            ("ref", &[("target", "u")], Some("x"))
                        }
                    },
                    [text_levels; 2],
                    [true, true],
                    // oracle: the same counts for 257 levels, hi rend="#b" at the even ones and ref target="u" at the odd ones, each with text x
                    [(1151, 0, 257, 128, 128), (1667, 0, 257, 128, 128)],
                    // oracle: the same html counts for ref in hi
                    (4773, 0, 0, 135, 136, 272),
                ),
                (
                    "quote chain",
                    |_| ("quote", &[], Some("x")),
                    [text_levels; 2],
                    [false, true],
                    // oracle: the same counts for 257 nested quote elements, each with text x
                    [(513, 0, 257, 0, 0), (66820, 0, 257, 0, 0)],
                    // oracle: the same html counts for 272 nested quote elements, each with text x
                    (7077, 0, 0, 0, 0, 272),
                ),
            ];
            for (name, level, accepted, rejects, expected, expected_html) in shapes {
                for (mode, include_formatting) in [false, true].into_iter().enumerate() {
                    let (accepted, expected) = (accepted[mode], expected[mode]);
                    let mut tree = chain(accepted, level);
                    let text = text_of(&mut tree, include_formatting);
                    assert_eq!(
                        counts(&text),
                        expected,
                        "{name}, formatting {include_formatting}"
                    );
                    if rejects[mode] {
                        // one level more is one step past `MAX_DEPTH`
                        let mut tree = chain(accepted + 1, level);
                        let root = tree.root();
                        assert_eq!(
                            xml_to_text(
                                &mut tree,
                                Some(root),
                                include_formatting,
                                None,
                                &Call::default()
                            )
                            .err(),
                            Some(ExtractError::Rejected(Rejection::TreeTooLarge(
                                TreeLimit::RecursionDepth
                            ))),
                            "{name}, formatting {include_formatting}, past the limit"
                        );
                    } else {
                        // no recursion: far past `MAX_DEPTH`
                        let mut tree = chain(3_000, level);
                        assert!(!text_of(&mut tree, include_formatting).is_empty(), "{name}");
                    }
                }
                let mut tree = chain(levels, level);
                let root = tree.root();
                let html =
                    build_html_output(&mut tree, root, None, None, &Call::default()).unwrap();
                assert_eq!(html_counts(&html), expected_html, "{name}, html");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn remove_blank_text_deep_nesting_fits_512k_stack() {
    // MAX_DEPTH + 16 levels, each with a blank text before its child, on the smallest stack a host
    // may give its threads, in a debug build.
    let levels = MAX_DEPTH + 16;
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || {
            let source = format!(
                "{}<d/>{}",
                "<d> ".repeat(levels - 1),
                "</d>".repeat(levels - 1)
            );
            let mut tree = xml(&source);
            let root = tree.root();
            remove_blank_text(&mut tree, root, &Call::default()).unwrap();
            assert_eq!(
                tree.tostring(root, false, false),
                format!(
                    "{}<d/>{}",
                    "<d>".repeat(levels - 1),
                    "</d>".repeat(levels - 1)
                )
            );
        })
        .unwrap()
        .join()
        .unwrap();
}
