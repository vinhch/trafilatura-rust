import sys
from importlib.abc import MetaPathFinder
from importlib.machinery import PathFinder, SourceFileLoader
from importlib.util import decode_source

# Fixed "now" for date extraction (htmldate max_date); written into index.json. The crate takes it per call as `Call::max_date`.
MAX_DATE = "2026-10-01"


def page_id(source: str) -> str:
    """File-name id of a corpus page: the source path with `/` as `__`, non-ASCII bytes as `%XX`.

    ASCII only because bsdtar on Windows writes names through the ANSI code page and turns `ł`
    into `l`, which would detach the unpacked page files from index.json.
    """
    return "".join(c if c.isascii() and c != "%" else "".join(f"%{b:02X}" for b in c.encode()) for c in source.replace("/", "__"))


def import_path(upstream_root):
    """Put the upstream checkout on sys.path and make `importlib.metadata.version("trafilatura")` work.

    Upstream's xml.py reads its own version from installed metadata at import and writes it into every TEI
    output. A fresh clone has none, and a checkout moved between releases keeps the `trafilatura.egg-info` of
    the release it was built at, so a throwaway dist-info with the version from `trafilatura/__init__.py`
    stands in whenever the metadata is missing or differs from the source.
    It also installs the source rewrites of `apply_deviations`, so it must run before upstream is imported.
    """
    import re
    import tempfile
    from importlib.metadata import PackageNotFoundError, version
    from pathlib import Path

    root = Path(upstream_root)
    sys.path.insert(0, str(root))
    found = re.search(r'^__version__\s*=\s*"([^"]+)"', (root / "trafilatura" / "__init__.py").read_text(encoding="utf-8"), re.M)
    if found is None:
        raise SystemExit(f"no __version__ in {root / 'trafilatura' / '__init__.py'}")
    try:
        stale = version("trafilatura") != found.group(1)
    except PackageNotFoundError:
        stale = True
    if stale:
        dist_info = Path(tempfile.mkdtemp(prefix="parity-meta-")) / "trafilatura.dist-info"
        dist_info.mkdir()
        (dist_info / "METADATA").write_text(f"Metadata-Version: 2.1\nName: trafilatura\nVersion: {found.group(1)}\n", encoding="utf-8")
        sys.path.insert(0, str(dist_info.parent))
    apply_deviations()


# D-41: handle_paragraphs collects its walk before the strips in the loop can end it
# The comment line tells this loop apart from the other `element.iter("*")` loop of the file.
D41_LIVE = 'for child in element.iter("*"):\n        # todo: act on spacing here?'
D41_COLLECTED = 'for child in list(element.iter("*")):\n        # todo: act on spacing here?'


def rewrite_main_extractor(source):
    """`source` of upstream's main_extractor.py with the deviations applied; fails unless each line is there once."""
    if source.count(D41_LIVE) != 1:
        raise SystemExit("D-41: handle_paragraphs no longer has the walk this deviation rewrites")
    return source.replace(D41_LIVE, D41_COLLECTED)


class _DeviationLoader(SourceFileLoader):
    """Compiles upstream's main_extractor.py with the deviations applied, never from a cached .pyc."""

    def get_code(self, fullname):
        source = rewrite_main_extractor(decode_source(self.get_data(self.path)))
        return compile(source, self.path, "exec", dont_inherit=True)


class _DeviationFinder(MetaPathFinder):
    def find_spec(self, fullname, path, target=None):
        if fullname != "trafilatura.main_extractor":
            return None
        spec = PathFinder.find_spec(fullname, path)
        if spec is not None:
            spec.loader = _DeviationLoader(fullname, spec.origin)
        return spec


def apply_deviations():
    """Rewrite the upstream functions the crate fixes on purpose, so every oracle value is the crate's target.

    The rewrite happens when upstream is imported, and fails when the line it replaces is gone: the sync then
    drops or rewrites the deviation.
    """
    if not any(isinstance(finder, _DeviationFinder) for finder in sys.meta_path):
        sys.meta_path.insert(0, _DeviationFinder())
