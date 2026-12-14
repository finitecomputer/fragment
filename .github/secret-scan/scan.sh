#!/usr/bin/env bash
# The Hermes image's secret scan: images.yml's Docker lane runs it on the
# image each leg built and tested, before the image leaves the job, on a
# run that publishes (and on a planted image beside it, on a run proving
# the scan warns on one and lets it go on). Only a verified secret, a live
# credential, stops the image: nothing it rejects is uploaded. Anything
# else it finds is a warning (`::warning` and the job summary) for a person
# to read, and the image goes on (Paul, 2026-12-04: the scan must not block
# shipping while we are still learning how to do it).
#
#   scan.sh <trufflehog> <list> <image.tar>...
#
# Each image is read three ways by trufflehog, which asks each match's
# vendor whether it is live (its verification: a match leaves the runner
# for its own vendor's API, and this job holds no token that pushes):
# - the docker source: each layer's files and the build history;
# - its config file (env, labels, command);
# - every file of every layer again, as its printable text
#   (printable.py): the docker source skips, without a word, a file over
#   50 MiB and one it takes for media, a font, a PDF or a binary.
# Each match becomes its detector, the sha256 of the value it matched and
# its file, folded (hash.py); the value is hashed in the pipe, never
# printed or kept. A verified match fails the scan wherever it is, listed
# or not, and so does a hasher that could not read or record every match
# (a verified one may be among them). An unverified match is quiet if that triple is on the list, or
# its file is one of the image's own builds (own-builds.txt: files it
# compiles from this repository, whose stages xtask's host test
# `own_builds_take_no_secret_input` holds to no secret input): there it
# passes whatever its value, and is printed. Each other one is a warning,
# as the list's line. So is a scan where the scanner did not exit as it
# does (0, or 183: it matched), logged an error (it logs a layer or a file
# it could not read, and a chunk it could not read, and goes on: Codex on
# #1675; each scan logs to level 4, and an entry at the error level or
# naming an error counts), or read nothing, and a printable text's scan
# that skipped a file (the scanner's file skips, logged as "skipping
# file|archive file|directory|symlink"; a detector's own "Skipping
# invalid ..." of a candidate is not one).
set -uo pipefail
# the scanner, by its full path: each scan runs it from its own directory
th=$(realpath "$1") list=$2
shift 2
here=$(cd "$(dirname "$0")" && pwd)
export LC_ALL=C # one order for sort and comm
work=$(mktemp -d)
trap 'rm -rf "$work"' EXIT
red=0 warned=0
summary=$'| image | read | bytes | errors | matches | verified | in own builds | not on the list |\n|---|---|---:|---:|---:|---:|---:|---:|'
: > "$work/warnings"
: > "$work/all.tsv"

[ -r "$list" ] || { echo "::error::$list: no list to read"; exit 1; }
bad=$(grep -nvE '^(#.*|[A-Za-z0-9]+ [0-9a-f]{64} .+)?$' "$list" | cut -d: -f1 | paste -sd, -)
[ -z "$bad" ] || { echo "::error file=$list::line(s) $bad: an entry is <detector> <sha256> <file>"; exit 1; }
sed -nE 's/^([A-Za-z0-9]+) ([0-9a-f]{64}) (.+)$/\1\t\2\t\3/p' "$list" | sort -u > "$work/allowed.tsv"
status=("${PIPESTATUS[@]}")
[[ ${status[0]} == 0 && ${status[1]} == 0 ]] || { echo "::error::$list: could not be read"; exit 1; }
echo "the list: $(wc -l < "$work/allowed.tsv") entries"

# the image's own builds: files it compiles from this repository, each its
# own line `<file in the image> <stage> <file in the stage>`
own="$here/own-builds.txt"
[ -r "$own" ] || { echo "::error::$own: no list of own builds to read"; exit 1; }
bad=$(grep -nvE '^(#.*|/[^ ]*[^/ ] [A-Za-z0-9._-]+ /[^ ]*[^/ ])?$' "$own" | cut -d: -f1 | paste -sd, -)
[ -z "$bad" ] || { echo "::error file=$own::line(s) $bad: an entry is <file in the image> <stage> <file in the stage>"; exit 1; }
awk '!/^#/ && NF { print $1 }' "$own" | sort -u > "$work/own.txt"
echo "own builds: $(paste -sd' ' "$work/own.txt")"

# a warning: in the log, as an annotation and in the job summary; the image goes on
warn() {
  echo "::warning title=secret scan::$1"
  echo "$1" >> "$work/warnings"
  warned=1
}

# scan <image> <what> <a leading part of each file to make "/", or ""> <dir> <trufflehog's source and its arguments...>
scan() {
  local image=$1 what=$2 strip=$3 dir=$4
  shift 4
  local out="$work/$image.$what"
  : > "$out.verified"
  (cd "$dir" && "$th" "$@" --json --no-update --fail --fail-on-scan-errors --archive-timeout=10m --log-level=4) 2> "$out.log" \
    | python3 -I "$here/hash.py" "$strip" "$out.verified" > "$out.tsv"
  local status=("${PIPESTATUS[@]}")
  local code=${status[0]} hashed=${status[1]}
  # a match in an own build passes whatever its value; the rest must be listed
: > "$out.own"
  awk -F'\t' -v own_out="$out.own" 'FILENAME == ARGV[1] { own[$1] = 1; next } ($3 in own) { print > own_out; next } { print }' "$work/own.txt" "$out.tsv" > "$out.checked"
  local split=$?
  sort -u "$out.checked" | comm -23 - "$work/allowed.tsv" > "$out.unlisted"
  local compared=("${PIPESTATUS[@]}")
  local matches unlisted errors bytes skipped owned verified asked
  matches=$(wc -l < "$out.tsv")
  # a count it cannot read is no 0: `[[ $verified == 0 ]]` below then stops the image (Codex)
  verified=$(wc -l < "$out.verified") || verified=unreadable
  # how many matches it asked a vendor about (its verification cache's misses), and for how long
  asked=$(jq -rnR '[inputs | fromjson? | select(.msg == "finished scanning") | .verification_caching // empty | "\(.Misses) asked of their vendors in \(.VerificationTimeSpentMS) ms"] | last // "none asked"' "$out.log")
  unlisted=$(wc -l < "$out.unlisted")
  owned=$(wc -l < "$out.own")
  errors=$(jq -nR '[inputs | fromjson? | select(((.level // "") | startswith("error")) or has("error"))] | length' "$out.log")
  bytes=$(jq -nR '[inputs | fromjson? | select(.msg == "finished scanning") | .bytes] | last // empty' "$out.log")
  skipped=$(jq -nR '[inputs | fromjson? | select((.msg // "") | ascii_downcase | test("^skipping (file|archive file|directory|symlink)"))] | length' "$out.log")
  cat "$out.tsv" >> "$work/all.tsv"
  echo "$image, $what: exit $code, ${bytes:-no} bytes read, ${errors:-unreadable} errors, ${skipped:-unreadable} files skipped (logged), $matches matches, $verified verified ($asked), $owned in own builds, $unlisted not on the list"
  # a verified match, a live credential: as the list would name it, never its value
  sort -u "$out.verified" | awk -F'\t' -v at="$image, $what" '{ print "::error title=secret scan: a live credential::" at ": " $1 " " $2 " " $3 }'
  # each own build's match, as the list would name it, passed by own-builds.txt
  sort -u "$out.own" | awk -F'\t' '{ print "  = " $1 " " $2 " " $3 "   (an own build: passes)" }'
  # each other match, a warning: as the list's line, never a value; marked when its file is listed, for another value
  awk -F'\t' -v at="$image, $what" 'FILENAME == ARGV[1] { file[$1 FS $3] = 1; next } { print at ": " $1 " " $2 " " $3 (($1 FS $3) in file ? "   (a listed file, another value)" : "") }' "$work/allowed.tsv" "$out.unlisted" \
    | tee -a "$work/warnings" | sed 's/^/::warning title=secret scan: not verified, not on the list::/'
  # each file it skipped (logged), by name and the type it took it for
  [[ $what != printable ]] || jq -rnR '[inputs | fromjson? | select((.msg // "") | ascii_downcase | test("^skipping (file|archive file|directory|symlink)"))] | .[:20][] | "  ~ \(.msg)\(if .ext then " (" + .ext + ")" else "" end): \(.path // .file // "?")"' "$out.log"
  # the scanner's own words for an error (its messages, fixed in its code), never its details
  jq -rnR '[inputs | fromjson? | select(((.level // "") | startswith("error")) or has("error")) | .msg] | group_by(.) | .[] | "  ! \(length) x \(.[0])"' "$out.log"
  summary+=$'\n'"| $image | $what | ${bytes:-none} | ${errors:-?} | $matches | $verified | $owned | $unlisted |"
  [[ $verified == 0 ]] || red=1
  # matches the scanner gave and the hasher lost (a full disk, a line it could not read): a verified one may be among them
  [[ $hashed == 0 ]] || { echo "::error title=secret scan::$image, $what: its matches could not all be read or recorded, and a verified one may be among them"; red=1; }
  [[ $unlisted == 0 ]] || warned=1
  if [[ ($code != 0 && $code != 183) || $split != 0 || ${compared[0]} != 0 || ${compared[1]} != 0 ]] \
    || [[ ($code == 183 && $matches == 0) || ($code == 0 && $matches != 0) ]] \
    || ! [[ ${bytes:-} =~ ^[0-9]+$ && $bytes -gt 0 ]] || [[ ${errors:-} != 0 ]] \
    || [[ $what == printable && ${skipped:-} != 0 ]]; then
    warn "$image, $what: the scan did not run as it should (its line above): it may have missed a match"
  fi
}

for tar in "$@"; do
  image=$(basename "$tar" .tar)
  mkdir -p "$work/$image/config" "$work/$image/printable"
  if ! cfg=$(tar -xOf "$tar" manifest.json | jq -er 'if length == 1 then .[0].Config else error("not one image") end') \
    || ! tar -xOf "$tar" "$cfg" > "$work/$image/config/config.json"; then
    warn "$image: its config could not be read, so it was not scanned"
    continue
  fi
  # an own build's exemption holds for its one file: a file of the same path in
  # another layer (the Hermes base's, say) is none of ours, so a second fails
  # the scan rather than pass under the exemption (Codex on #1708)
  if ! twice=$(python3 -I -c '
import json, sys, tarfile
image, own = sys.argv[1], {l.strip(): 0 for l in open(sys.argv[2]) if l.strip()}
with tarfile.open(image) as outer:
    for name in json.load(outer.extractfile("manifest.json"))[0]["Layers"]:
        with tarfile.open(fileobj=outer.extractfile(name), mode="r|*") as layer:
            for member in layer:
                path = "/" + member.name.lstrip("/").removeprefix("./")
                if path in own and not member.isdir():
                    own[path] += 1
twice = [f"{path} in {n} layers" for path, n in own.items() if n > 1]
print("; ".join(twice))
sys.exit(1 if twice else 0)
' "$tar" "$work/own.txt"); then
    warn "$image: an own build's path holds another file too, whose matches pass as an own build's: ${twice:-unreadable}"
  fi
  scan "$image" layers "" . docker --image "file://$(realpath "$tar")"
  scan "$image" config "" "$work/$image/config" filesystem config.json
  if ! printable=$(python3 -I "$here/printable.py" "$tar" "$work/$image/printable"); then
    warn "$image: its files could not be read as text"
  else
    read -r files bytes_in bytes_out <<< "$printable"
    echo "$image: $files files as their printable text, $bytes_in bytes in, $bytes_out out"
    scan "$image" printable '^(\./)?[0-9]+/' "$work/$image/printable" filesystem .
  fi
  rm -rf "${work:?}/${image:?}"
done

if [ -s "$work/warnings" ]; then
  summary+=$'\n\n'"**Warnings** (not verified, so the image goes on: for a person to read; a match is named as the list would name it):"$'\n```\n'"$(cat "$work/warnings")"$'\n```'
fi
[ -z "${GITHUB_STEP_SUMMARY:-}" ] || echo "$summary" >> "$GITHUB_STEP_SUMMARY"
stale=$(sort -u "$work/all.tsv" | comm -13 - "$work/allowed.tsv" | wc -l)
[ "$stale" = 0 ] || echo "::notice title=secret scan::$stale of the list's entries matched nothing here: what no image matches any more can leave the list"
if [ "$red" != 0 ]; then
  echo "::error title=secret scan::a verified secret, a live credential (its vendor said so), or matches the scan could not read or record: this image goes nowhere"
  exit 1
fi
[ "$warned" = 0 ] && echo "secret scan: clean" || echo "secret scan: no verified secret, so the image goes on; $(wc -l < "$work/warnings") warnings (above, and in the job summary)"
