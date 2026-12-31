//! Text of 15 to 33 bytes, around the 16-byte inline limit of the stored strings, through the parse.

use super::super::ParseLimits;
use super::super::fromstring::fromstring;
use crate::cancel::Call;
use crate::dom::{NodeId, Tree};

/// Every `text` and `tail` of the tree below `id`, in document order.
fn collect_texts(tree: &Tree, id: NodeId, out: &mut Vec<String>) {
    let node = tree.node(id);
    out.extend(node.text.as_deref().map(str::to_owned));
    let mut child = tree.first_child(id);
    while let Some(current) = child {
        collect_texts(tree, current, out);
        child = tree.node(current).next_sibling();
    }
    out.extend(node.tail.as_deref().map(str::to_owned));
}

fn texts_of(tree: &Tree, id: NodeId) -> Vec<String> {
    let mut out = Vec::new();
    collect_texts(tree, id, &mut out);
    out
}

#[test]
fn text_lengths_round_trip_through_parse() {
    for len in [15, 16, 17, 32, 33] {
        let run = "a".repeat(len);
        let blank = " ".repeat(len);
        let cases = [
            (format!("<p>{run}</p>"), vec![run.clone()]),
            (
                format!("<p>x<b>y</b>{run}</p>"),
                vec!["x".to_owned(), "y".to_owned(), run.clone()],
            ),
            (format!("<html> {run}"), vec![" ".to_owned(), run.clone()]),
            (
                format!("<html>{blank}<p>x</p>"),
                vec![blank.clone(), "x".to_owned()],
            ),
            (format!("<head> {run}"), vec![" ".to_owned(), run]),
            (
                format!("<head>{blank}<p>x</p>"),
                vec![blank, "x".to_owned()],
            ),
        ];
        for (html, expected) in cases {
            let mut tree = fromstring(&html, &ParseLimits::default(), &Call::default()).unwrap();
            let root = tree.root();
            assert_eq!(texts_of(&tree, root), expected, "{html:?}");
            let copy = tree.copy(root, &Call::default()).unwrap();
            assert_eq!(texts_of(&tree, copy), expected, "copy of {html:?}");
        }
    }
}

#[test]
fn blank_prefixed_long_text_splits_the_same() {
    let run = "é".repeat(40);
    let tree = fromstring(
        &format!("<html>  {run}"),
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    assert_eq!(texts_of(&tree, tree.root()), ["  ".to_owned(), run]);
}
