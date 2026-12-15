//! An operator's wipe of a person (docs/api.md, Operators): everything that
//! is theirs or their agents' deleted, and their email and sign-in freed,
//! so their next sign-in is a new person (a new identity, so a new
//! computer, ledger and list: each is named by it).
//!
//!   GET  /api/people/{person}/wipe   the dry run: what a wipe deletes, or
//!                                    what is left of a wipe begun; it
//!                                    changes nothing
//!   POST /api/people/{person}/wipe   `{confirm, steps?}`: the wipe, as far
//!                                    as one call goes; called again, it
//!                                    goes on where it stopped
//!
//! `{person}` is an email or an identity. Only the deployment's operators
//! ask (`operator`): a key `FRAGMENT_OPERATORS` lists, whether or not anyone
//! holds it, or the key of an identity it lists. A key no one holds is the
//! one to wipe with: a wipe ends the keys and sessions of whom it wipes, so
//! an operator wiping themselves by their own identity could never run it
//! again (refused: `fragment_core::wipe::Refusal::Themselves`).
//!
//! **Where it runs.** Here, in the router, one bounded call at a time; the
//! Registry records how far it got and locks the person meanwhile
//! (registry/wipe.rs); each object a step touches does its own part, by a
//! call of its own: a fragment ends its life (ended.rs `wipe_owned`), a
//! computer empties itself (computer.rs `wipe`), and a ledger and a list
//! empty themselves (ledger.rs, principal.rs). The steps and their order are
//! `fragment_core::wipe::STEPS`; each is idempotent, and is recorded done
//! only once it is whole, so a wipe cut anywhere (a crash, a timeout, a
//! vendor's error) finishes when it is run again, and a finished one run
//! again finds nothing left.

use fragment_core::wipe::{self as rules, Progress, Step};
use fragment_nip98::Payload;
use fragment_proto::wipe::{Cleaning, ComputerFound, Found, Ran, WipeAsk, WipeReport, WipeState};
use fragment_proto::{limits, ErrorCode, IdentityKind, Role};
use serde_json::{json, Value};
use worker::*;

use crate::config::Config;
use crate::error::{CellError, CellResult};
use crate::fragment::calls::{WipeMembership, WipeOwned};
use crate::principal::calls::{WipeEnd, WipeExports, WipeView};
use crate::registry::calls::{self, WipeBegin, WipeBilling, WipeFacts, WipeLook, WipeStep};
use crate::registry::wipe::refused;
use crate::{ask_registry, authenticate, js, json_answer, principal, read_body, routed};

/// The marker a wipe's internal calls carry (routed.rs `marker`): the
/// router never passes it, so a request with it came from here.
pub const WIPE_HEADER: &str = "x-fragment-wipe";

/// Pages of a list (200 rows each: principal.rs) a wipe reads at most.
const LIST_PAGES_MAX: usize = 50;
/// Calls to a computer's own wipe one call makes at most (each deletes up
/// to ten pages of its saves' prefix).
const COMPUTER_CALLS_MAX: usize = 10;

/// Who asks a wipe: the operator's key, and their identity when they are
/// an operator by it (not by the key).
struct Operator {
    key: String,
    identity: Option<String>,
}

impl Operator {
    /// Who the wipe's record names as having begun it.
    fn name(&self) -> String {
        self.identity.clone().unwrap_or_else(|| fragment_core::npub::encode(&self.key))
    }
}

/// The operator a request is from: signed (a platform session never is an
/// operator's), by a key the deployment lists, held by anyone or no one
/// (no registry is asked: a wipe of its holder leaves it working), or by
/// the key of an identity it lists. Anyone else is 403.
async fn operator(env: &Env, cfg: &Config, req: &Request, url: &Url, body: &[u8]) -> CellResult<Operator> {
    if crate::names_for(req, url)? {
        return Err(CellError::invalid(crate::FOR_HONORED));
    }
    let key = authenticate(req, url, Payload::Read(body))?;
    let listed = cfg.operators()?;
    if fragment_core::permit::operator(listed, None, [key.as_str()]) {
        return Ok(Operator { key, identity: None });
    }
    let who = ask_registry(env, &calls::Resolve { key: key.clone() }).await?;
    match fragment_core::permit::operator(listed, Some(&who.id), [key.as_str()]) {
        true => Ok(Operator { key, identity: Some(who.id) }),
        false => Err(CellError::new(ErrorCode::Forbidden, "only the deployment's operators wipe a person")),
    }
}

// the CLI waits for a call that began its `connections` step by the
// deadline, then listed, vended and revoked, each within the vendor's time
const _: () = assert!(rules::CALL_ANSWER_MS >= rules::CALL_BUDGET_MS + 3 * crate::keys::VENDOR_TIMEOUT.as_millis() as i64, "the CLI waits out a wipe call's longest unit");

/// `/api/people/{person}/wipe`.
pub(crate) async fn route(mut req: Request, env: &Env, cfg: &Config, url: &Url, person: &str) -> CellResult<Response> {
    let body = read_body(&mut req, limits::BODY_MAX_BYTES).await?;
    let operator = operator(env, cfg, &req, url, &body).await?;
    let facts = ask_registry(env, &WipeLook { person: person.to_string() }).await?;
    match req.method() {
        Method::Get => json_answer(&report(env, &facts, vec![]).await?),
        Method::Post => {
            let ask: WipeAsk = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e} (a wipe names, in `confirm`, the identity its dry run answered)")))?;
            rules::confirmed(&facts.identity, Some(&ask.confirm)).map_err(refused)?;
            rules::may_wipe(operator.identity.as_deref(), &facts.identity).map_err(refused)?;
            let deadline = js::now_ms() + rules::CALL_BUDGET_MS;
            let ran = run(env, &facts.identity, &operator, ask.steps, deadline).await?;
            // read again by identity: a finished wipe frees the email
            let facts = ask_registry(env, &WipeLook { person: facts.identity.clone() }).await?;
            json_answer(&report(env, &facts, ran).await?)
        }
        m => Err(CellError::new(ErrorCode::NotFound, format!("no route {} {}", m.as_ref(), url.path()))),
    }
}

/// Runs the wipe of `person` from its first step not done, until it is
/// done, `steps` steps ran, or the call's time is spent; a step that does
/// not finish (its work is bigger than one call, or something it asked
/// failed) ends the call, said in its `Ran`. A finished wipe runs again
/// only the steps that need no registry (its computer, ledger and lists),
/// each idempotent: a straggler found after it is deleted, and nothing
/// else changes.
async fn run(env: &Env, person: &str, operator: &Operator, steps: Option<u32>, deadline: i64) -> CellResult<Vec<Ran>> {
    // begun (or going on): locked, every session and key of theirs ended
    let facts = ask_registry(env, &WipeBegin { identity: person.to_string(), by: operator.name() }).await?;
    let stored = facts.done.ok_or_else(|| CellError::host(format!("a wipe of {person} began and has no progress")))?;
    let mut progress = Progress::stored(i64::from(stored)).map_err(|c| CellError::host(format!("the registry counts {} steps of a wipe", c.0)))?;
    let limit = steps.map_or(rules::STEPS.len(), |n| (n as usize).min(rules::STEPS.len()));
    let mut ran = Vec::with_capacity(rules::STEPS.len());
    if progress.finished() {
        for step in [Step::Computer, Step::Ledger, Step::Lists].into_iter().take(limit) {
            ran.push(ran_of(step, run_step(env, &facts, step, deadline).await));
        }
        return Ok(ran);
    }
    // bounded: one step a pass, at most STEPS of them; each step's own work
    // is bounded (its units, and the call's deadline)
    while let Some(step) = progress.next() {
        if ran.len() >= limit || js::now_ms() > deadline {
            break;
        }
        let r = ran_of(step, run_step(env, &facts, step, deadline).await);
        let done = r.done;
        ran.push(r);
        if !done {
            break;
        }
        let recorded = ask_registry(env, &WipeStep { identity: person.to_string(), step }).await?;
        let next = Progress::stored(i64::from(recorded.done)).map_err(|c| CellError::host(format!("the registry counts {} steps of a wipe", c.0)))?;
        assert!(next.has_done(step), "a step recorded done is done");
        progress = next;
    }
    assert!(ran.len() <= rules::STEPS.len(), "a call runs each step at most once");
    Ok(ran)
}

/// A step's outcome as its report says it: done, or what it is waiting
/// for, or why it failed this time (the next call tries again).
fn ran_of(step: Step, outcome: CellResult<Did>) -> Ran {
    match outcome {
        Ok(did) => Ran { step: step.name().into(), done: did.done, deleted: did.deleted, note: did.note, cleaning: did.cleaning },
        Err(e) => Ran { step: step.name().into(), done: false, deleted: 0, note: Some(format!("failed this time ({:?}): {}", e.code, e.message)), cleaning: vec![] },
    }
}

/// What one step did in one call.
#[derive(Default)]
struct Did {
    done: bool,
    deleted: u64,
    note: Option<String>,
    /// The `cleanup` step's: what each fragment not cleaned yet has left.
    cleaning: Vec<Cleaning>,
}

impl Did {
    fn finished(deleted: u64) -> Did {
        Did { done: true, deleted, ..Did::default() }
    }

    fn going(deleted: u64, note: String) -> Did {
        Did { done: false, deleted, note: Some(note), ..Did::default() }
    }
}

/// One step of the wipe of `facts.identity`, as far as the call's time goes.
async fn run_step(env: &Env, facts: &WipeFacts, step: Step, deadline: i64) -> CellResult<Did> {
    let person = facts.identity.as_str();
    match step {
        Step::Computer => {
            // their own and each of their agents' own; a call cut short goes
            // on at the next, where a computer wiped already is quick to
            // wipe again
            let mut deleted = 0u64;
            let all = fragment_core::computer::computers_of(person, &facts.agents);
            // an agent's own computer that holds nothing (never made: a
            // Hermes agent's, on their own) is left as it is, unmarked; each
            // asked at once, as its wipe is begun below, so a person of many
            // agents spends no call's time asking one after another (Codex,
            // FIN-1223)
            // bounded: their agents are
            let views = futures_util::future::join_all(all.iter().skip(1).map(|c| crate::computer::call(env, c, &crate::computer::calls::WipeView {}))).await;
            let mut computers = vec![all[0].clone()];
            for (computer, view) in all.iter().skip(1).zip(views) {
                if holds_anything(&view?) {
                    computers.push(computer.clone());
                }
            }
            // each one's wipe begun before any is waited on, so their disks
            // settle at once, never one after another (an operator's CLI
            // stops after `WIPE_STALLED_MAX` calls that finish no step); one
            // that fails is asked again by the next call
            let begun = futures_util::future::join_all(computers.iter().map(|c| crate::computer::call(env, c, &crate::computer::calls::Wipe {}))).await;
            for w in begun {
                let w = w?;
                deleted += w.records + w.objects;
            }
            // bounded: their agents are, and COMPUTER_CALLS_MAX calls a computer
            for computer in computers {
                if js::now_ms() >= deadline {
                    return Ok(Did::going(deleted, format!("the call's time ran out before {computer}: the next call wipes on")));
                }
                // when its disk is settled, as its last answer said
                let mut settled_at = None;
                let mut more = true;
                // bounded: COMPUTER_CALLS_MAX calls, each its own pages, and
                // each wait within the call's deadline
                for _ in 0..COMPUTER_CALLS_MAX {
                    let w = crate::computer::call(env, &computer, &crate::computer::calls::Wipe {}).await?;
                    deleted += w.records + w.objects;
                    more = w.more;
                    if !more {
                        break;
                    }
                    // its disk still settles (`fpac::WIPE_SETTLE_MS`): waited out
                    // here, within the call's time, so each call of an operator's
                    // wipe spends its time on it and few come back with nothing
                    // done (Codex on #1552: the CLI stops after `WIPE_STALLED_MAX`
                    // such calls)
                    let settling = w.settle_ms.max(0);
                    let now = js::now_ms();
                    settled_at = (settling > 0).then_some(now + settling);
                    if now >= deadline {
                        break;
                    }
                    if settling > 0 {
                        Delay::from(std::time::Duration::from_millis(settling.min(deadline - now) as u64)).await;
                        // a wait that took the call's time begins no call more:
                        // the wipe's own goes on past its deadline (Codex on #1552)
                        if js::now_ms() >= deadline {
                            break;
                        }
                    }
                }
                if more {
                    let note = match settled_at {
                        Some(at) => format!("{computer}'s disk settles {} s more before its last list: the next call goes on", ((at - js::now_ms()).max(0) + 999) / 1000),
                        None => format!("{computer}'s saves' prefix holds more: the next call deletes on"),
                    };
                    return Ok(Did::going(deleted, note));
                }
            }
            Ok(Did::finished(deleted))
        }
        Step::Fragments => {
            let names = theirs(env, facts, true).await?;
            let (mut ended, mut skipped) = (0u64, vec![]);
            for (i, name) in names.iter().enumerate() {
                if i >= rules::FRAGMENTS_PER_CALL || js::now_ms() > deadline {
                    return Ok(Did::going(ended, format!("{} fragments left for the next call", names.len() - i)));
                }
                match crate::fragment::call(env, name, &wipe_owned(facts)).await {
                    Ok(w) => ended += u64::from(w.ended),
                    // someone else's: never touched (a wipe ends its person's only)
                    Err(e) if e.code == ErrorCode::Forbidden => skipped.push(name.clone()),
                    Err(e) => return Err(e),
                }
            }
            let note = (!skipped.is_empty()).then(|| format!("skipped, someone else's: {}", skipped.join(", ")));
            Ok(Did { done: true, deleted: ended, note, ..Did::default() })
        }
        Step::Memberships => {
            let mut left = 0u64;
            let mut asked = 0usize;
            for (principal, kind) in whom(facts) {
                for (fragment, role) in list(env, &principal).await? {
                    // theirs are ended (`Fragments`), a row left is gone already
                    if role.is_none_or(|r| r == Role::Owner) {
                        continue;
                    }
                    if asked >= rules::FRAGMENTS_PER_CALL || js::now_ms() > deadline {
                        return Ok(Did::going(left, "memberships left for the next call".into()));
                    }
                    asked += 1;
                    let left_now = crate::fragment::call(env, &fragment, &WipeMembership { principal: principal.clone(), kind }).await?;
                    left += u64::from(left_now);
                }
            }
            Ok(Did::finished(left))
        }
        Step::Cleanup => {
            let names = theirs(env, facts, false).await?;
            // each fragment not cleaned yet, and what it has left (its ended
            // lives' lists, app database and blobs, repo; their tries and
            // last error), so a cleanup that cannot finish says why
            let mut busy: Vec<Cleaning> = vec![];
            for (i, name) in names.iter().enumerate() {
                if i >= rules::FRAGMENTS_PER_CALL * 4 || js::now_ms() > deadline {
                    let mut note = format!("{} fragments not looked at yet", names.len() - i);
                    if !busy.is_empty() {
                        note = format!("{note}; {}", rules::cleanup_note(&busy));
                    }
                    return Ok(Did { done: false, note: Some(note), cleaning: shown(busy), ..Did::default() });
                }
                let ended = match crate::fragment::call(env, name, &wipe_owned(facts)).await {
                    Ok(ended) => ended,
                    // a row they left, of someone else's: nothing of theirs to clean
                    Err(e) if e.code == ErrorCode::Forbidden => continue,
                    Err(e) => return Err(e),
                };
                if ended.left != 0 {
                    busy.push(rules::cleaning(name, &ended.lives));
                }
            }
            match busy.is_empty() {
                true => Ok(Did::finished(names.len() as u64)),
                false => Ok(Did { done: false, note: Some(rules::cleanup_note(&busy)), cleaning: shown(busy), ..Did::default() }),
            }
        }
        // their ledger, and their Vault's secrets with it (vault.rs): each
        // a person's object of one row's worth once wiped
        Step::Ledger => {
            let v: Value = routed::ask_object(env, "LEDGER", person, "wipe/end", &json!({})).await?;
            let vault: Value = routed::ask_object(env, "VAULT", person, "wipe/end", &json!({})).await?;
            Ok(Did::finished(u64::from(v["held"] == true) + u64::from(vault["held"] == true)))
        }
        Step::Lists => {
            // their export first: its upload aborted and its archive deleted,
            // which the list's own end (one step, no await) cannot
            let e = principal::ask(env, person, &WipeExports { person: person.to_string() }).await?;
            if e.more {
                return Ok(Did::going(0, "their export's objects hold more: the next call deletes on".into()));
            }
            let mut rows = 0u64;
            for (whose, _) in whom(facts) {
                rows += principal::ask(env, &whose, &WipeEnd {}).await?.rows;
            }
            Ok(Did::finished(rows))
        }
        Step::Pictures => {
            // bytes another identity also set stay theirs
            let keys: Vec<String> = facts.pictures.iter().filter(|p| !p.shared).map(|p| format!("pictures/{}", p.sha)).collect();
            if !keys.is_empty() {
                js::blob_delete(env, js::BLOBS, &keys).await?;
            }
            Ok(Did::finished(keys.len() as u64))
        }
        // their org: their place taken in one registry turn, then what each
        // org it settled asks of Stripe (a cancel, or its seats' count)
        Step::Billing => {
            let b = ask_registry(env, &WipeBilling { identity: person.to_string() }).await?;
            Ok(Did { done: b.done, deleted: b.orgs, note: b.note, ..Did::default() })
        }
        // each account Pipes holds for their WorkOS user, its grant revoked
        // and then deleted (connections.rs `wipe`; FIN-588), while the
        // registry still names that user: done once none is left
        Step::Connections => {
            let w = crate::connections::wipe(env, Config::from_env(env), person, deadline).await?;
            Ok(Did { done: w.done(), deleted: w.deleted, note: w.note(), ..Did::default() })
        }
        // its rows go as the registry records it done (`WipeStep`)
        Step::Registry => Ok(Did::finished(0)),
    }
}

/// `wipe/end`'s body for a fragment of the wiped person's: whose it is, and
/// their agents, whose lists the wipe empties (so the fragment's cleanup
/// does not wait to tell them: ended.rs).
fn wipe_owned(facts: &WipeFacts) -> WipeOwned {
    WipeOwned { owner: facts.identity.clone(), agents: facts.agents.clone() }
}

/// The fragments a report names of those not cleaned yet: a bounded few.
fn shown(mut busy: Vec<Cleaning>) -> Vec<Cleaning> {
    busy.truncate(rules::NAMES_SHOWN_MAX);
    busy
}

/// The person and each agent of theirs, with their kind.
fn whom(facts: &WipeFacts) -> Vec<(String, IdentityKind)> {
    let mut out = vec![(facts.identity.clone(), IdentityKind::Person)];
    out.extend(facts.agents.iter().map(|a| (a.clone(), IdentityKind::Agent)));
    out
}

/// A list's rows (`WipeView`, a page at a time): each fragment, and the
/// role it holds there (`None`: one it left, or ended).
async fn list(env: &Env, principal: &str) -> CellResult<Vec<(String, Option<Role>)>> {
    let mut rows = vec![];
    let mut after: Option<String> = None;
    // bounded: LIST_PAGES_MAX pages
    for _ in 0..LIST_PAGES_MAX {
        let page = principal::ask(env, principal, &WipeView { after: after.clone() }).await?;
        after = page.rows.last().map(|r| r.fragment.clone());
        rows.extend(page.rows.into_iter().map(|r| (r.fragment, r.role)));
        if !page.more {
            return Ok(rows);
        }
    }
    Err(CellError::host(format!("{principal}'s list holds more than {LIST_PAGES_MAX} pages")))
}

/// The fragments that are the person's on their and their agents' lists
/// (`live`: those they own; else also every row no role names now, an
/// ended fragment's or one they left, which a fragment not theirs refuses
/// to end: `Cleanup`), and the agent fragments the registry names: each
/// once, sorted.
async fn theirs(env: &Env, facts: &WipeFacts, live: bool) -> CellResult<Vec<String>> {
    let mut names = facts.agent_fragments.clone();
    for (principal, _) in whom(facts) {
        for (fragment, role) in list(env, &principal).await? {
            if role == Some(Role::Owner) || (role.is_none() && !live) {
                names.push(fragment);
            }
        }
    }
    names.retain(|n| fragment_proto::valid_fragment_name(n));
    names.sort_unstable();
    names.dedup();
    Ok(names)
}

/// What a wipe finds of the person (a dry run's: what it deletes; once
/// wiped: what is left), and where their wipe is.
async fn report(env: &Env, facts: &WipeFacts, ran: Vec<Ran>) -> CellResult<WipeReport> {
    let progress = facts.done.map(|d| Progress::stored(i64::from(d))).transpose().map_err(|c| CellError::host(format!("the registry counts {} steps of a wipe", c.0)))?;
    let state = match progress {
        None => WipeState::Live,
        Some(p) if p.finished() => WipeState::Wiped,
        Some(_) => WipeState::Wiping,
    };
    let found = survey(env, facts, state).await?;
    Ok(WipeReport {
        identity: facts.identity.clone(),
        email: facts.email.clone(),
        state,
        next: progress.and_then(Progress::next).map(|s| s.name().to_string()),
        done: state == WipeState::Wiped && found.is_empty(),
        found,
        ran,
    })
}

/// What the person and their agents hold now, from each object a wipe
/// empties: the registry's rows (`facts`), their lists, computer and ledger.
/// Whether a computer's wipe view (`calls::WipeView`) finds anything of
/// it: made, or its saves, its archives or its disk's objects left. An
/// agent's own computer never made (an agent on its person's own) holds
/// nothing, and a wipe leaves it unmarked.
fn holds_anything(c: &Value) -> bool {
    c["made"] == true || c["saves"].as_u64().unwrap_or(0) > 0 || c["backups"].as_u64().unwrap_or(0) > 0 || c["disk"].as_u64().unwrap_or(0) > 0 || c["more"] == true
}

async fn survey(env: &Env, facts: &WipeFacts, state: WipeState) -> CellResult<Found> {
    let (mut fragments, mut memberships, mut lists) = (vec![], vec![], 0u64);
    for (principal, _) in whom(facts) {
        for (fragment, role) in list(env, &principal).await? {
            lists += 1;
            match role {
                None => {}
                Some(Role::Owner) => fragments.push(fragment),
                Some(role) => memberships.push(format!("{fragment} ({}, {principal})", role.as_str())),
            }
        }
    }
    let found = |computer: String, c: Value| ComputerFound {
        computer,
        phase: c["phase"].as_str().map(str::to_string),
        saves: c["saves"].as_u64().unwrap_or(0),
        backups: c["backups"].as_u64().unwrap_or(0),
        more: c["more"] == true,
        snapshot: c["snapshot"] == true,
    };
    // their agents' own computers, each as found, all asked at once
    let mut computers = vec![];
    // bounded: their agents are
    let theirs: Vec<String> = fragment_core::computer::computers_of(&facts.identity, &facts.agents).into_iter().skip(1).collect();
    let views = futures_util::future::join_all(theirs.iter().map(|c| crate::computer::call(env, c, &crate::computer::calls::WipeView {}))).await;
    for (computer, c) in theirs.into_iter().zip(views) {
        let c = c?;
        if holds_anything(&c) {
            computers.push(found(computer, c));
        }
    }
    let computer = fragment_core::computer::default_computer_of(&facts.identity);
    let c = crate::computer::call(env, &computer, &crate::computer::calls::WipeView {}).await?;
    let ledger: Value = routed::ask_object(env, "LEDGER", &facts.identity, "wipe/view", &json!({})).await?;
    let vault: Value = routed::ask_object(env, "VAULT", &facts.identity, "wipe/view", &json!({})).await?;
    Ok(Found {
        sign_ins: facts.sign_ins,
        keys: facts.keys,
        sessions: facts.sessions,
        pictures: facts.pictures.len() as u64,
        // a wiped person's agents are gone; their lists were read above
        agents: if state == WipeState::Wiped { vec![] } else { facts.agents.clone() },
        fragments: rules::listed(fragments),
        memberships: rules::listed(memberships),
        computer: Some(found(computer, c)),
        computers,
        ledger: ledger["held"] == true,
        vault: vault["held"] == true,
        lists,
        orgs: facts.orgs.clone(),
    })
}
