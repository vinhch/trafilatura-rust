use std::time::{Duration, Instant};

use super::*;
use crate::courlan::normalize_url;
use crate::pyurl::cases::{DECODE_PUNYCODE_CASES, DECODE_PUNYCODE_RAISES};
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
    // oracle: encodings.idna.ToASCII raises on "Xn--é", "" and "a" * 64, returns b"abc" for "abc"
    assert_eq!(to_ascii("Xn--\u{E9}"), None);
    assert_eq!(to_ascii("abc").as_deref(), Some("abc"));
    assert_eq!(to_ascii(""), None);
    assert_eq!(to_ascii(&"a".repeat(64)), None);
}

/// `xn--` and the punycode of the code points from [`FIRST_CODE_POINT`] up, written in that order and
/// listed in descending order: each one is inserted at the front of the decoded text, the worst case of
/// the insert-per-code-point decode that `reference_punycode_decode` keeps; the Fenwick decode costs the
/// same for any order. Stops at `byte_limit` bytes; returns the label and how many code points it holds.
/// The label is written with the encoder's own helpers in linear time, so building a multi-megabyte input
/// does not dominate the measurement.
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

// Hang guard of the long-label tests: the 10 s floor, above ten times the slowest local run, 0.15 s
// (the TIMING lines). Courlan functions take no `Call`, and the decode and the encode of one long
// label are O(n log n), reasoned from their loops. The label is rejected by the validator before the
// re-encode in the first test; the segmented test passes it per segment, so the re-encode of the whole
// text runs.
const LONG_LABEL_GUARD: Duration = Duration::from_secs(10);
const LONG_LABEL_BYTES: usize = 1_000_000;
const HUGE_LABEL_BYTES: usize = 5_000_000;

fn assert_long_label_terminates_in_bound(name: &str, byte_limit: usize) {
    let (label, count) = descending_label(byte_limit, u64::MAX);
    assert!(label.len() >= byte_limit);
    let Ok(parsed) = urlsplit(&format!("http://{label}.com/"), "") else {
        panic!("urlsplit raises on the long label");
    };
    let started = Instant::now();
    let normalized = normalize_url(&parsed);
    let elapsed = started.elapsed();
    println!(
        "TIMING {name}: {elapsed:?} ({count} code points, {} bytes)",
        label.len()
    );
    assert_eq!(normalized, format!("http://{label}.com"));
    assert!(elapsed < LONG_LABEL_GUARD);
}

#[test]
fn unicode_host_long_xn_label_terminates_in_bound() {
    assert_long_label_terminates_in_bound(
        "unicode_host_long_xn_label_terminates_in_bound",
        LONG_LABEL_BYTES,
    );
}

#[test]
fn unicode_host_long_xn_label_decode_terminates_in_bound() {
    assert_long_label_terminates_in_bound(
        "unicode_host_long_xn_label_decode_terminates_in_bound",
        HUGE_LABEL_BYTES,
    );
}

/// The pass per distinct code point that `punycode_encode` used before the Fenwick tree, kept as the
/// reference of `fenwick_encode_equals_the_pass_per_code_point`.
fn reference_punycode_encode(text: &str) -> String {
    let code_points: Vec<u64> = text.chars().map(|c| u64::from(u32::from(c))).collect();
    let mut output: String = text.chars().filter(char::is_ascii).collect();
    let basic_count = count(output.len());
    if basic_count > 0 {
        output.push('-');
    }
    let total = count(code_points.len());
    let mut handled = basic_count;
    let mut code = INITIAL_N;
    let mut delta = 0_u64;
    let mut bias = INITIAL_BIAS;
    while handled < total {
        let Some(next) = code_points.iter().copied().filter(|&c| c >= code).min() else {
            break;
        };
        delta += (next - code) * (handled + 1);
        code = next;
        for &c in &code_points {
            if c < code {
                delta += 1;
            } else if c == code {
                push_generalized_number(&mut output, delta, bias);
                bias = adapt(delta, handled == basic_count, handled + 1);
                delta = 0;
                handled += 1;
            }
        }
        delta += 1;
        code += 1;
    }
    output
}

/// A fixed-seed xorshift64 generator.
struct Xorshift(u64);

impl Xorshift {
    fn next(&mut self) -> u64 {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0
    }

    fn below(&mut self, bound: u64) -> u64 {
        self.next() % bound
    }
}

fn random_text(rng: &mut Xorshift, len: u64) -> String {
    // a small pool makes duplicates, a wide range makes distinct code points
    let pool: Vec<char> = (0..1 + rng.below(8))
        .filter_map(|_| char::from_u32(0x80 + u32::try_from(rng.below(0x10_FF80)).ok()?))
        .collect();
    (0..len)
        .filter_map(|_| match rng.below(4) {
            0 => char::from_u32(u32::try_from(rng.below(0x80)).ok()?),
            1 => pool
                .get(usize::try_from(rng.below(count(pool.len()).max(1))).ok()?)
                .copied(),
            2 => char::from_u32(0x80 + u32::try_from(rng.below(0x400)).ok()?),
            _ => char::from_u32(0x80 + u32::try_from(rng.below(0x10_FF80)).ok()?),
        })
        .collect()
}

#[test]
fn fenwick_encode_equals_the_pass_per_code_point() {
    let ascending: String = ('\u{100}'..'\u{300}').collect();
    let descending: String = ('\u{100}'..'\u{300}').rev().collect();
    let mut inputs = vec![
        String::new(),
        "abc".to_owned(),
        "-".to_owned(),
        "\u{E9}".to_owned(),
        "\u{10FFFF}".to_owned(),
        "\u{E9}".repeat(500),
        "ab\u{E9}\u{E9}cd\u{E9}".to_owned(),
        "m\u{FC}nchen".to_owned(),
        ascending,
        descending,
        // a large count of handled characters and the highest code point: the biggest deltas
        format!("{}\u{10FFFF}{}\u{80}", "a".repeat(5000), "b".repeat(5000)),
        format!("\u{10FFFF}{}\u{10FFFE}", "\u{80}".repeat(3000)),
    ];
    let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15);
    for round in 0..4000 {
        let len = if round % 100 == 0 { 300 } else { rng.below(40) };
        inputs.push(random_text(&mut rng, len));
    }
    for text in &inputs {
        let shown: String = text.chars().take(30).collect();
        assert_eq!(
            punycode_encode(text),
            reference_punycode_encode(text),
            "punycode_encode of {shown:?}.."
        );
    }
}

// Hang guard: 40,000 segments of 25 code points joined by U+3002, 1,000,000 code points of which about
// 40,000 are distinct, 3.3 MB. The pass per distinct code point takes 73.6 s here in the dev profile
// (7 times the guard), the Fenwick encode 0.4 s. Each segment passes the validator, so the whole decoded text is encoded again to compare it
// with the label.
#[test]
fn unicode_host_segmented_xn_label_terminates_in_bound() {
    let pool = 40_000;
    let segments: Vec<String> = (0..40_000_u32)
        .map(|segment| {
            (0..25)
                .filter_map(|offset| char::from_u32(0x2_0000 + (segment * 25 + offset) % pool))
                .collect()
        })
        .collect();
    let text = segments.join("\u{3002}");
    let started = Instant::now();
    let label = format!("{ACE_PREFIX}{}", punycode_encode(&text));
    println!(
        "TIMING unicode_host_segmented_xn_label_terminates_in_bound encode: {:?} ({} bytes)",
        started.elapsed(),
        label.len()
    );
    let Ok(parsed) = urlsplit(&format!("http://{label}.com/"), "") else {
        panic!("urlsplit raises on the segmented label");
    };
    let started = Instant::now();
    let normalized = normalize_url(&parsed);
    let elapsed = started.elapsed();
    println!("TIMING unicode_host_segmented_xn_label_terminates_in_bound: {elapsed:?}");
    assert_eq!(normalized, format!("http://{text}.com"));
    assert!(elapsed < LONG_LABEL_GUARD);
}

/// The decode that inserts into a `Vec<char>` at each position, kept as the reference of
/// `fenwick_decode_equals_the_insert_loop`.
fn reference_punycode_decode(encoded: &[u8]) -> Option<String> {
    let (base, extended) = match encoded.iter().rposition(|&byte| byte == b'-') {
        Some(delimiter) => {
            let (base, rest) = encoded.split_at_checked(delimiter)?;
            (base, rest.get(1..)?)
        }
        None => (&[][..], encoded),
    };
    if !base.is_ascii() {
        return None;
    }
    let mut text: Vec<char> = base.iter().map(|&byte| char::from(byte)).collect();
    let mut code = INITIAL_N;
    let mut next_pos = 0_u64;
    let mut bias = INITIAL_BIAS;
    let mut start = 0;
    while start < extended.len() {
        let (end, delta) = decode_generalized_number(extended, start, bias)?;
        let pos = next_pos.checked_add(delta)?;
        let slots = count(text.len()) + 1;
        code = code.checked_add(pos / slots)?;
        if code > MAX_CODE_POINT {
            return None;
        }
        let index = usize::try_from(pos % slots).ok()?;
        text.insert(index, char::from_u32(u32::try_from(code).ok()?)?);
        next_pos = count(index) + 1;
        bias = adapt(delta, start == 0, count(text.len()));
        start = end;
    }
    Some(text.into_iter().collect())
}

fn assert_decode_equals_reference(encoded: &[u8]) {
    let shown: String = String::from_utf8_lossy(encoded).chars().take(40).collect();
    assert_eq!(
        punycode_decode(encoded),
        reference_punycode_decode(encoded),
        "punycode_decode of {shown:?}.."
    );
}

#[test]
fn fenwick_decode_equals_the_insert_loop() {
    let ascending: String = ('\u{100}'..'\u{300}').collect();
    let descending: String = ('\u{100}'..'\u{300}').rev().collect();
    let mut texts = vec![
        "abc".to_owned(),
        "-".to_owned(),
        "\u{E9}".to_owned(),
        "\u{10FFFF}".to_owned(),
        "\u{E9}".repeat(500),
        "ab\u{E9}\u{E9}cd\u{E9}".to_owned(),
        "m\u{FC}nchen".to_owned(),
        // inserts at the front, in the middle and at the end
        "\u{E9}abc".to_owned(),
        "ab\u{E9}cd".to_owned(),
        "abc\u{E9}".to_owned(),
        "\u{E9}ab\u{FC}cd\u{FD}".to_owned(),
        ascending,
        descending,
        format!("{}\u{10FFFF}{}\u{80}", "a".repeat(5000), "b".repeat(5000)),
        format!("\u{10FFFF}{}\u{10FFFE}", "\u{80}".repeat(3000)),
    ];
    let mut rng = Xorshift(0x2545_F491_4F6C_DD1D);
    for round in 0..4000 {
        let len = if round % 100 == 0 { 300 } else { rng.below(40) };
        texts.push(random_text(&mut rng, len));
    }
    for text in &texts {
        assert_decode_equals_reference(punycode_encode(text).as_bytes());
    }
    // empty, delimiter only, trailing delimiter, bad digits, a non-ASCII base
    for encoded in [
        "", "-", "--", "abc-", "-abc", "a-b-c", "a!", "\u{E9}-a", "a-\u{E9}", "zz", "9", "a-9",
    ] {
        assert_decode_equals_reference(encoded.as_bytes());
    }
    for &label in DECODE_PUNYCODE_RAISES {
        assert_decode_equals_reference(label.trim_start_matches("xn--").as_bytes());
    }
    for &(host, _) in DECODE_PUNYCODE_CASES {
        for label in host.split(['.', ':']) {
            if let Some(encoded) = label.strip_prefix(ACE_PREFIX) {
                assert_decode_equals_reference(encoded.as_bytes());
            }
        }
    }
    // random digit strings: most are rejected, some decode
    let digits = b"abcdefghijklmnopqrstuvwxyz0123456789-ABCZ";
    for _ in 0..4000 {
        let len = rng.below(30);
        let encoded: Vec<u8> = (0..len)
            .filter_map(|_| digits.get(usize::try_from(rng.below(count(digits.len()))).ok()?))
            .copied()
            .collect();
        assert_decode_equals_reference(&encoded);
    }
}
