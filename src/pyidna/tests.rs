use std::time::{Duration, Instant};

use super::*;
use crate::courlan::normalize_url;
use crate::pyurl::urlsplit;

/// The first code point of `descending_label`, the start of the astral plane: no surrogate on the way.
const FIRST_CODE_POINT: u64 = 0x1_0000;

// The guard that skips the encode for 60 code points or more must give what the encode and the length
// check give: `xn--` and the punycode of a label are 64 bytes or more past 59 code points.
#[test]
fn to_ascii_length_guard_matches_the_encoded_length() {
    for count in 1..=70 {
        for text in [
            "\u{E9}".repeat(count),
            format!("{}\u{E9}", "a".repeat(count - 1)),
        ] {
            let encoded = format!("{ACE_PREFIX}{}", punycode_encode(&text));
            assert_eq!(
                to_ascii(&text),
                (encoded.len() < MAX_ENCODED_LABEL_BYTES).then_some(encoded),
                "to_ascii of {count} code points"
            );
        }
    }
}

#[test]
fn to_ascii_refuses_an_ace_prefixed_label_and_keeps_an_ascii_one() {
    assert_eq!(to_ascii("Xn--\u{E9}"), None);
    assert_eq!(to_ascii("abc").as_deref(), Some("abc"));
    assert_eq!(to_ascii(""), None);
    assert_eq!(to_ascii(&"a".repeat(64)), None);
}

/// `xn--` and the punycode of the code points from [`FIRST_CODE_POINT`] up, written in that order and
/// listed in descending order: each one is inserted at the front of the decoded text, the worst case of
/// `punycode_decode`. Stops at `byte_limit` bytes; returns the label and how many code points it holds.
/// `punycode_encode` is quadratic in these distinct code points, so the label is written with its own
/// helpers in linear time.
fn descending_label(byte_limit: usize, max_count: u64) -> (String, u64) {
    let mut output = String::from(ACE_PREFIX);
    let mut bias = INITIAL_BIAS;
    let mut count = 0;
    while count < max_count && output.len() < byte_limit {
        count += 1;
        let delta = if count == 1 {
            FIRST_CODE_POINT - INITIAL_N
        } else {
            count - 1
        };
        push_generalized_number(&mut output, delta, bias);
        bias = adapt(delta, count == 1, count);
    }
    (output, count)
}

#[test]
fn descending_label_is_what_punycode_encode_writes() {
    let (label, count) = descending_label(usize::MAX, 300);
    let text: String = (FIRST_CODE_POINT..FIRST_CODE_POINT + count)
        .rev()
        .filter_map(|code| char::from_u32(u32::try_from(code).ok()?))
        .collect();
    assert_eq!(count, 300);
    assert_eq!(label, format!("{ACE_PREFIX}{}", punycode_encode(&text)));
}

// Hang guard: 30 s, ten times the 2.8 s this test took in a local run (above the 10 s floor).
// Courlan functions take no `Call`, and the decode of one long label is quadratic. The validator rejects the decoded text before it is encoded, which would be quadratic too.
const LONG_LABEL_GUARD: Duration = Duration::from_secs(30);
const LONG_LABEL_BYTES: usize = 1_000_000;

#[test]
fn unicode_host_long_xn_label_terminates_in_bound() {
    let (label, count) = descending_label(LONG_LABEL_BYTES, u64::MAX);
    assert!(label.len() >= LONG_LABEL_BYTES);
    let Ok(parsed) = urlsplit(&format!("http://{label}.com/"), "") else {
        panic!("urlsplit raises on the long label");
    };
    let started = Instant::now();
    let normalized = normalize_url(&parsed);
    let elapsed = started.elapsed();
    println!(
        "TIMING unicode_host_long_xn_label_terminates_in_bound: {elapsed:?} ({count} code points, {} bytes)",
        label.len()
    );
    assert_eq!(normalized, format!("http://{label}.com"));
    assert!(elapsed < LONG_LABEL_GUARD);
}
