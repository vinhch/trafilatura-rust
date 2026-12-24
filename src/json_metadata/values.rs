//! `normalize_json_values` of upstream `json_metadata.py`: the text of every string in a parsed
//! JSON-LD value.

use std::borrow::Cow;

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

/// One character of a string that still holds its lone surrogates: `None` is a surrogate.
type Unit = Option<char>;

/// Whether `units` holds the text `pattern` at `at`; a surrogate matches no pattern character.
fn holds(units: &[Unit], at: usize, pattern: &str) -> bool {
    pattern
        .chars()
        .enumerate()
        .all(|(offset, c)| units.get(at + offset) == Some(&Some(c)))
}

/// `HTML_STRIP_TAGS.sub("", text)` for a text that holds lone surrogates at the character offsets
/// `lone`, then the surrogates dropped. A surrogate is matched by `.` and by `[^>]` only, as Python's
/// regex sees it. Linear: a `<!--` or `<` that cannot close is not scanned again from a later start.
// upstream: utils.py::HTML_STRIP_TAGS
fn strip_tags_with_surrogates(text: &str, lone: &[usize]) -> String {
    let mut units: Vec<Unit> = Vec::with_capacity(text.len());
    let mut offsets = lone.iter().peekable();
    for (at, c) in text.chars().enumerate() {
        while offsets.next_if(|&&offset| offset <= at).is_some() {
            units.push(None);
        }
        units.push(Some(c));
    }
    units.extend(offsets.map(|_| None));

    let mut out = String::with_capacity(text.len());
    // a comment that starts before this index cannot close: `-->` is absent up to a newline or the end
    let mut comment_dead_until = 0;
    let mut tag_dead = false;
    let mut at = 0;
    while let Some(&unit) = units.get(at) {
        if unit == Some('<') {
            if holds(&units, at, "<!--") && at + 4 > comment_dead_until {
                match comment_end(&units, at + 4) {
                    Ok(end) => {
                        at = end;
                        continue;
                    }
                    Err(stopped) => comment_dead_until = stopped,
                }
            }
            if !tag_dead {
                match units
                    .get(at + 1..)
                    .and_then(|rest| rest.iter().position(|&u| u == Some('>')))
                {
                    Some(close) => {
                        at += close + 2;
                        continue;
                    }
                    None => tag_dead = true,
                }
            }
        }
        out.extend(unit);
        at += 1;
    }
    out
}

/// The index after the `-->` that ends the comment whose body starts at `from`: the body is any
/// characters but a newline. `Err` is the index where the scan stopped, a newline or the end.
fn comment_end(units: &[Unit], from: usize) -> Result<usize, usize> {
    let mut at = from;
    loop {
        if holds(units, at, "-->") {
            return Ok(at + 3);
        }
        match units.get(at) {
            None | Some(Some('\n')) => return Err(at),
            Some(_) => at += 1,
        }
    }
}

/// Replaces each string value of `json` (never a key) by
/// `trim(unescape_json_string(HTML_STRIP_TAGS.sub("", value)))`, as upstream does after the parse: the
/// markup goes first, then the lone surrogates and the character references. Upstream recurses, so a
/// value nested past Python's recursion limit is [`JsonFailure::Raised`] here, at the depth
/// `MAX_FRAMES` gives, found by a walk over an explicit stack. Checks `call` about every
/// `CHECK_INTERVAL` nodes.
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
    let lone = json.string_surrogates(node);
    // markup goes first so that an escaped angle bracket stays text, the surrogates with it
    let stripped = if lone.is_empty() {
        sub_all(&HTML_STRIP_TAGS, text, "")
    } else {
        Cow::Owned(strip_tags_with_surrogates(text, lone))
    };
    if level + STRING_FRAMES > MAX_FRAMES
        || (level + CHARREF_FRAMES > MAX_FRAMES && has_charref(&stripped))
    {
        return Err(Raised.into());
    }
    let unescaped = unescape(&stripped)?;
    let normalized = trim(&unescaped);
    if normalized == text && lone.is_empty() {
        return Ok(());
    }
    let normalized = normalized.into_owned();
    json.set_string(node, &normalized)?;
    Ok(())
}

#[cfg(test)]
mod tests;
