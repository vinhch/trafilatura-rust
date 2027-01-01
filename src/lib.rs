//! Web page main-text and metadata extraction, ported from the Python
//! [trafilatura](https://github.com/adbar/trafilatura) library.
//!
//! The upstream release this crate follows is recorded in `Cargo.toml` under
//! `[package.metadata.upstream]`.
//!
//! [`Options`] holds the settings, with upstream's defaults, and builds an immutable [`Extractor`]
//! that any number of threads share. A call takes an [`Input`] (the page, with its URL and record
//! id) and a [`Call`] that can cancel it or set a deadline. A page upstream rejects gives
//! [`ExtractError::Rejected`].
//!
//! [`Extractor::extract`], [`Extractor::bare_extraction`] and [`html2txt`] run within a 512 KiB
//! stack, debug build included, so a default thread stack is enough; a release that needs more is a
//! breaking change. The workers of [`Extractor::extract_batch`] size their own stack. The
//! `__internals` module is outside this contract.
//!
//! ```
//! use trafilatura_rust::{Call, Extractor, Format, Input, Options};
//!
//! # fn main() -> Result<(), trafilatura_rust::ExtractError> {
//! let html = "<html><body><article><h2>Title</h2>\
//!     <p>A paragraph of the page, with a <a href=\"/more\">link</a> and enough words to keep.</p>\
//!     </article></body></html>";
//! let extractor: Extractor = Options::new().format(Format::Markdown).links(true).build();
//! let input = Input::text(html).url("https://example.org/post");
//! let text = extractor.extract(&input, &Call::default())?;
//! assert!(text.starts_with("## Title"));
//! assert!(text.contains("[link](https://example.org/more)"));
//! # Ok(())
//! # }
//! ```

mod api;
mod baseline;
mod cancel;
mod context;
mod courlan;
mod deduplication;
mod dom;
mod error;
mod external;
mod extraction;
mod html_processing;
mod htmldate;
mod json_metadata;
mod justext_lite;
mod main_extractor;
mod metadata;
mod pydatetime;
mod pyhtml;
mod pyidna;
mod pyjson;
mod pystr;
mod pyunicodedata;
mod pyurl;
mod readability_lxml;
mod settings;
mod substring_set;
#[cfg(test)]
mod test_rng;
mod utils;
mod xml;
mod xpaths;

// Compiles the README examples as doctests.
#[cfg(doctest)]
#[doc = include_str!("../README.md")]
struct ReadmeDoctests;

pub use api::{
    BatchEnd, BatchError, BatchOptions, Extractor, Format, Input, Options, Skipped, html2txt,
};
pub use cancel::{Call, CancelToken};
pub use deduplication::{DedupCache, DedupError};
pub use dom::Parser;
pub use error::{ExtractError, InputLimit, MissingFields, Rejection, TreeLimit};
pub use settings::{Config, Document, Focus};

/// Crate internals for the crate's own integration tests; unstable, not public API.
#[cfg(feature = "__internals")]
#[doc(hidden)]
pub mod __internals {
    pub use crate::api::settings_format;
    pub use crate::baseline::{
        baseline_tree, basic_cleaning, block_text, build_body, html2txt, html2txt_len,
        html2txt_tree,
    };
    pub use crate::context::Ctx;
    pub use crate::deduplication::{Simhash, content_fingerprint, duplicate_test, sample_tokens};
    pub use crate::dom::{
        AttrValue, LiveIter, LocalName, Node, NodeId, ParseLimits, Tree, dump, dump_from,
        parse_document, parse_fragment,
    };
    pub use crate::external::{
        Candidate, compare_extraction, justext_rescue, prefer_readability, sanitize_external,
        try_justext, try_readability,
    };
    pub use crate::extraction::{
        Source, bare_extraction, determine_returnstring, forum_thread_page, internal_extraction,
        yaml_scalar,
    };
    pub use crate::html_processing::{
        CODE_INDICATORS, HTML_TAG_MAPPING, REND_TAG_MAPPING, build_html_output, char_len,
        collect_link_info, convert_tags, convert_to_html, delete_by_link_density, handle_textnode,
        is_paragraph_listing, link_density_test, link_density_test_tables, process_node,
        prune_html, prune_unwanted_nodes, recover_math, tree_cleaning, tree_cleaning_with,
    };
    pub use crate::json_metadata::{
        AuthorList, JSON_AUTHOR_1, JSON_AUTHOR_2, extract_json, extract_json_author,
        extract_json_parse_error, normalize_authors, normalize_json, process_parent,
    };
    pub use crate::justext_lite::{Kind as BlockKind, Paragraph, extract_paragraphs};
    pub use crate::main_extractor::{
        extract_comments, extract_content, handle_code_blocks, handle_formatting, handle_image,
        handle_lists, handle_other_elements, handle_paragraphs, handle_quotes, handle_table,
        handle_textelem, handle_titles, process_nested_elements, prune_unwanted_sections,
        recover_wild_text, span,
    };
    pub use crate::metadata::{
        JSON_MINIFY, check_authors, extract_meta_json, extract_metadata, extract_metainfo,
        extract_title, extract_url, normalize_tags,
    };
    pub use crate::pyhtml::unescape;
    pub use crate::pyjson::{Json, JsonRef, Kind, dumps_str, loads};
    pub use crate::pystr::{PY_WORD_CLASS, is_alpha, repr, splitlines};
    pub use crate::pyunicodedata::normalize_nfc;
    pub use crate::readability_lxml::{
        Below, Candidates, Measures, remove_unlikely_candidates, sanitize as sanitize_article,
        score_paragraphs, select_best_candidate, summary, transform_misused_divs_into_paragraphs,
    };
    pub use crate::settings::{
        Config, DEDUPE_SCAN_CAP, DEFAULT_MAX_NODES, DateParams, Document, Extractor, Focus, Format,
        MANUALLY_CLEANED, MANUALLY_STRIPPED, MAX_FILE_SIZE, MIN_DUPLICATE_LENGTH, MIN_FILE_SIZE,
        TAG_CATALOG, set_date_params,
    };
    pub use crate::utils::{
        HtmlInput, decode_bytes, detect_encoding_with, load_html, normalize_unicode, sanitize,
        textfilter, trim,
    };
    pub use crate::xml::{
        HeaderFields, PKG_VERSION, build_json_output, build_tei_output, check_tei, delete_element,
        handle_unwanted_tails, md_link, merge_with_parent, move_element_one_level_up,
        remove_blank_text, remove_empty_elements, replace_element_text, strip_double_tags,
        wrap_unwanted_siblings_of_div, write_fullheader, xml_to_csv, xml_to_text,
    };
    pub use crate::xpaths::{
        BODY_XPATH, OVERALL_DISCARD_XPATH, PRECISION_DISCARD_XPATH, RAW_TREE_PRUNE_XPATH,
        REMOVE_COMMENTS_AND_LISTS_XPATH, Selector, alt,
    };
}
