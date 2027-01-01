//! Upstream's tests of the fallback extractors of `external.py` and `readability_lxml.py`.

use trafilatura_rust::__internals::{
    Candidates, compare_extraction, prefer_readability, remove_unlikely_candidates,
    sanitize_article, sanitize_external, score_paragraphs, select_best_candidate,
    transform_misused_divs_into_paragraphs, try_readability,
};

use super::*;

fn parsed(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).unwrap()
}

/// `sanitize_tree(html.fromstring(html), options)`.
fn sanitized(html: &str, options: &Extractor, url: Option<&str>) -> (Tree, NodeId, String) {
    let mut tree = parsed(html);
    let call = Call::default();
    let root = tree.root();
    let (root, text) = sanitize_external(&mut tree, root, &ctx_for(options, &call), url).unwrap();
    (tree, root, text)
}

// upstream: unit_tests.py::test_external
#[test]
fn test_external() {
    let mut options = default_options();
    options.tables = true;
    // remove unwanted elements
    let (_, _, text) = sanitized(
        "<html><body><footer>Test text</footer></body></html>",
        &options,
        None,
    );
    assert_eq!(text.len(), 0);
    let (_, _, text) = sanitized(
        "<html><body><table><th>Test text</th><tr><td>Test</td></tr></table></body></html>",
        &options,
        None,
    );
    assert!(!text.is_empty());
    // strip fancy tags while including links and images
    let page = "<html><body><p>Text here <fancy>Test text</fancy><a href=\"\">with a link</a>.</p><img src=\"test.jpg\"/></body></html>";
    let (tree, root, _) = sanitized(page, &options, None);
    assert_eq!(tree.children(root).count(), 1);
    options.links = true;
    options.images = true;
    let (tree, root, _) = sanitized(page, &options, None);
    for tag in ["graphic", "ref"] {
        assert!(tree.iter(root, &[tag]).next().is_some(), "{tag}");
    }
    // the `target_language` line needs py3langid (OI-4)
    // no tables
    if let Some(apache) = resource_text("apache.html") {
        let kw = Kw::new().fast(false);
        assert!(
            extract(&apache, &kw.tables(true))
                .unwrap()
                .contains("localhost:80")
        );
        let kw = Kw::new().fast(false).tables(false);
        assert!(!extract(&apache, &kw).unwrap().contains("localhost:80"));
    }
    if let Some(scam) = resource_text("scam.html") {
        for fast in [true, false] {
            let kw = Kw::new().fast(fast).tables(false).config(zero_config());
            assert_eq!(extract(&scam, &kw).as_deref(), Some(""), "fast={fast}");
        }
    }
    // invalid XML attributes: namespace colon in attribute key (issue #375)
    let bad_xml = "<p>Testing</p><ul style=\"\" padding:1px; margin:15px\"\"><b>Features:</b> <li>Saves the cost of two dedicated phone lines.</li> al station using Internet or cellular technology.</li> <li>Requires no change to the existing Fire Alarm Control Panel configuration. The IPGSM-4G connects directly to the primary and secondary telephone ports.</li>";
    let result = extract_xml(bad_xml, &Kw::new().fast(false)).unwrap();
    assert!(result.contains("Features"));
}

// upstream: unit_tests.py::test_sanitize_tree_normalizes_images
#[test]
fn test_sanitize_tree_normalizes_images() {
    let mut options = default_options();
    options.images = true;
    let (tree, root, _) = sanitized(
        "<html><body><p>a<img data-src=\"x.jpg\" class=\"c\" alt=\"Arm, 8\" Dynamic Links, 12\" Post\">b<img alt=\"y\">c</p></body></html>",
        &options,
        None,
    );
    let graphics: Vec<_> = tree.iter(root, &["graphic"]).collect();
    assert_eq!(graphics.len(), 1);
    assert_eq!(tree.get(graphics[0], "src"), Some("x.jpg"));
    assert_eq!(tree.get(graphics[0], "alt"), Some("Arm, 8"));
    assert_eq!(tree.node(graphics[0]).attrs.len(), 2);
    assert_eq!(tree.itertext(root).collect::<String>(), "abc");
}

// upstream: unit_tests.py::test_sanitize_tree_absolutizes_links
#[test]
fn test_sanitize_tree_absolutizes_links() {
    let page = format!(
        "<html><body><p><a href=\"/path/page\">link</a> {}</p></body></html>",
        "padding ".repeat(10)
    );
    let mut options = default_options();
    options.links = true;
    let (tree, root, _) = sanitized(&page, &options, Some("https://www.example.org"));
    assert!(
        tree.iter(root, &["ref"])
            .any(|e| tree.get(e, "target") == Some("https://www.example.org/path/page"))
    );
}

// upstream: unit_tests.py::test_sanitize_tree_th_dedup
#[test]
fn test_sanitize_tree_th_dedup() {
    let mut options = default_options();
    options.tables = true;
    let (tree, root, _) = sanitized(
        "<html><body><table><tr><th>A</th><th>B</th></tr><tr><th>C</th><th>D</th></tr><tr><td>1</td><td>2</td></tr></table></body></html>",
        &options,
        None,
    );
    let (head, plain): (Vec<_>, Vec<_>) = tree
        .iterdescendants(root, &["cell"])
        .partition(|&c| tree.get(c, "role") == Some("head"));
    let texts =
        |cells: &[NodeId]| -> Vec<String> { cells.iter().map(|&c| tree.text_content(c)).collect() };
    assert_eq!(texts(&head), ["A", "B"]);
    assert_eq!(texts(&plain), ["C", "D", "1", "2"]);
    // a table with no `<th>` has no head cells
    let (tree, root, _) = sanitized(
        "<html><body><table><tr><td>x</td></tr></table></body></html>",
        &options,
        None,
    );
    assert!(
        tree.iterdescendants(root, &["cell"])
            .all(|c| tree.get(c, "role").is_none())
    );
}

/// The body's first child named `tag`, after `transform_misused_divs_into_paragraphs`.
fn transformed(html: &str, tag: &str) -> (Tree, Option<NodeId>) {
    let mut tree = parsed(html);
    let root = tree.root();
    transform_misused_divs_into_paragraphs(&mut tree, root, None, &Call::default()).unwrap();
    let body = tree.find(root, "body").unwrap();
    let child = tree.children(body).find(|&c| tree.tag(c) == tag);
    (tree, child)
}

// upstream: unit_tests.py::test_readability_div_keeps_inline_link
#[test]
fn test_readability_div_keeps_inline_link() {
    for link in [
        "<a href=\"https://example.org/plots\">three plots</a>",
        "<a href=\"https://example.org/plots\"><b>three plots</b></a>",
    ] {
        let sentence = format!("The garden team measured {link} before planting the seeds.");
        let (tree, paragraph) = transformed(
            &format!("<html><body><div>{sentence}</div></body></html>"),
            "p",
        );
        let paragraph = paragraph.unwrap();
        assert_eq!(
            tree.text_content(paragraph),
            "The garden team measured three plots before planting the seeds."
        );
        let anchor = tree
            .children(paragraph)
            .find(|&c| tree.tag(c) == "a")
            .unwrap();
        assert_eq!(tree.get(anchor, "href"), Some("https://example.org/plots"));
        assert!(tree.find(paragraph, "p").is_none());
    }
}

// upstream: unit_tests.py::test_readability_div_keeps_linked_blocks
#[test]
fn test_readability_div_keeps_linked_blocks() {
    for block in ["div", "p", "blockquote", "article", "aside", "address"] {
        let page = format!(
            "<html><body><div><a href=\"https://example.org/plots\"><{block}>Plot measurements</{block}></a></div></body></html>"
        );
        let (tree, div) = transformed(&page, "div");
        assert!(
            tree.children(div.unwrap()).any(|c| tree.tag(c) == "a"),
            "{block}"
        );
    }
}

// upstream: unit_tests.py::test_readability_div_keeps_link_wrappers
#[test]
fn test_readability_div_keeps_link_wrappers() {
    for content in [
        "<a href=\"https://example.org/plots\">Plot measurements</a>",
        "<span>Garden plan</span><span><a href=\"https://example.org/plots\">Plot measurements</a></span>",
        "<span><img src='a.jpg'/></span> caption",
        "<span><picture></picture></span> caption",
    ] {
        let page = format!("<html><body><div>{content}</div></body></html>");
        let (_, div) = transformed(&page, "div");
        assert!(div.is_some(), "{content}");
    }
}

// upstream: unit_tests.py::test_readability_div_tails_keep_order
#[test]
fn test_readability_div_tails_keep_order() {
    let (tree, div) = transformed(
        "<html><body><div><p>one</p>two<p>three</p>four</div></body></html>",
        "div",
    );
    let texts: Vec<_> = tree
        .children(div.unwrap())
        .map(|p| tree.node(p).text.as_deref().unwrap_or("").to_owned())
        .collect();
    assert_eq!(texts, ["one", "two", "three", "four"]);
}

/// `ReadabilityDocument(tree).sanitize(tree, {})` on `html.fromstring(html)`.
fn sanitized_article(html: &str) -> String {
    let mut tree = parsed(html);
    let root = tree.root();
    sanitize_article(
        &mut tree,
        root,
        None,
        &mut Candidates::default(),
        &Call::default(),
    )
    .unwrap()
}

// upstream: unit_tests.py::test_readability_sanitize_drops_all_matches
#[test]
fn test_readability_sanitize_drops_all_matches() {
    let page = "<div><h2 class=\"comment\"><span><h3 class=\"comment\">a</h3></span></h2><h3 class=\"comment\">b</h3><form>c</form><textarea>d</textarea><form>e</form>text</div>";
    assert_eq!(sanitized_article(page), "<div>text</div>");
}

// upstream: unit_tests.py::test_readability_unlikely_candidates
#[test]
fn test_readability_unlikely_candidates() {
    let mut tree = parsed(
        "<html><body><div class=\"Sidebar\">a</div><div class=\"sidebar\">b</div><div class=\"sidebar-content\">c</div></body></html>",
    );
    let root = tree.root();
    remove_unlikely_candidates(&mut tree, root, &Call::default()).unwrap();
    let texts: Vec<_> = tree
        .iter(root, &["div"])
        .map(|d| tree.text_content(d))
        .collect();
    assert_eq!(texts, ["c"]);
}

// upstream: unit_tests.py::test_readability_scoring_edge_cases
#[test]
fn test_readability_scoring_edge_cases() {
    // a parentless paragraph is not scored
    let mut tree = parsed("<html><body></body></html>");
    let paragraph = tree.new_element("p");
    tree.node_mut(paragraph).text = Some(
        "Some long enough paragraph text. "
            .repeat(3)
            .as_str()
            .into(),
    );
    let candidates = score_paragraphs(&tree, paragraph, &Call::default()).unwrap();
    assert!(select_best_candidate(&candidates).is_none());
    let items: String = (0..101)
        .map(|i| format!("<li>item number {i} with some words</li>"))
        .collect();
    assert_eq!(
        sanitized_article(&format!("<div><div><ul>{items}</ul></div></div>")),
        "<div/>"
    );
}

// upstream: unit_tests.py::test_readability_sanitize_textless_block_between_long_neighbours
#[test]
fn test_readability_sanitize_textless_block_between_long_neighbours() {
    for (words, kept) in [(150, true), (10, false)] {
        let text = "word ".repeat(words);
        let page =
            format!("<article><p>{text}</p><div><img src=\"a.png\"/></div><p>{text}</p></article>");
        assert_eq!(sanitized_article(&page).contains("a.png"), kept, "{words}");
    }
}

// upstream: unit_tests.py::test_compare_extraction_justext_input_cleaned
#[test]
fn test_compare_extraction_justext_input_cleaned() {
    // upstream replaces readability by an empty result; unpatched, it returns the same text
    let long = "This sentence is long enough to be classified as content by itself. ".repeat(3);
    let mut tree = parsed(&format!(
        "<html><body><p>{long}</p><dialog><p>Dialog {long}</p></dialog></body></html>"
    ));
    let options = default_options();
    let call = Call::default();
    let root = tree.root();
    let body = tree.new_element("body");
    let (_, text) = compare_extraction(
        &mut tree,
        root,
        body,
        String::new(),
        &ctx_for(&options, &call),
        None,
        &ParseLimits::default(),
    )
    .unwrap();
    assert_eq!(text, long.trim());
    assert!(tree.find(root, "dialog").is_some());
}

// upstream: unit_tests.py::test_prefer_readability_rejects_raw_json
#[test]
fn test_prefer_readability_rejects_raw_json() {
    let body_tree = parsed("<html><body><p>own text</p></body></html>");
    let body = body_tree.find(body_tree.root(), "body").unwrap();
    let prose = parsed(&format!("<div>{}</div>", "a".repeat(300)));
    let json = parsed(&format!("<div>{{{}</div>", "a".repeat(299)));
    for recall in [false, true] {
        let mut options = default_options();
        if recall {
            options.focus = Focus::Recall;
        }
        options.min_extracted_size = 250;
        let prefers = |algo: &Tree| {
            prefer_readability(&body_tree, body, algo, algo.root(), 100, 300, &options)
        };
        assert!(prefers(&prose));
        assert!(!prefers(&json));
    }
}

/// `etree.tostring(try_readability(html.fromstring(html)))`.
fn readability_output(html: &str) -> String {
    let tree = parsed(html);
    let root = tree.root();
    let (algo, root) =
        try_readability(tree, root, &ParseLimits::default(), &Call::default()).unwrap();
    algo.tostring(root, false, true)
}

// upstream: unit_tests.py::test_extraction_options (the readability lines)
#[test]
fn test_extraction_options_readability() {
    let page = format!("<html><body><p>{}</p></body></html>", "Text. ".repeat(10));
    let result = readability_output(&page);
    assert!(result.len() > 10);
    assert!(result.contains("Text"));
    let page = format!(
        "<html><body><div><p>{}</p><div><p>A caption that is long enough to count.</p><embed>Test</embed></div></div></body></html>",
        "Text. ".repeat(10)
    );
    let result = readability_output(&page);
    assert!(result.contains("Text"));
    assert!(!result.contains("Test"));
}
