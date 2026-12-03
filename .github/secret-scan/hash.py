"""trufflehog's JSON matches, one per line on stdin, as the secret scan's
triples on stdout: its detector, the sha256 of the value it matched, and
its file, folded so one entry holds for both architectures (their names,
and uv's random cache directories). The value is hashed here, in the pipe
out of the scanner, and never printed or kept (scan.sh).

    hash.py [<a regular expression of a leading part of the file to make "/">]
"""

import hashlib
import json
import re
import sys

STRIP = re.compile(sys.argv[1]) if len(sys.argv) > 1 and sys.argv[1] else None
FOLDS = [
    (re.compile(pattern), to)
    for pattern, to in (
        (r"(x86_64|aarch64)-linux-gnu", "<arch>-linux-gnu"),
        (r"-linux-(x64|arm64)/", "-linux-<arch>/"),
        (r":(amd64|arm64)\.", ":<arch>."),
        (r"/uv-cache/archive-v0/[^/]+/", "/uv-cache/archive-v0/*/"),
    )
]

for n, line in enumerate(sys.stdin, 1):
    try:
        match = json.loads(line)
        value = match.get("RawV2") or match.get("Raw") or ""
        path = str(next(iter(match["SourceMetadata"]["Data"].values())).get("file") or "?")
        detector = match["DetectorName"]
    except Exception:
        # never the line itself: it holds the value
        sys.exit(f"match {n}: not trufflehog's JSON")
    if STRIP:
        path = STRIP.sub("/", path, count=1)
    for fold, to in FOLDS:
        path = fold.sub(to, path)
    path = path.replace("\t", " ").replace("\n", " ")
    print(detector, hashlib.sha256(value.encode()).hexdigest(), path, sep="\t")
