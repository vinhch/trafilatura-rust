//! Duplicate detection of upstream `deduplication.py`: the content fingerprint, with its token
//! sampling and Simhash, and the duplicate test over a caller-owned cache.

use std::collections::HashSet;
use std::sync::{Mutex, MutexGuard, PoisonError};

use blake2::digest::consts::U8;
use blake2::{Blake2b, Digest};

use crate::cancel::{CHECK_INTERVAL, Call};
use crate::context::Ctx;
use crate::dom::{NodeId, Tree};
use crate::error::ExtractError;
use crate::pystr;
use crate::utils::trim_owned;

mod cache;

pub use cache::{DedupCache, DedupError};
use cache::{Key, Op, key_of};

/// Bits of a simhash, which is also the length upstream's `Simhash` defaults to. Fills a `u64`.
const HASH_BITS: usize = 64;

/// Where the duplicate counts of one call go.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) enum Dedup<'a> {
    /// No cache: no text is flagged.
    #[default]
    Off,
    /// A call outside any entry point: each count writes through to the cache.
    Direct(&'a DedupCache),
    /// A call inside an entry point: the counts wait in the scope until it commits them.
    Scoped(&'a DedupScope<'a>),
}

impl Dedup<'_> {
    /// Records one occurrence of `key` and returns the count before it, `None` when there was none.
    fn record(self, key: Key) -> Option<u64> {
        match self {
            Self::Off => None,
            Self::Direct(cache) => cache.increment_key(key),
            Self::Scoped(scope) => scope.count_and_record(key),
        }
    }
}

/// The duplicate counts of one entry-point call, held until the call commits them to the cache.
#[derive(Debug)]
pub(crate) struct DedupScope<'a> {
    cache: &'a DedupCache,
    pending: Mutex<Pending>,
}

/// The operations a scope has queued, in order, and the texts it has already counted.
#[derive(Debug, Default)]
struct Pending {
    ops: Vec<Op>,
    seen: HashSet<Key>,
}

impl<'a> DedupScope<'a> {
    fn new(cache: &'a DedupCache) -> Self {
        Self {
            cache,
            pending: Mutex::new(Pending::default()),
        }
    }

    /// Upstream's `duplicate_test` count as the scope sees the cache: the count the cache holds for
    /// `key`, or `None` when it has none. The first sight of a text in the scope queues an increment,
    /// a repeat queues a touch only, so each text counts once per extraction.
    fn count_and_record(&self, key: Key) -> Option<u64> {
        let previous = self.cache.peek_key(&key);
        let mut pending = self.lock();
        let op = if pending.seen.insert(key) {
            Op::Inc(key)
        } else {
            Op::Touch(key)
        };
        pending.ops.push(op);
        previous
    }

    /// Applies the queued operations to the cache, in order, once.
    fn commit(&self) {
        let ops = std::mem::take(&mut self.lock().ops);
        self.cache.apply(&ops);
    }

    /// Drops the queued operations and the seen set, for the rerun of a pass.
    pub(crate) fn reset(&self) {
        let mut pending = self.lock();
        pending.ops.clear();
        pending.seen.clear();
    }

    fn lock(&self) -> MutexGuard<'_, Pending> {
        // deviation: D-26 (upstream's RLock never poisons; a panic elsewhere leaves the scope usable)
        self.pending.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

/// Runs `body` with the duplicate counts of `call` buffered in a scope, and commits them to the
/// cache when the body returns `Ok` or a rejection. Any other error, and a panic, drop them. Only a
/// call that holds a cache and is not yet scoped opens a scope; every other call runs `body` on
/// `call` itself, so the outermost entry point is the one that commits.
// deviation: D-23 (counts reach the cache at commit, not per text: upstream's LRU updates in place)
pub(crate) fn run_scoped<T>(
    call: &Call<'_>,
    body: impl FnOnce(&Call<'_>) -> Result<T, ExtractError>,
) -> Result<T, ExtractError> {
    let Dedup::Direct(cache) = call.dedup_state() else {
        return body(call);
    };
    let scope = DedupScope::new(cache);
    let result = body(&call.with_dedup(Dedup::Scoped(&scope)));
    if matches!(result, Ok(_) | Err(ExtractError::Rejected(_))) {
        scope.commit();
    }
    result
}

/// Whether the text of `element` repeats too often to keep: it was seen more than `max_repetitions`
/// times before, and its trimmed text is longer than `min_duplcheck_size` characters. Every call
/// counts the text once per extraction, short ones included. Always `false` on a call without a cache. Checks no
/// cancellation: its one walk is bounded by the element's subtree. Callers check: the node loops that
/// reach it through `process_node` and `handle_textnode` tick the call, and `bare_extraction_pass`
/// checks before its body-level call.
// deviation: D-22 (no global cache: upstream's LRU_TEST is a module global, the cache is on Call)
// upstream: deduplication.py::duplicate_test
pub fn duplicate_test(tree: &Tree, element: NodeId, ctx: &Ctx<'_>) -> bool {
    let dedup = ctx.call.dedup_state();
    if matches!(dedup, Dedup::Off) {
        return false;
    }
    let pieces: Vec<&str> = tree.itertext_lxml(element).collect();
    let text = trim_owned(pieces.join(" "));
    let previous = dedup.record(key_of(&text));
    previous.is_some_and(|previous| previous > ctx.options.max_repetitions as u64)
        && text.chars().count() > ctx.options.min_duplcheck_size
}

/// The fingerprint of `content` that metadata carries: the hex simhash of its sampled tokens, with
/// no zero padding.
/// `call` is checked between the passes of the token sampling and in the hash loop.
// upstream: deduplication.py::content_fingerprint
pub fn content_fingerprint(content: &str, call: &Call<'_>) -> Result<String, ExtractError> {
    Ok(Simhash::new(content, call)?.to_hex())
}

/// The tokens of `input` that a simhash is taken over: alphanumeric words, combining marks allowed,
/// punctuation stripped from their ends. Falls back to splitting on punctuation for text without spaces, such as
/// Chinese. Keeps the tokens longer than the largest of 4, 3, 2 and 1 characters whose survivors
/// reach half of `length`, and every token when none does. `call` is checked before each pass.
// upstream: deduplication.py::sample_tokens
pub fn sample_tokens<'a>(
    input: &'a str,
    length: usize,
    call: &Call<'_>,
) -> Result<Vec<&'a str>, ExtractError> {
    call.check()?;
    let mut tokens: Vec<&str> = pystr::split_whitespace(input)
        .map(|token| token.trim_matches(|c: char| c.is_ascii_punctuation()))
        .filter(|token| is_word_token(token))
        .collect();
    if tokens.is_empty() {
        call.check()?;
        // non-latin punctuation, e.g. mandarin 。
        tokens = input
            .split(|c: char| pystr::is_space(c) || pystr::is_punctuation(c))
            .filter(|token| is_word_token(token))
            .collect();
    }

    // the strictest minimum length first, so short tokens are dropped whenever enough longer ones remain
    for min_chars in (1..=4).rev() {
        call.check()?;
        let sample: Vec<&str> = tokens
            .iter()
            .copied()
            .filter(|token| token.chars().count() > min_chars)
            .collect();
        if sample.len().saturating_mul(2) >= length {
            return Ok(sample);
        }
    }
    Ok(tokens)
}

/// A token a simhash keeps: alphanumeric (`str.isalnum`, false for the empty string), or a
/// non-ASCII word written with combining marks, such as Thai or decomposed Latin.
fn is_word_token(token: &str) -> bool {
    (!token.is_empty() && token.chars().all(pystr::is_alnum))
        || (!token.is_ascii() && is_word_with_marks(token))
}

/// Every character is alphanumeric or a combining mark, and at least one is alphanumeric.
// upstream: deduplication.py::_is_word_with_marks
fn is_word_with_marks(token: &str) -> bool {
    let mut has_alnum = false;
    for c in token.chars() {
        if pystr::is_alnum(c) {
            has_alnum = true;
        } else if !pystr::is_mark(c) {
            return false;
        }
    }
    has_alnum
}

/// Charikar simhash of a text: 64 bits, each the sign of a sum over the sampled tokens.
// upstream: deduplication.py::Simhash
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Simhash {
    hash: u64,
}

impl Simhash {
    /// The 64-bit simhash of `input`.
    pub fn new(input: &str, call: &Call<'_>) -> Result<Self, ExtractError> {
        Ok(Self {
            hash: create_hash(input, call)?,
        })
    }

    /// The hash in lowercase hex, with no zero padding.
    // upstream: deduplication.py::Simhash.to_hex
    pub fn to_hex(self) -> String {
        format!("{:x}", self.hash)
    }
}

/// Charikar simhash over `HASH_BITS` bits of the sampled tokens of `input`.
// upstream: deduplication.py::Simhash.create_hash
fn create_hash(input: &str, call: &Call<'_>) -> Result<u64, ExtractError> {
    let mut sums = vec![0i64; HASH_BITS];
    let tokens = sample_tokens(input, HASH_BITS, call)?;
    for (index, token) in tokens.into_iter().enumerate() {
        if index.is_multiple_of(CHECK_INTERVAL) {
            call.check()?;
        }
        let hash_bits = token_hash(token);
        for (bit, sum) in sums.iter_mut().enumerate() {
            let contribution = if hash_bits & (1u64 << bit) != 0 {
                1
            } else {
                -1
            };
            *sum = sum.saturating_add(contribution);
        }
    }
    // a bit is set when its sum is not negative, so no token at all sets every bit
    Ok(sums
        .iter()
        .enumerate()
        .filter(|(_, sum)| **sum >= 0)
        .fold(0u64, |hash, (bit, _)| hash | (1u64 << bit)))
}

/// The blake2b hash of a token, whose bits give the token's `+1` or `-1` contribution to each
/// simhash bit.
// upstream: deduplication.py::_vector_to_add
fn token_hash(token: &str) -> u64 {
    u64::from_be_bytes(Blake2b::<U8>::digest(token.as_bytes()).into())
}

#[cfg(test)]
mod cases;
#[cfg(test)]
mod tests;
