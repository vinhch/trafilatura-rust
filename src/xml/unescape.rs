//! The entity decode of `xml_to_text`: upstream `_unescape_text` and the pass that applies it to a tree.

use std::borrow::Cow;

use crate::cancel::Call;
use crate::dom::{LiveIter, NodeId, Tree};
use crate::error::{ExtractError, Rejection};
use crate::html_processing::tick;
use crate::pyhtml::push_complete_reference;
use crate::utils::has_unwritable_space;

/// The length of the complete entity at the start of `after` (the text following a `&`), `;`
/// included: `_HTML_ENTITY_RE`, `&(#(?:[0-9]+|[xX][0-9a-fA-F]+);|[A-Za-z][A-Za-z0-9]+;)`, the
/// pattern `_unescape_text` substitutes.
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

/// `unescape_text` for a value `xmltotxt` writes back into the tree: lxml raises on a decoded
/// character XML cannot hold (`&#12;`), and nothing catches it upstream.
fn decode_for_write(text: &str) -> Result<Cow<'_, str>, ExtractError> {
    let decoded = unescape_text(text)?;
    if matches!(&decoded, Cow::Owned(owned) if has_unwritable_space(owned)) {
        return Err(ExtractError::Rejected(Rejection::InvalidValue));
    }
    Ok(decoded)
}

/// The attributes of a `graphic` that `xmltotxt` decodes.
const DECODED_ATTRIBUTES: [&str; 2] = ["title", "alt"];

/// Whether a text, a tail or a `graphic` `title` or `alt` under `root` holds a complete entity.
/// Checks `call` about every `CHECK_INTERVAL` elements.
pub(super) fn tree_holds_entity(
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
/// `root`, `root`'s own tail included. This is the decode loop at the top of `xmltotxt`, split off
/// so `xml_to_text` runs it on its copy. Checks `call` about every `CHECK_INTERVAL` elements.
pub(super) fn unescape_tree(
    tree: &mut Tree,
    root: NodeId,
    call: &Call<'_>,
    visited: &mut usize,
) -> Result<(), ExtractError> {
    let mut elements = LiveIter::new(tree, root, &[]);
    while let Some(id) = elements.next(tree) {
        tick(visited, call)?;
        if let Some(text) = tree.node(id).text.as_deref()
            && let Cow::Owned(decoded) = decode_for_write(text)?
        {
            tree.node_mut(id).text = Some(decoded.into());
        }
        if let Some(tail) = tree.node(id).tail.as_deref()
            && let Cow::Owned(decoded) = decode_for_write(tail)?
        {
            tree.node_mut(id).tail = Some(decoded.into());
        }
        if tree.tag(id) == "graphic" {
            for attr in DECODED_ATTRIBUTES {
                if let Some(value) = tree.get(id, attr)
                    && let Cow::Owned(decoded) = decode_for_write(value)?
                {
                    tree.set(id, attr, &decoded);
                }
            }
        }
    }
    Ok(())
}
