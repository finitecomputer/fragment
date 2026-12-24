#!/usr/bin/env bash
# The packages' own tests (worker has none but worker/test.sh's), run in a copy of $SOURCE (this blood/) whose cache is
# kept, so no build of the same folder is met:  SOURCE=… source.sh COPY
set -u
copy=$1; mkdir -p "$copy"
[ -e "$(dirname "$copy")/crates" ] || for d in crates cell cli docs images templates applib xtask deploy; do [ -e "$SOURCE/../$d" ] && ln -sfn "$(cd "$SOURCE/../$d" && pwd)" "$(dirname "$copy")/$d"; done
rsync -a --delete --exclude=.blood --exclude=workspace.blood --exclude=out --exclude='.b2-link-*' "$SOURCE/" "$copy/"
cd "$copy" || exit 1
passed=0; rc=0
for p in ${PACKAGES:-base proto nip98 core cell finite-agent}; do
  # a workspace each, as a package may only use what its own tests may
  python3 workspace.py "$p" >/dev/null || exit 1
  said=$(blood test "$p" 2>&1) || { rc=1; echo "$said" | tail -40; }
  echo "$p: $(echo "$said" | tail -1)"
  n=$(echo "$said" | grep -oE ' passed=[0-9]+' | tail -1 | tr -dc 0-9); passed=$((passed + ${n:-0}))
done
echo "$passed passed"
exit $rc
