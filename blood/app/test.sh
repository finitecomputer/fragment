#!/bin/sh
# Builds the trial app and runs it beside its JavaScript twin in the repo's
# pinned workerd, then every ported fragment that has a test.
#
#   NODE_MODULES=<repo>/node_modules app/test.sh [fragment…]
#
# NODE_MODULES holds miniflare (pnpm install in the repo). WASM_OPT names
# binaryen's wasm-opt, if the modules should go through it, and HOW blood's
# own flags (HOW=--opt=z). Needs a Node with WebAssembly's JSPI (24 or later).
# VENDORS is the fake Slack and Telegram the connectors talk to
# (blood build vendors.main -o FILE --dev, in a workspace with `fakes`, `native` and
# `os`); it is built where none is named.
set -eu
here=$(cd "$(dirname "$0")" && pwd)
home=$(dirname "$here")
: "${NODE_MODULES:=$home/../node_modules}"
export NODE_MODULES
out=$(mktemp -d)
trap 'rm -rf "$out"' EXIT
build() { python3 "$here/build.py" "$home/$1" "$out/$2.wasm" ${HOW:-}; }
if [ $# -eq 0 ]; then
  build app/test/trial trial
  node "$here/test/trial_test.mjs" "$out/trial.wasm"
  set -- $(cd "$home/fragments" && ls -d */ | tr -d /)
fi
# the repo's own tests of a template, by its name
tests() {
  case $1 in
    applib) echo door_parts door_question ;;
    board) echo board_app ;;
    brain) echo brain_app ;;
    simplex) echo simplex_connector ;;
    slack) echo slack_connector ;;
    telegram) echo telegram_commands telegram_connect telegram_files telegram_gather telegram_intake telegram_setup_page ;;
    # of every connector at once
    doors) echo door_refusals door_turn_status ;;
  esac
}
jspi=$(node -e 'console.log(typeof WebAssembly.promising === "function" ? "" : "--experimental-wasm-jspi")')
as_blood() { (cd "$home/.." && BLOOD_APPS="$out" node $jspi --import "$here/test/as_blood/register.mjs" "$@"); }
repo_tests() { for t in $(tests "$1"); do as_blood --test --test-reporter=dot "crates/templates/tests/$t.test.mjs"; done; }
for name in "$@"; do
  [ -f "$home/fragments/$name/side_by_side.mjs" ] || continue
  if [ "$name" = applib ]; then
    build fragments/applib/test applib
    as_blood "$home/fragments/applib/side_by_side.mjs"
  else
    case $name in slack|telegram)
      if [ -z "${VENDORS:-}" ]; then
        VENDORS=$out/vendors
        (cd "$home" && blood build vendors.main -o "$VENDORS" --dev)
      fi
      export VENDORS ;;
    esac
    build "fragments/$name" "$name"
    node "$home/fragments/$name/side_by_side.mjs" "$out/$name.wasm"
  fi
  repo_tests "$name"
done
if [ -f "$out/slack.wasm" ] && [ -f "$out/simplex.wasm" ] && [ -f "$out/telegram.wasm" ]; then repo_tests doors; fi
