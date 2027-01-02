# Architecture

How the crate is laid out and the contracts it keeps: the module map, the runtime contract, the
public API, and the performance rules. Read it before changing module layout, the public API,
cancellation, input limits or anything performance-related. Items marked planned are decided design
that no code implements yet.

## Module map

Python module (under upstream `trafilatura/`) to Rust module (under `src/`), one per upstream file, a
file or a directory (Porting rules in `AGENTS.md`). A row ports the functions of its upstream file that
a public API item reaches; the rest is not ported, except what `AGENTS.md` (Kept anyway) keeps. The status column says what
exists today; phases are in `phase-plan.md`.

| Upstream | Rust | Status | Scope |
| --- | --- | --- | --- |
| `core.py` | `extraction.rs` (`core` would shadow the `core` crate) | exists: `determine_returnstring`, `trafilatura_sequence`, `bare_extraction` and `internal_extraction` (upstream's `_internal_extraction`, which `extract` wraps), both taking a `Source` (a page or a caller's tree); the XML branch of `determine_returnstring` runs the empty-element cleaning loop (`drop_empty_body_elements` in `xml/control.rs`), then `control_xml_output` | the extraction cascade, `bare_extraction`, `extract` and the output step |
| `settings.py`, `settings.cfg` | `settings.rs` | partial: `Extractor`, `Config` (the extraction keys of `settings.cfg`), `Focus`, `Format`, `Document` (with `clean_and_trim`), `set_date_params`, the element lists, `BASIC_CLEAN_XPATH` and `DEFAULT_MAX_NODES` exist | `Extractor` options, `Document` (the result: metadata fields, texts and an owned compact tree of the body and comments body), the `settings.cfg` defaults and the shared tag lists |
| `main_extractor.py` | `main_extractor.rs`, `main_extractor/tables.rs`, `main_extractor/quotes.rs`, `main_extractor/content.rs` | exists: every constant, helper and handler, `prune_unwanted_sections`, `recover_wild_text`, `extract_content` and `extract_comments`; `extract_body` is upstream's `_extract`, private because `extract` names the public entry point | content and comment extraction, the element handlers |
| `htmlprocessing.py` | `html_processing.rs`, `html_processing/cleaning.rs`, `html_processing/convert.rs` | exists: tree cleaning (`cleaning.rs`), pruning, link density, `handle_textnode`, `process_node`, the conversions, `convert_tags` and the HTML output (`HTML_TAG_MAPPING`, `HTML_CONVERSIONS` as `html_conversion`, `convert_to_html`, `build_html_output`) | tree cleaning, pruning, link density, text-node handling, `convert_tags`, HTML output |
| `xpaths.py` | `xpaths.rs`, `xpaths/discard.rs`, `xpaths/select.rs` | exists: the content, comment, discard and metadata selectors (`AUTHOR_XPATHS`, `AUTHOR_DISCARD_XPATHS`, `CATEGORIES_XPATHS`, `TAGS_XPATHS`, `TITLE_XPATHS`) | the content, comment, discard and metadata selectors |
| `baseline.py` | `baseline.rs`, `baseline/page_len.rs` | exists: `baseline`, `baseline_tree`, `html2txt`, `html2txt_tree`, `basic_cleaning`, `build_body`, `block_text` and the JSON-LD readers; `page_len.rs` holds `html2txt_len`, the read-only page measure (Performance and memory); only `html2txt` is public (`api.rs`) | `baseline`, `html2txt` |
| `external.py` | `external.rs` | exists | `compare_extraction`, `prefer_readability`, `try_readability`, `try_justext`, `justext_rescue`, `sanitize_external` and `convert_markup`, each candidate in a tree of its own |
| `readability_lxml.py` | `readability_lxml.rs`, `readability_lxml/measure.rs` | exists | what `Document.summary()` reaches; `measure.rs` is the read-only twin of its subtree walks (Performance and memory); `is_probably_readerable` is not ported |
| `justext_lite.py` | `justext_lite.rs` | exists | `extract_paragraphs` and `tidy_spacing`; the source tree is only read |
| `metadata.py` | `metadata.rs`, `metadata/page.rs`, `metadata/title.rs` | exists: `extract_metadata` and the meta tag, JSON-LD, title (`metadata/title.rs`: `split_title`, `names_site`, `strip_site_suffix`, `title_from_headline`), author, URL, sitename (`title_hostname` in `metadata/page.rs`), markup language (`extract_language`), category, tag and license readers; the date comes from `find_date` (`htmldate/core.rs`) | metadata from meta tags and the tree |
| `json_metadata.py` | `json_metadata.rs`, `json_metadata/author.rs`, `json_metadata/keywords.rs`, `json_metadata/values.rs`, `json_metadata/walk.rs` | exists: `extract_json`, `process_parent`, `json_keywords`, `extract_json_parse_error`, `extract_json_author`, `normalize_json`, `normalize_json_values`, `normalize_authors`, `is_plausible_sitename` and the author, publisher and type patterns; an upstream exception becomes `JsonFailure::Raised`, which the caller treats as `extract_metadata`'s `except Exception` does (D-19 for a title that is no string) | metadata from JSON-LD |
| `deduplication.py` | `deduplication.rs`, `deduplication/cache.rs` | exists: `content_fingerprint`, `sample_tokens`, `Simhash` (`new`, `to_hex`), `duplicate_test` and the caller-owned `DedupCache` (D-22 to D-24, D-26); `is_similar_domain` is not ported, its callers in `feeds.py` and `sitemaps.py` are out of the port | the duplicate test, simhash, content fingerprint and the duplicate cache |
| `utils.py` | `utils.rs`, `utils/text.rs` | partial: decoding and HTML loading, the text helpers (`trim`, `sanitize`, `textfilter`, `line_processing` and the rest), `image_src`, `is_image_file` and `check_html_lang` exist; `safe_relative_url` (over `courlan`) exists, `document_base_url` (`utils/text.rs`) joins the first `base[href]` with the page URL, `language_filter` calls `language_classifier`, a stub (OI-4), `normalize_unicode` (NFC, over `pyunicodedata`) and `as_list` (over `pyjson`) and `language_code` (the first two-letter code of a declared language) exist | text normalization, trimming, language checks, decoding and HTML loading |
| `xml.py` | `xml.rs`, `xml/markdown.rs`, `xml/to_text.rs`, `xml/to_text/output.rs`, `xml/unescape.rs`, `xml/control.rs`, `xml/tei.rs`, `xml/formats.rs` | exists: the tree helpers (`delete_element`, `separates_inline`, `remove_empty_elements`, `keeps_empty`, `is_padding_cell`, `merge_with_parent`, `strip_double_tags`) and the TXT and Markdown output (`replace_element_text`, `xml_to_text`; the escaping, math and link helpers are in `xml/markdown.rs`, the entity decode in `xml/unescape.rs`) exist; `META_ATTRIBUTES` and `meta_items` exist; the XML output (`control_xml_output`), the XML-TEI output (`build_tei_output`, `check_tei`) and the JSON and CSV output (`build_json_output`, `xml_to_csv`) exist; `validate_tei`, the TEI DTD check, is not ported (D-27) | tree helpers and output formats |
| `meta.py` | none | not needed | `reset_caches` clears module-global caches here and in htmldate and courlan; this crate has no global caches (Runtime contract; one gated exception, `charset-norm`, and the dependency state `dependencies.md` (Policy) admits) |
| `downloads.py`, `feeds.py`, `sitemaps.py`, `spider.py`, `cli.py`, `cli_utils.py` | none | out of scope | fetching and crawling belong to the caller |
| none | `dom/` (`mod.rs`, `parse.rs`, `parse/builder.rs`, `parse/emitter.rs`, `parse/fromstring.rs`, `parse/reader.rs`, `parse/sax.rs`, `parse/tables.rs`, `mutate.rs`, `walk.rs`, `serialize.rs`, `dump.rs`) | exists | infrastructure upstream gets from lxml: the arena tree with many roots, the libxml2 tree builder and its emitter (`dom/parse/builder.rs`, `dom/parse/emitter.rs`), whose tokens carry libxml2's name and attribute rules (D-5), the byte-counting reader under html5gum's tokenizer that checks `Call` inside a token-less run (`parse/reader.rs`), the root choice of `lxml.html.fromstring` (`parse/fromstring.rs`) and the tables generated from libxml2 2.14.6 (`parse/tables.rs`), the second tree adapter, over `rusty_xml`'s SAX events, behind feature `rusty_xml` (`parse/sax.rs`); the lxml-semantics edits (`mutate.rs`: moves, `remove`, `strip_tags`, `strip_elements`), the walks and `copy` (`walk.rs`), the serializer (`serialize.rs`: `Tree::tostring`, lxml's `etree.tostring` with `pretty_print` and `with_tail`, one iterative walk that indents two spaces a level up to 60 spaces and writes an element by its local name), the tree dump the parity harness compares |
| none | `pyurl.rs`, `pyurl/` | exists | CPython's `urllib.parse` (`urlsplit`, `urlunsplit`, `urljoin`, `SplitResult.hostname`, `quote`, `quote_plus`, `parse_qsl`), which the URL helpers of `courlan` call; `pyurl/tables.rs` (the NFKC netloc breakers) is generated by `tools/parity/parity/gen_url.py` |
| none | `pyidna.rs`, `pyidna/` | exists | CPython's `punycode` codec and the `ToASCII` step of its `idna` codec (`punycode_decode`, `punycode_encode`, `to_ascii`), which `courlan`'s `_unicode_host` and `_ascii_label` call; nameprep is left out (D-16) |
| none | `pyhtml.rs` | exists | CPython's `html.unescape` (`unescape`) over the entity table of `web_atoms`, which the extraction calls, and `push_complete_reference`, the single-reference form the text walk of `xmltotxt` calls; a decimal reference of more than `MAX_STR_DIGITS` digits fails with `Rejection::InvalidValue` |
| none | `substring_set.rs` | exists | which of several byte strings occur in a text, in one pass (Aho-Corasick with dictionary links), for the forum salvage of core.py::trafilatura_sequence |
| none | `pystr.rs` | exists | Python `str` semantics Rust lacks: `isspace`, `split`, `strip`, `lstrip`, `rstrip`, `splitlines`, `isprintable`, `lower` (final sigma included), `casefold`, `title`, `isupper` (`is_upper`), `islower` of a string (`is_lower_str`), `isalnum` (`is_alnum`), punctuation (`is_punctuation`, the `P*` categories), combining marks (`is_mark`, the `M*` categories), the `unicode_escape` decode (`unicode_escape`, D-20), `isdecimal` (`is_decimal`), `isdigit` (`is_digit`), `unicodedata.decimal` (`decimal_value`), `int(str)` as its canonical decimal string (`int_str`) and the `\w` class, plus `MAX_STR_DIGITS`, the digit limit of `int()`; its tables (`pystr/printable.rs`, `pystr/alpha.rs`, `pystr/alnum.rs`, `pystr/lower.rs`, the lowercase mapping and the two classes of its final-sigma rule, `pystr/title.rs` (also the `casefold` and `str.islower` tables), and `pystr/decimal.rs`, the run starts of the `Nd` digits and the `isdigit` ranges) are generated by `tools/parity/parity/gen_printable.py` and `gen_decimal.py` |
| none | `pydatetime.rs`, `pydatetime/` | exists | CPython's `datetime` and `strptime` pieces htmldate calls: `DateTime::new`, `from_isoformat` (the C parser, which `_pydatetime` does not match), `strptime_ymd`, `from_timestamp_utc` (the Linux range), `timestamp_micros` (a naive value read as UTC, D-21), `strftime_ymd` and `strftime_reference`; the table `pydatetime/cases.rs` is generated by `tools/parity/parity/gen_htmldate_cases.py` |
| `htmldate/settings.py` | `htmldate/settings.rs` | exists | `MIN_DATE` (1995-01-01, naive), the candidate and segment bounds, and `CLEANING_LIST`; `CACHE_SIZE` and `MAX_FILE_SIZE` belong to the lru caches and the download, which the port does not have |
| `htmldate/utils.py` | `htmldate/utils.rs` | exists | `Extractor`, `trim_text`, `clean_html` (a live walk, `LiveIter`, that keeps tails), `remove_if_attached`, and `Pattern` with Python's `findall` and `search`; `NotAfter` stands in for a lookbehind, which `regex` lacks; the decoding and loading helpers are not on the path |
| `htmldate/extractors.py` | `htmldate/extractors.rs` | exists | the string extractors: `try_date_expr` (its digit and discard gates, then `custom_parse`), `regex_parse` (the `MONTH_WORD` lookbehind is checked in code), `extract_url_date`, `idiosyncrasies_search` (60-code-point probe windows and the 1,000-core cap), `pattern_search` and the patterns; `_external_date` gives no date (D-13); the table `htmldate/extractor_cases.rs` is generated by `tools/parity/parity/gen_htmldate_cases.py` |
| `htmldate/validators.py` | `htmldate/validators.rs` | exists | date validation and conversion (`is_valid_date_str`, `validate_and_convert`), the reference comparison (`compare_values`, `update_reference`), the year and YMD filters (`plausible_year_filter` with `Counter`, `filter_ymd_candidate`), and the search bounds (`get_max_date`, D-21); the table `htmldate/validator_cases.rs` is generated by `tools/parity/parity/gen_htmldate_cases.py` |
| `htmldate/core.py` | `htmldate/core.rs`, `htmldate/core/patterns.rs`, `htmldate/core/search.rs`, `htmldate/core/examiners.rs` | exists | `find_date`, `search_page`, the examiners; the tables `htmldate/search_cases.rs`, `htmldate/examine_cases.rs` and `htmldate/find_date_cases.rs` are generated by `tools/parity/parity/gen_htmldate_cases.py` |
| none | `api.rs`, `api/batch.rs` | exists | the public API (Public API): `Options`, `Extractor`, `Input`, `Format` and `html2txt` over `extraction.rs` and `baseline.rs`; `batch.rs` holds `Extractor::extract_batch` and its `BatchOptions`, `Skipped`, `BatchEnd` and `BatchError` |
| none | `pyjson.rs` | exists | Python's `json.loads` (with and without `strict`) over a flat document (`try_loads` tells a `JSONDecodeError` from the other exceptions of the parse; `Json::is_truthy` is Python's truthiness of a node), and `dumps_str` (`pyjson/dumps.rs`), the string part of `json.dumps(ensure_ascii=False)`; `try_loads_with` can record where a lone surrogate escape stood in a string (`Json::string_surrogates`), which `normalize_json_values` reads; written in the crate because `serde_json` differs from CPython's decoder where it changes which JSON-LD scripts parse |
| none | `pyunicodedata.rs`, `pyunicodedata/` | exists | `unicodedata.normalize("NFC")` (`normalize_nfc`); `pyunicodedata/nfc.rs` is generated by `tools/parity/parity/gen_nfc.py` |
| none | `context.rs` | exists | `Ctx`, the per-call context ported functions take where upstream passes `options`, and `BaseBudget`, the bytes the document base may add to targets in one pass (Runtime contract, D-38) |
| none | `cancel.rs`, `error.rs` | exists | `CancelToken` and `Call` (its optional `DedupCache`, set by `Call::dedup`, D-22), `ExtractError`, `Rejection`, `MissingFields`, `TreeLimit` and `InputLimit` |
| none | `async_api.rs` | planned | `extract_async` (feature `tokio`) |

`build.rs` sets `TRAFILATURA_UPSTREAM_VERSION` from the pin in `Cargo.toml`, for the TEI header.

Unit tests (`src/**/tests.rs` or `src/**/tests/`) and generated case tables (`src/**/*cases.rs`) sit beside their module
because they reach private items; `#[cfg(test)]` keeps them out of the library build. Integration tests
under `tests/` reach internals through `__internals`. The generated case tables of the integration targets sit in `tests/<target>/cases.rs`.

The hidden feature `__internals` exposes, for the crate's own integration tests only and unstable, the tree types
(`LiveIter` included), `parse_document`, `parse_fragment`, `dump`, `dump_from`, `ParseLimits`, `Ctx`, the
`settings` types and element lists, the `utils` functions, the `html_processing` functions and constants,
the `main_extractor` handlers, `span`, `prune_unwanted_sections`, `recover_wild_text`, `extract_content`
and `extract_comments`, the `baseline` functions, the `extraction` entry points (`Source`,
`bare_extraction`, `internal_extraction`, `determine_returnstring`, `yaml_scalar`), the `xml` functions
(`delete_element`, `remove_empty_elements`, `merge_with_parent`, `strip_double_tags`,
`replace_element_text`, `xml_to_text`, `md_link`), the `json_metadata` functions (`extract_json`, `extract_json_author`,
`extract_json_parse_error`, `normalize_authors`, `normalize_json`, `process_parent`, `JSON_AUTHOR_1`,
`JSON_AUTHOR_2`, `AuthorList`), the `metadata` functions (`extract_metadata`, `extract_meta_json`, `extract_metainfo`,
`extract_title`, `extract_url`, `normalize_tags`, `check_authors`, `JSON_MINIFY`), `set_date_params`,
`DateParams`, the `deduplication` items `Simhash`, `content_fingerprint`, `sample_tokens` and `duplicate_test`,
`pyhtml::unescape`, `pyjson` (`loads`, `dumps_str`, `Json`, `JsonRef`, `Kind`),
`pystr::{PY_WORD_CLASS, is_alpha, repr, splitlines}`, `pyunicodedata::normalize_nfc` and the `xpaths` items (`Selector`, `alt`,
`BODY_XPATH`, `OVERALL_DISCARD_XPATH`, `PRECISION_DISCARD_XPATH`). `Document` has accessors for its tree under
it (`body_tree`, `body`, `comments_body`).

### Parse pipeline

`parse_document` is `lxml.html.fromstring` and `parse_fragment` is `fragment_fromstring(create_parent="div")`
(`dom/parse/fromstring.rs` picks the root as lxml does). Both take their tree from the parser in
`ParseLimits::parser`. The default, `Parser::Libxml2`, runs the libxml2 builder (`dom/parse/builder.rs`)
on the tokens of `dom/parse/emitter.rs`. The emitter strips one leading U+FEFF and drives html5gum's tokenizer
through its `Emitter` trait: each start and end tag and each text run is a token, and so is a `Skipped` for each comment,
doctype, processing instruction or dropped text run; a crossed limit becomes one `Abort`. It counts a tag's
attributes against `MAX_TAG_ATTRIBUTES`, keeps the first of a duplicate name, charges the attribute budget, and
drops the text of unread `style` and `script` elements when `drop_script_text` is set (D-14). After a start tag
that is not self-closed, it switches the tokenizer by the element's `dataMode` (RCDATA, RAWTEXT, script data or
PLAINTEXT), read from the generated tables (`dom/parse/tables.rs`). The builder keeps the open-element stack,
applies libxml2's implied-end, implied-element and end-tag rules, and ends the parse at the depth cut
(`MAX_DEPTH`). Its loop checks `Call` about every `CHECK_INTERVAL` tokens; the reader under the tokenizer checks it every `READ_CHECK_BYTES` bytes.

`Parser::RustyXml` (feature `rusty_xml`) runs `dom/parse/sax.rs` instead: `rusty_xml`'s HTML SAX parser, which
builds no tree of its own, over the decoded text. The parser decides the tree shape; the adapter applies the
depth cut, `max_nodes`, the attribute budget and `drop_script_text`, and the parser reports the attributes-per-tag
limit. The root choice and everything after the parse are shared. `html2txt` always uses the default parser. The
differences in output are D-42.

Upstream's own dependencies carry extraction logic, so the parts trafilatura calls are ported with it:

| Package | Handling | Status |
| --- | --- | --- |
| `htmldate` (date extraction) | ported as a module named `htmldate` | exists: `find_date` (`htmldate/core.rs`) runs upstream's stages on a copy of the tree; its inputs are `DateParams` (`max_date` from the caller) and the D-21 clock |
| `courlan` (URL normalization and filtering) | ported as a module named `courlan` | partial: `get_base_url`, `fix_relative_urls` and `extract_domain` (`courlan.rs`), `validate_url` and `is_valid_url` (`courlan/filters.rs`), `normalize_url` (`courlan/clean.rs`) and the host helpers `canonical_ip`, `split_port` and `get_registrable_domain`, the last over the `psl` crate (`courlan/hosts.rs`), exist; the other courlan functions are not ported |
| `charset_normalizer` | replaced by the `charset-norm` crate behind a parity gate (`dependencies.md`) | done: `detect_encoding_with` and `decode_bytes` (`utils.rs`) return what upstream's `detect_encoding` and `decode_file` return |
| `py3langid` (language check, optional upstream) | open item OI-4 in `phase-plan.md` | undecided |

## Runtime contract

These hold for the whole crate; upstream has no equivalent. Cancellation points take no row in
`deviations.md` (`AGENTS.md`, Porting rules); a limit, memory bound, error kind or concurrency
difference below cites its D-n.

- Synchronous and CPU-bound. The pipeline never uses `async`: there is nothing to await, and async
  would change every signature on the way down. The optional `tokio` feature (planned) adds
  `extract_async`, a thin wrapper that runs the sync call on `spawn_blocking` and cancels it when the
  future is dropped. Without it the caller decides where the call runs (a thread pool,
  `spawn_blocking`, a .NET worker). The one exception is `Extractor::extract_batch`, which starts
  scoped workers and joins them before it returns: the only place the library starts threads
  (`docs/batch.md`).
- Cancellable. Every public extraction entry point takes a cancellation and deadline handle. It
  travels inside the per-call context (`Ctx`, `context.rs`: the `Extractor` as a `Cow`, so a ported
  function that edits a copy of upstream's options clones it, plus `&Call`) passed where upstream
  passes `options`, and is checked at stage
  boundaries and inside every loop over nodes; a function that checks it returns `Result`.
  The `dom` primitives (edits, walks, `tostring`) are linear in the subtree and take no `Call`, except `copy`,
  `copy_into`, `holds_dropped_text` and `strip_elements`, which take a `&Call` and check it in their loops.
  A function that loops over nodes checks it itself, and `convert_tags`, which runs several walks in a
  row, checks it before each one. A single `dom` walk runs unchecked; its bound is `max_nodes` (D-5). Slow mode's
  serialization of the readability article is one such walk, and it grows with escaping (`&` becomes `&amp;`): it took
  0.16 s for the 336 MB article of a 64 MiB run of `&` and 0.13 s for the 268 MB article of `bytepath_lt_run_cap`
  (release, docker linux/x86_64). The reparse that follows checks like any parse and took about 0.24 s and 0.2 s. The
  parse loop checks about every `CHECK_INTERVAL` tokens, and the reader under the tokenizer
  (`dom/parse/reader.rs`) checks after every `READ_CHECK_BYTES` (256 KiB) bytes it hands out, so a run that
  yields no token still reaches a check, on the fast path (`read_until`, chunks capped at the budget,
  except a decoded run of references, which can pass the
  budget by at most 1,536 input bytes) and on the byte-by-byte paths alike. Under `Parser::RustyXml` the adapter (`dom/parse/sax.rs`) checks before the parse,
  about every `CHECK_INTERVAL` parser callbacks, and from the parser's interrupt, polled about every 16 KiB of input,
  which covers input that produces no callback. The parser also polls inside a long text run, comment,
  raw text or attribute value, and in its passes over the input before parsing (the CR and NUL scan, CR line-end
  normalization). On 63 MiB pages given to `parse_document` with a 60 ms deadline (a comment of dashes behind a CR and
  a NUL, a run of `&amp;` behind the same two bytes, a comment of dash and CR pairs) it finished or returned within
  63 ms, and with a 5 ms deadline (the dash and CR pairs, a run of CRs) within 5.1 ms (the slowest of five runs each,
  release, Windows x86_64). It does not poll inside one name, one run of blanks in a tag or the digits of one character
  reference: a 63 MiB run of such digits returned after 110 ms with a 60 ms deadline (the slowest of three runs, same
  build and host). These are measured figures, not a bound. Peak memory under this parser also follows the
  input where the default parser's need not: `rusty_xml` copies an input that has a CR, copies a comment or raw-text
  run that holds a NUL and reserves a buffer the raw size of a run that has `&`, before the adapter can drop any of it
  (133 MiB of heap for the first of those pages; `tests/memory_guards.rs` bounds the CR, NUL-comment and reference
  shapes separately, not this page). With the `decompress` feature every decoder reads through one reader that checks after
  every `DECOMPRESS_CHECK_BYTES` (256 KiB) of compressed input, since empty blocks and members give no output.
  `load_html` then checks before each `from_bytes` call (the head and tail sample, then the whole input when the
  sample matches nothing), before each decode guess and before `repair_faulty_html`; the longest stretch left
  without a check there is one opaque charset-norm call or one whole-input decode or repair (character sub,
  numeric-reference pass). The charset-norm call took 2.742 s on a 64 MiB input of non-UTF-8 bytes that match six
  East Asian encodings (release, docker linux/x86_64); the decode and repair stretches are not measured. The
  passes over a whole output or a large text check too: `sanitize` about every `CHECK_INTERVAL` lines, the NFC
  step in the decomposition and the composition of a string that is not stable, and the metadata fingerprint
  before each token pass and in its hash loop. Measured on the same setup, on inputs at the caps, the longest
  stretches left without a check in these paths are: decompression 38 ms (gzip or zlib of empty dynamic blocks,
  64 MiB compressed; 8.1 s in all); NFC 1.47 s (64 MiB of U+0301 U+0323, one run that is sorted whole); the JSON
  assembly after its walks 1.29 s (text and comments of 64 MiB of U+0001 each; 0.40 s for quotes); the CSV
  quoting and join 0.94 s (two such fields of quotes); the unescape, control-character removal and trim of one
  embedded-JSON value 0.59 s (64 MiB of `&` before 32 letters); one token pass of the fingerprint 0.57 s (64 MiB
  of `a `); one line of `sanitize` 0.28 s (64 MiB of `&#13;&#10;&nbsp;`); the duplicate key of one text 0.18 s
  (64 MiB). The output shapes were fed to the functions directly.
  The handle is `Call` (`cancel.rs`): an optional borrowed `CancelToken` (`Arc<AtomicBool>`, no
  dependency) and an optional deadline `Instant`. Loops check both about every 256 nodes
  (`CHECK_INTERVAL`: one atomic load and one `Instant::now()`), a constant tuned by benchmarks; cancel
  gives `ExtractError::Cancelled`, the deadline `ExtractError::DeadlineExceeded`. A check only returns
  early with a distinct error; it never changes a branch, so a run that completes gives the same
  output as one with no token and no deadline. `Call` also carries `max_date`, which sets the latest
  date the metadata accepts, and an optional duplicate cache (`Call::dedup`): with a cache, a completed
  run's output depends on the cache's state (D-22).
- Bounded. `MAX_FILE_SIZE` and `MAX_TREE_SIZE` are ported exactly as upstream applies them, except that
  gzip and zstd output past `MAX_FILE_SIZE` is rejected as `InputTooLarge(MaxFileSize)` (D-29).
  `MAX_TREE_SIZE` counts the children of the output body, strips `hi` first, then rejects; empty
  means no limit. Nesting depth stops at 256 as libxml2 does (`MAX_DEPTH` in `dom/parse.rs`): parsing
  ends at the cut and the partial tree is kept. That is upstream behavior, always on. Limits the port
  adds are options: `max_input_bytes` (`ParseLimits::max_input_bytes`: raw input length, checked first in
  `load_html` before decompression) is on by default at `DEFAULT_MAX_INPUT_BYTES`, 64 MiB (D-11), and a
  caller may lift it with `None`; `max_nodes` (`ParseLimits::max_nodes`: elements created
  while parsing) is on by default at `DEFAULT_MAX_NODES` (D-5), and a
  caller may lift it with `None`; `max_output_bytes` (the bytes one output walk builds) is on by default at
  `DEFAULT_MAX_OUTPUT_BYTES`, 64 MiB (D-34), and a caller may lift it with `None`. The JSON parse is capped at
  `MAX_JSON_VALUES` values per call, always on (D-33). Attributes per tag are capped at
  `MAX_TAG_ATTRIBUTES` (`dom/parse.rs`), always on, while the attributes a whole parse keeps
  (`ATTRIBUTES_PER_NODE` per allowed node) are budgeted from `max_nodes` and lifted with it (D-5); the parse stops at the crossing.
  Table construction is bounded by the cells
  it mints: it fails with `Rejection::TreeTooLarge(TreeLimit::TableCells)` once it has minted `MAX_OUTPUT_NODES` of them in
  one tree (D-9). The bytes the document base adds to link and image targets are bounded per conversion pass by the input length (D-38): a `BaseBudget` (`context.rs`) in the `Ctx` of the pass, one `Cell` on the stack of one pass and never shared across threads; the only other `Cell`s in the crate's own code are the error slot and the poll count of one `Parser::RustyXml` parse (`dom/parse/sax.rs`), also local to the call (`Call`, the duplicate cache and the batch workers use atomics and mutexes). The XML and XML-TEI outputs fail with `TreeLimit::XmlDepth` past 256 nested elements, libxml2's parser limit, as upstream's reparse does. Recursion only where `MAX_DEPTH` bounds its depth: every recursive walk carries its step count and fails with
  `TreeLimit::RecursionDepth` before it passes `MAX_DEPTH` (D-32), and each has a stack
  test in the list in `scripts/test.sh`. The stack bound those tests prove is stated in the
  [README](../README.md#scope-and-limitations).
- No hidden clock. Upstream sets `max_date` from `datetime.now()` (`settings.py`). Here a call sets it
  with `Call::max_date`; without one, `extract_metadata` takes today's UTC date, read once per call
  and never when the extractor is built (D-15).
- Panic-free on any input. The crate runs behind FFI, where a panic aborts the host process.
  `unwrap`, `expect` and `panic` fail clippy outside tests; `string_slice` fails everywhere, tests
  included; `indexing_slicing` is a warning, and CI denies warnings. `clippy.toml` exempts only
  `#[test]` and `#[cfg(test)]` code, so a shared helper under `tests/` starts with the `allow` line
  given in `AGENTS.md` (Runtime rules). The `fuzz/` targets (`scripts/fuzz.sh`) check it on arbitrary
  input, weekly in `quality.yml`.
  Clippy does not catch arithmetic overflow, division by zero or a `RefCell` double borrow: use
  checked arithmetic (Exceptions in the porting rules of `AGENTS.md`) and never let two `RefCell`
  borrows overlap.
- Every `pub` item has a doc comment: `missing_docs` warns and CI denies warnings.
- No process-global mutable state. Anything upstream keeps in a module global is an explicit value the
  caller owns. One exception, accepted with the `charset-norm` dependency (`dependencies.md`): the detector
  keeps about 3 MiB of statics (two per-code-point memo arrays) and a thread-local scratch pool that stays
  allocated after a call on the caller's thread (2.7 MiB after one 305 KB page, not growing across calls).
  The memos are pure per code point, so a call's output never depends on them. Two more dependencies keep
  state that calls share, admitted because it never changes output and does not grow with the number of
  inputs (`dependencies.md`, Policy). `string_cache`, behind the `web_atoms` tag and attribute names: a name longer than 7 bytes that
  is not in `web_atoms`' static list is interned in a process-wide set, which locks one of 4,096 bucket
  mutexes on every interning and again on the last drop, which frees the entry; the bucket table (about
  64 KiB, computed) stays for the life of the process. `regex-automata`, behind the crate's shared regexes
  (117 statics): the first thread to match a regex owns a cache, any other thread makes one `try_lock` on
  one of 8 stacks and builds a fresh cache when it fails or the stack is empty, and the caches returned to
  the stacks are kept for the life of the process, so a host thread's caches outlive its calls (sizes in
  `dependencies.md`, the `regex` row). `Send + Sync` options and results, so concurrent calls need no locking by the caller. A
  `DedupCache` shared by calls takes a lock in each of its methods (D-23 for what they see).
- `unsafe` is forbidden.

## Public API

The public API is this crate's own and mirrors upstream's `extract` and `bare_extraction`; the pipeline
under it matches upstream's output. It lives in `api.rs` and is re-exported at the crate
root with `Call`, `CancelToken`, `ExtractError`, `Rejection`, `Config`, `Focus`, `Document`, `DedupCache`,
`DedupError`, `BatchOptions`, `BatchEnd`, `BatchError`, `Skipped` and `Parser`.

| Item | Contract |
| --- | --- |
| `Options` | Builder over upstream's defaults; each method takes and returns `Self`, `build(&self)` makes an `Extractor`. |
| `Parser` | The HTML parser: `Libxml2` (default) or `RustyXml`, which exists only under feature `rusty_xml` (D-42); non-exhaustive, so a `match` still compiles when another crate turns the feature on. |
| `Extractor` | Immutable, `Clone`, `Send + Sync`: one value serves any number of threads and URLs. `extract(&self, &Input, &Call) -> Result<String, ExtractError>` is upstream `extract`; `bare_extraction(&self, &Input, &Call) -> Result<Document, ExtractError>` is upstream `bare_extraction`. |
| `Extractor::extract_batch` | Runs `op` on each item on `BatchOptions::threads` scoped workers (at most 256) and hands each result to `on_result` on the calling thread, with the item's index. Returns `Ok(BatchEnd)`, `Err(BatchError::Spawn)` or `Err(BatchError::WorkerPanicked)`. A cancel or the batch deadline stops the pulls; every worker ends before the call returns. Usage and thread budget in `docs/batch.md`. |
| `Input<'a>` | `Input::bytes(&[u8])` or `Input::text(&str)`, with `.url(&str)` and `.record_id(&str)`. The URL belongs to the call: the call's `Ctx` borrows the stored settings, or owns a copy with `url` set when the input has one. |
| `Format` | `Txt`, `Markdown`, `Html`, `Xml`, `XmlTei`, `Json`, `Csv`, `Python`; non-exhaustive. Maps onto `settings::Format`. |
| `Focus`, `Config` | `Focus` is `Balanced`, `Precision` or `Recall`, in place of upstream's two `favor_*` flags, so upstream's recall-wins resolution cannot arise. `Config` holds the values of `settings.cfg`; `Config::default()` is the cfg file. |
| `Document` | Non-exhaustive result: the metadata fields (`Option<String>`; `categories` and `tags` `Option<Vec<String>>`), `text`, `comments` and `raw_text`. It owns the body and comments body as a compact tree of its own, so the call's arena is freed on return. |
| `html2txt(&Input, clean, &Call)` | Upstream `html2txt`. An empty document gives `Ok("")`; `TreeTooLarge`, `InputTooLarge` (input over the default `max_input_bytes`, or gzip and zstd output over `max_file_size`) and cancellation are errors. |

`Options` defaults and what they map to:

| Method | Default | Notes |
| --- | --- | --- |
| `format` | unset | Resolved per entry point as upstream's defaults are: `extract` takes `Txt`, `bare_extraction` takes `Python`. A set format applies to both. `extract` with `Python` fails with `Rejected(InvalidValue)` after a successful extraction, upstream's `ValueError`. |
| `focus` | `Balanced` | |
| `comments` | `true` | |
| `fast` | `false` | Off, as upstream: `external.rs` compares the own extraction with the readability and jusText ones, and the recall escalation tries jusText and also runs under recall focus. `true` skips both fallbacks. |
| `formatting` | unset | Resolved as upstream: Markdown implies it, other formats do not. |
| `links`, `images` | `false` | |
| `tables` | `true` | |
| `target_language` | none | Two-letter code; with the language classifier a stub (OI-4) only the `html` `lang` check rejects. |
| `config` | `Config::default()` | |
| `max_input_bytes` | `Some(DEFAULT_MAX_INPUT_BYTES)` | `ParseLimits::max_input_bytes` (D-11): raw input length above which `Rejection::InputTooLarge(InputLimit::MaxInputBytes)` is returned, before decompression; `None` lifts the limit. The free `html2txt` always uses the default. |
| `max_nodes` | `Some(DEFAULT_MAX_NODES)` | `ParseLimits::max_nodes` (D-5); `None` lifts the limit. `ParseLimits::max_depth` is not exposed. |
| `max_output_bytes` | `Some(DEFAULT_MAX_OUTPUT_BYTES)` | Bytes one output walk (`xml_to_text`: the text and the comments each, for the text, Markdown, JSON, CSV and Python outputs) may build, counted before the trim; past it `Rejection::OutputTooLarge` (D-34). `None` lifts the limit. |
| `with_metadata` | `false` | Metadata goes into the `Document` of `bare_extraction`, into the header of the text, Markdown and HTML outputs, and into the XML, XML-TEI, JSON and CSV outputs. A URL or author blacklist, or `only_with_metadata`, turns it on; `XmlTei` forces it on (see `keep_script_text`). |
| `only_with_metadata` | `false` | Rejects a page without a date, title or URL with `Rejected(MissingMetadata(_))`, which names the missing fields. Implies `with_metadata`. |
| `author_blacklist` | empty | Names dropped from the author, matched without regard to case; replaces the set. A non-empty set implies `with_metadata`. |
| `url_blacklist` | empty | URLs rejected with `Rejected(BlacklistedUrl)`; replaces the set. A non-empty set implies `with_metadata`. |
| `keep_script_text` | `false` | Keeps the text of `script` and `style` elements in the parse, as upstream does (D-14). With metadata on the parse keeps that text, since a date can sit in it, and frees it once the metadata is read; `true` keeps it for the whole call. The `XmlTei` format forces `with_metadata` on, as upstream does. |
| `parser` | `Parser::Libxml2` | `ParseLimits::parser`: used for the document and for HTML fragments. The free `html2txt` always uses the default. |

`Err(Rejected(_))` stands for upstream's `None` and for a raise that escapes upstream's entry point.
Options that no phase makes work yet are absent, so none silently does nothing: date extraction parameters
(`find_date` runs inside metadata; its `Options` method waits) and `prune_xpath`. Metadata extraction, its
filters and its `Options` methods are in the table above. Deduplication has no `Options` method: its cache is
passed on `Call` (D-22). Each absent option gets its method when its phase lands.

Tree input (upstream's `HtmlElement` for `filecontent`) is internal: `extraction.rs` takes a `Source`,
a page or an element of a caller's tree, which the public methods and the tests that pass a tree use.

These API types never leak into ported functions beyond the context they pass down.

## Performance and memory

CPU time and peak memory per page matter: the crate runs many pages at once inside services that
budget both. Order of priority: parity, then speed and memory.
An optimization is worth doing when a measurement shows it, and it never changes output; one that
would is a deviation and needs the maintainer's approval before it lands. An upstream speed change
is not ported as code: it is a candidate only when this crate has the same cost, measured here.

- Measure, do not guess: time, peak heap and allocation count per page on the parity corpus
  (`scripts/measure.sh`, see `parity-harness.md`). An optimization lands with its numbers in the
  commit message.
- Optimize in the shared layers first (tree, text buffers, selectors, decoding), where it costs the
  ported functions nothing. A function that a public API item reaches and that a ported upstream test or
  a generated table also calls keeps an entry point with the upstream function's inputs and outputs.
  Any other function may be
  merged, split or inlined when the full test suite and the output digests stay equal (the Protected structures
  subsection says how that is read during a sync). Keep upstream's order of steps where the output
  depends on it (the pipeline mutates one tree); a reshape there carries a comment saying what it does
  and why it is equivalent. A function on a recursion path may move its non-recursive branches into
  `#[inline(never)]` helpers in the same module, to keep its frame small under the `MAX_DEPTH` stack
  proof; each helper's doc names the function it belongs to and the helper carries no `// upstream:`
  trace. `handle_lists` and `process_nested_elements` are that case. Where a call site reads only a
  measure of a function's output, not the output itself, the measure may be a read-only twin that
  computes it without the copies and mutations. Adding or removing a recursion-path helper or a twin
  needs the maintainer's approval, and speed alone never qualifies. Each twin is a row of the
  Protected structures table below, which is the whole list. The twin's doc names the functions it replays
  and it carries no `// upstream:` trace; the replayed functions point at it; a test compares the twin
  with the original path on unit cases and on the corpus; the original path stays even when only that
  test calls it (`AGENTS.md`, Porting rules).
- Upstream deep-copies trees (`copy(tree)`, the cleaned backup). Port each copy with the same
  semantics, but a copy that is only read afterwards may be a borrow. A real copy is `Tree::copy`:
  one iterative walk of the subtree that appends its nodes to the arena as one contiguous block in
  document order after a single `reserve`, so the copy's k-th node pairs with the original's k-th.
  Text, tail and attributes are copied (a string longer than 16 bytes stays shared until one side
  writes it). The arena never
  frees: a removed node and every copy stay until the `Tree` is dropped, so memory grows with each
  copy a call makes.
- Memory is bounded by the input limits: no growth that does not follow input size, no cache that
  outlives a call unless the caller owns it, everything freed when the call returns (exceptions inside
  dependencies: Runtime contract).
- Borrow the caller's input bytes; decode to a new buffer only when the input is not already UTF-8.
- The library never sets a global allocator; that choice belongs to the binary or binding.
- `Extractor` parses with the text of `style` and `script` elements dropped, except JSON-LD and
  `settings+json` scripts and the cases D-14 keeps (`ParseLimits::drop_script_text`); the parity tree
  dump, `html2txt` and fragment parses keep that text.
  With metadata on, the parse keeps that text and `bare_extraction` frees it after `extract_metadata`.
  When such an element survives `tree_cleaning`, `bare_extraction` runs again on a full parse, reusing
  the metadata.

### Protected structures

Places where a measured win lives. A change to a place listed here lands with before and after numbers from `scripts/measure.sh` in the commit message, which also names the row, output digests equal on the pages it touches, and for a twin its comparison test green. While a sync port changes the output of a behavior row on purpose, the digests must stay equal on the pages that row does not change, and no test outside the work list of `docs/upstream-sync.md` step 3 may fail.

| Place | Win | Numbers | Guard | Phase |
| --- | --- | --- | --- | --- |
| `baseline/page_len.rs`: `html2txt_len`, a read-only twin of `len(html2txt(tree))` | the escalation gate counts the page without copying the tree | page-measure site Ir -44.5% and -43.8%, whole Ir -1.4% to -4.5%, dhat blocks -17% to -26%, peak -14% to -24% (short_txt and the 11-page sets) | the `len_*` unit cases of `src/baseline/tests.rs` and the corpus cross-check against `html2txt_tree` | 19, `7bf5ef0` |
| `readability_lxml/measure.rs`: `Measures`, `Below` and the sibling memo, a read-only twin of the subtree walks of `summary`; jusText's shared inline state is the same kind of structure (`justext_lite.rs`) | slow mode measures each subtree once: nested candidates are linear, and so is the sibling lookup over a run of empty siblings (the conditional clean marks its drops in `Measures` and removes them afterwards in document order, so each tail is copied once) | test profile: `summary` of the nested-links guard page 50 s to 6 ms, the empty-sibling page 49 s to 0.2 s; 1,047-page slow TXT: median time -2.5%, Ir -1.6% on the callgrind sample, allocations +11.5%, summed peak +7.3%; fast mode heap unchanged | `measure_matches_text_content_after_every_mutation` and `_on_the_corpus`, `slow_mode_nested_links_are_linear`, `slow_mode_empty_sibling_runs_are_linear`, `marked_blocks_measure_and_remove_like_dropped_ones`, `slow_mode_dropped_block_tails_are_linear` (`tests/resource_guards.rs`) | 11 |
| `main_extractor.rs`: `is_text_element` | tests the text pieces and stops at the first that counts, no joined string | `is_text_element` Ir on the synthetic pages 11,976M to 77M (-99.4%), synthetic whole Ir -2.78%, allocations over 1,047 pages: extract -0.15%, rich_md -0.28%, rich_html -0.27% (the three F-106 sites together) | `is_text_element_needs_a_char_beyond_space_and_joiner`; measure set: `scripts/measure.sh --callgrind` | 20 |
| `main_extractor.rs`: `handle_lists`, `process_nested_elements` and their `#[inline(never)]` helpers | a list step keeps a small stack frame | 2,320 to 1,072 bytes per list step (dev build); a 256-step chain overflows at 579 KiB before, 260 KiB after | the `stack_tests` of `scripts/test.sh` (`list_chain_fits_512k_stack` and its siblings) | 18, `75b9b2d` |
| `html_processing.rs`: `char_len` | counts characters without building the text | TXT peak -0.19%, allocations -0.21% over 1,044 pages | `char_len_matches_text_content` and `tests/resource_guards.rs` | 13, `44239cf` |
| `html_processing.rs`: `link_density_test`, `link_density_test_tables`, `delete_by_link_density` | count trimmed text by walking the pieces; `collect_link_info` counts each link once per pass over an unchanged tree | extract allocations -1.30%; once per pass: -4.15% (slow TXT -2.26%, rich -1.0%), and 120 nested links around 600 KB 18.3 s to 0.48 s in fast mode, 9.3 s to 0.25 s in slow (release, Windows) | `trimmed_len_matches_trim`, `collect_link_info_counts_as_trimmed_texts_do` and `tests/resource_guards.rs` | 8, `11250ae`; 11, `e206b2c` |
| `html_processing/cleaning.rs`: `handle_forms` | count the text by walking the pieces with `char_len`, as upstream counts the untrimmed text | extract allocations -1.30% | `char_len_matches_text_content` | 8, `11250ae` |
| `html_processing/cleaning.rs`: `tree_cleaning_with` | one `strip_elements` pass over the whole cleaning list, no presence walk | an early-exit presence walk before the pass costs more: Ir +0.01% txt and +0.03% synthetic whole_ir, same heap; the pass alone against 21d: extract alloc count -0.24%, peak -0.13%, Ir outside parse -0.14% txt and +0.37% synthetic | `cleaning_removes_every_match_like_strip_elements`, `test_tree_cleaning_same_tag_after_nested`, `strip_elements_checks_the_call`; measure set: `scripts/measure.sh --docker` digests | 21e, `5b4accf` |
| `html_processing/cleaning.rs`: `tree_cleaning_with` undo copy | the tree is copied only when a counted `p` (outside `noscript` and `fencedframe`) exists and none survives the cleaning list, found by one early-exit walk before the strip; the word count walks text pieces and stops at 50, no joined string | over the 1,044 digest-equal pages: extract alloc count +0.10%, peak +0.23%; rich_md +0.05% and +0.15%; rich_html +0.05% and +0.15%; load 0.00%; whole Ir +0.07% txt and +0.06% synthetic, parse Ir -0.04% and -0.03% | `test_tree_cleaning_recall_keeps_paragraphs`, `test_tree_cleaning_undo_without_tables`, `undo_word_count_boundary`; measure set: `--compare-full --matching-digests`, `--callgrind` | 21e, `f7aa75d` |
| `main_extractor.rs`: `append_block` | moves the parent text or last tail instead of cloning | rich_md and rich_html allocations -60 each | measure set: `scripts/measure.sh --docker` heap (`rich_md` and `rich_html` alloc_count) and digests | 16, `1500002` |
| `utils/text.rs`: `trim` | borrows trimmed text (`Cow`), builds the result in one string | allocations extract -2.87% (Phase 8), then -0.85% (Phase 16), rich_md -0.42%, tei -1.10% | `trim_borrows_clean_input`, `trim_collapses_every_whitespace_run` | 16, `db7336f`; 8, `e3fbfbd` |
| `htmldate/extractors.rs`: `idiosyncrasies_search`, `date_cores` | no rescan after the 1,000-core cap is exhausted; the date cores come from a separator scan, not a regex | `inline_script_20m_meta` whole Ir 4,283,693,412 to 3,526,510,878 (-17.7%, the cap), then 3,262,697,566 to 2,512,636,436 (-23.0%, the scan) | `date_cores_match_the_core_pattern`; measure set: `scripts/measure.sh --callgrind --only synthetic:inline_script_20m_meta` | 16, `925cafd`; 24, `a488659` |
| `htmldate/core/search.rs`: `examine_text_pieces` | reads the first 52 code points of a candidate's text | `examine_elements` 9,409,575,910 to 2,502,117 Ir on `date_candidates` | `examine_text_pieces_reads_no_more_pieces_than_the_segment_needs` | 16, `f587ca3` |
| `dom/walk.rs`: `Tree::copy`, `copy_into` | `reserve`, not `reserve_exact`, for the copy | `reserve_exact` raises the sample TXT peak +8.6% (3,600,139 to 3,911,369 bytes) | `scripts/measure.sh --callgrind` (arc `copy_grow_calls` of `tools/parity/parity/measure_ir.py`); measure set: peak of `scripts/measure.sh --docker --only '@sample'` | 16 |
| `dom/serialize.rs`: `uri_escape` | `format!` per escaped byte, not a hex push | a hex push raised `push_html_attribute` Ir: rich_md 314,105 to 314,356, rich_html 313,005 to 314,092, meta_txt 313,126 to 314,195 | `uri_escape_matches_percent_encoding`; measure set: `scripts/measure.sh --callgrind` | 16, `4a67c52` |
| `dom/mod.rs`: `Node` layout | `NonZeroU32` ids, boxed attributes, `LeanString` text and attribute values | `Node` 120 to 96 bytes; peak -16.5% to -20.1%, allocations -5.9% to -23.8%, whole Ir -1.3% to -3.9% (cumulative, from the Phase 17 row). `LeanString` on top: `Node` 80 bytes; peak -9.8% to -17.7%, allocations -15.9% to -26.9%, corpus whole Ir -0.8% to -1.6% | `size_of::<Node>()` test in `src/dom/tests/nodes.rs`; measure set: `--compare-full`, `--callgrind` | 17, `f5de5da`, `7cab22f`, `58265e9` |
| `dom/parse/reader.rs`: `take_reference_run` | a run of two or more of `&lt;`, `&gt;`, `&amp;` and `&quot;` in text reaches the tokenizer as one decoded chunk; a run that follows another reference directly stays on the tokenizer's own path | reparse of the 268 MB article of `bytepath_lt_run_cap` 4.1 s to 0.2 s; slow mode on that page 6.04 s to 1.80 s on Linux (4.03 to 1.22 times fast mode) and 6.38 s to 1.67 s on Windows; corpus `parse_ir` -0.08% to +0.27% by set | `decoded_reference_runs_match_the_plain_tokenizer`, `a_reference_run_past_the_budget_stays_decoded`; measure set: `--callgrind` | - |
| `dom/parse/emitter.rs`: `decode` | `rogue_unit::utf8::validate` before the lossy decode, whose chunk walk also runs on valid input | corpus parse Ir -0.8% to -2.2%, whole Ir -0.3% to -1.1% (text runs, attribute values and names); `rogue-unit` in place of `str::from_utf8`, here and in `utils.rs::decode_bytes`: corpus whole Ir -0.8% to -1.4%, synthetic set -0.6% | `decode_replaces_invalid_bytes`, `decode_equals_lossy`; measure set: `--callgrind` | - |
| `dom/mod.rs`: `Tree::add_text_owned` | parsed text moves into the tree | `data_table_20m` peak 2104.2 to 1871.6 MiB, `cell_budget` 505.1 to 405.3 MiB | `add_text_owned_moves_into_empty_target` | 8, `ae598a9` |
| `extraction.rs`: `prepare_tree` | the backup copy is made only where it is read | `large_page` peak 1394.6 to 849.0 MiB, `data_table_20m` 1871.6 to 959.3 MiB | `prepare_tree_copies_backup_only_when_asked` | 8, `0400519` |
| `api.rs`: `drop_script_text` | the parse drops unread script and style text | `inline_script_20m` peak 60.4 to 0.4 MiB, `inline_script_50m` 150.0 to 0.0 MiB | `build_drops_script_text`, `recall_revert_reruns_with_script_text` | 8, `5cdcc3e` |
| `xml/to_text.rs`: `list_marker` | running item count, no sibling recount | `ordered_list_200k` 100.8 s to 0.78 s | `ordered_list_numbering_is_linear` | 8, `a4364b7` |
| `xml.rs`: `merge_adjacent_hi` | one pass per run of adjacent `hi` | 400k elements 50.79 s to 23.9 ms (release) | `adjacent_hi_merge_is_linear` | 8, `0666a78` |
| `xml.rs`: `is_padding_cell`, `merge_with_parent` | one row read per pass, in-place append | 10,000 cells with text 288-507 ms to 0.35-0.53 ms | `is_padding_cell_wide_row`, `merge_with_parent_keeps_empty_tail_rule` | 8, `151bff3` |
| `xml/markdown.rs`: `escape_and_convert_math` | skips the scan on text without a math delimiter | `ordered_list_200k` 0.778 s to 0.724 s (near noise) | `escape_and_convert_math_borrows_math_free_text` | 8, `36ed344` |
| `pystr.rs`: `is_space`, `is_printable` | ASCII range match before the Python tables | extract time -5.44% (band 1.07%) | `ascii_fast_paths_match_tables` | 8, `19e6aee` |
| `pyhtml.rs`: `push_named` | tries at most `LEGACY_NAME_MAX_CHARS` prefix characters | extract time -1.47% (inside the band) | `legacy_name_bound_matches_the_table` | 8, `0f4b4a0` |
| `utils/text.rs`: `sanitize`, `line_processing` | one output string, entities replaced only on lines with `&` | extract allocations -0.84% | the sanitize oracle cases of `src/utils/tests/text.rs` | 8, `d3cd716` |
| `utils.rs`: `repair_faulty_html` | regex and doctype rebuild only when needed | load time -2.89% (band 1.10%) | `has_invalid_xml_char_matches_the_regex` | 8, `8753d2c` |
| `extraction.rs`: `determine_returnstring` | strips the output string in place | about two allocations per page | `returnstring_strips_both_ends` | 8, `0e90e4d` |

### Not pursued

Costs left as they are by decision: they are not open items. Reopen one only when a
consumer reports it on real pages. Costs that are still open, at any priority, are rows of `phase-plan.md`.

- The quadratic containment test of the author list (`AuthorList`, `src/json_metadata/author.rs`): each added
  name is tested against every kept name in both directions. A substring index that makes it O(n^1.5) or O(n log^2 n) is 300 to
  400+ lines for a shape only crafted input reaches, and `add` is cancellable. Release build, metadata on:
  `authors_meta_500`, `1k`, `2k` 4.0, 11.6, 36.5 ms; `authors_scripts_500`, `1k`, `2k` 5.1, 16.2, 50.5 ms;
  `authors_one_call_10k`, `20k`, `40k` 695.8, 2,326.2, 10,277.3 ms. Extrapolated, not measured, at 4 times per
  doubling: 500,000 names in one string take about 1,600 s, and 500,000 meta tags about 2,300 s.
- The per-image `urljoin` of `handle_image`: 0.0030% of the whole Ir of the `links_html` set.
- A `urlsplit` that borrows its parts: it reaches into the `courlan` cleaning code to save allocations only.
- The memory of `normalize_nfc`: a string with one character that is not stable reserves two `Vec<char>`,
  about 8 times the string's bytes held at once during the call. Its share of a page's peak is not measured.
- An arena reserve sized from the input length, to drop the growth copies of the node vector. Three shapes were
  measured and none landed: a ratio of input bytes per element (`whole_ir` +0.21% to +0.78% per set), the same
  with a second reserve (load peak +7.89%), and a count of `<` (load peak -4.58%, but extract peak +4.88% and
  `parse_ir` +7.6% to +7.8% on `group:short_txt`). Passing a length to the parse entry can move the inlining of
  `CharValidator` (`parity-harness.md`), and dhat counts a growing realloc by its size difference, so a load
  peak needs a counting allocator that holds both arenas as live.
- `CharValidator::validate_byte` of `html5gum` is not inlined under `codegen-units = 1` without LTO, which
  leaves parse Ir 16% above the default release profile; fat LTO does not have the gap. A host that sets one
  codegen unit also sets LTO, as `html5gum` expects (https://github.com/untitaker/html5gum/issues/163).
- The metadata cost on a page that is mostly inline script: about twice the whole Ir of a metadata-off call
  (`inline_script_20m_meta` 2,512,636,436 against 1,227,648,691), linear in the script size. What remains is
  the regex passes of `search_page` and the `TIMESTAMP_PATTERN` scan; a gate per pattern needs its own proof
  that no match is lost.

### Threads

The library starts no thread except in `Extractor::extract_batch`. Its workers are scoped: each takes
items from the batch's iterator, and the call joins all of them before it returns (`docs/batch.md`).
Every other entry point runs on the caller's thread.

Thread scaling is measured through `extract_batch` on the Windows 11 host (20 logical threads, `scripts/measure.sh
--threads-native`): eight threads give 4.4 to 4.5 times the pages per second of one thread (two runs, after an untimed
one-thread warm-up pass). The count is not gated, because host noise is too large (`parity-harness.md`).

### Measurement

- Output digests: each row of the time file carries a Blake2b digest of its output, for TXT, rich
  Markdown, rich HTML and each synthetic page. A change keeps them equal on the corpus (1,047 pages) and
  the synthetic pages (36), checked by `parity.measure --check-digests` (`parity-harness.md`).
- Summed medians: time is the summed 5-run median per option set. Two full runs of one commit on the
  Windows host differed by about 2.5% in summed time, and one run was faster in every option set. The
  summed allocation counts and peaks moved by under 0.02%. A change inside that noise is not a measured win.
- Instruction counts: callgrind (`scripts/measure.sh --callgrind`) gives each page's whole and parse Ir, the measure
  of a CPU-only change. The caveats for comparing two commits are in `parity-harness.md`.
- Allocation shares: dhat profiles (`scripts/measure.sh --dhat --only X`, or the `.ps1` twin) give each site's share of
  the option set's allocation blocks and the largest share of the bytes live at one page's peak.
- Line numbers in dhat need line tables. The Docker release build has none, so a site's file and line
  come from a native build with `CARGO_PROFILE_RELEASE_DEBUG=line-tables-only`. Its totals match the
  Docker build within 0.3% in bytes.
- The Windows host has no sampling profiler, so per-site time shares are not measured. Time is judged on
  the summed medians only.
- The reference for time and heap is the Docker run (`scripts/measure.sh --docker`).
- A site's share of one page's dhat peak does not carry to the summed measured peak: a site at 9.9% of one
  page's TXT peak moved the summed TXT peak by 0.19% when removed.

### Findings

The measured costs of the tree and the parser after the DOM memory layout of Phase 17. The open row that starts
from them is F-25 in `docs/phase-plan.md`. Every figure was measured at `58265e9`, except the
`reserve_exact` experiment, which names its own commit, and the `a69e570` column of the change table, the last
commit before the layout changed. `parity-harness.md` (Test and measurement) gives the command that regenerates each.

Instruction counts (`scripts/measure.sh --callgrind`), summed over the pages of each set. `parse` is
`build_document`, a lower bound (decode excluded). The corpus sets run the 5 sample pages, 3 non-Latin pages and
3 short-TXT pages (`tei`: the sample only); `synthetic` runs 37 pages.

| set | pages | whole Ir | parse Ir | parse share of whole |
| --- | ---: | ---: | ---: | ---: |
| txt | 11 | 662,359,199 | 430,473,077 | 65% |
| rich_md | 11 | 939,195,913 | 449,130,596 | 48% |
| rich_html | 11 | 821,035,572 | 449,671,444 | 55% |
| meta_txt | 11 | 777,452,796 | 449,340,491 | 58% |
| links_html | 11 | 814,899,689 | 449,596,076 | 55% |
| tei | 5 | 423,584,153 | 254,051,997 | 60% |
| synthetic | 37 | 436,910,769,818 | 116,605,247,911 | 27% |

Peak and allocations (`scripts/measure.sh --docker --optin`), summed over the 1,044 corpus pages; the peak is the
sum of the per-page peaks. `load` is decode plus parse. The synthetic row has 34 pages (the two ordered-list pages
are skipped), and its largest single peak is 844,221,256 bytes (`data_table_20m`). The meta_txt and tei peaks are
equal on every page but one (819,475,728 and 819,483,587 bytes in total); the cause is not investigated.

| option set | peak bytes | allocations | allocated bytes |
| --- | ---: | ---: | ---: |
| extract (TXT) | 652,097,822 | 8,688,283 | 1,417,806,628 |
| rich_md | 828,486,784 | 12,412,536 | 2,047,388,962 |
| rich_html | 820,941,625 | 11,946,237 | 1,968,303,895 |
| meta_txt | 819,475,728 | 10,349,831 | 1,941,751,055 |
| links_html | 820,927,979 | 11,673,610 | 1,961,021,638 |
| tei | 819,483,587 | 10,589,607 | 1,954,796,814 |
| xml | 652,086,990 | 8,887,465 | 1,473,115,687 |
| load | 358,972,211 | 5,285,469 | 691,530,037 |
| synthetic (extract) | 7,800,580,757 | 24,039,836 | 30,592,772,100 |

The change of the layout, `a69e570` to `58265e9`: `Node` 120 to 96 bytes, then the text and tail of a node
as small strings. The heap gate is `--compare-full` and `--compare-optin` (1% tolerance); output digests are equal on
all 7,344 (1,044 pages, 36 synthetic pages and 1,044 opt-in pages). The Ir columns are `measure_ir --compare`; the
`xml` set and `load` have no Ir row.

| set | peak | allocations | whole Ir | parse Ir |
| --- | ---: | ---: | ---: | ---: |
| extract (TXT) / txt | -19.68% | -21.81% | -3.94% | -2.37% |
| rich_md | -16.88% | -20.50% | -3.20% | -3.33% |
| rich_html | -16.75% | -20.67% | -3.62% | -3.28% |
| meta_txt | -16.49% | -23.78% | -3.29% | -3.36% |
| links_html | -16.75% | -21.06% | -3.61% | -3.32% |
| tei | -16.48% | -23.40% | -2.54% | -4.22% |
| xml | -19.68% | -21.43% | n/a | n/a |
| load | -20.13% | -5.90% | n/a | n/a |
| synthetic | -9.30% | -38.00% | -1.32% | -21.92% |

- Node size: `size_of::<Node>()` is 80 bytes. Node ids and links are `NonZeroU32` (`Option<NodeId>` is 4 bytes),
  `attrs` is a boxed slice of 24-byte entries and `text` and `tail` are `Option<LeanString>`.
- DOM string storage: a text, tail or attribute value of at most 16 bytes lives in its field. Over the 1,047 pages
  741,398 of the 1,028,036 texts and tails are inline (72.1%), 3,825,295 of their 80,062,234 bytes (4.8%); `--arena`
  reports these for the current layout. The emitter hands a text run to the tree builder as a `LeanString`, so a short
  run allocates nothing and a longer one keeps its one buffer. A target that already has text appends, amortized. A
  longer string is shared with a copy of its node, and the first write to either side copies it.
- Nodes per input byte (`Tree::len` after `load_html`, over the 1,044 pages): median 0.0076, maximum 0.056.
- Parse reallocations per page: median 9, maximum 13. They are derived from `Tree::len`, not counted: a parse only
  pushes, the arena starts at capacity 1 and `Vec::push` doubles it, never below 4, so the length fixes the count.
  Another std growth policy changes it.
- Copy reallocations (`copy_grow_calls`, the reallocations `Tree::copy` and `Tree::copy_into` cause): 149 over
  the first five pages of each of the six corpus sets (txt 21, rich_md 24, rich_html 26, meta_txt 26, links_html 26,
  tei 26), 3 to 12 per sample page; 293 over all pages of the six sets.
- `reserve` against `reserve_exact` in `Tree::copy` and `Tree::copy_into` (the experiment in `parity-harness.md`), on
  the five pages of the sample: the summed TXT peak rises from 3,600,139 to 3,911,369 bytes (+8.6%), its allocation
  count from 46,149 to 46,154 (+0.011%), the rich_md peak by 3.1% and the rich_html peak by 3.2%, and
  `copy_grow_calls` from 149 to 157. Peak and `copy_grow_calls` are the evidence.
- The Ir the experiment measured is not evidence about `reserve_exact`. At `925cafd`, `reserve_exact` lowers `whole_ir`
  summed over the first five pages of the six corpus sets from 2,787,488,849 to 2,658,124,713 (-4.64%; the unpatched
  binary measures 2,787,430,366 and 2,787,488,849 in two runs, a 0.002% spread). The whole drop is in `parse_ir` of
  the three large pages, in the self cost of html5gum's `RawText::run`, not in allocator functions: a parse never
  calls the two patched functions, so this is a code-generation shift of the build, not a copy-growth effect. At
  `1500002` the same patch measured +0.12% (2,798,520,696 to 2,801,817,078).

Three figures of the change table passed the gates by ruling, not by the gate's own rule. Each is a fact about the layout
as shipped, with its figure at `58265e9` against `a69e570` in the table above.

- Allocation count above the previous commit at the boxed slice: `Builder::attributes()` converted the per-tag `Vec`
  with `into_boxed_slice`, one shrink reallocation for each tag whose `Vec` had spare capacity. Right after the boxed
  slice the count was 4.9% to 11.9% above the commit before (parse only +11.86%), against the 1% tolerance, and a box
  built in the emitter instead cost `parse_ir` +2.2% to +2.9% on every real set. The emitter now collects each tag's
  `Vec` at its exact size from a reused buffer, so `into_boxed_slice` reallocates nothing.
- Synthetic `whole_ir` at the boxed slice: +0.44% against the commit before, band 0.0241%, from tree-walk inlining that
  the commit did not touch plus `into_boxed_slice` and drop glue. The final synthetic `whole_ir` is 1.32% below `a69e570`.
- `parse_ir` above its band at the small strings: txt +0.56%, tei +0.05% and synthetic +0.22% against the commit before, all
  from one source line of html5gum, `char_validator.rs:80` (+6.65M Ir, code the commit does not change; the same over
  two rebuilds that change nothing). `CharValidator`'s inlining moves with edits that never touch it
  (`parity-harness.md`, Comparing Ir across commits). The final `parse_ir` is 2.37% (txt), 4.22% (tei) and 21.92%
  (synthetic) below `a69e570`.

Allocation shares over the five sample profiles (exotic_tags, financescout24, gothamist, edition.cnn.com-royal,
nymag.com.polarization), summed per run. `blocks` is the share of the run's allocation blocks, `peak` the share of
the bytes live at the profiles' peaks. The copy rows exclude the copy's arena node storage, which dhat charges to
`Tree::new` (the arena row). The text insert row is the `Builder::add_text` frame only: it fell from 16,525 blocks at `a69e570` to 12
over the four runs. Before the small-string layout `add_text(&str)` called `to_owned()` on every text run, and that copy
was the allocation the frame counted. Now the emitter decodes each run into a small string that
`Builder::characters` moves through `add_text` into `Tree::add_text_owned`: a short run allocates nothing,
so the frame held only the 12 blocks of the four sample runs when these figures were taken. The blank-prefixed
runs of `html` and `head` are still copied in `Builder::characters` (`src/dom/parse/builder.rs`), a frame the harness does
not count, so the row is not the number of text allocations at parse.

| run | text insert blocks | copy blocks | arena blocks | copy peak | text insert peak | arena peak |
| --- | --- | --- | --- | --- | --- | --- |
| extract (TXT) | 0.01% (3) | 18% (7,224) | 0.21% (84) | 15% | 0.00% | 49% |
| rich-md | 0.01% (3) | 16% (8,523) | 0.17% (93) | 40% | 0.00% | 14% |
| rich-html | 0.01% (3) | 15% (7,840) | 0.18% (93) | 40% | 0.00% | 14% |
| load | 0.01% (3) | 0 | 0.18% (52) | 0 | 0.00% | 8.0% |

- DOM copy: `detached_copy` in `src/dom/walk.rs` copies the name, the attributes, the text and the tail of each node
  in `Tree::copy`. It holds 19%, 18% and 18% of the blocks of the TXT, rich-md and rich-html runs (26,074 blocks over
  the four runs), where the copy column above is `Tree::copy` as a whole. These figures predate string sharing: a copy now shares a long
  text instead of cloning it.
- Tree arena: the node vector of `Tree` (`src/dom/mod.rs`) holds 49% of the TXT peak and 14% of each rich peak over the
  five profiles. The arena never frees until the tree is dropped.

Per-page shares of one profile, as percent of peak bytes and of blocks (`peak / blocks`: the keys `peak_share` and
`blocks_share` in the output of `parity.dhat_shares`). They do not carry to the summed peak (Measurement). exotic_tags has copy
blocks (25 in `tree_copy` in the extract run, 7% of the profile's blocks) and no copy bytes at its peak (0%); the cause is not
investigated.

| run, frame | exotic_tags | financescout24 | gothamist | cnn royal | nymag |
| --- | --- | --- | --- | --- | --- |
| extract, `tree_copy` | 0 / 7 | 11 / 21 | 15 / 18 | 17 / 14 | 16 / 21 |
| extract, `detached_copy` | 0 / 5 | 15 / 23 | 16 / 18 | 18 / 15 | 19 / 21 |
| rich-md, `tree_copy` | 0 / 7 | 13 / 16 | 45 / 15 | 41 / 14 | 41 / 18 |
| rich-md, `detached_copy` | 0 / 5 | 17 / 24 | 45 / 14 | 42 / 14 | 42 / 19 |
| rich-html, `tree_copy` | 0 / 6 | 12 / 15 | 45 / 14 | 41 / 14 | 41 / 18 |
| rich-html, `detached_copy` | 0 / 5 | 16 / 25 | 45 / 14 | 42 / 14 | 42 / 19 |

Text and tail clones in the ported extraction code: 21 sites. Three are moves, because no reader follows:
`tei_handle_complex_head` (`src/xml/tei.rs`), `delete_element` (`src/xml.rs`) and `lift_graphic`
(`src/html_processing/convert.rs`). The other 18 stay clones: 16 because a reader follows the clone,
`handle_textnode` because a move of it cost more instructions, and the comment tail of
`src/main_extractor/content.rs` because no proof shows that nothing reads the source again
(`src/main_extractor.rs` unless named):

| clone | the reader after it |
| --- | --- |
| `handle_textnode` tail in the trim, `src/html_processing.rs` | no reader: the value goes back to the same field, and a move raised the `handle_textnode` instruction count by 62M over the sample |
| `define_newelem` text and tail | the source element stays in the tree: its children are copied recursively, callers rename it `done`, and ancestors read its text |
| `process_nested_elements_at` child text | `child` stays in the tree, renamed `done`, and the text of its ancestors reads it |
| `append_block` source tail | the source stays in the tree; the main loop reads the tail of a visited `REBUILT_BLOCKS` element (`content.rs`), and the source may be `processed` itself |
| `start_list` list text | the list element stays in the tree, read by its ancestors |
| `carry_item_tail` item tail | the item is live, renamed `done`, and stays in the tree |
| `handle_paragraphs_at` text and tail | `processed_child` is `child` handled in place, and stays in the tree |
| `handle_image` tail | the image element stays in the tree, read by its ancestors and the main loop |
| `handle_textelem` `lb` tail | `this_element` is the `lb` itself, and stays in the tree |
| `content.rs`, `subtree` text | `subtree` stays in the tree and is walked after |
| `content.rs`, `elem` tail | `handle_textelem` reads `elem.tail` right after (the `lb` branch) and may rename the element, so the value is held before it |
| `content.rs`, comment paragraph tail | the source element stays in the comments section for the rest of the walk |
| `fill_cell` text and tail, leaf cell and cell with children (`src/main_extractor/tables.rs`, four clones) | the source cell stays in the tree, renamed `done` when it has children |

Two more text copies are `String` copies, not counted above: `collect_inline_text` and `replace_text` in `src/xml.rs` copy
`element.text` into the `String` they build on, and the source element stays in the tree.

Arena compaction is tracked as F-25 in `docs/phase-plan.md` and is not implemented. The arena reserve from the
input length is not pursued (Not pursued).
