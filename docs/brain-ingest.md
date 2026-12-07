# Brain Ingest contract (v1) — Chutes + Gardener

Any private (`only_you`) Fragment app — a **Chute** — can capture normalized
raw items from an external system (email, Slack, Linear, Google Drive, …) and
deliver them into a brain's `<wiki>/raw/<source>/` archive, while the user's
normal agent — the **Gardener** — sweeps unsynthesized captures into `wiki/`,
`index.md`, and `log.md` on a scheduled routine.

The platform stays completely unaware of brains: cross-fragment delivery uses
the generic `job.invoke` step under explicit per-target grants
(`PUT /api/f/{chute}/grants`), and batch commits use `job.files.writeBatch`.
The contract works identically for solo (`only_you`) brains and shared team
brains while keeping `only_you` isolation on every chute.

## 1. Architecture ("Chutes + a Gardener")

```
External source (Gmail / Slack / Linear / Drive)
  │  cron or webhook on private `only_you` chute app
  ▼
Chute fragment (members-only, only owner + owner's agents, no OthersWrote)
  │  job.invoke(brain, "ingest", { items: [1..=16] }, { wait: true })
  │  routed directly inside the cell (no public HTTP fetch / Error 1042)
  │  authorized by explicit per-target grant + live membership on brain
  ▼
Brain fragment (solo or shared team brain)
  │  1 git commit (job.files.writeBatch with expect: null per file)
  │  → <wiki>/raw/<source>/<YYYY-MM-DD>-<slug>-<hash12>.md
  │  → 1 `changed` search-index run per batch (latest snapshot only)
  │  → SQLite captures + latest_captures ledger (never writes log.md)
  ▼
Gardener routine (owner's normal agent on a schedule)
  │  pending_captures → read raw/ → update wiki/, index.md, log.md
  │  → ack_captures
```

## 2. Explicit Per-Target Grants (`job.invoke`)

A chute never receives a shared bearer token or an `inboxToken`. Instead, the
chute's owner explicitly grants that specific chute permission to invoke one
specific operation on one specific target fragment:

```sh
fragment grant add <chute> <brain> ingest
fragment grant list <chute>
fragment grant rm <chute> <brain> ingest
```

HTTP control routes (owner in person only for `PUT` and `DELETE`; never an
agent):

- `GET /api/f/{name}/grants` (viewer) → `{ "grants": [{ "target", "op", "grantedBy", "grantedAt" }] }`
- `PUT /api/f/{name}/grants` (owner in person) `{ "target": "<brain>", "op": "ingest" }` → `CallGrant`
- `DELETE /api/f/{name}/grants/{target}/{op}` (owner in person) → `{ "ok": true, "target", "op" }`

### Security invariants (checked at grant time AND every use)

1. **Private source only:** The source fragment must be `only_you` (members
   only, no other people or pending invites), have never had code written at
   anyone else's ask (`!OthersWrote`), and not be an unmade connector
   (`!Unmade`). Sharing the chute or letting another person edit its code
   stops `job.invoke` immediately.
2. **Target life binding:** Each grant records the target fragment's life
   (`npub`) at grant time. If the target fragment is deleted and recreated
   under the same name, the grant stops working until re-granted.
3. **Live membership and role on target:** Every `job.invoke` routes directly
   inside the cell as the source fragment's owner and runs the target
   fragment's standard permission decision (`fragment_core::permit::decide`).
   Revoking the grant, demoting the owner below `editor` on a shared brain,
   or removing them from the shared brain takes effect immediately.
4. **Works from background cron and trigger runs:** Triggered runs on the
   chute (`own_key`, role `editor`) and direct owner/unheld-agent editor calls
   may call `job.invoke`. Runs acting on someone else's mandated ask
   (`asker != null`) or below `editor` role are refused.
5. **Loop protection:** `job.invoke` propagates `x-fragment-hops` (`depth + 1`)
   and refuses calls at `HOP_DEPTH_MAX`.

## 3. Brain Ingest Operations (`templates/brain`)

### `ingest` (`job`, role: `editor`)

Accepts 1 to 16 normalized source items and writes all accepted new snapshots
in **one git commit** (`job.files.writeBatch` with `expect: null` on every
file), triggering **one `changed` search-index run** per batch instead of one
per item (keeping backfills well below the 120 triggered runs/hour breaker).

**Input:**

```json
{
  "items": [
    {
      "source": "linear",
      "externalId": "FIN-1121",
      "wiki": "eng",
      "title": "Brain Ingest v1",
      "url": "https://linear.app/finite/issue/FIN-1121",
      "occurredAt": "2026-12-07T12:00:00Z",
      "markdown": "# Brain Ingest v1\n\nNormalized body text.",
      "origin": "linear-chute--a1b2"
    }
  ]
}
```

| Field | Required | Rules |
|---|---|---|
| `wiki` | yes | Single safe lowercase segment `^[a-z0-9][a-z0-9_-]{0,63}$`, not `site` or `applib`, and `<wiki>/` must already exist in the brain's git tree |
| `source` | yes | Single safe lowercase segment `^[a-z0-9][a-z0-9_-]{0,63}$`, not `assets` (reserved for `<wiki>/raw/assets/`) |
| `externalId` | yes | Single safe segment `^[A-Za-z0-9][A-Za-z0-9._:@-]{0,127}$`, no `/`, `\`, `..`, leading `.`, or `.conflict-` |
| `title` | yes | 1..=256 characters (single line, control chars stripped) |
| `markdown` | yes | Non-empty markdown body; rendered file with frontmatter must be ≤ 240 KiB |
| `url` | no | Single-line URL string (≤ 2048 chars) |
| `occurredAt` | no | ISO-8601 date or timestamp starting with a valid `YYYY-MM-DD` (defaults filename date to capture UTC date) |
| `origin` | no | Single-line identifier of the capturing chute (≤ 128 chars) |

**Result:**

```json
{
  "commit": "a1b2c3d4...",
  "created": 1,
  "skipped_duplicate": 0,
  "rejected": 0,
  "items": [
    {
      "index": 0,
      "source": "linear",
      "externalId": "FIN-1121",
      "wiki": "eng",
      "status": "created",
      "path": "eng/raw/linear/2026-12-07-fin-1121-9f8e7d6c5b4a.md",
      "contentHash": "9f8e7d6c5b4a...",
      "commit": "a1b2c3d4...",
      "superseded": null
    }
  ]
}
```

Per-item `status` values:

- `"created"` — file written to git in `commit` and recorded in `captures`.
  `superseded` names the previous snapshot's path if this updated a mutable
  `(wiki, source, externalId)` entity, else `null`.
- `"skipped_duplicate"` — identical `(wiki, source, externalId, contentHash)`
  already captured; `path` and `commit` name the existing capture, and no new
  git commit is made for it.
- `"rejected"` — failed validation; `reason` explains why. Other valid items
  in the same batch still proceed.

**Cursor discipline for Chutes:** Advance a source cursor only after
`job.invoke(brain, "ingest", { items }, { wait: true })` succeeds and every
item in the batch is `"created"` (with a non-null `commit`) or
`"skipped_duplicate"`.

### Immutability, deduplication, and mutable snapshots

- **Append-only `raw/`:** Filenames are deterministically derived as
  `<wiki>/raw/<source>/<YYYY-MM-DD>-<slug>-<hash12>.md`, where `contentHash`
  is the SHA-256 of canonical `{title, url, occurredAt, markdown}` and
  `hash12` is the first 12 hex characters of the SHA-256 of `{source,
  externalId, contentHash}` (preventing slug-normalization collisions across
  distinct entities). Every write passes `expect: null`, so existing files in
  `raw/` are never overwritten or deleted.
- **Exact deduplication:** Identical captures `(wiki, source, externalId,
  contentHash)` are deduplicated atomically in the brain's SQLite `captures`
  table (and recovered cleanly if concurrent ingest jobs race on the same
  deterministic path).
- **Mutable entities & latest-only search indexing:** When a mutable item
  (such as a Linear issue or Google Doc) changes, `contentHash` changes and a
  new dated snapshot file is written beside the old one. `latest_captures`
  advances to the new snapshot and marks the older snapshot `dirty`; `changed`
  removes the older snapshot from `SearchIndex` while leaving the file
  untouched in git for immutable citations. Full reindexes also skip
  superseded snapshots so stale versions never consume the 50,000-chunk search
  cap.
- **Concurrency:** Concurrent `ingest` runs never write to a shared `log.md`.
  Synthesis and `log.md` updates are performed solely by the Gardener routine.

### `pending_captures` (`query`, role: `viewer`)

Lists unsynthesized captures (oldest first) for the Gardener routine:

- **Input:** `{ wiki?, source?, after?, limit? (1..=200, default 50), includeSynthesized? (default false) }`
- **Result:** `{ captures: [{ id, wiki, source, externalId, path, title, url, occurredAt, origin, contentHash, commit, capturedAt, synthesizedAt, latest, supersededBy }], pending, more }`

### `ack_captures` (`mutation`, role: `editor`)

Marks captures as synthesized after the Gardener writes `wiki/`, `index.md`,
and `log.md` (or passes `synthesized: false` to re-queue a capture):

- **Input:** `{ ids?, paths?, upToId?, wiki?, source?, synthesized? (default true) }` (at least one of `ids`, `paths`, `upToId` required)
- **Result:** `{ updated, remaining }`

## 4. Reference Chute Pattern

```js
export class App extends DurableObject {
  async sync(_input, job) {
    const batch = await job.call("next_batch", { limit: 16 });
    if (batch.items.length === 0) return { sent: 0 };
    const res = await job.invoke(batch.brain, "ingest", { items: batch.items }, { wait: true });
    if (res.rejected === 0) {
      await job.call("advance_cursor", { cursor: batch.nextCursor, commit: res.commit });
    }
    return res;
  }
}
```
