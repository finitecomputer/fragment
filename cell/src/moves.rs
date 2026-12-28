//! An app's owner, and its move to another (FIN-222; docs/cloudflare-v1.md,
//! decision 70). Its owner is its `owner` meta row (a person's identity,
//! or `org:<id>`), which names its owner's list and the ledger it bills;
//! an org's admins act as that owner (fragment.rs `standing`).
//!
//! A move is one owner change, either way: a person's app into their org,
//! or an org's app to a person (`fragment_core::owner::may_move`). Its
//! owner offers it, in person (`POST /api/owner`); the registry keeps the
//! offer for whoever speaks for the new owner (registry/moves.rs), whose
//! yes moves it here (`ApplyMove`), or moves it at once when its offerer
//! speaks for them too. Its owner takes an offer back (`DELETE
//! /api/owner/move`), the new owner declines it, or its life's end
//! forgets it. Once it moved, the registry hears so (`Moved`, or the yes
//! it made): its life's requests for access wait on its new owner.
//!
//! A move happens in one turn under the plane lock, from the life and
//! owner it was offered from: its outbox cut, so what it used before is
//! billed to whoever owned it then (meter.rs `meter_cut`); its owner row;
//! the person who owned it in as an editor, or the person it goes to as
//! its owner, with whoever offered it in as an editor; the calls its owner
//! lent it gone (`call_grants`); and every list's row sent again, its
//! sharing in its new owner's. Its secrets, members, schedules and code
//! stay: they are the app's. Its agents, chats and skills never move
//! (`org_may_own`): an org's app never installs as one (plane.rs).

use fragment_core::owner::{self, Owner};
use fragment_proto::owner::MoveTo;
use fragment_proto::{ErrorCode, Role};
use serde_json::json;
use worker::*;

use crate::error::{CellError, CellResult};
use crate::fragment::calls::ApplyMove;
use crate::fragment::{json_response, Caller, FragmentCell, MetaKey};
use crate::js;
use crate::ledger::{self, MaySpend};
use crate::registry::moves::{Moved, OfferMove, OwnerOf, WithdrawMove};

impl FragmentCell {
    /// Its owner, asking in person: the person, or an admin of its org.
    /// Moving it is never an agent's, whoever it acts for.
    fn owner_in_person(&self, caller: &Caller) -> CellResult<String> {
        let signed = caller.signed.as_ref().filter(|s| s.in_person());
        let Some(signed) = signed else { return Err(CellError::new(ErrorCode::Forbidden, "a person moves an app, in person: an agent does not")) };
        self.require(caller, false, Role::Owner)?;
        Ok(signed.id.clone())
    }

    /// Whether it is a connector (`DoorTemplate`), its owner's door.
    fn connector(&self) -> CellResult<bool> {
        Ok(self.meta(MetaKey::DoorTemplate)?.is_some())
    }

    /// `GET /api/owner` (its members): who owns it, in words; to its
    /// owner, the move waiting and the org its person could move it into.
    pub(crate) async fn owner_get(&self, caller: &Caller) -> CellResult<Response> {
        let role = self.require(caller, false, Role::Viewer)?;
        // a link's or the public's visitor is told no one's email
        if self.standing(caller, false)?.member.is_none() {
            return Err(CellError::new(ErrorCode::Forbidden, "only its members see who owns it"));
        }
        let mut view = self.owner_view(caller.principal()).await?;
        if role != Role::Owner {
            (view.moving, view.your_org) = (None, None);
        }
        json_response(&view)
    }

    async fn owner_view(&self, asker: Option<&str>) -> CellResult<fragment_proto::owner::AppOwner> {
        let ask = OwnerOf {
            fragment: self.name()?,
            life: self.must(MetaKey::Npub)?,
            owner: self.must(MetaKey::Owner)?,
            asker: asker.map(str::to_string),
            kind: self.private_kind()?,
            connector: self.connector()?,
        };
        let mut view: fragment_proto::owner::AppOwner = crate::ask_registry(&self.env, &ask).await?;
        // its org is offered only if a move there would be taken
        // (`cant_take`), so Move is never offered to be refused
        if let Some(org) = &view.your_org {
            if cant_take(&self.env, &Owner::Org(org.id.clone())).await.is_some() {
                view.your_org = None;
            }
        }
        Ok(view)
    }

    /// `POST /api/owner` (its owner, in person): offers it to `to`, moved
    /// at once when they speak for the new owner too. Answers who owns it
    /// now and the move waiting.
    pub(crate) async fn owner_offer(&self, caller: &Caller, to: MoveTo) -> CellResult<Response> {
        let by = self.owner_in_person(caller)?;
        let (life, from) = (self.must(MetaKey::Npub)?, self.must(MetaKey::Owner)?);
        let offer = OfferMove {
            by: by.clone(),
            fragment: self.name()?,
            life: life.clone(),
            title: self.title()?.unwrap_or_else(|| crate::share::label(&self.name().unwrap_or_default()).to_string()),
            kind: self.private_kind()?,
            connector: self.connector()?,
            from: from.clone(),
            to,
        };
        let offered = crate::ask_registry(&self.env, &offer).await?;
        if offered.now {
            self.apply_move(ApplyMove { life: life.clone(), from: from.clone(), to: offered.to.clone(), mover: by.clone(), accepted_by: by.clone() }).await?;
            // an earlier offer of it, to someone else, is spent, and its
            // requests for access wait on its new owner: asked again a
            // little later, twice at most, when the registry does not answer
            let moved = Moved { fragment: self.name()?, life, from, to: offered.to };
            for attempt in 1..=3u64 {
                match crate::ask_registry(&self.env, &moved).await {
                    Ok(()) => break,
                    Err(e) if attempt == 3 => console_error!("{}", json!({ "event": "owner.moved-not-told", "code": e.code })),
                    Err(_) => Delay::from(std::time::Duration::from_millis(250 * attempt)).await,
                }
            }
        }
        json_response(&self.owner_view(Some(&by)).await?)
    }

    /// `DELETE /api/owner/move` (its owner, in person): its offer taken
    /// back. None waiting is no fault.
    pub(crate) async fn owner_withdraw(&self, caller: &Caller) -> CellResult<Response> {
        let by = self.owner_in_person(caller)?;
        crate::ask_registry(&self.env, &WithdrawMove { fragment: self.name()? }).await?;
        self.event("owner.move-withdrawn", "its move was taken back", json!({ "by": by }));
        json_response(&self.owner_view(Some(&by)).await?)
    }

    /// `ApplyMove`: the move made, from the life and owner it was offered
    /// from, once its new owner's ledger takes it.
    pub(crate) async fn apply_move(&self, m: ApplyMove) -> CellResult<()> {
        let parse = |name: &str| Owner::parse(name).ok_or_else(|| CellError::invalid(format!("{name:?} names no owner")));
        let (from, to) = (parse(&m.from)?, parse(&m.to)?);
        if !fragment_core::npub::is_identity(&m.mover) {
            return Err(CellError::invalid("a move names the person who offered it"));
        }
        // the new owner pays for it from now: one whose ledger takes
        // nothing new (an org with no credit of its own, a person past
        // their overdraft) refuses it, and the offer waits
        if let Err(e) = new_owner_takes(&self.env, &to).await {
            let message = if e.code == ErrorCode::BudgetUsedUp { format!("{} Nothing moved.", e.message) } else { e.message };
            return Err(CellError::new(e.code, message));
        }
        // the open minute's requests, read before the cut counts them
        if let Some(life) = self.meta(MetaKey::CreatedAt)? {
            self.open_count(&life).await?;
        }
        let name = {
            let _held = self.plane.lock().await;
            // Register before committing. A concurrent departure either
            // happened first (the registry refuses), or waits on this
            // lock to read the resulting owner, even if list delivery fails.
            if let Some(org) = to.org() {
                let check = crate::registry::moves::CheckBeforeLeaving {
                    org: org.to_string(),
                    fragment: self.name()?,
                    life: m.life.clone(),
                    accepted_by: m.accepted_by.clone(),
                };
                crate::ask_registry(&self.env, &check).await?;
            }
            let [npub, owner_now, name] = self.metas([MetaKey::Npub, MetaKey::Owner, MetaKey::Name])?;
            if npub.as_deref() != Some(m.life.as_str()) || self.meta(MetaKey::CreatedAt)?.is_none() {
                return Err(CellError::new(ErrorCode::NotFound, "This app was deleted after the move was offered."));
            }
            let name = name.ok_or_else(|| crate::fragment::missing(MetaKey::Name))?;
            // this move made already (its answer lost on the way back, and
            // the yes asked again): done, so the registry finishes it
            if owner_now.as_deref() == Some(m.to.as_str()) {
                return Ok(());
            }
            if owner_now.as_deref() != Some(m.from.as_str()) {
                return Err(CellError::new(ErrorCode::Conflict, "This app changed owner after the move was offered."));
            }
            // its kind may have changed since (a deploy)
            owner::may_move(&from, &to, self.private_kind()?, self.connector()?).map_err(|why| CellError::new(ErrorCode::Conflict, why.message()))?;
            self.move_rows(&from, &to, &m.mover)?;
            name
        };
        self.flush_index().await;
        self.flush_joined().await;
        // the cut's batches go now, each to whoever owned it then
        if let Err(e) = self.schedule().await {
            console_error!("{}", json!({ "event": "owner.meter-not-armed", "code": e.code }));
        }
        console_log!("{}", json!({ "event": "owner.changed", "fragment": name, "from": m.from, "to": m.to }));
        Ok(())
    }

    /// The move's writes, in one turn with no await: the cut, its owner,
    /// the rows of the people it concerns, its call grants, and its lists.
    fn move_rows(&self, from: &Owner, to: &Owner, mover: &str) -> CellResult<()> {
        let now = js::now_ms();
        // every refusal before the first write: a full app refuses an
        // org's move to a person, its owner unchanged
        match (from, to) {
            (Owner::Person(_), Owner::Org(_)) => {}
            (Owner::Org(_), Owner::Person(next)) => {
                let mut adding = 0;
                for p in if mover == next.as_str() { vec![mover] } else { vec![next.as_str(), mover] } {
                    adding += u64::from(self.member_role(p)?.is_none());
                }
                self.room_for(adding)?;
            }
            _ => return Err(CellError::host("a move is a person's to their org, or an org's to a person")),
        }
        self.meter_cut(&from.name())?;
        self.set_meta(MetaKey::Owner, &to.name())?;
        match (from, to) {
            // the person who owned it stays in, an editor, their agents in with them
            (Owner::Person(was), Owner::Org(_)) => {
                self.exec("UPDATE members SET role = ? WHERE principal = ?", vec![Role::Editor.as_str().into(), was.as_str().into()])?;
                self.index_change(was, Some(Role::Editor))?;
                let agents = self.entity_agents(was)?;
                self.agents_join(was, &agents, Role::Editor)?;
            }
            // the person it goes to owns it; whoever offered it stays in, an editor
            (Owner::Org(org), Owner::Person(next)) => {
                self.exec(
                    "INSERT INTO members (principal, role, added_by, added_at, kind) VALUES (?, 'owner', ?, ?, 'person')
                     ON CONFLICT (principal) DO UPDATE SET role = 'owner'",
                    vec![next.as_str().into(), mover.into(), SqlStorageValue::Integer(now)],
                )?;
                if mover != next && self.member_role(mover)?.is_none_or(|r| r < Role::Editor) {
                    self.exec(
                        "INSERT INTO members (principal, role, added_by, added_at, kind) VALUES (?, 'editor', ?, ?, 'person')
                         ON CONFLICT (principal) DO UPDATE SET role = 'editor'",
                        vec![mover.into(), mover.into(), SqlStorageValue::Integer(now)],
                    )?;
                }
                self.index_change(&Owner::Org(org.clone()).name(), None)?;
            }
            _ => unreachable!("refused above"),
        }
        // what its owner lent it to call is theirs, never the next owner's
        self.exec("DELETE FROM call_grants", vec![])?;
        // every list's row again: its owner's, with its sharing, and each member's
        self.reindex()?;
        // every page decided again: who is its owner changed (an org's
        // admins hold no row here, so no one tag names them)
        self.reopen_live("its owner changed");
        let data = json!({ "from": from.name(), "to": to.name(), "by": mover });
        self.event("owner.changed", &format!("it moved from {} to {}", fragment_core::npub::display(&from.name()), fragment_core::npub::display(&to.name())), data);
        Ok(())
    }
}

/// `/api/moves…`: a person's own answers to the moves waiting on them, or
/// on the org whose apps they administer (registry/moves.rs). `GET` them;
/// `POST <fragment>/accept`, their yes, which moves it; `POST
/// <fragment>/decline`, their no. Each takes no body (or `{}`). In person:
/// an agent answers none, for anyone.
pub(crate) async fn route(mut req: Request, env: &Env, url: &url::Url, rest: &[&str]) -> CellResult<Response> {
    use crate::registry::moves::{AnswerMove, MovesFor};
    let bytes = crate::read_body(&mut req, fragment_proto::limits::BODY_MAX_BYTES).await?;
    if req.headers().get(fragment_core::mandate::HEADER)?.is_some() || crate::acting_for(url)?.is_some() {
        return Err(CellError::invalid("a person answers a move, in person: it takes no `for` and no mandate"));
    }
    let by = crate::orgs::signed_by(env, &req, url, &bytes)?;
    let empty = bytes.is_empty() || serde_json::from_slice::<serde_json::Map<String, serde_json::Value>>(&bytes).is_ok_and(|m| m.is_empty());
    match (req.method(), rest) {
        (Method::Get, []) => crate::json_answer(&crate::ask_registry(env, &MovesFor { by }).await?),
        (Method::Post, [_, "accept" | "decline"]) if !empty => Err(CellError::invalid("this takes no body (or {})")),
        (Method::Post, [id, verb @ ("accept" | "decline")]) => {
            crate::json_answer(&crate::ask_registry(env, &AnswerMove { by, id: (*id).to_string(), yes: *verb == "accept" }).await?)
        }
        (m, _) => Err(CellError::new(ErrorCode::NotFound, format!("no route {} {}", m.as_ref(), url.path()))),
    }
}

/// `GET /api/org/apps` (its admins): the apps their org owns, as its list
/// holds them (each `org:<id>`'s row, sent by the app as a person's is:
/// members.rs `flush_index`), its role `owner`. The registry decides who
/// its admins are (`OrgOf`).
pub(crate) async fn org_apps(env: &Env, by: crate::registry::calls::By) -> CellResult<Response> {
    let view = crate::ask_registry(env, &crate::registry::orgs::OrgOf { by: Some(by), org: None }).await?;
    let list = crate::principal::ask(env, &Owner::Org(view.id.clone()).name(), &crate::principal::calls::List { agent: false }).await?;
    crate::json_answer(&fragment_proto::owner::OrgApps { org: fragment_proto::org::OrgRef { id: view.id, name: view.name }, apps: list.fragments })
}

/// Whether `to` takes an app on now: its ledger asked as a create by its
/// owner, and only its yes counts (unlike a spend's gate, `ledger::may`,
/// decision 62, no cached or missing answer lets it through). The one
/// decider for a move (`apply_move`) and for offering one (`cant_take`):
/// a money refusal (402) in plain words, any other (a guest's, a fault)
/// as the ledger said it.
pub(crate) async fn new_owner_takes(env: &Env, to: &Owner) -> CellResult<()> {
    // its hosting from now on, which its new owner pays (fragment_core::ledger::payer)
    let bill = fragment_core::ledger::payer::payer(&fragment_core::ledger::payer::Cause::Making { owner: &to.name() });
    let pays = serde_json::to_string(&MaySpend::of(&bill)).expect("a gate's question serializes");
    let Err(e) = ledger::asked(env, &bill.payer, <MaySpend as ledger::Route>::PATH, pays).await else { return Ok(()) };
    // the ledger's own words are ours, in the log; a person reads why,
    // which waiting will not change
    console_log!("{}", json!({ "event": "owner.move-unpaid", "to": to.name(), "code": e.code, "ledger": e.message }));
    if e.code != ErrorCode::BudgetUsedUp {
        return Err(CellError::new(e.code, e.message));
    }
    let why = match to.org() {
        Some(_) => "An org pays for its apps from credit of its own, which Finite adds, and yours has none right now.",
        None => "They can't pay for this app right now.",
    };
    Err(CellError::new(e.code, why))
}

/// Why `to` takes no app now (`new_owner_takes`' money refusal), asked
/// before a move is offered: an app's Ownership offers no org that would
/// refuse it, and a seat's page offers no Ownership (`GET /api/seat`'s
/// `cantMove`). Most orgs have no credit of their own (an operator adds
/// it; docs/billing.md, An org's own credit). A fault is no answer: the
/// offer stays, and the move asks again.
pub(crate) async fn cant_take(env: &Env, to: &Owner) -> Option<String> {
    match new_owner_takes(env, to).await {
        Err(e) if e.code == ErrorCode::BudgetUsedUp => Some(e.message),
        _ => None,
    }
}
