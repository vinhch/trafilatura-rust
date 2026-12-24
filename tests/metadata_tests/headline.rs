//! The title tests of upstream `tests/metadata_tests.py` that read the page's own headline:
//! `test_title_from_headline` and `test_title_from_headline_skips_the_site_name`, with the headline
//! cases the Python class of a word character and a JSON-LD title that is no text decide.

use super::*;
use trafilatura_rust::{Input, Options, Rejection};

const URL: &str = "https://www.example.org/a";

#[test]
fn test_title_from_headline() {
    // a title holding the page's own headline whole, with more around it, is the headline
    #[rustfmt::skip]
    let cases: [(&str, &str, &str); 24] = [
        // what follows the page's headline is branding, whether or not it names the site
        (
            "Mayor opens new library | The Express | Regional news",
            "<h1>Mayor opens new library</h1>",
            "Mayor opens new library",
        ),
        (
            "Tomaten richtig schneiden - Tipps & Tricks - kochbar.de",
            "<h1>Tomaten richtig schneiden</h1>",
            "Tomaten richtig schneiden",
        ),
        (
            "Bridge opens next month – Local news",
            r#"<div><meta itemprop="headline" content="Bridge opens next month"/></div>"#,
            "Bridge opens next month",
        ),
        ("1000 Euro Kredit » 1000 EUR sofort aufs Konto", "<h1>1000 Euro Kredit</h1>", "1000 Euro Kredit"),
        ("Laufen im Winter › Nordish by Nature", "<h1>Laufen im Winter</h1>", "Laufen im Winter"),
        (
            "So viel Regen gab es lange nicht : 31.10.2023",
            "<h1>So viel Regen gab es lange nicht</h1>",
            "So viel Regen gab es lange nicht",
        ),
        ("Pferdesport bei Olympia dabei -", "<h1>Pferdesport bei Olympia dabei</h1>", "Pferdesport bei Olympia dabei"),
        (
            "Lions club’s gift funds fire fighting unit | The District Advertiser | Local News for the district",
            "<h1>Lions club’s gift funds fire fighting unit</h1>",
            "Lions club’s gift funds fire fighting unit",
        ),
        // words without a separator may go on with the headline
        ("Chapel of Expiation in Paris", "<h1>Chapel of Expiation</h1>", "Chapel of Expiation in Paris"),
        // a kicker before the headline
        ("Chronik: Lotte Tobisch ist tot", "<h1>Lotte Tobisch ist tot</h1>", "Lotte Tobisch ist tot"),
        ("Pressemitteilung | Endlich mehr Wind wagen!", "<h1>Endlich mehr Wind wagen!</h1>", "Endlich mehr Wind wagen!"),
        (
            "Faith for Today: Love and obedience go hand-in-hand",
            "<h1>Love and obedience go hand-in-hand</h1>",
            "Love and obedience go hand-in-hand",
        ),
        // the longest headline goes first, whatever form matches it
        (
            "Fachmeldungen - Verkündung des Tabaksteuermodernisierungsgesetzes",
            "<h1>Zoll</h1><h1>Fachmeldungen</h1><h1>Verkündung des Tabaksteuermodernisierungsgesetzes</h1>",
            "Verkündung des Tabaksteuermodernisierungsgesetzes",
        ),
        // a heading after the title's last separator is the site's logo, not the headline
        (
            "Water Supply Update - Glen Innes Bulletin",
            "<h1>Glen Innes Bulletin</h1>",
            "Water Supply Update - Glen Innes Bulletin",
        ),
        // the same title in the page's quotes and dashes
        ("&quot;Welches Europa wir wollen&quot;", "<h1>„Welches Europa wir wollen“</h1>", "„Welches Europa wir wollen“"),
        ("Editor's Letter: bye, hi Baby!", "<h1>Editor’s Letter: bye, hi Baby!</h1>", "Editor’s Letter: bye, hi Baby!"),
        // letter case is the title's own
        ("ARE PROTEIN SHAKES GOOD FOR YOU?", "<h1>Are protein shakes good for you?</h1>", "ARE PROTEIN SHAKES GOOD FOR YOU?"),
        // entities and spacing do not hide the headline
        ("Mayor opens new&nbsp;library  |  The Express", "<h1>Mayor opens new library</h1>", "Mayor opens new library"),
        // a colon right after the headline opens a subtitle
        (
            "Mayor opens new library: what it holds",
            "<h1>Mayor opens new library</h1>",
            "Mayor opens new library: what it holds",
        ),
        // the headline inside a longer word, and a short headline, stay
        ("Mayor opens new libraryCafe", "<h1>Mayor opens new library</h1>", "Mayor opens new libraryCafe"),
        ("Weather - Regional news", "<h1>Weather</h1>", "Weather - Regional news"),
        // a title that is a headline stays, the longest headline goes first
        (
            "Bhindi masala (okra stir fry)",
            "<h1>Bhindi masala</h1><h1>Bhindi masala (okra stir fry)</h1>",
            "Bhindi masala (okra stir fry)",
        ),
        (
            "Bhindi masala (okra stir fry) - recipe",
            "<h1>Bhindi masala</h1><h1>Bhindi masala (okra stir fry)</h1>",
            "Bhindi masala (okra stir fry)",
        ),
        // another headline
        (
            "Bridge opens next month | Regional news",
            "<h1>Mayor opens new library</h1>",
            "Bridge opens next month | Regional news",
        ),
    ];
    for (title, body, expected) in cases {
        let page = format!(
            r#"<html><head><meta property="og:title" content="{title}"/></head><body>{body}</body></html>"#
        );
        let metadata = common::metadata(&page, Some(URL), true, &[]).unwrap();
        assert_eq!(metadata.title.as_deref(), Some(expected), "{title}");
    }
    // no heading at all
    let page = r#"<html><head><meta property="og:title" content="Bridge opens next month"/></head><body><p>no heading</p></body></html>"#;
    let metadata = common::metadata(page, Some(URL), true, &[]).unwrap();
    assert_eq!(metadata.title.as_deref(), Some("Bridge opens next month"));
}

#[test]
fn test_title_from_headline_skips_the_site_name() {
    // a heading that is the site name is the logo, not the headline
    let head = concat!(
        r#"<meta property="og:title" content="Example Gazette | Rain expected across the region"/>"#,
        r#"<meta property="og:site_name" content="Example Gazette"/>"#
    );
    let page = format!("<html><head>{head}</head><body><h1>Example Gazette</h1></body></html>");
    let metadata = common::metadata(&page, Some(URL), true, &[]).unwrap();
    assert_eq!(
        metadata.title.as_deref(),
        Some("Example Gazette | Rain expected across the region")
    );
}

#[test]
fn title_from_headline_compares_the_site_name_by_python_word_characters() {
    // oracle: extract_metadata(page).title. U+0301 is no word character, so `Café Gazette` is the
    // site name; `_` is one, so `Foo_Bar_Baz` is not `Foo Bar Baz` and stays a headline.
    for (h1, sitename, expected) in [
        (
            "Cafe\u{301} Gazette",
            "Cafe Gazette",
            "Cafe\u{301} Gazette | Rain expected across the region",
        ),
        ("Foo_Bar_Baz", "Foo Bar Baz", "Foo_Bar_Baz"),
    ] {
        let page = format!(
            r#"<html><head><meta property="og:title" content="{h1} | Rain expected across the region"/><meta property="og:site_name" content="{sitename}"/></head><body><h1>{h1}</h1></body></html>"#
        );
        let metadata = common::metadata(&page, None, true, &[]).unwrap();
        assert_eq!(metadata.title.as_deref(), Some(expected), "{h1:?}");
    }
}

/// A page whose JSON-LD article has `headline` set to the JSON text `value`, and a `title` element.
fn json_headline_page(value: &str) -> String {
    let text = "Some long text here. ".repeat(30);
    format!(
        r#"<html><head><title>Plain Title</title></head><body><script type="application/ld+json">{{"@context":"https://schema.org","@type":"Article","headline":{value}}}</script><p>{text}</p></body></html>"#
    )
}

#[test]
fn json_headline_that_is_a_truthy_number_or_true_drops_the_document() {
    // oracle: bare_extraction(page, with_metadata=True) is None for "headline": 5, true and 1.5; the
    // title is not read from the `title` element
    for value in ["5", "true", "1.5"] {
        let result = Options::new()
            .with_metadata(true)
            .build()
            .bare_extraction(&Input::text(&json_headline_page(value)), &Call::default());
        assert_eq!(
            result.map(|_| ()),
            Err(ExtractError::Rejected(Rejection::InvalidValue)),
            "{value}"
        );
    }
}

#[test]
fn json_headline_that_is_a_falsy_number_or_false_leaves_the_later_sources() {
    // oracle: bare_extraction(page, with_metadata=True).title is 'Plain Title' for "headline": 0, false and 0.0
    for value in ["0", "false", "0.0"] {
        let document = Options::new()
            .with_metadata(true)
            .build()
            .bare_extraction(&Input::text(&json_headline_page(value)), &Call::default())
            .unwrap();
        assert_eq!(document.title.as_deref(), Some("Plain Title"), "{value}");
    }
}
