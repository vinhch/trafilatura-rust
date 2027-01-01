//! The extraction entry points of upstream `core.py`: the output step, the extraction cascade and the
//! functions that run them on a page or a caller's tree.
//! size: the extraction cascade of upstream's core.py, one module per upstream file

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::Regex;

use crate::baseline::{baseline_tree, html2txt_len};
use crate::cancel::Call;
use crate::context::{BaseBudget, Ctx};
use crate::deduplication::{content_fingerprint, duplicate_test, run_scoped};
use crate::dom::{LocalName, NodeId, ParseLimits, Tree};
use crate::error::{ExtractError, MissingFields, Rejection, TreeLimit, caught};
use crate::external::{compare_extraction, justext_rescue};
use crate::html_processing::{
    build_html_output, convert_tags, prune_unwanted_nodes, tick, tree_cleaning,
};
use crate::main_extractor::{elem_text, extract_comments, extract_content, release_deferred};
use crate::metadata::extract_metadata;
use crate::pyjson::dumps_str;
use crate::pystr::{self, PY_SPACE_CLASS, is_alpha};
use crate::settings::{DateParams, Document, Extractor, Field, Focus, Format};
use crate::substring_set::contained;
use crate::utils::{
    HtmlInput, check_html_lang, clean_copied_tree, document_base_url, language_filter,
    load_html_counted, normalize_unicode,
};
use crate::xml::{
    META_ATTRIBUTES, build_json_output, control_xml_output, drop_empty_body_elements, meta_items,
    xml_to_csv, xml_to_text,
};
use crate::xpaths::{RAW_TREE_PRUNE_XPATH, REMOVE_COMMENTS_AND_LISTS_XPATH, REMOVE_COMMENTS_XPATH};

/// The output formats whose result is text.
// upstream: core.py::TXT_FORMATS
pub const TXT_FORMATS: &[Format] = &[Format::Markdown, Format::Txt];

/// The words a YAML reader takes for a non-string, compared in lower case.
// upstream: core.py::_YAML_RESERVED
pub const YAML_RESERVED: &[&str] = &[
    "true", "false", "yes", "no", "on", "off", "y", "n", "null", "none", "~",
];

/// `value` as a plain YAML scalar when that reads back as the same string, else as a double-quoted
/// one (a JSON string).
// upstream: core.py::_yaml_scalar
pub fn yaml_scalar(value: &str) -> String {
    let plain = value.chars().next().is_some_and(is_alpha)
        && value == pystr::strip(value)
        && !value.contains(": ")
        && !value.contains(" #")
        && !value.ends_with(':')
        // `lower()` of a non-ASCII character is never an ASCII letter a reserved word holds (U+212A
        // gives `k`, which none has), so an ASCII-insensitive comparison finds the same words
        && !YAML_RESERVED
            .iter()
            .any(|word| value.eq_ignore_ascii_case(word))
        && value.chars().all(|ch| ch >= ' ' && ch != '\x7f');
    if plain {
        value.to_owned()
    } else {
        dumps_str(value)
    }
}

/// The header of the text formats: the non-empty `META_ATTRIBUTES` of `doc` between two `---` lines,
/// a list as Python's `repr` writes it.
// upstream: core.py::determine_returnstring
fn metadata_header(doc: &Document) -> String {
    let mut header = String::from("---\n");
    for &name in META_ATTRIBUTES {
        match doc.field(name) {
            Some(Field::Text(text)) => header.push_str(&format!("{name}: {}\n", yaml_scalar(text))),
            Some(Field::List(items)) => {
                let items: Vec<String> = items.iter().map(|item| pystr::repr(item)).collect();
                header.push_str(&format!("{name}: [{}]\n", items.join(", ")));
            }
            None => {}
        }
    }
    header.push_str("---\n");
    header
}

/// Converts the body of `doc` to the output format of `options`, as a string in Unicode normal
/// form NFC. Fails with `Rejection::InvalidValue` where `xml_to_text` and `build_html_output` do.
/// The XML and HTML formats change `doc.body` in place, and HTML also `doc.comments_body`, so the
/// caller must not read them afterwards.
// upstream: core.py::determine_returnstring
pub fn determine_returnstring(
    doc: &mut Document,
    options: &Extractor,
    call: &Call<'_>,
) -> Result<String, ExtractError> {
    let mut returnstring = match options.format {
        Format::Xml | Format::XmlTei => {
            drop_empty_body_elements(&mut doc.tree, doc.body, call)?;
            control_xml_output(doc, options, call)?
        }
        Format::Csv => xml_to_csv(doc, options.formatting, options.max_output_bytes, call)?,
        Format::Json => {
            build_json_output(doc, options.with_metadata, options.max_output_bytes, call)?
        }
        Format::Html => {
            let items = options.with_metadata.then(|| meta_items(doc));
            let pairs: Option<Vec<(&str, &str)>> = items.as_ref().map(|items| {
                items
                    .iter()
                    .map(|(name, value)| (*name, value.as_str()))
                    .collect()
            });
            build_html_output(
                &mut doc.tree,
                doc.body,
                Some(doc.comments_body),
                pairs.as_deref(),
                call,
            )?
        }
        // Markdown and TXT, which is also upstream's `else` for the Python format
        Format::Markdown | Format::Txt | Format::Python => {
            let header = if options.with_metadata {
                metadata_header(doc)
            } else {
                String::new()
            };
            let text = xml_to_text(
                &mut doc.tree,
                Some(doc.body),
                options.formatting,
                options.max_output_bytes,
                call,
            )?;
            // the comments body is never missing (`Document` always has one), so the join and the
            // strip always run
            let comments = xml_to_text(
                &mut doc.tree,
                Some(doc.comments_body),
                options.formatting,
                options.max_output_bytes,
                call,
            )?;
            let mut joined = format!("{header}{text}\n{comments}");
            // `strip()` in place: the same two trims as `pystr::strip`, without a second string
            joined.truncate(pystr::rstrip(&joined).len());
            let leading = joined.len() - pystr::lstrip(&joined).len();
            joined.drain(..leading);
            joined
        }
    };
    // an already normalized string is returned as it is
    if let Cow::Owned(normalized) = normalize_unicode(&returnstring, call)? {
        returnstring = normalized;
    }
    Ok(returnstring)
}

/// Only an extraction shorter than this many characters is considered for the recall escalation.
// upstream: core.py::ESCALATION_MAX_LENGTH
pub const ESCALATION_MAX_LENGTH: usize = 3000;

/// The escalation also needs the extraction to cover less than this share of the page text.
// upstream: core.py::ESCALATION_PAGE_SHARE
pub const ESCALATION_PAGE_SHARE: f64 = 0.2;

/// The recall retry replaces the first pass when it is longer by more than this factor.
// upstream: core.py::ESCALATION_ACCEPT_RATIO
pub const ESCALATION_ACCEPT_RATIO: f64 = 1.5;

/// jusText tends to over-include, so its candidate replaces the current text only above this ratio.
// upstream: core.py::ESCALATION_JUSTEXT_RATIO
pub const ESCALATION_JUSTEXT_RATIO: f64 = 2.0;

// `\s` as Python's `re` reads it, which includes `\x1c`-`\x1f` (`regex`'s does not). A pattern is a
// literal that compiles (`forum_pattern_compiles` forces it); `None` would make every page no
// forum instead of panicking.
// upstream: core.py::_DISCUSSION_FORUM_POSTING_RE
static DISCUSSION_FORUM_POSTING_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let s = format!("[{PY_SPACE_CLASS}]");
    Regex::new(&format!(
        r#""@type"{s}*:{s}*"DiscussionForumPosting"|"@type"{s}*:{s}*\[[^\]]*"DiscussionForumPosting""#
    ))
    .ok()
});

/// Whether a `ld+json` script below `root` declares a `DiscussionForumPosting`: a thread page whose
/// posts sit in the containers the comment prune would remove.
// upstream: core.py::_forum_thread_page
pub fn forum_thread_page(tree: &Tree, root: NodeId, call: &Call<'_>) -> Result<bool, ExtractError> {
    let Some(pattern) = DISCUSSION_FORUM_POSTING_RE.as_ref() else {
        return Ok(false);
    };
    let mut visited = 0usize;
    for script in tree.iterdescendants(root, &["script"]) {
        tick(&mut visited, call)?;
        if tree.get(script, "type") == Some("application/ld+json")
            && tree
                .node(script)
                .text
                .as_deref()
                .is_some_and(|text| pattern.is_match(text))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Cleans a copy of the raw tree below `raw_root` and converts its tags; returns the converted tree
/// and, only when `keep_backup`, a copy of the cleaned tree from before the conversion.
// upstream: core.py::_prepare_tree
fn prepare_tree(
    tree: &mut Tree,
    raw_root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    keep_backup: bool,
) -> Result<(NodeId, Option<NodeId>), ExtractError> {
    let copy = tree.copy(raw_root, ctx.call)?;
    let cleaned = tree_cleaning(tree, copy, ctx)?;
    let backup = if keep_backup {
        Some(tree.copy(cleaned, ctx.call)?)
    } else {
        None
    };
    convert_tags(tree, cleaned, ctx, url)?;
    Ok((cleaned, backup))
}

/// Cascade stages 1 and 2: the main extractor, then the comparison with the external extractors.
// upstream: core.py::_extract_and_compare
fn extract_and_compare(
    tree: &mut Tree,
    raw_root: NodeId,
    cleaned: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    limits: &ParseLimits,
) -> Result<(NodeId, String), ExtractError> {
    let (body, text) = extract_content(tree, cleaned, ctx)?;
    if ctx.options.fast {
        return Ok((body, text));
    }
    compare_extraction(tree, raw_root, body, text, ctx, url, limits)
}

/// The stage 4 retry: stages 1 and 2 again on `esc_root`, with no comment capture, no baseline and
/// no escalation.
// upstream: core.py::_recall_retry
fn recall_retry(
    tree: &mut Tree,
    esc_root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    limits: &ParseLimits,
) -> Result<(NodeId, String), ExtractError> {
    let (cleaned, _) = prepare_tree(tree, esc_root, ctx, url, false)?;
    extract_and_compare(tree, esc_root, cleaned, ctx, url, limits)
}

/// Stage 4 from the escalation input to the acceptance rule, on the raw tree (a thread forum, or
/// comments off) or on a copy pruned of the comment containers. Out of fast mode the jusText
/// candidate comes first and wins above `ESCALATION_JUSTEXT_RATIO` times the current text.
/// Otherwise, except in recall focus, runs `retry` with the focus set to recall and returns its
/// result when it is at least `min_extracted_size` characters and more than
/// `ESCALATION_ACCEPT_RATIO` times the current text. A rejection inside `retry` leaves the
/// first pass standing (`None`); a cancellation propagates.
// upstream: core.py::trafilatura_sequence (stage 4)
#[allow(clippy::too_many_arguments)] // the stage's inputs, as upstream's locals
fn escalate(
    tree: &mut Tree,
    raw_root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    is_forum: bool,
    temp_comments: &str,
    max_nodes: Option<usize>,
    (_, current_text): (NodeId, String),
    retry: impl FnOnce(
        &mut Tree,
        NodeId,
        &Ctx<'_>,
        Option<&str>,
    ) -> Result<(NodeId, String), ExtractError>,
) -> Result<Option<(NodeId, String)>, ExtractError> {
    let call = ctx.call;
    // a copy, so the caller's options keep their focus
    let mut r_options = (*ctx.options).clone();
    r_options.focus = Focus::Recall;
    // the retry is a new conversion pass: it starts with a fresh base budget
    let r_budget = ctx.base_budget.map(BaseBudget::renewed);
    let r_ctx = Ctx::with_optional_budget(Cow::Owned(r_options), call, r_budget.as_ref());
    let esc_root = if is_forum || !ctx.options.comments {
        raw_root
    } else {
        let copy = tree.copy(raw_root, ctx.call)?;
        let comment_nodes = if temp_comments.is_empty() {
            REMOVE_COMMENTS_XPATH
        } else {
            REMOVE_COMMENTS_AND_LISTS_XPATH
        };
        prune_unwanted_nodes(tree, copy, comment_nodes, false, call)?;
        copy
    };
    let len_text = current_text.chars().count();
    if !ctx.options.fast {
        call.check()?;
        let candidate = justext_rescue(tree, esc_root, ctx, url, max_nodes)?;
        if candidate.text.chars().count() as f64 > ESCALATION_JUSTEXT_RATIO * len_text as f64 {
            call.check()?;
            let body = candidate.tree.copy_into(candidate.body, tree, call)?;
            return Ok(Some((body, candidate.text)));
        }
    }
    if ctx.options.focus == Focus::Recall {
        return Ok(None);
    }
    // upstream's `except Exception` leaves `r_text` empty, which fails the floor
    let Some((r_body, r_text)) = caught(retry(tree, esc_root, &r_ctx, url))? else {
        return Ok(None);
    };
    let r_len = r_text.chars().count();
    let accepted = r_len >= ctx.options.min_extracted_size
        && r_len as f64 > ESCALATION_ACCEPT_RATIO * len_text as f64;
    Ok(accepted.then_some((r_body, r_text)))
}

/// The floor of the batch bound, in bytes: one pass over the body text searches at most
/// max(body bytes / 32, this) bytes of post text.
const SALVAGE_BATCH_FLOOR: usize = 512 * 1024;

/// The posts under `forum_posts` whose text is not empty and not in `existing`, in post order.
/// Posts of up to `batch_bytes` of text together are searched in one pass, so only that much post
/// text is held; a longer post is searched on its own.
fn absent_posts(
    tree: &Tree,
    existing: &str,
    forum_posts: NodeId,
    batch_bytes: usize,
    call: &Call<'_>,
) -> Result<Vec<NodeId>, ExtractError> {
    // each post with a text, and whether it is absent; a batched one is decided at its flush
    let mut posts = Vec::new();
    let mut batch = Vec::new();
    let mut held_bytes = 0_usize;
    for post in tree.children(forum_posts) {
        call.check()?;
        let text = elem_text(tree, post);
        if text.is_empty() {
            continue;
        }
        if text.len() > existing.len() {
            posts.push((post, true));
        } else if text.len() > batch_bytes {
            posts.push((post, !existing.contains(&text)));
        } else {
            if held_bytes.saturating_add(text.len()) > batch_bytes {
                search_batch(existing, &batch, &mut posts, call)?;
                batch.clear();
                held_bytes = 0;
            }
            held_bytes = held_bytes.saturating_add(text.len());
            batch.push((posts.len(), text));
            posts.push((post, false));
        }
    }
    search_batch(existing, &batch, &mut posts, call)?;
    Ok(posts
        .into_iter()
        .filter_map(|(post, absent)| absent.then_some(post))
        .collect())
}

/// Searches the `batch` texts, each with its index in `posts`, in one pass over `existing`.
fn search_batch(
    existing: &str,
    batch: &[(usize, String)],
    posts: &mut [(NodeId, bool)],
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    // an empty batch would still walk the whole of `existing`
    if batch.is_empty() {
        return Ok(());
    }
    let needles: Vec<&str> = batch.iter().map(|(_, text)| text.as_str()).collect();
    let found = contained(existing, &needles, call)?;
    for (&(index, _), found) in batch.iter().zip(found) {
        if let Some((_, absent)) = posts.get_mut(index) {
            *absent = !found;
        }
    }
    Ok(())
}

/// The thread-forum salvage: appends the captured posts whose text is not in the body to `postbody`
/// and returns the recomputed text, `None` when no post was appended. Checks `call` for every
/// child of the body and every post.
// upstream: core.py::trafilatura_sequence (forum salvage)
fn salvage(
    tree: &mut Tree,
    postbody: NodeId,
    forum_posts: NodeId,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let mut texts = Vec::new();
    for child in tree.children(postbody) {
        call.check()?;
        let text = elem_text(tree, child);
        if !text.is_empty() {
            texts.push(text);
        }
    }
    let existing = texts.join("\n");
    let batch_bytes = (existing.len() / 32).max(SALVAGE_BATCH_FLOOR);
    let salvaged = absent_posts(tree, &existing, forum_posts, batch_bytes, call)?;
    if salvaged.is_empty() {
        return Ok(None);
    }
    for post in salvaged {
        tree.append(postbody, post);
    }
    let pieces: Vec<&str> = tree.itertext_lxml(postbody).collect();
    Ok(Some(pystr::strip(&pieces.join(" ")).to_owned()))
}

/// Prepares the raw tree below `root` (cleaning, tag conversion, comment handling), then runs the
/// cascade of extractors, each stage engaging only when the previous one under-delivered: the main
/// extractor, the baseline rescue on the raw tree, the recall escalation, and the forum-post
/// salvage. Returns the body and the comments body with their texts. `root` is pruned in place; the
/// stages work on copies.
// upstream: core.py::trafilatura_sequence
pub fn trafilatura_sequence(
    tree: &mut Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
    limits: &ParseLimits,
) -> Result<(NodeId, String, NodeId, String), ExtractError> {
    let call = ctx.call;
    let options = &ctx.options;
    call.check()?;
    let is_forum = forum_thread_page(tree, root, call)?;
    // the raw-tree prune, so the baseline, html2txt and the retry inherit it
    prune_unwanted_nodes(tree, root, RAW_TREE_PRUNE_XPATH, false, call)?;
    if !options.comments && (options.focus == Focus::Precision || !is_forum) {
        prune_unwanted_nodes(tree, root, REMOVE_COMMENTS_AND_LISTS_XPATH, false, call)?;
    }
    call.check()?;
    // only the forum branch below reads the backup, and `temp_comments` is empty without comments
    let (mut cleaned, backup) = prepare_tree(tree, root, ctx, url, options.comments && is_forum)?;
    call.check()?;

    let (mut comments_body, mut temp_comments) = if options.comments {
        extract_comments(tree, cleaned, ctx)?
    } else {
        (tree.new_element("body"), String::new())
    };
    let mut forum_posts = None;
    // the forum re-conversion below is a pass of its own: the first conversion's targets are discarded
    // with its tree, so its spending is not the re-conversion's
    let reconversion_budget = ctx.base_budget.map(BaseBudget::renewed);
    let reconversion_ctx = Ctx::with_optional_budget(
        Cow::Borrowed(&*ctx.options),
        call,
        reconversion_budget.as_ref(),
    );
    let mut ctx = ctx;
    if !temp_comments.is_empty()
        && is_forum
        && let Some(backup) = backup
    {
        // thread forum: the comments are the posts, so they go to the body (the backup predates the
        // capture) and the capture waits for the salvage
        forum_posts = Some(comments_body);
        comments_body = tree.new_element("body");
        temp_comments = String::new();
        cleaned = tree.copy(backup, call)?;
        ctx = &reconversion_ctx;
        convert_tags(tree, cleaned, ctx, url)?;
    }
    if options.focus == Focus::Precision && !is_forum {
        // after the conversion the lists are `list`, which the raw-tree prune could not match
        prune_unwanted_nodes(tree, cleaned, REMOVE_COMMENTS_XPATH, false, call)?;
    }
    call.check()?;

    let (mut postbody, mut temp_text) = extract_and_compare(tree, root, cleaned, ctx, url, limits)?;
    call.check()?;

    // 3. baseline rescue on the raw tree, accepted only when it adds text
    if temp_text.chars().count() < options.min_extracted_size && options.focus != Focus::Precision {
        // captured comments are output separately, so the dump skips them
        let baseline_root = if temp_comments.is_empty() {
            root
        } else {
            let pruned = tree.copy(root, call)?;
            prune_unwanted_nodes(tree, pruned, REMOVE_COMMENTS_AND_LISTS_XPATH, false, call)?;
            pruned
        };
        let (b_body, b_text, b_len) = baseline_tree(tree, baseline_root, limits, call)?;
        if b_len > temp_text.chars().count() {
            (postbody, temp_text) = (b_body, b_text);
            // the dump saw the whole page: the missing posts are boilerplate, not lost
            forum_posts = None;
        }
        call.check()?;
    }

    // 4. recall escalation: a short extraction covering little of the page is retried in recall mode
    let len_text = temp_text.chars().count();
    if options.focus != Focus::Precision
        && (options.focus == Focus::Balanced || !options.fast)
        && 0 < len_text
        && len_text < ESCALATION_MAX_LENGTH
    {
        // the page measure is only taken when the two cheaper tests hold; it is upstream's
        // len(html2txt(tree)), counted read-only (docs/architecture.md, Performance and memory, twin of html2txt_tree)
        let page_len = html2txt_len(tree, root, call)?;
        if (len_text as f64) < ESCALATION_PAGE_SHARE * page_len as f64 {
            let current = (postbody, temp_text.clone());
            if let Some(retried) = escalate(
                tree,
                root,
                ctx,
                url,
                is_forum,
                &temp_comments,
                limits.max_nodes,
                current,
                |tree, esc_root, ctx, url| recall_retry(tree, esc_root, ctx, url, limits),
            )? {
                (postbody, temp_text) = retried;
                // an accepted candidate saw the full page: its exclusions are deliberate
                forum_posts = None;
            }
        }
        call.check()?;
    }

    // lists recovered after a colon stayed out of the lengths above, count them now
    if let Some(text) = release_deferred(tree, postbody, call)? {
        temp_text = text;
    }

    if let Some(posts) = forum_posts
        && let Some(text) = salvage(tree, postbody, posts, call)?
    {
        temp_text = text;
    }
    Ok((postbody, temp_text, comments_body, temp_comments))
}

/// What an extraction reads, upstream's `filecontent`.
// upstream: core.py::bare_extraction (filecontent)
#[derive(Clone, Copy, Debug)]
pub enum Source<'a> {
    /// An HTML page, as bytes or text.
    Input(HtmlInput<'a>),
    /// An element of a caller's tree. Its subtree is copied into the call's own arena, so the
    /// caller's tree stays as it is; the copy never records dropped script text, so a tree parsed
    /// with `ParseLimits::drop_script_text` on is extracted as is, without the rerun. A walk that
    /// would recurse past `MAX_DEPTH` steps fails with `Rejection::TreeTooLarge(TreeLimit::RecursionDepth)`
    /// (D-32), so a 512 KiB stack is enough. A parsed page reaches it only in slow mode, through
    /// nested quotes (D-32).
    #[cfg_attr(not(feature = "__internals"), allow(dead_code))]
    Tree(&'a Tree, NodeId),
}

/// Upstream's tree size check on the extracted body: more than `max_tree_size` children are first
/// cut by dissolving the `hi` elements, then rejected when still too many. `None` and `Some(0)`
/// skip the check, as upstream's `if options.max_tree_size:` does.
// upstream: core.py::bare_extraction (tree size sanity check)
fn check_tree_size(
    tree: &mut Tree,
    postbody: NodeId,
    max_tree_size: Option<usize>,
) -> Result<(), ExtractError> {
    let Some(max) = max_tree_size.filter(|&max| max != 0) else {
        return Ok(());
    };
    if tree.child_count(postbody) <= max {
        return Ok(());
    }
    tree.strip_tags(postbody, &["hi"]);
    let children = tree.child_count(postbody);
    if children > max {
        return Err(ExtractError::Rejected(Rejection::TreeTooLarge(
            TreeLimit::MaxTreeSize { children },
        )));
    }
    Ok(())
}

/// Extracts the main text and the comments of `source` into a [`Document`], rejecting what upstream
/// discards: an empty tree, a wrong `html` language, a blacklisted URL or missing metadata, a tree
/// over `max_tree_size`, a text and comments both under the minimum sizes, a duplicate and a wrong
/// language. With the Python format the document carries `text` and `comments` as strings; with any
/// other it keeps only `raw_text`, and the comments body always.
// upstream: core.py::bare_extraction
pub fn bare_extraction(
    source: Source<'_>,
    ctx: &Ctx<'_>,
    limits: &ParseLimits,
) -> Result<Document, ExtractError> {
    run_scoped(ctx.call, |scoped| {
        let scoped_ctx = Ctx::new(Cow::Borrowed(&*ctx.options), scoped);
        bare_extraction_pass(source, &scoped_ctx, limits, None)
    })
}

/// One pass of `bare_extraction`, run in the duplicate scope its caller opened. `known` is the
/// metadata of an earlier pass over the same input, which the rerun does not read again.
fn bare_extraction_pass(
    source: Source<'_>,
    ctx: &Ctx<'_>,
    limits: &ParseLimits,
    known: Option<Document>,
) -> Result<Document, ExtractError> {
    let call = ctx.call;
    let options = &ctx.options;
    let (mut tree, root, input_len) = match source {
        Source::Input(input) => {
            let (tree, input_len) = load_html_counted(input, options.max_file_size, limits, call)?;
            let root = tree.root();
            (tree, root, input_len)
        }
        Source::Tree(caller, element) => {
            // the cascade prunes and edits the tree it gets
            let mut tree = Tree::new(LocalName::from("html"), Box::default());
            // deviation: D-37 (the caller's tree arrives through `Source::Tree`, not as an lxml element)
            let root = caller.copy_into(element, &mut tree, call)?;
            let input_len = clean_copied_tree(&mut tree, root, call)?;
            (tree, root, input_len)
        }
    };
    call.check()?;

    let lang = options.lang.as_deref().filter(|lang| !lang.is_empty());
    // upstream skips this check out of fast mode only with py3langid, which is not ported
    if let Some(lang) = lang
        && !check_html_lang(&tree, root, lang, false)
    {
        return Err(ExtractError::Rejected(Rejection::WrongHtmlLang));
    }

    let mut document = if let Some(document) = known {
        document
    } else if options.with_metadata {
        // the call's `max_date` replaces the options' one
        let date_params = match call.max_date {
            Some(max_date) => Cow::Owned(DateParams {
                max_date: Some(max_date.to_owned()),
                ..options.date_params.clone()
            }),
            None => Cow::Borrowed(&options.date_params),
        };
        // upstream passes `options.fast` as `extensive`, which the configured date parameters override
        let document = extract_metadata(
            &tree,
            root,
            options.url.as_deref(),
            Some(date_params.as_ref()),
            true,
            &options.author_blacklist,
            call,
        )?;
        if [options.url.as_ref(), document.url.as_ref()]
            .into_iter()
            .flatten()
            .any(|url| options.url_blacklist.contains(url))
        {
            return Err(ExtractError::Rejected(Rejection::BlacklistedUrl));
        }
        if options.only_with_metadata {
            let missing = MissingFields::new(
                document.field("date").is_none(),
                document.field("title").is_none(),
                document.field("url").is_none(),
            );
            if let Some(missing) = missing {
                return Err(ExtractError::Rejected(Rejection::MissingMetadata(missing)));
            }
        }
        // a caller's tree is left whole: a rerun copies it again, with no parse to restore the text
        if options.free_unread_text && matches!(source, Source::Input(_)) {
            tree.free_unread_text();
        }
        document
    } else {
        Document::new()
    };
    // deviation: D-7 (`prune_xpath`: no caller selectors, so no prune runs here)
    call.check()?;

    // `options.url or document.url`: an empty string is no URL
    let page_url = options
        .url
        .as_deref()
        .filter(|url| !url.is_empty())
        .or(document.url.as_deref().filter(|url| !url.is_empty()));
    let base_url = document_base_url(&tree, root, page_url, call)?;
    // the options are copied with the base URL only when it differs, as upstream does
    let base_options = if base_url.as_deref() == options.url.as_deref() {
        Cow::Borrowed(&**options)
    } else {
        let mut base_options = (**options).clone();
        base_options.url.clone_from(&base_url);
        Cow::Owned(base_options)
    };
    // one budget per pass: the rerun below is a new pass and makes its own
    let budget = BaseBudget::new(input_len);
    let sequence_ctx = Ctx::with_budget(base_options, call, &budget);
    let sequence =
        trafilatura_sequence(&mut tree, root, &sequence_ctx, base_url.as_deref(), limits);
    if tree.needs_script_text && matches!(sequence, Ok(_) | Err(ExtractError::Rejected(_))) {
        // a dropped script or style text reached the text readers: extract again from a full parse,
        // with this run's arena freed first
        drop(sequence);
        drop(tree);
        #[cfg(test)]
        call.note_rerun();
        // the first pass's duplicate counts are not the document's: the rerun counts from the cache as
        // the first pass found it
        call.dedup_reset();
        return bare_extraction_pass(
            source,
            ctx,
            &ParseLimits {
                drop_script_text: false,
                ..*limits
            },
            Some(document),
        );
    }
    let (postbody, temp_text, comments_body, temp_comments) = sequence?;
    call.check()?;

    check_tree_size(&mut tree, postbody, options.max_tree_size)?;
    let text_chars = temp_text.chars().count();
    let comments_chars = temp_comments.chars().count();
    if text_chars < options.min_output_size && comments_chars < options.min_output_comm_size {
        return Err(ExtractError::Rejected(Rejection::TooShort {
            text_chars,
            comments_chars,
        }));
    }
    if duplicate_test(&tree, postbody, ctx) {
        return Err(ExtractError::Rejected(Rejection::Duplicate));
    }
    // todo(OI-4): language (the detected language goes into `document.language`)
    if let Some(lang) = lang
        && language_filter(&temp_text, &temp_comments, Some(lang), &mut document)
    {
        return Err(ExtractError::Rejected(Rejection::WrongLanguage));
    }
    // todo(OI-4): write the detected language when metadata is on (core.py)
    call.check()?;

    // outside upstream's `try`: an error here escapes
    let keeps_comments_body = options.format != Format::Python || options.comments;
    if options.format == Format::Python {
        let text = xml_to_text(
            &mut tree,
            Some(postbody),
            options.formatting,
            options.max_output_bytes,
            call,
        )?;
        if options.comments {
            document.comments = Some(xml_to_text(
                &mut tree,
                Some(comments_body),
                options.formatting,
                options.max_output_bytes,
                call,
            )?);
        }
        document.raw_text = Some(text.clone());
        document.text = Some(text);
    } else {
        document.raw_text = Some(temp_text);
    }
    // the document owns just the two bodies, so the call's arena goes away with `tree`
    document.body = tree.copy_into(postbody, &mut document.tree, call)?;
    if keeps_comments_body {
        document.comments_body = tree.copy_into(comments_body, &mut document.tree, call)?;
    }
    Ok(document)
}

/// Extracts `source` and renders it in the format of `options` into `Document::text`; `record_id`
/// goes to `Document::id` and a content fingerprint to `Document::fingerprint` for the formats
/// that carry them. Fails with `Rejection::InvalidValue` after a successful extraction for the
/// Python format, which only `bare_extraction` serves.
// upstream: core.py::_internal_extraction
pub fn internal_extraction(
    source: Source<'_>,
    record_id: Option<&str>,
    ctx: &Ctx<'_>,
    limits: &ParseLimits,
) -> Result<Document, ExtractError> {
    // the scope opens here, so the counts wait until `determine_returnstring` has run too
    run_scoped(ctx.call, |scoped| {
        let scoped_ctx = Ctx::new(Cow::Borrowed(&*ctx.options), scoped);
        let options = &scoped_ctx.options;
        let mut document = bare_extraction(source, &scoped_ctx, limits)?;
        // the TXT formats show the ID and the fingerprint only in their metadata header
        if !TXT_FORMATS.contains(&options.format) || options.with_metadata {
            if options.format == Format::Python {
                return Err(ExtractError::Rejected(Rejection::InvalidValue));
            }
            document.id = record_id.map(str::to_owned);
            if let Some(raw_text) = &document.raw_text {
                let title = document.title.as_deref().unwrap_or("None");
                document.fingerprint = Some(content_fingerprint(
                    &format!("{title} {raw_text}"),
                    scoped_ctx.call,
                )?);
            }
        }
        document.text = Some(determine_returnstring(
            &mut document,
            options,
            scoped_ctx.call,
        )?);
        Ok(document)
    })
}

#[cfg(test)]
mod tests;
