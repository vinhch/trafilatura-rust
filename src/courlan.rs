//! The URL helpers upstream takes from the courlan package: `urlutils.py` here, `filters.py` in
//! `filters`, `clean.py` in `clean` and `hosts.py` in `hosts`.

mod clean;
mod filters;
mod hosts;

pub use clean::normalize_url;
pub use filters::{is_valid_url, validate_url};

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use self::hosts::{canonical_ip, get_registrable_domain};
use crate::pyurl::{SplitResult, UrlError, join_split, urlparse, urlsplit, urlunsplit};

// The regex is a literal that compiles (`numeric_amp_regex_compiles`); `None` would leave the numeric
// ampersand references in place instead of panicking.
// upstream: courlan/urlutils.py::_NUMERIC_AMP
static NUMERIC_AMP: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"(?i)&#0*38;|&#x0*26;").ok());

/// `host` without one trailing FQDN dot, whether bare or before a port; several dots stay.
// upstream: courlan/urlutils.py::_strip_trailing_dot
fn strip_trailing_dot(host: &str) -> Cow<'_, str> {
    if let Some(stripped) = host.strip_suffix('.').filter(|_| !host.ends_with("..")) {
        return Cow::Borrowed(stripped);
    }
    if let Some((head, port)) = host.rsplit_once(':')
        && !host.contains('@')
        && let Some(stripped) = head.strip_suffix('.').filter(|_| !head.ends_with(".."))
    {
        return Cow::Owned(format!("{stripped}:{port}"));
    }
    Cow::Borrowed(host)
}

/// The registrable domain of `url`, such as `example.co.uk`; an IP literal host gives its canonical address.
/// `None` for an empty URL or where there is no domain.
// upstream: courlan/urlutils.py::extract_domain (blacklist=None) and get_tldinfo
pub fn extract_domain(url: &str) -> Option<String> {
    if url.is_empty() {
        return None;
    }
    let parsed = parse(url);
    let host = parsed
        .hostname()
        .map(|host| strip_trailing_dot(&host).into_owned());
    let host = host.as_deref().unwrap_or_default();
    // an address needs a colon or a final digit; the gate spares `canonical_ip` the common host
    if (host.contains(':') || host.ends_with(|c: char| c.is_ascii_digit()))
        && let Some(address) = canonical_ip(host)
    {
        return Some(address);
    }
    // an unbracketed IPv6 address is not in `hostname`: retry on the netloc without its userinfo
    if parsed.netloc.matches(':').nth(1).is_some() {
        let netloc_host = strip_trailing_dot(parsed.netloc.rsplit('@').next().unwrap_or_default());
        if netloc_host.matches(':').nth(1).is_some()
            && let Some(address) = canonical_ip(&netloc_host)
        {
            return Some(address);
        }
    }
    get_registrable_domain(host)
}

/// `url` split after its ampersand references are decoded: `&amp;` (exact case) first, then the numeric
/// forms of `&`. Other references stay, since a query key can spell an entity name. A URL that `urlsplit`
/// rejects gives empty parts, like a hostless URL.
// upstream: courlan/urlutils.py::_parse
fn parse(url: &str) -> SplitResult {
    let amp_decoded = url.replace("&amp;", "&");
    let text = match NUMERIC_AMP.as_ref() {
        Some(regex) => regex.replace_all(&amp_decoded, "&"),
        None => Cow::Borrowed(amp_decoded.as_str()),
    };
    urlsplit(&text, "").unwrap_or_else(|_| SplitResult {
        scheme: String::new(),
        netloc: String::new(),
        path: String::new(),
        query: String::new(),
        fragment: String::new(),
    })
}

/// Strips a URL to its scheme and host, such as `https://example.org`; empty where the URL is malformed.
// upstream: courlan/urlutils.py::get_base_url
pub fn get_base_url(url: &str) -> String {
    let parsed = parse(url);
    if parsed.scheme.is_empty() {
        return parsed.netloc;
    }
    format!("{}://{}", parsed.scheme, parsed.netloc)
}

/// Resolves a link against `baseurl`; a link to another host is kept, given the scheme of `baseurl`
/// (`http` when it has none) when it has no scheme of its own. Fails where CPython raises `ValueError`.
pub fn fix_relative_urls(baseurl: &str, url: &str) -> Result<String, UrlError> {
    BaseUrl::new(baseurl).resolve(url)
}

/// A base URL split once, to resolve many links against it.
pub(crate) struct BaseUrl<'a> {
    url: &'a str,
    parsed: Result<(SplitResult, String), UrlError>,
}

impl<'a> BaseUrl<'a> {
    pub(crate) fn new(url: &'a str) -> Self {
        Self {
            url,
            parsed: urlparse(url, ""),
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.url.is_empty()
    }

    /// [`fix_relative_urls`] of `url` against this base.
    // upstream: courlan/urlutils.py::fix_relative_urls
    pub(crate) fn resolve(&self, url: &str) -> Result<String, UrlError> {
        if url.starts_with('{') {
            return Ok(url.to_owned());
        }

        let parsed = self.parsed.as_ref().map_err(|&error| error)?;
        let base = &parsed.0;
        let mut split_url = urlsplit(url, "")?;

        if split_url.netloc != base.netloc && !split_url.netloc.is_empty() {
            if !split_url.scheme.is_empty() {
                return Ok(url.to_owned());
            }
            split_url.scheme = if base.scheme.is_empty() {
                "http".to_owned()
            } else {
                base.scheme.clone()
            };
            return Ok(urlunsplit(&split_url));
        }

        // the two early returns of `urljoin`
        if self.url.is_empty() {
            return Ok(url.to_owned());
        }
        if url.is_empty() {
            return Ok(self.url.to_owned());
        }
        Ok(join_split(parsed, url, split_url))
    }
}

#[cfg(test)]
mod tests;
