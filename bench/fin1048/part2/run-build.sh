#!/bin/bash
# FIN-1048 Part 2, one slot: (1) the runtime disk from preview's Hermes image,
# three FPAC lives on a local folder route; (2) a local rehearsal of the loader
# against it; (3) if READY: the claude-fin1048 branch deploy, the disk and the
# loader uploaded to its bucket, and the e2e suite built.
set -euo pipefail
cd "$(dirname "$0")"
P=$PWD
WT=$(git rev-parse --show-toplevel)
IMG=registry.cloudflare.com/${CF_ACCOUNT_ID}/fragment-preview-computer-hermes-canary@sha256:4d1efa1bbb12063a701e39f38814ff8373f31e533a85421b2974cc6d27f5bd90
NODEIMG=node:24.20.0-trixie-slim@sha256:a747ad80c8a161b650d79a6da9c422005b91148b18b8d2c669eb5a0b7c07e600
echo "== 1. disk $(date +%T)"
if [ ! -s head.3 ]; then
  if [ ! -s root.tar ]; then
    cid=$(docker create "$IMG")
    docker export "$cid" > root.tar.tmp && mv root.tar.tmp root.tar
    docker rm "$cid" > /dev/null
  fi
  ls -la root.tar | awk '{print "root.tar", $5}'
  rm -rf vol && mkdir -p vol/o
  python3 -I route.py "$P/vol" 18977 &
  ROUTE=$!
  sleep 1
  docker run --rm --name fin1048-build --privileged --network host -v "$P":/w -v "$P/root.tar":/in/root.tar:ro --entrypoint /bin/bash "$IMG" /w/build.sh
  kill $ROUTE || true
  echo "objects: $(find vol/o -type f ! -name '*.sha256' | wc -l), bytes: $(du -sb vol/o | cut -f1)"
fi
[ -f READY ] || { echo "== not READY: the slot ends here $(date +%T)"; exit 0; }
echo "== 3. deploy $(date +%T)"
CLOUDFLARE_API_TOKEN="$(tr -d '\n' < "$HOME/.config/fragment/secrets/dev-cloudflare-api-token")"
export CLOUDFLARE_API_TOKEN
(cd "$WT" && cargo xtask deploy --config "$P/preview-scratch.jsonc" --branch claude-fin1048) > deploy.log 2>&1 || { echo "deploy failed"; tail -30 deploy.log | sed 's/${CF_ACCOUNT_ID}/<acc>/g'; exit 1; }
tail -5 deploy.log | sed 's/${CF_ACCOUNT_ID}/<acc>/g'
echo "== 5. suite $(date +%T)"
(cd "$WT" && cargo xtask e2e --hosted --config "$P/preview-scratch.jsonc" --branch claude-fin1048 --only fin1048 --dry-run) > suite.log 2>&1 || { echo "suite build failed"; tail -30 suite.log; exit 1; }
tail -5 suite.log
(cd "$WT" && cargo build --quiet --release -p fragment-cli) >> suite.log 2>&1 || { echo "cli build failed"; tail -20 suite.log; exit 1; }
echo "cli built"
echo "== done $(date +%T)"
