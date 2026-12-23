#!/usr/bin/env python3
"""Mends what the checker says plainly enough to mend by script.

    python3 blood/cell/tools/auto.py [ROUNDS] [FILE…]     from the checkout's root

Each round runs `blood check cell --all-errors`, edits at the places the
refusals name (one a definition), and starts over, until a round finds
nothing it knows. It only makes edits that keep the meaning: `.clone()`, `mut`
and `move` marks, `needs { worker.Host }`, a test's `provide`, `js.text(…)`
round a text compared with JSON, and the like. FILEs (as `cell/x.blood`)
limit it to those: give it your own slice's.
"""
import os, re, subprocess, sys

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))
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


RETURNS = {}


def returns():
    """What each function of the cell says it answers: by its full name, and a
    method by its last word where all of that name answer the same."""
    if RETURNS: return RETURNS
    seen = {}
    for top, _, fs in os.walk(os.path.join(ROOT, 'cell')):
        for f in fs:
            if not f.endswith('.blood') or '_embeds' in f: continue
            text = open(os.path.join(top, f)).read()
            ns = re.search(r'^namespace (\S+)', text, re.M)
            for m in re.finditer(r'^(?:pub |priv )?fn ([\w.#]+)(?:<.*?>)?\(.*?\) -> (.*?)(?: needs \{| fails \{| from \{| \{)', text, re.M):
                n = m.group(1)
                for k in {n, (ns.group(1) + '.' if ns else '') + n, n.split('.')[-1]}: seen.setdefault(k, set()).add(m.group(2))
    RETURNS.update({k: next(iter(v)) for k, v in seen.items() if len(v) == 1})
    return RETURNS


ints_ = ('to_u8', 'to_u16', 'to_u32', 'to_u64', 'to_i32', 'to_i64')


class Mend:
    def __init__(self, path, text):
        self.path, self.t, self.edits = path, Text(text), []
        self.lines = [0]
        for m in re.finditer('\n', text): self.lines.append(m.end())

    def at(self, line, col):
        """The checker counts bytes; Python counts characters."""
        a = self.lines[line - 1]
        l = self.t.s[a:self.t.s.find('\n', a)]
        return a + len(l.encode()[:col - 1].decode(errors='ignore'))

    def put(self, a, b, new): self.edits.append((a, b, new)); return True

    def wrap(self, i, before, after):
        if re.match(r'(let|match|if|while|for|loop|defer)\b', self.t.s[i:]): return False
        end, _ = self.t.chain(i)
        if before and self.t.s.startswith(before, i) or after and self.t.s[i:end].endswith(after): return False
        if self.t.s[end:end + 1] == '<' or after == '.clone()' and re.fullmatch(r'(\w+\.){2,}[a-z_]\w*', self.t.s[i:end]) and self.t.s.startswith('fragment.', i): return False # a function's name
        if self.t.shorthand(i):
            n = self.t.s[i:end]; return self.put(i, end, f'{n}: {before}{n}{after}')
        return self.put(i, end, before + self.t.s[i:end] + after)

    def mend(self, code, msg, i, name):
        t, s = self.t, self.t.s
        d = definition(s, i)
        k = re.match(r'(return|fail|break) ', s[i:])
        if k: i += len(k.group(0))
        if code == 'service_wiring' and 'enclosing definition does not hold' in msg and d: return self.needs(d)
        r = self.more(code, msg, i, name, d)
        if r is None: r = self.second(code, msg, i, d)
        if r is not None: return r
        if code == 'moved_read_param' or code in ('invalid_copy', 'moved_binding') and 'clone' in msg: return self.wrap(i, '', '.clone()')
        if code == 'convention_mismatch':
            if 'closure parameter 1 expects `move`' in msg and s[i] == '{':
                return self.put(i + 1, i + 2, ' move ')
            if 'by `move`, but this argument is' in msg:
                if s.startswith('move ', i): return False
                end, steps = t.chain(i)
                n = s[i:end]
                if d and re.fullmatch(r'[a-z_]\w*', n) and not t.shorthand(i) and re.search(r'let (mut )?' + n + r'\b', s[d[0]:i]) and not re.search(r'\n\s+(for|while|loop)\b', s[d[0]:i]) and '=>' not in s[max(d[0], s.rfind('\n', 0, i)):i] and not any(True for _ in words_of(t, end, d[1], n)):
                    return self.put(i, i, 'move ')
                return self.wrap(i, '', '.clone()')
            m = re.match(r'(?:\w+\.)*[A-Z]\w*\.([a-z_]\w*)(?=[,)])', s[i:])
            if 'by `view`, but this argument is `move`' in msg and m: return self.put(i, i + len(m.group(0)), '{ c => c.' + m.group(1) + '() }')
            if 'by `mut`, but this argument is `view`' in msg and not s.startswith('mut ', i): return self.put(i, i, 'mut ')
        if code in ('cannot_mutate_immutable_borrow', 'invalid_inout_argument') and d:
            m = re.match(r'(mut )?([a-z_]\w*)', s[i:])
            for n in ([m.group(2)] if m else []) + re.findall(r'(?:parameter|local) `(\w+)`', msg):
                sig = s[d[0]:s.find('\n', d[0])]
                p = re.search(r'([(,] ?)' + n + ': ', sig)
                if n == 'me' and re.search(r'me: [\w.]*Cell\b', sig): continue  # an object is shared: its cells change, it does not
                if p: return self.put(d[0] + p.end(1), d[0] + p.end(1), 'mut ')
        if code == 'trait_impl' and 'std.Show` for `std.json.Value' in msg:
            if s[i - 1] == '$': n = re.match(r'\w+', s[i:]).group(0); return self.put(i, i + len(n), '{std.json.encode(' + n + ')}')
            if s[i] == '$': n = re.match(r'\$(\w+)', s[i:]).group(1); return self.put(i, i + len(n) + 1, '${std.json.encode(' + n + ')}')
            if s[i - 2:i] == '${': return self.put(i, t.pair[i - 1], 'std.json.encode(' + s[i:t.pair[i - 1]] + ')')
        if code == 'trait_impl' and re.search(r'no impl of `std.Json` for `(base\.Oops|os\.Error|std\.json\.Bad)`', msg):
            b = i if s.startswith('js.of(', i) else s.rfind('js.of(', 0, i + 1)
            if b >= 0 and i - b <= 6:
                x = s[b + 6:t.pair[b + 5]]
                return self.put(b, t.pair[b + 5] + 1, f'js.text("${x}")' if re.fullmatch(r'\w+', x) else 'js.text("${' + x + '}")')
        if code == 'let_else_falls_through' and d and s.startswith('base.broken(', i):
            head = s[d[0]:s.find('\n', d[0])]
            if head.startswith('test '): return self.put(i, i + 12, 'fail base.oops(')
            return self.put(i, i + 12, 'return base.broken(')
        if code == 'untyped_literal' and s[:i].endswith('js.of('):
            m = re.match(r'-?\d[\d_]*(?=\))', s[i:])
            if m: return self.put(i + len(m.group(0)), i + len(m.group(0)), 'i64')
        if code == 'type_mismatch' and 'expected `std.text.Char`, found `u32`' in msg:
            m = re.match(r"'(\\.[^']*|[^'\\])'", s[i:])
            if m: return self.put(i, i + len(m.group(0)), 'std.text.Char(' + m.group(0) + ')')
        if code == 'second_class_closure' and s.startswith('str.len', i): return self.put(i, i + 7, '{ x => x.len() }')
        if code == 'trait_impl' and re.search(r'no impl of `std.Json` for `\[', msg) and s.startswith('js.of(', i):
            return self.put(i, i + 6, 'js.all(')
        if code == 'trait_impl' and re.search(r'no impl of `std.Json` for `\[', msg):
            b = s.rfind('js.of(', 0, i + 1)
            if b >= 0 and i - b <= 6: return self.put(b, b + 6, 'js.all(')
        if code == 'type_mismatch':
            m = re.search(r'expected `(.*?)`, found `(.*?)`', msg)
            if m:
                want, got = m.groups()
                if want == 'std.json.Value' and s.startswith('js.at(', i):
                    # `v["k"] == "x"`: the other side is a value too
                    end, _ = t.chain(i); q = re.match(r' (==|!=) ', s[end:])
                    if q:
                        a = end + 4; e, _ = t.chain(a)
                        if not s.startswith(('js.', '.None', '.Some'), a): return self.put(a, e, ('js.text(' if got == 'str' and s[a] == '"' else 'js.of(') + s[a:e] + ')')
                    return False
                if want == 'std.json.Value' and got == 'str': return self.wrap(i, 'js.text(', ')')
                if want == 'std.json.Value' and got in ('u64', 'i64', 'bool', 'u32', 'i32', 'f64'): return self.wrap(i, 'js.of(', ')')
                if want == 'str' and got == 'std.Vec<std.text.Char>': return self.wrap(i, 'seq.text(', ')')
                if want.startswith('std.Vec<') and got.startswith('['): return self.vec(i)
                if want.startswith('[') and got.startswith('buf<'): return False # a list's own items: js.array(v) gives a Vec
                if want == '[T0]' and got.startswith('sorted.Map<'): return self.wrap(i, '', '.pairs()')
                if want == '[T0]' and got.startswith('sorted.Set<'): return self.wrap(i, '', '.list()')
                if want == '[T0]' and got == 'str' and s[:i].endswith('seq.has('):
                    b = i - 8; end = t.pair[i - 1]; e, _ = t.chain(i)
                    return self.put(b, end + 1, s[i:e] + '.contains(' + s[e:end].lstrip(', ') + ')')
            if 'this call does not fail: drop the `try`' in msg: return self.no_try(i)
        if code == 'view_escapes':
            end, steps = t.chain(i)
            f = next((x for x in steps if x[1] == 'filter'), None)
            if f and not s[i:f[0]].endswith((')', '.clone')): return self.put(f[0], f[0], '.clone()')
            m = re.match(r'\.(?:Some|Ok|Err)\(([a-z_]\w*)\)', s[i:])
            if m: return self.put(i + m.end(1), i + m.end(1), '.clone()')
        if code == 'dot_call' and 'ambiguous dot call .path' in msg:
            # a call's path: the trait of the object that takes it
            m = re.match(r'(\w+)\.path\(\)', s[i:])
            on = 'fragment.cell.ledger.Route' if self.path == 'cell/ledger.blood' else 'fragment.cell.registry.calls.Call' if self.path == 'cell/lib.blood' or 'registry' in self.path else 'fragment.cell.routed.Call'
            if m: return self.put(i, i + len(m.group(0)), f'{on}.path({m.group(1)})')
        if code == 'dot_call': return self.method(msg, i, d)
        if code == 'unknown_field':
            m = re.search(r'no `(id|kind|owner|held)` field on fragment\.cell\.routed\.Signed', msg)
            if m:
                # Rust's `Deref` of `Signed` to its identity
                k = re.search(r'\.' + m.group(1) + r'\b', s[i:i + 200])
                if k: return self.put(i + k.start(), i + k.start(), '.identity')
            m = re.search(r'no `(\d)` field on \S+: it has `v0`', msg)
            if m:
                k = re.search(r'\.' + m.group(1) + r'\b', s[i:i + 200])
                if k: return self.put(i + k.start() + 1, i + k.start() + 1, 'v')
            if re.search(r'no `(cell|core|proto|templates|nip98)` field on ', msg) and d: return self.shadowed(d)
        if code == 'unhandled_failure' and ' raises ' in msg and d:
            e = re.search(r'raises `(.*?)`', msg).group(1)
            end, _ = t.chain(i)
            k = re.search(r'let _ = $', s[:i])
            if k and s[end:end + 1] in '\n;': return self.put(i, end, '(try ' + s[i:end] + ')')
            if s[:i].endswith('base.must('): return self.put(i - 5, end, 'sure((try ' + s[i:end] + ')')
            head = s[d[0]:s.find('\n', d[0])]
            inside = s[d[0]:i].count('=>') and re.search(r'\{ ?[^{}\n]*=>[^{}]*$', s[d[0]:i])
            if not inside and (head.startswith('test ') or f'fails {{ {e} }}' in head) and s[i:i + 4] != 'try ' and s[end:end + 1] != '?': return self.put(end, end, '?')
        if code == 'type_argument':
            if 'takes 1 type argument, but 0' in msg:
                a = s.rfind('\n', 0, i) + 1
                l = re.match(r'\s*let (?:mut )?\w+: (.+?) = ', s[a:i])
                f = re.match(r'(std\.json\.decode(_bytes)?|js\.(read|decode|raw_of))\(', s[i:])
                if l and f and re.fullmatch(r'.*= \(?(base\.\w+\(\(?)?\(?(try )?\(?', s[a:i]) and '=>' not in s[a:i]:
                    ty = l.group(1); o = re.fullmatch(r'Option<(.*)>', ty)
                    e, _ = t.chain(i)
                    return self.put(i + len(f.group(0)) - 1, i + len(f.group(0)) - 1, f'<{o.group(1) if o and not s[e:].startswith((").ok()?", ").ok() ??")) else ty}>')
        return False

    # What the cell's own pass added.

    def more(self, code, msg, i, name, d):
        t, s = self.t, self.t.s
        end, steps = t.chain(i)
        head = s[d[0]:s.find('\n', d[0])] if d else ''
        said = re.search(r'fails \{ ?([^}]*?) ?\}', head)
        said = [x.strip() for x in said.group(1).split(',')] if said else []
        ours = any(x.endswith('CellError') for x in said)
        if code == 'moved_read_param' and d:
            # Rust took an answer or a form by value
            n = re.search(r'read parameter `(\w+)`', msg).group(1)
            p = re.search(r'([(,] ?)' + n + r': (worker\.Response|[\w.]*Form|worker\.Headers)\b', head)
            if n != 'me' and p: return self.put(d[0] + p.end(1), d[0] + p.end(1), 'move ')
            m = re.match(r'match (\w+) \{', s[i:])
            if m and m.group(1) == n: return self.put(i + 6 + len(n), i + 6 + len(n), '.clone()')
        if code == 'privacy_violation' and 'priv struct literal' in msg:
            # a method lives beside its type: what it builds must be `pub`
            m = re.match(r'([A-Z]\w*) \{', s[i:])
            k = m and re.search(r'^(priv |pub )?struct ' + m.group(1) + r'\b[^\n]*\{', s, re.M)
            if not k: return False
            z = t.pair[k.end() - 1]
            if s.startswith('priv ', k.start()): self.put(k.start(), k.start() + 5, 'pub ')
            for f in re.finditer(r'(?:(?<=\n    )|(?<=[{,] ))priv (?=\w+:)', s[k.end() - 1:z]): self.put(k.end() - 1 + f.start(), k.end() - 1 + f.end(), 'pub ')
            return True
        if code == 'unhandled_failure' and ours:
            c = ' catch { e => fail e.cell() }'
            m = re.match(r'`(base\.Oops|fragment\.core\.stripe\.NotSold)` is not handled here', msg)
            a = re.match(r'`[^`]*` raises `([^`]*)`, which is not handled here', msg)
            if m:
                q = [k for k in range(i, end) if s[k] == '?' and s[k + 1] != '?' and s[k - 1] != '?' and not t.quoted[k] and t.around(k) == t.around(i)]
                if len(q) != 1: return False
                k = q[0]
                whole = k == end - 1 and re.match(r'\n|\)|,| \}', s[end:]) and re.search(r'(= |=> |\n\s*|return |\(|, |\{ )$', s[:i])
                return self.put(i, k + 1, s[i:k] + c if whole else '(' + s[i:k] + c + ')')
            if a and 'only catches failures raised with' not in msg and s[end:end + 1] != '?' and s[i:i + 4] != 'try ':
                e = a.group(1)
                line = s[s.rfind('\n', 0, i) + 1:i]
                l = re.fullmatch(r'\s*(?:let (?:mut )?(\w+)(?:: [^=]+)? = |for [^=]* in |return )?', line)
                if '=>' in line or not l or not s[end:end + 1] in '\n ;' or s[end:end + 2] == ' {' and 'for ' not in line: return None
                if l.group(1):
                    n = l.group(1); uses = [s[k:k + 40] for k in words_of(t, end, d[1], n)]
                    if any(not re.match(n + r'\?(?!\?)', u) for u in uses) and any(re.match(n + r'(\?(?!\?)|\.(ok|err|map_err|is_ok|is_err)\()', u) for u in uses): return self.put(i, i, 'try ')
                    before = [s[k - 11:k] for k in words_of(t, end, d[1], n)]
                    if any(b.endswith('match ') or b.endswith('try ') for b in before): return self.put(i, i, 'try ')
                if e == 'base.Oops': return self.put(end, end, c)
                if e in said or e.endswith('CellError'): return self.put(end, end, '?')
            return None
        if code == 'type_mismatch':
            m = re.search(r'expected `([^`]*)`, found `([^`]*)`', msg)
            if "this function's return type is `()`" in msg and m and d and m.group(1) == '()' and '->' not in head.split(') needs')[0].split(') fails')[0] and m.group(2) not in ('()', 'bool'):
                if m.group(2) in ('std.Vec<()>', 'worker.JsValue', 'u64'):  # an answer Rust's `;` let go
                    line = s.rfind('\n', 0, i) + 1
                    return self.put(i, i, 'let _ = ') if s[line:i].isspace() and not s.startswith('let ', i) else False
                k = re.search(r'\)( needs \{| fails \{| \{)', head)
                return self.put(d[0] + k.start() + 1, d[0] + k.start() + 1, ' -> ' + m.group(2)) if k else False
            if 'the operand of `?` is a call that can fail' in msg:
                if s[end - 1] == '?' and s[end - 2] != '?' and s[i:end].count('?') == 1: return self.put(end - 1, end, '')
                q = re.match(r'\?(?!\?)', s[end:])
                return self.put(end, end + 1, '') if q else None
            if m:
                want, got = m.groups()
                if '`()`' in msg and "return type" in msg: return None
                ints = ('u8', 'u16', 'u32', 'u64', 'i32', 'i64', 'usize')
                if want in ints and got in ints:
                    x = s[i:end]
                    if re.fullmatch(r'-?[\d_]+', x) or not re.match(r'[\w(]', x): return False
                    if x.endswith('.clone()'): return self.put(steps[-1][0], end, f'.to_{want}()')
                    return self.wrap(i, '', f'.to_{want}()')
                if got == 'base.Oops' and re.fullmatch(r'\w+(\.clone\(\))?', s[i:end]):
                    x = s[i:end].replace('.clone()', '')
                    if want == 'str': return self.put(i, end, x + '.says')
                    if want.endswith('error.CellError'): return self.put(i, end, x + '.cell()')
                if want == 'base.Oops' and got == 'str': return self.wrap(i, 'base.oops(', ')')
                if want == 'worker.SqlStorageValue' and got in ('str', 'i64', 'Option<str>', 'std.Option<str>', 'std.Option<i64>'):
                    if steps and steps[-1][1] == 'clone': return self.put(steps[-1][0], end, '.bound()')
                    return self.wrap(i, '', '.bound()')
                if want == 'std.Option<str>' and got == 'std.Option<view str>': return self.wrap(i, '', '.map({ move x => x.clone() })')
                if want.startswith('sorted.Map<') and got.startswith('std.Vec<('): return self.wrap(i, 'sorted.Map.of(', ')')
                if want == 'worker.JsValue' and got == 'str' :
                    if steps and steps[-1][1] == 'clone': return self.put(i, end, 'worker.JsValue.from_str(' + s[i:steps[-1][0]] + ')')
                    return self.wrap(i, 'worker.JsValue.from_str(', ')')
                if want == 'worker.JsValue' and got in ('[u8]', 'std.Vec<u8>'): return self.wrap(i, 'worker.JsValue.from_bytes(', ')')
        if code == 'dot_call' and 'the leading-dot call .Some has no expected type' in msg and s.startswith('.Some(', i): return self.put(i, i, 'Option')
        if code == 'dot_call':
            m = re.search(r'no method `\.(\w+)` on `(.*?)`', msg)
            if m:
                n, on = m.groups(); st = next((x for x in steps if x[1] == n), None)
                if st:
                    dot, _, e = st; rcv = s[i:dot].rstrip(); inner = s[dot + 2 + len(n):t.pair.get(dot + 1 + len(n), e)]
                    if on == 'bool' and n in ints_: return self.put(i, e, f'(if {rcv} {{ 1 }} else {{ 0 }})')
                    if n == 'clamp': return self.put(i, e, f'std.num.clamp({rcv}, {inner})')
                    if n == 'or' and on.startswith('std.Option<'): return self.put(i, e, f'base.either({rcv}, {inner})')
                    if n == 'or_else' and on.startswith('std.Option<') and re.match(r'\{ => ?', inner): return self.put(i, e, f'base.either({rcv}, {re.sub(r"^[{] => ?", "", inner)[:-1].strip()})')
                    if n in ('take', 'first_n') and (on.startswith('[') or on.startswith('std.Vec<')): return self.put(i, e, f'seq.first_of({rcv}, {inner})')
                    if n == 'skip' and (on.startswith('[') or on.startswith('std.Vec<')): return self.put(i, e, f'seq.after({rcv}, {inner})')
                    if n == 'take_while' and (on.startswith('[') or on.startswith('std.Vec<')): return self.put(i, e, f'seq.take_while({rcv}, {inner})')
                    if n == 'as_slice': return self.put(dot, e, '')
                    if n == 'as_array' and 'Value' in on: return self.put(i, e, f'js.array({rcv})')
                    if n == 'as_object' and 'Value' in on: return self.put(i, e, f'js.object({rcv})')
                    if n in ('first', 'get_view') and on.startswith('[') and inner in ('', '0'): return self.put(i, e, f'seq.first({rcv})')
                    if n == 'flatten' and 'std.Option<' in on and on.startswith(('[', 'std.Vec<')): return self.put(i, e, f'seq.filter_map({rcv}, {{ x => x.clone() }})')
        if code == 'invalid_inout_argument':
            st = next((x for x in steps if x[1] in ('next', 'try_pop', 'pop')), None)
            if st and s[st[0]:].startswith(('.next()', '.try_pop()', '.pop()')): return self.put(i, st[0] + 3 + len(st[1]), f'seq.{"first" if st[1] == "next" else "last"}({s[i:st[0]]})')
        if code == 'trait_impl' and re.search(r'no impl of `std.Json` for `\[', msg):
            m = re.search(r'(std\.json\.encode\(|, )(\w+)\)', s[i:s.find('\n', i)])
            if m: return self.put(i + m.end(2), i + m.end(2), '.to_vec()')
        if code == 'trait_impl':
            if re.search(r'no impl of the required trait for (this type|`std\.Vec<)', msg):
                st = next((x for x in steps if x[1] == 'next'), None)
                if st: return self.put(i, st[0] + 7, f'seq.first({s[i:st[0]]})')
            if re.search(r'no impl of the required trait for (this type|`sorted\.Map<)', msg) and re.search(r'for \([\w, ]*\) in (move )?$', s[:i]): return self.wrap(i, '', '.pairs()')
            if 'no impl of `std.Show` for this type' in msg:
                n = re.match(r'\$([a-z_]\w*)', s[i:]) or s[i - 1] == '$' and re.match(r'([a-z_]\w*)', s[i:])
                if n:
                    a = i if s[i] == '$' else i - 1
                    return self.put(a, a + 1 + len(n.group(1)), '${std.json.encode(' + n.group(1) + ')}')
        if code == 'view_escapes' and s[i] == '(':
            z = t.pair[i]; x = s[i + 1:z]
            m = re.match(r'(.*?) \?\? ', x)
            if m and re.fullmatch(r'[\w.]+', m.group(1)): return self.put(i, i + 1 + m.end(), '(' + m.group(1) + '.clone() ?? ')
        if code == 'convention_mismatch' or code == 'second_class_closure' or 'second-class' in msg:
            # a function's name where a closure is wanted
            m = re.match(r'(?:\w+\.)*[A-Z]\w*\.[a-z_]\w*(?=\))|(?:[a-z_]\w*\.)+[a-z_]\w*(<[^()]*>)?(?=\))', s[i:])
            if m and re.search(r'\.(map|and_then|filter|map_err)\($', s[:i]): return self.put(i, i + len(m.group(0)), '{ move x => ' + m.group(0) + '(x) }')
        return None

    # The rules of the pass after core's `Copy` refusals went (they had hidden
    # half of the cell's own).

    RESULTS = ('and_then', 'map', 'map_err', 'map_or', 'inspect_err', 'ok', 'err', 'is_ok', 'is_err', 'unwrap_or_default')

    def second(self, code, msg, i, d):
        t, s = self.t, self.t.s
        end, steps = t.chain(i)
        m = re.search(r'expected `([^`]*)`, found `([^`]*)`', msg)
        want, got = m.groups() if m else ('', '')
        if code == 'type_mismatch' and not m and s.startswith('js.at(', i):
            q = re.match(r' (==|!=) ', s[end:])
            if q:
                a = end + 4; e, _ = t.chain(a)
                if not s.startswith(('js.', '.None', '.Some'), a): return self.put(a, e, 'js.of(' + s[a:e] + ')')
        if code == 'unknown_field' and 'no variant `Some` on std.json.Value' in msg and s.startswith('.Some(', i): return self.put(i, i + 6, 'js.of(')
        if code == 'type_mismatch' and want == 'str':
            if got == 'worker.Method': return self.wrap(i, '', '.as_str()')
            if got == 'std.url.Url' and re.match(r'[\w.]+$', s[i:end]): return self.wrap(i, '', '.text')
            if s[:i].endswith('base.quoted('):
                if got == 'std.Option<str>': return self.put(i - 1, i, '_some(')
                if got == 'std.Vec<str>' or re.fullmatch(r'\[str(; \d+)?\]', got): return self.put(i - 1, i, '_all(')
        ints = ('u8', 'u16', 'u32', 'u64', 'i32', 'i64')
        if want in ints and got == 'std.Option<' + want + '>': return None
        if code == 'type_mismatch' and want.startswith('std.Option<') and got.startswith('std.Option<') and want[11:-1] in ints and got[11:-1] in ints:
            k = re.search(r'nums\.read_' + got[11:-1] + r'\(', s[i:end])
            if k: return self.put(i + k.start(), i + k.end(), f'nums.read_{want[11:-1]}(')
        if code == 'type_mismatch' and want.startswith('sorted.Set<') and got.startswith('std.Vec<'): return self.wrap(i, 'sorted.Set.of(', ')')
        if code == 'unhandled_failure':
            a = re.match(r'`([^`]*)` raises `([^`]*)`, which is not handled here', msg)
            if a and 'only catches failures raised with' not in msg:
                fn = a.group(1).split('.')[-1]
                st = next((x for x in steps if x[1] == fn), None)
                e = st[2] if st else end
                rest = s[e:]
                n = re.match(r'\s*\.(\w+)', rest)
                if n and n.group(1) in self.RESULTS or re.match(r' is \.(Ok|Err)\b', rest):
                    if s[max(0, i - 5):i] == '(try ': return self.put(i - 5, e, '((try ' + s[i:e] + ')')
                    return self.put(i, e, '(try ' + s[i:e] + ')')
                line = s[s.rfind('\n', 0, i) + 1:i]
                if re.search(r'let \(\.Ok\(', line) and s[i - 1] in '( ': return self.put(i, i, 'try ')
                if re.search(r'\.(Ok|Err)\([^=]*\) => $', line) and s[e:e + 2] in (',\n', '\n'): return self.put(i, i, 'try ')
        head = s[d[0]:s.find('\n', d[0])] if d else ''
        if code == 'type_mismatch' and not msg:
            if re.search(r'arrived_url\($', s[:i]) and s[end:end + 6] == ' catch': return False
            if re.search(r'let (mut )?\w+: sorted\.Map<[^=\n]*> = $', s[max(0, i - 200):i]) and s[end:end + 1] == '\n' and not s.startswith('sorted.', i): return self.put(i, end, 'sorted.Map.of(' + s[i:end] + ')')
            if re.search(r'let (mut )?\w+: sorted\.Set<[^=\n]*> = $', s[max(0, i - 200):i]) and s[end:end + 1] == '\n' and not s.startswith('sorted.', i): return self.put(i, end, 'sorted.Set.of(' + s[i:end] + ')')
            k = re.search(r'me\.call\("\w+", \[[^\n]*$', s[max(0, i - 200):i])
            if k and re.fullmatch(r'\w+\.clone\(\)', s[i:end]): return self.put(i, end, 'worker.JsValue.from_str(' + s[i:end - 8] + ')')
            if re.fullmatch(r'\w+(\.\w+)*\.replace\(.*\)', s[i:end]) and s[s.rfind('\n', 0, i) + 1:i].isspace(): return self.put(i, i, 'let _ = ')
            if re.search(r'fail retry\($', s[:i]) and s[i:end] == 'e.clone()': return self.put(i, end, 'e.cell()')
            if re.match(r'\w+$', s[i:end]) and s[:i].endswith('CellError.host('): return self.put(i, end, '"$' + s[i:end] + '"')
        if code == 'type_mismatch' and 'this `[]` has no element type here' in msg:
            k = re.search(r'let (mut )?\w+: sorted\.(Map|Set)(<.*>) = $', s[s.rfind('\n', 0, i) + 1:i])
            if k: return self.put(i, end, f'sorted.{k.group(2)}.new{k.group(3)}()')
        if code == 'type_mismatch' and d and "this function's return type is `()`" in msg:
            # Rust's `;` let the last expression's answer go
            a, z, last = s.find('\n', d[0]) + 1, d[1] - 2, None
            for l in re.finditer(r'^    (?=[^\s})\]/])', s[a:z + 1], re.M): last = a + l.end()
            if last and not re.match(r'(let|for|while|if|match|return|fail|loop|assert)\b|\w+(\.\w+)* [-+|]?= |\.', s[last:]): return self.put(last, last, 'let _ = ')
        if code == 'trait_impl' and 'no impl of `std.Default` for' in msg and s.startswith('std.Default.default()', i):
            if re.search(r'for `(\[(\(str, str\)|str|u8|i64|u64)(; \d+)?\])`', msg): return self.put(i, i + 21, '[]')
        if code == 'trait_impl' and 'no impl of `std.Show`' in msg:
            o = i - 2 if s[i - 2:i] == '${' else i if s.startswith('${', i) else -1
            if 'for this type' in msg and o >= 0:
                x = s[o + 2:t.pair[o + 1]]
                if x.startswith(('js.', 'fragment.core.held_connections.', 'fragment.cell.')): return self.put(o + 2, t.pair[o + 1], 'std.json.encode(' + x + ')')
            if 'error.CellError`' in msg:
                k = re.match(r'\$?(\w+)', s[i:]); a = i if s[i] == '$' else i - 1
                if k and s[a] == '$' and s[a + 1] != '{': return self.put(a, a + 1 + len(k.group(1)), '${' + k.group(1) + '.message}')
        if code == 'argument_arity_mismatch' and 'expected 3 arguments, got 1' in msg:
            # Rust's `RawValue::get`: the raw text is the field itself here
            st = next((x for x in steps if x[1] == 'get'), None)
            if st and s[st[0]:st[0] + 6] == '.get()' and '.settling' not in s[i:st[0]]: return self.put(st[0], st[0] + 6, '')
        if code == 'type_argument' and 'takes 1 type argument, but 0' in msg:
            k = re.search(r'let (?:mut )?\w+: (?:Vec|Option)<([^=\n]+)> = (?:match )?\(?(?:try )?$', s[s.rfind('\n', 0, i) + 1:i])
            st = next((x for x in steps if x[1] in ('typed', 'row', 'rows')), None)
            if k and st and s[st[0] + 1 + len(st[1])] == '(': o = st[0] + 1 + len(st[1]); return self.put(o, o, f'<{k.group(1)}>')
            k = re.search(r'let (?:mut )?\w+: ([\w.]+) = (?:match )?\(?(?:try )?$', s[s.rfind('\n', 0, i) + 1:i])
            if k and re.match(r'stripe\.get\(', s[i:]): return self.put(i + 10, i + 10, f'<{k.group(1)}>')
        if code == 'unhandled_failure' and '`fragment.cell.error.CellError` is not handled here' in msg:
            k = re.search(r'fails \{ (?:\w+\.)*(LedgerError|Failed|Stop|Unstarted) \}', head)
            if k:
                ty = k.group(1)
                if s[i - 5:i] == 'fail ' : return self.put(i, end, f'{ty}.from_cell_error({s[i:end]})')
                q = end - 1
                if s[q] == '?' and s[i:end].count('?') == 1:
                    whole = re.match(r'\n', s[end:]) and re.search(r'(= |\n\s*)$', s[:i])
                    new = s[i:q] + ' catch { e => fail ' + ty + '.from_cell_error(e) }'
                    return self.put(i, end, new if whole else '(' + new + ')')
        if code == 'type_mismatch' and re.search(r'with_body\(\.Some\($', s[:i]) and d:
            n = s[i:end].replace('.clone()', '')
            k = re.search(r'\b' + re.escape(n) + r': (str|\[u8\]|std\.Vec<u8>|Vec<u8>)(?=[,)\n ])', s[d[0]:i])
            if k: return self.put(i, end, ('worker.JsValue.from_str(' if k.group(1) == 'str' else 'worker.JsValue.from_bytes(') + n + ')')
        if code == 'moved_read_param':
            k = re.match(r'(?:\w+\.)*\w+(?=\.(map|and_then|filter|map_or)\()', s[i:])
            if k: return self.put(i + k.end(), i + k.end(), '.clone()')
        if code == 'invalid_operator':
            k = re.match(r'(\w+(?:\.\w+)*) (\+=|\|=) ', s[i:])
            if k and ('found `str`' in msg or 'found `bool`' in msg):
                a = i + k.end(); e = s.find('\n', a)
                if '\n' in s[a:t.chain(a)[0]]: e = t.chain(a)[0]
                x = s[a:e].rstrip(',')
                if x.count('(') != x.count(')'): return False
                e = a + len(x)
                return self.put(i, e, f'{k.group(1)}.push({x})' if k.group(2) == '+=' else f'{k.group(1)} = {x} || {k.group(1)}')
            if s[i] == '(' and re.match(r' is \(', s[t.pair[i] + 1:]):
                z = t.pair[i]; o = z + 5; oz = t.pair[o]
                def parts(a, b):
                    out, k, last = [], a, a
                    while k < b:
                        if s[k] in OPEN and not t.quoted[k]: k = t.pair[k]
                        elif s[k] == ',' and not t.quoted[k]: out.append(s[last:k].strip()); last = k + 1
                        k += 1
                    return out + [s[last:b].strip()]
                xs, ps = parts(i + 1, z), parts(o + 1, oz)
                if len(xs) != len(ps): return False
                out = []
                for x, q in zip(xs, ps):
                    if q == '_': return False
                    out.append(x if q == 'true' else '!' + x if q == 'false' else f'{x} == {q}' if q[0] == '"' else f'({x} is {q})' if ' | ' in q else f'{x} is {q}')
                return self.put(i, oz + 1, ' && '.join(out))
        if code == 'second_class_closure' and 'declares `fails' in msg:
            k = re.match(r'(\w+)\)(\?(?!\?)|\.try_gathered\(\)\??)', s[i:])
            if k: return self.put(i, i + k.end(), '{ x => ' + k.group(1) + '(x)? })')
        if code == 'trait_impl' and 'no impl of the required trait for' in msg:
            k = re.match(r'for \([\w, ]*\) in ([^\n]*?) \{\n', s[i:])
            if k and not k.group(1).endswith(('.pairs()', ')')): return self.put(i + k.end(1), i + k.end(1), '.pairs()')
        if code in ('unsupported_pattern', 'unknown_field'):
            k = re.search(r'\b((?:fragment\.[\w.]*\.)?[A-Z]\w*)\(((?:\w+)(?:, \w+)*)\)(?=[^\n]* = |, \w+, \w+\)|\) =>)', s[i:s.find('\n', i)])
            if k and ('is no variant of the matched type' in msg or s.startswith('let ', i)):
                ns = [x.strip() for x in k.group(2).split(',')]
                f = ', '.join(f'v{j}: {n}' for j, n in enumerate(ns) if n != '_')
                return self.put(i + k.start(), i + k.end(), k.group(1) + ' { ' + f + (', ..' if '_' in ns else '') + ' }')
        if code == 'unknown_field' and 'no variant `from` on worker.SqlStorageValue' in msg:
            k = re.match(r'(worker\.SqlStorageValue)?\.from\(', s[i:])
            if k:
                o = i + k.end() - 1; x = s[o + 1:t.pair[o]]
                return self.put(i, t.pair[o] + 1, (x if re.fullmatch(r'[\w.]+|"[^"]*"|[\w.]+\([^()]*\)', x) else '(' + x + ')') + '.bound()')
        if code == 'dot_call' and re.search(r'the leading-dot call \.(Ok|Err) has no expected type', msg) and re.match(r'\.(Ok|Err)\(', s[i:]): return self.put(i, i, 'Result')
        if code == 'index_nominal' or 'index_nominal' in msg:
            k = re.match(r'[^\n]*', s[i:end]).group(0)
            if end > i and s[end - 1] == ']':
                o = t.pair[end - 1]; x = s[o + 1:end - 1]
                if re.fullmatch(r'\d', x): return self.put(o, end, '.' + x)
                if re.fullmatch(r'"[^"]*"|[a-z_]\w*', x): return self.put(i, end, f'js.at({s[i:o]}, {x})')
        if code == 'unsupported_type' and '.None has no expected type' in msg and d:
            r = self.sibling(i, d)
            if r: return self.put(i, i + 5, r + '.None')
        if code == 'dot_call':
            k = re.search(r'no method `\.(\w+)` on `(.*?)`', msg)
            if k:
                n, on = k.groups(); st = next((x for x in steps if x[1] == n), None)
                if st:
                    dot, _, e = st; rcv = s[i:dot].rstrip(); o = dot + 1 + len(n); inner = s[o + 1:t.pair.get(o, e)]
                    if n == 'as_millis': return self.put(dot, t.pair[o] + 1, '.ns / 1_000_000')if False else self.put(i, t.pair[o] + 1, f'({rcv}.ns / 1_000_000)')
                    if n == 'div_euclid' and re.fullmatch(r'[\d_]+', inner): return self.put(i, t.pair[o] + 1, f'std.num.div_floor({rcv}, {inner})') if False else False
                    if n == 'message' and on.endswith('error.CellError') and inner == '': return self.put(dot, t.pair[o] + 1, '.message')
                    if n == 'parse' and on == 'str':
                        ty = re.match(r'<(\w+)>\(\)', s[o:])
                        z = o + (len(ty.group(0)) if ty else 2)
                        ty = ty.group(1) if ty else 'i64'
                        if ty not in ints: return False
                        c = re.match(r' catch \{ _ => (fail .*?|base\.broken\(.*?\)) \}(?=\)|\n|,| \})', s[z:s.find('\n', z) + 1])
                        if c: return self.put(i, z + c.end(), f'(nums.read_{ty}({rcv}) ?? {c.group(1)})')
                        c = re.match(r'\.map_err\(\{ _ => (.*) \}\)', s[z:s.find('\n', z)])
                        if s[i - 5:i] == '(try ' and s.startswith(').ok()', z): return self.put(i - 5, z + 6, f'nums.read_{ty}({rcv})')
                        return False
                    if n == 'member_role': return False
        return None

    def sibling(self, i, d):
        """The type of the arm beside the `.None` at `i`: `X(…)?` whose
        function says `-> Option<T>`, or `.Some(…)` of a text or a number."""
        t, s = self.t, self.t.s
        o = t.around(i)
        if o < 0: return None
        if re.search(r'else $', s[:o]):  # `if c { X? } else { .None }`
            b = s.rfind('}', 0, o); areas = [(t.pair[b], b)]
        else:
            areas = [(o, t.pair[o])]
            e = re.match(r'\.None \} else \{', s[i:])
            if e: a = i + e.end() - 1; areas = [(a, t.pair[a])]
        for a, b in areas:
            for k in re.finditer(r'(?:=> |\{ |\n\s*)((?:[\w]+\.)*\w+)(?=\()', s[a:b]):
                x = a + k.start(1); e, _ = t.chain(x)
                n = k.group(1)
                if s[x:e].endswith('?') and t.pair.get(x + len(n)) == e - 2:
                    r = returns().get(n) or returns().get(n.split('.')[-1] if n.startswith('me.') else '')
                    if r and r.startswith('Option<'): return r
        return None

    def vec(self, i):
        end, steps = self.t.chain(i)
        x = self.t.s[i:end]
        if steps and steps[-1][1] == 'clone': return self.put(steps[-1][0], end, '.to_vec()')
        if x.startswith('('): return False
        return self.wrap(i, '', '.to_vec()')

    def no_try(self, i):
        s = self.t.s
        k = s.rfind('(try ', 0, i + 5)
        if k < 0 or i - k > 5: return False
        end = self.t.pair[k]
        if s.startswith(').is_ok()', end) or s.startswith(').is_err()', end) or s.startswith(').ok()', end): return False
        return self.put(k, end + 1, s[k + 5:end])

    def method(self, msg, i, d):
        t, s = self.t, self.t.s
        m = re.search(r'no method `\.(\w+)` on `(.*?)`', msg)
        if not m: return False
        n, on = m.groups()
        end, steps = t.chain(i)
        st = next((x for x in steps if x[1] == n), None)
        if not st: return False
        dot, _, e = st
        rcv, args = s[i:dot].rstrip(), s[dot + 1 + len(n):e]
        inner = args[1:args.rfind(')')] if args.startswith('(') else ''
        tail = args[args.rfind(')') + 1:] if args.startswith('(') else ''
        if n in ('to_u64', 'to_i64', 'to_u32', 'to_i32', 'to_u8', 'to_f64') and on == n[3:]: return self.put(dot, e, tail)
        if n == 'parse' and args.endswith('()') or n == 'parse' and '()' in args:
            ty = re.match(r'<([\w.]+)>\(\)', args)
            if ty: ty = ty.group(1)
            else:
                l = re.match(r'\s*let (?:mut )?\w+: ([\w.]+) = ', s[s.rfind('\n', 0, i) + 1:i]); ty = l.group(1) if l else ''
            k = args.index('()') + 2
            if ty in ('u8', 'u16', 'u32', 'u64'): return self.put(i, e, f'ints.{ty}_radix({rcv}, 10){args[k:]}')
            if ty in ('std.sys.IpAddr', 'std.sys.Ipv4Addr', 'std.sys.SocketAddr'): return self.put(i, e, f'{ty}.parse({rcv}){args[k:]}')
        if n == 'local_addr':
            r = re.match(r'\w*\(?\)?.*?\.port\(\)', s[dot + 1:dot + 90].split('\n')[0])
            if r and s[:i].endswith('base.sure((try '): return False
        if n == 'values_view': return self.put(dot, e, '.values()' + tail)
        if n in ('trim_end_matches', 'trim_start_matches') and args.startswith('("'): return self.put(i, e, f'base.{n[:-8]}({rcv}, {inner}){tail}')
        if n == 'chain' and (on.startswith('std.Vec<') or on.startswith('[')): return self.put(i, e, f'seq.joined({rcv}, {inner}){tail}')
        if n == 'div_ceil': return self.put(i, e, f'nums.div_ceil({rcv}, {inner}){tail}')
        if n in ('is_absolute', 'file_name') and on == 'str' and args.startswith('()'): return self.put(i, e, f'paths.{n}({rcv}){tail}')
        if n == 'uri' and on == 'http.Call': return self.put(dot, e, '.request')
        if n == 'method' and on == 'http.Call': return self.put(dot, e, '.request.method')
        if n == 'headers' and on == 'http.Call': return self.put(dot, e, '.request.headers')
        if n == 'try_into' and on == '[u8]': return False
        if not on.startswith(('[', 'std.Vec<')) and rcv in ('base', 'files', 'net', 'child', 'http', 'clock', 'task', 'proc', 'chan', 'paths', 'log', 'seq') and d: return self.shadowed(d, rcv)
        if n == 'flatten' and on.startswith('std.Option<std.Option<'): return self.put(i, e, f'base.flat({rcv})')
        if n == 'flatten' and on.startswith('std.Option<std.Vec<'): return self.put(i, e, f'({rcv} ?? [])')
        if n == 'concat' and on.startswith('['): return self.put(i, e, f'base.concat({rcv})') if 'str' in on else False
        if n == 'is_zero': return self.put(i, e, f'({rcv} == 0)')
        if on == 'str' and n == 'as_encoded_bytes': return self.put(i, e, f'std.bytes.of_str({rcv}){tail}')
        if n in ('append_cloned', 'push', 'append') and re.fullmatch(r'\[(.*); \d+\]', on) and d and re.fullmatch(r'\w+', rcv):
            k = re.search(r'let ' + rcv + r' = \[', s[d[0]:i])
            if k: return self.put(d[0] + k.start() + 4 + len(rcv), d[0] + k.start() + 4 + len(rcv), ': Vec<' + re.fullmatch(r'\[(.*); \d+\]', on).group(1) + '>')
        if on.startswith('['):
            f = {'map': 'map', 'filter': 'keep', 'find': 'find', 'filter_map': 'filter_map'}.get(n)
            if f: return self.put(i, e, f'seq.{f}({rcv}, {inner}){tail}')
            if n in ('any', 'all', 'fold', 'contains', 'retain', 'find_index'): return self.put(dot, dot, '.to_vec()')
        if on in ('std.Range', 'std.InclusiveRange') and n in ('map', 'filter', 'filter_map', 'any', 'all', 'find', 'fold'):
            r = rcv[1:-1] if rcv.startswith('(') and rcv.endswith(')') else rcv
            return self.put(i, dot, f'[n for n in {r}]')
        if on.startswith('sorted.Map<') and n in ('map', 'filter', 'find', 'any', 'all', 'filter_map', 'fold', 'for_each'): return self.put(dot, dot, '.pairs()')
        if on.startswith('sorted.Set<') and n in ('map', 'filter', 'find', 'any', 'all', 'filter_map', 'fold', 'for_each'): return self.put(dot, dot, '.list()')
        return False

    def needs(self, d):
        s = self.t.s
        nl = s.find('\n', d[0])
        head = s[d[0]:nl]
        if head.startswith('test '):
            if 'provide { worker.Host }' in s[nl:nl + 60]: return False
            body, out, k = s[nl + 1:d[1] - 2], [], nl + 1
            for l in body.split('\n'):
                out.append(l if not l or self.t.quoted[k] and not l.lstrip().startswith('//') else '    ' + l)
                k += len(l) + 1
            return self.put(nl + 1, d[1] - 1, '    provide { worker.Host } {\n' + '\n'.join(out) + '\n    }\n')
        if 'needs {' in head or head.startswith('    fn'): return False # a trait's method may need nothing
        m = re.search(r'( fails \{[^{}]*\})?( \{| \{ .*\})?$', head)
        at = d[0] + m.start()
        if m.group(0).strip() == '': return self.put(nl, nl, ' needs { worker.Host }')
        k = re.search(r' fails \{', head)
        if k: at = d[0] + k.start()
        elif not head.endswith(' {'):
            k = head.find(' { ', head.rfind(')'))
            if k < 0: return False
            at = d[0] + k
        return self.put(at, at, ' needs { worker.Host }')

    def shadowed(self, d, name='fragment'):
        """A local `fragment` hides the packages' own names: it is `frag`
        (and `files`, over the namespace, `the_files`)."""
        t, s, did = self.t, self.t.s, False
        new, L = 'frag' if name == 'fragment' else 'the_' + name, len(name)
        own = {'fragment': r'\.(cell|core|proto|nip98|templates|formats)\b', 'files': r'\.(read|write|open|create|remove|metadata|symlink|exists|is_|rename|copy|hard|set_|how|text|Open|File|chown|lchown|canon|Meta)', 'base': r'\.(must|sure|broken|oops|quoted|refusal|split_once|rsplit_once|part|fmt|trim|words|either|flat|concat|edit|Oops|last_part|first_chars|\w*_char)\b', 'net': r'\.(listen|connect|resolve|pair|Stream|Listener|cancelled|is_cancelled)'}.get(name, r'\.[a-z_]+\(|\.[A-Z]')
        for k in list(words_of(t, d[0], d[1], name)):
            rest = s[k + L:]
            if re.match(own, rest): continue
            if t.shorthand(k): self.put(k, k + L, f'{name}: {new}'); did = True; continue
            o = t.around(k)
            label = rest.startswith(': ') and o >= 0 and s[o] == '{' and re.search(r'[A-Z]\w*(<[^{}]*>)? $', s[max(0, o - 80):o])
            if label: continue
            self.put(k, k + L, new); did = True
        return did


def refusals(out):
    for m in re.finditer(r'^\[\w+\] (?:rejected|unsupported) (\w+)(?:: (.*?))? \((?:in )?([^()]*(?:\([^()]*\)[^()]*)*)\) at (cell/[\w./-]+):(\d+):(\d+)', out, re.M):
        yield m.group(1), m.group(2) or '', m.group(3), m.group(4), int(m.group(5)), int(m.group(6))


def check():
    env = dict(os.environ, PATH=os.path.expanduser('~/.local/share/fragment-blood/bin:~/.blood/bin:').replace(':~', ':' + os.path.expanduser('~')) + os.environ['PATH'])
    r = subprocess.run(['blood', 'check', 'cell', '--all-errors'], cwd=ROOT, env=env, capture_output=True, text=True)
    return r.stdout + r.stderr


def main():
    a = sys.argv[1:]
    rounds = int(a.pop(0)) if a and a[0].isdigit() else 40
    tried, before = {}, {}
    for n in range(rounds):
        out = check()
        if '[load]' in out:
            # what a round broke goes back, and is not tried again
            bad = sorted({p for p in re.findall(r'^\[load\] rejected \w+: .* at (cell/[\w./-]+):\d+', out, re.M) if p in before})
            print(out[:600])
            if not bad: sys.exit('auto: the package does not load')
            for p in bad: open(os.path.join(ROOT, p), 'w').write(before.pop(p)); print('put back:', p)
            for k in tried:
                if k[0] in bad: tried[k] = 2
            continue
        before = {}
        files, count, did = {}, 0, 0
        for code, msg, name, path, line, col in refusals(out):
            count += 1
            if a and path not in a: continue
            files.setdefault(path, []).append((code, msg, name, line, col))
        for path, all_ in files.items():
            p = os.path.join(ROOT, path)
            m = Mend(path, open(p).read())
            for code, msg, name, line, col in all_:
                src = m.t.s[m.lines[line - 1]:].split('\n', 1)[0].strip()[:24]
                key = (path, name, code, msg[:80], src)
                if tried.get(key, 0) >= 4: continue
                was = len(m.edits)
                try: ok = m.mend(code, msg, m.at(line, col), name)
                except (IndexError, KeyError, AttributeError): ok = False; del m.edits[was:]
                if ok: tried[key] = tried.get(key, 0) + 1
            # one after another: a later edit that touches an earlier one waits a round
            s, last, kept = m.t.s, len(m.t.s) + 1, []
            for x, y, new in sorted(set(m.edits), key=lambda e: (-e[0], -e[1])):
                if y > last or (y == last and x == y and kept): continue
                s = s[:x] + new + s[y:]; last = x; kept.append(x)
            if kept: did += len(kept); before[path] = m.t.s; open(p, 'w').write(s)
        said = re.search(r'(\d+) definition\(s\) refused', out)
        print(f'round {n + 1}: {said.group(1) if said else 0} refused, {did} mended', flush=True)
        if not did: break


if __name__ == "__main__": main()
