#!/usr/bin/env bash
# verify.sh BUILD [--seed N] [--only …]: verify.mjs, whose head says what it does
exec node "$(dirname "$0")/verify.mjs" "$@"
