use super::*;

#[test]
fn patterns_compile() {
    assert!(JSON_MINIFY.is_some());
    assert!(JSON_WRAPPER.is_some());
    assert!(CLEAN_META_TAGS.is_some());
}

#[test]
fn json_wrapper_removes_markers_around_python_whitespace() {
    let regex = JSON_WRAPPER.as_ref().expect("JSON_WRAPPER compiles");
    // oracle: scripts/oracle.sh 'from trafilatura.metadata import JSON_WRAPPER' with
    //   print(ascii(JSON_WRAPPER.sub("", text))) for each text below
    let rows = [
        ("\u{a0}<!--{}-->\n", "{}"),
        ("\u{1c}//\u{1c}<![CDATA[{}]]>\u{2003}", "{}"),
        ("\u{85}/*<!--*/{}/*-->*/\u{2028}", "{}"),
        ("{}\n--!>\n\n", "{}\n"),
        (r#"{"a": 1}]]>x"#, r#"{"a": 1}]]>x"#),
        ("a\u{200b}<!--{}", "a\u{200b}<!--{}"),
    ];
    for (text, expected) in rows {
        assert_eq!(regex.replace_all(text, ""), expected, "{text:?}");
    }
}

#[test]
fn opengraph_reads_og_properties() {
    let tree = parse(
        r#"<html><head>
        <meta property="og:title" content="Title">
        <meta property="og:url" content="not a url">
        <meta property="og:url" content="https://example.org/a">
        <meta property="og:url" content="still not a url">
        <meta property="og:author" content="By Jane Doe">
        <meta property="og:description" content="   ">
        <meta property="og:site_name" content="Site">
        <meta property="og:image" content="https://example.org/1.png">
        <meta property="og:image:url" content="https://example.org/2.png">
        <meta property="og:type" content="article">
        <meta property="og:locale" content="en">
        <meta property="og:title">
        </head><body><meta property="og:title" content="Body"></body></html>"#,
    );
    let document = extract_opengraph(&tree, tree.root(), &Call::default()).unwrap();
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import extract_opengraph
    //   t = load_html("<html><head><meta property=\"og:title\" content=\"Title\"><meta property=\"og:url\" content=\"not a url\"><meta property=\"og:url\" content=\"https://example.org/a\"><meta property=\"og:url\" content=\"still not a url\"><meta property=\"og:author\" content=\"By Jane Doe\"><meta property=\"og:description\" content=\"   \"><meta property=\"og:site_name\" content=\"Site\"><meta property=\"og:image\" content=\"https://example.org/1.png\"><meta property=\"og:image:url\" content=\"https://example.org/2.png\"><meta property=\"og:type\" content=\"article\"><meta property=\"og:locale\" content=\"en\"><meta property=\"og:title\"></head><body><meta property=\"og:title\" content=\"Body\"></body></html>")
    //   print(extract_opengraph(t))'
    //   prints title Title, url https://example.org/a, author Jane Doe, description None, sitename Site,
    //   image https://example.org/2.png, pagetype article
    assert_eq!(document.title.as_deref(), Some("Title"));
    assert_eq!(document.url.as_deref(), Some("https://example.org/a"));
    assert_eq!(document.author.as_deref(), Some("Jane Doe"));
    assert_eq!(document.description, None);
    assert_eq!(document.sitename.as_deref(), Some("Site"));
    assert_eq!(document.image.as_deref(), Some("https://example.org/2.png"));
    assert_eq!(document.pagetype.as_deref(), Some("article"));
}

#[test]
fn examine_meta_order_of_sources() {
    let (document, backup) = examine_with_backup(
        r#"<meta property="og:title" content="OG Title">
        <meta property="article:tag" content="&quot;a&quot;, 'b', , c">
        <meta property="article:tag" content="&quot;&quot;">
        <meta property="author" content="Ann Lee">
        <meta name="author" content="Bob Ray">
        <meta itemprop="author" content="Cy Doe">
        <meta name="title" content="Name Title">
        <meta itemprop="headline" content="Item Headline">
        <meta name="description" content="Name Description">
        <meta itemprop="description" content="Item Description">
        <meta name="keywords" content="k1, k2">
        <meta name="twitter:url" content="https://tw.example/x">
        <meta name="twitter:url" content="https://tw.example/y">
        <meta name="application-name" content="App">
        <meta name="twitter:app:name:iphone" content="App Two">
        <meta name="robots" content="  ">
        <meta name="unknown" content="x">
        <meta charset="utf-8">"#,
    );
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import examine_meta
    //   h = "<meta property=\"og:title\" content=\"OG Title\"><meta property=\"article:tag\" content=\"&quot;a&quot;, \x27b\x27, , c\"><meta property=\"article:tag\" content=\"&quot;&quot;\"><meta property=\"author\" content=\"Ann Lee\"><meta name=\"author\" content=\"Bob Ray\"><meta itemprop=\"author\" content=\"Cy Doe\"><meta name=\"title\" content=\"Name Title\"><meta itemprop=\"headline\" content=\"Item Headline\"><meta name=\"description\" content=\"Name Description\"><meta itemprop=\"description\" content=\"Item Description\"><meta name=\"keywords\" content=\"k1, k2\"><meta name=\"twitter:url\" content=\"https://tw.example/x\"><meta name=\"twitter:url\" content=\"https://tw.example/y\"><meta name=\"application-name\" content=\"App\"><meta name=\"twitter:app:name:iphone\" content=\"App Two\"><meta name=\"robots\" content=\"  \"><meta name=\"unknown\" content=\"x\"><meta charset=\"utf-8\">"
    //   d, b = examine_meta(load_html("<html><head>" + h + "</head><body></body></html>"))
    //   print([d.title, d.author, d.description, d.url, d.sitename, b, d.tags])'
    //   prints ['OG Title', 'Ann Lee; Bob Ray; Cy Doe', 'Name Description', 'https://tw.example/x', None, 'App',
    //   ['a, b, , c', 'k1', ' k2']], the values asserted below
    assert_eq!(document.title.as_deref(), Some("OG Title"));
    assert_eq!(document.author.as_deref(), Some("Ann Lee; Bob Ray; Cy Doe"));
    assert_eq!(document.description.as_deref(), Some("Name Description"));
    assert_eq!(document.url.as_deref(), Some("https://tw.example/x"));
    assert_eq!(document.sitename, None);
    assert_eq!(backup.as_deref(), Some("App"));
    assert_eq!(
        document.tags,
        Some(vec![
            "a, b, , c".to_owned(),
            "k1".to_owned(),
            " k2".to_owned()
        ])
    );
}

#[test]
fn examine_meta_backup_is_the_first_value_of_the_first_name() {
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import examine_meta
    //   for h in [
    //     "<meta name=\"twitter:app:name:ipad\" content=\"A\"><meta name=\"twitter:app:name:iphone\" content=\"B\"><meta name=\"twitter:app:name:ipad\" content=\"C\">",
    //     "<meta name=\"twitter:app:name:ipad\" content=\"A\"><meta name=\"twitter:site\" content=\"S\"><meta name=\"twitter:app:name:iphone\" content=\"B\"><meta name=\"twitter:site\" content=\"S2\"><meta name=\"application-name\" content=\"P\"><meta name=\"application-name\" content=\"Q\">",
    //     "<meta name=\"twitter:app:name:iphone\" content=\"B\"><meta name=\"twitter:site\" content=\"S\"><meta name=\"twitter:app:name:ipad\" content=\"A\"><meta name=\"twitter:site\" content=\"S2\">"]:
    //     print(examine_meta(load_html("<html><head>" + h + "</head><body></body></html>"))[1])'
    //   prints A, P, S, the values asserted below
    let first_name = examine_with_backup(
        r#"<meta name="twitter:app:name:ipad" content="A">
        <meta name="twitter:app:name:iphone" content="B">
        <meta name="twitter:app:name:ipad" content="C">"#,
    );
    let backup_order = examine_with_backup(
        r#"<meta name="twitter:app:name:ipad" content="A">
        <meta name="twitter:site" content="S">
        <meta name="twitter:app:name:iphone" content="B">
        <meta name="twitter:site" content="S2">
        <meta name="application-name" content="P">
        <meta name="application-name" content="Q">"#,
    );
    let site_over_app_names = examine_with_backup(
        r#"<meta name="twitter:app:name:iphone" content="B">
        <meta name="twitter:site" content="S">
        <meta name="twitter:app:name:ipad" content="A">
        <meta name="twitter:site" content="S2">"#,
    );
    assert_eq!(first_name.1.as_deref(), Some("A"));
    assert_eq!(backup_order.1.as_deref(), Some("P"));
    assert_eq!(site_over_app_names.1.as_deref(), Some("S"));
}

// A hang guard: every meta carries a name of its own, so a scan of the names seen so far per meta
// takes minutes where one set lookup per meta finishes far inside the bound.
#[test]
fn examine_meta_backup_names_are_looked_up_in_a_set() {
    let count = 200_000;
    let head: String = (0..count)
        .map(|index| format!(r#"<meta name="twitter:app:name:{index}" content="x">"#))
        .collect();
    let started = std::time::Instant::now();
    let (_, backup) = examine_with_backup(&head);
    assert!(started.elapsed() < std::time::Duration::from_secs(10));
    assert_eq!(backup.as_deref(), Some("x"));
}

#[test]
fn examine_meta_twitter_url_yields_to_og_url() {
    let document = examine(
        r#"<meta property="og:url" content="https://example.org/og">
        <meta name="twitter:url" content="https://tw.example/x">
        <meta property="article:publisher" content="Pub">
        <meta name="application-name" content="App">"#,
    );
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import examine_meta
    //   h = "<meta property=\"og:url\" content=\"https://example.org/og\"><meta name=\"twitter:url\" content=\"https://tw.example/x\"><meta property=\"article:publisher\" content=\"Pub\"><meta name=\"application-name\" content=\"App\">"
    //   d = examine_meta(load_html("<html><head>" + h + "</head><body></body></html>"))
    //   print([d.url, d.sitename, d.tags])'
    //   prints url, sitename and tags as asserted below
    assert_eq!(document.url.as_deref(), Some("https://example.org/og"));
    assert_eq!(document.sitename.as_deref(), Some("Pub"));
    assert_eq!(document.tags, Some(Vec::new()));
}

#[test]
fn examine_meta_content_strips_tags() {
    let document = examine(r#"<meta name="description" content="<b>x</b>">"#);
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import examine_meta
    //   h = "<meta name=\"description\" content=\"<b>x</b>\">"
    //   print(repr(examine_meta(load_html("<html><head>" + h + "</head><body></body></html>")).description))'
    //   prints 'x'
    assert_eq!(document.description.as_deref(), Some("x"));
}

#[test]
fn examine_meta_splits_a_single_article_tag_on_its_commas() {
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import examine_meta
    //   print(examine_meta(load_html("<html><head>" + head + "</head><body></body></html>"))[0].tags)'
    //   for each head below
    for (head, expected) in [
        // more than one comma: a list, empty parts dropped
        (
            r#"<meta property="article:tag" content="a,b,,c">"#,
            vec!["a", "b", "c"],
        ),
        // one comma: a name
        (
            r#"<meta property="article:tag" content="a,b"><meta name="keywords" content="x,y,z">"#,
            vec!["a,b", "x", "y", "z"],
        ),
        // a part that is only whitespace is dropped, one that holds more is kept as it is
        (r#"<meta name="keywords" content=" , x ,">"#, vec![" x "]),
        (r#"<meta property="article:tag" content=", ,">"#, vec![]),
    ] {
        let expected: Vec<String> = expected.into_iter().map(str::to_owned).collect();
        assert_eq!(examine(head).tags, Some(expected), "{head}");
    }
}

#[test]
fn normalize_tags_strips_quotes() {
    // oracle: normalize_tags("\"a\", 'b', , c")
    assert_eq!(normalize_tags("\"a\", 'b', , c").unwrap(), "a, b, , c");
    // oracle: normalize_tags("  ")
    assert_eq!(normalize_tags("  ").unwrap(), "");
    // oracle: normalize_tags("&amp;x   y")
    assert_eq!(normalize_tags("&amp;x   y").unwrap(), "&x y");
    // oracle: normalize_tags('""')
    assert_eq!(normalize_tags("\"\"").unwrap(), "");
}

#[test]
fn check_authors_case_insensitive() {
    let blacklist: HashSet<String> = ["JOHN DOE".to_owned()].into();
    // oracle: check_authors("john doe; Jane Roe", {"JOHN DOE"})
    assert_eq!(
        check_authors("john doe; Jane Roe", &blacklist).as_deref(),
        Some("Jane Roe")
    );
    // oracle: check_authors(" John Doe ;", {"JOHN DOE"})
    assert_eq!(
        check_authors(" John Doe ;", &blacklist).as_deref(),
        Some("")
    );
    // oracle: check_authors("; a ;b;", set())
    assert_eq!(
        check_authors("; a ;b;", &HashSet::new()).as_deref(),
        Some("a; b")
    );
}

#[test]
fn extract_meta_json_minifies_then_parses() {
    let (document, result) = read_scripts(&[
        "{\n \"@context\": \"https://schema.org\",\n \"@type\": \"Article\",\n \"headline\":\t\"A  B\u{1}C\"\n}",
    ]);
    // oracle: scripts/oracle.sh 'from lxml import html as h; from trafilatura.utils import get_html_parser; from trafilatura.metadata import extract_meta_json, Document; page = "<html><head><script type=\"application/ld+json\">{\n \"@context\": \"https://schema.org\",\n \"@type\": \"Article\",\n \"headline\":\t\"A  B\x01C\"\n}</script></head><body><p>x</p></body></html>"; t = h.fromstring(page, parser=get_html_parser()); d = Document(); extract_meta_json(t, d); print(ascii(d.title))'
    // -> 'A B\x01C'
    assert_eq!(result, Ok(()));
    assert_eq!(document.title.as_deref(), Some("A B\u{1}C"));
}

#[test]
fn extract_meta_json_falls_back_on_decode_error() {
    let (document, result) = read_scripts(&[
        r#"{"@context":"https://schema.org","@type":"Article","headline":"Broken Headline",,}"#,
    ]);
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import extract_meta_json, Document
    //   h = "<script type=\"application/ld+json\">{\"@context\":\"https://schema.org\",\"@type\":\"Article\",\"headline\":\"Broken Headline\",,}</script>"
    //   d = extract_meta_json(load_html("<html><head>" + h + "</head><body></body></html>"), Document())
    //   print(repr(d.title), repr(d.pagetype))'
    //   prints 'Broken Headline' 'article'
    assert_eq!(result, Ok(()));
    assert_eq!(document.title.as_deref(), Some("Broken Headline"));
    assert_eq!(document.pagetype.as_deref(), Some("article"));
}

#[test]
fn extract_meta_json_reads_both_script_types() {
    let tree = page(
        r#"<script type="text/javascript">{"@context":"https://schema.org","@type":"Article","headline":"Skipped"}</script>
        <script type="application/settings+json">{"@context":"https://schema.org","@type":"Article","headline":"One"}</script>
        <script type="application/ld+json"></script>"#,
    );
    let mut document = Document::new();
    let result = extract_meta_json(&tree, tree.root(), &mut document, None, &Call::default());
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import extract_meta_json, Document
    //   j = "{\"@context\":\"https://schema.org\",\"@type\":\"Article\",\"headline\":\"%s\"}"
    //   h = "<script type=\"text/javascript\">" + j % "Skipped" + "</script><script type=\"application/settings+json\">" + j % "One" + "</script><script type=\"application/ld+json\"></script>"
    //   print(repr(extract_meta_json(load_html("<html><head>" + h + "</head><body></body></html>"), Document()).title))'
    //   prints 'One'
    assert_eq!(result, Ok(()));
    assert_eq!(document.title.as_deref(), Some("One"));
}

#[test]
fn deep_json_ld_stops_the_script_loop() {
    let deep = format!(
        r#"{{"@context":"https://schema.org","@type":"Article","headline":"T","x":{}{}}}"#,
        "[".repeat(10_000),
        "]".repeat(10_000)
    );
    let second = r#"{"@context":"https://schema.org","@type":"Article","headline":"Second"}"#;
    let (document, result) = read_scripts(&[&deep, second]);
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import extract_meta_json, Document
    //   import unittest
    //   j = "{\"@context\":\"https://schema.org\",\"@type\":\"Article\",\"headline\":\"T\",\"x\":%s}"
    //   s2 = "{\"@context\":\"https://schema.org\",\"@type\":\"Article\",\"headline\":\"Second\"}"
    //   d = Document()
    //   h = "<script type=\"application/ld+json\">" + j % ("[" * 10000 + "]" * 10000) + "</script><script type=\"application/ld+json\">" + s2 + "</script>"
    //   print(unittest.TestCase().assertRaises(RecursionError, extract_meta_json, load_html("<html><head>" + h + "</head><body></body></html>"), d) is None, d.title)'
    //   prints True None: RecursionError escapes, the document keeps no title
    assert_eq!(result, Err(JsonFailure::Raised));
    assert_eq!(document.title, None);
}

#[test]
fn deep_context_stops_the_script_loop_on_small_stack() {
    // oracle: extract_meta_json(load_html(page), Document()) on a page of a script
    //   `{"@context": <depth lists around 1>, "@type": "Article", "headline": "T"}` and a second script
    //   with the headline "Second" raises RecursionError and leaves the title None, for depth 9996,
    //   9997, 9998 and 10000
    std::thread::Builder::new()
        .stack_size(512 * 1024)
        .spawn(|| {
            for depth in [9996_usize, 9997, 9998, 10_000] {
                let deep = format!(
                    r#"{{"@context":{}1{},"@type":"Article","headline":"T"}}"#,
                    "[".repeat(depth),
                    "]".repeat(depth)
                );
                let second =
                    r#"{"@context":"https://schema.org","@type":"Article","headline":"Second"}"#;
                let (document, result) = read_scripts(&[&deep, second]);
                assert_eq!(result, Err(JsonFailure::Raised), "{depth}");
                assert_eq!(document.title, None, "{depth}");
            }
        })
        .unwrap()
        .join()
        .unwrap();
}

#[test]
fn long_integer_json_ld_stops_the_script_loop() {
    let long = format!(
        r#"{{"@context":"https://schema.org","@type":"Article","headline":"T","x":{}}}"#,
        "9".repeat(5_000)
    );
    let second = r#"{"@context":"https://schema.org","@type":"Article","headline":"Second"}"#;
    let (document, result) = read_scripts(&[&long, second]);
    // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
    //   from trafilatura.metadata import extract_meta_json, Document
    //   import unittest
    //   j = "{\"@context\":\"https://schema.org\",\"@type\":\"Article\",\"headline\":\"T\",\"x\":%s}"
    //   s2 = "{\"@context\":\"https://schema.org\",\"@type\":\"Article\",\"headline\":\"Second\"}"
    //   d = Document()
    //   h = "<script type=\"application/ld+json\">" + j % ("9" * 5000) + "</script><script type=\"application/ld+json\">" + s2 + "</script>"
    //   print(unittest.TestCase().assertRaises(ValueError, extract_meta_json, load_html("<html><head>" + h + "</head><body></body></html>"), d) is None, d.title)'
    //   prints True None: ValueError escapes, the document keeps no title
    assert_eq!(result, Err(JsonFailure::Raised));
    assert_eq!(document.title, None);
}

// oracle: none; D-33 caps the values of one parse, which Python does not
#[test]
fn metadata_json_ld_over_cap_keeps_earlier_scripts() {
    let article = |headline: &str, padding: &str| {
        format!(
            r#"{{"@context":"https://schema.org","@type":"Article","headline":"{headline}","x":{padding}}}"#
        )
    };
    // the object, three strings and `dense(values - 4)`: `values` in all
    let padded = |headline: &str, values: usize| article(headline, &dense(values - 4));
    let (first, third) = (article("First", "[]"), article("Third", "[]"));
    let over = padded("Over", MAX_JSON_VALUES + 1);
    let texts = [first.as_str(), over.as_str(), third.as_str()];

    // the loop ends at the script over the cap: the script before it stays, the one after is unread
    let (document, result) = read_scripts(&texts);
    assert_eq!(result, Err(JsonFailure::Raised));
    assert_eq!(document.title.as_deref(), Some("First"));

    // `extract_metadata` swallows the failure and keeps what the scripts set
    let mut tree = scripts_page(&texts);
    let root = tree.root();
    let document = extract_metadata(
        &mut tree,
        root,
        None,
        None,
        false,
        &HashSet::new(),
        &Call::default(),
    )
    .unwrap();
    assert_eq!(document.title.as_deref(), Some("First"));

    // exactly at the cap the script parses and its headline is read
    let at_cap = padded("At cap", MAX_JSON_VALUES);
    let (document, result) = read_scripts(&[&at_cap]);
    assert_eq!(result, Ok(()));
    assert_eq!(document.title.as_deref(), Some("At cap"));
}

#[test]
fn overlong_charref_in_meta_escapes() {
    let digits = "9".repeat(5_000);
    // `&amp;` leaves the charref in the attribute value for `unescape` to meet
    for head in [
        format!(r#"<meta name="author" content="&amp;#{digits};">"#),
        format!(r#"<meta property="article:tag" content="&amp;#{digits};">"#),
        format!(r#"<meta property="og:author" content="&amp;#{digits};">"#),
    ] {
        let tree = page(&head);
        // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
        //   from trafilatura.metadata import examine_meta
        //   import unittest
        //   n = "9" * 5000
        //   print([unittest.TestCase().assertRaises(ValueError, examine_meta, load_html("<html><head>" + h % n + "</head><body></body></html>")) is None for h in ("<meta name=\"author\" content=\"&amp;#%s;\">", "<meta property=\"article:tag\" content=\"&amp;#%s;\">", "<meta property=\"og:author\" content=\"&amp;#%s;\">")])'
        //   prints [True, True, True]: each head raises ValueError
        assert_eq!(
            examine_meta(&tree, tree.root(), &Call::default()).unwrap_err(),
            invalid_value()
        );
    }
}

#[test]
fn overlong_charref_in_script_is_caught() {
    let digits = "9".repeat(5_000);
    // reaches `unescape` in the `normalize_json` of the minified text
    let in_text = format!(r#"{{"a":"\n&#{digits};"}}"#);
    // no backslash, so the text parses or fails alone, and the author search reaches `unescape`
    let in_parse_error = format!(r#"{{"@type":"Person","name":"Jo &#{digits};""#);
    for text in [in_text, in_parse_error] {
        let (_, result) = read_scripts(&[&text]);
        // oracle: scripts/oracle.sh 'from trafilatura.utils import load_html
        //   from trafilatura.metadata import extract_meta_json, Document
        //   import unittest
        //   n = "9" * 5000
        //   b = chr(92)
        //   print([unittest.TestCase().assertRaises(ValueError, extract_meta_json, load_html("<html><head><script type=\"application/ld+json\">" + t + "</script></head><body></body></html>"), Document()) is None for t in ("{\"a\":\"" + b + "n&#%s;\"}" % n, "{\"@type\":\"Person\",\"name\":\"Jo &#%s;\"" % n)])'
        //   prints [True, True]: each script text raises ValueError
        assert_eq!(result, Err(JsonFailure::Raised));
    }
}

#[test]
fn cancelled_call_stops_every_reader() {
    let token = CancelToken::new();
    token.cancel();
    let call = Call::default().cancel(&token);
    let tree = scripts_page(&[r#"{"@context":"https://schema.org","@type":"Article"}"#]);
    let root = tree.root();
    assert_eq!(
        extract_opengraph(&tree, root, &call).unwrap_err(),
        ExtractError::Cancelled
    );
    assert_eq!(
        examine_meta(&tree, root, &call).unwrap_err(),
        ExtractError::Cancelled
    );
    assert_eq!(
        extract_meta_json(&tree, root, &mut Document::new(), None, &call),
        Err(JsonFailure::Stop(ExtractError::Cancelled))
    );
}

// oracle: scripts/oracle.sh 'from trafilatura.metadata import invert_citation_name; print(ascii(invert_citation_name(name)))'
#[test]
fn invert_citation_name_turns_last_first_around() {
    let cases = [
        ("Smith, Jenny", "Jenny Smith"),
        ("Smith,\u{a0}Jenny", "Jenny Smith"),
        ("A B, C", "C A B"),
        ("A, B C", "B C A"),
        ("Smith Jr,\tJenny", "Jenny Smith Jr"),
        // a list of full names, an empty side, a second comma and no comma stay as they are
        ("A B, C D", "A B, C D"),
        (", Jenny", ", Jenny"),
        ("Smith, ", "Smith, "),
        ("Smith, Jenny, Third", "Smith, Jenny, Third"),
        ("Smith", "Smith"),
    ];
    for (name, expected) in cases {
        assert_eq!(invert_citation_name(name), expected, "{name:?}");
    }
}

#[test]
fn test_meta_name_sets_disjoint() {
    // A meta name in two sets would silently change which field it fills.
    let sets = [
        METANAME_AUTHOR,
        METANAME_DESCRIPTION,
        METANAME_IMAGE,
        METANAME_PUBLISHER,
        METANAME_TAG,
        METANAME_TITLE,
    ];
    let union: HashSet<&str> = sets.iter().flat_map(|set| set.iter().copied()).collect();
    assert_eq!(sets.iter().map(|set| set.len()).sum::<usize>(), union.len());
}
