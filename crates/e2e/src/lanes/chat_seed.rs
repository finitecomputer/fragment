//! A blessed fragment has no repo until its first file (docs/api.md,
//! Names; `fragment_core::seed::Making::SeedsLater`, the audit's move 5):
//! its create answers with no code.storage call, it runs its template from
//! the release, and its first writer (a file, a storage token, a deploy, a
//! refresh) makes its repo and lands its template first. A chat never has
//! a file, so it never asks code.storage for anything.
//! Valid: a chat made while code.storage is down is usable at once, keeps
//! working across a restart of every object, its alarm's passes make no
//! repo once code.storage is back, and its first file makes it. Invalid:
//! a copied template still makes its repo before answering, and a writer
//! of the repo while code.storage is down fails as code.storage does,
//! leaving the chat as it was. Replay: the alarm's pass again changes
//! nothing. Races: two writers, the second while the first's commit is in
//! flight; a delete while a writer's deploy is in flight; a delete as a
//! writer's seed makes its repo, that repo deleted with that life; and the
//! name made again, which gets a repo of its own, never the deleted
//! life's (with its live).

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};

use super::signin::site_cookie;
use crate::api::{timing_parts, Api};
use crate::{Need, Suite};

/// code.storage's latency while a race is set up: long enough that a
/// request sent as the create answers lands inside the seed's first call.
const SLOW: Duration = Duration::from_millis(800);

/// code.storage's latency while a delete and the name made again land
/// inside one call of a seed's deploy: each takes a few dozen ms here.
const DEPLOY_SLOW: Duration = Duration::from_millis(1500);

pub fn chat_seed(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("chat-seed", &[Need::Fakes, Need::Node, Need::Levers]) {
        return Ok(());
    }
    // every check here is made through code.storage's outages, latency
    // and request counts: the fake's
    if !s.store_levers() {
        s.skip_lever("chat-seed: a chat made and seeded through code.storage's outages and latency", "outages, latency and request counts");
        return Ok(());
    }
    let wait = Duration::from_secs(30);
    let owner = api.person()?;
    measure(s, api, &owner)?;
    let session = api.sign_in(&Api::email_of(&owner))?;
    let poll_now = |name: &str| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "poll-now" })));
    let status = |name: &str| api.status(&owner, name).map(|r| r.body).unwrap_or(Value::Null);
    // a life's repo name, from its own key (crates/core codestorage.rs)
    let repo_name = |name: &str, life: &Value| fragment_core::codestorage::repo_name("", name, life.as_str().unwrap_or_default()).unwrap_or_default();
    let chat = |s: &Suite, label: &str| -> Result<(String, crate::api::Reply)> {
        let r = api.create_with(&owner, json!({ "label": s.name(label), "template": "chat", "title": "Seeded" }))?;
        s.owned(&r.body, &owner);
        Ok((r.body["name"].as_str().with_context(|| format!("a chat: {r}"))?.to_string(), r))
    };

    // ---- made while code.storage is down: answered, and usable at once
    s.fake.fail_all(true);
    let (name, made) = chat(s, "seed-down")?;
    let waited = timing_parts(&made.header("server-timing"));
    s.ok(
        "a chat made while code.storage is down is made: its answer names no repo yet, and its waits no repo nor seed, its template installed from the release",
        made.status == 200 && made.body["repo"] == "" && !waited.iter().any(|p| p == "repo" || p == "seed") && waited.iter().any(|p| p == "install"),
        format!("{made} {}", made.header("server-timing")),
    );
    let usable = |s: &mut Suite, when: &str, id: &str| -> Result<()> {
        let st = status(&name);
        let posted = api.signed(&owner, "POST", &format!("/api/f/{name}/channels/chat"), Some(&json!({ "id": id, "body": { "text": format!("said {when}") } })))?;
        let cookie = format!("fragment_site={}", site_cookie(api, &session, &name)?);
        let page = api.page(&name, "", Some(&cookie))?;
        let files = api.signed(&owner, "GET", &format!("/api/f/{name}/files"), None)?;
        s.ok(
            &format!("{when}, it is a chat: its status says its template's code and no repo, a message is posted, its page is the chat's, and its files are none"),
            st["repo"] == "" && st["pins"] == json!({ "main": null, "live": null }) && st["code"]["id"].as_str().is_some_and(|id| id.starts_with("blessed:chat@"))
                && st["code"]["operations"]["notify_reply"].is_object()
                && posted.status == 200
                && page.status == 200 && page.text.contains("id=\"chat-page\"")
                && files.status == 200 && files.body["files"].as_array().is_some_and(Vec::is_empty),
            format!("{st} / {posted} / {} / {files}", page.status),
        );
        Ok(())
    };
    usable(s, "before its repo is made", "m1")?;
    // a writer of its repo while code.storage is down fails as code.storage does
    let token = api.signed(&owner, "GET", &format!("/api/f/{name}/storage-token"), None)?;
    s.ok(
        "a writer of its repo then (a storage token) fails as code.storage does (502), and the chat is as it was",
        token.status == 502 && status(&name)["repo"] == "" && api.signed(&owner, "GET", &format!("/api/f/{name}/status"), None)?.status == 200,
        &token,
    );

    // ---- a restart of every object between the create and its seed
    s.reload()?;
    usable(s, "after a restart, its repo still not made", "m2")?;

    // ---- code.storage back: its alarm's passes make no repo (a chat has
    // none until its first file), and nothing of it reached code.storage
    s.fake.fail_all(false);
    poll_now(&name)?;
    let passed = s.eventually(wait, || api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "alarm" }))).is_ok_and(|r| r.body["pollAt"].as_i64() > Some(crate::api::now_ms())));
    let st = status(&name);
    s.ok(
        "code.storage back, its alarm's passes make no repo: a chat has none until its first file, and none of its own was ever asked of code.storage",
        passed && st["repo"] == "" && st["pins"] == json!({ "main": null, "live": null }) && s.fake.repo_url(&repo_name(&name, &st["npub"])).is_none(),
        &st,
    );
    // its first file makes its repo, lands its template first, and commits on top
    let wrote = api.signed(&owner, "POST", &format!("/api/f/{name}/files"), Some(&json!({ "message": "its first file", "files": [{ "path": "notes.md", "text": "a note\n" }] })))?;
    let st = status(&name);
    let repo = st["repo"].as_str().unwrap_or("").to_string();
    let manifest: Value = s.fake.file_at(&repo, "live", "fragment.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let said = api.signed(&owner, "GET", &format!("/api/f/{name}/channels/chat?after=0&limit=10"), None)?;
    s.ok(
        "its first file makes its repo (named for its life) and lands its template first: live at the template's one commit, installed from it, the file on main above it, the messages said before kept",
        wrote.status == 200
            && s.fake.repo_url(&repo_name(&name, &st["npub"])).as_deref() == Some(repo.as_str())
            && manifest == json!({ "template": "chat" })
            && s.fake.paths(&repo, "live") == ["fragment.json"]
            && s.fake.paths(&repo, "main") == ["fragment.json", "notes.md"]
            && st["code"]["sha"] == st["pins"]["live"]
            && said.body["records"].as_array().is_some_and(|r| r.len() == 2),
        format!("{wrote} {st} {manifest} {said}"),
    );
    // replay: another pass changes nothing
    let packs = s.fake.requests(&repo, "POST commit-pack");
    poll_now(&name)?;
    let again = s.eventually(wait, || api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "alarm" }))).is_ok_and(|r| r.body["pollAt"].as_i64() > Some(crate::api::now_ms())));
    s.ok(
        "the alarm's pass again commits nothing more: its pins and its one commit stay",
        again && status(&name)["pins"] == st["pins"] && s.fake.requests(&repo, "POST commit-pack") == packs,
        status(&name),
    );

    // ---- every blessed template makes no repo; a copied one makes its
    // repo and lands its template before answering
    let made: Vec<(String, Value)> = ["agent", "telegram", "skills", "brain", "sessions", "todo"]
        .into_iter()
        .map(|t| {
            let r = api.create_with(&owner, json!({ "label": s.name(&format!("seed-{t}")), "template": t }))?;
            s.owned(&r.body, &owner);
            let none = r.body["name"].as_str().is_some_and(|n| s.fake.repo_url(&repo_name(n, &r.body["npub"])).is_none());
            Ok((t.to_string(), json!({ "status": r.status, "repo": r.body["repo"], "none": none, "waited": timing_parts(&r.header("server-timing")) })))
        })
        .collect::<Result<_>>()?;
    let waited = |m: &Value, part: &str| m["waited"].as_array().is_some_and(|w| w.contains(&json!(part)));
    s.ok(
        "an agent's, a connector's, a skills fragment's, a brain's and a session archive's create make no repo (none asked of code.storage); a template app's still makes its repo and lands its template before answering",
        made.iter().all(|(t, m)| {
            m["status"] == 200
                && match t.as_str() {
                    "todo" => m["repo"].as_str().is_some_and(|r| !r.is_empty()) && waited(m, "repo") && waited(m, "seed"),
                    _ => m["repo"] == "" && m["none"] == true && !waited(m, "repo") && !waited(m, "seed"),
                }
        }),
        json!(made),
    );

    // ---- a writer as the create answers
    s.fake.set_latency(SLOW);
    let (raced, _) = chat(s, "seed-race")?;
    let token = api.signed(&owner, "GET", &format!("/api/f/{raced}/storage-token"), None)?;
    s.fake.set_latency(Duration::ZERO);
    let st = status(&raced);
    let repo = st["repo"].as_str().unwrap_or("").to_string();
    s.ok(
        "a writer as the create answers (a storage token) lands its template first: its token names the repo made once, with the template's one commit under it",
        token.status == 200 && !repo.is_empty() && token.body["repo"] == repo.as_str() && st["pins"]["live"].is_string()
            && s.fake.requests(&repo, "POST commit-pack") == 1 && s.paths(&repo, "main") == ["fragment.json"],
        format!("{token} {st}"),
    );

    // ---- a chat with a repo deleted, then the name made again: the repo
    // goes with its life (named by its key); the new life has none until
    // its first writer, which makes a fresh one of its own
    let label = s.name("seed-gone");
    let first = api.create_with(&owner, json!({ "label": label, "template": "chat", "title": "Seeded" }))?;
    let gone = first.body["name"].as_str().unwrap_or("").to_string();
    let kept = api.signed(&owner, "GET", &format!("/api/f/{gone}/storage-token"), None)?;
    let old_repo = status(&gone)["repo"].as_str().unwrap_or("").to_string();
    let deleted = api.signed(&owner, "DELETE", &format!("/api/f/{gone}"), None)?;
    let missing = api.status(&owner, &gone)?.status;
    let again = api.create_with(&owner, json!({ "name": gone, "template": "chat", "title": "Seeded again" }))?;
    s.owned(&again.body, &owner);
    let fresh = status(&gone)["repo"] == "";
    let token = api.signed(&owner, "GET", &format!("/api/f/{gone}/storage-token"), None)?;
    let st = status(&gone);
    let new_repo = st["repo"].as_str().unwrap_or("").to_string();
    let manifest: Value = s.fake.file_at(&new_repo, "main", "fragment.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    let (cleaned, last) = s.ended_cleaned(api, &gone);
    s.ok(
        "a chat with a repo deleted is gone at once (404), its repo deleted with it; the same name made again has no repo until its first writer, which lands its own template in a fresh repo of its own (named for its new life)",
        first.status == 200 && kept.status == 200 && deleted.status == 200 && missing == 404 && again.status == 200 && fresh && token.status == 200
            && st["pins"]["live"].is_string()
            && s.fake.repo_url(&repo_name(&gone, &again.body["npub"])).as_deref() == Some(new_repo.as_str())
            && !old_repo.is_empty() && new_repo != old_repo
            && manifest == json!({ "template": "chat" })
            && cleaned && s.fake.repo_deleted(&old_repo) && !s.fake.repo_deleted(&new_repo),
        format!("{deleted} {missing} {again} {token} {st} {manifest} / {last}"),
    );

    // ---- a delete as a writer's seed makes its repo, then the name made
    // again: that repo is the deleted life's alone (named by its key) and
    // goes with it (`ended.repo-of-no-life`); the new life makes its own
    let label = s.name("seed-gone-making");
    let first = api.create_with(&owner, json!({ "label": label, "template": "chat", "title": "Seeded" }))?;
    let gone = first.body["name"].as_str().unwrap_or("").to_string();
    let old_name = repo_name(&gone, &first.body["npub"]);
    s.fake.set_latency(SLOW);
    let (making, unrecorded, deleted, wrote) = std::thread::scope(|scope| {
        let writer = scope.spawn(|| api.signed(&owner, "GET", &format!("/api/f/{gone}/storage-token"), None));
        // its seed's repo made at code.storage, the seed's next call on its way
        let making = s.eventually(wait, || s.fake.repo_url(&old_name).is_some());
        let unrecorded = status(&gone)["repo"] == "";
        let deleted = api.signed(&owner, "DELETE", &format!("/api/f/{gone}"), None);
        let wrote = writer.join().expect("the writer's thread").map(|r| r.status).unwrap_or(0);
        (making, unrecorded, deleted, wrote)
    });
    s.fake.set_latency(Duration::ZERO);
    let deleted = deleted?;
    let missing = api.status(&owner, &gone)?.status;
    let again = api.create_with(&owner, json!({ "name": gone, "template": "chat", "title": "Seeded again" }))?;
    s.owned(&again.body, &owner);
    let token = api.signed(&owner, "GET", &format!("/api/f/{gone}/storage-token"), None)?;
    let st = status(&gone);
    let new_repo = st["repo"].as_str().unwrap_or("").to_string();
    s.ok(
        "a chat deleted as its first writer's seed makes its repo is gone at once (404), its writer answered 404; the same name made again lands its first writer's template in a fresh repo of its own",
        first.status == 200 && making && unrecorded && deleted.status == 200 && wrote == 404 && missing == 404 && again.status == 200 && token.status == 200
            && st["pins"]["live"].is_string() && s.fake.repo_url(&repo_name(&gone, &again.body["npub"])).as_deref() == Some(new_repo.as_str()),
        format!("{deleted} {wrote} {missing} {again} {st}"),
    );
    let (cleaned, last) = s.ended_cleaned(api, &gone);
    s.ok(
        "the repo its seed made as its life ended is deleted with that life (ended.repo-of-no-life); the new life's stays",
        cleaned && s.fake.repo_named_deleted(&old_name) && !s.fake.repo_deleted(&new_repo) && status(&gone)["repo"] == new_repo.as_str(),
        format!("{last} ({old_name})"),
    );

    unfinished_seeds(s, api, &owner, &session)?;
    Ok(())
}

/// Time to usable (the audit's move 5), printed for its PR's evidence: with
/// code.storage 150 ms a call, a new chat's, agent's and connector's create
/// answered, and what code.storage was asked about its repo within 10 s of
/// it (its alarm, due at once, included). Measured, not checked.
fn measure(s: &Suite, api: &Api, owner: &crate::Keys) -> Result<()> {
    s.fake.set_latency(Duration::from_millis(150));
    for t in ["chat", "agent", "telegram"] {
        let t0 = std::time::Instant::now();
        let r = api.create_with(owner, json!({ "label": s.name(&format!("measure-{t}")), "template": t, "title": "Measured" }))?;
        let answered = t0.elapsed().as_millis();
        s.owned(&r.body, owner);
        let name = r.body["name"].as_str().unwrap_or("").to_string();
        std::thread::sleep(Duration::from_secs(10));
        let repo = fragment_core::codestorage::repo_name("", &name, r.body["npub"].as_str().unwrap_or_default()).unwrap_or_default();
        let made = s.fake.repo_url(&repo);
        println!(
            "measure {t}: create {} in {answered} ms (server-timing {}); its repo {}; code.storage requests about it within 10 s: {} (and 1 to make it, when made)",
            r.status,
            r.header("server-timing"),
            made.as_deref().unwrap_or("none"),
            s.fake.repo_requests(&repo)
        );
    }
    s.fake.set_latency(Duration::ZERO);
    Ok(())
}

/// The seed's boundaries, its first writer's: its repo made and its first
/// commit failed, its first commit in flight, and its deploy in flight
/// when its life ends. Each is watched from the fake's side (its repos, its
/// requests, its branches), so no other request of the test's reaches the
/// chat before the step it checks.
fn unfinished_seeds(s: &mut Suite, api: &Api, owner: &crate::Keys, session: &str) -> Result<()> {
    let wait = Duration::from_secs(30);
    let status = |name: &str| api.status(owner, name).map(|r| r.body).unwrap_or(Value::Null);
    // its life's repo at code.storage, by the name its key gives it
    let repo_url = |s: &Suite, name: &str| {
        let life = status(name)["npub"].as_str().unwrap_or_default().to_string();
        s.fake.repo_url(&fragment_core::codestorage::repo_name("", name, &life).unwrap_or_default())
    };
    let poll_now = |name: &str| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "poll-now" })));
    let events = |name: &str, kind: &str| -> Vec<i64> {
        let r = api.signed(owner, "GET", &format!("/api/f/{name}/events?tail=200"), None);
        r.map(|r| r.body["events"].as_array().into_iter().flatten().filter(|e| e["kind"] == kind).filter_map(|e| e["id"].as_i64()).collect()).unwrap_or_default()
    };
    let chat = |s: &Suite, label: &str, title: &str| -> Result<String> {
        let r = api.create_with(owner, json!({ "label": s.name(label), "template": "chat", "title": title }))?;
        anyhow::ensure!(r.status == 200, "a chat: {r}");
        s.owned(&r.body, owner);
        Ok(r.body["name"].as_str().unwrap_or("").to_string())
    };
    let manifest_at = |s: &Suite, repo: &str| -> Value { s.file_at(repo, "main", "fragment.json").and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null) };

    // ---- its first writer's repo made and the answer lost on the way
    // back, behind a busy org's newer repos: that writer fails, and the
    // next one's create of that name is a 409, finds the repo by its name
    // (its life's alone), past the list's first page, and lands its
    // template there
    s.fake.lose_repo_create_answer(150);
    let lost = chat(s, "seed-lost", "Lost")?;
    let failed = api.signed(owner, "GET", &format!("/api/f/{lost}/storage-token"), None)?;
    let made = repo_url(s, &lost).is_some() && status(&lost)["repo"] == "";
    let token = api.signed(owner, "GET", &format!("/api/f/{lost}/storage-token"), None)?;
    let url = repo_url(s, &lost).unwrap_or_default();
    s.ok(
        "its first writer's repo made and the answer lost, behind 150 newer repos: that writer fails (5xx); the next finds that repo by its name, past the list's first page, and lands its template there",
        failed.status >= 500 && made && token.status == 200 && status(&lost)["pins"]["live"].is_string() && status(&lost)["repo"] == url.as_str() && manifest_at(s, &url) == json!({ "template": "chat" }),
        format!("{failed} / {token} / {}", status(&lost)),
    );

    // ---- its repo made, its first commit failed (Alex, #1042: 1 and 3)
    s.fake.fail_commit_packs(true);
    let half = match chat(s, "seed-half", "Half") {
        Ok(n) => n,
        Err(e) => {
            s.fake.fail_commit_packs(false);
            return Err(e);
        }
    };
    // a copied template's first commit failed too: it has no manifest to
    // give a client from before the face (only a blessed one's is the
    // release's, its first commit's to be)
    let copied = api.create_with(owner, json!({ "label": s.name("seed-half-todo"), "template": "todo" }))?;
    s.owned(&copied.body, owner);
    let copied_name = copied.body["name"].as_str().unwrap_or("").to_string();
    let none = api.signed(owner, "GET", &format!("/api/f/{copied_name}/manifest"), None)?;
    let pending = api.signed(owner, "GET", &format!("/api/f/{half}/manifest"), None)?;
    s.ok(
        "while their first commits fail, a copied template's GET manifest is 404, and a blessed one's answers the manifest its first commit will hold, with its title",
        copied.status == 200 && none.status == 404 && pending.status == 200 && pending.body["template"] == "chat" && pending.body["meta"]["title"] == "Half",
        format!("{copied} / {none} / {pending}"),
    );
    // its first writer makes its repo; its commit fails
    let first = api.signed(owner, "GET", &format!("/api/f/{half}/storage-token"), None)?;
    let failed = first.status == 502 && repo_url(s, &half).is_some_and(|url| s.fake.requests(&url, "POST commit-pack") >= 1);
    let url = repo_url(s, &half).unwrap_or_default();
    // then code.storage down altogether: the first request of the chat since
    s.fake.fail_all(true);
    let st = status(&half);
    let cookie = format!("fragment_site={}", site_cookie(api, session, &half)?);
    let page = api.page(&half, "", Some(&cookie))?;
    let posted = api.signed(owner, "POST", &format!("/api/f/{half}/channels/chat"), Some(&json!({ "id": "h1", "body": { "text": "said with its repo made, its template not" } })))?;
    s.fake.fail_all(false);
    s.ok(
        "its repo made and its first commit failed, then code.storage down: the chat still serves its template from the release, its status names its repo and no pins, and a message is posted",
        failed && page.status == 200 && page.text.contains("id=\"chat-page\"") && st["repo"] == url.as_str() && st["pins"] == json!({ "main": null, "live": null }) && posted.status == 200,
        format!("{st} / {} / {posted}", page.status),
    );
    // its writers, commits still refused: none goes ahead of its template
    let token = api.signed(owner, "GET", &format!("/api/f/{half}/storage-token"), None)?;
    let deploy = api.signed(owner, "POST", &format!("/api/f/{half}/deploy"), Some(&json!({})))?;
    let written = json!({ "template": "chat", "meta": { "title": "Written" } });
    let write = |key: &str| {
        let text = format!("{}\n", serde_json::to_string_pretty(&written).expect("a manifest"));
        api.signed(owner, "POST", &format!("/api/f/{half}/files"), Some(&json!({ "files": [{ "path": "fragment.json", "text": text }], "key": key })))
    };
    let early = write("half-early")?;
    s.ok(
        "its repo made, its template not landed: a storage token, a deploy and a manifest write each fail as code.storage fails its commits (502), none minted, deployed (no \"nothing to deploy\") or committed",
        [&token, &deploy, &early].iter().all(|r| r.status == 502) && s.head(&url, "main").is_none() && events(&half, "storage-token.minted").is_empty(),
        format!("{token} / {deploy} / {early}"),
    );
    // commits back: the first writer lands the template, then its own write on top
    s.fake.fail_commit_packs(false);
    let late = write("half-late")?;
    let main_after = manifest_at(s, &url);
    poll_now(&half)?;
    let settled = s.eventually(wait, || api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": half, "op": "alarm" }))).is_ok_and(|r| r.body["pollAt"].as_i64() > Some(crate::api::now_ms())));
    let token = api.signed(owner, "GET", &format!("/api/f/{half}/storage-token"), None)?;
    let (landed, minted) = (events(&half, "template"), events(&half, "storage-token.minted"));
    s.ok(
        "commits back, a manifest write lands its template first and itself on top, which no later pass overwrites; a storage token then is minted after its template",
        late.status == 200 && main_after == written && settled && manifest_at(s, &url) == written
            && landed.len() == 1 && token.status == 200 && minted.first().is_some_and(|m| landed[0] < *m),
        format!("{late} / {main_after} / {} / {token} / {landed:?} {minted:?}", manifest_at(s, &url)),
    );

    // ---- a second writer while the first's commit is in flight, its repo
    // made (Alex, #1042: 1)
    s.fake.set_latency(SLOW);
    let flight = chat(s, "seed-flight", "Flight")?;
    let (first, token, committing) = std::thread::scope(|scope| {
        let first = scope.spawn(|| api.signed(owner, "GET", &format!("/api/f/{flight}/storage-token"), None));
        // its seed read main in the repo it made: its commit is on its way
        let committing = s.eventually(wait, || repo_url(s, &flight).is_some_and(|url| s.fake.requests(&url, "GET branch") >= 1));
        let token = api.signed(owner, "GET", &format!("/api/f/{flight}/storage-token"), None);
        (first.join().expect("the first writer's thread"), token, committing)
    });
    let (first, token) = (first?, token?);
    s.fake.set_latency(Duration::ZERO);
    let (landed, minted) = (events(&flight, "template"), events(&flight, "storage-token.minted"));
    s.ok(
        "a second storage token asked once its repo is made and the first's commit is in flight waits for its template: both minted after it, on its one commit",
        committing && first.status == 200 && token.status == 200 && landed.len() == 1 && minted.len() == 2 && minted.iter().all(|m| landed[0] < *m)
            && repo_url(s, &flight).is_some_and(|url| s.fake.paths(&url, "main") == ["fragment.json"] && s.fake.requests(&url, "POST commit-pack") == 1),
        format!("{first} {token} {landed:?} {minted:?}"),
    );

    // ---- its life ends while its deploy's first live refresh is in
    // flight, the name made again (Alex, #1042: 2, at b6472432 and
    // 6e9635a3): that refresh lists live's files, writes live's pin and
    // tree, and the install reads its manifest
    let label = s.name("seed-deploy-gone");
    let first = api.create_with(owner, json!({ "label": label, "template": "chat", "title": "Seeded" }))?;
    let gone = first.body["name"].as_str().unwrap_or("").to_string();
    s.fake.set_latency(DEPLOY_SLOW);
    let (deploying, deleted, read, wrote) = std::thread::scope(|scope| {
        // its first writer's seed, whose answer is the life's end (404)
        let writer = scope.spawn(|| api.signed(owner, "GET", &format!("/api/f/{gone}/storage-token"), None));
        // its deploy made live, and its refresh listed live's files: its
        // next read of the manifest is on its way
        let live_made = s.eventually(wait, || repo_url(s, &gone).is_some_and(|url| s.fake.branch(&url, "live").is_some()));
        let url = repo_url(s, &gone).unwrap_or_default();
        let listed = s.fake.requests(&url, "GET files/metadata");
        let deploying = live_made && s.eventually(wait, || s.fake.requests(&url, "GET files/metadata") > listed);
        let reads = s.fake.requests(&url, "GET file");
        let deleted = api.signed(owner, "DELETE", &format!("/api/f/{gone}"), None);
        // that read answered after the delete: whatever its refresh writes
        // next (live's pin and tree) it has written before the name is made again
        let read = s.eventually(wait, || s.fake.requests(&url, "GET file") > reads);
        let wrote = writer.join().expect("the writer's thread").map(|r| r.status).unwrap_or(0);
        (deploying, deleted, read, wrote)
    });
    let (deploying, deleted, read, wrote) = (deploying, deleted?, read, wrote);
    // (a stale live pin left in the next life broke its create: it never answered)
    let again = api.create_with(owner, json!({ "name": gone, "template": "chat", "title": "Seeded after its deploy" }));
    let again = match again {
        Ok(r) => {
            s.owned(&r.body, owner);
            r.status.to_string()
        }
        Err(e) => format!("{e:#}"),
    };
    s.fake.set_latency(Duration::ZERO);
    // its first writer lands its own template
    let healer = api.signed(owner, "GET", &format!("/api/f/{gone}/storage-token"), None)?;
    let st = status(&gone);
    let healed = healer.status == 200 && st["repo"].as_str().is_some_and(|r| !r.is_empty()) && st["pins"]["live"].is_string() && st["pins"]["main"] == st["pins"]["live"];
    let manifest = manifest_at(s, st["repo"].as_str().unwrap_or(""));
    s.ok(
        "a chat deleted while its first writer's deploy's live refresh is in flight, the name made again: the delete waits for that step, the old writer is answered 404 and its seed writes nothing into the new life, which is made (no stale pin) and whose first writer lands its own template on main",
        first.status == 200 && deploying && deleted.status == 200 && read && wrote == 404 && again == "200" && healed
            && manifest == json!({ "template": "chat" }) && events(&gone, "template").len() == 1,
        format!("{deleted} {again} {st} {manifest}"),
    );
    // ---- a deleted chat's name made again by its owner, its template's
    // commit failing (#1072, when the new life found the deleted one's repo
    // with its live): its first writer (a refresh) makes a fresh repo of its
    // own and fails as that commit does, and pins no live; with commits
    // back, its next writer lands its own, and the deleted life's repo, its
    // live with it, is deleted
    let kept = chat(s, "seed-kept", "The first life")?;
    let first_landed = api.signed(owner, "GET", &format!("/api/f/{kept}/storage-token"), None)?.status == 200 && status(&kept)["pins"]["live"].is_string();
    let old_live = status(&kept)["pins"]["live"].as_str().unwrap_or("").to_string();
    let url = repo_url(s, &kept).unwrap_or_default();
    let deleted = api.signed(owner, "DELETE", &format!("/api/f/{kept}"), None)?;
    s.fake.fail_commit_packs(true);
    let again = api.create_with(owner, json!({ "name": kept, "template": "chat", "title": "The second life" }));
    let again = match again {
        Ok(r) => r,
        Err(e) => {
            s.fake.fail_commit_packs(false);
            return Err(e);
        }
    };
    s.owned(&again.body, owner);
    let refreshed = api.signed(owner, "POST", &format!("/api/f/{kept}/refresh"), Some(&json!({})))?;
    // its writer made a repo of its own, and its commit was refused
    let new_url = repo_url(s, &kept).unwrap_or_default();
    let tried = !new_url.is_empty() && new_url != url && s.fake.requests(&new_url, "POST commit-pack") >= 1;
    poll_now(&kept)?;
    let pending_st = status(&kept);
    let landed_while_down = events(&kept, "template");
    s.fake.fail_commit_packs(false);
    s.ok(
        "a deleted chat's name made again by its owner, its template's commit refused: its first writer (a refresh) made a fresh repo of its own, not the deleted life's, and fails as that commit does (502); nothing (its alarm's pass neither) pins a live or lands its template",
        first_landed && deleted.status == 200 && again.status == 200 && tried && refreshed.status == 502
            && pending_st["repo"] == new_url.as_str() && pending_st["pins"]["live"].is_null() && landed_while_down.is_empty(),
        format!("{refreshed} / {pending_st} / {landed_while_down:?}"),
    );
    let healer = api.signed(owner, "GET", &format!("/api/f/{kept}/storage-token"), None)?;
    let st = status(&kept);
    let healed = healer.status == 200 && st["pins"]["live"].as_str().is_some_and(|live| live != old_live) && st["pins"]["main"] == st["pins"]["live"] && st["code"]["sha"] == st["pins"]["live"];
    let (cleaned, last) = s.ended_cleaned(api, &kept);
    s.ok(
        "commits back, its next writer lands its own template in its own repo: committed and deployed in this life, installed from its live; the deleted life's repo, with its live, is deleted",
        healed && manifest_at(s, &new_url) == json!({ "template": "chat" }) && events(&kept, "template").len() == 1
            && cleaned && s.fake.repo_deleted(&url) && !s.fake.repo_deleted(&new_url),
        format!("{st} {} / {last}", manifest_at(s, &new_url)),
    );
    pending_install_held(s, api, owner)
}

/// A chat's create installs its template from the release (plane.rs
/// `install_pending`) holding the plane's lock, as every install does
/// (Codex, #1042 at cd21e345). Its install held where its release's reads
/// are (`hold-install`): a delete, and the name made again as an app,
/// waits for it, never landing its own life to have the chat's install
/// written over it; and a writer's seed, its install from live, comes after
/// it, never overwritten by it. Each sequence's other side is let run for
/// `LOCKED` before the hold is let go: with the lock it cannot finish.
fn pending_install_held(s: &mut Suite, api: &Api, owner: &crate::Keys) -> Result<()> {
    const LOCKED: Duration = Duration::from_secs(5);
    let wait = Duration::from_secs(30);
    let lever = |name: &str, on: Option<bool>| -> Value {
        let mut body = json!({ "fragment": name, "op": "hold-install" });
        if let Some(on) = on {
            body["on"] = json!(on);
        }
        api.unsigned("POST", "/api/test/fragment", Some(&body)).map(|r| r.body).unwrap_or(Value::Null)
    };
    let status = |name: &str| api.status(owner, name).map(|r| r.body).unwrap_or(Value::Null);
    let events = |name: &str, kind: &str| -> usize {
        let r = api.signed(owner, "GET", &format!("/api/f/{name}/events?tail=200"), None);
        r.map(|r| r.body["events"].as_array().into_iter().flatten().filter(|e| e["kind"] == kind).count()).unwrap_or(0)
    };

    // ---- held, its life deleted and the name made again as an app
    let gone = s.named(api, owner, "seed-install-gone")?;
    lever(&gone, Some(true));
    let (made, others, ran, held) = std::thread::scope(|scope| {
        let made = scope.spawn(|| api.create_with(owner, json!({ "name": gone, "template": "chat", "title": "Held install" })));
        let held = s.eventually(wait, || lever(&gone, None)["waiting"] == true);
        let others = scope.spawn(|| -> Result<(u16, u16)> {
            let deleted = api.signed(owner, "DELETE", &format!("/api/f/{gone}"), None)?.status;
            let again = api.create_with(owner, json!({ "name": gone, "template": "todo" }))?.status;
            Ok((deleted, again))
        });
        // with the lock, the delete waits for the install: they cannot end
        let ran = s.eventually(LOCKED, || others.is_finished());
        lever(&gone, Some(false));
        (made.join().expect("the create's thread"), others.join().expect("the delete's thread"), ran, held)
    });
    let made = made?;
    let (deleted, again) = others?;
    if again == 200 {
        s.owned(&json!({ "name": gone }), owner);
    }
    let landed = s.eventually(wait, || events(&gone, "template") >= 1);
    let st = status(&gone);
    s.ok(
        "a chat's create, its install from the release held, the name deleted and made again as an app: the delete waits for the install, the app's life lands its own template, and nothing of the chat is installed in it",
        held && !ran && made.status == 200 && deleted == 200 && again == 200 && landed
            && st["code"]["id"].as_str().is_some_and(|id| !id.starts_with("blessed:")) && st["code"]["sha"] == st["pins"]["live"] && st["kind"] == "app",
        format!("held {held} ran {ran} create {} delete {deleted} again {again} landed {landed} {st}", made.status),
    );

    // ---- held, a writer's seed beside it
    let beside = s.named(api, owner, "seed-install-beside")?;
    lever(&beside, Some(true));
    let (made, token, ran, held) = std::thread::scope(|scope| {
        let made = scope.spawn(|| api.create_with(owner, json!({ "name": beside, "template": "chat", "title": "Held beside" })));
        let held = s.eventually(wait, || lever(&beside, None)["waiting"] == true);
        let token = scope.spawn(|| api.signed(owner, "GET", &format!("/api/f/{beside}/storage-token"), None));
        // with the lock, the seed's commit and install wait for it
        let ran = s.eventually(LOCKED, || token.is_finished());
        lever(&beside, Some(false));
        (made.join().expect("the create's thread"), token.join().expect("the token's thread"), ran, held)
    });
    let made = made?;
    s.owned(&made.body, owner);
    let token = token?;
    let st = status(&beside);
    s.ok(
        "a chat's create, its install from the release held, a writer's seed beside it: the seed waits, then installs live over it, never under it (its code is live's)",
        held && !ran && made.status == 200 && token.status == 200
            && st["pins"]["live"].is_string() && st["code"]["sha"] == st["pins"]["live"] && st["code"]["id"].as_str().is_some_and(|id| id.starts_with("blessed:chat@")),
        format!("held {held} ran {ran} create {} {token} {st}", made.status),
    );
    Ok(())
}
