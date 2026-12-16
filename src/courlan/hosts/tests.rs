use std::time::{Duration, Instant};

use super::get_registrable_domain;
use crate::pyurl::cases::REGISTRABLE_CASES;

#[test]
fn registrable_domain_matches_upstream() {
    assert!(!REGISTRABLE_CASES.is_empty());
    for &(host, expected) in REGISTRABLE_CASES {
        let shown: String = host.chars().take(40).collect();
        assert_eq!(
            get_registrable_domain(host).as_deref(),
            expected,
            "get_registrable_domain({shown:?}..)"
        );
    }
}

// Hang guard, the 10 s floor. Without the 59-character cap the label is punycoded, which is quadratic in its
// distinct code points.
const LONG_LABEL_GUARD: Duration = Duration::from_secs(10);

#[test]
fn registrable_domain_long_non_ascii_label_is_not_encoded() {
    let label: String = (0x100u32..)
        .filter_map(char::from_u32)
        .take(200_000)
        .collect();
    let host = format!("{label}.com");
    let started = Instant::now();
    let domain = get_registrable_domain(&host);
    let elapsed = started.elapsed();
    println!("TIMING registrable_domain_long_non_ascii_label_is_not_encoded: {elapsed:?}");
    assert_eq!(domain.as_deref(), Some(host.as_str()));
    assert_eq!(
        get_registrable_domain("\u{e9}.com").as_deref(),
        Some("\u{e9}.com")
    );
    assert!(elapsed < LONG_LABEL_GUARD);
}
