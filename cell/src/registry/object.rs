//! The Registry's object (registry.rs): the one Durable Object of the
//! fleet's identities, keys, sign-ins, orgs and seats. Moved out of
//! registry.rs and its files as it was (FIN-983), apart from the cell's
//! side (the typed calls and their types), so it can build into a Wasm
//! module of its own (decision 72).

use std::cell::{Cell, RefCell};
use std::collections::BTreeMap;
use fragment_core::{blob, npub, registry};
use fragment_proto::{limits, ErrorCode, Identity, IdentityKind, IdentityView, KeyView, Reason, Role};
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use worker::wasm_bindgen::{JsCast, JsValue};
use crate::error::{CellError, CellResult};
use crate::js;
use calls::{
    Active, AddKey, AgentForgotten, Agents, AgentsOf, ApproveKey, Begin, By, Call, CheckKey, CliBegin, CliCodeOf, EndSession, Exchange, ForgetAgent, ForgetSite, Hold, Logout, Lookup, Mint, Picture, PictureOf, Profile, Profiles,
    ProfilesAnswer, Redeem, RegisterAgent, Resolve, RevokeKey, Session, SetPicture, SubjectOf, TestHook, View, WipeBegin, WipeBilling, WipeLook, WipeStep,
    DownFor, TEST_DOWN_FOR_MAX, TEST_HOLD_MAX_MS,
};
use super::*;
use worker::*;

mod addresses;
mod admin;
mod allowlist;
mod announcements;
mod asks;
mod billing;
mod connection_signin;
mod content;
mod invites;
mod moves;
mod oauth;
mod offers;
mod orgs;
mod places;
mod seat_log;
mod seats;
mod signin;
mod trials;
mod vaults;
mod wipe;

// exported by its own module's build alone (lib.rs, "One Worker, several
// Wasm modules")
#[cfg_attr(feature = "registry", durable_object)]
pub struct RegistryCell {
    state: State,
    /// The state as the runtime handed it (what a restart onto a newer
    /// release ends: `routed::refused`).
    raw: JsValue,
    env: Env,
    /// The isolate's settings (config.rs: built once per isolate).
    cfg: &'static crate::config::Registry,
    /// Dev fleets' test hook: every call but the hooks' is 503. It lasts
    /// for this cell's life (a restart answers again), and only the hook,
    /// which answers only on a fleet with levers (`FRAGMENT_TEST_SECRET`), sets it.
    down: Cell<bool>,
    /// Dev fleets' test hook: the path whose next calls are 503, and how
    /// many more; for this cell's life, as `down` is.
    down_for: RefCell<Option<(String, u32)>>,
    /// Dev fleets' test hook: the path whose next calls this cell answers as
    /// one of another release (`calls::SKEWED`), refusing them as a deploy
    /// going out does, and how many more; for this cell's life, as `down` is.
    skew_for: RefCell<Option<(String, u32)>>,
    /// The calls answered (or refused) since this cell started, the hooks'
    /// aside: what a test counts a request's Registry round trips by.
    calls: Cell<u64>,
    app_admin_reads: Cell<u64>,
    /// The calls refused since this cell started for their release
    /// (`routed::refused`): another's, or the hook's stand-in. Not in `calls`.
    skewed: Cell<u64>,
    /// Dev fleets' test hook: how long the next call waits before it is
    /// answered (0: it does not), set only by the hook.
    hold_ms: Cell<u32>,
    /// Test fleets: how many more wipes fail just after their orgs' content
    /// (`TestHook::FailWipeRows`).
    fail_wipe_rows: Cell<u32>,
    /// CLI codes asked for this minute, by each address and in all
    /// (`POST /cli/begin`: `limits::CLI_BEGINS_PER_MINUTE_MAX`, and the
    /// fleet's `cli_begins_per_ip_minute`). In memory: a restart forgets
    /// them, which costs at most a minute's more. Not a Workers rate
    /// limiting binding for the addresses: the fleet's count must be one
    /// counter here all the same (the binding counts per location, and
    /// lags), and the binding's limit and account-wide namespace are fixed
    /// in its config, which each branch copy, the dev stack and the e2e's
    /// node would need rendered apart.
    cli_begins: RefCell<fragment_core::ratelimit::Rate>,
    /// The connection callbacks under way past their pending row, which a
    /// disconnect fences (connection_signin.rs). In memory: each runs
    /// inside this cell and ends with it, so a restart has none.
    finishing: RefCell<fragment_core::connection_signin::Finishing>,
    /// Of several accounts at a provider, the callback deciding which
    /// import to make at each person's (connection_signin.rs `turn`). In
    /// memory, as `finishing`.
    deciding: RefCell<fragment_core::connection_accounts::Deciding>,
    /// The fragments whose move's yes is under way (object/moves.rs
    /// `answer_move`), its `ApplyMove` awaited: a no, a withdraw or another
    /// offer of one waits for it (409). In memory, as `finishing`.
    answering: RefCell<std::collections::BTreeSet<String>>,
    /// Its schema as it started (schema.rs): ready, or refused, which
    /// refuses every sign-in and key until newer code or a reset.
    schema: crate::schema::Schema,
}

#[cfg(feature = "registry")]
impl DurableObject for RegistryCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let schema = crate::schema::Schema::start(&raw, state.storage().sql(), &fragment_core::migrate::REGISTRY, &state.id().to_string());
        let cfg = crate::config::Registry::from_env(&env);
        assert!(cfg.signins_pending_max >= 1, "a fresh sign-in always fits under the cap");
        let cli_begins = RefCell::new(fragment_core::ratelimit::Rate::new(cfg.cli_begins_per_ip_minute, limits::CLI_BEGINS_PER_MINUTE_MAX));
        RegistryCell {
            state,
            raw,
            env,
            cfg,
            down: Cell::new(false),
            down_for: RefCell::new(None),
            skew_for: RefCell::new(None),
            calls: Cell::new(0),
            app_admin_reads: Cell::new(0),
            skewed: Cell::new(0),
            hold_ms: Cell::new(0),
            fail_wipe_rows: Cell::new(0),
            cli_begins,
            finishing: RefCell::default(),
            deciding: RefCell::default(),
            answering: RefCell::default(),
            schema,
        }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if let Some(refused) = crate::routed::refused(&req, self.release_for(&req.path()))? {
            self.skewed.set(self.skewed.get() + 1);
            return Ok(refused);
        }
        if let Some(probed) = crate::routed::probed(&req, &self.schema)? {
            return Ok(probed);
        }
        seat_log::none_left_open();
        match self.route(req).await {
            Ok(resp) => Ok(resp),
            Err(e) => e.response(),
        }
    }

    /// Sign-in's sweep of expired rows (signin.rs), off every request, the
    /// seat holders' plans pushed (orgs.rs), and every person's Vault asked
    /// to bind its grants from before lives (vaults.rs). A failed run of any
    /// is logged and arms its next itself; failing that too, the alarm
    /// fails and the node retries it.
    async fn alarm(&self) -> Result<Response> {
        seat_log::none_left_open();
        if self.schema.refused_alarm(&self.state, None).await? {
            return Response::ok("");
        }
        if let Err(e) = self.sweep_alarm().await {
            console_error!("the registry's sweep failed ({:?})", e.code);
            self.sweep_later().await.map_err(|e| Error::RustError(e.message))?;
        }
        if let Err(e) = self.reconcile_alarm().await {
            console_error!("the registry's reconcile with Stripe failed ({:?})", e.code);
        }
        if let Err(e) = self.arm_reconcile().await {
            console_error!("the registry's next reconcile was not armed ({:?})", e.code);
        }
        if let Err(e) = self.quantity_alarm().await {
            console_error!("the registry's pushes of seat counts to Stripe failed ({:?})", e.code);
        }
        if let Err(e) = self.cancel_alarm().await {
            console_error!("the registry's cancels of subscriptions failed ({:?})", e.code);
        }
        if let Err(e) = self.sync_alarm().await {
            console_error!("the registry's plan pushes failed ({:?})", e.code);
            self.sync_later().await.map_err(|e| Error::RustError(e.message))?;
        }
        if let Err(e) = self.comps_alarm().await {
            console_error!("the registry's comps' ends failed ({:?})", e.code);
            self.sync_later().await.map_err(|e| Error::RustError(e.message))?;
        }
        if let Err(e) = self.vaults_alarm().await {
            console_error!("the registry's binding of Vault grants from before lives failed ({:?})", e.code);
        }
        Response::ok("")
    }
}

/// `identities` (the row for an id).
#[derive(Deserialize)]
struct IdentityRow {
    kind: IdentityKind,
    owner: Option<String>,
    held: Option<Role>,
}

#[derive(Deserialize)]
struct CreatedRow {
    created_at: i64,
}

/// A key's row, with its holder's identity in the same statement
/// (`/resolve`). The holder's columns are `None` when the key names an
/// identity that is not there.
#[derive(Deserialize)]
struct KeyHolderRow {
    identity: String,
    revoked_at: Option<i64>,
    kind: Option<IdentityKind>,
    owner: Option<String>,
    held: Option<Role>,
}

/// The identity a joined row names (a key's holder, a session's): its
/// `identities` columns missing, the rows contradict each other, a host
/// fault.
fn joined_identity(id: String, kind: Option<IdentityKind>, owner: Option<String>, held: Option<Role>, named_by: &str) -> CellResult<Identity> {
    match kind {
        Some(kind) => Ok(Identity { id, kind, owner, held, admin_of: None }),
        None => Err(CellError::host(format!("{named_by} names a missing identity {id}"))),
    }
}

/// `keys` (the row for a key): who holds it, and whether it was revoked.
#[derive(Deserialize)]
struct KeyRow {
    identity: String,
    revoked_at: Option<i64>,
}

impl KeyRow {
    fn active(&self) -> bool {
        self.revoked_at.is_none()
    }
}

/// `keys`, as an identity's view lists them, with a connection's
/// (oauth.rs) whether it writes while it lives.
#[derive(Deserialize)]
struct KeyViewRow {
    key: String,
    added_at: i64,
    added_by: String,
    revoked_at: Option<i64>,
    place: Option<String>,
    label: Option<String>,
    write: Option<i64>,
}

#[derive(Deserialize)]
struct IdRow {
    id: String,
}

#[derive(Deserialize)]
struct HolderRow {
    identity: String,
}

#[derive(Deserialize)]
struct CountRow {
    n: u64,
}

fn unauthenticated(m: impl Into<String>) -> CellError {
    CellError::new(ErrorCode::Unauthenticated, m)
}

fn conflict(m: impl Into<String>) -> CellError {
    CellError::new(ErrorCode::AlreadyExists, m)
}

fn check_key(key: &str) -> CellResult<()> {
    if npub::is_hex_key(key) {
        Ok(())
    } else {
        Err(CellError::invalid("a key is 64 lowercase hex characters"))
    }
}

/// A call's body, decoded once.
fn body<T: DeserializeOwned>(bytes: &[u8]) -> CellResult<T> {
    serde_json::from_slice(bytes).map_err(|e| CellError::invalid(format!("body: {e}")))
}

/// Where a person's picture is served, on the platform's origin.
fn picture_path(identity: &str, p: &Picture) -> String {
    fragment_core::face::picture_path(identity, &p.sha)
}

/// A call's answer: the type its `Call` names, so a route cannot answer
/// what its askers do not decode.
fn reply<C: Call>(answer: CellResult<C::Answer>) -> CellResult<Response> {
    crate::json_answer(&answer?)
}

/// Whether a call to `path` is one a test hook's `(path, times left)`
/// takes (`DownFor`, `SkewFor`), counting it; the hook clears itself at 0.
fn one_more(hook: &RefCell<Option<(String, u32)>>, path: &str) -> bool {
    let mut hook = hook.borrow_mut();
    let Some((named, left)) = hook.as_mut() else { return false };
    if named != path {
        return false;
    }
    assert!(*left > 0, "a hook that takes no more is cleared");
    *left -= 1;
    if *left == 0 {
        *hook = None;
    }
    true
}

impl RegistryCell {
    /// A statement's rows, each read into `T` (a column that does not fit
    /// its field is a host fault).
    fn rows<T: DeserializeOwned>(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<T>> {
        seat_log::refuse(q)?;
        Ok(self.state.storage().sql().exec(q, binds)?.to_array::<T>()?)
    }

    /// The row a key (a primary key, or a unique one) names, if any.
    fn row<T: DeserializeOwned>(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Option<T>> {
        let mut rows = self.rows::<T>(q, binds)?;
        assert!(rows.len() <= 1, "a key names one row: {q}");
        Ok(rows.pop())
    }

    /// A statement, refused when it writes a seat: those go through their
    /// log (`seat_exec`).
    fn exec(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<()> {
        seat_log::refuse(q)?;
        self.state.storage().sql().exec(q, binds)?;
        Ok(())
    }

    /// A `SELECT COUNT(*) AS n`.
    fn count(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<u64> {
        self.row::<CountRow>(q, binds)?.map(|r| r.n).ok_or_else(|| CellError::host(format!("COUNT answered no row: {q}")))
    }

    fn identity(&self, id: &str) -> CellResult<Option<Identity>> {
        let row = self.row::<IdentityRow>("SELECT kind, owner, held FROM identities WHERE id = ?", vec![id.into()])?;
        Ok(row.map(|r| Identity { id: id.to_string(), kind: r.kind, owner: r.owner, held: r.held, admin_of: None }))
    }

    /// An identity a request names: missing, it is 404.
    fn named_identity(&self, id: &str) -> CellResult<Identity> {
        self.identity(id)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("no identity {id}")))
    }

    /// An identity a row names (a key's holder, a session's, an email's):
    /// missing, the rows contradict each other, a host fault.
    fn stored_identity(&self, id: &str, named_by: &str) -> CellResult<Identity> {
        self.identity(id)?.ok_or_else(|| CellError::host(format!("{named_by} names a missing identity {id}")))
    }

    /// A person's email: their latest sign-in's (signin.rs).
    fn email_of(&self, id: &str) -> CellResult<Option<String>> {
        #[derive(Deserialize)]
        struct Row {
            email: String,
        }
        let q = "SELECT email FROM subjects WHERE identity = ? ORDER BY signed_in_at DESC LIMIT 1";
        Ok(self.row::<Row>(q, vec![id.into()])?.map(|r| r.email))
    }

    /// Whoever asks, resolved in this turn (`calls::By`): never a person a
    /// wipe of whom runs, nor an agent of theirs (wipe.rs; their keys and
    /// sessions are gone already, so this refuses an identity the platform
    /// names).
    fn by(&self, by: &By) -> CellResult<Identity> {
        let who = match by {
            By::Key(key) => self.key_holder(key)?,
            By::Session(token) => self.live_session(token, None, false)?.session.identity,
            By::Identity(id) => self.named_identity(id)?,
        };
        self.not_wiping(&who)?;
        Ok(who)
    }

    /// A person's picture, its SHA-256 checked as it was when it was set
    /// (its URLs are built from it).
    fn picture_of(&self, id: &str) -> CellResult<Option<Picture>> {
        let picture = self.row::<Picture>("SELECT sha, mime FROM pictures WHERE identity = ?", vec![id.into()])?;
        if picture.as_ref().is_some_and(|p| !blob::valid_sha(&p.sha)) {
            return Err(CellError::host(format!("pictures.sha of {id} is not a SHA-256")));
        }
        Ok(picture)
    }

    fn set_picture(&self, b: SetPicture) -> CellResult<Picture> {
        let who = self.by(&b.by)?;
        if who.kind != IdentityKind::Person {
            return Err(CellError::invalid("a picture is a person's"));
        }
        if !blob::valid_sha(&b.sha) || !matches!(b.mime.as_str(), "image/png" | "image/jpeg" | "image/webp" | "image/gif") {
            return Err(CellError::invalid("a picture is a PNG, JPEG, WebP, or GIF, named by its SHA-256"));
        }
        self.exec(
            "INSERT INTO pictures (identity, sha, mime, set_at) VALUES (?, ?, ?, ?)
             ON CONFLICT (identity) DO UPDATE SET sha = excluded.sha, mime = excluded.mime, set_at = excluded.set_at",
            vec![who.id.as_str().into(), b.sha.as_str().into(), b.mime.as_str().into(), SqlStorageValue::Integer(js::now_ms())],
        )?;
        Ok(Picture { sha: b.sha, mime: b.mime })
    }

    fn key_row(&self, key: &str) -> CellResult<Option<KeyRow>> {
        self.row::<KeyRow>("SELECT identity, revoked_at FROM keys WHERE key = ?", vec![key.into()])
    }

    /// The identity holding a key, in one statement: the key's row joined
    /// with its holder.
    fn key_holder(&self, key: &str) -> CellResult<Identity> {
        const Q: &str = "SELECT k.identity, k.revoked_at, i.kind, i.owner, i.held FROM keys k LEFT JOIN identities i ON i.id = k.identity WHERE k.key = ?";
        check_key(key)?;
        match self.row::<KeyHolderRow>(Q, vec![key.into()])? {
            None => Err(unauthenticated(format!(
                "the key {} belongs to no one on this fleet (add it to you: `fragment login`)",
                npub::encode(key)
            ))),
            Some(row) if row.revoked_at.is_some() => Err(unauthenticated(format!("the key {} was revoked", npub::encode(key)))),
            Some(row) => joined_identity(row.identity, row.kind, row.owner, row.held, &format!("the key {key}")),
        }
    }

    /// What a page shows of identities as names: a person's picture, and
    /// their email when the caller named them in `emails_of` (it may show
    /// it: calls.rs `Profiles`), or that it is someone's agent (and, made
    /// from an agent fragment, its name and fragment). An id the registry
    /// does not hold (an anonymous visitor's) is left out.
    fn profiles(&self, b: Profiles) -> CellResult<ProfilesAnswer> {
        if b.ids.len() > PROFILES_MAX || b.emails_of.len() > PROFILES_MAX {
            return Err(CellError::invalid(format!("at most {PROFILES_MAX} identities at once")));
        }
        let mut profiles = BTreeMap::new();
        // bounded: at most PROFILES_MAX ids, just checked
        for id in b.ids {
            let Some(who) = self.identity(&id)? else { continue };
            let (picture, email) = match who.kind {
                IdentityKind::Person => (
                    self.picture_of(&id)?.map(|p| picture_path(&id, &p)),
                    if b.emails_of.contains(&id) { self.email_of(&id)? } else { None },
                ),
                IdentityKind::Agent => (None, None),
            };
            let fragment = match who.kind {
                IdentityKind::Agent => self.agent_fragment(&id)?,
                _ => None,
            };
            // an agent's name is its fragment's label (docs/computers.md)
            let name = fragment.as_deref().and_then(fragment_proto::split_fragment_name).map(|(label, _)| label.to_string());
            profiles.insert(id, Profile { kind: who.kind, email, picture, name, fragment, title: None });
        }
        Ok(ProfilesAnswer { profiles })
    }

    /// The agent fragment an agent was made from, if it was.
    fn agent_fragment(&self, id: &str) -> CellResult<Option<String>> {
        #[derive(Deserialize)]
        struct Row {
            fragment: String,
        }
        let row = self.row::<Row>("SELECT fragment FROM agent_fragments WHERE identity = ?", vec![id.into()])?;
        if row.as_ref().is_some_and(|r| !fragment_proto::valid_fragment_name(&r.fragment)) {
            return Err(CellError::host(format!("agent_fragments.fragment of {id} is not a fragment's name")));
        }
        Ok(row.map(|r| r.fragment))
    }

    fn view(&self, who: &Identity, created: Option<bool>) -> CellResult<IdentityView> {
        let mut keys = vec![];
        let key_rows = self.rows::<KeyViewRow>(
            "SELECT k.key, k.added_at, k.added_by, k.revoked_at, k.place, k.label, c.write FROM keys k LEFT JOIN client_keys c ON c.key = k.key WHERE k.identity = ? ORDER BY k.added_at, k.key",
            vec![who.id.as_str().into()],
        )?;
        // bounded: an identity keeps at most KEYS_KEPT_PER_IDENTITY_MAX keys, live and revoked (`key_room`)
        for r in key_rows {
            if !npub::is_hex_key(&r.key) {
                return Err(CellError::host(format!("keys.key {:?} is not 64 hex", r.key)));
            }
            keys.push(KeyView {
                npub: npub::encode(&r.key),
                added_at: r.added_at,
                added_by: r.added_by,
                revoked_at: r.revoked_at,
                place: r.place,
                label: r.label,
                writes: r.write.map(|w| w != 0),
            });
        }
        let agents = self
            .rows::<IdRow>("SELECT id FROM identities WHERE owner = ? AND kind = 'agent' ORDER BY created_at, id", vec![who.id.as_str().into()])?
            .into_iter()
            .map(|r| r.id)
            .collect();
        let row = self
            .row::<CreatedRow>("SELECT created_at FROM identities WHERE id = ?", vec![who.id.as_str().into()])?
            .ok_or_else(|| CellError::host(format!("the identity {} went missing during its view", who.id)))?;
        let (email, picture) = match who.kind {
            IdentityKind::Person => (self.email_of(&who.id)?, self.picture_of(&who.id)?.map(|p| picture_path(&who.id, &p))),
            IdentityKind::Agent => (None, None),
        };
        Ok(IdentityView {
            id: who.id.clone(),
            kind: who.kind,
            owner: who.owner.clone(),
            email,
            picture,
            created_at: row.created_at,
            keys,
            agents,
            subjects: self.subjects_of(&who.id)?,
            created,
            // the router's to say, which reads the deployment (lib.rs `identities`)
            platform_agents: None,
            private_home: None,
            places: vec![],
            messengers: None,
        })
    }

    /// A new identity holding `key`, named by it, in one transaction (a DO
    /// turn without an await between its writes).
    fn make(&self, kind: IdentityKind, owner: Option<&str>, key: &str, by: &str) -> CellResult<Identity> {
        let id = npub::identity_of(key);
        let now = js::now_ms();
        let owner_v = owner.map_or(SqlStorageValue::Null, |o| o.into());
        self.exec(
            "INSERT INTO identities (id, kind, owner, created_at) VALUES (?, ?, ?, ?)",
            vec![id.as_str().into(), kind.as_str().into(), owner_v, SqlStorageValue::Integer(now)],
        )?;
        // an identity added its own first key; an agent's owner added its
        let added_by = if by.is_empty() { id.as_str() } else { by };
        self.exec(
            "INSERT INTO keys (key, identity, added_at, added_by) VALUES (?, ?, ?, ?)",
            vec![key.into(), id.as_str().into(), SqlStorageValue::Integer(now), added_by.into()],
        )?;
        Ok(Identity { id, kind, owner: owner.map(str::to_string), held: None, admin_of: None })
    }

    fn register_agent(&self, b: RegisterAgent) -> CellResult<IdentityView> {
        let owner = self.by(&b.owner)?;
        check_key(&b.key)?;
        if owner.kind != IdentityKind::Person {
            return Err(CellError::new(ErrorCode::Forbidden, "an agent's owner is a person"));
        }
        if b.fragment.as_deref().is_some_and(|f| !fragment_proto::valid_fragment_name(f)) {
            return Err(CellError::invalid("an agent's fragment is named <label>--<suffix>"));
        }
        let (agent, created) = match self.key_row(&b.key)? {
            Some(row) if !row.active() => return Err(conflict("this key was revoked")),
            Some(row) => {
                let holder = self.stored_identity(&row.identity, &format!("the key {}", b.key))?;
                // a replay of the same registration answers the same agent
                if holder.kind != IdentityKind::Agent || !holder.owner.as_deref().is_some_and(|o| fragment_core::permit::owner_is(&owner.id, o)) {
                    return Err(conflict("this key already belongs to someone"));
                }
                (holder, false)
            }
            None => {
                let n = self.count("SELECT COUNT(*) AS n FROM identities WHERE owner = ? AND kind = 'agent'", vec![owner.id.as_str().into()])?;
                if n >= limits::AGENTS_PER_OWNER_MAX {
                    return Err(CellError::invalid(format!("a person owns at most {} agents", limits::AGENTS_PER_OWNER_MAX)));
                }
                (self.make(IdentityKind::Agent, Some(&owner.id), &b.key, &owner.id)?, true)
            }
        };
        // its name, for pages (`profiles`): the fragment its key is
        if let Some(fragment) = &b.fragment {
            self.exec(
                "INSERT INTO agent_fragments (identity, fragment) VALUES (?, ?) ON CONFLICT (identity) DO UPDATE SET fragment = excluded.fragment",
                vec![agent.id.as_str().into(), fragment.as_str().into()],
            )?;
        }
        self.view(&agent, Some(created))
    }

    /// An agent fragment's life ended (calls.rs `ForgetAgent`): its agent is
    /// named by it no more (`profiles`, its picture), so a life made again
    /// under the name never lends its face to this one. Idempotent: a row
    /// gone already, or naming another fragment, is left as it is.
    fn forget_agent(&self, b: ForgetAgent) -> CellResult<AgentForgotten> {
        if !npub::is_identity(&b.identity) || !fragment_proto::valid_fragment_name(&b.fragment) {
            return Err(CellError::invalid("an agent forgotten is named by its identity and its fragment"));
        }
        let gone = self.rows::<HolderRow>(
            "DELETE FROM agent_fragments WHERE identity = ? AND fragment = ? RETURNING identity",
            vec![b.identity.as_str().into(), b.fragment.as_str().into()],
        )?;
        assert!(gone.len() <= 1, "an agent names one fragment");
        assert!(self.agent_fragment(&b.identity)?.as_deref() != Some(b.fragment.as_str()), "a forgotten agent is named by its fragment no more");
        Ok(AgentForgotten { forgot: !gone.is_empty() })
    }

    /// A person's agents whose fragments live (`agent_fragments`), the first
    /// made first: a deleted agent's identity stays, its fragment's row does
    /// not. Bounded by what an owner may hold.
    fn live_agents_of(&self, b: AgentsOf) -> CellResult<Agents> {
        let rows = self.rows::<IdRow>(
            "SELECT i.id FROM identities i JOIN agent_fragments a ON a.identity = i.id WHERE i.owner = ? AND i.kind = 'agent' ORDER BY i.created_at, i.id LIMIT ?",
            vec![b.person.as_str().into(), SqlStorageValue::Integer(limits::AGENTS_PER_OWNER_MAX as i64)],
        )?;
        assert!(rows.len() as u64 <= limits::AGENTS_PER_OWNER_MAX, "a person's agents are bounded");
        Ok(Agents { agents: rows.into_iter().map(|r| r.id).collect() })
    }

    /// Holds an agent below its owner (`held`: the most it acts with), or
    /// lets it go; only its owner does, and never above editor (an agent
    /// never acts as an owner).
    fn hold(&self, b: Hold) -> CellResult<IdentityView> {
        let by = self.by(&b.by)?;
        let agent = self.named_identity(&b.agent)?;
        if agent.kind != IdentityKind::Agent || !agent.owner.as_deref().is_some_and(|o| fragment_core::permit::owner_is(&by.id, o)) {
            return Err(CellError::new(ErrorCode::Forbidden, "only an agent's owner holds it"));
        }
        if b.held.is_some_and(|r| r == Role::Public || r > fragment_core::permit::AGENT_ROLE_MAX) {
            return Err(CellError::invalid("an agent is held at viewer or editor"));
        }
        let held = b.held.map_or(SqlStorageValue::Null, |r| r.as_str().into());
        self.exec("UPDATE identities SET held = ? WHERE id = ?", vec![held, agent.id.as_str().into()])?;
        self.view(&self.named_identity(&agent.id)?, Some(false))
    }

    /// The identity a call names (`None`: the asker's own).
    fn named_or(&self, identity: Option<&str>, by: &Identity) -> CellResult<Identity> {
        identity.map_or_else(|| Ok(by.clone()), |id| self.named_identity(id))
    }

    /// The identity whose keys change (`None`: the asker's own), if `by` manages them.
    fn managed(&self, identity: Option<&str>, by: &Identity) -> CellResult<Identity> {
        let who = self.named_or(identity, by)?;
        if !registry::may_manage_keys(&by.id, &who.id, who.kind, who.owner.as_deref()) {
            return Err(CellError::new(
                ErrorCode::Forbidden,
                match who.kind {
                    IdentityKind::Person => "only this person manages their keys",
                    IdentityKind::Agent => "only the agent's owner manages its keys",
                },
            ));
        }
        Ok(who)
    }

    /// Whether `who` has room for one more key: at most
    /// `KEYS_PER_IDENTITY_MAX` live, revoked ones not counted. With
    /// `KEYS_KEPT_PER_IDENTITY_MAX` kept in all, live and revoked, the key
    /// it lets go of to make room: the oldest revoked, of any kind (Paul,
    /// 2026-12-16: "sure, delete oldest revoked key that's fine"), but never
    /// the key the identity is named by (`make`), which would then name
    /// two. There is always one, as fewer are live than are kept. A revoked
    /// key stays revoked while it is kept; one let go of can come back only
    /// as a new key does, added again by its person, and nothing of it
    /// outlives it (`insert_key`). `insert_key` asks this, and so do the
    /// pages whose add happens out of their person's sight (oauth.rs
    /// `oauth_grant`, places.rs `pair_begin`), so a refusal is said where
    /// they see it.
    pub(super) fn key_room(&self, who: &str) -> CellResult<Option<String>> {
        let live = self.count("SELECT COUNT(*) AS n FROM keys WHERE identity = ? AND revoked_at IS NULL", vec![who.into()])?;
        if live >= limits::KEYS_PER_IDENTITY_MAX {
            return Err(CellError::invalid(format!(
                "This account holds {} keys, the most it may at once. Revoke one it no longer uses (in Settings, or with `fragment keys revoke`), then try again.",
                limits::KEYS_PER_IDENTITY_MAX
            )));
        }
        let kept = self.count("SELECT COUNT(*) AS n FROM keys WHERE identity = ?", vec![who.into()])?;
        if kept < limits::KEYS_KEPT_PER_IDENTITY_MAX {
            return Ok(None);
        }
        let named_by = npub::parse(who).unwrap_or_default();
        let oldest = self.row::<IdRow>(
            "SELECT key AS id FROM keys WHERE identity = ? AND revoked_at IS NOT NULL AND key != ? ORDER BY revoked_at, key LIMIT 1",
            vec![who.into(), named_by.into()],
        )?;
        let oldest = oldest.ok_or_else(|| CellError::host("an identity keeping every key it may, with room for a live one, holds a revoked one"))?;
        Ok(Some(oldest.id))
    }

    /// `key` joins `who`, added by `by`: false when it is theirs already.
    fn insert_key(&self, who: &str, key: &str, by: &str) -> CellResult<bool> {
        match self.key_row(key)? {
            Some(row) if row.identity == who && row.active() => return Ok(false),
            Some(row) if row.identity == who => return Err(conflict("a revoked key stays revoked; make a new one")),
            Some(_) => return Err(conflict("this key already belongs to someone")),
            None => {}
        }
        if let Some(gone) = self.key_room(who)? {
            // its sign-in session goes with it (and so every site session
            // made from that), and any pairing ticket naming it, so nothing
            // given while it was theirs adds it back; its connection's token
            // and secret went with its revoke (`retire_key`)
            self.exec("DELETE FROM sessions WHERE device_key = ?", vec![gone.as_str().into()])?;
            self.exec("DELETE FROM place_tickets WHERE identity = ? AND key = ?", vec![who.into(), gone.as_str().into()])?;
            self.exec("DELETE FROM keys WHERE key = ? AND identity = ? AND revoked_at IS NOT NULL", vec![gone.as_str().into(), who.into()])?;
        }
        self.exec(
            "INSERT INTO keys (key, identity, added_at, added_by) VALUES (?, ?, ?, ?)",
            vec![key.into(), who.into(), SqlStorageValue::Integer(js::now_ms()), by.into()],
        )?;
        let kept = self.count("SELECT COUNT(*) AS n FROM keys WHERE identity = ?", vec![who.into()])?;
        assert!(kept <= limits::KEYS_KEPT_PER_IDENTITY_MAX, "an identity keeps at most KEYS_KEPT_PER_IDENTITY_MAX keys");
        Ok(true)
    }

    fn add_key(&self, AddKey(b): AddKey) -> CellResult<IdentityView> {
        let by = self.by(&b.by)?;
        check_key(&b.key)?;
        let who = self.managed(b.identity.as_deref(), &by)?;
        let added = self.insert_key(&who.id, &b.key, &by.id)?;
        self.view(&who, Some(added))
    }

    fn revoke(&self, RevokeKey(b): RevokeKey) -> CellResult<IdentityView> {
        let by = self.by(&b.by)?;
        check_key(&b.key)?;
        let who = self.managed(b.identity.as_deref(), &by)?;
        match self.key_row(&b.key)?.filter(|row| row.identity == who.id) {
            None => return Err(CellError::new(ErrorCode::NotFound, "not one of this identity's keys")),
            Some(row) if !row.active() => return self.view(&who, Some(false)),
            Some(_) => {}
        }
        // an agent always keeps a key; a person who signs in may hold none
        let active = self.count("SELECT COUNT(*) AS n FROM keys WHERE identity = ? AND revoked_at IS NULL", vec![who.id.as_str().into()])?;
        let signs_in = who.kind == IdentityKind::Person && self.signs_in(&who.id)?;
        if active <= 1 && !signs_in {
            return Err(CellError::invalid("an agent keeps at least one key: add the new key before revoking the last"));
        }
        // a connection's tokens and sealed secret go with it (oauth.rs)
        self.retire_key(&b.key, js::now_ms())?;
        self.view(&who, Some(true))
    }

    /// The person a verified email names (an email names at most one:
    /// signin.rs), if anyone.
    pub(crate) fn person_by_email(&self, email: &str) -> CellResult<Option<String>> {
        let rows = self.rows::<HolderRow>("SELECT identity FROM subjects WHERE email = ? LIMIT 1", vec![email.to_ascii_lowercase().into()])?;
        Ok(rows.into_iter().next().map(|r| r.identity))
    }

    /// Who an npub (or 64 hex) names: the identity it is, or else the one
    /// holding it as an active key; or an email: the person it is verified
    /// for.
    fn lookup(&self, b: Lookup) -> CellResult<Identity> {
        let who = b.who;
        let missing = || CellError::new(ErrorCode::NotFound, format!("{who} names no one on this fleet (they sign in, or register with `fragment login`)"));
        let found = if fragment_core::mail::valid_address(&who) {
            let id = self.person_by_email(&who)?.ok_or_else(missing)?;
            self.stored_identity(&id, &format!("the email {who}"))?
        } else {
            let Some(key) = npub::parse(&who) else {
                return Err(CellError::invalid(format!("{who:?} is not an npub, a 64-hex key, or an email")));
            };
            match self.identity(&npub::identity_of(&key))? {
                Some(identity) => identity,
                None => match self.key_row(&key)? {
                    Some(row) if row.active() => self.stored_identity(&row.identity, &format!("the key {key}"))?,
                    Some(_) => return Err(CellError::new(ErrorCode::NotFound, format!("the key {who} was revoked"))),
                    None => return Err(missing()),
                },
            }
        };
        // no one adds a person being wiped (or their agent) to a fragment
        if self.wiping(found.owner.as_deref().unwrap_or(&found.id))? {
            return Err(missing());
        }
        Ok(found)
    }

    fn view_for(&self, b: View) -> CellResult<IdentityView> {
        let by = self.by(&b.by)?;
        let who = self.named_or(b.identity.as_deref(), &by)?;
        if !registry::may_view(&by.id, &who.id, who.owner.as_deref()) {
            return Err(CellError::new(ErrorCode::NotFound, format!("no identity {}", who.id)));
        }
        self.view(&who, None)
    }

    fn check(&self, CheckKey(b): CheckKey) -> CellResult<Active> {
        let by = self.by(&b.by)?;
        check_key(&b.key)?;
        let identity = b.identity.unwrap_or_else(|| by.id.clone());
        if !registry::may_check_key(&by.id, by.owner.as_deref(), &identity) {
            return Err(CellError::new(ErrorCode::Forbidden, "only an identity and its agents ask about its keys"));
        }
        let active = self.key_row(&b.key)?.is_some_and(|row| row.identity == identity && row.active());
        Ok(Active { active })
    }

    /// Whether a call to `path` is one `TestHook::DownFor` fails, counting it.
    fn down_once(&self, path: &str) -> bool {
        one_more(&self.down_for, path)
    }

    /// The release this cell answers a call to `path` as (`routed::refused`):
    /// its own, but while `TestHook::SkewFor` names the path, the hook's
    /// stand-in for another (counting the call), so the call is refused as
    /// one from another release is, by the same check.
    fn release_for(&self, path: &str) -> &str {
        if one_more(&self.skew_for, path) {
            calls::SKEWED
        } else {
            &self.cfg.release.deploy_id
        }
    }

    async fn test_hook(&self, hook: TestHook) -> CellResult<Value> {
        match hook {
            TestHook::Down(down) => {
                self.down.set(down);
                Ok(json!({ "down": down }))
            }
            TestHook::Calls => Ok(json!({ "calls": self.calls.get(), "skewed": self.skewed.get(), "appAdminReads": self.app_admin_reads.get() })),
            TestHook::FailWipeRows(times) => {
                if times > TEST_DOWN_FOR_MAX {
                    return Err(CellError::invalid(format!("fail at most {TEST_DOWN_FOR_MAX} wipes")));
                }
                self.fail_wipe_rows.set(times);
                Ok(json!({ "failWipeRows": times }))
            }
            TestHook::Hold(ms) => {
                if ms > TEST_HOLD_MAX_MS {
                    return Err(CellError::invalid(format!("hold at most {TEST_HOLD_MAX_MS} ms")));
                }
                self.hold_ms.set(ms);
                Ok(json!({ "hold": ms }))
            }
            TestHook::DownFor(DownFor { path, times }) => {
                if times > TEST_DOWN_FOR_MAX || !path.starts_with('/') || path == TestHook::PATH {
                    return Err(CellError::invalid(format!("down for a call's path (not /test's), at most {TEST_DOWN_FOR_MAX} times")));
                }
                *self.down_for.borrow_mut() = (times > 0).then(|| (path.clone(), times));
                Ok(json!({ "downFor": { "path": path, "times": times } }))
            }
            TestHook::SkewFor(calls::SkewFor { path, times }) => {
                if times > TEST_DOWN_FOR_MAX || !path.starts_with('/') || path == TestHook::PATH {
                    return Err(CellError::invalid(format!("skew for a call's path (not /test's), at most {TEST_DOWN_FOR_MAX} times")));
                }
                *self.skew_for.borrow_mut() = (times > 0).then(|| (path.clone(), times));
                Ok(json!({ "skewFor": { "path": path, "times": times } }))
            }
            TestHook::Signins(hook) => Ok(json!(self.signins_hook(hook).await?)),
            TestHook::E2eSignIn(asked) => Ok(json!(self.e2e_sign_in(&asked.email, asked.paid_calls).await?)),
            TestHook::E2ePeople(page) => Ok(json!(self.e2e_people(page.after.as_deref())?)),
            TestHook::E2eIs(identity) => Ok(json!({ "e2e": self.is_e2e(&identity)? })),
            TestHook::Schema => crate::schema::view(self.state.storage().sql(), &fragment_core::migrate::REGISTRY),
            TestHook::CompEnds(email) => {
                let ends = self.rows::<Value>("SELECT until_ms FROM org_members WHERE email = ? AND comped = 1 ORDER BY added_at, id", vec![signin::email_of(&email).unwrap_or_default().into()])?;
                Ok(json!({ "ends": ends.iter().map(|r| r["until_ms"].clone()).collect::<Vec<_>>() }))
            }
            TestHook::VaultBinds(after) => {
                if let Some(after) = after {
                    self.exec("INSERT INTO vault_binds (one, after) VALUES (1, ?) ON CONFLICT (one) DO UPDATE SET after = excluded.after", vec![after.into()])?;
                    self.state.storage().set_alarm(signin::alarm_at(js::now_ms())).await?;
                }
                Ok(json!({ "sweeping": self.count("SELECT COUNT(*) AS n FROM vault_binds", vec![])? == 1 }))
            }
        }
    }

    async fn route(&self, mut req: Request) -> CellResult<Response> {
        let path = req.path();
        let bytes = req.bytes().await?;
        if path == TestHook::PATH {
            if !self.cfg.test_hooks {
                return Err(CellError::new(ErrorCode::NotFound, "no route /test"));
            }
            let hook: TestHook = body(&bytes)?;
            if !matches!(hook, TestHook::Schema) {
                self.schema.ready()?;
            }
            return reply::<TestHook>(self.test_hook(hook).await);
        }
        self.schema.ready()?;
        self.calls.set(self.calls.get() + 1);
        let hold = self.hold_ms.replace(0);
        if hold > 0 {
            // other calls are answered meanwhile: the Registry's turn is open
            Delay::from(std::time::Duration::from_millis(hold.into())).await;
        }
        if self.down.get() {
            return Err(CellError::new(ErrorCode::RegistryUnavailable, "the registry is down (a test hook)"));
        }
        if self.down_once(&path) {
            return Err(CellError::new(ErrorCode::RegistryUnavailable, format!("the registry is down for {path} (a test hook)")));
        }
        if let Some(answer) = self.org_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.billing_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.seats_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.offers_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.invites_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.asks_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.moves_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.trials_route(&path, &bytes) {
            return answer;
        }
        if let Some(answer) = self.announcements_route(&path, &bytes) {
            return answer;
        }
        if let Some(answer) = self.allowlist_route(&path, &bytes) {
            return answer;
        }
        if let Some(answer) = self.places_route(&path, &bytes).await {
            return answer;
        }
        if let Some(answer) = self.content_route(&path, &bytes) {
            return answer;
        }
        if let Some(answer) = self.admin_route(&path, &bytes) {
            return answer;
        }
        if let Some(answer) = self.oauth_route(&path, &bytes).await {
            return answer;
        }
        match path.as_str() {
            calls::AddressOf::PATH => reply::<calls::AddressOf>(self.address_of(body(&bytes)?)),
            calls::ClaimAddress::PATH => reply::<calls::ClaimAddress>(self.claim_address(body(&bytes)?)),
            calls::BeginConnection::PATH => reply::<calls::BeginConnection>(self.begin_connection(body(&bytes)?).await),
            calls::FinishConnection::PATH => reply::<calls::FinishConnection>(self.finish_connection(body(&bytes)?).await),
            calls::FenceConnection::PATH => reply::<calls::FenceConnection>(self.fence_connection(body(&bytes)?)),
            calls::ConnectionFences::PATH => reply::<calls::ConnectionFences>(self.connection_fences(body(&bytes)?)),
            calls::SetConnectionAccountPref::PATH => reply::<calls::SetConnectionAccountPref>(self.set_connection_account_pref(body(&bytes)?)),
            calls::Disconnected::PATH => reply::<calls::Disconnected>(self.disconnected(body(&bytes)?)),
            Resolve::PATH => reply::<Resolve>(self.key_holder(&body::<Resolve>(&bytes)?.key)),
            Lookup::PATH => reply::<Lookup>(self.lookup(body(&bytes)?)),
            RegisterAgent::PATH => reply::<RegisterAgent>(self.register_agent(body(&bytes)?)),
            ForgetAgent::PATH => reply::<ForgetAgent>(self.forget_agent(body(&bytes)?)),
            AgentsOf::PATH => reply::<AgentsOf>(self.live_agents_of(body(&bytes)?)),
            Hold::PATH => reply::<Hold>(self.hold(body(&bytes)?)),
            SubjectOf::PATH => reply::<SubjectOf>(self.subject_of(body(&bytes)?)),
            Profiles::PATH => reply::<Profiles>(self.profiles(body(&bytes)?)),
            AddKey::PATH => reply::<AddKey>(self.add_key(body(&bytes)?)),
            RevokeKey::PATH => reply::<RevokeKey>(self.revoke(body(&bytes)?)),
            View::PATH => reply::<View>(self.view_for(body(&bytes)?)),
            CheckKey::PATH => reply::<CheckKey>(self.check(body(&bytes)?)),
            PictureOf::PATH => reply::<PictureOf>(self.picture_of(&body::<PictureOf>(&bytes)?.identity)),
            SetPicture::PATH => reply::<SetPicture>(self.set_picture(body(&bytes)?)),
            Begin::PATH => reply::<Begin>(self.begin(body(&bytes)?).await),
            Exchange::PATH => reply::<Exchange>(self.exchange(body(&bytes)?).await),
            Session::PATH => reply::<Session>(self.session(body(&bytes)?)),
            EndSession::PATH => reply::<EndSession>(self.end_site_session(body(&bytes)?)),
            ForgetSite::PATH => reply::<ForgetSite>(self.forget_site(body(&bytes)?)),
            Logout::PATH => reply::<Logout>(self.logout(body(&bytes)?)),
            Mint::PATH => reply::<Mint>(self.mint(body(&bytes)?).await),
            Redeem::PATH => reply::<Redeem>(self.redeem(body(&bytes)?)),
            CliBegin::PATH => reply::<CliBegin>(self.cli_begin(body(&bytes)?).await),
            CliCodeOf::PATH => reply::<CliCodeOf>(self.cli_code_of(body(&bytes)?).await),
            ApproveKey::PATH => reply::<ApproveKey>(self.add_by_code(body(&bytes)?).await),
            WipeLook::PATH => reply::<WipeLook>(self.wipe_look(body(&bytes)?)),
            WipeBegin::PATH => reply::<WipeBegin>(self.wipe_begin(body(&bytes)?)),
            WipeStep::PATH => reply::<WipeStep>(self.wipe_step(body(&bytes)?)),
            WipeBilling::PATH => reply::<WipeBilling>(self.wipe_billing(body(&bytes)?).await),
            calls::WipeConnections::PATH => reply::<calls::WipeConnections>(self.wipe_connections(body(&bytes)?)),
            calls::WipeRevokeNoted::PATH => reply::<calls::WipeRevokeNoted>(self.wipe_revoke_noted(body(&bytes)?)),
            p => Err(CellError::new(ErrorCode::NotFound, format!("no route {p}"))),
        }
    }
}
