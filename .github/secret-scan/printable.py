"""Every regular file of every layer of a `docker save` tar, as its
printable text: its runs of 4 or more printable ASCII bytes (tab
included), one a line, as `strings` prints them, then its runs of 4 or
more printable ASCII characters in UTF-16, little- and big-endian
(`strings -el`, `-eb`), as ASCII: a credential the docker source would
have decoded from UTF-16 in a file it skips is read too (Codex's second
round on #1675). Into <root>/<layer's index>/<its path>, for the secret
scan to read (scan.sh). Prints how many files, and their bytes in and
out.

trufflehog's docker source skips, without a word, a file over 50 MiB and
a file whose content it takes for media, a font, a PDF, an SVG or a
binary (a shared library, an executable, compiled code: pkg/common's
lists, by the type its handler sniffs): Codex on #1675. As text, each is
read: each rendering opens with a plain lead longer than the bytes the
handler sniffs (3072, mimetype's), so it takes every rendering for plain
text whatever follows (run 47053438557: a lead of one line still let 9
files be taken for another type). A text file renders as itself, so a
match in one is the triple the docker source found.

    printable.py <image.tar> <root>
"""

import json
import os
import re
import sys
import tarfile

RUNS = re.compile(rb"[\t\x20-\x7e]{4,}")
UTF16LE = re.compile(rb"(?:[\t\x20-\x7e]\x00){4,}")
UTF16BE = re.compile(rb"(?:\x00[\t\x20-\x7e]){4,}")
SNIFFED = 3072  # trufflehog 3.99.9's handlers: the bytes mimetype reads to name a type
HEAD = b"printable text, its lead plain to the type sniffer:\n" + b"-" * 63 + b"\n"
HEAD += (b"-" * 63 + b"\n") * (SNIFFED // 64 + 2 - HEAD.count(b"\n"))
assert len(HEAD) > SNIFFED

image, root = sys.argv[1], sys.argv[2]
files = read = written = 0
with tarfile.open(image) as outer:
    manifest = json.load(outer.extractfile("manifest.json"))
    if len(manifest) != 1:
        sys.exit(f"{image}: not one image")
    for index, name in enumerate(manifest[0]["Layers"]):
        with tarfile.open(fileobj=outer.extractfile(name), mode="r|*") as layer:
            for member in layer:
                if not member.isreg():
                    continue
                path = os.path.normpath(member.name.lstrip("/"))
                if path == ".." or path.startswith("../"):
                    sys.exit(f"{image}: layer {index} names a file outside its root")
                with layer.extractfile(member) as source:
                    data = source.read()
                read += len(data)
                runs = RUNS.findall(data)
                runs += [run[::2] for run in UTF16LE.findall(data)]
                runs += [run[1::2] for run in UTF16BE.findall(data)]
                if not runs:
                    continue
                text = HEAD + b"\n".join(runs) + b"\n"
                to = os.path.join(root, str(index), path)
                os.makedirs(os.path.dirname(to), exist_ok=True)
                with open(to, "wb") as copy:
                    copy.write(text)
                files += 1
                written += len(text)
print(files, read, written)
