use super::*;

#[test]
fn id_and_fingerprint_only_outside_txt() {
    let main = main_text();
    let page = main_page(COMMENT_DIV);
    // oracle: scripts/oracle.sh 'from trafilatura import core
    //   from trafilatura.settings import Extractor
    //   from trafilatura.utils import load_html
    //   from lxml import etree
    //   p = lambda t, n: "".join("%s sentence number %d says something quite different about its subject. " % (t, i) for i in range(n))
    //   M = p("Main", 5).strip()
    //   page = "<html><head><title>T</title></head><body><article><p>" + M + "</p></article><div id=\"comments\"><p>One comment here</p><p>Second reply here</p></div></body></html>"
    //   ds = [core._internal_extraction(page, record_id="7", options=Extractor(output_format=f, fast=True, dedup=False)) for f in ("txt", "markdown", "html")]
    //   print([(repr(d.text.replace(M, "M")), d.id, d.fingerprint is not None, d.raw_text == M) for d in ds])'
    //   prints text (the main text as M), id, whether a fingerprint is set, and raw_text == the main text,
    //   for txt, markdown and html
    // (format, text, id, fingerprint set)
    let rows = [
        (
            Format::Txt,
            format!("{main}\nOne comment here\nSecond reply here"),
            None,
            false,
        ),
        (
            Format::Markdown,
            format!("{main}\n\nOne comment here\n\nSecond reply here"),
            None,
            false,
        ),
        (
            Format::Html,
            format!("<html>\n  <body>\n    <p>{main}</p>\n  </body>\n</html>"),
            Some("7"),
            true,
        ),
    ];
    for (format, text, id, fingerprint) in rows {
        let doc = internal_page(&page, Some("7"), &bare_options(format, true)).unwrap();
        assert_eq!(doc.text.as_deref(), Some(text.as_str()), "{format:?}");
        assert_eq!(doc.id.as_deref(), id, "{format:?}");
        assert_eq!(doc.fingerprint.is_some(), fingerprint, "{format:?}");
        assert_eq!(doc.raw_text.as_deref(), Some(main.as_str()), "{format:?}");
    }
    // oracle: core._internal_extraction(page, options=Extractor(output_format="html", fast=True,
    //   dedup=False)): d.id is None and d.fingerprint is not None
    let doc = internal_page(&page, None, &bare_options(Format::Html, true)).unwrap();
    assert_eq!(doc.id, None);
    assert!(doc.fingerprint.is_some());
}

#[test]
fn caller_tree_untouched() {
    let page = main_page(COMMENT_DIV);
    let tree = load(&page);
    let root = tree.root();
    let before = tree.tostring(root, false, true);
    let options = bare_options(Format::Python, true);
    let from_tree = bare(Source::Tree(&tree, root), &options).unwrap();
    // oracle: scripts/oracle.sh 'from trafilatura import core
    //   from trafilatura.settings import Extractor
    //   from trafilatura.utils import load_html
    //   from lxml import etree
    //   p = lambda t, n: "".join("%s sentence number %d says something quite different about its subject. " % (t, i) for i in range(n))
    //   fp = lambda b, h="": "<html><head><title>T</title>" + h + "</head><body>" + b + "</body></html>"
    //   M = p("Main", 5).strip()
    //   art = "<article><p>" + p("Main", 5) + "</p></article>"
    //   cm = "<div id=\"comments\"><p>One comment here</p><p>Second reply here</p></div>"
    //   o = Extractor(output_format="python", fast=True, dedup=False)
    //   page = fp(art + cm)
    //   tree = load_html(page)
    //   before = etree.tostring(tree)
    //   d = core.bare_extraction(tree, options=o)
    //   print(etree.tostring(tree) == before, repr(d.comments), d.text == core.bare_extraction(page, options=o).text)'
    //   prints True, the comments text, True
    assert_eq!(tree.tostring(root, false, true), before);
    // oracle: the Document of a tree source equals that of the string source: text, comments
    let from_input = bare_page(&page, &options).unwrap();
    assert_eq!(from_tree.text, from_input.text);
    assert_eq!(
        from_tree.comments.as_deref(),
        Some("One comment here\nSecond reply here")
    );
    assert_eq!(body_xml(&from_tree), body_xml(&from_input));
}

#[test]
fn deep_caller_tree_on_small_stack() {
    // oracle: tree = html.fromstring("<html><body><p>root text</p></body></html>"); node = the
    //   body; 3000 times node = SubElement(node, "div"); node.text = DEEP; core.bare_extraction(tree,
    //   options=Extractor(output_format=f, fast=True, dedup=False) with min_output_size and
    //   min_extracted_size 0): d.text, etree.tostring(d.body) (depth 2: the body and its paragraphs)
    const DEEP: &str =
        "Deep text long enough to be kept by the extractor, appearing at the very bottom.";
    let outcome = std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            let mut tree = Tree::new(LocalName::from("html"), Vec::new());
            let root = tree.root();
            let body = tree.new_element("body");
            tree.append(root, body);
            let p = element(&mut tree, "p", Some("root text"), None);
            tree.append(body, p);
            let mut node = body;
            for _ in 0..3000 {
                let div = tree.new_element("div");
                tree.append(node, div);
                node = div;
            }
            tree.node_mut(node).text = Some(DEEP.to_owned());
            let mut options = bare_options(Format::Python, true);
            options.min_output_size = 0;
            options.min_extracted_size = 0;
            let doc = bare(Source::Tree(&tree, root), &options).unwrap();
            let mut txt = bare_options(Format::Txt, true);
            txt.min_output_size = 0;
            txt.min_extracted_size = 0;
            let call = Call::default();
            let ctx = Ctx {
                options: Cow::Borrowed(&txt),
                call: &call,
            };
            let rendered = internal_extraction(
                Source::Tree(&tree, root),
                None,
                &ctx,
                &ParseLimits::default(),
            )
            .unwrap();
            (body_xml(&doc), doc.text, rendered.text)
        })
        .unwrap()
        .join()
        .unwrap();
    let expected_text = format!("root text\n{DEEP}");
    assert_eq!(
        outcome.0,
        format!("<body><p>root text</p><p>{DEEP}</p></body>")
    );
    assert_eq!(outcome.1.as_deref(), Some(expected_text.as_str()));
    // oracle: core.extract(tree, options=Extractor(output_format="txt", ...)) == d.text
    assert_eq!(outcome.2.as_deref(), Some(expected_text.as_str()));
}

#[test]
fn prepare_tree_copies_backup_only_when_asked() {
    const PAGE: &str = "<html><body><article><p>Main text of the article</p><script>var a = 1;</script></article></body></html>";
    let options = cascade_options(false, false, false);
    let call = Call::default();
    let ctx = Ctx {
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let prepare = |keep_backup: bool| {
        let mut tree = load(PAGE);
        let root = tree.root();
        let (cleaned, backup) = prepare_tree(&mut tree, root, &ctx, None, keep_backup).unwrap();
        let dump = crate::dom::dump_from(&tree, cleaned);
        (tree.len(), backup.is_some(), dump)
    };
    let (kept_len, kept, kept_dump) = prepare(true);
    let (dropped_len, dropped, dropped_dump) = prepare(false);
    assert!(kept);
    assert!(!dropped);
    assert!(kept_len > dropped_len);
    assert_eq!(kept_dump, dropped_dump);
}

// ---------------------------------------------------------------------- mixed recursive shapes

use crate::api::tests::stack::TREE_FORMATS;
use crate::api::{Input, Options, settings_format};
use crate::dom::MAX_DEPTH;

// The recursion edges of `src/`: every function that recurses past one nesting level of the tree, found by a
// call-graph scan of all functions and checked against `codegraph callers`, with the entries into it.
//
// Extraction:
//   `define_newelem`, self: through a carried child (`hi ref del code graphic`) or any `lb`. Entered from
//     `process_nested_elements`, `handle_paragraphs` (`wraps_inline`) and `fill_cell`.
//   `handle_lists` <-> `process_nested_elements`: a nested `list` at any depth below an item. Entered from
//     `handle_textelem` (a list), `fill_cell` (a list) and `handle_quotes` (through `handle_textelem`).
//   `handle_textelem` -> `handle_table` -> `fill_cell` -> `handle_textelem` is a cycle in the call graph only:
//     every table below a table is in `nested_elems`, which the cell walk skips, so `fill_cell` never reaches
//     `handle_table`.
// Output (`xml_to_text`, after extraction, a separate stage):
//   `collect_inline_text` <-> `replace_text` (entered from `replace_element_text` and `open_element`),
//   `process_element`, `escape_and_convert_math_tree`, `collapse_emphasis`, `merge_adjacent_hi`.
//
// Counting rule: the count starts at 0 where a stage driver enters a walk, grows by 1 on each recursive call
// into a deeper element and stays on a call on the same element; nested walks of one stage carry the count.
// For `L` levels of `ul > li` and `n` levels of `b` and `i` below them, in a caller tree:
//   extraction count  L + n - 2, or L - 1 with no inline chain
//   output count      2L + 3 + n below `table > tr > td` (`body` is 0), 2L + n directly under `body`
// and for `p` over `b, i, (br, b)...` of m elements: extraction m - 1, output m + 1. A list level is two
// output levels, so a tree at MAX_DEPTH extraction steps is deeper in output. Each shape is therefore run
// twice: sized to MAX_DEPTH in extraction and run through the extraction stage alone, and sized to MAX_DEPTH in
// output and run through every format. The output sizing asserts its depth on the extracted tree.
//
// Thresholds, `--profile dev`, found by shrinking the thread stack until the shape overflows. The stack rounds
// to 64 KiB steps and a test thread needs about 130 KiB for the pipeline alone, so each figure is the smallest
// passing size of a bisection to 4 KiB. Extraction stage at MAX_DEPTH steps (KiB): a pure list chain 260, lists
// and an inline chain 260 to 283 (260 from 128 list levels up), an inline chain below a cell or a list 323,
// the `lb` chain 323. Output stage at MAX_DEPTH steps, every shape and format: 386. Before `handle_lists` and
// `process_nested_elements` moved their non-recursive work into helpers, a list step cost 2,320 bytes and the
// pure list chain needed 579 KiB in extraction. Each whole test below, and the parsed page, passes down to 386 KiB.

const STACK_BYTES: usize = 512 * 1024;

fn on_small_stack(check: impl FnOnce() + Send + 'static) {
    std::thread::Builder::new()
        .stack_size(STACK_BYTES)
        .spawn(check)
        .unwrap()
        .join()
        .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
}

/// Appends `tags` one inside the next below `parent`, each with its own sentence, and returns the innermost.
fn nest_tags(tree: &mut Tree, mut parent: NodeId, tags: Vec<&'static str>) -> NodeId {
    for (level, tag) in tags.into_iter().enumerate() {
        let text = format!("Level {level} keeps this sentence of prose. ");
        let node = element(tree, tag, Some(&text), None);
        tree.append(parent, node);
        parent = node;
    }
    parent
}

fn alternate(first: &'static str, second: &'static str, count: usize) -> Vec<&'static str> {
    (0..count)
        .map(|index| if index % 2 == 0 { first } else { second })
        .collect()
}

/// `html > body`, and the body.
fn page_tree() -> (Tree, NodeId) {
    let mut tree = Tree::new(LocalName::from("html"), Vec::new());
    let root = tree.root();
    let body = tree.new_element("body");
    tree.append(root, body);
    (tree, body)
}

/// `body` (inside `table > tr > td` when `in_cell`) over `list_levels` of `ul > li` over `inline_levels` of
/// `b` and `i`.
fn list_tree(in_cell: bool, list_levels: usize, inline_levels: usize) -> Tree {
    let (mut tree, body) = page_tree();
    let mut parent = body;
    if in_cell {
        parent = nest_tags(&mut tree, parent, vec!["table", "tr", "td"]);
    }
    parent = nest_tags(&mut tree, parent, alternate("ul", "li", list_levels * 2));
    nest_tags(&mut tree, parent, alternate("b", "i", inline_levels));
    tree
}

/// A paragraph over `levels` elements: `b`, `i`, then `br` and `b` alternately, so that `define_newelem`
/// reaches an `lb` that holds a `b`.
fn lb_tree(levels: usize) -> Tree {
    let (mut tree, body) = page_tree();
    let paragraph = nest_tags(&mut tree, body, vec!["p"]);
    let mut tags = vec!["b", "i"];
    tags.extend(alternate("br", "b", levels - 2));
    nest_tags(&mut tree, paragraph, tags);
    tree
}

fn recall_options(format: Format) -> Extractor {
    let mut options = options(format, format == Format::XmlTei);
    options.focus = Focus::Recall;
    options.formatting = true;
    options.links = true;
    options.images = true;
    options.min_output_size = 0;
    options.min_extracted_size = 0;
    options
}

fn depth_below(tree: &Tree, id: NodeId) -> usize {
    tree.children(id)
        .map(|child| 1 + depth_below(tree, child))
        .max()
        .unwrap_or(0)
}

/// The extraction stage alone on a copy of `tree`, as `bare_extraction_pass` runs it; the text is not empty.
fn assert_extracts(tree: &Tree, name: &str) {
    let options = recall_options(Format::Txt);
    let call = Call::default();
    let ctx = Ctx {
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let mut copy = Tree::new(LocalName::from("html"), Vec::new());
    let copied = tree.copy_into(tree.root(), &mut copy, &call).unwrap();
    let (cleaned, _) = prepare_tree(&mut copy, copied, &ctx, None, false).unwrap();
    let (postbody, text) = extract_content(&mut copy, cleaned, &ctx).unwrap();
    assert!(!text.is_empty(), "{name}: empty text");
    assert!(
        copy.itertext(postbody).next().is_some(),
        "{name}: empty body"
    );
}

/// Every format of `TREE_FORMATS` on `tree`: `Ok` and a text that is not empty. The output of the tree is
/// `MAX_DEPTH` deep, as the `bare_extraction` document tree shows.
fn assert_output_fits(tree: &Tree, name: &str) {
    let document = bare(
        Source::Tree(tree, tree.root()),
        &recall_options(Format::Python),
    )
    .unwrap();
    assert_eq!(
        depth_below(&document.tree, document.body),
        MAX_DEPTH,
        "{name}: output depth"
    );
    for format in TREE_FORMATS {
        let options = recall_options(settings_format(format));
        let call = Call::default();
        let ctx = Ctx {
            options: Cow::Borrowed(&options),
            call: &call,
        };
        let document = internal_extraction(
            Source::Tree(tree, tree.root()),
            None,
            &ctx,
            &ParseLimits::default(),
        )
        .unwrap_or_else(|error| panic!("{name}, {format:?}: {error:?}"));
        assert!(
            document.text.is_some_and(|text| !text.is_empty()),
            "{name}, {format:?}: empty text"
        );
    }
}

#[test]
fn cell_list_inline_chain_fits_512k_stack() {
    on_small_stack(|| {
        for lists in [1, 64, 128, 192, 256] {
            let tree = list_tree(true, lists, MAX_DEPTH + 2 - lists);
            assert_extracts(&tree, &format!("cell, {lists} lists, extraction"));
        }
        for lists in [1, 32, 64, 96, 125] {
            let tree = list_tree(true, lists, MAX_DEPTH - 3 - 2 * lists);
            assert_output_fits(&tree, &format!("cell, {lists} lists, output"));
        }
    });
}

#[test]
fn list_over_inline_chain_fits_512k_stack() {
    on_small_stack(|| {
        for lists in [1, 64, 128, 192, 256] {
            let tree = list_tree(false, lists, MAX_DEPTH + 2 - lists);
            assert_extracts(&tree, &format!("list, {lists} lists, extraction"));
        }
        for lists in [1, 32, 64, 96, 127] {
            let tree = list_tree(false, lists, MAX_DEPTH - 2 * lists);
            assert_output_fits(&tree, &format!("list, {lists} lists, output"));
        }
    });
}

#[test]
fn list_chain_fits_512k_stack() {
    on_small_stack(|| {
        assert_extracts(
            &list_tree(false, MAX_DEPTH + 1, 0),
            "list chain, extraction",
        );
        assert_output_fits(&list_tree(false, MAX_DEPTH / 2, 0), "list chain, output");
    });
}

#[test]
fn lb_inline_chain_fits_512k_stack() {
    on_small_stack(|| {
        assert_extracts(&lb_tree(MAX_DEPTH + 1), "lb chain, extraction");
        assert_output_fits(&lb_tree(MAX_DEPTH - 1), "lb chain, output");
    });
}

#[test]
fn parsed_mixed_shapes_fit_512k_stack() {
    // The parser keeps `MAX_DEPTH` levels: `html`, `body`, then `table > tr > td` when `in_cell`.
    let page = |in_cell: bool, lists: usize| {
        let (open, close, fixed) = if in_cell {
            ("<table><tr><td>", "</td></tr></table>", 5)
        } else {
            ("", "", 2)
        };
        let inline = MAX_DEPTH - fixed - 2 * lists;
        let mut html = format!("<html><head><title>Mixed</title></head><body>{open}");
        let mut closing = String::new();
        for level in 0..lists * 2 + inline {
            let (tag, end) = match (level < lists * 2, level % 2) {
                (true, 0) => ("ul", "</ul>"),
                (true, _) => ("li", "</li>"),
                (false, 0) => ("b", "</b>"),
                (false, _) => ("i", "</i>"),
            };
            html.push_str(&format!(
                "<{tag}> Level {level} keeps this sentence of prose. "
            ));
            closing.insert_str(0, end);
        }
        format!("{html}{closing}{close}</body></html>")
    };
    on_small_stack(move || {
        for (in_cell, lists) in [(true, 40), (true, 100), (false, 40), (false, 127)] {
            let html = page(in_cell, lists);
            for format in TREE_FORMATS {
                let text = Options::new()
                    .format(format)
                    .focus(Focus::Recall)
                    .formatting(true)
                    .links(true)
                    .images(true)
                    .tables(true)
                    .build()
                    .extract(&Input::text(&html), &Call::default())
                    .unwrap_or_else(|error| {
                        panic!("cell {in_cell}, {lists} lists, {format:?}: {error:?}")
                    });
                assert!(
                    !text.is_empty(),
                    "cell {in_cell}, {lists} lists, {format:?}: empty text"
                );
            }
        }
    });
}
