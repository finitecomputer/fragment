#!/usr/bin/env python3
"""Builds a Worker written in Blood: its Wasm, and the module that runs it.

  build.py PACKAGE MANIFEST OUT [--dev] [--opt=z] [--wasm-opt=BIN] [--sizes] [--names]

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
--wasm-opt  binaryen's wasm-opt: a smaller module that also checks each use
            of the stack against its end, instead of only when it waits
--sizes     prints what the module's bytes are
--names     the module names its functions, so a trap's stack does: larger, and
            not with --wasm-opt

Blood links with `BLOOD_WASM_LD` where it is set (an LLD that knows LINK's
flags: LLVM 23 does), or with Rust's own rust-lld.
"""
import glob, gzip, hashlib, json, os, re, shutil, stat, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
STACK = 256 * 1024
LINK = ["--allow-undefined",  # the host's functions: the module's imports
        "--export=__stack_pointer", "--export=__tls_base", "--export-table",
        # The thread-locals as one block, which js/activations.mjs swaps from
        # activation to activation. No atomic instruction comes of this.
        "--mllvm=-mattr=+atomics",
        # LLVM puts a function into its callers when it takes it for smaller
        # than this many instructions: at the 250 and 325 of its `-O3` the
        # cell is 15 % larger and 3 to 6 % faster at JSON, its hottest work
        # (notes/cell-size.md). Rust builds the cell for size too.
        "--mllvm=-inline-threshold=30", "--mllvm=-inlinehint-threshold=30",
        # What takes more than six stores to copy or clear (96 bytes, of 128)
        # is one instruction instead: 3 % smaller, and no slower.
        "--mllvm=-max-store-memcpy=6", "--mllvm=-max-store-memset=6", "--mllvm=-max-store-memmove=6",
        # Each activation has a stack of its own: the linker's serves only
        # `blood_alloc` and the like.
        "-z", "stack-size=65536"]
FEATURES = ["--enable-simd", "--enable-bulk-memory", "--enable-mutable-globals", "--enable-sign-ext",
            "--enable-nontrapping-float-to-int", "--enable-reference-types", "--enable-multivalue"]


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
        fail("no linker: set BLOOD_WASM_LD to a wasm-ld that knows the flags of LINK (LLVM 23 does)")
    return [lld, "-flavor", "wasm"]


def built(package, dev, opt):
    """`blood build` through a linker that adds LINK: the module and its map."""
    with tempfile.TemporaryDirectory() as tmp:
        ld, wasm, where = os.path.join(tmp, "ld.sh"), os.path.join(tmp, "app.wasm"), os.path.join(tmp, "map")
        home, name = os.path.split(os.path.abspath(package))
        # LLD's cache does not ask which flags of LLVM's its objects were
        # made with: each set of them has a cache of its own.
        cache = os.path.join(home, ".blood", "worker-lto", hashlib.sha256(" ".join(LINK).encode()).hexdigest()[:16])
        quoted = " ".join("'%s'" % a.replace("'", "'\\''") for a in linker())
        with open(ld, "w") as f:
            f.write('#!/bin/sh\nexec %s "$@" %s "--thinlto-cache-dir=%s" "--Map=%s"\n' % (quoted, " ".join(LINK), cache, where))
        os.chmod(ld, os.stat(ld).st_mode | stat.S_IXUSR)
        cmd = ["blood", "build", name, "--target", "wasm32-unknown-unknown", "--emit", "cdylib", "-o", wasm]
        ran = subprocess.run(cmd + (["--dev"] if dev else []) + (["--opt", opt] if opt else []), cwd=home, env={**os.environ, "BLOOD_WASM_LD": ld})
        if ran.returncode:
            sys.exit(ran.returncode)
        if not os.path.exists(where):
            fail("the linker left no map")
        return open(wasm, "rb").read(), open(where).read()


# The module's own format, as much of it as this needs

def leb(data, at):
    n = shift = 0
    while True:
        b = data[at]
        at, n, shift = at + 1, n | (b & 0x7F) << shift, shift + 7
        if not b & 0x80:
            return n, at


def signed_leb(n):
    out = bytearray()
    while True:
        b, n = n & 0x7F, n >> 7
        done = (n == 0 and not b & 0x40) or (n == -1 and b & 0x40)
        out.append(b if done else b | 0x80)
        if done:
            return bytes(out)


def unsigned_leb(n):
    out = bytearray()
    while True:
        b, n = n & 0x7F, n >> 7
        out.append(b | 0x80 if n else b)
        if not n:
            return bytes(out)


def sections(wasm):
    if wasm[:8] != b"\0asm\1\0\0\0":
        fail("the linker's output is no Wasm module")
    at, out = 8, []
    while at < len(wasm):
        kind = wasm[at]
        size, at = leb(wasm, at + 1)
        out.append((kind, wasm[at:at + size]))
        at += size
    return out


def module(parts):
    return b"\0asm\1\0\0\0" + b"".join(bytes([k]) + unsigned_leb(len(b)) + b for k, b in parts)


CUSTOM, IMPORT, GLOBAL, EXPORT, CODE = 0, 2, 6, 7, 10


def exported_global(body, name):
    count, at = leb(body, 0)
    for _ in range(count):
        size, at = leb(body, at)
        said, at = body[at:at + size], at + size
        kind, (index, at) = body[at], leb(body, at + 1)
        if kind == 3 and said == name:
            return index
    fail("the module does not export " + name.decode())


def moved(body, index, to):
    """The global section with global `index`, an `i32.const`, set to `to`."""
    count, at = leb(body, 0)
    for i in range(count):
        start = at
        if body[at + 2] != 0x41:
            fail("a global that is no i32.const")
        _, end = leb(body, at + 3)
        if body[end] != 0x0B:
            fail("a global of more than a constant")
        at = end + 1
        if i == index:
            return body[:start + 3] + signed_leb(to) + body[end:]
    fail("no global %d" % index)


def named_global(index, name):
    """A "name" section that names one global."""
    one = unsigned_leb(1) + unsigned_leb(index) + unsigned_leb(len(name)) + name
    return CUSTOM, b"\x04name\x07" + unsigned_leb(len(one)) + one


def named_functions(parts, where):
    """A "name" section that names the functions, by the linker's map: its
    code is in their order, after the imported ones."""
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
    names = [m.group(1) for m in re.finditer(r"^ +- +\S+ +\S+ +\S+:\((\S+)\)$", where, re.M)]
    if len(names) != leb(next(b for k, b in parts if k == CODE), 0)[0]:
        fail("the linker's map does not name every function")
    said = b""
    for i, name in enumerate(names):
        # blood$PACKAGE_NAME$HASH, or a symbol of the runtime's
        said_as = re.sub(r"^blood\$((?:fragment\.)?[a-z0-9]+_)?(.*?)(\$[0-9a-f]{32})?$", r"\2", name).encode()
        said += unsigned_leb(imported + i) + unsigned_leb(len(said_as)) + said_as
    said = unsigned_leb(len(names)) + said
    return CUSTOM, b"\x04name\x01" + unsigned_leb(len(said)) + said


def optimized(wasm_opt, parts, target):
    """`parts` through wasm-opt: smaller, and each use of the stack checked."""
    exports = next(b for k, b in parts if k == EXPORT)
    # its stack check looks for the stack pointer by this name
    pointer = named_global(exported_global(exports, b"__stack_pointer"), b"__stack_pointer")
    with open(target, "wb") as f:
        f.write(module([p for p in parts if p[0] != CUSTOM] + [pointer]))
    subprocess.run([wasm_opt, target, "-o", target, "-O3", "--stack-check", *FEATURES], check=True)
    if b"__set_stack_limits" not in open(target, "rb").read():
        fail("wasm-opt added no stack check")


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
    raw, where = built(package, "dev" in flags, flags.get("opt"))
    tls = thread_locals(where)
    parts = sections(raw)
    base = exported_global(next(b for k, b in parts if k == EXPORT), b"__tls_base")
    parts = [(k, moved(b, base, tls["at"]) if k == GLOBAL else b) for k, b in parts]

    os.makedirs(out, exist_ok=True)
    target = os.path.join(out, "index_bg.wasm")
    if flags.get("wasm-opt"):
        optimized(flags["wasm-opt"], parts, target)
    else:
        with open(target, "wb") as f:
            f.write(module(parts + ([named_functions(parts, where)] if "names" in flags else [])))
    for old in glob.glob(os.path.join(out, "*.mjs")):
        os.remove(old)
    for js in sorted(glob.glob(os.path.join(HERE, "js", "*.mjs"))):
        shutil.copy(js, out)
    config = {k: manifest[k] for k in ("worker", "events", "objects", "calls", "paint") if k in manifest}
    config = {**config, "stack": manifest.get("stack", STACK), "tls": tls}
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
