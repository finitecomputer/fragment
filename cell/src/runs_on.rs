//! A fragment's side of an agent's host (docs/computers.md; docs/cloudflare-v1.md,
//! decision 15): an agent fragment running on one, and a fragment whose
//! channel wakes its agent.
//!
//! - **An agent fragment** is assigned to its host: one of its owner's
//!   computers, or the platform (finite_agent.rs). Its own key becomes the
//!   agent's identity (registered to the fragment's owner), and it signs
//!   its runtime's requests (NIP-98) only for its host: the computer's
//!   egress, or the platform's, asks, naming itself.
//! - **A wake subscription** (`{channel, wake: true}` from a computer's
//!   guest, which only its egress can ask for, or the platform's agent
//!   joining a place) is a subscription whose URL is `agent:<its agent's
//!   fragment>`: each new record on the channel goes to that fragment
//!   (`AgentWake`), which hands it to its host, the one place the two
//!   differ: it wakes the computer it runs on, whose guest reads the
//!   channel itself, or asks its runtime object to run the turn. Only an agent's own fragment
//!   knows where it runs. A page opening the fragment, or anything its
//!   presence says, wakes none: a page acts on its own, and only its
//!   person's shell pre-wakes their computer (docs/computers.md).
//! - **An agent added as a member** (Paul, 2026-10-03: agents are woken
//!   eagerly, and no template must remember a convention): the platform
//!   tells its agent, and the agent its computer. The membership's write
//!   keeps a row in this fragment's `joined_outbox` in the same turn;
//!   delivering it asks the agent's own fragment (the registry names it),
//!   which, while it runs on a computer, posts `{kind: "joined", fragment}`
//!   on its `tasks` (keyed by this membership, so a retry posts nothing
//!   twice) and wakes that computer (`Wake::Joined`) on its own. A row
//!   that fails for a passing reason is tried again from the alarm; an
//!   agent that runs on no computer is told nothing.

use fragment_core::computer::Wake;
use fragment_core::host::{self, Host};
use fragment_core::grants::Grants;
use fragment_core::mandate::{self, Proof};

use crate::fragment::calls::LendOf;
use fragment_core::{connectors::Action, door, npub};
use fragment_proto::{limits, valid_channel_name, valid_fragment_name, ErrorCode, IdentityKind, Lend, Role};
use serde::Deserialize;
use serde_json::{json, Value};
use worker::*;

use crate::computer::calls::WakeUp;
use crate::error::{CellError, CellResult};
use crate::finite_agent;
use crate::fragment::calls::{AgentIdentity, AgentJoined, AgentWake, DoorActor, DoorCheck, JoinedAnswer, Named, PlaceTurn, Reach, Routine, TurnsIn};
use crate::fragment::{FragmentCell, MetaKey};
use crate::js;
use crate::registry::calls::{self, By};

/// The agent fragment's channel its computer follows for its routines and
/// its new fragments (docs/chat-records.md, `tasks`).
pub(crate) const TASKS: &str = "tasks";
/// An agent fragment's settings its computer's guest reads (its runtime,
/// its model, its home: images/bridge `runtime::named`).
pub(crate) const AGENT_JSON: &str = "agent.json";
/// Notices one flush sends: a member's change makes one, so a flush has
/// few; the rest wait for the next.
const JOINED_FLUSH_MAX: i64 = 16;
/// Tries at one notice before it is dropped, with an event: with the wait
/// doubling to ten minutes, about two and a half hours of a computer that
/// does not answer.
const JOINED_ATTEMPTS_MAX: i64 = 20;

/// A `joined_outbox` row, as `agent_added` wrote it (its `owner` is no
/// longer read: the agent wakes its computer).
#[derive(Deserialize)]
struct Notice {
    principal: String,
    added_at: i64,
    attempts: i64,
}

/// A failure that trying again may change: the registry, or the agent's
/// fragment, did not answer, or a deploy is going out. Asking again is
/// safe: the registry's answer is a read, and the agent's notice is keyed
/// by its membership, so a second ask posts nothing twice.
fn passing(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::HostFailed | ErrorCode::UpstreamFailed | ErrorCode::NodeFull | ErrorCode::RateLimited | ErrorCode::RegistryUnavailable | ErrorCode::Deploying)
}

/// An agent's host taken or left (`assign`, `unassign`), by its owner:
/// `host` is a computer's id or the platform (`fragment_core::host`).
#[derive(Deserialize)]
struct Assign {
    host: String,
    owner: String,
}

#[derive(Deserialize)]
struct Sign {
    /// The host that asks: the agent fragment signs for its own alone.
    host: String,
    method: String,
    url: String,
    payload: Option<String>,
    /// The fragment it goes to, when it goes to one (its `/api/f/…` or
    /// `/f/…`): where an agent asked by no one proven still works.
    fragment: Option<String>,
}

/// The `life` of a turn its place told (`turns_in`): the rows the egress
/// reads. A row a bridge told before place-opened turns is no one's word,
/// and is never read.
pub(crate) const PLACE_OPENED: &str = "";

/// An open turn as its row holds it (`turns`, Fragment step 15).
#[derive(Deserialize)]
struct TurnRow {
    place: String,
    asker: String,
    mandate: Option<String>,
}

/// A turn's row read as `mandate::proof` reads one: its mandate only while
/// that holds (a day from its words), the turn itself while its row does.
fn turn_of(r: &TurnRow, now: i64) -> mandate::Turn<'_> {
    let mandate = r.mandate.as_deref().and_then(|text| Some(mandate::Held { text, until: mandate::until_of(text)?, place: mandate::place_of(text)? })).filter(|m| m.until >= now);
    mandate::Turn { place: &r.place, asker: &r.asker, mandate }
}

/// `url` without its `for`.
fn without_for(url: &url::Url) -> String {
    let mut out = url.clone();
    let kept: Vec<(String, String)> = url.query_pairs().filter(|(k, _)| k != "for").map(|(k, v)| (k.into_owned(), v.into_owned())).collect();
    if kept.is_empty() {
        out.set_query(None);
    } else {
        out.query_pairs_mut().clear().extend_pairs(kept);
    }
    out.to_string()
}

#[derive(Deserialize)]
struct Subscribe {
    agent: String,
    identity: String,
    channel: String,
}

/// What an agent's wake subscription names in place of a URL: its agent's
/// fragment, which each record on its channel goes to (deliveries.rs). No
/// one fetches it.
pub(crate) const WAKE_PREFIX: &str = "agent:";
/// What a wake subscription made before wakes went to agents names: the
/// computer it wakes, by its id. Goes by 2027-01-31, once its agents'
/// computers have made theirs again (docs/technical-debt-ledger.md, "Wake
/// subscriptions that name a computer").
pub(crate) const COMPUTER_WAKE_PREFIX: &str = "computer:";

/// The URL of a wake subscription of agent fragment `agent`'s.
pub(crate) fn wake_url(agent: &str) -> String {
    format!("{WAKE_PREFIX}{agent}")
}

impl FragmentCell {
    /// Its `agent.json` moved (plane.rs `interpret_locked`): the computer it runs
    /// on, if any, has its guest read it again (`computer::view_changed`),
    /// at once rather than at a poll. The platform reads none of it.
    pub(crate) fn agent_json_moved(&self) {
        let Ok(Some(Host::Computer(computer))) = self.host() else { return };
        let env = self.env.clone();
        worker::wasm_bindgen_futures::spawn_local(async move { crate::computer::view_changed(&env, &computer, "agent-json").await });
    }

    /// Whether this agent's owner may `action` its door `door` now: the
    /// deployment's connector policy (fragment_core::connectors), asked at
    /// each ticket, redemption and relayed record's check. A door the
    /// policy no longer allows is refused at once, and still unlinked.
    fn door_allowed(&self, door: &str, action: fragment_core::connectors::Action) -> CellResult<()> {
        if !fragment_core::connectors::id_ok(door) {
            return Err(CellError::invalid("door: a connector's id (1 to 32 lower-case letters, digits and single dashes)"));
        }
        let (owner, agent) = (self.must(MetaKey::Owner)?, self.name()?);
        let policy = self.connector_policy()?;
        policy.authorize(&owner, &agent, door, action).map_err(|why| CellError::new(ErrorCode::Forbidden, format!("door {door} {why}")))
    }

    /// `calls::Picture`: an agent fragment's picture, for `GET
    /// /api/identities/<npub>/picture`: its bytes from the commit live's
    /// install checked them at (`MetaKey::Picture`: `<sha256> <type>
    /// <commit>`), so a later commit never serves bytes no install checked.
    pub(crate) async fn picture(&self) -> CellResult<Response> {
        let none = || CellError::new(ErrorCode::NotFound, "this agent has no picture");
        self.must(MetaKey::CreatedAt).map_err(|_| none())?;
        let stored = self.meta(MetaKey::Picture)?.ok_or_else(none)?;
        let [_, mime, commit] = stored.splitn(3, ' ').collect::<Vec<_>>()[..] else { return Err(CellError::host(format!("its stored picture {stored:?} is not `<sha256> <type> <commit>`"))) };
        let upstream = self.cs()?.stream(&self.must(MetaKey::Repo)?, commit, fragment_core::face::AGENT_PICTURE).await?;
        let headers = Headers::new();
        headers.set("content-type", mime)?;
        headers.set("cache-control", "public, max-age=300")?;
        headers.set("x-content-type-options", "nosniff")?;
        let (_, body) = upstream.into_parts();
        Ok(Response::from_body(body)?.with_headers(headers))
    }

    /// `computer/grants`: what this agent may use of its owner's
    /// (`fragment_core::grants`), asked by the computer it runs on at each
    /// use (`{computer, identity}`): what it holds, or, holding none of its
    /// own, that computer's row from before the move (`taken`), taken once;
    /// then its owner's change, in person (`owner` with `connections`, or
    /// with `provider` and `account`: their computer's routes, which a
    /// signed person alone reaches). Read field by field, as this file's
    /// other bodies are (the cell's Wasm budget).
    pub(crate) async fn grants(&self, body: &[u8]) -> CellResult<Grants> {
        use fragment_core::grants::{answered, Change, Row};
        self.must(MetaKey::CreatedAt).map_err(|_| CellError::new(ErrorCode::NotFound, "no such fragment"))?;
        let body: Value = crate::json_body(body)?;
        let text = |k: &str| body[k].as_str().unwrap_or("");
        self.hosted_on(text("computer"))?;
        if self.meta(MetaKey::AgentIdentity)?.as_deref() != Some(text("identity")) {
            return Err(CellError::new(ErrorCode::Forbidden, "that computer's row is another agent's: this fragment was made again since"));
        }
        let held = match self.meta(MetaKey::Grants)? {
            Some(stored) => Some(Grants::read(&stored).map_err(|e| CellError::host(format!("its stored grants: {e}")))?),
            None => None,
        };
        let taken = match &body["taken"] {
            Value::Null => None,
            v => Some(Row::of(v).ok_or_else(|| CellError::invalid("a row is its connections as stored and its accounts"))?),
        };
        let invalid = || CellError::invalid("grants name at most a catalog's providers, sorted and once, each account a Pipes id");
        let change = match (body.get("connections"), body["provider"].as_str()) {
            (None, None) => None,
            (Some(Value::Null), _) => Some(Change::Connections(None)),
            (Some(Value::Array(list)), _) => Some(Change::Connections(Some(list.iter().map(|p| p.as_str().map(str::to_string)).collect::<Option<Vec<_>>>().ok_or_else(invalid)?))),
            (None, Some(provider)) => {
                let accounts = match body.get("accounts") {
                    None | Some(Value::Null) => None,
                    Some(Value::Array(list)) => Some(list.iter().map(|a| a.as_str().map(str::to_string)).collect::<Option<Vec<_>>>().ok_or_else(invalid)?),
                    Some(_) => return Err(invalid()),
                };
                Some(Change::Account { provider: provider.to_string(), account: body["account"].as_str().map(str::to_string), accounts })
            }
            _ => return Err(invalid()),
        };
        let changed = change.is_some();
        if changed && !self.owned_by(text("owner"))? {
            return Err(CellError::new(ErrorCode::Forbidden, "only the agent's owner, in person, changes what it may use"));
        }
        let grants = answered(held.as_ref(), taken.as_ref(), change).map_err(|e| CellError::invalid(format!("{e}: {}", invalid().message)))?;
        // a row taken is held from then on, the default too: none taken again
        let keep = match &held {
            Some(held) => *held != grants,
            None => taken.is_some() || changed,
        };
        if keep {
            self.set_meta(MetaKey::Grants, &grants.stored())?;
            let by = if changed { "changed by its owner" } else { "taken from its computer's row" };
            self.event("agent.grants", &format!("what it may use of its owner's, {by}"), json!({ "grants": grants, "moved": !changed }));
        }
        // narrowed, at this use, by someone else's open ask (FIN-720)
        Ok(Grants { lend: self.lent_now().await?, ..grants })
    }

    /// Its open turns' rows, as its places told them (`turns_in`), not yet
    /// past `limits::TURN_HELD_MS`.
    fn turn_rows(&self, now: i64) -> CellResult<Vec<TurnRow>> {
        self.typed(
            "SELECT place, asker, mandate FROM turns WHERE life = ? AND at >= ? AND until > ? ORDER BY turn LIMIT ?",
            vec![PLACE_OPENED.into(), SqlStorageValue::Integer(now - limits::TURN_HELD_MS), SqlStorageValue::Integer(now), SqlStorageValue::Integer(limits::TURNS_HELD_MAX)],
        )
    }

    /// The places of the turns it holds now (`turn_rows`), each once: what
    /// the `turns` test lever reads (ops.rs `test_fragment`).
    pub(crate) fn turn_places_held(&self) -> CellResult<Vec<String>> {
        let mut places: Vec<String> = self.turn_rows(js::now_ms())?.into_iter().map(|r| r.place).collect();
        places.sort_unstable();
        places.dedup();
        Ok(places)
    }

    /// The turns a place holds open for this agent (`TurnsIn`): the one
    /// word on them, its place's own (FIN-720), replacing what it said
    /// before; an older version than the one held changes nothing. Its
    /// rows and every other place's past `TURNS_HELD_MAX`, it holds as one
    /// ask no one proves: the agent acts as itself there alone
    /// (`Proof::Itself`), narrower than any, never refused.
    pub(crate) fn turns_in(&self, t: TurnsIn) -> CellResult<()> {
        if self.meta(MetaKey::AgentIdentity)?.as_deref() != Some(t.agent.as_str()) {
            return Err(CellError::new(ErrorCode::NotFound, "no such agent here: this fragment was made again since"));
        }
        if self.cfg.test_hooks && self.meta(MetaKey::TestRefuseTurns)?.is_some() {
            return Err(CellError::new(ErrorCode::HostFailed, "refused by a test hook (`refuse-turns`)"));
        }
        let well_formed = |p: &PlaceTurn| fragment_proto::valid_op_id(&p.turn) && npub::is_identity(&p.asker) && p.mandate.as_ref().is_none_or(|m| m.len() <= limits::MANDATE_MAX_BYTES);
        if !valid_fragment_name(&t.place) || t.version <= 0 || !t.turns.iter().all(well_formed) {
            return Err(CellError::invalid("a place's turns are its name, their version, and each its id, asker and mandate"));
        }
        let held = self.rows("SELECT version FROM turn_places WHERE place = ?", vec![t.place.as_str().into()])?.first().and_then(|r| r["version"].as_i64());
        if held.is_some_and(|v| v >= t.version) {
            return Ok(());
        }
        let now = js::now_ms();
        self.exec(
            "DELETE FROM turns WHERE at < ? OR until <= ? OR life != ?",
            vec![SqlStorageValue::Integer(now - limits::TURN_HELD_MS), SqlStorageValue::Integer(now), PLACE_OPENED.into()],
        )?;
        self.exec("DELETE FROM turns WHERE place = ?", vec![t.place.as_str().into()])?;
        let others = self.count_of("SELECT COUNT(*) AS n FROM turns", vec![])?;
        let mut turns = t.turns;
        if others + turns.len() as u64 > limits::TURNS_HELD_MAX as u64 {
            let until = turns.iter().map(|p| p.until).max().unwrap_or(now);
            turns = vec![PlaceTurn { turn: turns[0].turn.clone(), asker: String::new(), mandate: None, until }];
            self.event("turns.crowded", &format!("{} holds more open asks than it may: it acts as itself in {} until they end", npub::display(&t.agent), t.place), json!({ "place": t.place, "others": others }));
        }
        for p in turns {
            self.exec(
                "INSERT INTO turns (turn, place, asker, mandate, until, life, at) VALUES (?, ?, ?, ?, ?, ?, ?)
                 ON CONFLICT (turn) DO UPDATE SET place = excluded.place, asker = excluded.asker, mandate = excluded.mandate, until = excluded.until, life = excluded.life, at = excluded.at",
                vec![p.turn.as_str().into(), t.place.as_str().into(), p.asker.as_str().into(), p.mandate.map_or(SqlStorageValue::Null, Into::into), SqlStorageValue::Integer(p.until), PLACE_OPENED.into(), SqlStorageValue::Integer(now)],
            )?;
        }
        self.exec(
            "INSERT INTO turn_places (place, version) VALUES (?, ?) ON CONFLICT (place) DO UPDATE SET version = excluded.version",
            vec![t.place.as_str().into(), SqlStorageValue::Integer(t.version)],
        )
    }

    /// The request its computer's egress signs for this agent (FIN-720,
    /// FIN-615): its computer says what a call is for (`for=<its owner>`,
    /// its owner's work; none, its own), and the turns its places opened
    /// say whose it may be (`mandate::signs`, the one rule): someone
    /// else's open turn holds it to them; with none, its owner's work goes
    /// for its owner (their mandate on their own turn), and its own as
    /// itself. Answers its URL and the mandate it carries.
    fn asked(&self, method: &str, at: &str, fragment: Option<&str>) -> CellResult<(String, Option<String>)> {
        let url = url::Url::parse(at).map_err(|e| CellError::invalid(format!("url: {e}")))?;
        // a fragment's site is signed at its own origin (its app's `/api/…`
        // too): its path as the guest asked for it, `/f/<fragment>/…`, is
        // what the rules read
        let site = fragment.filter(|_| !url.host_str().is_some_and(|h| self.cfg.is_platform_host(h)));
        let path = site.map_or_else(|| url.path().to_string(), |f| format!("/f/{f}{}", url.path()));
        let owner = npub::display(&self.must(MetaKey::Owner)?);
        let named: Vec<String> = url.query_pairs().filter(|(k, _)| k == "for").map(|(_, v)| npub::display(&v)).collect();
        if named.iter().any(|n| *n != owner) {
            // as the router refuses it (`permit::may_act_for`)
            return Err(CellError::new(ErrorCode::Forbidden, fragment_core::permit::ForRefusal::NotItsOwner.message()));
        }
        let for_owner = !named.is_empty();
        // what it sent, but the `for` it named, which the rule writes
        let bare = if for_owner { without_for(&url) } else { at.to_string() };
        let presence = mandate::presence(method, &path, &self.name()?);
        if presence && !for_owner {
            return Ok((bare, None));
        }
        let now = js::now_ms();
        let rows = self.turn_rows(now)?;
        let turns: Vec<mandate::Turn> = rows.iter().map(|r| turn_of(r, now)).collect();
        let proof = mandate::proof(&owner, &turns);
        let invites = site.is_none() && fragment.is_none() && (path == "/api/invites" || path.starts_with("/api/invites/"));
        // what only its owner does by its route: sharing (the router's own
        // list, `permit::reserved`), and answering their invites
        let parts: Vec<&str> = path.trim_matches('/').split('/').collect();
        let shares = site.is_none() && matches!(parts.as_slice(), ["api", "f", _, rest @ ..] if fragment_core::permit::reserved(method, rest).is_some());
        let call = mandate::Call { for_owner, presence, fragment, site: site.is_some(), honors_for: mandate::honors_for(method, &path), invites, reserved: invites || shares };
        match mandate::signs(&proof, call) {
            mandate::Signs::Itself => Ok((bare, None)),
            mandate::Signs::ForOwner => {
                let mut out = url::Url::parse(&bare).map_err(|e| CellError::host(format!("url: {e}")))?;
                out.query_pairs_mut().append_pair("for", &owner);
                Ok((out.to_string(), None))
            }
            mandate::Signs::Mandate(m) => Ok((bare, Some(m.text.to_string()))),
            mandate::Signs::Refused(why) => Err(CellError::new(ErrorCode::Forbidden, why)),
        }
    }

    /// What of its owner's its open turns lend it now: `None` while only
    /// its owner's own ask is open (or none is), everything of theirs; one
    /// other person's, the narrowest of what each place their turns are in
    /// lends it now, read there (`LendOf`: a lend is kept on its member row
    /// alone, so a switch turned off holds from the next use); no one
    /// proven's, nothing. A place that does not answer lends nothing.
    async fn lent_now(&self) -> CellResult<Option<Lend>> {
        let now = js::now_ms();
        let rows = self.turn_rows(now)?;
        let turns: Vec<mandate::Turn> = rows.iter().map(|r| turn_of(r, now)).collect();
        let owner = npub::display(&self.must(MetaKey::Owner)?);
        let at = match mandate::proof(&owner, &turns) {
            Proof::Bare | Proof::Owner(_) => return Ok(None),
            Proof::Itself(_) => return Ok(Some(Lend::NONE)),
            Proof::Asker { at, .. } => at,
        };
        let agent = self.must(MetaKey::AgentIdentity)?;
        let asker = turns.iter().map(|t| t.asker).find(|a| npub::display(a) != owner).expect("someone else's ask is open").to_string();
        // the request each place's turn is: its newest mandate's record there,
        // to which what its owner allowed once is lent
        let request = |place: &str| turns.iter().filter_map(|t| t.mandate).filter(|m| m.place == place).filter_map(|m| mandate::record_of(m.text)).max_by_key(|r| r.1).map(|(c, s)| (c.to_string(), s));
        // bounded: the places of its open turns, at most `TURNS_HELD_MAX`
        let calls: Vec<(&str, LendOf)> = at.iter().map(|(name, place)| (*name, LendOf { agent: agent.clone(), place: place.to_string(), asker: asker.clone(), request: request(place) })).collect();
        let asked = calls.iter().map(|(name, call)| crate::fragment::call(&self.env, name, call));
        let lent = futures_util::future::join_all(asked).await.into_iter().fold(Lend::OWNER, |lent, here| {
            let here = here.unwrap_or(Lend::NONE);
            Lend { spend: lent.spend && here.spend, accounts: lent.accounts && here.accounts }
        });
        Ok(Some(lent))
    }

    /// Its agent's identity (its key's), the registry asked to name it the
    /// first time: made an agent, it is its owner's alone from then
    /// (alone.rs), refused before the registry is asked and again in the
    /// write's own turn.
    async fn agent_identity(&self, owner: &str) -> CellResult<String> {
        if let Some(id) = self.meta(MetaKey::AgentIdentity)? {
            return Ok(id);
        }
        self.alone_while_shared()?;
        let npub = self.must(MetaKey::Npub)?;
        let key = npub::parse(&npub).ok_or_else(|| CellError::host("the fragment's npub does not decode"))?;
        // the agent is named for its fragment (a page shows it so: `__people`)
        let register = calls::RegisterAgent { owner: By::Identity(owner.to_string()), key, fragment: Some(self.name()?) };
        let agent = crate::ask_registry(&self.env, &register).await?;
        self.alone_while_shared()?;
        if !self.owned_by(owner)? || self.must(MetaKey::Npub)? != npub {
            return Err(CellError::new(ErrorCode::Conflict, "the app changed while assigning its agent"));
        }
        self.set_meta(MetaKey::AgentIdentity, &agent.id)?;
        Ok(agent.id)
    }

    /// That its agent may go to computer `to` as it runs now: an agent on
    /// its own computer runs there for the rest of its life, so it goes
    /// nowhere else from there (409). One on its person's computer may go
    /// to its own, which runs it from then (an agent made before its
    /// runtime ran alone: the shell moves it, agent-runtimes.js
    /// `moveAlone`); one on the platform is taken off it first (409).
    fn for_life(&self, to: &str) -> CellResult<()> {
        let own = fragment_core::computer::default_computer_of(&self.must(MetaKey::Npub)?);
        match self.meta(MetaKey::Host)?.filter(|now| now != to) {
            Some(now) if now == own => Err(CellError::new(ErrorCode::Conflict, format!("{} runs on {now}, a computer of its own, for the rest of its life", self.name()?))),
            Some(now) if now == host::PLATFORM => Err(CellError::new(ErrorCode::Conflict, format!("{} runs on the platform: take it off there first", self.name()?))),
            _ => Ok(()),
        }
    }

    /// `computer/…`: the internal calls a computer's routes and egress make.
    pub(crate) async fn runs_on(&self, route: &str, body: &[u8]) -> CellResult<Value> {
        self.created()?;
        match route {
            // its own computer's making: its owner's alone, named by its
            // key, which its agent is named by (decision 45)
            "own" => {
                let body: Value = crate::json_body(body)?;
                if self.must(MetaKey::Owner)? != body["owner"].as_str().unwrap_or("") {
                    return Err(CellError::new(ErrorCode::Forbidden, "only the agent fragment's owner makes its computer"));
                }
                let (owner, npub) = (self.must(MetaKey::Owner)?, self.must(MetaKey::Npub)?);
                let own = fragment_core::computer::default_computer_of(&npub);
                // one on the platform is taken off it first (`for_life`); one
                // on its person's computer runs there until its assign here;
                // asked again past the registry's await, where an assign may
                // have landed (Codex, FIN-1223)
                self.for_life(&own)?;
                // its agent named as its assign names it: their computers are
                // read from the registry's agents (computer.rs `theirs`), so
                // an Add cut short before its assign leaves none unlisted
                self.agent_identity(&owner).await?;
                self.for_life(&own)?;
                // named its host from its making, before its assign: its end
                // finds it however its Add ended (ended.rs)
                if self.meta(MetaKey::Host)?.is_none() {
                    self.set_meta(MetaKey::Host, &own)?;
                    self.event("host.own", &format!("its own computer is {own}"), json!({ "host": own }));
                }
                Ok(json!({ "identity": npub }))
            }
            "assign" => {
                let b: Assign = crate::json_body(body)?;
                let host = Host::parse(&b.host).ok_or_else(|| CellError::invalid("a host is a computer's id or the platform"))?;
                if !self.owned_by(&b.owner)? {
                    return Err(CellError::new(ErrorCode::Forbidden, "only the agent fragment's owner chooses where it runs"));
                }
                // on a computer: its owner's own, or its own, never another
                // agent's own (fragment_core::computer::may_run); and its own
                // runs it for the rest of its life, so it goes nowhere else
                // from there (`for_life`)
                if host != Host::Platform {
                    let npub = self.must(MetaKey::Npub)?;
                    if fragment_core::computer::may_run(&b.host, &b.owner, &npub) == fragment_core::computer::Runs::Neither {
                        return Err(CellError::new(ErrorCode::Forbidden, format!("{} runs on its owner's computer or its own, never {}", self.name()?, b.host)));
                    }
                    self.for_life(&b.host)?;
                }
                // the platform keeps what its agent has read (its runtime
                // object's memory): an agent leaves one host before it
                // goes to the other, so that is dropped, never moved
                if let Some(now) = self.meta(MetaKey::Host)?.filter(|now| *now != b.host) {
                    if now == host::PLATFORM || host == Host::Platform {
                        return Err(CellError::new(ErrorCode::Conflict, format!("it runs on {now}: take it off there first")));
                    }
                }
                let identity = self.agent_identity(&b.owner).await?;
                // its own computer's making may have landed while the
                // registry was asked (Codex, FIN-1223)
                if host != Host::Platform {
                    self.for_life(&b.host)?;
                }
                self.set_meta(MetaKey::Host, host.text())?;
                // the agent keeps its own state here (its SOUL.md, memories,
                // skills, routines): it is an editor of its own fragment
                if self.member_role(&identity)?.is_none() {
                    let as_owner = self.as_owner()?;
                    self.set_member(&as_owner, &identity, fragment_proto::SetRole { role: Role::Editor }).await?;
                }
                self.event("host.assigned", &format!("runs on {}", host.text()), json!({ "host": host.text(), "identity": identity }));
                Ok(json!({ "identity": identity }))
            }
            "unassign" => {
                let b: Assign = crate::json_body(body)?;
                if !self.owned_by(&b.owner)? {
                    return Err(CellError::new(ErrorCode::Forbidden, "only the agent fragment's owner moves it"));
                }
                if self.meta(MetaKey::Host)?.as_deref() == Some(b.host.as_str()) {
                    // what the platform kept of it goes first (a failure
                    // leaves it where it was, to be asked again)
                    if b.host == host::PLATFORM {
                        self.platform_forgets().await?;
                    }
                    self.del_meta(MetaKey::Host)?;
                    self.event("host.unassigned", &format!("no longer runs on {}", b.host), json!({ "host": b.host }));
                }
                Ok(json!({ "ok": true }))
            }
            // whether it runs on `host`, for its owner: its agent's identity
            // when it does
            "hosted" => {
                let b: Assign = crate::json_body(body)?;
                if !self.owned_by(&b.owner)? {
                    return Err(CellError::new(ErrorCode::Forbidden, "only the agent fragment's owner asks where it runs"));
                }
                let here = self.meta(MetaKey::Host)?.as_deref() == Some(b.host.as_str());
                Ok(json!({ "identity": if here { self.meta(MetaKey::AgentIdentity)? } else { None } }))
            }
            // whose it is, for its host: its identity, and its owner,
            // whom its calls are charged to
            "identity" => {
                let body: Value = crate::json_body(body)?;
                self.hosted_on(body["host"].as_str().unwrap_or(""))?;
                Ok(json!({ "identity": self.must(MetaKey::AgentIdentity)?, "owner": self.must(MetaKey::Owner)? }))
            }
            "private-chat" => {
                let b: Value = crate::json_body(body)?;
                let agent = b["identity"].as_str().ok_or_else(|| CellError::invalid("missing agent"))?;
                let owner = b["owner"].as_str().ok_or_else(|| CellError::invalid("missing owner"))?;
                let seq = b["seq"].as_i64().filter(|s| *s > 0).ok_or_else(|| CellError::invalid("missing sequence"))?;
                self.require_private_chat(agent, owner)?;
                let post = self.read_channel(finite_agent::CHAT, seq - 1, 1)?;
                if !self.face_now()?.chat_release || !post.first().is_some_and(|r| r.seq == seq && b["at"] == r.at
                    && r.principal == owner && r.author == Some(fragment_proto::Author::Person)) {
                    return Err(CellError::new(ErrorCode::Forbidden, "only the owner's own message in a private chat may search personal history"));
                }
                // Read the checked link from the append, independent of
                // asynchronous delivery to the owner's index.
                let rows = self.rows("SELECT subject FROM search_log WHERE channel = 'chat' AND seq = ? AND subject IS NOT NULL",
                    vec![SqlStorageValue::Integer(seq)])?;
                Ok(json!({"subject": rows.first().map(|r| &r["subject"])}))
            }
            "sign" => {
                let b: Sign = crate::json_body(body)?;
                self.hosted_on(&b.host)?;
                let (url, mandate) = self.asked(&b.method, &b.url, b.fragment.as_deref())?;
                let header = self.own_keys().await?.header_for_payload(&b.method, &url, b.payload.as_deref(), crate::js::now_ms() / 1000);
                Ok(json!({ "header": header, "url": url, "mandate": mandate }))
            }
            // an agent's door (fragment_core::door): its owner's ticket, and
            // the guest's redeeming of a link's (a relayed record's check is
            // `door_check`). Their bodies are read field by field, with no
            // derive: the cell's wasm budget (xtask/src/build.rs)
            "door-ticket" => {
                let body: Value = crate::json_body(body)?;
                let text = |k: &str| body[k].as_str().unwrap_or("");
                if !self.owned_by(text("owner"))? {
                    return Err(CellError::new(ErrorCode::Forbidden, "only the agent's owner opens or closes its door"));
                }
                self.hosted_on(text("computer"))?;
                // an adoption (FIN-463: its owner keeps their SimpleX chat with
                // their old agent) opens the door as a link does
                let act = match text("act") {
                    "link" => door::Act::Link,
                    "unlink" => door::Act::Unlink,
                    "adopt" => door::Act::Adopt,
                    _ => return Err(CellError::invalid("act: link, unlink or adopt")),
                };
                self.door_allowed(text("door"), if act.opens() { Action::Link } else { Action::Unlink })?;
                // a door is reach: none while the agent's link opens it
                // (reach.rs); an unlink always closes
                if act.opens() {
                    self.reach_while_private()?;
                }
                self.door_ticket(text("door"), act, text("computer")).await
            }
            // the operators' move of its computer's SimpleX link into its
            // connector's door (docs/bridge.md, "SimpleX"), its Computer
            // object's alone to ask: a handover's ticket while its computer's
            // link holds its door open, the way back's (it opens again, as a
            // link's does), and its door closed once its connector's door
            // holds the link
            "simplex-move" => {
                let body: Value = crate::json_body(body)?;
                let text = |k: &str| body[k].as_str().unwrap_or("");
                self.hosted_on(text("computer"))?;
                let act = match text("act") {
                    "handover" => door::Act::Handover,
                    "back" => door::Act::Back,
                    "closed" => return Ok(json!({ "closed": self.close_door(door::SIMPLEX, "its SimpleX link moved into its own chat's door")? })),
                    _ => return Err(CellError::invalid("act: handover, back or closed")),
                };
                self.door_allowed(door::SIMPLEX, if act.opens() { Action::Link } else { Action::Unlink })?;
                if act.opens() {
                    self.reach_while_private()?;
                }
                self.door_ticket(door::SIMPLEX, act, text("computer")).await
            }
            "door-key" => {
                let body: Value = crate::json_body(body)?;
                let text = |k: &str| body[k].as_str().unwrap_or("");
                self.hosted_on(text("computer"))?;
                let (door, key) = (text("door"), text("key"));
                self.door_allowed(door, Action::Redeem)?;
                if !npub::is_hex_key(key) {
                    return Err(CellError::invalid("a door's key is 64 hex"));
                }
                // its owner's latest link ticket, once, while it holds
                let pending = self.meta(MetaKey::DoorTicket)?.unwrap_or_default();
                let mut parts = pending.splitn(3, ' ');
                let (was, nonce, exp) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""), parts.next().and_then(|e| e.parse::<i64>().ok()).unwrap_or(0));
                if was != door || nonce.is_empty() || nonce != text("nonce") || exp < js::now_ms() {
                    return Err(CellError::new(ErrorCode::Forbidden, "that ticket is not the link its owner started last, or it is past its time: they start one from Settings"));
                }
                // opened by its link since its ticket was made: no door (reach.rs)
                self.reach_while_private()?;
                self.del_meta(MetaKey::DoorTicket)?;
                self.set_meta(MetaKey::Door, &format!("{door} {key}"))?;
                self.sharing_changed()?;
                self.event("door.opened", "its door opened by its owner", json!({ "door": door, "key": key }));
                Ok(json!({ "door": door, "key": key }))
            }
            "subscribe" => {
                let b: Subscribe = crate::json_body(body)?;
                if !valid_channel_name(&b.channel) {
                    return Err(CellError::invalid("a channel name must match ^[a-z][a-z0-9_-]{0,63}$"));
                }
                if !valid_fragment_name(&b.agent) {
                    return Err(CellError::invalid("a wake subscription names its agent's fragment"));
                }
                // a membership, not a role: `may_read` below decides the role
                if self.member_role(&b.identity)?.is_none() {
                    return Err(CellError::new(ErrorCode::Forbidden, "only a member subscribes to a channel"));
                }
                self.channel_read_role(&b.channel)?;
                if !self.may_read(&b.identity, &b.channel, crate::subscriptions::Hold::Registry).await? {
                    return Err(CellError::new(ErrorCode::Forbidden, format!("that agent's role may not read {}", b.channel)));
                }
                // one made before wakes went to agents, which its listing
                // shows as none, becomes this one in place (its id, and the
                // wakes it still owes, kept), and any other such goes (until
                // 2027-01-31: docs/technical-debt-ledger.md)
                let (who, channel, url) = (b.identity.as_str(), b.channel.as_str(), wake_url(&b.agent));
                self.exec(
                    "UPDATE subs SET url = ? WHERE id = (SELECT MAX(id) FROM subs WHERE principal = ? AND channel = ? AND url LIKE 'computer:%') \
                     AND NOT EXISTS (SELECT 1 FROM subs WHERE principal = ? AND channel = ? AND url = ?)",
                    vec![url.as_str().into(), who.into(), channel.into(), who.into(), channel.into(), url.as_str().into()],
                )?;
                self.exec("DELETE FROM subs WHERE principal = ? AND channel = ? AND url LIKE 'computer:%'", vec![who.into(), channel.into()])?;
                let id = self.add_subscription(who, channel, &url)?;
                Ok(json!({ "id": id, "channel": b.channel, "wake": true }))
            }
            r => Err(CellError::new(ErrorCode::NotFound, format!("no route computer/{r}"))),
        }
    }

    pub(crate) fn created(&self) -> CellResult<()> {
        self.must(MetaKey::CreatedAt).map(drop).map_err(|_| CellError::new(ErrorCode::NotFound, "no such fragment"))
    }

    /// A relayed record's check (`DoorCheck`).
    pub(crate) fn door_check(&self, c: DoorCheck) -> CellResult<()> {
        self.created()?;
        let refused = |why: &str| CellError::new(ErrorCode::Forbidden, format!("a relayed record {why}"));
        if self.meta(MetaKey::AgentIdentity)?.as_deref() != Some(c.identity.as_str()) {
            return Err(refused("is posted by the agent whose door it came through"));
        }
        self.door_allowed(&c.door, Action::Check)?;
        let open = self.meta(MetaKey::Door)?.unwrap_or_default();
        let Some(key) = open.strip_prefix(c.door.as_str()).and_then(|k| k.strip_prefix(' ')) else {
            return Err(refused("came through a door its owner has not opened, or closed"));
        };
        let mut digest = [0u8; 32];
        hex::decode_to_slice(&c.digest, &mut digest).map_err(|_| CellError::invalid("a digest is 64 hex"))?;
        if !fragment_nip98::verify_digest(key, &digest, &c.sig) {
            return Err(refused("is signed by its door's key, and this one is not"));
        }
        Ok(())
    }

    /// A connector of its owner's bound as one of its doors (`DoorActor`).
    pub(crate) fn door_actor(&self, a: DoorActor) -> CellResult<AgentIdentity> {
        self.created()?;
        if !self.owned_by(&a.owner)? {
            return Err(CellError::new(ErrorCode::Forbidden, "only the agent's owner binds a connector as its door"));
        }
        let identity = self.meta(MetaKey::AgentIdentity)?.ok_or_else(|| CellError::new(ErrorCode::Forbidden, "that fragment is no agent that has run on a computer"))?;
        self.door_allowed(&a.door, Action::Link)?;
        self.event("door.hosted", &format!("its {} door is {}, bound by its owner", a.door, a.actor), json!({ "door": a.door, "actor": a.actor }));
        Ok(AgentIdentity { identity })
    }

    /// Its face (fragment/calls.rs `FaceOf`).
    pub(crate) fn face_of(&self) -> CellResult<Named> {
        self.created()?;
        Ok(self.meta(MetaKey::Face)?.and_then(|f| crate::json_text(&f).ok()).unwrap_or_default())
    }

    /// Its life (fragment/calls.rs `LifeOf`): none once ended, or never made.
    /// A read that fails is an error, never none: its askers forget what
    /// the name held on none (the registry's binding, the vault's).
    pub(crate) fn life_of(&self) -> CellResult<Option<String>> {
        if self.meta(MetaKey::CreatedAt)?.is_none() {
            return Ok(None);
        }
        self.life_key().map(Some)
    }

    /// Its life's key, what a grant to it is bound to (FIN-678): the
    /// identity its agent acts as (made from its npub, `assign`), else its
    /// npub. Its `life` (`created_at`) orders its own writes; this names it
    /// to the objects outside it.
    pub(crate) fn life_key(&self) -> CellResult<String> {
        match self.meta(MetaKey::AgentIdentity)? {
            Some(identity) => Ok(identity),
            None => self.must(MetaKey::Npub),
        }
    }

    /// Its reach (fragment/calls.rs `ReachOf`).
    pub(crate) fn reach_of(&self) -> CellResult<Reach> {
        self.created()?;
        // its sharing read once: its reach, its link, and past its owner
        let sharing = self.sharing_counts()?;
        let shared = self.alone()?.is_some() && !sharing.only_you();
        Ok(Reach { kind: self.kind()?, reach: sharing.reach, beyond: sharing.beyond(), shared })
    }

    /// The finite.computer move's routine (`Routine`), as a join's notice
    /// is; nothing when it declares no postable `tasks`.
    pub(crate) async fn move_routine(&self, r: Routine) -> CellResult<()> {
        if self.declared_channel(TASKS)?.is_none_or(|d| d.post.is_none()) {
            return Ok(());
        }
        // in the chat its Yes named, whatever its home; naming none, its
        // computer runs it in its home as it fires
        let routine = match r.chat {
            Some(chat) => json!({ "kind": "routine", "text": r.text, "chat": chat }),
            None => json!({ "kind": "routine", "text": r.text }),
        };
        // its owner's ask: they said yes to the move's offer
        let owner = self.must(MetaKey::Owner)?;
        self.append_own(TASKS, &routine, &r.key, Some(&owner)).await?;
        Ok(())
    }

    /// Its agent was added to a fragment (`AgentJoined`, from that
    /// fragment's outbox): while it runs on a computer, its `tasks` say so
    /// (once by the membership: a retry posts nothing twice), so a guest
    /// that is awake lists its fragments again, and the computer is woken
    /// on its own (a member's change never waits for a start). An agent
    /// that runs on none, or is no longer this fragment's (made again
    /// since), has nothing to tell; nor does its own fragment, which it is
    /// made an editor of as it is assigned (`assign`), before its computer
    /// holds it: its home, never a join.
    pub(crate) async fn agent_joined(&self, j: AgentJoined) -> CellResult<JoinedAnswer> {
        self.created()?;
        if !npub::is_identity(&j.identity) || !valid_fragment_name(&j.fragment) || j.at <= 0 {
            return Err(CellError::invalid("a join names an identity, a fragment and when it joined"));
        }
        let own = j.fragment == self.name()?;
        let host = match !own && self.meta(MetaKey::AgentIdentity)?.as_deref() == Some(j.identity.as_str()) {
            true => self.host()?,
            false => None,
        };
        let computer = match host {
            None => return Ok(JoinedAnswer { told: false, posted: false }),
            Some(Host::Computer(computer)) => computer,
            Some(Host::Platform) => return self.platform_follows(&j).await,
        };
        let posted = match self.declared_channel(TASKS)?.is_none_or(|d| d.post.is_none()) {
            true => false,
            false => {
                let notice = json!({ "kind": "joined", "fragment": j.fragment });
                let (record, _) = self.append_own(TASKS, &notice, &format!("joined:{}:{}", j.fragment, j.at), None).await?;
                assert_eq!(record.channel, TASKS, "the notice is on tasks");
                true
            }
        };
        let env = self.env.clone();
        self.state.wait_until(async move {
            // its join's notice, posted just now on its tasks (no notice:
            // its `joined` record on `tasks` carries its own)
            let asked = WakeUp { why: Wake::Joined, at: Some(js::now_ms()), notice: None };
            if let Err(e) = crate::computer::tell(&env, &computer, &asked).await {
                console_log!("{}", json!({ "fragment": "joined-wake", "computer": computer, "error": e.code }));
            }
        });
        Ok(JoinedAnswer { told: true, posted })
    }

    /// A record for its agent (`AgentWake`, from the outbox of a fragment
    /// it follows, this one's own among them): the computer it runs on is
    /// woken, its guest told which chat has news, and reads the record
    /// itself. Whether one was: none for an agent that runs on none. Not
    /// this fragment's agent (it was made again since), 404.
    pub(crate) async fn agent_wake(&self, w: AgentWake) -> CellResult<bool> {
        self.created()?;
        if self.meta(MetaKey::AgentIdentity)?.as_deref() != Some(w.identity.as_str()) {
            return Err(CellError::new(ErrorCode::NotFound, "that agent is not this fragment's"));
        }
        match self.host()? {
            None => Ok(false),
            Some(Host::Computer(computer)) => {
                let notice = Some(crate::deliveries::posted(&w.identity, &w.fragment, &w.channel, w.seq));
                crate::computer::tell(&self.env, &computer, &WakeUp { why: Wake::Record, at: w.at, notice }).await?;
                Ok(true)
            }
            Some(Host::Platform) => {
                // a call into its runtime object is this fragment's own
                // request, billed to its owner as any is (docs/ledger.md)
                self.count_request().await;
                let name = self.face_of()?.title.unwrap_or_default();
                let asked = finite_agent::Wake { agent: self.name()?, identity: w.identity.clone(), owner: self.must(MetaKey::Owner)?, name, fragment: w.fragment, channel: w.channel, seq: w.seq, at: w.at.unwrap_or(0) };
                let heard = finite_agent::call(&self.env, &w.identity, &asked).await?;
                // what it keeps for the agent, counted with this
                // fragment's own storage (meter.rs `sample_storage`)
                self.set_meta(MetaKey::HostBytes, &heard.bytes.to_string())?;
                Ok(true)
            }
        }
    }

    /// Its agent, on the platform, was added to `j.fragment`: it follows
    /// that place's chat, the one channel it answers in. A place with no
    /// chat, or one its role may not read, has nothing for it.
    async fn platform_follows(&self, j: &AgentJoined) -> CellResult<JoinedAnswer> {
        let asked = json!({ "agent": self.name()?, "identity": j.identity, "channel": finite_agent::CHAT });
        match crate::fragment::ask(&self.env, &j.fragment, "computer/subscribe", &asked).await {
            Ok(_) => Ok(JoinedAnswer { told: true, posted: false }),
            Err(e) if matches!(e.code, ErrorCode::NotFound | ErrorCode::Forbidden | ErrorCode::InvalidRequest) => Ok(JoinedAnswer { told: false, posted: false }),
            Err(e) => Err(e),
        }
    }

    /// What the platform keeps of its agent (its runtime object's turns and
    /// memory, all derived) is deleted: as it leaves the platform, or ends.
    pub(crate) async fn platform_forgets(&self) -> CellResult<()> {
        let identity = self.must(MetaKey::AgentIdentity)?;
        finite_agent::tell(&self.env, &identity, &finite_agent::Forget {}).await?;
        self.del_meta(MetaKey::HostBytes)
    }

    /// An agent became a member here (`set_member`, `join`): it is to hear
    /// so, in the turn of the membership's write (the row is sent by
    /// `flush_joined`).
    pub(crate) fn agent_added(&self, identity: &str, owner: Option<&str>, added_at: i64) -> CellResult<()> {
        let owner = owner.ok_or_else(|| CellError::host(format!("agent {identity} has no owner")))?;
        assert!(npub::is_identity(identity), "a notice names an agent's identity, not {identity:?}");
        assert!(added_at > 0, "a notice names when its agent joined");
        self.exec(
            "INSERT INTO joined_outbox (principal, owner, added_at, attempts, next_at) VALUES (?, ?, ?, 0, ?)
             ON CONFLICT (principal) DO UPDATE SET owner = excluded.owner, added_at = excluded.added_at, attempts = 0, next_at = excluded.next_at",
            vec![identity.into(), owner.into(), SqlStorageValue::Integer(added_at), SqlStorageValue::Integer(js::now_ms())],
        )
    }

    /// A member that left takes its notice with it, and its asks here
    /// close (asks.rs).
    pub(crate) fn agent_removed(&self, identity: &str) -> CellResult<()> {
        self.exec("DELETE FROM joined_outbox WHERE principal = ?", vec![identity.into()])?;
        self.asks_let_go(identity)
    }

    /// When the joined outbox next has a row due (for the alarm): none
    /// while its joins wait (`Stage::joins_wait`), whose end tells them:
    /// the seed that installs it (publish.rs `seed`), else the alarm's pass
    /// after its seed.
    pub(crate) fn joined_due_at(&self) -> CellResult<Option<i64>> {
        if self.stage()?.joins_wait() {
            return Ok(None);
        }
        Ok(self.rows("SELECT MIN(next_at) AS at FROM joined_outbox", vec![])?.first().and_then(|r| r["at"].as_i64()))
    }

    /// Sends the due notices, oldest first: each agent's own fragment (as
    /// the registry names it, one ask a flush) posts `joined` and wakes the
    /// computer it runs on, on its own, so the member's change never waits
    /// for a start. A row goes once the agent answered, or for good when
    /// trying again cannot help (the agent runs nowhere, or is gone); a
    /// passing failure waits, doubling, and after its last try goes with an
    /// event (never silently).
    pub(crate) async fn flush_joined(&self) {
        let Ok(name) = self.name() else { return };
        // a template still to land: told once it is in (`Stage::joins_wait`)
        if self.stage().map_or(true, |s| s.joins_wait()) {
            return;
        }
        let Ok(due) = self.typed::<Notice>(
            "SELECT principal, added_at, attempts FROM joined_outbox WHERE next_at <= ? ORDER BY next_at LIMIT ?",
            vec![SqlStorageValue::Integer(js::now_ms()), SqlStorageValue::Integer(JOINED_FLUSH_MAX)],
        ) else {
            return;
        };
        if due.is_empty() {
            return;
        }
        // each agent's fragment: only it knows where it runs
        let ids: Vec<String> = due.iter().map(|n| n.principal.clone()).collect();
        let profiles = crate::ask_registry(&self.env, &calls::Profiles { ids, emails_of: vec![] }).await.map(|a| a.profiles);
        let mut waiting = false;
        for n in due {
            let told = match &profiles {
                Err(e) => Err(CellError::new(e.code, e.message.clone())),
                Ok(profiles) => match profiles.get(&n.principal).and_then(|p| p.fragment.clone()) {
                    // made from no agent fragment, or that fragment gone: it runs nowhere
                    None => Ok((None, JoinedAnswer { told: false, posted: false })),
                    Some(agent) => {
                        let joined = AgentJoined { identity: n.principal.clone(), fragment: name.clone(), at: n.added_at };
                        crate::fragment::call(&self.env, &agent, &joined).await.map(|a| (Some(agent), a))
                    }
                },
            };
            // only this membership's row: a newer one (left and added again) stays
            let done = |cell: &FragmentCell| {
                let _ = cell.exec("DELETE FROM joined_outbox WHERE principal = ? AND added_at = ?", vec![n.principal.as_str().into(), SqlStorageValue::Integer(n.added_at)]);
            };
            match told {
                Ok((agent, JoinedAnswer { told: true, posted })) => {
                    done(self);
                    let heard = if posted { "its tasks say so" } else { "its fragment has no tasks to say so on" };
                    self.event(
                        "agent.told",
                        &format!("{} is told it joined, and woken ({heard})", npub::display(&n.principal)),
                        json!({ "principal": npub::display(&n.principal), "agent": agent, "posted": posted }),
                    );
                }
                Ok(_) => done(self),
                Err(e) if !passing(e.code) => {
                    done(self);
                    if e.code != ErrorCode::NotFound {
                        self.event("agent.untold", &format!("{} was not told it joined: {}", npub::display(&n.principal), e.message), json!({ "code": e.code }));
                    }
                }
                Err(e) => {
                    let attempts = n.attempts + 1;
                    if attempts >= JOINED_ATTEMPTS_MAX {
                        done(self);
                        self.event("agent.untold", &format!("{} was not told it joined in {attempts} tries: {}", npub::display(&n.principal), e.message), json!({ "code": e.code }));
                        continue;
                    }
                    waiting = true;
                    let next_at = js::now_ms() + fragment_core::backoff::outbox_retry_ms(attempts);
                    let _ = self.exec(
                        "UPDATE joined_outbox SET attempts = ?, next_at = ? WHERE principal = ? AND added_at = ?",
                        vec![SqlStorageValue::Integer(attempts), SqlStorageValue::Integer(next_at), n.principal.as_str().into(), SqlStorageValue::Integer(n.added_at)],
                    );
                }
            }
        }
        if waiting {
            let _ = self.schedule().await;
        }
    }

    /// The fragment's owner as a caller, for what the platform does on the
    /// owner's behalf here (adding the agent as a member).
    pub(crate) fn as_owner(&self) -> CellResult<crate::fragment::Caller> {
        let owner = self.must(MetaKey::Owner)?;
        let identity = fragment_proto::Identity { id: owner, kind: IdentityKind::Person, owner: None, held: None, admin_of: None };
        let signed = crate::routed::Signed::new(identity, None);
        Ok(crate::fragment::Caller { signed: Some(signed), unresolved: None, url: url::Url::parse("https://fragment.internal/").expect("a URL"), site: false })
    }

    /// Its own key, opened from its seal (resealed in place when the seal
    /// moved on).
    /// A ticket for `act` on its `door`, for `computer`, signed as this
    /// agent: a link's, an adoption's and a way back's open the door for
    /// the key redeemed with it; an unlink's closes it at once; a
    /// handover's leaves it open until its connector's door holds the link.
    async fn door_ticket(&self, door: &str, act: door::Act, computer: &str) -> CellResult<Value> {
        let nonce = hex::encode(js::random_bytes::<16>());
        let ticket = door::Ticket { door: door.into(), act, agent: self.name()?, computer: computer.into(), nonce, exp: js::now_ms() + door::TICKET_MS, sig: String::new() };
        assert!(ticket.well_formed(), "a ticket the platform makes is well formed");
        match act {
            door::Act::Link | door::Act::Adopt | door::Act::Back => self.set_meta(MetaKey::DoorTicket, &format!("{} {} {}", ticket.door, ticket.nonce, ticket.exp))?,
            // closed the moment its owner asks: its door signs nothing more
            door::Act::Unlink => {
                self.close_door(&ticket.door, "its door closed by its owner")?;
            }
            door::Act::Handover => {}
        }
        let sig = self.own_keys().await?.sign_digest(&ticket.digest());
        Ok(json!({ "door": ticket.door, "act": act.as_str(), "agent": ticket.agent, "computer": ticket.computer, "nonce": ticket.nonce, "exp": ticket.exp, "sig": sig }))
    }

    /// Its door closed: no ticket pending, no key, so nothing its computer
    /// signs relays its owner again. Whether it was open.
    fn close_door(&self, door: &str, why: &str) -> CellResult<bool> {
        self.del_meta(MetaKey::DoorTicket)?;
        if self.meta(MetaKey::Door)?.is_none() {
            return Ok(false);
        }
        self.del_meta(MetaKey::Door)?;
        self.event("door.closed", why, json!({ "door": door }));
        self.sharing_changed()?;
        Ok(true)
    }

    async fn own_keys(&self) -> CellResult<fragment_nip98::Keys> {
        let sealed = self.must(MetaKey::FragmentSecret)?;
        let opened = crate::keys::open(&self.env, &self.scope(), &sealed).await?;
        if let Some(fresh) = opened.resealed {
            // only over the value opened (the store's read may yield)
            self.exec("UPDATE meta SET value = ? WHERE key = ? AND value = ?", vec![fresh.into(), MetaKey::FragmentSecret.key().into(), sealed.as_str().into()])?;
        }
        let secret = std::str::from_utf8(&opened.plaintext).map_err(|_| CellError::host("the fragment's key is not text"))?;
        fragment_nip98::Keys::from_secret_hex(secret).ok_or_else(|| CellError::host("the fragment's sealed key is not a nostr key"))
    }

    /// This agent fragment's agent runs on `host` (its text), or refuses:
    /// a computer's routes name that computer, and the platform's runtime
    /// the platform.
    fn hosted_on(&self, host: &str) -> CellResult<()> {
        if self.meta(MetaKey::Host)?.as_deref() != Some(host) {
            return Err(CellError::new(ErrorCode::Forbidden, "this agent does not run there"));
        }
        Ok(())
    }

    /// Its host, when it has one.
    fn host(&self) -> CellResult<Option<Host>> {
        self.meta(MetaKey::Host)?.map(|h| Host::parse(&h).ok_or_else(|| CellError::host(format!("an agent's host {h:?} is none")))).transpose()
    }
}
