//! The fallback extractors of upstream `external.py` that slow mode reaches.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::context::{BaseBudget, Ctx};
use crate::dom::{LocalName, NodeId, Tree};
use crate::error::{ExtractError, caught};
use crate::html_processing::{convert_tags, tick};
use crate::justext_lite::{Kind, check_size, extract_paragraphs, tidy_spacing};
use crate::main_extractor::handle_image;
use crate::utils::trim;
use crate::xml::{TEI_VALID_TAGS, delete_element};

/// A fallback's result, in a tree of its own so that a losing one is freed at once.
#[derive(Debug)]
pub struct Candidate {
    /// The tree holding `body`.
    pub tree: Tree,
    /// The extracted body.
    pub body: NodeId,
    /// The plain text of `body`.
    pub text: String,
}

/// Output blocks of `try_justext`: paragraphs, headings, quotes, code and list items.
// upstream: external.py::_blocks
fn blocks(tree: &Tree, body: NodeId) -> Vec<NodeId> {
    let mut blocks = Vec::new();
    for child in tree.children(body) {
        if tree.tag(child) == "list" {
            blocks.extend(tree.children(child));
        } else {
            blocks.push(child);
        }
    }
    blocks
}

fn justext_body(
    src: &Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    max_nodes: Option<usize>,
    out: &mut Tree,
) -> Result<(), ExtractError> {
    let call = ctx.call;
    let body = out.root();
    // the open list and its number
    let mut current: Option<(NodeId, usize)> = None;
    let mut visited = 0;
    for paragraph in extract_paragraphs(src, root, out, max_nodes, call)? {
        tick(&mut visited, call)?;
        let block = paragraph.block;
        if matches!(paragraph.kind, Kind::Ul | Kind::Ol) {
            let list = match current {
                Some((list, id)) if id == paragraph.list_id => list,
                _ => {
                    let list = out.new_element("list");
                    check_size(out, max_nodes)?;
                    out.set(list, "rend", paragraph.kind.tag());
                    out.append(body, list);
                    current = Some((list, paragraph.list_id));
                    list
                }
            };
            out.set_name(block, "item");
            out.append(list, block);
            continue;
        }
        current = None;
        if let Kind::Heading(level) = paragraph.kind {
            out.set_name(block, "head");
            out.set(block, "rend", level);
        } else {
            out.set_name(block, paragraph.kind.tag());
        }
        out.append(body, block);
    }
    convert_markup(out, body, ctx, url)?;
    // `handle_image` has added an element per graphic
    check_size(out, max_nodes)?;
    for block in blocks(out, body) {
        tick(&mut visited, call)?;
        if out.tag(block) != "code" {
            tidy_spacing(out, block, call)?;
        }
    }
    Ok(())
}

/// Second safety net: the content paragraphs of the tree below `root` as a `body` in a tree of its
/// own, links, formatting and images kept according to the options. A rejection, `max_nodes`
/// included, gives an empty body.
// upstream: external.py::try_justext
pub fn try_justext(
    src: &Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    max_nodes: Option<usize>,
) -> Result<(Tree, NodeId), ExtractError> {
    let empty = || Tree::new(LocalName::from("body"), Box::default());
    // a conversion pass of its own: it starts with a fresh base budget
    let budget = ctx.base_budget.map(BaseBudget::renewed);
    let ctx = Ctx::with_optional_budget(Cow::Borrowed(&*ctx.options), ctx.call, budget.as_ref());
    let mut out = empty();
    if caught(justext_body(src, root, &ctx, url, max_nodes, &mut out))?.is_none() {
        out = empty();
    }
    let body = out.root();
    Ok((out, body))
}

/// `try_justext` with the plain text of its result.
// upstream: external.py::justext_rescue
pub fn justext_rescue(
    src: &Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    max_nodes: Option<usize>,
) -> Result<Candidate, ExtractError> {
    let (tree, body) = try_justext(src, root, ctx, url, max_nodes)?;
    // blocks joined by a space, inline markup without: the length of the plain text
    let mut joined = String::new();
    let mut visited = 0;
    for (index, block) in blocks(&tree, body).into_iter().enumerate() {
        tick(&mut visited, ctx.call)?;
        if index > 0 {
            joined.push(' ');
        }
        joined.extend(tree.itertext(block));
    }
    let text = trim(&joined).into_owned();
    Ok(Candidate { tree, body, text })
}

/// Converts HTML markup below `root` to the output format according to the options, other tags
/// stripped.
// upstream: external.py::convert_markup
pub fn convert_markup(
    tree: &mut Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
) -> Result<(), ExtractError> {
    let call = ctx.call;
    let stripped: &[&str] = if ctx.options.links {
        &["span"]
    } else {
        &["span", "a"]
    };
    tree.strip_tags(root, stripped);
    // pass url so relative links are absolutized on the fallback path
    convert_tags(tree, root, ctx, url)?;
    let mut visited = 0;
    let graphics: Vec<NodeId> = tree.iter(root, &["graphic"]).collect();
    for element in graphics {
        tick(&mut visited, call)?;
        match handle_image(tree, element, Some(ctx))? {
            None => delete_element(tree, element, true),
            Some(image) => {
                let attrs = tree.node(image).attrs.clone();
                tree.node_mut(element).attrs = attrs;
            }
        }
    }
    // the first row with a `th` of each parent is the head row, as in `handle_table`
    let rows: Vec<NodeId> = tree.iter(root, &["tr"]).collect();
    let mut seen = HashSet::new();
    for row in rows {
        tick(&mut visited, call)?;
        let parent = tree.node(row).parent();
        if seen.contains(&parent) {
            continue;
        }
        let headers: Vec<NodeId> = tree
            .children(row)
            .filter(|&cell| tree.tag(cell) == "th")
            .collect();
        if !headers.is_empty() {
            seen.insert(parent);
            for header in headers {
                tree.set(header, "role", "head");
            }
        }
    }
    let cells: Vec<NodeId> = tree.iter(root, &["td", "th", "tr"]).collect();
    for cell in cells {
        tick(&mut visited, call)?;
        let name = if tree.tag(cell) == "tr" {
            "row"
        } else {
            "cell"
        };
        tree.set_name(cell, name);
    }
    call.check()?;
    tree.strip_tags_where(root, |tree, node| !TEI_VALID_TAGS.contains(&tree.tag(node)));
    Ok(())
}

#[cfg(test)]
mod tests;
