//! One person's linked Signal device on workerd. Only the phone and the
//! container port are scripted. Calls go through the release's own Wasm,
//! SignalEgress, SignalReader, private fragment, inbox and Workflows.
use std::{fs, path::Path, time::Duration};

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use super::{brain, computers::cron_now, connections::shell_with, jobs, shell::shell, wipe};
use crate::api::{url_enc, Api, Reply};
use crate::{Keys, Need, Shape, Suite};

const WAIT: Duration = Duration::from_secs(45);
const CHAT: &str = "group:orchard";
const TEXT: &str = "The apricots are ripe";

/// Only this boot's local config changes. Fleet::configure writes the
/// ordinary entry point again on the next boot.
pub(crate) fn configure(project: &Path) -> Result<()> {
    let path = fragment_devstack::local_config(project);
    let mut config: Value = serde_json::from_slice(&fs::read(&path)?)?;
    config["main"] = json!("phone.mjs");
    config["vars"]["FRAGMENT_SIGNAL_READER"] = json!("on");
    fs::copy(fragment_devstack::repo_root().join("crates/e2e/fixtures/signal-reader.mjs"), project.join("phone.mjs"))?;
    fs::write(path, serde_json::to_vec(&config)?)?;
    Ok(())
}

pub fn signal_reader(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("signal-reader", &[Need::Workerd, Need::Node, Need::Fakes, Need::Levers, Need::Operator, Need::Deployment]) {
        return Ok(());
    }
    let owner = api.person()?;
    let session = api.sign_in(&Api::email_of(&owner))?;
    let providers = shell_with(api, &session, "GET", "/api/connections", None)?;
    let state = shell_with(api, &session, "GET", "/api/signal/state", None)?;
    s.ok("an unconfigured deployment advertises no Signal reader and has no state route",
        providers.status == 200 && providers.body.get("signalReader").is_none() && state.status == 404, state.status);

    s.stop()?;
    s.shape = Shape::Signal;
    let started = s.start(false);
    s.shape = Shape::Plain;
    let api = started?;
    let result = linked(s, &api, &owner, &session);
    s.stop()?;
    s.start(false)?;
    result
}

struct Device<'a> {
    api: &'a Api,
    session: &'a str,
    person: &'a str,
}

impl Device<'_> {
    fn state(&self) -> Result<Reply> {
        shell_with(self.api, self.session, "GET", "/api/signal/state", None)
    }

    fn post(&self, action: &str, body: Value) -> Result<Reply> {
        shell_with(self.api, self.session, "POST", &format!("/api/signal/{action}"), Some(&body))
    }

    fn phone(&self, action: &str, input: Value) -> Result<Reply> {
        self.api.unsigned("POST", "/api/test/signal", Some(&json!({ "person": self.person, "action": action, "input": input })))
    }

    fn pair(&self, s: &mut Suite) -> Result<()> {
        let start = self.post("start", json!({}))?;
        ensure!(start.status == 200, "start the reader: {start}");
        let offered = s.eventually(WAIT, || self.state().is_ok_and(|r| r.body["offer"]["state"] == "qr"));
        let qr = self.state()?;
        ensure!(offered && qr.body["offer"]["qr"]["dark"] == "1001", "waiting for QR: {qr}");
        let link = self.phone("link-offer", json!({"state":"linked","account":"phone","accountHint":"4567"}))?;
        ensure!(link.status == 200, "scan: {link}");
        let dir = self.phone("directory", json!({"chats":[
            {"chatId":CHAT,"name":"Orchard","kind":"group","memberCount":3},
            {"chatId":"dm:b","name":"Bob","kind":"dm"}
        ]}))?;
        let save = self.phone("save", json!("device data"))?;
        let state = self.post("refresh", json!({}))?;
        s.ok("pairing discovers conversations but creates no archive and exposes no account identifier",
            dir.status == 200 && save.status == 200 && state.status == 200 && state.body["offer"]["state"] == "linked"
            && state.body["offer"].get("account").is_none() && state.body["accountHint"] == "4567" && state.body["fragment"].is_null()
            && state.body["chats"].as_array().is_some_and(|c| c.len() == 2 && c.iter().all(|v| v["optedIn"] == false)), &state);
        Ok(())
    }
}

fn linked(s: &mut Suite, api: &Api, owner: &Keys, session: &str) -> Result<()> {
    let person = api.identity(owner)?;
    let device = Device { api, person: &person, session };
    let (agent, _) = api.own_agent(owner)?;
    let providers = shell_with(api, session, "GET", "/api/connections", None)?;
    let state = device.state()?;
    ensure!(providers.body["signalReader"] == true && state.status == 200, "reader advertised and available: {state}");
    let anonymous = api.unsigned("GET", "/api/signal/state", None)?;
    let key = api.signed(owner, "POST", "/api/signal/start", Some(&json!({})))?;
    let delegated = api.signed(&agent, "GET", &format!("/api/signal/state?for={person}"), None)?;
    let own = api.signed(&agent, "GET", "/api/signal/state", None)?;
    let cross = shell(api, session, "POST", "/api/signal/start", Some(&json!({})), &[("origin", "https://elsewhere.example".into())])?;
    let guest = api.person()?;
    let guest_id = api.identity(&guest)?;
    let plan = api.signed(&s.operator, "POST", &format!("/api/ledger/{guest_id}/plan"), Some(&json!({"id":"signal-guest","plan":"guest"})))?;
    ensure!(plan.status == 200, "guest plan: {plan}");
    let guest_session = api.sign_in(&Api::email_of(&guest))?;
    let refused = shell_with(api, &guest_session, "POST", "/api/signal/start", Some(&json!({})))?;
    s.ok("only a non-guest shell session manages Signal, never anonymous, NIP-98, agent, delegated or cross-origin calls",
        anonymous.status == 401 && key.status == 403 && own.status == 403 && matches!(delegated.status, 400 | 403)
        && cross.status == 401 && refused.status == 403, format!("{anonymous} {key} {own} {delegated} {cross} {refused}"));

    device.pair(s)?;
    let other = api.person()?;
    let other_session = api.sign_in(&Api::email_of(&other))?;
    let empty = shell_with(api, &other_session, "GET", "/api/signal/state", None)?;
    let foreign = shell_with(api, &other_session, "POST", "/api/signal/chat", Some(&json!({"chatId":CHAT,"optedIn":true})))?;
    let targeted = shell_with(api, &other_session, "POST", "/api/signal/unlink", Some(&json!({"person":person})))?;
    s.ok("another person can see only their own empty reader, cannot opt in here or name this person",
        empty.status == 200 && empty.body["offer"].is_null() && empty.body["chats"] == json!([]) && foreign.status == 409
        && targeted.status == 400 && device.state()?.body["offer"]["state"] == "linked", format!("{empty} {foreign} {targeted}"));

    let share = json!({"chatId":CHAT,"optedIn":true});
    let first = device.post("chat", share.clone())?;
    ensure!(first.status == 200, "first opt-in provisions the archive: {first}");
    let name = first.body["fragment"].as_str().context("first opt-in returned an archive")?;
    let survey = device.phone("survey", Value::Null)?;
    let epoch = survey.body["chats"][0]["epoch"].as_u64().context("allowed epoch")?;
    let status = api.status(owner, name)?;
    let mine = s.eventually(WAIT, || api.signed(owner, "GET", "/api/fragments", None).is_ok_and(|r|
        r.body["fragments"].as_array().is_some_and(|rows| rows.iter().any(|f| f["name"] == name && f["onlyYou"] == true))));
    let code = api.signed(owner, "GET", &format!("/api/f/{name}/file?path=app.mjs"), None)?;
    let template = fragment_templates::CATALOG.into_iter().find(|t| t.name == "signal-chute")
        .and_then(|t| t.file("app.mjs")).context("Signal template code")?;
    s.ok("first opt-in pins the private signal-chute for only its owner and allows just that chat",
        mine && status.body["owner"] == person && status.body["visibility"] == "members" && status.body["pins"]["live"].is_string()
        && status.body["pins"]["live"] == status.body["code"]["sha"] && status.body["pins"]["main"] == status.body["pins"]["live"]
        && code.status == 200 && fragment_core::blob::sha256_hex(&code.bytes) == template.sha256
        && survey.body["chats"] == json!([{"chatId":CHAT,"epoch":epoch}]), format!("{status} {survey} code {}", code.status));

    let invoke = |op: &str, input: Value| api.signed(&agent, "POST", &format!("/api/f/{name}/ops/{op}?for={person}"),
        Some(&json!({"id":format!("agent-{op}"),"input":input})));
    for (op, input) in [
        ("bridge_ingest_events", json!({"events":[{"chatId":CHAT,"epoch":epoch}]})),
        ("record_brain_sync", json!({"brain":"test--abcd","wiki":"garden","synced":[]})),
    ] {
        let denied = invoke(op, input)?;
        s.ok(&format!("a delegated editor cannot call {op} as the archive's own job"),
            denied.status == 422 && denied.message().contains("own job"), &denied);
    }

    let event = json!({"kind":"message","chatId":CHAT,"epoch":epoch,"msgId":"one","senderId":"a","senderName":"Alice",
        "tsMs":1767225600000_i64,"body":TEXT,"attachments":[{"id":"note","filename":"note.txt","contentType":"text/plain","sizeBytes":3,"totalChunks":1}]});
    let send = |event: &Value| device.phone("events", json!({"events":[event]}));
    let unsigned = api.unsigned("POST", &format!("/api/f/{name}/inbox"), Some(&json!({"source":"signal","payload":event})))?;
    s.ok("the archive rejects unsigned inbox messages", unsigned.status == 403 && jobs::records(api, owner, name, "inbox").is_empty(), &unsigned);
    let sent = send(&event)?;
    ensure!(sent.status == 200, "reader delivery: {sent}");
    let intake = || jobs::runs(api, owner, name, "&op=intake");
    let received = |n| s.eventually(WAIT, || intake().iter().filter(|r| r["status"] == "succeeded").count() >= n);
    ensure!(received(1), "message intake: {:?}", intake());
    let chunk = send(&json!({"kind":"attachment_chunk","chatId":CHAT,"epoch":epoch,"attachmentId":"note","chunkIndex":0,"totalChunks":1,"dataB64":"YWJj"}))?;
    ensure!(chunk.status == 200 && received(2), "attachment intake: {chunk} {:?}", intake());
    let records = jobs::records(api, owner, name, "inbox");
    let payload = &records.first().context("sealed inbox record")?["body"]["payload"];
    s.ok("only sealed content reaches the HMAC inbox and its channel jobs succeed",
        records.len() == 2 && payload["epoch"] == epoch && payload["data"].is_string() && payload["iv"].is_array()
        && !json!(records).to_string().contains(TEXT) && intake().iter().all(|r| r["via"] == "channel"), records.len());
    for (op, input, pointer, expected) in [
        ("list_chats", json!({}), "/chats/0/messageCount", json!(1)),
        ("read_chat", json!({"chatId":CHAT}), "/messages/0/body", json!(TEXT)),
        ("search", json!({"q":"apricots"}), "/hits/0/body", json!(TEXT)),
        ("read_attachment", json!({"attachmentId":"note"}), "/dataB64", json!("YWJj")),
    ] {
        let mine = api.op(owner, name, op, op, input.clone())?;
        let theirs = invoke(op, input)?;
        s.ok(&format!("owner and delegated agent read {op}"), [&mine, &theirs].iter().all(|r|
            r.status == 200 && r.body["result"].pointer(pointer) == Some(&expected)), format!("{mine} {theirs}"));
    }

    sync(s, &device, owner, name)?;
    let wider = api.share(name, &api.identity(&other)?, "viewer")?;
    ensure!(wider.status == 200, "widen the archive: {wider}");
    let blocked = device.post("chat", share.clone())?;
    let stopped = send(&event)?;
    s.ok("widening the archive fences control and inbox delivery", blocked.status == 409 && stopped.status == 409
        && jobs::records(api, owner, name, "inbox").len() == 2, format!("{blocked} {stopped}"));
    let removed = api.signed(owner, "DELETE", &format!("/api/f/{name}/members/{}", api.identity(&other)?), None)?;
    ensure!(removed.status == 200, "remove guest: {removed}");

    let unshare = device.post("chat", json!({"chatId":CHAT,"optedIn":false}))?;
    let before = api.op(owner, name, "owner_state", "before", json!({}))?;
    s.ok("unsharing asks first, keeping the archive intact", unshare.body["confirm"] == true
        && before.body["result"]["summary"]["totalMessages"] == 1, &unshare);
    let purge = device.post("chat", json!({"chatId":CHAT,"optedIn":false,"confirm":true}))?;
    let after = api.op(owner, name, "owner_state", "after", json!({}))?;
    let summary = &after.body["result"]["summary"];
    s.ok("confirmation erases messages and attachments, advancing the epoch", purge.status == 200 && summary["totalMessages"] == 0
        && summary["totalAttachments"] == 0 && after.body["result"]["chats"][0]["epoch"].as_u64() > Some(epoch), &after);
    let again = device.post("chat", share)?;
    let replay = device.phone("replay", payload.clone())?;
    let ignored = s.eventually(WAIT, || {
        let runs = intake();
        runs.len() == 3 && runs[0]["id"].as_i64().is_some_and(|id|
            jobs::run(api, owner, name, id).is_ok_and(|r| r.body["output"]["ignored"] == "conversation no longer shared"))
    });
    let read = api.op(owner, name, "read_chat", "empty", json!({"chatId":CHAT}))?;
    s.ok("even after re-sharing, the signed old ciphertext is ignored by the new epoch", again.status == 200 && replay.status == 200
        && ignored && read.body["result"]["messages"] == json!([]), format!("{again} {replay} {read} {:?}", intake()));

    let unlink = device.post("unlink", json!({}))?;
    let grants = api.signed(owner, "GET", &format!("/api/f/{name}/grants"), None)?;
    s.ok("unlink revokes the archive's Brain grant", grants.status == 200 && grants.body["grants"] == json!([]), &grants);
    let wiped = api.op(owner, name, "owner_state", "gone", json!({}))?;
    let survey = device.phone("survey", Value::Null)?;
    s.ok("unlink disconnects the phone, deletes the save and empties the archive", unlink.status == 200 && unlink.body["fragment"].is_null()
        && unlink.body["chats"] == json!([]) && unlink.body["offer"].is_null() && wiped.body["result"]["chats"] == json!([])
        && wiped.body["result"]["config"]["brain"].is_null() && survey.body["saves"] == 0 && survey.body["running"] == false, format!("{unlink} {wiped} {survey}"));
    device.pair(s)?;
    let next = device.post("chat", json!({"chatId":CHAT,"optedIn":true}))?;
    let changed = next.body["fragment"].as_str().context("relinked archive")?;
    let write = api.signed(owner, "POST", &format!("/api/f/{changed}/files"),
        Some(&json!({"files":[{"path":"app.mjs","text":format!("{}\n// changed",code.text)}]})))?;
    let deploy = api.signed(owner, "POST", &format!("/api/f/{changed}/deploy"), Some(&json!({})))?;
    ensure!(write.status == 200 && deploy.status == 200 && api.status(owner, changed)?.body["pins"]["live"] == write.body["commit"],
        "change live code: {write} {deploy}");
    let blocked = device.post("chat", json!({"chatId":CHAT,"optedIn":false}))?;
    let stopped = send(&event)?;
    s.ok("a new live commit fences reader control and delivery even on a private archive",
        blocked.status == 409 && stopped.status == 409 && jobs::records(api, owner, changed, "inbox").is_empty(), format!("{blocked} {stopped}"));

    let unlink = device.post("unlink", json!({}))?;
    let untouched = api.op(owner, changed, "owner_state", "untouched", json!({}))?;
    s.ok("unlink warns and clears the binding without executing a changed archive's wipe",
        unlink.status == 200 && unlink.body["fragment"].is_null() && unlink.body["chats"] == json!([])
        && unlink.body["warning"].as_str().is_some_and(|w| w.contains(changed))
        && untouched.body["result"]["chats"][0]["chatId"] == CHAT, format!("{unlink} {untouched}"));

    device.pair(s)?;
    let next = device.post("chat", json!({"chatId":CHAT,"optedIn":true}))?;
    let gone = next.body["fragment"].as_str().context("archive to delete")?;
    let deleted = api.signed(owner, "DELETE", &format!("/api/f/{gone}"), None)?;
    ensure!(deleted.status == 200, "delete archive: {deleted}");
    let unlink = device.post("unlink", json!({}))?;
    s.ok("unlink releases a deleted archive", unlink.status == 200 && unlink.body["fragment"].is_null()
        && unlink.body["chats"] == json!([]) && unlink.body["offer"].is_null(), &unlink);
    device.pair(s)?;

    let wiper = s.wiper.clone().context("operator key")?;
    let survey = device.phone("survey", Value::Null)?;
    let path = format!("/api/people/{person}/wipe");
    let dry = api.signed(&wiper, "GET", &path, None)?;
    s.ok("wipe surveys a linked device, scheduled alarm and R2 save", dry.body["found"]["signalReader"] == true
        && survey.body["saves"] == 1 && survey.body["alarm"].is_number() && survey.body["running"] == true, &survey);
    let file = wipe::key_file(s, &wiper)?;
    let result = wipe::cli_wipe(s, api, &file, &[&person, "--yes"])?;
    let dry = api.signed(&wiper, "GET", &path, None)?;
    let survey = device.phone("survey", Value::Null)?;
    s.ok("full person wipe removes reader state, alarm, running device and all saved lives", result["report"]["done"] == true
        && dry.status == 200 && dry.body["found"].get("signalReader").is_none() && survey.body["saves"] == 0
        && survey.body["alarm"].is_null() && survey.body["running"] == false, format!("{result} {survey}"));
    Ok(())
}

fn sync(s: &mut Suite, device: &Device<'_>, owner: &Keys, name: &str) -> Result<()> {
    let api = device.api;
    let brain = brain::make_brain(s, api, owner, "signal-brain", "garden")?;
    let grant = shell_with(api, device.session, "PUT", &format!("/api/f/{name}/grants"), Some(&json!({"target":brain,"op":"ingest"})))?;
    let config = shell_with(api, device.session, "POST", &format!("/api/f/{name}/ops/configure"),
        Some(&json!({"id":"sync","input":{"brain":brain,"wiki":"garden"}})))?;
    let enabled = device.post("chat", json!({"chatId":CHAT,"optedIn":true,"sendToBrain":true}))?;
    let settings = shell_with(api, device.session, "POST", &format!("/api/f/{name}/ops/owner_state"), Some(&json!({"id":"settings","input":{}})))?;
    ensure!(grant.status == 200 && config.status == 200 && enabled.status == 200 && settings.body["result"]["chats"][0]["sendToBrain"] == true,
        "grant, configure and opt in: {grant} {config} {enabled} {settings}");
    let cron = cron_now(api, name)?;
    let syncs = || jobs::runs(api, owner, name, "&op=sync_brain");
    let done = s.eventually(WAIT, || syncs().iter().any(|r| r["via"] == "cron" && r["status"] == "succeeded")
        && api.op(owner, name, "owner_state", "synced", json!({})).is_ok_and(|r| r.body["result"]["config"]["lastBrainSyncAt"].is_number()));
    ensure!(done, "cron: {cron} {:?}", syncs());
    let pending = api.op(owner, &brain, "pending_captures", "captures", json!({"source":"signal","wiki":"garden"}))?;
    let path = pending.body["result"]["captures"][0]["path"].as_str().context("ingest path")?;
    let file = api.signed(owner, "GET", &format!("/api/f/{brain}/file?path={}", url_enc(path)), None)?;
    let after = api.op(owner, name, "owner_state", "synced", json!({}))?;
    s.ok("the cron job commits the daily Signal transcript to the selected Brain and acknowledges it",
        path.starts_with("garden/raw/signal/") && file.status == 200 && file.text.contains(TEXT) && file.text.contains("2026-01-01")
        && after.body["result"]["chats"][0]["dirtyDays"] == 0 && after.body["result"]["config"]["lastBrainSyncAt"].is_number(), path);
    let grants = api.signed(owner, "GET", &format!("/api/f/{name}/grants"), None)?;
    ensure!(grants.body["grants"][0]["target"] == brain, "expected Brain grant before unlink: {grants}");
    Ok(())
}
