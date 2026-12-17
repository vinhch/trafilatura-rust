//! The cleaning pass of upstream `htmlprocessing.py::tree_cleaning` over caller-given lists.

use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet};

use crate::cancel::{CHECK_INTERVAL, Call};
use crate::context::Ctx;
use crate::dom::{LiveIter, NodeId, Tree};
use crate::error::ExtractError;
use crate::pystr;
use crate::settings::Focus;
use crate::utils::image_src;
use crate::xml::delete_element;

use super::{
    ALTERNATE_CONTENT, PRESERVE_IMG_CLEANING, UNDO_MAX_WORDS, char_len, collect_tagged, prune_html,
    recover_math,
};

/// Removes the first `item` from `list`, like a set's `discard`; false when it is not there.
fn remove_first(list: &mut Vec<&str>, item: &str) -> bool {
    match list.iter().position(|&listed| listed == item) {
        Some(index) => {
            list.remove(index);
            true
        }
        None => false,
    }
}

/// Deletes the `form` elements below `root`, except those holding more than half of the text of
/// the tree: a layout wrapper (ASP.NET WebForms puts the whole page in one form) becomes a `div`.
/// Checks `call` about every `CHECK_INTERVAL` nodes.
// upstream: htmlprocessing.py::_handle_forms
fn handle_forms(tree: &mut Tree, root: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    let forms = collect_tagged(tree, call, tree.iter(root, &[]), &["form"])?;
    if forms.is_empty() {
        return Ok(());
    }
    // measured once, after the other elements are gone, so script and head text cannot skew it
    // upstream counts the untrimmed text_content, so char_len, not trimmed_len
    let total = char_len(tree, root);
    for (index, form) in forms.into_iter().enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if total != 0 && char_len(tree, form) as f64 > total as f64 / 2.0 {
            tree.set_name(form, "div");
        } else {
            delete_element(tree, form, true);
        }
    }
    Ok(())
}

/// Moves each `tfoot` to the end of its `table`: a footer row group may come before the body in the
/// markup but is shown below it, so a "Total" row stays under the rows it sums. Checks `call` about
/// every `CHECK_INTERVAL` nodes.
/// Serves the tfoot step of `tree_cleaning`, which does the same move.
fn move_footers_last(tree: &mut Tree, root: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    let footers = collect_tagged(tree, call, tree.iter(root, &[]), &["tfoot"])?;
    for (index, footer) in footers.into_iter().enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if let Some(table) = tree.node(footer).parent()
            && tree.tag(table) == "table"
        {
            tree.append(table, footer);
        }
    }
    Ok(())
}

/// Renames the `td` of every `.//thead/tr/td` to `th`: the cells of a head row group are header
/// cells even when written as `td`, which can no longer be told once `thead` is stripped. Checks
/// `call` about every `CHECK_INTERVAL` nodes.
/// Serves the thead step of `tree_cleaning`, which does the same rename.
fn retag_head_cells(tree: &mut Tree, root: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    let heads = collect_tagged(tree, call, tree.iterdescendants(root, &[]), &["thead"])?;
    let mut visited = 0usize;
    for head in heads {
        let rows: Vec<NodeId> = tree
            .children(head)
            .filter(|&row| tree.tag(row) == "tr")
            .collect();
        for row in rows {
            if visited.is_multiple_of(CHECK_INTERVAL) {
                call.check()?;
            }
            visited = visited.saturating_add(1);
            let cells: Vec<NodeId> = tree
                .children(row)
                .filter(|&cell| tree.tag(cell) == "td")
                .collect();
            for cell in cells {
                tree.set_name(cell, "th");
            }
        }
    }
    Ok(())
}

/// Deletes every `template` below `root` that has neither `shadowrootmode` nor `shadowroot`, with
/// its content and keeping its tail; an empty attribute value counts as present. Checks `call`
/// about every `CHECK_INTERVAL` nodes.
/// Serves the template step of `tree_cleaning`, which deletes the same elements.
fn delete_templates(tree: &mut Tree, root: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    let templates = collect_tagged(tree, call, tree.iter(root, &[]), &["template"])?;
    for (index, template) in templates.into_iter().enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if tree.get(template, "shadowrootmode").is_none()
            && tree.get(template, "shadowroot").is_none()
        {
            delete_element(tree, template, true);
        }
    }
    Ok(())
}

/// The sources of the images below `parent` that have no `noscript` ancestor. Checks `call` about
/// every `CHECK_INTERVAL` nodes. Serves `lift_noscript_images`; it matches no single upstream
/// function.
fn image_sources_outside_noscript(
    tree: &Tree,
    parent: NodeId,
    call: &Call<'_>,
) -> Result<HashSet<String>, ExtractError> {
    let images = collect_tagged(tree, call, tree.iter(parent, &[]), &["img"])?;
    Ok(images
        .into_iter()
        .filter(|&image| tree.iterancestors(image, &["noscript"]).next().is_none())
        .filter_map(|image| image_src(tree, image))
        .map(str::to_owned)
        .collect())
}

/// Moves the images of each `noscript` below `root` in front of it, the fallback of lazy loading,
/// except an image without a source, a tracking pixel (`width` of `1`) and a copy of an image
/// already in the same parent. A parent's sources are collected once, whatever the number of its
/// `noscript` children. Checks `call` per `noscript` and about every `CHECK_INTERVAL` nodes of
/// the walks it makes.
/// Serves the noscript step of `tree_cleaning`, which lifts the same images.
fn lift_noscript_images(
    tree: &mut Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    let noscripts = collect_tagged(tree, call, tree.iter(root, &[]), &["noscript"])?;
    let mut seen: HashMap<Option<NodeId>, HashSet<String>> = HashMap::new();
    for noscript in noscripts {
        call.check()?;
        let parent = tree.node(noscript).parent();
        let present = match seen.entry(parent) {
            Entry::Occupied(entry) => entry.into_mut(),
            Entry::Vacant(entry) => entry.insert(match parent {
                Some(parent) => image_sources_outside_noscript(tree, parent, call)?,
                None => HashSet::new(),
            }),
        };
        let images = collect_tagged(tree, call, tree.iter(noscript, &[]), &["img"])?;
        for image in images {
            let Some(src) = image_src(tree, image) else {
                continue;
            };
            if src.is_empty() || present.contains(src) || tree.get(image, "width") == Some("1") {
                continue;
            }
            let src = src.to_owned();
            tree.node_mut(image).tail = None;
            tree.add_previous(noscript, image);
            present.insert(src);
        }
    }
    Ok(())
}

/// Strips every element below `root` whose tag name holds a colon, keeping its text. Checks `call`
/// about every `CHECK_INTERVAL` nodes.
/// Serves the prefixed-tag step of `tree_cleaning`, which strips the same elements.
fn strip_prefixed_tags(tree: &mut Tree, root: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    let mut prefixed = false;
    for (index, node) in tree.iter(root, &[]).enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if tree.tag(node).contains(':') {
            prefixed = true;
            break;
        }
    }
    if prefixed {
        tree.strip_tags_where(root, |tree, node| tree.tag(node).contains(':'));
    }
    Ok(())
}

/// `tree_cleaning` over the given lists in place of `MANUALLY_CLEANED` and `MANUALLY_STRIPPED`,
/// which users mutate upstream. A list without `form` keeps its forms, and one without `img` is
/// fine with `images` on, as upstream's `discard`. Checks `ctx.call` about every `CHECK_INTERVAL`
/// nodes of the walks it makes itself.
// upstream: htmlprocessing.py::tree_cleaning
// deviation: D-8
pub fn tree_cleaning_with(
    tree: &mut Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    cleaned: &[&str],
    stripped: &[&str],
) -> Result<NodeId, ExtractError> {
    let call = ctx.call;
    let mut root = root;
    // salvage formulas before <math> is discarded along with its subtree
    recover_math(tree, root, call)?;
    let mut cleaning_list = cleaned.to_vec();
    let mut stripping_list = stripped.to_vec();
    // forms are handled below, once the rest of the noise is gone; a list without "form" keeps them
    let clean_forms = remove_first(&mut cleaning_list, "form");
    if !ctx.options.tables {
        cleaning_list.extend(["table", "td", "th", "tr"]);
    } else {
        // figures holding a table (#301) and ARIA layout tables (role=presentation/none); the
        // renaming goes through a live walk, as upstream edits inside `tree.iter`
        let tags = ["figure", "table"];
        let mut walk = LiveIter::new(tree, root, &tags);
        let mut visited = 0usize;
        while let Some(element) = walk.next(tree) {
            if visited.is_multiple_of(CHECK_INTERVAL) {
                call.check()?;
            }
            visited = visited.saturating_add(1);
            let reclassify = if tree.tag(element) == "figure" {
                tree.find(element, "table").is_some()
            } else {
                matches!(tree.get(element, "role"), Some("presentation" | "none"))
            };
            if reclassify {
                tree.set_name(element, "div");
            }
        }
        move_footers_last(tree, root, call)?;
        retag_head_cells(tree, root, call)?;
    }
    if ctx.options.images {
        // many websites have <img> inside <figure> or <picture> or <source> tag
        cleaning_list.retain(|tag| !PRESERVE_IMG_CLEANING.contains(tag));
        remove_first(&mut stripping_list, "img");
        // <noscript> is removed below: keep its images, except tracking pixels and copies of an
        // image already in the same parent
        if cleaning_list.contains(&"noscript") {
            lift_noscript_images(tree, root, call)?;
        }
    }

    // a template is inert markup a script may clone and is never shown as it is, unless it is a
    // declarative shadow root, which the browser renders in place (and which stays stripped below)
    delete_templates(tree, root, call)?;

    // strip targeted elements
    tree.strip_tags(root, &stripping_list);

    // undo the deletions if they remove every paragraph and leave almost no text, e.g. a page
    // swallowed by an unclosed <aside> or <button> (copy only if none can survive)
    let backup = if every_counted_paragraph_is_removed(tree, root, &cleaning_list, call)? {
        Some(tree.copy(root, call)?)
    } else {
        None
    };
    tree.strip_elements(root, &cleaning_list, false, call)?;
    if let Some(copy) = backup
        && (ctx.options.focus == Focus::Recall || fewer_words_than_undo_max(tree, root, call)?)
    {
        root = copy;
        // honour tables=False, recall keeps them
        if !ctx.options.tables && ctx.options.focus != Focus::Recall {
            tree.strip_tags(root, &["table", "tr", "td", "th"]);
        }
    }

    // prefixed tags like Word's <o:p> or <fb:like> are not valid element names in the output
    strip_prefixed_tags(tree, root, call)?;

    // the readers from here on would see a script or style without its text; `bare_extraction`
    // then runs again on a full parse, so the output stays upstream's
    if tree.holds_dropped_text(root, call)? {
        tree.needs_script_text = true;
    }

    if clean_forms {
        handle_forms(tree, root, call)?;
    }

    prune_html(tree, root, ctx.options.focus, call)?;
    Ok(root)
}

/// Whether the tree holds a `p` outside `ALTERNATE_CONTENT` and none of those survives
/// `cleaning_list`: a `p` survives when it is not itself listed and has no listed ancestor, the
/// root included. Checks `call` about every `CHECK_INTERVAL` nodes.
/// Serves the undo rule of `tree_cleaning`, which tests the same condition on the copy.
fn every_counted_paragraph_is_removed(
    tree: &Tree,
    root: NodeId,
    cleaning_list: &[&str],
    call: &Call<'_>,
) -> Result<bool, ExtractError> {
    let mut counted = false;
    for (index, node) in tree.iter(root, &[]).enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if tree.tag(node) != "p" || tree.iterancestors(node, ALTERNATE_CONTENT).next().is_some() {
            continue;
        }
        // lxml matches no ancestor against an empty list; an empty `tags` here would match them all
        let survives = !cleaning_list.contains(&"p")
            && (cleaning_list.is_empty()
                || tree.iterancestors(node, cleaning_list).next().is_none());
        if survives {
            return Ok(false);
        }
        counted = true;
    }
    Ok(counted)
}

/// Whether `len(" ".join(tree.itertext()).split()) < UNDO_MAX_WORDS`, counted piece by piece so no
/// joined text is built: a word split across two pieces counts twice, as the join makes it two.
/// Stops at `UNDO_MAX_WORDS` and checks `call` about every `CHECK_INTERVAL` pieces.
/// Serves the undo check of `tree_cleaning`, which compares the same count.
fn fewer_words_than_undo_max(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<bool, ExtractError> {
    let mut words = 0usize;
    for (index, piece) in tree.itertext(root).enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        words += pystr::split_whitespace(piece).take(UNDO_MAX_WORDS).count();
        if words >= UNDO_MAX_WORDS {
            return Ok(false);
        }
    }
    Ok(true)
}
