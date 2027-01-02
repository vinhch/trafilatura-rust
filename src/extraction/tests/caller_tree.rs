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
            format!(
                "<html>\n  <body>\n    <p>{main}</p>\n    <section class=\"comments\">\n      <p>One comment here</p>\n      <p>Second reply here</p>\n    </section>\n  </body>\n</html>"
            ),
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
            let mut tree = Tree::new(LocalName::from("html"), Box::default());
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
            tree.node_mut(node).text = Some(DEEP.into());
            let mut options = bare_options(Format::Python, true);
            options.min_output_size = 0;
            options.min_extracted_size = 0;
            let doc = bare(Source::Tree(&tree, root), &options).unwrap();
            let mut txt = bare_options(Format::Txt, true);
            txt.min_output_size = 0;
            txt.min_extracted_size = 0;
            let call = Call::default();
            let ctx = Ctx {
                base_budget: None,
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
        base_budget: None,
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

use crate::api::tests::stack::{TREE_FORMATS, on_small_stack};
use crate::api::{Input, Options, settings_format};
use crate::dom::MAX_DEPTH;
use crate::error::TreeLimit;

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
//   `escape_and_convert_math_tree`, `collapse_emphasis`, `merge_adjacent_hi`. `process_element` keeps its
//   open elements on an explicit stack.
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
// Thresholds, `--profile dev`. Each figure is the smallest thread stack, in KiB, on which one stage runs a shape
// at MAX_DEPTH steps, found by shrinking the stack until the shape overflows. The stack rounds to 64 KiB steps,
// so a figure is the top of the step that passes (a bisection to 4 KiB). Extraction stage alone: a pure list
// chain 385, an inline chain below a cell or a list 321, an inline chain 321, the `lb` chain 321. Output stage
// alone, through a heading, in Txt and Markdown: at most 385. A list step (`handle_lists` and `process_nested_elements`)
// takes about 1,072 bytes (frame addresses): both keep only their loop and the recursive call, and the other branches sit in
// `inline(never)` helpers, whose locals would otherwise stay on the stack for the whole recursion. The worst
// figure, 385, leaves 127 KiB of the 512 KiB.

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
    let mut tree = Tree::new(LocalName::from("html"), Box::default());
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

/// The extraction stage alone on a copy of `tree`, as `bare_extraction_pass` runs it: the text and whether the
/// body holds any.
fn extraction_stage(tree: &Tree) -> Result<(String, bool), ExtractError> {
    let options = recall_options(Format::Txt);
    let call = Call::default();
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    let mut copy = Tree::new(LocalName::from("html"), Box::default());
    let copied = tree.copy_into(tree.root(), &mut copy, &call)?;
    let (cleaned, _) = prepare_tree(&mut copy, copied, &ctx, None, false)?;
    let (postbody, text) = extract_content(&mut copy, cleaned, &ctx)?;
    let has_body_text = copy.itertext(postbody).next().is_some();
    Ok((text, has_body_text))
}

/// The extraction stage alone on `tree`; the text is not empty.
fn assert_extracts(tree: &Tree, name: &str) {
    let (text, has_body_text) =
        extraction_stage(tree).unwrap_or_else(|error| panic!("{name}: {error:?}"));
    assert!(!text.is_empty(), "{name}: empty text");
    assert!(has_body_text, "{name}: empty body");
}

fn recursion_depth() -> ExtractError {
    ExtractError::Rejected(Rejection::TreeTooLarge(TreeLimit::RecursionDepth))
}

/// The whole pipeline on `tree` in `format`: the text of the output.
fn pipeline(tree: &Tree, format: Format) -> Result<Option<String>, ExtractError> {
    pipeline_with(tree, &recall_options(format))
}

fn pipeline_with(tree: &Tree, options: &Extractor) -> Result<Option<String>, ExtractError> {
    let call = Call::default().max_date(FIXED_DATE);
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(options),
        call: &call,
    };
    internal_extraction(
        Source::Tree(tree, tree.root()),
        None,
        &ctx,
        &ParseLimits::default(),
    )
    .map(|document| document.text)
}

/// The extraction stage rejects `tree` with the recursion limit, and so does the whole pipeline.
fn assert_rejected(tree: &Tree, name: &str) {
    assert_eq!(
        extraction_stage(tree).err(),
        Some(recursion_depth()),
        "{name}: extraction"
    );
    assert_eq!(
        pipeline(tree, Format::Txt).err(),
        Some(recursion_depth()),
        "{name}: pipeline"
    );
}

/// Every format of `TREE_FORMATS` on `tree`: `Ok` and a text that is not empty, except `XmlDepth` in the two
/// XML formats. The output of the tree is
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
            base_budget: None,
            options: Cow::Borrowed(&options),
            call: &call,
        };
        let document = internal_extraction(
            Source::Tree(tree, tree.root()),
            None,
            &ctx,
            &ParseLimits::default(),
        );
        // the output below the body is MAX_DEPTH deep, so the XML formats fail the reparse's depth limit
        if matches!(format, crate::api::Format::Xml | crate::api::Format::XmlTei) {
            assert_eq!(document.err(), Some(xml_depth()), "{name}, {format:?}");
            continue;
        }
        let document = document.unwrap_or_else(|error| panic!("{name}, {format:?}: {error:?}"));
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

/// `p` over `levels` of `b` and `i`: `define_newelem` recurses once per level below the first.
fn inline_tree(levels: usize) -> Tree {
    let (mut tree, body) = page_tree();
    let paragraph = nest_tags(&mut tree, body, vec!["p"]);
    nest_tags(&mut tree, paragraph, alternate("b", "i", levels));
    tree
}

/// `body > article > h2` over `levels` of `b` and `i`: `handle_titles` copies the heading whole, so the chain is
/// walked by the output stage alone, `levels + 1` output steps deep.
fn heading_tree(levels: usize) -> Tree {
    let (mut tree, body) = page_tree();
    let article = nest_tags(&mut tree, body, vec!["article"]);
    let heading = nest_tags(&mut tree, article, vec!["h2"]);
    nest_tags(&mut tree, heading, alternate("b", "i", levels));
    // a heading that closes the body is dropped (`NOT_AT_THE_END`)
    let paragraph = element(&mut tree, "p", Some("Closing paragraph of prose."), None);
    tree.append(article, paragraph);
    tree
}

// Extraction stage: a tree of MAX_DEPTH steps extracts, one more is rejected, and a tree of 3,000 is rejected
// without overflowing. The steps of each shape are counted by the formulas above.

#[test]
fn inline_chain_depth_guard_at_extraction() {
    on_small_stack(|| {
        assert_extracts(&inline_tree(MAX_DEPTH + 1), "inline chain at the limit");
        assert_rejected(&inline_tree(MAX_DEPTH + 2), "inline chain past the limit");
        assert_rejected(&inline_tree(3_000), "inline chain, 3,000");
    });
}

#[test]
fn lb_chain_depth_guard_at_extraction() {
    on_small_stack(|| {
        assert_extracts(&lb_tree(MAX_DEPTH + 1), "lb chain at the limit");
        assert_rejected(&lb_tree(MAX_DEPTH + 2), "lb chain past the limit");
        assert_rejected(&lb_tree(3_000), "lb chain, 3,000");
    });
}

#[test]
fn list_chain_depth_guard_at_extraction() {
    on_small_stack(|| {
        assert_extracts(
            &list_tree(false, MAX_DEPTH + 1, 0),
            "list chain at the limit",
        );
        assert_rejected(
            &list_tree(false, MAX_DEPTH + 2, 0),
            "list chain past the limit",
        );
        assert_rejected(&list_tree(false, 3_000, 0), "list chain, 3,000");
    });
}

#[test]
fn cell_list_inline_depth_guard_at_extraction() {
    on_small_stack(|| {
        // extraction count L + n - 2: the lists and the chain below them share one count
        assert_extracts(
            &list_tree(true, 64, 194),
            "cell, lists and chain at the limit",
        );
        assert_rejected(
            &list_tree(true, 64, 195),
            "cell, lists and chain past the limit",
        );
        assert_rejected(&list_tree(true, 1, 3_000), "cell, inline chain, 3,000");
    });
}

// Output stage through a heading, which extraction copies whole: `MAX_DEPTH` output steps below the body is
// the last that renders, in every format that walks the tree; the walks reject the next level in the text
// formats. Each output walk starts its own count, so one level past the limit rejects in `process_element`.

#[test]
fn output_walks_depth_guard_through_heading_copy() {
    on_small_stack(|| {
        let tree = heading_tree(MAX_DEPTH - 1);
        let document = bare(
            Source::Tree(&tree, tree.root()),
            &recall_options(Format::Python),
        )
        .unwrap();
        assert_eq!(depth_below(&document.tree, document.body), MAX_DEPTH);
        for format in TREE_FORMATS {
            let result = pipeline(&heading_tree(MAX_DEPTH - 1), settings_format(format));
            // an output MAX_DEPTH levels below the body is past the reparse's depth limit
            if matches!(format, crate::api::Format::Xml | crate::api::Format::XmlTei) {
                assert_eq!(result.err(), Some(xml_depth()), "{format:?}");
                continue;
            }
            let text = result.unwrap_or_else(|error| panic!("{format:?}: {error:?}"));
            assert!(text.is_some_and(|text| !text.is_empty()), "{format:?}");
        }
        for format in [crate::api::Format::Txt, crate::api::Format::Markdown] {
            for levels in [MAX_DEPTH, 3_000] {
                assert_eq!(
                    pipeline(&heading_tree(levels), settings_format(format)).err(),
                    Some(recursion_depth()),
                    "{format:?}, {levels} levels"
                );
            }
        }
    });
}

/// `body` over a short paragraph and `levels` of `ul > li`: the balanced first pass keeps the paragraph only,
/// and the recall retry of `bare_extraction_pass` takes the list.
fn led_list_tree(levels: usize) -> Tree {
    let (mut tree, body) = page_tree();
    let lead = element(
        &mut tree,
        "p",
        Some("A leading paragraph of prose that the balanced pass keeps."),
        None,
    );
    tree.append(body, lead);
    nest_tags(&mut tree, body, alternate("ul", "li", levels * 2));
    tree
}

// Inside the recall retry a walk past MAX_DEPTH steps is caught and the retry dropped, as upstream's
// `except Exception` does for its `RecursionError`: the first pass stays. HTML output has no output walk.
#[test]
fn recall_retry_is_dropped_past_max_depth() {
    on_small_stack(|| {
        let mut options = options(Format::Html, false);
        options.formatting = true;
        options.links = true;
        options.images = true;
        options.min_output_size = 0;
        options.min_extracted_size = 0;
        let kept_first_pass = |levels: usize| {
            let text = pipeline_with(&led_list_tree(levels), &options)
                .unwrap()
                .unwrap();
            assert!(text.contains("A leading paragraph"), "{levels}: {text}");
            !text.contains("Level 1 keeps")
        };
        assert!(!kept_first_pass(MAX_DEPTH + 1), "retry wins at the limit");
        assert!(kept_first_pass(MAX_DEPTH + 2), "retry dropped past it");
        assert!(kept_first_pass(3_000), "retry dropped, 3,000");
    });
}

#[test]
fn deep_div_chain_under_two_list_levels_extracts() {
    on_small_stack(|| {
        let (mut tree, body) = page_tree();
        let mut parent = body;
        for _ in 0..3_000 {
            let div = tree.new_element("div");
            tree.append(parent, div);
            parent = div;
        }
        nest_tags(&mut tree, parent, alternate("ul", "li", 4));
        assert_extracts(&tree, "3,000 divs over two list levels");
        assert!(pipeline(&tree, Format::Markdown).unwrap().is_some());
    });
}

#[test]
fn deep_td_and_blockquote_chains_extract() {
    on_small_stack(|| {
        let (mut cells, body) = page_tree();
        let cell = nest_tags(&mut cells, body, vec!["table", "tr", "td"]);
        nest_tags(&mut cells, cell, vec!["td"; 3_000]);
        assert_extracts(&cells, "3,000 td levels");
        let (mut quotes, body) = page_tree();
        nest_tags(&mut quotes, body, vec!["blockquote"; 3_000]);
        assert_extracts(&quotes, "3,000 blockquote levels");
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
                let result = Options::new()
                    .fast(true)
                    .format(format)
                    .focus(Focus::Recall)
                    .formatting(true)
                    .links(true)
                    .images(true)
                    .tables(true)
                    .build()
                    .extract(&Input::text(&html), &Call::default());
                // a page at the parser's depth cap has an XML-TEI output past the reparse's limit
                if format == crate::api::Format::XmlTei {
                    assert_eq!(
                        result.err(),
                        Some(xml_depth()),
                        "cell {in_cell}, {lists} lists, {format:?}"
                    );
                    continue;
                }
                let text = result.unwrap_or_else(|error| {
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

// XML and XML-TEI output past libxml2's depth limit of 256: upstream reparses the output with
// `XMLParser(remove_blank_text=True)` and raises `XMLSyntaxError`. An output is `doc > main > p` (XML) or
// `TEI > text > body > div > p` (XML-TEI) over the shape, so the limit falls at a different level per
// format. Expected values are oracle output (FNV-1a of the whole output string and its length in
// characters), from `scripts/oracle.sh` running `core._internal_extraction` with `Extractor(output_format=f,
// fast=True, dedup=False, recall=True, formatting=True, links=True, images=True,
// with_metadata=f == "xmltei")` and `min_output_size = min_extracted_size = 0`, on:
//   inline(n): body > p over n nested b and i alternately, each with its own sentence
//   list(L): body > L levels of ul > li, each with its own sentence
//   parsed(L): html text of L levels of ul > li with a sentence each, under html > head > title T, body
// The first level upstream fails at: XML inline 254, list 128; XML-TEI inline 252, list 127, parsed 127.

/// FNV-1a over the bytes of `text`, 64 bits, in lowercase hex.
fn fnv1a(text: &str) -> String {
    let hash = text.bytes().fold(0xcbf2_9ce4_8422_2325_u64, |hash, byte| {
        (hash ^ u64::from(byte)).wrapping_mul(0x0100_0000_01b3)
    });
    format!("{hash:016x}")
}

fn xml_depth() -> ExtractError {
    ExtractError::Rejected(Rejection::TreeTooLarge(TreeLimit::XmlDepth))
}

/// The length in characters and the hash of the output, or the error. The TEI header carries the pinned
/// upstream version, so both are taken with it replaced and a pin move leaves the expected values alone.
fn fingerprint(
    result: Result<Option<String>, ExtractError>,
) -> Result<(usize, String), ExtractError> {
    result.map(|text| {
        let text = text.unwrap();
        let neutral = text.replace(env!("TRAFILATURA_UPSTREAM_VERSION"), "@@UPSTREAM_VERSION@@");
        (neutral.chars().count(), fnv1a(&neutral))
    })
}

fn parsed_list_page(levels: usize) -> String {
    let mut open = String::from("<html><head><title>T</title></head><body>");
    let mut close = String::new();
    for (level, tag) in alternate("ul", "li", levels * 2).into_iter().enumerate() {
        open.push_str(&format!(
            "<{tag}>Level {level} keeps this sentence of prose. "
        ));
        close.insert_str(0, &format!("</{tag}>"));
    }
    format!("{open}{close}</body></html>")
}

#[test]
fn xml_output_depth_boundary_of_caller_trees() {
    on_small_stack(|| {
        type Shape = fn(usize) -> Tree;
        let list: Shape = |levels| list_tree(false, levels, 0);
        let cases: [(Format, &str, Shape, usize, usize, &str); 4] = [
            (
                Format::Xml,
                "inline",
                inline_tree,
                253,
                14943,
                "9e153433dce7db96",
            ),
            (Format::Xml, "list", list, 127, 16372, "e4faaac3fceebfed"),
            (
                Format::XmlTei,
                "inline",
                inline_tree,
                251,
                15945,
                "e6ad65bdf4506766",
            ),
            (Format::XmlTei, "list", list, 126, 17375, "c1c0c97d27c5a2a2"),
        ];
        for (format, name, shape, last_ok, len, hash) in cases {
            let options = recall_options(format);
            assert_eq!(
                fingerprint(pipeline_with(&shape(last_ok), &options)),
                Ok((len, hash.to_owned())),
                "{format:?} {name} {last_ok}"
            );
            assert_eq!(
                fingerprint(pipeline_with(&shape(last_ok + 1), &options)),
                Err(xml_depth()),
                "{format:?} {name} {}",
                last_ok + 1
            );
        }
    });
}

#[test]
fn xml_output_depth_boundary_of_parsed_pages() {
    on_small_stack(|| {
        let render = |format: Format, levels: usize| {
            let page = parsed_list_page(levels);
            fingerprint(internal_page(&page, None, &recall_options(format)).map(|doc| doc.text))
        };
        // the parser keeps 256 levels, so 128 lists parse as 127
        for levels in [127, 128] {
            assert_eq!(
                render(Format::Xml, levels),
                Ok((16372, "e4faaac3fceebfed".to_owned())),
                "XML parsed {levels}"
            );
        }
        assert_eq!(
            render(Format::XmlTei, 126),
            Ok((17398, "ded9e2b35967b2b1".to_owned()))
        );
        assert_eq!(render(Format::XmlTei, 127), Err(xml_depth()));
    });
}

// Past the extraction guard (D-32), and for XML past this limit: the same inline chain keeps rendering in
// HTML, which upstream does not reparse, at 257 levels (output depth 259).
#[test]
fn html_output_is_not_limited_by_the_xml_reparse() {
    on_small_stack(|| {
        assert_eq!(
            fingerprint(pipeline_with(
                &inline_tree(257),
                &recall_options(Format::Html)
            )),
            Ok((13342, "143d9d18d96eb8d8".to_owned()))
        );
    });
}

// A heading is copied whole by extraction, which no guard counts in the XML formats, so a chain of 3,000
// reaches the depth pass; the rejection comes before anything recurses.
#[test]
fn deep_heading_chain_is_rejected_by_xml_depth_on_small_stack() {
    on_small_stack(|| {
        for format in [Format::Xml, Format::XmlTei] {
            assert_eq!(
                pipeline(&heading_tree(3_000), format).err(),
                Some(xml_depth()),
                "{format:?}"
            );
        }
    });
}
