#!/usr/bin/env bash
# Builds the health build and runs it in the repo's pinned workerd, on a free
# port; it stops only what it started. Exits non-zero on a failure.
#
#   bash blood/cell_health/test.sh [node --test's options]
#
# NODE_MODULES  the repo's node_modules, where it is not in this checkout or
#               the one its worktrees come from
# SHOW_LOG=1    prints what workerd printed
set -euo pipefail
here=$(cd "$(dirname "$0")" && pwd)
blood=$(dirname "$here")
if [ -z "${NODE_MODULES:-}" ]; then
  for root in "$blood/.." "$(cd "$blood" && dirname "$(git rev-parse --path-format=absolute --git-common-dir 2>/dev/null || echo /none/x)")" "$HOME/Projects/fragment"; do
    if [ -d "$root/node_modules/miniflare" ]; then NODE_MODULES=$(cd "$root/node_modules" && pwd); break; fi
  done
fi
[ -d "${NODE_MODULES:-}/miniflare" ] || { echo "test.sh: no node_modules with miniflare; set NODE_MODULES" >&2; exit 2; }
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
export NODE_MODULES WORKER_OUT="$out"
python3 "$blood/worker/build.py" "$here" "$here/worker.json" "$out" --names
node --test "$@" "$here/test/health.test.mjs"
