use std::borrow::Cow;
use std::collections::HashSet;
use std::panic::AssertUnwindSafe;

use super::cache::key_of;
use super::cases::FINGERPRINT_CASES;
use super::*;
use crate::cancel::CHECK_INTERVAL;
use crate::cancel::CheckTrip;
use crate::dom::LocalName;
use crate::error::Rejection;
use crate::settings::{Config, Extractor, Format, LRU_SIZE};

#[test]
fn fingerprint_matches_python() {
    for &(input, tokens, fingerprint) in FINGERPRINT_CASES {
        assert_eq!(
            sample_tokens(input, HASH_BITS, &Call::default()).unwrap(),
            tokens,
            "{input:?}"
        );
        assert_eq!(
            content_fingerprint(input, &Call::default()).unwrap(),
            fingerprint,
            "{input:?}"
        );
    }
}

#[test]
fn content_without_tokens_sets_every_bit() {
    // every bit's sum is zero, which is not negative, so every bit is set
    assert_eq!(
        content_fingerprint("", &Call::default()).unwrap(),
        "ffffffffffffffff"
    );
    assert_eq!(
        content_fingerprint(" \t\n", &Call::default()).unwrap(),
        "ffffffffffffffff"
    );
    assert_eq!(
        content_fingerprint("!!! 。、！", &Call::default()).unwrap(),
        "ffffffffffffffff"
    );
}

#[test]
fn cache_is_send_and_sync() {
    fn assert_send_sync<T: Send + Sync>() {}
    assert_send_sync::<DedupCache>();
}

#[test]
fn put_past_maxsize_keeps_maxsize_entries() {
    // maxsize 1 evicts on every new key; 3 evicts once the cache is full
    for maxsize in [1, 3] {
        let cache = DedupCache::new(maxsize).expect("maxsize is at least 1");
        for i in 0..10 {
            cache.put(&i.to_string(), i);
        }
        assert_eq!(cache.len(), maxsize);
        assert_eq!(cache.get("9"), Some(9), "newest entry survives");
        assert_eq!(cache.get("0"), None, "oldest entry is evicted");
    }
}

#[test]
fn apply_matches_repeated_increment() {
    let batched = DedupCache::new(8).expect("maxsize 8 is valid");
    let stepwise = DedupCache::new(8).expect("maxsize 8 is valid");
    let (k, j) = (key_of("k"), key_of("j"));

    batched.apply(&[Op::Inc(k), Op::Inc(k), Op::Inc(j)]);
    stepwise.increment("k");
    stepwise.increment("k");
    stepwise.increment("j");

    assert_eq!(batched.peek_key(&k), Some(2));
    assert_eq!(batched.peek_key(&j), Some(1));
    assert_eq!(batched.len(), stepwise.len());
    assert_eq!(batched.peek_key(&k), stepwise.peek_key(&k));
    assert_eq!(batched.peek_key(&j), stepwise.peek_key(&j));
}

#[test]
fn apply_touch_makes_the_key_most_recent_without_counting() {
    let cache = DedupCache::new(2).expect("maxsize 2 is valid");
    let (a, b, c) = (key_of("a"), key_of("b"), key_of("c"));

    cache.apply(&[Op::Inc(a), Op::Inc(b), Op::Touch(a), Op::Inc(c)]);

    // the touch kept a over b, and added nothing to a's count
    assert_eq!(cache.peek_key(&a), Some(1));
    assert_eq!(cache.peek_key(&b), None);
    assert_eq!(cache.peek_key(&c), Some(1));
}

#[test]
fn apply_touch_of_an_absent_key_adds_nothing() {
    let cache = DedupCache::new(2).expect("maxsize 2 is valid");
    cache.apply(&[Op::Touch(key_of("a"))]);
    assert!(cache.is_empty());
}

#[test]
fn apply_on_no_keys_leaves_cache_unchanged() {
    let cache = DedupCache::new(8).expect("maxsize 8 is valid");
    cache.apply(&[]);
    assert!(cache.is_empty());
}

#[test]
fn increment_saturates_at_max_count() {
    let cache = DedupCache::new(8).expect("maxsize 8 is valid");
    cache.put("a", u64::MAX);
    assert_eq!(cache.increment("a"), Some(u64::MAX));
    assert_eq!(cache.get("a"), Some(u64::MAX));
}

#[test]
fn peek_key_does_not_refresh_recency() {
    let cache = DedupCache::new(2).expect("maxsize 2 is valid");
    cache.put("a", 1);
    cache.put("b", 2);
    assert_eq!(cache.peek_key(&key_of("a")), Some(1));
    // "a" is still the oldest, so the next new key evicts it
    cache.put("c", 3);
    assert_eq!(cache.get("a"), None);
}

#[test]
fn default_cache_uses_lru_size_and_is_empty() {
    let cache = DedupCache::default();
    assert_eq!(cache.maxsize(), LRU_SIZE);
    assert!(cache.is_empty());
}

/// Records one occurrence of `text` through `call`, as `duplicate_test` does for its element.
fn record(call: &Call<'_>, text: &str) -> Option<u64> {
    call.dedup_state().record(key_of(text))
}

#[test]
fn run_scoped_discards_counts_on_cancel_and_deadline() {
    for error in [ExtractError::Cancelled, ExtractError::DeadlineExceeded] {
        let cache = DedupCache::new(8).expect("maxsize 8 is valid");
        let call = Call::default().dedup(&cache);
        let result: Result<(), ExtractError> = run_scoped(&call, |scoped| {
            record(scoped, "text");
            Err(error.clone())
        });
        assert_eq!(result, Err(error));
        assert!(cache.is_empty());
    }
}

#[test]
fn run_scoped_commits_counts_on_ok_and_rejection() {
    let outcomes: [Result<(), ExtractError>; 2] =
        [Ok(()), Err(ExtractError::Rejected(Rejection::Duplicate))];
    for outcome in outcomes {
        let cache = DedupCache::new(8).expect("maxsize 8 is valid");
        let call = Call::default().dedup(&cache);
        let result = run_scoped(&call, |scoped| {
            // the scope counts a text once: the repeat reads the same count and adds nothing
            assert_eq!(record(scoped, "text"), None);
            assert_eq!(record(scoped, "text"), None);
            outcome.clone()
        });
        assert_eq!(result, outcome);
        assert_eq!(cache.get("text"), Some(1));
    }
}

#[test]
fn run_scoped_discards_counts_on_panic() {
    let cache = DedupCache::new(8).expect("maxsize 8 is valid");
    let call = Call::default().dedup(&cache);
    let panicked = std::panic::catch_unwind(AssertUnwindSafe(|| {
        run_scoped::<()>(&call, |scoped| {
            record(scoped, "text");
            panic!("the body fails after counting");
        })
    }));
    assert!(panicked.is_err());
    assert!(cache.is_empty());
}

#[test]
fn run_scoped_on_a_scoped_call_passes_through_and_commits_once() {
    let cache = DedupCache::new(8).expect("maxsize 8 is valid");
    let call = Call::default().dedup(&cache);
    let result: Result<(), ExtractError> = run_scoped(&call, |outer| {
        run_scoped(outer, |inner| {
            record(inner, "text");
            Ok(())
        })?;
        // the inner scope opened nothing: its count waits in the outer scope
        assert!(cache.is_empty());
        Ok(())
    });
    assert_eq!(result, Ok(()));
    assert_eq!(cache.get("text"), Some(1));
}

#[test]
fn run_scoped_without_cache_runs_the_body_as_it_is() {
    let result: Result<(), ExtractError> = run_scoped(&Call::default(), |call| {
        assert_eq!(record(call, "text"), None);
        Ok(())
    });
    assert_eq!(result, Ok(()));
}

#[test]
fn duplicate_test_without_cache_flags_nothing() {
    let mut tree = Tree::new(LocalName::from("p"), Box::default());
    let root = tree.root();
    tree.add_text(root, &"x".repeat(200));
    let options = Extractor::new(
        Config::default(),
        Format::Txt,
        false,
        false,
        None,
        false,
        false,
        HashSet::new(),
        HashSet::new(),
    );
    let call = Call::default();
    let ctx = Ctx {
        base_budget: None,
        options: Cow::Borrowed(&options),
        call: &call,
    };
    for _ in 0..5 {
        assert!(!duplicate_test(&tree, root, &ctx));
    }
}

#[test]
fn reset_forgets_seen_texts_and_queued_operations() {
    let cache = DedupCache::new(8).expect("maxsize 8 is valid");
    let scope = DedupScope::new(&cache);
    let key = key_of("text");
    scope.count_and_record(key);
    scope.reset();
    // the rerun counts the text again, as a first sight
    scope.count_and_record(key);
    scope.commit();
    assert_eq!(cache.peek_key(&key), Some(1));
}

#[test]
fn content_fingerprint_checks_the_call_between_passes_and_tokens() {
    let text = "abcde ".repeat(2 * CHECK_INTERVAL);
    let trip = CheckTrip::counting();
    let call = Call::default().trip(&trip);
    content_fingerprint(&text, &call).unwrap();
    // one before the tokens, one before the only length filter, two in the hash loop
    assert_eq!(trip.checks(), 4);

    for at in 1..=4 {
        let trip = CheckTrip::at(at);
        let call = Call::default().trip(&trip);
        let stopped = content_fingerprint(&text, &call);
        assert!(matches!(stopped, Err(ExtractError::Cancelled)), "{at}");
    }
}
