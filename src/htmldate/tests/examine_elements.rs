//! Tests of `examine_elements` and `examine_text`: the date read from the first segment of each candidate's text.

use super::super::core::{date_candidates, examine_elements, examine_text_pieces};
use super::super::extractors::try_date_expr_opts;
use super::super::settings::{MAX_SEGMENT_LEN, MIN_SEGMENT_LEN};
use super::super::utils::{Extractor, trim_text};
use super::{parse, search_options};
use crate::cancel::{Call, assert_every_check_stops};
use crate::dom::{NodeId, Tree};
use crate::pystr::compile_py;

/// `examine_text` as upstream states it: the whole text is trimmed, then its first `MAX_SEGMENT_LEN` code points
/// are read.
fn examine_whole_text(text: &str, options: &Extractor) -> Option<String> {
    let text = trim_text(text);
    if text.chars().count() <= MIN_SEGMENT_LEN {
        return None;
    }
    let head: String = text.chars().take(MAX_SEGMENT_LEN).collect();
    let non_digits = compile_py(r"[^@D@]+\n?\z").expect("the pattern compiles");
    let segment = non_digits.replace(&head, "");
    try_date_expr_opts(Some(&segment), options, &Call::default()).expect("not cancelled")
}

/// `examine_elements` as upstream states it: `examine_text` of the whole `text_content` and of the `title`.
fn examine_elements_full_text(
    tree: &Tree,
    elements: &[NodeId],
    options: &Extractor,
) -> Option<String> {
    elements.iter().find_map(|&elem| {
        let content = tree.text_content(elem);
        let title = tree.get(elem, "title").unwrap_or("");
        [content.as_str(), title]
            .into_iter()
            .find_map(|text| examine_whole_text(text, options))
    })
}

#[test]
fn examine_text_pieces_matches_the_whole_text() {
    const TOKENS: &[&str] = &[
        "12.05.2019",
        "2019-05-12",
        "2019",
        "05",
        "1",
        ".",
        "x",
        "é",
        " ",
        "  ",
        "\n",
        "\u{a0}",
        "\u{3000}",
        "\t",
        "by ",
    ];
    let options = search_options();
    let mut state = 0x2545_f491_4f6c_dd1d_u64;
    let mut next = |bound: usize| {
        state = state
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        usize::try_from(state >> 33).expect("fits") % bound
    };
    let mut dated = 0;
    for _ in 0..5_000 {
        let mut text = String::new();
        for _ in 0..next(14) {
            text.push_str(TOKENS[next(TOKENS.len())]);
        }
        let chars: Vec<char> = text.chars().collect();
        let mut pieces = Vec::new();
        let mut from = 0;
        while from < chars.len() {
            let to = (from + 1 + next(9)).min(chars.len());
            pieces.push(chars[from..to].iter().collect::<String>());
            from = to;
        }
        let got = examine_text_pieces(
            pieces.iter().map(String::as_str),
            &options,
            &Call::default(),
        );
        let expected = examine_whole_text(&text, &options);
        dated += usize::from(expected.is_some());
        assert_eq!(got, Ok(expected), "{pieces:?}");
    }
    assert!(dated > 250, "{dated} texts with a date");
}

#[test]
fn examine_text_pieces_reads_no_more_pieces_than_the_segment_needs() {
    // the pulled count is the point: the first segment ends in the 26th "ab" and in the space of the 27th " a"
    for (piece, pulled) in [("ab", 26), (" a", 27)] {
        let count = std::cell::Cell::new(0);
        let pieces = std::iter::repeat_n(piece, 10_000).inspect(|_| count.set(count.get() + 1));
        examine_text_pieces(pieces, &search_options(), &Call::default()).expect("not cancelled");
        assert_eq!(count.get(), pulled, "{piece:?}");
    }
}

#[test]
fn examine_elements_reads_the_first_segment_of_each_text() {
    let long = "x".repeat(60);
    let accented = "é".repeat(41);
    let pages: Vec<(String, Option<&str>)> = vec![
        ("<div>Published 12.05.2019 by admin</div>".into(), None),
        (r#"<div class="date"></div>"#.into(), None),
        (r#"<div class="date">Published 12.05.2019 by admin</div>"#.into(), Some("2019-05-12")),
        (r#"<a class="date" title="12.05.2019 by admin">x</a>"#.into(), Some("2019-05-12")),
        (
            r#"<div class="date"><div class="date">Published 12.05.2019 by admin</div></div>"#.into(),
            Some("2019-05-12"),
        ),
        (
            r#"<div class="date">lorem ipsum dolor<div class="date">sit amet consectetur</div></div>"#.into(),
            None,
        ),
        (
            r#"<div class="date"><b>Publi</b>shed 12.<i>05</i>.2019 by admin</div>"#.into(),
            Some("2019-05-12"),
        ),
        (
            r#"<div class="date">   <b> </b>
             <i>12.05.2019</i> by admin</div>"#
                .into(),
            Some("2019-05-12"),
        ),
        (format!(r#"<div class="date">{long} 12.05.2019</div>"#), None),
        (
            format!(r#"<div class="date">{long}<div class="date">12.05.2019 by admin</div></div>"#),
            Some("2019-05-12"),
        ),
        (
            format!(r#"<div class="date"><div class="date">12.05.2019 by admin</div>{long}</div>"#),
            Some("2019-05-12"),
        ),
        (r#"<div class="date">2019-5</div>"#.into(), None),
        (r#"<div class="date">2019-05</div>"#.into(), Some("2019-05-01")),
        (r#"<div class="date"> 2019-05 </div>"#.into(), Some("2019-05-01")),
        (r#"<div class="date">Publié le 12.05.2019 à Paris</div>"#.into(), Some("2019-05-12")),
        (format!(r#"<div class="date">{accented} 12.05.2019</div>"#), Some("2019-05-12")),
        (format!(r#"<div class="date">{accented}é 12.05.2019</div>"#), None),
        (format!(r#"<div class="date">{accented} 12.05.20195</div>"#), Some("2019-05-12")),
        (format!(r#"<div class="date">{accented} 12.05.2019  <b> </b> 5</div>"#), Some("2019-05-12")),
        (format!(r#"<div class="date">{accented}   12.05.2019</div>"#), Some("2019-05-12")),
        (
            format!(r#"<div class="date" title="{long} 12.05.2019">lorem ipsum dolor sit</div>"#),
            None,
        ),
    ];
    let options = search_options();
    for (html, expected) in &pages {
        let tree = parse(&format!("<div>{html}</div>"));
        let candidates =
            date_candidates(&tree, tree.root(), true, &Call::default()).expect("not cancelled");
        assert_eq!(
            examine_elements(&tree, &candidates, &options, &Call::default()),
            Ok(expected.map(str::to_owned)),
            "{html:?}"
        );
        assert_eq!(
            examine_elements_full_text(&tree, &candidates, &options),
            expected.map(str::to_owned),
            "{html:?}"
        );
    }
}

#[test]
fn examine_elements_skips_zero_and_excessive_candidates() {
    let options = search_options();
    let date_of = |count: usize| {
        let tree = parse(&format!(
            "<div>{}</div>",
            r#"<div class="date">12.05.2019 by admin</div>"#.repeat(count)
        ));
        let candidates =
            date_candidates(&tree, tree.root(), true, &Call::default()).expect("not cancelled");
        examine_elements(&tree, &candidates, &options, &Call::default())
    };
    assert_eq!(date_of(1000), Ok(Some("2019-05-12".to_owned())));
    assert_eq!(date_of(1001), Ok(None));
}

#[test]
fn every_examine_elements_check_stops_the_call() {
    let tree = parse(
        r#"<div><div class="date">lorem ipsum dolor sit amet</div><p class="date" title="consectetur adipiscing elit">x</p></div>"#,
    );
    let candidates =
        date_candidates(&tree, tree.root(), true, &Call::default()).expect("not cancelled");
    let options = Extractor {
        extensive: true,
        ..search_options()
    };
    let total =
        assert_every_check_stops(|call| examine_elements(&tree, &candidates, &options, call));
    assert_eq!(total, 1);
}
