use super::common::owned;
use super::*;

#[test]
fn test_normalize_authors() {
    // Test if author names are normalized correctly.
    assert_eq!(authors(None, "John Doe").as_deref(), Some("John Doe"));
    assert_eq!(authors(None, "abc").as_deref(), Some("Abc"));
    assert_eq!(
        authors(None, "Steve Steve 123").as_deref(),
        Some("Steve Steve")
    );
    assert_eq!(
        authors(None, "By Steve Steve").as_deref(),
        Some("Steve Steve")
    );
    // no usable name -> returns current
    assert_eq!(authors(None, "123"), None);
    assert_eq!(
        authors(Some("Alice; Bob"), "John Doe").as_deref(),
        Some("Alice; Bob; John Doe")
    );
    assert_eq!(
        authors(Some("Alice; Bob"), "john.doe@example.com").as_deref(),
        Some("Alice; Bob")
    );
    assert_eq!(
        authors(Some("Alice"), "www.facebook.com/alice").as_deref(),
        Some("Alice")
    );
    assert_eq!(
        authors(None, "Jan Hvizdak, postmaster@aqua-fish.net").as_deref(),
        Some("Jan Hvizdak")
    );
    assert_eq!(
        authors(None, "By Frank Ready fready@centredaily.com").as_deref(),
        Some("Frank Ready")
    );
    // The escape inputs are built with concat! so the source holds no literal backslash-u sequence.
    assert_eq!(
        authors(None, concat!("\\", "u00e9tienne")).as_deref(),
        Some("Étienne")
    );
    // invalid \u escape must not raise
    assert_eq!(
        authors(None, concat!("Jane", "\\", "uZZ Doe")).as_deref(),
        Some(concat!("Jane", "\\", "uZZ Doe"))
    );
    assert_eq!(authors(None, "&#233;tienne").as_deref(), Some("Étienne"));
    assert_eq!(
        authors(None, "Alice &amp; Bob").as_deref(),
        Some("Alice; Bob")
    );
    assert_eq!(
        authors(None, "<b>John Doe</b>").as_deref(),
        Some("John Doe")
    );
    assert_eq!(authors(None, "John 😊 Doe").as_deref(), Some("John Doe"));
    assert_eq!(
        authors(None, "words by John Doe").as_deref(),
        Some("John Doe")
    );
    // usernames keep their digits, dates and trailing junk after a number go
    assert_eq!(authors(None, "John Doe123").as_deref(), Some("John Doe123"));
    assert_eq!(
        authors(None, "Need2KnowLion").as_deref(),
        Some("Need2KnowLion")
    );
    assert_eq!(
        authors(None, "Ralston18 Titan Moderator Oct").as_deref(),
        Some("Ralston")
    );
    assert_eq!(
        authors(None, "John Doe 12 March 2020").as_deref(),
        Some("John Doe")
    );
    assert_eq!(authors(None, "John_Doe").as_deref(), Some("John Doe"));
    assert_eq!(authors(None, "John Doe* ").as_deref(), Some("John Doe"));
    assert_eq!(
        authors(None, "John Doe of John Doe").as_deref(),
        Some("John Doe")
    );
    assert_eq!(
        authors(None, "John Doe — John Doe").as_deref(),
        Some("John Doe")
    );
    assert_eq!(
        authors(None, r#"John "The King" Doe"#).as_deref(),
        Some("John  Doe")
    );
    // dedup keeps the fullest form regardless of order
    assert_eq!(
        authors(Some("Smith"), "John Smith").as_deref(),
        Some("John Smith")
    );
    assert_eq!(
        authors(Some("John Smith"), "Smith").as_deref(),
        Some("John Smith")
    );
    assert_eq!(
        authors(Some("John Doe"), "John Doe").as_deref(),
        Some("John Doe")
    );
}

/// A dateline in a byline goes, with a one-word region after its comma; the people after it stay.
#[test]
fn test_normalize_authors_datelines() {
    let cases = [
        ("Jane Doe in Nadi, Fiji", "Jane Doe"),
        ("Jane Doe reporting from Kyiv", "Jane Doe"),
        ("Jane Doe reporting from Kyiv, Ukraine", "Jane Doe"),
        (
            "Jane Doe in Washington, D.C., and John Roe in Paris",
            "Jane Doe; John Roe",
        ),
        (
            "Jane Doe in Kuala Lumpur, Malaysia, and John Roe",
            "Jane Doe; John Roe",
        ),
        // co-authors after the comma stay, with or without a place of their own
        (
            "Jane Doe in London, John Roe in Paris",
            "Jane Doe; John Roe",
        ),
        ("Jane Doe in Paris, John Roe", "Jane Doe; John Roe"),
        // oracle: scripts/oracle.sh 'from trafilatura.json_metadata import normalize_authors; print(ascii(normalize_authors(None, "Jane Roe, in Paris with Bob Lee")))'
        ("Jane Roe, in Paris with Bob Lee", "Jane Roe; With Bob Lee"),
        (
            "Jane Doe in Paris, John Roe, Mary Major",
            "Jane Doe; John Roe; Mary Major",
        ),
    ];
    for (byline, expected) in cases {
        assert_eq!(authors(None, byline).as_deref(), Some(expected), "{byline}");
    }
}

/// Credit prefixes are removed without turning their words into extra authors.
#[test]
fn test_normalize_authors_credit_prefixes() {
    let cases = [
        ("Article written by Surname Name", Some("Surname Name")),
        ("Reviewed by Surname Name", Some("Surname Name")),
        ("Photos by Surname Name", Some("Surname Name")),
        ("This article was written by Jane Doe", Some("Jane Doe")),
        ("View all posts by Jane Doe", Some("Jane Doe")),
        ("WRITTEN BY Jane Doe", Some("Jane Doe")),
        ("By Jane Doe", Some("Jane Doe")),
        ("words Jane Doe", Some("Jane Doe")),
        ("von Jane Doe", Some("Jane Doe")),
        ("From Jane Doe", Some("Jane Doe")),
        ("Por Jane Doe", Some("Jane Doe")),
        ("par Jean Dupont", Some("Jean Dupont")),
        ("Door Jan Jansen", Some("Jan Jansen")),
        (
            "Jane Doe and Photos by John Roe",
            Some("Jane Doe; John Roe"),
        ),
        ("By", None),
    ];
    for (byline, expected) in cases {
        assert_eq!(authors(None, byline).as_deref(), expected, "{byline}");
    }
}

#[test]
fn test_normalize_json() {
    // Test JSON string normalization (escapes, surrogates, HTML).
    assert_eq!(
        normalize_json(concat!("Test ", "\\", "nthis")).unwrap(),
        "Test this"
    );
    assert_eq!(
        normalize_json(concat!(
            "\\",
            "uD800",
            "\\",
            "uDC00Hello",
            "\\",
            "uDBFF",
            "\\",
            "uDFFF"
        ))
        .unwrap(),
        "Hello"
    );
    assert_eq!(normalize_json("Test 【ABC】").unwrap(), "Test 【ABC】");
    assert_eq!(
        normalize_json("Seán Federico O'Murchú").unwrap(),
        "Seán Federico O'Murchú"
    );
}

#[test]
fn test_extract_json_shapes() {
    // JSON-LD container shapes and process_parent field-extraction branches.
    // @graph wrapper
    let metadata = extract_json_of(
        r#"[{"@context": "https://schema.org", "@graph": [{"@type": "Article", "author": {"name": "Jane Doe"}}]}]"#,
    );
    assert_eq!(metadata.author.as_deref(), Some("Jane Doe"));
    // list-valued articleSection
    let metadata =
        process_parent_of(r#"[{"@type": "Article", "articleSection": ["News", "Politics"]}]"#);
    assert_eq!(
        metadata.categories,
        Some(vec!["News".to_owned(), "Politics".to_owned()])
    );
    // a Person with a plain-string name yields the author
    let metadata = process_parent_of(r#"[{"@type": "Person", "name": "Jane Doe"}]"#);
    assert_eq!(metadata.author.as_deref(), Some("Jane Doe"));
    // a longer organization name supersedes a shorter sitename
    let metadata = process_parent_of(
        r#"[{"@type": "Organization", "name": "AB"}, {"@type": "Organization", "name": "ABCD Corp"}]"#,
    );
    assert_eq!(metadata.sitename.as_deref(), Some("ABCD Corp"));
    // schema.org Organization subtypes name the publisher too
    let metadata = process_parent_of(r#"[{"@type": "NGO", "name": "International Crisis Group"}]"#);
    assert_eq!(
        metadata.sitename.as_deref(),
        Some("International Crisis Group")
    );
    // Corporation is skipped: its legalName would supersede a shorter og:site_name
    let metadata = process_parent_of(r#"[{"@type": "Corporation", "name": "FinCompare GmbH"}]"#);
    assert_eq!(metadata.sitename, None);
    // a WebPage name (usually the page title) is only a last resort for the sitename
    let webpage = r#"{"@type": "WebPage", "name": "My Story - Example News"}"#;
    let website = r#"{"@type": "WebSite", "name": "Example News"}"#;
    let metadata = process_parent_of(&format!("[{webpage}, {website}]"));
    assert_eq!(metadata.sitename.as_deref(), Some("Example News"));
    let metadata = process_parent_of(&format!("[{webpage}]"));
    assert_eq!(
        metadata.sitename.as_deref(),
        Some("My Story - Example News")
    );
    let metadata = process_parent_with_backup(&format!("[{webpage}]"), Some("Example"));
    assert_eq!(metadata.sitename, None);
}

#[test]
fn test_json_webpage_name_across_blocks() {
    // A WebSite or Organization name in a later script block should replace a WebPage name.
    // Upstream marks this xfail(strict=True) ("script blocks are processed one by one, the WebPage name
    // wins in the first"): the assertion below is its output at the pinned release, as parity requires.
    let webpage = r#"{"@context": "https://schema.org", "@type": "WebPage", "name": "My Story - Example News"}"#;
    let organization =
        r#"{"@context": "https://schema.org", "@type": "Organization", "name": "Example News"}"#;
    let metadata = extract(&ld_page(&[webpage, organization]));
    assert_eq!(
        metadata.sitename.as_deref(),
        Some("My Story - Example News")
    );
}

#[test]
fn test_json_article_subtypes() {
    // Article subtypes yield the title and author.
    for article_type in ["TechArticle", "DiscussionForumPosting", "Report"] {
        let schema = format!(
            r#"{{"@context": "https://schema.org", "@type": "{article_type}", "headline": "Head Line", "author": "Jane Doe"}}"#
        );
        let metadata = extract(&ld_page(&[&schema]));
        assert_eq!(
            (metadata.title.as_deref(), metadata.author.as_deref()),
            (Some("Head Line"), Some("Jane Doe")),
            "{article_type}"
        );
    }
}

#[test]
fn test_json_wrapped() {
    // CDATA or comment wrappers around JSON-LD do not hide its content.
    let schema = r#"{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "Head Line", "author": "Jane Doe"}"#;
    let person = r#"{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "Head Line", "author": {"@type": "Person", "name": "Jane Doe"}}"#;
    let wrappers = [
        ("//<![CDATA[\n", "\n//]]>"),
        ("/*<![CDATA[*/", "/*]]>*/"),
        ("<![CDATA[", "]]>"),
        ("<!--", "-->"),
        (" <!-- ", " --> "),
        ("<!--", "--!>"),
    ];
    for (prefix, suffix) in wrappers {
        let metadata = extract(&ld_page(&[&format!("{prefix}{schema}{suffix}")]));
        assert_eq!(
            (metadata.title.as_deref(), metadata.author.as_deref()),
            (Some("Head Line"), Some("Jane Doe")),
            "{prefix:?} {suffix:?}"
        );
        // malformed JSON inside the wrapper goes through the regex fallback
        let payload = format!("{prefix}{}{suffix}", broken(person));
        let metadata = extract(&ld_page(&[&payload]));
        assert_eq!(
            (metadata.title.as_deref(), metadata.author.as_deref()),
            (Some("Head Line"), Some("Jane Doe")),
            "broken {prefix:?} {suffix:?}"
        );
    }
}

#[test]
fn test_json_regex_fallback() {
    // Malformed JSON-LD is read field by field.
    let page = |extra: &str| {
        let schema = format!(
            r#"{{"@context": "https://schema.org", {extra}"headline": "Real Headline", "author": {{"name": "Jane Doe"}}}}"#
        );
        extract(&ld_page(&[&broken(&schema)]))
    };
    let rows = [
        ("", None),
        (
            r#""@type": ["Thing", "NewsArticle"], "#,
            Some("newsarticle"),
        ),
        (
            r#""@type": ["NewsArticle", "WebPage"], "#,
            Some("newsarticle"),
        ),
        // only the first @type is read, later ones may be nested
        (
            r#""@type": "Thing", "mainEntityOfPage": {"@type": "WebPage"}, "#,
            None,
        ),
    ];
    for (extra, pagetype) in rows {
        let metadata = page(extra);
        assert_eq!(
            (
                metadata.title.as_deref(),
                metadata.author.as_deref(),
                metadata.pagetype.as_deref()
            ),
            (Some("Real Headline"), Some("Jane Doe"), pagetype),
            "{extra}"
        );
    }
    let metadata = page(r#""@type": "NewsArticle", "articleSection": ["News", "Politics"], "#);
    assert_eq!(
        (
            metadata.title.as_deref(),
            metadata.author.as_deref(),
            metadata.categories
        ),
        (
            Some("Real Headline"),
            Some("Jane Doe"),
            Some(owned(&["News", "Politics"]))
        )
    );
}

#[test]
fn test_json_regex_fallback_keeps_earlier_values() {
    // A title and categories found before the malformed block are kept.
    let first =
        r#"{"@context": "https://schema.org", "@type": "NewsArticle", "articleSection": "News"}"#;
    let second = broken(
        r#"{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "JSON Title", "articleSection": []}"#,
    );
    let mut metadata = blank_document();
    metadata.title = Some("Meta Title".to_owned());
    fill_meta_json(&mut metadata, &ld_page(&[first, &second]));
    assert_eq!(
        (metadata.title.as_deref(), metadata.categories),
        (Some("Meta Title"), Some(owned(&["News"])))
    );
}

#[test]
fn test_json_values() {
    // Field values in valid JSON-LD. Upstream's list case "strings in lists are normalized too" is
    // the last assertion: its field is a list, which the table of strings cannot hold.
    const ARTICLE_LD: &str = r#""@context": "https://schema.org", "@type": "NewsArticle""#;
    let article = |extra: &str| format!("{{{ARTICLE_LD}{extra}}}");
    let person = |parts: &str| {
        format!(r#", "headline": "Head Line", "author": {{"@type": "Person", {parts}}}"#)
    };
    type Row = (Vec<String>, Vec<(&'static str, Option<&'static str>)>);
    let rows: [Row; 10] = [
        // a publisher name that is not a string is skipped
        (
            vec![article(
                r#", "headline": "Head Line", "publisher": {"name": ["A Site", "B Site"]}"#,
            )],
            vec![("sitename", None), ("title", Some("Head Line"))],
        ),
        (
            vec![article(
                r#", "author": {"@type": "Person", "givenName": "Jane", "familyName": "Doe"}"#,
            )],
            vec![("author", Some("Jane Doe"))],
        ),
        // name parts that are not strings are skipped, the other fields stay
        (
            vec![article(&person(r#""givenName": "Jane", "familyName": null"#))],
            vec![("title", Some("Head Line"))],
        ),
        (
            vec![article(&person(r#""givenName": null, "familyName": null"#))],
            vec![("title", Some("Head Line")), ("author", None)],
        ),
        (
            vec![article(
                r#", "author": {"@type": "Person", "givenName": "Jane", "additionalName": ["M."], "familyName": "Doe"}"#,
            )],
            vec![("author", Some("Jane Doe"))],
        ),
        // the name wins over its parts
        (
            vec![article(
                r#", "author": {"@type": "Person", "name": "Jane Doe", "givenName": "J."}"#,
            )],
            vec![("author", Some("Jane Doe"))],
        ),
        // a type that is not a string does not stop the next block
        (
            vec![
                r#"{"@context": "https://schema.org", "@type": 1}"#.to_owned(),
                article(r#", "headline": "Head Line""#),
            ],
            vec![("title", Some("Head Line"))],
        ),
        (
            vec![
                r#"{"@context": "https://schema.org", "@type": [true]}"#.to_owned(),
                article(r#", "headline": "Head Line""#),
            ],
            vec![("title", Some("Head Line"))],
        ),
        // an empty script block does not stop the next one
        (
            vec![
                String::new(),
                article(r#", "author": {"@type": "Person", "name": "Jane Doe"}"#),
            ],
            vec![("author", Some("Jane Doe"))],
        ),
        // a WebPage name that is not a string does not hide a later one
        (
            vec![
                r#"{"@context": "https://schema.org", "@graph": [{"@type": "WebPage", "name": ["x"]}, {"@type": "WebPage", "name": "Example Site Online"}]}"#.to_owned(),
            ],
            vec![("sitename", Some("Example Site Online"))],
        ),
    ];
    for (payloads, expected) in rows {
        let payloads: Vec<&str> = payloads.iter().map(String::as_str).collect();
        let metadata = extract(&ld_page(&payloads));
        for (field, value) in expected {
            let actual = match field {
                "title" => metadata.title.as_deref(),
                "author" => metadata.author.as_deref(),
                "sitename" => metadata.sitename.as_deref(),
                other => panic!("unchecked field {other}"),
            };
            assert_eq!(actual, value, "{field}: {payloads:?}");
        }
    }
    // strings in lists are normalized too
    let metadata = extract(&ld_page(&[&article(
        r#", "articleSection": ["Food &amp; Drink", "<b>News</b>"]"#,
    )]));
    assert_eq!(metadata.categories, Some(owned(&["Food & Drink", "News"])));
}

#[test]
fn test_json_non_string_values() {
    // Lists and objects in string slots must not reach the output serializers.
    let payload = r#"{"@context":"https://schema.org","@type":"NewsArticle","headline":["a","b"],"articleSection":[{"x":1},"News"]}"#;
    let page = format!(
        r#"<html><head><script type="application/ld+json">{payload}</script><meta name="keywords" content="a&#1;,b"></head><body><article><p>{}</p></article></body></html>"#,
        "Some article text here. ".repeat(20)
    );
    // oracle: scripts/oracle.sh, bool(extract(page, output_format=f, with_metadata=True)) is True for
    // txt, xml, xmltei, html and json
    for format in [
        Format::Txt,
        Format::Xml,
        Format::XmlTei,
        Format::Html,
        Format::Json,
    ] {
        let extractor = Options::new().format(format).with_metadata(true).build();
        let output = extractor.extract(&Input::text(&page), &Call::default());
        assert!(output.is_ok_and(|text| !text.is_empty()), "{format:?}");
    }
    let metadata = extract(&page);
    assert_eq!(metadata.title.as_deref(), Some("a"));
    assert_eq!(metadata.categories, Some(owned(&["News"])));
    assert_eq!(metadata.tags, Some(owned(&["a", "b"])));
}

#[test]
fn json_headline_list_keeps_the_first_usable_string() {
    // oracle: extract_metadata(page with this headline) for each payload, read `.title`
    let article = |headline: &str| {
        format!(
            r#"{{"@context":"https://schema.org","@type":"NewsArticle","headline":{headline}}}"#
        )
    };
    for (headline, expected) in [
        (r#"[" ","","  Real Title "," B"]"#, "Real Title"),
        // unescaped once by the value pipeline and once by `Document.clean_and_trim`
        (r#"["&amp;amp;amp;"]"#, "&amp;"),
        (r#""&amp;amp;amp;""#, "&amp;"),
    ] {
        let metadata = extract(&ld_page(&[&article(headline)]));
        assert_eq!(metadata.title.as_deref(), Some(expected), "{headline}");
    }
}

#[test]
fn test_json_metadata_robustness() {
    // Malformed/edge JSON-LD shapes must not raise and should extract where possible.
    let call = Call::default();
    let author_1 = JSON_AUTHOR_1.as_ref().expect("JSON_AUTHOR_1 compiles");
    let author_2 = JSON_AUTHOR_2.as_ref().expect("JSON_AUTHOR_2 compiles");
    // "names" key leaves the first author regex group empty
    assert_eq!(
        extract_json_author(r#"{"author":{"names":"Jane Doe"}}"#, author_1, &call)
            .unwrap()
            .as_deref(),
        Some("Jane Doe")
    );
    assert_eq!(
        extract_json_author(r#"{"author":{"name":"Jane Doe"}}"#, author_1, &call)
            .unwrap()
            .as_deref(),
        Some("Jane Doe")
    );
    assert_eq!(
        extract_json_author(r#"{"Person":{"names":"Jane Doe"}}"#, author_2, &call)
            .unwrap()
            .as_deref(),
        Some("Jane Doe")
    );
    // a single-word match (no space) is skipped
    assert_eq!(
        extract_json_author(r#"{"author":{"name":"Cher"}}"#, author_1, &call).unwrap(),
        None
    );
    // publisher as a bare string
    assert_eq!(
        process_parent_of(r#"[{"publisher": "the name of co"}]"#).sitename,
        None
    );
    assert_eq!(
        process_parent_of(r#"[{"publisher": {"name": "Acme"}}]"#)
            .sitename
            .as_deref(),
        Some("Acme")
    );
    // Person.name as a list must not raise
    assert_eq!(
        process_parent_of(r#"[{"@type": "Person", "name": ["Jane", "Doe"]}]"#).author,
        None
    );
    // article author as a list of plain strings must be extracted, not dropped
    assert_eq!(
        process_parent_of(r#"[{"@type": "Article", "author": ["John Doe", "Jane Smith"]}]"#)
            .author
            .as_deref(),
        Some("John Doe; Jane Smith")
    );
    // non-dict items are skipped
    assert!(
        common::metadata(
            r#"<html><body><script type="application/ld+json">[123]</script></body></html>"#,
            None,
            true,
            &[]
        )
        .is_some()
    );
}

#[test]
fn test_json_metadata_error_fallback() {
    // An error in JSON-LD processing is kept out of the other metadata.
    // Adaptation: upstream forces the error by patching `extract_meta_json` and reads the log record,
    // which this crate does not emit. The error here is the `RecursionError` of `json.loads` on an
    // author string that holds JSON nested 10,000 deep, which upstream's `except Exception` catches.
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    let payload = format!(
        r#"{{"@context": "https://schema.org", "@type": "NewsArticle", "author": "{deep}"}}"#
    );
    let page = format!(
        r#"<html><head><title>Test title</title><script type="application/ld+json">{payload}</script></head><body></body></html>"#
    );
    let metadata = extract(&page);
    assert_eq!(metadata.title.as_deref(), Some("Test title"));
    assert_eq!(metadata.author, None);
}

#[test]
fn test_json_author_type_arrays() {
    // Extract Person authors regardless of whether their type is a string or an array.
    let rows: [(&str, Option<&str>); 9] = [
        (r#"{"name": "Jane Doe"}"#, Some("Jane Doe")),
        (
            r#"{"@type": "Person", "name": "Jane Doe"}"#,
            Some("Jane Doe"),
        ),
        (
            r#"{"@type": ["Person"], "name": "Jane Doe"}"#,
            Some("Jane Doe"),
        ),
        (
            r#"{"@type": ["Thing", "Person"], "name": "Jane Doe"}"#,
            Some("Jane Doe"),
        ),
        (
            r#"{"@type": ["Person", "Thing"], "name": "Jane Doe"}"#,
            Some("Jane Doe"),
        ),
        (r#"{"@type": "Organization", "name": "Example News"}"#, None),
        (
            r#"{"@type": ["Organization"], "name": "Example News"}"#,
            None,
        ),
        (r#"{"@type": [], "name": "Jane Doe"}"#, None),
        (r#"{"@type": null, "name": "Jane Doe"}"#, None),
    ];
    for as_array in [false, true] {
        for (author, expected) in rows {
            let author = if as_array {
                format!("[{author}]")
            } else {
                author.to_owned()
            };
            let metadata = extract(&format!(
                r#"<html><head><script type="application/ld+json">{{"@context": "https://schema.org", "@type": "NewsArticle", "author": {author}}}</script></head></html>"#
            ));
            assert_eq!(metadata.author.as_deref(), expected, "author {author}");
        }
    }
}

#[test]
fn test_json_article_type_arrays() {
    // Extract article metadata when an unrecognized type precedes the article type.
    let article_types: [(&str, &str); 6] = [
        (r#""NewsArticle""#, "newsarticle"),
        (r#"["NewsArticle"]"#, "newsarticle"),
        (r#"["NewsArticle", "Thing"]"#, "newsarticle"),
        (r#"["Thing", "NewsArticle"]"#, "newsarticle"),
        (r#"["CreativeWork", "Article"]"#, "article"),
        (r#"["Thing", "nEwSaRtIcLe"]"#, "newsarticle"),
    ];
    for author_type in [r#""Person""#, r#"["Person"]"#] {
        for (article_type, pagetype) in article_types {
            let metadata = extract(&format!(
                r#"<html><head><script type="application/ld+json">{{"@context": "https://schema.org", "@type": {article_type}, "author": {{"@type": {author_type}, "name": "Jane Doe"}}, "publisher": {{"@type": "Organization", "name": "Example News"}}, "headline": "Example headline", "articleSection": "News"}}</script></head></html>"#
            ));
            assert_eq!(
                metadata.author.as_deref(),
                Some("Jane Doe"),
                "{article_type}"
            );
            assert_eq!(
                metadata.pagetype.as_deref(),
                Some(pagetype),
                "{article_type}"
            );
            assert_eq!(metadata.sitename.as_deref(), Some("Example News"));
            assert_eq!(metadata.title.as_deref(), Some("Example headline"));
            assert_eq!(metadata.categories, Some(vec!["News".to_owned()]));
        }
    }
}

#[test]
fn test_json_node_type_arrays() {
    // Recognize supported node types without changing precedence among known types.
    type Row = (
        &'static str,
        Option<&'static str>,
        Option<&'static str>,
        Option<&'static str>,
    );
    let rows: [Row; 18] = [
        (r#""Person""#, Some("Example Name"), None, None),
        (r#"["Person"]"#, Some("Example Name"), None, None),
        (r#"["Thing", "Person"]"#, Some("Example Name"), None, None),
        (
            r#"["Thing", "Organization"]"#,
            None,
            None,
            Some("Example Name"),
        ),
        (
            r#"["Thing", "WebSite"]"#,
            None,
            Some("website"),
            Some("Example Name"),
        ),
        (r#"["Thing", "FAQPage"]"#, None, Some("faqpage"), None),
        (r#"["Person", "Article"]"#, Some("Example Name"), None, None),
        (
            r#"["Article", "Person"]"#,
            Some("Nested Author"),
            Some("article"),
            None,
        ),
        (
            r#"["WebPage", "NewsArticle"]"#,
            None,
            Some("webpage"),
            Some("Example Name"),
        ),
        (
            r#"["NewsArticle", "WebPage"]"#,
            Some("Nested Author"),
            Some("newsarticle"),
            None,
        ),
        (
            r#"["TechArticle", "Article"]"#,
            Some("Nested Author"),
            Some("techarticle"),
            None,
        ),
        (
            r#""DiscussionForumPosting""#,
            Some("Nested Author"),
            Some("discussionforumposting"),
            None,
        ),
        (
            r#"["NewsArticle", null]"#,
            Some("Nested Author"),
            Some("newsarticle"),
            None,
        ),
        (r#"["Thing", "Unknown"]"#, None, None, None),
        (r#"["Thing", null]"#, None, None, None),
        (r#""Thing""#, None, None, None),
        (r#"[]"#, None, None, None),
        (r#"null"#, None, None, None),
    ];
    for (node_type, author, pagetype, sitename) in rows {
        let metadata = extract(&format!(
            r#"<html><head><script type="application/ld+json">{{"@context": "https://schema.org", "@type": {node_type}, "name": "Example Name", "author": {{"@type": "Person", "name": "Nested Author"}}}}</script></head></html>"#
        ));
        assert_eq!(
            (
                metadata.author.as_deref(),
                metadata.pagetype.as_deref(),
                metadata.sitename.as_deref()
            ),
            (author, pagetype, sitename),
            "@type {node_type}"
        );
    }
}

// Adaptation: upstream counts process_parent calls through a monkeypatch of the module attribute,
// which has no Rust analog. The call count is checked through the check counter in
// json_metadata::tests::flat_list_is_processed_once, so this test checks the list result only.
#[test]
fn test_extract_json_processes_list_once() {
    // A flat list of @context objects is processed once, not once per item.
    let metadata = extract_json_of(
        r#"[{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "A", "author": {"name": "Jane Doe"}}, {"@context": "https://schema.org", "@type": "NewsArticle", "headline": "B", "author": {"name": "Jane Doe"}}]"#,
    );
    assert_eq!(metadata.author.as_deref(), Some("Jane Doe"));
}

#[test]
fn test_json_context() {
    // Only schema.org blocks are processed, whatever the form of their @context.
    let rows: [(&str, Option<&str>); 7] = [
        // valid schema.org forms other than a plain string
        (r#""https://www.schema.org""#, Some("Jane Doe")),
        (
            r#"["https://schema.org", {"@language": "en"}]"#,
            Some("Jane Doe"),
        ),
        (r#"{"@vocab": "https://schema.org/"}"#, Some("Jane Doe")),
        // another vocabulary is skipped
        (r#""https://example.org""#, None),
        ("[]", None),
        (r#"{"@vocab": "https://example.org/"}"#, None),
        ("1", None),
    ];
    for (context, author) in rows {
        let payload = format!(
            r#"{{"@context": {context}, "@type": "NewsArticle", "author": {{"@type": "Person", "name": "Jane Doe"}}}}"#
        );
        assert_eq!(
            extract(&ld_page(&[&payload])).author.as_deref(),
            author,
            "{context}"
        );
    }
}

#[test]
fn test_json_malformed_items() {
    const AUTHOR: &str = r#"{"@type":"Person","name":"Jane Doe"}"#;
    const ARTICLE: &str = r#""@context":"https://schema.org","@type":"NewsArticle","author":{"@type":"Person","name":"Jane Doe"},"headline":"Real Headline""#;
    let article = |author: &str| format!("{{{}}}", ARTICLE.replace(AUTHOR, author));
    let rows: [(String, Option<&str>); 9] = [
        // one malformed item must not discard the others
        (article(&format!("[null,{AUTHOR}]")), Some("Jane Doe")),
        (article(&format!("[3,{AUTHOR}]")), Some("Jane Doe")),
        (
            format!(r#"[[{{"@type":"Thing"}}], {{{ARTICLE}}}]"#),
            Some("Jane Doe"),
        ),
        (
            format!(r#"{{"@context":"https://schema.org","@graph":[1, {{{ARTICLE}}}]}}"#),
            Some("Jane Doe"),
        ),
        (format!("[null, {{{ARTICLE}}}]"), Some("Jane Doe")),
        (article(r#"{"name":["Jane Doe", null]}"#), Some("Jane Doe")),
        // an author string holding a JSON scalar is skipped, the rest of the block is kept
        (article(r#""123""#), None),
        // an author string may hold a serialized object or a plain name list
        (article(r#""{\"name\": \"John Roe\"}""#), Some("John Roe")),
        (
            article(r#""Jane Doe and John Roe""#),
            Some("Jane Doe; John Roe"),
        ),
    ];
    for (payload, author) in rows {
        let metadata = extract(&ld_page(&[&payload]));
        assert_eq!(
            (metadata.title.as_deref(), metadata.author.as_deref()),
            (Some("Real Headline"), author),
            "{payload}"
        );
    }
}

#[test]
fn test_json_article_section_values() {
    // an articleSection that is not a string or a list of strings must not discard the headline
    let rows: [(&str, &[&str]); 3] = [
        ("null", &[]),
        ("3", &[]),
        (r#"["Weather", null, 3]"#, &["Weather"]),
    ];
    for (section, categories) in rows {
        let schema = format!(
            r#"{{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "Storm hits coast", "articleSection": {section}}}"#
        );
        let metadata = extract(&ld_page(&[&schema]));
        assert_eq!(
            (metadata.title.as_deref(), metadata.categories),
            (Some("Storm hits coast"), Some(owned(categories))),
            "{section}"
        );
    }
}

#[test]
fn test_json_article_image_reference_with_content_url() {
    // oracle: extract_metadata(page, default_url="https://example.org/story").image is "a.jpg": a
    // reference that carries its own contentUrl is not looked up by its @id
    let schema = r##"{"@context": "https://schema.org", "@graph": [{"@id": "#i", "@type": "ImageObject", "url": "b.jpg"}, {"@type": "NewsArticle", "image": {"@id": "#i", "contentUrl": "a.jpg"}}]}"##;
    let page = ld_page(&[schema]);
    let metadata = common::metadata(&page, Some("https://example.org/story"), true, &[]).unwrap();
    assert_eq!(metadata.image.as_deref(), Some("a.jpg"));
}

#[test]
fn test_json_article_image() {
    // the image of the first article node, not the publisher logo
    const JSON_IMAGE: &str = "https://example.org/story.jpg";
    let images = [
        format!(r#""{JSON_IMAGE}""#),
        format!(r#"{{"@type": "ImageObject", "url": "{JSON_IMAGE}"}}"#),
        format!(r#"{{"@type": "ImageObject", "contentUrl": "{JSON_IMAGE}"}}"#),
        format!(r#"[null, {{"url": "{JSON_IMAGE}"}}]"#),
        r##"{"@id": "#photo"}"##.to_owned(),
    ];
    for image in images {
        let schema = format!(
            r##"{{"@context": "https://schema.org", "@graph": [null, {{"@type": "Organization", "name": "Example News", "logo": {{"url": "https://example.org/logo.jpg"}}}}, {{"@type": "NewsArticle", "mainEntityOfPage": {{"@id": "https://example.org/story"}}, "image": {image}}}, {{"@type": "ImageObject", "@id": "#photo", "url": "{JSON_IMAGE}"}}]}}"##
        );
        let page = ld_page(&[&schema]);
        let url = Some("https://example.org/story");
        let image_of = |page: &str| common::metadata(page, url, true, &[]).unwrap().image;
        assert_eq!(image_of(&page).as_deref(), Some(JSON_IMAGE), "{image}");
        // a meta image comes first
        let with_meta = page.replace(
            "<head>",
            r#"<head><meta property="og:image" content="https://example.org/og.jpg"/>"#,
        );
        assert_eq!(
            image_of(&with_meta).as_deref(),
            Some("https://example.org/og.jpg"),
            "{image}"
        );
    }
}
