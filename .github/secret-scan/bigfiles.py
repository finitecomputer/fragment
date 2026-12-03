"""Every layer's regular files over trufflehog's docker source's limit
(50 MiB, which it skips without a word: Codex on #1675), out of a `docker
save` tar, into <root>/<layer's index>/<its path>, for the secret scan to
read apart (scan.sh). Prints how many, and their bytes.

    bigfiles.py <image.tar> <root>
"""

import json
import os
import shutil
import sys
import tarfile

LIMIT = 50 * 1024 * 1024  # trufflehog 3.99.9, pkg/sources/docker: a file over it is skipped

image, root = sys.argv[1], sys.argv[2]
count = total = 0
with tarfile.open(image) as outer:
    manifest = json.load(outer.extractfile("manifest.json"))
    if len(manifest) != 1:
        sys.exit(f"{image}: not one image")
    for index, name in enumerate(manifest[0]["Layers"]):
        with tarfile.open(fileobj=outer.extractfile(name), mode="r|*") as layer:
            for member in layer:
                if not member.isreg() or member.size <= LIMIT:
                    continue
                path = os.path.normpath(member.name.lstrip("/"))
                if path == ".." or path.startswith("../"):
                    sys.exit(f"{image}: layer {index} names a file outside its root")
                to = os.path.join(root, str(index), path)
                os.makedirs(os.path.dirname(to), exist_ok=True)
                with layer.extractfile(member) as source, open(to, "wb") as copy:
                    shutil.copyfileobj(source, copy, 1 << 20)
                count += 1
                total += member.size
print(count, total)
