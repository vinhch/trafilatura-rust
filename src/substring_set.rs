//! Which of several byte strings occur in a text, in one pass: Aho-Corasick with dictionary links.

use crate::cancel::{CHECK_INTERVAL, Call};
use crate::error::ExtractError;

/// "No node": the end of a dictionary chain, an empty needle, a missing child.
const NONE: u32 = u32::MAX;

/// A trie node of the flat automaton: nodes sit in breadth-first order, so the children of a node
/// are contiguous and sorted by `byte`.
struct Node {
    /// The longest proper suffix of this node's string that is also a node.
    fail: u32,
    /// The nearest node on the fail chain that ends a needle, `NONE` when there is none.
    dict: u32,
    first_child: u32,
    child_count: u16,
    byte: u8,
    is_end: bool,
}

/// A node of the temporary trie the needles are inserted into; children form a linked list.
struct Temp {
    first_child: u32,
    next_sibling: u32,
    byte: u8,
    is_end: bool,
}

/// Counts steps and checks the call once per `interval` of them.
struct Ticker<'a, 'c> {
    call: &'a Call<'c>,
    interval: usize,
    steps: usize,
}

impl Ticker<'_, '_> {
    fn tick(&mut self) -> Result<(), ExtractError> {
        self.steps += 1;
        if self.steps >= self.interval {
            self.steps = 0;
            self.call.check()?;
        }
        Ok(())
    }
}

fn index32(index: usize) -> u32 {
    u32::try_from(index).unwrap_or(NONE)
}

fn new_temp(byte: u8, next_sibling: u32) -> Temp {
    Temp {
        first_child: NONE,
        next_sibling,
        byte,
        is_end: false,
    }
}

/// The child of `parent` with `byte`, added when missing.
fn temp_child(trie: &mut Vec<Temp>, parent: usize, byte: u8) -> usize {
    let mut next = trie.get(parent).map_or(NONE, |node| node.first_child);
    while let Some(sibling) = trie.get(next as usize) {
        if sibling.byte == byte {
            return next as usize;
        }
        next = sibling.next_sibling;
    }
    let added = trie.len();
    let Some(parent_node) = trie.get_mut(parent) else {
        return parent;
    };
    let head = std::mem::replace(&mut parent_node.first_child, index32(added));
    trie.push(new_temp(byte, head));
    added
}

/// Inserts the non-empty needles; returns the trie and the trie node each needle ends at.
fn insert_needles(
    needles: &[&str],
    ticker: &mut Ticker<'_, '_>,
) -> Result<(Vec<Temp>, Vec<u32>), ExtractError> {
    let mut trie = vec![new_temp(0, NONE)];
    let mut ends = Vec::with_capacity(needles.len());
    for needle in needles {
        if needle.is_empty() {
            ends.push(NONE);
            continue;
        }
        let mut at = 0;
        for &byte in needle.as_bytes() {
            ticker.tick()?;
            at = temp_child(&mut trie, at, byte);
        }
        if let Some(node) = trie.get_mut(at) {
            node.is_end = true;
        }
        ends.push(index32(at));
    }
    Ok((trie, ends))
}

/// The child of node `parent` with `byte`, by binary search over its sorted children.
fn child_of(nodes: &[Node], parent: usize, byte: u8) -> Option<u32> {
    let node = nodes.get(parent)?;
    let first = node.first_child as usize;
    let children = nodes.get(first..first + usize::from(node.child_count))?;
    let found = children
        .binary_search_by_key(&byte, |child| child.byte)
        .ok()?;
    u32::try_from(first + found).ok()
}

fn fail_of(nodes: &[Node], node: u32) -> u32 {
    nodes.get(node as usize).map_or(0, |n| n.fail)
}

fn dict_of(nodes: &[Node], node: u32) -> u32 {
    nodes.get(node as usize).map_or(NONE, |n| n.dict)
}

/// The fail node of a child with `byte` whose parent's fail node is `parent_fail`.
fn fail_link(nodes: &[Node], parent_fail: u32, byte: u8) -> u32 {
    let mut candidate = parent_fail;
    loop {
        if let Some(child) = child_of(nodes, candidate as usize, byte) {
            return child;
        }
        if candidate == 0 {
            return 0;
        }
        candidate = fail_of(nodes, candidate);
    }
}

/// Lays the trie out breadth-first with the fail and dictionary links; returns the nodes and the
/// node index of each trie node. A fail node is shallower than its node, so its children are
/// already laid out when it is used. Fail walks are not ticked: along one needle they take no more
/// steps than the needle has bytes, and the node ticks cover those bytes.
fn lay_out(
    trie: &[Temp],
    ticker: &mut Ticker<'_, '_>,
) -> Result<(Vec<Node>, Vec<u32>), ExtractError> {
    let mut nodes = Vec::with_capacity(trie.len());
    let mut trie_of = Vec::with_capacity(trie.len());
    let mut node_of = vec![NONE; trie.len()];
    nodes.push(Node {
        fail: 0,
        dict: NONE,
        first_child: 0,
        child_count: 0,
        byte: 0,
        is_end: false,
    });
    trie_of.push(0_u32);
    if let Some(root) = node_of.first_mut() {
        *root = 0;
    }
    let mut children: Vec<(u8, u32)> = Vec::new();
    let mut at = 0;
    while let (Some(node), Some(&temp)) = (nodes.get(at), trie_of.get(at)) {
        ticker.tick()?;
        let parent_fail = node.fail;
        children.clear();
        let mut next = trie.get(temp as usize).map_or(NONE, |t| t.first_child);
        while let Some(child) = trie.get(next as usize) {
            children.push((child.byte, next));
            next = child.next_sibling;
        }
        children.sort_unstable();
        let first = nodes.len();
        for &(byte, child_temp) in &children {
            let fail = if at == 0 {
                0
            } else {
                fail_link(&nodes, parent_fail, byte)
            };
            let fail_ends = nodes.get(fail as usize).is_some_and(|n| n.is_end);
            let dict = if fail_ends {
                fail
            } else {
                dict_of(&nodes, fail)
            };
            if let Some(slot) = node_of.get_mut(child_temp as usize) {
                *slot = index32(nodes.len());
            }
            nodes.push(Node {
                fail,
                dict,
                first_child: 0,
                child_count: 0,
                byte,
                is_end: trie.get(child_temp as usize).is_some_and(|t| t.is_end),
            });
            trie_of.push(child_temp);
        }
        if let Some(node) = nodes.get_mut(at) {
            node.first_child = index32(first);
            node.child_count = u16::try_from(children.len()).unwrap_or(u16::MAX);
        }
        at += 1;
    }
    Ok((nodes, node_of))
}

/// Per needle, whether `haystack` contains it; an empty needle is `false`. One pass over the
/// haystack after one build over the needles, each linear in its bytes. Checks `call` about every
/// `CHECK_INTERVAL` haystack bytes and dictionary-link steps, and about every `2 * CHECK_INTERVAL`
/// needle bytes and trie nodes while building.
pub(crate) fn contained(
    haystack: &str,
    needles: &[&str],
    call: &Call<'_>,
) -> Result<Vec<bool>, ExtractError> {
    let needle_bytes: usize = needles.iter().map(|needle| needle.len()).sum();
    if needle_bytes >= NONE as usize {
        // node indexes are u32; a set this large falls back to one search per needle
        return needles
            .iter()
            .map(|needle| {
                call.check()?;
                Ok(!needle.is_empty() && haystack.contains(needle))
            })
            .collect();
    }
    let mut build = Ticker {
        call,
        interval: 2 * CHECK_INTERVAL,
        steps: 0,
    };
    let (nodes, needle_nodes) = {
        let (trie, ends) = insert_needles(needles, &mut build)?;
        let (nodes, node_of) = lay_out(&trie, &mut build)?;
        let needle_nodes: Vec<u32> = ends
            .iter()
            .map(|&end| node_of.get(end as usize).copied().unwrap_or(NONE))
            .collect();
        (nodes, needle_nodes)
    };
    let mut walk = Ticker {
        call,
        interval: CHECK_INTERVAL,
        steps: 0,
    };
    let mut marked = vec![false; nodes.len()];
    let mut state = 0_u32;
    for &byte in haystack.as_bytes() {
        walk.tick()?;
        state = loop {
            if let Some(child) = child_of(&nodes, state as usize, byte) {
                break child;
            }
            if state == 0 {
                break 0;
            }
            state = fail_of(&nodes, state);
        };
        let ends_here = nodes.get(state as usize).is_some_and(|n| n.is_end);
        let mut link = if ends_here {
            state
        } else {
            dict_of(&nodes, state)
        };
        // a marked node had its whole dictionary chain marked, so the chain stops there
        while let Some(seen) = marked.get_mut(link as usize) {
            if *seen {
                break;
            }
            *seen = true;
            walk.tick()?;
            link = dict_of(&nodes, link);
        }
    }
    Ok(needle_nodes
        .iter()
        .map(|&node| marked.get(node as usize).copied().unwrap_or(false))
        .collect())
}

#[cfg(test)]
mod tests;
