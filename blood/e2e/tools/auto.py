#!/usr/bin/env python3
"""Mends what the checker says plainly enough to mend by script (bridge's
tools/auto.py, with e2e's own words):

    python3 blood/e2e/tools/auto.py [ROUNDS] [FILE…]     from the checkout's root

Each round runs `blood check e2e --all-errors`, edits at the places the
refusals name (one a definition), and starts over, until a round finds
nothing it knows. It only makes edits that keep the meaning: `.clone()`, `mut`
and `move` marks, `needs { e2e.All }`, a test's `provide`, `js.text(…)`
round a text compared with JSON, the `?` of a function that fails here alone,
and the like. FILEs (as `e2e/lanes/x.blood`) limit it to those: give it your
own slice's.
"""
import os, re, subprocess, sys
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
from text import Text, back, definition, words_of

ROOT = os.path.abspath(os.path.join(os.path.dirname(__file__), '..', '..'))

def head_of(s, d):
    return s[d[0]:s.find('\n', d[0])]


# e2e's own functions that fail as `base.Oops`: never the one another error comes from
OWN = set()
for a, _, fs in os.walk(os.path.join(ROOT, 'e2e')):
    for f in fs:
        if f.endswith('.blood'): OWN |= set(re.findall(r'^(?:pub |priv |@inline )*fn (?:\w+\.)?(\w+)[<(].* fails \{ base\.Oops \}', open(os.path.join(a, f)).read(), re.M))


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
        if code == 'trait_impl' and 'std.Show` for this type' in msg:
            def value(x):
                x = x.strip()
                while x.startswith('(') and x.endswith(')') and not x.startswith('(try '): x = x[1:-1]
                return bool(re.match(r'js\.(at|nth|obj|list|put|of|text)\(', x) or re.search(r'\.eval(_in_frame)?\(.*\)\??$', x, re.S) or x.endswith(('?? std.json.Value.Null', '.body', '.body.clone()')))
            k = re.match(r'\$?([a-z_]\w*)', s[i:])
            if s[i - 2:i] == '${':
                x = s[i:t.pair[i - 1]]
                if value(x): return self.put(i, t.pair[i - 1], 'std.json.encode(' + x + ')')
            elif k and d and (s[i] == '$' or s[i - 1] == '$'):
                l = list(re.finditer(r'let ' + k.group(1) + r'(: [^=]*)? = (.*)', s[d[0]:i]))
                a = i if s[i] == '$' else i - 1
                if l and (value(l[-1].group(2)) or 'std.json.Value' in (l[-1].group(1) or '')) or re.search(r'\b' + k.group(1) + r': std\.json\.Value', head_of(s, d)): return self.put(a, a + 1 + len(k.group(1)), '${std.json.encode(' + k.group(1) + ')}')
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
        if code == 'dot_call' and self.method(msg, i, d): return True
        if code == 'unknown_field':
            m = re.search(r'no `(\d)` field on \S+: it has `v0`', msg)
            if m:
                k = re.search(r'\.' + m.group(1) + r'\b', s[i:i + 200])
                if k: return self.put(i + k.start() + 1, i + k.start() + 1, 'v')
            if 'no `e2e` field on this type' in msg and d: return self.shadowed(d)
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
        r = self.e2e(code, msg, i, d)
        if r: return r
        return False

    def e2e(self, code, msg, i, d):
        """What the lanes get wrong most."""
        if msg.startswith('index_nominal'):
            t, s = self.t, self.t.s
            # `v[k]` of a JSON value: the innermost bracket from here on
            m = re.compile(r'[\w)\]]\[').search(s, i)
            if not m or '\n' in s[i:m.start()]: return False
            o = m.end() - 1; c = t.pair.get(o); b = back(t, o); k = s[o + 1:c]
            if c is None or b < i - 40: return False
            nth = re.fullmatch(r'\d+|[ijn]|\w+\.to_u64\(\).*|.* [-+] \d+', k)
            return self.put(b, c + 1, f'js.nth({s[b:o]}, {k})' if nth else f'js.at({s[b:o]}, {k})')
        t, s = self.t, self.t.s
        end, steps = t.chain(i)
        x = s[i:end]
        head = s[d[0]:s.find('\n', d[0])] if d else ''
        if 'the leading-dot call .Some has no expected type' in msg and s.startswith('.Some(', i): return self.put(i, i, 'Option')
        if code == 'type_mismatch' and not msg:
            # it says no words: what stands there is not what its place takes
            m = re.match(r' (==|!=) (true|false|"|-?\d)', s[end:])
            if m and re.fullmatch(r'\w+', x):
                b = end + 4; e = t.starts.get(b, -2) + 1 if m[2] == '"' else b + len(re.match(r'-?[\w.]+', s[b:])[0])
                if e <= b: return False
                r = s[b:e]
                return self.put(b, e, f'js.yes({r})' if m[2] in ('true', 'false') else f'js.text({r})' if m[2] == '"' else f'js.of({r}i64)' if r.lstrip('-').isdigit() else r)
            if s[:i].endswith('base.quoted('):
                timed = re.search(r'(bound|took|within|waited|elapsed)$', x)
                return self.put(i - 12, i, 'e2e.took(' if timed else 'e2e.debug(')
            if s[:i].endswith('seq.zip('): return self.put(i - 8, i, 'e2e.both(')
            if s[:i].endswith('base.flat('):
                c = t.pair[i - 1]; return self.put(i - 10, c + 1, f'({s[i:c]} ?? [])')
            if re.search(r'files\.write_text\([^\n]*, $', s[:i]): k = s.rfind('files.write_text(', 0, i); return self.put(k, k + 16, 'files.write')
            if re.search(r'base\.either\([^\n]*\.as_str\(\), $', s[:i]) and x.endswith(')'): return self.put(end, end, '.as_str()')
            if s[:i].endswith('std.text.join('): return self.put(end, end, '.to_vec()')
            m = re.search(r'(\w+) (==|!=) $', s[:i])
            if m and re.fullmatch(r'true|false|"[^"\n]*"|-?\d+', x): return self.put(i, end, f'js.yes({x})' if x in ('true', 'false') else f'js.text({x})' if x[0] == '"' else f'js.of({x}i64)')
            if x.endswith('.clone()') and re.search(r'(\w+: |\.Some\()$', s[:i]): return self.put(end - 8, end, '.to_vec()')
            if s[:i].endswith('.Some(') and re.fullmatch(r'\w+', x) and s[end] == ')': return self.put(end, end, '.to_vec()')
            return False
        if re.match(r'no impl of `std\.Show` for (this type|`(view )?std\.json\.Value`)', msg):
            n = re.match(r'\w+', s[i:])
            if s[i - 1:i] == '$' and n: return self.put(i - 1, i + len(n[0]), '${e2e.said(' + n[0] + ')}')
            if s[i:i + 1] == '$' and re.match(r'\$\w', s[i:]): n = re.match(r'\$(\w+)', s[i:]); return self.put(i, i + len(n[0]), '${e2e.said(' + n[1] + ')}')
            if s[i:i + 2] == '${' and t.pair.get(i + 1): i += 2
            if s[i - 2:i] == '${' and t.pair.get(i - 1): c = t.pair[i - 1]; return self.put(i, c, f'e2e.said({s[i:c]})') if not s.startswith('e2e.', i) else False
            return False
        if 'has no expected type here to name its enum: write the full name, as Enum.None' in msg and s.startswith('.None', i): return self.put(i, i, 'Option')
        if re.match(r'expected `str`, found `(?!u\d+`|std\.json)', msg) and s[:i].endswith('base.quoted('): return self.put(i - 12, i, 'e2e.debug(')
        if 'expected `str`, found `std.Vec<u8>`' in msg and re.search(r'files\.write_text\([^\n]*, $', s[:i]): k = s.rfind('files.write_text(', 0, i); return self.put(k, k + 16, 'files.write')
        if re.match(r'expected `str`, found `u\d+`', msg) and s[:i].endswith('base.quoted('):
            c = t.pair.get(i - 1, -1)
            timed = re.search(r'(bound|took|within|wait|waited|elapsed|hold|limit|answered|timeout|after|since\(\w+\))\)?$', s[i:c]) if c > 0 else None
            if timed and '`u64`' in msg: return self.put(i - 12, i, 'e2e.took(')
            if c > 0 and s[i - 14:i - 12] == '${' and s[c + 1:c + 2] == '}': return self.put(i - 12, c + 1, s[i:c])
        if 'no impl of `std.Default` for this type' in msg and s.startswith('std.Default.default()', i) and not s[:i].endswith(': '): return self.put(i, i + 21, 'std.json.Value.Null')
        if 'names a failure the body cannot raise' in msg:
            m = re.compile(r' catch \{ (\w+) => fail (?:base\.within\(\1, (.*?)\)|base\.oops\("\$\1"\)) \}').match(s, end)
            if m and re.fullmatch(r'\w+(\.\w+)+', x) and m[2]: return self.put(end, m.end(), f' ?? fail base.oops({m[2]})')
            if m and re.fullmatch(r'\w+', x) and s[:i].endswith(' = '):
                ind = re.search(r'\n( *)[^\n]*$', s[:i])[1]
                bad = f'fail base.within(e, {m[2]})' if m[2] else 'fail base.oops("$e")'
                return self.put(i, m.end(), f'match move {x} {{\n{ind}    .Ok(x) => x,\n{ind}    .Err(e) => {bad},\n{ind}}}')
        if 'returns the empty or error variant early' in msg and self.path.endswith('_tests.blood') and head.startswith('test '):
            e = i
            while e < len(s) and not (s[e] == '?' and not t.quoted[e] and s[e + 1:e + 2] != '?' and s[e - 1] != '?'):
                if s[e] == '\n': return False
                e = t.pair[e] + 1 if s[e] in '([{' and t.pair.get(e, -1) > e else e + 1
            return self.put(i, e + 1, f'base.must({s[i:e]}, "there is one")')
        if 'expected `str`, found `std.json.Value`' in msg and s[:i].endswith('js.text('):
            # it was JSON already: the text beside it is what to wrap
            c = t.pair.get(i - 1, -1)
            m = re.match(r' (==|!=) ', s[c + 1:]) if c > 0 else None
            if not m: return False
            b = c + 1 + len(m[0]); e = t.chain(b)[0] if s[b] != '"' else t.starts.get(b, -2) + 1
            if e <= b or s[b:].startswith(('js.', '.Some', 'true', 'false')): return False
            self.put(i - 8, c + 1, s[i:c]); return self.put(b, e, f'js.text({s[b:e]})')
        if 'expected `std.json.Value`, found `bool`' in msg:
            e = t.pair.get(i, end) + 1 if s[i] == '(' else end
            if s[e:e + 1] == '?': e += 1
            m = re.match(r' (==|!=) (true|false)\b', s[e:])
            if m: return self.put(e, e + len(m[0]), f' {m[1]} js.yes({m[2]})')
            m = re.match(r' (==|!=) (\([^()\n]*\))', s[e:])
            if m: return self.put(e, e + len(m[0]), f' {m[1]} js.yes{m[2]}')
        m = re.match(r'expected `std\.json\.Value`, found `str`', msg)
        if m:
            m = re.match(r' (==|!=) ', s[end:])
            if m:
                b = end + len(m[0]); e = t.chain(b)[0] if s[b] != '"' else t.starts.get(b, -2) + 1
                if e > b and not s[b:].startswith(('js.', 'std.')): return self.put(b, e, f'js.text({s[b:e]})')
        if re.match(r'no method `\.to_u(64|32)` on `bool`', msg):
            m = re.compile(r'\)?\.to_u(64|32)\(\)').search(s, i)
            if m and m[0][0] == ')':
                o = back(t, m.start() + 1)
                if s[o] == '(': return self.put(o, m.end(), f'(if {s[o + 1:m.start()]} {{ 1u{m[1]} }} else {{ 0 }})')
        if code == 'unhandled_failure' and ' raises ' in msg:
            e = re.search(r'raises `(.*?)`', msg).group(1)
            if s[:i].endswith(('try ', '(try ')): return False
            # the call alone: up to the bracket that closes it
            o = s.find('(', i); c = t.pair.get(o, -1)
            if c < 0: return False
            if e == 'base.Oops': return self.put(c + 1, c + 1, '?')
            if s[:i].endswith(('base.must(', 'e2e.must(')): return self.put(i - 5, c + 1, 'sure((try ' + s[i:c + 1] + ')')
            if re.match(r'\s*\.(ok|is_ok|is_err|map_err|err)\(', s[c + 1:]) or re.match(r' is \.(Ok|Err)', s[c + 1:]): return self.put(i, c + 1, '(try ' + s[i:c + 1] + ')')
            if e == 'std.NotFound' and re.match(r'\s*\.(map|and_then|is_some|is_none)\(', s[c + 1:]) or re.match(r' is \.(Some|None)', s[c + 1:]): return self.put(i, c + 1, '(try ' + s[i:c + 1] + ').ok()')
            return False
        if code == 'unhandled_failure' and 'is not handled here' in msg:
            e = re.match(r'`(.*?)`', msg).group(1)
            if e == 'base.Oops':
                if head.startswith('test ') or ' fails {' in head or not d: return False
                nl = d[0] + len(head)
                if not head.endswith(' {'): return False
                return self.put(nl - 2, nl - 2, ' fails { base.Oops }')
            # another's error: in words
            o = s.find('(', i)
            for _ in range(6):
                c = t.pair.get(o, -1)
                if c < 0: return False
                name = re.search(r'(\w+)(<[^()]*>)?$', s[i:o])
                if name and name.group(1) in OWN and s[c + 1:c + 2] == '?':
                    k = re.match(r'\?\s*\.\w+(<[^(]*>)?\(', s[c + 1:])
                    if not k: return False
                    o = c + len(k.group(0)); continue
                if s[c + 1:c + 2] == '?' and s[c + 2:c + 3] != '?':
                    wrap = s[c + 2:c + 3] != '\n' or bool(re.match(r'\n\s*(\.|&&|\|\|)', s[c + 2:]))
                    if head.startswith('test '): return False
                    new = s[i:c + 1] + ' catch { e => fail base.oops("$e") }'
                    return self.put(i, c + 2, '(' + new + ')' if wrap else new)
                k = re.match(r'\s*\.\w+(<[^(]*>)?\(', s[c + 1:])
                if not k: return False
                o = c + len(k.group(0))
            return False
        if code == 'type_mismatch' and 'returns the empty or error variant early' in msg:
            m = re.match(r' catch \{ (\w+) => fail base\.within\(\1, ', s[end:])
            if m:
                o = end + s[end:].index('{'); c = t.pair[o]
                return self.put(end, c + 1, ' ?? fail base.oops(' + s[end + len(m.group(0)):c].rstrip()[:-1].rstrip() + ')')
            return False
        if code == 'type_mismatch' and 'is a call that can fail' in msg:
            # a `?` too many
            for k in range(i, min(len(s), end + 1)):
                if s[k] == '?' and not t.quoted[k] and s[k + 1:k + 2] != '?' and s[k - 1:k] != '?':
                    last = k
            if s[end - 1:end] == '?': return self.put(end - 1, end, '')
            return False
        if code == 'type_mismatch' and "(omitting `-> T` defaults to `()`)" in msg and d and ' -> ' not in head:
            # the last thing said is a value nobody asked for
            k = d[1] - 2
            while s[k] in ' \n': k -= 1
            for q in range(s.rfind('\n', 0, k) + 1, d[0], -1):
                if s[q - 1] == '\n' and re.match(r'    [a-z(]', s[q:]) and not t.quoted[q + 4]:
                    if not re.match(r'(let|if|match|for|while|return|fail|defer|loop|scope)\b', s[q + 4:]) and not re.match(r'[\w.]+ (=|\+=) ', s[q + 4:]): return self.put(q + 4, q + 4, 'let _ = ')
                    break
            if x and not re.match(r'(let|if|match|for|while|return|fail|defer|loop|scope)\b', x) and s[s.rfind('\n', 0, i) + 1:i].strip() == '': return self.put(i, i, 'let _ = ')
        if code == 'type_mismatch' and '`??` needs an' in msg or code == 'type_mismatch' and 'operand of `??`' in msg:
            if s.startswith(' ?? ', end) or re.match(r'\)* \?\? ', s[end:]): return self.put(end, end, '.ok()') if '(try ' in x[:12] and not x.endswith('.ok()') else False
        if code == 'type_mismatch' and 'write `(try f())`' in msg: return False
        if code == 'trait_impl' and 'no impl of `std.Default` for' in msg:
            m = re.search(r'std\.Default\.default\(\)', s[i:i + 400])
            if m and 'std.json.Value`' in msg: return self.put(i + m.start(), i + m.end(), 'std.json.Value.Null')
        if code == 'dot_call':
            m = re.search(r'no method `\.(\w+)` on `(.*?)`', msg) or re.match(r'(\w+)()$', msg)
            if not m: return False
            n, on = m.groups()
            st = next((y for y in steps if y[1] == n and s[i:y[0]].strip('(') not in ('paths', 'files', 'seq', 'js', 'base', 'nums', 'e2e')), None)
            if not st: return False
            dot, _, e = st
            rcv = s[i:dot].rstrip(); a = s[dot + 1 + len(n):e]
            inner = a[1:a.rfind(')')] if a.startswith('(') else ''; tail = a[a.rfind(')') + 1:] if a.startswith('(') else ''
            if n == 'join' and on == 'str': return self.put(i, e, f'paths.join({rcv}, {inner}){tail}')
            if n == 'parent' and on == 'str': return self.put(i, e, f'paths.parent({rcv}){tail}')
            if n == 'get_all' and on == 'http.Headers': return self.put(dot, e, '.all_of(' + inner + ')' + tail)
            if n == 'get_view' and on == 'http.Headers': return self.put(dot, e, '.get(' + inner + ')' + tail)
            if n == 'to_be_bytes' and on in ('u16', 'u32', 'u64'): return self.put(i, e, {'u64': f'nums.be64({rcv})', 'u32': f'nums.be32({rcv})', 'u16': f'nums.be32(({rcv}).to_u32())[2..].to_vec()'}[on] + tail)
            if n == 'chars' or n in ('take', 'filter', 'map', 'nth') and rcv.endswith('.chars()'): return False
            if n == 'flatten': return self.put(i, e, f'base.flat({rcv}){tail}')
            if n == 'context': return self.put(i, e, f'({rcv} ?? fail base.oops({inner}))' + tail.replace('?', '', 1)) if tail.startswith('?') else False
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
        if rcv in ('base', 'files', 'net', 'child', 'http', 'clock', 'task', 'proc', 'chan', 'paths', 'seq') and d: return self.shadowed(d, rcv)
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
            if 'provide { e2e.Host }' in s[nl:nl + 60]: return False
            body, out, k = s[nl + 1:d[1] - 2], [], nl + 1
            for l in body.split('\n'):
                out.append(l if not l or self.t.quoted[k] and not l.lstrip().startswith('//') else '    ' + l)
                k += len(l) + 1
            return self.put(nl + 1, d[1] - 1, '    provide { e2e.Host } {\n' + '\n'.join(out) + '\n    }\n')
        if 'needs {' in head or head.startswith('    fn'): return False # a trait's method may need nothing
        m = re.search(r'( fails \{[^{}]*\})?( \{| \{ .*\})?$', head)
        at = d[0] + m.start()
        if m.group(0).strip() == '': return self.put(nl, nl, ' needs { e2e.All }')
        k = re.search(r' fails \{', head)
        if k: at = d[0] + k.start()
        elif not head.endswith(' {'):
            k = head.find(' { ', head.rfind(')'))
            if k < 0: return False
            at = d[0] + k
        return self.put(at, at, ' needs { e2e.All }')

    def shadowed(self, d, name='fragment'):
        """A local `fragment` hides the packages' own names: it is `frag`
        (and `files`, over the namespace, `the_files`)."""
        t, s, did = self.t, self.t.s, False
        new, L = 'frag' if name == 'fragment' else 'the_' + name, len(name)
        own = {'fragment': r'\.(e2e|os|secp|crypto|base|formats|proto|core|fakes|devstack|nip98|templates|identity_door|simplex_door|bridge)\b', 'files': r'\.(read|write|open|create|remove|metadata|symlink|exists|is_|rename|copy|hard|set_|how|text|Open|File|chown|lchown|canon|Meta)', 'base': r'\.(must|sure|broken|oops|quoted|refusal|split_once|rsplit_once|part|fmt|trim|words|either|flat|concat|edit|Oops|last_part|first_chars|\w*_char)\b', 'net': r'\.(listen|connect|resolve|pair|Stream|Listener|cancelled|is_cancelled)', 'child': r'\.(default_action|how|ignored?|output(_of)?|resolve|start|Child|Lines|Pipe|Signals|[A-Z]+)\b'}.get(name, r'\.[a-z_]+\(|\.[A-Z]')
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
    out = re.sub(r'(?m)^(\[\w+\]) unsupported construct: (\w+)', r'\1 rejected unsupported: \2', out)
    for m in re.finditer(r'^\[\w+\] rejected (\w+)(?:: (.*?))? \((?:in )?([^()]*(?:\([^()]*\)[^()]*)*)\) at (e2e/[\w./-]+):(\d+):(\d+)', out, re.M):
        yield m.group(1), m.group(2) or '', m.group(3), m.group(4), int(m.group(5)), int(m.group(6))


def check():
    env = dict(os.environ, PATH=os.path.expanduser('~/.local/share/fragment-blood/bin:~/.blood/bin:').replace(':~', ':' + os.path.expanduser('~')) + os.environ['PATH'])
    r = subprocess.run(['blood', 'check', 'e2e', '--all-errors'], cwd=ROOT, env=env, capture_output=True, text=True)
    return r.stdout + r.stderr


def main():
    a = sys.argv[1:]
    rounds = int(a.pop(0)) if a and a[0].isdigit() else 40
    tried, before = {}, {}
    for n in range(rounds):
        out = check()
        if '[load]' in out:
            # what a round broke goes back, and is not tried again
            bad = [p for p in re.findall(r'^\[load\] rejected \w+: .* at (e2e/[\w./-]+):\d+', out, re.M) if p in before]
            print(out[:600])
            if not bad: sys.exit('auto: the package does not load')
            for p in sorted(set(bad)): open(os.path.join(ROOT, p), 'w').write(before.pop(p)); print('put back:', p)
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
        subprocess.run([sys.executable, os.path.join(ROOT, 'e2e/tools/pass9.py')], stdout=subprocess.DEVNULL) if did and not a else None
        said = re.search(r'(\d+) definition\(s\) refused', out)
        print(f'round {n + 1}: {said.group(1) if said else 0} refused, {did} mended', flush=True)
        if not did: break


main()
