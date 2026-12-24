"""Checks that no activation runs past the end of its stack, where it must.

Each activation's stack is a piece of the heap (js/stacks.mjs): one that ran on
below it would write over another's memory. A check of every move of the stack
pointer is sound, and costs bytes and time in every function. So here the last
RESERVE bytes of a stack are kept back: a check stops the module when a frame
begins there, and a function goes without one only where the call graph shows
that whatever runs from a check on, up to the next, needs no more than those.

`guarded` chooses who checks and puts the checks in. `proof` then reads the
module that came of it, and the build fails if it finds a path that is not
covered; it takes nothing from the choice. This is done to the linker's module,
where every move of the pointer looks as LLVM writes one. wasm-opt comes after
it: it may put functions into others, but the moves, the checks and the writes
to memory still happen one after the other as before.

What the proof rests on:
- A function moves the pointer to a place it knows relative to where it found
  it, or else a check goes with the move. Frames all have a size that the build
  knows (shard.py's `sized`), so none begins above the one it is under.
- A frame larger than all that is under the pointer puts the pointer above
  the memory's end, where every use of it stops the module.
- A call through the table may reach every function of its type in the table.
- JavaScript comes in only by `Activations`, which says the stack's limits
  first: `__set_stack_limits` checks that the pointer is not in the reserve.
- LLVM's functions that call none use up to 128 bytes under the pointer without
  moving it.
"""
from wasm import CODE, ELEMENT, EXPORT, FUNCTION, GLOBAL, IMPORT, TYPE, fail, leb, signed, signed_leb, unsigned_leb

RESERVE = 8 * 1024
RED_ZONE = 128
SET_LIMITS = b"__set_stack_limits"
NAMES = ["__stack_check", "__set_stack_limits"]  # what `guarded` adds, in that order


class Module:
    def __init__(self, parts, pointer):
        by = dict(parts)
        self.pointer = pointer
        self.types, at = [], 0
        count, at = leb(by[TYPE], 0)
        for _ in range(count):
            start = at
            if by[TYPE][at] != 0x60:
                fail("a type that is no function's")
            at += 1
            for _ in range(2):
                n, at = leb(by[TYPE], at)
                at += n
            self.types.append(by[TYPE][start:at])
        self.of = []  # each function's type
        self.imported = 0
        body = by[IMPORT]
        count, at = leb(body, 0)
        for _ in range(count):
            for _ in range(2):
                n, at = leb(body, at)
                at += n
            kind, at = body[at], at + 1
            if kind != 0:
                fail("an import that is no function")
            n, at = leb(body, at)
            self.of.append(n)
            self.imported += 1
        count, at = leb(by[FUNCTION], 0)
        for _ in range(count):
            n, at = leb(by[FUNCTION], at)
            self.of.append(n)
        self.tabled = set()
        body = by.get(ELEMENT, b"\0")
        count, at = leb(body, 0)
        for _ in range(count):
            flags, at = leb(body, at)
            if flags != 0 or body[at] != 0x41:
                fail("a table filled in a way this does not know")
            _, at = leb(body, at + 1)
            n, at = leb(body, at + 1)
            for _ in range(n):
                f, at = leb(body, at)
                self.tabled.add(f)
        self.bodies = []
        body = by[CODE]
        count, at = leb(body, 0)
        for _ in range(count):
            n, at = leb(body, at)
            self.bodies.append(body[at:at + n])
            at += n


def instructions(body):
    """(start, end, opcode, what it names) of each instruction of a function."""
    groups, at = leb(body, 0)
    for _ in range(groups):
        _, at = leb(body, at)
        at += 1
    end = len(body)
    while at < end:
        start, op, said = at, body[at], None
        at += 1
        if op in (0x02, 0x03, 0x04):
            _, at = leb(body, at)
        elif op in (0x0C, 0x0D, 0x10, 0x20, 0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0xD2):
            said, at = leb(body, at)
        elif op == 0x0E:
            n, at = leb(body, at)
            said = set()
            for _ in range(n + 1):
                label, at = leb(body, at)
                said.add(label)
        elif op == 0x11:
            said, at = leb(body, at)
            _, at = leb(body, at)
        elif op == 0x1C:
            n, at = leb(body, at)
            at += n
        elif op in (0x3F, 0x40, 0xD0):
            at += 1
        elif 0x28 <= op <= 0x3E:
            _, at = leb(body, at)
            _, at = leb(body, at)
        elif op == 0x41:
            said, at = signed(body, at)
        elif op == 0x42:
            _, at = leb(body, at)
        elif op == 0x43:
            at += 4
        elif op == 0x44:
            at += 8
        elif op == 0xFC:
            sub, at = leb(body, at)
            for _ in range({8: 2, 10: 2, 12: 2, 14: 2}.get(sub, 1 if sub > 7 else 0)):
                _, at = leb(body, at)
        elif op == 0xFD:
            sub, at = leb(body, at)
            if sub <= 11 or 84 <= sub <= 93:
                _, at = leb(body, at)
                _, at = leb(body, at)
                at += 84 <= sub <= 91
            elif sub in (12, 13):
                at += 16
            elif 21 <= sub <= 34:
                at += 1
        elif op in (0x12, 0x13) or 0x06 <= op <= 0x0A or 0x14 <= op <= 0x19 or 0xC5 <= op:
            fail("an instruction this does not know: %#x" % op)
        yield start, at, op, said


def joined(a, b):
    """Two states that may both be the one here. Of the locals only those stay
    that hold the same level either way."""
    if a is None or b is None:
        return b if a is None else a
    return a[0] | b[0], {local: level for local, level in a[1].items() if b[1].get(local) == level}


class Moves:
    """What one function does with the stack pointer. A `level` is a place on
    the stack, in bytes from where the pointer was on entry: 0, or less. A
    state is None where nothing gets to, or else
    - where the pointer may be: a set of (level, or None for one not known;
      whether a check has found that place, or one below it, above the reserve)
    - the locals that hold a level, each with its own."""

    def __init__(self, body, pointer, check):
        self.pointer, self.check = pointer, check
        self.moves = []       # (start, end) of each that goes down, unchecked
        self.checks = 0
        self.lost = False     # an unchecked move to a place this cannot tell
        self.deepest = 0      # how far down it moves it, unchecked
        # by how much a level may be lower than the place: a frame on a round
        # address begins up to this much above the level it is taken for
        self.slack = 0
        # what it calls -> how far down the pointer is then, at most (None:
        # only where a check covers it), and whether it may be as on entry
        self.calls = {}
        code = list(instructions(body))
        if not any(op in (0x23, 0x24) and said == pointer for _, _, op, said in code):
            for _, _, op, said in code:
                if op in (0x10, 0x11):
                    self.calls[op, said] = (0, True)
            return
        # the state where each loop begins grows until a reading adds nothing
        self.heads, before = {}, None
        while before != self.heads:
            before = dict(self.heads)
            self.read(code)

    def read(self, code):
        self.moves, self.calls, self.checks, self.deepest, self.lost = [], {}, 0, 0, False
        now, blocks, last, before = (frozenset([(0, False)]), {}), [["block", None, None]], None, None
        for i, (start, end, op, said) in enumerate(code):
            value = None  # what it leaves: a level, ("const", n), or None for anything else
            if op == 0x03:
                now = self.heads[i] = joined(self.heads.get(i), now)
                blocks.append(["loop", i, None])
            elif op in (0x02, 0x04):
                blocks.append(["if" if op == 0x04 else "block", None, now])
            elif op == 0x05:
                blocks[-1][1] = joined(blocks[-1][1], now)
                now, blocks[-1][0] = blocks[-1][2], "else"
            elif op == 0x0B:
                kind, state, at_if = blocks.pop()
                if kind != "loop":
                    now = joined(joined(state, now), at_if if kind == "if" else None)
            elif op in (0x0C, 0x0D, 0x0E):
                for depth in said if op == 0x0E else (said,):
                    to = blocks[-1 - depth]
                    if to[0] == "loop":
                        self.heads[to[1]] = joined(self.heads[to[1]], now)
                    else:
                        to[1] = joined(to[1], now)
                now = now if op == 0x0D else None
            elif op in (0x0F, 0x00):
                now = None
            elif op == 0x41:
                value = ("const", said)
            elif now is None:
                pass
            elif op == 0x20:
                value = now[1].get(said)
            elif op in (0x21, 0x22):
                level = last if isinstance(last, int) else None
                if level != now[1].get(said):
                    held = {local: at for local, at in now[1].items() if local != said}
                    now = now[0], held if level is None else {**held, said: level}
                value = last if op == 0x22 else None
            elif op == 0x23 and said == self.pointer:
                levels = {level for level, _ in now[0]}
                value = levels.pop() if len(levels) == 1 else None
            elif op in (0x6A, 0x6B) and isinstance(last, tuple) and isinstance(before, int):
                value = before + (last[1] if op == 0x6A else -last[1])
            elif op == 0x71 and isinstance(last, tuple) and isinstance(before, int) and last[1] < 0 and -last[1] & -last[1] - 1 == 0:
                value = before + last[1] + 1
                self.slack = max(self.slack, -last[1] - 1)
            elif (op == 0x24 and said == self.pointer) or (op == 0x10 and said == self.check):
                now = self.moved(now[0], last if isinstance(last, int) else None, op == 0x10, (start, end)), now[1]
            elif op in (0x10, 0x11):
                down = [-level for level, safe in now[0] if not safe and level is not None]
                most, entry = self.calls.get((op, said), (None, False))
                self.calls[op, said] = (max(down + ([] if most is None else [most]), default=None), entry or 0 in down)
            last, before = value, last

    def moved(self, now, to, checked, where):
        """The pointer goes to level `to`: where it is then."""
        self.checks += checked
        if checked:
            return frozenset([(to, True)])
        if to is None:
            self.lost = True
            self.moves.append(where)
            return frozenset([(None, False)])
        if to > 0:
            fail("a function that gives back more stack than it took")
        up = all(level is not None and level <= to for level, _ in now)
        if to != 0 and not up:
            self.moves.append(where)
        safe = up and all(safe for _, safe in now)
        if not safe:
            self.deepest = max(self.deepest, -to)
        return frozenset([(to, safe)])


def read(parts, pointer, check=None):
    """The module, and the moves of each function of its own, but not of
    `check`'s: it is what the others' are measured by."""
    module = Module(parts, pointer)
    first = module.imported
    bodies = [b"\0\x0b" if first + i == check else body for i, body in enumerate(module.bodies)]
    return module, [Moves(body, pointer, check) for body in bodies]


def called(module, calls):
    """Whom these calls reach: functions by number, types' tables by type."""
    out = {}
    for (op, said), (down, entry) in calls.items():
        to = module.types[said] if op == 0x11 else said
        if op == 0x10 and said < module.imported:
            continue
        most, was = out.get(to, (None, False))
        out[to] = (down if most is None else most if down is None else max(most, down), was or entry)
    return out


def tables(module):
    """Each type's functions in the table."""
    out = {}
    for f in module.tabled:
        if f >= module.imported:
            out.setdefault(module.types[module.of[f]], {})[f] = 0
    return out


def components(nodes, edges):
    """The strongly connected components, whoever is reached first."""
    number, low, on, stack, out = {}, {}, set(), [], []
    for root in nodes:
        if root in number:
            continue
        work = [(root, iter(edges.get(root, ())))]
        number[root] = low[root] = len(number)
        stack.append(root)
        on.add(root)
        while work:
            node, rest = work[-1]
            for to in rest:
                if to not in nodes:
                    continue
                if to not in number:
                    number[to] = low[to] = len(number)
                    stack.append(to)
                    on.add(to)
                    work.append((to, iter(edges.get(to, ()))))
                    break
                if to in on:
                    low[node] = min(low[node], number[to])
            else:
                work.pop()
                if work:
                    low[work[-1][0]] = min(low[work[-1][0]], low[node])
                if low[node] == number[node]:
                    one = []
                    while not one or one[-1] != node:
                        one.append(stack.pop())
                        on.discard(one[-1])
                    out.append(one)
    return out


def room(moves):
    """What a path may take without a check. With slack, a place counted as
    found by a check may be that much under the one that was."""
    return RESERVE - RED_ZONE - max((m.slack for m in moves), default=0)


def chosen(module, moves):
    """The functions that check: enough that no path without one is a circle,
    or longer than the reserve."""
    first, free = module.imported, room(moves)
    reach = {first + i: called(module, m.calls) for i, m in enumerate(moves)}
    edges = {f: {to: down for to, (down, _) in out.items() if down is not None} for f, out in reach.items()}
    edges.update(tables(module))
    nodes = set(edges)
    who = {first + i for i, m in enumerate(moves) if m.lost}

    def check(f):
        who.add(f)
        edges[f] = {to: 0 for to, (_, entry) in reach[f].items() if entry}

    for f in list(who):
        check(f)
    todo = components(nodes, edges)
    while todo:
        one = todo.pop()
        inside = set(one)
        within = {f: {to: w for to, w in edges[f].items() if to in inside} for f in one}
        come = {}
        for out in within.values():
            for to in out:
                come[to] = come.get(to, 0) + 1
        # those that most of the circles are likely to go through
        able = sorted((f for f in one if any(within[f].values())), key=lambda f: (-come.get(f, 0) * len(within[f]), f))
        if able:
            for f in able[:max(1, len(able) // 50)]:
                check(f)
            todo += components(inside, {f: [to for to in edges[f] if to in inside] for f in one})
    debt = {}
    for one in reversed(components(nodes, edges)):
        most = max(debt.get(f, 0) for f in one)
        for f in one:
            debt[f] = most
            if isinstance(f, int) and f not in who and most + moves[f - first].deepest > free:
                check(f)
        for f in one:
            for to, down in edges[f].items():
                debt[to] = max(debt.get(to, 0), most + down)
    return who


def proof(module, moves):
    """The most that any path takes without a check. Fails where it has no end."""
    first = module.imported
    if any(m.lost for m in moves):
        fail("a move of the stack pointer to nobody knows where, and nobody checks it")
    edges = {first + i: {to: down for to, (down, _) in called(module, m.calls).items() if down is not None} for i, m in enumerate(moves)}
    edges.update(tables(module))
    debt, most = {}, 0
    for one in reversed(components(set(edges), edges)):
        inside, here = set(one), max(debt.get(f, 0) for f in one)
        for f in one:
            if isinstance(f, int):
                most = max(most, here + moves[f - first].deepest)
            for to, down in edges[f].items():
                if to in inside and down:
                    fail("function %d may come round to itself without a check of the stack" % f)
                debt[to] = max(debt.get(to, 0), here + down)
    if most > room(moves):
        fail("a path takes %d bytes of stack without a check, of the %d it may" % (most, room(moves)))
    return most


def guarded(parts, pointer):
    """`parts` with the checks, and with `__set_stack_limits`."""
    module, moves = read(parts, pointer)
    who, first = chosen(module, moves), module.imported
    by = dict(parts)
    check = first + len(module.bodies)
    types, limit = list(module.types), leb(by[GLOBAL], 0)[0]

    def typed(params):
        body = b"\x60" + unsigned_leb(params) + b"\x7f" * params + b"\0"
        if body not in types:
            types.append(body)
        return unsigned_leb(types.index(body))

    sp, end = unsigned_leb(pointer), unsigned_leb(limit)
    # (to): the stack pointer goes there, if it is above the reserve
    stops = b"\x49\x04\x40\x00\x0b"  # i32.lt_u if unreachable end
    checks = b"\0\x20\0\x23" + end + stops + b"\x20\0\x24" + sp + b"\x0b"
    # (top, end): the stack that is run on from now on
    limits = (b"\0\x20\x01\x41" + signed_leb(RESERVE) + b"\x6a\x24" + end + b"\x23" + sp + b"\x23" + end + stops + b"\x0b")
    call, bodies = b"\x10" + unsigned_leb(check), []
    for i, body in enumerate(module.bodies):
        if first + i in who:
            out, at = b"", 0
            for start, stop in moves[i].moves:
                out, at = out + body[at:start] + call, stop
            body = out + body[at:]
        bodies.append(body)
    added = {
        FUNCTION: typed(1) + typed(2),
        GLOBAL: b"\x7f\x01\x41\0\x0b",
        EXPORT: unsigned_leb(len(SET_LIMITS)) + SET_LIMITS + b"\0" + unsigned_leb(check + 1),
    }

    def more(kind, body):
        if kind == TYPE:
            return unsigned_leb(len(types)) + b"".join(types)
        if kind == CODE:
            bodies.extend([checks, limits])
            return unsigned_leb(len(bodies)) + b"".join(unsigned_leb(len(b)) + b for b in bodies)
        if kind in added:
            count, at = leb(body, 0)
            return unsigned_leb(count + {FUNCTION: 2}.get(kind, 1)) + body[at:] + added[kind]
        return body

    done = [(kind, more(kind, body)) for kind, body in parts]
    most = proof(*read(done, pointer, check))
    print("stack: %d of %d functions check it, and at most %d bytes are used without" % (len(who), len(moves), most))
    return done
