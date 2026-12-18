import os
import subprocess
import sys
import types
from pathlib import Path

import pytest

from parity import generate, oracle_fast_unit

PARITY_DIR = Path(__file__).resolve().parents[1]
REPO_ROOT = PARITY_DIR.parents[1]
# The prelude of scripts/oracle.sh
PRELUDE = """import os, pathlib
from parity import import_path
from parity.generate import check_pin
_root = pathlib.Path(os.environ["TRAFILATURA_UPSTREAM"])
check_pin(_root)
import_path(_root)
"""


def _upstream_root() -> Path:
    # Not imported from test_parity: importing it exits the run when the checkout is absent
    path = Path(os.environ.get("TRAFILATURA_UPSTREAM") or REPO_ROOT / ".." / "trafilatura").resolve()
    if not (path / "trafilatura" / "utils.py").is_file():
        pytest.exit(
            f"upstream trafilatura checkout not found at {path}; set TRAFILATURA_UPSTREAM or clone it at ../trafilatura",
            returncode=2,
        )
    return path


def test_generated_file_matches_oracle():
    try:
        generate.check_libxml2()
    except SystemExit as exit_:
        message = str(exit_)
        if os.environ.get("CI"):
            pytest.fail(message)
        pytest.skip(message)
    result = subprocess.run(
        [sys.executable, "-c", PRELUDE + "from parity.oracle_fast_unit import main; main()"],
        cwd=PARITY_DIR,
        env={**os.environ, "TRAFILATURA_UPSTREAM": str(_upstream_root())},
        capture_output=True,
        text=True,
        encoding="utf-8",
        check=False,
    )
    assert result.returncode == 0, result.stderr
    expected = (REPO_ROOT / "tests" / "unit_tests" / "oracle_fast_cases.rs").read_text(encoding="utf-8")
    assert result.stdout == expected


class _Module:
    """A stand-in for an upstream test module whose entry points record the keyword arguments they receive."""

    def __init__(self, *names):
        self.seen = {}
        for name in names:
            setattr(self, name, self._recorder(name))

    def _recorder(self, name):
        def entry(*args, **kwargs):
            self.seen[name] = kwargs
            return name

        return entry


def test_file_cases_force_fast_on_every_extraction_entry_point():
    module = _Module("extract", "bare_extraction", "extract_with_metadata")
    oracle_fast_unit._force_fast(module, ("extract", "bare_extraction", "extract_with_metadata"))
    for name in ("extract", "bare_extraction", "extract_with_metadata"):
        assert getattr(module, name)("<html/>", fast=False) == name
        assert module.seen[name] == {"fast": True}


def test_file_cases_wrap_only_the_names_a_module_defines():
    module = _Module("extract")
    oracle_fast_unit._force_fast(module, ("extract", "bare_extraction", "extract_with_metadata"))
    module.extract("<html/>")
    assert module.seen == {"extract": {"fast": True}}
    assert not hasattr(module, "bare_extraction")


def test_file_cases_force_fast_on_a_copy_of_passed_options():
    module = _Module("extract")
    oracle_fast_unit._force_fast(module, ("extract",))
    options = types.SimpleNamespace(fast=False)
    module.extract("<html/>", options=options)
    seen = module.seen["extract"]
    assert seen["options"].fast is True
    assert seen["options"] is not options
    assert options.fast is False
    assert "fast" not in seen


def test_render_file_cases_names_file_and_case():
    text = oracle_fast_unit.render_file_cases(
        [("a_tests.py", "test_one", "PASS test_one {}"), ("b_tests.py", "test_two", "FAIL x")]
    )
    lines = text.splitlines()
    assert "pub(crate) struct FileCase {" in lines
    assert "pub(crate) const FILE_CASES: &[FileCase] = &[" in lines
    rows = [line for line in lines if line.startswith("    FileCase {")]
    assert rows == [
        '    FileCase { file: "a_tests.py", name: "test_one", output: "PASS test_one {}" },',
        '    FileCase { file: "b_tests.py", name: "test_two", output: "FAIL x" },',
    ]
