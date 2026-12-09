#!/bin/sh
# FIN-1048 Part 2 (scratch): Cloudflare's managed image (cloudflare/debian-trixie)
# -> the Hermes image's root, a read-only FPAC disk, overlaid and pivoted into;
# then the image's own entrypoint (hermes-boot pre-init) as PID 1.
B=/run/fin1048
S=$(cat $B/t0)
log() { echo "$(( ($(date +%s%N) - S) / 1000000 )) $*" >> $B/boot.log; echo "fin1048: $*" >&2; }
# Progress, seen in the branch Worker's logs as requests to the route (the
# container's own output reaches no log): GET /boot/x-<step>?l=<a file's tail>
say() {
  if [ -x /usr/local/bin/node ]; then
    /usr/local/bin/node -e '
const fs = require("fs"); const [, step, file] = process.argv;
let q = ""; if (file) { try { q = "?l=" + encodeURIComponent(fs.readFileSync(file, "utf8").slice(-4500)); } catch (e) { q = "?l=" + encodeURIComponent(String(e)); } }
require("http").get({ host: "fpac-root.fragment.internal", port: 80, path: "/boot/x-" + step + q }, (r) => { r.resume(); r.on("end", () => process.exit(0)); }).on("error", () => process.exit(0));
setTimeout(() => process.exit(0), 5000);' "$1" "${2:-}" >> /tmp/fin1048-say.log 2>&1
  else
    for py in /opt/hermes/.venv/bin/python /usr/bin/python3; do [ -x $py ] && break; done
    $py -c '
import sys, urllib.request, urllib.parse
step, file = sys.argv[1], (sys.argv[2] if len(sys.argv) > 2 else "")
q = ""
if file:
    try: q = "?l=" + urllib.parse.quote(open(file, errors="replace").read()[-4500:])
    except Exception as e: q = "?l=" + urllib.parse.quote(str(e))
try: urllib.request.urlopen("http://fpac-root.fragment.internal/boot/x-" + step + q, timeout=5).read()
except Exception: pass' "$1" "${2:-}" >> /tmp/fin1048-say.log 2>&1
  fi
}
fail() {
  log "FAILED: $*"
  { cat $B/boot.log; echo "-- fpac-root.log"; tail -c 1200 $B/fpac-root.log 2>&1; echo "-- dmesg"; dmesg 2>&1 | tail -n 12; echo "-- mounts"; awk '{print $5, $(NF-2), $(NF-1)}' /proc/self/mountinfo | tail -n 25; } > /tmp/fin1048-fail.txt 2>&1
  say fail /tmp/fin1048-fail.txt
  sleep 900; exit 1
}
if [ "${1:-}" = stage2 ]; then
  log "stage 2: root $(stat -f -c %T /), /opt/hermes $(test -d /opt/hermes && echo yes || echo no)"
  set -a
  . /etc/fragment-image.env
  set +a
  cd /opt/hermes
  [ -n "${FIN1048_REHEARSE:-}" ] && { log "rehearsal: sleeping"; exec sleep 3600; }
  log "exec hermes-boot pre-init"
  exec /opt/fragment/bin/hermes-boot pre-init
fi
log "loader: pid $$, kernel $(uname -r), machine up $(cut -d' ' -f1 /proc/uptime) s"
log "pid 1: $(tr '\0' ' ' < /proc/1/cmdline); fs: $(grep -E 'overlay|fuse|btrfs' /proc/filesystems | tr -s '\t\n' '  '); /dev/fuse: $(ls -l /dev/fuse 2>&1); root: $(stat -f -c %T /); caps: $(grep CapEff /proc/self/status)"
log "mounts: $(awk '{print $5 "=" $(NF-2)}' /proc/self/mountinfo | tr '\n' ' ')"
# Cloudflare's /etc/hosts is read-only: a copy that names the root's route, bound over it
cp /etc/hosts $B/hosts.cf
{ cat $B/hosts.cf; echo "$FRAGMENT_INTERNAL_PIN fpac-root.fragment.internal"; } > $B/hosts
mount --bind $B/hosts /etc/hosts || fail "hosts"
# FPAC v0.1.4, from the route, checked against its name
/usr/local/bin/node -e '
const http = require("http"), fs = require("fs"), crypto = require("crypto");
const [, path, out, want] = process.argv;
http.get({ host: "fpac-root.fragment.internal", port: 80, path }, (r) => {
  if (r.statusCode !== 200) { console.error("status " + r.statusCode); process.exit(1); }
  const h = crypto.createHash("sha256");
  r.on("data", (c) => h.update(c));
  r.pipe(fs.createWriteStream(out, { mode: 0o755 })).on("finish", () => {
    const got = h.digest("hex");
    if (got !== want) { console.error("sha256 " + got); process.exit(1); }
    process.exit(0);
  });
}).on("error", (e) => { console.error(e.message); process.exit(1); });
' /boot/fpac $B/fpac ab2632398d0823c000b606bb9e1af6bb92bb5c348040466a2a591b82595e4c56 || fail "fetching fpac"
log "fpac fetched"
mkdir -p /fin1048/lower /fin1048/root /var/lib/fpac-root /run/fpac-root /var/lib/fin1048/upper /var/lib/fin1048/work /var/lib/fin1048/fpac-data
$B/fpac mount --dir /fin1048/lower --host fpac-root.fragment.internal --state /run/fpac-root --cache /var/lib/fpac-root/cache --read-only 2> $B/fpac-root.log &
D=$!
i=0
while ! mountpoint -q /fin1048/lower; do
  i=$((i + 1)); [ $i -gt 3000 ] && fail "no mount within 60 s"
  kill -0 $D 2> /dev/null || fail "the root's daemon exited: $(tail -c 600 $B/fpac-root.log)"
  sleep 0.02
done
log "root disk mounted (daemon $D)"
R=/fin1048/root
mount -t overlay overlay -o lowerdir=/fin1048/lower,upperdir=/var/lib/fin1048/upper,workdir=/var/lib/fin1048/work $R || fail "overlay"
log "overlay"
# Cloudflare's own files; the hosts copy, which the image's pin then edits
for f in /etc/resolv.conf /etc/hostname; do [ -f $f ] && touch $R$f && mount --bind $f $R$f; done
cp $B/hosts $R/etc/hosts
# the daemons' caches on the container's own disk, at the same paths after the pivot
mkdir -p $R/var/lib/fpac-root $R/var/lib/fpac
mount --bind /var/lib/fpac-root $R/var/lib/fpac-root || fail "bind the root's cache"
mount --bind /var/lib/fin1048/fpac-data $R/var/lib/fpac || fail "bind /data's cache"
mount --make-rprivate / || fail "rprivate"
# /run moves whole (its tmpfs holds this loader, its log and Cloudflare's own
# mounts); /dev, /sys and /proc move, or are bound when a move is refused
# (Cloudflare stacks a devtmpfs over a tmpfs at /dev)
mkdir -p $R/run
# (once /proc moves, its mountinfo is read through the new root)
mounted() { i=/proc/self/mountinfo; [ -r $i ] || i=$R/proc/self/mountinfo; awk -v m="$1" '$5 == m { f = 1 } END { exit !f }' $i; }
# -n: libmount keeps its own notes under /run (utab), which this moves away
# (on Cloudflare the move happened but mount(8) exited 1)
if mounted /run; then mount -n --move /run $R/run 2> /tmp/fin1048-run.err || mounted $R/run || fail "move /run: $(cat /tmp/fin1048-run.err)"
else mount -n --rbind /run $R/run 2> /tmp/fin1048-run.err || fail "bind /run: $(cat /tmp/fin1048-run.err)"; fi
B=$R/run/fin1048
[ -s /tmp/fin1048-run.err ] && log "/run: $(cat /tmp/fin1048-run.err)"
for m in /dev /sys /proc; do
  mkdir -p $R$m
  if mount -n --move $m $R$m 2> $B/move.err || mounted $R$m; then log "moved $m $(cat $B/move.err)"
  else log "move $m: $(cat $B/move.err); rbind"; mount -n --rbind $m $R$m 2> $B/move.err || mounted $R$m || fail "rbind $m: $(cat $B/move.err)"; fi
done
cd $R || fail "cd"
mkdir -p .fin1048-old
if pivot_root . .fin1048-old 2> $B/pivot.err; then
  B=/run/fin1048
  log "pivoted"
  exec /bin/sh /run/fin1048/loader.sh stage2
fi
# pivot_root refused (a runtime that chroots): switch_root's way
log "pivot_root: $(cat $B/pivot.err); mount --move . / and chroot"
mount -n --move . / 2> $B/pivot.err || fail "move to /: $(cat $B/pivot.err)"
exec chroot . /bin/sh /run/fin1048/loader.sh stage2
