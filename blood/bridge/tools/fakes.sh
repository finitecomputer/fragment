#!/bin/sh
# The programs the CLIs' tests run beside the bridge (fake-claude,
# fake-codex, fake-agy), built into DIR one after another, before the tests,
# as Cargo builds a package's programs. Without it a test builds the one it
# wants first, which slows those running beside it.
#
#   sh bridge/tools/fakes.sh DIR && FRAGMENT_BRIDGE_BINS=DIR blood test …
set -eu
to=${1:?"say where: fakes.sh DIR"}
mkdir -p "$to"
for name in claude codex agy; do
    blood build "fragment.bridge.tests.support.fake_$name.main" -o "$to/fake-$name"
done
