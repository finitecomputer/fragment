//! Calling an operation (docs/api.md, Apps): the supervisor checks
//! the caller's role against the operation's declared role, bounds the
//! input, and runs it in the `app` facet, where a mutation and its ledger
//! row commit together. Callers who hold only the `public` floor (visitors
//! to a public fragment) are rate limited. A job is not run here: calling
//! one records a run and starts its Workflow (`jobs.rs`).

use std::collections::BTreeMap;

use fragment_core::permit::Action;
use fragment_core::facet::{self, Answer, Answered, Refusal};
use fragment_core::npub;
use fragment_proto::{canonical_json, kept_raw, limits, valid_op_id, ErrorCode, OpCall, OpDecl, OpKind, Role, Via};
use serde::Deserialize;
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use worker::wasm_bindgen::JsValue;
use worker::*;

use crate::channels::Settled;
use crate::error::{CellError, CellResult};
use crate::fragment::{decide, json_response, Caller, Facts, FragmentCell, MetaKey};
use crate::jobs::NewRun;
use crate::js::{self, AppCode};
use crate::plane::PLATFORM_JS;

/// Operation ids a job's steps use; callers cannot choose them.
pub const JOB_ID_PREFIX: &str = "job:";
/// A browser posts to a channel at `__op/channels/<channel>` (`call_op`).
const SITE_POST_PREFIX: &str = "channels/";
/// How long the facet's ledger recognizes an id: a call with it within
/// this is a replay; after it, the same id runs again as a new run. The
/// facet takes the window from each call, so this is its one definition.
pub(crate) const LEDGER_KEPT_MS: i64 = 7 * 24 * 3600 * 1000;

/// The platform code this cell carries: `platform.js`, and the
/// `limits.js` it imports (generated from the Rust limits and rules:
/// `fragment_core::facet`), with their content address. Both come with the
/// cell deploy, not with an install, so the address joins the loader id
/// when the app is loaded, not when its code is stored. Computed once per
/// isolate from constants compiled into that isolate: it has nothing to
/// invalidate and cannot go stale.
struct Platform {
    limits: String,
    id: String,
}

fn platform() -> &'static Platform {
    static PLATFORM: std::sync::OnceLock<Platform> = std::sync::OnceLock::new();
    PLATFORM.get_or_init(|| {
        let limits = facet::limits_js();
        let mut hasher = Sha256::new();
        hasher.update(PLATFORM_JS.as_bytes());
        hasher.update(b"\0");
        hasher.update(facet::LIMITS_MODULE.as_bytes());
        hasher.update(b"\0");
        hasher.update(limits.as_bytes());
        Platform { id: hex::encode(hasher.finalize()), limits }
    })
}

/// What keys a caller's id: ids are the caller's, so one caller can
/// neither replay nor block another's id. The caller is its principal, and
/// the asker an agent acts for when that is not its owner (`other`), another
/// entity: a mutation's ledger row and a post's record are keyed alike.
pub(crate) fn callers_id(principal: &str, other: Option<&str>, id: &str) -> String {
    match other {
        None => format!("{principal}/{id}"),
        Some(asker) => format!("{principal}~{}/{id}", npub::display(asker)),
    }
}

/// Whom an app is told calls it (`call.principal`, `job.principal`), and
/// the agent that calls for them (`call.agent`, `job.agent`): the asker an
/// agent calls for, and that agent; else the caller, and none (decision
/// R17, FIN-720). One rule for an op and a job; its signer stays the
/// ledger's and the replay's.
pub(crate) fn told(principal: &str, asker: Option<&str>) -> (String, Option<String>) {
    match asker {
        Some(asker) => (npub::display(asker), Some(npub::display(principal))),
        None => (npub::display(principal), None),
    }
}

/// One admitted call: who runs which operation, and how deep in a chain of
/// triggered runs it is.
pub(crate) struct Invocation<'a> {
    /// Who the ledger records: an identity, an anonymous visitor, or the fragment itself (its key).
    pub principal: &'a str,
    /// Whom an agent calls for (`for`, decision R17): the app's
    /// `call.principal`, so what it does for someone is theirs, while the
    /// ledger and the records name the agent (`call.agent`).
    pub asker: Option<&'a str>,
    /// That asker when it is someone else than the agent's owner (a
    /// mandate's: FIN-720), another entity than the agent's own: its own
    /// replays (`ledger_id`, a run's `call_id`), and what its run is
    /// charged under (`runs.asker`).
    pub other: Option<&'a str>,
    pub role: Role,
    pub op: &'a str,
    pub decl: OpDecl,
    /// The caller's operation id.
    pub id: String,
    pub input: Value,
    pub depth: u32,
    /// How a job started this way is recorded: a call, or a step of its parent run.
    pub via: Via,
    pub trigger: Option<String>,
}

/// The hash a call's id is recorded with: its operation and its input's
/// canonical JSON text (`fragment_proto::canonical_json`).
pub(crate) fn input_sha(op: &str, canonical_input: &str) -> String {
    hex::encode(Sha256::digest(format!("{op}\n{canonical_input}")))
}

/// The facet refused a call: nothing of the call committed.
fn refused(why: Refusal, op: &str) -> CellError {
    let message = match why {
        Refusal::StorageFull => format!("the app's database is full ({} MiB): the mutation was rolled back", limits::APP_DB_MAX_BYTES / (1024 * 1024)),
        Refusal::ConflictingBody => "this operation id was already used with a different input".to_string(),
        Refusal::UnknownOperation => format!("the app has no method {op:?}"),
    };
    CellError::new(why.code(), message)
}

/// A result is bounded here too, by its text's length: the facet's own
/// bound runs in the author's realm.
fn bounded(answer: Answered) -> CellResult<Answered> {
    let bytes = answer.result.get().len();
    if bytes > limits::RESULT_MAX_BYTES {
        return Err(CellError::too_large("operation result", bytes, limits::RESULT_MAX_BYTES));
    }
    Ok(answer)
}

/// The loader id of the code installed now, or why there is none: the
/// loader memoizes a worker by its id, so the id names every byte it runs,
/// the app's modules (the stored loader_id) and the platform code this cell
/// carries (platform.js and limits.js), which a cell deploy changes under
/// code installed before it. And one loaded worker per fragment (its key
/// joins the id): its env holds this fragment's capabilities, and its
/// module state is this fragment's alone.
fn installed_id(loader_id: &str, npub: &str) -> String {
    format!("{loader_id}:{}:{npub}", platform().id)
}

#[derive(Deserialize)]
struct CodeRow {
    loader_id: String,
    npub: Option<String>,
}

/// The loader id `start` asks for: one statement.
fn read_installed_id(sql: &SqlStorage) -> Result<String, String> {
    let rows: Vec<CodeRow> = sql
        .exec("SELECT c.loader_id, (SELECT value FROM meta WHERE key = ?) AS npub FROM code c WHERE c.id = 1", vec![MetaKey::Npub.key().into()])
        .and_then(|c| c.to_array())
        .map_err(|e| format!("the code row: {e}"))?;
    let row = rows.into_iter().next().ok_or("the live commit has no app.mjs (deploy one)")?;
    Ok(installed_id(&row.loader_id, row.npub.as_deref().ok_or("a created fragment has no npub")?))
}

#[derive(Deserialize)]
struct SourceRow {
    loader_id: String,
    source: String,
    modules: String,
    cpu_ms: u32,
    npub: Option<String>,
    name: Option<String>,
}

/// The code the loader asks for by `id`, read now: the id is checked against
/// the code row, so a worker is never built under an id that names other
/// bytes (the code changed between `start` and the loader's call: the
/// load fails, and the next call starts from the code installed then).
fn read_installed_code(sql: &SqlStorage, id: &str) -> Result<AppCode, String> {
    let rows: Vec<SourceRow> = sql
        .exec(
            "SELECT c.loader_id, c.source, c.modules, c.cpu_ms, (SELECT value FROM meta WHERE key = ?) AS npub, (SELECT value FROM meta WHERE key = ?) AS name
             FROM code c WHERE c.id = 1",
            vec![MetaKey::Npub.key().into(), MetaKey::Name.key().into()],
        )
        .and_then(|c| c.to_array())
        .map_err(|e| format!("the code row: {e}"))?;
    let row = rows.into_iter().next().ok_or("the live commit has no app.mjs (deploy one)")?;
    let npub = row.npub.ok_or("a created fragment has no npub")?;
    if installed_id(&row.loader_id, &npub) != id {
        return Err(format!("the loader asked for {id}, which is not the installed code any more"));
    }
    assert!(row.cpu_ms > 0 && row.cpu_ms <= limits::APP_CPU_MS, "stored cpu_ms is within the limit");
    let modules: BTreeMap<String, String> = crate::json_text(&row.modules).map_err(|e| format!("the stored applib modules: {e}"))?;
    Ok(AppCode {
        fragment: row.name.ok_or("a created fragment has no name")?,
        platform: PLATFORM_JS,
        limits: &platform().limits,
        source: row.source,
        modules,
        cpu_ms: row.cpu_ms,
    })
}

/// This fragment's app loader (js.rs `AppLoader`), made once per activation:
/// its callbacks read the code row themselves when they run.
pub(crate) fn app_loader(ctx: &JsValue, env: &JsValue, sql: SqlStorage) -> js::AppLoader {
    let for_id = sql.clone();
    js::AppLoader::new(ctx, env, move || read_installed_id(&for_id), move |id| read_installed_code(&sql, id))
}

impl FragmentCell {
    /// The running app facet for the installed code. A call reads only
    /// whether there is code: the facet table answers the running facet,
    /// and the loader's callbacks read the code when there is none.
    pub(crate) fn facet(&self) -> CellResult<js::Facet> {
        let Some(loader_id) = self.installed_code()? else {
            return Err(CellError::new(ErrorCode::NoCode, "the live commit has no app.mjs (deploy one)"));
        };
        // the version the loader runs (installed_id less this fragment's
        // key, which is the same for every version of it): one dynamic worker a day
        self.note_dynamic_worker(&format!("{loader_id}:{}", platform().id));
        self.app.facet(&self.raw, &self.app_facet()?)
    }

    /// Test fleets only: one capability call, counted against the
    /// `facet-calls` lever's budget for the facet's current start and
    /// refused past it in the runtime's words (`facet::at_limit`), as
    /// Cloudflare refuses a facet's subrequests past its life's limit: the
    /// refusal to answer, which is the runtime's and never the platform's
    /// own failure (the caller answers it unmarked).
    pub(crate) fn facet_calls_lever(&self) -> CellResult<Option<CellError>> {
        if !self.cfg.test_hooks {
            return Ok(None);
        }
        let Some(limit) = self.meta(MetaKey::TestFacetCalls)?.and_then(|n| n.parse::<u64>().ok()) else {
            return Ok(None);
        };
        let start = self.app.starts();
        let (at, made) = self.facet_calls.get();
        let made = if at == start { made + 1 } else { 1 };
        self.facet_calls.set((start, made));
        Ok((made > limit).then(|| CellError::host(format!("Too many subrequests by single Worker invocation (a test lever: {limit} capability calls a facet start)"))))
    }

    /// The installed app code's identity (its stored loader id), when live has an app.
    pub(crate) fn installed_code(&self) -> CellResult<Option<String>> {
        let rows = self.rows("SELECT loader_id FROM code WHERE id = 1", vec![])?;
        Ok(rows.first().map(|r| r["loader_id"].as_str().expect("code.loader_id is TEXT NOT NULL").to_string()))
    }

    /// `POST /api/f/<name>/ops/<op>`: a signed caller. `reads`: `POST
    /// /api/f/<name>/reads/<op>`, what another app's `job.read` asks as its
    /// owner (FIN-615, PR 16b): a query alone. `depth`: hop depth carried by
    /// internal `job.invoke` calls (0 for external callers). `report_kind`:
    /// attach `x-fragment-op-kind` for internal `job.invoke` callers.
    pub(crate) async fn api_op(&self, caller: &Caller, op: &str, body: OpCall, reads: bool, depth: u32, report_kind: bool) -> CellResult<Response> {
        let who = self.caller_id(caller)?.to_string();
        let facts = self.facts()?;
        let (result, kind) = self.call_op_with_kind(caller, &facts, &who, false, op, body, reads, depth).await?;
        let mut resp = json_response(&result)?;
        if report_kind {
            if let Some(kind) = kind {
                resp.headers_mut().set(crate::jobs::OP_KIND_HEADER, kind.as_str())?;
            }
        }
        Ok(resp)
    }

    /// Checks and runs one call from outside. `principal` is who the ledger
    /// records (an identity, or an anonymous visitor's id); `link` says the
    /// caller holds the share link. The caller's standing is read once and
    /// decided twice. `reads`: a query alone, refused otherwise once the
    /// caller may see the fragment (`api_op`).
    #[allow(clippy::too_many_arguments)]
    pub(crate) async fn call_op(&self, caller: &Caller, facts: &Facts, principal: &str, link: bool, op: &str, body: OpCall, reads: bool) -> CellResult<Answered> {
        Ok(self.call_op_with_kind(caller, facts, principal, link, op, body, reads, 0).await?.0)
    }

    #[allow(clippy::too_many_arguments)]
    async fn call_op_with_kind(
        &self,
        caller: &Caller,
        facts: &Facts,
        principal: &str,
        link: bool,
        op: &str,
        body: OpCall,
        reads: bool,
        depth: u32,
    ) -> CellResult<(Answered, Option<OpKind>)> {
        // A browser's post (`fragment.post`) takes the call's door on the
        // site, `__op/channels/<channel>` with the body as the input, and so
        // its checks: JSON only, and a session or an anonymous principal.
        // No operation name has a `/`, so none is ever mistaken for one.
        if let Some(channel) = op.strip_prefix(SITE_POST_PREFIX).filter(|_| caller.site) {
            let (record, replayed) = self.post(caller, facts, principal, link, channel, &body.id, &body.input).await?;
            let result = serde_json::value::to_raw_value(&record).expect("a record serializes");
            return Ok((Answered { result, replayed }, None));
        }
        let standing = self.standing(caller, link)?;
        // Whether the caller can see the fragment at all comes before
        // anything about its operations.
        decide(facts.visibility, standing, Action::Read(Role::Public))?;
        let decl = self.declared(op)?;
        let kind = decl.kind;
        if reads && decl.kind != OpKind::Query {
            return Err(CellError::new(ErrorCode::Forbidden, format!("{op} is no query: an app reads another app's queries alone")));
        }
        // a query reads (docs/MODEL.md), so an agent's owner may ask it; a
        // mutation or a job acts, which takes a membership of one's own
        let action = if decl.kind == OpKind::Query { Action::Read(decl.role) } else { Action::Act(decl.role) };
        let role = decide(facts.visibility, standing, action)?;
        // a mutation or a job writes: past its owner's overdraft the fragment
        // takes none, and its queries still answer
        let writes = decl.kind != OpKind::Query;
        if writes {
            self.writable().await?;
        }
        // Members act with their own role, which is never `public`: only
        // callers holding the public floor alone are rate limited.
        if role == Role::Public && !self.rate.borrow_mut().allow(principal, js::now_ms()) {
            return Err(CellError::new(ErrorCode::RateLimited, "too many public calls this minute; retry shortly"));
        }
        if !valid_op_id(&body.id) || body.id.starts_with(JOB_ID_PREFIX) {
            return Err(CellError::invalid("operation id must match ^[A-Za-z0-9._:-]{1,128}$ and not start with job:"));
        }
        let asker = caller.signed.as_ref().and_then(|s| s.acting_for.as_deref());
        let other = caller.signed.as_ref().and_then(|s| s.other_asker());
        let inv = Invocation { principal, asker, other, role, op, decl, id: body.id, input: body.input, depth, via: Via::Call, trigger: None };
        let result = self.invoke(inv).await?;
        // a job's run, queued, starts after the answer; a query queues nothing
        if writes {
            self.later();
        }
        Ok((result, Some(kind)))
    }

    /// Runs an admitted call: a query or a mutation in the facet, or a job's
    /// run recorded (the caller launches queued runs afterwards). The input
    /// is written as canonical JSON once: its size, its hash, and the text
    /// the app parses are all that one text.
    pub(crate) async fn invoke(&self, inv: Invocation<'_>) -> CellResult<Answered> {
        let input_text = canonical_json(&inv.input);
        if input_text.len() > limits::INPUT_MAX_BYTES {
            return Err(CellError::too_large("operation input", input_text.len(), limits::INPUT_MAX_BYTES));
        }
        // the app is handed this text, and answers what it keeps of it as
        // raw JSON: text serde_json will not keep so (fragment_proto::RESERVED_KEY)
        // is refused before anything runs
        kept_raw(&input_text).map_err(|why| CellError::invalid(format!("an operation's input: {why}")))?;
        if let Some(schema) = &inv.decl.input {
            fragment_core::schema::validate(schema, &inv.input, fragment_core::schema::Checked::Input).map_err(|e| CellError::invalid(format!("input {e}")))?;
        }
        let input_sha = input_sha(inv.op, &input_text);
        if inv.decl.kind == OpKind::Job {
            let started = self.start_run(NewRun {
                op: inv.op,
                via: inv.via,
                trigger: inv.trigger,
                principal: inv.principal,
                asker: inv.other,
                acting_for: inv.asker,
                role: inv.role,
                depth: inv.depth,
                call: Some((&inv.id, &input_sha)),
                input: inv.input,
                owner_read_only: None,
            })?;
            let result = serde_json::value::to_raw_value(&json!({ "run": started.id, "status": started.status })).expect("a run's id and status serialize");
            return Ok(Answered { result, replayed: started.replayed });
        }
        let facet = self.facet()?;
        self.sweep(&facet).await?;
        let (told, agent) = told(inv.principal, inv.asker);
        let answered = match inv.decl.kind {
            OpKind::Query => {
                // a query publishes nothing, so it is told no channels
                let meta = json!({ "principal": told, "agent": agent, "role": inv.role });
                match facet.query(inv.op, &input_text, &meta).await? {
                    Answer::Ran(q) => bounded(Answered { result: q.result, replayed: false }),
                    Answer::Refused(why) => Err(refused(why, inv.op)),
                }
            }
            OpKind::Mutation => {
                let meta = json!({
                    "principal": told,
                    "agent": agent,
                    "role": inv.role,
                    "channels": self.declared_channel_names()?,
                });
                self.mutate(&facet, &inv, &input_sha, &input_text, meta).await
            }
            OpKind::Job => unreachable!("a job's call records a run above"),
        }?;
        self.as_declared(&inv, answered)
    }

    /// An answer its operation's declared `output` admits, checked by the
    /// one validator inputs are (fragment_core::schema), or the refusal its
    /// author sees: an `output.refused` event in the fragment's log, and to
    /// the caller `app_failed` with reason `output_mismatch`. The answer is
    /// never passed on. A mutation's change stands: it committed in the
    /// facet before it answered, as a result too large to pass on does
    /// (`bounded`). An answer too deep to read is refused the same way, the
    /// app's to fix, never retried as the host's. The refusal names only
    /// what the schema declares (`Checked::Answer`): every viewer reads the
    /// log. An operation that declares none answers as it always did.
    fn as_declared(&self, inv: &Invocation<'_>, answered: Answered) -> CellResult<Answered> {
        let Some(schema) = &inv.decl.output else { return Ok(answered) };
        let Err(why) = fragment_core::schema::check_answer(schema, answered.result.get()) else { return Ok(answered) };
        let stands = if inv.decl.kind == OpKind::Mutation { " (its change stands: it committed before it answered)" } else { "" };
        let message = format!("{} answered what its declared output does not admit, so the answer was not passed on: {why}{stands}", inv.op);
        self.event("output.refused", &message, json!({ "op": inv.op, "id": inv.id, "principal": npub::display(inv.principal), "why": why }));
        Err(CellError::new(ErrorCode::AppFailed, message).because(fragment_proto::Reason::OutputMismatch))
    }

    /// A mutation: recorded as pending, run in the facet (where it and its
    /// ledger row commit together), then settled (channels.rs).
    async fn mutate(&self, facet: &js::Facet, inv: &Invocation<'_>, input_sha: &str, input_text: &str, mut meta: Value) -> CellResult<Answered> {
        let ledger_id = callers_id(inv.principal, inv.other, &inv.id);
        if inv.decl.ephemeral {
            return self.mutate_ephemeral(facet, inv, &ledger_id, input_sha, input_text, meta).await;
        }
        // One call settles an id at a time: a retry that arrives while the
        // first is still running waits for it, then replays.
        let _held = self.hold(&ledger_id).await;
        // the code this call runs, read before it runs: what its effects are
        // stamped by (`code_author`), whatever an install lands meanwhile
        let code = self.installed_code()?;
        let (mut pending, fresh) = self.begin(&ledger_id, inv.op, inv.principal, inv.depth, code.as_deref())?;
        // A row an earlier attempt left: until this call's answer says whose
        // run the facet holds (that attempt's, replayed, or this one's), the
        // code that wrote it is not known, so the row names none meanwhile.
        // A reply lost now stamps its effects app code's (`code_author`),
        // never a release's word; the answer puts back the code it names.
        let earlier = match fresh {
            true => None,
            false => {
                let earlier = pending.code.clone();
                self.pending_code(&mut pending, None)?;
                earlier
            }
        };
        meta["run"] = pending.seq.into();
        meta["ledgerMs"] = self.ledger_kept_ms()?.into();
        let call = js::Mutation { ledger_id: &ledger_id, op: inv.op, input_sha, input: input_text, meta: &meta };
        let answer = match facet.mutate(call).await {
            Ok(answer) => answer,
            Err(e) => {
                // A node that could not load the app ran nothing. Otherwise
                // the author's code usually threw and the facet rolled back;
                // its ledger says whether this run committed anyway (an
                // answer lost after the commit). A row an earlier attempt
                // left is the sweep's.
                match (fresh, e.code) {
                    (false, _) => {}
                    (true, ErrorCode::NodeFull) => self.forget(&pending)?,
                    (true, _) => {
                        self.settle_from_ledger(facet, &pending).await?;
                    }
                }
                return Err(e);
            }
        };
        let ran = match answer {
            Answer::Ran(ran) => ran,
            Answer::Refused(why) => {
                // nothing ran: a run the facet holds is the earlier attempt's
                match fresh {
                    true => self.forget(&pending)?,
                    false => self.pending_code(&mut pending, earlier)?,
                }
                return Err(refused(why, inv.op));
            }
        };
        let (replayed, run) = (ran.replayed, ran.run);
        if !replayed {
            if run != Some(pending.seq) {
                // Fail closed: the sweep asks the facet's ledger which run it holds.
                return Err(CellError::host(format!("the facet committed run {run:?}, not run {}", pending.seq)));
            }
            if !fresh {
                self.restate(&mut pending, inv.op, inv.depth, code)?;
            }
        } else if !fresh {
            // the earlier attempt's run, replayed: its code wrote it
            self.pending_code(&mut pending, earlier)?;
        }
        // The facet answers the run it holds for this id. That run is this
        // row's when it just committed, or when an earlier try of it has not
        // settled yet; any other run settled long ago (a replay applies
        // nothing again), and a row that is not its run never committed.
        if run == Some(pending.seq) {
            if let Settled::Refused(why) = self.apply(&pending, &ran.effects).await? {
                return Err(CellError::new(ErrorCode::AppFailed, format!("{} committed, but the platform refused its effects: {why}", inv.op)));
            }
        } else {
            self.forget(&pending)?;
        }
        bounded(Answered { result: ran.result, replayed })
    }

    /// An ephemeral mutation (docs/api.md, Apps): the facet runs it in its own
    /// transaction and keeps no ledger row, so there is no pending row, no
    /// `ops` record, and nothing to settle after a crash; the same id runs
    /// again. It has no effects (their outbox is the ledger row): the facet
    /// refuses them, and any that got past it (the app's code can defeat
    /// that check) are refused here, its own writes standing.
    async fn mutate_ephemeral(&self, facet: &js::Facet, inv: &Invocation<'_>, ledger_id: &str, input_sha: &str, input_text: &str, mut meta: Value) -> CellResult<Answered> {
        meta["ephemeral"] = true.into();
        let call = js::Mutation { ledger_id, op: inv.op, input_sha, input: input_text, meta: &meta };
        let ran = match facet.mutate(call).await? {
            Answer::Ran(ran) => ran,
            Answer::Refused(why) => return Err(refused(why, inv.op)),
        };
        self.broadcast_changed(inv.op);
        if ran.effects.as_array().is_none_or(|e| !e.is_empty()) {
            let why = "an ephemeral mutation has no effects";
            self.event("effects.refused", &format!("{} {}: {why}", inv.op, inv.id), json!({ "op": inv.op, "id": inv.id, "principal": npub::display(inv.principal), "why": why }));
            return Err(CellError::new(ErrorCode::AppFailed, format!("{} committed, but the platform refused its effects: {why}", inv.op)));
        }
        bounded(Answered { result: ran.result, replayed: false })
    }

    /// The ledger window this fragment's facet keeps: `LEDGER_KEPT_MS`, or
    /// a shorter one a test set (on fleets with test hooks only).
    fn ledger_kept_ms(&self) -> CellResult<i64> {
        if !self.cfg.test_hooks {
            return Ok(LEDGER_KEPT_MS);
        }
        Ok(self.meta(MetaKey::TestLedgerMs)?.and_then(|v| v.parse().ok()).unwrap_or(LEDGER_KEPT_MS))
    }

    /// Test fleets: while a `fail-*` or `drop-effects` lever (`test_fragment`)
    /// counts above zero, one less, and `why` fails.
    pub(crate) fn test_countdown(&self, key: MetaKey, why: &str) -> CellResult<()> {
        let left: u64 = if self.cfg.test_hooks { self.meta(key)?.and_then(|n| n.parse().ok()).unwrap_or(0) } else { 0 };
        if left == 0 {
            return Ok(());
        }
        self.set_meta(key, &(left - 1).to_string())?;
        Err(CellError::host(format!("{why} (a test hook)")))
    }

    /// `POST /api/test/fragment {fragment, op, …}`, the router's, on fleets
    /// with test hooks only: the levers the e2e pulls on one fragment
    /// (docs/api.md, Test levers).
    pub(crate) async fn test_fragment(&self, body: &Value) -> CellResult<Value> {
        assert!(self.cfg.test_hooks, "the route answers only on fleets with test hooks");
        if body["op"] == "ended" {
            // an ended life's cleanup, which outlives it (ended.rs)
            return self.ended_view();
        }
        if body["op"] == "ended-due" {
            // every part of its ended lives due now, held ones too, as a
            // wipe's call makes them (ended.rs), and the alarm armed
            self.ended_due_now()?;
            self.schedule().await?;
            return self.ended_view();
        }
        if body["op"] == "search-index" {
            // a life's search index, an ended life's too (searchable.rs)
            return self.search_index_lever(body).await;
        }
        if body["op"] == "hold-index" {
            let on = body["on"] == true;
            self.test_hold_index.set(on);
            if !on {
                self.flush_index().await;
            }
            return Ok(json!({ "on": on }));
        }
        if body["op"] == "hold-card" {
            // the alarm's pass waits while on where it chooses its card's
            // shot (fragment.rs `on_alarm`); `waiting`, whether one waits now
            if let Some(on) = body["on"].as_bool() {
                self.test_hold_card.set((on, self.test_hold_card.get().1));
            }
            let (on, waiting) = self.test_hold_card.get();
            return Ok(json!({ "on": on, "waiting": waiting }));
        }
        if body["op"] == "hold-launch" {
            // a launch's batch, made, waits while on before it is written
            // (jobs.rs `launch_queued`), across a delete and the name made
            // again; `waiting`, whether one waits now
            if let Some(on) = body["on"].as_bool() {
                self.test_hold_launch.set((on, self.test_hold_launch.get().1));
            }
            let (on, waiting) = self.test_hold_launch.get();
            return Ok(json!({ "on": on, "waiting": waiting }));
        }
        if body["op"] == "hold-install" {
            // a pending install (plane.rs `install_pending`) waits while on,
            // its release's reads and writes to come: set before a create,
            // on an object with no life yet; `waiting`, whether one waits now
            if let Some(on) = body["on"].as_bool() {
                self.test_hold_install.set((on, self.test_hold_install.get().1));
            }
            let (on, waiting) = self.test_hold_install.get();
            return Ok(json!({ "on": on, "waiting": waiting }));
        }
        self.name()?;
        let ms = || body["ms"].as_i64().filter(|ms| *ms >= 0).ok_or_else(|| CellError::invalid("ms is a duration"));
        Ok(match body["op"].as_str() {
            Some("repo") => {
                // the repo it names, as one made before repos were named for
                // their owner kept: `<prefix><name>`, this fragment's own
                // and no other's, since its end deletes what it names (a
                // delete's or a wipe's: ended.rs)
                let own = format!("{}{}", self.cfg.codestorage().repo_prefix, self.name()?);
                if body["repo"].as_str() != Some(own.as_str()) {
                    return Err(CellError::invalid(format!("repo is this fragment's name as repos were named before their owner: {own}")));
                }
                self.set_meta(MetaKey::Repo, &own)?;
                // named by no life's key: a release rolled back to leaves it
                // (`MetaKey::RepoOfLife`)
                self.del_meta(MetaKey::RepoOfLife)?;
                json!({ "repo": own })
            }
            Some("alarm") => {
                let alarm_at = self.state.storage().get_alarm().await?;
                let poll_at = self.meta(MetaKey::PollAt)?.and_then(|at| at.parse::<i64>().ok());
                // `soonMs`: no alarm is armed sooner than this after now
                json!({ "alarmAt": alarm_at, "pollAt": poll_at, "now": js::now_ms(), "soonMs": crate::fragment::ALARM_SOON_MS })
            }
            Some("age-outside") => {
                let ms = ms()?;
                if let Some(at) = self.meta(MetaKey::OutsideAt)?.and_then(|at| at.parse::<i64>().ok()) {
                    self.set_meta(MetaKey::OutsideAt, &(at - ms).to_string())?;
                }
                json!({ "aged": ms })
            }
            Some("age-invites") => {
                // every invite waiting runs out `ms` sooner, and the alarm is
                // armed for the soonest, as for one that ran out on its own
                let ms = ms()?;
                let aged = self.rows("UPDATE invites SET expires_at = expires_at - ? RETURNING email", vec![SqlStorageValue::Integer(ms)])?.len();
                self.schedule().await?;
                json!({ "aged": ms, "invites": aged })
            }
            Some(lever @ ("fail-deliveries" | "fail-outbox" | "fail-triggers" | "drop-effects" | "fail-meter-acks" | "fail-after-paid" | "lose-video-answers" | "fail-cards" | "members-while-shot" | "unlink-while-read" | "fail-search-index" | "fail-signin-visibility")) => {
                let key = match lever {
                    "fail-cards" => MetaKey::TestFailCards,
                    "members-while-shot" => MetaKey::TestMembersWhileShot,
                    "unlink-while-read" => MetaKey::TestUnlinkWhileRead,
                    "fail-search-index" => MetaKey::TestFailSearchIndex,
                    "fail-signin-visibility" => MetaKey::TestFailSigninVisibility,
                    "fail-deliveries" => MetaKey::TestFailDeliveries,
                    "fail-outbox" => MetaKey::TestFailOutbox,
                    "fail-triggers" => MetaKey::TestFailTriggers,
                    "fail-meter-acks" => MetaKey::TestFailMeterAcks,
                    "fail-after-paid" => MetaKey::TestFailAfterPaid,
                    "lose-video-answers" => MetaKey::TestLoseVideoAnswers,
                    _ => MetaKey::TestDropEffects,
                };
                let times = body["times"].as_u64().ok_or_else(|| CellError::invalid(format!("{lever} names how many times")))?;
                self.set_meta(key, &times.to_string())?;
                json!({ "ok": true })
            }
            Some("connectors") => {
                // its doors' connector policy in place of the deployment's
                // (runs_on.rs `door_allowed`); null gives the deployment's back
                match &body["policy"] {
                    Value::Null => self.del_meta(MetaKey::TestConnectors)?,
                    p => {
                        let raw = p.to_string();
                        fragment_core::connectors::Policy::parse(&raw).map_err(|e| CellError::invalid(format!("policy: {e}")))?;
                        self.set_meta(MetaKey::TestConnectors, &raw)?;
                    }
                }
                json!({ "ok": true })
            }
            Some("cards") => {
                // the card and its schedule (card.rs), and the shots the lever still fails
                let left: u64 = self.meta(MetaKey::TestFailCards)?.and_then(|n| n.parse().ok()).unwrap_or(0);
                json!({ "cards": self.cards()?, "failCardsLeft": left })
            }
            Some("forget-live") => {
                self.live_forget();
                json!({ "ok": true })
            }
            // a run's receipts as the release before decision 62 left them:
            // kept, not marked charged, the run's charge under an attempt's
            // reference (ai.rs `reused`)
            Some("receipt-before") => {
                let run = body["run"].as_i64().ok_or_else(|| CellError::invalid("name the run"))?;
                let keys: Vec<Value> = self.rows("SELECT key FROM paid WHERE run = ?", vec![SqlStorageValue::Integer(run)])?;
                for key in keys.iter().filter_map(|k| k["key"].as_str()) {
                    let (prefix, index) = key.rsplit_once("/step/").ok_or_else(|| CellError::host("a receipt's key names its step"))?;
                    let before = format!("step:{prefix}/attempt/1/step/{index}");
                    self.exec("UPDATE charges SET ref = ? WHERE ref = ?", vec![before.as_str().into(), format!("step:{key}").into()])?;
                }
                self.exec("UPDATE paid SET settled = 0 WHERE run = ?", vec![SqlStorageValue::Integer(run)])?;
                json!({ "receipts": keys.len() })
            }
            Some("forget-repo") => {
                // a fragment whose facts lost its repository, as a storage
                // fault might leave it: its files' reads fail as the
                // platform's own (`fragment::missing`), which the app's
                // `Files` must not hand its code word for word
                self.del_meta(MetaKey::Repo)?;
                json!({ "ok": true })
            }
            Some("host-failed") => {
                // the platform's own failure with a diagnostic of `bytes`,
                // past what the edge reads of a refusal (error.rs
                // `public_answer`): it says a sentence all the same
                let bytes = body["bytes"].as_u64().unwrap_or(0).min(1 << 20) as usize;
                let diagnostic = format!("D1_ERROR: a test hook's failure {}", "at worker.js:1:2345 ".repeat(bytes / 20 + 1));
                return Err(CellError::host(diagnostic));
            }
            Some("forget-steps") => {
                // the kept answers of every run in flight go
                self.exec("DELETE FROM steps WHERE run IN (SELECT id FROM runs WHERE status IN ('queued', 'running'))", vec![])?;
                json!({ "ok": true })
            }
            Some("hold-advances") => {
                // while on, an advance after a run's first step waits
                // (jobs.rs `held_advance`), at most 20 s
                if body["on"] == true {
                    self.del_meta(MetaKey::TestAdvanceHeld)?;
                    self.set_meta(MetaKey::TestHoldAdvances, "1")?;
                } else {
                    self.del_meta(MetaKey::TestHoldAdvances)?;
                }
                json!({ "ok": true })
            }
            Some("advance-held") => json!({ "run": self.meta(MetaKey::TestAdvanceHeld)?.and_then(|r| r.parse::<i64>().ok()) }),
            Some("hold-live") => {
                // while on, a live socket's upgrade waits after who it is
                // was asked (live.rs `held_live`), at most 20 s
                if body["on"] == true {
                    self.del_meta(MetaKey::TestLiveHeld)?;
                    self.set_meta(MetaKey::TestHoldLive, "1")?;
                } else {
                    self.del_meta(MetaKey::TestHoldLive)?;
                }
                json!({ "ok": true })
            }
            Some("live-held") => json!({ "held": self.meta(MetaKey::TestLiveHeld)?.is_some() }),
            Some("refuse-turns") => {
                // while on, this agent fragment refuses its places' word
                // on its turns, as one that does not answer (runs_on.rs `turns_in`)
                if body["on"] == true {
                    self.set_meta(MetaKey::TestRefuseTurns, "1")?;
                } else {
                    self.del_meta(MetaKey::TestRefuseTurns)?;
                }
                json!({ "ok": true })
            }
            Some("unclaimed") => match body["ms"].as_i64() {
                // how long an ask here holds its agent unclaimed (asks.rs
                // `ask_unclaimed_ms`); no number, `ASK_UNCLAIMED_MS`
                Some(ms) if ms > 0 => {
                    self.set_meta(MetaKey::TestUnclaimedMs, &ms.to_string())?;
                    json!({ "unclaimedMs": ms })
                }
                _ => {
                    self.del_meta(MetaKey::TestUnclaimedMs)?;
                    json!({ "unclaimedMs": fragment_proto::limits::ASK_UNCLAIMED_MS })
                }
            },
            // the places whose turns this agent fragment holds now (runs_on.rs `turn_rows`)
            Some("turns") => json!({ "places": self.turn_places_held()? }),
            Some("hold-woke") => {
                // while on, a wake with something due waits before it reads
                // the ledger (jobs.rs `held_woke`), at most 20 s
                if body["on"] == true {
                    self.del_meta(MetaKey::TestWokeHeld)?;
                    self.set_meta(MetaKey::TestHoldWoke, "1")?;
                } else {
                    self.del_meta(MetaKey::TestHoldWoke)?;
                }
                json!({ "ok": true })
            }
            Some("woke-held") => json!({ "held": self.meta(MetaKey::TestWokeHeld)?.is_some() }),
            Some("age-live") => {
                let ms = body["ms"].as_i64().filter(|ms| *ms > 0).ok_or_else(|| CellError::invalid("ms: a positive number"))?;
                json!({ "aged": self.live_age(ms)? })
            }
            Some("drop-live") => {
                let code = body["code"].as_u64().and_then(|c| u16::try_from(c).ok()).ok_or_else(|| CellError::invalid("drop-live names a close code"))?;
                for ws in self.state.get_websockets_with_tag("live") {
                    let _ = ws.close(Some(code), Some("dropped by a test hook"));
                }
                json!({ "ok": true })
            }
            Some("ledger") => match body["ms"].as_i64() {
                Some(ms) if ms > 0 => {
                    self.set_meta(MetaKey::TestLedgerMs, &ms.to_string())?;
                    json!({ "ledgerMs": ms })
                }
                _ => {
                    self.del_meta(MetaKey::TestLedgerMs)?;
                    json!({ "ledgerMs": LEDGER_KEPT_MS })
                }
            },
            Some("age") => {
                let ms = ms()?;
                self.trim_writes_before(js::now_ms() + ms - crate::files::WRITES_KEPT_MS)?;
                json!({ "aged": ms })
            }
            Some("future-rows") => {
                // a trigger and a run as a later release may write them, a
                // kind and a via this one does not know: trigger 0 becomes
                // one, and a finished run is one
                let triggers = self.rows("UPDATE code_triggers SET kind = 'future' WHERE idx = 0 RETURNING idx", vec![])?.len();
                let now = SqlStorageValue::Integer(js::now_ms());
                let run = self.rows(
                    "INSERT INTO runs (op, via, principal, role, depth, input, status, attempt, created_at, finished_at)
                     VALUES ('tick', 'future', ?, 'editor', 0, '{}', 'succeeded', 1, ?, ?) RETURNING id",
                    vec![self.own_key()?.into(), now.clone(), now],
                )?;
                json!({ "triggers": triggers, "run": run.first().and_then(|r| r["id"].as_i64()) })
            }
            Some("facet-calls") => {
                // each start of the app facet may make this many capability
                // calls, refused past it in the runtime's words, as
                // Cloudflare spends a facet's subrequests for its life
                // (`facet_calls_lever`); no number, no limit
                match body["calls"].as_u64() {
                    Some(n) => self.set_meta(MetaKey::TestFacetCalls, &n.to_string())?,
                    None => self.del_meta(MetaKey::TestFacetCalls)?,
                }
                json!({ "calls": body["calls"] })
            }
            Some("forget-grants") => {
                // an agent fragment as before the grants' move: it holds
                // none, so its computer's row is taken whole at its next ask
                // (fragment_core::grants::answered)
                self.del_meta(MetaKey::Grants)?;
                json!({ "forgot": true })
            }
            Some("set-grants") => {
                // write a stored Grants value directly (e.g. to simulate retained
                // multi-account grants after a deployment lowers `accounts_max` to 1)
                let grants = fragment_core::grants::Grants::read(&body["grants"].to_string()).map_err(|e| CellError::invalid(format!("grants: {e}")))?;
                self.set_meta(MetaKey::Grants, &grants.stored())?;
                json!({ "set": true })
            }
            Some("posted-kept") => {
                // a channel people may post to keeps fewer records, trimmed
                // at its next append (channels.rs `posted_kept`); no number,
                // `limits::POSTED_KEPT`
                match body["n"].as_i64() {
                    Some(n) if (1..=limits::POSTED_KEPT).contains(&n) => self.set_meta(MetaKey::TestPostedKept, &n.to_string())?,
                    Some(_) => return Err(CellError::invalid(format!("n is 1 to {}", limits::POSTED_KEPT))),
                    None => self.del_meta(MetaKey::TestPostedKept)?,
                }
                json!({ "kept": self.posted_kept()? })
            }
            Some("posted-bytes") => {
                // a channel people may post to keeps fewer bytes, trimmed at
                // its next append (channels.rs `make_room`); no number,
                // `limits::POSTED_BYTES_MAX`
                match body["n"].as_i64() {
                    Some(n) if (1..=limits::POSTED_BYTES_MAX).contains(&n) => self.set_meta(MetaKey::TestPostedBytes, &n.to_string())?,
                    Some(_) => return Err(CellError::invalid(format!("n is 1 to {}", limits::POSTED_BYTES_MAX))),
                    None => self.del_meta(MetaKey::TestPostedBytes)?,
                }
                json!({ "bytes": self.posted_bytes_max()? })
            }
            Some("blessed-stale") => {
                // as if the platform had deployed a newer release of its
                // blessed template since: its next request installs that
                // release again (plane.rs `blessed_current`)
                let installed = self.meta(MetaKey::Blessed)?;
                if let Some(installed) = &installed {
                    let t = installed.split_once('@').map_or(installed.as_str(), |(t, _)| t);
                    self.set_meta(MetaKey::Blessed, &format!("{t}@older"))?;
                }
                json!({ "stale": installed.is_some() })
            }
            Some("woke-reset") => {
                // as if its object had just started again: the next request
                // a person or an agent makes has its woke trigger's chance
                // (jobs.rs `woke_chance`)
                json!({ "had": self.woke.replace(false) })
            }
            Some("legacy-member-kind") => {
                // a member row from before `members.kind` (2026-09-24): its
                // kind NULL, as such rows were left
                let principal = body["principal"].as_str().ok_or_else(|| CellError::invalid("legacy-member-kind names a member's principal"))?;
                let n = self.rows("UPDATE members SET kind = NULL WHERE principal = ? RETURNING principal", vec![principal.into()])?.len();
                json!({ "members": n })
            }
            Some("legacy-reach") => {
                // a key set before FIN-352 (2026-11-01), while it was shared
                // beyond its owner and their agents, as such fragments were
                // left (reach.rs): sealed and stored as `PUT secrets` did
                // then, past the rule as an older release wrote it
                let name = body["name"].as_str().unwrap_or("LEGACY_KEY");
                if !fragment_proto::valid_secret_name(name) {
                    return Err(CellError::invalid("legacy-reach names a secret"));
                }
                let sealed = crate::keys::seal(&self.env, &self.scope(), body["value"].as_str().unwrap_or("legacy").as_bytes()).await?;
                self.exec(
                    "INSERT INTO secrets (name, sealed, set_by, set_at) VALUES (?, ?, 'legacy', ?) ON CONFLICT (name) DO UPDATE SET sealed = excluded.sealed",
                    vec![name.into(), sealed.into(), SqlStorageValue::Integer(js::now_ms())],
                )?;
                for host in body["hosts"].as_array().into_iter().flatten().filter_map(Value::as_str) {
                    self.exec("INSERT OR IGNORE INTO secret_hosts (name, host) VALUES (?, ?)", vec![name.into(), host.into()])?;
                }
                // its owner's row never told (that release sent no `reach`)
                self.del_meta(MetaKey::ReachTold)?;
                json!({ "reach": self.reaches()? })
            }
            Some("legacy-visibility") => {
                // an agent fragment opened by its link or public before
                // FIN-544 (2026-11-18), as such fragments were left (alone.rs)
                let v = body["visibility"].as_str().and_then(fragment_proto::Visibility::parse).ok_or_else(|| CellError::invalid("legacy-visibility names a visibility"))?;
                self.set_meta(MetaKey::Visibility, v.as_str())?;
                self.sharing_changed()?;
                json!({ "visibility": v })
            }
            Some("legacy-schedule") => {
                // a schedule kept from before askers (Fragment step 15,
                // 2026-11-25): its asker NULL, as such rows were left
                let id = body["schedule"].as_i64().ok_or_else(|| CellError::invalid("legacy-schedule names a schedule's id"))?;
                let n = self.rows("UPDATE record_schedules SET asker = NULL WHERE id = ? RETURNING id", vec![SqlStorageValue::Integer(id)])?.len();
                json!({ "schedules": n })
            }
            Some("legacy-wake") => {
                // an agent's wake subscriptions here from before wakes went
                // to agents (Fragment step 21, 2026-12-09): each naming the
                // computer it wakes, as such rows were left (runs_on.rs)
                let principal = body["principal"].as_str().ok_or_else(|| CellError::invalid("legacy-wake names an agent's principal"))?;
                let computer = body["computer"].as_str().filter(|c| c.starts_with(crate::runs_on::COMPUTER_WAKE_PREFIX)).ok_or_else(|| CellError::invalid("legacy-wake names a computer"))?;
                let n = self.rows("UPDATE subs SET url = ? WHERE principal = ? AND url LIKE 'agent:%' RETURNING id", vec![computer.into(), principal.into()])?.len();
                json!({ "subs": n })
            }
            Some("records") => {
                // posts filled in as a member made them (channels.rs `fill_records`)
                let channel = body["channel"].as_str().ok_or_else(|| CellError::invalid("records names a channel"))?;
                let principal = body["principal"].as_str().ok_or_else(|| CellError::invalid("records names its poster's principal"))?;
                let posts = body["records"].as_array().ok_or_else(|| CellError::invalid("records is a list of {id, body}"))?;
                json!({ "seq": self.fill_records(channel, principal, posts).await? })
            }
            Some("members") => {
                let fill = body["fill"].as_u64().ok_or_else(|| CellError::invalid("fill is a count"))?;
                json!({ "members": self.fill_members(fill)? })
            }
            Some("member") => {
                let who = body["who"].as_str().ok_or_else(|| CellError::invalid("member names who (an npub, a key, or an email)"))?;
                let role = body["role"].as_str().and_then(Role::parse).ok_or_else(|| CellError::invalid("member names a role"))?;
                json!(self.lever_member(who, role).await?)
            }
            Some("code-builds") => json!({ "builds": self.app.builds() }),
            Some("meter-now") => {
                // every counted minute closed, a storage sample taken, and
                // the batch sent now (a waiting one again: the ledger
                // answers a resend as before)
                if body["sample"] != false {
                    self.sample_storage(true)?;
                }
                if body["resend"] == true {
                    self.exec("UPDATE meter_batches SET sent_at = NULL", vec![])?;
                }
                self.flush_meters(true).await?;
                self.meter_state()?
            }
            Some("meter") => {
                // this life's open count read in, so a first ask after a
                // reactivation shows it too
                if let Some(life) = self.meta(MetaKey::CreatedAt)? {
                    self.open_count(&life).await?;
                }
                self.meter_state()?
            }
            Some("forget-standing") => {
                // the isolate's whole gate: every person's answers, not only this owner's
                crate::ledger::forget_gate();
                json!({ "ok": true })
            }
            Some("cron-now") => {
                // every cron schedule and every scheduled record not
                // paused due now, so a test need not wait for its minute
                let due = self.rows("UPDATE schedules SET next_at = ? RETURNING idx", vec![SqlStorageValue::Integer(js::now_ms())])?.len();
                let records = self.records_due_now()?;
                self.schedule().await?;
                json!({ "due": due, "records": records })
            }
            Some(op @ ("poll-now" | "age-blobs")) => {
                // the next alarm is a poll pass (the blob collection's), so a
                // test need not wait a quiet fragment's day for one; `age-blobs`
                // makes every blob a grace period older first, so it need not
                // wait a blob's week either
                let aged = if op == "age-blobs" { self.age_blobs()? } else { 0 };
                let now = js::now_ms();
                self.set_meta(MetaKey::PollAt, &now.to_string())?;
                self.schedule().await?;
                json!({ "pollAt": now, "aged": aged })
            }
            Some("defer-search") => {
                // Simulate a batch claimed just before its sender stopped.
                // Wait out existing claims: their replies can undo the hold.
                let idle = self.search_due_at()?.is_none();
                if idle {
                    self.exec("UPDATE search_outbox SET next_at = ?", vec![SqlStorageValue::Integer(js::now_ms() + crate::search::CLAIM_MS)])?;
                    self.schedule().await?;
                }
                json!({ "deferred": idle })
            }
            Some("hold-rows") => {
                // while on, the alarm sends no list row (`on_alarm`): a row
                // a list shows was sent by a request's own flush or its
                // answer's (`after_answer`); off, the alarm is armed for
                // what waited
                if body["on"] == true {
                    self.set_meta(MetaKey::TestHoldRows, "1")?;
                } else {
                    self.del_meta(MetaKey::TestHoldRows)?;
                    self.schedule().await?;
                }
                json!({ "ok": true })
            }
            _ => return Err(CellError::invalid("op is fail-deliveries, fail-outbox, fail-triggers, drop-effects, fail-meter-acks, fail-after-paid, forget-steps,
 hold-advances, advance-held, hold-woke, woke-held, forget-live, age-live, drop-live, ledger, age, members, code-builds, alarm, age-outside, age-invites, meter-now, meter, forget-standing, receipt-before, cron-now, poll-now, age-blobs, defer-search, hold-rows, or ended")),
        })
    }
}
