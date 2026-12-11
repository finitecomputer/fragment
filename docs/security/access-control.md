# Access control: who reaches whose data

For the CASA assessment (OWASP ASVS V4 access control and V8 data
protection; FIN-584). This lists every authenticated route (the
platform's, the fragments' control API, and each fragment's site), the id
it names, and where the platform checks that the caller may reach the thing
that id names. It was written from the code on 2026-11-23, with `master` at
`06e158bc7`, and corrected after a Codex review the same day, on `master`
at `9094a72c5` (where `access.rs` became `permit.rs`, FIN-615). On
2026-12-01, with `master` at `bd2ffc15a`, the routes added since were
swept in. When a route changes, change its row here.

## The short answer

No route trusts an id the client sends. Each request reaches its data one
of three ways:

1. **By the signer alone.** The router verifies who signed (a NIP-98
   signature or the shell's session: `cell/src/lib.rs` `signer`, `caller`),
   then derives the object from that identity: their list, ledger, Vault,
   default computer, export. An id in the path picks among *their own*
   things, and someone else's is not found.
2. **By a fragment's name, checked by the fragment.** `/api/f/{name}/…`
   is handed to that fragment's Durable Object with the verified signer in
   headers only the router sets (`cell/src/routed.rs`). The router drops a
   client's copies of those headers, and the `lockdown` e2e section checks
   that. The fragment reads the caller's membership from its own `members`
   table and decides with one pure function,
   `fragment_core::permit::decide` (`crates/core/src/permit.rs`), before
   the route reads or writes anything. Two things happen to every routed
   request before that check, refused or not (`cell/src/fragment.rs`
   `route`): it counts once on the owner's request meter (`meter.rs`
   `count_request`), and the first one of an activation from a signer is
   offered to the fragment's `woke` trigger (`jobs.rs` `woke_chance`),
   which starts its catch-up job only for a signer who may read the
   fragment (`permit::wakes`, FIN-660), so a refused one starts nothing.
   The job runs the owner's own code with no input from the
   request, and only when something is due.
3. **By an org or offer id, checked by the registry.** The registry reads
   the caller's own org membership and refuses an id from another org
   (`cell/src/registry/seats.rs` `member_in`, `content.rs` `offer`,
   `orgs.rs` `org_of`).

The routes keyed by a person refuse agents where the data is the person's
alone: computers, connections, Vault, export, notices and the access view.
An agent names whom it acts for in one of two ways (`lib.rs` `signer_of`):
`for=`, which names only its own owner (`permit::may_act_for`, decision
R17), or a mandate (`fragment_core::mandate`, FIN-720), proof that
someone's own words asked it, which may name anyone. Either way it acts
with no more than that asker's own role and its cap (`permit::decide`,
rule 3), never above editor (`AGENT_ROLE_MAX`), and `GET /api/fragments`
lists only the asker's fragments it reaches, without the asker's own view,
at the role their memberships alone give (`lib.rs` `reachable`,
`permit::listed_role`); each call there decides again, with holds and
connectors (`permit::decide`).

**Three defects were found** in review, each filed, with its fix in its
own PR: #1487 and #1495 are on `master`, #1492 is open. A scheduled record showed its body to viewers who may not read its
channel (FIN-655); a subscription kept delivering after its subscriber's
read access narrowed (FIN-656); and a refused signer's request could
start a fragment's `woke` job (FIN-660). Every other route in the tables
below checks ownership or membership before it reads or writes. The
other gaps are under "Gaps and observations".

## Fragment roles

A fragment has members at a role: `owner` (one), `editor` or `viewer`.
Everyone else reaches it by its visibility: `members` (nobody else),
`link` (a viewer while holding the share link), or `public` (the `public`
role, plus a viewer with the link). A person whose own agent is a member
reads, but never acts, as a viewer. An agent held below its owner acts
with at most its hold, for its owner, or as itself where its person is a
guest. On a connector everyone but its owner, in person, is at most a
viewer. `decide` answers 401 to someone unsigned and 403 to a signer,
never the data.

The share link (`?view=<token>`) counts only on the fragment's own site
(`cell/src/serve.rs` `answer`, compared in constant time with `eq_ct`). It
lends nothing on `/api/f/…`: every API route decides with `link: false`.
It moves into a cookie on its first navigation and off the URL, so the
page's code never reads it. The owner's `POST rotate` replaces it. The
`idor` section holds a real link on a `link` fragment to both: its site
answers an unsigned holder, and its control API answers the same token
403 to a signed stranger and 401 to no one signed.

## Fragment routes (`/api/f/{name}/…`)

Resource: the fragment `{name}`, a Durable Object of its own. Its blobs
are under its own npub in R2 (`blob_key`), so another fragment's hash is
not found there. Checked in `cell/src/fragment.rs` `route`, through each
handler's first line (`require`, `admit` or `decide`). "Owner" means the
fragment's owner, in person, or their own agent sharing for them where a
row says so. Tests: the pure rule's exhaustive test,
`permit::tests::no_one_reaches_more_than_their_own_standing_gives`,
which compares `decide`, and whether a request wakes a woke trigger
(`wakes`), with a model of the rules (caps, holds, an agent beside its
person and a connector included) for every standing, and the `idor` e2e section
(`crates/e2e/src/lanes/idor.rs`), which asks the reads,
the secrets, files, blob upload, deploy, schedule, card and icon writes,
and the owner's routes (membership changes, invites, visibility, rotate,
delete) as a stranger, a viewer and an editor, against objects the owner
made, and the owner's subscription by id. It does not ask an
operation's call or a channel post (they need app code and declared
channels: the `ops` and `posts` sections do).

| Method and path | Needs | Checked at |
|---|---|---|
| `GET status`, `manifest`, `members`, `files`, `file?path=`, `events`, `channels`, `triggers`, `schedules`, `card`, `icon`, `address`, `search/status` | viewer; each schedule only to a role that may read its channel (FIN-655) | `fragment.rs` `status`; `plane.rs` `manifest`, `files`, `file`; `members.rs` `members`; `channels.rs` `channels`; `jobs.rs` `triggers_api`; `schedules.rs` `schedule_list`; `card.rs` `card_api`; `icon.rs` `icon_get`; `address.rs`; `searchable.rs` |
| `GET channels/{c}`, `channels/{c}/newest` | the channel's read role (viewer for built-ins) | `channels.rs` `channel`, `newest_api` |
| `POST channels/{c}/held` | the channel's read role; it answers only which of the caller's own post ids it holds | `channels.rs` `held_api` (`channel_reader`, then `post_key` of the caller) |
| `GET runs`, `runs/{id}` | viewer; a channel's run withholds its input and error from a role that may not read its channel (`withheld`) | `jobs.rs` `runs_api`, `run_api`, `input_shown` |
| `GET`/`HEAD blobs/{sha}` | viewer | `blobs.rs` `get_blob` |
| `GET storage-token?access=read` / no `access` | viewer / editor | `plane.rs` `storage_token`; the repo itself only for members (`permit::Action::Repo`) |
| `POST search` | viewer | `searchable.rs` `search_found` |
| `GET secrets`, `PUT`/`DELETE secrets/{key}` | editor | `members.rs` `list_secrets`, `put_secret`, `delete_secret` |
| `POST files`, `deploy`, `refresh` | editor | `publish.rs` `write_files_api`, `deploy_api`; `plane.rs` `refresh` |
| `PUT blobs/{sha}` | editor; on a connector, also the agent it is an open door of, as itself (rule 5's exception) | `blobs.rs` `store_blob`; the router checks the declared length first (`lib.rs` `blob_length`) |
| `POST card`, `PUT card`, `PUT face`, `PUT`/`DELETE icon`, `POST icon/make` | editor | `card.rs`; `members.rs` `face_put`; `icon.rs` |
| `POST replay`, `pause`, `schedules`; `PUT`/`DELETE schedules/{id}` | editor; a schedule's `when` guard also needs its asker's read of the guard's query, on its own fragment or another, bound to that fragment's life | `jobs.rs`; `schedules.rs` (`add_schedule`, `TargetCheck`) |
| `POST schedules/{id}/fire` | editor, and only the schedule's asker, in person or through their own agent; its `when` guard is asked again as that asker | `schedules.rs` `fire_schedule` |
| `POST search/upsert`, `search/delete`; `GET search/sources` | editor | `searchable.rs` |
| `POST ops/{op}` | the operation's declared role. A mutation or job decides as acting, so reading through one's agent's membership lends nothing; an operation declared `public` on a public fragment is anyone's to call, a mutation or a job included, rate limited per caller (`RateLimited`) | `ops.rs` `call_op` |
| `POST reads/{op}` | as `ops/{op}`, for a query alone (any other kind 403) | `ops.rs` `api_op`, `call_op` (`reads`) |
| `POST channels/{c}`, `PUT channels/{c}/draft` | the channel's post role | `channels.rs` `post`, `admit_poster` |
| `PUT members/{who}`, `DELETE members/{who}` | owner, or their own agent acting for them with their authority (not held below them, not on a connector); a member may remove themselves | `members.rs` `sharer`, `set_member`, `remove_member`; rules in `permit::agent_shares`, `refuse_set_role`, `refuse_remove`; the router refuses other agents first (`permit::agent_may_ask`) |
| `PUT members/{agent}/lend` | a viewer who is that agent's owner, in person; an agent, or anyone acting for someone, 403; an agent not in it 404 | `members.rs` `set_lend` |
| `PUT address` | a viewer who shares (the owner, or their agent as above) | `address.rs` `claim_address` (`shares`); reserved as sharing at the router |
| `GET`/`POST invites`, `DELETE invites/{email}` | owner, or their own agent sharing for them | `members.rs` `sharer` |
| `PUT visibility`, `POST rotate` | owner, or their own agent sharing for them, as for members | `members.rs`; reserved as sharing at the router (`permit::reserved`, `agent_may_ask`) |
| `GET`/`POST door`, `GET database` | owner | `doors.rs`; `export.rs` `database` |
| `GET grants` | viewer | `jobs.rs` `grants_api` |
| `PUT grants`, `DELETE grants/{target}/{op}` | owner, in person: an agent, or anyone acting for someone, 403. A `PUT` also needs the fragment to be its owner's alone, with no one else's code, and the owner's own access to the target's operation; every refusal there, a missing target's too, is the same 403. A run uses a grant (`job.invoke`) only as the owner, the fragment's own trigger key, or an unheld agent of the owner's that edits it, while the fragment is still the owner's alone; the target decides each call as the owner's own direct call, and refuses it once the target was made again since the grant | `jobs.rs` `grants_api`, `put_grant_api`, `delete_grant_api`, `step_invoke`; the target's `target_check` and `EXPECTED_LIFE_HEADER` (`fragment.rs`) |
| `DELETE` (the fragment), `PUT cap` | owner: only the owner's own request, in person, does it. An agent asking it for someone is always refused; where rule 8 applies (an unheld agent, asked by the owner, or by a member when the agent's own owner owns it) it also asks the owner on a card, in the chat of the agent's fragment if it has one | `fragment.rs` `delete`, `meter.rs` `put_cap`, each after `owner_ask.rs` `confirm_first` (`permit::decide`, rule 8: `Action::Dangerous`) |
| `POST subscriptions` | a member whose role may read the channel; each delivery asks again (FIN-656) | `subscriptions.rs` `subscriber`; `record_delivery` |
| `GET subscriptions`, `DELETE subscriptions/{id}` | any signer, no membership: scoped to the signer's own, the owner's all, so another's id removes nothing (`removed: 0`) | `subscriptions.rs` `subscriptions`, `unsubscribe` (`WHERE principal = ? OR owner`) |
| `POST inbox`, `inbox/quiet` | its inbox token or its code's webhook secret, no role; `inbox/quiet` only a door's, under its code's secret (a token, or no door, 404) | `fragment.rs` (`Admits`), `jobs.rs` `inbox`, `inbox_quiet` |
| `POST session` | the person's approved key | `auth.rs` `key_session` |

The site (`https://{name}.<suffix>/…`) runs the same `decide`, with the
share link counted unless a row says otherwise (`serve.rs`). Each fragment
is its own browser origin, on a site apart from the platform's (decision
5). The `isolation` and `frames` e2e sections test which cookies count
there.

| Site path | Needs | Checked at |
|---|---|---|
| its pages, `__file`, `__files`, `__live` | anyone who may see it (`public`) | `serve.rs` `site`; `live.rs` `live` |
| its app's own routes (any method; a `GET` or `HEAD` that no file of its site answers) | anyone who may see it; its code is told the caller's role and decides the rest | `serve.rs` `app_fetch` |
| `__op/{op}` | as `ops/{op}`; an anonymous visitor calls as their own cookie's principal | `ops.rs` `call_op` |
| `__channel/{c}`, `__channel/{c}/newest` | the channel's read role | `serve.rs` (`channel_read_role`, `reader`) |
| `__members`, `__search`, `__watch`, `GET`/`HEAD __blob/{sha}` | viewer | `serve.rs` `reader`; `searchable.rs` `search_page`; `serve.rs` `watch` |
| `__schedules` | viewer, decided again without the share link (the link alone lists none); each schedule only to a role that may read its channel (FIN-655) | `schedules.rs` `schedule_list` |
| `PUT __blob/{sha}` | as `PUT blobs/{sha}` (`Action::Upload`) | `blobs.rs` `put_blob` (`Action::Upload`) |
| `PUT __secrets/{key}` | editor, as `PUT secrets/{key}`: written, never read back | `members.rs` `put_secret` |
| `__people` | anyone who may see it; a person's email only to a member asking of members (decision 48) | `serve.rs`, `members_among` |
| `__push-key`, `__push-sub`, `__push-unsub` | anyone who may see it; an unsubscribe removes whichever subscription has the endpoint it names, whoever made it: the endpoint (a push service's URL that only its browser is given) is the only check | `push.rs` |
| `GET`/`POST __door` | owner; binding is the owner's own request, in person | `doors.rs` `door_binding`, `bind_door` |

The platform's sign-in pages are a person's own, by their platform
session: `/auth/fragment` (their consent to a fragment's sign-in, posted
with the session's form token), `POST /auth/fragment/invite` (their answer
to an invite waiting on one of their emails, the same way: `auth/invite.rs`
`answered`, registry `AnswerInvite` by the session), `/auth/frame` (a
frame of the platform's own page signing in to a fragment its person
already said yes to; anything else is 403 or asks in a tab), and `/cli`,
`/cli/approve` (the code a CLI's new key shows, typed by its person, whose
live session the registry checks as it adds the key: `auth.rs`, registry
`CliCodeOf`, `ApproveKey`). `POST /cli/begin` is signed by the new key
itself, which no one holds yet.

## Person-keyed routes

| Route | Resource named by | Checked at | Tests |
|---|---|---|---|
| `POST /api/fragments` (create) | the signer, who owns what they make. An agent's signature, with or without `for`, makes one for the agent's own owner: `create_fragment` takes the owner from the agent's identity (its registered owner), never from the request, so an agent signing bare reaches it too and still makes its owner's; a `for` naming anyone but its owner is refused first (`signer_for`) | `lib.rs` `signer_for`, then `create_fragment` (the maker is the agent's `owner`), then the new fragment's `create` | `create` |
| `GET /api/fragments/watch` (WebSocket) | the signer's own list: signed, or the platform's own page with its session (Origin checked) | `lib.rs` `watch_list` | `shell` |
| `GET /api/fragments`, `PUT /api/fragments/{name}/archived`, `dock`, `microphone`, `pinned`, `seen`, `GET /api/search` | the signer's own `Principal` object; `{name}` picks a row of their list. An agent's `GET /api/fragments` for an asker (`for=` or a mandate) lists the asker's fragments it reaches instead, as above (`reachable`) | `lib.rs` (object keyed by `who.identity.id`) | `idor` (another's archive changes nothing of theirs) |
| `GET`/`POST /api/sessions/placement`, `POST /api/sessions/placement/confirm` | the owner's own `Principal` object, scoped strictly to owned `kind = "sessions"` archive shards and their roll-up placements (never reads or exposes archived state for chats, brains, apps, or non-owned shards); an agent reaches it only acting `for=<owner>`, never bare or for another asker, and a held agent below editor is refused on `POST`. Each placement wave issues a fenced `lease` verified at commit time | `lib.rs` `session_placement_owner` → `principal.rs` (`role = 'owner' AND kind = 'sessions'`) | `search-across` |
| `POST /api/f/{name}/sessions/commit` (and `?onlyYou=1` on `PUT /api/f/{name}/blobs/{sha}`, `POST /api/f/{name}/search/upsert`) | the archive shard's owner (or their own agent acting `for=<owner>` at editor+), on a `kind = "sessions"` shard that is strictly private (`Sharing::only_you()`). The `Fragment` DO holds its `sharing` mutex across privacy verification, `Principal` `lease` verification/serialization, and the `CodeStorage` commit so concurrent sharing or `replaceFrom` moves cannot race a private conversation into a shared or superseded shard | `files.rs` `session_commit` → `principal.rs` `begin_session_commit` / `end_session_commit`; `blobs.rs` `store_blob`; `searchable.rs` `search_write` | `search-across` |
| `POST /api/search` (across fragments) | each named fragment, asked as the signer | `across.rs` → each fragment's `search_asked` (`admit` viewer) | `idor`, `search-across` |
| `/api/computers`, `/api/computers/{id}/…` | the computer `{id}` | `computer.rs` `ComputerCell::api` → `owned_by` (404 unless its stored owner is the signer); people only | `computers` (a stranger's restart of another's computer is 404, `RECOVERY_CHECKS`) |
| `/api/connections`, `/{provider}/authorize`, `DELETE /{provider}?account=` | the signer's WorkOS user; an account id must be one of theirs | `connections.rs` `route`, `going`; registry `connection_signin.rs` `disconnected` (by the signer's subject) | `connections` |
| `PUT`/`DELETE /api/connections/{provider}/key` | the signer's own Vault (an own key for a provider) | `connections.rs` → `vault::own_put` keyed by the signer | `connections` |
| `GET /api/connections/{provider}/callback` | the state cookie of the browser that began it, and its session | `connections.rs` `callback`, `auth::trip_bound` | `connections` (PKCE, another attempt's code) |
| `/api/vault`, `/api/vault/{name}`, `PUT /api/vault/{name}/apps/{app}` | the signer's own `Vault` object | `vault.rs` `route`; people only | `vault` (another person's list, delete by name) |
| `/api/export`, `/api/export/{id}/download` | the signer's own `Principal`; `{id}` among their exports | `export.rs` `route`, `downloader`; people only | `export` (anyone else's session downloads nothing, 404) |
| `/api/ledger`, `/api/ledger/uses`, `POST /api/ledger/quote` | the signer's payer (an agent's: its owner) | `lib.rs` `ledger_route`, `payer_of` | `ledger` |
| `POST /api/ledger/{who}/{command}` | any ledger | operators only (`orgs::operator`) | `ledger`, `orgs` |
| `POST /api/identities` (an agent's registration) | the owner's signature, and a proof signed by the agent's new key; a person is refused (people sign in) | `lib.rs` `identities` (`authenticate`, `proven_key`), registry `RegisterAgent` | `identities` |
| `PUT /api/identities/me/picture` | the signer's own identity | `lib.rs` `identities` (`View` then `SetPicture` by the signer) | `signin`, `shell` |
| `/api/identities/{id}`, `/{id}/keys`, `/{id}/keys/{k}`, `/{id}/held` | identity `{id}` | registry `view_for` (`may_view`), `managed` (`may_manage_keys`), `check` (`may_check_key`), `hold` (its owner only); rules in `crates/core/src/registry.rs` | `identities` ("nobody else adds, revokes, sees") |
| `GET /api/identities/{id}/picture` | public by design: a face | `lib.rs` `picture` | `faces` |
| `/api/invites`, `/api/invites/{name}/accept\|decline` | an invite to one of the signer's verified emails | registry `invites.rs` `answer_invite` (`invite_to` by the signer's id) | `idor` (another's invite is 404), `members` |
| `GET /api/access`, `GET`/`POST /share/{name}` | the fragments the signer owns; the sheet acts through the fragment's own handlers | `share.rs` `access`, sheet with Origin and form-token checks | `share` |
| `GET /api/notices`, `POST /api/notices/read\|dismiss` | the signer's ledger, vault, computer, registry rows, and own `PrincipalCell` `notice_acks` (people only; agents 403) | `notices.rs` | `computers`, `orgs`, `admin`, `admin-page` |
| `/api/models/v1/…` | paid by the signer's payer | `models.rs` `caller` | `ledger`, `deliver` |
| `/api/migrations/stages/{stage}/…` | the stage, read as the signing agent | the `Migrations` object (`readable/{stage}/{agent}`); `copy` writes through the target fragment's editor check | `moves` |
| `/api/migrations/offers`, `/api/migrations/offers/{old}/{op}` | the signer, a person (an agent is 403); the `Migrations` object answers only an offer that is theirs | `migrations.rs` `offer_route` | `move` |
| `/api/migrations/mover/…` | the mover's key only | `migrations.rs` (`authenticate` against the configured mover) | `migrations` |

## Orgs and billing

| Route | Resource named by | Checked at | Tests |
|---|---|---|---|
| `GET`/`PUT /api/seat`, `POST /api/seat/offers/{id}/accept\|decline`, `POST /api/seat/leave` | the signer's seat; an offer to one of their emails | registry `offers.rs` `offer_for` (`emails_of(who)`) | `orgs` |
| `/api/org`, `/api/org/seats/{seat}`, `/api/org/admins/{member}` | the org the signer administers; a seat or member id must be in it | registry `seats.rs` `admin_of`, `member_in` | `orgs` |
| `GET /api/orgs/offers` | the content-admin offers to the signer's verified emails | registry `OffersToMe` (by the signer) | `governance` |
| `/api/orgs/{org}/ledger`, `content`, `content-admin-offers` (make, withdraw), `content-admins/{person}` | `{org}`; refused unless the signer administers it (its billing admins, or its content admins where the route is content's; whoever pays for the org may also offer a content admin, its first among them) | registry `orgs.rs` `org_of` (named org must be theirs), `content.rs` `governor`, `place`, `offer(org, id)` | `orgs`, `governance` |
| `POST /api/orgs/{org}/content-admin-offers/{offer}/accept\|decline` | the offer's recipient, before they are an admin: a person who signs in with the offer's email | registry `content.rs` `answer_offer` (the signer's `subjects` row must hold the offer's email, else 404) | `governance` |
| `POST /api/billing/checkout` | a person who signs in with an email: in no org, a Checkout for a new org of one, made once paid; an admin of an org that pays for nothing, in that org | registry `billing.rs` `checkout_begin` | `billing` |
| `POST /api/billing/packs`, `portal` | the org the signer administers | registry `PackBegin`, `CustomerOf` | `billing` |
| `POST /api/billing/sessions/{id}` | a Stripe Checkout whose metadata names the signer and this deployment | `billing.rs` `returned` | `billing` (another's Checkout is 404) |
| `POST /api/stripe/webhook` | Stripe's signature | `billing.rs` `webhook` | `billing` |

## Operators

`/admin`, `/api/admin/…` (the admin Worker, `cell/src/admin.rs`) and the
ledger commands need the deployment's operators' key or session
(`orgs::operator`, `session_operator`). The page answers anyone else the
same 404 as a missing route (`shell.rs` `admin_page`). The admin API and
the ledger commands answer 403 to a known identity that is no operator,
and 401 to an unsigned request or a key no one holds. `GET`/`POST /api/people/{person}/wipe` needs a request
signed by an operator's key (a key the deployment lists, or the key of
an identity it lists; a platform session never is one): an unsigned
request is 401 and a signed non-operator 403 (`wipe.rs` `operator`). `/api/test/…` exists only on a
fleet with a test secret, for a request that carries it, and is 404
otherwise (`lib.rs`, `levers::route`).

## Gaps and observations

- **What `idor` proves.** Each write is asked only of an asker it should
  refuse, and must answer exactly 403. Some name no object, or carry a
  body the route would refuse: those check that the role is decided
  first. The owner's members, invites, visibility, share link, files,
  secrets, schedules, subscriptions and pins are compared before and
  after. It doesn't check each refused write's own object (a blob's
  hash, an invite still there for its recipient) or which fields an
  allowed read shows each role.
- **A refused request still has effects before its check.** Every
  request the router hands a fragment runs three steps before its route
  decides who may ask (`fragment.rs`, before `route`):
  - It counts once on the owner's request meter (`meter.rs`
    `count_request`).
  - On a fragment of a blessed template installed from an older release
    (the platform deployed since), it installs the release's code again
    (`plane.rs` `blessed_current`, `install_code`), and that
    install fires the template's `installed` trigger (`jobs.rs` `fire_installed`),
    a job of the owner's: Brain declares one (`templates/brain/fragment.json`,
    `{"installed": true, "run": "changed"}`). So a stranger's refused
    request, the first after a deploy, can start the owner's reinstall and
    its job. It is the same work the owner's next request would start, once
    per release, but a stranger can choose when. Filed as FIN-698.
  - Before FIN-660's fix (#1495), it could start a due `woke` job for
    any signer, a refused one included. Now only a signer who may read
    the fragment wakes it (`permit::wakes`), which the exhaustive test
    checks for every standing.
- **A fragment's existence shows.** `/api/f/{name}/…` answers 403 to a
  signer for a fragment that exists and isn't theirs, and 404 for one that
  doesn't. A search across says `denied` or `missing` the same way.
  Nothing of the fragment is answered. A name carries a random suffix
  (`fragment_name`: four characters of 32, 20 bits per label). Nothing
  limits how fast one signer probes names, so existence is guessable for a
  known label. Filed as FIN-649.
- **The body is read before the role.** Some fragment routes parse their
  JSON body before the handler checks the role, so a stranger with a
  malformed body gets 400, not 403. That says only that the body is
  malformed, never anything of the fragment.
- **Org, connection and billing ids** are covered by the registry checks
  above and by their own sections. The `idor` section doesn't repeat them,
  because they need Stripe and WorkOS fakes set up as those sections do.
