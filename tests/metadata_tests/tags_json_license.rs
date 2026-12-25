use super::*;

/// `extract_title(html.fromstring(html))`.
fn title_of(html: &str) -> Option<String> {
    let (tree, root) = parse_html(html);
    extract_title(&tree, root, &Call::default()).unwrap()
}

#[test]
fn test_normalize_tags() {
    assert_eq!(normalize_tags("   ").unwrap(), "");
    assert_eq!(normalize_tags(" 1 &amp; 2 ").unwrap(), "1 & 2");
}

#[test]
fn test_catstags() {
    // Test extraction of categories and tags
    let cases: [(&str, &str, Vec<&str>); 12] = [
        (
            r#"<html><body><p class="entry-categories"><a href="https://example.org/category/cat1/">Cat1</a>, <a href="https://example.org/category/cat2/">Cat2</a></p></body></html>"#,
            "categories",
            vec!["Cat1", "Cat2"],
        ),
        (
            r#"<html><body><div class="postmeta"><a href="https://example.org/category/cat1/">Cat1</a></div></body></html>"#,
            "categories",
            vec!["Cat1"],
        ),
        (
            r#"<html><body><p class="entry-tags"><a href="https://example.org/tags/tag1/">Tag1</a>, <a href="https://example.org/tags/tag2/">Tag2</a></p></body></html>"#,
            "tags",
            vec!["Tag1", "Tag2"],
        ),
        (
            r#"<html><head><meta name="keywords" content="sodium, salt, paracetamol, blood, pressure, high, heart, &amp;quot, intake, warning, study, &amp;quot, medicine, dissolvable, cardiovascular" /></head></html>"#,
            "tags",
            vec![
                "sodium",
                "salt",
                "paracetamol",
                "blood",
                "pressure",
                "high",
                "heart",
                "intake",
                "warning",
                "study",
                "medicine",
                "dissolvable",
                "cardiovascular",
            ],
        ),
        // plural "/categories/" in the href must be recognised
        (
            r#"<html><body><p class="entry-categories"><a href="https://example.org/categories/cat1/">Cat1</a></p></body></html>"#,
            "categories",
            vec!["Cat1"],
        ),
        // article:tag meta -> tags
        (
            r#"<html><head><meta property="article:tag" content="Sports"/></head><body/></html>"#,
            "tags",
            vec!["Sports"],
        ),
        // article:tag holds one tag, keywords split on every comma
        (
            r#"<html><head><meta property="article:tag" content="Smith, John"/></head><body/></html>"#,
            "tags",
            vec!["Smith, John"],
        ),
        (
            r#"<html><head><meta name="keywords" content="2019,2020,elections"/></head><body/></html>"#,
            "tags",
            vec!["2019", "2020", "elections"],
        ),
        (
            r#"<html><head><meta name="keywords" content="1, 2"/></head><body/></html>"#,
            "tags",
            vec!["1", "2"],
        ),
        // category fallback via article:section meta (no category links)
        (
            r#"<html><head><meta property="article:section" content="Politics"/></head><body/></html>"#,
            "categories",
            vec!["Politics"],
        ),
        // article:section is no tag
        (
            r#"<html><head><meta property="article:section" content="Politics"/></head><body/></html>"#,
            "tags",
            vec![],
        ),
        // the first selector with results wins
        (
            r#"<html><body><p class="entry-categories"><a href="https://example.org/category/cat1/">Cat1</a></p><div class="postmeta"><a href="https://example.org/category/cat2/">Cat2</a></div></body></html>"#,
            "categories",
            vec!["Cat2"],
        ),
    ];
    for (doc, attr, expected) in cases {
        let metadata = extract(doc);
        let actual = match attr {
            "categories" => metadata.categories,
            "tags" => metadata.tags,
            other => panic!("no field {other}"),
        };
        assert_eq!(actual, Some(owned(&expected)), "{doc}");
    }
}

#[test]
fn test_catstags_nested_blocks() {
    // links under many nested matching blocks: each one once, in document order
    for (block, attr, href) in [
        ("div class='row'", "tags", "/tag/"),
        ("div class='entry-meta'", "categories", "/category/"),
    ] {
        let tag = block.split(' ').next().unwrap();
        let rows: String = (0..1000)
            .map(|i| {
                format!(
                    "<{block}><{block}><a href='{href}t{i}/'>T{i}</a></{tag}><a href='{href}u{i}/'>U{i}</a></{tag}>"
                )
            })
            .collect();
        let expected: Vec<String> = (0..1000)
            .flat_map(|i| [format!("T{i}"), format!("U{i}")])
            .collect();
        let metadata = extract(&format!(
            "<html><body><{block}>{rows}</{tag}></body></html>"
        ));
        let actual = match attr {
            "categories" => metadata.categories,
            _ => metadata.tags,
        };
        assert_eq!(actual, Some(expected), "{block}");
    }
}

/// `ld_keywords(keywords)`: a JSON-LD article whose `keywords` is the JSON text `keywords`.
fn ld_keywords(keywords: &str) -> String {
    format!(
        r#"<script type="application/ld+json">{{"@context": "https://schema.org", "@type": "Article", "keywords": {keywords}}}</script>"#
    )
}

#[test]
fn test_tags_and_categories_sources() {
    // Meta tags, links and JSON-LD keywords, see #1175.
    let many = format!(
        "\"{}\"",
        (0..51)
            .map(|i| format!("word{i}"))
            .collect::<Vec<_>>()
            .join(", ")
    );
    let cases: [(String, &str, Vec<&str>, Vec<&str>); 12] = [
        (String::new(), r#"<a href="/t/lxml" rel="tag">lxml</a>"#, vec!["lxml"], vec![]),
        (String::new(), r#"<a href="/c/news" rel="category tag">News</a>"#, vec![], vec!["News"]),
        (ld_keywords(r#""lxml, html""#), "", vec!["lxml", "html"], vec![]),
        (
            r#"<meta property="article:tag" content="lxml,html,xml">"#.to_owned(),
            "",
            vec!["lxml", "html", "xml"],
            vec![],
        ),
        (r#"<meta name="keywords" content="lxml, LXML">"#.to_owned(), "", vec!["lxml"], vec![]),
        (
            r#"<meta name="keywords" content=",">"#.to_owned(),
            r#"<div class="tags"><a href="/tag/lxml">lxml</a></div>"#,
            vec!["lxml"],
            vec![],
        ),
        // a single article:tag with two parts can be a name
        (
            r#"<meta property="article:tag" content="Smith, John">"#.to_owned(),
            "",
            vec!["Smith, John"],
            vec![],
        ),
        // several article:tag values stay as they are
        (
            r#"<meta property="article:tag" content="lxml, html, xml"><meta property="article:tag" content="Smith, John">"#.to_owned(),
            "",
            vec!["lxml, html, xml", "Smith, John"],
            vec![],
        ),
        // tag links come before JSON-LD keywords
        (
            ld_keywords(r#""lxml, html""#),
            r#"<div class="tags"><a href="/tag/xml">xml</a></div>"#,
            vec!["xml"],
            vec![],
        ),
        // a category link is no tag
        (
            ld_keywords(r#""lxml, html""#),
            r#"<a href="/c/news" rel="category tag">News</a>"#,
            vec!["lxml", "html"],
            vec!["News"],
        ),
        // JSON-LD keywords without URLs and overlong lists
        (
            ld_keywords(r#"["lxml", "https://example.org/tag/html"]"#),
            "",
            vec!["lxml"],
            vec![],
        ),
        (ld_keywords(&many), "", vec![], vec![]),
    ];
    for (head, body, tags, categories) in cases {
        let metadata = extract(&format!(
            "<html><head>{head}</head><body>{body}</body></html>"
        ));
        assert_eq!(
            (metadata.tags, metadata.categories),
            (Some(owned(&tags)), Some(owned(&categories))),
            "{head} {body}"
        );
    }
}

#[test]
fn test_date_config() {
    // "A user date_config without 'max_date' must not raise, and must not be mutated."
    // Adaptation: a DateParams with max_date None, passed by reference, stands for the dict. The
    // no-mutation half is a compile-time guarantee: a shared borrow of a type without interior
    // mutability cannot change it, so no runtime comparison is made.
    let config = DateParams {
        original_date: true,
        extensive_search: false,
        max_date: None,
    };
    let doc = "<html><head><title>T</title></head><body><p>x</p></body></html>";
    let (tree, root) = parse_html(doc);
    let result = extract_metadata(
        &tree,
        root,
        None,
        Some(&config),
        false,
        &HashSet::new(),
        &Call::default(),
    );
    assert!(result.is_ok());
}

#[test]
fn test_extract_title_fallbacks() {
    // Fallback titles are trimmed; nothing found returns None.
    assert_eq!(
        title_of("<html><body><h1>  A  </h1><h1>B</h1></body></html>").as_deref(),
        Some("A")
    );
    assert_eq!(title_of("<html><body><p>x</p></body></html>"), None);
    // regression #400: an empty single <h1> must not block a non-empty <h2>
    assert_eq!(
        title_of("<html><body><h1></h1><h2>Real Title</h2></body></html>").as_deref(),
        Some("Real Title")
    );
}

#[test]
fn test_license() {
    // rel tokens: `license` among others, in any case, split on any whitespace
    for (rel, expected) in [
        ("license noopener", Some("Publication terms")),
        ("noopener license noreferrer", Some("Publication terms")),
        ("LICENSE", Some("Publication terms")),
        ("\tlicense\nnoopener", Some("Publication terms")),
        // the rel token must be complete
        ("not-license", None),
    ] {
        let metadata = extract(&format!(
            r#"<html><body><a href="https://example.org/terms" rel="{rel}">Publication terms</a></body></html>"#
        ));
        assert_eq!(metadata.license.as_deref(), expected, "{rel:?}");
    }
    // Test extraction of CC licenses
    // a rel
    let metadata = extract(
        r#"<html><body><p><a href="https://creativecommons.org/licenses/by-sa/4.0/" rel="license">CC BY-SA</a></p></body></html>"#,
    );
    assert_eq!(metadata.license.as_deref(), Some("CC BY-SA 4.0"));
    let metadata = extract(
        r#"<html><body><p><a href="https://licenses.org/unknown" rel="license">Unknown</a></p></body></html>"#,
    );
    assert_eq!(metadata.license.as_deref(), Some("Unknown"));
    // footer
    let metadata = extract(
        r#"<html><body><footer><a href="https://creativecommons.org/licenses/by-sa/4.0/">CC BY-SA</a></footer></body></html>"#,
    );
    assert_eq!(metadata.license.as_deref(), Some("CC BY-SA 4.0"));
    // footer: netzpolitik.org
    let metadata = extract(
        r#"<html><body>
<div class="footer__navigation">
<p class="footer__licence">
            <strong>Lizenz: </strong>
            Die von uns verfassten Inhalte stehen, soweit nicht anders vermerkt, unter der Lizenz
            <a href="http://creativecommons.org/licenses/by-nc-sa/4.0/">Creative Commons BY-NC-SA 4.0.</a>
        </p>
    </div>
</body></html>"#,
    );
    assert_eq!(metadata.license.as_deref(), Some("CC BY-NC-SA 4.0"));
    // this is not a license. Adaptation: the literal tabs of upstream's source are \t escapes.
    let metadata = extract(
        "<html><body><footer class=\"entry-footer\">\n\t<span class=\"cat-links\">Posted in <a href=\"https://sallysbakingaddiction.com/category/seasonal/birthday/\" rel=\"category tag\">Birthday</a></span>\n\t</footer></body></html>",
    );
    assert_eq!(metadata.license, None);
    // this is a license
    let metadata = extract(
        "<html><body><footer class=\"entry-footer\">\n\t<span>The license is <a href=\"https://example.org/1\">CC BY-NC</a></span>\n\t</footer></body></html>",
    );
    assert_eq!(metadata.license.as_deref(), Some("CC BY-NC"));
    // license text wrapped in nested markup (text_content, not .text)
    let metadata = extract(
        r#"<html><body><footer><a href="/x"><span>CC BY-SA 4.0</span></a></footer></body></html>"#,
    );
    assert_eq!(metadata.license.as_deref(), Some("CC BY-SA 4.0"));
    // a rel=license link with no href/text cue yields no license
    let metadata = extract(r#"<html><body><p><a rel="license" href="/x"></a></p></body></html>"#);
    assert_eq!(metadata.license, None);
}

#[test]
fn test_images() {
    // Image extraction from meta SEO tags
    let cases = [
        (
            r#"<html><head><meta property="image" content="https://example.org/example.jpg"></html>"#,
            Some("https://example.org/example.jpg"),
        ),
        (
            r#"<html><head><meta property="og:image:url" content="example.jpg"></html>"#,
            Some("example.jpg"),
        ),
        (
            r#"<html><head><meta property="og:image" content="https://example.org/example-opengraph.jpg" /><body/></html>"#,
            Some("https://example.org/example-opengraph.jpg"),
        ),
        (
            r#"<html><head><meta property="twitter:image" content="https://example.org/example-twitter.jpg"></html>"#,
            Some("https://example.org/example-twitter.jpg"),
        ),
        (
            r#"<html><head><meta property="twitter:image:src" content="example-twitter.jpg"></html>"#,
            Some("example-twitter.jpg"),
        ),
        (
            r#"<html><head><meta name="twitter:image" content="https://example.org/example-name.jpg"></html>"#,
            Some("https://example.org/example-name.jpg"),
        ),
        (
            r#"<html><head><meta name="robots" content="index, follow, max-image-preview:large, max-snippet:-1, max-video-preview:-1" /></html>"#,
            None,
        ),
    ];
    for (doc, expected) in cases {
        assert_eq!(extract(doc).image.as_deref(), expected, "{doc}");
    }
}

/// The page of test_document_as_dict, shared with test_document_as_dict_metadata_lines, which needs
/// its date.
const DOCUMENT_AS_DICT_PAGE: &str = r#"
    <html>
    <head>
        <title>Test Title</title>
        <meta itemprop="author" content="Jenny Smith" />
        <meta property="og:url" content="https://example.org" />
        <meta itemprop="description" content="Description" />
        <meta property="og:published_time" content="2017-09-01" />
        <meta name="article:publisher" content="The Newspaper" />
        <meta property="image" content="https://example.org/example.jpg" />
    </head>
    <body>
        <p class="entry-categories">
        <a href="https://example.org/category/cat1/">Cat1</a>,
        <a href="https://example.org/category/cat2/">Cat2</a>
        </p>
        <p>
        <a href="https://creativecommons.org/licenses/by-sa/4.0/" rel="license"
            >CC BY-SA</a
        >
        </p>
    </body>
    </html>
    "#;

// Adaptation: upstream's as_dict is not ported; the same values are asserted on the fields. The
// date assertion is in test_document_as_dict_metadata_lines.
#[test]
fn test_document_as_dict() {
    // Tests that the dict serialization works and preserves data.
    let document = extract(DOCUMENT_AS_DICT_PAGE);
    assert_eq!(document.title.as_deref(), Some("Test Title"));
    assert_eq!(document.author.as_deref(), Some("Jenny Smith"));
    assert_eq!(document.url.as_deref(), Some("https://example.org"));
    assert_eq!(document.description.as_deref(), Some("Description"));
    assert_eq!(document.sitename.as_deref(), Some("The Newspaper"));
    assert_eq!(document.categories, Some(owned(&["Cat1", "Cat2"])));
    assert_eq!(document.license.as_deref(), Some("CC BY-SA 4.0"));
    assert_eq!(
        document.image.as_deref(),
        Some("https://example.org/example.jpg")
    );
}

#[test]
fn test_document_as_dict_metadata_lines() {
    assert_eq!(
        extract(DOCUMENT_AS_DICT_PAGE).date.as_deref(),
        Some("2017-09-01")
    );
}

#[test]
fn test_block_boundaries_not_fused() {
    // block children must not fuse on a minified page (GH #896); inline children must stay joined
    let title =
        extract("<html><body><h1><div>Kicker</div><div>Main headline</div></h1></body></html>");
    assert_eq!(title.title.as_deref(), Some("Kicker Main headline"));

    let cats = extract(
        r#"<html><body><h1>T</h1><p class="entry-categories"><a href="/category/local"><div>Local</div><div>News</div></a></p></body></html>"#,
    );
    // oracle: scripts/oracle.sh 'bare_extraction(html, with_metadata=True).categories' -> ['Local News']
    assert_eq!(cats.categories, Some(vec!["Local News".to_string()]));

    let lic = extract(
        r#"<html><body><h1>T</h1><footer><a rel="license" href="/legal"><div>Content</div><div>under our terms</div></a></footer></body></html>"#,
    );
    assert_eq!(lic.license.as_deref(), Some("Content under our terms"));

    let inline = extract("<html><body><h1>Hyper<span>link</span>ed</h1></body></html>");
    assert_eq!(inline.title.as_deref(), Some("Hyperlinked"));
}

#[test]
fn test_tei_publisher_from_hostname() {
    // No duplicated hostname in the TEI publisher when the sitename comes from the URL.
    let tei = |page: &str, url: &str| {
        trafilatura_rust::Options::new()
            .format(trafilatura_rust::Format::XmlTei)
            .with_metadata(true)
            .build()
            .extract(
                &trafilatura_rust::Input::text(page).url(url),
                &Call::default(),
            )
            .unwrap()
    };
    let page = format!(
        "<html><body><article><p>{}</p></article></body></html>",
        "Some article text here. ".repeat(30)
    );
    let result = tei(&page, "https://example.org/page");
    assert!(
        result.contains("<publisher>example.org</publisher>"),
        "{result}"
    );
    let page = page.replacen(
        "<html>",
        "<html><head><meta property=\"og:site_name\" content=\"Example.org\"/></head>",
        1,
    );
    let result = tei(&page, "https://www.example.org/page");
    assert!(
        result.contains("<publisher>example.org</publisher>"),
        "{result}"
    );
}
