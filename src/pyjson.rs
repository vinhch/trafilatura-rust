//! Python's `json.loads` and the string part of `json.dumps`, over a flat document.
//!
//! `serde_json` differs from CPython's decoder where it changes which JSON-LD scripts parse (lone
//! surrogates, raw control characters with `strict=False`, `NaN`, the 4300-digit integer limit, the
//! nesting cap), so the grammar is written here. The document holds no type that contains itself,
//! and the parser and every reader are loops, so a 9998-deep document neither overflows the stack
//! while parsing nor while dropping.

use std::collections::HashMap;
use std::ops::Range;

use crate::cancel::Call;
use crate::error::{ExtractError, InputLimit, Rejection};
use crate::html_processing::tick;
use crate::pystr::MAX_STR_DIGITS;

/// Deepest nesting of lists and objects that parses; CPython's decoder raises `RecursionError` one
/// level deeper.
const MAX_DEPTH: usize = 9998;

/// Most values one [`try_loads`] call builds, containers included; the next one stops the parse as
/// `Stop::Raised`, so the nodes, list items and object entries it builds are bounded by this count,
/// not by the input length.
// deviation: D-33
pub(crate) const MAX_JSON_VALUES: usize = 8_000_000;

/// An object scans its entries linearly for a repeated key up to this many entries, then keeps a
/// hash index.
const LINEAR_SCAN_LIMIT: usize = 16;

/// What a node of a [`Json`] document holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    /// `null`.
    Null,
    /// `true` or `false`, read with [`Json::is_truthy`].
    Bool,
    /// Any number, `NaN` and `Infinity` included, read with [`Json::is_truthy`].
    Number,
    /// A string, read with [`Json::as_str`].
    Str,
    /// A list, read with [`Json::items`].
    List,
    /// An object, read with [`Json::entries`] and [`Json::get`].
    Object,
}

/// A node of a [`Json`] document, valid for the document that returned it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct JsonRef(u32);

/// `start` and `len` select a range of `strings` for a string, of `children` for a list and of
/// `entries` for an object. For a `true` or a number `start` is 1 when Python reads the value as
/// truthy; the other fields are zero for those kinds and for `null` and `false`.
#[derive(Clone, Copy, Debug)]
struct Node {
    kind: Kind,
    start: u32,
    len: u32,
}

/// An object entry; the key is a range of `strings`.
#[derive(Clone, Copy, Debug)]
struct Entry {
    key_start: u32,
    key_len: u32,
    value: u32,
}

/// A parsed JSON document in flat vectors, so that dropping, cloning and printing it never recurse.
#[derive(Clone, Debug)]
pub struct Json {
    nodes: Vec<Node>,
    strings: String,
    children: Vec<u32>,
    entries: Vec<Entry>,
    root: u32,
    /// For each string node that held a lone surrogate under `LoneSurrogate::Record`, by ascending
    /// node: its range of `lone_offsets`.
    lone_nodes: Vec<(u32, Range<usize>)>,
    lone_offsets: Vec<usize>,
}

fn span(start: u32, len: u32) -> Range<usize> {
    let start = start as usize;
    start..start.saturating_add(len as usize)
}

impl Json {
    /// The top-level value.
    pub fn root(&self) -> JsonRef {
        JsonRef(self.root)
    }

    /// The kind of `r`.
    pub fn kind(&self, r: JsonRef) -> Kind {
        self.node(r).map_or(Kind::Null, |node| node.kind)
    }

    /// The text of a string node, `None` for any other kind. A lone surrogate escape reads as
    /// U+FFFF.
    pub fn as_str(&self, r: JsonRef) -> Option<&str> {
        let node = self.node(r).filter(|node| node.kind == Kind::Str)?;
        self.strings.get(span(node.start, node.len))
    }

    /// The elements of a list in order, none for any other kind.
    pub fn items(&self, r: JsonRef) -> impl ExactSizeIterator<Item = JsonRef> + '_ {
        let ids: &[u32] = match self.node(r) {
            Some(node) if node.kind == Kind::List => self
                .children
                .get(span(node.start, node.len))
                .unwrap_or_default(),
            _ => &[],
        };
        ids.iter().map(|&id| JsonRef(id))
    }

    /// The `(key, value)` pairs of an object, none for any other kind. A repeated key keeps the
    /// position of its first occurrence and the value of its last. A key written with a lone
    /// surrogate escape reads with U+FFFF, so two distinct keys can read alike.
    pub fn entries(&self, r: JsonRef) -> impl ExactSizeIterator<Item = (&str, JsonRef)> + '_ {
        let entries: &[Entry] = match self.node(r) {
            Some(node) if node.kind == Kind::Object => self
                .entries
                .get(span(node.start, node.len))
                .unwrap_or_default(),
            _ => &[],
        };
        entries.iter().map(|entry| {
            let key = self
                .strings
                .get(span(entry.key_start, entry.key_len))
                .unwrap_or_default();
            (key, JsonRef(entry.value))
        })
    }

    /// The value of the first entry of an object whose readable key is `key`; callers look up
    /// ASCII keys only.
    pub fn get(&self, r: JsonRef, key: &str) -> Option<JsonRef> {
        self.entries(r)
            .find_map(|(entry_key, value)| (entry_key == key).then_some(value))
    }

    /// Python's truthiness of the value: `null`, `false`, a number that reads as zero (`0`, `-0`,
    /// `0.0`, `1e-400`), an empty string, list or object are falsy; `NaN` and `Infinity` are truthy.
    pub fn is_truthy(&self, r: JsonRef) -> bool {
        self.node(r).is_some_and(|node| match node.kind {
            Kind::Null => false,
            Kind::Bool | Kind::Number => node.start == 1,
            Kind::Str | Kind::List | Kind::Object => node.len > 0,
        })
    }

    /// The character offsets in the text of the string node `r` where a lone surrogate escape stood,
    /// in ascending order, one per surrogate; empty for any other kind, and for a string that held
    /// none or was set with [`Json::set_string`]. Only `LoneSurrogate::Record` fills it.
    pub(crate) fn string_surrogates(&self, r: JsonRef) -> &[usize] {
        let found = self
            .lone_nodes
            .binary_search_by_key(&r.0, |(node, _)| *node);
        found
            .ok()
            .and_then(|at| self.lone_nodes.get(at))
            .and_then(|(_, range)| self.lone_offsets.get(range.clone()))
            .unwrap_or_default()
    }

    /// Makes `text` the text of the string node `r`; any other kind stays as it is. The old text
    /// stays in the buffer, unread, and the surrogates of the string are forgotten. Fails with
    /// `InputTooLarge(JsonSize)` when the buffer would pass 32-bit offsets.
    pub(crate) fn set_string(&mut self, r: JsonRef, text: &str) -> Result<(), ExtractError> {
        if self.kind(r) != Kind::Str {
            return Ok(());
        }
        let start = offset_u32(self.strings.len())?;
        let len = offset_u32(text.len())?;
        offset_u32(self.strings.len().saturating_add(text.len()))?;
        self.strings.push_str(text);
        if let Some(node) = self.nodes.get_mut(r.0 as usize) {
            node.start = start;
            node.len = len;
        }
        if let Ok(at) = self
            .lone_nodes
            .binary_search_by_key(&r.0, |(node, _)| *node)
            && let Some((_, range)) = self.lone_nodes.get_mut(at)
        {
            range.end = range.start;
        }
        Ok(())
    }

    fn node(&self, r: JsonRef) -> Option<Node> {
        self.nodes.get(r.0 as usize).copied()
    }
}

/// Why a parse stopped.
enum Stop {
    /// Python raises `JSONDecodeError`: the text is no document.
    Decode,
    /// Python raises another exception: `RecursionError` past `MAX_DEPTH`, `ValueError` for an
    /// integer of more than `MAX_STR_DIGITS` digits. Also a document past `MAX_JSON_VALUES`
    /// values (D-33), which Python has no limit for.
    Raised,
    /// The call was cancelled, or a size limit of this port was reached.
    Call(ExtractError),
}

impl From<ExtractError> for Stop {
    fn from(error: ExtractError) -> Self {
        Self::Call(error)
    }
}

fn offset_u32(n: usize) -> Result<u32, ExtractError> {
    u32::try_from(n)
        .map_err(|_| ExtractError::Rejected(Rejection::InputTooLarge(InputLimit::JsonSize)))
}

fn to_u32(n: usize) -> Result<u32, Stop> {
    offset_u32(n).map_err(Stop::Call)
}

/// Keys of one large object. A key that held a lone surrogate is identified by its UTF-16 units,
/// any other by its text, so the escapes for D800, D801 and FFFF stay three keys although all
/// read as U+FFFF. The maps use std's randomly seeded hasher, so a page cannot craft collisions.
#[derive(Default)]
struct KeyIndex {
    plain: HashMap<Box<str>, usize>,
    lone: HashMap<Box<[u16]>, usize>,
}

impl KeyIndex {
    fn find(&self, key: &str, units: Option<&[u16]>) -> Option<usize> {
        match units {
            Some(units) => self.lone.get(units),
            None => self.plain.get(key),
        }
        .copied()
    }

    fn insert(&mut self, key: &str, units: Option<&[u16]>, at: usize) {
        match units {
            Some(units) => self.lone.insert(units.into(), at),
            None => self.plain.insert(key.into(), at),
        };
    }
}

/// A list or object being parsed. `start` is where its children begin in the parser's pending
/// vector.
enum Frame {
    List {
        start: usize,
    },
    Object {
        start: usize,
        /// The pending entry that the value being parsed belongs to.
        current: usize,
        /// Built once the object passes `LINEAR_SCAN_LIMIT` entries.
        index: Option<KeyIndex>,
    },
}

/// The UTF-16 units of an object key that held a lone surrogate, `None` for any other key.
type KeyUnits = Option<Box<[u16]>>;

/// An object entry before its object closes, with the UTF-16 units of its key when the key held a
/// lone surrogate.
type PendingEntry = (Entry, KeyUnits);

struct Parser<'a> {
    text: &'a str,
    pos: usize,
    strict: bool,
    lone: LoneSurrogate,
    /// Byte offsets, in the string value being read, where a lone surrogate stood.
    lone_bytes: Vec<usize>,
    out: Json,
    pending: Vec<u32>,
    pending_entries: Vec<PendingEntry>,
    frames: Vec<Frame>,
    visited: usize,
}

/// Appends `text` to the string being built and, when it tracks the UTF-16 units of a key, to them.
fn append(strings: &mut String, units: &mut Option<Vec<u16>>, text: &str) {
    strings.push_str(text);
    if let Some(units) = units {
        units.extend(text.encode_utf16());
    }
}

fn hex4(bytes: &[u8], at: usize) -> Option<u32> {
    let digits = bytes.get(at..at.checked_add(4)?)?;
    digits.iter().try_fold(0u32, |value, &byte| {
        Some(value << 4 | char::from(byte).to_digit(16)?)
    })
}

/// The length of the number that starts `rest`, as CPython's scanner reads it: an optional `-`, an
/// integer without leading zeros, an optional fraction and an optional exponent. An integer of
/// more than `MAX_STR_DIGITS` digits fails, as `int()` does; a float has no limit.
fn number_len(rest: &[u8]) -> Result<usize, Stop> {
    let digits_from = |from: usize| {
        rest.get(from..)
            .unwrap_or_default()
            .iter()
            .take_while(|byte| byte.is_ascii_digit())
            .count()
    };
    let mut end = usize::from(rest.first() == Some(&b'-'));
    let integer_digits = match rest.get(end) {
        Some(b'1'..=b'9') => digits_from(end),
        Some(b'0') => 1,
        _ => return Err(Stop::Decode),
    };
    end += integer_digits;
    let mut is_float = false;
    if rest.get(end) == Some(&b'.') && rest.get(end + 1).is_some_and(u8::is_ascii_digit) {
        is_float = true;
        end += 1 + digits_from(end + 1);
    }
    if matches!(rest.get(end), Some(b'e' | b'E')) {
        let sign = usize::from(matches!(rest.get(end + 1), Some(b'+' | b'-')));
        let exponent_digits = digits_from(end + 1 + sign);
        if exponent_digits > 0 {
            is_float = true;
            end += 1 + sign + exponent_digits;
        }
    }
    if !is_float && integer_digits > MAX_STR_DIGITS {
        return Err(Stop::Raised);
    }
    Ok(end)
}

/// Whether the number `text` (a scanned JSON number) reads as zero: `int("-0")` and `float` of
/// `0.0` or an exponent that underflows, `1e-400`.
fn is_zero(text: &[u8]) -> bool {
    std::str::from_utf8(text).is_ok_and(|text| text.parse::<f64>() == Ok(0.0))
}

impl<'a> Parser<'a> {
    fn new(text: &'a str, strict: bool, lone: LoneSurrogate) -> Self {
        Self {
            text,
            pos: 0,
            strict,
            lone,
            lone_bytes: Vec::new(),
            out: Json {
                nodes: Vec::new(),
                strings: String::new(),
                children: Vec::new(),
                entries: Vec::new(),
                root: 0,
                lone_nodes: Vec::new(),
                lone_offsets: Vec::new(),
            },
            pending: Vec::new(),
            pending_entries: Vec::new(),
            frames: Vec::new(),
            visited: 0,
        }
    }

    fn peek(&self) -> Option<u8> {
        self.text.as_bytes().get(self.pos).copied()
    }

    /// Skips JSON whitespace, which is `" \t\n\r"` only.
    fn skip_space(&mut self) {
        let rest = self.text.as_bytes().get(self.pos..).unwrap_or_default();
        self.pos += rest
            .iter()
            .take_while(|byte| matches!(byte, b' ' | b'\t' | b'\n' | b'\r'))
            .count();
    }

    fn push_node(&mut self, kind: Kind, start: usize, len: usize) -> Result<u32, Stop> {
        // deviation: D-33
        if self.out.nodes.len() >= MAX_JSON_VALUES {
            return Err(Stop::Raised);
        }
        let id = to_u32(self.out.nodes.len())?;
        self.out.nodes.push(Node {
            kind,
            start: to_u32(start)?,
            len: to_u32(len)?,
        });
        Ok(id)
    }

    /// Parses the whole text into `out`. One loop: a value is parsed, then closed into the
    /// innermost open list or object, which may close in turn; no call nests with the document.
    fn run(&mut self, call: &Call<'_>) -> Result<(), Stop> {
        loop {
            self.skip_space();
            let Some(first) = self.peek() else {
                return Err(Stop::Decode);
            };
            tick(&mut self.visited, call)?;
            let value = match first {
                b'{' => self.open_object()?,
                b'[' => self.open_list()?,
                b'"' => {
                    self.pos += 1;
                    let (start, _) = self.string(false)?;
                    let len = self.out.strings.len() - start;
                    let node = self.push_node(Kind::Str, start, len)?;
                    self.keep_lone_offsets(node, start);
                    Some(node)
                }
                _ => Some(self.scalar(first)?),
            };
            // `None`: a container opened and waits for its first value.
            let Some(mut node) = value else { continue };
            loop {
                match self.frames.last_mut() {
                    None => {
                        self.skip_space();
                        if self.pos < self.text.len() {
                            return Err(Stop::Decode);
                        }
                        self.out.root = node;
                        return Ok(());
                    }
                    Some(Frame::List { start }) => {
                        let start = *start;
                        self.pending.push(node);
                        self.skip_space();
                        match self.peek() {
                            Some(b']') => {
                                self.pos += 1;
                                self.frames.pop();
                                let at = self.out.children.len();
                                let len = self.pending.len() - start;
                                self.out.children.extend(self.pending.drain(start..));
                                node = self.push_node(Kind::List, at, len)?;
                            }
                            Some(b',') => {
                                self.pos += 1;
                                break;
                            }
                            _ => return Err(Stop::Decode),
                        }
                    }
                    Some(Frame::Object { start, current, .. }) => {
                        let (start, current) = (*start, *current);
                        let (entry, _) =
                            self.pending_entries.get_mut(current).ok_or(Stop::Decode)?;
                        entry.value = node;
                        self.skip_space();
                        match self.peek() {
                            Some(b'}') => {
                                self.pos += 1;
                                self.frames.pop();
                                let at = self.out.entries.len();
                                let len = self.pending_entries.len() - start;
                                let closed = self.pending_entries.drain(start..);
                                self.out.entries.extend(closed.map(|(entry, _)| entry));
                                node = self.push_node(Kind::Object, at, len)?;
                            }
                            Some(b',') => {
                                self.pos += 1;
                                self.skip_space();
                                self.read_key()?;
                                break;
                            }
                            _ => return Err(Stop::Decode),
                        }
                    }
                }
            }
        }
    }

    /// Moves the surrogates seen while reading the string node `node`, whose text starts at `start`
    /// in `strings`, to the side table of the document as character offsets.
    fn keep_lone_offsets(&mut self, node: u32, start: usize) {
        if self.lone_bytes.is_empty() {
            return;
        }
        let text = self.out.strings.get(start..).unwrap_or_default();
        let first = self.out.lone_offsets.len();
        let (mut from, mut chars) = (0, 0);
        for &byte in &self.lone_bytes {
            chars += text.get(from..byte).map_or(0, |part| part.chars().count());
            from = byte;
            self.out.lone_offsets.push(chars);
        }
        let end = self.out.lone_offsets.len();
        self.out.lone_nodes.push((node, first..end));
        self.lone_bytes.clear();
    }

    /// Consumes `[` or `{` and the whitespace after it, within the nesting cap.
    fn enter(&mut self) -> Result<(), Stop> {
        if self.frames.len() >= MAX_DEPTH {
            return Err(Stop::Raised);
        }
        self.pos += 1;
        self.skip_space();
        Ok(())
    }

    /// At `[`: the node of an empty list, or `None` after opening a frame.
    fn open_list(&mut self) -> Result<Option<u32>, Stop> {
        self.enter()?;
        if self.peek() == Some(b']') {
            self.pos += 1;
            let at = self.out.children.len();
            return Ok(Some(self.push_node(Kind::List, at, 0)?));
        }
        self.frames.push(Frame::List {
            start: self.pending.len(),
        });
        Ok(None)
    }

    /// At `{`: the node of an empty object, or `None` after opening a frame and reading the first
    /// key.
    fn open_object(&mut self) -> Result<Option<u32>, Stop> {
        self.enter()?;
        if self.peek() == Some(b'}') {
            self.pos += 1;
            let at = self.out.entries.len();
            return Ok(Some(self.push_node(Kind::Object, at, 0)?));
        }
        self.frames.push(Frame::Object {
            start: self.pending_entries.len(),
            current: 0,
            index: None,
        });
        self.read_key()?;
        Ok(None)
    }

    /// Reads `"key" :` and registers the entry in the open object.
    fn read_key(&mut self) -> Result<(), Stop> {
        if self.peek() != Some(b'"') {
            return Err(Stop::Decode);
        }
        self.pos += 1;
        let (key_start, units) = self.string(true)?;
        self.skip_space();
        if self.peek() != Some(b':') {
            return Err(Stop::Decode);
        }
        self.pos += 1;
        self.add_entry(key_start, units)
    }

    /// Registers the key that `strings` holds from `key_start`. A repeated key reuses its first
    /// entry, whose value the next value replaces.
    fn add_entry(&mut self, key_start: usize, units: KeyUnits) -> Result<(), Stop> {
        let Some(Frame::Object {
            start,
            current,
            index,
        }) = self.frames.last_mut()
        else {
            return Err(Stop::Decode);
        };
        let strings = &self.out.strings;
        let key = strings.get(key_start..).ok_or(Stop::Decode)?;
        let existing = match index {
            Some(index) => index.find(key, units.as_deref()),
            None => self
                .pending_entries
                .get(*start..)
                .unwrap_or_default()
                .iter()
                .position(|(entry, entry_units)| {
                    *entry_units == units
                        && strings.get(span(entry.key_start, entry.key_len)) == Some(key)
                })
                .map(|offset| offset + *start),
        };
        if let Some(found) = existing {
            self.out.strings.truncate(key_start);
            *current = found;
            return Ok(());
        }
        let entry = Entry {
            key_start: to_u32(key_start)?,
            key_len: to_u32(key.len())?,
            value: 0,
        };
        let at = self.pending_entries.len();
        if let Some(index) = index {
            index.insert(key, units.as_deref(), at);
        }
        self.pending_entries.push((entry, units));
        *current = at;
        if index.is_none() && at + 1 - *start > LINEAR_SCAN_LIMIT {
            let mut built = KeyIndex::default();
            let entries = self.pending_entries.get(*start..).unwrap_or_default();
            for (offset, (entry, entry_units)) in entries.iter().enumerate() {
                let text = strings
                    .get(span(entry.key_start, entry.key_len))
                    .unwrap_or_default();
                built.insert(text, entry_units.as_deref(), offset + *start);
            }
            *index = Some(built);
        }
        Ok(())
    }

    /// Reads a string whose opening quote is consumed, appending its text to `strings` from the
    /// returned offset. For a key, also returns its UTF-16 units when it held a lone surrogate.
    fn string(&mut self, is_key: bool) -> Result<(usize, KeyUnits), Stop> {
        let start = self.out.strings.len();
        let mut units: Option<Vec<u16>> = None;
        let text = self.text;
        loop {
            let rest = text.get(self.pos..).ok_or(Stop::Decode)?;
            let end = rest.find(['"', '\\']).ok_or(Stop::Decode)?;
            let run = rest.get(..end).unwrap_or_default();
            if self.strict && run.bytes().any(|byte| byte < 0x20) {
                return Err(Stop::Decode);
            }
            append(&mut self.out.strings, &mut units, run);
            let delimiter = rest.as_bytes().get(end).copied();
            self.pos += end + 1;
            if delimiter == Some(b'"') {
                break;
            }
            let escape = self.peek().ok_or(Stop::Decode)?;
            self.pos += 1;
            let plain = match escape {
                b'"' => '"',
                b'\\' => '\\',
                b'/' => '/',
                b'b' => '\u{8}',
                b'f' => '\u{c}',
                b'n' => '\n',
                b'r' => '\r',
                b't' => '\t',
                b'u' => {
                    self.unicode_escape(start, is_key, &mut units)?;
                    continue;
                }
                _ => return Err(Stop::Decode),
            };
            append(
                &mut self.out.strings,
                &mut units,
                plain.encode_utf8(&mut [0; 4]),
            );
        }
        Ok((start, units.map(Vec::into_boxed_slice)))
    }

    /// After `\u`: appends the code point. A high surrogate escape followed by a low one joins
    /// into one character, a lone surrogate reads as U+FFFF; a key keeps the lone surrogate's
    /// unit in `units`, started from the key's text so far at `start`.
    fn unicode_escape(
        &mut self,
        start: usize,
        is_key: bool,
        units: &mut Option<Vec<u16>>,
    ) -> Result<(), Stop> {
        let bytes = self.text.as_bytes();
        let mut code = hex4(bytes, self.pos).ok_or(Stop::Decode)?;
        self.pos += 4;
        let next_is_escape = bytes
            .get(self.pos..)
            .is_some_and(|rest| rest.starts_with(b"\\u"));
        if (0xD800..0xDC00).contains(&code) && next_is_escape {
            // CPython reads the second escape whether or not it joins, so a malformed one fails.
            let low = hex4(bytes, self.pos + 2).ok_or(Stop::Decode)?;
            if (0xDC00..0xE000).contains(&low) {
                code = 0x10000 + ((code - 0xD800) << 10 | (low - 0xDC00));
                self.pos += 6;
            }
        }
        if let Some(c) = char::from_u32(code) {
            append(&mut self.out.strings, units, c.encode_utf8(&mut [0; 4]));
            return Ok(());
        }
        if is_key {
            let tracked = units.get_or_insert_with(|| {
                let so_far = self.out.strings.get(start..).unwrap_or_default();
                so_far.encode_utf16().collect()
            });
            tracked.push(u16::try_from(code).unwrap_or(0xFFFF));
        } else if self.lone == LoneSurrogate::Record {
            self.lone_bytes.push(self.out.strings.len() - start);
            return Ok(());
        }
        self.out.strings.push('\u{FFFF}');
        Ok(())
    }

    /// Parses a literal or a number at `pos`, whose first byte is `first`.
    fn scalar(&mut self, first: u8) -> Result<u32, Stop> {
        let rest = self.text.as_bytes().get(self.pos..).unwrap_or_default();
        let (kind, len, truthy) = match first {
            b'n' if rest.starts_with(b"null") => (Kind::Null, 4, false),
            b't' if rest.starts_with(b"true") => (Kind::Bool, 4, true),
            b'f' if rest.starts_with(b"false") => (Kind::Bool, 5, false),
            b'N' if rest.starts_with(b"NaN") => (Kind::Number, 3, true),
            b'I' if rest.starts_with(b"Infinity") => (Kind::Number, 8, true),
            b'-' if rest.starts_with(b"-Infinity") => (Kind::Number, 9, true),
            _ => {
                let len = number_len(rest)?;
                (
                    Kind::Number,
                    len,
                    !is_zero(rest.get(..len).unwrap_or_default()),
                )
            }
        };
        self.pos += len;
        self.push_node(kind, usize::from(truthy), 0)
    }
}

/// Parses `text` as Python's `json.loads` does: `strict` rejects code points below U+0020 inside
/// strings, `NaN`, `Infinity` and `-Infinity` are numbers, a lone surrogate escape reads as U+FFFF,
/// an integer of more than 4300 digits and nesting deeper than 9998 levels fail, and so does a
/// document of more than `MAX_JSON_VALUES` (8,000,000) values (D-33). `Ok(None)` is a
/// Python parse failure; `Err` is a cancellation or deadline from `call`, which is checked once per
/// value, or `Rejection::InputTooLarge(InputLimit::JsonSize)` when a node count or offset does not
/// fit 32 bits (text over 4 GiB).
// upstream: json.loads (CPython)
pub fn loads(text: &str, strict: bool, call: &Call<'_>) -> Result<Option<Json>, ExtractError> {
    try_loads(text, strict, call).map(Result::ok)
}

/// Why [`try_loads`] gave no document.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Invalid {
    /// `json.JSONDecodeError`.
    Decode,
    /// Any other exception of the parse: nesting past 9998 levels (`RecursionError`), an integer
    /// of more than 4300 digits (`ValueError`), or more than `MAX_JSON_VALUES` values (D-33).
    Raised,
}

/// What a string value reads as where the text has a lone surrogate escape. An object key always
/// reads it as U+FFFF.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum LoneSurrogate {
    /// U+FFFF, as Python's `json.loads` followed by a UTF-8 encode would show it.
    Replace,
    /// Nothing: the character is gone from the value, and [`Json::string_surrogates`] gives the
    /// character offset where it stood.
    Record,
}

/// A list of `n` values in all, the list itself included: `[1,1,...,1]`. Needs `n >= 1`.
#[cfg(test)]
pub(crate) fn dense(n: usize) -> String {
    format!("[{}]", vec!["1"; n.saturating_sub(1)].join(","))
}

/// [`loads`] that tells a `JSONDecodeError` from every other Python exception of the parse.
// upstream: json.loads (CPython)
pub fn try_loads(
    text: &str,
    strict: bool,
    call: &Call<'_>,
) -> Result<Result<Json, Invalid>, ExtractError> {
    try_loads_with(text, strict, LoneSurrogate::Replace, call)
}

/// [`try_loads`] with the reading of a lone surrogate in a string value chosen by `lone`.
// upstream: json.loads (CPython)
pub(crate) fn try_loads_with(
    text: &str,
    strict: bool,
    lone: LoneSurrogate,
    call: &Call<'_>,
) -> Result<Result<Json, Invalid>, ExtractError> {
    let mut parser = Parser::new(text, strict, lone);
    match parser.run(call) {
        Ok(()) => Ok(Ok(parser.out)),
        Err(Stop::Decode) => Ok(Err(Invalid::Decode)),
        Err(Stop::Raised) => Ok(Err(Invalid::Raised)),
        Err(Stop::Call(error)) => Err(error),
    }
}

mod dumps;

pub use dumps::dumps_str;

#[cfg(test)]
mod tests;
