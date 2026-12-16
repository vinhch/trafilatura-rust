use super::*;

fn load(html: &str) -> Result<Tree, ExtractError> {
    load_html(
        HtmlInput::Str(html),
        SIZE,
        &ParseLimits::default(),
        &Call::default(),
    )
}

#[test]
fn load_html_rejects_input_over_the_input_cap() {
    // deviation: D-11
    let page = "<html><body><p>a</p><p>b</p></body></html>";
    let len = page.len();
    let call = Call::default();
    assert!(load_html(HtmlInput::Str(page), SIZE, &capped(len), &call).is_ok());
    assert!(load_html(HtmlInput::Bytes(page.as_bytes()), SIZE, &capped(len), &call).is_ok());
    for input in [HtmlInput::Str(page), HtmlInput::Bytes(page.as_bytes())] {
        assert!(matches!(
            load_html(input, SIZE, &capped(len - 1), &call),
            Err(ExtractError::Rejected(Rejection::InputTooLarge(
                InputLimit::MaxInputBytes
            )))
        ));
    }
    let unlimited = ParseLimits {
        max_input_bytes: None,
        ..ParseLimits::default()
    };
    assert!(load_html(HtmlInput::Str(page), SIZE, &unlimited, &call).is_ok());
}

#[test]
fn default_input_cap_is_64_mib() {
    assert_eq!(DEFAULT_MAX_INPUT_BYTES, 64 * 1024 * 1024);
    assert_eq!(
        ParseLimits::default().max_input_bytes,
        Some(DEFAULT_MAX_INPUT_BYTES)
    );
}

fn repaired(html: &str) -> String {
    let beginning = pystr::lower(&html.chars().take(50).collect::<String>());
    repair_faulty_html(html, &beginning).into_owned()
}

#[test]
fn patterns_compile() {
    assert!(DOCTYPE_TAG.is_some());
    assert!(FAULTY_HTML.is_some());
    assert!(INVALID_XML_CHARS.is_some());
}

fn encoding_case(name: &str) -> &'static EncodingCase {
    ENCODING_CASES
        .iter()
        .find(|case| case.name == name)
        .unwrap_or_else(|| panic!("no encoding case {name}"))
}

#[test]
fn test_input_detect_encoding() {
    assert_eq!(detect_encoding("高山云雾出好茶".as_bytes()), ["utf-8"]);
    for name in ["gb18030", "gb18030_x1000"] {
        let guessed = detect_encoding(encoding_case(name).input);
        assert!(guessed.iter().any(|guess| guess == "gb18030"), "{name}");
    }
}

/// Inputs whose result differs from charset_normalizer 3.5.3, with the deviation that records them.
// deviation: D-35
const ENCODING_ACCEPTED: &[(&str, &str)] = &[("retry_whole", "D-35")];

#[test]
fn detect_encoding_matches_charset_normalizer() {
    let accepted_names: Vec<&str> = ENCODING_ACCEPTED.iter().map(|(name, _)| *name).collect();
    for name in &accepted_names {
        assert!(
            ENCODING_CASES.iter().any(|case| case.name == *name),
            "accepted name {name} matches no case"
        );
    }
    let failures: Vec<String> = ENCODING_CASES
        .iter()
        .filter_map(|case| {
            let guesses = detect_encoding(case.input);
            let decoded = decode_file(case.input, MAX_FILE_SIZE);
            let mut problems = Vec::new();
            if guesses != case.guesses {
                problems.push(format!("guesses {guesses:?}, oracle {:?}", case.guesses));
            }
            if decoded != case.decoded {
                problems.push("decoded text differs".to_owned());
            }
            match (problems.is_empty(), accepted_names.contains(&case.name)) {
                (false, false) => Some(format!("{}: {}", case.name, problems.join("; "))),
                (true, true) => Some(format!("{}: stale accepted entry", case.name)),
                _ => None,
            }
        })
        .collect();
    assert!(failures.is_empty(), "{failures:#?}");
}

#[test]
fn test_input_is_dubious_html() {
    assert!(is_dubious_html("This is a string."));
    assert!(!is_dubious_html("<html>"));
}

#[test]
fn test_repair_faulty_html() {
    assert_eq!(
        repaired("<!DOCTYPE html PUBLIC />\n<html></html>"),
        "\n<html></html>"
    );
    assert_eq!(repaired("<html>\n</html>"), "<html>\n</html>");
    assert_eq!(repaired("<html/>\n</html>"), "<html>\n</html>");
    assert_eq!(
        repaired("<!DOCTYPE html>\n<html lang=\"en-US\"/>\n<head/>\n<body/>\n</html>"),
        "<!DOCTYPE html>\n<html lang=\"en-US\">\n<head/>\n<body/>\n</html>"
    );
    // Upstream appends a newline to a doctype-led page that has none.
    assert_eq!(
        repaired("<!DOCTYPE html><html><head></head><body>Foo <br/> Bar</body></html>"),
        "<!DOCTYPE html><html><head></head><body>Foo <br/> Bar</body></html>\n"
    );
}

#[test]
fn test_repair_strips_xml_invalid_chars() {
    let page = "<html><body><p>a\u{0}b\u{1d}c\u{fffe}\u{ffff}d</p>\t<p>keep\tme</p></body></html>";
    assert_eq!(
        repaired(page),
        "<html><body><p>abcd</p>\t<p>keep\tme</p></body></html>"
    );
}

#[test]
fn has_invalid_xml_char_matches_the_regex() {
    let regex = INVALID_XML_CHARS.as_ref().expect("pattern compiles");
    for c in (0..=0xFFFF)
        .chain([0x10000, 0x10FFFF])
        .filter_map(char::from_u32)
    {
        let text = format!("a{c}b");
        assert_eq!(has_invalid_xml_char(&text), regex.is_match(&text), "{c:?}");
    }
}

#[test]
fn test_invalid_charref_pattern() {
    let regex = INVALID_XML_CHARS.as_ref().expect("pattern compiles");
    for codepoint in (0..0x10020).filter_map(char::from_u32).map(u32::from) {
        let character = char::from_u32(codepoint).expect("filtered");
        let expected = regex.is_match(&character.to_string());
        for reference in [
            format!("&#{codepoint};"),
            format!("&#{codepoint:07};"),
            format!("&#x{codepoint:x};"),
            format!("&#x{codepoint:X};"),
            format!("&#x{codepoint:07x};"),
            format!("&#{codepoint}"),
            format!("&#x{codepoint:x}"),
        ] {
            assert_eq!(
                strip_invalid_xml_charrefs(&reference).is_empty(),
                expected,
                "{reference}"
            );
        }
    }
    // valid references and following text are left alone
    let mixed = "&#9;&#10;&#13;&#32;&#039;&#x1F600;&#123;&#x10000;&#xFFFF0;&#1x";
    assert_eq!(
        strip_invalid_xml_charrefs(mixed),
        "&#9;&#10;&#13;&#32;&#039;&#x1F600;&#123;&#x10000;&#xFFFF0;x"
    );
}

#[test]
fn strip_invalid_xml_charrefs_borrows_when_nothing_matches() {
    for html in ["no reference", "&#10;&#x1F600;", "&#&#", "&#12345", "&#x"] {
        assert!(
            matches!(strip_invalid_xml_charrefs(html), Cow::Borrowed(_)),
            "{html}"
        );
    }
    assert_eq!(strip_invalid_xml_charrefs("a&#&#1;b"), "a&#b");
}

#[test]
fn repair_faulty_html_borrows_a_clean_doctype_page() {
    let page = "<!DOCTYPE html>\n<html></html>";
    let repaired = repair_faulty_html(page, "<!doctype html>\n<html></html>");
    assert!(matches!(repaired, Cow::Borrowed(_)));
    assert_eq!(repaired, page);
}

#[test]
fn test_input_load_html() {
    assert!(load("<html><body>ÄÖÜ</body></html>").is_ok());
    assert!(load_bytes(b"<html><body>\x2f\x2e\x9f</body></html>").is_ok());
    let latin1: Vec<u8> = "<html><body>\u{2f}\u{2e}\u{9f}</body></html>"
        .chars()
        .map(|c| u8::try_from(u32::from(c)).unwrap())
        .collect();
    assert!(load_bytes(&latin1).is_ok());
}

#[test]
fn load_html_rejects_dubious_single_block() {
    assert_eq!(
        load("<p>x</p>").unwrap_err(),
        ExtractError::Rejected(Rejection::EmptyTree)
    );
    // lxml returns the lone wrapper element, whose one child is still below the threshold.
    assert!(load("<div><p>x</p></div>").is_err());
    assert!(load("<div><p>x</p><p>y</p></div>").is_ok());
    assert!(load("<p>x</p><p>y</p>").is_ok());
}

#[test]
fn load_html_counts_ins_del_noscript_as_inline() {
    // lxml 6 (libxml2) gives `len == 1` for each of these, so they are rejected like `t <b>a</b>`;
    // a real block element makes the implied `p` a second child.
    for html in [
        "t <ins>a</ins>",
        "t <del>a</del>",
        "t <noscript>a</noscript>",
    ] {
        assert_eq!(
            load(html).unwrap_err(),
            ExtractError::Rejected(Rejection::EmptyTree),
            "{html}"
        );
    }
    // oracle: upstream load_html("t <div>a</div>") is None: the root div holds one child element
    assert!(load("t <div>a</div>").is_err());
}

#[test]
fn load_html_rejects_blank() {
    for blank in ["", "  \n"] {
        assert_eq!(
            load(blank).unwrap_err(),
            ExtractError::Rejected(Rejection::EmptyTree)
        );
    }
}

#[test]
fn decode_utf8_borrows() {
    assert!(matches!(
        decode_file(b"<html>\xc3\xa4</html>", SIZE),
        Cow::Borrowed("<html>\u{e4}</html>")
    ));
}

#[test]
fn decode_keeps_bom() {
    assert!(decode_file(b"\xef\xbb\xbf<html>", SIZE).starts_with('\u{feff}'));
}

#[test]
fn load_html_full_document_ignores_synthetic_head() {
    for page in [
        "<!DOCTYPE foo><p>x</p>",
        "<!DOCTYPE foo><p>x</p><p>y</p>",
        "<!DOCTYPE foo>text",
    ] {
        assert!(load(page).is_err(), "{page}");
    }
    let late_html = format!("{}<html><body><p>x</p></body></html>", " ".repeat(60));
    assert!(load(&late_html).is_err());
}

#[test]
fn load_html_leading_text_does_not_count_as_a_child() {
    // oracle: upstream load_html("text <p>a</p>") and load_html("x<div><p>a</p><p>b</p></div>") are None:
    // the root holds one child element, so the leading text adds no child
    assert!(load("text <p>a</p>").is_err());
    assert!(load("x<div><p>a</p><p>b</p></div>").is_err());
    assert!(load("hello <b>x</b> <i>y</i>").is_ok());
    assert!(load("hello <b>x</b>").is_err());
    assert!(load("just text").is_err());
}

fn load_html_with(bytes: &[u8], trip: &crate::cancel::CheckTrip) -> Result<Tree, ExtractError> {
    load_html(
        HtmlInput::Bytes(bytes),
        SIZE,
        &ParseLimits::default(),
        &Call::default().trip(trip),
    )
}

fn never_fails(calls: &mut usize) -> impl FnMut() -> Result<(), Infallible> {
    move || {
        *calls += 1;
        Ok(())
    }
}

/// The guesses `decode_with` tries for `bytes`: up to and including the first strict success, or all.
fn guesses_tried(bytes: &[u8]) -> usize {
    let guesses = detect_encoding(bytes);
    guesses
        .iter()
        .position(|name| decode(bytes, name, Errors::Strict).is_ok())
        .map_or(guesses.len(), |at| at + 1)
}

/// The checks `load_html` makes on `bytes` before `parse_document` runs.
fn pre_parse_checks(bytes: &[u8]) -> usize {
    let trip = crate::cancel::CheckTrip::counting();
    load_html_with(bytes, &trip).unwrap();
    let text = decode_file(bytes, SIZE);
    let beginning = pystr::lower(&text.chars().take(50).collect::<String>());
    let html = repair_faulty_html(&text, &beginning);
    let parse_trip = crate::cancel::CheckTrip::counting();
    parse_document(
        &html,
        &ParseLimits::default(),
        &Call::default().trip(&parse_trip),
    )
    .unwrap();
    trip.checks() - parse_trip.checks()
}

#[test]
fn non_utf8_detection_checks_between_passes() {
    let large = encoding_case("retry_whole").input;
    let small = encoding_case("cp1252_short").input;
    assert!(large.len() > 10_000 && small.len() < 10_000);
    let (head, tail) = (&large[..5000], &large[large.len() - 5000..]);
    assert!(from_bytes(&[head, tail].concat()).is_empty()); // precondition
    let mut calls = 0;
    detect_encoding_with(large, &mut never_fails(&mut calls)).unwrap();
    assert_eq!(calls, 2); // sample pass, then the whole-input pass
    let mut calls = 0;
    detect_encoding_with(small, &mut never_fails(&mut calls)).unwrap();
    assert_eq!(calls, 1);
}

#[test]
fn decode_guesses_check_between_guesses() {
    let bytes = encoding_case("undefined_byte_outside_sample").input;
    let guesses = detect_encoding(bytes);
    let mut calls = 0;
    decode_with(bytes, &guesses, &mut never_fails(&mut calls)).unwrap();
    assert_eq!(calls, guesses_tried(bytes));
    assert!(calls >= 2);
    let mut calls = 0;
    let stopped = decode_with(bytes, &guesses, &mut || {
        calls += 1;
        if calls == 2 {
            Err(ExtractError::Cancelled)
        } else {
            Ok(())
        }
    });
    assert_eq!(stopped.unwrap_err(), ExtractError::Cancelled);
    assert_eq!(calls, 2);
}

#[test]
fn small_non_utf8_input_checks_before_parse() {
    let page = "<html><body><p>Le café, la crème brûlée et l'été à Zürich: ça va très bien.</p><p>Le café est prêt.</p></body></html>";
    let small: Vec<u8> = page.chars().map(|c| c as u8).collect(); // latin-1 bytes
    let small = small.as_slice();
    assert!(!detect_encoding(small).is_empty());
    let n = pre_parse_checks(small);
    assert_eq!(n, 1 + guesses_tried(small) + 1);
    let trip = crate::cancel::CheckTrip::at(n);
    assert_eq!(
        load_html_with(small, &trip).unwrap_err(),
        ExtractError::Cancelled
    );
    assert_eq!(trip.checks(), n);
}

#[test]
fn utf8_input_checks_once_before_repair() {
    assert_eq!(pre_parse_checks(b"<html><p>a</p></html>"), 1);
}
