//! The test levers, `/api/test/*` (docs/api.md, Test levers):
//! the router sends a request here only once it has checked the fleet's
//! test secret is set and that the request carries it
//! (`fragment_core::levers`); to anyone else they are no route.
//!
//!   POST /api/test/signin   {email, paidCalls?}: an e2e person's platform session
//!   POST /api/test/people   {after?}: the e2e people, a page at a time (the sweep's)
//!   POST /api/test/ledger   {identity, op, …}: a lever on that person's ledger
//!   POST /api/test/keys     {fragment, op, …}: seal or open as that fragment
//!   POST /api/test/fragment {fragment, op, …}: a lever on that fragment
//!   POST /api/test/computer {computer, op, …}: a lever on that computer (kill, saves, fail-saves, hang-backups, alive-check, always-on, fail-restore, fpac, fpac-head, fpac-saves, fpac-move-fail, clock)
//!   POST /api/test/vault    {person, op}: a lever on that person's Vault (as-before-lives, bind)
//!   POST /api/test/registry {…}: a lever on the registry (the whole deployment's)
//!   POST /api/test/mail     {to, subject, text}: one message, as the platform sends it
//!
//! And one hook no route takes: on a local fleet, a request's
//! `fragment_e2e_release` cookie names the release it is answered as
//! (`answered_release`), so a browser meets a deploy.
//!
//! An e2e person signs in by an `@e2e.test` email under the e2e issuer, so
//! no real sign-in ever reaches them, and is made a seat whose paid calls
//! (model calls and AI steps) are capped at what the request asks for, at
//! most `levers::E2E_PAID_CALLS_MAX` and none unless asked: a hosted run
//! on real models spends only the budget it lends out.
//!
//! On a branch deployment (a preview, `Config::levers_scoped`) the levers
//! reach the e2e's own things alone: fragments labelled `e2e-…`, e2e
//! people's ledgers and computers; the registry's (the whole deployment's)
//! and the mail lever (a preview's mail is real) are no route; and a day makes at most `levers::E2E_PEOPLE_DAILY_MAX` e2e
//! people and lends them at most `levers::E2E_PAID_CALLS_DAILY_MAX` paid
//! calls. A fragment lever that acts as or for someone (`member` adds them
//! with no yes of theirs, `records` posts as them: `levers::acting_for`)
//! acts there only for an e2e person or their agent, on a fragment an e2e
//! person owns (`acts_for_e2e`). The fragment's other levers check its
//! label alone: they reach any fragment labelled `e2e-…`, which a label
//! does not reserve, though they act as no one. A secret that leaked
//! spends that much, and adds no real person anywhere nor posts as one.

use fragment_core::{levers, npub};
use fragment_proto::computer::valid_computer_id;
use fragment_proto::ledger::{Plan, SetPlan};
use fragment_proto::{limits, ErrorCode};
use serde::{Deserialize, Serialize};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::computer::calls::{self as computer_calls, ViewOwner};
use crate::fragment::calls::{Call, FragmentLever, KeysLever, Whose};
use crate::registry::calls;
use crate::{ask_registry, check_name, json_answer, ledger, no_route, read_body, ReadJson};

/// The ledger command that makes an e2e person a seat: one id, so signing
/// the same person in again sets nothing twice.
const E2E_SEAT_ID: &str = "e2e-seat";

/// The cookie a request on a local fleet with a test secret names the
/// release it is answered as in (docs/api.md, Test levers): a browser's,
/// so one browser meets a deploy and no one else's answers change.
const RELEASE_COOKIE: &str = "fragment_e2e_release";

/// The release the platform's own host names in its answer to `req`
/// (`x-fragment-deploy`, the shell's page's meta: docs/api.md, The shell):
/// its own, `FRAGMENT_DEPLOY_ID`, or on a local fleet with a test secret
/// the one the request's `RELEASE_COOKIE` names, as a deploy would. Calls
/// between the Worker and its objects keep its own (`routed`): only what
/// a browser reads changes. A preview's and production's answers are
/// their own, whatever a request carries.
pub(crate) fn answered_release(cfg: &Config, req: &Request) -> String {
    let cookies = (cfg.test_hooks && !cfg.levers_scoped).then(|| req.headers().get("cookie").ok().flatten()).flatten().unwrap_or_default();
    let named = fragment_core::site::cookie(&cookies, RELEASE_COOKIE).filter(|id| fragment_core::release::valid(id));
    named.unwrap_or(&cfg.deploy_id).to_string()
}

/// `POST /api/test/signin`.
#[derive(Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
struct SignIn {
    email: String,
    /// The paid calls to cap them at from now; none keeps the cap they
    /// have (a new person's: none lent).
    #[serde(default)]
    paid_calls: Option<u64>,
}

/// Its answer: the platform session's token (the cookie's value), whose
/// person it is, and whether this sign-in made them.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SignedIn {
    session: String,
    identity: String,
    created: bool,
    paid_calls: u64,
}

/// The lever `rest` names (after `/api/test/`), on a fleet whose secret
/// the request carried.
pub async fn route(mut req: Request, env: &Env, cfg: &Config, rest: &[&str]) -> CellResult<Response> {
    assert!(cfg.test_hooks, "the router sends a lever only on a fleet with a test secret");
    let max_body = if rest == ["inbound-email"] { 4 * 1024 * 1024 } else { limits::BODY_MAX_BYTES };
    let body = read_body(&mut req, max_body).await?;
    match (req.method(), rest) {
        (Method::Post, ["signin"]) => {
            let asked: SignIn = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            json_answer(&sign_in(env, asked).await?)
        }
        (Method::Post, ["people"]) => {
            let hook: calls::E2ePeople = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            json_answer(&ask_registry(env, &calls::TestHook::E2ePeople(hook)).await?)
        }
        (Method::Post, ["ledger"]) => {
            // `{identity, op, …}`: a lever on that person's ledger (ledger.rs `TestHook`)
            let mut fields: ledger::TestHookFields = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let identity = fields.identity.take().ok_or_else(|| CellError::invalid("body: missing field `identity`"))?;
            let hook = ledger::TestHook::try_from(fields).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            // a person's, or an org's (`org:<id>`) where levers reach everyone
            let org = fragment_core::ledger::org::Payer::parse(&identity).is_some_and(|p| matches!(p, fragment_core::ledger::org::Payer::Org(_)));
            if !npub::is_identity(&identity) && !(org && !cfg.levers_scoped) {
                return Err(CellError::invalid("name an identity (or, unscoped, an org's ledger: org:<id>)"));
            }
            if cfg.levers_scoped && !is_e2e(env, &identity).await? {
                return Err(CellError::new(ErrorCode::Forbidden, "on a preview, the ledger levers reach e2e people alone"));
            }
            if matches!(hook, ledger::TestHook::GateHeard) {
                // the router's gate, where model calls ask
                return json_answer(&ledger::gate_heard(&identity));
            }
            if matches!(hook, ledger::TestHook::ForgetGate) {
                // the router's isolate's gate; the ledger forgets its own
                ledger::forget_gate();
            }
            json_answer(&ledger::ask(env, &identity, &hook).await?)
        }
        (Method::Post, ["vault"]) => {
            /// `{person, op}`: a lever on that person's Vault: `as-before-lives`
            /// leaves every grant of its naming no life, as a release before
            /// lives were kept set them, and `bind` binds them as the
            /// registry's sweep asks it to (vault.rs `bind_all`), each
            /// answering how many secrets it changed.
            #[derive(Deserialize)]
            struct VaultLever {
                person: String,
                op: String,
            }
            let lever: VaultLever = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if !npub::is_identity(&lever.person) {
                return Err(CellError::invalid("name a person by their npub"));
            }
            if cfg.levers_scoped && !is_e2e(env, &lever.person).await? {
                return Err(CellError::new(ErrorCode::Forbidden, "on a preview, the Vault levers reach e2e people alone"));
            }
            let changed: u64 = match lever.op.as_str() {
                "as-before-lives" => crate::routed::ask_object(env, "VAULT", &lever.person, "vault/as-before-lives", &()).await?,
                "bind" => crate::vault::bind_all(env, &lever.person).await?,
                op => return Err(CellError::invalid(format!("no Vault lever {op:?}: as-before-lives, bind"))),
            };
            json_answer(&serde_json::json!({ "changed": changed }))
        }
        (Method::Post, ["list"]) => {
            /// `{identity, op}`: a lever on that identity's list (principal.rs `test_lever`).
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct TestList {
                identity: String,
                op: String,
            }
            let t: TestList = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if !npub::is_identity(&t.identity) || !t.op.chars().all(|c| c.is_ascii_lowercase() || c == '-') {
                return Err(CellError::invalid("name an identity, and a lever's op"));
            }
            if cfg.levers_scoped {
                // an agent's list is reached through its owner, an e2e person
                let who = ask_registry(env, &calls::Lookup { who: t.identity.clone() }).await?;
                let person = who.owner.clone().unwrap_or_else(|| t.identity.clone());
                if !is_e2e(env, &person).await? {
                    return Err(CellError::new(ErrorCode::Forbidden, "on a preview, the list levers reach e2e people's lists (and their agents') alone"));
                }
            }
            crate::principal::pass(env, &t.identity, &crate::principal::calls::ListLever { op: t.op }).await
        }
        (Method::Post, ["export"]) => {
            /// `{identity, op, steps?}`: a lever on that person's export (export.rs `export_lever`).
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct TestExport {
                identity: String,
                op: String,
                #[serde(default)]
                steps: Option<u32>,
            }
            let t: TestExport = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if !npub::is_identity(&t.identity) {
                return Err(CellError::invalid("name a person's identity"));
            }
            if cfg.levers_scoped && !is_e2e(env, &t.identity).await? {
                return Err(CellError::new(ErrorCode::Forbidden, "on a preview, the export levers reach e2e people's exports alone"));
            }
            crate::principal::pass(env, &t.identity, &crate::principal::calls::ExportLever { op: t.op, steps: t.steps }).await
        }
        (Method::Post, [hook @ ("keys" | "fragment")]) => {
            /// The fragment a lever's body names (the rest is the fragment's to read).
            #[derive(Deserialize)]
            struct TestTarget {
                fragment: String,
            }
            let target: TestTarget = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            check_name(&target.fragment)?;
            if cfg.levers_scoped && !levers::is_e2e_fragment(&target.fragment) {
                return Err(CellError::new(ErrorCode::Forbidden, format!("on a preview, the fragment levers reach the e2e's own fragments ({}…) alone", levers::E2E_LABEL_PREFIX)));
            }
            let lever: serde_json::Value = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if cfg.levers_scoped && *hook == "fragment" {
                let op = lever["op"].as_str().unwrap_or_default();
                if let Some(field) = levers::acting_for(op) {
                    let named = lever[field].as_str().ok_or_else(|| CellError::invalid(format!("{op} names its `{field}`")))?;
                    acts_for_e2e(env, &target.fragment, named).await?;
                }
            }
            match *hook {
                "keys" => crate::fragment::pass(env, &target.fragment, &KeysLever(lever)).await,
                _ => crate::fragment::pass(env, &target.fragment, &FragmentLever(lever)).await,
            }
        }
        (Method::Post, ["computer"]) => {
            /// `{computer, op, times?, on?, ms?, freeze?,
            /// generation?, agent?, row?, provider?, key?, month?, total?, free?, data?, save?}`: a lever on that computer (computer.rs, `lever`):
            /// `times` is `fail-saves`', `fail-starts`', `fail-unhold`'s and
            /// `fail-takeover-destroys`', `on` is `always-on`'s, `hold-saves`'
            /// and `hold-work`'s, `ms` is
            /// `hang-backups`', `alive-check`'s, `slow-tell`'s, `slow-start-tell`'s,
            /// `stall-failing-start`'s, `alarm-in`'s and `clock`'s, `freeze` is `alive-check`'s,
            /// `generation` is `exit`'s, `agent`
            /// and `row` are `legacy-grants`', `provider` is `legacy-own-key`'s
            /// and `legacy-sign-in`'s, `key` is `legacy-own-key`'s,
            /// `row` and `month` `legacy-uses`', `total`, `free` and `data` are `disk`'s,
            /// `save` is `fail-restore`'s, `path` is `damage`'s, `head` is
            /// `fpac-head`'s.
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct TestComputer {
                computer: String,
                op: String,
                #[serde(default)]
                times: Option<u32>,
                #[serde(default)]
                on: Option<bool>,
                #[serde(default)]
                ms: Option<u32>,
                #[serde(default)]
                freeze: Option<bool>,
                #[serde(default)]
                generation: Option<u64>,
                #[serde(default)]
                agent: Option<String>,
                #[serde(default)]
                row: Option<serde_json::Value>,
                #[serde(default)]
                provider: Option<String>,
                #[serde(default)]
                key: Option<String>,
                #[serde(default)]
                month: Option<String>,
                #[serde(default)]
                total: Option<u64>,
                #[serde(default)]
                free: Option<u64>,
                /// `disk`'s: what its `/data` restores to.
                #[serde(default)]
                data: Option<u64>,
                /// `fail-restore`'s: the number of the save whose restores fail.
                #[serde(default)]
                save: Option<u64>,
                /// `damage`'s: its bridge's path whose next `times` answers come damaged.
                #[serde(default)]
                path: Option<String>,
                /// `fpac-head`'s: a head its disk takes as its newest.
                #[serde(default)]
                head: Option<String>,
                /// `fpac-objects`': the life whose objects it lists.
                #[serde(default)]
                epoch: Option<u64>,
                /// `fpac-move-fail`'s: the step its next move fails at.
                #[serde(default)]
                step: Option<String>,
            }
            let t: TestComputer = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if !valid_computer_id(&t.computer) {
                return Err(CellError::invalid("a computer's id is computer:<24 hex>"));
            }
            if cfg.levers_scoped {
                let view: ViewOwner = crate::computer::call_as(env, &t.computer, &computer_calls::View {}).await?;
                if !is_e2e(env, &view.owner).await? {
                    return Err(CellError::new(ErrorCode::Forbidden, "on a preview, the computer levers reach e2e people's computers alone"));
                }
            }
            if t.op == "exit" {
                // the runtime's own report that start `generation`'s
                // container exited (`computer/exited`), sent as it sends it
                let generation = t.generation.ok_or_else(|| CellError::invalid("exit names its generation"))?;
                return crate::json_response::json_passed(crate::computer::bytes(env, &t.computer, &computer_calls::Exited { generation, why: None }).await?);
            }
            let lever = computer_calls::Lever { op: t.op, times: t.times, on: t.on, ms: t.ms, freeze: t.freeze, agent: t.agent, row: t.row, provider: t.provider, key: t.key, month: t.month, path: t.path, total: t.total, free: t.free, data: t.data, save: t.save, head: t.head, epoch: t.epoch, step: t.step };
            crate::json_response::json_passed(crate::computer::bytes(env, &t.computer, &lever).await?)
        }
        // the registry is the whole deployment's: a preview's is everyone's
        (Method::Post, ["registry"]) if cfg.levers_scoped => Err(no_route("/api/test/registry")),
        (Method::Post, ["registry"]) => {
            let hook: calls::TestHook = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            // the e2e people's own levers are routes of their own
            if matches!(hook, calls::TestHook::E2eSignIn(_) | calls::TestHook::E2ePeople(_) | calls::TestHook::E2eIs(_)) {
                return Err(CellError::invalid("sign e2e people in at /api/test/signin, and list them at /api/test/people"));
            }
            json_answer(&ask_registry(env, &hook).await?)
        }
        // the move's object is the whole deployment's, as the registry is
        (Method::Post, ["door"]) => {
            /// `{door, op, …}`: a lever on that SimpleX door (cell/door.mjs,
            /// its `lever`): its object's own, its body passed on whole.
            #[derive(Deserialize)]
            struct TestDoor {
                door: String,
            }
            let asked: TestDoor = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            // a connector's door (its name and its life's digits), or one
            // the lever starts by a fragment's name alone
            let of = fragment_core::door::door_of(&asked.door).ok_or_else(|| CellError::invalid("door: a connector's door (fragment_core::door::door_id), or a fragment's name"))?;
            if cfg.levers_scoped && !levers::is_e2e_fragment(of) {
                return Err(CellError::new(ErrorCode::Forbidden, "on a preview, the door lever reaches e2e doors alone"));
            }
            let text = std::str::from_utf8(&body).map_err(|_| CellError::invalid("body: not UTF-8"))?;
            crate::routed::send(env, "SIMPLEX_DOOR", &asked.door, crate::routed::internal_request("door/lever", text)?).await
        }
        // the blob store's put (`js::blob_put`) of `text` named by `sha`,
        // under a test key of its own, and whether anything was kept
        // there: never, for bytes `sha` does not name, whatever comes of
        // the step after (Codex's round on 6f714bbde)
        (Method::Post, ["blob-put"]) if cfg.levers_scoped => Err(no_route("/api/test/blob-put")),
        (Method::Post, ["blob-put"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct TestBlobPut {
                text: String,
                sha: String,
            }
            let t: TestBlobPut = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            if !fragment_core::blob::valid_sha(&t.sha) {
                return Err(CellError::invalid("sha: a SHA-256 in hex"));
            }
            let key = format!("test/blob-put/{}", t.sha);
            let source = worker::web_sys::Response::new_with_opt_buffer_source(Some(&js_sys::Uint8Array::from(t.text.as_bytes()))).map_err(|_| CellError::host("a body of bytes"))?;
            let stream = source.body().ok_or_else(|| CellError::host("a body of bytes"))?;
            let digest = crate::js::blob_put(env, &key, stream, t.text.len() as u64, &t.sha).await?;
            let kept = crate::js::blob_head(env, &key).await?.is_some();
            crate::js::blob_delete(env, crate::js::BLOBS, &[key]).await?;
            json_answer(&serde_json::json!({ "digest": digest, "kept": kept }))
        }
        (Method::Post, ["migrations"]) if cfg.levers_scoped => Err(no_route("/api/test/migrations")),
        (Method::Post, ["migrations"]) => crate::migrations::lever(env, cfg, &body).await,
        // a preview's mail goes out for real: only the fake's is a test's
        (Method::Post, ["mail"]) if cfg.levers_scoped => Err(no_route("/api/test/mail")),
        (Method::Post, ["mail"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields)]
            struct TestMail {
                to: String,
                subject: String,
                text: String,
            }
            let asked: TestMail = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let mail = crate::mail::Mail { to: asked.to, subject: asked.subject, text: asked.text };
            json_answer(&serde_json::json!({ "messageId": crate::mail::send(env, cfg.mailing(), &mail).await? }))
        }
        (Method::Post, ["inbound-email"]) => {
            #[derive(Deserialize)]
            #[serde(deny_unknown_fields, rename_all = "camelCase")]
            struct TestInboundEmail {
                from: String,
                to: String,
                #[serde(default)]
                raw: Option<String>,
                #[serde(default)]
                raw_base64: Option<String>,
            }
            let asked: TestInboundEmail = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
            let raw_bytes = match (asked.raw, asked.raw_base64) {
                (Some(text), None) => text.into_bytes(),
                (None, Some(b64)) => {
                    use base64::Engine as _;
                    base64::engine::general_purpose::STANDARD
                        .decode(b64.as_bytes())
                        .map_err(|e| CellError::invalid(format!("rawBase64: {e}")))?
                }
                _ => return Err(CellError::invalid("provide exactly one of `raw` or `rawBase64`")),
            };
            if cfg.levers_scoped {
                let Some(recipient) = crate::inbound_email::recipient(cfg, &asked.to) else {
                    return Err(CellError::new(ErrorCode::Forbidden, "on a preview, inbound-email reaches test fragments alone"));
                };
                if !levers::is_e2e_fragment(&recipient.fragment) {
                    return Err(CellError::new(ErrorCode::Forbidden, format!("on a preview, inbound-email reaches test fragments ({}…) alone", levers::E2E_LABEL_PREFIX)));
                }
                // Test input supplies its own authentication headers. A real
                // owner's agent must never be reachable by name alone.
                let whose = crate::fragment::call(env, &recipient.fragment, &Whose { principal: String::new() }).await?;
                if !person_is_e2e(env, &whose.owner).await? {
                    return Err(CellError::new(ErrorCode::Forbidden, "inbound-email needs a test owner"));
                }
            }
            let reply = crate::inbound_email::deliver(env, cfg, &asked.from, &asked.to, &raw_bytes).await?;
            json_answer(&reply)
        }
        (m, _) => Err(CellError::new(fragment_proto::ErrorCode::NotFound, format!("no lever {} /api/test/{}", m.as_ref(), rest.join("/")))),
    }
}

/// An e2e person's session: the registry signs them in (making them the
/// first time), then their ledger makes them a seat with `paid_calls` paid
/// calls at most. Again for the same email: the same person, a new
/// session, and the cap set anew when asked; a sign-in that asks none (a
/// sweep's, beside runs still spending) leaves it as it is.
async fn sign_in(env: &Env, asked: SignIn) -> CellResult<SignedIn> {
    if !levers::valid_e2e_email(&asked.email) {
        return Err(CellError::invalid(format!(
            "an e2e person's email is <name>@{} (a name of 1-{} lower-case letters, digits, `.`, `_` and `-`)",
            levers::E2E_EMAIL_DOMAIN,
            levers::E2E_EMAIL_NAME_BYTES_MAX
        )));
    }
    let lent = asked.paid_calls.unwrap_or(0);
    if lent > levers::E2E_PAID_CALLS_MAX {
        return Err(CellError::invalid(format!("an e2e person makes at most {} paid calls", levers::E2E_PAID_CALLS_MAX)));
    }
    let signed: calls::E2eSignedIn = crate::ask_registry_as(env, &calls::TestHook::E2eSignIn(calls::E2eSignIn { email: asked.email, paid_calls: lent })).await?;
    assert!(npub::is_identity(&signed.identity), "the registry answers an identity");
    ledger::ask(env, &signed.identity, &SetPlan { id: E2E_SEAT_ID.into(), plan: Plan::Seat }).await?;
    let cap = ledger::ask(env, &signed.identity, &ledger::TestHook::PaidCalls { max: asked.paid_calls }).await?;
    let paid_calls = cap["max"].as_u64().ok_or_else(|| CellError::host(format!("the ledger's paid-calls cap: {cap}")))?;
    assert!(asked.paid_calls.is_none_or(|asked| asked == paid_calls), "the ledger holds the cap it was given");
    Ok(SignedIn { session: signed.token, identity: signed.identity, created: signed.created, paid_calls })
}

/// On a branch deployment, whether a fragment lever that acts as or for
/// `named` (an npub, a key or an email: `levers::acting_for`) may: the
/// fragment's owner and `named` are each an e2e person or one's agent
/// (`levers::acts_for`), or a 403 that says why.
async fn acts_for_e2e(env: &Env, fragment: &str, named: &str) -> CellResult<()> {
    let mut whose = crate::fragment::pass(env, fragment, &Whose { principal: String::new() }).await?;
    if whose.status_code() != 200 {
        return Err(CellError::new(ErrorCode::NotFound, format!("no fragment {fragment}")));
    }
    let whose: <Whose as Call>::Answer = whose.read_json().await?;
    let owner_is_e2e = person_is_e2e(env, &whose.owner).await?;
    let named_is_e2e = owner_is_e2e && person_is_e2e(env, named).await?;
    levers::acts_for(owner_is_e2e, named_is_e2e).map_err(|why| CellError::new(ErrorCode::Forbidden, why.message()))
}

/// Whether the person behind `who` (an npub, a key or an email; an
/// agent's owner) is an e2e person.
async fn person_is_e2e(env: &Env, who: &str) -> CellResult<bool> {
    let found = ask_registry(env, &calls::Lookup { who: who.to_string() }).await?;
    is_e2e(env, levers::person_behind(&found.id, found.owner.as_deref())).await
}

/// Whether the registry knows `identity` as an e2e person.
async fn is_e2e(env: &Env, identity: &str) -> CellResult<bool> {
    let answer = ask_registry(env, &calls::TestHook::E2eIs(identity.to_string())).await?;
    answer["e2e"].as_bool().ok_or_else(|| CellError::host(format!("the registry's answer to who is an e2e person: {answer}")))
}
