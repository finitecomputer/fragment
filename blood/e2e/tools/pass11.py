#!/usr/bin/env python3
"""After pass10.py, and re-runnable: `python3 blood/e2e/tools/pass11.py CHECK_OUTPUT`.

At the places `blood check e2e --all-errors` refuses (its output is the file named):

- `files.write(…)?` and its like: the disk's error in words, as `anyhow` says it;
- `xs.push(x)` on a `let xs = []`: the list's type, where `x` shows it;
- `option.context("…")`, `.with_context({ => … })`: `?? fail base.oops(…)`;
- `js.at(…) == .Some("…")`, `match js.at(…) { .Some("…")`: the text asked for;

and everywhere: `paths.join(…).is_file()`, `query_pairs_mut().append_pair(…)`,
`….as_array_mut()….push(x)`.
"""
import re, glob, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from text import Text, args, back

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
FILES = [p for p in glob.glob(os.path.join(ROOT, 'e2e/**/*.blood'), recursive=True) if '_embeds' not in p]
SAID = 'catch { e => fail base.oops("$e") }'


def everywhere(s):
    s = re.sub(r'(?<![\w.(])paths\.join\(((?:[^()"]|"[^"]*")*)\)\.(is_file|exists|is_dir)\(\)', r'files.\2(paths.join(\1))', s)
    def pairs(m):
        said = re.findall(r'\.append_pair\(((?:[^()"]|"[^"]*")*)\)', m[3])
        return '\n'.join(f'{m[1]}e2e.and_query(mut {m[2]}, {x})?' for x in said)
    s = re.sub(r'(?m)^( *)(\w+)\.query_pairs_mut\(\)((?:\.append_pair\((?:[^()"]|"[^"]*")*\))+)$', pairs, s)
    s = re.sub(r'(?m)^( *)(\w+)\.set_query\(\.None\)$', r'\1\2 = base.with_query(\2, .None)', s)
    return s


def list_type(x):
    if re.match(r'js\.(obj|list|text|yes|of|at|nth)\(', x) or re.match(r'\w+\.eval(_in\w*)?\(', x): return 'std.json.Value'
    if x.startswith('"') and x.endswith('"'): return 'str'
    return None


def main():
    spots = {}
    msg = None
    for l in open(sys.argv[1], errors='replace'):
        m = re.match(r'(?:error|refused)?.*?\[check\]\s*(.*)', l)
        k = re.match(r'\s*(?:-->|at)?\s*(\S+\.blood):(\d+):(\d+)', l)
        if m: msg = m[1]
        elif l.startswith('error'): msg = l.strip()
        if k: spots.setdefault(k[1], []).append((int(k[2]), int(k[3]), msg or ''))
    done = {}
    for p in FILES:
        rel = os.path.relpath(p, ROOT); s0 = s = open(p).read(); t = Text(s); edits = []
        lines = s.split('\n'); starts = [0]
        for l in lines: starts.append(starts[-1] + len(l) + 1)
        for line, col, msg in spots.get(rel, []):
            i = starts[line - 1] + len(lines[line - 1].encode()[:col - 1].decode(errors='ignore'))
            end, _ = t.chain(i); x = s[i:end]
            m = re.match(r'files\.(write|write_text|read|read_dir)\(', x)
            if 'os.Error' in msg and m:
                c = t.pair.get(i + m.end() - 1)
                if c and s[c + 1:c + 2] == '?':
                    whole = s[s.rfind('\n', 0, i) + 1:i].strip() == '' and s[c + 2:c + 3] == '\n'
                    edits.append((i, c + 2, f'{s[i:c + 1]} {SAID}' if whole else f'({s[i:c + 1]} {SAID})')); done['disk'] = done.get('disk', 0) + 1
                w = re.match(r'\.with_context\(\{ => ("[^\n]*?")(?:\.clone\(\))? \}\)\??', s[c + 1:]) if c else None
                if w: edits.append((i, c + 1 + w.end(), f'{s[i:c + 1]} catch {{ e => fail base.within(e, {w[1]}) }}')); done['disk'] = done.get('disk', 0) + 1
            if 'dot_call' in msg and re.fullmatch(r'\w+\.push\(.*\)', x, re.S):
                name = x[:x.index('.')]; ty = list_type(x[x.index('(') + 1:-1].strip())
                k = s.rfind(f'let {name} = []', 0, i)
                if ty and k > s.rfind('\n}\n', 0, i): edits.append((k, k + len(f'let {name} = []'), f'let {name}: Vec<{ty}> = []')); done['list'] = done.get('list', 0) + 1
            m = re.search(r'\.(?:with_context\(\{ => ("(?:[^"\\]|\\.)*") \}\)|context\(("(?:[^"\\]|\\.)*")\))$', x)
            if m and 'context' in msg:
                a = m[1] or m[2]; body = x[:m.start()]
                q = s[end:end + 1] == '?'
                edits.append((i, end + q, f'({body} ?? fail base.oops({a}))')); done['context'] = done.get('context', 0) + 1
            m = re.match(r'(match )?(js\.(?:at|nth)\()', s[i:])
            if m and 'Some' in msg:
                o = i + m.end() - 1; c = t.pair.get(o)
                if c and (m[1] and s[c + 1:c + 3] == ' {' or s[c + 1:c + 5] == ' is '): edits.append((c + 1, c + 1, '.as_str()')); done['asked'] = done.get('asked', 0) + 1
            m = re.match(r'\.Some\(', s[i:])
            if m and 'no variant `Some` on std.json.Value' in msg and s[:i].endswith('== '):
                c = t.pair.get(i + 5); y = s[i + 6:c]
                edits.append((i, c + 1, f'js.text({y})')); done['asked'] = done.get('asked', 0) + 1
        seen = set()
        for a, b, new in sorted(edits, reverse=True):
            if any(a < y and x < b or (a, b) == (x, y) for x, y in seen): continue
            seen.add((a, b)); s = s[:a] + new + s[b:]
        s = everywhere(s)
        if s != s0: open(p, 'w').write(s); print(rel, len(seen))
    print(done)


if __name__ == '__main__': main()
