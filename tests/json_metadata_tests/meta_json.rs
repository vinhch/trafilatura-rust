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
    // The suffix is upstream's parameter: markup after the object needs stripping first.
    let payload = "{\"@context\": \"https://schema.org\", \"@graph\": [{\"@type\": \"Organization\", \"name\": \"Acme Corp\"}, {\"@type\": \"Article\", \"headline\": \"Graph based headline\", \"description\": \"Body text with a stray control char\x01 inside it.\"}]}";
    for suffix in ["", "<br>"] {
        let doc = format!(
            "<html><head><script type=\"application/ld+json\">{payload}{suffix}</script></head><body></body></html>"
        );
        let (tree, root) = parse_html(&doc);
        let mut metadata = blank_document();
        extract_meta_json(&tree, root, &mut metadata, None, &Call::default()).unwrap();
        assert_eq!(metadata.pagetype.as_deref(), Some("article"), "{suffix}");
        assert_eq!(
            metadata.title.as_deref(),
            Some("Graph based headline"),
            "{suffix}"
        );
        assert_eq!(metadata.sitename.as_deref(), Some("Acme Corp"), "{suffix}");
    }
}

/// `text` with each `@u` read as a backslash and `u`: the JSON escape a test writes without typing it.
fn esc(text: &str) -> String {
    text.replace("@u", "\\u")
}

#[test]
fn test_extract_meta_json_escaped_characters() {
    // An escaped quote must not end the string and escaped angle brackets must not form a tag spanning fields.
    let rows = [
        // escapes are decoded by the parser, not in the raw text
        (
            r#""headline": "A @u0022quoted@u0022 title""#,
            (Some("A \"quoted\" title"), None),
        ),
        // also with a raw line break in the string
        (
            "\"headline\": \"A @u0022quoted@u0022\ntitle\"",
            (Some("A \"quoted\" title"), None),
        ),
        (
            r#""headline": "Why 3 @u003c 5", "publisher": {"@type": "Organization", "name": "<b>Acme</b> @u003e News"}"#,
            (Some("Why 3 < 5"), Some("Acme > News")),
        ),
        // entities are decoded after the markup is stripped
        (
            r#""headline": "Using Vec&lt;T&gt; in Rust""#,
            (Some("Using Vec<T> in Rust"), None),
        ),
        (
            r#""headline": "3 &lt; 5 and 7 &gt; 2""#,
            (Some("3 < 5 and 7 > 2"), None),
        ),
    ];
    for (fields, (title, sitename)) in rows {
        let payload = esc(&format!(
            r#"{{"@context": "https://schema.org", "@type": "NewsArticle", {fields}}}"#
        ));
        let metadata = meta_json(&ld_page(&[&payload]));
        assert_eq!(metadata.title.as_deref(), title, "{fields}");
        if sitename.is_some() {
            assert_eq!(metadata.sitename.as_deref(), sitename, "{fields}");
        }
    }
}

#[test]
fn test_extract_meta_json_entities_and_surrogates() {
    // Parsed JSON-LD strings contain no backslash, entities and lone surrogates must be removed anyway.
    // Adaptation: a Rust string cannot hold a surrogate, so the upstream check that the JSON output
    // encodes as UTF-8 has nothing to assert; the `"categories"` entry of the output is checked.
    // oracle: build_json_output(extract_meta_json(html.fromstring(page), Document())) holds
    // `"categories": "Food & Drink"` and `"categories": "Food"` for the two rows
    for (section, expected) in [("Food &amp; Drink", "Food & Drink"), ("Food@ud800", "Food")] {
        let payload = esc(&format!(
            r#"{{"@context": "https://schema.org", "@type": "NewsArticle", "articleSection": "{section}"}}"#
        ));
        let mut metadata = meta_json(&ld_page(&[&payload]));
        assert_eq!(metadata.categories, Some(owned(&[expected])), "{section}");
        let output = build_json_output(&mut metadata, true, None, &Call::default()).unwrap();
        assert!(
            output.contains(&format!(r#""categories": "{expected}""#)),
            "{section}: {output}"
        );
    }
}

#[test]
fn json_lone_surrogates_are_removed_after_the_markup() {
    // oracle: extract_meta_json(html.fromstring(page), Document()) on a page with the script
    // `{"@context": "https://schema.org", "@type": "NewsArticle", "headline": <headline>,
    // "articleSection": <section>}`, a backslash built with chr(92), prints the title and categories
    // in the last column: the surrogate is still in the string when the comment is stripped, so it
    // does not close the comment early, and a literal U+FFFF stays
    let rows = [
        ("<!--x-@ud800->y-->z", "A@uffffB", "z", "A\u{ffff}B"),
        ("Food@ud800", "@uffff@ud800", "Food", "\u{ffff}"),
    ];
    for (headline, section, title, category) in rows {
        let payload = esc(&format!(
            r#"{{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "{headline}", "articleSection": "{section}"}}"#
        ));
        let metadata = meta_json(&ld_page(&[&payload]));
        assert_eq!(metadata.title.as_deref(), Some(title), "{headline}");
        assert_eq!(metadata.categories, Some(owned(&[category])), "{section}");
    }
}

#[test]
fn test_extract_json_multiple_blocks() {
    // regression: a flat JSON-LD object must not short-circuit the loop and drop later @graph blocks.
    let schema = json_of(
        r#"[{"@context": "https://schema.org", "@type": "WebPage", "name": "Flat object"}, {"@context": "https://schema.org", "@graph": [{"@type": "Article", "headline": "Graph Headline"}]}]"#,
    );
    let mut metadata = blank_document();
    let mut authors = AuthorList::seeded_trusted(metadata.author.as_deref());
    extract_json(
        &schema,
        schema.root(),
        &mut metadata,
        &mut authors,
        None,
        &Call::default(),
    )
    .unwrap();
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
    let mut authors = AuthorList::seeded_trusted(metadata.author.as_deref());
    extract_json(
        &schema,
        schema.root(),
        &mut metadata,
        &mut authors,
        None,
        &Call::default(),
    )
    .unwrap();
    assert_eq!(metadata.title.as_deref(), Some("Some Headline"));
    assert_eq!(metadata.author, None);
}

#[test]
fn test_extract_json_parse_error() {
    // Crude-regex fallback for malformed JSON-LD extracts each field; comma-publisher is rejected.
    let blob = r#"{"@type":"Article","author":{"name":"Jane Doe"},"publisher":{"@type":"Organization","name":"Example Publisher"},"articleSection":"World News","headline":"Big Story",} BROKEN"#;
    let mut m = blank_document();
    let mut authors = AuthorList::seeded_trusted(m.author.as_deref());
    extract_json_parse_error(blob, &mut m, &mut authors, &Call::default()).unwrap();
    assert_eq!(m.author.as_deref(), Some("Jane Doe"));
    assert_eq!(m.pagetype.as_deref(), Some("article"));
    assert_eq!(m.sitename.as_deref(), Some("Example Publisher"));
    assert_eq!(m.categories, Some(owned(&["World News"])));
    assert_eq!(m.title.as_deref(), Some("Big Story"));

    let mut m = blank_document();
    let mut authors = AuthorList::seeded_trusted(m.author.as_deref());
    extract_json_parse_error(
        r#"{"publisher":{"name":"Acme, Inc"}} X"#,
        &mut m,
        &mut authors,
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
    let mut authors = AuthorList::seeded_trusted(metadata.author.as_deref());
    process_parent(
        &json,
        &parent,
        &mut metadata,
        &mut authors,
        None,
        &Call::default(),
    )
    .unwrap();
    assert_eq!(
        metadata.sitename.as_deref(),
        Some("A Long Established Site Name")
    );
}

#[test]
fn json_context_depth_cut_on_the_public_path() {
    // oracle: extract(page, output_format="json", with_metadata=True, fast=True), called at the top of
    // the module, on a page of two scripts: the first `{"@context": <value>, "@type": "NewsArticle",
    // "headline": "B"}`, the second a schema.org article with the headline "A". The title shows
    // whether the first script raised (A: no, none: yes). A row is the shape of the context levels,
    // the leaf, the deepest nesting that does not raise and the first that does. `normalize_json_values`
    // runs before the context walk, so a string leaf is cut earlier than the walk alone cuts it.
    let second = r#"{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "A"}"#;
    let rows = [
        ("[", "1", "]", 496, 497),
        ("[", r#""x""#, "]", 496, 497),
        (r#"{"@vocab": "#, "1", "}", 992, 993),
        (r#"{"@vocab": "#, r#""x""#, "}", 990, 991),
    ];
    for (open, leaf, close, deepest, first_raising) in rows {
        for (depth, raises) in [(deepest, false), (first_raising, true)] {
            let first = format!(
                r#"{{"@context": {}{leaf}{}, "@type": "NewsArticle", "headline": "B"}}"#,
                open.repeat(depth),
                close.repeat(depth)
            );
            let metadata = extract(&ld_page(&[&first, second]));
            let title = if raises { None } else { Some("A") };
            assert_eq!(metadata.title.as_deref(), title, "{open} {leaf} at {depth}");
        }
    }
}

/// A JSON-LD article whose one author is `name`.
fn article_by(name: &str) -> String {
    format!(
        r#"{{"@context":"https://schema.org","@type":"Article","author":{{"@type":"Person","name":"{name}"}}}}"#
    )
}

/// `extract_meta_json` on a page of `payloads`: the result, printed, and the author. `preset` is the
/// author the document holds before the call.
fn authors_of_scripts(preset: Option<&str>, payloads: &[&str]) -> (String, Option<String>) {
    let (tree, root) = parse_html(&ld_page(payloads));
    let mut metadata = blank_document();
    metadata.author = preset.map(str::to_owned);
    let result = extract_meta_json(&tree, root, &mut metadata, None, &Call::default());
    (format!("{result:?}"), metadata.author)
}

/// `payloads` run without an error and leave `expected` as the author.
fn assert_script_authors(preset: Option<&str>, payloads: &[&str], expected: &str) {
    let (result, author) = authors_of_scripts(preset, payloads);
    assert_eq!(result, "Ok(())");
    assert_eq!(author.as_deref(), Some(expected));
}

#[test]
fn authors_accumulate_across_scripts() {
    let jane = article_by("Jane Doe");
    assert_script_authors(
        None,
        &[&jane, &article_by("John Roe"), &jane],
        "Jane Doe; John Roe",
    );
}

#[test]
fn broken_script_replaces_authors_for_later_scripts() {
    assert_script_authors(
        None,
        &[
            &article_by("Jane Doe"),
            r#"{"author":{"name":"Max Moe"},broken"#,
            &article_by("Ann Lee"),
        ],
        "Max Moe; Ann Lee",
    );
}

#[test]
fn broken_script_without_names_keeps_authors() {
    assert_script_authors(
        None,
        &[&article_by("Jane Doe"), "{broken", &article_by("Ann Lee")],
        "Jane Doe; Ann Lee",
    );
}

#[test]
fn raised_script_keeps_earlier_authors() {
    let too_long = article_by(&format!("&#{};", "9".repeat(4301)));
    let (result, author) = authors_of_scripts(None, &[&article_by("Jane Doe"), &too_long]);
    assert_eq!(result, "Err(Raised)");
    assert_eq!(author.as_deref(), Some("Jane Doe"));
}

#[test]
fn broken_script_raises_after_replacing_authors() {
    // the first `normalize_json` only undoubles the reference; the one of the page type raises on it
    let broken_type = format!(
        r#"{{"author":{{"name":"Max Moe"}},"@type":"\x&amp;#{};",broken"#,
        "9".repeat(4301)
    );
    let (result, author) = authors_of_scripts(None, &[&article_by("Jane Doe"), &broken_type]);
    assert_eq!(result, "Err(Raised)");
    assert_eq!(author.as_deref(), Some("Max Moe"));
}

#[test]
fn meta_author_seeds_the_script_list() {
    assert_script_authors(
        Some("Meta Name"),
        &[&article_by("Jane Doe")],
        "Meta Name; Jane Doe",
    );
}
