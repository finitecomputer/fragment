#!/bin/bash
# FIN-1048 Part 2 (scratch): preview's Hermes image root as an FPAC runtime
# disk, three lives against the local folder route (route.py on the host):
#  1. a new disk: the image's root untarred onto it (its pack: what it wrote);
#  2. a life that only mounts: its head is the "no boot pack" head;
#  3. a life that reads the boot's read set in order: the "boot pack" head.
set -euo pipefail
W=/w; FPAC=$W/bin/fpac; PORT=18977; VOL=$W/vol
echo 8589934592 > $VOL/volume
PID=
life() {
  echo "$1" > $VOL/epoch
  mkdir -p /mnt/rt /var/tmp/fc
  $FPAC mount --dir /mnt/rt --host 127.0.0.1 --port $PORT --state /run/fpac-$1 --cache /var/tmp/fc/cache$1 2> $W/life$1.log &
  PID=$!
  for i in $(seq 1 1200); do mountpoint -q /mnt/rt && break; kill -0 $PID 2>/dev/null || { echo "life $1: daemon died"; tail -5 $W/life$1.log; exit 1; }; sleep 0.05; done
  mountpoint -q /mnt/rt || { echo "life $1: no mount"; exit 1; }
  echo "life $1 mounted at $(date +%T)"
}
end() {
  cd /
  kill -TERM $PID
  wait $PID && echo "life $1 ended 0 at $(date +%T)" || { echo "life $1 ended $?"; tail -5 $W/life$1.log; exit 1; }
  cp $VOL/head $W/head.$1
  rm -f /var/tmp/fc/cache$1
}
life 1
tar -xpf /in/root.tar -C /mnt/rt --numeric-owner --xattrs --xattrs-include='*'
rm -f /mnt/rt/.dockerenv
cp $W/fragment-image.env /mnt/rt/etc/fragment-image.env
du -sxh /mnt/rt | tail -1; df -h /mnt/rt | tail -1
sync
end 1
life 2
sleep 65
end 2
life 3
t0=$(date +%s%3N)
/opt/hermes/.venv/bin/python -I -c '
import sys
n = 0; missing = 0
for line in open(sys.argv[1]):
    p, want = line.rstrip("\n").split("\t"); want = int(want)
    try:
        with open("/mnt/rt" + p, "rb", buffering=0) as f:
            left = want
            while left > 0:
                b = f.read(min(left, 1 << 20))
                if not b: break
                left -= len(b); n += len(b)
    except OSError:
        missing += 1
print("replayed", n, "bytes;", missing, "files missing")
' $W/readset.tsv
echo "replay took $(( $(date +%s%3N) - t0 )) ms"
end 3
echo "heads:"; cat $W/head.1 $W/head.2 $W/head.3
