"""A Blood file's text with its brackets matched and its strings marked
(bridge/tools/auto.py's, as a module)."""
import re

OPEN, CLOSE = '([{', ')]}'


class Text:
    """A file's text, its brackets matched and its strings marked."""

    def __init__(self, s):
        self.s, self.pair, self.quoted = s, {}, bytearray(len(s))
        self.starts, self.ends = {}, {}
        self.scan(0, len(s), None)

    def scan(self, i, end, until):
        s, stack = self.s, []
        while i < end:
            c = s[i]
            if s.startswith('//', i):
                j = s.find('\n', i)
                j = end if j < 0 else j
                for k in range(i, j): self.quoted[k] = 1
                i = j
            elif c == 'r' and re.match(r'r#*"', s[i:i + 6]) and not re.match(r'\w', s[i - 1:i]):
                h = re.match(r'r(#*)"', s[i:i + 6]).group(1)
                at = i + 1 + len(h); j = s.find('"' + h, at + 1)
                j = end if j < 0 else j
                for k in range(i + 1, min(j + 1 + len(h), end)): self.quoted[k] = 1
                self.starts[at] = j + len(h); self.ends[j + len(h)] = at
                i = j + 1 + len(h)
            elif c == '"':
                i = self.string(i, end)
            elif c == "'" and re.match(r"'(\\.[^']*|[^'\\])'", s[i:i + 12]):
                j = i + len(re.match(r"'(\\.[^']*|[^'\\])'", s[i:i + 12]).group(0))
                for k in range(i, j): self.quoted[k] = 1
                i = j
            elif c in OPEN:
                stack.append(i); i += 1
            elif c in CLOSE:
                if not stack and until == c: return i
                if stack:
                    o = stack.pop(); self.pair[o] = i; self.pair[i] = o
                i += 1
            else:
                i += 1
        return i

    def string(self, i, end):
        s, at = self.s, i
        i += 1
        self.quoted[at] = 1
        while i < end and s[i] != '"':
            if s[i] == '\\':
                self.quoted[i] = self.quoted[min(i + 1, end - 1)] = 1; i += 2
            elif s.startswith('${', i):
                self.quoted[i] = self.quoted[i + 1] = 1
                j = self.scan(i + 2, end, '}')
                self.pair[i + 1] = j; self.pair[j] = i + 1
                if j < end: self.quoted[j] = 1
                i = j + 1
            elif s[i] == '$' and re.match(r'\$[a-z_]\w*', s[i:]):
                self.quoted[i] = 1
                i += len(re.match(r'\$[a-z_]\w*', s[i:]).group(0))
            else:
                self.quoted[i] = 1; i += 1
        if i < end: self.quoted[i] = 1
        self.starts[at] = i; self.ends[i] = at
        return i + 1

    def chain(self, i):
        """The postfix expression at `i`: its end, and each `.name` step's
        (dot, name, end of the step) in order."""
        s, steps = self.s, []
        while True:
            m = re.match(r'(!|-(?=[\w(])|try |move |mut )', s[i:])
            if not m: break
            i += len(m.group(0))
        if s[i:i + 2] == 'b"': i += 1
        if s[i] == '"': i = self.starts.get(i, i) + 1
        elif s[i] in OPEN: i = self.pair.get(i, i) + 1
        elif s[i] == "'": i += len(re.match(r"'(\\.[^']*|[^'\\])'", s[i:]).group(0))
        elif re.match(r'\.?\w+', s[i:]): i += len(re.match(r'\.?\w+', s[i:]).group(0))
        else: return i, steps
        while i < len(s):
            m = re.match(r'<[\w\s.,<>()\[\]]*?>(?=\()', s[i:])
            if m and not s[i - 1].isspace(): i += len(m.group(0)); continue
            if s[i] in '([': i = self.pair.get(i, i) + 1; self._grow(steps, i); continue
            if s[i] == '?' and s[i:i + 2] != '??': i += 1; self._grow(steps, i); continue
            m = re.match(r'(\s*)\.(\w+)', s[i:])
            if m and (not m.group(1) or '\n' in m.group(1)) and s[i:].lstrip()[:2] != '..':
                dot = i + len(m.group(1)); i += len(m.group(0)); steps.append([dot, m.group(2), i]); continue
            if s[i] == ' ' and s[i + 1:i + 2] == '{' and re.search(r'(^|[.\s(\[])[A-Z]\w*$', s[max(0, i - 80):i]): i = self.pair.get(i + 1, i) + 1; self._grow(steps, i); continue
            break
        return i, steps

    @staticmethod
    def _grow(steps, i):
        if steps: steps[-1][2] = i

    def around(self, i):
        """The bracket `i` is inside of."""
        best = -1
        for o, c in self.pair.items():
            if o < c and o < i <= c and o > best: best = o
        return best

    def shorthand(self, i):
        """Whether the name at `i` stands alone as a field of a literal."""
        o = self.around(i)
        if o < 0 or self.s[o] != '{' or not re.search(r'[A-Z]\w*(<[^{}]*>)? $', self.s[max(0, o - 80):o]): return False
        m = re.match(r'\w+', self.s[i:])
        after = self.s[i + len(m.group(0)):].lstrip() if m else ''
        before = self.s[:i].rstrip()
        return bool(m) and after[:1] in (',', '}') and before[-1:] in (',', '{')


def definition(s, i):
    """The start and end of the definition `i` is in."""
    line = s.rfind('\n', 0, i) + 1
    while True:
        l = s[line:s.find('\n', line) if s.find('\n', line) >= 0 else len(s)]
        if re.match(r'(@inline |pub |priv )*(fn|test) |    fn ', l): break
        if line == 0: return None
        line = s.rfind('\n', 0, line - 1) + 1
    pad = '\n    }' if l.startswith('    fn') else '\n}'
    end = s.find(pad, line)
    return line, (len(s) if end < 0 else end + len(pad))


def words_of(t, a, b, name):
    """Where `name` is said as a name between `a` and `b`."""
    for m in re.finditer(r'\b' + name + r'\b', t.s[a:b]):
        k = a + m.start()
        if not t.quoted[k] and (t.s[k - 1:k] != '.' or t.s[k - 2:k] == '..'): yield k


def back(t, i):
    """Where the postfix expression that ends at `i` (its next step's dot) starts."""
    s, b = t.s, i
    while b > 0:
        c = s[b - 1]
        if c in ')]}' and b - 1 in t.pair and (not t.quoted[b - 1]): b = t.pair[b - 1]; continue
        if c == '"' and b - 1 in t.ends:
            b = t.ends[b - 1]
            if s[b - 1:b] == 'b' and not re.match(r'\w', s[b - 2:b - 1]): b -= 1
            continue
        if re.match(r'[\w?]', c): b -= 1; continue
        if c == '.' and s[b - 2:b] != '..': b -= 1; continue
        m = re.search(r'\n\s*$', s[:b])
        if m and s[b:b + 1] == '.' and s[b:b + 2] != '..' and '//' not in s[s.rfind('\n', 0, m.start()) + 1:m.start()]: b = m.start(); continue
        break
    return b


def swap(s, pattern, new, flags=0):
    """`re.sub` that leaves strings and comments alone (an interpolation is code)."""
    if not re.search(pattern, s, flags): return s
    t = Text(s)
    return re.sub(pattern, lambda m: m.group(0) if t.quoted[m.start()] else (new(m) if callable(new) else m.expand(new)), s, flags=flags)


def put(s, edits):
    """The edits that do not touch another, the innermost first: what is left waits a round."""
    kept = []
    for a, b, new in sorted(edits, key=lambda e: e[1] - e[0]):
        if all(b <= x or a >= y for x, y, _ in kept): kept.append((a, b, new))
    for a, b, new in sorted(kept, reverse=True): s = s[:a] + new + s[b:]
    return s


def calls(s, pattern, new):
    """Every `HEAD(args)` whose head matches: `new(m, args)` in its place."""
    for _ in range(12):
        if not re.search(pattern + r'\(', s): return s
        t, edits = Text(s), []
        for m in re.finditer(pattern + r'\(', s):
            o = m.end() - 1
            if t.quoted[m.start()] or o not in t.pair: continue
            r = new(m, args(t, o, t.pair[o]))
            if r is not None: edits.append((m.start(), t.pair[o] + 1, r))
        if not edits: return s
        s = put(s, edits)
    return s


def args(t, o, e):
    """The arguments between the brackets `o` and `e`."""
    out, a, i = [], o + 1, o + 1
    while i < e:
        if i in t.starts: i = t.starts[i] + 1; continue
        if t.quoted[i]: i += 1; continue
        if i in t.pair and t.pair[i] > i: i = t.pair[i] + 1; continue
        if t.s[i] == ',': out.append(t.s[a:i].strip()); a = i + 1
        i += 1
    last = t.s[a:e].strip()
    return out + ([last] if last else [])


def steps(s, name, new):
    """Every `RECEIVER.name(args)`: `new(receiver, args)` in its place."""
    for _ in range(12):
        if not re.search(r'\.' + name + r'\(', s): return s
        t, edits = Text(s), []
        for m in re.finditer(r'\s*\.' + name + r'\(', s):
            o = m.end() - 1
            if t.quoted[o] or o not in t.pair: continue
            b = back(t, m.start())
            if b == m.start(): continue
            r = new(s[b:m.start()], args(t, o, t.pair[o]))
            if r is not None: edits.append((b, t.pair[o] + 1, r))
        if not edits: return s
        s = put(s, edits)
    return s
