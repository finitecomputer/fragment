#!/usr/bin/env bash
# The Rust's fragment beside the Blood one on Boat. From blood/:
#   blood-boat bash cli/tools/beside/linux.sh WHAT SEED COUNT [WHAT SEED COUNT …]
# builds both programs and what they talk to, then runs each WHAT:
#   lines    every command's lines against a host of made-up answers (run.py)
#   homes    agents' homes: survey, plan, store, extract, import (../homes/homes.py)
#   hurt     homes to import whose Hermes database is damaged (HURT=1)
#   folders  folders kept in step: sync, verify, offload, checkouts (folders/run.py)
#   clashes  the same, with names a folder cannot hold both of (CLASH=1)
#   calls    connection and mcp (folders/calls.py)
set -euo pipefail
tools=cli/tools made=$HOME/beside repo=$HOME/repo
mkdir -p "$made/fake/src" "$made/blood" "$made/tmp"
cp "$tools/beside/folders/fake.rs" "$made/fake/src/main.rs"
cp "$repo/Cargo.lock" "$made/fake/Cargo.lock"
printf '[package]\nname = "folders-fake"\nversion = "0.0.0"\nedition = "2021"\n[dependencies]\nfragment-fakes = { path = "%s/crates/fakes" }\nserde_json = "1"\n[workspace]\n' "$repo" > "$made/fake/Cargo.toml"
export CARGO_TARGET_DIR=$made/target TMPDIR=$made/tmp
(cd "$repo" && cargo build -p fragment-cli 2>&1 | tail -1)
(cd "$made/fake" && cargo build 2>&1 | tail -1)
(cd "$tools/homes/stand" && cargo build 2>&1 | tail -1)
blood build fragment.cli.main -o "$made/blood/fragment" 2>&1 | tail -1
rust=$made/target/debug/fragment blood=$made/blood/fragment workers=${WORKERS:-6}
export MOST=${MOST:-8}
while [ $# -ge 3 ]; do
  echo "== $1, seed $2, $3"
  case $1 in
    lines) python3 "$tools/beside/run.py" "$repo" "$rust" "$blood" "$tools/beside/spec.json" "$2" "$3" "$workers" ;;
    homes) python3 "$tools/homes/homes.py" "$repo" "$rust" "$blood" "$made/target/debug/${STAND:-homes-stand}" "$2" "$3" "$workers" ;;
    hurt) HURT=1 ONLY=import python3 "$tools/homes/homes.py" "$repo" "$rust" "$blood" "$made/target/debug/${STAND:-homes-stand}" "$2" "$3" "$workers" ;;
    folders) python3 "$tools/beside/folders/run.py" "$rust" "$blood" "$made/target/debug/folders-fake" "$2" "$3" "$workers" ;;
    clashes) CLASH=1 python3 "$tools/beside/folders/run.py" "$rust" "$blood" "$made/target/debug/folders-fake" "$2" "$3" "$workers" ;;
    calls) python3 "$tools/beside/folders/calls.py" "$rust" "$blood" "$2" "$3" "$workers" ;;
  esac || true
  shift 3
done
