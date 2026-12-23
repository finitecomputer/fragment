# The whole cell with a Computer in it, Blood's beside the Rust's: cell/side's
# harness (its head says how it compares) over connections, computers and the
# MCP server (c1.mjs, c2.mjs, …).
#
#   W=<a folder that does not exist yet> FK_TARGET=<a target folder, kept> \
#   RUST=<cell/build of a Rust build> BLOOD=<build.py's OUT of cell_main> \
#   BLOOD_COMPUTER=<its OUT of cell_computer> NODE_MODULES=<the repo's> \
#   bash cell_computer/side/side.sh c1 c2 …
#
# Each scenario runs in $W/<scenario>, which must be new: a folder that is
# there is refused, so no run meets another's state and none is cleared.
set -eu
: "${W:?}" "${FK_TARGET:?}" "${RUST:?}" "${BLOOD:?}" "${BLOOD_COMPUTER:?}" "${NODE_MODULES:?}"
export RUST BLOOD BLOOD_COMPUTER NODE_MODULES FK="$FK_TARGET/debug/fk6"
here=$(cd "$(dirname "$0")" && pwd); all=$W
cargo build -q --manifest-path "$here/fk/Cargo.toml" --target-dir "$FK_TARGET"
pids=""; stop() { for p in $pids; do kill "$p" 2>/dev/null || true; done; for p in $pids; do wait "$p" 2>/dev/null || true; done; pids=""; }
trap stop EXIT; differ=0
for s in "$@"; do
  export W="$all/$s"; mkdir -p "$all"; mkdir "$W" # refused if it is there
  for side in rust blood; do
    SIDE=$side node "$here/server.mjs" > "$W/$side.log" 2>&1 & pids="$pids $!"
  done
  for side in rust blood; do
    for _ in $(seq 240); do [ -f "$W/$side/run.json" ] && break; sleep 0.5; done
    [ -f "$W/$side/run.json" ] || { cat "$W/$side.log"; exit 1; }
  done
  node "$here/../../cell/side/both.mjs" "$here/$s.mjs" || differ=1
  stop
done
exit $differ # 1: read what differs
