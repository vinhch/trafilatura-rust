//! The parse entry points: lxml's `fromstring` and `fragment_fromstring` over the tree of the selected
//! [`Parser`].
//!
//! By default the tokens come from html5gum (`emitter`) and the tree from libxml2's rules (`builder`);
//! under feature `rusty_xml`, `sax` can build the tree instead. The root comes from `fromstring`,
//! which picks it as lxml does.

use web_atoms::{LocalName, local_name};

use super::{AttrValue, NodeId, Tree};
use crate::cancel::Call;
use crate::error::{ExtractError, Rejection, TreeLimit};
use crate::settings::{DEFAULT_MAX_INPUT_BYTES, DEFAULT_MAX_NODES};

/// libxml2's nesting limit (`docs/architecture.md`, Runtime contract): parsing ends at the cut.
pub const MAX_DEPTH: usize = 256;

/// The count of the next recursive step of a walk that carries its depth: `depth + 1`, or
/// `Rejection::TreeTooLarge(TreeLimit::RecursionDepth)` when that passes `MAX_DEPTH`.
/// A walk calls it where it recurses into a deeper element, so the stack holds at most `MAX_DEPTH` steps.
// deviation: D-32
pub(crate) fn descend(depth: usize) -> Result<usize, ExtractError> {
    match depth.checked_add(1) {
        Some(next) if next <= MAX_DEPTH => Ok(next),
        _ => Err(ExtractError::Rejected(Rejection::TreeTooLarge(
            TreeLimit::RecursionDepth,
        ))),
    }
}

/// Attributes one tag may carry, duplicates included; above it parsing fails with
/// `Rejection::TreeTooLarge(TreeLimit::TagAttributes)`. It bounds the tokenizer's work on one tag,
/// whose duplicate check is linear in its attributes. Real pages stay far below 100.
// deviation: D-5
pub const MAX_TAG_ATTRIBUTES: usize = 1_000;

/// Attributes the whole parse may keep per allowed node (`max_nodes`). Real pages carry about 5 per
/// element; a page of tags of `MAX_TAG_ATTRIBUTES` attributes is what the budget stops, long before
/// the node limit.
// deviation: D-5
const ATTRIBUTES_PER_NODE: usize = 10;

/// U+FEFF: one leading one is stripped before tokenizing (`emitter::tokens`).
const BOM: char = '\u{feff}';

/// The HTML parser that builds the tree.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[non_exhaustive]
pub enum Parser {
    /// libxml2 2.14.6's rules, the ones upstream's output follows.
    #[default]
    Libxml2,
    /// `rusty_xml`, which follows libxml2 2.15.3: its output can differ from upstream's
    /// (deviation D-42 in `docs/deviations.md`).
    // deviation: D-42
    #[cfg(feature = "rusty_xml")]
    RustyXml,
}

/// Limits applied while parsing, and the parser that applies them.
#[derive(Clone, Copy, Debug)]
pub struct ParseLimits {
    /// Element nesting depth at which parsing stops and the partial tree is kept. A value above
    /// `MAX_DEPTH` is read as `MAX_DEPTH`, libxml2's own bound, which the stack contract relies on.
    pub max_depth: usize,
    /// Element count above which parsing fails with `Rejection::TreeTooLarge(TreeLimit::MaxNodes)`;
    /// so does a total of more than `ATTRIBUTES_PER_NODE` kept attributes per allowed element.
    /// `None` = no limit. Defaults to `DEFAULT_MAX_NODES`.
    pub max_nodes: Option<usize>,
    /// Raw input length above which loading fails with
    /// `Rejection::InputTooLarge(InputLimit::MaxInputBytes)`, checked before decompression;
    /// `None` = no limit. Defaults to `DEFAULT_MAX_INPUT_BYTES`.
    pub max_input_bytes: Option<usize>,
    /// Drops the text of HTML `style` elements and of HTML `script` elements whose `type` is not one
    /// upstream reads (`READ_SCRIPT_TYPES`); `parse_document` only, `parse_fragment` ignores it.
    /// `Tree::dropped_script_text` tells whether a parse dropped any. Defaults to `false`.
    pub drop_script_text: bool,
    /// The parser to use. Defaults to `Parser::Libxml2`.
    pub parser: Parser,
}

impl Default for ParseLimits {
    fn default() -> Self {
        Self {
            max_depth: MAX_DEPTH,
            // deviation: D-5
            max_nodes: Some(DEFAULT_MAX_NODES),
            // deviation: D-11
            max_input_bytes: Some(DEFAULT_MAX_INPUT_BYTES),
            drop_script_text: false,
            parser: Parser::default(),
        }
    }
}

/// The `script` types whose text upstream reads, all as exact `@type=` matches:
/// `baseline.py::_collect_json_content`, `core.py::_forum_thread_page` and `metadata.py`.
pub(crate) const READ_SCRIPT_TYPES: [&str; 2] =
    ["application/ld+json", "application/settings+json"];

/// Whether the text of this element is never read: a `style`, or a `script` whose first `type`
/// attribute is absent or not in `READ_SCRIPT_TYPES` (exact, case-sensitive).
pub(crate) fn is_unread_text_element(name: &LocalName, attrs: &[(LocalName, AttrValue)]) -> bool {
    if *name == local_name!("style") {
        return true;
    }
    if *name != local_name!("script") {
        return false;
    }
    let script_type = attrs
        .iter()
        .find(|(attr, _)| *attr == local_name!("type"))
        .map(|(_, value)| &**value);
    !script_type.is_some_and(|value| READ_SCRIPT_TYPES.contains(&value))
}

/// Parses a document as `lxml.html.fromstring` does: the root is the `html` element, or the single
/// element or body the input is wrapped in.
///
/// Comments, processing instructions and the doctype are dropped. Nesting deeper than
/// `limits.max_depth` ends the parse and keeps the partial tree.
pub fn parse_document(
    html: &str,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<Tree, ExtractError> {
    fromstring::fromstring(html, limits, call)
}

/// Parses a fragment as `lxml.html.fragment_fromstring(create_parent="div")` does; the root is that
/// `div`, holding the result. `limits.drop_script_text` is ignored: a fragment keeps every text.
pub fn parse_fragment(
    html: &str,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<Tree, ExtractError> {
    let limits = ParseLimits {
        drop_script_text: false,
        ..*limits
    };
    fromstring::fragment_fromstring_div(html, &limits, call)
}

/// The tree of `html` from `limits.parser`.
// deviation: D-44 (neither parser caps one item; marked where the parser is chosen)
pub(super) fn build_tree(
    html: &str,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<Tree, ExtractError> {
    match limits.parser {
        Parser::Libxml2 => builder::build_document(html, limits, call),
        #[cfg(feature = "rusty_xml")]
        Parser::RustyXml => sax::build_document(html, limits, call),
    }
}

/// Adds an element under `parent`, or as a document-level element without one. The first element
/// creates the tree as its root.
fn insert_element(
    tree: &mut Option<Tree>,
    parent: Option<NodeId>,
    name: LocalName,
    attrs: Box<[(LocalName, AttrValue)]>,
) -> NodeId {
    match tree {
        Some(tree) => match parent {
            Some(parent) => tree.add_child(parent, name, attrs),
            None => tree.add_document_root(name, attrs),
        },
        None => {
            let new_tree = Tree::new(name, attrs);
            let root = new_tree.root();
            *tree = Some(new_tree);
            root
        }
    }
}

/// What a valueless attribute stores: its own name when `htmlBooleanAttrs` lists it, else
/// `AttrValue::VALUELESS`, which the HTML method writes bare.
// libxml2: HTMLtree.c::htmlIsBooleanAttr
// libxml2: SAX2.c::xmlSAX2HtmlAttribute
fn valueless_value(name: &str) -> AttrValue {
    if tables::BOOLEAN_ATTRIBUTES.contains(&name) {
        AttrValue::from(name)
    } else {
        AttrValue::VALUELESS
    }
}

mod builder;
mod emitter;
mod fromstring;
mod reader;
#[cfg(feature = "rusty_xml")]
mod sax;
pub(in crate::dom) mod tables;
#[cfg(test)]
mod tree_cases;

#[cfg(test)]
mod tests;
