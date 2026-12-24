//! Metadata from JSON-LD, ported from upstream `json_metadata.py`.
//!
//! An upstream exception that `extract_metadata`'s `except Exception` catches is [`JsonFailure::Raised`]:
//! a nesting or integer limit of `json.loads`, the `RecursionError` of `is_schema_org_context` or of
//! `normalize_json_values` and the `ValueError` of `html.unescape`. The `Document` keeps what was set before it, as upstream's one object
//! does.
//!
//! Deviation D-19: where upstream stores a JSON number, an object or a list with no usable string in
//! the title, the title stays as it was.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{Captures, NoExpand, Regex};

use crate::cancel::Call;
use crate::error::{ExtractError, Rejection};
use crate::html_processing::tick;
use crate::pyhtml::unescape;
use crate::pyjson::{Invalid, Json, JsonRef, Kind, try_loads};
use crate::pystr::{self, compile_py};
use crate::settings::{Document, trim_value};
use crate::utils::{HTML_STRIP_TAGS, as_list, language_code, trim};

/// Schema types of an article, lowercase.
// upstream: json_metadata.py::JSON_ARTICLE_SCHEMA
pub const JSON_ARTICLE_SCHEMA: &[&str] = &[
    "advertisercontentarticle",
    "analysisnewsarticle",
    "article",
    "askpublicnewsarticle",
    "backgroundnewsarticle",
    "blogposting",
    "discussionforumposting",
    "medicalscholarlyarticle",
    "newsarticle",
    "opinionnewsarticle",
    "report",
    "reportagenewsarticle",
    "reviewnewsarticle",
    "satiricalarticle",
    "scholarlyarticle",
    "socialmediaposting",
    "liveblogposting",
    "techarticle",
];

/// Schema types that give the page type, lowercase.
// upstream: json_metadata.py::JSON_OGTYPE_SCHEMA
pub const JSON_OGTYPE_SCHEMA: &[&str] = &[
    "aboutpage",
    "checkoutpage",
    "collectionpage",
    "contactpage",
    "faqpage",
    "itempage",
    "medicalwebpage",
    "profilepage",
    "qapage",
    "realestatelisting",
    "searchresultspage",
    "webpage",
    "website",
    "article",
    "advertisercontentarticle",
    "newsarticle",
    "analysisnewsarticle",
    "askpublicnewsarticle",
    "backgroundnewsarticle",
    "opinionnewsarticle",
    "reportagenewsarticle",
    "reviewnewsarticle",
    "report",
    "satiricalarticle",
    "scholarlyarticle",
    "medicalscholarlyarticle",
    "socialmediaposting",
    "blogposting",
    "liveblogposting",
    "discussionforumposting",
    "techarticle",
    "blog",
    "jobposting",
];

/// Schema types that give the site name, lowercase.
// upstream: json_metadata.py::JSON_PUBLISHER_SCHEMA
pub const JSON_PUBLISHER_SCHEMA: &[&str] = &[
    "educationalorganization",
    "governmentorganization",
    "newsmediaorganization",
    "ngo",
    "organization",
    "researchorganization",
    "webpage",
    "website",
];

/// The union of the three sets above and `person`.
// upstream: json_metadata.py::JSON_SCHEMA_TYPES
pub const JSON_SCHEMA_TYPES: &[&[&str]] = &[
    JSON_ARTICLE_SCHEMA,
    JSON_OGTYPE_SCHEMA,
    JSON_PUBLISHER_SCHEMA,
    &["person"],
];

// The patterns are literals that compile (`patterns_compile` forces each one); `None` would make the
// step that uses it a no-op instead of a panic.
fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// Crude author search of a JSON-LD text that does not parse; `.` takes newlines as `re.DOTALL` does.
// upstream: json_metadata.py::JSON_AUTHOR_1
pub static JSON_AUTHOR_1: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile(
        r#"(?s)"author":[^}\[]+?"name?\\?": ?\\?"([^"\\]+)|"author"[^}\[]+?"names?".+?"([^"]+)"#,
    )
});

/// Second author search, for a `Person` node.
// upstream: json_metadata.py::JSON_AUTHOR_2
pub static JSON_AUTHOR_2: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r#"(?s)"[Pp]erson"[^}]+?"names?".+?"([^"]+)"#));

/// Image, organization and web page nodes, which hold names that are no author.
// upstream: json_metadata.py::JSON_AUTHOR_REMOVE
pub static JSON_AUTHOR_REMOVE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile_py(
        r#",?(?:"[@W@]+":?[:|,\[])?\{?"@type":"(?:[Ii]mageObject|[Oo]rganization|[Ww]eb[Pp]age)",[^}\[]+\}[\]|}]?"#,
    )
});

/// Publisher name of a JSON-LD text that does not parse.
// upstream: json_metadata.py::JSON_PUBLISHER
pub static JSON_PUBLISHER: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r#"(?s)"publisher":[^}]+?"name?\\?": ?\\?"([^"\\]+)"#));

/// The value of the first `@type` key: a string (group 1) or a bracketed list (group 2).
// upstream: json_metadata.py::JSON_TYPE
pub static JSON_TYPE: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(r#""@type"[@S@]*:[@S@]*(?:"([^"]*)"|\[([^\]]*)\])"#));

/// The first `articleSection` value: a string (group 1) or a bracketed list (group 2).
// upstream: json_metadata.py::JSON_CATEGORY
pub static JSON_CATEGORY: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(r#""articleSection"[@S@]*:[@S@]*(?:"([^"\\]+)|\[([^\]]*)\])"#));

/// A string without escapes inside a bracketed list.
// upstream: json_metadata.py::JSON_STRING
pub static JSON_STRING: LazyLock<Option<Regex>> = LazyLock::new(|| compile(r#""([^"\\]+)""#));

/// A `@context` string that is schema.org, with or without `www.`; applied with `re.match`, so
/// anchored at the start.
// upstream: json_metadata.py::JSON_SCHEMA_ORG
pub static JSON_SCHEMA_ORG: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r"(?i)\Ahttps?://(?:www\.)?schema\.org"));

/// The most Python frames `is_schema_org_context` may have entered above a node. Upstream spends one
/// frame per `@vocab` level and two per list level (the generator of `any()` and the call it makes), and
/// its `RecursionError` ends the walk here under `extract`: a chain of 496 lists still ends in a
/// string, one of 497 raises.
// deviation: D-10
const CONTEXT_MAX_FRAMES: usize = 992;

/// A `\uXXXX` escape left in a string.
// upstream: json_metadata.py::JSON_UNICODE_REPLACE
pub static JSON_UNICODE_REPLACE: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r"\\u([0-9a-fA-F]{4})"));

/// Title of an `Article` node in a text that does not parse.
// upstream: json_metadata.py::JSON_NAME
pub static JSON_NAME: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r#"(?s)"@type":"[Aa]rticle", ?"name": ?"([^"\\]+)"#));

/// Headline in a text that does not parse.
// upstream: json_metadata.py::JSON_HEADLINE
pub static JSON_HEADLINE: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r#"(?s)"headline": ?"([^"\\]+)"#));

/// Why a JSON-LD step stopped.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Raised;

/// How a step over JSON-LD ended without finishing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JsonFailure {
    /// Upstream raised an exception that `extract_metadata` catches.
    Raised,
    /// The call was cancelled or hit a limit; the caller's error, never an upstream exception.
    Stop(ExtractError),
}

impl From<Raised> for JsonFailure {
    fn from(_: Raised) -> Self {
        Self::Raised
    }
}

impl From<ExtractError> for JsonFailure {
    /// `InvalidValue` is the `ValueError` of `html.unescape`.
    fn from(error: ExtractError) -> Self {
        match error {
            ExtractError::Rejected(Rejection::InvalidValue) => Self::Raised,
            other => Self::Stop(other),
        }
    }
}

/// `text` with every match of `regex` replaced by `replacement` as it is, `text` itself when the pattern
/// did not compile.
fn sub_all<'a>(regex: &Option<Regex>, text: &'a str, replacement: &str) -> Cow<'a, str> {
    match regex {
        Some(regex) => regex.replace_all(text, NoExpand(replacement)),
        None => Cow::Borrowed(text),
    }
}

/// The first group of the first match of `regex` in `text`.
fn first_group<'a>(regex: &Option<Regex>, text: &'a str) -> Option<&'a str> {
    regex
        .as_ref()?
        .captures(text)?
        .get(1)
        .map(|group| group.as_str())
}

/// The quoted strings of `list`, the bracketed group of a match, as `JSON_STRING.findall(list)` gives
/// them. Checks `call` about every `CHECK_INTERVAL` strings.
fn quoted_strings<'a>(
    list: Option<regex::Match<'a>>,
    call: &Call<'_>,
) -> Result<Vec<&'a str>, ExtractError> {
    let (Some(list), Some(regex)) = (list, JSON_STRING.as_ref()) else {
        return Ok(Vec::new());
    };
    let mut visited = 0;
    let mut strings = Vec::new();
    for found in regex.captures_iter(list.as_str()) {
        tick(&mut visited, call)?;
        strings.extend(found.get(1).map(|string| string.as_str()));
    }
    Ok(strings)
}

fn is_schema_type(lowered: &str) -> bool {
    JSON_SCHEMA_TYPES.iter().any(|set| set.contains(&lowered))
}

/// Whether `candidate` is a better site name than the one `metadata` holds.
// upstream: json_metadata.py::is_plausible_sitename
pub fn is_plausible_sitename(
    metadata: &Document,
    candidate: Option<&str>,
    content_type: Option<&str>,
) -> bool {
    let Some(candidate) = candidate.filter(|candidate| !candidate.is_empty()) else {
        return false;
    };
    let sitename = metadata.sitename.as_deref().unwrap_or_default();
    if sitename.is_empty()
        || (sitename.chars().count() < candidate.chars().count() && content_type != Some("webpage"))
    {
        return true;
    }
    sitename.starts_with("http") && !candidate.starts_with("http")
}

/// The categories of an article: the non-empty strings of its `articleSection`, a value that is no list
/// counting as a list of one and `null` as an empty one.
fn categories_of(
    json: &Json,
    section: JsonRef,
    call: &Call<'_>,
) -> Result<Vec<String>, ExtractError> {
    let mut visited = 0;
    let mut categories = Vec::new();
    for item in as_list(json, Some(section)) {
        tick(&mut visited, call)?;
        if let Some(text) = json.as_str(item).filter(|text| !text.is_empty()) {
            categories.push(text.to_owned());
        }
    }
    Ok(categories)
}

/// The first string of the list `value` that `Document::clean_and_trim` leaves non-empty, as the raw
/// item: upstream stores the list and `clean_and_trim` keeps that string. An item whose cleaning fails
/// is returned at once, so the same call fails later as upstream's clean-up does on any item.
fn first_usable_item<'a>(
    json: &'a Json,
    value: JsonRef,
    call: &Call<'_>,
) -> Result<Option<&'a str>, ExtractError> {
    let mut visited = 0;
    let mut first = None;
    for item in json.items(value) {
        tick(&mut visited, call)?;
        let Some(text) = json.as_str(item) else {
            continue;
        };
        match trim_value(text, true) {
            Ok(Some(_)) => {
                first.get_or_insert(text);
            }
            Ok(None) => {}
            Err(_) => return Ok(Some(text)),
        }
    }
    Ok(first)
}

/// Finds and extracts the selected metadata from the JSON parts in `parent`.
// upstream: json_metadata.py::process_parent
pub fn process_parent(
    json: &Json,
    parent: &[JsonRef],
    metadata: &mut Document,
    call: &Call<'_>,
) -> Result<(), JsonFailure> {
    let mut visited = 0;
    for &content in parent {
        tick(&mut visited, call)?;
        // a part that is no object is skipped, the others are kept
        if json.kind(content) != Kind::Object {
            continue;
        }
        // publisher may be a bare string, not a dict
        if let Some(publisher) = json
            .get(content, "publisher")
            .filter(|&publisher| json.kind(publisher) == Kind::Object)
        {
            let name = json
                .get(publisher, "name")
                .and_then(|name| json.as_str(name));
            if is_plausible_sitename(metadata, name, None) {
                metadata.sitename = name.map(str::to_owned);
            }
        }

        // the language declared in the markup comes first
        if metadata.language.as_deref().is_none_or(str::is_empty) {
            metadata.language = json
                .get(content, "inLanguage")
                .and_then(|value| json.as_str(value))
                .and_then(language_code);
        }

        let Some(type_value) = json
            .get(content, "@type")
            .filter(|&type_value| json.is_truthy(type_value))
        else {
            continue;
        };

        // Prefer the first recognized type, preserving order among recognized types.
        let content_types = as_list(json, Some(type_value));
        let recognized = content_types.iter().copied().find(|&schema_type| {
            json.as_str(schema_type)
                .is_some_and(|text| is_schema_type(&pystr::lower(text)))
        });
        let Some(chosen) = recognized.or_else(|| content_types.first().copied()) else {
            continue;
        };
        // `str()` of a first type that is no string never names a schema type, so the node sets nothing
        let Some(text) = json.as_str(chosen) else {
            continue;
        };
        let content_type = pystr::lower(text);

        // The "pagetype" should only be returned if the page is some kind of an article, category, website...
        if JSON_OGTYPE_SCHEMA.contains(&content_type.as_str())
            && metadata.pagetype.as_deref().is_none_or(str::is_empty)
        {
            metadata.pagetype = Some(normalize_json(&content_type)?);
        }

        if JSON_PUBLISHER_SCHEMA.contains(&content_type.as_str()) {
            // `a or b or c`: the first truthy value, else the last
            let [name, legal_name, alternate_name] =
                ["name", "legalName", "alternateName"].map(|key| json.get(content, key));
            let candidate = [name, legal_name]
                .into_iter()
                .flatten()
                .find(|&value| json.is_truthy(value))
                .or(alternate_name);
            let candidate = candidate.and_then(|value| json.as_str(value));
            if is_plausible_sitename(metadata, candidate, Some(&content_type)) {
                metadata.sitename = candidate.map(str::to_owned);
            }
        } else if content_type == "person" {
            let name = json
                .get(content, "name")
                .and_then(|name| json.as_str(name))
                .filter(|name| !name.starts_with("http"));
            if let Some(name) = name {
                metadata.author = normalize_authors(metadata.author.as_deref(), name, call)?;
            }
        } else if JSON_ARTICLE_SCHEMA.contains(&content_type.as_str()) {
            if let Some(list_authors) = json.get(content, "author") {
                match json.as_str(list_authors) {
                    // may hold a serialized object, else a plain name
                    Some(text) => match try_loads(text, true, call)? {
                        Ok(parsed) => process_authors(&parsed, parsed.root(), metadata, call)?,
                        Err(Invalid::Decode) => {
                            process_authors(json, list_authors, metadata, call)?;
                        }
                        Err(Invalid::Raised) => return Err(Raised.into()),
                    },
                    None => process_authors(json, list_authors, metadata, call)?,
                }
            }

            // category
            if metadata.categories.as_ref().is_none_or(Vec::is_empty)
                && let Some(section) = json.get(content, "articleSection")
            {
                metadata.categories = Some(categories_of(json, section, call)?);
            }

            // keywords, last source of tags as some sites list unrelated ones
            if metadata.tags.as_ref().is_none_or(Vec::is_empty)
                && let Some(keywords) = json.get(content, "keywords")
            {
                metadata.tags = Some(json_keywords(json, keywords, call)?);
            }

            // try to extract title
            if metadata.title.as_deref().is_none_or(str::is_empty) {
                let name = json.get(content, "name");
                let source = if name.is_some() && content_type == "article" {
                    name
                } else {
                    json.get(content, "headline")
                };
                match source {
                    Some(value) if json.kind(value) == Kind::Str => {
                        metadata.title = json.as_str(value).map(str::to_owned);
                    }
                    Some(value) if json.kind(value) == Kind::Null => metadata.title = None,
                    // `Document.clean_and_trim` reduces a list to its first usable string
                    Some(value) if json.kind(value) == Kind::List => {
                        if let Some(item) = first_usable_item(json, value, call)? {
                            metadata.title = Some(item.to_owned());
                        }
                    }
                    // deviation: D-19 (a number, an object or a list with no usable string leaves the
                    // title as it was)
                    _ => {}
                }
            }
        }
    }
    Ok(())
}

/// Whether a JSON-LD `@context` refers to schema.org: a string, an object with a schema.org `@vocab`, or
/// a list holding one of these. Upstream recurses; a `RecursionError` there is [`JsonFailure::Raised`]
/// here, at the depth `CONTEXT_MAX_FRAMES` gives, found by a walk over an explicit stack.
// upstream: json_metadata.py::is_schema_org_context
// deviation: D-10
fn is_schema_org_context(
    json: &Json,
    context: JsonRef,
    call: &Call<'_>,
) -> Result<bool, JsonFailure> {
    let mut visited = 0;
    // each node with the frames upstream has entered above it
    let mut pending = vec![(context, 0_usize)];
    while let Some((node, frames)) = pending.pop() {
        tick(&mut visited, call)?;
        if frames > CONTEXT_MAX_FRAMES {
            return Err(Raised.into());
        }
        match json.kind(node) {
            Kind::Str => {
                let matches = json.as_str(node).is_some_and(|text| {
                    JSON_SCHEMA_ORG
                        .as_ref()
                        .is_some_and(|regex| regex.is_match(text))
                });
                if matches {
                    return Ok(true);
                }
            }
            Kind::Object => match json.get(node, "@vocab") {
                Some(vocab) => pending.push((vocab, frames + 1)),
                // upstream calls itself on the absent `@vocab` too
                None if frames + 1 > CONTEXT_MAX_FRAMES => return Err(Raised.into()),
                None => {}
            },
            Kind::List => {
                // the generator of `any()` runs even when the list is empty
                if frames + 1 > CONTEXT_MAX_FRAMES {
                    return Err(Raised.into());
                }
                let mut items: Vec<(JsonRef, usize)> =
                    json.items(node).map(|item| (item, frames + 2)).collect();
                // the stack pops the first item first
                items.reverse();
                pending.extend(items);
            }
            Kind::Null | Kind::Bool | Kind::Number => {}
        }
    }
    Ok(false)
}

/// Whether one of the `@type` strings of `node`, an object, names an article schema. Checks `call`
/// about every `CHECK_INTERVAL` types.
fn is_article_node(json: &Json, node: JsonRef, call: &Call<'_>) -> Result<bool, ExtractError> {
    let mut visited = 0;
    for kind in as_list(json, json.get(node, "@type")) {
        tick(&mut visited, call)?;
        if json
            .as_str(kind)
            .is_some_and(|kind| JSON_ARTICLE_SCHEMA.contains(&pystr::lower(kind).as_str()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The image of an article, read without inferring one from publisher logos: the first item of `value`
/// that is a non-blank string, or an object whose `url` or `contentUrl` is one. An object with neither
/// takes them from the node of `references` that its `@id` names. Checks `call` about every
/// `CHECK_INTERVAL` items.
// upstream: json_metadata.py::extract_json_image
fn extract_json_image(
    json: &Json,
    value: JsonRef,
    references: &HashMap<&str, JsonRef>,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let truthy =
        |node: JsonRef, key: &str| json.get(node, key).filter(|&found| json.is_truthy(found));
    let mut visited = 0;
    for item in as_list(json, Some(value)) {
        tick(&mut visited, call)?;
        let candidate = if json.kind(item) == Kind::Object {
            let reference = json.get(item, "@id").and_then(|id| json.as_str(id));
            let node = match reference {
                Some(id)
                    if truthy(item, "url").is_none() && truthy(item, "contentUrl").is_none() =>
                {
                    references.get(id).copied().unwrap_or(item)
                }
                _ => item,
            };
            // `url or contentUrl`
            truthy(node, "url").or_else(|| json.get(node, "contentUrl"))
        } else {
            Some(item)
        };
        let text = candidate
            .and_then(|found| json.as_str(found))
            .map(pystr::strip)
            .filter(|text| !text.is_empty());
        if let Some(text) = text {
            return Ok(Some(text.to_owned()));
        }
    }
    Ok(None)
}

/// Parses and extracts the metadata of JSON-LD data: `schema` is one node or a list of them. Each
/// node with a schema.org `@context` gives its own parts or the nodes of its `@graph` or
/// `liveBlogUpdate`; the parts are processed once. An empty `image` of `metadata` becomes the image of the
/// first article part that has one. Checks `call` about every `CHECK_INTERVAL` parts.
// upstream: json_metadata.py::extract_json
pub fn extract_json(
    json: &Json,
    schema: JsonRef,
    metadata: &mut Document,
    call: &Call<'_>,
) -> Result<(), JsonFailure> {
    // collect content from every valid block, then process once (no short-circuit on a flat object)
    let mut parents: Vec<JsonRef> = Vec::new();
    let mut visited = 0;
    for parent in as_list(json, Some(schema)) {
        tick(&mut visited, call)?;
        // a block that is no object is skipped
        if json.kind(parent) != Kind::Object {
            continue;
        }
        let is_schema_org = match json.get(parent, "@context") {
            Some(context) => is_schema_org_context(json, context, call)?,
            None => false,
        };
        if !is_schema_org {
            continue;
        }
        if let Some(graph) = json.get(parent, "@graph") {
            parents.extend(as_list(json, Some(graph)));
        } else if json
            .get(parent, "@type")
            .and_then(|type_| json.as_str(type_))
            .is_some_and(|type_| pystr::lower(type_).contains("liveblogposting"))
            && let Some(update) = json.get(parent, "liveBlogUpdate")
        {
            parents.extend(as_list(json, Some(update)));
        } else {
            parents.push(parent);
        }
    }

    // the image of the first article node
    if metadata.image.as_deref().is_none_or(str::is_empty) {
        let mut references = HashMap::new();
        let mut visited = 0;
        for &node in &parents {
            tick(&mut visited, call)?;
            if json.kind(node) != Kind::Object {
                continue;
            }
            if let Some(id) = json.get(node, "@id").and_then(|id| json.as_str(id)) {
                references.insert(id, node);
            }
        }
        let mut visited = 0;
        for &node in &parents {
            tick(&mut visited, call)?;
            if json.kind(node) != Kind::Object || !is_article_node(json, node, call)? {
                continue;
            }
            metadata.image = match json.get(node, "image") {
                Some(image) => extract_json_image(json, image, &references, call)?,
                None => None,
            };
            if metadata.image.is_some() {
                break;
            }
        }
    }

    process_parent(json, &parents, metadata, call)
}

/// Crudely extracts the author names that `regular_expression` finds in a JSON-LD text. A match whose
/// name has no space ends the search. Checks `call` once per match.
// upstream: json_metadata.py::extract_json_author
pub fn extract_json_author(
    elemtext: &str,
    regular_expression: &Regex,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let mut authors: Option<String> = None;
    let mut text = elemtext.to_owned();
    let mut visited = 0;
    while let Some(found) = regular_expression.captures(&text) {
        tick(&mut visited, call)?;
        // first matching group (JSON_AUTHOR_1 has two)
        let name = found
            .iter()
            .skip(1)
            .flatten()
            .map(|group| group.as_str())
            .find(|name| !name.is_empty())
            .filter(|name| name.contains(' '))
            .map(str::to_owned);
        let Some(name) = name else { break };
        let Some(whole) = found.get(0).map(|whole| whole.range()) else {
            break;
        };
        authors = normalize_authors(authors.as_deref(), &name, call)?;
        text.replace_range(whole, "");
    }
    Ok(authors.filter(|authors| !authors.is_empty()))
}

/// Crudely extracts the metadata of a JSON-LD text that does not parse.
// upstream: json_metadata.py::extract_json_parse_error
pub fn extract_json_parse_error(
    elem: &str,
    metadata: &mut Document,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    // author info
    let element_text_author = sub_all(&JSON_AUTHOR_REMOVE, elem, "");
    let mut author = None;
    for pattern in [&JSON_AUTHOR_1, &JSON_AUTHOR_2] {
        if let Some(regex) = pattern.as_ref() {
            author = extract_json_author(&element_text_author, regex, call)?;
        }
        if author.is_some() {
            break;
        }
    }
    if author.is_some() {
        metadata.author = author;
    }

    // page type: first known value of the first @type, later ones may be nested
    if let Some(found) = JSON_TYPE.as_ref().and_then(|regex| regex.captures(elem)) {
        let values = match found.get(1) {
            Some(value) => vec![value.as_str()],
            None => quoted_strings(found.get(2), call)?,
        };
        for value in values {
            let candidate = normalize_json(&pystr::lower(value))?;
            if JSON_OGTYPE_SCHEMA.contains(&candidate.as_str()) {
                metadata.pagetype = Some(candidate);
                break;
            }
        }
    }

    // try to extract publisher
    if elem.contains("\"publisher\"")
        && let Some(found) = first_group(&JSON_PUBLISHER, elem).filter(|found| !found.contains(','))
    {
        let candidate = normalize_json(found)?;
        if is_plausible_sitename(metadata, Some(&candidate), None) {
            metadata.sitename = Some(candidate);
        }
    }

    // category, string or list, an empty list keeps earlier values
    if let Some(found) = JSON_CATEGORY
        .as_ref()
        .and_then(|regex| regex.captures(elem))
    {
        let categories = match found.get(1).filter(|value| !value.as_str().is_empty()) {
            Some(value) => vec![value.as_str()],
            None => quoted_strings(found.get(2), call)?,
        };
        if !categories.is_empty() {
            metadata.categories = Some(
                categories
                    .into_iter()
                    .map(normalize_json)
                    .collect::<Result<_, _>>()?,
            );
        }
    }

    // try to extract title
    for (key, regex) in [("\"name\"", &JSON_NAME), ("\"headline\"", &JSON_HEADLINE)] {
        if elem.contains(key)
            && metadata.title.as_deref().is_none_or(str::is_empty)
            && let Some(found) = first_group(regex, elem)
        {
            metadata.title = Some(normalize_json(found)?);
            break;
        }
    }
    Ok(())
}

/// Normalizes the escapes of a JSON string that was cut out of a text, and trims it. Fails with
/// `InvalidValue`, the `ValueError` of `html.unescape` on a character reference of more than 4300
/// digits.
// upstream: json_metadata.py::normalize_json
pub fn normalize_json(string: &str) -> Result<String, ExtractError> {
    let mut text = Cow::Borrowed(string);
    if string.contains('\\') {
        let stripped = string
            .replace("\\n", "")
            .replace("\\r", "")
            .replace("\\t", "");
        // a surrogate escape gives no character, which upstream's filter of U+D800 to U+DFFF drops too
        let replaced = match JSON_UNICODE_REPLACE.as_ref() {
            Some(regex) => regex
                .replace_all(&stripped, |found: &Captures<'_>| {
                    found
                        .get(1)
                        .and_then(|digits| u32::from_str_radix(digits.as_str(), 16).ok())
                        .and_then(char::from_u32)
                        .map(String::from)
                        .unwrap_or_default()
                })
                .into_owned(),
            None => stripped,
        };
        text = Cow::Owned(unescape(&replaced)?.into_owned());
    }
    Ok(trim(&sub_all(&HTML_STRIP_TAGS, &text, "")).into_owned())
}

mod author;
mod keywords;
mod values;

use author::process_authors;
use keywords::json_keywords;

pub use author::normalize_authors;
pub(crate) use values::normalize_json_values;

#[cfg(test)]
mod cases;
#[cfg(test)]
mod tests;
