//! The JSON-LD `keywords` reader of upstream `json_metadata.py`.

use crate::cancel::Call;
use crate::error::ExtractError;
use crate::html_processing::tick;
use crate::pyjson::{Json, JsonRef};
use crate::pystr;
use crate::utils::as_list;

/// The most keywords a JSON-LD article may list; a longer list is rather the article text.
// upstream: json_metadata.py::MAX_KEYWORDS
const MAX_KEYWORDS: usize = 50;

/// The keywords of a JSON-LD `keywords` value: a string split on commas, or the strings of a list
/// (any other value counts as a list of one), each stripped, without the empty ones and the URLs. A
/// list of more than `MAX_KEYWORDS` keywords gives none.
// upstream: json_metadata.py::_json_keywords
pub(super) fn json_keywords(
    json: &Json,
    value: JsonRef,
    call: &Call<'_>,
) -> Result<Vec<String>, ExtractError> {
    let mut visited = 0;
    let mut keywords = Vec::new();
    let mut keep = |item: &str| -> Result<(), ExtractError> {
        tick(&mut visited, call)?;
        let keyword = pystr::strip(item);
        if !keyword.is_empty()
            && !keyword.starts_with("http://")
            && !keyword.starts_with("https://")
        {
            keywords.push(keyword.to_owned());
        }
        Ok(())
    };
    match json.as_str(value) {
        Some(text) => text.split(',').try_for_each(&mut keep)?,
        None => as_list(json, Some(value))
            .into_iter()
            .filter_map(|item| json.as_str(item))
            .try_for_each(&mut keep)?,
    }
    if keywords.len() > MAX_KEYWORDS {
        keywords.clear();
    }
    Ok(keywords)
}
