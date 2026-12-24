//! `test_sitename` of upstream `tests/metadata_tests.py`, split from `page_fields.rs` for its size.

use super::*;

/// `<html><head>{head}</head><body/></html>`.
pub(super) fn head_page(head: &str) -> String {
    format!("<html><head>{head}</head><body/></html>")
}

#[test]
fn test_sitename() {
    // Test extraction of site name
    let app_name = r#"<meta name="twitter:app:name:iphone" content="App - Free Care"/>"#;
    let tests = [
        (
            r#"<meta name="article:publisher" content="@"/>"#.to_owned(),
            None,
        ),
        (
            r#"<meta name="article:publisher" content="The Newspaper"/>"#.to_owned(),
            Some("The Newspaper"),
        ),
        (
            r#"<meta property="article:publisher" content="The Newspaper"/>"#.to_owned(),
            Some("The Newspaper"),
        ),
        (
            "<title>sitemaps.org - Home</title>".to_owned(),
            Some("sitemaps.org"),
        ),
        // oracle: extract_metadata(page).sitename for this title: the first host-like segment wins
        (
            "<title>alpha.org | beta.org</title>".to_owned(),
            Some("alpha.org"),
        ),
        (
            "<title>Hello World | example.com</title>".to_owned(),
            Some("example.com"),
        ),
        // a title segment with a dot is only a site name if it looks like a host name
        (
            "<title>Mr. Smith goes to Washington | Example News</title>".to_owned(),
            None,
        ),
        (
            "<title>Version 2.0 released - Foo Project</title>".to_owned(),
            None,
        ),
        ("<title>Foo Project - v2.0</title>".to_owned(), None),
        (
            "<title>Made in the U.S.A | Foo Project</title>".to_owned(),
            None,
        ),
        (
            "<title>Hello World | example.xn--p1ai</title>".to_owned(),
            Some("example.xn--p1ai"),
        ),
        // fallback: derive the site name from the URL host
        (
            r#"<meta property="og:url" content="https://www.example.org/article"/>"#.to_owned(),
            Some("example.org"),
        ),
        // backup site name from application-name
        (
            r#"<meta name="application-name" content="MySite"/>"#.to_owned(),
            Some("MySite"),
        ),
        // a no-dot lowercase publisher is title-cased
        (
            r#"<meta name="article:publisher" content="newspaper"/>"#.to_owned(),
            Some("Newspaper"),
        ),
        // Twitter and app names are backups after JSON-LD, ranked application-name > twitter:site > twitter:app:name
        (
            concat!(
                r#"<meta name="twitter:site" content="Twitter Account Name"/>"#,
                r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"NewsArticle","#,
                r#""publisher":{"@type":"Organization","name":"Publisher"}}</script>"#
            )
            .to_owned(),
            Some("Publisher"),
        ),
        (app_name.to_owned(), Some("App - Free Care")),
        (
            format!(r#"<meta name="twitter:site" content="@site"/>{app_name}"#),
            Some("Site"),
        ),
        (
            format!(
                r#"<meta name="twitter:site" content="@site"/>{app_name}<meta name="application-name" content="App Name"/>"#
            ),
            Some("App Name"),
        ),
        // a WebPage name ranks below the backups
        (
            concat!(
                r#"<meta name="twitter:site" content="@ExampleNews"/>"#,
                r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"WebPage","#,
                r#""name":"My Story about things"}</script>"#
            )
            .to_owned(),
            Some("ExampleNews"),
        ),
        // also when the WebPage comes in another script block
        (
            concat!(
                r#"<meta name="twitter:site" content="@ExampleNews"/>"#,
                r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"NewsArticle","#,
                r#""headline":"My Story"}</script>"#,
                r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"WebPage","#,
                r#""name":"My Story about things"}</script>"#
            )
            .to_owned(),
            Some("ExampleNews"),
        ),
        // a name starting with "http" is no URL
        (
            r#"<meta name="application-name" content="HTTP Toolkit"/>"#.to_owned(),
            Some("HTTP Toolkit"),
        ),
        // capitalize lowercase names only, keep mixed-case brands
        (
            r#"<meta property="og:site_name" content="nytimes"/>"#.to_owned(),
            Some("Nytimes"),
        ),
        (
            r#"<meta property="og:site_name" content="eBay"/>"#.to_owned(),
            Some("eBay"),
        ),
        (
            r#"<meta property="og:site_name" content="公視新聞網"/>"#.to_owned(),
            Some("公視新聞網"),
        ),
        // a URL is no sitename: fall back to the hostname
        (
            concat!(
                r#"<meta property="og:url" content="https://www.example.org/a"/>"#,
                r#"<meta property="article:publisher" content="https://www.facebook.com/example"/>"#
            )
            .to_owned(),
            Some("example.org"),
        ),
        // a URL sitename also hides the backups, the hostname is preferred to Twitter handles
        (
            concat!(
                r#"<meta property="og:url" content="https://www.example.org/a"/>"#,
                r#"<meta property="article:publisher" content="https://www.facebook.com/example"/>"#,
                r#"<meta name="twitter:site" content="@example1"/>"#
            )
            .to_owned(),
            Some("example.org"),
        ),
    ];

    for (head, expected) in tests {
        let metadata = extract(&head_page(&head));
        assert_eq!(metadata.sitename.as_deref(), expected, "{head}");
    }
}
