#!/usr/bin/env python3
"""Writes workspace.blood for the packages named and all they depend on.

    python3 workspace.py cli && blood test cli

One refused file blocks every package of a workspace, and only a program's
root may grant what it uses, so a workspace holds one program at most.
"""
import os
import re
import sys

HERE = os.path.dirname(os.path.abspath(__file__))
TOOLCHAIN = "0.0.19"


def deps(package):
    with open(os.path.join(HERE, package, "package.blood")) as f:
        paths = re.findall(r'\.Path \{ path: "([^"]+)"', f.read())
    return {os.path.relpath(os.path.join(HERE, package, p), HERE) for p in paths}


def closure(packages):
    seen, todo = set(), list(packages)
    while todo:
        package = todo.pop()
        if package not in seen:
            seen.add(package)
            todo.extend(deps(package))
    return sorted(seen)


def main(packages):
    unknown = [p for p in packages if not os.path.isfile(os.path.join(HERE, p, "package.blood"))]
    if not packages or unknown:
        sys.exit(f"no such package: {', '.join(unknown)}" if unknown else __doc__)
    members = closure(packages)
    listed = ", ".join(f'"{m}"' for m in members)
    with open(os.path.join(HERE, "workspace.blood"), "w") as f:
        f.write(f'Workspace {{\n    members: [{listed}]\n    toolchain: "{TOOLCHAIN}"\n}}\n')
    print("workspace:", *members)


if __name__ == "__main__":
    main([a.rstrip("/") for a in sys.argv[1:]])
