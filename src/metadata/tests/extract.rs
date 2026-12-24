use super::*;

fn run_extract(html: &str, date_config: Option<&DateParams>) -> Document {
    let mut tree = parse(html);
    let root = tree.root();
    extract_metadata(
        &mut tree,
        root,
        None,
        date_config,
        false,
        &HashSet::new(),
        &Call::default(),
    )
    .unwrap()
}

#[test]
fn extract_metadata_sets_filedate_from_max_date() {
    let config = DateParams {
        original_date: true,
        extensive_search: false,
        max_date: Some("2024-01-31".to_owned()),
    };
    // oracle: extract_metadata(tree, date_config={"max_date": "2024-01-31", ...}).filedate
    let document = run_extract("<html><head></head><body></body></html>", Some(&config));
    assert_eq!(document.filedate.as_deref(), Some("2024-01-31"));
}

#[test]
fn extract_metadata_without_date_config_takes_today_utc() {
    // D-15: without a date config, max_date is today's UTC date, and filedate is that date
    let before = today_utc();
    let document = run_extract("<html><head></head><body></body></html>", None);
    let after = today_utc();
    let filedate = document.filedate.unwrap();
    assert!(filedate == before || filedate == after, "{filedate}");
}

#[test]
fn extract_metadata_stops_on_cancellation() {
    let token = CancelToken::new();
    token.cancel();
    let mut tree =
        parse(r#"<html><head><script type="application/ld+json">{}</script></head></html>"#);
    let root = tree.root();
    let call = Call::default().cancel(&token);
    assert_eq!(
        extract_metadata(&mut tree, root, None, None, false, &HashSet::new(), &call).err(),
        Some(ExtractError::Cancelled)
    );
}

#[test]
fn extract_metadata_stops_inside_the_json_readers() {
    // The JSON-LD reader makes checks of its own; a trip there must end the call at that check,
    // so the sweep fails if the Stop arm swallows the error and a later reader checks again.
    let article = r#"{"@context":"https://schema.org","@type":"Article","headline":"A","author":{"name":"Jane Doe"}}"#;
    let total = assert_every_check_stops(|call| {
        let mut tree = scripts_page(&[article]);
        let root = tree.root();
        extract_metadata(&mut tree, root, None, None, false, &HashSet::new(), call)
    });
    assert!(total >= 2, "checks of the run: {total}");
}

#[test]
fn url_base_comes_from_meta_elements_only() {
    // oracle: extract_url(parse_document(html), None): the `link` with a `content` and an og: name is not a meta
    assert_eq!(
        url_of(
            r#"<link name="og:x" content="https://bad.example/a"><meta property="og:url" content="https://good.example/b"><link rel="canonical" href="/p">"#,
            None
        )
        .as_deref(),
        Some("https://good.example/p")
    );
}

#[test]
fn title_after_closing_html() {
    // oracle: scripts/oracle.sh 'extract_metadata(load_html(page)).title' gives 'Big Title' (lxml 6.1.3,
    // libxml2 2.14.6): the h1 after the closing html sits in a second document-level html, which the
    // title xpaths reach
    let html =
        r#"<html><head></head><body><p>x</p></body></html><h1 class="post-title">Big Title</h1>"#;
    let mut tree = crate::utils::load_html(
        crate::utils::HtmlInput::Str(html),
        crate::settings::MAX_FILE_SIZE,
        &ParseLimits::default(),
        &Call::default(),
    )
    .unwrap();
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
    assert_eq!(document.title.as_deref(), Some("Big Title"));
}
