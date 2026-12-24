# modules.mjs with what it wants (its head says what it does):
#   blood_CELL=~/bench/v/NAME bash modules.sh OUT.json [module …]
set -u
export W=${W:-$HOME/bench/w-modules} RUST=${RUST:-$HOME/bench/rust-cell} DISKS=${DISKS:-$HOME/bench/vk/disks-timed}
nm=${NODE_MODULES:-$R/node_modules}; export NODE_MODULES=$HOME/bench/nm
mkdir -p "$W" "$NODE_MODULES"
[ -e "$NODE_MODULES/miniflare" ] || { ln -sfn "$nm/miniflare" "$NODE_MODULES/miniflare"; ln -sfn "$nm/.pnpm/node_modules/ws" "$NODE_MODULES/ws"; }
sudo -n sysctl -qw kernel.perf_event_paranoid=-1 kernel.kptr_restrict=0
cd "$(dirname "$0")"; src=${SRC:-$([ -d ../cell_registry ] && echo .. || echo ../blood)}
# the cleaner's disks, made once by FPAC's own store
case " ${*:2} " in *" cleaner "* | "  ") [ -d "$DISKS" ] || (cd "$src/cell_cleaner/test/disks" && CARGO_TARGET_DIR=$HOME/bench/vk/disks-t cargo run --release -q -- "$DISKS" timed) ;; esac
exec taskset -c 4-7 node ${JOB:-modules.mjs} "$@"
