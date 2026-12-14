# Browser-bound Pipes connections

A connection's grant reaches WorkOS Pipes only through the browser that
asked for it. An authorization link that someone else finishes would put
their provider account in the asker's Pipes account, or the asker's in
theirs. So Fragment runs the authorization-code flow itself, with PKCE
(S256) and a confidential client, from the catalog row's
`connection_oauth`. A row without it refuses to connect; nothing falls
back to WorkOS's own authorize URL. The routes are docs/api.md's
(Connections); the rules are `fragment_core::connection_signin` and
`cell/src/registry/object/connection_signin.rs`.

- **Start** (`POST /api/connections/{provider}/authorize`) is a browser's
  signed in to the platform, never a signed key's. The registry keeps
  the state's hash, the sealed PKCE verifier, the platform session, the
  WorkOS subject, the provider and the row's configuration hash for ten
  minutes, and a host-only HttpOnly cookie (`fragment_connection`) binds
  them to that browser.
- **The callback**, on the platform's own host, requires that cookie
  (`auth::trip_bound`), the same live session, provider and unexpired
  attempt, and consumes the attempt before any exchange: another
  browser, person or session cannot use it, and a replay finds nothing.
  The session and subject are checked again before the import.
- **Tokens** go from the provider's token endpoint straight to Pipes'
  import for that subject: never to the browser, never kept by Fragment,
  never retried. An import whose outcome is unknown consumes the attempt;
  the person connects again. A grant whose answer names no `expires_in`
  (Salesforce's never does) is imported as expired, so Pipes refreshes it
  before its first use.
- **The OAuth client** must be the one the deployment's WorkOS
  integration uses, or Pipes cannot refresh. Its secret is a store
  secret (docs/secrets.md). It authenticates to the provider as its row
  says (`client_auth`, beside its `connection_oauth`; RFC 6749 §2.3.1):
  its id and secret in the code exchange's form (`"post"`, a row that
  names none), or in an HTTP Basic header and in no body (`"basic"`),
  which is what Zoom's, Airtable's, Xero's and Notion's token endpoints
  ask.
- **The account's label** is the email of the ID token answered beside
  the grant: read without its signature (it came from the token endpoint
  over TLS: OpenID Connect Core 3.1.3.7), its `aud` checked, an
  unverified email dropped, and shown to its person, never used for
  access.

## Branch Previews

A provider that requires an exact redirect URI can use one address for
all managed Branch Previews on `finite.build`. For Google, register
`https://branch-connections.finite.build/api/connections/google/callback`
once on the dev OAuth client used by the WorkOS Pipes integration. Keep
the client's existing redirects. Deploy the shared Worker from
`xtask/preview-oauth/wrangler.jsonc` in the dev account before enabling it.

Set `"preview_oauth": ["google"]` in a private dev config before the
first `preview up` in a fresh worktree containing the callback support.
An existing preview pins its config. `cargo xtask preview plan --config
<file>` lists the shared URLs without deploying anything. Omit the field
to keep direct callbacks. WorkOS login, own-key sign-ins and unlisted
connections continue to return directly to the branch.

The branch registers the original state through a private service binding.
The binding supplies its branch name. A Durable Object keeps that name,
provider and state for ten minutes. The provider sees an opaque ticket
as state and the same shared URI at authorization and exchange. On the
way back the Worker restores the original state and redirects only to
that branch's callback. It passes the code or a refusal through without
storing either. A second visit can repeat the redirect until expiry.
Only the initiating browser and live session can finish on the branch,
where the registry consumes the attempt once. The verifier, client
secret and tokens never go through the shared Worker.

## Install first

Some providers authorize no one in an account their app is not
installed in, and their authorization cannot install it. monday.com is
one: for an app in no marketplace, shared by its install link, its
`force_install_if_needed` screen offered no install (preview,
2026-12-02), and its staff say install and authorization are two
steps whose install link takes no return address. Such a row names
its install page (`connection_oauth.install`; monday's
`https://auth.monday.com/oauth2/authorize?response_type=install`), to
which the platform adds the client's id (`connection_signin::install_url`).
Settings links to it beside Connect, in a window of its own: an admin
installs the app there once, and anyone in that account then connects
in one press. Nothing comes back from it, so it starts no attempt and
binds nothing.

## Pipes' own binding

WorkOS Pipes binds an authorization to its session too, when asked
(https://workos.com/docs/pipes/securing-authorizations): an authorize
request (`POST /data-integrations/{slug}/authorize`) with a
`code_challenge` answers `completion: "finish_required"`, the person
returns to `return_to` with a one-time `connect_code`, and Pipes saves the
account only when the server sends that code and the verifier to
`POST /data-integrations/finish`. It is the guarantee this flow gives,
which came first: `08e6d07e3`, 2026-10-20; WorkOS's Node SDK gained
`finishConnection` on 2026-10-30 (workos/workos-node#1745).

Fragment keeps its own flow because a Pipes authorize request cannot
choose its scopes. Its body takes `account_display_name`, `user_id`,
`organization_id`, `connection_owner`, `return_to`, `code_challenge`,
`code_challenge_method`, `config`, `connection_intent` and
`connected_account_id`, and nothing for scopes
(https://workos.com/docs/reference/pipes/connected-account/get-authorize-url).
Scopes are the provider's configuration, with an override per
organization at the finest, so read only or read and write, picked as a
person connects ([Access](#access)), needs the authorization request to
be Fragment's. The import the flow ends with is WorkOS's documented one,
`POST /user_management/users/{user_id}/connected_accounts/{slug}`.

Revisit this when WorkOS lets an authorize request name its scopes.
Pipes' own binding could then replace this flow, the second copy of the
OAuth client's secret in the store, and a deploy's case of that secret
missing.

## Access

A person picks, as they connect, what their agents may do with the
account: read only, or read and write. A row's `connection_oauth.access`
names the scopes each asks for (`read.scopes`, `write.scopes`), and the
connect asks the provider for the picked one's alone (`POST …/authorize`
`{access}`, required: the platform never picks for them), so the provider
enforces it: a token of a read-only grant cannot write. Read and write
asks for at least one scope read only does not (the catalog refuses a row
otherwise), and that is how Settings tells a grant's access
(`connection_signin::access_of`): read only while every scope it holds,
but signing in, is one read only asks for, else read and write (a scope
the row no longer names, or one the provider added, is never taken for
reading), so it is said as the grant holds it, never as asked. A read-only account offers Allow changes (a reconnect asking for
read and write). Going back to read only is a disconnect, then a connect
as read only, which revokes the earlier write grant at the provider as
well. Google's row omits `include_granted_scopes=true` (FIN-1236), so
even when an earlier write grant remains unrevoked at Google, a
read-only connect asks for and grants only the read-only scopes.

Some providers' OAuth has no read-only scope: Salesforce's `api` is
everything its user may do through the API. Such a row names read and
write alone (`access.write`, no `read`): Settings offers one Connect and
says no access, and `POST …/authorize` refuses `read` (400). The platform
does not mimic a read only the provider lacks. What its agents may do is
the provider account's own permissions, so a person who wants them to do
less connects as an account that may do less: a dedicated user (a service
account) with only the permissions they mean to give. The row's note says
so.

## Partial grants

A person may untick permissions on the provider's consent screen. A
grant of anything beyond signing in connects with what it holds, and the
import records its scopes exactly; one of signing in alone
(`IDENTITY_SCOPES`) imports nothing (`?refused=no-scopes`). Settings names
what its access asks for that is missing, and a reconnect asks only for
the rest.

## Disconnecting

A disconnect revokes the grant at the provider where the row names
`revoke` (RFC 7009), then deletes the account at Pipes. A row whose
client authenticates with HTTP Basic sends that header with the
revocation too (Zoom's refuses one without it); any other sends the token
alone, as Google's, Linear's and Salesforce's take it. Before either,
the registry fences the account in one turn: attempts still pending end,
callbacks still exchanging import nothing, and one already importing
refuses the fence (429). The fence lasts (`connection_fences`) until a
later connect is known to have imported, so an import that lands late is
never taken for a connection. Google's revocation ends the Google
account's whole grant to the client, so it also ends another person's
connection of that same account.

## An account's own host

Where a row names an `account_host`, the import that makes an account
also hands Pipes the token answer's field the row names (`metadata`,
Salesforce's `instance_url`), when it is an https URL of a host under the
row's suffix; a grant naming none such is not imported (its calls there
would all be refused). WorkOS takes `metadata` on create alone, so a
connect where an account is already is never an update: the account is
deleted and made again, its host the new grant's. An update would keep
the earlier grant's host beside the new token: another org's, where the
person connected another. Such a row connects one account. The swap reads it back from Pipes'
credential (`/data-integrations/{slug}/credentials`) for each request to a
host under the suffix, and sends the token there only when the hosts are
the same (docs/computers.md, "An account's own host").

## Several accounts

Where a row's `accounts_max` is above 1, a person connects several
accounts at one provider, may nickname them and choose one as the
default (else oldest connected), and each agent may use all of them by
default or a subset the owner allows in Settings, with an optional
per-agent default. Fragment tells accounts apart by
the ID token's `sub`: a grant of an account already listed reauthorizes
it, never adds a second. One callback at a time decides at a person's
accounts at a provider. The lasting fence is the account's own; one
with no identifier can't be told from the person's others, so it leaves
none while they have others there, and the last of theirs fences the
provider whole (`fragment_core::connection_accounts::lasting`).
