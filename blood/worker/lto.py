#!/usr/bin/env python3
"""The back half of a release build: the whole program as one LLVM module.

`blood build` writes its program as LLVM IR in some hundred shards, and has a
C compiler make an object of each and a linker one module of those. Here the
first (`compiler`) only has shard.py change what it wants to in the IR, and the
second (`main`) is this program: it joins the shards, so LLVM sees every caller
of every function, optimizes the whole, and has LLD link the one object that
comes of it.

  lto.py WORK [LINKER'S ARGUMENTS]    WORK is a folder that stays, for a cache

LLVM's programs are those of Rust's toolchain (its component `llvm-tools`), as
rust-lld is, or those in the folder BLOOD_LLVM.
"""
import glob, hashlib, os, re, subprocess, sys, tempfile

import runtime, shard

# The same for every function: what a Worker's isolate runs. `atomics` is for
# the thread-locals, which js/activations.mjs swaps as one block from
# activation to activation; `lower-atomic` has taken every atomic instruction.
FEATURES = "+simd128,+bulk-memory,+mutable-globals,+sign-ext,+nontrapping-fptoint,+atomics"
# LLVM puts a function into its callers when it takes it for smaller than this
# many instructions.
INLINE = ["-inline-threshold=60", "-inlinehint-threshold=60"]
# What takes more than six stores to copy or clear (96 bytes, of 128) is one
# instruction instead: smaller, and no slower.
STORES = ["-max-store-memcpy=6", "-max-store-memset=6", "-max-store-memmove=6"]

# What LLVM calls where an instruction is more than Wasm has: no call in the IR
# says so, and Blood's runtime has them.
LIBRARY = ("__multi3 __ashlti3 __ashrti3 __lshrti3 __divti3 __udivti3 __modti3 __umodti3 fma fmaf fmod fmodf"
           " memcmp memcpy memmove memset __extendhfsf2 __extendhfdf2 __truncsfhf2 __truncdfhf2").split()


def fail(why):
    sys.exit("lto.py: " + why)


def llvm(name):
    folder = os.environ.get("BLOOD_LLVM")
    if not folder:
        root = subprocess.run(["rustc", "--print", "sysroot"], capture_output=True, text=True).stdout.strip()
        found = glob.glob(os.path.join(root, "lib/rustlib/*/bin/opt"))
        folder = os.path.dirname(found[0]) if found else ""
    path = os.path.join(folder, name)
    if not os.path.exists(path):
        fail("no %s: `rustup component add llvm-tools`, or set BLOOD_LLVM to the folder of LLVM 23's programs" % name)
    return path


def compiler():
    """The text of a program that `blood build` takes for its C compiler: a
    shard of IR it only has shard.py look at, and leaves it IR. Blood's cache
    of objects asks what this text is, so it says what they depend on, and
    nothing of how they are optimized."""
    return """#!/bin/sh
# %s
for last; do :; done
case "$last" in
*.ll) while [ "$1" != -o ]; do shift; done; exec '%s' '%s' "$last" "$2" ;;
*) exec "${BLOOD_WORKER_CC:-clang-20}" "$@" ;;
esac
""" % (shard.says(), sys.executable, shard.__file__)


def run(*cmd):
    ran = subprocess.run(cmd, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, text=True)
    if ran.returncode:
        fail("%s failed:\n%s" % (os.path.basename(cmd[0]), ran.stdout[-4000:]))
    return ran.stdout


def wanted(path):
    """The symbols that this module or object leaves to another."""
    return {line.split()[-1] for line in run(llvm("llvm-nm"), "-u", path).splitlines() if line.strip()}


def functions(path):
    """The functions that this module or object has."""
    return [line.split()[-1] for line in run(llvm("llvm-nm"), "--defined-only", path).splitlines() if line.split()[-2] in "tT"]


def compiled(objects, tmp):
    """The one object of these shards."""
    at = lambda name: os.path.join(tmp, name)
    with open(at("shards"), "w") as f:
        f.write("\n".join(objects))
    run(llvm("llvm-link"), "@" + at("shards"), "-o", at("whole.bc"))
    # A function that runtime.py has its own for must not have got another name.
    gone = runtime.forgotten(functions(at("whole.bc")))
    if gone:
        fail("the program has no " + ", ".join(gone))
    # Beside the library, only what `llvm.used` names is called from outside:
    # it is all that carries an export's name.
    run(llvm("opt"), "-passes=internalize,globaldce,function(lower-atomic),lto-pre-link<O2>,lto<O2>", "-internalize-public-api-list=" + ",".join(LIBRARY),
        *INLINE, *os.environ.get("BLOOD_LTO_MORE", "").split(), at("whole.bc"), "-o", at("small.bc"))
    run(llvm("llc"), "-O2", "-filetype=obj", "-mattr=" + FEATURES, "-function-sections", "-data-sections", *STORES,
        at("small.bc"), "-o", at("whole.o"))
    # LLVM puts such a function where a call and what it calls are not of one type
    odd = [name for name in functions(at("whole.o")) if re.search(r"_bitcast(_invalid)?$", name)]
    if odd:
        fail("called as what they are not: " + ", ".join(odd))
    unknown = wanted(at("whole.o")) - wanted(at("whole.bc")) - {"__indirect_function_table", "__stack_pointer", "__tls_base"}
    if unknown:
        fail("LLVM calls what no one has: " + ", ".join(sorted(unknown)))
    return at("whole.o")


def main(argv):
    work, *args = argv
    listed = [a[1:] for a in args if a.startswith("@")]
    objects = [line.strip().strip("'\"") for path in listed for line in open(path) if line.strip()]
    objects += [a for a in args if a.endswith((".o", ".a"))]
    if not objects or any(o.endswith(".a") for o in objects):
        fail("the linker is given no objects, or an archive")
    asked = hashlib.sha256(os.environ.get("BLOOD_LTO_MORE", "").encode())
    for path in [__file__, llvm("opt"), *objects]:
        asked.update(hashlib.sha256(open(path, "rb").read()).digest())
    os.makedirs(work, exist_ok=True)
    whole = os.path.join(work, asked.hexdigest()[:32] + ".o")
    if not os.path.exists(whole):
        with tempfile.TemporaryDirectory(dir=work) as tmp:
            os.replace(compiled(objects, tmp), whole)
        for old in sorted(glob.glob(os.path.join(work, "*.o")), key=os.path.getmtime)[:-16]:
            os.remove(old)
    rest = [a for a in args if not a.startswith(("@", "--thinlto", "--lto", "--mllvm")) and not a.endswith(".o")]
    linker = os.environ.get("BLOOD_WORKER_LD")
    cmd = [linker] if linker else [llvm("rust-lld"), "-flavor", "wasm"]
    sys.exit(subprocess.run([*cmd, whole, *rest]).returncode)


if __name__ == "__main__":
    main(sys.argv[1:])
