use crate::cancel::{CHECK_INTERVAL, Call, CheckTrip, assert_every_check_stops};
use crate::dom::{LocalName, ParseLimits, Tree, parse_document};
use crate::error::ExtractError;
use crate::readability_lxml::{Measures, summary, transform_misused_divs_into_paragraphs};

const FOX: &str = "The quick brown fox jumps over the lazy dog, and then rests for a while.";

/// `Document(copy(html.fromstring(page))).summary()`.
fn summary_of(page: &str, max_nodes: Option<usize>) -> Result<String, ExtractError> {
    let call = Call::default();
    let source = parse_document(page, &ParseLimits::default(), &call).unwrap();
    let mut tree = crate::dom::Tree::new(crate::dom::LocalName::from("body"), Box::default());
    let root = source.copy_into(source.root(), &mut tree, &call).unwrap();
    summary(&mut tree, root, max_nodes, &call)
}

/// A `content` block of two paragraphs, `block` and two paragraphs.
fn around(block: &str) -> String {
    let two = format!("<p>{FOX}</p>").repeat(2);
    format!("<html><body><div id=\"content\">{two}{block}{two}</div></body></html>")
}

/// The summary of `around` when `kept` is what stays of the block.
fn kept(kept: &str) -> String {
    let two = format!("<p>{FOX}</p>").repeat(2);
    format!("<div><div id=\"content\">{two}{kept}{two}</div></div>")
}

#[test]
fn summary_matches_upstream() {
    // oracle: Document(html.fromstring(page), min_text_length=25).summary() for each page
    let best_is_html =
        format!("<html><body class=\"comment sidebar\"><p>{FOX}</p><p>{FOX}</p></body></html>");
    assert_eq!(
        summary_of(&best_is_html, None).unwrap(),
        format!("<div>{best_is_html}</div>")
    );
    let mixed = format!(
        "<html><body><script>x()</script><div class=\"sidebar\">Side text</div><div id=\"main\"><div>{FOX} One.<br>{FOX} Two.<br>tail text after break</div><div>{FOX}<p>{FOX}</p>loose tail</div></div><p>Short sibling.</p><p><a href=\"#\">A link only sibling.</a></p></body></html>"
    );
    assert_eq!(
        summary_of(&mixed, None).unwrap(),
        format!(
            "<div><div id=\"main\"><p>{FOX} One.<br/>{FOX} Two.<br/>tail text after break</p><div><p>{FOX}</p><p>{FOX}</p><p>loose tail</p></div></div><p>Short sibling.</p></div>"
        )
    );
    // one conditional-clean reason each: images, li, inputs, short with none or many images,
    // links, embeds, no content, negative weight, headers, forms and iframes
    for (block, stays) in [
        (
            "<div><p>caption text long enough here</p><img src=\"a\"><img src=\"b\"><img src=\"c\"></div>",
            "",
        ),
        ("<div><ul><li>one item</li><li>two item</li></ul></div>", ""),
        (
            "<div><p>some words in this paragraph here</p><input><input></div>",
            "",
        ),
        ("<div>tiny</div><section>tiny</section>", "<p>tiny</p>"),
        (
            "<section>tiny<img src=\"a\"><img src=\"b\"><img src=\"c\"></section>",
            "",
        ),
        (
            "<section><a href=\"#\">a rather long link text that dominates it</a> x</section>",
            "",
        ),
        (
            "<section><embed src=\"a\"><embed src=\"b\"> padding text long enough to pass the length</section>",
            "",
        ),
        ("<section><img src=\"a\"></section>", ""),
        (
            "<div class=\"promo\">negative weight block with plenty of words in it</div>",
            "<p class=\"promo\">negative weight block with plenty of words in it</p>",
        ),
        (
            "<h2 class=\"comment\">Bad head</h2><h3><a href=\"#\">linky head</a></h3><h4>Good head</h4>",
            "<h4>Good head</h4>",
        ),
        (
            "<form>f</form><textarea>t</textarea><iframe src=\"https://example.org\"></iframe><iframe src=\"HTTPS://WWW.YOUTUBE.COM/e\"></iframe>",
            "<iframe src=\"HTTPS://WWW.YOUTUBE.COM/e\">VIDEO</iframe>",
        ),
        // the empty image block reads the one before it first; that one is judged without the
        // links of the list dropped in between
        (
            "<div><p>plain text of the outer block</p><ul><li><a href=\"#\">a very long link text that outweighs the plain text of the block around it</a></li></ul></div><div><img src=\"a\"></div>",
            "<div><p>plain text of the outer block</p></div>",
        ),
    ] {
        assert_eq!(
            summary_of(&around(block), None).unwrap(),
            kept(stays),
            "{block}"
        );
    }
    let short = "S.".repeat(20);
    let two = format!("<p>{short}</p>").repeat(2);
    let page = format!(
        "<html><body><div id=\"content\">{two}<section class=\"promo\">negative weight block with plenty of words, in it</section>{two}</div></body></html>"
    );
    assert_eq!(
        summary_of(&page, None).unwrap(),
        format!("<div><div id=\"content\">{two}{two}</div></div>")
    );
    for (page, expected) in [
        (
            "<html><frameset><frame src=\"a\"></frameset></html>",
            "<html><frameset><frame src=\"a\"/></frameset></html>",
        ),
        (
            "<html><body><div>tiny</div></body></html>",
            "<body><p>tiny</p></body>",
        ),
    ] {
        assert_eq!(summary_of(page, None).unwrap(), expected, "{page}");
    }
    // the copied root is removed: upstream raises, having no parent to drop it from
    assert!(matches!(
        summary_of("<div class=\"comment\">tiny</div>", None),
        Err(ExtractError::Rejected(_))
    ));
}

#[test]
fn summary_keeps_a_section_filled_by_a_video_iframe() {
    // oracle: 20 characters of text, which the `VIDEO` text brings to the minimum of 25
    let section =
        "<section>twenty chars of text<iframe src=\"https://youtube.com/v\"></iframe></section>";
    assert_eq!(
        summary_of(&around(section), None).unwrap(),
        kept(
            "<section>twenty chars of text<iframe src=\"https://youtube.com/v\">VIDEO</iframe></section>"
        )
    );
}

#[test]
fn summary_counts_paragraphs_made_from_divs() {
    // oracle: three paragraphs to one input keep the section
    let div = "<div>abcdefghij abcdefghij abcdefg.</div>".repeat(3);
    let paragraphs = "<p>abcdefghij abcdefghij abcdefg.</p>".repeat(3);
    assert_eq!(
        summary_of(&around(&format!("<section>{div}<input></section>")), None).unwrap(),
        kept(&format!("<section>{paragraphs}<input/></section>"))
    );
}

#[test]
fn summary_stops_past_max_nodes() {
    // the page has four elements, and the text of the `div` becomes a fifth
    let page = "<html><body><div>text<p>x</p></div></body></html>";
    assert!(summary_of(page, Some(5)).is_ok());
    assert!(matches!(
        summary_of(page, Some(4)),
        Err(ExtractError::Rejected(_))
    ));
}

#[test]
fn summary_checks_the_call_over_dropped_scripts() {
    // the loop over `3 * CHECK_INTERVAL` scripts checks at its 0th, 256th and 512th; the later
    // passes see the same tree with and without them
    let checks = |scripts: usize| {
        let page = around(&"<script></script>".repeat(scripts));
        assert_every_check_stops(|call| {
            let mut tree = parse_document(&page, &ParseLimits::default(), &Call::default())?;
            let root = tree.root();
            summary(&mut tree, root, None, call)
        })
    };
    assert_eq!(checks(3 * CHECK_INTERVAL) - checks(0), 3);
}

// A marked sibling is not measured, so the walk over a run of them needs a check of its own.
#[test]
fn nearest_len_checks_the_call_over_marked_siblings() {
    let mut tree = Tree::new(LocalName::from("body"), Box::default());
    let root = tree.root();
    let mut measures = Measures::default();
    for _ in 0..=CHECK_INTERVAL {
        let sibling = tree.new_element("div");
        tree.append(root, sibling);
        measures.mark_dropped(&tree, sibling);
    }
    let first = tree.children(root).next().unwrap();
    let trip = CheckTrip::at(2);
    let stopped = measures.nearest_len(&tree, first, true, &Call::default().trip(&trip));
    assert!(
        matches!(stopped, Err(ExtractError::Cancelled)),
        "{stopped:?}"
    );
}

#[test]
fn br_removal_keeps_each_tail_in_its_place() {
    let call = Call::default();
    for (page, expected) in [
        // whitespace after a `br` joins the text of the `br` before it, inside its paragraph
        (
            "<div>lead<br>  <br> tail <br>   <p>x</p><br>  </div>",
            "<div><p>lead</p>  <p> tail    </p><p>x</p>  </div>",
        ),
        // without a sibling before, it joins the parent's text
        (
            "<div><br>  <br>   <p>x</p></div>",
            "<div>     <p>x</p></div>",
        ),
    ] {
        let page = format!("<html><body>{page}</body></html>");
        let mut tree = parse_document(&page, &ParseLimits::default(), &call).unwrap();
        let root = tree.root();
        transform_misused_divs_into_paragraphs(&mut tree, root, None, &call).unwrap();
        assert_eq!(
            tree.tostring(root, false, true),
            format!("<html><body>{expected}</body></html>")
        );
    }
}
