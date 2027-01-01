use super::*;
use crate::cancel::CancelToken;
use crate::context::Ctx;
use crate::dom::{ParseLimits, parse_document};
use crate::external::{justext_rescue, try_justext};
use crate::settings::{Config, Extractor, Format};

const LONG: &str = "This sentence is long enough to be classified as content by itself. This sentence is long enough to be classified as content by itself. This sentence is long enough to be classified as content by itself. ";

fn load(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).unwrap()
}

fn options(markup: bool) -> Extractor {
    let mut options = Extractor::new(
        Config::default(),
        Format::Xml,
        false,
        false,
        Some(markup),
        false,
        false,
        HashSet::new(),
        HashSet::new(),
    );
    options.links = markup;
    options.images = markup;
    options.url = Some("https://example.org/a/".to_owned());
    options
}

/// `value` with `LONG` and its stripped form written as `{L}` and `{T}`.
fn short(value: &str) -> String {
    value.replace(LONG, "{L}").replace(LONG.trim_end(), "{T}")
}

#[test]
fn classify_follows_length_and_link_density() {
    assert_eq!(classify(&"x".repeat(49), 0, false), Class::Short);
    assert_eq!(classify(&"x".repeat(49), 1, false), Class::Bad);
    assert_eq!(classify(&"x".repeat(50), 0, false), Class::NearGood);
    assert_eq!(classify(&"x".repeat(150), 0, false), Class::NearGood);
    assert_eq!(classify(&"x".repeat(151), 0, false), Class::Good);
    assert_eq!(classify(&"x".repeat(200), 51, false), Class::Bad);
    assert_eq!(classify(&"x".repeat(200), 0, true), Class::Bad);
    assert_eq!(
        classify(&format!("\u{a9}{}", "x".repeat(200)), 0, false),
        Class::Bad
    );
}

#[test]
fn revise_looks_past_a_bad_side_for_a_near_good_block() {
    use Class::*;
    let mut classes = vec![Bad, Short, NearGood, Good];
    revise(&mut classes, &Call::default()).unwrap();
    assert_eq!(classes, [Bad, Bad, Good, Good]);
    let mut classes = vec![Good, Short, NearGood, Bad];
    revise(&mut classes, &Call::default()).unwrap();
    assert_eq!(classes, [Good, Good, Good, Bad]);
}

#[test]
fn extract_paragraphs_matches_upstream_blocks() {
    // oracle: justext_rescue(html.fromstring(page), options) with links, formatting and images on
    // and off, and extract_paragraphs' kinds
    let l = LONG;
    let page = format!(
        "<html><body><h1>{l}</h1><ul><li>{l}<a href=\"/a\">link</a></li><li><ol><li>{l}</li></ol></li></ul>\
         <blockquote><p>{l}<em>em</em></p></blockquote><pre>\n  x = 1<br>  {l}\n</pre>\
         <p>{l}<br>next <b>bold</b> <img src=\"i.png\" alt=\"pic\"></p><select><option>{l}</option></select>\
         <div style=\"display:none\">{l}hidden</div><div role=\"dialog\">{l}dialog</div>\
         <noscript>&lt;img src=x&gt;{l}</noscript></body></html>"
    );
    let tree = load(&page);
    let call = Call::default();
    let mut out = load("<p></p>");
    let paragraphs = extract_paragraphs(&tree, tree.root(), &mut out, None, &call).unwrap();
    let kinds: Vec<_> = paragraphs
        .iter()
        .map(|paragraph| (paragraph.kind.tag(), paragraph.list_id))
        .collect();
    assert_eq!(
        kinds,
        [
            ("h1", 0),
            ("ul", 1),
            ("ul", 1),
            ("quote", 0),
            ("code", 0),
            ("p", 0)
        ]
    );
    let expected = [
        (
            false,
            "<body><head rend=\"h1\">{T}</head><list rend=\"ul\"><item>{L}link</item><item>{T}</item></list><quote>{L}em</quote><code>  x = 1\n  {T}</code><p>{L}next bold</p></body>",
        ),
        (
            true,
            "<body><head rend=\"h1\">{T}</head><list rend=\"ul\"><item>{L}<ref target=\"https://example.org/a\">link</ref></item><item>{T}</item></list><quote>{L}<hi rend=\"#i\">em</hi></quote><code>  x = 1\n  {T}</code><p>{L}next <hi rend=\"#b\">bold</hi><graphic src=\"https://example.org/a/i.png\" alt=\"pic\"/></p></body>",
        ),
    ];
    for (markup, body) in expected {
        let options = options(markup);
        let ctx = Ctx::new(Cow::Borrowed(&options), &call);
        let candidate =
            justext_rescue(&tree, tree.root(), &ctx, options.url.as_deref(), None).unwrap();
        let xml = candidate.tree.tostring(candidate.body, false, true);
        assert_eq!(short(&xml), body);
        assert_eq!(
            short(&candidate.text),
            "{L}{L}link {L}{L}em x = 1 {L}{L}next bold"
        );
    }
}

#[test]
fn tidy_spacing_matches_upstream() {
    // oracle: tidy_spacing on the `p` of html.fromstring of each page, then etree.tostring
    let cases = [
        (
            "<p>  a <b> b </b>  <i>\n</i> c </p>",
            "<p>a <b>b</b><i>\n</i>c</p>",
        ),
        (
            "<p>a <b>\nx </b><i> </i> <em>\n</em>y  </p>",
            "<p>a<b>\nx</b><i></i><em>\n</em>y</p>",
        ),
        ("<p> <b> </b> <i> z </i> </p>", "<p><b></b><i>z</i></p>"),
    ];
    for (source, expected) in cases {
        let mut tree = load(&format!("<html><body>{source}</body></html>"));
        let p = tree.find(tree.root(), "p").unwrap();
        tidy_spacing(&mut tree, p, &Call::default()).unwrap();
        assert_eq!(tree.tostring(p, false, false), expected, "{source}");
    }
}

#[test]
fn inline_amplification_past_max_nodes_is_an_empty_candidate() {
    // 250 open `strong` are reopened in each of the 2,000 blocks
    let page = format!(
        "<html><body>{}{}</body></html>",
        "<strong>".repeat(250),
        format!("<p>{LONG}</p>").repeat(2000)
    );
    let tree = load(&page);
    let call = Call::default();
    let options = options(true);
    let ctx = Ctx::new(Cow::Borrowed(&options), &call);
    let text = |max_nodes| {
        justext_rescue(&tree, tree.root(), &ctx, None, max_nodes)
            .unwrap()
            .text
    };
    assert_eq!(text(Some(10_000)), "");
    assert!(!text(None).is_empty());
    let (out, body) = try_justext(&tree, tree.root(), &ctx, None, Some(10_000)).unwrap();
    assert_eq!(out.tostring(body, false, true), "<body/>");
}

#[test]
fn graphic_conversion_past_max_nodes_is_an_empty_candidate() {
    // 10 images: 12 elements once the blocks are built, 22 once `handle_image` has added its own
    let page = format!(
        "<html><body><p>{LONG}{}</p></body></html>",
        "<img src=\"a.jpg\">".repeat(10)
    );
    let tree = load(&page);
    let call = Call::default();
    let options = options(true);
    let ctx = Ctx::new(Cow::Borrowed(&options), &call);
    let text = |max_nodes| {
        justext_rescue(&tree, tree.root(), &ctx, None, max_nodes)
            .unwrap()
            .text
    };
    assert_eq!(text(Some(15)), "");
    assert!(!text(Some(22)).is_empty());
}

#[test]
fn revise_stops_on_a_cancelled_call() {
    let token = CancelToken::new();
    token.cancel();
    let mut classes = vec![Class::Short; 3];
    assert_eq!(
        revise(&mut classes, &Call::default().cancel(&token)),
        Err(ExtractError::Cancelled)
    );
}
