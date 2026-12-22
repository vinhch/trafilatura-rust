//! The text and Markdown walk of upstream `xml.py`: `xml_to_text` and the element handlers behind it.

use std::borrow::Cow;

use crate::cancel::Call;
use crate::dom::{LiveIter, NodeId, Tree, descend};
use crate::error::{ExtractError, Rejection};
use crate::html_processing::tick;
use crate::pyhtml::push_complete_reference;
use crate::pystr::{is_all_space, is_space, lstrip, strip};
use crate::settings::{INLINE_CARRIED, INLINE_FORMATTABLE};
use crate::utils::{sanitize, text_chars_test};

use super::{
    collapse_emphasis, consumes_inline_children, escape_and_convert_math_tree, has_text,
    heading_prefix, image_markup, merge_adjacent_hi, replace_text, strip_block_whitespace,
};

use super::markdown::escape_cell;

/// The elements that start on a line of their own.
// upstream: xml.py::NEWLINE_ELEMS
pub(crate) const NEWLINE_ELEMS: [&str; 8] = [
    "graphic", "head", "lb", "list", "p", "quote", "row", "table",
];

/// The elements whose text carries its own spacing, so no separator follows them.
// upstream: xml.py::SPECIAL_FORMATTING
pub(crate) const SPECIAL_FORMATTING: [&str; 7] =
    ["code", "del", "head", "hi", "ref", "item", "cell"];

/// The preceding characters that already separate content, so no extra space or newline is needed;
/// the empty string stands for nothing emitted yet.
// upstream: xml.py::SEPARATORS
pub(crate) const SEPARATORS: [&str; 4] = [" ", "\n", "|", ""];

/// The output of `xml_to_text`, as one string. Upstream keeps a list of pieces and `_last_char`
/// reads the last character of the last piece, where an empty piece reads as `""`; this keeps where
/// that character starts, so an empty piece gives `""` too.
struct Output {
    text: String,
    last_start: usize,
    /// Bytes the text may hold (D-34); `None` for no limit.
    max_bytes: Option<usize>,
    /// Set by the `push` that would pass `max_bytes`, which drops its piece, so the text never grows
    /// past the limit and no buffer is doubled for it.
    exceeded: bool,
}

impl Output {
    fn new(max_bytes: Option<usize>) -> Self {
        Self {
            text: String::new(),
            last_start: 0,
            max_bytes,
            exceeded: false,
        }
    }

    /// Fails once a piece was dropped for passing the limit.
    // deviation: D-34
    fn check_limit(&self) -> Result<(), ExtractError> {
        if self.exceeded {
            return Err(ExtractError::Rejected(Rejection::OutputTooLarge));
        }
        Ok(())
    }

    /// Appends one piece, which may be empty, unless it would pass the byte limit.
    // deviation: D-34
    fn push(&mut self, piece: &str) {
        if self
            .max_bytes
            .is_some_and(|max| self.text.len().saturating_add(piece.len()) > max)
        {
            self.exceeded = true;
            return;
        }
        let start = self.text.len();
        self.text.push_str(piece);
        self.last_start = piece
            .char_indices()
            .next_back()
            .map_or(self.text.len(), |(offset, _)| start.saturating_add(offset));
    }

    /// The last character emitted so far, `""` if nothing yet or if the last piece was empty.
    // upstream: xml.py::_last_char
    fn last_char(&self) -> &str {
        self.text.get(self.last_start..).unwrap_or("")
    }

    /// Whether the last character already separates content.
    fn ends_with_separator(&self) -> bool {
        SEPARATORS.contains(&self.last_char())
    }

    /// Appends `text`, dropping a leading space after a separator; an empty text is not appended.
    // upstream: xml.py::_append_spaced
    fn append_spaced(&mut self, text: &str) {
        let text = match text.strip_prefix(' ') {
            Some(rest) if self.ends_with_separator() => rest,
            _ => text,
        };
        if !text.is_empty() {
            self.push(text);
        }
    }
}

/// The state of one `xml_to_text` walk: the output so far and the count of elements visited, for
/// `tick`.
struct State {
    out: Output,
    visited: usize,
}

/// What the walk inherits: what stays the same down it, and the step count of the element it is on.
#[derive(Clone, Copy)]
struct Walk<'c, 'a> {
    include_formatting: bool,
    call: &'c Call<'a>,
    depth: usize,
}

/// The Markdown marker of a list item: `N. `, `- ` or, for a definition under a `dl`, two spaces,
/// indented by its nesting. Numbering is Markdown-only: in plain text it would inject digit tokens,
/// so the marker is `- `.
///
/// `items_before` is the number of `item` elements among the preceding siblings of `item`.
/// `outer_width` is the width of the marker of the nearest ancestor `item`, which a nested list is
/// indented by; with none, the indent is two spaces per `list` ancestor but the first, and an item
/// with no `list` ancestor has no indent. The parent is whatever element holds the item.
// upstream: xml.py::_list_marker
pub(crate) fn list_marker(
    tree: &Tree,
    item: NodeId,
    items_before: usize,
    include_formatting: bool,
    outer_width: Option<usize>,
) -> String {
    let indent = match outer_width {
        Some(width) => " ".repeat(width),
        None => {
            let depth = tree.iterancestors(item, &["list"]).count();
            // upstream computes `"  " * (depth - 1)`, which is empty for a negative count
            "  ".repeat(depth.saturating_sub(1))
        }
    };
    let parent_rend = tree
        .node(item)
        .parent()
        .and_then(|parent| tree.get(parent, "rend"));
    if include_formatting && parent_rend == Some("ol") {
        return format!("{indent}{}. ", items_before.saturating_add(1));
    }
    if parent_rend == Some("dl")
        && tree
            .get(item, "rend")
            .is_some_and(|rend| rend.starts_with("dd-"))
    {
        // a definition continues under its term, with no bullet
        return format!("{indent}  ");
    }
    format!("{indent}- ")
}

/// The number of `item` elements among the preceding siblings of `id`.
fn preceding_items(tree: &Tree, id: NodeId) -> usize {
    std::iter::successors(tree.node(id).prev_sibling(), |&sibling| {
        tree.node(sibling).prev_sibling()
    })
    .filter(|&sibling| tree.tag(sibling) == "item")
    .count()
}

/// The preceding `item` siblings of an element and of its parent, which `list_marker` numbers by,
/// and the marker widths of the nearest `item` above each of the two, which it indents by.
#[derive(Clone, Copy)]
struct ItemCounts {
    own: usize,
    parent: usize,
    outer_width: Option<usize>,
    parent_outer_width: Option<usize>,
}

/// Whether the element carries the trailing content of its enclosing `item` or `cell`: the
/// container itself when it has no children, else an element with no next sibling, or, in an
/// `item`, one followed by another `item`.
// upstream: xml.py::_closes_container
pub(crate) fn closes_container(tree: &Tree, element: NodeId, tag: &str) -> bool {
    if tree.tag(element) == tag {
        return tree.first_child(element).is_none();
    }
    tree.node(element)
        .next_sibling()
        .is_none_or(|next| tag == "item" && tree.tag(next) == "item")
}

/// Whether nothing in the enclosing `item` renders before the element.
// upstream: xml.py::_opens_item
pub(crate) fn opens_item(tree: &Tree, element: NodeId) -> bool {
    let mut current = element;
    while tree.tag(current) != "item" {
        let node = tree.node(current);
        let Some(parent) = node.parent() else {
            return false;
        };
        if node.prev_sibling().is_some() || text_chars_test(tree.node(parent).text.as_deref()) {
            return false;
        }
        current = parent;
    }
    true
}

/// Whether the `item` renders content of its own before any sublist, whose items carry their own
/// markers. Ticks `visited` per child.
// upstream: xml.py::_item_needs_marker
pub(crate) fn item_needs_marker(
    tree: &Tree,
    item: NodeId,
    call: &Call<'_>,
    visited: &mut usize,
) -> Result<bool, ExtractError> {
    if text_chars_test(tree.node(item).text.as_deref()) {
        return Ok(true);
    }
    for child in tree.children(item) {
        tick(visited, call)?;
        if tree.tag(child) == "list" {
            return Ok(false);
        }
        // `itertext` leaves out the tail of the child, which belongs to the item's content
        let mut content: String = tree.itertext(child).collect();
        if let Some(tail) = &tree.node(child).tail {
            content.push_str(tail);
        }
        if text_chars_test(Some(&content)) || tree.iter(child, &["graphic"]).next().is_some() {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Appends the tail of `element` as the context calls for.
// upstream: xml.py::_append_tail
fn append_tail(
    tree: &Tree,
    element: NodeId,
    out: &mut Output,
    in_cell: bool,
    in_item: bool,
    include_formatting: bool,
    counts: ItemCounts,
) {
    let Some(tail) = tree
        .node(element)
        .tail
        .as_deref()
        .filter(|tail| !tail.is_empty())
    else {
        return;
    };
    let tag = tree.tag(element);
    let parent = tree.node(element).parent();
    let stripped = strip(tail);
    if include_formatting
        && tag == "list"
        && in_item
        && !in_cell
        && !stripped.is_empty()
        && let Some(parent) = parent
    {
        // a blank line and the parent item's indent, else CommonMark continues the last sub-item
        let indent =
            list_marker(tree, parent, counts.parent, true, counts.parent_outer_width).len();
        out.push(&format!("\u{2424}\n{}{stripped}", " ".repeat(indent)));
        return;
    }
    if in_cell || in_item || tag == "list" {
        let mut core = stripped.to_owned();
        // keep the source separators, block elements lost theirs during extraction
        let in_formattable = INLINE_FORMATTABLE.contains(&tag);
        if !core.is_empty() && (tail.chars().next().is_some_and(is_space) || !in_formattable) {
            core.insert(0, ' ');
        }
        let next_is_inline = tree
            .node(element)
            .next_sibling()
            .is_some_and(|next| INLINE_CARRIED.contains(&tree.tag(next)));
        if tail.chars().next_back().is_some_and(is_space) && next_is_inline {
            core.push(' ');
        }
        out.append_spaced(&escape_cell(&core, in_cell));
        return;
    }
    if NEWLINE_ELEMS.contains(&tag) {
        // block elements already end on their own line, so source HTML indentation in the tail is
        // noise
        out.push(lstrip(tail));
    } else {
        out.push(tail);
    }
}

/// Appends what comes before the children of `element`: separators, the cell and item markers and
/// the element's own text. Returns whether the children are consumed by that text, and whether the
/// element renders inline text at all.
// upstream: xml.py::process_element, up to the loop over the children
fn open_element(
    tree: &mut Tree,
    element: NodeId,
    state: &mut State,
    walk: Walk<'_, '_>,
    in_cell: bool,
    in_item: bool,
    marker: Option<&str>,
) -> Result<(bool, bool), ExtractError> {
    let name = tree.node(element).name.clone();
    let tag: &str = &name;
    let State { out, visited } = state;
    if tag == "cell" && tree.node(element).prev_sibling().is_none() {
        out.push("| ");
    }

    let is_block = NEWLINE_ELEMS.contains(&tag);
    if is_block && !in_cell && !in_item && !out.ends_with_separator() {
        // a block element starts on its own line, not mashed onto preceding loose text
        out.push("\n");
    } else if matches!(tag, "head" | "p" | "quote" | "table")
        && !is_all_space(out.last_char())
        && !out.ends_with_separator()
        && (has_text(tree, element)
            || tree
                .first_child(element)
                .is_none_or(|first| tree.tag(first) != "lb"))
    {
        // flattened into an item or a cell, it still needs a separator
        out.push(" ");
    }

    let consumes_children = consumes_inline_children(tree, element);
    let renders_inline = has_text(tree, element) || consumes_children;

    if let Some(marker) = marker
        && !in_cell
        && item_needs_marker(tree, element, walk.call, visited)?
    {
        out.push(marker);
    }

    // whitespace-only item text would split the marker from the content
    if renders_inline
        && (tag != "item"
            || consumes_children
            || text_chars_test(tree.node(element).text.as_deref()))
    {
        let text = replace_text(
            tree,
            element,
            walk.include_formatting,
            in_cell,
            walk.call,
            visited,
            walk.depth,
        )?;
        out.push(&escape_cell(&text, in_cell));
    } else if walk.include_formatting
        && tag == "head"
        && !in_cell
        && tree.first_child(element).is_some()
    {
        // a heading starting with an inline child still needs its # prefix, the children render below
        out.push(&format!("{} ", heading_prefix(tree, element)));
    }

    // a sublist starts on its own line, not mashed onto the parent item
    if tag == "list" && in_item && !matches!(out.last_char(), "\n" | "") {
        out.push("\n");
    }
    Ok((consumes_children, renders_inline))
}

/// Appends what comes after the children of `element`: its newline or image, the separator, the
/// tail and the end of its item.
// upstream: xml.py::process_element, from the loop over the children on
#[allow(clippy::too_many_arguments)] // the walk's inherited context, as upstream's arguments
fn close_element(
    tree: &Tree,
    element: NodeId,
    out: &mut Output,
    include_formatting: bool,
    in_cell: bool,
    in_item: bool,
    renders_inline: bool,
    counts: ItemCounts,
) {
    let tag = tree.tag(element);
    let is_block = NEWLINE_ELEMS.contains(&tag);
    if !renders_inline {
        if tag == "graphic" {
            out.push(&escape_cell(
                &image_markup(tree, element, include_formatting),
                in_cell,
            ));
            if let Some(tail) = tree
                .node(element)
                .tail
                .as_deref()
                .filter(|tail| !tail.is_empty())
            {
                out.push(&escape_cell(&format!(" {}", strip(tail)), in_cell));
            }
        } else if is_block {
            // newlines for textless elements
            if tag == "row" {
                let cells = || {
                    tree.children(element)
                        .filter(|&cell| tree.tag(cell) == "cell")
                };
                // rows are materialized to full width upstream; draw the head separator below
                if cells().any(|cell| tree.get(cell, "role") == Some("head")) {
                    out.push(&format!("\n|{}\n", "---|".repeat(cells().count())));
                }
            } else if !in_cell && !(tag == "lb" && in_item && opens_item(tree, element)) {
                // block elements inside a cell must not inject a row-breaking newline, and a
                // leading line break in an item must not split the marker from the text
                out.push("\n");
            }
        } else if !matches!(tag, "cell" | "item") {
            // a textless inline element still carries its tail: an empty permalink anchor must
            // not swallow the heading text after it; a whitespace-only tail matters only in a cell
            if in_cell || text_chars_test(tree.node(element).tail.as_deref()) {
                append_tail(tree, element, out, in_cell, in_item, false, counts);
            }
            return;
        }
    }

    let last_in_item = in_item && closes_container(tree, element, "item");
    let last_in_cell = in_cell && closes_container(tree, element, "cell");
    if is_block && !in_cell && !in_item {
        out.push(if include_formatting && tag != "row" {
            "\n\u{2424}\n"
        } else {
            "\n"
        });
    } else if tag == "cell" {
        out.push(" | ");
    } else if matches!(tag, "head" | "item") && in_cell && !last_in_cell {
        // separate flattened block elements inside a cell (e.g. list items) instead of mashing them
        out.append_spaced(" ");
    } else if !SPECIAL_FORMATTING.contains(&tag) && !last_in_item && !last_in_cell {
        out.append_spaced(" ");
    }

    // a graphic's tail is already handled above
    if tag != "graphic" {
        append_tail(
            tree,
            element,
            out,
            in_cell,
            in_item,
            include_formatting,
            counts,
        );
    }

    // deal with list items alone
    if last_in_item && !in_cell {
        out.push("\n");
    }
}

/// Converts `element` and its children to the flattened text of the output, appended to `state`.
///
/// Recursive: the steps are bounded by `MAX_DEPTH` (`walk.depth` counts them, D-32) and proven by
/// `output_deep_nesting_fits_512k_stack`. Ticks `state.visited` per element.
// upstream: xml.py::process_element
fn process_element(
    tree: &mut Tree,
    element: NodeId,
    state: &mut State,
    walk: Walk<'_, '_>,
    in_cell: bool,
    in_item: bool,
    counts: ItemCounts,
) -> Result<(), ExtractError> {
    tick(&mut state.visited, walk.call)?;
    state.out.check_limit()?;
    // in_cell and in_item are inherited down the recursion instead of re-walking the ancestors
    let in_cell = in_cell || tree.tag(element) == "cell";
    let in_item = in_item || tree.tag(element) == "item";

    // the marker of an item sets the indent of every list below it; it is ASCII, so bytes are
    // columns
    let marker = (tree.tag(element) == "item").then(|| {
        list_marker(
            tree,
            element,
            counts.own,
            walk.include_formatting,
            counts.outer_width,
        )
    });
    let child_outer_width = marker
        .as_ref()
        .map_or(counts.outer_width, |m| Some(m.len()));

    let (consumes_children, renders_inline) = open_element(
        tree,
        element,
        state,
        walk,
        in_cell,
        in_item,
        marker.as_deref(),
    )?;
    if !consumes_children {
        // the walk removes only `lb` elements under a `code`, never an `item`, so the running count
        // equals upstream's `itersiblings('item', preceding=True)`
        let mut items_before = 0usize;
        let mut next = tree.first_child(element);
        while let Some(child) = next {
            next = tree.node(child).next_sibling();
            let child_counts = ItemCounts {
                own: items_before,
                parent: counts.own,
                outer_width: child_outer_width,
                parent_outer_width: counts.outer_width,
            };
            let child_walk = Walk {
                // deviation: D-32
                depth: descend(walk.depth)?,
                ..walk
            };
            process_element(
                tree,
                child,
                state,
                child_walk,
                in_cell,
                in_item,
                child_counts,
            )?;
            if tree.tag(child) == "item" {
                items_before = items_before.saturating_add(1);
            }
        }
    }
    close_element(
        tree,
        element,
        &mut state.out,
        walk.include_formatting,
        in_cell,
        in_item,
        renders_inline,
        counts,
    );
    state.out.check_limit()
}

/// Converts the tree at `root` to plain text, or to Markdown when `include_formatting`. `None`
/// gives an empty string. The decode and the formatting passes run on a copy of the tree, so `root`
/// is never changed; a tree with no complete entity is walked without one when not formatting.
///
/// Fails with `Rejection::InvalidValue` for a decimal character reference of more than 4300 digits
/// in a text, a tail or a graphic attribute, which `html.unescape` raises on upstream and nothing
/// catches.
///
/// Fails with `Rejection::OutputTooLarge` once the walk would build more than `max_output_bytes`
/// bytes of text, before the trim (D-34); `None` lifts the limit.
///
/// Checks `call` about every `CHECK_INTERVAL` elements.
// upstream: xml.py::xmltotxt
pub fn xml_to_text(
    tree: &mut Tree,
    root: Option<NodeId>,
    include_formatting: bool,
    max_output_bytes: Option<usize>,
    call: &Call<'_>,
) -> Result<String, ExtractError> {
    let Some(root) = root else {
        return Ok(String::new());
    };
    let walk = Walk {
        include_formatting,
        call,
        depth: 0,
    };
    let mut state = State {
        out: Output::new(max_output_bytes),
        visited: 0,
    };
    let root = if include_formatting || tree_holds_entity(tree, root, call, &mut state.visited)? {
        // the decode, the math rewrite, the escaping, the emphasis collapse and the `lb` removal
        // mutate the tree: protect the caller's. Without formatting only a decode changes it, so
        // a tree with no complete entity is walked as it is
        let copy = tree.copy(root, call)?;
        unescape_tree(tree, copy, call, &mut state.visited)?;
        if include_formatting {
            escape_and_convert_math_tree(tree, copy, call, &mut state.visited, 0)?;
            collapse_emphasis(tree, copy, 0, call, &mut state.visited, 0)?;
            merge_adjacent_hi(tree, copy, call, &mut state.visited, 0)?;
            strip_block_whitespace(tree, copy, call, &mut state.visited)?;
        }
        copy
    } else {
        root
    };
    let counts = ItemCounts {
        own: preceding_items(tree, root),
        parent: tree
            .node(root)
            .parent()
            .map_or(0, |parent| preceding_items(tree, parent)),
        // upstream walks a deep copy of the root, which has no ancestor `item`
        outer_width: None,
        parent_outer_width: None,
    };
    process_element(tree, root, &mut state, walk, false, false, counts)?;
    Ok(sanitize(&state.out.text, true, false).unwrap_or_default())
}

/// The length of the complete entity at the start of `after` (the text following a `&`), `;`
/// included: `_HTML_ENTITY_RE`, `&(#(?:[0-9]+|[xX][0-9a-fA-F]+);|[A-Za-z][A-Za-z0-9]+;)`.
// upstream: xml.py::_HTML_ENTITY_RE
fn entity_len(after: &str) -> Option<usize> {
    let bytes = after.as_bytes();
    let (start, digit): (usize, fn(&u8) -> bool) = match bytes {
        [b'#', b'x' | b'X', ..] => (2, u8::is_ascii_hexdigit),
        [b'#', ..] => (1, u8::is_ascii_digit),
        [first, ..] if first.is_ascii_alphabetic() => (1, u8::is_ascii_alphanumeric),
        _ => return None,
    };
    let run = bytes.get(start..)?.iter().take_while(|b| digit(b)).count();
    let end = start + run;
    (run > 0 && bytes.get(end) == Some(&b';')).then_some(end + 1)
}

/// Whether `text` holds a complete entity, known or not.
fn holds_entity(text: &str) -> bool {
    text.match_indices('&')
        .any(|(at, _)| text.get(at + 1..).and_then(entity_len).is_some())
}

/// Decodes each complete entity of `text` and leaves every other `&` as it is: a name decodes
/// only as `name;` (so `&reg` and `&region=us` stay), a number as `html.unescape` does. Borrows
/// when `text` holds no `&`.
///
/// Fails with `Rejection::InvalidValue` for a decimal reference of more than 4300 digits.
// upstream: xml.py::_unescape_text
pub(crate) fn unescape_text(text: &str) -> Result<Cow<'_, str>, ExtractError> {
    if !text.contains('&') {
        return Ok(Cow::Borrowed(text));
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some((before, after)) = rest.split_once('&') {
        out.push_str(before);
        let reference = entity_len(after).and_then(|len| after.get(..len));
        match reference {
            Some(body) if push_complete_reference(&mut out, body)? => {
                rest = after.get(body.len()..).unwrap_or_default();
            }
            _ => {
                out.push('&');
                rest = after;
            }
        }
    }
    out.push_str(rest);
    Ok(Cow::Owned(out))
}

/// The attributes of a `graphic` that `xmltotxt` decodes.
const DECODED_ATTRIBUTES: [&str; 2] = ["title", "alt"];

/// Whether a text, a tail or a `graphic` `title` or `alt` under `root` holds a complete entity.
/// Checks `call` about every `CHECK_INTERVAL` elements.
fn tree_holds_entity(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
    visited: &mut usize,
) -> Result<bool, ExtractError> {
    for id in tree.iter(root, &[]) {
        tick(visited, call)?;
        let node = tree.node(id);
        let in_text = [&node.text, &node.tail]
            .into_iter()
            .flatten()
            .any(|piece| holds_entity(piece));
        let in_graphic = tree.tag(id) == "graphic"
            && DECODED_ATTRIBUTES
                .iter()
                .filter_map(|attr| tree.get(id, attr))
                .any(holds_entity);
        if in_text || in_graphic {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Decodes the text, the tail and the `title` and `alt` of a `graphic` of every element under
/// `root`, `root`'s own tail included. Checks `call` about every `CHECK_INTERVAL` elements.
// upstream: xml.py::xmltotxt
fn unescape_tree(
    tree: &mut Tree,
    root: NodeId,
    call: &Call<'_>,
    visited: &mut usize,
) -> Result<(), ExtractError> {
    let mut elements = LiveIter::new(tree, root, &[]);
    while let Some(id) = elements.next(tree) {
        tick(visited, call)?;
        if let Some(text) = tree.node(id).text.as_deref()
            && let Cow::Owned(decoded) = unescape_text(text)?
        {
            tree.node_mut(id).text = Some(decoded.into());
        }
        if let Some(tail) = tree.node(id).tail.as_deref()
            && let Cow::Owned(decoded) = unescape_text(tail)?
        {
            tree.node_mut(id).tail = Some(decoded.into());
        }
        if tree.tag(id) == "graphic" {
            for attr in DECODED_ATTRIBUTES {
                if let Some(value) = tree.get(id, attr)
                    && let Cow::Owned(decoded) = unescape_text(value)?
                {
                    tree.set(id, attr, &decoded);
                }
            }
        }
    }
    Ok(())
}
