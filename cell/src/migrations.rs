//! The finite.computer move (FIN-463; docs/migrations.md): one
//! `Migrations` Durable Object, named `migrations`, owns every old agent's
//! move. It holds the roster's rows, each move (`fragment_core::migrations`,
//! a pure machine it asks for every change, stored as plain columns), the
//! mover's mailbox and uploads, and the one clock: its alarm, which wakes
//! at the earliest deadline of any move. Everyone else is asked; nothing
//! else holds a copy.
//!
//! The router's half is here too: the mover's routes
//! (`/api/migrations/mover/*`, signed by the key the deployment's
//! `migrations.mover` names, and no other), the new agent's
//! (`/api/migrations/stages/*`: its own stage, while it imports), and the
//! operators' (`/api/admin/migrations`, the whole admin surface). After a
//! pass of its deadlines, the alarm sends what it queued: each routine that
//! starts an import, and the deletion of each stage done with. A deployment with no
//! `migrations` answers none of them. Removable whole (the debt ledger's
//! "The finite.computer move").
//!
//! Lean by structure (the cell's Wasm budget): the router reads no body of
//! the mover's but a complete's, and passes each on as text to one call of
//! the object's, named by its path (`migrations/<op>/<args>`), with no
//! envelope to encode or decode; the object answers synchronously and asks
//! no one; the router does what waits (the registry, R2 through the
//! export's own multipart shims in js.rs) in boxed steps, one copy each,
//! and passes the object's answers on unread.

use std::cell::RefCell;
use std::future::Future;
use std::pin::Pin;
use std::rc::Rc;

use fragment_core::migrations::{self as machine, Col, Effect, Move, Refused, Step};
use fragment_nip98::Payload;
use fragment_proto::migrations::{
    parse_stage, stage_prefix, valid_old, AdminAct, Handoff, Mailbox, MoveAt, MoveState, Offer, OfferYes, Offers, Report, Reported, RosterRow, RosterTaken, StageCompleted, StageDone, StagePart, StageParts, MAILBOX_MAX, MANIFEST_MAX_BYTES,
    PARTS_MAX, PART_MAX_BYTES, ROSTER_AGENTS_MAX, ROSTER_PEOPLE_MAX, SecretKind, STAGE_FORMAT, STAGE_MANIFEST, STAGE_ZIP, TEXT_MAX_BYTES,
};
use fragment_proto::notice::NoticeList;
use fragment_proto::{limits, valid_fragment_name, ErrorCode, IdentityKind, Reason};
use serde::Deserialize;
use serde_json::value::RawValue;
use serde_json::{json, Value};
use worker::wasm_bindgen::{JsCast, JsValue};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::calls::{LifeOf, Routine, Whose};
use crate::js;

/// The one object's name.
pub(crate) const NAME: &str = "migrations";
/// The bucket stages are kept in (docs/migrations.md, "The stage"): the
/// platform's alone, through its binding.
pub(crate) const STAGE: &str = "STAGE";
/// Moves an operator's list answers at once.
const PAGE: usize = 100;
/// Moves one alarm pass looks at: the rest at the next, a second later.
const PASS_MAX: usize = 200;
const AGAIN_MS: i64 = 1_000;
/// The roster's word on one old agent (`RosterAgent`), kept whole for the
/// page that offers it, at most.
const OFFER_MAX_BYTES: usize = 64 * 1024;
/// Staff's acts (`AdminAct`'s `op`).
const ACTS: [&str; 5] = ["retry", "restart-old", "retire", "withdraw", "include"];
/// Stages one alarm pass deletes, and the pages of keys of each: one, so
/// at most 1,000 objects a stage a pass (R2 lists and deletes 1,000 a
/// call; docs/migrations.md, "Deletion").
const SWEEPS_A_PASS: i64 = 4;
const SWEEP_PAGES: usize = 1;
/// Routines one pass sends, the tries each gets, and the wait after a
/// failed one (doubling).
const ROUTINES_A_PASS: i64 = 16;
const ROUTINE_TRIES: i64 = 5;
const ROUTINE_RETRY_MS: i64 = 30_000;
/// A person's pages told of a change to their moves, at most, by one call
/// (a roster may change many): the rest read theirs as they reconnect.
const TELLS_MAX: usize = 32;
/// An old agent's picture, read for its person (`…/picture`): its bytes at
/// most, and the kinds a page shows (never SVG, which runs script).
const PICTURE_MAX_BYTES: usize = 1024 * 1024;
const PICTURE_TYPES: [&str; 4] = ["image/png", "image/jpeg", "image/webp", "image/gif"];
/// A person's notices when the move has none for them.
const NO_NOTICES: &[u8] = br#"{"notices":[]}"#;
/// On a read of a stage the move took as its import's word (a minute apart
/// at most: `machine::heard`): the agent's egress holds its computer while
/// it runs (computer.rs `egress_api`, `Event::Worked`), so a copy left
/// running after its turn ended isn't cut by a sleep (FIN-868).
pub(crate) const HEARD: &str = "x-fragment-import-heard";

/// A move's columns (`fragment_core::migrations::COLUMNS`), as SQL names
/// and binds them, and the queries built of them: whole at compile time.
macro_rules! columns {
    () => {
        "old, workos_id, state, reason, held_from, phase, attempt, agent, command, seq, since_ms, progress_ms, staged_ms, routine_ms, routines, opened, expires_ms, by_staff, generation, why, dropped, arrived, deadline_ms"
    };
}
macro_rules! marks {
    () => {
        "?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?"
    };
}
/// A move as staff read it: states and sizes, never a stage's bytes; and
/// staff's why while they keep it out (the will-not-move list).
macro_rules! admin_row {
    () => {
        "SELECT m.old, m.workos_id, p.person, m.agent, m.state, m.reason, m.phase, m.attempt,
    CASE WHEN m.command IS NULL THEN NULL ELSE m.old || ':' || m.attempt || ':' || m.command END AS command,
    m.since_ms, m.deadline_ms, m.staged_ms, CASE WHEN m.by_staff = 1 THEN COALESCE(m.why, '') END AS why
    FROM moves m LEFT JOIN people p ON p.workos_id = m.workos_id"
    };
}
/// The unasked, whom a roster withdraws and the cutoff archives.
macro_rules! unasked {
    () => {
        "state IN ('listed', 'open', 'later', 'never')"
    };
}
const INSERT_MOVE: &str = concat!("INSERT INTO moves (", columns!(), ", offer) VALUES (", marks!(), ", ?)");
const UPDATE_MOVE: &str = concat!("UPDATE moves SET (", columns!(), ") = (", marks!(), ") WHERE old = ?");
const ADMIN_PAGE: &str = concat!(admin_row!(), " WHERE m.old > ? ORDER BY m.old LIMIT ?");
const ADMIN_ONE: &str = concat!(admin_row!(), " WHERE m.old = ?");
/// What a roster that does not name them withdraws: the unasked, and
/// staff's withdrawn it has not dropped yet.
const DROPPABLE: &str = concat!("SELECT * FROM moves WHERE ", unasked!(), " OR (state = 'withdrawn' AND by_staff = 1 AND dropped = 0)");
const UNASKED_FIRST: &str = concat!("SELECT * FROM moves WHERE ", unasked!(), " ORDER BY old LIMIT ?");
const UNASKED_COUNT: &str = concat!("SELECT COUNT(*) AS n FROM moves WHERE ", unasked!());

// ---- the router's half

/// A step of the router's that waits, boxed: awaited by reference, so its
/// code is one copy however many routes take it.
type Waits<'a, T> = Pin<Box<dyn Future<Output = CellResult<T>> + 'a>>;

fn not_mover() -> CellError {
    CellError::new(ErrorCode::Forbidden, "only the deployment's mover (migrations.mover) calls this")
}

/// `/api/migrations/…`: the mover's routes, its signature checked against
/// the deployment's `migrations.mover` before anything is done.
pub(crate) async fn route(mut req: Request, env: &Env, cfg: &Config, url: &Url, rest: &[&str]) -> CellResult<Response> {
    let Some(m) = &cfg.migrations else { return Err(crate::no_route(url.path())) };
    if let (Method::Put, ["mover", "stages", stage, "parts", n]) = (req.method(), rest) {
        return part(req, env, url, &m.mover, stage, n).await;
    }
    if let ["stages", stage, op] = rest {
        return stage_route(req, env, cfg, url, stage, op).await;
    }
    if let ["offers", old, op] = rest {
        return offer_route(req, env, cfg, url, old, op).await;
    }
    if let ["offers"] = rest {
        return offer_route(req, env, cfg, url, "", "").await;
    }
    let ["mover", tail @ ..] = rest else { return Err(crate::no_route(url.path())) };
    let bytes = crate::read_body(&mut req, limits::BODY_MAX_BYTES).await?;
    if crate::authenticate(&req, url, Payload::Read(&bytes))? != m.mover {
        return Err(not_mover());
    }
    let body = text(bytes)?;
    let op = match (req.method(), tail) {
        (Method::Post, ["stages", stage, "complete"]) => return complete(env, stage, body).await,
        (Method::Put, ["roster"]) => "roster".to_string(),
        (Method::Get, ["mailbox"]) => "mailbox".to_string(),
        (Method::Post, ["agents", old, "secrets"]) => {
            old_ok(old)?;
            return handoff(env, old, body).await;
        }
        (Method::Post, ["agents", old, "report"]) => {
            old_ok(old)?;
            format!("report/{old}")
        }
        (Method::Get, ["stages", stage, "parts"]) => format!("parts/{stage}"),
        _ => return Err(crate::no_route(url.path())),
    };
    pass(env, op, body).await
}

/// `/api/admin/migrations…`, for an operator (`by`, checked by the caller):
/// the moves, a page at a time (`GET`), and staff's act on one (`POST
/// …/{old}` `AdminAct {op}`).
pub(crate) async fn admin(env: &Env, cfg: &Config, by: &str, method: Method, rest: &[&str], url: &Url, body: &[u8]) -> CellResult<Response> {
    if cfg.migrations.is_none() {
        return Err(crate::no_route(url.path()));
    }
    let op = match (method, rest) {
        (Method::Get, []) => {
            let after = query(url, "after");
            if !after.is_empty() {
                old_ok(&after)?;
            }
            format!("list/{after}")
        }
        (Method::Post, [old]) => {
            old_ok(old)?;
            let AdminAct { op, why } = crate::json_body(body)?;
            if !ACTS.contains(&op.as_str()) {
                return Err(CellError::invalid(format!("an act is one of {}", ACTS.join(", "))));
            }
            // who, then a withdrawal's why (the object checks it)
            return pass(env, format!("act/{old}/{op}"), format!("{by}\n{}", why.unwrap_or_default())).await;
        }
        (m, _) => return Err(CellError::new(ErrorCode::NotFound, format!("no route {} /api/admin/migrations/{}", m.as_ref(), rest.join("/")))),
    };
    pass(env, op, by.to_string()).await
}

/// `POST /api/test/migrations`: the levers the `move` lane needs and no
/// route gives: the object's clock (`clock {offsetMs}`, its supervisor
/// run then), a person's answers until their page lands (`answer {old,
/// answer, agent?}`, `visit {who}`: an email or npub), and what `STAGE`
/// holds under a prefix (`objects {prefix}`: its keys, never its bytes).
pub(crate) async fn lever(env: &Env, cfg: &Config, body: &[u8]) -> CellResult<Response> {
    if cfg.migrations.is_none() {
        return Err(crate::no_route("/api/test/migrations"));
    }
    let mut v: Value = crate::json_body(body)?;
    let who = |w: &Value| {
        let who = w.as_str().unwrap_or_default().to_string();
        async move { crate::ask_registry(env, &crate::registry::calls::Lookup { who }).await }
    };
    match v["op"].as_str() {
        Some("objects") => {
            let (keys, _) = js::blob_list(env, STAGE, v["prefix"].as_str().unwrap_or_default()).await?;
            return crate::json_answer(&json!({ "keys": keys }));
        }
        Some("visit") => return visit(env, cfg, &who(&v["who"]).await?.id).await,
        // Yes binds an agent of the person's own: whose it is, the registry's
        Some("answer") if v["answer"] == "yes" => {
            let agent = who(&v["agent"]).await?;
            v["agent"] = json!(agent.id);
            v["owner"] = json!(agent.owner);
        }
        _ => {}
    }
    pass(env, "test".into(), v.to_string()).await
}

/// Whom a roster names as `person`: the WorkOS user they sign in as, or,
/// on a deployment that binds by email (`by_email`: a box), their email's
/// key (`fragment_core::migrations::email_key`), the email they sign in
/// with here as the registry keeps it (their latest sign-in's, which the
/// box's own door vouched for). Asked of the registry each time, never
/// copied ahead. `None`: neither.
#[inline(never)]
fn subject<'a>(env: &'a Env, cfg: &'a Config, person: &'a str) -> Waits<'a, Option<String>> {
    Box::pin(async move {
        if cfg.migrations.as_ref().is_some_and(|m| m.by_email) {
            let profiles = crate::ask_registry(env, &crate::registry::calls::Profiles { ids: vec![person.to_string()], emails_of: vec![person.to_string()] }).await?;
            return Ok(profiles.profiles.get(person).and_then(|p| p.email.as_deref()).and_then(machine::email_key));
        }
        crate::connections::workos_user(env, cfg, person).await
    })
}

/// Whether this deployment binds people by email (a box).
fn by_email(cfg: &Config) -> bool {
    cfg.migrations.as_ref().is_some_and(|m| m.by_email)
}

/// On a box, the path segment naming the key of the email `person` holds
/// now (`subject`): their answers and reads of an offer are to that
/// email's row alone, so one whose email passed to another person answers
/// none of the rows it names now. Elsewhere nothing: a WorkOS user is one
/// person's for good. One with no email has no offer of theirs (404).
async fn held(env: &Env, cfg: &Config, person: &str) -> CellResult<String> {
    if !by_email(cfg) {
        return Ok(String::new());
    }
    let key = subject(env, cfg, person).await?.ok_or_else(|| CellError::new(ErrorCode::NotFound, "no offer of yours: you signed in with no email a roster names"))?;
    Ok(format!("/{key}"))
}

/// A person opening the move (F6's page; until it lands, the levers'
/// `visit`): the old agents the roster names them by (`subject`), bound to
/// them. Who they are is the registry's, asked then, not copied ahead.
pub(crate) async fn visit(env: &Env, cfg: &Config, person: &str) -> CellResult<Response> {
    let subject = subject(env, cfg, person).await?.ok_or_else(|| CellError::new(ErrorCode::Conflict, "this person signed in with no WorkOS user, or no email, a roster names"))?;
    // a WorkOS user's id is of the old ids' alphabet (an email's key is by
    // construction): a path segment as it is
    if !valid_old(&subject) {
        return Err(CellError::host("a WorkOS user's id is not one"));
    }
    let bound: Bound = crate::json_body(&ask(env, format!("bind/{subject}"), person.to_string()).await?)?;
    if bound.comp {
        comp(env, person, &subject).await?;
    }
    crate::json_answer(&bound)
}

/// The move's comp (F5), once a person: a comped seat with no end, which
/// lasts until staff end it or place them in an org (one they hold
/// already, theirs, is left as it is), then Migrations told, so no visit
/// gives it again. Cut off anywhere, the next visit does it again, the
/// registry answering the same comp as it did. No credit: the seat
/// includes its month's (`fragment_core::ledger::SEAT_INCLUDED`).
async fn comp(env: &Env, person: &str, subject: &str) -> CellResult<()> {
    let profiles = crate::ask_registry(env, &crate::registry::calls::Profiles { ids: vec![person.to_string()], emails_of: vec![person.to_string()] }).await?;
    let email = profiles.profiles.get(person).and_then(|p| p.email.clone()).ok_or_else(|| CellError::host(format!("{person} has no email to comp")))?;
    let comp = fragment_proto::org::CompSeat { email, kind: fragment_proto::org::SeatKind::Seat, org: None, until_ms: None };
    match crate::ask_registry(env, &crate::registry::orgs::CompSeatCall { by: NAME.into(), comp }).await.map(|_| ()) {
        // a seat of theirs already (paid, or another kind): theirs, as it
        // is. Any other refusal is no seat: told nothing, the next visit
        // tries again
        Err(e) if e.reason == Some(Reason::HoldsSeat) => console_log!("migrations.comp: {person} holds a seat: {:?}", e.code),
        r => {
            r?;
        }
    }
    ask(env, format!("comped/{subject}"), String::new()).await?;
    Ok(())
}

/// `GET /api/notices`, the move's part (`notices::route`): `person`'s open
/// moves, each an offer that must be answered. A person it does not know
/// yet is bound first, by the WorkOS user they sign in as (asked of the
/// registry once: then they are known, roster or not, and a roster after
/// offers their rows at once). One with no WorkOS user, or whose user is
/// another person's here, is told nothing. Its bytes, a `NoticeList`.
pub(crate) async fn notices(env: &Env, cfg: &Config, person: &str) -> CellResult<Vec<u8>> {
    if cfg.migrations.is_none() {
        return Ok(NO_NOTICES.to_vec());
    }
    Ok(of_person(env, cfg, "notices", person).await?.unwrap_or_else(|| NO_NOTICES.to_vec()))
}

/// The object's `op` for `person` (`notices`, `offers`): asked as they are,
/// and, when it does not know them yet, asked again with whom a roster
/// names them by (`subject`: the registry's, asked once), which binds
/// them. On a box, asked with the email they hold now each time: an email
/// may pass to another person, and a person is answered what their own
/// email's row offers (`held`). `None`: it knows them by nothing a roster
/// names.
async fn of_person(env: &Env, cfg: &Config, op: &str, person: &str) -> CellResult<Option<Vec<u8>>> {
    if !by_email(cfg) {
        let told = ask(env, op.into(), person.to_string()).await?;
        if !told.is_empty() {
            return Ok(Some(told));
        }
    }
    match subject(env, cfg, person).await? {
        Some(subject) if valid_old(&subject) => Ok(Some(ask(env, op.into(), format!("{person}\n{subject}")).await?).filter(|t| !t.is_empty())),
        _ => Ok(None),
    }
}

/// `/api/migrations/offers/{old}/…`: the person's own answers to an offer
/// (`later`, `never`, `ask-again`; `yes {agent}`, an agent of their own,
/// from `/move`), and its picture, read for them. The object says whether
/// the move is theirs.
fn offer_route<'a>(mut req: Request, env: &'a Env, cfg: &'a Config, url: &'a Url, old: &'a str, op: &'a str) -> Waits<'a, Response> {
    Box::pin(async move {
        let bytes = crate::read_body(&mut req, limits::BODY_MAX_BYTES).await?;
        let who = crate::signer(env, &req, url, &bytes).await?.identity;
        if who.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "an offer is its person's to answer"));
        }
        // their moves (`/move`): opened (POST), binding them and giving the comp
        if old.is_empty() {
            if req.method() == Method::Post {
                visit(env, cfg, &who.id).await?;
            }
            let listed = of_person(env, cfg, "offers", &who.id).await?.unwrap_or_else(|| br#"{"offers":[]}"#.to_vec());
            return crate::json_passed(listed);
        }
        old_ok(old)?;
        let held = held(env, cfg, &who.id).await?;
        match (req.method(), op) {
            (Method::Get, "picture") => picture(cfg, text(ask(env, format!("picture/{old}{held}"), who.id).await?)?).await,
            (Method::Post, "later" | "never" | "ask-again") => pass(env, format!("answer/{old}/{op}{held}"), who.id).await,
            (Method::Post, "yes") => {
                let OfferYes { agent, chat } = crate::json_body(&bytes)?;
                // the chat its import is to run in, named by its routine: its
                // name alone is checked, as the agent's owner may post such a
                // routine on its `tasks` already (FIN-702)
                if chat.as_deref().is_some_and(|c| !valid_fragment_name(c)) {
                    return Err(CellError::invalid("a Yes names its chat by a fragment's full name"));
                }
                let agent = crate::ask_registry(env, &crate::registry::calls::Lookup { who: agent }).await?;
                let owner = agent.owner.filter(|_| agent.kind == IdentityKind::Agent).unwrap_or_default();
                pass(env, format!("answer/{old}/yes{held}"), format!("{}\n{}\n{owner}\n{}", who.id, agent.id, chat.unwrap_or_default())).await
            }
            _ => Err(crate::no_route(url.path())),
        }
    })
}

/// An old agent's picture, as the roster names it, read for its person:
/// https alone (http too on a local fleet, whose pictures are its own), an
/// image a page shows, within `PICTURE_MAX_BYTES`.
async fn picture(cfg: &Config, at: String) -> CellResult<Response> {
    let none = || CellError::new(ErrorCode::NotFound, "this old agent has no picture to show");
    let local = cfg.test_hooks && !cfg.levers_scoped;
    if !(at.starts_with("https://") || (local && at.starts_with("http://"))) {
        return Err(none());
    }
    let mut resp = Fetch::Url(Url::parse(&at).map_err(|_| none())?).send().await.map_err(|e| CellError::new(ErrorCode::UpstreamFailed, format!("the picture did not answer: {e}")))?;
    let kind = resp.headers().get("content-type")?.unwrap_or_default();
    let kind = kind.split(';').next().unwrap_or_default().trim().to_ascii_lowercase();
    if resp.status_code() != 200 || !PICTURE_TYPES.contains(&kind.as_str()) {
        return Err(CellError::new(ErrorCode::UpstreamFailed, format!("the picture answered {} ({kind})", resp.status_code())));
    }
    let (bytes, cut) = crate::cs::read_answer(&mut resp, PICTURE_MAX_BYTES).await?;
    if cut {
        return Err(CellError::too_large("a picture", PICTURE_MAX_BYTES + 1, PICTURE_MAX_BYTES));
    }
    let h = Headers::new();
    h.set("content-type", &kind)?;
    // kept by no cache: its URL is the same for whoever signs in next on
    // this browser, and the shell reads it with its own header anyway
    h.set("cache-control", "no-store")?;
    h.set("x-content-type-options", "nosniff")?;
    Ok(Response::from_bytes(bytes)?.with_headers(h))
}

/// One call into the object (`migrations/<op>`, `body` its text), asked
/// again while it refuses this release (it did nothing then): its answer's
/// bytes, or its refusal.
#[inline(never)]
fn ask(env: &Env, op: String, body: String) -> Waits<'_, Vec<u8>> {
    Box::pin(async move { crate::routed::object_answer(env, "MIGRATIONS", NAME, &format!("migrations/{op}"), body).await })
}

/// `ask`, its answer passed on as it is, unread.
#[inline(never)]
fn pass(env: &Env, op: String, body: String) -> Waits<'_, Response> {
    Box::pin(async move { crate::json_passed(ask(env, op, body).await?) })
}

/// `/api/migrations/stages/{stage}/…`: a new agent's own stage, signed as
/// itself (its computer's egress signs so). The object says whether the
/// stage is that agent's to read now: only the agent its person's Yes
/// bound, while the move imports it. `open` answers its manifest; `zip`
/// its bytes, whole or by a range; `copy` one range of them into a
/// fragment's blobs; `done` ends the import.
fn stage_route<'a>(mut req: Request, env: &'a Env, cfg: &'a Config, url: &'a Url, stage: &'a str, op: &'a str) -> Waits<'a, Response> {
    Box::pin(async move {
        let bytes = crate::read_body(&mut req, limits::BODY_MAX_BYTES).await?;
        if (req.method(), op) == (Method::Post, "copy") {
            // as the agent, or for its owner (`for`): the fragment it writes
            // is often its owner's, as a fragment's own routes take it
            let who = crate::signer_for(env, &req, url, &bytes).await?;
            return copy(env, cfg, url, stage, who).await;
        }
        let agent = crate::signer(env, &req, url, &bytes).await?.identity.id;
        match (req.method(), op) {
            (Method::Post, "open") => pass(env, format!("open/{stage}/{agent}"), String::new()).await,
            (Method::Get, "zip") => {
                let (key, heard) = readable(env, stage, &agent).await?;
                let range = req.headers().get("range")?;
                let zip = js::blob_get(env, STAGE, &key, range.as_deref()).await?.ok_or_else(|| CellError::host(format!("stage {stage} imports, and its zip is gone")))?;
                heard_said(crate::blobs::ranged(zip, "application/zip", None)?, heard)
            }
            (Method::Post, "done") => pass(env, format!("done/{stage}/{agent}"), text(bytes)?).await,
            _ => Err(crate::no_route(url.path())),
        }
    })
}

/// `POST …/copy?into=&offset=&bytes=`: one range of the stage's zip (a
/// file's bytes, or a part of them) into the blobs of `into`, on the
/// platform: never through the agent's computer, which may hold far less
/// than its stage (2026-11-18: a 47 GB import failed on 20 GB). Hashed as
/// R2 reads it, with its CRC-32 (the zip's own check, which the caller
/// compares with the entry's: a damaged one is never taken for the file),
/// then read again into `into`'s blob upload as the agent (or for its
/// owner): the fragment checks the caller edits it, and the hash again as
/// the bytes arrive. Answers `StageCopied`: the blob, by its bytes'
/// SHA-256, and their CRC-32.
fn copy<'a>(env: &'a Env, cfg: &'a Config, url: &'a Url, stage: &'a str, who: crate::routed::Signed) -> Waits<'a, Response> {
    Box::pin(async move {
        let into = crate::named_fragment(&query(url, "into"))?;
        let number = |k: &str| query(url, k).parse::<u64>().map_err(|_| CellError::invalid(format!("a copy's {k} is a number of bytes")));
        let (offset, len) = (number("offset")?, number("bytes")?);
        let most = cfg.uploads_for(who.identity.kind).upload_max_bytes;
        if len == 0 {
            return Err(CellError::invalid("a copy holds a byte at least"));
        }
        if len > most {
            return Err(CellError::too_large("a copy", len as usize, most as usize));
        }
        let (key, heard) = readable(env, stage, &who.identity.id).await?;
        let gone = || CellError::host(format!("stage {stage} imports, and its zip is gone"));
        let size = js::object_size(env, STAGE, &key).await?.ok_or_else(gone)?;
        let end = offset.checked_add(len).filter(|e| *e <= size).ok_or_else(|| CellError::invalid(format!("bytes {offset} to {offset}+{len} are past the zip's {size}")))?;
        let range = format!("bytes={offset}-{}", end - 1);
        let (sha, crc) = js::digest_and_crc(js::blob_get(env, STAGE, &key, Some(&range)).await?.ok_or_else(gone)?.body).await?;
        let body = js::blob_get(env, STAGE, &key, Some(&range)).await?.ok_or_else(gone)?.body;
        let routed = crate::routed::Routed { name: into, url: url.clone(), signed: Some(who), credential: None };
        let stored = crate::stream_to(env, routed, Method::Put, &format!("/api/blobs/{sha}"), body, len).await?;
        if stored.status_code() != 200 {
            return Ok(stored);
        }
        // `StageCopied`, its hash 64 hex
        heard_said(crate::json_passed(format!("{{\"sha256\":\"{sha}\",\"bytes\":{len},\"crc32\":{crc}}}").into_bytes())?, heard)
    })
}

/// Whether `agent` may read `stage` now (else the object's refusal): its
/// zip's key, and whether this read is its import's word (`HEARD`).
fn readable<'a>(env: &'a Env, stage: &'a str, agent: &'a str) -> Waits<'a, (String, bool)> {
    Box::pin(async move {
        let at = text(ask(env, format!("readable/{stage}/{agent}"), String::new()).await?)?;
        Ok(match at.split_once('\n') {
            Some((key, _)) => (key.to_string(), true),
            None => (at, false),
        })
    })
}

/// A stage read's answer, saying it was its import's word (`HEARD`).
fn heard_said(mut r: Response, heard: bool) -> CellResult<Response> {
    if heard {
        r.headers_mut().set(HEARD, "1")?;
    }
    Ok(r)
}

/// The mover's hand-off of an old agent's secrets (F11): the object says
/// whether its command takes these kinds now, and whose Vault and agent
/// they are for (it never sees a value); each value goes from here
/// straight into that Vault, bound to the new agent's fragment, once per
/// old agent and kind: the Vault keeps its receipt in the turn that puts
/// it, so the same hand-off again, cut short or beside another, puts
/// nothing (a person may have moved one out since). One the Vault refuses
/// (its rules, a full Vault, a name another agent's secret holds) is left
/// out of the answer; a Vault that could not be asked fails the call, and
/// the mover tries again. No value is logged or put in an error: a body
/// that does not read is refused in words of its own, never serde's,
/// which quote what they read.
fn handoff<'a>(env: &'a Env, old: &'a str, body: String) -> Waits<'a, Response> {
    Box::pin(async move {
        let h: Handoff = serde_json::from_slice(body.as_bytes()).map_err(|_| CellError::invalid("a hand-off is {command, items: [{kind, value}]}, its kinds telegram_bot_token, openrouter_key and nostr_nsec"))?;
        drop(body);
        let kinds = machine::handoff_kinds(&h).map_err(refused)?;
        let named = kinds.iter().map(|k| k.as_str()).collect::<Vec<_>>().join(",");
        let at = text(ask(env, format!("handoff/{old}"), format!("{}\n{named}", h.command)).await?)?;
        let (person, agent) = at.split_once('\n').ok_or_else(|| CellError::host("a hand-off's Vault"))?;
        let fragment = agent_fragment(env, agent).await?;
        let mut handed = vec![];
        for item in &h.items {
            let put = match machine::vault_secret(item.kind, &fragment, &item.value) {
                Some((name, put)) => crate::vault::hand_off(env, person, &name, &format!("{old} {}", item.kind.as_str()), &put).await,
                None => Err(CellError::invalid("not a Nostr key")),
            };
            match put {
                Ok(_) => handed.push(format!("\"{}\"", item.kind.as_str())),
                // refused by its rules: left on the old platform
                Err(e) if e.code.status() < 500 => console_log!("migrations.handoff: {old} {} refused ({})", item.kind.as_str(), e.code.status()),
                Err(e) => return Err(e),
            }
        }
        // `HandedOff`, its kinds fixed words
        crate::json_passed(format!("{{\"handed\":[{}]}}", handed.join(",")).into_bytes())
    })
}

/// The agent fragment `agent` (an identity) was made from: where its
/// routines go, and what its Vault secrets name.
#[inline(never)]
fn agent_fragment<'a>(env: &'a Env, agent: &'a str) -> Waits<'a, String> {
    Box::pin(async move {
        let profiles = crate::ask_registry(env, &crate::registry::calls::Profiles { ids: vec![agent.to_string()], emails_of: vec![] }).await?;
        profiles.profiles.get(agent).and_then(|p| p.fragment.clone()).ok_or_else(|| CellError::new(ErrorCode::Conflict, format!("{agent} has no agent fragment")))
    })
}


/// One part of a stage's zip: the object says whether the mover may upload
/// this stage now, and where (its upload made here once, the first part's);
/// the request's own stream goes to R2 unread; the object takes the part.
/// A refusal after the signature waits for the bytes it did not read.
fn part<'a>(req: Request, env: &'a Env, url: &'a Url, mover: &'a str, stage: &'a str, n: &'a str) -> Waits<'a, Response> {
    Box::pin(async move {
        let sha = query(url, "sha256");
        if sha.len() != 64 || !sha.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b)) {
            return Err(CellError::invalid("a part's sha256 is 64 lowercase hex"));
        }
        // its signed URL names its bytes' hash
        if crate::authenticate(&req, url, Payload::Streamed { sha256_hex: &sha })? != mover {
            return Err(not_mover());
        }
        let answered = async {
            let n = n.parse::<u16>().ok().filter(|n| (1..=PARTS_MAX).contains(&u32::from(*n))).ok_or_else(|| CellError::invalid(format!("a part's number is 1 to {PARTS_MAX}")))?;
            let bytes = req.headers().get("content-length")?.and_then(|l| l.parse::<u64>().ok()).unwrap_or(0);
            if bytes == 0 || bytes > PART_MAX_BYTES {
                return Err(CellError::invalid(format!("a part declares its content-length, 1 to {PART_MAX_BYTES} bytes")));
            }
            // its key, then its upload (none yet: this part makes it)
            let at = text(ask(env, format!("upload/{stage}"), String::new()).await?)?;
            let (key, mut upload) = at.split_once('\n').map(|(k, u)| (k.to_string(), u.to_string())).ok_or_else(|| CellError::host("an upload's place"))?;
            if upload.is_empty() {
                let made = js::upload_start(env, STAGE, &key, "application/zip").await?;
                let kept = text(ask(env, format!("upload/{stage}"), made.clone()).await?)?;
                upload = kept.split_once('\n').map(|(_, u)| u.to_string()).unwrap_or_default();
                // another part made one first: this one goes
                if upload != made {
                    js::upload_abort(env, STAGE, &key, &made).await?;
                }
            }
            let body = req.inner().body().ok_or_else(|| CellError::invalid("a part has a body"))?;
            let etag = js::upload_part(env, STAGE, &key, &upload, n, body).await?;
            pass(env, format!("part/{stage}/{n}/{bytes}/{sha}"), etag).await
        }
        .await;
        if answered.is_err() {
            js::drain(&req).await?;
        }
        answered
    })
}

/// The stage made whole from its parts, then its manifest written, last:
/// the object checks the manifest and says which parts (`Migrations::
/// complete`'s lines), R2 makes the zip, and the object is told it is done.
fn complete<'a>(env: &'a Env, stage: &'a str, body: String) -> Waits<'a, Response> {
    Box::pin(async move {
        #[derive(Deserialize)]
        struct Complete<'b> {
            #[serde(borrow)]
            manifest: &'b RawValue,
        }
        let c: Complete = serde_json::from_slice(body.as_bytes()).map_err(|e| CellError::invalid(format!("body: {e}")))?;
        let manifest = c.manifest.get();
        if manifest.len() > MANIFEST_MAX_BYTES {
            return Err(CellError::too_large("a manifest", manifest.len(), MANIFEST_MAX_BYTES));
        }
        let at = text(ask(env, format!("complete/{stage}"), manifest.to_string()).await?)?;
        let mut lines = at.lines();
        let mut line = || lines.next().unwrap_or_default();
        let (prefix, upload, zip_bytes, done, simplex) = (line(), line(), line(), line(), line());
        let zip_bytes = zip_bytes.parse::<u64>().map_err(|_| CellError::host("a complete's size"))?;
        if !done.is_empty() {
            return crate::json_answer(&StageCompleted { manifest_sha256: done.into(), zip_bytes });
        }
        // before the zip is made: a failure here is the mover's complete,
        // tried again
        if !simplex.is_empty() {
            simplex_on(env, simplex).await?;
        }
        let parts = lines.map(|l| l.split_once(' ').and_then(|(n, etag)| Some((n.parse::<u16>().ok()?, etag.to_string())))).collect::<Option<Vec<_>>>().ok_or_else(|| CellError::host("a complete's parts"))?;
        // a complete cut off between the zip and its manifest is not done
        // again: its attempt stalls, and the next stages afresh
        let size = js::upload_complete(env, STAGE, &format!("{prefix}{STAGE_ZIP}"), upload, &parts).await?;
        if size != zip_bytes {
            return Err(CellError::host(format!("the zip made is {size} bytes, its parts {zip_bytes}")));
        }
        // the manifest last: its presence is what staged means
        js::blob_put_bytes(env, STAGE, &format!("{prefix}{STAGE_MANIFEST}"), manifest.as_bytes()).await?;
        let sha = fragment_core::blob::sha256_hex(manifest.as_bytes());
        pass(env, format!("completed/{stage}/{sha}/{size}"), manifest.to_string()).await
    })
}

/// A stage that carries its owner's SimpleX chat (its manifest's
/// `simplex`): their comped `seat` made always-on, as SimpleX runs only on
/// a computer that stays on (FIN-492; a mover's, 2026-11-20). A seat that is
/// paid, always-on already, or none is left as it is; so is a person wiped
/// since the move bound them, whose stage lands as any other.
#[inline(never)]
fn simplex_on<'a>(env: &'a Env, person: &'a str) -> Waits<'a, ()> {
    Box::pin(async move {
        use crate::registry::calls::By;
        use crate::registry::orgs::{CompKind, Mine};
        use fragment_proto::org::SeatKind;
        let mine = match crate::ask_registry(env, &Mine { by: By::Identity(person.to_string()) }).await {
            Ok(m) => m.mine,
            // wiped (404) or being wiped (403, registry.rs `by`): no seat to
            // keep on, and failing would fail every complete of the stage
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::Forbidden) => {
                console_log!("migrations.simplex: {person} holds no seat to keep on: {:?}", e.code);
                return Ok(());
            }
            Err(e) => return Err(e),
        };
        if let Some(seat) = mine.seat.filter(|s| s.comped && s.kind == SeatKind::Seat) {
            crate::ask_registry(env, &CompKind { by: NAME.into(), seat: seat.id, kind: SeatKind::SeatAlwaysOn }).await?;
            console_log!("migrations.simplex: {person}'s comped seat made always-on");
        }
        Ok(())
    })
}

fn query(url: &Url, key: &str) -> String {
    url.query_pairs().find(|(k, _)| k == key).map(|(_, v)| v.into_owned()).unwrap_or_default()
}

fn text(bytes: Vec<u8>) -> CellResult<String> {
    String::from_utf8(bytes).map_err(|_| CellError::invalid("body: not UTF-8"))
}

fn old_ok(old: &str) -> CellResult<()> {
    match valid_old(old) {
        true => Ok(()),
        false => Err(CellError::invalid("an old agent's id is 1 to 64 of A-Z, a-z, 0-9, _ and -")),
    }
}

fn text_ok(what: &str, s: &str) -> CellResult<()> {
    match s.len() <= TEXT_MAX_BYTES {
        true => Ok(()),
        false => Err(CellError::too_large(what, s.len(), TEXT_MAX_BYTES)),
    }
}

/// A refusal of the machine's, as the route answers it.
fn refused(r: Refused) -> CellError {
    let code = match r {
        Refused::NotNow(_) | Refused::Stale | Refused::Begun | Refused::Taken | Refused::RetryTaken => ErrorCode::Conflict,
        Refused::NotYours => ErrorCode::Forbidden,
        Refused::NoStage => ErrorCode::NotFound,
        Refused::Unfit(_) | Refused::Why => ErrorCode::InvalidRequest,
    };
    CellError::new(code, r.message())
}

/// A hand-off as the object reads it: its command, then its kinds.
fn handoff_in(body: &str) -> CellResult<(String, Vec<SecretKind>)> {
    let (command, kinds) = body.split_once('\n').unwrap_or((body, ""));
    let kinds = kinds.split(',').filter(|k| !k.is_empty()).map(|k| SecretKind::parse(k).ok_or_else(|| CellError::invalid(format!("no secret kind {k}")))).collect::<CellResult<_>>()?;
    Ok((command.to_string(), kinds))
}

// ---- the object

/// A roster as the object reads it: its ids, and each agent's offer kept as
/// it came (the page that offers it reads that).
#[derive(Deserialize)]
struct RosterIn {
    snapshot: String,
    people: Vec<PersonIn>,
}

#[derive(Deserialize)]
struct PersonIn {
    workos_id: String,
    email: String,
    agents: Vec<Box<RawValue>>,
}

#[derive(Deserialize)]
struct AgentIn {
    old: String,
}

/// A bind's answer (`visit`): how many moves it offered, and whether its
/// person is owed the comp (`comp_owed`).
#[derive(serde::Serialize, Deserialize)]
struct Bound {
    bound: u32,
    comp: bool,
}

/// An offer as its notice reads it (`RosterAgent`'s name and picture).
#[derive(Deserialize)]
struct OfferIn {
    #[serde(default)]
    name: String,
    #[serde(default)]
    picture_url: Option<String>,
}

/// A manifest as the object checks it (the importer reads the rest).
#[derive(Deserialize)]
struct ManifestIn {
    format: String,
    old: String,
    phase: String,
    attempt: u32,
    zip_bytes: u64,
    #[serde(default)]
    simplex: bool,
}

/// A roster within its bounds, each person and old id once: its people,
/// the key each is kept under (their WorkOS id, or, binding by email,
/// their email's: `machine::email_key`), and each one's agents (old id,
/// offer).
type Agents = Vec<Vec<(String, String)>>;

fn read_roster(text: &str, by_email: bool) -> CellResult<(RosterIn, Vec<String>, Agents)> {
    let r: RosterIn = crate::json_body(text.as_bytes())?;
    text_ok("snapshot", &r.snapshot)?;
    if r.snapshot.is_empty() || r.people.len() > ROSTER_PEOPLE_MAX {
        return Err(CellError::invalid(format!("a roster names its snapshot, and at most {ROSTER_PEOPLE_MAX} people")));
    }
    let (mut keys, mut agents) = (vec![], vec![]);
    for p in &r.people {
        text_ok("workos_id", &p.workos_id)?;
        text_ok("email", &p.email)?;
        // binding by email, a person's WorkOS id is not read (a box's mover
        // sends none)
        let key = if by_email { machine::email_key(&p.email) } else { Some(p.workos_id.clone()).filter(|w| !w.is_empty()) };
        let Some(key) = key.filter(|_| p.agents.len() <= ROSTER_AGENTS_MAX) else {
            let named = if by_email { "an email (this deployment binds people by email)" } else { "a WorkOS id" };
            return Err(CellError::invalid(format!("a roster's person is named by {named}, with at most {ROSTER_AGENTS_MAX} old agents")));
        };
        keys.push(key);
        let mut theirs = vec![];
        for a in &p.agents {
            let offer = a.get();
            let AgentIn { old } = crate::json_body(offer.as_bytes())?;
            if !valid_old(&old) || offer.len() > OFFER_MAX_BYTES {
                return Err(CellError::invalid(format!("an old agent's id is 1 to 64 of A-Z, a-z, 0-9, _ and -, its offer at most {OFFER_MAX_BYTES} bytes")));
            }
            theirs.push((old, offer.to_string()));
        }
        agents.push(theirs);
    }
    // each person and old agent once: an old agent under two people is
    // whose? (refused, not guessed)
    let people: Vec<&str> = keys.iter().map(String::as_str).collect();
    let olds: Vec<&str> = agents.iter().flatten().map(|(old, _)| old.as_str()).collect();
    for mut ids in [people, olds] {
        ids.sort_unstable();
        if ids.windows(2).any(|w| w[0] == w[1]) {
            return Err(CellError::invalid("a roster names each person and old agent once"));
        }
    }
    assert_eq!(keys.len(), r.people.len(), "a key a person");
    Ok((r, keys, agents))
}

// exported by the cell's build alone (lib.rs, "Two Workers, one crate")
#[cfg_attr(feature = "cell", durable_object)]
pub struct MigrationsCell {
    state: State,
    env: Env,
    raw: JsValue,
    cfg: &'static Config,
    schema: crate::schema::Schema,
    /// The WorkOS users whose moves this call changed: their people's
    /// pages are told after it (`tell`).
    changed: Rc<RefCell<Vec<String>>>,
}

#[cfg(feature = "cell")]
impl DurableObject for MigrationsCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let schema = crate::schema::Schema::start(&raw, state.storage().sql(), &fragment_core::migrate::MIGRATIONS, &state.id().to_string());
        let cfg = Config::from_env(&env);
        MigrationsCell { state, env, raw, cfg, schema, changed: Rc::default() }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if let Some(refused) = crate::routed::refused(&req, &self.cfg.deploy_id)? {
            return Ok(refused);
        }
        if let Some(probed) = crate::routed::probed(&req, &self.schema)? {
            // a deploy's probe, the first to open it on new code: its alarm
            // as this code arms it (an import quiet as it deploys is asked
            // again with no other call: FIN-868)
            if self.schema.ready().is_ok() {
                if let Err(e) = self.arm() {
                    console_error!("migrations.arm-failed: {:?}", e.code);
                }
            }
            return Ok(probed);
        }
        match self.route(req).await {
            Ok(answer) => Ok(answer),
            Err(e) => e.response(),
        }
    }

    async fn alarm(&self) -> Result<Response> {
        if self.schema.refused_alarm(&self.state, None).await? {
            return Response::ok("");
        }
        let ran = match self.supervise() {
            Ok(()) => self.outboxes().await,
            Err(e) => Err(e),
        };
        if let Err(e) = ran {
            console_error!("migrations.alarm-failed: {:?}", e.code);
            // looked at again in a minute
            let _ = js::set_alarm(&self.raw, js::now_ms() + 60_000);
        }
        self.tell().await;
        Response::ok("")
    }
}

impl MigrationsCell {
    fn parts(&self) -> Parts {
        Parts { sql: self.state.storage().sql(), changed: self.changed.clone() }
    }

    /// The object's clock: real time, moved by the `clock` lever on a fleet
    /// with levers.
    fn now(&self) -> CellResult<i64> {
        let offset = match self.cfg.test_hooks {
            true => self.parts().meta("clock_offset")?.and_then(|o| o.parse::<i64>().ok()).unwrap_or(0),
            false => 0,
        };
        Ok(js::now_ms() + offset)
    }

    /// Changes, each stored with its effects queued, in one transaction.
    fn commit(&self, steps: Vec<Step>, now: i64) -> CellResult<()> {
        if steps.is_empty() {
            return Ok(());
        }
        let parts = self.parts();
        js::transaction_sync(&self.raw, move || steps.iter().try_for_each(|s| parts.apply(s, now)))
    }

    /// Its one route: a call, named by its path, its body as text,
    /// answered at once (it asks no one), and its alarm set to its earliest
    /// deadline after.
    async fn route(&self, mut req: Request) -> CellResult<Response> {
        self.schema.ready()?;
        let body = req.text().await?;
        let answer = self.call(&req.path(), body);
        self.arm()?;
        self.tell().await;
        answer
    }

    /// The people whose moves changed, told (`principal::calls::Changed`), so
    /// each open page reads its notices again: at most `TELLS_MAX`, best
    /// effort (a page that missed it reads them as it reconnects).
    async fn tell(&self) {
        // each a move's person as it changed (`Parts::told`)
        let mut people: Vec<String> = self.changed.borrow_mut().drain(..).collect();
        people.sort_unstable();
        people.dedup();
        for person in people.iter().take(TELLS_MAX) {
            if let Err(e) = crate::principal::ask(&self.env, person, &crate::principal::calls::Changed {}).await {
                console_error!("migrations.tell-failed: {person}: {:?}", e.code);
            }
        }
    }

    fn call(&self, path: &str, body: String) -> CellResult<Response> {
        let parts = self.parts();
        let number = |n: &str| n.parse::<u64>().map_err(|_| CellError::invalid(format!("{n} is no number")));
        let at: Vec<&str> = path.split('/').collect();
        let [_, "migrations", op, args @ ..] = &at[..] else { return Err(CellError::new(ErrorCode::NotFound, format!("no route {path}"))) };
        match (*op, args) {
            ("roster", []) => crate::json_answer(&self.roster(&body)?),
            ("bind", [workos_id]) => {
                let bound = self.bind(workos_id, &body)?;
                crate::json_answer(&Bound { bound, comp: self.comp_owed(workos_id)? })
            }
            // the comp given (F5): never again
            ("comped", [workos_id]) => {
                parts.exec("UPDATE people SET comped_ms = COALESCE(comped_ms, ?) WHERE workos_id = ?", vec![SqlStorageValue::Integer(self.now()?), text_value(workos_id)])?;
                Ok(Response::ok("")?)
            }
            ("mailbox", []) => crate::json_answer(&self.mailbox()?),
            ("report", [old]) => crate::json_answer(&self.report(old, &crate::json_body(body.as_bytes())?)?),
            // the mover's hand-off (F11; body: its command, then its kinds):
            // whose Vault, and which agent's
            ("handoff", [old]) => {
                let (command, kinds) = handoff_in(&body)?;
                let m = parts.get(old)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no old agent {old} in the move")))?;
                machine::handoff(&m, &command, &kinds).map_err(refused)?;
                let person = parts.whose(&m)?.ok_or_else(|| CellError::host(format!("{old} moves with no person bound")))?;
                Ok(Response::ok(format!("{person}\n{}", m.agent.unwrap_or_default()))?)
            }
            ("list", [after]) => {
                let rows = parts.rows(ADMIN_PAGE, vec![text_value(after), SqlStorageValue::Integer(PAGE as i64 + 1)])?;
                let next = (rows.len() > PAGE).then(|| rows[PAGE - 1]["old"].clone());
                crate::json_answer(&json!({ "moves": &rows[..rows.len().min(PAGE)], "next": next }))
            }
            ("act", [old, act]) => {
                let (by, why) = body.split_once('\n').unwrap_or((&body, ""));
                self.act(old, act, why)?;
                console_log!("migrations.staff: {act} {old} by {by}");
                crate::json_answer(&parts.rows(ADMIN_ONE, vec![text_value(old)])?.pop())
            }
            // where its zip goes, and its upload: the one the router made
            // (the body) held, unless one is already
            ("upload", [stage]) => {
                let m = self.may_upload(stage)?;
                if !body.is_empty() {
                    parts.exec("INSERT INTO uploads (stage, upload_id, created_ms) VALUES (?, ?, ?) ON CONFLICT (stage) DO NOTHING", vec![text_value(stage), text_value(&body), SqlStorageValue::Integer(self.now()?)])?;
                }
                let upload = parts.rows("SELECT upload_id FROM uploads WHERE stage = ?", vec![text_value(stage)])?.first().and_then(|r| r["upload_id"].as_str().map(str::to_string)).unwrap_or_default();
                Ok(Response::ok(format!("{}{STAGE_ZIP}\n{upload}", stage_prefix(m.phase, &m.old, m.attempt)))?)
            }
            ("part", [stage, n, bytes, sha256]) => {
                self.may_upload(stage)?;
                let part = StagePart { n: number(n)? as u32, bytes: number(bytes)?, sha256: sha256.to_string(), etag: body };
                parts.exec(
                    "INSERT INTO parts (stage, n, bytes, sha256, etag) VALUES (?, ?, ?, ?, ?) ON CONFLICT (stage, n) DO UPDATE SET bytes = excluded.bytes, sha256 = excluded.sha256, etag = excluded.etag",
                    vec![text_value(stage), SqlStorageValue::Integer(i64::from(part.n)), SqlStorageValue::Integer(part.bytes as i64), text_value(&part.sha256), text_value(&part.etag)],
                )?;
                crate::json_answer(&part)
            }
            ("parts", [stage]) => {
                self.may_upload(stage)?;
                crate::json_answer(&StageParts { parts: parts.stage_parts(stage)? })
            }
            ("complete", [stage]) => Ok(Response::ok(self.complete(stage, &body)?)?),
            // the manifest written (the body), kept for the new agent's open
            ("completed", [stage, sha, bytes]) => {
                self.may_upload(stage)?;
                let done = StageCompleted { manifest_sha256: sha.to_string(), zip_bytes: number(bytes)? };
                parts.exec("UPDATE uploads SET manifest_sha256 = ?, zip_bytes = ?, manifest = ? WHERE stage = ?", vec![text_value(sha), SqlStorageValue::Integer(done.zip_bytes as i64), text_value(&body), text_value(stage)])?;
                crate::json_answer(&done)
            }
            // the new agent's reads, each its own stage's, while it imports
            // `StageOpened`: the stage's id (of the old ids' alphabet, checked
            // by `of_stage`) and the manifest as its complete read it whole,
            // JSON as it was written: set in place, read again by no one here
            ("open", [stage, agent]) => {
                let m = self.of_stage(stage)?;
                if let Some(s) = machine::open(&m, agent, stage).map_err(refused)? {
                    self.commit(vec![s], self.now()?)?;
                }
                let manifest = parts.rows("SELECT manifest FROM uploads WHERE stage = ?", vec![text_value(stage)])?.first().and_then(|r| r["manifest"].as_str().map(str::to_string)).ok_or_else(|| CellError::host(format!("stage {stage} imports, and its manifest is gone")))?;
                crate::json_passed(format!("{{\"stage\":\"{stage}\",\"manifest\":{manifest}}}").into_bytes())
            }
            // its key; and, a line after, that the read is its import's word
            // (FIN-868: a quiet import is asked again, and its computer held)
            ("readable", [stage, agent]) => {
                let (m, now) = (self.of_stage(stage)?, self.now()?);
                let heard = machine::heard(&m, agent, stage, now).map_err(refused)?;
                let said = if heard.is_some() { "\nheard" } else { "" };
                if let Some(s) = heard {
                    self.commit(vec![s], now)?;
                }
                Ok(Response::ok(format!("{}{STAGE_ZIP}{said}", stage_prefix(m.phase, &m.old, m.attempt)))?)
            }
            ("done", [stage, agent]) => {
                let done: StageDone = crate::json_body(body.as_bytes())?;
                if let Some(why) = &done.why {
                    text_ok("why", why)?;
                }
                let m = self.of_stage(stage)?;
                let now = self.now()?;
                let state = match machine::done(&m, agent, stage, &done, now).map_err(refused)? {
                    None => m.state,
                    Some(s) => {
                        let state = s.to.state;
                        self.commit(vec![s], now)?;
                        state
                    }
                };
                crate::json_answer(&MoveAt { state })
            }
            // a person's: their open moves' offers (none known: empty, for the
            // router to bind them by their WorkOS user, the body's 2nd line)
            ("notices", []) => self.notices(&body),
            ("offers", []) => self.offers(&body),
            // a person's answer (body: who; a Yes's agent, its owner and
            // the chat it names after, if any)
            // (on a box, the key of the email they hold now after: `held`)
            ("answer", [old, op, held @ ..]) if held.len() <= 1 => {
                let mut lines = body.lines();
                let person = lines.next().unwrap_or_default();
                let agent = lines.next().zip(lines.next());
                let chat = lines.next().filter(|c| !c.is_empty());
                let (state, _) = self.answer(old, Some((person, held.first().copied())), op, agent, chat)?;
                crate::json_answer(&MoveAt { state })
            }
            // where its picture is, for its person alone
            ("picture", [old, held @ ..]) if held.len() <= 1 => {
                let (_, offer) = self.offer_of(old, &body, held.first().copied())?;
                Ok(Response::ok(offer.picture_url.unwrap_or_default())?)
            }
            ("test", []) if self.cfg.test_hooks => self.test(crate::json_body(body.as_bytes())?),
            _ => Err(CellError::new(ErrorCode::NotFound, format!("no route {path}"))),
        }
    }

    /// A roster, whole: new rows listed (or open, their person bound here
    /// already), rows the last listed and this does not withdrawn unless
    /// asked, and rows withdrawn by an earlier roster listed again.
    fn roster(&self, roster: &str) -> CellResult<RosterTaken> {
        let (r, keys, agents) = read_roster(roster, self.cfg.migrations.as_ref().is_some_and(|m| m.by_email))?;
        let parts = self.parts();
        let named: Vec<(String, String)> = keys.iter().zip(&agents).flat_map(|(key, theirs)| theirs.iter().map(move |(old, _)| (old.clone(), key.clone()))).collect();
        if parts.meta("snapshot")?.as_deref() == Some(r.snapshot.as_str()) {
            return Ok(RosterTaken { bound: 0, withdrawn: 0, replay: true, rows: parts.roster_rows(&named)? });
        }
        let now = self.now()?;
        js::transaction_sync(&self.raw, move || {
            let (mut bound, mut withdrawn) = (0u32, 0u32);
            let mut listed = std::collections::HashSet::new();
            for ((p, key), theirs) in r.people.iter().zip(&keys).zip(agents) {
                let person = parts.person_of(key)?;
                parts.exec("INSERT INTO people (workos_id, email) VALUES (?, ?) ON CONFLICT (workos_id) DO UPDATE SET email = excluded.email", vec![text_value(key), text_value(&p.email)])?;
                for (old, offer) in theirs {
                    let step = match parts.get(&old)? {
                        None => {
                            parts.insert(&Move::listed(&old, key, person.is_some(), now), &offer)?;
                            bound += u32::from(person.is_some());
                            None
                        }
                        Some(m) => {
                            parts.exec("UPDATE moves SET offer = ? WHERE old = ?", vec![text_value(&offer), text_value(&old)])?;
                            // the row names whoever said Yes to it, by a new
                            // address of theirs: theirs still, by it
                            let yes_theirs = person.is_some() && parts.whose(&m)? == person;
                            // its last person's pages, told it went (an
                            // unasked one follows its row: `reowned`)
                            let reowned = machine::reowned(&m, key, person.is_some(), yes_theirs, now);
                            if reowned.is_some() {
                                parts.told(&m)?;
                            }
                            reowned.or_else(|| machine::relisted(&m, key, person.is_some(), now)).or_else(|| person.as_ref().and_then(|_| machine::bind(&m, now)))
                        }
                    };
                    if let Some(s) = step {
                        bound += u32::from(s.to.state == MoveState::Open);
                        parts.apply(&s, now)?;
                    }
                    listed.insert(old);
                }
            }
            // a move it no longer names keeps its state (an archived one waits
            // for a late Yes); one unasked is withdrawn, one staff withdrew
            // marked dropped
            for m in parts.moves(DROPPABLE, vec![])? {
                if !listed.contains(&m.old) {
                    if let Some(s) = machine::withdrawn(&m, now) {
                        withdrawn += u32::from(m.unasked());
                        parts.apply(&s, now)?;
                    }
                }
            }
            parts.set_meta("snapshot", &r.snapshot)?;
            Ok(RosterTaken { bound, withdrawn, replay: false, rows: parts.roster_rows(&named)? })
        })
    }

    /// A person opening the move: the WorkOS user's rows bound to them (a
    /// user is one person's: another's is refused), each listed move
    /// offered. How many were. On a box an email's, which may pass to
    /// another person: the registry holds one person per email, so the
    /// asker holds it now, and its rows not yet said Yes to are theirs. A
    /// move its last holder said Yes to stays the last holder's
    /// (`Parts::whose`), so it holds no one back; only one whose Yes the
    /// release before took, who said it unrecorded, keeps the email theirs
    /// (refused).
    fn bind(&self, workos_id: &str, person: &str) -> CellResult<u32> {
        let parts = self.parts();
        let passed = match parts.person_of(workos_id)?.filter(|p| p != person) {
            None => false,
            Some(other) => {
                let by_email = self.cfg.migrations.as_ref().is_some_and(|m| m.by_email);
                let unrecorded = |m: &Move| -> CellResult<bool> { Ok(m.said_yes() && parts.meta(&yes_key(&m.old))?.is_none()) };
                let under = parts.moves("SELECT * FROM moves WHERE workos_id = ?", vec![text_value(workos_id)])?;
                if !by_email || under.iter().map(unrecorded).collect::<CellResult<Vec<_>>>()?.into_iter().any(|u| u) {
                    return Err(CellError::new(ErrorCode::Conflict, "this WorkOS user, or email, is another person's here"));
                }
                console_log!("migrations.rebound: {workos_id} from {other} to {person}");
                true
            }
        };
        let (now, person) = (self.now()?, person.to_string());
        let workos_id = workos_id.to_string();
        js::transaction_sync(&self.raw, move || {
            // before its roster, too: the roster's rows come in bound
            parts.exec("INSERT INTO people (workos_id, email, person) VALUES (?, '', ?) ON CONFLICT (workos_id) DO UPDATE SET person = excluded.person", vec![text_value(&workos_id), text_value(&person)])?;
            // an email passed on: its last holder's answers are not the new one's
            if passed {
                for m in parts.moves("SELECT * FROM moves WHERE workos_id = ? AND state IN ('later', 'never')", vec![text_value(&workos_id)])? {
                    if let Some(s) = machine::passed(&m, now) {
                        parts.apply(&s, now)?;
                    }
                }
            }
            let mut bound = 0;
            for m in parts.moves("SELECT * FROM moves WHERE workos_id = ? AND state = 'listed'", vec![text_value(&workos_id)])? {
                if let Some(s) = machine::bind(&m, now) {
                    bound += 1;
                    parts.apply(&s, now)?;
                }
            }
            Ok(bound)
        })
    }

    /// A person's open moves, oldest first, each as the offer that must be
    /// answered; `body` is who (`person`), then the WorkOS user to bind them
    /// by when the router asked. One not known here answers nothing at all.
    fn notices(&self, body: &str) -> CellResult<Response> {
        let Some((person, key)) = self.known(body)? else { return Ok(Response::ok("")?) };
        let parts = self.parts();
        let rows = parts.rows(
            "SELECT m.old, m.offer FROM moves m JOIN people p ON p.workos_id = m.workos_id WHERE p.person = ? AND m.state = 'open' AND (? = '' OR m.workos_id = ?) ORDER BY m.since_ms, m.old",
            vec![text_value(person), text_value(key), text_value(key)],
        )?;
        let page = format!("{}/move", self.cfg.platform());
        let notices = rows
            .iter()
            .map(|r| {
                let o: OfferIn = crate::json_body(r["offer"].as_str().unwrap_or_default().as_bytes())?;
                Ok(machine::offer(r["old"].as_str().unwrap_or_default(), &o.name, o.picture_url.is_some(), &page))
            })
            .collect::<CellResult<Vec<_>>>()?;
        crate::json_answer(&NoticeList { notices, changelog: None })
    }

    /// Who a person's read is for (`body`: who, then the WorkOS user to bind
    /// them by when the router asked), known here: `None` when not. Their
    /// WorkOS user being another person's here, they are known by none.
    /// With it, whom the read is for (on a box, the email they hold now:
    /// an offer under another of theirs is not theirs now, `held`); empty
    /// when the router did not ask.
    fn known<'b>(&self, body: &'b str) -> CellResult<Option<(&'b str, &'b str)>> {
        let (person, subject) = body.split_once('\n').unwrap_or((body, ""));
        if !subject.is_empty() && self.parts().person_of(subject)?.as_deref() != Some(person) {
            match self.bind(subject, person) {
                Ok(_) => {}
                Err(e) if e.code == ErrorCode::Conflict => {
                    console_error!("migrations.known: {person}: {:?}", e.code);
                    return Ok(None);
                }
                Err(e) => return Err(e),
            }
            // this read answers what binding them offered
            self.changed.borrow_mut().clear();
        }
        let known = !self.parts().rows("SELECT 1 AS n FROM people WHERE person = ? LIMIT 1", vec![text_value(person)])?.is_empty();
        Ok(known.then_some((person, subject)))
    }

    /// A person's old agents, each where its move is, in the server's words
    /// (`Offers`, for `/move`): all but those no roster offers them now.
    fn offers(&self, body: &str) -> CellResult<Response> {
        let Some((person, key)) = self.known(body)? else { return Ok(Response::ok("")?) };
        // whose each is (`Parts::whose`): who said Yes to it, else its key's person
        let rows = self.parts().rows(
            "SELECT m.*, c.value AS named_chat FROM moves m LEFT JOIN people p ON p.workos_id = m.workos_id LEFT JOIN meta c ON c.key = 'chat:' || m.old LEFT JOIN meta y ON y.key = 'yes:' || m.old \
             WHERE (CASE WHEN m.agent IS NOT NULL AND y.value IS NOT NULL THEN y.value ELSE p.person END) = ? AND m.state <> 'withdrawn' ORDER BY m.since_ms, m.old",
            vec![text_value(person)],
        )?;
        // on a box, one under another email of theirs is theirs only once
        // they said Yes to it, and its picture is that email's holder's
        let moves = rows.iter().map(|r| Ok((Move::read(r).map_err(CellError::host)?, r))).collect::<CellResult<Vec<_>>>()?;
        let offers = moves
            .into_iter()
            .filter(|(m, _)| key.is_empty() || m.workos_id == key || m.agent.is_some())
            .map(|(m, r)| {
                let o: OfferIn = crate::json_body(r["offer"].as_str().unwrap_or_default().as_bytes())?;
                let chat = r["named_chat"].as_str().map(str::to_string);
                let image = (o.picture_url.is_some() && (key.is_empty() || m.workos_id == key)).then(|| format!("/api/migrations/offers/{}/picture", m.old));
                Ok(Offer { said: machine::said(&m, &o.name), image, state: m.state, agent: m.agent, chat, name: o.name, old: m.old })
            })
            .collect::<CellResult<Vec<_>>>()?;
        crate::json_answer(&Offers { offers })
    }

    /// `old`'s move and its roster offer, if it is `person`'s (404 otherwise:
    /// no one learns of another's), and, on a box, under the email they
    /// hold now (`held`).
    fn offer_of(&self, old: &str, person: &str, held: Option<&str>) -> CellResult<(Move, OfferIn)> {
        let parts = self.parts();
        let none = || CellError::new(ErrorCode::NotFound, format!("no offer {old} of yours"));
        let m = parts.get(old)?.ok_or_else(none)?;
        if parts.whose(&m)?.as_deref() != Some(person) || held.is_some_and(|k| k != m.workos_id) {
            return Err(none());
        }
        let offer = parts.rows("SELECT offer FROM moves WHERE old = ?", vec![text_value(old)])?.pop().and_then(|r| r["offer"].as_str().map(str::to_string)).unwrap_or_default();
        Ok((m, crate::json_body(offer.as_bytes())?))
    }

    /// A person's answer to `old`'s offer (`later`, `never`, `ask-again`,
    /// `yes` with an agent and its owner): `person` names who answers, its
    /// move theirs (404 otherwise); `None` is a lever's, for its person.
    /// A Yes binds an agent of the person's own alone (403): a new one, or
    /// one they had already, that no other move is bound to (409,
    /// `machine::yes_into`), and keeps the chat it names (`chat_key`), or
    /// none, with that binding. The move's state and attempt after.
    fn answer(&self, old: &str, person: Option<(&str, Option<&str>)>, op: &str, agent: Option<(&str, &str)>, chat: Option<&str>) -> CellResult<(MoveState, u32)> {
        let parts = self.parts();
        let m = match person {
            Some((p, held)) => self.offer_of(old, p, held)?.0,
            None => parts.get(old)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no old agent {old}")))?,
        };
        let theirs = parts.whose(&m)?.ok_or_else(|| CellError::new(ErrorCode::Conflict, "its person is not known here yet"))?;
        let now = self.now()?;
        let outcome = match (op, agent) {
            ("later", _) => machine::later(&m, now),
            ("never", _) => machine::never(&m, now),
            ("ask-again" | "ask_again", _) => machine::ask_again(&m, now),
            ("yes", Some((agent, owner))) if fragment_core::permit::owner_is(&theirs, owner) => {
                machine::yes_into(&m, agent, self.bound_elsewhere(old, agent)?, now)
            }
            ("yes", _) => return Err(CellError::new(ErrorCode::Forbidden, "yes binds an agent of the person's own")),
            (other, _) => return Err(CellError::invalid(format!("no answer {other}"))),
        };
        match outcome.map_err(refused)? {
            None => Ok((m.state, m.attempt)),
            Some(s) if op == "yes" => {
                let at = (s.to.state, s.to.attempt);
                let chat = chat.map(str::to_string);
                js::transaction_sync(&self.raw, move || {
                    parts.apply(&s, now)?;
                    parts.name_chat(&s.to.old, chat.as_deref())?;
                    // theirs from now on, whoever a roster names (`whose`)
                    parts.set_meta(&yes_key(&s.to.old), &theirs)?;
                    parts.set_repair(&s.to.old, false)
                })?;
                Ok(at)
            }
            Some(s) => {
                let at = (s.to.state, s.to.attempt);
                self.commit(vec![s], now)?;
                Ok(at)
            }
        }
    }

    /// Whether a move other than `old`'s is bound to `agent`: an agent takes
    /// in one move, ever (`machine::yes_into`, `machine::retry_into`).
    fn bound_elsewhere(&self, old: &str, agent: &str) -> CellResult<bool> {
        Ok(!self.parts().rows("SELECT old FROM moves WHERE agent = ? AND old <> ? LIMIT 1", vec![text_value(agent), text_value(old)])?.is_empty())
    }

    /// Whether the WorkOS user's person is owed the move's comp (F5): an
    /// old agent the roster offers or moves, and not comped yet. (Their
    /// `comp_until_ms`, the 30-day end a release before wrote, is read by
    /// nothing now: the seat has no end.)
    fn comp_owed(&self, workos_id: &str) -> CellResult<bool> {
        let rows = self.parts().rows(
            "SELECT 1 AS owed FROM people WHERE workos_id = ? AND comped_ms IS NULL AND EXISTS (SELECT 1 FROM moves m WHERE m.workos_id = people.workos_id AND m.state <> 'withdrawn')",
            vec![text_value(workos_id)],
        )?;
        Ok(!rows.is_empty())
    }

    /// The mover's commands, oldest first.
    fn mailbox(&self) -> CellResult<Mailbox> {
        let moves = self.parts().moves("SELECT * FROM moves WHERE command IS NOT NULL ORDER BY since_ms, old LIMIT ?", vec![SqlStorageValue::Integer(MAILBOX_MAX as i64)])?;
        Ok(Mailbox { commands: moves.iter().filter_map(Move::command).collect() })
    }

    fn report(&self, old: &str, r: &Report) -> CellResult<Reported> {
        let parts = self.parts();
        let m = parts.get(old)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no old agent {old} in the move")))?;
        // staged means its stage is complete: its manifest written, the one reported
        if r.kind == "staged" && m.command_id().as_deref() == Some(r.command.as_str()) && r.seq > m.seq {
            let stage = m.stage().unwrap_or_default();
            let written = parts.rows("SELECT manifest_sha256 FROM uploads WHERE stage = ?", vec![text_value(&stage)])?.first().and_then(|u| u["manifest_sha256"].as_str()).map(str::to_string);
            if written.is_none() || written.as_deref() != r.manifest_sha256.as_deref() {
                return Err(CellError::new(ErrorCode::Conflict, "staged, but its stage is not complete with that manifest (POST …/complete first)"));
            }
        }
        let now = self.now()?;
        match machine::report(&m, r, now).map_err(refused)? {
            None => Ok(Reported { state: m.state, attempt: m.attempt, taken: false }),
            Some(s) => {
                let answer = Reported { state: s.to.state, attempt: s.to.attempt, taken: true };
                self.commit(vec![s], now)?;
                Ok(answer)
            }
        }
    }

    /// Staff's act on `old`'s move. A withdrawal of an old agent no roster
    /// has listed yet keeps a row of its own (`Move::unlisted`), which the
    /// roster's then fills in.
    fn act(&self, old: &str, act: &str, why: &str) -> CellResult<()> {
        let parts = self.parts();
        let now = self.now()?;
        let found = parts.get(old)?;
        let m = match (found.clone(), act) {
            (Some(m), _) => m,
            (None, "withdraw") => Move::unlisted(old, now),
            (None, _) => return Err(CellError::new(ErrorCode::NotFound, format!("no old agent {old} in the move"))),
        };
        let outcome = match act {
            // a retry imports into its agent again: refused while another
            // move is bound to that agent, as a Yes into it is
            "retry" => machine::retry_into(&m, m.agent.as_deref().map(|a| self.bound_elsewhere(old, a)).transpose()?.unwrap_or(false), now),
            "restart-old" => machine::restart_old(&m, now),
            "retire" => machine::retire(&m, now),
            "withdraw" => machine::withdraw(&m, why, now),
            "include" => machine::include(&m, parts.person_of(&m.workos_id)?.is_some(), now),
            other => return Err(CellError::invalid(format!("no act {other}"))),
        };
        let repair = act == "retry" && m.awaits_retire();
        match (outcome.map_err(refused)?, found) {
            (Some(s), None) => parts.insert(&s.to, "{}"),
            (Some(s), Some(_)) if repair => js::transaction_sync(&self.raw, move || {
                parts.apply(&s, now)?;
                parts.set_repair(&s.to.old, true)
            }),
            // offered again, to whomever the roster names now: the last
            // snapshot forgotten, so the next roster is read again even
            // when its list is unchanged (`reowned`)
            (Some(s), Some(_)) if act == "restart-old" => js::transaction_sync(&self.raw, move || {
                parts.apply(&s, now)?;
                parts.exec("DELETE FROM meta WHERE key = 'snapshot'", vec![])
            }),
            (Some(s), Some(_)) => self.commit(vec![s], now),
            (None, _) => Ok(()),
        }
    }

    /// The move whose stage `stage` names, if any (404 otherwise).
    fn of_stage(&self, stage: &str) -> CellResult<Move> {
        let no_stage = || refused(Refused::NoStage);
        let (old, _, _) = parse_stage(stage).ok_or_else(no_stage)?;
        self.parts().get(&old)?.ok_or_else(no_stage)
    }

    /// Whether the mover may upload `stage` now: its move (403 for a stage
    /// that is not its current command's, 409 while it does not stage).
    fn may_upload(&self, stage: &str) -> CellResult<Move> {
        let not_yours = || CellError::new(ErrorCode::Forbidden, "not the stage this old agent's current stop_and_stage names");
        let (old, _, _) = parse_stage(stage).ok_or_else(not_yours)?;
        let m = self.parts().get(&old)?.ok_or_else(not_yours)?;
        machine::uploadable(&m, stage).map_err(|r| match r {
            Refused::NotYours => not_yours(),
            r => refused(r),
        })?;
        Ok(m)
    }

    /// A complete's manifest checked against its move and its parts: what
    /// the router makes the zip of, as lines (its prefix, its upload, the
    /// zip's size, the manifest's SHA-256 when this complete was done
    /// already, then each part's number and etag), none of it the
    /// router's to read but there.
    fn complete(&self, stage: &str, manifest: &str) -> CellResult<String> {
        let m = self.may_upload(stage)?;
        let parts = self.parts();
        let upload = parts.rows("SELECT upload_id, manifest_sha256, zip_bytes FROM uploads WHERE stage = ?", vec![text_value(stage)])?.pop().ok_or_else(|| CellError::invalid("no part of this stage was taken"))?;
        let (prefix, upload_id) = (stage_prefix(m.phase, &m.old, m.attempt), upload["upload_id"].as_str().unwrap_or_default());
        if let Some(done) = upload["manifest_sha256"].as_str() {
            return Ok(format!("{prefix}\n{upload_id}\n{}\n{done}\n\n", upload["zip_bytes"].as_u64().unwrap_or(0)));
        }
        let taken = parts.stage_parts(stage)?;
        let zip_bytes: u64 = taken.iter().map(|p| p.bytes).sum();
        let f: ManifestIn = crate::json_body(manifest.as_bytes())?;
        // a part missing shows here; one too small, R2 refuses; the zip's
        // own hash is the importer's to check (its manifest's `zip_sha256`)
        if f.format != STAGE_FORMAT || f.old != m.old || f.phase != m.phase.as_str() || f.attempt != m.attempt || taken.is_empty() || zip_bytes != f.zip_bytes {
            return Err(CellError::invalid(format!("the stage is not complete: its manifest is not this attempt's in {STAGE_FORMAT}, or its parts, {zip_bytes} bytes, are not its zip")));
        }
        // whose comped seat its SimpleX chat makes always-on (`simplex_on`)
        let simplex = if f.simplex { parts.whose(&m)?.unwrap_or_default() } else { String::new() };
        let mut lines = format!("{prefix}\n{upload_id}\n{zip_bytes}\n\n{simplex}\n");
        for p in &taken {
            lines += &format!("{} {}\n", p.n, p.etag);
        }
        Ok(lines)
    }

    /// The supervisor: each move whose deadline passed, then phase 2's
    /// cutoff. A pass is bounded; one that left work runs again soon.
    fn supervise(&self) -> CellResult<()> {
        let now = self.now()?;
        let parts = self.parts();
        let due = parts.moves("SELECT * FROM moves WHERE deadline_ms IS NOT NULL AND deadline_ms <= ? ORDER BY deadline_ms LIMIT ?", vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(PASS_MAX as i64)])?;
        // and the opened imports gone quiet, whose time no row stores (FIN-868)
        let quiet = parts.moves(&format!("SELECT * FROM moves WHERE {} AND {} <= ? LIMIT ?", machine::QUIET_WHERE, machine::QUIET_AT_SQL), vec![SqlStorageValue::Integer(machine::QUIET_MS), SqlStorageValue::Integer(now), SqlStorageValue::Integer(PASS_MAX as i64)])?;
        let mut busy = due.len() == PASS_MAX || quiet.len() == PASS_MAX;
        let quiet = quiet.iter().filter(|q| !due.iter().any(|d| d.old == q.old));
        self.commit(due.iter().chain(quiet).filter_map(|m| machine::tick(m, now)).collect(), now)?;
        if let Some(cutoff_ms) = self.cutoff_ms().filter(|c| now >= *c) {
            let in_flight = parts.count("SELECT COUNT(*) AS n FROM moves WHERE state = 'archiving'")? as usize;
            let room = machine::ARCHIVING_MAX.saturating_sub(in_flight);
            if room > 0 {
                let unasked = parts.moves(UNASKED_FIRST, vec![SqlStorageValue::Integer(room as i64)])?;
                busy |= unasked.len() == room;
                self.commit(unasked.iter().filter_map(|m| machine::cutoff(m, cutoff_ms, now)).collect(), now)?;
            }
        }
        match busy {
            true => js::set_alarm(&self.raw, js::now_ms() + AGAIN_MS),
            false => self.arm(),
        }
    }

    /// What the alarm sends after its pass: each stage done with deleted
    /// (its unfinished upload aborted first), a few a pass; and each routine
    /// due appended to its agent's own fragment, keyed by its stage and how
    /// many it had, so a retry appends it once. One that keeps failing goes
    /// after `ROUTINE_TRIES` (the move's own deadline holds it, unopened).
    /// Then the alarm again, at the next.
    async fn outboxes(&self) -> CellResult<()> {
        let parts = self.parts();
        for r in parts.rows("SELECT prefix FROM sweeps ORDER BY at_ms, prefix LIMIT ?", vec![SqlStorageValue::Integer(SWEEPS_A_PASS)])? {
            let prefix = r["prefix"].as_str().unwrap_or_default();
            // the stage its prefix is (`p1/<old>/<attempt>/`)
            let stage = match prefix.trim_end_matches('/').splitn(3, '/').collect::<Vec<_>>()[..] {
                [phase @ ("p1" | "p2"), old, attempt] => format!("{old}.{phase}.{attempt}"),
                _ => return Err(CellError::host(format!("{prefix} is no stage's prefix"))),
            };
            if let Some(u) = parts.rows("SELECT upload_id FROM uploads WHERE stage = ? AND manifest_sha256 IS NULL", vec![text_value(&stage)])?.first() {
                js::upload_abort(&self.env, STAGE, &format!("{prefix}{STAGE_ZIP}"), u["upload_id"].as_str().unwrap_or_default()).await?;
            }
            if !js::blob_delete_under(&self.env, STAGE, prefix, SWEEP_PAGES).await?.1 {
                for q in ["DELETE FROM parts WHERE stage = ?", "DELETE FROM uploads WHERE stage = ?"] {
                    parts.exec(q, vec![text_value(&stage)])?;
                }
                parts.exec("DELETE FROM sweeps WHERE prefix = ?", vec![text_value(prefix)])?;
            }
        }
        let now = self.now()?;
        for r in parts.rows("SELECT stage, agent, tries FROM routines WHERE next_ms <= ? ORDER BY next_ms LIMIT ?", vec![SqlStorageValue::Integer(now), SqlStorageValue::Integer(ROUTINES_A_PASS)])? {
            let (stage, tries) = (r["stage"].as_str().unwrap_or_default(), r["tries"].as_i64().unwrap_or(0));
            match self.routine(stage, r["agent"].as_str().unwrap_or_default()).await {
                Ok(()) => parts.exec("DELETE FROM routines WHERE stage = ?", vec![text_value(stage)])?,
                Err(e) if tries + 1 >= ROUTINE_TRIES => {
                    console_error!("migrations.routine-dropped: {stage}: {:?}", e.code);
                    parts.exec("DELETE FROM routines WHERE stage = ?", vec![text_value(stage)])?;
                }
                Err(e) => {
                    console_error!("migrations.routine-failed: {stage} (try {}): {:?}", tries + 1, e.code);
                    let next = now + (ROUTINE_RETRY_MS << tries.clamp(0, 10));
                    parts.exec("UPDATE routines SET tries = ?, next_ms = ? WHERE stage = ?", vec![SqlStorageValue::Integer(tries + 1), SqlStorageValue::Integer(next), text_value(stage)])?;
                }
            }
        }
        self.arm()
    }

    /// One routine into `agent`'s own fragment, for `stage`, while the
    /// move still imports it.
    async fn routine(&self, stage: &str, agent: &str) -> CellResult<()> {
        let m = self.of_stage(stage)?;
        if m.state != MoveState::Importing || m.stage().as_deref() != Some(stage) {
            return Ok(());
        }
        // the chat its Yes named while it still holds the import: deleted,
        // or the agent out of it, since, it is let go, and the routine runs
        // in the agent's home, which `/move` then opens
        let chat = match self.parts().meta(&chat_key(&m.old))? {
            Some(chat) if self.holds(&chat, agent, &m).await? => Some(chat),
            Some(chat) => {
                console_log!("migrations.chat-let-go: {stage}: {chat} holds its import no more");
                self.parts().let_chat_go(&m.old, &chat)?;
                None
            }
            None => None,
        };
        let fragment = agent_fragment(&self.env, agent).await?;
        let key = m.routine_key().ok_or_else(|| CellError::host(format!("{stage} is no import's")))?;
        let text = match self.parts().meta(&repair_key(&m.old))?.is_some() {
            true => machine::repair_routine_text(stage),
            false => machine::routine_text(stage),
        };
        crate::fragment::call(&self.env, &fragment, &Routine { key, text, chat }).await
    }

    /// Whether `chat` can hold `m`'s import: a life of it stands, its
    /// person's (`Parts::whose`: who said Yes), with the move's `agent` in it.
    async fn holds(&self, chat: &str, agent: &str, m: &Move) -> CellResult<bool> {
        let Some(person) = self.parts().whose(m)? else { return Ok(false) };
        if crate::fragment::call(&self.env, chat, &LifeOf {}).await?.is_none() {
            return Ok(false);
        }
        let whose = crate::fragment::call(&self.env, chat, &Whose { principal: agent.to_string() }).await?;
        Ok(whose.member && fragment_core::permit::owner_is(&person, &whose.owner))
    }

    fn cutoff_ms(&self) -> Option<i64> {
        self.cfg.migrations.as_ref().and_then(|m| m.cutoff_ms)
    }

    /// The alarm when it next has work: the earliest deadline of any move,
    /// or the cutoff while a move waits for it and there is room to archive
    /// (`machine::next_wake`); the soonest an opened import goes quiet; a
    /// routine's next try; or at once while a stage waits to be deleted.
    /// None when nothing is due.
    fn arm(&self) -> CellResult<()> {
        let parts = self.parts();
        let deadline = parts.rows("SELECT MIN(deadline_ms) AS at FROM moves", vec![])?.first().and_then(|r| r["at"].as_i64());
        let (unasked, archiving) = match self.cutoff_ms() {
            Some(_) => (parts.count(UNASKED_COUNT)?, parts.count("SELECT COUNT(*) AS n FROM moves WHERE state = 'archiving'")? as usize),
            None => (0, 0),
        };
        let routine = parts.rows("SELECT MIN(next_ms) AS at FROM routines", vec![])?.first().and_then(|r| r["at"].as_i64());
        let quiet = parts.rows(&format!("SELECT MIN({}) AS at FROM moves WHERE {}", machine::QUIET_AT_SQL, machine::QUIET_WHERE), vec![SqlStorageValue::Integer(machine::QUIET_MS)])?.first().and_then(|r| r["at"].as_i64());
        let sweep = match parts.count("SELECT COUNT(*) AS n FROM sweeps")? {
            0 => None,
            _ => Some(self.now()?),
        };
        let moves = machine::next_wake(deadline, self.cutoff_ms(), unasked, archiving, self.now()?);
        match [moves, quiet, routine, sweep].into_iter().flatten().min() {
            // the clock lever moves the object's time, not the alarm's
            Some(at) => js::set_alarm(&self.raw, (at - (self.now()? - js::now_ms())).max(js::now_ms() + 1)),
            None => Ok(()),
        }
    }

    /// The levers (`/api/test/migrations`, a fleet with levers alone): the
    /// clock, its supervisor run at once (what that queued, the alarm sends
    /// right after); and a person's answers.
    fn test(&self, v: Value) -> CellResult<Response> {
        let parts = self.parts();
        if v["op"] == "clock" {
            let offset = v["offsetMs"].as_i64().ok_or_else(|| CellError::invalid("clock names its offsetMs"))?;
            parts.set_meta("clock_offset", &offset.to_string())?;
            self.supervise()?;
            return crate::json_answer(&json!({ "offsetMs": offset, "now": self.now()? }));
        }
        let (Some("answer"), Some(answer)) = (v["op"].as_str(), v["answer"].as_str()) else { return Err(CellError::invalid(format!("no migrations lever {}", v["op"]))) };
        let agent = v["agent"].as_str().map(|a| (a, v["owner"].as_str().unwrap_or_default()));
        let chat = v["chat"].as_str().filter(|c| valid_fragment_name(c));
        let (state, attempt) = self.answer(v["old"].as_str().unwrap_or_default(), None, answer, agent, chat)?;
        crate::json_answer(&json!({ "state": state.as_str(), "attempt": attempt }))
    }
}

/// Where a move keeps the chat its Yes named for its import (FIN-702): a
/// `meta` row, not a column of `moves`, as a schema step would have the
/// object refuse the release before (docs/technical-debt-ledger.md, "A
/// move's chat is a meta row"). Its routine names that chat, and `/move`
/// opens it (the offer's `chat`). The release before reads no such row:
/// its routines name no chat, and run in the agent's home.
fn chat_key(old: &str) -> String {
    format!("chat:{old}")
}

/// Whether `old`'s current retry started from a finished upgrade waiting on
/// staff's retire (`Move::awaits_retire`, FIN-1136): a `meta` row, like
/// `chat_key`, so production keeps its rollback (docs/technical-debt-ledger.md).
fn repair_key(old: &str) -> String {
    format!("repair:{old}")
}

/// Who said Yes to `old`'s move: a `meta` row, like `chat_key`
/// (docs/technical-debt-ledger.md, "A move's chat is a meta row"), written
/// with its Yes and let go with its agent. From then on the move is
/// theirs (`Parts::whose`), whoever a roster names and whoever holds its
/// email now: on a box an email may pass to someone else, and IT may give
/// a row another address, and neither takes a move from the person it
/// was moving to. The release before reads no such row: a move is its
/// key's person's, as before.
fn yes_key(old: &str) -> String {
    format!("yes:{old}")
}

fn text_value(s: &str) -> SqlStorageValue {
    SqlStorageValue::String(s.to_string())
}

/// Its rows, as a transaction's closure holds them (`'static`). Rows read
/// as `Value`, whose reader every object shares; a typed row reader is a
/// deserializer of its own per row type.
#[derive(Clone)]
struct Parts {
    sql: SqlStorage,
    changed: Rc<RefCell<Vec<String>>>,
}

impl Parts {
    fn rows(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<Value>> {
        Ok(self.sql.exec(q, binds)?.to_array::<Value>()?)
    }

    fn exec(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<()> {
        self.sql.exec(q, binds)?;
        Ok(())
    }

    fn count(&self, q: &str) -> CellResult<u64> {
        self.rows(q, vec![])?.first().and_then(|r| r["n"].as_u64()).ok_or_else(|| CellError::host(format!("a count answered no number: {q}")))
    }

    fn meta(&self, key: &str) -> CellResult<Option<String>> {
        Ok(self.rows("SELECT value FROM meta WHERE key = ?", vec![text_value(key)])?.first().and_then(|r| r["value"].as_str()).map(str::to_string))
    }

    fn set_meta(&self, key: &str, value: &str) -> CellResult<()> {
        self.exec("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value", vec![text_value(key), text_value(value)])
    }

    /// The chat `old`'s Yes named for its import, kept or let go.
    fn name_chat(&self, old: &str, chat: Option<&str>) -> CellResult<()> {
        match chat {
            Some(chat) => self.set_meta(&chat_key(old), chat),
            None => self.exec("DELETE FROM meta WHERE key = ?", vec![text_value(&chat_key(old))]),
        }
    }

    /// `chat` let go as `old`'s, while it still is: a Yes that named
    /// another while a routine's look was out keeps its own.
    fn let_chat_go(&self, old: &str, chat: &str) -> CellResult<()> {
        self.exec("DELETE FROM meta WHERE key = ? AND value = ?", vec![text_value(&chat_key(old)), text_value(chat)])
    }

    /// Whether `old`'s current retry started from a finished upgrade waiting
    /// for staff's retire (`repair_key`): kept across retries of a held
    /// repair, cleared once the move finishes, retires, or restarts the old
    /// agent.
    fn set_repair(&self, old: &str, repair: bool) -> CellResult<()> {
        match repair {
            true => self.set_meta(&repair_key(old), "1"),
            false => self.exec("DELETE FROM meta WHERE key = ?", vec![text_value(&repair_key(old))]),
        }
    }

    fn person_of(&self, workos_id: &str) -> CellResult<Option<String>> {
        Ok(self.rows("SELECT person FROM people WHERE workos_id = ?", vec![text_value(workos_id)])?.first().and_then(|r| r["person"].as_str()).map(str::to_string))
    }

    /// Whose `m` is: the person who said Yes to it, once one did
    /// (`yes_key`); until then, and for a Yes the release before took, the
    /// person its key is bound to, the roster's word.
    fn whose(&self, m: &Move) -> CellResult<Option<String>> {
        if m.said_yes() {
            if let Some(person) = self.meta(&yes_key(&m.old))? {
                return Ok(Some(person));
            }
        }
        self.person_of(&m.workos_id)
    }

    /// Each old agent a roster names (`named`: its id, and the key its row
    /// names), as its move is now: its state, why it is held, and whether
    /// its person said Yes and the row names someone else (`machine::kept`).
    /// One forgotten since (staff's include of a withdrawal no roster had
    /// listed) is none. Two reads, whatever the roster's size (a replay's
    /// is read every push): each move with whose it is (`whose`), and each
    /// key's person.
    fn roster_rows(&self, named: &[(String, String)]) -> CellResult<Vec<RosterRow>> {
        let people: std::collections::HashMap<String, String> = self.rows("SELECT workos_id, person FROM people WHERE person IS NOT NULL", vec![])?.iter().filter_map(|r| Some((r["workos_id"].as_str()?.to_string(), r["person"].as_str()?.to_string()))).collect();
        let q = "SELECT m.*, CASE WHEN m.agent IS NOT NULL AND y.value IS NOT NULL THEN y.value ELSE p.person END AS whose FROM moves m LEFT JOIN people p ON p.workos_id = m.workos_id LEFT JOIN meta y ON y.key = 'yes:' || m.old";
        let mut moves = std::collections::HashMap::new();
        for r in self.rows(q, vec![])? {
            let m = Move::read(&r).map_err(CellError::host)?;
            moves.insert(m.old.clone(), (m, r["whose"].as_str().map(str::to_string)));
        }
        Ok(named
            .iter()
            .filter_map(|(old, key)| {
                let (m, whose) = moves.get(old)?;
                let theirs = m.said_yes() && people.get(key).is_some_and(|person| whose.as_deref() == Some(person.as_str()));
                Some(RosterRow { old: old.clone(), state: m.state, reason: m.reason, kept: machine::kept(m, theirs), restartable: machine::restartable(m) })
            })
            .collect())
    }

    /// `m`'s person, told it changed (`tell`), if it has one.
    fn told(&self, m: &Move) -> CellResult<()> {
        if let Some(person) = self.whose(m)? {
            self.changed.borrow_mut().push(person);
        }
        Ok(())
    }

    fn moves(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<Move>> {
        self.rows(q, binds)?.iter().map(|r| Move::read(r).map_err(CellError::host)).collect()
    }

    fn get(&self, old: &str) -> CellResult<Option<Move>> {
        Ok(self.moves("SELECT * FROM moves WHERE old = ?", vec![text_value(old)])?.pop())
    }

    fn stage_parts(&self, stage: &str) -> CellResult<Vec<StagePart>> {
        let rows = self.rows("SELECT n, bytes, sha256, etag FROM parts WHERE stage = ? ORDER BY n", vec![text_value(stage)])?;
        Ok(rows.iter().map(|r| StagePart { n: r["n"].as_u64().unwrap_or(0) as u32, bytes: r["bytes"].as_u64().unwrap_or(0), sha256: r["sha256"].as_str().unwrap_or_default().into(), etag: r["etag"].as_str().unwrap_or_default().into() }).collect())
    }

    /// A move's columns as SQLite binds them.
    fn binds(m: &Move) -> Vec<SqlStorageValue> {
        m.values()
            .into_iter()
            .map(|c| match c {
                Col::Null => SqlStorageValue::Null,
                Col::Int(n) => SqlStorageValue::Integer(n),
                Col::Text(t) => SqlStorageValue::String(t),
            })
            .collect()
    }

    /// A new row, its person told when it comes in offered (bound already).
    fn insert(&self, m: &Move, offer: &str) -> CellResult<()> {
        let mut binds = Self::binds(m);
        binds.push(text_value(offer));
        self.exec(INSERT_MOVE, binds)?;
        if m.state == MoveState::Open {
            self.told(m)?;
        }
        Ok(())
    }

    /// A change: the move stored, its sweeps and routines queued for after
    /// (the alarm sends them), in the caller's transaction.
    fn apply(&self, s: &Step, now: i64) -> CellResult<()> {
        let mut binds = Self::binds(&s.to);
        binds.push(text_value(&s.to.old));
        self.exec(UPDATE_MOVE, binds)?;
        // its chat and who said Yes are its agent's binding's: let go with
        // it (staff's `restart-old`)
        if s.to.agent.is_none() {
            self.name_chat(&s.to.old, None)?;
            self.exec("DELETE FROM meta WHERE key = ?", vec![text_value(&yes_key(&s.to.old))])?;
        }
        // repair applies only while that retry runs or is held for another try
        if s.to.agent.is_none() || !matches!(s.to.state, MoveState::Asked | MoveState::Staging | MoveState::Importing | MoveState::Held) {
            self.set_repair(&s.to.old, false)?;
        }
        self.told(&s.to)?;
        for e in &s.effects {
            match e {
                Effect::Sweep { prefix } => self.exec("INSERT INTO sweeps (prefix, at_ms) VALUES (?, ?) ON CONFLICT (prefix) DO NOTHING", vec![text_value(prefix), SqlStorageValue::Integer(now)])?,
                Effect::Routine { agent, stage } => self.exec(
                    "INSERT INTO routines (stage, agent, tries, next_ms) VALUES (?, ?, 0, ?) ON CONFLICT (stage) DO UPDATE SET agent = excluded.agent, tries = 0, next_ms = excluded.next_ms",
                    vec![text_value(stage), text_value(agent), SqlStorageValue::Integer(now)],
                )?,
                Effect::Forget => {
                    self.exec("DELETE FROM moves WHERE old = ?", vec![text_value(&s.to.old)])?;
                    self.name_chat(&s.to.old, None)?;
                    self.set_repair(&s.to.old, false)?;
                    self.exec("DELETE FROM meta WHERE key = ?", vec![text_value(&yes_key(&s.to.old))])?;
                }
            }
        }
        Ok(())
    }
}
