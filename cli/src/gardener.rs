//! Default Brain Gardening CLI helpers (`fragment gardener ...` and auto-enable
//! on first `fragment grant add <chute> <brain> ingest`).
//!
//! All brain-specific prompts, cadence presets, and config live in the brain
//! template (`templates/brain/app.mjs`). This module wires them to the
//! platform's generic `record_schedules` (`when` pre-fire guard + manual fire)
//! and checks live membership (`GET /api/f/{brain}/members`) for FIN-720 safety.

use anyhow::{anyhow, bail, Context, Result};
use fragment_core::permit::{self, Action, Cap, Facts, Standing, Verdict};
use fragment_proto::{
    AddSchedule, FireSchedule, FragmentKind, FragmentStatus, IdentityKind, Member, MemberList, OpCall, OpResult, Role, ScheduleAdded,
    ScheduleFired, ScheduleList, ScheduleWhen, Visibility,
};
use serde::Deserialize;
use serde_json::{json, Value};

use crate::api::Client;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GardenerHealth {
    pub state: &'static str,
    pub needs_gardener: bool,
    pub reason: Option<String>,
}

/// Evaluates live Gardener health from `gardener_status` and the brain's live
/// member list (`FIN-720`), as `fragment_core::permit::decide` decides it.
pub fn assess_health(status: &Value, members: Option<&[Member]>) -> GardenerHealth {
    let cadence = status["cadence"].as_str().unwrap_or("off");
    if cadence == "off" {
        return GardenerHealth { state: "off", needs_gardener: false, reason: None };
    }
    let Some(_agent) = status["agent"].as_str().filter(|s| !s.is_empty()) else {
        return GardenerHealth { state: "needs_gardener", needs_gardener: true, reason: Some("No Gardener agent is assigned.".into()) };
    };
    if status["scheduleId"].as_i64().is_none() {
        return GardenerHealth {
            state: "incomplete",
            needs_gardener: true,
            reason: Some("Gardener is configured, but its schedule is not installed yet. Re-run `fragment gardener set` to install it.".into()),
        };
    }
    if let Some(members) = members {
        let owner_id = status["agentOwner"].as_str().filter(|s| !s.is_empty());
        let agent_id = status["agentIdentity"].as_str().filter(|s| !s.is_empty());
        let role_of = |id: Option<&str>| id.and_then(|id| members.iter().find(|m| m.principal == id).map(|m| m.role));
        let (owner_role, agent_role) = (role_of(owner_id), role_of(agent_id));
        // as the brain decides the Gardener's request (fragment.rs `as_whom`):
        // for its owner, capped, or as itself where its owner is not in.
        // Acting needs a standing of one's own, so the brain's visibility
        // lends it nothing; its hold is the registry's, not shown here.
        let for_owner = owner_id.is_some() && !permit::acts_as_itself(owner_role, agent_role);
        let standing = match for_owner {
            true => Standing { member: owner_role, signed: true, cap: Some(Cap { agent: agent_role, owner: owner_role }), ..Standing::default() },
            false => Standing { member: agent_role, signed: true, ..Standing::default() },
        };
        let edits = matches!(permit::decide(&Facts { visibility: Visibility::Members, standing, action: Action::Act(Role::Editor) }), Verdict::Allow(_));
        if (owner_id.is_some() || agent_id.is_some()) && !edits {
            let who = match owner_id {
                Some(_) => "The Gardener's owner",
                None => "The designated Gardener agent",
            };
            return GardenerHealth { state: "needs_gardener", needs_gardener: true, reason: Some(format!("{who} no longer has editor access to this brain. Pick a new Gardener.")) };
        }
    }
    GardenerHealth { state: "active", needs_gardener: false, reason: None }
}

#[derive(Deserialize, Clone)]
struct RosterAgent {
    fragment: String,
    identity: String,
}

#[derive(Deserialize)]
struct Roster {
    agents: Vec<RosterAgent>,
}

#[derive(Deserialize)]
struct Computers {
    computers: Vec<Roster>,
}

fn caller_owner_id(c: &Client) -> Option<String> {
    let me: fragment_proto::IdentityView = c.get("/api/identities/me").and_then(|r| c.call_as(r)).ok()?;
    Some(me.owner.unwrap_or(me.id))
}

fn own_agents(c: &Client) -> Vec<RosterAgent> {
    if c.agent().is_some() {
        if let Ok(r) = c.get("/api/computer").and_then(|r| c.call_as::<Roster>(r)) {
            if !r.agents.is_empty() {
                return r.agents;
            }
        }
    } else if let Ok(r) = c.get("/api/computers").and_then(|r| c.call_as::<Computers>(r)) {
        let list: Vec<RosterAgent> = r.computers.into_iter().flat_map(|comp| comp.agents).collect();
        if !list.is_empty() {
            return list;
        }
    }
    // Fallback: owned agent fragments from the fragment list (e.g. when no computer is provisioned yet).
    if let Ok(list) = c.get("/api/fragments").and_then(|r| c.call_as::<fragment_proto::FragmentList>(r)) {
        return list
            .fragments
            .into_iter()
            .filter(|f| f.kind == FragmentKind::Agent && f.role == Role::Owner && !f.archived)
            .map(|f| RosterAgent { fragment: f.name, identity: String::new() })
            .collect();
    }
    Vec::new()
}

fn resolve_agent(c: &Client, requested: Option<&str>) -> Result<(String, Option<String>, Option<String>)> {
    let agents = own_agents(c);
    let chosen = match requested {
        Some(raw) => {
            if let Some(found) = agents.iter().find(|a| a.fragment == raw || fragment_proto::split_fragment_name(&a.fragment).is_some_and(|(l, _)| l == raw)) {
                found.clone()
            } else {
                let full = c.fragment(raw)?;
                if let Some(found) = agents.iter().find(|a| a.fragment == full) {
                    found.clone()
                } else {
                    RosterAgent { fragment: full, identity: String::new() }
                }
            }
        }
        None => agents.into_iter().next().ok_or_else(|| anyhow!("no agent found for your account; pass --agent <agent-fragment>"))?,
    };
    let st: FragmentStatus = c
        .call_as(c.get(&format!("/api/f/{}/status", chosen.fragment))?)
        .with_context(|| format!("checking agent fragment {}", chosen.fragment))?;
    if st.kind != FragmentKind::Agent {
        bail!("{} is a {}, not an agent fragment", chosen.fragment, st.kind.as_str());
    }
    if st.role < Role::Editor {
        bail!("you need editor access on agent {} to manage its Gardener schedule", chosen.fragment);
    }
    let owner_id = if st.owner.is_empty() { caller_owner_id(c) } else { Some(st.owner) };
    let identity = if !chosen.identity.is_empty() {
        Some(chosen.identity)
    } else {
        load_members(c, &chosen.fragment).and_then(|ms| ms.into_iter().find(|m| m.kind == Some(IdentityKind::Agent)).map(|m| m.principal))
    };
    Ok((chosen.fragment, identity, owner_id))
}

fn validate_digest_chat(
    c: &Client,
    chat_arg: &str,
    agent: Option<&str>,
    agent_identity: Option<&str>,
    agent_owner: Option<&str>,
) -> Result<String> {
    let full_chat = c.fragment(chat_arg)?;
    let st: FragmentStatus = c
        .call_as(c.get(&format!("/api/f/{full_chat}/status"))?)
        .with_context(|| format!("checking digest chat {full_chat}"))?;
    if st.kind != FragmentKind::Chat {
        bail!("{full_chat} is a {}, not a chat fragment", st.kind.as_str());
    }
    let members = load_members(c, &full_chat).ok_or_else(|| {
        let who = agent.unwrap_or("the designated Gardener");
        anyhow!("could not verify whether {who} can post digests to {full_chat} (cannot read chat members)")
    })?;
    let owner_role = agent_owner.and_then(|id| members.iter().find(|m| m.principal == id).map(|m| m.role));
    let agent_role = agent_identity.and_then(|id| members.iter().find(|m| m.principal == id).map(|m| m.role));
    if agent_owner.is_some() || agent_identity.is_some() {
        let effective = if agent_owner.is_some() { owner_role.or(agent_role) } else { agent_role };
        if effective.is_none_or(|r| r < Role::Editor) {
            let who = agent.unwrap_or("the designated Gardener");
            bail!("{who} cannot post digests to {full_chat} (not a member with editor access)");
        }
    } else if st.role < Role::Editor {
        let who = agent.unwrap_or("the designated Gardener");
        bail!("{who} cannot post digests to {full_chat} (editor access required)");
    }
    Ok(full_chat)
}

fn call_op(c: &Client, fragment: &str, op: &str, input: Value) -> Result<Value> {
    let id = format!("cli-g-{:016x}", rand::random::<u64>());
    let call = OpCall { id, input };
    let v: OpResult = c.post_json_by_id(&format!("/api/f/{fragment}/ops/{op}"), &call).and_then(|r| c.call_as(r))?;
    Ok(v.result)
}

// What a brain's Gardener answer may have the CLI do. Any app may say it is a
// brain, so its answers are its own code's: the CLI installs only a schedule
// guarded by this brain's own `gardener_check`, on the agent the person
// chose; and it removes or fires only a schedule it reads on that agent with
// that guard, never one the answer merely names (a schedule id on another
// fragment, or on an agent made again since).
fn guards_gardener_of(when: Option<&ScheduleWhen>, brain: &str) -> bool {
    when.is_some_and(|w| w.fragment.as_deref() == Some(brain) && w.op == "gardener_check")
}

fn gardener_schedule_on(c: &Client, agent: &str, id: i64, brain: &str) -> Result<bool> {
    let list: ScheduleList = c.call_as(c.get(&format!("/api/f/{agent}/schedules"))?)?;
    Ok(list.schedules.iter().any(|s| s.id == id && guards_gardener_of(s.when.as_ref(), brain)))
}

fn install_schedule(c: &Client, agent: &str, brain: &str, schedule_val: &Value) -> Result<ScheduleAdded> {
    let cron = schedule_val["cron"].as_str().ok_or_else(|| anyhow!("gardener schedule missing cron"))?.to_string();
    let channel = schedule_val["channel"].as_str().unwrap_or("tasks").to_string();
    let record = schedule_val["record"].clone();
    let when: Option<ScheduleWhen> = if schedule_val["when"].is_null() {
        None
    } else {
        Some(serde_json::from_value(schedule_val["when"].clone()).context("decoding gardener schedule when guard")?)
    };
    if !guards_gardener_of(when.as_ref(), brain) {
        bail!("{brain} answered with a schedule that is not guarded by its own gardener_check; nothing was installed");
    }
    c.call_as(c.post_json(&format!("/api/f/{agent}/schedules"), &AddSchedule { cron, channel, record, when })?)
}

fn remove_schedule_quiet(c: &Client, agent: &str, id: i64) {
    let _ = c.delete(&format!("/api/f/{agent}/schedules/{id}")).and_then(|r| c.call(r));
}

fn load_members(c: &Client, brain: &str) -> Option<Vec<Member>> {
    c.get(&format!("/api/f/{brain}/members")).and_then(|r| c.call_as::<MemberList>(r)).ok().map(|m| m.members)
}

/// Best-effort auto-enable of the default daily quiet Gardener when a brain
/// gets its first chute granted (`fragment grant add <chute> <brain> ingest`).
/// Never overwrites an existing Gardener config or an explicit "off" setting,
/// rolls back cleanly if schedule installation fails so a future grant can
/// retry, and never fails the grant itself.
pub fn auto_enable_if_brain(c: &Client, target: &str) -> Option<Value> {
    let status = call_op(c, target, "gardener_status", json!({ "brain": target })).ok()?;
    if status["explicitlyDisabled"] == true || status["cadence"].as_str().unwrap_or("off") != "off" || !status["agent"].is_null() {
        return None;
    }
    let base_rev = status["revision"].as_u64().unwrap_or(0);
    let (agent, agent_identity, agent_owner) = resolve_agent(c, None).ok()?;
    let configured = call_op(
        c,
        target,
        "gardener_configure",
        json!({
            "auto": true,
            "brain": target,
            "agent": agent,
            "agentIdentity": agent_identity,
            "agentOwner": agent_owner,
            "expectedRevision": base_rev,
        }),
    )
    .ok()?;
    if configured["changed"] != true || configured["schedule"].is_null() {
        return None;
    }
    let new_rev = configured["revision"].as_u64()?;
    let added = match install_schedule(c, &agent, target, &configured["schedule"]) {
        Ok(a) => a,
        Err(_) => {
            let _ = call_op(c, target, "gardener_configure", json!({ "brain": target, "resetAuto": true, "expectedRevision": new_rev }));
            return None;
        }
    };
    if call_op(
        c,
        target,
        "gardener_configure",
        json!({ "brain": target, "scheduleId": added.schedule.id, "expectedRevision": new_rev }),
    )
    .is_err()
    {
        remove_schedule_quiet(c, &agent, added.schedule.id);
        let _ = call_op(c, target, "gardener_configure", json!({ "brain": target, "resetAuto": true, "expectedRevision": new_rev }));
        return None;
    }
    Some(json!({
        "brain": target,
        "agent": agent,
        "cadence": configured["cadence"],
        "scheduleId": added.schedule.id,
        "quiet": true,
    }))
}

pub fn status(c: &Client, brain_arg: &str) -> Result<Value> {
    let brain = c.fragment(brain_arg)?;
    let mut st = call_op(c, &brain, "gardener_status", json!({ "brain": brain }))?;
    let members = load_members(c, &brain);
    let health = assess_health(&st, members.as_deref());
    if let Some(obj) = st.as_object_mut() {
        obj.insert("brain".into(), json!(brain));
        obj.insert("state".into(), json!(health.state));
        obj.insert("needsGardener".into(), json!(health.needs_gardener));
        if let Some(reason) = health.reason {
            obj.insert("reason".into(), json!(reason));
        }
    }
    Ok(st)
}

pub fn set(c: &Client, brain_arg: &str, cadence: Option<&str>, agent_arg: Option<&str>, digest_chat: Option<&str>, quiet: bool) -> Result<Value> {
    let brain = c.fragment(brain_arg)?;
    let current = call_op(c, &brain, "gardener_status", json!({ "brain": brain }))?;
    let base_rev = current["revision"].as_u64().unwrap_or(0);
    let effective_cadence = cadence.unwrap_or_else(|| current["cadence"].as_str().unwrap_or("off"));
    if !matches!(effective_cadence, "off" | "hourly" | "daily" | "weekly") {
        bail!("cadence must be off, hourly, daily, or weekly (got {effective_cadence:?})");
    }

    let mut payload = serde_json::Map::new();
    payload.insert("brain".into(), json!(brain));
    payload.insert("expectedRevision".into(), json!(base_rev));
    if let Some(cad) = cadence {
        payload.insert("cadence".into(), json!(cad));
    }

    // Resolve and validate agent before committing configuration.
    let (target_agent, target_identity, target_owner) = if let Some(a) = agent_arg {
        let (full, ident, owner) = resolve_agent(c, Some(a))?;
        payload.insert("agent".into(), json!(full));
        payload.insert("agentIdentity".into(), json!(ident));
        payload.insert("agentOwner".into(), json!(owner));
        (Some(full), ident, owner)
    } else if effective_cadence != "off" && current["agent"].is_null() {
        let (full, ident, owner) = resolve_agent(c, None)?;
        payload.insert("agent".into(), json!(full));
        payload.insert("agentIdentity".into(), json!(ident));
        payload.insert("agentOwner".into(), json!(owner));
        (Some(full), ident, owner)
    } else {
        (
            current["agent"].as_str().map(str::to_string),
            current["agentIdentity"].as_str().map(str::to_string),
            current["agentOwner"].as_str().map(str::to_string),
        )
    };

    if quiet {
        payload.insert("digestChat".into(), Value::Null);
    } else if let Some(chat) = digest_chat {
        let full_chat = validate_digest_chat(c, chat, target_agent.as_deref(), target_identity.as_deref(), target_owner.as_deref())?;
        payload.insert("digestChat".into(), json!(full_chat));
    }

    let mut configured = call_op(c, &brain, "gardener_configure", Value::Object(payload))?;
    let prev_agent = configured["previousAgent"].as_str().map(str::to_string);
    let prev_id = configured["previousScheduleId"].as_i64();
    let new_rev = configured["revision"].as_u64().unwrap_or(0);

    // Install and commit the new guarded schedule BEFORE deleting the previous
    // one so a failed install leaves the previous routine intact and flags
    // incomplete health for retry.
    let mut installed: Option<(String, i64)> = None;
    if effective_cadence != "off" {
        // the person's agent (named, their own, or the one the brain showed), never one its answer names
        let agent = target_agent.ok_or_else(|| anyhow!("no Gardener agent configured"))?;
        let added = install_schedule(c, &agent, &brain, &configured["schedule"])?;
        match call_op(
            c,
            &brain,
            "gardener_configure",
            json!({ "brain": brain, "scheduleId": added.schedule.id, "expectedRevision": new_rev }),
        ) {
            Ok(updated) => {
                configured = updated;
                installed = Some((agent, added.schedule.id));
            }
            Err(e) => {
                remove_schedule_quiet(c, &agent, added.schedule.id);
                return Err(e);
            }
        }
    }

    // Clean up previous schedule on the old agent after the new schedule (or
    // explicit off) is committed. Even if removal fails on a teammate's agent,
    // its guard is bound to the superseded revision and will never fire again.
    if let (Some(pa), Some(pid)) = (prev_agent, prev_id) {
        if installed.as_ref().is_none_or(|(na, nid)| na != &pa || *nid != pid) && gardener_schedule_on(c, &pa, pid, &brain).unwrap_or(false) {
            remove_schedule_quiet(c, &pa, pid);
        }
    }

    let members = load_members(c, &brain);
    let health = assess_health(&configured, members.as_deref());
    if let Some(obj) = configured.as_object_mut() {
        obj.insert("brain".into(), json!(brain));
        obj.insert("state".into(), json!(health.state));
        obj.insert("needsGardener".into(), json!(health.needs_gardener));
        if let Some(reason) = health.reason {
            obj.insert("reason".into(), json!(reason));
        }
    }
    Ok(configured)
}

pub fn run(c: &Client, brain_arg: &str, force: bool) -> Result<Value> {
    let brain = c.fragment(brain_arg)?;
    let st = call_op(c, &brain, "gardener_status", json!({ "brain": brain }))?;
    let members = load_members(c, &brain);
    let health = assess_health(&st, members.as_deref());
    if health.needs_gardener {
        bail!("{}", health.reason.unwrap_or_else(|| "The designated Gardener lost access to this brain. Reassign it first.".into()));
    }

    if let (Some(agent), Some(sid)) = (st["agent"].as_str(), st["scheduleId"].as_i64()) {
        if !gardener_schedule_on(c, agent, sid, &brain)? {
            bail!("{brain}'s Gardener schedule #{sid} is not on {agent}; run `fragment gardener set {brain}` again");
        }
        let fired: ScheduleFired = c.call_as(c.post_json(&format!("/api/f/{agent}/schedules/{sid}/fire"), &FireSchedule { force })?)?;
        return Ok(json!({
            "brain": brain,
            "agent": agent,
            "via": "schedule",
            "scheduleId": sid,
            "fired": fired.fired,
            "skipped": fired.skipped,
            "reason": fired.reason,
            "record": fired.record,
        }));
    }

    let pending = st["pending"].as_u64().unwrap_or(0);
    if !force && pending == 0 {
        return Ok(json!({
            "brain": brain,
            "agent": st["agent"],
            "via": "direct",
            "fired": false,
            "skipped": true,
            "reason": "no pending captures",
        }));
    }

    let agent = match st["agent"].as_str() {
        Some(a) => a.to_string(),
        None => resolve_agent(c, None)?.0,
    };
    let record = st["manualRecord"].clone();
    let post_id = format!("garden-{:016x}", rand::random::<u64>());
    let posted = c.call(c.post_json(&format!("/api/f/{agent}/channels/tasks"), &json!({ "id": post_id, "body": record }))?)?;
    Ok(json!({
        "brain": brain,
        "agent": agent,
        "via": "direct",
        "fired": true,
        "skipped": false,
        "record": posted["record"],
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_proto::IdentityKind;

    fn member(principal: &str, role: Role, kind: IdentityKind) -> Member {
        Member {
            principal: principal.into(),
            role,
            added_by: "npub1owner".into(),
            added_at: 1,
            kind: Some(kind),
            owner: None,
            email: None,
            lend: None,
            door: None,
        }
    }

    #[test]
    fn health_flags_removed_demoted_or_incomplete_gardener() {
        let active = json!({
            "cadence": "daily",
            "agent": "wren--k3x9",
            "agentIdentity": "npub1wren",
            "agentOwner": "npub1bob",
            "scheduleId": 7,
        });
        assert!(!assess_health(&active, Some(&[member("npub1bob", Role::Editor, IdentityKind::Person)])).needs_gardener);
        assert!(!assess_health(&active, Some(&[member("npub1bob", Role::Owner, IdentityKind::Person)])).needs_gardener);

        // Missing scheduleId -> incomplete (install did not complete).
        let incomplete = json!({
            "cadence": "daily",
            "agent": "wren--k3x9",
            "agentIdentity": "npub1wren",
            "agentOwner": "npub1bob",
            "scheduleId": null,
        });
        let inc = assess_health(&incomplete, Some(&[member("npub1bob", Role::Editor, IdentityKind::Person)]));
        assert!(inc.needs_gardener);
        assert_eq!(inc.state, "incomplete");

        // Demoted to viewer -> needs reassignment.
        let demoted = assess_health(&active, Some(&[member("npub1bob", Role::Viewer, IdentityKind::Person)]));
        assert!(demoted.needs_gardener);
        assert_eq!(demoted.state, "needs_gardener");

        // Owner demoted to viewer even if agent has an editor row -> capped by owner (`permit::decide`).
        let owner_demoted_with_agent_row = assess_health(
            &active,
            Some(&[member("npub1bob", Role::Viewer, IdentityKind::Person), member("npub1wren", Role::Editor, IdentityKind::Agent)]),
        );
        assert!(owner_demoted_with_agent_row.needs_gardener);

        // Removed completely -> needs reassignment.
        let removed = assess_health(&active, Some(&[member("npub1alice", Role::Owner, IdentityKind::Person)]));
        assert!(removed.needs_gardener);

        // Owner not in, the agent's own editor row -> it acts as itself (`permit::acts_as_itself`).
        assert!(!assess_health(&active, Some(&[member("npub1wren", Role::Editor, IdentityKind::Agent)])).needs_gardener);
        // FIN-1277: owner not in, an owner row of the agent's -> owning is never an agent's
        // (`permit::AGENT_ROLE_MAX`), so it acts for its owner, who holds nothing here: the
        // brain refuses its writes, and its health says so.
        let agent_owns = assess_health(&active, Some(&[member("npub1wren", Role::Owner, IdentityKind::Agent)]));
        assert!(agent_owns.needs_gardener);

        // Standalone agent (no owner row) demoted to viewer -> needs reassignment.
        let standalone = json!({
            "cadence": "daily",
            "agent": "wren--k3x9",
            "agentIdentity": "npub1wren",
            "agentOwner": null,
            "scheduleId": 7,
        });
        let agent_demoted = assess_health(&standalone, Some(&[member("npub1wren", Role::Viewer, IdentityKind::Agent)]));
        assert!(agent_demoted.needs_gardener);
        assert!(!assess_health(&standalone, Some(&[member("npub1wren", Role::Editor, IdentityKind::Agent)])).needs_gardener);

        // Off brain never flags needs_gardener.
        let off = json!({ "cadence": "off", "agent": null, "scheduleId": null });
        assert_eq!(assess_health(&off, Some(&[])).state, "off");
    }

    // Codex on #1765: any app may say it is a brain, so a brain's Gardener
    // answers are its own code's. The CLI removes or fires only a schedule it
    // reads on the agent as guarded by that brain's own gardener_check, and
    // installs only such a schedule, never one the answer merely names.
    const BRAIN: &str = "garden--a1b2";
    const AGENT: &str = "wren--k3x9";

    fn schedule(id: i64, when: Option<Value>) -> Value {
        let mut s = json!({ "id": id, "cron": "0 9 * * *", "said": "Every day at 09:00 UTC", "channel": "tasks", "record": { "kind": "routine", "text": "Water the plants" }, "createdBy": "npub1bob", "createdAt": 1, "paused": false });
        if let Some(w) = when {
            s["when"] = w;
        }
        s
    }

    fn guard(brain: &str) -> Value {
        json!({ "fragment": brain, "op": "gardener_check", "input": { "agent": AGENT, "revision": 4 }, "field": "due" })
    }

    /// A fake host: the brain answers `gardener_status` and
    /// `gardener_configure` as given, the agent lists a routine (#1) and the
    /// brain's Gardener schedule (#2), and every request is kept.
    fn host(status: Value, configured: Value) -> (fragment_fakes::http::Server, std::sync::Arc<std::sync::Mutex<Vec<String>>>) {
        use fragment_fakes::http::{Request, Response, Server};
        let seen = std::sync::Arc::new(std::sync::Mutex::new(Vec::new()));
        let kept = std::sync::Arc::clone(&seen);
        let server = Server::start(
            0,
            std::sync::Arc::new(move |r: &Request| {
                kept.lock().unwrap().push(format!("{} {}", r.method, r.path));
                let op = |name: &str| format!("/api/f/{BRAIN}/ops/{name}");
                match (r.method.as_str(), r.path.as_str()) {
                    ("POST", p) if p == op("gardener_status") => Response::json(200, &json!({ "result": status, "replayed": false })),
                    ("POST", p) if p == op("gardener_configure") => Response::json(200, &json!({ "result": configured, "replayed": false })),
                    ("GET", p) if p == format!("/api/f/{BRAIN}/members") => Response::json(200, &json!({ "members": [] })),
                    ("GET", p) if p == format!("/api/f/{AGENT}/schedules") => Response::json(200, &json!({ "schedules": [schedule(1, None), schedule(2, Some(guard(BRAIN)))] })),
                    ("POST", p) if p.ends_with("/fire") => Response::json(200, &json!({ "fired": true, "skipped": false, "schedule": schedule(2, Some(guard(BRAIN))) })),
                    ("DELETE", _) => Response::json(200, &json!({ "ok": true, "removed": 1 })),
                    _ => Response::json(404, &json!({ "code": "not_found", "message": "not here" })),
                }
            }),
        )
        .unwrap();
        (server, seen)
    }

    fn gardened(id: i64) -> Value {
        json!({ "cadence": "daily", "revision": 4, "agent": AGENT, "agentIdentity": null, "agentOwner": null, "scheduleId": id, "pending": 2 })
    }

    #[test]
    fn garden_now_fires_only_the_brains_own_gardener_schedule() {
        let (server, seen) = host(gardened(1), json!({}));
        let c = Client::new(&server.url, crate::auth::fixed(7));
        assert!(run(&c, BRAIN, true).is_err(), "a routine the brain names is not its Gardener's");
        assert!(!seen.lock().unwrap().iter().any(|r| r.ends_with("/fire")), "{:?}", seen.lock().unwrap());

        let (server, seen) = host(gardened(2), json!({}));
        let c = Client::new(&server.url, crate::auth::fixed(7));
        let fired = run(&c, BRAIN, false).unwrap();
        assert_eq!(fired["fired"], true);
        assert!(seen.lock().unwrap().contains(&format!("POST /api/f/{AGENT}/schedules/2/fire")));
    }

    #[test]
    fn a_brains_answer_removes_only_its_own_gardener_schedule() {
        for (named, removed) in [(1, None), (2, Some(format!("DELETE /api/f/{AGENT}/schedules/2")))] {
            let off = json!({ "changed": true, "cadence": "off", "revision": 5, "agent": AGENT, "previousAgent": AGENT, "previousScheduleId": named });
            let (server, seen) = host(gardened(named), off);
            let c = Client::new(&server.url, crate::auth::fixed(7));
            set(&c, BRAIN, Some("off"), None, None, false).unwrap();
            let deletes: Vec<String> = seen.lock().unwrap().iter().filter(|r| r.starts_with("DELETE")).cloned().collect();
            assert_eq!(deletes, removed.into_iter().collect::<Vec<_>>(), "schedule #{named}");
        }
    }

    #[test]
    fn a_schedule_not_guarded_by_the_brains_own_check_is_never_installed() {
        for when in [Some(guard("other--c3d4")), Some(json!({ "fragment": BRAIN, "op": "pending_captures", "field": "count" })), None] {
            let mut answer = json!({ "changed": true, "cadence": "daily", "revision": 5, "agent": AGENT, "schedule": { "cron": "0 6 * * *", "channel": "tasks", "record": { "kind": "routine", "text": "Garden" } } });
            if let Some(w) = when.clone() {
                answer["schedule"]["when"] = w;
            }
            let (server, seen) = host(gardened(2), answer);
            let c = Client::new(&server.url, crate::auth::fixed(7));
            assert!(set(&c, BRAIN, Some("daily"), None, None, false).is_err(), "{when:?}");
            assert!(!seen.lock().unwrap().contains(&format!("POST /api/f/{AGENT}/schedules")), "{when:?}: {:?}", seen.lock().unwrap());
        }
    }
}
