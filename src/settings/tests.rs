use super::*;
use crate::error::Rejection;

fn titled(value: &str) -> Document {
    let mut document = Document::new();
    document.title = Some(value.to_owned());
    document
}

#[test]
fn clean_and_trim_truncates_by_code_points() {
    let mut over = titled(&"é".repeat(10_001));
    over.clean_and_trim().unwrap();
    // oracle: d = Document(); d.title = "é" * 10001; d.clean_and_trim() -> "é" * 9999 + "…"
    assert_eq!(
        over.title.as_deref(),
        Some(format!("{}…", "é".repeat(9_999)).as_str())
    );
    let mut exact = titled(&"é".repeat(10_000));
    exact.clean_and_trim().unwrap();
    assert_eq!(exact.title, Some("é".repeat(10_000)));
}

#[test]
fn clean_and_trim_unescapes_then_line_processes() {
    let mut document = titled(" a&amp;b \n");
    document.author = Some("&nbsp;".to_owned());
    document.tags = Some(vec![" &amp; ".to_owned()]);
    document.clean_and_trim().unwrap();
    // oracle: d.title = " a&amp;b \n"; d.author = "&nbsp;"; d.tags = [" &amp; "]; d.clean_and_trim()
    assert_eq!(document.title.as_deref(), Some("a&b"));
    assert_eq!(document.author, None);
    assert_eq!(document.tags, Some(vec!["&".to_owned()]));
}

#[test]
fn clean_and_trim_list_items_are_cleaned_and_deduplicated() {
    let strings = |items: &[&str]| {
        items
            .iter()
            .map(|&item| item.to_owned())
            .collect::<Vec<_>>()
    };
    let mut document = Document::new();
    document.tags = Some(strings(&[
        " &amp; ",
        "&",
        "&amp;amp;",
        "a\u{1}",
        "b&#1;",
        "&#1;",
    ]));
    document.categories = Some(vec!["é".repeat(10_001), "e".to_owned()]);
    document.clean_and_trim().unwrap();
    // oracle: Document.from_dict({"tags": [" &amp; ", "&", "&amp;amp;"]}).clean_and_trim() -> ["&", "&amp;"];
    // {"tags": ["a\x01", "b&#1;", "&#1;"]} -> ["a", "b"]; {"tags": ["é" * 10001, "e"]} -> ["é" * 9999 + "…", "e"]
    assert_eq!(document.tags, Some(strings(&["&", "&amp;", "a", "b"])));
    assert_eq!(
        document.categories,
        Some(vec![format!("{}…", "é".repeat(9_999)), "e".to_owned()])
    );
}

#[test]
fn clean_and_trim_empty_list_stays_empty() {
    let mut document = Document::new();
    document.tags = Some(vec![" ".to_owned()]);
    document.clean_and_trim().unwrap();
    // oracle: Document.from_dict({"tags": [" "]}).clean_and_trim() -> []
    assert_eq!(document.tags, Some(Vec::new()));
    assert_eq!(document.categories, None);
}

#[test]
fn clean_and_trim_list_item_with_overlong_charref_fails() {
    let mut document = Document::new();
    document.tags = Some(vec!["a".to_owned(), format!("&#{};", "1".repeat(4_301))]);
    // oracle: html.unescape("&#" + "1" * 4301 + ";") raises ValueError
    assert_eq!(
        document.clean_and_trim(),
        Err(ExtractError::Rejected(Rejection::InvalidValue))
    );
}

// Parameters 3 and 4 of upstream's `test_clean_and_trim` store a list or an object in a string slot and a
// list in `author`; a `Document` slot here holds a string, so the JSON-LD site reduces the list
// (`test_json_non_string_values`, `test_json_malformed_items`).
#[test]
fn test_clean_and_trim() {
    const URL: &str = "https://example.org/?region=us&section=2&times=3&literal=&amp;copy;";
    let mut document = Document::new();
    document.url = Some(format!("  {URL}\n"));
    document.hostname = Some("x&region=us&copy; ".to_owned());
    document.image = Some(URL.to_owned());
    document.description = Some("  Tom &amp; Jerry\n".to_owned());
    document.clean_and_trim().unwrap();
    // oracle: Document.from_dict({"url": "  " + URL + "\n", "hostname": "x&region=us&copy; ", "image": URL,
    // "description": "  Tom &amp; Jerry\n"}).clean_and_trim()
    assert_eq!(document.url.as_deref(), Some(URL));
    assert_eq!(document.hostname.as_deref(), Some("x&region=us&copy;"));
    assert_eq!(document.image.as_deref(), Some(URL));
    assert_eq!(document.description.as_deref(), Some("Tom & Jerry"));

    // lists are deduplicated (parameter 2, from the upstream test)
    let mut lists = Document::new();
    lists.tags = Some(["a", " a ", "", "b", "a"].map(str::to_owned).to_vec());
    lists.categories = Some(["x", "x\n"].map(str::to_owned).to_vec());
    lists.clean_and_trim().unwrap();
    assert_eq!(lists.tags, Some(["a", "b"].map(str::to_owned).to_vec()));
    assert_eq!(lists.categories, Some(["x"].map(str::to_owned).to_vec()));
}

#[test]
fn clean_and_trim_overlong_charref_fails() {
    let mut document = titled(&format!("&#{};", "1".repeat(4_301)));
    // oracle: html.unescape("&#" + "1" * 4301 + ";") raises ValueError
    assert_eq!(
        document.clean_and_trim(),
        Err(ExtractError::Rejected(Rejection::InvalidValue))
    );
}

#[test]
fn set_date_params_prefers_the_original_date() {
    // oracle: set_date_params(False) without its max_date; the port leaves max_date None (D-15)
    assert_eq!(
        set_date_params(false),
        DateParams {
            original_date: true,
            extensive_search: false,
            max_date: None,
        }
    );
    assert!(set_date_params(true).extensive_search);
}

#[test]
fn clean_and_trim_list_items_equal_ignoring_case_keep_the_first_spelling() {
    let strings = |items: &[&str]| {
        items
            .iter()
            .map(|&item| item.to_owned())
            .collect::<Vec<_>>()
    };
    // oracle: Document.from_dict({"tags": ["Tag", "tag", "TAG", "Other", "other"]}).clean_and_trim() -> ["Tag", "Other"];
    // {"tags": ["ß", "SS", "x"], "categories": ["ﬁ", "FI", "Fi"]} -> ["ß", "x"] and ["ﬁ"];
    // {"tags": ["İ", "i\u0307", "I"]} -> ["İ", "I"]
    for (given, expected) in [
        (
            &["Tag", "tag", "TAG", "Other", "other"][..],
            &["Tag", "Other"][..],
        ),
        (&["ß", "SS", "x"], &["ß", "x"]),
        (&["ﬁ", "FI", "Fi"], &["ﬁ"]),
        (&["İ", "i\u{307}", "I"], &["İ", "I"]),
    ] {
        let mut document = Document::new();
        document.tags = Some(strings(given));
        document.clean_and_trim().unwrap();
        assert_eq!(document.tags, Some(strings(expected)), "{given:?}");
    }
}
