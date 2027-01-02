//! The list markers, entity decode and quote marking of the text and Markdown walk.

use std::borrow::Cow;

use super::{text_of, xml};
use crate::cancel::{CHECK_INTERVAL, Call, CheckTrip, assert_every_check_stops};
use crate::dom::{ParseLimits, parse_fragment};
use crate::error::{ExtractError, Rejection};
use crate::xml::to_text::item_needs_marker;
use crate::xml::unescape::unescape_text;
use crate::xml::xml_to_text;

#[test]
fn unescape_text_keeps_incomplete_entities() {
    // oracle: xml._unescape_text(s) for each s of the table
    let cases = [
        ("&region=us", "&region=us"),
        ("&reg", "&reg"),
        ("&reg;", "®"),
        ("&amp;amp;", "&amp;"),
        ("&#65;", "A"),
        ("&#x41;", "A"),
        ("&unknownname;", "&unknownname;"),
        ("a&b &lt; &copy &copy; &#xZ;", "a&b < &copy © &#xZ;"),
    ];
    for (text, expected) in cases {
        assert_eq!(unescape_text(text).unwrap(), expected, "{text}");
    }
    assert!(matches!(
        unescape_text("no entity"),
        Ok(Cow::Borrowed("no entity"))
    ));
}

#[test]
fn unescape_text_rejects_a_decimal_reference_of_4301_digits() {
    let text = format!("&#{};", "1".repeat(4301));
    assert!(unescape_text(&text).is_err());
    assert!(unescape_text(&format!("&#{};", "1".repeat(4300))).is_ok());
}

#[test]
fn dd_outside_dl_keeps_a_bullet() {
    // a `dd-N` item loses its bullet only under a list whose `rend` is `dl`
    let source = r#"<doc><list rend="ul"><item rend="dd-1">x</item></list></doc>"#;
    // oracle: xml.xmltotxt(etree.fromstring('<doc><list rend="ul"><item rend="dd-1">x</item></list></doc>'), True)
    assert_eq!(text_of(&mut xml(source), true), "- x\n");
    // oracle: xml.xmltotxt(etree.fromstring('<doc><list rend="ul"><item rend="dd-1">x</item></list></doc>'), False)
    assert_eq!(text_of(&mut xml(source), false), "- x");
    let source =
        r#"<doc><list rend="dl"><item rend="dt-1">t</item><item rend="dd-1">x</item></list></doc>"#;
    // oracle: xml.xmltotxt(etree.fromstring('<doc><list rend="dl"><item rend="dt-1">t</item><item rend="dd-1">x</item></list></doc>'), True)
    assert_eq!(text_of(&mut xml(source), true), "- t\n  x\n");
    // oracle: xml.xmltotxt(etree.fromstring('<doc><list rend="dl"><item rend="dt-1">t</item><item rend="dd-1">x</item></list></doc>'), False)
    assert_eq!(text_of(&mut xml(source), false), "- t\n  x");
}

// A hang guard: each of the 100,000 outer items holds a one-item list, so a marker that re-derived
// its outer item's marker from the siblings would make the walk quadratic.
#[test]
fn nested_ordered_lists_render_in_linear_time() {
    let count = 100_000usize;
    let source = format!(
        r#"<doc><list rend="ol">{}</list></doc>"#,
        r#"<item>x<list rend="ol"><item>y</item></list></item>"#.repeat(count)
    );
    let mut tree = xml(&source);
    let start = std::time::Instant::now();
    let text = text_of(&mut tree, true);
    let elapsed = start.elapsed();
    let expected: Vec<String> = (1..=count)
        .flat_map(|number| {
            let marker = format!("{number}. ");
            [
                format!("{marker}x"),
                format!("{}1. y", " ".repeat(marker.len())),
            ]
        })
        .collect();
    // not `assert_eq!`: a mismatch would print 200,000 lines
    assert!(
        text.trim_end()
            .lines()
            .eq(expected.iter().map(String::as_str)),
        "the rendered lines differ from the expected ones"
    );
    assert!(
        elapsed < std::time::Duration::from_secs(10),
        "{elapsed:?} for {count} items"
    );
}

// oracle: none; D-34 limits the bytes the walk builds, which upstream does not
#[test]
fn quote_body_counts_against_the_output_limit() {
    // the quote body "aaaaaaaaaa\n\u{2424}\n" is 15 bytes; with the `> ` prefix and the break after
    // the quote the walk builds 17
    let run = |limit| {
        let mut tree = xml("<doc><quote>aaaaaaaaaa</quote></doc>");
        let root = tree.root();
        xml_to_text(&mut tree, Some(root), true, Some(limit), &Call::default())
    };
    let too_large = Err(ExtractError::Rejected(Rejection::OutputTooLarge));
    assert_eq!(run(17), Ok("> aaaaaaaaaa\n".to_string()));
    // the prefix passes the limit
    assert_eq!(run(16), too_large);
    // the body passes the limit
    assert_eq!(run(14), too_large);
}

// oracle: none; D-34 limits the bytes upstream would hold, each open quote body counted before marking
#[test]
fn nested_quote_bodies_count_against_the_output_limit() {
    // at the peak the outer body holds "aaaa\n" (5 bytes), the marked inner quote (6), the break
    // after it (5) and its own closing break (5): 21
    let run = |limit| {
        let mut tree = xml("<doc><quote>aaaa<quote>bbbb</quote></quote></doc>");
        let root = tree.root();
        xml_to_text(&mut tree, Some(root), true, Some(limit), &Call::default())
    };
    assert_eq!(run(21), Ok("> aaaa\n> > bbbb\n".to_string()));
    assert_eq!(
        run(20),
        Err(ExtractError::Rejected(Rejection::OutputTooLarge))
    );
}

#[test]
fn quote_markers_follow_the_quote_rules() {
    // oracle: xml.xmltotxt(etree.fromstring(source), True) for each source
    let cases = [
        (
            "<doc><list><item><quote>q</quote></item></list></doc>",
            "- q\n",
        ),
        (
            "<doc><table><row><cell><quote>q</quote></cell></row></table></doc>",
            "| q | \n",
        ),
        (r#"<doc><quote rend="pre">q</quote></doc>"#, "q\n"),
        (
            "<doc><quote><p>a</p><lb/><lb/><p>b</p></quote>t</doc>",
            "> a\n>\n> b\n\nt",
        ),
        ("<doc>x<quote></quote>tail</doc>", "x\n\ntail "),
        // a line of spaces, a no-break space or a tab is a marked line, not a paragraph break
        ("<doc><quote>a\n \nb</quote></doc>", "> a\n>  \n> b\n"),
        (
            "<doc><quote>a\n\u{a0}\n\t\nb</quote>t</doc>",
            "> a\n> \u{a0}\n> \t\n> b\n\nt",
        ),
        (
            "<doc><quote><p>a</p><quote><p>b</p></quote>after</quote>t</doc>",
            "> a\n>\n> > b\n>\n> after\n\nt",
        ),
    ];
    for (source, expected) in cases {
        let mut tree = xml(source);
        let root = tree.root();
        let text = xml_to_text(&mut tree, Some(root), true, None, &Call::default());
        assert_eq!(text.as_deref(), Ok(expected), "{source}");
    }
}

#[test]
fn xml_to_text_raises_on_long_reference_in_a_tail_or_graphic_attribute() {
    // oracle: xml.xmltotxt(root, include_formatting) raises ValueError for each of the three
    // places, with "&#" + "1" * 5000 + ";" in the tail of a child, in the `alt` and in the `title`
    // of a `graphic`, for include_formatting False and True
    let reference = format!("&#{};", "1".repeat(5000));
    // (source, the graphic attribute that holds the reference; None for the tail of the first child)
    let places = [
        ("<doc><p>a</p></doc>", None),
        ("<doc><graphic/></doc>", Some("alt")),
        ("<doc><graphic/></doc>", Some("title")),
    ];
    for (source, attribute) in places {
        for include_formatting in [false, true] {
            let mut tree = xml(source);
            let root = tree.root();
            let child = tree.first_child(root).unwrap();
            match attribute {
                Some(name) => tree.set(child, name, &reference),
                None => tree.node_mut(child).tail = Some(reference.as_str().into()),
            }
            assert_eq!(
                xml_to_text(
                    &mut tree,
                    Some(root),
                    include_formatting,
                    None,
                    &Call::default()
                ),
                Err(ExtractError::Rejected(Rejection::InvalidValue)),
                "{source} formatting {include_formatting}"
            );
        }
    }
}

#[test]
fn quote_lines_are_checked_every_check_interval() {
    // one check per CHECK_INTERVAL marked lines on top of the walk's own: the same lines outside a
    // quote add none
    let lines = "x\n".repeat(3 * CHECK_INTERVAL);
    let count = |tag| {
        let source = format!("<doc><{tag}>{lines}</{tag}></doc>");
        let counting = CheckTrip::counting();
        let mut tree = xml(&source);
        let root = tree.root();
        xml_to_text(
            &mut tree,
            Some(root),
            true,
            None,
            &Call::default().trip(&counting),
        )
        .unwrap();
        counting.checks()
    };
    assert_eq!(count("quote"), count("p") + 3);
    let total = assert_every_check_stops(|call| {
        let mut tree = xml(&format!("<doc><quote>{lines}</quote></doc>"));
        let root = tree.root();
        xml_to_text(&mut tree, Some(root), true, None, call)
    });
    assert_eq!(total, count("quote"));
}

#[test]
fn empty_quoted_lines_are_checked() {
    // a line break alone writes nothing, and still counts as a quoted line
    let empty = "\n".repeat(3 * CHECK_INTERVAL);
    let counting = CheckTrip::counting();
    let mut tree = xml(&format!("<doc><quote><code>x{empty}x</code></quote></doc>"));
    let root = tree.root();
    xml_to_text(
        &mut tree,
        Some(root),
        true,
        None,
        &Call::default().trip(&counting),
    )
    .unwrap();
    // 3 checks of the walk itself and one per CHECK_INTERVAL quoted lines
    assert_eq!(counting.checks(), 6);
}

#[test]
fn xml_to_text_raises_on_a_decoded_character_xml_cannot_hold() {
    // oracle: extract of a page with "&amp;#12;" in a paragraph, a graphic `alt` or `title` raises
    // ValueError for txt and markdown; "&amp;#28;" and "&amp;#11;" do not (`html.unescape` drops them)
    let places = [
        "<doc><p>x&#12;y</p></doc>",
        "<doc><p>a</p>x&#12;y</doc>",
        r#"<doc><graphic alt="x&#12;y"/></doc>"#,
        r#"<doc><graphic title="x&#12;y"/></doc>"#,
    ];
    for source in places {
        for include_formatting in [false, true] {
            let run = |source: &str| {
                let mut tree = xml(source);
                let root = tree.root();
                xml_to_text(
                    &mut tree,
                    Some(root),
                    include_formatting,
                    None,
                    &Call::default(),
                )
            };
            assert_eq!(
                run(source),
                Err(ExtractError::Rejected(Rejection::InvalidValue)),
                "{source} formatting {include_formatting}"
            );
            assert!(run(&source.replace("#12;", "#28;")).is_ok(), "{source}");
        }
    }
}

#[test]
fn item_needs_marker_reads_the_text_and_tail_of_each_child() {
    let cases = [
        ("<div><b> </b>\u{200D}</div>", false),
        ("<div><b>\u{200C}</b> <i/></div>", false),
        ("<div><b><i>a</i></b></div>", true),
        ("<div><b> </b>a</div>", true),
    ];
    for (html, expected) in cases {
        let call = Call::default();
        let tree = parse_fragment(html, &ParseLimits::default(), &call).unwrap();
        let item = tree.children(tree.root()).next().unwrap();
        let needs = item_needs_marker(&tree, item, &call, &mut 0).unwrap();
        assert_eq!(needs, expected, "{html:?}");
    }
}
