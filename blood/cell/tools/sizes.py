#!/usr/bin/env python3
"""What the bytes of the cell's modules are, by cause.

  sizes.py build OUT [MODULE…]   each module's release (worker/build.py's own
                                 wasm-opt -O3 --stack-check), its functions
                                 named, as OUT/MODULE.wasm
  sizes.py causes OUT/MODULE.wasm…   a table: the bytes by cause
  sizes.py top OUT/MODULE.wasm [N] [TEXT]   its largest functions, those whose
                                 name holds TEXT
  sizes.py groups OUT/MODULE.wasm [N] [TEXT]   the same, all instances of one
                                 generic function together
  sizes.py held OUT/MODULE.wasm.raw [N] [TEXT]   what would go with each
                                 function: its bytes and those of all that only
                                 it reaches (the module before wasm-opt, which
                                 puts what one caller has into that caller)
  sizes.py callers OUT/MODULE.wasm.raw TEXT   who calls those whose name holds
                                 TEXT, and how often

MODULE is a root's name without its cell_ (main, registry, …). WASM_OPT names
binaryen's wasm-opt.
"""
import collections, gzip, importlib.util, os, re, subprocess, sys

BLOOD = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
MODULES = {"main": 8_000_000, "admin": 2_000_000, "search_index": 700_000, "computer": 2_500_000, "registry": 3_000_000, "finite_agent": 3_200_000, "cleaner": 650_000}


def builder():
    """worker/build.py's functions, without running it."""
    at = os.path.join(BLOOD, "worker", "build.py")
    spec = importlib.util.spec_from_loader("worker_build", loader=None)
    made = importlib.util.module_from_spec(spec)
    made.__file__ = at
    source = open(at).read()
    exec(compile(source.replace("\nmain(sys.argv[1:])\n", "\n"), at, "exec"), made.__dict__)
    return made


def names_of(b, parts, where):
    """A "name" section of the linker's names, whole."""
    leb, unsigned = b.leb, b.unsigned_leb
    body = next((x for k, x in parts if k == b.IMPORT), b"\0")
    imported, (count, at) = 0, leb(body, 0)
    for _ in range(count):
        for _ in range(2):
            size, at = leb(body, at)
            at += size
        kind, at = body[at], at + 1
        if kind == 0:
            imported, (_, at) = imported + 1, leb(body, at)
        elif kind in (1, 2):
            at += kind == 1
            most, (_, at) = body[at] & 1, leb(body, at + 1)
            at = leb(body, at)[1] if most else at
        else:
            at += 2
    names = [m.group(1) for m in re.finditer(r"^ +- +\S+ +\S+ +\S+:\((\S+)\)$", where, re.M)]
    if len(names) != leb(next(x for k, x in parts if k == b.CODE), 0)[0]:
        sys.exit("sizes.py: the map does not name every function")
    said = b"".join(unsigned(imported + i) + unsigned(len(n.encode())) + n.encode() for i, n in enumerate(names))
    said = unsigned(len(names)) + said
    pointer = b.exported_global(next(x for k, x in parts if k == b.EXPORT), b"__stack_pointer")
    one = unsigned(1) + unsigned(pointer) + unsigned(15) + b"__stack_pointer"
    return b.CUSTOM, b"\x04name\x01" + unsigned(len(said)) + said + b"\x07" + unsigned(len(one)) + one


def build(out, modules, opt=None):
    b = builder()
    tool = os.environ.get("WASM_OPT") or sys.exit("sizes.py: WASM_OPT names no wasm-opt")
    os.makedirs(out, exist_ok=True)
    for name in modules:
        raw, where = b.built(os.path.join(BLOOD, "cell_" + name if os.path.isdir(os.path.join(BLOOD, "cell_" + name)) else name), False, opt)
        parts = [p for p in b.sections(raw) if p[0] != b.CUSTOM]
        to = os.path.join(out, name + ".wasm")
        with open(to + ".raw", "wb") as f:
            f.write(b.module(parts + [names_of(b, parts, where)]))
        subprocess.run([tool, to + ".raw", "-o", to, "-g", "-O3", "--stack-check", *b.FEATURES], check=True)
        plain = os.path.join(out, name + ".release")
        subprocess.run([tool, to, "-o", plain, "--strip-debug", *b.FEATURES], check=True)
        said(name, plain)


def said(name, path):
    data = open(path, "rb").read()
    budget = MODULES.get(name)
    print("%-13s %9d bytes %9d gzip%s" % (name, len(data), len(gzip.compress(data, 9)), "" if not budget else "   budget %d, %.2f of it" % (budget, len(data) / budget)), flush=True)


def functions(path):
    """Every function's name and bytes, and the other sections' bytes."""
    b = builder()
    data = open(path, "rb").read()
    parts = b.sections(data)
    leb = b.leb
    skip, sizes, names, other = 0, [], {}, collections.Counter()
    for kind, body in parts:
        if kind == b.IMPORT:
            count, at = leb(body, 0)
            for _ in range(count):
                for _ in range(2):
                    size, at = leb(body, at)
                    at += size
                k, at = body[at], at + 1
                if k == 0:
                    skip, (_, at) = skip + 1, leb(body, at)
                elif k in (1, 2):
                    at += k == 1
                    most, (_, at) = body[at] & 1, leb(body, at + 1)
                    at = leb(body, at)[1] if most else at
                else:
                    at += 2
        if kind == b.CODE:
            count, at = leb(body, 0)
            for _ in range(count):
                size, at = leb(body, at)
                sizes.append(size)
                at += size
        elif kind == b.CUSTOM and body[1:5] == b"name":
            at = 5
            while at < len(body):
                k, (size, start) = body[at], leb(body, at + 1)
                if k == 1:
                    count, p = leb(body, start)
                    for _ in range(count):
                        i, p = leb(body, p)
                        n, p = leb(body, p)
                        names[i] = body[p:p + n].decode()
                        p += n
                at = start + size
        elif kind != b.CUSTOM:
            other[{1: "types", 2: "imports", 3: "functions", 4: "table", 6: "globals", 7: "exports", 9: "elements", 11: "data"}.get(kind, "section %d" % kind)] += len(body)
    return [(names.get(skip + i, "#%d" % (skip + i)), n) for i, n in enumerate(sizes)], other


def short(name):
    return re.sub(r"\$[0-9a-f]{32}$", "", re.sub(r"^blood\$", "", name))


# A whole function's cause, by its name: the first that fits.
WHOLE = [(said, re.compile(p)) for said, p in [
    ("JSON: a type's reader or writer", r"_Json_for_|\.Json_for_|js\.(decode|encode)|std\.json\.(decode|encode)_|codec\.|_Shape_for_|_Serde_for_|^shape\.(text|bytes|decode|decode_bytes|read|of|all)\b"),
    ("JSON: what all types share", r"^std\.json|^std\.(skip_|read_|write_|get_|put_|json_|lex_|finish_|stop_|match_null|validate_utf8|try_push_leaf)|base_js\.|^js\.|^shape\."),
    ("letting go of a type", r"^__blood_(drop|retain|clone)"),
    ("a type shown as text", r"Show_for_|Debug_for_|\.show"),
    ("maps, lists and sorts by type", r"^std\.(btree|Map|Set|Vec|map_|set_|swiss|hash|sort|slice)|sorted\.|seq\."),
    ("std's texts, numbers, addresses", r"^std\."),
    ("the runtime", r"^__|^mem|^qfn_|^blood_"),
]]
# A piece of any other function, by the call it makes ready.
PIECE = [(said, re.compile(p)) for said, p in [
    ("inside code: letting go of values", r"str_free_val|buf_free|__blood_drop|__blood_retain|str_block_take|box_free"),
    ("inside code: building texts", r"str_push|push_u64|push_i64|Show_for|text\.push|str_join|#copy"),
    ("inside code: cloning texts and values", r"str_clone|__blood_clone|\.clone|str_copy"),
    ("inside code: JSON", r"^std\.json|Json_for|base_js\.|^js\.|^shape\.|Serde_for|^std\.(skip_|read_|write_|get_|put_|json_|lex_|finish_|stop_|match_null)"),
    ("inside code: lists and maps", r"^std\.(btree|Map|Set|Vec|hash)|buf_grow|sorted\.|seq\."),
]]
REST = "code itself"


def instructions(leb, body, at, end):
    """(offset, opcode, callee) of each instruction from `at`."""
    while at < end:
        start, op = at, body[at]
        at += 1
        callee = None
        if op in (0x02, 0x03, 0x04):  # block, loop, if: a type
            _, at = leb(body, at)
        elif op in (0x0C, 0x0D, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0xD0, 0xD2, 0x08):
            _, at = leb(body, at)
        elif op == 0x0E:  # br_table
            n, at = leb(body, at)
            for _ in range(n + 1):
                _, at = leb(body, at)
        elif op == 0x10:
            callee, at = leb(body, at)
        elif op == 0x11:
            _, at = leb(body, at)
            _, at = leb(body, at)
            callee = -1
        elif op == 0x1C:
            n, at = leb(body, at)
            at += n
        elif 0x28 <= op <= 0x3E:
            _, at = leb(body, at)
            _, at = leb(body, at)
        elif op in (0x3F, 0x40):
            at += 1
        elif op in (0x41, 0x42):
            _, at = leb(body, at)
        elif op == 0x43:
            at += 4
        elif op == 0x44:
            at += 8
        elif op == 0xFC:
            sub, at = leb(body, at)
            if sub in (8, 10, 12, 14):
                _, at = leb(body, at)
                _, at = leb(body, at)
                callee = -2 if sub == 10 else None
            elif sub > 7:
                _, at = leb(body, at)
        elif op == 0xFD:
            sub, at = leb(body, at)
            if sub <= 11 or sub in (92, 93):
                _, at = leb(body, at)
                _, at = leb(body, at)
            elif sub in (12, 13):
                at += 16
            elif 21 <= sub <= 34:
                at += 1
            elif 84 <= sub <= 91:
                _, at = leb(body, at)
                _, at = leb(body, at)
                at += 1
        elif op == 0xFE:
            sub, at = leb(body, at)
            if sub == 3:
                at += 1
            else:
                _, at = leb(body, at)
                _, at = leb(body, at)
        yield start, op, callee
    if at != end:
        sys.exit("sizes.py: a function read past its end")


def cut(path):
    """Bytes by cause, and for each cause the functions it is most of."""
    b = builder()
    data = open(path, "rb").read()
    leb = b.leb
    listed, others = functions(path)
    body = next(x for k, x in b.sections(data) if k == b.CODE)
    count, at = leb(body, 0)
    by, calls = collections.Counter(), collections.Counter()
    skip = skipped(path)
    named = {skip + i: short(n) for i, (n, _) in enumerate(listed)}
    kinds = {}

    def piece(callee):
        if callee not in kinds:
            name = "#copy" if callee == -2 else named.get(callee, "")
            kinds[callee] = next((said for said, p in PIECE if p.search(name)), REST)
        return kinds[callee]

    for name, _ in listed:
        size, start = leb(body, at)
        at = start + size
        name = short(name)
        whole = next((said for said, p in WHOLE if p.search(name)), None)
        if whole:
            by[whole] += size
            calls[whole] += 1
            continue
        locals_, p = leb(body, start)
        for _ in range(locals_):
            _, p = leb(body, p)
            p += 1
        since = start
        for where, op, callee in instructions(leb, body, p, at):
            if callee is not None:
                nxt = where + 1
                kind = piece(callee)
                calls[kind] += 1
                by[kind] += nxt - since
                since = nxt
        by[REST] += at - since
    for k, n in others.items():
        by["section: " + k] += n
    return by, calls


def skipped(path):
    """How many functions the module imports."""
    b = builder()
    body = next(x for k, x in b.sections(open(path, "rb").read()) if k == b.IMPORT)
    n, (count, at) = 0, b.leb(body, 0)
    for _ in range(count):
        for _ in range(2):
            size, at = b.leb(body, at)
            at += size
        kind, at = body[at], at + 1
        if kind == 0:
            n, (_, at) = n + 1, b.leb(body, at)
        elif kind in (1, 2):
            at += kind == 1
            most, (_, at) = body[at] & 1, b.leb(body, at + 1)
            at = b.leb(body, at)[1] if most else at
        else:
            at += 2
    return n


def graph(path):
    """Each function's name, its bytes, and how often it calls which others."""
    b = builder()
    leb = b.leb
    listed, _ = functions(path)
    body = next(x for k, x in b.sections(open(path, "rb").read()) if k == b.CODE)
    count, at = leb(body, 0)
    skip = skipped(path)
    calls = []
    for _ in listed:
        size, start = leb(body, at)
        at = start + size
        locals_, p = leb(body, start)
        for _ in range(locals_):
            _, p = leb(body, p)
            p += 1
        calls.append(collections.Counter(c - skip for _, _, c in instructions(leb, body, p, at) if c is not None and c >= skip))
    return [short(n) for n, _ in listed], [n for _, n in listed], calls


def dominators(calls):
    """For each function the last one every way to it goes through; `-1` for
    those that nobody calls (exports, and what is called by its address)."""
    n = len(calls)
    called = set(c for some in calls for c in some)
    roots = [i for i in range(n) if i not in called]
    order, seen = [], set()
    for r in roots:
        if r in seen:
            continue
        seen.add(r)
        stack = [(r, iter(calls[r]))]
        while stack:
            at, rest = stack[-1]
            nxt = next((c for c in rest if c not in seen), None)
            if nxt is None:
                order.append(at)
                stack.pop()
            else:
                seen.add(nxt)
                stack.append((nxt, iter(calls[nxt])))
    order.reverse()
    place = {f: i + 1 for i, f in enumerate(order)}
    place[-1] = 0
    before = collections.defaultdict(list)
    for f in order:
        for c in calls[f]:
            before[c].append(f)
    for r in roots:
        before[r].append(-1)
    of = {-1: -1}
    changed = True
    while changed:
        changed = False
        for f in order:
            new = None
            for p in before[f]:
                if p not in of:
                    continue
                if new is None:
                    new = p
                    continue
                a, b = p, new
                while a != b:
                    while place[a] > place[b]:
                        a = of[a]
                    while place[b] > place[a]:
                        b = of[b]
                new = a
            if of.get(f) != new:
                of[f] = new
                changed = True
    return order, of


def held(path, most, text):
    names, sizes, calls = graph(path)
    order, of = dominators(calls)
    whole = {f: sizes[f] for f in order}
    for f in reversed(order):
        if of[f] != -1:
            whole[of[f]] += whole[f]
    shown = 0
    for f in sorted(order, key=lambda f: -whole[f]):
        if text in names[f]:
            print("%8d %8d  %s  < %s" % (whole[f], sizes[f], names[f][:90], names[of[f]][:60] if of[f] != -1 else "-"))
            shown += 1
            if shown == most:
                return


def callers(path, text):
    names, sizes, calls = graph(path)
    for f, name in enumerate(names):
        if text in name:
            print("%8d  %s" % (sizes[f], name[:120]))
            for i, some in enumerate(calls):
                if f in some:
                    print("%16d of %s" % (some[f], names[i][:110]))


def causes(paths):
    cuts = [cut(p) for p in paths]
    rows = collections.Counter()
    for by, _ in cuts:
        rows.update(by)
    print("| bytes (pieces) | " + " | ".join(os.path.basename(p).split(".")[0] for p in paths) + " |")
    print("|---|" + "---|" * len(paths))
    for said, _ in rows.most_common():
        print("| %s | %s |" % (said, " | ".join("%s (%s)" % (format(by[said], ","), format(calls[said], ",")) if calls[said] else format(by[said], ",") for by, calls in cuts)))
    print("| all | %s |" % " | ".join(format(sum(by.values()), ",") for by, _ in cuts))


def main(argv):
    if len(argv) >= 2 and argv[0] == "build":
        opt = next((a[6:] for a in argv if a.startswith("--opt=")), None)
        rest = [a for a in argv[2:] if not a.startswith("--")]
        return build(argv[1], rest or list(MODULES), opt)
    if len(argv) >= 2 and argv[0] == "causes":
        return causes(argv[1:])
    if len(argv) >= 2 and argv[0] in ("top", "groups"):
        all_of, other = functions(argv[1])
        most = int(argv[2]) if len(argv) > 2 else 40
        text = argv[3] if len(argv) > 3 else ""
        sized, count = collections.Counter(), collections.Counter()
        for n, size in all_of:
            n = n if argv[0] == "top" else short(n)
            if text in n:
                sized[n] += size
                count[n] += 1
        print("%d functions, %d bytes; %s" % (sum(count.values()), sum(sized.values()), dict(other)))
        for n, size in sized.most_common(most):
            print("%8d %5d  %s" % (size, count[n], n[:150]))
        return
    if len(argv) >= 2 and argv[0] == "held":
        return held(argv[1], int(argv[2]) if len(argv) > 2 else 40, argv[3] if len(argv) > 3 else "")
    if len(argv) == 3 and argv[0] == "callers":
        return callers(argv[1], argv[2])
    sys.exit(__doc__)


if __name__ == "__main__":
    main(sys.argv[1:])
