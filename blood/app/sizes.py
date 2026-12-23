#!/usr/bin/env python3
"""Shows what makes a module large: each function with all that only it
brings in (the dominator tree of the calls), the largest first.

  WASM_OPT= app/build.py PACKAGE OUT --symbols     # not through wasm-opt: it drops the names
  WASM_OPT=<binaryen's wasm-opt> app/sizes.py OUT [LEAST]

LEAST  the smallest to show, in bytes (6000)
"""
import collections, os, re, subprocess, sys

ROOT = "(root)"


def leb(data, at):
    n = shift = 0
    while True:
        byte = data[at]
        at += 1
        n |= (byte & 127) << shift
        shift += 7
        if byte < 128:
            return n, at


def sections(data):
    at = 8
    while at < len(data):
        kind = data[at]
        size, start = leb(data, at + 1)
        yield kind, start, start + size
        at = start + size


def imported(data, at):
    """How many functions the import section names; Blood imports nothing else."""
    count, at = leb(data, at)
    for _ in range(count):
        for _ in range(2):
            size, at = leb(data, at)
            at += size
        if data[at] != 0:
            sys.exit("sizes.py: an import that is no function")
        _, at = leb(data, at + 1)
    return count


def bodies(data, at):
    count, at = leb(data, at)
    sizes = []
    for _ in range(count):
        size, at = leb(data, at)
        sizes.append(size)
        at += size
    return sizes


def function_names(data, at, end):
    size, at = leb(data, at)
    if data[at:at + size] != b"name":
        return {}
    at += size
    while at < end:
        kind = data[at]
        size, at = leb(data, at + 1)
        if kind != 1:
            at += size
            continue
        names = {}
        count, at = leb(data, at)
        for _ in range(count):
            index, at = leb(data, at)
            size, at = leb(data, at)
            names[index] = data[at:at + size].decode()
            at += size
        return names
    return {}


def functions(path):
    with open(path, "rb") as f:
        data = f.read()
    skip, sizes, names = 0, [], {}
    for kind, start, end in sections(data):
        if kind == 2:
            skip = imported(data, start)
        elif kind == 10:
            sizes = bodies(data, start)
        elif kind == 0:
            names = {**names, **function_names(data, start, end)}
    return {names.get(skip + i, str(skip + i)): size for i, size in enumerate(sizes)}


def calls(path):
    tool = os.environ.get("WASM_OPT") or sys.exit("sizes.py: WASM_OPT names no wasm-opt")
    ran = subprocess.run([tool, "--all-features", "--print-call-graph", path, "-o", os.devnull], capture_output=True, text=True)
    if ran.returncode:
        sys.exit(ran.stderr)
    graph = collections.defaultdict(set)
    for a, b in re.findall(r'"([^"]+)" -> "([^"]+)"', ran.stdout):
        graph[a].add(b)
    return graph


def reached(graph):
    """Every function the root reaches, each before those it alone leads to."""
    done, seen, stack = [], {ROOT}, [(ROOT, iter(sorted(graph[ROOT])))]
    while stack:
        name, rest = stack[-1]
        step = next((n for n in rest if n not in seen), None)
        if step is None:
            done.append(name)
            stack.pop()
        else:
            seen.add(step)
            stack.append((step, iter(sorted(graph[step]))))
    return done[::-1]


def dominators(graph, order):
    place = {name: i for i, name in enumerate(order)}
    callers = collections.defaultdict(list)
    for a in order:
        for b in graph[a]:
            callers[b].append(a)

    def common(a, b):
        while a != b:
            while place[a] > place[b]:
                a = over[a]
            while place[b] > place[a]:
                b = over[b]
        return a

    over, moved = {ROOT: ROOT}, True
    while moved:
        moved = False
        for name in order[1:]:
            known = [c for c in callers[name] if c in over]
            best = known[0]
            for c in known[1:]:
                best = common(c, best)
            if over.get(name) != best:
                over[name], moved = best, True
    return over


def main(path, least=6000):
    size, graph = functions(path), calls(path)
    called = {b for bs in graph.values() for b in bs}
    graph[ROOT] = {name for name in size if name not in called or name == "app"}
    order = reached(graph)
    over = dominators(graph, order)
    under = collections.defaultdict(list)
    for name in order[1:]:
        under[over[name]].append(name)
    whole = {}
    for name in reversed(order):
        whole[name] = size.get(name, 0) + sum(whole[n] for n in under[name])

    def show(name, deep):
        for n in sorted(under[name], key=lambda n: -whole[n]):
            if whole[n] < least:
                return
            said = re.sub(r"\$[0-9a-f]{20,}.*", "", n).replace("blood$", "")[:90]
            print("%s%d (%d) %s" % ("  " * deep, whole[n], size.get(n, 0), said))
            show(n, deep + 1)

    print("%d bytes of code; all a function alone brings in (its own)" % whole[ROOT])
    show(ROOT, 0)


if __name__ == "__main__":
    if len(sys.argv) not in (2, 3):
        sys.exit(__doc__)
    main(sys.argv[1], *map(int, sys.argv[2:]))
