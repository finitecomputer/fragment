// The brain's AGENTS.md: how an agent keeps a brain, listed as AGENTS.md
// among its files (the template's AGENTS.md, which its tests hold to this
// text) and answered by its guide operation (app.mjs; fragment call
// <brain> guide --input '{}').
// It is the release's (decision 40), so every brain reads the
// same one and it updates with the platform; a wiki's own AGENTS.md, in the
// brain's files, adds to it. Adapted from Finite Brain's wiki skill
// (llm-wiki-finite and finitebrain) to the fragment CLI. Commands are
// indented blocks, so the text holds no backtick and stays one template
// literal.
export const GUIDE = String.raw`# This brain

This fragment is a brain: a knowledge base of markdown files that people
and their agents keep together. Its files are in git; the fragment CLI
syncs them, and the brain's search operation finds them by section. This
guide is the platform's, the same in every brain; a wiki's own AGENTS.md
adds to it, and wins where they differ. Read it again any time:

    fragment call <brain> guide --input '{}'

## Layout

Each top-level folder is a wiki: one subject, area or project, with its
own index and log.

    <wiki>/
      AGENTS.md     optional: this wiki's own conventions
      index.md      the wiki's map: every durable page, a line each
      log.md        what changed, appended, never rewritten
      raw/          sources as captured, never edited after
      raw/<source>/ automated captures from chutes (e.g. email, slack, linear)
      raw/assets/   the bytes of sources that are not markdown
      wiki/         synthesized pages: the knowledge itself
      inventory/    open questions, source candidates, tasks, watch items
      datasets/     manifests, schemas, samples, query recipes
      output/       reports, plans, summaries and other deliverables

At the top level, fragment.json names its template, and index.md is
its front page: the platform's, unless the brain holds one of its own.
Each folder at the top level is a wiki.

## Working on a brain

For single-file or small text updates (up to 16 files / 1 MiB), prefer
fragment write: it commits straight to main in one step and triggers
reindexing, with no local folder to drift.

    fragment write <brain> <wiki>/wiki/<page>.md --from page.md
    fragment verify <brain> --page <wiki>/wiki/<page>.md --from page.md
    fragment write <brain> --dir <folder> <path>...

For bulk ingests, assets or wide multi-file work, sync a folder with the
brain, edit with ordinary file tools, and sync again. A synced folder is
only a local working copy, not a live mount: editing files on disk
changes nothing on main or in the brain's search index until fragment
sync (or fragment write) succeeds. Never tell anyone a brain was updated
until the write or sync command has landed. A brain needs no deploy: it
reads its files at main. Its title is its own: fragment rename <brain>
"<title>" renames it.

    fragment sync <brain> --dir ~/brains/<brain>
    fragment sync <brain> --dir ~/brains/<brain> --watch

For an older workspace, run fragment checkouts --dir ~/brains once.
Review any changes since the last sync. Keep unrelated drafts private.
For each wiki page you publish from a folder, check the intended bytes:

    fragment verify <brain> --page <wiki>/wiki/<page>.md --dir ~/brains/<brain>

Indexed means main and the search source match this file. Saved means
main matches but search is unconfirmed. If different, review main and
reconcile the changes. A failed check or sync conflict proves nothing.
On older CLIs without checkouts or verify --page, compare the intended
edit with fragment read <brain> <path> before reporting it saved.

Always search for the changed fact and check the matching page before
saying the fact is searchable. An indexed page can be truncated. Check
index_status for pending, skipped or partial pages.

Before writing, orient: this guide, the wiki's AGENTS.md, its index.md,
the end of its log.md, and a search for what you are about to add, so you
update a page rather than duplicate it.

## Ingest a source

1. Capture it once under the wiki's raw/, as markdown, named by date and
   subject (raw/2026-10-03-solar-tariffs.md), with frontmatter:

       ---
       type: source
       title: Solar tariffs in 2026
       source: https://example.com/article
       captured: 2026-10-03
       ---

   then its text, cleaned but not summarized. Raw is immutable: correct
   and interpret in wiki/, never in raw/.

2. A source that is not markdown (an image, a PDF, a recording) is an
   asset: put its bytes at raw/assets/<file> and give it one source note
   under raw/, whose resource names the file from the wiki's folder:

       ---
       type: asset
       title: Roof survey, south face
       resource: raw/assets/roof-survey.jpg
       description: The installer's photo survey.
       finite_asset:
         content_type: image/jpeg
         size: 2457600
         content_hash: sha256:<the file's SHA-256, hex>
       ---

   A file of 1 MiB or more is one of the brain's blobs: git holds a
   pointer and the bytes sit beside it. The CLI uploads them when it
   syncs, and the brain serves them at the file's path. Cite the note,
   not the bytes.

3. Synthesize into wiki/: update the pages it bears on, or make one per
   durable topic (wiki/solar-tariffs.md) with frontmatter title, summary,
   tags, sources (the raw notes it draws from), created and updated.
   Connect claims, dates, people and open questions; do not copy the
   source. Link pages with wikilinks by path from the brain's top
   ([[garden/wiki/solar-tariffs.md|Solar tariffs]]) or by file name
   ([[solar-tariffs]]).

4. Close the change: give every new page a line in index.md, append one
   entry to log.md (a dated heading, what was ingested, the pages it
   changed), put follow-ups in inventory/, publish the change (fragment
   write, or fragment sync if you edited a local folder), and search for
   what you added to see that it is found.

## Automated ingest (Chutes and Gardener)

External sources (email, Slack, Linear, Google Drive) feed a brain through
private chute apps granted access to the brain's batched ingest operation:

    fragment grant add <chute> <brain> ingest

Each ingest call accepts up to 16 normalized items and writes all new
snapshots into <wiki>/raw/<source>/ in one git commit, never overwriting an
existing file and never writing to log.md. Identical captures are
deduplicated automatically; when a mutable item changes (an edited Linear
issue or Drive doc), ingest writes a new dated snapshot beside the old one
and indexes only the latest snapshot in search while keeping older snapshots
in git for citations.

A single designated Gardener routine (by default off on empty brains,
auto-enabled daily when the first chute is granted, quiet unless a digest
chat is chosen, and skipped at $0 when pending is 0) sweeps new raw
captures into wiki/, index.md and log.md:

    fragment gardener status <brain>
    fragment gardener set <brain> --cadence daily --agent <agent> [--digest-chat <chat> | --quiet]
    fragment gardener run <brain> [--force]

1. List unsynthesized captures (optionally narrowed by wiki or source):

    fragment call <brain> pending_captures --input '{}'
    fragment call <brain> pending_captures --input '{"wiki": "eng", "limit": 50}'

   Each entry names its id, path, source, externalId, title, commit,
   capturedAt, whether it is the latest snapshot (latest: true), and
   supersededBy if a newer snapshot has already arrived.

2. Read each new raw file (fragment read <brain> <path> or your synced
   folder), synthesize durable facts into <wiki>/wiki/, update
   <wiki>/index.md, and append one summary entry to <wiki>/log.md. If a
   capture has supersededBy set, prefer reading the latest snapshot.

3. Mark the swept captures synthesized so the next routine starts after
   them, passing a concise one-line summary (pass "synthesized": false
   to re-queue a capture if needed):

    fragment call <brain> ack_captures --input '{"ids": [1, 2, 3], "summary": "Synthesized 3 notes into eng/wiki"}'
    fragment call <brain> ack_captures --input '{"upToId": 42, "wiki": "eng"}'

4. If the routine runs in quiet mode (no digest chat configured), reply
   with exactly [SILENT] unless an error blocked gardening. If a digest
   chat is configured, post a brief summary of what changed there.

## Search

    fragment call <brain> search --input '{"q": "battery storage"}'
    fragment call <brain> search --input '{"q": "tariff", "wiki": "garden", "limit": 20}'

The answer is ranked sections, best first, found by their words and by
their meaning (a section about solar panels answers "photovoltaic"):

    {"results": [{"rank", "path", "wiki", "title", "heading", "ancestry", "snippet", "signals"}], "indexing"}

A query is plain words or a question, at most 256 characters. "wiki"
narrows it to one wiki; "limit" is 1 to 50 (10 unless you ask). "signals"
says what found a section: its words, its meaning, or both. "indexing"
true means the index is still taking in a sync, and the answer may be
incomplete: its changed job finishes it (fragment call <brain> changed
--input '{}'); ask again once it has run. With "waiting_ms" above 0 the
search service asked for a pause, and the job already running goes on by
itself after it: start nothing, ask again later. A question asked here is
paid by the brain's owner.

A result points at a section: open its page (your synced copy, or
fragment read <brain> <path>) and read it whole before you answer from
it, and cite the pages and sources you used. When the brain has no
answer, say so, and say what to ingest.

    fragment call <brain> index_status --input '{}'

says how many pages and sections are indexed, what is pending, whether a
run is on it, and which pages were skipped and why (a page of 1 MiB or
more is not indexed: split it). The index is the brain's own, rebuilt from
its files; a sync is all it needs. A brain past about 25,000 chunks
should be split into child brains under a parent (below).

## A parent brain (the meta-brain convention)

A parent is an ordinary brain curated from child fragments, useful when
one executive overview draws on several department brains. References
grant no access. Synthesis publishes to the parent's audience: create it
with --visibility members, and keep everyone who can read it (including
its owner and agents) within every child's audience. Check this before
refreshing or changing sharing. Source names and citations disclose too.

Keep these ordinary files in the parent's wiki, for example executive/:

- datasets/sources.json: a list of full child names and selected paths:
      [{"fragment":"research--a1b2","paths":["team/wiki/launch.md"]},
       {"fragment":"delivery--c3d4","paths":["team/wiki/launch.md"]}]
- datasets/incorporated.json: the last successfully published revisions
  and page dependencies, keyed by child name:
      {"research--a1b2":{"revision":"<main SHA actually read>",
        "pages":["team/wiki/launch.md"],"outputs":["executive/wiki/launch.md"]}}
- wiki/launch.md: synthesis with status (current, stale or withdrawn),
  sources naming child, path and revision, and readable source links.
  For example: "Research and delivery both target November. Sources:
  [Research](https://<child-origin>/#/team/wiki/launch.md), main <SHA>;
  [Delivery](https://<other-child-origin>/#/team/wiki/launch.md), main <SHA>."
  Links open today's page; the cited SHA records what was read. Each
  child has its own read time, not a common snapshot.

Refresh only when asked, as the agent with viewer access to children and
editor access to the parent. Read and write through the fragment CLI,
which signs each request and sends it to the platform; a brain's own
address serves its pages, not the platform's API.

1. Read the parent's source list, incorporated file and existing outputs
   from the fragment (fragment read <parent> <path>), even after a
   restart. Reconcile current child state against them; a local working
   copy or a missed notification is no authority. Never acquire editor
   access just to sync a child.
2. Read each child's main pin (fragment status <child>, its pins.main),
   its selected files (fragment read <child> <path>), then its pin
   again. Require successful reads and equal nonempty pins; otherwise
   discard the attempt and retry from status, with a bounded retry count.
   If it keeps moving, report incomplete refresh and mark affected pages
   stale. Only record a revision whose files you actually read.
3. Synthesize into stable output paths, citing each child page and its
   verified revision. Update existing pages, index and log rather than
   appending duplicate summaries. Publish outputs and incorporated.json
   together in one write, which lands whole or not at all: put them in a
   folder at their paths and run fragment write <parent> --dir <folder>
   <path>... (at most 16 files / 1 MiB); split larger work into
   independently consistent writes. Never sync the parent for this: a
   sync sends what does not conflict and holds back what does. On an
   uncertain write result, reread the parent before retrying. An
   unchanged source revision with matching outputs needs no new write.
4. Reconcile removals too: a deleted source page withdraws its dependent
   claims. If a child becomes unreadable, mark dependent pages stale or
   withdrawn and report incomplete coverage; never regenerate from cached
   copies. Withdraw the text when it should no longer be disclosed. Access
   revocation cannot recall old git versions, chats, exports or downloads.

For questions spanning children, search them as one, as the reader:

    fragment search "launch readiness" --in <parent>,<child>,<child>

Its results are merged across the brains, each named by its fragment, and
it says which brains it could not search (denied, no index). Name at most
32. Reopen pages with the pin check before citing them. Search
snippets, answers and the chat receiving them need the same audience
check. The parent's browser search covers only its own synthesis. Child
references and a parent's job confer no reader credentials.

## Rules

- Raw is immutable; synthesis lives in wiki/.
- Each wiki's index.md and log.md speak of that wiki alone.
- Prefer updating a page to making a near-duplicate. Delete a page only
  when someone asks you to.
- Never write app.mjs, applib/ or site/: the brain's code is
  the platform's, and a brain that carries code of its own is a fork.
- Everyone the brain is shared with (fragment members) reads all of it.
  There are no folder permissions and no encryption: put what a narrower
  group should see in a brain of its own.
- Write long pages in pieces, a section at a time.
`;
