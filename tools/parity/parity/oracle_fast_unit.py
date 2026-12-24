"""Fast-mode oracle for the ported tests: upstream's test code run with extract forced to fast mode, and the fast-mode values the ported cases assert."""

import ast
import copy
import functools
import importlib.util
import os
import pathlib
import sys
import traceback
import types

# The inputs of upstream's test_extract_div_keeps_inline_link
_DIV_FOLLOWING = (
    " before planting the seeds. They recorded the width of each plot, checked the soil, "
    "and marked every corner with a wooden stake. The measurements will help the volunteers "
    "leave enough space between rows when they return to plant beans next week."
)
_DIV_DOCUMENT = (
    '<html><body><div>The garden team measured <a href="https://example.org/plots">three plots</a>'
    f"{_DIV_FOLLOWING}</div></body></html>"
)
# The input of upstream's test_lb_only_subtree_stays_one_paragraph
_LB_DOCUMENT = (
    '<html><body><div class="entry-content">'
    "<br/>First line of text long enough to be kept by the extractor here."
    "<br/>Second line of text long enough to be kept by the extractor here."
    "</div></body></html>"
)


def _pytest_stub() -> types.ModuleType:
    """Stand-in for pytest: parametrize records its cases on the test function, the rest does nothing."""

    class Dyn:
        def __getattr__(self, name):
            return Dyn()

        def __call__(self, *args, **kwargs):
            if len(args) == 1 and callable(args[0]) and not kwargs:
                return args[0]
            return Dyn()

    def parametrize(names, values, ids=None):
        def deco(f):
            f.__dict__.setdefault("_params", []).append((names, values))
            return f

        return deco

    def fixture(*args, **kwargs):
        if len(args) == 1 and callable(args[0]) and not kwargs:
            return args[0]
        return lambda f: f

    stub = types.ModuleType("pytest")
    stub.mark = Dyn()
    stub.mark.parametrize = parametrize
    stub.fixture = fixture
    stub.param = lambda *args, **kwargs: args
    return stub


def _force_fast(module: types.ModuleType, names: tuple[str, ...]) -> None:
    """Replaces each of `names` the module defines by a wrapper that runs it in fast mode."""
    for name in names:
        orig = getattr(module, name, None)
        if orig is None:
            continue

        def fast_entry(*args, _orig=orig, **kwargs):
            # With an Extractor passed, upstream ignores the `fast` keyword, so the Extractor itself is
            # copied with fast set; the caller's object is never mutated.
            if kwargs.get("options") is not None:
                options = copy.copy(kwargs["options"])
                options.fast = True
                kwargs["options"] = options
            else:
                kwargs["fast"] = True
            return _orig(*args, **kwargs)

        setattr(module, name, fast_entry)


@functools.cache
def _load(file_name: str, forced: tuple[str, ...] = ("extract",)) -> tuple[types.ModuleType, str]:
    """Upstream's tests/<file_name> as a module with the `forced` entry points in fast mode, and its path.

    unit_tests.py and realworld_tests.py take the default, `extract` alone, for `run` and `run_realworld`:
    forcing the other entry points there would move the generated cases. `run_file` loads unit_tests.py a
    second time with every entry point forced, a separate module instance.
    """
    sys.modules["pytest"] = _pytest_stub()
    path = os.path.join(os.environ["TRAFILATURA_UPSTREAM"], "tests", file_name)
    spec = importlib.util.spec_from_file_location(
        f"upstream_{file_name.removesuffix('.py')}", path
    )
    mod = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(mod)
    _force_fast(mod, forced)
    return mod, path


def _unit_module() -> types.ModuleType:
    return _load("unit_tests.py")[0]


def _parameter_sets(f) -> list[dict]:
    """The keyword arguments of each case of an upstream test, expanded as pytest expands parametrize."""
    cases = [{}]
    for names, values in getattr(f, "_params", []):
        keys = (
            [n.strip() for n in names.split(",")]
            if isinstance(names, str)
            else list(names)
        )
        cases = [
            {**base, **dict(zip(keys, v if len(keys) > 1 else (v,)))}
            for base in cases
            for v in values
        ]
    return cases


def upstream_params(file_name: str, test: str) -> tuple[types.ModuleType, list[dict]]:
    """Upstream's tests/<file_name> as a module, and the keyword arguments of each case of its parametrized `test`."""
    module = _load(file_name)[0]
    return module, _parameter_sets(getattr(module, test))


def _run_unit_test(
    name: str, file_name: str = "unit_tests.py", forced: tuple[str, ...] = ("extract",)
) -> str:
    mod, path = _load(file_name, forced)
    f = getattr(mod, name)
    lines = []
    for kw in _parameter_sets(f):
        label = f"{name} {kw}"
        if file_name == "deduplication_tests.py":
            # upstream's autouse fixture `_restore_lru_test` calls reset_caches() after every run
            from trafilatura.meta import reset_caches

            reset_caches()
        try:
            f(**kw)
        except Exception as e:  # noqa: BLE001 - every failure is reported with its type
            tb = [
                fr
                for fr in traceback.extract_tb(e.__traceback__)
                if fr.filename == path
            ]
            line = tb[-1].lineno if tb else "?"
            text = tb[-1].line if tb else ""
            lines.append(
                f"FAIL {label} line {line}: {text} :: {type(e).__name__} {str(e)[:300]}"
            )
        else:
            lines.append(f"PASS {label}")
    return "\n".join(lines)


class _AssertToCheck(ast.NodeTransformer):
    """Replaces each assert with a call to `_chk` that takes the assert's file line, so the test runs on past a failure."""

    def __init__(self, offset: int):
        self.offset = offset

    def visit_Assert(self, node):
        call = ast.Call(
            func=ast.Name(id="_chk", ctx=ast.Load()),
            args=[node.test, ast.Constant(value=node.lineno + self.offset)],
            keywords=[],
        )
        return ast.copy_location(ast.Expr(value=call), node)


def _recorded_test(lines: list[str], path: str, name: str):
    start = next(i for i, line in enumerate(lines) if line.startswith(f"def {name}("))
    end = start + 1
    while end < len(lines) and (lines[end] == "" or lines[end][0].isspace()):
        end += 1
    text = "\n".join(lines[start:end]).rstrip() + "\n"
    tree = ast.parse(text)
    fn = tree.body[0]
    fn.name = "_recorded"
    fn.decorator_list = []
    tree = _AssertToCheck(start).visit(tree)
    ast.fix_missing_locations(tree)
    return compile(tree, path, "exec")


def _run_realworld_test(name: str) -> str:
    mod, path = _load("realworld_tests.py")
    lines = pathlib.Path(path).read_text(encoding="utf-8").split("\n")
    f = getattr(mod, name)
    failed: list[int] = []

    def check(ok: bool, lineno: int) -> None:
        if not ok:
            failed.append(lineno)

    ns = dict(mod.__dict__)
    ns["_chk"] = check
    exec(_recorded_test(lines, path, name), ns)  # noqa: S102 - runs the test's own source with its asserts replaced
    out = []
    for kw in _parameter_sets(f):
        failed.clear()
        try:
            ns["_recorded"](**kw)
            status = "DONE"
        except Exception as e:  # noqa: BLE001 - every failure is reported with its type
            status = f"EXC {type(e).__name__}: {str(e)[:200]}"
        out.append(f"CASE {name} {kw} {status} failed_assert_lines={list(failed)}")
    return "\n".join(out)


def _div_keeps_markdown() -> str:
    return _unit_module().extract(
        _DIV_DOCUMENT, output_format="markdown", include_links=True
    )


def _div_keeps_xml() -> str:
    return _unit_module().extract(
        _DIV_DOCUMENT, output_format="xml", include_links=True
    )


def _lb_only_xml() -> str:
    mod = _unit_module()
    return mod.extract(_LB_DOCUMENT, config=mod.ZERO_CONFIG, output_format="xml")


# Fast-mode values the ported tests assert where upstream's own assertion is the fast=False value.
_VALUE_CASES = {
    "test_extract_div_keeps_inline_link_markdown": _div_keeps_markdown,
    "test_extract_div_keeps_inline_link_xml": _div_keeps_xml,
    "test_lb_only_subtree_stays_one_paragraph_xml": _lb_only_xml,
}


def run(case: str) -> str:
    """The fast-mode output of a unit-test case: its value if it is a value case, else one PASS or FAIL line per parameter set."""
    if case in _VALUE_CASES:
        return _VALUE_CASES[case]()
    return _run_unit_test(case)


def run_realworld(case: str) -> str:
    """One line per parameter set of a realworld test, with the assert lines that fail in fast mode."""
    return _run_realworld_test(case)


# Test names run in fast mode by `run_file` with every extraction entry point forced: tests of owner
# sub-phases whose extraction call takes the default `fast=False` and that `run` does not cover
# (`bare_extraction` is not forced there).
FILE_CASES = {
    "deduplication_tests.py": [
        "test_dedup_counted_once_per_extraction",
        "test_dedup_wrapper_div",
    ],
    "unit_tests.py": ["test_url_with_options", "test_comments_preserve_nested_inline_text"],
    "metadata_tests.py": ["test_tei_publisher_from_hostname"],
    "xml_tei_tests.py": ["test_graphic_src_converted_to_url"],
    "filters_tests.py": ["test_markup_language_without_detector"],
    "json_metadata_tests.py": ["test_json_non_string_values"],
    "realworld_tests.py": ["test_author_dateline", "test_author_credit_prefixes"],
}


_EXTRACTION_ENTRY_POINTS = ("extract", "bare_extraction", "extract_with_metadata")


def run_file(file_name: str, case: str) -> str:
    """One PASS or FAIL line per parameter set of a test of an upstream file that `run` does not cover, run with every extraction entry point in fast mode."""
    return _run_unit_test(case, file_name, _EXTRACTION_ENTRY_POINTS)


def render_file_cases(rows: list[tuple[str, str, str]]) -> str:
    """The Rust text of `FileCase` and `FILE_CASES` for `(file, name, output)` rows."""
    from parity.gen_xpath_cases import rust_str

    body = "\n".join(
        f"    FileCase {{ file: {rust_str(file)}, name: {rust_str(name)}, output: {rust_str(output)} }},"
        for file, name, output in rows
    )
    return (
        "/// One test of an upstream file that `run` does not cover, and its output.\n"
        "pub(crate) struct FileCase {\n"
        "    pub(crate) file: &'static str,\n"
        "    pub(crate) name: &'static str,\n"
        "    pub(crate) output: &'static str,\n"
        "}\n"
        "\n"
        "#[rustfmt::skip]\n"
        "pub(crate) const FILE_CASES: &[FileCase] = &[\n"
        f"{body}\n"
        "];"
    )


# The unit-test cases whose fast-mode output the ported tests cite, in the order of `xml_output.rs`.
RUN_CASES = [
    "test_yoast_faq_block",
    "test_linebreak_before_inline_kept_in_xml",
    "test_nested_element_tail_kept",
    "test_extract_div_keeps_inline_link",
    "test_extract_div_keeps_inline_link_markdown",
    "test_extract_div_keeps_inline_link_xml",
    "test_lb_only_subtree_stays_one_paragraph",
    "test_lb_only_subtree_stays_one_paragraph_xml",
    "test_xml_table_preserves_empty_cells",
    "test_short_document_fallback_preserves_image",
    "test_longer_fallback_can_replace_requested_image",
    "test_recall_escalation_captured_comment_list",
    "test_table_nested_in_cell_pipeline",
    "test_list_item_attr_whitelist",
    "test_nested_list_first_item_not_duplicated",
    "test_code_blocks",
    "test_thread_page_reply_count",
    "test_prefixed_tag_unwrapped",
    "test_prefixed_tag_in_paragraph_xml_output",
    "test_extract_keeps_pandoc_footnotes",
    "test_template_content_dropped",
    "test_image_in_link_tail_stays_in_place",
    "test_image_in_link_keeps_order",
    "test_inline_quotation_stays_in_its_paragraph",
    "test_heading_permalink_symbols",
    "test_heading_permalink_symbols_preserve_content",
    "test_heading_permalink_symbols_preserve_wrapper_whitespace",
    "test_html_output_comments_option",
    "test_infinite_scroll_container_with_primary_h2_kept",
    "test_recover_wild_text_list_after_colon",
    "test_comments_keep_inline_formatting_in_paragraph",
    "test_comments_without_formatting_still_preserve_text",
    "test_div_text_comments_captured",
    "test_empty_anchor_keeps_heading_text",
    "test_metadata_fields_same_across_formats",
    "test_markdown_blockquote",
    "test_markdown_preformatted_not_quoted",
    "test_txt_blockquote_unmarked",
    "test_xml_output_drops_source_attributes",
    "test_dollar_math_is_not_commonmark_escaped",
    "test_markdown_inline_rendering",
    "test_markdown_escaping",
]
REALWORLD_CASES = ["test_extract"]


def main() -> None:
    """Prints `tests/unit_tests/oracle_fast_cases.rs`: the output of every case of `RUN_CASES`, `REALWORLD_CASES` and `FILE_CASES`."""
    from importlib.metadata import version as package_version

    from parity.gen_xpath_cases import rust_str
    from parity.generate import LIBXML2_VERSION, check_libxml2, quiet_upstream

    check_libxml2()
    with quiet_upstream():
        run_rows = [(name, run(name)) for name in RUN_CASES]
        realworld_rows = [(name, run_realworld(name)) for name in REALWORLD_CASES]
        file_rows = [
            (file, name, run_file(file, name))
            for file, names in FILE_CASES.items()
            for name in names
        ]

    def rows(cases: list[tuple[str, str]]) -> str:
        return "\n".join(
            f"    OracleCase {{ name: {rust_str(name)}, output: {rust_str(output)} }},"
            for name, output in cases
        )

    print(
        f"// @generated by tools/parity/parity/oracle_fast_unit.py with lxml {package_version('lxml')}, "
        f"libxml2 {'.'.join(map(str, LIBXML2_VERSION))}."
    )
    print("// Do not edit. Regenerate from the repository root with:")
    print(
        "//   scripts/oracle.sh 'from parity.oracle_fast_unit import main; main()' > tests/unit_tests/oracle_fast_cases.rs"
    )
    print("// Each output is what upstream's test code returns with `extract` forced to fast mode: `run` for the unit")
    print("// tests, `run_realworld` for the realworld tests. `run_file` covers the tests of `FILE_CASES` with every")
    print("// extraction entry point forced.")
    print()
    print("/// One oracle case and its output.")
    print("pub(crate) struct OracleCase {")
    print("    pub(crate) name: &'static str,")
    print("    pub(crate) output: &'static str,")
    print("}")
    print()
    print("#[rustfmt::skip]")
    print("pub(crate) const RUN_CASES: &[OracleCase] = &[")
    print(rows(run_rows))
    print("];")
    print()
    print("#[rustfmt::skip]")
    print("pub(crate) const REALWORLD_CASES: &[OracleCase] = &[")
    print(rows(realworld_rows))
    print("];")
    print()
    print(render_file_cases(file_rows))
