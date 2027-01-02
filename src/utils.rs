//! Input decoding, HTML loading and the text helpers, ported from upstream `utils.py`.
//! size: the port of upstream's utils.py, one module per upstream file

use std::borrow::Cow;
use std::sync::LazyLock;

use charset_norm::codecs::{Errors, decode};
use charset_norm::from_bytes;
use regex::Regex;

use crate::cancel::{CHECK_INTERVAL, Call};
use crate::dom::{NodeId, ParseLimits, Tree, parse_document};
use crate::error::{ExtractError, InputLimit, Rejection};
use crate::pystr;

/// Input accepted by `load_html`.
// upstream: utils.py::HtmlInput
#[derive(Clone, Copy, Debug)]
pub enum HtmlInput<'a> {
    /// Raw bytes, possibly compressed, in an unknown encoding.
    Bytes(&'a [u8]),
    /// An already decoded string.
    Str(&'a str),
}

// The patterns are literals that compile (`patterns_compile` forces each one); `None` would make
// the step that uses it a no-op instead of a panic.
fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// Matches a doctype that contains a slash, which libxml2 mishandles.
// upstream: utils.py::DOCTYPE_TAG
pub static DOCTYPE_TAG: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r"(?i)^< ?! ?DOCTYPE[^>]*/[^<>]*>"));

/// Matches a self-closing `<html .../>` tag.
// upstream: utils.py::FAULTY_HTML
pub static FAULTY_HTML: LazyLock<Option<Regex>> = LazyLock::new(|| compile(r"(?i)(<html.*?)\s*/>"));

/// Matches control characters that XML cannot hold.
// upstream: utils.py::INVALID_XML_CHARS
pub static INVALID_XML_CHARS: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r"[\x00-\x08\x0b\x0c\x0e-\x1f\x{fffe}\x{ffff}]"));

/// Matches an HTML comment (not across a newline) or a tag.
// upstream: utils.py::HTML_STRIP_TAGS
pub static HTML_STRIP_TAGS: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r"(<!--.*?-->|<[^>]*>)"));

/// `text` without its comments and tags: upstream's `HTML_STRIP_TAGS.sub("", text)`.
pub(crate) fn strip_tags(text: &str) -> Cow<'_, str> {
    match HTML_STRIP_TAGS.as_ref() {
        Some(regex) => regex.replace_all(text, ""),
        None => text.into(),
    }
}

/// Most members of a concatenated gzip or zstd stream; bgzip output needs about 320 for 20 MB.
// upstream: utils.py::MAX_MEMBERS
#[cfg(feature = "decompress")]
const MAX_MEMBERS: usize = 1000;

/// Largest zstd window the decoder accepts: 128 MiB, the reference decoder's default limit.
#[cfg(feature = "decompress")]
const ZSTD_MAX_WINDOW: u64 = 1 << 27;

/// Why a bounded gzip or zstd decoder stopped before the end of its input.
#[cfg(feature = "decompress")]
#[derive(Debug)]
enum CapError {
    /// Corrupt, truncated or with more than `MAX_MEMBERS` members: the bytes are kept as they are.
    Failed,
    /// The output is longer than `max_size`.
    Oversized,
}

/// Why `decompress` gives no bytes.
#[cfg_attr(not(feature = "decompress"), allow(dead_code))]
#[derive(Debug)]
enum Stop {
    /// Gzip or zstd output past `max_size`, which `load_html` rejects as `InputTooLarge`.
    Oversized,
    /// A `Call::check` failed while a decoder read its input.
    Call(ExtractError),
}

/// Compressed bytes the decoders consume between two `Call::check` calls.
#[cfg(feature = "decompress")]
const DECOMPRESS_CHECK_BYTES: usize = 256 * 1024;

/// The compressed input behind every decoder, with a `Call::check` each `DECOMPRESS_CHECK_BYTES`
/// consumed: empty blocks give no output, so one decoder read can consume the whole input. A failed
/// check is an I/O error, which the decoder reports as corrupt input, and stays in `stopped`.
#[cfg(feature = "decompress")]
struct CheckedInput<'a, 'c> {
    rest: &'a [u8],
    since_check: usize,
    call: &'c Call<'c>,
    stopped: Option<ExtractError>,
}

#[cfg(feature = "decompress")]
impl<'a, 'c> CheckedInput<'a, 'c> {
    fn new(rest: &'a [u8], call: &'c Call<'c>) -> Self {
        Self {
            rest,
            since_check: 0,
            call,
            stopped: None,
        }
    }
}

#[cfg(feature = "decompress")]
impl std::io::BufRead for CheckedInput<'_, '_> {
    fn fill_buf(&mut self) -> std::io::Result<&[u8]> {
        if self.since_check >= DECOMPRESS_CHECK_BYTES {
            if let Err(error) = self.call.check() {
                self.stopped = Some(error);
                return Err(std::io::ErrorKind::Other.into());
            }
            self.since_check = 0;
        }
        let room = DECOMPRESS_CHECK_BYTES - self.since_check;
        Ok(self.rest.get(..room).unwrap_or(self.rest))
    }

    fn consume(&mut self, len: usize) {
        self.rest = self.rest.get(len..).unwrap_or_default();
        self.since_check = self.since_check.saturating_add(len);
    }
}

#[cfg(feature = "decompress")]
impl std::io::Read for CheckedInput<'_, '_> {
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        use std::io::BufRead;
        let len = std::io::Read::read(&mut self.fill_buf()?, buf)?;
        self.consume(len);
        Ok(len)
    }
}

/// Appends `source` to `out` up to its end. `Oversized` when `out` passes `max_size`; `Failed`
/// when `source` errors first.
// upstream: utils.py::_capped
#[cfg(feature = "decompress")]
fn capped(source: impl std::io::Read, max_size: usize, out: &mut Vec<u8>) -> Result<(), CapError> {
    use std::io::Read;
    let room = u64::try_from(max_size.saturating_add(1).saturating_sub(out.len()))
        .map_err(|_| CapError::Failed)?;
    source
        .take(room)
        .read_to_end(out)
        .map_err(|_| CapError::Failed)?;
    if out.len() > max_size {
        return Err(CapError::Oversized);
    }
    Ok(())
}

/// What follows the NUL padding that gzip allows between members.
#[cfg(feature = "decompress")]
fn skip_nul_padding(rest: &[u8]) -> &[u8] {
    let padding = rest.iter().take_while(|&&byte| byte == 0).count();
    rest.get(padding..).unwrap_or_default()
}

// upstream: utils.py::_bounded_members (gzip)
#[cfg(feature = "decompress")]
fn bounded_gzip_members(
    input: &mut CheckedInput<'_, '_>,
    max_size: usize,
) -> Result<Vec<u8>, CapError> {
    let mut out = Vec::new();
    for _ in 0..MAX_MEMBERS {
        capped(
            flate2::bufread::GzDecoder::new(&mut *input),
            max_size,
            &mut out,
        )?;
        input.rest = skip_nul_padding(input.rest);
        if input.rest.is_empty() {
            return Ok(out);
        }
    }
    Err(CapError::Failed)
}

// upstream: utils.py::_bounded_members (zstd)
#[cfg(feature = "decompress")]
fn bounded_zstd_frames(
    input: &mut CheckedInput<'_, '_>,
    max_size: usize,
) -> Result<Vec<u8>, CapError> {
    use ruzstd::decoding::StreamingDecoder;
    let mut out = Vec::new();
    for _ in 0..MAX_MEMBERS {
        let mut frame = StreamingDecoder::new_with_max_window_size(&mut *input, ZSTD_MAX_WINDOW)
            .map_err(|_| CapError::Failed)?;
        capped(&mut frame, max_size, &mut out)?;
        // A frame cut short is not a whole document.
        if !frame.decoder.is_finished() {
            return Err(CapError::Failed);
        }
        input.rest = skip_nul_padding(input.rest);
        if input.rest.is_empty() {
            return Ok(out);
        }
    }
    Err(CapError::Failed)
}

// upstream: utils.py::_bounded_inflate
#[cfg(feature = "decompress")]
fn bounded_inflate(input: &mut CheckedInput<'_, '_>, max_size: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    capped(flate2::bufread::ZlibDecoder::new(input), max_size, &mut out).ok()?;
    Some(out)
}

// upstream: utils.py::_bounded_unbrotli
// Trailing bytes after a valid brotli stream are read ahead and not noticed; upstream keeps the input.
#[cfg(feature = "decompress")]
fn bounded_unbrotli(input: &mut CheckedInput<'_, '_>, max_size: usize) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    capped(
        brotli_decompressor::Decompressor::new(input, 4096),
        max_size,
        &mut out,
    )
    .ok()?;
    // Input that is not brotli can decode to nothing without an error.
    (!out.is_empty()).then_some(out)
}

/// Names `detect_encoding_with` drops from the detector's guesses: UTF-8 was ruled out before it ran.
// upstream: utils.py::UNICODE_ALIASES
const UNICODE_ALIASES: [&str; 2] = ["utf-8", "utf_8"];

/// Codec names to try for bytes that are not valid UTF-8, best first, as `charset_normalizer` ranks
/// them; `["utf-8"]` for valid UTF-8. May be empty when the detector finds no match, as for some
/// UTF-8 text with stray bytes.
///
/// Inputs of 10 000 bytes or more are judged on their first and last 5000 bytes, then on the whole
/// input when those give no match. `check` runs before each `from_bytes` call; its error is
/// returned.
// upstream: utils.py::detect_encoding
pub fn detect_encoding_with<E>(
    content: &[u8],
    check: &mut impl FnMut() -> Result<(), E>,
) -> Result<Vec<String>, E> {
    if std::str::from_utf8(content).is_ok() {
        return Ok(vec!["utf-8".to_owned()]);
    }
    // deviation: D-31 (upstream's cchardet branch is absent)
    let matches = match (content.len() < 10_000, content.get(..5000), tail(content)) {
        (false, Some(head), Some(tail)) => {
            check()?;
            let sampled = from_bytes(&[head, tail].concat());
            if sampled.is_empty() {
                check()?;
                from_bytes(content)
            } else {
                sampled
            }
        }
        _ => {
            check()?;
            from_bytes(content)
        }
    };
    Ok(matches
        .iter()
        .map(|found| found.encoding())
        .filter(|name| !UNICODE_ALIASES.contains(name))
        .map(str::to_owned)
        .collect())
}

/// The last 5000 bytes of `content`, if it has that many.
fn tail(content: &[u8]) -> Option<&[u8]> {
    content.get(content.len().checked_sub(5000)?..)
}

/// Decompresses `content` by magic number, or by trying brotli then zlib, capped at `max_size`,
/// when the `decompress` feature is on; the bytes come back unchanged without it. Gzip and zstd
/// output past `max_size` gives `Err(Oversized)`; input that is not compressed, corrupt or
/// truncated, and brotli or zlib output past the cap, give the bytes unchanged, as upstream does.
// upstream: utils.py::handle_compressed_file
fn decompress<'a>(
    content: &'a [u8],
    max_size: usize,
    call: &Call<'_>,
) -> Result<Cow<'a, [u8]>, Stop> {
    // deviation: D-4 (without the `decompress` feature the bytes are used as they are)
    #[cfg(not(feature = "decompress"))]
    {
        let _ = (max_size, call);
        Ok(Cow::Borrowed(content))
    }
    #[cfg(feature = "decompress")]
    {
        // one reader for every decoder and member, so that short members add up to a check
        let mut input = CheckedInput::new(content, call);
        let unpacked = if content.starts_with(&[0x1f, 0x8b, 0x08]) {
            bounded_gzip_members(&mut input, max_size).map(Some)
        } else if content.starts_with(&[0x28, 0xb5, 0x2f, 0xfd]) {
            bounded_zstd_frames(&mut input, max_size).map(Some)
        } else {
            Ok(bounded_unbrotli(&mut input, max_size).or_else(|| {
                if input.stopped.is_some() {
                    return None;
                }
                input.rest = content;
                bounded_inflate(&mut input, max_size)
            }))
        };
        if let Some(error) = input.stopped {
            return Err(Stop::Call(error));
        }
        match unpacked {
            Ok(out) => Ok(out.map_or(Cow::Borrowed(content), Cow::Owned)),
            Err(CapError::Failed) => Ok(Cow::Borrowed(content)),
            // deviation: D-29 (upstream keeps the raw bytes when the output is too large)
            Err(CapError::Oversized) => Err(Stop::Oversized),
        }
    }
}

/// Decodes `content`, already decompressed, to text: strict UTF-8 first, then the guessed encodings,
/// then UTF-8 with U+FFFD for what is invalid. Borrows when no copy is needed. `check` runs before
/// each detection pass and each decode guess; its error is returned.
// upstream: utils.py::decode_file
pub fn decode_bytes<'a, E>(
    content: Cow<'a, [u8]>,
    check: &mut impl FnMut() -> Result<(), E>,
) -> Result<Cow<'a, str>, E> {
    // Fast path: valid UTF-8, a BOM kept as U+FEFF.
    let content = match content {
        Cow::Borrowed(bytes) => match rogue_unit::utf8::validate(bytes) {
            Ok(text) => return Ok(Cow::Borrowed(text)),
            Err(_) => Cow::Borrowed(bytes),
        },
        Cow::Owned(bytes) => match rogue_unit::utf8::validate_owned(bytes) {
            Ok(text) => return Ok(Cow::Owned(text)),
            Err(err) => Cow::Owned(err.into_bytes()),
        },
    };
    let encodings = detect_encoding_with(&content, check)?;
    decode_with(&content, &encodings, check)
}

/// Magic numbers of the file kinds `is_binary` rejects: zip, PDF, PNG, JPEG, GIF, gzip and zstd;
/// WebP is a RIFF container checked apart.
const BINARY_MAGICS: [&[u8]; 8] = [
    b"PK\x03\x04",
    b"%PDF-",
    b"\x89PNG\r\n\x1a\n",
    b"\xff\xd8\xff",
    b"GIF87a",
    b"GIF89a",
    b"\x1f\x8b\x08",
    b"\x28\xb5\x2f\xfd",
];

/// Whether `content` starts with the magic number of a known binary kind and has no `html` (any
/// case) in its first 200 bytes, which is where upstream's `is_dubious_html` looks (50
/// characters). For a real binary file upstream returns `None` too; text with such a prefix and a
/// parse of 2 or more children (`GIF89a<p>a</p><p>b</p>`) gets a tree there but is rejected here.
// deviation: D-12 (upstream decodes and parses the file in full before it returns `None`)
fn is_binary(content: &[u8]) -> bool {
    let is_webp = content.starts_with(b"RIFF") && content.get(8..12) == Some(b"WEBP".as_slice());
    (is_webp || BINARY_MAGICS.iter().any(|magic| content.starts_with(magic)))
        && !content
            .get(..200)
            .unwrap_or(content)
            .windows(4)
            .any(|window| window.eq_ignore_ascii_case(b"html"))
}

/// Decodes `content` with the first of `encodings` that does it strictly, else as UTF-8 with
/// U+FFFD for what is invalid. A name the detector crate has no codec for, and bytes the codec
/// rejects, both move on to the next guess. `check` runs before each guess; its error is returned.
// upstream: utils.py::decode_file
fn decode_with<E>(
    content: &[u8],
    encodings: &[String],
    check: &mut impl FnMut() -> Result<(), E>,
) -> Result<Cow<'static, str>, E> {
    for encoding in encodings {
        check()?;
        if let Ok(text) = decode(content, encoding, Errors::Strict) {
            return Ok(Cow::Owned(text));
        }
    }
    // Destructive fallback if nothing else succeeded.
    Ok(Cow::Owned(String::from_utf8_lossy(content).into_owned()))
}

/// Whether the start of the page, lowercased, has no `html` in it.
// upstream: utils.py::is_dubious_html
pub fn is_dubious_html(beginning: &str) -> bool {
    !beginning.contains("html")
}

/// Whether `INVALID_XML_CHARS` matches `html`: a C0 control other than tab, line feed and carriage
/// return, or U+FFFE or U+FFFF.
fn has_invalid_xml_char(html: &str) -> bool {
    // no branch inside a chunk, so it vectorizes: the scan runs over every page and rarely hits
    let mut has_lead_byte = false;
    for chunk in html.as_bytes().chunks(64) {
        let (mut control, mut lead) = (false, false);
        for &byte in chunk {
            control |= (byte < 0x20) & (byte != b'\t') & (byte != b'\n') & (byte != b'\r');
            lead |= byte == 0xEF;
        }
        if control {
            return true;
        }
        has_lead_byte |= lead;
    }
    has_lead_byte // U+FFFE and U+FFFF are EF BF BE and EF BF BF
        && html
            .as_bytes()
            .windows(3)
            .any(|window| matches!(window, [0xEF, 0xBF, 0xBE | 0xBF]))
}

/// Whether `text` holds U+000B, U+000C or U+001C to U+001F: the characters lxml refuses to store
/// that `remove_control_characters` keeps, as whitespace, and that a decoded reference can give.
pub(crate) fn has_unwritable_space(text: &str) -> bool {
    // no early exit and no `match`, so the loop vectorizes: a hit is rare
    text.as_bytes().iter().fold(false, |found, &byte| {
        found | (byte == 0x0b) | (byte == 0x0c) | (byte.wrapping_sub(0x1c) < 4)
    })
}

/// Removes `INVALID_XML_CHARS` from the text and tail of `root` and of every element under it, as
/// `load_html` does for a string. The caller copies the tree first, at each call site. The Rust
/// tree has no comment or processing-instruction nodes, so there is nothing to strip for upstream's
/// `strip_tags(Comment, ProcessingInstruction)`. Checks `call` about every `CHECK_INTERVAL`
/// elements. Returns the bytes of text, tails and attribute values left in the subtree, the input
/// length of the budget a conversion pass gets (D-38).
// upstream: utils.py::copy_clean_tree
pub(crate) fn clean_copied_tree(
    tree: &mut Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<usize, ExtractError> {
    let invalid = INVALID_XML_CHARS.as_ref();
    let mut node = root;
    let mut visited = 0usize;
    let mut bytes = 0usize;
    loop {
        if visited.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        visited += 1;
        let data = tree.node_mut(node);
        for slot in [&mut data.text, &mut data.tail] {
            if let Some(invalid) = invalid
                && let Some(text) = slot.as_deref()
                && has_invalid_xml_char(text)
            {
                let cleaned = invalid.replace_all(text, "");
                *slot = Some(cleaned.as_ref().into());
            }
            bytes = bytes.saturating_add(slot.as_deref().map_or(0, str::len));
        }
        for (_, value) in &data.attrs {
            bytes = bytes.saturating_add(value.len());
        }
        node = match tree.first_child(node) {
            Some(child) => child,
            None => {
                // Next element in document order, never leaving the subtree of `root`.
                let mut up = node;
                loop {
                    if up == root {
                        return Ok(bytes);
                    }
                    if let Some(next) = tree.node(up).next_sibling() {
                        break next;
                    }
                    match tree.node(up).parent() {
                        Some(parent) => up = parent,
                        None => return Ok(bytes),
                    }
                }
            }
        };
    }
}

/// Deletes the numeric references `INVALID_XML_CHARREFS` matches, the closing semicolon included:
/// libxml2 decodes them to the characters `INVALID_XML_CHARS` strips and lxml then refuses to store
/// them. Written by hand because the `regex` crate has no lookaround.
// upstream: utils.py::INVALID_XML_CHARREFS
fn strip_invalid_xml_charrefs(html: &str) -> Cow<'_, str> {
    let mut stripped: Option<String> = None;
    let mut copied = 0;
    // A char pattern uses std's memchr scan; a `&str` pattern runs the slower two-way searcher.
    for (start, _) in html.match_indices('&') {
        if html.as_bytes().get(start + 1) != Some(&b'#') {
            continue;
        }
        let Some(len) = html
            .as_bytes()
            .get(start + 2..)
            .and_then(invalid_charref_len)
        else {
            continue;
        };
        let kept = html.get(copied..start).unwrap_or_default();
        stripped
            .get_or_insert_with(|| String::with_capacity(html.len()))
            .push_str(kept);
        copied = start + 2 + len;
    }
    match stripped {
        Some(mut out) => {
            out.push_str(html.get(copied..).unwrap_or_default());
            Cow::Owned(out)
        }
        None => Cow::Borrowed(html),
    }
}

/// The length behind `&#` of an XML-illegal numeric reference, or `None`. The digit run is taken
/// whole (the regex's lookahead forbids a following digit) and judged without its leading zeros.
fn invalid_charref_len(after: &[u8]) -> Option<usize> {
    let hex = matches!(after.first(), Some(b'x' | b'X'));
    let prefix = usize::from(hex);
    let body = after.get(prefix..)?;
    let run = body
        .iter()
        .take_while(|byte| {
            if hex {
                byte.is_ascii_hexdigit()
            } else {
                byte.is_ascii_digit()
            }
        })
        .count();
    let digits = body.get(..run)?;
    let zeros = digits.iter().take_while(|&&byte| byte == b'0').count();
    let value = match digits.get(zeros..)? {
        [] if run > 0 => b"0".as_slice(),
        trimmed => trimmed,
    };
    let illegal = if hex {
        match value {
            [byte] => matches!(
                byte,
                b'0'..=b'8' | b'b' | b'B' | b'c' | b'C' | b'e' | b'E' | b'f' | b'F'
            ),
            [b'1', digit] => digit.is_ascii_hexdigit(),
            [
                b'f' | b'F',
                b'f' | b'F',
                b'f' | b'F',
                b'e' | b'E' | b'f' | b'F',
            ] => true,
            _ => false,
        }
    } else {
        match value {
            [byte] => matches!(byte, b'0'..=b'8'),
            [b'1', b'1' | b'2' | b'4'..=b'9'] | [b'2', b'0'..=b'9'] | [b'3', b'0' | b'1'] => true,
            _ => value == b"65534" || value == b"65535",
        }
    };
    if !illegal {
        return None;
    }
    let end = prefix + run;
    Some(end + usize::from(after.get(end) == Some(&b';')))
}

/// Strips XML-illegal characters and numeric references to them, a doctype libxml2 mishandles and
/// a self-closing `<html/>`.
// upstream: utils.py::repair_faulty_html
pub fn repair_faulty_html<'a>(html: &'a str, beginning: &str) -> Cow<'a, str> {
    // The pre-scan only gates the regex: it matches exactly when `replace_all` would change `html`.
    let mut html = match INVALID_XML_CHARS.as_ref() {
        Some(invalid) if has_invalid_xml_char(html) => invalid.replace_all(html, ""),
        _ => Cow::Borrowed(html),
    };
    let stripped = match strip_invalid_xml_charrefs(&html) {
        Cow::Owned(stripped) => Some(stripped),
        Cow::Borrowed(_) => None,
    };
    if let Some(stripped) = stripped {
        html = Cow::Owned(stripped);
    }
    // libxml2/LXML issue: https://bugs.launchpad.net/lxml/+bug/1955915
    if beginning.contains("doctype") {
        let split = html.split_once('\n');
        let (first_line, rest) = split.unwrap_or((&html, ""));
        let first_line = match DOCTYPE_TAG.as_ref() {
            Some(doctype) => doctype.replace(first_line, ""),
            None => Cow::Borrowed(first_line),
        };
        // With a newline found and the first line unchanged, `first_line + "\n" + rest` is `html`.
        if split.is_none() || matches!(first_line, Cow::Owned(_)) {
            html = Cow::Owned(format!("{first_line}\n{rest}"));
        }
    }
    // Self-closing <html/> in the first lines.
    let self_closing = leading_lines(&html, 4096, 4)
        .iter()
        .any(|line| line.contains("<html") && line.ends_with("/>"));
    if self_closing && let Some(faulty) = FAULTY_HTML.as_ref() {
        html = Cow::Owned(faulty.replacen(&html, 1, "${1}>").into_owned());
    }
    html
}

/// The first `max_lines` lines of the first `max_chars` characters of `text`, split as Python's
/// `str.splitlines` does (the other separators it knows are control characters, stripped above).
fn leading_lines(text: &str, max_chars: usize, max_lines: usize) -> Vec<&str> {
    let end = text
        .char_indices()
        .nth(max_chars)
        .map_or(text.len(), |(at, _)| at);
    let prefix = text.get(..end).unwrap_or(text);
    let mut lines = Vec::new();
    let mut start = 0;
    let mut chars = prefix.char_indices().peekable();
    while let Some((at, ch)) = chars.next() {
        if !matches!(ch, '\n' | '\r' | '\u{85}' | '\u{2028}' | '\u{2029}') {
            continue;
        }
        lines.push(prefix.get(start..at).unwrap_or_default());
        start = at.saturating_add(ch.len_utf8());
        if ch == '\r' && chars.next_if(|&(_, next)| next == '\n').is_some() {
            start = start.saturating_add(1);
        }
        if lines.len() == max_lines {
            return lines;
        }
    }
    if start < prefix.len() {
        lines.push(prefix.get(start..).unwrap_or_default());
    }
    lines.truncate(max_lines);
    lines
}

/// Elements that belong in `head`: metadata content and the containers a parser may leave there.
const HEAD_CONTENT_TAGS: [&str; 8] = [
    "base", "link", "meta", "noscript", "script", "style", "template", "title",
];

/// Moves the element children of `head` that are not head content to the front of `body`, in
/// document order with their subtrees and tails; creates `body` when absent. libxml2 keeps an
/// implied head open across HTML5 sectioning elements, and `tree_cleaning` deletes `head` whole.
/// The text libxml2 made the body's leading text followed those elements in the source, so it goes
/// after them. Checks `call` about every `CHECK_INTERVAL` head children gathered and about every
/// `CHECK_INTERVAL` moved, and not at all on a head of fewer children when nothing moves.
// upstream: utils.py::_relocate_head_content
fn relocate_head_content(tree: &mut Tree, call: &Call<'_>) -> Result<(), ExtractError> {
    let root = tree.root();
    let child_named = |tree: &Tree, name: &str| {
        tree.children(root)
            .find(|&child| &*tree.node(child).name == name)
    };
    let Some(head) = child_named(tree, "head") else {
        return Ok(());
    };
    let mut moved = Vec::new();
    for (index, child) in tree.children(head).enumerate() {
        if index > 0 && index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if !HEAD_CONTENT_TAGS.contains(&&*tree.node(child).name) {
            moved.push(child);
        }
    }
    let Some(&last) = moved.last() else {
        return Ok(());
    };
    let body = child_named(tree, "body").unwrap_or_else(|| {
        let body = tree.new_element("body");
        tree.append(root, body);
        body
    });
    if let Some(text) = tree
        .node_mut(body)
        .text
        .take()
        .filter(|text| !text.is_empty())
    {
        let tail = &mut tree.node_mut(last).tail;
        match tail {
            Some(tail) => tail.push_str(&text),
            None => *tail = Some(text),
        }
    }
    let first_in_body = tree.first_child(body);
    for (index, child) in moved.into_iter().enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        match first_in_body {
            Some(first) => tree.add_previous(first, child),
            None => tree.append(body, child),
        }
    }
    Ok(())
}

/// Decodes, repairs and parses `input`; rejects with `Rejection::EmptyTree` what upstream
/// returns `None` for, and byte input with a binary magic prefix (below). `max_size` caps the
/// decompression of byte input: gzip or zstd output past it is rejected with
/// `Rejection::InputTooLarge(InputLimit::MaxFileSize)` (D-29), where upstream parses the raw bytes
/// instead. A decoded string is never cut.
///
/// Expects a full document: a single-block fragment without `html` near its start is rejected,
/// as upstream does. Input over `limits.max_input_bytes` is rejected first with
/// `Rejection::InputTooLarge(InputLimit::MaxInputBytes)`; byte input that starts with the magic
/// number of a binary file (zip, PDF, image, undecompressed gzip or zstd) and has no `html` near
/// its start gives `EmptyTree` without being decoded or parsed, even when upstream would parse it
/// (D-12).
// upstream: utils.py::load_html
pub fn load_html(
    input: HtmlInput<'_>,
    max_size: usize,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<Tree, ExtractError> {
    load_html_counted(input, max_size, limits, call).map(|(tree, _)| tree)
}

/// `load_html` and the length in bytes of the decoded string the parser reads, the input length of
/// the budget a conversion pass gets (D-38). Serves `bare_extraction`; it matches no single
/// upstream function.
pub(crate) fn load_html_counted(
    input: HtmlInput<'_>,
    max_size: usize,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<(Tree, usize), ExtractError> {
    // deviation: D-11
    let input_len = match input {
        HtmlInput::Bytes(bytes) => bytes.len(),
        HtmlInput::Str(text) => text.len(),
    };
    if limits.max_input_bytes.is_some_and(|max| input_len > max) {
        return Err(ExtractError::Rejected(Rejection::InputTooLarge(
            InputLimit::MaxInputBytes,
        )));
    }
    let html = match input {
        HtmlInput::Bytes(bytes) => {
            // deviation: D-29 (upstream parses the raw bytes of oversized gzip or zstd)
            let bytes = decompress(bytes, max_size, call).map_err(|stop| match stop {
                Stop::Oversized => {
                    ExtractError::Rejected(Rejection::InputTooLarge(InputLimit::MaxFileSize))
                }
                Stop::Call(error) => error,
            })?;
            if is_binary(&bytes) {
                return Err(ExtractError::Rejected(Rejection::EmptyTree));
            }
            decode_bytes(bytes, &mut || call.check())?
        }
        HtmlInput::Str(text) => Cow::Borrowed(text),
    };
    let beginning = pystr::lower(&html.chars().take(50).collect::<String>());
    let check_flag = is_dubious_html(&beginning);
    call.check()?;
    let html = repair_faulty_html(&html, &beginning);
    // lxml cannot parse an empty document and upstream keeps `None`.
    if html.trim().is_empty() {
        return Err(ExtractError::Rejected(Rejection::EmptyTree));
    }
    // One parse of the decoded string covers upstream's string pass and its bytes retry
    // (`fromstring_bytes`): the parser has no encoding declaration to refuse, so both give this tree.
    let decoded_len = html.len();
    let mut tree = parse_document(&html, limits, call)?;
    if check_flag && tree.children(tree.root()).count() < 2 {
        return Err(ExtractError::Rejected(Rejection::EmptyTree));
    }
    relocate_head_content(&mut tree, call)?;
    Ok((tree, decoded_len))
}

mod text;

#[cfg(test)]
pub(crate) use text::safe_relative_url;
pub use text::{
    FORMATTING_PROTECTED, LINK_FARM_RATIO, SPACING_PROTECTED, as_list, check_html_lang, image_src,
    language_filter, line_processing, normalize_unicode, remove_control_characters,
    return_printables_and_spaces, sanitize, sanitize_tree, text_chars_test, textfilter, trim,
};
pub(crate) use text::{document_base_url, language_code, trim_owned};

#[cfg(test)]
mod tests;
