# The whole cell of Blood beside the Rust's, each in a workerd of its own with
# the repo's Rust fakes for its vendors: one scenario (s1.mjs…s20.mjs, what
# each drives said in its first line) asked of both over HTTP and sockets, and
# every answer, header, frame and stored row compared, once the names, keys and
# times that differ from run to run are named (both.mjs). The modules the
# build has beside the main one (registry/, search-index/, as into_build.py lays
# them out) are its own; one it has not is the Rust's on both sides.
#
#   W=<an empty work folder> RUST=<cell/build of a Rust build> \
#   BLOOD=<build.py's OUT of cell_main> NODE_MODULES=<the repo's> \
#   bash cell/side/side.sh s1 s2 …
#
# FK_TARGET=<a target folder, kept> builds the fakes once for many runs.
# SHOW=40 shows more differences, RAW=1 keeps serde's words. What was said is in
# $W/{rust,blood}/sN.mjs.txt: `node cell/side/sum.mjs FILE` is a line a step.
# Differences that are none: background order (card.*, git.refresh, meter
# rows, `failures`), rows sorted by a random key, serde's words and columns.
set -eu
: "${W:?}" "${RUST:?}" "${BLOOD:?}" "${NODE_MODULES:?}"; export W RUST BLOOD NODE_MODULES
here=$(cd "$(dirname "$0")" && pwd); mkdir -p "$W"
mkdir -p "$W/fk"; [ -z "${FK_TARGET:-}" ] || { rmdir "$W/fk" 2>/dev/null || true; ln -sfn "$FK_TARGET" "$W/fk"; }
cargo build -q --manifest-path "$here/fk/Cargo.toml" --target-dir "$W/fk"
pids=""; stop() { for p in $pids; do kill "$p" 2>/dev/null || true; done; for p in $pids; do wait "$p" 2>/dev/null || true; done; pids=""; }
trap stop EXIT; differ=0
for s in "$@"; do
  case $s in s20) export AGENTS=1 ;; *) unset AGENTS ;; esac # the platform runs agents
  for side in rust blood; do
    mkdir -p "$W/$side"; rm -f "$W/$side/run.json"
    SIDE=$side node "$here/server.mjs" > "$W/$side/server.log" 2>&1 & pids="$pids $!"
  done
  for side in rust blood; do
    for _ in $(seq 240); do [ -f "$W/$side/run.json" ] && break; sleep 0.5; done
    [ -f "$W/$side/run.json" ] || { cat "$W/$side/server.log"; exit 1; }
  done
  node "$here/both.mjs" "$here/$s.mjs" || differ=1
  stop
done
exit $differ # 1: read what differs
