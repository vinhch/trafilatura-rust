//! The worst-case pages of Phase 18: each probes a path the runtime contract bounds (`docs/architecture.md`,
//! Runtime contract) at the input cap or at a node limit, so a later task can measure what a cap or a
//! deadline check costs against it.

use super::{Expect, MIB, Synthetic, document, filled};
use std::fmt::Write as _;

use trafilatura_rust::{Format, Options};

/// `DEFAULT_MAX_INPUT_BYTES` (`src/settings.rs`), which the crate does not export.
pub const INPUT_CAP: usize = 64 * MIB;

/// Size of a `_cap` page: just under `INPUT_CAP`, so the input is accepted.
pub const CAP_BYTES: usize = INPUT_CAP - 64;

/// A text property of the dense JSON script (`articleBody` is a `JSON_HOOKS` key). Longer than
/// `MIN_CONTENT_LENGTH` (100) characters, or `attempt` (`src/baseline.rs`) drops the body.
pub const DENSE_SENTINEL: &str = "Dense JSON sentinel text that the baseline rescue takes from the articleBody property of the script, long enough to pass the length gate.";

/// The text of each markup value of the `markup_json_ld` page, rendered by `render_text`; longer than
/// `MIN_CONTENT_LENGTH` for the same reason as `DENSE_SENTINEL`.
pub const MARKUP_SENTINEL: &str = "Markup sentinel text that the baseline rescue takes from the first articleBody value of the script, long enough to pass the length gate.";

const _: () = assert!(DENSE_SENTINEL.len() > 100 && MARKUP_SENTINEL.len() > 100);

/// A page's visible text: far under `min_extracted_size` (250), so the baseline rescue runs.
const SHORT_TEXT: &str = "<p>Short page text.</p>";

/// Lists nested in the `deep_list` page, each inside an item of the one above: `ul` directly in `ul`
/// is flattened by the extraction, so only `ul > li > ul` nests. With `html`, `body` and an `article`
/// above them, the innermost item sits at `MAX_DEPTH` (256).
pub const DEEP_LIST_DEPTH: usize = 126;

/// Items of the `deep_list` page: with the lists and wrappers, just under `DEFAULT_MAX_NODES`.
pub const DEEP_LIST_ITEMS: usize = 498_000;

/// Empty elements in each value of the markup page, just under `DEFAULT_MAX_NODES` with the paragraph
/// and the wrappers of a fragment parse.
pub const MARKUP_VALUE_NODES: usize = 490_000;

/// Values of the `markup_json_ld` page: as many as fit under `INPUT_CAP`.
pub const MARKUP_PAGE_VALUES: usize = 19;

/// A Markdown page of `DEEP_LIST_DEPTH` nested lists with `items` items on the innermost one: each
/// item's marker is indented by its nesting (`xml::to_text::list_marker`), so the output holds about
/// `2 * DEEP_LIST_DEPTH` bytes of indent per item.
pub fn deep_list_page(name: &'static str, items: usize) -> Synthetic {
    let mut body = String::from("<article>");
    body.push_str(&"<ul><li>".repeat(DEEP_LIST_DEPTH - 1));
    body.push_str("<ul>");
    for n in 0..items {
        body.push_str(&format!("<li>w{n}x</li>"));
    }
    body.push_str("</ul>");
    body.push_str(&"</li></ul>".repeat(DEEP_LIST_DEPTH - 1));
    body.push_str("</article>");
    Synthetic {
        name,
        input: document(&body).into_bytes(),
        options: Options::new().format(Format::Markdown),
        expect: Expect::Ok,
    }
}

/// An `application/ld+json` script of `{"articleBody": DENSE_SENTINEL, "x": [1,1,...]}` about
/// `script_bytes` long. `articleBody` makes `collect_json_content` call `loads` on the script, and the
/// number array is the worst case for `pyjson::loads` (16 bytes per value). With `metadata`,
/// `extract_meta_json` also keeps the minified text and `normalize_json`'s output beside the parse.
pub fn dense_json_page(script_bytes: usize, metadata: bool) -> Synthetic {
    let prefix = format!(
        "<html><body><script type=\"application/ld+json\">{{\"articleBody\":\"{DENSE_SENTINEL}\",\"x\":["
    );
    let suffix = format!("1]}}</script>{SHORT_TEXT}</body></html>");
    Synthetic {
        name: "dense_json",
        input: filled(&prefix, "1,", &suffix, script_bytes).into_bytes(),
        options: Options::new().with_metadata(metadata),
        expect: Expect::Ok,
    }
}

pub(super) fn dense_json_named(
    name: &'static str,
    script_bytes: usize,
    metadata: bool,
) -> Synthetic {
    // the document wrapper and the paragraph are small enough for `CAP_BYTES` to leave room for them
    let page = dense_json_page(script_bytes, metadata);
    assert!(page.input.len() <= INPUT_CAP, "{name}: over the input cap");
    Synthetic { name, ..page }
}

/// A page of `values` JSON-LD objects, each an `articleBody` of `MARKUP_VALUE_NODES` empty elements
/// after a paragraph that holds `MARKUP_SENTINEL`. Each value goes through `render_text`, whose node
/// budget restarts per value, so the nodes held across the loop are not bounded by `max_nodes`.
pub fn markup_json_ld_page(values: usize) -> Synthetic {
    let value = format!(
        "{{\"articleBody\":\"<p>{MARKUP_SENTINEL}</p>{}\"}}",
        "<i></i>".repeat(MARKUP_VALUE_NODES)
    );
    let mut body = String::from("<script type=\"application/ld+json\">[");
    for n in 0..values {
        if n > 0 {
            body.push(',');
        }
        body.push_str(&value);
    }
    body.push_str("]</script>");
    body.push_str(SHORT_TEXT);
    let input = document(&body).into_bytes();
    assert!(
        input.len() <= INPUT_CAP,
        "markup_json_ld: over the input cap"
    );
    Synthetic {
        name: "markup_json_ld",
        input,
        options: Options::new(),
        expect: Expect::Ok,
    }
}

/// How a run page is built: after `prefix`, one byte repeated up to the page size.
struct ByteRun {
    name: &'static str,
    prefix: &'static str,
    unit: u8,
    expect: Expect,
}

/// The token-less runs: the first four stay on the fast tokenizer path (a chunk read to the next
/// needle byte), the last four read byte by byte.
const BYTE_RUNS: [ByteRun; 8] = [
    ByteRun {
        name: "tokenless_comment_cap",
        prefix: "<html><body><!--",
        unit: b'a',
        expect: Expect::Word("Rejected(TooShort)"),
    },
    ByteRun {
        name: "tokenless_text_cap",
        prefix: "<html><body>",
        unit: b'a',
        expect: Expect::Ok,
    },
    ByteRun {
        name: "tokenless_attr_cap",
        prefix: "<html><body><a href=\"",
        unit: b'a',
        expect: Expect::Word("Rejected(TooShort)"),
    },
    ByteRun {
        name: "tokenless_script_cap",
        prefix: "<html><body><script>",
        unit: b'a',
        expect: Expect::Word("Rejected(TooShort)"),
    },
    ByteRun {
        name: "bytepath_comment_dashes_cap",
        prefix: "<html><body><!--",
        unit: b'-',
        expect: Expect::Word("Rejected(TooShort)"),
    },
    ByteRun {
        name: "bytepath_script_dashes_cap",
        prefix: "<html><body><script><!--",
        unit: b'-',
        expect: Expect::Word("Rejected(TooShort)"),
    },
    ByteRun {
        name: "bytepath_attr_spaces_cap",
        prefix: "<html><body><a",
        unit: b' ',
        expect: Expect::Word("Rejected(TooShort)"),
    },
    ByteRun {
        name: "bytepath_lt_run_cap",
        prefix: "<html><body>",
        unit: b'<',
        expect: Expect::Ok,
    },
];

/// The token-less page `name` names (a `BYTE_RUNS` entry), `bytes` long.
pub fn byte_run_page(name: &'static str, bytes: usize) -> Synthetic {
    let run = BYTE_RUNS
        .iter()
        .find(|run| run.name == name)
        .unwrap_or_else(|| panic!("no byte run named {name:?}"));
    let mut input = Vec::with_capacity(bytes);
    input.extend_from_slice(run.prefix.as_bytes());
    input.resize(bytes.max(input.len()), run.unit);
    Synthetic {
        name,
        input,
        options: Options::new(),
        expect: run.expect,
    }
}

/// The names of the `BYTE_RUNS` pages.
pub fn byte_run_names() -> impl Iterator<Item = &'static str> {
    BYTE_RUNS.iter().map(|run| run.name)
}

/// A deterministic byte stream (xorshift32), so a page is the same on every run.
fn next_pseudo_random(state: &mut u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state
}

const NON_UTF8_PREFIX: &str = "<html><body><p>\n";
const NON_UTF8_SUFFIX: &str = "</p></body></html>";

/// Bytes `detect_encoding` samples from each end of the input (`src/utils.rs`).
const DETECT_SAMPLE_BYTES: usize = 5000;

/// The multi-byte codecs the page is built to decode whole: the ones charset-norm tries with no BOM
/// present, less `johab`, which reads a symbol-heavy sample as clean hangul and so accepts it.
pub const MULTI_BYTE_CODECS: [&str; 17] = [
    "gb18030",
    "euc_jis_2004",
    "euc_jisx0213",
    "big5hkscs",
    "cp950",
    "big5",
    "cp949",
    "euc_kr",
    "gbk",
    "gb2312",
    "euc_jp",
    "utf_16_le",
    "utf_16_be",
    "shift_jis_2004",
    "shift_jisx0213",
    "cp932",
    "shift_jis",
];

/// The two-byte pairs (both bytes in 0xA1..=0xFE) that every codec of `MULTI_BYTE_CODECS` strictly
/// decodes, found by decoding each pair: a few thousand of the 8,836.
fn shared_pairs() -> Vec<[u8; 2]> {
    let mut pairs = Vec::new();
    for lead in 0xA1..=0xFE_u8 {
        for trail in 0xA1..=0xFE_u8 {
            let decodes = |codec: &&str| {
                charset_norm::codecs::decode(
                    &[lead, trail],
                    codec,
                    charset_norm::codecs::Errors::Strict,
                )
                .is_ok()
            };
            if MULTI_BYTE_CODECS.iter().all(decodes) {
                pairs.push([lead, trail]);
            }
        }
    }
    pairs
}

/// A page of exactly `len` bytes (even, at least 20,000) that is not UTF-8 and not a binary file, built
/// so that charset-norm's detection takes its most expensive path:
/// - the payload is pairs every codec of `MULTI_BYTE_CODECS` decodes, so each candidate the detector
///   tries decodes the whole input before it is judged (`len` is even for the UTF-16 candidates);
/// - the first and the last 5,000 bytes, which `detect_encoding` samples first, use only the pairs
///   with a lead byte 0xA1..=0xA9 (symbol and punctuation rows), which score too messy for any codec:
///   an empty match list, so the whole-input `from_bytes` runs;
/// - the middle uses only the pairs with a lead byte 0xB0..=0xD7 (common hanzi, hangul and kanji rows),
///   which score clean enough that the whole-input call keeps most candidates instead of skipping the
///   codecs similar to a rejected one.
pub fn non_utf8_detect_bytes(len: usize) -> Vec<u8> {
    non_utf8_bytes(len, 0x9e37_79b9, 0xA1..=0xFE, 0xB0..=0xD7)
}

fn non_utf8_bytes(
    len: usize,
    seed: u32,
    noisy_rows: std::ops::RangeInclusive<u8>,
    clean_rows: std::ops::RangeInclusive<u8>,
) -> Vec<u8> {
    assert!(
        len.is_multiple_of(2) && len >= 4 * DETECT_SAMPLE_BYTES,
        "len {len} must be even and >= 20,000"
    );
    let shared = shared_pairs();
    let in_rows = |rows: std::ops::RangeInclusive<u8>| -> Vec<[u8; 2]> {
        shared
            .iter()
            .copied()
            .filter(|pair| rows.contains(&pair[0]))
            .collect()
    };
    let (noisy_pairs, clean_pairs) = (in_rows(noisy_rows), in_rows(clean_rows));
    let mut out = Vec::with_capacity(len);
    out.extend_from_slice(NON_UTF8_PREFIX.as_bytes());
    let payload_end = len - NON_UTF8_SUFFIX.len();
    let mut state = seed;
    while out.len() < payload_end {
        let noisy = out.len() < DETECT_SAMPLE_BYTES || out.len() >= len - DETECT_SAMPLE_BYTES;
        let pairs = if noisy { &noisy_pairs } else { &clean_pairs };
        let random = next_pseudo_random(&mut state) as usize;
        out.extend_from_slice(&pairs[random % pairs.len()]);
    }
    out.extend_from_slice(NON_UTF8_SUFFIX.as_bytes());
    out
}

pub(super) fn non_utf8_detect_page(name: &'static str, len: usize) -> Synthetic {
    Synthetic {
        name,
        input: non_utf8_detect_bytes(len),
        options: Options::new(),
        expect: Expect::Ok,
    }
}

/// Five MiB of French paragraphs in windows-1252 that declare their charset: the common legacy page,
/// which one single-byte codec decodes.
pub(super) fn legacy_single_byte_page(name: &'static str) -> Synthetic {
    let sentence = "Le coeur a ses raisons que la raison ne connaît point, déjà dit à l'été. ";
    let mut html = String::from(
        "<html><head><meta charset=\"windows-1252\"></head><body>
",
    );
    // numbered, so deduplication keeps every paragraph
    let mut number = 0;
    while html.len() < 5 * MIB {
        writeln!(html, "<p>{number} {}</p>", sentence.repeat(3)).unwrap();
        number += 1;
    }
    html.push_str("</body></html>");
    let input = charset_norm::codecs::encode(&html, "cp1252").expect("cp1252 holds the text");
    Synthetic {
        name,
        input,
        options: Options::new(),
        expect: Expect::Ok,
    }
}
