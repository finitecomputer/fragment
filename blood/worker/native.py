#!/usr/bin/env python3
"""Writes c/native.c: the host's functions for a native build.

  native.py [--check]

The Workers runtime is there only in Wasm (js/*.mjs). A package that
depends on this one has functions that never ask it anything, and their
tests are native: `blood test cell -k "…"`. The linker wants every `w_*` of
the program all the same, so each is here and stops the program, and says
which it was. `--check` says whether c/native.c is what host.blood asks for.
"""
import os, re, sys

HERE = os.path.dirname(os.path.abspath(__file__))
HEAD = """// What host.blood declares, for a native build: written by native.py.
// There is no Workers runtime there, so each stops the program.
#include <stdio.h>
#include <stdlib.h>

static void none(const char *name) {
    fprintf(stderr, "%s: the Workers runtime is not here, a native test cannot ask it\\n", name);
    abort();
}

"""


def main():
    host = open(os.path.join(HERE, "host.blood")).read()
    names = re.findall(r'^    fn .* = "(w_\w+)";$', host, re.M)
    if len(names) != host.count(' = "w_') or len(names) != len(set(names)):
        sys.exit("native.py: a function of host.blood is not on a line of its own, or there twice")
    text = HEAD + "".join("void %s(void) { none(\"%s\"); }\n" % (n, n) for n in names)
    path = os.path.join(HERE, "c", "native.c")
    if "--check" in sys.argv[1:]:
        if not os.path.exists(path) or open(path).read() != text:
            sys.exit("native.py: c/native.c is not host.blood's: run worker/native.py")
        return
    os.makedirs(os.path.dirname(path), exist_ok=True)
    with open(path, "w") as f:
        f.write(text)


main()
