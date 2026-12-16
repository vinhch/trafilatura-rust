use std::time::{Duration, Instant};

use super::get_registrable_domain;
use crate::courlan::clean::decode_punycode;
use crate::pyurl::cases::{
    DECODE_PUNYCODE_NAMEPREP_CASES, DECODE_PUNYCODE_RAISES, DECODE_PUNYCODE_SHRINK_CASES,
    REGISTRABLE_CASES,
};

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

// Hang guard only, the 10 s floor: it checks the answer and the time bound, and would not fail if the
// 59-character cap were removed, since `punycode_encode` is O(n log n).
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
    // oracle: courlan.hosts.get_registrable_domain("é.com")[1] == "é.com"
    assert_eq!(
        get_registrable_domain("\u{e9}.com").as_deref(),
        Some("\u{e9}.com")
    );
    assert!(elapsed < LONG_LABEL_GUARD);
}

// deviation: D-17: upstream raises `OverflowError` for these labels; the port keeps them.
#[test]
fn decode_punycode_overflowing_position_keeps_label() {
    assert!(!DECODE_PUNYCODE_RAISES.is_empty());
    for &label in DECODE_PUNYCODE_RAISES {
        assert_eq!(decode_punycode(label), label, "decode_punycode({label:?})");
    }
}

// deviation: D-16: the port runs no nameprep, so it decodes these labels, which courlan keeps (the
// second column) because nameprep rejects their text.
#[test]
fn decode_punycode_nameprep_inputs_follow_d16() {
    assert!(!DECODE_PUNYCODE_NAMEPREP_CASES.is_empty());
    for &(host, upstream, ported) in DECODE_PUNYCODE_NAMEPREP_CASES {
        assert_eq!(upstream, host, "courlan keeps {host:?}");
        assert_eq!(decode_punycode(host), ported, "decode_punycode({host:?})");
    }
}

// deviation: D-16: nameprep deletes the sixty U+034F of the label, so courlan decodes it; the port
// encodes without nameprep, gets 64 bytes or more and keeps the label.
#[test]
fn decode_punycode_nameprep_deletion_keeps_label() {
    assert!(!DECODE_PUNYCODE_SHRINK_CASES.is_empty());
    for &(host, upstream) in DECODE_PUNYCODE_SHRINK_CASES {
        assert_ne!(upstream, host, "courlan decodes {host:?}");
        assert_eq!(decode_punycode(host), host, "decode_punycode({host:?})");
    }
}

// The measure behind D-18, not a table: it reads the files `tools/parity/parity/gen_psl_measure.py` writes
// to `COURLAN_MEASURE_DIR` and returns at once when the variable is unset (CI has no measure files).
// Regenerate the count when `psl` moves; D-18 states it with the `psl` release. Ignored in a normal run;
// run it on purpose with `COURLAN_MEASURE_DIR=.temp/psl-measure cargo nextest run --locked --all-features
// --lib --run-ignored all registrable_domain_agrees_with_courlan_on_every_rule`.
const MEASURED_DIFFERENCES: usize = 12;

#[test]
#[ignore = "measure: set COURLAN_MEASURE_DIR, see tools/parity/parity/gen_psl_measure.py"]
fn registrable_domain_agrees_with_courlan_on_every_rule() {
    let Some(dir) = std::env::var_os("COURLAN_MEASURE_DIR") else {
        return;
    };
    let path = std::path::Path::new(&dir).join("hosts.tsv");
    let rows = std::fs::read_to_string(&path).expect("hosts.tsv is readable");
    let mut hosts = 0usize;
    let mut differences = 0usize;
    for row in rows.lines() {
        let (host, upstream) = row.split_once('\t').expect("a row has a tab");
        hosts += 1;
        let ported = get_registrable_domain(host);
        let upstream = (!upstream.is_empty()).then_some(upstream);
        if ported.as_deref() != upstream {
            differences += 1;
            println!("DIFF\t{host}\t{upstream:?}\t{ported:?}");
        }
    }
    println!("MEASURE hosts={hosts} differences={differences}");
    assert!(hosts > 0, "{path:?} has no rows");
    assert_eq!(
        differences, MEASURED_DIFFERENCES,
        "D-18: reclassify the differences listed above and update MEASURED_DIFFERENCES when psl moves"
    );
}
