#!/usr/bin/env bash
# Builds the test Worker (test/app) and runs it in the repo's pinned workerd,
# on a free port; it stops only what it started. The stacks (js/stacks.mjs) and
# what lets several share one (waits.py) have tests of their own, before it.
# Exits non-zero on a failure.
#
#   blood/worker/test.sh [node --test's options]
#
# NODE_MODULES  the repo's node_modules, where it is not in this checkout or
#               the one its worktrees come from
# WASM_OPT      binaryen's wasm-opt: the module goes through it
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
export NODE_MODULES WORKER_OUT="$here/out"

# the test's own workspace: the checkout's need not have the test Worker
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
mkdir -p "$here/out" "$work/worker"
cp -R "$blood/base" "$work/base"
python3 "$here/native.py" --check
python3 "$here/test/waits_test.py"
node --test --test-reporter=dot "$here/test/sharing.test.mjs"
cp "$here"/*.blood "$work/worker/"
cp -R "$here/c" "$work/worker/c"
mkdir "$work/worker/test"
cp -R "$here/test/app" "$work/worker/test/app"
printf 'Workspace {\n    members: ["base", "worker", "worker/test/app"]\n    toolchain: "0.0.19"\n}\n' > "$work/workspace.blood"
app=$work/worker/test/app
python3 "$here/build.py" "$app" "$here/test/worker.json" "$here/out" ${WASM_OPT:+"--wasm-opt=$WASM_OPT"}
python3 "$here/test/stack.py" "$here/out/stack.wasm"
MINIFLARE_WORKERD_V8_FLAGS="--expose-gc" node --test "$@" "$here/test/worker.test.mjs" "$here/test/stack.test.mjs"
