//! Port of upstream `tests/jt_unit_tests.py`: the jusText-derived fallback.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::indexing_slicing)]

use std::borrow::Cow;
use std::collections::HashSet;

use trafilatura_rust::__internals::{
    Config, Ctx, Extractor, Format, LocalName, NodeId, Paragraph, ParseLimits, Tree,
    extract_paragraphs, justext_rescue, parse_document, trim, try_justext,
};
use trafilatura_rust::Call;

fn load(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).unwrap()
}

fn paragraphs(tree: &Tree) -> Vec<Paragraph> {
    let mut out = load("<p></p>");
    extract_paragraphs(tree, tree.root(), &mut out, None, &Call::default()).unwrap()
}

/// The text of each block `try_justext` builds, list items one by one.
fn texts_of(tree: &Tree) -> Vec<String> {
    let options = options(false);
    let call = Call::default();
    let ctx = Ctx::new(Cow::Borrowed(&options), &call);
    let (out, body) = try_justext(tree, tree.root(), &ctx, None, None).unwrap();
    out.children(body)
        .flat_map(|child| match out.tag(child) {
            "list" => out.children(child).collect(),
            _ => vec![child],
        })
        .map(|block| out.text_content(block))
        .collect()
}

fn texts(html: &str) -> Vec<String> {
    texts_of(&load(html))
}

fn kinds(html: &str) -> Vec<&'static str> {
    paragraphs(&load(html))
        .into_iter()
        .map(|p| p.kind.tag())
        .collect()
}

/// Upstream's default `Extractor()`, or with `markup` its XML one with links, formatting and images.
fn options(markup: bool) -> Extractor {
    let format = if markup { Format::Xml } else { Format::Txt };
    let mut options = Extractor::new(
        Config::default(),
        format,
        false,
        false,
        markup.then_some(true),
        false,
        false,
        HashSet::new(),
        HashSet::new(),
    );
    options.links = markup;
    options.images = markup;
    if markup {
        options.url = Some("https://example.org/a/".to_owned());
    }
    options
}

/// `try_justext(html.fromstring(html), None)`.
fn justext(html: &str) -> (Tree, NodeId) {
    let tree = load(html);
    let options = options(false);
    let call = Call::default();
    let ctx = Ctx::new(Cow::Borrowed(&options), &call);
    try_justext(&tree, tree.root(), &ctx, None, None).unwrap()
}

/// The result of `justext_rescue` with the markup options: its body's children as XML, and its text.
fn rescue(html: &str) -> (Vec<String>, String) {
    let tree = load(html);
    let options = options(true);
    let call = Call::default();
    let ctx = Ctx::new(Cow::Borrowed(&options), &call);
    let candidate = justext_rescue(&tree, tree.root(), &ctx, options.url.as_deref(), None).unwrap();
    let xml = candidate
        .tree
        .children(candidate.body)
        .map(|child| candidate.tree.tostring(child, false, true))
        .collect();
    (xml, candidate.text)
}

fn children(tree: &Tree, node: NodeId) -> Vec<NodeId> {
    tree.children(node).collect()
}

/// The tag and child count of each child of `body`.
fn shape(tree: &Tree, body: NodeId) -> Vec<(&str, usize)> {
    tree.children(body)
        .map(|elem| (tree.tag(elem), tree.child_count(elem)))
        .collect()
}

/// The `rend` and child count of each child of `body`.
fn list_types(tree: &Tree, body: NodeId) -> Vec<(Option<&str>, usize)> {
    tree.children(body)
        .map(|elem| (tree.get(elem, "rend"), tree.child_count(elem)))
        .collect()
}

#[test]
fn test_justext_hardening() {
    // Unusable input gives an empty body. Upstream's `None` tree and extra argument are type
    // errors here.
    let my_html = r#"<html><head><meta http-equiv="content-language" content="EN"/></head><body><div="article-body"><p>Text.<!-- comment --><?php echo "This is a PHP processing instruction"; ?></p></div></body></html>"#;
    let (tree, body) = justext(my_html);
    assert_eq!(tree.tostring(body, false, true), "<body/>");
}

#[test]
fn test_justext_lite() {
    // block segmentation, link density, copyright and select rules, context revision of short
    // blocks, block kinds
    let long = "This sentence is long enough to be classified as content by itself. ".repeat(3);
    let t = long.trim();
    let my_html = format!(
        "<html><body><div><p>{long}</p><p>Short line.</p><p>{long}<!-- note -->More.</p>\
         <ul><li><a href=\"#\">Home</a></li><li><a href=\"#\">About</a></li></ul>\
         <p>© 2026 Company</p><select><option>{long}</option></select><div><br></div></div></body></html>"
    );
    assert_eq!(texts(&my_html), [t, "Short line.", &format!("{long}More.")]);
    // text after a select is not part of it
    let my_html = format!(
        "<html><body><div><select><option>{long}</option></select>{long}</div></body></html>"
    );
    assert_eq!(texts(&my_html), [t]);
    // a short block next to boilerplate only is dropped
    let my_html = format!(
        "<html><body><p>{long}</p><div><a href=\"#\">{long}</a></div><p>Short line.</p></body></html>"
    );
    assert_eq!(texts(&my_html), [t]);
    // a short block after a near-good one is kept, the near-good one follows its good neighbour
    let mid = "A medium paragraph, longer than fifty characters but short.";
    let my_html = format!(
        "<html><body><div><a href=\"#\">Home</a> <a href=\"#\">About us</a></div><p>{mid}</p><p>Short line.</p><p>{long}</p></body></html>"
    );
    assert_eq!(texts(&my_html), [mid, "Short line.", t]);
    // same on the right side
    let my_html = format!(
        "<html><body><p>{long}</p><p>Short line.</p><p>{mid}</p><div><a href=\"#\">Home</a> <a href=\"#\">About us</a></div></body></html>"
    );
    assert_eq!(texts(&my_html), [t, "Short line.", mid]);
    // whitespace between inline elements separates words
    let my_html = format!("<html><body><p>{long}<b>one</b> <i>two</i></p></body></html>");
    assert_eq!(texts(&my_html), [format!("{long}one two")]);
    // line breaks are kept, other whitespace is collapsed
    let mut root = Tree::new(LocalName::from("body"), Box::default());
    let p = root.new_element("p");
    root.node_mut(p).text = Some(format!("{long}\r  {long}").into());
    root.append(root.root(), p);
    assert_eq!(texts_of(&root), [format!("{t}\n{t}")]);
    // nested link text counts towards link density
    let my_html = format!(
        "<html><body><p>{long}</p><p><a href=\"#\">x <b>{long}</b></a> tail</p></body></html>"
    );
    assert_eq!(texts(&my_html), [t]);
    // hidden data blobs and scrolling link farms are skipped, their tail stays
    let my_html = format!(
        "<html><body><p>{long}</p><textarea hidden>{long}</textarea>{long}<marquee>{long}</marquee></body></html>"
    );
    assert_eq!(texts(&my_html), [t, t]);
    let my_html = format!(
        "<html><body><p>{long}foo<textarea>x</textarea>bar<marquee>x</marquee>baz</p></body></html>"
    );
    assert_eq!(texts(&my_html), [format!("{long}foo bar baz")]);
    // markup held as text in raw-text fallbacks is skipped, a noscript with children or plain
    // text stays
    let markup = format!("&lt;div class='ad'&gt;{long}&lt;/div&gt;");
    let my_html = format!(
        "<html><body><p>{long}<iframe>{markup}</iframe>after</p><noscript>{markup}</noscript></body></html>"
    );
    assert_eq!(texts(&my_html), [format!("{long}after")]);
    let my_html = format!(
        "<html><body><noscript><p>{long}</p></noscript><noscript>{long}</noscript></body></html>"
    );
    assert_eq!(texts(&my_html), [t, t]);
    // hidden blocks are skipped with their tail kept, click-to-open panels stay
    let my_html = format!(
        "<html><body><div>{long}<div style=\"display: none\">{long}</div>after</div>\
         <div class=\"faq-answer\" style=\"display:none\">{long}</div></body></html>"
    );
    assert_eq!(texts(&my_html), [format!("{long}after"), t.to_owned()]);
    // the page and the root of the walk are never skipped
    let my_html = format!(
        "<html style=\"display:none\"><body style=\"display: none\"><p>{long}</p></body></html>"
    );
    assert_eq!(texts(&my_html), [t]);
    let mut root = Tree::new(LocalName::from("div"), Box::default());
    root.set(root.root(), "style", "display:none");
    let p = root.new_element("p");
    root.node_mut(p).text = Some(long.clone().into());
    root.append(root.root(), p);
    assert_eq!(texts_of(&root), [t]);
    // no stopwords: scripts without a jusText stoplist are classified like the others
    let thai = "ภาษาไทยเป็นภาษาราชการของประเทศไทยและมีผู้พูดหลายสิบล้านคนทั่วประเทศ ".repeat(3);
    let amharic = "አማርኛ የኢትዮጵያ የሥራ ቋንቋ ሲሆን በብዙ ሚሊዮን ሰዎች ይነገራል። ".repeat(4);
    let my_html = format!(
        "<html><body><div><a href=\"#\">หน้าแรก</a></div><p>{thai}</p><p>{amharic}</p></body></html>"
    );
    assert_eq!(texts(&my_html), [thai.trim(), amharic.trim()]);
    // namespaced tags, deep trees
    let my_html = format!(
        "<html xmlns=\"http://www.w3.org/1999/xhtml\"><body><p>{long}</p><p>{long}</p></body></html>"
    );
    assert_eq!(texts(&my_html).len(), 2);
    let mut root = Tree::new(LocalName::from("body"), Box::default());
    let mut elem = root.root();
    for _ in 0..5000 {
        let child = root.new_element("div");
        root.append(elem, child);
        elem = child;
    }
    let p = root.new_element("p");
    root.node_mut(p).text = Some(long.clone().into());
    root.append(elem, p);
    assert_eq!(texts_of(&root), [t]);
    // basic_cleaning targets are skipped with their tail kept, the input tree is left untouched
    let my_html = format!(
        "<html><body><div>{long}<aside>{long}</aside>tail</div><div id=\"cookie-banner\"><p>{long}</p></div><p>{long}</p></body></html>"
    );
    let tree = load(&my_html);
    let before = tree.tostring(tree.root(), false, true);
    assert_eq!(texts_of(&tree), [format!("{long}tail"), t.to_owned()]);
    assert_eq!(tree.tostring(tree.root(), false, true), before);
    // block kinds from the enclosing tags, lists grouped in the output
    let my_html = format!(
        "<html><body><h2><span>{long}</span></h2><ul><li>{long}</li><li><p>{long}</p></li></ul>\
         <pre>{long}</pre><blockquote><p>{long}</p></blockquote><div>{long}</div></body></html>"
    );
    assert_eq!(kinds(&my_html), ["h2", "ul", "ul", "code", "quote", "p"]);
    let (result, body) = justext(&my_html);
    let tags: Vec<&str> = result
        .iter(body, &[])
        .map(|elem| result.tag(elem))
        .collect();
    assert_eq!(
        tags,
        ["body", "head", "list", "item", "item", "code", "quote", "p"]
    );
    assert_eq!(result.get(children(&result, body)[0], "rend"), Some("h2"));
    // list types, an ol next to a ul starts a new list
    let (result, body) = justext(&format!(
        "<html><body><ol><li>{long}</li><li>{long}</li></ol><ul><li>{long}</li></ul></body></html>"
    ));
    assert_eq!(
        list_types(&result, body),
        [(Some("ol"), 2), (Some("ul"), 1)]
    );
    // adjacent lists of the same type stay apart, code in a list item stays code
    let (result, body) = justext(&format!(
        "<html><body><ul><li>{long}</li></ul><ul><li>{long}</li><li><pre>{long}</pre></li></ul></body></html>"
    ));
    assert_eq!(
        shape(&result, body),
        [("list", 1), ("list", 1), ("code", 0)]
    );
    // a nested list is flattened into its outermost list, which keeps its type
    let (result, body) = justext(&format!(
        "<html><body><ul><li>{long}<ol><li>{long}</li></ol></li><li>{long}</li></ul></body></html>"
    ));
    assert_eq!(list_types(&result, body), [(Some("ul"), 3)]);
    // adjacent definition lists stay apart
    let (result, body) = justext(&format!(
        "<html><body><dl><dt>{long}</dt><dd>{long}</dd></dl><dl><dt>{long}</dt></dl></body></html>"
    ));
    assert_eq!(shape(&result, body), [("list", 2), ("list", 1)]);
    // characters lxml rejects are removed from the text, the rest of the output stays
    let (result, body) = justext(&format!(
        "<html><body><p>{long}</p><p>{long}x\u{1}y\u{200c}z</p></body></html>"
    ));
    let endings: Vec<String> = result
        .children(body)
        .map(|elem| {
            let text = result.node(elem).text.as_deref().unwrap_or("");
            let mut last: Vec<char> = text.chars().rev().take(4).collect();
            last.reverse();
            last.into_iter().collect()
        })
        .collect();
    assert_eq!(endings, ["elf.", "xy\u{200c}z"]);
    // only the direct parent makes a heading: an unclosed one can hold the rest of the page
    let my_html = format!("<html><body><h1>{long}<div>{long}</div></h1></body></html>");
    assert_eq!(kinds(&my_html), ["h1", "p"]);
    // code keeps its indentation and line breaks, also between inline elements
    let code = format!("def f(x):\n    if x:\n        return x  # {long}");
    let my_html = format!(
        "<html><body><pre>\n{code}<br><span>a</span>\n    <span>b</span>\n</pre></body></html>"
    );
    assert_eq!(texts(&my_html), [format!("{code}\na\n    b")]);
    // hidden styles in any case and spacing
    let my_html = format!(
        "<html><body><p>{long}</p><div style=\"DISPLAY : NONE\">{long}</div></body></html>"
    );
    assert_eq!(texts(&my_html), [t]);
    // the page title is left out, HTML5 sections end a block
    let my_html = format!(
        "<html><head><title>{long}</title></head><body><section>{long}</section><section>{long}</section></body></html>"
    );
    assert_eq!(texts(&my_html), [t, t]);
}

#[test]
fn test_justext_lite_markup() {
    // links, formatting and images follow the options, the plain text stays the same
    let long = "This sentence is long enough to be classified as content by itself. ".repeat(3);
    let t = long.trim();
    let my_html = format!(
        "<html><body><p>{long}<b>bold</b>, <a href=\"/x\">a <i>link</i></a><span> and</span> <img src=\"a.jpg\"> end.</p>\
         <em><div>{long}</div><div>{long}</div></em><p>{long}x <code>y </code>\n z</p></body></html>"
    );
    let (plain, body) = justext(&my_html);
    let elements = children(&plain, body);
    let counts: Vec<usize> = elements.iter().map(|&e| plain.child_count(e)).collect();
    assert_eq!(counts, [0, 0, 0, 1]);
    assert_eq!(
        plain.node(elements[0]).text.as_deref(),
        Some(format!("{long}bold, a link and end.").as_str())
    );
    assert_eq!(
        plain.tostring(elements[3], false, true),
        format!("<p>{long}x <code>y</code>\nz</p>")
    );
    let (xml, text) = rescue(&my_html);
    assert_eq!(
        xml[0],
        format!(
            "<p>{long}<hi rend=\"#b\">bold</hi>, <ref target=\"https://example.org/x\">a <hi rend=\"#i\">link</hi></ref> and \
             <graphic src=\"https://example.org/a/a.jpg\"/>end.</p>"
        )
    );
    // formatting around blocks is reopened in each of them
    let italic = format!("<p><hi rend=\"#i\">{t}</hi></p>");
    assert_eq!(xml[1..3], [italic.clone(), italic]);
    // the length is the one of the plain text, without spaces at element boundaries
    let joined: Vec<String> = elements.iter().map(|&e| plain.text_content(e)).collect();
    assert_eq!(text, trim(&joined.join(" ")));
    // headings and list items keep their markup, an image leaves its link, attributes lose
    // control characters
    let my_html = format!(
        "<html><body><h2>{long}<b>h</b></h2><ul><li>{long}<b>i</b></li></ul>\
         <p>{long}<a href=\"/z\u{1}\"><img src=\"b.jpg\" alt=\"p\u{b}q\">pic</a></p></body></html>"
    );
    assert_eq!(
        rescue(&my_html).0,
        [
            format!("<head rend=\"h2\">{long}<hi rend=\"#b\">h</hi></head>"),
            format!("<list rend=\"ul\"><item>{long}<hi rend=\"#b\">i</hi></item></list>"),
            format!(
                "<p>{long}<graphic src=\"https://example.org/a/b.jpg\" alt=\"pq\"/><ref target=\"https://example.org/z\">pic</ref></p>"
            ),
        ]
    );
    // lazy-loaded images, as in image_src
    let (xml, _) = rescue(&format!(
        "<html><body><p>{long}<img data-src-large=\"c.jpg\"></p></body></html>"
    ));
    assert_eq!(
        xml[0],
        format!("<p>{t}<graphic src=\"https://example.org/a/c.jpg\"/></p>")
    );
}

#[test]
fn test_justext_lite_leaves_dialogs_out() {
    // An overlay (sign-up, newsletter choices, cookie notice) is interface, not the page's text.
    let choices: String = ["Weekly", "Daily", "Politics"]
        .iter()
        .map(|name| {
            format!(
                "<label><input type='checkbox'><span>{name}: the week's finest content carefully selected to bring you \
                 the best articles directly in your inbox, once per week, every week of the year.</span></label>"
            )
        })
        .collect();
    let story: String = (0..4)
        .map(|number| {
            format!(
                "<p>Paragraph {number}: the council confirmed on Saturday that bridge number {number} will open to \
                 traffic next month, after the repairs that closed it for most of the year were finished early.</p>"
            )
        })
        .collect();
    for (opening, closing) in [
        ("<dialog open>", "</dialog>"),
        (r#"<div class="modal" role="dialog">"#, "</div>"),
        (r#"<div class="consent" role="AlertDialog">"#, "</div>"),
    ] {
        let my_html =
            format!("<html><body>{opening}{choices}{closing}<div>{story}</div></body></html>");
        let joined = texts(&my_html).join(" ");
        assert!(!joined.contains("finest content"), "{opening}");
        assert!(joined.contains("bridge number 3"), "{opening}");
        let (result, body) = justext(&my_html);
        let all: Vec<&str> = result.itertext(body).collect();
        assert!(
            !trim(&all.join(" ")).contains("finest content"),
            "{opening}"
        );
    }
}
