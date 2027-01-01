//! Slow mode (`fast(false)`) against the `lxml_slow` record of each page.

use super::*;

/// An option set of `lxml_slow`: name, the formats it holds, and the options beyond format and `fast`.
type SlowSet = (
    &'static str,
    &'static [&'static str],
    fn(Options) -> Options,
);

// Mirrors `SLOW_SETS` of `tools/parity/parity/generate.py`.
const SLOW_SETS: [SlowSet; 4] = [
    (
        "default",
        &["txt", "markdown", "html", "xml", "xmltei", "json"],
        |o| o,
    ),
    ("rich", &["markdown", "html"], |o| {
        o.links(true).images(true).with_metadata(true)
    }),
    ("precision", &["txt", "xml"], |o| o.focus(Focus::Precision)),
    ("recall", &["txt", "xml"], |o| o.focus(Focus::Recall)),
];

/// The outputs of one page that differ from upstream, as `id set format` and the first differing lines.
fn slow_differences(
    upstream: &Path,
    fixtures: &Path,
    entry: &Value,
    max_date: &str,
) -> Vec<String> {
    let id = entry["id"].as_str().unwrap();
    let source = entry["source"].as_str().unwrap();
    let fixture = read_json(&fixtures.join("pages").join(format!("{id}.json")));
    let slow = &fixture["lxml_slow"];
    assert!(
        slow.is_object(),
        "{id} has no lxml_slow record; regenerate the fixtures"
    );
    // The generator omits `default` when it equals `lxml`, the other sets when they equal `default`.
    let default = slow.get("default").unwrap_or(&fixture["lxml"]);
    let bytes = std::fs::read(upstream.join(source)).unwrap();
    let call = Call::default().max_date(max_date);
    let known = known_values(id, &fixture["lxml"]["metadata"]);
    let mut found = Vec::new();
    for (set, formats, configure) in SLOW_SETS {
        let record = slow.get(set).unwrap_or(default);
        for &name in formats {
            let (_, format) = OUTPUT_FORMATS.iter().find(|(f, _)| *f == name).unwrap();
            let actual = configure(Options::new().fast(false).format(*format))
                .build()
                .extract(&Input::bytes(&bytes), &call);
            let expected = record["formats"][name].as_str();
            let (classes, hunks) = classify_output(&OutputCase {
                source,
                expected,
                upstream_error: record["errors"][name].is_string(),
                actual: &actual,
                known_values: &known,
            });
            if !classes.contains(&"port-bug") {
                continue;
            }
            let detail = match (expected, &actual, hunks.first()) {
                (Some(expected), Ok(actual), Some((hunk, _))) => {
                    let lines = |text: &str, range: &std::ops::Range<usize>| {
                        let lines: Vec<&str> = text.lines().collect();
                        format!("{:.300?}", lines.get(range.clone()).unwrap_or_default())
                    };
                    format!(
                        "{} hunks, line {}: upstream {} crate {}",
                        hunks.len(),
                        hunk.expected.start,
                        lines(expected, &hunk.expected),
                        lines(actual, &hunk.actual)
                    )
                }
                _ => format!(
                    "upstream {:?} crate {:?}",
                    expected.map(str::len),
                    actual.as_ref().map(String::len)
                ),
            };
            found.push(format!("{id} {set} {name} ({source}): {detail}"));
        }
    }
    found
}

#[test]
fn slow_mode_corpus_matches_upstream() {
    let Some((fixtures, upstream, index)) = load_corpus() else {
        return;
    };
    let max_date = index["max_date"].as_str().unwrap();
    let found: Vec<String> = index["pages"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|entry| slow_differences(&upstream, &fixtures, entry, max_date))
        .collect();
    assert!(
        found.is_empty(),
        "{} slow-mode outputs differ from upstream:\n{}",
        found.len(),
        found.join("\n")
    );
}
