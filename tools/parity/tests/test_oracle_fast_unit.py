import os
import subprocess
import sys
from pathlib import Path

import pytest

from parity import generate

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
