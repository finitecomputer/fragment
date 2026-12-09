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
echo "== 2. rehearsal $(date +%T)"
mkdir -p boot && cp loader.sh boot/loader.sh && cp bin/fpac boot/fpac
true
docker network create fin1048-net > /dev/null 2>&1 || true
docker rm -f fin1048-route fin1048-rehearse > /dev/null 2>&1 || true
docker run -d --name fin1048-route --network fin1048-net -v "$P":/w --entrypoint /opt/hermes/.venv/bin/python "$IMG" -I /w/route.py /w/rvol 80 0.0.0.0 > /dev/null
sleep 2
RIP=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' fin1048-route)
ENTRY=$(cd "$WT" && $HOME/.cache/fragment-review-1351/node-v24.22.1-linux-x64/bin/node -e 'import("./cell/fin1048.mjs").then((m) => console.log(m.ENTRYPOINT[2]))' 2>/dev/null || true)
[ -n "$ENTRY" ] || ENTRY='mkdir -p /run/fin1048 && date +%s%N > /run/fin1048/t0 && /usr/local/bin/node -e "require(\"http\").get({host:process.env.FRAGMENT_INTERNAL_PIN,port:80,path:\"/boot/loader.sh\",headers:{host:\"fpac-root.fragment.internal\"}},(r)=>r.pipe(require(\"fs\").createWriteStream(\"/run/fin1048/loader.sh\")).on(\"finish\",()=>process.exit(0)))" && exec /bin/sh /run/fin1048/loader.sh'
docker run -d --name fin1048-rehearse --privileged --network fin1048-net -e FRAGMENT_INTERNAL_PIN="$RIP" -e FIN1048_REHEARSE=1 --tmpfs /var/lib/fin1048 --tmpfs /var/lib/fpac-root --entrypoint /bin/sh "$NODEIMG" -c "$ENTRY" > /dev/null
for i in $(seq 1 60); do docker exec fin1048-rehearse sh -c 'grep -q "rehearsal: sleeping\|FAILED" /run/fin1048/boot.log' 2>/dev/null && break; sleep 1; done
docker exec fin1048-rehearse sh -c 'cat /run/fin1048/boot.log; echo "-- docker exec sees: $(. /etc/os-release; echo $PRETTY_NAME); /opt: $(ls /opt | tr "\n" " ")"; ls /opt/fragment/bin | head -5; awk "{print \$5}" /proc/self/mountinfo | head -20 | tr "\n" " "; echo; grep -E "VmRSS|VmLck|VmHWM" /proc/$(for d in /proc/[0-9]*; do [ "$(cat $d/comm)" = fpac ] && echo ${d#/proc/}; done | head -1)/status' || docker logs fin1048-rehearse 2>&1 | tail -20
docker rm -f fin1048-rehearse fin1048-route > /dev/null 2>&1 || true
