#![allow(clippy::unwrap_used)]

use std::time::Instant;

use super::*;
use crate::cancel::{CHECK_INTERVAL, CancelToken, CheckTrip, assert_every_check_stops};
use crate::dom::{LocalName, parse_document};
use crate::pyjson::{MAX_JSON_VALUES, dense, loads};

/// A page whose only content is one JSON-LD script.
fn page(payload: &str) -> String {
    format!(
        r#"<html><head><script type="application/ld+json">{payload}</script></head><body></body></html>"#
    )
}

/// Upstream's `baseline(html)`: the document loads as `extract` loads it, then `baseline_tree` runs
/// on it. A document that does not load gives the load error.
fn baseline(
    input: HtmlInput<'_>,
    limits: &ParseLimits,
    call: &Call<'_>,
) -> Result<(Tree, NodeId, String, usize), ExtractError> {
    let mut tree = load_html(input, MAX_FILE_SIZE, limits, call)?;
    let root = tree.root();
    let (body, text, len) = baseline_tree(&mut tree, root, limits, call)?;
    Ok((tree, body, text, len))
}

fn text_of(doc: &str) -> String {
    baseline(
        HtmlInput::Str(doc),
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap()
    .2
}

fn lines(text: &str) -> Vec<&str> {
    text.lines().collect()
}

/// `html.escape(s, quote=True)` for the characters an attribute value needs.
fn escape(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// `{"articleBody": "Body 1", "@graph": {"articleBody": "Body 2", "@graph": ...}}`, `n` levels.
fn chain(n: usize) -> String {
    let mut chain = format!(r#"{{"articleBody": "Body {n}"}}"#);
    for level in (1..n).rev() {
        chain = format!(r#"{{"articleBody": "Body {level}", "@graph": {chain}}}"#);
    }
    chain
}

fn bodies_up_to(n: usize) -> Vec<String> {
    (1..=n).map(|level| format!("Body {level}")).collect()
}

fn texts(text: &str) -> Vec<String> {
    lines(text).into_iter().map(str::to_string).collect()
}

const SIBLING: &str =
    "SIB sibling body text that follows the chain, long enough to count on its own for the gate.";

#[test]
fn walk_json_cap_keeps_partial_bodies() {
    // oracle: len(re.findall(r"Body \d+", extract(page(chain(1000)), fast=True))) == 992, with
    // baseline(page(chain(1000))) giving 996 on its shallower stack (D-10 takes 992)
    let text = text_of(&page(&chain(1000)));
    assert_eq!(texts(&text), bodies_up_to(992));
}

#[test]
fn walk_json_cap_on_leaf_dict_drops_sibling() {
    // oracle: extract(page('[%s, {"articleBody": "SIB..."}]' % chain(992)), fast=True) has 992
    // bodies and no "SIB"; with chain(991) it has 991 bodies and "SIB"
    let text = text_of(&page(&format!(
        r#"[{}, {{"articleBody": "{SIBLING}"}}]"#,
        chain(992)
    )));
    assert_eq!(texts(&text), bodies_up_to(992));

    let text = text_of(&page(&format!(
        r#"[{}, {{"articleBody": "{SIBLING}"}}]"#,
        chain(991)
    )));
    let mut expected = bodies_up_to(991);
    expected.push(SIBLING.to_string());
    assert_eq!(texts(&text), expected);
}

fn first() -> String {
    format!("FIRST {}", "a".repeat(114))
}

fn next() -> String {
    format!("NEXT {}", "b".repeat(114))
}

#[test]
fn type_search_cap() {
    let (first, next) = (first(), next());
    // `@type` of `k` lists around "Product", in the first of two items
    let around = |k: usize| {
        let value = format!(r#"{}"Product"{}"#, "[".repeat(k), "]".repeat(k));
        text_of(&page(&format!(
            r#"[{{"articleBody": "{first}", "@type": {value}, "description": "DESC"}}, {{"articleBody": "{next}"}}]"#
        )))
    };
    // oracle: baseline(page(...))[1] for k = 9995 and 9996: (FIRST, NEXT) kept, then FIRST only
    assert_eq!(texts(&around(9995)), [first.clone(), next.clone()]);
    assert_eq!(texts(&around(9996)), std::slice::from_ref(&first));

    // `["Product", <k nested lists>]`: the needle comes first, the whole `str` is built anyway
    let list_first = |k: usize| {
        let value = format!(r#"["Product", {}{}]"#, "[".repeat(k), "]".repeat(k));
        text_of(&page(&format!(
            r#"{{"articleBody": "{first}", "@type": {value}, "description": "DESC", "@graph": {{"articleBody": "{next}"}}}}"#
        )))
    };
    // oracle: baseline(page(...))[1] for k = 9995 and 9996, as above
    assert_eq!(texts(&list_first(9995)), [first.clone(), next.clone()]);
    assert_eq!(texts(&list_first(9996)), std::slice::from_ref(&first));

    // the teaser is lost with the cut
    let desc = format!("DESC {}", "c".repeat(120));
    let teaser = |k: usize| {
        let value = format!(r#"{}"Product"{}"#, "[".repeat(k), "]".repeat(k));
        text_of(&page(&format!(
            r#"{{"@type": {value}, "description": "{desc}"}}"#
        )))
    };
    // oracle: baseline(page(...))[1] for k = 9995 and 9996: the teaser, then ""
    assert_eq!(teaser(9995), desc);
    assert_eq!(teaser(9996), "");
}

const PARA: &str = "Real paragraph content that should be extracted by the paragraph strategy, comfortably long enough for the gate.";

/// A Discourse page with one topic whose `posts` is the JSON `posts`, and a paragraph.
fn discourse_page(posts: &str) -> String {
    let topic = format!(r#"{{"post_stream": {{"posts": {posts}}}}}"#);
    let preloaded = escape(&format!(r#"{{"topic_12": {}}}"#, serde_json_string(&topic)));
    format!(
        r#"<html><body><div id="data-preloaded" data-preloaded="{preloaded}"></div><p>{PARA}</p></body></html>"#
    )
}

/// `json.dumps(s)` for ASCII text without control characters.
fn serde_json_string(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

#[test]
fn discourse_posts_that_are_not_a_list_skip_the_topic() {
    // oracle: baseline(page)[1] returns the paragraph text for posts null, 5, true, 1.5, false,
    // "ab", {"a": 1} and []
    for posts in [
        "null",
        "5",
        "true",
        "1.5",
        "false",
        r#""ab""#,
        r#"{"a": 1}"#,
        "[]",
    ] {
        assert_eq!(text_of(&discourse_page(posts)), PARA, "posts {posts}");
    }
}

#[test]
fn discourse_surrogate_topic_keys_both_count() {
    // a lone surrogate escape in two keys keeps them distinct, as Python does
    let escape_u = |hex: &str| format!("{}u{hex}", '\\');
    let first_post = "First forum post with a good amount of substantive discussion content in it.";
    let second_post =
        "Second forum post continuing the thread with more useful information for everyone.";
    let topic = |post: &str| {
        serde_json_string(&format!(
            r#"{{"post_stream": {{"posts": [{{"cooked": "<p>{post}</p>"}}]}}}}"#
        ))
    };
    let preloaded = format!(
        r#"{{"topic_{}": {}, "topic_{}": {}}}"#,
        escape_u("d800"),
        topic(first_post),
        escape_u("d801"),
        topic(second_post)
    );
    let doc = format!(
        r#"<html><body><div id="data-preloaded" data-preloaded="{}"></div></body></html>"#,
        escape(&preloaded)
    );
    let (_, _, text, len) = baseline(
        HtmlInput::Str(&doc),
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    // oracle: baseline(doc)[1] and its length 159; extract(doc, fast=True) gives the same text
    assert_eq!(text, format!("{first_post}\n{second_post}"));
    assert_eq!(len, 159);
}

fn has_markup(raw: &str) -> bool {
    HTML_MARKUP
        .as_ref()
        .is_some_and(|markup| markup.is_match(raw))
}

#[test]
fn html_markup_folds_like_python() {
    let ch = |code: u32| char::from_u32(code).unwrap();
    // oracle: bool(_HTML_MARKUP.search(row))
    let rows = [
        (format!("<d{}v>", ch(0x130)), true),
        (format!("<d{}v>", ch(0x131)), true),
        (format!("<{}pan>", ch(0x17f)), true),
        (format!("<{}bd>", ch(0x212a)), true),
        (format!("<D{0}V>x</D{0}V>", ch(0x130)), true),
        ("<p>x</p>".to_string(), true),
        ("</P>".to_string(), true),
        ("<br/>".to_string(), true),
        (r#"<a href="x">"#.to_string(), true),
        (format!("<a{}href=x>", ch(0x1c)), true),
        (format!("<p{}=>", ch(0x1c)), true),
        ("<p class=x>".to_string(), true),
        ("a<b and c>d".to_string(), false),
        ("x<y and z>0".to_string(), false),
        ("<p foo>".to_string(), false),
        ("</kbd >".to_string(), false),
    ];
    for (raw, expected) in rows {
        assert_eq!(has_markup(&raw), expected, "{raw:?}");
    }
}

#[test]
fn test_html_markup_detection() {
    for (text, expected) in [
        ("<p>", true),
        ("</div>", true),
        ("<br/>", true),
        ("<BR>", true),
        ("<p class='x'>", true),
        ("<img src=x/>", true),
        ("<p\nid=x>", true),
        ("a<p>b", true),
        ("<p class>", false),
        ("<pa>", false),
        ("<custom>", false),
        ("a < b and c > d", false),
        ("x = <b", false),
    ] {
        assert_eq!(has_markup(text), expected, "{text:?}");
    }
}

#[test]
fn json_hooks_follow_walked_keys() {
    // upstream builds the hooks from the keys `walk_json` reads
    let mut expected: Vec<String> = JSON_TEXT_KEYS.iter().map(|key| key.to_string()).collect();
    expected.extend(["recipeInstructions", "acceptedAnswer"].map(String::from));
    expected.extend(
        DESCRIPTION_TYPES
            .iter()
            .chain(&["HowTo"])
            .map(|kind| format!("\"{kind}\"")),
    );
    assert_eq!(JSON_HOOKS.map(String::from).to_vec(), expected);
}

#[test]
fn walk_json_rows() {
    // oracle: b, t = [], []; _walk_json(json.loads(row), b, t) gives (b, t)
    let rows: [(&str, &[&str], &[&str]); 19] = [
        (r#"{"@type":"Product","description":"d"}"#, &[], &["d"]),
        (
            r#"{"@type":["Thing","VideoObject"],"description":"d"}"#,
            &[],
            &["d"],
        ),
        (
            r#"{"@type":{"k":"xProductx"},"description":"d"}"#,
            &[],
            &["d"],
        ),
        (r#"{"@type":{"Product":1},"description":"d"}"#, &[], &["d"]),
        (r#"{"@type":5,"description":"d"}"#, &[], &[]),
        (r#"{"@type":null,"description":"d"}"#, &[], &[]),
        (r#"{"@type":"Product","description":5}"#, &[], &[]),
        (r#"{"@type":"Product"}"#, &[], &[]),
        (
            r#"{"articleBody":"A","mainEntity":{"articleBody":"M"},"@graph":{"articleBody":"G"}}"#,
            &["A", "G", "M"],
            &[],
        ),
        (
            r#"{"recipeInstructions":["s1","",{"text":"s2","itemListElement":[{"text":"s3"},{"text":3},"x"]},5]}"#,
            &["s1", "", "s2", "s3"],
            &[],
        ),
        (
            r#"{"step":{"text":"t1","itemListElement":{"text":"t2"}}}"#,
            &["t1", "t2"],
            &[],
        ),
        (
            r#"{"acceptedAnswer":{"text":"ans"},"@type":"Question"}"#,
            &["ans"],
            &[],
        ),
        (r#"{"acceptedAnswer":[{"text":"ans"}]}"#, &[], &[]),
        (r#"{"articleBody":"","reviewBody":"r"}"#, &["r"], &[]),
        (
            r#"[1,{"articleBody":"a"},[{"articleBody":"nested list"}],null]"#,
            &["a"],
            &[],
        ),
        (
            r#"{"articleBody":"first","articleBody":"last"}"#,
            &["last"],
            &[],
        ),
        (r#"{"articleBody":5,"reviewBody":["x"]}"#, &[], &[]),
        (
            r#"{"@graph":[{"articleBody":"g1","mainEntity":{"articleBody":"m1"}},{"articleBody":"g2"}],"mainEntity":[{"articleBody":"m2"}]}"#,
            &["g1", "m1", "g2", "m2"],
            &[],
        ),
        (r#""just a string""#, &[], &[]),
    ];
    let call = Call::default();
    for (row, expected_bodies, expected_teasers) in rows {
        let json = loads(row, false, &call).unwrap().unwrap();
        let (mut bodies, mut teasers) = (Vec::new(), Vec::new());
        walk_json(&json, Some(json.root()), &mut bodies, &mut teasers, &call).unwrap();
        assert_eq!(bodies, expected_bodies, "{row}");
        assert_eq!(teasers, expected_teasers, "{row}");
    }
}

#[test]
fn render_text_rows() {
    // oracle: _render_text(raw) on the lxml parse
    let rows = [
        ("  plain   text ", "plain text"),
        ("<p>Hello</p><p>World</p>", "Hello World"),
        ("Opening<br/>more<div>in div</div>", "Opening more in div"),
        ("&lt;p&gt;esc&lt;/p&gt;", "esc"),
        ("x<y and z>0", "x<y and z>0"),
        ("a&#1;b", "ab"),
        ("&#128;<b>x</b>", "\u{20ac}x"),
        ("<b>bold</b> and <i>it</i>", "bold and it"),
        ("line1\n<p>l2</p>\ttail", "line1 l2 tail"),
        ("&#x1;<p>x</p>", "x"),
    ];
    let call = Call::default();
    let limits = ParseLimits::default();
    for (raw, expected) in rows {
        assert_eq!(
            render_text(raw, &limits, &call).unwrap(),
            expected,
            "{raw:?}"
        );
    }
    // oracle: _render_text("<p>a</p>&#" + "0" * 4299 + "65;") raises ValueError (4301 digits)
    let long_reference = format!("<p>a</p>&#{}65;", "0".repeat(4299));
    assert_eq!(
        render_text(&long_reference, &limits, &call),
        Err(ExtractError::Rejected(Rejection::InvalidValue))
    );
}

#[test]
fn render_text_falls_back_on_tree_too_large() {
    let raw = "<p>x</p>\n".repeat(12);
    let call = Call::default();
    // oracle: _render_text(raw) is the 12 "x" joined by spaces: the fragment parses upstream
    assert_eq!(
        render_text(&raw, &ParseLimits::default(), &call).unwrap(),
        ["x"; 12].join(" ")
    );
    // deviation: D-5
    // oracle: trim(raw), what upstream's `except Exception` falls back to on a failed parse
    let limits = ParseLimits {
        max_nodes: Some(10),
        ..ParseLimits::default()
    };
    assert_eq!(
        render_text(&raw, &limits, &call).unwrap(),
        ["<p>x</p>"; 12].join(" ")
    );
}

#[test]
fn render_text_propagates_cancel() {
    let token = CancelToken::new();
    token.cancel();
    let limits = ParseLimits::default();
    assert_eq!(
        render_text("<p>a</p>", &limits, &Call::default().cancel(&token)),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        render_text(
            "<p>a</p>",
            &limits,
            &Call::default().deadline(Instant::now())
        ),
        Err(ExtractError::DeadlineExceeded)
    );
}

#[test]
fn build_body_checks_call_per_text() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let mut tree = Tree::new(LocalName::from("html"), Box::default());
    let texts = vec!["one".to_string(), "two".to_string(), "three".to_string()];
    assert_eq!(
        build_body(&mut tree, texts, false, DEDUPE_SCAN_CAP, &call).map(|found| found.1),
        Err(ExtractError::Cancelled)
    );
    // nothing to check: no text, no call
    let (body, text) = build_body(&mut tree, Vec::new(), false, DEDUPE_SCAN_CAP, &call).unwrap();
    assert_eq!(tree.child_count(body), 0);
    assert_eq!(text, "");
}

#[test]
fn html2txt_on_empty_load() {
    let limits = ParseLimits::default();
    let call = Call::default();
    // oracle: scripts/oracle.sh 'from trafilatura.baseline import html2txt; print([html2txt(s) for s in ("", "123")])'
    //   prints '' for both inputs
    // upstream's baseline("") and baseline("123") give an empty body; not ported: that body comes from a
    // load that fails, and no public API item runs `baseline_tree` after a failed load
    for doc in ["", "123"] {
        assert_eq!(
            html2txt(HtmlInput::Str(doc), true, &limits, &call).unwrap(),
            ""
        );
    }
}

#[test]
fn deep_json_on_small_stack() {
    // oracle: baseline(page(...))[1] == body for the 9998-deep document, whose hook matches, so
    // it is parsed, walked and dropped
    let body = format!(
        "Deep JSON body text that the hook matches, long enough to pass the gate: {}",
        "x".repeat(60)
    )
    .chars()
    .take(120)
    .collect::<String>();
    let payload = format!(
        r#"[{{"articleBody": "{body}", "x": {}{}}}]"#,
        "[".repeat(9996),
        "]".repeat(9996)
    );
    let doc = page(&payload);
    let text = std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(move || text_of(&doc))
        .unwrap()
        .join()
        .unwrap();
    assert_eq!(text, body);
}

#[test]
fn baseline_markup_without_body_keeps_raw_text() {
    // oracle: scripts/oracle.sh 'baseline(page)' on the JSON-LD articleBody below: upstream's text is the
    // raw value, markup included, and its length is 333
    const SENTENCE: &str = " The raw text after the markup is long enough to pass the length gate of the baseline extraction.";
    let body = format!(
        "<html><head><title>t</title></head></html>{}",
        SENTENCE.repeat(3)
    );
    let doc = page(&format!(r#"{{"articleBody": "{body}"}}"#));
    let (_tree, _body, text, len) = baseline(
        HtmlInput::Str(&doc),
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    assert_eq!(text, body);
    assert_eq!(len, 333);
}

const POST: &str = "Forum post kept only while its JSON parses, with enough substantive discussion text to count, comfortably past the length gate of the baseline.";

/// A Discourse page with an empty body whose `data-preloaded` attribute holds `preloaded`.
fn discourse_doc(preloaded: &str) -> String {
    format!(
        r#"<html><body><div id="data-preloaded" data-preloaded="{}"></div></body></html>"#,
        escape(preloaded)
    )
}

// oracle: none; D-33 caps the values of one parse, which Python does not
#[test]
fn baseline_json_over_cap_is_absent() {
    let (first, next) = (first(), next());
    // the object, its `articleBody` string and `dense(values - 2)`: `values` in all
    let scripts = |values: usize| {
        let head =
            |payload: &str| format!(r#"<script type="application/ld+json">{payload}</script>"#);
        let padded = format!(
            r#"{{"articleBody": "{first}", "x": {}}}"#,
            dense(values - 2)
        );
        format!(
            "<html><head>{}{}</head><body></body></html>",
            head(&padded),
            head(&format!(r#"{{"articleBody": "{next}"}}"#))
        )
    };
    // the script site (`collect_json_content`): over the cap its bodies are absent
    assert_eq!(
        texts(&text_of(&scripts(MAX_JSON_VALUES))),
        [first.clone(), next.clone()]
    );
    assert_eq!(
        texts(&text_of(&scripts(MAX_JSON_VALUES + 1))),
        std::slice::from_ref(&next)
    );

    // the attribute site: a topic key passes the cap only with the post behind it
    let topic = serde_json_string(&format!(
        r#"{{"post_stream": {{"posts": [{{"cooked": "<p>{POST}</p>"}}]}}}}"#
    ));
    let attribute = |values: usize| {
        // the object, the topic string and `dense(values - 2)`
        let preloaded = format!(r#"{{"topic_1": {topic}, "pad": {}}}"#, dense(values - 2));
        text_of(&discourse_doc(&preloaded))
    };
    assert_eq!(attribute(MAX_JSON_VALUES), POST);
    assert_eq!(attribute(MAX_JSON_VALUES + 1), "");

    // the topic site: the string of a topic key is parsed on its own
    let in_topic = |values: usize| {
        // the topic object, `post_stream`, `posts`, the post and its `cooked`: 5 values
        let raw = format!(
            r#"{{"post_stream": {{"posts": [{{"cooked": "<p>{POST}</p>"}}]}}, "pad": {}}}"#,
            dense(values - 5)
        );
        let preloaded = format!(r#"{{"topic_1": {}}}"#, serde_json_string(&raw));
        text_of(&discourse_doc(&preloaded))
    };
    assert_eq!(in_topic(MAX_JSON_VALUES), POST);
    assert_eq!(in_topic(MAX_JSON_VALUES + 1), "");
}

/// `len(html2txt(fromstring(doc)))` by `html2txt_len`, checked against `html2txt_tree` on the same tree.
fn page_len(doc: &str) -> usize {
    let mut tree = parse_document(doc, &ParseLimits::default(), &Call::default()).unwrap();
    let root = tree.root();
    // `html2txt` cleans the tree it is given; `html2txt_len` runs on trees `load_html` cleaned.
    clean_copied_tree(&mut tree, root, &Call::default()).unwrap();
    measured_len(&mut tree, root)
}

/// A tree parsed without `load_html` keeps the control character; the tree entry points clean their copy,
/// so the text equals the string entry points' (upstream `copy_clean_tree` in `baseline` and `html2txt`).
#[test]
fn tree_entry_points_clean_a_caller_tree_like_a_string() {
    let page = "<html><body><article><p>Some te\x0bxt in a paragraph.</p></article></body></html>";
    let limits = ParseLimits::default();
    let call = Call::default();
    let mut tree = parse_document(page, &limits, &call).unwrap();
    let root = tree.root();

    let from_string = html2txt(HtmlInput::Str(page), true, &limits, &call).unwrap();
    assert!(from_string.contains("Some text in"), "{from_string:?}");
    assert_eq!(
        html2txt_tree(&mut tree, root, true, &call).unwrap(),
        from_string
    );

    let (_, _, baseline_string, _) = baseline(HtmlInput::Str(page), &limits, &call).unwrap();
    assert!(
        baseline_string.contains("Some text in"),
        "{baseline_string:?}"
    );
    let (_, baseline_text, _) = baseline_tree(&mut tree, root, &limits, &call).unwrap();
    assert_eq!(baseline_text, baseline_string);
}

fn measured_len(tree: &mut Tree, root: NodeId) -> usize {
    let len = html2txt_len(tree, root, &Call::default()).unwrap();
    let oracle = html2txt_tree(tree, root, true, &Call::default()).unwrap();
    assert_eq!(len, oracle.chars().count(), "html2txt_tree gave {oracle:?}");
    len
}

/// U+0080 and U+0081: XML-valid but not printable, so `remove_control_characters` drops them.
fn c1(code: u8) -> String {
    char::from(code).to_string()
}

#[test]
fn len_tail_moves_to_block_sibling_filtered() {
    // oracle: len(html2txt(fromstring("<body><p>a</p><script>s</script>\x80b\x85c</body>")))
    let doc = format!(
        "<body><p>a</p><script>s</script>{}b{}c</body>",
        c1(0x80),
        c1(0x85)
    );
    assert_eq!(page_len(&doc), 5);
}

#[test]
fn len_tail_moves_to_inline_sibling() {
    // oracle: len(html2txt(fromstring("<body><span>a</span><script>s</script>\x80b</body>")))
    let doc = format!("<body><span>a</span><script>s</script>{}b</body>", c1(0x80));
    assert_eq!(page_len(&doc), 3);
}

#[test]
fn len_tail_moves_to_block_parent_text() {
    // oracle: len(html2txt(fromstring("<body><div>x<aside>s</aside>\x80y</div></body>")))
    let doc = format!("<body><div>x<aside>s</aside>{}y</div></body>", c1(0x80));
    assert_eq!(page_len(&doc), 2);
}

#[test]
fn len_tail_moves_to_inline_parent_text() {
    // oracle: len(html2txt(fromstring("<body><span>x<svg></svg>\x80y</span></body>")))
    let doc = format!("<body><span>x<svg></svg>{}y</span></body>", c1(0x80));
    assert_eq!(page_len(&doc), 3);
}

#[test]
fn len_tail_host_is_sibling_not_parent() {
    // oracle: len(html2txt(fromstring("<body><div><span>a</span><script>s</script>\x80b</div></body>")))
    let doc = format!(
        "<body><div><span>a</span><script>s</script>{}b</div></body>",
        c1(0x80)
    );
    assert_eq!(page_len(&doc), 3);
}

#[test]
fn len_consecutive_removed_siblings() {
    // oracle: len(html2txt(fromstring("<body><div><span>a</span><aside>1</aside>b<script>2</script>\x80c</div></body>")))
    let doc = format!(
        "<body><div><span>a</span><aside>1</aside>b<script>2</script>{}c</div></body>",
        c1(0x80)
    );
    assert_eq!(page_len(&doc), 4);
}

#[test]
fn len_nested_match_then_later_match() {
    // oracle: len(html2txt(fromstring("<body><aside><script/></aside>x<style>s</style></body>")))
    assert_eq!(
        page_len("<body><aside><script/></aside>x<style>s</style></body>"),
        1
    );
}

#[test]
fn len_space_controls_inline_vs_block() {
    // oracle: len(html2txt(fromstring("<body><span>\x1ca\x1c\x1cb\x85\x85c\x1f</span><p>d\x85\x85e</p></body>")))
    let nel = c1(0x85);
    let doc = format!("<body><span>\x1ca\x1c\x1cb{nel}{nel}c\x1f</span><p>d{nel}{nel}e</p></body>");
    assert_eq!(page_len(&doc), 8);
}

#[test]
fn len_token_spans_inline_pieces() {
    // oracle: len(html2txt(fromstring("<body><b>ab</b><i>cd</i> ef</body>")))
    assert_eq!(page_len("<body><b>ab</b><i>cd</i> ef</body>"), 7);
}

#[test]
fn len_without_body_block_root() {
    // oracle: len(html2txt(fromstring("<div>\x80a<script/>\x81b</div>")))
    let doc = format!("<div>{}a<script/>{}b</div>", c1(0x80), c1(0x81));
    assert_eq!(page_len(&doc), 2);
}

#[test]
fn len_root_with_tail() {
    // oracle: len(html2txt(fromstring("<p>a<script/>b</p> zz")[0]))
    let mut tree = parse_document(
        "<p>a<script/>b</p> zz",
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
    let paragraph = tree.children(tree.root()).next().unwrap();
    assert_eq!(tree.tag(paragraph), "p");
    assert_eq!(measured_len(&mut tree, paragraph), 2);
}

#[test]
fn len_empty_body() {
    // oracle: len(html2txt(fromstring("<html><body></body></html>")))
    assert_eq!(page_len("<html><body></body></html>"), 0);
}

#[test]
fn len_body_not_first_element() {
    // oracle: len(html2txt(fromstring("<html><head><title>t</title></head><body><p>a b</p></body></html>")))
    assert_eq!(
        page_len("<html><head><title>t</title></head><body><p>a b</p></body></html>"),
        3
    );
}

#[test]
fn len_block_separators_between_inline() {
    // oracle: len(html2txt(fromstring("<body><b>a</b><p>b</p><i>c</i></body>")))
    assert_eq!(page_len("<body><b>a</b><p>b</p><i>c</i></body>"), 5);
}

#[test]
fn len_cookie_and_footer_divs() {
    // oracle: len(html2txt(fromstring('<body><div class="footer">f</div><div id="cookie-banner">c</div>k</body>')))
    assert_eq!(
        page_len(r#"<body><div class="footer">f</div><div id="cookie-banner">c</div>k</body>"#),
        1
    );
}

/// A page of `count` inline elements.
fn wide_page(count: usize) -> Tree {
    let doc = format!("<body>{}</body>", "<b>x</b>".repeat(count));
    parse_document(&doc, &ParseLimits::default(), &Call::default()).unwrap()
}

#[test]
fn len_walk_checks_call() {
    let elements = 3 * CHECK_INTERVAL;
    let tree = wide_page(elements);
    let root = tree.root();
    let body = tree.find(root, "body").unwrap_or(root);
    let walk = CheckTrip::counting();
    html2txt_len(&tree, root, &Call::default().trip(&walk)).unwrap();
    let select = CheckTrip::counting();
    BASIC_CLEAN_XPATH(&tree, body, &Call::default().trip(&select)).unwrap();
    assert!(
        walk.checks() >= select.checks() + elements / CHECK_INTERVAL,
        "walk {} checks, selector {}",
        walk.checks(),
        select.checks()
    );
}

#[test]
fn len_every_check_stops() {
    let tree = wide_page(3 * CHECK_INTERVAL);
    let root = tree.root();
    assert!(assert_every_check_stops(|call| html2txt_len(&tree, root, call)) > 0);
}

/// The text `block_text` has upstream: a copy of `element` whose block elements have their text and
/// tail respaced in place, read with `text_content`.
fn text_of_respaced_copy(tree: &mut Tree, element: NodeId) -> String {
    let copy = tree.copy(element, &Call::default()).unwrap();
    let blocks: Vec<NodeId> = tree
        .iter(copy, &[])
        .filter(|&node| BLOCK_ELEMS.contains(&tree.tag(node)))
        .collect();
    let respace = |piece: Option<&str>| match piece {
        Some(piece) if !piece.is_empty() => format!(" {}", remove_control_characters(piece)),
        _ => " ".to_owned(),
    };
    for block in blocks {
        let node = tree.node(block);
        let (text, tail) = (respace(node.text.as_deref()), respace(node.tail.as_deref()));
        let node = tree.node_mut(block);
        node.text = Some(text.into());
        node.tail = Some(tail.into());
    }
    let text = tree.text_content(copy);
    pystr::split_whitespace(&text).collect::<Vec<_>>().join(" ")
}

#[test]
fn block_text_reads_what_a_respaced_copy_holds() {
    for body in [
        "<div>a<p>b</p>c<br>d<span> e </span>f</div>tail<p>last</p>",
        "<h1>x<div>y\u{1}z</div> w<h1>inner<p>p</p>q</h1>r</h1>",
        "<p>a<!-- note -->b<?pi data?>c</p><div><!-- only --></div>t",
        "<p>caf&eacute; &amp; &lt;b&gt; &#8203;x</p><div>&nbsp;</div>",
        "<ul><li>one</li>\n\n<li>two <b>bold</b>, <i>it</i></li></ul>after",
        "<div>  \t\n a   b  </div>   <span>   </span><div></div><div> </div>",
        "<div><span>in</span><div>nested <span>deep<br>br</span> t1</div> t2</div> t3",
        "<table><tr><td>c1</td><td>c2<p>x</p></td></tr></table><p>\u{1}ctl\u{7f}</p>",
        "<p></p><p>   </p><b></b><div><b></b></div>",
    ] {
        let mut tree = parse_document(
            &format!("<html><body>{body}</body></html>"),
            &ParseLimits::default(),
            &Call::default(),
        )
        .unwrap();
        let root = tree.root();
        let nodes: Vec<NodeId> = tree.iter(root, &[]).collect();
        let read: Vec<String> = nodes
            .iter()
            .map(|&node| block_text(&tree, node, &Call::default()).unwrap())
            .collect();
        for (node, read) in nodes.into_iter().zip(read) {
            assert_eq!(read, text_of_respaced_copy(&mut tree, node), "{body}");
        }
    }
}

#[test]
fn render_text_keeps_the_markup_where_a_block_write_raises() {
    // oracle: _render_text(raw); `block_text` raises where a `_BLOCK_ELEMS` element (the wrapping
    // `div` included) has U+000B, U+000C or U+001C..U+001F in its text or tail
    let rows = [
        ("<p>hello\u{1c}world</p>", "<p>hello world</p>"),
        ("<p>hello\u{b}world</p>", "<p>hello world</p>"),
        ("<p>hello\u{c}world</p>", "<p>hello world</p>"),
        ("<p>a</p>b\u{1c}c", "<p>a</p>b c"),
        ("a\u{1c}b<br>", "a b<br>"),
        // only block elements are written: an inline text does not raise
        ("<b>hello\u{1c}world</b>", "hello world"),
        ("<p><i>a\u{1c}b</i></p>", "a b"),
    ];
    for (raw, expected) in rows {
        assert_eq!(
            render_text(raw, &ParseLimits::default(), &Call::default()).unwrap(),
            expected,
            "{raw:?}"
        );
    }
}

#[test]
fn block_text_raises_on_a_rejected_character_in_the_elements_own_tail() {
    // oracle: block_text(p) raises for the `p` of fragment_fromstring("<p>a</p>x &#12; y",
    // create_parent="div"): the copy keeps the tail, and `p` is a `_BLOCK_ELEMS` element
    let call = Call::default();
    let tree = parse_fragment("<p>a</p>x \u{c} y", &ParseLimits::default(), &call).unwrap();
    let paragraph = tree.first_child(tree.root()).unwrap();
    assert_eq!(
        block_text(&tree, paragraph, &call),
        Err(ExtractError::Rejected(Rejection::InvalidValue))
    );
}

#[test]
fn baseline_discourse_post_with_a_rejected_character_keeps_its_markup() {
    // oracle: baseline(discourse_doc(preloaded))[1] for a post `<p>POST\x1c</p>`
    let topic = format!(r#"{{"post_stream": {{"posts": [{{"cooked": "<p>{POST}\u001c</p>"}}]}}}}"#);
    let preloaded = format!(r#"{{"topic_1": {}}}"#, serde_json_string(&topic));
    assert_eq!(
        text_of(&discourse_doc(&preloaded)),
        format!("<p>{POST} </p>")
    );
}
