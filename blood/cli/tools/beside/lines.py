"""Command lines a person or an agent would type, for run.py: {a|b} is one
of them, [x] is there half the time, and @ first runs it as an agent's. The random ones it makes from the
parser's spec seldom get past a check of two arguments together."""
import re, shlex

LINES = r'''
ask {todo--k3x9|notes--b7qp|npub1me} "a question" [--chat {notes--b7qp|garden.paul}] [--id q1] [--return-to {notes--b7qp|todo}]
ask todo--k3x9 again --chat notes--b7qp --wait=1
export [--out {here|site}]
export
@ awake ["a long build"] --for {10m|2h|90}
@ awake --end
@ awake
quote {gpt-5|elevenlabs:character|claude-opus-4-5} [{5|3x}] [{100in|7in} 20out] [exa:search]
quote
search {words|"two words"} --in {notes--b7qp|todo--k3x9,notes--b7qp|garden.paul} [--limit {5|50}] [--mode {hybrid|lexical|semantic}] [--field kind=chat] [--after 2026-01-02T03:04:05Z] [--before 2026-12-24T00:00:00+02:00]
search words --all
rename {todo--k3x9|notes--b7qp|garden.paul} {"A new name"|ünï|""}
icon generate {todo--k3x9|garden.paul} [--hint "a tree"]
icon set todo--k3x9 {in.png|in.json}
members role {todo--k3x9|garden.paul} {paul@example.com|npub1me} {viewer|editor}
members add {todo--k3x9|garden.paul} {paul@example.com|npub1me|brain--9x2k} [--role {viewer|editor}]
members rm {todo--k3x9|garden.paul} {paul@example.com|npub1me}
members list {todo--k3x9|garden.paul}
invite revoke todo--k3x9 paul@example.com
invites
invites {accept|decline} {todo--k3x9|notes--b7qp|garden.paul}
keys list
keys revoke {npub1me|1111111111111111111111111111111111111111111111111111111111111111} 
keys rotate
schedule add {todo--k3x9|garden.paul} --cron {"0 9 * * *"|"*/15 * * * mon-fri"} --channel tasks --record {'{"b":1,"a":2}'|'[1]'} [--when-op pending --when-field n [--when-input '{"q":1}']]
schedule add brain--9x2k --cron "0 9 * * *" --routine "sum it up" [--chat notes--b7qp]
schedule add brain--9x2k --cron "0 9 * * *" --routine "sum it up" --new-chat "Morning"
schedule edit {todo--k3x9|garden.paul} {0|1|2|7} [--cron "0 8 * * *"] [--channel tasks] [--record '{"a":2}']
schedule edit {todo--k3x9|garden.paul} {0|1|2|7} {--home|--routine other|--new-chat Evening|--chat notes--b7qp}
schedule list {todo--k3x9|garden.paul}
schedule {fire|rm|pause|resume} {todo--k3x9|garden.paul} {0|1|2|7}
operator key {new.key|op.key}
operator wipe {npub1me|paul@example.com} {--dry-run|--yes} --key-file op.key
operator reach --key-file op.key
operator people [--q pa] [--after abc] --key-file op.key
operator person {npub1me|paul@example.com} --key-file op.key
operator pin npub1me {default|v12} --key-file op.key
operator simplex-move npub1me todo--k3x9 {--dry-run|--yes|--back} --key-file op.key
operator start-from npub1me 3 --key-file op.key
operator orgs [--after abc] --key-file op.key
operator comp paul@example.com [--kind {seat|always-on}] [--org org-0123456789abcdef] --key-file op.key
operator uncomp seat1 --key-file op.key
operator trials [--name Camp] --key-file op.key
operator trials --send t1 --to paul@example.com --key-file op.key
operator health --key-file op.key
operator wake {Fragment|Registry} ids.txt --key-file op.key
operator log [--before 7] --key-file op.key
operator notify --title News [--body "two words"] --key-file op.key
operator notifications --key-file op.key
operator unnotify n1 --key-file op.key
operator credit org-0123456789abcdef {25|1.5} --why camp --id c1 --key-file op.key
operator budget org-0123456789abcdef {25|0} [--id b1] --key-file op.key
operator payer org-0123456789abcdef {npub1me|paul@example.com} [--id p1] --key-file op.key
operator moves [--withdrawn] --key-file op.key
operator {include|retry|restart-old|retire} old1 --key-file op.key
operator withdraw old1 --why "asked to stay" --key-file op.key
vault set github {--agent todo--k3x9|--app todo--k3x9=GITHUB_TOKEN} --to api.github.com {--header authorization --format "Bearer {}"|--query key|--basic password}
vault set github --agent todo--k3x9 --to api.github.com --header authorization --keep-value
vault set nostr --agent todo--k3x9 --to relay.example.com --sign nip98
vault set mail --app todo--k3x9=MAIL --connection google [--account a1]
vault rm github
@ vault ask {github|x} --why "to push" [--to api.github.com] [--no-wait] [--replace]
@ vault wait 0123456789abcdef0123456789abcdef
vault
gardener status notes--b7qp
gardener set notes--b7qp [--cadence {off|hourly|daily|weekly}] [--agent todo--k3x9] [--digest-chat garden.paul] [--quiet]
gardener run notes--b7qp
ledger
ledger grant npub1me 5 --why camp [--id g1]
cap {todo--k3x9|garden.paul} {5|default|0.25}
visibility {todo--k3x9|garden.paul} [{link|members|public}]
write todo--k3x9 site/index.html {--text "<h1>two</h1>"|--from in.json|--from -} [--message "a note"]
write todo--k3x9 index.html gone.html --dir site
write todo--k3x9 index.html --dir site
read todo--k3x9 site/index.html
agent [todo--k3x9] {--name Juniper|--picture in.png|--no-picture}
agent todo--k3x9
blob put todo--k3x9 {in.png|in.json}
post todo--k3x9 tasks --body {'{"b":1,"a":2}'|'"x"'|-} [--id p1]
channel todo--k3x9
channel todo--k3x9 chat [--after 5]
call todo--k3x9 add --input {'{"b":1,"a":2}'|@in.json|-} [--id c1]
runs todo--k3x9 [7]
replay todo--k3x9 {7|--held}
events {todo--k3x9|garden.paul} [--since 5]
@ ask {notes--b7qp|brain--9x2k} "a question" [--chat garden.paul] [--return-to garden.paul]
secret set todo--k3x9 GITHUB_TOKEN
secret rm todo--k3x9 GITHUB_TOKEN
grant {add|rm} todo--k3x9 notes--b7qp add
create todo --template {todo|chat|notes|nope} [--title "To do"] [--visibility {link|members|public}]
new made [--template {todo|chat|slides|nope}]
new site
login [--force] [--no-browser] [--no-wait]
whoami
host [http://127.0.0.1:9]
access
list [--archived]
comment list todo--k3x9
comment add todo--k3x9 "a comment" [--page index.html]
comment reply todo--k3x9 1 "an answer"
open todo--k3x9
preview todo--k3x9 site
sync {todo--k3x9|garden.paul|notes--b7qp} [--dir {site|none|in.json}] [--mode {push|pull|mirror|both}] [--prune] [--live] [--apply-mass-delete]
verify {todo--k3x9|garden.paul} [--dir site] [--page {a.md|/a.md|../a.md}] [--from in.json]
checkouts --dir {.|site|none}
offload {in.png|site|none|.} [--into {todo--k3x9|garden.paul}] [--back]
offload --back {in.png.offloaded.md|in.png}
mcp [{todo--k3x9|garden.paul}] [--write]
connection accounts {linear|google|""}
connection call {linear|google} {GET|POST|TRACE} {https://127.0.0.1:1/x|"no url"} [--param a=1] [--body {'{"a":1}'|@in.json|-|no}] [--header "X-A: 1"] [--out got] [--account work]
init {made|"A b"|todo--k3x9} [--template {todo|chat|slides|nope}] [--title "To do"]
deploy {todo--k3x9|garden.paul|notes--b7qp} [--dir {site|none}] [--note {"what changed"|""}]
drafts {todo--k3x9|garden.paul}
rollback {todo--k3x9|garden.paul} [--to {0123456789abcdef0123456789abcdef01234567|HEAD|""}]
read todo--k3x9 {a.md|../a.md|""}
write todo--k3x9 a.md [--from in.json] [--text "words"] [--message "why"]
home survey {.|site|none} [--layout {hermes|openclaw|other}]
home files {.|site|none} --into {todo--k3x9|garden.paul} [--store notes--b7qp] [--notes notes--b7qp] [--plan]
home extract . {site/index.html|none} --to {out|site}
session import {.|in.json|none} --kind {hermes|claude|codex|openclaw}
help [{sync|members|quote|nope}]
'''.strip().splitlines()


def typed(r, me, only):
    s = r.choice([l for l in LINES if any(l.lstrip('@ ').startswith(' '.join(o)) for o in only)] if only else LINES)
    while True:
        # the innermost first: an optional part may hold a choice, or another
        m = re.search(r"\[([^\[\]]*)\](?=\s|\]|$)", re.sub(r"'[^']*'", lambda q: '_' * len(q[0]), s))
        if not m: break
        s = s[:m.start()] + (s[m.start() + 1:m.end() - 1] if r.random() < .5 else '') + s[m.end():]
    def pick(m): return r.choice(re.split(r"\|(?=(?:[^']*'[^']*')*[^']*$)", m[1]))
    s = re.sub(r"\{((?:'[^']*'|\"[^\"]*\"|[^{}'\"]|\{\})*)\}(?=\s|$)", pick, s)
    return [me if w == 'npub1me' else w for w in shlex.split(s)]
