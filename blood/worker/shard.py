#!/usr/bin/env python3
"""What becomes of one shard of a program before LLVM sees it.

  shard.py IN.ll OUT      OUT: LLVM's bitcode

`blood build` gives its C compiler each shard as text, in spellings of its own
that are always the same. Two things are changed there: runtime.py exchanges
parts of the runtime, and `direct` has a function that gives back a value of
three words or more, a `str` above all, write it where it is to go.

Wasm's functions give back one word. LLVM turns such a result into a hidden
place that the caller makes: the function writes four words there, and its
caller reads the four and writes them where they belong. LLVM sees that only
when it is too late to do better. Written out here as what it is, a pointer to
the place, the copies are ordinary ones, and most of them fall away.
"""
import collections, hashlib, os, re, subprocess, sys

import runtime

# a result of three words or more
WORD = r"(?:ptr|i1|i8|i16|i32|i64|double|float)"
MANY = r"\{ %s(?:, %s){2,} \}" % (WORD, WORD)
HEAD = re.compile(r"^(define|declare)([^@{]*) (%s) (@[^(]+)\((.*)$" % MANY)
CALL = re.compile(r"^  (%%[\w.]+) = (?:tail )?call([^@%%{]*) (%s) ([@%%][^(]+)\((.*)$" % MANY)
LOAD = re.compile(r"^  (%%[\w.]+) = load (%s), ptr (%%[\w.]+), align (\d+)$" % MANY)
STORE = re.compile(r"^  store (%s) (%%[\w.]+), ptr (%%[\w.]+), align (\d+)$" % MANY)
RET = re.compile(r"^  ret (%s) (.+)$" % MANY)
# any other line that has to do with such a result
MISSED = re.compile(r"^(?:define|declare)\b[^@]* %s @(?!llvm\.)|\b(?:call|invoke)\b[^@%%{]* %s (?!@llvm\.)|^\s*ret %s" % (MANY, MANY, MANY))
WORDS = {"ptr": 4, "i32": 4, "i64": 8, "double": 8, "float": 4, "i16": 2, "i8": 1, "i1": 1}
# the two places may share bytes: an enum is opened where it lies
COPY = "  call void @llvm.memmove.p0.p0.i64(ptr align %d %s, ptr align %d %s, i64 %d, i1 false)"
# where a result's place begins and ends to matter: places that never do at
# once may be the same bytes of the stack
FROM, UNTIL = ("  call void @llvm.lifetime.%s.p0(ptr %%s)" % end for end in ("start", "end"))
KNOWN = ["declare void @llvm.memmove.p0.p0.i64(ptr writeonly captures(none), ptr readonly captures(none), i64, i1 immarg) nounwind",
         "declare void @llvm.lifetime.start.p0(ptr captures(none)) nounwind", "declare void @llvm.lifetime.end.p0(ptr captures(none)) nounwind"]

# What Blood says a function does with memory, and what it does once it writes
# its result there. LLVM drops the write if it is told of reading only.
MEMORY = {
    "memory(none)": "memory(argmem: write)",
    "memory(argmem: read)": "memory(argmem: readwrite)",
    "memory(read)": "memory(read, argmem: readwrite)",
}


def size(kind):
    """The bytes of a struct as Wasm lays it out."""
    at = most = 0
    for word in kind[2:-2].split(", "):
        n = WORDS[word]
        at, most = (at + n - 1) // n * n + n, max(most, n)
    return (at + most - 1) // most * most


def place(kind):
    """What is said of the pointer to a result's place. `noalias`: nobody else
    knows of it, since each call has one of its own."""
    return "ptr noalias nonnull align 8 dereferenceable(%d)" % size(kind)


def given(kind, name, rest):
    """A list of parameters or arguments and what is said behind it, with the
    result's place, `name`, in front."""
    said = re.sub(r"memory\([^()]*\)", lambda found: MEMORY[found.group(0)], rest)
    if re.search(r"\b(?:readnone|readonly|writeonly)\b", said[said.rindex(")"):]):
        raise ValueError("what does this say of memory: " + rest)
    return "%s%s%s%s" % (place(kind), name, "" if said.startswith(")") else ", ", said)


def body(lines):
    """A function's lines, without the values of many members that only go
    from one place to another."""
    head = HEAD.match(lines[0])
    if head:
        _, how, kind, name, rest = head.groups()
        lines[0] = "define%s void %s(%s" % (how, name, given(kind, " %.result", rest))
    text = "\n".join(lines)
    if not re.search(r"(?:call|load|ret)[^@%%{\n]* %s" % MANY, text):
        return lines
    used = collections.Counter(re.findall(r"%[\w.]+", text))
    out, places, at = [], [], 0

    def goes(value, kind, source, align):
        """`value` is at `source`: straight on to the only place that wants it,
        where the next line says so, or else a value as before."""
        nonlocal at
        following = lines[at] if at < len(lines) else ""
        store, ret = STORE.match(following), RET.match(following)
        if used[value] == 2 and store and store.group(2) == value:
            at += 1
            out.append(COPY % (int(store.group(4)), store.group(3), align, source, size(kind)))
        elif used[value] == 2 and ret and ret.group(2) == value:
            at += 1
            out.extend([COPY % (8, "%.result", align, source, size(kind)), "  ret void"])
        else:
            out.append("  %s = load %s, ptr %s, align %d" % (value, kind, source, align))

    while at < len(lines):
        line = lines[at]
        at += 1
        call, load, ret = CALL.match(line), LOAD.match(line), RET.match(line)
        if call and "@llvm." not in call.group(4):
            value, how, kind, whom, rest = call.groups()
            places.append("  %s.at = alloca %s, align 8" % (value, kind))
            out.append(FROM % (value + ".at"))
            out.append("  call%s void %s(%s" % (how, whom, given(kind, " %s.at" % value, rest)))
            goes(value, kind, value + ".at", 8)
            out.insert(len(out) - (out[-1] == "  ret void"), UNTIL % (value + ".at"))
        elif load and load.group(3) != load.group(1):
            goes(load.group(1), load.group(2), load.group(3), int(load.group(4)))
        elif ret:
            out.extend(["  store %s %s, ptr %%.result, align 8" % ret.groups(), "  ret void"])
        else:
            out.append(line)
    # a function's places are its first block's, whose label is its second line
    first = 2 if re.match(r"^[\w.$-]+:", out[1]) else 1
    return out[:first] + places + out[first:]


def called_back(ir):
    """The same, where JavaScript can call all that it is given to call: a
    function that Blood makes for that, with no result of several words. To
    JavaScript that would be one more argument, for its place."""
    functions = set(re.findall(r"^(?:define|declare) [^@\n]*@([\w.$]+)\(", ir, re.M))
    for host, given_to in re.findall(r"^[^\n@]*\bcall [^@\n]*@(w_\w+)\((.*)\)[^)\n]*$", ir, re.M):
        for name in re.findall(r"@([\w.$]+)", given_to):
            if name in functions and not name.startswith("__blood_cb_"):
                raise ValueError("%s is given %s to call, which was not made for JavaScript" % (host, name))
    several = re.search(r"^define [^@\n]*\{[^@\n]*\} @(__blood_cb_[\w.$]+)\(", ir, re.M)
    if several:
        raise ValueError("JavaScript calls %s, which gives back several words" % several.group(1))
    return ir


def direct(ir):
    lines, out, at = ir.split("\n"), [], 0
    while at < len(lines):
        line = lines[at]
        if line.startswith("define "):
            end = lines.index("}", at)
            out.extend(body(lines[at:end]))
            at = end
            continue
        head = HEAD.match(line)
        if head:
            _, how, kind, name, rest = head.groups()
            line = "declare%s void %s(%s" % (how, name, given(kind, "", rest))
        out.append(line)
        at += 1
    # A call that passes no place to a function that wants one is no error to
    # LLVM: it would shift every argument.
    missed = [line for line in out if MISSED.search(line) and line[:1] not in "@!;"]
    if missed:
        raise ValueError("%d lines with a result of many words were not understood, such as: %s" % (len(missed), missed[0]))
    ir = "\n".join(out)
    for known in KNOWN:
        name = re.search(r"@llvm[\w.]+", known).group(0)
        if name + "(" in ir and not re.search(r"^declare [^\n]*%s\(" % re.escape(name), ir, re.M):
            ir += known + "\n"
    return ir


def sized(ir):
    """The same, where every frame has a size of its own. Of one as large as
    somebody asks for stack.py could not tell how far down it goes."""
    asked = re.search(r"^.* = alloca [^\n]*, i\d+ %.*$", ir, re.M)
    if asked:
        raise ValueError("a frame that only the run knows the size of:" + asked.group(0))
    return ir


def says():
    """A name for all that a shard's object depends on beside the shard."""
    with open(__file__, "rb") as f:
        return hashlib.sha256(f.read() + runtime.version().encode()).hexdigest()


def main(source, out):
    ir = direct(called_back(sized(runtime.replaced(open(source).read()))))
    ran = subprocess.run([os.environ["BLOOD_WORKER_AS"], "-", "-o", out], input=ir, stderr=subprocess.PIPE, text=True)
    if ran.returncode:
        sys.exit("shard.py: %s: %s" % (source, ran.stderr[-2000:]))


if __name__ == "__main__":
    main(*sys.argv[1:])
