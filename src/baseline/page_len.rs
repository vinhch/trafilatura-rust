//! The page measure of the recall escalation: upstream's `len(html2txt(tree))`, counted read-only.

use std::collections::HashSet;

use super::BLOCK_ELEMS;
use crate::cancel::Call;
use crate::dom::{NodeId, Tree};
use crate::error::ExtractError;
use crate::html_processing::tick;
use crate::pystr;
use crate::settings::BASIC_CLEAN_XPATH;
use crate::utils::return_printables_and_spaces;

/// The character count of `html2txt(tree)` with `clean=True` (`baseline.py::html2txt`) for the
/// element `root`, the count `html2txt_tree(tree, root, true, call)` returns, without copying or
/// changing the tree.
///
/// `basic_cleaning` and `_spaced_text` are replayed read-only: an element `BASIC_CLEAN_XPATH`
/// matches is skipped and its tail counted where `delete_element` moves it (the last earlier
/// sibling that stays, else the parent), and a block element's text and tail, a moved tail included,
/// go through the per-character filter of `remove_control_characters` after a word break. Both
/// rest on `delete_element`'s tail rule and on that filter working per character; a change to
/// `html2txt_tree`, `basic_cleaning`, `spaced_text`, `delete_element` or
/// `remove_control_characters` must reach this function too (`docs/architecture.md`, Performance
/// and memory). Checks `call` about every `CHECK_INTERVAL` nodes.
pub fn html2txt_len(tree: &Tree, root: NodeId, call: &Call<'_>) -> Result<usize, ExtractError> {
    let body = tree.find(root, "body").unwrap_or(root);
    let removed: HashSet<NodeId> = BASIC_CLEAN_XPATH(tree, body, call)?.into_iter().collect();
    let is_block = |id: NodeId| BLOCK_ELEMS.contains(&tree.tag(id));
    let mut counter = SpacedCount::default();
    let mut visited = 0;

    let body_is_block = is_block(body);
    counter.piece(tree.node(body).text.as_deref(), body_is_block);
    let mut stack = vec![Frame {
        node: body,
        is_block: body_is_block,
        host_is_block: body_is_block,
        children: tree.children(body),
    }];
    while let Some(frame) = stack.last_mut() {
        if let Some(child) = frame.children.next() {
            tick(&mut visited, call)?;
            let node = tree.node(child);
            if removed.contains(&child) {
                // the moved tail joins its host's text or tail, so it takes the host's treatment
                // without a word break of its own
                counter.text(node.tail.as_deref(), frame.host_is_block);
                continue;
            }
            let child_is_block = is_block(child);
            counter.piece(node.text.as_deref(), child_is_block);
            stack.push(Frame {
                node: child,
                is_block: child_is_block,
                host_is_block: child_is_block,
                children: tree.children(child),
            });
            continue;
        }
        let Some(done) = stack.pop() else { break };
        // the root's tail is outside `text_content()`
        if let Some(parent) = stack.last_mut() {
            counter.piece(tree.node(done.node).tail.as_deref(), done.is_block);
            parent.host_is_block = done.is_block;
        }
    }
    Ok(counter.len())
}

/// An element being walked: its children still to visit and the block-ness of the host a removed
/// child's tail moves to (the element itself until a child that stays has been walked).
struct Frame<I> {
    node: NodeId,
    is_block: bool,
    host_is_block: bool,
    children: I,
}

/// The length of `" ".join(text.split())` over the pieces fed so far, without building the text.
#[derive(Default)]
struct SpacedCount {
    chars: usize,
    tokens: usize,
    in_token: bool,
}

impl SpacedCount {
    /// One text or tail as `_spaced_text` leaves it: a block's piece starts with a word break and
    /// drops what `remove_control_characters` drops; an inline piece is taken as it is.
    fn piece(&mut self, text: Option<&str>, is_block: bool) {
        if is_block {
            self.in_token = false;
        }
        self.text(text, is_block);
    }

    fn text(&mut self, text: Option<&str>, filtered: bool) {
        for c in text.unwrap_or_default().chars() {
            if !filtered || return_printables_and_spaces(c).is_some() {
                self.push(c);
            }
        }
    }

    fn push(&mut self, c: char) {
        if pystr::is_space(c) {
            self.in_token = false;
            return;
        }
        self.chars = self.chars.saturating_add(1);
        if !self.in_token {
            self.tokens = self.tokens.saturating_add(1);
            self.in_token = true;
        }
    }

    fn len(&self) -> usize {
        self.chars.saturating_add(self.tokens.saturating_sub(1))
    }
}
