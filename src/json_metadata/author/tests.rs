use super::*;
use crate::test_rng::Xorshift;

/// The body of `normalize_authors` before `AuthorList`: the whole value split and joined on each call.
fn normalize_authors_reference(
    current_authors: Option<&str>,
    author_string: &str,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let unchanged = || current_authors.map(str::to_owned);
    let lowered = pystr::lower(author_string);
    if lowered.starts_with("http") || lowered.starts_with("www.") {
        return Ok(unchanged());
    }
    let mut new_authors: Vec<String> = current_authors
        .map(|current| current.split("; ").map(str::to_owned).collect())
        .unwrap_or_default();
    for author in clean_names(author_string, call)? {
        if !new_authors.contains(&author) {
            new_authors.push(author);
        }
    }
    let mut fullest = Vec::with_capacity(new_authors.len());
    for name in &new_authors {
        if !new_authors
            .iter()
            .any(|other| name != other && other.contains(name.as_str()))
        {
            fullest.push(name.as_str());
        }
    }
    if fullest.is_empty() {
        return Ok(unchanged());
    }
    Ok(Some(fullest.join("; ").trim_matches([';', ' ']).to_owned()))
}

const PIECES: [&str; 13] = [
    "Jo",
    "John",
    "John Doe",
    "Doe",
    "Jane",
    "John 2x",
    "\"q\" 2x",
    "words \"q\" John",
    "by John Doe",
    "Jo; John",
    "A, B & C and D",
    "   ",
    "http://x",
];
const MORE_PIECES: [&str; 3] = ["www.y", "María José", "Jane Doe Roe"];
const SEPARATORS: [&str; 6] = ["; ", ", ", " and ", " & ", ";", " "];

fn pick<'a>(rng: &mut Xorshift, pieces: &[&'a str], more: &[&'a str]) -> &'a str {
    let total = (pieces.len() + more.len()) as u64;
    let index = rng.below(total) as usize;
    pieces
        .iter()
        .chain(more)
        .nth(index)
        .copied()
        .unwrap_or_default()
}

fn raw_string(rng: &mut Xorshift) -> String {
    let mut text = pick(rng, &PIECES, &MORE_PIECES).to_owned();
    for _ in 0..rng.below(3) {
        text.push_str(pick(rng, &SEPARATORS, &[]));
        text.push_str(pick(rng, &PIECES, &MORE_PIECES));
    }
    text
}

fn sequence(rng: &mut Xorshift) -> Vec<String> {
    (0..=rng.below(30)).map(|_| raw_string(rng)).collect()
}

#[test]
fn author_list_matches_reference() {
    let call = Call::default();
    let mut rng = Xorshift(0x9e37_79b9_7f4a_7c15);
    for _ in 0..3000 {
        let raws = sequence(&mut rng);
        let mut reference = None;
        let mut threaded = None;
        let mut list = AuthorList::seeded(None);
        for raw in &raws {
            reference = normalize_authors_reference(reference.as_deref(), raw, &call).unwrap();
            threaded = normalize_authors(threaded.as_deref(), raw, &call).unwrap();
            list.add(raw, &call).unwrap();
            assert_eq!(threaded, reference, "{raws:?} at {raw:?}");
            assert_eq!(list.value(), reference, "{raws:?} at {raw:?}");
        }
    }
}

#[test]
fn trusted_seed_matches_full_seed() {
    let call = Call::default();
    let mut rng = Xorshift(0x2545_f491_4f6c_dd1d);
    for _ in 0..2000 {
        let raws = sequence(&mut rng);
        let mut value = None;
        for raw in &raws {
            value = normalize_authors(value.as_deref(), raw, &call).unwrap();
        }
        let next = raw_string(&mut rng);
        let mut trusted = AuthorList::seeded_trusted(value.as_deref());
        let mut full = AuthorList::seeded(value.as_deref());
        trusted.add(&next, &call).unwrap();
        full.add(&next, &call).unwrap();
        assert_eq!(trusted.value(), full.value(), "{raws:?} then {next:?}");
    }
}

#[test]
fn strip_oracle_two_tags() {
    let call = Call::default();
    let first = normalize_authors(None, "John 2x", &call).unwrap();
    assert_eq!(
        normalize_authors(first.as_deref(), "Jane", &call).unwrap(),
        Some("John; Jane".to_owned())
    );
}

#[test]
fn strip_oracle_one_tag() {
    let call = Call::default();
    assert_eq!(
        normalize_authors(None, "John 2x; Jane", &call).unwrap(),
        Some("John ; Jane".to_owned())
    );
}

#[test]
fn strip_oracle_emptied_end() {
    let call = Call::default();
    assert_eq!(
        normalize_authors(None, "\"q\" 2x; Jane", &call).unwrap(),
        Some("Jane".to_owned())
    );
}

#[test]
fn invalid_character_reference_leaves_the_list_unchanged() {
    let call = Call::default();
    let mut list = AuthorList::seeded(None);
    list.add("Jane Doe", &call).unwrap();
    let digits = "9".repeat(5000);
    assert!(list.add(&format!("&#{digits};"), &call).is_err());
    assert_eq!(list.value(), Some("Jane Doe".to_owned()));
}
