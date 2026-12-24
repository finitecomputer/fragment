#!/usr/bin/env python3
"""A module that runs down its stack in each way a program can, with the checks
that ../stack.py puts in: stack.test.mjs runs it.

  stack.py OUT.wasm
"""
import os, subprocess, sys, tempfile

sys.path.insert(0, os.path.join(os.path.dirname(os.path.abspath(__file__)), ".."))
import lto, shard, stack, wasm

LINKS = 60  # functions of 700 bytes that call each other in a row: 42 KB
IR = """target triple = "wasm32-unknown-unknown"
@back = global ptr @there

; itself, 64 bytes at a time
define i32 @down(i32 %n) noinline nounwind "wasm-export-name"="down" {
  %here = alloca [64 x i8], align 16
  store volatile i8 1, ptr %here
  %last = icmp eq i32 %n, 0
  br i1 %last, label %end, label %on
on:
  %less = sub i32 %n, 1
  %got = call i32 @down(i32 %less)
  %sum = add i32 %got, 1
  store volatile i8 2, ptr %here
  ret i32 %sum
end:
  ret i32 0
}

; itself again, but through the table
define i32 @round(i32 %n) noinline nounwind "wasm-export-name"="round" {
  %here = alloca [64 x i8], align 16
  store volatile i8 1, ptr %here
  %next = load volatile ptr, ptr @back
  %got = call i32 %next(i32 %n)
  store volatile i8 2, ptr %here
  ret i32 %got
}
define internal i32 @there(i32 %n) noinline nounwind {
  %last = icmp eq i32 %n, 0
  br i1 %last, label %end, label %on
on:
  %less = sub i32 %n, 1
  %got = call i32 @round(i32 %less)
  %sum = add i32 %got, 1
  ret i32 %sum
end:
  ret i32 0
}

; itself, with a frame on a round address
define i32 @round_address(i32 %n) noinline nounwind "wasm-export-name"="aligned" {
  %here = alloca [64 x i8], align 64
  store volatile i8 1, ptr %here
  %last = icmp eq i32 %n, 0
  br i1 %last, label %end, label %on
on:
  %less = sub i32 %n, 1
  %got = call i32 @round_address(i32 %less)
  %sum = add i32 %got, 1
  store volatile i8 2, ptr %here
  ret i32 %sum
end:
  ret i32 0
}

; one frame larger than any stack of the test
define i32 @broad(i32 %n) noinline nounwind "wasm-export-name"="broad" {
  %here = alloca [100000 x i8], align 16
  store volatile i8 1, ptr %here
  ret i32 %n
}

define i32 @link0(i32 %n) noinline nounwind {
  ret i32 %n
}
""" + "".join("""
define i32 @link%d(i32 %%n) noinline nounwind %s {
  %%here = alloca [700 x i8], align 16
  store volatile i8 1, ptr %%here
  %%got = call i32 @link%d(i32 %%n)
  store volatile i8 2, ptr %%here
  ret i32 %%got
}
""" % (n, '"wasm-export-name"="row"' if n == LINKS else "", n - 1) for n in range(1, LINKS + 1))


# a frame as large as asked for: the build must not take it
ASKED = """
define i32 @asked(i32 %n) {
  %here = alloca i8, i32 %n, align 16
  store volatile i8 1, ptr %here
  ret i32 %n
}
"""


def linked(ir):
    """A program's module: its sections, and its stack pointer."""
    with tempfile.TemporaryDirectory() as tmp:
        ll, made, module = (os.path.join(tmp, name) for name in ("stack.ll", "stack.o", "stack.wasm"))
        with open(ll, "w") as f:
            f.write(ir)
        lto.run(lto.llvm("llc"), "-O2", "-filetype=obj", "-mattr=+bulk-memory,+mutable-globals", ll, "-o", made)
        lto.run(lto.llvm("rust-lld"), "-flavor", "wasm", "--no-entry", "--export=__stack_pointer", made, "-o", module)
        with open(module, "rb") as f:
            parts = wasm.sections(f.read())
    # LLD leaves out a section with nothing in it
    if wasm.IMPORT not in dict(parts):
        parts.insert(1, (wasm.IMPORT, b"\0"))
    return parts, wasm.exported_global(dict(parts)[wasm.EXPORT], b"__stack_pointer")


def refused(what, *args):
    try:
        what(*args)
    except (SystemExit, ValueError):
        return
    sys.exit("stack.py: %s takes what it must not" % what.__name__)


def main(out):
    parts, pointer = linked(IR)
    refused(stack.proof, *stack.read(parts, pointer))
    refused(shard.sized, ASKED)
    with open(out, "wb") as f:
        f.write(wasm.module(stack.guarded(parts, pointer)))


if __name__ == "__main__":
    main(*sys.argv[1:])
