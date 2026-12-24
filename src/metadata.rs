//! Metadata extraction of upstream `metadata.py`: the meta tag and JSON-LD readers and `extract_metadata`,
//! the entry point `core.py` calls.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::cancel::Call;
use crate::courlan::{extract_domain, is_valid_url};
use crate::dom::{NodeId, Tree};
use crate::error::{ExtractError, Rejection};
use crate::html_processing::tick;
use crate::htmldate::find_date;
use crate::json_metadata::{
    JsonFailure, extract_json, extract_json_parse_error, normalize_authors, normalize_json,
    normalize_json_values,
};
use crate::pyhtml::unescape;
use crate::pyjson::{Invalid, LoneSurrogate, try_loads, try_loads_with};
use crate::pystr::{self, PY_SPACE_CLASS};
use crate::pyurl::urljoin;
use crate::settings::{DateParams, Document, set_date_params, today_utc};
use crate::utils::{HTML_STRIP_TAGS, language_code, trim};

mod page;
mod title;

use page::{META_URL, extract_author, extract_catstags, extract_license, title_hostname};
use title::{strip_site_suffix, title_from_headline};

#[cfg(feature = "__internals")]
pub use page::extract_metainfo;
pub use page::{extract_title, extract_url};

// The patterns are literals that compile (`patterns_compile`); `None` would make the step that uses
// one a no-op instead of a panic.
fn compile(pattern: &str) -> Option<Regex> {
    Regex::new(pattern).ok()
}

/// A string, or whitespace outside one: the replacement keeps the string. `\s` is Python's.
// upstream: metadata.py::JSON_MINIFY
pub static JSON_MINIFY: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(&format!(r#"("(?:\\.|[^"\\])*")|[{PY_SPACE_CLASS}]"#)));

/// The CDATA or comment wrapper of a script, with its `//` or `/* */` markers: an opening one at the
/// start, a closing one at the end. `\s*` follows only an anchor or a marker, so a long whitespace run
/// stays linear. `$` is the end of the text: the `\s*` before it takes a final newline, which Python's
/// `$` would otherwise match before.
// upstream: metadata.py::JSON_WRAPPER
pub static JSON_WRAPPER: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let space = format!("[{PY_SPACE_CLASS}]");
    let marker = format!(r"(?:(?://|/\*){space}*)?");
    compile(&format!(
        r"^{space}*{marker}(?:<!\[CDATA\[|<!--)(?:{space}*\*/)?|{marker}(?:\]\]>|--!?>)(?:{space}*\*/)?{space}*$"
    ))
});

/// A quote character of a tag.
// upstream: metadata.py::CLEAN_META_TAGS
pub static CLEAN_META_TAGS: LazyLock<Option<Regex>> = LazyLock::new(|| compile(r#"["']"#));

// upstream: metadata.py::METANAME_AUTHOR
const METANAME_AUTHOR: &[&str] = &[
    "article:author",
    "atc-metaauthor",
    "author",
    "authors",
    "byl",
    "citation_author",
    "creator",
    "dc.creator",
    "dc.creator.aut",
    "dc:creator",
    "dcterms.creator",
    "dcterms.creator.aut",
    "dcsext.author",
    "parsely-author",
    "rbauthors",
    "sailthru.author",
    "shareaholic:article_author_name",
];
// upstream: metadata.py::METANAME_DESCRIPTION
const METANAME_DESCRIPTION: &[&str] = &[
    "dc.description",
    "dc:description",
    "dcterms.abstract",
    "dcterms.description",
    "description",
    "sailthru.description",
    "twitter:description",
];
// upstream: metadata.py::METANAME_PUBLISHER
const METANAME_PUBLISHER: &[&str] = &[
    "article:publisher",
    "citation_journal_title",
    "copyright",
    "dc.publisher",
    "dc:publisher",
    "dcterms.publisher",
    "publisher",
    "sailthru.publisher",
    "rbpubname",
];
// upstream: metadata.py::METANAME_TAG
const METANAME_TAG: &[&str] = &[
    "citation_keywords",
    "dcterms.subject",
    "keywords",
    "parsely-tags",
    "shareaholic:keywords",
    "tags",
];
// upstream: metadata.py::METANAME_TITLE
const METANAME_TITLE: &[&str] = &[
    "citation_title",
    "dc.title",
    "dcterms.title",
    "fb_title",
    "headline",
    "parsely-title",
    "sailthru.title",
    "shareaholic:title",
    "rbtitle",
    "title",
    "twitter:title",
];
// upstream: metadata.py::METANAME_IMAGE
const METANAME_IMAGE: &[&str] = &[
    "image",
    "og:image",
    "og:image:url",
    "og:image:secure_url",
    "twitter:image",
    "twitter:image:src",
];
// upstream: metadata.py::PROPERTY_AUTHOR
const PROPERTY_AUTHOR: &[&str] = &["author", "article:author"];
// upstream: metadata.py::BACKUP_ORDER (also the `name` keys META_FIELDS maps to `backup`)
const BACKUP_ORDER: &[&str] = &["application-name", "twitter:site"];
// upstream: metadata.py::EXTRA_META. Only the unknown-attribute debug line reads it, which is not ported.
#[allow(dead_code)]
const EXTRA_META: &[&str] = &["charset", "http-equiv", "property"];
// upstream: metadata.py::OG_PROPERTIES
const OG_PROPERTIES: &[(&str, &str)] = &[
    ("og:title", "title"),
    ("og:description", "description"),
    ("og:site_name", "sitename"),
    ("og:image", "image"),
    ("og:image:url", "image"),
    ("og:image:secure_url", "image"),
];
// upstream: metadata.py::OG_AUTHOR
const OG_AUTHOR: &[&str] = &["og:author", "og:article:author"];

/// The metadata of the page at `root`, as a [`Document`] with empty body and comments. `date_config`
/// is the date parameters, or `None` for the defaults built from `extensive`; an absent `max_date`
/// is today's UTC date, and `filedate` is the `max_date` used. Fails with `InvalidValue` on a
/// character reference of more than 4300 digits, on a JSON-LD title that is a truthy number or
/// `true` and on an image URL `urljoin` rejects, and with the call's error when `call` stops.
// upstream: metadata.py::extract_metadata (`filecontent` is always a tree here, so `load_html` is not ported)
pub fn extract_metadata(
    tree: &mut Tree,
    root: NodeId,
    default_url: Option<&str>,
    date_config: Option<&DateParams>,
    extensive: bool,
    author_blacklist: &HashSet<String>,
    call: &Call<'_>,
) -> Result<Document, ExtractError> {
    let mut date_config = date_config
        .cloned()
        .unwrap_or_else(|| set_date_params(extensive));
    // deviation: D-15 (upstream's default is the local date; the UTC date is read per call)
    if date_config.max_date.is_none() {
        date_config.max_date = Some(today_utc());
    }

    // initialize dict and try to strip meta tags
    let (mut metadata, backup_sitename) = examine_meta(tree, root, call)?;
    // declared language, JSON-LD comes next and the detector has the last word
    metadata.language = extract_language(tree, root, call)?;

    // tag links come before JSON-LD keywords, the last resort
    if metadata.tags.as_deref().is_none_or(<[String]>::is_empty) {
        metadata.tags = Some(extract_catstags("tag", tree, root, call)?);
    }

    // to check: remove it and replace with author_blacklist in test case
    if metadata
        .author
        .as_deref()
        .is_some_and(|author| !author.is_empty() && !author.contains(' '))
    {
        metadata.author = None;
    }

    // fix: try json-ld metadata and override
    match extract_meta_json(tree, root, &mut metadata, backup_sitename.as_deref(), call) {
        Ok(()) | Err(JsonFailure::Raised) => {}
        Err(JsonFailure::Stop(error)) => return Err(error),
    }
    // Twitter and app names rank below meta tags and JSON-LD, above a WebPage name
    or_value(&mut metadata.sitename, backup_sitename.as_deref());

    // title
    if metadata.title_is_unset() {
        metadata.title = extract_title(tree, root, call)?;
    }

    // check author in blacklist
    if !is_unset(&metadata.author) && !author_blacklist.is_empty() {
        metadata.author = metadata
            .author
            .as_deref()
            .and_then(|author| check_authors(author, author_blacklist));
    }
    // author
    if is_unset(&metadata.author) {
        metadata.author = extract_author(tree, root, call)?;
    }
    // recheck author in blacklist
    if !is_unset(&metadata.author) && !author_blacklist.is_empty() {
        metadata.author = metadata
            .author
            .as_deref()
            .and_then(|author| check_authors(author, author_blacklist));
    }

    // url
    if is_unset(&metadata.url) {
        metadata.url = extract_url(tree, root, default_url, call)?;
    }

    // hostname
    if let Some(url) = metadata.url.as_deref().filter(|url| !url.is_empty()) {
        metadata.hostname = extract_domain(url);
    }

    // extract date with external module htmldate
    metadata.date = find_date(tree, root, &date_config, metadata.url.as_deref(), call)?;

    // sitename, URLs (e.g. Facebook pages) fall back to the hostname
    if metadata.sitename.as_deref().is_some_and(is_url_like) {
        metadata.sitename = None;
    }
    if is_unset(&metadata.sitename) {
        metadata.sitename = title_hostname(tree, root, call)?;
    }
    if let Some(sitename) = metadata.sitename.as_deref().filter(|name| !name.is_empty()) {
        // scrap Twitter ID
        let sitename = sitename.trim_start_matches('@');
        // capitalize
        metadata.sitename = Some(
            if !sitename.contains('.') && pystr::is_lower_str(sitename) {
                pystr::title(sitename)
            } else {
                sitename.to_owned()
            },
        );
    } else if let Some(url) = metadata.url.as_deref().filter(|url| !url.is_empty()) {
        // use URL
        metadata.sitename = META_URL
            .as_ref()
            .and_then(|regex| regex.captures(url))
            .and_then(|found| found.get(1))
            .map(|host| host.as_str().to_owned());
    }

    // categories
    if metadata
        .categories
        .as_deref()
        .is_none_or(<[String]>::is_empty)
    {
        metadata.categories = Some(extract_catstags("category", tree, root, call)?);
    }

    // license
    metadata.license = extract_license(tree, root, call)?;

    // safety checks
    metadata.filedate = date_config.max_date;
    metadata.clean_and_trim()?;

    // `title_from_headline` raises TypeError on a number: `bare_extraction` drops the page
    if metadata.title_is_number {
        return Err(ExtractError::Rejected(Rejection::InvalidValue));
    }
    if let Some(title) = metadata.title.as_deref().filter(|title| !title.is_empty()) {
        // the page's own headline is the whole title: no site name is left to strip from it
        let new_title =
            match title_from_headline(title, tree, root, metadata.sitename.as_deref(), call)? {
                Some(headline) => headline,
                None => strip_site_suffix(
                    title,
                    metadata.sitename.as_deref(),
                    metadata.hostname.as_deref(),
                )
                .to_owned(),
            };
        metadata.title = Some(new_title);
    }

    // a dot in the first segment means a host or junk, e.g. 'cdn.org/i.jpg'
    if let (Some(image), Some(url)) = (metadata.image.as_deref(), metadata.url.as_deref())
        && !image.is_empty()
        && !url.is_empty()
        && !image.starts_with("http://")
        && !image.starts_with("https://")
        && !image
            .split('/')
            .next()
            .is_some_and(|segment| segment.trim_matches('.').contains('.'))
    {
        // upstream's ValueError escapes `extract_metadata`
        let joined =
            urljoin(url, image).map_err(|_| ExtractError::Rejected(Rejection::InvalidValue))?;
        metadata.image = Some(joined);
    }

    Ok(metadata)
}

/// Whether `sitename` starts with `http://`, `https://` or `www.` in any letter case: a URL, no name.
// upstream: metadata.py::extract_metadata (the sitename block)
fn is_url_like(sitename: &str) -> bool {
    let lowered = pystr::lower(sitename);
    ["http://", "https://", "www."]
        .iter()
        .any(|prefix| lowered.starts_with(prefix))
}

/// Python `not value` of an optional string.
fn is_unset(value: &Option<String>) -> bool {
    value.as_deref().is_none_or(str::is_empty)
}

/// `tags` unescaped, trimmed and without quote characters; the commas stay. Fails with `InvalidValue`
/// on a character reference of more than 4300 digits.
// upstream: metadata.py::normalize_tags
pub fn normalize_tags(tags: &str) -> Result<String, ExtractError> {
    let unescaped = unescape(tags)?;
    let trimmed = trim(&unescaped);
    if trimmed.is_empty() {
        return Ok(String::new());
    }
    Ok(match CLEAN_META_TAGS.as_ref() {
        Some(regex) => regex.replace_all(&trimmed, "").into_owned(),
        None => trimmed.into_owned(),
    })
}

/// `citation_author` holds one name per tag, often as `Last, First`: `First Last`, or `name` itself
/// when it is no such pair. A list of full names (a space on both sides of the comma, or a second
/// comma) is left to the regular splitting.
// upstream: metadata.py::invert_citation_name
fn invert_citation_name(name: &str) -> Cow<'_, str> {
    let Some((last, first)) = name.split_once(',') else {
        return Cow::Borrowed(name);
    };
    let (last, first) = (pystr::strip(last), pystr::strip(first));
    if !last.is_empty()
        && !first.is_empty()
        && !first.contains(',')
        && (!last.contains(' ') || !first.contains(' '))
    {
        Cow::Owned(format!("{first} {last}"))
    } else {
        Cow::Borrowed(name)
    }
}

/// The authors of `authors` (separated by `;`) that are not in `author_blacklist`, compared by
/// lowercase, joined by `; `; `None` when none is left.
// upstream: metadata.py::check_authors
pub fn check_authors(authors: &str, author_blacklist: &HashSet<String>) -> Option<String> {
    let blacklist: HashSet<String> = author_blacklist
        .iter()
        .map(|author| pystr::lower(author))
        .collect();
    let kept: Vec<&str> = authors
        .split(';')
        .filter(|author| !blacklist.contains(&pystr::lower(pystr::strip(author))))
        .map(pystr::strip)
        .collect();
    (!kept.is_empty()).then(|| kept.join("; ").trim_matches([';', ' ']).to_owned())
}

/// The elements below `root` that satisfy `keep`, in document order; checks `call` about every
/// `CHECK_INTERVAL` nodes.
fn collect_nodes(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
    keep: impl Fn(NodeId) -> bool,
) -> Result<Vec<NodeId>, ExtractError> {
    let mut visited = 0;
    let mut found = Vec::new();
    for node in tree.iterdescendants(root, &[]) {
        tick(&mut visited, call)?;
        if keep(node) {
            found.push(node);
        }
    }
    Ok(found)
}

/// `.//head/meta` below `root`, with `keep` applied to the `meta` element.
fn head_meta(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
    keep: impl Fn(NodeId) -> bool,
) -> Result<Vec<NodeId>, ExtractError> {
    collect_nodes(tree, root, call, |node| {
        tree.tag(node) == "meta"
            && tree
                .node(node)
                .parent()
                .is_some_and(|parent| parent != root && tree.tag(parent) == "head")
            && keep(node)
    })
}

/// The language declared in the markup: the `lang` of an `html` element, then a `content-language`
/// meta, then an `og:locale` meta; the first value `language_code` accepts. Checks `call` about
/// every `CHECK_INTERVAL` nodes.
// upstream: metadata.py::extract_language
fn extract_language(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let mut visited = 0;
    let mut html_langs = Vec::new();
    let mut content_languages = Vec::new();
    let mut locales = Vec::new();
    for node in tree.iter(root, &[]) {
        tick(&mut visited, call)?;
        let tag = tree.tag(node);
        if tag != "html" && tag != "meta" {
            continue;
        }
        if tag == "html" {
            html_langs.extend(tree.get(node, "lang"));
            continue;
        }
        let Some(content) = tree.get(node, "content") else {
            continue;
        };
        if pystr::lower(tree.get(node, "http-equiv").unwrap_or_default()) == "content-language" {
            content_languages.push(content);
        }
        if pystr::lower(tree.get(node, "property").unwrap_or_default()) == "og:locale" {
            locales.push(content);
        }
    }
    Ok(html_langs
        .into_iter()
        .chain(content_languages)
        .chain(locales)
        .find_map(language_code))
}

/// `field` where it is truthy, else `value`: Python's `field or value`.
fn or_value(field: &mut Option<String>, value: Option<&str>) {
    if field.as_deref().is_none_or(str::is_empty) {
        *field = value.map(str::to_owned);
    }
}

/// Parses and extracts the metadata of the JSON-LD scripts into `metadata`. A script that raises in
/// upstream ends the loop with `JsonFailure::Raised`; what earlier scripts and the raising one set
/// before it stays in `metadata`.
// upstream: metadata.py::extract_meta_json
pub fn extract_meta_json(
    tree: &Tree,
    root: NodeId,
    metadata: &mut Document,
    backup: Option<&str>,
    call: &Call<'_>,
) -> Result<(), JsonFailure> {
    let scripts = collect_nodes(tree, root, call, |node| {
        tree.tag(node) == "script"
            && matches!(
                tree.get(node, "type"),
                Some("application/ld+json" | "application/settings+json")
            )
    })?;
    let mut visited = 0;
    for script in scripts {
        tick(&mut visited, call)?;
        let Some(text) = tree
            .node(script)
            .text
            .as_deref()
            .filter(|text| !text.is_empty())
        else {
            continue;
        };
        // strip CDATA or comment wrappers, then whitespace outside strings
        let unwrapped = match JSON_WRAPPER.as_ref() {
            Some(regex) => regex.replace_all(text, ""),
            None => text.into(),
        };
        let minified = match JSON_MINIFY.as_ref() {
            Some(regex) => regex.replace_all(&unwrapped, |found: &Captures<'_>| {
                found.get(1).map_or("", |kept| kept.as_str()).to_owned()
            }),
            None => unwrapped,
        };
        // strict=False: `trim` handles \n\r\t, but strict JSON rejects the whole 0x00-0x1F range.
        // Parsed before normalizing: decoding the escapes of the raw text would turn an escaped quote
        // into a string delimiter and escaped angle brackets into tags spanning fields.
        match try_loads_with(&minified, false, LoneSurrogate::Record, call)? {
            Ok(mut json) => {
                normalize_json_values(&mut json, call)?;
                extract_json(&json, json.root(), metadata, backup, call)?;
            }
            Err(Invalid::Decode) => {
                let element_text = normalize_json(&minified)?;
                match try_loads(&element_text, false, call)? {
                    Ok(json) => extract_json(&json, json.root(), metadata, backup, call)?,
                    Err(Invalid::Decode) => {
                        extract_json_parse_error(&element_text, metadata, call)?;
                    }
                    Err(Invalid::Raised) => return Err(JsonFailure::Raised),
                }
            }
            Err(Invalid::Raised) => return Err(JsonFailure::Raised),
        }
    }
    Ok(())
}

/// `text` without its tags: upstream's `HTML_STRIP_TAGS.sub("", text)`.
fn strip_tags(text: &str) -> Cow<'_, str> {
    match HTML_STRIP_TAGS.as_ref() {
        Some(regex) => regex.replace_all(text, ""),
        None => text.into(),
    }
}

/// The OpenGraph properties of the `head`, as a [`Document`] with the seven keys of upstream's dict.
/// Fails with `InvalidValue` on an author with a character reference of more than 4300 digits.
// upstream: metadata.py::extract_opengraph
pub fn extract_opengraph(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<Document, ExtractError> {
    let mut result = Document::new();
    let metas = head_meta(tree, root, call, |node| {
        tree.get(node, "property")
            .is_some_and(|property| property.starts_with("og:"))
    })?;
    for elem in metas {
        let (Some(property_name), Some(content)) =
            (tree.get(elem, "property"), tree.get(elem, "content"))
        else {
            continue;
        };
        // safeguard
        if content.is_empty() || pystr::is_all_space(content) {
            continue;
        }
        if property_name == "og:type" {
            result.pagetype = Some(pystr::lower(content));
        } else if property_name == "og:description" {
            result.description = Some(strip_tags(content).into_owned());
        } else if let Some((_, key)) = OG_PROPERTIES
            .iter()
            .find(|(name, _)| *name == property_name)
        {
            let field = match *key {
                "title" => &mut result.title,
                "description" => &mut result.description,
                "sitename" => &mut result.sitename,
                _ => &mut result.image,
            };
            *field = Some(content.to_owned());
        } else if property_name == "og:url" && is_unset(&result.url) && is_valid_url(content) {
            result.url = Some(content.to_owned());
        } else if OG_AUTHOR.contains(&property_name) {
            result.author = normalize_authors(None, content, call)?;
        }
    }
    Ok(result)
}

/// The metadata of the `head` meta tags: OpenGraph first, then `property`, `name` and `itemprop`
/// attributes, each only where nothing is set, and the backup sitename (`application-name`, then
/// `twitter:site`, then the first other app name) that the caller ranks below JSON-LD. Fails with
/// `InvalidValue` on a character reference of more than 4300 digits in an author or tag.
// upstream: metadata.py::examine_meta
pub fn examine_meta(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<(Document, Option<String>), ExtractError> {
    // bootstrap from potential OpenGraph tags
    let mut metadata = extract_opengraph(tree, root, call)?;
    let mut tags: Vec<String> = Vec::new();
    // positions in `tags` of the `article:tag` values
    let mut article_tags: Vec<usize> = Vec::new();
    // the first value per backup name, in document order
    let mut backups: Vec<(String, String)> = Vec::new();
    let mut backup_names: HashSet<String> = HashSet::new();

    for elem in head_meta(tree, root, call, |node| tree.get(node, "content").is_some())? {
        let raw = tree.get(elem, "content").unwrap_or_default();
        let stripped = strip_tags(raw);
        let content_attr = pystr::strip(&stripped);
        if content_attr.is_empty() {
            continue;
        }
        if let Some(property) = tree.get(elem, "property") {
            let property_attr = pystr::lower(property);
            // no opengraph a second time
            if property_attr.starts_with("og:") {
                continue;
            }
            if property_attr == "article:tag" {
                article_tags.push(tags.len());
                tags.push(normalize_tags(content_attr)?);
            } else if PROPERTY_AUTHOR.contains(&property_attr.as_str()) {
                metadata.author =
                    normalize_authors(metadata.author.as_deref(), content_attr, call)?;
            } else if property_attr == "article:publisher" {
                or_value(&mut metadata.sitename, Some(content_attr));
            } else if METANAME_IMAGE.contains(&property_attr.as_str()) {
                or_value(&mut metadata.image, Some(content_attr));
            }
        } else if let Some(name) = tree.get(elem, "name") {
            let name_attr = pystr::lower(name);
            let name_attr = name_attr.as_str();
            if METANAME_AUTHOR.contains(&name_attr) {
                let author = if name_attr == "citation_author" {
                    invert_citation_name(content_attr)
                } else {
                    Cow::Borrowed(content_attr)
                };
                metadata.author = normalize_authors(metadata.author.as_deref(), &author, call)?;
            } else if METANAME_TITLE.contains(&name_attr) {
                or_value(&mut metadata.title, Some(content_attr));
            } else if METANAME_DESCRIPTION.contains(&name_attr) {
                or_value(&mut metadata.description, Some(content_attr));
            } else if METANAME_PUBLISHER.contains(&name_attr) {
                or_value(&mut metadata.sitename, Some(content_attr));
            } else if METANAME_IMAGE.contains(&name_attr) {
                or_value(&mut metadata.image, Some(content_attr));
            } else if BACKUP_ORDER.contains(&name_attr) || name_attr.contains("twitter:app:name") {
                if backup_names.insert(name_attr.to_owned()) {
                    backups.push((name_attr.to_owned(), content_attr.to_owned()));
                }
            } else if name_attr == "twitter:url"
                && metadata.url.as_deref().is_none_or(str::is_empty)
                && is_valid_url(content_attr)
            {
                metadata.url = Some(content_attr.to_owned());
            } else if METANAME_TAG.contains(&name_attr) {
                // a keyword list holds several tags
                tags.extend(normalize_tags(content_attr)?.split(',').map(str::to_owned));
            }
        } else if let Some(itemprop) = tree.get(elem, "itemprop") {
            match pystr::lower(itemprop).as_str() {
                "author" => {
                    metadata.author =
                        normalize_authors(metadata.author.as_deref(), content_attr, call)?;
                }
                "description" => or_value(&mut metadata.description, Some(content_attr)),
                "headline" => or_value(&mut metadata.title, Some(content_attr)),
                _ => {}
            }
        }
        // a meta with none of these attributes: upstream logs it at debug level, which is not ported
    }

    // a single article:tag may hold the whole list, two parts can be a name ("Smith, John")
    if let [position] = article_tags.as_slice()
        && let Some(tag) = tags
            .get(*position)
            .filter(|tag| tag.matches(',').count() > 1)
    {
        let parts: Vec<String> = tag.split(',').map(str::to_owned).collect();
        tags.splice(*position..=*position, parts);
    }
    tags.retain(|tag| !pystr::strip(tag).is_empty());

    metadata.tags = Some(tags);
    // twitter:app:name variants come last, in document order
    let backup = BACKUP_ORDER
        .iter()
        .find_map(|name| backups.iter().find(|(key, _)| key == name))
        .or(backups.first())
        .map(|(_, content)| content.clone());
    Ok((metadata, backup))
}

#[cfg(test)]
mod tests;
