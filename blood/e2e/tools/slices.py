#!/usr/bin/env python3
"""The six slices: writes H/notes/e2e-slice-N.txt and prints the tables of
H/notes/e2e-slices.md, from a saved check (run in `blood/`):

    blood check e2e --all-errors > out.txt 2>&1; python3 e2e/tools/slices.py out.txt
"""
import re, sys, glob, os, collections

NOTES = os.path.expanduser('~/.local/share/fragment-blood/notes')
SLICES = [
    ('The harness, then the lanes the others call (`app`, `jobs`), the hosted runs last',
     'here debug api suite suite_node suite_git suite_cli browser local shapes store needs main apps_ranges waits package mod app jobs ai_tools blobs sync hosted'),
    ('The shell and the homes: `shell`, `moves`, private and platform agents, schedules',
     'shell moves private_agent home_places personal_history platform_agents schedules phone codestore'),
    ('Computers and the agents on them',
     'computers disks wipe awake dns box_connections box_engine_cut agent_own agent_sharing agent_app agent_smoke agent_ask agent_restart pipe_live checkout hermes import_release'),
    ('Chats, messengers, and the templates\' lanes',
     'chat chat_polish chat_seed telegram_settings simplex_settings simplex_setup simplex_door simplex_move slack public_inbox author isolation frames board brain brain_ingest brain_parent sessions notes doc doc_for embed slides'),
    ('People: signing in, sharing, members, keys and connections',
     'signin share credentials connections members delegation admin door passkeys templates faces icons identities idor levers mcp_connect vault orgs members_only native keys home'),
    ('Money, posts, sites, search and the database',
     'ledger billing trials seat_history governance box_prices finite_private posts site restart control plane deliver search search_across search_bench export limits migrations appfiles offload'),
]
NEED = {'Chrome': 'Chrome', 'LocalDocker': 'Docker', 'Computers': 'Docker (computers)', 'Doors': 'Docker (SimpleX)', 'Disks': 'celld (krun)',
        'RealAgent': 'real agent', 'Models': 'models', 'TwoSites': 'two sites'}


def group(p):
    k = re.sub(r'(_tests|_embeds)?\.blood$', '', p)
    return re.sub(r'^e2e/(lanes/)?', '', k).split('/')[0]


def needs(s):
    """What the file's sections name, as words; `partly`: what a section uses
    only where the run has it (`section_using`)."""
    found, partly = [], []
    for m in re.finditer(r's\.section(_by_name|_using)?\(([^\n]*)', s):
        lists = re.findall(r'\[([^\[\]]*)\]', m[2])
        for i, l in enumerate(lists[:2]):
            for n in re.findall(r'needs\.Need\.(\w+)', l):
                to = partly if m[1] == '_using' and i == 1 else found
                if n in NEED and NEED[n] not in to: to.append(NEED[n])
        if m[1] == '_by_name' and 'by name' not in found: found.insert(0, 'by name')
    more = [n for n in partly if n not in found]
    return ', '.join(found + (['partly ' + ', '.join(more)] if more else []))


def main():
    out = open(sys.argv[1]).read()
    refused = collections.Counter(m[1] for m in re.finditer(r'^\[(?!load)\w+\] (?:rejected|unsupported).*? at (e2e/[\w./-]+\.blood):\d+:\d+', out, re.M))
    files = collections.defaultdict(list)
    for p in glob.glob('e2e/**/*.blood', recursive=True): files[group(p)].append(p)
    named = [g for _, gs in SLICES for g in gs.split()]
    assert sorted(named) == sorted(files), (set(files) ^ set(named), [g for g in named if named.count(g) > 1])
    heads, bodies = [], []
    for i, (what, gs) in enumerate(SLICES, 1):
        rows, paths, total = [], [], [0, 0, 0]
        for g in gs.split():
            # the lane's own file, its splits, their tests, their texts
            for p in sorted(files[g], key=lambda p: ('_embeds' in p, '_tests' in p, p.count('/'), p)):
                s = open(p).read()
                r, t, l = refused[p], len(re.findall(r'(?m)^(?:@tag\([^)]*\) )*test "', s)), 0 if '_embeds' in p else s.count('\n')
                total = [a + b for a, b in zip(total, (r, t, l))]
                paths.append(p); rows.append(f'| {p} | {r} | {t or ""} | {l or ""} | {needs(s)} |')
        open(f'{NOTES}/e2e-slice-{i}.txt', 'w').write('\n'.join(paths) + '\n')
        r, t, l = total
        heads.append(f'| {i} | {what} | {len(paths)} | {r} | {t} | {l:,} | {r + t / 2 + l / 60:.0f} |')
        bodies.append(f'### Slice {i}: {what}\n\nPaths: [e2e-slice-{i}.txt]({NOTES}/e2e-slice-{i}.txt)\n\n| File | Refused | Tests | Lines | Needs |\n|---|---|---|---|---|\n' + '\n'.join(rows) + '\n')
    print('| Slice | What | Files | Refused | Tests | Lines | Weight |\n|---|---|---|---|---|---|---|\n' + '\n'.join(heads) + '\n\n' + '\n'.join(bodies), end='')


if __name__ == '__main__': main()
