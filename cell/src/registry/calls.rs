//! The Registry's inner routes as types: each call's path, its body, and
//! its answer, defined once. The router and fragments ask with them
//! (`crate::ask_registry`), and the Registry decodes the same body and
//! answers the same type (`RegistryCell::route`), so the two ends agree at
//! compile time.

use std::collections::BTreeMap;

use fragment_proto::{Identity, IdentityKind, IdentityView, Role};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};

use crate::error::{CellError, CellResult};

/// A call to the Registry: `PATH` names its route, the implementing type is
/// its body, and `Answer` is what a 200 carries. A body is `Deserialize` as
/// the Registry decodes it (`RegistryCell::route`), but for a finished round
/// trip's (`Exchange`), which no one but `Exchange::of` makes: its route
/// decodes a type of its own.
pub(crate) trait Call: Serialize {
    const PATH: &'static str;
    type Answer: Serialize + DeserializeOwned;

    /// The asker's check of an answer, beyond its type: an identity's id
    /// is the registry's own form. The Registry made it, so a bad one is a
    /// host fault.
    fn checked(answer: Self::Answer) -> CellResult<Self::Answer> {
        Ok(answer)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(tag = "by", rename_all = "camelCase")]
pub(crate) enum AddressOf {
    Label { label: String },
    Fragment { fragment: String, npub: String },
}
impl Call for AddressOf {
    const PATH: &'static str = "/address/of";
    type Answer = Option<fragment_core::address::Address>;
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ClaimAddress {
    pub address: fragment_core::address::Address,
}
impl Call for ClaimAddress {
    const PATH: &'static str = "/address/claim";
    type Answer = fragment_core::address::Address;
}

/// Who asks the Registry to act, resolved in the same turn as the act:
/// one round trip, and a key revoked a moment before cannot act.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum By {
    /// The key that signed the request (64 hex; the router checked the
    /// signature): 401 when no one holds it, or it was revoked.
    Key(String),
    /// A platform session's token (a browser on the platform's pages): 401
    /// when it is not live.
    Session(String),
    /// An identity the platform already resolved (an agent made for its
    /// owner): 404 when there is none.
    Identity(String),
}

pub(crate) fn identity_checked(identity: Identity) -> CellResult<Identity> {
    if fragment_core::npub::is_identity(&identity.id) {
        Ok(identity)
    } else {
        Err(CellError::host(format!("the registry named a malformed identity {:?}", identity.id)))
    }
}

/// `POST /resolve`: the identity holding a key (401 unknown or revoked).
#[derive(Serialize, Deserialize)]
pub(crate) struct Resolve {
    pub key: String,
}

impl Call for Resolve {
    const PATH: &'static str = "/resolve";
    type Answer = Identity;
    fn checked(answer: Identity) -> CellResult<Identity> {
        identity_checked(answer)
    }
}

/// `POST /lookup`: whom an npub or a 64-hex key names (the identity it
/// is, or an active key's holder), or a verified email (its person).
#[derive(Serialize, Deserialize)]
pub(crate) struct Lookup {
    pub who: String,
}

impl Call for Lookup {
    const PATH: &'static str = "/lookup";
    type Answer = Identity;
    fn checked(answer: Identity) -> CellResult<Identity> {
        identity_checked(answer)
    }
}

/// `POST /invite`: a fragment shared with whoever signs in as `email`
/// (decisions 48 and 63): the invite kept against the email for its
/// person's yes, and mailed to it, counted in the sharer's day (429 past
/// `limits::INVITE_MAILS_DAILY_MAX`).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct InviteEmail {
    /// Lower case, one plain address (`fragment_core::mail::valid_address`).
    pub email: String,
    pub fragment: String,
    /// The person whose day it counts in (an agent's owner).
    pub sharer: String,
    pub role: Role,
    /// What the mail, and the invite's person's list of them, call the
    /// fragment: its title, or its label.
    pub title: String,
    pub expires_at: i64,
}

/// Answered, the invite waits on the email, and its mail went.
impl Call for InviteEmail {
    const PATH: &'static str = "/invite";
    type Answer = ();
}

/// `POST /agents`: an agent its owner vouches for (the key's proof was
/// checked by the router).
#[derive(Serialize, Deserialize)]
pub(crate) struct RegisterAgent {
    pub owner: By,
    pub key: String,
    /// The agent fragment it is made from (a computer's agent, whose key is
    /// its fragment's own), which names it: `None` for an agent of a CLI's.
    #[serde(default)]
    pub fragment: Option<String>,
}

impl Call for RegisterAgent {
    const PATH: &'static str = "/agents";
    type Answer = IdentityView;
}

/// `POST /agents/forget`: an agent fragment's life ended (its delete:
/// cell/src/ended.rs), so the registry names its agent by it no more. Only
/// that agent's row, and only while it names that fragment: a life made
/// again under the name has an agent of its own.
#[derive(Serialize, Deserialize)]
pub(crate) struct ForgetAgent {
    pub identity: String,
    pub fragment: String,
}

/// `ForgetAgent`'s answer: whether a row went (none: forgotten before).
#[derive(Serialize, Deserialize)]
pub(crate) struct AgentForgotten {
    pub forgot: bool,
}

impl Call for ForgetAgent {
    const PATH: &'static str = "/agents/forget";
    type Answer = AgentForgotten;
}

/// `POST /agents/of`: a person's agents whose fragments live, the first
/// made first (at most `AGENTS_PER_OWNER_MAX`): whose own computers are
/// theirs too (fragment_core::computer::computers_of).
#[derive(Serialize, Deserialize)]
pub(crate) struct AgentsOf {
    pub person: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Agents {
    pub agents: Vec<String>,
}

impl Call for AgentsOf {
    const PATH: &'static str = "/agents/of";
    type Answer = Agents;
}

/// `POST /held`: an agent held below its owner, or let go (`held: None`),
/// by its owner (decision 36).
#[derive(Serialize, Deserialize)]
pub(crate) struct Hold {
    pub agent: String,
    pub held: Option<fragment_proto::Role>,
    pub by: By,
}

impl Call for Hold {
    const PATH: &'static str = "/held";
    type Answer = IdentityView;
}

/// `POST /subject`: the subject a person first signed in as with
/// `issuer` (their WorkOS user, whose connections a computer swaps in), or
/// none.
#[derive(Serialize, Deserialize)]
pub(crate) struct SubjectOf {
    pub identity: String,
    pub issuer: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct SubjectAnswer {
    pub subject: Option<String>,
}

impl Call for SubjectOf {
    const PATH: &'static str = "/subject";
    type Answer = SubjectAnswer;
}

/// A key changed on an identity (`None`: the asker's own) by `by` (its
/// proof checked by the router).
#[derive(Serialize, Deserialize)]
pub(crate) struct KeyChange {
    pub identity: Option<String>,
    pub key: String,
    pub by: By,
}

/// `POST /keys`: add a key.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct AddKey(pub KeyChange);

impl Call for AddKey {
    const PATH: &'static str = "/keys";
    type Answer = IdentityView;
}

/// `POST /revoke`: revoke one.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct RevokeKey(pub KeyChange);

impl Call for RevokeKey {
    const PATH: &'static str = "/revoke";
    type Answer = IdentityView;
}

/// `POST /check`: whether `key` is one of `identity`'s active keys, asked
/// by the identity or one of its agents.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct CheckKey(pub KeyChange);

#[derive(Serialize, Deserialize)]
pub(crate) struct Active {
    pub active: bool,
}

impl Call for CheckKey {
    const PATH: &'static str = "/check";
    type Answer = Active;
}

/// `POST /view`: an identity (`None`: the asker's own), as it or its
/// owner sees it.
#[derive(Serialize, Deserialize)]
pub(crate) struct View {
    pub identity: Option<String>,
    pub by: By,
}

impl Call for View {
    const PATH: &'static str = "/view";
    type Answer = IdentityView;
}

/// `POST /picture/of`: a person's picture, if they set one.
#[derive(Serialize, Deserialize)]
pub(crate) struct PictureOf {
    pub identity: String,
}

/// A person's picture: its bytes are `pictures/<sha>` in BLOBS.
#[derive(Serialize, Deserialize)]
pub(crate) struct Picture {
    pub sha: String,
    pub mime: String,
}

impl Call for PictureOf {
    const PATH: &'static str = "/picture/of";
    type Answer = Option<Picture>;
}

/// `POST /profiles`: what a page shows of some identities, as a name
/// (the Registry answers at most 64 at once). A person's email is in it
/// only for those `emails_of` names: the members of the fragment that
/// asks, when its asker is a member too (docs/cloudflare-v1.md, decision
/// 48). The caller decides; the registry gives none unless named.
///
/// A person's own agents are never named to anyone else (Paul,
/// 2026-10-22: "I invite Skyler and his agents, not Skyler and his agent
/// Agent123"): they reach what the person does, acting for them (R17),
/// unnamed. An agent is named only as itself, a member.
#[derive(Serialize, Deserialize)]
pub(crate) struct Profiles {
    pub ids: Vec<String>,
    #[serde(default)]
    pub emails_of: Vec<String>,
}

/// A person's picture, and their email when the caller may show it; an
/// agent made from an agent fragment, its name (its label) and fragment,
/// and its face (title and picture), filled by the platform from that
/// fragment (share.rs `name_agents`), never by the registry.
#[derive(Serialize, Deserialize)]
pub(crate) struct Profile {
    pub kind: IdentityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// Where the picture is served, on the platform's origin.
    pub picture: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fragment: Option<String>,
    /// An agent's fragment's title (`XBT-2000`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ProfilesAnswer {
    /// By identity; one the registry does not hold is left out.
    pub profiles: BTreeMap<String, Profile>,
}

impl Call for Profiles {
    const PATH: &'static str = "/profiles";
    type Answer = ProfilesAnswer;
}

/// `POST /picture/set`: the asker's picture (its bytes already stored).
#[derive(Serialize, Deserialize)]
pub(crate) struct SetPicture {
    pub by: By,
    pub sha: String,
    pub mime: String,
}

impl Call for SetPicture {
    const PATH: &'static str = "/picture/set";
    type Answer = Picture;
}

// ------------------------------------------------------------- wipes

/// `POST /wipe/look`: whom a wipe names (an email, or an identity) and
/// what the registry holds of them; it changes nothing (docs/api.md,
/// Operators). A person never wiped whom nothing names is 404; an agent
/// is 400 (it is wiped with its owner).
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeLook {
    pub person: String,
}

/// A picture a wiped person set, and whether another identity set the
/// same bytes (`pictures/<sha>` is theirs too, and stays).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct WipePicture {
    pub sha: String,
    pub shared: bool,
}

/// What the registry holds of a person a wipe names, and how far a wipe of
/// them has got (`done`, of `fragment_core::wipe::STEPS`; `None`: no wipe
/// began). A wiped person's answer holds nothing but their agents' ids
/// (each list and ledger of theirs a wipe checks again) and `done`.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeFacts {
    pub identity: String,
    /// Their latest sign-in's email, while they have a sign-in.
    pub email: Option<String>,
    pub agents: Vec<String>,
    /// The agent fragments their agents were made from.
    pub agent_fragments: Vec<String>,
    pub sign_ins: u64,
    pub keys: u64,
    pub sessions: u64,
    pub pictures: Vec<WipePicture>,
    pub done: Option<u32>,
    /// The orgs its `billing` step settles (their own, and any whose
    /// subscription their card pays), and what it does to each.
    pub orgs: Vec<fragment_proto::wipe::OrgFound>,
}

impl Call for WipeLook {
    const PATH: &'static str = "/wipe/look";
    type Answer = WipeFacts;
}

/// `POST /wipe/begin`: a wipe of `identity` begins (or goes on): the
/// person is locked (no sign-in, no agent made, no key or session works),
/// their and their agents' sessions and keys end
/// at once. Again, it changes nothing more. `by` is the operator, for the
/// record.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeBegin {
    pub identity: String,
    pub by: String,
}

impl Call for WipeBegin {
    const PATH: &'static str = "/wipe/begin";
    type Answer = WipeFacts;
}

/// `POST /wipe/step`: a step of a wipe is done (`fragment_core::wipe::Step`,
/// by name); the last, `registry`, deletes the registry's rows of the person
/// and their agents in the same turn. Answers how many steps are done.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeStep {
    pub identity: String,
    pub step: fragment_core::wipe::Step,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WipeDone {
    pub done: u32,
}

impl Call for WipeStep {
    const PATH: &'static str = "/wipe/step";
    type Answer = WipeDone;
}

/// `POST /wipe/billing`: the `billing` step of a wipe of `identity`, as far
/// as one call goes (registry/wipe.rs `wipe_billing`): done once Stripe has
/// what each org it settled asks; `note` says what it did, or waits for.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeBilling {
    pub identity: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WipeBilled {
    pub done: bool,
    /// The orgs it settled.
    pub orgs: u64,
    pub note: Option<String>,
}

impl Call for WipeBilling {
    const PATH: &'static str = "/wipe/billing";
    type Answer = WipeBilled;
}

/// `POST /wipe/connections`: the `connections` step of a wipe of
/// `identity` may act (registry/wipe.rs `wipe_connections`): in one turn,
/// its wipe stands before that step (`wipe_connections::may_end`), every
/// connection of the catalog fenced for their WorkOS user (refused, 429,
/// while an import of theirs is under way), and their WorkOS user (none:
/// they have no connection) with what each account's revokes failed so
/// far. The step asks it before it lists their accounts at Pipes and
/// again after, and acts only on a list made between the two.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeConnections {
    pub identity: String,
    pub issuer: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WipeConnectionsFenced {
    pub subject: Option<String>,
    pub failures: Vec<WipeRevokeFailures>,
}

/// What a wipe's earlier calls kept of an account (`wipe_revokes`): its
/// failed revokes, and how its revoke ended (`wipe_connections::Ended::code`).
#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct WipeRevokeFailures {
    pub provider: String,
    pub account: String,
    pub tries: u32,
    pub first_ms: i64,
    #[serde(default)]
    pub ended: i64,
}

impl Call for WipeConnections {
    const PATH: &'static str = "/wipe/connections";
    type Answer = WipeConnectionsFenced;
}

/// `POST /wipe/revoke-noted`: in this call of a wipe's `connections`
/// step, an account's revoke failed (`ended` none: counted, the first's
/// time kept), or ended so (`wipe_connections::Ended::code`, 1 or 2: kept
/// until its delete), while the wipe stands at that step. Answers what is
/// kept of it.
#[derive(Serialize, Deserialize)]
pub(crate) struct WipeRevokeNoted {
    pub identity: String,
    pub provider: String,
    pub account: String,
    #[serde(default)]
    pub ended: Option<i64>,
}

impl Call for WipeRevokeNoted {
    const PATH: &'static str = "/wipe/revoke-noted";
    type Answer = WipeRevokeFailures;
}

/// `POST /test`: the levers of a fleet with a test secret
/// (`FRAGMENT_TEST_SECRET`; cell/src/levers.rs).
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum TestHook {
    /// Answer 503 to everything else (`true`), or answer again.
    Down(bool),
    /// Answer 503 to the next `times` calls to one path (at most
    /// `TEST_DOWN_FOR_MAX`; 0 answers them again), as `Down` does: a test
    /// fails one call a request makes, and the rest go on.
    DownFor(DownFor),
    /// Answer the next `times` calls to one path (at most
    /// `TEST_DOWN_FOR_MAX`; 0 answers them again) as an object of another
    /// release (`SKEWED`) would: each refused, 503 `deploying`, before it is
    /// read, by the check every call meets (`routed::refused`), so a test
    /// sees what a deploy going out does to that call, and that its caller
    /// asks again.
    SkewFor(SkewFor),
    /// How many calls the Registry has had since it started, and how many
    /// it refused for their release (`{calls: null}` → `{calls, skewed}`):
    /// a test counts a request's round trips by the difference.
    Calls,
    /// The next `times` wipes' registry steps fail just after their orgs'
    /// content is written (at most `TEST_DOWN_FOR_MAX`; 0 ends it): a test
    /// runs one again and sees it change nothing twice.
    FailWipeRows(u32),
    /// The next call waits this many milliseconds (at most
    /// `TEST_HOLD_MAX_MS`) before it is answered: a test lets other
    /// requests run while a fragment waits on the Registry.
    Hold(u32),
    Signins(SigninsHook),
    /// An e2e person (`<name>@e2e.test`, the e2e issuer) signed in: a new
    /// platform session, and the person made the first time
    /// (`E2eSignedIn`); on a branch, within the day's caps.
    E2eSignIn(E2eSignIn),
    /// The e2e people, by identity, a page at a time (`E2ePeopleAnswer`).
    E2ePeople(E2ePeople),
    /// Whether an identity is an e2e person (`{e2e}`): a branch's ledger
    /// levers reach no one else.
    E2eIs(String),
    /// The steps its schema holds (schema.rs `view`), answered by a
    /// registry that refuses its schema too.
    Schema,
    /// When each comped seat held by, or offered to, this email ends by
    /// itself (`{ends}`, each null when it never does), which no route
    /// shows.
    CompEnds(String),
    /// Whether the sweep asking every person's Vault to bind its grants
    /// from before lives is still under way (`{sweeping}`, registry/
    /// vaults.rs); a place (an npub, or any text that sorts among them)
    /// sets it going again from there, its next run now.
    VaultBinds(Option<String>),
}

/// `TestHook::E2eSignIn`: who, and the paid calls they are lent (the
/// day's count on a branch).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct E2eSignIn {
    pub email: String,
    pub paid_calls: u64,
}

/// `TestHook::E2eSignIn`'s answer.
#[derive(Serialize, Deserialize)]
pub(crate) struct E2eSignedIn {
    pub token: String,
    pub identity: String,
    pub created: bool,
}

/// `TestHook::E2ePeople`: the page after `after` (an identity), or the first.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct E2ePeople {
    #[serde(default)]
    pub after: Option<String>,
}

/// One e2e person, as the sweep finds them.
#[cfg(feature = "registry")]
#[derive(Serialize, Deserialize)]
pub(crate) struct E2ePerson {
    pub identity: String,
    pub email: String,
}

/// A page of e2e people (at most `E2E_PEOPLE_PAGE`), and the identity to
/// ask after for the next (`None`: this was the last).
#[cfg(feature = "registry")]
#[derive(Serialize, Deserialize)]
pub(crate) struct E2ePeopleAnswer {
    pub people: Vec<E2ePerson>,
    pub next: Option<String>,
}

/// The e2e people one page lists.
#[cfg(feature = "registry")]
pub(crate) const E2E_PEOPLE_PAGE: u32 = 100;

/// The longest `TestHook::Hold`.
#[cfg(feature = "registry")]
pub(crate) const TEST_HOLD_MAX_MS: u32 = 10_000;

/// `TestHook::DownFor`: which call (a `Call`'s path), and how many times.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DownFor {
    pub path: String,
    pub times: u32,
}

/// The most calls one `TestHook::DownFor` fails (or `SkewFor` refuses).
#[cfg(feature = "registry")]
pub(crate) const TEST_DOWN_FOR_MAX: u32 = 100;

/// The release `TestHook::SkewFor` answers its calls as: no deploy's
/// (`FRAGMENT_DEPLOY_ID` is a commit, or `dev`).
#[cfg(feature = "registry")]
pub(crate) const SKEWED: &str = "another-release-a-test-hook";

/// `TestHook::SkewFor`: which call (a `Call`'s path), and how many times.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct SkewFor {
    pub path: String,
    pub times: u32,
}

/// The controls over sign-in's rows.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SigninsHook {
    /// How many rows each table holds.
    Count,
    /// Every pending sign-in and unspent redemption expires now (sessions stay).
    Expire,
    /// The sweep runs now.
    Sweep,
    /// The session this token names expires now (its row stays for the
    /// sweep; a platform session's site sessions end with it).
    ExpireSession(String),
    /// Expire just this local test's connection attempt (its nonce).
    ExpireConnection(String),
    /// This MCP client's token (access or refresh) expires now; its
    /// connection's others stay (registry/object/oauth.rs).
    ExpireToken(String),
    /// This local test's connection attempt (its nonce) expires `ms` from
    /// now: a callback taking it before then finds it past its time later.
    ExpireConnectionIn { state: String, ms: i64 },
    /// Lift the fence of the account an email signed in with, at a
    /// provider, as a connect known to import does (a test connects a row
    /// with no `connection_oauth` through the WorkOS fake, never a callback).
    UnfenceConnection { email: String, provider: String },
    /// Every connect import whose outcome was unknown is let go, as its
    /// while running out (`connection_accounts::Deciding`).
    ForgetUncertainImports,
    /// This fragment's site sessions, redemptions and yeses name no life,
    /// as rows from before lives were kept do (docs/technical-debt-ledger.md,
    /// "Sign-in rows from before lives were kept").
    AsBeforeLives(String),
}

#[cfg(feature = "registry")]
#[derive(Serialize, Deserialize)]
pub(crate) struct SigninCounts {
    pub logins: u64,
    pub redemptions: u64,
    pub sessions: u64,
    /// CLI codes waiting to be typed, and the people with wrong ones counted.
    pub cli_codes: u64,
    pub cli_misses: u64,
    /// Site sessions, redemptions and yeses that name no life yet.
    pub unbound: u64,
}

impl Call for TestHook {
    const PATH: &'static str = "/test";
    /// The hook's setting, `{down}`, `{downFor}`, `{skewFor}`, `{calls, skewed}`, or `{hold}`, or `SigninCounts`.
    type Answer = serde_json::Value;
}

// ------------------------------------------------------------- sign-in

/// `POST /connection/begin`: a connect of `provider` from this session,
/// for what its body asked (`connection_accounts::Intent`: another of
/// several accounts, or one again) and with the access its person picked,
/// which its pending row keeps.
#[derive(Serialize, Deserialize)]
pub(crate) struct BeginConnection {
    pub session: String,
    pub provider: String,
    pub intent: fragment_core::connection_accounts::Intent,
    pub access: fragment_proto::computer::ConnectionAccess,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ConnectionBegun {
    pub state: String,
    pub challenge: String,
}

impl Call for BeginConnection {
    const PATH: &'static str = "/connection/begin";
    type Answer = ConnectionBegun;
}

/// Only a callback proved to belong to this browser can request an exchange.
#[derive(Serialize)]
pub(crate) struct FinishConnection {
    state: String,
    session: String,
    provider: String,
    code: Option<String>,
}

impl FinishConnection {
    pub(crate) fn of(bound: crate::auth::Bound, session: String, provider: String, code: Option<String>) -> Self {
        assert_eq!(bound.trip(), fragment_core::roundtrip::Trip::Connection);
        Self { state: bound.state().into(), session, provider, code }
    }
}

#[cfg(feature = "registry")]
#[derive(Deserialize)]
pub(in crate::registry) struct FinishConnectionIn {
    pub state: String,
    pub session: String,
    pub provider: String,
    pub code: Option<String>,
}

/// How a callback's attempt ended. `NoScopes`: the provider granted
/// nothing its row asks for beyond signing in (`connection_signin::
/// Refused::NoScopes`), and nothing was imported. `OneAccount` and
/// `AccountLimit`: another of several accounts, refused (Pipes connects one
/// a person for now; the row's `accounts_max`, or Pipes' limit, reached),
/// and nothing was imported. `Finishing`: of several accounts, an earlier
/// connect of theirs there may still land (its outcome unknown), or
/// another decided too long, and nothing was imported.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) enum ConnectionFinished { Connected, NotUnderWay, Declined, CodeRefused, NoScopes, OneAccount, AccountLimit, Finishing, Failed }

impl Call for FinishConnection {
    const PATH: &'static str = "/connection/finish";
    type Answer = ConnectionFinished;
}

/// `POST /connection/fence`: a person's connection to `provider` about to
/// be disconnected, fenced in one turn (`fragment_core::connection_signin::
/// Finishing`): every attempt at it still pending ended, and each callback
/// still exchanging cancelled, so none begun before the disconnect imports
/// after it. 429 while a callback imports into it (nothing ended: the
/// disconnect is asked again). Answers their WorkOS user, whose account the
/// disconnect then deletes (none: no account, and nothing was under way).
/// `lasting` is what stays fenced after (`connection_accounts::lasting`):
/// the provider whole, as with one account, or of several, the one the
/// disconnect takes away, or nothing. `account`, of several, is the Pipes
/// id it takes away, recorded whatever stays fenced
/// (`connection_signin::DISCONNECTING`).
#[derive(Serialize, Deserialize)]
pub(crate) struct FenceConnection {
    pub identity: String,
    pub issuer: String,
    pub provider: String,
    pub lasting: fragment_core::connection_accounts::Lasting,
    pub account: Option<String>,
}

/// `POST /connection/disconnected`: whether a person disconnected their
/// account `account` (its Pipes id) at `provider`, as a disconnect of it
/// asked again, once Pipes deleted it, asks: only theirs is ever found.
#[derive(Serialize, Deserialize)]
pub(crate) struct Disconnected {
    pub identity: String,
    pub issuer: String,
    pub provider: String,
    pub account: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct WasDisconnected {
    pub disconnected: bool,
}

impl Call for Disconnected {
    const PATH: &'static str = "/connection/disconnected";
    type Answer = WasDisconnected;
}

/// `POST /connection/auth`: resolves a person's WorkOS subject together with
/// whether a provider/account stands fenced, its most recent disconnect or
/// unverified replacement timestamp, and whether an uncertain import is held.
#[derive(Serialize, Deserialize)]
pub(crate) struct ConnectionAuth {
    pub identity: String,
    pub issuer: String,
    pub provider: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub identifier: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ConnectionAuthAnswer {
    pub subject: Option<String>,
    pub fenced: bool,
    pub disconnected_at: Option<i64>,
    pub importing: bool,
}

impl Call for ConnectionAuth {
    const PATH: &'static str = "/connection/auth";
    type Answer = ConnectionAuthAnswer;
}

impl Call for FenceConnection {
    const PATH: &'static str = "/connection/fence";
    type Answer = SubjectAnswer;
}

/// `POST /connection/fenced`: the providers a WorkOS user's account stands
/// fenced at (`fragment_core::connection_signin::FENCE`), which no read or
/// swap takes Pipes' word for until a connect is known to import again.
#[derive(Serialize, Deserialize)]
pub(crate) struct ConnectionFences {
    pub issuer: String,
    pub subject: String,
}

/// The providers fenced whole, each account fenced alone, and owner-chosen
/// account preferences (nicknames and per-provider defaults).
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct FencedProviders {
    pub providers: Vec<String>,
    pub accounts: Vec<FencedAccount>,
    #[serde(default)]
    pub nicknames: Vec<AccountNickname>,
    #[serde(default)]
    pub defaults: Vec<ProviderDefault>,
}

/// One account a disconnect fenced: its provider, and its identifier.
#[derive(Serialize, Deserialize)]
pub(crate) struct FencedAccount {
    pub provider: String,
    pub identifier: String,
}

/// An owner-chosen nickname for one of their connected accounts.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct AccountNickname {
    pub provider: String,
    pub account: String,
    pub nickname: String,
}

/// An owner-chosen default account id for a multi-account provider.
#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct ProviderDefault {
    pub provider: String,
    pub account: String,
}

/// How an account's nickname changes on `SetConnectionAccountPref`.
#[derive(Serialize, Deserialize)]
#[serde(tag = "op", content = "value", rename_all = "snake_case")]
pub(crate) enum NicknameOp {
    Keep,
    Set(String),
    Clear,
}

/// `POST /connection/account-pref`: set or clear an owner-chosen nickname
/// and/or default account for one of their connected accounts at `provider`.
#[derive(Serialize, Deserialize)]
pub(crate) struct SetConnectionAccountPref {
    pub issuer: String,
    pub subject: String,
    pub provider: String,
    pub account: String,
    pub nickname: NicknameOp,
    pub default: Option<bool>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct OkAnswer {
    pub ok: bool,
}

impl Call for SetConnectionAccountPref {
    const PATH: &'static str = "/connection/account-pref";
    type Answer = OkAnswer;
}

impl Call for ConnectionFences {
    const PATH: &'static str = "/connection/fenced";
    type Answer = FencedProviders;
}

/// `POST /login/begin`: a sign-in starts.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Begin {
    pub return_to: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Began {
    pub state: String,
}

impl Call for Begin {
    const PATH: &'static str = "/login/begin";
    type Answer = Began;
}

/// `POST /login/exchange`: WorkOS's code, exchanged through KEYS, and the
/// sign-in finished (`switching`: one `/auth/switch` began, to use another
/// account). It is a finished round trip, so the router makes one only
/// with `of`, from the `Bound` of the browser that began it: its fields
/// are private and it is not `Deserialize` (the Registry decodes the same
/// body as an `ExchangeIn`, which is its own).
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Exchange {
    state: String,
    code: String,
    client_id: String,
    issuer: String,
    switching: bool,
}

impl Exchange {
    /// The exchange of a sign-in's (or a switch's) code, coming back to
    /// the browser that began it: the only way to make one.
    pub(crate) fn of(bound: crate::auth::Bound, code: String, client_id: String, issuer: String) -> Exchange {
        use fragment_core::roundtrip::Trip;
        assert!(matches!(bound.trip(), Trip::SignIn | Trip::Switch), "a WorkOS code finishes a sign-in or a switch");
        Exchange { state: bound.state().to_string(), code, client_id, issuer, switching: bound.trip() == Trip::Switch }
    }
}

/// `Exchange`'s body as the Registry decodes it.
#[cfg(feature = "registry")]
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub(in crate::registry) struct ExchangeIn {
    pub(in crate::registry) state: String,
    pub(in crate::registry) code: String,
    pub(in crate::registry) client_id: String,
    pub(in crate::registry) issuer: String,
    pub(in crate::registry) switching: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
pub(crate) enum Exchanged {
    /// Someone signed in: the platform session's token, and where the
    /// browser goes back to.
    SignedIn { token: String, return_to: String },
    /// A switch WorkOS answered from the session it already held in the
    /// browser, which no one signed in to during it: that session's id, to
    /// end at WorkOS. No one is signed in here.
    Held { workos_sid: String },
}

impl Call for Exchange {
    const PATH: &'static str = "/login/exchange";
    type Answer = Exchanged;
}

/// `POST /session`: the identity a live session names (401 when it is
/// not live): the platform's (`fragment` none) or one fragment's (or one
/// share sheet's: `sheet`), a frame's (`frame`: made in a frame, for the
/// page that framed it) or a top-level one. A token of the other kind is
/// not live.
#[derive(Serialize, Deserialize)]
pub(crate) struct Session {
    pub token: String,
    pub fragment: Option<String>,
    #[serde(default)]
    pub frame: bool,
}

/// Whom a live session names, and the email of their first sign-in (the
/// platform's pages show it; `None` when there is none).
#[derive(Serialize, Deserialize)]
pub(crate) struct LiveSession {
    #[serde(flatten)]
    pub identity: Identity,
    pub email: Option<String>,
    /// A frame's session: the origin of the page that framed it, the only
    /// page its answers may show in.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub embedder: Option<String>,
    /// A fragment's session: the life it was signed in to (its npub,
    /// `fragment_core::site_signin`), which the fragment holds it to
    /// (`routed::Signed::life`); none for the platform's, or one from before
    /// lives were kept, until the registry binds it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub life: Option<String>,
}

impl Call for Session {
    const PATH: &'static str = "/session";
    type Answer = LiveSession;
    fn checked(answer: LiveSession) -> CellResult<LiveSession> {
        Ok(LiveSession { identity: identity_checked(answer.identity)?, ..answer })
    }
}

/// `POST /session/end`: a fragment's `__signout`: the sessions its
/// cookies carry end, and the person's yes to it is forgotten.
#[derive(Serialize, Deserialize)]
pub(crate) struct EndSession {
    pub site: Option<String>,
    pub frame: Option<String>,
    pub fragment: String,
}

impl Call for EndSession {
    const PATH: &'static str = "/session/end";
    type Answer = ();
}

/// `POST /session/forget`: a fragment's name begins a life (its create,
/// before the life is written: `ended` none) or ended one (its delete,
/// naming the life it ended, its npub). The registry forgets the site and
/// frame sessions, unspent redemptions and remembered yeses of the name's
/// earlier lives (a create's), or of the life that ended (a delete's), so
/// a life made since keeps its own (`fragment_core::site_signin`).
#[derive(Serialize, Deserialize)]
pub(crate) struct ForgetSite {
    pub fragment: String,
    pub ended: Option<String>,
}

impl Call for ForgetSite {
    const PATH: &'static str = "/session/forget";
    type Answer = ();
}

/// `POST /logout`: the platform session ends, and every site session made
/// from it.
#[derive(Serialize, Deserialize)]
pub(crate) struct Logout {
    pub token: String,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct LoggedOut {
    /// WorkOS's session, to end there too.
    pub workos_sid: Option<String>,
}

impl Call for Logout {
    const PATH: &'static str = "/logout";
    type Answer = LoggedOut;
}

/// Why a sign-in may tell a fragment who the person is.
#[derive(Serialize, Deserialize, Clone, Copy, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub(crate) enum Consent {
    /// Only if they said yes to it before: else nothing is minted.
    Remembered,
    /// They are in it (the router asked the fragment): it knows them.
    Member,
    /// They say yes now: remembered from here on.
    Given,
}

/// `POST /redeem/mint`: a single-use redemption of a platform session for
/// one fragment's origin, when `consent` allows it. It is minted from a
/// browser's platform session (`token`), or a person's approved key
/// (`key`, whose signature the router checked: `POST /api/f/{name}/session`,
/// top-level only): one of them.
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Mint {
    #[serde(default)]
    pub token: Option<String>,
    #[serde(default)]
    pub key: Option<String>,
    pub fragment: String,
    pub return_to: String,
    pub consent: Consent,
    /// A frame redemption's: the origin of the page whose frame redeems it
    /// (the platform's own, `/auth/frame`), the only page the fragment's
    /// answers to that frame may show in. `None`: a top-level one.
    #[serde(default)]
    pub embedder: Option<String>,
    /// A top-level sign-in's (`/auth/fragment`, FIN-502): an invite to the
    /// fragment waiting on the person's emails is answered (`Minted::invite`)
    /// in place of a redemption, whatever they said yes to before, so its
    /// person is asked to accept it rather than signed in as a stranger.
    #[serde(default)]
    pub invite_first: bool,
    /// The life it mints for (its npub, `fragment_core::site_signin`): a
    /// member's (`Consent::Member`), the life the fragment answered as it
    /// said it knows them (or an invite's claim); a yes's (`Consent::Given`),
    /// the life it was given to, which the yes is kept for. Each is the
    /// fragment's word, and required. A remembered yes's names none: it
    /// mints for the life the yes was given to (`Minted::life`).
    #[serde(default)]
    pub life: Option<String>,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Minted {
    /// `None`: the person has not said yes to this fragment, or an invite
    /// to it waits (`invite`).
    pub redeem: Option<String>,
    /// Whom the session names, and their latest sign-in's email.
    pub identity: Identity,
    pub email: Option<String>,
    /// The invite to the fragment waiting on their emails, when the mint
    /// asked first (`invite_first`) and one does: a row of `GET
    /// /api/invites` (proto's `WaitingInvite`), passed on as read, as
    /// that route passes it (registry/invites.rs `waiting_on`).
    #[serde(default)]
    pub invite: Option<serde_json::Value>,
    /// The life its redemption is for (its npub): the one the mint named,
    /// or a remembered yes's, which the router holds to the life the
    /// fragment answers beside it. None with no redemption, or for a yes
    /// from before lives were kept, until the registry binds it.
    #[serde(default)]
    pub life: Option<String>,
}

impl Call for Mint {
    const PATH: &'static str = "/redeem/mint";
    type Answer = Minted;
    fn checked(answer: Minted) -> CellResult<Minted> {
        Ok(Minted { identity: identity_checked(answer.identity)?, ..answer })
    }
}

/// `POST /redeem`: a redemption spent on its fragment, shown to a frame
/// (`framed`) or to a top-level page: a frame redemption only to a frame,
/// any other only to a top-level page (else refused, and spent).
#[derive(Serialize, Deserialize)]
pub(crate) struct Redeem {
    pub redeem: String,
    pub fragment: String,
    pub framed: bool,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Redeemed {
    /// The site session's token.
    pub token: String,
    pub return_to: String,
    /// The session's resolved identity, so a direct-served frame needs no
    /// second registry lookup.
    #[serde(default)]
    pub identity: Option<Identity>,
    /// Frame embedder origin, when framed.
    #[serde(default)]
    pub embedder: Option<String>,
    /// Bound life (npub) of the newly created site session.
    #[serde(default)]
    pub life: Option<String>,
}

impl Call for Redeem {
    const PATH: &'static str = "/redeem";
    type Answer = Redeemed;
}

/// `POST /cli/begin`: a CLI's new key (the router checked its signature)
/// asks for the code its person types (`fragment_core::cli_code`). A key
/// someone holds, or held, is 409; past the address's or the fleet's
/// begins this minute, 429.
#[derive(Serialize, Deserialize)]
pub(crate) struct CliBegin {
    pub key: String,
    /// The address it came from (`CF-Connecting-IP`), its begins counted
    /// by: at most `FROM_MAX_BYTES`.
    pub from: String,
    /// What the platform knew of the request, shown to whoever types it.
    pub asked: fragment_core::cli_code::Asked,
}

impl CliBegin {
    /// An address, at most (an IPv6 one is 45 characters).
    pub const FROM_MAX_BYTES: usize = 64;
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) struct CliBegun {
    /// As kept: `cli_code::LEN` letters, no hyphen.
    pub code: String,
    pub expires_at: i64,
}

impl Call for CliBegin {
    const PATH: &'static str = "/cli/begin";
    type Answer = CliBegun;
    fn checked(answer: CliBegun) -> CellResult<CliBegun> {
        if fragment_core::cli_code::valid(&answer.code) {
            Ok(answer)
        } else {
            Err(CellError::host("the registry made a code no one could type"))
        }
    }
}

/// `POST /cli/code`: the key a code a signed-in person typed names, to
/// show them before they add it. A wrong code is a miss
/// (`cli_code::MISSES_MAX`; past it, 429): 400, as is a used or expired one.
#[derive(Serialize, Deserialize)]
pub(crate) struct CliCodeOf {
    pub token: String,
    /// As typed.
    pub code: String,
}

/// A code's key, and whom the session names.
#[derive(Serialize, Deserialize)]
pub(crate) struct CliCoded {
    /// As kept.
    pub code: String,
    /// 64 hex.
    pub key: String,
    pub identity: String,
    pub email: Option<String>,
    pub asked: fragment_core::cli_code::Asked,
}

impl Call for CliCodeOf {
    const PATH: &'static str = "/cli/code";
    type Answer = CliCoded;
}

/// `POST /cli/add`: a code the signed-in person typed, spent: its key
/// joins them (a key someone else holds, or a revoked one, 409). Misses as
/// `CliCodeOf` does.
#[derive(Serialize, Deserialize)]
pub(crate) struct ApproveKey {
    pub token: String,
    /// As kept (the confirming page's).
    pub code: String,
}

/// The key added, and the email of the person it joined (to mail).
#[derive(Serialize, Deserialize)]
pub(crate) struct KeyAdded {
    pub key: String,
    pub email: Option<String>,
    pub asked: fragment_core::cli_code::Asked,
}

impl Call for ApproveKey {
    const PATH: &'static str = "/cli/add";
    type Answer = KeyAdded;
}

// ------------------------------------------------------------- MCP clients

/// `POST /oauth/register`: an MCP client registers itself, as
/// `fragment_core::oauth::registration` read it. Counted by the address it
/// came from with a CLI's begins (`CliBegin::FROM_MAX_BYTES`): both make a
/// row for anyone who asks; past the address's or the fleet's this minute,
/// or past `oauth::CLIENTS_MAX` kept, 429.
#[derive(Serialize, Deserialize)]
pub(crate) struct OAuthRegister {
    pub name: String,
    pub redirect_uris: Vec<String>,
    pub from: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct OAuthRegistered {
    pub client_id: String,
    pub created_at: i64,
}

impl Call for OAuthRegister {
    const PATH: &'static str = "/oauth/register";
    type Answer = OAuthRegistered;
}

/// `POST /oauth/client`: a client as it registered, for its consent page
/// (404: none, or one swept unused).
#[derive(Serialize, Deserialize)]
pub(crate) struct OAuthClient {
    pub client_id: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct OAuthClientAnswer {
    pub name: String,
    pub redirect_uris: Vec<String>,
}

impl Call for OAuthClient {
    const PATH: &'static str = "/oauth/client";
    type Answer = OAuthClientAnswer;
}

/// `POST /oauth/grant`: the person a platform session names (`token`) lets
/// a client in, read-only or writing: a code for its redirect URI, bound
/// to its challenge. 401 for a session ended; 400 when they hold the most
/// keys they may.
#[derive(Serialize, Deserialize)]
pub(crate) struct OAuthGrant {
    pub token: String,
    pub client_id: String,
    pub redirect_uri: String,
    pub challenge: String,
    pub write: bool,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct OAuthCode {
    pub code: String,
}

impl Call for OAuthGrant {
    const PATH: &'static str = "/oauth/grant";
    type Answer = OAuthCode;
}

/// `POST /oauth/tokens`: a code spent (its connection's key made, sealed
/// here, and added to its person), or a refresh token replaced.
#[derive(Serialize, Deserialize)]
#[serde(transparent)]
pub(crate) struct OAuthTokens(pub fragment_core::oauth::TokenAsk);

/// A token request's answer: tokens, or why not (RFC 6749, 5.2).
#[derive(Serialize, Deserialize)]
#[serde(tag = "as", rename_all = "camelCase")]
pub(crate) enum OAuthIssued {
    Tokens {
        access: String,
        refresh: String,
        /// The key a code's yes added, to mail its person about.
        added: Option<ConnectionAdded>,
    },
    /// The code or refresh token is no good (`invalid_grant`), in words.
    /// (A struct: an internally tagged enum can't write a newtype of a
    /// string.)
    InvalidGrant { why: String },
    /// No such client (`invalid_client`).
    InvalidClient { why: String },
}

#[derive(Serialize, Deserialize)]
pub(crate) struct ConnectionAdded {
    /// 64 hex.
    pub key: String,
    pub label: String,
    pub write: bool,
    pub email: Option<String>,
}

impl Call for OAuthTokens {
    const PATH: &'static str = "/oauth/tokens";
    type Answer = OAuthIssued;
}

/// `POST /oauth/connected`: the connection an access token reaches `/mcp`
/// as: whose, its key and the key's secret (opened here, the one place it
/// is kept), and whether it may change things. 401 for a token unknown or
/// expired, or a key revoked.
#[derive(Serialize, Deserialize)]
pub(crate) struct Connected {
    pub token: String,
}

#[derive(Serialize, Deserialize)]
pub(crate) struct Connection {
    pub identity: String,
    /// 64 hex.
    pub key: String,
    /// The key's secret, 64 hex.
    pub secret: String,
    pub write: bool,
}

impl Call for Connected {
    const PATH: &'static str = "/oauth/connected";
    type Answer = Connection;
}
