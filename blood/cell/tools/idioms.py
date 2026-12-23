#!/usr/bin/env python3
"""Rust idioms the drafter left as they were, put into Blood wherever they
stand, whether the checker has come to them yet or not. Each rule leaves
alone what it does not know. From the checkout's root:
    python3 blood/cell/tools/idioms.py [FILE …]"""
import os, re, sys
H = os.path.dirname(os.path.abspath(__file__))
src = open(os.path.join(H, 'auto.py')).read().rsplit('\nmain()', 1)[0]
A = {'__file__': os.path.join(H, 'auto.py'), '__name__': 'auto'}
exec(compile(src, 'auto.py', 'exec'), A)
Text, definition = A['Text'], A['definition']


def back(t, dot):
    """Where the expression ends whose step `.x` is at `dot`: its start."""
    s, i = t.s, dot
    while True:
        k = i
        while k > 0 and s[k - 1].isspace(): k -= 1
        c = s[k - 1]
        if c == '?': i = k - 1; continue
        if c in ')]' and k - 1 in t.pair:
            i = t.pair[k - 1]
            if s[i - 1] == '>':  # f<T>(…)
                d, j = 0, i - 1
                while j > 0:
                    d += (s[j] == '>' and s[j - 1] != '-') - (s[j] == '<')
                    if d == 0: break
                    j -= 1
                i = j
            if not (re.match(r'[\w)\]?]', s[i - 1])) or re.search(r'\b(if|match|in|return|fail|while|try|move|mut)$', s[:i]): return i
            if s[i - 1] in ')]?': continue
        elif c == '}' and k - 1 in t.pair:
            i = t.pair[k - 1]
            if s[i - 1] != ' ': return i
            i -= 1
        elif c == '"' and k - 1 in t.ends: i = t.ends[k - 1]; return i - 1 if s[i - 1] in 'b$' else i
        elif re.match(r'\w', c): i = k
        else: return i
        while re.match(r'\w', s[i - 1]): i -= 1
        if s[i - 1] == '.' and s[i - 2:i] != '..':
            i -= 1
            if re.search(r'[\w)\]?"}]$', s[:i].rstrip()) and (s[i - 1] != ' '): continue
            return i  # `.Some(…)`
        return i


NUM = {'i64': 'i64', 'u64': 'u64', 'u32': 'u32', 'u16': 'u16'}
SAY = {'exec': 'cursor', 'assets': 'files', 'cdp': 'cdp', 'fetch': 'resp', 'blobs': 'bucket', 'headers': 'headers', 'stream': 'stream', 'body': 'body'}


class Rules:
    def __init__(self, path, s): self.path, self.s, self.n = path, s, {}

    def sub(self, name, pat, new, flags=0):
        self.s, n = re.subn(pat, new, self.s, flags=flags)
        self.n[name] = self.n.get(name, 0) + n

    def each(self, name, pat, f):
        """`f(t, m)` answers (start, end, text) or None. What lies inside
        another's edit waits for the next reading."""
        for _ in range(12):
            if not re.search(pat, self.s): return
            t, edits = Text(self.s), []
            for m in re.finditer(pat, self.s):
                if t.quoted[m.start()] and name != 'logged': continue
                try: r = f(t, m)
                except (IndexError, KeyError): r = None
                if r and self.s[r[0]:r[1]] != r[2]: edits.append(r)
            edits.sort(key=lambda r: (r[1] - r[0], r[0]))
            kept = []
            for r in edits:
                if all(r[1] <= k[0] or r[0] >= k[1] for k in kept): kept.append(r)
            if not kept: return
            for x, y, new in sorted(kept, reverse=True): self.s = self.s[:x] + new + self.s[y:]
            self.n[name] = self.n.get(name, 0) + len(kept)

    def run(self):
        self.sub('code', r'base\.quoted\((e|why|refused|error|err|cause)\.code\)', r'fragment.cell.error.named(\1.code)')
        self.sub('owned', r'(?<=\))\.into_owned\(\)', '')
        self.sub('owned', r'(?<=\w)\.into_owned\(\)', '.clone()')
        self.sub('payload', r'Payload\.(Read|Streamed)\((bytes|sha256_hex|[a-z_]\w*)\)', lambda m: 'Payload.of(' + m.group(2) + ')' if m.group(1) == 'Read' else 'Payload.Streamed { sha256_hex: ' + m.group(2) + ' }')
        self.each('put', r'\bjs\.at\((\w+(?:\.\w+)*), ("[^"]+")\) = (?!=)', self.put)
        self.sub('named fn', r'\.(and_then|map|filter|is_some_and)\(((?:\w+\.)*[A-Z]\w*\.[a-z_]\w*)\.clone\(\)\)', r'.\1({ move x => \2(x) })')
        self.sub('got', r'\.and_then\(\{ move (\w+) => js\.at\(\1, ("[^"]+")\) \}\)\.map\(\{ (?:move )?(\w+) => \3\.clone\(\) \}\)', r'.map({ move \1 => js.at(\1, \2) })')
        self.sub('got', r'\.and_then\(\{ (?:move )?(\w+) => js\.at\(\1, ("[^"]+")\) \}\)', r'.map({ move \1 => js.at(\1, \2) })')
        self.sub('const', r'\.Integer\(((?:\w+\.)*[A-Z][A-Z_0-9]+)\.clone\(\)\)', r'.Integer(\1.to_i64())')
        self.sub('millis', r'(std\.time\.millis\([^\n]*)\.to_u64\(\)\)', r'\1.to_i64())')
        self.sub('millis', r'std\.time\.millis\(((?:\w+\.)*[A-Z][A-Z_0-9]+)\)', r'std.time.millis(\1.to_i64())')
        self.each('index', r'\b([a-z_]\w*)\["([^"\]]+)"\](?! = )', self.index)
        self.each('parse', r'\.parse<(i64|u64|u32|u16)>\(\)', self.parse)
        self.each('take', r'\.chars\(\)\.take\(', self.take)
        self.each('encode', r'\bstd\.json\.encode(<[^()]*>)?\(', self.encode)
        self.each('logged', r'(?<=\()"\$\{js\.obj\(', self.logged)
        self.each('must bytes', r'\bbase\.must\(js\.pretty_bytes\(', lambda t, m: (m.start(), t.pair[m.start() + 9] + 1, t.s[m.end() - len('js.pretty_bytes('):t.pair[m.end() - 1] + 1]))
        self.each('some_and', r'\.(is_some_and|is_none_or)\(', self.some_and)
        self.each('or_else', r'\.ok_or_else\(', self.ok_or_else)
        self.each('or_else', r'\.map_or_else\(', self.map_or_else)
        self.each('transpose', r'\.transpose\(\)', self.transpose)
        self.each('joined', r'\bseq\.some\(', self.joined)
        self.each('header', r'\.map\(\{ (?:move )?(\w+) => \1\.unwrap_or_default\(\) \}\)', self.header)
        self.each('body', r'\bwith_body\(\.Some\(', self.body)
        self.each('hoist', r' catch \{', self.hoist)
        return self.s

    def put(self, t, m):
        e, _ = t.chain(m.end())
        if (t.s[e] in '\n,' or t.s.startswith(' }', e)) and re.search(r'(\n\s*|=> |\{ )$', t.s[:m.start()]): return m.start(), e, f'js.put(mut {m.group(1)}, {m.group(2)}, {t.s[m.end():e]})'

    def logged(self, t, m):
        """`println!("{}", json!({…}))`: the object's text."""
        q = m.group(0).index('"') + m.start(); z = t.starts[q]
        if t.pair[q + 2] == z - 1 and t.pair[m.end() - 1] == z - 2: return q, z + 1, 'std.json.encode(' + self.s[q + 3:z - 1] + ')'

    def index(self, t, m):
        d = definition(t.s, m.start())
        if not d or t.s[m.start() - 1] == '.': return
        n = m.group(1)
        k = re.search(r'\b' + n + r': (?:mut |move |view )?(sorted\.|std\.)?(Secure)?Map<', t.s[d[0]:m.start()])
        return m.start(), m.end(), f'{n}.get_view("{m.group(2)}")' if k else f'js.at({n}, "{m.group(2)}")'

    def parse(self, t, m):
        s, ty = t.s, m.group(1)
        a, e = back(t, m.start()), m.end()
        x = f'nums.read_{ty}({s[a:m.start()]})'
        if s[a - 5:a] == '(try ' and t.pair.get(a - 5) == e:
            b, z = a - 5, e + 1
            if s.startswith('.ok()', z): return b, z + 5, x
            if s.startswith('.is_ok()', z): return b, z + 8, x + '.is_some()'
            if s.startswith('.is_err()', z): return b, z + 9, x + '.is_none()'
            return
        q = re.match(r' catch \{ (_|\w+) => (.*?) \}(?=\n| else|\)|;)', s[e:])
        if q and ('$' + q.group(1)) not in q.group(2) and t.pair[e + 7] == e + q.end() - 1:
            v = f'{x} ?? {q.group(2)}'
            return a, e + q.end(), v if re.search(r'(= |=> |\n\s*|return |\()$', s[:a]) else f'({v})'
        q = re.match(r'\.map_err\(\{ (?:_|\w+) => ', s[e:])
        if q:
            o = e + 8; c = t.pair[o]; body = s[e + q.end():t.pair[o + 1]].strip()
            if s[c + 1] == '?' and '$e' not in body: return a, c + 2, f'({x} ?? fail {body})'
        q = re.search(r'let \.Ok\((\w+)\) = try $', s[:a])
        if q and s.startswith(' else', e): return a - len(q.group(0)), e, f'let .Some({q.group(1)}) = {x}'

    def take(self, t, m):
        a = back(t, m.start()); o = m.end() - 1; c = t.pair[o]
        return a, c + 1, f'base.first_chars({t.s[a:m.start()]}, {t.s[o + 1:c]})'

    def encode(self, t, m):
        s = t.s; c = t.pair[m.end() - 1]; x = s[m.start():c + 1]
        b = m.start()
        if s[b - 5:b] == '(try ' and t.pair.get(b - 5) == c + 1:
            if s[b - 15:b - 5] == 'base.sure(': return b - 15, t.pair[b - 6] + 1, x
            if s.startswith(').ok()', c + 1): return b - 5, c + 7, f'Option.Some({x})'
        if s.startswith(' catch {', c + 1): return b, t.pair[c + 8] + 1, x
        if s.startswith('.map_err(', c + 1):
            z = t.pair[c + 9] + 1
            if s[z] == '?': return b, z + 1, x
        if s[c + 1] == '?' and s[c + 2] != '?': return b, c + 2, x

    def some_and(self, t, m):
        a, o = back(t, m.start()), m.end() - 1
        c = t.pair[o]; f = t.s[o + 1:c]
        if re.fullmatch(r'[\w.]+', f): f = '{ move x => ' + f + '(x) }'
        elif not re.match(r'\{ move ', f): f = re.sub(r'^\{ ', '{ move ', f)
        return m.start(), c + 1, f'.map_or({"false" if m.group(1) == "is_some_and" else "true"}, {f})'

    def ok_or_else(self, t, m):
        s, a, o = t.s, back(t, m.start()), m.end() - 1
        c = t.pair[o]; q = re.match(r'\{ =>\s*', s[o + 1:c])
        if not q: return
        e = s[o + 1 + q.end():t.pair[o + 1]].strip()
        if s[c + 1] == '?' and s[c + 2] != '?': return a, c + 2, f'({s[a:m.start()]} ?? fail {e})'
        return m.start(), c + 1, f'.ok_or({e})'

    def map_or_else(self, t, m):
        s, a, o = t.s, back(t, m.start()), m.end() - 1
        c = t.pair[o]
        if s[o + 1] != '{': return
        z = t.pair[o + 1]; q = re.match(r'\{ =>\s*', s[o + 1:z])
        if not q or not s.startswith(', ', z + 1): return
        f = s[z + 3:c]
        if f.startswith('{ ') and not f.startswith('{ move'): f = '{ move ' + f[2:]
        return a, c + 1, f'({s[a:m.start()]}.map({f}) ?? {s[o + 1 + q.end():z].strip()})'

    def transpose(self, t, m):
        """`o.map({ x => try f(x) }).transpose()?` is `o.map({ move x => f(x)? })`."""
        s = t.s; c = m.start()
        while s[c - 1].isspace(): c -= 1
        if s[c - 1] != ')': return
        o = t.pair[c - 1]
        if s[o - 4:o] != '.map': return
        e = m.end(); q = re.match(r'\?(?!\?)', s[e:]); k = re.match(r' catch \{ ', s[e:])
        f, tail = s[o + 1:c - 1], ''
        if q: tail, z = '?', e + 1
        elif k: z = t.pair[e + 7] + 1; tail = s[e:z]
        else: return
        if re.fullmatch(r'[\w.]+(<[^()]*>)?', f): return o + 1, z, '{ move x => ' + f + '(x)' + tail + ' })'
        p = re.match(r'\{ (move )?([^{}\n]*?) =>( |\n\s*)', f)
        if not p: return
        body = f[p.end():-1].rstrip()
        bt = Text(body)
        if re.match(r'try ', body) and bt.chain(4)[0] == len(body): body = body[4:] + tail
        elif re.fullmatch(r'\.Ok\(.*\)', body, re.S) and bt.pair.get(3) == len(body) - 1: body = body[4:-1]
        else:
            # `f(x).ok_or(e)` is `f(x) ?? fail e`, `f(x).map_err({ e => … })` a `catch`
            end, steps = bt.chain(4 if body.startswith('try ') else 0)
            if end != len(body) or not steps or tail != '?': return
            dot, n, _ = steps[-1]; q = body[dot + 2 + len(n):-1]; x = re.sub(r'^try ', '', body[:dot])
            if n == 'ok_or': body = x + ' ?? fail ' + q
            elif n == 'map_err' and re.match(r'\{ (move )?(\w+) => ', q): body = x + ' catch ' + re.sub(r'^\{ (move )?(\w+) => ', r'{ \2 => fail ', q)
            else: return
        return o + 1, z, '{ move ' + p.group(2) + ' => ' + body + ' })'

    def joined(self, t, m):
        s, c = t.s, t.pair[m.end() - 1]
        if not s.startswith('.chain(', c + 1): return
        z = t.pair[c + 7]; y = s[c + 8:z]
        if s.startswith('.chain(', z + 1): return
        y = f'seq.some({y})' if re.search(r'\.(map|and_then)\(|\.owner\b', y) and not y.startswith('seq.') else y
        x = s[m.end():c]
        one = f'[{x}]' if not re.fullmatch(r'[\w.]+', x) else f'[{x}]'
        return m.start(), z + 1, f'seq.joined({one}, {y})'

    def body(self, t, m):
        """A request's body is a JavaScript value."""
        s, o = t.s, m.end() - 1
        x = s[o + 1:t.pair[o]]
        if x.startswith('worker.JsValue.'): return (o + 1, t.pair[o], x[:-8]) if x.endswith(').clone()') else None
        x = re.sub(r'\.clone\(\)$', '', x)
        d = definition(s, o)
        if x.startswith('"'): return o + 1, t.pair[o], f'worker.JsValue.from_str({x})'
        if not re.fullmatch(r'\w+', x): return
        w = s[d[0]:o]
        ty = re.findall(r'\b' + x + r': (?:move |mut )?([^,)=\n]+)', w)
        ty = ty[-1].strip() if ty else 'str' if re.search(r'let ' + x + r' = (std\.json\.encode\(|")', w) else ''
        if ty in ('str', '&str', 'view str'): return o + 1, t.pair[o], f'worker.JsValue.from_str({x})'
        if ty in ('[u8]', 'Vec<u8>'): return o + 1, t.pair[o], f'worker.JsValue.from_bytes({x})'

    def header(self, t, m):
        s, a = t.s, back(t, m.start())
        if s[m.end()] != '?': return
        return a, m.end() + 1, f'(({s[a:m.start()]} catch {{ e => fail e.cell() }}) ?? "")'

    def hoist(self, t, m):
        """`(a catch {…}).b() catch {…}`: the outer `catch` would see the
        inner one's `fail`. The inner part is named on a line of its own."""
        s, c = t.s, m.start()
        a = back(t, c) if s[c - 1] in ')]?' or re.match(r'\w', s[c - 1]) else None
        if a is None or s[a] != '(' and '?' not in s[a:c]: return
        inner = None
        if s[a] == '(':
            z = t.pair[a]
            x = s[a + 1:z]
            if ' catch {' in x and Text(x).chain(0)[0] < len(x) and re.search(r' catch \{[^{}]*\}$', x) and z < c - 1: inner = (a, z + 1, x)
        if inner is None:
            q = [k for k in range(a, c) if s[k] == '?' and s[k + 1] != '?' and s[k - 1] != '?' and not t.quoted[k] and t.around(k) == t.around(a)]
            if q and q[-1] < c - 1 and s[q[-1] + 1] == '.': inner = (a, q[-1] + 1, s[a:q[-1] + 1])
        if inner is None: return
        line = s.rfind('\n', 0, a) + 1
        head = s[line:a]
        if not re.fullmatch(r'\s*(let (mut )?[\w(), .]+(: [^=]+)? = (move )?|return |match \(try |match |if |)', head) or head.lstrip().startswith(('if ', 'match (try')): return
        d = definition(s, a)
        if not d: return
        steps = re.findall(r'\.(\w+)\(', re.sub(r' catch \{.*', '', inner[2])) or ['']
        name = SAY.get(steps[-1], 'found' if not steps[-1] else 'held')
        body = s[d[0]:d[1]]
        while re.search(r'\b' + name + r'\b', body): name = {'found': 'given', 'held': 'found', 'given': 'first'}.get(name, name + '_now' if not name.endswith('_now') else name + '_')
        pad = re.match(r'\s*', head).group(0)
        return line, inner[1], f'{pad}let {name} = {inner[2]}\n{head}{name}'


total = {}
files = [f for f in sys.argv[1:] if f.endswith('.blood')]
if not files:
    for d, _, fs in os.walk(os.path.join(A['ROOT'], 'cell')):
        files += [os.path.join(d, f) for f in fs if f.endswith('.blood')]
else: files = [os.path.join(A['ROOT'], f) for f in files]
for f in sorted(files):
    s = open(f).read(); r = Rules(f, s); new = r.run()
    for k, v in r.n.items(): total[k] = total.get(k, 0) + v
    if new != s: open(f, 'w').write(new)
print(total)
