use super::*;
use crate::cancel::{CHECK_INTERVAL, CheckTrip};
use crate::error::ExtractError;
use crate::pyjson::{LoneSurrogate, try_loads_with};

/// `@` stands for a backslash in test text, so the source holds no backslash-u escape.
fn parse(text: &str) -> Json {
    try_loads_with(
        &text.replace('@', "\\"),
        false,
        LoneSurrogate::Record,
        &Call::default(),
    )
    .unwrap()
    .unwrap()
}

/// Python's repr of a small value, with `N` for a number: recursive, so only for small documents.
fn show(json: &Json, node: JsonRef) -> String {
    match json.kind(node) {
        Kind::Null => "None".to_owned(),
        Kind::Bool => if json.is_truthy(node) {
            "True"
        } else {
            "False"
        }
        .to_owned(),
        Kind::Number => "N".to_owned(),
        Kind::Str => format!("{:?}", json.as_str(node).unwrap_or_default()),
        Kind::List => {
            let items: Vec<String> = json.items(node).map(|item| show(json, item)).collect();
            format!("[{}]", items.join(", "))
        }
        Kind::Object => {
            let entries: Vec<String> = json
                .entries(node)
                .map(|(key, value)| format!("{key:?}: {}", show(json, value)))
                .collect();
            format!("{{{}}}", entries.join(", "))
        }
    }
}

#[test]
fn string_values_are_normalized_and_keys_are_not() {
    // oracle: scripts/oracle.sh 'from trafilatura.json_metadata import normalize_json_values' with
    //   print(ascii(normalize_json_values(json.loads(text, strict=False)))) for each text, a backslash
    //   built with chr(92)
    let rows = [
        (
            r#"["Food &amp; Drink", "<b>News</b>", "  a   b ", 1, null, true, ""]"#,
            r#"["Food & Drink", "News", "a b", N, None, True, ""]"#,
        ),
        (
            r#"{"a &amp; b": "x", "n": {"k": ["<i>z</i>&amp;"]}}"#,
            r#"{"a &amp; b": "x", "n": {"k": ["z&"]}}"#,
        ),
        (
            r#"{"a": "x &lt;i&gt; y", "b": "&lt;!--x--&gt;", "c": "<i a=&amp;>x"}"#,
            r#"{"a": "x <i> y", "b": "<!--x-->", "c": "x"}"#,
        ),
        (
            r#"["Food@ud800", "@uffff", "a@ud83dz"]"#,
            "[\"Food\", \"\\u{ffff}\", \"az\"]",
        ),
        (
            r#"["A@uffffB", "@uffff@ud800"]"#,
            "[\"A\\u{ffff}B\", \"\\u{ffff}\"]",
        ),
        // a lone surrogate takes part in the tag scan, and goes after it
        (r#"["<!--x-@ud800->y-->z"]"#, r#"["z"]"#),
        (
            r#"["<a@ud800>x", "a@ud800<b>c", "<!--@ud800-->k", "a<@ud800>b", "<!-@ud800-x-->y", "<!--a@nb@ud800-->c"]"#,
            r#"["x", "ac", "k", "ab", "y", "c"]"#,
        ),
        // oracle: normalize_json_values(json.loads(text, strict=False)) for each text below; the
        // surrogate sits after the `--` of the comment end, and a newline ends the comment body
        (r#"["<!--x--@ud800>y-->z"]"#, r#"["z"]"#),
        (r#"["<!--x@ny>z-->w@ud800"]"#, r#"["z-->w"]"#),
        (
            r#"["&#55357;x", "A &#xD800; B"]"#,
            "[\"\u{fffd}x\", \"A \u{fffd} B\"]",
        ),
    ];
    for (text, expected) in rows {
        let mut json = parse(text);
        normalize_json_values(&mut json, &Call::default()).unwrap();
        assert_eq!(show(&json, json.root()), expected, "{text}");
    }
}

/// `{"x": <leaf in depth levels of open and close>}`: the root object is level 1.
fn nested(open: &str, leaf: &str, close: &str, depth: usize) -> String {
    format!(
        r#"{{"x": {}{leaf}{}}}"#,
        open.repeat(depth),
        close.repeat(depth)
    )
}

#[test]
fn nesting_past_the_recursion_limit_raises() {
    // oracle: extract(page, output_format="json", with_metadata=True, fast=True), called at the top of
    // the module, on a page with a script `{"@context": "https://schema.org", "@type": "NewsArticle",
    // "headline": "A", "x": <value>}`: the title shows whether upstream raised. A row is the shape of
    // the levels, the leaf, the deepest nesting that does not raise and the first that does.
    let rows = [
        ("[", "1", "]", 992, 993),
        ("[", "[]", "]", 992, 993),
        ("{\"a\":", "1", "}", 992, 993),
        ("[", r#""x""#, "]", 990, 991),
        ("[", r#""a & b""#, "]", 990, 991),
        ("[", r#""a &amp; b""#, "]", 989, 990),
        ("[", r#""&lt;i&gt;""#, "]", 989, 990),
        // a character reference inside a tag goes with the tag
        ("[", r#""<i a=&amp;>x""#, "]", 990, 991),
    ];
    for (open, leaf, close, deepest, first_raising) in rows {
        for (depth, raises) in [(deepest, false), (first_raising, true)] {
            let mut json = parse(&nested(open, leaf, close, depth));
            let result = normalize_json_values(&mut json, &Call::default());
            let expected = if raises {
                Err(JsonFailure::Raised)
            } else {
                Ok(())
            };
            assert_eq!(result, expected, "{open} {leaf} at {depth}");
        }
    }
}

#[test]
fn a_cancelled_call_stops_the_walk() {
    // the root list is check 1, the node CHECK_INTERVAL strings later is check 2
    let text = format!("[{}]", vec![r#""a""#; CHECK_INTERVAL + 1].join(","));
    let counting = CheckTrip::counting();
    let mut json = parse(&text);
    normalize_json_values(&mut json, &Call::default().trip(&counting)).unwrap();
    assert_eq!(counting.checks(), 2);
    let trip = CheckTrip::at(2);
    assert_eq!(
        normalize_json_values(&mut json, &Call::default().trip(&trip)),
        Err(JsonFailure::Stop(ExtractError::Cancelled))
    );
}

#[test]
fn tag_scan_without_surrogates_equals_the_regex() {
    let rows = [
        "a<b>c",
        "<!--x-->y",
        "<!--x\ny-->z",
        "<!-->k",
        "<!---->m",
        "<!--a<!--b-->c-->d",
        "<!--x\n<!--y-->z>w",
        "<a",
        "a>b<",
        "<!--",
        "<<a>>",
        "<!-x->y",
        "no markup",
        "",
    ];
    for text in rows {
        assert_eq!(
            strip_tags_with_surrogates(text, &[]),
            sub_all(&HTML_STRIP_TAGS, text, ""),
            "{text:?}"
        );
    }
}

#[test]
fn tag_scan_with_surrogates_takes_linear_time_on_openers_that_never_close() {
    // a hang guard: every start would scan to the end if the dead ranges were not remembered, which
    // takes minutes at this size
    for opener in ["<!--", "<", "<!--x\n"] {
        let text = opener.repeat(100_000);
        assert_eq!(
            strip_tags_with_surrogates(&text, &[0, 3]),
            sub_all(&HTML_STRIP_TAGS, &text, ""),
            "{opener:?}"
        );
    }
}

#[test]
fn surrogates_at_the_end_and_past_it_are_dropped() {
    assert_eq!(strip_tags_with_surrogates("ab", &[0, 2, 2, 9]), "ab");
}
