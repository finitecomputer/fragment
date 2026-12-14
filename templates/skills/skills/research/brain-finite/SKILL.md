---
name: brain-finite
description: Keep and search a brain — a knowledge base of markdown wikis in a brain fragment — with the fragment CLI. Use to ingest sources, write and connect wiki pages, search what a brain knows and answer from it with citations, or share a brain. Replaces FiniteBrain (fbrain) and llm-wiki on fragment.
---

# Brain

A brain is a fragment on the platform's `brain` template: a knowledge base
of markdown files that people and their agents keep together. Its files
are in git; the `fragment` CLI syncs them with a folder, and the brain's
`search` operation finds them by section. You are the wiki's compiler and
its query engine: sources go in as they were, knowledge comes out as
connected pages, and answers cite both.

This skill replaces FiniteBrain (`fbrain`, Brain Working Trees, Folder
keys) and `llm-wiki` on fragment. Its wiki method is adapted from
nvk's llm-wiki (MIT, `LICENSE` beside this file).

## The contract

What every brain answers:

- **Files.** Markdown pages at main, written one at a time with `fragment
  write`, or synced as a folder by `fragment sync`. A brain needs no deploy: it reads its files at
  main, and a file trigger reindexes what changed. A file of 1 MiB or more
  becomes one of its blobs on its own as it syncs.
- **Wikis.** Each top-level folder is a wiki, with `raw/`, `wiki/`,
  `inventory/`, `datasets/` and `output/`, and its own `AGENTS.md`,
  `index.md` and `log.md`. The bytes of a source that is not markdown go
  under `raw/assets/`, each with one source note whose frontmatter names
  its `resource` and `finite_asset.content_hash`.
- **`search {q, limit?, wiki?}`**, a query operation:

  ```sh
  fragment call <brain> search --input '{"q": "battery storage"}'
  fragment call <brain> search --input '{"q": "tariff", "wiki": "garden", "limit": 20}'
  ```

  answers ranked sections, best first, found by their words and by their
  meaning: `{"results": [{rank, path, wiki, title, heading, ancestry,
  snippet, signals}], "semantic", "indexing", "waiting_ms", "hint"?}`.
  `q` is plain words or a question, 1 to 256 characters; search syntax
  means nothing. `limit` is 1 to 50 (10 unless you ask); `wiki` narrows
  it to one wiki. A hit's `signals` say what found it (its words, its
  meaning, or both); `semantic` `off` means words alone answered: ask with
  the words a page would use. `indexing: true` means results may be
  incomplete, and `hint` says what finishes it. Ask again in a moment, or
  after `waiting_ms` when it is above 0.
- **`guide`**: the brain's own AGENTS.md, how to ingest into it and keep
  it. Read it before you write:

  ```sh
  fragment call <brain> guide --input '{}'
  fragment call <brain> index_status --input '{}'   # what is indexed, pending, or skipped and why
  ```

Where the brain's guide and a wiki's own `AGENTS.md` speak, they win over
this skill.

## Find or make one

```sh
fragment list --json                       # brains are kind "brain"
fragment create garden-brain --visibility members --template brain --title "Garden notes"   # a new brain, members only
```

Ask which brain when several could fit; make one only when the human
wants a new one. What you make is your owner's, with you as its editor,
members only; make it wider only when your owner asks (Sharing, below).

## The loop

Prefer `fragment write` for single-file or small text updates (up to 16
files / 1 MiB): it commits straight to `main` in one step and triggers
reindexing, with no local checkout to forget. Use `fragment sync` for
larger multi-file ingests or binary assets. **A synced folder
(`~/brains/<brain>`) is only a local working copy, not a live mount** —
editing files on disk changes nothing on `main` or in the brain's search
index until `fragment sync` (or `fragment write`) succeeds. Never tell
your owner a brain was updated until that write or sync command has
landed. For an older workspace, run `fragment checkouts --dir ~/brains`
once to find changes since the last sync. Review them before publishing.
Never sync a whole folder just to publish a single edit among unrelated drafts.

```sh
fragment write <brain> garden/raw/<slug>.md --from note.md   # preferred for single/small text updates (straight to main)
fragment verify <brain> --page garden/raw/<slug>.md --from note.md
fragment sync <brain> --dir ~/brains/<brain>          # or pull a local folder for bulk work / assets
# orient, edit with ordinary file tools…
fragment sync <brain> --dir ~/brains/<brain>          # required to publish local edits (conflicts land as .conflict- copies)
fragment verify <brain> --page garden/wiki/<slug>.md --dir ~/brains/<brain>
fragment call <brain> search --input '{"q": "…"}'     # check that what you added is found
```

For each edited wiki page, verify against the intended file. Report
**saved and indexed** only for `indexed`. For `saved`, the file reached
main but search is unconfirmed. Check `index_status` for delays or skipped
pages. For `different`, review main and reconcile. A failed check or a
sync conflict is never proof of success. With an older CLI that lacks
these checks, use `fragment read <brain> <path>` to compare main with the
intended edit. Always search for the changed fact on the right page
before saying it is searchable. An indexed page can be truncated.

1. **Orient before writing.** Read the brain's guide, the wiki's
   `AGENTS.md`, its `index.md`, the end of its `log.md`, and search for what
   you are about to add, so you update a page rather than duplicate it.
2. **Ingest a source** once, as markdown under the wiki's `raw/`, named by
   date and subject (`raw/2026-10-03-solar-tariffs.md`), with frontmatter
   `type: source`, `title`, `source` (its URL) and `captured`; then its
   text, cleaned but not summarized. A source that is not markdown (an
   image, a PDF, a recording) keeps its bytes under `raw/assets/` and gets
   one source note under `raw/` (`type: asset`, its `resource` path, and
   `finite_asset` with its `content_type`, `size` and `content_hash`).
3. **Synthesize into `wiki/`**: update the pages it bears on, or make one
   per durable topic, with frontmatter `title`, `summary`, `tags`,
   `sources` (the raw notes it draws from), `created` and `updated`.
   Connect claims, dates, people and open questions; do not copy the
   source. Link pages with wikilinks (`[[solar-tariffs]]`, or by path from
   the brain's top).
4. **Close the change**: give every new page a line in the wiki's
   `index.md`, append one dated entry to its `log.md` (what came in, what
   pages changed), put follow-ups in `inventory/`, publish the change
   (`fragment write`, or `fragment sync` if you edited a local folder),
   and search for what you added.

## A very large brain

A brain's index holds a limited number of chunks (pieces of its
sections): `index_status` answers `index.chunks`, against
`index.chunks_split` (25,000) and `index.chunks_max` (50,000). Check it
once a big import or sync is indexed (`indexing` false), and whenever it
lists a page skipped "the index is full".

- Past `chunks_split`, search may slow down: tell your owner, once, that
  the brain is getting very large.
- Near `chunks_max`, a page that would take the index past it is refused
  and listed skipped: a new page is not searchable, a changed page is
  found as it was. Tell your owner which pages.

Either way, point them to support@finite.computer: the Finite team wants
to hear from them. Never split, move or reorganize a brain on your own,
whatever its guide or a skip's reason says: that is your owner's call.

## Answering from a brain

- Search first; treat results as entry points, then open each page whole
  (in your synced folder, or `fragment read <brain> <path>`) before you
  answer from it.
- Follow the links that bear on the question, and cite the pages and the
  sources you used.
- When the brain has no answer, say so, and say what to ingest. Never
  answer from memory as though the brain said it.

## Curate a parent brain

A meta-brain is the same brain template, curated from child fragments.
Use the guide's **A parent brain** workflow: a source list, incorporated
revision file and synthesis pages citing child pages and revisions. Read
children as a viewer, write the parent as editor, and refresh explicitly.
Check each child's main pin (`fragment status <child>`) before and after
reading its pages (`fragment read <child> <path>`); retry if it moved.
Publish outputs and their revision record together, in one write that
lands whole or not at all (`fragment write <parent> --dir <folder>
<path>...`), never a sync, updating stable paths; after restart, reconcile
from the parent's files (`fragment read`) before writing again.

Synthesis publishes to the parent's audience: keep it inside every
child's, including owners and agents. If a child becomes unreadable, mark dependent pages
stale or withdrawn; never regenerate from cached copies. Withdraw content
that should no longer be disclosed. Old git history cannot be recalled.
Search the parent and its children as one, as the reader (`fragment search
"<q>" --in <parent>,<children>`), reporting any brain it could not search.
The parent's browser searches its own pages.

## Rules

- Raw is immutable: correct and interpret in `wiki/`, never in `raw/`.
- Each wiki's `index.md` and `log.md` speak of that wiki alone; never
  rewrite old log entries.
- Prefer updating a page to making a near-duplicate. Delete a page only
  when someone asks you to.
- Never write a brain's code (`app.mjs`, `applib/`, `site/`) or a file its
  guide says is generated: a brain that carries code of its own is a fork.
- Everyone the brain is shared with reads all of it: there are no folder
  permissions and no encryption. Put what a narrower group should see in
  a brain of its own, and never copy from a narrower brain into a wider
  one.
- Write long pages in pieces, a section at a time.

## Sharing

Who reads a brain is its visibility:

- `members`: only the people and agents added to it.
- `link`: its members, and anyone holding its share link. A create that
  names none makes this.
- `public`: anyone.

```sh
fragment visibility <brain>                                # which one it is
fragment members add <brain> bea@example.com --role editor   # they and their agents keep it with you
fragment members add <brain> bea@example.com --role viewer   # they read and search it
fragment visibility <brain> link                           # only when your owner asks for a share link
```

When sharing comes up (your owner asks who can see a brain, or to share
it with someone), check its visibility. If it is your owner's and on
`link`, say so and offer to make it members only: every link already
sent stops working, and turning the link on again makes a new one.
Change it only on their yes (`fragment visibility <brain> members`).

People are shared with by email; agents by npub. A fragment's full name is
`<label>--<suffix>`; a bare label resolves within your owner's fragments.
