//! The `Tree` of `Parser::RustyXml`, built from the SAX events of `rusty_xml`'s HTML parser.
//!
//! The parser decides the tree shape (implied and auto-closed elements); this adapter applies the
//! limits, the script-text rule and the cancellation of `builder`.

use std::cell::Cell;

use lean_string::LeanString;
use rusty_xml_core::XML_PARSE_NO_TREE;
use rusty_xml_html::{HTML_PARSE_IGNORE_ENC, ParseSettings, html_sax_parse_memory_with};
use rusty_xml_sax::{SaxAttr, SaxHandler};
use web_atoms::LocalName;

use super::tables::BOOLEAN_ATTRIBUTES;
use super::{
    ATTRIBUTES_PER_NODE, MAX_DEPTH, MAX_TAG_ATTRIBUTES, ParseLimits, is_unread_text_element,
};
use crate::cancel::{CHECK_INTERVAL, Call};
use crate::dom::{AttrValue, NodeId, Tree};
use crate::error::{ExtractError, Rejection, TreeLimit};

/// Keeps the first failure of the parse, from the handler or the interrupt.
fn record(slot: &Cell<Option<ExtractError>>, error: ExtractError) {
    let first = slot.take().unwrap_or(error);
    slot.set(Some(first));
}

fn has_failed(slot: &Cell<Option<ExtractError>>) -> bool {
    let error = slot.take();
    let failed = error.is_some();
    slot.set(error);
    failed
}

struct Handler<'a, 'c> {
    call: &'a Call<'c>,
    error: &'a Cell<Option<ExtractError>>,
    /// `None` until the first element, which is the root.
    tree: Option<Tree>,
    /// The open elements, outermost first.
    open: Vec<NodeId>,
    max_depth: usize,
    max_nodes: Option<usize>,
    kept_attributes: usize,
    drop_script_text: bool,
    in_unread_text: bool,
    dropped_any: bool,
    /// The depth limit was crossed: the parse ends and the tree so far is kept.
    truncated: bool,
    /// Callbacks polled so far; paces the cancellation check.
    polls: Cell<usize>,
}

impl Handler<'_, '_> {
    fn reject(&self, limit: TreeLimit) {
        record(
            self.error,
            ExtractError::Rejected(Rejection::TreeTooLarge(limit)),
        );
    }
}

// No callback guards against a stopped parse: `rusty_xml` delivers no event once `stop_requested`
// has returned true.
impl SaxHandler for Handler<'_, '_> {
    fn start_element_ns(
        &mut self,
        local: &str,
        _: Option<&str>,
        _: Option<&str>,
        _: &[(Option<String>, String)],
        attributes: &[SaxAttr],
        _: i32,
    ) {
        self.kept_attributes = self.kept_attributes.saturating_add(attributes.len());
        // deviation: D-5
        if self
            .max_nodes
            .is_some_and(|max| self.kept_attributes > max.saturating_mul(ATTRIBUTES_PER_NODE))
        {
            return self.reject(TreeLimit::MaxNodes);
        }
        if self.open.len() >= self.max_depth {
            self.truncated = true;
            return;
        }
        let name = LocalName::from(local);
        let attrs: Box<[(LocalName, AttrValue)]> = attributes
            .iter()
            .map(|attr| {
                // A valueless attribute has no value offset; stored as `builder` stores it.
                let value = if attr.value_input_off.is_some() {
                    AttrValue::from(attr.value.as_str())
                } else if BOOLEAN_ATTRIBUTES.contains(&attr.local.as_str()) {
                    AttrValue::from(attr.local.as_str())
                } else {
                    AttrValue::VALUELESS
                };
                (LocalName::from(attr.local.as_str()), value)
            })
            .collect();
        self.in_unread_text = self.drop_script_text && is_unread_text_element(&name, &attrs);
        let id = match self.tree.as_mut() {
            Some(tree) => match self.open.last() {
                Some(&parent) => tree.add_child(parent, name, attrs),
                None => tree.add_document_root(name, attrs),
            },
            None => {
                let tree = Tree::new(name, attrs);
                let root = tree.root();
                self.tree = Some(tree);
                root
            }
        };
        if let Some(max) = self.max_nodes
            && self.tree.as_ref().is_some_and(|tree| tree.len() > max)
        {
            return self.reject(TreeLimit::MaxNodes);
        }
        self.open.push(id);
    }

    fn end_element_ns(&mut self, _: &str, _: Option<&str>, _: Option<&str>) {
        self.in_unread_text = false;
        self.open.pop();
    }

    fn characters(&mut self, data: &str) {
        if self.in_unread_text {
            self.dropped_any |= !data.is_empty();
            return;
        }
        // Text outside any element is dropped.
        if let (Some(&parent), Some(tree)) = (self.open.last(), self.tree.as_mut()) {
            tree.add_text_owned(parent, LeanString::from(data));
        }
    }

    fn cdata_block(&mut self, data: &str) {
        self.characters(data);
    }

    /// The only limit the parser is given is `max_attributes`, so no message text is matched.
    // deviation: D-5
    fn error(&mut self, _: &str) {
        if !self.truncated {
            self.reject(TreeLimit::TagAttributes);
        }
    }

    fn stop_requested(&self) -> bool {
        let polls = self.polls.get();
        self.polls.set(polls.wrapping_add(1));
        if polls.is_multiple_of(CHECK_INTERVAL)
            && let Err(error) = self.call.check()
        {
            record(self.error, error);
        }
        self.truncated || has_failed(self.error)
    }
}

/// `builder::build_document` on `rusty_xml`'s parser: `html` is decoded text, one leading BOM is
/// stripped by the parser, and a `meta` charset is ignored.
// deviation: D-42
pub(super) fn build_document(
    html: &str,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<Tree, ExtractError> {
    call.check()?;
    let error = Cell::new(None);
    // The parser polls this about every 16 KiB, which covers input that produces no callback.
    let interrupt = || {
        call.check()
            .map_err(|failure| record(&error, failure))
            .is_err()
    };
    let mut handler = Handler {
        call,
        error: &error,
        tree: None,
        open: Vec::new(),
        max_depth: limits.max_depth.min(MAX_DEPTH),
        max_nodes: limits.max_nodes,
        kept_attributes: 0,
        drop_script_text: limits.drop_script_text,
        in_unread_text: false,
        dropped_any: false,
        truncated: false,
        polls: Cell::new(0),
    };
    // The handler alone cuts the depth, so the parser's cap is off.
    // deviation: D-42 (a refused tag never reaches the kept-attribute budget)
    let settings = ParseSettings::new()
        .with_max_depth(-1)
        .with_max_attributes(MAX_TAG_ATTRIBUTES)
        .with_interrupt(&interrupt);
    // The parser's result is not read: the handler and the interrupt record every failure, and an
    // input without an element is `EmptyTree` below.
    let _ = html_sax_parse_memory_with(
        html.as_bytes(),
        Some("utf-8"),
        XML_PARSE_NO_TREE | HTML_PARSE_IGNORE_ENC,
        &mut handler,
        &settings,
    );
    let Handler {
        tree, dropped_any, ..
    } = handler;
    if let Some(error) = error.take() {
        return Err(error);
    }
    let Some(mut tree) = tree else {
        return Err(ExtractError::Rejected(Rejection::EmptyTree));
    };
    tree.dropped_script_text = dropped_any;
    Ok(tree)
}
