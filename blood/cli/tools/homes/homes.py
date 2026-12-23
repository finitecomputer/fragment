"""Runs the Rust's `fragment` and the Blood one on the same made-up agents'
homes, against one stand-in host (the Rust fakes' code storage), and says
where they differ: the status, stdout, stderr, the files they leave, and
what the host then holds.

    python3 homes.py REPO RUST BLOOD STAND SEED COUNT [WORKERS]

STAND is the program of stand/ (cargo build there, with a target folder of
your own). Every home is made here, in a folder of its own, with a key made
here; what a case is comes from its number alone. ONLY='survey,import' keeps
to those commands (survey, plan, files, store, extract, import), KEEP=1
leaves the homes, SHOW=1 prints how each run ended, BIG=0 makes no file of
gigabytes (sparse, and only for the commands that read none), HURT=1 damages
each home's database in one of `hurt`'s ways. serde's own words are not
compared (`clean`)."""
import base64, faulthandler, signal, hashlib, json, os, random, re, shutil, sqlite3, subprocess, sys, tempfile, threading, urllib.error, urllib.request, zipfile, time
from concurrent.futures import ThreadPoolExecutor
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer
REPO, RUST, BLOOD, STAND, SEED, COUNT = *sys.argv[1:5], int(sys.argv[5]), int(sys.argv[6])
WORKERS = int(sys.argv[7]) if len(sys.argv) > 7 else 3
ONLY = [x for x in os.environ.get('ONLY', '').split(',') if x]
faulthandler.register(signal.SIGUSR1); ROOT = os.environ.get('TMPDIR', '/tmp'); SECRET = '11' * 32
SQL = open(REPO + '/cli/src/session/hermes-v0.21.7.sql').read()
OLD = REPO + '/crates/fakes/fixtures/old-home'
NOW = time.time()
INTO, STORE, CHATS = 'files--k3x9', 'storage--k3x9', 'chats--k3x9'

NASTY = ['new\nline.md', 'back\\slash.md', 'tab\there.md', 'x' * 230 + '.md']
NAMES = ['a.md', 'notes.txt', 'photo.JPG', 'clip.mp4', 'song.mp3', 'data.csv', 'main.py', 'index.html', 'pack.zip', 'app.dmg', 'model.gguf', 'lib.so', 'x.pyc', 'deck.key', 'README', '.env', '.env.local', 'prod.env',
         'id_rsa', 'server.PEM', 'client_secret_9.json', 'service-account-x.json', 'service_account.json', 'token.json', 'auth.json', 'ünïcode ☃.md', 'with space.txt', 'q"uote.md', "it's.md", '.hidden', '.DS_Store',
         'Makefile', 'package.json', 'Cargo.toml', 'app.csproj', '.gitignore', 'a[1].md', 'back`tick.md', 'star*.md', 'x' * 120 + '.md', 'pipe|d.md', 'trail.', 'CON', '<b>.md', 'e\u0301.md', '#h.md', '%41.md', 'a:b.txt', 'export.tar.gz', 'e.epub', 'é.PDF']
DIRS = ['docs', 'photos', 'projects/app', 'projects/app/dist', 'projects/app/src', 'node_modules/x', '.venv/lib', 'build', 'out', 'target/debug', '.obsidian', '.git/objects', 'deep/er/and/er', 'ünï', 'with space', 'vendor', 'site', '__pycache__', 'coverage', 'Notes', 'notes', '.cache', 'a.b', 'a-b', 'a']
IGNORES = ['*.csv', '/dist', 'dist/', '!keep.md', '# a word', '', 'docs/**/x.md', '*.md', '!a.md', '**/src', 'src/*', '/a.md', 'photos/', '[ab].md', 'a\\ b', 'out/', '*.p[yq]', '{a,b}.md', '\\#h.md', 'with space.txt  ', '[z-a]', 'deep/*/and', '***', '/']
WORDS = ['hello there', 'plant beans?', 'in spring', 'Use fsite to post it.', 'a\nb', '', ' ', 'ünï ☃ 日本', '<b>bold</b>', '`code`', 'x' * 300, 'see /data/workspace/docs/a.md', '"quoted"', '\\', '\t', '§', 'finite.site FBRAIN', '\u2028', '\x01', '[]', '{"a":1}', 'null']


def text(r): return ' '.join(r.choice(WORDS) for _ in range(r.choice([1, 1, 2, 3])))


def put(home, path, body, r):
    p = os.path.join(home, path)
    try:
        os.makedirs(os.path.dirname(p), exist_ok=True)
        if os.path.isdir(p): return
        if isinstance(body, int):
            with open(p, 'wb') as f: f.truncate(body)
        else: open(p, 'wb').write(body if isinstance(body, bytes) else body.encode('utf8', 'surrogatepass'))
    except (OSError, ValueError): return
    t = NOW - r.choice([0, 1, 60, 3600, 86400, 86400 * 30, 86400 * 400, 1.5, 7e8]) - r.randrange(0, 5) * 2; os.utime(p, (t, t))


def body(r, name):
    if name == '.gitignore': return '\n'.join(r.sample(IGNORES, r.randrange(1, 6)))
    k = r.random()
    if k < .1: return b''
    if k < .2: return bytes(r.randrange(256) for _ in range(r.randrange(1, 400)))
    if k < .25: return os.urandom(0) + bytes([r.randrange(256)]) * r.choice([65535, 65536, 70000, 200000])
    return '\n'.join(text(r) for _ in range(r.randrange(1, 6)))


def schedule(r):
    k = r.random()
    if k < .5:
        f = lambda lo, hi: r.choice(['*', '*', str(r.randint(lo, hi)), str(r.randint(lo, hi)), '%d-%d' % tuple(sorted([r.randint(lo, hi), r.randint(lo, hi)])), '*/%d' % r.choice([1, 2, 5, 15, 30]), '%d,%d' % (r.randint(lo, hi), r.randint(lo, hi)), 'x', '%d' % (hi + 1)] if r.random() < .8 else ['0', '9', '30'])
        e = ' '.join([r.choice(['0', '30', '15', f(0, 59)]), r.choice(['8', '0', '23', f(0, 23)]), r.choice(['*', '*', '*', f(1, 31)]), r.choice(['*', '*', '*', f(1, 12)]), r.choice(['*', '1-5', 'mon-fri', 'sun', '0', '7', 'sat,sun', f(0, 7), 'MON', '5-1'])])
        if r.random() < .05: e = r.choice(['@daily', '0 8 * *', '', '0 8 * * * *', ' 0  8 * * * '])
        return {'kind': 'cron', 'expr': e, **({'display': 'every ' + e} if r.random() < .3 else {})}
    if k < .75: return {'kind': 'interval', 'minutes': r.choice([0, 1, 5, 14, 15, 30, 45, 60, 90, 120, 720, 1440, 2880, 10080, -5, 2.5, '60', None]), 'display': 'every so often'}
    if k < .93: return {'kind': 'once', 'run_at': r.choice(['2027-01-01T09:00:00', '2025-01-01T09:00:00Z', '2027-06-01T09:00:00+02:00', '2027-03-28T02:30:00', '2027-10-31T02:30:00', '2027-01-01 09:00', '2027-01-01T09:00:00.123456', '2027-01-01T09:00', 'soon', None, 1830000000, '2027-02-30T09:00:00', '2027-01-01T09:00:00-05:00', '2027-01-01T09:00:30.5Z'])}
    return r.choice([{'kind': 'weird'}, {}, None, 'daily', {'expr': '0 8 * * *'}, {'kind': 'cron'}])


def job(r, n):
    j = {'id': r.choice(['j%d' % n, 'daily', '', None, 7]), 'schedule': schedule(r)}
    if r.random() < .8: j['name'] = r.choice(['Morning', 'ünï', '', 'A very long name ' * 12, None])
    if r.random() < .85: j['prompt'] = r.choice([text(r), text(r), 'x' * 9000, '日' * 9000, '', None])
    for k, v in (('enabled', [True, False]), ('state', ['paused', 'scheduled']), ('no_agent', [True, False]), ('script', ['check.sh', 'scripts/a.py', '']), ('skills', [['a', 'b'], [], ['a', None, 3], 'a']), ('skill', ['recipes', '', None]),
                 ('deliver', ['origin', 'local', 'telegram:-100', '']), ('repeat', [{'times': 3, 'completed': 1}, None]), ('model', ['m', None]), ('context_from', [['j1'], []]), ('workdir', ['/data/workspace', None])):
        if r.random() < .2: j[k] = r.choice(v)
    return j


def config(r):
    out = []
    for _ in range(r.randrange(1, 9)):
        out.append(r.choice(['timezone: ' + r.choice(['Europe/Berlin', '"America/New_York"', "'Asia/Kolkata'", 'Nowhere/None', 'null', '', 'UTC # the zone', 'Australia/Lord_Howe', 'America/St_Johns']), 'model: ' + r.choice(['openrouter/x', '{default: a}', '', '"a b"', 'http://x']),
                             'model:\n  default: ' + r.choice(['m-1', 'm 2', '~']) + '\n  api_key: sk-nope', 'agent:\n    personality: warm\n    x:\n      personality: deep', 'personality: ' + r.choice(['kind', 'a, b']), '# a word', '', 'agent:\n\tpersonality: tab', 'providers:\n  x:\n    key: secret', 'no colon', 'timezone : UTC', '  timezone: UTC']))
    return r.choice(['\n', '\n', '\r\n']).join(out) + '\n'


def frontmatter(r, name):
    k = r.random()
    if k < .1: return 'no front matter\n' + text(r)
    d = r.choice(['Makes tables', '"quoted: yes"', "'one'", '', '>\n  folded words\n  over lines', '|\n  kept\n  lines', 'a # b', text(r)])
    return '---\nname: %s\ndescription: %s\n%s---\n%s\n%s' % (name, d, r.choice(['', 'author: Ann\n', 'author:\n  - x\n', 'metadata:\n  author: Deep\n']), text(r), '\n'.join(r.choice(['deploy with fsite', 'plain', '/data/agent/x and FINITEBRAIN', 'l' * 250 + ' fsite']) for _ in range(r.choice([0, 1, 3, 120]) if r.random() < .5 else 1)))


def skills(home, h, managed, r):
    names = r.sample(['recipes', 'helper', 'apps-old', 'brains-old', 'tables', 'ünï', 'my.skill', 'x-1'], r.randrange(1, 6)); manifest, usage, hub = [], {}, {}
    for n in names:
        at = h + 'skills/' + r.choice(['', 'productivity/', 'software-development/', 'a/b/']) + n; files = {'SKILL.md': frontmatter(r, n)}
        for _ in range(r.choice([0, 0, 1, 3])): files[r.choice(['refs/units.md', 'a/b', 'a.b', 'a-b', '__pycache__/x.pyc', 'Z.md', '.hidden', 'scripts/run.sh', 'bin.dat', 'refs/ü.md', '.env'])] = body(r, 'x')
        for p, b in files.items(): put(home, at + '/' + p, b, r)
        k = r.random()
        if k < .2: manifest.append('%s:%s' % (n, r.choice(['0' * 32, dirhash(home + '/' + at)])))
        elif k < .35: usage[n] = r.choice([{'created_by': 'agent'}, {'agent_created': True}, {'agent_created': 1}, {'uses': 3}, None])
        elif k < .5: hub[n] = r.choice([{'content_hash': 'sha256:' + hubhash(home + '/' + at)}, {'content_hash': hubhash(home + '/' + at)[:16].upper()}, {'content_hash': 'sha256:' + 'ab' * 32}, {'content_hash': 'short'}, {}, None])
        elif k < .7 and managed:
            for p, b in files.items():
                if r.random() < .85: put(home, managed + '/' + r.choice(['', 'x/']) + n + '/' + p, b if r.random() < .8 else body(r, 'x'), r)
    if manifest: put(home, h + 'skills/.bundled_manifest', '\n'.join(manifest + ['odd line'] * (r.random() < .2)), r)
    if usage: put(home, h + 'skills/.usage.json', json.dumps(usage) if r.random() < .9 else 'x{', r)
    if hub: put(home, h + 'skills/.hub/lock.json', json.dumps({'installed': hub}), r)


def dirhash(d):
    h = hashlib.md5()
    import pathlib
    for p in sorted(pathlib.Path(d).rglob('*')):
        if p.is_file(): h.update(str(p.relative_to(d)).encode()); h.update(p.read_bytes())
    return h.hexdigest()


def hubhash(d):
    h = hashlib.sha256(); all = []
    for b, _, fs in os.walk(d):
        for f in fs: all.append(os.path.relpath(os.path.join(b, f), d))
    for p in sorted(all): h.update(p.encode()); h.update(b'\0'); h.update(open(os.path.join(d, p), 'rb').read()); h.update(b'\0')
    return h.hexdigest()


def tool_calls(r):
    return r.choice(['[{"id":"c1","type":"function","function":{"name":"web","arguments":"{\\"q\\": \\"beans\\"}"}}]', '["web", {"id":"c1","function":{"name":"web","arguments":"{}"}}]', '[]', 'x{', '[{"name":"t","arguments":{"b":1,"a":2.0}}]', 'null', '{"a":1}'])


def content(r, files):
    k = r.random()
    if k < .5: return text(r)
    if k < .6 and files: return 'MEDIA:%s' % r.choice(files) + r.choice(['', '\nhere it is', ' ' + text(r)])
    if k < .7 and files: return r.choice(['[The user sent a document: %s]', 'saved at %s ok', "[Image: '%s']", 'file://%s', '%s', '[The user sent an image~ here is what I can see:]\n%s', '(%s)', '"%s",']) % r.choice(files)
    if k < .75: return None
    if k < .85: return '\0json:' + json.dumps(r.choice([[{'type': 'text', 'text': text(r)}, {'type': 'image_url', 'image_url': {'url': 'data:image/png;base64,' + base64.b64encode(b'\x89PNG' + bytes(40)).decode()}}], ['a', 'b'], {'type': 'text', 'text': 'x'}, 'words', 3, [{'type': 'input_audio'}, {'type': 'image_url', 'image_url': 'https://x/y.png'}]]))
    if k < .9: return r.choice(['[1, [2], null]', '[]', '["red", "blue"]', '[{"type":"text","text":"x"}, "y"]', '\0json:x{'])
    return r.choice([5, 2.5, b'bytes\xff'])


def database(path, r, files, more=False):
    for x in ('', '-wal', '-shm'):
        if os.path.exists(path + x) and not more: os.remove(path + x)
    os.makedirs(os.path.dirname(path), exist_ok=True)
    db = sqlite3.connect(path)
    if not more:
        db.executescript(SQL)
        if r.random() < .8: db.executescript('DELETE FROM messages; DELETE FROM sessions;')
    if r.random() < .3: db.execute('PRAGMA journal_mode=WAL')
    ids = [x[0] for x in db.execute('SELECT id FROM sessions')]; t = 1.79e9 + r.randrange(0, 4000000) + r.choice([0, .25, .881823])
    for n in range(r.randrange(1, 9)):
        i = '%s_%s' % (r.choice(['2026', 'cron_digest', 's', 'ünï']), len(ids)); src = r.choice(['cli', 'telegram', 'cron', 'slack', 'finite', 'subagent', 'tui', '', 'whatsapp'])
        parent = r.choice(ids) if ids and r.random() < .5 else None
        mc = r.choice([None, None, '{}', 'x{', '{"a":1}'] + (['{"_branched_from": "%s"}' % parent, '{"_reset_from":"%s"}' % parent, '{"_delegate_from":"%s"}' % parent] if parent else []))
        end = None if r.random() < .2 else t + r.randrange(0, 5000)
        row = {'id': i, 'source': src, 'session_key': r.choice([None, 'tg:1', 'k']), 'display_name': r.choice([None, 'Ann', '', 'ünï']), 'model': r.choice([None, 'm1', 'm2']), 'model_config': mc, 'parent_session_id': parent, 'started_at': t, 'ended_at': end,
               'end_reason': r.choice([None, 'compression', 'idle', 'ws_orphan_reap', 'branched', 'user_exit', 'agent_close']), 'title': r.choice([None, 'Garden', '', 'ünï ' * 80, text(r)]), 'last_activity_at': r.choice([None, t + 50]), 'profile_name': r.choice([None, 'juniper']), 'hidden': r.random() < .1, 'archived': r.random() < .1,
               'chat_type': r.choice([None, 'dm', 'group']), 'system_prompt': r.choice([None, 'be kind']), 'user_id': r.choice([None, '7'])}
        db.execute('INSERT INTO sessions (%s) VALUES (%s)' % (','.join(row), ','.join('?' * len(row))), list(row.values())); ids.append(i)
        for _ in range(r.choice([0, 1, 2, 4, 8, 30])):
            t += r.choice([0, 1, 30, .5]); who = r.choice(['user', 'user', 'assistant', 'assistant', 'tool', 'system', 'session_meta', 'odd'])
            m = {'session_id': i if r.random() < .95 else r.choice(ids), 'role': who, 'content': content(r, files), 'timestamp': t, 'tool_calls': tool_calls(r) if who == 'assistant' and r.random() < .3 else None, 'tool_call_id': 'c1' if who == 'tool' else None, 'tool_name': r.choice([None, 'web']) if who == 'tool' else None,
                 'reasoning': r.choice([None, None, None, 'thinking of ' + text(r)]), 'active': r.random() > .06, 'compacted': r.random() < .05, '_compressed_summary': r.random() < .04, 'observed': r.random() < .05, 'platform_message_id': r.choice([None, '12']),
                 'display_kind': r.choice([None] * 12 + ['context_summary', 'hidden', 'note']), 'display_metadata': r.choice([None] * 12 + ['{"model_only":true}', '"{\\"model_only\\": true}"', '{"attachments":[{"name":"a.png","path":"%s"}]}' % (files or ['/x'])[0], 'x{', '{"display_text":"shown"}']),
                 'finish_reason': r.choice([None, 'stop', 'length'])}
            db.execute('INSERT INTO messages (%s) VALUES (%s)' % (','.join(m), ','.join('?' * len(m))), list(m.values()))
        t += r.randrange(1, 90000)
    db.commit(); db.close()


def hurt(path, r):
    """The database at `path`, damaged: a part cut off or overwritten, a
    text that is no UTF-8, a table or column missing."""
    how = r.choice(['cut', 'zeros', 'bytes', 'bytes', 'text', 'table', 'column', 'head', 'empty'])
    if how in ('text', 'table', 'column'):
        db = sqlite3.connect(path); table = r.choice(['messages', 'messages', 'sessions'])
        try:
            if how == 'text': db.execute("UPDATE %s SET %s = CAST(x'61%s' AS TEXT)" % (table, r.choice(['content', 'role', 'tool_name'] if table == 'messages' else ['id', 'title', 'source', 'model_config']), r.choice(['ff', 'e282', 'c0af', 'f09f98'])))
            if how == 'table': db.execute('DROP TABLE ' + table)
            if how == 'column': db.execute('ALTER TABLE %s RENAME COLUMN %s TO gone' % (table, r.choice(['content', 'role', 'active', 'session_id', 'timestamp'] if table == 'messages' else ['id', 'title', 'started_at', 'model'])))
            db.commit()
        except sqlite3.Error: pass
        return db.close()
    held = bytearray(open(path, 'rb').read()); size = len(held); at = r.randrange(size)
    if how == 'cut': held = held[:at]
    if how == 'empty': held = held[:0]
    if how == 'head': held[r.randrange(100)] ^= r.randrange(1, 256)
    if how == 'zeros': at -= at % 4096; held[at:at + 4096] = bytes(len(held[at:at + 4096]))
    if how == 'bytes':
        for _ in range(r.choice([1, 20, 400])): held[r.randrange(100, size)] = r.randrange(256)
    open(path, 'wb').write(held)


def export(home, r):
    """An old Finite's export (`chats/`)."""
    index = []; runs = {}
    def msg(n):
        m = {'id': n, 'role': r.choice(['user', 'assistant', 'tool', 'system']), 'text': text(r), 'at': r.choice(['2026-10-01T09:00:00Z', '2026-10-01T09:00:01.5Z', '2026-10-01T11:00:00+02:00', None, 'x'])}
        if r.random() < .3: m['tool_calls'] = [{'name': 'web', 'arguments': '{}'}]
        if r.random() < .3: m['thinking'] = 'hm'
        if r.random() < .25:
            b = body(r, 'a'); b = b if isinstance(b, bytes) else b.encode('utf8', 'replace'); h = hashlib.sha256(b).hexdigest(); p = 'attachments/%s/%s' % (h[:12], r.choice(['a.png', 'b c.txt', 'ü.pdf']))
            if r.random() < .9: put(home, 'chats/' + p, b, r)
            m['attachments'] = [{'name': p.split('/')[-1], 'media_type': r.choice(['image/png', 'text/plain', None]), 'size': len(b), 'sha256': h if r.random() < .85 else '0' * 64, 'path': p if r.random() < .9 else r.choice(['../x', '/etc/hosts', 'gone'])}]
        return m
    for n in range(r.randrange(1, 7)):
        kind = r.choice(['chat', 'chat', 'cron', 'subagent', 'odd', None]); i = 's%d' % n
        rec = {'id': i, 'title': r.choice([None, 'Garden', text(r)]), 'kind': kind, 'source': r.choice(['telegram', 'cli', None]), 'with': r.choice([None, 'Ann']), 'model': r.choice(['m', None]), 'started_at': r.choice(['2026-10-01T09:00:00Z', '2026-10-0%dT09:00:00Z' % r.randint(1, 9), None]), 'ended_at': r.choice(['2026-10-01T10:00:00Z', None]), 'sessions': [i, i + 'b'][:r.randint(0, 2)]}
        if r.random() < .1: del rec['sessions']
        ms = [msg(k) for k in range(r.choice([0, 1, 3, 8]))]; f = 'chats/sessions/%s.json' % i if kind in ('chat', 'odd', None) else 'chats/runs/%s-2026-10.json' % kind
        index.append({**rec, 'file': f if r.random() < .95 else r.choice(['../x.json', 'chats/gone.json', None]), 'messages': len(ms)})
        if 'runs' in f: runs.setdefault(f, {})[i] = {**rec, 'messages': ms}
        else: put(home, f, json.dumps({**rec, 'messages': ms}, ensure_ascii=r.random() < .5), r)
    for f, c in runs.items(): put(home, f, json.dumps({'format': 'x', 'conversations': c}), r)
    put(home, 'chats/index.json', json.dumps({'format': 'finite-chat-archive/1' if r.random() < .95 else 'other/2', 'conversations': index, 'more': [1]}), r)


def make(home, r, looks=False):
    """A made-up home at `home`; the layout it is read through."""
    os.makedirs(home); k = r.random(); nasty = r.random(); layout = 'hermes'
    if k < .3:
        shutil.copytree(OLD, home, dirs_exist_ok=True); layout = OLD + '.layout.json'; h, work, managed = 'agent/hermes-home/', 'workspace/', 'agent/managed-skills/finite/current'
        for d, _, fs in os.walk(home):
            for f in fs: os.utime(os.path.join(d, f), (NOW - 86400 * r.randrange(1, 9),) * 2)
    else:
        h, work, managed = '', r.choice(['', 'work/']), None
        if k > .55:
            h, work, managed = r.choice(['', 'home/', 'agent/h/']), r.choice(['work/', 'w/files/', '']), r.choice([None, 'managed'])
            v = {'format': 'fragment-home-layout/1', 'name': r.choice(['mine', 'ünï "x"']), 'hermes_home': h.rstrip('/') or '.'}
            if r.random() < .9: v['work'] = work.rstrip('/') or '.'
            if r.random() < .3: v['config'] = h + 'config.public.yaml'
            if managed: v['managed_skills'] = managed
            if r.random() < .4: v['parts'] = {'sites': work + 'site', 'brains': 'brains'}
            if r.random() < .6: v['secret'] = r.sample(['**/*.csv', 'docs/**', '**/{a,b}*', work + 'photos/*', '**/[!a-m]*.txt', '**/pairing/*', '?/x', '**', '*'], r.randrange(1, 4)) if r.random() < .95 else ['{a', '']
            if r.random() < .6: v['attention'] = r.sample(['fsite', 'FBRAIN', '/data/workspace', 'finite.site', 'ünï', 'e'], r.randrange(1, 4))
            if r.random() < .08: v[r.choice(['format', 'hermes_home', 'extra', 'work'])] = r.choice(['other', '/abs', '../up', 'a//b', ''])
            layout = home + '.layout.json'; open(layout, 'w').write(json.dumps(v))
    for _ in range(r.choice([0, 3, 12, 40])):
        d = r.choice(DIRS + ['', '', '']); n = r.choice(NAMES + NASTY * (nasty < .08)); put(home, work + (d + '/' if d else '') + n, r.choice([2 << 20, 101 << 20, 6 << 30, 5 << 30] if looks else [2 << 20, 9 << 20]) if n.endswith(('.mp4', '.JPG', '.csv')) and r.random() < BIG else body(r, n), r)
    if r.random() < .8: put(home, h + 'SOUL.md', text(r), r)
    for n in ('MEMORY.md', 'USER.md', '.hidden', 'a.lock', 'sub/x.md'):
        if r.random() < .5: put(home, h + 'memories/' + n, r.choice(['\n§\n', '\n § \n', '§']).join(text(r) for _ in range(r.randrange(0, 5))), r)
    if r.random() < .7: put(home, h + r.choice(['config.yaml', 'config.yaml', 'config.public.yaml']), config(r), r)
    if r.random() < .7:
        js = [job(r, n) for n in range(r.choice([0, 1, 4, 12, 70]))]
        put(home, h + 'cron/jobs.json', json.dumps(r.choice([{'jobs': js}, {'jobs': js}, js, {str(n): j for n, j in enumerate(js)}])) if r.random() < .95 else 'x{', r)
    if r.random() < .8: skills(home, h, managed, r)
    if r.random() < .1: put(home, h + 'memory_store.db', b'x' * 40, r)
    files = []
    for _ in range(r.choice([0, 2, 5])):
        n = r.choice(['a.png', 'b c.pdf', 'voice.ogg', 'ü.txt', 'server.key', 'empty.txt', 'photo_%s.jpg' % r.randrange(99)]); where = r.choice(['agent/attachments/%s/' % hashlib.sha256(n.encode()).hexdigest(), work, work + 'docs/', h + 'cache/images/', h + 'image_cache/'])
        put(home, where + n, b'' if n == 'empty.txt' else body(r, n), r); files.append(r.choice(['/data/', '/data/', '/opt/data/', '/root/.hermes/', '~/']) + where + n)
    if r.random() < .3: files.append('/data/gone/never.png')
    if r.random() < .8: database(home + '/' + h + 'state.db', r, files)
    if os.environ.get('HURT') and os.path.exists(home + '/' + h + 'state.db'): hurt(home + '/' + h + 'state.db', r)
    if r.random() < .15: export(home, r)
    if r.random() < .15:
        try: os.symlink(r.choice(['SOUL.md', '/etc/hosts', 'nowhere', '.']), home + '/' + work + 'link.md')
        except OSError: pass
    if r.random() < .05:
        try: os.mkfifo(home + '/' + work + 'pipe')
        except OSError: pass
    return layout, h, work, files


def zipped(home, to, r):
    z = zipfile.ZipFile(to, 'w', r.choice([zipfile.ZIP_STORED, zipfile.ZIP_DEFLATED]), strict_timestamps=False); top = r.choice(['', '', '', 'home/'])
    for d, ds, fs in os.walk(home):
        ds.sort()
        for f in sorted(fs):
            p = os.path.join(d, f)
            if os.path.islink(p) or not os.path.isfile(p) or os.path.getsize(p) > 3 << 20: continue
            z.write(p, top + os.path.relpath(p, home))
    if r.random() < .015: z.writestr('../out.md', 'x')
    if r.random() < .015: z.writestr('/abs.md', 'x')
    if r.random() < .015: z.writestr('a//b.md', 'x')
    z.close()


class Quiet(ThreadingHTTPServer):
    daemon_threads = True
    def handle_error(self, *a): pass


class Host(BaseHTTPRequestHandler):
    """The platform before the fakes: it answers the list and the making of
    an archive itself, sends the rest on, and writes down what was asked."""
    protocol_version = 'HTTP/1.1'
    def log_message(self, *a): pass
    def act(self):
        s = self.server; n = int(self.headers.get('content-length') or 0); body = self.rfile.read(n)
        if self.headers.get('transfer-encoding') == 'chunked':
            while (size := int(self.rfile.readline().split(b';')[0], 16)): body += self.rfile.read(size); self.rfile.readline()
            self.rfile.readline()
        said = clean(body.decode('latin1'), *s.names); s.asked.append([self.command, self.path, said if len(said) < 400 else hashlib.sha256(said.encode()).hexdigest() + said[:300]]); kind = 'application/json'
        if self.path == '/api/fragments':
            if self.command == 'POST': s.rows.append({'name': CHATS, 'role': 'owner', 'kind': 'sessions'}); st, out = 200, json.dumps({'name': CHATS, 'npub': 'n', 'owner': 'o', 'visibility': 'members', 'viewToken': 'v', 'inboxToken': 'i', 'repo': 'r', 'canonical': 'c'}).encode()
            else: st, out = 200, json.dumps({'fragments': s.rows, **s.limits}).encode()
        else:
            try: a = urllib.request.urlopen(urllib.request.Request(s.to + self.path, method=self.command, data=body if n or body else None, headers={k: v for k, v in self.headers.items() if k.lower() not in ('host', 'connection', 'content-length', 'transfer-encoding')}))
            except urllib.error.HTTPError as e: a = e
            st, out, kind = a.status if hasattr(a, 'status') else a.code, a.read(), a.headers.get('content-type') or kind
            if self.command == 'HEAD': self.send_response(st); [self.send_header(k, v) for k, v in a.headers.items() if k.lower() not in ('connection', 'date')]; self.end_headers(); return
        self.send_response(st); more = getattr(locals().get('a'), 'headers', None) or {}; [self.send_header(k, v) for k, v in more.items() if k.lower() not in ('connection', 'date', 'content-length', 'content-type', 'transfer-encoding')]; self.send_header('content-type', kind); self.send_header('content-length', str(len(out))); self.end_headers(); self.wfile.write(out)
    do_GET = do_POST = do_PUT = do_DELETE = do_HEAD = do_PATCH = act


class Stand:
    def __init__(me): me.p = subprocess.Popen([STAND], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True); me.lock = threading.Lock()
    def ask(me, **v):
        with me.lock: me.p.stdin.write(json.dumps(v) + '\n'); me.p.stdin.flush(); return json.loads(me.p.stdout.readline())


def tree(root):
    out = {}
    for d, _, fs in os.walk(root):
        for f in fs + ['']:
            p = os.path.join(d, f); out[os.path.relpath(p, root)] = (oct(os.lstat(p).st_mode & 0o7777), (os.readlink(p) if os.path.islink(p) else ('%d bytes' % os.path.getsize(p) if os.path.getsize(p) > 4 << 20 else open(p, 'rb').read()) if os.path.isfile(p) else 'no regular file') if f else None)
    return out


def clean(s, *names):
    for a, b in names: s = s.replace(a, b)
    s = re.sub(r'\b20\d\d-\d\d-\d\dT\d\d:\d\d:\d\d(\.\d+)?Z(?=<now>)', '<t>', s)
    # serde's words for a value of another shape, and the name of a Rust type
    s = re.sub(r'(?:not a fragment_proto::\w+|not what was asked for): ', 'not: ', s); s = re.sub(r'(invalid type|missing field|unknown variant|unknown field|invalid value|invalid length|duplicate field)[^\n"]*', '<serde>', s)
    s = re.sub(r'(is no layout: [^"]*?)(, expected one of `format`[^"]*?)?( at line \d+ column \d+)', r'\1', s)
    s = re.sub(r'(?<=\.fragment-)[0-9a-f]{16}|\b[0-9a-f]{32}\b|(?<=spool-)\w+', '<id>', re.sub(r'http://127\.0\.0\.1:\d+', '<host>', s))
    s = re.sub(r'(?<=fragment-session-import-)\d+-[0-9a-f]{16}|(?<=scratch-)[0-9a-f]{16}', '<id>', s)
    return re.sub(r'\(\d+ms \[', '(<ms> [', s)


def commits(url, repo):
    try:
        q = urllib.request.Request('%s/api/repos/%s/commits?branch=main' % (url, repo['url']), headers={'authorization': 'Bearer ' + repo['read']}); v = json.load(urllib.request.urlopen(q))
        return [c.get('message') for c in v.get('commits', [])]
    except Exception as e: return [str(e)]


def plan(r, home, layout, h, work, files, base, looks):
    """The command lines of one case, `@OUT@` a folder of the run's own."""
    src = home
    if r.random() < .3: zipped(home, base + '/home.zip', r); src = base + '/home.zip'
    elif r.random() < .15: zipped(home, base + '/home.zip', r); src = 'stage:move1'
    lay = [] if layout == 'hermes' and r.random() < .7 else ['--layout', layout]; out = []
    kinds = ['survey', 'plan'] if looks else ONLY or ['survey', 'plan', 'files', 'store', 'extract', 'import', 'import']
    for _ in range(r.choice([1, 1, 2])):
        k = r.choice(kinds)
        if k == 'survey': a = ['home', 'survey', src] + lay
        elif k in ('plan', 'files'): a = ['home', 'files', src, '--into', INTO] + lay + (['--plan'] if k == 'plan' else [])
        elif k == 'store': a = ['home', 'files', src, '--into', INTO, '--store', STORE, '--notes', '@OUT@/notes'] + lay
        elif k == 'extract': a = ['home', 'extract', src] + [r.choice([h + 'SOUL.md', h + 'skills', work + 'docs/', work.rstrip('/') or '.', h + 'memories/', h + 'cron', h + 'config.yaml'] * 3 + ['gone', '../x', '', '/', work + '.env']) for _ in range(r.choice([1, 2, 3]))] + ['--to', '@OUT@/' + r.choice(['to', 'a/b'])] + lay
        else: a = ['session', 'import', r.choice([src, src, src, home + '/' + h + 'state.db', home + '/chats', home])] + (lay if r.random() < .8 else []) + [x for _ in range(r.choice([0, 0, 0, 1, 2])) for x in ('--kind', r.choice(['chat', 'cron', 'subagent', 'files'] * 5 + ['odd']))]
        out += [a] * r.choice([1, 1, 2]) if k in ('files', 'store', 'import', 'extract') else [a]
    if r.random() < .6: out = [x + ['--json'] for x in out]
    if r.random() < .05: out = [x + ['--verbose'] for x in out]
    return out


def run(program, side, base, lines, stand, setup, rows, limits, levers, case):
    me = '%s-%d-%s' % (base, os.getpid(), side); rid = '%s-%s' % (case, side); os.makedirs(me + '/work'); os.makedirs(me + '/tmp'); real = os.path.realpath(me); url = stand.ask(do='new', id=rid, **setup)['url']
    for d in ('/Library/Application Support', '/.config'):
        os.makedirs(me + d + '/fragment'); p = me + d + '/fragment/config.json'; json.dump({'secret_key': SECRET}, open(p, 'w')); os.chmod(p, 0o600)
    names = [(real, '~'), (me, '~'), (os.path.realpath(base), '%'), (base, '%')]; got = []
    host = Quiet(('127.0.0.1', 0), Host); host.to, host.names, host.rows, host.limits = url, names, [dict(x) for x in rows], limits; threading.Thread(target=host.serve_forever, daemon=True).start(); real_url, url = url, 'http://127.0.0.1:%d' % host.server_port
    try:
        for n, a in enumerate(lines):
            for l in levers.get(n, []): stand.ask(do='lever', id=rid, **l)
            e = {'HOME': me, 'PATH': '/nowhere', 'TMPDIR': me + '/tmp', 'FRAGMENT_HOST': url, 'TZ': 'UTC', **ENV.get(case, {})}; t = time.time(); host.asked = []
            try: p = subprocess.run([program] + [x.replace('@OUT@', me + '/work') for x in a], cwd=me + '/work', env=e, input=b'', capture_output=True, timeout=120); st, so, se = p.returncode, p.stdout, p.stderr
            except subprocess.TimeoutExpired as x: st, so, se = 'timeout', x.stdout or b'', x.stderr or b''
            d = stand.ask(do='dump', id=rid, repos=[INTO, STORE, CHATS]); left = [x for x in os.listdir(me + '/tmp')]
            for v in d['repos'].values(): v['commits'] = commits(real_url, v); del v['url'], v['read']
            f = lambda b: clean(b.decode('utf8', 'backslashreplace'), *names)
            got.append({'status': st, 'stdout': f(so), 'stderr': f(se), 'asked': d.pop('asked'), 'called': sorted(host.asked), 'host': json.loads(clean(json.dumps(d))), 'files': {k: (m, b if b is None or isinstance(b, str) else f(b)) for k, (m, b) in tree(me + '/work').items()}, 'left': left, 's': time.time() - t})
        return got
    finally:
        stand.ask(do='end', id=rid); host.shutdown(); host.server_close()
        if not os.environ.get('KEEP'): shutil.rmtree(me, ignore_errors=True)


ENV = {}
BIG = float(os.environ.get('BIG', '.3'))
def case(n, stand):
    r = random.Random(n); base = tempfile.mkdtemp(prefix='homes%d-' % n, dir=ROOT); home = base + '/home'
    try:
        looks = r.random() < .25; layout, h, work, files = make(home, r, looks); lines = plan(r, home, layout, h, work, files, base, looks); fetched = any('stage:' in x or not '--plan' in l and 'files' in l for l in lines for x in l)
        setup = {'page': r.choice([2, 50]), 'repos': {}, 'describe': {INTO: ['members', 'app'], STORE: ['members', 'app']}, 'search': [CHATS] if r.random() < .5 else [], 'viewing': [], 'upload_max': r.choice([None, 1 << 20, 26214400, 26214400, 104857600, 104857600, 1 << 40]), 'omit': r.random() < .05}
        if r.random() < .95: setup['repos'][INTO] = {'fragment.json': '{"template":"files"}', **({'files/a.md': 'theirs'} if r.random() < .2 else {})}
        if r.random() < .95: setup['repos'][STORE] = {'fragment.json': '{"template":"storage"}'}
        setup['repos'][CHATS] = {'fragment.json': '{"template":"sessions"}'}
        if r.random() < .05: setup['viewing'] = [INTO]
        if any('stage:move1' in l for l in lines): setup['stages'] = {'move1': base + '/home.zip'}
        big = setup['upload_max']; limits = {} if big is None else {'limits': {'uploadMaxBytes': 268435456 if n % 9 == 0 else big, 'filesPerMessage': 8, **({} if setup['omit'] else {'storePartBytes': min(big, 26214400) if r.random() < .95 else r.choice([0, 1 << 41])})}}
        rows = [{'name': k, 'role': 'viewer' if k in setup['viewing'] else 'owner', 'kind': {INTO: r.choice(['app', 'app', 'app', 'chat']), STORE: 'app', CHATS: 'sessions'}[k]} for k in setup['repos'] if k != CHATS or r.random() < .7] + [{'name': 'other--k3x9', 'role': 'editor', 'kind': 'sessions'}]
        if n % 9 == 0: ENV[n] = {'FRAGMENT_AS_AGENT': 'juniper--k3x9', **({'FRAGMENT_FOR': 'npub1' + 'q' * 58} if r.random() < .5 else {}), 'HERMES_HOME': home + '/' + h}
        levers = {}
        if r.random() < .2: levers[r.randrange(len(lines))] = [r.choice([{'lever': 'sabotage', 'n': r.choice([1, 2])}, {'lever': 'fail_commits', 'n': 1}, {'lever': 'fail_reads', 'n': 1}, {'lever': 'fail_blobs', 'n': r.choice([1, 9])}, {'lever': 'fail_copies', 'worked': r.choice([0, 1, 3]), 'n': r.choice([1, 50])}, {'lever': 'drop_answers', 'repo': CHATS, 'n': 1}])]
        # SQLite leaves these two beside a database it read: the second program is to find the home as the first did
        sides = [os.path.join(d, f) for d, _, fs in os.walk(home) for f in fs if f.endswith('.db') for f in (f + '-wal', f + '-shm')]; new = [f for f in sides if not os.path.lexists(f)]
        a = run(RUST, 'rust', base, lines, stand, setup, rows, limits, levers, n)
        for f in new:
            if os.path.lexists(f): os.remove(f)
        b = run(BLOOD, 'blood', base, lines, stand, setup, rows, limits, levers, n)
        return n, lines, levers, a, b
    finally:
        if not os.environ.get('KEEP'): shutil.rmtree(base, ignore_errors=True)


def main():
    lock = threading.Lock(); stands = [Stand() for _ in range(WORKERS)]; count, by = {}, {}; ts = [0, 0]
    def go(n):
        with lock: s = stands.pop()
        try: return case(n, s)
        except Exception as e:
            import traceback; return n, [traceback.format_exc()], {}, None, None
        finally:
            with lock: stands.append(s)
    with ThreadPoolExecutor(WORKERS) as pool:
        for n, lines, levers, a, b in pool.map(go, range(SEED, SEED + COUNT)):
            if a is None: print('BROKE', n, lines[0]); count['broke'] = count.get('broke', 0) + 1; continue
            for i, (x, y) in enumerate(zip(a, b)):
                ts[0] += x.pop('s'); ts[1] += y.pop('s'); what = ' '.join(lines[i][:2]) + (' --plan' if '--plan' in lines[i] else ' --store' if '--store' in lines[i] else '') + (' ok' if x['status'] == 0 else ' ill'); same = x == y
                w = by.setdefault(what, [0, 0]); w[0] += same; w[1] += 1
                if os.environ.get('SHOW'): print(n, i, ' '.join(lines[i]).replace(ROOT, '')[:150], x['status'], (x['stderr'] or x['stdout'])[:160].replace('\n', ' | '))
                if same: continue
                print('== %d.%d %s %s' % (n, i, ' '.join(lines[i]).replace(ROOT, '')[:200], levers.get(i, '')))
                for k in x:
                    if x[k] == y[k]: continue
                    p, q = (v[k] if k in ('stdout', 'stderr', 'status') else json.dumps(v[k], ensure_ascii=False, sort_keys=True) for v in (x, y)); p, q = str(p), str(q)
                    at = next((j for j, (c, d) in enumerate(zip(p, q)) if c != d), min(len(p), len(q))); lo = max(0, at - 90)
                    print('  %s\n    rust  …%s\n    blood …%s' % (k, p[lo:at + 170].replace('\n', '⏎'), q[lo:at + 170].replace('\n', '⏎')))
                break
    print({k: '%d/%d' % tuple(v) for k, v in sorted(by.items())}, count or '', 'seconds rust %.1f blood %.1f' % tuple(ts))


main()
