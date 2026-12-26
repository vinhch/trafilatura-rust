use super::*;
use crate::cancel::CheckTrip;
use crate::test_rng::Xorshift;

const ALPHABET: [char; 5] = ['a', 'b', ' ', '\n', 'é'];

fn random_text(rng: &mut Xorshift, max_chars: u64) -> String {
    let len = rng.below(max_chars + 1);
    (0..len)
        .map(|_| ALPHABET[rng.below(ALPHABET.len() as u64) as usize])
        .collect()
}

#[test]
fn contained_matches_contains() {
    let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15);
    for case in 0..5_000 {
        let haystack = random_text(&mut rng, 200);
        let owned: Vec<String> = (0..rng.below(21))
            .map(|_| random_text(&mut rng, 6))
            .collect();
        let needles: Vec<&str> = owned.iter().map(String::as_str).collect();
        let expected: Vec<bool> = needles
            .iter()
            .map(|needle| !needle.is_empty() && haystack.contains(needle))
            .collect();
        let found = contained(&haystack, &needles, &Call::default()).unwrap();
        assert_eq!(found, expected, "case {case}: {haystack:?} {needles:?}");
    }
}

#[test]
fn contained_nested_needles_stay_linear() {
    let m = 800;
    let mut owned: Vec<String> = (1..=m).map(|j| "a".repeat(j)).collect();
    owned.extend((1..=m).map(|i| format!("{}{}", "b".repeat(i), "a".repeat(m))));
    let needles: Vec<&str> = owned.iter().map(String::as_str).collect();
    let haystack = "a".repeat(1_000_000);
    let trip = CheckTrip::counting();
    let call = Call::default().trip(&trip);
    let found = contained(&haystack, &needles, &call).unwrap();
    assert_eq!(found.iter().filter(|&&hit| hit).count(), m);
    assert!(found.iter().take(m).all(|&hit| hit));
    let needle_bytes: usize = needles.iter().map(|needle| needle.len()).sum();
    let limit = (haystack.len() + needle_bytes) / CHECK_INTERVAL + 2;
    assert!(
        trip.checks() <= limit,
        "{} checks, limit {limit}",
        trip.checks()
    );
}

#[test]
fn contained_checks_the_call() {
    let trip = CheckTrip::at(1);
    let call = Call::default().trip(&trip);
    let result = contained(&"a".repeat(1_000), &["aa"], &call);
    assert_eq!(result, Err(ExtractError::Cancelled));
}
