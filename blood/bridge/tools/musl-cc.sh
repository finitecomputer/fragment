#!/bin/sh
# musl-cc.sh ARGS…: what BLOOD_CC is while programs.sh builds: clang, reading
# musl's headers (musl-dev's) in place of glibc's for the C that goes into a
# program (SQLite, os's child.c). With glibc's headers the objects ask for
# names musl has not (mmap64, lstat64). The kernel's own headers (linux/…)
# are the machine's, read last.
arch=$(uname -m)
for clang in clang-20 clang-19 clang-18 clang; do
  command -v "$clang" >/dev/null && break
done
version=${clang#clang} lld=lld
command -v "ld.lld$version" >/dev/null && lld=lld$version
exec "$clang" -Wno-unused-command-line-argument "-fuse-ld=$lld" \
  -nostdlibinc -isystem "/usr/include/$arch-linux-musl" \
  -idirafter /usr/include -idirafter "/usr/include/$arch-linux-gnu" "$@"
