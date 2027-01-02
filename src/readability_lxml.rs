//! Upstream's fork of readability-lxml, what `Document.summary()` reaches. The subtree measures
//! upstream walks for each time come from the cached twin in `measure`.

mod measure;

use std::collections::HashMap;
use std::sync::LazyLock;

use regex::Regex;

use crate::cancel::Call;
use crate::dom::{NodeId, Tree};
use crate::error::{ExtractError, Rejection};
use crate::html_processing::tick;
use crate::justext_lite::check_size;
use crate::pystr;
use crate::xml::delete_element;
pub use measure::{Below, Measures};

/// A shorter paragraph is not scored, and a shorter block is boilerplate: upstream's
/// `min_text_length`, which `try_readability` sets to 25.
const MIN_TEXT_LENGTH: usize = 25;

const TEXT_CLEAN_ELEMS: [&str; 6] = ["p", "img", "li", "a", "embed", "input"];

/// Block tag prefixes that keep a div from becoming a `p`; anchors are inline.
const DIV_TO_P_PREFIXES: [&str; 12] = [
    "address",
    "article",
    "aside",
    "audio",
    "blockquote",
    "dl",
    "div",
    "img",
    "ol",
    "p",
    "table",
    "ul",
];

const FRAME_TAGS: [&str; 2] = ["body", "html"];
const LIST_TAGS: [&str; 2] = ["ol", "ul"];

static DOT_SPACE: LazyLock<Option<Regex>> = LazyLock::new(|| Regex::new(r"\.(?: |\n?\z)").ok());

// matched against lowercased attributes
static UNLIKELY_CANDIDATES_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    Regex::new(r"combx|comment|community|disqus|extra|foot|header|menu|remark|rss|shoutbox|sidebar|sponsor|ad-break|agegate|pagination|pager|popup|tweet|twitter").ok()
});
static OK_MAYBE_ITS_A_CANDIDATE_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| Regex::new(r"and|article|body|column|content|main|shadow").ok());

static POSITIVE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    ignore_case(r"article|body|content|entry|hentry|main|page|pagination|post|text|blog|story")
});
static NEGATIVE_RE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    ignore_case(
        r"button|combx|comment|com-|contact|figure|foot|footer|footnote|form|input|masthead|media|meta|outbrain|promo|related|scroll|shoutbox|sidebar|sponsor|shopping|tags|tool|widget",
    )
});
static VIDEO_RE: LazyLock<Option<Regex>> =
    LazyLock::new(|| ignore_case(r"https?:\/\/(?:www\.)?(?:youtube|vimeo)\.com"));

fn ignore_case(pattern: &str) -> Option<Regex> {
    Regex::new(&format!("(?i){}", pystr::ignore_case_i(pattern))).ok()
}

fn matches(pattern: &LazyLock<Option<Regex>>, text: &str) -> bool {
    pattern
        .as_ref()
        .is_some_and(|pattern| pattern.is_match(text))
}

// upstream: readability_lxml.py::TAG_SCORES
fn tag_score(tag: &str) -> i32 {
    match tag {
        "div" | "article" => 5,
        "pre" | "td" | "blockquote" => 3,
        "address" | "ol" | "ul" | "dl" | "dd" | "dt" | "li" | "form" | "aside" => -3,
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" | "th" | "header" | "footer" | "nav" => -5,
        _ => 0,
    }
}

/// Scored candidate elements, in the order upstream's dict holds them, with the weights of the
/// `class` and `id` values met so far.
#[derive(Debug, Default)]
pub struct Candidates {
    scores: Vec<(NodeId, f64)>,
    index: HashMap<NodeId, usize>,
    weights: HashMap<Box<str>, i32>,
}

impl Candidates {
    fn score(&self, element: NodeId) -> Option<f64> {
        let &slot = self.index.get(&element)?;
        self.scores.get(slot).map(|&(_, score)| score)
    }

    fn add(&mut self, element: NodeId, points: f64) {
        if let Some((_, score)) = self
            .index
            .get(&element)
            .and_then(|&slot| self.scores.get_mut(slot))
        {
            *score += points;
        }
    }

    // upstream: readability_lxml.py::_attribute_weight
    fn attribute_weight(&mut self, attribute: &str) -> i32 {
        if let Some(&weight) = self.weights.get(attribute) {
            return weight;
        }
        let negative = if matches(&NEGATIVE_RE, attribute) {
            -25
        } else {
            0
        };
        let positive = if matches(&POSITIVE_RE, attribute) {
            25
        } else {
            0
        };
        self.weights.insert(attribute.into(), negative + positive);
        negative + positive
    }

    // upstream: readability_lxml.py::Document.class_weight
    fn class_weight(&mut self, tree: &Tree, element: NodeId) -> i32 {
        ["class", "id"]
            .into_iter()
            .filter_map(|name| tree.get(element, name))
            .filter(|value| !value.is_empty())
            .map(|value| self.attribute_weight(value))
            .sum()
    }

    // upstream: readability_lxml.py::Document.score_node
    fn score_node(&mut self, tree: &Tree, element: NodeId) {
        if self.index.contains_key(&element) {
            return;
        }
        let score = self.class_weight(tree, element) + tag_score(tree.tag(element));
        self.index.insert(element, self.scores.len());
        self.scores.push((element, f64::from(score)));
    }
}

/// The length of the element's trimmed text, its subtree included.
// upstream: readability_lxml.py::text_length
fn text_length(
    measures: &mut Measures,
    tree: &Tree,
    element: NodeId,
    call: &Call<'_>,
) -> Result<usize, ExtractError> {
    Ok(measures.get(tree, element, call)?.trimmed_len())
}

// upstream: readability_lxml.py::Document.get_link_density
fn link_density(
    measures: &mut Measures,
    tree: &Tree,
    element: NodeId,
    call: &Call<'_>,
) -> Result<f64, ExtractError> {
    let measure = measures.get(tree, element, call)?;
    Ok(measure.link_len() as f64 / measure.trimmed_len().max(1) as f64)
}

/// `parentless` is the root of the copied document: upstream raises when it has no parent to be
/// dropped from. Every other element without one has a parent in lxml, where dropping it does not
/// change what is serialized.
fn check_droppable(
    tree: &Tree,
    element: NodeId,
    parentless: Option<NodeId>,
) -> Result<(), ExtractError> {
    if parentless == Some(element) && tree.node(element).parent().is_none() {
        return Err(ExtractError::Rejected(Rejection::EmptyTree));
    }
    Ok(())
}

/// `drop_tree`.
fn drop_element(
    tree: &mut Tree,
    element: NodeId,
    parentless: Option<NodeId>,
) -> Result<(), ExtractError> {
    check_droppable(tree, element, parentless)?;
    delete_element(tree, element, true);
    Ok(())
}

/// The XML serialization of the article found below `root`, the root of a copied document, which is
/// changed on the way. A document that upstream's code raises on, or that passes `max_nodes` with
/// the added paragraphs, is a rejection.
// upstream: readability_lxml.py::Document.summary
pub fn summary(
    tree: &mut Tree,
    root: NodeId,
    max_nodes: Option<usize>,
    call: &Call<'_>,
) -> Result<String, ExtractError> {
    call.check()?;
    let unread: Vec<NodeId> = tree
        .iter(root, &["script", "style", "fencedframe"])
        .collect();
    let mut visited = 0;
    for element in unread {
        tick(&mut visited, call)?;
        drop_element(tree, element, Some(root))?;
    }
    // no retry: it would rerun on the same mutated tree
    remove_unlikely_candidates(tree, root, call)?;
    transform_misused_divs_into_paragraphs(tree, root, max_nodes, call)?;
    let mut candidates = score_paragraphs(tree, root, call)?;
    let article = match select_best_candidate(&candidates) {
        Some(best) => get_article(tree, &candidates, best, call)?,
        None => tree
            .children(root)
            .find(|&child| tree.tag(child) == "body")
            .unwrap_or(root),
    };
    sanitize(tree, article, Some(root), &mut candidates, call)
}

// upstream: readability_lxml.py::Document.get_article
fn get_article(
    tree: &mut Tree,
    candidates: &Candidates,
    (best, best_score): (NodeId, f64),
    call: &Call<'_>,
) -> Result<NodeId, ExtractError> {
    // siblings of the top candidate can hold preambles or content split by removed ads
    let threshold = f64::max(10.0, best_score * 0.2);
    let output = tree.new_element("div");
    let siblings: Vec<NodeId> = match tree.node(best).parent() {
        Some(parent) => tree.children(parent).collect(),
        None => vec![best],
    };
    let mut visited = 0;
    // a moved sibling keeps its subtree, and nothing reads its old parent again
    let mut measures = Measures::default();
    for sibling in siblings {
        tick(&mut visited, call)?;
        let mut append = sibling == best
            || candidates
                .score(sibling)
                .is_some_and(|score| score >= threshold);
        if !append && tree.tag(sibling) == "p" {
            let density = link_density(&mut measures, tree, sibling, call)?;
            let content = tree.node(sibling).text.as_deref().unwrap_or("");
            let length = content.chars().count();
            append = (length > 80 && density < 0.25)
                || (length <= 80 && density == 0.0 && matches(&DOT_SPACE, content));
        }
        if append {
            tree.append(output, sibling);
        }
    }
    Ok(output)
}

/// The first candidate with the highest score.
// upstream: readability_lxml.py::Document.select_best_candidate
pub fn select_best_candidate(candidates: &Candidates) -> Option<(NodeId, f64)> {
    candidates
        .scores
        .iter()
        .copied()
        .reduce(|best, next| if next.1 > best.1 { next } else { best })
}

/// Scores the parents and grandparents of the paragraphs below `root`.
// upstream: readability_lxml.py::Document.score_paragraphs
pub fn score_paragraphs(
    tree: &Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<Candidates, ExtractError> {
    let mut candidates = Candidates::default();
    let mut measures = Measures::default();
    for element in tree.iter(root, &["p", "pre", "td"]) {
        let length = text_length(&mut measures, tree, element, call)?;
        let Some(parent) = tree.node(element).parent() else {
            continue;
        };
        // discard too short paragraphs
        if length < MIN_TEXT_LENGTH {
            continue;
        }
        let grandparent = tree.node(parent).parent();
        candidates.score_node(tree, parent);
        if let Some(grandparent) = grandparent {
            candidates.score_node(tree, grandparent);
        }
        // one more than the commas: the pieces `split(",")` yields
        let pieces = measures
            .get(tree, element, call)?
            .commas()
            .saturating_add(1);
        let score = pieces.saturating_add(1) as f64 + f64::min(length as f64 / 100.0, 3.0);
        candidates.add(parent, score);
        if let Some(grandparent) = grandparent {
            candidates.add(grandparent, score / 2.0);
        }
    }
    // good content has few links and is mostly unaffected by this
    for (element, score) in &mut candidates.scores {
        *score *= 1.0 - link_density(&mut measures, tree, *element, call)?;
    }
    Ok(candidates)
}

/// Drops the elements below `root` whose `class` and `id` name boilerplate.
// upstream: readability_lxml.py::Document.remove_unlikely_candidates
pub fn remove_unlikely_candidates(
    tree: &mut Tree,
    root: NodeId,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    let mut verdicts: HashMap<String, bool> = HashMap::new();
    let elements: Vec<NodeId> = tree.iterdescendants(root, &[]).collect();
    let mut visited = 0;
    for element in elements {
        tick(&mut visited, call)?;
        let attrs = ["class", "id"]
            .into_iter()
            .filter_map(|name| tree.get(element, name))
            .filter(|value| !value.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if attrs.chars().nth(1).is_none() || FRAME_TAGS.contains(&tree.tag(element)) {
            continue;
        }
        let unlikely = match verdicts.get(&attrs) {
            Some(&unlikely) => unlikely,
            None => {
                let low = pystr::lower(&attrs);
                let unlikely = matches(&UNLIKELY_CANDIDATES_RE, &low)
                    && !matches(&OK_MAYBE_ITS_A_CANDIDATE_RE, &low);
                verdicts.insert(attrs, unlikely);
                unlikely
            }
        };
        if unlikely {
            delete_element(tree, element, true);
        }
    }
    Ok(())
}

/// A new `p` holding `text`, counted against `max_nodes`.
fn new_paragraph(
    tree: &mut Tree,
    text: Option<lean_string::LeanString>,
    max_nodes: Option<usize>,
) -> Result<NodeId, ExtractError> {
    let paragraph = tree.new_element("p");
    tree.node_mut(paragraph).text = text;
    // the tree of a copy has a placeholder root that the parser would not count
    // deviation: D-5
    check_size(tree, max_nodes.map(|max| max.saturating_add(1)))?;
    Ok(paragraph)
}

fn has_content(text: Option<&str>) -> bool {
    text.is_some_and(|text| !text.chars().all(pystr::is_space))
}

/// `text()[normalize-space()]`: a text node of `element` with more than XML whitespace.
fn has_loose_text(tree: &Tree, element: NodeId) -> bool {
    std::iter::once(tree.node(element).text.as_deref())
        .chain(
            tree.children(element)
                .map(|child| tree.node(child).tail.as_deref()),
        )
        .flatten()
        .any(|text| !text.trim_matches([' ', '\t', '\r', '\n']).is_empty())
}

/// Renames the divs below `root` that hold no block to `p`, and wraps the loose text of the others
/// in paragraphs, counted against `max_nodes`.
// upstream: readability_lxml.py::Document.transform_misused_divs_into_paragraphs
pub fn transform_misused_divs_into_paragraphs(
    tree: &mut Tree,
    root: NodeId,
    max_nodes: Option<usize>,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    let divs: Vec<NodeId> = tree.iterdescendants(root, &["div"]).collect();
    // read before any rename: a renamed div is still a block to its ancestors, as `p` is one
    let below = Below::new(tree, root, call)?;
    for element in divs {
        call.check()?;
        // a div without block descendants becomes a `p`, a link wrapper only if it has loose text
        if !below.has_block(element) && (!below.has_link(element) || has_loose_text(tree, element))
        {
            tree.set_name(element, "p");
        }
    }
    let divs: Vec<NodeId> = tree.iterdescendants(root, &["div"]).collect();
    let mut visited = 0;
    for element in divs {
        tick(&mut visited, call)?;
        if has_content(tree.node(element).text.as_deref()) {
            let text = tree.node_mut(element).text.take();
            let paragraph = new_paragraph(tree, text, max_nodes)?;
            tree.insert(element, 0, paragraph);
        }
        let children: Vec<NodeId> = tree.children(element).collect();
        // a `br` with a blank tail goes first, in document order: its tail still reaches the sibling
        // before it ahead of that sibling's turn below, and is copied once, not on every later drop
        for &child in &children {
            tick(&mut visited, call)?;
            if tree.tag(child) == "br" && !has_content(tree.node(child).tail.as_deref()) {
                delete_element(tree, child, true);
            }
        }
        for child in children.into_iter().rev() {
            tick(&mut visited, call)?;
            if has_content(tree.node(child).tail.as_deref()) {
                let tail = tree.node_mut(child).tail.take();
                let paragraph = new_paragraph(tree, tail, max_nodes)?;
                tree.add_next(child, paragraph);
            }
            if tree.tag(child) == "br" {
                delete_element(tree, child, true);
            }
        }
    }
    Ok(())
}

/// Cleans the article `node` and returns its XML serialization. `parentless` is the root of the
/// copied document, if `node` comes from one.
// upstream: readability_lxml.py::Document.sanitize
pub fn sanitize(
    tree: &mut Tree,
    node: NodeId,
    parentless: Option<NodeId>,
    candidates: &mut Candidates,
    call: &Call<'_>,
) -> Result<String, ExtractError> {
    let headers: Vec<NodeId> = tree
        .iter(node, &["h1", "h2", "h3", "h4", "h5", "h6"])
        .collect();
    // a dropped header's ancestors are never read here again, and this cache is freed before the
    // one of the conditional clean is built
    {
        let mut measures = Measures::default();
        for header in headers {
            call.check()?;
            if candidates.class_weight(tree, header) < 0
                || link_density(&mut measures, tree, header, call)? > 0.33
            {
                drop_element(tree, header, parentless)?;
            }
        }
    }

    let mut visited = 0;
    let forms: Vec<NodeId> = tree.iter(node, &["form", "textarea"]).collect();
    for element in forms {
        tick(&mut visited, call)?;
        drop_element(tree, element, parentless)?;
    }

    let frames: Vec<NodeId> = tree.iter(node, &["iframe"]).collect();
    for element in frames {
        tick(&mut visited, call)?;
        if tree
            .get(element, "src")
            .is_some_and(|src| matches(&VIDEO_RE, src))
        {
            // text in the iframe keeps `<iframe></iframe>` in the output
            tree.node_mut(element).text = Some("VIDEO".into());
        } else {
            drop_element(tree, element, parentless)?;
        }
    }

    // conditionally clean tables, lists and divs
    let blocks: Vec<NodeId> = tree
        .iter(
            node,
            &["table", "ul", "div", "aside", "header", "footer", "section"],
        )
        .collect();
    // built after the iframe step, which changes text
    let mut measures = Measures::default();
    for &element in blocks.iter().rev() {
        call.check()?;
        let weight = candidates.class_weight(tree, element);
        let score = candidates.score(element).unwrap_or(0.0);
        if f64::from(weight) + score < 0.0
            || (measures.get(tree, element, call)?.commas() < 10
                && is_boilerplate(&mut measures, tree, element, weight, call)?)
        {
            check_droppable(tree, element, parentless)?;
            measures.mark_dropped(tree, element);
        }
    }
    // removed in document order: a tail joins the one before it once, where removing in reverse
    // would copy the growing tail on every drop
    for element in blocks {
        tick(&mut visited, call)?;
        if measures.is_dropped(element) {
            delete_element(tree, element, true);
        }
    }

    call.check()?;
    Ok(tree.tostring(node, false, true))
}

/// The conditions under which `sanitize` removes a block of few commas.
fn is_boilerplate(
    measures: &mut Measures,
    tree: &Tree,
    element: NodeId,
    weight: i32,
    call: &Call<'_>,
) -> Result<bool, ExtractError> {
    let measure = measures.get(tree, element, call)?;
    let counts = measure.tag_counts();
    let hidden = measure.hidden_inputs();
    let [p, img, li, _, embed, input] = counts.map(f64::from);
    let li = li - 100.0;
    let input = input - f64::from(hidden);

    // the text length without surrounding whitespace
    let length = text_length(measures, tree, element, call)?;
    let density = link_density(measures, tree, element, call)?;
    let short = length < MIN_TEXT_LENGTH;
    if (p != 0.0 && img > 1.0 + p * 1.3)
        || (li > p && !LIST_TAGS.contains(&tree.tag(element)))
        || input > p / 3.0
        || (short && (img == 0.0 || img > 2.0))
        || density > if weight >= 25 { 0.5 } else { 0.2 }
        || (embed == 1.0 && length < 75)
        || embed > 1.0
    {
        return Ok(true);
    }
    if length != 0 {
        return Ok(false);
    }
    // kept between long neighbours: the nearest non-empty sibling on each side
    let after = measures.nearest_len(tree, element, true, call)?;
    let before = measures.nearest_len(tree, element, false, call)?;
    let nearest = after.saturating_add(before);
    Ok(nearest <= 1000)
}

#[cfg(test)]
mod tests;
