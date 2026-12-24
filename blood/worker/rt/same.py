#!/usr/bin/env python3
"""Do rt/text.c, rt/items.c and what runtime.py writes in a program do what
Blood's own runtime does?

  same.py [STEPS] [SEED]

Builds the test Worker, keeps the IR that `blood build` hands its compiler, and
makes two modules of its runtime: as it is, and through `runtime.replaced`. Both
have the same few exports, each a use of one function spelled as Blood spells
it; same.mjs then takes both, and a model of its own, through the same steps.
"""
import glob, os, re, shutil, subprocess, sys, tempfile

HERE = os.path.dirname(os.path.abspath(__file__))
WORKER = os.path.dirname(HERE)
sys.path.insert(0, WORKER)
import lto, runtime

TEXT = "{ ptr, i32, i64, i64 }"
# A push as Blood writes it, but for the names of its pieces.
PUSH = """define void @push(ptr %slot, ptr %q, i64 %n) {
  %sptmp_1 = alloca TEXT, align 8
  %sp_ng_1 = getelementptr inbounds TEXT, ptr %slot, i64 0, i32 2
  %sp_n_1 = load i64, ptr %sp_ng_1, align 8
  %sp_cg_1 = getelementptr inbounds TEXT, ptr %slot, i64 0, i32 3
  %sp_c_1 = load i64, ptr %sp_cg_1, align 8
  %sp_pos_1 = icmp sgt i64 %sp_c_1, 0
  br i1 %sp_pos_1, label %sp_chk_1, label %sp_slow_1
sp_chk_1:
  %sp_sum_1 = add nuw i64 %sp_n_1, %n
  %sp_go_1 = icmp ule i64 %sp_sum_1, %sp_c_1
  br i1 %sp_go_1, label %sp_fast_1, label %sp_slow_1
sp_fast_1:
  %sp_d_1 = load ptr, ptr %slot, align 4
  %sp_taili_1 = trunc i64 %sp_n_1 to i32
  %sp_tail_1 = getelementptr nuw i8, ptr %sp_d_1, i32 %sp_taili_1
  call void @llvm.memcpy.p0.p0.i64(ptr align 1 %sp_tail_1, ptr align 1 %q, i64 %n, i1 false)
  store i64 %sp_sum_1, ptr %sp_ng_1, align 8
  br label %sp_done_1
sp_slow_1:
  %sp_cur_1 = load TEXT, ptr %slot, align 8
  store TEXT %sp_cur_1, ptr %sptmp_1, align 8
  %rtp2i_1 = ptrtoint ptr %sptmp_1 to i64
  %rtp2i_2 = ptrtoint ptr %q to i64
  %sp_new_1 = call fastcc TEXT @{str_push_slow_place}(i64 %rtp2i_1, i64 %rtp2i_2, i64 %n, i64 7) cold noinline
  store TEXT %sp_new_1, ptr %slot, align 8
  br label %sp_done_1
sp_done_1:
  ret void
}
declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1)
"""
# export(its parameters): what it calls, and how: an `out` takes what is given.
USES = {
    "text(ptr %out, i64 %p, i64 %n)": "TEXT str_copy_bytes(i64 %p, i64 %n, i64 7)",
    "pushed(ptr %out, i64 %slot, i64 %q, i64 %n)": "TEXT str_push_bytes(i64 %slot, i64 %q, i64 %n, i64 7)",
    "slice(ptr %out, ptr %s, i64 %start, i64 %end, i1 %view)": "TEXT str_slice_v2(ptr %s, i64 %start, i64 %end, i1 %view, i64 7)",
    "clone(ptr %out, i64 %at, i64 %len, i64 %cap)": "{ i64, i64, i64 } str_clone_val(i64 %at, i64 %len, i64 %cap)",
    "drop(i64 %at, i64 %cap)": "i8 str_free_val(i64 %at, i64 %cap)",
    "items(ptr %out, i64 %count, i64 %item)": "i64 buf_alloc_checked_aligned(i64 %count, i64 %item, i64 16, i64 7)",
    "zeroed(ptr %out, i64 %count, i64 %item)": "i64 buf_alloc_zeroed_buf(i64 %count, i64 %item, i64 7)",
    "grow(ptr %out, i64 %at, i64 %len, i64 %cap, i64 %item)": "{ i64, i64 } buf_grow_val(i64 %at, i64 %len, i64 %cap, i64 %item, i64 7)",
    "grow_aligned(ptr %out, i64 %at, i64 %len, i64 %cap, i64 %item)": "{ i64, i64 } buf_grow_val_aligned(i64 %at, i64 %len, i64 %cap, i64 %item, i64 8, i64 7)",
    "resize(ptr %out, i64 %at, i64 %len, i64 %cap, i64 %used, i64 %target, i1 %bytes)": "{ i64, i64, i64 } buf_regrow_u8_val(i64 %at, i64 %len, i64 %cap, i64 %used, i64 %target, i1 %bytes, i64 7)",
    "copy(ptr %out, i64 %from, i64 %count, i64 %len, i64 %item)": "{ i64, i64, i64 } buf_copy_val_aligned(i64 %from, i64 %count, i64 %len, i64 %item, i64 8, i64 7)",
    "let_go(i64 %at, i64 %cap, i64 %item)": "i8 buf_free_sized(i64 %at, i64 %cap, i64 %item)",
}


def shards(work):
    """The IR of the test Worker, a file a shard."""
    kept, blood = os.path.join(work, "ir"), os.path.dirname(WORKER)
    os.makedirs(kept)
    os.makedirs(os.path.join(work, "w", "worker", "test"))
    shutil.copytree(os.path.join(blood, "base"), os.path.join(work, "w", "base"))
    for f in glob.glob(os.path.join(WORKER, "*.blood")):
        shutil.copy(f, os.path.join(work, "w", "worker"))
    shutil.copytree(os.path.join(WORKER, "c"), os.path.join(work, "w", "worker", "c"))
    shutil.copytree(os.path.join(WORKER, "test", "app"), os.path.join(work, "w", "worker", "test", "app"))
    with open(os.path.join(work, "w", "workspace.blood"), "w") as f:
        f.write('Workspace {\n    members: ["base", "worker", "worker/test/app"]\n    toolchain: "0.0.19"\n}\n')
    compiler = os.path.join(work, "clang-20")
    with open(compiler, "w") as f:
        f.write('#!/bin/sh\n# %s\nfor last; do :; done\ncase "$last" in *.ll) cp "$last" %s ;; esac\nexec clang-20 "$@"\n' % (work, kept))
    os.chmod(compiler, 0o755)
    # its own link is of no interest, and fails without build.py's flags
    subprocess.run(["blood", "build", "worker/test/app", "--target", "wasm32-unknown-unknown", "--emit", "cdylib", "-o", os.path.join(work, "app.wasm")],
                   cwd=os.path.join(work, "w"), env={**os.environ, "BLOOD_CC": compiler}, stdout=subprocess.DEVNULL, stderr=subprocess.DEVNULL)
    found = sorted(glob.glob(os.path.join(kept, "*.ll")))
    if not any(runtime.MARKER.search(open(path).read()) for path in found):
        sys.exit("same.py: blood build gave no IR of the runtime")
    return found


def uses(names):
    """The module of the exports. `names`: what the program calls each function."""
    out, exports = PUSH.replace("TEXT", TEXT), ["push"]
    for name in set(names):
        out = out.replace("{%s}" % name, names[name])
    for head, call in USES.items():
        gives, name, args = re.fullmatch(r"(.+?) (\w+)\((.*)\)", call.replace("TEXT", TEXT)).groups()
        if name not in names:
            sys.exit("same.py: the test Worker has no " + name)
        exports.append(head.split("(")[0])
        keep = "  store %s %%r, ptr %%out, align 8\n" % gives if "%out" in head else ""
        out += "define void @%s {\n  %%r = call fastcc %s @%s(%s)\n%s  ret void\n}\n" % (head, gives, names[name], args, keep)
    called = {names[re.search(r"(\w+)\(", c.replace("{ i64", "")).group(1)]: c for c in USES.values()}
    for name, call in {**called, names["str_push_slow_place"]: "TEXT f(i64 %a, i64 %b, i64 %c, i64 7)"}.items():
        gives, _, args = re.fullmatch(r"(.+?) (\w+)\((.*)\)", call.replace("TEXT", TEXT)).groups()
        out += "declare hidden fastcc %s @%s(%s)\n" % (gives, name, ", ".join(runtime.kinds(args)))
    return out, exports


def module(texts, exports, work, name):
    """These modules' IR as one Wasm module that gives `exports`."""
    folder = os.path.join(work, name)
    os.makedirs(folder)
    given = []
    for i, text in enumerate(texts):
        given.append(os.path.join(folder, "%d.ll" % i))
        with open(given[-1], "w") as f:
            f.write(text)
    at = lambda what: os.path.join(folder, what)
    lto.run(lto.llvm("llvm-link"), *given, "-o", at("whole.bc"))
    lto.run(lto.llvm("opt"), "-passes=internalize,globaldce,function(lower-atomic),default<O2>", "-internalize-public-api-list=" + ",".join([*exports, "malloc", "free", *lto.LIBRARY]),
            at("whole.bc"), "-o", at("small.bc"))
    lto.run(lto.llvm("llc"), "-O2", "-filetype=obj", "-mattr=" + lto.FEATURES, at("small.bc"), "-o", at("whole.o"))
    lto.run(lto.llvm("rust-lld"), "-flavor", "wasm", at("whole.o"), "-o", at("app.wasm"), "--no-entry", "--allow-undefined", "--export=__stack_pointer",
            *("--export=" + e for e in [*exports, "malloc", "free"]))
    return at("app.wasm")


def main(argv):
    with tempfile.TemporaryDirectory() as work:
        texts = [open(path).read() for path in shards(work)]
        names = {}
        for m in re.finditer(r"^define hidden [^\n]*@(blood\$std\.rt\.(\w+)\$[0-9a-f]{32})\(", "\n".join(texts), re.M):
            names[m.group(2)] = m.group(1)
        text, exports = uses(names)
        texts.append(text)
        ours = [runtime.replaced(text) for text in texts]
        if "call void @__blood_text_push(" not in ours[-1]:
            sys.exit("same.py: the push came through as it was")
        old, new = module(texts, exports, work, "old"), module(ours, exports, work, "new")
        sys.exit(subprocess.run(["node", os.path.join(HERE, "same.mjs"), old, new, *argv]).returncode)


if __name__ == "__main__":
    main(sys.argv[1:])
