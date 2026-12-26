use std::fmt::Write as _;

use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest};
use charset_norm::unicode as properties;

use super::char_cases::{ASSIGNED, PROPERTIES_BLAKE2B};

/// Every code point the oracle's Unicode assigns reads the same in `charset-norm` as in
/// charset_normalizer. A mismatch after a `charset-norm` (or its `unicode-general-category` or
/// `unicode_names2`, which the lock file alone holds), toolchain or oracle Python change means D-40
/// needs a new comparison.
#[test]
fn character_properties_match_charset_normalizer() {
    let mut digest = Blake2b::<U16>::new();
    let mut row = String::new();
    for c in ASSIGNED
        .iter()
        .flat_map(|&(start, end)| start..=end)
        .filter_map(char::from_u32)
    {
        let flags = properties::character_flags(c);
        let accented_latin = properties::LATIN | properties::ACCENTUATED;
        let base = if flags & accented_latin == accented_latin {
            properties::remove_accent(c)
        } else {
            c
        };
        row.clear();
        write!(
            row,
            "{:x} {} {} {} {} {} {flags} {} {:x}",
            u32::from(c),
            properties::category(c),
            u8::from(properties::is_space(c)),
            u8::from(properties::is_digit(c)),
            u8::from(c.is_uppercase()),
            u8::from(c.is_lowercase()),
            properties::unicode_range(c).unwrap_or("-"),
            u32::from(base),
        )
        .unwrap();
        for lower in c.to_lowercase() {
            write!(row, " {:x}", u32::from(lower)).unwrap();
        }
        row.push('\n');
        digest.update(row.as_bytes());
    }
    let digest: [u8; 16] = digest.finalize().into();
    assert_eq!(digest, PROPERTIES_BLAKE2B);

    // deviation: D-40
    // Fails when an accepted difference stops differing: CPython has U+0295 lowercase and U+1171E Mn.
    assert!(!'\u{295}'.is_lowercase());
    assert_eq!(properties::category('\u{1171E}'), "Mc");
}
