"""Allocation shares of named frames from the dhat profiles of `scripts/measure.sh --dhat`.

    python -m parity.dhat_shares --profiles DIR --out FILE

Reads `DIR/<page>-<run>.json` (one dhat file per profiled call, `run` one of `RUNS`) and writes, per profile
and summed per run, each `FRAMES` entry's `blocks` (allocation count), `blocks_share` (of all blocks) and
`peak_share` (of the bytes live at the global peak). A program point counts for a frame when any frame of its
stack, normalized as `parity.measure_ir.normalize` does, equals the pattern whole: no substring or suffix.
The frames carry whole paths only in a build with debug info (`CARGO_PROFILE_RELEASE_DEBUG=limited`); with
line tables alone they are bare names (`copy`) and no pattern matches.
dhat charges a realloc to the block's first allocation site, so a copy's later arena growth is not in the
`tree_copy` share. `DIR/pages.json` (`sample`: ids of the corpus sample, `pages`: ids profiled) tells whether
the whole sample was profiled; only then must each `EXPECTED_NONZERO` frame sum to a non-zero count over the
sample's profiles, else `MissingFrame` (a pattern bug, not a result).
"""

import argparse
import json
import re
import sys
from collections import defaultdict
from pathlib import Path

from .measure_ir import normalize

FRAMES = {
    "tree_copy": "trafilatura_rust::dom::Tree::copy",
    "detached_copy": "trafilatura_rust::dom::Tree::detached_copy",
    "html2txt_tree": "trafilatura_rust::baseline::html2txt_tree",
    "html2txt_len": "trafilatura_rust::baseline::page_len::html2txt_len",
    "text_insert": "trafilatura_rust::dom::parse::builder::Builder::add_text",
    "arena": "trafilatura_rust::dom::Tree::new",
    "trim": "trafilatura_rust::utils::text::trim",
}
EXPECTED_NONZERO = ("tree_copy", "text_insert", "arena")
RUNS = ("load", "extract", "rich-md", "rich-html", "meta-txt", "links-html", "tei", "xml")

_FRAME = re.compile(r"^(?:0x[0-9a-fA-F]+: )?(.*) \(\S*:\d+:\d+\)$")
_PROFILE = re.compile(rf"^(?P<page>.+)-(?P<run>{'|'.join(RUNS)})$")


class MissingFrame(Exception):
    "A frame that must be allocated from on the sample has a zero count there."


def _frame_name(text: str) -> str:
    "`0x1f: <path>::m (file:1:2)` as the normalized path; `[root]` and anything unparsed stay as written."
    match = _FRAME.match(text)
    return normalize(match.group(1) if match else text)


def _counts(profile: Path, frames: dict[str, str]) -> dict:
    "`blocks` and `peak_bytes` per frame name and the profile's `total_blocks` and `total_peak_bytes`."
    data = json.loads(profile.read_text(encoding="utf-8"))
    names = [_frame_name(text) for text in data["ftbl"]]
    wanted = {pattern: name for name, pattern in frames.items()}
    found = {name: {"blocks": 0, "peak_bytes": 0} for name in frames}
    total_blocks = total_peak = 0
    for point in data["pps"]:
        blocks, peak = point["tbk"], point.get("gb", 0)
        total_blocks += blocks
        total_peak += peak
        for pattern in {names[index] for index in point["fs"]} & wanted.keys():
            found[wanted[pattern]]["blocks"] += blocks
            found[wanted[pattern]]["peak_bytes"] += peak
    return {"frames": found, "total_blocks": total_blocks, "total_peak_bytes": total_peak}


def _share(part: int, whole: int) -> float:
    return part / whole if whole else 0.0


def _shares(counts: dict) -> dict[str, dict]:
    return {
        name: {
            "blocks_share": _share(found["blocks"], counts["total_blocks"]),
            "peak_share": _share(found["peak_bytes"], counts["total_peak_bytes"]),
            "blocks": found["blocks"],
        }
        for name, found in counts["frames"].items()
    }


def shares(profile: Path, frames: dict[str, str]) -> dict[str, dict]:
    "Per named frame pattern: `blocks_share` of `tbk`, `peak_share` of `gb`, and `blocks`, over the points whose stack holds the frame. An absent frame is 0, not an error."
    return _shares(_counts(profile, frames))


def _add(total: dict, counts: dict) -> None:
    total["total_blocks"] += counts["total_blocks"]
    total["total_peak_bytes"] += counts["total_peak_bytes"]
    for name, found in counts["frames"].items():
        total["frames"][name]["blocks"] += found["blocks"]
        total["frames"][name]["peak_bytes"] += found["peak_bytes"]


def _empty(frames: dict[str, str]) -> dict:
    return {"total_blocks": 0, "total_peak_bytes": 0, "frames": {name: {"blocks": 0, "peak_bytes": 0} for name in frames}}


def build(directory: Path, frames: dict[str, str] = FRAMES) -> dict:
    "`profiles` (shares per `<page>-<run>` profile), `sums` (shares per run over all its profiles). Raises MissingFrame, ValueError on a profile name that is no `<page>-<run>`."
    per_profile: dict[str, dict] = {}
    by_run: dict[str, dict] = defaultdict(lambda: _empty(frames))
    sample_sum = _empty(frames)
    manifest = directory / "pages.json"
    listing = json.loads(manifest.read_text(encoding="utf-8")) if manifest.exists() else {}
    sample = set(listing.get("sample", []))
    sample_whole = bool(sample) and sample <= set(listing.get("pages", []))
    for path in sorted(directory.glob("*.json")):
        if path == manifest:
            continue
        match = _PROFILE.match(path.stem)
        if match is None:
            raise ValueError(f"{path.name} is not <page>-<run>.json with a run of {RUNS}")
        counts = _counts(path, frames)
        per_profile[path.stem] = _shares(counts)
        _add(by_run[match["run"]], counts)
        if match["page"] in sample and sample_whole:
            _add(sample_sum, counts)
    if sample_whole:
        for name in EXPECTED_NONZERO:
            if name in frames and sample_sum["frames"][name]["blocks"] == 0:
                raise MissingFrame(f"{name}: zero blocks summed over the sample profiles ({frames[name]})")
    return {"profiles": per_profile, "sums": {run: _shares(counts) for run, counts in sorted(by_run.items())}}


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--profiles", type=Path, required=True, help="directory of <page>-<run>.json dhat files")
    parser.add_argument("--out", type=Path, required=True, help="the shares file to write")
    args = parser.parse_args(argv)
    try:
        document = build(args.profiles)
    except (OSError, ValueError, KeyError, MissingFrame) as err:
        print(f"dhat_shares: {err}", file=sys.stderr)
        return 1
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(document, indent=2) + "\n", encoding="utf-8")
    for run, entry in document["sums"].items():
        row = ", ".join(f"{name} {found['blocks_share']:.1%} ({found['blocks']})" for name, found in entry.items())
        print(f"{run}: {row}")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
