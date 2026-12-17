//! The bytes the document base adds to link and image targets, per conversion pass (D-38).

use std::sync::atomic::{AtomicUsize, Ordering};

use super::sequence::forum_head;
use super::*;
use crate::context::BaseBudget;
use crate::utils::{clean_copied_tree, load_html_counted};

/// A directory URL of exactly `len` bytes.
fn base_dir(len: usize) -> String {
    let fixed = "https://ex.com//".len();
    format!("https://ex.com/{}/", "d".repeat(len - fixed))
}

/// `n` relative links `p0` to `p{n-1}` separated by spaces.
fn links(n: usize) -> String {
    (0..n).map(|i| format!("<a href=\"p{i}\">l</a> ")).collect()
}

/// The `target` of every `ref` below `root`, in document order.
fn targets(tree: &Tree, root: NodeId) -> Vec<String> {
    tree.iterdescendants(root, &["ref"])
        .map(|node| tree.get(node, "target").unwrap().to_owned())
        .collect()
}

/// Asserts the first `resolved` targets are `base` plus the raw target `p{i}` and the others are raw.
fn assert_resolved_up_to(targets: &[String], base: &str, resolved: usize) {
    assert!(!targets.is_empty());
    for (i, target) in targets.iter().enumerate() {
        let raw = format!("p{i}");
        let expected = if i < resolved {
            format!("{base}{raw}")
        } else {
            raw
        };
        assert_eq!(target, &expected, "link {i}");
    }
}

/// A page whose escalation retry is accepted (the teaser text is the longer extraction) with `n`
/// relative links in the teaser.
fn escalation_page(n: usize) -> String {
    full_page(
        &format!(
            "<article><p>{}</p><div class=\"teaser\"><p>{}{}</p></div></article>",
            prose("Main", 4),
            prose("Teaser", 40),
            links(n)
        ),
        "",
    )
}

/// `trafilatura_sequence` on `html` with links on and a budget of the input length, the base URL
/// `base`; returns the tree, the body and the input length.
fn run_with_budget(html: &str, base: &str) -> (Tree, NodeId, String, usize) {
    let (mut tree, input_len) = load_html_counted(
        HtmlInput::Str(html),
        MAX_FILE_SIZE,
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    let root = tree.root();
    let mut options = cascade_options(false, false, false);
    options.links = true;
    let call = Call::default();
    let budget = BaseBudget::new(input_len);
    let ctx = Ctx::with_budget(Cow::Borrowed(&options), &call, &budget);
    let (body, text, _, _) =
        trafilatura_sequence(&mut tree, root, &ctx, Some(base), &ParseLimits::default()).unwrap();
    (tree, body, text, input_len)
}

#[test]
fn base_budget_bounds_the_escalation_pass() {
    let base = base_dir(1_000);
    let html = escalation_page(300);
    let (tree, body, text, input_len) = run_with_budget(&html, &base);
    assert!(
        text.contains("Teaser"),
        "the retry pass produced the output"
    );
    let targets = targets(&tree, body);
    assert_eq!(targets.len(), 300);
    let resolved = input_len / base.len();
    assert!(
        0 < resolved && resolved < targets.len(),
        "the page exercises both outcomes"
    );
    assert_resolved_up_to(&targets, &base, resolved);
}

#[test]
fn base_budget_bounds_images_under_a_long_base() {
    let base = base_dir(1 << 20);
    let images = "<p>x<img src=\"a.png\"></p>".repeat(10_000);
    let page = format!(
        "<html><head><title>T</title><base href=\"{base}\"></head><body><article><p>{}</p>{images}</article></body></html>",
        prose("Main", 60)
    );
    let mut options = bare_options(Format::Txt, false);
    options.images = true;
    let (_, input_len) = load_html_counted(
        HtmlInput::Str(&page),
        MAX_FILE_SIZE,
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    let document = bare_page(&page, &options).unwrap();
    let srcs: Vec<&str> = document
        .tree
        .iterdescendants(document.body, &["graphic"])
        .map(|node| document.tree.get(node, "src").unwrap())
        .collect();
    assert_eq!(srcs.len(), 10_000);
    // each resolved image adds the whole base
    let resolved = input_len / base.len();
    assert!(
        0 < resolved && resolved < srcs.len(),
        "the page exercises both outcomes"
    );
    for (i, src) in srcs.iter().enumerate() {
        let expected = if i < resolved {
            format!("{base}a.png")
        } else {
            "a.png".to_owned()
        };
        assert_eq!(*src, expected, "image {i}");
    }
}

#[test]
fn base_budget_is_per_pass() {
    // one pass adds more than half the input and no more than all of it, so a budget shared by two
    // passes would leave the second one with too little
    let base = base_dir(300);
    let links_added = |n: usize| n * base.len();

    // the escalation: the first pass converts the whole tree, then the retry converts a copy
    let html = escalation_page(8);
    let (tree, body, text, input_len) = run_with_budget(&html, &base);
    assert!(
        text.contains("Teaser"),
        "the retry pass produced the output"
    );
    assert!(
        input_len / 2 < links_added(8) && links_added(8) <= input_len,
        "{input_len}"
    );
    assert_resolved_up_to(&targets(&tree, body), &base, 8);

    // the script-text rerun: the first pass is discarded and the rerun converts the tree again
    let base = base_dir(250);
    let page = format!(
        "<html><head><title>t</title><base href=\"{base}\"></head><body><div><button><p>{} {}</p></button></div>\
         <div>{}</div><script>{}</script></body></html>",
        prose("Nav", 6),
        links(8),
        "Form body sentence with several words in it. ".repeat(8),
        "var a = 1;".repeat(200),
    );
    let (_, input_len) = load_html_counted(
        HtmlInput::Str(&page),
        MAX_FILE_SIZE,
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    assert!(
        input_len / 2 < 8 * base.len() && 8 * base.len() <= input_len,
        "{input_len}"
    );
    let mut options = cascade_options(false, true, false);
    options.links = true;
    let reruns = AtomicUsize::new(0);
    let document = bare_with(
        Source::Input(HtmlInput::Str(&page)),
        &options,
        &Call::default().count_reruns(&reruns),
        &ParseLimits {
            drop_script_text: true,
            ..ParseLimits::default()
        },
    )
    .unwrap();
    assert_eq!(
        reruns.load(Ordering::SeqCst),
        1,
        "the page takes the script-text rerun"
    );
    assert_resolved_up_to(&targets(&document.tree, document.body), &base, 8);
}

#[test]
fn base_budget_of_a_caller_tree_is_its_text_and_attribute_bytes() {
    let base = base_dir(300);
    let page = format!(
        "<html><head><title>T</title><base href=\"{base}\"></head><body><article><p>{}{}</p></article></body></html>",
        prose("Main", 40),
        links(40)
    );
    let caller = load(&page);
    let call = Call::default();
    let mut copy = Tree::new(LocalName::from("html"), Box::default());
    let copy_root = caller.copy_into(caller.root(), &mut copy, &call).unwrap();
    let input_len = clean_copied_tree(&mut copy, copy_root, &call).unwrap();
    let mut options = cascade_options(false, false, false);
    options.links = true;
    let document = bare(Source::Tree(&caller, caller.root()), &options).unwrap();
    let targets = targets(&document.tree, document.body);
    assert_eq!(targets.len(), 40);
    let resolved = input_len / base.len();
    assert!(
        0 < resolved && resolved < targets.len(),
        "the page exercises both outcomes"
    );
    assert_resolved_up_to(&targets, &base, resolved);
}

#[test]
fn base_budget_is_fresh_for_the_forum_re_conversion() {
    // the links sit in the article, which the re-converted tree extracts; the captured replies do not
    // carry links
    let html = full_page(
        &format!(
            "<article><p>{}{}</p></article><div id=\"comments\"><p>One comment here</p><p>Second reply here</p></div>",
            prose("Main", 5),
            links(4)
        ),
        forum_head(),
    );
    let (_, input_len) = load_html_counted(
        HtmlInput::Str(&html),
        MAX_FILE_SIZE,
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    // each conversion adds 0.7 of the input, so one fits and the two together do not
    let base = base_dir(input_len * 7 / 10 / 4);
    let added = 4 * base.len();
    assert!(
        added <= input_len && input_len < 2 * added,
        "{added} of {input_len}"
    );
    let mut tree = load(&html);
    let root = tree.root();
    let mut options = cascade_options(false, false, true);
    options.links = true;
    let call = Call::default();
    let budget = BaseBudget::new(input_len);
    let ctx = Ctx::with_budget(Cow::Borrowed(&options), &call, &budget);
    let (body, text, _, comments) =
        trafilatura_sequence(&mut tree, root, &ctx, Some(&base), &ParseLimits::default()).unwrap();
    // only the forum branch moves the captured comments out of the comments output
    assert_eq!(comments, "");
    assert!(text.contains("Second reply here"), "{text}");
    let targets = targets(&tree, body);
    assert_eq!(targets.len(), 4);
    assert_resolved_up_to(&targets, &base, 4);
}
