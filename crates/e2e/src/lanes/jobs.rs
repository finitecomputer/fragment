//! Jobs and triggers (slice D): job runs as Workflows with durable steps,
//! a fetch that carries a secret it never shows, retries, held runs and
//! replays, sleeps; triggers from the inbox, a channel, files, and cron;
//! the hop budget, auto-pause, and the inbox cap.

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use anyhow::Result;
use fragment_fakes::http::{Handler, Response, Server};
use fragment_nip98::Keys;
use fragment_proto::{limits, ErrorCode};
use serde_json::{json, Value};

use super::app::ship;
use super::computers::cron_now;
use crate::api::{Api, Call, Reply};
use crate::Suite;

const JOBS_APP: &[u8] = include_bytes!("../../fixtures/jobs.mjs");
const JOBS_JSON: &[u8] = include_bytes!("../../fixtures/jobs.json");
const SECRET: &str = "sk-e2e-upstream-7f3a91";
const INBOX_FILES: [(&str, &[u8]); 4] = [
    ("fragment.json", include_bytes!("../../../../templates/inbox/fragment.json")),
    ("app.mjs", include_bytes!("../../../../templates/inbox/app.mjs")),
    ("site/index.html", include_bytes!("../../../../templates/inbox/site/index.html")),
    ("README.md", include_bytes!("../../../../templates/inbox/README.md")),
];

/// Each of `values` as vendors write a value back (#814): each byte
/// percent-encoded in lower-case hex, JSON-escaped, JSON-escaped within
/// JSON, as HTML character references, and in base64.
fn spellings(values: &[&str]) -> Vec<String> {
    use base64::Engine;
    let json = |v: &str| v.bytes().map(|b| format!("\\u{b:04x}")).collect::<String>();
    values
        .iter()
        .flat_map(|v| {
            [
                v.bytes().map(|b| format!("%{b:02x}")).collect::<String>(),
                json(v),
                json(v).replace('\\', "\\\\"),
                v.bytes().map(|b| format!("&#{b};")).collect::<String>(),
                base64::engine::general_purpose::STANDARD.encode(v),
            ]
        })
        .collect()
}

/// A request the upstream got.
#[derive(Debug, Clone)]
struct Hit {
    path: String,
    authorization: String,
    hops: String,
    idempotency: String,
    /// Its query's `k`, if any.
    key: String,
    /// JSON bodies (a delivery's), else null.
    body: Value,
}

/// What a job's fetch reaches: records what arrived, answers per path.
struct Upstream {
    server: Server,
    seen: Arc<Mutex<Vec<Hit>>>,
}

impl Upstream {
    fn start() -> Result<Upstream> {
        let seen: Arc<Mutex<Vec<Hit>>> = Arc::default();
        let flaky = Arc::new(AtomicUsize::new(0));
        let log = Arc::clone(&seen);
        let handler: Handler = Arc::new(move |req| {
            let header = |k: &str| req.header(k).unwrap_or("").to_string();
            log.lock().expect("upstream log").push(Hit {
                path: req.path.clone(),
                authorization: header("authorization"),
                hops: header("x-fragment-hops"),
                idempotency: header("idempotency-key"),
                key: req.query.get("k").cloned().unwrap_or_default(),
                body: serde_json::from_slice(&req.body).unwrap_or(Value::Null),
            });
            match req.path.as_str() {
                "/data" => Response::json(200, &json!({ "items": ["alpha", "beta"] })),
                p if p.starts_with("/keyed/") => Response::json(200, &json!({ "items": ["keyed"] })),
                // an answer that echoes the URL it was asked at
                p if p.starts_with("/echo/") => Response::json(302, &json!({ "asked": p })).with_header("location", p),
                // one that writes the request's path and authorization back
                // as vendors spell them (`spellings`), a line each
                p if p.starts_with("/spell/") => Response::bytes(200, "text/plain", spellings(&[&p["/spell/".len()..], &header("authorization")]).join("\n").into_bytes()),
                "/once" => Response::json(200, &json!({ "items": ["once"] })),
                "/flaky" if flaky.fetch_add(1, Ordering::SeqCst) < 2 => Response::json(503, &json!({ "error": "busy" })),
                "/flaky" => Response::json(200, &json!({ "items": ["gamma"] })),
                "/down" => Response::json(503, &json!({ "error": "down" })),
                "/endless" => Response::endless(),
                "/page" => Response::bytes(200, "text/html", b"<html><head><title> A page to title </title></head></html>".to_vec()),
                "/moved" => Response::json(302, &json!({})).with_header("location", "http://127.0.0.1:1/private"),
                _ => Response::json(404, &json!({ "error": "no" })),
            }
        });
        Ok(Upstream { server: Server::start(0, handler)?, seen })
    }

    fn url(&self, path: &str) -> String {
        format!("{}{path}", self.server.url)
    }

    fn hits(&self, path: &str) -> Vec<Hit> {
        self.seen.lock().expect("upstream log").iter().filter(|h| h.path == path).cloned().collect()
    }
}

/// A fragment running the jobs fixture, with `manifest` edits applied.
pub(super) fn jobs_fragment(s: &Suite, api: &Api, owner: &Keys, base: &str, edit: impl FnOnce(&mut Value)) -> Result<(String, Value)> {
    let name = s.named(api, owner, base)?;
    let c = s.create(api, owner, &name)?;
    let mut manifest: Value = serde_json::from_slice(JOBS_JSON)?;
    edit(&mut manifest);
    ship(s, &c, JOBS_APP, manifest.to_string().as_bytes());
    Ok((name, c))
}

/// Sets the fixture's `API_KEY` to `value`, for `hosts`, on the fragment
/// made private first: a key is held only where its owner and their own
/// agents alone are (FIN-352, cell reach.rs).
pub(super) fn set_secret(api: &Api, keys: &Keys, name: &str, value: &str, hosts: &[&str]) -> Result<Reply> {
    let private = api.signed(keys, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
    anyhow::ensure!(private.status == 200, "{name} made private for its key: {private}");
    api.signed(keys, "PUT", &format!("/api/f/{name}/secrets/API_KEY"), Some(&json!({ "value": value, "hosts": hosts })))
}

pub(crate) fn run(api: &Api, keys: &Keys, name: &str, id: i64) -> Result<Reply> {
    api.signed(keys, "GET", &format!("/api/f/{name}/runs/{id}"), None)
}

/// Waits for a run to reach one of `want`, answering it as last read.
pub(super) fn settle(api: &Api, keys: &Keys, name: &str, id: i64, want: &[&str], timeout: Duration) -> Value {
    let t0 = Instant::now();
    loop {
        let r = run(api, keys, name, id).map(|r| r.body).unwrap_or(Value::Null);
        if want.iter().any(|w| r["status"] == *w) || t0.elapsed() > timeout {
            return r;
        }
        std::thread::sleep(Duration::from_millis(150));
    }
}

pub(super) fn runs(api: &Api, keys: &Keys, name: &str, query: &str) -> Vec<Value> {
    api.signed(keys, "GET", &format!("/api/f/{name}/runs?limit=200{query}"), None)
        .ok()
        .and_then(|r| r.body["runs"].as_array().cloned())
        .unwrap_or_default()
}

/// The first of `op`'s runs after run `after` that `is` answers, each read
/// whole: the list leaves out a run's output.
pub(super) fn first_after(api: &Api, keys: &Keys, name: &str, op: &str, after: i64, is: impl Fn(&Value) -> bool) -> Value {
    runs(api, keys, name, &format!("&op={op}"))
        .iter()
        .filter_map(|r| r["id"].as_i64())
        .filter(|id| *id > after)
        .filter_map(|id| run(api, keys, name, id).ok().map(|r| r.body))
        .find(|r| is(r))
        .unwrap_or(Value::Null)
}

/// The newest 500 events.
pub(super) fn events(api: &Api, keys: &Keys, name: &str) -> Vec<Value> {
    let last = api
        .signed(keys, "GET", &format!("/api/f/{name}/channels"), None)
        .ok()
        .and_then(|r| r.body["channels"].as_array().and_then(|a| a.iter().find(|c| c["name"] == "events").and_then(|c| c["seq"].as_i64())))
        .unwrap_or(0);
    api.signed(keys, "GET", &format!("/api/f/{name}/events?since={}", (last - 500).max(0)), None)
        .ok()
        .and_then(|r| r.body["events"].as_array().cloned())
        .unwrap_or_default()
}

pub(super) fn records(api: &Api, keys: &Keys, name: &str, channel: &str) -> Vec<Value> {
    api.signed(keys, "GET", &format!("/api/f/{name}/channels/{channel}"), None)
        .ok()
        .and_then(|r| r.body["records"].as_array().cloned())
        .unwrap_or_default()
}

pub(super) fn inbox(api: &Api, name: &str, token: &str, body: &Value, hops: Option<u32>) -> Result<Reply> {
    let mut extra = vec![("x-fragment-inbox-token", token.to_string())];
    if let Some(h) = hops {
        extra.push(("x-fragment-hops", h.to_string()));
    }
    api.call(Call {
        method: "POST",
        url: format!("{}/api/f/{name}/inbox", api.base),
        body: Some(body.to_string().into_bytes()),
        content_type: Some("application/json"),
        extra,
        ..Call::default()
    })
}

pub(super) fn started(r: &Reply) -> i64 {
    r.body["result"]["run"].as_i64().unwrap_or(0)
}

/// What the triggers section needs (its cron fragment is deployed sections
/// before it, when it will run): a local upstream its webhook deliveries
/// reach, and a fragment's levers.
pub const TRIGGERS_NEEDS: &[crate::Need] = &[crate::Need::Fakes, crate::Need::Levers];

/// A fragment whose cron trigger fires every minute, for the triggers
/// section to check.
pub struct Cron {
    owner: Keys,
    name: String,
    deployed: Instant,
}

/// Deploys the cron fragment, when the triggers section will run. The
/// suite calls this after its last node restart before that section, so in
/// a full run a minute boundary has passed by the time it is checked, on
/// the real alarm; alone, the section waits for one.
pub fn cron(s: &Suite, api: &Api) -> Result<Option<Cron>> {
    if !s.runs("triggers", TRIGGERS_NEEDS) {
        return Ok(None);
    }
    let owner = api.person()?;
    let (name, _) = jobs_fragment(s, api, &owner, "cron", |m| m["triggers"] = json!([{ "cron": "* * * * *", "run": "tick" }]))?;
    Ok(Some(Cron { owner, name, deployed: Instant::now() }))
}

pub fn jobs(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("jobs", &[crate::Need::Fakes, crate::Need::Levers]) {
        return Ok(());
    }
    let upstream = Upstream::start()?;
    let owner = api.person()?;
    let (name, _) = jobs_fragment(s, api, &owner, "jobs", |_| {})?;
    // its viewer its owner's own agent: it holds a key (FIN-352)
    let (viewer, viewer_id) = api.own_agent(&owner)?;
    let r = api.signed(&owner, "PUT", &format!("/api/f/{name}/members/{viewer_id}"), Some(&json!({ "role": "viewer" })))?;
    anyhow::ensure!(r.status == 200, "the jobs fragment's viewer: {r}");
    let r = set_secret(api, &owner, &name, SECRET, &["127.0.0.1"])?;
    anyhow::ensure!(r.status == 200, "secret setup: {r}");
    let long = Duration::from_secs(40);

    // a job is started by a call, and a second call with its id is the same run
    let input = json!({ "url": upstream.url("/data") });
    let r = api.op(&owner, &name, "digest", "d1", input.clone())?;
    let id = started(&r);
    s.ok("calling a job answers its run", r.status == 200 && id > 0 && r.body["replayed"] == false, &r);
    let r = api.op(&owner, &name, "digest", "d1", input.clone())?;
    s.ok("calling again with the id is the same run (replayed)", started(&r) == id && r.body["replayed"] == true, &r);
    let r = api.op(&owner, &name, "digest", "d1", json!({ "url": upstream.url("/other") }))?;
    s.ok("the id with another input is 409", r.status == 409 && r.error() == "conflicting_body", &r);
    let r = api.op(&owner, &name, "digest", "d2", json!({}))?;
    s.ok("a job's input is checked against its schema before it runs", r.status == 400 && r.message().contains("/url"), &r);

    let done = settle(api, &owner, &name, id, &["succeeded", "held"], long);
    s.ok("the job runs to the end", done["status"] == "succeeded" && done["output"]["saved"] == 2 && done["output"]["status"] == 200, &done);
    s.ok("the run records who, how, and what", done["op"] == "digest" && done["via"] == "call" && done["input"] == input && done["attempt"] == 1, &done);
    let hits = upstream.hits("/data");
    s.ok("its fetch reached the upstream once", hits.len() == 1, format!("{hits:?}"));
    s.ok("the upstream got the secret in the header", hits.first().is_some_and(|h| h.authorization == format!("Bearer {SECRET}")), format!("{hits:?}"));
    s.ok("a fetch says how deep in a chain it is (x-fragment-hops)", hits.first().is_some_and(|h| h.hops == "1"), format!("{hits:?}"));
    let items = api.op(&owner, &name, "items", "q", json!({}))?;
    s.ok("the job's call step ran the mutation", items.body["result"] == json!([{ "text": "alpha", "source": "digest" }, { "text": "beta", "source": "digest" }]), &items);
    let feed = records(api, &owner, &name, "feed");
    let owner_id = api.identity(&owner)?;
    s.ok(
        "its mutation's records and its own publish land in the channel, as the caller",
        feed.len() == 3 && feed[2]["kind"] == "digest" && feed[2]["body"]["digest"] == 2 && feed[2]["principal"] == owner_id.as_str(),
        json!(feed),
    );
    let everything = format!("{done}{}{}", json!(feed), json!(events(api, &owner, &name)));
    s.ok("the secret appears in no run, record, or event", !everything.contains(SECRET), "the secret leaked");
    let ops = records(api, &owner, &name, "ops");
    s.ok("the step's mutation is ledgered under the run's step id", ops.iter().any(|o| o["body"] == json!({ "op": "save", "id": format!("job:{id}:1") })), json!(ops));
    // a secret in the URL's path and query, where an API takes it (a bot
    // token's place: Telegram's), filled as a header's is
    let keyed = json!({ "url": upstream.url("/keyed/bot{{API_KEY}}/data?k={{API_KEY}}") });
    let r = api.op(&owner, &name, "digest", "d-url", keyed.clone())?;
    let keyed_run = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    let hits = upstream.hits(&format!("/keyed/bot{SECRET}/data"));
    s.ok(
        "a secret in a fetch's URL path and query is filled at the egress point, as one segment's and one value's bytes",
        keyed_run["status"] == "succeeded" && hits.len() == 1 && hits[0].key == SECRET,
        json!({ "run": keyed_run, "hits": format!("{hits:?}") }),
    );
    s.ok("its run names the URL as the job wrote it, never the secret", keyed_run["input"] == keyed && !keyed_run.to_string().contains(SECRET), &keyed_run);
    let r = api.op(&owner, &name, "probe", "probe-echo", json!({ "url": upstream.url("/echo/{{API_KEY}}/x") }))?;
    let echoed = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "an answer that echoes a URL's secret (a redirect's location) reaches the job naming it as the job wrote it",
        echoed["status"] == "succeeded" && echoed["output"]["location"] == "/echo/{{API_KEY}}/x" && !echoed.to_string().contains(SECRET) && upstream.hits(&format!("/echo/{SECRET}/x")).len() == 1,
        &echoed,
    );
    // a vendor that writes the secret back in spellings of its own (#814)
    let r = api.op(&owner, &name, "spell", "spell-1", json!({ "url": upstream.url("/spell/{{API_KEY}}") }))?;
    let spelled = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    let text = spelled["output"]["text"].as_str().unwrap_or("");
    let forms = spellings(&[SECRET, &format!("Bearer {SECRET}")]);
    s.ok(
        "an answer that writes a secret back as a vendor spells it (percent-encoded in lower-case hex, JSON-escaped, within JSON, as HTML, in base64), the URL's and the header's alike, reaches the job naming it as its placeholder",
        spelled["status"] == "succeeded" && text.lines().count() == forms.len() && text.lines().all(|l| l.contains("{{API_KEY}}")) && forms.iter().all(|f| !text.contains(f.as_str())) && !spelled.to_string().contains(SECRET),
        &spelled,
    );

    // a step that fails for now is retried; one that keeps failing is the job's to catch
    let r = api.op(&owner, &name, "digest", "d3", json!({ "url": upstream.url("/flaky") }))?;
    let flaky = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok("an upstream 503 is retried until it answers", flaky["status"] == "succeeded" && upstream.hits("/flaky").len() == 3, &flaky);
    let r = api.op(&owner, &name, "careful", "c1", json!({ "url": upstream.url("/down"), "method": "POST" }))?;
    let careful_id = started(&r);
    let r = api.op(&owner, &name, "careful", "c2", json!({ "url": "ftp://example.com/x" }))?;
    let refused = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a refused fetch fails its step at once, and the job may catch it",
        refused["output"]["caught"] == true && refused["output"]["name"] == "StepError" && refused["output"]["message"].as_str().is_some_and(|m| m.contains("http and https")),
        &refused,
    );
    let r = api.op(&owner, &name, "careful", "c3", json!({ "url": upstream.url("/endless") }))?;
    let endless = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a body that never ends is read to the fetch's limit, no further, and fails its step for good",
        endless["output"]["caught"] == true && endless["output"]["message"].as_str().is_some_and(|m| m.contains(&format!("more than {} bytes", limits::FETCH_RESPONSE_MAX_BYTES))),
        &endless,
    );

    let r = api.op(&owner, &name, "probe", "probe-1", json!({ "url": upstream.url("/moved") }))?;
    let moved = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a redirect is answered to the job, not followed",
        moved["output"] == json!({ "status": 302, "location": "http://127.0.0.1:1/private" }) && upstream.hits("/moved").len() == 1,
        &moved,
    );
    // the platform's call marker (cell fragment/calls.rs), forged by a
    // fragment's own code: its job's fetch reaches the platform as any
    // client's does. Its inbox, the one door that passes a client's own
    // headers on (unsigned, by its token), passes none of the platform's:
    // the forged delivery is a delivery (marked, the fragment would answer
    // it `no call`). And no outside path names a call.
    let (forger, made) = jobs_fragment(s, api, &owner, "forger", |_| {})?;
    let forger_token = made["inboxToken"].as_str().unwrap_or("").to_string();
    let forge = |id: &str, url: String, headers: Value, body: Value| {
        let r = api.op(&owner, &forger, "forge", id, json!({ "url": url, "method": "POST", "headers": headers, "body": body }))?;
        anyhow::Ok(settle(api, &owner, &forger, started(&r), &["succeeded", "held"], long))
    };
    let delivered = forge(
        "forge-inbox",
        format!("{}/api/f/{forger}/inbox", api.base),
        json!({ "x-fragment-call": "1", "x-fragment-inbox-token": forger_token }),
        json!({ "source": "forged", "payload": { "items": ["marked"] } }),
    )?;
    let finish = forge("forge-finish", format!("{}/call/job/finish", api.base), json!({ "x-fragment-call": "1" }), json!({ "run": 1, "attempt": 1, "error": "forged" }))?;
    let said = |v: &Value| v["output"]["text"].as_str().unwrap_or("").to_string();
    let kept = records(api, &owner, &forger, "inbox");
    s.ok(
        "a fragment's own job cannot forge a platform call: the call marker it sends its own inbox is dropped (the delivery is a record), and no path names a call (404)",
        delivered["output"]["status"] == 200
            && kept.len() == 1
            && kept[0]["body"]["source"] == "forged"
            && finish["output"]["status"] == 404
            && ![&delivered, &finish].iter().any(|v| said(v).contains("no call")),
        json!({ "delivered": delivered, "finish": finish, "inbox": kept }),
    );
    // a file moves only as a connector's (FIN-1279, cell jobs.rs
    // `step_fetch`): an app that is none sends none of its blobs out, as
    // its body or as a form's file, nor keeps an answer as one
    let file = b"an app's own file".to_vec();
    let sha = fragment_core::blob::sha256_hex(&file);
    let put = api.call(Call { method: "PUT", url: format!("{}/api/f/{forger}/blobs/{sha}", api.base), body: Some(file), keys: Some(&owner), ..Call::default() })?;
    anyhow::ensure!(put.status == 200, "the forger's own blob: {put}");
    let carried = |id: &str, init: Value| {
        let r = api.op(&owner, &forger, "carry", id, json!({ "url": upstream.url("/carried"), "init": init }))?;
        anyhow::Ok(settle(api, &owner, &forger, started(&r), &["succeeded", "held"], long))
    };
    let raw = carried("carry-raw", json!({ "method": "PUT", "blob": sha }))?;
    let form = carried("carry-form", json!({ "method": "POST", "form": { "chat_id": "1", "document": { "blob": sha, "name": "notes.txt", "type": "text/plain" } } }))?;
    let keep = carried("carry-keep", json!({ "keep": true }))?;
    let refused = |v: &Value| v["status"] == "held" && v["error"].as_str().is_some_and(|e| e.contains("moves one of its blobs"));
    s.ok(
        "an app that is no connector sends none of its blobs out (as its body, or as a form's file) and keeps no answer as one: each fails its step, naming the rule, and reaches nothing",
        refused(&raw) && refused(&form) && refused(&keep) && upstream.hits("/carried").is_empty(),
        json!({ "raw": raw, "form": form, "keep": keep, "hits": upstream.hits("/carried").len() }),
    );

    // held, then replayed after the cause is fixed
    let r = api.op(&owner, &name, "fragile", "f1", json!({}))?;
    let fragile = started(&r);
    let held = settle(api, &owner, &name, fragile, &["succeeded", "held"], long);
    s.ok("a job that throws is held with its error", held["status"] == "held" && held["error"].as_str().is_some_and(|e| e.contains("the flag is not set")), &held);
    let r = api.signed(&viewer, "POST", &format!("/api/f/{name}/replay"), Some(&json!({ "run": fragile })))?;
    s.ok("a viewer cannot replay", r.status == 403, &r);
    let r = api.signed(&viewer, "GET", &format!("/api/f/{name}/runs?status=held"), None)?;
    s.ok("a viewer lists held runs", r.status == 200 && r.body["runs"].as_array().is_some_and(|a| a.iter().any(|x| x["id"] == fragile)), &r);
    let r = api.unsigned("GET", &format!("/api/f/{name}/runs"), None)?;
    s.ok("runs are not public (401 unsigned)", r.status == 401, &r);
    api.op(&owner, &name, "set_flag", "on", json!({ "on": true }))?;
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/replay"), Some(&json!({ "run": fragile })))?;
    s.ok("an editor replays a held run as its next attempt", r.status == 200 && r.body["attempt"] == 2, &r);
    let replayed = settle(api, &owner, &name, fragile, &["succeeded", "held"], long);
    s.ok("the replay succeeds once the cause is fixed", replayed["status"] == "succeeded" && replayed["attempt"] == 2 && replayed["error"].is_null(), &replayed);
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/replay"), Some(&json!({ "run": fragile })))?;
    s.ok("a succeeded run is not replayed", r.status == 400, &r);
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/replay"), Some(&json!({ "run": 99999 })))?;
    s.ok("replaying an unknown run is 404", r.status == 404, &r);

    // sleeps, jobs starting jobs, and steps that cannot run
    let r = api.op(&owner, &name, "nap", "n1", json!({ "ms": 2500 }))?;
    let nap = started(&r);
    std::thread::sleep(Duration::from_millis(800));
    let mid = run(api, &owner, &name, nap)?.body;
    s.ok("a sleeping job is running", mid["status"] == "running", &mid);
    let woke = settle(api, &owner, &name, nap, &["succeeded", "held"], long);
    s.ok("it wakes and finishes", woke["status"] == "succeeded" && woke["output"]["slept"] == 2500, &woke);
    let r = api.op(&owner, &name, "parent", "p1", json!({}))?;
    let parent = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    let child = parent["output"]["run"].as_i64().unwrap_or(0);
    let child_run = settle(api, &owner, &name, child, &["succeeded", "held"], long);
    s.ok(
        "a job's call to a job starts it, one hop deeper",
        child > 0 && child_run["via"] == "job" && child_run["depth"] == 1 && child_run["status"] == "succeeded",
        format!("parent {parent} child {child_run}"),
    );
    let r = api.op(&owner, &name, "wrong", "w1", json!({}))?;
    let wrong = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok("a call step to an unknown operation fails the job", wrong["status"] == "held" && wrong["error"].as_str().is_some_and(|e| e.contains("no_such_op")), &wrong);
    let r = api.op(&owner, &name, "misfit", "m1", json!({}))?;
    let misfit = settle(api, &owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a step whose args do not decode fails for good, naming what is missing, and the job may catch it",
        misfit["status"] == "succeeded"
            && misfit["output"]["caught"] == true
            && misfit["output"]["name"] == "StepError"
            && misfit["output"]["message"].as_str().is_some_and(|m| m.contains("ai.image") && m.contains("missing field `prompt`")),
        &misfit,
    );

    // the step that kept failing: retried with backoff, then the job caught it
    let careful = settle(api, &owner, &name, careful_id, &["succeeded", "held"], Duration::from_secs(60));
    s.ok(
        "a step that keeps failing runs out of retries, and the job sees why",
        careful["output"]["caught"] == true && careful["output"]["message"].as_str().is_some_and(|m| m.contains("503")) && upstream.hits("/down").len() == 5,
        &careful,
    );
    // a step the platform keeps failing (a fragment whose facts lost its
    // repository): once its retries run out, the job reads a sentence and
    // a reference, never its storage's words (`CellError::public_message`)
    let (leery, _) = jobs_fragment(s, api, &owner, "jobsleery", |_| {})?;
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": leery, "op": "forget-repo" })))?;
    s.ok("(a test hook loses a fragment's repository from its facts)", r.status == 200, &r);
    // (a file it has: a path with none is answered before its repository is asked)
    let r = api.op(&owner, &leery, "leery", "l1", json!({ "path": "app.mjs" }))?;
    let caught = settle(api, &owner, &leery, started(&r), &["succeeded", "held"], Duration::from_secs(90));
    s.ok(
        "a step the platform keeps failing runs out of retries, and the job reads a sentence and a reference, not its storage's words",
        caught["output"]["caught"] == true && caught["output"]["message"].as_str().is_some_and(|m| m.contains("(reference ") && !m.contains("has no repo")),
        &caught,
    );
    // a step runs at least once: each try of a POST names the step, the same key every time
    let keys: Vec<String> = upstream.hits("/down").into_iter().map(|h| h.idempotency).collect();
    s.ok(
        "a POST's every try carries its step's Idempotency-Key; a GET carries none",
        keys.len() == 5 && keys.iter().all(|k| *k == keys[0]) && keys[0].ends_with(&format!("-r{careful_id}-s0")) && upstream.hits("/data").iter().all(|h| h.idempotency.is_empty()),
        format!("{keys:?}"),
    );
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/runs?op=digest"), None)?;
    s.ok("runs filter by operation, newest first", r.body["runs"].as_array().is_some_and(|a| a.len() == 3 && a[0]["id"].as_i64() > a[1]["id"].as_i64() && a[1]["id"].as_i64() > a[2]["id"].as_i64()), &r);

    // a long job: each step's answer is kept by the cell, and the body
    // reads all of them back, in order, at every step
    let (steps, steps_c) = jobs_fragment(s, api, &owner, "jobsteps", |_| {})?;
    let r = api.op(&owner, &steps, "count_up", "fifty", json!({ "n": 50 }))?;
    let fifty = settle(api, &owner, &steps, started(&r), &["succeeded", "held"], Duration::from_secs(120));
    let published: Vec<i64> = (1..=45).collect();
    s.ok(
        "a 50-step job (45 publishes, 5 sleeps) reads every earlier answer back, in order",
        fifty["status"] == "succeeded" && fifty["output"]["seqs"] == json!(published) && records(api, &owner, &steps, "steps").len() == 45,
        &fifty,
    );
    // a step whose answer is lost on its way back to the Workflow: the
    // retried step is answered from what the cell kept, not performed again
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": steps, "op": "drop-effects", "times": 1 })))?;
    s.ok("(the test fleet loses the fragment's next step answer)", r.status == 200, &r);
    let r = api.op(&owner, &steps, "probe", "once", json!({ "url": upstream.url("/once") }))?;
    let once = settle(api, &owner, &steps, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a fetch whose answer was lost is answered again from what the cell kept: the upstream sees one request",
        once["status"] == "succeeded" && once["output"]["status"] == 200 && upstream.hits("/once").len() == 1,
        format!("{once}; the upstream saw {} requests", upstream.hits("/once").len()),
    );

    // A run whose kept answers are lost fails closed: it is held (replay
    // it), never run on without them. It is caught between its sleep and
    // the advance after it (a test lever holds that advance: a latch, not
    // a clock), its answers are forgotten there, and then it goes on.
    let lever = |op: &str, extra: Value| {
        let mut body = json!({ "fragment": steps, "op": op });
        body.as_object_mut().expect("an object").extend(extra.as_object().cloned().unwrap_or_default());
        api.unsigned("POST", "/api/test/fragment", Some(&body))
    };
    lever("hold-advances", json!({ "on": true }))?;
    let r = api.op(&owner, &steps, "nap", "lost", json!({ "ms": 100 }))?;
    let lost = started(&r);
    let caught = s.eventually(Duration::from_secs(20), || lever("advance-held", json!({})).is_ok_and(|r| r.body["run"] == lost));
    lever("forget-steps", json!({}))?;
    lever("hold-advances", json!({ "on": false }))?;
    let held = settle(api, &owner, &steps, lost, &["succeeded", "held"], long);
    s.ok(
        "a run whose kept answers are lost is held (replay it), not run on without them",
        caught && held["status"] == "held" && held["attempt"] == 1 && held["error"].as_str().is_some_and(|e| e.contains("no kept answer")),
        format!("caught between steps: {caught}; {held}"),
    );

    // A deploy that changes the app's code while a run is between steps:
    // its kept answers are the old code's, so it starts over, as its next
    // attempt on the new code, with no one to replay it.
    lever("hold-advances", json!({ "on": true }))?;
    let r = api.op(&owner, &steps, "nap", "moved", json!({ "ms": 100 }))?;
    let moved = started(&r);
    let caught = s.eventually(Duration::from_secs(20), || lever("advance-held", json!({})).is_ok_and(|r| r.body["run"] == moved));
    ship(s, &steps_c, &[JOBS_APP, b"\n// the next version\n".as_slice()].concat(), JOBS_JSON);
    lever("hold-advances", json!({ "on": false }))?;
    let again = settle(api, &owner, &steps, moved, &["succeeded", "held"], long);
    let restarted = events(api, &owner, &steps).iter().any(|e| e["kind"] == "run.restarted" && e["data"]["run"] == moved && e["data"]["attempt"] == 2);
    s.ok(
        "a run whose app code changed between its steps starts over on the new code, and succeeds",
        caught && restarted && again["status"] == "succeeded" && again["attempt"] == 2 && again["output"]["slept"] == 100,
        format!("caught between steps: {caught}; run.restarted: {restarted}; {again}"),
    );

    // the CLI
    // the CLI as its owner: a fragment holding a key takes no one else in
    // (FIN-352), so no other person's CLI
    let home = s.dir("jobs-cli");
    let config = home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment");
    std::fs::create_dir_all(&config)?;
    std::fs::write(config.join("config.json"), json!({ "secret_key": owner.secret_hex() }).to_string())?;
    let cli = s.cli_keys(&home).expect("the CLI's key");
    let wrong_id = wrong["id"].as_i64().unwrap_or(0).to_string();
    let r = s.cli_json(api, &home, &["runs", &name, "--status", "held", "--json"])?;
    s.ok("fragment runs --status held lists the held runs", r["runs"].as_array().is_some_and(|a| a.len() == 1 && a[0]["op"] == "wrong"), &r);
    let r = s.cli_json(api, &home, &["runs", &name, &wrong_id, "--json"])?;
    s.ok("fragment runs <id> shows one in full", r["input"] == json!({}) && r["error"].as_str().is_some_and(|e| e.contains("no_such_op")), &r);
    let r = s.cli_json(api, &home, &["triggers", &name, "--json"])?;
    s.ok("fragment triggers lists them", r["triggers"].as_array().map_or(0, |a| a.len()) == 4, &r);
    let r = s.cli_json(api, &home, &["pause", &name, "boom", "--json"])?;
    s.ok("fragment pause", r["paused"] == true, &r);
    let r = s.cli_json(api, &home, &["unpause", &name, "boom", "--json"])?;
    s.ok("fragment unpause", r["paused"] == false, &r);
    let r = s.cli_json(api, &home, &["replay", &name, &wrong_id, "--json"])?;
    s.ok("fragment replay", r["attempt"] == 2, &r);
    let r = s.cli_json(api, &home, &["call", &name, "nap", "--input", r#"{"ms":1}"#, "--json"])?;
    s.ok("fragment call on a job answers its run", r["result"]["run"].as_i64().is_some(), &r);

    // the inbox template: deliveries in, lines out
    let tpl = s.named(api, &cli, "inboxtpl")?;
    let c = s.create(api, &cli, &tpl)?;
    let files: Vec<(&str, Option<&[u8]>)> = INBOX_FILES.iter().map(|(p, b)| (*p, Some(*b))).collect();
    s.commit(&c, &files);
    s.deploy(&c);
    let token = c["inboxToken"].as_str().unwrap_or("").to_string();
    let sent = s.cli_with_env(api, &home, &["inbox", &tpl, "--payload", r#"{"text":"hello from the cli"}"#], &[("FRAGMENT_INBOX_TOKEN", &token)]);
    s.ok("fragment inbox takes its token from the environment", sent.status.success(), String::from_utf8_lossy(&sent.stderr));
    inbox(api, &tpl, &token, &json!({ "source": "e2e", "payload": { "url": upstream.url("/page") } }), None)?;
    let mut list = Value::Null;
    let arrived = s.eventually(long, || {
        list = api.op(&cli, &tpl, "list", "q", json!({})).map(|r| r.body["result"]["items"].clone()).unwrap_or_default();
        list.as_array().is_some_and(|a| a.len() == 2)
    });
    let texts: Vec<&str> = list.as_array().map(|a| a.iter().filter_map(|i| i["text"].as_str()).collect()).unwrap_or_default();
    s.ok(
        "the inbox template turns each delivery into a line (a url fetched for its title)",
        arrived && texts.contains(&"hello from the cli") && texts.contains(&"A page to title (200)"),
        &list,
    );
    secret_hosts(s, api, &owner, &upstream)?;
    lent(s, api, &upstream)?;
    inbox_secret(s, api, &owner)?;
    inbox_hmac(s, api, &owner)?;
    launched_across_lives(s, api, &owner)?;
    queued_before_a_card(s, api, &owner)?;
    channel_run_inputs(s, api, &owner)?;
    reads_as_owner(s, api)?;
    invokes_with_grants(s, api)
}

/// Goal (FIN-615, PR 16b): an app reads another fragment's query as its
/// viewer, its owner in person, while it is theirs alone: no one else in it
/// (`Sharing::only_you`) and its code never written at anyone else's ask
/// (`others_wrote`); what its owner may read there, a query alone. Method:
/// Ana's dashboard and her notes (both members only, no one else in them)
/// and Carl's own app. Valid: the dashboard's job reads her notes' items, as
/// hers; again once Ben, a viewer, has left. Invalid: a mutation of her
/// notes is refused (queries alone), and Carl's app (hers to read nowhere)
/// refuses her; while Ben is in her dashboard, her agent's run for her, and
/// after Carl edited its code and left, it reads none of her apps, saying
/// why in plain words; shared by link, none either, saying so as a lent
/// key does (`permit::may_use`, FIN-1277); and asked by Carl, who can't
/// see her notes, the route tells a mutation from a missing operation by
/// nothing.
fn reads_as_owner(s: &mut Suite, api: &Api) -> Result<()> {
    let long = Duration::from_secs(40);
    let (ana, ben, carl) = (api.person()?, api.person()?, api.person()?);
    let ((dash, _), (notes, _), (carls, _)) = (jobs_fragment(s, api, &ana, "dash", |_| {})?, jobs_fragment(s, api, &ana, "notes", |_| {})?, jobs_fragment(s, api, &carl, "carls", |_| {})?);
    for (keys, name) in [(&ana, &dash), (&ana, &notes), (&carl, &carls)] {
        let r = api.signed(keys, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
        anyhow::ensure!(r.status == 200, "{name} members only: {r}");
    }
    let saved = api.op(&ana, &notes, "save", "s1", json!({ "texts": ["alpha"], "source": "notes" }))?;
    anyhow::ensure!(saved.status == 200, "a note saved: {saved}");
    let read = |id: &str, target: &str, op: &str| -> Result<Value> {
        let r = api.op(&ana, &dash, "reads", id, json!({ "fragment": target, "op": op, "input": {} }))?;
        anyhow::ensure!(r.status == 200, "the read started: {r}");
        Ok(settle(api, &ana, &dash, started(&r), &["succeeded", "held"], long))
    };
    let hers = read("r1", &notes, "items")?;
    s.ok(
        "her app, hers alone, reads her other app's query as her: its result whole",
        hers["status"] == "succeeded" && hers["output"] == json!([{ "text": "alpha", "source": "notes" }]),
        &hers,
    );
    let (mutation, theirs) = (read("r2", &notes, "save")?, read("r3", &carls, "items")?);
    s.ok(
        "a mutation is refused (it reads queries alone), and an app she can't read refuses her",
        mutation["status"] == "held" && mutation["error"].as_str().is_some_and(|e| e.contains("is no query")) && theirs["status"] == "held" && api.op(&ana, &notes, "items", "q2", json!({}))?.body["result"] == json!([{ "text": "alpha", "source": "notes" }]),
        json!({ "mutation": mutation, "theirs": theirs }),
    );
    let alone = |run: &Value| run["status"] == "held" && run["error"].as_str().is_some_and(|e| e.contains("This app can read your other apps only while it's yours alone."));
    let ben_id = api.identity(&ben)?;
    let joined = api.share(&dash, &ben_id, "viewer")?;
    anyhow::ensure!(joined.status == 200, "Ben in her dashboard: {joined}");
    let shared = read("r4", &notes, "items")?;
    s.ok("once someone else is in it, it reads none of her apps, and says why", alone(&shared), &shared);
    let left = api.signed(&ana, "DELETE", &format!("/api/f/{dash}/members/{ben_id}"), None)?;
    anyhow::ensure!(left.status == 200, "Ben removed: {left}");
    let again = read("r5", &notes, "items")?;
    s.ok("Ben gone (a viewer, who wrote none of its code), it reads her notes again", again["status"] == "succeeded" && again["output"] == hers["output"], &again);
    // shared by link, it reads none of hers, as a lent key goes nowhere a link opens
    let visibility = |v: &str| api.signed(&ana, "PUT", &format!("/api/f/{dash}/visibility"), Some(&json!({ "visibility": v })));
    anyhow::ensure!(visibility("link")?.status == 200, "her dashboard by link");
    let linked = read("r5l", &notes, "items")?;
    anyhow::ensure!(visibility("members")?.status == 200, "her dashboard members only again");
    s.ok(
        "shared by link, it reads none of her apps, saying so as a lent key does",
        linked["status"] == "held" && linked["error"].as_str().is_some_and(|e| e.contains("shared by link or public")),
        &linked,
    );
    // her own agent's run for her: capped where it reads, so as itself
    let (agent, _) = api.own_agent(&ana)?;
    let ana_id = api.identity(&ana)?;
    let r = api.signed(&agent, "POST", &format!("/api/f/{dash}/ops/reads?for={ana_id}"), Some(&json!({ "id": "r6", "input": { "fragment": notes, "op": "items", "input": {} } })))?;
    anyhow::ensure!(r.status == 200, "her agent's read started: {r}");
    let agents = settle(api, &ana, &dash, started(&r), &["succeeded", "held"], long);
    s.ok("her agent's run, for her, reads none of her apps (she reads as herself, in person)", alone(&agents), &agents);
    // Carl, its editor: a write refused writes nothing, and leaves no mark
    let carl_id = api.identity(&carl)?;
    let (carl_in, carl_out) = (|| api.share(&dash, &carl_id, "editor"), || api.signed(&ana, "DELETE", &format!("/api/f/{dash}/members/{carl_id}"), None));
    anyhow::ensure!(carl_in()?.status == 200, "Carl in her dashboard");
    let refused = api.signed(&carl, "POST", &format!("/api/f/{dash}/files"), Some(&json!({ "files": [] })))?;
    anyhow::ensure!(carl_out()?.status == 200, "Carl removed");
    let unwritten = read("r7", &notes, "items")?;
    s.ok("an editor's write refused (400) leaves no mark: gone, it reads her notes again", refused.status == 400 && unwritten["status"] == "succeeded", json!({ "refused": refused.status, "run": unwritten }));
    // Carl wrote its code: even gone, it reads none again
    anyhow::ensure!(carl_in()?.status == 200, "Carl in her dashboard again");
    let wrote = api.signed(&carl, "POST", &format!("/api/f/{dash}/files"), Some(&json!({ "files": [{ "path": "site/carl.txt", "text": "Carl's\n" }] })))?;
    anyhow::ensure!(wrote.status == 200, "Carl wrote a file: {wrote}");
    anyhow::ensure!(carl_out()?.status == 200, "Carl removed again");
    let others = read("r8", &notes, "items")?;
    s.ok("once someone else wrote its code, it reads none of her apps, even with them gone", alone(&others), &others);
    // the same through the app's own job: Dave, an editor of her second dashboard
    let (dash2, _) = jobs_fragment(s, api, &ana, "dash2", |_| {})?;
    let r = api.signed(&ana, "PUT", &format!("/api/f/{dash2}/visibility"), Some(&json!({ "visibility": "members" })))?;
    anyhow::ensure!(r.status == 200, "{dash2} members only: {r}");
    let dave = api.person()?;
    let dave_id = api.identity(&dave)?;
    anyhow::ensure!(api.share(&dash2, &dave_id, "editor")?.status == 200, "Dave in her second dashboard");
    let put = api.op(&dave, &dash2, "put_file", "d1", json!({ "path": "site/dave.txt", "text": "Dave's\n" }))?;
    anyhow::ensure!(put.status == 200, "Dave's job started: {put}");
    let put = settle(api, &dave, &dash2, started(&put), &["succeeded", "held"], long);
    anyhow::ensure!(api.signed(&ana, "DELETE", &format!("/api/f/{dash2}/members/{dave_id}"), None)?.status == 200, "Dave removed");
    let r = api.op(&ana, &dash2, "reads", "r9", json!({ "fragment": notes, "op": "items", "input": {} }))?;
    anyhow::ensure!(r.status == 200, "the read started: {r}");
    let by_job = settle(api, &ana, &dash2, started(&r), &["succeeded", "held"], long);
    s.ok("code someone else wrote through the app's own job counts as theirs too", put["status"] == "succeeded" && alone(&by_job), json!({ "put": put, "read": by_job }));
    // the route, asked by someone who can't see her notes: no kind told
    let asked = |op: &str| api.signed(&carl, "POST", &format!("/api/f/{notes}/reads/{op}"), Some(&json!({ "id": "c1", "input": {} })));
    let (mutation, missing) = (asked("save")?, asked("no_such_op")?);
    s.ok(
        "asked by Carl, who can't see her notes, a mutation and a missing operation answer alike",
        mutation.status == missing.status && mutation.status >= 400 && !mutation.message().contains("is no query"),
        json!({ "mutation": [mutation.status, mutation.message()], "missing": [missing.status, missing.message()] }),
    );
    Ok(())
}

/// Goal (FIN-1121; FIN-1277): generic cross-fragment `job.invoke` (with
/// explicit per-target grants, target-life binding, and
/// `job.files.writeBatch`) works across arbitrary fragments, for everyone
/// its owner shares the app with (its owner's agents too, held or not), and
/// fails closed on a link, recreation or missing grant.
fn invokes_with_grants(s: &mut Suite, api: &Api) -> Result<()> {
    let long = Duration::from_secs(40);
    let (ana, carl) = (api.person()?, api.person()?);
    let ((src, _), (dst, _), (carls, _)) = (
        jobs_fragment(s, api, &ana, "invsrc", |_| {})?,
        jobs_fragment(s, api, &ana, "invdst", |_| {})?,
        jobs_fragment(s, api, &carl, "invcarl", |_| {})?,
    );
    for (keys, name) in [(&ana, &src), (&ana, &dst), (&carl, &carls)] {
        let r = api.signed(keys, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?;
        anyhow::ensure!(r.status == 200, "{name} members only: {r}");
    }
    // Granting a private fragment Ana cannot access and a nonexistent fragment return the same 403 (no existence oracle).
    let bad_private = api.signed(&ana, "PUT", &format!("/api/f/{src}/grants"), Some(&json!({ "target": carls, "op": "save" })))?;
    let bad_missing = api.signed(&ana, "PUT", &format!("/api/f/{src}/grants"), Some(&json!({ "target": "no-such--aaaa", "op": "save" })))?;
    s.ok(
        "granting an inaccessible or nonexistent target fails uniformly (no existence oracle)",
        bad_private.status == 403 && bad_missing.status == 403,
        json!({ "private": bad_private.status, "missing": bad_missing.status }),
    );

    // Grant src -> dst/save (mutation) and src -> dst/put_batch (job with wait: true).
    anyhow::ensure!(api.signed(&ana, "PUT", &format!("/api/f/{src}/grants"), Some(&json!({ "target": dst, "op": "save" })))?.status == 200, "grant save");
    anyhow::ensure!(api.signed(&ana, "PUT", &format!("/api/f/{src}/grants"), Some(&json!({ "target": dst, "op": "put_batch" })))?.status == 200, "grant put_batch");
    let invoke = |id: &str, op: &str, input: Value, wait: bool| -> Result<Value> {
        let r = api.op(&ana, &src, "invokes", id, json!({ "fragment": dst, "op": op, "input": input, "wait": wait }))?;
        anyhow::ensure!(r.status == 200, "start invoke {id}: {r}");
        Ok(settle(api, &ana, &src, started(&r), &["succeeded", "held", "blocked"], long))
    };
    let mut_run = invoke("inv-mut", "save", json!({ "texts": ["via-invoke"], "source": "chute" }), false)?;
    let batch_run = invoke(
        "inv-batch",
        "put_batch",
        json!({ "writes": [
            { "path": "batch/a.txt", "content": "alpha\n", "expect": null },
            { "path": "batch/b.txt", "content": "beta\n", "expect": null }
        ] }),
        true,
    )?;
    // Re-running put_batch with expect: null on existing files fails cleanly with conflict.
    let conflict_run = invoke(
        "inv-batch-conflict",
        "put_batch",
        json!({ "writes": [
            { "path": "batch/a.txt", "content": "overwrite\n", "expect": null }
        ] }),
        true,
    )?;
    let a_file = api.signed(&ana, "GET", &format!("/api/f/{dst}/file?path=batch/a.txt"), None)?;
    let b_file = api.signed(&ana, "GET", &format!("/api/f/{dst}/file?path=batch/b.txt"), None)?;
    let dst_batch_runs = runs(api, &ana, &dst, "&op=put_batch");
    s.ok(
        "job.invoke runs granted mutations and waits on granted batch file-write jobs (without re-invoking while polling), enforcing expect: null",
        mut_run["status"] == "succeeded"
            && mut_run["output"]["saved"] == 1
            && batch_run["status"] == "succeeded"
            && batch_run["output"]["commit"].as_str().is_some_and(|c| !c.is_empty())
            && conflict_run["status"] == "held"
            && conflict_run["error"].as_str().is_some_and(|e| e.contains("conflict:"))
            && dst_batch_runs.len() == 2
            && a_file.text == "alpha\n"
            && b_file.text == "beta\n",
        json!({ "mut": mut_run, "batch": batch_run, "conflict": conflict_run, "dstRuns": dst_batch_runs.len(), "a": a_file.text, "b": b_file.text }),
    );

    // What Ana lent `src` works for the people she shares it with (FIN-1277,
    // `permit::may_use`): Carl, an editor, invokes through it; once removed,
    // he starts nothing there.
    anyhow::ensure!(api.share(&src, carl.pubkey_hex(), "editor")?.status == 200, "share src with carl");
    let carl_start = api.op(&carl, &src, "invokes", "inv-carl", json!({ "fragment": dst, "op": "save", "input": { "texts": ["by-carl"], "source": "carl" }, "wait": false }))?;
    anyhow::ensure!(carl_start.status == 200, "carl starts invoke: {carl_start}");
    let carls = settle(api, &ana, &src, started(&carl_start), &["succeeded", "held", "blocked"], long);
    anyhow::ensure!(api.signed(&ana, "DELETE", &format!("/api/f/{src}/members/{}", carl.pubkey_hex()), None)?.status == 200, "remove carl");
    let gone = api.op(&carl, &src, "invokes", "inv-carl-gone", json!({ "fragment": dst, "op": "save", "input": { "texts": ["after-removal"], "source": "carl" }, "wait": false }))?;
    let dst_items = api.op(&ana, &dst, "items", "q-after-carl", json!({}))?;
    s.ok(
        "an app's grant works for the people its owner shares it with, and someone removed starts nothing there",
        carls["status"] == "succeeded" && dst_items.text.contains("by-carl") && (400..500).contains(&gone.status) && !dst_items.text.contains("after-removal"),
        json!({ "carl": carls, "removed": gone.status, "dstItems": dst_items.body }),
    );

    // Her agent, held or not, uses the app's grant, which it holds none of
    // itself: the app holds what she lent it.
    let (agent, agent_id) = api.own_agent(&ana)?;
    anyhow::ensure!(api.signed(&ana, "PUT", &format!("/api/f/{src}/members/{agent_id}"), Some(&json!({ "role": "editor" })))?.status == 200, "add ana agent to src");
    anyhow::ensure!(api.signed(&ana, "PUT", &format!("/api/identities/{agent_id}/held"), Some(&json!({ "held": "editor" })))?.status == 200, "hold ana agent");
    let held_start = api.op(&agent, &src, "invokes", "inv-agent-held", json!({ "fragment": dst, "op": "save", "input": { "texts": ["held-agent"], "source": "agent" }, "wait": false }))?;
    anyhow::ensure!(held_start.status == 200, "held agent starts invoke: {held_start}");
    let held_run = settle(api, &ana, &src, started(&held_start), &["succeeded", "held", "blocked"], long);
    anyhow::ensure!(api.signed(&ana, "PUT", &format!("/api/identities/{agent_id}/held"), Some(&json!({ "held": null })))?.status == 200, "unhold ana agent");
    let dst_items_agent = api.op(&ana, &dst, "items", "q-after-agent", json!({}))?;
    s.ok(
        "her agent uses the app's grant through the app, held or not",
        held_run["status"] == "succeeded" && dst_items_agent.text.contains("held-agent"),
        json!({ "held": held_run, "dstItems": dst_items_agent.body }),
    );

    // Shared by link, it holds no lend: its grants stop, saying why, and
    // none is given; members only again, they go on.
    anyhow::ensure!(api.signed(&ana, "PUT", &format!("/api/f/{src}/visibility"), Some(&json!({ "visibility": "link" })))?.status == 200, "src by link");
    let linked = invoke("inv-linked", "save", json!({ "texts": ["by-link"], "source": "chute" }), false)?;
    let regrant = api.signed(&ana, "PUT", &format!("/api/f/{src}/grants"), Some(&json!({ "target": dst, "op": "items" })))?;
    anyhow::ensure!(api.signed(&ana, "PUT", &format!("/api/f/{src}/visibility"), Some(&json!({ "visibility": "members" })))?.status == 200, "src members only again");
    let again = invoke("inv-members-again", "save", json!({ "texts": ["members-again"], "source": "chute" }), false)?;
    s.ok(
        "shared by link, an app's grants stop and none is given, each saying why; members only again, they go on",
        linked["status"] == "held"
            && linked["error"].as_str().is_some_and(|e| e.contains("shared by link or public"))
            && regrant.status == 403
            && regrant.message().contains("shared by link or public")
            && again["status"] == "succeeded",
        json!({ "linked": linked, "regrant": [regrant.status, regrant.message()], "again": again }),
    );

    // Target recreation invalidates the grant (bound to target_life, not name).
    anyhow::ensure!(api.signed(&ana, "DELETE", &format!("/api/f/{dst}"), None)?.status == 200, "delete dst");
    let recreated = s.create(api, &ana, &dst)?;
    ship(s, &recreated, JOBS_APP, JOBS_JSON);
    let after_recreate = invoke("inv-recreated", "save", json!({ "texts": ["stale"], "source": "chute" }), false)?;
    s.ok(
        "deleting and recreating a target fragment invalidates existing cross-fragment grants",
        after_recreate["status"] == "held" && after_recreate["error"].as_str().is_some_and(|e| e.contains("recreated")),
        &after_recreate,
    );
    Ok(())
}

/// Goal: a run queued while the alarm's pass works starts before that
/// pass's card shot (a browser's seconds), never after it (#1467's full
/// e2e: a brain's run, queued as a pass began its shot, waited it out and
/// started with a later run, which took its pages from it). The pass held
/// where it chooses the shot (`hold-card`), the app deployed so its card
/// is due, and a run queued, then let go: the run starts before the card
/// is made. The hold goes on before the deploy wants the card, so no pass
/// shoots it unheld, and the fragment's first card is the one the held
/// pass chose about. Set after the deploy, the hold raced the deploy's own
/// pass (armed 50 ms on): when that pass came first, it shot the card
/// unheld, and the test took that card for the held pass's.
fn queued_before_a_card(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
    const LABEL: &str = "a run queued while the alarm's pass works starts before that pass's card shot, never after it";
    if !s.shoots_cards() {
        s.skip_card(LABEL);
        return Ok(());
    }
    let wait = Duration::from_secs(30);
    let name = s.named(api, owner, "cardwait")?;
    let c = s.create(api, owner, &name)?;
    let hold = |on: Option<bool>| -> Value {
        let mut extra = json!({});
        if let Some(on) = on {
            extra["on"] = json!(on);
        }
        super::ledger::lever(api, &name, "hold-card", extra).map(|r| r.body).unwrap_or(Value::Null)
    };
    let first_card = || events(api, owner, &name).iter().position(|e| e["kind"] == "card.made");
    hold(Some(true));
    ship(s, &c, JOBS_APP, JOBS_JSON);
    let held = s.eventually(wait, || hold(None)["waiting"] == true);
    let queued = api.op(owner, &name, "count_up", "card-wait", json!({ "n": 1 }))?;
    let id = queued.body["result"]["run"].as_i64().unwrap_or(0);
    hold(Some(false));
    let run = settle(api, owner, &name, id, &["succeeded", "held", "failed", "blocked"], Duration::from_secs(60));
    let shot = s.eventually(Duration::from_secs(60), || first_card().is_some());
    let ev = events(api, owner, &name);
    let started = ev.iter().position(|e| e["kind"] == "run.started" && e["data"]["run"] == id);
    let card = ev.iter().position(|e| e["kind"] == "card.made");
    s.ok(
        LABEL,
        held && shot && run["status"] == "succeeded" && started.is_some() && card.is_some() && started < card,
        json!({ "held": held, "shot": shot, "run": run["status"], "startedAt": started, "cardAt": card }),
    );
    Ok(())
}

/// Goal: a launch answers only into the life it was asked for (the review
/// of #1467). The alarm starts queued runs in one `createBatch`, and
/// while it waits for the answer the fragment may be deleted and its name
/// made again: the new life's first run has the same id and attempt as the
/// old one's. Its batch held as it answers (`hold-launch`), the old life
/// deleted, the name made again and a run queued there, then let go: that
/// run starts and succeeds, never marked started by the old batch.
fn launched_across_lives(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
    let wait = Duration::from_secs(30);
    let (name, _) = jobs_fragment(s, api, owner, "relaunched", |_| {})?;
    let hold = |on: Option<bool>| -> Value {
        let mut extra = json!({});
        if let Some(on) = on {
            extra["on"] = json!(on);
        }
        super::ledger::lever(api, &name, "hold-launch", extra).map(|r| r.body).unwrap_or(Value::Null)
    };
    hold(Some(true));
    let old = api.op(owner, &name, "count_up", "relaunched-old", json!({ "n": 1 }))?;
    let held = s.eventually(wait, || hold(None)["waiting"] == true);
    let deleted = api.signed(owner, "DELETE", &format!("/api/f/{name}"), None)?;
    let c = s.create(api, owner, &name)?;
    ship(s, &c, JOBS_APP, JOBS_JSON);
    let new = api.op(owner, &name, "count_up", "relaunched-new", json!({ "n": 1 }))?;
    hold(Some(false));
    let (old_id, new_id) = (old.body["result"]["run"].as_i64(), new.body["result"]["run"].as_i64());
    let run = settle(api, owner, &name, new_id.unwrap_or(0), &["succeeded", "held", "failed", "blocked"], Duration::from_secs(90));
    s.ok(
        "a fragment deleted and made again while its alarm's launch waits for its batch's answer: the new life's run, its id the old one's, starts and succeeds, never marked started by the old batch",
        held && deleted.status == 200 && old_id.is_some() && old_id == new_id && run["status"] == "succeeded",
        json!({ "held": held, "deleted": deleted.status, "old": old.body, "new": new.body, "run": run }),
    );
    Ok(())
}

/// Goal: an inbox whose code names a secret header (a webhook's own, as
/// Telegram's is) takes a delivery only with that header holding that
/// secret, and its inbox token, which its editors read, admits nothing.
/// Method: the jobs fixture naming one; deliveries before its secret is
/// set, with its token, with a wrong value, and with its secret.
fn inbox_secret(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
    const HOOK: &str = "hook-e2e-4b1d93c0";
    let long = Duration::from_secs(40);
    let (name, c) = jobs_fragment(s, api, owner, "inbox-secret", |m| m["inbox"] = json!({ "header": "x-hook-secret", "secret": "HOOK" }))?;
    let token = c["inboxToken"].as_str().unwrap_or("").to_string();
    let post = |extra: Vec<(&str, String)>| {
        let body = json!({ "source": "hook", "payload": { "items": ["hooked"] } });
        api.call(Call { method: "POST", url: format!("{}/api/f/{name}/inbox", api.base), body: Some(body.to_string().into_bytes()), content_type: Some("application/json"), extra, ..Call::default() })
    };
    let r = post(vec![("x-hook-secret", HOOK.into())])?;
    s.ok("an inbox whose secret is not set takes nothing", r.status == 403 && r.text.contains("x-hook-secret"), &r);
    // its key held only while it is private (FIN-352)
    anyhow::ensure!(api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?.status == 200, "made private");
    let r = api.signed(owner, "PUT", &format!("/api/f/{name}/secrets/HOOK"), Some(&json!({ "value": HOOK, "hosts": ["api.telegram.org"] })))?;
    anyhow::ensure!(r.status == 200, "the inbox's secret: {r}");
    let r = post(vec![("x-fragment-inbox-token", token.clone())])?;
    s.ok("its inbox token, which its editors read, admits nothing", r.status == 403, &r);
    let r = post(vec![("x-hook-secret", format!("{HOOK}x"))])?;
    s.ok("a wrong value in its header admits nothing", r.status == 403 && !r.text.contains(HOOK), &r);
    let r = post(vec![("x-hook-secret", HOOK.into())])?;
    let run = settle(api, owner, &name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], long);
    let items = api.op(owner, &name, "items", "q", json!({}))?;
    s.ok(
        "with its secret in that header, a delivery is taken and its trigger runs",
        r.status == 200 && run["status"] == "succeeded" && items.body["result"] == json!([{ "text": "hooked", "source": "hook" }]),
        json!({ "post": r.body, "run": run, "items": items.body }),
    );
    Ok(())
}

/// Goal: an inbox whose code names an HMAC (Slack's shape: a signature
/// over its time and body, under one of its secrets) takes a delivery
/// only signed by that secret, now, in that header, with that prefix; and
/// its `answer` query says back a URL check's challenge, the platform's
/// own answer otherwise. Nothing refused is stored or runs, a captured
/// delivery re-timed included.
/// Method: the jobs fixture naming one; deliveries before its secret is
/// set, with its token, and signed well and badly in each way.
fn inbox_hmac(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
    const HOOK: &str = "8f742231b10e8888abcd99e2e4b1d93c";
    const CHALLENGE: &str = "3eZbrw1aBm2rZgRNFdxV2595E9CY3gmdALWMmHkvFXO7tYXAYM8P";
    let long = Duration::from_secs(40);
    let hmac = json!({ "secret": "HOOK", "header": "x-hook-signature", "prefix": "v0=", "signed": "v0:{x-hook-time}:{body}", "fresh": "x-hook-time", "within_s": 300 });
    let decl = fragment_core::inbox::HmacDecl::read(&hmac).map_err(anyhow::Error::msg)?;
    let (name, c) = jobs_fragment(s, api, owner, "inbox-hmac", |m| {
        m["operations"]["handshake"] = json!({ "kind": "query" });
        m["inbox"] = json!({ "hmac": hmac, "answer": "handshake" });
    })?;
    let token = c["inboxToken"].as_str().unwrap_or("").to_string();
    let now = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0);
    // signed under `key` at `at`, with `edit` to change its headers after
    type Sent = Vec<(&'static str, String)>;
    let post = |body: &Value, key: &[u8], at: i64, edit: fn(&mut Sent)| {
        let body = body.to_string().into_bytes();
        let at = at.to_string();
        let sig = decl.sign(key, &|h: &str| (h == "x-hook-time").then(|| at.clone()), &body).unwrap_or_default();
        let mut extra = vec![("x-hook-time", at.clone()), ("x-hook-signature", sig)];
        edit(&mut extra);
        api.call(Call { method: "POST", url: format!("{}/api/f/{name}/inbox", api.base), body: Some(body), content_type: Some("application/json"), extra, ..Call::default() })
    };
    let event = json!({ "source": "hook", "payload": { "items": ["signed"] } });
    let check = json!({ "token": "deprecated", "challenge": CHALLENGE, "type": "url_verification" });
    let as_is: fn(&mut Sent) = |_| {};

    let r = post(&check, HOOK.as_bytes(), now(), as_is)?;
    s.ok("an HMAC inbox whose secret is not set takes nothing, its URL check unanswered", r.status == 403 && r.text.contains("x-hook-signature") && !r.text.contains(CHALLENGE), &r);
    anyhow::ensure!(api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "members" })))?.status == 200, "made private");
    let r = api.signed(owner, "PUT", &format!("/api/f/{name}/secrets/HOOK"), Some(&json!({ "value": HOOK, "hosts": ["api.telegram.org"] })))?;
    anyhow::ensure!(r.status == 200, "the inbox's secret: {r}");
    let r = api.call(Call {
        method: "POST",
        url: format!("{}/api/f/{name}/inbox", api.base),
        body: Some(event.to_string().into_bytes()),
        content_type: Some("application/json"),
        extra: vec![("x-fragment-inbox-token", token)],
        ..Call::default()
    })?;
    s.ok("its inbox token, which its editors read, admits nothing", r.status == 403, &r);

    let refusals = [
        ("signed by another secret", post(&event, b"another secret", now(), as_is)?, "does not match"),
        ("a bad signature", post(&event, HOOK.as_bytes(), now(), |e| e[1].1 = format!("v0={}", "0".repeat(64)))?, "does not match"),
        ("a stale time, signed well", post(&event, HOOK.as_bytes(), now() - 600, as_is)?, "too far from now"),
        ("a captured delivery, its time moved to now", post(&event, HOOK.as_bytes(), now() - 600, |e| e[0].1 = (e[0].1.parse::<i64>().unwrap_or(0) + 600).to_string())?, "does not match"),
        ("a time not in digits alone", post(&event, HOOK.as_bytes(), now(), |e| e[0].1 = format!("+{}", e[0].1))?, "digits alone"),
        ("the wrong prefix", post(&event, HOOK.as_bytes(), now(), |e| e[1].1 = e[1].1.replacen("v0=", "v1=", 1))?, "prefix"),
        ("no signature header", post(&event, HOOK.as_bytes(), now(), |e| e.truncate(1))?, "no x-hook-signature header"),
        ("no time header", post(&event, HOOK.as_bytes(), now(), |e| drop(e.remove(0)))?, "no x-hook-time header"),
    ];
    for (what, r, why) in &refusals {
        s.ok(&format!("{what} admits nothing, saying why"), r.status == 403 && r.text.contains(why), r);
    }
    s.ok("nothing refused is stored", records(api, owner, &name, "inbox").is_empty(), json!(records(api, owner, &name, "inbox")));

    let r = post(&event, HOOK.as_bytes(), now(), as_is)?;
    let run = settle(api, owner, &name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held"], long);
    let items = api.op(owner, &name, "items", "q", json!({}))?;
    s.ok(
        "signed well, a delivery is taken, its trigger runs, and a null answer is the platform's own",
        r.status == 200 && r.body["ok"] == true && r.body["seq"] == 1 && run["status"] == "succeeded" && items.body["result"] == json!([{ "text": "signed", "source": "hook" }]),
        json!({ "post": r.body, "run": run, "items": items.body }),
    );
    let r = post(&check, HOOK.as_bytes(), now(), as_is)?;
    let kind = r.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
    s.ok("its answer query says back a URL check's challenge, as text", r.status == 200 && r.text == CHALLENGE && kind.starts_with("text/plain"), format!("{r} ({kind})"));
    let recs = records(api, owner, &name, "inbox");
    s.ok("the URL check is stored as any delivery is", recs.len() == 2 && recs[1]["body"]["payload"]["challenge"] == CHALLENGE, json!(recs));
    Ok(())
}

/// Goal: a secret goes only to the hosts it names, over https (a local
/// fleet's fakes over http: the audit's M3). Method: a fragment of its
/// own, whose secret names the fake's host; a fetch to the same fake by
/// another name, and to a host it names over http; neither reaches
/// anything, and each fails its step saying why.
/// Goal: an app fills `{{KEY}}` from its owner's Vault, bound to it as KEY
/// (FIN-615, PR 12; docs/secrets.md, "A person's Vault"), where it holds no
/// secret of its own by that name, and the value never reaches its code:
/// not in its answer however the vendor writes it back, its run, or a log.
/// Method: an app of Ada's with no `API_KEY` of its own, before and after
/// she lends it one, run by her and by an editor who isn't her; then each
/// way it is not lent (another host, another person's app, its link open,
/// a second binding), and its own coming first.
fn lent(s: &mut Suite, api: &Api, upstream: &Upstream) -> Result<()> {
    let long = Duration::from_secs(40);
    let (ada, bob, ben) = (api.person()?, api.person()?, api.person()?);
    let lent_value = format!("sk-lent-{}", &Keys::generate().pubkey_hex()[..20]);
    let (name, _) = jobs_fragment(s, api, &ada, "lent", |_| {})?;
    // a key is lent only where its owner and the people named are, as one
    // of its own is held (FIN-352)
    let private = |keys: &Keys, app: &str| -> Result<()> {
        let r = api.signed(keys, "PUT", &format!("/api/f/{app}/visibility"), Some(&json!({ "visibility": "members" })))?;
        anyhow::ensure!(r.status == 200, "{app} made members only: {r}");
        Ok(())
    };
    private(&ada, &name)?;
    let spell = |keys: &Keys, app: &str, id: &str, host: &str| -> Result<Value> {
        let url = upstream.url("/spell/{{API_KEY}}").replace("127.0.0.1", host);
        let r = api.op(keys, app, "spell", id, json!({ "url": url }))?;
        Ok(settle(api, keys, app, started(&r), &["succeeded", "held"], long))
    };
    let needs = |run: &Value| run["status"] == "held" && run["error"].as_str().is_some_and(|e| e.contains("This app needs API_KEY. Its owner can lend it from their Vault, or an editor can set the app's own."));
    let before = spell(&ada, &name, "lent-none", "127.0.0.1")?;
    s.ok("an app with no API_KEY of its own, and none lent, fails its fetch saying so", needs(&before), &before);

    let vault = |keys: &Keys, secret: &str, body: Value| api.signed(keys, "PUT", &format!("/api/vault/{secret}"), Some(&body));
    let binds = |app: &str| json!([{ "app": app, "key": "API_KEY" }]);
    let set = vault(&ada, "jobs-key", json!({ "value": lent_value, "hosts": ["127.0.0.1"], "agents": [], "apps": binds(&name) }))?;
    s.ok(
        "its owner lends it a secret of her Vault as API_KEY, for this app alone, answered with its binding, never its value",
        set.status == 200 && set.body["apps"] == binds(&name) && set.body["agents"] == json!([]) && !set.text.contains(&lent_value),
        &set,
    );
    let ran = spell(&ada, &name, "lent-ada", "127.0.0.1")?;
    // the vendor wrote the value back in each spelling (`spellings`): the
    // app's code reads each as its placeholder, and none of them
    let forms = spellings(&[&lent_value, &format!("Bearer {lent_value}")]);
    let unread = |run: &Value| {
        let text = run["output"]["text"].as_str().unwrap_or("");
        run["status"] == "succeeded" && text.lines().count() == forms.len() && text.lines().all(|l| l.contains("{{API_KEY}}")) && forms.iter().all(|f| !text.contains(f.as_str())) && !run.to_string().contains(&lent_value)
    };
    let hit = upstream.hits(&format!("/spell/{lent_value}"));
    s.ok(
        "its fetch is filled from her Vault, and a vendor that writes the value back (each spelling) reaches the app's code as {{API_KEY}}, never the value",
        unread(&ran) && hit.len() == 1 && hit[0].authorization == format!("Bearer {lent_value}"),
        json!({ "run": ran, "hits": hit.len() }),
    );
    let ben_id = api.identity(&ben)?;
    let joined = api.share(&name, &ben_id, "editor")?;
    anyhow::ensure!(joined.status == 200, "ben joins as an editor: {joined}");
    let by_ben = spell(&ben, &name, "lent-ben", "127.0.0.1")?;
    s.ok(
        "an editor who isn't its owner runs it with the key she lent it (her grant to the app), never seeing the value",
        unread(&by_ben) && upstream.hits(&format!("/spell/{lent_value}")).len() == 2,
        &by_ben,
    );
    let elsewhere = spell(&ada, &name, "lent-elsewhere", "localhost")?;
    s.ok(
        "toward a host its Vault doesn't name, nothing is lent, and the step fails naming no host (a viewer reads it)",
        elsewhere["status"] == "held" && elsewhere["error"].as_str().is_some_and(|e| e.contains("lent toward other hosts") && !e.contains("127.0.0.1") && !e.contains("localhost")) && upstream.hits(&format!("/spell/{lent_value}")).len() == 2,
        &elsewhere,
    );
    let second = vault(&ada, "jobs-key-2", json!({ "value": "other-value", "hosts": ["127.0.0.1"], "agents": [], "apps": binds(&name) }))?;
    s.ok("a second secret of hers binding the same app's API_KEY is refused (409), and nothing is written", second.status == 409 && !api.signed(&ada, "GET", "/api/vault", None)?.text.contains("jobs-key-2"), &second);

    // another person's app, named in her Vault: it asks its own owner's
    let (bobs, _) = jobs_fragment(s, api, &bob, "lent-bob", |_| {})?;
    private(&bob, &bobs)?;
    let named = vault(&ada, "for-bob", json!({ "value": "not-bobs", "hosts": ["127.0.0.1"], "agents": [], "apps": binds(&bobs) }))?;
    anyhow::ensure!(named.status == 200, "her Vault names his app: {named}");
    let bob_ran = spell(&bob, &bobs, "lent-bob", "127.0.0.1")?;
    s.ok("another person's app named in her Vault is lent nothing of hers: it asks its own owner's Vault alone", needs(&bob_ran) && upstream.hits("/spell/not-bobs").is_empty(), &bob_ran);

    // its link open: lent nothing until it is members only again (FIN-352)
    let at = |v: &str| api.signed(&ada, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": v })));
    let link = at("link")?;
    let linked = spell(&ada, &name, "lent-link", "127.0.0.1")?;
    let back = at("members")?;
    s.ok(
        "while its link opens it, it is lent nothing, and says to make it members only",
        link.status == 200 && back.status == 200 && linked["status"] == "held" && linked["error"].as_str().is_some_and(|e| e.contains("shared by link or public")) && upstream.hits(&format!("/spell/{lent_value}")).len() == 2,
        &linked,
    );
    // its own comes first
    let own_value = format!("sk-own-{}", &Keys::generate().pubkey_hex()[..20]);
    let own = set_secret(api, &ada, &name, &own_value, &["127.0.0.1"])?;
    anyhow::ensure!(own.status == 200, "its own API_KEY: {own}");
    let mine = spell(&ada, &name, "lent-own", "127.0.0.1")?;
    s.ok(
        "an API_KEY of the app's own fills first, and her Vault is not asked",
        mine["status"] == "succeeded" && upstream.hits(&format!("/spell/{own_value}")).len() == 1 && upstream.hits(&format!("/spell/{lent_value}")).len() == 2,
        &mine,
    );
    // a connector lent a key, then given other code (a fork's): what it was
    // lent while its owner's alone to edit is not the new code's to send,
    // as its own secrets go then (plane.rs)
    let connector = s.named(api, &ada, "lent-tg")?;
    let made = api.create_with(&ada, json!({ "name": connector, "template": "telegram" }))?;
    anyhow::ensure!(made.status == 200, "a Telegram connector: {made}");
    s.owned(&made.body, &ada);
    let tg_value = format!("sk-tg-{}", &Keys::generate().pubkey_hex()[..20]);
    let lent_tg = vault(&ada, "tg-key", json!({ "value": tg_value, "hosts": ["127.0.0.1"], "agents": [], "apps": binds(&connector) }))?;
    anyhow::ensure!(lent_tg.status == 200, "lent to the connector: {lent_tg}");
    ship(s, &made.body, JOBS_APP, JOBS_JSON);
    private(&ada, &connector)?;
    let unmade = spell(&ada, &connector, "lent-unmade", "127.0.0.1")?;
    s.ok(
        "a connector that ran other code is lent nothing its owner's Vault lent it as one, and says so",
        unmade["status"] == "held" && unmade["error"].as_str().is_some_and(|e| e.contains("was a connector")) && upstream.hits(&format!("/spell/{tg_value}")).is_empty(),
        &unmade,
    );
    // a grant is its life's (FIN-678): the app deleted and made again under
    // its name is lent nothing its owner lent the one before, until she
    // sets the secret again, for this one
    let (again, first) = jobs_fragment(s, api, &ada, "lent-again", |_| {})?;
    private(&ada, &again)?;
    let again_value = format!("sk-again-{}", &Keys::generate().pubkey_hex()[..20]);
    let lent_again = vault(&ada, "again-key", json!({ "value": again_value, "hosts": ["127.0.0.1"], "agents": [], "apps": binds(&again) }))?;
    let before_delete = spell(&ada, &again, "again-first", "127.0.0.1")?;
    let deleted = api.signed(&ada, "DELETE", &format!("/api/f/{again}"), None)?;
    let remade = s.create(api, &ada, &again)?;
    ship(s, &remade, JOBS_APP, JOBS_JSON);
    private(&ada, &again)?;
    let after = spell(&ada, &again, "again-remade", "127.0.0.1")?;
    let hits = upstream.hits(&format!("/spell/{again_value}")).len();
    s.ok(
        "an app deleted and made again under its name is lent nothing its owner lent the one before (the grant names the life it was set for)",
        lent_again.status == 200
            && lent_again.body["lives"]["apps"][&again] == first["npub"]
            && before_delete["status"] == "succeeded"
            && deleted.status == 200
            && remade["npub"] != first["npub"]
            && needs(&after)
            && hits == 1,
        json!({ "lent": lent_again.body, "before": before_delete, "deleted": deleted.status, "after": after, "hits": hits }),
    );
    let set_again = vault(&ada, "again-key", json!({ "hosts": ["127.0.0.1"], "agents": [], "apps": binds(&again) }))?;
    let now_its = spell(&ada, &again, "again-set", "127.0.0.1")?;
    s.ok(
        "set again by its owner, with no value, the secret is the new life's, and its fetch is filled",
        set_again.status == 200 && set_again.body["lives"]["apps"][&again] == remade["npub"] && now_its["status"] == "succeeded" && upstream.hits(&format!("/spell/{again_value}")).len() == 2,
        json!({ "set": set_again.body, "run": now_its }),
    );
    // a grant from before lives were kept (a lever leaves every grant of
    // her Vault so) is bound to the life holding its name by the
    // registry's sweep of every person's Vault, as its first use would
    // have bound it, so no use binds one after (FIN-1176)
    let (kept, kept_info) = jobs_fragment(s, api, &ada, "lent-kept", |_| {})?;
    private(&ada, &kept)?;
    let kept_value = format!("sk-kept-{}", &Keys::generate().pubkey_hex()[..20]);
    let lent_kept = vault(&ada, "kept-key", json!({ "value": kept_value, "hosts": ["127.0.0.1"], "agents": [], "apps": binds(&kept) }))?;
    let ada_id = api.identity(&ada)?;
    let lever = |op: &str| api.unsigned("POST", "/api/test/vault", Some(&json!({ "person": ada_id, "op": op })));
    let sweep = |after: Option<&str>| api.unsigned("POST", "/api/test/registry", Some(&json!({ "vaultBinds": after })));
    let lives_of = |secret: &str| -> Value {
        let listed = api.signed(&ada, "GET", "/api/vault", None).map(|r| r.body).unwrap_or(Value::Null);
        listed["secrets"].as_array().and_then(|all| all.iter().find(|x| x["name"] == secret)).map(|x| x["lives"].clone()).unwrap_or(Value::Null)
    };
    let stripped = lever("as-before-lives")?;
    let before = lives_of("kept-key");
    // past every person: the next run asks no one, and the sweep is done
    let past = sweep(Some(&format!("npub1{}", "z".repeat(58))))?;
    let done = s.eventually(Duration::from_secs(30), || sweep(None).is_ok_and(|r| r.body["sweeping"] == false));
    // from just before her: her Vault is asked on the next run
    let from_her = sweep(Some(&ada_id[..ada_id.len() - 1]))?;
    let mut after = Value::Null;
    let bound = s.eventually(Duration::from_secs(30), || {
        after = lives_of("kept-key");
        after["apps"][&kept] == kept_info["npub"]
    });
    let again = lever("bind")?;
    let ran = spell(&ada, &kept, "kept-bound", "127.0.0.1")?;
    s.ok(
        "a grant from before lives were kept is bound to the life holding its name by the registry's sweep of every person's Vault (which ends once past everyone), its app lent it as before; asked again, nothing changes",
        lent_kept.status == 200
            && stripped.status == 200
            && stripped.body["changed"].as_u64() >= Some(1)
            && before == json!({})
            && past.status == 200
            && done
            && from_her.status == 200
            && bound
            && again.status == 200
            && again.body["changed"] == 0
            && ran["status"] == "succeeded"
            && upstream.hits(&format!("/spell/{kept_value}")).len() == 1,
        json!({ "stripped": stripped.body, "before": before, "done": done, "after": after, "again": again.body, "run": ran }),
    );

    let logs = super::vault::logs(s);
    s.ok(
        "no lent value is in any node log",
        !logs.is_empty() && !logs.contains(&lent_value) && !logs.contains(&tg_value) && !logs.contains(&again_value) && !logs.contains(&kept_value),
        format!("{} bytes of logs", logs.len()),
    );
    Ok(())
}

fn secret_hosts(s: &mut Suite, api: &Api, owner: &Keys, upstream: &Upstream) -> Result<()> {
    let long = Duration::from_secs(40);
    let (name, _) = jobs_fragment(s, api, owner, "secret-hosts", |_| {})?;
    let r = set_secret(api, owner, &name, SECRET, &["127.0.0.1"])?;
    anyhow::ensure!(r.status == 200, "secret setup: {r}");
    let reached = upstream.hits("/data").len();
    let other = upstream.url("/data").replace("127.0.0.1", "localhost");
    let r = api.op(owner, &name, "digest", "other-host", json!({ "url": other }))?;
    let elsewhere = settle(api, owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a fetch toward a host the secret does not name fills nothing, and fails its step, naming no host (a viewer reads it)",
        elsewhere["status"] == "held"
            && elsewhere["error"].as_str().is_some_and(|e| e.contains("may not go to this request's host") && !e.contains("127.0.0.1") && !e.contains("localhost")),
        &elsewhere,
    );
    let r = api.op(owner, &name, "digest", "host-header", json!({ "url": upstream.url("/data"), "headers": { "Host": "evil.example" } }))?;
    let rerouted = settle(api, owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a fetch that carries a secret and names another host in a header fills nothing, and fails its step",
        rerouted["status"] == "held" && rerouted["error"].as_str().is_some_and(|e| e.to_ascii_lowercase().contains("sets no host header")),
        &rerouted,
    );
    let r = set_secret(api, owner, &name, SECRET, &["127.0.0.1", "example.com"])?;
    anyhow::ensure!(r.status == 200, "secret hosts: {r}");
    let r = api.op(owner, &name, "digest", "cleartext", json!({ "url": "http://example.com/data" }))?;
    let cleartext = settle(api, owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a fetch toward a host it names, over http, fills nothing, and fails its step",
        cleartext["status"] == "held" && cleartext["error"].as_str().is_some_and(|e| e.contains("https only")),
        &cleartext,
    );
    s.ok("and neither reached anything", upstream.hits("/data").len() == reached, upstream.hits("/data").len() - reached);
    // a URL's secret: checked against its host as its header's is, and
    // never let change where the request goes
    let r = api.op(owner, &name, "digest", "url-elsewhere", json!({ "url": upstream.url("/keyed/{{API_KEY}}/x").replace("127.0.0.1", "localhost") }))?;
    let elsewhere = settle(api, owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok("a secret in the URL toward a host it does not name fills nothing, and fails its step", elsewhere["status"] == "held" && elsewhere["error"].as_str().is_some_and(|e| e.contains("may not go to this request's host")), &elsewhere);
    let r = set_secret(api, owner, &name, "..", &["127.0.0.1"])?;
    anyhow::ensure!(r.status == 200, "secret value: {r}");
    let r = api.op(owner, &name, "digest", "url-moved", json!({ "url": upstream.url("/keyed/{{API_KEY}}/x") }))?;
    let moved = settle(api, owner, &name, started(&r), &["succeeded", "held"], long);
    s.ok(
        "a secret whose value would change where the fetch goes (a `..` segment) is not sent, and fails its step",
        moved["status"] == "held" && moved["error"].as_str().is_some_and(|e| e.contains("would change where this fetch goes")) && upstream.hits("/keyed/x").is_empty() && upstream.hits("/x").is_empty(),
        &moved,
    );
    Ok(())
}

/// Goal: a channel's run shows the record that started it only to a role
/// that may read the channel (the audit's M1: the runs ledger showed an
/// editor-read channel's records to every viewer). Method: `alarms` read
/// by editors, its trigger's run read by a viewer and by an editor; then
/// the app deployed without the channel, when it shows to no one.
fn channel_run_inputs(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
    let viewer = api.person()?;
    let editor = api.person()?;
    let (name, c) = jobs_fragment(s, api, owner, "gated", |m| m["channels"]["alarms"] = json!({ "read": "editor" }))?;
    for (who, role) in [(&viewer, "viewer"), (&editor, "editor")] {
        api.share(&name, who.pubkey_hex(), role)?;
    }
    api.op(owner, &name, "raise", "gated-1", json!({}))?;
    let mut id = 0;
    s.eventually(Duration::from_secs(40), || {
        id = runs(api, owner, &name, "&op=boom").first().and_then(|r| r["id"].as_i64()).unwrap_or(0);
        id > 0
    });
    // `boom` throws: its error, as its input, may hold what the record said
    let held = settle(api, owner, &name, id, &["held"], Duration::from_secs(40));
    let r = api.signed(&viewer, "GET", &format!("/api/f/{name}/channels/alarms"), None)?;
    s.ok("a viewer may not read the editors' channel", r.status == 403, &r);
    let as_viewer = run(api, &viewer, &name, id)?;
    s.ok(
        "a viewer reads that channel's run without its record or its error, marked withheld",
        as_viewer.status == 200
            && as_viewer.body["via"] == "channel"
            && as_viewer.body["trigger"] == "alarms"
            && as_viewer.body.get("input").is_none()
            && as_viewer.body.get("error").is_none()
            && as_viewer.body["withheld"] == true
            && held["status"] == "held",
        format!("{as_viewer} | {held}"),
    );
    let listed = runs(api, &viewer, &name, "&op=boom");
    s.ok(
        "and the runs list withholds its error from a viewer too",
        listed.first().is_some_and(|r| r["id"] == id && r.get("error").is_none() && r["withheld"] == true),
        json!(listed),
    );
    let said: Vec<Value> = events(api, &viewer, &name).into_iter().filter(|e| e["kind"] == "run.held" && e["data"]["run"] == id).collect();
    s.ok(
        "the event log, a viewer's, says it was held, not why",
        said.len() == 1 && said[0]["summary"].as_str().is_some_and(|t| t.contains("withheld") && !t.contains("boom\"") && !t.contains("Error: boom")),
        json!(said),
    );
    let as_editor = run(api, &editor, &name, id)?;
    s.ok(
        "an editor reads it with the record and its error",
        as_editor.body["input"]["channel"] == "alarms"
            && as_editor.body["input"]["record"]["body"] == json!({ "raised": true })
            && as_editor.body["error"].as_str().is_some_and(|e| e.contains("boom"))
            && as_editor.body.get("withheld").is_none(),
        &as_editor,
    );
    s.ok(
        "the record a run is handed is as it was before records said who wrote them: no `author` (FIN-615), so an app's input schema reads it as ever",
        as_editor.body["input"]["record"].is_object() && as_editor.body["input"]["record"].get("author").is_none(),
        &as_editor,
    );
    let mut without: Value = serde_json::from_slice(JOBS_JSON)?;
    if let Some(channels) = without["channels"].as_object_mut() {
        channels.remove("alarms");
    }
    if let Some(triggers) = without["triggers"].as_array_mut() {
        triggers.retain(|t| t["channel"] != "alarms");
    }
    ship(s, &c, JOBS_APP, without.to_string().as_bytes());
    let gone = run(api, &editor, &name, id)?;
    s.ok("with its channel gone, no one reads a run's record", gone.status == 200 && gone.body.get("input").is_none() && gone.body["withheld"] == true, &gone);
    Ok(())
}

/// Scheduled records (docs/api.md, "Scheduled records") on an app: data
/// schedules its editors add at run time, each appending a record to one of
/// its channels as the fragment itself, where its channel trigger runs a
/// job from it. Viewers list them and add none; each bound refused with a
/// typed error (a record that relays someone among them); the same one
/// added again is that one; an install keeps them; due (the `cron-now`
/// lever), one fires once; paused it fires nothing, resumed it fires
/// again; removed, it fires no more; and a
/// fragment keeps at most 32.
/// An installed trigger: each install of new code runs its operation once,
/// as the fragment; asked again, nothing more; cut short by an outage, once
/// after; a bad shape refused at deploy.
fn installed_trigger(s: &mut Suite, api: &Api, long: Duration) -> Result<()> {
    let owner = api.person()?;
    let (name, c) = jobs_fragment(s, api, &owner, "installed", |m| m["triggers"] = json!([{ "installed": true, "run": "tick" }]))?;
    let refresh = || api.signed(&owner, "POST", &format!("/api/f/{name}/refresh"), Some(&json!({})));
    let installs = || runs(api, &owner, &name, "&op=tick").into_iter().filter(|r| r["via"] == "installed").collect::<Vec<_>>();
    let status = api.status(&owner, &name)?;
    let (own, code) = (status.body["npub"].clone(), status.body["code"].clone());
    let first = installs().first().cloned().unwrap_or(Value::Null);
    let done = settle(api, &owner, &name, first["id"].as_i64().unwrap_or(0), &["succeeded", "held", "blocked"], long);
    let ticked = api.op(&owner, &name, "ticks", "q", json!({}))?;
    s.ok(
        "a deploy runs its installed trigger once, as the fragment, with the commit and code it installed",
        installs().len() == 1
            && done["status"] == "succeeded"
            && done["principal"] == own
            && done["depth"] == 0
            && done["trigger"] == code["id"]
            && ticked.body["result"] == json!([{ "ref": "live", "commit": code["sha"], "code": code["id"] }]),
        format!("{done} {ticked}"),
    );
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/triggers"), None)?;
    s.ok("the triggers list names it", r.body["triggers"] == json!([{ "installed": true, "run": "tick", "paused": false }]), &r);
    refresh()?;
    s.deploy(&c);
    s.commit(&c, &[("notes/only-main.md", Some(b"main moves, live does not"))]);
    refresh()?;
    s.ok("asked again, and a move of main alone, it starts nothing more", installs().len() == 1, json!(installs()));

    // an install cut short (code.storage down after live moved) starts
    // nothing; the next refresh installs it whole, and runs it once
    let cut_short = "an install cut short starts nothing; done once reads come back, it runs once";
    let during = if s.store_levers() {
        s.fake.fail_file_reads(true);
        s.commit(&c, &[("README.md", Some(b"v2"))]);
        let during = s.deploy(&c);
        let cut = (installs().len(), api.status(&owner, &name)?.body["code"]["sha"].clone());
        s.fake.fail_file_reads(false);
        refresh()?;
        refresh()?;
        let after = installs();
        let newest = run(api, &owner, &name, after[0]["id"].as_i64().unwrap_or(0))?;
        s.ok(cut_short, cut == (1, code["sha"].clone()) && after.len() == 2 && newest.body["input"]["commit"] == during.as_str(), format!("cut short: {cut:?}; after: {} {newest}", json!(after)));
        during
    } else {
        s.skip_lever(cut_short, "file-read outage");
        s.commit(&c, &[("README.md", Some(b"v2"))]);
        let during = s.deploy(&c);
        let installed = s.eventually(Duration::from_secs(20), || installs().len() == 2);
        s.ok("(with no outage, the deploy installs it and runs it once)", installed, json!(installs()));
        during
    };

    // a bad shape is refused at deploy: the last good code stays, nothing runs
    let mut bad: Value = serde_json::from_slice(JOBS_JSON)?;
    bad["triggers"] = json!([{ "installed": false, "run": "tick" }]);
    s.commit(&c, &[("fragment.json", Some(bad.to_string().as_bytes()))]);
    s.deploy(&c);
    let r = api.status(&owner, &name)?;
    s.ok(
        "an installed trigger that is not true is refused at deploy, the last good code kept, nothing run",
        r.body["code"]["sha"] == during.as_str() && r.body["code"]["error"].as_str().is_some_and(|e| e.contains("installed must be true")) && installs().len() == 2,
        &r,
    );
    Ok(())
}

/// A woke trigger (FIN-372): when someone comes back, its operation runs
/// only if there is something to catch up: main moved since its last
/// triggered run, or that run did not succeed. Nothing changed, a move its
/// files trigger took, or the operation paused, a wake starts nothing; and
/// a wake after one that ran starts none.
fn woke_trigger(s: &mut Suite, api: &Api, long: Duration) -> Result<()> {
    let owner = api.person()?;
    let (name, c) = jobs_fragment(s, api, &owner, "woke", |m| {
        m["triggers"] = json!([{ "woke": true, "run": "tick" }, { "files": "notes/**", "run": "tick" }])
    })?;
    let woke = || runs(api, &owner, &name, "&op=tick").into_iter().filter(|r| r["via"] == "woke").collect::<Vec<_>>();
    let lever = |op: &str| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": op })));
    let refresh = || api.signed(&owner, "POST", &format!("/api/f/{name}/refresh"), Some(&json!({})));
    // someone comes back (as if the object had just started, a request of
    // the owner's) and a run comes: the nth woke run, ended. A request
    // before may have been the wake: its run counts the same.
    let woke_to = |s: &Suite, n: usize| -> bool {
        let _ = lever("woke-reset");
        let _ = api.status(&owner, &name);
        s.eventually(long, || {
            let w = woke();
            w.len() == n && w.iter().all(|r| r["status"] != "queued" && r["status"] != "running")
        })
    };
    // someone comes back and nothing is due: once the wake is decided (its
    // chance spent: the lever says it had it), the woke runs are as they were
    let quiet = |s: &Suite, n: usize| -> bool {
        let _ = lever("woke-reset");
        let _ = api.status(&owner, &name);
        s.eventually(long, || lever("woke-reset").is_ok_and(|r| r.body["had"] == true)) && woke().len() == n
    };

    let first = woke_to(s, 1);
    let own = api.status(&owner, &name)?.body["npub"].clone();
    s.ok("the first wake runs its operation once, as the fragment", first && woke()[0]["status"] == "succeeded" && woke()[0]["principal"] == own, json!(woke()));
    s.ok("a wake with nothing changed since starts nothing", quiet(s, 1), json!(woke()));

    s.commit(&c, &[("other/moved.md", Some(b"main moved where no files trigger looks"))]);
    refresh()?;
    let moved = woke_to(s, 2);
    s.ok("main moved with no run on it: a wake runs it once, and the next none", moved && quiet(s, 2), json!(woke()));

    s.commit(&c, &[("notes/taken.md", Some(b"its files trigger runs it"))]);
    refresh()?;
    let taken = s.eventually(long, || runs(api, &owner, &name, "&op=tick").first().is_some_and(|r| r["via"] == "files" && r["status"] == "succeeded"));
    s.ok("a move its files trigger ran for: a wake starts nothing", taken && quiet(s, 2), json!(runs(api, &owner, &name, "&op=tick")));

    api.signed(&owner, "POST", &format!("/api/f/{name}/pause"), Some(&json!({ "op": "tick", "paused": true })))?;
    s.commit(&c, &[("notes/paused.md", Some(b"moved while paused"))]);
    refresh()?;
    let blocked = s.eventually(long, || runs(api, &owner, &name, "&op=tick").first().is_some_and(|r| r["via"] == "files" && r["status"] == "blocked"));
    s.ok("paused, a wake starts nothing (its run would only be blocked)", blocked && quiet(s, 2), json!(runs(api, &owner, &name, "&op=tick")));
    api.signed(&owner, "POST", &format!("/api/f/{name}/pause"), Some(&json!({ "op": "tick", "paused": false })))?;
    let caught = woke_to(s, 3) && woke()[0]["status"] == "succeeded";
    s.ok("unpaused, the run that did not succeed is caught up by a wake, once", caught && quiet(s, 3), json!(woke()));

    // a wake decides again once the ledger answers, with no wait before
    // the run it starts: held there (a test lever, a latch), a files
    // trigger's run for the move, or a pause, that comes meanwhile is seen
    let hold = |name: &str, on: bool| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "hold-woke", "on": on })));
    let held = |name: &str| api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "woke-held" }))).map(|r| r.body["held"] == true).unwrap_or(false);
    let held_wake = |s: &Suite| -> bool {
        let _ = hold(&name, true);
        let _ = lever("woke-reset");
        let _ = api.status(&owner, &name);
        s.eventually(long, || held(&name))
    };
    let decided = |s: &Suite| -> bool {
        let _ = hold(&name, false);
        s.eventually(long, || !held(&name))
    };
    s.commit(&c, &[("other/held.md", Some(b"main moved where no files trigger looks"))]);
    refresh()?;
    let waiting = held_wake(s);
    s.commit(&c, &[("notes/meanwhile.md", Some(b"its files trigger runs it while the wake waits"))]);
    refresh()?;
    let ran = s.eventually(long, || runs(api, &owner, &name, "&op=tick").first().is_some_and(|r| r["via"] == "files" && r["status"] == "succeeded"));
    s.ok(
        "a files trigger's run that comes while a wake waits for the ledger: the wake starts none",
        waiting && ran && decided(s) && woke().len() == 3,
        json!(runs(api, &owner, &name, "&op=tick")),
    );
    s.commit(&c, &[("other/held-again.md", Some(b"main moved again, no run on it"))]);
    refresh()?;
    let waiting = held_wake(s);
    api.signed(&owner, "POST", &format!("/api/f/{name}/pause"), Some(&json!({ "op": "tick", "paused": true })))?;
    s.ok("a pause that comes while a wake waits for the ledger: the wake starts none (no blocked run)", waiting && decided(s) && woke().len() == 3, json!(woke()));
    api.signed(&owner, "POST", &format!("/api/f/{name}/pause"), Some(&json!({ "op": "tick", "paused": false })))?;
    s.ok("and unpaused, the move is caught up by a wake, once", woke_to(s, 4) && quiet(s, 4), json!(woke()));

    // a run still on it, however old: a newer one that ended (blocked, a
    // files run while paused) does not make a wake due
    let (active, ca) = jobs_fragment(s, api, &owner, "woke-active", |m| {
        m["triggers"] = json!([{ "woke": true, "run": "nap" }, { "files": "notes/**", "run": "nap" }])
    })?;
    let lever2 = |op: &str, extra: Value| {
        let mut body = json!({ "fragment": active, "op": op });
        body.as_object_mut().expect("an object").extend(extra.as_object().cloned().unwrap_or_default());
        api.unsigned("POST", "/api/test/fragment", Some(&body))
    };
    lever2("hold-advances", json!({ "on": true }))?;
    let older = started(&api.op(&owner, &active, "nap", "older", json!({ "ms": 100 }))?);
    let running = s.eventually(long, || lever2("advance-held", json!({})).is_ok_and(|r| r.body["run"] == older));
    api.signed(&owner, "POST", &format!("/api/f/{active}/pause"), Some(&json!({ "op": "nap", "paused": true })))?;
    s.commit(&ca, &[("notes/newer.md", Some(b"a files run, blocked while paused"))]);
    api.signed(&owner, "POST", &format!("/api/f/{active}/refresh"), Some(&json!({})))?;
    let newer = s.eventually(long, || runs(api, &owner, &active, "&op=nap").first().is_some_and(|r| r["via"] == "files" && r["status"] == "blocked"));
    api.signed(&owner, "POST", &format!("/api/f/{active}/pause"), Some(&json!({ "op": "nap", "paused": false })))?;
    // the wake, held were anything due: once it has had its chance, it never waited
    let _ = hold(&active, true);
    let _ = lever2("woke-reset", json!({}));
    let _ = api.status(&owner, &active);
    let had = s.eventually(long, || lever2("woke-reset", json!({})).is_ok_and(|r| r.body["had"] == true));
    let never_held = !held(&active);
    let _ = hold(&active, false);
    let woke_active = runs(api, &owner, &active, "&op=nap").into_iter().filter(|r| r["via"] == "woke").count();
    s.ok(
        "an older run still running, a newer one ended blocked: a wake starts none",
        running && newer && had && never_held && woke_active == 0,
        json!(runs(api, &owner, &active, "&op=nap")),
    );
    lever2("hold-advances", json!({ "on": false }))?;
    let _ = settle(api, &owner, &active, older, &["succeeded", "held"], long);
    Ok(())
}

/// What a later release writes, this one reads and leaves alone: a
/// trigger of a kind it does not know starts nothing and is listed nowhere
/// (the cron beside it keeps its next time), and a run of a via it does not
/// know is listed as written.
fn future_rows(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let (name, c) = jobs_fragment(s, api, &owner, "future", |m| {
        m["triggers"] = json!([{ "files": "notes/**", "run": "tick" }, { "cron": "0 0 1 1 *", "run": "tick" }])
    })?;
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "future-rows" })))?;
    s.ok("(the test fleet stores a trigger and a run as a later release may)", r.status == 200 && r.body["triggers"] == 1, &r);
    let future_run = r.body["run"].as_i64().unwrap_or(0);
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/triggers"), None)?;
    let listed = r.body["triggers"].as_array().cloned().unwrap_or_default();
    s.ok(
        "the triggers list leaves out a kind it does not know; the cron beside it keeps its next time",
        r.status == 200 && listed.len() == 1 && listed[0]["cron"] == "0 0 1 1 *" && listed[0]["nextAt"].is_i64(),
        &r,
    );
    let moved = s.commit(&c, &[("notes/after.md", Some(b"a path the unknown trigger matched"))]);
    let again = api.signed(&owner, "POST", &format!("/api/f/{name}/refresh"), Some(&json!({})))?;
    let main = api.status(&owner, &name)?.body["pins"]["main"].clone();
    let ticks = runs(api, &owner, &name, "&op=tick");
    s.ok(
        "a move of main is followed as ever, and the unknown trigger starts nothing",
        again.status == 200 && main == moved.as_str() && ticks.iter().all(|r| r["via"] != "files"),
        format!("{again}; main {main}; {}", json!(ticks)),
    );
    let listed = ticks.iter().find(|r| r["id"] == future_run).cloned().unwrap_or(Value::Null);
    let one = run(api, &owner, &name, future_run)?;
    s.ok(
        "a run of a via it does not know is listed, and read, as written",
        listed["via"] == "future" && listed["status"] == "succeeded" && one.status == 200 && one.body["via"] == "future",
        format!("{listed} {one}"),
    );
    Ok(())
}

/// A channel trigger's `kinds` (FIN-747): it starts a run for a record
/// whose body's `kind` is one of them, a string, and for no other: not
/// another kind, none, nor a number or a boolean that reads as one of
/// them; listed in its manifest's order. A run is started as its record is
/// appended, so the runs are there once the posts are answered.
fn trigger_kinds(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let (name, _) = jobs_fragment(s, api, &owner, "kinds", |m| {
        m["channels"]["pings"] = json!({ "read": "viewer", "post": "owner" });
        m["triggers"].as_array_mut().expect("the fixture's triggers").push(json!({ "channel": "pings", "kinds": ["turn.prompt", "1"], "run": "tick" }));
    })?;
    let listed = api.signed(&owner, "GET", &format!("/api/f/{name}/triggers"), None)?;
    let mine = listed.body["triggers"].as_array().and_then(|l| l.iter().find(|t| t["channel"] == "pings").cloned()).unwrap_or_default();
    let mut posted = vec![];
    for (i, body) in [json!({ "kind": 1 }), json!({ "kind": true }), json!({ "kind": "turn.start" }), json!({ "text": "no kind" }), json!({ "kind": "1" }), json!({ "kind": "turn.prompt" })].into_iter().enumerate() {
        let r = api.signed(&owner, "POST", &format!("/api/f/{name}/channels/pings"), Some(&json!({ "id": format!("k{i}"), "body": body })))?;
        posted.push(r.status);
    }
    let ticked: Vec<Value> = runs(api, &owner, &name, "&op=tick").into_iter().filter(|r| r["trigger"] == "pings").collect();
    let seqs: Vec<i64> = records(api, &owner, &name, "pings").iter().filter(|r| r["body"]["kind"] == "1" || r["body"]["kind"] == "turn.prompt").filter_map(|r| r["seq"].as_i64()).collect();
    s.ok(
        "a channel trigger that names kinds starts a run for a record of one of them alone, by its body's kind as a string, and lists them in order",
        mine["kinds"] == json!(["turn.prompt", "1"]) && posted.iter().all(|s| *s == 200) && ticked.len() == 2 && seqs.len() == 2,
        json!({ "trigger": mine, "posted": posted, "runs": ticked, "matching": seqs }),
    );
    Ok(())
}

fn scheduled_records(s: &mut Suite, api: &Api, long: Duration) -> Result<()> {
    let (owner, editor, viewer, stranger) = (api.person()?, api.person()?, api.person()?, api.person()?);
    let (name, c) = jobs_fragment(s, api, &owner, "schedules", |m| {
        m["channels"]["pings"] = json!({ "read": "viewer", "post": "editor" });
        m["channels"]["desk"] = json!({ "read": "viewer", "post": "owner" });
        m["channels"]["work"] = json!({ "read": "viewer", "post": "editor", "from": "agent" });
        m["triggers"].as_array_mut().expect("the fixture's triggers").push(json!({ "channel": "pings", "run": "ingest" }));
    })?;
    for (who, role) in [(&editor, "editor"), (&viewer, "viewer")] {
        api.share(&name, who.pubkey_hex(), role)?;
    }
    let (own, editor_id, own_owner) = (api.status(&owner, &name)?.body["npub"].as_str().unwrap_or("").to_string(), api.identity(&editor)?, api.identity(&owner)?);
    let path = format!("/api/f/{name}/schedules");
    let list = || api.signed(&owner, "GET", &path, None).ok().and_then(|r| r.body["schedules"].as_array().cloned()).unwrap_or_default();
    let add = |who: &Keys, cron: &str, channel: &str, record: Value| api.signed(who, "POST", &path, Some(&json!({ "cron": cron, "channel": channel, "record": record })));
    let pinged = || records(api, &owner, &name, "pings");
    let water = json!({ "source": "schedule", "payload": "water the plants" });

    let (seen, added, stranger_seen) = (api.signed(&viewer, "GET", &path, None)?, add(&viewer, "0 0 1 1 *", "pings", water.clone())?, api.signed(&stranger, "GET", &path, None)?);
    s.ok(
        "a viewer lists its scheduled records and adds none (403); a stranger lists none",
        seen.status == 200 && seen.body["schedules"] == json!([]) && added.status == 403 && stranger_seen.status == 403,
        json!([seen.body, added.body, stranger_seen.body]),
    );
    let big = json!({ "t": "w".repeat(limits::RECORD_SCHEDULE_BODY_MAX_BYTES) });
    // the fragment's own key is no member, so a computer's bridge would take it as an agent's owner's
    let relaying = json!({ "text": "water the plants", "relayed": { "via": "simplex", "for": editor_id, "agent": name } });
    let refusals = [
        ("not five fields", "0 * * *", "pings", water.clone(), 400, "five fields"),
        ("every 5 minutes", "*/5 * * * *", "pings", water.clone(), 400, "at most every 15 minutes"),
        ("a record past 4 KiB", "0 * * * *", "pings", big, 413, "at most 4096"),
        ("a channel it does not declare", "0 * * * *", "nowhere", water.clone(), 400, "declares no channel"),
        ("the platform's own", "0 * * * *", "events", water.clone(), 400, "takes no posts"),
        ("a channel that takes no posts", "0 * * * *", "feed", water.clone(), 400, "takes no posts"),
        ("a channel only one kind of member posts on", "0 * * * *", "work", water.clone(), 400, "only its members of one kind"),
        ("a channel only its owner posts on", "0 * * * *", "desk", water.clone(), 403, "needs the owner role"),
        ("a record that relays someone, as a post would be", "0 0 1 1 *", "pings", relaying, 403, "relays no one"),
        // the fragment's own key is asked nothing: a fire would answer for no one (docs/api.md, Questions and answers)
        ("a record that answers a question", "0 0 1 1 *", "pings", json!({ "kind": "prompt_response", "option": "yes", "answers": { "channel": "pings", "seq": 1 } }), 403, "answers no question"),
    ];
    let (mut each, mut said) = (true, vec![]);
    for (why, cron, channel, record, status, says) in refusals {
        let r = add(&editor, cron, channel, record)?;
        let code = match status {
            413 => "too_large",
            403 => "forbidden",
            _ => "invalid_request",
        };
        each &= r.status == status && r.error() == code && r.message().contains(says);
        said.push(json!({ "why": why, "status": r.status, "body": r.body }));
    }
    s.ok("its bounds refuse a schedule with a typed error saying which, and keep nothing", each && list().is_empty(), json!(said));

    // an editor adds one, due next new year: only the lever makes it due
    let r = add(&editor, "0 0 1 1 *", "pings", water.clone())?;
    let first = r.body["schedule"].clone();
    let id = first["id"].as_i64().unwrap_or(0);
    s.ok(
        "an editor schedules a record on one of its channels: its schedule in words, when it fires next, who added it",
        r.status == 200
            && r.body["replayed"] == false
            && id > 0
            && first["said"] == "every year on January 1 at 00:00 UTC"
            && first["channel"] == "pings"
            && first["record"] == water
            && first["createdBy"] == editor_id.as_str()
            && first["paused"] == false
            && first["nextAt"].as_i64().is_some_and(|n| n > now_ms()),
        &r,
    );
    let again = add(&editor, " 0 0 1 1  * ", "pings", json!({ "payload": "water the plants", "source": "schedule" }))?;
    s.ok(
        "the same schedule added again by its asker is that one, added once (its cron's spacing and its record's key order aside)",
        again.status == 200 && again.body["replayed"] == true && again.body["schedule"]["id"] == id && list().len() == 1,
        &again,
    );
    s.commit(&c, &[("site/index.html", Some(b"<p>a new install</p>\n"))]);
    s.deploy(&c);
    s.ok("an install of new code keeps it (its code's cron triggers are made again; its records' schedules are its data)", list() == vec![first.clone()], json!(list()));

    // due: it appends its record as the fragment, once, and the trigger's job runs from it
    let before = pinged().len();
    let lever = cron_now(api, &name)?;
    let ran = s.eventually(long, || runs(api, &owner, &name, "&op=ingest").iter().any(|r| r["via"] == "channel" && r["trigger"] == "pings" && r["status"] == "succeeded"));
    let recs = pinged();
    s.ok(
        "due, it appends its record on its channel, once, as the fragment itself, stamping its schedule id",
        lever.body["records"] == 1
            && recs.len() == before + 1
            && recs.last().is_some_and(|x| x["principal"] == own.as_str() && x["body"] == water && x["schedule"] == json!(id)),
        json!({ "lever": lever.body, "records": recs }),
    );
    let items = api.op(&owner, &name, "items", "q", json!({}))?;
    s.ok(
        "and the channel's trigger runs its job from it, as any record's",
        ran && items.body["result"].as_array().is_some_and(|l| l.iter().any(|x| x == &json!({ "text": "water the plants", "source": "schedule" }))),
        &items,
    );
    let moved = list().into_iter().next().unwrap_or_default();
    s.ok("then it moves on to its next minute, and says when it last fired", moved["nextAt"] == first["nextAt"] && moved["lastAt"].is_i64(), &moved);

    // paused it fires nothing; resumed it fires again; removed, no more
    let put = |who: &Keys, paused: bool| api.signed(who, "PUT", &format!("{path}/{id}"), Some(&json!({ "paused": paused })));
    let (by_viewer, p, p2) = (put(&viewer, true)?, put(&editor, true)?, put(&editor, true)?);
    let before = pinged().len();
    let lever = cron_now(api, &name)?;
    std::thread::sleep(Duration::from_secs(3));
    s.ok(
        "paused by an editor (a viewer may not), it names no next time, and fires nothing",
        by_viewer.status == 403 && p.status == 200 && p.body["schedule"]["paused"] == true && p.body["schedule"].get("nextAt").is_none() && p2.body == p.body && lever.body["records"] == 0 && pinged().len() == before,
        json!({ "viewer": by_viewer.body, "paused": p.body, "lever": lever.body }),
    );
    let resumed = put(&editor, false)?;
    let lever = cron_now(api, &name)?;
    let fired = s.eventually(long, || pinged().len() == before + 1);
    s.ok("resumed, it fires again", resumed.body["schedule"]["paused"] == false && lever.body["records"] == 1 && fired, json!({ "resumed": resumed.body, "lever": lever.body }));

    // FIN-1081: edit a schedule's cron and record in place; subsequent fire appends the updated body under the same id
    let edited_water = json!({ "source": "schedule", "payload": "water the herbs" });
    let empty_edit = api.signed(&editor, "PUT", &format!("{path}/{id}"), Some(&json!({})))?;
    let viewer_edit = api.signed(&viewer, "PUT", &format!("{path}/{id}"), Some(&json!({ "record": edited_water })))?;
    let bad_cron_edit = api.signed(&editor, "PUT", &format!("{path}/{id}"), Some(&json!({ "cron": "*/5 * * * *" })))?;
    let edited = api.signed(&editor, "PUT", &format!("{path}/{id}"), Some(&json!({ "cron": "0 12 1 1 *", "record": edited_water })))?;
    let before = pinged().len();
    let lever = cron_now(api, &name)?;
    let fired = s.eventually(long, || pinged().len() == before + 1);
    let after_edit = pinged();
    s.ok(
        "an editor edits a schedule in place (empty/bad-cron 400, viewer 403), and its next fire appends the updated record with the same schedule id",
        empty_edit.status == 400
            && viewer_edit.status == 403
            && bad_cron_edit.status == 400
            && edited.status == 200
            && edited.body["schedule"]["id"] == id
            && edited.body["schedule"]["cron"] == "0 12 1 1 *"
            && edited.body["schedule"]["record"] == edited_water
            && lever.body["records"] == 1
            && fired
            && after_edit.last().is_some_and(|x| x["body"] == edited_water && x["schedule"] == json!(id)),
        json!({ "empty": empty_edit.status, "viewer": viewer_edit.status, "bad_cron": bad_cron_edit.status, "edited": edited.body, "last": after_edit.last() }),
    );
    let (by_viewer, rm, gone) = (api.signed(&viewer, "DELETE", &format!("{path}/{id}"), None)?, api.signed(&editor, "DELETE", &format!("{path}/{id}"), None)?, api.signed(&editor, "DELETE", &format!("{path}/{id}"), None)?);
    let before = pinged().len();
    let lever = cron_now(api, &name)?;
    std::thread::sleep(Duration::from_secs(3));
    s.ok(
        "removed by an editor (a viewer may not), it fires no more; removed again, 404",
        by_viewer.status == 403 && rm.status == 200 && rm.body["removed"] == id && gone.status == 404 && lever.body["records"] == 0 && pinged().len() == before && list().is_empty(),
        json!({ "viewer": by_viewer.body, "removed": rm.body, "again": gone.status }),
    );

    // whose ask it is (FIN-720): its maker's, checked again at each fire
    let theirs = json!({ "source": "schedule", "payload": "the editor's" });
    let r = add(&editor, "0 0 1 1 *", "pings", theirs.clone())?;
    let sid = r.body["schedule"]["id"].as_i64().unwrap_or(0);
    let before = pinged().len();
    cron_now(api, &name)?;
    let fired = s.eventually(long, || pinged().len() == before + 1);
    let rec = pinged().last().cloned().unwrap_or_default();
    s.ok(
        "a schedule is its maker's ask: due, its record is the fragment's, written for them (its asker)",
        r.status == 200 && fired && rec["principal"] == own.as_str() && rec["author"] == "platform" && rec["asker"] == editor_id.as_str() && rec["body"] == theirs,
        &rec,
    );
    // early, only on its asker's word: a fire appends it as theirs, so no
    // one else fires it, not even the owner and not even forced
    let fire = |who: &Keys| api.signed(who, "POST", &format!("{path}/{sid}/fire"), Some(&json!({ "force": true })));
    let before = pinged().len();
    let (by_owner, by_viewer) = (fire(&owner)?, fire(&viewer)?);
    let unasked = pinged().len();
    let by_asker = fire(&editor)?;
    let rec = pinged().last().cloned().unwrap_or_default();
    s.ok(
        "a schedule fires early only for its asker: the owner, who did not ask for it, is refused even forced (403), a viewer too, and nothing is appended; its asker fires it, written for them",
        by_owner.status == 403
            && by_owner.message().contains("only for whoever asked for it")
            && by_viewer.status == 403
            && unasked == before
            && by_asker.status == 200
            && by_asker.body["fired"] == true
            && pinged().len() == before + 1
            && rec["asker"] == editor_id.as_str()
            && rec["schedule"] == json!(sid)
            && rec["body"] == theirs,
        json!({ "owner": by_owner.body, "viewer": by_viewer.body, "asker": by_asker.body, "record": rec }),
    );
    // one kept from before askers (its asker unset) is its maker's all the same
    let legacy = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "legacy-schedule", "schedule": sid })))?;
    let before = pinged().len();
    cron_now(api, &name)?;
    let fired = s.eventually(long, || pinged().len() == before + 1);
    let rec = pinged().last().cloned().unwrap_or_default();
    s.ok(
        "one kept from before askers is its maker's ask: it fires written for them",
        legacy.body["schedules"] == 1 && fired && rec["author"] == "platform" && rec["asker"] == editor_id.as_str() && rec["body"] == theirs,
        json!({ "lever": legacy.body, "record": rec }),
    );
    let out = api.signed(&owner, "DELETE", &format!("/api/f/{name}/members/{editor_id}"), None)?;
    let before = pinged().len();
    let lever = cron_now(api, &name)?;
    std::thread::sleep(Duration::from_secs(3));
    let unfired = events(api, &owner, &name).into_iter().rev().find(|e| e["kind"] == "schedule.unfired").unwrap_or_default();
    s.ok(
        "its maker gone from the fragment, it fires no more for them (one from before askers too), saying why; it is kept, for its owner to remove",
        out.status == 200 && pinged().len() == before && unfired["data"]["schedule"] == sid && unfired.to_string().contains("no longer in this fragment") && list().iter().any(|x| x["id"] == sid),
        json!({ "removed": out.status, "lever": lever.body, "pinged": pinged().len() - before, "event": unfired }),
    );
    // the owner's identical one is theirs: it fires, for them
    let mine = add(&owner, "0 0 1 1 *", "pings", theirs.clone())?;
    let oid = mine.body["schedule"]["id"].as_i64().unwrap_or(0);
    cron_now(api, &name)?;
    let fired = s.eventually(long, || pinged().len() == before + 1);
    let rec = pinged().last().cloned().unwrap_or_default();
    s.ok(
        "its owner's identical one, added after its maker left, is theirs and not a replay of the departed maker's: it fires, for them",
        mine.status == 200 && mine.body["replayed"] == false && oid != sid && fired && rec["asker"] == own_owner.as_str() && list().len() == 2,
        json!({ "added": mine.body, "record": rec }),
    );
    api.share(&name, editor.pubkey_hex(), "editor")?;
    cron_now(api, &name)?;
    let back = s.eventually(long, || pinged().len() == before + 3);
    let gone = [sid, oid].map(|id| api.signed(&owner, "DELETE", &format!("{path}/{id}"), None).map(|r| r.status).unwrap_or(0));
    s.ok("back in, the maker's fires for them again, beside the owner's; its owner removes both", back && gone == [200, 200] && list().is_empty(), json!({ "removed": gone }));

    // FIN-1277: its asker's role is `permit::decide`'s, as if they asked
    // now: a person's agent, an editor here on its own, then beside its
    // person (in after it), asks for one as itself; held below the
    // channel's post role, it fires no more for it, saying why; let go, it
    // fires again
    let dana = api.person()?;
    let (helper, helper_id) = api.own_agent(&dana)?;
    let r = api.share(&name, &helper_id, "editor")?;
    anyhow::ensure!(r.status == 200, "the agent an editor here: {r}");
    let r = api.share(&name, dana.pubkey_hex(), "editor")?;
    anyhow::ensure!(r.status == 200, "its person an editor beside it: {r}");
    let hold = |held: Value| api.signed(&dana, "PUT", &format!("/api/identities/{helper_id}/held"), Some(&json!({ "held": held })));
    let its = json!({ "source": "schedule", "payload": "the agent's" });
    let made = add(&helper, "0 0 1 1 *", "pings", its.clone())?;
    let aid = made.body["schedule"]["id"].as_i64().unwrap_or(0);
    let before = pinged().len();
    cron_now(api, &name)?;
    let fired = s.eventually(long, || pinged().len() == before + 1);
    let rec = pinged().last().cloned().unwrap_or_default();
    s.ok(
        "an agent's schedule, asked as itself beside its person, fires written for it",
        made.status == 200 && fired && rec["asker"] == helper_id.as_str() && rec["schedule"] == json!(aid),
        json!({ "added": made.body, "record": rec }),
    );
    let held = hold(json!("viewer"))?;
    let before = pinged().len();
    let lever = cron_now(api, &name)?;
    std::thread::sleep(Duration::from_secs(3));
    let unfired = events(api, &owner, &name).into_iter().rev().find(|e| e["kind"] == "schedule.unfired" && e["data"]["schedule"] == aid).unwrap_or_default();
    s.ok(
        "held at viewer by its person, below the channel's post role, it fires no more for it, saying why, as its own request would be refused",
        held.status == 200 && lever.body["records"] == 1 && pinged().len() == before && unfired.to_string().contains("needs the editor role"),
        json!({ "held": held.body, "lever": lever.body, "pinged": pinged().len() - before, "event": unfired }),
    );
    let freed = hold(Value::Null)?;
    cron_now(api, &name)?;
    let again = s.eventually(long, || pinged().len() == before + 1);
    let gone = api.signed(&owner, "DELETE", &format!("{path}/{aid}"), None)?;
    s.ok("let go, it fires again; its owner removes it", freed.status == 200 && again && gone.status == 200 && list().is_empty(), json!({ "freed": freed.body, "removed": gone.status }));

    // at most 32 a fragment; the same one again at the bound is still that one
    let filled: Vec<i64> = (1..=limits::RECORD_SCHEDULES_MAX).filter_map(|n| add(&editor, "0 0 1 1 *", "pings", json!({ "n": n })).ok().and_then(|r| r.body["schedule"]["id"].as_i64())).collect();
    let (over, still) = (add(&editor, "0 0 1 1 *", "pings", json!({ "n": 0 }))?, add(&editor, "0 0 1 1 *", "pings", json!({ "n": 1 }))?);
    s.ok(
        "a fragment keeps at most 32 scheduled records: the next is refused, saying so, and the same one again is still that one",
        filled.len() == limits::RECORD_SCHEDULES_MAX && over.status == 400 && over.message().contains("the most it may") && still.body["replayed"] == true,
        json!({ "over": over.body, "filled": filled.len() }),
    );
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

pub fn triggers(s: &mut Suite, api: &Api, cron: Option<Result<Option<Cron>, String>>) -> Result<()> {
    if !s.section("triggers", TRIGGERS_NEEDS) {
        return Ok(());
    }
    let cron = match cron {
        Some(Ok(Some(cron))) => cron,
        Some(Err(why)) => anyhow::bail!("the cron fragment was not deployed: {why}"),
        Some(Ok(None)) | None => anyhow::bail!("the cron fragment is deployed whenever the triggers section runs, and was not"),
    };
    let owner = api.person()?;
    let (name, c) = jobs_fragment(s, api, &owner, "triggers", |_| {})?;
    let token = c["inboxToken"].as_str().unwrap_or("").to_string();
    let long = Duration::from_secs(40);
    let own = api.status(&owner, &name)?.body["npub"].as_str().unwrap_or("").to_string();

    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/triggers"), None)?;
    let list = r.body["triggers"].as_array().cloned().unwrap_or_default();
    let r_cron = api.signed(&cron.owner, "GET", &format!("/api/f/{}/triggers", cron.name), None)?;
    let next_at = r_cron.body["triggers"][0]["nextAt"].as_i64();
    s.ok(
        "the triggers list names each one, a cron trigger with its next time (on a minute)",
        list.len() == 4 && list[0] == json!({ "channel": "inbox", "run": "ingest", "paused": false }) && next_at.is_some_and(|at| at % 60_000 == 0),
        format!("{r} {r_cron}"),
    );

    // the inbox: a delivery is a record, and its trigger runs with it
    let r = inbox(api, &name, &token, &json!({ "source": "github", "payload": { "items": ["from the inbox"] } }), None)?;
    let first = r.body["runs"][0].as_i64().unwrap_or(0);
    s.ok("an inbox post answers its record and the runs it started", r.status == 200 && r.body["seq"] == 1 && first > 0, &r);
    let done = settle(api, &owner, &name, first, &["succeeded", "held"], long);
    s.ok("the inbox's job runs as the fragment itself", done["status"] == "succeeded" && done["via"] == "channel" && done["principal"] == own.as_str(), &done);
    let items = api.op(&owner, &name, "items", "q", json!({}))?;
    s.ok("and saved what was delivered", items.body["result"] == json!([{ "text": "from the inbox", "source": "github" }]), &items);
    // its token posts, and asks nothing of what runs here: the quiet
    // question is a door's of its own connector (Codex's check of 5038d9523)
    let asked = api.call(Call { method: "POST", url: format!("{}/api/f/{name}/inbox/quiet", api.base), body: Some(b"{}".to_vec()), content_type: Some("application/json"), extra: vec![("x-fragment-inbox-token", token.clone())], ..Call::default() })?;
    s.ok("an inbox's token asks nothing of what runs there (its quiet question is a door's)", asked.status == 404 && asked.body.get("busy").is_none(), &asked);
    let recs = records(api, &owner, &name, "inbox");
    s.ok("the inbox channel keeps the delivery", recs.len() == 1 && recs[0]["body"]["source"] == "github" && recs[0]["principal"] == "inbox", json!(recs));
    let r = api.call(Call {
        method: "POST",
        url: format!("{}/api/f/{name}/inbox?t={token}", api.base),
        body: Some(b"plain text".to_vec()),
        content_type: Some("text/plain"),
        ..Call::default()
    })?;
    s.ok("the token may come as ?t=, and a body that is not JSON is text", r.status == 200, &r);
    let r = inbox(api, &name, "wrong", &json!({ "payload": 1 }), None)?;
    s.ok("a bad inbox token is 403", r.status == 403, &r);
    // a delivery says how deep in a chain it already is: one at the hop
    // budget runs, one a hop past it is blocked
    let depth = limits::HOP_DEPTH_MAX;
    let r = inbox(api, &name, &token, &json!({ "payload": { "items": ["at the budget"] } }), Some(depth))?;
    let at_budget = settle(api, &owner, &name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held", "blocked"], long);
    let r = inbox(api, &name, &token, &json!({ "payload": { "items": ["past it"] } }), Some(depth + 1))?;
    let past = settle(api, &owner, &name, r.body["runs"][0].as_i64().unwrap_or(0), &["succeeded", "held", "blocked"], long);
    s.ok(
        "a delivery at the hop budget runs; one a hop past it is blocked",
        at_budget["status"] == "succeeded" && at_budget["depth"] == depth && past["status"] == "blocked" && past["depth"] == depth + 1,
        format!("{at_budget} {past}"),
    );

    // a channel trigger that feeds itself runs out the hop budget, the
    // ceiling for every chain (files and jobs count the same hops)
    api.op(&owner, &name, "ping", "loop", json!({}))?;
    let looped = s.eventually(long, || runs(api, &owner, &name, "&op=ping").iter().any(|r| r["status"] == "blocked"));
    // the blocked one past the budget is recorded while the last may still be finishing
    s.eventually(long, || !runs(api, &owner, &name, "&op=ping").iter().any(|r| r["status"] == "running" || r["status"] == "queued"));
    let pings = runs(api, &owner, &name, "&op=ping");
    s.ok(
        "a trigger loop runs to the hop budget, then is blocked",
        looped
            && pings.iter().filter(|r| r["status"] == "succeeded").count() == depth as usize
            && pings[0]["depth"] == depth + 1
            && pings[1]["depth"] == depth
            && pings[1]["status"] == "succeeded",
        json!(pings.iter().map(|r| (r["depth"].clone(), r["status"].clone())).collect::<Vec<_>>()),
    );
    s.ok("the event log says a loop was stopped", events(api, &owner, &name).iter().any(|e| e["kind"] == "cycle.detected"), "no cycle.detected");
    // a page's counts are every run's, of its op's alone when it names one:
    // the SimpleX move's way back counts its connector's unfinished intake
    // so, however many newer runs are past its page (Codex's round on #1541)
    let page = api.signed(&owner, "GET", &format!("/api/f/{name}/runs?op=ping&limit=1"), None)?;
    let of = |status: &str| pings.iter().filter(|r| r["status"] == status).count() as u64;
    s.ok(
        "a page of one run counts every run of its op by status, and its op's alone",
        page.body["runs"].as_array().map(Vec::len) == Some(1) && page.body["counts"] == json!({ "blocked": of("blocked"), "succeeded": of("succeeded") }) && of("succeeded") > 1,
        json!({ "counts": page.body["counts"], "pings": pings.len() }),
    );

    // held runs pause an operation's triggers at the count, not one
    // before; calls still work
    let held = |n: u64| s.eventually(long, || runs(api, &owner, &name, "&op=boom&status=held").len() as u64 == n);
    let paused_ops = || api.signed(&owner, "GET", &format!("/api/f/{name}/runs"), None).map(|r| r.body["paused"].clone()).unwrap_or_default();
    for i in 0..limits::AUTO_PAUSE_HELD - 1 {
        api.op(&owner, &name, "raise", &format!("r{i}"), json!({}))?;
    }
    let below = held(limits::AUTO_PAUSE_HELD - 1) && paused_ops() == json!([]);
    api.op(&owner, &name, "raise", &format!("r{}", limits::AUTO_PAUSE_HELD - 1), json!({}))?;
    let paused = held(limits::AUTO_PAUSE_HELD);
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/runs"), None)?;
    s.ok(
        "held runs auto-pause the operation at the count, not one before",
        below && paused && r.body["paused"] == json!(["boom"]) && r.body["counts"]["held"].as_u64() >= Some(limits::AUTO_PAUSE_HELD),
        &r,
    );
    s.ok("the event log says why", events(api, &owner, &name).iter().any(|e| e["kind"] == "op.auto-paused"), "no op.auto-paused");
    api.op(&owner, &name, "raise", "past-the-count", json!({}))?;
    let blocked = runs(api, &owner, &name, "&op=boom");
    s.ok("a paused operation's trigger records a blocked run", blocked[0]["status"] == "blocked", json!(blocked[0]));
    let r = api.op(&owner, &name, "boom", "manual", json!({}))?;
    s.ok("a paused operation can still be called", r.status == 200 && r.body["result"]["status"] == "queued", &r);
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/pause"), Some(&json!({ "op": "boom", "paused": false })))?;
    s.ok("unpausing starts triggered runs again", r.status == 200 && r.body["paused"] == false, &r);
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/pause"), Some(&json!({ "op": "nope", "paused": true })))?;
    s.ok("pausing an unknown operation is 404", r.status == 404, &r);

    // a move of main that touches a matching file
    s.commit(&c, &[("notes/today.md", Some(b"# today")), ("other.txt", Some(b"x"))]);
    let filed = s.eventually(long, || runs(api, &owner, &name, "&op=tick").iter().any(|r| r["via"] == "files" && r["status"] == "succeeded"));
    let ticked_paths = || -> Vec<Value> {
        api.op(&owner, &name, "ticks", "q", json!({}))
            .map(|r| r.body["result"].as_array().into_iter().flatten().filter(|t| t["ref"] == "main").map(|t| t["paths"].clone()).collect())
            .unwrap_or_default()
    };
    s.ok("a file trigger runs with the matching paths", filed && ticked_paths() == [json!(["notes/today.md"])], json!(ticked_paths()));
    // a move that touches no matching file, then a sentinel move that does:
    // moves are read in order, so once the sentinel's run has ticked the
    // first move's would have too
    s.commit(&c, &[("other.txt", Some(b"y"))]);
    s.commit(&c, &[("notes/sentinel.md", Some(b"# sentinel"))]);
    let sentinel = s.eventually(long, || ticked_paths().contains(&json!(["notes/sentinel.md"])));
    let filed = runs(api, &owner, &name, "&op=tick").iter().filter(|r| r["via"] == "files").count();
    s.ok(
        "a move that touches no matching file starts nothing",
        sentinel && filed == 2 && ticked_paths() == [json!(["notes/today.md"]), json!(["notes/sentinel.md"])],
        format!("{filed} runs from files, ticked {}", json!(ticked_paths())),
    );

    // a trigger step that fails after its record is appended (here after
    // its first run started, before its last): the call fails visibly, the
    // record's delivery goes out, and the same call again starts the rest
    let (fails, _) = jobs_fragment(s, api, &owner, "trigfail", |m| {
        m["triggers"] = json!([{ "channel": "alarms", "run": "tick" }, { "channel": "alarms", "run": "boom" }])
    })?;
    let hook = Upstream::start()?;
    let r = api.signed(&owner, "POST", &format!("/api/f/{fails}/subscriptions"), Some(&json!({ "channel": "alarms", "url": hook.url("/data") })))?;
    s.ok("(the owner subscribes to alarms)", r.status == 200, &r);
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": fails, "op": "fail-triggers", "times": 1 })))?;
    s.ok("(the test fleet fails the fragment's next trigger step before its last run)", r.status == 200, &r);
    let counts = || (records(api, &owner, &fails, "alarms").len(), runs(api, &owner, &fails, "&op=tick").len(), runs(api, &owner, &fails, "&op=boom").len());
    let r = api.op(&owner, &fails, "raise", "once", json!({}))?;
    let after = counts();
    s.ok(
        "a trigger step that fails after the append fails the call: the record stands, its first run started, its last not",
        r.status >= 500 && after == (1, 1, 0),
        format!("{r}; records, tick runs, boom runs: {after:?}"),
    );
    let delivered = s.eventually(Duration::from_secs(10), || !hook.hits("/data").is_empty());
    s.ok("the record's delivery was written before its triggers: it goes out all the same", delivered, hook.hits("/data").len());
    let r = api.op(&owner, &fails, "raise", "once", json!({}))?;
    let after = counts();
    s.ok(
        "the same call again starts the run that did not start, and nothing twice",
        r.status == 200 && r.body["replayed"] == true && after == (1, 1, 1),
        format!("{r}; records, tick runs, boom runs: {after:?}"),
    );

    // an outbox write that fails after its record's append: the call fails
    // visibly and nothing is sent; the same call again writes the record's
    // deliveries (the record was never marked outboxed), and sends it once
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": fails, "op": "fail-outbox", "times": 1 })))?;
    s.ok("(the test fleet fails the fragment's next outbox write)", r.status == 200, &r);
    let sent_before = hook.hits("/data").len();
    let r = api.op(&owner, &fails, "raise", "outbox", json!({}))?;
    let appended = records(api, &owner, &fails, "alarms").len();
    s.ok(
        "an outbox write that fails after the append fails the call, and the record stands",
        r.status >= 500 && appended == 2,
        format!("{r}; records: {appended}"),
    );
    let r = api.op(&owner, &fails, "raise", "outbox", json!({}))?;
    let delivered = s.eventually(Duration::from_secs(10), || hook.hits("/data").len() > sent_before);
    s.ok(
        "a retry writes the record's delivery (it was never marked outboxed) and sends it once",
        r.status == 200 && delivered && records(api, &owner, &fails, "alarms").len() == 2,
        format!("{r}; deliveries since: {}", hook.hits("/data").len() - sent_before),
    );
    // a third call, then a sentinel record through the same subscription:
    // once the sentinel's delivery is in, one the third call wrote would be
    let r = api.op(&owner, &fails, "raise", "outbox", json!({}))?;
    api.op(&owner, &fails, "raise", "sentinel", json!({}))?;
    let (retried, last) = (appended as i64, records(api, &owner, &fails, "alarms").len() as i64);
    let seq_of = |h: &Hit| h.body["record"]["seq"].as_i64();
    let sentinel = s.eventually(Duration::from_secs(10), || hook.hits("/data").iter().any(|h| seq_of(h) == Some(last)));
    let sent = hook.hits("/data").iter().filter(|h| seq_of(h) == Some(retried)).count();
    s.ok(
        "and a third call writes nothing again",
        r.status == 200 && last == retried + 1 && sentinel && sent == 1 && hook.hits("/data").len() == sent_before + 2,
        format!("{r}; the retried record was delivered {sent} times; deliveries since: {}", hook.hits("/data").len() - sent_before),
    );

    // the rate ceiling: an operation's triggers start runs up to their
    // hourly count, and the next one is blocked
    let (busy, busy_c) = jobs_fragment(s, api, &owner, "ceiling", |m| m["triggers"] = json!([{ "channel": "alarms", "run": "tick" }]))?;
    for i in 0..=limits::TRIGGERED_RUNS_PER_HOUR {
        api.op(&owner, &busy, "raise", &format!("b{i}"), json!({}))?;
    }
    let ticks = runs(api, &owner, &busy, "&op=tick");
    let r = api.signed(&owner, "GET", &format!("/api/f/{busy}/runs?limit=1"), None)?;
    s.ok(
        "the triggered run one past the hourly count is blocked and pauses the operation; the last within it ran",
        ticks.len() as u64 == limits::TRIGGERED_RUNS_PER_HOUR + 1 && ticks[0]["status"] == "blocked" && ticks[1]["status"] != "blocked" && r.body["paused"] == json!(["tick"]),
        &r,
    );
    let r = api.signed(&owner, "GET", &format!("/api/f/{busy}/triggers"), None)?;
    s.ok("the triggers list shows the pause on the trigger", r.body["paused"] == json!(["tick"]) && r.body["triggers"][0]["paused"] == true, &r);

    // a connector's own code is no loop: its inbox's deliveries past the
    // hourly count each start a run, and its relay is never paused (the
    // SimpleX door spike: a busy hour paused `intake`, and the connector
    // said nothing until its owner unpaused it). Telegram's, its updates
    // none of a paired account's, so each run only looks and ends.
    let telegram = s.named(api, &owner, "tgpace")?;
    let made = api.create_with(&owner, json!({ "name": telegram, "template": "telegram" }))?;
    anyhow::ensure!(made.status == 200, "making a Telegram connector: {made}");
    s.owned(&made.body, &owner);
    const HOOK: &str = "e2e0c0ffee5ec4e7a9f0b1c2d3e4f5061728394a5b6c7d8e9f001122334455";
    let r = api.signed(&owner, "PUT", &format!("/api/f/{telegram}/secrets/TELEGRAM_WEBHOOK_SECRET"), Some(&json!({ "value": HOOK, "hosts": ["api.telegram.org"] })))?;
    anyhow::ensure!(r.status == 200, "its webhook's secret: {r}");
    let mut taken = 0;
    for update in 0..=limits::TRIGGERED_RUNS_PER_HOUR {
        let body = json!({ "update_id": update }).to_string().into_bytes();
        let extra = vec![("x-telegram-bot-api-secret-token", HOOK.to_string())];
        let r = api.call(Call { method: "POST", url: format!("{}/api/f/{telegram}/inbox", api.base), body: Some(body), content_type: Some("application/json"), extra, ..Call::default() })?;
        taken += usize::from(r.status == 200);
    }
    let intakes = runs(api, &owner, &telegram, "&op=intake");
    let r = api.signed(&owner, "GET", &format!("/api/f/{telegram}/runs?limit=1"), None)?;
    s.ok(
        "a connector's triggers past the hourly count each start a run, and its relay is never paused",
        taken as u64 == limits::TRIGGERED_RUNS_PER_HOUR + 1 && intakes.len() as u64 == limits::TRIGGERED_RUNS_PER_HOUR + 1 && intakes.iter().all(|r| r["status"] != "blocked") && r.body["paused"] == json!([]),
        json!({ "taken": taken, "runs": intakes.len(), "blocked": intakes.iter().filter(|r| r["status"] == "blocked").count(), "paused": r.body["paused"] }),
    );

    // a live commit with no app says nothing about the next code: the
    // pause outlasts it, and the next good deploy comes back paused
    s.commit(&busy_c, &[("app.mjs", None)]);
    s.deploy(&busy_c);
    let r = api.status(&owner, &busy)?;
    s.ok("(a live commit without app.mjs installs no app)", r.body["code"]["sha"].is_null(), &r);
    let r = api.signed(&owner, "GET", &format!("/api/f/{busy}/runs?limit=1"), None)?;
    s.ok("an operation stays paused while live has no app", r.body["paused"] == json!(["tick"]), &r);
    let mut same: Value = serde_json::from_slice(JOBS_JSON)?;
    same["triggers"] = json!([{ "channel": "alarms", "run": "tick" }]);
    ship(s, &busy_c, JOBS_APP, same.to_string().as_bytes());
    let r = api.signed(&owner, "GET", &format!("/api/f/{busy}/triggers"), None)?;
    s.ok("and the app deployed again comes back paused", r.body["paused"] == json!(["tick"]) && r.body["triggers"][0]["paused"] == true, &r);

    // an operation the installed code no longer has loses its pause; one
    // of that name later starts clean
    let mut without: Value = serde_json::from_slice(JOBS_JSON)?;
    without["operations"].as_object_mut().expect("operations").remove("tick");
    without["triggers"] = json!([]);
    ship(s, &busy_c, JOBS_APP, without.to_string().as_bytes());
    let r = api.signed(&owner, "GET", &format!("/api/f/{busy}/runs?limit=1"), None)?;
    s.ok("an operation removed at install is no longer paused", r.status == 200 && r.body["paused"] == json!([]), &r);
    let mut again: Value = serde_json::from_slice(JOBS_JSON)?;
    again["triggers"] = json!([{ "channel": "alarms", "run": "tick" }]);
    ship(s, &busy_c, JOBS_APP, again.to_string().as_bytes());
    let r = api.signed(&owner, "GET", &format!("/api/f/{busy}/triggers"), None)?;
    s.ok("and put back, it starts unpaused", r.body["paused"] == json!([]) && r.body["triggers"][0]["paused"] == false, &r);

    // the inbox cap: records whose runs have not succeeded
    let full = s.named(api, &owner, "inboxcap")?;
    let c2 = s.create(api, &owner, &full)?;
    ship(s, &c2, JOBS_APP, JOBS_JSON);
    api.signed(&owner, "POST", &format!("/api/f/{full}/pause"), Some(&json!({ "op": "ingest", "paused": true })))?;
    let token2 = c2["inboxToken"].as_str().unwrap_or("").to_string();
    let mut refused_at = None;
    for i in 0..=limits::INBOX_PENDING_MAX {
        let r = inbox(api, &full, &token2, &json!({ "payload": i }), None)?;
        if r.status != 200 {
            refused_at = Some((i, r));
            break;
        }
    }
    s.ok(
        "the inbox takes its count of pending records, then answers 429",
        refused_at.as_ref().is_some_and(|(i, r)| *i == limits::INBOX_PENDING_MAX && r.code() == Some(ErrorCode::RateLimited)),
        refused_at.map(|(i, r)| format!("{i}: {r}")).unwrap_or_default(),
    );
    s.ok("the event log says the inbox was full", events(api, &owner, &full).iter().any(|e| e["kind"] == "inbox.rejected"), "no inbox.rejected");

    installed_trigger(s, api, long)?;
    woke_trigger(s, api, long)?;
    future_rows(s, api)?;
    scheduled_records(s, api, long)?;
    trigger_kinds(s, api)?;

    // cron, last: its fragment was deployed before the sections ahead of
    // this one, so a full run has passed a minute boundary by now; alone,
    // this waits for the one after the deploy
    let waited = Instant::now();
    let remaining = Duration::from_secs(70).saturating_sub(cron.deployed.elapsed()).max(Duration::from_secs(10));
    let ticks = || runs(api, &cron.owner, &cron.name, "&op=tick");
    let ticked = s.eventually(remaining, || ticks().iter().any(|r| r["via"] == "cron" && r["status"] == "succeeded"));
    println!("      the cron check waited {:?}, {:?} after the deploy", waited.elapsed(), cron.deployed.elapsed());
    let tick = ticks().into_iter().find(|r| r["via"] == "cron").unwrap_or(Value::Null);
    s.ok("a cron trigger runs on its minute", ticked && tick["trigger"] == "* * * * *", &tick);
    Ok(())
}
