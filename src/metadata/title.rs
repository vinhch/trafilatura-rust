//! The title helpers of upstream `metadata.py`: the split before the last separator run, the site
//! name as a title suffix and the page's own headline.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::baseline::block_text_read;
use crate::cancel::Call;
use crate::courlan::extract_domain;
use crate::dom::{NodeId, Tree};
use crate::error::ExtractError;
use crate::html_processing::tick;
use crate::pyhtml::unescape;
use crate::pystr::{self, compile_py};

// upstream: metadata.py::TITLE_SEPARATORS
const TITLE_SEPARATORS: &str = "–•·—|⁄*⋆~‹«<›»>:-";

/// A run of separators, each after whitespace, and the whitespace after it. `\s` is Python's.
// upstream: metadata.py::TITLE_SPLIT
pub(super) static TITLE_SPLIT: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(&format!("(?:[@S@]+[{TITLE_SEPARATORS}])+[@S@]+")));

/// A run of characters that are no Python word character.
// upstream: metadata.py::NON_WORD
pub(super) static NON_WORD: LazyLock<Option<Regex>> = LazyLock::new(|| compile_py("[^@W@]+"));

// upstream: metadata.py::GENERIC_HOST_LABELS
const GENERIC_HOST_LABELS: [&str; 9] = [
    "blog", "blogs", "home", "info", "news", "online", "shop", "store", "web",
];

/// `NON_WORD.sub("", text.lower())`: the lowercase text without its non-word characters. Serves
/// `names_site`, `strip_site_suffix` and `title_from_headline`.
fn squash(text: &str) -> String {
    let lowered = pystr::lower(text);
    match NON_WORD.as_ref() {
        Some(regex) => regex.replace_all(&lowered, "").into_owned(),
        None => lowered,
    }
}

/// The title split before its last separator run, as `(before, after)`; `None` when no run is followed
/// by whitespace or when the last run reaches the end of the title (`A | B |` splits into `A` and `B |`).
// upstream: metadata.py::split_title
pub(super) fn split_title(title: &str) -> Option<(&str, &str)> {
    let last = TITLE_SPLIT.as_ref()?.find_iter(title).last()?;
    let after = title.get(last.end()..).filter(|after| !after.is_empty())?;
    Some((title.get(..last.start())?, after))
}

/// Whether `segment`, already squashed by [`squash`], names the site that `name` names: equal to it, or
/// a part of it of more than three characters, or it with at most `max_extra` more characters.
// upstream: metadata.py::names_site
pub(super) fn names_site(name: &str, segment: &str, max_extra: usize) -> bool {
    let name = squash(name);
    if name.is_empty() || segment.is_empty() {
        return false;
    }
    let (name_len, segment_len) = (name.chars().count(), segment.chars().count());
    segment == name
        || (name_len > 3
            && ((segment_len > 3 && name.contains(segment))
                || (segment.contains(name.as_str())
                    && segment_len.saturating_sub(name_len) <= max_extra)))
}

/// `title` without its last segment when that segment names the site: the site name, the host or its
/// registered domain. The result is a prefix of `title`.
// upstream: metadata.py::strip_site_suffix
pub(super) fn strip_site_suffix<'a>(
    title: &'a str,
    sitename: Option<&str>,
    hostname: Option<&str>,
) -> &'a str {
    let Some((before, after)) = split_title(title) else {
        return title;
    };
    let last = squash(after);
    let host = pystr::lower(hostname.unwrap_or_default());
    let host = host.strip_prefix("www.").unwrap_or(&host);
    // first host label (unless generic) and registered domain, e.g. 'edition' and 'cnn' for edition.cnn.com
    let first = host.split('.').next().unwrap_or_default();
    let registered = extract_domain(&format!("http://{host}")).unwrap_or_default();
    let labels = [
        if GENERIC_HOST_LABELS.contains(&first) {
            ""
        } else {
            first
        },
        registered.split('.').next().unwrap_or_default(),
    ];
    // the site name allows a short extra word ('Site Blog'), host labels match at any length
    let last_len = last.chars().count();
    if names_site(sitename.unwrap_or_default(), &last, 4)
        || labels
            .iter()
            .any(|label| names_site(label, &last, last_len))
    {
        return before;
    }
    title
}

// after the page's headline: a separator (a colon only with a space before it, else it opens a
// subtitle) followed by more or ending the title
// upstream: metadata.py::TITLE_AFTER_HEADLINE (`re.match` at the end of the headline)
pub(super) static TITLE_AFTER_HEADLINE: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(r"\A[@S@]*(?:[|–—•·~»›«‹-]|[@S@]:)(?:[@S@]+|\z)"));

// a kicker or rubric before the headline ends with a separator or a colon ("Chronik: Headline")
// upstream: metadata.py::TITLE_BEFORE_HEADLINE (`re.search`)
pub(super) static TITLE_BEFORE_HEADLINE: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(r"(?:[@S@][|–—•·~:»›/-]|:)[@S@]*\z"));

// typographic and plain quotes and dashes, and soft hyphens, read alike; `None` deletes the character
// upstream: metadata.py::TITLE_TYPOGRAPHY
const TITLE_TYPOGRAPHY: [(char, Option<char>); 11] = [
    ('„', Some('"')),
    ('“', Some('"')),
    ('”', Some('"')),
    ('«', Some('"')),
    ('»', Some('"')),
    ('‘', Some('\'')),
    ('’', Some('\'')),
    ('‚', Some('\'')),
    ('–', Some('-')),
    ('—', Some('-')),
    ('\u{ad}', None),
];

/// `text.translate(TITLE_TYPOGRAPHY)`; part of `title_from_headline`.
fn fold_typography(text: &str) -> String {
    text.chars()
        .filter_map(
            |c| match TITLE_TYPOGRAPHY.iter().find(|(from, _)| *from == c) {
                Some((_, to)) => *to,
                None => Some(c),
            },
        )
        .collect()
}

/// The `content` of an element whose `itemprop` is `headline`.
// upstream: metadata.py::HEADLINE_CONTENT (`//@itemprop[.="headline"]/../@content`)
fn headline_content(tree: &Tree, node: NodeId) -> Option<&str> {
    if tree.get(node, "itemprop") != Some("headline") {
        return None;
    }
    tree.get(node, "content")
}

/// A page element that holds a headline: the text of an `h1` is read once the walk is over.
enum Candidate {
    Heading(NodeId),
    Content(String),
}

/// The headlines of the page below `root`, longest first: the `h1` texts and `itemprop="headline"`
/// contents with their whitespace normalized, of at least ten characters and not the site name (`site`,
/// squashed), each once; the candidate step of `title_from_headline`. Checks `call` about every
/// `CHECK_INTERVAL` nodes.
fn page_headlines(
    tree: &Tree,
    root: NodeId,
    site: &str,
    call: &Call<'_>,
) -> Result<Vec<String>, ExtractError> {
    let mut visited = 0;
    let mut candidates = Vec::new();
    for node in tree.iter(root, &[]) {
        tick(&mut visited, call)?;
        if tree.tag(node) == "h1" {
            candidates.push(Candidate::Heading(node));
        }
        if let Some(content) = headline_content(tree, node) {
            candidates.push(Candidate::Content(content.to_owned()));
        }
    }
    let mut seen = HashSet::new();
    let mut headlines = Vec::new();
    for candidate in candidates {
        let text = match candidate {
            Candidate::Heading(node) => block_text_read(tree, node, call)?,
            Candidate::Content(text) => text,
        };
        let headline = pystr::split_whitespace(&text).collect::<Vec<_>>().join(" ");
        let length = headline.chars().count();
        if length >= 10 && squash(&headline) != site && seen.insert(headline.clone()) {
            headlines.push((length, headline));
        }
    }
    // deviation: D-39 (upstream sorts a set: equal lengths follow its hash seed, here document order)
    headlines.sort_by_key(|(length, _)| Reverse(*length));
    Ok(headlines
        .into_iter()
        .map(|(_, headline)| headline)
        .collect())
}

/// Whether `normalized`, the whitespace-normalized title, is the headline with more around it: it starts
/// with it and goes on after a separator, it ends with it after a shorter kicker, or it differs only in
/// quotes and dashes (`folded` is the title in [`fold_typography`] form); the three rules of
/// `title_from_headline`.
fn holds_headline(normalized: &str, folded: &str, headline: &str) -> bool {
    let separator_after = normalized.strip_prefix(headline).is_some_and(|tail| {
        TITLE_AFTER_HEADLINE
            .as_ref()
            .is_some_and(|regex| regex.is_match(tail))
    });
    let kicker_before = normalized.strip_suffix(headline).is_some_and(|rest| {
        TITLE_BEFORE_HEADLINE
            .as_ref()
            .is_some_and(|regex| regex.is_match(rest))
            && pystr::strip(rest).chars().count() < headline.chars().count()
    });
    separator_after || kicker_before || fold_typography(headline) == folded
}

/// The page's own headline when `title` holds it whole with more around it and the headline is not
/// `title` itself; `None` leaves the title as it is. The `h1` and `itemprop="headline"` texts are the
/// headlines: those under ten characters and the site name (a logo) are not used, the longest is tried
/// first, and a title that is one of them stays. Words that follow a headline without a separator may be
/// the rest of a longer headline: they are not cut. Fails with `InvalidValue` on a character reference
/// of more than 4300 digits in `title`.
// upstream: metadata.py::title_from_headline
pub(super) fn title_from_headline(
    title: &str,
    tree: &Tree,
    root: NodeId,
    sitename: Option<&str>,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let unescaped = unescape(title)?;
    let normalized = pystr::split_whitespace(&unescaped)
        .collect::<Vec<_>>()
        .join(" ");
    let headlines = page_headlines(tree, root, &squash(sitename.unwrap_or_default()), call)?;
    if headlines.is_empty() || headlines.contains(&normalized) {
        return Ok(None);
    }
    let folded = fold_typography(&normalized);
    let mut visited = 0;
    for headline in headlines {
        tick(&mut visited, call)?;
        if holds_headline(&normalized, &folded, &headline) {
            return Ok(Some(headline).filter(|headline| headline != title));
        }
    }
    Ok(None)
}
