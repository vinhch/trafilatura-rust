//! The author readers of upstream `json_metadata.py`: author names, their joining and normalization.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::LazyLock;

use regex::{NoExpand, Regex};

use crate::cancel::Call;
use crate::error::ExtractError;
use crate::html_processing::tick;
use crate::pyhtml::unescape;
use crate::pyjson::{Json, JsonRef, Kind};
use crate::pystr::{self, compile_py, ignore_case_i};
use crate::utils::{HTML_STRIP_TAGS, as_list, trim};

use super::{JsonFailure, compile, sub_all};

/// The name parts of a `Person`, in the order upstream joins them.
// upstream: json_metadata.py::AUTHOR_ATTRS
const AUTHOR_ATTRS: [&str; 3] = ["givenName", "additionalName", "familyName"];

/// A leading credit of an author: up to four words before `by` (`This article was written by`), or one
/// of the role words `written by`, `words by`, `words`, `by`, `von`, `from`, `por`, `par`, `door`,
/// optionally after a word ending in `ed` or `t`. `[a-z]` takes U+0130 and U+0131 under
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

/// The name an author node gives, `None` where upstream finds none: a string is a name, an object that
/// is a `Person` (or has no `@type`) gives its `name` or the parts of its name, every other value none.
// upstream: json_metadata.py::_json_author_name
pub(super) fn author_name(
    json: &Json,
    author: JsonRef,
    call: &Call<'_>,
) -> Result<Option<String>, ExtractError> {
    match json.kind(author) {
        Kind::Str => return Ok(json.as_str(author).map(str::to_owned)),
        Kind::Object => {}
        _ => return Ok(None),
    }
    if let Some(types) = json.get(author, "@type") {
        let mut visited = 0;
        let mut is_person = false;
        for item in as_list(json, Some(types)) {
            tick(&mut visited, call)?;
            if json
                .as_str(item)
                .is_some_and(|text| pystr::lower(text) == "person")
            {
                is_person = true;
                break;
            }
        }
        if !is_person {
            return Ok(None);
        }
    }
    let Some(name) = json.get(author, "name") else {
        if json.get(author, "givenName").is_none() || json.get(author, "familyName").is_none() {
            return Ok(None);
        }
        let parts: Vec<&str> = AUTHOR_ATTRS
            .iter()
            .filter_map(|key| json.get(author, key).and_then(|part| json.as_str(part)))
            .collect();
        return Ok(Some(parts.join(" ")));
    };
    match json.kind(name) {
        Kind::List => joined_names(json, name, call).map(Some),
        Kind::Object => Ok(json
            .get(name, "name")
            .and_then(|inner| json.as_str(inner))
            .map(str::to_owned)),
        Kind::Str => Ok(json.as_str(name).map(str::to_owned)),
        _ => Ok(None),
    }
}

/// `"; ".join(names).strip("; ")` over the strings of a list; the items that are no string are left out.
pub(super) fn joined_names(
    json: &Json,
    names: JsonRef,
    call: &Call<'_>,
) -> Result<String, ExtractError> {
    let mut visited = 0;
    let mut texts = Vec::new();
    for item in json.items(names) {
        tick(&mut visited, call)?;
        texts.extend(json.as_str(item));
    }
    Ok(texts.join("; ").trim_matches([';', ' ']).to_owned())
}

/// Adds the names of the authors in `list_authors`, a node of `json`: one author or a list of them.
pub(super) fn process_authors(
    json: &Json,
    list_authors: JsonRef,
    authors: &mut AuthorList,
    call: &Call<'_>,
) -> Result<(), JsonFailure> {
    let mut visited = 0;
    for author in as_list(json, Some(list_authors)) {
        tick(&mut visited, call)?;
        if let Some(name) = author_name(json, author, call)? {
            authors.add(&name, call)?;
        }
    }
    Ok(())
}

/// The characters `normalize_authors` strips from the ends of the joined names.
const STRIP_ENDS: [char; 2] = [';', ' '];

/// The author names one scope (a meta tag pass, a JSON-LD script) has collected, in order. `add` is one
/// call of upstream's `normalize_authors` that does not split and join the whole value again: a pair
/// of names is tested for containment only when one of them is new or changed since the last `add`.
/// A pair of unchanged names was tested then, and the names are the same.
pub(crate) struct AuthorList {
    /// `None` until a name is held, as upstream's `authors` is `None` until `normalize_authors` sets it.
    names: Option<Vec<String>>,
    /// How often each held name occurs.
    counts: HashMap<String, usize>,
    /// Parallel to `names`: whether the name is new or its text changed since the pairs were last tested.
    changed: Vec<bool>,
}

impl AuthorList {
    /// The names of `current`, a value of unknown origin: every one is marked changed.
    pub(crate) fn seeded(current: Option<&str>) -> Self {
        Self::from_value(current, |_, _| true)
    }

    /// The names of `current`, a value a `normalize_authors` call produced: no held name contains
    /// another, so only the two end names, which that call's strip may have cut, are marked changed.
    pub(crate) fn seeded_trusted(current: Option<&str>) -> Self {
        Self::from_value(current, |index, last| index == 0 || index == last)
    }

    fn from_value(current: Option<&str>, is_changed: impl Fn(usize, usize) -> bool) -> Self {
        let names: Option<Vec<String>> =
            current.map(|value| value.split("; ").map(str::to_owned).collect());
        let mut counts = HashMap::new();
        for name in names.iter().flatten() {
            hold(&mut counts, name);
        }
        let len = names.as_ref().map_or(0, Vec::len);
        let changed = (0..len)
            .map(|index| is_changed(index, len.saturating_sub(1)))
            .collect();
        Self {
            names,
            counts,
            changed,
        }
    }

    /// The string `normalize_authors` would return for the calls made so far.
    pub(crate) fn value(&self) -> Option<String> {
        self.names.as_ref().map(|names| names.join("; "))
    }

    /// One call of `normalize_authors` on `author_string`: appends its names, keeps the fullest form of
    /// each and strips the ends. Checks `call` once per name and per containment test. Fails with
    /// `InvalidValue` on a character reference of more than 4300 digits; the list is then unchanged.
    /// After a cancellation the list may hold names pushed before the stop and must not be used.
    // upstream: json_metadata.py::normalize_authors
    pub(crate) fn add(&mut self, author_string: &str, call: &Call<'_>) -> Result<(), ExtractError> {
        let lowered = pystr::lower(author_string);
        if lowered.starts_with("http") || lowered.starts_with("www.") {
            return Ok(());
        }
        let cleaned = clean_names(author_string, call)?;
        if cleaned.is_empty() && self.names.is_none() {
            return Ok(());
        }
        let names = self.names.get_or_insert_with(Vec::new);
        for author in cleaned {
            if !self.counts.contains_key(&author) {
                hold(&mut self.counts, &author);
                names.push(author);
                self.changed.push(true);
            }
        }
        // keep only the fullest form of each name (drop names contained in another)
        let dropped = contained_names(names, &self.changed, call)?;
        if dropped.contains(&true) {
            let mut flags = dropped.iter().copied();
            let counts = &mut self.counts;
            names.retain(|name| {
                let is_dropped = flags.next().unwrap_or(false);
                if is_dropped {
                    release(counts, name);
                }
                !is_dropped
            });
            let mut flags = dropped.iter().copied();
            self.changed.retain(|_| !flags.next().unwrap_or(false));
        }
        self.changed.fill(false);
        strip_ends(names, &mut self.counts, &mut self.changed);
        Ok(())
    }
}

fn hold(counts: &mut HashMap<String, usize>, name: &str) {
    let count = counts.entry(name.to_owned()).or_insert(0);
    *count = count.saturating_add(1);
}

fn release(counts: &mut HashMap<String, usize>, name: &str) {
    if let Some(count) = counts.get_mut(name) {
        *count = count.saturating_sub(1);
        if *count == 0 {
            counts.remove(name);
        }
    }
}

/// For each of `names`, whether another, different name contains it. Only a pair with a changed name
/// is tested.
fn contained_names(
    names: &[String],
    changed: &[bool],
    call: &Call<'_>,
) -> Result<Vec<bool>, ExtractError> {
    let changed_names: Vec<&String> = names
        .iter()
        .zip(changed)
        .filter_map(|(name, &is_changed)| is_changed.then_some(name))
        .collect();
    let mut visited = 0;
    let mut dropped = Vec::with_capacity(names.len());
    for (name, &is_changed) in names.iter().zip(changed) {
        tick(&mut visited, call)?;
        let is_contained = if is_changed {
            is_in_other(name, names.iter(), &mut visited, call)?
        } else {
            is_in_other(name, changed_names.iter().copied(), &mut visited, call)?
        };
        dropped.push(is_contained);
    }
    Ok(dropped)
}

fn is_in_other<'a>(
    name: &String,
    others: impl Iterator<Item = &'a String>,
    visited: &mut usize,
    call: &Call<'_>,
) -> Result<bool, ExtractError> {
    for other in others {
        tick(visited, call)?;
        if name != other && other.contains(name.as_str()) {
            return Ok(true);
        }
    }
    Ok(false)
}

/// `"; ".join(names).strip("; ")` on the held names: an end name the strip empties is dropped and the
/// strip goes on into its neighbour, the last name left may become empty. The end names it changed
/// are marked changed.
fn strip_ends(
    names: &mut Vec<String>,
    counts: &mut HashMap<String, usize>,
    changed: &mut Vec<bool>,
) {
    while let Some(first) = names.first_mut() {
        let stripped = first.trim_start_matches(STRIP_ENDS);
        let was_cut = stripped.len() != first.len();
        if was_cut {
            let stripped = stripped.to_owned();
            release(counts, first);
            hold(counts, &stripped);
            *first = stripped;
        }
        if first.is_empty() && names.len() > 1 {
            release(counts, "");
            names.remove(0);
            changed.remove(0);
            continue;
        }
        if was_cut && let Some(mark) = changed.first_mut() {
            *mark = true;
        }
        break;
    }
    while let Some(last) = names.last_mut() {
        let stripped = last.trim_end_matches(STRIP_ENDS);
        let was_cut = stripped.len() != last.len();
        if was_cut {
            let stripped = stripped.to_owned();
            release(counts, last);
            hold(counts, &stripped);
            *last = stripped;
        }
        if last.is_empty() && names.len() > 1 {
            release(counts, "");
            names.pop();
            changed.pop();
            continue;
        }
        if was_cut && let Some(mark) = changed.last_mut() {
            *mark = true;
        }
        break;
    }
}

/// The names `author_string` gives, cleaned: no tags, emails, emoji or `@username`, title-cased, the
/// empty and the improbably long ones left out. Checks `call` once per name.
fn clean_names(author_string: &str, call: &Call<'_>) -> Result<Vec<String>, ExtractError> {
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
    let mut cleaned = Vec::new();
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
        cleaned.push(if author.chars().next().is_some_and(pystr::is_upper) {
            author.into_owned()
        } else {
            pystr::title(&author)
        });
    }
    Ok(cleaned)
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
    let mut authors = AuthorList::seeded(current_authors);
    authors.add(author_string, call)?;
    Ok(authors.value())
}

#[cfg(test)]
mod tests;
