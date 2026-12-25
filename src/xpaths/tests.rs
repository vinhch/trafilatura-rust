use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use super::cases::{CASES, SELECTOR_NAMES};
use super::discard::{OVERALL_CLASS, OVERALL_CONSENT, OVERALL_ID};
use super::*;
use crate::dom::{ParseLimits, dump, parse_document};
use crate::settings::{BASIC_CLEAN_XPATH, COOKIE_CONSENT};
use crate::{Call, CancelToken, ExtractError};

fn parse(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).unwrap()
}

fn by_id(tree: &Tree, id: &str) -> NodeId {
    tree.iter(tree.root(), &[])
        .find(|&node| attr(tree, node, "id") == id)
        .unwrap()
}

fn texts(tree: &Tree, nodes: &[NodeId]) -> Vec<String> {
    nodes.iter().map(|&node| tree.text_content(node)).collect()
}

const POSTS: &str = r#"<div id="c"><div class="post">1</div><div class="post">2</div><section id="s"><div class="x"></div><div class="post">3</div></section></div>"#;

fn is_post(tree: &Tree, id: NodeId) -> bool {
    attr(tree, id, "class") == "post"
}

#[test]
fn alt_joins_and_rejects_empty() {
    assert_eq!(alt(&["a", "b"]), Some("a|b".into()));
    assert_eq!(alt(&[]), None);
}

#[test]
fn attr_missing_is_empty() {
    let tree = parse(r#"<div id="a"></div>"#);
    let div = by_id(&tree, "a");
    assert_eq!(attr(&tree, div, "id"), "a");
    assert_eq!(attr(&tree, div, "class"), "");
    assert!(has_attr(&tree, div, "id"));
    assert!(!has_attr(&tree, div, "class"));
}

#[test]
fn first_attr_takes_source_order() {
    let first = |html: &str, names: &[&str]| {
        let tree = parse(&format!("<html><body>{html}</body></html>"));
        let div = tree.find(tree.root(), "div").unwrap();
        first_attr(&tree, div, names).to_string()
    };
    let names = ["id", "style"];
    assert_eq!(first(r#"<div class="b" id="hidden">"#, &names), "hidden");
    assert_eq!(first(r#"<div id="a" class="hidden">"#, &names), "a");
    assert_eq!(first(r#"<div class="x" id="y">"#, &["id", "class"]), "x");
    assert_eq!(first("<div>", &["id", "class"]), "");
}

#[test]
fn translate_maps_listed_chars_only() {
    assert_eq!(translate("Main-Content", "CM", "cm"), "main-content");
    assert_eq!(translate("MAIN-CONTENT", "CM", "cm"), "mAIN-cONTENT");
    assert!(matches!(translate("abc", "CM", "cm"), Cow::Borrowed(_)));
}

#[test]
fn is_html_takes_svg_as_html() {
    // libxml2 has no foreign content: the svg element is an HTML element named `svg`
    let tree = parse("<svg></svg><p></p>");
    let svg = tree
        .iter(tree.root(), &[])
        .find(|&n| &*tree.node(n).name == "svg")
        .unwrap();
    assert!(is_html(&tree, svg, &["svg"]));
    let p = tree.find(tree.root(), "p").unwrap();
    assert!(is_html(&tree, p, &["p", "div"]));
    assert!(!is_html(&tree, p, &["div"]));
}

#[test]
fn re_test_is_false_for_a_pattern_that_did_not_compile() {
    static GOOD: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new("^a").ok());
    static BAD: LazyLock<Option<Regex>> = LazyLock::new(|| None);
    assert!(re_test("ab", &GOOD));
    assert!(!re_test("ba", &GOOD));
    assert!(!re_test("ab", &BAD));
}

#[test]
fn descendants_exclude_context_in_order() {
    let tree = parse(POSTS);
    let c = by_id(&tree, "c");
    let found = descendants(&tree, c, &Call::default(), |_, _| true).unwrap();
    assert_eq!(found.len(), 5);
    assert!(!found.contains(&c));
    let expected: Vec<NodeId> = tree.iterdescendants(c, &[]).collect();
    assert_eq!(found, expected);
    let posts = descendants(&tree, c, &Call::default(), is_post).unwrap();
    assert_eq!(texts(&tree, &posts), ["1", "2", "3"]);
}

#[test]
fn subtree_from_a_nested_context_walks_the_document() {
    let tree = parse(POSTS);
    let c = by_id(&tree, "c");
    let found = subtree(&tree, c, &Call::default(), |_, _| true).unwrap();
    let top = tree.root_of(c);
    let expected: Vec<NodeId> = tree.iter(top, &[]).collect();
    // html, body, #c, two posts, the section, its div and the post after it
    // oracle: fromstring(POSTS) is the div #c in an implied html and body: eight elements
    assert_eq!(found.len(), 8);
    assert_eq!(found, expected);
    assert_eq!(found.first(), Some(&top));
}

#[test]
fn subtree_from_a_detached_context_walks_only_that_subtree() {
    let mut tree = parse(POSTS);
    let detached = tree.new_element("aside");
    let p = tree.new_element("p");
    tree.append(detached, p);
    let found = subtree(&tree, detached, &Call::default(), |_, _| true).unwrap();
    assert_eq!(found, vec![detached, p]);
}

#[test]
fn subtree_from_a_later_document_root_walks_the_document() {
    // `//*` is absolute in XPath: lxml walks the whole document from any context in it
    let tree = parse("<p>a</p></html><p>b</p>");
    let later = tree.document_roots[1];
    let p = tree.children(later).next().unwrap();
    let from_root = subtree(&tree, tree.root(), &Call::default(), |_, _| true).unwrap();
    let from_later = subtree(&tree, p, &Call::default(), |_, _| true).unwrap();
    // html, body, p "a", then the second html and its p "b"
    assert_eq!(from_root.len(), 5);
    assert_eq!(from_later, from_root);
}

#[test]
fn subtree_stops_when_cancelled() {
    let tree = parse(POSTS);
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    assert_eq!(
        subtree(&tree, tree.root(), &call, |_, _| true),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn descendants_stop_when_cancelled() {
    let tree = parse(POSTS);
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let found = descendants(&tree, tree.root(), &call, |_, _| true);
    assert_eq!(found, Err(ExtractError::Cancelled));
}

#[test]
fn first_among_siblings_is_per_parent() {
    let tree = parse(POSTS);
    let call = Call::default();
    // oracle: BODY_XPATH[0] positions [4, 8]; from section [8]
    let from_root = first_among_siblings(&tree, tree.root(), &call, is_post).unwrap();
    assert_eq!(texts(&tree, &from_root), ["1", "3"]);
    let from_section = first_among_siblings(&tree, by_id(&tree, "s"), &call, is_post).unwrap();
    assert_eq!(texts(&tree, &from_section), ["3"]);
}

#[test]
fn first_descendant_is_first_in_document() {
    let tree = parse(POSTS);
    let call = Call::default();
    let first = first_descendant(&tree, tree.root(), &call, is_post)
        .unwrap()
        .unwrap();
    assert_eq!(tree.text_content(first), "1");
    assert_eq!(
        first_descendant(&tree, tree.root(), &call, |_, _| false),
        Ok(None)
    );
}

#[test]
fn union_follows_tree_order_after_move() {
    let mut tree = parse(r#"<div id="d"><p id="a"></p><p id="b"></p></div>"#);
    let (d, a, b) = (by_id(&tree, "d"), by_id(&tree, "a"), by_id(&tree, "b"));
    tree.add_previous(a, b);
    let call = Call::default();
    assert_eq!(union(&tree, d, &call, &[a, b]).unwrap(), [b, a]);
    assert_eq!(union(&tree, d, &call, &[a, a]).unwrap(), [a]);
}

fn snippet(html: &str) -> String {
    html.chars().take(120).collect()
}

#[test]
fn case_trees_match_lxml() {
    for case in CASES {
        let tree = parse(case.html);
        let dumped = dump(&tree);
        assert_eq!(
            dumped,
            case.dump,
            "tree differs from lxml for {}",
            snippet(case.html)
        );
    }
}

#[test]
fn case_contexts_exist() {
    for case in CASES {
        let tree = parse(case.html);
        let count = tree.iter(tree.root(), &[]).count();
        assert!(
            case.context < count,
            "context out of range for {}",
            snippet(case.html)
        );
        for (name, positions) in case.hits {
            assert!(
                positions.iter().all(|&position| position < count),
                "{name} position out of range for {}",
                snippet(case.html)
            );
        }
    }
}

#[test]
fn comments_lookahead_matches_python() {
    // oracle: re.search at the pin, `(?!ary)` form
    let id = Regex::new(&format!("^(?:{COMMENTS_ID})")).unwrap();
    let class = Regex::new(COMMENTS_CLASS).unwrap();
    let table = [
        ("comment", true, true),
        ("commentary", false, false),
        ("commentar", true, true),
        ("commenta", true, true),
        ("comment\n", true, true),
        ("commenta\n", true, true),
        ("commentar\n", true, true),
        ("commentary\n", false, false),
        ("Comments", true, true),
        ("comol", true, false),
        ("xcomment", false, false),
    ];
    for (input, id_hit, class_hit) in table {
        assert_eq!(id.is_match(input), id_hit, "id pattern on {input:?}");
        assert_eq!(
            class.is_match(input),
            class_hit,
            "class pattern on {input:?}"
        );
    }
}

/// Every selector, named as in `SELECTOR_NAMES`.
fn ported() -> Vec<(String, Selector)> {
    let lists: [(&str, &[Selector]); 15] = [
        ("BODY_XPATH", BODY_XPATH),
        ("COMMENTS_XPATH", COMMENTS_XPATH),
        ("REMOVE_COMMENTS_XPATH", REMOVE_COMMENTS_XPATH),
        (
            "REMOVE_COMMENTS_AND_LISTS_XPATH",
            REMOVE_COMMENTS_AND_LISTS_XPATH,
        ),
        ("RAW_TREE_PRUNE_XPATH", RAW_TREE_PRUNE_XPATH),
        ("OVERALL_DISCARD_XPATH", OVERALL_DISCARD_XPATH),
        ("TEASER_DISCARD_XPATH", TEASER_DISCARD_XPATH),
        ("PRECISION_DISCARD_XPATH", PRECISION_DISCARD_XPATH),
        ("DISCARD_IMAGE_ELEMENTS", DISCARD_IMAGE_ELEMENTS),
        ("COMMENTS_DISCARD_XPATH", COMMENTS_DISCARD_XPATH),
        ("AUTHOR_XPATHS", AUTHOR_XPATHS),
        ("AUTHOR_DISCARD_XPATHS", AUTHOR_DISCARD_XPATHS),
        ("CATEGORIES_XPATHS", CATEGORIES_XPATHS),
        ("TAGS_XPATHS", TAGS_XPATHS),
        ("TITLE_XPATHS", TITLE_XPATHS),
    ];
    let single = [
        ("BASIC_CLEAN_XPATH".to_string(), BASIC_CLEAN_XPATH),
        (
            "COMMENTS_DIV_TEXT_XPATH".to_string(),
            COMMENTS_DIV_TEXT_XPATH,
        ),
    ];
    lists
        .iter()
        .flat_map(|(name, list)| {
            list.iter()
                .enumerate()
                .map(move |(i, &selector)| (format!("{name}[{i}]"), selector))
        })
        .chain(single)
        .collect()
}

#[test]
fn ported_selectors_are_named_in_the_oracle() {
    for (name, _) in ported() {
        assert!(SELECTOR_NAMES.contains(&name.as_str()), "unknown {name}");
    }
}

#[test]
fn cases_match_upstream() {
    let selectors = ported();
    for case in CASES {
        let tree = parse(case.html);
        let order: Vec<NodeId> = tree.iter(tree.root(), &[]).collect();
        let context = order[case.context];
        for (name, selector) in &selectors {
            let expected: &[usize] = case
                .hits
                .iter()
                .find(|(hit, _)| hit == name)
                .map_or(&[], |(_, positions)| positions);
            let found = selector(&tree, context, &Call::default()).unwrap();
            let actual: Vec<usize> = found
                .iter()
                .map(|id| order.iter().position(|node| node == id).unwrap())
                .collect();
            assert_eq!(
                actual,
                expected,
                "{name} on {}: expected {expected:?}, got {actual:?}",
                snippet(case.html)
            );
        }
    }
}

#[test]
fn every_pattern_compiles() {
    for pattern in [
        &ARTICLE_CONTENT_ID,
        &ARTICLE_CONTENT_CLASS,
        &STORY_ID,
        &STORY_CLASS,
        &MAIN_CONTENT_ID,
        &MAIN_CONTENT_CLASS,
        &FULLTEXT,
        &COMMENT_LIST,
        &COMMENT_PAGE,
        &COMMENT_PREFIX,
        &COMMENTS_PREFIX,
        &COMMENT_SERVICE_ID,
        &REMOVE_COMMENTS_ID,
        &REMOVE_COMMENTS_LIST_ID,
        &REMOVE_COMMENTS_CLASS,
        &MVP_POST_ADD_OR_SCROLL,
        &MVP_POST_ADD,
        &OVERALL_CONSENT,
        &OVERALL_ID,
        &OVERALL_CLASS,
        &OVERALL_HIDDEN_ID,
        &OVERALL_HIDDEN_CLASS,
        &PRECISION_BOTTOM,
        &PRECISION_LINK,
        &COMMENTS_DISCARD_CLASS,
        &COMMENTS_DISCARD_REPLY,
        &COOKIE_CONSENT,
        &AUTHOR_CLASS_SPECIFIC,
        &AUTHOR_ID_GENERIC,
        &AUTHOR_CLASS_GENERIC,
        &AUTHOR_ID_ANY,
        &AUTHOR_CLASS_ANY,
        &AUTHOR_DISCARD_ID,
        &AUTHOR_DISCARD_CLASS,
        &CATEGORIES_DIV_CLASS,
        &TAGS_DIV_CLASS,
        &TITLE_HEADING_CLASS,
    ] {
        assert!(pattern.is_some());
    }
}

#[test]
fn every_upstream_selector_is_ported() {
    let ported: HashSet<String> = ported().into_iter().map(|(name, _)| name).collect();
    let upstream: HashSet<String> = SELECTOR_NAMES
        .iter()
        .map(|&name| name.to_string())
        .collect();
    assert_eq!(ported, upstream);
}

#[test]
fn precision_boundaries_match_python() {
    // oracle: re.search(r"(^|\s)bottom|bottom(\s|$)", s) and re.search(r"(^|\s)link(\s|$)", s)
    let table = [
        ("{}", true),
        ("{}\n", true),
        ("a\x1c{}", true),
        ("{}\x1c", true),
        ("\u{85}{}", true),
        ("Padding-{}-lg", false),
    ];
    for (template, expected) in table {
        for (word, pattern) in [("bottom", &PRECISION_BOTTOM), ("link", &PRECISION_LINK)] {
            let input = template.replace("{}", word);
            assert_eq!(re_test(&input, pattern), expected, "{word} on {input:?}");
        }
    }
}

#[test]
fn cookie_consent_folds_like_python() {
    // oracle: re.search(_COOKIE_CONSENT_RE, s, re.I)
    let table = [
        ("cook\u{130}e-banner", true),
        ("cook\u{131}e-notice", true),
        ("COOKIE_LAW", true),
        ("cooKie-bar", true),
        ("notice__cookie", true),
        ("notice___cookie", false),
        // oracle: True
        ("coo\u{212A}ie-banner", true),
        // oracle: True
        ("con\u{17F}ent-manager", true),
    ];
    for (input, expected) in table {
        assert_eq!(re_test(input, &COOKIE_CONSENT), expected, "on {input:?}");
    }
}

/// The `id` of each node.
fn ids(tree: &Tree, nodes: &[NodeId]) -> Vec<String> {
    nodes
        .iter()
        .map(|&node| attr(tree, node, "id").to_owned())
        .collect()
}

#[test]
fn author_selectors_walk_the_context_and_its_descendants_only() {
    // every element carries the attributes that all four selectors match
    // oracle: html.fromstring(source) with the ctx element found by id; [e.get("id") for e in f(ctx)]
    // for f in xpaths._author_specific, _author_generic, _author_any and _author_discard is
    // ["ctx", "in"] in both sources below
    const MARKED: &str = r#"class="sidebar" itemprop="author name""#;
    let selectors: [(&str, Selector); 4] = [
        ("specific", author_xpaths_0),
        ("generic", author_xpaths_1),
        ("any", author_xpaths_2),
        ("discard", author_discard_xpaths_0),
    ];
    let call = Call::default();

    // a context inside a document: the siblings before and after it are not walked
    let page = format!(
        r#"<html><body><span id="pre" {MARKED}></span><div id="ctx" {MARKED}><span id="in" {MARKED}></span></div><span id="post" {MARKED}></span></body></html>"#
    );
    let tree = parse(&page);
    let ctx = by_id(&tree, "ctx");
    for (name, select) in selectors {
        let found = select(&tree, ctx, &call).unwrap();
        assert_eq!(ids(&tree, &found), ["ctx", "in"], "{name} in a page");
    }

    // a context below a detached root that matches too, beside a matching sibling
    let mut tree = parse("<p></p>");
    let root = tree.new_element("div");
    let ctx = tree.new_element("div");
    let inner = tree.new_element("span");
    let sibling = tree.new_element("span");
    tree.append(root, ctx);
    tree.append(ctx, inner);
    tree.append(root, sibling);
    for (node, id) in [
        (root, "root"),
        (ctx, "ctx"),
        (inner, "in"),
        (sibling, "sib"),
    ] {
        tree.set(node, "id", id);
        tree.set(node, "class", "sidebar");
        tree.set(node, "itemprop", "author name");
    }
    for (name, select) in selectors {
        let found = select(&tree, ctx, &call).unwrap();
        assert_eq!(ids(&tree, &found), ["ctx", "in"], "{name} below a root");
    }
}
