# Whole cells up side by side, one job over them, down again. A side NAME runs
# the build in $NAME_CELL (rust, rust2: the Rust build; blood: ~/bench/blood-cell).
#   SIDES=rust,rust2,blood JOB=bench.mjs bash cell.sh OUT.json [job …]
set -u
export W=${W:-$HOME/bench/w-lab} NODE_MODULES=$HOME/bench/nm SIDES=${SIDES:-rust,rust2,blood}
mkdir -p "$W" "$NODE_MODULES"
ln -sfn "$R/node_modules/miniflare" "$NODE_MODULES/miniflare"
ln -sfn "$R/node_modules/.pnpm/node_modules/ws" "$NODE_MODULES/ws"
mkdir -p "$W/fk/release"; cp -n ~/bench/w-cell/fk/release/fk "$W/fk/release/fk"
sudo -n sysctl -qw kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
touch "$W/began"; sleep 0.1; pids=""; sides=${SIDES//,/ }
for s in $sides; do
  mkdir -p "$W/$s"; v=${s}_CELL; build=${!v:-}
  [ -n "$build" ] || case $s in rust*) build=$HOME/bench/rust-cell ;; *) build=$HOME/bench/blood-cell ;; esac
  SIDE=$s BUILD=$build taskset -c 4-7 node server.mjs > "$W/$s/server.log" 2>&1 & pids="$pids $!"
done
trap 'kill $pids; wait' EXIT
for s in $sides; do
  for i in $(seq 240); do [ "$W/$s/run.json" -nt "$W/began" ] && break; sleep 0.5; done
  [ "$W/$s/run.json" -nt "$W/began" ] || { echo "$s did not start"; tail -30 "$W/$s/server.log"; exit 1; }
done
taskset -c 4-7 node ${JOB:-bench.mjs} "$@"; rc=$?
[ $rc = 0 ] || for s in $sides; do echo "== $s"; tail -n 5 "$W/$s/worker.log" "$W/$s/server.log" | cut -c1-600; done
exit $rc
