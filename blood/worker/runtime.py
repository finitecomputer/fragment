"""Blood's own runtime for Wasm, with the parts that a Worker is slow in replaced.

`blood build` hands its C compiler the program as LLVM IR, a shard at a time.
`replaced(ir)` gives a shard back with these changes, and one that has nothing
of theirs as it is:

- The heap. Blood's searches lists for each block and joins up each that goes;
  a request makes thousands. rt/alloc.c stands in its place.
- The functions that make and grow strings and vectors (rt/text.c, rt/items.c;
  rt/calls.ll has which): Blood's ask a table of size classes, for a cache
  that Wasm does not have.
- A push onto a string that is full is told where the string is. Blood copies
  it aside for the call, and what comes back into its place.
- A product of two 64-bit numbers is made of two halves (rt/mul.c).
- The tag of a type (`std.hot`) is a hash of four numbers known here. The hash
  is put in at each place that asks, where LLVM works it out.

It fails when the runtime no longer has what is taken out of it by its name, or
still uses it, or takes something else than it did: a new Blood wants another
look here. `forgotten` says of a whole program what never came by.
"""
import functools, glob, hashlib, os, re, subprocess, sys

HERE = os.path.dirname(os.path.abspath(__file__))

# Which definitions of the runtime's go, by the file whose own stand in their
# place. The same names are defined there, or nobody asks for them any more.
PARTS = {
    "alloc.c": """malloc free posix_memalign calloc realloc blood_alloc blood_free
        __blood_wasm_bin __blood_wasm_mark_next __blood_wasm_unlink __blood_wasm_insert __blood_wasm_grow_to
        __blood_wasm_blk_of __blood_wasm_alloc __blood_wasm_free
        __blood_wasm_start __blood_wasm_bump __blood_wasm_top_free __blood_wasm_bins __blood_wasm_bmap""",
    "mul.c": "",
    "text.c": "",
    "items.c": "",
}
# These stay, under the name NAME.itself: what stands in for them calls them.
KEPT = ()
STOOD = re.compile(r"blood\$std\.rt\.(\w+)\$[0-9a-f]{32}")  # what has a name of rt/calls.ll
HIGH = "declare hidden i64 @__blood_wasm_mul_high(i64, i64) nounwind willreturn memory(none)\n"
MARKER = re.compile(r"^define [^\n]*@__blood_wasm_alloc\(", re.M)  # of the shard that is the runtime
NAME = r'@("[^"]*"|[\w.$-]+)'


def fail(why):
    sys.exit("runtime.py: " + why)


@functools.lru_cache(None)
def compiled(source, cc):
    """The IR of one of our files, by the same compiler that is to read it."""
    ran = subprocess.run([cc, "--target=wasm32-unknown-unknown", "-Os", "-S", "-emit-llvm", "-ffreestanding", "-fno-strict-aliasing",
                          "-msimd128", "-mbulk-memory", "-mmutable-globals", "-msign-ext", "-mnontrapping-fptoint", "-Wall", "-Wextra", "-Werror",
                          "-o", "-", os.path.join(HERE, "rt", source)], capture_output=True, text=True)
    if ran.returncode:
        fail("%s: %s" % (source, ran.stderr))
    return ran.stdout


def items(ir):
    """The module's top-level pieces: (what, name, text), in their order."""
    out, lines, at = [], ir.split("\n"), 0
    while at < len(lines):
        line, first = lines[at], at
        if line.startswith("define "):
            while lines[at] != "}":
                at += 1
        at += 1
        text = "\n".join(lines[first:at])
        said = re.match(r"(define|declare) [^@]*" + NAME, line)
        given = re.match(NAME + r" = ", line)
        if said:
            out.append((said.group(1), said.group(2), text))
        elif given:
            out.append(("global", given.group(1), text))
        else:
            out.append(("", "", text))
    return out


def ours(source, cc, known, first):
    """The pieces of one of our files that go into a module which has `known`."""
    out, pieces = [], items(compiled(source, cc))
    # what is a file's own gets a name of its own too
    own = [name for what, name, text in pieces if what in ("define", "global") and re.match(r"(define|@\S+ =) (internal|private) ", text)]
    renamed = re.compile("@(%s)(?![\\w.$-])" % "|".join(map(re.escape, own or ["-"])))
    for what, name, text in pieces:
        if name == "llvm.used":
            continue  # an export is kept without: Blood's own are
        if what in ("define", "global") and " external " not in text.split("\n")[0]:
            if name in known and name not in own:
                fail("%s defines @%s, which the runtime has" % (source, name))
        elif what and name in known:
            continue
        elif not what and not re.match(r"attributes #|%|!\d", text):
            continue  # the target, which is the same, and notes on the module
        # its attributes and notes by numbers that nobody else's have
        text = re.sub(r"([#!])([0-9]+)\b", lambda m: "%s%d" % (m.group(1), first + int(m.group(2))), text)
        out.append(renamed.sub(r"@\1.%s" % source, text))
        known.add(name)
    return out


def halved(function):
    """A function with each 128-bit product of two 64-bit numbers made of its
    low half, one instruction, and its high one, a call."""
    wide = dict(re.findall(r"^  (%\S+) = zext i64 (\S+) to i128$", function, re.M))

    def halves(m):
        to, a, b = m.group(1), wide.get(m.group(2)), wide.get(m.group(3))
        if not a or not b:
            return m.group(0)
        return "\n".join("  " + line.replace("$", to) for line in (
            "$.lo = mul i64 %s, %s" % (a, b), "$.hi = call i64 @__blood_wasm_mul_high(i64 %s, i64 %s)" % (a, b),
            "$.low = zext i64 $.lo to i128", "$.high = zext i64 $.hi to i128", "$.up = shl nuw i128 $.high, 64",
            "$ = or disjoint i128 $.up, $.low"))
    return re.sub(r"^  (%\S+) = mul nuw i128 (%\S+), (%\S+)$", halves, function, flags=re.M)


@functools.lru_cache(None)
def calls():
    """rt/calls.ll: by name, what each function gives, takes, and does; and the
    declarations of what they call."""
    with open(os.path.join(HERE, "rt", "calls.ll")) as f:
        pieces = items(f.read())
    found = {}
    for what, name, text in pieces:
        if what == "define":
            head, body = text.split("\n", 1)
            gives, takes = re.fullmatch(r"define (.+) @\w+\((.*)\) \{", head).groups()
            found[name] = gives, takes, body
    return found, {name: text for what, name, text in pieces if what == "declare"}


def kinds(takes):
    """The types of a list of parameters, or of arguments."""
    return [one.split()[0] for one in takes.split(", ")]


def standing_in(name, text):
    """What takes the place of the function `text`, where rt/calls.ll has it."""
    said = STOOD.fullmatch(name)
    given = calls()[0].get(said.group(1)) if said else None
    if not given:
        return None
    gives, takes, body = given
    head = text.split("\n", 1)[0]
    was = re.match(r"define ((?:hidden|available_externally) )fastcc (.+?) @[^(]+\((.*)\)[^()]*\{$", head)
    if not was or was.group(2).removeprefix("noundef ") != gives or kinds(re.sub(r"\([^()]*\)", "", was.group(3))) != kinds(takes):
        fail("rt/calls.ll has another %s than the runtime: %s" % (said.group(1), head))
    new = "define %sfastcc %s @%s(%s) alwaysinline nounwind {\n%s" % (was.group(1), gives, name, takes, body)
    if "@ITSELF(" not in body:
        return new
    itself = name + ".itself"
    kept = text.replace("@%s(" % name, "@%s(" % itself, 1) if was.group(1) == "hidden " else "declare hidden fastcc %s @%s(%s)" % (gives, itself, ", ".join(kinds(takes)))
    return new.replace("@ITSELF(", "@%s(" % itself) + "\n" + kept


TEXT = r"\{ ptr, i32, i64, i64 \}"
PUSH = re.compile(r"""^  %sp_cur_(\d+) = load TEXT, ptr (\S+), align 8
  store TEXT %sp_cur_\1, ptr %sptmp_\1, align 8
((?:  %\S+ = ptrtoint ptr [^\n]+ to i64\n)*)  (%sp_new_\d+) = call fastcc TEXT @blood\$std\.rt\.str_push_(?:slow_place|bytes)\$[0-9a-f]{32}\(i64 (%\S+), i64 (%?[\w.-]+), i64 (%?[\w.-]+), i64 (%?[\w.-]+)\) cold(?: noinline)?
  store TEXT \4, ptr \2, align 8$""".replace("TEXT", TEXT), re.M)


def pushed(ir):
    """The slow half of each push onto a string, in its place."""
    def in_place(m):
        number, place, between, new, aside, text, n, site = m.groups()
        copied = "  %s = ptrtoint ptr %%sptmp_%s to i64\n" % (aside, number)
        if copied not in between or between.count("%sptmp_" + number) != 1:
            return m.group(0)
        return (between.replace(copied, "") + "  %s = inttoptr i64 %s to ptr\n" % (new, text)
                + "  call void @__blood_text_push(ptr %s, ptr %s, i64 %s, i64 %s) cold" % (place, new, n, site))
    ir, done = PUSH.subn(in_place, ir)
    if not done and len(re.findall(r"^  %sp_new_\d+ = call ", ir, re.M)) > 9:
        fail("the pushes onto strings are no longer spelled as they were")
    return ir


# Calls that LLVM is to put in where they are, whatever their size: rt/calls.ll's,
# and the hash that is worked out as the program is built.
ASIDE = re.compile(r"^(  %\S+ = call fastcc [^\n]*@blood\$std\.rt\.(?:NAMES)\$[0-9a-f]{32}\([^\n]*\)(?: cold)?) noinline$"
                   .replace("NAMES", "|".join(re.findall(r"^define [^@]*@(\w+)\(", open(os.path.join(HERE, "rt", "calls.ll")).read(), re.M))), re.M)
KNOWN = re.compile(r"^(  (?:%\S+ = )?call fastcc [^\n]*@blood\$std\.(?:hot\.hot_box_tag_from|hash\.blake3_tag|hash\.mix_rows|hash\.mix_round)\$[0-9a-f]{32}\([^\n]*\))$", re.M)


def replaced(ir, cc=None):
    ir = KNOWN.sub(r"\1 alwaysinline", ASIDE.sub(r"\1", pushed(ir)))
    runtime = MARKER.search(ir)
    if not runtime and not re.search(r" = mul nuw i128 |@__blood_text_push\(|^define [^\n]*@blood\$std\.rt\.", ir, re.M):
        return ir
    pieces, wants = [], set()
    for what, name, text in items(ir):
        if what == "define":
            new = standing_in(name, text)
            text = new or halved(text)
            wants |= set(re.findall(r"@(__blood_(?:text|items|wasm_mul_high)\w*)\(", text))
        pieces.append((what, name, text))
    if runtime:
        return with_ours(pieces, cc or os.environ.get("BLOOD_WORKER_CC", "clang-20"))
    declared = {**calls()[1], "__blood_wasm_mul_high": HIGH}
    has = {name for what, name, _ in pieces if what}
    return "\n".join([text for _, _, text in pieces] + [declared[name] for name in sorted(wants - has)]) + "\n"


def with_ours(pieces, cc):
    """The shard that is the runtime, with the functions of our files."""
    gone = {name for names in PARTS.values() for name in names.split()}
    missing = gone - {name for what, name, _ in pieces if what in ("define", "global")}
    for old in KEPT:
        pieces = [(what, name + ".itself", text.replace("@%s(" % name, "@%s.itself(" % name)) if what == "define" and name == old else (what, name, text)
                  for what, name, text in pieces]
        missing |= {old} - {name.removesuffix(".itself") for what, name, _ in pieces if what == "define"}
    if missing:
        fail("the runtime no longer defines " + ", ".join(sorted(missing)))
    kept = [(what, name, text) for what, name, text in pieces if name not in gone]
    known = {name for _, name, _ in kept if name}
    added = [text for i, source in enumerate(PARTS) for text in ours(source, cc, known, 100000 * (i + 1))]
    ir = "\n".join([text for _, _, text in kept] + added) + "\n"
    has = {name for what, name, _ in items(ir) if what}
    for name in sorted(gone - has):
        if re.search("@" + re.escape(name) + r"\b(?![\w.$-])", ir):
            fail("the runtime still uses @%s" % name)
    return ir


def forgotten(names):
    """Of the functions that rt/calls.ll stands in for, those that a program with
    functions of these `names` has none of."""
    has = {m.group(1) for m in map(STOOD.match, names) if m}
    return sorted(set(calls()[0]) - has)


def version():
    """What stands for this program and its files wherever their work is kept."""
    said = hashlib.sha256()
    for path in [os.path.abspath(__file__), *sorted(glob.glob(os.path.join(HERE, "rt", "*.*")))]:
        said.update(hashlib.sha256(open(path, "rb").read()).digest())
    return said.hexdigest()[:32]


if __name__ == "__main__":
    with open(sys.argv[1]) as given:
        ir = replaced(given.read())
    with open(sys.argv[2], "w") as out:
        out.write(ir)
