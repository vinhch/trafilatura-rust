//! size: one behavior suite of the JSON-LD functions; its tests share the run and field helpers.

use super::author::{
    AUTHOR_EMOJI_REMOVE, AUTHOR_PREFIX, AUTHOR_REMOVE_NICKNAME, AUTHOR_REMOVE_NUMBERS,
    AUTHOR_REMOVE_PREPOSITION, AUTHOR_REMOVE_SPECIAL, AUTHOR_REPLACE_JOIN, AUTHOR_SPLIT,
    AUTHOR_TWITTER, author_name, joined_names,
};
use super::cases::{JSON_CASES, NORMALIZE_AUTHORS_CASES, NORMALIZE_JSON_CASES, PARSE_ERROR_CASES};
use super::*;
use crate::cancel::{CancelToken, CheckTrip};
use crate::error::InputLimit;
use crate::pyjson::{MAX_JSON_VALUES, dense, dumps_str};
use crate::test_rng::Xorshift;
use crate::utils::HTML_STRIP_TAGS;

fn fields(document: &Document) -> [Option<&str>; 4] {
    [
        document.title.as_deref(),
        document.author.as_deref(),
        document.sitename.as_deref(),
        document.pagetype.as_deref(),
    ]
}

fn category_list(document: &Document) -> Option<Vec<&str>> {
    document
        .categories
        .as_ref()
        .map(|list| list.iter().map(String::as_str).collect())
}

/// `json.loads(text, strict=False)` then `extract_json` on a new document.
fn run(text: &str, call: &Call<'_>) -> (Document, Result<(), JsonFailure>) {
    let mut document = Document::new();
    let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
    let result = match try_loads(text, false, &Call::default()).unwrap() {
        Ok(json) => extract_json(&json, json.root(), &mut document, &mut authors, None, call),
        Err(Invalid::Raised) => Err(JsonFailure::Raised),
        Err(Invalid::Decode) => panic!("not JSON: {text}"),
    };
    (document, result)
}

fn article_text(author: &str) -> String {
    format!(
        r#"{{"@context":"https://schema.org","@type":"Article","author":{}}}"#,
        dumps_str(author)
    )
}

#[test]
fn patterns_compile() {
    for pattern in [
        &JSON_AUTHOR_1,
        &JSON_AUTHOR_2,
        &JSON_AUTHOR_REMOVE,
        &JSON_PUBLISHER,
        &JSON_TYPE,
        &JSON_CATEGORY,
        &JSON_STRING,
        &JSON_SCHEMA_ORG,
        &JSON_UNICODE_REPLACE,
        &JSON_NAME,
        &JSON_HEADLINE,
        &AUTHOR_PREFIX,
        &AUTHOR_REMOVE_NUMBERS,
        &AUTHOR_TWITTER,
        &AUTHOR_REPLACE_JOIN,
        &AUTHOR_REMOVE_NICKNAME,
        &AUTHOR_REMOVE_SPECIAL,
        &AUTHOR_REMOVE_PREPOSITION,
        &AUTHOR_SPLIT,
        &AUTHOR_EMOJI_REMOVE,
        &HTML_STRIP_TAGS,
    ] {
        assert!(pattern.is_some());
    }
}

#[test]
fn json_cases_match_python() {
    let call = Call::default();
    for case in JSON_CASES {
        let (document, result) = run(case.text, &call);
        let raised = matches!(result, Err(JsonFailure::Raised));
        assert!(result.is_ok() || raised, "stopped: {}", case.text);
        assert_eq!(raised, case.raised, "raised: {}", case.text);
        let expected = [case.title, case.author, case.sitename, case.pagetype];
        assert_eq!(
            fields(&document),
            expected,
            "title, author, sitename, pagetype (d19 {}): {}",
            case.d19,
            case.text
        );
        assert_eq!(
            category_list(&document),
            case.categories.map(<[&str]>::to_vec),
            "categories (d19 {}): {}",
            case.d19,
            case.text
        );
    }
}

#[test]
fn blocks_and_parts_that_are_no_object_are_skipped() {
    // oracle: extract_json(json.loads(text), Document()) gives author "Jane Doe", no exception
    let text = r#"[1, null, "x", {"@context": "https://schema.org", "@graph": [2, [], {"@type": "Person", "name": "Jane Doe"}]}]"#;
    let (document, result) = run(text, &Call::default());
    assert_eq!(result, Ok(()));
    assert_eq!(document.author.as_deref(), Some("Jane Doe"));
}

#[test]
fn first_type_that_is_no_string_names_no_schema_type() {
    // oracle: extract_json(json.loads(text), Document()) gives no pagetype and no exception for each
    // type; the author is "Jane Doe" only where a later type is recognized
    let rows = [
        (r#"[5, "Person"]"#, Some("Jane Doe")),
        (r#"[{"a": 1}]"#, None),
        (r#"[["Person"]]"#, None),
        ("5", None),
    ];
    for (type_value, author) in rows {
        let text = format!(
            r#"{{"@context": "https://schema.org", "@type": {type_value}, "name": "Jane Doe"}}"#
        );
        let (document, result) = run(&text, &Call::default());
        assert_eq!(result, Ok(()), "{type_value}");
        assert_eq!(document.author.as_deref(), author, "{type_value}");
        assert_eq!(document.pagetype, None, "{type_value}");
    }
}

#[test]
fn json_keywords_match_python() {
    // oracle: scripts/oracle.sh, extract_json(json.loads(text), Document()).tags for each row
    let words = |count: usize| -> Vec<String> { (0..count).map(|i| format!("w{i}")).collect() };
    let quoted = |items: &[String]| {
        let items: Vec<String> = items.iter().map(|item| format!("\"{item}\"")).collect();
        format!("[{}]", items.join(","))
    };
    let mut with_urls = words(49);
    with_urls.extend(["https://a.b".to_owned(), "http://c.d".to_owned()]);
    let rows: [(String, &str, Option<Vec<String>>); 13] = [
        (
            r#""a, b ,,https://x/y, http://z""#.into(),
            "Article",
            Some(words_of(&["a", "b"])),
        ),
        (
            r#"["a", 1, null, " b ", "", "https://x", {"k": "v"}, ["n"]]"#.into(),
            "Article",
            Some(words_of(&["a", "b"])),
        ),
        (r#"{"x": "y"}"#.into(), "Article", Some(Vec::new())),
        ("5".into(), "Article", Some(Vec::new())),
        ("null".into(), "Article", Some(Vec::new())),
        (r#""""#.into(), "Article", Some(Vec::new())),
        // the limit is 50 keywords: 50 stay, 51 give none, URLs do not count
        (
            format!("\"{}\"", words(50).join(", ")),
            "Article",
            Some(words(50)),
        ),
        (
            format!("\"{}\"", words(51).join(", ")),
            "Article",
            Some(Vec::new()),
        ),
        (quoted(&with_urls), "Article", Some(words(49))),
        (quoted(&words(51)), "Article", Some(Vec::new())),
        // only an article lists keywords
        (r#""a,b""#.into(), "Person", None),
        (r#""a,b""#.into(), "WebPage", None),
        // a URL is told by its lowercase scheme
        (
            r#""ftp://x, HTTP://y, a""#.into(),
            "Article",
            Some(words_of(&["ftp://x", "HTTP://y", "a"])),
        ),
    ];
    for (keywords, kind, expected) in rows {
        let text = format!(
            r#"{{"@context": "https://schema.org", "@type": "{kind}", "keywords": {keywords}}}"#
        );
        let (document, result) = run(&text, &Call::default());
        assert_eq!(result, Ok(()), "{text}");
        assert_eq!(document.tags, expected, "{text}");
    }
}

fn words_of(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}

#[test]
fn parse_error_cases_match_python() {
    let call = Call::default();
    for (text, expected) in PARSE_ERROR_CASES {
        let mut document = Document::new();
        let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
        extract_json_parse_error(text, &mut document, &mut authors, &call).unwrap();
        let [title, author, sitename, pagetype] = fields(&document);
        let actual = (author, pagetype, sitename, title);
        let wanted = (
            expected.author,
            expected.pagetype,
            expected.sitename,
            expected.title,
        );
        assert_eq!(actual, wanted, "{text}");
        assert_eq!(
            category_list(&document),
            expected.categories.map(<[&str]>::to_vec),
            "categories: {text}"
        );
    }
}

#[test]
fn normalize_authors_matches_python() {
    let call = Call::default();
    for (current, text, expected) in NORMALIZE_AUTHORS_CASES {
        let actual = normalize_authors(*current, text, &call).unwrap();
        assert_eq!(actual.as_deref(), *expected, "{current:?} + {text:?}");
    }
}

#[test]
fn normalize_authors_stops_on_a_cancelled_call() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    // The name is dropped as empty, so the fullest-form filter has nothing to check; only the
    // check per name can stop the call.
    assert_eq!(
        normalize_authors(None, "123", &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn normalize_json_matches_python() {
    for (text, expected) in NORMALIZE_JSON_CASES {
        assert_eq!(normalize_json(text).unwrap(), *expected, "{text:?}");
    }
}

#[test]
fn deep_author_string_raises() {
    let deep = format!("{}{}", "[".repeat(10_000), "]".repeat(10_000));
    let (document, result) = run(&article_text(&deep), &Call::default());
    assert_eq!(result, Err(JsonFailure::Raised));
    assert_eq!(document.author, None);
}

#[test]
fn long_integer_author_string_raises() {
    let author = format!("[{}]", "1".repeat(5000));
    let (document, result) = run(&article_text(&author), &Call::default());
    assert_eq!(result, Err(JsonFailure::Raised));
    assert_eq!(document.author, None);
}

#[test]
fn overlong_charref_in_json_is_raised() {
    let author = format!("&#{};", "9".repeat(5000));
    let (_, result) = run(&article_text(&author), &Call::default());
    assert_eq!(result, Err(JsonFailure::Raised));
}

#[test]
fn unescape_error_is_raised_and_other_errors_stop() {
    assert_eq!(
        JsonFailure::from(ExtractError::Rejected(Rejection::InvalidValue)),
        JsonFailure::Raised
    );
    for error in [
        ExtractError::Cancelled,
        ExtractError::DeadlineExceeded,
        ExtractError::Rejected(Rejection::InputTooLarge(InputLimit::JsonSize)),
    ] {
        assert_eq!(JsonFailure::from(error.clone()), JsonFailure::Stop(error));
    }
}

#[test]
fn cancelled_call_stops() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let (document, result) = run(&article_text("Jane Doe"), &call);
    assert_eq!(result, Err(JsonFailure::Stop(ExtractError::Cancelled)));
    assert_eq!(document.author, None);
}

#[test]
fn many_authors_stop_on_cancel() {
    let authors: Vec<String> = (0..20_000)
        .map(|n| format!(r#"{{"name":"Author Number{n}x"}}"#))
        .collect();
    let text = format!(
        r#"{{"@context":"https://schema.org","@type":"Article","author":[{}]}}"#,
        authors.join(",")
    );
    let token = CancelToken::new();
    let json = try_loads(&text, false, &Call::default()).unwrap().unwrap();
    token.cancel();
    let call = Call::default().cancel(&token);
    let mut document = Document::new();
    let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
    let result = extract_json(&json, json.root(), &mut document, &mut authors, None, &call);
    assert_eq!(result, Err(JsonFailure::Stop(ExtractError::Cancelled)));
    assert_eq!(document.author, None);
}

#[test]
fn fullest_form_filter_checks_the_call() {
    // check 1 is the loop over the new names, check 2 the first tick of the fullest-form filter
    let trip = CheckTrip::at(2);
    let call = Call::default().trip(&trip);
    let current = "Author Number1x; Author Number2x";
    assert_eq!(
        normalize_authors(Some(current), "123", &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn author_regexes_stop_on_cancel() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let text = r#"{"author":{"name":"Jane Doe"}}"#;
    let mut document = Document::new();
    let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
    assert_eq!(
        extract_json_parse_error(text, &mut document, &mut authors, &call),
        Err(ExtractError::Cancelled)
    );
    let regex = JSON_AUTHOR_1.as_ref().unwrap();
    assert_eq!(
        extract_json_author(text, regex, &call),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn flat_list_is_processed_once() {
    // extract_json ticks at visited 0 in its block loop, its reference loop and its image loop, and
    // process_parent in its part loop, once per call each, so a list of two objects checks four fewer
    // times than the two objects alone. Each object's author checks add the same on both sides: with
    // names, the second object sees the first one's author and still runs the fullest-form filter
    // once. Measured: 14 against 9 + 9.
    let article = |headline: &str| {
        format!(
            r#"{{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "{headline}", "author": {{"name": "Jane Doe"}}}}"#
        )
    };
    let checks = |text: &str| {
        let trip = CheckTrip::counting();
        let json = try_loads(text, false, &Call::default()).unwrap().unwrap();
        let mut document = Document::new();
        let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
        extract_json(
            &json,
            json.root(),
            &mut document,
            &mut authors,
            None,
            &Call::default().trip(&trip),
        )
        .unwrap();
        trip.checks()
    };
    let (a, b) = (article("A"), article("B"));
    assert_eq!(
        checks(&format!("[{a}, {b}]")),
        checks(&format!("[{a}]")) + checks(&format!("[{b}]")) - 4
    );
}

#[test]
fn list_loops_stop_on_cancel() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let json = try_loads(
        r#"{"section":["A","B"],"names":["A","B"],"author":{"@type":["x","y"]}}"#,
        false,
        &Call::default(),
    )
    .unwrap()
    .unwrap();
    let get = |key: &str| json.get(json.root(), key).unwrap();
    assert_eq!(
        categories_of(&json, get("section"), &call),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        joined_names(&json, get("names"), &call),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        author_name(&json, get("author"), &call),
        Err(ExtractError::Cancelled)
    );
}

// oracle: none; D-33 caps the values of one parse, which Python does not
#[test]
fn json_metadata_author_over_cap_follows_raised_arm() {
    // the author string is parsed as JSON of its own, like a deep document or a long integer there:
    // the object, its name string and `dense(values - 2)`, `values` in all
    let author = |values: usize| {
        article_text(&format!(
            r#"{{"name": "Jane Doe", "x": {}}}"#,
            dense(values - 2)
        ))
    };
    let (document, result) = run(&author(MAX_JSON_VALUES + 1), &Call::default());
    assert_eq!(result, Err(JsonFailure::Raised));
    assert_eq!(document.author, None);

    let (document, result) = run(&author(MAX_JSON_VALUES), &Call::default());
    assert_eq!(result, Ok(()));
    assert_eq!(document.author.as_deref(), Some("Jane Doe"));
}

/// `normalize_authors(None, text)` against what Python gives for each pair.
fn assert_normalized(cases: &[(&str, &str)]) {
    let call = Call::default();
    for (text, expected) in cases {
        let actual = normalize_authors(None, text, &call).unwrap();
        assert_eq!(actual.as_deref(), Some(*expected), "{text:?}");
    }
}

// The next four tests pin each translated pattern of the author normalizer at the edge of the Python
// class it stands for: a combining mark is no word character, a non-ASCII digit is a digit and `_` is
// a word character.
// oracle: ascii(normalize_authors(None, text)) for each text of the four tables; each expected value
// is its printed result

#[test]
fn author_numbers_follow_the_python_classes() {
    // AUTHOR_REMOVE_NUMBERS: `\b` before a digit, `\d` of any script, `_` joined to the digit
    assert_normalized(&[
        ("Joe\u{301}1x", "Joe\u{301}"),
        ("Joe\u{301}1x y", "Joe\u{301}"),
        ("Jane \u{663}\u{664}x", "Jane"),
        ("Jane\u{663} x", "Jane"),
        ("Jane\u{663}x", "Jane\u{663}x"),
        ("Jane_1x", "Jane"),
    ]);
}

#[test]
fn author_emails_follow_the_python_classes() {
    // AUTHOR_EMAIL: `\b` at both ends, `_` in the local part and as a following word character
    assert_normalized(&[
        ("_@example.com Jane Doe", "Jane Doe"),
        ("Jane Doe _@example.com", "Jane Doe"),
        ("Jane Doe john@example.com_", "Jane Doe john com"),
        ("Jane Doe john@example.com\u{301}", "Jane Doe"),
        ("Jane Doe john@example.com\u{e9}", "Jane Doe john com\u{e9}"),
        ("Jane Doe -john@example.com", "Jane Doe"),
        ("Jane Doe a@b.cc.dd1", "Jane Doe dd1"),
    ]);
}

#[test]
fn author_datelines_follow_the_python_classes() {
    // AUTHOR_DATELINE: `[A-ZÀ-Þ]` holds U+00D7 and U+00DE only, `\s` is any Unicode space, `in` is case-sensitive
    assert_normalized(&[
        ("Jane Doe in \u{d7}ville, Fiji", "Jane Doe"),
        ("Jane Doe in \u{de}ville, Fiji", "Jane Doe"),
        ("Jane Doe in \u{e9}cole, Fiji", "Jane Doe; Fiji"),
        ("Jane Doe in \u{df}ville, Fiji", "Jane Doe; Fiji"),
        ("Jane Doe in nadi, Fiji", "Jane Doe; Fiji"),
        ("Jane Doe In Nadi, Fiji", "Jane Doe; Fiji"),
        ("Jane Doe\u{a0}in\u{2003}Nadi, Fiji", "Jane Doe"),
        ("Jane Doe in Nadi\n", "Jane Doe"),
        ("Jane Doe in Nadi\n, Fiji", "Jane Doe; Fiji"),
        ("Jane Doe in Nadi  \n", "Jane Doe"),
        ("Jane Doe in Nadi   and John Roe", "Jane Doe; John Roe"),
    ]);
}

#[test]
fn author_prefixes_follow_the_python_classes() {
    // AUTHOR_PREFIX: `[\wäöüß]` holds no combining mark and holds a digit of any script; four words at most
    assert_normalized(&[
        ("Cafe\u{301} by Jane Doe", "Cafe\u{301} by Jane Doe"),
        ("Caf\u{e9} by Jane Doe", "Jane Doe"),
        ("\u{663} by Jane Doe", "Jane Doe"),
        ("a b c d by Jane Doe", "Jane Doe"),
        ("a b c d e by Jane Doe", "A B C D E By Jane Doe"),
        // the `(?:ed|t)` group takes dotless i and dotted I
        // oracle: scripts/oracle.sh 'from trafilatura.json_metadata import normalize_authors; print(ascii(normalize_authors(None, text)))'
        ("\u{131}t von John Smith", "John Smith"),
        ("\u{130}t von John Smith", "John Smith"),
    ]);
}

/// A `@context` of nested lists (`L`) and `@vocab` objects (`V`), outermost first, around `leaf`.
fn nested_context(shape: &str, leaf: &str) -> String {
    let open: String = shape
        .chars()
        .map(|kind| if kind == 'L' { "[" } else { r#"{"@vocab": "# })
        .collect();
    let close: String = shape
        .chars()
        .rev()
        .map(|kind| if kind == 'L' { "]" } else { "}" })
        .collect();
    format!("{open}{leaf}{close}")
}

#[test]
fn context_walk_raises_where_python_hits_its_recursion_limit() {
    const SCHEMA: &str = r#""https://schema.org""#;
    let article = |context: &str| {
        format!(
            r#"{{"@context": {context}, "@type": "NewsArticle", "author": {{"@type": "Person", "name": "Jane Doe"}}}}"#
        )
    };
    // oracle: extract(page, output_format="json", with_metadata=True) on a page with the context in
    // a script, direct from the module (see docs/deviations.md D-10). A matching context shows
    // as the author; the others come with a second valid script, whose author shows that the first
    // one did not raise. A row is the shape, the leaf, and whether upstream raises.
    let rows = [
        ("L".repeat(496), SCHEMA, false),
        ("L".repeat(497), SCHEMA, true),
        ("L".repeat(496), "1", false),
        ("L".repeat(497), "1", true),
        ("V".repeat(992), "1", false),
        ("V".repeat(993), "1", true),
        (format!("LLL{}", "V".repeat(986)), SCHEMA, false),
        (format!("LLL{}", "V".repeat(987)), SCHEMA, true),
        (format!("L{}", "V".repeat(989)), "[]", false),
        (format!("L{}", "V".repeat(990)), "[]", true),
        (format!("L{}", "V".repeat(989)), "{}", false),
        (format!("L{}", "V".repeat(990)), "{}", true),
        (format!("L{}", "V".repeat(990)), "1", false),
        (format!("L{}", "V".repeat(991)), "1", true),
        // not observable through `extract`, where normalize_json_values cuts a string leaf 990 deep;
        // the walk charges a leaf of any kind alike, as the rows above show
        ("V".repeat(992), SCHEMA, false),
        ("V".repeat(993), SCHEMA, true),
    ];
    for (shape, leaf, raises) in rows {
        let (document, result) = run(&article(&nested_context(&shape, leaf)), &Call::default());
        let label = format!("{} levels of {shape:.4}, leaf {leaf}", shape.len());
        if raises {
            assert_eq!(result, Err(JsonFailure::Raised), "{label}");
        } else {
            assert_eq!(result, Ok(()), "{label}");
        }
        let matches = leaf == SCHEMA && !raises;
        assert_eq!(document.author.is_some(), matches, "{label}");
    }
}

#[test]
fn context_list_is_walked_in_order_and_ends_at_the_first_match() {
    // The `@context` list is read in order and the read ends at the first match: with the schema
    // string first the author is found, with the 600 nested lists first they raise before the
    // string is reached and no author is set.
    // oracle: extract(page, output_format="json", with_metadata=True) for the two orders of a
    // context list of the schema string and 600 nested lists
    let deep = nested_context(&"L".repeat(600), r#""https://schema.org""#);
    let author = |context: &str| {
        let text = format!(
            r#"{{"@context": {context}, "@type": "NewsArticle", "author": {{"@type": "Person", "name": "Jane Doe"}}}}"#
        );
        run(&text, &Call::default())
    };
    let (document, result) = author(&format!(r#"["https://schema.org", {deep}]"#));
    assert_eq!(result, Ok(()));
    assert_eq!(document.author.as_deref(), Some("Jane Doe"));
    let (document, result) = author(&format!(r#"[{deep}, "https://schema.org"]"#));
    assert_eq!(result, Err(JsonFailure::Raised));
    assert_eq!(document.author, None);
}

#[test]
fn author_nodes_follow_json_author_name() {
    // oracle: extract_json(json.loads(text), Document()).author for each article whose author is the row
    let rows: [(&str, Option<&str>); 14] = [
        (
            r#"{"@type": "person", "name": "Jane Doe"}"#,
            Some("Jane Doe"),
        ),
        (
            r#"{"@type": "PERSON", "name": "Jane Doe"}"#,
            Some("Jane Doe"),
        ),
        (
            r#"{"@type": ["x", "pErSoN"], "name": "Jane Doe"}"#,
            Some("Jane Doe"),
        ),
        (r#"{"@type": ["x", 3], "name": "Jane Doe"}"#, None),
        (r#"{"@type": null, "name": "Jane Doe"}"#, None),
        (r#"{"@type": 3, "name": "Jane Doe"}"#, None),
        (r#"{"@type": "Persona", "name": "Jane Doe"}"#, None),
        (
            r#"{"givenName": "Jane", "familyName": "Doe"}"#,
            Some("Jane Doe"),
        ),
        (r#"{"givenName": 3, "familyName": 4}"#, None),
        (r#"{"givenName": "Jane", "familyName": 4}"#, Some("Jane")),
        (
            r#"{"name": null, "givenName": "Jane", "familyName": "Doe"}"#,
            None,
        ),
        (r#"{"name": 3}"#, None),
        (r#"{"name": {"name": 3}}"#, None),
        (r#"{"name": [" ;a", 3, "b; "]}"#, Some("A; B")),
    ];
    for (author, expected) in rows {
        let text = format!(
            r#"{{"@context": "https://schema.org", "@type": "NewsArticle", "author": {author}}}"#
        );
        let (document, result) = run(&text, &Call::default());
        assert_eq!(result, Ok(()), "{author}");
        assert_eq!(document.author.as_deref(), expected, "{author}");
    }
}

#[test]
fn article_sections_keep_the_non_empty_strings() {
    // oracle: extract_json(json.loads(text), Document()) gives these categories and the title "H" for each
    let rows: [(&str, &[&str]); 7] = [
        (r#""""#, &[]),
        (r#""News""#, &["News"]),
        (r#"{"a": 1}"#, &[]),
        ("true", &[]),
        (r#"["", "x", ["y"], {"z": 1}]"#, &["x"]),
        ("[]", &[]),
        ("0", &[]),
    ];
    for (section, categories) in rows {
        let text = format!(
            r#"{{"@context": "https://schema.org", "@type": "NewsArticle", "headline": "H", "articleSection": {section}}}"#
        );
        let (document, result) = run(&text, &Call::default());
        assert_eq!(result, Ok(()), "{section}");
        assert_eq!(document.title.as_deref(), Some("H"), "{section}");
        assert_eq!(
            category_list(&document),
            Some(categories.to_vec()),
            "{section}"
        );
    }
}

#[test]
fn parse_error_type_and_category_lists() {
    // oracle: extract_json_parse_error(text, Document()) gives this pagetype and these categories; U+00A0
    // and U+2003 are `\s` of a Python str pattern
    type Row<'a> = (&'a str, Option<&'a str>, Option<&'a [&'a str]>);
    let rows: [Row<'_>; 14] = [
        (
            r#"{"@type":["Thing", "NewsArticle"],}"#,
            Some("newsarticle"),
            None,
        ),
        (r#"{"@type": ["Thing", "Unknown"],}"#, None, None),
        (r#"{"@type":"","@type":"WebSite",}"#, None, None),
        (
            "{\"@type\"\u{a0}:\u{2003}\"WebSite\",}",
            Some("website"),
            None,
        ),
        (r#"{"@type": [],}"#, None, None),
        (
            r#"{"@type": ["Thing"], "@type": "NewsArticle"}"#,
            None,
            None,
        ),
        (
            r#"{"articleSection": ["News", "Politics"],}"#,
            None,
            Some(&["News", "Politics"]),
        ),
        (r#"{"articleSection": [],}"#, None, None),
        (r#"{"articleSection": "News",}"#, None, Some(&["News"])),
        (r#"{"articleSection": "",}"#, None, None),
        (
            r#"{"articleSection": ["A &amp; B", "<b>C</b>"],}"#,
            None,
            Some(&["A &amp; B", "C"]),
        ),
        (
            "{\"articleSection\"\u{2003}:\u{a0}\"News\",}",
            None,
            Some(&["News"]),
        ),
        (r#"{"articleSection": [3, "x"],}"#, None, Some(&["x"])),
        (
            r#"{"articleSection": ["a\\"b", "c"],}"#,
            None,
            Some(&["b", "c"]),
        ),
    ];
    for (text, pagetype, categories) in rows {
        let mut document = Document::new();
        let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
        extract_json_parse_error(text, &mut document, &mut authors, &Call::default()).unwrap();
        assert_eq!(document.pagetype.as_deref(), pagetype, "{text}");
        assert_eq!(
            category_list(&document),
            categories.map(<[&str]>::to_vec),
            "{text}"
        );
    }
}

#[test]
fn article_images_follow_extract_json_image() {
    // oracle: extract_json(json.loads(text), Document()).image for a schema.org @graph of the row's nodes
    let rows: [(&str, Option<&str>); 12] = [
        (
            r#"[{"@type":"NewsArticle","image":"  https://x/a.jpg  "}]"#,
            Some("https://x/a.jpg"),
        ),
        (
            r#"[{"@type":"NewsArticle","image":["  ", "https://x/b.jpg"]}]"#,
            Some("https://x/b.jpg"),
        ),
        (
            r#"[{"@type":"NewsArticle","image":{"url":"","contentUrl":"https://x/c.jpg"}}]"#,
            Some("https://x/c.jpg"),
        ),
        (
            r#"[{"@type":"NewsArticle","image":{"url":3,"contentUrl":"https://x/d.jpg"}}]"#,
            None,
        ),
        (
            r##"[{"@type":"NewsArticle","image":{"@id":"#missing"}}]"##,
            None,
        ),
        (
            r##"[{"@type":"NewsArticle","image":{"@id":"#p","url":"https://x/f.jpg"}},{"@type":"ImageObject","@id":"#p","url":"https://x/other.jpg"}]"##,
            Some("https://x/f.jpg"),
        ),
        (
            r#"[{"@type":"Thing","image":"https://x/g.jpg"},{"@type":["Thing","newsarticle"],"image":"https://x/g2.jpg"}]"#,
            Some("https://x/g2.jpg"),
        ),
        (
            r#"[{"@type":"NewsArticle"},{"@type":"Article","image":"https://x/h.jpg"}]"#,
            Some("https://x/h.jpg"),
        ),
        (
            r##"[{"@type":"NewsArticle","image":{"@id":"#p"}},{"@id":"#p","url":"https://x/i1.jpg"},{"@id":"#p","url":"https://x/i2.jpg"}]"##,
            Some("https://x/i2.jpg"),
        ),
        (
            r##"[{"@type":"NewsArticle","image":{"@id":"#p"}},{"@id":"#p","image":"x"}]"##,
            None,
        ),
        (r#"[{"@type":"NewsArticle","image":5}]"#, None),
        (
            r#"[{"@type":"NewsArticle","image":null},{"@type":"Article","image":"https://x/n.jpg"}]"#,
            Some("https://x/n.jpg"),
        ),
    ];
    for (graph, expected) in rows {
        let text = format!(r#"{{"@context":"https://schema.org","@graph":{graph}}}"#);
        let (document, result) = run(&text, &Call::default());
        assert_eq!(result, Ok(()), "{graph}");
        assert_eq!(document.image.as_deref(), expected, "{graph}");
    }
}

#[test]
fn an_image_set_before_is_kept_and_a_blank_one_goes_where_an_article_has_none() {
    // oracle: extract_json(json.loads(text), Document(image=preset)).image gives "https://x/pre.jpg" and None
    let json = |graph: &str| {
        try_loads(
            &format!(r#"{{"@context":"https://schema.org","@graph":{graph}}}"#),
            false,
            &Call::default(),
        )
        .unwrap()
        .unwrap()
    };
    let image_after = |preset: &str, graph: &str| {
        let json = json(graph);
        let mut document = Document::new();
        document.image = Some(preset.to_owned());
        let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
        extract_json(
            &json,
            json.root(),
            &mut document,
            &mut authors,
            None,
            &Call::default(),
        )
        .unwrap();
        document.image
    };
    assert_eq!(
        image_after(
            "https://x/pre.jpg",
            r#"[{"@type":"NewsArticle","image":"https://x/new.jpg"}]"#
        )
        .as_deref(),
        Some("https://x/pre.jpg")
    );
    assert_eq!(image_after("", r#"[{"@type":"NewsArticle"}]"#), None);
}

#[test]
fn image_loops_check_the_call() {
    // checks, in order: the block loop, the context walk, the reference loop, the image node loop, the
    // @type items of the node, the items of its image, then process_parent; a trip in any of the image
    // walk leaves the image unset, one after it finds it set
    let text = r#"{"@context":"https://schema.org","@graph":[{"@type":"NewsArticle","image":"https://x/a.jpg"}]}"#;
    let json = try_loads(text, false, &Call::default()).unwrap().unwrap();
    for (check, image) in [
        (3, None),
        (4, None),
        (5, None),
        (6, None),
        (7, Some("https://x/a.jpg")),
    ] {
        let trip = CheckTrip::at(check);
        let mut document = Document::new();
        let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
        let result = extract_json(
            &json,
            json.root(),
            &mut document,
            &mut authors,
            None,
            &Call::default().trip(&trip),
        );
        assert_eq!(
            result,
            Err(JsonFailure::Stop(ExtractError::Cancelled)),
            "check {check}"
        );
        assert_eq!(document.image.as_deref(), image, "check {check}");
    }
}

#[test]
fn a_long_image_list_checks_the_call_inside_the_list() {
    // the second tick of the image list is check 7, where process_parent would otherwise be
    let blanks = vec![r#""""#; crate::cancel::CHECK_INTERVAL + 1].join(",");
    let text = format!(
        r#"{{"@context":"https://schema.org","@graph":[{{"@type":"NewsArticle","image":[{blanks},"https://x/a.jpg"]}}]}}"#
    );
    let json = try_loads(&text, false, &Call::default()).unwrap().unwrap();
    let trip = CheckTrip::at(7);
    let mut document = Document::new();
    let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
    let result = extract_json(
        &json,
        json.root(),
        &mut document,
        &mut authors,
        None,
        &Call::default().trip(&trip),
    );
    assert_eq!(result, Err(JsonFailure::Stop(ExtractError::Cancelled)));
    assert_eq!(document.image, None);
}

#[test]
fn a_headline_list_with_an_overlong_charref_item_still_fails_the_clean_up() {
    // oracle: extract_metadata raises ValueError for headline ["Food", "&amp;#" + "1" * 4301 + ";"]. The
    // value pipeline has unescaped the item once by then, which `run` does not do, so the item here is the
    // character reference itself; `Document.clean_and_trim` cleans every list item, not only the first
    // usable one
    let text = format!(
        r#"{{"@context":"https://schema.org","@type":"NewsArticle","headline":["Food","&#{}1;"]}}"#,
        "1".repeat(4_300)
    );
    let (mut document, result) = run(&text, &Call::default());
    assert_eq!(result, Ok(()));
    assert_eq!(
        document.clean_and_trim(),
        Err(ExtractError::Rejected(Rejection::InvalidValue))
    );
}

#[test]
fn plausible_sitename_counts_characters() {
    let plausible = |sitename: Option<&str>, candidate: &str, content_type: Option<&str>| {
        let mut document = Document::new();
        document.sitename = sitename.map(str::to_owned);
        is_plausible_sitename(&document, Some(candidate), content_type)
    };
    assert!(!plausible(Some("éé"), "ab", None));
    assert!(plausible(Some("éé"), "abc", None));
    assert!(!plausible(Some("abc"), "éé", None));
    assert!(!plausible(Some("éé"), "abc", Some("webpage")));
    assert!(plausible(Some(""), "a", Some("webpage")));
    assert!(plausible(None, "a", None));
}

/// The loop `extract_json_author` ran before the gap buffer.
fn extract_json_author_reference(
    elemtext: &str,
    regular_expression: &Regex,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let mut authors: Option<String> = None;
    let mut text = elemtext.to_owned();
    while let Some(found) = regular_expression.captures(&text) {
        let name = found
            .iter()
            .skip(1)
            .flatten()
            .map(|group| group.as_str())
            .find(|name| !name.is_empty())
            .filter(|name| name.contains(' '))
            .map(str::to_owned);
        let Some(name) = name else { break };
        let Some(whole) = found.get(0).map(|whole| whole.range()) else {
            break;
        };
        authors = normalize_authors(authors.as_deref(), &name, call)?;
        text.replace_range(whole, "");
    }
    Ok(authors.filter(|authors| !authors.is_empty()))
}

#[test]
fn extract_json_author_fixed_cases() {
    let regex = JSON_AUTHOR_1.as_ref().unwrap();
    for (text, expected) in [
        (
            r#""author"author":x"nam":"Jane} Doe":y"names":"Bob Smith""#,
            "Jane Doe; Bob Smith",
        ),
        (
            r#""author"XXXXXXXXXX"author":x"nam":"Jane} Doe":y"names":"Bob Smith""#,
            "Jane Doe; Bob Smith",
        ),
        (
            r#""author"author"author":x"nam":"A} Bb":y"nam":"C} Dd":z"names":"Eee Fff""#,
            "A Bb; C Dd; Eee Fff",
        ),
    ] {
        let call = Call::default();
        assert_eq!(
            extract_json_author(text, regex, &call),
            Ok(Some(expected.to_owned())),
            "{text}"
        );
        assert_eq!(
            extract_json_author_reference(text, regex, &call),
            Ok(Some(expected.to_owned())),
            "{text}"
        );
    }
}

#[test]
fn extract_json_parse_error_resumes_after_blocker() {
    let text = r#"{""author"XXXXXXXXXX"author":x"nam":"Jane} Doe":y"names":"Bob Smith"}"#;
    let mut document = Document::new();
    let mut authors = AuthorList::seeded_trusted(document.author.as_deref());
    extract_json_parse_error(text, &mut document, &mut authors, &Call::default()).unwrap();
    assert_eq!(document.author.as_deref(), Some("Jane Doe; Bob Smith"));
}

#[test]
fn extract_json_author_matches_reference() {
    const TOKENS: [&str; 27] = [
        r#""author"#,
        r#""author""#,
        r#""author":"#,
        r#""Person""#,
        r#""person""#,
        r#""Per"#,
        r#"son""#,
        r#""aut"#,
        r#"hor""#,
        r#""nam":""#,
        r#""name":""#,
        r#""names":""#,
        "x",
        "XXXXXXXXXX",
        "María José",
        "{",
        "}",
        "[",
        r#"\""#,
        ":",
        " ",
        r#"""#,
        "Jane} Doe",
        "A} Bb",
        "C[ D",
        "Jane Doe",
        "Jane",
    ];
    let mut rng = Xorshift(0x9E37_79B9_7F4A_7C15);
    let call = Call::default();
    for _ in 0..20_000 {
        let count = 1 + rng.below(40) as usize;
        let text: String = (0..count)
            .map(|_| TOKENS[rng.below(TOKENS.len() as u64) as usize])
            .collect();
        for pattern in [&JSON_AUTHOR_1, &JSON_AUTHOR_2] {
            let regex = pattern.as_ref().unwrap();
            assert_eq!(
                extract_json_author(&text, regex, &call),
                extract_json_author_reference(&text, regex, &call),
                "{text}"
            );
        }
    }
}
