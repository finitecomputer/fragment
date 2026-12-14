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
//! its save). Awake with public DNS gone, its owner is told on their page
//! (FIN-1108), and no line the platform logs of it names the computer.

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
    "public DNS gone while it is awake, its owner's open page tells them, with no reload (\"Your computer can't look up web addresses\"), not before, and no more once it sleeps; the platform's log of it, a line of its health, names its computer and no agent (FIN-1108)",
];

/// The notice its owner is told while public DNS fails.
const DNS_TITLE: &str = "Your computer can't look up web addresses";

/// The owner's computer notices (`GET /api/notices`), by id: a read that
/// fails is an error, never none.
fn notice_ids(api: &Api, owner: &crate::Keys) -> Result<Vec<String>> {
    let r = api.signed(owner, "GET", "/api/notices", None)?;
    anyhow::ensure!(r.status == 200 && r.body["notices"].is_array(), "the owner's notices: {r}");
    Ok(r.body["notices"].as_array().into_iter().flatten().filter_map(|n| n["id"].as_str().map(str::to_string)).collect())
}

/// Whether the page shows `title`, as JS.
fn shows(title: &str) -> String {
    format!("document.body.innerText.includes({})", serde_json::Value::from(title))
}

/// The page as it is, at 1280 and 390 px, light and dark, into the
/// section's evidence: each file, and whether it showed `title`.
fn shots(s: &Suite, b: &mut crate::browser::Lease, page: &crate::browser::Page, title: &str) -> Result<Vec<String>> {
    let dir = s.dir(SECTION);
    let mut taken = vec![];
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(page, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(page, scheme)?;
            let shown = b.until(page, &shows(title), Duration::from_secs(10));
            let file = dir.join(format!("unreached-{width}-{scheme}.png"));
            b.screenshot(page, &file)?;
            taken.push(format!("{} {}", file.display(), if shown { "shown" } else { "NOT shown" }));
        }
    }
    Ok(taken)
}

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
    if !s.section_by_name(SECTION, &[Need::LocalDocker, Need::Computers, Need::Models, Need::Levers, Need::Chrome], why) {
        return Ok(());
    }
    if s.on_celld() {
        for check in CHECKS {
            s.skip(check, "celld's krun engine answers each intercepted name itself and asks public DNS nothing: no pin, no sidecar to drop (docs/computers.md, \"The platform's names\")");
        }
        return Ok(());
    }
    let owner = crate::Keys::generate();
    let session = api.sign_in(&Api::email_of(&owner))?;
    api.approve(&session, &owner)?;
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

    // ---- dropped while it is awake
    let before = newest_save(api, &id);
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let up = s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    // its owner's page, open before public DNS goes: it tells them nothing yet
    let mut chrome = s.browser()?.ok_or_else(|| anyhow::anyhow!("the section's Chrome"))?;
    chrome.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = chrome.open(&format!("{}/", api.base))?;
    chrome.viewport(&page, 1280, 800, false)?;
    let ready = chrome.until(&page, "!document.getElementById('layout').hidden", Duration::from_secs(60));
    let before_drop = notice_ids(api, &owner)?;
    let shown_before = chrome.eval(&page, &shows(DNS_TITLE)).ok().and_then(|v| v.as_bool());
    let dropping = s.drop_public_dns()?;
    // its guest's check finds public DNS gone: its owner is told, and the
    // page open on it shows it with no reload, before anything else
    // happens on the computer that would refresh it (a turn, Codex's check)
    let live = chrome.until(&page, &shows(DNS_TITLE), WAKE);
    let told = notice_ids(api, &owner)?.iter().any(|n| n == "unreached:dns");
    let think = say(s, 5, "think with public DNS gone while awake")?;
    let notices = api.signed(&owner, "GET", "/api/notices", None)?.body;
    let taken = shots(s, &mut chrome, &page, DNS_TITLE)?;
    println!("      (shots: {taken:?})");
    let (saved, slept) = slept_saved(s, api, &owner, &id, &before);
    let asked = s.public_dns_asked(&dropping).unwrap_or(0);
    s.ok(CHECKS[2], up && !dropping.is_empty() && thought(&think) && saved, json!({ "think": think, "slept": slept, "sidecars": dropping, "asked": asked }));
    // asleep, it is told no more, on the page too; and its reach's lines,
    // its health, name its computer, never an agent (FIN-1108)
    let asleep = notice_ids(api, &owner)?;
    let gone = chrome.until(&page, &format!("!{}", shows(DNS_TITLE)), WAKE);
    let reach: Vec<Value> = super::vault::logs(s)
        .lines()
        .filter_map(|l| l.find('{').map(|at| &l[at..]))
        .filter_map(|l| serde_json::Deserializer::from_str(l).into_iter::<Value>().next().and_then(Result::ok))
        .filter(|v| v["guest"] == "reach")
        .collect();
    s.ok(
        CHECKS[3],
        ready
            && !before_drop.iter().any(|n| n == "unreached:dns")
            && shown_before == Some(false)
            && told
            && live
            && taken.len() == 4
            && taken.iter().all(|t| t.ends_with(" shown"))
            && !asleep.iter().any(|n| n == "unreached:dns")
            && gone
            && reach.iter().any(|v| v["dns"] == "failing" && v["computer"] == id.as_str())
            && reach.iter().all(|v| v.get("agent").is_none()),
        json!({ "before": before_drop, "shownBefore": shown_before, "notices": notices["notices"], "live": live, "shots": taken, "asleep": asleep, "gone": gone, "reach": reach }),
    );
    // whatever failed above, it sleeps at the end
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
    Ok(())
}
