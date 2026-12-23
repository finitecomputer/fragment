#!/usr/bin/env bash
# programs.sh DIR IMAGE PLATFORM: into DIR, what IMAGE's Dockerfile has its
# `build` stage make, made by Blood: static programs, for musl, as the Rust's
# are. `docker build --build-context build=DIR` then takes DIR in that
# stage's place, and the Dockerfile stays the Rust's.
#
#   stub     images/stub/Dockerfile: /fragment-bridge and the coding agents'
#            fakes (/fake-claude, /fake-codex, /fake-agy)
#   hermes   images/hermes/Dockerfile: /out/fragment-bridge, /out/hermes-boot
#   door     images/simplex-door/Dockerfile: /out/simplex-door
#   lab      images/bridge/tests/simplex/bridge.Dockerfile: /fragment-bridge
#
# Run from blood/, on a Linux machine of PLATFORM's architecture that has
# clang, lld and musl-dev. Its objects have a store of their own (out/musl),
# for they are compiled against other headers than the tests'.
set -euo pipefail
[ $# -eq 3 ] || { sed -n '2,16p' "$0"; exit 2; }
dir=$1 image=$2 platform=$3
case $platform in
  linux/amd64) arch=x86_64 ;;
  linux/arm64) arch=aarch64 ;;
  *) echo "programs.sh: no such platform: $platform" >&2; exit 2 ;;
esac
[ "$(uname -s)" = Linux ] || { echo "programs.sh: it builds the images' Linux programs on Linux alone" >&2; exit 1; }
[ "$(uname -m)" = "$arch" ] || { echo "programs.sh: it builds $platform's programs on a machine of $arch alone" >&2; exit 1; }
[ -f "/usr/include/$arch-linux-musl/stdio.h" ] || { echo "programs.sh: musl-dev is not installed" >&2; exit 1; }
mkdir -p "$dir/out"
dir=$(cd "$dir" && pwd)
export BLOOD_CC="$PWD/bridge/tools/musl-cc.sh"

store=out/musl
# make ENTRY TO: a program, moved to its place once it is whole
make() {
  local new="$dir/.new-$$"
  blood build "$1" --release --db "$store" --target "$arch-unknown-linux-musl" -o "$new" >&2
  mv "$new" "$dir/$2"
}

# The bridge's package makes several programs, so its manifest names none as
# its `entry`; and in a workspace where another package names one, only those
# may provide the machine ("only a program root grants it"). So its programs
# are built in a workspace of their own: copies of these packages (Blood
# takes no links), beside the one they come from, with a store that stays.
of_the_bridge() {
  local packages="base bridge formats native os secp sqlite time tls" p members="" ws=$PWD/out/programs
  mkdir -p "$ws"
  for p in $packages; do
    rm -rf "${ws:?}/$p"
    cp -R "$p" "$ws/$p"
    members="$members\"$p\", "
  done
  printf 'Workspace {\n    members: [%s]\n    toolchain: "0.0.19"\n}\n' "${members%, }" > "$ws/workspace.blood"
  cd "$ws"
  store=.blood-musl
}

case $image in
  stub)
    of_the_bridge
    make fragment.bridge.main fragment-bridge
    make fragment.bridge.tests.support.fake_claude.main fake-claude
    make fragment.bridge.tests.support.fake_codex.main fake-codex
    make fragment.bridge.tests.support.fake_agy.main fake-agy
    ;;
  hermes)
    make hermes-boot out/hermes-boot
    of_the_bridge
    make fragment.bridge.main out/fragment-bridge
    ;;
  door) make simplex-door out/simplex-door ;;
  lab)
    of_the_bridge
    make fragment.bridge.main fragment-bridge
    ;;
  *) echo "programs.sh: no such image: $image" >&2; exit 2 ;;
esac
