# Technical debt ledger

Shortcuts are allowed only through this ledger (engineering style §1).
Each entry says what the shortcut is, where and why, its risk, and the
condition that deletes it. An entry without a delete condition is
unfinished design, not debt.

**Retirements.** An entry that is a second way to do one job, a path
kept for older releases, clients or rollbacks, or a move's leftovers is a
retirement: it is to be deleted, by a date. Its last line is
`**Retire by:**` and a date (`YYYY-MM-DD`), or `after "<another entry's
title>"` when that one must go first, then the Linear issue doing its
work once there is one. The date lives here alone: the issue links the
entry, and a comment in the code names the entry (AGENTS.md, "Rules and
approvals"). `cargo xtask check` warns, never fails, for each date passed
and for each entry waiting on one the ledger no longer holds
(xtask/src/retire.rs). Moving a date is a PR that says why. A vendor's
workaround that waits on someone else's fix, a gap waiting on a feature
we have not scheduled, and a move still under way carry no date.

## A bridge reads every chat and its view every 30 s while notices are refused

- **Shortcut:** a bridge that the platform refuses
  `GET /api/computer/notices` (a 4xx: a cell before that route) reads
  every chat it follows, and its computer's view, every
  `NOTICES_REFUSED_SWEEP_MS` (30 s), saying `notices.refused` each time.
  One whose socket opens without saying `{"type":"computer"}` (a cell
  with the route, before it told the view's changes) reads its view at
  that beat while the socket is open (images/bridge/src/driver.rs,
  `notices`).
- **Why:** a computer's image is pinned apart from the cell's release, so
  a cell rolled back past the route, or past the view's notices, can meet
  a bridge that follows chats and its view by their notices alone;
  without this it would hear nothing until it starts again.
- **Risk:** while refused, a message waits up to 30 s for its turn, and
  each awake computer reads every chat it follows every 30 s (200 chats:
  about seven reads a second), and its view. Its view alone, read every
  30 s against an older cell, is twice what the poll it replaced read.
- **Delete when:** production has served the route and the view's
  notices for a week with no rollback target before them, by 2027-01-31:
  a refused socket is asked again on the backoff, as a failed one is,
  the view is read only when told, and `NOTICES_REFUSED_SWEEP_MS` goes.
- **Retire by:** 2027-01-31.

## The old listed table

- **Shortcut:** a fragment's step 2 table `listed` (one listed record a
  channel and poster) stays beside step 28's `listed_refs`, which keeps
  each one about each `ref` and is the only one read or written since
  (crates/core/migrations/fragment/0028_listed_refs.sql,
  cell/src/listed.rs).
- **Why:** a release before step 28 reads and writes `listed`; dropped,
  a rollback past it would fail every listed record's append. Kept, a
  rollback lists what was listed when step 28 ran, and what it lists
  then is not in `listed_refs` when it rolls forward: a question answered
  meanwhile lists again, and its answer again is a replay, which lists
  nothing, so it stays until its poster takes it back or its `until`
  passes.
- **Risk:** none while unread: its rows are a few a member, never sent.
- **Delete when:** production has run step 28 for a week with no rollback
  target before it: a step drops `listed`.
- **Retire by:** 2027-01-31.

## A move's chat is a meta row

- **Shortcut:** three per-move facts are kept in the Migrations object's
  `meta` rather than columns of `moves`: the chat a move's Yes named for
  its import (FIN-702, `chat:<old>`, cell/src/migrations.rs `chat_key`),
  whether staff's retry began from a finished upgrade waiting for
  `retire` (FIN-1136, `repair:<old>`, `repair_key`), and the person who
  said Yes to it (FIN-957, `yes:<old>`, `yes_key`), so a box's move stays
  theirs whoever its email's row names later. A Yes writes `chat:<old>`
  and `yes:<old>` and clears `repair:<old>`; staff's `retry` on a waiting
  `retiring` move sets `repair:<old>`; leaving the import/held cycle or
  forgetting the move clears it, and a move whose agent is let go (a
  restart) clears `chat:<old>` and `yes:<old>`; `routine` reads the first
  two, and whose a move is (`Parts::whose`) the third.
- **Why:** a Migrations step would have the object refuse the release
  before, and production keeps its rollback (docs/MODEL.md, "Schemas").
  A release before `chat:<old>` ignores it (its routines name no chat and
  its `/move` opens the agent's own chat); the release before `repair:<old>`
  already reads `chat:<old>` and ignores `repair:<old>` (its routines send
  the plain import sentence while preserving chat routing). The release
  before `yes:<old>` ignores it, and reads whose a move is from its key's
  person, as it did; a Yes it took has no `yes:<old>`, so a box refuses
  to pass its email to someone new (`bind`) until it ends.
- **Risk:** a move forgotten under the release before (a rollback) leaves
  its row behind: `chat:<old>` and `yes:<old>` are written again on the
  next Yes, and `repair:<old>` clears on Yes or any exit out of
  `asked`/`staging`/`importing`/`held`. A restart under the release
  before leaves `yes:<old>`, which is read only while a Yes binds an
  agent, and is written again by the next.
- **Delete when:** the next Migrations step that makes its release
  forward only lands, and by 2027-03-31 with a step of its own if none
  has. That step adds `moves.chat`, `moves.repair` and `moves.yes_by`,
  copies each meta row into them and deletes them, and `chat_key`,
  `repair_key` and `yes_key` go.
- **Retire by:** 2027-03-31.

## Two install lines name a CLI release by hand

- **Shortcut:** `README.md` and `docs/self-host/install.md` fetch the CLI
  from its exact release on GitHub, v0.15.26 (`PINNED_CLI` in
  xtask/src/main.rs), not from a platform's `/cli/` as every other
  install line does (`cli_download`, cell/src/lib.rs).
- **Why:** both are read on GitHub as soon as they merge, before
  finite.chat runs a release that serves `/cli/` (and while a rollback
  could still go back to one that doesn't), and a box on a release packed
  before `/cli/` has no such route.
- **Risk:** their readers install v0.15.26 while a newer CLI is out. It
  works: an older client reads every newer answer (`cargo xtask wire`),
  and a released CLI tells its person when finite.chat names a newer one.
  A box's people get no such notice.
- **Delete when:** production has served `/cli/` for a week with no
  rollback target before it, and a box release names its CLI
  (`Manifest::cli`), by 2026-12-31: the README fetches from
  `https://finite.chat/cli/`, the self-host guide from
  `https://chat.example.net/cli/`, and `PINNED_CLI` goes.
- **Retire by:** 2026-12-31.

## The root lock's ws is newer than miniflare asks for

- **Shortcut:** `pnpm-workspace.yaml`'s `overrides` holds `ws` at 8.23.0
  under wrangler's miniflare, which pins it to exactly 8.21.0.
- **Why:** 8.21.0 has a memory-exhaustion denial of service through
  automatic pong replies (GHSA-37g9-w4hg-h9qr, high), fixed in 8.23.0,
  and miniflare's newest release still pins 8.21.0, so no wrangler bump
  reaches the fix (FIN-928). 8.23.0 is the same major line, and miniflare
  is dev, e2e and deploy tooling, never in the Worker.
- **Risk:** miniflare runs on a `ws` it wasn't released with; the e2e is
  what says it still works.
- **Delete when:** the wrangler the repo pins brings a miniflare whose own
  `ws` is 8.23.0 or later. Then drop the override, and the lock keeps
  miniflare's.

## Repos that deletes left stay at code.storage

- **Shortcut:** a delete once left a fragment's code.storage repo when
  the repo was named by its owner, not by its life's key (a fragment made
  before 2026-11-18): a release rolled back to named repos so, and its
  create of the name would have found one whose delete was still to come
  (FIN-538). No rollback reaches such a release now, so a delete takes its
  repo however it is named (cell/src/ended.rs, FIN-1176), but the repos
  deletes left before that stay.
- **Risk:** their files stay at code.storage, out of everyone's reach on
  the platform (404).
- **Delete when:** a sweep deletes the repos no live fragment names
  (FIN-540).

## A fragment still marks a repo named by its life's key

- **Shortcut:** create and a seed still set the `repo_of_life` meta beside
  a repo named by the life's key, and the ops `repo` lever still clears it
  (cell/src/fragment.rs `MetaKey::RepoOfLife`), though nothing in this
  release reads it: a delete takes its repo however it is named.
- **Why:** the release before FIN-1176's, rolled back to, deletes only a
  repo so marked. Without the mark, a fragment made meanwhile and deleted
  after the rollback would keep its files at code.storage.
- **Risk:** none: a meta row nothing reads.
- **Delete when:** production runs the release that stopped reading it
  (no rollback wanted past it), by 2026-12-31: create, the seed and the
  lever stop writing it, and `MetaKey::RepoOfLife` goes.
- **Retire by:** 2026-12-31 (FIN-1176).

## An agent's ask of its person is polled

- **Shortcut:** `fragment vault ask` reads its ask every 2 s until it ends
  (`GET /api/vault/asks/{id}`, cli/src/main.rs `vault_ask`), at most ten
  minutes and a minute past: about 330 reads, each the registry's and the
  person's Vault's.
- **Why:** the first cut of an agent's ask (FIN-466) keeps to the routes
  the Vault has; a socket the CLI follows is a route and a watch of its own.
- **Risk:** a person slow to answer costs their agent's ask its reads; a
  few at once are a few hundred small calls.
- **Delete when:** the Vault tells an ask's end on a socket the agent's CLI
  holds (as the list's watch tells a page), and the CLI waits on it.

## The app's yes to a fragment names no life

- **Shortcut:** a yes given on the platform's own page ("Continue to X as
  you?") names the life it asked about (its npub), and is refused once
  another life holds the name (`Mint::life`, `fragment_core::site_signin`;
  FIN-678). The iPhone app asks the person itself and then signs
  `POST /api/f/{name}/session` with `consent: true`, which names no life,
  so its yes is taken for whatever life holds the name as it is sent
  (auth.rs `mint_for` asks the fragment first).
- **Why:** naming the life there is a change to that route's body and to
  the app, which shows its own confirmation; the platform's page was
  fixed first (Codex on #1548).
- **Risk:** someone who leaves the app's confirmation open while its
  fragment is deleted and its name made again by someone else, then says
  yes, signs in to the new fragment, which learns who they are.
- **Delete when:** the app sends the life its first ask answered (the
  route's answer carries it), and the route refuses a yes naming none.

## Seats held before their history began have no entry

- **Shortcut:** an org's seat history (docs/billing.md, "Seat history")
  begins with its release. A seat held before it has no entry until it
  changes; its first entry's `from` then says what it was, since its row
  was made (`since`, the row's `added_at`). Until then, a reader of the
  seats held (a month's statement, FIN-855) counts a seat row with no
  entry as held as it is since its `added_at`, and says so.
- **Why:** writing an entry for every seat held at once is a pass over
  every org's seats, a schema step or an alarm's batches, for a few orgs
  that a statement can read from their rows for a month or two.
- **Risk:** an offer accepted before the history began counts from when
  it was offered, not accepted (its row's `added_at`); a seat removed
  before it began is not counted at all, as nothing kept it.
- **Delete when:** no seat row is left without an entry (each changed
  since, or a carry pass wrote one), and no statement reads a month
  before the history began.
- **Retire by:** 2027-02-28: a carry pass once December's statements
  are out.

## No mail without Email Sending

- **Shortcut:** the platform's mail (invites, a key added, an org's seat,
  an export ready, a trial code) goes through Cloudflare Email Sending's
  binding (`EMAIL`, `cell/src/mail.rs`), or in dev and the e2e to the
  mail fake (`FRAGMENT_MAIL_URL`). A self-hosted node has no mailer: celld
  binds `EMAIL` with workerd's class and every send rejects
  (`E_NO_MAILER`, "this node has no mailer"), which the cell takes as any
  failed send (`upstream_failed`). A deployment with no `mail_from` (a
  box) keeps an invite by email unmailed, among its person's notices; a
  key's or an export's mail is logged as failed; an org's `mailed` and a
  trial's send say it was not sent. Paul, 2026-10-22: not solved in this
  pass.
- **Risk:** on a self-hosted box, nothing mailed reaches anyone: an
  invitee learns of an invite only when they next sign in, and no one is
  mailed when a key is added to their account.
- **Delete when:** celld relays mail for its node (SMTP, or a company's
  relay, behind the same binding: its `SendEmail`'s seam; FIN-1076).

## A self-hosted box signs in through WorkOS's surface

- **Shortcut:** on a self-hosted box the cell signs people in through the
  identity door (`crates/identity-door`; docs/self-host.md, seam 4), which
  answers WorkOS AuthKit's endpoints so the cell needs no code of its
  own. The cell still speaks WorkOS's words there: its sign-in page says
  "WorkOS said `access_denied`: …" for a refusal of the door's or the
  provider's, and "Use another account" cannot ask the provider for
  another person (the door cannot tell a switch from a sign-in, and keeps
  no session to end), so the provider's own session decides who signs in.
- **Risk:** a self-hosted person sees the word WorkOS on a refusal page,
  and on a provider that holds sessions (Keycloak, Entra; not tsidp, where
  the device names its one person) cannot switch accounts without signing
  out there.
- **Delete when:** a product change words the cell's sign-in by its
  provider and tells the provider a switch (Core 1.0's `prompt=login`),
  proven on preview as the self-host rule asks of a cell change.

## The bridge reads a marker with no lifetime as before

- **Shortcut:** the platform writes how long its hold lasts into
  `/run/computer/hold` and `/run/computer/saving` (FIN-1176), and the
  bridge believes each that long from its write. One with none it reads as it read
  every marker before (images/bridge marker.rs): the hold while it
  exists, the save's for `SAVING_MARKER_MAX_AGE_MS` (15 minutes) from its
  mtime.
- **Why:** a cell from before FIN-1176 (FIN-1134's, #1773) only touches
  the files. Images and cells ship apart: an image is pinned per
  computer, and a cell rolled back keeps the newer image on the
  computers already running it. Without this, those computers would
  never be held for a save, and their work backups would count as their
  agents' work again, each save asking for the next (FIN-1134).
- **Risk:** none beyond the release before's: that cell retries its
  removals, and its markers are read as they always were. One more: that
  cell's touch keeps what the file held, so a marker a newer cell failed
  to remove is read with its lifetime from that touch, 20.5 minutes,
  where that cell's own marker would hold while it exists. Its save and
  its sleep fit in that; a move onto a disk longer than that, in that
  cell's sleep, would not (its guest let go, the move fails, one try
  spent). It takes a lost removal, a rollback and a long move on one
  container.
- **Delete when:** production's cell writes the lifetime, and so does
  the release its rollback would go to (one production deploy after the
  first that writes it), by 2027-01-31. Then a marker with no lifetime
  is none, and `SAVING_MARKER_MAX_AGE_MS` goes.
- **Retire by:** 2027-01-31.

## A computer's lifecycle reads its old flags

- **Shortcut:** FIN-395 C moved what sat beside a computer's lifecycle
  phase into the phases that own it (`fragment_core::computer::Phase`:
  `Asleep`'s `retry`, `Sleeping`'s `owner`, `restarting` and
  `owes_start`, `Failed`'s `since_ms`). A lifecycle a release before it
  stored, and nothing has rewritten since, keeps those only in its old
  flags (`wake_after_sleep`, `retry_at_ms`, `failed_ms`, `owner_sleep`,
  `restarting`), so `Lifecycle::read` still fills its phase from them
  (`computer/lifecycle/legacy.rs`), and the Computer DO logs
  `lifecycle_old_flags` each time it does. Nothing writes them (#1284).
- **Risk:** none while it reads them. Such a row can outlast its alarms:
  before FIN-395 C a takeover that failed used up an alarm without a
  write or another alarm, so a `Sleeping` row can wait until something
  touches its computer. Read without its flags, its owner's restart or a
  start its stop owed would be lost.
- **Delete when:** a sweep has read every computer's lifecycle and found
  none filled, or production has logged no `lifecycle_old_flags` line for
  14 days. The log sees only computers something touched, so cutting on
  it leaves one dormant since before FIN-395 C to lose that start, which
  its owner can make again: say so when cutting.
- **Retire by:** 2027-01-15: one sweep of every computer (FIN-527)
  retires this entry and the next three.

## A computer owes its agents' fragments the grant rows they had not taken

- **Shortcut:** what an agent may use of its owner's (its narrowed
  providers, its account at each connection of several) moved from its
  computer to its agent fragment (`meta` `grants`, `fragment_core::grants`;
  #1309). The Computer's step 6 dropped the old rows (`agents.connections`,
  `agent_accounts`), keeping each one its fragment had not yet taken in
  the computer's `meta` `grants_owed` (`grants::Owed`), bound to the agent
  it was kept for. Each ask carries the agent's owed row (`taken`,
  `ComputerCell::grants_of`; `hand_over` before an agent leaves), a
  fragment holding none of its own takes it whole and ignores it after,
  and the computer forgets it, logging how many it still owes
  (`grants_owed`). The test levers `legacy-grants` (an owed row) and
  `forget-grants` (a fragment holding none) make an agent as before the
  move.
- **Risk:** a computer nothing touches keeps owing; only its next ask
  hands its rows over. Dropped instead, an agent narrowed before the move
  would be answered every provider.
- **Delete when:** a sweep has asked every computer and found none owing
  (no `grants_owed` row). Then a Computer step deletes the `meta` row,
  and `taken`, `Owed`, `hand_over` and both levers go. The log sees only
  computers something touched, so its silence alone is not enough: say
  so if cutting on it.
- **Retire by:** 2027-01-15 (FIN-527's sweep).

## An older CLI renames by its fragment.json

- **Shortcut:** a fragment's name is its cell's own (docs/api.md, "An
  agent's name and picture"), set by `PUT /api/f/{name}/face`. The CLI
  before it, which a computer's image carries and which can lag for days
  (an agent runs `fragment rename` and `fragment agent --name`), renames
  by reading `GET manifest`, writing `fragment.json` back with a new
  `meta.title` and deploying. So that it still does, `GET manifest`
  answers the face's title and, to an editor, a mark of the read (plane.rs
  `manifest`, `title_read`; `MetaKey::TitleRead`), and a files write of
  `fragment.json` naming it renames it once (`title_from_read`).
- **Risk:** such a client writes the mark into its `fragment.json`, where
  it stays, read by nothing once taken.
- **Delete when:** the computer image pinned in production carries a CLI
  from this release or later, and a week of production logs shows no
  `face.changed` event from `fragment.json`. Then a Fragment step deletes
  the `title_read` rows, and the manifest route's title and mark,
  `title_read` and `title_from_read` go.
- **Retire by:** 2027-01-15: one count of the images every computer runs
  or is pinned to retires this entry and the three others waiting on an
  older image.

## A repo whose create's answer is lost can outlive its life

- **Shortcut:** a blessed fragment's repo is made at its first file, by
  its first writer's seed (`seed::Making::SeedsLater`), named by its
  life's key (`codestorage::repo_name`). A seed that sees its life ended
  once the repo is made records it for deletion (`end_repo_of_no_life`).
  But when code.storage makes the repo and its answer is lost (or the
  lookup after it fails), the seed fails with nothing recorded; a later
  writer finds the repo by its name, while a delete or wipe before one
  records no repo, and the repo stays (as on master since repos were
  named by their life's key, for a chat's).
- **Risk:** an empty repo (no commit landed in it) outlives its fragment
  at code.storage; nothing of the person's is in it.
- **Delete when:** a life's end reconciles its repo by its name (the
  life's key gives it) whatever its rows say, or the seed records its
  intent before asking code.storage.

## A computer keeps its owner's own keys from before the move

- **Shortcut:** a person's own keys and their sign-ins moved from their
  computer (`own_keys`, `own_signins`) to their Vault (M16; docs/secrets.md,
  "A person's Vault"). The tables stay, written by nothing but the test
  levers: a computer hands its keys over at its owner's next read of it
  or of their connections, or its agent's next call through one
  (`ComputerCell::hand_over_logged`; never a start, an exit, a takeover or
  its guest's request: #1343) and deletes
  each, taken or not; the Vault takes one only where its person set or
  removed none since (a removal is kept, `sealed` NULL). A sign-in its
  person's Vault holds none of is asked of their computer, found by
  `default_computer_of` (`vault::signed_in`). The release is forward only
  (the Vault's step 4). The test levers `legacy-own-key` and
  `legacy-sign-in` make a computer as before the move.
- **Risk:** no rollback across this release. A computer nothing touches
  keeps its keys owed; a Vault that does not answer leaves them owed, and
  its agents' calls through one refused until it does. The removals the
  Vault keeps outlive the hand-over.
- **Delete when:** production has run this release for ten minutes (no
  sign-in begun on a computer is under way), and a sweep that reads every
  computer (FIN-527's) finds none holding an own key, or production has
  logged no `"ownKeys":"handed"` line for 14 days (the log sees only
  computers something touched: say so when cutting). Then a Computer
  schema step drops `own_keys` and `own_signins`; `hand_over_own`,
  `owed_own`, `computer/signed-in` and the Vault's fallback to it,
  `computer/own-keys`' `providers`, both levers and the Vault's
  `own-handover` go, its removals may, and `GET /api/connections` asks
  the computer and the Vault at once (it asks the Vault after the
  computer's hand-over until then).
- **Retire by:** 2027-01-15 (FIN-527's sweep).

## A computer owes its owner's ledger its months of uses

- **Shortcut:** what a person's agents used of each provider moved from
  each computer's `uses` to the person's ledger
  (`fragment_core::ledger::uses`; M16). The Computer's step 7 dropped
  `uses`, keeping each month it held in the computer's `meta`
  `uses_owed:<month>`, as the ledger reads a hand-over's rows. As its
  owner reads its view, once an activation and in a task of its own
  (`ComputerCell::uses_later`), the computer hands each month to its
  owner's ledger (`uses::TakeUses`, under `<computer>:<month>`), which
  takes it once by that id and keeps the id in its `meta`
  (`uses_taken:<id>`); the computer forgets each month the ledger took
  or refused, logging how many it still owes (`uses_owed`). The test
  lever `legacy-uses` makes a month owed.
- **Risk:** a computer nothing touches keeps owing, and its person's
  Settings shows those months short until it hands them over. Dropped
  instead, up to 13 months of a person's usage would be lost.
- **Delete when:** a sweep has asked every computer and found none owing
  (no `uses_owed:` row; the sweep FIN-527 asks for the grants' rows can
  ask both). Then a Computer step deletes those `meta` rows, and
  `uses_later`, `hand_over_uses`, `TakeUses`, `/take-uses` and the lever
  go; a Ledger step may drop its `uses_taken:` rows. The log sees only
  computers something touched, so its silence alone is not enough.
- **Retire by:** 2027-01-15 (FIN-527's sweep).

## The bridge copies the platform's file bounds; the app, an older platform's

- **Shortcut:** a file's bounds are proto's `limits`, which the platform
  serves its clients (`UploadLimits`: `GET /api/fragments`, a page's
  hello). Two copies remain. The bridge's `ATTACHMENT_MAX_BYTES` and
  `ATTACHMENTS_MAX` (images/ cannot depend on proto yet) are held to
  proto by xtask/src/guards.rs. The app's `UploadLimits.olderPlatform`
  (ios/Sources/ChatMedia.swift) is what a platform that serves no
  `limits` took, 25 MiB and 8 files, for a build that meets one.
- **Risk:** none past a red check for the bridge's. The app against an
  older platform refuses a file past 25 MiB that the platform might take.
- **Delete when:** the bridge depends on proto (FIN-379, PR 4); and
  production serves `limits` (the first production deploy after FIN-405's
  PR 3), when the app reads an absent `limits` as no bound of its own.

## A computer's disk is 20 GB, priced as 12

- **Shortcut:** every computer starts with Containers' most disk, 20 GB
  (`price::DISK_MB`), since a computer whose `/data` filled the 12 GB its
  price assumed could never be restored again (2026-11-03). The price book
  still counts 12 GB (`price::DEFAULT_INSTANCES`): the 8 GB more,
  $0.002016 an awake hour, is the platform's.
- **Risk:** about 3% of a computer's awake price goes uncharged.
- **Delete when:** Paul reprices the default instance with its 20 GB (a
  new `DEFAULT_INSTANCES` row and `DEFAULT_BOOK_VERSION`).

## A fragment with reach has no link and is not public

- **Shortcut:** Paul, 2026-11-01 (FIN-352): "as an extra safety right now
  we should disallow sharing for apps that have reach". Narrowed
  2026-11-11 to link and public alone: "restricted will be used for brain
  sharing and brains really need those connections for workflows." A
  fragment holding a secret or a door is never opened by its link or
  public (`cell/src/reach.rs`), both ways: its link or public is refused
  (`Reason::PrivateWhileReaching`), and reach on one its link opens
  (`Reason::UnshareFirst`). People its owner names, at any role, are in as
  ever, and can use its keys; the share sheet says so once. Fragments
  opened by their link before the rule keep serving, counted by
  `fragment operator reach`.
- **Risk:** a person cannot give an app that holds a key a share link or
  make it public; an agent building one with a key makes it members only
  first.
- **Delete when:** temporary: lift after the FIN-354 audit. Then drop
  reach.rs's two refusals and their call sites, the share sheet's lock,
  the two reasons (kept on the wire as add-only names), the census route
  and command, and the `legacy-reach` lever.

## Agent fragments shared before FIN-544

- **Shortcut:** an agent fragment is its owner's alone from 2026-11-18
  (`cell/src/alone.rs`): new sharing is refused, but one shared before
  keeps its other members, invites, link or public, so no one's settings
  change silently. Their cleanup is Paul's call; `fragment operator reach`
  lists them by name (`shared_past_owner`, each fragment's answer).
- **Risk:** whoever was let in before still reads its `memories/`, and an
  editor still steers its agent.
- **Delete when:** they are counted and narrowed. Then drop the sheet's
  switch for an agent's link (share.rs `alone_now`) and the
  `legacy-visibility` lever.
- **Retire by:** 2027-01-31: the operators narrow the ones `fragment
  operator reach` lists.

## Agents made before their own computers

- **Shortcut:** an agent whose runtime runs alone (every one but Hermes
  and the platform's: agent-runtimes.js `ownComputer`) made before
  FIN-1223 runs on its person's own computer. A page of its person's,
  once it has read its runtime, moves it to a computer of its own at a
  load when none of its chats says it works or waits and their
  computer's view read its grants (agent-runtimes.js `moveAlone`,
  shell.js `toOwn`): made, assigned there, taken off
  theirs, then woken once, so its bridge follows its chats and a
  subscription that names their computer names it ("Wake subscriptions
  that name a computer"). The cell's one-way move onto an agent's own
  computer (runs_on.rs `for_life`) is the rule and stays.
- **Why:** Paul (2026-12-16) wanted every existing Claude agent on a
  computer of its own; its key, chats, skills, memories and grants are
  its fragment's, so they go with it.
- **Risk:** what its runtime kept in their computer's `/data` (Claude
  Code's install, its sign-in, its sessions' transcripts, its working
  files) stays there: the agent asks to install and sign in again on its
  own computer, as a new one does. One whose person opens no page stays
  on their computer, working as before. A move cut short after its assign
  is gone on with at the next load; an agent deleted before then stays a
  row on their computer (its fragment gone: in their agents and its
  cap, its guest running it, unable to act). A turn begun in the seconds
  before its chats say so is dropped as it leaves. A chat whose wake
  subscription still names their computer wakes its own only once that
  has started and followed it: the move wakes it once, and a refused
  wake leaves it to its next start (its chat opened, another chat's
  record).
- **Delete when:** no agent of a runtime that runs alone is on its
  person's own computer, in preview and production (the bridge's
  `agent.runtime` lines from a person's own computer name none for a
  week). Then drop `moveAlone`, `createRuntimes`' `read` and their tests.
- **Retire by:** 2027-02-28.

## An app facet's subrequests are the account's, for the facet's life

- **Shortcut:** Cloudflare counts a Durable Object facet's subrequests
  across its calls for as long as it runs, not per call (measured on a
  preview, 2026-11-01, e2e `capability-cost`: two calls of 30 on one
  facet made 30, then 20, under a limit of 50). So the platform sets no
  `subRequests` on the app facet (`cell/src/js.rs`, `worker_code`), and
  leaves the account's. A call that fails at a runtime limit on the facet
  stops it (`Facet::failed`, `fragment_core::facet::at_limit`), so the next
  call starts it fresh. CPU stays each call's guard (`APP_CPU_MS`, measured
  per call the same day).
- **Risk:** no per-call bound on an app's capability calls. The facet has
  no network, so they are the platform's own calls, each bounded by its
  route. A facet that makes the account's limit in one life fails one call,
  and then starts again.
- **Delete when:** Cloudflare scopes a facet's subrequests to each call,
  or gives a facet call limits of its own (as `getEntrypoint` does for a
  Dynamic Worker). Then set a per-call budget again, beside `APP_CPU_MS`,
  and turn `capability-cost`'s across-calls check into its refusal.

## Hermes' explicit auxiliary vision overrides native image routing

- **Shortcut:** Hermes' explicit auxiliary backend turns images into text
  even for models that read them, so the `fragment-native-images` plugin
  routes images past it, four resized ones of 256 KiB a call.
- **Risk:** a change to the pinned internals it rides bypasses its bounds.
- **Delete when:** upstream supports an auxiliary fallback without
  forcing text, and one per-call image-count/encoded-byte budget for
  attachments and screenshots passes
  `native_images_are_bounded_and_unknown_models_keep_the_describer`
  (images/bridge/tests/docker.rs) under the route's 6 MiB cap.

## The Hermes image adapts model preflight deployment waits

- **Shortcut:** a release guard's refusal lasts minutes, past Hermes'
  stale limits, so the `fragment-deploy-wait` plugin (`deploy_wait.py`)
  wraps Hermes' `_StreamingCall._open_chat_stream` and watchdog hooks and
  a not-dispatched preflight refusal waits up to six minutes.
- **Risk:** an upstream change could dispatch twice or hide a stall.
- **Delete when:** Hermes natively supports a bounded preflight wait
  with these timer, retry, cancellation and no-dispatch guarantees, and
  `hermes_waits_out_model_preflight_deploying` and
  `hermes_deployment_adapter_contract` pass without the adapter.

## Hermes external skills need an image copy-on-write plugin

- **Shortcut:** Hermes' reviews write external skills in place, so the
  `fragment-skill-fork` plugin copies ours into the profile first.
- **Risk:** it leans on `_find_skill`, `_resolve_supporting_file` and
  the review's read marks.
- **Delete when:** Hermes natively supports managed-aware copy-on-write
  with the same ownership and fresh-read guarantees, and the skill-fork
  check in `the_hermes_image` (`skill_fork.py`) passes without it.

## The Hermes image patches Hermes' own boot

- **Shortcut:** hermes-boot runs the gateway itself, so the image removes
  upstream's `/etc/cont-init.d/02-reconcile-profiles` and, since v0.23,
  its `profile-gateways` s6 service: an `s6-svscan` over the per-profile
  gateways only that reconciler registers, which without it fails and
  restarts every second (images/hermes/Dockerfile). The build fails if
  either is not there to remove, if another script names
  `container_boot`, or if another service runs `s6-svscan`.
- **Risk:** a Hermes that starts a gateway some other way runs two; one
  that moves the per-profile scan elsewhere restarts it in a loop.
- **Delete when:** upstream lets a container whose main program is the
  gateway skip its reconciler and its per-profile gateways (or ships a
  preloadable, unsupervised gateway main program), proven by
  `the_hermes_image` (no s6 slot starts over) and the real-Hermes lane
  with both left in.

## The Hermes image removes Hermes' login script

- **Shortcut:** upstream's `/etc/profile.d/hermes.sh` (v0.23) puts Hermes'
  venv and its `bin` ahead of a login shell's PATH. An agent's terminal
  runs every command in one, so `python` and `pip` were Hermes' own, not
  the computer's Python environment, and `hermes` bypassed the image's
  shim that refuses `hermes cron`. The image deletes the script
  (images/hermes/Dockerfile), failing the build if it is not there or
  another login script names `/opt/hermes`. Hermes' terminal appends the
  gateway's PATH entries a login profile dropped, so Hermes loses nothing.
- **Risk:** a later Hermes that needs its login script for a tool of its
  own finds it missing; its terminal's own PATH repair is all that stands
  in.
- **Delete when:** upstream's login script leaves an existing Python
  environment and `/usr/local/bin` ahead of its own, proven by
  `an_agent_runs_hermes_by_name` (the image's `hermes`, `hermes cron`
  refused) and `the_computers_python_keeps_what_its_agents_install`
  (`which python pip`) with the script left in.

## The Hermes image removes Hermes' own Chrome for Testing

- **Shortcut:** Hermes' package manager ships Chrome for Testing (its
  `chromium`, `/opt/hermes/tools/chromium-1248`, 405 MB) and bakes its path
  into `/etc/hermes/chromium-executable-path`. Nothing here runs it: each
  profile names the image's Chromium (`browser.executable_path`), which
  passes Cloudflare's bot check where Chrome for Testing fails, and its
  directory stands where Playwright looks for its own Chromium. The image
  deletes both (images/hermes/Dockerfile), failing the build unless the
  directory held Chrome for Testing at that path; Hermes' package manager
  then reports `chromium` outdated.
- **Risk:** a Hermes path that falls back to its packaged Chromium (a
  profile without `browser.executable_path`) finds none, and an agent's
  `hermes` repair could download all 405 MB again into Hermes' store.
- **Delete when:** upstream's image ships no browser of its own beside a
  configured one, or its store stops sharing Playwright's directory names,
  proven by `playwright_runs_the_system_chromium_and_the_small_tools_run`
  and `a_regular_browser_is_shared_by_the_desktop_and_tools` without the
  deletion.

## Hermes' Relay carries no structure for a turn's end or a routine's silence

- **Shortcut:** Relay has no turn-level end and no `reply_expected`, so
  the relay runtime (images/bridge/src/runtime/relay) reads a turn's end
  and its questions from reactions and glyphs, and drops a routine's
  English silence warning (`wire::UNEXPECTED_SILENCE`).
- **Risk:** a rewording leaves turns running or posts the warning at
  every fire (`other_answered_in_words_on_its_card` and
  `a_routine_may_say_nothing` fail first).
- **Delete when:** Relay carries a turn's end, its questions and a
  routine's `reply_expected` as structure, proven by the real-Hermes lane.

## The screen writes Hermes' lease file, not through Hermes

- **Shortcut:** Hermes changes its Bot Desktop lease only in its own
  process or its TUI gateway, which the image does not run, so the
  bridge writes the lease file (images/bridge/src/lease.rs) and the idle
  stop reads its activity files (images/hermes/boot/src/desktop.rs): a
  format, not an interface.
- **Risk:** a changed lease lets a person and the agent share a screen.
- **Delete when:** Hermes offers a lease and an idle stop outside its
  TUI gateway, and the image uses them, proven by
  `two_agents_two_desktops`.

## The image's Chromium hides Hermes' automation mark

- **Shortcut:** Hermes starts the desktop's browser (browser_exec's and the
  Browser icon's) on DevTools port 0, the only port for which Chromium
  writes the `DevToolsActivePort` file Hermes finds it by, and Chromium
  marks a port-0 browser automated (`navigator.webdriver` true). The
  image's Chromium (images/hermes/boot/src/hermes.rs `CHROMIUM_REGULAR`)
  starts every launch with `--disable-blink-features=AutomationControlled`,
  which turns that mark off.
- **Risk:** a launch that passes its own `--disable-blink-features` comes
  later and wins, and a page sees an automated browser again; a bot check
  that reads more than `navigator.webdriver` sees no difference this
  hides.
- **Delete when:** a pinned Hermes finds its desktop browser on a nonzero
  port, or Chromium stops marking a port-0 browser, proven by
  `a_regular_browser_is_shared_by_the_desktop_and_tools` with the flag
  gone.

## Hermes reads the image's bytecode

- **Shortcut:** Hermes' launcher (since v0.23, `libexec/hermes`) sets
  `PYTHONPYCACHEPREFIX` to `$HOME/.cache/hermes-pycache` unless one is set,
  so a sealed install never sees bytecode written into it. Under a prefix
  Python reads none of the bytecode beside a source, so each `hermes`
  command (and the gateway's fallback start, not its preload) compiled
  its imports again: `hermes --version` 0.87 s against 0.22 s. The image's
  build deletes that one line of the launcher (images/hermes/Dockerfile,
  after its compileall): the launcher sets no prefix, as before v0.23,
  and one a caller sets still holds. An exact match: an upstream change
  fails the build.
- **Risk:** none known: `/opt/hermes` is root's and the image sets
  `PYTHONDONTWRITEBYTECODE`, so nothing writes into the install. A
  process that unsets both and runs as root could, as before v0.23.
- **Delete when:** a pinned Hermes reads an install's own bytecode under
  its launcher (or leaves the prefix unset), proven by the build's check
  (a launcher run with bytecode writes on leaves no
  `$HOME/.cache/hermes-pycache`) passing without the change.

## The image brings the agent's browser tab to the front

- **Shortcut:** Hermes' browser_exec opens each page after the first in a
  background tab and brings tabs to the front only on a cloud browser, so
  as not to switch the tab a person looks at in their own Chrome. On the
  Bot Desktop that hid the page the agent worked on from the person
  watching its screen, and a file input clicked there opened no file
  dialog. hermes-boot changes that one line of
  `tools/browser_use_cli.py` at the image's build
  (images/hermes/boot/src/desktop.rs `front_tabs`): on the agent's own
  desktop browser, tabs come to the front. An exact match: an upstream
  change fails the build.
- **Risk:** a capture of a hidden tab brings it to the front, which can
  switch the tab a person was looking at while they watched without
  taking over (a person who takes over holds the lease, and browser_exec
  is refused).
- **Delete when:** a pinned Hermes brings the Bot Desktop browser's tabs
  to the front itself, proven by
  `a_regular_browser_is_shared_by_the_desktop_and_tools` (its second page
  `visible`) without the change.

## The desktop's idle stop, not Hermes, ends the agent's browser

- **Shortcut:** Hermes' desktop stop ends the desktop's process group or
  its display under the browser, so the cookies Chromium had not yet
  written (it writes them every 30 s) were lost; and Hermes' janitor
  closes a browser browser_exec started once its tool goes unused,
  counting a Take over but not a person watching. So hermes-boot's idle
  stop is the only one: Hermes' own idle stops (its gateway's and its
  desktop launcher's `idle_watch`) are off, `idle_stop_minutes: 0`. It
  closes the browser first with CDP's `Browser.close`, Chromium's normal
  shutdown, once CDP names that agent's own browser (its profile resolves
  to its work's), else with a SIGTERM
  (images/hermes/boot/src/desktop.rs `close_browser`). And the managed
  overlay gives the janitor a day (`BROWSER_IDLE_S`).
- **Risk:** a desktop stopped another way (`hermes computer-use screen
  stop`, which nothing of ours runs but tests) still loses a page's last
  30 s of cookies; a browser that will not close in 10 s is stopped with
  its desktop as before.
- **Delete when:** a pinned Hermes closes its desktop's browser cleanly
  before it stops the desktop, and its janitor counts the desktop's own
  activity, proven by `the_agents_browser_lives_as_long_as_its_desktop`
  without them.

## Each agent's Hermes profile config is rewritten at every boot

- **Shortcut:** Hermes' managed scope cannot carry per-profile settings,
  so hermes-boot writes each `config.yaml` whole
  (images/hermes/boot/src/hermes.rs `profile_config`).
- **Risk:** an agent's own `hermes config set` lasts until it sleeps.
- **Delete when:** an agent's settings live in the agent fragment's
  `meta` and the boot merges them into the profile's config, proven by a setting that
  survives a wake.

## A Stop over Hermes' Relay reaches its turn through the image

- **Shortcut:** Hermes v0.23.2's Relay Stop (`interrupt_inbound`, the
  bridge's Stop) only sets its adapter's busy-guard event, which nothing
  watches for a natively admitted turn (every relayed message since
  v0.22), so the turn ran on. The image's `relay_stop.py` (installed at
  preload) also stops that session's running turn through the authority
  that admitted it (`SessionAuthority.interrupt`), as Hermes' own
  controls stop a native turn.
- **Risk:** it wraps a private method (`RelayAdapter.on_interrupt`) and
  finds the session in the authorities' private state; an upstream change
  could bypass it.
- **Delete when:** upstream's relay Stop interrupts a natively admitted
  turn, proven by the Stop in `a_step_says_how_its_call_ended` and in
  `hermes_waits_out_model_preflight_deploying` without it.

## Hermes' tool workers can take an ended thread's interrupt

- **Shortcut:** Hermes keys a tool's interrupt by thread id and clears a
  worker's bit only as it ends, and a new thread reuses an ended one's
  id, so a cancelled review's bit can interrupt the next tool. The
  image's `tool_threads.py` clears a tool worker's bit as it starts.
- **Risk:** it replaces a pinned private function
  (`_registered_tool_worker`); an upstream change could bypass it.
- **Delete when:** upstream starts its worker clean:
  `hermes_tool_workers_start_clean`'s first assertion then fails, saying
  so.

## Hermes' hook gate knows a tool call by its provider's id alone

- **Shortcut:** Hermes skips a `pre_tool_call` or `post_tool_call`
  callback while the same callback still runs for the same call, and
  knows the call by its `tool_call_id` alone. Some providers name every
  response's first call alike (`call_0`), so two sessions calling a tool
  at once collide: the second's tool is blocked (`pre_tool_call` fails
  closed) or its step is lost. A delegated group's child ended without
  running its command this way. The image's `hook_gate.py` (installed at
  preload) adds the call's session and task to the key.
- **Risk:** it replaces a pinned private function
  (`plugins_dispatch._hook_call_identity`); an upstream rename stops the
  gateway at its preload (`AttributeError`), so every Hermes Docker test
  fails before such an image ships.
- **Delete when:** upstream's key names the session:
  `hermes_hooks_tell_sessions_apart`'s first assertion then fails, saying
  so.

## Hermes' steps are timed by their names

- **Shortcut:** Hermes logs nothing of how long its gateway's start and
  a turn's steps take, which is most of a wake's wait (FIN-1203). The
  image's `start_timing.py` (installed at preload) wraps a few of its
  functions by name, private ones among them (`GatewayRunner`'s start
  steps, `RelayAdapter.connect`, `AIAgent.__init__`,
  `_build_system_prompt`), and writes one `hermes.step` line per call,
  for each step's first three calls in a start.
- **Risk:** an upstream rename leaves a step untimed; the start says so
  once (`hermes.timing_missing`), and `a_cold_wake_by_its_steps` fails on
  it. The wrappers only time: each calls the function it wraps with what
  it was given.
- **Delete when:** Hermes logs its own start and turn steps on stderr, or
  FIN-1203's gateway-start and first-turn wins are settled and nothing
  reads these lines.

## Hermes' dashboard waits for a request

- **Shortcut:** pinned Hermes imports and mounts its dashboard
  (`hermes_cli.web_server`) as soon as its gateway is READY, beside a
  wake's first turn, and a computer serves no dashboard. The image's
  `dashboard_lazy.py` (installed at preload) replaces Hermes'
  `gateway.run_api.warm_gateway_dashboard` by name with one that does
  nothing, so the dashboard mounts on its first request, as Hermes' own
  `GatewayDashboardMount` already does for a request that comes first.
- **Risk:** a Hermes that renames the warm-up warms it again (slower
  wakes, nothing broken), and `hermes_dashboard_waits_for_a_request`
  fails on it. A Hermes that comes to need its dashboard mounted before
  the first request finds it unmounted.
- **Delete when:** Hermes no longer warms its dashboard at READY, or lets
  a gateway turn that off, proven by `hermes_dashboard_waits_for_a_request`
  passing without the patch.

## Hermes keeps its providers' variable names from its terminal

- **Shortcut:** Hermes withholds its providers' key names
  (`PERPLEXITY_API_KEY`…) from its terminal, so the image writes them to
  `credentials.sh` (images/hermes/boot/src/hermes.rs `credentials_sh`).
- **Risk:** a Hermes that scrubs them takes operator keys from agents.
- **Delete when:** Hermes lets a profile pass a name it keeps, or the
  catalog's names for those providers are ones it does not keep, proven
  by the hermes lane's stock curl finding `$PERPLEXITY_API_KEY` with no
  `credentials.sh`.

## An agent's execute_code makes its temp files in Hermes' home

- **Shortcut:** Hermes' execute_code drops `HERMES_SCRATCH_DIR`, so its
  temp files land in `/data/hermes/cache/scratch`, shared by every agent
  (`a_tools_temp_files_are_its_work` pins it).
- **Risk:** work moved to a sandbox of its own leaves them behind.
- **Delete when:** our terminal backend runs execute_code's scripts, or
  Hermes keeps its marker for them: `a_tools_temp_files_are_its_work`
  then fails, and holds the file to the work with the rest.

## An agent's own chat is found by its chat's label

- **Shortcut:** nothing on the platform says which chat is an agent's, so
  the bridge takes its owner's `<label>-chat` (images/bridge/src/api.rs
  `own_chat`; the CLI's `direct_label` finds the same).
- **Risk:** an agent made another way has no home chat until one is made
  with that label; a second chat of that label may be taken instead.
- **Delete when:** the agent fragment names its own chat (in its
  `meta`), and the bridge, the shell and the CLI read that.

## A Hermes release has no rollback

- **Shortcut:** a computer keeps `fragment_core::computer::SAVES_KEPT`
  saves, so soon none predates an image change: Hermes moves forward
  only.
- **Risk:** a bad Hermes stays until a fix; pinned back, it opens
  databases a newer one migrated.
- **Delete when:** a computer keeps the save its first start on a new
  image restored, apart from its three, until its next image change,
  and a pin back restores it.

## The agent's page derives the model an agent runs; the image does not say it

- **Shortcut:** nothing the image chooses reaches the platform, so the
  model rule is in hermes-boot (`MainModel::of`, `Tier::of`) and again in
  templates/agent/site/agent.js (`runs`).
- **Risk:** they drift, and the page names the wrong model.
- **Delete when:** the image says what each agent runs (`PUT
  /api/computer/agents/{a}/model` or the like), its owner's view
  carries it, and the page shows that.

## The swap's HTTPS is proven only under wrangler dev

- **Shortcut:** the lanes drive the swap (cell/src/computer.rs
  `egress_swap`) only through local interception to a fake upstream.
- **Risk:** a connection works in dev and not hosted.
- **Delete when:** the hosted lane makes one swapped call to a real
  provider from a computer on a preview deployment.

## The swap reads a request's body whole

- **Shortcut:** `egress_swap` reads up to `EGRESS_BODY_MAX_BYTES`
  before sending on.
- **Risk:** larger uploads are refused; large ones hold memory.
- **Delete when:** the swap streams the body (its length passed on),
  proven by an upload larger than the cap.

## An older release's key rows are priced as it priced them

- **Shortcut:** the book still prices the names the release before
  FIN-616's charges wrote (`fragment_core::price::LEGACY_KEYS`: its per
  call estimates and request-read parts, `elevenlabs:speech`,
  `fal:image` and the rest), so a row it queued just before a deploy is
  charged as it would have been.
- **Risk:** none, but code: no release writes these names any more.
- **Delete when:** the release after this one reaches production, so no
  queued row of the old names is left (`REF_KEEP_MS` has passed since).
- **Retire by:** 2026-12-31: likely met already (FIN-616's charges
  merged 2026-11-21).

## A vendor whose answer says no cost is charged an estimate

- **Shortcut:** an operator key whose vendor's answers say nothing is
  charged a call at an estimate (`price::DEFAULT_CHARGES`): Browser Use a
  session's start as five minutes, a task on a session it has too;
  ElevenLabs' music as a minute; Perplexity's Sonar at a search's price;
  fal's models other than Klein, xAI's videos and deferred images (their
  cost on a poll) and Firecrawl's crawls, batch scrapes and extracts (a
  running total on each poll) nothing. ElevenLabs' characters are priced
  at the multilingual models' rate, which its header doesn't tell from
  Flash's half; X's posts at $0.005, though X bills a post read again
  within 24 hours nothing and a user $0.010.
  A Grok chat streamed without `stream_options.include_usage` names no
  cost (the swap sends a request as it came), and an answer read whole
  past 8 MiB (a Grok image's, its images inline) is not read for its
  number: each is charged nothing.
- **Risk:** those calls charged above or below what they cost.
- **Delete when:** each is read from its vendor's own report: a poll's
  cost settled once per job (fal's queue: FIN-616's queue PR), a model's
  price per unit for each fal model, or a vendor's billing read back.

## An imported connection's refresh is unproven

- **Shortcut:** a connection's tokens are imported into Pipes once
  (cell/src/connections.rs), and Pipes is trusted to refresh them with
  the OAuth client the deployment's WorkOS integration uses
  (docs/pipes-browser-binding.md). Preview and production connect Google
  so, but no test or check shows a refresh: the e2e's Pipes is a fake.
- **Risk:** a connection stops answering swaps once its first access
  token expires (Google's live an hour), and reads `needs_reauthorization`.
- **Delete when:** a connection made through the browser-bound flow is
  seen answering a swap more than an hour after it was made, on preview
  or production.

## An agent's sync and deploy reach code.storage directly

- **Shortcut:** a computer's `fragment sync`, `deploy`, `rollback` and
  `drafts` hold a 15-minute repo token
  (`fragment_core::codestorage::guest_api`). On a box whose store is at a
  loopback address (macrofiche, docs/self-host.md seam 5) the guest
  reaches it through its egress, still with that token.
- **Risk:** a credential in a guest that otherwise holds none (decision
  43).
- **Delete when:** a computer's sync and deploy go through its API
  egress (the files and deploy routes, or an intercept that swaps the
  token in), proven by the hermes lane deploying an app from a chat.

## A wake from a snapshot waits for its guest to be heard (#362)

- **Shortcut:** a container restored from a snapshot may answer nothing
  (#362), so a snapshot start counts only once its guest reads its view
  within `fragment_core::computer::ALIVE_MS`, else it wakes from its
  save.
- **Risk:** a dead restore costs the wait and a restore.
- **Delete when:** Cloudflare fixes #362 and a preview round shows no
  `snapshot: "dead"`, or snapshots go (`FRAGMENT_COMPUTER_SNAPSHOTS=off`).
- **Retire by:** after "Archive saves beside FPAC disks": a computer on a
  disk starts from no snapshot.

## An export can fail when its computer saves three times as it is copied

- **Shortcut:** nothing holds the save an export copies; three newer
  saves delete it (`source_changed`, cell/src/export.rs).
- **Risk:** a busy person's export of a large `/data` fails.
- **Delete when:** the Computer DO holds a save until its export has
  copied it, with a test that saves three times mid-copy.

## Archive saves beside FPAC disks

- **Shortcut:** a computer keeps `/data` two ways. A computer on a disk
  (docs/computers.md, "A disk") keeps it in FPAC's checksummed blocks: a
  wake mounts it, with no restore, gate or snapshot, and it is saved only
  for its owner's export (taken awake, as that export asks). Every other
  computer is saved whole at each sleep and restored whole at each wake
  (its three saves, `cell/backups.mjs`, the restore gate, room to
  restore).
  Production puts no computer on a disk (`computers.disks` is empty
  there), and a computer moves onto one only at a sleep (FIN-851).
- **Why:** disks went to preview first (FIN-744): a computer moves onto
  one only once its image can, and production keeps the path it has run
  on until disks are turned on there.
- **Risk:** every fix to keeping a computer's files is two fixes, and
  three in the fortnight to 2026-12-08 went to the save path alone
  (#1563, #1773, #1797). A wake restores the whole disk before its agent
  answers.
- **Delete when:** production puts computers on disks, every computer of
  production and preview is on one (one that has not woken since is woken
  and put to sleep, which moves it: the operators' `POST
  /api/admin/computers/wake`, then `POST
  /api/admin/computers/sleep-running`), and a month has passed with no
  way back to saves. Then a sleep's save, a wake's restore and its gate,
  and room to restore go, and "A wake from a snapshot waits for its guest
  to be heard (#362)" with them. An export's save stays.
- **Retire by:** 2027-03-31: disks on in production by 2027-01-31, every
  computer moved by 2027-02-28.

## A SimpleX door's object is JavaScript in the cell's Worker

- **Shortcut:** the door's Durable Object and its container's egress
  (cell/door.mjs, its rules cell/door-rules.mjs) live in the cell's own
  Worker, as JavaScript, so the Wasm every fragment loads carries none of
  it (Paul, 2026-11-20: "pay for what you use"); the cell's Rust holds only
  its lever, its probe and its relay's target check (`DoorRelay`, which
  reuses `fragment_core::relay`). Its schema's steps are locked by its own test
  (door-rules.test.mjs), not `schema.lock`.
- **Risk:** every isolate of the cell still loads the module, and the
  door deploys only with the cell.
- **Delete when:** two Workers deploy in lockstep (M19, after its admin
  pilot): once the admin Worker has shipped, the door's object moves to a
  Worker of its own, bound to the cell.

## Two SimpleX doors: the computer's, and the connector's

- **Shortcut:** an agent's SimpleX may run two ways at once: the
  computer's (images/bridge/src/simplex, its door key and signed records
  posted as the agent into its `<label>-simplex` chat), and the
  connector's (templates/simplex on the platform's door, cell/door.mjs:
  no key, records the platform checks through `job.door`). Settings
  makes the connector for every new link, on every seat (D3, FIN-947);
  an always-on computer that does SimpleX keeps only the links made there
  before, and a chat moved from finite.computer, staged there to keep
  (FIN-463), until each moves.
- **Risk:** two paths to keep proven for one messenger. Files too: the
  door's runner shares the bridge's file rules (its bounds, notes and
  kinds, `simplex::run`) but keeps its own receiving and sending state
  (images/simplex-door/src/files.rs, main.rs), as its link is its own.
- **Delete when:** existing links move to doors (D4: `fragment operator
  simplex-move`, which moves each, its staged chats too), and the bridge's
  SimpleX module, its door key, its handover and the signed-record route
  are deleted (D5), 30 days after the last move.
- **Retire by:** 2027-01-31 (FIN-947): new links only on doors first,
  then the moves, then D5.

## SimpleX retains the computer's root trust and rewindable state

- **Shortcut:** the SimpleX door and cores (images/bridge/src/simplex)
  run beside an agent with passwordless sudo, their state in
  `/data/simplex`, rewound with the computer's saves.
- **Risk:** an injected agent reads the door key or drives the loopback
  bot API. **Delete when:** the agent has no sudo, or the bridge and
  cores run outside its root authority, with forged-owner tests.
- **Risk:** a restore to before a link loses the contact; a newer
  core's databases may not open in an older image. **Delete when:**
  messenger state no longer rewinds, and core upgrade and rollback are
  proved on real databases.
- **Risk:** no overall cap on cores, no voice text for search, no
  browser test of linking. **Delete when:** core resource limits,
  searchable voice text without double transcription, and browser
  coverage of linking and attribution close those gaps.
- **Retire by:** after "Two SimpleX doors: the computer's, and the
  connector's": no computer runs SimpleX then. Its core's upgrade and
  rollback, and voice text for search, are the door's too: filed again
  for it then.

## An app reads another as its viewer only for its owner, alone

- **Shortcut:** `job.read` (FIN-615, PR 16b) asks another fragment's query
  as the app's viewer only when that is its owner in person and the app is
  "Only you" (`Sharing::only_you`) with code only ever written at its
  owner's ask (`others_wrote`); for anyone else, an agent's run, once
  anyone else is in it, or once anyone else wrote its code, the step fails.
  An app's code is its editors', so a viewer who isn't its owner, or code
  someone else wrote, would read the viewer's things into what others hold
  (SHIP IT, 2026-11-26). `others_wrote` stays set: no way back. An app
  someone else wrote into before it was kept (this release) carries no
  mark, nor does a mutation's write an agent made for someone else (its
  pending row names no asker).
- **Risk:** a shared dashboard can't show each viewer their own other
  apps; an app anyone else once edited never reads again; an agent's run
  reads nothing (its caps would have to travel to the app it reads).
- **Delete when:** One Right Way's one ask (FIN-615, PR 10) lands: an app
  reading a viewer's other app asks that viewer once (Allow once / Always /
  No), and the read goes on with their word.

## An agent ends someone's ask by saying so

- **Shortcut:** an agent's `turn.end` in a chat closes the turn and
  every ask there it never claimed (cell/src/asks.rs), held at least
  `TURN_HOLD_MS` from its words, which is 0 (docs/api.md, "A place opens
  its agents' turns").
- **Risk:** an injected agent, on someone else's ask, says its turn
  ended and goes on with its owner's reach; the chat shows the turn
  ended. **Delete when:** Paul sets the hold (one constant), or the
  turn's end is its runtime's word rather than its computer's.

## An old bridge's turns route answers 404

- **Shortcut:** the egress answers `/api/computer/turns` 404 (cell/src/computer.rs
  `egress_api`), so a bridge from before FIN-615 PR 8, which tells its turns
  there, takes it as nothing to tell (its `unknown_ok`). Sent on through
  `asked`, someone else's ask could refuse it (403), which that bridge
  takes as its claim unanswered, and its turn would never run.
- **Risk:** none but one arm of code that nothing new calls.
- **Delete when:** every computer runs an image from FIN-615 PR 8 on.
- **Retire by:** 2027-01-15 (the images count, as for "An older CLI
  renames by its fragment.json").

## A card's answer resumes nothing

- **Shortcut:** a platform card's answer (docs/api.md, "One ask") is
  written where its fact lives and resumes nothing: the call that asked was
  refused, and its asker asks again. An answer starts no turn, neither its
  answerer's nor anyone's (`permit::ask_answer`).
- **Risk:** a person answers, then has to ask once more; Allow once waits
  for that next request.
- **Delete when:** the bridge (images/) carries a card's answer back to
  the turn that asked as its asker's (never its answerer's), with a test
  that an owner's Allow wakes nothing on their own authority.

## A paid call's charge is best effort

- **Shortcut:** billing never interrupts a call (decision 62), so model
  calls are charged after answering (cell/src/pipe.rs `settle`): no
  usage charges nothing (`ledger.unknown-usage`), a failed send is lost
  (`ledger.charge-lost`), the gate is a minute stale.
- **Risk:** calls given away: cents, against an agent never stopped.
- **Delete when:** a call with no usage is charged from what it streamed,
  and a failed send is kept and sent again.

## The price book is the core's defaults

- **Shortcut:** `configured_book` (cell/src/config.rs) starts from
  `PriceBook::defaults()`: Workers AI's prices and the margin are code.
- **Risk:** a self-deployer (decision 4) cannot change them unforked.
- **Delete when:** `xtask deploy` renders a price book from the
  deployment's config into a Worker variable `configured_book` reads,
  with a test of a book's change.

## A plan has two writers: the registry, and an operator's `plan` command

- **Shortcut:** besides the registry's push (cell/src/registry/orgs.rs),
  an operator may set a plan (`POST /api/ledger/{person}/plan`), as the
  e2e does to make a guest.
- **Risk:** an override is undone at the seat's next change.
- **Delete when:** the ledger's monthly allowance replaces plans' rules:
  the `plan` command goes, operators comp or end seats instead, and the
  e2e makes guests through seats.
- **Retire by:** 2027-03-31, with the billing rebuild (FIN-1090).

## A fragment's git repository is not metered, and storage is sampled daily

- **Shortcut:** `sample_storage` (cell/src/meter.rs) samples SQLite and
  blobs daily, not the code.storage repo (it publishes no size to us).
- **Risk:** git is free; a day's peak between samples is unbilled.
- **Delete when:** a repository's size is sampled as
  `Storage { class: git }` (code.storage reports it, or we host git),
  and samples run hourly.

## A run in flight and the platform's own writes go on past the overdraft

- **Shortcut:** past the overdraft (cell/src/meter.rs `writable`) a
  run in flight still writes, and so does `append_own`
  (cell/src/channels.rs).
- **Risk:** a run writes a read-only fragment for as long as it runs.
- **Delete when:** each step of a run asks the owner's standing before
  it writes (refused for good, so it replays after a top-up), with an
  e2e check; the platform's own records stay.

## A video's lost answer is made again only by a replay

- **Shortcut:** `job.ai.video` is one call of the AI binding
  (cell/src/ai.rs `step_video`), which answers when the video is made;
  the model catalog names no request to poll. Its try outlasts a making
  (15 minutes, cell/entry.mjs), and it is asked at most once an attempt
  (`making`): a try that never heard its answer (the object restarted
  mid-call, the try broke, the making took longer) fails for good, saying
  to replay.
- **Risk:** a video whose answer was lost may still be made, and billed
  by the catalog, charged to no one; a replay makes it again. The person
  pays for one.
- **Delete when:** the catalog answers a request id a step can poll (one
  step starts it, the next ones poll, as the celld era's did).

## An icon's drawings skip the AI Gateway

- **Shortcut:** `js::ai_run_form` calls the AI binding without the
  gateway, which refuses FLUX.2's multipart body.
- **Risk:** a drawing has no gateway log.
- **Delete when:** the gateway takes a form's body through the binding;
  then `ai_run_form` passes the gateway as `ai_run` does.

## Dev's cell is not the release's build

- **Shortcut:** the release's build takes about two minutes an edit, so
  `cargo xtask dev` builds the `devstack` profile without wasm-opt
  (xtask/src/build.rs `Profile::Dev`).
- **Risk:** what only the release's codegen shows surfaces in CI.
- **Delete when:** the release's build rebuilds a change to one of its
  files in seconds, and dev builds the release's again.

## The cell's Wasm budget raised to 8 MB

- **Shortcut:** `CELL_WASM_MAX_BYTES` (xtask/src/build.rs) is 8 MB
  (2026-11-30). It went 6.0 → 6.5 MB for launch week (10-14),
  6.6 MB for the restart fixes (11-03), and 7.5 MB for the
  finite.computer move (FIN-463: its Migrations object, about 143 KB)
  and the Vault (FIN-466, about 98 KB) (Paul, 11-10). The untangle pass
  (M6, M7) had just brought the cell back to 6.31 MB. On 11-30 master
  went red: #1581, #1583 and #1580 merged together, each measured
  alone with the box's Rust, and CI's newer Rust built 7,516,779 bytes.
  Paul's standing word is reliability before size: Wasm size doesn't
  gate shipping for now, so the budget went to 8 MB rather than a trim.
- **Risk:** slower isolate starts and less memory for every object, and
  an easier next raise. Every fragment's isolate carries machinery it
  never uses.
- **Delete when:** the cell is split into pieces of their own, so a
  fragment carries only its own machinery (Paul, 11-10: "eventually we
  should refactor so these are multiple workers not a monolith… why
  should every fragment need all this machinery"), and the move's code
  is removed (FIN-463's debt entry). An object leaves as a Wasm module
  of its own in the cell's Worker (decision 72): SearchIndex first
  (FIN-993), then the Computer (FIN-986), its egress staying the cell's,
  then the Registry (FIN-983); next the Migrations object and the
  export's archive builder.

## The admin Worker deploys after the cell, not with it

- **Shortcut:** a deploy is atomic for the cell (docs/MODEL.md, "Calls
  between releases"), but the operators' admin Worker (cell/src/admin.rs)
  deploys after it, from the same build and release, and is then probed
  (`/healthz/admin`; xtask/src/deploy.rs). Cloudflare deploys one Worker
  at a time, and each refuses a binding to a Worker that is not there:
  the cell's to the admin, the admin's to the cell's classes. So the
  admin goes second, and a deployment with none yet first gets one with
  no object binding (`admin_bare`). Nothing in the system reads from the
  admin, so it alone is let fall behind.
- **Risk:** in a deploy's seconds the objects refuse the old admin's
  calls (`deploying`); an admin deploy that fails fails the job with the
  cell live, and the operators' routes stay down until the next deploy.
  A class the cell adds and the admin binds in the same release would
  make the admin's deploy fail until the cell's is live: it is, by then.
  Deleting a branch deletes the admin first (it binds the cell's
  classes); whether Cloudflare also refuses to delete a Worker another
  binds as a service is untested.
- **Delete when:** Cloudflare deploys several Workers as one, or the
  admin moves back into the cell.

## Local nodes keep their computers apart through wrangler's and workerd's internals

- **Shortcut:** wrangler's teardown removes containers by image ID (other
  worktrees' too) and leaves workerd's sidecars, so crates/devstack/src/containers.rs labels
  each project's images (`scope_images`) and removes its leftovers by
  workerd's names and miniflare's layout (`remove`).
- **Risk:** a wrangler or workerd that changes them leaks containers.
- **Delete when:** wrangler removes a session's containers by its own
  label and its sidecars with them, or lets workerd drain at shutdown;
  then `scope_images` and `remove` go. Moving `WRANGLER_VERSION` checks
  it.

## A killed celld node's VMs are found by celld's naming

- **Shortcut:** a `celld dev` node reaps its krun engine's VMs when it
  stops and when it starts again on its project, but a run killed outright
  (a signal's `kill_started`) gives it no chance, and the engine keeps a VM
  until told. crates/devstack/src/celld.rs (`Engine::remove`) destroys the
  project's by the name celld gives them: its node is `dev-` and 12 hex of
  the SHA-256 of the project's canonical path (the fork's dev.rs), each
  container `celld-`, 6 hex of the SHA-256 of the node, `-` (its
  container.rs `node_prefix`). It destroys celld's image builder too
  (`celld-builder`, the fork's krun_build.rs) when the celld its label
  names (`<pid>-<start>`) is gone, holding the lock celld's build
  sessions take turns by (its `lock_path`: `celld-builder-<uid>-<12 hex of
  the socket's canonical path>.lock` in `/run/user/<uid>`): a run killed
  while its node built images left it holding 12 GiB of the engine's
  memory.
- **Risk:** a celld that names them otherwise leaves a killed run's VMs on
  the engine (its `vms_max` is 16), where its next start does not reap
  them: each e2e run is a project of its own.
- **Delete when:** celld reaps a dev node's containers and its builder by
  itself when its supervisor dies, or names them by a label devstack sets;
  then `remove` and its naming go. devstack's `a_projects_containers_are_named_as_celld_names_them`
  pins the naming as the fork has it; a celld that moves it must move
  that test too.

## A celld node's images stay in its krun engine

- **Shortcut:** the krun engine's API removes no image, so the images a
  `celld dev` node builds into it (the fork's `krun_build`) stay there
  after its run, and devstack removes none (crates/e2e main.rs
  `remove_leftovers`). Each is named by its content, unlabeled for the
  run's project (devstack's `write_local_config`, `own_images`), so a
  run on an unchanged tree loads nothing, and the engine gains an image
  only when an image's sources change.
- **Risk:** the engine's store, root's, grows by an image per change to
  an image's sources (a Hermes is 1.5 GB compressed) until someone clears
  it, on a box whose disk the other stacks share.
- **Delete when:** the engine removes an image (`DELETE
  /v1/images/<reference>`) and celld removes, at the end of a dev
  session's builds, the names of its images no deployment names.

## A local node's port is a front door of ours, past wrangler's proxy

- **Shortcut:** wrangler's proxy pools connections the runtime closes
  when idle, losing a request written as one closes, so a node's port is
  crates/devstack/src/front.rs, each connection passed to the runtime.
  It learns the runtime's address from wrangler's debug output
  (`reloadComplete`), so a node always logs at debug and never inherits
  `VSCODE_INSPECTOR_OPTIONS`, which silences those lines.
- **Risk:** the lines are wrangler's internals; a wrangler without them
  fails every node's start, loudly.
- **Delete when:** wrangler's proxy stops losing requests to its pool, or
  the node runs Miniflare itself with no proxy between: then front.rs,
  the debug level and `Node::start`'s readers go. The devstack's
  `front_door` and `debug_terminal` tests check a wrangler move.

## The e2e's computers have no internet

- **Shortcut:** with the internet on, local workerd's networking sidecar
  (`cloudflare/proxy-everything`) resolves even the hosts the platform
  intercepts through public DNS first, so a run's saves failed while
  public DNS did not answer (#1017). The e2e's fleet starts computers
  with it off (`FRAGMENT_COMPUTER_INTERNET=off`, crates/devstack's
  `Fleet::computer_internet`), and the sidecar answers them at once; its
  SimpleX doors too (`FRAGMENT_DOOR_INTERNET=off`), but for a run that
  names `simplex-link`, whose door links to SimpleX's servers for real.
  The computers lane checks it by dropping a sidecar's queries to public
  DNS (`containers::drop_public_dns`, which leans on the sidecar's mark
  for them).
- **Risk:** a run's computers do not run as a deployment's do, with the
  internet on: something a computer needs from the internet fails only
  on a preview.
- **Delete when:** the sidecar answers an intercepted name without
  asking public DNS (a draft upstream issue awaits Paul); then the fleet
  var, `computer_internet` and the lane's drop go.

## A computer pins the platform's names in its hosts file

- **Shortcut:** on Cloudflare, a container's DNS asks the public
  resolvers first even for a name the platform intercepts, and answers
  it only once they reply: from a location where they did not, every
  lookup of `model.fragment.internal` and `backups.sandbox.internal`
  failed for most of an hour (2026-12-04, FIN-1065). So each start names
  the runtime's address for those names (`FRAGMENT_INTERNAL_PIN`), and
  the image's first program writes them into `/etc/hosts` before anything
  looks one up (images/bridge/src/hosts.rs, #1730; docs/computers.md,
  "The platform's names"). A self-hosted box names none.
- **Risk:** it leans on the runtime's intercepts matching a request's
  name at any address, which we measured (preview, 2026-12-04) and
  Cloudflare does not document; its background check (`check`) pins the
  resolvers' answer when it differs, and says so. An agent with root can
  rewrite the file, and then waits on public DNS until its next start.
- **Delete when:** the same upstream fix as "The e2e's computers have no
  internet": the runtime answers an intercepted name without asking
  public DNS. Then `FRAGMENT_INTERNAL_PIN`, hosts.rs and the image's call
  of it go.

## The hosted lane runs part of the suite, and not from CI

- **Shortcut:** local workerd has no CPU, memory or subrequest limits
  and loses a Workflow's sleep in a crash, so those checks skip; the
  hosted lane (crates/e2e/src/hosted.rs) runs by hand.
- **Risk:** a limit, a resume or a vendor breaks unseen.
- **Delete when:** the hosted lane runs from CI against a branch
  deployment, sections that need a fake reaching targets on the
  deployment itself, and the local skips made there.

## A direct chat's label is its agent's, which a branch may lack room for

- **Shortcut:** a direct chat is `<agent's label>-chat`
  (cli/src/ask.rs `direct_label`), so the shell and the CLI find the
  same one; it may exceed a branch's `limits::LABEL_ROOM_MIN_BYTES`.
- **Risk:** on a branch, such an agent is refused its direct chat.
- **Delete when:** an agent's label is held, where it is made, to the
  room every deployment leaves less `-chat`, or a direct chat is found
  by its members.

## A wipe finds a person's fragments through their lists

- **Shortcut:** a wipe finds what a person owns through their and their
  agents' lists (cell/src/ended.rs); no index names them all.
- **Risk:** a fragment its owner's list never took outlives its owner.
- **Delete when:** the registry (or a per-person index) records each
  fragment as it is made, and the wipe reads it beside the lists.

## An agent made later joins best effort

- **Shortcut:** `members::agent_made` (cell/src/members.rs) asks each
  fragment once, with no outbox (decision 64).
- **Risk:** a fragment that missed it leaves the agent off its rosters.
- **Delete when:** an outbox carries it (the person's list, retrying on
  its alarm), or a fragment reconciles a person's agents as it is read.

## The Registry keeps `invite_claims`, which nothing reads

- **Shortcut:** invites mailed before decision 63 (role NULL) ran out by
  2026-11-22 (`INVITE_TTL_S` after that release reached production), so
  a sign-in meets none now and the Registry's alarm retries no claim of
  one (FIN-1176). Their kept claims' table, `invite_claims`, stays: the
  release before this one reads and writes it at every sign-in and alarm,
  and a step that drops it is forward only.
- **Risk:** none: a table nothing reads.
- **Delete when:** production runs a release without `meet_invites` (no
  rollback wanted past it), by 2026-12-31: a Registry step drops
  `invite_claims` and its index.

## The finite.computer move (FIN-463)

- **Shortcut:** fragment carries, for the move of finite.computer's
  agents (docs/migrations.md): a `Migrations` Durable Object (one, with
  its schema steps), its routes (`/api/migrations/*`, on the wire, and
  `/api/admin/migrations`), `fragment_proto::migrations` and
  `fragment_core::migrations`, the `STAGE` R2 bucket and its lifecycle
  rules in `xtask deploy`, the stage's reads (one zip by ranges; no
  mount), the mover's npub in the config (`migrations.mover`; it signs
  with its own key, so fragment holds no secret for it), the secrets
  hand-off (F11: the Vault entries it made are their person's, and stay;
  the Vault's `receipts` table is the move's),
  the e2e lane `move` and the fake mover;
  and, from its other PRs, the page `/move`, the welcome's slot, the
  notices owner, the sign-in call (`signin.rs`), `Source::Stage` and
  `fragment stage` in the CLI, the `finite-computer` layout and profile
  of the `import-agent-home` skill, the vault's `nostr_nsec`
  purpose, and the egress's hold on a stage read (`HEARD`, FIN-868).
  finite-mono carries `finite-mover`, `finite-mover-host`,
  their keys, its database role, Core's `moved` column and two CLI
  subcommands. For self-hosted boxes: the box config's `migrations`,
  binding by email (`FRAGMENT_MIGRATIONS_BINDS_BY`, `email_key`), the
  move's celld e2e rung, docs/self-host/move-agents.md, and finite-mono's
  box mover (`finite-mover box`).
- **Risk:** Wasm while it lives; one more global object asked by
  `GET /api/notices` (with F4); the mover's key can upload a stage for
  an old agent it was told to stage, into a consenting person's new
  agent. It holds no bucket credential and reads no stage.
- **Delete when:** every roster agent is `moved`, `withdrawn` or
  `expired`, phase 2's 90 days have passed, and no move is `held`, on
  finite.chat and on every self-hosted box that moved agents (every
  box's moves ended). Then, in order:
  1. Turn the mover off; remove `migrations` from the config, and from
     each box's config (the box config then refuses it again).
  2. Delete the class with a `deleted_classes` tag (xtask learns to
     retire a class's steps from `schema.lock`).
  3. Retire its wire facts in `wire.retired`.
  4. Remove `/move`, the welcome's slot, the notices owner and the
     sign-in call.
  5. Remove `Source::Stage`, `fragment stage`, and the `finite-computer`
     layout and profile, once the general rules of its brains are taken
     out of it (docs/migrations.md, "What the next migration keeps").
  6. Remove `finite-chat-archive/1` once phase 0 ends.
  7. Remove the vault's `nostr_nsec` purpose and what it holds, and the
     Vault's `receipts` table (a step that drops it) with `vault/handoff`.
  8. Delete the `STAGE` bucket (Paul).
  9. Remove the SPECIAL-CASE-INVENTORY row and this entry.
  10. In finite-mono: the mover and the box mover, the host reader, the
      database role and the ssh account.

  What stays: `fragment home`, the `import-agent-home` skill and its
  `hermes` layout, must-answer notices, the comp's `until`, the vault,
  the wire's bytes answer, and "What the next migration keeps".

## The registry is one Durable Object for the fleet

- **Shortcut:** every signed request resolves its key or session live in
  the one `Registry` (cell/src/registry.rs), so a revocation holds at
  once.
- **Risk:** throughput (500 to 1,000 requests a second) and distance.
- **Delete when:** its load comes (past 200 a second, or p99 past
  20 ms): the shell's sidebar in one request; then sessions and keys in
  objects of their own, each lookup still one live round trip, so no
  cache outlives a revocation.

## Objects made before versioned schemas

- **Shortcut:** `fragment_core::migrate::adopt` takes an object from
  before 2026-10-19 whose tables are step 1's (`Class::variants`); any
  other refuses every call (`schema_refused`). An operator's wake
  (`POST /api/admin/objects/{class}/wake`) starts one no call has.
- **Risk:** such objects stay refused; a Registry refuses everything.
- **Delete when:** every object of the deployments made before
  2026-10-19 (preview.finite.build, finite.chat) has been woken by
  `fragment operator wake`, each answering ready; `adopt` and the wake
  route then go together.
- **Retire by:** 2027-01-31: one wake pass on each deployment, an
  operator's to run.

## An app facet's operation ledger has no schema version

- **Shortcut:** an app facet's database is its author's, so
  `_fragment_ops` is `CREATE TABLE IF NOT EXISTS` in each app facet
  (cell/platform.mjs), outside the steps and the schema lock.
- **Risk:** a new column breaks every older facet's mutations.
- **Delete when:** the facet's ledger takes versioned steps of its own,
  or its shape is held by a check as the platform objects' are.

## The browser half of web push is not driven by a test

- **Shortcut:** the lanes subscribe through `__push-sub` or a fake
  `PushManager`; `__sw.js` and `alerts-sw.js` meet no real push service.
- **Risk:** subscribing or a notification breaks unnoticed.
- **Delete when:** a manual check on a hosted fleet is recorded, or a
  browser test can run with a local push service.

## A chat the shell frames is "looked at" while the shell is

- **Shortcut:** a chat page's `looking` is its document's visibility
  (templates/chat/site/chat.js), true in a hidden shell pane.
- **Risk:** a reply to a hidden chat is not pushed.
- **Delete when:** the shell tells each frame whether it is shown.

## A chat's unread count counts its person's own messages

- **Shortcut:** `unread` counts search entries after a mark
  (cell/src/principal.rs), and `search_log` names no author.
- **Risk:** a message sent from elsewhere counts as unread.
- **Delete when:** search entries carry their principal (a schema step,
  the lists sent again), and the count leaves out the person's own.

## A busy chat's push pauses itself

- **Shortcut:** the chat's push (`notify_reply`) is a trigger, paused
  past `limits::TRIGGERED_RUNS_PER_HOUR` like any other.
- **Risk:** a chatty agent's chat stops pushing until `fragment unpause`.
- **Delete when:** a trigger's breaker counts runs that fail or loop
  (or a pause expires), or a chat's push fires once a turn.

## A chat's page not framed by its owner learns a rename at the agent's next turn

- **Shortcut:** no live event tells a page that an agent's fragment
  changed its face, so outside its owner's shell a chat page reads
  `__people` again only as a turn ends (templates/chat/site/chat.js
  `again`).
- **Risk:** others see an agent's old name until it speaks.
- **Delete when:** a fragment's pages hear its agents' face changes (an
  agent fragment's install telling the chats it is in).

## The effects sweep has no fault-injection test

- **Shortcut:** effects pending across a crash are settled by the next
  activation (cell/src/channels.rs `sweep`); no test crashes there.
- **Risk:** a wrong sweep loses records after such a crash.
- **Delete when:** a test build of the cell offers a fault point after
  the facet call, and an e2e kills the node there and finds the records
  after restart.

## A channel's retention is not declarable

- **Shortcut:** an app channel keeps every record, a postable one its
  newest `limits::POSTED_KEPT` (100,000) or `limits::POSTED_BYTES_MAX`
  (512 MiB of bodies), whichever comes first (cell/src/channels.rs
  `make_room`; FIN-415). A chat keeps that much on each of `chat` and
  `work`.
- **Risk:** app channels grow without bound; a chat past either bound on
  a channel loses its start (a tool-heavy turn writes 20 to 60 `work`
  records, so old turns lose their steps first; records near 64 KiB reach
  the byte bound at about 8,000).
- **Delete when:** `fragment.json` can declare a channel's retention
  (count or age) under a platform ceiling, enforced and tested.

## Search finds a chat's newest messages only

- **Shortcut:** a fragment's search log and each person's list keep its
  newest `limits::SEARCH_ENTRIES_PER_FRAGMENT_MAX` (10,000) messages,
  a tenth of what a chat keeps (cell/src/search.rs, principal.rs). A
  person's list holds `limits::SEARCH_ENTRIES_MAX` (100,000) in all, so
  one chat as long as it may be would push every other out.
- **Risk:** a message a long chat still shows is not found by search.
- **Delete when:** a person's search reads each fragment's own index
  (no copy bounded by the person's total), or Paul states the limit as
  policy.

## A draft past its pace has no e2e

- **Shortcut:** `draft_api` (cell/src/channels.rs) refuses drafts past
  `limits::PRESENCE_PER_S`; no lane sends one.
- **Risk:** a change drops the pace, and nothing says so.
- **Delete when:** a lane checks that a draft past the pace is refused.

## Running runs are checked a few at a time

- **Shortcut:** the backstop checks the `RECONCILE_BATCH`
  longest-running runs per alarm (cell/src/jobs.rs).
- **Risk:** behind long sleepers, a stuck run stays `running`.
- **Delete when:** the pass takes the least recently checked runs, or
  the Workflow reports its own end from a `finally` step.

## An app's database answers to the app's own code alone

- **Shortcut:** workerd gives the supervisor no hold on a facet's
  SQLite, so `APP_DB_MAX_BYTES` and the export's `__dump` run in the
  app's own realm (cell/platform.mjs), which it can patch; the meter
  cannot see the database.
- **Risk:** unbilled, unbounded app SQLite; an export the app shaped.
- **Delete when:** the runtime lets the supervisor bound and read a
  facet's database itself, the meter samples it and the export reads
  it, with a test of a query that writes past the cap.

## A blob upload is one request, and the CLI holds whole files

- **Shortcut:** a blob is one request of at most 256 MiB from a
  computer, and of at most the deployment's `upload_max_bytes` (its
  zone's limit: 100 MB on Free and Pro) from a person (cell/src/lib.rs
  `blob_length`), and the CLI reads files whole.
- **Risk:** large files fail whole, or cannot upload at all.
- **Delete when:** uploads go in resumable parts (R2 multipart under the
  zone's limit, tested with a 150 MB file) or by signed URL, and the CLI
  streams files from disk.

## A bad upload can delete a good copy of the same blob

- **Shortcut:** bytes that do not hash to their sha are deleted under
  that key (cell/src/blobs.rs), racing a right upload of it.
- **Risk:** an editor's bad upload empties a pointer.
- **Delete when:** uploads land under a temporary key and move to the
  content key only once verified.

## Blobs in git history lose their bytes after the grace period

- **Shortcut:** blobs no branch names for the grace period are
  collected (cell/src/blobs.rs).
- **Risk:** a rollback past it serves pointers to nothing.
- **Delete when:** someone needs old versions of large files, and a
  per-fragment policy keeps those the last N live commits name.

## The hosted fleet's files depend on code.storage, a hosted service

- **Shortcut:** the hosted fleet's files live in code.storage through
  its REST API (cell/src/cs.rs, cli/src/sync/). A self-hosted box has
  its twin, macrofiche, which answers the same routes and passes the
  e2e (docs/self-host.md, seam 5); the hosted fleet does not run it.
- **Risk:** one outage of code.storage stops every hosted fragment's
  files.
- **Delete when:** the hosted fleet's files live in a store we run
  (macrofiche on our own machines, proven by the whole e2e on it and a
  carry of every repo with its history), or files move to Cloudflare
  Artifacts once it has a commit API or reaches GA (decision 1).

## The cell signs code.storage tokens for any repo a fragment names

- **Shortcut:** a repo's id is code.storage's, so `codestorage_token`
  (cell/src/keys.rs) signs for any repo the supervisor names. macrofiche
  takes the same tokens (one org key for every repo), so a self-hosted
  box carries this as it is.
- **Risk:** a tricked supervisor gets another fragment's repo.
- **Delete when:** tokens are signed only for the repo the fragment's
  creation recorded, checked on every token, with a test.

## `fragment rollback` right after a two-step deploy picks its first step

- **Shortcut:** a diverged deploy is a restore, then a merge
  (`Promotion::RestoreThenMerge`); a bare rollback takes live's previous
  commit (cli/src/main.rs).
- **Risk:** it restores what the earlier rollback undid.
- **Delete when:** rollback's default skips a deploy's first step, or
  code.storage merges with the source's tree.

## A socket opened with a key outlives that key's revocation

- **Shortcut:** a `__live` socket re-resolves its key only at a frame
  after `LIVE_IDENTITY_MS` (cell/src/live.rs); `__watch` never does.
- **Risk:** a revoked key keeps a read-only feed it already had.
- **Delete when:** revoking a key closes the sockets tagged with it,
  with an e2e check, or every socket re-resolves its key on a timer.

## A fragment's sign-in can be forced to someone else's session

- **Shortcut:** `__signin?token=` (cell/src/auth.rs) takes any
  redemption, checking nothing the browser began.
- **Risk:** login CSRF on a fragment; no one's own data is reached.
- **Delete when:** `__signin` sets a nonce cookie the redemption must
  carry, with an e2e that redeems another browser's token and is refused.

## An app's own answers may set cookies named as the platform's

- **Shortcut:** an app's `Set-Cookie`s pass through (cell/src/js.rs
  `Facet::fetch`), `fragment_site`, `fragment_anon` and `fragview` (their
  `__Host-` names over https) too.
- **Risk:** only to its own fragment's visitors' sessions: over https each
  is a `__Host-` cookie, which no other fragment's page or answer can set
  (docs/api.md).
- **Delete when:** the router strips the platform's cookie names from an
  app's answer, with an e2e app that tries.

## Preview cards drive Browser Rendering over a CDP client of our own

- **Shortcut:** a card's shot (cell/src/card.rs `take`, `Cdp`) drives a
  session to hear the page's errors (`card::Heard`), which a quick
  action does not return and `wrangler dev` cannot run.
- **Risk:** a change to the session routes fails every shot.
- **Delete when:** a quick action reports what the page said as it
  loaded (or the report comes from elsewhere), runs locally (or a fake
  stands in), and the cell's compatibility date reaches 2026-03-24:
  then `take` is one `quickAction("screenshot", …)`, and `Cdp`, the
  session and `billed_ms`'s keep-alive go.

## Two imports into one session archive at once agree last-writer-wins

- **Shortcut:** `fragment session import` commits each batch of
  conversations as upserts on whatever head main has
  (cli/src/session/mod.rs `commit`).
- **Risk:** two imports of one conversation at once keep the last one's
  file, which may be the older copy; the indexes describe whichever file
  stands (each entry names its file's commit). Nothing is lost:
  importing the newer copy again replaces it.
- **Delete when:** each batch's commit compares and swaps each file it
  replaces, made again from main when it loses (keeping the newer).

## The computer's view carries two fixed routes beside the list

- **Shortcut:** beside its list of routes (`choices`, `default`), the
  view's `models` keeps `cheap`, `medium`, `fallback`, `vision` and
  `routes.{cheap,medium}` (fragment_core::models `VIEW_ROUTES`,
  `Models::ids_by_name`; fragment_proto `ModelIds`, `TierRoutes`,
  `TierRoute`): each the route of that name, else the deployment's
  default, and the default's fallback and vision. An image older than
  the list (FIN-1185) decodes them as required fields, and nothing else.
- **Risk:** the only place the cell's code names a route; an older image
  runs an agent on a route of any other name on the default, silently, so
  production's config offers no third route until production's pinned
  image reads the list.
- **Delete when:** every deployment's pinned image (production, preview,
  each self-hosted box's) reads `choices`, and by 2027-01-31; then the
  view drops the five fields, `TierRoutes`, `TierRoute` and
  `VIEW_ROUTES`'s use in `ids_by_name`.
- **Retire by:** 2027-01-31 (FIN-1185), self-hosted boxes too.

## Model configs of the four-slot shape are read through a converter

- **Shortcut:** xtask reads a deployment's `models` naming `cheap`,
  `medium`, `fallback` and `vision` as the routes they meant
  (fragment_core::models `legacy`, crates/devstack/src/models.rs `cell`); the e2e's
  configs and most of core's model tests are of that shape.
- **Risk:** two shapes of one config; an error names `models.slots.<x>`
  for a file that wrote `models.<x>`.
- **Delete when:** fragment-deploy's `preview.jsonc` and
  `production.jsonc`, deploy/example.jsonc, docs/self-host.md and the
  e2e's configs name routes; then `legacy` goes and its tests read lists.
- **Retire by:** 2027-01-15.

## An older bridge reads the state's snapshot, not its log

- **Shortcut:** the bridge appends each step's change to `state.log`
  beside `state.json` (`images/bridge/src/store.rs`). A bridge from
  before the log reads `state.json` alone. A save under an answered hold
  holds the state whole in `state.json`, because the answer waits for
  the log to be written into it. A rollback from such a save loses
  nothing. Two kinds of `/data` can still hold steps in the log only: a
  save whose hold went unanswered (the DO saves anyway after
  `HOLD_WAIT_MS`), and a `/data` a container kept without a save (a
  self-hosted node after a crash). An older bridge starts from the
  snapshot, as of the last compaction, at most the log's room behind.
- **Risk:** that older bridge goes back to the snapshot, as a restore
  of an earlier save does. It reads those chats again and runs nothing
  twice (P1), since the journal is the authority. It misreads nothing:
  the snapshot is in the format it wrote.
- **Delete when:** no computer can be pinned to an image whose bridge
  predates the log.
- **Retire by:** 2027-01-15 (the images count, as for "An older CLI
  renames by its fragment.json").

## A Telegram setup in a tab of its own offers no Vault bot

- **Shortcut:** a Vault secret is lent to a fragment only on its
  person's word: from the platform's own pages or their key, never a
  fragment's page (docs/secrets.md). The Telegram connector's setup page
  asks Settings, which framed it, to lend the bot it offered
  (`vault-lend`, frame-messages.js). Where that frame cannot sign in (Safari's cookie
  rule), the page opens in a tab of its own, with no Settings to ask
  (`noopener`), so it does not offer the Vault's bot there and asks for
  a token instead (`templates/telegram/site/setup.js` `VAULT`).
- **Risk:** a person whose browser cannot sign in the frame, with a bot
  moved from finite.computer, pastes its token (from @BotFather) instead
  of reusing the one in their Vault; the Vault keeps it until they remove
  it. Nothing is lost or exposed.
- **Delete when:** Settings itself offers the lend where no frame can ask
  (a Use it of its own in the setup dialog's note, or a lend token a tab
  carries), or every supported browser signs in the frame.

## A Vault row keeps the move's claim column

- **Shortcut:** the move of a secret out of a Vault (`fromVault`) is gone
  (FIN-615, PR 13, in production since 2026-11-30), and so is a set
  value's clearing of the claim a move left (FIN-1176): no release that
  reads a claim can be rolled back to. The column, `secrets.claim`, stays:
  the release before this one still clears it as it sets a value, and a
  step that drops it is forward only.
- **Risk:** none: a column nothing reads or writes.
- **Delete when:** production runs a release that writes no claim (no
  rollback wanted past it), by 2026-12-31: a Vault step drops the column.

## An app that needs its owner's key says so only in its run

- **Shortcut:** an app whose `job.fetch` names `{{KEY}}` it holds none
  of, and its owner's Vault lends it none, fails that step: "This app
  needs KEY. Its owner can lend it from their Vault, or an editor can set
  the app's own." (`cell/src/jobs.rs` `lent`; SHIP IT, 2026-11-26.) No
  one is asked: its owner learns of it from a run, or from whoever reads
  it.
- **Risk:** an editor who isn't its owner sees the app fail and must tell
  the owner themselves. Nothing is lent without the owner's word.
- **Delete when:** One Right Way's one ask (FIN-615, PR 10) lands: the
  failure becomes a card to the owner, Lend it or No.

## A team brain's catch-up keeps its base in a file

- **Shortcut:** a brain made from the old Finite holds
  `imported-from-finite.json`: which version of each page it took, and
  which folders it shares, each with the newest copy taken from it. Each
  later teammate's catch-up reads it as the base of its three-way
  comparison and writes it again
  (`import-agent-home/profiles/finite-computer.brains.py`, FIN-774). The
  comparison is the skill's Python, which the agent runs as the profile
  says, not a `fragment` command.
- **Why:** the brain's own commits are the record of what came in, but an
  agent can't read them: `fragment` reads `main` as it is now, never a
  file at an earlier commit nor `main`'s commit messages (FIN-780). A
  command would also wait for a CLI release.
- **Risk:** a person can edit or delete the file: a deleted one makes the
  next import compare by hand (`NO RECORD`), and an edited one stops it
  (`STOP`). Two teammates catching up within the same few seconds can
  lose one's record entries (they heal at the next catch-up), or one's
  new page can replace the other's at the same path. A page a person
  deletes in the seconds between a catch-up's pull and its push, after
  the catch-up updated it, comes back (the sync's local change wins over
  a remote delete). Either way, the bytes stay in the brain's history. Nothing in a test runs the profile's text itself,
  only the helper (`crates/templates/tests/import_brains.rs`).
- **Delete when:** an agent can list `main`'s commits and read a file at
  one (FIN-780). Then each import's commit names its old brain, its
  sequence and the folders its copy could read, the page at the last
  import's commit is the base, and the file goes.

## A box's release is packed by hand

- **Shortcut:** a box's release is made by `cargo xtask box pack` on a
  Linux machine of its architecture and of the box's glibc or older
  (Debian 13 for a Mac's box), with a celld built there from the fork's
  default branch (xtask/src/box_pack.rs), and the agents' image it names
  pushed by hand, and handed to the box's operator. CI publishes none.
- **Why:** the box needed to run master with no patch and no checkout
  first (FIN-962); publishing on a tag, with celld built at a pinned
  commit on x86_64 and arm64 runners, is its own change.
- **Risk:** a release is as good as the machine and the celld it was
  packed with: its manifest records the commit, the celld's version and
  each file's SHA-256, but nothing attests where it was built.
- **Delete when:** CI packs and publishes the box's release on a tag, its
  celld built at a pinned fork commit for each architecture and its
  agents' image built natively for each, pushed to a public registry by
  digest with its provenance attested, and the install steps download it
  from there.

## Wake subscriptions that name a computer

- **Shortcut:** a wake subscription made before wakes went to agents
  names the computer it wakes (`computer:<id>`), not its agent's
  fragment (`agent:<name>`). The outbox's drain wakes that computer
  itself (cell/src/deliveries.rs `Waking::Computer`), and a record its
  agent posts wakes it not, as for an `agent:` row
  (cell/src/subscriptions.rs `outbox_record`). Its
  listing shows it as no wake, with no `url`, so its agent's bridge
  makes it again as it next follows the channel (images/bridge/src/driver.rs
  `ensure_wake`), and that subscribe turns the old row into the new
  one, its id kept (cell/src/runs_on.rs `subscribe`, `COMPUTER_WAKE_PREFIX`).
- **Why:** the row names a computer, and a computer runs several agents:
  only the registry can say which agent fragment it was made for, so no
  schema step can rewrite it, and the bridge makes a wake subscription
  only where its listing shows none.
- **Risk:** until its agent's computer next starts, a record wakes the
  computer the row names, as it did before; one its agent left since is
  woken for nothing, as before.
- **Delete when:** by 2027-01-31. A Fragment step deletes the `computer:`
  rows left (`DELETE FROM subs WHERE url LIKE 'computer:%'`): their
  agents' computers have not started since this release, and their
  bridges make them again when they next do, the first record before
  that waking none (its owner's shell pre-wakes the computer as they open
  the chat). `COMPUTER_WAKE_PREFIX`, `Waking::Computer`, that clause, the
  listing's check, `subscribe`'s update and delete, and the test fleet's
  `legacy-wake` lever go with it.

## An agent's long job keeps its computer awake

- **Shortcut:** an agent's job that outlives its turn (a crawl, a long
  build) runs on its computer, which an awake hold keeps awake up to 8
  hours an ask (FIN-1198; docs/computers.md, "Awake holds";
  crates/core/src/computer/lifecycle/awake_hold.rs). The lifecycle keeps
  it beside the bridge's 2 hours for work left running.
- **Why:** an agent is state that runs where it is needed, and a computer
  should be awake only while a turn needs it. Until a job can run
  elsewhere and report back, a computer awake is the only place it can
  run. The hold is bounded, asked from a turn alone, and told to its
  owner with Stop throughout. The alternative, always on, is unbounded
  and unseen.
- **Risk:** a computer an agent keeps awake costs its owner while it
  holds, to its end, even if the job finished early and the agent never
  ended it. A crash or a restart loses the job, as it always did.
- **Delete when:** an agent's long job runs off its computer (a job its
  fragment's platform runs, that reports back), and always on is gone
  with it. Then `fragment awake`, its route and the lifecycle's holds go
  together.

## The shell is JavaScript beside its first TypeScript

- **Shortcut:** cell/shell's modules are JavaScript, unchecked, beside
  the TypeScript that `cargo xtask check` type-checks (place.ts, and the
  wire's types, wire.ts). A new module is TypeScript; an old one
  becomes TypeScript on its own, with a change to it big enough to
  carry it (FIN-1266), not in one rewrite.
- **Why:** the shell is about 50 modules and 880 KB written over a year;
  a rewrite at once would hold every other shell change for weeks, and
  leave finite.chat frozen while it lands. esbuild bundles both alike, so
  each module can move on its own (crates/templates/bundle.rs).
- **Risk:** a call from JavaScript into a typed module is not checked: a
  wrong argument fails as it always did, at run time, in the e2e or for
  a person.
- **Delete when:** no `.js` module of cell/shell is left but the service
  worker (`alerts-sw.js`, a classic script) and `vendor/`, and
  `checkJs` has nothing to check.
- **Retire by:** 2027-06-30.

## A chat page tells a shell twice what it held at its hello

- **Shortcut:** a chat page whose hello (`agents?`) says it holds
  something (`busy`) tells `busy` again right after it
  (templates/chat/site/chat.js, the hello).
- **Why:** a shell of an older release takes every hello as a page that
  holds nothing, and would reload over a file chosen before the page's
  first frame; a shell open across a deploy can frame a newer page.
- **Risk:** none past one more message per hello that holds something.
- **Delete when:** production has served a hello's `busy` for a week:
  every shell open then has reloaded into a release that reads it.
- **Retire by:** 2027-01-31.

## Telegram's connect takes a `platform` it does not read

- **Shortcut:** the Telegram connector's `connect` keeps `platform` in
  its input's schema (templates/telegram/fragment.json) and never reads
  it: its webhook goes to the inbox the platform says (`job.inbox`,
  FIN-1294).
- **Why:** a setup page loaded before that release still sends it, and
  an input with a property its schema lacks is refused (400), so its
  Connect would fail.
- **Risk:** none: an unread string of at most 200 characters.
- **Delete when:** production has served the page that sends none for a
  week: every page open then has reloaded.
- **Retire by:** 2027-01-31.

## Preview's private homes run a render no branch builds

- **Shortcut:** preview's private homes (FIN-622) run a cell, an identity
  door and a config made by `cargo xtask home render` from an open draft
  (#1835) and commits never pushed, packed into each home's image by hand
  on its host with home scripts that are not on sandcastle's main. Nothing
  on `master` builds what they run, and their config is a file edited by
  hand.
- **Why:** they were the first proof that a home boots measured, attests,
  opens its disk and sleeps (FIN-1254, gap 1). A home that is the
  self-hosted box's release, built by CI, with its box config and a host's
  binding, is its own work (FIN-1222), and a paying person's home waits
  for it (decided 2026-12-28).
- **Risk:** a fix on `master` reaches them only by hand, and no one can
  rebuild what they run. Preview alone, and they hold nothing that must
  be kept: they are torn down and made fresh, not moved.
- **Delete when:** a private home runs a box release CI built, its box
  config and its host's binding alone; preview's homes are made fresh
  that way; and the render, its draft and those commits are gone.
- **Retire by:** 2027-02-28 (FIN-1222).

## A private home keeps its door's accounts, git and certificates on its host's disk

- **Shortcut:** a private home's cells are in its sealed bucket, but its
  identity door's accounts (each person's passkeys: the door's
  `passkeys.state_dir`, crates/identity-door), its macrofiche git and its
  TLS certificates are on a data disk its host attaches, encrypted with
  the home's key, with no backup.
- **Why:** the door keeps its accounts in files; putting them in the
  sealed bucket is FIN-1254's gap 12, and macrofiche's git there is
  FPAC's.
- **Risk:** the host cannot read the disk, but can lose or delete it. A
  lost disk loses the door's records of every account and its passkeys
  (crates/identity-door/src/passkeys/store.rs), so the passkeys people's
  devices still hold open nothing: none of them can sign in to what is
  still in its bucket. It loses its git too; certificates are only issued
  again.
- **Delete when:** the door's accounts and macrofiche's git are in the
  home's sealed bucket (FIN-1254, gap 12; FPAC), and its disk holds
  nothing a boot does not make again.

## Which private home is whose is a list in the deploy config

- **Shortcut:** a deployment's private homes are a list in its deploy
  config (`private_homes.homes`, `FRAGMENT_PRIVATE_HOMES`: `[{npub,
  door}]`, at most 64; `fragment_core::private_home`), read by the cell
  as it starts. Making, moving or ending a home is an edit to that
  config and a deploy. The registry learns a home's origin only once the
  home pairs a key there (docs/api.md, "Places"); whose home it is, and
  whether it is listed, is the config's.
- **Why:** the first homes are the deployment's operators' own, a
  handful, each made by hand (FIN-622). A home made when a person asks
  needs a row the registry keeps.
- **Risk:** each change waits on someone editing the config and a
  deploy. A home ended but still listed keeps its New private agent for
  its person, and its door in every shell's `frame-src`, until then. A
  65th home is refused by `cargo xtask deploy` (xtask/src/deploy.rs);
  a list past 64 that reached the cell another way would panic it.
- **Delete when:** a home is a registry row, made, moved and ended
  through the registry's routes (FIN-622), and `FRAGMENT_PRIVATE_HOMES`
  is gone.

## finite.chat frames a private home's page

- **Shortcut:** a person's private home shows in finite.chat's sidebar as
  a row that frames the home's own page (cell/shell/shell.js,
  `openPrivateHome`), which the home allows by `FRAGMENT_EMBEDDED_BY`
  (docs/api.md, "Embedded") and its door by `passkeys.embedded_by`, two
  settings that must name the same origin. Places are the other way a
  home and finite.chat meet (docs/api.md, "Places"), the other way
  round: the home's own shell shows finite.chat's things through a key
  it holds there.
- **Why:** framing was how a person first saw their home from finite.chat
  (FIN-622). Places came after (FIN-1266), and their redirect, which
  takes a home's owner from finite.chat's sign-in to their home, is not
  built yet.
- **Risk:** two ways to show one home, each with its own rules. A framed
  page can be laid under the embedder's clicks, so every grant there is
  pressed in the home's own tab (cell/shell/embedded.js), and its
  sign-in keeps cookies partitioned under the embedder (`auth::Jar`).
- **Delete when:** a home's owner who signs in to finite.chat is taken to
  their home (FIN-1266's redirect), and the framed row,
  `FRAGMENT_EMBEDDED_BY`, cell/shell/embedded.js and the door's
  `embedded_by` go together.
- **Retire by:** 2027-02-28 (FIN-1266).

## A box keeps its cells on its own disk

- **Shortcut:** a self-hosted box runs its cells with `celld dev`
  (crates/devstack/src/celld.rs), every person's data in its state
  directory's `node/.celld/dev` on the box's own disk, kept by restic
  backups (docs/self-host/operate.md, "Backups"). A private home keeps
  its cells in a sealed bucket instead (celld's sealed bucket: each
  object sealed, written before it is acknowledged), so the cells have
  two ways to last.
- **Why:** every box keeps its cells in a sealed bucket, one way, homes
  first (decided 2026-12-28). A Mac box whose people's agents are still
  moving onto it changes no storage until that move has ended; a release
  after it moves those boxes onto an S3-compatible store, since celld's
  fleet node cannot use `celld dev`'s local store.
- **Risk:** a box's cells are as safe as its disk and its last backup, a
  restore is the box's own procedure, and a change to how cells last is
  made and proven twice.
- **Delete when:** every box keeps its cells in a sealed bucket on an
  S3-compatible store, the boxes running now moved there by a release,
  and `celld dev` runs in development and the e2e alone.
- **Retire by:** 2027-03-31 (FIN-1222).
