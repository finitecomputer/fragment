# Brain Ingest contract (v1) — Chutes + Gardener

Any members-only Fragment app — a **Chute** — can capture normalized
raw items from an external system (email, Slack, Linear, Google Drive, …) and
deliver them into a brain's `<wiki>/raw/<source>/` archive, while the user's
normal agent — the **Gardener** — sweeps unsynthesized captures into `wiki/`,
`index.md`, and `log.md` on a scheduled routine.

The platform stays completely unaware of brains: cross-fragment delivery uses
the generic `job.invoke` step under explicit per-target grants
(`PUT /api/f/{chute}/grants`), and batch commits use `job.files.writeBatch`.
The contract works identically for solo brains and shared team brains; a
chute is members only, never shared by link (`permit::may_use`).

## 1. Architecture ("Chutes + a Gardener")

```
External source (Gmail / Slack / Linear / Drive)
  │  cron or webhook on a members-only chute app
  ▼
Chute fragment (members-only: what its owner lent it works for its people)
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

1. **A grant is a lend** (`permit::may_use`, FIN-1277): the source fragment
   must be a person's, members only and not an unmade connector (`!Unmade`).
   It then works for every run of the chute, its triggers' and those of the
   people its owner shares it with. Sharing it by link or public stops
   `job.invoke` immediately, saying why.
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
and `log.md` (or passes `synthesized: false` to re-queue a capture), and
updates `lastGardenedAt` / `lastSummary` on the brain's Gardener state:

- **Input:** `{ ids?, paths?, upToId?, wiki?, source?, synthesized? (default true), summary? (≤ 500 chars) }` (at least one of `ids`, `paths`, `upToId`, or non-empty `summary` when `synthesized` is true)
- **Result:** `{ updated, remaining }`

## 4. Default Brain Gardening

The platform remains completely unaware of brains. Default Brain Gardening
composes two generic platform primitives with three brain-template operations:

1. **Generic pre-fire guard (`ScheduleWhen` on `record_schedules`):**
   Before waking a scheduled record's target on a tick, the cell evaluates
   `when: { fragment, op, input?, field }` via read-only `POST /api/reads/{op}`
   as the schedule's `asker` (bound to the target's life `npub`). If `field`
   is falsy, the tick skips silently (`schedule.skipped`) with zero computer
   wakeup and $0 LLM cost. If `asker` lost access or the target was recreated,
   it logs `schedule.unfired` and does not fire (`FIN-720`).
2. **Generic manual trigger (`POST /api/f/{name}/schedules/{id}/fire`):**
   Triggers any scheduled record on demand (`{ force?: bool }`), evaluating
   `when` live (`force: true` bypasses `when.field` while still enforcing live
   membership and target access).

### Brain Gardener Operations (`templates/brain`)

- **`gardener_status`** (`query`, role: `viewer`):
  Input: `{ brain? }`. Returns `{ cadence ("off"|"hourly"|"daily"|"weekly"),
  cron, agent, agentIdentity, agentOwner, digestChat, scheduleId,
  explicitlyDisabled, autoEnabled, lastGardenedAt, lastSummary, pending,
  totalCaptures, configuredBy, configuredAt, schedule, manualRecord }`.
- **`gardener_configure`** (`mutation`, role: `editor`):
  Input: `{ cadence?, agent?, agentIdentity?, agentOwner?, digestChat?,
  scheduleId?, brain?, auto? }`.
  - Newly created empty brains default to `cadence: "off"` (no schedule, $0).
  - With `auto: true` (used on first `fragment grant add <chute> <brain> ingest`),
    enables a default `daily` quiet (`digestChat: null`) Gardener on the owner's
    primary agent once, without overwriting existing settings or an explicit
    `off` choice.
  - Reassigning `agent` updates the brain's single designated Gardener and
    returns `previousAgent` / `previousScheduleId` so any old schedule can be
    removed cleanly (and even if an old schedule on a teammate's agent remains,
    `gardener_check` immediately returns `due: false` for it so teammates'
    agents never collide editing `wiki/`).
- **`gardener_check`** (`query`, role: `editor`):
  Input: `{ agent? }`. Used as the `when` guard on the Gardener's routine
  schedule. Returns `{ due, pending, active, designated, cadence, agent }`
  where `due` is `true` iff `cadence != "off"`, `agent` matches the brain's
  designated Gardener, and `pending > 0`. Because its declared role is `editor`,
  live membership revocation or demotion to `viewer` causes `permit::decide`
  to refuse with `403` and stops gardening immediately (`FIN-720`).

### Delivery Modes, CLI & UI

- **Quiet by default (`digestChat: null`):** the routine omits `chat` and
  instructs the Gardener to end with `[SILENT]` after calling `ack_captures`
  with a `summary`, updating `wiki/`, `index.md`, `log.md`, and
  `lastGardenedAt` with zero chat noise.
- **Optional chat digest (`digestChat: "<chat>"`):** the routine sets `chat`
  and instructs the Gardener to post a concise summary in that chat.
- **CLI:** `fragment gardener status|set|run <brain>` (and `fragment schedule
  add --when-*` / `fragment schedule fire`).
- **Brain Settings UI (`/brains`):** surfaces `"Last gardened … · N pending"`
  (and a live `FIN-720` reassignment warning if the Gardener's owner loses
  editor access), cadence picker (`Off / Hourly / Daily / Weekly`), Gardener
  agent picker, `"Post digest to chat"` picker, and 1-click **"Garden now"**.

## 5. Reference Chute Pattern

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
