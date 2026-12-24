use std::collections::HashSet;

use super::page::{
    HOSTNAME_REGEX, LICENSE_REGEX, TEXT_LICENSE_REGEX, examine_title_element, extract_metainfo,
};
use super::title::{NON_WORD, TITLE_AFTER_HEADLINE, TITLE_BEFORE_HEADLINE, TITLE_SPLIT};
use super::*;
use crate::cancel::{CancelToken, assert_every_check_stops};
use crate::dom::{ParseLimits, parse_document};
use crate::error::Rejection;
use crate::pyjson::{MAX_JSON_VALUES, dense};

fn parse(html: &str) -> Tree {
    parse_document(html, &ParseLimits::default(), &Call::default()).unwrap()
}

fn page(head: &str) -> Tree {
    parse(&format!("<html><head>{head}</head><body></body></html>"))
}

fn scripts_page(texts: &[&str]) -> Tree {
    let head: String = texts
        .iter()
        .map(|text| format!(r#"<script type="application/ld+json">{text}</script>"#))
        .collect();
    page(&head)
}

fn read_scripts(texts: &[&str]) -> (Document, Result<(), JsonFailure>) {
    let tree = scripts_page(texts);
    let mut document = Document::new();
    let result = extract_meta_json(&tree, tree.root(), &mut document, None, &Call::default());
    (document, result)
}

fn examine_with_backup(head: &str) -> (Document, Option<String>) {
    let tree = page(head);
    examine_meta(&tree, tree.root(), &Call::default()).unwrap()
}

fn examine(head: &str) -> Document {
    examine_with_backup(head).0
}

fn invalid_value() -> ExtractError {
    ExtractError::Rejected(Rejection::InvalidValue)
}

mod extract;
mod head;
mod title;
mod title_author;
mod tree_checks;
mod url_fields;

fn document(head: &str, body: &str) -> Tree {
    parse(&format!(
        "<html><head>{head}</head><body>{body}</body></html>"
    ))
}

fn paragraphs(tree: &Tree, root: NodeId, call: &Call<'_>) -> Result<Vec<NodeId>, ExtractError> {
    collect_nodes(tree, root, call, |node| tree.tag(node) == "p")
}

fn title_of(head: &str, body: &str) -> Option<String> {
    let mut tree = document(head, body);
    let root = tree.root();
    extract_title(&mut tree, root, &Call::default()).unwrap()
}

fn url_of(head: &str, default_url: Option<&str>) -> Option<String> {
    let tree = document(head, "");
    extract_url(&tree, tree.root(), default_url, &Call::default()).unwrap()
}

fn sitename_of(head: &str) -> Option<String> {
    let tree = document(head, "");
    title_hostname(&tree, tree.root(), &Call::default()).unwrap()
}

fn catstags_of(metatype: &str, head: &str, body: &str) -> Vec<String> {
    let mut tree = document(head, body);
    let root = tree.root();
    extract_catstags(metatype, &mut tree, root, &Call::default()).unwrap()
}

fn license_of(body: &str) -> Option<String> {
    let mut tree = document("", body);
    let root = tree.root();
    extract_license(&mut tree, root, &Call::default()).unwrap()
}

fn owned(items: &[&str]) -> Vec<String> {
    items.iter().map(|item| (*item).to_owned()).collect()
}
