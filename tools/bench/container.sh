#!/bin/bash
# Runs inside the measure container (run.sh starts it): repo at /work, upstream at /upstream.
# args: <number of runs> <contenders>
set -euo pipefail
runs=$1
B=/work/tools/bench
R=/work/.temp/bench/results
CONTENDERS=$2
rm -rf "$R"
mkdir -p "$R"

cp /work/Cargo.lock $B/runner/trafilatura-rust/Cargo.lock
for n in $CONTENDERS; do
  case $n in python* | *-slow) continue ;; esac
  dir=$n
  flags=--locked
  # the copied root lock does not list the runner yet, so cargo has to add it
  [ $n = trafilatura-rust ] && flags=
  # the same runner, built with the other parser
  [ $n = trafilatura-rust-rusty_xml ] && dir=trafilatura-rust flags="--features rusty_xml"
  cargo build -q --release $flags --manifest-path $B/runner/$dir/Cargo.toml --target-dir /build/$n
  find /build/$n/release -maxdepth 1 -type f -executable -name 'runner-*' -exec cp {} /tmp/$n \;
done
gcc -O2 -shared -fPIC -o /tmp/heapshim.so $B/heapshim.c
uv sync -q --frozen --no-dev --directory /work/tools/parity

FIXTURES=/work/.temp/fixtures/$(python3 -c 'import tomllib;print(tomllib.load(open("/work/Cargo.toml","rb"))["package"]["metadata"]["upstream"]["version"])')
[ -f $FIXTURES/index.json ] || { echo "unpack the fixtures of the pinned release first: scripts/fixtures.sh" >&2; exit 1; }
python3 -c 'import json,sys
for p in json.load(open(sys.argv[1]))["pages"]: print("/upstream/" + p["source"])' $FIXTURES/index.json >$R/list.txt
: >$R/empty.txt
# the largest page on its own
python3 -c 'import os,sys;print(max(open(sys.argv[1]).read().splitlines(),key=os.path.getsize))' $R/list.txt >$R/largest.txt

run() { # name list mode meta [out]
  local slow=()
  [ "${1%-slow}" = "$1" ] || slow=(BENCH_SLOW=1)
  if [ "${1%-slow}" = python ]; then
    env "${slow[@]}" $UV_PROJECT_ENVIRONMENT/bin/python $B/runner.py /upstream "${@:2}"
  else
    env "${slow[@]}" "/tmp/${1%-slow}" "${@:2}"
  fi
}

for k in $(seq $runs); do
  mkdir -p $R/run$k
  # two rounds in rotated order, so drift on the host does not land on one side
  for round in 1 2; do
    order=$CONTENDERS
    [ $round = 2 ] && order=$(tr " " "\n" <<<"$CONTENDERS" | tac)
    for n in $order; do
      for meta in 0 1; do
        echo "run $k round $round: time $n meta=$meta" >&2
        run $n $R/list.txt time $meta >$R/run$k/time-$n-$meta-$round.tsv
      done
    done
  done
  for n in $CONTENDERS; do
    for meta in 0 1; do
      for l in empty list largest; do
        run $n $R/$l.txt rss $meta >$R/run$k/rss-$n-$meta-$l.tsv
      done
    done
  done
done

# heap and output do not vary between runs
for n in $CONTENDERS; do
  echo "heap and output: $n" >&2
  for meta in 0 1; do
    if [ ${n%-slow} = python ]; then
      LD_PRELOAD=/tmp/heapshim.so PYTHONMALLOC=malloc run $n $R/list.txt heap $meta >$R/heap-$n-$meta.tsv
    else
      LD_PRELOAD=/tmp/heapshim.so run $n $R/list.txt heap $meta >$R/heap-$n-$meta.tsv
    fi
  done
  mkdir -p $R/out-$n
  run $n $R/list.txt out 0 $R/out-$n >/dev/null
done
# the report compares every output with upstream's, timed or not
for n in python python-slow; do
  [ -d $R/out-$n ] && continue
  echo "output: $n" >&2
  mkdir -p $R/out-$n
  run $n $R/list.txt out 0 $R/out-$n >/dev/null
done

python3 $B/report.py /work /upstream $FIXTURES
