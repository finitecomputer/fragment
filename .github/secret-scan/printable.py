"""Every regular file of every layer of a `docker save` tar, as its
printable text: its runs of 4 or more printable ASCII bytes (tab
included), one a line, as `strings` prints them, into <root>/<layer's
index>/<its path>, for the secret scan to read (scan.sh). Prints how many
files, and their bytes in and out.

trufflehog's docker source skips, without a word, a file over 50 MiB and
a file whose content it takes for media, a font, a PDF, an SVG or a
binary (a shared library, an executable, compiled code: pkg/common's
lists, by the type its handler sniffs): Codex on #1675. As text, each is
read: each rendering opens with a line of its own, so no type's magic
number leads it, and "<svg", which marks an SVG anywhere in a file's
first bytes, is broken. A text file renders as itself, so a match in one
is the triple the docker source found.

    printable.py <image.tar> <root>
"""

import json
import os
import re
import sys
import tarfile

RUNS = re.compile(rb"[\t\x20-\x7e]{4,}")
HEAD = b"printable text:\n"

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
                if not runs:
                    continue
                text = HEAD + b"\n".join(runs).replace(b"<svg", b"< svg") + b"\n"
                to = os.path.join(root, str(index), path)
                os.makedirs(os.path.dirname(to), exist_ok=True)
                with open(to, "wb") as copy:
                    copy.write(text)
                files += 1
                written += len(text)
print(files, read, written)
