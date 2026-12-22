//! The main extraction handlers of upstream `main_extractor.py`.
//!
//! Every handler takes the tree and the element it works on, and the `Ctx` (or the `Call`) where
//! it loops over nodes. A handler returns the element it built or reused, `None` where upstream
//! returns `None`.

use std::collections::HashSet;

use crate::cancel::Call;
use crate::context::Ctx;
use crate::dom::{LiveIter, LocalName, NodeId, Tree, descend};
use crate::error::{ExtractError, Rejection};
use crate::html_processing::{handle_textnode, has_content, process_node, tick};
use crate::pystr;
use crate::pyurl::urljoin;
use crate::settings::{DEFAULT_MAX_NODES, INLINE_CARRIED, INLINE_CONSUMING};
use crate::utils::{FORMATTING_PROTECTED, image_src, text_chars_test, trim_owned};
use crate::xml::delete_element;

mod content;
mod tables;

pub use content::{extract_comments, extract_content, release_deferred};
#[cfg(feature = "__internals")]
pub use content::{prune_unwanted_sections, recover_wild_text};
pub use tables::handle_table;
#[cfg(feature = "__internals")]
pub use tables::span;

/// Cell tags of a table row.
// upstream: main_extractor.py::TABLE_ELEMS
pub const TABLE_ELEMS: &[&str] = &["td", "th"];

/// Meaningful internal attributes to carry onto a rewired sub-element; stray `class`, `style` and
/// `width` are dropped.
// upstream: main_extractor.py::KEEP_ATTRS
pub const KEEP_ATTRS: &[&str] = &["rend", "role", "target", "src", "alt", "title"];

/// Tags `handle_quotes` takes.
// upstream: main_extractor.py::CODES_QUOTES
pub const CODES_QUOTES: &[&str] = &["code", "quote"];

/// Blocks `handle_textelem` rebuilds as new elements, which leaves the source tail behind.
// upstream: main_extractor.py::REBUILT_BLOCKS
pub const REBUILT_BLOCKS: &[&str] = &["code", "quote", "list", "table"];

/// Attribute that marks a list recovered after a paragraph ending in a colon until the cascade has
/// chosen the body.
// upstream: main_extractor.py::DEFERRED_ATTR
pub const DEFERRED_ATTR: &str = "deferred";

/// Tags that must not close the extracted body.
// upstream: main_extractor.py::NOT_AT_THE_END
pub const NOT_AT_THE_END: &[&str] = &["head", "ref"];

/// Tags allowed inside a blockquote paragraph: `TAG_CATALOG` plus `ref` and `graphic`.
// upstream: main_extractor.py::_QUOTE_TAGS
pub const QUOTE_TAGS: &[&str] = &[
    "code", "del", "head", "hi", "lb", "list", "p", "quote", "ref", "graphic",
];

/// Largest `colspan` or `rowspan` a cell may carry.
// upstream: main_extractor.py::_MAX_SPAN
pub const MAX_SPAN: usize = 100;

/// Cells table construction may mint in one tree before it fails with
/// `Rejection::TreeTooLarge(TreeLimit::TableCells)`.
/// The count lives on the tree: it runs over every table and every cascade pass on one tree and
/// ignores the nodes the parse and the tree copies add, so the cascade can grow the arena to a few
/// times the page without costing a table its budget. A page whose arena stayed under this size
/// never reaches it. The script-text rerun of `bare_extraction_pass` parses a new tree and counts
/// from zero, so one extraction can mint up to twice this many cells.
// deviation: D-9
pub const MAX_OUTPUT_NODES: usize = 2 * DEFAULT_MAX_NODES;

/// Text rendering for the recovery and adjacent dedup checks: plain concatenation, so inline tag
/// boundaries stay joined (`Hyper<b>link</b>ed` is `Hyperlinked`). Both sides of those checks use
/// it, or invented spaces defeat the comparison.
// upstream: main_extractor.py::_elem_text
pub(crate) fn elem_text(tree: &Tree, element: NodeId) -> String {
    trim_owned(tree.itertext(element).collect::<String>())
}

/// A formatting element whose children must be carried verbatim: `ref`, or `hi` and `del`
/// wrapping inline content.
// upstream: main_extractor.py::_wraps_inline
fn wraps_inline(tree: &Tree, element: NodeId) -> bool {
    tree.child_count(element) > 0
        && (tree.tag(element) == "ref"
            || tree
                .children(element)
                .any(|child| in_tags(tree, child, INLINE_CARRIED)))
}

/// Whether `element` is named one of `tags`.
fn in_tags(tree: &Tree, element: NodeId, tags: &[&str]) -> bool {
    tags.contains(&tree.tag(element))
}

/// `" ".join(filter(None, (first, second)))`: the non-empty pieces joined by a space.
fn join_nonempty(first: Option<&str>, second: Option<&str>) -> String {
    [first, second]
        .into_iter()
        .flatten()
        .filter(|piece| !piece.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Renames every element `walk` yields to `done`, as upstream's `child.tag = "done"` loops do.
fn rename_done(
    tree: &mut Tree,
    mut walk: LiveIter<'_>,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    let mut visited = 0usize;
    while let Some(node) = walk.next(tree) {
        tick(&mut visited, call)?;
        tree.set_name(node, "done");
    }
    Ok(())
}

/// Processes a head element (title).
// upstream: main_extractor.py::handle_titles
pub fn handle_titles(
    tree: &mut Tree,
    element: NodeId,
    ctx: &Ctx<'_>,
) -> Result<Option<NodeId>, ExtractError> {
    let title = if tree.child_count(element) == 0 {
        process_node(tree, element, ctx)
    } else {
        let title = tree.copy(element, ctx.call)?;
        // children already consumed by an earlier pass over the same tree
        tree.strip_elements(title, &["done"], true, ctx.call)?;
        rename_done(tree, LiveIter::descendants(tree, element, &[]), ctx.call)?;
        let mut graphics = LiveIter::new(tree, title, &["graphic"]);
        let mut visited = 0usize;
        while let Some(graphic) = graphics.next(tree) {
            tick(&mut visited, ctx.call)?;
            if let Some(image) = handle_image(tree, graphic, Some(ctx))? {
                let attrs = std::mem::take(&mut tree.node_mut(image).attrs);
                tree.node_mut(graphic).attrs = attrs;
            }
        }
        Some(title)
    };
    Ok(title.filter(|&title| is_text_element(tree, Some(title))))
}

/// Processes a formatting element (`b`, `i` etc. converted to `hi`) found outside of paragraphs.
// upstream: main_extractor.py::handle_formatting
pub fn handle_formatting(tree: &mut Tree, element: NodeId, ctx: &Ctx<'_>) -> Option<NodeId> {
    let formatting = process_node(tree, element, ctx)?;
    let parent = tree.node(element).parent();
    if parent.is_some_and(|parent| in_tags(tree, parent, FORMATTING_PROTECTED)) {
        return Some(formatting);
    }
    // repair orphan elements
    let wrapper = tree.new_element("p");
    tree.append(wrapper, formatting);
    Some(wrapper)
}

/// Copies the `rend` attribute from an existing element to a new one.
// upstream: main_extractor.py::update_elem_rendition
fn update_elem_rendition(tree: &mut Tree, elem: NodeId, new_elem: NodeId) {
    if let Some(rend) = tree.get(elem, "rend").filter(|rend| !rend.is_empty()) {
        let rend = rend.to_string();
        tree.set(new_elem, "rend", &rend);
    }
}

/// Whether the element contains text.
// upstream: main_extractor.py::is_text_element
fn is_text_element(tree: &Tree, elem: Option<NodeId>) -> bool {
    elem.is_some_and(|elem| text_chars_test(Some(&tree.itertext(elem).collect::<String>())))
}

/// Carries the meaningful internal attributes over to a rewired element.
// upstream: main_extractor.py::_copy_attrs
fn copy_attrs(tree: &mut Tree, source: NodeId, target: NodeId) {
    let kept: Vec<_> = tree
        .node(source)
        .attrs
        .iter()
        .filter(|(key, _)| KEEP_ATTRS.contains(&&**key))
        .cloned()
        .collect();
    for (key, value) in kept {
        tree.set(target, &key, &value);
    }
}

/// Creates a new sub-element of `orig`, optionally carrying its inline children
/// (`INLINE_CARRIED`).
///
/// Recursive through the carried children; `depth` is the step count of the walk it belongs to and a
/// carried child is one step deeper.
// upstream: main_extractor.py::define_newelem
fn define_newelem(
    tree: &mut Tree,
    processed: Option<NodeId>,
    orig: NodeId,
    keep_children: bool,
    call: &Call<'_>,
    depth: usize,
) -> Result<(), ExtractError> {
    let Some(processed) = processed else {
        return Ok(());
    };
    // `orig` is made without a parser, so `SubElement` refuses a tag that is not an XML Name or
    // holds a colon (lxml `_tagValidOrRaise`)
    let child = tree.try_new_element_like(processed)?;
    tree.append(orig, child);
    let node = tree.node(processed);
    let (text, tail) = (node.text.clone(), node.tail.clone());
    let node = tree.node_mut(child);
    node.text = text;
    node.tail = tail;
    copy_attrs(tree, processed, child);
    if keep_children {
        // upstream walks the children of `processed`, which this body never edits
        let subs: Vec<NodeId> = tree.children(processed).collect();
        let mut visited = 0usize;
        for sub in subs {
            tick(&mut visited, call)?;
            if in_tags(tree, sub, INLINE_CARRIED) || tree.tag(sub) == "lb" {
                // deviation: D-32
                define_newelem(tree, Some(sub), child, true, call, descend(depth)?)?;
                // mark only the carried subtree done; non-carried siblings (e.g. a nested `p`)
                // stay processable
                rename_done(tree, LiveIter::new(tree, sub, &[]), call)?;
            }
        }
    }
    Ok(())
}

/// Iterates through an element's descendants and rewires them under `new_child_elem`.
///
/// The entry of the walk, at step 0. Fails with `Rejection::TreeTooLarge(TreeLimit::RecursionDepth)` when
/// the nested lists and inline elements below `child` recurse past `MAX_DEPTH` steps (D-32).
// upstream: main_extractor.py::process_nested_elements
pub fn process_nested_elements(
    tree: &mut Tree,
    child: NodeId,
    new_child_elem: NodeId,
    ctx: &Ctx<'_>,
) -> Result<(), ExtractError> {
    process_nested_elements_at(tree, child, new_child_elem, ctx, 0)
}

/// `process_nested_elements` at step `depth`.
///
/// Recursive through `handle_lists_at`; the branches that do not recurse sit in `inline(never)` helpers,
/// so their locals stay out of the frame a nested list keeps on the stack.
fn process_nested_elements_at(
    tree: &mut Tree,
    child: NodeId,
    new_child_elem: NodeId,
    ctx: &Ctx<'_>,
    depth: usize,
) -> Result<(), ExtractError> {
    tree.node_mut(new_child_elem).text = tree.node(child).text.clone();
    let mut walk = LiveIter::descendants(tree, child, &[]);
    let mut visited = 0usize;
    while let Some(subelem) = walk.next(tree) {
        tick(&mut visited, ctx.call)?;
        if tree.tag(subelem) == "list" {
            // deviation: D-32
            let processed = handle_lists_at(tree, subelem, ctx, descend(depth)?)?;
            append_block(tree, new_child_elem, processed, subelem);
        } else {
            carry_nested_element(tree, subelem, new_child_elem, ctx, depth)?;
        }
        tree.set_name(subelem, "done");
    }
    Ok(())
}

/// The branches of `process_nested_elements` that do not recurse into a list, for one descendant.
#[inline(never)]
fn carry_nested_element(
    tree: &mut Tree,
    subelem: NodeId,
    new_child_elem: NodeId,
    ctx: &Ctx<'_>,
    depth: usize,
) -> Result<(), ExtractError> {
    let tag = tree.tag(subelem);
    if tag == "p" && tree.child_count(subelem) > 0 {
        let processed = handle_paragraphs_at(tree, subelem, QUOTE_TAGS, ctx, depth)?;
        append_block(tree, new_child_elem, processed, subelem);
    } else if tag == "graphic" {
        let processed = handle_image(tree, subelem, Some(ctx))?;
        append_block(tree, new_child_elem, processed, subelem);
    } else if in_tags(tree, subelem, INLINE_CARRIED) {
        define_newelem(tree, Some(subelem), new_child_elem, true, ctx.call, depth)?;
    } else {
        if let Some(last) = tree.last_child(subelem)
            && text_chars_test(tree.node(subelem).tail.as_deref())
        {
            // the tail follows the children, which are appended after this element
            let tail = tree.node_mut(subelem).tail.take().unwrap_or_default();
            let last_tail = tree.node(last).tail.as_deref().unwrap_or("");
            let merged = format!("{last_tail}{tail}");
            tree.node_mut(last).tail = Some(merged.into());
        }
        let processed = handle_textnode(tree, subelem, ctx, false, false);
        define_newelem(tree, processed, new_child_elem, false, ctx.call, depth)?;
    }
    Ok(())
}

/// Appends a processed block with the source tail, or keeps that tail as text after the parent's
/// content.
// upstream: main_extractor.py::_append_block
fn append_block(tree: &mut Tree, parent: NodeId, processed: Option<NodeId>, source: NodeId) {
    let tail = tree.node(source).tail.clone();
    if let Some(processed) = processed {
        tree.node_mut(processed).tail = tail;
        tree.append(parent, processed);
        return;
    }
    let Some(tail) = tail.filter(|tail| text_chars_test(Some(tail))) else {
        return;
    };
    let last = tree.last_child(parent);
    let before = match last {
        None => tree.node_mut(parent).text.take(),
        Some(last) => tree.node_mut(last).tail.take(),
    }
    .unwrap_or_default();
    // a dropped block still separates the text around it, a dropped image does not
    let separate = tree.tag(source) != "graphic"
        && (!before.is_empty() || last.is_some())
        && !before.chars().next_back().is_some_and(pystr::is_space)
        && !tail.chars().next().is_some_and(pystr::is_space);
    let joined = if separate {
        format!("{before} {tail}")
    } else {
        format!("{before}{tail}")
    };
    match last {
        None => tree.node_mut(parent).text = Some(joined.into()),
        Some(last) => tree.node_mut(last).tail = Some(joined.into()),
    }
}

/// Processes list elements including their descendants. The entry of the walk, at step 0: fails with
/// `Rejection::TreeTooLarge(TreeLimit::RecursionDepth)` when nested lists and inline elements below
/// `element` recurse past `MAX_DEPTH` steps (D-32).
// upstream: main_extractor.py::handle_lists
pub fn handle_lists(
    tree: &mut Tree,
    element: NodeId,
    ctx: &Ctx<'_>,
) -> Result<Option<NodeId>, ExtractError> {
    handle_lists_at(tree, element, ctx, 0)
}

/// `handle_lists` at step `depth`.
///
/// Recursive through `process_nested_elements_at`; the work around the recursive call sits in
/// `inline(never)` helpers, so its locals stay out of the frame a nested list keeps on the stack.
fn handle_lists_at(
    tree: &mut Tree,
    element: NodeId,
    ctx: &Ctx<'_>,
    depth: usize,
) -> Result<Option<NodeId>, ExtractError> {
    let processed_element = start_list(tree, element);

    let mut walk = LiveIter::descendants(tree, element, &["item"]);
    let mut visited = 0usize;
    while let Some(child) = walk.next(tree) {
        tick(&mut visited, ctx.call)?;
        // items of a nested list are processed by the recursive call and renamed "done",
        // but the walk fetches the first of them before that happens: skip it here
        if tree.tag(child) == "done" {
            continue;
        }
        let new_child_elem = tree.new_element("item");
        if tree.child_count(child) == 0 {
            fill_leaf_item(tree, child, new_child_elem, ctx);
        } else {
            process_nested_elements_at(tree, child, new_child_elem, ctx, depth)?;
            carry_item_tail(tree, child, new_child_elem);
        }
        keep_item(tree, child, new_child_elem, processed_element);
        tree.set_name(child, "done");
    }
    Ok(finish_list(tree, element, processed_element))
}

/// The start of `handle_lists`: the new list element, holding the text of the list itself as a first item.
#[inline(never)]
fn start_list(tree: &mut Tree, element: NodeId) -> NodeId {
    let processed_element = tree.new_element_like(element);
    if text_chars_test(tree.node(element).text.as_deref()) {
        let new_child_elem = tree.new_element("item");
        tree.append(processed_element, new_child_elem);
        tree.node_mut(new_child_elem).text = tree.node(element).text.clone();
    }
    processed_element
}

/// The text of an item without children, processed as a node: a branch of `handle_lists`.
#[inline(never)]
fn fill_leaf_item(tree: &mut Tree, child: NodeId, new_child_elem: NodeId, ctx: &Ctx<'_>) {
    if let Some(processed_child) = process_node(tree, child, ctx) {
        let node = tree.node(processed_child);
        let text = join_nonempty(node.text.as_deref(), node.tail.as_deref());
        tree.node_mut(new_child_elem).text = Some(text.into());
    }
}

/// Moves the tail of an item with children behind the content rewired into `new_child_elem`: a step of
/// `handle_lists`.
#[inline(never)]
fn carry_item_tail(tree: &mut Tree, child: NodeId, new_child_elem: NodeId) {
    let child_tail = tree.node(child).tail.clone();
    if let Some(last) = tree.last_child(new_child_elem)
        && text_chars_test(child_tail.as_deref())
    {
        let child_tail = child_tail.unwrap_or_default();
        let merged = match tree.node(last).tail.as_deref() {
            Some(last_tail) if text_chars_test(Some(last_tail)) => {
                format!("{last_tail} {child_tail}")
            }
            _ => child_tail.into_string(),
        };
        tree.node_mut(last).tail = Some(merged.into());
    }
}

/// Appends `new_child_elem` to the processed list when it holds text or an image: a step of `handle_lists`.
#[inline(never)]
fn keep_item(tree: &mut Tree, child: NodeId, new_child_elem: NodeId, processed_element: NodeId) {
    if is_text_element(tree, Some(new_child_elem))
        || tree.iter(new_child_elem, &["graphic"]).next().is_some()
    {
        update_elem_rendition(tree, child, new_child_elem);
        tree.append(processed_element, new_child_elem);
    }
}

/// Marks the source list done and returns the processed one when it holds text: the end of `handle_lists`.
#[inline(never)]
fn finish_list(tree: &mut Tree, element: NodeId, processed_element: NodeId) -> Option<NodeId> {
    tree.set_name(element, "done");
    if is_text_element(tree, Some(processed_element)) {
        update_elem_rendition(tree, element, processed_element);
        return Some(processed_element);
    }
    None
}

/// Whether the element is a code element by common structural markers.
// upstream: main_extractor.py::is_code_block_element
fn is_code_block_element(tree: &Tree, element: NodeId) -> bool {
    // pip
    if has_content(tree.get(element, "lang")) || tree.tag(element) == "code" {
        return true;
    }
    // GitHub, Pygments, and Python-Markdown's codehilite
    let parent = tree.node(element).parent();
    if parent.is_some_and(|parent| {
        tree.get(parent, "class")
            .is_some_and(|class| class.contains("highlight") || class.contains("codehilite"))
    }) {
        return true;
    }
    // highlightjs
    let is_blank = |text: Option<&str>| pystr::strip(text.unwrap_or("")).is_empty();
    let code = tree
        .children(element)
        .find(|&child| tree.tag(child) == "code");
    code.is_some_and(|code| {
        tree.child_count(element) == 1
            && is_blank(tree.node(element).text.as_deref())
            && is_blank(tree.node(code).tail.as_deref())
    })
}

/// Turns `element` into a properly tagged code block; the source and its descendants become
/// `done`.
// upstream: main_extractor.py::handle_code_blocks
pub fn handle_code_blocks(
    tree: &mut Tree,
    element: NodeId,
    call: &Call<'_>,
) -> Result<NodeId, ExtractError> {
    let processed = tree.copy(element, call)?;
    rename_done(tree, LiveIter::new(tree, element, &[]), call)?;
    tree.set_name(processed, "code");
    Ok(processed)
}

/// Processes quote elements.
// upstream: main_extractor.py::handle_quotes
pub fn handle_quotes(
    tree: &mut Tree,
    element: NodeId,
    ctx: &Ctx<'_>,
) -> Result<Option<NodeId>, ExtractError> {
    if is_code_block_element(tree, element) {
        return handle_code_blocks(tree, element, ctx.call).map(Some);
    }

    let processed_element = tree.new_element_like(element);
    update_elem_rendition(tree, element, processed_element);
    process_nested_elements(tree, element, processed_element, ctx)?;
    if is_text_element(tree, Some(processed_element)) {
        // avoid double/nested tags
        tree.strip_tags(processed_element, &["quote"]);
        return Ok(Some(processed_element));
    }
    Ok(None)
}

/// Handles diverse or unknown elements in the scope of relevant tags.
// upstream: main_extractor.py::handle_other_elements
pub fn handle_other_elements(
    tree: &mut Tree,
    element: NodeId,
    potential_tags: &[&str],
    ctx: &Ctx<'_>,
) -> Result<Option<NodeId>, ExtractError> {
    let is_div = tree.tag(element) == "div";
    // handle w3schools code
    if is_div
        && tree
            .get(element, "class")
            .is_some_and(|class| class.contains("w3-code"))
    {
        return handle_code_blocks(tree, element, ctx.call).map(Some);
    }

    if !is_div || !potential_tags.contains(&"div") {
        return Ok(None);
    }

    // a wrapper with children and no text of its own is discarded right after anyway; reaching
    // `handle_textnode` would let the dedup probe count its children's text
    if tree.child_count(element) > 0 && !text_chars_test(tree.node(element).text.as_deref()) {
        return Ok(None);
    }

    let Some(processed) = handle_textnode(tree, element, ctx, false, true) else {
        return Ok(None);
    };
    if !text_chars_test(tree.node(processed).text.as_deref()) {
        return Ok(None);
    }
    tree.clear_attrs(processed);
    tree.set_name(processed, "p");
    Ok(Some(processed))
}

/// Processes a paragraph along with its children, trims and cleans the content. The entry of the walk,
/// at step 0: fails with `Rejection::TreeTooLarge(TreeLimit::RecursionDepth)` when carried inline
/// elements nest past `MAX_DEPTH` steps (D-32).
// upstream: main_extractor.py::handle_paragraphs
pub fn handle_paragraphs(
    tree: &mut Tree,
    element: NodeId,
    potential_tags: &[&str],
    ctx: &Ctx<'_>,
) -> Result<Option<NodeId>, ExtractError> {
    handle_paragraphs_at(tree, element, potential_tags, ctx, 0)
}

/// `handle_paragraphs` at step `depth`, the count of the walk that reached the paragraph.
fn handle_paragraphs_at(
    tree: &mut Tree,
    element: NodeId,
    potential_tags: &[&str],
    ctx: &Ctx<'_>,
    depth: usize,
) -> Result<Option<NodeId>, ExtractError> {
    if tree.child_count(element) == 0 {
        return Ok(process_node(tree, element, ctx));
    }

    let processed_element = tree.new_element_like(element);
    // unexpected children, foreign ones included: keep their text in place
    tree.strip_tags_where(element, |tree, node| {
        let tag = tree.tag(node);
        !(tag == "done" || potential_tags.contains(&tag))
    });
    let mut walk = LiveIter::new(tree, element, &[]);
    let mut visited = 0usize;
    while let Some(child) = walk.next(tree) {
        tick(&mut visited, ctx.call)?;
        if let Some(processed_child) = handle_textnode(tree, child, ctx, false, true) {
            if tree.tag(processed_child) == "p" {
                let text = join_nonempty(
                    tree.node(processed_element).text.as_deref(),
                    tree.node(processed_child).text.as_deref(),
                );
                tree.node_mut(processed_element).text = Some(text.into());
                tree.set_name(child, "done");
                continue;
            }
            let mut newsub = tree.new_element_like(child);
            if in_tags(tree, processed_child, INLINE_CONSUMING) {
                // carry inline children verbatim (ref/hi/del wrapping formatting)
                if wraps_inline(tree, processed_child) {
                    define_newelem(
                        tree,
                        Some(processed_child),
                        processed_element,
                        true,
                        ctx.call,
                        depth,
                    )?;
                    tree.set_name(child, "done");
                    continue;
                }
                let items: Vec<NodeId> = tree.children(processed_child).collect();
                for &item in &items {
                    tick(&mut visited, ctx.call)?;
                    let node = tree.node(item);
                    if tree.tag(item) == "lb" && has_content(node.tail.as_deref()) {
                        let tail = node
                            .tail
                            .as_deref()
                            .unwrap_or("")
                            .trim_start_matches(pystr::is_space);
                        tree.node_mut(item).tail = Some(format!(" {tail}").into());
                    } else if text_chars_test(node.text.as_deref()) {
                        let text = format!(" {}", node.text.as_deref().unwrap_or(""));
                        tree.node_mut(item).text = Some(text.into());
                    }
                }
                let direct: HashSet<LocalName> = items
                    .iter()
                    .map(|&item| tree.node(item).name.clone())
                    .collect();
                tree.strip_tags_where(processed_child, |tree, node| {
                    direct.contains(&tree.node(node).name)
                });
                copy_attrs(tree, child, newsub);
            }
            let node = tree.node(processed_child);
            let (text, tail) = (node.text.clone(), node.tail.clone());
            let node = tree.node_mut(newsub);
            node.text = text;
            node.tail = tail;

            if tree.tag(processed_child) == "graphic"
                && let Some(image) = handle_image(tree, processed_child, Some(ctx))?
            {
                newsub = image;
            }
            tree.append(processed_element, newsub);
        }
        tree.set_name(child, "done");
    }
    if let Some(last) = tree.last_child(processed_element) {
        if tree.tag(last) == "lb" && tree.node(last).tail.is_none() {
            delete_element(tree, last, true);
        }
        return Ok(Some(processed_element));
    }
    // text_chars_test, not truthiness: layout wrappers (clearfix/spacer divs, cleared-out ad
    // slots) leave indentation-only text
    Ok(text_chars_test(tree.node(processed_element).text.as_deref()).then_some(processed_element))
}

/// Processes an image element and its relevant attributes. Without `options.url` a leading `//`
/// becomes `http://`; with it the source is joined to the page URL, which fails with
/// `Rejection::InvalidValue` where upstream's `urljoin` raises `ValueError`. A joined
/// source the pass's base budget cannot cover keeps the form it has without a URL (D-38).
// upstream: main_extractor.py::handle_image
pub fn handle_image(
    tree: &mut Tree,
    element: NodeId,
    ctx: Option<&Ctx<'_>>,
) -> Result<Option<NodeId>, ExtractError> {
    let Some(link) = image_src(tree, element) else {
        return Ok(None);
    };
    let url = ctx.and_then(|ctx| ctx.options.url.as_deref());
    // a spent budget stays spent: the later joins would be wasted work
    let resolved = match url {
        Some(url) if !link.starts_with("http") && !ctx.is_some_and(Ctx::base_exhausted) => {
            Some(urljoin(url, link).map_err(|_| ExtractError::Rejected(Rejection::InvalidValue))?)
        }
        _ => None,
    };
    let link = if link.starts_with("http") {
        link.to_string()
    } else if let Some(resolved) = resolved
        // deviation: D-38 (a target the base budget cannot cover stays as it is without a base)
        && ctx.is_some_and(|ctx| ctx.spend_base(resolved.len().saturating_sub(link.len())))
    {
        resolved
    } else {
        match link.strip_prefix("//") {
            Some(rest) => format!("http://{rest}"),
            None => link.to_string(),
        }
    };

    let alt = tree.get(element, "alt").map(str::to_string);
    let title = tree.get(element, "title").map(str::to_string);
    let tail = tree.node(element).tail.clone();
    let processed = tree.new_element_like(element);
    tree.set(processed, "src", &link);
    if let Some(alt) = alt.filter(|alt| !alt.is_empty()) {
        tree.set(processed, "alt", &alt);
    }
    if let Some(title) = title.filter(|title| !title.is_empty()) {
        tree.set(processed, "title", &title);
    }
    tree.node_mut(processed).tail = tail;
    Ok(Some(processed))
}

/// Processes a text element and determines how to deal with its content.
// upstream: main_extractor.py::handle_textelem
pub fn handle_textelem(
    tree: &mut Tree,
    element: NodeId,
    potential_tags: &[&str],
    ctx: &Ctx<'_>,
) -> Result<Option<NodeId>, ExtractError> {
    if tree.tag(element) == "list" {
        handle_lists(tree, element, ctx)
    } else if in_tags(tree, element, CODES_QUOTES) {
        handle_quotes(tree, element, ctx)
    } else if tree.tag(element) == "head" {
        handle_titles(tree, element, ctx)
    } else if tree.tag(element) == "p" {
        handle_paragraphs(tree, element, potential_tags, ctx)
    } else if tree.tag(element) == "lb" {
        if !text_chars_test(tree.node(element).tail.as_deref()) {
            return Ok(None);
        }
        let Some(this_element) = process_node(tree, element, ctx) else {
            return Ok(None);
        };
        let new_element = tree.new_element("p");
        tree.node_mut(new_element).text = tree.node(this_element).tail.clone();
        Ok(Some(new_element))
    } else if in_tags(tree, element, INLINE_CONSUMING) {
        Ok(handle_formatting(tree, element, ctx))
    } else if tree.tag(element) == "table" && potential_tags.contains(&"table") {
        handle_table(tree, element, potential_tags, ctx)
    } else if tree.tag(element) == "graphic" && potential_tags.contains(&"graphic") {
        handle_image(tree, element, Some(ctx))
    } else {
        handle_other_elements(tree, element, potential_tags, ctx)
    }
}

#[cfg(test)]
mod tests;
