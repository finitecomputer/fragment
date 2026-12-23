#!/usr/bin/env bash
# Builds Blood's ledger and search index and runs them beside the Rust's own
# Wasm, each in a workerd of the repo's pinned version, on free ports: one
# seeded scenario to both, and every answer, header, stored row, alarm, log
# line and word to the person's list compared. Exits non-zero on a
# difference.
#
#   RUST_OUT=…/cell/build bash blood/cell_sides/test.sh [node --test's options]
#
# RUST_OUT      the Rust release's modules (`cargo xtask build --dev` or
#               `e2e --build-only`, made on Boat): its index.js and
#               index_bg.wasm, and search-index/ with its own two
# STEPS, SEEDS  how many calls a scenario makes (1500), and of which seeds (1)
# SHOW=1        prints how often each route answered what
# NODE_MODULES  the repo's node_modules, where it is not in this checkout or
#               the one its worktrees come from
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood=$(dirname "$here")
if [ -z "${NODE_MODULES:-}" ]; then
  for root in "$blood/.." "$(cd "$blood" && dirname "$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null || echo /none/x)")" "$HOME/Projects/fragment"; do
    if [ -d "$root/node_modules/miniflare" ]; then NODE_MODULES=$(cd "$root/node_modules" && pwd); break; fi
  done
fi
[ -d "${NODE_MODULES:-}/miniflare" ] || { echo "test.sh: no node_modules with miniflare; set NODE_MODULES" >&2; exit 2; }
[ -f "${RUST_OUT:-}/index_bg.wasm" ] && [ -f "$RUST_OUT/search-index/index_bg.wasm" ] || { echo "test.sh: set RUST_OUT to a Rust cell/build" >&2; exit 2; }
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
export NODE_MODULES RUST_OUT WORKER_OUT="$out"
python3 "$blood/worker/build.py" "$here" "$here/worker.json" "$out" --names
node --test "$@" "$here/test/sides.test.mjs"
