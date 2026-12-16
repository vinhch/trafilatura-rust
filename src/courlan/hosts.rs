//! `courlan/hosts.py`: host helpers shared by `clean` and `filters`.

use crate::pyurl::{is_python_ipv4, is_python_ipv6};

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

/// `hostport` split into its host and a trailing decimal port; no port, an empty port or a malformed
/// netloc such as `x:80:80` gives the whole text and an empty port.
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
