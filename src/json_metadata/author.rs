//! The author readers of upstream `json_metadata.py`: author names, their joining and normalization.

use std::borrow::Cow;
use std::sync::LazyLock;

use regex::{NoExpand, Regex};

use crate::cancel::Call;
use crate::error::ExtractError;
use crate::html_processing::tick;
use crate::pyhtml::unescape;
use crate::pyjson::{Json, JsonRef, Kind};
use crate::pystr::{self, compile_py, ignore_case_i};
use crate::settings::Document;
use crate::utils::{HTML_STRIP_TAGS, as_list, trim};

use super::{JsonFailure, Raised, compile, sub_all};

/// The name parts of a `Person`, in the order upstream joins them.
// upstream: json_metadata.py::AUTHOR_ATTRS
const AUTHOR_ATTRS: [&str; 3] = ["givenName", "additionalName", "familyName"];

/// A leading credit of an author: up to four words before `by` (`This article was written by`), or one
/// of the role words `written by`, `von`, `from`. `[a-z]` takes U+0130 and U+0131 under
/// `re.IGNORECASE`, which Rust's `(?i)` does not, and each `i` of the words does too; the class
/// `[\wäöüß]` holds both letters already and is closed under case, so it is compiled case-sensitive.
// upstream: json_metadata.py::AUTHOR_PREFIX
pub static AUTHOR_PREFIX: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let words = ignore_case_i("written by|words by|words|by|von|from|por|par|door");
    compile_py(&format!(
        r"(?i)\A(?:(?:(?-i:[@W@äöüß])+[@S@]+){{0,4}}?by(?:[@S@]+|\z)|(?:[a-zäöüßİı]+(?:ed|t))? ?(?:{words}) )"
    ))
});

/// From the first digit that starts a number to the end: a digit after a word boundary that another
/// character follows, or a digit run followed by a space. Upstream's `(?:\b\d.|\d+\s).*$` needs a
/// non-word character before the digit; the pattern takes it as group 1 and the replacement puts it
/// back. `$` is `\z`: the author holds no newline here, `trim` having turned each into a space.
// upstream: json_metadata.py::AUTHOR_REMOVE_NUMBERS
pub static AUTHOR_REMOVE_NUMBERS: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(r"(?:(?:\A|([^@W@]))[@D@].|[@D@]+[@S@]).*\z"));

/// A twitter handle.
// upstream: json_metadata.py::AUTHOR_TWITTER
pub static AUTHOR_TWITTER: LazyLock<Option<Regex>> = LazyLock::new(|| compile_py(r"@[@W@]+"));

/// Characters that stand for a space.
// upstream: json_metadata.py::AUTHOR_REPLACE_JOIN
pub static AUTHOR_REPLACE_JOIN: LazyLock<Option<Regex>> = LazyLock::new(|| compile(r"[._+]"));

/// A nickname in quotes or brackets.
// upstream: json_metadata.py::AUTHOR_REMOVE_NICKNAME
pub static AUTHOR_REMOVE_NICKNAME: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile(r#"["‘({\[’'][^"]+?[‘’"')\]}]"#));

/// Trailing non-word characters, and special characters anywhere.
// upstream: json_metadata.py::AUTHOR_REMOVE_SPECIAL
pub static AUTHOR_REMOVE_SPECIAL: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(r"[^@W@]+\z|[:()?*$#!%/<>{}~¿]"));

/// A preposition and what follows it. Upstream starts with `\b\s+`, a word boundary before a space, that
/// is a word character before the space; the pattern takes that character as group 1 and the
/// replacement puts it back.
// upstream: json_metadata.py::AUTHOR_REMOVE_PREPOSITION
pub static AUTHOR_REMOVE_PREPOSITION: LazyLock<Option<Regex>> = LazyLock::new(|| {
    let prepositions = ignore_case_i("am|on|for|at|in|to|from|of|via|with|—|-|–");
    compile_py(&format!(
        r"(?i)(?-i:([@W@]))[@S@]+(?:{prepositions})[@S@]+.*"
    ))
});

/// Separators between authors. `(?:^|\W)` and `(?:$|\W)` take `\A` and `\z`; a final newline that
/// upstream's `$` leaves out of the match is a piece that `trim` empties.
// upstream: json_metadata.py::AUTHOR_SPLIT
pub static AUTHOR_SPLIT: LazyLock<Option<Regex>> =
    LazyLock::new(|| compile_py(r"(?i)/|;|,|\||&|(?:\A|(?-i:[^@W@]))[ua]nd(?:\z|(?-i:[^@W@]))"));

/// Emoji ranges: dingbats, emoticons, miscellaneous symbols, transport and the supplemental sets.
// upstream: json_metadata.py::AUTHOR_EMOJI_REMOVE
pub static AUTHOR_EMOJI_REMOVE: LazyLock<Option<Regex>> = LazyLock::new(|| {
    compile(
        r"[\x{2700}-\x{27BE}\x{1F600}-\x{1F64F}\x{2600}-\x{26FF}\x{1F300}-\x{1F5FF}\x{1F900}-\x{1F9FF}\x{1FA70}-\x{1FAFF}\x{1F680}-\x{1F6FF}]+",
    )
});

/// `[A-ZÀ-Þ]`, which holds U+00D7.
fn is_dateline_capital(c: char) -> bool {
    matches!(c, 'A'..='Z' | 'À'..='Þ')
}

/// One of `,;|/&`, the separators of a byline.
fn is_byline_separator(c: char) -> bool {
    matches!(c, ',' | ';' | '|' | '/' | '&')
}

/// The index of the first character at or after `from` that is no Python whitespace.
fn skip_space(chars: &[char], from: usize) -> usize {
    chars
        .iter()
        .enumerate()
        .skip(from)
        .find(|&(_, &c)| !pystr::is_space(c))
        .map_or(chars.len(), |(index, _)| index)
}

/// Whether `word` stands at `at`.
fn has_word(chars: &[char], at: usize, word: &str) -> bool {
    word.chars()
        .enumerate()
        .all(|(offset, letter)| chars.get(at + offset) == Some(&letter))
}

/// The end of `(?:,\s*[A-ZÀ-Þ][^\s,;|/&]*)` at the comma at `comma`: a one-word region.
fn dateline_region_end(chars: &[char], comma: usize) -> Option<usize> {
    let capital = skip_space(chars, comma + 1);
    if !chars.get(capital).copied().is_some_and(is_dateline_capital) {
        return None;
    }
    let word_end = chars
        .iter()
        .enumerate()
        .skip(capital + 1)
        .find(|&(_, &c)| pystr::is_space(c) || is_byline_separator(c))
        .map_or(chars.len(), |(index, _)| index);
    Some(word_end)
}

/// The lookahead `(?=\s+(?:and|with)\s+|\s*[,;|/&]|$)` at `at`.
fn dateline_stops(chars: &[char], at: usize) -> bool {
    let word = skip_space(chars, at);
    if chars.get(word).copied().is_some_and(is_byline_separator) {
        return true;
    }
    if word > at {
        for conjunction in ["and", "with"] {
            let after = word + conjunction.len();
            if has_word(chars, word, conjunction) && skip_space(chars, after) > after {
                return true;
            }
        }
    }
    // `$` also matches before a final newline
    at == chars.len() || (at + 1 == chars.len() && chars.get(at) == Some(&'\n'))
}

/// The end of the dateline whose place starts at `from`, after its first capital: the lazy
/// `[^,;|/&]*?` stops at the first position where the lookahead holds, taking the optional one-word
/// region first at a comma. A separator or the end always stops it, so a match is certain.
fn dateline_end(chars: &[char], from: usize) -> usize {
    let mut at = from;
    loop {
        if chars.get(at) == Some(&',')
            && let Some(region_end) = dateline_region_end(chars, at)
            && dateline_stops(chars, region_end)
        {
            return region_end;
        }
        if dateline_stops(chars, at) {
            return at;
        }
        at = match chars.get(at) {
            // inside a run of spaces the lookahead only changes at the run's end and before a final newline
            Some(&c) if pystr::is_space(c) => {
                let run_end = skip_space(chars, at);
                match chars.last() {
                    Some('\n') if run_end == chars.len() && chars.len() - 1 > at => chars.len() - 1,
                    _ => run_end,
                }
            }
            _ => at + 1,
        };
    }
}

/// `AUTHOR_DATELINE.sub("", text)`: a place the story was filed from (`in` or `reporting from`, then a
/// capitalised word) with the one-word region after its comma, up to the next person. The pattern
/// has a lookahead, which the `regex` crate lacks.
// upstream: json_metadata.py::AUTHOR_DATELINE
fn remove_datelines(text: &str) -> Cow<'_, str> {
    let chars: Vec<char> = text.chars().collect();
    let mut kept = String::new();
    let mut copied = 0;
    let mut at = 0;
    while at < chars.len() {
        if !chars.get(at).copied().is_some_and(pystr::is_space) {
            at += 1;
            continue;
        }
        // a failed attempt fails the same from every position of the run of spaces
        let keyword = skip_space(&chars, at);
        let after_keyword = if has_word(&chars, keyword, "in") {
            Some(keyword + 2)
        } else if has_word(&chars, keyword, "reporting") {
            let from = skip_space(&chars, keyword + 9);
            (from > keyword + 9 && has_word(&chars, from, "from")).then_some(from + 4)
        } else {
            None
        };
        let capital = after_keyword.map(|end| (end, skip_space(&chars, end)));
        match capital {
            Some((end, capital))
                if capital > end
                    && chars.get(capital).copied().is_some_and(is_dateline_capital) =>
            {
                kept.extend(chars.get(copied..at).unwrap_or_default());
                copied = dateline_end(&chars, capital + 1);
                at = copied;
            }
            _ => at = keyword,
        }
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    kept.extend(chars.get(copied..).unwrap_or_default());
    Cow::Owned(kept)
}

/// `[A-Za-z0-9._%+-]`, the characters of an address before `@`.
fn is_email_local(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '%' | '+' | '-')
}

/// `[A-Za-z0-9.-]`, the characters of an address after `@`.
fn is_email_domain(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '.' | '-')
}

/// Whether `\b` holds at `at`: a word character on one side of it only.
fn is_word_boundary(chars: &[char], at: usize) -> bool {
    let before = at
        .checked_sub(1)
        .and_then(|index| chars.get(index))
        .is_some_and(|&c| pystr::is_word(c));
    let after = chars.get(at).is_some_and(|&c| pystr::is_word(c));
    before != after
}

/// The end of `[A-Za-z0-9.-]+\.[A-Za-z]{2,}\b` after the `@` at `at`. The domain gives back characters
/// from its end until a dot starts a top-level domain that a non-word character or the end follows.
fn email_domain_end(chars: &[char], at: usize) -> Option<usize> {
    let domain_end = chars
        .iter()
        .enumerate()
        .skip(at + 1)
        .find(|&(_, &c)| !is_email_domain(c))
        .map_or(chars.len(), |(index, _)| index);
    (at + 2..domain_end).rev().find_map(|dot| {
        if chars.get(dot) != Some(&'.') {
            return None;
        }
        let tld_end = chars
            .iter()
            .enumerate()
            .skip(dot + 1)
            .find(|&(_, &c)| !c.is_ascii_alphabetic())
            .map_or(chars.len(), |(index, _)| index);
        // a shorter top-level domain leaves a letter after it, which is a word character
        (tld_end >= dot + 3 && is_word_boundary(chars, tld_end)).then_some(tld_end)
    })
}

/// `AUTHOR_EMAIL.sub("", text)`: an address, from the first position of its local part that is a word
/// boundary to the boundary after its top-level domain. The pattern has `\b`, which differs from the
/// `regex` crate's.
// upstream: json_metadata.py::AUTHOR_EMAIL
fn remove_emails(text: &str) -> Cow<'_, str> {
    if !text.contains('@') {
        return Cow::Borrowed(text);
    }
    let chars: Vec<char> = text.chars().collect();
    let mut kept = String::new();
    let mut copied = 0;
    let mut search = 0;
    while let Some(at) = chars
        .iter()
        .enumerate()
        .skip(search)
        .find_map(|(index, &c)| (c == '@').then_some(index))
    {
        search = at + 1;
        // the local part cannot start inside the previous match
        let local_start = (copied..at)
            .rev()
            .take_while(|&index| chars.get(index).copied().is_some_and(is_email_local))
            .last()
            .unwrap_or(at);
        let Some(start) = (local_start..at).find(|&index| is_word_boundary(&chars, index)) else {
            continue;
        };
        if let Some(end) = email_domain_end(&chars, at) {
            kept.extend(chars.get(copied..start).unwrap_or_default());
            copied = end;
            search = end;
        }
    }
    if copied == 0 {
        return Cow::Borrowed(text);
    }
    kept.extend(chars.get(copied..).unwrap_or_default());
    Cow::Owned(kept)
}

/// The name an author node gives, `None` where upstream finds none. The node is a string, an object or
/// a list; every other value raises on `in`.
pub(super) fn author_name(
    json: &Json,
    author: JsonRef,
    call: &Call<'_>,
) -> Result<Option<String>, JsonFailure> {
    match json.kind(author) {
        // `{"name": author}`
        Kind::Str => Ok(json.as_str(author).map(str::to_owned)),
        Kind::Object => {
            let is_person = json.get(author, "@type").is_none_or(|type_| {
                as_list(json, Some(type_))
                    .into_iter()
                    .any(|item| json.as_str(item) == Some("Person"))
            });
            if !is_person {
                return Ok(None);
            }
            if let Some(name) = json.get(author, "name") {
                return match json.kind(name) {
                    Kind::List => joined_names(json, name, call),
                    Kind::Object => Ok(json
                        .get(name, "name")
                        .and_then(|inner| json.as_str(inner))
                        .map(str::to_owned)),
                    Kind::Str => Ok(json.as_str(name).map(str::to_owned)),
                    _ => Ok(None),
                };
            }
            if json.get(author, "givenName").is_some() && json.get(author, "familyName").is_some() {
                let parts = AUTHOR_ATTRS
                    .iter()
                    .filter_map(|key| json.get(author, key))
                    .map(|part| json.as_str(part).ok_or(Raised))
                    .collect::<Result<Vec<_>, _>>()?;
                return Ok(Some(parts.join(" ")));
            }
            Ok(None)
        }
        // `"@type" not in author` is a list membership test; each branch that follows reads the list as
        // an object and raises.
        Kind::List => {
            let mut found = [false; 4];
            let mut visited = 0;
            for item in json.items(author) {
                tick(&mut visited, call)?;
                for (flag, key) in
                    found
                        .iter_mut()
                        .zip(["@type", "name", "givenName", "familyName"])
                {
                    *flag |= json.as_str(item) == Some(key);
                }
            }
            let [has_type, has_name, has_given, has_family] = found;
            if has_type || has_name || (has_given && has_family) {
                Err(Raised.into())
            } else {
                Ok(None)
            }
        }
        _ => Err(Raised.into()),
    }
}

/// `"; ".join(names).strip("; ")` over a list of strings; a list item that is no string raises.
pub(super) fn joined_names(
    json: &Json,
    names: JsonRef,
    call: &Call<'_>,
) -> Result<Option<String>, JsonFailure> {
    let mut visited = 0;
    let mut texts = Vec::new();
    for item in json.items(names) {
        tick(&mut visited, call)?;
        texts.push(json.as_str(item).ok_or(Raised)?);
    }
    let names = texts;
    Ok(Some(names.join("; ").trim_matches([';', ' ']).to_owned()))
}

/// Adds the names of the authors in `list_authors`, a node of `json`: one author or a list of them.
pub(super) fn process_authors(
    json: &Json,
    list_authors: JsonRef,
    metadata: &mut Document,
    call: &Call<'_>,
) -> Result<(), JsonFailure> {
    let mut visited = 0;
    for author in as_list(json, Some(list_authors)) {
        tick(&mut visited, call)?;
        if let Some(name) = author_name(json, author, call)? {
            metadata.author = normalize_authors(metadata.author.as_deref(), &name, call)?;
        }
    }
    Ok(())
}

/// Normalizes author info to the author names: appends the names of `author_string` to those of
/// `current_authors` (separated by `; `), keeping only the fullest form of each. Checks `call` once per
/// author. Fails with `InvalidValue` on a character reference of more than 4300 digits.
// upstream: json_metadata.py::normalize_authors
pub fn normalize_authors(
    current_authors: Option<&str>,
    author_string: &str,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    let unchanged = || current_authors.map(str::to_owned);
    let lowered = pystr::lower(author_string);
    if lowered.starts_with("http") || lowered.starts_with("www.") {
        return Ok(unchanged());
    }
    let mut new_authors: Vec<String> = current_authors
        .map(|current| current.split("; ").map(str::to_owned).collect())
        .unwrap_or_default();
    let mut author_string = Cow::Borrowed(author_string);
    // fix to code with unicode
    if author_string.contains("\\u")
        && let Some(decoded) = pystr::unicode_escape(&author_string)
    {
        author_string = Cow::Owned(decoded);
    }
    // fix html entities
    if author_string.contains("&#") || author_string.contains("&amp;") {
        author_string = Cow::Owned(unescape(&author_string)?.into_owned());
    }
    // remove html tags and email addresses
    let stripped = sub_all(&HTML_STRIP_TAGS, &author_string, "");
    let without_emails = remove_emails(&stripped);
    let author_string = remove_datelines(&without_emails);
    // examine names
    let names: Vec<&str> = match AUTHOR_SPLIT.as_ref() {
        Some(regex) => regex.split(&author_string).collect(),
        None => vec![&*author_string],
    };
    for name in names {
        call.check()?;
        let author = trim(name);
        // remove emoji
        let author = sub_all(&AUTHOR_EMOJI_REMOVE, &author, "");
        // remove @username
        let author = sub_all(&AUTHOR_TWITTER, &author, "");
        // replace special characters with space
        let joined = sub_all(&AUTHOR_REPLACE_JOIN, &author, " ");
        let author = trim(&joined);
        let author = sub_all(&AUTHOR_REMOVE_NICKNAME, &author, "");
        // remove special characters
        let author = sub_all(&AUTHOR_REMOVE_SPECIAL, &author, "");
        let author = match AUTHOR_PREFIX.as_ref() {
            Some(regex) => regex.replace(&author, NoExpand("")),
            None => author,
        };
        let author = match AUTHOR_REMOVE_NUMBERS.as_ref() {
            Some(regex) => regex.replace_all(&author, "${1}"),
            None => author,
        };
        let author = match AUTHOR_REMOVE_PREPOSITION.as_ref() {
            Some(regex) => regex.replace_all(&author, "${1}"),
            None => author,
        };
        // skip empty or improbably long strings
        // simple heuristics, regex or vowel tests also possible
        if author.is_empty()
            || (author.chars().count() >= 50 && !author.contains(' ') && !author.contains('-'))
        {
            continue;
        }
        // title case
        let author = if author.chars().next().is_some_and(pystr::is_upper) {
            author.into_owned()
        } else {
            pystr::title(&author)
        };
        if !new_authors.contains(&author) {
            new_authors.push(author);
        }
    }
    // keep only the fullest form of each name (drop names contained in another)
    let mut fullest = Vec::with_capacity(new_authors.len());
    let mut visited = 0;
    for name in &new_authors {
        tick(&mut visited, call)?;
        if !new_authors
            .iter()
            .any(|other| name != other && other.contains(name.as_str()))
        {
            fullest.push(name.as_str());
        }
    }
    if fullest.is_empty() {
        return Ok(unchanged());
    }
    Ok(Some(fullest.join("; ").trim_matches([';', ' ']).to_owned()))
}
