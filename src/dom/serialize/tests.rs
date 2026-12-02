//! The serializer's void list against the generated element table.

use super::{VOID_ELEMENTS, uri_escape};
use crate::dom::parse::tables::HTML40_ELEMENT_TABLE;

#[test]
fn void_elements_are_the_empty_elements_of_the_table() {
    let mut empty: Vec<&str> = HTML40_ELEMENT_TABLE
        .iter()
        .filter(|(_, desc)| desc.empty)
        .map(|(name, _)| *name)
        .collect();
    let mut void = VOID_ELEMENTS.to_vec();
    empty.sort_unstable();
    void.sort_unstable();
    assert_eq!(void, empty);
}

#[test]
fn uri_escape_matches_percent_encoding() {
    assert_eq!(uri_escape("a b\u{e9}\u{7f}\x01/?#"), "a%20b%C3%A9%7F%01/?#");
    assert_eq!(uri_escape(" \t\r\nx"), "x");
    for code in 0u32..=0xFF {
        let Some(ch) = char::from_u32(code) else {
            continue;
        };
        let mut utf8 = [0u8; 4];
        let mut expected = String::from("a");
        for &byte in ch.encode_utf8(&mut utf8).as_bytes() {
            if matches!(byte, 0x21..=0x7E) {
                expected.push(char::from(byte));
            } else {
                expected.push_str(&format!("%{byte:02X}"));
            }
        }
        assert_eq!(uri_escape(&format!("a{ch}")), expected, "U+{code:04X}");
    }
}
