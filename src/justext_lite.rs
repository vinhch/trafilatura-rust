//! Paragraph classification of upstream `justext_lite.py`: split a tree into text blocks at
//! block-level tags and keep the content ones, with their inline markup. The source tree is only
//! read.
//!
//! Derived from jusText (<https://github.com/miso-belica/jusText>), BSD 2-clause license:
//! Copyright (c) 2011, Jan Pomikalek; Copyright (c) 2013, Michal Belica. The full text is in
//! `NOTICE`.

use std::borrow::Cow;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::cancel::Call;
use crate::dom::{NodeId, Tree};
use crate::error::{ExtractError, Rejection, TreeLimit};
use crate::html_processing::tick;
use crate::pystr::{self, compile_py, ignore_case_i};
use crate::settings::BASIC_CLEAN_XPATH;
use crate::utils::INVALID_XML_CHARS;

/// The tags that end a block.
// upstream: justext_lite.py::PARAGRAPH_TAGS
#[rustfmt::skip]
const PARAGRAPH_TAGS: &[&str] = &[
    "body", "blockquote", "caption", "center", "col", "colgroup", "dd", "div", "dl", "dt",
    "fieldset", "form", "legend", "optgroup", "option", "p", "pre", "select", "table", "td",
    "tfoot", "th", "thead", "tr", "ol", "ul", "li", "h1", "h2", "h3", "h4", "h5", "h6",
    "address", "article", "aside", "details", "dialog", "dir", "figcaption", "figure", "footer",
    "header", "hgroup", "hr", "main", "menu", "nav", "section", "summary",
];

/// Subtrees always left out: page title, data blobs, link farms, raw-text fallbacks, overlays.
// upstream: justext_lite.py::SKIP
const SKIP: &[&str] = &[
    "head", "marquee", "textarea", "iframe", "noembed", "noframes", "dialog",
];

/// The `style` of a hidden block.
// upstream: justext_lite.py::HIDDEN
static HIDDEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile_py(&format!(
        "(?i){}[@S@]*:[@S@]*none",
        ignore_case_i("display")
    ))
});

/// The `class` or `id` of a click-to-open panel, which is kept although hidden.
// upstream: justext_lite.py::KEEP_HIDDEN
static KEEP_HIDDEN: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile_py(&format!(
        "(?i)faq|{}|{}",
        ignore_case_i("accordion"),
        ignore_case_i("collaps")
    ))
});

// upstream: justext_lite.py::HEADINGS
const HEADINGS: &[&str] = &["h1", "h2", "h3", "h4", "h5", "h6"];

/// Inline markup carried into the output.
// upstream: justext_lite.py::INLINE
#[rustfmt::skip]
const INLINE: &[&str] = &[
    "a", "b", "strong", "i", "em", "u", "kbd", "samp", "tt", "var", "sub", "sup", "code", "del",
    "s", "strike", "img",
];

/// The attributes of `tag` kept in the output; images also keep every `data-src*`.
// upstream: justext_lite.py::INLINE_ATTRIBUTES
fn inline_attributes(tag: &str) -> &'static [&'static str] {
    match tag {
        "a" => &["href"],
        "img" => &["src", "alt", "title", "width", "height"],
        _ => &[],
    }
}

// upstream: justext_lite.py::LENGTH_LOW
const LENGTH_LOW: usize = 50;
// upstream: justext_lite.py::LENGTH_HIGH
const LENGTH_HIGH: usize = 150;
// upstream: justext_lite.py::MAX_LINK_DENSITY
const MAX_LINK_DENSITY: f64 = 0.25;

/// Output kind of a block.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Kind {
    /// A heading, `h1` to `h6`.
    Heading(&'static str),
    /// Preformatted text.
    Code,
    /// An item of an unordered or definition list.
    Ul,
    /// An item of an ordered list.
    Ol,
    /// A quotation.
    Quote,
    /// A paragraph.
    P,
}

impl Kind {
    /// The name upstream gives the kind.
    pub fn tag(self) -> &'static str {
        match self {
            Self::Heading(level) => level,
            Self::Code => "code",
            Self::Ul => "ul",
            Self::Ol => "ol",
            Self::Quote => "quote",
            Self::P => "p",
        }
    }
}

/// A block classified as content.
#[derive(Debug)]
pub struct Paragraph {
    /// The output kind.
    pub kind: Kind,
    /// The number of the outermost enclosing list, 0 outside lists.
    pub list_id: usize,
    /// A detached `p` of the output tree holding the block's inline markup.
    pub block: NodeId,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum Class {
    Bad,
    Short,
    NearGood,
    Good,
}

/// A run of whitespace becomes a line break when it holds one, else one space.
// upstream: justext_lite.py::_normalize
fn normalize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    // whether the pending whitespace run holds a line break
    let mut run = None;
    for c in text.chars() {
        if pystr::is_space(c) {
            *run.get_or_insert(false) |= matches!(c, '\n' | '\r');
        } else {
            if let Some(newline) = run.take() {
                out.push(if newline { '\n' } else { ' ' });
            }
            out.push(c);
        }
    }
    if let Some(newline) = run {
        out.push(if newline { '\n' } else { ' ' });
    }
    out
}

/// `normalize(text).chars().count()` without building the string.
fn normalized_len(text: &str) -> usize {
    let mut in_space = false;
    let mut len = 0;
    for c in text.chars() {
        let space = pystr::is_space(c);
        len += usize::from(!(space && in_space));
        in_space = space;
    }
    len
}

// upstream: justext_lite.py::_classify
fn classify(text: &str, link_chars: usize, in_select: bool) -> Class {
    let length = text.chars().count();
    // `text` is never empty here, and 0/0 is not above the limit
    if link_chars as f64 / length as f64 > MAX_LINK_DENSITY || in_select || text.contains('\u{a9}')
    {
        Class::Bad
    } else if length < LENGTH_LOW {
        if link_chars > 0 {
            Class::Bad
        } else {
            Class::Short
        }
    } else if length > LENGTH_HIGH {
        Class::Good
    } else {
        Class::NearGood
    }
}

/// The nearest class not in `skip` on the left and on the right of each position, `Bad` past an end.
// upstream: justext_lite.py::_nearest
fn nearest(
    classes: &[Class],
    skip: &[Class],
    call: &Call<'_>,
) -> Result<(Vec<Class>, Vec<Class>), ExtractError> {
    let side = |ordered: &mut dyn Iterator<Item = &Class>| {
        let mut last = Class::Bad;
        let mut visited = 0;
        let mut seen = Vec::with_capacity(classes.len());
        for class in ordered {
            tick(&mut visited, call)?;
            seen.push(last);
            if !skip.contains(class) {
                last = *class;
            }
        }
        Ok::<_, ExtractError>(seen)
    };
    let left = side(&mut classes.iter())?;
    let mut right = side(&mut classes.iter().rev())?;
    right.reverse();
    Ok((left, right))
}

/// Short and near-good blocks follow their neighbours.
// upstream: justext_lite.py::_revise
fn revise(classes: &mut [Class], call: &Call<'_>) -> Result<(), ExtractError> {
    let (prev_gb, next_gb) = nearest(classes, &[Class::Short, Class::NearGood], call)?;
    let (prev_any, next_any) = nearest(classes, &[Class::Short], call)?;
    let sides = prev_gb.iter().zip(&next_gb);
    let looked_past = prev_any.iter().zip(&next_any);
    let mut visited = 0;
    for ((class, (&prev, &next)), (&prev_near, &next_near)) in
        classes.iter_mut().zip(sides).zip(looked_past)
    {
        tick(&mut visited, call)?;
        if *class != Class::Short {
            continue;
        }
        *class = if prev == next {
            prev
        } else {
            // exactly one side is bad, look past it for a near-good block
            let near = if prev == Class::Bad {
                prev_near
            } else {
                next_near
            };
            if near == Class::NearGood {
                Class::Good
            } else {
                Class::Bad
            }
        };
    }
    let (prev_gb, next_gb) = nearest(classes, &[Class::NearGood], call)?;
    for (class, (prev, next)) in classes.iter_mut().zip(prev_gb.into_iter().zip(next_gb)) {
        tick(&mut visited, call)?;
        if *class == Class::NearGood {
            *class = if prev == Class::Bad && next == Class::Bad {
                Class::Bad
            } else {
                Class::Good
            };
        }
    }
    Ok(())
}

/// Whether the subtree of `node` is left out of the text; its tail is kept.
// upstream: justext_lite.py::_skip
fn skip(src: &Tree, tag: &str, node: NodeId) -> bool {
    if SKIP.contains(&tag) {
        return true;
    }
    if tag == "noscript" {
        // childless, holding markup parsed as text
        return src.first_child(node).is_none()
            && pystr::lstrip(src.node(node).text.as_deref().unwrap_or("")).starts_with('<');
    }
    if tag == "html" || tag == "body" {
        // hidden until a script reveals the page
        return false;
    }
    let role = src.get(node, "role").unwrap_or("");
    if role.eq_ignore_ascii_case("dialog") || role.eq_ignore_ascii_case("alertdialog") {
        return true;
    }
    let matches = |pattern: &LazyLock<Option<Regex>>, text: &str| {
        pattern.as_ref().is_some_and(|regex| regex.is_match(text))
    };
    src.get(node, "style").is_some_and(|style| {
        matches(&HIDDEN, style)
            && !matches(
                &KEEP_HIDDEN,
                &format!(
                    "{} {}",
                    src.get(node, "class").unwrap_or(""),
                    src.get(node, "id").unwrap_or("")
                ),
            )
    })
}

/// Output kind of a block from the open block tags: heading, code, list item, quote or paragraph.
// upstream: justext_lite.py::_kind
fn kind(stack: &[&str]) -> Kind {
    // direct parent only, an unclosed heading can hold the rest of the page
    let heading = stack
        .last()
        .and_then(|last| HEADINGS.iter().find(|level| *level == last));
    if let Some(level) = heading {
        Kind::Heading(level)
    } else if stack.contains(&"pre") {
        Kind::Code
    } else if stack.iter().any(|tag| matches!(*tag, "li" | "dd" | "dt")) {
        match stack.iter().find(|tag| matches!(**tag, "ol" | "ul")) {
            Some(&"ol") => Kind::Ol,
            _ => Kind::Ul,
        }
    } else if stack.contains(&"blockquote") {
        Kind::Quote
    } else {
        Kind::P
    }
}

/// One step of a block's content: text, an inline element opening, or one closing.
enum Piece<'a> {
    Text(&'a str),
    Open(NodeId),
    /// An element open at the block's start that is not reopened.
    Skip,
    Close,
}

/// A block before classification.
struct Block<'a> {
    text: String,
    kind: Kind,
    list_id: usize,
    /// Index in `Splitter::inline` of the innermost element open at the block's start.
    opened: Option<usize>,
    pieces: Vec<Piece<'a>>,
    class: Class,
}

#[derive(Default)]
struct Splitter<'a> {
    blocks: Vec<Block<'a>>,
    pieces: Vec<Piece<'a>>,
    /// Every inline element met, with the index of the one it sits in: the open ones form a chain
    /// from `top`, so a block start is remembered as one index instead of a copy of the chain.
    inline: Vec<(NodeId, Option<usize>)>,
    top: Option<usize>,
    opened: Option<usize>,
    stack: Vec<&'a str>,
    /// Open `ol`, `ul` and `dl`, numbered in document order so that adjacent lists stay apart.
    lists: Vec<usize>,
    list_count: usize,
    pre_depth: usize,
    select_depth: usize,
    link_chars: usize,
    in_link: bool,
}

impl<'a> Splitter<'a> {
    /// Ends the block of the pieces gathered so far and classifies it.
    fn close(&mut self) {
        if !self.pieces.is_empty() {
            let joined: String = self
                .pieces
                .iter()
                .filter_map(|piece| match piece {
                    Piece::Text(text) => Some(*text),
                    _ => None,
                })
                .collect();
            let kind = kind(&self.stack);
            // code keeps its indentation
            let text = if kind == Kind::Code {
                pystr::rstrip(joined.trim_start_matches(['\r', '\n'])).to_owned()
            } else {
                normalize(pystr::strip(&joined))
            };
            let pieces = std::mem::take(&mut self.pieces);
            if !text.is_empty() {
                let class = classify(&text, self.link_chars, self.select_depth > 0);
                self.blocks.push(Block {
                    text,
                    kind,
                    list_id: self.lists.first().copied().unwrap_or(0),
                    opened: self.opened,
                    pieces,
                    class,
                });
            }
            self.link_chars = 0;
        }
        self.opened = self.top;
    }

    fn start(&mut self, node: NodeId, tag: &'a str) {
        if PARAGRAPH_TAGS.contains(&tag) {
            self.close();
            self.stack.push(tag);
            self.pre_depth += usize::from(tag == "pre");
            self.select_depth += usize::from(tag == "select");
            if matches!(tag, "ol" | "ul" | "dl") {
                self.list_count += 1;
                self.lists.push(self.list_count);
            }
        } else if tag == "br" {
            let space = if self.pre_depth > 0 { "\n" } else { " " };
            self.pieces.push(Piece::Text(space));
        } else if INLINE.contains(&tag) {
            self.pieces.push(Piece::Open(node));
            self.inline.push((node, self.top));
            self.top = Some(self.inline.len() - 1);
            self.in_link |= tag == "a";
        }
    }

    fn end(&mut self, tag: &str) {
        if PARAGRAPH_TAGS.contains(&tag) {
            self.close();
            self.stack.pop();
            self.pre_depth -= usize::from(tag == "pre");
            self.select_depth -= usize::from(tag == "select");
            if matches!(tag, "ol" | "ul" | "dl") {
                self.lists.pop();
            }
        } else if INLINE.contains(&tag) {
            self.pieces.push(Piece::Close);
            self.top = self
                .top
                .and_then(|top| self.inline.get(top))
                .and_then(|&(_, up)| up);
            if tag == "a" {
                self.in_link = false;
            }
        }
    }

    fn text(&mut self, text: Option<&'a str>) {
        let Some(text) = text.filter(|text| !text.is_empty()) else {
            return;
        };
        if self.pre_depth == 0 && pystr::is_all_space(text) {
            self.pieces.push(Piece::Text(" "));
        } else {
            self.pieces.push(Piece::Text(text));
            if self.in_link {
                self.link_chars += normalized_len(text);
            }
        }
    }

    /// The inline elements open at a block start, outermost first.
    fn chain(&self, mut from: Option<usize>) -> Vec<NodeId> {
        let mut chain = Vec::new();
        while let Some(&(node, up)) = from.and_then(|at| self.inline.get(at)) {
            chain.push(node);
            from = up;
        }
        chain.reverse();
        chain
    }
}

/// Fails once `tree` holds more than `max_nodes` elements.
// deviation: D-5
pub(crate) fn check_size(tree: &Tree, max_nodes: Option<usize>) -> Result<(), ExtractError> {
    if max_nodes.is_some_and(|max| tree.len() > max) {
        return Err(ExtractError::Rejected(Rejection::TreeTooLarge(
            TreeLimit::MaxNodes,
        )));
    }
    Ok(())
}

fn clean(text: &str) -> Cow<'_, str> {
    match INVALID_XML_CHARS.as_ref() {
        Some(invalid) => invalid.replace_all(text, ""),
        None => Cow::Borrowed(text),
    }
}

/// A copy in `out` of the inline element `node`, with the attributes the output keeps.
fn open_inline(src: &Tree, node: NodeId, out: &mut Tree) -> NodeId {
    let tag = src.tag(node);
    let keep = inline_attributes(tag);
    let element = out.new_element(tag);
    for (name, value) in &src.node(node).attrs {
        let name: &str = name;
        if !value.is_empty()
            && (keep.contains(&name) || (tag == "img" && name.starts_with("data-src")))
        {
            out.set(element, name, &clean(value));
        }
    }
    element
}

/// A `p` of `out` holding the block's inline markup, elements open at the block's start reopened.
// upstream: justext_lite.py::_build
// Upstream copies the same elements: every element open at the block's start is reopened in it, and
// only `max_nodes` bounds the total. Not done: leaving out an element that a later step strips
// anyway (formatting off, links off). It saves memory on default options only, and needs proof that
// the output and the `max_nodes` outcome stay equal for every option set on both parsers.
// deviation: D-5
fn build(
    src: &Tree,
    block: &Block<'_>,
    opened: &[Option<NodeId>],
    out: &mut Tree,
    max_nodes: Option<usize>,
    visited: &mut usize,
    call: &Call<'_>,
) -> Result<NodeId, ExtractError> {
    let root = out.new_element("p");
    check_size(out, max_nodes)?;
    if block.kind == Kind::Code {
        out.node_mut(root).text = Some(clean(&block.text).as_ref().into());
        return Ok(root);
    }
    let mut stack = vec![root];
    // an element left out stands as its parent, so that its `Close` closes nothing else
    let reopened = opened
        .iter()
        .map(|&node| node.map_or(Piece::Skip, Piece::Open));
    let pieces = block.pieces.iter().map(|piece| match *piece {
        Piece::Text(text) => Piece::Text(text),
        Piece::Open(node) => Piece::Open(node),
        Piece::Skip => Piece::Skip,
        Piece::Close => Piece::Close,
    });
    for piece in reopened.chain(pieces) {
        tick(visited, call)?;
        let current = stack.last().copied().unwrap_or(root);
        match piece {
            Piece::Skip => stack.push(current),
            Piece::Close => {
                stack.pop();
            }
            Piece::Text(text) => {
                let text = clean(text);
                let slot = match out.last_child(current) {
                    Some(last) => &mut out.node_mut(last).tail,
                    None => &mut out.node_mut(current).text,
                };
                slot.get_or_insert_with(Default::default).push_str(&text);
            }
            Piece::Open(node) => {
                let element = open_inline(src, node, out);
                check_size(out, max_nodes)?;
                out.append(current, element);
                stack.push(element);
            }
        }
    }
    Ok(root)
}

/// Collapses whitespace across the element boundaries of a block, as in its plain text.
// upstream: justext_lite.py::tidy_spacing
pub fn tidy_spacing(tree: &mut Tree, block: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    // whether the text so far ends in whitespace, and the text or tail that ends it
    let mut space = true;
    let mut last: Option<(NodeId, bool)> = None;
    let mut step = |tree: &mut Tree, node: NodeId, is_tail: bool| {
        let data = tree.node(node);
        let value = if is_tail { &data.tail } else { &data.text };
        let Some(value) = value.as_deref().filter(|value| !value.is_empty()) else {
            return;
        };
        let mut value = normalize(value);
        if space {
            let before = last.filter(|&(at, tail)| {
                let data = tree.node(at);
                let text = if tail { &data.tail } else { &data.text };
                value.starts_with('\n') && text.as_deref().is_some_and(|text| text.ends_with(' '))
            });
            match before {
                // a line break after a space, the space goes
                Some((at, tail)) => trim_slot(tree, at, tail, |text| text.trim_end_matches(' ')),
                None => value = pystr::lstrip(&value).to_owned(),
            }
        }
        if let Some(end) = value.chars().next_back() {
            space = pystr::is_space(end);
            last = Some((node, is_tail));
        }
        let data = tree.node_mut(node);
        let slot = if is_tail {
            &mut data.tail
        } else {
            &mut data.text
        };
        *slot = Some(value.as_str().into());
    };
    let mut visited = 0;
    let mut node = block;
    'walk: loop {
        tick(&mut visited, call)?;
        step(tree, node, false);
        if let Some(child) = tree.first_child(node) {
            node = child;
            continue;
        }
        loop {
            step(tree, node, true);
            if node == block {
                break 'walk;
            }
            if let Some(next) = tree.node(node).next_sibling() {
                node = next;
                break;
            }
            let Some(parent) = tree.node(node).parent() else {
                break 'walk;
            };
            node = parent;
        }
    }
    if let Some((at, tail)) = last {
        trim_slot(tree, at, tail, pystr::rstrip);
    }
    Ok(())
}

/// Replaces the text (or the tail) of `node` with the part of it `trim` keeps.
fn trim_slot(tree: &mut Tree, node: NodeId, is_tail: bool, trim: impl Fn(&str) -> &str) {
    let data = tree.node_mut(node);
    let slot = if is_tail {
        &mut data.tail
    } else {
        &mut data.text
    };
    if let Some(text) = slot.as_deref() {
        *slot = Some(trim(text).into());
    }
}

/// Splits the tree below `root` into text blocks and returns those classified as content, each with
/// a block element built in `out`. `src` is not changed. Fails with
/// `Rejection::TreeTooLarge(TreeLimit::MaxNodes)` once `out` holds more than `max_nodes` elements.
// upstream: justext_lite.py::extract_paragraphs
pub fn extract_paragraphs(
    src: &Tree,
    root: NodeId,
    out: &mut Tree,
    max_nodes: Option<usize>,
    call: &Call<'_>,
) -> Result<Vec<Paragraph>, ExtractError> {
    // basic_cleaning targets, skipped instead of deleted so the input stays untouched
    let dropped: HashSet<NodeId> = BASIC_CLEAN_XPATH(src, root, call)?.into_iter().collect();
    let mut splitter = Splitter::default();
    let mut visited = 0;
    let mut node = root;
    'walk: loop {
        tick(&mut visited, call)?;
        let tag = src.tag(node);
        if node != root && (dropped.contains(&node) || skip(src, tag, node)) {
            splitter.pieces.push(Piece::Text(" "));
        } else {
            splitter.start(node, tag);
            splitter.text(src.node(node).text.as_deref());
            if let Some(child) = src.first_child(node) {
                node = child;
                continue;
            }
            splitter.end(tag);
        }
        loop {
            splitter.text(src.node(node).tail.as_deref());
            if node == root {
                break 'walk;
            }
            if let Some(next) = src.node(node).next_sibling() {
                node = next;
                break;
            }
            let Some(parent) = src.node(node).parent() else {
                break 'walk;
            };
            node = parent;
            splitter.end(src.tag(node));
        }
    }
    splitter.close();

    let mut classes: Vec<Class> = splitter.blocks.iter().map(|block| block.class).collect();
    revise(&mut classes, call)?;
    // Reopening a link copies its address into the block. A nested `<a>`'s end tag clears
    // `in_link`, so later blocks under the outer link count as content and each copies it:
    // memory and output grow by address length x blocks. No upstream test, comment or issue, and
    // nothing in jusText, shows that this is intended.
    // Rejected alternative (D-43 in docs/deviations.md): share the strings and cap the bytes.
    // deviation: D-43
    let mut nesting = HashSet::new();
    for link in src.iterdescendants(root, &["a"]) {
        tick(&mut visited, call)?;
        for outer in src.iterancestors(link, &["a"]) {
            if !nesting.insert(outer) {
                break;
            }
        }
    }
    // the nesting links that a block built so far holds
    let mut held = HashSet::new();
    let mut paragraphs = Vec::new();
    let mut blocks = std::mem::take(&mut splitter.blocks);
    for (block, class) in blocks.drain(..).zip(classes) {
        tick(&mut visited, call)?;
        if class != Class::Good {
            continue;
        }
        // code takes its text alone
        let opened = match block.kind {
            Kind::Code => Vec::new(),
            _ => splitter
                .chain(block.opened)
                .into_iter()
                // a nesting link goes into the first block that holds it only
                .map(|node| (!nesting.contains(&node) || held.insert(node)).then_some(node))
                .collect(),
        };
        if block.kind != Kind::Code {
            for piece in &block.pieces {
                if let Piece::Open(node) = *piece
                    && nesting.contains(&node)
                {
                    held.insert(node);
                }
            }
        }
        let element = build(src, &block, &opened, out, max_nodes, &mut visited, call)?;
        paragraphs.push(Paragraph {
            kind: block.kind,
            list_id: block.list_id,
            block: element,
        });
    }
    Ok(paragraphs)
}

#[cfg(test)]
mod tests;
