#!/usr/bin/env python3
"""Once: Rust's drops of what a lane opens, said on the line after it.

- `let page = …Socket.open(…)?` is followed by `defer page.free()`;
- `let .Some(chrome) = s.browser()? else { … }` by `defer chrome.end()`;

where the function keeps it to its end. One it gives away (`move page`, its
last value, a struct's field) is left, and printed: `--said` names those."""
import re, glob, os, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from text import Text, definition

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
FILES = [p for p in glob.glob(os.path.join(ROOT, 'e2e/lanes/**/*.blood'), recursive=True) + glob.glob(os.path.join(ROOT, 'e2e/hosted/**/*.blood'), recursive=True) if '_embeds' not in p]
OPENS = re.compile(r'^( +)let (?:mut )?(\w+|\((\w+), \w+\)) = (?:fragment\.e2e\.api\.)Socket\.(?:open|connect|on_host|open_answered)\(', re.M)
CHROME = re.compile(r'^( +)let \.Some\((\w+)\) = (?:\w+\.)*browser\(\)\? else \{', re.M)


def given_away(body, name):
    n = re.escape(name)
    if re.search(r'\bmove ' + n + r'\b(?! =>)', body): return 'moved'
    if re.search(r'\n    (?:return )?\(?' + n + r'\)?\n\}\s*$', body) or re.search(r'\breturn \(?' + n + r'\b(?!\.)', body): return 'returned'
    if re.search(r'\n    [\w.]*[(\[{][^\n]*[(,{:] ?' + n + r'(?:,|\)| \})[^\n]*\n\}\s*$', body): return 'in the last value'
    if re.search(r'\bdefer ' + n + r'\.(free|end)\(\)', body): return 'said'
    return ''


def main():
    n, left = 0, []
    for p in FILES:
        s = was = open(p).read(); t = Text(s); out = []
        for rx, how in ((OPENS, 'free'), (CHROME, 'end')):
            for m in rx.finditer(s):
                o = m.end() - 1; c = t.pair.get(o)
                if not c: continue
                e = s.find('\n', c)
                tail = s[c + 1:e].strip()
                name = m[3] if how == 'free' and m[3] else m[2]
                if how == 'free' and not m[3] and re.search(r'(connect|open_answered)\($', m[0]):
                    # a pair, taken apart on the next line
                    k = re.compile(r'\n +let \((\w+), \w+\) = ' + name + r'(?=\n)').match(s, e)
                    if not k: left.append((p, s.count('\n', 0, m.start()) + 1, name, 'a pair')); continue
                    name = k[1]; e = k.end()
                if how == 'free' and tail != '?': left.append((p, s.count('\n', 0, m.start()) + 1, name, 'its line goes on: ' + tail[:40])); continue
                d = definition(s, m.start()); body = s[e:d[1]]
                why = given_away(body, name)
                if why: left.append((p, s.count('\n', 0, m.start()) + 1, name, why)); continue
                out.append((e, f'\n{m[1]}defer {name}.{how}()'))
        for e, new in sorted(out, reverse=True): s = s[:e] + new + s[e:]
        n += len(out)
        if s != was and '--dry' not in sys.argv: open(p, 'w').write(s)
    print(n, 'defers')
    if '--said' in sys.argv:
        for p, l, x, why in left: print(os.path.relpath(p, ROOT) + f':{l}', x, why)


main()
