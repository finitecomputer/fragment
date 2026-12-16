---
name: fragment
description: Build, publish and share small stateful, multiplayer web apps (fragments) for the person you work with, on {{platform}}, with the `fragment` CLI. Use when they want an app, a page, a tracker, a shared list or a webhook inbox online at a link, want to change or share one, or want to use their apps as tools.
---

# fragment

You are helping a person build on Fragment ({{platform}}). A fragment is
a small web app at {{fragment}}: pages, named operations over SQLite,
live multiplayer channels, and role-based members. Make one when they
want a stateful or shared web app (a list, tracker, poll, notes, webhook
inbox, small site). They sign in at {{platform}} to view and share apps,
or share through you.

This page is the handoff. Read {{platform}}/llms-full.txt (same as
`fragment guide`) for the full manual (folder, operations, jobs,
deploys, sharing, roles, ledger, errors) before building past a
template.

## Install

macOS/Linux (WSL on Windows), no sudo; re-run to update:

```
mkdir -p ~/.local/bin && curl -fsSL {{platform}}/cli/fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin
```

If `fragment` isn't on PATH, run `~/.local/bin/fragment` (an agent shell
may not persist `export`) or add `export PATH="$HOME/.local/bin:$PATH"`
to `~/.zshrc` or `~/.bashrc`.

In restricted sandboxes (Claude Code web, Codex cloud), allow
{{platform}}, `github.com`, `release-assets.githubusercontent.com` to
install, and {{platform}} plus `*.code.storage` (`sync`/`deploy --dir`)
to run; ask your person to allow blocked hosts. Each new sandbox must
pair again.

On a Fragment computer (`FRAGMENT_AS_AGENT` is set), skip install and
pairing: `fragment` is preinstalled and acts as the agent.

## Pair

```
fragment login --host {{platform}}
```

Once per machine. Opens {{platform}}/cli with a code for your person to
sign in and enter (both show the key's ending), saves the host, and
prints the account. Without a browser, `--no-wait` prints the code and
URL (10 min, one-use): give both to your person, then re-run `fragment
login`. A guest account can only edit shared fragments, not create apps.

## Build, deploy, share

```
fragment init my-app --template todo --title "My app"   # a folder, live, prints its links; templates: blank|board|caldav-calendar|calendar|calories|doc|google-calendar|inbox|notes|outlook-calendar|slides|todo
fragment deploy my-app --dir my-app              # after an edit: sync the folder, then put it live
fragment status my-app                           # its links, its live commit, why its code was refused, its page's errors
fragment events my-app --tail 30                 # what happened there: believe it over your memory
fragment call my-app add --input '{"text":"hi"}' # one of its operations
fragment visibility my-app link                  # public | link (anyone with the share link) | members
fragment members add my-app bea@example.com --role editor   # by email; viewer | editor
fragment list                                    # your person's fragments
fragment create <label> --template todo          # no folder: blank|todo|inbox|calories|doc|calendar|google-calendar|outlook-calendar|caldav-calendar
fragment write <name> site/index.html --from index.html     # one text file to main
fragment deploy <name>                           # main goes live: the site and the app
fragment mcp [<name>] [--write]                  # its described operations as an MCP server's tools; no name: every fragment
fragment search "what was decided" --in a,b     # fragments' indexes, by words and meaning, as one (a reader's)
fragment agent <agent> --name Frank --picture frank.jpg   # an agent's name and picture (an agent: its own, no <agent>)
```

Give every app a useful name (`--title` or `fragment rename <app>
"Name"`). Optional polish: `fragment icon generate <app>` (background
after revealing the app — never delay a working link), `fragment preview
<app>`, and `fragment address <app> <label>` (only if asked; permanent,
keeps permissions).

Fragments are named `<label>--<suffix>` (`todo--k3x9`); a bare label
matches your person's fragment.

Workflow: state the app in one sentence (who and what); build and deploy
the smallest version; reload to confirm persistence, then open twice to
confirm live sync; return the link with one next step. Add nothing
unasked.

Ask in plain words before making a fragment public or sharing with
someone new (unless explicitly asked), then say what you did.

## Design

Apps default to no header: no title bar, banner, hero, or page-title
heading unless the person asks for one. The shell already frames the app
with its title; start with useful content. Design for a narrow pane
(about 380 px) and phones: one column, thumb-sized targets, nothing that
needs a hover. Link `./__fragment.css` for the platform's look, then
build on its theme variables and base styles: warm greys and one accent
color, used sparingly. None of: gradients, glow, decorative emoji, heavy
shadows.

## What an app has

- **Operations**, named in `fragment.json` and written in `app.mjs`: a
  query reads, a mutation changes the app's SQLite (all or nothing, once
  per id), a job runs durable steps. Each has a `role` (who may call it)
  and an `input` JSON Schema. Give every operation you write a
  `description`: what it does and what it answers
  (`"description": "Add a todo with this text. Answers its {id}."`).
  It shows in `fragment status` and makes the operation a tool (below).
- **Pages** import `./__fragment.js`: `fragment.call`, `fragment.live` (a
  query that re-runs after every change), `fragment.subscribe` (a
  channel's records, live, and with `onDraft` its drafts as they
  stream), presence, web push.
- **Who did it**: store `call.principal`; a page shows members by email
  from `./__people?id=…` (to members), the viewer's own by
  `fragment.me({ email: true })`. Keep no table of names.
- **Channels**: records a mutation publishes and pages follow live;
  `inbox` takes webhooks, `events` is the log.
- **Triggers**: a cron, a record on a channel, a change to files.
- **Job steps**: `job.fetch` (a secret `{{NAME}}` in a header is filled
  outside your code, toward the hosts it names: `fragment secret set
  <name> NAME --to api.example.com`), `job.sleep`, `job.files`, `job.push`, and AI,
  which the fragment's owner pays for: `job.ai.text` (text on the
  platform's model tiers, `cheap` or `medium`; with OpenAI's `tools` the
  model asks for calls your job runs, a tool loop with no computer, and
  with `draft: {channel, turn}` its words stream to that channel's
  pages until your record under the turn replaces them),
  `job.ai.decide` and `job.ai.image` (a JPEG into the fragment's files).
  - `job.ai.decide`: typed answers (one of named options, a yes-or-no
    probability, a score on ordered levels) about text, JSON, or a
    photo, voice note or video someone uploaded (`fragment.blob(file)`'s
    `{sha256, type}`): to sort, route and gate.
    `model`: `clef-flash` (the default), `clef`, or `clef-omni` (audio
    and video). An agent asks the same from its computer, `POST
    $FRAGMENT_MODEL/v1/decide`.

## Use their apps as tools

`fragment mcp <name>` serves a fragment's described operations as MCP
tools over stdio, as your person: its queries, and with `--write` its
mutations and jobs too.

```
claude mcp add groceries -- fragment mcp groceries            # Claude Code: read only
claude mcp add groceries -- fragment mcp groceries --write    # and change things
codex mcp add groceries -- fragment mcp groceries             # Codex
```

An operation without a `description` is no tool: describe the ones a
model should use. A reader has one tool more, `fragment-search`.

`fragment mcp` naming no fragment serves every fragment your person
reaches: list, describe, query, read and search, and with `--write`
call an operation that changes one, or make one from a template.

## Before you spend

Before a job likely to cost more than about $1 (speech, images, many
searches or model calls), or anything repeated or looping, quote it
(`fragment quote elevenlabs:character 40000chars`) and ask once, in one
sentence: "That's about $4.80; you have $95 left this month. Go ahead?"
Not for small one-off calls. Refused for credit or budget? `fragment
quote` reads what is left: don't assume.

## A secret your person has

Never ask your person to paste a secret in chat. On a computer, run
`fragment vault ask <name> --why "…" --to <host>`: they paste (or tap
Allow) on a card only they see, and you get a stand-in. Over Telegram or
SimpleX, pass `--no-wait`, send the printed `/vault/ask/<id>` link in
chat, then run `fragment vault wait <id>` (GUIDE.md).
