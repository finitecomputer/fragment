#!/usr/bin/env python3
"""Builds a Worker written in Blood: its Wasm, and the module that runs it.

  build.py PACKAGE MANIFEST OUT [--dev] [--opt=z] [--wasm-opt=BIN] [--esbuild=BIN]
           [--sizes] [--names]

PACKAGE   the Blood package's folder, in a workspace
MANIFEST  a JSON file that says what the module gives JavaScript:
          { "worker": "app",              the export that serves the Worker's
                                          own events (left out: it has none)
            "events": ["fetch", "queue"], which of them it handles
            "objects": { "Room": "Room" },  a class: the export that makes one
            "calls": { "Greeter.greet": "now", "Greeter.later": "wait" },
                                          functions that bring the Worker's
                                          `.Call`; a `now` one answers at once
            "stack": 262144,              bytes of stack for each activation
            "paint": false }              `stats().deepest` is the most that
                                          any has used: slower, for a test
OUT       a folder: index.js, index_bg.wasm and the runtime's *.mjs

--opt       `blood build`'s own: z and s are smaller and slower
--wasm-opt  binaryen's wasm-opt: a smaller module
--esbuild   esbuild: less JavaScript for V8 to read at a start, as worker-build does
--sizes     prints what the module's bytes are
--names     the module names its functions, so a trap's stack and a profile do:
            larger

But for a `--dev` build, lto.py compiles and links the program as a whole, and
stack.py has it check each activation's stack against its end, not only when it
waits. The linker is `BLOOD_WASM_LD` where it is set (an LLD that knows LINK's flags: LLVM
23 does), or Rust's own rust-lld.
"""
import glob, gzip, json, os, re, shutil, stat, subprocess, sys, tempfile

import lto, stack, waits
from wasm import CODE, CUSTOM, EXPORT, GLOBAL, IMPORT, exported_global, leb, module, moved, sections, unsigned_leb

HERE = os.path.dirname(os.path.abspath(__file__))
STACK = 256 * 1024
LINK = ["--allow-undefined",  # the host's functions: the module's imports
        "--export=__stack_pointer", "--export=__tls_base", "--export-table",
        # Each activation has a stack of its own: the linker's serves only
        # `blood_alloc` and the like.
        "-z", "stack-size=65536"]
# A `--dev` build's shards are compiled one by one, by LLD: `lto.py` has the
# reason for this one.
DEV_LINK = ["--mllvm=-mattr=+atomics"]
# LLVM has put the functions into others that it wants there. wasm-opt puts
# every function with one caller into it, whatever its size, and a router with
# all its routes' code in it is slow to start: V8 compiles a function as a whole
# at its first call, in more than twice the time for twice the size.
WASM_OPT = ["-O3", "--one-caller-inline-max-function-size=40"]
FEATURES = ["--enable-simd", "--enable-bulk-memory", "--enable-mutable-globals", "--enable-sign-ext",
            "--enable-nontrapping-float-to-int", "--enable-reference-types", "--enable-multivalue"]


def fail(why):
    sys.exit("build.py: " + why)


def program(path, text):
    with open(path, "w") as f:
        f.write(text)
    os.chmod(path, os.stat(path).st_mode | stat.S_IXUSR)
    return path


def built(package, dev, opt):
    """`blood build`, with lto.py for its back half: the module and its map."""
    with tempfile.TemporaryDirectory() as tmp:
        wasm, where = os.path.join(tmp, "app.wasm"), os.path.join(tmp, "map")
        home, name = os.path.split(os.path.abspath(package))
        work = os.path.join(home, ".blood", "worker-lto")
        given = os.environ.get("BLOOD_WASM_LD")
        env = {**os.environ, **({"BLOOD_WORKER_LD": given} if given else {}), "BLOOD_WORKER_CC": os.environ.get("BLOOD_CC", "clang-20"),
               "BLOOD_WORKER_AS": lto.llvm("llvm-as")}
        if dev:
            ld = [given] if given else [lto.llvm("rust-lld"), "-flavor", "wasm"]
        else:
            ld = [sys.executable, lto.__file__, work]
            env["BLOOD_CC"] = program(os.path.join(tmp, "clang"), lto.compiler())
        quoted = " ".join("'%s'" % a.replace("'", "'\\''") for a in ld)
        flags = " ".join(LINK + (DEV_LINK if dev else []))
        env["BLOOD_WASM_LD"] = program(os.path.join(tmp, "ld.sh"), '#!/bin/sh\nexec %s "$@" %s "--Map=%s"\n' % (quoted, flags, where))
        cmd = ["blood", "build", name, "--target", "wasm32-unknown-unknown", "--emit", "cdylib", "-o", wasm]
        ran = subprocess.run(cmd + (["--dev"] if dev else []) + (["--opt", opt] if opt else []), cwd=home, env=env)
        if ran.returncode:
            sys.exit(ran.returncode)
        if not os.path.exists(where):
            fail("the linker left no map")
        return open(wasm, "rb").read(), open(where).read()


def named_functions(parts, where, more):
    """A "name" section that names the functions, by the linker's map: its
    code is in their order, after the imported ones, and `more` came to it."""
    body = next(b for k, b in parts if k == IMPORT)
    imported, (count, at) = 0, leb(body, 0)
    for _ in range(count):
        for _ in range(2):  # the module's name, and the field's
            size, at = leb(body, at)
            at += size
        kind, at = body[at], at + 1
        if kind == 0:
            imported, (_, at) = imported + 1, leb(body, at)
        elif kind in (1, 2):
            at += kind == 1  # a table's type is before its limits
            most, (_, at) = body[at] & 1, leb(body, at + 1)
            at = leb(body, at)[1] if most else at
        else:
            at += 2
    names = [m.group(1) for m in re.finditer(r"^ +- +\S+ +\S+ +\S+:\((\S+)\)$", where, re.M)] + more
    if len(names) != leb(next(b for k, b in parts if k == CODE), 0)[0]:
        fail("the linker's map does not name every function")
    said = b""
    for i, name in enumerate(names):
        # blood$PACKAGE_NAME$HASH, or a symbol of the runtime's
        said_as = re.sub(r"^blood\$((?:fragment\.)?[a-z0-9]+_)?(.*?)(\$[0-9a-f]{32})?$", r"\2", name).encode()
        said += unsigned_leb(imported + i) + unsigned_leb(len(said_as)) + said_as
    said = unsigned_leb(len(names)) + said
    return b"\x01" + unsigned_leb(len(said)) + said


def optimized(wasm_opt, parts, names):
    """`parts` through wasm-opt; `names` is their "name" section's body, or none."""
    kept = [p for p in parts if p[0] != CUSTOM] + ([(CUSTOM, b"\x04name" + names)] if names else [])
    with tempfile.TemporaryDirectory() as tmp:
        at = os.path.join(tmp, "app.wasm")
        with open(at, "wb") as f:
            f.write(module(kept))
        subprocess.run([wasm_opt, at, "-o", at, *(os.environ.get("BLOOD_OPT_PASSES", "").split() or WASM_OPT), *FEATURES, *(["-g"] if names else [])], check=True)
        return sections(open(at, "rb").read())


def thread_locals(where):
    """Where the thread-locals are, by the linker's map: their first values
    (`image`), and where the code looks for them (`at`). LLD 23 gives code
    that Blood compiled without atomics their offsets from `__tls_base`
    instead of their addresses, so `at` is 0: `__tls_base` must be 0 too,
    and the window is the low end of the linker's stack, which starts there."""
    lines, block, out = where.splitlines(), None, {}
    for i, line in enumerate(lines):
        m = re.match(r"\s*(\S+)\s+(\S+)\s+(\S+)( +)(\S.*)$", line)
        if not m or m.group(1) == "-" or m.group(1) == "Addr":
            continue
        addr, size, depth, name = int(m.group(1), 16), int(m.group(3), 16), len(m.group(4)), m.group(5)
        if name == ".tdata":
            block = (addr, size)
        elif block and ":(.t" in name:
            home = addr
        elif block and depth > 9 and ":(" not in name and "home" in locals() and home is not None:
            out[name], home = (addr, home - block[0]), None
        elif block and name.startswith("."):
            break
    if not block or not out:
        fail("the linker's map has no thread-locals")
    at = {va - offset for va, offset in out.values()}
    if len(at) != 1:
        fail("thread-locals in %d places" % len(at))
    arena = out.get("__blood_arena_base", (0, -1))[1]
    return {"image": block[0], "size": block[1], "at": at.pop(), "arena": arena}


def main(argv):
    flags = dict((a[2:] + "=").split("=")[:2] for a in argv if a.startswith("--"))
    rest = [a for a in argv if not a.startswith("--")]
    if len(rest) != 3:
        sys.exit(__doc__)
    package, manifest, out = rest[0], json.load(open(rest[1])), rest[2]
    os.makedirs(out, exist_ok=True)
    raw, where = built(package, "dev" in flags, flags.get("opt"))
    tls = thread_locals(where)
    parts = sections(raw)
    base = exported_global(next(b for k, b in parts if k == EXPORT), b"__tls_base")
    parts = [(k, moved(b, base, tls["at"]) if k == GLOBAL else b) for k, b in parts]

    more = []
    if "dev" not in flags:
        parts, more = stack.guarded(parts, exported_global(next(b for k, b in parts if k == EXPORT), b"__stack_pointer")), stack.NAMES
    names = named_functions(parts, where, more) if "names" in flags else b""
    if flags.get("wasm-opt"):
        done = optimized(flags["wasm-opt"], parts, names)
    else:
        done = parts + ([(CUSTOM, b"\x04name" + names)] if names else [])
    target = os.path.join(out, "index_bg.wasm")
    with open(target, "wb") as f:
        f.write(module(done))
    for old in glob.glob(os.path.join(out, "*.mjs")):
        os.remove(old)
    scripts = sorted(glob.glob(os.path.join(HERE, "js", "*.mjs")))
    if flags.get("esbuild"):
        subprocess.run([flags["esbuild"], "--minify", "--format=esm", "--out-extension:.js=.mjs", "--log-level=warning", "--outdir=" + out, *scripts], check=True)
    else:
        for js in scripts:
            shutil.copy(js, out)
    config = {k: manifest[k] for k in ("worker", "events", "objects", "calls", "paint") if k in manifest}
    config = {**config, "stack": manifest.get("stack", STACK), "tls": tls, "shares": waits.resumed_at_once(module(done))}
    names = {"objects": sorted(manifest.get("objects", {})), "calls": sorted({c.split(".")[0] for c in manifest.get("calls", {})})}
    lines = ["// Made by blood/worker/build.py.", 'import wasm from "./index_bg.wasm";', 'import { worker } from "./serve.mjs";', "",
             "const made = worker(wasm, %s);" % json.dumps(config), "export default made.default;", "export const stats = made.stats;"]
    lines += ["export const %s = made.%s.%s;" % (n, kind, n) for kind in names for n in names[kind]]
    with open(os.path.join(out, "index.js"), "w") as f:
        f.write("\n".join(lines) + "\n")
    done = open(target, "rb").read()
    print("%s: %d bytes, %d gzip" % (os.path.relpath(target), len(done), len(gzip.compress(done, 9))))
    if "sizes" in flags:
        shares(where, parts)


def shares(where, parts):
    """The module's sections, and by the linker's map its packages' code and
    its largest functions."""
    names = {1: "types", 2: "imports", 3: "functions", 4: "table", 6: "globals", 7: "exports", 9: "elements", 10: "code", 11: "data"}
    for kind, body in parts:
        if len(body) > 1000:
            print("  %8d  %s" % (len(body), names.get(kind, "section %d" % kind)))
    sized = {}
    for line in where.splitlines():
        m = re.match(r"\s*-\s+\S+\s+(\S+) {10,}(\S+)$", line)
        if m:
            sized[m.group(2)] = int(m.group(1), 16)
    packages = {}
    for name, size in sized.items():
        of = re.match(r"blood\$((?:fragment\.)?[a-z_0-9]+)[.$]", name)
        of = of.group(1) if of else "(the runtime's, and glue)"
        packages[of] = packages.get(of, 0) + size
    for name, size in sorted(packages.items(), key=lambda x: -x[1])[:15]:
        print("  %8d  code of %s" % (size, name))
    for name, size in sorted(sized.items(), key=lambda x: -x[1])[:25]:
        print("  %8d    %s" % (size, name[:110]))


main(sys.argv[1:])
