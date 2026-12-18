"""Per-page instruction counts from the callgrind dumps of `scripts/measure.sh --callgrind`.

`--dumps DIR --manifest FILE --out FILE` reads one dump per extraction (paired by the `part:` number of the
dump header) and writes the counts of each page and the sums of each set. `--compare BASE HEAD` prints the
sums of two such files side by side. The raw callgrind text format is parsed here, so no valgrind is needed.
"""

import argparse
import json
import re
import sys
from collections import defaultdict
from pathlib import Path
from typing import NamedTuple

WHOLE = "measure_ir::measured_page"
GROUP_PREFIX = "group:"


class Site(NamedTuple):
    "A counted symbol: whole normalized path, an optional caller that scopes the arc, and the symbol measured when the site has no `fn=` record."

    pattern: str
    caller: str | None = None
    fallback: str | None = None


class Arc(NamedTuple):
    "The `calls=` count on arcs from any of `callers` to any of `callees`."

    callers: tuple[str, ...]
    callees: tuple[str, ...]


# `parse` is the tree build only (decode excluded). `parse_document` has no `fn=` record in the profile (it
# is inlined), so its callee `build_document` is measured: a lower bound.
SITES = {
    "parse": Site("trafilatura_rust::dom::parse::parse_document", fallback="trafilatura_rust::dom::parse::builder::build_document"),
    "normalize_nfc": Site("trafilatura_rust::pyunicodedata::normalize_nfc"),
# `fix_relative_urls` is usually inlined into `convert_link` through `safe_relative_url`, so the fallback is the caller's inclusive cost: an upper bound.
    "fix_relative_urls": Site("trafilatura_rust::courlan::fix_relative_urls", fallback="trafilatura_rust::html_processing::convert::convert_link"),
    "image_urljoin": Site("trafilatura_rust::pyurl::urljoin", caller="trafilatura_rust::main_extractor::handle_image"),
    "uri_escape": Site("trafilatura_rust::dom::serialize::uri_escape", fallback="trafilatura_rust::dom::serialize::push_html_attribute"),
    "examine_elements": Site("trafilatura_rust::htmldate::core::examiners::examine_elements"),
    "text_bodies": Site("trafilatura_rust::xml::tei::text_bodies", fallback="trafilatura_rust::xml::tei::check_tei"),
    "html2txt_len": Site("trafilatura_rust::baseline::page_len::html2txt_len"),
    "normalize_url": Site("trafilatura_rust::courlan::clean::normalize_url"),
    # Inclusive cost of the URL parse and the suffix lookup it calls.
    "domain_lookup": Site("trafilatura_rust::courlan::extract_domain"),
}

GROW_PATHS = (
    "alloc::raw_vec::RawVecInner::reserve::do_reserve_and_handle",
    "alloc::raw_vec::RawVecInner::finish_grow",
)
ARCS = {
    "copy_grow_calls": Arc(("trafilatura_rust::dom::Tree::copy", "trafilatura_rust::dom::Tree::copy_into"), GROW_PATHS),
}

# Sets whose per-set sum of a site must be non-zero on a full run. A site absent from one page of such a set is
# fine; a partial `--only` run holds a subset of a set's pages, so it skips this check.
ALL_SETS = ("txt", "rich_md", "rich_html", "meta_txt", "links_html", "tei", "synthetic")
HTML_SETS = ("rich_md", "rich_html", "links_html")
REACHES = {
    "parse": ALL_SETS,
    "normalize_nfc": ALL_SETS,
    "fix_relative_urls": HTML_SETS,
    "image_urljoin": ("links_html",),
    "uri_escape": ("rich_html", "links_html"),
    "examine_elements": ("rich_md", "rich_html", "meta_txt", "links_html", "synthetic"),
    "text_bodies": ("tei",),
}

# Pages where a site must be non-zero: a page name, or `group:<name>` for a group of the manifest.
PAGE_REACHES = {
    "html2txt_len": (GROUP_PREFIX + "short_txt",),
    "examine_elements": ("date_candidates",),
}
# The sets a PAGE_REACHES entry is checked in; an entry without a key is checked in every set. The group of
# `html2txt_len` is chosen by the oracle TXT length, so only the `txt` set must reach it on every group page.
PAGE_REACH_SETS = {"html2txt_len": ("txt",)}


class MissingSite(Exception):
    "A site that must run on a set or page has a zero count there."


_HASH = re.compile(r"::h[0-9a-f]{16}$")
_NAME_REF = re.compile(r"\((\d+)\)(?: (.+))?$")
_CALLS = re.compile(r"calls=(\d+)")


def normalize(name: str) -> str:
    "A callgrind symbol as a whole path: no trailing hash, no generic argument lists, `<Path>::m` as `Path::m`."
    name = _HASH.sub("", name)
    out: list[str] = []
    skip = 0
    qualified = 0
    for ch in name:
        if ch == "<":
            if skip:
                skip += 1
            elif out and (out[-1].isalnum() or out[-1] in "_:"):
                skip = 1
                if out[-2:] == [":", ":"]:
                    del out[-2:]
            else:
                qualified += 1
        elif ch == ">":
            if skip:
                skip -= 1
            elif qualified:
                qualified -= 1
            else:
                out.append(ch)
        elif not skip:
            out.append(ch)
    return "".join(out)


class Dump(NamedTuple):
    part: int
    summary: int
    inclusive: dict[str, int]
    arcs: dict[tuple[str, str], tuple[int, int]]


def parse_dump(text: str) -> Dump:
    "The `part:` and `summary:` of the header, the inclusive cost of each function and the (cost, calls) of each arc, keyed by normalized names."
    names: dict[str, str] = {}

    def resolve(spec: str) -> str:
        match = _NAME_REF.match(spec)
        if match is None:
            return normalize(spec)
        ident, name = match.groups()
        if name:
            names[ident] = name
        return normalize(names[ident])

    part = summary = 0
    inclusive: dict[str, int] = defaultdict(int)
    arcs: dict[tuple[str, str], list[int]] = defaultdict(lambda: [0, 0])
    caller = callee = ""
    pending_calls = 0
    for line in text.splitlines():
        if line.startswith("fn="):
            caller = resolve(line[3:])
            inclusive[caller] += 0
        elif line.startswith("cfn="):
            callee = resolve(line[4:])
        elif line.startswith("calls="):
            match = _CALLS.match(line)
            pending_calls = int(match.group(1)) if match else 0
        elif line.startswith("part:"):
            part = int(line[5:])
        elif line.startswith("summary:"):
            summary = int(line[8:])
        elif line and (line[0].isdigit() or line[0] in "+-*"):
            cost = int(line.split()[1])
            inclusive[caller] += cost
            if pending_calls:
                arc = arcs[(caller, callee)]
                arc[0] += cost
                arc[1] += pending_calls
                pending_calls = 0
    return Dump(part, summary, dict(inclusive), {key: (cost, calls) for key, (cost, calls) in arcs.items()})


def _site_ir(dump: Dump, pattern: Site | str) -> tuple[int, bool]:
    "(inclusive cost, whether a `fn=` record exists); a caller-scoped site counts its arcs from that caller only."
    if isinstance(pattern, str):
        return dump.inclusive.get(pattern, 0), pattern in dump.inclusive
    if pattern.caller is None:
        return dump.inclusive.get(pattern.pattern, 0), pattern.pattern in dump.inclusive
    cost = sum(c for (caller, callee), (c, _) in dump.arcs.items() if caller == pattern.caller and callee == pattern.pattern)
    return cost, pattern.pattern in dump.inclusive


def _arc_calls(dump: Dump, arc: Arc) -> int:
    return sum(calls for (caller, callee), (_, calls) in dump.arcs.items() if caller in arc.callers and callee in arc.callees)


def _load_dumps(dumps_dir: Path, page_count: int) -> list[Dump]:
    "The dumps of the calls in order: by `part:`, the empty program-termination dump dropped."
    dumps = [parse_dump(path.read_text(encoding="utf-8", errors="replace")) for path in dumps_dir.glob("callgrind.out.*")]
    calls = sorted((dump for dump in dumps if dump.summary > 0), key=lambda dump: dump.part)
    if len(calls) != page_count:
        raise ValueError(f"{dumps_dir} holds {len(calls)} non-empty dumps, the manifest lists {page_count} pages")
    return calls


def _set_symbols(dumps: list[Dump]) -> dict[str, Site | str]:
    "The symbol each site measures on a set: the site itself when any dump has its `fn=` record, else its fallback."
    chosen: dict[str, Site | str] = {}
    for name, site in SITES.items():
        primary = any(_site_ir(dump, site)[1] for dump in dumps)
        chosen[name] = site if primary or site.fallback is None else site.fallback
    return chosen


def _check_sets(sums: dict[str, dict[str, int]]) -> None:
    for name, sets in REACHES.items():
        for set_name in sets:
            if set_name in sums and sums[set_name].get(name, 0) == 0:
                raise MissingSite(f"{name}: zero instructions summed over set {set_name}")


def _check_pages(rows: list[dict], groups: dict[str, list[str]]) -> None:
    for name, targets in PAGE_REACHES.items():
        pages = set()
        for target in targets:
            pages.update(groups.get(target[len(GROUP_PREFIX):], []) if target.startswith(GROUP_PREFIX) else [target])
        for row in rows:
            in_set = row["set"] in PAGE_REACH_SETS.get(name, (row["set"],))
            if in_set and row["page"] in pages and row["sites"].get(name, 0) == 0:
                raise MissingSite(f"{name}: zero instructions on page {row['page']} (set {row['set']})")


def _check_row(row: dict, has_parse_site: bool) -> None:
    for key in ("whole_ir", "parse_ir") if has_parse_site else ("whole_ir",):
        if row[key] == 0:
            raise MissingSite(f"{key} is zero on page {row['page']} (set {row['set']})")


def _check_copy_grow(rows: list[dict]) -> None:
    "The corpus sets run `Tree::copy` through a growing vector; a zero sum there is a pattern bug."
    sample = [row for row in rows if row["set"] != "synthetic"]
    if "copy_grow_calls" in ARCS and sample and sum(row["arcs"].get("copy_grow_calls", 0) for row in sample) == 0:
        raise MissingSite("copy_grow_calls: zero calls summed over the corpus sets")


def page_rows(dumps_dir: Path, manifest: Path) -> list[dict]:
    "One row per manifest page: `set`, `page`, `whole_ir`, `parse_ir`, `sites`, `arcs` and `symbols` (the symbol each site measured). Raises MissingSite. A manifest with a non-empty `only` (a partial run) skips the per-set and copy_grow_calls checks."
    listing = json.loads(manifest.read_text(encoding="utf-8"))
    pages = listing["pages"]
    dumps = _load_dumps(dumps_dir, len(pages))
    by_set: dict[str, list[tuple[dict, Dump]]] = defaultdict(list)
    for page, dump in zip(pages, dumps):
        by_set[page["set"]].append((page, dump))
    rows = []
    sums: dict[str, dict[str, int]] = {}
    for set_name, members in by_set.items():
        symbols = _set_symbols([dump for _, dump in members])
        sums[set_name] = defaultdict(int)
        for page, dump in members:
            counts = {name: _site_ir(dump, symbol)[0] for name, symbol in symbols.items()}
            for name, count in counts.items():
                sums[set_name][name] += count
            parse_ir = counts.pop("parse", 0)
            row = {
                "set": set_name,
                "page": page["page"],
                "whole_ir": dump.inclusive.get(WHOLE, 0),
                "parse_ir": parse_ir,
                "sites": counts,
                "arcs": {name: _arc_calls(dump, arc) for name, arc in ARCS.items()},
                "symbols": {name: (s if isinstance(s, str) else s.pattern) for name, s in symbols.items()},
            }
            _check_row(row, "parse" in symbols)
            rows.append(row)
    partial = bool(listing.get("only", ""))
    if not partial:
        _check_copy_grow(rows)
        _check_sets({s: {**v} for s, v in sums.items()})
    _check_pages(rows, listing.get("groups", {}))
    order = {(p["set"], p["page"]): i for i, p in enumerate(pages)}
    rows.sort(key=lambda row: order[(row["set"], row["page"])])
    return rows


def _sums(rows: list[dict]) -> dict[str, dict]:
    sums: dict[str, dict] = {}
    for row in rows:
        entry = sums.setdefault(row["set"], {"pages": 0, "whole_ir": 0, "parse_ir": 0, "sites": defaultdict(int), "arcs": defaultdict(int), "symbols": row["symbols"]})
        entry["pages"] += 1
        entry["whole_ir"] += row["whole_ir"]
        entry["parse_ir"] += row["parse_ir"]
        for key, value in row["sites"].items():
            entry["sites"][key] += value
        for key, value in row["arcs"].items():
            entry["arcs"][key] += value
    return {name: {**entry, "sites": dict(entry["sites"]), "arcs": dict(entry["arcs"])} for name, entry in sums.items()}


def write(out: Path, rows: list[dict]) -> None:
    "Write the rows and the per-set sums to `out`."
    out.parent.mkdir(parents=True, exist_ok=True)
    out.write_text(json.dumps({"pages": rows, "sums": _sums(rows)}, indent=2) + "\n", encoding="utf-8")


def _percent(base: int, head: int) -> str:
    if base == 0:
        return "n/a" if head == 0 else "new"
    return f"{(head - base) / base * 100:+.2f}%"


def compare(base: Path, head: Path) -> int:
    "Print the per-set sums of `base` against `head`; report only, always 0."
    base_sums = json.loads(base.read_text(encoding="utf-8"))["sums"]
    head_sums = json.loads(head.read_text(encoding="utf-8"))["sums"]
    print("| set | metric | base | head | change |")
    print("| --- | --- | ---: | ---: | ---: |")
    for set_name in sorted(base_sums.keys() & head_sums.keys()):
        b, h = base_sums[set_name], head_sums[set_name]
        metrics = [("whole_ir", b["whole_ir"], h["whole_ir"]), ("parse_ir", b["parse_ir"], h["parse_ir"])]
        metrics += [(key, b["sites"].get(key, 0), h["sites"].get(key, 0)) for key in sorted(b["sites"].keys() | h["sites"].keys())]
        metrics += [(key, b["arcs"].get(key, 0), h["arcs"].get(key, 0)) for key in sorted(b["arcs"].keys() | h["arcs"].keys())]
        for metric, base_value, head_value in metrics:
            print(f"| {set_name} | {metric} | {base_value} | {head_value} | {_percent(base_value, head_value)} |")
    return 0


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--dumps", type=Path, help="directory of callgrind.out.* files")
    parser.add_argument("--manifest", type=Path, help="the <version>-rust-ir-pages.json of the run")
    parser.add_argument("--out", type=Path, help="the <version>-rust-ir.json to write")
    parser.add_argument("--compare", nargs=2, type=Path, metavar=("BASE", "HEAD"), help="print the sums of two output files")
    args = parser.parse_args(argv)
    if args.compare:
        return compare(*args.compare)
    if args.dumps is None or args.manifest is None or args.out is None:
        parser.error("--dumps, --manifest and --out are required unless --compare")
    try:
        write(args.out, page_rows(args.dumps, args.manifest))
    except (OSError, ValueError, MissingSite) as err:
        print(f"measure_ir: {err}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
