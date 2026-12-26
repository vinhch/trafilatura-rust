//! `move_element_one_level_up` against a copy of its previous body, which moved the following
//! siblings whatever their count, and the `head` loop of `check_tei` built on each.

use super::{attributes, check_tei};
use crate::cancel::Call;
use crate::dom::{LiveIter, LocalName, NodeId, Tree, dump};
use crate::error::ExtractError;
use crate::pystr::strip;
use crate::test_rng::Xorshift;
use crate::xml::tei::{move_element_one_level_up, tei_handle_complex_head};

const TEXTS: [&str; 5] = ["", " ", "ab", " ab ", "x"];

fn truthy(value: Option<&str>) -> Option<&str> {
    value.filter(|value| !value.is_empty())
}

fn stripped_tail(tail: Option<&str>) -> Option<String> {
    truthy(tail).map(|tail| strip(tail).to_owned())
}

fn move_element_one_level_up_reference(tree: &mut Tree, element: NodeId) {
    let Some(parent) = tree
        .node(element)
        .parent()
        .filter(|&parent| tree.node(parent).parent().is_some())
    else {
        return;
    };

    let new_elem = tree.new_element("p");
    let following: Vec<NodeId> = std::iter::successors(tree.node(element).next_sibling(), |&id| {
        tree.node(id).next_sibling()
    })
    .collect();
    for current in following {
        tree.append(new_elem, current);
    }

    tree.add_next(parent, element);

    if let Some(tail) = stripped_tail(tree.node(element).tail.as_deref()).filter(|t| !t.is_empty())
    {
        tree.node_mut(new_elem).text = Some(tail.into());
        tree.node_mut(element).tail = None;
    }
    if let Some(tail) = stripped_tail(tree.node(parent).tail.as_deref()).filter(|t| !t.is_empty()) {
        tree.node_mut(new_elem).tail = Some(tail.into());
        tree.node_mut(parent).tail = None;
    }

    let has_content = tree.child_count(new_elem) > 0
        || truthy(tree.node(new_elem).text.as_deref()).is_some()
        || truthy(tree.node(new_elem).tail.as_deref()).is_some();
    if has_content {
        tree.add_next(element, new_elem);
    }

    if tree.child_count(parent) == 0 && truthy(tree.node(parent).text.as_deref()).is_none() {
        tree.remove(parent);
    }
}

fn convert_head_reference(
    tree: &mut Tree,
    head: NodeId,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    tree.set_name(head, "ab");
    tree.set(head, "type", "header");
    let Some(parent) = tree.node(head).parent() else {
        return Ok(());
    };
    let mut elem = head;
    if tree.first_child(head).is_some() {
        let new_elem = tei_handle_complex_head(tree, head, call)?;
        tree.add_previous(head, new_elem);
        tree.remove(head);
        elem = new_elem;
    }
    if tree.tag(parent) == "p" {
        move_element_one_level_up_reference(tree, elem);
    }
    Ok(())
}

fn pick<'a>(rng: &mut Xorshift, items: &[&'a str]) -> &'a str {
    let index = usize::try_from(rng.below(items.len() as u64)).unwrap_or(0);
    items.get(index).copied().unwrap_or_default()
}

/// Text or tail: absent, empty, whitespace only or a word.
fn random_text(rng: &mut Xorshift) -> Option<&'static str> {
    match rng.below(6) {
        0 => None,
        n => TEXTS.get(usize::try_from(n - 1).unwrap_or(0)).copied(),
    }
}

fn add_random(
    tree: &mut Tree,
    rng: &mut Xorshift,
    parent: NodeId,
    tag: &str,
    attrs: &str,
) -> NodeId {
    let id = tree.add_child(parent, LocalName::from(tag), attributes(attrs));
    tree.node_mut(id).text = random_text(rng).map(Into::into);
    tree.node_mut(id).tail = random_text(rng).map(Into::into);
    id
}

/// `body > p[attrs?, text?, tail?] > 0..12 children`, and the children.
fn random_p(rng: &mut Xorshift) -> (Tree, Vec<NodeId>) {
    let mut tree = Tree::new(LocalName::from("body"), Box::default());
    let root = tree.root();
    let attrs = pick(rng, &["", "id=1", "id=1 rend=b"]);
    let p = add_random(&mut tree, rng, root, "p", attrs);
    let count = rng.below(13);
    let children = (0..count)
        .map(|_| {
            let tag = pick(rng, &["hi", "ab"]);
            add_random(&mut tree, rng, p, tag, "")
        })
        .collect();
    (tree, children)
}

#[test]
fn head_move_matches_reference() {
    let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15);
    for case in 0..5_000 {
        let (tree, children) = random_p(&mut rng);
        for (position, &element) in children.iter().enumerate() {
            let (mut fast, mut reference) = (tree.clone(), tree.clone());
            move_element_one_level_up(&mut fast, element, &Call::default()).unwrap();
            move_element_one_level_up_reference(&mut reference, element);
            assert_eq!(
                dump(&fast),
                dump(&reference),
                "case {case}, child {position} of {}",
                children.len()
            );
        }
    }
}

/// Adds 0..4 random children to `parent`; a `head` never holds a `head`.
fn fill(tree: &mut Tree, rng: &mut Xorshift, parent: NodeId, depth: usize, in_head: bool) {
    for _ in 0..rng.below(5) {
        let tag = if in_head {
            pick(rng, &["p", "hi", "lb"])
        } else {
            pick(rng, &["p", "hi", "head", "ab", "div"])
        };
        let id = add_random(tree, rng, parent, tag, "");
        if depth > 0 {
            fill(tree, rng, id, depth - 1, in_head || tag == "head");
        }
    }
}

#[test]
fn check_tei_head_walk_matches_reference() {
    let mut rng = Xorshift(0xD1B5_4A32_D192_ED03);
    for case in 0..1_000 {
        let mut tree = Tree::new(LocalName::from("TEI"), Box::default());
        let root = tree.root();
        let text = tree.add_child(root, LocalName::from("text"), Box::default());
        let body = tree.add_child(text, LocalName::from("body"), Box::default());
        fill(&mut tree, &mut rng, body, 3, false);

        let mut reference = tree.clone();
        check_tei(&mut tree, root, None, &Call::default()).unwrap();

        let call = Call::default();
        let mut heads = LiveIter::new(&reference, root, &["head"]);
        while let Some(head) = heads.next(&reference) {
            convert_head_reference(&mut reference, head, &call).unwrap();
        }
        check_tei(&mut reference, root, None, &call).unwrap();
        assert_eq!(dump(&tree), dump(&reference), "case {case}");
    }
}
