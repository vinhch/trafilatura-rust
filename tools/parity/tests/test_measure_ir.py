import json

import pytest

from parity import measure_ir
from parity.measure_ir import Arc, MissingSite, Site

WHOLE = "measure_ir::measured_page"


def _dump_text(part, functions):
    "Callgrind text; each function is (name, self cost, [(callee, calls, inclusive cost)]). A name goes by id after its first use."
    ids = {}

    def ref(name):
        if name in ids:
            return f"({ids[name]})"
        ids[name] = len(ids) + 1
        return f"({ids[name]}) {name}"

    total = sum(self_cost + sum(cost for _, _, cost in calls) for _, self_cost, calls in functions)
    lines = ["# callgrind format", "version: 1", f"part: {part}", "positions: line", "events: Ir", f"summary: {total}", ""]
    for name, self_cost, calls in functions:
        lines += ["fl=(1) file.rs", f"fn={ref(name)}", f"10 {self_cost}"]
        for callee, count, cost in calls:
            lines += [f"cfn={ref(callee)}", f"calls={count} 20", f"+3 {cost}"]
        lines.append("")
    return "\n".join(lines)


def _write_dumps(tmp_path, dumps, parts):
    "One dump file per call, named so that file order differs from part order, plus the empty termination dump."
    dumps_dir = tmp_path / "callgrind"
    dumps_dir.mkdir()
    for part, functions in zip(parts, dumps):
        (dumps_dir / f"callgrind.out.1.{part}").write_text(_dump_text(part, functions))
    (dumps_dir / "callgrind.out.1").write_text(_dump_text(max(parts) + 1, []))
    return dumps_dir


def _run(tmp_path, pages, dumps, groups=None, only=None):
    dumps_dir = _write_dumps(tmp_path, dumps, range(1, len(dumps) + 1))
    manifest = tmp_path / "pages.json"
    listing = {"groups": groups or {}, "pages": [{"set": s, "page": p} for s, p in pages]}
    if only is not None:
        listing["only"] = only
    manifest.write_text(json.dumps(listing))
    return measure_ir.page_rows(dumps_dir, manifest)


def _only(monkeypatch, sites, reaches=None, page_reaches=None, arcs=None):
    monkeypatch.setattr(measure_ir, "SITES", sites)
    monkeypatch.setattr(measure_ir, "REACHES", reaches or {})
    monkeypatch.setattr(measure_ir, "PAGE_REACHES", page_reaches or {})
    monkeypatch.setattr(measure_ir, "ARCS", arcs or {})


def _calls(name, cost):
    "A page whose `measured_page` calls `name`, which costs `cost` itself."
    return [(WHOLE, 1, [(name, 1, cost)]), (name, cost, [])]


def test_inclusive_counts_callee(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")})
    rows = _run(tmp_path, [("s", "p")], [[(WHOLE, 1, [("c::a", 1, 15)]), ("c::a", 10, [("c::b", 1, 5)]), ("c::b", 5, [])]])
    assert rows[0]["sites"] == {"a": 15}


def test_whole_and_parse(tmp_path, monkeypatch):
    _only(monkeypatch, {"parse": Site("c::parse_document")})
    rows = _run(tmp_path, [("s", "p")], [[(WHOLE, 4, [("c::parse_document", 1, 30)]), ("c::parse_document", 30, [])]])
    assert (rows[0]["whole_ir"], rows[0]["parse_ir"]) == (34, 30)


def test_site_without_fn_record_measures_its_fallback(tmp_path, monkeypatch):
    _only(monkeypatch, {"parse": Site("c::parse_document", fallback="c::build_document")})
    rows = _run(tmp_path, [("s", "p")], [_calls("c::build_document", 20)])
    assert (rows[0]["parse_ir"], rows[0]["symbols"]["parse"]) == (20, "c::build_document")


def test_fix_relative_urls_falls_back_to_convert_link():
    assert measure_ir.SITES["fix_relative_urls"].fallback == "trafilatura_rust::html_processing::convert::convert_link"


def test_site_absent_on_one_page_passes(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")}, reaches={"a": ("s",)})
    rows = _run(tmp_path, [("s", "p1"), ("s", "p2")], [_calls("c::a", 7), [(WHOLE, 9, [])]])
    assert [row["sites"]["a"] for row in rows] == [7, 0]


def test_missing_site_fails(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")}, reaches={"a": ("s",)})
    with pytest.raises(MissingSite):
        _run(tmp_path, [("s", "p1"), ("s", "p2")], [[(WHOLE, 9, [])], [(WHOLE, 9, [])]])


def test_full_manifest_fails_a_reaching_set_without_the_site(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")}, reaches={"a": ("s",)})
    with pytest.raises(MissingSite, match="over set s"):
        _run(tmp_path, [("s", "p")], [[(WHOLE, 9, [])]], only="")


def test_partial_manifest_skips_per_set_checks(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")}, reaches={"a": ("s",)})
    rows = _run(tmp_path, [("s", "p")], [[(WHOLE, 9, [])]], only="synthetic:p")
    assert rows[0]["sites"] == {"a": 0}


def test_partial_manifest_still_checks_pages(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")}, page_reaches={"a": ("p",)})
    with pytest.raises(MissingSite, match="page p"):
        _run(tmp_path, [("s", "p")], [[(WHOLE, 9, [])]], only="synthetic:p")


def test_partial_manifest_skips_copy_grow_check_on_corpus_rows(tmp_path, monkeypatch):
    _only(monkeypatch, {}, arcs=GROW)
    rows = _run(tmp_path, [("txt", "p")], NO_GROW, only="group:short_txt")
    assert rows[0]["arcs"] == {"copy_grow_calls": 0}


def test_missing_site_fails_on_a_named_page(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")}, page_reaches={"a": ("group:g",)})
    with pytest.raises(MissingSite):
        _run(tmp_path, [("s", "p1"), ("s", "p2")], [_calls("c::a", 7), [(WHOLE, 9, [])]], groups={"g": ["p1", "p2"]})


def test_caller_scoped_arc(tmp_path, monkeypatch):
    _only(monkeypatch, {"image_urljoin": Site("c::urljoin", caller="c::handle_image")})
    rows = _run(
        tmp_path,
        [("s", "p")],
        [[
            (WHOLE, 1, [("c::handle_image", 1, 40), ("c::fix_relative_urls", 1, 25)]),
            ("c::handle_image", 10, [("c::urljoin", 1, 30)]),
            ("c::fix_relative_urls", 5, [("c::urljoin", 2, 20)]),
            ("c::urljoin", 50, []),
        ]],
    )
    assert rows[0]["sites"] == {"image_urljoin": 30}


def test_arc_calls(tmp_path, monkeypatch):
    _only(monkeypatch, {}, arcs={"grow": Arc(("c::copy", "c::copy_into"), ("c::grow",))})
    rows = _run(
        tmp_path,
        [("s", "p")],
        [[
            (WHOLE, 1, [("c::copy", 1, 9), ("c::copy_into", 1, 9), ("c::other", 1, 9)]),
            ("c::copy", 1, [("c::grow", 3, 8)]),
            ("c::copy_into", 1, [("c::grow", 4, 8), ("c::shrink", 6, 1)]),
            ("c::other", 1, [("c::grow", 100, 8)]),
        ]],
    )
    assert rows[0]["arcs"] == {"grow": 7}


@pytest.mark.parametrize(
    "name",
    [
        "<trafilatura_rust::dom::Tree>::copy::h0123456789abcdef",
        "<trafilatura_rust::dom::Tree>::copy",
        "trafilatura_rust::dom::Tree::copy",
        "<trafilatura_rust::dom::Tree<T>>::copy::<alloc::alloc::Global>",
        "trafilatura_rust::dom::Tree<Vec<u8>>::copy",
    ],
)
def test_generic_name_matches(tmp_path, monkeypatch, name):
    _only(monkeypatch, {"copy": Site("trafilatura_rust::dom::Tree::copy")})
    rows = _run(tmp_path, [("s", "p")], [_calls(name, 6)])
    assert rows[0]["sites"] == {"copy": 6}


@pytest.mark.parametrize(
    ("pattern", "name"),
    [
        ("trafilatura_rust::dom::Tree::new", "<regex::Regex>::new"),
        ("trafilatura_rust::dom::Tree::copy", "<trafilatura_rust::dom::Tree>::copy_into"),
        ("trafilatura_rust::dom::Tree::copy", "other::trafilatura_rust::dom::Tree::copy"),
        ("trafilatura_rust::dom::Tree::copy", "trafilatura_rust::dom::Tree::copy'2"),
    ],
)
def test_no_suffix_match(tmp_path, monkeypatch, pattern, name):
    _only(monkeypatch, {"x": Site(pattern)})
    rows = _run(tmp_path, [("s", "p")], [_calls(name, 6)])
    assert rows[0]["sites"] == {"x": 0}


def test_partial_manifest_checks_present(tmp_path, monkeypatch):
    _only(
        monkeypatch,
        {"a": Site("c::a"), "t": Site("c::t")},
        reaches={"a": ("txt", "synthetic")},
        page_reaches={"t": ("group:short_txt",)},
    )
    rows = _run(tmp_path, [("txt", "p")], [_calls("c::a", 7)], groups={"short_txt": ["absent"]})
    assert rows[0]["sites"] == {"a": 7, "t": 0}


def test_dumps_pair_by_part_not_by_file_name(tmp_path, monkeypatch):
    _only(monkeypatch, {})
    parts = (1, 2, 10)
    dumps_dir = _write_dumps(tmp_path, [[(WHOLE, part, [])] for part in parts], parts)
    manifest = tmp_path / "pages.json"
    manifest.write_text(json.dumps({"pages": [{"set": "s", "page": f"p{part}"} for part in parts]}))
    assert [row["whole_ir"] for row in measure_ir.page_rows(dumps_dir, manifest)] == [1, 2, 10]


def test_write_sums_each_set(tmp_path, monkeypatch):
    _only(monkeypatch, {"a": Site("c::a")})
    rows = _run(tmp_path, [("s", "p1"), ("s", "p2")], [_calls("c::a", 7), _calls("c::a", 5)])
    out = tmp_path / "ir.json"
    measure_ir.write(out, rows)
    sums = json.loads(out.read_text())["sums"]["s"]
    assert (sums["pages"], sums["whole_ir"], sums["sites"]) == (2, 14, {"a": 12})


def test_compare_reports_only(tmp_path, capsys):
    def sums(whole):
        return {"sums": {"s": {"pages": 1, "whole_ir": whole, "parse_ir": 1, "sites": {"a": whole}, "arcs": {"g": 1}}}}

    base, head = tmp_path / "base.json", tmp_path / "head.json"
    base.write_text(json.dumps(sums(100)))
    head.write_text(json.dumps(sums(150)))
    assert measure_ir.compare(base, head) == 0
    assert "+50.00%" in capsys.readouterr().out


def test_zero_whole_ir_fails(tmp_path, monkeypatch):
    _only(monkeypatch, {})
    with pytest.raises(MissingSite, match="whole_ir"):
        _run(tmp_path, [("s", "p")], [[("c::other", 5, [])]])


def test_zero_parse_ir_fails(tmp_path, monkeypatch):
    _only(monkeypatch, {"parse": Site("c::parse_document")})
    with pytest.raises(MissingSite, match="parse_ir"):
        _run(tmp_path, [("s", "p")], [[(WHOLE, 4, [])]])


GROW = {"copy_grow_calls": Arc(("c::copy",), ("c::grow",))}
NO_GROW = [[(WHOLE, 1, [("c::copy", 1, 1)]), ("c::copy", 1, [])]]


def test_zero_copy_grow_calls_on_sample_fails(tmp_path, monkeypatch):
    _only(monkeypatch, {}, arcs=GROW)
    with pytest.raises(MissingSite, match="copy_grow_calls"):
        _run(tmp_path, [("txt", "p"), ("synthetic", "q")], NO_GROW * 2)


def test_copy_grow_calls_on_sample_passes(tmp_path, monkeypatch):
    _only(monkeypatch, {}, arcs=GROW)
    grows = [(WHOLE, 1, [("c::copy", 1, 3)]), ("c::copy", 1, [("c::grow", 2, 2)])]
    rows = _run(tmp_path, [("txt", "p")], [grows])
    assert rows[0]["arcs"] == {"copy_grow_calls": 2}


def test_partial_manifest_without_sample_skips_copy_grow_check(tmp_path, monkeypatch):
    _only(monkeypatch, {}, arcs=GROW)
    rows = _run(tmp_path, [("synthetic", "q")], NO_GROW)
    assert rows[0]["arcs"] == {"copy_grow_calls": 0}


def _html2txt_group(monkeypatch):
    _only(monkeypatch, {"html2txt_len": Site("c::len")}, page_reaches={"html2txt_len": ("group:short_txt",)})
    return {"short_txt": ["Forsal.pl"]}


def test_html2txt_len_guard_applies_to_the_txt_set_only(tmp_path, monkeypatch):
    groups = _html2txt_group(monkeypatch)
    pages = [("txt", "Forsal.pl"), ("meta_txt", "Forsal.pl"), ("rich_md", "Forsal.pl")]
    rows = _run(tmp_path, pages, [_calls("c::len", 7), _calls("c::len", 7), [(WHOLE, 9, [])]], groups=groups)
    assert [row["sites"]["html2txt_len"] for row in rows] == [7, 7, 0]
    missing = tmp_path / "missing"
    missing.mkdir()
    with pytest.raises(MissingSite, match="page Forsal.pl"):
        _run(missing, pages, [[(WHOLE, 9, [])], _calls("c::len", 7), _calls("c::len", 7)], groups=groups)


def test_examine_elements_guard_still_applies_in_the_synthetic_set(tmp_path, monkeypatch):
    _only(monkeypatch, {"examine_elements": Site("c::examine")}, page_reaches={"examine_elements": ("date_candidates",)})
    with pytest.raises(MissingSite, match="page date_candidates"):
        _run(tmp_path, [("synthetic", "date_candidates")], [[(WHOLE, 9, [])]])


def test_new_sites_are_listed_and_not_required_to_be_reached(tmp_path, monkeypatch):
    new = ("normalize_url", "domain_lookup")
    assert all(name in measure_ir.SITES and name not in measure_ir.REACHES for name in new)
    _only(monkeypatch, {name: measure_ir.SITES[name] for name in new})
    rows = _run(tmp_path, [("txt", "p")], [[(WHOLE, 9, [])]])
    assert rows[0]["sites"] == {"normalize_url": 0, "domain_lookup": 0}
