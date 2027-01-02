#!/usr/bin/env bash
# Measure this crate, upstream Python and two other Rust ports (docs/benchmarks.md).
# A -slow contender is the same runner in slow mode and, except python-slow, needs its base name in the
# list, which builds it. BENCH_CONTENDERS replaces the list.
# Usage: tools/bench/run.sh [--all] [runs]   (default: this crate in both modes with each parser, 3 runs, plus
# upstream Python's output, untimed; --all also times Python and adds the other two ports. Needs
# docker, git and unpacked fixtures)
set -euo pipefail

repo=$(cd "$(dirname "$0")/../.." && pwd)
upstream=${TRAFILATURA_UPSTREAM:-$repo/../trafilatura}
contenders="trafilatura-rust trafilatura-rust-rusty_xml trafilatura-rust-slow trafilatura-rust-rusty_xml-slow"
all=
if [ "${1:-}" = --all ]; then
  all=1
  contenders="python python-slow $contenders markusmobius nchapman"
  shift
fi
runs=${1:-3}
contenders=${BENCH_CONTENDERS:-$contenders}

version=$(sed -n '/^\[package.metadata.upstream\]/,$ s/^version = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)
[ -f "$repo/.temp/fixtures/$version/index.json" ] || { echo "unpack the fixtures first: scripts/fixtures.sh" >&2; exit 1; }
commit=$(sed -n '/^\[package.metadata.upstream\]/,$ s/^commit = "\(.*\)"/\1/p' "$repo/Cargo.toml" | head -1)
[ "$(git -C "$upstream" rev-parse HEAD)" = "$commit" ] || { echo "the upstream checkout at $upstream is not at the pinned commit $commit" >&2; exit 1; }

# The other ports, at the revisions docs/benchmarks.md records
fetch() { # name url commit
  local dir=$repo/.temp/bench/ports/$1
  [ -d "$dir/.git" ] || git init -q "$dir"
  git -C "$dir" cat-file -e "$3^{commit}" 2>/dev/null || git -C "$dir" fetch -q --depth 1 "$2" "$3"
  git -C "$dir" checkout -q "$3"
}
if [ -n "$all" ]; then
  fetch markusmobius https://github.com/markusmobius/rust-trafilatura 4b9e36ba108902f60a7221194be543466b36b136
  fetch nchapman https://github.com/nchapman/trafilatura-rs f87bb1d87d3ec8a9e299d60feef4b09e67b71a30
fi

# Git Bash on Windows needs host paths in Windows form and must not rewrite the container paths
host_path() {
  if command -v cygpath >/dev/null; then cygpath -w "$1"; else echo "$1"; fi
}
export MSYS_NO_PATHCONV=1
docker build -q -f "$(host_path "$repo/scripts/measure.Dockerfile")" -t trafilatura-measure "$(host_path "$repo/scripts")" >&2
docker run --rm \
  -v "$(host_path "$repo"):/work" \
  -v "$(host_path "$upstream"):/upstream:ro" \
  -v trafilatura-bench-build:/build \
  -v trafilatura-measure-cargo:/usr/local/cargo/registry \
  -v trafilatura-measure-uv:/root/.cache/uv \
  -e UV_PROJECT_ENVIRONMENT=/tmp/venv -e UV_LINK_MODE=copy -e PYTHONDONTWRITEBYTECODE=1 \
  -w /work trafilatura-measure bash tools/bench/container.sh "$runs" "$contenders"
