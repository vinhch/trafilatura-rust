//! Tree walks in lxml's order and `copy`. Every walk follows the parent and sibling links with
//! explicit state, so the stack never grows with the depth of the tree.

use super::parse::is_unread_text_element;
use super::{Node, NodeId, Tree};
use crate::cancel::{CHECK_INTERVAL, Call};
use crate::error::ExtractError;

/// A live `tree.iter(tags)`: it reads the tree on each step, so the caller may edit the tree
/// between steps. As in lxml, the successor of a node is computed before the node is returned, so
/// when the caller removes that node with its subtree, the walk continues at the successor, which
/// may lie inside the removed subtree, and the matches after that subtree are never visited. The
/// walk ends when it climbs above `start` or above the root of the subtree the successor lies in.
/// It does not borrow the tree.
#[derive(Clone, Debug)]
pub struct LiveIter<'t> {
    start: NodeId,
    next: Option<NodeId>,
    tags: &'t [&'t str],
}

impl<'t> LiveIter<'t> {
    /// Walks `start` and its descendants in document order, yielding the elements named in `tags`
    /// (every element when `tags` is empty).
    pub fn new(tree: &Tree, start: NodeId, tags: &'t [&'t str]) -> Self {
        let next = first_match(tree, start, Some(start), tags);
        Self { start, next, tags }
    }

    /// The live `start.iterdescendants(tags)`: as `new`, with `start` itself left out.
    pub fn descendants(tree: &Tree, start: NodeId, tags: &'t [&'t str]) -> Self {
        let next = first_match(tree, start, tree.step(start, start), tags);
        Self { start, next, tags }
    }

    /// The next element; its successor is fixed before it is returned, as in lxml.
    pub fn next(&mut self, tree: &Tree) -> Option<NodeId> {
        let current = self.next?;
        self.next = first_match(tree, self.start, tree.step(current, self.start), self.tags);
        Some(current)
    }
}

/// The first element named in `tags` from `from` on, in document order inside the subtree of `start`.
fn first_match(tree: &Tree, start: NodeId, from: Option<NodeId>, tags: &[&str]) -> Option<NodeId> {
    std::iter::successors(from, |&id| tree.step(id, start)).find(|&id| tree.matches(id, tags))
}

impl Tree {
    /// The local name of the element, as lxml's `tag` on the libxml2 tree, where no element has a
    /// namespace.
    pub fn tag(&self, id: NodeId) -> &str {
        &self.node(id).name
    }

    /// Whether `id` is one of `tags` by `tag`; an empty list matches every element.
    #[inline]
    pub(super) fn matches(&self, id: NodeId, tags: &[&str]) -> bool {
        tags.is_empty() || tags.contains(&self.tag(id))
    }

    /// The node after `current` in document order inside the subtree of `start`: its first child,
    /// else the first node `after` it.
    pub(super) fn step(&self, current: NodeId, start: NodeId) -> Option<NodeId> {
        self.node(current)
            .first_child
            .or_else(|| self.after(current, start))
    }

    /// The node after the whole subtree of `current` in document order, `None` at the end of the
    /// subtree of `start` or at the root of a detached subtree.
    pub(super) fn after(&self, current: NodeId, start: NodeId) -> Option<NodeId> {
        let mut up = current;
        loop {
            if up == start {
                return None;
            }
            let node = self.node(up);
            if node.next.is_some() {
                return node.next;
            }
            up = node.parent?;
        }
    }

    /// `id` and its descendants in document order, `id` first.
    fn walk(&self, id: NodeId) -> impl Iterator<Item = NodeId> + '_ {
        std::iter::successors(Some(id), move |&node| self.step(node, id))
    }

    /// `id` and its descendants in document order, only those named in `tags`; every element when
    /// `tags` is empty. For a walk that edits the tree use `LiveIter`.
    pub fn iter<'a>(
        &'a self,
        id: NodeId,
        tags: &'a [&'a str],
    ) -> impl Iterator<Item = NodeId> + 'a {
        self.walk(id).filter(move |&node| self.matches(node, tags))
    }

    /// The descendants of `id` in document order, `id` itself excluded; filtered like `iter`.
    pub fn iterdescendants<'a>(
        &'a self,
        id: NodeId,
        tags: &'a [&'a str],
    ) -> impl Iterator<Item = NodeId> + 'a {
        self.walk(id)
            .skip(1)
            .filter(move |&node| self.matches(node, tags))
    }

    /// The ancestors of `id`, parent first, `id` itself excluded; filtered like `iter`.
    pub fn iterancestors<'a>(
        &'a self,
        id: NodeId,
        tags: &'a [&'a str],
    ) -> impl Iterator<Item = NodeId> + 'a {
        std::iter::successors(self.node(id).parent, |&up| self.node(up).parent)
            .filter(move |&node| self.matches(node, tags))
    }

    /// Frees the text of every unread `style` and `script` element, as a parse with
    /// `ParseLimits::drop_script_text` would not have stored it, and records that for
    /// `holds_dropped_text`.
    pub(crate) fn free_unread_text(&mut self) {
        for node in &mut self.nodes {
            if is_unread_text_element(&node.name, &node.attrs) && node.text.take().is_some() {
                self.dropped_script_text = true;
            }
        }
    }

    /// Whether a parse that dropped script and style text left an element of `root`'s subtree
    /// whose text it would have dropped: `false` for a tree that dropped none. It matches by
    /// element name and `type`, not by whether text was dropped, so an empty `<script src>` that
    /// survives counts too, which costs a rerun and changes no output. Checks `call` about every
    /// `CHECK_INTERVAL` nodes.
    pub fn holds_dropped_text(&self, root: NodeId, call: &Call<'_>) -> Result<bool, ExtractError> {
        if !self.dropped_script_text {
            return Ok(false);
        }
        for (index, id) in self.walk(root).enumerate() {
            if index.is_multiple_of(CHECK_INTERVAL) {
                call.check()?;
            }
            let node = self.node(id);
            if is_unread_text_element(&node.name, &node.attrs) {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// The text of `id` and its descendants in document order: own text, then each descendant's
    /// text and tail. The tail of `id` itself is not part of it. Empty pieces are left out.
    pub fn itertext(&self, id: NodeId) -> impl Iterator<Item = &str> + '_ {
        self.itertext_lxml(id).filter(|text| !text.is_empty())
    }

    /// `itertext` as lxml yields it: a text or tail that is `Some("")` is an empty text node and
    /// comes out as an empty piece, which matters to `" ".join`.
    pub fn itertext_lxml(&self, id: NodeId) -> impl Iterator<Item = &str> + '_ {
        // `(node, true)` is the end of `node`, where its tail comes.
        std::iter::successors(Some((id, false)), move |&(node, ended)| {
            let data = self.node(node);
            match (ended, data.first_child) {
                (false, Some(child)) => Some((child, false)),
                (false, None) => Some((node, true)),
                (true, _) if node == id => None,
                (true, _) => match data.next {
                    Some(next) => Some((next, false)),
                    None => data.parent.map(|parent| (parent, true)),
                },
            }
        })
        .filter_map(move |(node, ended)| match (ended, node == id) {
            (false, _) => self.node(node).text.as_deref(),
            (true, false) => self.node(node).tail.as_deref(),
            (true, true) => None,
        })
    }

    /// The topmost ancestor of `id`; `id` itself when it has no parent.
    pub fn root_of(&self, id: NodeId) -> NodeId {
        std::iter::successors(Some(id), |&up| self.node(up).parent)
            .last()
            .unwrap_or(id)
    }

    /// All text under `id`, as lxml's `text_content()`.
    pub fn text_content(&self, id: NodeId) -> String {
        self.itertext(id).collect()
    }

    /// The first descendant of `id` named `tag`, as `.//tag`; `id` itself is not considered.
    pub fn find(&self, id: NodeId, tag: &str) -> Option<NodeId> {
        self.iterdescendants(id, &[tag]).next()
    }

    /// A deep copy of `id` and its subtree as a detached tree, tail included, like lxml's
    /// `copy.deepcopy`. The copy is one contiguous block of new nodes in document order, so the
    /// k-th node of the copy pairs with the k-th node of the original. Returns the copy of `id`.
    ///
    /// Checks `call` about every `CHECK_INTERVAL` nodes, in the size count and in the copy. On an
    /// error the nodes copied so far stay in the arena, detached.
    pub fn copy(&mut self, id: NodeId, call: &Call<'_>) -> Result<NodeId, ExtractError> {
        let size = self.subtree_size(id, call)?;
        self.nodes.reserve(size);
        let root = self.copy_node(id);
        // The copies of the ancestors of the node being copied, up to the copy of `id`.
        let mut path = vec![root];
        let mut current = self.node(id).first_child;
        let mut copied_count = 0usize;
        while let Some(node) = current {
            if copied_count.is_multiple_of(CHECK_INTERVAL) {
                call.check()?;
            }
            copied_count += 1;
            let copied = self.copy_node(node);
            if let Some(&parent) = path.last() {
                self.link_last(parent, copied);
            }
            current = match self.node(node).first_child {
                Some(child) => {
                    path.push(copied);
                    Some(child)
                }
                None => self.next_outside(node, id, &mut path),
            };
        }
        Ok(root)
    }

    /// `copy` into another tree: a deep copy of `id` and its subtree, tail included, as a detached
    /// subtree of `dst`, which gets one contiguous block of new nodes in document order. `self` is
    /// not changed. Returns the copy of `id`.
    ///
    /// Checks `call` about every `CHECK_INTERVAL` nodes, as `copy` does. On an error the nodes
    /// copied so far stay in `dst`'s arena, detached.
    pub fn copy_into(
        &self,
        id: NodeId,
        dst: &mut Tree,
        call: &Call<'_>,
    ) -> Result<NodeId, ExtractError> {
        let size = self.subtree_size(id, call)?;
        dst.nodes.reserve(size);
        let root = dst.push(self.detached_copy(id));
        let mut path = vec![root];
        let mut current = self.node(id).first_child;
        let mut copied_count = 0usize;
        while let Some(node) = current {
            if copied_count.is_multiple_of(CHECK_INTERVAL) {
                call.check()?;
            }
            copied_count += 1;
            let copied = dst.push(self.detached_copy(node));
            if let Some(&parent) = path.last() {
                dst.link_last(parent, copied);
            }
            current = match self.node(node).first_child {
                Some(child) => {
                    path.push(copied);
                    Some(child)
                }
                None => self.next_outside(node, id, &mut path),
            };
        }
        Ok(root)
    }

    /// The number of nodes in the subtree of `id`, `id` included. Checks `call` about every
    /// `CHECK_INTERVAL` nodes, so a copy of a large subtree stops before it reserves its arena.
    fn subtree_size(&self, id: NodeId, call: &Call<'_>) -> Result<usize, ExtractError> {
        let mut count = 0usize;
        for _ in self.walk(id) {
            if count.is_multiple_of(CHECK_INTERVAL) {
                call.check()?;
            }
            count += 1;
        }
        Ok(count)
    }

    /// The next node to copy after the leaf `node`, climbing out of finished parents and popping
    /// their copies off `path`; `None` once the subtree of `start` is done.
    fn next_outside(&self, node: NodeId, start: NodeId, path: &mut Vec<NodeId>) -> Option<NodeId> {
        let mut up = node;
        loop {
            if let Some(next) = self.node(up).next {
                return Some(next);
            }
            let parent = self.node(up).parent?;
            if parent == start {
                return None;
            }
            path.pop();
            up = parent;
        }
    }

    /// A detached node with the data of `id` and none of its links.
    fn copy_node(&mut self, id: NodeId) -> NodeId {
        let node = self.detached_copy(id);
        self.push(node)
    }

    /// A node with the data of `id` and none of its links, not stored anywhere yet.
    fn detached_copy(&self, id: NodeId) -> Node {
        let source = self.node(id);
        let mut node = Node::new(source.name.clone(), source.attrs.clone());
        node.text.clone_from(&source.text);
        node.tail.clone_from(&source.tail);
        node
    }
}
