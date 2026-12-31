//! The document tree: an arena of elements in lxml's text/tail model, filled by the libxml2 tree builder
//! (`parse`) and printed in the form the parity harness compares (`dump`).
//!
//! Items are `pub` inside this private module; they leave the crate only through the hidden
//! `__internals` module.

mod dump;
#[cfg(test)]
mod html_cases;
mod mutate;
mod parse;
mod serialize;
mod walk;

use std::fmt;
use std::num::NonZeroU32;
use std::ops::Deref;

use lean_string::LeanString;

pub use parse::{ParseLimits, Parser, parse_document, parse_fragment};
pub use walk::LiveIter;
pub use web_atoms::LocalName;

#[cfg(any(feature = "__internals", test))]
pub use dump::{dump, dump_from};
// The depth test of the output walks builds trees past it.
#[cfg(test)]
pub use parse::MAX_DEPTH;
pub(crate) use parse::descend;

/// An attribute value. It reads and compares as its string content. `None` is a valueless attribute
/// whose name `htmlBooleanAttrs` does not list: it reads as `""`, and the HTML method writes it as its
/// bare name.
#[derive(Clone)]
pub struct AttrValue(Option<LeanString>);

impl AttrValue {
    /// The valueless value.
    pub const VALUELESS: Self = Self(None);

    /// Whether this is the valueless value rather than one that equals it.
    pub fn is_valueless(&self) -> bool {
        self.0.is_none()
    }
}

impl Deref for AttrValue {
    type Target = str;

    fn deref(&self) -> &str {
        self.0.as_deref().unwrap_or("")
    }
}

impl From<&str> for AttrValue {
    fn from(value: &str) -> Self {
        Self(Some(LeanString::from(value)))
    }
}

impl PartialEq for AttrValue {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl Eq for AttrValue {}

impl fmt::Debug for AttrValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Debug::fmt(&**self, f)
    }
}

impl fmt::Display for AttrValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(&**self, f)
    }
}

/// Handle of a node in its `Tree`, holding its arena index plus one so that `Option<NodeId>` stays 4
/// bytes; only valid for the tree that produced it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(NonZeroU32);

impl NodeId {
    /// The id of arena slot `index`; saturates at the largest representable id.
    pub(in crate::dom) fn from_index(index: usize) -> NodeId {
        let id = u32::try_from(index)
            .ok()
            .and_then(|index| index.checked_add(1))
            .and_then(NonZeroU32::new);
        NodeId(id.unwrap_or(NonZeroU32::MAX))
    }

    /// The arena slot of this id.
    pub(in crate::dom) fn index(self) -> usize {
        usize::try_from(self.0.get().saturating_sub(1)).unwrap_or(usize::MAX)
    }
}

/// An element with its lxml-style `text` (before the first child) and `tail` (after its end tag).
#[derive(Clone, Debug)]
pub struct Node {
    /// Local name, without prefix.
    pub name: LocalName,
    /// Attributes in source order, by local name.
    pub attrs: Box<[(LocalName, AttrValue)]>,
    /// Text before the first child element.
    pub text: Option<LeanString>,
    /// Text after this element's end tag, up to the next sibling element or the parent's end.
    pub tail: Option<LeanString>,
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    prev: Option<NodeId>,
    next: Option<NodeId>,
}

impl Node {
    fn new(name: LocalName, attrs: Box<[(LocalName, AttrValue)]>) -> Self {
        Self {
            name,
            attrs,
            text: None,
            tail: None,
            parent: None,
            first_child: None,
            last_child: None,
            prev: None,
            next: None,
        }
    }

    /// The parent element. Only a `document_roots` entry or a detached element has none.
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }

    /// The next sibling element.
    pub fn next_sibling(&self) -> Option<NodeId> {
        self.next
    }

    /// The previous sibling element.
    pub fn prev_sibling(&self) -> Option<NodeId> {
        self.prev
    }
}

/// An element tree: an arena of elements with a root, and the document-level elements it was parsed into.
/// Nodes are never freed before the tree is dropped; a node outside the root's subtree stays in the arena.
#[derive(Clone, Debug)]
pub struct Tree {
    nodes: Vec<Node>,
    /// The element `root` returns. It is the first node unless `set_root` moved it.
    root: NodeId,
    /// Cells `main_extractor` table construction has minted here; copies of the tree share it
    /// because they live in the same arena (D-9).
    pub(crate) table_cells: usize,
    /// The parse dropped the text of at least one unread `style` or `script`
    /// (`ParseLimits::drop_script_text`).
    pub(crate) dropped_script_text: bool,
    /// A dropped-text element survived `tree_cleaning`, so the readers after it would see its
    /// missing text and the extraction must run again on a full parse.
    pub(crate) needs_script_text: bool,
    /// libxml2's document-level elements in order: the first `html` (the root as parsed), then each
    /// `html` opened after it closed (implied or written). None of them has a parent.
    pub(crate) document_roots: Vec<NodeId>,
}

impl Tree {
    /// A tree holding only a root element.
    pub fn new(name: LocalName, attrs: Box<[(LocalName, AttrValue)]>) -> Self {
        Self {
            nodes: vec![Node::new(name, attrs)],
            root: NodeId(NonZeroU32::MIN),
            table_cells: 0,
            dropped_script_text: false,
            needs_script_text: false,
            document_roots: vec![NodeId(NonZeroU32::MIN)],
        }
    }

    /// The root element. It may sit below a document-level element (`document_roots`).
    pub fn root(&self) -> NodeId {
        self.root
    }

    /// Makes `id` the root that `root` returns. The nodes outside it keep their links.
    pub(crate) fn set_root(&mut self, id: NodeId) {
        self.root = id;
    }

    /// Whether attribute `name` of `id` is `AttrValue::VALUELESS` rather than a value
    /// that equals it.
    // Only the parse tests read it, to tell it from an equal value.
    #[cfg_attr(not(test), allow(dead_code))]
    pub(crate) fn is_valueless(&self, id: NodeId, name: &str) -> bool {
        self.node(id)
            .attrs
            .iter()
            .find(|(key, _)| &**key == name)
            .is_some_and(|(_, value)| value.is_valueless())
    }

    /// The element behind `id`.
    #[allow(clippy::indexing_slicing)] // ids are minted by this tree and nodes are never removed
    pub fn node(&self, id: NodeId) -> &Node {
        &self.nodes[id.index()]
    }

    /// The element behind `id`, for editing `text`, `tail`, `attrs` and `name`. The links between
    /// nodes change only through `append`, `insert`, `add_next`, `add_previous` and `remove`.
    #[allow(clippy::indexing_slicing)] // same invariant as `node`
    pub fn node_mut(&mut self, id: NodeId) -> &mut Node {
        &mut self.nodes[id.index()]
    }

    /// Elements in the arena, root included. `remove` unlinks an element without freeing it, so a
    /// removed element still counts; a tree is never empty.
    #[allow(clippy::len_without_is_empty)]
    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    /// Elements the arena holds room for without reallocating; never below `len`.
    #[cfg_attr(not(feature = "__internals"), allow(dead_code))]
    pub fn capacity(&self) -> usize {
        self.nodes.capacity()
    }

    /// Every element in the arena in arena order, removed and detached ones included.
    #[cfg_attr(not(feature = "__internals"), allow(dead_code))]
    pub fn all_nodes(&self) -> impl Iterator<Item = NodeId> + '_ {
        (0..self.nodes.len()).map(NodeId::from_index)
    }

    /// Child elements of `id` in document order.
    pub fn children(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(self.node(id).first_child, |&child| self.node(child).next)
    }

    /// Appends a new element as the last child of `parent`.
    pub fn add_child(
        &mut self,
        parent: NodeId,
        name: LocalName,
        attrs: Box<[(LocalName, AttrValue)]>,
    ) -> NodeId {
        let id = self.push(Node::new(name, attrs));
        self.link_last(parent, id);
        id
    }

    /// Adds a detached element as the next document-level root, after the ones there are.
    pub(crate) fn add_document_root(
        &mut self,
        name: LocalName,
        attrs: Box<[(LocalName, AttrValue)]>,
    ) -> NodeId {
        let id = self.push(Node::new(name, attrs));
        self.document_roots.push(id);
        id
    }

    /// Stores a detached node; its id saturates at the largest id because the parser rejects or stops
    /// long before `u32::MAX` elements.
    fn push(&mut self, node: Node) -> NodeId {
        let id = NodeId::from_index(self.nodes.len());
        self.nodes.push(node);
        id
    }

    /// Appends character data at the end of `parent`'s content: its `text` while it has no child
    /// element, else the `tail` of its last child.
    #[cfg_attr(not(feature = "__internals"), allow(dead_code))]
    pub fn add_text(&mut self, parent: NodeId, text: &str) {
        if text.is_empty() {
            return;
        }
        self.text_target(parent)
            .get_or_insert_with(LeanString::default)
            .push_str(text);
    }

    /// `add_text` for a string the caller no longer needs: an empty target takes it as it is, so a run
    /// of at most 16 bytes stays inline and a longer one keeps its allocation.
    pub fn add_text_owned(&mut self, parent: NodeId, text: LeanString) {
        if text.is_empty() {
            return;
        }
        match self.text_target(parent) {
            Some(existing) => existing.push_str(&text),
            target @ None => {
                let mut text = text;
                // A text run grows piece by piece, up to twice its length, and the raw tree lives
                // through the whole extraction.
                if text.capacity() > text.len() {
                    text.shrink_to_fit();
                }
                *target = Some(text);
            }
        }
    }

    /// Where character data at the end of `parent`'s content goes.
    fn text_target(&mut self, parent: NodeId) -> &mut Option<LeanString> {
        match self.node(parent).last_child {
            Some(last) => &mut self.node_mut(last).tail,
            None => &mut self.node_mut(parent).text,
        }
    }
}

#[cfg(test)]
mod tests;

// Fails every build, not only the tests, if a field stops `Tree` from being `Send`.
const fn assert_send<T: Send>() {}
const _: () = assert_send::<Tree>();
