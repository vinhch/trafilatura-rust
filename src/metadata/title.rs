//! The title helpers of upstream `metadata.py`: the split before the last separator run, the site
//! name as a title suffix and the page's own headline.

use std::sync::LazyLock;

use regex::Regex;

use crate::courlan::extract_domain;
use crate::pystr::{self, compile_py};

// upstream: metadata.py::TITLE_SEPARATORS
const TITLE_SEPARATORS: &str = "–•·—|⁄*⋆~‹«<›»>:-";

/// A run of separators, each after whitespace, and the whitespace after it. `\s` is Python's.
// upstream: metadata.py::TITLE_SPLIT
static TITLE_SPLIT: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(&format!("(?:[@S@]+[{TITLE_SEPARATORS}])+[@S@]+")));

/// A run of characters that are no Python word character.
// upstream: metadata.py::NON_WORD
static NON_WORD: LazyLock<Option<Regex>> = LazyLock::new(|| compile_py("[^@W@]+"));

// upstream: metadata.py::GENERIC_HOST_LABELS
const GENERIC_HOST_LABELS: [&str; 9] = [
    "blog", "blogs", "home", "info", "news", "online", "shop", "store", "web",
];

/// `NON_WORD.sub("", text.lower())`: the lowercase text without its non-word characters.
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
