use super::common::owned;
use super::*;
use trafilatura_rust::__internals::{JSON_MINIFY, extract_json_parse_error};

#[test]
fn test_json_minify() {
    // regression #854: an escaped backslash must not strip whitespace from adjacent JSON-LD fields.
    // Adaptation: JSON_MINIFY is a LazyLock of an optional regex, so the test unwraps it.
    let minified = JSON_MINIFY
        .as_ref()
        .expect("JSON_MINIFY compiles")
        .replace_all(
            r#"{"author": "Curtis Heyen", "keywords": ["fatal stabbing\\", "homicide"]}"#,
            "$1",
        );
    assert!(minified.contains(r#""Curtis Heyen""#));
}

#[test]
fn test_extract_meta_json_control_char() {
    // regression: a non-whitespace control character (not neutralized by normalize_json's trim,
    // unlike \n, \r and \t) must not make the JSON-LD parse fail and fall back to the crude regex
    // extractor, which cannot see past the first (non-article) @graph node.
    let payload = "{\"@context\": \"https://schema.org\", \"@graph\": [{\"@type\": \"Organization\", \"name\": \"Acme Corp\"}, {\"@type\": \"Article\", \"headline\": \"Graph based headline\", \"description\": \"Body text with a stray control char\x01 inside it.\"}]}";
    let doc = format!(
        "<html><head><script type=\"application/ld+json\">{payload}</script></head><body></body></html>"
    );
    let (tree, root) = parse_html(&doc);
    let mut metadata = blank_document();
    extract_meta_json(&tree, root, &mut metadata, &Call::default()).unwrap();
    assert_eq!(metadata.pagetype.as_deref(), Some("article"));
    assert_eq!(metadata.title.as_deref(), Some("Graph based headline"));
}

#[test]
fn test_extract_json_multiple_blocks() {
    // regression: a flat JSON-LD object must not short-circuit the loop and drop later @graph blocks.
    let schema = json_of(
        r#"[{"@context": "https://schema.org", "@type": "WebPage", "name": "Flat object"}, {"@context": "https://schema.org", "@graph": [{"@type": "Article", "headline": "Graph Headline"}]}]"#,
    );
    let mut metadata = blank_document();
    extract_json(&schema, schema.root(), &mut metadata, &Call::default()).unwrap();
    assert_eq!(metadata.title.as_deref(), Some("Graph Headline"));
}

#[test]
fn test_extract_json_null_author() {
    // regression: "author": null must not raise -- process_parent's author loop expects an
    // iterable, not None.
    let schema = json_of(
        r#"{"@context": "https://schema.org", "@type": "Article", "headline": "Some Headline", "author": null}"#,
    );
    let mut metadata = blank_document();
    extract_json(&schema, schema.root(), &mut metadata, &Call::default()).unwrap();
    assert_eq!(metadata.title.as_deref(), Some("Some Headline"));
    assert_eq!(metadata.author, None);
}

#[test]
fn test_extract_json_parse_error() {
    // Crude-regex fallback for malformed JSON-LD extracts each field; comma-publisher is rejected.
    let blob = r#"{"@type":"Article","author":{"name":"Jane Doe"},"publisher":{"@type":"Organization","name":"Example Publisher"},"articleSection":"World News","headline":"Big Story",} BROKEN"#;
    let mut m = blank_document();
    extract_json_parse_error(blob, &mut m, &Call::default()).unwrap();
    assert_eq!(m.author.as_deref(), Some("Jane Doe"));
    assert_eq!(m.pagetype.as_deref(), Some("article"));
    assert_eq!(m.sitename.as_deref(), Some("Example Publisher"));
    assert_eq!(m.categories, Some(owned(&["World News"])));
    assert_eq!(m.title.as_deref(), Some("Big Story"));

    let mut m = blank_document();
    extract_json_parse_error(
        r#"{"publisher":{"name":"Acme, Inc"}} X"#,
        &mut m,
        &Call::default(),
    )
    .unwrap();
    assert_eq!(m.sitename, None);
}

#[test]
fn test_process_parent_keeps_good_sitename() {
    // regression: a bare publisher dict must not clobber an already-plausible sitename.
    let mut metadata = blank_document();
    metadata.sitename = Some("A Long Established Site Name".to_owned());
    let json = json_of(r#"[{"publisher": {"@type": "Organization", "name": "Pub"}}]"#);
    let parent: Vec<_> = json.items(json.root()).collect();
    process_parent(&json, &parent, &mut metadata, &Call::default()).unwrap();
    assert_eq!(
        metadata.sitename.as_deref(),
        Some("A Long Established Site Name")
    );
}
