//! The tag conversions of upstream `htmlprocessing.py`: lists, quotes, code, headings, links and the HTML output.

use std::borrow::Cow;
use std::collections::HashMap;

use compact_str::CompactString;

use crate::cancel::Call;
use crate::context::Ctx;
use crate::courlan::BaseUrl;
use crate::dom::{LiveIter, NodeId, Tree};
use crate::error::{ExtractError, Rejection};
use crate::pystr;
use crate::utils::image_src;
use crate::xml::{delete_element, remove_empty_elements};

use super::{
    CODE_INDICATORS, HTML_TAG_MAPPING, REND_TAG_MAPPING, collect_tagged, has_content, tick,
};

/// The keys of `CONVERSIONS`; `convert` holds the function of each.
// upstream: htmlprocessing.py::CONVERSIONS
pub(super) const CONVERSION_TAGS: &[&str] = &[
    "dl",
    "ol",
    "ul",
    "h1",
    "h2",
    "h3",
    "h4",
    "h5",
    "h6",
    "br",
    "hr",
    "blockquote",
    "pre",
    "del",
    "s",
    "strike",
    "details",
];

/// The classes that mark a documentation permalink anchor (Sphinx `headerlink`, rustdoc `doc-anchor`).
// upstream: htmlprocessing.py::PERMALINK_CLASSES
const PERMALINK_CLASSES: &[&str] = &["headerlink", "doc-anchor"];

/// Converts `ul`, `ol` and `dl` to `list` and the `li`, `dd` and `dt` below to `item`; `dd` and
/// `dt` keep their kind and the number of their `dt`/`dd` pair in `rend`. Checks `call` about every
/// `CHECK_INTERVAL` matched elements; the live walk itself takes no `Call`.
// upstream: htmlprocessing.py::convert_lists
pub fn convert_lists(tree: &mut Tree, elem: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    let kind = tree.node(elem).name.to_string();
    tree.set(elem, "rend", &kind);
    tree.set_name(elem, "list");
    let mut counter = 1usize;
    // a live walk: each item is renamed as the walk passes it
    let tags = ["dd", "dt", "li"];
    let mut walk = LiveIter::new(tree, elem, &tags);
    let mut visited = 0usize;
    while let Some(subelem) = walk.next(tree) {
        tick(&mut visited, call)?;
        // keep track of dd/dt items
        let tag = tree.tag(subelem).to_string();
        if tag == "dd" || tag == "dt" {
            tree.set(subelem, "rend", &format!("{tag}-{counter}"));
            // increment counter after <dd> in description list
            if tag == "dd" {
                counter = counter.saturating_add(1);
            }
        }
        // convert elem tag (needs to happen after the rest)
        tree.set_name(subelem, "item");
    }
    Ok(())
}

/// Converts `blockquote` and `pre` to `quote`, or to `code` for a `pre` that wraps a single
/// `span`, carries highlight.js spans (their attributes are cleared) or has code-like text. Checks
/// `call` about every `CHECK_INTERVAL` nodes.
// upstream: htmlprocessing.py::convert_quotes
pub fn convert_quotes(tree: &mut Tree, elem: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    // lang on a blockquote names a natural language (embedded tweets): no code marker or code language
    if tree.tag(elem) == "blockquote" {
        tree.remove_attr(elem, "lang");
    }
    let is_pre = tree.tag(elem) == "pre";
    let mut hljs = Vec::new();
    if is_pre {
        let spans = collect_tagged(tree, call, tree.iterdescendants(elem, &[]), &["span"])?;
        hljs = spans
            .into_iter()
            .filter(|&span| {
                tree.get(span, "class")
                    .is_some_and(|class| class.starts_with("hljs"))
            })
            .collect();
    }
    for &subelem in &hljs {
        tree.clear_attrs(subelem);
    }
    // a pre is code if it wraps a single span, carries highlight.js spans or code-like text
    let is_code = is_pre
        && ((tree.child_count(elem) == 1
            && tree
                .first_child(elem)
                .is_some_and(|child| tree.tag(child) == "span"))
            || !hljs.is_empty()
            || {
                let text = tree.node(elem).text.as_deref().unwrap_or("");
                CODE_INDICATORS
                    .iter()
                    .any(|indicator| text.contains(indicator))
            });
    // a quote from a pre is preformatted text, not a quotation: keep its origin
    if is_pre && !is_code {
        tree.set(elem, "rend", "pre");
    }
    tree.set_name(elem, if is_code { "code" } else { "quote" });
    Ok(())
}

/// Turns a heading into `head`, with its attributes dropped and its old tag in `rend`.
// upstream: htmlprocessing.py::convert_headings
pub fn convert_headings(tree: &mut Tree, elem: NodeId) {
    let kind = tree.node(elem).name.to_string();
    tree.clear_attrs(elem);
    tree.set(elem, "rend", &kind);
    tree.set_name(elem, "head");
}

/// Turns `br` and `hr` into `lb`.
// upstream: htmlprocessing.py::convert_line_breaks
pub fn convert_line_breaks(tree: &mut Tree, elem: NodeId) {
    tree.set_name(elem, "lb");
}

/// Turns `del`, `s` and `strike` into `del` with `rend="overstrike"`.
// upstream: htmlprocessing.py::convert_deletions
pub fn convert_deletions(tree: &mut Tree, elem: NodeId) {
    tree.set_name(elem, "del");
    tree.set(elem, "rend", "overstrike");
}

/// Turns `details` into `div` and the `summary` elements below it into `head`. Checks `call` about
/// every `CHECK_INTERVAL` matched elements; the live walk itself takes no `Call`.
// upstream: htmlprocessing.py::convert_details
pub fn convert_details(tree: &mut Tree, elem: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    tree.set_name(elem, "div");
    let tags = ["summary"];
    let mut walk = LiveIter::new(tree, elem, &tags);
    let mut visited = 0usize;
    while let Some(subelem) = walk.next(tree) {
        tick(&mut visited, call)?;
        tree.set_name(subelem, "head");
    }
    Ok(())
}

/// The conversion `CONVERSIONS` holds for the tag of `elem`; one arm per entry of `CONVERSION_TAGS`.
// upstream: htmlprocessing.py::CONVERSIONS
fn convert(tree: &mut Tree, elem: NodeId, call: &Call<'_>) -> Result<(), ExtractError> {
    match tree.tag(elem) {
        "dl" | "ol" | "ul" => convert_lists(tree, elem, call),
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            convert_headings(tree, elem);
            Ok(())
        }
        "br" | "hr" => {
            convert_line_breaks(tree, elem);
            Ok(())
        }
        "blockquote" | "pre" => convert_quotes(tree, elem, call),
        "del" | "s" | "strike" => {
            convert_deletions(tree, elem);
            Ok(())
        }
        "details" => convert_details(tree, elem, call),
        _ => Ok(()),
    }
}

/// Turns a link into `ref` with only a `target` attribute, resolved against `base` (empty for
/// none; a target that cannot be resolved stays as it is). A target the pass's base budget in `ctx`
/// cannot cover stays as it is too (D-38).
// upstream: htmlprocessing.py::convert_link
pub(crate) fn convert_link(tree: &mut Tree, elem: NodeId, base: &BaseUrl<'_>, ctx: &Ctx<'_>) {
    tree.set_name(elem, "ref");
    let target = tree.get(elem, "href").map(str::to_string);
    tree.clear_attrs(elem);
    let Some(mut target) = target.filter(|target| !target.is_empty()) else {
        return;
    };
    // convert relative URLs
    if !base.is_empty() && !ctx.base_exhausted() {
        // a base or target that cannot be parsed resolves to the empty string, as `safe_relative_url` does
        let resolved = base.resolve(&target).unwrap_or_default();
        // deviation: D-38 (a target the base budget cannot cover keeps its raw form)
        if !resolved.is_empty() && ctx.spend_base(resolved.len().saturating_sub(target.len())) {
            target = resolved;
        }
    }
    tree.set(elem, "target", &target);
}

/// Whether an `a` inside a heading is a documentation permalink: a same-page fragment target
/// longer than `#` and one of `PERMALINK_CLASSES` among its classes.
// upstream: htmlprocessing.py::_is_permalink_anchor
fn is_permalink_anchor(tree: &Tree, element: NodeId) -> bool {
    tree.get(element, "href")
        .is_some_and(|target| target.starts_with('#') && target.len() > 1)
        && pystr::split_whitespace(tree.get(element, "class").unwrap_or(""))
            .any(|class| PERMALINK_CLASSES.contains(&class))
}

/// Deletes the permalink anchors inside the heading `heading`, keeping their tails, and each
/// wrapper an anchor leaves with no text and no child, up to but excluding the heading. Serves
/// `convert_tags`; it matches no single upstream function.
fn drop_permalink_anchors(
    tree: &mut Tree,
    heading: NodeId,
    call: &Call<'_>,
) -> Result<(), ExtractError> {
    let mut visited = 0usize;
    for anchor in collect_tagged(tree, call, tree.iter(heading, &[]), &["a"])? {
        tick(&mut visited, call)?;
        if !is_permalink_anchor(tree, anchor) {
            continue;
        }
        let mut parent = tree.node(anchor).parent();
        delete_element(tree, anchor, true);
        // an emptied formatting wrapper must not survive and swallow its tail
        while let Some(wrapper) = parent.filter(|&wrapper| {
            wrapper != heading
                && !has_content(tree.node(wrapper).text.as_deref())
                && tree.child_count(wrapper) == 0
        }) {
            parent = tree.node(wrapper).parent();
            delete_element(tree, wrapper, true);
        }
    }
    Ok(())
}

/// The `source` that holds the image URLs of an `img`: the nearest ancestor `source` (lxml nests
/// the `img` in the `source` it follows), else the nearest preceding sibling `source` (a closed
/// `<source />`). `earlier` maps a node to the nearest `source` among its preceding siblings; a
/// walk records every sibling it passes, so a later image of the same parent stops at the first one
/// already known. Serves `convert_tags`; it matches no
/// single upstream function.
fn picture_source(
    tree: &Tree,
    img: NodeId,
    earlier: &mut HashMap<NodeId, Option<NodeId>>,
) -> Option<NodeId> {
    if let Some(ancestor) = tree.iterancestors(img, &["source"]).next() {
        return Some(ancestor);
    }
    let mut walked = vec![img];
    let mut previous = tree.node(img).prev_sibling();
    let found = loop {
        let Some(node) = previous else {
            break None;
        };
        if tree.tag(node) == "source" {
            break Some(node);
        }
        if let Some(&known) = earlier.get(&node) {
            break known;
        }
        walked.push(node);
        previous = tree.node(node).prev_sibling();
    };
    for node in walked {
        earlier.insert(node, found);
    }
    found
}

/// Moves `graphic` out of `link` to just before it. The text that followed the image stays where
/// the image was: it joins the previous sibling's tail, or the parent's text. Serves
/// `convert_tags`; it matches no single upstream function.
fn lift_graphic(tree: &mut Tree, link: NodeId, graphic: NodeId) {
    // add_previous would carry the tail text along, out of the link and in front of it
    if let Some(parent) = tree.node(graphic).parent()
        && let Some(tail) = tree.node_mut(graphic).tail.take_if(|tail| !tail.is_empty())
    {
        let target = match tree.node(graphic).prev_sibling() {
            Some(previous) => &mut tree.node_mut(previous).tail,
            None => &mut tree.node_mut(parent).text,
        };
        target
            .get_or_insert_with(CompactString::default)
            .push_str(&tail);
    }
    tree.add_previous(link, graphic);
}

/// Simplifies the markup below `root` and converts the relevant HTML tags to the XML standard of
/// the pipeline; `url` is the document base URL that relative links resolve against. Checks
/// `ctx.call` before each walk and about every `CHECK_INTERVAL` matched elements of a walk; the
/// live walks themselves take no `Call`, so one walk runs unchecked, bounded by `max_nodes`.
// upstream: htmlprocessing.py::convert_tags
pub fn convert_tags(
    tree: &mut Tree,
    root: NodeId,
    ctx: &Ctx<'_>,
    url: Option<&str>,
) -> Result<(), ExtractError> {
    let call = ctx.call;
    let options = &ctx.options;
    call.check()?;
    // upstream edits inside `tree.iter(...)` in each loop below, hence the live walks
    // documentation permalinks are decoration: dropped before the link pass, while their classes exist
    let headings = ["h1", "h2", "h3", "h4", "h5", "h6"];
    let mut walk = LiveIter::new(tree, root, &headings);
    let mut visited = 0usize;
    while let Some(heading) = walk.next(tree) {
        tick(&mut visited, call)?;
        drop_permalink_anchors(tree, heading, call)?;
    }
    if !options.links {
        // delete links for faster processing
        let containers: &[&str] = if options.tables {
            &["div", "li", "p", "table"]
        } else {
            &["div", "li", "p"]
        };
        // necessary for further detection, the tree root does not count as a container
        let tags = ["a"];
        let mut walk = LiveIter::new(tree, root, &tags);
        let mut visited = 0usize;
        while let Some(elem) = walk.next(tree) {
            tick(&mut visited, call)?;
            if tree
                .iterancestors(elem, containers)
                .next()
                .is_some_and(|container| container != root)
            {
                tree.set_name(elem, "ref");
            }
        }
        // strip the rest
        tree.strip_tags(root, &["a"]);
    } else {
        let base = BaseUrl::new(url.unwrap_or_default());
        let tags = ["a", "ref"];
        let mut walk = LiveIter::new(tree, root, &tags);
        let mut visited = 0usize;
        while let Some(elem) = walk.next(tree) {
            tick(&mut visited, call)?;
            convert_link(tree, elem, &base, ctx);
        }
    }

    // Yoast FAQ blocks: question headers are bold but act as titles (#471)
    call.check()?;
    let tags = ["strong"];
    let mut walk = LiveIter::new(tree, root, &tags);
    let mut visited = 0usize;
    while let Some(elem) = walk.next(tree) {
        tick(&mut visited, call)?;
        if tree
            .get(elem, "class")
            .unwrap_or("")
            .contains("schema-faq-question")
        {
            tree.clear_attrs(elem);
            tree.set(elem, "rend", "h3");
            tree.set_name(elem, "head");
        }
    }

    // an empty sup/sub carries nothing to raise or lower, and process_node() would later
    // hand it the following text as its own, so the marker would wrap the wrong words.
    // The tail is kept in every focus mode, unlike the pruning of CUT_EMPTY_ELEMS.
    call.check()?;
    let tags = ["sub", "sup"];
    let mut walk = LiveIter::new(tree, root, &tags);
    let mut visited = 0usize;
    while let Some(elem) = walk.next(tree) {
        tick(&mut visited, call)?;
        if !has_content(tree.node(elem).text.as_deref()) && tree.child_count(elem) == 0 {
            delete_element(tree, elem, true);
        }
    }

    let rend_tags: Vec<&str> = REND_TAG_MAPPING.iter().map(|&(tag, _)| tag).collect();
    call.check()?;
    if options.formatting {
        let mut walk = LiveIter::new(tree, root, &rend_tags);
        let mut visited = 0usize;
        while let Some(elem) = walk.next(tree) {
            tick(&mut visited, call)?;
            let rend = REND_TAG_MAPPING
                .iter()
                .find(|&&(tag, _)| tree.tag(elem) == tag)
                .map_or("", |&(_, rend)| rend);
            tree.clear_attrs(elem);
            tree.set(elem, "rend", rend);
            tree.set_name(elem, "hi");
        }
    } else {
        tree.strip_tags(root, &rend_tags);
    }

    // <q> is an inline quotation: unwrapped, it stays in its sentence
    tree.strip_tags(root, &["q"]);

    // iterate over all concerned elements
    call.check()?;
    let mut walk = LiveIter::new(tree, root, CONVERSION_TAGS);
    let mut visited = 0usize;
    while let Some(elem) = walk.next(tree) {
        tick(&mut visited, call)?;
        convert(tree, elem, call)?;
    }

    // images
    if options.images {
        call.check()?;
        let tags = ["img"];
        let mut walk = LiveIter::new(tree, root, &tags);
        let mut visited = 0usize;
        let mut earlier = HashMap::new();
        while let Some(elem) = walk.next(tree) {
            tick(&mut visited, call)?;
            // <picture>: an image without a usable source takes the URLs of its <source>
            if image_src(tree, elem).is_none()
                && let Some(source) = picture_source(tree, elem, &mut earlier)
            {
                for attr in ["srcset", "data-srcset"] {
                    let value = tree.get(source, attr).filter(|value| !value.is_empty());
                    if let Some(value) = value.map(str::to_owned) {
                        tree.set(elem, attr, &value);
                    }
                }
            }
            tree.set_name(elem, "graphic");
        }
        // move images out of links to prevent duplication/loss
        if options.links {
            // `list(tree.iter("ref"))`: collected before the moves
            let refs = collect_tagged(tree, call, tree.iter(root, &[]), &["ref"])?;
            let mut visited = 0usize;
            for link in refs {
                tick(&mut visited, call)?;
                let graphics = collect_tagged(tree, call, tree.iter(link, &[]), &["graphic"])?;
                for &graphic in &graphics {
                    lift_graphic(tree, link, graphic);
                }
                // remove ref if it only contained images (no text),
                // its leftover children (picture, source) would
                // otherwise trigger justext fallback and lose images
                if !graphics.is_empty()
                    && tree
                        .itertext(link)
                        .all(|piece| pystr::strip(piece).is_empty())
                {
                    delete_element(tree, link, true);
                }
            }
        }
    }
    Ok(())
}

/// The HTML tag `element` becomes, `None` for an element that stays as it is. Fails with
/// `InvalidValue` where upstream raises: a `hi` whose `rend` is not in `HTML_TAG_MAPPING`
/// (`KeyError`, an empty `rend` included: the `#i` default is for an absent attribute) and a `head`
/// level that Python `int` rejects (`ValueError`).
// upstream: htmlprocessing.py::HTML_CONVERSIONS
fn html_conversion(
    tree: &Tree,
    element: NodeId,
) -> Result<Option<Cow<'static, str>>, ExtractError> {
    let invalid = || ExtractError::Rejected(Rejection::InvalidValue);
    let tag = tree.tag(element);
    Ok(Some(Cow::Borrowed(match tag {
        "list" if tree.get(element, "rend") == Some("ol") => "ol",
        "list" => "ul",
        "item" => "li",
        "code" => "pre",
        "quote" => "blockquote",
        "lb" => "br",
        "graphic" => "img",
        "ref" => "a",
        "row" => "tr",
        "cell" if tree.get(element, "role") == Some("head") => "th",
        "cell" => "td",
        "head" => {
            // `rend[1:]`: whatever follows the first character, `h` in practice
            let mut rend = tree.get(element, "rend").unwrap_or("h3").chars();
            rend.next();
            return Ok(Some(Cow::Owned(format!(
                "h{}",
                pystr::int_str(rend.as_str())?
            ))));
        }
        "hi" => {
            let rend = tree.get(element, "rend").unwrap_or("#i");
            HTML_TAG_MAPPING
                .iter()
                .find(|(key, _)| *key == rend)
                .map(|(_, html_tag)| *html_tag)
                .ok_or_else(invalid)?
        }
        _ => return Ok(None),
    })))
}

/// Converts the XML elements below `body` to HTML in place (`list` to `ol` for `rend="ol"` and `ul`
/// otherwise, `hi` to its formatting tag, `ref` to `a` with its `target` as `href`...), renames
/// `body` itself to `body` whatever its tag, and returns a new `html` element with it appended. A
/// converted element loses its attributes, except `a` (which gets `href`) and `img` (which keeps
/// all); an element that is not converted keeps its own. Checks `call` about every `CHECK_INTERVAL`
/// elements.
// upstream: htmlprocessing.py::convert_to_html
pub fn convert_to_html(
    tree: &mut Tree,
    body: NodeId,
    call: &Call<'_>,
) -> Result<NodeId, ExtractError> {
    let mut walk = LiveIter::new(tree, body, &[]);
    let mut visited = 0usize;
    while let Some(element) = walk.next(tree) {
        tick(&mut visited, call)?;
        let Some(name) = html_conversion(tree, element)? else {
            continue;
        };
        tree.set_name(element, &name);
        match &*name {
            "a" => {
                let target = tree.remove_attr(element, "target");
                tree.set(element, "href", target.as_deref().unwrap_or(""));
            }
            "img" => {}
            _ => tree.clear_attrs(element),
        }
    }
    tree.set_name(body, "body");
    let html = tree.new_element("html");
    tree.append(html, body);
    Ok(html)
}

/// Converts the tree below `body` to HTML and returns it indented, without the line break after
/// the root. Consumes `body` and `comments`: they are changed in place, so a caller must not read
/// them afterwards. Empty elements are removed from both first. A `comments` that keeps a child or
/// text other than whitespace is moved to the end of `body`, as a `section` with the class
/// `comments`. With `meta`,
/// a `head` first in `html` holds one `meta` element per `(name, content)` pair, and is empty for
/// an empty slice. Fails with `InvalidValue` where [`convert_to_html`] does; checks `call` before
/// it serializes.
// upstream: htmlprocessing.py::build_html_output
pub fn build_html_output(
    tree: &mut Tree,
    body: NodeId,
    comments: Option<NodeId>,
    meta: Option<&[(&str, &str)]>,
    call: &Call<'_>,
) -> Result<String, ExtractError> {
    remove_empty_elements(tree, body, call)?;
    if let Some(section) = comments {
        remove_empty_elements(tree, section, call)?;
        let has_text = tree
            .node(section)
            .text
            .as_deref()
            .is_some_and(|text| !pystr::strip(text).is_empty());
        if tree.first_child(section).is_some() || has_text {
            tree.set_name(section, "section");
            tree.set(section, "class", "comments");
            tree.append(body, section);
        }
    }
    let html = convert_to_html(tree, body, call)?;
    if let Some(items) = meta {
        let head = tree.new_element("head");
        for (name, content) in items {
            let item = tree.new_element("meta");
            tree.set(item, "name", name);
            tree.set(item, "content", content);
            tree.append(head, item);
        }
        tree.insert(html, 0, head);
    }
    call.check()?;
    Ok(pystr::strip(&tree.tostring(html, true, false)).to_owned())
}
