"""A local called `fragment` hides the namespace fragment.bridge: renames it `frag`
in every function that has one. python3 bridge/tools/unshadow.py FILE… (from blood/)"""
import re, sys

ID = re.compile(r'[A-Za-z_]\w*')

def rename(src):
    """`src`: one top-level item. Its locals `fragment` as `frag`."""
    out, i, n, stack, prev = [], 0, len(src), [], ''
    in_sig, hits = True, 0
    def code(j, end):
        nonlocal prev, in_sig, hits
        while j < end:
            c = src[j]
            if c == '/' and src.startswith('//', j):
                k = src.find('\n', j); k = end if k < 0 else k
                out.append(src[j:k]); j = k; continue
            if c == '"' or (c == 'r' and re.match(r'r#*"', src[j:])):
                if c == 'r':
                    h = re.match(r'r(#*)"', src[j:]).group(1)
                    k = src.index('"' + h, j + len(h) + 2) + 1 + len(h)
                    out.append(src[j:k]); j = k; prev = '"'; continue
                j = text(j + 1); prev = '"'; continue
            if c == "'":
                m = re.match(r"'(\\.[^']*|[^'\\])'", src[j:])
                if m: out.append(m.group(0)); j += m.end(); prev = "'"; continue
            if c in '([{':
                if c == '{' and not stack: in_sig = False
                stack.append(c)
            elif c in ')]}' and stack: stack.pop()
            m = ID.match(src, j) if (c.isalpha() or c == '_') else None
            if m:
                w = m.group(0); k = m.end()
                if w == 'fragment' and prev != '.' and not src.startswith('.bridge', k):
                    rest = src[k:].lstrip(); nxt = rest[:1]
                    inner = stack[-1] if stack else ''
                    if nxt == ':' and inner == '{': out.append(w)
                    elif inner == '{' and prev in '{,' and nxt in ',}': out.append('fragment: frag'); hits += 1
                    else: out.append('frag'); hits += 1
                else: out.append(w)
                prev = w[-1]; j = k; continue
            out.append(c)
            if not c.isspace(): prev = c
            j += 1
        return j
    def text(j):
        out.append('"')
        nonlocal hits
        while src[j] != '"':
            if src[j] == '\\': out.append(src[j:j+2]); j += 2; continue
            if src.startswith('${', j):
                d, k = 1, j + 2
                while d:
                    if src[k] == '"':
                        k += 1
                        while src[k] != '"': k += 2 if src[k] == '\\' else 1
                    d += (src[k] == '{') - (src[k] == '}'); k += 1
                out.append('${'); stack.append('$'); code(j + 2, k - 1); stack.pop(); out.append('}'); j = k; continue
            m = re.match(r'\$fragment\b', src[j:])
            if m: out.append('$frag'); hits += 1; j += m.end(); continue
            out.append(src[j]); j += 1
        out.append('"')
        return j + 1
    code(0, n)
    return ''.join(out), hits

def binds(item):
    return re.search(r'(?<![\w.])fragment: (?!frag\b)[A-Za-z(\[]', item.split('{', 1)[0]) or re.search(r'\blet \(?[^=\n]*(?<![\w.])fragment\b(?!\.)[^=\n]*=|\bfor \(?[^\n]*(?<![\w.])fragment\b(?!\.)[^\n]* in |(?<![\w.])fragment(, [\w, .:]*)? \}( if [^\n]*)? =>|\{ fragment\b[^\n]*=>|, fragment, [^\n]*\}[^\n]*=>', item)

def main():
    for f in sys.argv[1:]:
        s = open(f).read()
        items = re.split(r'(?m)^(?=(?:pub |priv )?fn |test ")', s)
        got = 0
        for i, it in enumerate(items):
            if i and binds(it):
                items[i], h = rename(it); got += h
        open(f, 'w').write(''.join(items)); print(f, got)

if __name__ == '__main__': main()
