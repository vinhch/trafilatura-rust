"""Print the figures of docs/benchmarks.md from .temp/bench/results. args: <repo> <upstream> <fixtures>"""

import json
import os
import sys
from pathlib import Path
from statistics import mean, median

REPO, UPSTREAM = Path(sys.argv[1]), Path(sys.argv[2])
R = REPO / ".temp/bench/results"
CONTENDERS = (
    "python", "python-slow", "trafilatura-rust", "trafilatura-rust-slow", "trafilatura-rust-rusty_xml",
    "trafilatura-rust-rusty_xml-slow", "markusmobius", "nchapman",
)
NAMES = [n for n in CONTENDERS if (R / f"out-{n}").is_dir()]
NOISE = 0.05  # a time sample further than this from the median of its group is dropped


def rows(path):
    """Per page the numbers of one output file, and the process's peak RSS in MiB."""
    pages, rss = [], None
    for line in open(path):
        f = line.split()
        if f[0] == "RSS":
            rss = int(f[1]) / 1024
        else:
            pages.append([int(x) for x in f[1:]])
    return pages, rss


index = json.load(open(Path(sys.argv[3]) / "index.json", encoding="utf-8"))
sources = [p["source"] for p in index["pages"]]
# the Rust runners do not gunzip
ids = [i for i, s in enumerate(sources) if not s.endswith(".gz")]
runs = sorted(R.glob("run*"))
print(f"pages: {len(ids)}, runs: {len(runs)}")

for meta in (1, 0):
    print(f"\nmetadata {'on' if meta else 'off'}")
    for name in NAMES:
        if not (R / f"heap-{name}-{meta}.tsv").exists():  # output only, not timed
            continue
        samples = [
            sum(rows(run / f"time-{name}-{meta}-{k}.tsv")[0][i][0] for i in ids) / 1e6
            for run in runs
            for k in (1, 2)
        ]
        mid = median(samples)
        kept = [s for s in samples if abs(s - mid) <= NOISE * mid]
        heap = rows(R / f"heap-{name}-{meta}.tsv")[0]
        peaks = [heap[i][0] for i in ids]
        rss = {
            kind: mean(rows(run / f"rss-{name}-{meta}-{kind}.tsv")[1] for run in runs)
            for kind in ("list", "largest", "empty")
        }
        print(f"  {name}")
        print(
            f"    time: {mean(kept) / len(ids):.2f} ms/page, sum {mean(kept):.0f} ms,"
            f" kept {len(kept)}/{len(samples)}, range {min(kept):.0f}-{max(kept):.0f}"
        )
        print(
            f"    heap: {mean(peaks) / 1e3:.0f} KB mean peak/page, {max(peaks) / 1e6:.1f} MB largest,"
            f" {mean(heap[i][1] for i in ids):.0f} allocations/page"
        )
        print(f"    peak RSS MiB: corpus {rss['list']:.0f}, largest page {rss['largest']:.0f}, no pages {rss['empty']:.1f}")


def squash(text):
    return " ".join(text.split())


text = {
    name: [squash((R / f"out-{name}/{i}.txt").read_text("utf-8", "replace")) for i in range(len(sources))]
    for name in NAMES
}
evaldata = json.load(open(UPSTREAM / "tests/evaldata.json", encoding="utf-8"))
by_file = {os.path.basename(s): i for i, s in enumerate(sources) if s.startswith(("tests/eval/", "tests/cache/"))}
judged = [(by_file[d["file"]], d) for d in evaldata.values() if d["file"] in by_file]
print(f"\noutput: main text without comments; F1 over {len(judged)} evaldata entries")
for name in NAMES:
    ref = "python-slow" if name.endswith("-slow") else "python"
    same = f"same as {ref} {sum(text[name][i] == text[ref][i] for i in ids)}/{len(ids)}, " if ref in text else ""
    tp = fn = fp = 0
    for i, entry in judged:
        found = sum(squash(s) in text[name][i] for s in entry["with"])
        tp += found
        fn += len(entry["with"]) - found
        fp += sum(squash(s) in text[name][i] for s in entry["without"])
    precision, recall = tp / (tp + fp), tp / (tp + fn)
    f1 = 2 * precision * recall / (precision + recall)
    print(f"  {name}: {same}precision {precision:.3f}, recall {recall:.3f}, F1 {f1:.3f}")
