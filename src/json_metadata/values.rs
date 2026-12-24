//! `normalize_json_values` of upstream `json_metadata.py`: the text of every string in a parsed
//! JSON-LD value.

use crate::cancel::Call;
use crate::html_processing::tick;
use crate::pyhtml::unescape;
use crate::pyjson::{Json, JsonRef, Kind};
use crate::utils::{HTML_STRIP_TAGS, trim};

use super::{JsonFailure, Raised, sub_all};

/// The most frames of `normalize_json_values` that may be open at once, the call of the node itself
/// counted and the root's call being 1. Python's recursion limit allows 994 of them under `extract`:
/// 992 levels of nested values around a number still normalize, one more raises `RecursionError`.
// deviation: D-10
const MAX_FRAMES: usize = 994;

/// The frames a string's own normalization opens above its call: `unescape_json_string` and the
/// generator it joins, or the `unescape` it calls.
const STRING_FRAMES: usize = 2;

/// As `STRING_FRAMES`, for a string with a character reference: `html.unescape` calls back into
/// Python for each match, one frame deeper.
const CHARREF_FRAMES: usize = 3;

/// Whether `html.unescape`'s pattern `&(#[0-9]+;?|#[xX][0-9a-fA-F]+;?|[^\t\n\f <&#;]{1,32};?)` matches
/// in `text`.
fn has_charref(text: &str) -> bool {
    text.match_indices('&').any(|(at, _)| {
        let mut after = text.get(at + 1..).unwrap_or_default().chars();
        match after.next() {
            Some('#') => match after.next() {
                Some('x' | 'X') => after.next().is_some_and(|c| c.is_ascii_hexdigit()),
                Some(c) => c.is_ascii_digit(),
                None => false,
            },
            Some(c) => !matches!(c, '\t' | '\n' | '\u{c}' | ' ' | '<' | '&' | ';'),
            None => false,
        }
    })
}

/// Replaces each string value of `json` (never a key) by `trim(HTML_STRIP_TAGS.sub("", unescape(value)))`,
/// as upstream does after the parse. Upstream recurses, so a value nested past Python's recursion
/// limit is [`JsonFailure::Raised`] here, at the depth `MAX_FRAMES` gives, found by a walk over an
/// explicit stack. Checks `call` about every `CHECK_INTERVAL` nodes.
// upstream: json_metadata.py::normalize_json_values
// deviation: D-10
pub(crate) fn normalize_json_values(json: &mut Json, call: &Call<'_>) -> Result<(), JsonFailure> {
    let mut visited = 0;
    let mut pending = vec![(json.root(), 1_usize)];
    while let Some((node, level)) = pending.pop() {
        tick(&mut visited, call)?;
        if level > MAX_FRAMES {
            return Err(Raised.into());
        }
        match json.kind(node) {
            Kind::Str => normalize_string(json, node, level)?,
            Kind::List => pending.extend(json.items(node).map(|item| (item, level + 1))),
            Kind::Object => {
                pending.extend(json.entries(node).map(|(_, value)| (value, level + 1)));
            }
            Kind::Null | Kind::Bool | Kind::Number => {}
        }
    }
    Ok(())
}

/// One string of `normalize_json_values`, whose call is frame `level`.
fn normalize_string(json: &mut Json, node: JsonRef, level: usize) -> Result<(), JsonFailure> {
    let Some(text) = json.as_str(node) else {
        return Ok(());
    };
    if level + STRING_FRAMES > MAX_FRAMES
        || (level + CHARREF_FRAMES > MAX_FRAMES && has_charref(text))
    {
        return Err(Raised.into());
    }
    let unescaped = unescape(text)?;
    let stripped = sub_all(&HTML_STRIP_TAGS, &unescaped, "");
    let normalized = trim(&stripped);
    if normalized == text {
        return Ok(());
    }
    let normalized = normalized.into_owned();
    json.set_string(node, &normalized)?;
    Ok(())
}

#[cfg(test)]
mod tests;
