# Agent guide

trafilatura-rust is a Rust port of the Python library [trafilatura](https://github.com/adbar/trafilatura):
main-text, comment and metadata extraction from web pages. Behavior parity with upstream Python is the
bar. This crate is correct when its output equals what upstream returns for the same input,
not when it looks similar or scores well on a benchmark.

## Documents

| Document | Read it when |
| --- | --- |
| `docs/architecture.md` | before touching module layout, the public API, cancellation, limits or performance: module map, runtime contract, planned API |
| `docs/batch.md` | before running many extractions: sharing an `Extractor`, `extract_batch` against a host pool, thread counts, the batch example and its stack check |
| `docs/gotchas.md` | before porting any upstream function: traps that silently change output |
| `docs/upstream-sync.md` | when syncing to a new upstream release |
| `docs/parity-harness.md` | when touching fixtures, `tools/parity/`, `tests/parity/`, `tests/common/` or measurement |
| `docs/dependencies.md` | before adding, changing or removing a dependency: policy and one row per dependency |
| `docs/deviations.md` | before departing from upstream, and when a `// deviation: D-n` comment appears |
| `docs/phase-plan.md` | to find what ships next, the open items (OI-n) and the followups (F-n) |
| `docs/development.md` | before running the scripts, changing CI or cutting a release: prerequisites, the script table, the workflows, the release steps |
| `README.md` | for installation and usage: the public API and examples |

## Upstream reference

- The pinned release is in `Cargo.toml` under `[package.metadata.upstream]` (`version`, `commit`). That
  table is the only place it is stated: never repeat the version in code, comments or docs.
- Upstream checkout: `../trafilatura` beside this repository, or the path in `TRAFILATURA_UPSTREAM`.
  Read upstream code at the pinned commit (`git -C <checkout> show <commit>:trafilatura/core.py`),
  not at its working tree, which may be ahead.
- Upstream Python is the only reference for behavior. Other ports can suggest ideas (Other ports as
  prior art), but their output is never evidence of upstream behavior.

## Porting rules

- Port behavior, not code. A change is done when this crate's output equals upstream's for the same
  input, shown by an oracle item: a ported upstream test, a generated case or the corpus. Keep
  upstream's order of steps where the output depends on it (the extraction pipeline mutates one tree);
  elsewhere the code takes the shape that fits this crate.
- Before porting an upstream change (a fix, an optimization, a refactor or a new behavior), check what
  this crate does today on the input the change concerns, and act on the outcome:
  - The crate has the old output (the same bug, or the behavior is missing): port the change in output.
  - The crate already gives the new output (fixed earlier, or its structure never had the problem): no
    code change; the ported upstream test, or a case that pins the output, is the evidence.
  - The change has no effect on output (speed, typing, logging, an exception path this crate never
    takes): not ported. An upstream optimization is weighed against this crate's own measured cost
    (`docs/architecture.md`, Performance and memory), not copied.
  - The crate gives a third output, even one that looks better than upstream's: parity decides, so it
    is a bug to fix unless a `docs/deviations.md` row records it (Port upstream bugs as they are).
- A function is ported only if a call chain from a public API item reaches it.
  - Chains. The roots are the items public at the crate root without the `__internals` feature, with
    the pub methods, fields and trait impls they have when that feature is off (`docs/architecture.md`,
    Public API). A function is alive when some chain of production calls, through any number of private
    functions, runs from a root to it; a direct caller is not required, and a chain that exists only
    under the `decompress` or `rusty_xml` feature counts. A function that no chain reaches is dead, even when other
    dead functions call it.
  - Not links. A test, a generated table, an example, a benchmark, a fuzz target and an `__internals`
    re-export never keep a function, constant, type or variant alive. A test calls the production
    function that carries the behavior; a test-only wrapper or entry point, and a generated test table
    (a `cases.rs` or a `tests/` table) that exists only to feed one, are deleted (Kept anyway names what
    stays). The wrapper's test moves to the production function; its trace comment moves there too when
    that function carries the behavior (the one trace line then names both upstream functions) and is
    dropped otherwise.
  - Kept anyway. The reference path of a twin listed in `docs/architecture.md` (Protected structures)
    stays while the twin exists, because that rule requires a test that compares the twin with it.
    Test and measurement infrastructure stays: code that ports no upstream behavior, has no
    `// upstream:` trace of its own and exists to build test input or to read production state. The
    set is closed, and adding to it needs the maintainer's approval: the tree dump `dom::dump` and
    `dom::dump_from` with their helpers, the cancellation proof harness in `src/cancel.rs`, the rerun
    counter `Call::{count_reruns, note_rerun}`, the arena accessors `Tree::capacity` and
    `Tree::all_nodes`, `Tree::add_text`, `Tree::is_valueless`, `pyjson::dense`, the shared fixed-seed `test_rng::Xorshift` of `src/test_rng.rs`, the `Document` builders
    and accessors `empty`, `set_body`, `set_comments_body`, `body_tree`, `body` and `comments_body`,
    and `Source::Tree`, by decision the only feed of the caller-tree stack tests. It sits behind
    `#[cfg(test)]` or
    `__internals`, or under `cfg_attr(not(feature = "__internals"), allow(dead_code))` or
    `cfg_attr(not(test), allow(dead_code))` where `cfg` would not compile it (a variant that production
    code matches) or where it already sits. It stays while a counting caller
    uses it. A caller counts when it does work of its own: a test that asserts the result or state of a
    function that a chain from a public API item reaches, beyond the helper's own result, even when it
    reads that result through the helper (`dump(parse(html))` counts, `dump` of a hand-built tree does
    not); a measurement target (`tests/measure_*.rs`) that records the helper; or production code,
    compiled without `cfg(test)`, whose result reaches the output. A test that asserts only the helper
    itself (its return value, state or identity) is not a counting caller: it stays while the helper
    stays, and goes with the helper when no counting caller remains. A test-only wrapper of a production
    function that the test can call itself, and a function with an `// upstream:` trace that only tests
    call, are not infrastructure (Not links); an `__internals` item that only exposes a crate-private
    item to a test in `tests/` is.
  - Porting. Before porting an upstream function, read its call sites at the pinned commit and name the
    chain that will reach its Rust function; a function that no chain reaches is not ported, and
    neither are its upstream tests.
  - Deleting. When a change cuts the last chain to a function (upstream dropped a call, the port no
    longer needs it, a file goes), delete that function and every function that only it reached, in
    the same change, with their tests, generated tables and columns, the generator code that only feeds
    them and the doc lines that describe them. A `docs/deviations.md` row goes with the difference it
    records; a row whose difference moves to another function is rewritten there. Never leave one
    behind under `#[allow(dead_code)]` (or a `cfg_attr` of it), `#[cfg(test)]`,
    `#[cfg(feature = "__internals")]` or a test that still calls it, except what Kept anyway keeps.
- Put each port in the Rust module `docs/architecture.md` maps to the upstream file: one Rust module
  per upstream file, a file or a directory (`name.rs` plus `name/`) whose files the module map lists,
  so a diff of one Python file points at one Rust module. A split of a file moves whole functions; a
  function is split, merged or inlined only as `docs/architecture.md` (Performance and memory) allows,
  and one that a public API item reaches and that a ported test or generated table also calls keeps
  its entry point.
- File size guide: production files 800 lines, test files 1,000. Past the guide, split by concern, or
  keep the file with a `//! size: <reason>` line in its module doc (`// size: <reason>` in a file with
  no module doc). A file never exceeds 1.5 times the guide, reason or not. Generated files are exempt
  and never read whole. `scripts/size-check.sh` enforces this guide. Unit tests sit in a sibling `tests.rs`
  or `tests/`, never inline.
- Names follow Rust style, not upstream spelling: rename where it reads better (`xmltotxt` becomes
  `xml_to_text`), drop the leading `_` of private helpers (visibility says private), `HtmlParser`
  not `HTMLParser`, a suffix for a Rust keyword (`ref_`). The trace comment below is the link to
  upstream, so a rename never loses it.
- Give each function that carries upstream behavior one trace comment naming the upstream function
  whose output it matches: `// upstream: main_extractor.py::handle_paragraphs`. No line numbers; they
  drift every release. A function that matches no single upstream function (a helper split off for
  the stack proof, a read-only twin, a merged step) carries no trace, and its doc names what it serves
  and why the output is equal; a function that receives a trace under Not links names both upstream
  functions in its one line. A libxml2 rule takes `// libxml2: HTMLparser.c::htmlAutoClose` (the
  file and function of the libxml2 release `src/dom/parse/tables.rs` is generated from); an lxml port
  keeps `// upstream: lxml/html/__init__.py::fn`.
- Record a difference from upstream, deliberate or forced, as a row in `docs/deviations.md` with an
  id, and put `// deviation: D-n` at the spot in the code, when it is in what the public API returns,
  in what a ported test or a generated table observes of an output, or in a limit, a memory bound, an
  error kind, the API surface or the concurrency semantics. A difference of mechanism takes no row
  when it is an optimization, a clean-up or a fix of something upstream does unreasonably (this crate
  changes a tree in place where upstream deep-copies it) and no input can change the output; it takes
  a row only when it is so large that it may change the output on some input. A ported upstream test
  that observes such a mechanism (a document left unchanged after a call) is ported without that
  assertion, with a one-line comment saying why, and keeps its upstream name. Cancellation points are
  the crate's own contract and take no row. An unrecorded difference of the recorded kinds is a bug. A
  row stays while the difference it records exists, whatever its kind.
- Port upstream bugs as they are, unless a row in `docs/deviations.md` says otherwise: parity comes
  first, and a fix belongs upstream. A bug is a candidate for fixing here when a reproducing input shows
  lost, duplicated or corrupted content or metadata, a hang, time or memory out of proportion to the
  input, or a security risk to the caller. A different heuristic choice is not a bug. A fix that leaves
  output equal follows the Runtime rules and needs no approval. A fix that changes output needs the
  maintainer's approval: give the maintainer the input, upstream's output, the proposed fix and what it
  changes in parity, and port the bug as it is until then. An approved fix takes a row,
  `// deviation: D-n` and a test that pins the new output.
- A named upstream constant keeps its upstream name and lives in the Rust module of the upstream file
  that defines it (`ESCALATION_MAX_LENGTH` in `extraction.rs`); `settings.cfg` values go in
  `settings.rs`. Never inline one at its use.
- A call into a module a later phase ports stays in place: it calls a stub that
  takes the inputs the later phase will need and returns the neutral value (no duplicate, no
  metadata), marked
  `// todo(phase N): <module>`. Tests that depend on it are `#[ignore = "phase N"]`. Never delete the
  call site to make a test pass.
- Exceptions. An upstream `raise` that upstream itself catches becomes an `Err` that reaches the same
  handler (the `raise ValueError` rejections in `bare_extraction` become typed rejections). An
  exception that escapes upstream becomes a typed error, never a panic. Arithmetic and indexing where
  Python would raise (`ZeroDivisionError`, `IndexError`) or where Rust would overflow use checked
  forms.
- Fast mode only, for now. The port covers upstream's `fast=True` path; `fast=False` is not ported
  yet (deviation D-1, Phase 11). Until Phase 11 lands, this crate leaves the readability and jusText
  fallback to the caller, who gets a typed rejection and can run a fallback of their own.
  - `Options` has no `fast` field while only fast mode exists.
  - At each upstream `if not options.fast` (or `if options.fast`), port the fast branch only and mark
    the spot `// deviation: D-1`, so Phase 11 finds every place the slow branch goes.
  - An expression that reads `options.fast` as a value (`keep_teasers=options.fast` in
    `main_extractor.py`, the `fast` argument `core.py` passes to `extract_metadata`) takes `true`.
  - An upstream test that runs with the default `fast=False` is ported with the fast-mode result.
    When that differs from the upstream assertion, the test asserts the fast-mode output from
    upstream Python and says so in a comment citing D-1.

## Other ports as prior art

Other ports of trafilatura exist, and reading them can save time: how they model the tree, handle an
edge case, structure tests or make a hot path fast. Treat them as ideas to evaluate, not as a
reference. Many follow an older upstream release, carry changes of their own or are no longer
maintained; most translate the Go port rather than the Python library.

- Implement from upstream Python. An idea from another port is a starting point; the code that lands
  is written for this crate, from the upstream function, in this crate's style and structure.
- Verify before relying on an idea: compare it with the upstream function at the pinned commit (same
  branches, constants and order). A difference in output, or of a kind the departures rule lists, is
  fixed or recorded in `docs/deviations.md`.
- Cite upstream only. Trace comments, docs, tests and commit messages point at the upstream function
  (`// upstream: file.py::fn`), the one place a reader checks behavior; other ports are not cited as
  a source, so the reference never splits.
- Agreement with another port's output is not parity; parity is upstream Python output only.

## Runtime rules

These hold for the whole crate; `docs/architecture.md` (Runtime contract) has the details.

- Synchronous and CPU-bound: no `async` in the pipeline.
- Cancellable: every extraction entry point takes a `Call`. Check it at stage boundaries and inside
  every loop over nodes, about every `CHECK_INTERVAL` nodes; a function that checks it returns
  `Result`; a check never changes a branch.
- Bounded: `MAX_FILE_SIZE` and `MAX_TREE_SIZE` as upstream applies them, except that gzip and zstd
  output past `MAX_FILE_SIZE` is rejected (D-29), nesting depth 256, and the added `max_nodes` and
  1,000 attributes per tag (D-5), the input cap `max_input_bytes` (D-11), the output cap
  `max_output_bytes` (D-34) and 8,000,000 JSON values per parse (D-33).
  Recursion only where `MAX_DEPTH` bounds its depth, with a test that proves it fits a 512 KiB stack
  in a debug build, so a default thread stack is enough (a musl host that spawns its own threads sets
  512 KiB). `scripts/test.sh` runs these tests in the dev profile from a list; a new one goes on that list.
- No hidden clock: `max_date` is per call (`Call::max_date`), never read from the clock when the
  extractor is built.
- Panic-free on any input. `unwrap`, `expect` and `panic` fail clippy outside tests; `string_slice`
  fails everywhere, tests included; `indexing_slicing` warns and CI denies warnings. A shared helper
  under `tests/` starts with
  `#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic, clippy::indexing_slicing)]`.
  Use checked arithmetic and never let two `RefCell` borrows overlap.
- Every `pub` item has a doc comment (`missing_docs`, denied by CI).
- No process-global mutable state: caller-owned values instead. `unsafe` is forbidden.
- Dependencies: follow the policy in `docs/dependencies.md`.
- Performance: never change output; the protected structures of `docs/architecture.md` (Performance
  and memory) stay unless a measurement and a reason say otherwise.
- No text built only to test or count: a char count walks the text pieces, never a joined String.
- Borrow before clone: a value that is only read is borrowed. A copy stays only where this crate's
  code mutates after it.
- No per-element rebuild of a set over the whole tree: build it once per pass.
- Allocations stay bounded by the input limits; a call frees everything it allocated when it returns.
- No thread outlives a call. `Extractor::extract_batch`'s scoped workers are the one place the library
  spawns threads.
- No global cache and no global allocator: a cache is owned by the caller, the allocator by the binary.
- One gated exception to the three rules above on state, caches and freeing on return: `charset-norm`'s
  memo arrays and thread-local scratch pool (`docs/dependencies.md`, `docs/architecture.md` Runtime contract).
  State kept inside `string_cache` and `regex-automata` is admitted because it never changes output
  and does not grow with the number of inputs (`docs/dependencies.md`, Policy).
- Measure before and after a resource change: output digests equal on both option sets, the numbers in
  the commit message (`docs/architecture.md`, Performance and memory).

## Tests

The upstream `tests/<name>_tests.py` of each module in the module map is its specification. It becomes
the `<name>_tests` test target (`tests/<name>_tests.rs`, or `tests/<name>_tests/main.rs` with submodules
that follow the upstream file's test order), case by case, keeping each test name
(`test_extract_with_metadata` becomes `fn test_extract_with_metadata`), so a changed upstream test
points at one Rust test. Tests of out-of-scope modules and tests of a function that no public API item
reaches are not ported.

A test never decides pass or fail on speed, except a hang guard, whose bound is the larger of 10 s and
10 times the test's slowest measured time on CI (the junit report of the CI test job keeps passing output).
A complexity claim is tested by an input sized so the regression takes several times the bound, or by an
operation count that can grow; an input whose worst case a cap bounds is a hang guard only. A timing ratio
test stays `#[ignore]`. A test ported from upstream keeps upstream's bound.

## Commands

`docs/development.md` lists the scripts; `scripts/test.sh` (or `.ps1`) runs every check CI runs.
Scripts come in `.sh` and `.ps1` pairs with the same arguments: change both together.
