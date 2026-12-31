#!/usr/bin/env bash
#
# Measure the parity corpus: time (5-run median) and heap per page. The Rust side covers decode, parse and
# extraction of every page plus the synthetic pages; the Python side times decode + parse and extraction.
# The Rust targets write .temp/measure/<version>-rust-time.json and <version>-rust-heap.json (and
# -synthetic.json files), the Python side <version>-python.json; --merge writes <version>-rust.json and the
# merged <version>.json and prints a Markdown table. Needs the fixtures (scripts/fixtures.sh): their
# index.json lists the pages. Run it by hand; the numbers depend on the machine. The Rust targets take about
# 5 minutes and need about 1 GB of heap for the synthetic pages.
set -euo pipefail

readonly script_name="measure.sh"
readonly docker_image="trafilatura-measure"
# Pages listed one per line in the table when --only is used; without it, totals only
readonly table_rows=15

usage() {
  cat <<EOF
Usage: scripts/$script_name [--upstream PATH] [--docker] [--only SUBSTRING] [--threads-native] [--callgrind] [--dhat] [--optin] [--arena] [--rusty-xml]

Runs tests/measure_time.rs and tests/measure_heap.rs (release build, features __internals and decompress; two binaries,
because the dhat allocator of the heap one would slow the timings), then tools/parity (parity.measure) against
the upstream checkout at PATH, then merges both into .temp/measure/<version>.json. The Python side runs
in the same place as the Rust side: natively on Linux, in one Linux container (scripts/measure.Dockerfile)
elsewhere, so both sides always share a system. Absolute numbers still depend on the machine.

  --upstream PATH  Upstream git checkout. Default: \$TRAFILATURA_UPSTREAM, else ../trafilatura.
  --docker         Run both sides in the container even on Linux. On a Linux host the container runs as root, so
                   it leaves the .temp/measure outputs owned by root.
  --only SUBSTRING Keep pages whose upstream path contains SUBSTRING.
  --threads-native Run only tests/measure_threads.rs, natively: no Python side, no merge, and never in the
                   container, even off Linux or with --docker. Writes .temp/measure/<version>-rust-threads.json.
                   Cannot be combined with --only.
  --callgrind      Run only tests/measure_ir.rs under valgrind --tool=callgrind, always in the container, with no
                   Python side and no merge. One dump per extraction goes to .temp/measure/callgrind/callgrind.out.*
                   (cleared first) and the list of calls, in dump order, to .temp/measure/<version>-rust-ir-pages.json;
                   parity.measure_ir then writes the per-page counts to .temp/measure/<version>-rust-ir.json.
                   --only takes synthetic:<name> to run one synthetic page, or group:short_txt / group:non_latin / group:small_input to
                   run that page group. The release build keeps line tables.
  --dhat           Run only tests/measure_heap.rs with one dhat profile per profiled call, always in the container,
                   with no time or heap file, no Python side and no merge. Needs --only. The profiles go to
                   .temp/measure/dhat/<slug of --only>/ (that folder is cleared first; the slug replaces each
                   character outside A-Za-z0-9._ with _) and parity.dhat_shares writes the frame shares to
                   .temp/measure/dhat/<slug>-shares.json. --only takes @sample, group:short_txt, group:non_latin, group:small_input,
                   or a substring of the page source.
  --optin          Run only tests/measure_heap.rs with TRAFILATURA_MEASURE_OPTIN=1: the opt-in sets meta_txt,
                   links_html, tei and xml, with a digest each, go to .temp/measure/<version>-rust-heap-optin.json
                   (cleared first); no time file is touched, and there is no Python side and no merge. Compare two
                   such runs with python -m parity.measure --compare-optin DIR (DIR/base and DIR/head each hold
                   the file).
  --arena         Run only tests/measure_arena.rs, always in the container, with no Python side and no merge: the
                   size of a DOM node, nodes per input byte over the corpus and the arena reallocations of a parse go
                   to .temp/measure/<version>-rust-arena.json (cleared first). No time or heap file is touched.
                   Cannot be combined with --only.
  --rusty-xml      Run the Rust side under Parser::RustyXml (feature rusty_xml), with no Python side and no
                   merge: the files are .temp/measure/<version>-rusty_xml-*.json and the default parser's stay as
                   they are. Goes alone or with --dhat (its folder ends in -rusty_xml) or --optin.
  -h, --help       Show this message.
EOF
}

fail() {
  echo "$script_name: $*" >&2
  exit 1
}

repo_root="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
upstream="${TRAFILATURA_UPSTREAM:-$repo_root/../trafilatura}"
use_docker=false
threads_native=false
callgrind=false
dhat=false
optin=false
arena=false
rusty=false
only=""
while [ "$#" -gt 0 ]; do
  case "$1" in
    -h | --help)
      usage
      exit 0
      ;;
    --upstream)
      [ "$#" -ge 2 ] || fail "--upstream needs a value"
      upstream="$2"
      shift
      ;;
    --docker)
      use_docker=true
      ;;
    --only)
      [ "$#" -ge 2 ] || fail "--only needs a value"
      only="$2"
      shift
      ;;
    --threads-native)
      threads_native=true
      ;;
    --callgrind)
      callgrind=true
      ;;
    --dhat)
      dhat=true
      ;;
    --optin)
      optin=true
      ;;
    --arena)
      arena=true
      ;;
    --rusty-xml)
      rusty=true
      ;;
    *)
      fail "unknown argument: $1"
      ;;
  esac
  shift
done

if [ "$threads_native" = true ] && [ -n "$only" ]; then
  fail "--threads-native measures the corpus sample only; it cannot take --only"
fi
modes=0
for mode in "$callgrind" "$dhat" "$optin" "$arena" "$threads_native"; do
  [ "$mode" = true ] && modes=$((modes + 1))
done
if [ "$modes" -gt 1 ]; then
  fail "--callgrind, --dhat, --optin, --arena and --threads-native each run one target; pick one"
fi
if [ "$arena" = true ] && [ -n "$only" ]; then
  fail "--arena measures the whole corpus; it cannot take --only"
fi
if [ "$dhat" = true ] && [ -z "$only" ]; then
  fail "--dhat needs --only: it writes one profile per profiled call"
fi
if [ "$rusty" = true ] && { [ "$callgrind" = true ] || [ "$arena" = true ] || [ "$threads_native" = true ]; }; then
  fail "--rusty-xml measures time and heap; it goes alone or with --dhat or --optin"
fi
case "$only" in
  group:*)
    if [ "$callgrind" != true ] && [ "$dhat" != true ]; then
      fail "--only $only: group selections are accepted by --dhat and --callgrind only"
    fi
    ;;
esac

cd "$repo_root"
[ -f "$upstream/trafilatura/utils.py" ] || fail "$upstream is not an upstream trafilatura checkout"
upstream="$(cd "$upstream" && pwd)"
mkdir -p .temp/measure

# The tree the numbers come from, for parity.measure --check-digests --tree; set before the thread-scaling run and the container branch.
# The script runs again inside Docker, the only place a forwarded value is trusted: on the host an inherited
# value may come from an older tree
tree_id() {
  local id status
  id="$(git rev-parse 'HEAD^{tree}')" || return 1
  status="$(git status --porcelain --untracked-files=no)" || return 1
  [ -z "$status" ] || id="$id-dirty"
  echo "$id"
}
if [ "${TRAFILATURA_MEASURE_RUNTIME:-}" != docker ]; then
  TRAFILATURA_MEASURE_TREE="$(tree_id)" || fail 'cannot read the git tree id'
fi
export TRAFILATURA_MEASURE_TREE
# Thread scaling runs here, before the container branch: it is never re-run in Docker
if [ "$threads_native" = true ]; then
  echo "== Rust: thread scaling over the corpus sample (native) ==" >&2
  TRAFILATURA_UPSTREAM="$upstream" TRAFILATURA_MEASURE=1 \
    cargo test --locked --release --features __internals,decompress --test measure_threads -- --nocapture >&2
  exit 0
fi

mode_args=()
[ "$callgrind" = true ] && mode_args+=(--callgrind)
[ "$dhat" = true ] && mode_args+=(--dhat)
[ "$optin" = true ] && mode_args+=(--optin)
[ "$arena" = true ] && mode_args+=(--arena)
[ "$optin" = true ] && export TRAFILATURA_MEASURE_OPTIN=1
# Set from the flag alone: an inherited value would put a default run under another parser
features=__internals,decompress
export TRAFILATURA_MEASURE_PARSER=
if [ "$rusty" = true ]; then
  mode_args+=(--rusty-xml)
  features="$features,rusty_xml"
  export TRAFILATURA_MEASURE_PARSER=rusty_xml
fi
only_args=()
rows=""
if [ -n "$only" ]; then
  only_args=(--only "$only")
  rows="$table_rows"
fi

# Off Linux the container runs this script again (as Linux, without --docker): one code path for both.
# --callgrind always takes the container, which has valgrind, --dhat too, so its frames are Linux's, and --arena
# too, so its sizes are Linux's;
# inside it the runtime variable stops the loop.
if [ "$use_docker" = true ] || { { [ "$callgrind" = true ] || [ "$dhat" = true ] || [ "$arena" = true ]; } && [ "${TRAFILATURA_MEASURE_RUNTIME:-}" != docker ]; } || [ "$(uname -s)" != "Linux" ]; then
  command -v docker >/dev/null || fail "docker is required on this platform (or run on Linux)"
  # Git Bash on Windows needs host paths in Windows form and must not rewrite the container paths
  host_path() {
    if command -v cygpath >/dev/null; then cygpath -w "$1"; else echo "$1"; fi
  }
  export MSYS_NO_PATHCONV=1
  docker build -f "$(host_path "$repo_root/scripts/measure.Dockerfile")" -t "$docker_image" "$(host_path "$repo_root/scripts")" >&2
  # The target dir, cargo registry and uv cache live in named volumes: they survive --rm and keep a Linux
  # target dir out of the host checkout
  exec docker run --rm \
    -v "$(host_path "$repo_root"):/work" \
    -v "$(host_path "$upstream"):/upstream:ro" \
    -v trafilatura-measure-target:/work/target \
    -v trafilatura-measure-cargo:/usr/local/cargo/registry \
    -v trafilatura-measure-uv:/root/.cache/uv \
    -e TRAFILATURA_MEASURE_RUNTIME=docker -e TRAFILATURA_UPSTREAM=/upstream -e TRAFILATURA_MEASURE_DHAT -e TRAFILATURA_MEASURE_OPTIN -e TRAFILATURA_MEASURE_TREE -e CARGO_PROFILE_RELEASE_CODEGEN_UNITS -e CARGO_PROFILE_RELEASE_LTO \
    -e UV_PROJECT_ENVIRONMENT=/tmp/venv -e UV_LINK_MODE=copy -e PYTHONDONTWRITEBYTECODE=1 \
    -w /work "$docker_image" \
    scripts/measure.sh ${mode_args[@]+"${mode_args[@]}"} ${only_args[@]+"${only_args[@]}"}
fi

if [ "$callgrind" = true ]; then
  echo "== Rust: instruction counts per page (callgrind) ==" >&2
  rm -rf .temp/measure/callgrind
  rm -f .temp/measure/*-rust-ir-pages.json .temp/measure/*-rust-ir.json
  mkdir -p .temp/measure/callgrind
  # Line tables only: callgrind attributes costs to source lines without a full debug build
  build_log="$(CARGO_PROFILE_RELEASE_DEBUG=line-tables-only TRAFILATURA_UPSTREAM="$upstream" \
    cargo test --locked --release --features __internals,decompress --test measure_ir --no-run 2>&1)" || {
    echo "$build_log" >&2
    fail "building measure_ir failed"
  }
  binary="$(echo "$build_log" | sed -n 's/.*Executable tests\/measure_ir\.rs (\(.*\))$/\1/p')"
  [ -x "$binary" ] || fail "cargo did not report the measure_ir executable"
  # Collection starts inside measured_page and each return dumps, so a dump holds one call. --dump-after
  # takes the demangled name whole: a wildcard pattern never fires.
  TRAFILATURA_UPSTREAM="$upstream" TRAFILATURA_MEASURE=1 TRAFILATURA_MEASURE_ONLY="$only" \
    valgrind --tool=callgrind --collect-atstart=no --toggle-collect='*measured_page*' \
    --dump-after=measure_ir::measured_page --callgrind-out-file=.temp/measure/callgrind/callgrind.out.%p "$binary" >&2 \
    || fail "valgrind run of measure_ir failed"
  pages_files=(.temp/measure/*-rust-ir-pages.json)
  [ "${#pages_files[@]}" -eq 1 ] && [ -f "${pages_files[0]}" ] || fail "expected one .temp/measure/*-rust-ir-pages.json, found ${#pages_files[@]}"
  exec uv run --frozen --no-dev --directory tools/parity python -m parity.measure_ir \
    --dumps "$repo_root/.temp/measure/callgrind" --manifest "$repo_root/${pages_files[0]}" \
    --out "$repo_root/${pages_files[0]%-pages.json}.json"
fi

if [ "$dhat" = true ]; then
  echo "== Rust: dhat profiles of --only $only ==" >&2
  slug="${only//[^A-Za-z0-9._]/_}"
  [ "$rusty" = true ] && slug="$slug-rusty_xml"
  profiles=".temp/measure/dhat/$slug"
  rm -rf "$profiles"
  mkdir -p "$profiles"
  # Limited debug info gives each frame its whole path (line tables alone leave bare names such as `copy`);
  # the profiler keeps untrimmed backtraces
  CARGO_PROFILE_RELEASE_DEBUG=limited TRAFILATURA_UPSTREAM="$upstream" TRAFILATURA_MEASURE=1 \
    TRAFILATURA_MEASURE_ONLY="$only" TRAFILATURA_MEASURE_DHAT=1 TRAFILATURA_MEASURE_DHAT_DIR="$profiles" \
    cargo test --locked --release --features "$features" --test measure_heap -- --nocapture >&2 \
    || fail "the dhat run of measure_heap failed"
  exec uv run --frozen --no-dev --directory tools/parity python -m parity.dhat_shares \
    --profiles "$repo_root/$profiles" --out "$repo_root/.temp/measure/dhat/$slug-shares.json"
fi

if [ "$optin" = true ]; then
  echo "== Rust: opt-in heap sets ==" >&2
  [ "$rusty" = true ] || rm -f .temp/measure/*-rust-heap-optin*.json
  TRAFILATURA_UPSTREAM="$upstream" TRAFILATURA_MEASURE=1 TRAFILATURA_MEASURE_ONLY="$only" \
    cargo test --locked --release --features "$features" --test measure_heap -- --nocapture >&2 \
    || fail "the opt-in run of measure_heap failed"
  exit 0
fi

if [ "$arena" = true ]; then
  echo "== Rust: arena facts of the DOM ==" >&2
  rm -f .temp/measure/*-rust-arena.json
  TRAFILATURA_UPSTREAM="$upstream" TRAFILATURA_MEASURE=1 \
    cargo test --locked --release --features __internals,decompress --test measure_arena -- --nocapture >&2 \
    || fail "the run of measure_arena failed"
  exit 0
fi

echo "== Rust: load_html and extract over the corpus (time, then heap) ==" >&2
# A partial run must not leave the last full run's time files for --check-digests to compare
[ "$rusty" = true ] || rm -f .temp/measure/*-rust-time*.json
TRAFILATURA_UPSTREAM="$upstream" TRAFILATURA_MEASURE=1 TRAFILATURA_MEASURE_ONLY="$only" \
  cargo test --locked --release --features "$features" --test measure_time --test measure_heap -- --nocapture >&2
# Upstream has one parser: nothing to set the rusty_xml figures against
[ "$rusty" = true ] && exit 0

echo "== Python: upstream load_html and extract ==" >&2
uv run --frozen --no-dev --directory tools/parity python -m parity.measure \
  --upstream "$upstream" --out "$repo_root/.temp/measure" ${only_args[@]+"${only_args[@]}"}
exec uv run --frozen --no-dev --directory tools/parity python -m parity.measure \
  --merge --out "$repo_root/.temp/measure" --rows "${rows:-0}"
