"""What rust-analyzer said of crates/e2e (types.json, made by the port's
`ra.py`), asked by name: a local's type at a place, and a Rust type as Blood."""
import glob, json, os, re

HERE = os.path.dirname(os.path.abspath(__file__))
BLOOD = os.path.abspath(os.path.join(HERE, '..', '..'))
SRC = os.path.join(BLOOD, '..', 'crates', 'e2e', 'src')


def skip(t, i):
    """Past a string, char or comment at `i`, else `i`."""
    if t.startswith('//', i): j = t.find('\n', i); return len(t) if j < 0 else j
    if t.startswith('/*', i): return t.index('*/', i) + 2
    m = re.match(r'b?r(#*)"', t[i:i + 8])
    if m and (i == 0 or not (t[i - 1].isalnum() or t[i - 1] == '_')): return t.index('"' + m.group(1), i + m.end()) + 1 + len(m.group(1))
    if t[i] == '"' or t.startswith('b"', i):
        i += 1 if t[i] == '"' else 2
        while t[i] != '"': i += 2 if t[i] == '\\' else 1
        return i + 1
    m = re.match(r"b?'(\\u\{\w+\}|\\x\w\w|\\.|[^\\'])'", t[i:i + 14])
    return i + m.end() if m else i


def close(t, i):
    """The bracket that ends the one at `i`."""
    d = 0
    while i < len(t):
        j = skip(t, i)
        if j != i: i = j; continue
        if t[i] in '([{': d += 1
        elif t[i] in ')]}':
            d -= 1
            if d == 0: return i
        i += 1
    raise ValueError('unbalanced')


def split_top(s, sep=','):
    out, d, a, i = [], 0, 0, 0
    while i < len(s):
        c = s[i]
        if s.startswith('->', i) or s.startswith('=>', i): i += 2; continue
        if c in '([{<': d += 1
        elif c in ')]}>': d -= 1
        elif c == '|' and d == 0:
            # a closure's own parameters
            j = s.find('|', i + 1)
            if j > 0: i = j + 1; continue
        elif d == 0 and s.startswith(sep, i): out.append(s[a:i]); a = i + len(sep)
        i += 1
    out.append(s[a:])
    return [x.strip() for x in out if x.strip()]


class Types:
    """Blood's own types by their last name."""
    KNOWN = {
        'String': 'str', 'str': 'str', 'PathBuf': 'str', 'Path': 'str', 'OsStr': 'str', 'OsString': 'str', 'HeaderValue': 'str',
        'Value': 'std.json.Value', 'usize': 'u64', 'Duration': 'u64', 'Instant': 'u64', 'SystemTime': 'u64', 'char': 'std.text.Char',
        'Keys': 'fragment.nip98.Keys', 'Suite': 'fragment.e2e.Suite', 'Lease': 'fragment.e2e.browser.Browser', 'Browser': 'fragment.e2e.browser.Browser',
        'Page': 'fragment.e2e.browser.Page', 'Api': 'fragment.e2e.api.Api', 'Reply': 'fragment.e2e.api.Reply', 'Socket': 'fragment.e2e.api.Socket',
        'Error': 'base.Oops', 'Url': 'std.url.Url', 'HeaderMap': 'http.Headers', 'Client': 'http.Client', 'Bytes': 'Vec<u8>', 'Output': 'proc.Output', 'Child': 'proc.Child',
        'Shot': 'fragment.e2e.browser.Shot', 'Upload': 'fragment.fakes.telegram.Upload', 'Sent': 'fragment.fakes.mail.Sent', 'Asked': 'fragment.fakes.stripe.Asked',
    }
    LISTS = {'BTreeMap': 'sorted.Map', 'HashMap': 'sorted.Map', 'BTreeSet': 'sorted.Set', 'HashSet': 'sorted.Set', 'Map': 'sorted.Map'}

    def __init__(self):
        self.of = {}
        for p in glob.glob(os.path.join(BLOOD, '**', '*.blood'), recursive=True):
            s = open(p, errors='ignore').read()
            m = re.search(r'^namespace ([\w.]+)', s, re.M)
            if not m: continue
            for d in re.finditer(r'^(?:@\w+(?:\([^)]*\))? )*(?:pub |priv )?(?:linear )?(?:struct|enum) (\w+)', s, re.M): self.of.setdefault(d.group(1), set()).add(m.group(1))

    def named(self, n, ns, rust):
        if ns in self.of.get(n, ()): return f'{ns}.{n}'
        if n in self.KNOWN: return self.KNOWN[n]
        c = self.of.get(n, set())
        for m in re.finditer(r'use ([\w:]+)::(?:\{([^}]*)\}|(\w+));', rust):
            names = re.findall(r'\w+', m.group(2) or m.group(3))
            if n in names:
                last = [x for x in m.group(1).split('::') if x not in ('crate', 'super', 'self')]
                for x in c:
                    if last and x.split('.')[-1] == last[-1].replace('fragment_', '').replace('_crate', ''): return f'{x}.{n}'
        near = [x for x in c if x.startswith('fragment.e2e')]
        if len(near) == 1: return f'{near[0]}.{n}'
        if len(c) == 1: return f'{next(iter(c))}.{n}'
        return None

    def blood(self, r, ns, rust):
        """A Rust type as Blood writes it, or None. `&mut` is the caller's to see to."""
        r = r.strip()
        r = re.sub(r"'\w+ ?", '', r)
        while True:
            q = re.sub(r'^(&|mut |dyn |impl )\s*', '', r)
            q = re.sub(r' \+ (static|Send|Sync)?$', '', q).strip()
            if q.startswith('(') and q.endswith(')') and re.match(r'\((dyn|impl) ', q) and close(q, 0) == len(q) - 1: q = q[1:-1]
            if q == r: break
            r = q
        if r == '()': return '()'
        if re.fullmatch(r'(u8|u16|u32|u64|i8|i16|i32|i64|f32|f64|bool)', r): return r
        if r in ('u128', 'i128'): return r[0] + '64'
        if r == 'isize': return 'i64'
        if r.startswith('(') and close(r, 0) == len(r) - 1:
            parts = [self.blood(x, ns, rust) for x in split_top(r[1:-1])]
            return None if None in parts else '(' + ', '.join(parts) + ')'
        if r.startswith('['):
            m = re.fullmatch(r'\[(.*?)(; (\w+))?\]', r)
            x = self.blood(m.group(1), ns, rust)
            return x and f'[{x}]'
        m = re.match(r'(?:Fn|FnMut|FnOnce)\((.*)\)(?: -> (.*))?$', r) or re.match(r'fn\((.*)\)(?: -> (.*))?$', r) or re.match(r'\|(.*)\|(?: -> (.*))?$', r)
        if m:
            ps = [('mut ' if re.match(r"&('\w+ )?mut ", x) else '') + (self.blood(x, ns, rust) or '?') for x in split_top(m.group(1))]
            out = self.blood(m.group(2), ns, rust) if m.group(2) else '()'
            f = ''
            if out and out.startswith('Result<'): out = f'Result<{split_top(out[7:-1])[0]}, base.Oops>'
            return None if '?' in ''.join(ps) or not out else f"|{', '.join(ps)}| -> {out}{f}"
        m = re.fullmatch(r'([\w:]+)<(.*)>', r)
        if m:
            h, a = m.group(1).split('::')[-1], [x for x in split_top(m.group(2)) if x != '_' and x]
            xs = [self.blood(x, ns, rust) for x in a]
            if h == 'RefCell': return f'std.sync.Mutex<{xs[0]}>'
            if h in ('Rc', 'Arc', 'Box', 'Cow', 'Ref', 'RefMut', 'MutexGuard'): return xs[-1] if xs else None
            if None in xs: return None
            if h in self.LISTS: return f"{self.LISTS[h]}<{', '.join(xs)}>"
            if h in ('Vec', 'Option'): return f'{h}<{xs[0]}>'
            if h == 'Result': return f"Result<{xs[0]}, {xs[1] if len(xs) > 1 else 'base.Oops'}>"
            n = self.named(h, ns, rust)
            return n and (n + (f"<{', '.join(xs)}>" if xs else ''))
        if re.fullmatch(r'[\w:]+', r): return self.named(r.split('::')[-1], ns, rust)
        return None


class Rust:
    def __init__(self, path, data):
        self.t = open(os.path.join(SRC, path)).read()
        self.hints = {}
        for o, l in data['hints']: self.hints.setdefault(o, []).append(l)
        self.closures = data['closures']
        self.fns = []
        for m in re.finditer(r'^( *)(?:pub(?:\([^)]*\))? )?(?:const |async |unsafe )*fn (\w+)', self.t, re.M):
            b = self.t.find('{', m.end())
            try: e = close(self.t, b)
            except ValueError: continue
            self.fns.append((m.start(), e, m.group(2)))

    def fn_at(self, o):
        best = None
        for a, e, n in self.fns:
            if a <= o <= e and (best is None or a > best[0]): best = (a, e, n)
        return best

    def type_hint(self, o):
        """The whole type at the end `o` of a name bound there."""
        for l in self.hints.get(o, ()):
            if l.startswith(': '): return l[2:]
        return None

    def local(self, name, o):
        """The type of the local `name` as bound last before `o`, in its fn."""
        f = self.fn_at(o)
        if not f: return None
        got = None
        for m in re.finditer(r'\b' + re.escape(name) + r'\b', self.t[f[0]:o]):
            e = f[0] + m.end()
            h = self.type_hint(e)
            if h: got = h; continue
            x = re.match(r': ', self.t[e:e + 2])
            before = self.t[max(0, f[0] + m.start() - 12):f[0] + m.start()]
            if x and re.search(r'(let |let mut |[(,|]\s*(mut )?)$', before):
                i, d = e + 2, 0
                while i < len(self.t):
                    if self.t.startswith('->', i): i += 2; continue
                    c = self.t[i]
                    if c in '([<{' and not (c == '{' and d == 0): d += 1
                    elif c in ')]>}':
                        if d == 0: break
                        d -= 1
                    elif d == 0 and (c in ',=;{' or c == '|'): break
                    i += 1
                if not re.match(r'(Some|None|Ok|json|\w+\.\w+\()', self.t[e + 2:i].strip()): got = self.t[e + 2:i].strip()
        return got


def load(types):
    return json.load(open(types))
