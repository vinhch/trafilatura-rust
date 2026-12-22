//! The quote and code-block handlers of upstream `main_extractor.py`.

use crate::cancel::Call;
use crate::context::Ctx;
use crate::dom::{LiveIter, NodeId, Tree};
use crate::error::ExtractError;
use crate::html_processing::{has_content, tick};
use crate::pystr;

use super::{
    CODE_LANGUAGE, is_text_element, process_nested_elements, rename_done, update_elem_rendition,
};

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

/// The explicit language hint of a code block: a `language-*` class on the element or its first
/// nested `code`, else a `lang` there. A hint counts only when it fits a Markdown fence line.
// upstream: main_extractor.py::code_block_language
fn code_block_language(tree: &Tree, element: NodeId) -> Option<String> {
    let candidates: Vec<NodeId> = std::iter::once(element)
        .chain(tree.find(element, "code"))
        .collect();
    let classes = candidates.iter().flat_map(|&candidate| {
        pystr::split_whitespace(tree.get(candidate, "class").unwrap_or(""))
            .filter_map(|token| token.strip_prefix("language-"))
    });
    // lang usually names a natural language: it counts only if no class names the code language
    let langs = candidates
        .iter()
        .map(|&candidate| tree.get(candidate, "lang").unwrap_or(""));
    let fits = CODE_LANGUAGE.as_ref()?;
    classes
        .chain(langs)
        .find(|hint| fits.is_match(hint))
        .map(str::to_owned)
}

/// Turns `element` into a properly tagged code block; the source and its descendants become
/// `done`. Every `code` element of the block keeps the checked language hint as `rend` and no
/// page attribute.
// upstream: main_extractor.py::handle_code_blocks
pub fn handle_code_blocks(
    tree: &mut Tree,
    element: NodeId,
    call: &Call<'_>,
) -> Result<NodeId, ExtractError> {
    let language = code_block_language(tree, element);
    let processed = tree.copy(element, call)?;
    rename_done(tree, LiveIter::new(tree, element, &[]), call)?;
    tree.set_name(processed, "code");
    let codes: Vec<NodeId> = tree.iter(processed, &["code"]).collect();
    let mut visited = 0usize;
    for code in codes {
        tick(&mut visited, call)?;
        tree.clear_attrs(code);
        if let Some(language) = &language {
            tree.set(code, "rend", language);
        }
    }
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
