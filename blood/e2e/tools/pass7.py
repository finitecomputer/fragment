#!/usr/bin/env python3
"""Once, after auto.py stopped finding things (kept for its rules):

- `(std.json.encode(x) ?? std.Default.default())` is `std.json.encode(x)`,
  which never fails here;
- `let r = (try f(…))` of an `f` that returns nothing says its type, and an
  `r` on the last line is `r?`;
- `door.behind(…, { => try f(…) })?` and `e2e.beside` say what they return;
- `x(a?) catch { … }`: what fails in an argument is a line of its own before,
  since a `catch` here catches its arguments' failures too, and Rust's
  `map_err` did not;
- `f(…).remove(0)` on a call's result: the list gets a name first;
- a call's `.next()` on a list is `seq.first(…)`.
"""
import re, glob, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from text import Text, back, definition, args

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
FILES = [p for p in glob.glob(os.path.join(ROOT, 'e2e/**/*.blood'), recursive=True) if '_embeds' not in p]
OOPS = 'Result<(), base.Oops>'

# every function: what it returns, by the last word of its name (None when two disagree)
RETURNS = {}
for p in FILES:
    for m in re.finditer(r'^(?:pub |priv |@inline )*fn (?:\w+\.)?(\w+)(?:<[^\n]*?>)?(\(.*)$', open(p).read(), re.M):
        r = re.search(r'\) -> (.*?)(?: needs \{| fails \{| \{$|$)', m[2])
        ty = (r[1] if r else '()') if 'fails {' in m[2] else ''
        RETURNS[m[1]] = ty if RETURNS.get(m[1], ty) == ty else None


def nothing(call): # a call of ours that fails and returns nothing
    m = re.match(r'(?:[\w.]+\.)?(\w+)\(', call)
    return bool(m) and RETURNS.get(m[1]) == '()'


def words(s):
    t = Text(s); out = []
    for m in re.finditer(r'\((std\.json\.encode\()', s):
        c = t.pair.get(m.end() - 1); o = t.pair.get(m.start())
        if c and o and s[c + 1:o] == ' ?? std.Default.default()': out.append((m.start(), o + 1, s[m.start() + 1:c + 1]))
    return edits(s, out)


def edits(s, out):
    last = None
    for a, b, new in sorted(out, reverse=True):
        if last is not None and b > last: continue
        s = s[:a] + new + s[b:]; last = a
    return s


def kept(s):
    t = Text(s); out = []
    for m in re.finditer(r'^( +)let (\w+) = \(try ', s, re.M):
        o = s.index('(try ', m.start()); c = t.pair.get(o)
        if m[2] == '_' or not c or s[c + 1:c + 2] != '\n' or not nothing(s[o + 5:c]): continue
        out.append((m.end(2), m.end(2), ': ' + OOPS))
        d = definition(s, m.start())
        if d:
            tail = re.search(r'\n    ' + m[2] + r'\n\}$', s[d[0]:d[1]].rstrip())
            head = s[d[0]:s.find('\n', d[0])]
            if tail and 'fails {' in head and ' -> ' not in head:
                e = d[0] + tail.end() - 2; out.append((e, e, '?'))
    for m in re.finditer(r'\b(door\.behind|behind|e2e\.beside)\(', s):
        c = t.pair.get(m.end() - 1)
        if not c or s[:m.start()].endswith('fn '): continue
        k = re.search(r'\{ => try (.*)$', s[m.end():c], re.S)
        if k and nothing(k[1]): out.append((m.end() - 1, m.end() - 1, f'<{OOPS}>'))
    return edits(s, out)


HOIST = {'files.create_dir_all': 'dir', 'js.decode': 'said', 'js.decode_bytes': 'bytes', 'js.parse': 'said'}


def hoisted(s):
    t = Text(s); out = []
    for m in re.finditer(r'^( +)(let [\w: .<>(),]+ = )?((?:[a-z]\w*\.)+[\w.]+)\(', s, re.M):
        o = m.end() - 1; c = t.pair.get(o)
        if not c or not s.startswith(' catch {', c + 1) or m[3] == 'fragment': continue
        a = s[o + 1:c]
        if a.startswith('(') and t.pair.get(o + 1) == c - 1: a = a[1:-1]
        if '\n' in a or not re.search(r'\?(?!\?)| catch \{|\?\? fail ', re.sub(r'"(?:[^"\\]|\\.)*"', '""', a)): continue
        if len(args(t, o, c)) != 1: continue
        body = s[definition(s, m.start())[0]:definition(s, m.start())[1]] if definition(s, m.start()) else ''
        name = HOIST.get(m[3], 'config' if 'config.Config' in a else 'given')
        while re.search(r'\blet (?:mut )?\(?' + name + r'\b|\b' + name + r':', body): name += '_'
        mv = 'move ' if 'Config' in a else ''
        out.append((m.start(), m.start(), f'{m[1]}let {name} = {a}\n')); out.append((o + 1, c, mv + name))
    return edits(s, out)


def lists(s):
    t = Text(s); out = []
    for m in re.finditer(r'\)\??\.remove\(0\)', s):
        l = s.rfind('\n', 0, m.start()) + 1
        k = re.match(r'( +)let (\w+) = ', s[l:])
        if not k or '\n' in s[l:m.start()] or t.quoted[m.start()]: continue
        e = m.end() - len('.remove(0)')
        out.append((l, m.end(), f'{k[1]}let {k[2]}s = {s[l + len(k[0]):e]}\n{k[1]}let {k[2]} = {k[2]}s.remove(0)'))
    for m in re.finditer(r'\.split_whitespace\(\)\.next\(\)', s):
        b = back(t, m.start())
        if not t.quoted[b]: out.append((b, m.end(), f'seq.first({s[b:m.start()]}.split_whitespace())'))
    return edits(s, out)


def main():
    for p in FILES:
        s = was = open(p).read()
        n = []
        for f in (words, kept, hoisted, lists):
            x = f(s); n.append(x != s); s = x
        if s != was:
            open(p, 'w').write(s); print(os.path.relpath(p, ROOT), n)


if __name__ == '__main__': main()
