# fragment wire contract

The cell (`cell/`, Rust on Cloudflare Workers) answers every route below;
the CLI, the browser library and computers' images are its clients, and
`cargo xtask e2e` proves each. A limit in capitals is
`fragment_proto::limits`'s unless another module is named; its value is
there.

Errors are `{"error": "<code>", "message": "..."}` (`proto::ErrorCode`).
Billing's, seats', orgs' and reach's refusals add `"reason"` (`proto::Reason`)
where one status has several causes a person acts on differently. It is
add-only: a reason a client does not know reads as none. A refusal that
knows how long to wait before asking again adds `"retry_after_ms"` and a
`Retry-After` header (a search write its embeddings model rate-limits).

Any route may answer:

- 503 `deploying` while a deploy goes out: a call between the Worker and
  one of its objects met another release, which refused it before doing
  anything (docs/MODEL.md, Calls between releases). Nothing was done, so
  the same request again is safe. A page navigation (by Fetch Metadata,
  else its `Accept`) gets a small HTML page instead: still 503, with
  `Retry-After: 3` and `no-store`, reloading itself after three seconds.
- 500 `schema_refused`: a platform object refuses its code's schema
  (docs/MODEL.md, Schemas); the message names the object and why.
- 503 `node_full`, "the server is busy right now; try again shortly": the
  runtime would not run one of the platform's objects the request needed
  (Cloudflare's overloaded Durable Object, a self-hosted box with no room
  left for it). Nothing ran in it; ask again shortly.

## Configuration

The Worker's variables are `cell/src/config.rs`'s, each documented
there, rendered from the deployment's config by `cargo xtask deploy`
(`deploy/example.jsonc`; `.dev.vars` in dev). Its secrets are Secrets
Store bindings read only by `cell/src/keys.rs` (docs/secrets.md), and its
other bindings are `cell/wrangler.jsonc`'s. An app's isolate gets an env
the platform builds, so no author code can name a binding.

Every answer of the platform's host names its release in
`x-fragment-deploy` (`FRAGMENT_DEPLOY_ID`), and, when it names a published
CLI release (`FRAGMENT_CLI_VERSION`: the one CI published and verified for
its inputs, else the one finite.chat named as it deployed; a box's, the
one it was packed with), that version in `x-fragment-cli`, where its
`/cli/` install sends each machine (Agent docs).

A request body is at most what the zone's Cloudflare plan takes (100 MB
on Free and Pro). A person's blob upload is refused past the deployment's
`upload_max_bytes` (default that zone limit), which `GET /api/fragments`
tells clients (`limits`); an agent's, from its computer, which never meets
the zone, past `BLOB_MAX_BYTES` (debt ledger).

## Test levers

`/api/test/*` (cell/src/levers.rs) exists only where the Worker secret
`FRAGMENT_TEST_SECRET` is honoured: a branch deployment
(`FRAGMENT_HOST_LABEL_SUFFIX`) or a local fleet (`FRAGMENT_EGRESS_LOCAL`),
and only when it is 32 to 256 bytes of printable ASCII. One set anywhere
else, or too short, is logged (`levers.refused`) and honoured nowhere. A
lever answers only a request carrying the secret in
`x-fragment-test-secret` (compared in constant time); any other request
gets the 404 a missing route gets, word for word. On a branch the levers
reach the e2e's own things alone: a fragment lever only an `e2e-…`
fragment, a ledger or computer lever only an e2e person's (403
otherwise); the registry's, the move's and the mail lever are no route.
A fragment lever that acts as or for someone (`member`'s `who`,
`records`' `principal`: `levers::acting_for`) also needs the fragment's
owner and that one each an e2e person or one's agent (403 otherwise).
An `e2e-` label is not reserved: the other fragment levers reach a real
person's fragment so labelled.

| Route | Body |
|---|---|
| `POST /api/test/signin` | `{email, paidCalls?}` → `{session, identity, created, paidCalls}`: a platform session for the e2e person `<name>@e2e.test` (issuer `e2e.test`, which no real sign-in has), made a seat, their paid calls capped at `paidCalls` (at most `levers::E2E_PAID_CALLS_MAX`; absent, unchanged). A branch makes at most `levers::E2E_PEOPLE_DAILY_MAX` e2e people and lends `levers::E2E_PAID_CALLS_DAILY_MAX` paid calls a UTC day (429) |
| `POST /api/test/people` | `{after?}` → `{people: [{identity, email}], next}`, 100 a page |
| `POST /api/test/ledger` | `{identity, op, …}` |
| `POST /api/test/keys` | `{fragment, op, plaintext \| sealed}` |
| `POST /api/test/list` | `{identity, op}` |
| `POST /api/test/fragment` | `{fragment, op, …}` |
| `POST /api/test/computer` | `{computer, op, times?, on?, ms?, freeze?, offsetMs?, generation?, agent?, row?, provider?, key?, total?, free?, data?, save?, head?, epoch?, step?}` (`fpac` reads a disk's row, its last fallback and its move's state; `fpac-head {head}`, asleep, makes `head` its newest; `fpac-objects {epoch}` lists what that life put in the bucket; `fpac-status` reads its running daemon's count, which `kill` reads too, just before its signal; `fpac-saves`, on a computer made on a disk and never started, makes it one with saves, as one made before its deployment put computers on disks; `fpac-move-fail {step}` fails its next move onto a disk at `copy`, `flush`, `mismatch`, `check` or `cut`; `stored {ms?, on?}` reads its count of what it keeps; `ms` puts its last count that much earlier and, as `on: true`, has its alarm count and send at once; `on: false` counts here instead, keeping the row owed; its answer's `written` is what its disk's writes were charged up to (`epoch`, `bytes`, `objects`) and their rows owed; `clock {ms?}`, a local fleet's alone (403 on a branch, whose computers bill real time), moves the computer's clock on `ms` as that much time passing would, and reads `{now, offset, alarm}` on it: everything the computer decides by reads its clock (its lifecycle, its alarm, its saves' and counts' times, the levers' waits, its container host's bounds), so a test drives a deadline rather than wait it out; `saves` reads its `now` and `alarm` too) |
| `POST /api/test/door` | `{door, op, agent?, key?, text?, n?, message?, files?, bytes?, type?, sha?}`: a SimpleX door's (cell/door.mjs; `door` a connector's door id, `fragment_core::door::door_id`, or a fragment's name for a door the lever starts): `start`, `state`, `link`, `unlink`, `reply` (`files` as its connector names them), `deliveries`, `deliver` (`message` as its runner delivers one, on to its connector's inbox), `file` (`bytes`, base64, typed `type`, held as its runner gives a file → `{sha256, size}`; or `sha`: what it holds under that name, hashed again → `{sha256, size, type}`), `stop`, `kill`, `rollback`, `corrupt`, `lose`, `files` (its files' keys in the bucket, ended or not); an ended door answers all but `start` and `files` 410; on a preview, `e2e-` doors alone |
| `POST /api/test/export` | `{identity, op, steps?}` |
| `POST /api/test/mail` | `{to, subject, text}` → `{messageId}` |
| `POST /api/test/registry` | `{…}` |
| `POST /api/test/migrations` | `{op, …}`: the move's object (docs/migrations.md), a local fleet's alone like the registry's: `clock {offsetMs}` moves its time, `alarm` runs its supervisor now, `answer {old, answer, agent?}` answers as the old agent's person (`later`, `never`, `ask_again`, `yes` with an agent of theirs) until their routes land, `move {old}` reads a move with its queued sweeps and routines |

Each op is its cell's to define; an unknown one, or one without its
argument, is 400. One hook is no route: on a local fleet with a test
secret, a request whose `fragment_e2e_release` cookie names a release is
answered as that release (`x-fragment-deploy`, the shell's meta), so a
browser meets a deploy (`answered_release`).

## Mail

The platform's own mail (cell/src/mail.rs, `fragment_core::mail`):
transactional only, one plain-text message to one plain address, from the
deployment's `FRAGMENT_MAIL_FROM`, through Email Sending's `EMAIL`
binding. A sender is a bare address or an unquoted `Name <address>`; any
other is refused at config read and before a deploy. A subject is 1 to
200 characters on one line and a text at most 16 KiB; anything else is
400 and nothing is sent. The service's refusals keep its `E_…` code in the
message: too many sent is 429, a message it will not take 400, the rest
502. Unset, the deployment sends no mail. A message to an e2e person
(`@e2e.test`) on a preview goes nowhere.

It sends invites (Sharing), seats and trials (Billing), a finished export
(Export), and a key added to a person (Sign-in): the key's ending, the
whole key, how it was added, and `fragment keys revoke`, after the answer,
whatever becomes of the mail. Each names the product as the shell does
(`fragment_core::mail::PRODUCT`).

## Principals and access

A principal is an identity (a person or an agent, named by the npub of
the key it was made with: decision 45) or an anonymous visitor (`anon:` +
32 hex, the hash of a random cookie on the fragment's origin). A fragment's
own key is the principal of its triggered runs, and is not registered.

A request is signed by a key (64 hex, or an npub). The router asks the
registry, live, which identity holds it on every signed control request: a
key no one registered, or a revoked one, is 401; a registry that cannot
answer is 503 `registry_unavailable`, never let through. A site request's
signature or session cookie is resolved only when the answer depends on
who asks: a page or file everyone who may see the fragment gets alike (a
`public` fragment's, a `link` fragment's with its share link) is served
without the registry. An operation, a socket, an invite, push, an app
route, and any read the anonymous standing may not see ask it live.

NIP-98 (`crates/nip98`): `Authorization: Nostr <base64 event>`, kind 27235,
empty content, tags `["u", <absolute URL>]`, `["method", <method>]` and,
for a body, `["payload", <hex SHA-256 of it>]`; `created_at` within
`AUTH_WINDOW_S` of the cell's clock; `id` and BIP-340 `sig` as NIP-01.
Every field is required and typed. A `payload` binds the body even when it
is empty. A blob upload's signature binds its URL, which names the bytes'
hash: its `payload` may name that hash or be absent; any other hash is 401.

Bodies the router reads are at most `BODY_MAX_BYTES`; a model call's
(`chat/completions`, `decide`) `models::MODEL_BODY_MAX_BYTES`; a transcription's
`transcribe::BODY_MAX_BYTES`; an embedding's `embed::BODY_MAX_BYTES`. Each is measured as it arrives: a longer
`content-length`, or a chunked body past it, is 413 before anything is
authenticated.

Roles, weakest first: `public`, `viewer`, `editor`, `owner`. A member's
role is their membership. Otherwise visibility decides: on a `public`
fragment everyone holds `public`; on a `public` or `link` fragment the share
link (`?view=<token>`, which sets the HttpOnly `fragview` cookie on the
fragment's origin) is `viewer`; a `members` fragment gives non-members
nothing. A refusal is 401 to an unsigned caller and 403 to a signed one.

The share link's token never stays in a URL a page's code reads: a page
navigation that brings it (Fetch Metadata `navigate`, `Accept` naming
HTML) is a `302` (`no-store`) setting the cookie, on to the same path
(`site::way_on`) and query without `view`. A request with no Fetch Metadata
(an unfurler) reads the page where it asked. A fetch, an image or a socket
naming `?view=` still counts. An app's `fetch` is never handed `view`. A
fragment's origin serves no worker script but the platform's `__sw.js`
(any other `Service-Worker: script` request is 404), so no app registers
one that would see the navigation first. `fragview` does not count in a
frame (Which cookies count).

**An agent's owner reads what it reads**: an owner who is not a member,
but whose agent is, reads the fragment as a `viewer`, and acts through it
never (a write needs their own membership: 403).

**An agent acts for its owner, capped** (R17). A request signed by an
agent may name `for=<its owner's npub>` in its signed URL's query, and no
one else (403: an app trusts `call.principal`, and nothing binds anyone
else to the request): it acts with the
lower of that identity's role (its membership, an agent of its own that is
a member, or the visibility floor; never a share link) and the agent's cap
(its own role, or its owner's membership role if higher; never above
`editor`). Where that identity holds no membership and the agent holds one,
the request is the agent's own: it acts as itself, as if it named no `for`
(`permit::acts_as_itself`), so an app is never told the identity with the
agent's role. The principal stays the agent; an operation called `for`
someone sees `call.principal` as them and `call.agent` as the agent. `for`
is honoured on `/api/f/{name}/…`, on `GET` and `POST /api/fragments` (a
`POST` for anyone but the agent's owner is 403), on `POST /api/search`
(each fragment asked decides as on its own route), on
`/api/models/v1/…`, and on a move's `POST
/api/migrations/stages/{stage}/copy` (the fragment it copies into decides
as on its blob upload); anywhere else 400. A person naming `for` is 403; two, or one that is no
identity, 400; an agent naming anyone but its owner, 403. A site request's query is its app's.

**Who asked: mandates** (FIN-615, FIN-720, `fragment_core::mandate`). A
mandate is a place's word that a person's own record there asked its
agent: its asker, the agent, the place (by its life's own key), the
record, and until when. An agent member reading a channel as itself (`GET
/api/f/{name}/channels/{c}`) is given one beside each record whose words
are a person's own (their post, a door's relay of them, or the
platform's record of a schedule's fire for its maker:
`mandate::asker_of`) and to it (its body's `to` names it, or names no
one: `mandate::addressed`) (`ChannelRecord.mandate`); a live frame
carries none. It holds for `MANDATE_LIFE_MS` from its record's writing,
and a record older than that carries none. The agent's request may carry
it in `x-fragment-mandate` in place of `for`, wherever `for` is honored:
it acts for its asker as `for` does for its owner, held to the lower of
the asker's role there and the agent's cap. An asker who is not its
owner is someone else acting through it (`Signed::other_asker`): a run
and its ledger key are theirs (`runs.asker`), `members/me` is refused (an
agent never leaves, nor is removed, for them), `POST /api/fragments` is
403 (it makes nothing for them), and an icon is never drawn on its
owner's credit for them. The router checks it in the signer's own
lookup: one the platform did not make, or altered, or run out, is 403;
one carried by any key but its agent's, 403; one beside `for`, or where
`for` is not honored, 400, as are the identity routes and the invite
routes (which take `for` through the registry, and no mandate). Only the
platform can make one: its mark is a MAC under a key derived from the
host secret.

**An ask carried on** (FIN-615, PR 16a; `fragment ask`, a hand-off). An
agent's post made on a mandate keeps that mandate (`records.carried`).
Where that mandate is its owner's own ask, an agent member of the same
owner's that the post is to (`to` names it, or no one), reading it as
itself, is given beside it that ask carried on (`Mandate::carried`): the
same asker, place, record and day, for itself, so it acts for its owner,
proven, no longer than the ask it came from. Anyone else's ask is carried
to no one: what an agent may do for them is its own cap, hold, grants and
lend, which a second agent would not be held to, so the agent asked goes
on unproven, as itself, in the place it was asked alone (SHIP IT,
2026-11-26). Nor is another owner's agent given one.

**A place opens its agents' turns** (FIN-720; cell/src/asks.rs). Whose
ask an agent's turn is is the word of the chat it was asked in, from its
own records, never its computer's. Words on `chat` that start a turn,
someone's (`mandate::asked_of`), to an agent member as its bridge hears
them (`mandate::heard_by`: whom `to` names, else whom a person
@-mentions, any mention being every agent, else the chat's lead), open
that agent's ask as they first reach it: sent on its socket that
follows `chat`, or read forward past the newest it was handed (a page
after its cursor, a subscribe's catch-up); each is handed once, and a
read back hands nothing. Its claim of a record there (its `turn.start`
on `work`) opens that record's ask again, and the other agents' asks of
it they never claimed close; its `turn.end` closes that
turn's ask and each it never claimed, each held at least
`TURN_HOLD_MS` from its words. One it has not claimed within
`ASK_UNCLAIMED_MS` of its hand-off (ten minutes) lets go, whatever its
bridge did with the words, and its claim, later, opens it again. Each change is a new version, and the
agent's fragment is told all its open asks there (one turn an asker,
with the place's mandate for it; an agent's own words with none), an
older version changing nothing. Someone else's ask reaches its agent
only once its fragment holds it: its sockets hold what they are sent
meanwhile, and its page reads and its claim answer 502; one not told is
told again from the alarm. Its owner's own asks narrow nothing (decision
64) and wait for nothing. Words its bridge runs that no one's word
proves (app code's, a door's that relays no one, the platform's own)
open an ask in the chat's own name, which nothing proves, waited for as
someone else's: the agent acts as itself, in that chat alone. Words are
what its bridge answers (a `text`, or attachments): an anonymous
visitor's, which it never runs, and an object that says nothing, open
nothing. A hand-off (one of its owner's agents' words,
said on their owner's own proven ask: "An ask carried on", above) opens
that ask carried on, by the same words and day; on anyone else's ask, and
another owner's agent's words, the posting agent's own, unproven, lending
nothing (Ben's ask would otherwise reach what another of its agents' cap,
grants and lend reach). An agent removed has its asks there closed.
**In a room its owner shared it into** (FIN-896: a chat of its owner's
it is in, their door's chat too), anyone's ask is told as its owner's,
with no one else's mandate (`mandate::told_as`): the agent acts for its
owner, with their grants and keys, as if they had asked, and who said
the words stays in the chat's own records. Sharing it there warns its
owner once (`permit::asked_here`: the share sheet's card for it, the
CLI's invite, the Slack door's setup). In an app, as above.
A computer tells nothing of its turns: no route takes its word on them.

**Every call that is not its presence is held** to those turns, and its
computer says only what a call is for: `for=<its owner>`, their work, or
none, its own (anyone else in `for` is 403). The egress signs the agent's
presence in its chats as it came, as itself (`mandate::presence`, one
list: its own fragment; `__live`, `__people`; its fragment list; a
fragment's status, members, channels and subscriptions, read; a channel's
pages and newest; posts and drafts on `chat` and `work`, where it speaks;
blobs), unless its computer names its owner there: then it is their work.
A wake subscription never reaches it: the egress asks the fragment for it
itself. Its open turns then say whose any other call may be
(`mandate::signs`, the one rule, over `mandate::proof`). One other
person's, each proven: their newest mandate in place of `for`, whatever
its computer said (refused, 400, where `for` is not honored). More than
one other person's, or one unproven: the agent as itself in those turns'
places alone, and 403 anywhere else. None open, or only its owner's: its
owner's work goes `for` its owner (by their newest mandate while their
turn is open, so what it says there carries their ask on), and so does a
call to a route that takes whom it acts for (`mandate::honors_for`),
named or not; anything else as itself. The invites waiting on its
owner's email take `for` and no mandate: there it goes `for` its owner
while no one else's turn is open, and on anyone else's is 403. A
fragment's site (`/f/…`) takes neither `for` nor a mandate (one is 400
there): on someone else's ask the agent reaches one only in their turns'
places, as itself, and 403 anywhere else. Since
decision 64 an agent's own memberships mirror its owner's, so acting as
itself elsewhere would reach what is its owner's for someone it cannot
name. A mandate names whose ask a turn is, whatever its bridge says (a
schedule's fire is its maker's, though the place's own key wrote it).
While someone else's turn is open,
the agent's grants carry `lend`, what of its owner's it uses then, read
at each use from each place that person's turns are in, the narrowest of
them: paid tools (an operator key) by `spend`, their accounts and keys (a
connection, a Vault secret) by `accounts`; no one proven's, nothing. Its
owner's own ask lends everything. A paid tool used on someone else's turn
is billed to the owner only while lent. An agent ends its own turn, and
so someone's ask of it, early by saying so (the debt ledger, "An agent
ends someone's ask by saying so").

**An agent's lend** (the share sheet's card for an owner's own agent in
a chat): `PUT /api/f/{name}/members/{agent}/lend` `{spend, accounts}` →
the lend, kept on the agent's member row alone, so a switch holds from
the next use, mid-turn too; its owner's alone, in person (the agent
itself 403; anyone else refused as on any route). A member list says it
to its owner, on their own agents' rows (`Member.lend`), and to no one
else. One never set is `Lend::DEFAULT`: spend on, accounts off.

**An agent shares for its owner** (`fragment_core::permit::agent_shares`):
acting `for` its owner, and not held below them, on a fragment its owner
owns, an agent manages members, invites, visibility and rotation as its
owner would (never granting `owner`, never touching the owner). Any other
agent's sharing request is 403, saying why. Deleting a fragment and
setting its cap ask its owner to confirm it (One ask); sharing a connector
(An agent's doors) is 403 to every agent.
What an agent shares names it (`addedBy`,
`createdBy`), and each event (`member.set`, `member.removed`,
`invite.created`, `invite.revoked`, `visibility`, `tokens.rotated`) carries
`by` and, for an agent, `for`.

Membership is cell state: `fragment.json`'s `visibility`, `editors` and
`viewers` grant nothing (a `manifest.ignored` event). Only the owner, or
their agent for them, manages sharing; a member may leave. Who may do what
through each door (a browser, an agent, a job, the CLI, `fragment mcp`) is
cli/GUIDE.md's "Who can do what, where".

## Identities

The registry (`cell/src/registry.rs`; decisions 45 to 50) holds
identities, the keys each has held, each agent's owner, and sign-in
subjects with their verified emails; no grant. An identity is named for
good by the npub of the key it was made with: a person's, a key the
registry makes at their first sign-in and keeps sealed (it never signs
with it yet); an agent's, its agent fragment's own key. A retired key
still names its identity. A **key proof** is a NIP-98 event by the new key
for the same method and URL as the request carrying it, with `["p", <the
signer's key, 64 hex>]`.

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/identities` | a person | `{kind: "agent", proof}` → a new agent identity they own, named by the proof's key; again, the same one. A key someone else holds 409; an agent making one 403; `kind: "person"` 400 (people come from sign-in) |
| `GET /api/identities/{id\|me}` | the identity, or its owner | → `IdentityView` (docs/wire, `identities.me`) `{id, kind, owner?, email?, picture?, createdAt, keys: [{npub, addedAt, addedBy, revokedAt?, place?, label?, writes?}], agents, subjects: [{issuer, email, linkedAt}], platformAgents?, messengers?}`; `privateHome: {origin}` on `me` alone, for a person the deployment lists a private home for (Operators, "A private agent"), absent for everyone else; `places: [{origin, key?}]` on `me` alone, the same homes as their places (Places), and a key's `place` the origin of the place it is; anyone else 404. `platformAgents`, `true` on a person's own `me` when they may put an agent on the platform (An agent on the platform), absent otherwise. `messengers` on `me` alone: the connector templates Settings offers them to set up (of `simplex`, `telegram` and `slack`, in that order): those the deployment's `FRAGMENT_CONNECTORS` allows, and SimpleX only where it runs doors; `[]` none. A release before it sends none, and a client then offers all three. `label` names an MCP client's connection, and `writes` says whether it may change things while it lives (Connecting an MCP client) |
| `POST /api/identities/{id\|me}/keys` | a person for themselves; an owner for their agent | `{proof}` → the identity, the key added; a person is mailed (Mail). Held by someone else, or revoked: 409. At most `KEYS_PER_IDENTITY_MAX` live keys (revoked ones don't count), else 400 saying to revoke one; and `KEYS_KEPT_PER_IDENTITY_MAX` kept in all, live and revoked, which the view lists: past that, the oldest revoked key, of any kind, is let go, with its sign-in session and pairing tickets; never the key the identity is named by. A revoked key stays revoked while it is kept; one let go of comes back only as a new key does, added by its person |
| `DELETE /api/identities/{id\|me}/keys/{npub}` | the same | → the identity; the key is 401 from the next request, and stays revoked (above). An agent's last active key 400 |
| `GET /api/identities/{id}/keys/{npub}` | the identity, or an agent it owns | → `{active}` |
| `PUT /api/identities/{agent}/held` | its owner | `{held: "viewer" \| "editor" \| null}` → the agent, held below its owner (decision 36): it acts with at most that wherever its owner's access reaches; its own memberships are not held. Anyone else 403; `owner` or `public` 400 |
| `PUT /api/identities/me/picture` | a person | the image (PNG, JPEG, WebP or GIF by its bytes; at most `PICTURE_MAX_BYTES`) → `{sha, mime}` |
| `GET /api/identities/{npub}/picture` | anyone | the bytes, `public, max-age=300`; none, 404 |

### An agent's name and picture

A fragment's **name** (its title, 1 to `TITLE_MAX_CHARS`) and an agent's
**role** (at most `ROLE_MAX_CHARS`, a tag beside its name; only an
agent's) are its cell's own (`meta` `face`), never a file. Its kind is its
live manifest's. A title is set at its making (the one given, else its
blessed template's, else, at its first install, its `fragment.json`'s
`meta.title`, which names a face that has none and nothing after) and
through its face route; a role through its face route alone. An agent's
**picture** is its fragment's `avatar.png` (PNG, JPEG, WebP or GIF by its
bytes, at most `PICTURE_MAX_BYTES`; `fragment_core::face`) at main, read
as main moves, so a commit of it shows with no deploy. They are the one
source, kept nowhere else: every surface reads the face (`{kind, title?,
role?, picture?}`: `GET /api/fragments`, `__people`, `job.people`, the
share sheet, `GET /api/access`, an export, a computer's runtime, the
shell, its pages' Open Graph title). An agent with no title has no name
(`fragment_core::face::title`): every reader shows its label instead
(`face::agent_name`). Its label (`juniper` of `juniper--k3x9`) stays its
`name` in a profile and in its computer's view, the word an `@` mention
uses, which no rename changes. Once its fragment is deleted, its profile
has neither `name` nor `fragment`, so a life made again under the name
never lends it a face.

| method & path | who | body → answer |
| --- | --- | --- |
| `PUT /api/f/{name}/face` | editors (a connector's owner alone) | `{title?, role?, was?}` → `{title?, role?, picture?}` |

**Changing a name or role** sets it at once, with no deploy, so a rename
never ships what waits on `main` (FIN-541). A title is trimmed; one blank
or past its limit, a role past its limit or anything's but an agent's, a
change naming neither, and one naming `picture` are 400; `was` sets it
only while its title is that, or is already the one asked (a retry whose
answer was lost; its role is then left as it is), else 409, nothing
changed: a chat titled from its first message keeps a rename made
meanwhile. Each change is a `face.changed` event (`{title, role, by}`),
its history; the same change again writes none. `fragment rename` and
`fragment agent --name` use it. An agent's rename also says its new name
in its job, in the same request and before its face: each whole-word
mention of its title or of the name its first job gave it in its
`SOUL.md` at main as the new one (`fragment_core::face::job_renamed`), a
commit over the job it read (an edit meanwhile: 409, nothing renamed),
the new name kept whole where the job says it already. A rename that
fails there changes neither its job nor its name; one whose commit lands
with its answer lost is looked for at main, and goes on when it is there,
and one not found there is kept (`meta` `renaming`, with the job it
wrote): while the job is that one, the next rename to the same name is
done with no rewrite, and one to another name takes that name, not the
title, for the job's. A job past `face::JOB_RENAME_MAX_BYTES` is left as it
is.

**Changing a picture** is writing `avatar.png` (`POST
/api/f/{agent}/files`; `fragment agent --picture FILE | --no-picture`,
Settings): one past its limit (413) or that is no picture (400) is refused
and nothing is committed; one pushed through git that is no picture shows
none (`picture.refused`). **Served** at `GET
/api/identities/{npub}/picture`, the agent fragment's npub, public as a
person's is: the bytes main's read checked, at an address naming them
(`?v=`, the first 12 hex of their SHA-256).

An **older CLI** (the one in a computer's image, which can lag for days:
`fragment rename`, `fragment agent --name`) renames a fragment by reading
`GET manifest`, writing its `fragment.json` back with a new `meta.title`,
and deploying. Until those are gone (the debt ledger), `GET manifest`
answers its title as its face's and, to an editor, a mark of that read
(`meta.titleRead`): a files write of `fragment.json` naming the mark, its
title another than the one shown, is its title at once while its face is
still that one (`face.changed`, `from` `fragment.json`; a title git holds
already included); one whose read was before a rename since is refused
whole (409), nothing of it (its job included) committed. Each mark is
taken once, so the same write again, a deploy, or the file written as git
holds it renames nothing; one at a time with the face route's renames.
Older iOS builds are not served.

## Names (docs/cloudflare-v1.md, decision 47)

There are no usernames. A fragment's **name** is one DNS label: its
**label**, then `--`, then `NAME_SUFFIX_BYTES` characters the platform draws
(`todo--k3x9`; lowercase letters and digits less `l`, `o`, `0`, `1`),
unique in the fleet and fixed for its life. A label is lowercase letters,
digits and single dashes, neither first nor last. It is served at
`<name>.<suffix>`, a branch's at `<name>--<branch>.<suffix>`; that host
label is at most `HOST_LABEL_MAX_BYTES`, so a label may have
`fragment_proto::label_room` bytes on this deployment, and
`LABEL_ROOM_MIN_BYTES` fit every one. A create past it is 400
`invalid_request`, saying how long a label may be here; nothing is cut to
fit (`fragment_core::names`).

A create names a `label` (the suffix drawn, at most three draws) or a
`name` in full (taken: 409). Every path names a fragment in full: a bare
label is 404, saying so; the CLI resolves a bare label among its caller's
fragments.

Its code.storage repo is the deployment's prefix, then `<name>--<12 hex>`,
the hex a digest of its life's own key, its `npub`
(`fragment_core::codestorage::repo_name`): each life of a name has a repo
of its own, and a name made again, by anyone, never finds an earlier
life's. A fragment made before this naming has a repo named by its
owner's identity instead, which it keeps.

A fragment on a blessed template (`agent`, `chat`, `brain`, `skills`,
`sessions`, `telegram`), whose code is the release's, has no repo until its
first file (`fragment_core::seed::Making::SeedsLater`). Its create makes
none and asks code.storage nothing; it runs its template from the release,
and `repo` is `""` in the create's answer and its status, with no pins:
"not made yet" (`GET manifest` answers the `fragment.json` its first
commit will hold, with its title: An agent's name and picture). Its first writer of the repo (a file, a deploy, a storage
token, a refresh) makes it and lands the template's first commit and
deploy before its own write; a writer while code.storage is down fails as
code.storage does. A chat, whose messages and attachments are its records
and blobs, never has a file, so never a repo. Its alarm makes none (unless
its release install failed: `template.failed` says why). A life that ends
before its repo is made records none; one made after that is deleted
(`ended.repo-of-no-life`).

**A public address.** An app or a brain may have one: `<label>.<suffix>`
(`<label>--<branch>.<suffix>` on a branch), a second origin of the same
fragment; its name, repo, members and visibility are unchanged.

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/f/{name}/address` | viewer | → `{address: {label, url} \| null, suffix, maxLength}` |
| `PUT /api/f/{name}/address` | the owner, or their agent for them | `{label}` → the same: first come, first served, the same claim again answered again. A chat, agent, skills or sessions fragment, or an invalid label, 400; taken, the app has another, or the platform's (the platform's own host, or `www` under the suffix, which redirects to it), 409; past the overdraft 402 |

A claim follows a label's rules, may hold no `--` (generated names and
computer hosts do), and may not be the platform's host. The registry keeps
it bound to that life's fragment npub and never releases or reassigns it,
so an old origin's cookies and storage never reach a new app: a deleted
app's address is 404, even once its name is made again. Each routed
request checks that npub.

## Operators: the admin (docs/billing.md; decision 59)

An operator is a key the deployment's `operators` (`FRAGMENT_OPERATORS`)
lists, held by anyone or no one (its signature is taken without asking
the registry); an identity it lists, signed or through the shell's
session; or a person who holds a key it lists, through their session. An
operator is named by their identity, or a key no one holds by its npub (a
grant's `by`, the log's).

`GET /admin` (the operators' page) answers only an operator's platform
session; to anyone else it is the 404 a missing route is, word for word.
Its API decides again on every call. The admin is a Worker of its own
(cell/src/admin.rs): the cell hands it `/admin` and every `/api/admin/…`
route as they came, and it decides who asks. A wipe and the ledger's
commands stay the cell's. `fragment operator
people|person|pin|start-from|simplex-move|orgs|comp|uncomp|trials|health|log|credit|budget|payer`
calls the same. The page's org view sets an org's invoiced mark, comps a seat
into it, and credits it, sets its budget and names its payer, through the
same routes.

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/admin/people?q=&after=` | operators | → `AdminPeople {people: [AdminPerson {npub, email, joinedAt, lastSignInAt, org, admin, seat: {id, kind, comped, good, sleeps}}], next}`: 100 a page by npub; `q`, the start of their email (any case; wildcards match only themselves) |
| `GET /api/admin/people/{npub}` | the same | → `{person, ledger: LedgerStatus, computer: ComputerView \| null, references: {running, next} \| null}`: the full image references its computer runs and its next start runs |
| `GET /api/admin/people/{npub}/reach` | the same | → `{owned, reaching: {<kind>: n}, beyond: {<kind>: n}, sharedAgents: [<name>], unanswered}`: of the fragments they own, how many of each kind have reach, and how many of those are shared beyond them and their agents (Sharing; counts only), and `sharedAgents`: the names of their agent fragments shared beyond them and their own agents (FIN-544, from before its rule; none from an older release). `fragment operator reach` sums them over everyone |
| `PUT /api/admin/people/{npub}/computer/image` | the same | `{image}` → `ComputerView`, pinned as its owner's `PUT /api/computers/{id}/image` pins it; logged (`pin`). An image the deployment lacks 400; no computer 404 |
| `POST /api/admin/people/{npub}/simplex-move` | the same | `{agent, act: "plan" \| "go" \| "back"}`: the move of an agent's SimpleX link from its person's computer into a SimpleX connector of theirs, on a door of its own (docs/bridge.md, "SimpleX"; cell/src/simplex_move.rs), the same contact in their app, its databases carried. `plan` → `{blocked?, record, awake, link}`, nothing changed (the CLI words the next step from `record.step`). `go` takes its next steps, each recorded in its computer's object, so again it goes on from where it stopped: the connector made and bound as the person (as Settings' Set up does), its inbox's secret set; its computer's link handed over and its save given to the door (its SHA-256 checked as stored), the agent's computer door closed; the connector's `connect`; once the door is linked, its `check`, and the person's old SimpleX chat archived → `{record: {step: "done", …}}`. A staged chat (finite.computer's, never kept) stops at `offered`: its person keeps it, or starts a new chat, on the connector's setup page. `back`, from wherever it stopped: its door's planned stop (once what it took reached its connector: 409 until then) and newest save placed on its computer (its door key taken again; what its door took and had not sent is sent from there), then the connector, once it has published what its door delivered (409 until then), unbound and archived, its history kept, and the old chat unarchived. Its computer asleep, 409 (an always-on computer wakes by itself: ask again); a link not bound, one busy (its agent working in that chat, files or messages on their way), one too large for a door's save, or a deployment that runs no doors, 409 or 413 with its reason, nothing changed. Logged (`simplex-move`) |
| `POST /api/admin/people/{npub}/computer/start-from` | the same | `{save}` (a save's `number`, as its view lists it) → `ComputerView`: its next start restores that save, and each newer save is set aside (its `setAside`: when), kept `SET_ASIDE_KEPT_MS` (30 days) past the rotation and read by its owner's export, never restored by a start (docs/computers.md, "Saves and what a wake restores"). One that won't wake is asleep after it, its strikes counted anew, so its next wake or restart starts it; nothing starts by itself. Again, the same. Logged (`start-from`, with the saves set aside). Running (starting, awake or going to sleep) 409; a save it does not keep, or one found unusable, 400; no computer 404 |
| `GET /api/admin/orgs?after=` | the same | → `AdminOrgs {orgs: [AdminOrg {id, name, createdAt, status, customer, subscription, periodEnd, cancelAtEnd, admins, paidSeats, compedSeats, pending, invoiced?}], next}` |
| `GET /api/admin/health` | the same | → `AdminHealth {orgsPaying, orgsLapsed, seatsPaid, seatsComped, planPushesQueued, quantityPushesQueued, failing: [{queue, target, tries, due}], lastEventAt, oldestCopyAt}` |
| `GET /api/admin/glance?dayStart=` | the same | → `AdminGlance {at, signups: {hour, today, week, total}, signedIn: {day, week}, newPeople: [{npub, email, joinedAt, lastSignInAt, seat, agentAt, computer, computerUp}], logs: {state: "notConfigured"} \| {state: "failed", why} \| {state: "read", at, whyKept?, computersAwakeNow, computersAwakeToday, computersAwakeWeek, trouble: [{computer, kind: wont_wake \| saves_failing \| disk_filling, lines, npub, email, why?: {at, text}}], whyUnread?}}`: the registry's people (signups since `dayStart`, the operator's midnight, at most a day and an hour ago, else 400; unnamed, UTC's), and what the deployment's Workers Logs say, its own Worker's lines alone (`FRAGMENT_WORKER_NAME`: an account holds other deployments), read with its read-only key (`observability_read`; docs/secrets.md), which the admin Worker alone holds, three queries at once, and never from a person's own objects (`fragment_core::glance`). A read is kept two minutes in the admin's cache (`LOGS_FRESH_MS`; its data center's) and answered with when it was read (`at`); past that it is read again, and a read that fails stands on the one kept, up to an hour old (`LOGS_KEPT_MS`), with why (`whyKept`). The newest 50 people; trouble in the last day, the most lines first, a failed save's row with `why`: the reason its newest line gave, and when, if that line is among the day's newest such lines read (`fragment_core::glance::WHYS_READ_MAX`; the platform's words, short, a person's paths left out: `glance::why`; when those lines can't be read, `whyUnread` says why, and the rest stands). A fleet with test levers counts its e2e people too |
| `GET /api/admin/log?before=` | the same | → `AdminLog {entries: [{n, at, operator, action, target, detail}], next}`, newest first: every comp, trial code, pin and ledger command; the newest 10,000 kept |
| `POST /api/admin/objects/{class}/wake` | the same | `{id}` → `{class, id, ready: true}`: starts the platform object `id` (as Cloudflare lists it) of `class` (Registry, Principal, Ledger, Fragment, Computer) as a call would, its schema made current, and answers as a deploy's probe; refused, its `schema_refused`. An id of another class 400. Not logged: it changes nothing a call would not |
| `POST /api/admin/trials/{id}/send` | the same | `{email}` → `{sent, to}`: mails the code and `/welcome?trial=<code>`; an ended code 400 |
| `POST /api/admin/private-agent` | the same, a person signed in with an email | no body read → `PrivateAgent {url, invited}`: where their browser goes, at their own private home (below). Logged (`private-agent`). No home listed for them 404; no email 400; the home refusing or not answering 502 `upstream_failed`, its words passed on |

Comps, orgs and trial codes are under Seats and orgs.

### A private agent

A deployment may list **private homes** (the deploy config's
`private_homes`: `FRAGMENT_PRIVATE_HOMES`, whose home is where, each
`{npub, door}`, its identity door's public URL; and a nostr key in the
store, `PRIVATE_HOME_KEY`, the admin Worker's alone): each a Fragment of a
person's own in a confidential VM (FIN-622), where they sign in with their
own passkeys. A person is listed by an npub of a key they hold or their
identity's, as an operator is (`fragment_core::private_home::home_for`).
While homes are new, a deployment lists its operators' alone. A listed
person's own `GET /api/identities/me` names their home's origin
(`privateHome: {origin}`, the door's); the shell's New agent dialog
offers New private agent (the one way in; New agent shows for a listed
person even before their first agent), and its sidebar a row that frames
the home's own page,
straight from its origin (the shell's `frame-src` names each listed home).
The shell can neither read nor change that frame: whether the home lets
the platform frame it, and what it runs there, is the home's to decide.
Home names are random, so the list names no one.

Asked (`POST /api/admin/private-agent`), the admin asks the person's home's
door (`POST <door>/passkeys/invites`, NIP-98 signed with that key, the body
`{"email": …, "nonce": …}`: the person's own email, as their sign-in here
verified it, never the request's, and a nonce that makes each ask its own;
`fragment_core::private_home`). The door trusts that key's npub alone. For
an email with no account there it makes a one-time invite, good for an
hour, and the person's browser goes to it to make their first passkey
(`invited: true`). For an email with an account there it makes nothing, and
the browser goes to the home to sign in (`invited: false`). So this
deployment, and whoever runs it, can start new accounts at a home and never
get into one: every later passkey there needs one of the account's own.
The answer is held to the door: an invite under its URL, or a sign-in on
its origin; anything else is a 502.

### Places

A person's **places** are this deployment and each private home it lists
for them (A private agent): `places: [{origin, key?}]` on their own `GET
/api/identities/me`, `key` the npub the place acts here with once paired.
A place's own shell reaches this deployment's things with a key of its
own, held by the place (never a browser), which acts as the person, as the
CLI's does: what it may do is decided where everyone's is
(`fragment_core::permit`). `fragment_core::places` holds the rules; the
registry keeps the key (its `keys` row names the place) and the one-use
tickets.

- **Pairing, with no page between.** The place's page sends the browser
  to `GET /places/pair?for=<its origin>&key=<npub>&state=<its own>` (state:
  16 to 128 of letters, digits, `-` and `_`). Signed out, the person signs
  in first and comes back. A place the deployment does not list for them
  is a 403 page and is sent nothing; a key someone else holds, a revoked
  one, or another of theirs that is no place's, a 409 page. Otherwise a
  `302` (framed by no page, `no-referrer`) to `<origin>/auth/paired#ticket=
  …&state=…`: the place's own page alone, the ticket (64 hex, 2 minutes,
  one use) in the URL's fragment. The place checks the state is its own,
  and redeems it with `POST /api/places/pair` `{ticket}`, signed (NIP-98)
  by the key the ticket names → `{identity, origin}`. A ticket spent,
  expired, or redeemed by another key is 401, and spent. The key is then
  the person's, as that place's, mailed to them as every key added is,
  and any key that place held before is revoked: a place acts with one
  key. A phished link lands its ticket at
  the person's own place, where it is useless to whoever sent it.
- **Unpairing.** Revoking the key (`DELETE /api/identities/me/keys/{npub}`,
  Settings' Disconnect) ends what it opened: its tickets, its frame
  sessions. A revoked key doesn't pair again (Identities: it stays
  revoked while it is kept); the place makes a new one.
- **Across origins.** The API (`/api/…`) answers a listed place's page:
  a preflight (`OPTIONS` with `Access-Control-Request-Method`) is `204`
  with what it may send, and a signed call's answer (one with
  `Authorization`) names that origin in `Access-Control-Allow-Origin`.
  Nothing allows credentials, and an answer to a cookie names no origin,
  so a person's session never acts from another page.
- **The live list.** A browser's socket carries no signature, so the
  place's key asks `POST /api/fragments/watch/ticket` → `{ticket,
  expiresAt}` (one use, 60 s; a key that is no place's, 403), and its page
  opens `GET /api/fragments/watch?ticket=` from its own origin (the
  socket's `Origin`). Spent, expired, from any other origin, or its key
  revoked since: 401.
- **Frames.** `POST /api/f/{name}/session` with `embedder: <its origin>`,
  signed by the place's key, mints a frame redemption for a frame of the
  place's page (Frame sessions): its answers show there and in the
  fragment's own frames alone (`frame-ancestors 'self' <origin>`), and
  its page's `__live` hello names the place as its `platform`, the page it
  speaks to, and the deployment's as its `inbox`, where outside senders
  reach it. An embedder the deployment does not list, or a key that is no
  place's or another place's, is 403.
- **At the home.** A private home's cell names its platform
  (`FRAGMENT_HOME_OF`: `{platform, fragments, email}`, `fragments` its
  fragments' origin with `{name}` where the name goes, `email` its
  owner's). It keeps one key for its owner there, sealed in its registry;
  the secret never leaves the cell. Its owner's shell session alone (the
  email a session signed in with, any case; no key, no agent) reaches it:
  `GET /api/places/key` → `PlaceKey {platform, fragments, email, key,
  paired}`; `POST /api/places/key {ticket}` redeems a pairing's ticket
  there; `DELETE /api/places/key?key=<npub>` forgets that key, as one the
  platform revoked, and answers the next; `POST /api/places/sign {method,
  url, payload?}` → `{authorization}`, the NIP-98 header of a call the
  shell makes there itself (GET, POST, PUT or DELETE, under the platform's
  `/api/`, `payload` the body's SHA-256 hex; anything else 400, a key not
  paired 409). `GET /auth/frame?name=&return=&at=<platform>` mints the
  frame's session there with the key (embedder: the home) and sends the
  frame to its sign-in, so the platform's pages show in the home's.
  Anyone else is 403, no session 401, and a cell that is no home 404.
  The home's page names its platform (`<meta
  name="fragment-home-platform">`, empty at any other cell, whose shell
  asks for no key) and may call, picture and frame it (its CSP); the
  shell lists both places' things in one sidebar, and pairs a key never
  paired once a tab, by itself; one revoked waits for a tap.

## Operators: wiping a person

The deployment's operators wipe a person: everything that is theirs or
their agents' is deleted, and their email and sign-in are freed, so their
next sign-in is a new person. **An operator key** is one no person holds
(`fragment operator key <file>` makes one; its npub goes in `operators`):
a wipe ends its target's keys and sessions, so it never removes the key
doing it. An operator known by identity wiping that identity is 400. Any
other signer, or a browser session, is 403; unsigned, 401.

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/people/{person}/wipe` | operators | → `WipeReport`, the dry run; changes nothing |
| `POST /api/people/{person}/wipe` | the same | `{confirm, steps?}` → `WipeReport`: the wipe, as far as one call goes (`fragment_core::wipe::CALL_BUDGET_MS`, or `steps` steps). `confirm` must be the identity the dry run answered (another 409, none 400). Called again, it goes on where it stopped |

`{person}` is an email (whom a sign-in verified it for) or an npub. An
agent is 400 (it goes with its owner); no one, 404 (a wiped identity
still answers, `wiped`). `WipeReport`
(`fragment_proto::wipe`) is `{identity, email, state: live | wiping |
wiped, next, found, ran, done}`: `found` what they and their agents hold
now, `ran` this call's steps (`{step, done, deleted, note?, cleaning?}`).

**The steps** (`fragment_core::wipe::STEPS`, cell/src/wipe.rs), each
idempotent and recorded done only once whole:

- *Begin*, in one registry turn: the person is locked, their and their
  agents' sessions and keys end. Until the last step their sign-in is 403,
  nothing acts as them, and no one adds them to a fragment (404).
- `computer`: its container destroyed, its saves deleted from R2, its
  record emptied.
- `fragments`: each fragment they own ends as a delete ends it.
- `memberships`: they and their agents leave every other fragment, with
  their subscriptions and pushes there; what they wrote there stays.
- `cleanup`: until each ended fragment's cleanup is done (its members'
  lists, its app's database and blobs, its repo). `cleaning` names those
  left, `{fragment, lists, stored, repo, tries, held, error?}`; a part
  refused (4xx), or failing ten tries, is held and tried daily and at each
  call.
- `ledger`: emptied, keeping one row saying so; it refuses everything
  after (404).
- `lists`: their export, then their and their agents' lists, emptied.
- `pictures`: their picture, unless another identity set the same.
- `billing`: their place in their org; an org left with no one or no admin
  ends; Stripe cancels what they pay for (docs/billing.md, "A wipe").
- `connections` (FIN-588, `fragment_core::wipe_connections`): each
  account Pipes holds for their WorkOS user at each connection of the
  catalog, by its Pipes id (never an account-less call, which could reach
  the next person's account under the same WorkOS user). First every
  connection is fenced for them (429 while an import of theirs may still
  land at Pipes: each is recorded before it is sent and kept until Pipes
  answers it, or, unknown (a timeout, a fault, or a restart of the
  registry), up to about two and a half minutes after it was sent, or a
  minute past its end; the call fails the step and a later one tries
  again and lists afresh), then Pipes lists their accounts, and the
  registry confirms the wipe still stands at this step before anything is
  acted on (`registry` waits the same). Each grant is revoked at its
  provider where its row names `revoke`, with an access token Pipes
  vends for that account (Pipes vends no refresh token; Google revoking an
  access token ends the refresh token with it). Only a 200 from the
  provider, Pipes' 404, or a well-formed Pipes answer that it holds no
  active token (`{active: false}`, `needs_reauthorization` or
  `not_installed`) counts as the grant gone; an unreadable vend, or
  Google's 400 `invalid_token` (the access token may have expired while
  its refresh token lives), is a failure. Then how it ended is recorded,
  and only then its account deleted at Pipes, so a call that runs out of
  time after the revoke, or a delete that fails, resumes at the delete. A
  revoke that fails keeps its account (its token is what the next call
  revokes with), says so in the step's `note`, and leaves the step not
  done; once it has failed in 5 calls over at least a day, the account is
  given up: deleted at Pipes, the `note` (of the call whose delete
  answered) and the log saying its grant may be left at the provider. A
  call out of time before an account's vend counts no failure. Each
  account starts within the call's time, its vend and revoke then run on
  (each within its vendor timeout), and its delete starts within the
  call's time too; a wipe the release before left unfinished (any step
  before `registry`) runs this step too.
- `registry`: every row naming them or their agents. The wipe's own row
  stays, and so do orgs' governance logs naming them by npub (never by
  email): each org they were in the content of (Org content) records them
  an admin no more, their waiting offers withdrawn, by the operator.

A wipe leaves what is not the platform's to delete: their WorkOS user
(its Pipes connections are deleted: `connections`), a container snapshot
until Cloudflare expires it,
Workflow history and logs for their retention, code.storage's soft-deleted
repos, their org's Stripe customer and invoices, what they wrote in
others' fragments, and a push they subscribed to on a public fragment
until its service says it is gone.

## Export

A person downloads everything that is theirs as one file (Settings' Your
data, `fragment export`). Only the person, as themselves, starts, reads or
downloads theirs: no agent, no operator, no lever (cell/src/export.rs).

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/export` | the person: the shell's session or their own key (an agent 403, `for` 400, unsigned 401) | no body or `{}` → `ExportView`: a new export, building; while one builds, that one. Past `export::limits::PER_DAY` in 24 hours, 429 `rate_limited`, saying when. A new one expires the last |
| `GET /api/export` | the same | → `{export: ExportView \| null}`, their newest |
| `GET`, `HEAD /api/export/{id}/download` | the person: signed, the shell's fetch, or a navigation the platform's own page started (`Sec-Fetch-Site: same-origin`) with their session | → the archive, `application/x-tar`, `attachment; filename="fragment-export-<YYYY-MM-DD>.tar"`, `private, no-store`; `Range` answers 206. Not theirs, not ready, or gone 404; another page carrying their cookie 401 |

`ExportView` (`fragment_proto::export`) is `{id, state: building | ready |
failed | expired, startedAt, progress: {done, total, bytes}, size?,
readyAt?, expiresAt?, error?: {code, message}, download?}`, `code` one of
`too_large`, `too_many`, `unavailable`, `source_changed`, `timed_out`.

It reads as its person, through the routes their own requests take (each
fragment decides their role and meters the request to its owner): who
they are, their and their agents' lists, each fragment they or their
agents own (a fragment shared with them is only named, `sharedWithMe`),
and their computer's newest save, with the newest one set aside beside it
(docs/computers.md, "Saves and what a wake restores"); a computer on a
disk keeps none, so the export has one taken for it, awake (docs/computers.md,
"A disk"). What a fragment refuses or lacks is
named in its `meta.json` (`skipped`). The archive is one uncompressed tar
whose layout and formats its own README states
(`fragment_core::export::README`); its bounds are
`fragment_core::export::limits`, each a typed failure. Once ready its
person is mailed a link to `/settings`, and it is kept
`export::limits::KEPT_MS`. It is metered to its person (docs/ledger.md).

## Sign-in

A verified `(issuer, subject)` signs a person in: the issuer
`workos:<client id>`, the subject WorkOS's user id. The first makes the
person (Identities). WorkOS must have verified the email (403); it names
at most one person, so a sign-in whose email is another's is 409, never
merged. No route links a second sign-in to a person: AuthKit answers one
begun in a signed-in browser with the session it holds there. Browser
sessions live in the registry, looked up live whenever an answer depends
on who asks; a session lasts 30 days, its token 32 random bytes of which
the registry keeps the SHA-256.

| method & path (platform origin) | what |
| --- | --- |
| `GET /auth/login?return=&login_hint=&screen_hint=` | → WorkOS's authorize URL (`provider=authkit`, `redirect_uri` `<platform>/auth/callback`); `screen_hint` `sign-up` or `sign-in` (others ignored); its state bound by `fragment_login` |
| `GET /auth/callback?code=&state=` | the state must be the browser's cookie's (400); the code exchanged server-side; → `fragment_session` and back to `return`. A WorkOS `error`, a sign-in finished or past ten minutes, or a code WorkOS refuses: 400. A registry of another release refuses it unspent (503 `deploying`), so the same callback again signs in |
| `POST /auth/logout` | ends the session and every fragment session made from it, clears the cookie, and answers a page (200) that goes on to WorkOS's logout (`session_id` its `sid`, `return_to` `<platform>/`). No session: home. Another origin: 403 |
| `POST /auth/switch?return=` | "Use another account": ends this browser's session, then signs in as `/auth/login`, bound by `fragment_switch`. Where WorkOS answers from a session it already held (`auth_time` before the switch, or absent), no one is signed in and the browser goes through WorkOS's logout, so the next sign-in asks; that answer leaves the switch unspent and bound, so its page's Continue, pressed while the browser was already on its way, is answered the same (or, once WorkOS ended that session, asks who signs in, which spends it). Another origin: 403 |
| `GET /auth/fragment?name=&return=` | signed in: → `<fragment origin>/__signin?token=<redemption>` (single-use, 60 s, that fragment only; a session holds at most `REDEMPTIONS_PER_SESSION_MAX` unspent), at once for a fragment of theirs, shared with them, or one they said yes to; while an invite to it waits on their emails and they are not in it, a page with the invite first ("You're invited": who shared it, to view or edit, Accept and open, Decline), whatever they said yes to before (FIN-502); for any other, a page asking first (Asking first). Signed out: sign-in first |
| `POST /auth/fragment?name=&return=` | that page's form (`form`): the yes, remembered, → the fragment's `__signin?token=` (303). Another origin, or a missing or stale token, 403 |
| `POST /auth/fragment/invite?name=&return=` | the invite page's form (`form`, `answer`: `accept` or `decline`, else 400): its yes, as `POST /api/invites/{fragment}/accept`, → the fragment's `__signin?token=` as a member (303), on to `return`; its no, as `decline`, → `/` (303). None waiting: a page saying so (404) with the way on to the fragment; the fragment's refusal keeps it, a page with its status and words. Another origin, or a missing or stale token, 403 |
| `GET /auth/frame?name=&return=` | a frame of the platform's own page signs in to the fragment (Frame sessions) |
| `POST /api/f/{name}/session` | a person's approved key, NIP-98 signed (no session; an agent's key 403), for an app of its own with no browser (a phone's web view), or a place's key for a frame of its page (`embedder`, Places): `{returnTo?, consent?, embedder?}` (at most 4096 bytes; another field, or a `returnTo` off the fragment's origin, 400) → `{consentRequired: false, url}`, `url` the fragment's `__signin?token=` as `/auth/fragment` mints it, at once for a fragment of theirs, shared with them, or one they said yes to; for any other `{consentRequired: true, canonical, email}`, no credential, until it asks again with `consent: true`, the yes remembered as the page's is. `no-store`. The key holds one parent session of its own (30 days, its token never kept, so no one can present it), which redemptions spend as a browser session's; each site session from it lives only while the key is its person's: revoking the key ends them and its unspent redemptions, and no other session |
| `POST /cli/begin` | `fragment login`'s new key, signing this itself (unsigned or stale 401; a key someone holds, or a revoked one, 409) → `{code, url, expiresAt}`: eight letters of RFC 8628's base-20, shown `WDJB-MJHT`, for ten minutes and once, `url` the plain `<platform>/cli`. The registry keeps its SHA-256 with the request's time, city and country, and `User-Agent`; a key keeps its newest `cli_code::CODES_PER_KEY_MAX`. Past `FRAGMENT_CLI_BEGINS_PER_IP_MINUTE` for its `CF-Connecting-IP`, or `CLI_BEGINS_PER_MINUTE_MAX` fleet-wide, 429 |
| `GET /cli` | signed in: a page with one field, for the code; it reads nothing from its address. Signed out: sign-in first |
| `POST /cli` | that form (`form`, `code`, any case, its hyphen or spaces optional): a page naming the email it will act as, the key's last eight characters, where, when and by what the code was asked, "Never type a code someone sent you", and Add. A code no CLI waits on is the page again (400) and a miss: a person's tenth miss in ten minutes makes every code they type 429 until ten minutes after their first. Another origin, or a missing, stale or too-soon token, 403 |
| `POST /cli/approve` | Add (`form`, `code`): the code spent (and its key's others), the key added to the signed-in person, who is mailed (Mail). A spent code 400; a key someone else holds, or a revoked one, 409; another origin or session's token 403 |

**Round trips** (`fragment_core::roundtrip`): every round trip that leaves
the platform and comes back (sign-in and switch at WorkOS, an own key's
sign-in at its provider: Connections) finishes only in the browser that
began it. Its state, 32 random bytes, is kept server side and bound to the
browser by a cookie of its kind (`fragment_login`, `fragment_switch`,
`fragment_own_key`, `fragment_connection`: HttpOnly, SameSite=Lax,
`Path=/`, ten minutes); a callback whose state is not that cookie's is
400. A second round trip of a kind replaces the first. In the cell only an
`auth::Bound`, made by `auth::trip_bound` from the request's own cookie,
finishes one (xtask's `a_round_trip_is_bound_only_by_its_request`).

**The platform's pages** answer `Content-Security-Policy: frame-ancestors
'none'` and `X-Frame-Options: DENY`, but for the share sheet and
`/auth/frame`'s notes, which only the platform's own pages may frame
(`frame-ancestors 'self'`, `SAMEORIGIN`); and `Cross-Origin-Opener-Policy:
same-origin`. Every form on them is 403 from another origin, a fragment's
page included; a POST without `Origin` is no browser's. The logout and
switch POSTs answer a non-cacheable page with a `Refresh` header and
`Referrer-Policy: no-referrer` rather than a redirect, so the shell's
`form-action 'self'` does not block the way to WorkOS.

Over https every session cookie with `Path=/` is named `__Host-…`
(`__Host-fragment_session`, `__Host-fragment_login`,
`__Host-fragment_switch`, `__Host-fragment_own_key`,
`__Host-fragment_site`) and read under that name only, so no fragment's
page can set one for another origin. A fragment's origin's own cookies
are too: the share link's (`__Host-fragview`) and an unsigned visitor's
(`__Host-fragment_anon`, whose hash is its anonymous principal). A
browser still holding one under its plain name from before is sent it,
and the cell ignores it: the share link opens again from its URL, and the
visitor gets a new anonymous principal. Plain http (the dev stack) can
hold no `__Host-` cookie, so there each is its plain name.

**On a fragment's origin**, `GET __signin?token=` redeems a redemption for
that fragment only (another's is 401 and stays unspent; its wait, the
registry's, in `Server-Timing` as `redeem`) and sets
`fragment_site` (HttpOnly, SameSite=Lax, host-only, `Path=/`). A frame
redemption is redeemed only in a frame, any other only outside one: shown
to the other kind it is 401, and spent. Without a token, `__signin` starts
at the platform (straight back if this origin's session is live), only as
a page's navigation: from an image, script or fetch it is 403, and in a
frame it answers a page that posts `{fragment: "signin-blocked", name}` to
its parent. A cookie for another fragment, or whose platform session
ended, is nobody. A platform session keeps its newest
`SITE_SESSIONS_PER_FRAGMENT_MAX` top-level and frame sessions on each
fragment. `POST __signout`, from the fragment's own page only (403
otherwise), ends the sessions its cookies carry, forgets the person's yes
to the fragment, and clears both cookies whatever the registry answers.

### Which cookies count

Every fragment's origin is one site with the others (the suffix is on no
Public Suffix List), so a SameSite=Lax cookie rides on another fragment's
requests. The router counts a browser's cookies on a fragment's origin by
the Fetch Metadata it sends, which no page's script sets; a request whose
cookies do not count is served as a stranger's:

| the request | `fragment_site`, `fragview`, `fragment_anon` | `fragment_frame` |
| --- | --- | --- |
| the fragment's own page's (`same-origin`) | count | count |
| a top-level navigation (`navigate`, `document`), GET or HEAD | count | no |
| a frame's navigation (`iframe`, `object`, `embed`), GET or HEAD | no | count |
| anything else: another page's image, script, fetch, form, any POST | no | no |
| a socket | count when its `Origin` is the fragment's own | the same |
| no Fetch Metadata (an old browser, or none) | count | no |

Every navigation's answer carries `Vary: Sec-Fetch-Dest`. A frame's
navigation is answered `Cache-Control: private, no-cache` (or `no-store`
when the page forbids storage, as a members-only chat does) and
`frame-ancestors`: signed in by a frame session, `'self' <platform>`;
from the fragment's own page, `'self'`; any other frame (a stranger's
answer), `'self' <platform>`. On an embedded platform (Embedded, below)
`<platform>` is followed by its embedder's origin. A signed request
carries no cookies and is unchanged.

### Frame sessions

A frame session is a fragment's session in a frame of the platform's own
page (the shell's windows: decision 6), bound to the platform's origin. A
cross-site frame gets no SameSite=Lax cookie, Safari blocks third-party
cookies, and a page's own code must never hold a sign-in token, so the
platform mints it for that frame alone and the frame keeps it in a
partitioned cookie (`fragment_core::frames`):

- `GET <platform>/auth/frame?name=&return=` mints only for a frame's
  navigation (`Sec-Fetch-Dest: iframe` or `frame`, `Sec-Fetch-Mode:
  navigate`) that a page on the platform's origin started
  (`Sec-Fetch-Site: same-origin`); anything else is 403.
- Where `/auth/fragment` would redeem at once, it answers a frame
  redemption (single-use, 60 s, its embedder the platform's origin) and
  `302` to the fragment's `__signin?token=` (`no-store`, `no-referrer`).
  Otherwise a note in the frame ("Open X in a tab", or "Sign in"), which
  posts `{fragment: "signin-blocked", name, why: "consent" |
  "signed-out"}` to the platform's origin alone.
- The fragment redeems it only in a frame's navigation, as
  `fragment_frame` (`HttpOnly; Secure; SameSite=None; Partitioned`,
  `__Host-` over https), and `302` to the page it was asked for, as it
  was asked. A browser that kept the cookie from it is refused there as
  signed out (401), and that page posts `{fragment: "signin-blocked",
  name, why: "refused"}` to the platform's origin alone; the shell, whose
  frames all come through the mint, says the browser keeps a window's own
  sign-in from it (as `why: "cookies"`). That is so only where the page
  admits no one without a cookie, so the redemption asks the fragment its
  visibility as it redeems: unless it answers members-only (an error, a
  release mismatch or no answer in 2 s counts as not), it `302`s to
  `__signin?check=frame&return=` instead: with the cookie, on to the
  page; without it, a page that posts `{fragment: "signin-blocked", name,
  why: "cookies"}` to its parent. Nothing in a request's URL changes which.
- `fragment_frame` counts only in frames and on the fragment's own page.

### Embedded

A platform may be shown in one other site's page: a private home's, in
finite.chat's. `FRAGMENT_EMBEDDED_BY` names that page's origin
(`cell/src/config.rs`); without it, nothing below changes.

- The shell's page may be framed by the embedder alone
  (`frame-ancestors <embedder>`, no `X-Frame-Options`), and every policy
  that lets the platform's pages frame an answer names the embedder too,
  since a browser checks each ancestor (`fragment_core::frames::Shown`).
  The embedder can lay those pages under a click of its own and steer a
  press, so nothing that grants access is pressed in its frame: each
  such answer is pressed in the home's own tab. The share sheet keeps
  `frame-ancestors 'self'` (no embedder), so the shell opens it in a tab
  of its own there, and the Apps page's Sharing is a link to it. The
  shell reads its notices without `field=1`, so a Vault ask's card is
  Open (its page, in the home's own tab) and Decline, and any notice
  answer the server marks `grants` (an ask for access's Share) is one
  link to the home's own tab (`cell/shell/embedded.js`). Settings'
  Secrets reads there, with a link to the home's own tab.
- A frame signs in as a page does: the same `/auth/login`, provider and
  `/auth/callback`, in the frame. A sign-in begun in a frame's navigation
  (`Sec-Fetch-Dest: iframe` or `frame`) keeps its round trip's state and
  then its session in cookies partitioned under the embedder
  (`SameSite=None; Partitioned`, `auth::Jar`); `/auth/logout` and
  `/auth/switch` in a frame clear them there. The platform's own pages,
  top-level, keep theirs apart.
- Such a cookie rides on every request to the platform made under the
  embedder's page, its own included, so no write counts it by SameSite:
  the shell's API counts the session only with the shell's header,
  `Sec-Fetch-Site: same-origin`, and a write's exact `Origin`, and every
  sign-in form needs that `Origin`.
- A passkey door (`crates/identity-door`, `passkeys.embedded_by`) shows
  its sign-in in that page too, and its other pages in none: adding a
  passkey, the owner's invites and removals, recovery and an invite's
  page each refuse every frame. The embedder's frame lets passkeys in
  (`allow="publickey-credentials-get"`).

### Asking first

Signing in on a fragment is silent on the person's own fragments and those
shared with them (they or an agent of theirs is a member). Any other
fragment learns who they are only once they say yes on the platform's page
(unframed, a form token, a button armed after 800 ms); until then they are
a visitor there. The yes is kept per person and fragment (their newest
1000) until they sign out of it there (`POST __signout`), or the fragment
is deleted.

A fragment's site and frame sessions, their redemptions and its yeses are
its life's alone (`fragment_core::site_signin`): each names the life it
is for by its npub, the fragment's word, and acts for that life only. A
sign-in as a member, or after an invite's yes, is minted for the life
that knew the person; a remembered yes signs them in only to the life it
was given to; a delete forgets its own life's rows, never a newer one's,
and a create forgets the name's earlier ones. A name made again knows no
one an earlier life knew until they sign in again, or say yes again: the
yes page names the life it asked about, and a yes to it once the name was
made again is refused (409), as is one naming none (400: a page from
before pages named a life's npub); a site or frame request whose session
names another life of the name is nobody's there. The iPhone app's yes
names no life yet (docs/technical-debt-ledger.md).

### Opening a fragment by its URL (docs/cloudflare-v1.md, R4)

A top-level GET or HEAD navigation whose `Accept` names `text/html`, that
no session admits (401), goes to `<platform>/auth/fragment?name=&return=`
(`302`, `no-store`). So does one the fragment refuses (403) to the person
its session there names while an invite to it waits on their emails and
the fragment does not know them (FIN-1092): that page shows the invite
first, whatever they opened before. Only their own invites are looked
for; anyone else is refused as below. Any other platform refusal a
browser navigates to on a fragment's origin is a small page with the
refusal's status ("You need to sign in", "You don't have access to X"
with Request access: Asking for access, "This link has changed"),
severing a window that opened it as the platform's pages do
(`Cross-Origin-Opener-Policy: same-origin`); an API
call, fetch, operation, socket, or a request not asking for HTML keeps the
JSON error. An app's own answers pass as they are (the fragment marks its
refusals with `x-fragment-refusal`, dropped before any answer leaves).

`return` is kept only when it begins with one `/`, holds no byte at or
below 0x20, no DEL and no backslash, and, percent-decoded once more, still
does not begin with `//`, `/\` or `/` and a control byte; anything else
returns to `/`. The way back is always absolute on its origin. A pending
sign-in lasts ten minutes and is kept through the next
`FRAGMENT_SIGNINS_PENDING_MAX` starts; expired sign-ins, redemptions and
sessions go on the registry's alarm.

## Sharing

The share sheet is a platform page, never a fragment's: a fragment's page
is its author's code, and sharing grants. It acts through the fragment's
own routes (members, invites, visibility, rotate) as the person signed in
on the platform, so the fragment decides who may do what.

| method & path (platform origin) | what |
| --- | --- |
| `GET /share/<name>` | the sheet, to any member (anyone else a 403 page): who is in and their roles (a member sees members' emails, decision 48; an agent by its title and its owner's email; a person with their agents as one entry, never naming them: decisions 63 and 64), the invites waiting, and General access; for the owner, the controls. It reads nothing from its URL. Signed out: sign-in first |
| `POST /share/<name>` | its form: `form`, `action` and its fields: `invite` (`email`, `role`), `role` (`member`, `role`), `remove` (`member`), `uninvite` (`email`), `visibility` (`visibility`), `rotate` (the share link only), `leave`. Done: 303 back to the sheet; refused by the fragment: the sheet saying why, with its status |

The sheet cannot be driven by a fragment's page. Every POST's `Origin`
must be the platform's (403), and carries `form`, an HMAC keyed by the
session's own token of what the form does (`share:<name>`) and when its
page was made (`fragment_core::form`): missing, another session's, another
form's, sent within 800 ms of its page, or older than 12 hours, it is 403.
Its buttons arm 800 ms after it shows. It sends no CORS headers, is framed
only by the platform's own pages, severs its opener, loads scripts,
styles and images only from the platform (`Content-Security-Policy`), and
sends `Referrer-Policy: same-origin`.

**Reach has no link** (Paul, 2026-11-01 and 2026-11-11, FIN-352;
temporary: docs/technical-debt-ledger.md). A fragment holding a secret or
a door (a connector bound, an agent's SimpleX door) has reach
(`status.reach`, `Sharing.reach` in its owner's row), and is never opened
by its link or public. While it has reach, `link` or `public` visibility
is 403 `reason: private_while_reaching`; while its link opens it
(`Sharing::beyond`: not `members`), `PUT secrets`, `__secrets`, a
connector's link and an agent's door ticket are 403 `reason:
unshare_first`. People named are never refused: its owner adds them at
any role, invites them, and they accept, and they can use its keys as
their role allows. Narrowing it is never refused, and one opened by its
link before the rule keeps serving. The sheet then offers `members` only
and tells its owner, once, under the invite form: "People you add can
use this app's keys." A public address is the same members and
visibility, so no sharing.

**An agent's own is its owner's alone** (FIN-544). An agent fragment
(its kind, or the identity it ran as) has no one in it but its owner and
their own agents, no invite, no link and no public, whoever asks (its
owner, an agent for them, the CLI, the sheet): an invite, its yes, adding
or raising anyone else, and `link` or `public` are 403 "An agent's own
page stays private to its owner." The other way, its first run on a
computer is 403 while anyone else is in it or invited, or its link opens
it. Narrowing is never refused, and one shared before the rule keeps what
it had (debt ledger, "Agent fragments shared before FIN-544"). Its sheet
offers no invite, and no switch but one to close a link from before.

**One reason the link stays shut** (FIN-615 PR 18). Both rules above
come to one answer, the fragment's own (`link_shut` in cell/src/reach.rs):
`alone` for an agent's own, else `reach`, else none. Its visibility
refuses `link` and `public` with it, its status says it (`linkShut`), and
the sheet shows it, never deciding for itself.

**A private home shares nothing beyond its members** (FIN-1254, gap 6;
Paul, 2026-12-11: "Public apps shouldn't be on the home they should be on
finite.place"). A deployment with `FRAGMENT_SHARING=members` (a home's
release sets it) serves every fragment as `members`, whatever its owner
set, at every address (`fragment_core::permit::Shareable::served`, read
where the cell reads its visibility), so no link opens one and none is
public. A new app is made `members`; `link` and `public` are 403 `reason:
members_only_here` from its visibility, a create that asks for one (which
makes nothing) and the sheet's form. Its status says `membersOnlyHere`,
the sheet has no switch and says why, and the app and the CLI offer no
link. What its owner set is kept, not rewritten: without the setting,
each is served as its owner last set it.

**"Only you" or "Shared"** (FIN-615 PR 18). Each fragment says which,
derived as it is read and never kept. It's "Only you" when its owner's
list row says `onlyYou` (`Sharing::only_you`: members only, with no one
else in it or invited). Any other of theirs is "Shared", and so is
anyone else's. The shell reads it from the list alone, so the word
changes when the list does. It shows the word on the Apps page's row,
then what shares it, and in each open window's header, with a globe
while its link or public opens it.

On a chat one of the owner's agents is in, `fragment members add` says
"Anyone here can ask your agent to do anything you can, and see what it
finds." (`fragment_core::permit::asked_here`), and the sheet shows the
agent's card saying so: whoever is in its owner's chat may ask it, and
it acts for its owner (Who asked: mandates, "In a room its owner shared
it into").

### Invites by email

Sharing is by email (decision 48), and an invite waits for its person's
yes (decision 63). The owner, or their agent for them, invites an email at
`viewer` or `editor` (`POST /api/f/<name>/invites`):

- Someone in it already is 400 `invalid_request`, saying as what; a role
  changes only with `PUT members`.
- Anyone else's invite waits `INVITE_TTL_S` in the fragment; the registry
  keeps it against the email and mails a link to the platform's page
  (never the fragment's address): the fragment's sign-in there,
  `<platform>/auth/fragment?name=<fragment>`, which shows the invite to
  accept before it opens the fragment (FIN-502). It answers `{invited}`.
  (`{member}` was an older answer: clients still read both.) A deployment
  that sends no mail (no `mail_from`: a self-hosted box) mails nothing,
  and the invite waits all the same, among its person's notices.
- Whoever signs in as the email sees it (`GET /api/invites`) and accepts,
  becoming a member at its role (a stronger one they hold is kept), or
  declines (`invite.declined`). Their agents come in with them, each a
  member as itself at their role, capped (R17; decision 64); one they make
  later comes in too. Their role is their agents' (an agent's own is 400),
  and removing or leaving takes them all out. An accept the fragment
  cannot take (at `MEMBERS_MAX`, or unreachable) keeps the invite. Only
  someone signed in as the email answers it; signing in never makes or
  meets a share. (Invites mailed before decision 63 are still met at
  sign-in until they run out: debt ledger, "Invites from before their
  yes".)
- An invite runs out at its expiry. Inviting the same email again renews
  it and mails it again; `DELETE invites/<email>` takes it back.
- A fragment holds at most `INVITES_MAX` waiting, and an email
  `INVITES_PER_EMAIL_MAX` across the fleet (429). A person mails at most
  `INVITE_MAILS_DAILY_MAX` a day, their agents' counted in (429). A mail
  the service does not send takes the invite back.
- No event names the email: `invite.created` and `invite.revoked` say a
  role and who made them, `invite.declined` no one, `member.joined` the
  npub that accepted.

Adding someone directly (`PUT members`) works only within one person: the
owner, or their agent for them, adds the owner's own agents. Anyone else
is 403, saying to invite them by email.

A person answers their own invites, with their session or a key; or
their own agent does, `for` them and not held (its yes makes its owner a
member). Any other agent is 403; a person naming `for` 400:

| method & path | body → answer |
| --- | --- |
| `GET /api/invites` | → `InvitesWaiting {invites: [{fragment, role, title, from, email, expiresAt}]}`: those waiting on their emails, soonest to run out first; `title` the fragment's as sent, `from` the sharer's email (an agent's: its owner's; null when no one signs in as them now) |
| `POST /api/invites/{fragment}/accept` | `{}` or none (else 400) → `InviteAccepted {fragment, role, open}`, the fragment in their list before it answers, `open` its page (Notices). None waiting: 404 (`reason: gone`); the fragment's refusal keeps it |
| `POST /api/invites/{fragment}/decline` | the same → `{ok, declined}`; none waiting: 404 (`reason: gone`) |

Each waiting invite is also a notice of theirs (Notices), with Accept and
Decline, and the page a sign-in to its fragment shows first
(`/auth/fragment`), with the same two. Their pages are told when the invites waiting on them change:
`{type: "changed"}` on `GET /api/fragments/watch`, as for any notice
(`invited`, sent before FIN-458, no more).

### Asking for access

Someone signed in who is not in a fragment asks its owner for it
(FIN-502). The fragment's "You don't have access to X" page links to
`<platform>/auth/fragment/ask?name=&return=`, the platform's page: an
invite to it waiting on their emails sends them to it
(`/auth/fragment`); someone in it already (or whose agent is) is told so,
with the way in. Otherwise the page says its owner sees their email, with
Request access (a sharing page's protections: unframed, a form token
bound to the session and this fragment, armed after `form::DELAY_MS`, a
POST from the platform's origin alone). The requester never learns who
owns it.

- The fragment names its owner, and the registry keeps the request
  against them and the fragment's life (its npub: a name made again is
  another life, whose owner hears a request anew), as
  `fragment_core::registry::asks` says: one a fragment and person, waiting
  `ACCESS_ASK_TTL_S`. It is a notice of the owner's (Notices): its title,
  "<email> asked for access to it.", with Share as viewer and Share as
  editor (their own `POST /api/f/<name>/invites` to that email, at that
  role: Invites by email) and Dismiss. Their pages are told.
- The owner is mailed who asked for what, with a link to the platform's
  page, at most `ACCESS_ASK_MAILS_DAILY_MAX` a day; past it, the request
  is their notice alone. A mail the service does not send is logged; the
  request stands.
- An invite to the requester's email answers it: the request is gone
  (dismissed ones too). So does the end of the life it asked (its own
  requests, never a newer life's), and a request from the name's next
  life ends any its earlier lives left. An invite that came while the
  page was open is shown when it is sent, and nothing is kept.
- The page names the life it shows (its npub, a hidden field): sent after
  the name was deleted and made again, it asks no one (404), so a new
  owner of the name never learns who asked the old one; one naming none
  is refused (400). The fragment holds its plane's lock while the
  registry keeps a request, so its delete waits for it: a life's end
  forgets every request of that life.
- Dismissed, it leaves the owner's notices, and stays `ACCESS_ASK_QUIET_S`
  so asking again tells them nothing. The requester is never told: asking
  again, waiting or dismissed, is answered as asked already.
- A person asks at most `ACCESS_ASKS_DAILY_MAX` times a day, and a fragment
  holds at most `ACCESS_ASKS_PER_FRAGMENT_MAX` (429). A person's wipe takes
  their requests, those to fragments of theirs, and their counts. Only a person asks,
  with their session; a request gives them nothing until an invite of the
  owner's and their own yes (decision 63).

| method & path | who | answer |
| --- | --- | --- |
| `GET /auth/fragment/ask?name=&return=` | a person signed in on the platform (signed out: sign-in first) | the page above: an invite waiting, → `/auth/fragment` (302); in it already, a page saying so (200) |
| `POST /auth/fragment/ask?name=&return=` | that page's form (`form`) | the request kept, then a page: "Request sent", or "Asked already" when one was kept (waiting, or dismissed); refused, a page with its status and words. Another origin, or a missing or stale token, 403 |
| `POST /api/access-requests/{fragment}/dismiss` | the fragment's owner (their session or a key), or their agent acting `for` them | `{requester}` (the npub that asked; another field, or no identity, 400) → `{ok, dismissed}`; none waiting from them on the caller: 404 (`reason: gone`) |

### An app's owner

An app's owner is a person or an org (FIN-222; docs/cloudflare-v1.md,
decisions 66 to 71). An org's app bills the org's ledger, and its admins
act as its owner without a row in it: they invite, remove, deploy, delete
and move it as an owner does. A move is one owner change, either way: a
person's app or brain into their own org, or an org's app to a person.
Its owner offers it, in person, and whoever speaks for the new owner
says yes (one of the org's admins, or that person); an offerer who speaks
for both moves it at once. The mover stays in as an editor; whoever owned
it before stays in as one too. Agents, chats, skills, session archives
and connectors are a person's own and never move, and an org's app never
installs as one (`status.code.error` says why). An org with no credit of
its own takes no app (`budget_used_up`, the offer kept).

A move takes the app's owner's call grants with it (an org's app is lent
nothing of anyone's), and bills what it used before the move to whoever
owned it then. Its requests for access go to its new owner, and a request
from someone who speaks for that owner is dropped. An agent moves nothing
and answers no move, for anyone.

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/f/{name}/owner` | its members | → `AppOwner {owner, moving?, yourOrg?}`: `owner` is `{kind: "person", id, email?}` or `{kind: "org", id, name?}`; to its owner, the move waiting (`{to, by, at}`), and the org they could move it into (a person's own app or brain; none while they are alone in it, or it takes no app now) |
| `POST /api/f/{name}/owner` | its owner, in person | `{kind: "org", id}` (their own org; another's 403) or `{kind: "person", email}` (an org's app; no one signed in as it yet 404) → `AppOwner`. A kind that never moves 400; one waiting already 409; at `MOVES_WAITING_MAX` on its new owner 429 |
| `DELETE /api/f/{name}/owner/move` | its owner, in person | → `AppOwner`, its offer taken back (none waiting is no fault; one being accepted now 409) |
| `GET /api/moves` | a person, in person | → `MovesWaiting {moves: [{id, fragment, title, from, to, by, byEmail?, at}]}`: those waiting on them, or on the org whose apps they administer, newest first |
| `POST /api/moves/{id}/accept` | whoever it waits on | `{}` or none (else 400) → `MoveAnswered {fragment, owner}`: it moved. None waiting on them, or one spent since (the app was deleted, its owner changed, or the offerer lost permission): 404 (`reason: gone`). The new owner's ledger refusing, or an app with no room for its new members, keeps it; another answer of it under way is 409 |
| `POST /api/moves/{id}/decline` | whoever it waits on | the same → `MoveAnswered {fragment}`, forgotten |

Each move waiting is also a notice of theirs (Notices, `move:<fragment>`),
with Accept and Decline, and their pages are told when one changes, as
for an invite. A `for` or a mandate on `/api/moves` is 400. An app’s
settings let its owner move it. Settings lists an org’s apps for its admins (`GET /api/org/apps`, Seats and orgs); `fragment owner` and
`fragment moves` are the CLI's.

### Who has access to what

`GET /api/access` (a person, signed or with the shell's session; an agent
403, `for` 400) → `Access {fragments: [{name, kind, title?, sharing?,
agents?, members?, more?, invites?}]}`: each fragment they own, in their
list's order, `sharing` and `agents` as their list has them. A fragment
someone else may be in or invited to is asked, as the person, for its
members and invites: its first `ACCESS_ASKED_MAX`, `ACCESS_ASKED_AT_ONCE`
at a time. `members` is everyone but the owner (at most
`ACCESS_MEMBERS_MAX`; `more` counts the rest), each `{principal, role,
kind, email?, name?, title?, owner?, ownerEmail?}` (a person by email; an
agent by its label, title and owner's email), and `invites` as `GET
invites` answers them. At most `ACCESS_PROFILES_MAX` identities are named
by email. A fragment that does not answer keeps its list's counts.

## Control API

Every route here is signed (or the shell's session: The shell), but the
inbox's, which takes its token. `{name}` is a fragment's name in full.

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/fragments` | a person who is not a guest; an agent for its owner (the owner's, billed to them, its maker an editor) | `{label \| name, visibility?, template?, title?, agent?}` (Names) → `{name, npub, owner, visibility, viewToken, inboxToken, repo, canonical}`. `agent`, one of the maker's own agents (its identity), is an editor from the first moment, in every list row of it, its computer told it joined, as `PUT members/{agent}` adds one after, once its template is installed (a template that fails to land tells it when a retry lands it); anyone else's is 403, and nothing is made; with a connector's template (`telegram`, whose only editor is its owner) it is 400, and nothing is made. A guest is 403 `forbidden` (`Spend::Create`), however asked, and past the overdraft 402 `budget_used_up`; a ledger that does not answer refuses none. `visibility` defaults to `link`, but `members` for a chat, an agent or a session archive (`Visibility::made_from`). The fragment's own key is made in its cell, sealed. With `template` (`blank`, `todo`, `inbox`, `calories`, `doc`, `studio`; any other is 400 and nothing is made), the template's files are main's first commit (its `fragment.json` stamped with the name, and `title`, a default its face, made with `title`, has already) and live once the create answers; one that fails to land is retried by the alarm (`template.failed`). `agent`, `chat`, `brain`, `skills`, `sessions`, `telegram`, `simplex`, `slack` are blessed (decision 40): no repo until its first file (Names), whose seed makes main's first commit `{"template"}`, and the release serves the rest (Apps; a session archive, which `fragment session import` makes: templates/sessions/README.md). `board`, `notes`, `slides` are the CLI's only. A `title` (1 to `TITLE_MAX_CHARS`) needs a `template` (400): it is the face's from its making (An agent's name and picture). A blessed template's `repo` is `""`: made at its first file (Names); its agent's computer is told it joined once the release's install stands. Its waits, in `Server-Timing` (`<part>;dur=<ms>`): `ledger`, `object` and, an agent's, `agent`; then its object's `identity` (with `agent`), `key`, `repo`, `manifest`, `list`, `seed` (with `template`), `joined` (with `agent` and no `template`: its computer told; a template's seed tells it once it lands) and `alarm` (a blessed template's: `identity` with `agent`, `key`, `manifest`, `install`, `list` and `alarm`) |
| `GET /api/fragments` | any signer | → `FragmentList` (docs/wire, `fragments.list`): a `ListedFragment` row for each fragment they hold a role on. `limits` (`UploadLimits`), what a message of theirs may carry. An agent's `?for=<id>` lists that identity's, as the agent acts with them, with the agent's own `limits`, and of their listed records those its role there reads (Listed records) |
| `GET /api/fragments/watch` | any signer; the shell's session with the platform's exact `Origin`; a place's `?ticket=` from that place's page (Places) | a WebSocket of `ListWatchFrame`s (docs/wire, `fragments.watch`). A fragment's page is refused like no one (401). At most `LIST_WATCHERS_MAX` a list (429). Not for `for` |
| `PUT /api/fragments/{name}/archived` | any signer with a role on it | `SetArchived` → `Archived` (docs/wire): their own view, in their list's row only. It goes when they leave, or the fragment is made again. No role, none, or a bare label 404; a bad body 400. Not for `for` |
| `PUT /api/fragments/{name}/dock` | the same | `SetDock` → `Docked`: whether their dock shows it, as archiving is (every fragment is on it until taken off); their list's sockets are told. Not for `for` |
| `PUT /api/fragments/{name}/pinned` | the same | `SetPinned` → `Pinned`: whether they pinned it, as archiving is (nothing is pinned until pinned); their list's sockets are told. It goes when they leave, or the fragment is made again. Not for `for` |
| `PUT /api/fragments/{name}/microphone` | the same | `SetMicrophone` → `Microphone`: their yes to its page using their microphone (none until they say yes), which the shell asks behind a press in its page (One ask) and lends its frames by (`ListedFragment.microphone`); on a chat of the release's chat template, their one yes for every such chat. Their list's sockets are told. It goes when they leave, or the fragment is made again. Not for `for` |
| `PUT /api/fragments/{name}/seen` | the same | no body → `Seen` (`unread: 0`): they have seen its messages up to the newest their search holds; it never goes back. Any body 400. Not for `for` |
| `GET /api/search?q=` | any signer | → `SearchAnswer` (docs/wire, `search.find`; Search). `q` once, at most `SEARCH_QUERY_MAX_BYTES` and `SEARCH_QUERY_WORDS_MAX` words (400). Not for `for` |
| `POST /api/search` | any signer, `for` too | `Across {q, in, limit?, mode?, fields?, after?, before?}` → `FoundAcross {results, fragments, semantic}`: one question asked of several fragments' indexes (Search across fragments) |
| `GET /api/access` | a person | Sharing, "Who has access to what" |
| `DELETE /api/f/{name}` | the owner (never an agent) | → `{ok, deleted}` once it is gone: 404 to everyone, out of its owner's list, its name free. Its members' lists, app database and blobs go after, by its alarm (`fragment_core::ended`: retried, a part refused or failing ten tries held and tried daily). An agent fragment's agent leaves its computer and is named by it no more. Its code.storage repo is deleted by the same alarm, retried and held as the rest, whether it is named by the life's own key (Names) or by its owner (a fragment made before that naming). An owner-named repo a delete left before deletes took them waits for a sweep (FIN-540). A life made again under the name, even before that delete, has a fresh repo of its own and is untouched by the old one's cleanup. Nothing reaches copies outside the platform: what an agent's computer synced, or exports people downloaded |
| `GET /api/f/{name}/status` | viewer | → `FragmentStatus` (docs/wire, `fragments.status`), as the caller's role sees it: the share link's and the inbox's tokens only for those who hold them |
| `GET /api/f/{name}/manifest` | viewer | → `fragment.json` at main; none 404 |
| `GET /api/f/{name}/manifest/live` | viewer | → `LiveManifest` (docs/wire, `fragments.manifestLive`): the manifest live runs now, from what its install keeps, each default said, with the code's `sha` and why a later deploy was refused (`error`); nothing deployed 404 (the debt ledger, "The typed manifest is at `manifest/live`") |
| `GET /api/f/{name}/members` | viewer | → `MemberList` (docs/wire, `members.list`); to the owner, and their agent for them, each person's `email` too, as the share sheet shows it (decision 48); on a connector bound as an agent's door, that agent's row says its `door` while it is open (An agent's doors) |
| `PUT /api/f/{name}/members/{id\|npub\|email}` | owner, or their agent for them | `{role: viewer \| editor}` (another field 400) → the member, added or its role changed. A new member this way is one of the owner's own agents alone; anyone else 403 (invite them). An email no one signs in as, 404. A person's agents follow their role (an agent's own 400). A chat's lead agent (the first added) is never set below `editor` (400). An agent on a computer is told (`joined` on its `tasks`) and its computer woken. Its waits, in `Server-Timing`: `identity`, `list`, `joined` |
| `DELETE /api/f/{name}/members/{id\|npub\|email\|me}` | owner, or their agent for them; the member | → `{ok, removed}`, closing their feeds. A person goes with their agents in it, and such an agent takes its person and their other agents (decision 64). A chat's lead agent is removed by no one else (400); it may leave |
| `POST /api/f/{name}/invites` | owner, or their agent for them | `{email, role}` → `{invited: {email, role, expiresAt, createdBy}}` (Invites by email). In it already 400 |
| `GET /api/f/{name}/invites` | the same | → `{invites: [{email, role, expiresAt, createdBy}]}`, oldest first |
| `DELETE /api/f/{name}/invites/{email}` | the same | → `{ok, revoked}`; none 404 |
| `PUT /api/f/{name}/visibility` | the same | `{visibility}` → `{ok, visibility}`. Leaving `members` makes a new share link |
| `POST /api/f/{name}/rotate` | the same | `{scopes?: [inbox, view]}` → `Rotated {inboxToken, viewToken, rotated}`; a new view token closes link holders' feeds |
| `PUT /api/f/{name}/cap` | the owner (never an agent) | Ledger |
| `PUT /api/f/{name}/secrets/{KEY}` | editor | `PutSecret {value, hosts}` (at most `SECRET_MAX_BYTES`; 1 to `SECRET_HOSTS_MAX` hosts, each a bare host name: no scheme, port, path or wildcard) → `{ok, name, hosts}`, sealed per Durable Object (docs/secrets.md). `job.fetch` fills it only toward one of its hosts, over https, in a request that sets no `Host`, `Forwarded` or `X-Forwarded-Host` (`fragment_core::secrets::may_fill`). Hosts change only with the value. No event or refused fetch names a host. |
| `GET /api/f/{name}/secrets` | editor | → `SecretList {secrets: [{name, hosts}]}`; values never leave |
| `DELETE /api/f/{name}/secrets/{KEY}` | editor | → `{ok, removed}` |
| `GET /api/f/{name}/door` | its owner | → `{bound: {door, agent} \| null}`: whose door this connector is (An agent's doors) |
| `POST /api/f/{name}/door` | its owner, in person (never an agent) | `{act: "link", agent}` → `{door, agent, relayed}`, or `{act: "unlink"}` → `{ok}` (An agent's doors). No connector, one the deployment does not allow, or an agent not the owner's, 403; another `act` 400 |
| `GET /api/f/{name}/storage-token` | editor | → `{token, repo, api, expiresAt, write: true}`: ES256, this repo, `git:read`+`git:write`, `STORAGE_TOKEN_TTL_S` |
| `GET /api/f/{name}/storage-token?access=read` | a member, viewer and up | → the same with `write: false`: `git:read` alone. A token reads the repo's whole history, not only main's files, so membership decides either (`permit::decide`, `Action::Repo`): no visibility floor, share link or agent of theirs in lends one, and an agent acting for someone holds the lower of their membership and its cap (R17). A host before it named no `write` (its tokens all wrote), and a client that sends no `access` is refused as a viewer was before (403): an older CLI never holds a token it cannot push with. Another `access` 400 |
| `POST /api/f/{name}/refresh` | editor | `{ref?: "main" \| "live"}`, the ref the writer moved (none, or no body: both; another ref 400) → `{ok, refs: {main: {pin, moved} \| {absent}, live: …}}`, the refs it read, once a moved live is installed. A writer to the repo asks this after its push; the platform follows its own moves, and a busy fragment's poll is the backstop (`FRAGMENT_POLL_INTERVAL_S`) |
| `POST /api/f/{name}/files` | editor | `{files: [{path, text \| base64} \| {path, delete: true}], message?, key?}` → `{commit}`: one commit to main (at most `FILE_WRITES_MAX` files, 400; `API_FILES_WRITE_MAX_BYTES` decoded in a body of `BODY_MAX_BYTES`, 413; relative paths, no `.` or `..`). The same `key` from the same person answers the first commit again; a write of what main holds commits nothing. Main moves at once; live does not |
| `POST /api/f/{name}/deploy` | editor | `{note?}` → `{live, changed, canonical}`: live to main's tip, guarded against a live that moved meanwhile; the app installs at once. `changed`: whether live moved during the call (by this deploy, by the first deploy of a template's seed it set off, or by another writer meanwhile); false when main's files were live already (live at main's tip, or, after a rollback, a restore of it that would change nothing): no commit, and live where it was. A cell before it leaves `changed` out |
| `GET /api/f/{name}/files` | viewer | → `FileList` (docs/wire, `files.list`) `{ref, files: [{path, size, mode, lastCommitSha, machinery, blob?, sha256?, release?}]}` at main; a pointer's `sha256` is its blob. A blessed template's data from the release is listed beneath (`release: true`) |
| `GET /api/f/{name}/file?path=` | viewer | → the bytes at main (docs/wire, `files.read`; `x-fragment-ref`); with none of its own there, a blessed template's data file |
| `PUT /api/f/{name}/blobs/{sha256}` | editor; on a hosted door, also its bound agent acting as itself (its replies' files: An agent's doors; `fragment_core::permit` rule 5) | the bytes (`content-length` required, at most the deployment's `limits.uploadMaxBytes` from a person and `BLOB_MAX_BYTES` from an agent; past it 413, unread), hashed on the way → `{ok, sha, size, stored}`; other bytes 400. Its `content-type` is what `__blob` serves when it is passive media (Blobs) |
| `GET`, `HEAD /api/f/{name}/blobs/{sha256}` | viewer | → the bytes (ranges 206) |
| `GET /api/f/{name}/card` | viewer | → the preview card: a 1280×800 JPEG, `ETag` its SHA-256, `private, no-cache`, `X-Fragment-Ref` the live it shows (an upload has none); `If-None-Match` 304; none yet 404 (Cards) |
| `POST /api/f/{name}/card` | editor | → `{ok, live, since, joined}`: a shot of the live again (Cards). A chat, agent or members-only fragment, or nothing deployed, 400; an owner who pays for nothing 402; within `card::AGAIN_EVERY_MS` of the last ask, 429 |
| `PUT /api/f/{name}/card` | editor | a 1280×800 JPEG of at most `card::BYTES_MAX`, whole (`media::jpeg_whole`) → `{ok, blob, size}`. Anything else, or a chat or agent, 400; too big 413; past the overdraft 402 |
| `GET /api/f/{name}/icon`, `PUT`, `DELETE`, `POST …/icon/make` | Icons | |
| `GET /api/f/{name}/comments`, `POST`, `PUT …/comments/{id}`, `DELETE …/comments/{id}` | Comments | |
| `GET /api/f/{name}/events?since=` or `?tail=` | viewer | → `{events: [{id, at, kind, summary, data}]}`, oldest first: after `since`, or the newest `tail` (1 to `EVENTS_PAGE`; else, or with `since`, 400). `AUDIT_KEPT` kept |
| `POST /api/f/{name}/ops/{op}` | the operation's role | `{id, input}` → `{result, replayed}`; a job's `result` is `{run, status}`. An `input` with an object whose first key, keys sorted, is `$serde_json::private::RawValue` is 400: serde_json keeps that key for itself, and will not keep such JSON as raw JSON (`fragment_proto::kept_raw`); so are a record's body (a post, an app's or a job's publish) and a scheduled record |
| `GET /api/f/{name}/runs?status=&op=&limit=` | viewer | → `{runs: [{id, op, via, trigger, principal, status, attempt, depth, createdAt, finishedAt, error}], counts, paused}`, newest first (30, at most 200); `counts`: how many runs of each status, of every row, `op`'s alone when it names one |
| `GET /api/f/{name}/runs/{id}` | viewer | → one run with `input` and `output`. A channel's run whose channel the asker may not read (or no longer declared) withholds `input` and `error` (`withheld: true`). `output` is the app's own answer, shown to viewers whatever it copied |
| `POST /api/f/{name}/replay` | editor | `{run}` → `{ok, run, attempt}`: a `held` or `blocked` run again |
| `POST /api/f/{name}/pause` | editor | `{op, paused}` → `{ok, op, paused}`: its triggers stop or start; calls are never paused |
| `GET /api/f/{name}/triggers` | viewer | → `{triggers: [{cron \| channel \| files \| installed, run, from?, kinds?, paused, said?, nextAt?}], paused}`: a cron one says its schedule in words (`said`, as a `Schedule`'s) |
| `GET /api/f/{name}/schedules` | viewer | → `{schedules: [Schedule]}`, oldest first, each one whose channel the asker may read (Scheduled records) |
| `POST /api/f/{name}/schedules` | editor holding the channel's post role | `{cron, channel, record, when?}` → `{schedule, replayed}`; optional `when` (`{fragment?, op, input?, field}`) guards each tick via a read-only query as the schedule's asker (bound to the target's life `npub`); a `record` with `relayed`, or that answers a question, 403; past the overdraft 402 |
| `PUT /api/f/{name}/schedules/{id}` | editor | `{paused?, cron?, channel?, record?}` (at least one) → `{schedule}`; editing content validates `cron`/`channel`/`record` and records the editing caller's `asker`, its `when` guard kept as it is; a resume or edit past the overdraft 402; one whose channel the asker may not read 404 |
| `POST /api/f/{name}/schedules/{id}/fire` | editor, and only the schedule's asker (in person or through their own agent) | `{force?}` → `{fired, skipped, reason?, record?, schedule}`: triggers a scheduled record immediately between cron ticks; evaluates any `when` guard live as the schedule's asker (`force: true` bypasses `when.field` truthiness while still enforcing live access and role checks); anyone else 403; past the overdraft 402 |
| `DELETE /api/f/{name}/schedules/{id}` | editor | → `{ok, removed}`; none 404 |
| `GET /api/f/{name}/database?table=&offset=` | the owner (never an agent) | its app's database, for an export (`__dump`, cell/platform.mjs). No `table`: `{schema: [{type, name, table, sql}], tables}`, the platform's own tables left out. A `table`: `{table, offset, rows, next}`, at most 1000 rows and about 4 MiB from `offset`, each a JSON object (a blob `{"$base64"}`); not in the schema 404. No app code: 404 `no_code` |
| `POST /api/f/{name}/inbox` | the inbox token, or the secret its code's `inbox` names (Apps) | the token in `x-fragment-inbox-token` or `?t=`, or, when its code names an inbox, its secret in its header or its HMAC signature (and no token: 403 otherwise, saying why a signature is refused); JSON `{source?, payload}` (any other JSON, or text, is the payload), at most 64 KiB → `{ok, seq, runs}`, or its `answer` query's. Bad token 403; `INBOX_PENDING_MAX` pending 429 |
| `POST /api/f/{name}/subscriptions` | a member who may read the channel | `{channel, url}` → `{id, channel, url}`: each new record POSTed to `url` as `{type: "record", fragment, channel, record}` (unsigned: the URL is the capability; egress-checked; at most 32 a fragment; a 404 or 410 drops it; a removed member's go; each record is sent only while its subscriber, as itself, reads the channel as declared then: its role, lowered by its hold where it is an agent beside its person, asked when it subscribes, when the outbox queues the record, and again by the queue's consumer before each send and retry; one lowered or held, or a channel raised or dropped by a deploy, is sent nothing, the subscription kept: `fragment_core::subscription`). `{channel, wake: true}` in place of `url`, from a computer's egress alone (400 from anywhere else), wakes its agent instead: each record goes to the agent's own fragment, which wakes the computer it runs on (docs/computers.md) |
| `GET /api/f/{name}/subscriptions` | a member (the owner sees all) | → `{subscriptions: [{id, principal, channel, url, wake, createdAt}]}`: an agent's wake has no `url` |
| `DELETE /api/f/{name}/subscriptions/{id}` | its subscriber, or the owner | → `{ok, removed}` |
| `GET /api/f/{name}/channels` | viewer | → `{channels: [{name, read, post, signedIn, from, listed, seq}]}`: `events`, `ops`, `inbox`, and the app's (Apps) |
| `GET /api/f/{name}/channels/{channel}?after=\|before=&limit=` | the channel's reader | → `ChannelPage` (docs/wire, `channels.read`): at most `CHANNEL_PAGE` records and, past its first record, `CHANNEL_HTTP_PAGE_MAX_BYTES` of bodies, always ascending. Both cursors, or a bad cursor or limit, 400 |
| `POST /api/f/{name}/channels/{channel}/held` | the channel's reader | `{ids}` (at most `HELD_IDS_MAX` post ids) → `{held}`: those of them the channel holds as the asker's own posts (by each post's key, `post:<asker>/<id>`), in the order asked; never another poster's. Past `HELD_IDS_MAX`, 413. A SimpleX link's move asks it, so its door never relays again what its computer's chat holds |
| `GET /api/f/{name}/channels/{channel}/newest` | the channel's reader | → `ChannelNewest {channel, records}` (docs/wire, `channels.newest`): each poster's newest record of each kind the channel keeps the newest of (Newest records), the newest first, at most `NEWEST_KEPT_MAX`; none when it keeps none |
| `POST /api/f/{name}/channels/{channel}` | the channel's `post` role | `PostRecord` → `Posted` (docs/wire, `channels.post`): `body` (any JSON, at most `RECORD_BODY_MAX_BYTES`, 413; with an object whose first key, keys sorted, is serde_json's own `$serde_json::private::RawValue`, 400: `fragment_proto::kept_raw`) appended as a `message` record naming the poster, with no app code, reaching sockets, subscriptions and triggers. The same id and body again answer that record (and finish what the first left); the same id otherwise 409. A channel without `post`, and `events`, `ops`, `inbox`, 403; `signedIn` refuses an anonymous poster (401); `from` refuses all but a member of that kind posting as itself (403). A `public` poster spends a public call |
| `PUT /api/f/{name}/channels/{channel}/draft` | the channel's `post` role | `PutDraft` → `Done` (docs/wire, `channels.draft`): a record its poster is writing, whole so far (at most `RECORD_BODY_MAX_BYTES`), to the sockets following the channel (`draft` on `__live`), never stored; `text: null` stops it. At most 10 a second a fragment (429); `turn` is `^[A-Za-z0-9._:-]{1,128}$` |

With `GET /api/f/{name}/channels?joined={channel}`, a signed-in person
who is a direct member can also get `join` alongside `channels`. It holds
`{fragment, principal, role, channel, version, after}`. The fragment is
the life's npub. The version identifies this membership within that life,
increases on rejoin and stays the same on a role change. The first
subscription uses `after`, the last sequence at join (zero when empty).
Resume from saved progress only for the same life, person, channel and
version. A channel can expire records in the meantime.

This applies to declared app channels readable by viewers both at join
and now. The creator starts at zero for channels installed after creation.
For memberships predating Fragment step 24 the snapshot starts at upgrade.
Without a known boundary or a direct person membership, `join` is absent.
The cursor grants no access. Page and socket reads still check permission.

### Search (decision 9; docs/cloudflare-v1.md, lesson 12)

Search is FTS5 in each person's `Principal` cell, fed by the fragments as
the list is (cell/src/search.rs, `fragment_core::search`).

- **What is searched.** A record is a message when its body is an object
  whose `kind` is absent or `"message"`; its text is the body's string
  `text`, its first `SEARCH_TEXT_MAX_BYTES`. Only channels every member may
  read (`viewer` or weaker) are searched, never `events`, `ops` or `inbox`.
  Titles and labels are searched from the list. Files are not.
- **Who gets it.** A fragment sends its messages in batches to its people.
  The release chat template delivers messages on `chat` only after the
  person's join sequence, even on rejoin. Other channels send the log
  they still hold. Agents receive no search deliveries.
- **Received chat messages.** Live delivery requires a matching role,
  fragment incarnation and join. Leaving or being removed closes delivery
  at the last post already made. The fragment retries unsent chat snippets
  still in its bounded log under the original join, even after a rejoin.
  A retry never duplicates a hit. Former members can search these snippets.
  These hits carry `retained: true` and appear without a link. They confer
  no channel access and return no list row or title. Delivery skips posts
  made before joining or while away. Earlier removals have no saved range
  to retry.
  Entries indexed before this upgrade remain searchable during membership,
  even if they predate the join. They have no recorded grant and go away
  on removal, as do messages on other channels.
- **Deletion.** A deletion notification or a new incarnation clears the
  fragment's entries. Former members may receive no deletion notification.
  A channel that stops being readable by all members loses its entries
  when the person's list receives the updated channel set.
- **Limits.** `SEARCH_ENTRIES_PER_FRAGMENT_MAX` a fragment and
  `SEARCH_ENTRIES_MAX` in all, oldest first out; an answer has at most
  `SEARCH_FRAGMENTS_MAX` fragments and `SEARCH_MESSAGES_MAX` messages, each
  with a plain-text snippet of at most `SEARCH_SNIPPET_MAX_BYTES`.
- **A query is words.** Each (split at spaces; one with no letter or digit
  dropped) must be in the message as a word or a word's start, ignoring
  case and accents. FTS5's syntax is never read.

A chat's `preview` and unread count use the current membership only.

### Who wrote a record

Each record says who wrote it (`author`, `Author` in docs/wire), stamped
by the platform as it appends the record and never taken from its caller
(FIN-615). `principal` is whom the record was written as; `author` is what
chose its words:

- `person` or `agent`: the poster's own post (an anonymous visitor's is a
  person's).
- `code`: a mutation's effect or a job's step, in a fragment that runs its
  author's own code. It speaks for no one: its `principal` is whoever
  called that code.
- `platform`: the platform's own records (`events`, `ops`, a schedule
  firing), and what a release's code writes while the fragment runs it
  unforked.
- `door`: a relay its owner opened (a connector's release code, a door's
  signed post), or a delivery to the inbox.

A record stored before the stamp has no `author`, and reads as it did. A
reader meets an author it does not know as `other`.

### Questions and answers

A question is answered only by whom it asks (FIN-615,
`fragment_core::permit::may_answer`), in any fragment:

- **A question** is a record whose body names whom it asks: `asks`, an
  identity (a chat's card asks its agent's owner).
- **An answer** is a record whose body names the question's record in the
  same fragment: `"answers": {"channel": "work", "seq": 12}`, exactly
  those two fields. An `answers` naming no `seq` is the app's own field.
- **Who answers.** An answer comes only as a post: the asked identity's
  own, written as itself (`author` `person` or `agent`, acting for no
  one). Anyone else's is 403 and appends nothing: another person, an
  agent acting for whom it asks (an agent never answers its own card), an
  agent answering for someone. App code answers nothing (a mutation's
  effect or a job step that answers is refused), nor does a scheduled
  record (403 at its add) or a door. So is an answer to a record that asks
  no one, is not kept, or is on a channel its poster may not read: one
  refusal for all three. A malformed `answers` is 400. The same post again
  is the record it appended, whatever became of its question.
- **Answered,** a listed question leaves its members' lists (Listed
  records): a wait's Done or Dismiss (Waiting on you), a chat's card.

A reader still attributes an answer by its `principal`, as any record: a
record stored before this rule promises nothing.

### One ask

Where a call needs someone's yes, the platform asks them on one card, in
the chat it was asked in (FIN-615, `fragment_core::permit::Ask`), and the
call is 403, saying whom it asked by what they are to the agent, never
their email: "Asked your owner, on a card in the chat. Ask again once they
answer." Two calls ask:

- **A dangerous action** (`DELETE /api/f/{name}`, `PUT …/cap`) an agent
  asks for someone, unheld, asks the fragment's owner to confirm it: the
  asker, when they own it, else the agent's own owner, when the asker is
  in it too; anyone else's is its owner's alone (`decide`'s rule 8). It is
  asked every time and never remembered. Its Confirm is the owner's own
  request, made by the shell in person after its own dialog ("Delete
  Recipes?"); the agent never holds the right. With no turn of the
  asker's open (its terminal, a schedule) it is 403 "This needs … to
  confirm it in a chat".
- **Someone else's ask that needs what its place doesn't lend** (the swap's
  credit or accounts: Who asked, mandates) asks the agent's owner: **Allow
  once** lends it to the asker's first words there after the answer (each
  of that request's calls) and no other, bound to that record as it is
  posted, so a record retention drops passes it on to none, **Always here** turns it on in
  that place's lend, and **No** writes nothing. An answer's write is made
  once: the same answer again (a retry) writes nothing more.

The card goes to the chat the asker's newest turn runs in (a lend's: one
of theirs that lends it not; a confirm's, only while their turns are open
in that one chat, since it names what it is about, else 409); where whom it asks is not in that chat, to
their own newest chat with the agent, so it never lands where its
answerer can't see it; a lend's card there says it is about another chat
(never naming it) and offers no Always here (400), which is answered where
it is kept. One for the same agent, asker, ask and thing is
open at a time (a second ask is the same card), at most
`limits::ASKS_OPEN_MAX` in a chat (429 past it), each answerable for
`limits::ASK_LIFE_MS`. Its records are the platform's own on `work`
(docs/chat-records.md, `ask`). Its answer is a post `{kind: "ask_answer",
option, answers: {channel: "work", seq}}` alone (400 otherwise:
`permit::ask_answer`), from whom it asks (Questions and answers), once (409
once answered or run out). Never words or a message: an answer starts no
turn, and the asker asks again (the debt ledger, "A card's answer resumes
nothing").

The microphone is asked in the same dialog, the shell's own: a page
framed by the shell asks it (`microphone?`, templates/chat/site/
frame-messages.js), and the shell asks its person once
per fragment ("Let Recipes use your microphone?", saying "an app shared
with you" when it is not theirs; "Use your microphone in chats?" for the
release's chat, one yes for every such chat). **Allow** keeps the yes on
their row (`PUT /api/fragments/{name}/microphone`) and makes the frame
again, naming the fragment's origin in its policy; **Not now** keeps
nothing. A frame names no microphone until then, and a visitor's (no row)
never does. The fragment's ⋯ takes it back: its open pages, in every tab
(every chat's, for a chat's), are made again without it (the list's
change). The consent is the dialog's own Allow, which arms after a moment
and no page can press; against spam, one ask is open at a time across
every frame ("busy"), and a frame told Not now asks nothing more until the
shell loads it again (its Reload, or opened again). A release chat's page
is the platform's and asks only from its own mic button, so its mic
pressed again asks again.

### Listed records

A channel that declares `listed` (Apps) puts what each member is doing on
its members' rows (`GET /api/fragments`'s `listed`), so a page following a
person's list follows every fragment's people without polling one
(cell/src/listed.rs, `fragment_core::listed`). The platform never reads
what a kind means.

- **What is listed.** A record whose body's `kind` is a string the channel
  lists (a post's record kind is always `message`; a published record is
  listed only if its body names the kind too), as `ListedRecord {channel,
  principal, kind, fields?, at, seq?, read?}`: its listed fields that are
  strings, each cut to `LISTED_VALUE_MAX_CHARS`; its `seq`, which an answer
  to it names; and `read`, the role that reads its channel. Only members'
  records: each member's newest a channel about each thing, a record being
  about its body's `ref` (a string; past `LISTED_VALUE_MAX_CHARS`, keyed by
  its SHA-256), else its channel. So a chat's turns,
  with no `ref`, are each its agent's last word there, and a wait about a
  thing stands beside its poster's others. A channel keeps its
  `LISTED_POSTERS_MAX` latest posters, and `LISTED_REFS_MAX` records a
  poster (past it, one that asks no one goes first, then the oldest). A
  question answered (Questions and answers) is listed no more, in its
  answer's own append, while it is its poster's newest about its thing.
- **When rows go.** When a record shows something the last sent did not,
  or the same `LISTED_FRESH_MS` later; at most once in `LISTED_MIN_GAP_MS`
  a fragment. The person's pages are told (`watch`'s `changed`).
- **A row** carries at most `LISTED_POSTERS_MAX`, the newest first: those
  asking its member (`asks`) taken first, so no number of others crowds
  out what waits on them (`fragment_core::listed::for_row`).
- **The fence.** Rows are made as sent, from what is installed then, only
  for channels the row's role may read; a role change, a removal, or a
  deploy changing `read` or `listed` sends them again. An agent's list
  read `for` someone carries of theirs only the records of channels the
  role it acts with there reads (`permit::listed_role`,
  `fragment_core::listed::for_role`), and none without `read`. History is
  never read back.

### Waiting on you

A fragment says it waits on someone with one record any client draws the
same way, never reading what it is about (`fragment_proto::waiting`,
FIN-1306): the shell's and iOS's "Waiting for you", `fragment waiting`,
an agent's list of what its owner has to decide. It is a question carried
as a listed record, not a mechanism of its own.

- **A wait** is a record `{kind: "waiting", asks, title, text?, until?,
  open?, actions?, ref?}` on a channel that lists it (`"listed": {"kinds":
  ["waiting", "waiting.done"], "fields": ["asks", "title", "text",
  "until"]}`): `asks`, whom it waits on, an identity; `title`, one short
  line; `text`, a sentence; `until`, when it stops by the clock alone (ms,
  as digits); `open`, where to look, a path in the fragment's own site
  (`/trip`; anything else is no place, and the page is); `actions`, at most
  `waiting::ACTIONS_MAX` `{label, op}` (a label cut to `LABEL_MAX_CHARS`),
  each the answer's kind and the operation the channel's trigger for that
  kind runs; `ref`, the app's own name for what it asks about, which keys
  it (Listed records): a poster's next record about the same `ref` replaces
  it, and one about another stands beside it. A wait with no `ref` is about
  its channel, so give each wait about a thing its own.
- **Who asks whom.** Whoever may append to the channel (its `post` role,
  or the app's code in an operation) may ask anyone; it reaches only the
  members whose role reads it (the fence above). A poster has
  `LISTED_REFS_MAX` open waits a channel.
- **Its answer** is a post by whom it asks, on its channel: `{kind: <an
  action's op> | "dismissed", answers: {channel, seq}, ref?}`, its `ref`
  carried back, its post id the wait's (`waiting::answer_id`:
  `wait:{channel}:{seq}`), so the same answer from any client is one post
  and another to an answered wait is refused (409). Only they answer it,
  as themselves (Questions and answers): never another member, an agent
  for them, app code or a door. An app acts on an answer through a
  trigger, and checks the `ref` against what it asked whom, since whoever
  answers could send any. A wait asked again, however it reads, is a new
  one: the rows name its own seq.
- **Its ways out.** Answered, it is listed no more (an action, or Dismiss,
  which every client offers); its poster takes it back with their next
  listed record about it (`{kind: "waiting.done", ref}`); its `until`
  passes. The record and its answer stay in the channel.
- **A client** draws a list's wait on its person (`asks` them, `until` to
  come) from the row alone, and reads the record itself
  (`…/channels/{channel}?after={seq − 1}&limit=1`, with the list's `for`)
  only for `open`, `actions` and `ref`; it answers only once that is read,
  so the `ref` goes back. A record its channel no longer keeps offers Open
  alone: no record says whom it asks, so an answer is refused.

### Newest records

A channel that declares `newest` (Apps) keeps each poster's newest record
of those kinds, which one read answers (`…/channels/{channel}/newest`,
`__channel/{channel}/newest`, `fragment.newest`), however long ago it was
posted: the latest state each poster says, with no history read back (a
chat's agents' helpers working, docs/chat-records.md `turn.helpers`). A
record's kind is its body's `kind`, as for `listed`; the platform never
reads what one means, and nothing goes to members' lists.

- **What is kept.** Each record of such a kind, as it is appended, is its
  poster's newest of that kind: one row a poster and kind, at most
  `NEWEST_KEPT_MAX` a channel (past it, the one posted longest ago goes).
  A record the channel's retention dropped is none.
- **The fence.** A deploy that stops keeping a kind drops what was kept of
  it; one that starts keeping a kind starts from its next record.

### A fragment's search

A fragment's own full-text and semantic index: a `SearchIndex` object of
each life's own (cell/src/search_index.rs), which its supervisor alone
calls (cell/src/searchable.rs). Shapes are `fragment_proto::search`'s, and
so are the limits named here.

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/f/{name}/search/upsert` | an editor | `Upsert {source, revision, replaces?, title?, at?, fields?, sections: [{id, text, heading?, context?, at?, location?: {from, to}}], fence?}` → `{source, revision, written, chunks, cleared}` (`cleared`: this write emptied an index of another embeddings space first, so its other sources are to be written again; a refusal that may follow such a clear, 409 `conflict` or 507 `storage_full`, says `cleared` too) |
| `POST /api/f/{name}/search/delete` | an editor | `{source, fence?}` → `{source, deleted}` |
| `GET /api/f/{name}/search/sources?after=&limit=` | an editor | → `{sources: [{source, revision, at?, chunks}], next}`, by source, at most `SOURCES_PAGE_MAX` |
| `GET /api/f/{name}/search/status` | a viewer | → `{exists, sources, chunks, bytes, space, chunks_split, chunks_max, semantic, forgetting}` |
| `POST /api/f/{name}/search` | a viewer | `Query {q, limit?, mode?, fields?, after?, before?}` → `Found {results: [{rank, source, section, revision, title, heading?, context?, at?, location?, snippet, score, signals, lexical?: {rank, bm25}, semantic?: {rank, cosine}}], semantic, indexed, space?, scheme?}` |

- **One index a fragment's life**, which no caller names; whoever reads
  the fragment searches it. Nothing is held until an editor writes: until
  then a search answers `indexed: false` and no results, embedding
  nothing.
- **Its own app** writes and asks it too, with `this.searchIndex.upsert(source)`,
  `delete({source, fence?})` (or a source's name), `query(question)` and
  `status()` from anything async (cell/platform.mjs; the `Search`
  capability, bound to its own fragment). The app acts as the fragment: no
  role is checked, and everything it embeds, its questions included, is
  paid by the fragment's owner. A refusal throws, with the platform's
  `code` and `status`, and `cleared`, `fence` and `retry_after_ms` where
  the answer has them.
- **A source is written whole**, in one transaction: its sections replace
  what it held. The same `(source, revision)` again writes nothing;
  `replaces` is a compare-and-set on its revision (`""`: none yet), else
  409 `conflict` naming `current`.
- **A fence**, a writer's own generation for the source (0 to 2^53 − 1,
  `search_index::FENCE_MAX`): a write or delete sent with one is refused
  (409 `conflict` naming `fence`, the stored one) if it is below the
  highest the index took for that source, and taken otherwise, its fence
  then stored. A delete stores its fence even when the source is absent
  (a tombstone), so a stale write cannot bring it back. So a writer's
  stale work (a batch that lost its claim) never lands over its newer. A
  write or delete with no fence is never refused for one and moves none;
  the platform's own forget sends none; a clear of another space keeps
  the fences, the life's end drops them.
- **Bounds**, refused 400 (413 past `UPSERT_MAX_BYTES`) before anything is
  sent: `SECTIONS_MAX`, `TEXT_MAX_CHARS`, `SECTION_ID_MAX_BYTES`,
  `SOURCE_MAX_BYTES`, `REVISION_MAX_BYTES`; at most 4 `fields`. An index
  holds at most `chunks_max` chunks (507 `storage_full` past it); past
  `chunks_split` a search slows: split the sources across child fragments.
- **Embedding** is the deployment's embeddings slot's (Models), each
  section cut into chunks the slot reads whole, a chunk the index holds
  never embedded again. A write is paid for by the fragment's owner, a
  question by its asker (an agent's owner). An anonymous question, and
  every one on a deployment that embeds nothing (`semantic: "off"`), is
  searched by its words alone. An index holds one `space`'s vectors: a
  write in another (the deployment's model changed) empties it first,
  and its apps write their sources again.
- **Search** is by words (BM25 by field: title, heading, context, text)
  and by meaning (vectors held as `scheme` names, `i8x508+sign`), each
  section ranked by its best chunk and the legs fused by rank: `mode`
  `hybrid` (the default), `lexical` or `semantic`; `fields` filters by
  each field named, `after` and `before` by a section's `at`. A hit's
  `lexical` and `semantic` are its rank and score in each leg; cosines of
  answers naming one `space` and `scheme` compare across fragments.
- **Its waits**: an answer from the index says in `Server-Timing` what
  it waited on, `<part>;dur=<ms>` each, and nothing else: `gate` (the
  payer's ledger), `key` (the model's key), `embed` (the question's
  embedding) and `index`, each part only if it ran.
- **Many fragments at once**: the platform's own route embeds a question
  once and asks each fragment's supervisor at `POST /search/asked`
  (`Forwarded {query, vector?}`), which the router maps no outside path
  to. It is never embedded again, and answers as `POST …/search` (Search
  across fragments, below), and, when its words leg ran, says what its
  index knows of the question's words: `words: WordStats {words, chunks,
  with}` (the question's words as the leg asked them, its chunks, and how
  many hold each), and on each hit the words leg found, `words`: each
  word's BM25 in that hit's chunk, in that order (0: not in it).
- **Deletes follow the files**: a source named by one of the fragment's
  paths is forgotten when a move of main deletes that file, gone from every
  answer at once. A deleted chunk's words leave the index's segments at
  its next fold (an hour after); SQLite's freed pages and Cloudflare's 30
  days of point-in-time recovery may keep its bytes that long. A deleted
  or wiped fragment's index ends with it: released whole, and never
  written again, by a write landing late too.


### Search across fragments

`POST /api/search` (cell/src/across.rs, merged by fragment_core::across):
one question asked of several fragments' indexes as one, as the signer: a
parent brain and its sources, or a person's brains and Session Archive.
`fragment search --in` and `fragment mcp`'s `fragment-search` tool ask it
(cli/GUIDE.md, "Searching fragments").

- **Each fragment decides alone.** Each named (1 to `IN_MAX`, in full,
  once) is asked at once, as the signer, exactly as on its own route:
  its role, its life, what it forgets. So nothing is answered that the
  signer could not have from each, and nothing is held or indexed.
  `fragments` says how each answered, in the order asked: `searched`,
  `no_index`, `denied`, `missing`, or `failed` with its `message`.
- **The question is embedded once**, paid by its asker (an agent's owner),
  and each fragment searches with that vector; `mode: lexical`, a
  deployment that embeds nothing, or a refused embedding: words alone
  (`semantic: "off"`).
- **The merge.** Each fragment is asked for twice the answer's length (at
  least `ASKED_MIN`, at most `RESULTS_MAX`). Cosines of answers naming the
  question's `space` and `scheme` compare, so semantic hits sort together
  by cosine. BM25 compares once its statistics are pooled: the lexical
  hits of the fragments whose answers say their `words` (two or more)
  are scored again with the IDF of their chunks and counts summed, each
  word's score rescaled from its fragment's IDF, and ranked by that as
  one index's, the nearer meaning first among equals. A fragment that
  does not say them (another release's, or statistics that do not hold
  together) interleaves by its own rank. Asked of one fragment, its
  lexical ranks are its own. The two lists fuse by reciprocal rank (k =
  60). A hit's `rank` and `score` are the merged answer's, its `lexical`
  and `semantic` its fragment's, and `fragment` names it; the word
  statistics are not in the answer.
- The body is at most 16 KiB; the question is checked as a fragment's
  search checks it, before anything is embedded or asked.
- Its waits, in `Server-Timing`: `auth`, embedding (`gate`, `key`, `embed`
  when semantic), `fanout`, `frag_p50`, `frag_max`, and `total`.

## Apps

Code comes from git: when `live` moves, the cell reads `fragment.json` and
`app.mjs` (at most `SOURCE_MAX_BYTES`; with `applib/**.mjs|js`, at most
`APPLIB_FILES_MAX` modules and `APP_MODULES_MAX_BYTES` in all). A live
commit with an invalid `fragment.json` keeps the last good code and says
why in `status.code.error`.

A fragment on a blessed template (`fragment_templates::blessed::BLESSED`;
decision 40) names it in `fragment.json` (`template`) and runs the
release's manifest (its own `meta` over the template's), site and code
(held to an app's limits, run in the same facet, as
`blessed:<template>@<release>`), read from the release's files. A deploy of
the platform that changes the template installs again at each such
fragment's next request (`code.installed`). Its repo holds only its face
and data: a live commit declaring operations, channels, triggers or an
agent, or carrying code, keeps the last good code and says to fork it.
None of its own files is a page of its site: a path the release's site
does not ship is never answered from its repo (Serving).

```json
{
  "operations": {
    "add":  { "kind": "mutation", "role": "editor", "description": "Add a todo with this text. Answers its {id}.",
              "input": { "type": "object", "required": ["text"],
              "properties": { "text": { "type": "string", "maxLength": 200 } }, "additionalProperties": false } },
    "list": { "kind": "query", "description": "Every todo, oldest first: {todos: [{id, text, done}]}.",
              "output": { "type": "object", "required": ["todos"],
              "properties": { "todos": { "type": "array", "items": { "type": "object" } } } } }
  },
  "channels": { "activity": { "read": "viewer" } },
  "meta": { "title": "Todo", "description": "…", "image": "https://…" }
}
```

- `kind` is `query`, `mutation` or `job`. `role` defaults to `viewer` for a
  query and `editor` for a mutation or a job. `RESERVED_OP_NAMES`
  (`constructor`, `fetch`, `alarm`) are refused at deploy.
- `input` is a JSON Schema in a bounded subset (`crates/core/src/schema.rs`;
  annotations allowed, any other keyword refused at deploy). A call whose
  input does not fit is 400 naming the JSON pointer (`input /text: is
  required`).
- `output` (a query or a mutation: a job's call answers its run, so one
  is refused at deploy there) says what it answers, a JSON Schema in the
  same subset (MCP's `outputSchema`). Every answer is checked against it
  by the validator inputs are, wherever it is asked (a call, a read, the
  live socket, a job's `job.call`, an inbox's answer), and one it does not
  admit is never passed on. The refusal is `app_failed` naming the JSON
  pointer (`the answer: must be object, not array`): 422 with reason
  `output_mismatch` to a call or a read, a live query's result frame with
  `error: "app_failed"`, `status: 422` and the message (a frame has no
  reason), and a job's step failed for good, never retried. The fragment's
  log keeps an `output.refused` event, which every viewer reads, so a path
  names only what the schema declares: a key it does not name reads
  `<key>`. An answer nested 128 levels deep or more cannot be read to
  check, and is refused the same way. A mutation's change stands: it
  committed before it answered. An operation that declares none answers as
  it always did. Status carries it under `code.operations`, and a
  described operation whose `output` is an object's has it as its tool's
  `outputSchema`.
- `description` (1 to `OP_DESCRIPTION_MAX_CHARS` characters; line breaks
  and tabs, no other control character) says what the operation does and
  answers. Anything else is refused at deploy, naming the operation. A
  described operation is a `fragment mcp` tool.
- `ephemeral: true` (a mutation only; refused at deploy elsewhere): its
  calls leave no ledger row, pending row or `ops` record, so an id runs
  again with any input, and it may not publish, push or write files (422).
  For a latest-value write sent often.
- `channels` declares the app's channels and their `read` role (default
  `viewer`); `events`, `ops` and `inbox` are built in (viewers read them).
  At most `CHANNELS_MAX`. A channel may also say:
  - `"post": <role>` (R18): whoever holds it posts (`POST
    …/channels/{channel}`, `fragment.post`), appended by the platform with
    no app code. No looser than `read` (refused at deploy). It keeps its
    newest records: `POSTED_KEPT` of them, or `POSTED_BYTES_MAX` of their
    bodies, whichever comes first.
  - `"signedIn": true` (with `post`): only people signed in post (401
    `unauthenticated` otherwise).
  - `"from": "person" | "agent"` (with `post`): only members of that kind,
    posting as themselves (403 `forbidden` otherwise, drafts too); an app
    publishes nothing there.
  - `"listed": {"kinds": [...], "fields": [...]}` (Listed records): 1 to
    `LISTED_KINDS_MAX` kinds (`^[A-Za-z0-9._-]{1,64}$`) and at most
    `LISTED_FIELDS_MAX` fields (`^[A-Za-z][A-Za-z0-9_]{0,31}$`, never
    `kind`), each once; else refused at deploy.
  - `"newest": [...]` (Newest records): 1 to `NEWEST_KINDS_MAX` kinds,
    named as `listed`'s are, each once; else refused at deploy.
- `triggers` (at most `TRIGGERS_MAX`) start runs of a mutation or a job an
  editor may call: `{"cron": "0 9 * * *", "run": op}` (five fields, UTC,
  1 = Sunday); `{"channel": "inbox" | <app channel>, "run": op, "from"?:
  "person" | "agent", "kinds"?: [...]}` (each new record, of that kind's
  members only with `from`, and only of those kinds with `kinds`: a body's
  `kind`, 1 to `TRIGGER_KINDS_MAX`, named as `listed`'s are, each once); `{"files": "notes/**", "run": op}` (a move of `main` changing a
  matching path: `*`, `**`, `?`, a trailing `/`); `{"installed": true,
  "run": op}` (once per install of new code: a deploy moving `live`, or a
  blessed template's changed release, at the fragment's next request; its
  input `{ref: "live", commit, code}`); `{"woke": true, "run": op}` (at
  most once per activation of the fragment's object, at the first request
  of it a person or an agent makes: signed, or a page's session, by
  someone the fragment answers at its floor for reading (a member, a
  person whose agent is one, or anyone signed on a public fragment; never
  by the share link alone: `fragment_core::permit::wakes`), so a stranger
  to a members-only or link fragment starts nothing. That is the
  fragment's floor, not each route's check: a route that needs more can
  refuse the request that woke it (a signed nonmember's `status` on a
  public fragment is 403, its wake already started). Never an alarm, the
  platform's own calls, or an anonymous visitor; and only when
  there is something to catch up: `main` moved since the operation's last
  triggered run started, or that run did not succeed, with none queued or
  running; its input `{}`, its run's `via` `woke`).
- `files` (optional, FIN-372): `{"page": true, "home": <path>, "status":
  <query>, "graph": true}`, each optional. `page`: the fragment's page (`/`)
  is the files view (`__files`), with its Open Graph tags. `home`: the
  content file it opens first. `status`: a query it declares, whose
  answer's `line` (text) and `busy` the view shows as a status line, asking
  again while busy. `graph`: with no file named, the view opens on its
  graph (below), over `home`.
  Unknown keys are refused at deploy; a fragment on a blessed template
  declares none (its template's applies).
- `immutable` (optional, FIN-391): at most `IMMUTABLE_MAX` paths under
  `site/`, patterns as file triggers' are, each naming its first folder or
  file (`["assets/**"]`; `**` or `*.js` is refused at deploy). A site file
  they match is served `max-age=31536000, immutable` (`private` unless the
  fragment is public); a page never is, nor a file stored as a blob (1 MiB
  or more, its git file a pointer: Blobs) or the size of one's pointer
  (126 to 200 bytes), whose bytes come by its pointer, not by the tree
  served. Every other file of a site is
  revalidated (`no-cache`, `max-age=60` when public), however hashed its
  name looks: a bundler's output folder, whose names change with their
  bytes, is the one to name. A fragment on a blessed template declares
  none (its release's own built names are kept for good).
- `inbox` (optional): how its inbox knows a delivery, by one of its
  secrets, in one of two ways:
  - `{"header": "x-telegram-bot-api-secret-token", "secret":
    "TELEGRAM_WEBHOOK_SECRET"}`: that header holds the fragment's secret
    of that name, compared in constant time.
  - `{"hmac": {"secret": "SLACK_SIGNING_SECRET", "header":
    "x-slack-signature", "prefix": "v0=", "signed":
    "v0:{x-slack-request-timestamp}:{body}", "fresh":
    "x-slack-request-timestamp", "within_s": 300}}`: `header` holds
    `prefix` (optional, at most `inbox::PREFIX_MAX_BYTES`) and then the
    hex HMAC-SHA256, under the secret, of `signed` (at most
    `inbox::SIGNED_MAX_BYTES`) with `{body}` the delivery's raw bytes and
    `{<fresh>}` that header's value, compared in constant time. With
    `fresh`, only while that header's Unix seconds, in digits alone, are
    at most `within_s` (1 to `inbox::WITHIN_MAX_S`) from now; the two come
    together. `signed` is `<text>{body}`, or with `fresh`
    `<text>{<fresh>}<text>{body}`, its text after the time starting with
    no digit (the text before is optional): what is signed has one
    reading, so no bytes can move between its pieces to make an old,
    captured delivery's time new. A webhook signing its body alone is
    `"signed": "{body}"` (GitHub's, with `"prefix": "sha256="`; Linear's).

  A header it names is lower case, never `x-fragment-*`, `cookie`,
  `host`, `authorization` or `content-type`. The inbox token then admits
  nothing, and nothing is taken before the secret is set. So a delivery
  is forged only by whoever may set that secret (its editors; on a
  connector, its owner alone), never by a reader of the inbox token.
  `answer` (optional) names a query of its own an editor may ask: once a
  delivery is stored and its triggers' runs started, it is asked as they
  are (as the fragment, an editor, with `{channel, record}`), and its
  result is the delivery's answer: `null` answers `{ok, seq, runs}`, and
  `{body}` answers its body, a string as `text/plain` and any other JSON
  as JSON, at most `RESULT_MAX_BYTES` (a webhook's handshake, such as
  echoing Slack's `challenge`); anything else, or a query that fails, is
  the delivery's error, the delivery stored all the same. Any other key,
  here or in `hmac`, is refused at deploy. A fragment on a blessed
  template declares none.

`app.mjs` exports `class App extends DurableObject` with a method per
operation, called `(input, call)`: `call.principal` (an identity, `anon:…`,
or the fragment's own npub for its triggered runs; for an agent's call
`for` someone, them), `call.agent` (that agent, else null), `call.role`.

**Who did it.** An app stores `call.principal` beside what it did and
shows that person when its page draws: by email through `__people`
(page) or `job.people` (job), a member's email to a member, an agent by
its name. It keeps no table of names of its own, so no one picks or
spoofs one, and none drifts. A call carries no profile (no
`call.person`): a mutation is the app's transaction over its own
SQLite and asks the registry nothing.

- A **mutation** is synchronous over the app's own SQLite.
  `call.publish(channel, body, kind = "message")` appends a record (at most
  `RECORD_BODY_MAX_BYTES`) once it commits; an exception rolls back its
  writes and records (422). Its records, file writes and pushes are its
  effects, at most `EFFECTS_MAX`. The ledger keys it by (principal, id) for
  seven days: the same id answers the stored result, with another input
  409. Every applied mutation appends `{op, id}` to `ops`. Its effects are
  checked in the app and again in the cell: a refusal there drops them all,
  answers 422 `app_failed` (its writes stand) and records
  `effects.refused`; a failure applying them answers 502 or 500 and the
  cell retries for about two days (`effects.delayed`,
  `effects.abandoned`).
- A query's or mutation's result is at most `RESULT_MAX_BYTES` of JSON (422
  in the app, 413 in the cell).
- An optional `fetch(request)` answers every path that is not a site file,
  with `x-fragment-principal` and `x-fragment-role` set; its redirects
  reach the browser as they are.
- The app's database holds at most `APP_DB_MAX_BYTES`: a mutation past it
  rolls back, 507 `storage_full`. A write from elsewhere (a query, `fetch`)
  is not stopped: the check is a courtesy in the app's code (debt ledger).
- Before the author's constructor runs, the platform takes away the app's
  alarm, async transactions, KV writes and facets (`cell/platform.mjs`): a
  call to one throws. The runtime refuses `eval`, `new Function` and
  `Atomics.wait`, and holds the app to its CPU and memory limits (422). At
  the facet's concurrency limit a call is 503 `node_full`.
- Each fragment's app runs in its own loaded worker: its env holds only its
  own capabilities, and no module state is shared with another fragment.

### Files

The app's files are the fragment's files in git. Reads come from `main`
at its pin; writes land on `main` as commits the cell makes.

- `this.files.read(path)` (text), `readBytes(path)`, `list(prefix)`
  (`[{path, size, blob?}]`), `stat(path)` (`{path, size, sha, commit}`)
  from anything async. A file over `FILE_READ_MAX_BYTES` (a blob) is 413;
  the site serves it. An absent file is `null`. (`this.searchIndex`, the
  fragment's own search index, beside it: A fragment's search.)
- In a mutation, `call.files.write(path, content)` and `remove(path)`
  (a string, `Uint8Array` or `ArrayBuffer`; at most `FILE_WRITES_MAX` files
  and `FILE_WRITE_MAX_BYTES`, each an effect; a path of at most
  `PATH_MAX_BYTES`; never a blob pointer's text), one commit once it
  commits. Last writer wins.
- In a job, `job.files.read / list / stat / write / remove` are steps;
  `write(path, content, {expect})` and `remove(path, {expect})` compare and
  swap on the blob `sha` (`null`: must not exist), failing with `conflict`.
  `write(path, {sha256}, {expect})` writes one of the fragment's blobs, of
  any size, its bytes never the app's: a file a page uploaded.
- A move of `main` by the cell's own commit carries its writer's depth.

### Blobs

A file of 1 MiB or more is a git-lfs v1 pointer in git, its bytes a blob in
the fleet's store under the fragment and the hash. The CLI uploads a large
file's bytes before it commits the pointer and downloads them as it pulls,
where status answers `blobMinBytes`. The site and `GET file` serve a
pointer's bytes, with ranges. A blob no pointer at `main` or `live`, and no
record's `attachments` (`[{"sha256": …}]`), has named for
7 days is deleted, uploads never committed included. A test fleet keeps
the same 7 days; its `age-blobs` lever ages a fragment's blobs past them.

A page reads a blob at `__blob/<sha256>` and an editor's page uploads one
there (`fragment.blob(file)`). It is served as the type its upload
declared when that is passive media (`blob::served_type`: JPEG, PNG, WebP,
GIF, MP4 and WebM video, MP3, WAV, WebM, Ogg and MP4 audio, PDF), else
`application/octet-stream`, so a blob never runs as a page or script.

### Cards (docs/cloudflare-v1.md, decision 31)

Every move of `live` wants a **preview card**: a 1280×800 JPEG shot of the
fragment's page, which the shell's Apps page shows (`fragment_core::card`,
cell/src/card.rs). So does the first move of `main` after live's shot (its
files changed under the card, as a brain's pages arriving), once a live:
later moves shoot nothing until the next deploy.

- **Off the deploy's path.** The fragment's alarm takes the shot with the
  `BROWSER` binding, one at a time, the newest live winning; a failed try
  is retried with backoff, at most `card::ATTEMPTS_MAX`, then given up
  (`card.failed`) and the card before stays.
- **As a visitor sees it.** The renderer holds no one's session: a
  `public` fragment as anyone sees it, a `link` one as its share link's
  holder; a `members` fragment, a chat and an agent fragment are not shot
  (`card.skipped`). The card goes only to members.
- **What the page reported** as the shot loaded it, `status.page` `{live,
  at, errors: [{kind: exception | console | network | security, text,
  source}], dropped}`: its first 10 errors, the share link's token replaced
  by `[share link]`; `page.errors` when it has any.
- **An editor's asks** (Control API): `POST card` wants a shot of the live
  now, replacing the card, an upload too (`joined` when one was wanted
  already); `PUT card` makes their own image the card until a shot is asked
  for again or another is uploaded (later deploys are still shot, for the
  report).
- **Metered** to the owner, each try's browser time (docs/ledger.md). An
  owner whose ledger refuses new things gets no shot (`card.skipped`).
- **Events:** `card.made` `{live, blob, attempt}`, `card.uploaded` `{blob,
  size}`, `card.skipped` `{live, why: not_an_app | members_only |
  owner_pays}`, `card.failed` `{failures}`, `page.errors`.

A page's Open Graph image stays `__preview.svg`: the card is its members'.

### Comments (FIN-205)

A fragment's **comments** are its members' notes on its pages: each first
comment points at an element of a page, its replies hang on it, and an
agent told to act on them reads what each points at (`fragment comment
list`). One store for every app and brain (`fragment_core::comment`,
cell/src/comments.rs), kept in its `comments` table; a chat, an agent and
other kinds take none (400).

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/f/{name}/comments` | its members | → `CommentList {comments, authors}`: every comment, oldest first; `authors` names them (a person's email to a member, an agent's title) |
| `POST /api/f/{name}/comments` | its members, signed in | `AddComment {text, target?, replyTo?}` → the `Comment` |
| `PUT /api/f/{name}/comments/{id}` | editors | `SetComment {resolved}` on a thread's first comment → the `Comment` |
| `DELETE /api/f/{name}/comments/{id}` | its author, or an editor | → `{removed}`; a first comment's replies go with it |

- **Who.** Its members alone, signed in: a share link's holder and a
  public app's other visitors see none (403). Each use asks
  `permit::decide` for its action (`comment::READ`, `WRITE`, `RESOLVE`,
  `delete`), and `permit::owner_is` says whose a comment is. Writing one
  is an act of one's own (`Act(Viewer)`): an agent's owner does not
  comment through their agent's membership.
- **A comment** is `text` (at most `COMMENT_TEXT_MAX_CHARS`) and either a
  `target` (a first comment) or `replyTo`, a thread's first comment (a
  reply to a reply is 400). A fragment keeps at most `COMMENTS_MAX`.
- **Its target** is what the page's picker said of the element clicked:
  `{path, selector, tag, text, html, width, height, viewport, atX?, atY?}`
  (`atX`, `atY`: where in the element it was clicked, in thousandths of
  its size, where its pin is drawn; an area dragged out adds `atW`, `atH`,
  its size within the deepest element holding it, from that point), each held
  to `COMMENT_*_MAX_CHARS`. An agent names its element by selector alone
  (`fragment comment add --on`): its tag and sizes none, its pin on the
  element's top left. The page's own code could alter it: a hint for
  whoever acts, never a grant. The shell shows the note and a pin, and
  names the element in words; the rest is for agents. `live` is the live
  deploy its page showed, so a later deploy says the page changed.
- **The picker.** Each HTML page of an app (its live's and a blessed
  template's), every reader's, carries one tag after all of its own
  (`site::inject_comments`): `__comments.js` from its own origin
  (cell/comments.mjs), asleep until the shell wakes it over the frame
  messages (`comments`, `comment-pick`, …: frame-messages.js). Its page's
  entity tag names it (`site::COMMENTS_TAG`).
- **Writes** are refused while the owner's fragments are read-only.
- **Events:** `comment.added` `{comment, replyTo, by}`, `comment.resolved`,
  `comment.reopened`, `comment.removed` `{comment, by}`.

### Icons (issue #587)

A fragment's **icon** is one 256×256 PNG of one object on a transparent
background, which the shell's dock shows and its pages take as their
favicon (`fragment_core::icon`, cell/src/icon.rs). An agent fragment has
none (its picture is its `avatar.png`): a making or `PUT` on one is 400.

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/f/{name}/icon/make` | editors | `{hint?}` (at most `icon::HINT_MAX_CHARS`) → `{subject, candidates: [{png, score}], flaws}` |
| `PUT /api/f/{name}/icon` | editors | the image's bytes → `{icon, sha256, size}` |
| `GET /api/f/{name}/icon` | viewers | the PNG (`ETag` its SHA-256), or 404 |
| `DELETE /api/f/{name}/icon` | editors | → `{icon}`: the icon it shows now, or `null` |

- **A making** names one object for the fragment's title, description and
  the hint (the object a hint names, without its writing or negations, as
  `subject`), draws `icon::CANDIDATES` of it, cuts each out and checks it,
  within a minute. `candidates` are those kept, best first, each `png` the
  icon's bytes as base64, `score` how surely it shows one object of its
  subject; `flaws` counts the refused by flaw: `empty`, `cut_off`, `tile`,
  `pieces`, `ragged`, `writing`, `framed`, `no_object`, `off_subject`,
  `failed`. Nothing is kept: its asker keeps one with `PUT`. At most
  `icon::MAKINGS_PER_HOUR` an hour a fragment (429).
- **An upload** is a PNG, JPEG, WebP or GIF of at most `BODY_MAX_BYTES`
  (413). A 256×256 PNG within `PICTURE_MAX_BYTES` is kept as it is; any
  other is fitted inside 256×256, and 413 if still too big.
- **Metered** to the owner (docs/ledger.md), asked first as a job's AI step
  is: a guest's fragment makes none, one at its cap none for anyone but its
  owner and their agents (402). `PUT` and `DELETE` past the overdraft 402.
- **Kept** as one of its blobs, named in its meta. Its members' rows show it
  as `picture`, `/api/f/<name>/icon?v=<12 hex of its SHA-256>`, cacheable a
  day; a stale version is 404 `no-store`.
- **A template's.** One with no icon of its own, on a blessed template
  that carries `icon.png` (the brain's), shows that one, read from the
  release at the same addresses (`v` its SHA-256's). `DELETE` removes only
  its own.
- **Its pages' favicon.** A `GET` or `HEAD` of `favicon.ico` on its origin,
  where live has no such file and the app answers 404 there, is answered
  the icon, `no-cache`, its SHA-256 the `ETag`.
- **On a phone's home screen** it is drawn whole, on a plain tile (Add to
  phone).
- **Events:** `icon.made` `{subject, offered, flaws}`, `icon.set` `{sha256,
  fitted}`, `icon.removed`.

### Add to phone (FIN-870)

A phone's home screen opens a fragment by an icon of its own, added from a
page of the fragment's own origin (`fragment_core::phone`, cell/add.mjs):
a phone adds the page it is on. `GET` or `HEAD`, for whoever may open the
fragment's pages; nothing is kept, and an app's pages are never touched.

| path | answer |
| --- | --- |
| `__add` | the page, titled by its title, with the steps of the phone that opened it, and iOS's icon in it (a `data:` URL: iOS shows a letter for a members-only file); `no-store` |
| `__app.webmanifest` | its manifest (`application/manifest+json`, `private, no-cache`): its title, full screen at `/`, and its icons, each address versioned by the icon's SHA-256. `__add` asks for it with the session (`crossorigin="use-credentials"`) |
| `__app-icon-<px>.png` | its icon, opaque, 180, 192 or 512 px a side: its own (Icons) on a tile, else the shell's glyph in its colour; `no-cache` (`private` unless the fragment is public), its `ETag` naming the icon, its size and the release: each use asks again, so a sign-out or a change of who may see it holds. An older icon's address answers the icon now. Another size is no path of the platform's |
| `__add.js`, `__add.css` | the page's script and style, the platform's own |

In the shell, on a phone alone, an app window's menu opens `__add` by
`/auth/fragment` (Add to phone), and Settings has a row for Finite itself
(cell/shell/phone.js).

### Deliveries: web push

A page subscribes with `await fragment.push.register(who)` (from a click:
it registers `./__sw.js`, reads the VAPID key at `./__push-key`, and stores
the subscription at `./__push-sub` tagged `who`);
`fragment.push.unregister()` drops it (`./__push-unsub`). A chat framed by
the shell stores a subscription the shell made, at the same routes (The
shell). Anyone who may see the fragment may subscribe (at most
`PUSH_SUBS_MAX`); a `who` that is an npub is that identity's own (403 from
anyone else). `call.push(who, payload)` in a mutation (sent once it
commits) and `job.push(who, payload)` in a job (a step answering
`{queued}`) push `{title, body, tag, url, icon?}` (at most 3800 bytes) to
the subscriptions tagged `who` (at most `PUSH_WHO_MAX_CHARS`), or `*`; a
relative `url` is the fragment's own, and `icon` an `http(s)` picture.
A subscription ends with its subscriber's standing: removing a member
(or a member leaving) drops the subscriptions they stored, and their
agents', and making the fragment members only drops every subscription
stored by someone who is not a member then.

Every delivery (a record to a subscription, a push, a computer's wake) is
written to the fragment's outbox with what caused it, then sent; one not
taken is tried again (`delivery.deferred`), and given up as
`delivery.failed`. Delivery is at least once: a record subscriber dedupes
by channel and `seq`. A push service's 404 or 410 drops the subscription
(`push.gone`).

### AI

A job's AI steps bill the fragment's owner, capped when the run's
principal is neither the owner nor an agent of theirs (Ledger). Text goes
through the model route by route (Models), images to a Workers AI image
model, decisions to the Clef family (Decisions). No app holds a key.

Each paid step asks the gate before its call (docs/ledger.md, "The gate";
decision 62); nothing is held. The step keeps what its call bought, and its
charge, by `<fragment>@<incarnation>/run/<run>/step/<index>`, so a step
tried again after its call answered reuses it and never calls or pays
again, and a replayed run pays only for the rest. A step that fails for
good is charged nothing. A step the owner's ledger refuses fails with its
reason (402 `budget_used_up`). A run answers `costMicros`.

- `job.ai.text({model?, prompt | messages, max_tokens?, reasoning_effort?,
  tools?, tool_choice?, draft?})` → `{text, message, finish_reason, model,
  tier, usage, timing}`: `model` one of the deployment's routes by its
  name (its default unnamed; any other refused, naming them), `tier` the
  route it ran; `max_tokens` at most 16384; `reasoning_effort` `low`
  (the default, and what anything unknown becomes), `high` or `max`.
- `job.ai.decide({model?, input, questions, media?})` → `{model, answers,
  usage}` (Decisions). An answer that does not answer what was asked is
  kept as a rejection (`ai.decide-refused`), charged, and thrown; a retry
  reuses it. No fallback.
- `job.ai.image({prompt, path, steps?})` → `{path, size, sha256, commit,
  mediaType, width, height}`: a JPEG written to `main` at `path` (ending
  `.jpg` or `.jpeg`), a blob from 1 MiB. `prompt` 1 to 2048 characters,
  `steps` 1 to 8 (default 4); any other key refused. An answer that is no
  JPEG is refused and charged nothing (`ai.image-refused`).
- `job.ai.image({prompt, path, images?, aspect_ratio?})`, naming either
  or both (and so no `steps`): the same, drawn by the model that takes
  pictures in (`fragment_core::picture`, FLUX.2 [klein]). `images` is 1 to
  4 of a file's path at `main` or one of the fragment's blobs
  (`{sha256}`), each at most 16 MiB, made small enough for the model
  first (Cloudflare Images, a second row on the ledger). `aspect_ratio` is
  a video's; unnamed, the first picture's own shape. About a megapixel.
- `job.ai.video({prompt, path, duration?, resolution?, aspect_ratio?})`
  → `{path, size, sha256, commit, mediaType, lengthMs}`: an MP4 written to `main`
  at `path` (ending `.mp4`), a blob from 1 MiB, made by HappyHorse 1.0
  (`alibaba/hh1-t2v`, Cloudflare's model catalog, zero data retention)
  through the deployment's AI Gateway. `prompt` 1 to 2500 characters,
  `duration` 3 to 15 seconds (default 5), `resolution` `720p` (the
  default) or `1080p`, `aspect_ratio` `16:9` (the default), `9:16`,
  `1:1`, `4:3` or `3:4`; any other key refused. Charged its seconds at
  its resolution's price as soon as the model answers with its video
  (a step tried again reads that video, and is never made or charged
  again); an answer with no completed video is refused and charged
  nothing (`ai.video-refused`). Asked at most once an attempt: a try
  that never heard its answer fails, charged nothing, saying to replay
  (`ai.video-lost`).

A text model's 429 or 5xx is answered by the fallback model (Models), sent
the same request; when that fails too, the step is retried. Other refusals
fail the step with the model's message.

#### Text steps: tools, drafts, timing

A text step is one OpenAI-shaped chat completion, streamed and read to its
`[DONE]`, so a job can run a small tool loop: call the model, run its own
code for each tool call, call again (an example: cli/GUIDE.md).

- **Messages** are OpenAI's: `system`, `user`, `assistant` (with
  `tool_calls`, as a step's `message` answers them) and `tool` (`{role:
  "tool", tool_call_id, content}`).
- **Tools** are OpenAI's functions, `{type: "function", function: {name,
  description?, parameters?, strict?}}`: at most `models::TOOLS_MAX`, in
  `models::TOOLS_MAX_BYTES` of JSON, each named 1 to 64 letters, digits, `_` or
  `-`, once; `parameters` an object's JSON Schema; any other key refused.
  `tool_choice` is `none`, `auto`, `required` or `{type: "function",
  function: {name}}`; refused with no tools. The fallback gets the same.
- **Size.** A step's arguments are at most `models::AI_TEXT_MAX_BYTES` of JSON
  (`job.ai.text` throws past it).
- **Steps.** Each call is a step: a run takes at most `JOB_STEPS_MAX`,
  tools' own steps among them. Bound the loop in the job.
- **The answer.** `text` (`""` when it only called tools); `message`
  `{role: "assistant", content, tool_calls?}` (each `{id, type: "function",
  function: {name, arguments}}`, `arguments` the model's JSON text, which may
  not parse), never its reasoning; `finish_reason` (`stop`, `length`,
  `tool_calls`); `model` the model that answered; `usage` as reported.
- **Timing.** `{first_ms, ms, model, calls, tries}`: to the first data
  line, to `[DONE]`, the model that answered, calls this try made (2 when
  it fell back), and the step's Workflow try (`null` when unknown). A
  step tried again answers the kept one.
- **Drafts.** With `draft: {channel, turn}` the text so far streams into
  that channel's drafts from the run's principal (a channel the app
  declares, no `post` role needed, never a built-in one; `turn` as a
  draft's): `{text: "", thinking: 0}` as it begins, `thinking` (ms) at most
  once a second until words come, then the text so far at most 4 times a
  second (none past 64 KiB), and whole at its end; `text: null` if it
  fails. The job then publishes the record with the same `turn`, which
  replaces the draft on a page.
- **Prices.** Tools are tokens like any other (docs/ledger.md).

### Decisions

A decision answers typed questions about text, JSON, images, audio or
video with probabilities, never prose: a job asks it as
`job.ai.decide`, an agent at `POST /api/models/v1/decide` (Models), one
contract (`fragment_core::decide`), on Workers AI's Clef family. The
platform maps it to Clef's own wire, which apps never see.

**The request**, `{model?, input, questions, media?}`; any other key is
refused, and everything is checked before anything is sent:

- `model`: `clef-flash` (the default; `@cf/cloudflare/clef-flash`, text and
  images), `clef` (`@cf/cloudflare/clef`, text and images) or `clef-omni`
  (`@cf/cloudflare/clef-omni`, also audio and video).
- `input`: nonempty text, an object or an array.
- `questions`: 1 to 64 ids (1 to 100 of ASCII letters, digits, `_`, `.`,
  `-`), each one of:
  - `{type: "choice", instructions, options}`, `options` mapping 2 to 255
    ids (at most 100 bytes) to descriptions → `{type: "choice", choice,
    probabilities, confidence}`;
  - `{type: "predicate", instructions}` → `{type: "predicate",
    probability}`;
  - `{type: "score", instructions, levels}`, 2 to 10 levels lowest first →
    `{type: "score", score, levels, probabilities, confidence}`, `score` the
    probability-weighted zero-based level, `probabilities` keyed `"0"`,
    `"1"`, ….

  Instructions and descriptions are nonempty. Input and questions encode
  to at most 16 KiB on `clef-flash`, 48 KiB on the others.
- `media`: at most 4 items, at most 2 videos, each a blob of the asking
  fragment `{sha256, type}` (a job's only; extra `size` and `name` ignored)
  or inline `{data}`, a base64 `data:` URL (a job's at most 256 KiB in all).
  Types: `image/png`, `image/jpeg`, `image/webp`; `audio/wav` (`audio/x-wav`,
  `audio/wave`), `audio/mpeg` (`audio/mp3`); `video/mp4`, `video/webm`
  (`clef-omni` only). At most 4 MiB an image, 8 MiB an audio or video, 8
  MiB in all, decoded. No remote URL.

**The answer**, `{model, answers, usage: {input_tokens, output_tokens}}`,
`model` the catalog id. Each answer is checked against its question before
it leaves: probabilities in [0, 1] summing to 1 (within 0.001), a choice
of highest probability, a score matching its distribution (within 0.01).
It is charged after the answer at its input tokens (docs/ledger.md).

### Models (docs/cloudflare-v1.md, decisions 23 and 61)

One OpenAI-shaped chat completion on a route's model, metered on its
payer's ledger (cell/src/models.rs, `fragment_core::models`). The route's
names: the deployment's routes (its config's `models.routes`, each by
its name, one its default; `cheap` and `medium` on Finite's); `vision`,
for a runtime's calls about an image; and `fallback`, a runtime's own
switch when its model stalls. `vision` and `fallback` are the caller's
route's (the default's when it says none), metered as any call, and no
route a job's step may name. Where each runs is the deployment's config
(`FRAGMENT_MODELS`; decision 61): a Workers AI model through the
deployment's AI Gateway, or a
model on an OpenAI-compatible API with the deployment's key and its slot's
own `body`, the call's other fields than a chat completion's dropped
(`models::CLIENT_KEYS`).

**Fallback.** A call whose model fails before answering (not reached,
429, 5xx; on an OpenAI-compatible API also 401, 402, 403, 404, none of
them the caller's) is made once more on its slot's fallback, and
its answer is the call's, charged once (a 401 or 402 is logged,
`model.platform-key`). An answer that began is final; a 400 or other 4xx is
the call's. `vision` falls back only to a model whose slot says it reads
images; transcriptions never. A slot may name its own `"fallback"`, its
Deep (`"deep"`), `"reasoning"` and `"max_tokens"` (docs/computers.md,
"Fast and Deep"); a caller may say its route in `x-fragment-tier` (one of
the deployment's routes by its name; any other 400, naming them).

**A model by its id.** A call may name a slot's model by its own id instead
(`Models::named`): the caller's route's slot that runs it, else its Deep,
else the first route's slot that does, else the first slot by name, as if
it named that slot. An id no slot runs is 400, the message listing those
a call may name. One id is one model: a deployment whose two slots name
one id at two places is refused. A job's step names a route, never an id.

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/models/v1/models` | an agent | → OpenAI's list, `{object: "list", data: [{id, object: "model", created: 0, owned_by: "fragment"}]}`: the ids its calls may name |
| `POST /api/models/v1/chat/completions[?fragment=<name>]` | an agent (`for` its asker) | an OpenAI chat completion, `model` a name or an id → the model's answer in OpenAI's shape: JSON, or with `stream: true` server-sent events, usage once on a last chunk with no choices |
| `POST /api/models/v1/audio/transcriptions` | an agent | `multipart/form-data`: `file` (the audio, as recorded), `model` `whisper` (the route's name, whatever model the slot runs), optional `language` (ISO-639-1), `prompt`, `response_format` (`json`, the default, or `text`) → `{"text": …}`, or the text; 404 on a deployment that names no transcription slot |
| `POST /api/models/v1/decide[?fragment=<name>]` | an agent (`for` its asker) | a decision, media inline (Decisions) → `{model, answers, usage}`. A blob 400 (the route reads no fragment's store). An answer that does not answer what was asked is charged and 502 `upstream_failed`. A computer's guest asks it as `POST /v1/decide` on its intercept |
| `POST /api/models/v1/embeddings[?fragment=<name>]` | an agent (`for` its asker) | OpenAI's `{input, model?, dimensions?, encoding_format?}` → `{object: "list", data: [{object, index, embedding}], model, usage, space: {model, dimensions, version}}` (Embeddings). `POST /v1/embeddings` on a computer's intercept |

The model is sent the body bounded: its route's model, images as they came,
`max_tokens` at most 16384 (or its slot's), `reasoning_effort` clamped,
usage asked for when it streams, none of the client's headers. Its payer is
the agent's owner (decision 36). `fragment`, one the agent is a member of
(403 otherwise), is where the turn is: when its owner pays, the call counts
in its month and under its cap; when another person owns it, that owner's
ledger must still be open (decision 26). Both are asked through the gate.
A refusal of the payer's ledger is 402 `budget_used_up`, 403 for a guest.

Each call is charged after its answer at its last cumulative usage, one
meter row under its own `aig:<hex>` reference, a streamed call at its
`[DONE]` (docs/ledger.md). A call the model refuses, or never reached, is
charged nothing and passed through; one whose usage never came is charged
nothing, said aloud (`ledger.unknown-usage`). Nothing of a request or its
answer is kept. Each charge logs `{"event": "model.settled", ref, logId,
tier, model, usage, first_ms, ms, calls}`.

**Embeddings** (`fragment_core::embed`) run on the deployment's
`models.embeddings` slot, no chat slot (no route names it, nothing falls
back to it); unnamed, `embed::MODEL_DEFAULT` on Workers AI. Every answer
names its `space`, and every vector has the slot's `dimensions` and unit
length;
a change of the slot's model, dimensions or version is a new space, never
compared with the old. A slot may name a `document_prefix` and a
`query_prefix` (each at most `embed::PREFIX_TOKENS_MAX` tokens): the task
instructions a fragment's search puts before each chunk and each question
it embeds (nomic-embed-text's `search_document: ` and `search_query: `),
which its index's `space` names, so a change of either is a new space
there too. `inputs_max` (1 to `embed::INPUTS_MAX`, that unnamed) is the
inputs its model takes in one call (Tinfoil's 32): a search embeds in
batches of it, and this route refuses a call of more, 400. A search write
the model rate-limits is 429 `rate_limited` with `retry_after_ms` (and
`Retry-After`, in seconds): the model's own wait, else 60 s, held between
1 s and 10 minutes; its writer waits that long, then writes again. A
question it rate-limits is answered by its words alone. This route
embeds an agent's input as given. A deployment with a
private route embeds only on a slot marked `private` (else 403). Refused 400 before anything is sent:
`input` not a string or 1 to `embed::INPUTS_MAX` strings, an empty one, or
one that may pass the slot's window (`embed::tokens_max`; nothing is cut);
`model` other than `embeddings` or the slot's; `dimensions` other than the
slot's; `encoding_format` other than `float` or `base64`. A body past
`embed::BODY_MAX_BYTES` is 413. An answer of another length or count is
502, and charged. It is paid as a chat call, at its input tokens (the
model's count, else estimated).

**Transcription** (decision 9) runs on the deployment's
`models.transcription` slot (`fragment_core::transcribe`), no chat slot:
a Workers AI model, sent Whisper's catalog input (the audio as base64, its
voice-activity filter on), or a model on an OpenAI-compatible API, sent
OpenAI's form at `<base_url>/audio/transcriptions` with the slot's key.
Each names its price (docs/ledger.md): Workers AI's a minute of audio, an
OpenAI-compatible API's a minute, a request, or both. One priced by the
minute is asked for `verbose_json`, whose length it is charged by (a model
that answers none, OpenAI's token-billed gpt-4o transcription models,
refuses each call; its refusal is passed on); one that is not, for
`json`. A deployment that names none transcribes nothing (404). A slot may
be private (`"private": true`; never Workers AI or OpenRouter): a
deployment with a private route transcribes only on a private slot, else
refuses each memo (403), never sending it to one that is not. An answer
with no letter or digit (Whisper's " ." over noise) is no words,
`{"text": ""}`, as Workers AI's voice-activity filter hears it. Whisper on
an OpenAI-compatible server (Tinfoil's) has no such filter, so over
silence it may still answer words ("Thank you."; FIN-910). A call to
an OpenAI-compatible API, chat, embeddings or transcription, follows no
redirect: a 3xx is that API's answer, passed on.
`language` and `prompt` pass on, OpenAI's other fields do not. A form that
is none, another model or format is 400; audio past
`transcribe::BODY_MAX_BYTES` 413. Its payer is the agent's owner, under no
fragment's cap, charged by the audio's length its model reports. A first
try answering 429, 408 or 5xx, or nothing within 15 s, is made once more; a
429 passed on carries `retry-after: 5`. Every answer carries
`x-fragment-answer-shape` (the model's own answer's top-level keys and
small `usage`, never its words). An answer in another shape, with no
text, is 502, charged nothing, whatever its slot's price.

### Ledger (docs/ledger.md)

Every person has a usage ledger, one `Ledger` object named by their
identity (`fragment_core::ledger`): plans, credit, caps and meters in
integer micro-dollars over UTC months. Plans (decision 25): `guest`,
`seat`, `seat_always_on`; a new person's is `FRAGMENT_DEFAULT_PLAN`. What
the wire shows of its rules:

- **At zero** (decision 27) agents stop: no turns, no AI steps, the
  refusal saying why. Fragments keep serving and taking writes.
- **Past the overdraft** their fragments are read-only until a top-up:
  mutations, jobs, posts, file writes, deploys, storage tokens, blob
  uploads, inbox deliveries and replays are 402 `budget_used_up`; reads
  serve; triggers record `blocked` runs; no new fragment is made.
- **Guests** make no fragments (403); they edit those shared with them,
  whose owners pay.
- **Caps** (decision 26): past a fragment's monthly cap, AI steps and agent
  turns there stop for everyone but its owner and their agents acting for
  them. Caps never stop writes.
- **An org's ledger** (decisions 66 to 68), `org:<id>`, holds the org's
  own credit, operators' grants (orgs pay out of band). It has no plan,
  seat, included credit or overdraft (its fragments are read-only at
  zero), pays for no agent or computer, and has a monthly budget an
  operator sets (zero until set), past which its fragments' AI steps stop.
  Every AI step in its fragments meets the fragment's cap, whoever starts
  it.
- A fragment asks its owner's standing through the gate, so a change
  reaches it within a minute; a ledger that does not answer refuses
  nothing.

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/ledger` | a person (an agent: its owner's) | → `LedgerStatus {plan, seat, month, balanceMicros, includedMicros, includedGrantedMicros, purchasedMicros, reservedMicros, availableMicros, overdraftMicros, standing: {standing: ok \| agents_stopped \| read_only, why?: guest \| seat_canceled \| no_credit \| overdrawn}, priceBook, fragments: [{fragment, spentMicros, capMicros}]}`: `balanceMicros` negative while they owe; `reservedMicros` always 0 (decision 62); `availableMicros` what may be charged before read-only; `priceBook` the version the answering release charges with |
| `GET /api/ledger/uses` | a person (an agent: its owner's) | → `LedgerUses {month, uses: [{provider, agent, calls, micros}]}`: this UTC month's calls by their agents through a computer's swap that a provider answered (under 500), and their charge (an operator key's, as the swap priced it; others 0), by provider then agent. Thirteen months kept (docs/ledger.md, Usage) |
| `GET /api/ledger/uses/{YYYY-MM}` | a person (an agent: its owner's) | → the same for that month; not a month 400 |
| `PUT /api/f/{name}/cap` | the fragment's owner (never an agent) | `{id, micros \| null}` → `{fragment, capMicros, default}`; `null` is the default |
| `POST /api/ledger/quote` | a person (an agent: its owner's) | `QuoteAsk {items}` → `Quote {items: [{pricedAs?, eachMicros?, calls, chargeMicros?, unknown?: no_price \| no_units \| invalid \| too_large}], totalMicros, leftMicros, ledger: LedgerStatus}`: what a planned job would be charged (docs/ledger.md, A quote), each item priced as its payer's ledger charges a row, with the answering release's book, in the order asked. An item is `{key, units?, calls?}` (a vendor's unit, `elevenlabs:character`, `xai:tick`, `perplexity:call`, by the book's name; `units` each call's, required of a unit its vendor's answer counts), `{model, input?, cachedInput?, cacheWrite?, output?, calls?}` (a name the model route takes, or the book's id) or `{usage, calls?}` (a ledger row's `Usage`); `calls` 1 to `QUOTE_CALLS_MAX` (1,000,000), absent one; at most `QUOTE_ITEMS_MAX` (64) items, else 400. A name the book does not price is `unknown`, never guessed, and adds nothing to `totalMicros`; `leftMicros` is the balance, at least 0. No items reads the ledger alone. It reads and keeps nothing |
| `POST /api/ledger/{person}/grant` | operators | `GrantCredit {id, micros, by, why}` → `{}`: purchased credit; `by` the signing operator |
| `POST /api/ledger/{person}/plan` | the same | `SetPlan {id, plan}` → `{}`: an override; a seat holder's next push wins (debt ledger) |
| `POST /api/ledger/{person}/overdraft` | the same | `SetOverdraft {id, micros}` → `{}` |
| `POST /api/ledger/org:{org}/budget` | the same | `OrgBudget {id, micros}` → `{}`: the org's monthly budget, at most `ledger::org::BUDGET_MAX`; a person's ledger 403 |
| `GET /api/orgs/{org}/ledger` | the org's billing admins, in person | → `OrgLedgerStatus {org, month, balanceMicros, budgetMicros, spentMicros, standing, priceBook, fragments}`; anyone else 403 |
| `GET /api/admin/orgs/{org}/ledger` | operators | → `OrgLedgerStatus` |

`{person}` is an email, an npub, or `me`; for a grant or a budget,
`org:<org id>` too (an org that is there, else 404; its ledger refuses a
plan or an overdraft, 403). Commands are idempotent by `id` (per command
kind): the same id again changes nothing, with another body 409
`conflicting_body`; a body breaking a rule is 400 and remembered by
nothing. Any other command is 404: a seat is the registry's alone
(`/api/admin/seats`). Each is logged (Operators: the admin); an org's is
in its governance log too (Org content), written, its body checked,
before its ledger takes it, so one cut short is finished by sending it
again.

### Seats and orgs (docs/billing.md)

A seat is what lets a person create (decisions 49 and 51):
`seat_always_on`, the one seat sold and every buying body's default
(`seat` there is 400), or `seat`, an operator's comp only. Every seat is
in an org, which pays; a person is in at most one org and holds at most one
seat. An org's members (`OrgMember`) are its admins, its seats' holders,
or both: each a person who said yes, or an **offer** to an email (`person`
null). Nobody joins an org without their own yes: whoever signs in with an
offer's email, verified, accepts or declines it. A seat is **comped** (an
operator's; always good) or **paid** (on the org's Stripe subscription,
good while it is `trialing`, `active` or `past_due`). **Who pays** is the
person whose Checkout made the subscription (`OrgView.payer`,
`MySeat.pays`): while it lives no other admin removes them (403), only
they open the portal, and their leaving, stepping down or moving is 409
(cancel it first). The registry is the one writer of a seat holder's plan
and seat, pushed to their ledger and computer. Every change to a seat is
an entry in its org's governance log (`seat-…`, read by operators with
its content: Org content; docs/billing.md, "Seat history").

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/seat` | a person | → `SeatStatus {seat: SeatView? {id, org: {id, name}, kind, comped, good, sleeps, admin, trialEnds?}, org?, admin, invoiced, pays, alone, offered: [OfferedSeat {id, org, kind?, admin, comped, from?, email}], guest, offer?: {kind, seatMicros, includedMicros, packMicros}, cantMove?}`: `guest` whether they are one (`fragment_core::permit::guest`); `offer`, what is sold (`fragment_core::stripe::offer`), null where nothing is (no Stripe); `alone`, no one else in their org and no app waiting to move into it; `cantMove`, why no app of theirs moves into their org now (it takes none: no credit of its own), unset while a move waits into it. A page offers Ownership only into an org neither alone nor `cantMove` |
| `PUT /api/seat` | a seat's holder | `{sleeps}` → `MySeat`: whether their always-on computer may sleep; no seat 400 |
| `POST /api/seat/offers/{id}/accept` | whom the offer names (anyone else 404) | `{}` or none → `MySeat`, the offer theirs. From another org, a move: 409 for that org's last admin while others are in it, or its payer while its subscription lives; alone there, it ends. An admin's offer of an org that pays for nothing is 400; of a seat while its org is a trial, 400 `trial_seat_of_one` (it waits until the org pays). Again: the same answer |
| `POST /api/seat/offers/{id}/decline` | the same | `{}` or none → `MySeat`; answered already 404 |
| `POST /api/seat/leave` | a holder who is no admin | `{}` or none → `MySeat`: their seat canceled. The payer 409; an admin 400 (step down first); in no org 400 |
| `GET /api/org` | an org's admin | → `OrgView {id, name, createdAt, members: [OrgMember {id, person?, email, admin, seat?, comped, addedAt}], payer?, invoiced?: {seats?, at}, trialEnd?}`: `invoiced`, its operator's mark that it pays Finite by invoice (docs/billing.md, "An org paid by invoice"), when it has no `payer`; `trialEnd`, when its running trial ends (seconds), while it is in one; anyone else 403 |
| `GET /api/org/apps` | an org's admin | → `OrgApps {org: {id, name}, apps: [ListedFragment]}`: the apps the org owns, each `role: owner` (An app's owner); anyone else 403 |
| `POST /api/org/seats` | an org's admin, while it pays (else 400), by card or by invoice | `{email, kind?}` → `{seat: OrgMember, created, mailed}`: a paid seat offered to the email, billed from the offer; while its org is paid by invoice, a comp, past its prepaid seats (held or offered) 400 `prepaid_seats_taken`. A member holding a seat 409; a person being wiped 404; an email `org::OFFERS_PER_EMAIL_MAX` orgs offer to 400; past 50 offers mailed by the org that UTC day 429; a further paid seat while its subscription is a trial (a seat of one) 400 `trial_seat_of_one`. Again: `created: false` |
| `DELETE /api/org/seats/{id}` | an org's admin | → `OrgMember` as it was: the seat or its offer gone. The payer's own seat 403 to others; the last paid seat 400 (cancel in the portal); a comp 400, but while its org is paid by invoice, when the comp ends |
| `POST /api/org/admins` | the same, while it pays | `{email}` → `{admin, created, mailed}`: an admin's place offered (theirs only by their yes); at most 10, offers counted |
| `DELETE /api/org/admins/{id}` | the same | → `OrgMember` as it was. The last admin who said yes 409; the payer 403 to others, and 409 to themselves while it lives |
| `POST /api/admin/seats` | operators | `CompSeat {email, kind, org?}` → `Comped {seat, org, created, mailed}`: in `org` (none: 404), else the person's org, else a new org of one. A person's comp is theirs at once; an email no one signs in with is offered it, and so is someone in another org than the one named (FIN-562: they move by accepting it). Holding a seat already 409 (the same comp answers again, `created: false`) |
| `PATCH /api/admin/seats/{id}` | the same | `{kind}` → `OrgMember`; a paid seat 400 |
| `DELETE /api/admin/seats/{id}` | the same | → `OrgMember` as it was: the comp ends; none 404 |
| `GET /api/admin/orgs/{id}` | the same | → `OrgView` |
| `PUT /api/admin/orgs/{org}/invoiced` | the same | `SetInvoiced {id, invoiced, seats?}` → `OrgView`: the org marked paid by invoice (`seats`, 1 to 200: the seats it prepaid for; none, no cap), its paid seats (its subscription ended) made comps, its seats changed, or the mark cleared (its seats, held or offered, stay: its admins add no more), logged in its governance log (`invoiced`, `invoiced-cleared`) and the operators' (`org-invoiced`), once by `id` (again, the org as it is now; another body 409). An org whose subscription has not ended 409 (cancel it first); seats named with a clear 400 |
| `POST /api/admin/trials` | the same | `NewTrialCode {name, kind?, days (1-30), capacity (1-10,000), expiresAt?, code?}` → `TrialCode {id, code, name, kind, days, capacity, expiresAt, active, revision, createdAt, createdBy, subscribed, open, uses}`: `kind` only `seat_always_on`; no `code`, one is made (16 of A-Z less I and O, and 2-9, in fours); taken 409 |
| `GET /api/admin/trials` | the same | → `{codes: [TrialCode]}`, newest first |
| `GET /api/admin/trials/{id}` | the same | → `TrialCode` with `uses: [{person, email, at, status}]` |
| `PATCH /api/admin/trials/{id}` | the same | `{revision, capacity?, active?, code?, expiresAt?}` → `TrialCode`, when `revision` is still its (409); `capacity` never below those taken (400) |
| `PUT /api/admin/orgs/{org}/trial` | the same | `SetTrialEnd {trialEnd}` → `OrgView`: its running trial's end (seconds), earlier or later, at most 90 days from now, set on its Stripe subscription (`proration_behavior=none`), whose webhook writes the registry's copy (the answer's `trialEnd` is Stripe's), logged in the operators' log (`trial-end`) before Stripe is asked; the end it has already asks Stripe nothing. An org in no trial (no subscription, or one that pays or ended), one set to cancel (its payer canceled it in the portal), one whose trial ends within the hour (Stripe may be ending it), an end not in the future or past the cap 400; no such org 404 |
| `POST /api/admin/orgs/{org}/payer` | the same | `NamePayer {id, person}` → `PayerNamed {org, person, email?, seq}`: whom the org's credit is invoiced to (an email they sign in with, or their npub; else 404), logged in the org's governance log and the operators', once by `id` (another body 409). It gives them no power |

### Org content (decision 69)

An org's content is apart from its billing (`fragment_core::governance`):
a seat or a billing admin's place gives none of it, and a seatless person
may hold it. Its people (`ContentPerson {person, email?, admin, since}`)
are in by their own yes; its **content admins** govern it. Each call is a
person's own (an agent is 403), and every change is in the org's
**governance log** in the same transaction, naming people by npub, never
by email. A client's `id` makes a call idempotent (another body 409).

- **Appointed, never automatically.** An admin's place is an offer to an
  email, answered once by whoever signs in with it, while the grounds it
  was made on hold: an admin's offer, while they are one; who pays for it,
  for its first, while its content has had no one; an operator's, while
  it has no admin. An offer expires after `OFFER_TTL_MS`; one whose grounds
  no longer hold lapses, named in the log. At most `ADMINS_MAX` admins,
  offers waiting counted.
- **The last admin stays**: stepping down never leaves the org without
  one (409).
- **It outlives its billing**: an org with anyone in its content, or that
  an operator credited or named a payer for, is never dropped when its
  seats go.
- An offer is mailed to no one yet: its person reads it at `GET
  /api/orgs/offers`.

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/orgs/{org}/content-admin-offers` | its content admins; who pays for it, for its first | `NewContentAdmin {id, email}` → `ContentOffer {id, org, email, grounds, from?, at, expiresAt, answer?}`; an email waiting already answers that offer. Anyone else 403; past `ADMINS_MAX` 400 |
| `GET /api/orgs/offers` | a person | → `ContentOffers {offers}`: those waiting on their emails |
| `POST /api/orgs/{org}/content-admin-offers/{offer}/accept` | whoever signs in with its email (anyone else 404) | `{}` or none → `ContentOffer`: they are its admin. Again, the same; declined, or its grounds gone, 409; withdrawn, expired or lapsed 404 |
| `POST /api/orgs/{org}/content-admin-offers/{offer}/decline` | the same | `{}` or none → `ContentOffer`; accepted 409 |
| `DELETE /api/orgs/{org}/content-admin-offers/{offer}` | its content admins | → `ContentOffer`, `answer: withdrawn`; answered 409, expired 404 |
| `DELETE /api/orgs/{org}/content-admins/{person}` | the same | → `ContentPerson`: an admin no more, still in its content, their offers withdrawn. The last admin 409 |
| `GET /api/orgs/{org}/content?before=` | the same | → `OrgContent {org, people, offers, log: [GovernanceEntry {seq, at, actor, action, subject?, request, detail}], next?}`, the log newest first, `LOG_PAGE` a page, its seat history (`seat-…`, billing's) left out |
| `POST /api/admin/orgs/{org}/content-admin-offers` | operators, while it has no content admin (else 403) | `NewContentAdmin` → `ContentOffer`, logged there and in the operators' log |
| `GET /api/admin/orgs/{org}/content?before=` | the same | → `OrgContent`, its seat history in its log |

### Billing (docs/billing.md, "Stripe" and "Trials")

A deployment that sells seats (its config's `stripe`; else these are 400)
sells one always-on seat a month through Stripe Checkout (its price's
lookup key `fragment_seat_always_on_month`), and a credit pack
(`fragment_credit_pack`, decision 55). Nothing is made before it is paid.
An org has one Stripe customer and one subscription; everything fragment
makes carries `fragment_deployment` (the platform's origin) in its
metadata, and nothing without this deployment's is touched. The registry
writes an org's subscription only as fetched from Stripe (the Checkout's
return, the webhook, a daily refetch); `trialing`, `active` and
`past_due` are good, anything else lapses the org's paid seats. No paid
seat left cancels the subscription at once. A Checkout paid whose buyer
can no longer take its seat seats no one and is canceled.

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/billing/checkout` | a person (holding a good seat, or in an org whose admins give seats: 409) | `{kind?, trialCode?}` → `{url, session, open}` (`open`: `url` again, the page a notice's Pay again opens): Checkout of one always-on seat (an org buying again: its paid seats), for 31 minutes. With a trial code (any case, spaces and dashes aside), Stripe's trial of its days, no card asked, no promotion code. A code unknown 404; ended 400; full, or for someone who had a trial or whose org has paid, 409 |
| `POST /api/billing/sessions/{id}` | its buyer (anyone else 404) | → `MySeat`: the Checkout's return (`/welcome?checkout={id}`, `/settings?pack={id}`; `=canceled` when abandoned): a completed one applied at once; again, nothing changes |
| `POST /api/billing/packs` | a seat's holder; an org's admin for a member holding a seat (`member`; else 403; no seat 400) | `{member?}` → `{url, session, open}`: a credit pack's Checkout (`open`: `url` again, the page a notice's Buy credit opens); paid, its credit is granted once by its session (`GrantCredit {id: pack:<session>, by: stripe}`). An org buys none: an operator credits it (Ledger) |
| `POST /api/billing/portal` | who pays for the asker's org (anyone else 403) | → `{url, open}` (`open`: `url` again, the page a notice's Payment and invoices opens): Stripe's portal on the deployment's own configuration |
| `POST /api/stripe/webhook` | Stripe (`Stripe-Signature`, this endpoint's secret, within 300 s; else 401) | an event → `{received, applied}`: `checkout.session.completed` and `customer.subscription.created`, `.updated`, `.deleted` are fetched again and written; anything else, or another deployment's, answered and dropped. A failure is 5xx, which Stripe sends again |

### Jobs and triggers

A job is a method called `(input, job)` that runs as a Cloudflare
Workflow, outside any request. Every kind of step is `Step` in
`crates/core/src/steps.rs`. Besides the files steps, `job.push` and the AI
steps:

- `job.call(op, input)`: an operation of this fragment as the run's
  principal, its id `job:<run>:<step>`. Calling a job starts it (`{run,
  status}`), one hop deeper.
- `job.fetch(url, {method, headers, body, blob?, form?, keep?, type?})` → `{status, ok, headers,
  text(), json(), blob}`, the app's one way out. `{{NAME}}` in a header value,
  or in the URL's path or query, is the secret `NAME`, filled at the
  egress toward its hosts only (Control API); a fetch elsewhere fails the
  step, naming both. A URL's is percent-encoded as it goes in, a value
  that would change where the request goes (host, port, path segments,
  query parameters) fails the step unsent, and the answer and a
  failure's message name every value filled, a header's or the URL's,
  as its placeholder again, however the vendor spells it back
  (percent-encoded, JSON- or HTML-escaped, in base64: docs/secrets.md);
  `{{name}}` naming no secret goes as written
  (`fragment_core::secrets`). A connector bound as a door that is shut
  fetches nothing (An agent's doors). http(s) only;
  loopback, private and `.internal` addresses refused (but a SimpleX
  connector's door, An agent's doors); redirects answered,
  not followed; a body of at most `FETCH_BODY_MAX_BYTES`, a response of
  `FETCH_RESPONSE_MAX_BYTES`, `FETCH_TIMEOUT_MS`. Each carries
  `x-fragment-hops`, and one not GET or HEAD an `Idempotency-Key:
  <fragment>-<life>-r<run>-s<step>` (the same on every try) unless the job
  set one. **A file moves** by one rule: a connector's, to or from its own
  door (a SimpleX connector's, An agent's doors), or with the internet
  while it is an open hosted door (its vendor: Telegram's), and no other
  app's, since an open door's code is the platform's template and only
  its owner edits it. Its door is read again in the turn its request
  goes: a connector unlinked, linked to another agent or shut while its
  step waited sends nothing, and the step fails. Out, one of its blobs (`blob: <sha256>`; none such
  fails the step) goes as its body, streamed with its length, or as the
  one file of a multipart form (`form: {<field>: <text>, <field>: {blob,
  name, type}}`: its text fields, at most 15 and `FETCH_BODY_MAX_BYTES`
  between them, then the blob's part, its name in UTF-8 with a quote or
  backslash percent-encoded as a browser writes them, its type a plain
  media type, else `application/octet-stream`; streamed between the
  form's halves with the whole's length, around a random boundary, its
  `content-type` the platform's): Telegram's `sendDocument`. In, its
  answer is kept as one of its blobs (`keep: true`): from its door, a
  2xx's body, the file `x-door-sha256` names, at most `BLOB_MAX_BYTES`,
  its bytes checked against that name as they are stored; from its
  vendor, a GET's alone (a file its owner sent through it: Telegram's
  file link), whose 2xx body names no SHA-256, so it is hashed as it
  streams, at most the deployment's `limits.uploadMaxBytes` (a person's
  file; past it the step fails for good), then asked again and stored
  under that name, its bytes checked against it. A kept file is served
  as `type` says, or else as its answer said, when that is passive
  media; answered `blob: {sha256, size, type}` and no body.
- `job.publish(channel, body, kind)`: a record.
- `job.sleep(ms | "N seconds|minutes|hours|days")`, up to 30 days.
- `job.members()`, `job.people(ids)` (at most 64), `job.presence()`: as the
  page reads `__members`, `__people` and its presence.
- `job.read(fragment, op, input)` (FIN-615, PR 16b): another fragment's
  query `op`, asked as this app's viewer, its owner in person (whose own
  call started the run; an agent's run reads nothing, as its caps hold
  where it reads), and only while the app is theirs alone: no one else in
  it or invited (`Sharing::only_you`, the label "Only you": members only)
  and its code never written at anyone else's ask (`others_wrote`, set
  for good by any commit to it at someone else's ask: `POST /api/files`,
  a job's or a mutation's files, an AI step's, or a token that writes the
  repo). An app someone else has written code into can't read your other
  apps. Else the step fails: "This app can read your other apps only
  while it's yours alone." Nor while its link or public opens it, or once
  it was a connector that runs other code: the same bound as what its
  owner lends it (`permit::may_use`, FIN-1277), saying why ("…shared by
  link or public: make it members only first"). What it read is then the
  app's: sharing the app later shares what it kept. The fragment read
  decides what its owner may read there, and answers a query alone
  (`POST /api/f/{name}/reads/{op}`: `ops/{op}` for a query, any other kind
  403 once the caller may see the fragment). Its `result`.
- `job.invoke(fragment, op, input, { wait? })` (FIN-1121): another
  fragment's operation `op` (query, mutation, or job), routed directly
  inside the cell as this fragment's owner under an explicit per-target
  grant (`PUT /api/f/{name}/grants`, owner in person only; `DELETE
  /api/f/{name}/grants/{target}/{op}` revokes; `GET /api/f/{name}/grants`
  lists; at most `CALL_GRANTS_MAX`). A grant is what its owner lent the
  app (`permit::may_use`, FIN-1277): it works for every run of the app,
  its cron and trigger runs (`own_key`) and those of anyone its owner
  shares it with, their agents' too, while the app is a person's, members
  only and not an unmade connector; given only then. What is lent is the
  call as its owner: whatever the target's own op does as them comes with
  it. Bound to the
  target's life (`npub`) at grant time and checked against live membership
  and role on the target on every call, propagating `x-fragment-hops`
  (`depth + 1`). For queries and mutations, resolves to the operation's
  `result`. For jobs, resolves to `{ run, status }`, or with `{ wait: true }`
  waits in the Workflow (without holding a DO) and resolves to the finished
  job's `output` (throwing `StepError` if held, blocked, or timed out).
- `job.files.writeBatch([{ path, content, expect? }])`: writes 1 to
  `FILE_WRITES_MAX` (16) files (total at most `FILE_WRITE_MAX_BYTES`) in
  one git commit on `main`, checking every entry's optional `expect` before
  committing, and resolves to `{ commit }`.

`job.principal`, `job.agent`, `job.role`, `job.run`, `job.attempt`, `job.via` (`call`,
`job`, `cron`, `channel`, `files`, `installed`, `woke`) and `job.fragment` say who and which
(`job.principal` and `job.agent` as `call.principal` and `call.agent`: an
agent's run on someone else's ask is theirs, beside that agent);
`job.door` is a connector's `{relayed, to}` while it is an open door (An
agent's doors), else null; `job.inbox` is the URL outside senders reach
its inbox at (a webhook's: `FRAGMENT_INBOX_URL`'s origin, else the
platform's, as a page's hello says `inbox`, never a home's).

The method re-runs from the top at every step with the answers so far, so
it must reach its steps in the same order and change nothing but through
steps (a step taken as another kind throws). Each step's answer is kept
before the Workflow hears it, so a step whose answer was lost is answered
from what was kept; one cut short before then runs again: **at least
once**. Calls, publishes, file writes, pushes and agent turns are keyed by
run and step, so a repeat applies nothing twice; a fetch's repeat carries
the same `Idempotency-Key`. A step failing for a reason that may pass is
retried 4 times (`FRAGMENT_JOB_RETRY_DELAY_S`, doubling); one failing for
good, out of retries, or whose arguments do not fit throws a `StepError`
the job may catch. A job that throws is **held** until replayed, as is a
running run, a minute after its launch, whose Workflow ended without
reporting or was never made (`no_such_instance`). A run uses
the code installed at its first step: a deploy that changes it restarts the
run at its next step as its next attempt (`run.restarted`), held at the
8th. At most 256 steps (`limits::JOB_STEPS_MAX`) and
`JOB_RESULTS_MAX_BYTES` of results a run; a result of at most
`RESULT_MAX_BYTES`.

Every job call and trigger is a **run**: `queued`, `running`, `succeeded`,
`held` or `blocked`. A run's Workflow starts from the fragment's alarm, as
its first call out, a moment after whatever queued it (a call, post,
delivery or step): on Cloudflare a Workflow keeps the subrequest budget of
the call that made it, and one made behind other calls starts with less,
until its calls fail. Up to 100 start in one batch; a start that fails is
tried again 10 s later. Triggered runs act as the fragment (its npub) with an
editor's role, at a `depth`: a record appended at depth d triggers at
d + 1 (a delivery's `x-fragment-hops`), and past `HOP_DEPTH_MAX` a run is
`blocked` (`cycle.detected`). An operation's triggers pause themselves
(`op.auto-paused`) after `AUTO_PAUSE_HELD` held runs in
`AUTO_PAUSE_WINDOW_MS` or `TRIGGERED_RUNS_PER_HOUR` triggered runs in an
hour, but a connector's own code (An agent's doors) never by the hourly
count: its triggers relay a conversation and fire on nothing they publish
(`connectors::trips_hourly_breaker`); paused, a trigger records a `blocked` run. Past the owner's
overdraft every trigger's run is `blocked`. A deploy dropping an operation
drops its pause. A cron tick whose last run still goes is skipped. The
inbox's pending records are its unfinished runs (`inbox.rejected` past
`INBOX_PENDING_MAX`). Finished runs are kept `RUN_RETENTION_MS` (at most
`RUNS_KEPT`), except that a run with a call id (a job's call, a record's
trigger) that ran outlives the count for the retry window, so a retry never
starts it twice: past the count a succeeded one keeps only its id, status
and input hash (its input and output shed), and a held one is kept whole,
replayable, at most `HELD_RUNS_GUARDED` of them. A blocked run never ran,
so it goes with the count.

### Scheduled records

A fragment's editors schedule records at run time, with no deploy: a
scheduled record `{cron, channel, record}` appends `record` to `channel`,
as the fragment, at each minute `cron` names (UTC). Whatever follows the
channel follows it: triggers, pages, a computer's guest. An agent's
routine is one, on its own agent fragment's `tasks` (decision 38).

- Kept in the fragment (`record_schedules`), untouched by installs. A fire
  is keyed by its schedule and minute (`fragment_core::schedule::fire_key`),
  so it appends once; one reached late is one fire, missed minutes
  skipped. Past the owner's overdraft none fires (`schedules.blocked`); a
  channel no longer taking its records, or a record that relays someone
  (kept before that was refused), skips it (`schedule.unfired`).
- **Its asker** (FIN-720): whom its maker acted for, else its maker
  (`record_schedules.asker`). Each fire is checked again as them, at
  their role now: one no longer in the fragment fires no more
  (`schedule::Refusal::AskerGone`, 403), and the record it appends is
  the platform's, for them (`records.asker`), so an agent asked by it
  acts for them (Who asked: mandates). One made before has none: its
  maker (`created_by`) is its asker.
- Viewers list them; editors add, pause, resume and remove them (an agent
  on its own fragment is its editor: no special case). A schedule holds
  the record it appends, so it is shown, listed or answered by a pause or
  resume, only to a role that may read its channel; one on a channel no
  longer declared, to the owner alone (`fragment_core::schedule::shown`).
  To anyone else it is not there (a pause or resume: 404).
- **Bounds** (`fragment_core::schedule`), each a typed refusal: `cron` five
  fields read as triggers' are (weekdays by name too), at most every
  `RECORD_SCHEDULE_EVERY_MIN_MINUTES` (each fire wakes and costs its owner;
  more often belongs in a cron trigger), else `invalid_request`; `record`
  any JSON of at most `RECORD_SCHEDULE_BODY_MAX_BYTES` as canonical JSON,
  else `too_large`, relaying no one (no `relayed`: the fragment's own
  key is no door) and answering no question (no `answers` naming a seq:
  Questions and answers), else 403; `channel` declared, taking posts, and not
  only from one kind of member (`from`), else `invalid_request`, and the
  caller holding its post role, else 403; at most `RECORD_SCHEDULES_MAX` a fragment.
- **Pre-fire guard (`when`)** (`ScheduleWhen`, Fragment step 20): an
  optional `{fragment?, op, input?, field}` evaluated before each tick
  appends its record. At creation time, the platform verifies that the
  schedule's asker can read `op` (strictly a `query`) on `fragment` (or
  this fragment when omitted) and binds cross-fragment guards to the
  target's current life (`npub`). Before each fire, the platform runs
  `POST /api/reads/{op}` as the schedule's asker with that life pin and
  appends the record only when `field` (1–8 dot-separated segments) in
  the query's JSON answer is truthy (`true`, finite number `> 0`, or
  non-empty string/array/object). When falsy, the tick skips cleanly
  (`schedule.skipped`, zero wakeup) without updating `lastAt`; when the
  asker lost access or the target was recreated, it logs
  `schedule.unfired` and skips cleanly.
- **Manual trigger (`POST /api/f/{name}/schedules/{id}/fire`)**: editors
  may trigger a schedule immediately between ticks (`{force?: bool}`).
  When `when` is set, `force: false` skips without appending when
  `when.field` is falsy; `force: true` bypasses `when.field` while still
  enforcing live membership and target access.
- The same schedule again (including the same `when`), asked by the same
  one, answers the one there (`replayed: true`; `schedule::SAME_SCHEDULE`).
  Someone else's identical one is theirs, kept beside it, since a schedule
  fires as its asker: one added after its maker left fires. One kept
  before askers is its maker's. Paused, it fires nothing and has no
  `nextAt`; resumed, it fires from its next minute. Events:
  `schedule.added`, `.paused`, `.resumed`, `.removed`, `.skipped`,
  `.fired`.

A `Schedule` is `{id, cron, said, channel, record, when?, createdBy,
createdAt, paused, nextAt?, lastAt?}`: `said` the schedule in words,
`nextAt` and `lastAt` in ms. A page reads them at `__schedules`.
`fragment schedule add|list|pause|resume|fire|rm` (with `--routine` for
an agent's, and `--when-*` for a pre-fire guard) calls these.

## Serving

A fragment is served at `<name>.<suffix>/<path>`; `/f/<name>/<path>` on
the platform's host redirects there (`GET` or `HEAD`), and serves `__live`
and `__watch` in place for the CLI. Every path on a fragment's host is the
fragment's, `/api/…` included.

| path | |
| --- | --- |
| `/`, `/<page>` | `site/` in the live commit (`index.html` for a directory); Open Graph tags from `meta`. With `files.page`, `/` is the files view. On a blessed template, the release's `site/` alone: a path it does not ship goes to its code's routes, else 404, never to the fragment's own files (those are read at `__file`) |
| `__file?path=` | a content file from live, else main; an agent fragment's or a session archive's from main, else live (its computer, or its imports, write main and never deploy); `no-store`, the file as it is now |
| `__file?path=&v=<commit>` | that file at the version `v` names: the commit that last changed it (`files.stat`'s and `__files`' `commit`, a generated file's `commit`), 40 or 64 lowercase hex (else 400). At main or live, `immutable` (`private` unless the fragment is public; a blob's, or a file the size of a pointer, `no-cache`), `ETag` the commit; another version, a 302 to the current one's URL (`no-store`): a URL never answers other bytes. Neither pin has the file: as without `v` |
| `__preview.svg` | the placeholder preview image |
| `__blob/{sha256}` | `GET`, `HEAD`: one of this fragment's blobs, to viewers and up (not `public` alone), as its declared type (Blobs; ranges 206), `private, max-age=31536000, immutable`, `nosniff`, `ETag` the hash; another fragment's hash 404. `PUT` (editors, from the fragment's own page) uploads as a person's `PUT /api/f/{name}/blobs/{sha256}` → `{ok, sha, size, stored}`; another fragment's page uploads as no one (401) |
| `__members` | viewers and up (the share link too): as `GET /api/f/{name}/members` |
| `__schedules` | viewers and up (the share link too): as `GET /api/f/{name}/schedules` |
| `GET __channel/{channel}?after=\|before=&limit=` | the channel's readers: as `GET /api/f/{name}/channels/{channel}`, with this origin's session or share link |
| `GET __channel/{channel}/newest` | the channel's readers: as `GET /api/f/{name}/channels/{channel}/newest` |
| `POST __op/{op}` | a browser's call: `application/json` `{id, input}`; a signed-in browser calls as its person, an unsigned one gets an anonymous principal cookie; `public` callers get `PUBLIC_CALLS_PER_MIN` calls a minute each, `PUBLIC_CALLS_PER_MIN_FRAGMENT` a fragment |
| `POST __op/channels/{channel}` | a browser's post (`fragment.post`): `{id, input}`, the record's body as `input` → `{result: record, replayed}`; it spends a public call as a call does |
| `PUT __secrets/{KEY}` | an editor's session: `PUT /api/f/{name}/secrets/{KEY}`'s body and answer, `application/json` only (so no cross-site form sets one), from the fragment's own page; written, never read back (`secret.set` logs it). A page never writes or lends a Vault secret: a page runs its authors' code, so a Vault is its person's word alone (docs/secrets.md) |
| `GET __door`, `POST __door` | its owner's session: `/api/f/{name}/door`'s, from a connector's own page (a `POST` as `application/json`) |
| `__signin`, `__signout` | this origin's session (Sign-in) |
| `__fragment.js` | the browser library (below) |
| `__fragment.css` | the platform's stylesheet (below) |
| `__fonts/fonts.css`, `__fonts/<font>` | `GET`, `HEAD`, anyone: the platform's type, the shell's own files (`cell/shell/fonts.css`: Funnel Sans and JetBrains Mono, its `@font-face` rules naming the fonts beside it), which `__fragment.css` imports; revalidated by `ETag`, with `Access-Control-Allow-Origin: *` (a font is fetched with CORS, and a sandboxed page is another origin). Nothing else of the shell's is here |
| `__markdown.js` | a module: `markdown(text, options)` → a DocumentFragment, `inline(parent, text, options)`; markdown to DOM only (HTML in the text is text; nesting stops at 32). Options: `resolve(target, kind)` → `{href, path?}` or null, `image(src, kind)` → `{src, href?}` or null, `code(text, lang)`, `breaks`; links stay http(s), mailto or relative, pictures http(s) or relative |
| `__people?id=…&id=…` | anyone who may see the fragment: `{profiles: {<id>: {kind, email?, picture, name?, fragment?, title?}}}` for at most 64 identities: `email` only between members (decision 48); `picture` an absolute platform URL; an agent's `fragment`, its label as `name`, its `title` and `picture` (An agent's name and picture); an unknown id left out |
| `__add`, `__app.webmanifest`, `__app-icon-<px>.png` | the page it is added to a phone's home screen from, its manifest, its icons (Add to phone) |
| `__files` | the files view (`__files.js`, `__files.css`), titled by its face's title; asked for `application/json`, `{type: "files", count, files: [{path, size, commit?}], searchable?, home?, status?, graph?}` (`commit` its version, for `__file?path=&v=`; none for its blessed template's data; `searchable: true` when the fragment has a search index; `home`, `status` and `graph` its manifest's `files`). With no file named it opens its graph when `graph`, else `home`, else `README.md` at the root when it says more than headings, else `index.md` at the root, else the first markdown file by path. Its graph (`#graph`, `#graph/<path>` with a page chosen) draws the markdown pages (at most 2000, each under 256 KiB) and the links between them, as its reader resolves them, read from each page at its version; a page chosen there is previewed with what it links to and what links to it, and a page read lists what links to it below it. Framed, it asks its parent to open a file as a window (`{fragment: "open", url, title}`) |
| `POST __search` | its own index, from its page: `application/json` `Query` → `Found`, as `POST /api/f/{name}/search` (viewers and up, the share link too; the asker pays for the question's embedding, an anonymous one is searched by its words) |
| `__live` | WebSocket, anyone who may see the fragment (below); its accept's waits in `Server-Timing`: `identity`, `accept` |
| `__watch` | WebSocket, viewers and up (the share link, or a signed upgrade): `{type: "hello", ref, sha}`, then `{type: "changed", ref: "main", sha, paths}` per external move of main |
| anything else | the app's `fetch`, when it has one |

A site file carries an `ETag` naming its bytes (a page with Open Graph
tags: a weak tag naming the live commit too); the platform's own files
(`__fragment.js`, `__fragment.css`, `__sw.js`, `__files.*`,
`__markdown.js`, `__add.*`) a hash of theirs. A matching `If-None-Match` is 304.

Every answer on a fragment's origin carries `X-Content-Type-Options:
nosniff` and `Referrer-Policy: same-origin`, over any the app sends. SVG
and XML answers (`image/svg+xml`, `application/xml`, `text/xml`,
`text/xsl`, any `+xml`), and `__file`'s HTML, also get
`Content-Security-Policy: sandbox`. The platform's host sends `nosniff`
on every answer, and `Referrer-Policy: same-origin` unless it names its
own. A computer's origin passes its guest's answers as they are.

**Sockets.** An upgrade on a fragment's host whose `Origin` is not the
fragment's own (`null` included) is 403; one naming no `Origin` is no
browser's, so its cookies count for nothing (it is its signer's, its
`?view=`'s, or anonymous). An unsigned visitor without a cookie gets the
anonymous principal cookie on the upgrade.

The `__live` protocol is JSON frames tagged by `type`: `LiveIn` (client →
server) and `LiveOut` (server → client), each frame's fields and limits in
docs/wire (`live.open`, from `crates/proto/src/live.rs`). An error frame
leaves the socket open.

A subscribe answers one page of backlog (at most `CHANNEL_PAGE` records and
`CHANNEL_PAGE_MAX_BYTES`); with `more: true`, subscribe again from `next`.
The page that reaches the end makes it live, so records arrive in order.

A socket is sent a channel's record or draft only on a decision that
holds now: its role (the one a connect decides) may read the channel as
declared now, and a socket signed by a key was asked who it is within
`LIVE_IDENTITY_MS`. A follower that is not is closed with 4001, never
skipped: the library reconnects and resubscribes from its cursor, which a
channel above its role refuses until it may read it again, so no record
is missed. What the fragment decides reaches every socket at once:
removing a member, rotating the share link, or a fragment leaving `public`
closes the sockets it admitted (4003); a role change closes theirs (and an
agent's owner's) with 4001, and a person joining closes their agents' (a
hold applies beside its person); a deploy that changes a channel's read
role, or drops a channel, closes every socket with 4001, so a page refused
it subscribes again as it may read it now (a deploy that changes no
channel's read leaves them be). The share link a socket opens by is the
link as it holds when it opens. What the
registry holds of who a socket is reaches it when it is asked again, its
role decided again with the answer (a role that differs closes it with
4001): a key's socket within `LIVE_IDENTITY_MS` plus one reconnect (an
agent its owner holds lower, a revoked key), at its next frame once half
that passed, or at the next record or draft sent it after it; a cookie's
at its next frame after `LIVE_IDENTITY_MS` (a sign-out, an ended
session). A registry that cannot answer closes it with 4001 too, as does
a fragment that woke from hibernation meanwhile on a socket signed in by
cookie (its token is never stored; a key's socket is asked again as
ever). A client signed by a key that pings at least every half of
`LIVE_IDENTITY_MS` (a computer's follower, the iOS app) is never past it
when a broadcast comes; one that only listens is reconnected about once
that while its channels are busy. A page's unsigned
socket that the fragment refuses (401, 403) is opened and closed at once
with 4003, for good, rather than refused by status (a browser would dial
again, and Firefox holds back every socket to `/__live` after a refused
one). 4004: the fragment was deleted. A socket naming no page is refused
by its status. A fragment holds at most `LIVE_SOCKETS_MAX` sockets, a
principal `LIVE_SOCKETS_PER_PRINCIPAL` (429). Opening a socket at the
public role spends a public call.

A query over the socket runs as `__op` would, outside the public call
budget: a principal may run `LIVE_QUERIES_MAX` queries over its sockets
between two changes to the fragment, one at a time per id (429
`rate_limited` past it). A mutation or a job there is refused.

**The browser library** (`import * as fragment from "./__fragment.js"`):

- `call(op, input, {id?})` (retries keep the id); `post(channel, body,
  {id?})` (the record back; the same id, the same record);
  `observePosts(fn)` (this page's post attempts, `{channel, id, body,
  status: "posting" | "posted" | "failed", record?, error?}`).
- `live(op, input, onResult, onError?)`: a query re-run after every
  change, over the socket when open, else HTTP.
- `subscribe(channel, onRecord, {after?, last?, onDraft?, onReady?})`:
  pages the backlog, then follows live, resuming after a reconnect;
  `onDraft` hears drafts, `onReady({next})` the backlog caught up.
- `read(channel, {after?, before?, limit?})`: one page through `__channel`.
- `newest(channel)`: each poster's newest record of each kind the channel
  keeps the newest of (Newest records).
- `presence.set(data)` (changes within 150 ms sent as one), `presence.on(fn)`.
- `blob(file, {name?, type?})` → `{sha256, size, type, name}`, uploaded as
  an editor.
- `me({email?})` → the hello's `{id, principal, role, platform, limits,
  inbox?}` (`inbox`: where outside senders reach apps' inboxes, when that
  isn't `platform`: a self-hosted box's public inbox, `FRAGMENT_INBOX_URL`,
  which a status's `urls.inbox` says too, or the platform's origin when
  `platform` names a private home (Places));
  with `email: true`, and `email` for a signed-in member: `__people`'s
  answer for their own id (decision 48), asked once a principal and
  waited on at most 5 s (else none); an anonymous visitor, a link holder
  and an agent have none. `closed(fn)`,
  called with `{code, reason}` after 4003 or 4004, which end the socket.
  Otherwise it reconnects by itself with jittered backoff.
- A page may dial its socket before the library comes, from an inline
  script: `window.__fragmentLive = {claim}`, `claim()` answering `{ws,
  heard}` (its own `__live`, the messages it heard) once and ending its
  bounds, or `null` when it gave up: unclaimed, a page's script closes it
  and lets it go past the library's opening wait, a cap on what it holds,
  or its close. The first connect adopts a socket claimed, with what it
  heard, if it is still opening or open, and closes it otherwise. The chat
  template does.

**The stylesheet** (`<link rel="stylesheet" href="./__fragment.css">`,
`cell/fragment.css`) is for a page that links it; the platform adds it to
none. Its variables follow `prefers-color-scheme` through `light-dark()`
(a page may set `color-scheme` on `:root`, or `data-theme="light"` or
`"dark"` on `<html>`): `--bg`, `--fg`, `--muted`, `--faint`, `--line`,
`--line-strong`, `--surface`, `--soft`, `--accent`, `--on-accent`,
`--success`, `--danger`, `--font`, `--font-display`, `--font-mono`,
`--text-sm`, `--text-lg`, `--text-xl`, `--radius`, and `--main-max`
(optional, defaulting to `40rem` on `:where(main)`). Their names hold across
releases; their values and the base styles may change. Base styles use
`:where()`, so a page's rules win. It imports its fonts from the
fragment's own origin (`__fonts/fonts.css`): no page of the platform's
loads a script, stylesheet or font from another domain.

### Hosts

The router takes a host in this order: the platform's own host (even under
the suffix); a fragment's host; the suffix's own name and its `www` (a
branch's: `www--<branch>`), which answer `308` to the same path and query
on the platform when the platform is elsewhere (`no-store`); any other
name under the suffix, 404; anything else, the platform. A deployment of
its own routes the suffix's own name beside its wildcard, which never
matches it (xtask/src/deploy.rs).

### Health

On the platform's host, for anyone, naming the release in
`x-fragment-deploy`:

- `GET /healthz` answers `ok`.
- `GET /healthz/objects` asks each platform object class once, at once
  (`routed::objects`): the Registry, and an object of each other class
  named `__probe`. Each answers right after its release check, before
  anything of its own: `{"release": <the Worker's>, "objects": {"Registry"
  | "Principal" | "Ledger" | "Fragment" | "Computer": {"release": <the
  Worker's>} | {"refusedBy": <its release>} | {"error": <why>}}}`, 200 when
  every one admitted the Worker's release with its schema ready, else 503.
  `cargo xtask deploy` asks it until 200. An object answers a probe only
  with its header (`x-fragment-probe`), which the router never passes
  from a client.
- `GET /healthz/admin` asks the same of the admin Worker (Operators),
  which asks it from its own Worker: the same answer, its `release` the
  admin's. A deploy asks it until 200 once the cell's is.

### The release's files

The files the platform serves as they are in its release (a blessed
template's site, data and code, a catalog template's files, the shell's
files, the browser files a fragment's origin serves (`__fragment.js`,
`__fragment.css`, `__sw.js`, `__files.*`, `__markdown.js`), the agent
docs) are the Worker's Static Assets, each named by its
SHA-256. The cell carries only their index (crates/templates) and reads a
file by its hash when it answers with it (cell/src/assets.rs). The cell
runs first on every request (`run_worker_first`), so a file is served only
by the routes above.

## Agent docs

The platform's host answers `GET /llms.txt` with `cli/SKILL.md` (what
`fragment skill` prints) and `GET /llms-full.txt` with `cli/GUIDE.md`
(`fragment guide`), from the release's files, so they never drift from the
CLI. Each names no host: its `{{platform}}` and `{{fragment}}` blanks are
filled by whoever shows it (`fragment_templates::agent_doc`), the cell with
its own platform and fragments' origin. They answer anyone, `text/plain;
charset=utf-8`, `no-cache`, an `ETag` of the file and what filled it. On a
fragment's host the same paths are the fragment's.

Their install line fetches `GET /cli/fragment-<uname -s>-<uname -m>.tar.gz`
from the platform's host, which answers `302` (`no-store`) to that file
of the CLI release the deployment names in `x-fragment-cli`
(`releases/download/v<version>/` on GitHub), or 404 where it names none or
no release holds that file. No install follows GitHub's `latest`, one flag
per repository that any release there can take (`cargo xtask check`). A
self-hosted box names the release it was packed with
(`fragment_box::release::Manifest::cli`).

### Operations as MCP tools (`fragment mcp`)

`fragment mcp <fragment> [--write]` serves a fragment's described
operations as MCP tools over stdio (cli/src/mcp.rs; `fragment_core::tools`
states the mapping, which the platform's agent offers from too;
cli/GUIDE.md, "Your operations as tools"). The platform serves
nothing new for it: it reads `GET status` and calls `POST ops/{op}`, and
its `fragment-search` and `fragment-quote` tools `POST /api/search` and
`POST /api/ledger/quote`, signed as every CLI request is. Naming no
fragment, it serves the platform's tools (`fragment_core::tools::agent`,
the platform's agent's, read-only): `GET /api/fragments`, a fragment's
`status`, `files` and `file`, `POST reads/{op}`, search and quote; with
`--write`, `POST ops/{op}` (a mutation or a job) and `POST
/api/fragments` (from `todo`, `inbox`, `calories`, `doc` or `studio`) too.

### Connecting an MCP client (`/mcp`)

A client that cannot run the CLI (claude.ai, ChatGPT, any remote MCP
client) connects to `<platform>/mcp`, which serves what `fragment mcp`
with no fragment serves (`fragment_core::tools::agent`), and signs in
with OAuth 2.1 (cell/src/oauth.rs, cell/src/mcp.rs; the rules are
`fragment_core::oauth`'s). A connection is a key on its person's
identity, like a CLI's: the platform makes it at their yes, keeps its
secret sealed in the Registry (`client_keys`), and labels it with the
client's name and the host it sends them back to. Each tool call is the
API request the CLI would make, signed with that key and answered by the
same routes in the same request, so every check applies and what it does
is that key's. It reads unless its person let it change things
(`fragment-call`, `fragment-create`).

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /.well-known/oauth-protected-resource[/mcp]` | anyone | → RFC 9728's `{resource: "<platform>/mcp", authorization_servers: ["<platform>"], …}` |
| `GET /.well-known/oauth-authorization-server` | anyone | → RFC 8414's metadata: codes, `S256` alone, public clients (`none`), `iss` in answers (RFC 9207) |
| `POST /oauth/register` | anyone | RFC 7591's `{client_name?, redirect_uris, …}` → 201 `{client_id, client_name, redirect_uris, …}`: https redirects, or http to this computer (any port at answer time, RFC 8252); a name of at most 64 characters (none: "An MCP client"). Counted with a CLI's begins by address (429); one no one says yes to goes after a day |
| `GET /oauth/authorize?response_type=code&client_id&redirect_uri&code_challenge&code_challenge_method=S256[&state][&resource]` | a browser, signed in (else sent to sign in, and back) | → the consent page: the client's name, the host it goes back to, and "Let it change them too", unticked. A client or redirect URI it can't trust is a page; anything else wrong goes back to the client (RFC 6749, 4.1.2.1) |
| `POST /oauth/authorize?<the same>` | that page (Origin, session, form token) | `answer=yes\|no[&write=1]` → 303 to the redirect URI with `code` (ten minutes, spent once) or `error=access_denied`, `state` and `iss`. A person with no room for the key it would make (`POST /api/identities/{id\|me}/keys`' limits) is told so on a page, and nothing goes back |
| `POST /oauth/token` | a client | `grant_type=authorization_code&code&code_verifier&redirect_uri&client_id[&resource]`, or `grant_type=refresh_token&refresh_token&client_id` → `{access_token, token_type: "Bearer", expires_in: 3600, refresh_token}`, `no-store`. A code makes its connection's key, mailed to its person. A refresh token lives 30 days and is replaced at each use: sent again, `invalid_grant` (the connection stays). A revoked key's are `invalid_grant` |
| `POST /mcp` | a bearer token | a JSON-RPC message → its JSON answer (a notification, 202); `initialize`, `ping`, `tools/list`, `tools/call`. Stateless: no session and no stream (`GET` 405). No token, or one expired or revoked: 401 with `WWW-Authenticate: Bearer resource_metadata="<platform>/.well-known/oauth-protected-resource/mcp"` (`error="invalid_token"` for a token that came). The token reaches nothing else |

These answer any origin (CORS `*`): a browser's client (MCP Inspector)
registers and trades its code from its own page, and the token is the
only credential `/mcp` reads. Settings lists each connection (a key with
a `label`, and `writes` while it lives: `GET /api/identities/me`'s
`keys`) to revoke (`DELETE /api/identities/me/keys/{npub}`), which ends
its tokens at once; so does `fragment keys revoke`, and a wipe.

## Connections (decisions 22 and 37)

Every provider of the deployment's catalog (`FRAGMENT_PROVIDERS`,
`fragment_core::catalog`): a person's accounts (`connection`, held and
refreshed by WorkOS Pipes; on a self-hosted box, `FRAGMENT_CONNECTION_TOKENS
=vault`, by their own Vault and the platform: docs/secrets.md, "Their
connections, on a box"), the operator's keys (`operator`), and the
person's own keys (`own`). The routes below answer the same either way:
where Pipes is named, a box's Vault answers in its place. Their agents use them through the computer's
swap (docs/computers.md, Connections and operator keys). A connection's
authorization is browser-bound (docs/pipes-browser-binding.md).

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/connections` | a person | → `Providers {providers: [{provider, name, kind, state, hosts, env, price?, signIn?, models?, account?, granted?, missing?, access?, accesses?, install?, note?, scopeNames?, accounts?, accountsMax?, charged?}]}`, in catalog order. `scopeNames` is a connection's scopes for people, as its row names them (`{scope: name}`): settings shows a granted scope by its name there and no other, and a missing one it leaves out by its last path segment. `name` what people call it (xAI, Google Places: the one source of every client's words for it). `state`: a connection's `connected`, `needs_reauthorization` or `not_connected`; an operator key's `offered`; an own key's `set` or `not_set`. `price` an operator key's `{micros, per}` at list; `charged` what its calls are charged, `{micros, per}`, its price in the answering release's book with the book's margin (what settings shows); `signIn` an own key's `{manage}`; `models` an own key's provider's `[{id, name}]`; `account` a connection's display email (shown, never trusted); `granted` its scopes; `missing` what its access asks for beyond them ([partial grants](pipes-browser-binding.md#partial-grants)); `access` what its grant lets agents do, `read` or `write`, and `accesses` what a connection offers to pick, `[read, write]`, or `[write]` where its provider has no read-only scope (then no `access`: the account's own permissions are its limit) ([access](pipes-browser-binding.md#access)); `install` the provider's page where an admin installs its app in their account before anyone there connects, with the client's id ([install first](pipes-browser-binding.md#install-first)); `note` the row's note; for a row taking several accounts, `accounts: [{id, account?, nickname?, default?, state, granted?, missing?, access?, disconnecting?}]` oldest first and `accountsMax` ([several accounts](pipes-browser-binding.md#several-accounts)). Reading it tells their computer the states |
| `PUT /api/connections/{provider}/accounts/{account}` | a person | `{nickname?: "<text>" \| null, default?: true \| false}` → `{provider, account, ok: true}`: sets or clears an optional nickname (up to 40 printable non-control characters) and/or marks or clears this account as the provider's default (making one default clears any previous default for that provider). Provider not offered 404; single-account provider 400; account not theirs 404; empty body or invalid nickname 400. Updates their computer |
| `POST /api/connections/{provider}/authorize` | the shell's session (a signed key 403) | a connection's `{access: "read" \| "write"}`, the access the person picked of those its row offers (none, or `read` where it offers `write` alone, 400: never assumed), and beside it, on a row of several accounts, `{add: true}` (400 at `accounts_max`) or `{account: "<id>"}` (not theirs 404); an own key's `{}` → `{provider, url}` and a host-only state cookie. A connection's state, its session binding and S256 verifier are kept ten minutes; an own key's sign-in uses their Vault, `fragment_own_key` and PKCE. No `connection_oauth`: `not_connected`, no vendor call. Not offered 404; a provider with no sign-in 400 |
| `GET /api/connections/{provider}/callback?code=&state=` | the browser that began it, on the platform host, with its state cookie and the **same live session** | → HTML with no credentials: the code exchanged once and the grant imported into the person's Pipes account with exactly the scopes it holds (an own key's sealed in their Vault); of several accounts, a grant of one already connected (its ID token's `sub`) reauthorizes it. A failure is 303 to `?refused=<word>`: `elsewhere`, `signed-out`, `declined`, `not-under-way`, `code-refused`, `no-scopes`, `one-account`, `account-limit`, `finishing`, `no-key`. Another host 404 |
| `DELETE /api/connections/{provider}[?account=<id>]` | a person | → `{provider, account?, state, revoked}`: a connection disconnected (of several, the one named; none named with several 400; `account` on a row of one 400; an id not theirs 404). The account is fenced first, so no connect begun before lands after (while one is importing: 429, asked again); its grant revoked at the row's `revoke` endpoint (RFC 7009) when it names one, then deleted at Pipes; the computer told. `revoked`: the provider answered 200. Another kind 400 |
| `PUT /api/connections/{provider}/key` | a person | `{key}` (1 to 4096 printable characters, no space) → `{provider, state: "set"}`: an own key, sealed in their Vault; another kind 400 |
| `DELETE /api/connections/{provider}/key` | a person | → `{provider, state: "not_set"}` |

## A person's Vault (FIN-466)

A person's secrets, which their agents use without holding them
(docs/secrets.md, "A person's Vault"): one `Vault` object a person. Every
route is the person's own, signed or from the shell; an agent's, theirs
included, is 403, but its asks (below). No answer names a value.

**An agent asks** (`fragment vault ask`; docs/secrets.md, "An agent
asks"): its ask is a card on its owner's notices with a masked field
(Notices, `field`), drawn by the platform's own page, never by a chat or
an app, so what they paste goes to their Vault alone: no record, model or
agent ever holds it. Their answer is the ask's route, posted from the
card.

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/vault` | a person | → `SecretList {secrets: [{name, hosts, place, agents, apps?, connection?, lives?, setAt, revision}]}`, by name; `revision` says which one it is (a new value, or any change to what it says, including lent apps, makes another). An entry with `connection` is used while that account is connected (`GET /api/connections` says so). `lives` (`{agents, apps}`, each grant's own): each agent and app named, the life it was granted in (its fragment's npub, or null where none held the name then); only that life uses it (docs/secrets.md, "A person's Vault"), and a name missing there is used by none |
| `PUT /api/vault/{secret}` | a person | `PutSecret {value?, hosts?, place?, agents?, apps?, connection?, held?, renew?}` → `Secret {name, hosts, place, agents, apps?, connection?, lives?, setAt, revision}`: set, or set again whole, granted to the life each agent and app named holds now (`lives`). `held`: the `revision` its writer read, or `none` for a new secret: one that changed since, or a name kept for `none`, is refused (409) and nothing written, checked again after a value is sealed or the lives are read (Settings → Secrets sends it). With `held`, each agent and app it already grants keeps the life it was granted (one made again since stays without it), and each it adds, or each agent or app in `renew`, is granted the life it holds now; `renew` names only agents in `agents` or apps in `apps`, and only with `held` (400 otherwise). `{secret}` 1 to 32 of `a-z0-9-`, none a catalog key's (a connection's name may be one: its placeholder is `fcx_`, the secret's `fck_`). With `connection: {provider, account?}` (FIN-1101): lends one of the person's connected accounts to `apps` (at least one app; `account`, its id, required for multi-account providers, omitted for single-account), with no token kept; `value`, `hosts`, `agents` and custom `place` are refused (400), and the provider's catalog row sets allowed hosts and placements. Each fetch asks for the account's token as it goes, so it works while the account is connected, a reconnect of it included, and stops while it is not. Without `connection`: `value`, its ends' spaces and line ends trimmed (the value kept is the trimmed one), 1 to 4096 of plain ASCII's printing characters, a space inside among them only for a header or basic auth (never a query parameter), or with `place.sign` a Nostr secret key as 64 hex; a refusal names the kind of character (invisible, a space that isn't plain, a control character, or outside plain ASCII) and after which character it is, never the value. No `value`: the one held is kept and all else set, `setAt` unchanged; 400 for a secret not held, and between `place.sign` and any other place. `hosts` 0 to 8 exact public DNS names (none: parked, it fills nothing). `place` one of `{header, format?}`, `{query}`, `{basic: "user"\|"password"}`, `{sign: "nip98"}`, held to the catalog's placement rules; none, `Authorization: Bearer {}`. `agents` 0 to 16 agent fragments' names; `apps` 0 to 16 `{app, key}`, an app's fragment name once each and the name its code fills (`^[A-Z][A-Z0-9_]{0,63}$`), none for `place.sign`; at least one agent or app. An app's `{key}` bound by another secret already: 409. On a fleet that lets jobs reach its own network (dev, the e2e), `hosts` may name a local address or name too, never an `.internal` one. At most 64 secrets, and at most 8 distinct hosts across them, a catalog's host counted as any other (400 past either; a host already in the Vault costs nothing more, and a Vault over 8 from before the cap is refused only a host that would leave it over 8); anything else wrong 400, nothing written |
| `PUT /api/vault/{secret}/apps/{app}` | a person | `LendSecret {key}` → `Secret`: lent to that app under `key`, the name its code fills, in place of any name it had for it, granted to the life that app holds now; nothing else of the secret changes (its value, hosts, place, agents, other apps, `setAt`), so a lend never puts back what its person changed meanwhile, and its `revision` advances. A secret not held 404; one that signs, or a `key` or `{app}` of another form, 400; that app's `key` lent by another secret, 409 |
| `DELETE /api/vault/{secret}[?held=<revision>]` | a person | → `SecretRemoved {name, removed}`. With `held`, only the secret as its remover read it: one that changed since is 409, nothing removed |
| `GET /api/vault/org` | a person | → `OrgSecretList {org, id, admin, secrets}` (FIN-1299; docs/secrets.md, "An org's Vault"): the name and id of the org they are in now, whether they admin it, and its secrets. An admin gets every one, each with its `people`; anyone else in it gets those naming them, with `people` theirs alone. In no org: `{org: null, id: null, admin: false, secrets: []}` |
| `PUT /api/vault/org/{secret}?org=<id>` | an admin of the signer's org | `PutSecret {value?, hosts, place?, people?, held?}` → `Secret`: as `PUT /api/vault/{secret}`, in their org's Vault. `org` names the org it is meant for (the `id` `GET /api/vault/org` listed its secrets with): one in another org now is refused (409), and none named 400. It names no `agents`, `apps`, `renew` or `connection` (400: a connected account is a person's to lend); it names `people`, 0 to 200 npubs. Every person named must hold a row in the org, as an admin or a seat (400 naming one who doesn't). In no org, or no admin, 403 |
| `DELETE /api/vault/org/{secret}?org=<id>[&held=<revision>]` | an admin of the signer's org | → `SecretRemoved`: as `DELETE /api/vault/{secret}`, in their org's Vault; 403, 409 and 400 as its put |
| `POST /api/vault/asks` | an agent | `AskSecret {name, why, hosts?, replace?}` → `SecretAsk {id, name, state, expiresAt, url}`: an ask of its owner for a secret, a card on their notices (Notices) and reachable directly at `url` (`/vault/ask/{id}`) that waits ten minutes (`state` `waiting`). `why` one line of 1 to 200 characters; `hosts` as a secret's, and held to the Vault as its answer's write would be (64 secrets for a new one; a kept secret's own 8 hosts and 16 agents for an Allow; 8 distinct hosts across the Vault, the catalog's too, with a kept secret's own for an Allow): 400 past them, in the write's words, no card drawn. Otherwise taken the same whether they keep one of that name or not (its card tells them: masked paste for a new secret, or for an existing one the masked field with Allow keeping the saved value, Replace swapping it, and Decline). `replace` (FIN-1144: the value they keep was refused): for an existing secret its card leads with the field and Replace, beside Decline; for a new name it changes nothing. The same agent's ask of the same name again ends the one before (`expired`); at most 8 waiting a person, and 64 kept, ended ones for an hour (429). Only an agent made from an agent fragment asks (409); a person, 403. An org's key (FIN-1299, docs/secrets.md, "An org's Vault") of the name, naming its person and going every host asked (none asked: wherever it goes), answers it at once: `saved`, no card, nothing put in their Vault, while they keep none of that name, it is no `replace`, and every host their Vault and the org's keys naming them go to fits in a computer's 8; a registry or Vault not answering leaves it to the card |
| `GET /api/vault/asks/{ask}` | the agent that asked | → `SecretAsk`: `waiting`, `saved`, `declined` or `expired` (unanswered in time, or asked again since), read an hour after it ended, then 404 |
| `POST /api/vault/asks/{ask}` | the person asked | `AnswerAsk {held, value?, allow?}` → `SecretAsk`, `saved`: for a new secret (`held: "none"`, `value` pasted, `allow: false`), put as `PUT /api/vault/{name}` would make a new secret: the hosts asked, the default place, the asking agent alone. For an existing secret (`held` matching its current revision, `allow: true`, no `value`), keeps its sealed value and place, adds the asking agent, and unions any asked hosts; with `replace: true` and `value` in place of `allow` (Replace, FIN-1144), the same with `value` sealed in place of the one held, its `setAt` now, checked as a put's `value` is. `allow` and `replace` together, `replace` with no `value` or for a secret not held, and a `value` beside neither: 400. Refused as that put would be (400), the ask still waiting; one that ended, or whose secret changed since its card showed it (`held` mismatch), 409, nothing written, checked again after the value is sealed; one whose agent was made again since it asked, 409 and ended. It grants the asking agent the life it asked as, and every other agent and app keeps its own (`lives`); another's, 404 |
| `POST /api/vault/asks/{ask}/decline` | the person asked | → `SecretAsk`, `declined`; one that ended answers as it stands |

## The shell

The platform's own page (cell/shell/, its files at `/__shell/<file>` from
the release's files). Its look and behaviour are its code's; what follows
is what other parties rely on.

| method & path (platform origin) | what |
| --- | --- |
| `GET /`, `/settings`, `/apps`, `/brains`, `/history`, `/schedules`, `/skills`, `/welcome` | the shell's page, for anyone; signed out it offers Sign Up and Sign In (`/auth/login?screen_hint=…`, back to the same address). It reads `/welcome?trial=<code>`, `/welcome?checkout=<id>\|canceled`, `/settings?pack=<id>\|canceled` (Billing) and `/?chat=<name>` |
| `GET /about`, `/privacy`, `/terms` | static pages, for anyone |
| `GET /admin` | the operators' page (Operators: the admin) |
| `GET /share/<name>` | the share sheet (Sharing) |
| `GET /__shell/<file>` | the shell's files. Its page's script and stylesheets are named by their hash (`shell.<hash>.js`) and `immutable`. Its script is one bundle. The release serves neither its individual modules nor its source map. The rest keep their names: asked for by version (`?v=<hash>`) `immutable`, else revalidated |

**The shell's session.** A request on the platform's host is taken as the
signed-in person when it carries `x-fragment-shell: 1` and
`Sec-Fetch-Site: same-origin`, and, writing, the platform's exact
`Origin`. `GET /api/fragments/watch`, which can carry no header, is taken
by that `Origin` alone, and an export's download by its Fetch Metadata
alone (Export). Anything else needs a signature; adding a key still needs
a key.

**Messages with framed pages.** The shell frames a person's fragments
(chats, app windows) and their computer's ports (an agent's screen, its
SimpleX link page). Their messages, each `{fragment: <kind>, ...}`, are
defined in one module, templates/chat/site/frame-messages.js (the shell's
cell/shell/frame-messages.js links to it): every kind, who sends it to
whom, its fields and what it does. The shell takes a message only from a
frame it made, at that frame's own origin, and answers that frame alone;
a page's messages ask, never grant. Framed pages take messages only from
their parent at the origin the `__live` hello names (`platform`): the
platform's, or a private home's for a frame session made for it (Places).

### A new release

The shell's page names the release that answered it (`<meta
name="fragment-release">`, `FRAGMENT_DEPLOY_ID`, and
`fragment-release-deployed`, `FRAGMENT_DEPLOYED_AT`), and every answer of
the platform's host names its own (`x-fragment-deploy`). Once an answer
names another, the page reloads where it was, its frames with it, while it
is hidden or at the person's next move, never while a chat says it is
`busy` or the shell holds unsent work. A page of the last release that
asks for one of its hashed files after a deploy is answered 404, as this
release holds no such file: the page says "Still loading… Reload", and
Reload loads this release's page. Hashing keeps a page's own bundle its
release's, never another's under its name; the platform's modules it
imports (`__fragment.js`, `__markdown.js`) keep their names, so a page of
the last release can run with this release's copies of them. A chat keeps its composer's draft in
its own origin's storage as its person's (`{who, text, at}`), so a reload
loses nothing typed.

### A chat's alerts are the shell's

A browser lets no cross-origin frame ask for notifications, so a framed
chat's bell asks the shell (`alerts?`, `alerts`), which answers
`{fragment: "alerts", nonce, state: on | off | denied | unsupported |
failed, subscription?: {endpoint, p256dh, auth}, endpoint?, error?}`.
Turning on is the release's chat's alone (its `code.id` is
`blessed:chat@…`): a fork is its author's code, which could push anything
in the platform's name; any chat may read and turn off what it had. On
subscribes the shell's alerts worker (`/__shell/alerts-sw.js`, push only)
at a scope of that person's and chat's own
(`/__shell/alerts/<person>/<chat>/`) with the chat's VAPID key; the chat
stores the subscription on its fragment as its person (`__push-sub`), so
only the chat's fragment can push to it. On each push the worker asks who
is signed in and what the chat runs, and shows it only while its person is
signed in and the chat runs the release's chat; otherwise it shows nothing
and lets itself go. The shell's Sign out and Use another account let every
registration go first.

## Notices (FIN-458)

What the platform tells a person, each owner's notices in its own words
(`Notice`, `fragment_proto::notice`), the most pressing first. Each owner
works them out when asked and the router joins them, keeping none: the
person's ledger's (their agents stopped for want of credit, or their
fragments read-only past the overdraft, in Settings' words, with Buy
credit where packs are sold and they hold an active seat; docs/ledger.md),
the person's Vault's (each agent's ask still waiting, A person's Vault),
the person's computer's (docs/computers.md, "What its owner is told"),
then the registry's: their seat, lapsed ("Your seat lapsed", Pay again
for its admin where seats are sold) or a Stripe trial in its last three
days ("Your trial ends on November 16", Payment and invoices for whoever
pays; the date on UTC's calendar), each invite waiting on an email of
theirs (Invites by email), and each request for access to a fragment of
theirs, the newest `ACCESS_ASKS_NOTICED_MAX` (Asking for access), then the
move's, an offer to bring an old
agent over (docs/migrations.md, "The offer"). A seat's lapse and return
are told their pages by their ledger, whose standing follows the seat.
The ledger tells their pages when what it says changes (its standing, or
a seat's Buy credit), a change by the clock alone (a month's credit) at
its next call or sweep. An owner that does not answer fails the read.
`kind` is for tests
and logs; a client draws every notice the same way and never reads it.
An action `post`s its `body` (none: `{}`) to a platform route with the
person's own credential, the route its owner's, then the client reads its
notices again; or it `open`s an `https:` page or a `mailto:` address.
A post's answer may name a page to open (`open`: an invite's fragment,
say), which the client opens once that read has it: one of the person's
fragments in place, any other address as a page. A post refused shows the
server's own words for it (its `message`) on the notice, with its button
back. `until`: when what a notice tells ends by the clock alone; a client
counts down to it and drops the notice then. `field` (`{placeholder}`):
a masked field the person pastes a secret into (a Vault ask's); an action
with `field: true` posts what it holds as `value` beside its `body`, and
an empty one posts nothing. The client keeps it in its input alone, for
as long as its notice shows, and empties it once posted; a client from
before it draws none, and the server refuses the empty answer. A client
that draws `field`, and every word of a notice before its actions, reads
`GET /api/notices?field=1` (the shell's band); any other is sent a Vault
ask's card with Open (the ask's own page, which draws all of it) and
Decline, never its field or a grant it may not show. `mustAnswer`: it must be
answered; a client shows it alone over everything (a guest's welcome
too), never in the band, until the read after one of its actions has it
no more, the first such in the list first (each owner lists its own
oldest first). A client from before it shows it as any other. The move's
offer is one; on a local fleet with test levers alone (dev's, the e2e's:
never a branch deployment, nor production), an invite to a fragment whose
label has `must-answer` in it is one too, the proof of the clients' cover.
`agent`: the agent it is about, by its fragment's name (a Vault ask's:
the agent asking); a client may draw it in that agent's open chat, just
above where the person types, rather than in its band (the shell does,
over a chat that said where its composer is: frame-messages.js's
`dock-at` and `dock`), and a client from before it shows it in the band.
An action's `done`: what a client may say a moment once its post is
taken, in the server's words (a Vault ask's Save to Vault: "<name> saved to
your Vault"; its Allow: "<name> allowed"); a client from before it says
nothing, or a word of its own.
`image`: a picture beside its words (an old agent's), a platform path
read with the person's credential; an `open` of a platform page opens
in place. Their pages are told when notices change (`watch`'s `changed`).

| method & path | who | answer |
| --- | --- | --- |
| `GET /api/notices[?field=1]` | a person (an agent 403) | → `NoticeList {notices: [Notice], changelog?}`: their ledger's (out of credit, or a quiet warning at 20% of a seat's monthly credit), their Vault's, their computer's (none while they have none; an update's has "What's new" when `changelog_fragment` is set), then the registry's (their seat, invites, access requests, and operator broadcasts eligible by audience and join time), then the move's offers. Its `quiet: true` notices are sent to every client, asked with `field=1` or not: one belongs in a notifications inbox alone (the shell's), never a banner, and a client with no inbox shows none of them (iOS) |
| `POST /api/notices/read` | a person (an agent 403) | `MarkNoticesRead {ids}` (at most 100) → `{ok: true}`; records `read_at` in `PrincipalCell` and notifies open tabs |
| `POST /api/notices/dismiss` | a person (an agent 403) | `DismissNotice {id}` → `{ok: true}`; records `dismissed_at` in `PrincipalCell` (hides `dismissible: true` notices) and notifies open tabs |
| `GET /api/admin/notifications` | an operator | → `AnnouncementList {announcements}`: newest broadcasts (active and retracted) |
| `POST /api/admin/notifications` | an operator | `AnnouncementCreate {title, text?, audience?, level?, quiet?, actionLabel?, actionOpen?, expiresAt?}` → `Announcement` |
| `DELETE /api/admin/notifications/{id}` | an operator | retracts the broadcast (`retractedAt`) so no one sees it → `Announcement` |

## The finite.computer move (docs/migrations.md)

Removable, with the move (the debt ledger). Its shapes are
`fragment_proto::migrations`; what each route means, and the state
machine behind them, are docs/migrations.md. Without the deployment's
`migrations`, each is 404.

| method & path | who | answer |
| --- | --- | --- |
| `GET /api/migrations/offers` | a person (an agent 403) | → `Offers {offers: [{old, name, image?, state, said, agent?, chat?}]}`: their old agents, each where its move is, in the server's words; `chat`, the chat its import runs in, as its Yes named it |
| `POST /api/migrations/offers` | a person | opens the move: binds them, and gives its comp once (docs/migrations.md, "The comp") → `Offers` |
| `POST /api/migrations/offers/{old}/later`, `…/never`, `…/ask-again` | the old agent's person (another's 404, an agent 403) | → `MoveAt {state}`; an answer its state does not take 409 |
| `POST /api/migrations/offers/{old}/yes` | its person | `OfferYes {agent, chat?}`, an agent of their own, new or one they have (another's 403; one another move is bound to 409), and the chat its import is to run in, a fragment's full name (another 400), which its routine names → `MoveAt {state}` |
| `GET /api/migrations/offers/{old}/picture` | its person | → the roster's picture of it, a PNG, JPEG, WebP or GIF of at most 1 MiB; none 404 |
| `PUT /api/migrations/mover/roster` | the mover (NIP-98 by `migrations.mover`'s key; anyone else 403) | `Roster` → `RosterTaken {bound, withdrawn, replay}` |
| `GET /api/migrations/mover/mailbox` | the mover | → `Mailbox {commands: [{id, old, attempt, kind, phase?, stage?, as?, secrets?}]}`, at most `MAILBOX_MAX` |
| `POST /api/migrations/mover/agents/{old}/report` | the mover | `Report {command, seq, kind, bytes?, files?, manifest_sha256?, step?, why?, receipt?}` → `Reported {state, attempt, taken}`; another than the current command 409 |
| `PUT /api/migrations/mover/stages/{stage}/parts/{n}?sha256=` | the mover, for the stage of its current `stop_and_stage` while it stages (another 403, another state 409) | the part's bytes, streamed unread → `StagePart {n, bytes, sha256, etag}`; past `PART_MAX_BYTES` 413 |
| `GET /api/migrations/mover/stages/{stage}/parts` | the same | → `StageParts {parts}`: numbers, sizes, hashes, etags; never bytes |
| `POST /api/migrations/mover/stages/{stage}/complete` | the same | `StageComplete {manifest}` → `StageCompleted {manifest_sha256, zip_bytes}` |
| `POST /api/migrations/stages/{stage}/open` | the agent the move is bound to, while it imports (NIP-98) | → `StageOpened {stage, manifest}` |
| `GET /api/migrations/stages/{stage}/zip` | the same | the zip; `Range` → 206 |
| `POST /api/migrations/stages/{stage}/done` | the same | `StageDone {ok, report_sha256?, why?}` → `MoveAt {state}` |
| `GET /api/admin/migrations` | an operator | → `AdminMoves {moves, next?}` (`?after=<old>`) |
| `POST /api/admin/migrations/{old}` | an operator | `AdminAct {op, why?}` (`retry`, `restart-old`, `retire`, `withdraw` with its `why`, `include`) → `AdminMove`, or `null` once gone |

## Computers (docs/computers.md)

A person's computer runs an image and the agent fragments assigned to it;
the Computer Durable Object (`cell/src/computer/object.rs`) alone talks to its
container. What a guest may rely on, and every behaviour below, is
docs/computers.md's; these routes are its owner's. A view is
`ComputerView` (`fragment_proto::computer`); its `disk` is its disk as last
read and the room it has left (`DiskRoom`: docs/computers.md, "Room to
restore"), its owner's view's `sizes` what takes that disk
(`ComputerSizes`: its biggest folders and files, read after its newest
awake save, with its folders by kind, `kinds`), and `roomFirst`, when
true, that its update waits for room (docs/computers.md, "An image's
share of the disk").

| method & path | who | body → answer |
| --- | --- | --- |
| `POST /api/computers` | a person | `{agent?}` → `ComputerView`: theirs, made asleep on `FRAGMENT_COMPUTER_IMAGE`; again, the same one. When the registry does not take its ask for its seat's push, 503 `registry_unavailable`: make it again. With `agent`, an agent fragment of theirs by its name: that agent's own computer (docs/computers.md, "What a computer is"; `agentsOwn` in its view), named by its agent's key, which its assign then puts the agent on. 400 a bad name or an unknown field; 403 someone else's agent; 404 no such fragment; 409 its agent runs on the platform (take it off there first) |
| `GET /api/computers` | a person | → `{computers: [ComputerView], support}`: their own (when made), then each of their agents' own, in their agents' order; `support` `FRAGMENT_SUPPORT_URL` or `null`. A computer's refusal (a deploy under way) is the list's answer |
| `GET /api/computers/{id}` | its owner (anyone else 404) | → `ComputerView`. Their pages are told when it changes (`watch`'s `changed`) |
| `POST /api/computers/{id}/files/delete` | its owner | `FileAsk {path}` → `ComputerView`: one regular file of its work (`work/…`, as its `sizes` names it) removed in its container, its disk read again (docs/computers.md, "Room to restore"). 400 a path outside its work or with a `.` or `..` part; 404 none there, a folder or a link; 409 not awake |
| `POST /api/computers/{id}/wake` | its owner | → the view once its start is up; 503 `wont_wake` when it would not start. It waits for that one start alone: one that falls back (past a save that would not restore, a snapshot that came up dead, or the container before it still running) answers `starting`, the start after it made by its alarm; follow the view (`GET`) to `awake`, or `wont_wake` |
| `POST /api/computers/{id}/sleep` | its owner | → the view once asleep, or awake with its `why` when its save failed; within the sum of its steps' bounds (`SLEEP_STEPS_MS`), at most 14 minutes |
| `POST /api/computers/{id}/restart` | its owner | `{generation?}` → the view once the restart is under way, its start owed to its alarm: `phase` `starting` (`generation` the start it restarted until that start is made). Running, it answers after its save (done or failed) and its stop; asleep or `wont_wake`, at once; going to sleep, at once with `sleeping` (that sleep is the restart's, its start owed at its end). The start is fresh from the image and its newest good save; follow the view (`GET`) to `awake` with a newer `generation`, or `wont_wake`. `generation` names the start the owner saw: one already restarted is not restarted again (the view as it is). At zero credit 402, a guest 403 |
| `POST /api/computers/{id}/notices/seen` | its owner | `{life}` → the view, that `went_back` notice told no more; a `life` past the newest, or 0, 400 |
| `POST /api/computers/{id}/notices/later` | its owner | `{version}` → the view, that update put off; not its next start's, or not 12 hex, 400 |
| `POST /api/computers/{id}/awake/stop` | its owner | `AwakeStop {agent, since}` → the view, that agent's awake hold asked at `since` ended (an `awake` notice's Stop): it sleeps as it would have with none. None held, or one asked since (an older notice's Stop), the view as it is |
| `PUT /api/computers/{id}/diagnose` | its owner | `{on}` → the view: `on`, its owner lets Finite diagnose it for a day from now (`diagnoseUntil`, `fragment_core::computer::DIAGNOSE_MS`), when its log lines may say what its agents did (each model call's agent, path, status and timing; a path or host reached, a credential's name, a file left out of a save, an error's words), never what was said (`fragment_core::diagnose`; its health, named by its id, is logged always); off, no call begun after says it (one under way does, as its answer begins). Its running start's intercepts are armed again with it; one that does not take it keeps the flag as it was, and the answer is an error |
| `PUT /api/computers/{id}/image` | its owner | `{image}` → the view: its next start's image; one the deployment lacks 400 |
| `PUT /api/computers/{id}/agents/{fragment}` | the owner of both | → the view: the agent fragment runs on it, its own key the agent's identity, an editor of its own fragment. Again, nothing changes. One on its person's computer may come to its own, then is taken off theirs (`DELETE`); 409 one on its own computer, or on the platform (take it off there first) |
| `DELETE /api/computers/{id}/agents/{fragment}` | the same | → the view: it signs nothing for the guest from now on. One gone or not on it: the view, unchanged |
| `PUT /api/computers/{id}/agents/{fragment}/accounts/{provider}` | its owner | `{account: "<id>" \| null, accounts?: ["<id>"] \| null}` → the view: the agent's default account (`account`; `null` follows the owner's chosen default, else oldest connected) and optional allowed subset (`accounts`). Omitting `accounts` or passing `accounts: null` clears any explicit subset (`account: null` allows every connected account; a non-null `account` keeps legacy single-account narrowing to that account). `account` not in `accounts` 400; an account not theirs 404; another provider or missing `account` 400 |
| `PUT /api/computers/{id}/agents/{fragment}/connections` | its owner | `{connections: [provider] \| null}` → the view: the providers the agent may have swapped in; `null` every one its owner has (decision 44). One not offered, or none named, 400 |
| `POST /api/computers/{id}/agents/{fragment}/door` | its owner | `{door, act: "link" \| "unlink" \| "adopt"}` → a ticket (An agent's doors). `door` a connector's id (else 400; `simplex` today); a link of one the deployment does not allow 403. Anyone else 404; an agent not on this computer 403 |
| `POST /api/computers/{id}/ports/{port}/ticket` | its owner | `{path?}` → `{url, expiresAt}`: a one-time link (two minutes) signing a browser in to the computer's origin, `<24 hex>--computer.<suffix>` (`/__ticket`, then `/p/<port><path>`). `path` (default `/`) starts with `/`, at most 512 visible characters, with no `//`, `#`, `\`, `.` or `..` segment, else 400 |

On a computer's origin `/__ticket?t=` redeemed by a top-level visit sets
`fragment_computer` (HttpOnly, SameSite=Lax), by a frame's navigation
`fragment_computer_frame` (`HttpOnly; Secure; SameSite=None;
Partitioned`); both `__Host-` over https, for 12 hours, naming its owner
only. Every answer there but a socket's upgrade carries `frame-ancestors
<platform>` and no `Service-Worker-Allowed`. No service worker is served
there: any `Service-Worker: script` request is 404 before `/__ticket` or a
port sees it, so no port's page registers one. Its cookies count as on a fragment's origin (Which cookies
count); a socket from any page but its own is 403.

A guest's request to a provider's host has its placeholders swapped
(docs/computers.md); the swap's refusals reach the guest as the
platform's, reaching no provider: 400 `invalid_request` (a malformed
placeholder, a provider not offered or in a place it does not take, more
than 4, or two agents' in one request), 403 `forbidden` (another host than
its provider's, a tag naming no agent here, an agent narrowed from it, an
operator key on a call its row denies or on a path that row can't read
plainly: docs/computers.md, "Calls an operator key never goes on"), 403
`not_connected`, or the ledger's 402 or 403. No shared key pauses: past
$5 of its agents' calls on them in an hour, then each doubling, its owner's
ledger tells them so (`spending`, docs/ledger.md, "Usage").

### An agent on the platform (decision 15)

An agent's host is one of its owner's computers or the platform
(`fragment_core::host`). While the deployment runs agents on the platform
(`platform_agents`, `FRAGMENT_PLATFORM_AGENTS=on`; otherwise these routes
are 404, as if they were none), an operator may put an agent of their own
there. It answers in a chat it is a member of: a record whose `to` names
it, else one that mentions its name or label, else, naming no agent, it
when it is the chat's first agent (`fragment_core::heard`, as the bridge
reads them). Its records are the chat-records contract's
(docs/chat-records.md): `turn.start`, its draft, its reply and `turn.end`,
each signed by its agent fragment as a computer's guest's are. Its tools
only read (`fragment_core::tools::agent`): the fragments it may, one's
status and the queries it may call there, a query, a file, a search
across fragments and a quote, each a call of this API through its
egress, whom it is for decided as a computer's agent's calls are
(`mandate::signs`: its owner, as an editor at most, or the asker whose
turn is open).

| method & path | who | body → answer |
| --- | --- | --- |
| `GET /api/platform/agents/{fragment}` | an operator, the agent fragment's owner | → `{agent, host: "platform", identity}` while it runs on the platform, else `{agent, host: null}`: the shell lists an operator's agents on the platform so, beside their computer's. Anyone else 403 |
| `PUT /api/platform/agents/{fragment}` | an operator, the agent fragment's owner | → `{agent, host: "platform", identity}`: it runs on the platform, its own key the agent's identity (`identity`, its npub), an editor of its own fragment. Again, the same. Anyone else 403; one running on a computer 409 (take it off there first) |
| `DELETE /api/platform/agents/{fragment}` | the same | → `{agent, host: null}`: it signs nothing for the platform from now on, and what its runtime object kept (its turns, its memory index) is deleted. One not on the platform: the same, nothing changed |

In a members-only chat its owner holds with just this agent, a turn the
owner's own message starts also offers `fragment-search-messages`. The
model decides whether to call it, and it takes only keywords (`q`), never
a person, a chat or a turn. The platform checks the asking post (the
owner's own, at that sequence and time) and the chat's current readers,
then searches the owner's existing personal index. When the asking post
has a verified `fragmentSubject` in the chat's search log, messages
linked to that life can also match after a rename, and the model sees
`sameFragment: true` on them; a different linked life is excluded, also
from neighboring context. Unlinked text stays keyword evidence. The
model receives snippets and times, including retained messages, without
source handles or access to the original chats.

The newest whole quotes that fit the tool's byte budget appear oldest
first, with a marker when older matches were left out. Spare bytes can
add `then`, the next message after a match in the same chat, which may be
unrelated: both must be consecutive in the chat and the search log and
share their recorded membership grant, so a gap, a rejoin or the asking
post stops it, and a message already among the matches is shown once.

No `for` delegation is added to personal search. An outside tool and a
personal lookup never run in the same turn: after a lookup only another
lookup may run. A turn that looked something up keeps its reply out of
the agent's memory for later turns. The runtime marks private drafts and
answers with `privateReply=1`, so the chat refuses them if it has since
been shared. A reply already posted is part of that chat's history like
any other message.

### An agent's awake hold (FIN-1198)

An agent keeps its computer awake for a job its turn leaves running
(docs/computers.md, "Awake holds"), from its computer's guest, as the
agent its `x-fragment-agent` names (`fragment awake`):

| method & path | body → answer |
| --- | --- |
| `POST /api/computer/awake` | `AwakeAsk {reason, forMs}` → `AwakeHeld {since, until}`: its hold, its end moved later if it held one, or `{alwaysOn: true}` (none kept). 400 a reason that is empty, over 120 characters or more than one line, or `forMs` outside 1 minute to 8 hours; 404 an agent not on this computer; 409 not awake, not asked from a turn (no keepalive open), or 16 holds kept |
| `DELETE /api/computer/awake` | → `AwakeHeld {}`: its hold ended, held or not; 404 an agent not on this computer |

### An agent's routines (decision 38)

An agent's routines are scheduled records on its own agent fragment's
`tasks` (Scheduled records), which it adds as its fragment's editor. Each
fire wakes its computer, and the bridge runs it as a turn in its chat, or,
naming none, in its owner's home (docs/chat-records.md).

### An agent's doors (decision 32)

A door is a way an agent's owner reaches it other than its chat: SimpleX,
run by its computer (docs/bridge.md, "SimpleX"), or a hosted door, a
connector fragment of its owner's (below). A door's id is a connector's
(`fragment_core::connectors::id_ok`), and the deployment's `connectors`
(`FRAGMENT_CONNECTORS`) say which may be opened, asked again at each
ticket, redemption, relayed record and hosted publish or fetch: a door the
deployment stops allowing is refused at once, and can still be unlinked.
What comes through one speaks for its owner, so only the owner opens one,
and the agent itself, whose tools act with its key, can neither open one
nor speak through one (`fragment_core::door`):

- **A ticket** starts a link, an unlink, or an adoption, made only by its
  owner (the route above). An adoption (`adopt`) is a link to the
  conversation their old finite.computer agent had with them, set aside
  from its move's stage (docs/bridge.md, "SimpleX"); it opens the door as
  a link does. The ticket is `{door, act, agent, computer, nonce, exp,
  sig}`, `sig` the agent fragment's key's BIP-340 signature of the SHA-256 of `fragment
  door ticket 1\n<door>\n<act>\n<agent>\n<computer>\n<nonce>\n<exp>`, for
  ten minutes. The computer's bridge checks it with that key and takes each
  once. An unlink's closes the door as it is made.
- **A link's or an adoption's ticket is redeemed once**, by the
  computer's guest: `POST /api/computer/door {agent, door, nonce, key}`
  (docs/computers.md) registers `key` (64 hex), the door's public key. Only
  the link or adoption ticket made last, within its ten minutes, is taken; anything else is 403. An agent
  has one such door: a link redeemed replaces the one open.
- **A relayed record** (`relayed` in its body: docs/chat-records.md, "A
  relayed message") `{via, for, agent, at, sig}` is taken only from an
  agent acting as itself for its owner (`for`), through the door its
  fragment (`agent`) holds open (`via`), `sig` the door key's BIP-340
  signature of the SHA-256 of `fragment door record
  1\n<via>\n<fragment>\n<channel>\n<post id>\n` followed by the body as
  canonical JSON (keys in order, no space) less `relayed.sig`, within ten
  minutes of `at` (ms), and only into a fragment its owner (`for`) owns:
  the signature names the fragment, not its life, and a deleted name is
  free at once (`door::lands_in_owners`). Anything else saying `relayed`
  is 403; an app's
  operation or job publishes none (400), but a hosted door's.
- **A hosted door** is a fragment made from a blessed connector template
  (`blessed::CONNECTORS`: `telegram`, templates/telegram; `simplex`,
  templates/simplex; `slack`, templates/slack) that has never
  run other code (another install unbinds it for good and removes its
  secrets, `door.unmade`). Only its owner
  edits or shares it: anyone else, an agent for its owner included, is at
  most a viewer there, an editor's role for anyone is 400, and its status
  shows an agent no share link. Only its owner, in person, binds it (`POST
  /api/f/{name}/door`, or `__door`), to an agent of theirs, which joins as
  a viewer. Bound and allowed, its app may publish records in its own
  channels whose `relayed` is exactly `{via: <door>, for: <owner>, agent}`,
  unsigned, and its jobs read that in `job.door`. While it is open, its
  members list says so on that agent's row (`door`: the door's id), and
  on no other: that is how the agent's bridge and the chat's page know
  which records relaying its owner came through its door
  (docs/chat-records.md). The binding is the connector's, so several
  connectors may each be a door of one agent; an unlink leaves the agent
  a viewer. Its bound agent, acting as itself, uploads the files its
  replies there carry (`PUT /api/f/{name}/blobs/{sha256}`: rule 5's one
  exception, `fragment_core::permit`), which its door sends on (a SimpleX
  door's through its door, Telegram's as a Bot API upload: `job.fetch`'s
  `blob` and `form`); it is a viewer there for all else. Its owner's
  files come in through either: kept as the connector's blobs
  (`job.fetch`'s `keep`) and named by the relayed record's
  `attachments`, as a file attached in the chat is. Its rules are
  cell/src/doors.rs's.
- **A SimpleX connector's door** (`simplex`) is the platform's SimpleX
  door of the connector's life (cell/door.mjs): named for its name and
  its npub's digits (`fragment_core::door::door_id`), as its repo is, so
  a name made again, by anyone, reaches a door of its own, never the
  earlier one's link. Its jobs reach it at
  `https://door.fragment.internal/<ask>` (`connect`, `state`, `link`,
  `unlink`, `reply`, `file/<sha256>`, `kept`), which the platform sends to that door alone, naming
  it and the connector (`x-fragment-door`, `x-fragment-connector`) over
  whatever the job set; any other fragment's fetch of that host fails its
  step unsent (`fragment_core::door::door_route`). `connect` gives the
  door the connector's inbox secret (`x-door-secret`, a `{{SECRET}}`
  filled at the egress); the door posts its owner's messages to the
  connector's inbox with it, as a webhook does, in order, each naming the
  door (the connector takes its own life's door's alone), holding at
  most 256 the inbox has not taken (past them its runner is refused and
  delivers again later). A link or unlink names the connector's number
  for it (`n`), and one older than the newest the door was asked is 409
  `overtaken`, so none acts after a newer one. A deployment that runs no doors (no `doors` in
  its config) answers `connect` 409 `no_doors` and keeps nothing.
  **Files** go both ways. Its owner's (a voice message, a photo, a file
  past what its runner carries: SimpleX's own bound) is received by its
  core and held by the door; the delivery names it (`file: {sha256, name,
  type, size}`) and the connector keeps it as one of its blobs (`GET
  file/<sha256>`, `keep`) for the record's `attachments`. A reply's
  (`reply {key, text, files}`, at most `FILES_PER_MESSAGE`) are each given
  to the door first (`PUT file/<sha256>`, the blob as its body) and sent
  after its text; a file the door does not hold is 409 `no_file`, and a
  door whose runner carries no files (a container started before it did)
  409 `no_files`, its connector then sending the text alone. The door
  holds at most 64 files, 1 GiB between them, every one counted, each a
  day since it was last given or used, but one a delivery its inbox has
  yet to take names (cell/door-rules.mjs `FILES_KEPT`), under its prefix.
  Each records who still uses it, each once: a delivery naming it until
  its connector says `kept {id}` (sent once the blob is stored, so a read
  cut off releases nothing), and a reply naming it (given with its key,
  `x-door-for`) until it is done. Past the bounds, files nothing uses make
  room, the oldest first; with none, a new one is 503 `files_full`, given
  again later, and its runner delivers a message whose file its door
  keeps refusing with a note once 3 minutes pass. Its core reaches SimpleX's
  file servers through the platform's XFTP relay (docs/computers.md).
  While it invites, the door's `state` has the invitation's QR code
  (`qr`: `{size, dark}`, its modules row by row, a `1` each dark one, of
  its short link where there is one), for its owner's setup page to draw
  (templates/simplex `site/setup.html`, which Settings opens).
  **Its door ends with it** (`/door/end`): its container with no last
  save, every file under its prefix in the bucket, and its object's
  storage. Its owner's unlink ends it before the binding goes (502, still
  bound, while it cannot); its deletion, a wipe's end of it, or other
  code installed records it for its alarm to end, retried as a delete's
  other parts are. Bound to another of its owner's agents, it stays.
  Unbound, its connector bound again connects a new door; deleted, wiped
  or running other code, its door never starts again, whatever connect
  comes late (one row of its object says so). An unlink re-reads its
  connector after the door ends, and one deleted or made again meanwhile
  is 409, nothing unlinked.

A SimpleX door's key and ticket live in the agent fragment's `meta`, and
go with it.

### An agent's home

Where an agent reaches its owner when no one asked:

- Its `agent.json`'s `home`: `"simplex"`, its SimpleX chat; absent or
  anything else, its own chat (`<label>-chat`). `"simplex"` with no SimpleX
  chat, or its link let go, is its own chat.
- **Its SimpleX chat** is its owner's chat labelled `<label>-simplex`,
  titled "SimpleX", the agent a member: the chat its SimpleX link mirrors,
  made by its computer as the link is first bound and kept through an
  unlink (docs/bridge.md, "SimpleX"). With no link on its computer, it is
  the chat bound as its SimpleX door (a connector its owner set up from
  Settings: An agent's doors), as the agent's own row of that chat's
  members says (`door`). Its computer reads the members of at most a few
  of its owner's chats it is in to find it, those labelled as its SimpleX
  chat first (images/bridge api.rs `door_candidates`), and Settings offers
  SimpleX as its home once either is there.
- A routine naming no chat runs in its home, read as it fires; its computer
  tells the agent where its home is at every turn (docs/computers.md).
- Its owner sets it in Settings, and through the SimpleX link page's
  ticket (The shell); an unlink sets it back. Each is written onto
  `agent.json` as it holds it, then deployed.

### A chat's records

A chat's `chat` and `work` records (turns, steps, replies, prompts, Stop)
are docs/chat-records.md's: the bridge writes them and the chat template
reads them.
