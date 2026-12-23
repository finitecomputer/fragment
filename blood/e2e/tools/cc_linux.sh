#!/bin/bash
# NOT TO BE RUN ON ALEX'S MAC. Alex, 2026-12-23: "Don't build the full e2e
# program on my Mac. That's a bad idea. My Mac is already full." Nor a part
# of it: build on Boat, a few lanes a program (lane.py's `build`), or on
# another machine with the memory.
#
# A C compiler that makes Linux x86_64 programs on a Mac, for Blood: the whole
# e2e program takes 19 GB to build, more than a Boat sandbox has.
#
#     BLOOD_CC=$PWD/e2e/tools/cc_linux.sh blood build fragment.e2e.main --dev \
#         --target x86_64-unknown-linux-gnu -o OUT
#
# LLVM text goes to Apple's clang (it knows the target), C and the link to
# zig (0.15), which brings glibc's headers and stubs (2.36: Boat's is newer).
[ "$1" = --version ] && exec /usr/bin/clang --version
case "${!#}" in *.ll) exec /usr/bin/clang "$@";; esac
args=()
for a in "$@"; do
  case $a in
    # what zig's driver does not know, and does by itself or needs not
    -- | --target=* | -target | x86_64-unknown-linux-gnu) ;;
    -Wl,--push-state | -Wl,--pop-state | -Wl,--as-needed | -Wl,-z,nopack-relative-relocs) ;;
    -march=x86-64-v3) args+=(-mcpu=x86_64_v3) ;;
    *) args+=("$a") ;;
  esac
done
exec zig cc -target x86_64-linux-gnu.2.36 "${args[@]}"
