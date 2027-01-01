use std::thread;

use super::*;

mod batch;
mod large_items;
#[cfg(feature = "rusty_xml")]
mod rusty_xml;
pub(crate) mod stack;
use crate::baseline;
use crate::cancel::CancelToken;
use crate::dom::ParseLimits;
use crate::error::{InputLimit, MissingFields, Rejection, TreeLimit};
use crate::settings::{
    self, DEFAULT_MAX_INPUT_BYTES, DEFAULT_MAX_NODES, DEFAULT_MAX_OUTPUT_BYTES, today_utc,
};
use crate::utils::HtmlInput;

const PAGE: &str = concat!(
    "<html><head><title>T</title></head><body><article><h2>Heading</h2>",
    "<p>First paragraph with <b>bold</b> words and a <a href=\"x\">link</a> inside a longer sentence ",
    "that reads like prose.</p>",
    "<p>Second paragraph says something else entirely, so the page has two distinct blocks of text ",
    "to keep.</p></article></body></html>"
);

const FIRST: &str =
    "First paragraph with bold words and a link inside a longer sentence that reads like prose.";
const SECOND: &str = "Second paragraph says something else entirely, so the page has two distinct blocks of text to keep.";

fn rejected(rejection: Rejection) -> Result<String, ExtractError> {
    Err(ExtractError::Rejected(rejection))
}

fn text_of(extractor: &Extractor) -> String {
    extractor
        .extract(&Input::text(PAGE), &Call::default())
        .unwrap()
}

#[test]
fn default_options_run_slow_mode() {
    // upstream's `test_formatting` keeps this link text, which only the fallbacks do
    let page = r#"<html><body><p><a href="">Link text</a></p></body></html>"#;
    let text = |options: Options| {
        let config = settings::Config {
            min_output_size: 0,
            min_extracted_size: 0,
            ..settings::Config::default()
        };
        options
            .config(config)
            .build()
            .extract(&Input::text(page), &Call::default())
    };
    assert_eq!(text(Options::new()), text(Options::new().fast(false)));
    assert_eq!(text(Options::new()).as_deref(), Ok("Link text"));
    assert_ne!(text(Options::new()), text(Options::new().fast(true)));
}

#[test]
fn default_formats_per_entry_point() {
    let extractor = Options::new().fast(true).build();
    // oracle: extract(PAGE, fast=True)
    assert_eq!(text_of(&extractor), format!("Heading\n{FIRST}\n{SECOND}"));

    let document = extractor
        .bare_extraction(&Input::text(PAGE), &Call::default())
        .unwrap();
    // oracle: bare_extraction(PAGE, fast=True).text
    assert_eq!(
        document.text.as_deref(),
        Some(format!("Heading\n{FIRST}\n{SECOND}").as_str())
    );
    // oracle: bare_extraction(PAGE, fast=True).comments
    assert_eq!(document.comments.as_deref(), Some(""));
    // oracle: bare_extraction(PAGE, fast=True).raw_text
    assert_eq!(document.raw_text, document.text);
}

#[test]
fn explicit_format_applies_to_both() {
    let extractor = Options::new().fast(true).format(Format::Markdown).build();
    // oracle: extract(PAGE, fast=True, output_format="markdown")
    assert_eq!(
        text_of(&extractor),
        format!(
            "## Heading\n\n{}\n\n{SECOND}",
            FIRST.replace("with bold", "with **bold**")
        )
    );

    let document = extractor
        .bare_extraction(&Input::text(PAGE), &Call::default())
        .unwrap();
    // oracle: bare_extraction(PAGE, fast=True, output_format="markdown")
    assert_eq!(document.text, None);
    assert_eq!(document.comments, None);
    assert_eq!(
        document.raw_text.as_deref(),
        Some(
            "Heading First paragraph with  bold  words and a link inside a longer sentence that \
             reads like prose. Second paragraph says something else entirely, so the page has two \
             distinct blocks of text to keep."
        )
    );

    let html = Options::new().fast(true).format(Format::Html).build();
    // oracle: extract(PAGE, fast=True, output_format="html")
    assert_eq!(
        text_of(&html),
        format!(
            "<html>\n  <body>\n    <h2>Heading</h2>\n    <p>{FIRST}</p>\n    <p>{SECOND}</p>\n  </body>\n</html>"
        )
    );

    // oracle: extract(PAGE, fast=True, output_format="python") raises ValueError
    let python = Options::new().fast(true).format(Format::Python).build();
    assert_eq!(
        python.extract(&Input::text(PAGE), &Call::default()),
        rejected(Rejection::InvalidValue)
    );
    let document = python
        .bare_extraction(&Input::text(PAGE), &Call::default())
        .unwrap();
    assert!(document.text.is_some());
}

#[test]
fn markdown_implies_formatting() {
    let bold = "First paragraph with **bold** words";
    let markdown = Options::new().fast(true).format(Format::Markdown).build();
    assert!(text_of(&markdown).contains(bold));

    // oracle: extract(PAGE, fast=True, output_format="markdown", include_formatting=False)
    let plain = Options::new()
        .fast(true)
        .format(Format::Markdown)
        .formatting(false)
        .build();
    assert!(!text_of(&plain).contains("**"));
    assert!(text_of(&plain).contains(&format!("{FIRST}\n")));

    // oracle: extract(PAGE, fast=True, include_formatting=True)
    let txt = Options::new().fast(true).formatting(true).build();
    assert!(text_of(&txt).starts_with("## Heading\n\n"));
    assert!(text_of(&txt).contains(bold));

    // oracle: extract(PAGE, fast=True, output_format="markdown", include_links=True)
    let links = Options::new()
        .fast(true)
        .format(Format::Markdown)
        .links(true)
        .build();
    assert!(text_of(&links).contains("a [link](x) inside"));
}

fn linked_page(label: &str) -> String {
    format!(
        "<html><head><title>{label}</title></head><body><article><p>Page {label} has a paragraph \
         with a <a href=\"x\">relative link</a> in the middle of a sentence long enough to be \
         kept as the main text of the page.</p><p>The second paragraph of page {label} adds more \
         words, so the page is not rejected as too short.</p></article></body></html>"
    )
}

#[test]
fn extractor_is_reusable_across_urls_and_threads() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<Extractor>();
    assert_send_sync::<Options>();
    assert_send_sync::<Document>();

    let build = || {
        Options::new()
            .fast(true)
            .links(true)
            .format(Format::Markdown)
            .build()
    };
    let shared = build();
    let results: Vec<(usize, String)> = thread::scope(|scope| {
        // Every thread starts before the first join, so the eight run concurrently.
        let mut handles = Vec::with_capacity(8);
        for index in 0..8 {
            let shared = &shared;
            handles.push(scope.spawn(move || {
                let page = linked_page(&format!("p{index}"));
                let url = format!("https://site{index}.example/d/");
                let input = Input::text(&page).url(&url);
                let reused = shared.extract(&input, &Call::default()).unwrap();
                let fresh = build().extract(&input, &Call::default()).unwrap();
                assert_eq!(reused, fresh);
                (index, reused)
            }));
        }
        handles
            .into_iter()
            .map(|handle| handle.join().unwrap())
            .collect()
    });
    // oracle: extract(linked_page(f"p{index}"), url=f"https://site{index}.example/d/", fast=True,
    // output_format="markdown", include_links=True) holds
    // `[relative link](https://site{index}.example/d/x)`
    for (index, text) in &results {
        assert!(
            text.contains(&format!("[relative link](https://site{index}.example/d/x)")),
            "{index}: {text}"
        );
    }

    // oracle: extract(linked_page("p0"), url="https://a.example/d/", fast=True, output_format="markdown", include_links=True)
    let page = linked_page("p0");
    let without = shared
        .extract(&Input::text(&page), &Call::default())
        .unwrap();
    let with = shared
        .extract(
            &Input::text(&page).url("https://a.example/d/"),
            &Call::default(),
        )
        .unwrap();
    assert_ne!(with, without);
    assert!(without.contains("[relative link](x)"), "{without}");
    assert!(
        with.contains("[relative link](https://a.example/d/x)"),
        "{with}"
    );
    // the URL of one call leaves the shared options alone
    assert_eq!(
        shared
            .extract(&Input::text(&page), &Call::default())
            .unwrap(),
        without
    );
}

#[test]
fn html2txt_public_matches_internal() {
    for clean in [true, false] {
        let public = html2txt(&Input::text(PAGE), clean, &Call::default()).unwrap();
        let internal = baseline::html2txt(
            HtmlInput::Str(PAGE),
            clean,
            &ParseLimits::default(),
            &Call::default(),
        )
        .unwrap();
        // oracle: html2txt(PAGE), html2txt(PAGE, clean=False)
        assert_eq!(public, format!("Heading {FIRST} {SECOND}"));
        assert_eq!(public, internal);
    }
    let bytes = html2txt(&Input::bytes(PAGE.as_bytes()), true, &Call::default()).unwrap();
    assert_eq!(
        bytes,
        html2txt(&Input::text(PAGE), true, &Call::default()).unwrap()
    );
    // oracle: html2txt("")
    assert_eq!(
        html2txt(&Input::text(""), true, &Call::default()),
        Ok(String::new())
    );

    let token = CancelToken::new();
    token.cancel();
    assert_eq!(
        html2txt(&Input::text(PAGE), true, &Call::default().cancel(&token)),
        Err(ExtractError::Cancelled)
    );
}

#[test]
fn max_nodes_option_reaches_parse() {
    let page = format!(
        "<html><body>{}</body></html>",
        "<p>some text in a paragraph</p>".repeat(20)
    );
    let limited = Options::new().fast(true).max_nodes(Some(5)).build();
    assert_eq!(
        limited.extract(&Input::text(&page), &Call::default()),
        rejected(Rejection::TreeTooLarge(TreeLimit::MaxNodes))
    );
    assert_eq!(
        limited
            .bare_extraction(&Input::text(&page), &Call::default())
            .unwrap_err(),
        ExtractError::Rejected(Rejection::TreeTooLarge(TreeLimit::MaxNodes))
    );
    assert!(
        Options::new()
            .fast(true)
            .max_nodes(None)
            .build()
            .extract(&Input::text(&page), &Call::default())
            .is_ok()
    );
    assert!(
        Options::new()
            .fast(true)
            .build()
            .extract(&Input::text(&page), &Call::default())
            .is_ok()
    );
}

#[test]
fn max_input_bytes_option_reaches_load() {
    let page = format!(
        "<html><body>{}</body></html>",
        "<p>some text in a paragraph</p>".repeat(20)
    );
    let limited = Options::new().fast(true).max_input_bytes(Some(10)).build();
    let too_large = rejected(Rejection::InputTooLarge(InputLimit::MaxInputBytes));
    assert_eq!(
        limited.extract(&Input::text(&page), &Call::default()),
        too_large
    );
    assert_eq!(
        limited
            .bare_extraction(&Input::text(&page), &Call::default())
            .unwrap_err(),
        ExtractError::Rejected(Rejection::InputTooLarge(InputLimit::MaxInputBytes))
    );
    let unlimited = Options::new().fast(true).max_input_bytes(None).build();
    assert_eq!(
        unlimited.extract(&Input::text(&page), &Call::default()),
        Options::new()
            .fast(true)
            .build()
            .extract(&Input::text(&page), &Call::default())
    );
}

// oracle: none; D-34 limits the bytes of an output walk, which upstream does not
#[test]
fn max_output_bytes_option_reaches_every_text_walk() {
    let limited = |format| {
        Options::new()
            .fast(true)
            .format(format)
            .max_output_bytes(Some(10))
            .build()
    };
    for format in [Format::Txt, Format::Markdown, Format::Json, Format::Csv] {
        assert_eq!(
            limited(format).extract(&Input::text(PAGE), &Call::default()),
            rejected(Rejection::OutputTooLarge),
            "{format:?}"
        );
    }
    assert_eq!(
        Options::new()
            .fast(true)
            .max_output_bytes(Some(10))
            .build()
            .bare_extraction(&Input::text(PAGE), &Call::default())
            .unwrap_err(),
        ExtractError::Rejected(Rejection::OutputTooLarge)
    );
    // the XML and HTML outputs build no text walk
    for format in [Format::Xml, Format::Html] {
        assert!(
            limited(format)
                .extract(&Input::text(PAGE), &Call::default())
                .is_ok(),
            "{format:?}"
        );
    }
    let unlimited = Options::new().fast(true).max_output_bytes(None).build();
    assert_eq!(
        text_of(&unlimited),
        text_of(&Options::new().fast(true).build())
    );
    assert_eq!(
        Options::new().fast(true).build().text.max_output_bytes,
        Some(DEFAULT_MAX_OUTPUT_BYTES)
    );
}

#[test]
fn options_reach_the_extractor() {
    let options = Options::new()
        .fast(true)
        .focus(Focus::Precision)
        .comments(false)
        .links(true)
        .images(true)
        .tables(false)
        .target_language("de")
        .config(Config {
            min_output_size: 7,
            ..Config::default()
        })
        .build();
    for settings in [&options.text, &options.document] {
        assert_eq!(settings.focus, Focus::Precision);
        assert!(!settings.comments);
        assert!(settings.links);
        assert!(settings.images);
        assert!(!settings.tables);
        assert_eq!(settings.lang.as_deref(), Some("de"));
        assert_eq!(settings.min_output_size, 7);
        assert_eq!(settings.url, None);
    }
    assert_eq!(options.text.format, settings::Format::Txt);
    assert_eq!(options.document.format, settings::Format::Python);

    let defaults = Options::default().build();
    assert_eq!(defaults.text.focus, Focus::Balanced);
    assert!(defaults.text.comments);
    assert!(!defaults.text.links && !defaults.text.images && defaults.text.tables);
    assert_eq!(defaults.limits.max_nodes, Some(DEFAULT_MAX_NODES));
    assert_eq!(
        defaults.limits.max_input_bytes,
        Some(DEFAULT_MAX_INPUT_BYTES)
    );
    assert_eq!(defaults.limits.max_depth, ParseLimits::default().max_depth);

    let recall = Options::new().fast(true).focus(Focus::Recall).build();
    assert_eq!(recall.text.focus, Focus::Recall);
}

#[test]
fn bytes_input_matches_text_and_record_id_leaves_txt_unchanged() {
    let extractor = Options::new().fast(true).build();
    let from_bytes = extractor
        .extract(&Input::bytes(PAGE.as_bytes()), &Call::default())
        .unwrap();
    assert_eq!(from_bytes, text_of(&extractor));
    // the TXT output shows the record id only in its metadata header, so the text is unchanged
    let with_id = extractor
        .extract(&Input::text(PAGE).record_id("r-1"), &Call::default())
        .unwrap();
    assert_eq!(with_id, from_bytes);
}

#[test]
fn rejections_and_cancellation_propagate() {
    let extractor = Options::new().fast(true).build();
    // oracle: core.bare_extraction("", fast=True) is None: load_html("") is None, which raises
    // ValueError inside the function
    assert_eq!(
        extractor.extract(&Input::text(""), &Call::default()),
        rejected(Rejection::EmptyTree)
    );
    let token = CancelToken::new();
    token.cancel();
    assert_eq!(
        extractor.extract(&Input::text(PAGE), &Call::default().cancel(&token)),
        Err(ExtractError::Cancelled)
    );
    assert_eq!(
        extractor
            .bare_extraction(&Input::text(PAGE), &Call::default().cancel(&token))
            .unwrap_err(),
        ExtractError::Cancelled
    );
}

fn paragraph_page(count: usize) -> String {
    format!("<html><body>{}</body></html>", "<p>w</p>".repeat(count))
}

#[test]
fn default_options_reject_a_page_over_the_node_limit() {
    // D-5: html, head and body count too, so 500,000 paragraphs are over the limit.
    let page = paragraph_page(500_000);
    let result = Options::new()
        .fast(true)
        .build()
        .extract(&Input::text(&page), &Call::default());
    assert_eq!(
        result.map(|text| text.len()),
        Err(ExtractError::Rejected(Rejection::TreeTooLarge(
            TreeLimit::MaxNodes
        )))
    );
}

#[test]
fn default_options_accept_a_page_just_under_the_node_limit() {
    let page = paragraph_page(499_000);
    assert!(
        Options::new()
            .fast(true)
            .build()
            .extract(&Input::text(&page), &Call::default())
            .is_ok()
    );
}

#[test]
fn build_drops_script_text() {
    assert!(Options::new().fast(true).build().limits.drop_script_text);
}

#[test]
fn keep_script_text_keeps_the_parse_text() {
    assert!(
        !Options::new()
            .fast(true)
            .keep_script_text(true)
            .build()
            .limits
            .drop_script_text
    );
}

#[test]
fn metadata_keeps_script_text() {
    assert!(
        !Options::new()
            .fast(true)
            .with_metadata(true)
            .build()
            .limits
            .drop_script_text
    );
}

const METADATA_PAGE: &str = concat!(
    "<html><head><title>T</title><meta name=\"author\" content=\"Jane Doe\"/>",
    "<link rel=\"canonical\" href=\"https://example.org/a\"/></head><body><article>",
    "<p>The first paragraph of the page describes the subject in some detail, so that the ",
    "extractor keeps it as the main text of the document.</p>",
    "<p>The second paragraph adds more words to the same subject, so the page is not too short ",
    "to be kept by the extractor.</p></article></body></html>"
);

fn document_of(options: &Options, page: &str, call: &Call<'_>) -> Result<Document, ExtractError> {
    options.build().bare_extraction(&Input::text(page), call)
}

#[test]
fn metadata_option_fills_the_document() {
    let call = Call::default().max_date("2026-10-01");
    let document = document_of(
        &Options::new().fast(true).with_metadata(true),
        METADATA_PAGE,
        &call,
    )
    .unwrap();
    assert_eq!(document.title.as_deref(), Some("T"));
    assert_eq!(document.author.as_deref(), Some("Jane Doe"));
    assert_eq!(document.hostname.as_deref(), Some("example.org"));
    assert_eq!(document.filedate.as_deref(), Some("2026-10-01"));

    let without = document_of(&Options::new().fast(true), METADATA_PAGE, &call).unwrap();
    assert_eq!(without.title, None);
    assert_eq!(without.author, None);
    assert_eq!(without.hostname, None);
    assert_eq!(without.filedate, None);
}

#[test]
fn max_date_is_per_call() {
    let extractor = Options::new().fast(true).with_metadata(true).build();
    let input = Input::text(METADATA_PAGE);
    let earlier = extractor
        .bare_extraction(&input, &Call::default().max_date("2024-01-31"))
        .unwrap();
    let later = extractor
        .bare_extraction(&input, &Call::default().max_date("2026-10-01"))
        .unwrap();
    assert_eq!(earlier.filedate.as_deref(), Some("2024-01-31"));
    assert_eq!(later.filedate.as_deref(), Some("2026-10-01"));
}

#[test]
fn invalid_max_date_is_kept_as_filedate() {
    let call = Call::default().max_date("2026/10/01");
    let document = document_of(
        &Options::new().fast(true).with_metadata(true),
        METADATA_PAGE,
        &call,
    );
    assert_eq!(
        document.map(|document| document.filedate),
        Ok(Some("2026/10/01".to_owned()))
    );
}

#[test]
fn default_max_date_is_today_utc() {
    let before = today_utc();
    let document = document_of(
        &Options::new().fast(true).with_metadata(true),
        METADATA_PAGE,
        &Call::default(),
    )
    .unwrap();
    let after = today_utc();
    let filedate = document.filedate.unwrap();
    assert!(filedate == before || filedate == after, "{filedate}");
}

#[test]
fn url_blacklist_alone_turns_metadata_on() {
    let blocked = Options::new()
        .fast(true)
        .url_blacklist(["https://example.org/a"]);
    assert_eq!(
        document_of(&blocked, METADATA_PAGE, &Call::default()).err(),
        Some(ExtractError::Rejected(Rejection::BlacklistedUrl))
    );
    let other = Options::new()
        .fast(true)
        .url_blacklist(["https://example.org/b"]);
    assert!(document_of(&other, METADATA_PAGE, &Call::default()).is_ok());
}

#[test]
fn only_with_metadata_rejects_a_page_without_date() {
    let options = Options::new().fast(true).only_with_metadata(true);
    let error = document_of(&options, METADATA_PAGE, &Call::default()).err();
    let Some(ExtractError::Rejected(Rejection::MissingMetadata(missing))) = error else {
        panic!("{error:?}");
    };
    assert_eq!(missing, MissingFields::new(true, false, false).unwrap());
    assert_eq!(missing.names().collect::<Vec<_>>(), ["date"]);
}

#[test]
fn only_with_metadata_lists_missing_fields_in_upstream_order() {
    let options = Options::new().fast(true).only_with_metadata(true);
    let page = METADATA_PAGE.replace("<title>T</title>", "");
    let error = document_of(&options, &page, &Call::default()).err();
    assert_eq!(
        error,
        Some(ExtractError::Rejected(Rejection::MissingMetadata(
            MissingFields::new(true, true, false).unwrap()
        )))
    );
    assert_eq!(
        error.map(|error| error.to_string()).as_deref(),
        Some("page rejected: required metadata is missing: date, title")
    );
}

#[test]
fn author_blacklist_drops_the_author() {
    let options = Options::new()
        .fast(true)
        .with_metadata(true)
        .author_blacklist(["Jane Doe"]);
    let document = document_of(&options, METADATA_PAGE, &Call::default()).unwrap();
    assert_eq!(document.author, None);
}

/// The recall revert keeps `script` in the tree, and `handle_forms` compares form text with it.
fn script_after_form_page() -> String {
    format!(
        "<html><head><title>t</title></head><body><form><aside><p>Short aside paragraph here.</p></aside><div>{}</div></form><div>{}</div><script>{}</script></body></html>",
        "Form body sentence with several words in it. ".repeat(8),
        "Outside text that is part of the page as well. ".repeat(3),
        "var a = 1;".repeat(200),
    )
}

#[test]
fn recall_revert_reruns_with_script_text() {
    let page = script_after_form_page();
    // oracle: extract(page, favor_recall=True, fast=True)
    assert_eq!(
        Options::new()
            .fast(true)
            .focus(Focus::Recall)
            .build()
            .extract(&Input::text(&page), &Call::default()),
        Ok(format!(
            "{}\n{}",
            "Form body sentence with several words in it. "
                .repeat(8)
                .trim_end(),
            "Outside text that is part of the page as well. "
                .repeat(3)
                .trim_end()
        ))
    );
}

#[test]
fn forum_thread_keeps_replies_in_place() {
    let op = "The opening post explains the problem in plain sentences so that every reader can follow it. ".repeat(2);
    let cl =
        "A closing paragraph from the original poster sums up what the thread decided in the end. "
            .repeat(2);
    let r1 = "First reply agrees with the opening post and adds one more detail.";
    let r2 = "Second reply disagrees politely and suggests another approach instead.";
    let page = |head: &str| {
        format!(
            "<html><head>{head}</head><body><article><p>{op}</p><div class=\"comments\"><p>{r1}</p><p>{r2}</p></div><p>{cl}</p></article></body></html>"
        )
    };
    let extract = |page: &str| {
        Options::new()
            .fast(true)
            .comments(true)
            .build()
            .extract(&Input::text(page), &Call::default())
    };
    // oracle: extract(page, include_comments=True, fast=True)
    let forum = page(
        r#"<script type="application/ld+json">{"@context":"https://schema.org","@type":"DiscussionForumPosting","headline":"h"}</script>"#,
    );
    assert_eq!(
        extract(&forum),
        Ok(format!("{}\n{r1}\n{r2}\n{}", op.trim_end(), cl.trim_end()))
    );
    assert_eq!(
        extract(&page("")),
        Ok(format!("{}\n{}\n{r1}\n{r2}", op.trim_end(), cl.trim_end()))
    );
}

#[test]
fn public_formats_map_to_settings() {
    for (public, internal) in [
        (Format::Txt, settings::Format::Txt),
        (Format::Markdown, settings::Format::Markdown),
        (Format::Html, settings::Format::Html),
        (Format::Xml, settings::Format::Xml),
        (Format::XmlTei, settings::Format::XmlTei),
        (Format::Json, settings::Format::Json),
        (Format::Csv, settings::Format::Csv),
        (Format::Python, settings::Format::Python),
    ] {
        assert_eq!(settings_format(public), internal);
    }
}

#[test]
fn extract_xmltei_forces_metadata() {
    // The page is not asked for metadata; the TEI format carries its header anyway.
    let xml_tei = Options::new().fast(true).format(Format::XmlTei).build();
    let output = text_of(&xml_tei);
    assert!(output.contains("<teiHeader>"), "{output}");
    assert!(
        output.contains("<title type=\"main\">T</title>"),
        "{output}"
    );
}

/// A page whose only date sits in an untyped `script`, which the default parse drops (D-14).
const SCRIPT_DATE_PAGE: &str = concat!(
    "<html><head><title>Title</title></head><body><article><p>The first paragraph describes the ",
    "subject in some detail, so the extractor keeps it as the main text of the page. A second ",
    "sentence adds more words about the same subject, and a third one closes the paragraph with ",
    "enough length to pass the size check.</p></article>",
    "<script>var meta = {\"datePublished\": \"2014-03-05\"};</script></body></html>"
);

#[test]
fn xmltei_reads_date_from_script_text() {
    // oracle: scripts/oracle.sh 'from trafilatura import extract; page = "<html><head><title>Title</title></head><body><article><p>The first paragraph describes the subject in some detail, so the extractor keeps it as the main text of the page. A second sentence adds more words about the same subject, and a third one closes the paragraph with enough length to pass the size check.</p></article><script>var meta = {\"datePublished\": \"2014-03-05\"};</script></body></html>"; out = extract(page, fast=True, output_format="xmltei", date_extraction_params={"original_date": True, "extensive_search": True, "max_date": "2026-11-06"}); print("\n".join(l for l in out.splitlines() if "date" in l))'
    let output = Options::new()
        .fast(true)
        .format(Format::XmlTei)
        .build()
        .extract(
            &Input::text(SCRIPT_DATE_PAGE),
            &Call::default().max_date("2026-11-06"),
        )
        .unwrap();
    assert!(output.contains("<date>2014-03-05</date>"), "{output}");
}

#[test]
fn metadata_finds_a_date_only_in_script_text() {
    // oracle: scripts/oracle.sh 'from trafilatura import bare_extraction; page = "<html><head><title>Title</title></head><body><article><p>The first paragraph describes the subject in some detail, so the extractor keeps it as the main text of the page. A second sentence adds more words about the same subject, and a third one closes the paragraph with enough length to pass the size check.</p></article><script>var meta = {\"datePublished\": \"2014-03-05\"};</script></body></html>"; doc = bare_extraction(page, fast=True, with_metadata=True, date_extraction_params={"original_date": True, "extensive_search": True, "max_date": "2026-11-06"}); print(doc.date)'
    let document = Options::new()
        .fast(true)
        .with_metadata(true)
        .format(Format::Txt)
        .build()
        .bare_extraction(
            &Input::text(SCRIPT_DATE_PAGE),
            &Call::default().max_date("2026-11-06"),
        )
        .unwrap();
    assert_eq!(document.date.as_deref(), Some("2014-03-05"));
}

#[test]
fn a_decoded_character_xml_cannot_hold_rejects_the_text_formats() {
    // oracle: extract(page, fast=True, output_format=f) raises ValueError for txt, markdown, json and
    // csv and returns for xml, xmltei and html; bare_extraction (python) raises too. With "&amp;#28;"
    // nothing raises
    let page = |reference: &str| PAGE.replace("Heading", &format!("x &amp;{reference} y"));
    for format in [Format::Txt, Format::Markdown, Format::Json, Format::Csv] {
        let extractor = Options::new().fast(true).format(format).build();
        let run = |page: String| extractor.extract(&Input::text(&page), &Call::default());
        assert_eq!(
            run(page("#12;")),
            rejected(Rejection::InvalidValue),
            "{format:?}"
        );
        assert!(run(page("#28;")).is_ok(), "{format:?}");
    }
    for format in [Format::Xml, Format::XmlTei, Format::Html] {
        let extractor = Options::new().fast(true).format(format).build();
        let output = extractor.extract(&Input::text(&page("#12;")), &Call::default());
        assert!(output.is_ok(), "{format:?} {output:?}");
    }
    let python = Options::new().fast(true).format(Format::Python).build();
    let run = |page: String| python.bare_extraction(&Input::text(&page), &Call::default());
    assert_eq!(
        run(page("#12;")).unwrap_err(),
        ExtractError::Rejected(Rejection::InvalidValue)
    );
    assert!(run(page("#28;")).is_ok());
}
