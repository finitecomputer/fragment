//! A person's Vault (FIN-466; docs/secrets.md, "A person's Vault"): one
//! `Vault` Durable Object a person, named by their identity, holding the
//! secrets their agents use without ever holding them. A value goes in
//! sealed for this object (`keys::seal`) and never comes out: no route,
//! answer, log or event names one.
//!
//! - **One protocol**: every call is `vault/<op>[/<name>]`, a put's body
//!   its `PutSecret` as its person sent it, on the Vault its person's
//!   identity names (only the platform's own code reaches one:
//!   `VAULT_HEADER`). The Vault decides; the router finds it and passes its
//!   answer on as it came.
//! - **Its routes** (the router's `/api/vault`, `route` below): the person
//!   alone, never an agent, lists (names only), puts and removes.
//! - **Its seam** (`put`, `delete`): the same calls, for the platform's own
//!   code (FIN-463's hand-off). The rules are one (`fragment_core::vault`).
//! - **A secret is kept as its value, sealed, and its `Secret` as JSON**
//!   (what every answer names), so a list is those texts, read nowhere.
//! - **Its wipe** (wipe.rs, the ledger's step): emptied in one step, and a
//!   row kept that says so; nothing is put after.
//! - **Its agents' use** (`names`, `fill`): its person's computer asks
//!   which secrets each agent may use, toward which hosts (its guest's
//!   view, and the hosts its egress catches), and, for one request, each
//!   secret it names: filled toward one of its hosts, for an agent bound to
//!   it. A Nostr key is never answered: the Vault signs the request.
//! - **Its apps' use** (`lent`): an app of its person's that holds no
//!   secret of its own by a name its code fills asks for the one its person
//!   bound to it under that name (FIN-615, PR 12), toward one of its hosts.
//! - **A grant is its life's** (FIN-678; Paul, 2026-12-01: bound to a
//!   fragment's life, its npub, not its name). Its person grants by name;
//!   as a secret is set, each agent and app it names is asked its life
//!   (`lives_now`), kept in its `Secret::lives`, and each use names the
//!   life asking (an agent's identity, an app's npub): a fragment made
//!   again under the name uses none of it until its person sets it again
//!   (`fragment_core::vault::life_use`).
//! - **Its person's own keys** (M16: moved from their computer): one per
//!   `own` provider of the catalog, its own kind (Paul, 2026-11-18), used
//!   by each agent of theirs not narrowed from it. Its person sets or
//!   removes one (`own_put`, from `PUT …/key` or a sign-in's finish); their
//!   computer asks for them as a request goes (`own_keys`), beside its ask
//!   of the agent's fragment, so the swap waits on no hop more; `names`
//!   lists them. A sign-in to one is begun and finished here (`sign_in`,
//!   `signed_in`). A computer hands over the keys it kept before the move
//!   (`hand_over`), and one its person set or removed since stands.
//! - **Its agents' asks** (`asks` below; docs/secrets.md, "An agent
//!   asks"): an agent asks its person for a secret, and the Vault keeps
//!   the ask, shown to its person as a notice with a masked field
//!   (`vault/notices`), which they answer from the platform's own page:
//!   their paste comes here alone, never into a chat's records or past an
//!   agent. The answer is a put under the Vault's own rules.

use std::cell::Cell;
use std::collections::BTreeMap;

pub(crate) mod held;

use fragment_core::catalog::Kind;
use fragment_core::own_signin;
use fragment_core::vault::{self as rules, LifeUse, Placing};
use fragment_proto::computer::ProviderState;
use fragment_proto::vault::{AnswerAsk, AppUse, AskSecret, AskState, ConnectionRef, ConnectionState, LendSecret, Lives, Place, PutSecret, Secret, SecretAsk, SecretList, SecretRemoved};
use fragment_proto::{ErrorCode, IdentityKind};
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::Value;
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::js;
use crate::json_response::json_bytes;
use crate::routed::Signed;

/// What a value is sealed for: this class, and the object's id.
const SEAL_CLASS: &str = "Vault";

/// The marker every call into a Vault carries (routed.rs `marker`): only
/// the platform's own code calls one, and the router passes no such header.
pub(crate) const VAULT_HEADER: &str = "x-fragment-vault";

/// `vault/names`' body: which of `agents` may use which secrets, each its
/// fragment's name and its life (the identity it acts as).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct NamesAsk {
    agents: Vec<(String, String)>,
}

/// A secret an agent may use, as its computer lists it: the agent, the
/// secret's name and its hosts (never a parked one's: it fills nothing).
/// A tuple on the wire between the two, read in order with no field names.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Usable(pub String, pub String, pub Vec<String>);

/// `vault/fill`'s body: `names` for `agent`'s request to `host`, `life` the
/// identity it acts as, and what a signature covers: the request as it is
/// sent (its method, its https URL, its body's SHA-256 hex; none, an empty
/// body).
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub(crate) struct FillAsk {
    pub agent: String,
    pub life: String,
    pub host: String,
    pub names: Vec<String>,
    pub method: String,
    pub url: String,
    pub body_sha256: Option<String>,
}

/// One secret, filled, toward the host asked (the Vault checked it is one
/// of its own): the value or a signed event, where it goes, and whether it
/// is a signature made for this request alone. A tuple on the wire, read in
/// order with no field names.
#[derive(Serialize, Deserialize)]
pub(crate) struct Filled(pub String, pub Place, pub bool);

/// What a use reads of a kept `Secret`: its hosts, its place, its agents,
/// its apps (none, in a row from before apps), its optional connected account
/// reference, and the life each was granted in (none, in a row from before lives).
#[derive(Deserialize)]
struct Bound {
    hosts: Vec<String>,
    place: Place,
    agents: Vec<String>,
    #[serde(default)]
    apps: Vec<AppUse>,
    #[serde(default)]
    connection: Option<ConnectionRef>,
    #[serde(default)]
    lives: Lives,
}

/// Which grant a use is of (`Lives`'s halves): an agent's, or an app's.
#[derive(Clone, Copy)]
enum Grant {
    Agent,
    App,
}

impl Grant {
    fn of(self, lives: &Lives) -> &BTreeMap<String, Option<String>> {
        match self {
            Grant::Agent => &lives.agents,
            Grant::App => &lives.apps,
        }
    }

    fn of_mut(self, lives: &mut Lives) -> &mut BTreeMap<String, Option<String>> {
        match self {
            Grant::Agent => &mut lives.agents,
            Grant::App => &mut lives.apps,
        }
    }
}

/// `vault/lent`'s body: an app, its life (its npub), the name its code
/// fills, and the host its fetch goes to. A tuple on the wire.
#[derive(Serialize, Deserialize)]
struct LendAsk(String, String, String, String);

/// `vault/ended`'s body: a fragment's name, and the life of it that ended
/// (its key). A tuple on the wire.
#[derive(Serialize, Deserialize)]
pub(crate) struct Ended(pub String, pub String);

/// `vault/lent`'s answer: either a pasted secret's value and allowed hosts,
/// or a lent connected account reference and its consent snapshot.
#[derive(Serialize, Deserialize)]
pub(crate) enum Lent {
    Secret(String, Vec<String>),
    Connection(ConnectionRef, rules::ConnectionConsent),
}

/// Internal body for `vault/put-conn/<name>`: a `PutSecret` carrying a
/// `connection` together with the live `ConnectionConsent` resolved by the
/// router (or why it could not be resolved, tolerated only for pure app removal)
/// and the live derived state of any existing entry before the write.
#[derive(Serialize, Deserialize)]
struct PutConn {
    put: PutSecret,
    consent: Option<rules::ConnectionConsent>,
    #[serde(default)]
    consent_error: Option<(ErrorCode, String)>,
    #[serde(default)]
    existing_state: Option<fragment_proto::vault::ConnectionState>,
    #[serde(default)]
    existing_consent_at: Option<i64>,
}

/// Internal answer for `vault/put-conn/<name>`: the written `Secret` plus
/// whether stored consent was freshly approved in this write.
#[derive(Serialize, Deserialize)]
struct PutConnAnswer {
    secret: Secret,
    consent_updated: bool,
}

/// Internal response for `vault/list-with-consents`: all stored secrets plus
/// any stored connection consents so `GET /api/vault` can derive live status
/// without storing status in Vault storage.
#[derive(Serialize, Deserialize)]
struct ListWithConsents {
    secrets: Vec<Secret>,
    consents: BTreeMap<String, rules::ConnectionConsent>,
}

/// `vault/fill`'s answer, in the order asked.
#[derive(Serialize, Deserialize)]
struct Fills {
    secrets: Vec<Filled>,
}

/// `vault/names`' answer: what each agent asked about may use (`Usable`),
/// and the catalog's `own` providers its person holds a key for. A tuple
/// on the wire.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Names(pub Vec<Usable>, pub Vec<String>);

/// An own key, as its person gives one (`PUT …/key`'s body, passed on as
/// it came) or a sign-in's exchange made it.
#[derive(Serialize, Deserialize)]
pub(crate) struct OwnPut {
    pub key: String,
}

/// `PUT …/key`'s answer: the own key's provider and its state, `set` or
/// `not_set`.
#[derive(Serialize)]
struct OwnSet<'a> {
    provider: &'a str,
    state: ProviderState,
}

/// An own key a computer kept before the move, handed over (M16): its
/// provider, the key, and when its person set it. A tuple on the wire.
#[derive(Serialize, Deserialize)]
pub(crate) struct Handed(pub String, pub String, pub i64);

/// `vault/sign-in`'s answer: a sign-in's nonce (its round trip's state)
/// and its verifier's S256 challenge. A tuple on the wire.
#[derive(Serialize, Deserialize)]
pub(crate) struct Begun(pub String, pub String);

/// The secrets each of `agents` (fragments of `person`'s, each with the
/// identity it acts as) may use, toward which hosts, one `Usable` each:
/// what a computer's view lists and its egress catches; and the own keys
/// `person` holds (none asked: those alone).
pub(crate) async fn names(env: &Env, person: &str, agents: &[(String, String)]) -> CellResult<Names> {
    crate::routed::ask_object(env, "VAULT", person, "vault/names", &NamesAsk { agents: agents.to_vec() }).await
}

/// `person`'s own keys for `providers` (a catalog's `own` rows), each
/// opened or none, in the order asked: for their agent's request their
/// computer is swapping, never anyone else.
#[cfg(feature = "computer")]
pub(crate) async fn own_keys(env: &Env, person: &str, providers: &[&str]) -> CellResult<Vec<Option<String>>> {
    crate::routed::ask_object(env, "VAULT", person, "vault/own-keys", &providers).await
}

/// Sets `person`'s own key for `provider` from `put` (an `OwnPut`), or
/// removes it (none): the Vault checks `provider` is an own key's and the
/// key one the swap may send. Its answer, `{provider, state}`, as it wrote
/// it.
pub(crate) async fn own_put(env: &Env, person: &str, provider: &str, put: &impl Serialize) -> CellResult<Vec<u8>> {
    crate::routed::ask_bytes(env, "VAULT", person, &op_path("own", provider)?, put).await
}

/// The own keys `person`'s computer kept before the move, handed to their
/// Vault (M16): the providers it took, each where its person had set or
/// removed none since.
#[cfg(feature = "computer")]
pub(crate) async fn hand_over(env: &Env, person: &str, keys: &[Handed]) -> CellResult<Vec<String>> {
    crate::routed::ask_object(env, "VAULT", person, "vault/own-handover", &keys).await
}

/// A sign-in to `provider`'s own key, begun in `person`'s Vault: its nonce
/// and challenge.
pub(crate) async fn sign_in(env: &Env, person: &str, provider: &str) -> CellResult<Begun> {
    crate::routed::ask_object(env, "VAULT", person, &op_path("sign-in", provider)?, &()).await
}

/// Every own-key sign-in under way in `person`'s Vault put past its time
/// (a test fleet's lever, through their computer's): how many.
#[cfg(feature = "computer")]
pub(crate) async fn expire_sign_ins(env: &Env, person: &str) -> CellResult<u64> {
    crate::routed::ask_object(env, "VAULT", person, "vault/expire-sign-ins", &()).await
}

/// `person`'s Vault wiped as a release from before asks wipes it (a test
/// fleet's lever, through their computer's: a rollback's wipe): its tables
/// made again, its asks left. How many it left.
#[cfg(feature = "computer")]
pub(crate) async fn wipe_as_before(env: &Env, person: &str) -> CellResult<u64> {
    crate::routed::ask_object(env, "VAULT", person, "vault/wipe-as-before", &()).await
}

/// An own-key sign-in coming back to the browser that began it, for its
/// person, whose Vault began it. It is a finished round trip, so only `of`
/// makes one, from its `Bound`: its fields are private.
pub(crate) struct SignedIn {
    person: String,
    provider: String,
    nonce: String,
}

impl SignedIn {
    /// The own-key sign-in `bound` finishes, for `person`, to `provider` (a
    /// catalog's): asked of the person's own Vault, never one a URL names.
    pub(crate) fn of(bound: crate::auth::Bound, person: &fragment_proto::Identity, provider: &str) -> SignedIn {
        assert_eq!(bound.trip(), fragment_core::roundtrip::Trip::OwnKey, "an own key's callback finishes an own key's sign-in");
        assert_eq!(person.kind, IdentityKind::Person, "an own key's sign-in is a person's");
        SignedIn { person: person.id.clone(), provider: provider.to_string(), nonce: bound.state().to_string() }
    }

    /// The person whose sign-in it is.
    pub(crate) fn person(&self) -> &str {
        &self.person
    }
}

/// The sign-in `signed` finishes, taken from its person's Vault (once, and
/// gone whatever comes of it): its verifier. One the Vault holds none of
/// was begun before the move, and is taken from their computer
/// (docs/technical-debt-ledger.md, "A computer keeps its owner's own keys
/// from before the move").
pub(crate) async fn signed_in(env: &Env, signed: &SignedIn) -> CellResult<String> {
    let asked: CellResult<String> = crate::routed::ask_object(env, "VAULT", &signed.person, &op_path("signed-in", &signed.provider)?, &signed.nonce).await;
    let verifier = match asked {
        Err(e) if e.code == ErrorCode::NotFound => {
            let computer = fragment_core::computer::default_computer_of(&signed.person);
            crate::computer::signed_in(env, &computer, &signed.provider, &signed.nonce).await?
        }
        asked => asked?,
    };
    if !own_signin::valid_token(&verifier) {
        return Err(CellError::host("a sign-in was kept with no verifier"));
    }
    Ok(verifier)
}

/// The secret `person` bound to their app `app` (its life `life`) under
/// `key`, its name in the app's code, for that app's fetch to `host`: a
/// value toward one of its hosts, or why not (none bound to this life:
/// `not_connected`).
pub(crate) async fn lent(env: &Env, person: &str, app: &str, life: &str, key: &str, host: &str) -> CellResult<Lent> {
    crate::routed::ask_object(env, "VAULT", person, "vault/lent", &LendAsk(app.to_string(), life.to_string(), key.to_string(), host.to_string())).await
}

/// A life of `person`'s fragment `name` ended (`life`, its key): their
/// Vault's grants to the name from before lives were kept are that life's
/// from now (`VaultCell::ended`), so the name made again binds none.
pub(crate) async fn ended(env: &Env, person: &str, name: &str, life: &str) -> CellResult<u64> {
    crate::routed::ask_object(env, "VAULT", person, "vault/ended", &Ended(name.to_string(), life.to_string())).await
}

/// `person`'s Vault binds each grant it keeps from before lives were kept
/// to the life holding its name now (`VaultCell::bind_all`): what the
/// registry asks of every person's Vault once (registry/object/vaults.rs). How
/// many secrets it bound.
pub(crate) async fn bind_all(env: &Env, person: &str) -> CellResult<u64> {
    crate::routed::ask_object(env, "VAULT", person, "vault/bind", &()).await
}

/// `ask`'s secrets in `person`'s Vault, each filled for its request, or
/// the refusal of the first that may not be.
pub(crate) async fn fill(env: &Env, person: &str, ask: &FillAsk) -> CellResult<Vec<Filled>> {
    let filled: Fills = crate::routed::ask_object(env, "VAULT", person, "vault/fill", ask).await?;
    Ok(filled.secrets)
}

/// `vault/<op>[/<name>]` on `person`'s Vault, `body` its JSON: its answer,
/// as it wrote it.
async fn ask(env: &Env, person: &str, op: &str, body: Option<&RawValue>) -> CellResult<Vec<u8>> {
    crate::routed::ask_bytes(env, "VAULT", person, op, &body).await
}

/// `vault/<op>/<name>`, `name` a secret's name's form
/// (`fragment_core::vault::name_form`), refused (400) before any route is
/// built: a caller's name never carries a dot segment, separator or escape
/// that would choose another op (`../delete/…`).
fn op_path(op: &str, name: &str) -> CellResult<String> {
    rules::name_form(name).map_err(|e| CellError::invalid(e.to_string()))?;
    Ok(format!("vault/{op}/{name}"))
}

/// Puts `put` (a `PutSecret`'s JSON) into `person`'s Vault under `name`,
/// sealed there, under the rules of the person's own `PUT
/// /api/vault/{name}`; set again, it is replaced whole (with no value, all
/// but its value). The seam for the
/// platform's own code (FIN-463's hand-off): its answer is the `Secret`
/// set, as JSON, never its value.
pub(crate) async fn put(env: &Env, person: &str, name: &str, put: &RawValue) -> CellResult<Vec<u8>> {
    ask(env, person, &op_path("put", name)?, Some(put)).await
}

/// `vault/handoff/<name>`'s body: the hand-off's receipt (`<old> <kind>`)
/// and its secret. A tuple on the wire.
#[derive(Serialize, Deserialize)]
struct HandOff<P>(String, P);

/// Puts `put` into `person`'s Vault under `name` for an old agent's
/// hand-off (FIN-463 F11), once for `receipt`: its receipt kept in the
/// turn that puts it, so the same hand-off again (a retry, or a call
/// beside it) puts nothing, even once its person removed or set that
/// secret since. It never takes the name of a secret bound to
/// another agent (409).
pub(crate) async fn hand_off(env: &Env, person: &str, name: &str, receipt: &str, put: &PutSecret) -> CellResult<Vec<u8>> {
    let answer = crate::routed::ask_bytes(env, "VAULT", person, &op_path("handoff", name)?, &HandOff(receipt.to_string(), put)).await?;
    changed(env, person).await;
    Ok(answer)
}

/// Removes `name` from `person`'s Vault: its answer, a `SecretRemoved`.
pub(crate) async fn delete(env: &Env, person: &str, name: &str, held: Option<&str>) -> CellResult<Vec<u8>> {
    let body = serde_json::to_string(&held).map_err(|e| CellError::host(e.to_string()))?;
    crate::routed::object_answer(env, "VAULT", person, &op_path("delete", name)?, body).await
}

/// `/api/vault[/{name}]`, signed by `signed`: the person's own, never an
/// agent's (their agents use its secrets, never set or list them). The
/// router finds their Vault, hands it the body as it came, and passes its
/// answer on.
pub(crate) async fn route(env: &Env, url: &Url, signed: &Signed, method: Method, rest: &[&str], body: &[u8]) -> CellResult<Response> {
    // an ask's routes are a POST, or under an id: `PUT` and `DELETE
    // /api/vault/asks` stay a secret named `asks`'
    if rest.first() == Some(&"asks") && (method == Method::Post || rest.len() > 1) {
        return asks(env, signed, method, &rest[1..], body).await;
    }
    if signed.identity.kind != IdentityKind::Person {
        return Err(CellError::new(ErrorCode::Forbidden, "a vault is its person's alone: their agents use its secrets, and never set, list or remove one"));
    }
    let person = signed.identity.id.as_str();
    let answer = match (method, rest) {
        (Method::Get, []) => {
            let mut listed: ListWithConsents = crate::routed::ask_object(env, "VAULT", person, "vault/list-with-consents", &()).await?;
            let conn_entries: Vec<(String, ConnectionRef, Option<rules::ConnectionConsent>)> = listed
                .secrets
                .iter()
                .filter_map(|s| s.connection.clone().map(|c| (s.name.clone(), c, listed.consents.remove(&s.name))))
                .collect();
            if !conn_entries.is_empty() {
                let states = crate::connections::derive_connection_states(env, Config::from_env(env), person, &conn_entries).await;
                for s in &mut listed.secrets {
                    if s.connection.is_some() {
                        s.connection_state = states.get(&s.name).copied();
                    }
                }
            }
            let bytes = serde_json::to_vec(&SecretList { secrets: listed.secrets }).map_err(|e| CellError::host(e.to_string()))?;
            return json_bytes(bytes);
        }
        (Method::Put, [name]) => {
            let parsed: PutSecret = crate::json_body(body)?;
            if let Some(ref conn) = parsed.connection {
                let cfg = Config::from_env(env);
                // Read existing entry & consent first so ordinary binding edits
                // (Add app / Grant again) cannot silently re-approve stale
                // bindings and pure app removals return their kept status.
                let mut listed: ListWithConsents = crate::routed::ask_object(env, "VAULT", person, "vault/list-with-consents", &()).await?;
                let existing = listed.secrets.iter().find(|s| s.name == *name && s.connection.as_ref() == Some(conn)).cloned();
                let (existing_state, existing_consent_at) = if let Some(ref ex) = existing {
                    let old_consent = listed.consents.remove(*name);
                    let at = old_consent.as_ref().map(|c| c.granted_at);
                    let entry = vec![(ex.name.clone(), conn.clone(), old_consent)];
                    let st = crate::connections::derive_connection_states(env, cfg, person, &entry)
                        .await
                        .get(*name)
                        .copied()
                        .unwrap_or(ConnectionState::Unavailable);
                    (Some(st), at)
                } else {
                    (None, None)
                };
                let (consent, consent_error) = match crate::connections::resolve_consent_for_grant(env, cfg, person, conn).await {
                    Ok(c) => (Some(c), None),
                    Err(e) => (None, Some((e.code, e.message))),
                };
                let saved_answer: PutConnAnswer = crate::routed::ask_object(
                    env,
                    "VAULT",
                    person,
                    &op_path("put-conn", name)?,
                    &PutConn { put: parsed, consent, consent_error, existing_state, existing_consent_at },
                )
                .await?;
                let mut saved = saved_answer.secret;
                if saved.connection.is_some() {
                    saved.connection_state = Some(if saved_answer.consent_updated {
                        ConnectionState::Active
                    } else if let Some(st) = existing_state {
                        st
                    } else {
                        let listed: ListWithConsents = crate::routed::ask_object(env, "VAULT", person, "vault/list-with-consents", &()).await?;
                        let entry = vec![(saved.name.clone(), saved.connection.clone().expect("checked"), listed.consents.get(&saved.name).cloned())];
                        crate::connections::derive_connection_states(env, cfg, person, &entry)
                            .await
                            .get(&saved.name)
                            .copied()
                            .unwrap_or(ConnectionState::Unavailable)
                    });
                }
                serde_json::to_vec(&saved).map_err(|e| CellError::host(e.to_string()))?
            } else {
                let raw: Box<RawValue> = crate::json_body(body)?;
                put(env, person, name, &raw).await?
            }
        }
        (Method::Delete, [name]) => {
            let held = url.query_pairs().find(|(k, _)| k == "held").map(|(_, v)| v.into_owned());
            delete(env, person, name, held.as_deref()).await?
        }
        (Method::Put, [name, "apps", app]) => {
            // of its form before any route is built (`op_path`)
            if !fragment_proto::valid_fragment_name(app) {
                return Err(CellError::invalid(format!("{:?} is not an app's fragment name (label--suffix)", app.chars().take(64).collect::<String>())));
            }
            let raw: Box<RawValue> = crate::json_body(body)?;
            ask(env, person, &format!("{}/{app}", op_path("lend", name)?), Some(&raw)).await?
        }
        (m, _) => return Err(CellError::new(ErrorCode::NotFound, format!("no route {} /api/vault/{}", m.as_ref(), rest.join("/")))),
    };
    // set or removed: a waiting ask's card may change with it (Save, or
    // Decline alone), and what its agents may use
    changed(env, person).await;
    json_bytes(answer)
}

/// What an ask carries into its person's Vault: the agent fragment that
/// asked, what its card calls it (its title, else its label), its
/// picture, the ask, and the life it asked as (its identity: what an
/// answer grants, FIN-678). A tuple on the wire.
#[derive(Serialize, Deserialize)]
struct Asked(String, String, Option<String>, AskSecret, String);

/// An ask's id: 32 lower-case hex, refused (404) before any route is
/// built from it.
fn ask_id(id: &str) -> CellResult<&str> {
    match rules::ask_id_ok(id) {
        true => Ok(id),
        false => Err(CellError::new(ErrorCode::NotFound, format!("{id:?} is no ask"))),
    }
}

/// Who an agent's ask is: the agent `signed` is, its owner, its fragment,
/// and (`named`: as its card shows it) its title, else its label, and its
/// picture. Its reads of an ask name none (it polls).
async fn asker(env: &Env, signed: &Signed, named: bool) -> CellResult<(String, String, String, Option<String>)> {
    if signed.identity.kind != IdentityKind::Agent {
        return Err(CellError::new(ErrorCode::Forbidden, "an ask is an agent's, of its person: you set your own secrets (PUT /api/vault/{secret})"));
    }
    let id = signed.identity.id.as_str();
    let owner = signed.identity.owner.clone().ok_or_else(|| CellError::host(format!("agent {id} has no owner")))?;
    let mut profiles = crate::ask_registry(env, &crate::registry::calls::Profiles { ids: vec![id.to_string()], emails_of: vec![] }).await?.profiles;
    if named {
        crate::share::name_agents(env, &mut profiles).await;
    }
    let p = profiles.remove(id);
    let fragment = p.as_ref().and_then(|p| p.fragment.clone()).ok_or_else(|| CellError::new(ErrorCode::Conflict, format!("{id} is no agent made from an agent fragment: only such an agent asks its person for a secret")))?;
    let label = fragment.split("--").next().unwrap_or(&fragment).to_string();
    let title = p.as_ref().and_then(|p| p.title.clone().or_else(|| p.name.clone())).unwrap_or(label);
    Ok((owner, fragment, title, p.and_then(|p| p.picture)))
}

/// What `person`'s agents may use changed (a secret set, removed, lent or
/// granted): their open pages are told (`tell`), and their computer's
/// guest, whose view lists each agent's secrets (`computer::view_changed`).
async fn changed(env: &Env, person: &str) {
    tell(env, person).await;
    crate::computer::view_changed(env, &fragment_core::computer::default_computer_of(person), "vault").await;
}

/// Tells `person`'s open pages that what they are told changed (an ask
/// made or ended): logged, never failed; a page that missed it reads its
/// notices again as it reconnects.
async fn tell(env: &Env, person: &str) {
    if let Err(e) = crate::principal::ask(env, person, &crate::principal::calls::Changed {}).await {
        console_error!("{}", serde_json::json!({ "vault": "told", "error": e.code }));
    }
}

/// `/api/vault/asks[/{id}[/decline]]`: an agent asks its person (`POST`)
/// and reads how its ask stands (`GET {id}`); its person answers (`POST
/// {id}`, their paste) or declines (`POST {id}/decline`) from the
/// card the platform draws. Each answer is a `SecretAsk`, never a value.
async fn asks(env: &Env, signed: &Signed, method: Method, rest: &[&str], body: &[u8]) -> CellResult<Response> {
    let answer = match (method, rest) {
        (Method::Post, []) => {
            let (owner, fragment, title, picture) = asker(env, signed, true).await?;
            let ask: AskSecret = crate::json_body(body)?;
            // its life too, its identity as it asks: what an answer grants (FIN-678)
            let body = serde_json::to_string(&Asked(fragment, title, picture, ask, signed.identity.id.clone())).map_err(|e| CellError::host(e.to_string()))?;
            let made = crate::routed::object_answer(env, "VAULT", &owner, "vault/ask", body).await?;
            tell(env, &owner).await;
            made
        }
        (Method::Get, [id]) => {
            let (owner, fragment, ..) = asker(env, signed, false).await?;
            let body = serde_json::to_string(&fragment).map_err(|e| CellError::host(e.to_string()))?;
            crate::routed::object_answer(env, "VAULT", &owner, &format!("vault/asked/{}", ask_id(id)?), body).await?
        }
        (Method::Post, [id, verb @ ..]) if verb.is_empty() || verb == ["decline"] => {
            if signed.identity.kind != IdentityKind::Person {
                return Err(CellError::new(ErrorCode::Forbidden, "only the person asked answers an ask, from the platform's own page: never an agent"));
            }
            let person = signed.identity.id.as_str();
            let id = ask_id(id)?;
            let ended = match verb.is_empty() {
                true => {
                    let raw: Box<RawValue> = crate::json_body(body)?;
                    ask(env, person, &format!("vault/answer/{id}"), Some(&raw)).await?
                }
                false => ask(env, person, &format!("vault/decline/{id}"), None).await?,
            };
            changed(env, person).await;
            ended
        }
        (m, _) => return Err(CellError::new(ErrorCode::NotFound, format!("no route {} /api/vault/asks/{}", m.as_ref(), rest.join("/")))),
    };
    json_bytes(answer)
}

/// `GET /api/notices`, the Vault's part (`notices::route`): `person`'s
/// asks still waiting, each a card with its field, or, for a client that
/// draws none (`fields` false), its link (`rules::linked`). Its bytes, a
/// `NoticeList`.
pub(crate) async fn notices(env: &Env, person: &str, fields: bool) -> CellResult<Vec<u8>> {
    ask(env, person, if fields { "vault/notices" } else { "vault/notices/linked" }, None).await
}

// exported by the cell's build alone (lib.rs, "Two Workers, one crate")
#[cfg_attr(feature = "cell", durable_object)]
pub struct VaultCell {
    state: State,
    env: Env,
    cfg: &'static Config,
    schema: crate::schema::Schema,
    wiped: Cell<bool>,
    /// Its state as JavaScript has it, for what workers-rs binds no way to
    /// (`storage.kv`: its asks, and its held connections).
    raw: JsValue,
    /// The held connections a refresh or a disconnect is under way for, and
    /// those whose last refresh failed (held.rs).
    refreshing: held::Refreshing,
}

/// An ask as its person's Vault keeps it: the key `ask:<id>` of the
/// Vault's key-value storage (`js::kv_*`), not a table's row. So the
/// Vault's schema has no step for asks, and a release from before them,
/// which never reads these keys, still serves the Vault after a rollback
/// (docs/secrets.md, "An agent asks"). At most `rules::ASKS_KEPT_MAX`.
/// Whether it asks to replace a kept secret (FIN-1144) is kept beside the
/// ask, never in it (`AskSecret::replace` written false, so not at all): a
/// release from before reads every field it knows and passes this one by,
/// where the ask's own type refuses a field it doesn't know.
#[derive(Serialize, Deserialize)]
struct KeptAsk {
    ask: Asked,
    at: i64,
    expires: i64,
    state: AskState,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    replace: bool,
}

/// The prefix of each kept ask's key.
const ASK_KEY: &str = "ask:";
/// The prefix of each Vault connection entry's consent snapshot key:
/// `consent:<name>`, kept beside the Vault's tables so zero SQL migration is
/// needed and internal consent metadata never leaks into `Secret` JSON.
const CONSENT_KEY: &str = "consent:";

#[cfg(feature = "cell")]
impl DurableObject for VaultCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let sql = state.storage().sql();
        let schema = crate::schema::Schema::start(&raw, sql.clone(), &fragment_core::migrate::VAULT, &state.id().to_string());
        let wiped = schema.wiped(&sql);
        let cfg = Config::from_env(&env);
        VaultCell { state, env, cfg, schema, wiped: Cell::new(wiped), raw, refreshing: Default::default() }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if let Some(refused) = crate::routed::refused(&req, &self.cfg.deploy_id)? {
            return Ok(refused);
        }
        if let Some(probed) = crate::routed::probed(&req, &self.schema)? {
            return Ok(probed);
        }
        match self.route(req).await {
            Ok(answer) => Ok(answer),
            Err(e) => e.response(),
        }
    }
}

impl VaultCell {
    fn sql(&self) -> SqlStorage {
        self.state.storage().sql()
    }

    fn rows(&self, query: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<Value>> {
        Ok(self.sql().exec(query, binds)?.to_array()?)
    }

    fn scope(&self) -> String {
        crate::keys::scope(SEAL_CLASS, &self.state)
    }

    async fn route(&self, mut req: Request) -> CellResult<Response> {
        let path = req.path();
        // a release from before asks, rolled back to, wipes the tables
        // alone and leaves the asks kept beside them: a wiped Vault deletes
        // any it still keeps, before anything reads it
        if self.wiped.get() {
            self.forget_asks()?;
            self.forget_held()?;
            self.forget_consents()?;
        }
        // a wipe ends a vault that refuses its schema too
        if let Some(route) = path.strip_prefix("/wipe/") {
            // only a wipe's orchestrator sets the header (routed.rs `marker`)
            if req.headers().get(crate::wipe::WIPE_HEADER)?.is_none() {
                return Err(CellError::new(ErrorCode::NotFound, format!("no route /wipe/{route}")));
            }
            // the grants its wipe set aside, for its connections step to
            // revoke and delete (held.rs `wiped`)
            if let Some(rest) = route.strip_prefix("held/") {
                let rest: Vec<&str> = rest.split('/').collect();
                return Ok(Response::from_bytes(self.wiped(&rest, &req.bytes().await?).await?.into_bytes())?);
            }
            return Ok(Response::from_bytes(self.wipe(route)?.into_bytes())?);
        }
        if req.headers().get(VAULT_HEADER)?.is_none() {
            return Err(CellError::new(ErrorCode::NotFound, format!("no route {path}")));
        }
        self.schema.ready()?;
        let answer = match path.trim_start_matches('/').split('/').collect::<Vec<_>>()[..] {
            ["vault", "held", ref rest @ ..] => self.held(rest, &req.bytes().await?).await?,
            ["vault", "put", name] => self.put(name, &crate::json_body(&req.bytes().await?)?, None, None, None).await?,
            ["vault", "put-conn", name] => self.put_connection(name, crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "handoff", name] => {
                let HandOff(receipt, put) = crate::json_body(&req.bytes().await?)?;
                self.put(name, &put, Some(&receipt), None, None).await?
            }
            ["vault", "list"] => self.list()?,
            ["vault", "list-with-consents"] => self.list_with_consents()?,
            ["vault", "delete", name] => self.delete(name, crate::json_body::<Option<String>>(&req.bytes().await?)?.as_deref())?,
            ["vault", "names"] => self.names(&crate::json_body(&req.bytes().await?)?)?,
            ["vault", "ask"] => self.ask(crate::json_body(&req.bytes().await?)?)?,
            ["vault", "asked", id] => self.asked(id, &crate::json_body::<String>(&req.bytes().await?)?)?,
            ["vault", "answer", id] => self.answer(id, crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "decline", id] => self.decline(id)?,
            ["vault", "notices"] => self.notices(true)?,
            ["vault", "notices", "linked"] => self.notices(false)?,
            ["vault", "fill"] => self.fill(&crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "lent"] => self.lent(crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "lend", name, app] => self.lend(name, app, crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "ended"] => self.ended(crate::json_body(&req.bytes().await?)?)?,
            ["vault", "bind"] => self.bind_all().await?,
            ["vault", "own", provider] => self.own_put(provider, crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "own-keys"] => self.own_keys(crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "own-handover"] => self.hand_over(crate::json_body(&req.bytes().await?)?).await?,
            ["vault", "sign-in", provider] => self.sign_in(provider).await?,
            ["vault", "signed-in", provider] => self.signed_in(provider, &crate::json_body::<String>(&req.bytes().await?)?).await?,
            ["vault", "wipe-as-before"] if self.cfg.test_hooks => {
                // as a release from before asks wipes: the tables alone
                self.wipe_tables()?;
                js::kv_list(&self.raw, ASK_KEY)?.len().to_string()
            }
            ["vault", "as-before-lives"] if self.cfg.test_hooks => {
                // as a release before lives were kept set them: every
                // grant naming no life (`Secret::lives` empty)
                let mut made = 0;
                for row in self.rows("SELECT name, secret FROM secrets ORDER BY name", vec![])? {
                    let mut secret: Secret = stored(&row)?;
                    secret.lives = Lives::default();
                    let text = serde_json::to_string(&secret).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
                    self.sql().exec("UPDATE secrets SET secret = ? WHERE name = ?", vec![text.as_str().into(), row["name"].as_str().unwrap_or_default().into()])?;
                    made += 1;
                }
                made.to_string()
            }
            ["vault", "expire-sign-ins"] if self.cfg.test_hooks => {
                // as ten minutes would leave them: each row stays, refused by its expiry
                self.sql().exec("UPDATE own_signins SET expires_at = ?", vec![SqlStorageValue::Integer(js::now_ms())])?;
                self.count("SELECT COUNT(*) AS n FROM own_signins")?.to_string()
            }
            _ => return Err(CellError::new(ErrorCode::NotFound, format!("no route {path}"))),
        };
        Ok(Response::from_bytes(answer.into_bytes())?)
    }

    /// `put` checked, sealed and kept under `name`: its `Secret` as JSON;
    /// with no value, `place`. With `put.held`, only onto the secret as its
    /// writer read it (a new one, for `none`): one changed since is refused
    /// (409), nothing written, checked before sealing and again in the turn
    /// that writes. A hand-off's (`receipt`) is put once, its receipt kept
    /// in the same turn (two writes with no wait between, which the object
    /// commits together); again, it puts nothing and answers `{}`. Nor does
    /// it take the name of a secret bound to other agents.
    /// The lives it grants: `lives_granted`.
    async fn put(&self, name: &str, put: &PutSecret, receipt: Option<&str>, still: Option<&dyn Fn() -> CellResult<()>>, given: Option<Lives>) -> CellResult<String> {
        let wiped = || CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing");
        if self.wiped.get() {
            return Err(wiped());
        }
        let received = |r: &str| -> CellResult<bool> { Ok(!self.rows("SELECT key FROM receipts WHERE key = ?", vec![r.into()])?.is_empty()) };
        if receipt.map(received).transpose()? == Some(true) {
            return Ok("{}".into());
        }
        self.still_held(name, put.held.as_deref())?;
        let Some(value) = put.value.as_deref() else {
            if receipt.is_some() {
                return Err(CellError::invalid("a hand-off carries its value"));
            }
            return self.place(name, put, still, given).await;
        };
        // as the rules check it and it is kept: its ends' whitespace trimmed
        let value = rules::trimmed(value);
        // check against any kept entry so a saved secret and a connected account
        // entry never silently switch kinds without removing first
        let kept: Option<Secret> = self.rows("SELECT secret FROM secrets WHERE name = ?", vec![name.into()])?.first().map(stored).transpose()?;
        let checked = rules::check(name, put, kept.as_ref(), &self.cfg.providers, self.cfg.egress_local).map_err(|e| CellError::invalid(e.to_string()))?;
        if checked.placing == Placing::Nip98 && fragment_nip98::Keys::from_secret_hex(value).is_none() {
            return Err(CellError::invalid(format!("a secret's value: {}", rules::NOSTR_KEY)));
        }
        // the lives it grants, and its seal, first (each may yield): the
        // checks and the write below share one turn, and a wipe that ended
        // meanwhile stops it
        let lives = self.lives_granted(kept.as_ref(), &checked, put, given).await?;
        let sealed = crate::keys::seal(&self.env, &self.scope(), value.as_bytes()).await?;
        if self.wiped.get() {
            return Err(wiped());
        }
        // what its caller read before the wait, read again in the turn that writes
        self.still_held(name, put.held.as_deref())?;
        if let Some(still) = still {
            still()?;
        }
        let existing = self.rows("SELECT secret FROM secrets WHERE name = ?", vec![name.into()])?;
        if let Some(row) = existing.first() {
            let held_now: Secret = stored(row)?;
            if held_now.connection.is_some() {
                return Err(CellError::invalid(format!("a secret's connection: {name} lends a connected account: remove it first to save a secret under this name")));
            }
        }
        if let Some(r) = receipt {
            // a hand-off beside this one put it while this one sealed
            if received(r)? {
                return Ok("{}".into());
            }
            if let Some(row) = existing.first() {
                let held: Bound = stored(row)?;
                if held.agents != checked.agents {
                    return Err(CellError::new(ErrorCode::Conflict, format!("{name} is a secret of other agents' here: a hand-off never takes its place")));
                }
            }
        }
        if existing.is_empty() {
            self.room_for_one_more()?;
        }
        self.room(name, &checked.hosts)?;
        self.binds_alone(name, &checked.apps)?;
        let secret = Secret {
            name: name.to_string(),
            hosts: checked.hosts,
            place: checked.place,
            agents: checked.agents,
            apps: checked.apps,
            connection: None,
            connection_state: None,
            lives,
            set_at: js::now_ms(),
            revision: None,
        };
        let text = serde_json::to_string(&secret).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
        self.sql().exec(
            "INSERT INTO secrets (name, sealed, secret) VALUES (?, ?, ?) ON CONFLICT (name) DO UPDATE SET sealed = excluded.sealed, secret = excluded.secret",
            vec![name.into(), sealed.as_str().into(), text.as_str().into()],
        )?;
        if let Some(r) = receipt {
            self.sql().exec("INSERT INTO receipts (key, at) VALUES (?, ?)", vec![r.into(), SqlStorageValue::Integer(js::now_ms())])?;
        }
        answered(&sealed, &text)
    }

    /// With `read`, verifies `name` still holds that revision (`"none"` for
    /// none), or refuses (409) so nothing is written over a change since.
    fn still_held(&self, name: &str, read: Option<&str>) -> CellResult<()> {
        let Some(read) = read else { return Ok(()) };
        match self.held_at(name)?.1 == read {
            true => Ok(()),
            false if read == "none" => Err(CellError::new(ErrorCode::Conflict, format!("you already keep {name}: open it to change it"))),
            false => Err(CellError::new(ErrorCode::Conflict, format!("{name} changed since you read it: look at it again"))),
        }
    }

    /// `name`, set again with no value: the value held kept as it is, never
    /// opened (its seal untouched), and only where it goes set, its `setAt`
    /// its value's own, granted to the lives its agents and apps hold now.
    /// Checked once to name them, and again in one turn with its write,
    /// after their lives are read: nothing yields between that read and
    /// write, so nothing is put or removed between them. One not held is
    /// refused, never made. What its caller read before the wait is read
    /// again in the turn that writes: the revision it names (`held`), and
    /// `still` (an ask's Allow: `answer`). The lives it grants:
    /// `lives_granted`.
    /// Creates or updates a connected-account Vault entry (`sealed = ""`,
    /// `connection: Some(...)`). A pure app-removal edit (strict subset of
    /// existing `apps`, same `connection`, `held` named, `renew` empty)
    /// preserves existing consent without requiring the account to be live;
    /// any other write stores the fresh `ConnectionConsent` resolved by the
    /// router in the same synchronous turn.
    async fn put_connection(&self, name: &str, body: PutConn) -> CellResult<String> {
        let wiped = || CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing");
        if self.wiped.get() {
            return Err(wiped());
        }
        self.still_held(name, body.put.held.as_deref())?;
        let kept: Option<Secret> = self.rows("SELECT secret FROM secrets WHERE name = ?", vec![name.into()])?.first().map(stored).transpose()?;
        let checked = rules::check(name, &body.put, kept.as_ref(), &self.cfg.providers, self.cfg.egress_local).map_err(|e| CellError::invalid(e.to_string()))?;
        let consent_action = |h: Option<&Secret>, c: &rules::Checked| -> CellResult<rules::ConnectionConsentAction> {
            let stored_consent = self.kept_consent(name)?;
            let consent_matches = stored_consent.is_some() && stored_consent.as_ref().map(|x| x.granted_at) == body.existing_consent_at;
            Ok(rules::connection_consent_action(h, c, body.put.held.is_some(), body.existing_state, consent_matches))
        };
        let require_approval_err = || {
            CellError::new(
                ErrorCode::Conflict,
                "Approve the updated account access before adding or renewing apps on this entry",
            )
        };
        let need_fresh_consent = |action: rules::ConnectionConsentAction| -> CellResult<()> {
            match action {
                rules::ConnectionConsentAction::RequireApprovalFirst => Err(require_approval_err()),
                rules::ConnectionConsentAction::Approve if body.consent.is_none() => {
                    let (code, msg) = body.consent_error.clone().unwrap_or_else(|| (ErrorCode::NotConnected, "connect this account in Settings → Connections before lending it".into()));
                    Err(CellError::new(code, msg))
                }
                rules::ConnectionConsentAction::Approve | rules::ConnectionConsentAction::KeepUnchanged | rules::ConnectionConsentAction::KeepActive => Ok(()),
            }
        };
        need_fresh_consent(consent_action(kept.as_ref(), &checked)?)?;
        let lives = self.lives_granted(kept.as_ref(), &checked, &body.put, None).await?;
        if self.wiped.get() {
            return Err(wiped());
        }
        self.still_held(name, body.put.held.as_deref())?;
        let kept_now: Option<Secret> = self.rows("SELECT secret FROM secrets WHERE name = ?", vec![name.into()])?.first().map(stored).transpose()?;
        let checked = rules::check(name, &body.put, kept_now.as_ref(), &self.cfg.providers, self.cfg.egress_local).map_err(|e| CellError::invalid(e.to_string()))?;
        let action = consent_action(kept_now.as_ref(), &checked)?;
        need_fresh_consent(action)?;
        if kept_now.is_none() {
            self.room_for_one_more()?;
        }
        self.binds_alone(name, &checked.apps)?;
        let consent_updated = matches!(action, rules::ConnectionConsentAction::Approve);
        let set_at = if consent_updated {
            js::now_ms()
        } else {
            kept_now.as_ref().map(|h| h.set_at).unwrap_or_else(js::now_ms)
        };
        let secret = Secret {
            name: name.to_string(),
            hosts: vec![],
            place: Place::default(),
            agents: vec![],
            apps: checked.apps,
            connection: checked.connection,
            connection_state: None,
            lives,
            set_at,
            revision: None,
        };
        let text = serde_json::to_string(&secret).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
        self.sql().exec(
            "INSERT INTO secrets (name, sealed, secret) VALUES (?, '', ?) ON CONFLICT (name) DO UPDATE SET sealed = '', secret = excluded.secret",
            vec![name.into(), text.as_str().into()],
        )?;
        if let (true, Some(consent)) = (consent_updated, &body.consent) {
            self.keep_consent(name, consent)?;
        }
        let with_rev: Secret = crate::json_text(&answered("", &text)?).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
        serde_json::to_string(&PutConnAnswer { secret: with_rev, consent_updated }).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))
    }

    async fn place(&self, name: &str, put: &PutSecret, still: Option<&dyn Fn() -> CellResult<()>>, given: Option<Lives>) -> CellResult<String> {
        if put.connection.is_some() {
            return Err(CellError::host("connected accounts go through vault/put-conn"));
        }
        let checked = || -> CellResult<(Secret, rules::Checked, String)> {
            let rows = self.rows("SELECT sealed, secret FROM secrets WHERE name = ?", vec![name.into()])?;
            let held: Option<Secret> = rows.first().map(stored).transpose()?;
            let sealed = rows.first().and_then(|r| r["sealed"].as_str()).unwrap_or_default().to_string();
            let checked = rules::check(name, put, held.as_ref(), &self.cfg.providers, self.cfg.egress_local).map_err(|e| CellError::invalid(e.to_string()))?;
            Ok((held.ok_or_else(|| CellError::host("the rules kept a value for a secret not held"))?, checked, sealed))
        };
        let lives = {
            let (held, checked, _) = checked()?;
            self.lives_granted(Some(&held), &checked, put, given).await?
        };
        self.still_held(name, put.held.as_deref())?;
        if let Some(still) = still {
            still()?;
        }
        let (held, checked, sealed) = checked()?;
        self.room(name, &checked.hosts)?;
        self.binds_alone(name, &checked.apps)?;
        let secret = Secret {
            name: name.to_string(),
            hosts: checked.hosts,
            place: checked.place,
            agents: checked.agents,
            apps: checked.apps,
            connection: None,
            connection_state: None,
            lives,
            set_at: held.set_at,
            revision: None,
        };
        let text = serde_json::to_string(&secret).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
        self.sql().exec("UPDATE secrets SET secret = ? WHERE name = ?", vec![text.as_str().into(), name.into()])?;
        answered(&sealed, &text)
    }

    /// Whether the Vault has room for one more secret (`rules::SECRETS_MAX`).
    fn room_for_one_more(&self) -> CellResult<()> {
        let held = self.rows("SELECT COUNT(*) AS n FROM secrets", vec![])?.first().and_then(|r| r["n"].as_u64()).unwrap_or(0);
        if held >= rules::SECRETS_MAX as u64 {
            return Err(CellError::invalid(format!("a vault keeps at most {} secrets: remove one first", rules::SECRETS_MAX)));
        }
        Ok(())
    }

    /// Whether `name`, going to `hosts`, keeps the Vault within its hosts
    /// (`rules::room`): read in the turn that writes it.
    fn room(&self, name: &str, hosts: &[String]) -> CellResult<()> {
        let (mut others, mut held) = (vec![], vec![]);
        for r in self.rows("SELECT name, secret FROM secrets", vec![])? {
            let s: Bound = stored(&r)?;
            if r["name"].as_str() != Some(name) {
                others.extend(s.hosts.iter().cloned());
            }
            held.extend(s.hosts);
        }
        rules::room(hosts, &others, &held).map_err(|e| CellError::invalid(e.to_string()))
    }

    /// `name` lent to `app` under `lend.key`, granted to the life `app`
    /// holds now, nothing else of it changed: its `Secret`'s JSON with its
    /// new revision. Read and written in one turn after that life is read
    /// (nothing yields between them), so what its person set meanwhile
    /// stands, and one not held is 404, never made.
    async fn lend(&self, name: &str, app: &str, lend: LendSecret) -> CellResult<String> {
        if !fragment_proto::valid_fragment_name(app) {
            return Err(CellError::invalid("a secret is lent to an app by its fragment's name (label--suffix)"));
        }
        let mut lives = self.lives_now(&[app]).await?;
        let rows = self.rows("SELECT sealed, secret FROM secrets WHERE name = ?", vec![name.into()])?;
        let mut held: Secret = rows.first().map(stored).transpose()?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no secret {name} in your vault (GET /api/vault lists them)")))?;
        let sealed = rows.first().and_then(|r| r["sealed"].as_str()).unwrap_or_default().to_string();
        if held.connection.is_some() && self.kept_consent(name)?.is_none() {
            return Err(CellError::new(ErrorCode::NotConnected, format!("{name} needs account approval first (PUT /api/vault/{name})")));
        }
        held.apps = rules::lend(&held.apps, &held.place, app, &lend.key).map_err(|e| CellError::invalid(e.to_string()))?;
        held.connection_state = None;
        held.revision = None;
        // the app's grant alone: an agent's of the same name keeps its own life
        held.lives.apps.append(&mut lives);
        self.binds_alone(name, &held.apps)?;
        let text = serde_json::to_string(&held).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
        self.sql().exec("UPDATE secrets SET secret = ? WHERE name = ?", vec![text.as_str().into(), name.into()])?;
        answered(&sealed, &text)
    }

    /// `apps`, refused (409) where another secret held binds one of them
    /// (`fragment_core::vault::binds_already`): an app's key is filled by
    /// one secret. In the turn that writes, so two puts never both bind it.
    fn binds_alone(&self, name: &str, apps: &[AppUse]) -> CellResult<()> {
        if apps.is_empty() {
            return Ok(());
        }
        let rows = self.rows("SELECT name, secret FROM secrets", vec![])?;
        let held = rows.iter().map(|r| Ok((r["name"].as_str().unwrap_or_default(), stored::<Bound>(r)?.apps))).collect::<CellResult<Vec<_>>>()?;
        match rules::binds_already(name, apps, held.iter().map(|(n, a)| (*n, a.as_slice()))) {
            Some((other, a)) => Err(CellError::new(ErrorCode::Conflict, format!("{} fills {} with your secret {other} already: remove it there first", a.app, a.key))),
            None => Ok(()),
        }
    }

    /// Every secret held, by name, as `SecretList`'s JSON: what each says
    /// and its revision, never a value.
    fn list(&self) -> CellResult<String> {
        let rows = self.rows("SELECT sealed, secret FROM secrets ORDER BY name", vec![])?;
        assert!(rows.len() <= rules::SECRETS_MAX, "a vault keeps at most SECRETS_MAX secrets");
        let mut texts = Vec::with_capacity(rows.len());
        for row in &rows {
            texts.push(answered(row["sealed"].as_str().unwrap_or_default(), row["secret"].as_str().unwrap_or_default())?);
        }
        Ok(format!("{{\"secrets\":[{}]}}", texts.join(",")))
    }

    fn list_with_consents(&self) -> CellResult<String> {
        let rows = self.rows("SELECT sealed, secret FROM secrets ORDER BY name", vec![])?;
        assert!(rows.len() <= rules::SECRETS_MAX, "a vault keeps at most SECRETS_MAX secrets");
        let mut secrets = Vec::with_capacity(rows.len());
        for row in &rows {
            let text = answered(row["sealed"].as_str().unwrap_or_default(), row["secret"].as_str().unwrap_or_default())?;
            secrets.push(crate::json_text::<Secret>(&text).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?);
        }
        let consents = self.kept_consents()?;
        serde_json::to_string(&ListWithConsents { secrets, consents }).map_err(|e| CellError::host(e.to_string()))
    }

    /// `query`'s one count, `n`.
    fn count(&self, query: &str) -> CellResult<u64> {
        Ok(self.rows(query, vec![])?.first().and_then(|r| r["n"].as_u64()).unwrap_or(0))
    }

    /// Which secrets each of `b.agents` may use, toward which hosts (a
    /// `Usable` each), and the own keys held: `Names` as JSON.
    fn names(&self, b: &NamesAsk) -> CellResult<String> {
        let mut usable = vec![];
        for r in self.rows("SELECT name, secret FROM secrets ORDER BY name", vec![])? {
            let s: Bound = stored(&r)?;
            if s.connection.is_some() || s.hosts.is_empty() {
                continue;
            }
            let name = r["name"].as_str().unwrap_or_default();
            // each agent asked about that is named, in a life it may use it in
            for (a, _) in b.agents.iter().filter(|(a, life)| s.agents.contains(a) && rules::life_use(&s.lives.agents, a, life) != LifeUse::Not) {
                usable.push(Usable(a.clone(), name.to_string(), s.hosts.clone()));
            }
        }
        let own = self.rows("SELECT provider FROM own_keys WHERE sealed IS NOT NULL ORDER BY provider", vec![])?;
        let own = own.iter().filter_map(|r| r["provider"].as_str().map(str::to_string)).collect();
        serde_json::to_string(&Names(usable, own)).map_err(|e| CellError::host(e.to_string()))
    }

    /// Its person's own key for `provider` set from `put`, or removed (none,
    /// kept as removed: a computer's hand-over from before never puts one
    /// back), with the rules of `PUT …/key`: an own key's provider, and a
    /// key the swap may send. `OwnSet`'s JSON.
    async fn own_put(&self, provider: &str, put: Option<OwnPut>) -> CellResult<String> {
        if self.cfg.providers.get(provider).is_none_or(|p| p.kind != Kind::Own) {
            return Err(CellError::invalid(format!("{provider} takes no key of yours: only an own key's provider does")));
        }
        let key = match put {
            Some(put) => Some(own_signin::given(&put.key).ok_or_else(|| CellError::invalid(format!("a key is 1 to {} printable characters, with no space", own_signin::OWN_KEY_MAX_BYTES)))?),
            None => None,
        };
        let state = if key.is_some() { ProviderState::Set } else { ProviderState::NotSet };
        self.keep_own(vec![(provider.to_string(), key, js::now_ms())], false).await?;
        serde_json::to_string(&OwnSet { provider, state }).map_err(|e| CellError::host(e.to_string()))
    }

    /// The own keys a computer kept before the move (M16), each taken where
    /// its person has set or removed none here since (`keep_own`). The
    /// providers it took, as JSON. Taken again, it takes nothing. One no
    /// swap could send (no provider's name, or no printable key: none such
    /// was ever kept) is not taken, and logged by its provider alone; the
    /// rest are (Codex, #1345: one never stops the others).
    async fn hand_over(&self, keys: Vec<Handed>) -> CellResult<String> {
        if keys.len() > rules::SECRETS_MAX {
            return Err(CellError::invalid(format!("a hand-over is at most {} own keys", rules::SECRETS_MAX)));
        }
        let (keys, unsendable): (Vec<Handed>, Vec<Handed>) = keys.into_iter().partition(|Handed(p, k, _)| fragment_core::catalog::valid_name(p) && own_signin::key_ok(k));
        for Handed(provider, _, _) in &unsendable {
            console_error!("{{\"vault\":\"own-handover\",\"unsendable\":{:?}}}", provider.chars().take(64).collect::<String>());
        }
        let taken = self.keep_own(keys.into_iter().map(|Handed(p, k, at)| (p, Some(k), at)).collect(), true).await?;
        serde_json::to_string(&taken).map_err(|e| CellError::host(e.to_string()))
    }

    /// Own keys kept, each `(provider, key, set_at)`: sealed for this object,
    /// or `None` kept as removed (so a hand-over never puts it back). A
    /// hand-over's (`new_only`) only where nothing of its provider is held,
    /// checked again in the turn that keeps it, after the seals' waits, so
    /// what its person set meanwhile stands; and nothing once a wipe ended.
    /// The providers kept.
    async fn keep_own(&self, keys: Vec<(String, Option<String>, i64)>, new_only: bool) -> CellResult<Vec<String>> {
        let held = |p: &str| -> CellResult<bool> { Ok(new_only && !self.rows("SELECT provider FROM own_keys WHERE provider = ?", vec![p.into()])?.is_empty()) };
        let mut sealed = Vec::with_capacity(keys.len());
        for (provider, key, set_at) in keys {
            if held(&provider)? {
                continue;
            }
            let key = match key {
                Some(k) => Some(crate::keys::seal(&self.env, &self.scope(), k.as_bytes()).await?),
                None => None,
            };
            sealed.push((provider, key, set_at));
        }
        if self.wiped.get() {
            return Err(CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing"));
        }
        let mut kept = vec![];
        for (provider, key, set_at) in sealed {
            if held(&provider)? {
                continue;
            }
            self.sql().exec(
                "INSERT INTO own_keys (provider, sealed, set_at) VALUES (?, ?, ?) ON CONFLICT (provider) DO UPDATE SET sealed = excluded.sealed, set_at = excluded.set_at",
                vec![provider.as_str().into(), key.into(), SqlStorageValue::Integer(set_at)],
            )?;
            kept.push(provider);
        }
        Ok(kept)
    }

    /// Its person's own keys for `providers`, each opened or none, as JSON:
    /// for their computer's swap alone, which asks them as a request goes.
    async fn own_keys(&self, providers: Vec<String>) -> CellResult<String> {
        if providers.len() > fragment_core::swap::PLACEHOLDERS_MAX {
            return Err(CellError::invalid(format!("ask for at most {} own keys", fragment_core::swap::PLACEHOLDERS_MAX)));
        }
        let mut keys: Vec<Option<String>> = Vec::with_capacity(providers.len());
        for provider in &providers {
            let rows = self.rows("SELECT sealed FROM own_keys WHERE provider = ? AND sealed IS NOT NULL", vec![provider.as_str().into()])?;
            let Some(sealed) = rows.first().and_then(|r| r["sealed"].as_str()).map(str::to_string) else {
                keys.push(None);
                continue;
            };
            let opened = crate::keys::open(&self.env, &self.scope(), &sealed).await?;
            if let Some(resealed) = opened.resealed {
                // only over the value opened: its person may have set another meanwhile
                self.sql().exec("UPDATE own_keys SET sealed = ? WHERE provider = ? AND sealed = ?", vec![resealed.into(), provider.as_str().into(), sealed.into()])?;
            }
            keys.push(Some(String::from_utf8(opened.plaintext).map_err(|_| CellError::host("an own key that is not text"))?));
        }
        serde_json::to_string(&keys).map_err(|e| CellError::host(e.to_string()))
    }

    /// A sign-in to `provider`'s own key, begun (`fragment_core::
    /// own_signin`): a nonce and a verifier made, the verifier kept sealed
    /// under the nonce's hash until it expires; `Begun`'s JSON. Expired ones
    /// go first; with `SIGNINS_PENDING_MAX` under way, another is refused.
    async fn sign_in(&self, provider: &str) -> CellResult<String> {
        if self.cfg.providers.get(provider).is_none_or(|p| p.kind != Kind::Own || p.oauth.is_none()) {
            return Err(CellError::invalid(format!("{provider:?} is no own key signed in to here")));
        }
        let nonce = own_signin::nonce(&js::random_bytes::<{ own_signin::NONCE_BYTES }>());
        let verifier = own_signin::b64url(&js::random_bytes::<{ own_signin::VERIFIER_BYTES }>());
        let sealed = crate::keys::seal(&self.env, &self.scope(), verifier.as_bytes()).await?;
        // counted and kept in one turn, after the seal's wait
        if self.wiped.get() {
            return Err(CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing"));
        }
        let now = js::now_ms();
        self.sql().exec("DELETE FROM own_signins WHERE expires_at <= ?", vec![SqlStorageValue::Integer(now)])?;
        let pending = self.count("SELECT COUNT(*) AS n FROM own_signins")?;
        if pending >= own_signin::SIGNINS_PENDING_MAX as u64 {
            return Err(CellError::new(ErrorCode::RateLimited, format!("{pending} sign-ins are under way: finish one, or wait {} minutes", own_signin::SIGNIN_TTL_MS / 60_000)));
        }
        self.sql().exec(
            "INSERT INTO own_signins (nonce, provider, sealed, expires_at) VALUES (?, ?, ?, ?)",
            vec![own_signin::nonce_key(&nonce).into(), provider.into(), sealed.into(), SqlStorageValue::Integer(now + own_signin::SIGNIN_TTL_MS)],
        )?;
        let challenge = own_signin::challenge(&verifier);
        serde_json::to_string(&Begun(nonce, challenge)).map_err(|e| CellError::host(e.to_string()))
    }

    /// The sign-in `nonce` names, finished: gone at once (a replay finds
    /// nothing), and its verifier answered (JSON) if it was `provider`'s
    /// and is unexpired. None here at all is 404: one begun before the move
    /// is its computer's (`signed_in`, the router's).
    async fn signed_in(&self, provider: &str, nonce: &str) -> CellResult<String> {
        let key = own_signin::nonce_key(nonce);
        let rows = self.rows("SELECT provider, sealed, expires_at FROM own_signins WHERE nonce = ?", vec![key.as_str().into()])?;
        self.sql().exec("DELETE FROM own_signins WHERE nonce = ?", vec![key.into()])?;
        let row = rows.first().ok_or_else(|| CellError::new(ErrorCode::NotFound, "no sign-in of this one's is under way here"))?;
        if row["provider"] != provider || row["expires_at"].as_i64().is_none_or(|t| t <= js::now_ms()) {
            return Err(CellError::invalid("this sign-in is not one under way here (finished already, expired, or never made): connect again from settings"));
        }
        let sealed = row["sealed"].as_str().ok_or_else(|| CellError::host("a sign-in kept with no verifier"))?;
        let opened = crate::keys::open(&self.env, &self.scope(), sealed).await?;
        let verifier = String::from_utf8(opened.plaintext).map_err(|_| CellError::host("a sign-in's verifier that is not text"))?;
        serde_json::to_string(&verifier).map_err(|e| CellError::host(e.to_string()))
    }

    /// Each secret `b` names, filled for `b.agent`'s request to `b.host`:
    /// one bound to that agent, toward one of its hosts, as `Fills`' JSON. A
    /// value opens here and goes to the egress alone; a Nostr key signs
    /// here, and never leaves.
    async fn fill(&self, b: &FillAsk) -> CellResult<String> {
        if b.names.is_empty() || b.names.len() > fragment_core::swap::PLACEHOLDERS_MAX {
            return Err(CellError::invalid(format!("fill 1 to {} secrets", fragment_core::swap::PLACEHOLDERS_MAX)));
        }
        let mut out = Vec::with_capacity(b.names.len());
        for name in &b.names {
            // a grant from before lives were kept, bound to this life first;
            // from here to the value's open nothing yields
            self.bind_legacy(name, Grant::Agent, &b.agent, &b.life)?;
            let rows = self.rows("SELECT sealed, secret FROM secrets WHERE name = ?", vec![name.as_str().into()])?;
            let not_its = || CellError::new(ErrorCode::NotConnected, format!("{name} is no secret of {}'s: its person keeps it in their vault, for this agent (PUT /api/vault/{name})", b.agent));
            let row = rows.first().ok_or_else(not_its)?;
            let s: Bound = stored(row)?;
            if s.connection.is_some() || !s.agents.contains(&b.agent) {
                return Err(not_its());
            }
            if rules::life_use(&s.lives.agents, &b.agent, &b.life) != LifeUse::Its {
                return Err(not_lifes(name, &b.agent));
            }
            if s.hosts.is_empty() {
                return Err(CellError::new(ErrorCode::NotConnected, format!("{name} is parked: it goes to no host until its person sets one")));
            }
            if !s.hosts.contains(&b.host) {
                return Err(CellError::new(ErrorCode::Forbidden, format!("{name} goes to {}, not {}", s.hosts.join(", "), b.host)));
            }
            let (placing, _) = rules::placing(&s.place).map_err(|e| CellError::host(format!("a stored secret's place: {e}")))?;
            let sealed = row["sealed"].as_str().unwrap_or_default().to_string();
            let opened = crate::keys::open(&self.env, &self.scope(), &sealed).await?;
            if let Some(resealed) = opened.resealed {
                // only over the value opened: its person may have set another meanwhile
                self.sql().exec("UPDATE secrets SET sealed = ? WHERE name = ? AND sealed = ?", vec![resealed.into(), name.as_str().into(), sealed.into()])?;
            }
            let value = String::from_utf8(opened.plaintext).map_err(|_| CellError::host("a secret that is not text"))?;
            let (secret, signed) = match placing {
                Placing::Fill(_) => (value, false),
                Placing::Nip98 => (self.sign(&value, b)?, true),
            };
            out.push(Filled(secret, s.place, signed));
        }
        serde_json::to_string(&Fills { secrets: out }).map_err(|e| CellError::host(e.to_string()))
    }

    /// The secret bound to `app` under `key` (the name its code fills),
    /// for its fetch to `host`: `Lent`'s JSON, its value and its hosts. One
    /// secret binds an app's key (`binds_alone`), and none that signs
    /// (`fragment_core::vault::check`). No refusal names the secret or its
    /// hosts: an app's run is read by whoever may read the app, and both are
    /// its person's to know. A value opens here and goes to the app's egress
    /// alone.
    async fn lent(&self, LendAsk(app, life, key, host): LendAsk) -> CellResult<String> {
        let want = AppUse { app, key };
        // its life's alone: a name made again is lent none (the same words,
        // which name no secret: an app's run is read by whoever reads it)
        let lends_none = || CellError::new(ErrorCode::NotConnected, format!("its owner's vault lends {} no {}", want.app, want.key));
        let bound = |rows: &[Value]| -> CellResult<Option<usize>> {
            for (i, r) in rows.iter().enumerate() {
                if stored::<Bound>(r)?.apps.contains(&want) {
                    return Ok(Some(i));
                }
            }
            Ok(None)
        };
        let read = self.rows("SELECT name, secret FROM secrets ORDER BY name", vec![])?;
        let Some(at) = bound(&read)? else { return Err(lends_none()) };
        let name = read[at]["name"].as_str().unwrap_or_default().to_string();
        // a grant from before lives were kept, bound to this life first;
        // from here to the value's open nothing yields
        self.bind_legacy(&name, Grant::App, &want.app, &life)?;
        let rows = self.rows("SELECT name, sealed, secret FROM secrets WHERE name = ?", vec![name.as_str().into()])?;
        let row = rows.first().ok_or_else(lends_none)?;
        let s: Bound = stored(row)?;
        if !s.apps.contains(&want) || rules::life_use(&s.lives.apps, &want.app, &life) != LifeUse::Its {
            return Err(lends_none());
        }
        let name = name.as_str();
        if let Some(conn) = s.connection {
            if !self.cfg.providers.named(&conn.provider, true).is_some_and(|p| p.takes(&host).is_some()) {
                return Err(CellError::new(ErrorCode::Forbidden, format!("{} is lent toward other hosts than this fetch's", want.key)));
            }
            let Some(consent) = self.kept_consent(name)? else {
                return Err(CellError::new(
                    ErrorCode::Forbidden,
                    format!("{} access for {} needs approval again. Open Settings → Secrets to grant access again.", conn.provider, want.key),
                ));
            };
            return serde_json::to_string(&Lent::Connection(conn, consent)).map_err(|e| CellError::host(e.to_string()));
        }
        if s.hosts.is_empty() || !s.hosts.contains(&host) || s.place.sign.is_some() {
            return Err(CellError::new(ErrorCode::Forbidden, format!("{} is lent toward other hosts than this fetch's", want.key)));
        }
        let sealed = row["sealed"].as_str().unwrap_or_default().to_string();
        if sealed.is_empty() {
            return Err(CellError::host("a secret row has no sealed value"));
        }
        let opened = crate::keys::open(&self.env, &self.scope(), &sealed).await?;
        if let Some(resealed) = opened.resealed {
            // only over the value opened: its person may have set another meanwhile
            self.sql().exec("UPDATE secrets SET sealed = ? WHERE name = ? AND sealed = ?", vec![resealed.into(), name.into(), sealed.into()])?;
        }
        let value = String::from_utf8(opened.plaintext).map_err(|_| CellError::host("a secret that is not text"))?;
        serde_json::to_string(&Lent::Secret(value, s.hosts)).map_err(|e| CellError::host(e.to_string()))
    }

    /// The life each of `named` (fragments' names) holds now (fragment/
    /// calls.rs `LifeOf`), none for one no fragment holds: what a grant to
    /// them binds as it is set (FIN-678), asked side by side. One that
    /// cannot be asked fails the set, never grants it to no life.
    async fn lives_now(&self, named: &[&str]) -> CellResult<BTreeMap<String, Option<String>>> {
        let asked = named.iter().map(|n| crate::fragment::call(&self.env, n, &crate::fragment::calls::LifeOf {}));
        let mut lives = BTreeMap::new();
        for (n, life) in named.iter().zip(futures_util::future::join_all(asked).await) {
            lives.insert(n.to_string(), life?);
        }
        Ok(lives)
    }

    /// The lives a write grants: `given` (an ask's answer); else, for one
    /// naming the revision it read (`held`: Settings), each name `kept`
    /// already grants keeps its life, and each it adds or renews is granted
    /// its life now (`rules::edit_lives`), so an edit renews a grant to a
    /// fragment made again since only when its person turns it on again;
    /// else (the CLI's set again) each named fragment's life now
    /// (`lives_for`). Its caller checks `held` again in the turn that
    /// writes, so `kept` is the secret as that write finds it.
    async fn lives_granted(&self, kept: Option<&Secret>, checked: &rules::Checked, put: &PutSecret, given: Option<Lives>) -> CellResult<Lives> {
        if let Some(lives) = given {
            return Ok(lives);
        }
        if put.held.is_none() {
            return self.lives_for(checked).await;
        }
        let now = self.lives_now(&rules::edit_asks(kept, checked)).await?;
        Ok(rules::edit_lives(kept, checked, &now))
    }

    /// The lives a checked secret grants (`lives_now`): its agents' and its
    /// apps', each grant's own, every fragment asked once.
    async fn lives_for(&self, checked: &rules::Checked) -> CellResult<Lives> {
        let (agents, apps) = checked.named();
        let mut all: Vec<&str> = agents.iter().chain(apps.iter()).copied().collect();
        all.sort_unstable();
        all.dedup();
        let now = self.lives_now(&all).await?;
        let pick = |names: &[&str]| names.iter().map(|n| (n.to_string(), now[*n].clone())).collect();
        Ok(Lives { agents: pick(&agents), apps: pick(&apps) })
    }

    /// The secret `name`'s grant (`grant`) to `fragment`, from before lives
    /// were kept (`LifeUse::Binds`), bound to `life`, the one asking: the
    /// life holding the name, as master's release gave it. A life of the
    /// name's that ended since marked it as its own (`ended`), so it binds
    /// no life made after. Written over the row read alone, so what its
    /// person set meanwhile stands; in its caller's turn (nothing here
    /// yields). Any other grant, or a secret not held, is left to the use
    /// that reads it next.
    fn bind_legacy(&self, name: &str, grant: Grant, fragment: &str, life: &str) -> CellResult<()> {
        let rows = self.rows("SELECT secret FROM secrets WHERE name = ?", vec![name.into()])?;
        let Some(row) = rows.first() else { return Ok(()) };
        let mut secret: Secret = stored(row)?;
        let named = match grant {
            Grant::Agent => secret.agents.iter().any(|a| a == fragment),
            Grant::App => secret.apps.iter().any(|a| a.app == fragment),
        };
        if !named || rules::life_use(grant.of(&secret.lives), fragment, life) != LifeUse::Binds {
            return Ok(());
        }
        grant.of_mut(&mut secret.lives).insert(fragment.to_string(), Some(life.to_string()));
        let bound = serde_json::to_string(&secret).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
        self.sql().exec("UPDATE secrets SET secret = ? WHERE name = ? AND secret = ?", vec![bound.as_str().into(), name.into(), row["secret"].as_str().unwrap_or_default().into()])?;
        Ok(())
    }

    /// A life of the fragment `name` ended (`life`, its key: fragment.rs
    /// `delete`): every grant to the name from before lives were kept is
    /// marked as that life's (`fragment_core::vault::ended`), so the name
    /// made again binds none of it. In one turn. How many secrets it marked.
    fn ended(&self, Ended(name, life): Ended) -> CellResult<String> {
        if !fragment_proto::valid_fragment_name(&name) || life.is_empty() {
            return Err(CellError::invalid("an ended life is a fragment's name and its key"));
        }
        let mut marked = 0;
        for row in self.rows("SELECT name, secret FROM secrets ORDER BY name", vec![])? {
            let mut secret: Secret = stored(&row)?;
            if rules::ended(&secret.agents, &secret.apps, &mut secret.lives, &name, &life) {
                let text = serde_json::to_string(&secret).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
                self.sql().exec("UPDATE secrets SET secret = ? WHERE name = ?", vec![text.as_str().into(), row["name"].as_str().unwrap_or_default().into()])?;
                marked += 1;
            }
        }
        Ok(marked.to_string())
    }

    /// Every grant from before lives were kept (`rules::unbound`) bound once
    /// to the life holding its name now (`lives_now`, the fragments' word),
    /// or to none where no fragment holds it (`rules::bind_all`), so no use
    /// binds one after (FIN-1176). A secret at a time: its unbound names
    /// asked side by side (at most its agents and apps), each name once,
    /// then the secret read again and written in the turn after the asks,
    /// so one its person set meanwhile keeps the lives that set named. One
    /// that cannot be asked fails the run, its secret unwritten, for the
    /// registry to ask again; those bound before it stay bound. How many
    /// secrets it bound.
    async fn bind_all(&self) -> CellResult<String> {
        let read = |name: &str| -> CellResult<Option<Secret>> { self.rows("SELECT secret FROM secrets WHERE name = ?", vec![name.into()])?.first().map(stored).transpose() };
        let names: Vec<String> = self.rows("SELECT name FROM secrets ORDER BY name", vec![])?.iter().filter_map(|r| r["name"].as_str().map(str::to_string)).collect();
        let mut now: BTreeMap<String, Option<String>> = BTreeMap::new();
        let mut bound = 0u64;
        for name in &names {
            let Some(secret) = read(name)? else { continue };
            let ask: Vec<&str> = rules::unbound(&secret.agents, &secret.apps, &secret.lives).into_iter().filter(|n| !now.contains_key(*n)).collect();
            assert!(ask.len() <= rules::AGENTS_MAX + rules::APPS_MAX, "a secret names at most its agents and apps");
            if !ask.is_empty() {
                now.extend(self.lives_now(&ask).await?);
            }
            let Some(mut secret) = read(name)? else { continue };
            if rules::bind_all(&secret.agents, &secret.apps, &mut secret.lives, &now) {
                let text = serde_json::to_string(&secret).map_err(|e| CellError::host(format!("a secret's JSON: {e}")))?;
                self.sql().exec("UPDATE secrets SET secret = ? WHERE name = ?", vec![text.as_str().into(), name.as_str().into()])?;
                bound += 1;
            }
        }
        Ok(bound.to_string())
    }

    /// A NIP-98 event over `b`'s request, by the Nostr key `key`, as it goes
    /// in `Authorization: Nostr {}`: made now, its URL the request's to its
    /// host.
    fn sign(&self, key: &str, b: &FillAsk) -> CellResult<String> {
        let url = url::Url::parse(&b.url).map_err(|e| CellError::invalid(format!("a signed request's URL: {e}")))?;
        if url.scheme() != "https" || url.host_str() != Some(b.host.as_str()) {
            return Err(CellError::invalid(format!("a signed request goes over https to {}, not {}", b.host, b.url)));
        }
        let method = b.method.to_ascii_uppercase();
        if !matches!(method.as_str(), "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS") {
            return Err(CellError::invalid(format!("no method {method:?} to sign")));
        }
        if let Some(sha) = &b.body_sha256 {
            if sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c)) {
                return Err(CellError::invalid("a signed request's body hash is 64 hex"));
            }
        }
        let keys = fragment_nip98::Keys::from_secret_hex(key).ok_or_else(|| CellError::host("a stored Nostr key that is no key"))?;
        let header = keys.header_for_payload(&method, url.as_str(), b.body_sha256.as_deref(), js::now_ms() / 1000);
        let event = header.strip_prefix("Nostr ").ok_or_else(|| CellError::host("a NIP-98 header is `Nostr <event>`"))?;
        Ok(event.to_string())
    }

    /// `name` removed: `SecretRemoved`'s JSON.
    fn delete(&self, name: &str, held: Option<&str>) -> CellResult<String> {
        if let Some(read) = held {
            if self.held_at(name)?.1 != read {
                return Err(CellError::new(ErrorCode::Conflict, format!("{name} changed since you read it: look at it again")));
            }
        }
        let removed = !self.rows("SELECT name FROM secrets WHERE name = ?", vec![name.into()])?.is_empty();
        self.sql().exec("DELETE FROM secrets WHERE name = ?", vec![name.into()])?;
        self.delete_consent(name)?;
        serde_json::to_string(&SecretRemoved { name: name.to_string(), removed }).map_err(|e| CellError::host(e.to_string()))
    }

    /// Asks that waited past their time, ended so; and those ended an
    /// hour, forgotten. Each ask's read and write runs it first.
    fn expire(&self, now: i64) -> CellResult<()> {
        for (id, mut kept) in self.kept_asks()? {
            let state = if kept.state == AskState::Waiting && kept.expires <= now { AskState::Expired } else { kept.state };
            if state != AskState::Waiting && kept.expires <= now - rules::ASK_KEPT_MS {
                js::kv_delete(&self.raw, &format!("{ASK_KEY}{id}"))?;
            } else if state != kept.state {
                kept.state = state;
                self.keep_ask(&id, &kept)?;
            }
        }
        Ok(())
    }

    /// Every table made again empty, with the row that says it was wiped:
    /// a wipe's, its asks apart (`forget_asks`).
    fn wipe_tables(&self) -> CellResult<()> {
        let sql = self.sql();
        crate::schema::remake(sql.clone(), &fragment_core::migrate::VAULT)?;
        if !self.wiped.get() {
            sql.exec("INSERT INTO wiped (at) VALUES (?)", vec![SqlStorageValue::Integer(js::now_ms())])?;
        }
        self.wiped.set(true);
        Ok(())
    }

    /// Every ask kept, deleted.
    fn forget_asks(&self) -> CellResult<()> {
        for (key, _) in js::kv_list(&self.raw, ASK_KEY)? {
            js::kv_delete(&self.raw, &key)?;
        }
        Ok(())
    }

    fn kept_consent(&self, name: &str) -> CellResult<Option<rules::ConnectionConsent>> {
        js::kv_get(&self.raw, &format!("{CONSENT_KEY}{name}"))?
            .map(|text| crate::json_text(&text).map_err(|e| CellError::host(format!("a kept consent: {e}"))))
            .transpose()
    }

    fn kept_consents(&self) -> CellResult<BTreeMap<String, rules::ConnectionConsent>> {
        let mut out = BTreeMap::new();
        for (key, text) in js::kv_list(&self.raw, CONSENT_KEY)? {
            let name = key.strip_prefix(CONSENT_KEY).unwrap_or(&key).to_string();
            let consent = crate::json_text(&text).map_err(|e| CellError::host(format!("a kept consent: {e}")))?;
            out.insert(name, consent);
        }
        Ok(out)
    }

    fn keep_consent(&self, name: &str, consent: &rules::ConnectionConsent) -> CellResult<()> {
        let text = serde_json::to_string(consent).map_err(|e| CellError::host(format!("a consent's JSON: {e}")))?;
        js::kv_put(&self.raw, &format!("{CONSENT_KEY}{name}"), &text)
    }

    fn delete_consent(&self, name: &str) -> CellResult<()> {
        js::kv_delete(&self.raw, &format!("{CONSENT_KEY}{name}"))
    }

    fn forget_consents(&self) -> CellResult<()> {
        for (key, _) in js::kv_list(&self.raw, CONSENT_KEY)? {
            js::kv_delete(&self.raw, &key)?;
        }
        Ok(())
    }

    /// Every ask kept, by its id.
    fn kept_asks(&self) -> CellResult<Vec<(String, KeptAsk)>> {
        js::kv_list(&self.raw, ASK_KEY)?
            .into_iter()
            .map(|(key, text)| {
                let kept = crate::json_text(&text).map_err(|e| CellError::host(format!("a kept ask: {e}")))?;
                Ok((key.strip_prefix(ASK_KEY).unwrap_or(&key).to_string(), kept))
            })
            .collect()
    }

    /// The ask `id`, if kept.
    fn kept_ask(&self, id: &str) -> CellResult<Option<KeptAsk>> {
        js::kv_get(&self.raw, &format!("{ASK_KEY}{id}"))?.map(|text| crate::json_text(&text).map_err(|e| CellError::host(format!("a kept ask: {e}")))).transpose()
    }

    /// `kept` under the ask `id`, in place of what was.
    fn keep_ask(&self, id: &str, kept: &KeptAsk) -> CellResult<()> {
        let text = serde_json::to_string(kept).map_err(|e| CellError::host(format!("an ask's JSON: {e}")))?;
        js::kv_put(&self.raw, &format!("{ASK_KEY}{id}"), &text)
    }

    /// The ask `id`, ended `state` (saved, declined).
    fn end_ask(&self, id: &str, state: AskState) -> CellResult<()> {
        let mut kept = self.kept_ask(id)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no ask {id}")))?;
        kept.state = state;
        self.keep_ask(id, &kept)
    }

    /// The secret held under `name` and which one it is: its revision, the
    /// SHA-256 of its seal and what it says together (a new value or a
    /// change to its hosts, place, agents or apps changes it), `"none"` for none.
    fn held_at(&self, name: &str) -> CellResult<(Option<Secret>, String)> {
        let rows = self.rows("SELECT sealed, secret FROM secrets WHERE name = ?", vec![name.into()])?;
        let Some(row) = rows.first() else { return Ok((None, "none".into())) };
        Ok((Some(stored(row)?), revision_at(row)))
    }

    /// The ask `id`, if one is kept: its agent, what it asks, its expiry
    /// and its state, read after `expire`.
    fn ask_row(&self, id: &str) -> CellResult<Option<(Asked, i64, AskState)>> {
        let now = js::now_ms();
        self.expire(now)?;
        Ok(self.kept_ask(id)?.map(|k| (k.ask, k.expires, k.state)))
    }

    /// `SecretAsk`'s JSON, with its platform-origin deep link (`url`).
    fn ask_text(&self, id: &str, name: &str, state: AskState, expires_at: i64) -> CellResult<String> {
        let url = rules::ask_url(&self.cfg.platform(), id);
        serde_json::to_string(&SecretAsk { id: id.to_string(), name: name.to_string(), state, expires_at, url }).map_err(|e| CellError::host(e.to_string()))
    }

    /// An agent's ask, kept to wait on its person's card: checked as its
    /// answer will be (`rules::ask_ok`, and its hosts by `room`), the same agent's ask for the same
    /// name before it ended (one card for one secret), and refused past
    /// `ASKS_MAX` waiting. One turn: nothing here yields.
    fn ask(&self, asked: Asked) -> CellResult<String> {
        if self.wiped.get() {
            return Err(CellError::new(ErrorCode::Forbidden, "this person was wiped: their vault keeps nothing"));
        }
        let Asked(agent, _, _, a, _) = &asked;
        rules::ask_ok(a, &self.cfg.providers, self.cfg.egress_local).map_err(|e| CellError::invalid(e.to_string()))?;
        // held to the Vault as it is now, as its answer's write will be, so
        // its person is never asked to answer what that write would refuse:
        // a new secret's room among the Vault's, an Allow's own limits
        let held = self.held_at(&a.name)?.0;
        match &held {
            None => self.room_for_one_more()?,
            Some(h) => {
                // a Replace is held to the same: it grants as an Allow does
                let allow = AnswerAsk { held: String::new(), value: None, allow: true, replace: false };
                rules::answered(a, agent, Some(h), &allow).map_err(|e| CellError::invalid(e.to_string()))?;
            }
        }
        self.room(&a.name, &rules::ask_hosts(a, held.as_ref()))?;
        let now = js::now_ms();
        self.expire(now)?;
        let kept = self.kept_asks()?;
        if kept.len() >= rules::ASKS_KEPT_MAX {
            return Err(CellError::new(ErrorCode::RateLimited, format!("your person's vault keeps {} asks: wait an hour for the ended ones to go", rules::ASKS_KEPT_MAX)));
        }
        let mut waiting = 0;
        for (id, mut other) in kept.into_iter().filter(|(_, k)| k.state == AskState::Waiting) {
            if other.ask.0 == *agent && other.ask.3.name == a.name {
                other.state = AskState::Expired;
                self.keep_ask(&id, &other)?;
            } else {
                waiting += 1;
            }
        }
        if waiting >= rules::ASKS_MAX {
            return Err(CellError::new(ErrorCode::RateLimited, format!("your person has {} asks waiting: wait for one to be answered", rules::ASKS_MAX)));
        }
        let id = hex::encode(js::random_bytes::<16>());
        let expires = now + rules::ASK_TTL_MS;
        let name = a.name.clone();
        let mut asked = asked;
        let replace = std::mem::take(&mut asked.3.replace);
        self.keep_ask(&id, &KeptAsk { ask: asked, at: now, expires, state: AskState::Waiting, replace })?;
        self.ask_text(&id, &name, AskState::Waiting, expires)
    }

    /// The ask `id` as `agent`, who made it, reads it; anyone else's is none.
    fn asked(&self, id: &str, agent: &str) -> CellResult<String> {
        match self.ask_row(id)? {
            Some((Asked(by, _, _, a, _), expires, state)) if by == agent => self.ask_text(id, &a.name, state, expires),
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no ask {id} of {agent}'s"))),
        }
    }

    /// Its person's answer to the ask `id`: what they pasted (new secret),
    /// Allow (existing secret, keeping its sealed value), or Replace (the
    /// existing secret with what they pasted in its place), put under the
    /// Vault's own rules (`rules::answered`, then `put`), and the ask saved.
    /// It grants the asking agent the life it asked as, and keeps each other
    /// grant's life (`rules::answer_lives`); an agent of its name made again
    /// since it asked is another, so that ask ends (409) and grants nothing.
    /// One that ended or whose secret changed since the card showed it is
    /// refused (409), and a put refused leaves it waiting, its card saying
    /// why. The put's seal and its read of the lives it grants may yield
    /// (a Save's, an Allow's), so both the ask still waiting and the held
    /// revision are checked again in the turn that writes (a Decline,
    /// an expiry, an ask again, another answer or a secret edit meanwhile:
    /// 409, nothing written).
    async fn answer(&self, id: &str, a: AnswerAsk) -> CellResult<String> {
        let ended = |state: AskState| CellError::new(ErrorCode::Conflict, format!("this ask is {}: ask your agent to ask again", state.name()));
        let (Asked(agent, _, _, ask, life), expires, state) = self.ask_row(id)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no ask {id}")))?;
        if state != AskState::Waiting {
            return Err(ended(state));
        }
        // the agent that asked, as it asked: a fragment of its name made
        // again since is another, which this ask never named (FIN-678). It
        // ends the ask, read again after the lookup's wait in the turn that
        // writes, so an end meanwhile (a Decline) stands as it was given.
        if self.lives_now(&[agent.as_str()]).await?.get(&agent).cloned().flatten().as_deref() != Some(life.as_str()) {
            match self.ask_row(id)? {
                Some((_, _, AskState::Waiting)) => self.end_ask(id, AskState::Expired)?,
                Some((_, _, state)) => return Err(ended(state)),
                None => return Err(CellError::new(ErrorCode::NotFound, format!("no ask {id}"))),
            }
            return Err(CellError::new(ErrorCode::Conflict, format!("{agent} was made again since it asked: ask it to ask again")));
        }
        let changed = || CellError::new(ErrorCode::Conflict, format!("{} changed since its card showed it: look at the card again", ask.name));
        let (held, revision) = self.held_at(&ask.name)?;
        if a.held != revision {
            return Err(changed());
        }
        let put = rules::answered(&ask, &agent, held.as_ref(), &a).map_err(|e| CellError::invalid(e.to_string()))?;
        let lives = rules::answer_lives(held.as_ref(), &put, &agent, &life);
        let still = || -> CellResult<()> {
            match self.ask_row(id)? {
                Some((_, _, AskState::Waiting)) => {}
                Some((_, _, state)) => return Err(ended(state)),
                None => return Err(CellError::new(ErrorCode::NotFound, format!("no ask {id}"))),
            }
            match self.held_at(&ask.name)?.1 == revision {
                true => Ok(()),
                false => Err(changed()),
            }
        };
        self.put(&ask.name, &put, None, Some(&still), Some(lives)).await?;
        self.end_ask(id, AskState::Saved)?;
        self.ask_text(id, &ask.name, AskState::Saved, expires)
    }

    /// Its person's Decline of the ask `id`; again, or
    /// one that ended, it answers as it stands.
    fn decline(&self, id: &str) -> CellResult<String> {
        let (Asked(_, _, _, ask, _), expires, state) = self.ask_row(id)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no ask {id}")))?;
        if state != AskState::Waiting {
            return self.ask_text(id, &ask.name, state, expires);
        }
        self.end_ask(id, AskState::Declined)?;
        self.ask_text(id, &ask.name, AskState::Declined, expires)
    }

    /// The asks still waiting, oldest first, each its card: `NoticeList`'s
    /// JSON (`rules::ask_notice`), with its field or, not `fields`, its
    /// link (`rules::linked`).
    fn notices(&self, fields: bool) -> CellResult<String> {
        let now = js::now_ms();
        let mut waiting: Vec<(String, KeptAsk)> = self.kept_asks()?.into_iter().filter(|(_, k)| k.state == AskState::Waiting && k.expires > now).collect();
        waiting.sort_by_key(|(_, k)| k.at);
        let mut notices = Vec::with_capacity(waiting.len());
        for (id, KeptAsk { ask: Asked(by, title, picture, mut ask, _), expires, replace, .. }) in waiting {
            ask.replace = replace;
            let (held, revision) = self.held_at(&ask.name)?;
            let card = rules::ask_notice(&id, &ask, &by, &title, picture, expires, (held.as_ref(), &revision));
            notices.push(if fields { card } else { rules::linked(card, &rules::ask_url(&self.cfg.platform(), &id)) });
        }
        serde_json::to_string(&fragment_proto::notice::NoticeList { notices, changelog: None }).map_err(|e| CellError::host(e.to_string()))
    }
    /// A wipe's calls (docs/api.md, Operators; wipe.rs): `view` →
    /// `{wiped, held}`; `end` → `{wiped, held}`: every table made again
    /// empty, with the row that says it was wiped, every ask it keeps
    /// deleted, and its held connections set aside for the wipe's
    /// connections step, in one step. Again, it changes nothing.
    fn wipe(&self, route: &str) -> CellResult<String> {
        // a secret, an own key, or an ask kept: a vault that refuses its
        // schema may be one from before its own keys' step, with no such
        // table (Codex, #1345)
        let held = || -> CellResult<bool> {
            let own = self.rows("SELECT provider FROM own_keys WHERE sealed IS NOT NULL LIMIT 1", vec![]).is_ok_and(|r| !r.is_empty());
            Ok(own || !self.rows("SELECT name FROM secrets LIMIT 1", vec![])?.is_empty() || !js::kv_list(&self.raw, ASK_KEY)?.is_empty() || !js::kv_list(&self.raw, CONSENT_KEY)?.is_empty() || self.holds_held()?)
        };
        match route {
            "view" => Ok(format!("{{\"wiped\":{},\"held\":{}}}", self.wiped.get(), held()?)),
            "end" => {
                let had = held()?;
                // its held connections set aside first, out of every use,
                // for the wipe's connections step to revoke at their
                // providers and delete (held.rs `set_aside`): so a wipe cut
                // between the two never forgets one unrevoked as a wiped
                // Vault's next request would; then its tables, and its asks
                // (kept apart from them), in the same turn
                self.set_aside()?;
                self.wipe_tables()?;
                self.forget_asks()?;
                self.forget_consents()?;
                assert!(!held()?, "a wiped vault holds nothing");
                Ok(format!("{{\"wiped\":true,\"held\":{had}}}"))
            }
            other => Err(CellError::new(ErrorCode::NotFound, format!("no wipe route {other}"))),
        }
    }
}

/// `text`'s SHA-256, as hex: a stored secret's seal says which value it
/// holds (a new seal's random nonce always changes it); with what the
/// secret says, which grant (`held_at`).
fn revision_of(sealed: &str) -> String {
    use sha2::Digest;
    hex::encode(sha2::Sha256::digest(sealed.as_bytes()))
}

/// A kept secret's revision: its seal and what it says, together.
fn revision_at(row: &Value) -> String {
    revision_of(&format!("{}\n{}", row["sealed"].as_str().unwrap_or_default(), row["secret"].as_str().unwrap_or_default()))
}
/// `text` (a stored `Secret` JSON object, with no `revision` field) beside
/// `sealed`, as its caller reads it: with its revision, as hex.
fn answered(sealed: &str, text: &str) -> CellResult<String> {
    let rev = revision_of(&format!("{sealed}\n{text}"));
    let prefix = text.trim_end().strip_suffix('}').ok_or_else(|| CellError::host("a stored secret is not a JSON object"))?;
    Ok(format!("{prefix},\"revision\":\"{rev}\"}}"))
}

/// A use by another life of the name's (one made again since) than the one
/// `name` was granted to.
fn not_lifes(name: &str, fragment: &str) -> CellError {
    CellError::new(ErrorCode::NotConnected, format!("{name} was set for an earlier {fragment}, deleted since: its person sets it again for this one (PUT /api/vault/{name})"))
}

/// What a row's kept `Secret` says, read as `T`.
fn stored<T: serde::de::DeserializeOwned>(row: &Value) -> CellResult<T> {
    crate::json_text(row["secret"].as_str().unwrap_or_default()).map_err(|e| CellError::host(format!("a stored secret: {e}")))
}
