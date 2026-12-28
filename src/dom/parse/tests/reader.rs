use html5gum::Reader;

use super::*;
use crate::cancel::CheckTrip;
use crate::dom::parse::builder::build_with;
use crate::dom::parse::emitter::{Emitter, Token, tokens};
use crate::dom::parse::reader::{CheckedReader, READ_CHECK_BYTES};

const BUDGET: usize = READ_CHECK_BYTES;

/// The checks the arena reserve makes while it counts the tags of `html`.
fn count_checks(html: &str) -> usize {
    html.len().div_ceil(BUDGET)
}

/// The token-less runs of several budgets: the fast path (`read_until`) and the byte-by-byte paths
/// (`read_byte`). `before` is the number of tokens the page yields before the run.
/// Check order: `run`'s check, one for each budget of input while the tags are counted, the loop's check at
/// token 0, then the reader's.
const RUNS: [(&str, &str, &str, usize); 5] = [
    ("comment text", "<!--", "a", 0),
    ("comment dashes", "<!--", "-", 0),
    ("script comment dashes", "<script><!--", "-", 1),
    ("attribute spaces", "<a", " ", 0),
    ("less-than run", "", "<", 0),
];

#[test]
fn run_stops_within_one_budget() {
    for (name, head, fill, before) in RUNS {
        let html = format!("{head}{}", fill.repeat(8 * BUDGET));
        // Two reader checks, the second trips (the trip index counts `run`'s check and, after a token, the loop's). The
        // abort token after `before` tokens is not on a `CHECK_INTERVAL` boundary, so no check follows.
        let counted = count_checks(&html);
        let trip = CheckTrip::at(3 + counted + before);
        let call = Call::default().trip(&trip);
        let (result, stats) = build_with(&html, &ParseLimits::default(), &call);
        assert_eq!(result.unwrap_err(), ExtractError::Cancelled, "{name}");
        assert_eq!(trip.checks(), 4 + counted, "{name}");
        assert_eq!(stats.tokens, before * 2, "{name}");
    }
}

#[test]
fn first_reader_check_stops_the_run() {
    let html = format!("<!--{}", "a".repeat(8 * BUDGET));
    // The first reader check is the second check; the loop's token-0 check is the third and fails too,
    // before the counter moves.
    let counted = count_checks(&html);
    let trip = CheckTrip::at(2 + counted);
    let call = Call::default().trip(&trip);
    let (result, stats) = build_with(&html, &ParseLimits::default(), &call);
    assert_eq!(result.unwrap_err(), ExtractError::Cancelled);
    assert_eq!(trip.checks(), 3 + counted);
    assert_eq!(stats.tokens, 0);
}

#[test]
fn reader_checks_across_path_switch() {
    // A text run of 1.5 budgets on the fast path, then a dash run on the byte path. Checks: `run`'s, the
    // reader's at one budget, and the reader's at two budgets, which lands in the dash run and trips. The
    // emitter holds the text until the comment ends, so no token arrives first.
    let html = format!(
        "{}<!--{}",
        "a".repeat(BUDGET + BUDGET / 2),
        "-".repeat(4 * BUDGET)
    );
    let counted = count_checks(&html);
    let trip = CheckTrip::at(3 + counted);
    let call = Call::default().trip(&trip);
    let (result, stats) = build_with(&html, &ParseLimits::default(), &call);
    assert_eq!(result.unwrap_err(), ExtractError::Cancelled);
    assert_eq!(trip.checks(), 4 + counted);
    assert_eq!(stats.tokens, 0);
}

/// The tokens of `html` through html5gum's own string reader, which never splits a chunk.
fn uncut_tokens(html: &str) -> Vec<Token> {
    let mut emitter = Emitter::new(&ParseLimits::default(), false);
    html5gum::Tokenizer::new_with_emitter(html, &mut emitter)
        .map(|token| match token {
            Ok(token) => token,
            Err(never) => match never {},
        })
        .collect()
}

#[test]
fn chunk_cut_inside_utf8_sequence_tokenizes_the_same() {
    for ch in ["\u{e9}", "\u{20ac}", "\u{1f600}"] {
        for back in 1..ch.len() {
            // The character starts `back` bytes before the budget boundary, so the cut falls inside it.
            let fill = "a".repeat(BUDGET - back);
            let pages = [
                format!("{fill}{ch}bcd"),
                format!(
                    "<p title=\"{}{ch}bcd\">x</p>",
                    "a".repeat(BUDGET - back - 10)
                ),
                format!("<!--{}{ch}bcd-->", "a".repeat(BUDGET - back - 4)),
                format!("<title>{}{ch}bcd</title>", "a".repeat(BUDGET - back - 7)),
            ];
            for html in pages {
                let mut emitter = Emitter::new(&ParseLimits::default(), false);
                let capped: Vec<Token> = tokens(&html, &mut emitter, &Call::default()).collect();
                assert_eq!(capped, uncut_tokens(&html), "{ch:?} cut at {back}");
            }
        }
    }
}

#[test]
fn read_until_chunks_stay_within_the_budget_and_cover_the_input() {
    let html = format!("{}<b>{}", "a".repeat(2 * BUDGET + 5), "c".repeat(3));
    let call = Call::default();
    let mut reader = CheckedReader::new(&html, &call);
    let mut rebuilt = Vec::new();
    let mut chunks = 0;
    loop {
        let mut buf = [0; 4];
        let Some(chunk) = reader.read_until(b"<", &mut buf).unwrap() else {
            break;
        };
        assert!(!chunk.is_empty() && chunk.len() <= BUDGET);
        rebuilt.extend_from_slice(chunk);
        chunks += 1;
    }
    assert_eq!(rebuilt, html.as_bytes());
    // Three budget-sized or shorter pieces of the `a` run, then `<`, then `b>ccc`.
    assert_eq!(chunks, 5);
}

#[test]
fn lookahead_sees_past_the_budget() {
    let html = format!("{}-->", "a".repeat(BUDGET - 1));
    let call = Call::default();
    let mut reader = CheckedReader::new(&html, &call);
    for _ in 0..BUDGET - 1 {
        reader.read_byte().unwrap();
    }
    assert!(reader.try_read_string(b"-->", true).unwrap());
    assert_eq!(reader.read_byte().unwrap(), None);
}
