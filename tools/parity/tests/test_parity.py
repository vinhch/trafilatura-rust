import json
import logging
import os
import sys
import warnings
from pathlib import Path

import pytest

REPO_ROOT = Path(__file__).resolve().parents[3]


def _upstream_root() -> Path:
    path = Path(os.environ.get("TRAFILATURA_UPSTREAM") or REPO_ROOT / ".." / "trafilatura").resolve()
    if not (path / "trafilatura" / "utils.py").is_file():
        pytest.exit(
            f"upstream trafilatura checkout not found at {path}; set TRAFILATURA_UPSTREAM or clone it at ../trafilatura",
            returncode=2,
        )
    return path


UPSTREAM = _upstream_root()

from parity import import_path  # noqa: E402

import_path(UPSTREAM)

from lxml.html import HtmlElement, fromstring  # noqa: E402
from parity import generate, measure, treedump  # noqa: E402
from trafilatura.utils import get_html_parser  # noqa: E402


def test_dump_tree_format():
    html = '<html><body><div b="2" a="1">x<!--c--><p> </p>tail</div><svg><path d="M0"/></svg></body></html>'
    root = fromstring(html, parser=get_html_parser())
    assert treedump.dump_tree(root) == (
        "html\n"
        "  body\n"
        '    div a="1" b="2"\n'
        '      #text "x"\n'
        "      p\n"
        '        #text " "\n'
        '      #text "tail"\n'
        "    svg@svg\n"
        '      path@svg d="M0"\n'
    )


DISCOURSE_NULL_POSTS = (
    '<html><head><title>t</title></head><body><div id="data-preloaded" data-preloaded="{&quot;topic_1&quot;: '
    '&quot;{\\&quot;post_stream\\&quot;: {\\&quot;posts\\&quot;: null}}&quot;}"></div><p>Saddle market teapot '
    "iota quilt jacket magnet zipper hammer meadow lagoon kennel meadow needle jungle meadow oyster magnet "
    "drawer gamma kappa teapot thimble.</p></body></html>"
)


def test_run_extract_reports_an_escaping_raise():
    from parity.gen_extraction_cases import Options, doc, exact, run_extract

    # 4301 digits: `html.unescape` in `xmltotxt` raises ValueError outside `bare_extraction`
    page = doc(f"<article><p>{exact(1400, 300)} &amp;#{'0' * 4300}1;</p></article>")
    assert run_extract(page, "txt", Options()) == ("Err", "ValueError")
    assert run_extract("<html><body></body></html>", "txt", Options()) == ("Ok", None)


def test_run_extract_reports_a_caught_raise_below_the_checks(monkeypatch):
    from parity.gen_extraction_cases import Options, run_extract

    def raising_baseline(tree):
        raise TypeError("posts is null")

    monkeypatch.setattr("trafilatura.core.baseline", raising_baseline)
    assert run_extract(DISCOURSE_NULL_POSTS, "txt", Options()) == ("Err", "TypeError")


def test_run_extract_skips_a_null_discourse_posts():
    from parity.gen_extraction_cases import Options, run_extract

    # upstream a623d6b: `baseline` skips a `posts` that is not a list, so the page extracts its paragraph
    assert run_extract(DISCOURSE_NULL_POSTS, "txt", Options()) == (
        "Ok",
        "Saddle market teapot iota quilt jacket magnet zipper hammer meadow lagoon kennel meadow needle jungle "
        "meadow oyster magnet drawer gamma kappa teapot thimble.",
    )


def test_run_extract_refuses_disabled_logging(clean_logging):
    from parity.gen_extraction_cases import Options, run_extract

    logging.disable(logging.CRITICAL)
    with pytest.raises(AssertionError, match="warnings are disabled"):
        run_extract("<html><body></body></html>", "txt", Options())


def test_refuses_wrong_commit():
    with pytest.raises(SystemExit) as exc:
        generate.check_pin(UPSTREAM, expected="0" * 40)
    assert "0" * 40 in str(exc.value)
    assert generate.head_commit(UPSTREAM) in str(exc.value)


def test_dump_tree_skips_comments_between_text():
    from lxml.etree import Comment

    root = HtmlElement()
    root.tag = "div"
    root.text = "a"
    comment = Comment("c")
    comment.tail = "b"
    root.append(comment)
    assert treedump.dump_tree(root) == 'div\n  #text "a"\n  #text "b"\n'


def _page(source: str) -> tuple[dict, dict]:
    return {"id": source.replace("/", "__"), "source": source, "valid_utf8": True}, {"source": source}


def _sources(pin_dir) -> list[str]:
    return [p["source"] for p in json.loads((pin_dir / "index.json").read_text())["pages"]]


def _files(root) -> dict[str, bytes]:
    return {p.relative_to(root).as_posix(): p.read_bytes() for p in sorted(root.rglob("*")) if p.is_file()}


def _failing_after(n, fn):
    calls = 0

    def wrapper(*args, **kwargs):
        nonlocal calls
        calls += 1
        if calls > n:
            raise OSError("injected")
        return fn(*args, **kwargs)

    return wrapper


def test_filtered_run_merges_instead_of_wiping(tmp_path):
    pin_dir = tmp_path / "pin"
    meta = {"pin": "p", "upstream_version": "v", "max_date": "d", "lock_sha256": "l"}
    generate.store(pin_dir, meta, [_page("tests/a.html"), _page("tests/b.html")], f1={"f1": 1})
    generate.store(pin_dir, meta, [_page("tests/b.html")], f1=None)
    assert _sources(pin_dir) == ["tests/a.html", "tests/b.html"]
    assert (pin_dir / "pages" / "tests__a.html.json").is_file()
    assert json.loads((pin_dir / "f1.json").read_text()) == {"f1": 1}
    generate.store(pin_dir, meta, [_page("tests/c.html")], f1={"f1": 2})
    assert _sources(pin_dir) == ["tests/c.html"]
    assert not (pin_dir / "pages" / "tests__a.html.json").exists()


@pytest.mark.parametrize("key", ["pin", "upstream_version", "max_date", "lock_sha256"])
def test_filtered_run_with_another_identity_drops_pages_and_f1(tmp_path, key):
    pin_dir = tmp_path / "pin"
    meta = {"pin": "p", "upstream_version": "v", "max_date": "d", "lock_sha256": "l"}
    generate.store(pin_dir, meta, [_page("tests/a.html")], f1={"f1": 1})
    generate.store(pin_dir, {**meta, key: "other"}, [_page("tests/b.html")], f1=None)
    assert _sources(pin_dir) == ["tests/b.html"]
    assert not (pin_dir / "f1.json").exists()


def test_full_run_failure_keeps_the_previous_set(tmp_path, monkeypatch):
    pin_dir = tmp_path / "pin"
    generate.store(pin_dir, {"pin": "p"}, [_page("tests/a.html"), _page("tests/b.html")], f1={"f1": 1})
    before = _files(pin_dir)
    monkeypatch.setattr(generate, "_write_json", _failing_after(1, generate._write_json))
    with pytest.raises(OSError):
        generate.store(pin_dir, {"pin": "p"}, [_page("tests/c.html"), _page("tests/d.html")], f1={"f1": 2})
    assert _files(pin_dir) == before


def test_full_run_clears_leftovers_of_a_crashed_run(tmp_path):
    pin_dir = tmp_path / "pin"
    generate.store(pin_dir, {"pin": "p"}, [_page("tests/a.html")], f1={"f1": 1})
    for leftover in ("pin.new", "pin.old"):
        (tmp_path / leftover).mkdir()
        (tmp_path / leftover / "stray.json").write_text("{}")
    generate.store(pin_dir, {"pin": "p"}, [_page("tests/c.html")], f1={"f1": 2})
    assert _sources(pin_dir) == ["tests/c.html"]
    assert not (tmp_path / "pin.new").exists() and not (tmp_path / "pin.old").exists()
    assert not list(pin_dir.rglob("stray.json"))


def test_filtered_run_failure_keeps_the_index(tmp_path, monkeypatch):
    pin_dir = tmp_path / "pin"
    generate.store(pin_dir, {"pin": "p"}, [_page("tests/a.html")], f1={"f1": 1})
    before = (pin_dir / "index.json").read_bytes()
    write_text = Path.write_text

    def torn(self, text, *args, **kwargs):
        if self.name.startswith("index.json"):
            write_text(self, text[: len(text) // 2], *args, **kwargs)
            raise OSError("injected")
        return write_text(self, text, *args, **kwargs)

    monkeypatch.setattr(Path, "write_text", torn)
    with pytest.raises(OSError):
        generate.store(pin_dir, {"pin": "p"}, [_page("tests/b.html")], f1=None)
    assert (pin_dir / "index.json").read_bytes() == before
    assert json.loads((pin_dir / "pages" / "tests__a.html.json").read_text()) == {"source": "tests/a.html"}


def test_write_json_leaves_no_temp_file_on_failure(tmp_path, monkeypatch):
    def refuse(*_):
        raise OSError("injected")

    monkeypatch.setattr(generate.os, "replace", refuse)
    with pytest.raises(OSError):
        generate._write_json(tmp_path / "x.json", {})
    assert list(tmp_path.iterdir()) == []


def test_failing_f1_leaves_the_previous_fixture_set(tmp_path, monkeypatch):
    out = tmp_path / "out"
    monkeypatch.setattr(generate, "check_pin", lambda root: "pin")
    monkeypatch.setattr(generate, "check_libxml2", lambda: None)
    monkeypatch.setattr(generate, "corpus", lambda root: [])
    monkeypatch.setattr(generate, "f1_scores", lambda root: (_ for _ in ()).throw(RuntimeError("f1 failed")))
    generate.store(out / "pin", {"lock_sha256": "old"}, [_page("tests/a.html")], f1={"f1": 1})
    before = (out / "pin" / "index.json").read_text()
    with pytest.raises(RuntimeError):
        generate.main(["--upstream", str(UPSTREAM), "--out", str(out)])
    assert (out / "pin" / "index.json").read_text() == before
    assert json.loads((out / "pin" / "f1.json").read_text()) == {"f1": 1}


def test_main_refuses_a_wrong_libxml2(tmp_path, monkeypatch):
    import lxml.etree

    monkeypatch.setattr(lxml.etree, "LIBXML_VERSION", (2, 0, 0))
    with pytest.raises(SystemExit, match="libxml2"):
        generate.main(["--upstream", str(UPSTREAM), "--out", str(tmp_path)])


def test_check_pin_names_worktrees(tmp_path):
    (tmp_path / ".git").write_text("gitdir: /elsewhere")
    with pytest.raises(SystemExit) as exc:
        generate.check_pin(tmp_path, expected="0" * 40)
    assert "worktree" in str(exc.value)


def test_variant_records_upstream_exception(monkeypatch):
    import trafilatura

    def boom(*_, **__):
        raise KeyError("uppercase")

    monkeypatch.setattr(trafilatura, "extract", boom)
    result = generate.run_variant(b"<html><body><p>x</p></body></html>", True)
    assert result["formats"]["html"] is None
    assert result["errors"]["html"] == "KeyError: 'uppercase'"


def test_import_path_supplies_version_metadata_for_a_clean_clone(tmp_path):
    import subprocess
    import sys
    import textwrap

    package = tmp_path / "clone" / "trafilatura"
    package.mkdir(parents=True)
    (package / "__init__.py").write_text('__version__ = "9.8.7"\n', encoding="utf-8")
    script = textwrap.dedent(
        f"""
        from importlib.metadata import version
        from parity import import_path
        import_path({str(tmp_path / "clone")!r})
        print(version("trafilatura"))
        """
    )
    result = subprocess.run([sys.executable, "-I", "-c", f"import sys; sys.path.insert(0, {str(Path(__file__).parents[1])!r}); exec({script!r})"], capture_output=True, text=True, check=False)
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == "9.8.7"


def test_import_path_overrides_stale_egg_info_in_the_checkout(tmp_path):
    import subprocess
    import sys
    import textwrap

    clone = tmp_path / "clone"
    package = clone / "trafilatura"
    package.mkdir(parents=True)
    (package / "__init__.py").write_text('__version__ = "9.8.7"\n', encoding="utf-8")
    egg_info = clone / "trafilatura.egg-info"
    egg_info.mkdir()
    (egg_info / "PKG-INFO").write_text("Metadata-Version: 2.4\nName: trafilatura\nVersion: 1.2.3\n", encoding="utf-8")
    script = textwrap.dedent(
        f"""
        from importlib.metadata import version
        from parity import import_path
        import_path({str(clone)!r})
        print(version("trafilatura"))
        """
    )
    result = subprocess.run([sys.executable, "-I", "-c", f"import sys; sys.path.insert(0, {str(Path(__file__).parents[1])!r}); exec({script!r})"], capture_output=True, text=True, check=False)
    assert result.returncode == 0, result.stderr
    assert result.stdout.strip() == "9.8.7"


def _process_state() -> tuple:
    return logging.root.manager.disable, list(warnings.filters)


@pytest.fixture
def clean_logging():
    logging.disable(logging.NOTSET)
    yield
    logging.disable(logging.NOTSET)


def _raise_runtime_error(*_, **__):
    raise RuntimeError("boom")


def test_main_restores_process_state_on_return(tmp_path, monkeypatch, clean_logging):
    monkeypatch.setattr(generate, "check_pin", lambda root: "pin")
    monkeypatch.setattr(generate, "check_libxml2", lambda: None)
    monkeypatch.setattr(generate, "corpus", lambda root: [])
    monkeypatch.setattr(generate, "f1_scores", lambda root: {})
    before = _process_state()
    assert before[0] == logging.NOTSET
    assert generate.main(["--upstream", str(UPSTREAM), "--out", str(tmp_path)]) == 0
    assert _process_state() == before


def test_main_restores_process_state_on_raise(tmp_path, monkeypatch, clean_logging):
    monkeypatch.setattr(generate, "check_pin", lambda root: "pin")
    monkeypatch.setattr(generate, "check_libxml2", lambda: None)
    monkeypatch.setattr(generate, "corpus", lambda root: [])
    monkeypatch.setattr(generate, "f1_scores", _raise_runtime_error)
    before = _process_state()
    assert before[0] == logging.NOTSET
    with pytest.raises(RuntimeError):
        generate.main(["--upstream", str(UPSTREAM), "--out", str(tmp_path)])
    assert _process_state() == before


def test_measure_run_restores_process_state_on_return(tmp_path, monkeypatch, clean_logging):
    monkeypatch.setattr(generate, "check_pin", lambda root: "pin")
    monkeypatch.setattr(generate, "corpus", lambda root: [])
    before = _process_state()
    assert before[0] == logging.NOTSET
    measure.run(UPSTREAM, tmp_path, "")
    assert _process_state() == before


def test_measure_run_restores_process_state_on_raise(tmp_path, monkeypatch, clean_logging):
    monkeypatch.setattr(generate, "check_pin", lambda root: "pin")
    monkeypatch.setattr(generate, "corpus", _raise_runtime_error)
    before = _process_state()
    assert before[0] == logging.NOTSET
    with pytest.raises(RuntimeError):
        measure.run(UPSTREAM, tmp_path, "")
    assert _process_state() == before


def test_upstream_is_imported_with_the_deviations_applied():
    from lxml import etree
    from trafilatura.main_extractor import handle_paragraphs
    from trafilatura.settings import TAG_CATALOG, Extractor

    paragraph = etree.fromstring("<p>A <hi>b<lb/>c</hi> e <hi>f</hi> g</p>")
    # D-41: without it the walk ends at the stripped lb and drops the second hi
    assert etree.tostring(handle_paragraphs(paragraph, TAG_CATALOG, Extractor())) == b"<p>A <hi>b c</hi> e <hi>f</hi> g</p>"


@pytest.mark.parametrize("copies", [0, 2])
def test_rewrite_refuses_an_anchor_that_is_not_there_once(copies):
    from parity import D41_LIVE, rewrite_main_extractor

    with pytest.raises(SystemExit, match="D-41"):
        rewrite_main_extractor(D41_LIVE * copies)


def test_slow_sets_are_omitted_when_equal():
    def record(errors=None, **formats):
        return {"formats": formats, "errors": errors or {}}

    # the `lxml` record also holds tree and metadata errors, which no slow set compares
    fast = record(txt="a", xml="<a/>", errors={"tree": "boom"})
    same = {"default": record(txt="a", xml="<a/>"), "precision": record(txt="a"), "recall": record(xml="<a/>")}
    assert generate.omit_equal(fast, same) == {}

    # `default` is compared with `lxml`, every other set with slow `default`, not with `lxml`
    runs = {
        "default": record(txt="b", xml="<a/>"),
        "precision": record(txt="b", xml="<a/>"),
        "recall": record(txt="a"),
        "rich": record(txt=None, errors={"txt": "ValueError: x"}),
    }
    assert generate.omit_equal(fast, runs) == {name: runs[name] for name in ("default", "recall", "rich")}
    assert generate.omit_equal(record(txt=None), {"default": record(txt=None, errors={"txt": "KeyError: 'y'"})}) != {}


def test_run_slow_runs_every_set_without_errors():
    page = b"<html><head><title>T</title></head><body><article><p>" + b"word " * 100 + b"</p></article></body></html>"
    runs = generate.run_slow(page, True)
    assert {name: run["errors"] for name, run in runs.items()} == {name: {} for name in generate.SLOW_SETS}
    assert runs["rich"]["formats"]["markdown"].startswith("---\ntitle: T\n")
