mod emitter;
mod fromstring;
mod limits;
mod reader;
mod rules;
#[cfg(feature = "rusty_xml")]
mod sax;
mod tables;
mod text_lengths;

use super::*;
use crate::error::{Rejection, TreeLimit};

fn limited(max: usize) -> ParseLimits {
    ParseLimits {
        max_nodes: Some(max),
        ..ParseLimits::default()
    }
}

fn attrs(count: usize) -> String {
    (0..count).map(|i| format!(" a{i}")).collect()
}

/// `<x a0 a1 … a{count-1}>`, every name distinct.
fn tag(count: usize) -> String {
    format!("<x{}>", attrs(count))
}

/// `<{name} a0 .. a998 u{unique}>`: 1,000 attributes, the last one distinct per `unique`, so no two
/// tags of one name carry the same attributes.
fn heavy_tag(name: &str, unique: usize) -> String {
    format!("<{name}{} u{unique}>", attrs(MAX_TAG_ATTRIBUTES - 1))
}

const TOO_LARGE: ExtractError =
    ExtractError::Rejected(Rejection::TreeTooLarge(TreeLimit::MaxNodes));
