//! `courlan/hosts.py`: host helpers shared by `clean` and `urlutils` (`courlan.rs`), and the registrable domain of `extract_domain`.

use std::borrow::Cow;

use psl::{List, Psl, Type};

use crate::pyidna::{punycode_decode, punycode_encode, to_ascii};
use crate::pystr::{is_all_printable, lower};
use crate::pyurl::{is_python_ipv4, is_python_ipv6};

/// The longest label, in characters, that `get_registrable_domain` punycodes for the lookup. A longer
/// label has an `xn--` form past the 63-byte label limit, so only a wildcard rule can match it and its
/// text does not matter; the cap skips an encode whose result cannot match a suffix rule (reasoned, not
/// measured).
const MAX_ENCODED_LABEL_CHARS: usize = 59;

/// The text of `str(ipaddress.ip_address(candidate))`; `None` where Python raises `ValueError`.
///
/// An IPv6 scope id is kept as written.
// upstream: courlan/hosts.py::_canonical_ip
pub(crate) fn canonical_ip(candidate: &str) -> Option<String> {
    if is_python_ipv4(candidate) {
        // an accepted IPv4 text has no leading zero, so it is its own canonical form
        return Some(candidate.to_owned());
    }
    if !is_python_ipv6(candidate) {
        return None;
    }
    let (address, scope_id) = match candidate.split_once('%') {
        Some((address, scope_id)) => (address, Some(scope_id)),
        None => (candidate, None),
    };
    let ip: std::net::Ipv6Addr = address.parse().ok()?;
    Some(match scope_id {
        Some(scope_id) => format!("{ip}%{scope_id}"),
        None => ip.to_string(),
    })
}

/// `hostport` split into its host and a trailing decimal port; no port or a malformed netloc such as
/// `x:80:80` gives the whole text and an empty port, and an empty port gives the host and an empty port.
// upstream: courlan/hosts.py::_split_port
pub(crate) fn split_port(hostport: &str) -> (&str, &str) {
    let Some((host, port)) = hostport.rsplit_once(':') else {
        return (hostport, "");
    };
    if (host.contains(':') && !host.ends_with(']')) || !port.bytes().all(|b| b.is_ascii_digit()) {
        return (hostport, "");
    }
    (host, port)
}

/// `label` as it is looked up: a non-ASCII label is `xn--` and its raw punycode.
// upstream: courlan/hosts.py::_ascii_label
pub(crate) fn ascii_label(label: &str) -> String {
    if label.is_ascii() {
        return label.to_owned();
    }
    format!("xn--{}", punycode_encode(label))
}

/// Whether `text.encode("idna")` succeeds: every label, after one empty trailing label, is 1 to 63 bytes in
/// its `ToASCII` form. The dot characters of RFC 3490 split the text.
// deviation: D-16: nameprep is not applied
// upstream: cpython Lib/encodings/idna.py::Codec.encode
fn encodes_as_idna(text: &str) -> bool {
    let mut labels: Vec<&str> = text
        .split(['.', '\u{3002}', '\u{FF0E}', '\u{FF61}'])
        .collect();
    if labels.last().is_some_and(|label| label.is_empty()) {
        labels.pop();
    }
    labels.into_iter().all(|label| to_ascii(label).is_some())
}

/// `label` decoded when it is an `xn--` label that survives the checks of `_unicode_label`: the idna
/// encoder accepts the text, the text is printable and it encodes back to `label`.
///
/// An overflowing punycode position keeps the label where upstream raises `OverflowError`.
// deviation: D-17
// upstream: courlan/hosts.py::_unicode_label
fn unicode_label(label: &str) -> Cow<'_, str> {
    let decoded = label
        .strip_prefix("xn--")
        .and_then(|punycode| punycode_decode(punycode.as_bytes()))
        .filter(|decoded| encodes_as_idna(decoded))
        .filter(|decoded| is_all_printable(decoded) && ascii_label(&lower(decoded)) == label);
    decoded.map_or(Cow::Borrowed(label), Cow::Owned)
}

/// The punycode labels of a lowercased `host` decoded, for host comparisons.
// upstream: courlan/hosts.py::_unicode_host
pub(crate) fn unicode_host(host: &str) -> Cow<'_, str> {
    if !host.contains("xn--") {
        return Cow::Borrowed(host);
    }
    let labels: Vec<Cow<str>> = host.split('.').map(unicode_label).collect();
    Cow::Owned(labels.join("."))
}

/// Whether `label` is a number to an IPv4 parser: decimal digits, or `0x` and hex digits.
// upstream: courlan/hosts.py::_NUMERIC_LABEL
fn is_numeric_label(label: &str) -> bool {
    match label
        .strip_prefix("0x")
        .or_else(|| label.strip_prefix("0X"))
    {
        Some(hex) => hex.bytes().all(|b| b.is_ascii_hexdigit()),
        None => !label.is_empty() && label.bytes().all(|b| b.is_ascii_digit()),
    }
}

/// The number of labels of the ICANN public suffix at the end of `host`, a lookup form.
///
/// `psl` also knows the Private section, which courlan's data leaves out: a Private match gives up its
/// leftmost label and the rest is looked up again. A host with no ICANN rule has the implicit one-label
/// suffix.
// deviation: D-18
fn icann_suffix_labels(host: &str) -> usize {
    let mut candidate = host;
    loop {
        let Some(suffix) = List.suffix(candidate.as_bytes()) else {
            return 1;
        };
        let suffix_bytes = suffix.as_bytes();
        match suffix.typ() {
            Some(Type::Icann) => return suffix_bytes.iter().filter(|&&b| b == b'.').count() + 1,
            Some(Type::Private) => {
                let Some((_, rest)) = candidate
                    .len()
                    .checked_sub(suffix_bytes.len())
                    .and_then(|start| candidate.get(start..))
                    .and_then(|text| text.split_once('.'))
                else {
                    return 1;
                };
                candidate = rest;
            }
            None => return 1,
        }
    }
}

/// The registrable domain of `host`, an ICANN-only eTLD+1 that keeps the labels as written; a host that is
/// itself a public suffix is its own domain. `None` for an empty host, an IP literal, a single label, a
/// numeric last label or a host with an empty label.
// upstream: courlan/hosts.py::get_registrable_domain
pub(crate) fn get_registrable_domain(host: &str) -> Option<String> {
    if host.is_empty() || host.contains(':') || host.contains("..") {
        return None;
    }
    let labels: Vec<&str> = host.trim_matches('.').split('.').collect();
    let last = labels.last()?;
    if labels.len() < 2 || is_numeric_label(last) {
        return None;
    }
    let lookup: Vec<String> = labels
        .iter()
        .map(|label| {
            let lowered = lower(label);
            if label.chars().nth(MAX_ENCODED_LABEL_CHARS).is_some() {
                lowered
            } else {
                ascii_label(&lowered)
            }
        })
        .collect();
    let suffix_labels = icann_suffix_labels(&lookup.join("."));
    let domain_start = labels.len().saturating_sub(suffix_labels + 1);
    Some(labels.get(domain_start..)?.join("."))
}

#[cfg(test)]
mod tests;
