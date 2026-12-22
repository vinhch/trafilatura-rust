//! The list markers of the text and Markdown walk.

use std::borrow::Cow;

use super::{text_of, xml};
use crate::xml::unescape::unescape_text;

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
