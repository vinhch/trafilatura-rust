//! The block walk of upstream `json_metadata.py`: which JSON-LD nodes `process_parent` reads, and the
//! image of the first article node.

use std::collections::HashMap;

use crate::cancel::Call;
use crate::error::ExtractError;
use crate::html_processing::tick;
use crate::pyjson::{Json, JsonRef, Kind};
use crate::pystr;
use crate::utils::as_list;

use super::{
    AuthorList, CONTEXT_MAX_FRAMES, Document, JSON_ARTICLE_SCHEMA, JSON_SCHEMA_ORG, JsonFailure,
    Raised, process_parent,
};

/// Whether a JSON-LD `@context` refers to schema.org: a string, an object with a schema.org `@vocab`, or
/// a list holding one of these. Upstream recurses; a `RecursionError` there is [`JsonFailure::Raised`]
/// here, at the depth `CONTEXT_MAX_FRAMES` gives, found by a walk over an explicit stack.
// upstream: json_metadata.py::is_schema_org_context
// deviation: D-10
fn is_schema_org_context(
    json: &Json,
    context: JsonRef,
    call: &Call<'_>,
) -> Result<bool, JsonFailure> {
    let mut visited = 0;
    // each node with the frames upstream has entered above it
    let mut pending = vec![(context, 0_usize)];
    while let Some((node, frames)) = pending.pop() {
        tick(&mut visited, call)?;
        if frames > CONTEXT_MAX_FRAMES {
            return Err(Raised.into());
        }
        match json.kind(node) {
            Kind::Str => {
                let matches = json.as_str(node).is_some_and(|text| {
                    JSON_SCHEMA_ORG
                        .as_ref()
                        .is_some_and(|regex| regex.is_match(text))
                });
                if matches {
                    return Ok(true);
                }
            }
            Kind::Object => match json.get(node, "@vocab") {
                Some(vocab) => pending.push((vocab, frames + 1)),
                // upstream calls itself on the absent `@vocab` too
                None if frames + 1 > CONTEXT_MAX_FRAMES => return Err(Raised.into()),
                None => {}
            },
            Kind::List => {
                // the generator of `any()` runs even when the list is empty
                if frames + 1 > CONTEXT_MAX_FRAMES {
                    return Err(Raised.into());
                }
                let mut items: Vec<(JsonRef, usize)> =
                    json.items(node).map(|item| (item, frames + 2)).collect();
                // the stack pops the first item first
                items.reverse();
                pending.extend(items);
            }
            Kind::Null | Kind::Bool | Kind::Number => {}
        }
    }
    Ok(false)
}

/// Whether one of the `@type` strings of `node`, an object, names an article schema. Checks `call`
/// about every `CHECK_INTERVAL` types.
fn is_article_node(json: &Json, node: JsonRef, call: &Call<'_>) -> Result<bool, ExtractError> {
    let mut visited = 0;
    for kind in as_list(json, json.get(node, "@type")) {
        tick(&mut visited, call)?;
        if json
            .as_str(kind)
            .is_some_and(|kind| JSON_ARTICLE_SCHEMA.contains(&pystr::lower(kind).as_str()))
        {
            return Ok(true);
        }
    }
    Ok(false)
}

/// The image of an article, read without inferring one from publisher logos: the first item of `value`
/// that is a non-blank string, or an object whose `url` or `contentUrl` is one. An object with neither
/// takes them from the node of `references` that its `@id` names. Checks `call` about every
/// `CHECK_INTERVAL` items.
// upstream: json_metadata.py::extract_json_image
fn extract_json_image(
    json: &Json,
    value: JsonRef,
    references: &HashMap<&str, JsonRef>,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let truthy =
        |node: JsonRef, key: &str| json.get(node, key).filter(|&found| json.is_truthy(found));
    let mut visited = 0;
    for item in as_list(json, Some(value)) {
        tick(&mut visited, call)?;
        let candidate = if json.kind(item) == Kind::Object {
            let reference = json.get(item, "@id").and_then(|id| json.as_str(id));
            let node = match reference {
                Some(id)
                    if truthy(item, "url").is_none() && truthy(item, "contentUrl").is_none() =>
                {
                    references.get(id).copied().unwrap_or(item)
                }
                _ => item,
            };
            // `url or contentUrl`
            truthy(node, "url").or_else(|| json.get(node, "contentUrl"))
        } else {
            Some(item)
        };
        let text = candidate
            .and_then(|found| json.as_str(found))
            .map(pystr::strip)
            .filter(|text| !text.is_empty());
        if let Some(text) = text {
            return Ok(Some(text.to_owned()));
        }
    }
    Ok(None)
}

/// Parses and extracts the metadata of JSON-LD data: `schema` is one node or a list of them. Each
/// node with a schema.org `@context` gives its own parts or the nodes of its `@graph` or
/// `liveBlogUpdate`; the parts are processed once. An empty `image` of `metadata` becomes the image of the
/// first article part that has one. `authors` and `backup` go to `process_parent`. Checks `call` about
/// every `CHECK_INTERVAL` parts.
// upstream: json_metadata.py::extract_json
pub fn extract_json(
    json: &Json,
    schema: JsonRef,
    metadata: &mut Document,
    authors: &mut AuthorList,
    backup: Option<&str>,
    call: &Call<'_>,
) -> Result<(), JsonFailure> {
    // collect content from every valid block, then process once (no short-circuit on a flat object)
    let mut parents: Vec<JsonRef> = Vec::new();
    let mut visited = 0;
    for parent in as_list(json, Some(schema)) {
        tick(&mut visited, call)?;
        // a block that is no object is skipped
        if json.kind(parent) != Kind::Object {
            continue;
        }
        let is_schema_org = match json.get(parent, "@context") {
            Some(context) => is_schema_org_context(json, context, call)?,
            None => false,
        };
        if !is_schema_org {
            continue;
        }
        if let Some(graph) = json.get(parent, "@graph") {
            parents.extend(as_list(json, Some(graph)));
        } else if json
            .get(parent, "@type")
            .and_then(|type_| json.as_str(type_))
            .is_some_and(|type_| pystr::lower(type_).contains("liveblogposting"))
            && let Some(update) = json.get(parent, "liveBlogUpdate")
        {
            parents.extend(as_list(json, Some(update)));
        } else {
            parents.push(parent);
        }
    }

    // the image of the first article node
    if metadata.image.as_deref().is_none_or(str::is_empty) {
        let mut references = HashMap::new();
        let mut visited = 0;
        for &node in &parents {
            tick(&mut visited, call)?;
            if json.kind(node) != Kind::Object {
                continue;
            }
            if let Some(id) = json.get(node, "@id").and_then(|id| json.as_str(id)) {
                references.insert(id, node);
            }
        }
        let mut visited = 0;
        for &node in &parents {
            tick(&mut visited, call)?;
            if json.kind(node) != Kind::Object || !is_article_node(json, node, call)? {
                continue;
            }
            metadata.image = match json.get(node, "image") {
                Some(image) => extract_json_image(json, image, &references, call)?,
                None => None,
            };
            if metadata.image.is_some() {
                break;
            }
        }
    }

    process_parent(json, &parents, metadata, authors, backup, call)
}
