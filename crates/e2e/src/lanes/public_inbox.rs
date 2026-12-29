//! The public inbox (FIN-1068; crates/devstack/src/public_inbox.rs), the
//! `public-inbox` section: the proxy a self-hosted box puts behind Tailscale
//! Funnel, put in front of this run's node as a box runs it (its Unix
//! socket, the node's port, the platform's URL), each request sent to it as
//! tailscaled sends one (the sender in `X-Forwarded-For`).
//!
//! Goal: from the public, the platform's pages, sign-in, its API (signed or
//! not), an app's page and every other method or path of an app's inbox are
//! refused by the proxy, though the node answers each of them directly; a
//! webhook's delivery to an app's inbox, by its token, reaches the app as
//! it was sent; a wrong token and an app that doesn't exist get one answer;
//! and Slack's check of a Request URL, signed by the app's signing secret,
//! is answered with its challenge, so a Slack app made from the connector's
//! manifest can be pointed at a box.
//!
//! Then the node started again as a box with its public inbox on
//! (`Shape::PublicInbox`, `FRAGMENT_INBOX_URL`), and plain after: a node
//! without one names no inbox origin (hosted is unchanged), and on celld
//! refuses Slack's door; one with it tells pages (the live hello) and the
//! CLI (a status's `urls.inbox`) where senders reach its apps' inboxes, so
//! the Slack connector's page puts it in the app's manifest, and on celld
//! its policy allows Slack's door.

use std::io::{Read as _, Write as _};
use std::net::Shutdown;
use std::os::unix::net::UnixStream;
use std::path::Path;
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_devstack::public_inbox::{Limits, Options, PublicInbox};
use fragment_fakes::slack::Slack;
use serde_json::{json, Value};

use super::jobs::records;
use crate::api::{Api, Socket};
use crate::Need;
use crate::{Suite, PUBLIC_INBOX_ORIGIN};

/// The sender tailscaled names, as Funnel hands a request on.
const SENDER: &str = "203.0.113.7";
const SIGNING: &str = "e2e0public0inbox0signing0secret0";

/// What the proxy answered `raw`, sent to its socket whole: its status,
/// its head, its body.
fn through(socket: &Path, raw: &[u8]) -> Result<(u16, String, Vec<u8>)> {
    let mut c = UnixStream::connect(socket).with_context(|| format!("connect {}", socket.display()))?;
    c.set_read_timeout(Some(Duration::from_secs(60)))?;
    c.write_all(raw)?;
    let _ = c.shutdown(Shutdown::Write);
    let mut out = vec![];
    c.read_to_end(&mut out)?;
    let split = out.windows(4).position(|w| w == b"\r\n\r\n").map_or(out.len(), |i| i + 4);
    let head = String::from_utf8_lossy(&out[..split]).to_string();
    let status = head.split(' ').nth(1).and_then(|s| s.parse().ok()).unwrap_or(0);
    Ok((status, head, out[split..].to_vec()))
}

/// A request as tailscaled hands one on, with `headers` and `body`.
fn request(method: &str, target: &str, headers: &[(&str, String)], body: &[u8]) -> Vec<u8> {
    let mut raw = format!("{method} {target} HTTP/1.1\r\nhost: localhost\r\nx-forwarded-host: inbox.tailnet.e2e.test\r\nx-forwarded-proto: https\r\nx-forwarded-for: {SENDER}\r\ntailscale-funnel-request: ?1\r\n");
    for (k, v) in headers {
        raw.push_str(&format!("{k}: {v}\r\n"));
    }
    if method != "GET" || !body.is_empty() {
        raw.push_str(&format!("content-length: {}\r\n", body.len()));
    }
    raw.push_str("\r\n");
    let mut raw = raw.into_bytes();
    raw.extend_from_slice(body);
    raw
}

pub fn public_inbox(s: &mut Suite, api: &Api) -> Result<()> {
    // the node's local port, which the proxy forwards to
    if !s.section("public-inbox", &[Need::Node]) {
        return Ok(());
    }
    let owner = api.person()?;
    let name = s.named(api, &owner, "hooks")?;
    let made = api.create_with(&owner, json!({ "name": name, "template": "inbox" }))?;
    anyhow::ensure!(made.status == 200, "making the inbox app: {made}");
    s.owned(&made.body, &owner);
    let token = made.body["inboxToken"].as_str().unwrap_or_default().to_string();
    let status = api.signed(&owner, "GET", &format!("/api/f/{name}/status"), None)?;
    let platform = status.body["urls"]["platform"].as_str().filter(|p| !p.is_empty()).unwrap_or(&api.base).to_string();
    let dir = std::env::temp_dir().join(format!("e2e-pi-{}", fragment_devstack::random_hex(4)));
    std::fs::create_dir_all(&dir)?;
    let proxy = PublicInbox::start(Options { socket: dir.join("inbox.sock"), upstream_port: api.port, platform_url: platform, limits: Limits::BOX })?;
    let socket = proxy.socket().to_path_buf();

    // the proxy refuses each of these: the platform's pages, sign-in, the
    // API (signed by a person of the node's), an app's page, and the
    // inbox's other methods and paths. The node itself answers those
    // marked (anything but its 404), so a refusal is the proxy's own
    let signed = |method: &str, path: &str, body: &[u8]| -> String { owner.header(method, &format!("{}{path}", api.base), body, crate::api::now_s()) };
    let asks: Vec<(&str, String, bool, bool)> = vec![
        ("GET", "/".into(), false, true),
        ("GET", "/about".into(), false, true),
        ("GET", "/auth/login".into(), false, true),
        ("GET", "/cli".into(), false, true),
        ("POST", "/cli/begin".into(), false, true),
        ("GET", "/api/fragments".into(), true, true),
        ("GET", format!("/api/f/{name}/status"), true, true),
        ("GET", format!("/api/f/{name}/members"), true, true),
        ("GET", format!("/api/f/{name}/channels/inbox"), true, true),
        ("POST", format!("/api/f/{name}/ops/list"), true, true),
        ("GET", "/api/admin/people".into(), true, false),
        ("GET", format!("/f/{name}/"), false, false),
        ("GET", format!("/api/f/{name}/inbox?t={token}"), false, false),
        ("PUT", format!("/api/f/{name}/inbox?t={token}"), false, false),
        ("POST", format!("/api/f/{name}/inbox/quiet?t={token}"), false, false),
    ];
    let mut answered = vec![];
    let (mut all_refused, mut node_answered) = (true, true);
    for (method, path, sign, node_answers) in &asks {
        let body: &[u8] = if *method == "POST" || *method == "PUT" { b"{\"id\":\"q\",\"input\":{}}" } else { b"" };
        let auth = if *sign { vec![("authorization", signed(method, path, body))] } else { vec![] };
        let direct = api.call(crate::api::Call { method, url: format!("{}{path}", api.base), body: (!body.is_empty()).then(|| body.to_vec()), content_type: (!body.is_empty()).then_some("application/json"), extra: auth.clone(), ..crate::api::Call::default() })?;
        let (proxied, _, said) = through(&socket, &request(method, path, &[auth, vec![("content-type", "application/json".into())]].concat(), body))?;
        all_refused &= proxied == 404 && said == br#"{"error":"not_found"}"#;
        node_answered &= !*node_answers || direct.status != 404;
        answered.push(json!({ "ask": format!("{method} {path}"), "node": direct.status, "public": proxied }));
    }
    s.ok(
        "through the public inbox, the platform's pages, sign-in, its API (signed or not), an app's page and the inbox's other methods and paths are refused by the proxy (404), though the node answers them directly",
        all_refused && node_answered,
        json!(answered),
    );

    // a webhook's delivery by the app's token: taken, as sent
    let payload = json!({ "source": "e2e-public", "payload": { "text": "hello from outside" } });
    let (taken, _, said) = through(&socket, &request("POST", &format!("/api/f/{name}/inbox?t={token}"), &[("content-type", "application/json".into()), ("cookie", "fragment_session=stolen".into())], payload.to_string().as_bytes()))?;
    let answer: Value = serde_json::from_slice(&said).unwrap_or_default();
    let arrived = s.eventually(Duration::from_secs(30), || records(api, &owner, &name, "inbox").iter().any(|r| r["body"]["payload"]["text"] == "hello from outside" && r["body"]["source"] == "e2e-public"));
    s.ok("a webhook's delivery to an app's inbox, by its token, reaches the app through the public inbox as it was sent", taken == 200 && answer["ok"] == true && arrived, json!({ "status": taken, "answer": answer }));

    // a wrong token, and an app that doesn't exist: one answer
    let nobody = format!("{}--zz9z", name.rsplit_once("--").map_or("nobody", |(l, _)| l));
    let wrong = through(&socket, &request("POST", &format!("/api/f/{name}/inbox?t={}", "0".repeat(32)), &[("content-type", "application/json".into())], b"{}"))?;
    let missing = through(&socket, &request("POST", &format!("/api/f/{nobody}/inbox?t={token}"), &[("content-type", "application/json".into())], b"{}"))?;
    let direct_missing = api.call(crate::api::Call { method: "POST", url: format!("{}/api/f/{nobody}/inbox?t={token}", api.base), body: Some(b"{}".to_vec()), content_type: Some("application/json"), ..crate::api::Call::default() })?;
    s.ok(
        "a wrong token and an app that doesn't exist get the same answer from the public inbox (403 refused), though the node tells them apart",
        (wrong.0, &wrong.2) == (403, &br#"{"error":"refused"}"#.to_vec()) && (missing.0, &missing.2) == (403, &br#"{"error":"refused"}"#.to_vec()) && direct_missing.status != 403,
        json!({ "wrong": wrong.0, "missing": missing.0, "missing_directly": direct_missing.status }),
    );

    // Slack's check of a Request URL, as Slack signs it
    let slack = s.named(api, &owner, "slack")?;
    let made = api.create_with(&owner, json!({ "name": slack, "template": "slack" }))?;
    anyhow::ensure!(made.status == 200, "making the Slack connector: {made}");
    s.owned(&made.body, &owner);
    let r = api.signed(&owner, "PUT", &format!("/api/f/{slack}/secrets/SLACK_SIGNING_SECRET"), Some(&json!({ "value": SIGNING, "hosts": ["slack.com"] })))?;
    anyhow::ensure!(r.status == 200, "its signing secret: {r}");
    let hmac = json!({ "secret": "SLACK_SIGNING_SECRET", "header": "x-slack-signature", "prefix": "v0=", "signed": "v0:{x-slack-request-timestamp}:{body}", "fresh": "x-slack-request-timestamp", "within_s": 300 });
    let decl = fragment_core::inbox::HmacDecl::declared(serde_json::from_value(hmac.clone())?).map_err(anyhow::Error::msg)?;
    let body = Slack::url_check("e2e-public-challenge").to_string().into_bytes();
    let at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_secs().to_string();
    let sign = |key: &[u8]| decl.sign(key, &|h: &str| (h == "x-slack-request-timestamp").then(|| at.clone()), &body).unwrap_or_default();
    let slack_says = |sig: String| request("POST", &format!("/api/f/{slack}/inbox"), &[("content-type", "application/json".into()), ("x-slack-request-timestamp", at.clone()), ("x-slack-signature", sig)], &body);
    let forged = through(&socket, &slack_says(sign(b"another secret")))?;
    let check = through(&socket, &slack_says(sign(SIGNING.as_bytes())))?;
    let verified = s.eventually(Duration::from_secs(30), || api.op(&owner, &slack, "state", "state", json!({})).is_ok_and(|r| r.body["result"]["verified"] == true));
    s.ok(
        "Slack's check of a Request URL on the public inbox: signed by another secret, refused; signed by the app's signing secret, answered with its challenge, and the connector knows Slack reaches it",
        forged.0 == 403 && check.0 == 200 && check.2 == b"e2e-public-challenge" && check.1.contains("content-type: text/plain") && verified,
        json!({ "forged": forged.0, "check": [check.0, String::from_utf8_lossy(&check.2)], "verified": verified }),
    );
    drop(proxy);
    let _ = std::fs::remove_dir_all(&dir);

    // the inbox origin the platform names: none without a public inbox,
    // its own with one
    let hello = |api: &Api| -> Result<Value> {
        let mut live = Socket::open(api, &slack, "__live", Some(&owner), None)?;
        let h = live.next()?;
        live.close();
        Ok(h)
    };
    let named = |api: &Api| -> Result<(Value, Value)> {
        let h = hello(api)?;
        let st = api.signed(&owner, "GET", &format!("/api/f/{name}/status"), None)?;
        Ok((h.get("inbox").cloned().unwrap_or(Value::Null), st.body["urls"].get("inbox").cloned().unwrap_or(Value::Null)))
    };
    // Slack's door, as its owner binds it: to an agent that isn't there, so
    // the deployment's policy is the first thing that can refuse it
    let bind = |api: &Api| api.signed(&owner, "POST", &format!("/api/f/{slack}/door"), Some(&json!({ "act": "link", "agent": "nobody-agent--zz9z" })));
    let (before_hello, before_status) = named(api)?;
    let before_bind = bind(api)?;
    s.ok(
        "a platform without a public inbox names no inbox origin, to pages or the CLI (hosted, unchanged), and a self-hosted one (celld) refuses Slack's door",
        before_hello.is_null() && before_status.is_null() && (!s.on_celld() || (before_bind.status == 403 && before_bind.text.contains("does not allow"))),
        json!({ "hello": before_hello, "status": before_status, "bind": [before_bind.status, before_bind.text] }),
    );
    s.stop()?;
    // a start that failed leaves no node to stop, and says why itself
    let checked = match s.start_with_public_inbox() {
        Ok(api) => {
            let checked = (|| -> Result<()> {
                let (with_hello, with_status) = named(&api)?;
                let with_bind = bind(&api)?;
                s.ok(
                    "a box with its public inbox tells pages (the live hello's inbox) and the CLI (a status's urls.inbox) where senders reach its apps' inboxes, and its connectors allow Slack's door",
                    with_hello == PUBLIC_INBOX_ORIGIN && with_status == PUBLIC_INBOX_ORIGIN && !with_bind.text.contains("does not allow"),
                    json!({ "hello": with_hello, "status": with_status, "bind": [with_bind.status, with_bind.text] }),
                );
                Ok(())
            })();
            s.stop()?;
            checked
        }
        Err(e) => Err(e.context("starting the node as a box with its public inbox")),
    };
    // the node as the sections after expect it
    s.start(false)?;
    checked
}
