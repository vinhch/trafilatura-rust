#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! Shared by `measure_time.rs`, `measure_heap.rs`, `measure_ir.rs`, `measure_sample.rs`, `resource_guards.rs` and
//! `benches/extract.rs`: the page list and its sample, the `load_html` and `extract` calls, the
//! synthetic pages and the JSON files. The two measure targets are separate binaries because the heap one installs the dhat
//! allocator, which locks on every allocation and would inflate the timings.

use std::collections::BTreeSet;
use std::fmt::Write as _;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use blake2::digest::consts::U16;
use blake2::{Blake2b, Digest};
use serde_json::{Value, json};
use trafilatura_rust::__internals::{HtmlInput, MAX_FILE_SIZE, ParseLimits, Tree, load_html};
use trafilatura_rust::{Call, ExtractError, Extractor, Focus, Format, Input, Options, Rejection};

#[allow(dead_code)]
#[path = "../common/mod.rs"]
mod common;

/// Whether the run was asked for; otherwise the target prints a notice and exits.
pub fn requested(name: &str) -> bool {
    let on = std::env::var_os("TRAFILATURA_MEASURE").is_some_and(|value| value == "1");
    if !on {
        println!("{name}: skipped; run scripts/measure.sh (or set TRAFILATURA_MEASURE=1)");
    }
    on
}

pub fn load(bytes: &[u8]) -> Result<Tree, ExtractError> {
    load_html(
        HtmlInput::Bytes(bytes),
        MAX_FILE_SIZE,
        &ParseLimits::default(),
        &Call::default(),
    )
}

/// `extract` over a page with the options the fixtures use: `Options::new()` and `Format::Txt`.
pub fn extract(bytes: &[u8]) -> Result<String, ExtractError> {
    static EXTRACTOR: OnceLock<Extractor> = OnceLock::new();
    EXTRACTOR
        .get_or_init(|| Options::new().format(Format::Txt).build())
        .extract(&Input::bytes(bytes), &Call::default())
}

/// The `max_date` of the rich runs. Fixed, so the date search does not depend on the day of the run.
pub const RICH_MAX_DATE: &str = "2026-11-06";

/// `extract` with the rich option set in Markdown: metadata, images and links on.
pub fn extract_rich_md(bytes: &[u8]) -> Result<String, ExtractError> {
    static EXTRACTOR: OnceLock<Extractor> = OnceLock::new();
    extract_rich(&EXTRACTOR, Format::Markdown, bytes)
}

/// `extract` with the rich option set in HTML: metadata, images and links on.
pub fn extract_rich_html(bytes: &[u8]) -> Result<String, ExtractError> {
    static EXTRACTOR: OnceLock<Extractor> = OnceLock::new();
    extract_rich(&EXTRACTOR, Format::Html, bytes)
}

fn extract_rich(
    slot: &OnceLock<Extractor>,
    format: Format,
    bytes: &[u8],
) -> Result<String, ExtractError> {
    slot.get_or_init(|| {
        Options::new()
            .format(format)
            .with_metadata(true)
            .images(true)
            .links(true)
            .build()
    })
    .extract(
        &Input::bytes(bytes),
        &Call::default().max_date(RICH_MAX_DATE),
    )
}

/// The base URL of `extract_links_html`, which resolves relative links.
pub const LINKS_BASE_URL: &str = "https://example.org/a/b.html";

/// `extract` in TXT with metadata on.
pub fn extract_meta_txt(bytes: &[u8]) -> Result<String, ExtractError> {
    static EXTRACTOR: OnceLock<Extractor> = OnceLock::new();
    EXTRACTOR
        .get_or_init(|| {
            Options::new()
                .format(Format::Txt)
                .with_metadata(true)
                .build()
        })
        .extract(
            &Input::bytes(bytes),
            &Call::default().max_date(RICH_MAX_DATE),
        )
}

/// `extract` with the rich option set in HTML, for a page at `LINKS_BASE_URL`.
pub fn extract_links_html(bytes: &[u8]) -> Result<String, ExtractError> {
    static EXTRACTOR: OnceLock<Extractor> = OnceLock::new();
    EXTRACTOR
        .get_or_init(|| {
            Options::new()
                .format(Format::Html)
                .with_metadata(true)
                .images(true)
                .links(true)
                .build()
        })
        .extract(
            &Input::bytes(bytes).url(LINKS_BASE_URL),
            &Call::default().max_date(RICH_MAX_DATE),
        )
}

/// `extract` in TEI XML, which turns metadata on.
pub fn extract_tei(bytes: &[u8]) -> Result<String, ExtractError> {
    static EXTRACTOR: OnceLock<Extractor> = OnceLock::new();
    EXTRACTOR
        .get_or_init(|| Options::new().format(Format::XmlTei).build())
        .extract(
            &Input::bytes(bytes),
            &Call::default().max_date(RICH_MAX_DATE),
        )
}

/// Blake2b of `output` as 16 bytes in lowercase hex: the value `parity.measure --check-digests` compares.
pub fn digest(output: &str) -> String {
    let bytes: [u8; 16] = Blake2b::<U16>::digest(output.as_bytes()).into();
    let mut hex = String::with_capacity(32);
    for byte in bytes {
        write!(hex, "{byte:02x}").unwrap();
    }
    hex
}

/// `digest` of a result's output, or of its `outcome` word when the call failed.
pub fn digest_of(result: &Result<String, ExtractError>) -> String {
    match result {
        Ok(output) => digest(output),
        Err(_) => digest(&outcome(result)),
    }
}

/// Whether `TRAFILATURA_MEASURE_DHAT=1` asks `measure_heap` for one dhat profile per profiled call.
pub fn dhat_requested() -> bool {
    std::env::var("TRAFILATURA_MEASURE_DHAT").is_ok_and(|value| value == "1")
}

/// Whether `TRAFILATURA_MEASURE_OPTIN=1` asks `measure_heap` for the opt-in sets as well.
pub fn optin_requested() -> bool {
    std::env::var("TRAFILATURA_MEASURE_OPTIN").is_ok_and(|value| value == "1")
}

/// The folder of the dhat profiles: `$TRAFILATURA_MEASURE_DHAT_DIR` under the repository, default
/// `.temp/measure/dhat`.
fn dhat_dir() -> PathBuf {
    let relative = std::env::var("TRAFILATURA_MEASURE_DHAT_DIR")
        .unwrap_or_else(|_| ".temp/measure/dhat".to_owned());
    let dir = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The dhat profile file of one call when `dhat_requested`: `<dhat dir>/<page>-<run>.json`.
pub fn dhat_file(page: &str, run: &str) -> Option<PathBuf> {
    dhat_requested().then(|| dhat_dir().join(format!("{page}-{run}.json")))
}

/// What a synthetic page must give.
#[derive(Clone, Copy)]
pub enum Expect {
    /// `Ok(_)`.
    Ok,
    /// `Err(Rejected(TreeTooLarge(_)))`.
    TooLarge,
}

impl Expect {
    pub fn outcome(self) -> &'static str {
        match self {
            Self::Ok => "ok",
            Self::TooLarge => "too_large",
        }
    }
}

/// A generated page that probes a limit or a growth path of `extract`.
pub struct Synthetic {
    pub name: &'static str,
    pub html: String,
    pub options: Options,
    pub expect: Expect,
}

impl Synthetic {
    pub fn extract(&self) -> Result<String, ExtractError> {
        self.options.build().extract(
            &Input::bytes(self.html.as_bytes()),
            &Call::default().max_date(RICH_MAX_DATE),
        )
    }
}

/// The result of a call as the word `Expect::outcome` uses. Each rejection has a fixed word equal to
/// 0.1.0's debug form, so a payload never changes the digest of a rejected page.
pub fn outcome<T>(result: &Result<T, ExtractError>) -> String {
    match result {
        Ok(_) => "ok".to_string(),
        Err(err @ ExtractError::Rejected(rejection)) => match rejection {
            Rejection::TreeTooLarge(_) => "too_large".to_string(),
            Rejection::EmptyTree => "Rejected(EmptyTree)".to_string(),
            Rejection::WrongHtmlLang => "Rejected(WrongHtmlLang)".to_string(),
            Rejection::BlacklistedUrl => "Rejected(BlacklistedUrl)".to_string(),
            Rejection::MissingMetadata(_) => "Rejected(MissingMetadata)".to_string(),
            Rejection::TooShort { .. } => "Rejected(TooShort)".to_string(),
            Rejection::Duplicate => "Rejected(Duplicate)".to_string(),
            Rejection::WrongLanguage => "Rejected(WrongLanguage)".to_string(),
            Rejection::InputTooLarge(_) => "Rejected(InputTooLarge)".to_string(),
            Rejection::InvalidValue => "Rejected(InvalidValue)".to_string(),
            _ => format!("{err:?}"),
        },
        Err(ExtractError::Cancelled) => "Cancelled".to_string(),
        Err(ExtractError::DeadlineExceeded) => "DeadlineExceeded".to_string(),
        Err(err) => format!("{err:?}"),
    }
}

fn document(body: &str) -> String {
    format!("<html><body>{body}</body></html>")
}

fn paragraphs(count: usize) -> String {
    let mut out = String::new();
    for n in 0..count {
        write!(out, "<p>w{n}x</p>").unwrap();
    }
    out
}

/// One `<table>` of `rows` rows, each one cell spanning `MAX_SPAN` (100) columns.
fn wide_table(rows: usize) -> String {
    let mut out = String::from("<table>");
    for n in 0..rows {
        write!(out, "<tr><td colspan=\"100\">w{n}x</td></tr>").unwrap();
    }
    out.push_str("</table>");
    out
}

/// An `<ol>` of `items` items inside an `<article>`: a bare `<ol>` in the body comes out as plain
/// lines, so the numbering of `xml::to_text::list_marker` would never run.
fn ordered_list(items: usize) -> String {
    let mut out = String::from("<article><ol>");
    for n in 0..items {
        write!(out, "<li>w{n}x</li>").unwrap();
    }
    out.push_str("</ol></article>");
    out
}

/// A Markdown page of `items` ordered-list items: Markdown is the only format where the numbering of
/// `xml::to_text::list_marker` runs.
pub fn ordered_list_page(name: &'static str, items: usize) -> Synthetic {
    Synthetic {
        name,
        html: document(&ordered_list(items)),
        options: Options::new().format(Format::Markdown),
        expect: Expect::Ok,
    }
}

/// `prefix`, then `unit` repeated until the length reaches `bytes`, then `suffix`.
fn filled(prefix: &str, unit: &str, suffix: &str, bytes: usize) -> String {
    let mut out = String::with_capacity(bytes + prefix.len() + unit.len() + suffix.len());
    out.push_str(prefix);
    while out.len() < bytes {
        out.push_str(unit);
    }
    out.push_str(suffix);
    out
}

/// A short paragraph after a large element, so the page has text to extract.
fn short_paragraph() -> String {
    format!("<p>{}</p>", "Short page text. ".repeat(20))
}

/// The page of the recall-revert test with its script body (`var a = 1;`) grown to `bytes`: with
/// `Focus::Recall` the cleaning reverts to its pre-cleaning copy, which still holds the script.
fn recall_page(bytes: usize) -> String {
    let head = format!(
        "<form><aside><p>Short aside paragraph here.</p></aside><div>{}</div></form><div>{}</div><script>",
        "Form body sentence with several words in it. ".repeat(8),
        "Outside text that is part of the page as well. ".repeat(3),
    );
    filled(&head, "var a = 1;", "</script>", bytes)
}

const MIB: usize = 1 << 20;
const JSON_LD_PREFIX: &str = r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"Article","articleBody":""#;

/// Pages for the limits and growth paths no corpus page reaches (D-5, D-9, Phase 8), and the shapes of
/// large real pages: an inline script, JSON-LD, preformatted text, a data table and a page that
/// extracts twice. `Nm` in a page name means `N` MiB of input.
/// `large_page` is above the default parse limit and raises it. `node_limit` is just under
/// `DEFAULT_MAX_NODES` and `node_limit_over` just over it. `cell_budget` is exactly `MAX_OUTPUT_NODES`
/// (1,000,000) cells and `cell_budget_over` one row more.
pub fn synthetic() -> Vec<Synthetic> {
    let mut large = paragraphs(1_100_000);
    large.push_str("<table>");
    for row in 0..10 {
        large.push_str("<tr>");
        for col in 0..10 {
            write!(large, "<td>c{row}x{col}</td>").unwrap();
        }
        large.push_str("</tr>");
    }
    large.push_str("</table>");
    let mut pages = vec![
        Synthetic {
            name: "large_page",
            html: document(&large),
            options: Options::new().max_nodes(Some(2_000_000)),
            expect: Expect::Ok,
        },
        Synthetic {
            name: "node_limit",
            html: document(&paragraphs(499_000)),
            options: Options::new(),
            expect: Expect::Ok,
        },
        Synthetic {
            name: "node_limit_over",
            html: document(&paragraphs(501_000)),
            options: Options::new(),
            expect: Expect::TooLarge,
        },
        Synthetic {
            name: "cell_budget",
            html: document(&wide_table(10_000)),
            options: Options::new(),
            expect: Expect::Ok,
        },
        Synthetic {
            name: "cell_budget_over",
            html: document(&wide_table(10_001)),
            options: Options::new(),
            expect: Expect::TooLarge,
        },
        ordered_list_page("ordered_list_50k", 50_000),
        ordered_list_page("ordered_list_200k", 200_000),
    ];
    let inline_script = |bytes: usize| {
        filled(
            "<script>",
            "var a = [1, 2, 3];\n",
            &format!("</script>{}", short_paragraph()),
            bytes,
        )
    };
    let json_ld = |bytes: usize| {
        filled(
            JSON_LD_PREFIX,
            "word ",
            &format!("\"}}</script>{}", short_paragraph()),
            bytes,
        )
    };
    let csv_pre = |bytes: usize| filled("<pre>", "1,alpha,2.5,beta\n", "</pre>", bytes);
    for (name, body, options) in [
        ("inline_script_20m", inline_script(20 * MIB), Options::new()),
        ("inline_script_50m", inline_script(50 * MIB), Options::new()),
        (
            "inline_script_20m_meta",
            inline_script(20 * MIB),
            Options::new().with_metadata(true),
        ),
        (
            "inline_script_50m_meta",
            inline_script(50 * MIB),
            Options::new().with_metadata(true),
        ),
        ("json_ld_20m", json_ld(20 * MIB), Options::new()),
        ("json_ld_50m", json_ld(50 * MIB), Options::new()),
        ("csv_pre_20m", csv_pre(20 * MIB), Options::new()),
        // Just above a power of two, where a text buffer grown piece by piece has the most spare capacity.
        ("csv_pre_33m", csv_pre(33 * MIB), Options::new()),
        ("csv_pre_50m", csv_pre(50 * MIB), Options::new()),
        (
            "data_table_20m",
            filled(
                "<table>",
                "<tr><td>1</td><td>alpha</td><td>2.5</td></tr>",
                "</table>",
                20 * MIB,
            ),
            Options::new().max_nodes(Some(2_000_000)),
        ),
        (
            "recall_rerun_20m",
            recall_page(20 * MIB),
            Options::new().focus(Focus::Recall),
        ),
    ] {
        pages.push(Synthetic {
            name,
            html: document(&body),
            options,
            expect: if name == "data_table_20m" {
                Expect::TooLarge
            } else {
                Expect::Ok
            },
        });
    }
    pages
}

/// A chain of `DEPTH` nested `<div class="post-date">` elements, each with `OWN_TEXT_BYTES` of text and no
/// date. Every div is a date candidate and none yields a date, so `examine_elements` visits all of them.
/// It probes how much of a candidate's subtree text `examine_elements` reads: the whole subtree text of
/// every candidate sums to about `DEPTH / 2` times the page's text, while reading only the first segment
/// of each keeps the cost independent of the nesting.
pub fn date_candidates_page() -> Synthetic {
    const DEPTH: usize = 200;
    const OWN_TEXT_BYTES: usize = 16 * 1024;
    let own_text = filled("", "Lorem ipsum dolor sit amet. ", "", OWN_TEXT_BYTES);
    let mut body = String::with_capacity(DEPTH * (OWN_TEXT_BYTES + 32));
    for _ in 0..DEPTH {
        body.push_str("<div class=\"post-date\">");
        body.push_str(&own_text);
    }
    body.push_str(&"</div>".repeat(DEPTH));
    body.push_str(&short_paragraph());
    Synthetic {
        name: "date_candidates",
        html: document(&body),
        options: Options::new().with_metadata(true),
        expect: Expect::Ok,
    }
}

/// One page of the parity corpus, as `index.json` lists it.
pub struct CorpusPage {
    pub id: String,
    /// The path under the upstream checkout.
    pub source: String,
    /// The file on disk: the upstream checkout joined with `source`.
    pub path: PathBuf,
    pub size_bytes: u64,
}

/// Every page of `index.json` in index order; `None` when the upstream checkout or the fixture set
/// is missing.
pub fn corpus() -> Option<Vec<CorpusPage>> {
    let upstream = common::upstream_root()?;
    let fixtures = common::fixture_dir()?;
    let index: Value =
        serde_json::from_str(&std::fs::read_to_string(fixtures.join("index.json")).unwrap())
            .unwrap();
    let pages = index["pages"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| {
            let source = entry["source"].as_str().unwrap();
            let path = upstream.join(source);
            CorpusPage {
                id: entry["id"].as_str().unwrap().to_owned(),
                source: source.to_owned(),
                size_bytes: std::fs::metadata(&path).unwrap().len(),
                path,
            }
        })
        .collect();
    Some(pages)
}

/// Pages the sample takes from the large end of the corpus.
const SAMPLE_LARGEST: usize = 3;

/// A few pages that stand for the corpus, for the bench and the CI regression job, which cannot run
/// all of it: the smallest, the median and the `SAMPLE_LARGEST` largest by `(size_bytes, id)`, each
/// once, in that order.
pub fn sample(pages: &[CorpusPage]) -> Vec<&CorpusPage> {
    let mut sorted: Vec<&CorpusPage> = pages.iter().collect();
    sorted.sort_by(|a, b| (a.size_bytes, &a.id).cmp(&(b.size_bytes, &b.id)));
    let len = sorted.len();
    let picked: BTreeSet<usize> = [0, len / 2]
        .into_iter()
        .chain(len.saturating_sub(SAMPLE_LARGEST)..len)
        .collect();
    picked
        .into_iter()
        .filter_map(|index| sorted.get(index).copied())
        .collect()
}

/// The TXT of a page in the lxml fixture (`lxml.formats.txt` of `pages/<id>.json`); `None` when the
/// fixture set or the format is missing.
pub fn fixture_txt(page: &CorpusPage) -> Option<String> {
    let path = common::fixture_dir()?
        .join("pages")
        .join(format!("{}.json", page.id));
    let fixture: Value = serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()?;
    fixture["lxml"]["formats"]["txt"]
        .as_str()
        .map(str::to_owned)
}

/// The `count` pages whose fixture TXT has the highest share of chars at or above U+0300 (the
/// combining marks and every script after Latin), by `(share descending, id)`. A page with no or an
/// empty fixture TXT has no share and is skipped.
pub fn non_latin_pages(pages: &[CorpusPage], count: usize) -> Vec<&CorpusPage> {
    let mut shares: Vec<(&CorpusPage, u128, u128)> = pages
        .iter()
        .filter_map(|page| {
            let txt = fixture_txt(page)?;
            let total = u128::try_from(txt.chars().count()).ok()?;
            let non_latin = u128::try_from(txt.chars().filter(|c| *c >= '\u{300}').count()).ok()?;
            (total > 0).then_some((page, non_latin, total))
        })
        .collect();
    // Shares compare by cross-multiplication, so no float rounding decides a tie
    shares.sort_by(|a, b| {
        (b.1 * a.2)
            .cmp(&(a.1 * b.2))
            .then_with(|| a.0.id.cmp(&b.0.id))
    });
    shares
        .into_iter()
        .take(count)
        .map(|(page, ..)| page)
        .collect()
}

/// Fixture TXT lengths below this count as short for `short_txt_pages`.
pub const SHORT_TXT_BELOW: usize = 3_000;

/// The `count` pages with the largest input among those whose fixture TXT has 1 to
/// `SHORT_TXT_BELOW - 1` chars, by `(size_bytes descending, id)`: big inputs with little text out.
pub fn short_txt_pages(pages: &[CorpusPage], count: usize) -> Vec<&CorpusPage> {
    let mut short: Vec<&CorpusPage> = pages
        .iter()
        .filter(|page| {
            fixture_txt(page).is_some_and(|txt| (1..SHORT_TXT_BELOW).contains(&txt.chars().count()))
        })
        .collect();
    short.sort_by(|a, b| (b.size_bytes, &a.id).cmp(&(a.size_bytes, &b.id)));
    short.truncate(count);
    short
}

/// `$TRAFILATURA_MEASURE_ONLY` value that selects `sample` of the corpus and no synthetic page. The
/// `@` is in no corpus path, which a plain word such as `sample` would match (`http_sample.html`).
const ONLY_SAMPLE: &str = "@sample";

/// Prefix of the `$TRAFILATURA_MEASURE_ONLY` value that selects one synthetic page by name.
pub const ONLY_SYNTHETIC_PREFIX: &str = "synthetic:";

/// Prefix of the `$TRAFILATURA_MEASURE_ONLY` value that selects a page group (`short_txt` or
/// `non_latin`), which only `measure_ir` and the dhat mode of `measure_heap` accept.
pub const ONLY_GROUP_PREFIX: &str = "group:";

/// Pages in each of the `non_latin` and `short_txt` groups.
pub const GROUP_PAGES: usize = 3;

/// The pages of the group `name` names; panics on an unknown name.
pub fn group_pages<'a>(pages: &'a [CorpusPage], name: &str) -> Vec<&'a CorpusPage> {
    match name {
        "short_txt" => short_txt_pages(pages, GROUP_PAGES),
        "non_latin" => non_latin_pages(pages, GROUP_PAGES),
        _ => panic!("unknown page group {name:?}: expected short_txt or non_latin"),
    }
}

/// Runs the corpus with `measure_page` as `$TRAFILATURA_MEASURE_ONLY` says: `@sample`, only `sample`,
/// into the `-sample` file; `group:<name>`, only that group (dhat mode only, nothing is written but the
/// profiles); `synthetic` or `synthetic:<name>`, no corpus page; anything else, the corpus pages whose
/// source contains it.
pub fn run_corpus(kind: &str, extra: Value, measure_page: impl Fn(&str, &[u8]) -> Value) {
    let only = std::env::var("TRAFILATURA_MEASURE_ONLY").unwrap_or_default();
    if only == ONLY_SAMPLE {
        run(&format!("{kind}-sample"), extra, measure_page, sample);
    } else if let Some(name) = only.strip_prefix(ONLY_GROUP_PREFIX) {
        assert!(
            dhat_requested(),
            "TRAFILATURA_MEASURE_ONLY={only:?}: group selections are accepted by --dhat and --callgrind only"
        );
        run(kind, extra, measure_page, |pages| group_pages(pages, name));
    } else if only != "synthetic" && !only.starts_with(ONLY_SYNTHETIC_PREFIX) {
        run(kind, extra, measure_page, |pages| {
            pages
                .iter()
                .filter(|page| page.source.contains(&only))
                .collect()
        });
    }
}

/// Runs the corpus (`run_corpus`) and the synthetic pages `include` accepts with `synthetic`: unset,
/// both; `synthetic`, only the synthetic pages (the corpus file is left alone); `synthetic:<name>`, only
/// that synthetic page, likewise; any other value, no synthetic page.
pub fn run_all(
    kind: &str,
    extra: Value,
    measure_page: impl Fn(&str, &[u8]) -> Value,
    include: impl Fn(&Synthetic) -> bool,
    synthetic: impl Fn(&Synthetic) -> Value,
) {
    run_corpus(kind, extra.clone(), measure_page);
    let only = std::env::var("TRAFILATURA_MEASURE_ONLY").unwrap_or_default();
    let one_synthetic = only.strip_prefix(ONLY_SYNTHETIC_PREFIX);
    if only.is_empty() || only == "synthetic" || one_synthetic.is_some() {
        let wanted = |page: &Synthetic| one_synthetic.is_none_or(|name| page.name == name);
        run_synthetic(kind, extra, |page| include(page) && wanted(page), synthetic);
    }
}

/// `.temp/measure/<version>-rust-<file>.json`, the file a target writes its measurement to.
pub fn output_path(file: &str) -> PathBuf {
    let out: PathBuf = Path::new(env!("CARGO_MANIFEST_DIR")).join(".temp/measure");
    std::fs::create_dir_all(&out).unwrap();
    out.join(format!("{}-rust-{file}.json", common::upstream_release()))
}

fn write_document(path: &Path, extra: Value, pages: &[Value]) {
    // Same variable and default as `measure.host()` in tools/parity, so the merged table can compare the hosts
    let runtime =
        std::env::var("TRAFILATURA_MEASURE_RUNTIME").unwrap_or_else(|_| "native".to_owned());
    let document = json!({
        "pin": common::pin(),
        "upstream_version": common::upstream_release(),
        "host": { "os": std::env::consts::OS, "arch": std::env::consts::ARCH, "runtime": runtime },
        "extra": extra,
        "pages": pages,
    });
    std::fs::write(path, serde_json::to_string_pretty(&document).unwrap()).unwrap();
}

/// Measures each included synthetic page once (no warm-up, no median), writes
/// `.temp/measure/<version>-rust-<kind>-synthetic.json` and panics, after writing, when an
/// outcome differs from the page's `Expect`.
fn run_synthetic(
    kind: &str,
    extra: Value,
    include: impl Fn(&Synthetic) -> bool,
    measure: impl Fn(&Synthetic) -> Value,
) {
    let mut mismatches = Vec::new();
    let pages: Vec<Value> = synthetic()
        .iter()
        .filter(|page| include(page))
        .map(|page| {
            let mut result = measure(page);
            result["name"] = json!(page.name);
            result["input_bytes"] = json!(page.html.len());
            result["expected"] = json!(page.expect.outcome());
            println!("synthetic {result}");
            if result["outcome"] != page.expect.outcome() {
                mismatches.push(page.name);
            }
            result
        })
        .collect();
    if dhat_requested() {
        println!(
            "dhat mode: {} synthetic pages profiled, no file written",
            pages.len()
        );
    } else {
        let path = output_path(&format!("{kind}-synthetic"));
        write_document(&path, extra, &pages);
        println!(
            "wrote {} synthetic pages to {}",
            pages.len(),
            path.display()
        );
    }
    assert!(
        mismatches.is_empty(),
        "synthetic pages with an unexpected outcome: {mismatches:?}"
    );
}

/// Calls `measure` on each corpus page `select` keeps, then writes
/// `.temp/measure/<version>-rust-<file>.json`.
fn run(
    file: &str,
    extra: Value,
    measure: impl Fn(&str, &[u8]) -> Value,
    select: impl for<'a> Fn(&'a [CorpusPage]) -> Vec<&'a CorpusPage>,
) {
    common::upstream_root().expect("upstream checkout not found");
    common::fixture_dir().expect("fixtures missing: run scripts/fixtures.sh first");
    let all = corpus().expect("the upstream checkout and the fixtures were found just above");
    let pages: Vec<Value> = select(&all)
        .into_iter()
        .map(|entry| {
            let bytes = std::fs::read(&entry.path).unwrap();
            let mut page = measure(&entry.id, &bytes);
            page["id"] = json!(entry.id);
            page["source"] = json!(entry.source);
            page["input_bytes"] = json!(bytes.len());
            println!("{}", entry.source);
            page
        })
        .collect();
    if dhat_requested() {
        write_dhat_pages(&all, &pages);
        return;
    }
    let path = output_path(file);
    write_document(&path, extra, &pages);
    println!("wrote {} pages to {}", pages.len(), path.display());
}

/// `pages.json` beside the dhat profiles: the ids of `sample` and of the pages profiled, which
/// `parity.dhat_shares` reads to tell whether the whole sample was profiled. In dhat mode no
/// measurement file is written.
fn write_dhat_pages(all: &[CorpusPage], profiled: &[Value]) {
    let listing = json!({
        "sample": sample(all).iter().map(|page| &page.id).collect::<Vec<_>>(),
        "pages": profiled.iter().map(|page| &page["id"]).collect::<Vec<_>>(),
    });
    let path = dhat_dir().join("pages.json");
    std::fs::write(&path, serde_json::to_string_pretty(&listing).unwrap()).unwrap();
    println!(
        "dhat mode: {} pages profiled, listed in {}",
        profiled.len(),
        path.display()
    );
}
