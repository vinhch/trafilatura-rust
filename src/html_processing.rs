//! Tree cleaning and pruning of upstream `htmlprocessing.py`.
//!
//! Every function takes the tree and the element it works on, and the `Call` (directly or through
//! the `Ctx`) where it loops over nodes.

use std::collections::{HashMap, HashSet};

use lean_string::LeanString;

use crate::cancel::{CHECK_INTERVAL, Call};
use crate::context::Ctx;
use crate::deduplication::duplicate_test;
use crate::dom::{NodeId, Tree};
use crate::error::ExtractError;
use crate::pystr;
use crate::settings::{CUT_EMPTY_ELEMS, Focus, MANUALLY_CLEANED, MANUALLY_STRIPPED};
use crate::utils::{LINK_FARM_RATIO, image_src, textfilter, trim};
use crate::xml::{delete_element, separates_inline};
use crate::xpaths::Selector;
use crate::xpaths::select::descendants;

/// Formatting tags and the `rend` value each becomes, in upstream's order.
// upstream: htmlprocessing.py::REND_TAG_MAPPING
pub const REND_TAG_MAPPING: &[(&str, &str)] = &[
    ("em", "#i"),
    ("i", "#i"),
    ("b", "#b"),
    ("strong", "#b"),
    ("u", "#u"),
    ("kbd", "#t"),
    ("samp", "#t"),
    ("tt", "#t"),
    ("var", "#t"),
    ("sub", "#sub"),
    ("sup", "#sup"),
];

/// The tag each `rend` value of a `hi` element becomes in HTML: `REND_TAG_MAPPING` inverted, where
/// the last tag of a `rend` wins (`#i` gives `i`, `#t` gives `var`).
// upstream: htmlprocessing.py::HTML_TAG_MAPPING
pub const HTML_TAG_MAPPING: &[(&str, &str)] = &[
    ("#i", "i"),
    ("#b", "strong"),
    ("#u", "u"),
    ("#t", "var"),
    ("#sub", "sub"),
    ("#sup", "sup"),
];

/// Containers of images that cleaning keeps when images are on.
// upstream: htmlprocessing.py::PRESERVE_IMG_CLEANING
pub const PRESERVE_IMG_CLEANING: &[&str] = &["figure", "picture", "source"];

/// Fallback or embedded copies: a paragraph inside one neither counts as removed nor as surviving
/// content when cleaning decides whether to undo itself.
// upstream: htmlprocessing.py::ALTERNATE_CONTENT
pub(crate) const ALTERNATE_CONTENT: &[&str] = &["noscript", "fencedframe"];

/// Words below which a cleaning that removed every paragraph is undone.
// upstream: htmlprocessing.py::UNDO_MAX_WORDS
pub(crate) const UNDO_MAX_WORDS: usize = 50;

/// Substrings that mark text as code.
// upstream: htmlprocessing.py::CODE_INDICATORS
pub const CODE_INDICATORS: &[&str] = &["{", "(\"", "('", "\n    "];

/// `.//*[local-name()="annotation"][@encoding="application/x-tex"]`: the LaTeX source carried by
/// MathML. `local-name()` ignores the namespace, which XHTML pages keep on the subtree.
// upstream: htmlprocessing.py::TEX_ANNOTATION_XPATH
const TEX_ANNOTATION_XPATH: Selector = tex_annotation_xpath;

fn tex_annotation_xpath(
    tree: &Tree,
    context: NodeId,
    call: &Call<'_>,
) -> Result<Vec<NodeId>, ExtractError> {
    descendants(tree, context, call, |tree, id| {
        &*tree.node(id).name == "annotation"
            && tree.get(id, "encoding") == Some("application/x-tex")
    })
}

/// The elements of `nodes` named one of `tags`, in order; checks `call` about every
/// `CHECK_INTERVAL` nodes it walks, matching or not.
fn collect_tagged(
    tree: &Tree,
    call: &Call<'_>,
    nodes: impl Iterator<Item = NodeId>,
    tags: &[&str],
) -> Result<Vec<NodeId>, ExtractError> {
    let mut found = Vec::new();
    for (index, node) in nodes.enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if tags.contains(&tree.tag(node)) {
            found.push(node);
        }
    }
    Ok(found)
}

/// Turns MathML into its LaTeX source, in the tail of the `math` element, so formulas survive the
/// deletion of `math` with its subtree. The annotation wins over `alttext`; an element with no
/// source is left alone. Checks `call` about every `CHECK_INTERVAL` nodes.
// upstream: htmlprocessing.py::recover_math
pub fn recover_math(tree: &mut Tree, root: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    // the loop edits tails only, so the collected list is what a live walk would visit
    for element in collect_tagged(tree, call, tree.iter(root, &[]), &["math"])? {
        let annotation = TEX_ANNOTATION_XPATH(tree, element, call)?;
        let latex = match annotation.first() {
            Some(&first) => trim(tree.node(first).text.as_deref().unwrap_or("")),
            None => trim(tree.get(element, "alttext").unwrap_or("")),
        };
        if latex.is_empty() {
            continue;
        }
        // delimiters the Markdown converter understands
        let (opening, closing) = if tree.get(element, "display") == Some("block") {
            ("\\[", "\\]")
        } else {
            ("\\(", "\\)")
        };
        let tail = tree.node(element).tail.as_deref().unwrap_or_default();
        let tail = format!("{opening}{latex}{closing}{tail}");
        tree.node_mut(element).tail = Some(tail.into());
    }
    Ok(())
}

/// Prunes the tree below `root` by discarding the unwanted elements of `MANUALLY_CLEANED` and
/// `MANUALLY_STRIPPED`; returns the root to continue with, which is `root` except when the undo
/// rule restores its copy (under recall, or when fewer than `UNDO_MAX_WORDS` words remain).
/// Checks `ctx.call` about every `CHECK_INTERVAL` nodes of the walks it makes itself, the strip
/// pass included; `strip_tags` and the start of a live walk take no `Call`.
// upstream: htmlprocessing.py::tree_cleaning
pub fn tree_cleaning(tree: &mut Tree, root: NodeId, ctx: &Ctx<'_>) -> Result<NodeId, ExtractError> {
    tree_cleaning_with(tree, root, ctx, MANUALLY_CLEANED, MANUALLY_STRIPPED)
}

/// Deletes the empty elements of `CUT_EMPTY_ELEMS` below `root` to save space and processing time;
/// their tails stay, except for the `Precision` focus. Checks `call` about every `CHECK_INTERVAL`
/// nodes.
// upstream: htmlprocessing.py::prune_html
pub fn prune_html(
    tree: &mut Tree,
    root: NodeId,
    focus: Focus,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    let tails = focus != Focus::Precision;
    let candidates = collect_tagged(tree, call, tree.iterdescendants(root, &[]), CUT_EMPTY_ELEMS)?;
    let empty = candidates
        .into_iter()
        .filter(|&element| tree.node(element).text.is_none() && tree.first_child(element).is_none())
        .collect::<Vec<_>>();
    for element in empty {
        delete_element(tree, element, tails);
    }
    Ok(())
}

/// Checks `call` when `visited` is a multiple of `CHECK_INTERVAL`, then counts the node.
pub(crate) fn tick(visited: &mut usize, call: &Call<'_>) -> Result<(), ExtractError> {
    if visited.is_multiple_of(CHECK_INTERVAL) {
        call.check()?;
    }
    *visited = visited.saturating_add(1);
    Ok(())
}

/// Prunes the tree below `root` by deleting what each selector of `nodelist` matches; the text
/// after a deleted element stays. With `with_backup`, nothing is deleted when the outer matches
/// would take all but a seventh of the text (the guard against over-pruning). Checks `call` about
/// every `CHECK_INTERVAL` nodes.
// upstream: htmlprocessing.py::prune_unwanted_nodes
pub fn prune_unwanted_nodes(
    tree: &mut Tree,
    root: NodeId,
    nodelist: &[Selector],
    with_backup: bool,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    if !with_backup {
        for select in nodelist {
            // each result is complete before the first deletion, as an XPath result is
            for subtree in select(tree, root, call)? {
                delete_element(tree, subtree, true);
            }
        }
        return Ok(());
    }
    // `dict.fromkeys`: matches in first-seen order, each once
    let mut matches = Vec::new();
    let mut matched = HashSet::new();
    for select in nodelist {
        for element in select(tree, root, call)? {
            if matched.insert(element) {
                matches.push(element);
            }
        }
    }
    let mut visited = 0usize;
    let mut outer = Vec::new();
    for &element in &matches {
        tick(&mut visited, call)?;
        if !tree
            .iterancestors(element, &[])
            .any(|ancestor| matched.contains(&ancestor))
        {
            outer.push(element);
        }
    }
    let old_len = char_len(tree, root);
    let removed = outer.iter().fold(0usize, |sum, &element| {
        sum.saturating_add(char_len(tree, element))
    });
    // todo: adjust for recall and precision settings
    if old_len as f64 - removed as f64 > old_len as f64 / 7.0 {
        for element in outer {
            delete_element(tree, element, true);
        }
    }
    Ok(())
}

/// The trimmed length of each link already counted, so that nested elements do not walk a link
/// again. Holds only while the tree does not change.
pub(crate) type LinkLengths = HashMap<NodeId, usize>;

/// `trimmed_len` of a link, memoised: equal while the tree is unchanged.
fn link_len(tree: &Tree, link: NodeId, lengths: &mut LinkLengths) -> usize {
    *lengths
        .entry(link)
        .or_insert_with(|| trimmed_len(tree, link))
}

/// Heuristics on the trimmed text of `links`, the empty ones dropped: the summed length, the count,
/// and how many are shorter than 10 characters. Lengths are code points. Checks `call` about every
/// `CHECK_INTERVAL` links.
// upstream: htmlprocessing.py::collect_link_info
pub fn collect_link_info(
    tree: &Tree,
    links: &[NodeId],
    lengths: &mut LinkLengths,
    call: &Call<'_>,
) -> Result<(usize, usize, usize), ExtractError> {
    let mut visited = 0usize;
    let (mut total, mut count, mut short) = (0usize, 0usize, 0usize);
    for &link in links {
        tick(&mut visited, call)?;
        let length = link_len(tree, link, lengths);
        if length == 0 {
            continue;
        }
        total = total.saturating_add(length);
        count = count.saturating_add(1);
        // longer strings impact recall in favor of precision
        if length < 10 {
            short = short.saturating_add(1);
        }
    }
    Ok((total, count, short))
}

/// Whether every link of `links` stands alone in its own paragraph: a document listing, as against
/// a farm of links running together. Checks `call` about every `CHECK_INTERVAL` nodes.
// upstream: htmlprocessing.py::is_paragraph_listing
pub fn is_paragraph_listing(
    tree: &Tree,
    links: &[NodeId],
    call: &Call<'_>,
) -> Result<bool, ExtractError> {
    let mut visited = 0usize;
    for &link in links {
        tick(&mut visited, call)?;
        let Some(parent) = tree.node(link).parent() else {
            return Ok(false);
        };
        if tree.tag(parent) != "p" {
            return Ok(false);
        }
        // `len(parent.findall(".//ref")) > 1`: stops at the second one
        let mut refs = 0usize;
        for node in tree.iterdescendants(parent, &[]) {
            tick(&mut visited, call)?;
            if tree.tag(node) == "ref" {
                refs = refs.saturating_add(1);
                if refs > 1 {
                    return Ok(false);
                }
            }
        }
    }
    Ok(true)
}

/// The `ref` descendants of `element`, in document order.
fn find_refs(tree: &Tree, element: NodeId, call: &Call<'_>) -> Result<Vec<NodeId>, ExtractError> {
    collect_tagged(tree, call, tree.iterdescendants(element, &[]), &["ref"])
}

/// Characters in `trim(&tree.text_content(id))`, counted without building either string.
/// `readability_lxml/measure.rs` replays it from cached subtree counts.
pub(crate) fn trimmed_len(tree: &Tree, id: NodeId) -> usize {
    let mut len = 0usize;
    // `text_content` joins the pieces with nothing between them, so a word can span several
    let mut in_word = false;
    for c in tree.itertext(id).flat_map(str::chars) {
        if pystr::is_space(c) {
            in_word = false;
            continue;
        }
        // a word is at least one character, so `len > 0` means an earlier word needs a separator
        if !in_word && len > 0 {
            len = len.saturating_add(1);
        }
        in_word = true;
        len = len.saturating_add(1);
    }
    len
}

/// Characters in `tree.text_content(id)`, counted without building the string.
pub fn char_len(tree: &Tree, id: NodeId) -> usize {
    tree.itertext(id).fold(0usize, |sum, piece| {
        sum.saturating_add(piece.chars().count())
    })
}

/// Whether `element` is rich in links (probably boilerplate), and whether it is a short one with
/// links. `lengths` is shared by the tests of one unchanged tree. Checks `call` about every
/// `CHECK_INTERVAL` nodes.
// upstream: htmlprocessing.py::link_density_test
pub fn link_density_test(
    tree: &Tree,
    element: NodeId,
    favor_precision: bool,
    lengths: &mut LinkLengths,
    call: &Call<'_>,
) -> Result<(bool, bool), ExtractError> {
    let links = find_refs(tree, element, call)?;
    if links.is_empty() {
        return Ok((false, false));
    }
    // preserve image containers
    let graphics = collect_tagged(tree, call, tree.iterdescendants(element, &[]), &["graphic"])?;
    if !graphics.is_empty() {
        return Ok((false, false));
    }
    // same count as len(trim(text_content)), without building the strings
    let text_len = trimmed_len(tree, element);
    // shortcut
    if let [only] = links[..] {
        let len_threshold = if favor_precision { 10 } else { 100 };
        let link_len = link_len(tree, only, lengths);
        if link_len > len_threshold && link_len as f64 > text_len as f64 * 0.9 {
            return Ok((true, false));
        }
    }
    let has_next = tree.node(element).next_sibling().is_some();
    let limit_len = match (tree.tag(element) == "p", has_next) {
        (true, false) => 60,
        (true, true) => 30,
        (false, false) => 300,
        (false, true) => 100,
    };
    if text_len < limit_len {
        let (link_len, elem_num, short_elems) = collect_link_info(tree, &links, lengths, call)?;
        if elem_num == 0 {
            return Ok((true, false));
        }
        // the 2% floor keeps a footnote list whose items end in a short backlink
        let dense = link_len as f64 > text_len as f64 * 0.8
            || (elem_num > 1
                && short_elems as f64 / elem_num as f64 > 0.8
                && link_len as f64 > text_len as f64 * 0.02);
        return Ok((dense, true));
    }
    // large near-total-link farms ("latest news" sidebars) at or above limit_len, which the size
    // gate above never tests; more than 4 links: a handful of long sentence-links is editorial
    if links.len() > 4 {
        let (link_len, elem_num, _) = collect_link_info(tree, &links, lengths, call)?;
        // an average link length of 100 or more is a catalog or listing (one link per card), kept;
        // a product too large for usize is larger than any link_len
        let below_catalog_average = 100usize
            .checked_mul(elem_num)
            .is_none_or(|limit| link_len < limit);
        if link_len as f64 > text_len as f64 * LINK_FARM_RATIO
            && below_catalog_average
            && !is_paragraph_listing(tree, &links, call)?
        {
            return Ok((true, false));
        }
    }
    Ok((false, false))
}

/// Whether the table `element` is rich in links (probably boilerplate); a table of fewer than 200
/// characters, or whose links carry no text, never is. Checks `call` about every `CHECK_INTERVAL`
/// nodes.
// upstream: htmlprocessing.py::link_density_test_tables
pub fn link_density_test_tables(
    tree: &Tree,
    element: NodeId,
    lengths: &mut LinkLengths,
    call: &Call<'_>,
) -> Result<bool, ExtractError> {
    let links = find_refs(tree, element, call)?;
    if links.is_empty() {
        return Ok(false);
    }
    // same count as len(trim(text_content)), without building the strings
    let text_len = trimmed_len(tree, element);
    if text_len < 200 {
        return Ok(false);
    }
    let (link_len, _, _) = collect_link_info(tree, &links, lengths, call)?;
    Ok(if text_len < 1000 {
        link_len as f64 > 0.8 * text_len as f64
    } else {
        link_len as f64 > 0.5 * text_len as f64
    })
}

/// Deletes the `tagname` elements of `subtree` (the root included) that are rich in links, with
/// their text but not their tail; with `backtracking`, also the short ones with links that have
/// enough children. Checks `call` about every `CHECK_INTERVAL` nodes.
// upstream: htmlprocessing.py::delete_by_link_density
pub fn delete_by_link_density(
    tree: &mut Tree,
    subtree: NodeId,
    tagname: &str,
    backtracking: bool,
    favor_precision: bool,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    let len_threshold = if favor_precision { 200 } else { 100 };
    let depth_threshold = if favor_precision { 1 } else { 3 };
    // the walk edits nothing: upstream collects the deletions and applies them afterwards
    let candidates = collect_tagged(tree, call, tree.iter(subtree, &[]), &[tagname])?;
    let mut deletions = Vec::new();
    let mut lengths = LinkLengths::new();
    for element in candidates {
        let (dense, short_with_links) =
            link_density_test(tree, element, favor_precision, &mut lengths, call)?;
        if dense
            || (backtracking
                && short_with_links
                && tree.child_count(element) >= depth_threshold
                // same count as len(trim(text_content)), without building the strings
                && trimmed_len(tree, element) < len_threshold)
        {
            // a paragraph that holds the content of a list item is kept: the link density of the
            // whole list is checked separately, and removing it here would leave the item empty
            let parent = tree.node(element).parent();
            if tagname == "p"
                && parent.is_some_and(|parent| matches!(tree.tag(parent), "item" | "td" | "th"))
            {
                continue;
            }
            deletions.push(element);
        }
    }
    // `dict.fromkeys`: each element once
    let mut deleted = HashSet::new();
    let mut visited = 0usize;
    for element in deletions {
        tick(&mut visited, call)?;
        if deleted.insert(element) {
            delete_element(tree, element, true);
        }
    }
    Ok(())
}

/// Python's `trim(value) or None`: `None` stays `None`, an empty trim becomes `None`.
fn trim_or_none(value: Option<&str>) -> Option<String> {
    value
        .map(|value| trim(value).into_owned())
        .filter(|trimmed| !trimmed.is_empty())
}

/// Python truthiness of an lxml text or tail: neither `None` nor `""`.
pub(crate) fn has_content(value: Option<&str>) -> bool {
    value.is_some_and(|text| !text.is_empty())
}

/// Converts, formats and probes a potential text element; `None` when it is not worth keeping.
// upstream: htmlprocessing.py::handle_textnode
pub fn handle_textnode(
    tree: &mut Tree,
    elem: NodeId,
    ctx: &Ctx<'_>,
    comments_fix: bool,
    preserve_spaces: bool,
) -> Option<NodeId> {
    let tag = tree.tag(elem);
    if tag == "graphic" && image_src(tree, elem).is_some() {
        return Some(elem);
    }
    let is_lb = tag == "lb";
    let node = tree.node(elem);
    if tag == "done"
        || (tree.child_count(elem) == 0
            && !has_content(node.text.as_deref())
            && !has_content(node.tail.as_deref())
            && (comments_fix || !separates_inline(tree, elem)))
    {
        return None;
    }

    // lb bypass
    if !comments_fix && is_lb {
        if !preserve_spaces {
            let tail = trim_or_none(tree.node(elem).tail.as_deref());
            tree.node_mut(elem).tail = tail.map(Into::into);
        }
        // no textfilter/dedup for lb, unlike process_node: the two probes are not interchangeable
        return Some(elem);
    }

    if !has_content(tree.node(elem).text.as_deref()) && tree.child_count(elem) == 0 {
        // try the tail
        let node = tree.node_mut(elem);
        node.text = node.tail.take();
        node.tail = Some(LeanString::default());
        // handle differently for br/lb
        if comments_fix && is_lb {
            tree.set_name(elem, "p");
        }
    }

    // trim
    if !preserve_spaces {
        let node = tree.node(elem);
        let text = trim_or_none(node.text.as_deref()).map(Into::into);
        let tail = if has_content(node.tail.as_deref()) {
            trim_or_none(node.tail.as_deref()).map(Into::into)
        } else {
            node.tail.clone()
        };
        let node = tree.node_mut(elem);
        node.text = text;
        node.tail = tail;
    }

    // filter content
    if (!has_content(tree.node(elem).text.as_deref()) && textfilter(tree, elem))
        || duplicate_test(tree, elem, ctx)
    {
        return None;
    }
    Some(elem)
}

/// Converts, formats and probes a potential text element (light format).
// upstream: htmlprocessing.py::process_node
pub fn process_node(tree: &mut Tree, elem: NodeId, ctx: &Ctx<'_>) -> Option<NodeId> {
    let node = tree.node(elem);
    if tree.tag(elem) == "done"
        || (tree.child_count(elem) == 0
            && !has_content(node.text.as_deref())
            && !has_content(node.tail.as_deref()))
    {
        return None;
    }

    // trim
    let node = tree.node(elem);
    let text = trim_or_none(node.text.as_deref()).map(Into::into);
    let tail = trim_or_none(node.tail.as_deref()).map(Into::into);
    let node = tree.node_mut(elem);
    node.text = text;
    node.tail = tail;

    // adapt content string
    if tree.tag(elem) != "lb"
        && !has_content(tree.node(elem).text.as_deref())
        && has_content(tree.node(elem).tail.as_deref())
        && tree.child_count(elem) == 0
    {
        let node = tree.node_mut(elem);
        node.text = node.tail.take();
    }

    // content checks
    let node = tree.node(elem);
    if (has_content(node.text.as_deref()) || has_content(node.tail.as_deref()))
        && (textfilter(tree, elem) || duplicate_test(tree, elem, ctx))
    {
        return None;
    }
    Some(elem)
}

mod cleaning;
mod convert;
pub use cleaning::tree_cleaning_with;

#[cfg(feature = "__internals")]
pub use convert::convert_to_html;
pub use convert::{build_html_output, convert_tags};

#[cfg(test)]
mod cases;
#[cfg(test)]
mod tests;
