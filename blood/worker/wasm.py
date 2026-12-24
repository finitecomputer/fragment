"""The Wasm module's own format, as much of it as build.py and stack.py need."""
import sys

CUSTOM, TYPE, IMPORT, FUNCTION, TABLE, GLOBAL, EXPORT, ELEMENT, CODE, DATA = 0, 1, 2, 3, 4, 6, 7, 9, 10, 11


def fail(why):
    sys.exit("the module: " + why)


def leb(data, at):
    n = shift = 0
    while True:
        b = data[at]
        at, n, shift = at + 1, n | (b & 0x7F) << shift, shift + 7
        if not b & 0x80:
            return n, at


def signed(data, at):
    n = shift = 0
    while True:
        b = data[at]
        at, n, shift = at + 1, n | (b & 0x7F) << shift, shift + 7
        if not b & 0x80:
            return n - (1 << shift) if b & 0x40 else n, at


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


def exported_global(body, name):
    count, at = leb(body, 0)
    for _ in range(count):
        size, at = leb(body, at)
        said, at = body[at:at + size], at + size
        kind, (index, at) = body[at], leb(body, at + 1)
        if kind == 3 and said == name:
            return index
    fail("it does not export " + name.decode())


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
