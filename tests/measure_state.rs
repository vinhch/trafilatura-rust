#![allow(
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic,
    clippy::indexing_slicing
)]
//! State that dependencies keep across calls: the heap still live after `extract_batch` runs on
//! N threads, split by the crate that allocated it, and the tag and attribute names of the corpus that
//! reach `string_cache`'s dynamic set. A measurement, not a test: it runs only with
//! `TRAFILATURA_MEASURE=1`, in release with full debug info, which gives dhat frames their module paths
//! (`CARGO_PROFILE_RELEASE_DEBUG=true cargo test --locked --release --features
//! __internals,decompress --test measure_state -- --nocapture`, in the `scripts/measure.Dockerfile`
//! container; about two hours). Writes `.temp/measure/<version>-rust-state.json`.
//!
//! Every run is its own process, so lazily built statics and caches start cold. The pages are read
//! before the profiler starts. dhat takes a lock on every allocation, so threads overlap less than
//! without it.

#[allow(dead_code)]
mod measure;

use std::collections::{BTreeMap, HashSet};
use std::num::NonZeroUsize;
use std::process::Command;

use serde_json::{Value, json};
use trafilatura_rust::__internals::LocalName;
use trafilatura_rust::{BatchOptions, Call, Format, Input, Options};

#[global_allocator]
static ALLOC: dhat::Alloc = dhat::Alloc;

const CHILD: &str = "TRAFILATURA_MEASURE_STATE_CHILD";
const THREAD_COUNTS: [usize; 6] = [1, 2, 4, 8, 16, 32];
const OPTION_SETS: [&str; 2] = ["txt", "rich_md"];
const BATCHES: usize = 10;
/// Frames dhat keeps per allocation. The unwinding runs under dhat's lock, so fewer is faster; 16 give
/// the same split as 48 (TXT, one thread).
const FRAMES: usize = 16;

/// The owner of a block that is live at the end, from the frames of its allocation. A dependency's
/// regexes count as regex, not as the dependency.
fn category(frames: &[&str]) -> &'static str {
    // `alloc` frames are skipped: the linker merges identical `Vec` growth code, so their type names
    // can name the wrong crate
    let has = |needle: &str| {
        frames.iter().any(|frame| {
            let symbol = frame.split_once(": ").map_or(*frame, |(_, symbol)| symbol);
            !symbol.trim_start_matches('<').starts_with("alloc::") && symbol.contains(needle)
        })
    };
    if has("string_cache") {
        "string_cache"
    } else if has("regex_automata") || has("regex::") || has("regex_syntax") || has("aho_corasick")
    {
        // Built once per regex, whatever the thread count; everything else regex is match-time
        if has("meta::regex::Builder") || has("regex::builders") {
            "regex_compiled"
        } else {
            "regex_cache"
        }
    } else if has("charset_norm") {
        "charset_norm"
    } else {
        "other"
    }
}

/// Bytes live when the profiler was dropped, per category, from its dhat file.
fn retained(path: &str) -> BTreeMap<&'static str, u64> {
    let profile: Value = serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
    let table = profile["ftbl"].as_array().unwrap();
    let mut sums = BTreeMap::from(
        [
            "regex_cache",
            "regex_compiled",
            "string_cache",
            "charset_norm",
            "other",
        ]
        .map(|name| (name, 0)),
    );
    for point in profile["pps"].as_array().unwrap() {
        let frames: Vec<&str> = point["fs"]
            .as_array()
            .unwrap()
            .iter()
            .map(|index| table[index.as_u64().unwrap() as usize].as_str().unwrap())
            .collect();
        *sums.get_mut(category(&frames)).unwrap() += point["eb"].as_u64().unwrap();
    }
    sums
}

fn profiler(path: &str) -> dhat::Profiler {
    dhat::Profiler::builder()
        .file_name(path)
        .trim_backtraces(Some(FRAMES))
        .build()
}

fn corpus_bytes() -> Vec<Vec<u8>> {
    measure::corpus()
        .expect("the upstream checkout and the fixtures are needed: run scripts/fixtures.sh first")
        .iter()
        .map(|page| std::fs::read(&page.path).unwrap())
        .collect()
}

/// `BATCHES` batches over the corpus on `threads` workers, the live heap after each, and the split of
/// what is live after the last.
fn batches(set: &str, threads: usize, path: &str) -> Value {
    let pages = corpus_bytes();
    let mut live = Vec::with_capacity(BATCHES);
    let profiler = profiler(path);
    let options = match set {
        "txt" => Options::new().fast(true).format(Format::Txt),
        _ => Options::new()
            .fast(true)
            .format(Format::Markdown)
            .with_metadata(true)
            .images(true)
            .links(true),
    };
    let extractor = options.build();
    let mut ok = 0;
    for _ in 0..BATCHES {
        ok = 0;
        extractor
            .extract_batch(
                &pages,
                BatchOptions::new(NonZeroUsize::new(threads).unwrap()),
                &Call::default().max_date(measure::RICH_MAX_DATE),
                |page, call| extractor.extract(&Input::bytes(page), call).is_ok(),
                |_, result| ok += usize::from(result == Ok(true)),
            )
            .unwrap();
        live.push(dhat::HeapStats::get().curr_bytes);
    }
    drop(profiler);
    json!({
        "set": set,
        "threads": threads,
        "pages": pages.len(),
        "ok": ok,
        "live_after_batch": live,
        "retained": retained(path),
    })
}

#[derive(Default)]
struct Names {
    occurrences: u64,
    dynamic: u64,
    pages: u64,
    distinct: HashSet<String>,
    distinct_dynamic: HashSet<String>,
}

impl Names {
    fn add(&mut self, name: &LocalName) -> bool {
        let dynamic = name.is_dynamic();
        self.occurrences += 1;
        self.dynamic += u64::from(dynamic);
        if !self.distinct.contains(&**name) {
            self.distinct.insert(String::from(&**name));
        }
        if dynamic && !self.distinct_dynamic.contains(&**name) {
            self.distinct_dynamic.insert(String::from(&**name));
        }
        dynamic
    }

    fn report(&self) -> Value {
        json!({
            "occurrences": self.occurrences,
            "dynamic_occurrences": self.dynamic,
            "pages_with_dynamic": self.pages,
            "distinct": self.distinct.len(),
            "distinct_dynamic": self.distinct_dynamic.len(),
        })
    }
}

/// Parses every page and counts its names. With `hold`, the trees are still alive when the profiler is
/// dropped; otherwise each is dropped before it. The counting sets keep `String` copies, never atoms.
fn names(hold: bool, path: &str) -> Value {
    let pages = corpus_bytes();
    let profiler = profiler(path);
    let (mut tags, mut attrs, mut all) = (Names::default(), Names::default(), Names::default());
    let mut trees = Vec::new();
    let mut loaded = 0;
    let mut max_per_page = 0;
    for page in &pages {
        let Ok(tree) = measure::load(page) else {
            continue;
        };
        loaded += 1;
        let (mut tag_hit, mut attr_hit) = (false, false);
        let mut in_page = HashSet::new();
        for id in tree.all_nodes() {
            let node = tree.node(id);
            if all.add(&node.name) {
                in_page.insert(String::from(&*node.name));
            }
            tag_hit |= tags.add(&node.name);
            for (name, _) in &node.attrs {
                if all.add(name) {
                    in_page.insert(String::from(&**name));
                }
                attr_hit |= attrs.add(name);
            }
        }
        tags.pages += u64::from(tag_hit);
        attrs.pages += u64::from(attr_hit);
        all.pages += u64::from(tag_hit || attr_hit);
        max_per_page = max_per_page.max(in_page.len());
        if hold {
            trees.push(tree);
        }
    }
    let report = json!({
        "hold": hold,
        "pages": pages.len(),
        "loaded": loaded,
        "tags": tags.report(),
        "attributes": attrs.report(),
        "all": all.report(),
        "max_distinct_dynamic_per_page": max_per_page,
    });
    drop(profiler);
    drop(trees);
    json!({ "names": report, "retained": retained(path) })
}

fn child(spec: &str) {
    let path = measure::output_path("state-dhat");
    let path = path.to_str().unwrap();
    let result = match spec.split(':').collect::<Vec<_>>()[..] {
        ["batch", set, threads] => batches(set, threads.parse().unwrap(), path),
        ["names", mode] => names(mode == "held", path),
        _ => panic!("unknown run {spec}"),
    };
    println!("RESULT {result}");
}

/// Runs `spec` in a fresh process and returns what it reported.
fn spawn(spec: &str) -> Value {
    let output = Command::new(std::env::current_exe().unwrap())
        .env(CHILD, spec)
        .output()
        .unwrap();
    assert!(
        output.status.success(),
        "{spec}: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let stdout = String::from_utf8(output.stdout).unwrap();
    let line = stdout
        .lines()
        .find_map(|line| line.strip_prefix("RESULT "))
        .unwrap();
    println!("{spec}: {line}");
    serde_json::from_str(line).unwrap()
}

fn main() {
    if !measure::requested("measure_state") {
        return;
    }
    if let Ok(spec) = std::env::var(CHILD) {
        child(&spec);
        return;
    }
    let names: Vec<Value> = ["names:dropped", "names:held"].map(spawn).into();
    let mut runs = Vec::new();
    for set in OPTION_SETS {
        for threads in THREAD_COUNTS {
            runs.push(spawn(&format!("batch:{set}:{threads}")));
        }
    }
    let document = json!({ "names": names, "batches": BATCHES, "runs": runs });
    std::fs::write(
        measure::output_path("state"),
        serde_json::to_string_pretty(&document).unwrap(),
    )
    .unwrap();
}
