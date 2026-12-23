"""Random JSON of the Rust's own wire types, read from their source: what the
fake host in run.py answers with. Only what crates/proto and the CLI write is
read (structs, enums, serde's rename, tag, flatten and default), not all Rust."""
import glob, re

NAMES = ['todo--k3x9', 'notes--b7qp', 'garden.paul', 'brain--9x2k', 'x--k3x9']


def npub(x):
    """bech32 of an x-only key: the first multiples of the curve's base."""
    letters, bits = 'qpzry9x8gf2tvdw0s3jn54khce6mua7l', bin(int(x, 16) | 1 << 256)[3:] + '0000'
    data = [int(bits[i:i + 5], 2) for i in range(0, 260, 5)]; c = 1
    for v in [ord(h) >> 5 for h in 'npub'] + [0] + [ord(h) & 31 for h in 'npub'] + data + [0] * 6:
        t = c >> 25; c = (c & 0x1ffffff) << 5 ^ v
        for i, g in enumerate((0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3)): c ^= g if t >> i & 1 else 0
    return 'npub1' + ''.join(letters[d] for d in data + [(c ^ 1) >> 5 * (5 - i) & 31 for i in range(6)])


NPUB = [npub(x) for x in ('79be667ef9dcbbac55a06295ce870b07029bfcdb2dce28d959f2815b16f81798', 'c6047f9441ed7d6d3045406e95c07cd85c778e4b8cef3ca7abac09b95c709ee5', 'f9308a019258c31049344f85f89d5229b531c845836f99b08601f113bce036f9')]
WORDS = ['tasks', 'chat', 'a longer sentence, with a comma', 'ünï "quoted"', 'two\nlines', '', 'x', 'paul@example.com', '0123456789abcdef' * 4, 'https://todo--k3x9.fragment.example/', 'done', 'failed']
NOW = 1766484000000


def camel(s): h, *t = s.split('_'); return h + ''.join(x[:1].upper() + x[1:] for x in t)
def snake(s): return re.sub(r'(?<!^)([A-Z])', r'_\1', s).lower()


def renamed(name, how, variant):
    if how in ('snake_case', None): return (snake(name) if how else name) if variant else name
    if how == 'camelCase': return name[:1].lower() + name[1:] if variant else camel(name)
    if how == 'kebab-case': return (snake(name) if variant else name).replace('_', '-')
    if how == 'lowercase': return name.lower()
    if how == 'SCREAMING_SNAKE_CASE': return (snake(name) if variant else name).upper()
    return name


def split(s):
    """At the commas outside brackets."""
    out, depth, cur = [], 0, ''
    for i, c in enumerate(s):
        if c in '<({[': depth += 1
        elif c in ')}]' or c == '>' and s[i - 1] != '-': depth -= 1
        if c == ',' and depth == 0: out.append(cur); cur = ''
        else: cur += c
    return [x.strip() for x in out + [cur] if x.strip()]


def attrs(s):
    """serde's words before an item, and the item."""
    got = ''
    while s.startswith('#['):
        depth = 0
        for i, c in enumerate(s):
            depth += (c == '[') - (c == ']')
            if c == ']' and depth == 0: break
        a, s = s[:i + 1], s[i + 1:].strip()
        if a.startswith('#[serde('): got += a[8:-2] + ', '
    return got, s


def word(got, key):
    m = re.search(r'\b%s\s*=\s*"([^"]*)"' % key, got)
    return m and m[1]


class Shapes:
    def __init__(self, paths):
        self.types, self.home = {}, ''
        for p in paths:
            text = '\n'.join(l.split(' //')[0] if '"' not in l else l for l in open(p).read().splitlines() if not l.strip().startswith('//'))
            for m in re.finditer(r'((?:^[ \t]*#\[[^\n]*\n)*)^[ \t]*(?:pub(?:\([a-z]+\))? )?(struct|enum) (\w+) \{', text, re.M):
                i, depth = m.end(), 1
                while depth: depth += (text[i] == '{') - (text[i] == '}'); i += 1
                got, _ = attrs(re.sub(r'\n\s*', ' ', m[1]).strip() + ' ')
                body = split(re.sub(r'\s+', ' ', text[m.end():i - 1]))
                stem = re.sub(r'^.*/|\.rs$', '', p); it = (m[2], got, body, stem)
                self.types.setdefault(m[3], it); self.types.setdefault(stem + '.' + m[3], it)

    def fields(self, body, how, r, depth):
        out = {}
        for f in body:
            got, f = attrs(f)
            m = re.match(r'(?:pub(?:\([a-z]+\))? )?(?:r#)?(\w+): (.*)$', f)
            if not m or re.search(r'\bskip\b(?!_)', got): continue
            if 'flatten' in got: out.update(self.make(m[2], r, depth) or {}); continue
            soft = 'default' in got or m[2].startswith('Option<')
            if soft and r.random() < .35: continue
            out[word(got, 'rename') or renamed(m[1], how, False)] = self.make(m[2], r, depth + 1, m[1])
        return out

    def make(self, t, r, depth=0, key=''):
        if t in self.types and '.' in t: return self.of(self.types[t], r, depth)
        t = t.strip().split('::')[-1] if '<' not in t else re.sub(r'^(\w+::)+', '', t.strip())
        m = re.match(r'(\w+)<(.*)>$', t)
        if m:
            of = split(m[2])
            if m[1] == 'Option': return None if r.random() < .3 else self.make(of[0], r, depth, key)
            if m[1] in ('Vec', 'BTreeSet'): return [self.make(of[0], r, depth + 1, key) for _ in range(r.choice([0, 1, 1, 2, 3]) if depth < 6 else 0)]
            if m[1] in ('BTreeMap', 'HashMap'): return {r.choice(NAMES + ['a', 'b']): self.make(of[1], r, depth + 1, key) for _ in range(r.choice([0, 1, 2]))}
            if m[1] in ('Box', 'Cow', 'Arc'): return self.make(of[-1], r, depth, key)
        if t in ('String', '&str', 'str'): return self.text(r, key)
        if t == 'bool': return r.random() < .5
        if t in ('u8', 'u16'): return r.choice([0, 1, 5, 200])
        if t in ('u32', 'u64', 'i64', 'usize', 'i32'): return self.number(r, key)
        if t in ('f64', 'f32'): return r.choice([0.0, 0.5, 1.25, 12.345678, 1e-7, 3.0])
        if t == 'Value': return self.value(r, depth)
        # a name two files have is the file's own that says it
        it = self.types.get(self.home + '.' + t) or self.types.get(t)
        if it is None: return self.text(r, key)
        was, self.home = self.home, it[3]
        try: return self.of(it, r, depth)
        finally: self.home = was

    def of(self, it, r, depth):
        kind, got, body, _ = it
        how = word(got, 'rename_all')
        if kind == 'struct': return self.fields(body, how, r, depth)
        tag, content = word(got, 'tag'), word(got, 'content')
        vgot, v = attrs(r.choice(body))
        m = re.match(r'(\w+)\s*(?:\{(.*)\}|\((.*)\))?$', v)
        name = word(vgot, 'rename') or renamed(m[1], how, True)
        inner = None
        if m[2] is not None: inner = self.fields(split(m[2]), word(vgot, 'rename_all') or word(got, 'rename_all_fields'), r, depth)
        elif m[3] is not None: inner = self.make(split(m[3])[0], r, depth + 1)
        if 'untagged' in got: return inner
        if tag and content: return {tag: name, content: inner}
        if tag: return {tag: name, **(inner if isinstance(inner, dict) else {})}
        return name if inner is None else {name: inner}

    def text(self, r, key):
        if key in ('name', 'fragment', 'chat', 'agent', 'app', 'canonical_name'): return r.choice(NAMES)
        if key in ('id', 'npub', 'owner', 'principal', 'by', 'who'): return r.choice(NPUB + ['7', 'abc'])
        if key.endswith(('sha', 'commit', 'live', 'main', 'hash', 'pubkey', 'key')): return ''.join(r.choice('0123456789abcdef') for _ in range(64))
        if key in ('canonical', 'inbox', 'url', 'link'): return r.choice(['https://todo--k3x9.fragment.example/', 'http://x.localhost:1/a?b=c'])
        return r.choice(WORDS)

    def number(self, r, key):
        if key.endswith(('at', 'since', 'until', 'ms')): return NOW + r.choice([-90000000000, -86400000 * 3, -3600000 * 5, -61000, 7200000, 86400000 * 40])
        return r.choice([0, 1, 2, 7, 60, 999, 1000, 1024, 5000000, 123456789, 20000000000])

    def value(self, r, depth):
        if depth > 5: return r.choice(WORDS)
        k = r.random()
        if k < .5: return {r.choice(['text', 'z', 'a', 'kind', 'n', 'author']): self.value(r, depth + 1) for _ in range(r.randrange(4))}
        if k < .6: return [self.value(r, depth + 1) for _ in range(r.randrange(3))]
        return r.choice(WORDS + [0, 1, -5, 1.5, 1e21, 2.0, True, False, None])


def of_repo(root):
    return Shapes(sorted(glob.glob(root + '/crates/proto/src/**/*.rs', recursive=True)) + sorted(glob.glob(root + '/crates/core/src/**/*.rs', recursive=True)) + sorted(glob.glob(root + '/cli/src/*.rs')))
