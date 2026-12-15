# Secrets and encryption (FIN-590)

How secrets are kept, how data is encrypted in transit and at rest, and
how keys are rotated. The contract is docs/secrets.md; this page turns
it into answers and adds what it does not cover.

## Secret custody

Every secret has one home. The rule (docs/secrets.md, first paragraph)
is that a secret is never in git, a log, an answer, a page, a command
line or a channel record. The code holds to it as this page and
logging.md describe, with the exceptions they name (for example, job
fetch redaction catches a fixed set of spellings, not every encoding).

| Secret | Home | Who sets and rotates it |
|---|---|---|
| The deployment's own: the host secret, code.storage's org key, WorkOS's client id and API key, Stripe's keys, the Workers Observability read key, each model key, each operator key, each connection's OAuth client secret | Cloudflare Secrets Store, bound to the Worker by name | Paul, or the coordinating session, with `cargo xtask secret` (`xtask/src/secret.rs`); deleting one is Paul's |
| A branch deployment's own (the shared preview is one): its test secret (`FRAGMENT_TEST_SECRET`) and its own Stripe webhook endpoint's signing secret (`FRAGMENT_STRIPE_WEBHOOK`) | Worker secrets, which `cargo xtask deploy` uploads with the Worker (`xtask/src/deploy.rs`; `cell/src/config.rs`, `test_secret`; `cell/src/keys.rs`, `stripe_webhook_secret`) | the deploy: the test secret from its file, the webhook secret made anew with the branch's endpoint |
| A fragment's secret (an app's API key, a webhook key) | the fragment's Durable Object, sealed | its editors, who may set and list but never read one |
| A person's secrets for their agents, and their own keys (OpenRouter) | their Vault Durable Object, sealed | the person alone, never an agent |
| A person's nostr key | the Registry, sealed (decision 46), never in WorkOS | no one |
| A fragment's or agent's nostr key and push key | made and sealed in its Durable Object, opened only to sign | no one |
| A PKCE verifier for a sign-in under way | sealed in the Vault or the Registry, ten minutes | no one |
| A person's connections (Google) | WorkOS Pipes, which holds and refreshes the tokens | the person |
| Browser sessions | the Registry, as SHA-256 hashes; the tokens only in HttpOnly cookies | no one |
| CI's deploy credentials | GitHub environments `preview` and `production` | Paul |
| Files a deploy reads: the DNS token, a preview's test secret, xtask's Stripe key | files on the deploying machine, named by path in the config | Paul |
| An operator key (for a wipe) | a 0600 file on the operator's machine | its operator |

Source: docs/secrets.md, "Where each lives", "Files".

Key points for the questionnaire:

- **One reader.** `cell/src/keys.rs` is the one place a store secret is
  read. A binding whose secret is missing is an error. The one fallback
  to a Worker secret is a branch deployment's Stripe webhook secret,
  above; the test secret is read in `cell/src/config.rs`.
- **Values go in only through `cargo xtask secret set|gen`,** from a
  hidden prompt, stdin or a file read once, never `--value` on a command
  line. There is no `rm`.
- **Deploy configs hold names, never values.** The private
  finitecomputer/fragment-deploy repo holds store names and file paths
  (docs/secrets.md, "Files").
- **App code holds no key.** It runs in a loader isolate whose env the
  platform builds. A job's fetch names a secret as `{{NAME}}`; the
  platform fills it on the way out, over https, only toward the hosts
  the secret names (`fragment_core::secrets::may_fill`).
- **Agents get connections and operator keys as placeholders.** The
  egress swaps in the real credential on intercepted traffic toward the
  provider's hosts (docs/computers.md, "Connections and operator keys").
  The guest does hold some real credentials: a repo-scoped code.storage
  token for fifteen minutes, the local relay secret, and on the Claude
  Code runtime the person's Anthropic sign-in under `/data`
  (prompt-injection.md, "What credentials it holds").

## Encryption in transit

| Path | How | Source |
|---|---|---|
| Browser to `finite.chat` and `*.finite.place` | HTTPS at Cloudflare's edge. One wildcard certificate covers every fragment (R16). Session cookies are `__Host-`, HttpOnly. | decision 5, R16; HSTS and TLS minimum: http-headers.md (in progress), FIN-575, FIN-577 |
| CLI to the platform | HTTPS, each request NIP-98 signed | R15; `crates/nip98` |
| The cell to WorkOS, Stripe, code.storage, Google's token endpoint, model APIs | HTTPS from the Worker | `cell/src/keys.rs` (`confidential_request`); `cell/src/models.rs` |
| A computer's guest to a provider (Google, an operator key's vendor) | The guest's HTTPS is caught by the Computer DO's intercept, signed by Cloudflare's containers CA, which the image trusts; the intercept sends on over HTTPS. It catches HTTP to those hosts too and sends that over HTTPS. | docs/computers.md, "Environment", "The intercept" |
| A computer's guest to the platform (`api.fragment.internal`, `model.fragment.internal`) | plain HTTP from the guest, caught by the Computer DO's intercept inside Cloudflare's container runtime and not sent to the internet (`cell/intercepts.mjs`). The guest doesn't sign: the platform signs the request NIP-98 as the agent the `x-fragment-agent` header names, after the intercept, only for an agent that runs on that computer. Without the header, only the computer's own routes answer, and `GET /v1/models` answers with no agent named (`cell/src/computer.rs`, `egress_api`, `egress_model`) | docs/computers.md, "Environment" |
| A job's fetch with a filled secret | refused unless https | docs/secrets.md, "How code reaches a secret" |
| Web push | encrypted for the device (Web Push) | `cell/src/push.rs` |

## Encryption at rest

### What Finite seals itself

`crates/core/src/seal.rs`, through `cell/src/keys.rs`: AES-256-GCM under
a key derived (HKDF) from the host secret and a scope string. Most
scopes name the sealing Durable Object's class and id (`keys::scope`); a
person's own key is sealed for `person:<identity>` (`person_scope`).
Sealed with it: fragment secrets, Vault values, a person's key,
fragments' keys, PKCE verifiers.

The scope binds a sealed value to its owner cryptographically: a value
copied to another object's row doesn't open there under that object's
scope. It is not an execution boundary. `keys::open` takes the host
secret and a scope string, so any code of the Worker that names the
right scope can open a value. And objects hand plaintext on: the Vault
returns a secret's value to the cell for the computer's swap, an own
key's use and a move into a fragment (`cell/src/vault.rs`), and a
Secrets Store binding returns its value to the Worker code that reads
it.

Session tokens are stored as SHA-256 hashes, so a copy of the Registry
holds no usable session.

### What rests with providers

Finite does not add its own encryption to people's content (chats,
apps, files, an agent's memories; decision 30 says the same of brains).
That content rests encrypted only as each provider encrypts its storage.

| Store | What | Encryption at rest |
|---|---|---|
| Durable Objects' storage | members, channels (chats), app SQLite, Registry, Vault, Ledger | Cloudflare's (To confirm the exact statement to cite) |
| R2 | large files' bytes, exports, computers' saves of `/data` | Cloudflare's (To confirm) |
| Container snapshots | a sleeping computer's files | Cloudflare's (To confirm); no delete, expire within 30 days (docs/computers.md) |
| Workflows, Queues | job steps; deliveries | Cloudflare's (To confirm) |
| code.storage | every fragment's git, each agent's self | To confirm with code.storage |
| WorkOS Pipes | connection tokens (Google) | To confirm with WorkOS |
| Model providers | asked not to keep: each Workers AI call through AI Gateway sets `collectLog: false`, a deploy refuses the `default` gateway, and the example config asks OpenRouter for zero-data-retention endpoints on its slots. Production's config, the gateway's live settings and each provider's retention: to confirm | decision 23; `cell/src/models.rs`; `xtask/src/deploy.rs`; `deploy/example.jsonc`; privacy policy (OpenRouter) |

## Key rotation

From docs/secrets.md:

- **A store secret:** `cargo xtask secret set` it again; the cell's
  per-isolate cache picks it up within a minute, with no deploy; then
  revoke the old one at its vendor.
- **The host secret:** by name, never in place. Make a new one, name it
  `host_secret` and the old one `host_secret_previous`, deploy. Values
  sealed under the old one still open. `keys::open` hands back a value
  resealed under the new one, and it is stored only where the caller
  writes it back: the Vault, fragment secrets, push keys and fragments' own keys do
  (`cell/src/vault.rs`, `jobs.rs`, `push.rs`, `runs_on.rs`); a person's
  sealed key in the Registry (`person_keys`) is never resealed on read.
  While `host_secret_previous` is bound, placeholders' tags made under
  the old secret also stay valid (`keys::tag_keys`). So dropping the old
  secret needs every stored value resealed first, and nothing in the
  repo does that for `person_keys`; how to finish a rotation is to
  confirm before we promise one.
- **An operator key:** make a new one, list its npub, deploy, remove the
  old npub, deploy. A leaked one works until its npub is removed.
- **The preview test secret:** change the file and deploy the branch.
- **A person's connection:** the person disconnects and connects again.
  A disconnect tries to revoke the grant at the provider, best effort,
  and deletes the account at Pipes either way (README.md,
  "Disconnecting").

Keys rotate on events, not on a fixed schedule. A key is rotated at once
when it may have been exposed, when someone who could read it leaves,
and when a vendor reports a breach that touches it. Once a year the
security owner reviews every key and its age; the first review is still
to run. The host secret gets no promised rotation date until every value
sealed under it can be resealed ("Gaps").

## Gaps

- No application-level encryption of people's content beyond what the
  providers give.
- Provider encryption at rest is assumed, not yet cited.
- No step reseals the Registry's sealed person keys, so the host secret
  can't yet be fully rotated.

## To confirm

- Alex: the Cloudflare documentation or SOC 2 report to cite for
  encryption at rest of Durable Objects, R2, container snapshots,
  Workflows and Queues.
- Alex: code.storage's and WorkOS Pipes' encryption at rest, from their
  security pages or reports.
