//! Subtree measures cached per node, a read-only twin of the walks readability repeats
//! (`docs/architecture.md`, Protected structures). It replays `html_processing::trimmed_len`
//! (`trim` of `text_content`), the comma count over `itertext`, the descendant walks of
//! `get_link_density` and of the conditional clean, its nearest non-empty sibling loops and the
//! block and link searches of the div-to-paragraph transform; a change to one of them must reach
//! this module too.

use std::collections::HashMap;

use super::{DIV_TO_P_PREFIXES, TEXT_CLEAN_ELEMS};
use crate::cancel::Call;
use crate::dom::{NodeId, Tree};
use crate::error::ExtractError;
use crate::html_processing::tick;
use crate::pystr;

/// The counts of a piece of text that compose when pieces are joined with nothing between them.
#[derive(Clone, Copy, Debug, Default)]
struct Span {
    // `u32` holds any count of one text: the input cap is far below it
    chars: u32,
    words: u32,
    commas: u32,
    /// Any character at all, whitespace included.
    seen: bool,
    opens_in_word: bool,
    ends_in_word: bool,
}

impl Span {
    fn of(text: Option<&str>) -> Span {
        let mut span = Span::default();
        for c in text.unwrap_or("").chars() {
            let in_word = !pystr::is_space(c);
            if !span.seen {
                span.seen = true;
                span.opens_in_word = in_word;
            }
            if in_word {
                span.chars = span.chars.saturating_add(1);
                if !span.ends_in_word {
                    span.words = span.words.saturating_add(1);
                }
            }
            if c == ',' {
                span.commas = span.commas.saturating_add(1);
            }
            span.ends_in_word = in_word;
        }
        span
    }

    fn join(self, next: Span) -> Span {
        if !self.seen {
            return next;
        }
        if !next.seen {
            return self;
        }
        // a word cut by the seam was counted on both sides
        let shared = u32::from(self.ends_in_word && next.opens_in_word);
        Span {
            chars: self.chars.saturating_add(next.chars),
            words: self.words.saturating_add(next.words).saturating_sub(shared),
            commas: self.commas.saturating_add(next.commas),
            seen: true,
            opens_in_word: self.opens_in_word,
            ends_in_word: next.ends_in_word,
        }
    }
}

/// What readability reads of an element's subtree.
#[derive(Clone, Copy, Debug, Default)]
pub struct Measure {
    text: Span,
    /// The summed trimmed lengths of the `a` descendants. Nested links count a text once each, so
    /// this one can pass `u32`.
    link_len: usize,
    /// Descendants per tag of `TEXT_CLEAN_ELEMS`.
    tags: [u32; TEXT_CLEAN_ELEMS.len()],
    hidden_inputs: u32,
}

impl Measure {
    /// Characters in `trim(text_content)`.
    pub fn trimmed_len(&self) -> usize {
        let len = self
            .text
            .chars
            .saturating_add(self.text.words.saturating_sub(1));
        usize::try_from(len).unwrap_or(usize::MAX)
    }

    /// Commas in the element's text.
    pub fn commas(&self) -> usize {
        usize::try_from(self.text.commas).unwrap_or(usize::MAX)
    }

    /// The summed `trim(text_content)` lengths of the `a` descendants.
    pub fn link_len(&self) -> usize {
        self.link_len
    }

    /// Descendants named `p`, `img`, `li`, `a`, `embed` and `input`, in this order.
    pub fn tag_counts(&self) -> [u32; 6] {
        self.tags
    }

    /// `input` descendants of type `hidden`.
    pub fn hidden_inputs(&self) -> u32 {
        self.hidden_inputs
    }
}

/// The measures of one tree, built on demand, children first, so each node is walked once.
/// A change below a measured node must be reported with [`Measures::forget`].
/// A node marked with [`Measures::mark_dropped`] reads as removed with its tail kept.
#[derive(Debug, Default)]
pub struct Measures {
    nodes: Vec<Option<Measure>>,
    nearest: HashMap<(NodeId, bool), usize>,
    /// Indexed by node, as long as the highest marked one.
    dropped: Vec<bool>,
}

impl Measures {
    fn cached(&self, node: NodeId) -> Option<Measure> {
        self.nodes.get(node.index()).copied().flatten()
    }

    /// The measure of `node`. Checks `call` once, and about every `CHECK_INTERVAL` nodes measured.
    pub fn get(
        &mut self,
        tree: &Tree,
        node: NodeId,
        call: &Call<'_>,
    ) -> Result<Measure, ExtractError> {
        call.check()?;
        if let Some(measure) = self.cached(node) {
            return Ok(measure);
        }
        let mut stack = vec![(node, false)];
        let mut visited = 0;
        while let Some((id, children_done)) = stack.pop() {
            if children_done {
                let measure = self.combine(tree, id);
                let slot = id.index();
                if slot >= self.nodes.len() {
                    // sized for the whole tree at once: growing by doubling costs more
                    let size = slot.saturating_add(1).max(tree.len());
                    self.nodes
                        .reserve_exact(size.saturating_sub(self.nodes.len()));
                    self.nodes.resize(size, None);
                }
                if let Some(entry) = self.nodes.get_mut(slot) {
                    *entry = Some(measure);
                }
            } else if self.cached(id).is_none() {
                tick(&mut visited, call)?;
                stack.push((id, true));
                stack.extend(tree.children(id).map(|child| (child, false)));
            }
        }
        Ok(self.cached(node).unwrap_or_default())
    }

    /// The measure of `node`, whose children are all cached.
    fn combine(&self, tree: &Tree, node: NodeId) -> Measure {
        let mut sum = Measure {
            text: Span::of(tree.node(node).text.as_deref()),
            ..Measure::default()
        };
        for child in tree.children(node) {
            let tail = Span::of(tree.node(child).tail.as_deref());
            if self.is_dropped(child) {
                sum.text = sum.text.join(tail);
                continue;
            }
            let inner = self.cached(child).unwrap_or_default();
            sum.text = sum.text.join(inner.text).join(tail);
            sum.link_len = sum.link_len.saturating_add(inner.link_len);
            let tag = tree.tag(child);
            if tag == "a" {
                sum.link_len = sum.link_len.saturating_add(inner.trimmed_len());
            }
            for ((count, below), name) in sum.tags.iter_mut().zip(inner.tags).zip(TEXT_CLEAN_ELEMS)
            {
                *count = count
                    .saturating_add(below)
                    .saturating_add(u32::from(tag == name));
            }
            let hidden = tag == "input" && tree.get(child, "type") == Some("hidden");
            sum.hidden_inputs = sum
                .hidden_inputs
                .saturating_add(inner.hidden_inputs)
                .saturating_add(u32::from(hidden));
        }
        sum
    }

    /// Marks `node`, which has a parent or is never read as a child, as removed: its ancestors'
    /// measures and the sibling lookups skip it and still count its tail. The tree is not changed.
    pub fn mark_dropped(&mut self, tree: &Tree, node: NodeId) {
        self.forget(tree, tree.node(node).parent());
        let slot = node.index();
        if slot >= self.dropped.len() {
            self.dropped.resize(slot.saturating_add(1), false);
        }
        if let Some(entry) = self.dropped.get_mut(slot) {
            *entry = true;
        }
    }

    /// Whether `node` was marked with [`Measures::mark_dropped`].
    pub fn is_dropped(&self, node: NodeId) -> bool {
        self.dropped.get(node.index()).copied().unwrap_or(false)
    }

    /// Drops the measures of `node` and its ancestors, before a change to what `node` holds.
    /// The nearest-sibling answers stay: see [`Measures::nearest_len`].
    pub fn forget(&mut self, tree: &Tree, node: Option<NodeId>) {
        let mut current = node;
        // a measured node has only measured descendants, so an unmeasured one ends the chain
        while let Some(id) = current {
            let Some(entry) = self.nodes.get_mut(id.index()) else {
                break;
            };
            if entry.take().is_none() {
                break;
            }
            current = tree.node(id).parent();
        }
    }

    /// The trimmed length of the nearest sibling after (`forward`) or before `node` that has text,
    /// 0 without one. Each answer is kept for every sibling passed, so a run of empty ones is read
    /// once. It stays right only while elements are marked in reverse document order, each after
    /// its own question, as `sanitize` does.
    pub fn nearest_len(
        &mut self,
        tree: &Tree,
        node: NodeId,
        forward: bool,
        call: &Call<'_>,
    ) -> Result<usize, ExtractError> {
        let mut passed = Vec::new();
        let mut current = node;
        let mut visited = 0;
        let found = loop {
            tick(&mut visited, call)?;
            if let Some(&length) = self.nearest.get(&(current, forward)) {
                break length;
            }
            passed.push(current);
            let data = tree.node(current);
            let sibling = if forward {
                data.next_sibling()
            } else {
                data.prev_sibling()
            };
            let Some(sibling) = sibling else {
                break 0;
            };
            if !self.is_dropped(sibling) {
                let length = self.get(tree, sibling, call)?.trimmed_len();
                if length != 0 {
                    break length;
                }
            }
            current = sibling;
        };
        for id in passed {
            self.nearest.insert((id, forward), found);
        }
        Ok(found)
    }
}

/// The block and link descendants of each node below a root, as the tags were when built.
#[derive(Debug, Default)]
pub struct Below(Vec<u8>);

const HAS_BLOCK: u8 = 1;
const HAS_LINK: u8 = 2;

impl Below {
    /// Reads the tags below `root` once. Checks `call` about every `CHECK_INTERVAL` nodes.
    pub fn new(tree: &Tree, root: NodeId, call: &Call<'_>) -> Result<Below, ExtractError> {
        let mut below = Below::default();
        let nodes: Vec<NodeId> = tree.iterdescendants(root, &[]).collect();
        let mut visited = 0;
        // reverse document order: every node is complete before it is added to its parent
        for node in nodes.into_iter().rev() {
            tick(&mut visited, call)?;
            let Some(parent) = tree.node(node).parent() else {
                continue;
            };
            let tag = tree.tag(node);
            let mut flags = below.flags(node);
            if DIV_TO_P_PREFIXES
                .iter()
                .any(|prefix| tag.starts_with(prefix))
            {
                flags |= HAS_BLOCK;
            }
            if tag == "a" {
                flags |= HAS_LINK;
            }
            let slot = parent.index();
            if slot >= below.0.len() {
                below.0.resize(slot.saturating_add(1), 0);
            }
            if let Some(entry) = below.0.get_mut(slot) {
                *entry |= flags;
            }
        }
        Ok(below)
    }

    fn flags(&self, node: NodeId) -> u8 {
        self.0.get(node.index()).copied().unwrap_or(0)
    }

    /// Whether a descendant's tag starts with a block tag name.
    pub fn has_block(&self, node: NodeId) -> bool {
        self.flags(node) & HAS_BLOCK != 0
    }

    /// Whether a descendant is an `a`.
    pub fn has_link(&self, node: NodeId) -> bool {
        self.flags(node) & HAS_LINK != 0
    }
}
