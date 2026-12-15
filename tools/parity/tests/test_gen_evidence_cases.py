import pytest

from parity import MAX_DATE
from parity.gen_evidence_cases import EvidenceCase, REGISTRY, render
from parity.gen_xpath_cases import rust_str


def _case(row: str, name: str, **kwargs) -> EvidenceCase:
    return EvidenceCase(row=row, name=name, html="<html><body><p>x</p></body></html>", kwargs=kwargs)


def _echo(_case: EvidenceCase) -> str:
    return "out"


def test_render_names_one_test_per_case():
    source = render([_case("7ae1937/1", "first"), _case("7ae1937/2", "second")], _echo)
    assert "#[rustfmt::skip]\n#[test]\nfn evidence_7ae1937_1_first() {" in source
    assert "#[rustfmt::skip]\n#[test]\nfn evidence_7ae1937_2_second() {" in source
    assert source.count("#[rustfmt::skip]") == 2


def test_render_emits_the_pinned_max_date_once():
    source = render([_case("r", "a"), _case("r", "b")], _echo)
    assert source.count("const MAX_DATE") == 1
    assert f"pub(crate) const MAX_DATE: &str = {rust_str(MAX_DATE)};" in source


def test_render_rejects_an_unknown_kwarg():
    with pytest.raises(ValueError, match="deduplicate"):
        render([_case("r", "a", deduplicate=True)], _echo)


def test_render_rejects_duplicate_function_names():
    with pytest.raises(ValueError, match="evidence_a_b_c"):
        render([_case("a/b", "c"), _case("a_b", "c")], _echo)


def test_render_escapes_expected_output_like_other_generators():
    text = 'quote " newline \n backslash \\'
    source = render([_case("r", "a")], lambda _: text)
    assert f"Some({rust_str(text)})" in source


def test_render_writes_none_for_a_rejected_extraction():
    assert ", None); }" in render([_case("r", "a")], lambda _: None)


def test_render_writes_the_options_as_string_pairs():
    source = render([_case("r", "a", output_format="xml", include_links=True)], _echo)
    assert '&[("output_format", "xml"), ("include_links", "true")]' in source


def test_registry_holds_the_harness_case():
    assert [(c.row, c.name) for c in REGISTRY] == [("harness", "plain_paragraph")]
