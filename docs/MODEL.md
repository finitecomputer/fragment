# MODEL — the fragment core model

The shape the cell is built to, in Cloudflare's primitives. docs/api.md is
the wire contract; docs/cloudflare-v1.md holds the decisions.

## The model

- **A fragment holds git only where git is fundamental to its state.**
  Git (code.storage) holds what someone authors or keeps as a file, to
  read, diff or revert: code, sites, documents, wikis and brains, the
  media they point at, an archive, and an agent's own self (one repo per
  agent: its `SOUL.md`, memories and skills). What the platform or a
  process writes as it goes, or reads to decide what to do (a name, a
  setting, an index, a live transcript, a log), is state: it belongs in
  the fragment's `meta` or its app's SQL, not a file, and its history on
  a channel. Some has not moved yet, each in a change of its own: an
  agent's settings (its `agent.json`) and a session archive's indexes are
  still files, and the table below says where each lives today. The test: would anyone ever open it in an editor,
  diff it or revert it? If not, it is not a file. For a file-based app
  (a vault, a wiki, a brain) the files are the state, because people
  author them. A file of `fragment_core::blob::BLOB_MIN_BYTES` or more is
  a pointer in git whose bytes live in R2 under their hash; a sync
  resolves pointers, so computers and agents see real files, and a blob
  no branch tip names is deleted. No file bytes persist in the cell's
  SQLite.
- **One execution primitive: the operation.** Named, schema-typed,
  role-checked, idempotent by principal and operation id. Every trigger
  (a page, the CLI, an agent, cron, a webhook, a channel record, a file
  change) invokes one. A query reads; a mutation is synchronous over the
  app's own SQL, and declares its effects, applied once it commits; a job
  is a Workflow of durable steps (docs/api.md, Apps; Jobs and triggers).
- **One log: channels.** Append-only, ordered and paged, per fragment:
  the audit trail (`events`), the inbox, a chat. Clients never append:
  records come from the platform and from mutations' effects, except on
  a postable channel (R18). Presence is per socket and never stored.
- **Membership is live cell state.** People, agents and fragments are
  identities (R15), resolved live by the registry whenever an answer
  depends on who asks. Members and invites are the fragment's own tables,
  never `fragment.json`, so no git commit grants access. A grant or a
  revoke is one transaction, in force at the next request.
- **Each fragment is its own browser origin**, on a site apart from the
  platform's (decision 5). The router checks a host against the
  configured suffix before it trusts it.
- **A public fragment is a website anyone can use, writes included,**
  through `public`-role operations; an anonymous visitor is an ephemeral
  principal (`anon:`), attributed and rate-limited like anyone else.
- **Agents are fragments a computer runs** (decisions 13 to 15), members
  of what they work in. Today an agent's request may name only its owner
  in `for=` (R17): a bare claim naming anyone else is refused, since
  nothing proves they asked. Acting for another member will come with
  proof that they asked, such as their own signed chat record. A computer is a
  container a person owns, run by its `Computer` object; its image
  decides what runs (docs/computers.md).

| Part | Cloudflare primitive | Holds |
|---|---|---|
| Supervisor | a Durable Object (`Fragment`), Rust | members, invites, channels, schedules, sealed secrets, the file pins and tree index, the live code pin |
| App | a Durable Object Facet (`app@<incarnation>`), loaded by the Worker Loader from the live commit | the author's SQLite (capped at `APP_DB_MAX_BYTES`: large files belong in git) and its mutation ledger |
| Files | code.storage git | every file; a large one as a pointer |
| Blobs | R2 (`BLOBS`) | large files' bytes, by SHA-256 |
| Jobs | Workflows | one instance per run |
| Deliveries | Queues | records to subscribers, web push |
| Schedules | the supervisor's alarm (the app gets none) | cron and retries |

Why a facet: author code gets a real, private SQLite that cannot see
platform tables, and a mutation commits with its ledger row in the
facet's own transaction. The app has no network (`globalOutbound: null`):
a job reaches out only through `job.fetch` steps, which the supervisor
takes.

Where a fetch, a push endpoint or a subscription may go
(`fragment_core::egress::check`): public addresses only, unless the
deployment's `egress_allow` lists a local host (a self-hosted org's
intranet: names, `*.` globs, addresses, networks). The list never opens
loopback, link-local, unspecified, multicast or broadcast addresses,
`localhost`, or the platform's own host and fragment suffix; an entry
that names one is refused at the deploy and at the cell's start. The
cell judges the URL; a self-hosted node's resolver judges where a name
lands, from the same list (`Allow::celld`, its `CELLD_EGRESS_ALLOW`).
Empty, the default, it changes nothing.

## Where each fact lives

Every change is checked against this table.

| Thing | Source of truth | Copies must be |
|---|---|---|
| File bytes, their history, `main` and `live` | code.storage git | a local folder is a disposable working copy |
| Large file bytes | R2 (`BLOBS`), by SHA-256 | git holds a pointer; a sync resolves it |
| Tree index (path, size, SHA per pinned commit) | derived from git | the cell's copy names its pinned SHA; moved by the platform's own moves, a writer's refresh after its push, or the poll backstop |
| Manifest and declared operations | `fragment.json` in git | the cell's copy at the pin; an invalid one keeps the last good and says why (`status.code.error`) |
| Who owns a fragment, and the ledger it bills: a person, or an org (FIN-222) | the fragment's `meta` `owner` (a person's identity, or `org:<id>`; `fragment_core::owner`) | none: an org's admins hold no row in its apps; the registry answers whose apps a person administers at each request (`Identity::admin_of`, `apps_admin_of`), and `standing` reads them as its owner. Before an org can take an app, the registry records where to ask about it (`org_app_checks`). The last admin’s departure checks the fragment’s owner under its move lock. List delivery may lag. Meter batches made before a move name the owner they bill (`meter_batches.payer`) |
| A move of an app waiting on its new owner's yes | the registry's `moves_waiting`, by fragment and life | a pointer the fragment overrules: a yes moves it only from the life and owner it was offered from (`ApplyMove`), and a life's end forgets it |
| Members, roles, invites | the fragment's supervisor | grants and revokes transactional, each in `events`; the registry's copy of an invite waiting on an email (decision 63) is a pointer the fragment overrules |
| Where a person's channel delivery starts | the supervisor's `channel_joins` row (Fragment step 24) | the membership insert captures viewer-readable app channel heads and assigns a version in the same statement. A role update preserves it. Removal deletes it. Existing memberships start at upgrade. |
| Chat messages still owed at removal | the supervisor's `chat_departures` (Fragment step 25) | removal freezes the unsent range in the bounded search log for that join. The index outbox delivers it even across a rejoin. It grants no access to the channel. |
| Which chat words a person keeps | their Principal's `search_entries.chat_grant` (Principal step 7) | the release chat delivers messages after the join head, under the matching `memberships.chat_grant`. Leaving keeps delivered words searchable within the search limits. Rejoining starts a new preview and unread count. |
| Which life of a name a thing is | the life's npub, its one identity: the fragment's `meta` `npub` (`life_key`; an agent's identity is the npub of the same key) | every record kept for one life names it by its npub and acts for it alone: sign-in rows, Vault grants (`Secret::lives`), requests for access, public addresses. Nothing counts a name's lives |
| Requests for access | the registry (`registry/asks.rs`) | kept against the life asked (its npub) and the owner it named; they grant nothing: the owner's invite answers one (FIN-502), and a life's end takes its own alone |
| How far a fragment's making has got (claimed, made, its template's repo, commit, deploy, install, landed) | its supervisor's `meta` rows and its template's commit key, read by `fragment_core::seed::stage`; a blessed fragment's repo is made at its first file | none: never stored, so a restart, or an older release, reads the same stage |
| Cell state (supervisor tables, the operation ledger, channels, the app's SQL) | the Durable Objects' own storage | none |
| A fragment's search index | what its app writes (`…/search/upsert`), held in a `SearchIndex` object of the life's own (docs/api.md, A fragment's search) | a projection its app writes again whole when asked (a new embeddings space empties it); the supervisor holds who reads it, the forgets still to send, and whether the life wrote one (`MetaKey::Search`) |
| The wire's shapes: what each route a client calls takes and answers, and its socket frames | `crates/proto`'s types and `src/routes.rs` | `docs/wire` (OpenAPI 3.1 and its reference) and `crates/proto/wire.lock`, which `cargo xtask wire` writes and `cargo xtask check` holds to proto and to master's facts; docs/api.md says what they mean |
| A platform object's schema | its class's steps, `crates/core/migrations/<class>/` (Schemas, below) | each object's `_schema`, which refuses code whose steps differ; `schema.lock`, which `cargo xtask check` holds the tree to |
| The release a call between objects was made by | the caller's `FRAGMENT_DEPLOY_ID` (Calls between releases, below) | stamped on each call and checked first by the object; never stored |
| The release a platform page runs | the page as answered (its `fragment-release` meta), and each answer's `x-fragment-deploy` | the page reloads once they differ, at a safe moment, never in a loop (docs/api.md, The shell, "A new release") |
| A chat's unsent words | the chat's page | its origin's `localStorage` (`fragment.chat.draft.v1`), for the principal it was typed as alone; emptied as sent, and when its person signs out |
| Identities and keys, a person's own key (sealed), sign-ins and verified emails, agents' owners, sessions | the registry (decisions 45 to 50) | an npub never changes; an email names at most one person; no session or cache outlives a revocation (a key's site sessions, through `sessions.device_key`, its own); a fragment's site sessions, their redemptions and its yeses each name the life they are its (its npub), and act for it alone (`fragment_core::site_signin`); cookies hold tokens, the registry their hashes |
| Public addresses | the registry's `public_addresses`: one label, one fragment npub, never reassigned | the router resolves them there and the fragment checks the npub; a delete or wipe keeps the reservation |
| A person's wipe | the registry's `wipes` (docs/api.md, "Operators: wiping a person") | a wiped person's ledger, list and computer each keep one row saying so |
| Secrets | the object that owns each, sealed; the deployment's own in its Secrets Store (docs/secrets.md) | never in a repo, a log, a command line, or an app's env |
| A person's secrets for their agents (FIN-466), their own keys (M16) and own keys' sign-ins under way, and connected accounts lent to apps (FIN-1101) | their `Vault` object: pasted/signing values sealed for it (`secrets`), and lent connected accounts by reference (`Secret::connection`, `sealed = ""`, no token stored; docs/secrets.md, "A person's Vault") | none: no answer, list, log or export names a value or token; a lent account's state is its connection's (`GET /api/connections`). A grant to an agent or app is its life's (`Secret::lives`, its npub as the secret was set), never its name's: a fragment made again under the name uses none. A computer from before the move hands the own keys it kept to the Vault once, which takes one only where its person set or removed none since (the release is forward only: Vault step 4) |
| An org's secrets for its people's agents (FIN-1299) | the org's own `Vault` object (`org:<org id>`), its admins' to write; who is in the org and admins it, the registry's alone, asked at each use (docs/secrets.md, "An org's Vault") | none: its people's computers ask it beside their person's Vault as each request goes, and keep no copy of who is in the org |
| An agent's ask of its person for a secret | their `Vault` object's key-value storage (`ask:<id>`, beside its tables, so no schema step), which their notices show (docs/secrets.md, "An agent asks") | none: the card's paste goes to the Vault alone, never to a record |
| A person's connections | WorkOS Pipes (one account a provider, or several: `accounts_max`); one being made, the registry's `connection_signins` (docs/pipes-browser-binding.md) | a guest holds placeholders only |
| What an agent may use of its owner's: the providers it is narrowed to, and which account it uses at each connection of several | the agent fragment's `meta` `grants` (`fragment_core::grants`), written only by its owner in person, through their computer's routes | none: its computer asks at each swap and each view; a row a computer kept before the move and still owes (`grants::Owed`, since Computer step 6) is taken once, by a fragment holding none of its own, then forgotten |
| What an agent's owner lends it in a place for someone else's ask (spend, accounts and keys) | the place's member row of that agent (`members.lend`), set only by its owner in person (docs/api.md, "An agent's lend") | none: the agent's fragment asks the place for it at each use on someone else's ask (`LendOf`), so a switch holds from the next |
| What other fragments' operations an owned private fragment may invoke (`job.invoke`) | the source fragment's `call_grants` table (Fragment step 19), set only by its owner in person while it is members only (`permit::may_use`), bound to each target's life (`target_life`) | none: `step_invoke` reads it at each use, and the target checks its own life and live membership on every call |
| Whose ask each turn an agent runs is | the place's records (`mandate::asked_of`), proven by a mandate the place makes | the place's `asks` (opened as it hands its agent the record, opened again by the agent's claim there, closed by its end), told whole to its agent fragment's `turns` with their version (`calls::TurnsIn`), an older version changing nothing, and forgotten after `TURN_HELD_MS`; read only to sign the agent's calls that are not its presence (`mandate::presence`, `mandate::proof`), never wider than the asks told; whom each call is for comes of them (`mandate::signs`), its computer saying only what a call is for (`for` its owner, or itself). Its computer's word on its turns is not read |
| Orgs, their admins and seats | the registry (docs/billing.md) | each holder's plan and standing pushed to their ledger in the registry's order (`SetSeat.seq`); the registry is the seat's one writer, through its seat log (registry/object/seat_log.rs), which writes each change to a seat in its org's governance log in the change's own turn (docs/billing.md, "Seat history") |
| An org's credit and monthly budget (decisions 66 to 68) | its ledger (`org:<id>`) | none: operators grant and set them; its billing admins read them |
| An org's content: its people, content admins, offers and governance log (decision 69) | the registry (`org_content`, `org_content_offers`, `org_governance`; rules in `fragment_core::governance`), apart from its billing | none: each change is written with its log entry in one transaction; an offer is taken only while its grounds hold |
| Whether a person is a guest | their seat, else their ledger's plan and seat (`fragment_core::permit::guest`) | `GET /api/seat`'s `guest`, and the ledger's refusal of a new fragment, decided at each ask |
| What is sold, at what price, and a seat's included credit | core's constants (`fragment_core::stripe`, `ledger::SEAT_INCLUDED`) | Stripe's Prices, refused at any other amount; pages read `GET /api/seat`'s `offer` |
| A subscription, and an org's Stripe customer | Stripe | the registry's `orgs`, written only from a subscription fetched from Stripe, never from an event's own copy |
| A computer's files on a disk (docs/computers.md, "A disk") | its disk's objects in the bucket under `disks/<its id's hex>/`, each named by its life and put once; their head (the newest checkpoint, and the head before its newest life's) the Computer DO's `disk` row, moved only by FPAC's rules (`fragment_core::computer::fpac::decide`) from the life that runs | the guest's ext4 and its daemon's cache, rebuilt from them at every mount; no save is taken of a disk |
| The image a computer's next start runs | each image name's reference in the Worker version; a computer's pin names one | the Computer DO's last look, recorded as the image each life runs |
| A fragment's name, an agent's role | its supervisor's `meta` `face`, set at its making and through its face route (docs/api.md, "An agent's name and picture"); each change a `face.changed` event | everything read from it (lists, `__people`, status's `title` and `agentRole`, a page's Open Graph title); its computer's profile and SimpleX profile follow a rename; no chat title copies it; an agent's `SOUL.md` says each new name where it said the old, in the rename's own request; a `fragment.json`'s `meta.title` is a default a face with none takes, and written back by an older CLI with the mark `GET manifest` gave, its rename (`meta` `title_read`; the debt ledger); an agent's rename whose answer was lost is kept in `meta` `renaming` until the next; its label never changes |
| An agent's picture | its fragment's `avatar.png` at main, read as main moves and at an agent's install (`meta` `picture`) | its face's address (`/api/identities/{npub}/picture?v=`); no deploy needed |
| An agent's self: its `SOUL.md`, `memories/` and `skills/`; a Claude agent's `CLAUDE.md` and Claude Code's memory (`memories/claude/`); a Codex or Antigravity agent's `NOTES.md` | the agent fragment's git, authored by the agent and its owner | its computer's copies, synced three ways (docs/computers.md): a Hermes agent's profile; a Claude agent's work directory and Claude Code's memory folder; a Codex or Antigravity agent's work directory; each lost copy brought back. Another runtime's computer syncs none |
| An agent's runtime, tier, or its own models and efforts | its `agent.json` in git (`runtime`, `hermes` unless named: `claude`, `codex`, `antigravity`, `finite`; `claude.model` and `claude.effort` for Claude Code; docs/computers.md, docs/bridge.md) | its computer's bridge and profile config; Settings and the agent's page read it |
| An agent's home | its `agent.json` `home` in git (docs/api.md, "An agent's home") | read by the shell, its computer's profile and the bridge; none kept |
| An agent's SimpleX chat | its owner's chat `<agent label>-simplex`, the agent in it | its name in the link's file, chosen once, before the chat is made |
| An agent's SimpleX door | the agent fragment's `meta` `door`, written only by redeeming its owner's latest ticket (docs/api.md, "An agent's doors") | its private key on the computer; a relayed record is taken only signed by the key the fragment holds |
| A hosted door: which agent's door a connector fragment is | the connector fragment's `meta` `door_actor`, set and cleared by its owner in person, and `door_template` (docs/api.md, "An agent's doors") | the agent fragment's `door.hosted` event; each publish, and the connector's members list (the bound agent's `door`), read the binding, the installed code and the deployment's `connectors` |
| Which connectors may be linked, and each one's relay targets | the deployment's `connectors` (`FRAGMENT_CONNECTORS`; absent, `connectors::Policy::default`) | none: every door and relay asks `Policy::authorize` at the time |
| An agent's colour | its identity, through one function (`agent-color.js`) | none: never stored |
| The model route's models, its routes (name, label, default) and each route's Fast and Deep | the deployment's `models` (`FRAGMENT_MODELS`) | ids only, in each computer's view and its owner's; `GET /v1/models` reads the config |
| A person's computers: their own and each agent's own | none kept: the registry's agents and their own computer's `agents` (cell/src/computer.rs `theirs`) | listed for their pages, notices, export and wipe as read |
| A computer's agents | the Computer DO's `agents` | the agent fragment's `host` and the registry's `agent_fragments`; a delete unassigns it (cell/src/ended.rs) |
| Where an agent runs: its owner's computer, its own, or the platform (`fragment_core::host`) | the agent fragment's `meta` `host` (decision 15), set by its owner's assign, or by its own computer's making (an agent on the platform only by an operator, while the deployment's `platform_agents` is on) | a computer's `agents` above; a record for the agent goes to its fragment, which hands the turn to its host and signs only for it |
| A platform-hosted agent's turns, and its memory index of what it has read | its runtime object, a `FiniteAgent` of its agent life (cell/src/finite_agent.rs) | derived: the agent's self stays in its fragment, its words in the chats; leaving the platform, its fragment's end or its person's wipe deletes all of it (`Forget`); its storage is counted with its agent fragment's (`host_bytes`) |
| Personal messages a platform agent can look up | the owner's existing Principal search index | a private turn can query it through platform egress. The chat checks the owner, post and audience. The lookup creates no new index or membership. |
| What a person's agents used of each provider, by month | their ledger's `uses` (`fragment_core::ledger::uses`), counted after each swap's answer, best effort | none; a computer's months from before the move (Computer step 7) are owed, taken once by id, then forgotten |
| What a person's agents' calls on shared keys cost this last hour | their ledger's `spend_slots` (`fragment_core::ledger::uses::spend`), counted with each swap's uses | its `spending` notice, worked out on read, told at each step |
| A computer's XFTP relays | the Computer DO: leases in memory, the day's bytes in `relay_day` | none |
| A fragment's scheduled records | its supervisor's `record_schedules` (docs/api.md, "Scheduled records") | each fire appended once, keyed by schedule and minute; optional `when` guard (`Fragment` step 20) runs a read-only query as the schedule's asker before firing; a computer keeps none |
| Money | each payer's ledger (docs/ledger.md) | meters batch rows to it, idempotently; each isolate's gate keeps an answer a minute at most |
| A job's paid AI answer | the supervisor's `paid` receipts, by incarnation, run and step | its charge in the meter outbox (`step:<key>`), charged once; no provider call once a receipt exists, nor a video's while its attempt's call is in `making` |
| Audit trail | the `events` channel | pin moves recorded as events |
| The agent docs | `cli/SKILL.md` and `cli/GUIDE.md`, naming no host | compiled into the CLI and the release's files (`/llms.txt`), each filled with its host |
| The release's files: templates, the shell's, the agent docs | the repo | the cell's index and its Static Assets, by hash, from one build; the CLI embeds the templates |
| A fragment's icon | its meta, naming one of its blobs (cell/src/icon.rs) | members' list rows carry its address |
| A person's session archive | its conversations' files, `sessions/<key>.json`, in a fragment of theirs of kind `sessions` (templates/sessions/README.md) | its indexes (`index/<kind>.json`), a cache each import writes again, each entry naming the commit of the file it describes and trusted only while that is the file's last commit; its search, a projection of `sessions/` each import writes (a source a file, its revision the file's sha256) and reconciles against the archive; the store an import read is never written |
| A fragment's preview card | its own storage (`fragment_core::card::Cards`) | status's `page`; errors also an `events` row |
| What members are doing: each one's newest listed record | the channel's records | the fragment's `listed`, and each member's list row (docs/api.md, Listed records) |
| Native iPhone drafts and pending sends | protected, backup-excluded Application Support files, scoped to platform and person (`ios/Sources/ChatDraftStore.swift`) | bounded to 32 saved chats, 16 pending sends each; a send is saved before HTTP, retried only with the same id and body, never once refused; editing, saving and loading hold one set of bounds (`SavedChat`), and no saved file stops a chat; device keys live only in Keychain |
| A person's own view of their fragments (archived, docked, read up to) | their list, the `Principal` cell | none |
| Operator broadcast announcements (`/api/admin/notifications`) | the `Registry` (`announcements`), filtered per person by audience and join time into `GET /api/notices` | none: each person's read and dismiss acks live in their `Principal` cell (`notice_acks`, cleared on wipe) |
| The deployment's changelog fragment | the public changelog fragment's git repo, named by `changelog_fragment` (`FRAGMENT_CHANGELOG_FRAGMENT`: local fragment name or `https://` URL) | none: the shell frames it anonymously in the viewer without `/auth/frame` |
| A finite.computer old agent's move: its roster row, its person's answers, its state and deadlines, the mover's command | the `Migrations` object (docs/migrations.md; removable with the move) | none: the mover acts on its commands alone, and staff read and act through its operators' routes |
| A person's export | their list, the `Principal` cell, and its archive in R2 | the archive is a copy as read, never updated, deleted after seven days (docs/api.md, Export) |

## Schemas: the platform objects' steps

Each platform object class (`Fragment`, `Registry`, `Principal`, `Ledger`,
`Computer`) declares its schema as numbered steps, one SQL file each
under `crates/core/migrations/<class>/`, which `fragment_core::migrate`
runs as an object starts, in one transaction. An object refuses its code
(`schema_refused`, naming why) when it holds a newer step (a rollback),
another code's step of the same number, or tables it cannot adopt:
nothing is guessed, and a reset is the operator's call. A refused object
still runs what removes everything (a delete, a wipe's end), except the
Registry, which refuses everything; its recovery is Paul's call.

To change a schema, add a step: its file, its `step!` at the end of the
class's `steps` (crates/core/src/migrate.rs), then `cargo xtask
schema-lock`, and commit the three. A step is never edited, renumbered
or removed once merged. `cargo xtask check` fails a schema changed any
other way, and a statement in the cell that makes, alters or drops a
table (xtask/src/guards.rs).

No rollback to code from before the versions (#383): it ignores
`_schema`, and its wipes and deletes remake tables from step 1, dropping
later steps' columns.

## Calls between releases

A deploy does not move the Worker and its objects at one instant, so
every call into a platform object carries its caller's release
(`FRAGMENT_DEPLOY_ID`, the deploy's commit), and the object admits only
its own (`fragment_core::release`).

- **The caller** calls an object only through `routed::send` and
  `send_again`, the JavaScript through `InternalRoute.request` (xtask's
  guard holds both). The operators' admin calls from a Worker of its
  own (cell/src/admin.rs), through bindings to the cell's classes, a
  caller of the cell's release once a deploy finishes.
- **The object** checks the release before it reads the call: another
  release's, or none, is 503 `deploying`, marked
  `x-fragment-release-refused`, and nothing was done.
- **On a refusal** the caller asks again (`release::ASKS`), then answers
  `deploying` itself. An outbox, a queue message or a Workflow step
  retries it as any failure. A `deploying` an object answers because its
  own call was refused is never asked again: it may have acted. The model
  intercept marks a direct refusal as not sent to a provider
  (`release::MODEL_NOT_DISPATCHED`), so an image may wait and ask again
  (docs/computers.md, Models).
- **Every object takes a deploy's code at once** (`code_update_strategy`
  `immediate`, cell/wrangler.jsonc), not after Cloudflare's default of up
  to five minutes. A reset costs what any restart does: requests in
  flight end, sockets close, an alarm running runs again, and a
  computer's container runs on.
- **No object is restarted for a release.** A new caller at an old
  object is admitted once Cloudflare moves the object onto the new code,
  at once under `immediate`; an old caller at a new object is refused
  until its asks run out.
- **What outlives a deploy is not a call.** A queue message or a stored
  row one release writes, the next reads, so its shape stays readable.
  A release tolerates what the next writes where it can: a run's `via`
  it does not know reads as written, and a trigger kind it does not know
  starts nothing. A value an older release cannot read makes its release
  forward only, by a schema step (Fragment step 6, FIN-328; Migrations
  step 7, a move waiting for staff; Fragment step 9, an inbox's JSON
  `inbox_secret`, FIN-508; Computer step 5, an agent's grants taken by
  its fragment, #1309; Vault step 5, a value with a space inside,
  FIN-1144; Fragment step 21, a wake subscription that names its agent;
  Fragment step 22, an agent's `computer` renamed its `host`; Fragment
  step 28, listed records kept by what each is about, step 2's table
  dropped).

A deploy is all at once (a gradual deployment would refuse between its
two versions), and done when every object class answers it within 90 s
(`/healthz/objects`; `VERIFY_LIMIT`, xtask/src/rollout.rs): an object
Cloudflare holds on its old code fails the deploy loudly, rather than
refusing calls that long. One it cannot finish or verify goes back to
the version before (`wrangler rollback`, verified the same way), unless
that release's schema (its steps, and its last Durable Object migration)
is not its own; the job fails either way, never
green over a mix. The admin Worker deploys after, from the same release,
until it answers that release at every class (`/healthz/admin`); until
then its calls are refused as another release's, and its failure fails
the job and leaves only the operators' routes down (the debt ledger). A platform page outlives a
deploy too, and reloads once the platform's release differs from its own
(docs/api.md, The shell, "A new release").

## Limits

Every limit is a named constant with its reason beside it, in
`fragment_proto::limits` (crates/proto/src/lib.rs) unless it belongs to
one module; each is enforced and tested. A value lives there, never in a
doc. A limit a client checks before it asks is served to it, never copied
into it: what a person's message carries is `UploadLimits` (a deployment's
`upload_max_bytes`, its zone's), on the list and a page's hello, and a
source guard refuses a file bound written anywhere else (xtask/src/guards.rs). Channels keep what their constants say (`AUDIT_RETENTION_MS`,
`AUDIT_KEPT`, `POSTED_KEPT`); an app's other channels keep everything.
