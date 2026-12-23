# The routes of slice 5 beside the Rust's, both builds in one workerd of
# their own each, step by step: answers, headers, logs, alarms, calls out and
# stored rows.
#
#   RUST=<cell/build of a Rust build> BLOOD=<build.py's OUT> \
#   NODE_MODULES=<the repo's node_modules> [W=<work folder>] \
#   bash cell/side5/run.sh f-shell f-share f-move f-rest f-site f-db
#
# BLOOD is built with --names (worker/build.py, or into_build.py): the shims
# leave out the one random draw no Rust makes by the function it is in, so with
# a release build every id after it differs (761 steps on 2026-12-23).
#
# f-*: the whole Worker (BLOOD of cell_main): the shell and its files, the
# share sheet and invites, a move to its end, the levers with the Vault, an
# export and a wipe (ONLY=levers,vault,export,wipe), an app's site, its tables.
# vault, list, exports, migrations: one object, its neighbours scripted. BLOOD
# is then a build of the three objects alone: copy objects/ to blood/cell_mine
# (drop the .txt), `hub ws cell cell_mine`, and
# `python3 worker/build.py cell_mine cell_mine/worker.json OUT --names`.
#
# VARS='{"NAME":"value"}' adds to the Worker's configuration, CUTOFF=1 (of
# migrations) and NO_LEVERS=1, SHARING=members (of list) change theirs. WORDS=230 prints a line
# a step, SHOW=n more differences, FULL=1 whole ones. What was said is in
# $W/NAME.txt; other.py leaves out what is only serde's words for a wrong body.
# Ids and nonces come from one seeded stream an isolate: on a Mac under heavy
# load, background work can draw from it in another order, and every id and
# revision after that differs (once seen, in f-rest). Run it again.
set -eu
: "${RUST:?}" "${BLOOD:?}" "${NODE_MODULES:?}"; export NODE_MODULES
here=$(cd "$(dirname "$0")" && pwd); W=${W:-$(mktemp -d)}; mkdir -p "$W"
REPO=$(cd "$here/../../.." && pwd); ASSETS=${ASSETS:-$RUST/assets}; FAKES=$W/fk/debug/side-fakes; export REPO ASSETS FAKES
cargo build -q --manifest-path "$here/fk/Cargo.toml" --target-dir "$W/fk"
for s in "$@"; do
  node "$here/$s.mjs" "$RUST" "$BLOOD" > "$W/$s.txt" 2>&1 || echo "$s: exit $?"
  echo "$s: $(grep compared "$W/$s.txt" | tail -1); $(python3 "$here/other.py" "$W/$s.txt" | head -1) ($W/$s.txt)"
done
