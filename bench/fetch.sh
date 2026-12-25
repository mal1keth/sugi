#!/bin/bash
# Puts the public benchmark graphs and the synthetic ones into $SUGI_BENCH.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
mkdir -p "${SUGI_BENCH:=$HOME/sugi-bench}"/{raw,graphs,gen}
cd "$SUGI_BENCH"

clone() { [ -d "raw/$1" ] || git clone -q --depth 1 "https://gist.github.com/$1.git" "raw/$1"; }
index=6c6fc714fb60229ceded53025f1c67fe
clone $index
for id in $(grep -ohE 'steveroush/[0-9a-f]{32}' raw/$index/*.md | cut -d/ -f2 | sort -u); do
  clone "$id"
done
cp raw/*/*.gv graphs/
# We draw every edge on its own, so Graphviz must too.
sed -i -E 's/^(\s*)concentrate=true/\1concentrate=false/' graphs/*.gv

for kind in rand tree pref; do
  for n in 500 1000 2000; do python3 "$here/gen.py" $kind $n 1 > gen/${kind}_$n.gv; done
done
ls graphs gen | grep -c '\.gv$'
