# Secrets

Every secret has one home, and code holds a capability, never a key. A
secret is never in git, a log, an answer, a page, a command line or a
channel record, and is never printed. Rotating one means changing it in
its home; everything that uses it reads it from there.

## Where each lives

| Secret | Home | Set and rotated by |
|---|---|---|
| The deployment's own: the host secret, the code.storage org key, WorkOS's client id and API key, Stripe's restricted key and webhook secret, a read-only Workers Observability key (the operators' glance reads the account's Workers Logs with it: an account API token with Workers Observability Read and nothing else), the private homes' key (a nostr key, 64 hex, the admin signs its asks for a private agent with: its npub is the one each home's door trusts; docs/api.md, "A private agent"), each model slot's key on an OpenAI-compatible API, each operator key, each connection's OAuth client secret | the account's Cloudflare Secrets Store, bound to the platform Worker by name (below) | Paul, or the coordinating session, with `cargo xtask secret`; deleting one is Paul's alone |
| A fragment's secret (an app's API key, a webhook signing key) | the fragment's Durable Object, sealed | its editors (docs/api.md), who may set and list secrets but never read one; a connector's, its owner alone (`cell/src/doors.rs`), and removed when it installs other code (a fork: Paul, 2026-10-31) |
| A SimpleX connector's inbox secret, as its door delivers with it | the connector's door (cell/door.mjs), in its Durable Object's own storage, unsealed, as a webhook's sender holds one: given by the connector's `connect`, filled at the egress, never told back | its owner, setting the connector's `SIMPLEX_DOOR_SECRET` and connecting again |
| A person's own key for an `own` provider | their Vault, sealed (below; M16: a computer from before hands its own over once) | the person; one with a sign-in is exchanged by the platform and sealed at once, never pasted; revoking it is the person's, at the provider |
| A person's secret for their agents and apps (a token, a bot's, a Nostr key) | their Vault, a Durable Object of theirs, sealed (below) | the person alone, never an agent: `PUT /api/vault/{secret}` (docs/api.md, "A person's Vault"); or the platform's own code for them (`vault::put`: FIN-463's hand-off) |
| A sign-in under way (its PKCE verifier) | sealed in the person's Vault (an own key's; one begun before the move, in their computer) or the registry (a connection's), until used or ten minutes pass | no one |
| A fragment's nostr key (an agent's too) and its push key | made and sealed in the fragment's Durable Object, opened only to sign | no one |
| A person's connections (Google, …) | WorkOS Pipes, which holds and refreshes them; a computer's swap asks it for a short-lived token on each call (decision 22). On a self-hosted box (`FRAGMENT_CONNECTION_TOKENS=vault`), their Vault, sealed, refreshed by the platform as a swap asks (below, "Their connections, on a box") | the person (docs/pipes-browser-binding.md) |
| Browser sessions | the registry, as SHA-256 hashes; the tokens only in HttpOnly cookies | no one |
| The DNS token, a preview's test secret, the Stripe key xtask uses | files on the deploying machine, named by path in the config (Files, below) | Paul |
| An operator key (a wipe's) | a file on the operator's machine (below) | its operator |
| A self-hosted box's identity door: its own secret (it seals the door's state at the provider and derives each sign-in's PKCE verifier and nonce) and its client secret at the OpenID Connect provider | files on the box, owner-only (the door refuses one others may read), named by its config (docs/self-host.md, seam 4); the platform's client secret at the door stays in the node's secrets backend as `WORKOS_KEY`, and the door's config holds only its SHA-256 | the box's operator |

A computer's guest holds only placeholders (docs/computers.md). A
placeholder's tag is an HMAC of (computer, agent, provider) under a key
derived from the host secret and never stored, so one that leaks works
only from that computer's egress, toward that provider.

## How code reaches a secret

- **Sealed at rest** by `crates/core/src/seal.rs` through
  `cell/src/keys.rs`: AES-256-GCM under a key HKDF'd from the host secret
  and salted with the sealing Durable Object's class and id, so a value
  opens only where it was sealed.
- **`cell/src/keys.rs` is the one place a store secret is read**, through
  a per-isolate cache (`secrets_store::CACHE_MS_MAX`): a value set again
  is in use within a minute, with no deploy. A binding whose secret the
  store lacks is an error; nothing falls back to a Worker secret or
  variable.
  A self-hosted runtime (celld) binds them the same way and reads each
  from its node's secrets backend, OpenBao (docs/self-host.md, seam 12):
  the cell is the same on both.
- **App code holds no key.** It runs in a loader isolate whose env the
  platform builds (`js::app_env`), so it names no deployment secret. A
  job's `job.fetch` names a fragment secret as `{{NAME}}` in a header or
  in its URL's path or query, and the platform fills it as the request
  leaves, over https and only toward a host the secret names
  (`fragment_core::secrets::may_fill`). A value filled into a URL that
  would change its scheme, host, port, path segments or query parameters
  is not sent (`fill_url`). A failure's message and the answer name every
  value the fetch filled, a header's or the URL's, as its placeholder
  again, in each form a vendor writes one back in, character by
  character: as it is, its UTF-8 percent-encoded (either hex case, once or
  twice), JSON-escaped (`\u` past ASCII and surrogate pairs, a control
  character's short escape such as `\n`, also within JSON), as HTML character references; and in base64 for a value of 12
  bytes or more, itself in any of those forms (`redact`; #814). A value that comes back compressed, hashed or
  cut in pieces by the vendor is past what matching text can name. Its hosts are set only with
  its value, so an editor who cannot read a value cannot send it anywhere
  its setter did not mean. An editor sets one through the API (`fragment
  secret set`) or from the fragment's own page (`PUT __secrets/{KEY}`,
  the same contract over its session), so a connector's page takes a
  pasted token, and makes a webhook's secret in the browser, without
  either passing through app code or a model.
- **No deployment traces its fetches**: a Workers trace records each
  fetch's URL and query, which may carry a secret filled at the egress,
  so `cargo xtask deploy` pins `observability.traces` off beside its logs
  (#814).
- **Agents hold no key.** Model calls go through the platform's model
  route, which adds a deployment key toward that API alone; operator keys
  and connections are swapped in at the computer's egress. Each operator
  key is locked at its vendor (scopes and a spend limit where offered),
  and its catalog row's `deny` names the account-wide calls the vendor
  can't scope away, which the swap never sends it on (docs/computers.md,
  "Calls an operator key never goes on").

## A person's Vault

FIN-466: a person keeps secrets on the platform, and their agents and
apps use them without holding them. One `Vault` Durable Object a person,
named by their identity (cell/src/vault.rs), holds each by its name: its
value sealed for that object, the hosts it may go to, where it goes on an
agent's request, and the agents and apps that may use it (Paul,
2026-11-09: per agent; 2026-11-21, option B: a person's secrets live in
their Vault and never move, and an app's own stay with the app).

- **A value goes in and never comes out.** No answer, list, log, event or
  wipe report names one; the person who set it cannot read it back.
- **A value is what was pasted, its ends trimmed** (FIN-1144): the spaces
  and line ends at either end are dropped; the rest is plain ASCII's
  printing characters, with a space inside only where its place carries
  one as it is (a header, or a half of basic auth; never a query
  parameter). Anything else a paste brings (an invisible character a
  message app added, a space that isn't plain, a control character, a
  curly quote) is refused, never dropped, in words that name its kind and
  after which character it is, never the value: Settings → Secrets, the
  ask's card and `fragment vault set` show those words. A release from
  before places no value with a space, so Vault step 5 makes this one
  forward only (docs/MODEL.md, "Calls between releases").
- **Only its person says where a value goes** (`fragment_core::vault::check`):
  its hosts, place and agents, with its value or, set again with none,
  keeping the one held. A kept value keeps its kind: a Nostr key stays a
  signer and a token a fill, so a new secret, or one going between the
  two, needs a value. So a key handed off parked is pointed at its host
  with no one carrying it by hand. No hosts: parked, it fills nothing.
- **Only its person writes it**, from their session or their own key;
  their agents are refused every route. The CLI's `fragment vault
  set|list|rm` reads a value from a hidden prompt, or stdin, never argv or
  the environment, and never prints one; `set … --keep-value` reads none.
- **An agent uses one through its computer's swap**, as an own key: its
  view lists each secret bound to it with a host, as `fck_<name>_<tag>`
  toward its hosts, and the computer's egress catches those hosts (armed
  again as the view is read). For a request carrying one, the computer
  asks the Vault (`vault/fill`), which answers only for an agent the
  secret names, toward one of its hosts; the swap plans the request with
  that secret's row beside the catalog (`Catalog::with`). A request to
  those hosts carrying no placeholder goes on as it came, its own
  `Authorization` (a git remote's basic auth) untouched.
- **At most 8 hosts** (`fragment_core::vault::room`): a computer's egress
  takes 128 intercept entries, each host 2 (caught on HTTPS), so the
  platform's own, the catalog's (at most 43) and a Vault within its 8
  always fit at a start, with room for 8 more a running container gains
  (`fragment_core::computer::egress`). A secret that
  would send the Vault to a ninth distinct host is refused (400), with a
  value or without, in words that say so; a host another secret goes to
  costs nothing more. A catalog's host counts as any other, since a
  computer registers each Vault host as its own, so a deploy that changes
  the catalog never moves a Vault over its share. A Vault over the cap from
  before it is refused only a host it does not go to yet, so each secret
  may still be set again as it is, or narrowed.
- **An app uses one by the name its code fills** (FIN-615, PR 12): its
  person binds it to an app of theirs as `{app, key}` (`apps`; `fragment
  vault set … --app <fragment>=<KEY>`), and that app's `job.fetch` fills
  `{{KEY}}` with it where the app holds no secret of its own by that
  name. Its own comes first, so a team's or an org's app keeps its keys
  with no Vault of anyone's, and an app that holds its keys waits on no
  hop. Otherwise the app asks its owner's Vault (`vault/lent`), never
  another's, which answers only the one secret bound to that app as KEY
  (one secret binds an app's key: 409 for a second), toward one of its
  hosts, and the app checks its fetch against those hosts as against its
  own secret's; its answer and failures name the value as `{{KEY}}`, as
  for its own. A Nostr key is no app's (it signs, and never leaves).
  Whether a lend goes is `permit::may_use`'s (FIN-1277), the same for
  each thing an app is lent: it holds it for everyone its owner shares it
  with, through its own operations, whoever's run it is; it is lent
  nothing while its link or public opens it (a key is reach: FIN-352), nor
  once it was a connector that runs other code. Whoever edits the app's
  code can make it use the key toward its hosts (the binding is its
  owner's grant to that app), so the CLI says so where it binds one. An
  app's inbox-verification keys stay its own.
- **Connected accounts lent to apps** (FIN-1101): a Vault entry may name a
  connected account (`connection: {provider, account?}`) instead of a
  pasted value (`sealed = ""`, no token stored): a grant from that account
  to the apps it names, nothing more. Its provider's catalog row sets the
  allowed hosts and placements (`swap::AppPlan` behind `Plan::of`),
  `permit::may_use(Hand::App, What::Lent)` decides whether a run may use
  it, and `connections::lent_token` asks for the account's token on each
  fetch through `custody::access_token`, as a computer's swap does, with
  the response redacted. The account's own state decides the rest, as it
  does for agents: a disconnect stops it, and connecting the same account
  again (whatever its scopes) keeps every lend working. A single-account
  provider's lend is that provider's account, whichever the person
  connects; one of several names the account's id, and a disconnect of
  that account ends its lends, as it ends its nickname and default:
  connected again, it is a new account, lent to nothing until lent again.
- **A grant is its life's, not its name's** (FIN-678; Paul, 2026-12-01:
  what is bound to a fragment or agent is bound to its life, its npub).
  Its person names agents and apps by their fragments' names; as a secret
  is set or lent, the Vault asks each named fragment its life (the
  identity its agent acts as, else its npub: `LifeOf`) and keeps it in
  `lives` (`agents` and `apps` each their own, so a lend to an app never
  renews an agent's grant of the same name), null for a name no fragment
  holds then. Each use names the life asking: the computer an agent's
  identity, an app its npub (`fragment_core::vault::life_use`). A fragment
  deleted and made again under the name uses none of it until its person
  sets the secret again; it fails as one not granted (an agent's request
  403, an app's job "needs" the key). A grant from before lives were kept
  binds to the first life that uses it, the one holding the name (as the
  release before gave it), so no agent or app loses one; a delete marks
  each such grant to its name as the ended life's (`vault/ended`,
  `fragment_core::vault::ended`), so the name made again binds none. That
  mark is best effort, as the invites' forget is. The registry asks every
  person's Vault, once, to bind them all to the life holding each name
  (`vault/bind`), after which none is left to bind
  (docs/technical-debt-ledger.md). A job's fills and its
  send ask as the life its run began in, and a step whose life ended
  meanwhile keeps nothing.
- **A Nostr key signs, never leaves** (`place: {"sign": "nip98"}`): the
  Vault answers a fresh NIP-98 event over the request as it goes (its
  https URL, method and body's SHA-256) in `Authorization: Nostr …`, and
  such a request carries no other placeholder.
- **Echoes are hidden**: an answer to a request a Vault filled is read
  whole (text, at most 8 MiB) and each value it echoes named `{{name}}`,
  as a job's fetch names its own; one that streams as it is made (an event
  stream, newline-delimited JSON, audio, video, an image, octet-stream) is
  named as it streams, each value's own bytes. The operator's keys on the
  request are named first, in a pass of their own, so a value its person
  chose never cuts into one (`secrets::redact_passes`).
- **Their own keys are its too** (M16), each its own kind (Paul,
  2026-11-18): one per `own` provider of the catalog, used by every agent
  of theirs not narrowed from it, as before. Its person sets or removes
  one (`PUT`/`DELETE /api/connections/{provider}/key`, or a sign-in's
  finish, whose verifier the Vault keeps sealed ten minutes); a removal is
  kept as one. Their computer's swap asks the Vault for the key as each
  request goes, beside its ask of the agent's fragment, and the view lists
  which they hold. Neither asks a computer.
- **A computer from before the move hands its own keys over** once, at
  its owner's next read of it or of their connections, or its agent's
  next call through one (never a start, an exit, a takeover or its
  guest's request): it opens each, sends it to their Vault in one
  hop between the two, logs only providers and counts, and deletes it
  whether the Vault took it or not. The Vault takes one only where its
  person set or removed none since, so a key sent late, or again, never
  replaces what they said. One the Vault did not answer for stays owed. A
  sign-in begun on a computer before the move finishes from there.
- **A wipe empties it** with their ledger, and keeps the row that says so.
- **An old finite.computer agent's keys come in once** (FIN-463 F11;
  docs/migrations.md, "The secrets hand-off"): on its person's Yes, the
  move puts each into their Vault, bound to the new agent
  (`vault/handoff`), and keeps a receipt in the same turn, so a retry
  never puts back one they removed or moved since. A hand-off never
  takes the name of another agent's secret.
- **It never moves out** (Paul, 2026-11-21, option B; FIN-615, PR 13): a
  person's secret stays in their Vault, which lends it where it is used.
  No route copies a value out of it (`fromVault` is gone: a body naming
  it is 400).
- **Its person's word, never a page's**: a lend is asked from the
  platform's own pages (the shell's session on its own origin) or their
  own key, never from a fragment's page. A page runs its authors' code
  with its visitor's session, and an author may be the visitor's own
  agent, so a page's call says nothing of what they want. The Telegram
  connector's setup page asks Settings to lend its bot instead
  (`vault-lend`, frame-messages.js): Settings lends only the bot it
  offered that frame, to that connector, and the Vault keeps it.

### Their connections, on a box

FIN-883 (Paul, 2026-12-01: hosted keeps WorkOS Pipes; a self-hosted
deployment stores and refreshes its people's tokens itself, one connection
shape). A deployment that sets `FRAGMENT_CONNECTION_TOKENS=vault` (a
self-hosted box, whose sign-in is its identity door and which has no
Pipes) keeps each person's connections in their Vault
(cell/src/vault/held.rs; `fragment_core::held_connections`). Unset, or
`pipes`, is hosted's Pipes, and a Vault refuses every call of these.

- **Kept as own keys are**: each account's access and refresh tokens
  sealed for its person's Vault; its label, scopes and state, which
  settings shows, beside them. All of a provider's accounts are one key of
  the Vault's key-value storage (`held:<provider>`), as its asks are, so
  its schema has no step for them.
- **The same sign-in, the same swap**: the callback lands its grant in the
  Vault as it would at Pipes (the first account, another one, or one
  connected before; `held_connections::land`), and the computer's swap asks
  the Vault for a token where it would ask Pipes. Each answers in Pipes'
  shape, so the registry's fences, settings and the swap are the same code.
- **Refreshed as it is used**: an access token with five minutes left or
  less is refreshed at its row's token endpoint (RFC 6749 §6), its client
  authenticating as at the code's exchange, before the swap gets it. One
  refresh an account at a time: a swap that finds one under way waits for
  it. The new tokens are sealed and kept before one is answered, a rotated
  refresh token (Slack's) with them, and only onto the account as the
  refresh read it, so a reconnect or disconnect meanwhile stands. A
  provider that names no life (Salesforce's) is taken at 15 minutes.
- **Its failures**: `invalid_grant`, or Slack's words for a refresh token
  it will never take again, marks the account `needs_reauthorization`,
  which settings shows and the swap refuses, until its person connects it
  again. Any other failure marks nothing: a token still alive is used, and
  one past its life is refused, saying to try again. Nothing of a
  provider's answer is logged but its error's word.
- **A disconnect** revokes the grant with its refresh token where the row
  names `revoke` (a refresh token's revocation ends the grant), then
  deletes the account whatever the provider said.
- **A wipe** sets them aside in the Vault's own wipe (the ledger's step:
  `wiped-held:<provider>`, which no use reads), and its `connections` step
  ends each as hosted's ends one at Pipes (`wipe_connections::end_account`):
  its grant revoked with its refresh token where the row names `revoke`,
  then deleted; a failed revoke kept and tried again, given up after five
  calls over a day; one already refused by its provider deleted unrevoked.
- **Not yet**: a box that stops between a provider's answer to a refresh
  and its keeping loses a rotated refresh token: that account is
  connected again.

### An agent asks

An agent that needs a secret asks its person for it (`fragment vault ask
<name> --why "…" [--to <host>] [--replace]`; docs/api.md, "A person's
Vault"), the way T3 Code's secret prompt does: the agent never sees what
they give.

- **The card is the platform's.** The ask waits in the person's Vault and
  shows as one of their notices (`vault/notices`), in the band the shell
  draws above their chat, and at its own link on the platform
  (`SecretAsk.url`, `/vault/ask/{id}`): an agent chatting through Telegram
  or SimpleX asks with `--no-wait`, sends the link, and waits with
  `fragment vault wait <id>`. In Finite's own chat it sends no link: the
  card is already on the person's screen, and the link would only open
  the page they are on (FIN-1057). An agent asks once for every host the
  secret's API uses, and for another host later asks again by the same
  name, which is an Allow, never a second paste. A client that draws no
  field (iOS today) is sent that link (Open) in place of the field and the grant, so
  nothing is granted from a card that may hide what it grants. A chat, an
  app or a fork of either draws no part of the card, so no app code ever
  has the field.
- **The paste goes to the Vault alone**: from the shell's page to `POST
  /api/vault/asks/{id}`, sealed there in the same turn, never in a chat's
  records, a log or an answer. The page keeps it in its input only while
  that card shows (a card whose grant changed is a new, empty field), and
  empties it once posted.
- **Only the person asked answers**, from their own session; an agent,
  theirs or another's, is refused, and anyone else finds no ask.
- **A new secret, or one already kept.** For a new name (`held: "none"`)
  the card has the masked field, Save to Vault and Decline: Save to
  Vault makes the secret toward the hosts asked, for the asking agent
  alone. For a name the
  person keeps, it has the masked field, Allow, Replace and Decline, and
  says what an Allow adds (this agent, new hosts, and that its other
  agents could send there too): Allow keeps the sealed value and its
  place, and Replace (FIN-1144) does the same with the value pasted in
  place of the sealed one, so a person who saved a wrong key fixes it
  from the card, never only from Settings. An agent whose call its key's
  provider refused asks with `--replace`: its card leads with the field
  and Replace, beside Decline, and says that its other agents and apps get
  the new value too. A Replace is checked as a value's put is (the rule
  above); the agent hears it as a Save (`saved`), and its stand-in is the
  same. Each answer carries the secret's revision as the card showed it
  (`held`); one that changed since is refused (409), checked again after
  a seal. An ask is
  checked as its answer's write will be, and refused as the agent asks,
  in the same words, with no card drawn, when that write would be: a new
  secret in a Vault that keeps 64, an Allow or a Replace past a secret's
  own 8 hosts or 16 agents, or either taking the Vault past its 8 hosts
  (above: every distinct one, the catalog's too). No one is asked to answer what the
  write would refuse. So a refusal can tell an agent its person's Vault is
  full, or that it keeps a name: an ask reaches only the asking agent's
  own person's Vault, and their agents may see everything they have
  (decision 44), never a value. The person changes or removes a secret in
  Settings → Secrets, each change or removal made only onto the secret as
  its sheet shows it (`held`, 409 otherwise, and the sheet is drawn again
  from what the Vault holds), or with `fragment vault set|list|rm`. Such a
  change keeps each grant it leaves on the life it was given, and grants an
  agent it adds the life that agent holds now. An agent made again since
  shows as without access, and only its person turning it on again
  (`renew`) grants it as it is now. The CLI's set again grants each named
  fragment the life it holds now.
- **It grants the agent that asked, as it asked**: an answer gives the
  asking agent the life it asked as (its identity then), and every other
  agent and app the secret grants keeps its own life (FIN-678), so an
  Allow never renews a grant to a fragment made again since. An agent made
  again since it asked is another: its ask ends (409) and grants nothing.
- **It ends**: saved, declined, or after ten minutes unanswered (or asked
  again by the same agent for the same name). At most 8 wait on a person,
  and their Vault keeps at most 64, ended ones an hour.
- **Kept beside the Vault's tables, not in them**: each ask is a key of the
  Vault's own key-value storage (`ask:<id>`), so its schema has no step
  for asks. Whether it asks to replace is kept beside the ask, not in it,
  so a release from before reads it as an ask of its own (an Allow card). A release from before them never reads those keys and, rolled
  back to, serves the Vault as it was. A wipe deletes them with the rest;
  one by such a release leaves them, and the Vault, wiped, deletes them
  before anything reads it again.
  The agent's CLI then reads its computer's view, which arms the egress
  for the new hosts, and prints the stand-in (`fck_<name>_<tag>`).

## An org's Vault

FIN-1299: an org is an owner, so it keeps a Vault of its own. It is the
same `Vault` object and the same rules, named for the org
(`org:<org id>`, `fragment_core::vault::org_vault`). An org's id is never a
person's identity, and no later org takes it. Every row of either is one
`Secret`: a value it seals or a connected account it lends
(`connection`), and the grant list of who may use it (`agents`, `apps`,
`people`), checked by one `fragment_core::vault::check_for`. A person's
rows name their agents and apps. An org's rows name its people and seal
a pasted key. A connected account is its person's to lend to their own
apps, so an org's put of one is refused.

- **Its admins alone write it, in person** (`GET|PUT|DELETE
  /api/vault/org[/{secret}]`). They list, put and remove its secrets; an
  agent never does. The registry says at each call who is in the org and
  who admins it (`OrgVault`). A secret names no agents or apps. It names
  the org's people, each by their npub (`people`, at most 200). Its
  admin chooses them in Settings → Org → Keys. A put that names anyone
  without a row in the org (one who said yes) is refused (400). No one
  named yet is allowed. Each write names the org it is meant for
  (`?org=<id>`, the id its list came with): a page left open while its
  admin moved to another org is refused (409), and nothing lands in the
  other org's Vault. Settings draws the Keys only while the org its
  people were read from is the one its keys were.
- **A person it names, their agents use it**, as they use their own
  person's secrets: through their computer's swap, with the same
  stand-ins (`fck_<name>_<tag>`). The decider is the same one, `permit::may_use`
  for the owner's accounts. The grant is `fragment_core::vault::grants`:
  the person is named, so every agent of theirs may use it. As the
  computer asks for its agents' grants, it asks the registry which org
  its owner is in now. The egress then asks the person's Vault and that
  org's Vault side by side. Membership is asked at each use, never kept.
  A registry that does not answer is logged, and the org's secrets go
  unasked (refused) while the person's own still fill.
- **An agent's ask its org answers.** An agent's `fragment vault ask`
  for a name its person's org keeps, naming them and going every host
  asked (none asked: wherever it goes), is saved at once with no card
  (`vault::org_answers`), while every host their own Vault and the org's
  keys naming them go to fits in the 8 a computer catches (so each of
  their computers' views lists it, whatever its agents use). Its CLI
  then prints the stand-in from its computer's view, as after a card's
  Save, and with `--no-wait` sends them no link. One they keep themselves
  under the name, a Replace, a key that names them not, hosts past the 8,
  or a registry or Vault not answering leaves it to their card, as before.
- **A name both Vaults keep is the person's own.** Their own secret wins
  where it grants the agent, whatever host the request goes to; the
  org's fills only one their own does not grant (`vault::pick`). The
  view lists only the person's stand-in for that agent (`vault::beside`).
- **The org's hosts share the person's 8.** An org's Vault keeps its own
  8 hosts. A computer's view adds the org's secrets after the person's
  own only while the union stays within 8, since its egress catches a
  Vault's hosts within that share (`fragment_core::computer::egress`). A
  secret that would go past is left out of the view and logged, never
  failing a start.
- **What a person sees.** Settings → Secrets shows the org's secrets that
  name them, as "From <org>", with no value and nothing to change. Their
  agent's view marks its stand-in with the org's name
  (`AgentCredential::org`).
- **Every way out.** Rotate: a new value under the same name, and the
  next use takes it. Revoke: the admin lets a person go, or removes the
  secret. Leave: someone who leaves the org, or is removed from it, loses
  every secret of its at once, because the registry is asked at each use.
  An edit then lets their npub go. Org gone: once an org is dropped
  (`drop_if_empty`), the registry wipes its Vault as a person's is wiped
  (`wipe/end`). A wipe that fails is logged. The org is gone, and its
  id is never taken again, so nothing reaches what that Vault still
  seals.
- **Each person a change names, before or after, is told.** Their
  computers' guests read their view again (`computer::each_view_changed`).

## The Secrets Store

The deployment's config names each secret by its store name. `cargo
xtask deploy` binds it under a name fixed in `fragment_core::secrets_store`,
reads no value, and refuses before building when the store lacks one the
config names. The only Worker secrets a deploy uploads are a branch's
test secret and its own Stripe webhook secret (decision 58).

Values go in only through `cargo xtask secret set|gen|list`
(xtask/src/secret.rs): from wrangler's hidden prompt, standard input, or
a file read once, never `--value`. There is no `rm`: deleting a secret is
irreversible, and Paul's. Dev and the e2e bind the same names in
wrangler's local store, which devstack seeds.

**Rotating a key**: `secret set` it again, then revoke the old one at its
vendor once a minute has passed.

### Rotating the host secret

By name, never in place: every value at rest is sealed under it and the
store gives no value back, so `set` refuses the config's host secrets.
Make a new one (`cargo xtask secret gen fragment-host-secret-<date>`),
name it `host_secret` and the old one `host_secret_previous` in the
config, and deploy. Values sealed under the old one open, and are
resealed as they are read; placeholder tags under it still verify. Once
that has run its course, remove `host_secret_previous` and deploy again.

## Files

Three secrets are files named by path in a config, because xtask itself
uses them or the store would never give them back: `dns_token_file`,
`test_secret_file` (below), and `stripe.key_file` (xtask's Stripe calls).

CI's runners hold no files of their own. Each GitHub environment
(`preview`, `production`) holds `CLOUDFLARE_API_TOKEN` (also written as
the DNS token file), `DEPLOY_REPO_TOKEN` (read-only on
finitecomputer/fragment-deploy, whose configs hold names and paths,
never a value), `CLOUDFLARE_ACCOUNT_ID` (a secret so that logs mask it)
and the preview's `PREVIEW_TEST_SECRET`; production's also holds
`PREVIEW_REGISTRY_TOKEN` and `PREVIEW_ACCOUNT_ID` for copying an image
from the preview's registry. Paul sets them. Registry credentials the
image jobs mint are never printed.

## The test secret

A preview's test levers (docs/api.md, Test levers) exist only where a
test secret is. Its home is the config's `test_secret_file` (32 random
bytes or more), uploaded as the Worker secret `FRAGMENT_TEST_SECRET` on a
`--branch` deploy only: a deployment of its own refuses one at deploy and
honours none at run time. The hosted e2e sends it in
`x-fragment-test-secret` to the platform's host alone. It reaches only
e2e people (`<name>@e2e.test`) and `e2e-…` fragments, within a daily
limit; the levers that add a member or post as one act for e2e people
and their agents alone, on fragments e2e people own, so one that leaked
adds no real person anywhere and posts as no one real. Other fragment
levers check only the `e2e-` label, which is not reserved (docs/api.md,
Test levers). Rotate it by changing the
file and deploying the branch. Dropping the file from the config leaves
the Worker secret as it was: remove it with `wrangler secret delete
FRAGMENT_TEST_SECRET --name fragment-<branch>`.

## Operator keys (a wipe's)

The deployment lists operators' npubs (`operators`), never their
secrets. An operator's key is a file of 64 hex, 0600, that `fragment
operator key <file>` makes, read by path (`--key-file` or
`FRAGMENT_OPERATOR_KEY_FILE`). To rotate one, make a new one, list its
npub and deploy, then remove the old npub and deploy. A key that leaked
wipes anyone until its npub is removed.
