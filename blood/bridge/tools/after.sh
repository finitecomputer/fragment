#!/bin/sh
# after.sh PID LOGS [DOCKER]: once the process PID is over, however it ended,
# removes the containers and networks it started (label fragment-bridge-test,
# bridge/tests/support/clean_tests.blood), each container's log kept first as
# LOGS/container-<id>.log. It answers at once and waits by itself; asked twice
# for one process, it waits once.
#
# A Rust test that fails removes its own as it unwinds (`Drop`). A Blood test
# that fails stops where it stands, and nothing of it runs after.
set -u
pid=$1 logs=$2 docker=${3:-${DOCKER:-docker}}
label=fragment-bridge-test=$pid
mkdir "$logs/after-$pid" 2>/dev/null || exit 0
(
  while kill -0 "$pid" 2>/dev/null; do sleep 1; done
  for id in $("$docker" ps -aq --filter "label=$label"); do
    log=$logs/container-$id.log
    [ -s "$log" ] || "$docker" logs "$id" > "$log" 2>&1
    "$docker" rm -f "$id"
  done
  for id in $("$docker" network ls -q --filter "label=$label"); do
    "$docker" network rm "$id"
  done
  rmdir "$logs/after-$pid"
) < /dev/null > /dev/null 2>&1 &
