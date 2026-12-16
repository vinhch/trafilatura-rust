//! `courlan/clean.py`: URL normalization (query and fragment trackers, default ports, punycode, path).

use std::borrow::Cow;

use super::hosts::{canonical_ip, split_port};
use super::strip_trailing_dot;
use crate::pyidna::decode_label;
use crate::pystr::{is_word, lower};
use crate::pyurl::{SplitResult, parse_qsl, quote, quote_plus, urlunsplit};

// The anchored alternatives of `TRACKERS_RE`, written out: `(?:dc|fbc|gc|twc|yc|ysc)lid`,
// `(?:click|gbra|msclk|igsh|partner|wbra)id` and `(?:ads?|mc|ga|gs|itm|mc|mkt|ml|mtm|oly|pk|utm|vero)_`.
const TRACKER_PREFIXES: &[&str] = &[
    "dclid",
    "fbclid",
    "gclid",
    "twclid",
    "yclid",
    "ysclid",
    "clickid",
    "gbraid",
    "msclkid",
    "igshid",
    "partnerid",
    "wbraid",
    "ad_",
    "ads_",
    "mc_",
    "ga_",
    "gs_",
    "itm_",
    "mkt_",
    "ml_",
    "mtm_",
    "oly_",
    "pk_",
    "utm_",
    "vero_",
];

// The keywords of the last alternative of `TRACKERS_RE`. `affi`, `affiliate`, `referer` and `referrer`
// are left out: `aff` and `ref` match wherever they would, and nothing follows the group.
const TRACKER_KEYWORDS: &[&str] = &[
    "aff", "campaign", "cid", "clid", "eid", "ga", "gl", "kwd", "keyword", "medium", "ref",
    "session", "source", "uid", "xtor",
];

/// Python's `TRACKERS_RE.search(text)`. The `(?:\b|_)` before a keyword is a Python word boundary
/// (the keyword starts with a word character, so the character before it is no word character, or
/// the text starts there) or an underscore.
// upstream: courlan/clean.py::TRACKERS_RE
fn is_tracker(text: &str) -> bool {
    if TRACKER_PREFIXES
        .iter()
        .any(|prefix| text.starts_with(prefix))
    {
        return true;
    }
    let mut previous: Option<char> = None;
    text.char_indices().any(|(index, c)| {
        let is_boundary = previous.is_none_or(|before| before == '_' || !is_word(before));
        previous = Some(c);
        is_boundary
            && text.get(index..).is_some_and(|tail| {
                TRACKER_KEYWORDS
                    .iter()
                    .any(|keyword| tail.starts_with(keyword))
            })
    })
}

/// The code points of a decoded query element, an undecodable byte `b` being U+DC00 + `b` as
/// `errors="surrogateescape"` writes it: the key `sorted` orders by.
fn code_points(element: &[u8]) -> Vec<u32> {
    let mut points = Vec::with_capacity(element.len());
    for chunk in element.utf8_chunks() {
        points.extend(chunk.valid().chars().map(u32::from));
        points.extend(chunk.invalid().iter().map(|&b| 0xDC00 + u32::from(b)));
    }
    points
}

/// The query without tracker parameters, keys sorted, re-encoded; empty for an empty query.
///
/// A bare key (`a`, no `=`) stays and an empty value (`a=`) goes.
// Surrogateescape decoding is injective, so equal byte strings are equal Python strings and each
// pair can be handled alone: a stable sort keeps the values of one key in order of appearance.
// upstream: courlan/clean.py::clean_query (strict=False, language=None)
pub(super) fn clean_query(querystring: &str) -> String {
    let mut pairs: Vec<(Vec<u8>, Vec<u8>)> = querystring
        .split('&')
        .flat_map(|segment| {
            parse_qsl(segment)
                .into_iter()
                .filter(move |(_, value)| !value.is_empty() || !segment.contains('='))
        })
        .collect();
    pairs.sort_by_cached_key(|(key, _)| code_points(key));
    let params: Vec<String> = pairs
        .iter()
        .filter(|(key, _)| !is_tracker(&lower(&String::from_utf8_lossy(key))))
        .map(|(key, value)| {
            let key = quote_plus(key, "");
            if value.is_empty() {
                key
            } else {
                format!("{key}={}", quote_plus(value, ""))
            }
        })
        .collect();
    params.join("&")
}

/// Decodes each `xn--` label of a host; a label that does not decode stays as it is.
// upstream: courlan/clean.py::decode_punycode
pub(super) fn decode_punycode(host: &str) -> Cow<'_, str> {
    if !host.contains("xn--") {
        return Cow::Borrowed(host);
    }
    let parts: Vec<Cow<str>> = host
        .split('.')
        .map(|part| {
            if lower(part).starts_with("xn--") {
                decode_label(part).map_or(Cow::Borrowed(part), Cow::Owned)
            } else {
                Cow::Borrowed(part)
            }
        })
        .collect();
    Cow::Owned(parts.join("."))
}

// upstream: courlan/clean.py::normalize_part
fn normalize_part(part: &str) -> String {
    quote(part, "/%!=:,-")
}

// upstream: courlan/clean.py::normalize_fragment (language=None)
fn normalize_fragment(fragment: &str) -> String {
    let fragment = if !fragment.contains('=') {
        Cow::Borrowed(fragment)
    } else if fragment.contains('&') {
        Cow::Owned(clean_query(fragment))
    } else if is_tracker(fragment) {
        Cow::Borrowed("")
    } else {
        Cow::Borrowed(fragment)
    };
    normalize_part(&fragment)
}

/// The scheme, the netloc and the host with its port of `parsed`, normalized.
// upstream: courlan/clean.py::normalize_netloc_parts
fn normalize_netloc_parts(parsed: &SplitResult) -> (String, String) {
    let (userinfo, hostport) = parsed
        .netloc
        .rsplit_once('@')
        .map_or(("", parsed.netloc.as_str()), |(userinfo, hostport)| {
            (userinfo, hostport)
        });
    let hostport = lower(hostport);
    // split before the punycode decoding (`xn--n3h:8080`); an empty port is dropped
    let (host, port) = split_port(&hostport);
    // `str(int(port))` as text: ":0443" and ":443" are one port, and a port of any length is kept
    // deviation: D-36
    let port = match port.trim_start_matches('0') {
        "" if port.is_empty() => "",
        "" => "0",
        digits => digits,
    };
    let bracketed_ip = host
        .strip_prefix('[')
        .and_then(|rest| rest.strip_suffix(']'))
        .and_then(canonical_ip);
    let host = match bracketed_ip {
        Some(ip) => format!("[{ip}]"),
        None => decode_punycode(&strip_trailing_dot(host)).into_owned(),
    };
    let scheme = lower(&parsed.scheme);
    let default_port = match scheme.as_str() {
        "http" => "80",
        "https" => "443",
        _ => "",
    };
    // only the default port of the scheme goes
    let hostport = if port.is_empty() || port == default_port {
        host
    } else {
        format!("{host}:{port}")
    };
    let netloc = if userinfo.is_empty() {
        hostport
    } else {
        format!("{userinfo}@{hostport}")
    };
    (scheme, netloc)
}

// upstream: courlan/clean.py::PATH1
fn collapse_slashes(path: &str) -> String {
    let mut collapsed = String::with_capacity(path.len());
    for c in path.chars() {
        if c != '/' || !collapsed.ends_with('/') {
            collapsed.push(c);
        }
    }
    collapsed
}

/// Drops leading `/..` segments, each ending the text or followed by `/`.
// Python's `^(?:/\.\.(?![^/]))+` has a lookahead; it is the next character here.
// upstream: courlan/clean.py::PATH2
fn strip_leading_parent_segments(path: &str) -> &str {
    let mut rest = path;
    while let Some(after) = rest.strip_prefix("/..") {
        if !after.is_empty() && !after.starts_with('/') {
            break;
        }
        rest = after;
    }
    rest
}

/// The normalized URL of `parsed`: lowercase scheme and host, decoded punycode, no default port of the
/// scheme, a clean path, query and fragment; a root path goes when nothing follows it.
// upstream: courlan/clean.py::normalize_url (strict=False, language=None, trailing_slash=True)
// upstream: courlan/clean.py::rebuild_url
pub fn normalize_url(parsed: &SplitResult) -> String {
    let (scheme, netloc) = normalize_netloc_parts(parsed);
    let mut path = normalize_part(strip_leading_parent_segments(&collapse_slashes(
        &parsed.path,
    )));
    let query = clean_query(&parsed.query);
    let fragment = normalize_fragment(&parsed.fragment);
    if !query.is_empty() && path.is_empty() {
        path = "/".to_owned();
    } else if path == "/" && query.is_empty() && fragment.is_empty() {
        path.clear();
    }
    urlunsplit(&SplitResult {
        scheme,
        netloc,
        path,
        query,
        fragment,
    })
}
