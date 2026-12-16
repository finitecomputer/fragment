"""trufflehog's JSON matches, one per line on stdin, as the secret scan's
triples on stdout: its detector, the sha256 of the value it matched, and
its file, folded so one entry holds for both architectures (their names,
and uv's random cache directories). The value is hashed here, in the pipe
out of the scanner, and never printed or kept (scan.sh). A match
trufflehog verified (its vendor said the credential is live) is written,
as its triple, to the second file too.

    hash.py <a regular expression of a leading part of the file to make "/", or ""> <the verified matches' file>
"""

import hashlib
import json
import re
import sys

STRIP = re.compile(sys.argv[1]) if sys.argv[1] else None
VERIFIED = open(sys.argv[2], "w")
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
        verified = match.get("Verified") is True
    except Exception:
        # never the line itself: it holds the value
        sys.exit(f"match {n}: not trufflehog's JSON")
    if STRIP:
        path = STRIP.sub("/", path, count=1)
    for fold, to in FOLDS:
        path = fold.sub(to, path)
    path = path.replace("\t", " ").replace("\n", " ")
    triple = (detector, hashlib.sha256(value.encode()).hexdigest(), path)
    # the verified row first: when its write fails, this exits before the
    # match is counted at all, and scan.sh stops the image (Codex)
    if verified:
        print(*triple, sep="\t", file=VERIFIED, flush=True)
    print(*triple, sep="\t")
