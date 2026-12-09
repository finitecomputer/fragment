#!/bin/sh
# Five rounds: fresh a/b images (ROUND build var), then 4 hints x 3 variants, rotating the order.
cd "$HOME/.cache/claude-fin1048/part1" || exit 1
set -u
orders="c,a,b a,b,c b,c,a c,b,a a,c,b"
r=1
for order in $orders; do
  python3 -I - "$r" <<'PY'
import json, sys
r = sys.argv[1]
c = json.load(open("wrangler.jsonc"))
for n in ("a", "b"):
    c["containers"][0]["images"][n]["build_vars"]["ROUND"] = str(100 + int(r))
open("wrangler.jsonc", "w").write(json.dumps(c, indent=1))
PY
  echo "== round $r: deploy"
  ok=0
  for try in 1 2 3; do
    if timeout 900 "$HOME/.cache/claude-fin1048/wr.sh" deploy > "deploy-$r-$try.log" 2>&1 && grep -q 'Deployed fin1048-warmth' "deploy-$r-$try.log"; then ok=1; break; fi
    echo "deploy try $try failed"; sleep 20
  done
  [ "$ok" = 1 ] || { echo "round $r: deploy failed"; exit 1; }
  grep -E 'warmprobe-[ab]@sha256' "deploy-$r-$try.log" | sort -u | sed 's/.*warmprobe-/image /' | head -2
  echo "== round $r: runs ($order)"
  python3 -I drive.py "$r" wnam,enam,weur,apac "$order"
  r=$((r + 1))
done
echo "== done"
