//! The body, comment and section handlers of upstream `main_extractor.py`.

use std::collections::HashSet;

use crate::cancel::Call;
use crate::context::Ctx;
use crate::dom::{NodeId, Tree};
use crate::error::ExtractError;
use crate::html_processing::{
    delete_by_link_density, handle_textnode, has_content, link_density_test_tables, process_node,
    prune_unwanted_nodes, tick,
};
use crate::pystr;
use crate::settings::{
    DEDUPE_SCAN_CAP, Focus, INLINE_FORMATTABLE, MIN_DUPLICATE_LENGTH, TAG_CATALOG,
};
use crate::utils::sanitize_tree;
use crate::utils::{SPACING_PROTECTED, text_chars_test, trim_owned};
use crate::xml::{delete_element, strip_block_whitespace};
use crate::xpaths::select;
use crate::xpaths::{
    BODY_XPATH, COMMENTS_DISCARD_XPATH, COMMENTS_DIV_TEXT_XPATH, COMMENTS_XPATH,
    DISCARD_IMAGE_ELEMENTS, OVERALL_DISCARD_XPATH, PRECISION_DISCARD_XPATH, TEASER_DISCARD_XPATH,
};

use super::{
    DEFERRED_ATTR, NOT_AT_THE_END, REBUILT_BLOCKS, elem_text, handle_paragraphs, handle_textelem,
    in_tags,
};

/// Rule-based deletion of targeted document sections below `root`, in place; `keep_teasers`
/// spares the teaser-class blocks, which some sites wrap around real content.
// upstream: main_extractor.py::prune_unwanted_sections
pub fn prune_unwanted_sections(
    tree: &mut Tree,
    root: NodeId,
    potential_tags: &[&str],
    ctx: &Ctx<'_>,
    keep_teasers: bool,
) -> Result<(), ExtractError> {
    let call = ctx.call;
    let focus = ctx.options.focus;
    let favor_precision = focus == Focus::Precision;
    prune_unwanted_nodes(tree, root, OVERALL_DISCARD_XPATH, true, call)?;
    if !potential_tags.contains(&"graphic") {
        prune_unwanted_nodes(tree, root, DISCARD_IMAGE_ELEMENTS, false, call)?;
    }
    if focus != Focus::Recall {
        if !keep_teasers {
            prune_unwanted_nodes(tree, root, TEASER_DISCARD_XPATH, false, call)?;
        }
        if favor_precision {
            prune_unwanted_nodes(tree, root, PRECISION_DISCARD_XPATH, false, call)?;
        }
    }
    for _ in 0..2 {
        delete_by_link_density(tree, root, "div", true, favor_precision, call)?;
        delete_by_link_density(tree, root, "list", false, favor_precision, call)?;
        delete_by_link_density(tree, root, "p", false, favor_precision, call)?;
    }
    if potential_tags.contains(&"table") || favor_precision {
        // collected before deleting: a table removed mid-walk would take its nested tables with it
        let mut visited = 0usize;
        let mut boilerplate_tables = Vec::new();
        for table in tree.iter(root, &["table"]) {
            tick(&mut visited, call)?;
            if link_density_test_tables(tree, table, call)? {
                boilerplate_tables.push(table);
            }
        }
        for table in boilerplate_tables {
            tick(&mut visited, call)?;
            delete_element(tree, table, false);
        }
    }
    if favor_precision {
        let mut visited = 0usize;
        while let Some(last) = tree.last_child(root)
            && tree.tag(last) == "head"
        {
            tick(&mut visited, call)?;
            delete_element(tree, last, false);
        }
        delete_by_link_density(tree, root, "head", false, true, call)?;
        delete_by_link_density(tree, root, "quote", false, true, call)?;
    }
    // after the link density tests, which need the refs
    let stripped: &[&str] = if potential_tags.contains(&"ref") {
        &["span"]
    } else {
        &["span", "ref"]
    };
    tree.strip_tags(root, stripped);
    Ok(())
}

/// The `src` of every `graphic` at or below `node`; `None` for one without it.
fn graphic_sources(
    tree: &Tree,
    node: NodeId,
    call: &Call<'_>,
) -> Result<HashSet<Option<Box<str>>>, ExtractError> {
    let mut visited = 0usize;
    let mut sources = HashSet::new();
    for graphic in tree.iter(node, &["graphic"]) {
        tick(&mut visited, call)?;
        sources.insert(tree.get(graphic, "src").map(Box::from));
    }
    Ok(sources)
}

/// Looks for the wild elements the main pass left, outside the determined frame and throughout
/// the document, and appends the ones whose text `result_body` does not hold yet. `potential_tags`
/// defaults to `TAG_CATALOG`; `consumed` holds elements the main pass already took.
///
/// Do not widen the search expression without benchmarking the full suite: recovered text raises
/// the extracted length, which can suppress the stronger rescues that run after this one.
// upstream: main_extractor.py::recover_wild_text
pub fn recover_wild_text(
    tree: &mut Tree,
    root: NodeId,
    result_body: NodeId,
    ctx: &Ctx<'_>,
    potential_tags: Option<&[&str]>,
    consumed: Option<&HashSet<NodeId>>,
) -> Result<(), ExtractError> {
    let call = ctx.call;
    // a copy: the recall branch adds tags, which must not leak back to the caller
    let mut potential_tags: Vec<&str> = potential_tags.unwrap_or(TAG_CATALOG).to_vec();
    let recall = ctx.options.focus == Focus::Recall;
    if recall {
        for tag in ["div", "lb"] {
            if !potential_tags.contains(&tag) {
                potential_tags.push(tag);
            }
        }
    }
    // blockquote, pre and q are already renamed to quote and code by convert_tags
    // deviation: D-1, keep_teasers is options.fast, which is true here
    prune_unwanted_sections(tree, root, &potential_tags, ctx, true)?;
    // `.//code|.//p|.//quote|.//table|.//div[contains(@class, 'w3-code')]`, plus
    // `|.//div|.//lb|.//list` in recall, or in balanced focus
    // `|.//list[preceding-sibling::*[1][self::p][<its text ends with a colon>]]` (#431): one
    // walk in document order
    let balanced = ctx.options.focus == Focus::Balanced;
    let candidates = select::descendants(tree, root, call, |tree, node| match tree.tag(node) {
        "code" | "p" | "quote" | "table" => true,
        "div" => recall || select::attr(tree, node, "class").contains("w3-code"),
        "lb" => recall,
        "list" => {
            recall
                || (balanced
                    && tree
                        .node(node)
                        .prev_sibling()
                        .is_some_and(|previous| tree.tag(previous) == "p"))
        }
        _ => false,
    })?;
    // the colon test reads the paragraphs before any of them is processed, as the selection does
    let mut visited = 0usize;
    let mut subelems = Vec::with_capacity(candidates.len());
    for candidate in candidates {
        tick(&mut visited, call)?;
        if balanced && tree.tag(candidate) == "list" && !follows_colon(tree, candidate, call)? {
            continue;
        }
        subelems.push(candidate);
    }
    // dedup against the snapshot taken before this pass: exact match, or a length-gated
    // substring (a paragraph folded into its list container)
    let mut elem_texts: Vec<String> = Vec::new();
    for element in tree.children(result_body) {
        tick(&mut visited, call)?;
        elem_texts.push(elem_text(tree, element));
    }
    // newline-joined (trimmed element text has no newline), so no substring match spans two
    // elements; `existing_len` counts code points
    let mut existing = String::new();
    let mut existing_len = 0usize;
    for text in elem_texts.iter().filter(|text| !text.is_empty()) {
        if !existing.is_empty() {
            existing.push('\n');
            existing_len = existing_len.saturating_add(1);
        }
        existing.push_str(text);
        existing_len = existing_len.saturating_add(text.chars().count());
    }
    let mut existing_elems: HashSet<String> = elem_texts.into_iter().collect();
    // elements emitted or deduped whole: their descendants are covered
    let mut handled: HashSet<NodeId> = HashSet::new();
    // the graphic sources of `result_body`, built on the first image-only block; nothing in this
    // loop removes a graphic from the body or edits a `src` there, so appends are the only change
    let mut body_sources: Option<HashSet<Option<Box<str>>>> = None;
    for subelem in subelems {
        tick(&mut visited, call)?;
        if consumed.is_some_and(|consumed| consumed.contains(&subelem))
            || tree
                .iterancestors(subelem, &[])
                .any(|ancestor| handled.contains(&ancestor))
        {
            continue;
        }
        let Some(processed) = handle_textelem(tree, subelem, &potential_tags, ctx)? else {
            continue;
        };
        if processed == subelem {
            handled.insert(subelem);
        }
        let text = elem_text(tree, processed);
        // image-only blocks have no text to compare: check their sources against the live body
        if text.is_empty() {
            let images = graphic_sources(tree, processed, call)?;
            if !images.is_empty() {
                let body = match &mut body_sources {
                    Some(body) => body,
                    None => body_sources.insert(graphic_sources(tree, result_body, call)?),
                };
                if images.is_subset(body) {
                    continue;
                }
            }
        }
        // past the cap the substring scan is skipped and `existing` stops growing
        let under_cap = existing_len <= DEDUPE_SCAN_CAP;
        // a copy carrying its source tail is a fragment of a text run: no length gate
        let tail = tree.node(processed).tail.as_deref();
        let fragment = if text_chars_test(tail) {
            trim_owned(format!("{text}{}", tail.unwrap_or_default()))
        } else {
            String::new()
        };
        if !text.is_empty()
            && (existing_elems.contains(&text)
                || (under_cap
                    && ((text.chars().count() > MIN_DUPLICATE_LENGTH && existing.contains(&text))
                        || (!fragment.is_empty() && existing.contains(&fragment)))))
        {
            continue;
        }
        // in balanced focus only the colon rule adds lists here
        if balanced && tree.tag(processed) == "list" {
            tree.set(processed, DEFERRED_ATTR, "1");
        }
        tree.append(result_body, processed);
        if let Some(body) = &mut body_sources {
            body.extend(graphic_sources(tree, processed, call)?);
        }
        if under_cap {
            let added = if fragment.is_empty() {
                &text
            } else {
                &fragment
            };
            existing.push('\n');
            existing.push_str(added);
            existing_len = existing_len
                .saturating_add(1)
                .saturating_add(added.chars().count());
        }
        existing_elems.insert(text);
    }
    Ok(())
}

/// `" ".join(element.itertext()).strip()`: lxml's empty text nodes count as pieces, so two adjacent
/// separators can leave a double space.
fn joined_text(tree: &Tree, element: NodeId) -> String {
    join_pieces(tree.itertext_lxml(element))
}

fn join_pieces<'t>(pieces: impl Iterator<Item = &'t str>) -> String {
    let pieces: Vec<&str> = pieces.collect();
    pystr::strip(&pieces.join(" ")).to_string()
}

/// Whether the text of the paragraph before `list` ends with a colon once XPath's
/// `normalize-space` has trimmed it (space, tab, CR and LF only).
fn follows_colon(tree: &Tree, list: NodeId, call: &Call<'_>) -> Result<bool, ExtractError> {
    let Some(paragraph) = tree.node(list).prev_sibling() else {
        return Ok(false);
    };
    let mut visited = 0usize;
    let mut last = None;
    for piece in tree.itertext_lxml(paragraph) {
        tick(&mut visited, call)?;
        last = piece
            .chars()
            .rfind(|c| !matches!(c, ' ' | '\t' | '\r' | '\n'))
            .or(last);
    }
    Ok(last == Some(':'))
}

/// The lists recovered after a colon, still marked with `DEFERRED_ATTR`: direct children of `body`.
/// Checks `call` about every `CHECK_INTERVAL` children.
fn deferred_lists(tree: &Tree, body: NodeId, call: &Call<'_>) -> Result<Vec<NodeId>, ExtractError> {
    let mut visited = 0usize;
    let mut lists = Vec::new();
    for child in tree.children(body) {
        tick(&mut visited, call)?;
        if tree.tag(child) == "list" && tree.get(child, DEFERRED_ATTR).is_some() {
            lists.push(child);
        }
    }
    Ok(lists)
}

/// The text pieces of `body` outside the marked lists and their tails.
fn pieces_outside_deferred(tree: &Tree, body: NodeId) -> impl Iterator<Item = &str> {
    let own = tree.node(body).text.as_deref();
    let children = tree.children(body).flat_map(move |child| {
        let marked = tree.tag(child) == "list" && tree.get(child, DEFERRED_ATTR).is_some();
        let pieces = tree
            .itertext_lxml(child)
            .chain(tree.node(child).tail.as_deref());
        (!marked).then_some(pieces).into_iter().flatten()
    });
    own.into_iter().chain(children)
}

/// `len(" ".join(pieces).strip())` in code points, counted without building the string.
fn stripped_joined_len<'t>(
    pieces: impl Iterator<Item = &'t str>,
    call: &Call<'_>,
) -> Result<usize, ExtractError> {
    let mut visited = 0usize;
    let (mut count, mut trailing_spaces, mut leading) = (0usize, 0usize, true);
    for (index, piece) in pieces.enumerate() {
        tick(&mut visited, call)?;
        let separator = (index > 0).then_some(' ');
        for c in separator.into_iter().chain(piece.chars()) {
            let is_space = pystr::is_space(c);
            if leading && is_space {
                continue;
            }
            leading = false;
            count = count.saturating_add(1);
            trailing_spaces = if is_space {
                trailing_spaces.saturating_add(1)
            } else {
                0
            };
        }
    }
    Ok(count.saturating_sub(trailing_spaces))
}

/// The text of the rescued body for the rescue lengths: the lists recovered after a colon count
/// only when the rest of the text reaches `min_extracted_size` on its own, else they lose their mark.
/// Serves the rescue branch of `extract_content`, which makes the same choice on the same text.
fn rescue_text(
    tree: &mut Tree,
    body: NodeId,
    min_extracted_size: usize,
    call: &Call<'_>,
) -> Result<String, ExtractError> {
    let deferred = deferred_lists(tree, body, call)?;
    if deferred.is_empty() {
        return Ok(joined_text(tree, body));
    }
    if stripped_joined_len(pieces_outside_deferred(tree, body), call)? >= min_extracted_size {
        return Ok(join_pieces(pieces_outside_deferred(tree, body)));
    }
    for list in deferred {
        tree.remove_attr(list, DEFERRED_ATTR);
    }
    Ok(joined_text(tree, body))
}

/// Takes the mark off the lists recovered after a colon, which the cascade has now chosen with the
/// body; returns the body text recounted with them, `None` when no list carried the mark. Checks
/// `call` about every `CHECK_INTERVAL` children of `body`.
/// Serves the `deferred` step of `trafilatura_sequence`, which makes the same change to the body.
pub fn release_deferred(
    tree: &mut Tree,
    body: NodeId,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let deferred = deferred_lists(tree, body, call)?;
    if deferred.is_empty() {
        return Ok(None);
    }
    for list in deferred {
        tree.remove_attr(list, DEFERRED_ATTR);
    }
    Ok(Some(joined_text(tree, body)))
}

/// The input of the threshold of `_has_enough_paragraph_text`: whether the text nodes of the
/// paragraphs of the whole document exist at all (an empty one counts), and their joined length in
/// code points. A paragraph inside another is read once, with the outer one.
pub(super) fn paragraph_text(
    tree: &Tree,
    document: NodeId,
    call: &Call<'_>,
) -> Result<(bool, usize), ExtractError> {
    let mut visited = 0usize;
    let mut found = false;
    let mut length = 0usize;
    for paragraph in tree.iter(document, &["p"]) {
        tick(&mut visited, call)?;
        if tree.iterancestors(paragraph, &["p"]).next().is_some() {
            continue;
        }
        for piece in tree.itertext_lxml(paragraph) {
            tick(&mut visited, call)?;
            found = true;
            length = length.saturating_add(piece.chars().count());
        }
    }
    Ok((found, length))
}

/// Finds the main content below `root` with the `BODY_XPATH` expressions and returns the body it
/// builds, its text and the tags it allowed.
// upstream: main_extractor.py::_extract
pub(super) fn extract_body(
    tree: &mut Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
) -> Result<(NodeId, String, Vec<&'static str>), ExtractError> {
    let call = ctx.call;
    let options = &ctx.options;
    let mut potential_tags: Vec<&'static str> = TAG_CATALOG.to_vec();
    if options.tables {
        potential_tags.extend(["table", "td", "th", "tr"]);
    }
    if options.images {
        potential_tags.push("graphic");
    }
    if options.links {
        potential_tags.push("ref");
    }
    let result_body = tree.new_element("body");
    // `//` from any node reads the document the node is in, and the frame may be detached from it
    // by the time it is read
    let document = tree.root_of(root);
    let factor = if options.focus == Focus::Precision {
        1
    } else {
        3
    };
    for expr in BODY_XPATH {
        let Some(subtree) = expr(tree, root, call)?.into_iter().next() else {
            continue;
        };
        prune_unwanted_sections(tree, subtree, &potential_tags, ctx, false)?;
        if tree.child_count(subtree) == 0 {
            continue;
        }
        let (has_text, text_len) = paragraph_text(tree, document, call)?;
        if (!has_text || text_len < options.min_extracted_size.saturating_mul(factor))
            && !potential_tags.contains(&"div")
        {
            potential_tags.push("div");
        }

        let mut subelems = select::descendants(tree, subtree, call, |_, _| true)?;
        // a single text run (only lb or inline elements): process the frame itself. A foreign
        // element (svg, math) is neither: the name lists decide, not the namespace.
        let (mut only_lb, mut only_inline) = (!subelems.is_empty(), true);
        let mut visited = 0usize;
        for &subelem in &subelems {
            tick(&mut visited, call)?;
            let tag = tree.tag(subelem);
            only_lb &= tag == "lb";
            only_inline &= tag == "lb" || INLINE_FORMATTABLE.contains(&tag);
        }
        let single_run = only_lb
            || (tree.tag(subtree) == "div" && potential_tags.contains(&"div") && only_inline);
        if single_run {
            subelems = vec![subtree];
        }
        // the frame's own text before its first child, kept if the frame is accepted
        let start = tree.child_count(result_body);
        let lead = if !single_run && text_chars_test(tree.node(subtree).text.as_deref()) {
            let lead = tree.new_element("p");
            tree.node_mut(lead).text = tree.node(subtree).text.clone();
            process_node(tree, lead, ctx)
        } else {
            None
        };
        for elem in subelems {
            tick(&mut visited, call)?;
            // a text-bearing div moves into result_body as a whole, and its descendants are still
            // in `subelems`: revisiting one would emit its text twice
            if tree.root_of(elem) == result_body {
                continue;
            }
            // handlers may rename the element to "done", so read these first
            let rebuilt = in_tags(tree, elem, REBUILT_BLOCKS);
            let tail = tree.node(elem).tail.clone();
            let processed = handle_textelem(tree, elem, &potential_tags, ctx)?;
            if let Some(processed) = processed {
                tree.append(result_body, processed);
                // a copy leaves its source behind for a later, wider subtree
                if tree.root_of(elem) != result_body {
                    tree.set_name(elem, "done");
                }
            }
            // text right after a rebuilt block is a paragraph of its own, like an lb tail, unless
            // the handler already carried it over (a code block copied as a whole)
            if rebuilt
                && text_chars_test(tail.as_deref())
                && processed.is_none_or(|processed| tree.node(processed).tail.is_none())
            {
                let tail_elem = tree.new_element("p");
                tree.node_mut(tail_elem).text = tail;
                if process_node(tree, tail_elem, ctx).is_some() {
                    tree.append(result_body, tail_elem);
                }
            }
        }
        while let Some(last) = tree.last_child(result_body)
            && in_tags(tree, last, NOT_AT_THE_END)
        {
            tick(&mut visited, call)?;
            delete_element(tree, last, false);
        }
        // exit once there is real content, not just a lone image
        let content = tree
            .children(result_body)
            .filter(|&child| tree.tag(child) != "graphic")
            .take(2)
            .count();
        if content > 1 {
            if let Some(lead) = lead {
                tree.insert(result_body, start, lead);
            }
            break;
        }
    }
    let temp_text = joined_text(tree, result_body);
    Ok((result_body, temp_text, potential_tags))
}

/// Finds the main content of a page using a set of XPath expressions, then extracts relevant
/// elements, strips them of unwanted subparts and converts them. Returns the body and the text
/// taken before the final cleanup; the tree is edited in place.
// upstream: main_extractor.py::extract_content
pub fn extract_content(
    tree: &mut Tree,
    cleaned_root: NodeId,
    ctx: &Ctx<'_>,
) -> Result<(NodeId, String), ExtractError> {
    let call = ctx.call;
    call.check()?;
    let backup = tree.copy(cleaned_root, call)?;
    // source order before the main pass moves elements, the backup keeps it
    let mut visited = 0usize;
    let mut order = Vec::new();
    for node in tree.iter(cleaned_root, &[]) {
        tick(&mut visited, call)?;
        order.push(node);
    }

    let (result_body, mut temp_text, potential_tags) = extract_body(tree, cleaned_root, ctx)?;

    if tree.child_count(result_body) == 0
        || temp_text.chars().count() < ctx.options.min_extracted_size
    {
        // copies of what the main pass consumed are not recovered again. Both walks cover the same
        // tree, taken before anything moved, so the pairs line up.
        let mut consumed = HashSet::new();
        let twins: Vec<NodeId> = tree.iter(backup, &[]).collect();
        // upstream zips with strict=True; Tree::copy is contiguous in document order
        debug_assert_eq!(order.len(), twins.len());
        for (&elem, &twin) in order.iter().zip(&twins) {
            tick(&mut visited, call)?;
            if tree.tag(elem) == "done" {
                consumed.insert(twin);
            }
        }
        recover_wild_text(
            tree,
            backup,
            result_body,
            ctx,
            Some(potential_tags.as_slice()),
            Some(&consumed),
        )?;
        temp_text = rescue_text(tree, result_body, ctx.options.min_extracted_size, call)?;
    }
    // drop substantial elements repeating the previous one (overlapping-candidate or recovery
    // artifact); length-gated so short genuine repeats stay for the dedup and the tree-size guards
    let mut previous: Option<String> = None;
    let children: Vec<NodeId> = tree.children(result_body).collect();
    for child in children {
        tick(&mut visited, call)?;
        let current = elem_text(tree, child);
        if !current.is_empty()
            && previous.as_deref() == Some(current.as_str())
            && current.chars().count() > MIN_DUPLICATE_LENGTH
        {
            delete_element(tree, child, false);
        } else {
            previous = Some(current);
        }
    }
    tree.strip_elements(result_body, &["done"], true, call)?;
    tree.strip_tags(result_body, &["div"]);
    // stripping the divs merges their indentation into the preceding lb's tail, so an lb that only
    // separated pruned blocks ends up carrying a run of whitespace. Inside code that whitespace is
    // the indentation itself.
    let mut linebreaks = Vec::new();
    for linebreak in tree.iter(result_body, &["lb"]) {
        tick(&mut visited, call)?;
        linebreaks.push(linebreak);
    }
    for linebreak in linebreaks {
        tick(&mut visited, call)?;
        let tail = tree.node(linebreak).tail.as_deref();
        if has_content(tail)
            && !text_chars_test(tail)
            && tree
                .iterancestors(linebreak, SPACING_PROTECTED)
                .next()
                .is_none()
        {
            tree.node_mut(linebreak).tail = None;
        }
    }
    Ok((result_body, temp_text))
}

/// Tries to extract the comments out of the potential sections of the page; the section the
/// comments came from is deleted from the tree.
// upstream: main_extractor.py::extract_comments
pub fn extract_comments(
    tree: &mut Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
) -> Result<(NodeId, String), ExtractError> {
    let call = ctx.call;
    let comments_body = tree.new_element("body");
    // TAG_CATALOG, not div: trouble with <div class="comment-author meta">
    for expr in COMMENTS_XPATH {
        let Some(subtree) = expr(tree, root, call)?.into_iter().next() else {
            continue;
        };
        prune_unwanted_nodes(tree, subtree, COMMENTS_DISCARD_XPATH, false, call)?;
        tree.strip_tags(subtree, &["ref", "span"]);
        for div in COMMENTS_DIV_TEXT_XPATH(tree, subtree, call)? {
            tree.set_name(div, "p");
        }
        // collected first: an element moved into the body leaves its place in the section
        let mut visited = 0usize;
        for elem in select::descendants(tree, subtree, call, |_, _| true)? {
            tick(&mut visited, call)?;
            // descendants of a block already appended belong to the output
            if !in_tags(tree, elem, TAG_CATALOG)
                || tree.iterancestors(elem, &[]).any(|up| up == comments_body)
            {
                continue;
            }
            let processed = if tree.tag(elem) == "p" && tree.child_count(elem) > 0 {
                let processed = handle_paragraphs(tree, elem, TAG_CATALOG, ctx)?;
                if let Some(processed) = processed {
                    tree.node_mut(processed).tail = tree.node(elem).tail.clone();
                }
                processed
            } else {
                handle_textnode(tree, elem, ctx, true, false)
            };
            if let Some(processed) = processed {
                tree.clear_attrs(processed);
                tree.append(comments_body, processed);
            }
        }
        if tree.child_count(comments_body) > 0 {
            delete_element(tree, subtree, false);
            break;
        }
    }
    sanitize_tree(tree, comments_body, call)?;
    let mut visited = 0usize;
    strip_block_whitespace(tree, comments_body, call, &mut visited)?;
    let text = joined_text(tree, comments_body);
    Ok((comments_body, text))
}
