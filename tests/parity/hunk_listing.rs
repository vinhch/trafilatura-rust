//! The full hunk listing of the three corpus reports, `hunks-<report>.tsv` (`docs/parity-harness.md`).
//! The reports print only the first pages and hunks; the listing holds every difference, so two runs
//! compare as sets.

use super::*;

/// One difference of a report: a hunk of a page's text, a metadata field, or the whole page.
pub(crate) struct HunkEntry {
    pub(crate) format: String,
    pub(crate) page: String,
    pub(crate) class: &'static str,
    pub(crate) hunk: String,
}

/// The `hunk` value of a difference that has no hunk list: a side missing, a final newline only, a
/// rejection, or a metadata side that is `null`.
const WHOLE: &str = "whole";

/// 32-bit FNV-1a; `std`'s hasher is not stable across releases and the identity must be.
fn fnv1a(text: &str) -> u32 {
    text.bytes().fold(0x811c_9dc5_u32, |hash, byte| {
        (hash ^ u32::from(byte)).wrapping_mul(0x0100_0193)
    })
}

/// `-a,b#xxxxxxxx`: the fixture-side range of the hunk's `@@` header and the FNV-1a digest of its
/// removed and inserted lines joined with newlines. The crate-side range is left out because it moves
/// when an earlier hunk of the page is fixed.
pub(crate) fn hunk_identity(expected: &[&str], actual: &[&str], hunk: &Hunk) -> String {
    let removed = expected.get(hunk.expected.clone()).unwrap_or_default();
    let inserted = actual.get(hunk.actual.clone()).unwrap_or_default();
    let text = removed
        .iter()
        .chain(inserted)
        .copied()
        .collect::<Vec<&str>>()
        .join("\n");
    format!(
        "-{},{}#{:08x}",
        hunk.expected.start + 1,
        hunk.expected.len(),
        fnv1a(&text)
    )
}

/// The entries of one page or output of a text report. A page classed only `match` has none; one
/// without a hunk list gets a `whole` entry per class.
fn text_entries(
    format: &str,
    id: &str,
    classes: &[&'static str],
    hunks: &[(Hunk, &'static str)],
    expected: &Option<String>,
    actual: &Option<String>,
) -> Vec<HunkEntry> {
    let entry = |class: &'static str, hunk: String| HunkEntry {
        format: format.to_string(),
        page: id.to_string(),
        class,
        hunk,
    };
    if classes == ["match"] {
        return vec![];
    }
    if hunks.is_empty() {
        return classes
            .iter()
            .map(|&class| entry(class, WHOLE.to_string()))
            .collect();
    }
    let lines = |text: &'_ Option<String>| -> Vec<String> {
        text.as_deref()
            .unwrap_or_default()
            .lines()
            .map(str::to_string)
            .collect()
    };
    let (left, right) = (lines(expected), lines(actual));
    let (left, right): (Vec<&str>, Vec<&str>) = (
        left.iter().map(String::as_str).collect(),
        right.iter().map(String::as_str).collect(),
    );
    hunks
        .iter()
        .map(|(hunk, class)| entry(class, hunk_identity(&left, &right, hunk)))
        .collect()
}

pub(crate) fn tree_entries(pages: &[Page]) -> Vec<HunkEntry> {
    pages
        .iter()
        .flat_map(|p| text_entries("html", &p.id, &p.classes, &p.hunks, &p.expected, &p.actual))
        .collect()
}

pub(crate) fn output_entries(results: &[OutputResult]) -> Vec<HunkEntry> {
    results
        .iter()
        .flat_map(|r| {
            text_entries(
                r.format,
                &r.id,
                &r.classes,
                &r.hunks,
                &r.expected,
                &r.actual,
            )
        })
        .collect()
}

/// One entry per differing field (the field name is the identity), or `whole` for a page whose
/// fields were not compared.
pub(crate) fn metadata_entries(pages: &[MetaPage]) -> Vec<HunkEntry> {
    let entry = |page: &MetaPage, class: &'static str, hunk: &str| HunkEntry {
        format: "metadata".to_string(),
        page: page.id.clone(),
        class,
        hunk: hunk.to_string(),
    };
    pages
        .iter()
        .flat_map(|page| {
            if page.classes == ["match"] {
                return vec![];
            }
            if page.fields.is_empty() {
                return page
                    .classes
                    .iter()
                    .map(|&class| entry(page, class, WHOLE))
                    .collect();
            }
            page.fields
                .iter()
                .map(|f| entry(page, f.class, &f.name))
                .collect()
        })
        .collect()
}

/// Writes `hunks-<report>.tsv` into `dir`: one `format page class hunk` line per entry, tab separated,
/// sorted, no header. Each report has its own file because the reports come from separate processes.
pub(crate) fn write_hunk_listing(
    report: &str,
    entries: Vec<HunkEntry>,
    dir: &Path,
) -> std::io::Result<()> {
    let mut lines: Vec<String> = entries
        .into_iter()
        .map(|e| format!("{}\t{}\t{}\t{}\n", e.format, e.page, e.class, e.hunk))
        .collect();
    lines.sort_unstable();
    std::fs::create_dir_all(dir)?;
    std::fs::write(dir.join(format!("hunks-{report}.tsv")), lines.concat())
}
