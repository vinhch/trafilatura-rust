# Phase plan

This plan is the durable record of what trafilatura-rust ships next and the items still open. It
holds current state only; history is in git. `AGENTS.md` holds the porting rules every phase works
under and `docs/architecture.md` the runtime contract; this plan does not restate them.

How the plan is kept:

- A phase runs its own brainstorm and design gate before code; nothing here pre-decides its design.
  Design specs and implementation plans are working files under `.superpowers/` (not tracked); once a
  design is approved, the decisions that outlive the phase move into `AGENTS.md` and the pages under `docs/`.
- A row moves from Remaining to Shipped when its done-when criteria hold, citing the commit or tag.
- A register row leaves the register when it closes. Ids are never reused: `OI-n` for open items,
  `F-n` for followups.
- A citation of this plan names an id or a heading, never a line.

## Roadmap

The parity bar for every phase is upstream Python output at the pinned release with `fast=True`
(D-1), compared by the parity harness Phase 2 builds.

### Remaining phases

Phase numbers are ids, not positions: the Order column gives the sequence, and Blocked by names phase ids.

| Order | Phase | Status | Done when | Blocked by |
| --- | --- | --- | --- | --- |
| 6 | 15. Test hardening: F-75, F-78, F-85, F-88, F-95, then the register sweep. 15a, F-75, F-78, F-88, F-95: the fast-mode oracle values in one generated file checked on every PR, the probe-window reach rows, wall-clock verdicts turned into hang guards, the comment and DOCTYPE tree cases. 15b, F-85: `Ns` removed. 15c, the Followups and Open items registers checked against HEAD and shortened, each closure approved | 15a done (1fb84c7..e96aa68), 15b done (3fb59fc..5f3b27d) | Each listed followup closed or rewritten, and the registers swept | none |
| 7 | 16. Performance pass 2, local fixes: F-26, F-27, F-28, F-48, F-63, F-65, F-77 | Not started | Each listed followup closed or rewritten | none |
| 8 | 17. DOM memory layout: F-25. Changes the `Node` layout every ported function reads, so it runs its own design gate on Phase 16's measurements | Not started | F-25 closed or rewritten | 16 |
| 9 | 11. Slow mode (closes D-1): port `external.py` and `readability_lxml.py`, add the `fast` option, fill every `// deviation: D-1` branch, regenerate parity fixtures in both modes; port the used parts of `justext` or use a maintained jusText crate, judged on parity fixtures and the dependency policy; likely behind a cargo feature | Optional, not planned | Corpus parity in both modes | none |

### Shipped phases

| Phase | Shipped in |
| --- | --- |
| 0. Scaffold: Apache-2.0 license and NOTICE, crate skeleton with panic and unsafe lints, `cargo-deny` policy, `.sh`/`.ps1` scripts, CI, release and quality workflows, Dependabot, `AGENTS.md` | `eac2d8d` |
| 1. Core design: tree model, public API, cancellation, limits, module layout, first dependencies (`AGENTS.md`, D-2..D-4) | `521051e` |
| 2. Parity harness: `tools/parity/` fixture generator, `scripts/fixtures` and `scripts/measure`, the parity test and report, `dom/` (arena tree, html5ever parse, depth and node limits), `utils::decode_file`, `error.rs`, `cancel.rs` | `35a3e8a` |
| 3. Extraction core: `settings`, `utils`, `htmlprocessing`, `xpaths`, `main_extractor`, `baseline`, `core`, the `xml` tree helpers, TXT, Markdown (with its escaping) and HTML output, the public API (`Options`, `Extractor`, `Input`, `Document`, `html2txt`), corpus parity on `txt`, `markdown` and `html`, and the extraction measurements | `b42ba5a` |
| 4. Metadata: `metadata`, `json_metadata`, and the `htmldate` and `courlan` parts they call; the `keep_script_text` option keeps the `script` and `style` text the parse drops when metadata is off (D-14), since htmldate runs its date patterns over the serialized tree | `5e72b16` |
| 5. Deduplication: `deduplication` with `content_fingerprint`, `sample_tokens`, `Simhash` (`validate`, `similarity`), `generate_bow_hash`, `duplicate_test` and the `DedupCache` on `Call`; deviations D-22 to D-26 | `723b5e5` |
| 6. Output formats: `xml` (XML, XML-TEI, JSON, CSV): `control_xml_output` with the `remove_blank_text` reparse as a tree pass, `build_tei_output` and `check_tei`, `build_json_output`, `xml_to_csv`, checked against upstream output by the corpus and the generated output cases; `validate_tei`, the TEI DTD check, is not ported (D-27, F-69) | `0cdd91c..d6ca7c5` |
| 7. First release: 0.1.0 on crates.io through `release.yml` on trusted publishing (`rust-lang/crates-io-auth-action`, no token secret), with a GitHub Release with generated notes per tag (`github-release` job). 7a, crate cleanup: the module-level `allow(dead_code)` narrowed, F-45, F-49, F-57, F-64 and F-70 closed, F-71 investigated and recorded, still open (`fbd598b..9b6234e`). 7b, packaging, CI and publish: the `include` list checked by `cargo package`, the check against `=` requirements in `scripts/test.sh` and `.ps1`, the minimal-versions job in `_ci.yml`, F-5, `cargo publish --dry-run` in the release verify (`33588bb..95c89e2`). 7c, the binding handoff `rust-trafilatura-dotnet/.work/trafilatura-rust-migration-handoff.md`: the binding moves to 0.1.0 with its options, errors and cancellation mapped onto `Options`, `Call` and `ExtractError`; a `CancellationToken` reaches native code as `Call::cancel` in place of the time budget, its worker cap and runaway workers; the crate gets no HTML method on `Document` (comments HTML is F-80); the consumer `content-search-connectors` threads its engine token through and drops its worker cap code. The migration, the new `RustTrafilatura` version and the consumer change run in those repos | `fbd598b..35f7bd5` and the 7c handoff |
| 8. Hardening, input limits and parse memory: bounds every input-driven cost, lowers the parse and extraction peak and takes the measured hot-path wins, all without changing output | `accc975` |
| 9. Harness and benchmarks: per-line classification of parity differences, generator hygiene for the fixtures, measurement with the `bench.yml` regression job (`scripts/regression.sh`), and mutation testing: a weekly `cargo-mutants` job in `quality.yml` over the `main_extractor`, `metadata`, `htmldate/validators` and `htmldate/core` modules (`examine_globs`), sharded 17 ways, with the one equivalent mutant listed in `.cargo/mutants.toml` | `5725382` |
| 10. Parser and encoding parity (D-2, D-3 closed), against lxml 6.1.3 on Linux (libxml2 2.14.6). 10a, the lxml comparator: tree, outputs and metadata compared with the `lxml` fixture variant, per-page classified report, F-72. 10b, the libxml2 tree builder on `html5gum`, replacing html5ever: `HTMLparser.c` rules from generated tables, the `lxml` variant as the gating oracle, the `html5` variant dropped. 10c, `detect_encoding` and `decode_file` on `charset-norm` behind a parity gate against charset_normalizer 3.5.2 (23 synthetic inputs and the 27 non-UTF-8 corpus pages identical), `chardetng` and `encoding_rs` removed, every one of the 1,044 pages gated with no port-bug left, and the parser followups F-86, F-89 and F-91 | 10a `b85a5a6`, 10b `c23e957`, 10c `fe1f48c..28f5aab` |
| 12. File size and test speed: a size guide for hand-written `.rs` files enforced by `scripts/size-check`, module directories for the production files over it, inline test modules moved out and large test files split, tests built at `opt-level = 1` with the stack proofs in a dev-profile step | `9723a84` |
| 13. Resource use: `Extractor::extract_batch` on scoped workers with its how-to and example, the measurement method (output digests on two option sets, dhat allocation shares, a native threads run), one fix (`char_len` counts characters without building the text), the resource rules in `AGENTS.md` and `docs/architecture.md`, and the clippy lints: four perf lints at warn, and `format_collect` left off | `354c12a..0cdd91c` |
| 14. Release hygiene: the measure build decodes gzip pages (F-76); the brotli reason of D-29 measured on both decoders and pinned by `plain_text_reads_as_oversized_brotli` (F-81); F-84 closed, since CI runs 64-bit targets only and the `to_u32` test skips the case a 32-bit target cannot reach | `6ace6df..1d3f96f` |

## Open items register

| Id | Item | Needed by |
| --- | --- | --- |
| OI-4 | Language check. `language_classifier` (`src/utils/text.rs`) returns `None`, as upstream does without the optional `py3langid`, which the oracle lacks, so `WrongLanguage` never fires and only the `html` `lang` check rejects. Decide whether to add a classifier, behind a cargo feature, and with which model. | A caller needs the content-language filter |

## Followups

Work worth doing after the phases it depends on, not scheduled yet.

| Id | Followup | After |
| --- | --- | --- |
| F-25 | DOM memory layout, one design over the node arena (`Tree`, `src/dom/mod.rs`); the measured shares are in `docs/architecture.md` (Performance and memory). (a) `Node` (120 bytes): links as `Option<NonZeroU32>`, `attrs` as a boxed slice, text shared between a tree and its `Tree::copy` (`detached_copy`, `src/dom/walk.rs`). (b) Text storage: one `String` per text node (`add_text` in `src/dom/parse/builder.rs`, through `Tree::add_text_owned`). (c) Arena compaction: a site's share of one page's peak does not carry to the summed peak, so measure the summed peak first. (d) Attribute values are already `Arc<str>` (`commit_attr`, `src/dom/parse/emitter.rs`); the per-node `Vec` is part of (a). `text` and `tail` stay growable strings: the ported code appends to them, and a reallocation per append would make that quadratic. | A measured need |
| F-26 | `html2txt_tree` (`src/baseline.rs`) serves the recall-escalation check of `src/extraction.rs` only as a character count, yet copies the tree and runs `basic_cleaning` on the copy: a read-only count that skips what `basic_cleaning` removes, checked against the oracle. It reshapes a ported function, so it needs an upstream-shaped design (`AGENTS.md`, porting rules). | none |
| F-27 | `normalize_nfc` (`src/pyunicodedata.rs`): `is_stable` runs up to three binary searches per character from U+0300 (`NFC_NO`, `NFC_MAYBE`, `COMBINING_CLASSES`); one generated quick-check table would replace them. | none |
| F-28 | URLs: `fix_relative_urls` (`src/courlan.rs`) runs per link and splits the base in `urlsplit`, then again in `urljoin` (`src/pyurl.rs`), and `urlsplit` always allocates its parts. Split the base once per extraction and let `urlsplit` borrow when nothing is removed, keeping upstream's function boundaries (`AGENTS.md`, Performance). | none |
| F-29 | Two runs hold a deadline only at stage granularity (`docs/architecture.md`, Runtime contract; D-5). (a) A tokenizer run that yields no token until it ends: add a byte-count check in a wrapper over html5gum's input. (b) `detect_encoding` and `decode_with` (`src/utils.rs`) take no `Call`: add checked variants, called from `load_html`, that check between detector passes and between decode guesses, tested with `CheckTrip::at(k)`. | A caller reports a missed deadline |
| F-31 | Slow mode: readability and jusText read the raw tree, so run them with script and style text kept (`keep_script_text`, D-14) unless each reader is shown to delete those elements before it reads text. | Phase 11 |
| F-48 | Performance, unmeasured: (a) `uri_escape` (`src/dom/serialize.rs`) runs `format!` per escaped byte; (b) `examine_elements` (`src/htmldate/core/examiners.rs`) calls `text_content` per candidate (up to 1,000) over the candidate's full text; (c) `text_bodies` (`src/xml/tei.rs`) walks every descendant of its root, and a tag list on `iterdescendants` filters after the same walk. Measure each before changing it; for (b), with date candidates nested under an element with multi-megabyte text. | A measured need |
| F-63 | Small allocation sites: `trim` (`src/utils/text.rs`) returns an owned `String` (a signature change across callers); text and tail clones in `src/xml.rs`, `src/main_extractor/content.rs` and `src/main_extractor.rs`; `joined_text` (`src/main_extractor/content.rs`) builds a pieces `Vec`, a joined `String` and a stripped copy. | none |
| F-65 | `tests/measure_threads.rs` times the 1-thread count, the baseline of every ratio, with no untimed warm-up, so the ratios may read high. Add a warm-up pass and re-measure the threads figure in `docs/architecture.md` (Threads). | A measured need |
| F-77 | Metadata-on calls keep the script and style text in the parse (`drop_script_text`, `src/api.rs`). Before the 10b parser, the `inline_script_20m_meta` page (`tests/measure/mod.rs`) took 483 ms with that text against 133 ms without. Re-measure on the current parser; if the gap holds, profile the parse of the kept text for a cut that changes no output. | A measured need |
| F-80 | Comments as HTML, which upstream's `build_html_output` lacks at the pin: `convert_to_html` over the comments tree, opt-in, with no new `Format` variant (`Format` mirrors upstream's `SUPPORTED_FORMATS`). Upstream 2.4.0 adds the comments to that output (92d5369), so the sync to it closes this row. | A consumer asks before that sync |
| F-82 | The stack tests (`src/api/tests/stack.rs`) assert only that cleaning sets `needs_script_text` (`assert_rerun_taken`), not that `bare_extraction_pass` (`src/extraction.rs`) takes its recursive rerun, so the stack proof could stop covering the rerun unseen. Add an observable for the rerun, such as a counter under `__internals`. `assert_rerun_taken` builds its options from `Format::Txt` for every format; build them per format if the recall setup comes to vary by format. | The recall path or its per-format setup changes |
| F-87 | `subtree` (`src/xpaths/select.rs`) and the `//html[@lang]` walk of `check_html_lang` (`src/utils/text.rs`) walk every document-level root only when the context's top is `document_roots[0]`; under a later root they walk that root's tree, where lxml walks the whole document. No caller reaches it: every context is the metadata root or a scratch copy. | A caller reaches it |
| F-92 | `charset-norm` pulls `unicode_names2`, hence `phf` 0.11 beside `web_atoms`' 0.14 (skips in `deny.toml`), and keeps two process-wide memos and a thread-local pool (`docs/dependencies.md`, `docs/architecture.md`). An issue asks upstream to drop `unicode_names2`; ask also for a way to own or disable the memos and pool. On a release without them: raise the requirement, drop the `phf` skips and the architecture exception, rerun the detector gate. Separately, `flags_from_name` follows Unicode 17 names while the oracle's CPython 3.13 has Unicode 15.1, and the detector gate covers 50 inputs: compare the flags for every code point against CPython. | A `charset-norm` release without `unicode_names2` |
| F-94 | Re-evaluate `rusty_xml` in place of the Phase 10b builder (`src/dom/parse/`). Blockers: it follows libxml2 2.15.3 while the oracle is lxml on 2.14.6, and it has a depth cap and cancellation but no node or attribute cap (`max_nodes`, D-5). Speed and panics on the corpus no longer block it (0.10.0). | Upstream's lxml moves to a libxml2 2.15 wheel and a `rusty_xml` release adds node and attribute caps |
