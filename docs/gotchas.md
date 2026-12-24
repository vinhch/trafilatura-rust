# Gotchas

Traps found reading upstream; each one silently changes output. Read it before porting any upstream
function.

## lxml tree, text and tail

- lxml text and tail. Text after an element's closing tag belongs to that element (`.tail`), not to
  the parent. `main_extractor.py`, `xml.py` and `htmlprocessing.py` use `.tail` throughout. The Rust
  tree models text and tail directly (`dom::Node`); emulating them through text nodes needs care at
  every move, strip and delete. The tail travels with its node on `append`, `insert`, `addnext` and
  `addprevious`, and `copy.deepcopy` copies it (`Tree::copy`). `clear()` drops the element's text,
  tail and attributes.
- Deleting keeps or drops the tail. Upstream's `delete_element(element, keep_tail=...)` (`xml.py`)
  decides per call site, `lxml.etree.strip_tags` merges children's text into the parent, and a plain
  `parent.remove(child)` takes the tail out of the parent's content (it stays on the removed node).
  `lxml.etree.strip_elements(tree, tags, with_tail=True)` drops the tail with the subtree; with
  `with_tail=False` it joins the previous sibling's tail or the parent's text. Port the exact
  operation each call site uses.
- A live `iter` skips after a deleted subtree. lxml's `tree.iter(...)` computes the next node before
  it yields the current one, so `for e in tree.iter(x): delete_element(e)` continues at a successor
  that may lie inside the removed subtree, and the walk ends at that subtree's root: later matches
  are never visited. `Tree::iter` is the collected form (`list(tree.iter())`, an XPath result);
  `LiveIter` is the live one. Each call site ports the form upstream wrote.
- A live `iter` ends when its precomputed successor is stripped. lxml fixes the next match before the
  loop body runs; when the body then strips that node (`strip_tags` unlinks it and moves its children
  out), the walk continues from a childless, parentless node and stops. `handle_paragraphs` hits it
  (`<p>A <hi>b<lb/>c</hi> e <hi>f</hi> g</p>` gives `<p>A <hi>b c</hi> e </p>`), and so does
  `handle_lists` through `process_nested_elements`. Both are upstream bugs, ported as they are:
  `LiveIter` fixes its next match the same way, and `Tree::strip_tags` leaves the stripped node
  detached with no children, text or tail.
- `element.find("x")` is a child search, `element.find(".//x")` a descendant search. `Tree::find`
  is the descendant form; `is_code_block_element` (`find("code")`) and `test_htmlprocessing`
  (`find("hi")`) need `tree.children(x).find(..)`.
- `//` reads the whole document. `subtree.xpath("//p//text()")` is absolute: from a subtree it reads
  every `p` of the document the subtree was found in, and a subtree that pruning detached still
  reads the original document (libxml2 evaluates `/` against it). `extract_body` takes the root of
  the tree it received for this, never `root_of(subtree)`; the text nodes under nested `p` count
  once.
- `itertext` yields `''` for an empty text node (`e[0].tail = ""` gives `['', '', '']`), and
  `" ".join` counts it: the comments text of `<div id='comments'><p>One comment here</p><br>Second
  line<p>third</p></div>` has two spaces before `third`, because `handle_textnode` leaves the former
  `lb` with tail `""`. `Tree::itertext` drops empty pieces; every `" ".join(... .itertext())` uses
  `Tree::itertext_lxml`. The joined strings feed the length gates of `extract_content` and
  `core.py`, so a dropped space can flip a branch.
- lxml keeps `""` apart from `None`. `elem.text, elem.tail = elem.tail, ""` leaves the tail an empty
  string, and `handle_textnode` guards its trim with `if elem.tail:` so it stays one. The tree keeps
  `Some("")` apart from `None` for that reason; a tree dump omits both, so only an assertion on the
  field shows the difference (`test_htmlprocessing`).
- Truthiness. `if text:` is false for both `None` and `""`; `if element:` on an lxml element is
  false when it has no children, even when it has text. Port the test upstream wrote, not the one it
  reads like.

## Parsing, namespaces and selectors

- SVG and MathML elements are plain HTML elements on the libxml2 tree, with no namespace, so `.//*` includes
  them and a name test such as `tags == {"lb"}` sees their names. `strip_tags` and
  `SubElement(orig, processed.tag)` treat them like any other tag. The port strips every descendant whose tag is
  outside `potential_tags` and `done`, and builds copies with `new_element_like`. The port's tree has no
  namespace at all: every element is one of these plain elements.
- The parser is libxml2's. Upstream parses with `lxml.html.HTMLParser` (libxml2), configured in `utils.py`
  (`get_html_parser()`: comments and processing instructions removed). The crate tokenizes with html5gum and applies
  libxml2 2.14.6's rules (`dom/parse/`): no implied `tbody`, no adoption agency, misnested and stray tags handled
  as libxml2 handles them. Its tree matches lxml 6.1.3's on every valid-UTF-8 page of the pinned corpus
  (`docs/parity-harness.md`).
  lxml wheels bundle libxml2, and the Windows wheels bundle an older one than the Linux and macOS wheels, so
  upstream itself differs by platform: fixtures come from Linux. The generated headers name the libxml2 version
  each run used. Upstream may switch parsers (checked in `upstream-sync.md`, step 2).
- The token loop stops at the first limit: the emitter queues one `Token::Abort` and nothing after it
  (`dom/parse/emitter.rs`), and the builder stops at the depth cut (D-5), keeping the partial tree. A run of text,
  comment or attribute value has no cancellation check inside it (`docs/architecture.md`, Runtime contract).
- Raw text switches by tag name, after a start tag that is not self-closed: `title` and `textarea` read as
  RCDATA, `style`, `iframe`, `noembed`, `noframes` and `xmp` as RAWTEXT, `script` as script data and `plaintext`
  as PLAINTEXT. `noscript` is ordinary markup. The names come from the generated `dataMode` column
  (`dom/parse/tables.rs`).
- `/>` ends the open element whatever it is, not only a void one: `<div class="x"/>text` gives an empty `div`.
  After a discarded misplaced tag, the element it closes is the one already open.
- A misplaced `html`, `head` or `body` start tag is discarded, and its attributes are not merged into the open
  element. Its end tag only ends the discard; an end tag whose element is not open is dropped.
- A valueless attribute takes its own name as value when libxml2's `htmlBooleanAttrs` lists it (`<script defer>`
  reads `defer="defer"`), and the empty string otherwise. The HTML method writes a valueless attribute bare, and
  `a=""` keeps its quotes.
- Void elements are the 13 whose `empty` column is set in libxml2's `html40ElementTable` (`dom/parse/tables.rs`).
  `source`, `track`, `embed` and `wbr` are not void in libxml2 2.14.6; 2.15 makes `source` and `track` void (`upstream-sync.md`, step 2).
- Decode strictly, with CPython's codecs. Upstream tries each guessed codec on the whole input and falls
  back to UTF-8 with replacement only when all fail, so a guess that decodes the first 5000 bytes but not
  a later one moves on to the next guess (`charset_norm::codecs::decode` with `Errors::Strict`). A codec
  that sniffs a BOM or replaces silently skips that fallback, and WHATWG tables differ from CPython's for
  undefined bytes. Feed the detector the sample upstream uses (whole input under 10000 bytes, else the
  first and last 5000, then the whole input when those give no match).
- XPath semantics. `contains(@class, "x")` is a substring test, not a class-token test; results come
  in document order. Port each predicate exactly, including the substrings that look like accidents.
  `translate(s, from, to)` maps only the listed characters, so it is not a lowercase:
  `contains(translate(@id,'CM','cm'), 'main-content')` matches `Main-Content` but not `MAIN-CONTENT`.
  Port each call as its own character map.
- Names and namespaces. On the libxml2 tree SVG and MathML elements have no namespace, so a plain tag name in
  XPath matches them too.
- MathML and SVG are cleaned. On the libxml2 tree `math` and `svg` are plain HTML elements, so `recover_math`
  and the `MANUALLY_CLEANED` loop see them, and `math` is recovered to its LaTeX as upstream's tree does. The port
  reads a tag by name (`tree.tag(id) == ".."`), so a comparison with `elem.tag == "graphic"` or
  `elem.tag in (...)` works for them too: `handle_textnode` and `process_node` keep such elements.
- XPath position and union. `.//x[1]` selects every `x` that is the first `x` child of its parent;
  `(.//x)[1]` selects the first `x` in the document. A union in string context (`re:test(@id|@class,
  ...)`) reads only the first node in document order, which for two attributes is the one written
  first in the source.
- lxml checks a new tag against the document of its parent. An HTML parser keeps `o:p`, and
  `SubElement` under an HTML parent accepts it, but `Element(tag)` and `SubElement` under a
  parser-less parent refuse a name that is not an XML Name or holds a colon (`ValueError`).
  `define_newelem` builds under such a parent, so a prefixed tag that reached the fallback branch of
  `process_nested_elements` would make `bare_extraction` return `None`; `tree_cleaning` strips every
  tag with a colon first, so a Word `<o:p>` never gets there. `Tree::try_new_element_like` carries
  the rule; the constant-tag sites keep `new_element_like`.

## Python regex and string semantics

- Python `re` is not Rust `regex`. Rust `regex` has no lookaround and no backreferences, which
  upstream uses (`xml.py` Markdown escaping uses `(?<!...)`, `(?!...)` and `\2`). Rewrite those as
  explicit code, and test them against upstream's regex on the same inputs. The selectors use regex
  too: EXSLT `re:test(...)` in `xpaths.py` and `settings.py` runs Python `re`, including the
  lookahead in `[Cc]omment(?!ary)` that keeps "commentary" sections out of the comment selector.
  `re:test(s, p)` is `re.search`, not a full match, and its `'i'` flag is `re.IGNORECASE`.
- Filtering the matches of a lookbehind-free pattern afterwards is not the same: on `"x\[a \[b\]"`
  Python skips the first `\[` (preceded by `x`) and matches `\[b\]`, where a plain match takes
  `\[a \[b\]`, drops it and resumes after it.
- Python `re` anchors differ from Rust `regex`. `$` also matches before a final `\n`; Rust needs
  `\n?\z` for that. In the block-start patterns of `xml.py` it decides output: `"#\n"` gives
  `"\#\n"` and `"1.\n"` gives `"1\.\n"`, while `"#\nx"` is unchanged. `re.match` anchors at the
  start only, so a pattern used with it starts with
  `\A`; `re.search` does not. `{,n}` is written `{0,n}`.
- `\w`, `\W`, `\b` and `\s` differ. Python `\w` is letters, all numerics (`No` such as U+00B2
  included) and `_`, without combining marks; Rust `\w` includes marks and connector punctuation but
  not `No`. `\W` and `\b` follow from `\w`; `\s` is Python's whitespace set (whitespace bullet below).
  Interpolate `pystr::PY_SPACE_CLASS` and `pystr::PY_WORD_CLASS` into the pattern where upstream
  writes `\s` or `\w` (`IMAGE_EXTENSION` and `RE_FILTER` in `utils/text.rs`).
- `\d` is any `Nd` digit in Python: the ordered-list block-start pattern of `xml.py` turns `"١. x"`
  into `"١\. x"`. The hand-written scanner reads digits with `pystr::decimal_value`, the oracle
  image's Unicode data, not the `regex` crate's.
- `re.IGNORECASE` folds U+0130 (capital I with dot) and U+0131 (dotless i) to `i`; Rust `(?i)` does
  not. A pattern that can meet them rewrites each `i` to a class of `i`, U+0130 and U+0131
  (`ignore_case_i` in `pystr.rs`, which also widens `ı` and `İ` as Python's `re.I` does for `i`); `COOKIE_CONSENT_RE`
  in `settings.rs` and `HTML_MARKUP` in `baseline.rs` do the same, so `<dİv>` and `<dıv>` count as markup as in Python.
  The other special folds (U+017F long s with `s`, U+212A Kelvin sign with `k`) agree in both engines and need no
  rewrite. `HTML_MARKUP` and `DISCUSSION_FORUM_POSTING_RE` (`extraction.rs`) also take the
  whitespace class from `PY_SPACE_CLASS`, so a `"@type"` key and its value separated by U+001C are a
  forum page.
- Rust `(?i)` folds case on character classes, Python `re.I` folds only literals and ranges. Inside a class,
  U+0345, U+A7CB and U+A7DC then match: in `LONG_TEXT_PATTERN` (`htmldate/extractors.rs`) they joined the
  month-word class, and a match that started on one of them made `regex_parse` loop forever. Scope
  `(?i:...)` to the literals and keep the class case-sensitive.
- Whitespace and line splitting differ. Python `str.split()`, `str.strip()`, `str.isspace()` and the
  `re` class `\s` treat `\x1c`-`\x1f` as whitespace; Rust's `char::is_whitespace` and `regex` `\s` do
  not. `str.splitlines()` splits on
  more than `\n`: `\r`, `\v`, `\f`, `\x1c`-`\x1e`, `\x85`, U+2028 and U+2029, with `\r\n` one break;
  Rust's `lines` splits on `\n` and `\r\n` only. Use `pystr::is_space`, `split_whitespace`, `strip`
  and `splitlines` wherever upstream calls the Python method.
- `str.isprintable` has no Rust equivalent. It is false for unassigned, control, format, surrogate,
  private-use and separator characters other than the ASCII space (so false for U+00A0). `pystr`
  searches a table from the interpreter the fixtures were made with, because a Unicode crate would
  follow a newer Unicode version and differ on newly assigned characters.
- `str.isalpha` is the categories `Lm`, `Lt`, `Lu`, `Ll` and `Lo`; Rust's `char::is_alphabetic` also
  takes `Nl` and the `Other_Alphabetic` marks. `_yaml_scalar` tests `value[0].isalpha()`, so a value
  starting with U+216B (`Nl`) or U+0345 (`Mn`) is quoted, while one starting with U+01C5 (`Lt`) stays
  plain. `pystr::is_alpha` searches a table generated like the printable one (`gen_printable.py alpha`).
- `str.lower` follows the Unicode version of the interpreter the fixtures were made with; Rust's
  `to_lowercase` follows a newer one and maps characters Python leaves alone (U+10D50 stays as it is
  in Python). `pystr::lower` searches a table generated like the printable one
  (`gen_printable.py lower`) and reproduces U+0130 and the final sigma.
- `str.title` maps a character after a non-cased one to its full title mapping (`ß` becomes `Ss`, U+01C6
  becomes U+01C5) and every other to its lowercase, final sigma included. `"Cased"` there counts the Cased
  characters that are also case-ignorable (U+0345), so `x` + U+0345 + `y` titles to `X` + U+0345 + `y` while
  the Cased class of `lower` skips U+0345. `str.isupper` is false for a titlecase letter (U+01C5) and true for `Ⅻ`; Rust's
  `is_uppercase` follows a newer Unicode version. `str.islower` of a string needs one lowercase character and no uppercase or titlecase one (`golem24` is
  true). `pystr::title`, `pystr::is_upper` and `pystr::is_lower_str` search tables
  generated by `gen_printable.py title`; Rust's `to_uppercase` and `is_uppercase` are never used.
- `s.encode().decode("unicode_escape")` reads the UTF-8 bytes as Latin-1 between escapes, so `é` followed
  by an escape comes out as `Ã©`, and it raises on a truncated `\x`, `\u` or `\U`, a code point past
  U+10FFFF and a trailing backslash; an unknown escape such as `\q` keeps its backslash. `\N{name}` and
  a surrogate escape differ here (D-20). `pystr::unicode_escape` ports it.
- `repr` of a list writes each string by `repr`: single quotes unless the string holds a `'` and no
  `"`, escapes for the quote, backslash, tab, newline, carriage return and every character that is not
  printable (`\x85` for U+0085, never the raw character). The metadata header of the text formats
  writes `categories` and `tags` this way, so a list is not a JSON array. `pystr::repr` ports it over
  `is_printable`.
- A character class upstream did not mean. `utils.py` `LINES_TRIMMING` is `(?<![p{P}>])\n`: Python
  `re` has no `\p{P}`, so the class is the literal characters `p`, `{`, `P`, `}`, `>`. Port the
  literal behavior and keep a comment saying so.
- Lengths are code points. Python `len(text)` and `text[:n]` count code points; Rust `str::len` counts
  bytes and byte slicing panics mid-character. Every size threshold (`MIN_EXTRACTED_SIZE` and the
  others) compares `chars().count()`. On an lxml element, `len(element)` is its child count, not a
  text length (`len(postbody)` in `core.py`).
- `str.isdecimal` is Unicode `Nd`, and `int` reads any `Nd` digit (`"٣"` is 3, `"１２"` is 12;
  `"²"` is not `Nd`), then raises `ValueError` past 4300 digits (`"0" * 4301`, `"٣" * 4301`). `_span`
  parses with both, so `rowspan="٣"` spans three rows and a 4301-digit span rejects the page
  (`Rejection::InvalidValue`). `pystr::is_decimal`, `decimal_value` and `MAX_STR_DIGITS` hold
  them. `colspan="0"` gives 0, so `range(colspan - 1)` is empty.
- Python `int(str)` strips ASCII `" \t\n\v\f\r"` and the non-ASCII `isspace` characters, but not
  `\x1c`-`\x1f` (`int("\x1c1\x1f")` raises, `int("\x851\u3000")` gives 1), so it is not `strip`.
  `convert_to_html` reads a heading level with it: `<details><summary rend="hx">` raises,
  `rend="h 2"` gives `<h2>` and `rend="h9"` gives `<h9>`. It also takes a sign and single `_`
  between digits (`int("1_" * 2500 + "1")` is accepted: only digits count toward the limit of the
  `str.isdecimal` bullet). `pystr::int_str` ports it.
- `str.isdigit` is wider than `isdecimal` and `int`: `"²"` and `"¹"` are digits for `isdigit` only (`int("²")`
  raises, `"²".isdecimal()` is false), while `int("٣")` is 3. A check that tests `isdigit` before `int` raises on a
  superscript. `pystr::is_digit` holds `isdigit`; `decimal_value` holds the digits `int` takes.
- `datetime.fromisoformat` (CPython 3.13's C parser, which the oracle runs) takes any one character as the date
  separator (`"2020-01-01X10:20"`, `"2020-01-01é10:20"`) and rejects a separator with no time after it (`"2020-01-01 "`,
  `"2020-01-011"`). Pure-Python `_pydatetime` accepts those two and parses the time part differently: for
  `time.fromisoformat`, C takes a fraction right after the hour (`"06.8"` is 06:00:00.8) and a second `:` before the
  fraction (`"10:20:30:5"`), where `_pydatetime` rejects both; C rejects `"10:20Z05"`, which `_pydatetime` accepts. The
  same holds for `datetime` after a `T`. Both parsers read ISO week dates (`"2020W011"`, `"2020-W53-1"`) and truncate a
  fraction past six digits.
  `DateTime::from_isoformat` ports the C parser; its table includes a seeded sample of strings. The venv runs 3.13.13
  and the fixture platform runs 3.13.16, and they differ on fraction-before-zone inputs (`"10:20:30.+05:00"`): probe
  with the pinned image, not the venv.

## json and unicodedata

- `json.loads` is not `serde_json`. Five differences change which JSON-LD scripts `baseline` reads:
  raw control characters inside strings pass with `strict=False` (JSON-LD) and fail in `serde_json`;
  a lone surrogate escape gives a string holding a surrogate, which `serde_json` rejects; `NaN`,
  `Infinity` and `-Infinity` are numbers; an integer of more than 4300 digits raises `ValueError` where
  `serde_json` takes any length; and nesting stops at 9998 levels (`RecursionError`) where
  `serde_json` stops at 128. Duplicate keys keep the first position and the last value, and only
  space, tab, newline and carriage return are whitespace (a leading U+FEFF or U+00A0 raises).
  `pyjson::loads` ports the grammar. Two keys that differ only in a lone surrogate (`topic_` followed
  by U+D800 or by U+D801) stay two keys although both read with U+FFFF, so `pyjson` keeps a side key
  of their UTF-16 units.
  A lone surrogate in a string value is not a character in Rust, yet `normalize_json_values` strips
  tags while it is still there (`<!--x-\ud800->y-->z` gives `z`, with the surrogate dropped first
  `y-->z`), so the parse records the character offsets where each one stood and the tag scan treats
  them as a character that `.` and `[^>]` match.
- A recursive enum drops recursively. A JSON value type that holds itself drops one frame per level,
  so a 9998-level document overflows a 512 KiB thread stack on drop, even when the parser is a loop.
  `Json` is one flat `Vec` of nodes with index ranges; `deep_document_drops_on_small_stack` drops
  such a document on a 512 KiB stack.
- `unicodedata` of Python 3.13 is Unicode 15.1. `unicode-normalization` carries the tables of a newer
  Unicode release (its `UNICODE_VERSION`) and composes U+105D2 U+0307 (Todhri) into U+105C9, which
  Python's NFC leaves as two characters.
  `pyunicodedata::normalize_nfc` runs over tables generated from the interpreter
  (`gen_nfc.py`), the same reason `pystr::is_printable` has a generated table.

## html.unescape and URL parsing

- `urllib.parse` is not WHATWG. `courlan` builds on Python's `urlsplit`, `urlunsplit` and `urljoin`,
  which differ from the `url` crate on dot segments, schemes outside `uses_relative`, backslashes and
  what they reject, so the crate never uses the `url` crate; `pyurl.rs` ports CPython. A port misses
  that `urlsplit` raises when the NFKC form of a netloc holds one of `/?#@:` (`_checknetloc`).
  `_parse` unescapes only `&amp;` and the numeric forms of `&` (`&#0*38;`, `&#[xX]0*26;`), not the
  other references, and turns every `ValueError` of `urlsplit` into empty parts (the NFKC netloc case
  above, and a malformed bracketed netloc such as `http://[::1`), so `get_base_url` never raises;
  `fix_relative_urls` lets it through and `safe_relative_url` returns `""`.
  Python 3.13 patch releases and 3.14 differ
  (`_check_bracketed_netloc`, `urljoin`): the oracle image's Python is the reference, a local
  interpreter is not.
- `html.unescape` is not a table lookup. A name missing from the table falls back to its longest
  prefix that is in it, which only a legacy name without `;` can be: `&ampx` gives `&x`, `&notin`
  gives `¬in`. A decimal reference of more than 4300 digits raises `ValueError`, leading zeros
  counted (`"&#" + "0" * 4299 + "65;"` raises, 4298 zeros give `A`); a hex reference has no limit
  (`"&#x" + "0" * 5000 + "41;"` gives `A`) and a value past 0x10FFFF gives U+FFFD. Some codes do not
  decode to themselves: `&#128;` is `€`, `&#0;` is U+FFFD, `&#1;` is the empty string. `xmltotxt` ends
  with it outside any `try`, so the raise escapes `extract` (`Rejection::InvalidValue`).
- `web_atoms::NAMED_ENTITIES` is not Python's `html5` table. Besides its 2231 names it holds
  `(0, 0)` for `""` and for every proper prefix of a name that is not itself a name (`"am"`), which is
  not an entity, and `C1_REPLACEMENTS` has `None` for 0x81, 0x8D, 0x8F, 0x90 and 0x9D, where Python
  maps the code to itself. `pyhtml::unescape` skips the first and fills the second;
  `entity_table_matches_python` fails when a `web_atoms` bump changes the names.

## Serializer and output

- `etree.tostring(pretty_print=True)` follows libxml2's format rule, not "indent every child". An
  element with any text node among its children (its text, or a child's tail, even `""` or
  whitespace) is written without indentation inside, down its whole subtree:
  `<body><div> <p>x</p></div></body>` gives `<body>\n  <div> <p>x</p></div>\n</body>\n`.
  Indentation stops at 60 spaces (35 nested `div` stay at 60 from level 30 on). `<x/>` needs a
  `None` text and no children: `p.text = ""` gives `<p></p>`. `Tree::tostring` follows all three.
- Serializing a foreign element. `Tree::tostring` writes an SVG or MathML element by its local name, as lxml
  does on the libxml2 tree, which writes no `ns0:` prefix.
- htmldate searches `lxml.html.tostring` output, which differs from `etree.tostring`: the HTML method
  writes void elements and an empty `li` with no end tag, `script` and `style` text raw, `href`,
  `action` and `src` (and `name` on `a`) percent-escaped, boolean attributes bare, and drops every
  `<meta http-equiv="Content-Type">`.
  `Tree::tostring_html` follows these rules; its rows are in `src/dom/html_cases.rs`.
- A dict built by inversion keeps the last key. `HTML_TAG_MAPPING` inverts `REND_TAG_MAPPING`, so
  `#i` gives `i` (not `em`), `#b` gives `strong` and `#t` gives `var`.

## Defaults, ordering and global state

- Process-global state. `deduplication.py` keeps `LRU_TEST` as a module global, cleared by
  `meta.reset_caches()`. Here the cache is caller-owned, passed on `Call` (D-22): a global would share
  counts between unrelated calls. `functools.lru_cache` on pure functions
  is only memoization: drop it unless profiling says otherwise.
- Defaults come from `settings.cfg` as well as `settings.py`: `MAX_FILE_SIZE = 20000000`,
  `MIN_FILE_SIZE = 10`, an empty `MAX_TREE_SIZE` meaning no limit.
- Ordering. Python `dict` keeps insertion order and `set` does not. Where upstream output depends on
  iterating a dict, keep the order (an ordered map or a `Vec`); where it iterates a set, the order is
  undefined upstream too, so sort and record it in `deviations.md`.
