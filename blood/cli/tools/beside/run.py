"""Runs the Rust's `fragment` and the Blood one on the same command lines,
against one fake host of this script's own, and says where they differ:
the status, stdout, stderr, the requests they send and the files they leave.

    python3 run.py REPO RUST BLOOD SPEC SEED COUNT [WORKERS]

SPEC is spec.json beside this (or what ../clap/dump.rs prints): every command and its arguments, as the
Rust's clap has them. Each run has a HOME of its own with a key made here, a
PATH that holds nothing but an `open` that does nothing, and no other host:
`--host` is never among the arguments. What a case answers comes from its
number alone, so one case is run again with COUNT 1. ONLY='ask,operator log'
in the environment keeps to those commands, SHOW=1 prints why the Rust's
ended ill, and BREAKS=.4 has the host drop, cut or refuse that share of paths."""
import hashlib, json, os, random, re, shutil, subprocess, sys, tempfile, threading, base64
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
import lines, shapes

REPO, RUST, BLOOD, SPEC, SEED, COUNT = *sys.argv[1:5], int(sys.argv[5]), int(sys.argv[6])
BREAKS = float(os.environ.get('BREAKS', '.04'))
ONLY = [x.split() for x in os.environ.get('ONLY', '').split(',') if x]
WORKERS = int(sys.argv[7]) if len(sys.argv) > 7 else 4
SHAPES = shapes.of_repo(REPO)
# Commands to leave out, as SKIP='sync,home'; none by default.
SKIP = {x for x in os.environ.get('SKIP', '').split(',') if x}
SECRET = '11' * 32
ROUTES = [(m, re.compile(p + '$'), t) for m, p, t in [
    ('GET', '/api/identities/me', 'IdentityView'), ('GET', '/api/fragments', 'FragmentList'), ('POST', '/api/fragments', 'Created'),
    ('GET', '/api/f/[^/]+/status', 'FragmentStatus'), ('GET', '/api/f/[^/]+/members', 'MemberList'), ('POST', '/api/f/[^/]+/invites', 'Shared'),
    ('PUT', '/api/f/[^/]+/members/[^/]+', 'Member'), ('GET', '/api/f/[^/]+/invites', 'InviteList'), ('GET', '/api/invites', 'InvitesWaiting'),
    ('GET', '/api/access', 'Access'), ('GET', '/api/f/[^/]+/comments', 'CommentList'), ('POST', '/api/f/[^/]+/comments', 'Comment'), ('PUT', '/api/f/[^/]+/comments/[^/]+', 'Comment'),
    ('GET', '/api/f/[^/]+/schedules', 'ScheduleList'), ('POST', '/api/f/[^/]+/schedules', 'ScheduleAdded'), ('POST', '/api/f/[^/]+/schedules/[^/]+/fire', 'ScheduleFired'), ('(PUT|PATCH|POST)', '/api/f/[^/]+/schedules/[^/]+', 'ScheduleAdded'), ('DELETE', '/api/f/[^/]+/schedules/[^/]+', 'ScheduleRemoved'),
    ('GET', '/api/f/[^/]+/channels/[^/]+', 'ChannelPage'), ('POST', '/api/f/[^/]+/channels/[^/]+', 'Posted'), ('GET', '/api/f/[^/]+/runs', 'RunList'), ('GET', '/api/f/[^/]+/runs/[^/]+', 'Run'),
    ('POST', '/api/f/[^/]+/ops/[^/]+', 'OpResult'), ('GET', '/api/f/[^/]+/grants', 'CallGrantList'), ('PUT', '/api/f/[^/]+/grants', 'CallGrant'), ('DELETE', '/api/f/[^/]+/grants/.*', 'CallGrantRemoved'),
    ('GET', '/api/f/[^/]+/secrets', 'SecretList'), ('GET', '/api/vault', 'vault'), ('PUT', '/api/vault/[^/]+', 'Secret'), ('DELETE', '/api/vault/[^/]+', 'SecretRemoved'), ('(GET|POST)', '/api/vault/asks.*', 'SecretAsk'),
    ('POST', '/api/export', 'export'), ('GET', '/api/export', 'ExportStatus'), ('GET', '/api/ledger', 'LedgerStatus'), ('POST', '/api/ledger/quote', 'Quote'), ('PUT', '/api/f/[^/]+/face', 'FaceChange'), ('POST', '/api/f/[^/]+/icon/make', 'apps.MadeIcon'), ('GET', '/api/computers', 'computers'), ('GET', '/api/computer', 'computer'), ('POST', '/api/search', 'search.FoundAcross'), ('(POST|DELETE)', '/api/identities/me/keys.*', 'IdentityView'), ('(GET|POST)', '/api/people/[^/]+/wipe', 'WipeReport'), ('GET', '/api/f/[^/]+/channels', 'channels'), ('POST', '/api/f/[^/]+/rotate', 'Rotated'),
    ('GET', '/api/f/[^/]+/manifest', 'Manifest'), ('PUT', '/api/fragments/[^/]+/archived', 'Archived'), ('(DELETE|POST)', '/api/admin/people/[^/]+/wipe|/api/admin/identities/.*', 'WipeReport'), ('POST', '/api/cli.*|/auth/cli.*', 'CliCode')]]


def vocabulary():
    """The keys the CLI reads of an answer without a type, and as what."""
    src = ''.join(open(p).read() for p in (REPO + '/cli/src/main.rs', REPO + '/cli/src/operator.rs', REPO + '/cli/src/apps.rs', REPO + '/cli/src/gardener.rs'))
    got = {}
    for k, how in re.findall(r'\["(\w+)"\](?:\s*\.as_(\w+))?', src): got.setdefault(k, set()).add(how)
    return {k: sorted(v) for k, v in got.items()}


WORDS = vocabulary()


def soup(r, depth=0):
    out = {}
    for k, how in WORDS.items():
        if r.random() < .25 or depth and r.random() < .8: continue
        h = r.choice(how)
        if h in ('array', '') and (depth < 2 and r.random() < .7 or h): out[k] = [soup(r, depth + 1) for _ in range(r.choice([0, 1, 2]))] if depth < 2 else []
        elif h == 'bool': out[k] = r.random() < .5
        elif h in ('i64', 'u64', 'f64'): out[k] = SHAPES.number(r, k)
        elif h == '' and depth < 2 and r.random() < .5: out[k] = soup(r, depth + 1)
        else: out[k] = SHAPES.text(r, k)
    return out


def computer(r):
    """One computer's own view, as three of the CLI's types read it."""
    agents = []
    for f in r.sample(shapes.NAMES, r.choice([0, 2, 3, 5])) + ['todo--k3x9'] * (r.random() < .8):
        agents.append({**SHAPES.make('ask.Agent', r), 'fragment': f, 'name': f.split('--')[0], 'identity': r.choice(shapes.NPUB), 'credentials': [{'provider': r.choice(['github', 'x']), 'kind': r.choice(['own', 'pipes']), 'placeholder': 'p-1', 'hosts': ['api.github.com']} for _ in range(r.randrange(3))]})
    return {'agents': agents}


def answer(case, method, path, nth):
    r = random.Random('%s|%s|%s|%s' % (case, method, path, nth)); bare = path.split('?')[0]
    k = r.random()
    if random.Random('%s|%s' % (case, bare)).random() < BREAKS: return r.choice(['drops', 'cuts', 500, 503]), b'{"error": "unavailable", "message": "later"}'
    if k < .06:
        s = r.choice([400, 401, 402, 403, 404, 409, 413, 422, 429] + [500, 503] * (nth > 0))
        e = {'error': r.choice(SHAPES.types['ErrorCode'][2] and ['not_found', 'forbidden', 'budget_used_up', 'conflict', 'invalid', 'no_such_code']), 'message': r.choice(shapes.WORDS)}
        if r.random() < .3: e['hint'] = 'try again'
        return s, json.dumps(e).encode() if r.random() < .85 else b'<html>no</html>'
    for m, p, t in ROUTES:
        if re.fullmatch(m, method) and p.match(bare):
            v = {'export': lambda: {**SHAPES.make('ExportView', r), **({} if r.random() < .4 else {'state': 'ready', 'size': 1000, 'error': None, 'download': '/api/export/0123456789abcdef/download'})}, 'channels': lambda: {'channels': [{'name': c, 'read': 'viewer', 'post': r.choice(['viewer', 'editor']), 'signedIn': True, 'seq': 5} for c in ['chat', 'tasks'][:r.choice([2, 2, 1, 0])]]}, 'vault': lambda: SHAPES.make('vault.SecretList', r), 'computer': lambda: computer(r), 'computers': lambda: {'computers': [computer(r) for _ in range(r.choice([0, 1, 1, 2]))]}}.get(t, lambda: SHAPES.make(t, r))()
            return 200, json.dumps(v, ensure_ascii=r.random() < .5).encode()
    if bare.endswith('/download'): return 200, b'PK' + b'\0' * 998
    if bare.endswith('/file'): return 200, r.choice([b'a file\n', b'\x00\xff\x01', b''])
    return 200, json.dumps(soup(r)).encode()


def known(s):
    """What is known to differ and stays so: the name of a
    Rust type, serde's words for an answer in another shape and its place in a
    text, the url crate's for an address that is none, and how a program says that
    an assertion of its own broke."""
    s = re.sub(r'(is not what was asked for: ).*?( \(is this CLI)', r'\1<serde>\2', re.sub(r'is not an? [a-z_]+::[\w:<>]+:', 'is not what was asked for:', s))
    s = re.sub(r'\(\d+ms \[retries', '(<ms> [retries', s)
    s = re.sub(r'builder error: [a-zA-Z ]+', 'builder error', re.sub(r'(?s)(\nthread .main. .*panicked at|blood trap: assertion_failed in (?!fragment\.base:base\.broken#)).*', '<a broken assertion>', s))
    return re.sub(r' at line \d+ column \d+', '', s)


ANSWERED = {}  # how often the host answered each way, to both programs together
MADE = re.compile(r'\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b|\b[0-9a-f]{32}\b|(?<=\bcli-|\bask-)(?:[a-z]-)?[0-9a-f]{16}\b|\bnpub1[a-z0-9]{58}\b|(?<="secret_key": ")[0-9a-f]{64}|(?<=<by )[0-9a-f]{64}|^[0-9a-f]{64}(?=\n$)')
def same_ids(s, seen):
    """The ids and keys a run makes up, by the order they come in."""
    s = re.sub(r'Nostr ([A-Za-z0-9+/=]{100,})', lambda m: 'Nostr ' + signed(m[1], None), s)
    return MADE.sub(lambda m: m[0] if m[0] == SECRET or m[0] in shapes.NPUB else '<id%d>' % seen.setdefault(m[0], len(seen)), s)


def signed(b64, body):
    """What a signature says, but for its time, and whether its hash is the body's."""
    e = json.loads(base64.b64decode(b64)); tags = [t if t[0] != 'payload' or body is None else ['payload', t[1] == hashlib.sha256(body).hexdigest()] for t in e['tags']]
    return '%s <by %s> %s %s' % (e['kind'], e['pubkey'], json.dumps(tags), json.dumps(e['content']))


class Quiet(ThreadingHTTPServer):
    daemon_threads = True
    def handle_error(self, *a): pass  # a client that hangs up early is its own affair


class Host(BaseHTTPRequestHandler):
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def act(self):
        s = self.server; n = int(self.headers.get('content-length') or 0); body = self.rfile.read(n)
        if self.headers.get('transfer-encoding') == 'chunked':
            while (size := int(self.rfile.readline().split(b';')[0], 16)): body += self.rfile.read(size); self.rfile.readline()
            self.rfile.readline()
        auth = self.headers.get('authorization') or ''
        if auth.startswith('Nostr '): auth = signed(auth[6:], body)
        head = sorted((k.lower(), v) for k, v in self.headers.items() if k.lower() not in ('authorization', 'accept-encoding', 'connection', 'content-length', 'transfer-encoding', 'sec-websocket-key'))
        path = same_ids(self.path, s.ids); nth = sum(q[:2] == [self.command, path] for q in s.asked)
        s.asked.append([self.command, path, head, same_ids(auth, s.ids), same_ids(body.decode('latin1'), s.ids)])
        status, out = answer(s.case, self.command, path, nth)
        ANSWERED[status] = ANSWERED.get(status, 0) + 1
        if status == 'drops': self.close_connection = True; self.connection.shutdown(2); return
        if status == 'cuts': self.send_response(200); self.send_header('content-length', '999'); self.end_headers(); self.wfile.write(out); self.close_connection = True; return
        self.send_response(status); self.send_header('content-type', 'application/json'); self.send_header('content-length', str(len(out))); self.end_headers()
        if self.command != 'HEAD': self.wfile.write(out)
    do_GET = do_POST = do_PUT = do_DELETE = do_HEAD = do_PATCH = act


def line(r, spec):
    """One command line, nearly always one the parser takes."""
    c, words = spec, []
    for w in r.choice(ONLY) if ONLY else []:
        c = next(x for x in c['subs'] if x['name'] == w); words.append(w)
    while c['subs']:
        c = r.choice([x for x in c['subs'] if x['name'] not in SKIP] or c['subs']); words.append(c['name'])
    given, bare = [], []
    for a in c['args']:
        if a['id'] in ('help', 'version', 'host', 'verbose', 'json', 'watch'): continue  # a watch does not end
        if not a['required'] and r.random() < (.45 if a['positional'] else .75): continue
        def v():
            if a['possible']: return r.choice(a['possible'])[0]
            k = a['id'].lower()
            if k in ('name', 'fragment', 'agent', 'chat', 'app', 'target'): return r.choice(shapes.NAMES)
            if k in ('cron',): return r.choice(['0 9 * * *', '*/5 * * * *', 'x'])
            if k in ('record', 'input', 'body', 'when'): return r.choice(['{"text":"hi","b":1,"a":[2.0]}', '@in.json', '[1]', 'x'])
            if k in ('email', 'who', 'person', 'identity', 'npub', 'as'): return r.choice(['paul@example.com', shapes.NPUB[0], shapes.NAMES[2]])
            if k in ('file', 'path', 'dir', 'out', 'key_file', 'text', 'image', 'png'): return r.choice(['in.json', 'in.png', 'site/index.html', 'gone', '-', 'words'])
            return r.choice(['5', '5', 'todo', 'a b', 'GITHUB_TOKEN', '1', '24', '2.5', 'chat', '2026-12-24', '9:00', 'editor', 'ünï'])
        for _ in range(r.choice([1, 1, 2]) if a['action'] == 'Append' or '..' in str(a['num']) else 1):
            if a['positional']: bare.append(v())
            else: given += ['--' + a['long']] + ([v()] if a['action'] in ('Set', 'Append') else []) if a['long'] else []
    return (['--json'] if r.random() < .35 else []) + words + bare + given


def named(argv, spec):
    """The command a line is of."""
    c, words = spec, []
    for w in argv:
        c = next((x for x in c['subs'] if x['name'] == w), None) if w not in ('--json', '--verbose') else c
        if c is None: break
        if w not in ('--json', '--verbose'): words.append(w)
    return ' '.join(words)


def tree(root):
    out = {}
    for d, _, fs in os.walk(root):
        for f in fs + ['']:
            p = os.path.join(d, f); out[os.path.relpath(p, root)] = (oct(os.stat(p).st_mode & 0o7777), open(p, 'rb').read() if f else None)
    return out


def one(program, argv, env, stdin, server, case):
    home = tempfile.mkdtemp(prefix='beside-', dir=os.environ.get('TMPDIR')); real = os.path.realpath(home); work = home + '/work'
    try:
        os.makedirs(work + '/site'); os.makedirs(home + '/bin'); os.makedirs(home + '/Library/Application Support/fragment'); os.makedirs(home + '/.config/fragment')
        for d in ('/Library/Application Support', '/.config'):
            p = home + d + '/fragment/config.json'; json.dump({'secret_key': SECRET, 'other': {'z': 1, 'a': 2}}, open(p, 'w')); os.chmod(p, 0o600)
        for n, b in (('in.json', b'{"z":1,"text":"hello"}'), ('in.png', b'\x89PNG\r\n\x1a\n' + b'\0' * 40), ('site/index.html', b'<h1>one</h1>'), ('op.key', SECRET.encode() + b'\n'), ('ids.txt', b'0123456789abcdef' * 4 + b'\n' + b'fedcba9876543210' * 4 + b'\n')): open(work + '/' + n, 'wb').write(b)
        os.chmod(work + '/op.key', 0o600)
        for o in ('open', 'xdg-open'): open(home + '/bin/' + o, 'w').write('#!/bin/sh\n'); os.chmod(home + '/bin/' + o, 0o755)
        server.asked, server.case, server.ids = [], case, {}
        e = {'HOME': home, 'PATH': home + '/bin', 'FRAGMENT_HOST': 'http://127.0.0.1:%d' % server.server_port, 'TZ': 'UTC', **env}
        try: p = subprocess.run([program] + argv, cwd=work, env=e, input=stdin, capture_output=True, timeout=25); got = [p.returncode, p.stdout, p.stderr]
        except subprocess.TimeoutExpired as x: got = ['timeout', x.stdout or b'', x.stderr or b'']
        ids = server.ids
        clean = lambda b: same_ids(known(b.decode('utf8', 'backslashreplace').replace(real, '~').replace(home, '~')), ids)
        return {'status': got[0], 'stdout': clean(got[1]), 'stderr': clean(got[2]), 'asked': server.asked, 'files': {k: (m, b if b is None else clean(b)) for k, (m, b) in tree(home).items()}}
    finally: shutil.rmtree(home, ignore_errors=True)


def case(n, spec, server):
    r = random.Random(n); argv = lines.typed(r, shapes.NPUB[0], ONLY) if r.random() < .7 else line(r, spec); env = {}
    if argv[0] == '@': argv = argv[1:]; env['FRAGMENT_AS_AGENT'] = 'todo--k3x9'
    if r.random() < .1: argv = ['--verbose'] + argv
    if argv[0] != '--json' and r.random() < .2: argv = ['--json'] + argv
    if r.random() < .12: env['FRAGMENT_AS_AGENT'] = 'todo--k3x9'
    if r.random() < .08: env['FRAGMENT_OUTPUT'] = 'json'
    stdin = r.choice([b'', b'a value\n', b'{"text":"in"}'])
    for _ in range(3):  # a second that turned between the two is no difference
        a = one(RUST, argv, env, stdin, server, n)
        b = one(BLOOD, argv, env, stdin, server, n)
        if a == b: return n, argv, env, 'same', a, b
    return n, argv, env, 'DIFFERENT', a, b


def main():
    spec = json.load(open(SPEC)); servers = []
    for _ in range(WORKERS):
        s = Quiet(('127.0.0.1', 0), Host); servers.append(s); threading.Thread(target=s.serve_forever, daemon=True).start()
    free = list(servers); lock = threading.Lock(); count, by, ok, asked, runs = {}, {}, 0, 0, {}
    def go(n):
        with lock: s = free.pop()
        try: return case(n, spec, s)
        finally:
            with lock: free.append(s)
    with ThreadPoolExecutor(WORKERS) as pool:
        for n, argv, env, said, a, b in pool.map(go, range(SEED, SEED + COUNT)):
            count[said] = count.get(said, 0) + 1; ok += a['status'] == 0; asked += len(a['asked'])
            well = runs.setdefault(named(argv, spec), [0, 0]); well[0] += a['status'] == 0; well[1] += 1
            if os.environ.get('SHOW') and a['status'] != 0: print('ill', argv, env or '', a['status'], [q[:2] for q in a['asked']], (a['stderr'] or a['stdout'])[:300].replace('\n', ' | '))
            if said != 'DIFFERENT': continue
            by[named(argv, spec)] = by.get(named(argv, spec), 0) + 1
            print('== %d %s %s' % (n, json.dumps(argv, ensure_ascii=False), env or ''))
            for k in a:
                if a[k] == b[k]: continue
                x, y = (json.dumps(v[k], ensure_ascii=False) if k != 'status' else str(v[k]) for v in (a, b))
                at = next((i for i, (p, q) in enumerate(zip(x, y)) if p != q), min(len(x), len(y))); lo = max(0, at - 60)
                print('  %s\n    rust  …%s\n    blood …%s' % (k, x[lo:at + 160], y[lo:at + 160]))
    print('ended well, of runs:', ', '.join('%s %d/%d' % (k, *v) for k, v in sorted(runs.items())))
    print(count, 'ended well in the Rust:', ok, 'requests:', asked, 'different by command:', by, 'answered:', dict(sorted(ANSWERED.items(), key=str)))


main()
