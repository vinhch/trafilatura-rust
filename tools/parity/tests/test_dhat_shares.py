import json

import pytest

from parity import dhat_shares
from parity.dhat_shares import MissingFrame

COPY = "trafilatura_rust::dom::Tree::copy"


def _frame(name, n=1):
    return f"0x{n:x}: {name} (src/lib.rs:{n}:5)"


def _profile(path, names, points):
    "A dhat file: `names` is the frame table after [root]; each point is (tbk, gb, [indexes into `names`])."
    ftbl = ["[root]", *(_frame(name, n + 1) for n, name in enumerate(names))]
    pps = [{"tb": tbk * 8, "tbk": tbk, "gb": gb, "gbk": 1, "fs": [1 + i for i in frames]} for tbk, gb, frames in points]
    path.write_text(json.dumps({"dhatFileVersion": 2, "mode": "rust-heap", "ftbl": ftbl, "pps": pps}))
    return path


def test_share_by_frame(tmp_path):
    profile = _profile(
        tmp_path / "p.json",
        [COPY, "alloc::vec::Vec::push", "trafilatura_rust::dom::Tree::new"],
        [(30, 300, [1, 0]), (50, 100, [1]), (20, 600, [2])],
    )
    result = dhat_shares.shares(profile, {"tree_copy": COPY, "arena": "trafilatura_rust::dom::Tree::new"})
    assert result == {
        "tree_copy": {"blocks_share": 0.3, "peak_share": 0.3, "blocks": 30},
        "arena": {"blocks_share": 0.2, "peak_share": 0.6, "blocks": 20},
    }


def test_frame_absent_is_zero_share(tmp_path):
    profile = _profile(tmp_path / "p.json", ["alloc::vec::Vec::push"], [(10, 100, [0])])
    assert dhat_shares.shares(profile, {"tree_copy": COPY}) == {"tree_copy": {"blocks_share": 0.0, "peak_share": 0.0, "blocks": 0}}


def test_trim_matches_exactly(tmp_path):
    trim = "trafilatura_rust::utils::text::trim"
    profile = _profile(
        tmp_path / "p.json",
        [trim, "trafilatura_rust::utils::text::trim_lines", "trafilatura_rust::utils::text::trim_all"],
        [(4, 40, [0]), (6, 60, [1]), (10, 0, [2])],
    )
    assert dhat_shares.shares(profile, {"trim": trim})["trim"]["blocks"] == 4


def test_v0_frame_matches(tmp_path):
    profile = _profile(
        tmp_path / "p.json",
        ["<trafilatura_rust::dom::Tree>::copy::h0123456789abcdef", "<regex::Regex>::new", "<regex::Regex>::new::h0123456789abcdef"],
        [(7, 70, [0]), (3, 30, [1]), (2, 20, [2])],
    )
    result = dhat_shares.shares(profile, {"tree_copy": COPY, "arena": "trafilatura_rust::dom::Tree::new"})
    assert result["tree_copy"]["blocks"] == 7
    assert result["arena"]["blocks"] == 0


def _sample_dir(tmp_path, copy_blocks, sample=("a",), profiled=("a",)):
    names = [COPY, "trafilatura_rust::dom::parse::builder::Builder::add_text", "trafilatura_rust::dom::Tree::new"]
    for page in profiled:
        _profile(tmp_path / f"{page}-extract.json", names, [(copy_blocks, 8, [0]), (5, 8, [1]), (5, 8, [2])])
    (tmp_path / "pages.json").write_text(json.dumps({"sample": list(sample), "pages": list(profiled)}))
    return tmp_path


def test_expected_nonzero_raises(tmp_path):
    with pytest.raises(MissingFrame, match="tree_copy"):
        dhat_shares.build(_sample_dir(tmp_path, copy_blocks=0))


def test_expected_nonzero_skipped_when_the_sample_is_partial(tmp_path):
    result = dhat_shares.build(_sample_dir(tmp_path, copy_blocks=0, sample=("a", "b")))
    assert result["sums"]["extract"]["tree_copy"]["blocks"] == 0


def test_build_sums_runs_over_profiles(tmp_path):
    directory = _sample_dir(tmp_path, copy_blocks=10, sample=("a", "b"), profiled=("a", "b"))
    result = dhat_shares.build(directory)
    assert result["sums"]["extract"]["tree_copy"] == {"blocks_share": 0.5, "peak_share": 1 / 3, "blocks": 20}
    assert sorted(result["profiles"]) == ["a-extract", "b-extract"]
