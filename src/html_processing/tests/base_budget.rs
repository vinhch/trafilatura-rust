//! The bytes the document base adds to link targets in one conversion pass (D-38).

use super::*;
use crate::context::BaseBudget;
use crate::settings::MAX_FILE_SIZE;
use crate::utils::{HtmlInput, document_base_url, load_html_counted};

/// A directory URL of exactly `len` bytes.
fn base_dir(len: usize) -> String {
    let fixed = "https://ex.com//".len();
    format!("https://ex.com/{}/", "d".repeat(len - fixed))
}

/// `n` relative links `p0` to `p{n-1}` in a `div`.
fn links(n: usize) -> String {
    (0..n)
        .map(|i| format!("<a href=\"p{i}\">l</a>"))
        .collect::<String>()
}

/// The `target` of every `ref` below `root`, in document order.
fn targets(tree: &Tree, root: NodeId) -> Vec<String> {
    tree.iterdescendants(root, &["ref"])
        .map(|node| tree.get(node, "target").unwrap().to_owned())
        .collect()
}

/// Asserts the first `resolved` targets are `base` plus the raw target and the others are raw, and
/// that the bytes the base added stay within `limit`.
fn assert_budgeted(targets: &[String], base: &str, resolved: usize, limit: usize) {
    let mut added = 0;
    for (i, target) in targets.iter().enumerate() {
        let raw = format!("p{i}");
        if i < resolved {
            assert_eq!(target, &format!("{base}{raw}"), "link {i} is resolved");
            added += target.len() - raw.len();
        } else {
            assert_eq!(target, &raw, "link {i} is raw");
        }
    }
    assert!(
        added <= limit,
        "{added} bytes added over a budget of {limit}"
    );
}

#[test]
fn base_budget_stops_resolving_past_the_input_length() {
    let base = base_dir(2_000);
    let html = format!("<div>{}</div>", links(10_000));
    let mut tree = parse_fragment(&html, &ParseLimits::default(), &Call::default()).unwrap();
    let root = tree.children(tree.root()).next().unwrap();
    let call = Call::default();
    let mut options = options();
    options.links = true;
    let budget = BaseBudget::new(html.len());
    let ctx = Ctx::with_budget(Cow::Borrowed(&options), &call, &budget);
    convert_tags(&mut tree, root, &ctx, Some(&base)).unwrap();
    let targets = targets(&tree, root);
    assert_eq!(targets.len(), 10_000);
    // each resolved link adds the whole base, so the budget covers input length / base length links
    let resolved = html.len() / base.len();
    assert!(
        0 < resolved && resolved < targets.len(),
        "the page exercises both outcomes"
    );
    assert_budgeted(&targets, &base, resolved, html.len());
}

#[test]
fn base_budget_bounds_a_long_base_href() {
    let base = base_dir(1 << 20);
    let page = format!(
        "<html><head><base href=\"{base}\"></head><body><div>{}</div></body></html>",
        links(100)
    );
    let call = Call::default();
    let (mut tree, input_len) = load_html_counted(
        HtmlInput::Str(&page),
        MAX_FILE_SIZE,
        &ParseLimits::default(),
        &call,
    )
    .unwrap();
    let root = tree.root();
    assert_eq!(input_len, page.len());
    let document_base = document_base_url(&tree, root, None, &call).unwrap();
    assert_eq!(document_base.as_deref(), Some(base.as_str()));
    let mut options = options();
    options.links = true;
    let budget = BaseBudget::new(input_len);
    let ctx = Ctx::with_budget(Cow::Borrowed(&options), &call, &budget);
    convert_tags(&mut tree, root, &ctx, document_base.as_deref()).unwrap();
    let targets = targets(&tree, root);
    assert_eq!(targets.len(), 100);
    // the base is longer than the rest of the page, so one link fits and the second does not
    let resolved = input_len / base.len();
    assert_eq!(resolved, 1);
    assert_budgeted(&targets, &base, resolved, input_len);
}

#[test]
fn base_budget_charges_the_growth_of_a_link_not_its_resolved_length() {
    // oracle: convert_link(html.fromstring('<a href="p0000">l</a>'), "https://ex.com/dd/") ->
    // b'<ref target="https://ex.com/dd/p0000">l</ref>'; each link is 21 bytes of input and grows by
    // the 18 bytes of the base, so the 100 links' growth fits the input length (1,800 of 2,111) while
    // their resolved lengths (23 bytes each, 2,300) do not: upstream has no budget, so all resolve
    let base = base_dir(18);
    let anchors: String = (0..100)
        .map(|i| format!("<a href=\"p{i:04}\">l</a>"))
        .collect();
    let html = format!("<div>{anchors}</div>");
    let mut tree = parse_fragment(&html, &ParseLimits::default(), &Call::default()).unwrap();
    let root = tree.children(tree.root()).next().unwrap();
    let call = Call::default();
    let mut options = options();
    options.links = true;
    let budget = BaseBudget::new(html.len());
    let ctx = Ctx::with_budget(Cow::Borrowed(&options), &call, &budget);
    convert_tags(&mut tree, root, &ctx, Some(&base)).unwrap();
    let expected: Vec<String> = (0..100).map(|i| format!("{base}p{i:04}")).collect();
    assert_eq!(targets(&tree, root), expected);
}
