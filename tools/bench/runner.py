"""Upstream Python side. args: <upstream> <list file> <time|rss|heap|out> <meta 0|1> [out dir]"""

import ctypes
import gzip
import os
import sys
import time

upstream, list_file, mode, meta = sys.argv[1:5]
sys.path.insert(0, upstream)

from trafilatura import extract  # noqa: E402
from trafilatura.settings import Extractor  # noqa: E402
from trafilatura.utils import line_processing, trim  # noqa: E402

options = Extractor(
    output_format="txt",
    fast="BENCH_SLOW" not in os.environ,
    dedup=False,
    comments=mode != "out",
    with_metadata=meta == "1",
    date_params={"original_date": True, "extensive_search": True, "max_date": "2026-10-01"},
)
if mode == "heap":
    shim = ctypes.CDLL(None)
    shim.hs_peak.restype = shim.hs_count.restype = ctypes.c_long


def call(data):
    try:
        return extract(data, options=options)
    except Exception:
        return None


for i, path in enumerate(open(list_file, encoding="utf-8").read().splitlines()):
    with open(path, "rb") as f:
        data = f.read()
    if path.endswith(".gz"):
        data = gzip.decompress(data)
    if mode == "time":
        ns = []
        for _ in range(5):
            # lru caches on page strings: runs 2 to 5 would hit what a crawl of distinct pages misses
            trim.cache_clear()
            line_processing.cache_clear()
            start = time.perf_counter_ns()
            text = call(data)
            ns.append(time.perf_counter_ns() - start)
        print(i, sorted(ns)[2], int(text is not None), sep="\t")
    elif mode == "heap":
        shim.hs_reset()
        text = call(data)
        print(i, shim.hs_peak(), shim.hs_count(), int(text is not None), sep="\t")
    elif mode == "rss":
        call(data)
    else:
        with open(f"{sys.argv[5]}/{i}.txt", "w", encoding="utf-8") as f:
            f.write(call(data) or "")

with open("/proc/self/status") as f:
    print("RSS", next(line.split()[1] for line in f if line.startswith("VmHWM")), sep="\t")
