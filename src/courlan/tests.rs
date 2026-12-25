use super::{
    NUMERIC_AMP, clean, extract_domain, fix_relative_urls, get_base_url, is_valid_url,
    normalize_url, strip_trailing_dot, validate_url,
};
use crate::pyurl::cases::{
    CLEAN_QUERY_CASES, COURLAN_CASES, DECODE_PUNYCODE_CASES, EXTRACT_DOMAIN_CASES,
    NORMALIZE_URL_CASES, VALIDATE_URL_CASES,
};
use crate::pyurl::urlsplit;
use crate::utils::safe_relative_url;

#[test]
fn courlan_matches_upstream() {
    for &(baseurl, url, base_expected, relative_expected) in COURLAN_CASES {
        let shown: String = url.chars().take(40).collect();
        assert_eq!(
            get_base_url(url),
            base_expected,
            "get_base_url({shown:?}..)"
        );
        assert_eq!(
            fix_relative_urls(baseurl, url).ok().as_deref(),
            relative_expected,
            "fix_relative_urls({baseurl:?}, {shown:?}..)"
        );
        assert_eq!(
            safe_relative_url(baseurl, url),
            relative_expected.unwrap_or(""),
            "safe_relative_url({baseurl:?}, {shown:?}..)"
        );
    }
}

fn shown(text: &str) -> String {
    text.chars().take(40).collect()
}

#[test]
fn validate_url_matches_upstream() {
    assert!(!VALIDATE_URL_CASES.is_empty());
    for &(url, expected) in VALIDATE_URL_CASES {
        let validated = validate_url(url);
        assert_eq!(
            validated.is_some(),
            expected,
            "validate_url({:?}..)",
            shown(url)
        );
        assert_eq!(
            is_valid_url(url),
            expected,
            "is_valid_url({:?}..)",
            shown(url)
        );
        if expected {
            assert_eq!(validated, urlsplit(url, "").ok(), "{:?}..", shown(url));
        }
    }
}

#[test]
fn normalize_url_matches_upstream() {
    assert!(!NORMALIZE_URL_CASES.is_empty());
    for &(url, expected) in NORMALIZE_URL_CASES {
        let Ok(parsed) = urlsplit(url, "") else {
            panic!("urlsplit({:?}..) raises", shown(url));
        };
        assert_eq!(
            normalize_url(&parsed),
            expected,
            "normalize_url(urlsplit({:?}..))",
            shown(url)
        );
    }
}

#[test]
fn clean_query_matches_upstream() {
    assert!(!CLEAN_QUERY_CASES.is_empty());
    for &(query, expected) in CLEAN_QUERY_CASES {
        assert_eq!(
            clean::clean_query(query),
            expected,
            "clean_query({:?}..)",
            shown(query)
        );
    }
}

#[test]
fn decode_punycode_matches_upstream() {
    assert!(!DECODE_PUNYCODE_CASES.is_empty());
    for &(host, expected) in DECODE_PUNYCODE_CASES {
        assert_eq!(
            clean::decode_punycode(host),
            expected,
            "decode_punycode({:?}..)",
            shown(host)
        );
    }
}

#[test]
fn extract_domain_matches_upstream() {
    assert!(!EXTRACT_DOMAIN_CASES.is_empty());
    for &(url, expected) in EXTRACT_DOMAIN_CASES {
        assert_eq!(
            extract_domain(url).as_deref(),
            expected,
            "extract_domain({:?}..)",
            shown(url)
        );
    }
}

#[test]
fn numeric_amp_regex_compiles() {
    assert!(NUMERIC_AMP.is_some());
}

// deviation: D-36
#[test]
fn normalize_url_port_over_the_python_digit_limit_is_normalized() {
    let zeros = "0".repeat(4299);
    for (port, expected) in [
        ("80", "http://example.org"),
        ("81", "http://example.org:81"),
    ] {
        let url = format!("http://example.org:{zeros}{port}");
        let Ok(parsed) = urlsplit(&url, "") else {
            panic!("urlsplit raises for a port of {} digits", zeros.len() + 2);
        };
        assert_eq!(normalize_url(&parsed), expected, "port {zeros}{port}");
    }
}

#[test]
fn strip_trailing_dot_drops_one_dot_before_a_port() {
    // oracle: scripts/oracle.sh 'from courlan.urlutils import _strip_trailing_dot as f; print(f(host))'
    // and normalize_url("http://a.:b/") is "http://a:b"
    for (host, expected) in [
        ("a.:b", "a:b"),
        ("a.:80", "a:80"),
        ("a.", "a"),
        ("a..:80", "a..:80"),
        ("u@a.:80", "u@a.:80"),
    ] {
        assert_eq!(strip_trailing_dot(host), expected, "{host:?}");
    }
}
