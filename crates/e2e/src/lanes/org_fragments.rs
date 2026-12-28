//! Apps an org owns (FIN-222; docs/cloudflare-v1.md, decisions 66 to 71;
//! docs/api.md, "An app's owner"), at their public routes on the fakes.
//! A person's app moves into their org, at once when they are its admin,
//! or on an admin's yes; an org's app moves to a person on that person's
//! yes. Its org's admins act as its owner, without a row of their own; a
//! member who is not one does not, and no agent moves anything. What it
//! used before a move bills whoever owned it then (the outbox's cut), and
//! after it its new owner: its hosting, its own AI steps, an agent's
//! start too, and its index's embeddings bill the org while it is the
//! org's. It is lent nothing of
//! anyone's (its call grants go at the move, and none is granted again),
//! and it never becomes a person's kind. Requests for access to it go
//! with it to its new owner. An offer is taken back, declined, answered
//! once, refused by a full app, and forgotten with its app, which its
//! org's list drops; one waiting outlives a restart. Valid, invalid,
//! replay and restart.

use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::jobs::{settle, started};
use super::ledger::{charged, entries, lever};
use crate::api::{Api, Reply};
use crate::browser::Lease;
use crate::{Need, Suite};

/// How long a run, a meter's flush or a list's row may take here.
const WAIT: Duration = Duration::from_secs(40);
const SECTION: &str = "org-fragments";

/// The minutes of a ledger's request rows from one fragment's life (`key`).
fn minutes(api: &Api, ledger: &str, key: &str) -> Vec<i64> {
    entries(api, ledger, &format!("req:{key}:")).iter().filter_map(|e| e["ref"].as_str()?.rsplit(':').next()?.parse().ok()).collect()
}

/// Every meter row of `name` sent and acknowledged, the outbox empty.
fn drained(s: &Suite, api: &Api, name: &str) -> bool {
    s.eventually(WAIT, || {
        let _ = lever(api, name, "meter-now", json!({ "sample": false }));
        lever(api, name, "meter", json!({})).is_ok_and(|r| r.body["batches"] == json!([]) && r.body["rows"] == json!([]))
    })
}

fn owner(api: &Api, who: &Keys, name: &str) -> Value {
    api.signed(who, "GET", &format!("/api/f/{name}/owner"), None).map(|r| if r.status == 200 { r.body } else { json!({ "status": r.status }) }).unwrap_or(Value::Null)
}

fn offer_id(rows: &[Value], app: &str) -> Result<String> {
    rows.iter().find(|m| m["fragment"] == app).and_then(|m| m["id"].as_str()).map(str::to_owned).context("pending offer id")
}

fn moves(api: &Api, who: &Keys) -> Vec<Value> {
    api.signed(who, "GET", "/api/moves", None).ok().and_then(|r| r.body["moves"].as_array().cloned()).unwrap_or_default()
}

fn listed(api: &Api, who: &Keys, path: &str, key: &str, name: &str) -> Option<String> {
    let r = api.signed(who, "GET", path, None).ok()?;
    r.body[key].as_array()?.iter().find(|f| f["name"] == name)?["role"].as_str().map(str::to_string)
}

const SHARE: &str = "document.readyState === 'complete' && !!document.querySelector('main.share form.add input[role=combobox]') && !document.querySelector('main.share .move, main.share [name=action][value^=move], main.share .owner-line, main.share [data-ownership]') && !document.querySelector('[data-arm]:disabled')";

/// A platform page as the person signed in as `session` sees it, at 1280
/// and 390 px, light and dark, into the section's evidence `dir` (none
/// without Chrome): each file, and whether `ready` held before it was taken.
#[allow(clippy::too_many_arguments)]
fn look(dir: &Path, api: &Api, chrome: &mut Option<Lease>, session: &str, path: &str, base: &str, ready: &str, open: &str) -> Result<Vec<(String, bool)>> {
    let Some(b) = chrome.as_mut() else { return Ok(vec![]) };
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = b.open(&format!("{}{path}", api.base))?;
    if !open.is_empty() {
        anyhow::ensure!(b.until(&page, &format!("!!document.querySelector({open:?})"), WAIT), "no {open} on {path}");
        b.click(&page, open)?;
    }
    let mut taken = vec![];
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(&page, scheme)?;
            let shown = b.until(&page, ready, Duration::from_secs(20));
            // the shell's colors ease over 150 ms: let them land
            std::thread::sleep(Duration::from_millis(400));
            b.eval(&page, "document.getElementById('settings-org-apps')?.scrollIntoView({ block: 'center' }); true")?;
            let file = dir.join(format!("{base}-{width}-{scheme}.png"));
            b.screenshot(&page, &file)?;
            taken.push((file.display().to_string(), shown));
        }
    }
    b.close(page)?;
    for (file, shown) in &taken {
        println!("      {file} {}", if *shown { "shown" } else { "NOT shown" });
    }
    Ok(taken)
}

fn statuses(refused: &[(&str, Reply, u16)]) -> Value {
    json!(refused.iter().map(|(w, r, want)| json!([w, *want, r.status, r.body])).collect::<Vec<_>>())
}

pub fn org_fragments(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section_using(SECTION, &[Need::Fakes, Need::Levers, Need::Deployment], &[Need::Chrome, Need::Computers]) {
        return Ok(());
    }
    let mut chrome = s.browser()?;
    let mut shots: Vec<(String, bool)> = vec![];
    let evidence = s.dir(SECTION);
    // an org of an operator's comp, its admin a person signed in already,
    // funded by an operator and its budget set; a member who is not its
    // admin; and an admin's place offered to a second, who takes it
    let op_session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op_session, &s.operator);
    let op = api.identity(&s.operator)?;
    let operator = s.operator.clone();
    let comp = |api: &Api, body: Value| api.signed(&operator, "POST", "/api/admin/seats", Some(&body));
    let admin = api.person()?;
    let admin_id = api.identity(&admin)?;
    let admin_session = api.sign_in(&Api::email_of(&admin))?;
    let comped = comp(api, json!({ "email": Api::email_of(&admin), "kind": "seat" }))?;
    let org = comped.body["org"]["id"].as_str().context("the admin's comped org")?.to_string();
    let org_name = comped.body["org"]["name"].as_str().unwrap_or_default().to_string();
    let ledger = format!("org:{org}");
    let grant = api.signed(&s.operator, "POST", &format!("/api/ledger/{ledger}/grant"), Some(&json!({ "id": "fund", "micros": 20_000_000, "by": op, "why": "an org's apps" })))?;
    let budget = api.signed(&s.operator, "POST", &format!("/api/ledger/{ledger}/budget"), Some(&json!({ "id": "b1", "micros": 10_000_000 })))?;
    // paid by invoice, as an org with credit of its own is, so its admin offers admins' places
    let invoiced = api.signed(&s.operator, "PUT", &format!("/api/admin/orgs/{org}/invoiced"), Some(&json!({ "id": format!("inv-{org}"), "invoiced": true })))?;
    let member = api.person()?;
    let member_id = api.identity(&member)?;
    let seated = comp(api, json!({ "email": Api::email_of(&member), "kind": "seat", "org": org }))?;
    let second = api.person()?;
    let place = api.signed(&admin, "POST", "/api/org/admins", Some(&json!({ "email": Api::email_of(&second) })))?;
    let took = super::billing::answer(api, &second, place.body["admin"]["id"].as_str().unwrap_or(""), "accept")?;
    let member_org = api.signed(&member, "GET", "/api/seat", None)?.body["org"]["id"].clone();
    anyhow::ensure!(
        grant.status == 200 && budget.status == 200 && invoiced.status == 200 && seated.status == 200 && place.status == 200 && took.status == 200 && member_org == org.as_str(),
        "the org, its credit, its member and its second admin: {grant}; {budget}; {invoiced}; {seated}; {place}; {took}; {member_org}"
    );
    let org_ref = json!({ "kind": "org", "id": org, "name": org_name });

    // ---- a person's own app, and the org they could move it into (members
    // only: an owner lends nothing to an app its link opens)
    let made = api.create_with(&admin, json!({ "label": s.name("orgapp"), "template": "calories", "visibility": "members" }))?;
    let name = made.body["name"].as_str().context("the admin's app")?.to_string();
    let other = api.create_with(&admin, json!({ "label": s.name("orgother"), "title": "Lunch log", "template": "calories", "visibility": "members" }))?;
    let other_name = other.body["name"].as_str().context("the admin's other app")?.to_string();
    let before = owner(api, &admin, &name);
    s.ok(
        "a person's app says who owns it (them, by email) and, to them, the org they could move it into",
        made.status == 200
            && before["owner"] == json!({ "kind": "person", "id": admin_id, "email": Api::email_of(&admin) })
            && before["yourOrg"] == json!({ "id": org, "name": org_name })
            && before.get("moving").is_none(),
        &before,
    );
    let reads = || -> Result<u64> {
        api.unsigned("POST", "/api/test/registry", Some(&json!({ "calls": null })))?.body["appAdminReads"].as_u64().context("admin reads")
    };
    let start = reads()?;
    let sheet = super::signin::with_session(api, "GET", &format!("/share/{name}"), &admin_session)?;
    let personal = reads()? - start;
    let start = reads()?;
    let status = api.status(&admin, &name)?;
    let personal_status = reads()? - start;
    s.ok("a signed request to a personal app reads no org membership", status.status == 200 && personal_status == 0, json!([status.status, personal_status]));
    s.ok("a personal Share sheet reads no org membership", sheet.status == 200 && personal == 0, json!([sheet.status, personal]));
    let settings = format!("[data-ownership='{name}']");
    shots.extend(look(&evidence, api, &mut chrome, &admin_session, &format!("/share/{name}"), "share", SHARE, "")?);
    shots.extend(look(&evidence, api, &mut chrome, &admin_session, "/apps", "apps", &format!("!!document.querySelector({settings:?})"), "")?);
    shots.extend(look(&evidence, api, &mut chrome, &admin_session, "/apps", "move", "document.querySelector('#ownership-title')?.textContent.startsWith('Move “')", &settings)?);
    // what its owner lent it (a call grant), and their agent in it, an editor
    let lent = api.signed(&admin, "PUT", &format!("/api/f/{name}/grants"), Some(&json!({ "target": other_name, "op": "today" })))?;
    let (agent, agent_id) = api.own_agent(&admin)?;
    let agent_in = api.signed(&admin, "PUT", &format!("/api/f/{name}/members/{agent_id}"), Some(&json!({ "role": "viewer" })))?;
    anyhow::ensure!(lent.status == 200 && agent_in.status == 200, "the app's grant and agent: {lent}; {agent_in}");
    let refused = [
        ("its agent moves nothing (403)", api.signed(&agent, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "org", "id": org })))?, 403),
        ("into another's org, nothing (403)", api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "org", "id": "org-0000000000000000" })))?, 403),
        ("nor to another person: a person's app moves only into their org (400)", api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "person", "email": Api::email_of(&member) })))?, 400),
        ("a move names one owner, of a kind it knows (400)", api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "team", "id": org })))?, 400),
        ("someone not in it reads none of it (403)", api.signed(&member, "GET", &format!("/api/f/{name}/owner"), None)?, 403),
    ];
    s.ok("and refused: each says why", refused.iter().all(|(_, r, want)| r.status == *want), statuses(&refused));

    // ---- its admin moves it into their org at once; the outbox is cut there
    for i in 0..3 {
        api.op(&admin, &name, "today", &format!("q{i}"), json!({}))?;
    }
    let key = lever(api, &name, "meter", json!({}))?.body["key"].as_str().unwrap_or_default().to_string();
    let moved = api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "org", "id": org })))?;
    let start = reads()?;
    let status = api.status(&admin, &name)?;
    let status_reads = reads()? - start;
    s.ok("a signed request to an org app checks admin membership once", status.status == 200 && status_reads == 1, json!([status.status, status_reads]));
    let members = api.signed(&admin, "GET", &format!("/api/f/{name}/members"), None)?;
    let row = |who: &str| members.body["members"].as_array().into_iter().flatten().find(|m| m["principal"] == who || m["id"] == who).map(|m| m["role"].clone()).unwrap_or(Value::Null);
    let grants = api.signed(&admin, "GET", &format!("/api/f/{name}/grants"), None)?;
    s.ok(
        "its owner, their org's admin, moves it into their org at once: the org owns it, they stay in as its editor (their agent beside them) and act as its owner, and the call it was lent is gone",
        moved.status == 200
            && moved.body["owner"] == org_ref
            && moved.body.get("moving").is_none()
            && status.body["role"] == "owner"
            && row(&admin_id) == "editor"
            && row(&agent_id) == "editor"
            && grants.body["grants"] == json!([]),
        json!({ "moved": moved.body, "role": status.body["role"], "members": members.body, "grants": grants.body }),
    );
    shots.extend(look(&evidence, api, &mut chrome, &admin_session, &format!("/share/{name}"), "share-org", SHARE, "")?);
    let start = reads()?;
    let sheet = super::signin::with_session(api, "GET", &format!("/share/{name}"), &admin_session)?;
    let shared = reads()? - start;
    s.ok("an org Share sheet checks admin membership exactly once", sheet.status == 200 && shared == 1, json!([sheet.status, shared]));
    let share_path = format!("/share/{name}");
    let form = super::share::armed(api, &share_path, &admin_session)?;
    let start = reads()?;
    let invited_from_sheet = super::share::post(api, &share_path, &admin_session, &api.base, &[
        ("form", &form), ("action", "invite"), ("email", "sheet-org@e2e.test"), ("role", "viewer"),
    ])?;
    let posting = reads()? - start;
    s.ok("adding a person and redrawing the org sheet use one admin lookup",
        invited_from_sheet.status == 200 && posting == 1, json!([invited_from_sheet.status, posting]));
    let withdrawn = api.signed(&admin, "DELETE", &format!("/api/f/{name}/invites/sheet-org@e2e.test"), None)?;
    anyhow::ensure!(withdrawn.status == 200, "the sheet created the invitation");
    let regrant = api.signed(&admin, "PUT", &format!("/api/f/{name}/grants"), Some(&json!({ "target": other_name, "op": "today" })))?;
    s.ok(
        "an org's app is lent nothing: its admin grants it no call of theirs (403), saying why",
        regrant.status == 403 && regrant.message().contains("no person"),
        &regrant,
    );
    for i in 0..4 {
        api.op(&admin, &name, "today", &format!("after{i}"), json!({}))?;
    }
    let flushed = drained(s, api, &name);
    let (theirs, orgs) = (minutes(api, &admin_id, &key), minutes(api, &ledger, &key));
    let stored = entries(api, &admin_id, &format!("store:{key}:"));
    s.ok(
        "what it used before the move bills its person (its requests, and its storage sampled at the cut); what it used after bills the org, each minute once",
        flushed && !theirs.is_empty() && !orgs.is_empty() && orgs.iter().min() > theirs.iter().max() && !stored.is_empty(),
        json!({ "person's": theirs, "org's": orgs, "stored": stored }),
    );
    let listed_org = s.eventually(WAIT, || listed(api, &admin, "/api/org/apps", "apps", &name).as_deref() == Some("owner"));
    let listed_own = s.eventually(WAIT, || listed(api, &admin, "/api/fragments", "fragments", &name).as_deref() == Some("editor"));
    let org_apps = api.signed(&admin, "GET", "/api/org/apps", None)?;
    let not_admin = api.signed(&member, "GET", "/api/org/apps", None)?;
    s.ok(
        "its org's apps list it for its admins, the org its owner; their own list holds it as its editor; a member who is not an admin lists none (403)",
        listed_org && listed_own && org_apps.body["org"] == json!({ "id": org, "name": org_name }) && not_admin.status == 403,
        json!({ "org apps": org_apps.body, "member": not_admin.status }),
    );

    shots.extend(look(&evidence, api, &mut chrome, &admin_session, "/settings", "give", "!!document.querySelector('dialog[open] input[type=email]')", &settings)?);

    // ---- the org pays its AI steps, whoever starts them
    let r = api.op(&admin, &name, "summarize", "s1", json!({}))?;
    let run = settle(api, &admin, &name, started(&r), &["succeeded", "held"], WAIT);
    let r = api.op(&agent, &name, "summarize", "s2", json!({}))?;
    let agents_run = settle(api, &agent, &name, started(&r), &["succeeded", "held"], WAIT);
    let steps = |who: &str| entries(api, who, &format!("step:{name}@"));
    let billed = s.eventually(WAIT, || {
        let _ = lever(api, &name, "meter-now", json!({ "sample": false }));
        let org_steps = steps(&ledger);
        org_steps.iter().filter(|e| charged(e).is_some_and(|c| c > 0)).count() >= 2 && org_steps.iter().any(|e| e["entry"]["row"]["agent"] == agent_id.as_str())
    });
    s.ok(
        "its own AI steps bill the org, one its admin's agent started too, and never its admin's ledger",
        run["status"] == "succeeded" && agents_run["status"] == "succeeded" && billed && steps(&admin_id).is_empty(),
        json!({ "run": run["status"], "agent's run": agents_run["status"], "org": steps(&ledger), "person": steps(&admin_id) }),
    );

    // ---- its index's embeddings are its own work too (fragment_core::ledger::payer):
    // the org pays them, asked as an AI step; as an agent's turn its ledger
    // refuses them (`persons_only`), and every write after the first was
    let write = |source: &str, text: &str| {
        let sections = json!([{ "id": "t0", "text": text, "location": { "from": 0, "to": 1 } }]);
        api.signed(&admin, "POST", &format!("/api/f/{name}/search/upsert"), Some(&super::search::upsert(source, "r1", sections)))
    };
    let first = write("notes/a.json", "Person: the harbour lantern audit moved to the north annex")?;
    // what the gate heard beside the first: the next is answered from it
    let heard = super::ledger::gate_hears(s, api, &ledger, "allowed");
    let next = write("notes/b.json", "Person: the ferry timetable changes in spring")?;
    let question = api.signed(&admin, "POST", &format!("/api/f/{name}/search"), Some(&json!({ "q": "harbour lantern audit" })))?;
    let embeds = |who: &str| entries(api, who, "aig:").into_iter().filter(|e| e["entry"]["row"]["fragment"] == name.as_str()).count();
    let billed = s.eventually(WAIT, || embeds(&ledger) >= 2);
    s.ok(
        "its admin's search writes are its own work: each is embedded, the next answered from what the gate heard beside the first, billed to the org and never its admin; a question finds them by meaning",
        first.status == 200 && (heard || !s.one_isolate()) && next.status == 200 && billed && embeds(&admin_id) == 0 && question.status == 200 && question.body["semantic"] == "on",
        json!({ "first": first.status, "heard": heard, "next": next.body, "org": embeds(&ledger), "admin": embeds(&admin_id), "question": question.status }),
    );

    // ---- its admins act as its owner: one with no row in it lets a member in
    let invited = api.signed(&second, "POST", &format!("/api/f/{name}/invites"), Some(&json!({ "email": Api::email_of(&member), "role": "viewer" })))?;
    let accepted = api.signed(&member, "POST", &format!("/api/invites/{name}/accept"), Some(&json!({})))?;
    let seen = owner(api, &member, &name);
    let member_status = api.status(&member, &name)?;
    let refused = [
        ("a member who is not its admin invites no one (403)", api.signed(&member, "POST", &format!("/api/f/{name}/invites"), Some(&json!({ "email": "x@e2e.test", "role": "viewer" })))?, 403),
        ("nor moves it (403)", api.signed(&member, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "person", "email": Api::email_of(&member) })))?, 403),
        ("nor takes a move back (403)", api.signed(&member, "DELETE", &format!("/api/f/{name}/owner/move"), None)?, 403),
        ("nor to its own org: it is the org's already (400)", api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "org", "id": org })))?, 400),
        ("to someone who signs in (404)", api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "person", "email": "no-one-yet@e2e.test" })))?, 404),
        ("its admin's agent moves nothing (403)", api.signed(&agent, "POST", &format!("/api/f/{name}/owner"), Some(&json!({ "kind": "person", "email": Api::email_of(&member) })))?, 403),
    ];
    s.ok(
        "its second admin, with no row in it, lets a member in; that member sees who owns it but not its move, and does none of its owner's",
        invited.status == 200 && accepted.status == 200 && member_status.body["role"] == "viewer" && seen["owner"] == org_ref && seen.get("yourOrg").is_none() && refused.iter().all(|(_, r, want)| r.status == *want),
        json!({ "invited": invited.body, "seen": seen, "refused": statuses(&refused) }),
    );

    // ---- a request for access to an org's app reaches its admins
    let ask_of = |who: &Keys, fragment: &str| -> Result<(String, Reply)> {
        let session = api.sign_in(&Api::email_of(who))?;
        let page = format!("/auth/fragment/ask?name={fragment}&return=/");
        let r = super::signin::with_session(api, "GET", &page, &session)?;
        std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64 + 100));
        let fields = [("form", super::share::form_of(&r)), ("life", super::share::value_of(&r, "name=\"life\""))];
        let sent = super::share::post(api, &page, &session, &api.base, &fields.iter().map(|(k, v)| (*k, v.as_str())).collect::<Vec<_>>())?;
        Ok((api.identity(who)?, sent))
    };
    let asked_on = |who: &Keys, fragment: &str, asker: &str| -> Vec<Value> {
        let r = api.signed(who, "GET", "/api/notices", None).map(|r| r.body).unwrap_or(Value::Null);
        r["notices"].as_array().into_iter().flatten().filter(|n| n["kind"] == "access_asked" && n["id"] == format!("asked:{fragment}:{asker}").as_str()).cloned().collect()
    };
    let ask = |who: &Keys| ask_of(who, &name);
    let asked_of = |who: &Keys, asker: &str| asked_on(who, &name, asker);
    let (asker, stranger) = (api.person()?, api.person()?);
    let (asker_id, sent) = ask(&asker)?;
    let (on_admin, on_second, on_member) = (asked_of(&admin, &asker_id), asked_of(&second, &asker_id), asked_of(&member, &asker_id));
    let mailed = s.hosted() || [&admin, &second].iter().all(|a| s.mail.sent_to(&Api::email_of(a)).iter().any(|m| m.subject.contains("asked for access to")));
    let viewer = on_second.first().and_then(|n| n["actions"].as_array()?.iter().find(|a| a["label"] == "Share as viewer").cloned()).unwrap_or(Value::Null);
    let shared = api.signed(&second, "POST", viewer["post"].as_str().unwrap_or("/"), Some(&viewer["body"]))?;
    let met = s.eventually(WAIT, || asked_of(&admin, &asker_id).is_empty() && asked_of(&second, &asker_id).is_empty());
    let (stranger_id, _) = ask(&stranger)?;
    let told = !asked_of(&admin, &stranger_id).is_empty();
    let dismissed = api.signed(&admin, "POST", &format!("/api/access-requests/{name}/dismiss"), Some(&json!({ "requester": stranger_id })))?;
    let quiet = s.eventually(WAIT, || asked_of(&admin, &stranger_id).is_empty() && asked_of(&second, &stranger_id).is_empty());
    let by_member = api.signed(&member, "POST", &format!("/api/access-requests/{name}/dismiss"), Some(&json!({ "requester": asker_id })))?;
    s.ok(
        "someone asks for access to an org's app: each of its admins is told (a notice, a mail), a member who is not one is not; one admin's Share as viewer is their invite, and the request leaves every admin's notices; another's request an admin dismisses, for both, and a member dismisses none (404)",
        sent.status == 200
            && sent.text.contains("Request sent")
            && on_admin.len() == 1
            && on_second.len() == 1
            && on_member.is_empty()
            && mailed
            && shared.status == 200
            && met
            && told
            && dismissed.status == 200
            && quiet
            && by_member.status == 404,
        json!({ "sent": sent.status, "admin": on_admin, "member": on_member, "shared": shared.body, "dismissed": dismissed.status, "by member": by_member.status }),
    );

    // ---- a move takes the requests for access with it: at once
    let (early_id, early) = ask_of(&api.person()?, &other_name)?;
    let on_owner = asked_on(&admin, &other_name, &early_id).len();
    let moved_other = api.signed(&admin, "POST", &format!("/api/f/{other_name}/owner"), Some(&json!({ "kind": "org", "id": org })))?;
    let followed = s.eventually(WAIT, || asked_on(&second, &other_name, &early_id).len() == 1);
    s.ok(
        "a request for access to a person's app waits on them; once they move it into their org, it waits on each of the org's admins, one who never owned it too",
        early.status == 200 && on_owner == 1 && moved_other.status == 200 && followed && asked_on(&admin, &other_name, &early_id).len() == 1,
        json!({ "asked": early.status, "on its owner": on_owner, "moved": moved_other.status, "second": asked_on(&second, &other_name, &early_id) }),
    );

    // ---- it stays an app: no deploy makes it a person's kind
    let files = json!([{ "path": "fragment.json", "text": json!({ "kind": "agent" }).to_string() }]);
    let wrote = api.signed(&admin, "POST", &format!("/api/f/{name}/files"), Some(&json!({ "key": "kind-agent", "message": "a person's kind", "files": files })))?;
    let deployed = api.signed(&admin, "POST", &format!("/api/f/{name}/deploy"), Some(&json!({})))?;
    let after = api.status(&admin, &name)?;
    s.ok(
        "an org's app installs no person's kind: one declaring an agent is refused at its deploy, saying why, and stays an app",
        wrote.status == 200 && deployed.status == 200 && after.body["kind"] == "app" && after.body["code"]["error"].as_str().is_some_and(|e| e.contains("its org's")),
        json!({ "wrote": wrote.status, "deployed": deployed.body, "code": after.body["code"], "kind": after.body["kind"] }),
    );

    // ---- a member's offer into their org waits for an admin's yes
    let made = api.create_with(&member, json!({ "label": s.name("orgmember"), "title": "Meal planner", "template": "calories", "visibility": "members" }))?;
    let mine = made.body["name"].as_str().context("the member's app")?.to_string();
    // two ask for access to it: someone, and an admin of the org it goes to
    let (outsider_id, _) = ask_of(&api.person()?, &mine)?;
    let (second_id, _) = ask_of(&second, &mine)?;
    let on_member_before = asked_on(&member, &mine, &outsider_id).len() + asked_on(&member, &mine, &second_id).len();
    // Let the member make and withdraw an offer from their app's settings.
    if let Some(b) = &mut chrome {
        b.set_cookie(&format!("{}/", api.base), "fragment_session", &api.sign_in(&Api::email_of(&member))?)?;
        let page = b.open(&format!("{}/apps", api.base))?;
        let button = format!("[data-ownership='{mine}']");
        let submit = "dialog[open] button[type=submit]";
        for label in ["Move", "Withdraw"] {
            anyhow::ensure!(b.until(&page, &format!("!!document.querySelector({button:?})"), WAIT), "no ownership button");
            b.click(&page, &button)?;
            anyhow::ensure!(b.until(&page, &format!("document.querySelector({submit:?})?.textContent === {label:?}"), WAIT), "no {label}");
            b.click(&page, submit)?;
            if label == "Move" {
                anyhow::ensure!(b.until(&page, "document.querySelector('dialog[open] p')?.textContent.startsWith('Waiting for')", WAIT), "no pending offer");
                b.click(&page, "dialog[open] button[type=button]")?;
            }
            s.ok(label, b.until(&page, "!document.querySelector('#ownership-title')", WAIT) && owner(api, &member, &mine)["moving"].is_object() == (label == "Move"), &mine);
        }
        b.close(page)?;
    }
    let offered = api.signed(&member, "POST", &format!("/api/f/{mine}/owner"), Some(&json!({ "kind": "org", "id": org })))?;
    let on_admins = moves(api, &admin);
    let on_second = moves(api, &second);
    let mine_id = offer_id(&on_admins, &mine)?;
    let notice = api.signed(&admin, "GET", "/api/notices", None)?.body["notices"].as_array().into_iter().flatten().find(|n| n["id"] == format!("move:{mine_id}").as_str()).cloned().unwrap_or(Value::Null);
    // an admin's Settings: the move's notice over it, and the org's apps
    let notice_of = |f: &str| format!("document.querySelector('#computer-notices:not([hidden]) .computer-notice[data-id=\"move:{f}\"]')?.innerText.match(/Accept\\s*Decline/) != null");
    let ready = format!("{} && !!document.querySelector({settings:?})", notice_of(&mine_id));
    shots.extend(look(&evidence, api, &mut chrome, &admin_session, "/settings", "settings-admin", &ready, "")?);
    let yes = api.signed(&second, "POST", &format!("/api/moves/{mine_id}/accept"), Some(&json!({})))?;
    let late = api.signed(&admin, "POST", &format!("/api/moves/{mine_id}/accept"), Some(&json!({})))?;
    let mine_status = api.status(&member, &mine)?;
    s.ok(
        "a member who is not an admin offers their app to the org: it waits on its admins (each sees it, and a notice naming the org), the first one's yes moves it, the member its editor, and a second yes finds nothing (404)",
        offered.status == 200
            && offered.body["moving"]["to"] == org_ref
            && on_admins.iter().any(|m| m["fragment"] == mine.as_str() && m["from"]["id"] == member_id.as_str())
            && on_second.iter().any(|m| m["fragment"] == mine.as_str())
            && notice["title"].as_str().is_some_and(|t| t.contains(&org_name)) && notice["text"].is_null()
            && yes.status == 200
            && yes.body["owner"] == org_ref
            && late.status == 404
            && mine_status.body["role"] == "editor",
        json!({ "offered": offered.body, "notice": notice, "yes": yes.body, "late": late.status, "role": mine_status.body["role"] }),
    );
    let followed = s.eventually(WAIT, || asked_on(&admin, &mine, &outsider_id).len() == 1 && asked_on(&second, &mine, &outsider_id).len() == 1);
    s.ok(
        "the requests for access to it went with it: its person no longer has them, each admin has someone's, and an admin's own request asks no more (they manage it now)",
        on_member_before == 2
            && followed
            && asked_on(&member, &mine, &outsider_id).is_empty()
            && [&admin, &second, &member].iter().all(|who| asked_on(who, &mine, &second_id).is_empty()),
        json!({ "before": on_member_before, "admin": asked_on(&admin, &mine, &outsider_id), "member": asked_on(&member, &mine, &outsider_id) }),
    );

    // ---- to a person, on their yes: declined, taken back, then taken
    let taker = api.person()?;
    let taker_id = api.identity(&taker)?;
    let to_taker = json!({ "kind": "person", "email": Api::email_of(&taker) });
    let offered = api.signed(&second, "POST", &format!("/api/f/{name}/owner"), Some(&to_taker))?;
    let again = api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&to_taker))?;
    let waiting = moves(api, &taker);
    let id = offer_id(&waiting, &name)?;
    let notices = api.signed(&taker, "GET", "/api/notices", None)?;
    let notice = notices.body["notices"].as_array().into_iter().flatten().find(|n| n["id"] == format!("move:{id}").as_str()).cloned().unwrap_or(Value::Null);
    let admins_view = owner(api, &admin, &name);
    let taker_session = api.sign_in(&Api::email_of(&taker))?;
    shots.extend(look(&evidence, api, &mut chrome, &admin_session, "/settings", "waiting", "document.querySelector('dialog[open] button[type=submit]')?.textContent === 'Withdraw'", &settings)?);
    shots.extend(look(&evidence, api, &mut chrome, &taker_session, "/settings", "notice-offered", &notice_of(&id), "")?);
    s.ok(
        "an admin offers it to a person by email: the notice names the sender and the app; one offer waits at a time (409)",
        offered.status == 200
            && offered.body["moving"]["to"]["email"] == Api::email_of(&taker).as_str()
            && admins_view["moving"]["to"]["id"] == taker_id.as_str()
            && again.status == 409
            && waiting.iter().any(|m| m["fragment"] == name.as_str() && m["from"] == org_ref && m["byEmail"] == Api::email_of(&second).as_str())
            && notice["kind"] == "move"
            && notice["title"].as_str().is_some_and(|t| t.contains(&Api::email_of(&second)) && t.contains("wants to give you")) && notice["text"].is_null(),
        json!({ "offered": offered.body, "again": again.status, "moves": waiting, "notice": notice }),
    );
    let not_theirs = api.signed(&member, "POST", &format!("/api/moves/{id}/accept"), Some(&json!({})))?;
    let agent_answers = api.signed(&agent, "POST", &format!("/api/moves/{id}/accept"), Some(&json!({})))?;
    let declined = api.signed(&taker, "POST", &format!("/api/moves/{id}/decline"), Some(&json!({})))?;
    let declined_again = api.signed(&taker, "POST", &format!("/api/moves/{id}/decline"), Some(&json!({})))?;
    let after_no = owner(api, &admin, &name);
    let reoffered = api.signed(&admin, "POST", &format!("/api/f/{name}/owner"), Some(&to_taker))?;
    let id = offer_id(&moves(api, &taker), &name)?;
    let withdrawn = api.signed(&admin, "DELETE", &format!("/api/f/{name}/owner/move"), None)?;
    let gone_yes = api.signed(&taker, "POST", &format!("/api/moves/{id}/accept"), Some(&json!({})))?;
    s.ok(
        "only whoever it waits on answers it (someone else's yes: 404; an agent's: 403); a no forgets it, once (again: 404); taken back, a yes finds nothing (404), and it is the org's still",
        not_theirs.status == 404
            && agent_answers.status == 403
            && declined.status == 200
            && declined.body["owner"].is_null()
            && declined_again.status == 404
            && after_no.get("moving").is_none()
            && reoffered.status == 200
            && withdrawn.status == 200
            && withdrawn.body.get("moving").is_none()
            && gone_yes.status == 404
            && moves(api, &taker).iter().all(|m| m["fragment"] != name.as_str())
            && owner(api, &admin, &name)["owner"] == org_ref,
        json!([[not_theirs.status, agent_answers.status], declined.body, declined_again.status, after_no, withdrawn.body, gone_yes.status]),
    );
    s.ok(
        "a move takes no `for` and no body",
        api.signed(&taker, "POST", &format!("/api/moves/{id}/accept"), Some(&json!({ "yes": true })))?.status == 400
            && api.signed(&taker, "POST", &format!("/api/moves/{id}/accept?for={admin_id}"), Some(&json!({})))?.status == 400,
        "",
    );

    if chrome.is_some() {
        s.ok(
            "Share has no transfer controls. App settings offer Move, Give and Withdraw. Both recipients can Accept or Decline, at 1280 and 390 px in light and dark",
            shots.len() == 32 && shots.iter().all(|(file, shown)| *shown && Path::new(file).is_file()),
            json!(shots),
        );
    }
    drop(chrome);

    // its offer, waiting across a restart, then taken
    api.signed(&second, "POST", &format!("/api/f/{name}/owner"), Some(&to_taker))?;
    let id = offer_id(&moves(api, &taker), &name)?;
    let restarted;
    let api = if s.runs(SECTION, &[Need::Node]) {
        s.stop()?;
        restarted = s.start(false)?;
        &restarted
    } else {
        api
    };
    let kept = offer_id(&moves(api, &taker), &name)? == id;
    let key_before = lever(api, &name, "meter", json!({}))?.body["key"].as_str().unwrap_or_default().to_string();
    for i in 0..2 {
        api.op(&admin, &name, "today", &format!("late{i}"), json!({}))?;
    }
    let yes = api.signed(&taker, "POST", &format!("/api/moves/{id}/accept"), Some(&json!({})))?;
    let replay = api.signed(&taker, "POST", &format!("/api/moves/{id}/accept"), Some(&json!({})))?;
    let theirs_now = owner(api, &taker, &name);
    let taker_status = api.status(&taker, &name)?;
    let members = api.signed(&taker, "GET", &format!("/api/f/{name}/members"), None)?;
    let row = |who: &str| members.body["members"].as_array().into_iter().flatten().find(|m| m["principal"] == who || m["id"] == who).map(|m| m["role"].clone()).unwrap_or(Value::Null);
    let admin_status = api.status(&admin, &name)?;
    s.ok(
        "an offer waiting outlives a restart; their yes moves it to them, once (again: 404): they own it, its offerer stays in as its editor, and its admins are no more its owner",
        kept && yes.status == 200
            && yes.body["owner"]["id"] == taker_id.as_str()
            && replay.status == 404
            && theirs_now["owner"]["id"] == taker_id.as_str()
            && taker_status.body["role"] == "owner"
            && row(&admin_id) == "editor"
            && row(&api.identity(&second)?) == "editor"
            && admin_status.body["role"] == "editor",
        json!({ "kept": kept, "yes": yes.body, "replay": replay.status, "owner": theirs_now, "members": members.body, "admin": admin_status.body["role"] }),
    );
    for i in 0..2 {
        api.op(&taker, &name, "today", &format!("theirs{i}"), json!({}))?;
    }
    let flushed = drained(s, api, &name);
    let (orgs, taker_minutes) = (minutes(api, &ledger, &key_before), minutes(api, &taker_id, &key_before));
    let gone_from_org = s.eventually(WAIT, || listed(api, &admin, "/api/org/apps", "apps", &name).is_none());
    let theirs_listed = s.eventually(WAIT, || listed(api, &taker, "/api/fragments", "fragments", &name).as_deref() == Some("owner"));
    s.ok(
        "after it, it bills its new owner, the org's minutes ending at the cut; the org's apps no longer list it, and its owner's list holds it as theirs",
        flushed && !taker_minutes.is_empty() && orgs.iter().max() < taker_minutes.iter().min() && gone_from_org && theirs_listed,
        json!({ "org's": orgs, "theirs": taker_minutes }),
    );

    // ---- a full app moves to no one: refused before anything changes
    let filled = lever(api, &other_name, "members", json!({ "fill": fragment_proto::limits::MEMBERS_MAX }))?;
    let offered = api.signed(&second, "POST", &format!("/api/f/{other_name}/owner"), Some(&to_taker))?;
    let full_id = offer_id(&moves(api, &taker), &other_name)?;
    let full = api.signed(&taker, "POST", &format!("/api/moves/{full_id}/accept"), Some(&json!({})))?;
    let still = owner(api, &admin, &other_name);
    let withdrawn = api.signed(&second, "DELETE", &format!("/api/f/{other_name}/owner/move"), None)?;
    s.ok(
        "an org's app with no room for the person it goes to and its offerer: their yes is refused, saying why, and it stays the org's, its offer waiting until taken back",
        filled.status == 200
            && offered.status == 200
            && full.status == 400
            && full.message().contains("members")
            && still["owner"] == org_ref
            && still["moving"]["to"]["id"] == taker_id.as_str()
            && withdrawn.status == 200,
        json!({ "full": [full.status, full.body], "owner": still }),
    );

    // ---- deleting an app forgets its offer, and its org lists it no more
    api.signed(&admin, "POST", &format!("/api/f/{mine}/owner"), Some(&json!({ "kind": "person", "email": Api::email_of(&taker) })))?;
    let deleted_id = offer_id(&moves(api, &taker), &mine)?;
    let had = moves(api, &taker).iter().any(|m| m["fragment"] == mine.as_str());
    let listed_before = listed(api, &admin, "/api/org/apps", "apps", &mine).is_some();
    let deleted = api.signed(&admin, "DELETE", &format!("/api/f/{mine}"), None)?;
    let forgotten = s.eventually(WAIT, || moves(api, &taker).iter().all(|m| m["fragment"] != mine.as_str()));
    let answered = api.signed(&taker, "POST", &format!("/api/moves/{deleted_id}/accept"), Some(&json!({})))?;
    let unlisted = s.eventually(WAIT, || listed(api, &admin, "/api/org/apps", "apps", &mine).is_none());
    s.ok(
        "its admin deletes an org's app: the offer of it waiting is forgotten, a yes to it finds nothing (404), and the org's apps list it no more",
        had && listed_before && deleted.status == 200 && forgotten && answered.status == 404 && unlisted,
        json!({ "deleted": deleted.status, "answered": answered.status, "listed before": listed_before, "unlisted": unlisted }),
    );

    // ---- refused: an org that cannot pay, and a person's own kinds
    let solo = api.person()?;
    let unfunded = comp(api, json!({ "email": Api::email_of(&solo), "kind": "seat" }))?;
    let solo_org = unfunded.body["org"]["id"].as_str().context("an unfunded org")?.to_string();
    let theirs = api.create_with(&solo, json!({ "label": s.name("orgpoor"), "template": "calories" }))?;
    let theirs = theirs.body["name"].as_str().context("an app of the unfunded org's admin")?.to_string();
    // ---- a person alone in their org (most people: an org of one) is
    // offered no move into it, here or on their Apps page; one whose org
    // has others in it is
    let solo_seat = api.signed(&solo, "GET", "/api/seat", None)?;
    let admin_seat = api.signed(&admin, "GET", "/api/seat", None)?;
    let solo_view = owner(api, &solo, &theirs);
    // its Chrome given back before the restart above: one leased again
    let mut solo_chrome = s.browser()?;
    let solo_row = match &mut solo_chrome {
        Some(b) => {
            b.set_cookie(&format!("{}/", api.base), "fragment_session", &api.sign_in(&Api::email_of(&solo))?)?;
            let page = b.open(&format!("{}/apps", api.base))?;
            // its row drawn whole (Sharing beside where Ownership would be)
            let drawn = b.until(&page, &format!("!!document.querySelector(\"article[data-fragment='{theirs}'] [data-action=sharing]\")"), WAIT);
            let offered = b.eval(&page, &format!("!!document.querySelector(\"[data-ownership='{theirs}']\")"))?;
            b.close(page)?;
            json!({ "drawn": drawn, "ownership": offered })
        }
        None => json!({ "drawn": true, "ownership": false }),
    };
    drop(solo_chrome);
    s.ok(
        "alone in their org, a person's seat says so, their app offers no org to move into, and their Apps page shows no Ownership; an admin with others in their org is not alone",
        solo_seat.body["alone"] == true && admin_seat.body["alone"] == false && solo_view["owner"]["kind"] == "person" && solo_view.get("yourOrg").is_none()
            && solo_row["drawn"] == true && solo_row["ownership"] == false,
        json!({ "solo seat": solo_seat.body, "admin's alone": admin_seat.body["alone"], "owner": solo_view, "row": solo_row }),
    );
    // ---- an org others are in, with no credit of its own (as a card's
    // org has: only an operator credits an org, docs/billing.md): no app
    // of its admin's is offered a move into it, nor Ownership at all, the
    // move's own decider asked first (its seat says why, for the CLI)
    let lead = api.person()?;
    let led = comp(api, json!({ "email": Api::email_of(&lead), "kind": "seat" }))?;
    let lead_org = led.body["org"]["id"].as_str().context("the lead's org")?.to_string();
    let mate = api.person()?;
    let mated = comp(api, json!({ "email": Api::email_of(&mate), "kind": "seat", "org": lead_org }))?;
    let unpaid = api.create_with(&lead, json!({ "label": s.name("orgunpaid"), "template": "calories" }))?;
    let unpaid = unpaid.body["name"].as_str().context("the lead's app")?.to_string();
    let lead_seat = api.signed(&lead, "GET", "/api/seat", None)?;
    let lead_view = owner(api, &lead, &unpaid);
    let mut lead_chrome = s.browser()?;
    let lead_row = match &mut lead_chrome {
        Some(b) => {
            b.set_cookie(&format!("{}/", api.base), "fragment_session", &api.sign_in(&Api::email_of(&lead))?)?;
            let page = b.open(&format!("{}/apps", api.base))?;
            // its row drawn whole (Sharing beside where Ownership would be)
            let drawn = b.until(&page, &format!("!!document.querySelector(\"article[data-fragment='{unpaid}'] [data-action=sharing]\")"), WAIT);
            let offered = b.eval(&page, &format!("!!document.querySelector(\"[data-ownership='{unpaid}']\")"))?;
            b.close(page)?;
            json!({ "drawn": drawn, "ownership": offered })
        }
        None => json!({ "drawn": true, "ownership": false }),
    };
    drop(lead_chrome);
    let why = lead_seat.body["cantMove"].as_str().unwrap_or_default();
    s.ok(
        "an org others are in but with no credit of its own offers no move into it: its admin's Apps page shows no Ownership, their app offers no org, and their seat says why",
        led.status == 200 && mated.status == 200 && lead_seat.body["alone"] == false && why.contains("credit of its own")
            && lead_view["owner"]["kind"] == "person" && lead_view.get("yourOrg").is_none() && lead_view.get("cantMove").is_none()
            && lead_row["drawn"] == true && lead_row["ownership"] == false,
        json!({ "seat": lead_seat.body, "owner": lead_view, "row": lead_row }),
    );
    let poor = api.signed(&solo, "POST", &format!("/api/f/{theirs}/owner"), Some(&json!({ "kind": "org", "id": solo_org })))?;
    let sessions = api.create_with(&admin, json!({ "label": s.name("orgsessions"), "template": "sessions" }))?;
    let sessions = sessions.body["name"].as_str().context("the admin's session archive")?.to_string();
    let archive = api.signed(&admin, "POST", &format!("/api/f/{sessions}/owner"), Some(&json!({ "kind": "org", "id": org })))?;
    let archive_view = owner(api, &admin, &sessions);
    s.ok(
        "an org with no credit of its own takes no app (refused, saying plainly it can't pay yet), which stays its person's; a session archive stays its person's own (400), and is offered no org",
        poor.status >= 400 && poor.message().contains("credit of its own, which Finite adds") && poor.message().contains("Nothing moved") && owner(api, &solo, &theirs)["owner"]["kind"] == "person"
            && archive.status == 400 && archive.message().contains("stays its person's own") && archive_view.get("yourOrg").is_none(),
        json!({ "poor": [poor.status, poor.body], "archive": [archive.status, archive.body], "archive's owner": archive_view }),
    );
    // A fresh offer for the same name never inherits an earlier answer.
    let make_app = |who: &Keys, label: &str| -> Result<String> {
        let r = api.create_with(who, json!({ "label": s.name(label), "template": "calories", "visibility": "members" }))?;
        Ok(r.body["name"].as_str().context("test app")?.to_string())
    };
    let offer = |by: &Keys, app: &str, dest: &Value| api.signed(by, "POST", &format!("/api/f/{app}/owner"), Some(dest));
    let into_org = json!({ "kind": "org", "id": org });
    let give = |app: &str| -> Result<()> {
        anyhow::ensure!(offer(&admin, app, &into_org)?.status == 200 && offer(&second, app, &to_taker)?.status == 200, "offer to recipient");
        Ok(())
    };
    let actions = |who: &Keys, app: &str| -> Result<Value> {
        let notices = api.signed(who, "GET", "/api/notices", None)?;
        let title = format!("move:{}", offer_id(&moves(api, who), app)?);
        let n = notices.body["notices"].as_array().context("notices")?.iter().find(|n| n["id"] == title).context("move notice")?;
        Ok(n["actions"].clone())
    };
    let answer = |who: &Keys, action: &Value| api.signed(who, "POST", action["post"].as_str().unwrap_or(""), Some(&action["body"]));
    let replay_app = make_app(&admin, "repeat")?;
    give(&replay_app)?;
    let old = actions(&taker, &replay_app)?;
    let declined = answer(&taker, &old[1])?;
    let replace = offer(&admin, &replay_app, &to_taker)?;
    let replay_no = answer(&taker, &old[1])?;
    let replay_yes = answer(&taker, &old[0])?;
    let remains = owner(api, &admin, &replay_app);
    let revoke = make_app(&admin, "resign")?;
    give(&revoke)?;
    let pending = actions(&taker, &revoke)?;
    let leaving = make_app(&member, "leaving")?;
    let offered = offer(&member, &leaving, &into_org)?;
    let member_offer = actions(&admin, &leaving)?;
    let private = make_app(&admin, "private")?;
    s.ok("neither answer from an earlier offer can decide its replacement", declined.status == 200 && replace.status == 200 && replay_no.status == 404 && replay_yes.status == 404 && remains["moving"].is_object(),
        json!([declined.status, replace.status, replay_no.status, replay_yes.status, remains]));
    let removed = api.signed(&admin, "DELETE", &format!("/api/org/admins/{}", place.body["admin"]["id"].as_str().unwrap()), None)?;
    let lost = answer(&taker, &pending[0])?;
    s.ok("the offer of a former admin grants neither ownership nor an editor role", removed.status == 200 && lost.status == 404 && owner(api, &admin, &revoke)["owner"] == org_ref && api.status(&second, &revoke)?.status == 403,
        json!([removed.status, lost.status, owner(api, &admin, &revoke)]));
    let left = api.signed(&member, "POST", "/api/seat/leave", Some(&json!({})))?;
    let after = owner(api, &member, &leaving);
    let expired = answer(&admin, &member_offer[0])?;
    s.ok("leaving an org ends the member's open offer", offered.status == 200 && left.status == 200 && after.get("moving").is_none() && expired.status == 404, json!([offered.status, left.status, after, expired.status]));

    if s.runs_computers() {
        let computer = api.signed(&admin, "POST", "/api/computers", Some(&json!({})))?;
        let id = computer.body["computer"].as_str().context("computer")?;
        let assigned = api.signed(&admin, "PUT", &format!("/api/computers/{id}/agents/{private}"), Some(&json!({})))?;
        let view = owner(api, &admin, &private);
        let refused = offer(&admin, &private, &into_org)?;
        s.ok("a computer's agent identity keeps even an app private", assigned.status == 200 && api.status(&admin, &private)?.body["kind"] == "app" && view.get("yourOrg").is_none() && refused.status >= 400 && owner(api, &admin, &private)["owner"]["kind"] == "person",
            json!([assigned.status, view, refused.status]));
    }

    // Hold the first model response across a move. All steps belong to the
    // payer that approved the making, including the later image transforms.
    let solo_ledger = format!("org:{solo_org}");
    let funded = api.signed(&operator, "POST", &format!("/api/ledger/{solo_ledger}/grant"), Some(&json!({ "id": "icons", "micros": 20_000_000, "by": op, "why": "app icons" })))?;
    let budget = api.signed(&operator, "POST", &format!("/api/ledger/{solo_ledger}/budget"), Some(&json!({ "id": "icons-limit", "micros": 20_000_000 })))?;
    anyhow::ensure!(funded.status == 200 && budget.status == 200, "fund the solo org");
    let into_solo = json!({ "kind": "org", "id": solo_org });
    let hold = lever(api, &theirs, "hold-index", json!({ "on": true }))?;
    anyhow::ensure!(hold.body["on"] == true, "delay list delivery");
    if s.makes_icons() {
        let mark = s.ai.calls().len();
        s.ai.delay_next(&[3000]);
        let (started, moved, made) = std::thread::scope(|scope| -> Result<_> {
            let making = scope.spawn(|| super::icons::make(api, &solo, &theirs, json!({})));
            let started = s.eventually(WAIT, || s.ai.calls().len() > mark);
            let moved = offer(&solo, &theirs, &into_solo)?;
            Ok((started, moved, making.join().unwrap()?))
        })?;
        let prefix = format!("icon:{theirs}@");
        let flushed = drained(s, api, &theirs);
        let before = entries(api, &api.identity(&solo)?, &prefix).len();
        let after = entries(api, &solo_ledger, &prefix).len();
        s.ok("an icon in flight bills every step to its starting payer", started && made.status == 200 && moved.status == 200 && flushed && before == 1 + 5 * fragment_core::icon::CANDIDATES && after == 0,
            json!([started, made.status, moved.status, flushed, before, after]));
    } else {
        offer(&solo, &theirs, &into_solo)?;
    }
    let invited = comp(api, json!({ "email": Api::email_of(&solo), "kind": "seat", "org": org }))?;
    let invitation = invited.body["seat"]["id"].as_str().context("other org's seat")?;
    let authoritative = owner(api, &solo, &theirs)["owner"]["id"] == solo_org;
    let delayed = api.signed(&solo, "GET", "/api/org/apps", None)?;
    let early = super::billing::answer(api, &solo, invitation, "accept")?;
    s.ok("the last admin stays even before the app reaches the org list",
        authoritative && delayed.status == 200 && delayed.body["apps"] == json!([]) && early.status == 409 && early.message().contains("app"),
        json!([authoritative, delayed.status, delayed.body["apps"], early.status, early.message()]));
    lever(api, &theirs, "hold-index", json!({ "on": false }))?;
    let joining = super::billing::answer(api, &solo, invitation, "accept")?;
    s.ok("the last admin cannot leave an org's apps behind", joining.status == 409 && joining.message().contains("app") && listed(api, &solo, "/api/org/apps", "apps", &theirs).is_some(), json!([joining.status, joining.message()]));
    // The reverse lag must not strand the admin either. The list still
    // says the org owns it when the fragment has already given it away.
    lever(api, &theirs, "hold-index", json!({ "on": true }))?;
    let back = offer(&solo, &theirs, &json!({ "kind": "person", "email": Api::email_of(&solo) }))?;
    let stale = listed(api, &solo, "/api/org/apps", "apps", &theirs).is_some();
    let retry = super::billing::answer(api, &solo, invitation, "accept")?;
    lever(api, &theirs, "hold-index", json!({ "on": false }))?;
    s.ok("giving away the last app lets the admin leave even if it is still listed",
        back.status == 200 && stale && retry.status == 200 && retry.body["org"]["id"] == org,
        json!([back.status, stale, retry.status]));
    Ok(())
}
