# Dependencies

The policy that admits a dependency, and why each dependency in `Cargo.toml` is there. Read it before
adding, changing or removing one. A row is added with the dependency and removed with it.

## Policy

- Fewest dependencies that do the job. Write a small piece (a few hundred lines) before taking a crate
  for it. Two pieces are written here and have no row: JSON parsing (`pyjson`) and NFC
  normalization (`pyunicodedata`, over tables generated from the oracle's Python); the crates differ
  from CPython in output, see `gotchas.md`, "json and unicodedata".
- A Rust crate named after a Python package is not that package. Where upstream calls `htmldate` or
  `courlan`, port the logic it uses; take a crate only for infrastructure with no upstream logic in it
  (HTML parsing, regex, encoding tables and detection).
- Take a crate only when it is actively maintained (a release in the last 12 months and issues being
  answered), widely used or backed by an organization, and under a license `deny.toml` allows.
  Dev-only crates (tests, benchmarks, measurement) never reach users: stable and widely used is
  enough, without a recent release.
- One version of each crate in `Cargo.lock`: `cargo deny check` fails on duplicates, advisories,
  unmaintained crates, unknown sources and unknown licenses.
- Each dependency has a row in the table below: what it replaces upstream and why this crate.
  No exact `=` pins and no git dependencies; Dependabot moves versions weekly.
- Each requirement in `Cargo.toml` (normal, optional and dev) is a real minimum: the `minimal-versions` job
  in `_ci.yml` resolves each to its lowest allowed version and runs the tests with the parity fixtures.
  Raise the requirement when a newer version is needed.
- A gated exception admits a crate that fails the maintenance rule above or the process-state rule of
  `architecture.md` (Runtime contract) when a parity test proves it returns what upstream's counterpart returns, except for the inputs a deviation row lists (D-35). Its row names the gate, the
  version requirement is a tilde so a minor release cannot change behavior unseen, every bump reruns
  the gate, and the costs the exception carries (a `deny.toml` skip, process-wide state) are recorded
  in the row. `charset-norm` is the one today.
- A crate that is not widely used or backed by an organization is also allowed for a parser behind an
  off-by-default feature that the caller also selects at run time. Its row names this exception.
  `rusty_xml` is the one today.
- A young crate may replace a standard-library routine, by maintainer decision, when its contract is that
  routine's and a differential test in this repository compares the two. Its row names this exception.
  `rogue-unit` is the one today.
- State that a dependency keeps across calls, which the same rule forbids, is also admitted, with no parity
  gate, when it never changes output, is bounded by the number of concurrent callers or of live values and
  not by the number of inputs, and its measured size is in the dependency's row. `regex` (through
  `regex-automata`) and `web_atoms` (through `string_cache`) are the two today. A version bump that changes
  how that state is kept or bounded reruns `tests/measure_state.rs`.
- Optional functionality goes behind a cargo feature so the default build stays small.
- The `fuzz/` crate has its own `Cargo.lock`, outside `cargo deny` and its license allow list (libFuzzer
is NCSA), moved by its own Dependabot entry, and never shipped to users.

## Table

| Crate | Kind | Replaces upstream | Why this crate |
| --- | --- | --- | --- |
| `html5gum` | always | `lxml.html` parsing (libxml2's HTML tokenizer) | WHATWG tokenizer with a byte-level emitter and no tree builder; `src/dom/parse/emitter.rs` applies libxml2's name, attribute and raw-text rules on top. Default features off |
| `charset-norm` | always, `~4.1.0` | `charset_normalizer` (`detect_encoding_with`) and the Python codecs (`decode_bytes`) | A port of charset_normalizer with CPython-compatible codecs of its own. It replaces a WHATWG-based detector and decoder, which gave one guess where upstream gives a ranked list. A gated exception to the Policy: young and single-author. Gate: `detect_encoding_matches_charset_normalizer` (23 synthetic inputs) and `corpus_encoding_matches_charset_normalizer` (the 27 non-UTF-8 corpus pages) compare `detect_encoding_with` and `decode_bytes` with charset_normalizer 3.5.3 as upstream calls it; identical on every case except `retry_whole`, which D-35 records. Its per-character properties follow newer Unicode tables than the oracle's (D-40), guarded by `character_properties_match_charset_normalizer`. The tilde keeps a minor release from changing detection under dependents whose lock files this repo does not control; every bump of the requirement reruns the gate. Costs it carries (decision D1, D2): `unicode_names2` pulls `phf` 0.11 beside `web_atoms`' 0.14, skipped in `deny.toml` with the license `Unicode-DFS-2016`; and process-wide state, about 3 MiB of statics (two memo arrays) plus a thread-local scratch pool that stays allocated after a call (2.7 MiB after one 305 KB page, not growing across calls). An issue asks `charset-norm` to drop `unicode_names2`; when a release without it lands, raise the requirement, remove the `phf` skips and rerun the gate |
| `memchr` | always | none (`re`'s own scan) | the byte search of `htmldate::extractors::date_cores`, which jumps from one date separator to the next; already in the graph through `regex`, so it adds no crate. A byte loop in its place costs 2,694,951,908 whole Ir against 2,512,636,436 on `inline_script_20m_meta` (+7.3%) |
| `regex` | always | `re` | rust-lang regex; lookaround and backreferences are written by hand (`gotchas.md`). Each shared regex keeps a match-cache pool for the life of the process, admitted as state that never changes output (Policy): one owner cache and 8 stacks, each holding as many caches as were in use from it at once, so at most 8 per concurrent caller plus one (`regex-automata` 0.4.19 `util/pool.rs`). Heap of all the caches after 10 `extract_batch` batches over the 1,047 corpus pages with 1 to 32 threads, MB = 10^6 bytes: 8.5 to 10.5 (TXT), 50.5 to 57.9 (rich Markdown); at 16 and 32 threads still rising at batch 10 |
| `lean_string` | always | none (Python `str`) | The string type of `Node::text`, `Node::tail` and attribute values: 16 bytes, also inside an `Option`; a string of at most 16 bytes lives in the field, and a longer one keeps one reference-counted heap block that a copy shares until it is written (`docs/architecture.md`, Performance and memory). One maintainer, used by Nushell and SpacetimeDB. MIT. Default features off: no `std`-only items are used |
| `blake2` | always | `hashlib.blake2b` | RustCrypto's BLAKE2b, the digest `hashlib` computes; the content fingerprint is built on it, the duplicate cache keys its entries with a 16-byte digest (D-24), and `fingerprint_matches_python` checks the fingerprint's values. Default features off |
| `psl` | always | `courlan` (the suffix list of `get_registrable_domain`) | Maintained, MIT/Apache-2.0, with the Public Suffix List compiled in and no runtime data. Its list release differs from the one courlan's data was cut from, so `extract_domain` differs for hosts under the rules only one list holds (D-18). `Suffix::typ()` skips the Private matches, because courlan follows the ICANN section only, and `REGISTRABLE_CASES` checks the result. The policy still leaves suffix data under MPL-2.0 out of the repository. Default features off: the `helpers` free functions are not used |
| `web_atoms` | always | none | Servo; supplies the entity table for `pyhtml::unescape`, which `entity_table_matches_python` checks, and `LocalName`, the type of tag and attribute names in `Node`. Through `string_cache` that brings a process-wide atom set, admitted as state that never changes output (Policy): an entry is freed with its last atom, so it follows the live trees, and the 4,096-bucket table (64 KiB) stays. Over the 1,047 corpus pages 5.07% of tag and attribute names reach the set, 0.46 MB with all the trees held |
| `flate2` | feature `decompress` | `gzip`, `zlib` | rust-lang; pure-Rust `miniz_oxide` backend (D-4) |
| `brotli-decompressor` | feature `decompress` | `brotli` | Decompress-only, forbids `unsafe` by default (D-4) |
| `rogue-unit` | always | none (CPython's UTF-8 decoder) | SIMD UTF-8 validation with the contract of `str::from_utf8`, on the parser's `decode` and on byte input, borrowed and decompressed; MIT, no dependencies. The maintainer's exception to the Policy: first published December 2026, few users, `unsafe` SIMD on untrusted bytes. `validate` and `validate_owned` panic (`unreachable!`) if the SIMD check rejects valid input, a bug in the crate that `str::from_utf8` cannot have; accepted. The gate is `decode_equals_lossy` |
| `ruzstd` | feature `decompress` | `zstd` | Pure Rust, no C build (D-4) |
| `rusty_xml-html`, `rusty_xml-sax`, `rusty_xml-core` | feature `rusty_xml` | `lxml.html` parsing, for `Parser::RustyXml` only | A faster HTML parser following libxml2 2.15.3, fed to the tree through its SAX events (`src/dom/parse/sax.rs`). The maintainer's exception to the Policy: young, with one publisher; used only when the caller turns the feature on and selects the parser. MIT OR Apache-2.0. It brings `rusty_xml-tree`, `compact_str` 0.10 (contains `unsafe`) and `static_assertions` |
| `dhat` | dev | `tracemalloc` | Peak heap and allocation count per page for `scripts/measure`; dev-only, so stable and widely used is enough (Policy) |
| `criterion` | dev | none | Statistics-backed timing of the sample for `benches/` and the CI regression job; dev-only, so stable and widely used is enough (Policy); pulls a second `syn`, skipped in `deny.toml`; pulls `alloca`, whose build script compiles C through `cc`, so a dev build with all targets needs a C compiler (GitHub runners and the `rust` base images have one) |
| `serde_json` | dev | none | Reads parity fixtures in tests; never a normal dependency |
| `similar` | dev | none | Myers line diff for the parity check's per-hunk classes; dev-only, so stable and widely used is enough (Policy) |
| `libfuzzer-sys` | fuzz (`fuzz/` crate) | none | The cargo-fuzz runtime; lives in its own crate and lock, never reaches users; bundles libFuzzer (NCSA) |
