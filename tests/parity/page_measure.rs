//! The recall-escalation page measure: `html2txt_len` against `html2txt_tree` on every corpus page,
//! at each state of the tree the gate in `trafilatura_sequence` can see.

use std::collections::HashSet;

use trafilatura_rust::__internals::{
    HtmlInput, MAX_FILE_SIZE, NodeId, ParseLimits, RAW_TREE_PRUNE_XPATH,
    REMOVE_COMMENTS_AND_LISTS_XPATH, Tree, extract_metadata, forum_thread_page, html2txt_len,
    html2txt_tree, load_html, prune_unwanted_nodes,
};
use trafilatura_rust::{Call, ExtractError, Rejection};

use super::load_corpus;

/// A page measure that differs: (page id, stage, `html2txt_len`, `html2txt_tree` length).
type Mismatch = (String, &'static str, usize, usize);

fn compare(tree: &mut Tree, root: NodeId, id: &str, stage: &'static str, out: &mut Vec<Mismatch>) {
    let call = Call::default();
    let len = html2txt_len(tree, root, &call).unwrap();
    let oracle = html2txt_tree(tree, root, true, &call)
        .unwrap()
        .chars()
        .count();
    if len != oracle {
        out.push((id.to_string(), stage, len, oracle));
    }
}

#[test]
fn page_measure_matches_html2txt_tree() {
    let Some((_, upstream, index)) = load_corpus() else {
        return;
    };
    let call = Call::default();
    let mut mismatches = Vec::new();
    let mut compared = 0;
    for entry in index["pages"].as_array().unwrap() {
        let id = entry["id"].as_str().unwrap();
        let bytes = std::fs::read(upstream.join(entry["source"].as_str().unwrap())).unwrap();
        let mut tree = match load_html(
            HtmlInput::Bytes(&bytes),
            MAX_FILE_SIZE,
            &ParseLimits::default(),
            &call,
        ) {
            Ok(tree) => tree,
            Err(ExtractError::Rejected(Rejection::EmptyTree)) => continue,
            Err(other) => panic!("{id}: unexpected error {other:?}"),
        };
        let root = tree.root();
        // `trafilatura_sequence` decides the comment prune before the raw prune runs
        let is_forum = forum_thread_page(&tree, root, &call).unwrap();
        compare(&mut tree, root, id, "raw", &mut mismatches);
        extract_metadata(&mut tree, root, None, None, true, &HashSet::new(), &call).unwrap();
        compare(&mut tree, root, id, "metadata", &mut mismatches);
        prune_unwanted_nodes(&mut tree, root, RAW_TREE_PRUNE_XPATH, false, &call).unwrap();
        compare(&mut tree, root, id, "raw prune", &mut mismatches);
        if !is_forum {
            prune_unwanted_nodes(
                &mut tree,
                root,
                REMOVE_COMMENTS_AND_LISTS_XPATH,
                false,
                &call,
            )
            .unwrap();
            compare(&mut tree, root, id, "comments prune", &mut mismatches);
        }
        compared += 1;
    }
    assert!(compared > 0, "the corpus loaded but no page was compared");
    assert!(
        mismatches.is_empty(),
        "page measure mismatches: {mismatches:?}"
    );
}
