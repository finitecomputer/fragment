#!/bin/sh
# lever.sh <computer id> <json op body>: a test lever on the claude-fin1048
# branch; the secret goes in a header file, never on a command line
set -eu
H=$(mktemp); trap 'rm -f "$H"' EXIT; chmod 600 "$H"
printf 'x-fragment-test-secret: %s\n' "$(tr -d '\n' < "$HOME/.config/fragment/secrets/preview-test-secret")" > "$H"
curl -sS -m 60 -X POST -H @"$H" -H 'content-type: application/json' --data-binary "$(printf '%s' "$2" | python3 -I -c 'import json,sys; b=json.load(sys.stdin); b["computer"]=sys.argv[1]; print(json.dumps(b))' "$1")" https://claude-fin1048.finite.build/api/test/computer
