//! The quote and code-block handlers of upstream `main_extractor.py`.

use crate::cancel::Call;
use crate::context::Ctx;
use crate::dom::{LiveIter, NodeId, Tree};
use crate::error::ExtractError;
use crate::html_processing::has_content;
use crate::pystr;

use super::{is_text_element, process_nested_elements, rename_done, update_elem_rendition};

/// Whether the element is a code element by common structural markers.
// upstream: main_extractor.py::is_code_block_element
pub(super) fn is_code_block_element(tree: &Tree, element: NodeId) -> bool {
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
