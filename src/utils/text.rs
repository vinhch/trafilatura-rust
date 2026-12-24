//! The text helpers of upstream `utils.py`: trimming, line processing, image checks and Unicode normalization.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use crate::cancel::{CHECK_INTERVAL, Call};
use crate::courlan::fix_relative_urls;
use crate::dom::{NodeId, Tree};
use crate::error::{ExtractError, Rejection};
use crate::pyjson::{Json, JsonRef, Kind};
use crate::pystr::{self, PY_SPACE_CLASS, PY_WORD_CLASS, ignore_case_i};
use crate::pyunicodedata::normalize_nfc;
use crate::pyurl::urlsplit;
use crate::settings::Document;

use super::compile;

/// Tags whose text keeps its formatting spaces when it is sanitized.
// upstream: utils.py::FORMATTING_PROTECTED
pub const FORMATTING_PROTECTED: &[&str] =
    &["cell", "head", "hi", "item", "p", "quote", "ref", "td"];

/// Tags whose text keeps all its spacing when it is sanitized.
// upstream: utils.py::SPACING_PROTECTED
pub const SPACING_PROTECTED: &[&str] = &["code", "pre"];

/// Link text above this fraction of the total text makes a link farm.
// upstream: utils.py::LINK_FARM_RATIO
pub const LINK_FARM_RATIO: f64 = 0.9;

/// The meta attribute (name, value) pairs that state a page's language; upstream keeps them as the
/// XPath predicates `http-equiv="content-language"` and `property="og:locale"`.
/// <https://developer.mozilla.org/en-US/docs/Web/HTTP/Headers/Content-Language>
// upstream: utils.py::TARGET_LANG_ATTRS
pub const TARGET_LANG_ATTRS: [(&str, &str); 2] = [
    ("http-equiv", "content-language"),
    ("property", "og:locale"),
];

/// Splits a language attribute into its two-letter codes.
// upstream: utils.py::RE_HTML_LANG
pub(super) static RE_HTML_LANG: LazyLock<Option<Regex>> = LazyLock::new(|| compile(r"([a-z]{2})"));

/// Matches an image file name: a non-space run, a dot, an image extension, then a non-word
/// character or the end. `[^\s]` and `\b` take Python's `\s` and `\w`, which Rust's differ from.
// upstream: utils.py::IMAGE_EXTENSION
pub(super) static IMAGE_EXTENSION: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let extension = ignore_case_i("avif|bmp|gif|hei[cf]|jpe?g|png|webp");
    // `(\b|$)` after an extension (it ends in a word character) is "not followed by a word character".
    compile(&format!(
        r"(?i)(?-i:[^{PY_SPACE_CLASS}])+\.(?:{extension})(?:(?-i:[^{PY_WORD_CLASS}])|\z)"
    ))
});

/// Matches a line that is only a social media or share label; applied with `re.match`, so anchored
/// at the start. `\W` is Python's, outside `(?i)` where Python's categories ignore case.
// upstream: utils.py::RE_FILTER
pub(super) static RE_FILTER: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let words = ignore_case_i(
        "Drucken|E-?Mail|Facebook|Flipboard|Google|Instagram|\
         Linkedin|Mail|PDF|Pinterest|Pocket|Print|QQ|Reddit|Twitter|\
         WeChat|WeiBo|Whatsapp|Xing|Mehr zum Thema:?|More on this.{0,8}$",
    );
    compile(&format!(r"(?i)\A(?-i:[^{PY_WORD_CLASS}])*(?:{words})$"))
});

/// Characters before which a newline is kept by `LINES_TRIMMING`.
///
/// Upstream's class is `[p{P}>]`: Python `re` has no `\p{P}`, so it holds the literal characters
/// `p`, `{`, `P`, `}` and `>`, not punctuation. Ported as it behaves.
// upstream: utils.py::LINES_TRIMMING
const LINES_TRIMMING_KEEPS_NEWLINE_AFTER: [char; 5] = ['p', '{', 'P', '}', '>'];

/// Longest image source, in characters, that is looked at.
const MAX_IMAGE_SRC_LEN: usize = 8192;

/// Zero-width non-joiner and joiner: needed for Persian, Urdu and Indic spelling and emoji
/// sequences, although `str.isprintable()` rejects them.
// upstream: utils.py::ZERO_WIDTH_JOINERS
pub const ZERO_WIDTH_JOINERS: [char; 2] = ['\u{200c}', '\u{200d}'];

/// The character if it is printable, a space or a zero-width joiner, else nothing.
// upstream: utils.py::return_printables_and_spaces
pub fn return_printables_and_spaces(c: char) -> Option<char> {
    (pystr::is_printable(c) || pystr::is_space(c) || ZERO_WIDTH_JOINERS.contains(&c)).then_some(c)
}

/// Whether `string` holds a joiner and nothing else that is not a space: upstream's `line_processing` and
/// `text_chars_test` drop the joiners and then test the rest for emptiness or whitespace.
fn is_only_joiners_and_space(string: &str) -> bool {
    // The `all` check goes first: ordinary text fails at its first letter instead of paying a full scan.
    string
        .chars()
        .all(|c| ZERO_WIDTH_JOINERS.contains(&c) || pystr::is_space(c))
        && string.contains(ZERO_WIDTH_JOINERS)
}

/// Drops non-printable and XML-invalid characters; borrows when there is none.
// A change to what this drops also goes to `baseline::html2txt_len`, which filters per character.
// upstream: utils.py::remove_control_characters
pub fn remove_control_characters(string: &str) -> Cow<'_, str> {
    // in case most strings are already clean
    if pystr::is_all_printable(string) {
        return Cow::Borrowed(string);
    }
    Cow::Owned(
        string
            .chars()
            .filter_map(return_printables_and_spaces)
            .collect(),
    )
}

/// `LINES_TRIMMING.sub(" ", text)`: each newline not preceded by a character of
/// `LINES_TRIMMING_KEEPS_NEWLINE_AFTER` becomes a space.
fn trim_lines(text: &str) -> String {
    let mut previous = None;
    text.chars()
        .map(|c| {
            let keep = c != '\n'
                || previous
                    .is_some_and(|before| LINES_TRIMMING_KEEPS_NEWLINE_AFTER.contains(&before));
            previous = Some(c);
            if keep { c } else { ' ' }
        })
        .collect()
}

/// Removes the unnecessary spaces within a text: every run of whitespace becomes one space.
/// Borrows the input when it is already trimmed and single-spaced.
// upstream: utils.py::trim
pub fn trim(string: &str) -> Cow<'_, str> {
    // starts as if after a space, so a leading space is a space run
    let mut previous_space = true;
    let mut is_normalized = true;
    for c in string.chars() {
        let space = pystr::is_space(c);
        if space && (previous_space || c != ' ') {
            is_normalized = false;
            break;
        }
        previous_space = space;
    }
    // a non-empty text ending in a space is not trimmed
    if is_normalized && (string.is_empty() || !previous_space) {
        return Cow::Borrowed(string);
    }
    // The result is never longer than the input, so one allocation covers it.
    let mut trimmed = String::with_capacity(string.len());
    for (index, part) in pystr::split_whitespace(string).enumerate() {
        if index > 0 {
            trimmed.push(' ');
        }
        trimmed.push_str(part);
    }
    Cow::Owned(trimmed)
}

/// `trim` of an owned text: keeps its allocation when the text is already normalized.
pub(crate) fn trim_owned(string: String) -> String {
    let trimmed = match trim(&string) {
        Cow::Owned(trimmed) => Some(trimmed),
        Cow::Borrowed(_) => None,
    };
    trimmed.unwrap_or(string)
}

/// Removes HTML space entities, then incompatible Unicode and invalid XML characters, on line level;
/// `None` for a line that is only space.
// upstream: utils.py::line_processing
pub fn line_processing(line: &str, preserve_space: bool, trailing_space: bool) -> Option<String> {
    // spacing HTML entities: https://www.w3.org/MarkUp/html-spec/html-spec_13.html
    // every needle starts with `&`, so a line without one is unchanged by the replacements
    let replaced = if line.contains('&') {
        Cow::Owned(
            line.replace("&#13;", "\r")
                .replace("&#10;", "\n")
                .replace("&nbsp;", "\u{a0}"),
        )
    } else {
        Cow::Borrowed(line)
    };
    let cleaned = remove_control_characters(&replaced);
    if preserve_space {
        // text made only of joiners is invisible: drop it as well
        return (!is_only_joiners_and_space(&cleaned)).then(|| cleaned.into_owned());
    }
    // remove newlines that are not related to punctuation or markup
    let new_line = trim_owned(trim_lines(&cleaned));
    // prune empty lines
    if new_line.chars().all(pystr::is_space) || is_only_joiners_and_space(&new_line) {
        return None;
    }
    if !trailing_space {
        return Some(new_line);
    }
    let space_before = if line.chars().next().is_some_and(pystr::is_space) {
        " "
    } else {
        ""
    };
    let space_after = if line.chars().next_back().is_some_and(pystr::is_space) {
        " "
    } else {
        ""
    };
    Some(format!("{space_before}{new_line}{space_after}"))
}

/// Converts text and discards incompatible and invalid characters; with `trailing_space` the text is
/// one line and `None` when it is only space.
// upstream: utils.py::sanitize
pub fn sanitize(text: &str, preserve_space: bool, trailing_space: bool) -> Option<String> {
    // consider all text as a single line
    if trailing_space {
        return line_processing(text, preserve_space, true);
    }
    // process line by line
    let mut sanitized = String::with_capacity(text.len());
    let kept_lines = pystr::splitlines(text)
        .filter_map(|line| line_processing(line, preserve_space, false))
        .filter(|line| !line.is_empty());
    for (index, line) in kept_lines.enumerate() {
        if index > 0 {
            sanitized.push('\n');
        }
        // removing U+2424 per line, after the empty-line filter, equals upstream's removal over the
        // joined text, because the separator is not U+2424
        sanitized.extend(line.chars().filter(|&c| c != '\u{2424}'));
    }
    Some(sanitized)
}

/// Trims spaces, removes control characters and drops attributes whose name has a colon, for `root`
/// and everything below it.
///
/// The walk collects the nodes first: it changes text, tail and attributes, never the structure.
// upstream: utils.py::sanitize_tree
pub fn sanitize_tree(tree: &mut Tree, root: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    let nodes: Vec<NodeId> = tree.iter(root, &[]).collect();
    for (index, elem) in nodes.into_iter().enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        let node = tree.node(elem);
        let parent_tag = node.parent().map_or("", |parent| tree.tag(parent));
        let tag = tree.tag(elem);
        // preserve space if the element or its parent is a specific tag
        let preserve_space =
            SPACING_PROTECTED.contains(&tag) || SPACING_PROTECTED.contains(&parent_tag);
        let trailing_space = FORMATTING_PROTECTED.contains(&tag)
            || FORMATTING_PROTECTED.contains(&parent_tag)
            || preserve_space;

        let node = tree.node_mut(elem);
        // A colon is reserved for namespaces in XML; the attribute stays only when its prefix is
        // declared and its value is not empty.
        // shortcut: no tree declares a namespace (lxml's `Element("TEI", xmlns=...)` has an empty
        // `nsmap`, and parsed pages declare none), so every attribute with a colon goes; revisit
        // when a namespace is declared.
        let mut kept = std::mem::take(&mut node.attrs).into_vec();
        kept.retain(|(name, _)| !name.contains(':'));
        node.attrs = kept.into_boxed_slice();
        let text = node
            .text
            .as_deref()
            .filter(|text| !text.is_empty())
            .map(|text| sanitize(text, preserve_space, trailing_space));
        if let Some(text) = text {
            node.text = text.map(Into::into);
        }
        let tail = node
            .tail
            .as_deref()
            .filter(|tail| !tail.is_empty())
            .map(|tail| sanitize(tail, preserve_space, trailing_space));
        if let Some(tail) = tail {
            node.tail = tail.map(Into::into);
        }
    }
    Ok(())
}

/// File-name prefixes of the 1x1 images that pages use before lazy loading.
// upstream: utils.py::PLACEHOLDER_IMAGES
const PLACEHOLDER_IMAGES: [&str; 7] = [
    "blank",
    "dummy",
    "spacer",
    "placeholder",
    "pixel",
    "1x1",
    "transparent",
];

/// Whether the file name of `src`, without query and directories, starts with a placeholder name.
fn is_placeholder_file(src: &str) -> bool {
    let path = src.split('?').next().unwrap_or(src);
    let name = path.rsplit('/').next().unwrap_or(path);
    PLACEHOLDER_IMAGES.iter().any(|prefix| {
        name.chars()
            .flat_map(char::to_lowercase)
            .take(prefix.len())
            .eq(prefix.chars())
    })
}

/// The source of an image element: the lazy-loading attributes and `src`, the first `data-src*`
/// attribute that points to an image file, then the first image URL of a srcset attribute. A
/// placeholder `src` is used only when nothing else is found.
// upstream: utils.py::image_src
pub fn image_src(tree: &Tree, element: NodeId) -> Option<&str> {
    let mut placeholder = None;
    for attr in ["data-src", "data-lazy-src", "data-original", "src"] {
        let src = pystr::strip(tree.get(element, attr).unwrap_or(""));
        if !is_image_file(Some(src)) {
            continue;
        }
        if attr == "src" && is_placeholder_file(src) {
            placeholder = Some(src);
            continue;
        }
        return Some(src);
    }
    let attrs = &tree.node(element).attrs;
    let data_srcs = attrs
        .iter()
        .filter(|(name, _)| name.starts_with("data-src") && !name.contains("srcset"))
        .map(|(_, value)| &**value);
    let variants = attrs
        .iter()
        .filter(|(name, _)| {
            name.contains("srcset") && &**name != "data-srcset" && &**name != "srcset"
        })
        .map(|(_, value)| &**value);
    // Candidates are whitespace-separated because a CDN URL can contain commas.
    let srcsets = ["data-srcset", "srcset"]
        .into_iter()
        .filter_map(|name| tree.get(element, name))
        .chain(variants)
        .flat_map(pystr::split_whitespace)
        .map(|url| url.trim_end_matches(','));
    data_srcs
        .chain(srcsets)
        .find(|candidate| is_image_file(Some(candidate)))
        .or(placeholder)
}

/// Whether the string ends in a valid image extension, up to a length threshold.
// upstream: utils.py::is_image_file
pub fn is_image_file(image_src: Option<&str>) -> bool {
    let Some(image_src) = image_src else {
        return false;
    };
    if image_src.chars().nth(MAX_IMAGE_SRC_LEN).is_some() {
        return false;
    }
    IMAGE_EXTENSION
        .as_ref()
        .is_some_and(|extension| extension.is_match(image_src))
}

/// Whether `target` is one of the pieces `re.split(r"([a-z]{2})", value.lower())` returns: the
/// two-letter codes and what lies between them.
fn lang_attr_matches(value: &str, target: &str) -> bool {
    let value = pystr::lower(value);
    let Some(codes) = RE_HTML_LANG.as_ref() else {
        return false;
    };
    let mut piece_start = 0;
    for code in codes.find_iter(&value) {
        if code.as_str() == target || value.get(piece_start..code.start()) == Some(target) {
            return true;
        }
        piece_start = code.end();
    }
    value.get(piece_start..) == Some(target)
}

/// The first two-letter ISO 639-1 code in a declared language such as `en-US`, `fr_FR` or `de, en`;
/// `None` for `utf-8` or `eng`.
// upstream: utils.py::language_code
pub(crate) fn language_code(value: &str) -> Option<String> {
    // `re.split(r"[\s,;]+", value)`: the empty parts it can give never pass the length test
    value
        .split(|c: char| pystr::is_space(c) || c == ',' || c == ';')
        .find_map(|part| {
            let primary = part.split(['-', '_']).next().unwrap_or_default();
            let code = pystr::lower(primary);
            (code.len() == 2 && code.bytes().all(|b| b.is_ascii_alphabetic())).then_some(code)
        })
}

/// Checks the meta elements for language information, and the `html` element's `lang` when
/// `strict`; the pages that state nothing pass.
// upstream: utils.py::check_html_lang
pub fn check_html_lang(tree: &Tree, root: NodeId, target_language: &str, strict: bool) -> bool {
    for (attr, value) in TARGET_LANG_ATTRS {
        // `.//meta[@attr="value"][@content]`
        let contents: Vec<&str> = tree
            .iterdescendants(root, &["meta"])
            .filter(|&meta| tree.get(meta, attr) == Some(value))
            .filter_map(|meta| tree.get(meta, "content"))
            .collect();
        if !contents.is_empty() {
            return contents
                .iter()
                .any(|content| lang_attr_matches(content, target_language));
        }
    }
    // HTML lang attribute: sometimes a wrong indication
    if strict {
        // `//html[@lang]` starts at the document root: every document-level element under the first one
        let top = tree.iterancestors(root, &[]).last().unwrap_or(root);
        let starts = if tree.document_roots.first() == Some(&top) {
            tree.document_roots.as_slice()
        } else {
            std::slice::from_ref(&top)
        };
        let langs: Vec<&str> = starts
            .iter()
            .flat_map(|&start| tree.iter(start, &["html"]))
            .filter_map(|html| tree.get(html, "lang"))
            .collect();
        if !langs.is_empty() {
            return langs
                .iter()
                .any(|lang| lang_attr_matches(lang, target_language));
        }
    }
    true
}

/// Runs the language classifier on the text or the comments, whichever is longer.
// upstream: utils.py::language_classifier
// todo(OI-4): language
pub fn language_classifier(_temp_text: &str, _temp_comments: &str) -> Option<String> {
    None
}

/// Whether the text is in another language than the target. A detected language replaces
/// `document.language`; without one the markup value stays.
// upstream: utils.py::language_filter
// todo(OI-4): language
pub fn language_filter(
    temp_text: &str,
    temp_comments: &str,
    target_language: Option<&str>,
    document: &mut Document,
) -> bool {
    let Some(target) = target_language else {
        return false;
    };
    let detected = language_classifier(temp_text, temp_comments);
    if detected.is_some() {
        document.language.clone_from(&detected);
    }
    // todo(OI-4): skip the filter when the detector cannot output the target (detectable_languages)
    detected.is_some_and(|lang| lang != target)
}

/// Whether the element's text, or its tail when it has no text, is empty, space only or a social
/// media label that is not content.
// upstream: utils.py::textfilter
pub fn textfilter(tree: &Tree, element: NodeId) -> bool {
    let node = tree.node(element);
    let testtext = if node.text.is_none() {
        node.tail.as_deref()
    } else {
        node.text.as_deref()
    };
    let Some(testtext) = testtext else {
        return true;
    };
    testtext.is_empty()
        || pystr::is_all_space(testtext)
        || pystr::splitlines(testtext).any(|line| {
            RE_FILTER
                .as_ref()
                .is_some_and(|filter| filter.is_match(line))
        })
}

/// Whether the string is not empty and not only spaces, control characters and zero-width joiners.
// upstream: utils.py::text_chars_test
pub fn text_chars_test(string: Option<&str>) -> bool {
    string.is_some_and(|string| {
        !string.is_empty() && !pystr::is_all_space(string) && !is_only_joiners_and_space(string)
    })
}

/// `url` resolved against `baseurl`, an empty string where either is malformed.
// upstream: utils.py::safe_relative_url
pub fn safe_relative_url(baseurl: &str, url: &str) -> String {
    fix_relative_urls(baseurl, url).unwrap_or_default()
}

/// The URL that links and images resolve against: the first `base` element with an `href`, joined
/// with the page URL (the stripped `href` alone without one), when the result is an http or https
/// URL with a host; else the page URL. An `href` that `urlsplit` rejects, which only happens
/// without a page URL, fails with `Rejection::InvalidValue` where upstream's `urlsplit` raises
/// `ValueError`. Checks `call` about every `CHECK_INTERVAL` nodes.
// upstream: utils.py::document_base_url
pub(crate) fn document_base_url(
    tree: &Tree,
    root: NodeId,
    url: Option<&str>,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    for (index, elem) in tree.iter(root, &[]).enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        if tree.tag(elem) != "base" {
            continue;
        }
        let Some(href) = tree.get(elem, "href") else {
            continue;
        };
        let href = pystr::strip(href);
        let base = match url.filter(|url| !url.is_empty()) {
            Some(url) => safe_relative_url(url, href),
            None => href.to_owned(),
        };
        let parts =
            urlsplit(&base, "").map_err(|_| ExtractError::Rejected(Rejection::InvalidValue))?;
        let usable = matches!(parts.scheme.as_str(), "http" | "https") && !parts.netloc.is_empty();
        return Ok(if usable {
            Some(base)
        } else {
            url.map(str::to_owned)
        });
    }
    Ok(url.map(str::to_owned))
}

/// The elements of a JSON value as a list: none for an absent value or `null`, a list's own items,
/// otherwise the value alone.
// upstream: utils.py::as_list
pub fn as_list(json: &Json, value: Option<JsonRef>) -> Vec<JsonRef> {
    match value {
        Some(r) if json.kind(r) == Kind::List => json.items(r).collect(),
        Some(r) if json.kind(r) != Kind::Null => vec![r],
        _ => Vec::new(),
    }
}

/// `s` in Unicode normal form NFC, the only form upstream passes; borrowed when already normalized.
// upstream: utils.py::normalize_unicode
pub fn normalize_unicode(s: &str) -> Cow<'_, str> {
    normalize_nfc(s)
}
