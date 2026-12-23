#!/usr/bin/env python3
"""Builds a fragment's code written in Blood: `app.wasm`, which the platform
loads behind `js/app.mjs`.

  build.py PACKAGE OUT [--dev | --opt=2] [--wasm-opt=BIN]

PACKAGE  the app's folder, in a Blood workspace; it exports `app`
OUT      the file to write

The module goes through binaryen's wasm-opt where it is named (--wasm-opt, or
`WASM_OPT`). Blood links with `BLOOD_WASM_LD` where
it is set (an LLD of LLVM 21 or later), or with Rust's own rust-lld.
"""
import gzip, os, re, stat, subprocess, sys, tempfile

# The stack of a call: below the data, so one that runs over is a trap at
# address zero, never another value's bytes.
STACK = 256 * 1024
LINK = ["--allow-undefined", "--export=__stack_pointer", "--export=__heap_base", "--stack-first", "-z", "stack-size=%d" % STACK]
FEATURES = ["--enable-simd", "--enable-bulk-memory", "--enable-mutable-globals", "--enable-sign-ext",
            "--enable-nontrapping-float-to-int", "--enable-reference-types", "--enable-multivalue"]
WANTED = {"memory", "app", "__stack_pointer", "__heap_base"}


def fail(why):
    sys.exit("build.py: " + why)


def linker():
    given = os.environ.get("BLOOD_WASM_LD")
    if given:
        return [given]
    root = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True).stdout.strip()
    host = re.search(r"host: (\S+)", subprocess.run(["rustc", "-vV"], capture_output=True, text=True).stdout)
    lld = os.path.join(root, "lib/rustlib", host.group(1) if host else "", "bin/rust-lld")
    if not os.path.exists(lld):
        fail("no linker: set BLOOD_WASM_LD to a wasm-ld of LLVM 21 or later")
    return [lld, "-flavor", "wasm"]


def built(package, wasm, how):
    with tempfile.TemporaryDirectory() as tmp:
        ld = os.path.join(tmp, "ld.sh")
        quoted = " ".join("'%s'" % a.replace("'", "'\\''") for a in linker())
        with open(ld, "w") as f:
            f.write('#!/bin/sh\nexec %s "$@" %s\n' % (quoted, " ".join(LINK)))
        os.chmod(ld, os.stat(ld).st_mode | stat.S_IXUSR)
        home = package = os.path.abspath(package)
        while not os.path.exists(os.path.join(home, "workspace.blood")):
            if home == "/":
                fail("%s is in no Blood workspace" % package)
            home = os.path.dirname(home)
        cmd = ["blood", "build", os.path.relpath(package, home), "--target", "wasm32-unknown-unknown", "--emit", "cdylib", "-o", wasm]
        ran = subprocess.run(cmd + how, cwd=home, env={**os.environ, "BLOOD_WASM_LD": ld}, capture_output=True, text=True)
        if ran.returncode:
            sys.stderr.write(ran.stdout + ran.stderr)
            sys.exit(ran.returncode)


def leb(data, at):
    n = shift = 0
    while True:
        b = data[at]
        at, n, shift = at + 1, n | (b & 0x7F) << shift, shift + 7
        if not b & 0x80:
            return n, at


def exports(wasm):
    at = 8
    while at < len(wasm):
        kind = wasm[at]
        size, at = leb(wasm, at + 1)
        if kind == 7:
            count, i = leb(wasm, at)
            names = set()
            for _ in range(count):
                n, i = leb(wasm, i)
                names.add(wasm[i:i + n].decode())
                _, i = leb(wasm, i + n + 1)
            return names
        at += size
    return set()


def main(argv):
    flags = dict((a[2:] + "=").split("=")[:2] for a in argv if a.startswith("--"))
    rest = [a for a in argv if not a.startswith("--")]
    if len(rest) != 2:
        sys.exit(__doc__)
    package, out = rest
    os.makedirs(os.path.dirname(os.path.abspath(out)), exist_ok=True)
    built(package, os.path.abspath(out), ["--dev"] if "dev" in flags else (["--opt", flags["opt"]] if "opt" in flags else []) + (["--symbols"] if "symbols" in flags else []))
    raw = os.path.getsize(out)
    opt = flags.get("wasm-opt") or os.environ.get("WASM_OPT")
    if opt and "dev" not in flags:
        subprocess.run([opt, out, "-o", out, "-O2", "--strip-debug", "--strip-producers", *FEATURES], check=True)
    done = open(out, "rb").read()
    missing = WANTED - exports(done)
    if missing:
        fail("%s does not export %s" % (package, ", ".join(sorted(missing))))
    print("%s: %d bytes (%d before wasm-opt), %d gzip" % (os.path.basename(package.rstrip("/")), len(done), raw, len(gzip.compress(done, 9))))


main(sys.argv[1:])
