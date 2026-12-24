"""Whether the activations of a module may share stacks.

An activation is one call into Blood. Its frames are in two places: V8 keeps
the Wasm ones, and what a frame has an address for is in the module's memory,
in the activation's stack. V8 knows nothing of that one. When many wait at
once, js/stacks.mjs gives the stack of one that waits to another: it copies
the first one's words out, and back to the same addresses later. So the first
one's frames *are* needed again; what must hold is that nobody looks at them,
or writes to them, while they are away. Who could:

* Its own code. It does not run while it waits. It runs again when the import
  that waited returns, and in optimized code the very next instruction is the
  call of `w_resumed`, which has the words back before it returns (`bring`).
  `resumed_at_once` reads the finished module, and says yes only where that is
  so for every import that waits. The result goes from the one call to the
  other on Wasm's own stack, which is not in the memory. Code that is not
  optimized puts it in a frame first: there the answer is no.
* The host, with what the import was given to write to. It writes when the
  wait is over (`read`, js/activations.mjs), and `bring`s the words first.
* A branch of `join` or `select`, which may use what is around it. Its place
  knows the one it is `under`, and that one's words are brought with its own,
  each time it goes on; and a branch never gets a stack that one it is under
  has its place in. Nothing else of Blood's can have the address of a frame: a
  borrow does not outlive its call, and what does (a `RefCell`, a lock, a task)
  is on the heap or the host's.

And at each way a wait can end:

* It is dropped, or its request is cancelled. Blood has no code that runs
  then. The words are forgotten where they are away, and the stack is left
  alone, since another's are in it. If V8 does come back to the call,
  `w_resumed` throws, before anything is brought: Blood catches nothing, so no
  frame looks at the stack.
* Something traps, in this activation or another. The instance is not used
  again: `w_resumed` throws for each that was waiting.

What stays on a stack longer than a call is an object's state: its
constructor's frames, above `top`. A constructor gets a stack nobody has a
place in, and may not wait; those who come after start below its frames, and
copy nothing of them.

Where any of it is not shown, each activation has its own stack: an
instruction this does not know, an import that waits and is called through a
table, or handed on, a call of one that something else follows. It costs
memory, and is as right.
"""
import sys

IMPORT, EXPORT, START, ELEMENT, CODE = 2, 7, 8, 9, 10
CALL, REF_FUNC = 0x10, 0xD2
WAITS, RESUMED = b"_wait", b"w_resumed"


class NotShown(Exception):
    """Why a module's activations each have a stack of their own."""


def leb(data, at):
    """An unsigned number, and where it ends."""
    value = shift = 0
    while True:
        byte = data[at]
        value |= (byte & 0x7F) << shift
        at, shift = at + 1, shift + 7
        if byte < 0x80:
            return value, at


def sections(wasm):
    at = 8
    while at < len(wasm):
        size, start = leb(wasm, at + 1)
        yield wasm[at], wasm[start:start + size]
        at = start + size


def imported(body):
    """The names of the functions the host gives, in their order."""
    (count, at), names = leb(body, 0), []
    for _ in range(count):
        for _ in range(2):
            size, at = leb(body, at)
            name, at = bytes(body[at:at + size]), at + size
        if body[at] != 0:
            raise NotShown("%s is an import, and no function" % name.decode())
        _, at = leb(body, at + 1)
        names.append(name)
    return names


def exported(body):
    """The functions the host may call by name."""
    count, at = leb(body, 0)
    for _ in range(count):
        size, at = leb(body, at)
        kind = body[at + size]
        index, at = leb(body, at + size + 1)
        if kind == 0:
            yield index


def tabled(body):
    """The functions in the module's table."""
    count, at = leb(body, 0)
    for _ in range(count):
        # an offset that is a number, and functions by their numbers: what the linker writes
        if body[at] != 0 or body[at + 1] != 0x41:
            raise NotShown("a table's part of a kind this does not know")
        _, at = leb(body, at + 2)
        if body[at] != 0x0B:
            raise NotShown("a table's part whose place this does not know")
        functions, at = leb(body, at + 1)
        for _ in range(functions):
            index, at = leb(body, at)
            yield index


# how many numbers follow an instruction; none follow the others that are known
NUMBERS = {0x02: 1, 0x03: 1, 0x04: 1, 0x0C: 1, 0x0D: 1, CALL: 1, 0x11: 2, **dict.fromkeys(range(0x20, 0x27), 1),
           **dict.fromkeys(range(0x28, 0x3F), 2), 0x3F: 1, 0x40: 1, 0x41: 1, 0x42: 1, 0xD0: 1, REF_FUNC: 1}
PLAIN = {0x00, 0x01, 0x05, 0x0B, 0x0F, 0x1A, 0x1B, 0xD1, *range(0x45, 0xC5)}
# those of 0xFC: conversions, and what is done to memories and tables
MEMORY = {**dict.fromkeys(range(8), 0), 8: 2, 9: 1, 10: 2, 11: 1, 12: 2, 13: 1, 14: 2, 15: 1, 16: 1, 17: 1}


def instructions(body):
    """Each instruction of a function, with the last number it has."""
    groups, at = leb(body, 0)
    for _ in range(groups):
        _, at = leb(body, at)
        at += 1
    while at < len(body):
        op, at, number = body[at], at + 1, None
        if op in NUMBERS:
            for _ in range(NUMBERS[op]):
                number, at = leb(body, at)
        elif op == 0x0E:
            count, at = leb(body, at)
            for _ in range(count + 1):
                _, at = leb(body, at)
        elif op == 0x1C:
            count, at = leb(body, at)
            at += count
        elif op in (0x43, 0x44):
            at += 4 if op == 0x43 else 8
        elif op == 0xFC:
            which, at = leb(body, at)
            if which not in MEMORY:
                raise NotShown("an instruction this does not know: 0xfc %d" % which)
            for _ in range(MEMORY[which]):
                _, at = leb(body, at)
        elif op == 0xFD:
            which, at = leb(body, at)
            if which > 0x113:
                raise NotShown("an instruction this does not know: 0xfd %d" % which)
            if which <= 11 or 84 <= which <= 93:
                _, at = leb(body, at)
                _, at = leb(body, at)
                at += 84 <= which <= 91
            elif which in (12, 13):
                at += 16
            elif 21 <= which <= 34:
                at += 1
        elif op not in PLAIN:
            raise NotShown("an instruction this does not know: %#x" % op)
        yield op, number


def show(wasm):
    """Raises `NotShown` unless `w_resumed` follows every wait at once."""
    parts = {}
    for kind, body in sections(wasm):
        parts.setdefault(kind, body)
    names = imported(parts.get(IMPORT, b"\0"))
    waits = {i for i, name in enumerate(names) if name.endswith(WAITS)}
    handed = {*exported(parts.get(EXPORT, b"\0")), *tabled(parts.get(ELEMENT, b"\0"))}
    if START in parts:
        handed.add(leb(parts[START], 0)[0])
    for index in waits & handed:
        raise NotShown("%s is in a table, or exported" % names[index].decode())
    resumed = names.index(RESUMED) if RESUMED in names else None
    code = parts.get(CODE, b"\0")
    count, at = leb(code, 0)
    for _ in range(count):
        size, at = leb(code, at)
        waited = None
        # and what is after the last is no call either
        for op, number in (*instructions(code[at:at + size]), (None, None)):
            if waited is not None and (op, number) != (CALL, resumed):
                raise NotShown("something is done between %s and w_resumed" % names[waited].decode())
            if op == REF_FUNC and number in waits:
                raise NotShown("%s is handed on" % names[number].decode())
            waited = number if op == CALL and number in waits else None
        at += size


def resumed_at_once(wasm):
    """Whether it is shown; if not, says why."""
    try:
        show(wasm)
    except (NotShown, IndexError) as why:
        print("waits.py: each activation has its own stack: %s" % why, file=sys.stderr)
        return False
    return True
