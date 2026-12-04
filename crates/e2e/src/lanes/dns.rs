//! A computer whose public DNS stops answering (FIN-1065; docs/computers.md,
//! "The platform's names"). On Cloudflare, as in local workerd with its
//! internet on, a container's network asks public DNS first even for a
//! name the platform intercepts: on 2026-12-04 two production computers'
//! model calls and saves failed for most of an hour where it did not
//! answer, the platform up. Its guest now pins those names at its start,
//! to the address the start names, and asks no one for them.
//!
//! The section runs by name (its run's computers reach the internet, as a
//! deployment's do: `Fleet::computer_internet`), on the stub, with its
//! sidecar's queries to public DNS dropped (devstack::containers): from a
//! fresh start's first moments (the 16:02 wake: its restore, its first
//! model call, its save), and while it is awake (03:00: its model call and
//! its save).

use std::time::Duration;

use anyhow::Result;
use serde_json::{json, Value};

use super::computers::{agent_replies, members_only, newest_save, phase, put_to_sleep, turn_of, AGENT_JSON, CHAT_JSON};
use super::jobs::records;
use crate::api::Api;
use crate::{Need, Suite};

pub const SECTION: &str = "computer-dns";

/// A wake, or a turn: a failed lookup takes musl 5 s a try.
const WAKE: Duration = Duration::from_secs(120);

const CHECKS: [&str; 4] = [
    "with public DNS answering, its agent writes a file, its model call is answered, and its sleep saves",
    "a fresh start with public DNS dropped from its first moments (FIN-1065's 16:02 wake): it restores its save, its first model call is answered and its sleep saves, the platform's names pinned at its start",
    "public DNS dropped while it is awake (FIN-1065's 03:00): its model call is answered and its sleep saves",
    "its guest tells the platform its names are pinned and what its DNS check found, in a line naming the computer",
];

/// The agent's chat, as its owner posts to it.
struct Chat<'a> {
    api: &'a Api,
    owner: &'a crate::Keys,
    chat: &'a str,
    agent: &'a str,
    identity: &'a str,
}

impl Chat<'_> {
    /// Its owner's message `n`'s reply, once its agent answers it.
    fn said(&self, s: &Suite, n: u32, text: &str) -> Result<String> {
        let (api, owner, chat) = (self.api, self.owner, self.chat);
        let r = api.signed(owner, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": format!("dns{n}"), "body": { "text": text } })))?;
        anyhow::ensure!(r.status == 200, "the owner's message {n}: {r}");
        let turn = turn_of(self.agent, chat, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let reply = || agent_replies(&records(api, owner, chat, "chat"), self.identity).into_iter().find(|x| x["body"]["turn"] == turn.as_str()).and_then(|x| x["body"]["text"].as_str().map(str::to_string));
        s.eventually(WAKE, || reply().is_some());
        Ok(reply().unwrap_or_default())
    }
}

/// Whether a `think`'s reply is the model's answer, not its failure.
fn thought(reply: &str) -> bool {
    !reply.is_empty() && !reply.starts_with("think failed")
}

/// Its sleep, and whether it saved: asleep, its newest save one past `before`.
fn slept_saved(s: &Suite, api: &Api, owner: &crate::Keys, id: &str, before: &Value) -> (bool, Value) {
    let (slept, view) = put_to_sleep(s, api, owner, id);
    let after = newest_save(api, id);
    let saved = slept && after["number"].as_u64() == before["number"].as_u64().map(|n| n + 1).or(Some(1));
    (saved, json!({ "view": view, "save": after }))
}

pub fn dns(s: &mut Suite, api: &Api) -> Result<()> {
    let why = "its run's computers reach the internet (Fleet::computer_internet), whose public DNS it drops";
    if !s.section_by_name(SECTION, &[Need::LocalDocker, Need::Computers, Need::Models, Need::Levers], why) {
        return Ok(());
    }
    if s.on_celld() {
        for check in CHECKS {
            s.skip(check, "celld's krun engine answers each intercepted name itself and asks public DNS nothing: no pin, no sidecar to drop (docs/computers.md, \"The platform's names\")");
        }
        return Ok(());
    }
    let owner = api.person()?;
    let made = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = made.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(made.status == 200 && made.body["image"] == "stub", "a computer on the stub: {made}");
    let agent = s.named(api, &owner, "dns-agent")?;
    let a = s.create(api, &owner, &agent)?;
    s.commit(&a, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&a);
    members_only(api, &owner, &agent)?;
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/agents/{agent}"), Some(&json!({})))?;
    let identity = r.body["agents"][0]["identity"].as_str().unwrap_or("").to_string();
    let chat = s.named(api, &owner, "dns-chat")?;
    let c = s.create(api, &owner, &chat)?;
    s.commit(&c, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&c);
    api.signed(&owner, "PUT", &format!("/api/f/{chat}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    let talk = Chat { api, owner: &owner, chat: &chat, agent: &agent, identity: &identity };
    let say = |s: &Suite, n: u32, text: &str| talk.said(s, n, text);

    // ---- public DNS answering: a file, a model call, a save to restore
    let up = s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    let wrote = say(s, 1, "write notes/dns.txt kept")?;
    let think = say(s, 2, "think with public DNS answering")?;
    let (saved, slept) = slept_saved(s, api, &owner, &id, &Value::Null);
    s.ok(CHECKS[0], up && wrote.starts_with("wrote ") && thought(&think) && saved, json!({ "wrote": wrote, "think": think, "slept": slept }));

    // ---- dropped from its next start's first moments
    let before = newest_save(api, &id);
    // the node's log up to this start: its reach line is looked for after
    let logged_before = super::vault::logs(s).lines().count();
    let watch = s.drop_public_dns_at_start()?;
    let read = say(s, 3, "read notes/dns.txt")?;
    let view = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None)?.body;
    let think = say(s, 4, "think with public DNS gone from the start")?;
    let log = s.guest_log(&id)?.unwrap_or_default();
    let pinned: Vec<&str> = log.lines().filter(|l| l.contains("\"hosts.")).collect();
    let (saved, slept) = slept_saved(s, api, &owner, &id, &before);
    let sidecars = watch.stop();
    let asked = s.public_dns_asked(&sidecars).unwrap_or(0);
    println!("      (from its start: {} sidecar(s) dropping public DNS, {asked} queries dropped)", sidecars.len());
    s.ok(
        CHECKS[1],
        !sidecars.is_empty() && read == "read notes/dns.txt: kept" && view["restored"]["from"] == "backup" && thought(&think) && saved && pinned.iter().any(|l| l.contains("hosts.pinned") && l.contains("11.0.0.1")),
        json!({ "read": read, "restored": view["restored"], "think": think, "slept": slept, "hosts": pinned, "sidecars": sidecars, "asked": asked }),
    );

    // the node's log up to the next start: the reach check looks only
    // between the two, at the start whose public DNS was dropped
    let logged_after = super::vault::logs(s).lines().count();

    // ---- dropped while it is awake
    let before = newest_save(api, &id);
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let up = s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    let dropping = s.drop_public_dns()?;
    let think = say(s, 5, "think with public DNS gone while awake")?;
    let (saved, slept) = slept_saved(s, api, &owner, &id, &before);
    let asked = s.public_dns_asked(&dropping).unwrap_or(0);
    s.ok(CHECKS[2], up && !dropping.is_empty() && thought(&think) && saved, json!({ "think": think, "slept": slept, "sidecars": dropping, "asked": asked }));
    // what its guest said of reaching the platform from the start whose
    // public DNS was dropped, as the platform logged it
    let told: Vec<Value> = super::vault::logs(s)
        .lines()
        .skip(logged_before)
        .take(logged_after.saturating_sub(logged_before))
        .filter_map(|l| l.find('{').map(|at| &l[at..]))
        .filter_map(|l| serde_json::Deserializer::from_str(l).into_iter::<Value>().next().and_then(Result::ok))
        .filter(|v| v["guest"] == "reach" && v["computer"] == id.as_str())
        .collect();
    s.ok(
        CHECKS[3],
        told.iter().any(|v| v["pin"] == "pinned") && told.iter().any(|v| ["ok", "failing", "down"].iter().any(|d| v["dns"] == *d)),
        json!(told),
    );
    // whatever failed above, it sleeps at the end
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
    Ok(())
}
