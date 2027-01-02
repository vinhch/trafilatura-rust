//! The fallback extractors of upstream `external.py` that slow mode reaches.

use std::borrow::Cow;
use std::collections::HashSet;

use crate::cancel::Call;
use crate::context::{BaseBudget, Ctx};
use crate::dom::{LocalName, NodeId, ParseLimits, Tree, parse_document};
use crate::error::{ExtractError, caught};
use crate::html_processing::{
    convert_tags, prune_unwanted_nodes, tick, tree_cleaning, trimmed_len,
};
use crate::justext_lite::{Kind, check_size, extract_paragraphs, tidy_spacing};
use crate::main_extractor::handle_image;
use crate::pystr;
use crate::readability_lxml::summary;
use crate::settings::{Extractor, Focus};
use crate::utils::trim;
use crate::xml::{TEI_VALID_TAGS, delete_element};
use crate::xpaths::OVERALL_DISCARD_XPATH;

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

/// The tags upstream's XPath matches: a body that holds one is unclean.
const SANITIZED_XPATH: &[&str] = &[
    "aside",
    "audio",
    "button",
    "fencedframe",
    "fieldset",
    "figure",
    "footer",
    "iframe",
    "input",
    "label",
    "link",
    "nav",
    "noindex",
    "noscript",
    "object",
    "option",
    "select",
    "source",
    "svg",
    "time",
];

/// jusText is adopted only when the text it replaces is at most this much longer.
const JUSTEXT_OVERRIDE_RATIO: usize = 3;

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

/// The body of `try_justext`, built in `out`; `try_justext` turns a rejection into an empty body,
/// as upstream does with an exception.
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
                let attrs = std::mem::take(&mut tree.node_mut(image).attrs);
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

/// Safety net: the generic algorithm of readability on `tree`, which it changes, reparsed into a
/// tree of its own. A rejection, `max_nodes` included, gives an empty result.
// upstream: external.py::try_readability
pub fn try_readability(
    mut tree: Tree,
    root: NodeId,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<(Tree, NodeId), ExtractError> {
    let summary = caught(summary(&mut tree, root, limits.max_nodes, call))?;
    drop(tree);
    let reparsed = match summary {
        Some(summary) => {
            call.check()?;
            caught(parse_document(&summary, limits, call))?
        }
        None => None,
    };
    let reparsed = reparsed.unwrap_or_else(|| Tree::new(LocalName::from("body"), Box::default()));
    let root = reparsed.root();
    Ok((reparsed, root))
}

/// Whether the readability output below `algo_root` replaces the own extraction `body`; the
/// lengths are those of their texts.
// upstream: external.py::_prefer_readability
pub fn prefer_readability(
    tree: &Tree,
    body: NodeId,
    algo: &Tree,
    algo_root: NodeId,
    len_text: usize,
    len_algo: usize,
    options: &Extractor,
) -> bool {
    // readability empty, or same length as the own extraction (assumed same content)
    if len_algo == 0 || len_algo == len_text {
        return false;
    }
    // own extraction much longer
    if len_text > len_algo.saturating_mul(2) {
        return false;
    }
    // readability much longer, unless it grabbed raw JSON
    let raw_json = || {
        algo.itertext(algo_root)
            .flat_map(str::chars)
            .find(|&c| !pystr::is_space(c))
            == Some('{')
    };
    let recall = options.focus == Focus::Recall;
    len_text == 0
        || (len_algo > len_text.saturating_mul(2) && !raw_json())
        // own extraction structurally deficient: no paragraph text or table-dominated
        || (len_algo > options.min_extracted_size.saturating_mul(2)
            && (!has_paragraph_text(tree, body)
                || tree.iterdescendants(body, &["table"]).count()
                    > tree.iterdescendants(body, &["p"]).count()))
        // recall mode: readability output substantially longer
        || (recall && len_algo as f64 > 1.5 * len_text as f64 && !raw_json())
        // recall mode: readability recovers a headed article
        || (recall
            && tree.find(body, "head").is_none()
            && algo.iter(algo_root, &["h2", "h3", "h4"]).next().is_some()
            && len_algo > len_text)
}

/// `.//p//text()`: a text node, empty ones included, inside a `p` below `body`.
fn has_paragraph_text(tree: &Tree, body: NodeId) -> bool {
    tree.iterdescendants(body, &["p"]).any(|paragraph| {
        tree.node(paragraph).text.is_some()
            || tree.iterdescendants(paragraph, &[]).any(|inner| {
                let node = tree.node(inner);
                node.text.is_some() || node.tail.is_some()
            })
    })
}

/// Whether jusText is to examine `body`, whose text has `len_text` characters: `None` for a clean
/// body of at least `min_size`, else whether it holds an element that `SANITIZED_XPATH` matches.
fn justext_gate(tree: &Tree, body: NodeId, len_text: usize, min_size: usize) -> Option<bool> {
    let unclean = tree.iterdescendants(body, SANITIZED_XPATH).next().is_some();
    (unclean || len_text < min_size).then_some(unclean)
}

/// Whether the jusText text of `len_jt` characters is adopted: it must add text, or on an unclean
/// body may be shorter (boilerplate dropped) unless that loses images.
fn justext_wins(len_text: usize, len_jt: usize, unclean: bool, keeps_images: bool) -> bool {
    len_jt > len_text
        || (unclean && len_text <= JUSTEXT_OVERRIDE_RATIO.saturating_mul(len_jt) && !keeps_images)
}

/// Converts and cleans the output of the generic algorithm; returns its root and plain text.
// upstream: external.py::sanitize_tree
pub fn sanitize_external(
    tree: &mut Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
) -> Result<(NodeId, String), ExtractError> {
    // a conversion pass of its own: it starts with a fresh base budget
    let budget = ctx.base_budget.map(BaseBudget::renewed);
    let ctx = Ctx::with_optional_budget(Cow::Borrowed(&*ctx.options), ctx.call, budget.as_ref());
    let cleaned = tree_cleaning(tree, root, &ctx)?;
    convert_markup(tree, cleaned, &ctx, url)?;
    let text = trim(&tree.itertext(cleaned).collect::<Vec<_>>().join(" ")).into_owned();
    Ok((cleaned, text))
}

/// A copy of the subtree of `root` in a tree of its own.
fn copy_of(tree: &Tree, root: NodeId, call: &Call<'_>) -> Result<(Tree, NodeId), ExtractError> {
    call.check()?;
    let mut copy = Tree::new(LocalName::from("body"), Box::default());
    let copied = tree.copy_into(root, &mut copy, call)?;
    Ok((copy, copied))
}

/// Chooses between the own extraction `body` with its `text` and the external ones, which read
/// copies of the raw tree below `raw_root`: readability as it is, jusText after `tree_cleaning`.
/// Only a winning external body is copied into `tree`.
// upstream: external.py::compare_extraction
pub fn compare_extraction(
    tree: &mut Tree,
    raw_root: NodeId,
    body: NodeId,
    text: String,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    limits: &ParseLimits,
) -> Result<(NodeId, String), ExtractError> {
    let options = &ctx.options;
    let call = ctx.call;
    let mut len_text = text.chars().count();
    // bypass for recall
    if options.focus == Focus::Recall && len_text > options.min_extracted_size.saturating_mul(10) {
        return Ok((body, text));
    }

    let (mut raw, raw_copy) = copy_of(tree, raw_root, call)?;
    // prior cleaning
    if options.focus == Focus::Precision {
        prune_unwanted_nodes(&mut raw, raw_copy, OVERALL_DISCARD_XPATH, false, call)?;
    }
    let (algo, algo_root) = try_readability(raw, raw_copy, limits, call)?;
    call.check()?;
    let len_algo = trimmed_len(&algo, algo_root);
    call.check()?;
    let mut readability =
        prefer_readability(tree, body, &algo, algo_root, len_text, len_algo, options)
            .then_some((algo, algo_root));
    if readability.is_some() {
        len_text = len_algo;
    }

    // override faulty extraction: try with justext
    let (current, current_body) = match &readability {
        Some((algo, root)) => (algo, *root),
        None => (&*tree, body),
    };
    call.check()?;
    if let Some(unclean) = justext_gate(current, current_body, len_text, options.min_extracted_size)
    {
        let keeps_images = options.images && current.find(current_body, "graphic").is_some();
        let (mut raw, raw_copy) = copy_of(tree, raw_root, call)?;
        let cleaned = tree_cleaning(&mut raw, raw_copy, ctx)?;
        call.check()?;
        let candidate = justext_rescue(&raw, cleaned, ctx, url, limits.max_nodes)?;
        let len_jt = candidate.text.chars().count();
        if len_jt > 0 && justext_wins(len_text, len_jt, unclean, keeps_images) {
            call.check()?;
            let body = candidate.tree.copy_into(candidate.body, tree, call)?;
            return Ok((body, candidate.text));
        }
    }

    // post-processing: remove unwanted sections
    match &mut readability {
        Some((algo, root)) => {
            let (cleaned, text) = sanitize_external(algo, *root, ctx, url)?;
            call.check()?;
            let body = algo.copy_into(cleaned, tree, call)?;
            Ok((body, text))
        }
        None => Ok((body, text)),
    }
}

#[cfg(test)]
mod tests;
