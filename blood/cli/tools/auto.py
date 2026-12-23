#!/usr/bin/env python3
"""Mends what the checker says plainly enough to mend by script.

    python3 blood/cli/tools/auto.py [ROUNDS] [FILE…]     from the checkout's root

Each round runs `blood check cli --all-errors`, edits at the places the
refusals name (one a definition), and starts over, until a round finds
nothing it knows. It only makes edits that keep the meaning: `.clone()`, `mut`
and `move` marks, `needs { fcli.All }`, a test's `provide`, `js.text(…)`
round a text compared with JSON, and the like. FILEs (as `cli/x.blood`)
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
        if self.t.shorthand(i):
            n = self.t.s[i:end]; return self.put(i, end, f'{n}: {before}{n}{after}')
        return self.put(i, end, before + self.t.s[i:end] + after)

    def mend(self, code, msg, i, name):
        t, s = self.t, self.t.s
        d = definition(s, i)
        k = re.match(r'(return|fail|break) ', s[i:])
        if k: i += len(k.group(0))
        if code == 'service_wiring' and 'enclosing definition does not hold' in msg and d: return self.needs(d)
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
        if code == 'dot_call': return self.method(msg, i, d)
        if code == 'unknown_field':
            m = re.search(r'no `(\d)` field on \S+: it has `v0`', msg)
            if m:
                k = re.search(r'\.' + m.group(1) + r'\b', s[i:i + 200])
                if k: return self.put(i + k.start() + 1, i + k.start() + 1, 'v')
            if 'no `bridge` field on this type' in msg and d: return self.shadowed(d)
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
        if rcv in ('base', 'files', 'net', 'child', 'http', 'clock', 'task', 'proc', 'chan', 'paths', 'log', 'seq') and d: return self.shadowed(d, rcv)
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
            if 'provide { fcli.Host }' in s[nl:nl + 60]: return False
            body, out, k = s[nl + 1:d[1] - 2], [], nl + 1
            for l in body.split('\n'):
                out.append(l if not l or self.t.quoted[k] and not l.lstrip().startswith('//') else '    ' + l)
                k += len(l) + 1
            return self.put(nl + 1, d[1] - 1, '    provide { fcli.Host } {\n' + '\n'.join(out) + '\n    }\n')
        if 'needs {' in head or head.startswith('    fn'): return False # a trait's method may need nothing
        m = re.search(r'( fails \{[^{}]*\})?( \{| \{ .*\})?$', head)
        at = d[0] + m.start()
        if m.group(0).strip() == '': return self.put(nl, nl, ' needs { fcli.All }')
        k = re.search(r' fails \{', head)
        if k: at = d[0] + k.start()
        elif not head.endswith(' {'):
            k = head.find(' { ', head.rfind(')'))
            if k < 0: return False
            at = d[0] + k
        return self.put(at, at, ' needs { fcli.All }')

    def shadowed(self, d, name='fragment'):
        """A local `fragment` hides the packages' own names: it is `frag`
        (and `files`, over the namespace, `the_files`)."""
        t, s, did = self.t, self.t.s, False
        new, L = 'frag' if name == 'fragment' else 'the_' + name, len(name)
        own = {'fragment': r'\.(cli|proto|core|nip98|templates|templates_embed|fakes|os|secp|crypto|base|formats)\b', 'files': r'\.(read|write|open|create|remove|metadata|symlink|exists|is_|rename|copy|hard|set_|how|text|Open|File|chown|lchown|canon|Meta)', 'base': r'\.(must|sure|broken|oops|quoted|refusal|split_once|rsplit_once|part|fmt|trim|words|either|flat|concat|edit|Oops|last_part|first_chars|\w*_char)\b', 'net': r'\.(listen|connect|resolve|pair|Stream|Listener|cancelled|is_cancelled)'}.get(name, r'\.[a-z_]+\(|\.[A-Z]')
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
    for m in re.finditer(r'^\[\w+\] rejected (\w+): (.*?) \((?:in )?([^()]*(?:\([^()]*\)[^()]*)*)\) at (cli/[\w./-]+):(\d+):(\d+)', out, re.M):
        yield m.group(1), m.group(2), m.group(3), m.group(4), int(m.group(5)), int(m.group(6))


def check():
    env = dict(os.environ, PATH=os.path.expanduser('~/.local/share/fragment-blood/bin:~/.blood/bin:').replace(':~', ':' + os.path.expanduser('~')) + os.environ['PATH'])
    r = subprocess.run(['blood', 'check', 'cli', '--all-errors'], cwd=ROOT, env=env, capture_output=True, text=True)
    return r.stdout + r.stderr


def main():
    a = sys.argv[1:]
    rounds = int(a.pop(0)) if a and a[0].isdigit() else 40
    tried, before = {}, {}
    for n in range(rounds):
        out = check()
        if '[load]' in out:
            # what a round broke goes back, and is not tried again
            bad = [p for p in re.findall(r'^\[load\] rejected \w+: .* at (cli/[\w./-]+):\d+', out, re.M) if p in before]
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
