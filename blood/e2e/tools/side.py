#!/usr/bin/env python3
"""side.py RUST.rs BLOOD.blood [-f NAME] [-c]: a lane's port beside its Rust, by meaning.

Both are read into words: format strings with their arguments in place, json!
and js.obj alike, `ns.f(a, b)` as `a.f(b)`, closures the port lifted
(`<fn>_<closure>`) beside the closure, what those are given for what they
caught left out, and parts a long lane was split into put back in place. Then
only the words that differ are shown, with the lines of both: statuses, texts,
operators, who asks and what is asked for all count as words."""
import re, sys, difflib
OPEN, CLOSE = '([{', ')]}'
class T:
    __slots__ = ('k', 'v', 'l')
    def __init__(s, k, v, l): s.k, s.v, s.l = k, v, l
    def __repr__(s): return s.v
def unesc(s):
    s = re.sub(r'\\\n\s*', '', s)
    def f(m):
        c = m.group(1)
        if c[0] == 'u': return chr(int(c[2:-1], 16))
        if c[0] == 'x': return chr(int(c[1:], 16))
        return {'n': '\n', 't': '\t', 'r': '\r', '0': '\0'}.get(c, c)
    return re.sub(r'\\(u\{[0-9a-fA-F]+\}|x[0-9a-fA-F]{2}|.)', f, s, flags=re.S)
def lex(s, blood, base=1):
    i, n, out, line = 0, len(s), [], base
    while i < n:
        c = s[i]
        if c == '\n': line += 1; i += 1; continue
        if c.isspace(): i += 1; continue
        if s.startswith('//', i):
            j = s.find('\n', i); i = n if j < 0 else j; continue
        if not blood:
            m = re.match(r'(?:b|c)?r(#*)"', s[i:i+12])
            if m:
                a = i + m.end(); b = s.index('"' + m.group(1), a); out.append(T('s', s[a:b], line)); line += s.count('\n', i, b); i = b + 1 + len(m.group(1)); continue
            m = re.match(r"b?'(\\u\{[^}]*\}|\\.|[^\\'])'", s[i:i+14])
            if m: out.append(T('s', unesc(m.group(1)), line)); i += m.end(); continue
            if c == "'": m = re.match(r"'\w+", s[i:]); i += m.end(); continue
            if c == '"' or s.startswith('b"', i):
                a = i + (1 if c == '"' else 2); j = a
                while s[j] != '"': j += 2 if s[j] == '\\' else 1
                out.append(T('s', unesc(s[a:j]), line)); line += s.count('\n', i, j); i = j + 1; continue
        else:
            m = re.match(r"b?'(\\u\{[^}]*\}|\\.|[^\\'])'", s[i:i+14])
            if m: out.append(T('s', unesc(m.group(1)), line)); i += m.end(); continue
            m = re.match(r'(?:b|c)?r(#*)"', s[i:i+12])
            if m:
                a = i + m.end(); b = s.index('"' + m.group(1), a); out.append(T('s', s[a:b], line)); line += s.count('\n', i, b); i = b + 1 + len(m.group(1)); continue
            m3 = s.startswith('"""', i)
            if m3 or c == '"' or s.startswith('b"', i):
                j = i + (3 if m3 else 1 if c == '"' else 2); end = '"""' if m3 else '"'; at = line; lit = ''; parts = []
                while not s.startswith(end, j):
                    if s[j] == '\\': k = re.match(r'\\(u\{[^}]*\}|\n\s*|.)', s[j:], re.S).end(); lit += s[j:j+k]; j += k
                    elif s.startswith('$$', j): lit += '$'; j += 2
                    elif s.startswith('${', j):
                        d, k, q = 0, j + 1, None
                        k = brace(s, j + 1); parts.append(T('s', unesc(lit), at)); lit = ''
                        parts.append(T('g', lex(s[j+2:k], True, line + s.count('\n', i, j)), at)); j = k + 1
                    elif re.match(r'\$[A-Za-z_]', s[j:j+2]):
                        m = re.match(r'\$(\w+)', s[j:]); parts.append(T('s', unesc(lit), at)); lit = ''; parts.append(T('g', [T('w', m.group(1), at)], at)); j += m.end()
                    else: lit += s[j]; j += 1
                if parts: parts.append(T('s', unesc(lit), at)); out.append(T('f', parts, at))
                else: out.append(T('s', unesc(lit), at))
                line += s.count('\n', i, j); i = j + len(end); continue
        m = re.match(r'\d[\d_]*(?:\.\d+)?(?:[a-z]\w*)?', s[i:])
        if m:
            v = re.sub(r'_|(?<=\d)(u8|u16|u32|u64|usize|i64|i32|f64|isize)$', '', m.group(0)); v = re.sub(r'_|(u8|u16|u32|u64|usize|i64|i32|f64)$', '', v); out.append(T('n', v, line)); i += m.end(); continue
        m = re.match(r'\w+', s[i:])
        if m: out.append(T('w', m.group(0), line)); i += m.end(); continue
        for op in ('..=', '=>', '->', '==', '!=', '<=', '>=', '&&', '||', '::', '..', '??', '+=', '-=', '&=', '|='):
            if s.startswith(op, i): out.append(T('o', op, line)); i += len(op); break
        else: out.append(T('o', c, line)); i += 1
    return out
def brace(s, i):
    """The end of a `${…}` whose `{` is at i."""
    d = 0
    while True:
        c = s[i]
        if c == '{': d += 1
        elif c == '}':
            d -= 1
            if d == 0: return i
        elif c == '"':
            i += 1
            while s[i] != '"':
                if s[i] == '\\': i += 2
                elif s.startswith('${', i): i = brace(s, i + 1) + 1
                else: i += 1
        elif c == "'" :
            m = re.match(r"'(\\u\{[^}]*\}|\\.|[^\\'])'", s[i:i+14])
            if m: i += m.end() - 1
        i += 1
def tree(ts):
    """Brackets as nested lists: ('(' , [...])."""
    st = [[]]
    for t in ts:
        if t.k == 'o' and t.v in OPEN: st[-1].append(T('b', [t.v, None], t.l)); st.append([])
        elif t.k == 'o' and t.v in CLOSE:
            x = st.pop()
            if not st: st = [[]]; continue
            st[-1][-1].v[1] = x
        elif t.k == 'f': st[-1].append(T('f', [T('g', tree(p.v), p.l) if p.k == 'g' else p for p in t.v], t.l))
        else: st[-1].append(t)
    return st[0]
def split(ts):
    out = [[]]
    for t in ts:
        if t.k == 'o' and t.v == ',': out.append([])
        else: out[-1].append(t)
    if out[-1] == []: out.pop()
    return out
DROP = set('''clone to_string to_owned mut move ref iter iter_mut into_iter collect cloned copied as_ref as_deref as_mut to_vec into_bytes String str Vec vec as
 text_of of js yes list obj text_ base seq std json api Api e2e fragment lanes super crate fakes core fragment_core fragment_fakes nip98 fragment_nip98 fragment_templates templates_ bytes_ of_str needs All fails Oops
 let Some None Ok Err Option Result Value String return Default default Call Reply unwrap_or_default is_some_and is_ok_and catch fail oops anyhow bail with_context context
 try ok to_u64 to_i64 to_u32 to_u16 to_f64 u64 i64 u32 u16 usize f64 bool as_bytes with_capacity into from format encode quoted debug said wrapping Null Array Object serde_json std Duration
 map and_then unwrap then find_map filter_map if else match is as_str unwrap_or for in std time thread at nth must sure broke hold drop unit i32 u8 matches kept_ look process'''.split())
SYN = {'is_str': 'as_str is_some', 'Kind': 'ProviderKind', 'items': 'array', 'numbered': 'enumerate', 'reversed': 'rev', 'rev': 'rev', 'trim_start_matches': 'trim_start', 'trim_end_matches': 'trim_end', 'push_str': 'push', 'keep': 'filter', 'ok_or_else': '', 'STANDARD': '', 'keys_view': 'keys', 'now': '', 'flatten': '', 'to_string_lossy': '', 'entry': '', 'as_slice': '', 'the_files': 'files', 'now_ns': 'wall', 'expect': '', 'ZERO': '0', 'os': '', 'clock': '', 'as_secs_f64': 'seconds_f64', 'is_u64': 'as_u64 is_some', 'is_i64': 'as_i64 is_some', 'is_string': 'as_str is_some', 'is_array': 'array is_some', 'is_object': 'object is_some', 'is_number': 'as_f64 is_some', 'position': 'find_index', 'has': 'contains', 'count': 'len', 'skip': 'after', 'ascii_lower_str': 'lower', 'to_ascii_lowercase': 'lower', 'query_pairs': 'of_url', 'into_owned': '', 'new': '', 'to_str': '', 'as_micros': 'micros', 'as_secs': 'seconds', 'new_': '', 'get_all': 'all_of', 'self': 'me', 'null': '', 'pair': '', 'dbg': '', 'SystemTime': 'wall', 'duration_since': '', 'UNIX_EPOCH': '', 'from_secs': 'secs', 'from_millis': 'ms', 'elapsed': 'since', 'next': 'first', 'last_mut': 'last', 'to_lowercase': 'lower', 'reqwest': '', 'Url': 'url', 'parse': 'parse', 'is_none': 'is_none', 'BTreeSet': 'Set', 'HashSet': 'Set', 'BTreeMap': 'Map', 'HashMap': 'Map', 'as_object': 'object', 'as_array': 'array', 'as_millis': 'millis', 'sort': 'sort', 'Instant': '', 'to_vec_pretty': 'pretty', 'fs': 'files', 'read_to_string': 'read_to_string', 'any': 'any', 'cursor': 'cursor', 'the_base': 'base_', 'the_paths': 'paths'}
FMT = {'format', 'println', 'eprintln', 'print', 'panic', 'anyhow', 'bail', 'write', 'writeln', 'unreachable'}
def fmt(args):
    """[literal, args…] of a format macro: its pieces with the arguments in place."""
    if not args or not args[0] or args[0][0].k != 's': return [t for a in args for t in a]
    lit, rest, out, n, l = args[0][0].v, args[1:], [], 0, args[0][0].l
    named = {}
    pos = []
    for a in rest:
        if len(a) > 2 and a[0].k == 'w' and a[1].k == 'o' and a[1].v == '=': named[a[0].v] = a[2:]
        else: pos.append(a)
    buf = ''; i = 0
    while i < len(lit):
        if lit.startswith('{{', i) or lit.startswith('}}', i): buf += lit[i]; i += 2; continue
        if lit[i] == '{':
            j = lit.index('}', i); name = lit[i+1:j].split(':')[0]; out.append(T('s', buf, l)); buf = ''
            if name == '': out += pos[n] if n < len(pos) else []; n += 1
            elif name.isdigit(): out += pos[int(name)]
            elif name in named: out += named[name]
            else: out.append(T('w', name, l))
            i = j + 1; continue
        buf += lit[i]; i += 1
    out.append(T('s', buf, l))
    return out
def rust(ts):
    """Macros taken apart."""
    out, i, ts = [], 0, path(ts)
    while i < len(ts):
        t = ts[i]
        if t.k == 'w' and i + 2 < len(ts) and ts[i+1].k == 'o' and ts[i+1].v == '!' and ts[i+2].k == 'b':
            args = split(ts[i+2].v[1])
            if t.v in FMT: 
                x = fmt(args); out += rust([y for y in x]); i += 3; continue
            if t.v in ('ensure', 'assert'):
                out += rust(args[0]); out += rust(fmt(args[1:])) if len(args) > 1 else []; i += 3; continue
            if t.v in ('assert_eq', 'assert_ne'):
                out += rust(args[0]) + [T('o', '==', t.l)] + rust(args[1]) + (rust(fmt(args[2:])) if len(args) > 2 else []); i += 3; continue
            out.append(T('b', ['(', rust(ts[i+2].v[1])], t.l)); i += 3; continue
        if t.v in ('is_some_and', 'is_ok_and', 'is_none_or', 'is_err_and') and i + 1 < len(ts) and ts[i+1].k == 'b' and ts[i+1].v[1] and ts[i+1].v[1][0].v == '|':
            q = ts[i+1].v[1]; e = next(j for j in range(1, len(q)) if q[j].v == '|')
            out += rust(q[1:e]) + [T('o', '&&' if t.v != 'is_none_or' else '||', t.l), T('b', ['(', rust(q[e+1:])], t.l)]; i += 2; continue
        if t.v in ('from_utf8_lossy', 'from_utf8', 'read_dir', 'read_to_string', 'read', 'remove_file', 'create_dir_all', 'metadata', 'remove_dir_all') and i + 1 < len(ts) and ts[i+1].k == 'b' and ts[i+1].v[1] and (i == 0 or ts[i-1].v != '.'):
            out += [T('b', ['(', rust(ts[i+1].v[1])], t.l), t]; i += 2; continue
        if t.k == 'o' and t.v == '*' and (i == 0 or ts[i-1].k == 'o'): i += 1; continue
        if t.k == 'o' and t.v == '->':
            while i < len(ts) and ts[i].k != 'b' or ts[i].k == 'b' and ts[i].v[0] == '(': i += 1
            continue
        if t.v == 'Keys' and i + 3 < len(ts) and ts[i+2].v == 'generate': out.append(T('w', 'key', t.l)); i += 3; continue
        if t.k == 'b': out.append(T('b', [t.v[0], rust(t.v[1])], t.l))
        else: out.append(t)
        i += 1
    return out
NS = {'base', 'seq', 'js', 'e2e', 'files', 'paths', 'forms', 'nums', 'base64', 'hex', 'ints'}
STAY = {'sleep', 'key', 'must', 'sure', 'hold', 'broke'}
def path(ts):
    """Drops the namespaces before a name: a::b::C::d and fragment.a.b.C.d alike are C d."""
    out, i = [], 0
    while i < len(ts):
        t = ts[i]
        if t.k == 'w' and t.v in ('let', 'const') and i + 1 < len(ts):
            j = i + 1
            while j < len(ts) and ts[j].v not in ('=', ':', ';', 'let'): j += 1
            if j < len(ts) and ts[j].v == ':':
                k = j
                while k < len(ts) and ts[k].v not in ('=', ';'): k += 1
                if k < len(ts) and ts[k].v == '=': ts = ts[:j] + ts[k:]
        if t.k == 'w' and t.v[:1].islower() and i + 1 < len(ts) and ts[i+1].k == 'o' and ts[i+1].v == '::': i += 2; continue
        if t.k == 'o' and t.v == '::' and i + 1 < len(ts) and ts[i+1].v == '<':
            d = 0; i += 1
            while True:
                d += {'<': 1, '>': -1}.get(ts[i].v, 0) if ts[i].k == 'o' else 0; i += 1
                if d == 0: break
            continue
        if t.k == 'w' and t.v in ('fragment', 'std') and i + 2 < len(ts) and ts[i+1].v == '.' and ts[i+1].k == 'o' and (i == 0 or ts[i-1].v != '.'):
            j = i
            while j + 2 < len(ts) and ts[j].k == 'w' and ts[j].v[:1].islower() and ts[j+1].v == '.' and ts[j+2].k == 'w': j += 2
            if t.v == 'std' and ts[j].v[:1].islower() and j - i == 4: ts = ts[:j-2] + [T('w', 'base', t.l)] + ts[j-1:]; i = j - 2; continue
            i = j; continue
        out.append(t); i += 1
    return out
def blood(ts, lifted):
    """`ns.f(a, b)` as `a f b`; a lifted closure's caught arguments left out."""
    out, i, ts = [], 0, path(ts)
    while i < len(ts):
        t = ts[i]
        if t.v == 'if' and t.k == 'w' and i + 3 < len(ts) and ts[i+1].v == '!' and ts[i+2].k == 'b' and ts[i+3].k == 'b' and ts[i+3].v[1] and ts[i+3].v[1][0].v == 'fail': ts = ts[:i+1] + ts[i+2:]
        if t.k == 'w' and t.v == 'map' and i + 1 < len(ts) and ts[i+1].k == 'b' and len(ts[i+1].v[1]) == 1 and ts[i+1].v[1][0].k == 'b':
            q = [z for z in ts[i+1].v[1][0].v[1] if z.v != 'move']
            if len(q) == 3 and q[1].v == '=>' and q[2].k == 'f' and [z.v for p in q[2].v if p.k == 'g' for z in p.v] == [q[0].v] and not any(p.v for p in q[2].v if p.k == 's'): i += 2; continue
            if q and q[0].v == 'pair' and len(q) > 5 and q[2].v == 'let' and q[5].v == 'pair': pass
        if t.k == 'f':
            for p in t.v: out += blood(p.v, lifted) if p.k == 'g' else [p]
            i += 1; continue
        if t.k == 'w' and t.v == 'defer':
            i += 1
            while i < len(ts) and ts[i].k != 'b': i += 1
            i += 1; continue
        if t.k == 'w' and t.v in NS and i + 3 < len(ts) and ts[i+1].v == '.' and ts[i+2].k == 'w' and ts[i+2].v not in STAY and ts[i+3].k == 'b' and ts[i+3].v[0] == '(':
            a = split(ts[i+3].v[1])
            first = blood(a[0], lifted) if a else []
            out += [T('b', ['(', first], t.l)] + ([] if t.v == 'js' and ts[i+2].v == 'text' else [ts[i+2]])
            for x in a[1:]: out += blood(x, lifted)
            i += 4; continue
        if t.k == 'w' and t.v in lifted and i + 1 < len(ts) and ts[i+1].k == 'b' and ts[i+1].v[0] == '(':
            name, skip = lifted[t.v]; a = split(ts[i+1].v[1])[skip:]
            out.append(T('w', name, t.l))
            for x in a: out += blood(x, lifted)
            i += 2; continue
        if t.k == 'b': out.append(T('b', [t.v[0], blood(t.v[1], lifted)], t.l))
        else: out.append(t)
        i += 1
    return out
KEEP = {'&=', '|=', '+=', '-=', '!', '==', '!=', '<', '>', '<=', '>=', '&&', '||', '+', '-', '*', '/', '%', '..', '..='}
def flat(ts):
    out = []
    for i, t in enumerate(ts):
        if t.k == 'b':
            tops = {z.v for z in t.v[1] if z.k == 'o'}; near = [z.v for z in ts[max(0, i-1):i] + ts[i+1:i+2] if z.k == 'o']
            grouping = t.v[0] == '(' and (i == 0 or ts[i-1].k == 'o' and ts[i-1].v not in ('?',))
            need = grouping and ('||' in tops and not (t.v[1] and t.v[1][0].v == '||') and any(z in ('&&', '!', '==', '!=') for z in near) or '&&' in tops and i > 0 and ts[i-1].v == '!')
            if need: out += [T('o', '⟨', t.l)] + flat(t.v[1]) + [T('o', '⟩', t.l)]
            else: out += flat(t.v[1])
        elif t.k == 'f':
            for p in t.v: out += flat(p.v) if p.k == 'g' else [T('s', '"' + p.v + '"', p.l)] if p.v else []
        elif t.k == 's':
            if t.v: out.append(T('s', '"' + t.v + '"', t.l))
        elif t.k == 'n': out.append(t)
        elif t.k == 'w':
            if t.v in DROP: continue
            for v in SYN.get(t.v, t.v).split(): out.append(T('w', v, t.l))
        elif t.v == '||' and (i == 0 or ts[i-1].v in (',', 'move', '=', '(')): continue
        elif t.v in KEEP: out.append(t)
    return out
def named(ts):
    """A Blood signature's parameters, one for each `name:` (commas in a type don't count)."""
    out, shut = [], False
    for i, t in enumerate(ts):
        if t.k == 'o' and t.v == '|': shut = not shut
        if not shut and t.k == 'w' and i + 1 < len(ts) and ts[i+1].v == ':': out.append([t])
    return out
def fns(s, blood_):
    """name -> (line, params, body tokens tree) of every function, methods as Type.name."""
    ts = tree(lex(s, blood_)); out = {}
    def walk(ts, inside=''):
        i = 0
        while i < len(ts):
            t = ts[i]
            if t.k == 'w' and t.v in ('impl', 'mod') and not blood_:
                j = i
                while j < len(ts) and not (ts[j].k == 'b' and ts[j].v[0] == '{'): j += 1
                if j < len(ts): walk(ts[j].v[1])
                i = j + 1; continue
            if t.k == 'w' and t.v == 'fn' and i + 1 < len(ts) and ts[i+1].k == 'w':
                name = ts[i+1].v; j = i + 2
                if blood_ and ts[j].v == '.': name = ts[j+1].v; j += 2
                while not (ts[j].k == 'b' and ts[j].v[0] == '('): j += 1
                params = named(ts[j].v[1]) if blood_ else split(ts[j].v[1]); j += 1
                while j < len(ts) and not (ts[j].k == 'b' and ts[j].v[0] == '{' and not (ts[j-1].k == 'w' and ts[j-1].v in ('needs', 'fails', 'from'))) and not (ts[j].k == 'o' and ts[j].v == ';'): j += 1
                if j < len(ts) and ts[j].k == 'b': out.setdefault(name, (t.l, params, ts[j].v[1]))
                i = j + 1; continue
            i += 1
    walk(ts); return out
def lift(name, ts, found):
    """Takes `let c = |a, b| body;` and inner `fn`s out of a Rust body, as <name>_<c>."""
    out, i = [], 0
    while i < len(ts):
        t = ts[i]
        if t.k == 'w' and t.v == 'let' and i + 2 < len(ts):
            j = i + 1
            if ts[j].v == 'mut': j += 1
            k = j + 1
            if ts[j].k == 'w' and k < len(ts) and ts[k].v == '=':
                k += 1
                if ts[k].v == 'move': k += 1
                if ts[k].v in ('|', '||'):
                    a = k + 1
                    if ts[k].v == '|':
                        while ts[a].v != '|': a += 1
                        params = split(ts[k+1:a]); a += 1
                    else: params = []
                    e = a
                    while e < len(ts) and not (ts[e].k == 'o' and ts[e].v == ';'): e += 1
                    body = ts[a:e]
                    found[name + '_' + ts[j].v] = (t.l, params, lift(name, body, found))
                    i = e + 1; continue
        if t.k == 'w' and (t.v == 'const' and i + 2 < len(ts) and ts[i+2].v == ':' or t.v == 'use'):
            while i < len(ts) and ts[i].v != ';': i += 1
            i += 1; continue
        if t.k == 'w' and t.v == 'fn' and i + 1 < len(ts) and ts[i+1].k == 'w':
            j = i + 2
            while not (ts[j].k == 'b' and ts[j].v[0] == '('): j += 1
            params = split(ts[j].v[1])
            while not (ts[j].k == 'b' and ts[j].v[0] == '{'): j += 1
            found[name + '_' + ts[i+1].v] = (t.l, params, lift(name, ts[j].v[1], found)); i = j + 1; continue
        out.append(T('b', [t.v[0], lift(name, t.v[1], found)], t.l) if t.k == 'b' else t)
        i += 1
    return out
def main():
    a = sys.argv[1:]; only = None
    if '-f' in a: k = a.index('-f'); only = a[k+1]; del a[k:k+2]
    R0 = fns(open(a[0]).read(), False); B = {}
    for p in a[1:]:
        for k, v in fns(open(p).read(), True).items(): B.setdefault(k, v)
    R = {}
    for k, (l, p, b) in R0.items():
        f = {}; body = lift(k, b, f); R[k] = (l, p, body); R.update(f)
    lifted = {}
    for k in B:
        if k in R and k not in R0:
            host = max((h for h in R0 if k.startswith(h + '_')), key=len, default='')
            lifted[k] = (k[len(host)+1:], max(0, len(B[k][1]) - len(R[k][1])))
    used = set()
    def inline(ts, seen=()):
        out, i = [], 0
        while i < len(ts):
            t = ts[i]
            if t.k == 'w' and t.v in B and t.v not in R and t.v not in seen and i + 1 < len(ts) and ts[i+1].k == 'b' and ts[i+1].v[0] == '(':
                used.add(t.v); out += inline(B[t.v][2], seen + (t.v,)); i += 2; continue
            out.append(T('b', [t.v[0], inline(t.v[1], seen)], t.l) if t.k == 'b' else T('f', [T('g', inline(p.v, seen), p.l) if p.k == 'g' else p for p in t.v], t.l) if t.k == 'f' else t); i += 1
        return out
    n = 0
    for k, (l, p, b) in R.items():
        if only and only not in k: continue
        if k not in B:
            print(f'== {k} (rust {l}): no port by that name: ', ' '.join(t.v for t in flat(rust(b)))[:300]); continue
        x = tidy(flat(rust(b))); y = tidy(flat(blood(inline(B[k][2]), lifted)))
        sm = difflib.SequenceMatcher(None, [t.v for t in x], [t.v for t in y], autojunk=False); hs = []
        for op, i1, i2, j1, j2 in sm.get_opcodes():
            if op == 'equal': continue
            r, q = ' '.join(t.v for t in x[i1:i2]), ' '.join(t.v for t in y[j1:j2])
            if noise(r, q): continue
            at = x[i1].l if i1 < len(x) else x[-1].l if x else l; bt = y[j1].l if j1 < len(y) else y[-1].l if y else 0
            ctx = ' '.join(t.v for t in x[max(0, i1-3):i1])[-60:]
            hs.append(f'  {at}/{bt} …{ctx} | -{r[:260]} | +{q[:260]}')
        if hs: n += len(hs); print(f'== {k} rust {l} / {B[k][0]}  {sm.ratio():.3f}'); print('\n'.join(hs))
    for k in B:
        if k not in R and k not in used and not only: print(f'== only in the port: {k} ({B[k][0]})')
    print(n, 'differences')
SAME = [(('array', 'flatten'), ('items',)), (('split_whitespace',), ('words',)), (('to_uppercase',), ('upper',)), (('get', ), ('get_view',)), (('first', 'get_view', '0'), ('first',)), (('extend',), ('append_cloned',)),
        (('files',), ('the_files',)), (('is_finished',), ('load', 'SeqCst'))]
def tidy(ts):
    for a, b in SAME[:-1]:
        i = 0
        while i + len(a) <= len(ts):
            if tuple(t.v for t in ts[i:i+len(a)]) == a: ts[i:i+len(a)] = [T('w', v, ts[i].l) for v in b]; i += len(b)
            else: i += 1
    return ts
def noise(r, q):
    return (r, q) in {('', 'x x'), ('v v', ''), ('', '_'), ('', '_ _'), ('', 'line'), ('..', ''), ('', '..'), ('..', '_ _'), ('..', '_')}
main()
