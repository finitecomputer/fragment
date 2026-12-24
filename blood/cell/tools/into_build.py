#!/usr/bin/env python3
"""Puts Blood's build of the cell where Rust's is.

  into_build.py build OUT [MODULE…]    builds these modules (all seven when
                                       none is named) into the folder OUT, laid
                                       out as cell/build is. --names: each
                                       names its functions, for a trap's stack.
                                       --release: as `xtask build --blood` makes
                                       them, through the wasm-opt that WASM_OPT
                                       names and the esbuild that ESBUILD does,
                                       and none over its budget
  into_build.py place OUT REPO         puts what OUT holds over REPO/cell/build,
                                       module for module, and marks it the
                                       release's finished build, as `cargo xtask
                                       build` does (crates/devstack/src/built.rs)
                                       so `e2e --no-build` stages it. --signal:
                                       REPO is a copy made for this, and its
                                       cell/wrangler.jsonc gets the flag
                                       `enable_request_signal` (not needed, and
                                       the Rust cell itself hangs with it:
                                       notes/cell-e2e.md)

A module that OUT does not have stays Rust's: the Workers and objects speak to
each other over the same calls, so a cell of both runs. `cargo xtask build` (or
`e2e --build-only`) has made REPO/cell/build first: the release's files
(build/assets) are its own.
"""
import hashlib, os, re, shutil, subprocess, sys

BLOOD = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
# a module: its place in cell/build, and the most its Wasm may be, raw
# (xtask/src/build.rs)
MODULES = {
    "main": ("", 8_000_000),
    "admin": ("admin", 2_000_000),
    "search_index": ("search-index", 700_000),
    "computer": ("computer", 2_500_000),
    "registry": ("registry", 3_000_000),
    "finite_agent": ("finite-agent", 3_200_000),
    "cleaner": ("cleaner", 650_000),
}
MARKS = ("built", "built-files")


def files(folder):
    return sorted(f for f in os.listdir(folder) if os.path.isfile(os.path.join(folder, f)))


def build(out, modules, names, release):
    tools = [os.environ.get("WASM_OPT"), os.environ.get("ESBUILD")] if release else []
    if release and (names or not all(tools)):
        sys.exit("into_build.py: --release goes without --names, and needs WASM_OPT and ESBUILD")
    for name in modules:
        root = os.path.join(BLOOD, "cell_" + name)
        if not os.path.exists(os.path.join(root, "worker.json")):
            sys.exit("into_build.py: no root cell_%s" % name)
        to = os.path.join(out, MODULES[name][0])
        os.makedirs(to, exist_ok=True)
        cmd = [sys.executable, os.path.join(BLOOD, "worker", "build.py"), root, os.path.join(root, "worker.json"), to]
        ran = subprocess.run(cmd + (["--names"] if names else []) + (["--wasm-opt=" + tools[0], "--esbuild=" + tools[1]] if release else []), cwd=BLOOD)
        if ran.returncode:
            sys.exit(ran.returncode)
        size = os.path.getsize(os.path.join(to, "index_bg.wasm"))
        if release:
            print("cell_%s: %d bytes of %d" % (name, size, MODULES[name][1]))
            if size > MODULES[name][1]:
                sys.exit("into_build.py: cell_%s is over its budget" % name)


def place(out, repo, signal):
    to = os.path.join(repo, "cell", "build")
    if not os.path.isdir(os.path.join(to, "assets")):
        sys.exit("into_build.py: %s has no release's files: run `cargo xtask e2e --build-only` there first" % to)
    placed = []
    for name, (where, _) in MODULES.items():
        mine, theirs = os.path.join(out, where), os.path.join(to, where)
        if not os.path.exists(os.path.join(mine, "index_bg.wasm")):
            continue
        os.makedirs(theirs, exist_ok=True)
        for old in files(theirs):
            os.remove(os.path.join(theirs, old))
        for f in files(mine):
            shutil.copy(os.path.join(mine, f), theirs)
        placed.append(name)
    config = os.path.join(repo, "cell", "wrangler.jsonc")
    text = open(config).read()
    if signal and "enable_request_signal" not in text:
        text, n = re.subn(r'("compatibility_flags": \["nodejs_compat")', r'\1, "enable_request_signal"', text)
        if n != 1:
            sys.exit("into_build.py: %s's compatibility_flags are not as they were" % config)
        open(config, "w").write(text)
    listed = []
    for folder, _, names in os.walk(to):
        for f in names:
            rel = os.path.relpath(os.path.join(folder, f), to)
            if rel not in MARKS:
                listed.append((rel, hashlib.sha256(open(os.path.join(folder, f), "rb").read()).hexdigest()))
    text = "".join("%s  %s\n" % (sha, rel) for rel, sha in sorted(listed, key=lambda x: x[0].encode()))
    open(os.path.join(to, "built-files"), "w").write(text)
    # made from no commit: a deploy takes it from nowhere
    open(os.path.join(to, "built"), "w").write("release %s -\n" % hashlib.sha256(text.encode()).hexdigest())
    print("placed %s in %s; Rust's: %s" % (", ".join(placed), to, ", ".join(m for m in MODULES if m not in placed) or "none"))


def main(argv):
    rest = [a for a in argv if not a.startswith("--")]
    if len(rest) >= 2 and rest[0] == "build" and all(m in MODULES for m in rest[2:]):
        return build(rest[1], rest[2:] or list(MODULES), "--names" in argv, "--release" in argv)
    if len(rest) == 3 and rest[0] == "place":
        return place(rest[1], rest[2], "--signal" in argv)
    sys.exit(__doc__)


main(sys.argv[1:])
