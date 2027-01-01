"""Run upstream trafilatura (the checkout at the pinned commit) over its test corpus and write fixtures.

    python -m parity.generate --upstream PATH --out DIR [--only SUBSTRING]

Output: DIR/<version>/index.json, DIR/<version>/pages/<id>.json, DIR/<version>/f1.json, where <version>
is the upstream release pinned in Cargo.toml. Each page is extracted as upstream is, with `fast=True`
(`lxml`) and with `fast=False` (`lxml_slow`, the sets of `SLOW_SETS`).
"""

import argparse
import contextlib
import hashlib
import json
import logging
import os
import shutil
import sys
import tomllib
import warnings
from pathlib import Path

from . import MAX_DATE, import_path, page_id

REPO_ROOT = Path(__file__).resolve().parents[3]
LOCK_FILE = Path(__file__).resolve().parents[1] / "uv.lock"
FORMATS = ("txt", "markdown", "html", "xml", "xmltei", "json")
# Document fields that are bodies, trees or the extracted text, not metadata
_NOT_METADATA = {"body", "commentsbody", "comments", "raw_text", "text"}
# Slow-mode (`fast=False`) option sets: name -> (formats, `Extractor` arguments beyond the format).
# Mirrored by `SLOW_SETS` of tests/parity/slow.rs.
SLOW_SETS = {
    "default": (FORMATS, {}),
    "rich": (("markdown", "html"), {"links": True, "images": True, "with_metadata": True}),
    "precision": (("txt", "xml"), {"precision": True}),
    "recall": (("txt", "xml"), {"recall": True}),
}


def _upstream_table() -> dict:
    "The `[package.metadata.upstream]` table: its `version` is not the package's own `version`."
    with open(REPO_ROOT / "Cargo.toml", "rb") as f:
        return tomllib.load(f)["package"]["metadata"]["upstream"]


def pinned_commit() -> str:
    return _upstream_table()["commit"]


def pinned_version() -> str:
    "Upstream release the port follows; names the fixture archive and directory."
    return _upstream_table()["version"]


def head_commit(upstream_root: Path) -> str:
    "HEAD of a git checkout, read from .git (the slim Docker image has no git binary)."
    git_dir = upstream_root / ".git"
    if git_dir.is_file():
        raise SystemExit(f"{upstream_root} is a git worktree or submodule (.git is a file); use a normal clone")
    try:
        head = (git_dir / "HEAD").read_text().strip()
        if not head.startswith("ref: "):
            return head
        ref = head.removeprefix("ref: ")
        ref_file = git_dir / ref
        if ref_file.is_file():
            return ref_file.read_text().strip()
        for line in (git_dir / "packed-refs").read_text().splitlines():
            if line.endswith(" " + ref):
                return line.split()[0]
    except OSError:
        pass
    raise SystemExit(f"{upstream_root} is not a git checkout with a readable HEAD")


def check_pin(upstream_root: Path, expected: str | None = None) -> str:
    "Return the pin; exit when the checkout is at another commit."
    expected = expected or pinned_commit()
    actual = head_commit(upstream_root)
    if actual != expected:
        raise SystemExit(f"upstream checkout is at {actual}, Cargo.toml pins {expected}; check out the pin first")
    return expected


LIBXML2_VERSION = (2, 14, 6)


def check_libxml2() -> None:
    "Exit unless lxml is built on the libxml2 the parity target names (Global Constraints)."
    import lxml.etree

    if lxml.etree.LIBXML_VERSION != LIBXML2_VERSION:
        raise SystemExit(f"libxml2 {lxml.etree.LIBXML_VERSION}, expected {LIBXML2_VERSION}")


@contextlib.contextmanager
def quiet_upstream():
    "Silence upstream's logging and warnings for the block; the process state comes back on return or raise."
    saved = logging.root.manager.disable
    with warnings.catch_warnings():
        warnings.simplefilter("ignore")
        logging.disable(logging.CRITICAL)
        try:
            yield
        finally:
            logging.disable(saved)


def corpus(upstream_root: Path) -> list[Path]:
    tests = upstream_root / "tests"
    pages = [*tests.joinpath("eval").glob("*.html"), *tests.joinpath("cache").glob("*.html")]
    pages += [*tests.joinpath("resources").glob("*.html"), tests / "resources" / "webpage.html.gz"]
    return sorted(pages, key=lambda p: p.relative_to(upstream_root).as_posix())


def _options(output_format: str, with_metadata: bool, extensive_date_search: bool, **extra):
    from trafilatura.settings import Extractor

    return Extractor(
        output_format=output_format,
        dedup=False,
        date_params={"original_date": True, "extensive_search": extensive_date_search, "max_date": MAX_DATE},
        **{"fast": True, "with_metadata": with_metadata} | extra,
    )


def _guarded(errors: dict, key: str, fn):
    "An upstream exception is recorded under errors[key] and the value is null, unlike a plain None return."
    try:
        return fn()
    except Exception as err:
        errors[key] = f"{type(err).__name__}: {err}"
        print(f"  {key}: {errors[key]}", file=sys.stderr)
        return None


def _formats(data: bytes, formats, extensive_date_search: bool, errors: dict, **extra) -> dict:
    "`extract` of the page in each of `formats`; `extra` are `Extractor` arguments."
    with_metadata = extra.pop("with_metadata", False)
    from trafilatura import extract

    return {
        f: _guarded(errors, f, lambda f=f: extract(data, options=_options(f, with_metadata, extensive_date_search, **extra)))
        for f in formats
    }


def run_variant(data: bytes, extensive_date_search: bool) -> dict:
    "One variant's result for one page: tree dump, every output format, metadata."
    from trafilatura import bare_extraction
    from trafilatura.utils import load_html

    from .treedump import dump_tree

    errors: dict[str, str] = {}

    tree = _guarded(errors, "tree", lambda: load_html(data))
    formats = _formats(data, FORMATS, extensive_date_search, errors)
    options = _options("python", True, extensive_date_search)
    doc = _guarded(errors, "metadata", lambda: bare_extraction(data, options=options))
    metadata = None
    if doc is not None:
        metadata = {k: v for k, v in doc.as_dict().items() if k not in _NOT_METADATA}
    return {
        "tree": dump_tree(tree) if tree is not None else None,
        "formats": formats,
        "metadata": metadata,
        "errors": errors,
    }


def run_slow(data: bytes, extensive_date_search: bool) -> dict:
    "Every set of `SLOW_SETS` for one page: its formats and the exceptions upstream let escape."
    runs = {}
    for name, (formats, extra) in SLOW_SETS.items():
        errors: dict[str, str] = {}
        outputs = _formats(data, formats, extensive_date_search, errors, fast=False, **extra)
        runs[name] = {"formats": outputs, "errors": errors}
    return runs


def omit_equal(fast: dict, runs: dict) -> dict:
    """The sets of `runs` (`run_slow`) that a page record stores: `default` when it differs from `fast`,
    the page's `lxml` record, and every other set when it differs from `default`. A set differs when
    one of its formats has another output or error."""
    kept = {}
    for name, run in runs.items():
        base = fast if name == "default" else runs["default"]
        if any(run[key].get(f) != base[key].get(f) for f in run["formats"] for key in ("formats", "errors")):
            kept[name] = run
    return kept


def valid_utf8(data: bytes) -> bool:
    "Whether the page is valid UTF-8 after upstream's decompression."
    from trafilatura.utils import handle_compressed_file

    try:
        handle_compressed_file(data).decode("utf-8")
    except UnicodeDecodeError:
        return False
    return True


def f1_scores(upstream_root: Path) -> dict:
    "Upstream's own precision/recall/F1 over tests/evaldata.json, from its eval_common (fast runner)."
    sys.path.insert(0, str(upstream_root / "tests"))
    from eval_common import RUNNERS, ConfusionMatrix, load_evaldata, read_corpus, run_and_count

    tests = str(upstream_root / "tests")
    evaldata = load_evaldata(tests)
    docs = read_corpus(tests, evaldata)
    matrix = ConfusionMatrix()
    for url, (_, data) in docs.items():
        matrix.add(run_and_count(RUNNERS["fast"], data, evaldata[url])[1])
    precision, recall, accuracy, f1 = matrix.scores()
    return {
        "runner": "fast",
        "entries": len(docs),
        "tp": matrix.tp,
        "fp": matrix.fp,
        "fn": matrix.fn,
        "tn": matrix.tn,
        "precision": precision,
        "recall": recall,
        "accuracy": accuracy,
        "f1": f1,
    }


def _write_json(path: Path, value: object) -> None:
    "Write through a temp file beside `path` and rename it over, so a crash never leaves a torn file."
    tmp = path.with_name(path.name + ".tmp")
    try:
        tmp.write_text(json.dumps(value, ensure_ascii=True, indent=1) + "\n", encoding="utf-8")
        os.replace(tmp, path)
    except BaseException:
        tmp.unlink(missing_ok=True)
        raise


def _swap_dirs(pin_dir: Path) -> tuple[Path, Path]:
    return pin_dir.with_name(pin_dir.name + ".new"), pin_dir.with_name(pin_dir.name + ".old")


def clear_leftovers(pin_dir: Path) -> None:
    "Remove the `.new` and `.old` directories a crashed full run left beside pin_dir; raises when one is locked."
    for leftover in _swap_dirs(pin_dir):
        if leftover.exists():
            shutil.rmtree(leftover)


def store(pin_dir: Path, meta: dict, pages: list[tuple[dict, dict]], f1: dict | None) -> None:
    """Write page files, index.json and f1.json under pin_dir.

    The identity of a set is (pin, upstream_version, max_date, lock_sha256). A full run (f1 given)
    builds the whole set in `<pin_dir>.new` and swaps it in by renaming, so a failure leaves the
    previous set; it lists exactly `pages` and writes f1.json. A filtered run (f1 None) overwrites
    only its pages, each file renamed into place and index.json last, and merges their entries into
    the existing index when it has the same identity, keeping f1.json; on an identity mismatch it
    starts a new index and deletes the f1.json that belongs to the old one first, so a crash leaves
    a set without F1 that `pack.validate` refuses.
    """
    entries = {entry["id"]: entry for entry, _ in pages}
    if f1 is not None:
        clear_leftovers(pin_dir)
        staging, old = _swap_dirs(pin_dir)
        target = staging
    else:
        target = pin_dir
    pages_dir = target / "pages"
    pages_dir.mkdir(parents=True, exist_ok=True)
    if f1 is None:
        try:
            current = json.loads((pin_dir / "index.json").read_text(encoding="utf-8"))
        except (OSError, ValueError):
            current = {}
        if all(current.get(k) == v for k, v in meta.items()):
            kept = {e["id"]: e for e in current["pages"] if (pages_dir / f"{e['id']}.json").is_file()}
            entries = kept | entries
        else:
            (pin_dir / "f1.json").unlink(missing_ok=True)
    for entry, page in pages:
        _write_json(pages_dir / f"{entry['id']}.json", page)
    if f1 is not None:
        _write_json(target / "f1.json", f1)
    ordered = sorted(entries.values(), key=lambda e: e["source"])
    _write_json(target / "index.json", {**meta, "pages": ordered})
    if f1 is not None:
        if pin_dir.exists():
            pin_dir.rename(old)
        staging.rename(pin_dir)
        shutil.rmtree(old, ignore_errors=True)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--upstream", type=Path, required=True)
    parser.add_argument("--out", type=Path, required=True)
    parser.add_argument("--only", default="", help="keep pages whose source contains this substring (skips f1.json)")
    args = parser.parse_args(argv)
    check_libxml2()

    upstream_root = args.upstream.resolve()
    pin = check_pin(upstream_root)
    import_path(upstream_root)
    with quiet_upstream():
        import trafilatura
        from trafilatura.settings import DEFAULT_CONFIG

        extensive = DEFAULT_CONFIG.getboolean("DEFAULT", "EXTENSIVE_DATE_SEARCH")
        pin_dir = args.out / pinned_version()
        if not args.only:
            clear_leftovers(pin_dir)
        results = []
        for path in corpus(upstream_root):
            source = path.relative_to(upstream_root).as_posix()
            if args.only not in source:
                continue
            print(source, file=sys.stderr)
            data = path.read_bytes()
            lxml = run_variant(data, extensive)
            page = {"source": source, "lxml": lxml, "lxml_slow": omit_equal(lxml, run_slow(data, extensive))}
            results.append(({"id": page_id(source), "source": source, "valid_utf8": valid_utf8(data)}, page))

        full = not args.only
        meta = {
            "pin": pin,
            "upstream_version": trafilatura.__version__,
            "max_date": MAX_DATE,
            "lock_sha256": hashlib.sha256(LOCK_FILE.read_bytes()).hexdigest(),
        }
        # F1 first: a failure here must leave the previous fixture set untouched
        store(pin_dir, meta, results, f1_scores(upstream_root) if full else None)
        print(f"wrote {len(results)} pages to {pin_dir}", file=sys.stderr)
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
