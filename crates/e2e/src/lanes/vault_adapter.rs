//! The adapter boundary under workerd, including an actual stub computer's
//! credential swap. The fake can hold a resolve across an owner's edit.

use std::cell::Cell;
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use fragment_fakes::vault_adapter as fake;
use serde_json::{json, Value};

use super::computers::{agent_replies, members_only, phase, turn_of, AGENT_JSON, CHAT_JSON};
use super::credentials::placeholder;
use super::jobs::records;
use crate::api::{Api, Reply};
use crate::{Keys, Need, Suite};

const SOURCE: &str = fragment_devstack::vault::PROTOTYPE_SOURCE;
const LINK: &str = "/api/vault/links/1password";
const SOURCES: &str = "/api/vault/sources";
const HOST: &str = "api.vault.test";

fn connect(api: &Api, owner: &Keys, token: &str) -> Result<Reply> {
    api.signed(owner, "PUT", LINK, Some(&json!({ "token": token })))
}

fn bind(api: &Api, owner: &Keys, name: &str, agent: &str, reference: &str, place: Value) -> Result<Reply> {
    api.signed(owner, "PUT", &format!("/api/vault/{name}"), Some(&json!({
        "from": { "source": SOURCE, "ref": reference, "label": "API token" },
        "hosts": [HOST], "agents": [agent], "place": place,
    })))
}

pub fn adapter(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("vault-adapter", &[Need::Fakes, Need::Node, Need::Operator]) {
        return Ok(());
    }
    let owner = api.person()?;
    let (agent, _) = super::delegation::agent_of(api, &owner)?;
    let r = api.signed(&owner, "GET", SOURCES, None)?;
    s.ok("the person sees configured source metadata without an authorization", r.status == 200 && r.body["sources"][0]["info"]["source"] == SOURCE && r.body["sources"][0].get("link").is_none(), &r);
    for (method, path, body) in [
        ("GET", SOURCES.to_owned(), None),
        ("PUT", LINK.to_owned(), Some(json!({ "token": fake::TOKEN }))),
        ("DELETE", LINK.to_owned(), None),
        ("GET", format!("{LINK}/items"), None),
        ("GET", format!("{LINK}/items/api/fields"), None),
    ] {
        let r = api.signed(&agent, method, &path, body.as_ref())?;
        s.ok(&format!("an agent cannot {method} {path}"), r.status == 403, &r);
    }

    let empty = connect(api, &owner, fake::EMPTY)?;
    let many = connect(api, &owner, fake::MANY)?;
    s.ok("zero vaults and multiple vaults are refused with connect guidance", empty.body["error"] == "not_connected"
        && empty.body["message"].as_str().is_some_and(|m| m.contains("single vault"))
        && many.status == 400, format!("{empty} {many}"));
    let r = bind(api, &owner, "api", "ada--k3x9", fake::REFERENCE, json!({}))?;
    s.ok("a new binding requires an active link", r.body["error"] == "not_connected", &r);
    let linked = connect(api, &owner, fake::TOKEN)?;
    ensure!(linked.status == 200, "connecting the fake: {linked}");
    let link_r1 = linked.body["revision"].as_str().context("connect returns a link revision")?.to_string();
    s.ok("one vault connects, returning only its label, time and revision", linked.body["label"] == "Finite Agents" && linked.body["at"].as_i64().is_some() && !link_r1.is_empty() && linked.body.as_object().is_some_and(|b| b.len() == 3), &linked);
    let other = api.person()?;
    let invisible = api.signed(&other, "GET", SOURCES, None)?;
    s.ok("another person's source is still disconnected", invisible.status == 200 && invisible.body["sources"][0].get("link").is_none(), &invisible);
    let items = api.signed(&owner, "GET", &format!("{LINK}/items"), None)?;
    let fields = api.signed(&owner, "GET", &format!("{LINK}/items/api/fields"), None)?;
    s.ok("the picker lists only item and field metadata with host hints", items.body == json!({"items": [{"item": "api", "title": "Example API"}]})
        && fields.body["fields"][0] == json!({"ref": fake::REFERENCE, "label": "API token"})
        && fields.body["hosts"] == json!(["api.example.com"]) && !fields.text.contains(fake::VALUE), format!("{items} {fields}"));

    let bound = bind(api, &owner, "api", "ada--k3x9", fake::REFERENCE, json!({}))?;
    let metadata = bound.body["from"].clone();
    ensure!(bound.status == 200 && metadata["ref"] == fake::REFERENCE, "binding the selected field: {bound}");
    let put = |body: &Value| api.signed(&owner, "PUT", "/api/vault/api", Some(body));
    let placed = put(&json!({ "hosts": [HOST], "agents": ["ada--k3x9"], "place": { "query": "key" } }))?;
    let placed_again = put(&json!({ "hosts": [HOST], "agents": ["ada--k3x9"], "place": { "query": "key" } }))?;
    s.ok("a placement edit keeps the reference and its set time, advancing revision on change", placed.status == 200
        && placed.body["from"] == metadata && placed.body["setAt"] == bound.body["setAt"]
        && placed.body["revision"] != bound.body["revision"]
        && placed_again.status == 200 && placed_again.body["revision"] == placed.body["revision"], format!("{placed} {placed_again}"));

    // One Right Way: an external secret can be lent to an app and obeys the
    // exact same revision and 8-host-cap rules as a local secret.
    let lent = api.signed(&owner, "PUT", "/api/vault/api/apps/app--k3x9", Some(&json!({ "key": "API_KEY" })))?;
    let stale_after_lend = api.signed(&owner, "DELETE", &format!("/api/vault/api?held={}", placed.body["revision"].as_str().unwrap_or_default()), None)?;
    s.ok("an external secret can be lent to an app, keeping its source and advancing revision", lent.status == 200
        && lent.body["from"] == metadata
        && lent.body["apps"] == json!([{ "app": "app--k3x9", "key": "API_KEY" }])
        && lent.body["revision"] != placed.body["revision"]
        && stale_after_lend.status == 409, format!("{lent} {stale_after_lend}"));

    for extra in [
        json!({ "value": "local", "from": metadata }),
        json!({ "place": { "sign": "nip98" } }),
        json!({ "from": { "source": SOURCE, "ref": "invalid ref", "label": "API token" } }),
        json!({ "from": metadata, "hosts": ["h1.example.com", "h2.example.com", "h3.example.com", "h4.example.com", "h5.example.com", "h6.example.com", "h7.example.com", "h8.example.com", "h9.example.com"] }),
    ] {
        let mut body = json!({ "hosts": [HOST], "agents": ["ada--k3x9"] });
        body.as_object_mut().unwrap().extend(extra.as_object().unwrap().clone());
        let r = put(&body)?;
        s.ok("an incompatible external secret put is refused", r.status == 400, &r);
    }

    // 8 distinct hosts across the person's Vault applies identically to external secrets.
    let seven = api.signed(&owner, "PUT", "/api/vault/other-ext", Some(&json!({
        "from": metadata,
        "hosts": ["h1.example.com", "h2.example.com", "h3.example.com", "h4.example.com", "h5.example.com", "h6.example.com", "h7.example.com"],
        "agents": ["ada--k3x9"],
    })))?;
    let ninth = api.signed(&owner, "PUT", "/api/vault/ninth-ext", Some(&json!({
        "from": metadata,
        "hosts": ["h8.example.com"],
        "agents": ["ada--k3x9"],
    })))?;
    let rm_seven = api.signed(&owner, "DELETE", "/api/vault/other-ext", None)?;
    s.ok("external secrets count toward the Vault's 8-host cap", seven.status == 200 && ninth.status == 400 && rm_seven.body["removed"] == true, format!("{seven} {ninth} {rm_seven}"));

    s.stop()?;
    let api = &s.start(false)?;
    let items = api.signed(&owner, "GET", &format!("{LINK}/items"), None)?;
    let kept = api.signed(&owner, "GET", "/api/vault", None)?;
    s.ok("a restart keeps the KV authorization and binding", items.status == 200 && kept.body["secrets"][0]["from"] == metadata, format!("{items} {kept}"));

    let local = api.signed(&owner, "PUT", "/api/vault/api", Some(&json!({ "value": "local", "hosts": [HOST], "agents": ["ada--k3x9"] })))?;
    s.ok("a new value replaces the reference with a local secret", local.status == 200 && local.body.get("from").is_none(), &local);
    // Unified optimistic concurrency (`held: "none"` and `DELETE ?held=<revision>`):
    // refuses overwriting or deleting a newer local secret.
    let collide = api.signed(&owner, "PUT", "/api/vault/api", Some(&json!({
        "from": { "source": SOURCE, "ref": fake::REFERENCE, "label": "API token" },
        "hosts": [HOST], "agents": ["ada--k3x9"], "held": "none",
    })))?;
    let stale_del = api.signed(&owner, "DELETE", &format!("/api/vault/api?held={}", lent.body["revision"].as_str().unwrap_or_default()), None)?;
    let still_local = api.signed(&owner, "GET", "/api/vault", None)?;
    s.ok("held=none and conditional DELETE refuse replacing or deleting a newer local secret", collide.status == 409 && stale_del.status == 409
        && still_local.body["secrets"][0]["name"] == "api" && still_local.body["secrets"][0].get("from").is_none(), format!("{collide} {stale_del} {still_local}"));

    let created = api.signed(&owner, "PUT", "/api/vault/api-fresh", Some(&json!({
        "from": { "source": SOURCE, "ref": fake::REFERENCE, "label": "API token" },
        "hosts": [HOST], "agents": ["ada--k3x9"], "held": "none",
    })))?;
    let changed = bind(api, &owner, "api-fresh", "ada--k3x9", "op://finite/api/second", json!({}))?;
    let stale_same = api.signed(&owner, "DELETE", &format!("/api/vault/api-fresh?held={}", created.body["revision"].as_str().unwrap_or_default()), None)?;
    let removed_fresh = api.signed(&owner, "DELETE", &format!("/api/vault/api-fresh?held={}", changed.body["revision"].as_str().unwrap_or_default()), None)?;
    s.ok("revision advances on change: stale DELETE gets 409 and matching DELETE removes it", created.status == 200
        && changed.status == 200 && created.body["revision"] != changed.body["revision"]
        && stale_same.status == 409 && removed_fresh.status == 200 && removed_fresh.body["removed"] == true, format!("{created} {changed} {stale_same} {removed_fresh}"));

    // Reconnecting mints a new link revision; a stale conditional DELETE
    // refuses deleting the newer connection, while the current revision succeeds.
    let relinked = connect(api, &owner, fake::OTHER)?;
    let link_r2 = relinked.body["revision"].as_str().context("reconnect returns a new link revision")?.to_string();
    let stale_disc = api.signed(&owner, "DELETE", &format!("{LINK}?held={link_r1}"), None)?;
    let current_disc = api.signed(&owner, "DELETE", &format!("{LINK}?held={link_r2}"), None)?;
    let absent_disc = api.signed(&owner, "DELETE", &format!("{LINK}?held={link_r2}"), None)?;
    let relinked_again = connect(api, &owner, fake::TOKEN)?;
    s.ok("conditional link disconnect refuses a stale revision and removes the current one", relinked.status == 200
        && link_r1 != link_r2 && stale_disc.status == 409
        && current_disc.status == 200 && current_disc.body["removed"] == true
        && absent_disc.status == 200 && absent_disc.body["removed"] == false
        && relinked_again.status == 200, format!("{relinked} {stale_disc} {current_disc} {absent_disc}"));
    let removed = api.signed(&owner, "DELETE", "/api/vault/api", None)?;
    ensure!(removed.body["removed"] == true, "removing the last bound secret: {removed}");

    // The KV authorization alone is enough for the wipe to count this Vault.
    let wiper = s.wiper.as_ref().context("the operator's key")?;
    let id = api.identity(&owner)?;
    let path = format!("/api/people/{id}/wipe");
    let before = api.signed(wiper, "GET", &path, None)?;
    let wipe = api.signed(wiper, "POST", &path, Some(&json!({ "confirm": id })))?;
    let after = api.signed(wiper, "GET", &path, None)?;
    s.ok("wipe detects and clears a Vault holding only a KV connection", before.body["found"]["vault"] == true && wipe.status == 200
        && after.body["done"] == true && after.body["found"]["vault"] == false, format!("{before} {wipe} {after}"));
    Ok(())
}

pub fn egress(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("vault-adapter-egress", &[Need::Fakes, Need::Computers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let computer = r.body["computer"].as_str().context("a stub computer was made")?.to_string();
    let agent_name = s.named(api, &owner, "vault-agent")?;
    let agent = s.create(api, &owner, &agent_name)?;
    s.commit(&agent, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&agent);
    members_only(api, &owner, &agent_name)?;
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{computer}/agents/{agent_name}"), Some(&json!({})))?;
    let identity = r.body["agents"][0]["identity"].as_str().context("an agent was assigned")?.to_string();
    let chat_name = s.named(api, &owner, "vault-chat")?;
    let chat = s.create(api, &owner, &chat_name)?;
    s.commit(&chat, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&chat);

    let linked = connect(api, &owner, fake::TOKEN)?;
    ensure!(linked.status == 200, "connecting the fake: {linked}");
    let put = |name: &str, reference: &str, place: Value| -> Result<()> {
        let r = bind(api, &owner, name, &agent_name, reference, place)?;
        ensure!(r.status == 200, "binding {name}: {r}");
        Ok(())
    };
    put("external", fake::REFERENCE, json!({}))?;
    put("external-copy", fake::REFERENCE, json!({"query": "key"}))?;
    put("external-other", "op://finite/api/second", json!({"query": "second"}))?;
    put("external-auth", "op://finite/api/auth", json!({}))?;
    put("external-limited", "op://finite/api/limited", json!({}))?;
    let r = api.signed(&owner, "PUT", &format!("/api/f/{chat_name}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    ensure!(r.status == 200, "the agent joins the chat: {r}");
    let wait = Duration::from_secs(60);
    ensure!(s.eventually(wait, || phase(api, &owner, &computer) == "awake"), "the adapter test's computer did not wake");
    ensure!(s.eventually(wait, || api.signed(&owner, "GET", &format!("/api/f/{chat_name}/subscriptions"), None).is_ok_and(|r| {
        r.body["subscriptions"].as_array().is_some_and(|subs| subs.iter().any(|x| x["wake"] == true && x["channel"] == "chat"))
    })), "the stub did not subscribe to its chat");

    let ph = |s: &Suite, name| placeholder(s, &computer, &agent_name, name);
    let next = Cell::new(1);
    let start = |text: &str| {
        let n = next.get();
        next.set(n + 1);
        let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": format!("vault-{n}"), "body": { "text": text } })))?;
        let seq = r.body["record"]["seq"].as_i64().with_context(|| format!("the stub's command was posted: {r}"))?;
        Ok::<_, anyhow::Error>(turn_of(&agent_name, &chat_name, "chat", seq))
    };
    let reply = |s: &Suite, turn: &str| {
        let said = || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter()
            .find(|r| r["body"]["turn"] == turn)
            .and_then(|r| r["body"]["text"].as_str().map(str::to_string));
        ensure!(s.eventually(wait, || said().is_some()), "the stub did not answer {turn}");
        said().context("the stub's reply had no text")
    };
    let fetch = |s: &Suite, command: &str| reply(s, &start(command)?);
    let calls = |s: &Suite| s.vault_adapter.resolves();
    // The first fetch covers two distinct fields in a single request, one
    // referenced by two different bindings.
    let batch = format!("fetch https://{HOST}/verify?key={}&second={} with {}", ph(s, "external-copy"), ph(s, "external-other"), ph(s, "external"));
    let before = calls(s);
    let paused = s.vault_adapter.pause_resolve();
    let turn = start(&batch)?;
    let mut refs = paused.refs()?;
    refs.sort_unstable();
    paused.resume();
    let said = reply(s, &turn)?;
    let sent = s.upstream.seen().last().cloned().unwrap_or_default();
    s.ok("computer egress resolves distinct refs in one batch, swaps in order and redacts the echo", refs == ["op://finite/api/second", fake::REFERENCE]
        && sent["auth"]["authorization"] == format!("Bearer {}", fake::VALUE)
        && sent["query"] == json!([["key", fake::VALUE], ["second", "fake-second-key"]])
        && said.starts_with("fetched 200") && !said.contains(fake::VALUE) && !said.contains("fake-second-key"), &said);

    let command = format!("fetch https://{HOST}/verify with {}", ph(s, "external"));
    let said = fetch(s, &command)?;
    s.ok("two consecutive fills of the same field send one adapter resolve", said.starts_with("fetched 200") && calls(s) == before + 1, &said);

    // One Right Way: an agent's Allow card widens an existing external secret
    // to a second host while keeping its 1Password reference untouched.
    let host2 = "api2.vault.test";
    let ask_turn = start(&format!("vault-ask external {host2} Widen external secret"))?;
    let mut allow_card = Value::Null;
    ensure!(s.eventually(wait, || {
        let Ok(r) = api.signed(&owner, "GET", "/api/notices?field=1", None) else { return false };
        if let Some(c) = r.body["notices"].as_array().and_then(|l| l.iter().find(|n| n["kind"] == "vault_ask" && n["title"].as_str().is_some_and(|t| t.contains("external"))).cloned()) {
            allow_card = c;
            return true;
        }
        false
    }), "the agent's Allow card for external did not appear");
    let allow_post = allow_card["actions"][0]["post"].as_str().unwrap_or("").to_string();
    let allow_body = allow_card["actions"][0]["body"].clone();
    let allowed = api.signed(&owner, "POST", &allow_post, Some(&allow_body))?;
    let ask_said = reply(s, &ask_turn)?;
    let widened_cmd = format!("fetch https://{host2}/verify with {}", ph(s, "external"));
    let widened_said = fetch(s, &widened_cmd)?;
    let widened_sent = s.upstream.seen().last().cloned().unwrap_or_default();
    let after_allow = api.signed(&owner, "GET", "/api/vault", None)?;
    let ext_row = after_allow.body["secrets"].as_array().and_then(|l| l.iter().find(|x| x["name"] == "external")).cloned().unwrap_or_default();
    s.ok("agent Allow card widens an external secret while keeping its source and fills toward the new host",
        allow_card["actions"][0]["label"] == "Allow"
            && allowed.status == 200
            && ask_said.starts_with("vault-asked saved")
            && ext_row["from"]["ref"] == fake::REFERENCE
            && widened_said.starts_with("fetched 200")
            && widened_sent["auth"]["authorization"] == format!("Bearer {}", fake::VALUE)
            && !widened_said.contains(fake::VALUE),
        format!("{allowed} {ask_said} {widened_said} {ext_row}"));

    let before = calls(s);
    put("external", fake::REFERENCE, json!({}))?;
    let said = fetch(s, &command)?;
    s.ok("putting an external binding again evicts its cached value", said.starts_with("fetched 200") && calls(s) == before + 1, &said);
    let paused = s.vault_adapter.pause_resolve();
    let turn = start(&batch)?;
    let refs = paused.refs()?;
    paused.resume();
    let said = reply(s, &turn)?;
    s.ok("a mixed fill sends just the uncached refs to the adapter", refs == ["op://finite/api/second"]
        && said.starts_with("fetched 200") && calls(s) == before + 2, &said);

    let alias = format!("fetch https://{HOST}/verify with {} in query key", ph(s, "external-copy"));
    let before = calls(s);
    let local = api.signed(&owner, "PUT", "/api/vault/external", Some(&json!({
        "value": "fake-local-key", "hosts": [HOST], "agents": [agent_name],
    })))?;
    let said = fetch(s, &command)?;
    let sent = s.upstream.seen().last().cloned().unwrap_or_default();
    s.ok("switching to local uses the local value", local.status == 200
        && said.starts_with("fetched 200") && sent["auth"]["authorization"] == "Bearer fake-local-key" && calls(s) == before, &said);
    let said = fetch(s, &alias)?;
    s.ok("a binding sharing the old reference has to resolve it again after the local put", said.starts_with("fetched 200") && calls(s) == before + 1, &said);

    put("external", fake::REFERENCE, json!({}))?;
    ensure!(fetch(s, &command)?.starts_with("fetched 200"), "warming the shared field before deletion");
    let before = calls(s);
    let gone = api.signed(&owner, "DELETE", "/api/vault/external-copy", None)?;
    let said = fetch(s, &command)?;
    s.ok("deleting one binding evicts the shared value immediately", gone.body["removed"] == true
        && said.starts_with("fetched 200") && calls(s) == before + 1, &said);

    let before = calls(s);
    let rotated = connect(api, &owner, fake::ROTATED)?;
    let said = fetch(s, &command)?;
    let sent = s.upstream.seen().last().cloned().unwrap_or_default();
    s.ok("rotating the token invalidates a warm cache and uses the new link", rotated.status == 200
        && said.starts_with("fetched 200") && calls(s) == before + 1
        && sent["auth"]["authorization"] == format!("Bearer {}", fake::ROTATED_VALUE), &said);
    let gone = api.signed(&owner, "DELETE", LINK, None)?;
    let said = fetch(s, &command)?;
    s.ok("disconnect refuses a warm fill immediately", gone.body["removed"] == true
        && said.starts_with("fetched 403") && calls(s) == before + 1, &said);
    let linked = connect(api, &owner, fake::TOKEN)?;
    ensure!(linked.status == 200, "reconnecting for the remaining fills: {linked}");

    let before = s.upstream.seen().len();
    for (field, status) in [("space", 400), ("missing", 403), ("down", 502)] {
        put("external", &format!("op://finite/api/{field}"), json!({}))?;
        let said = fetch(s, &command)?;
        s.ok(&format!("the external {field} reply is refused without sending credentials"), said.starts_with(&format!("fetched {status}")), &said);
    }

    let second = format!("fetch https://{HOST}/verify with {} in query second", ph(s, "external-other"));
    for disconnect in [false, true] {
        put("external", fake::REFERENCE, json!({}))?;
        let paused = s.vault_adapter.pause_resolve();
        let turn = start(&command)?;
        ensure!(paused.refs()? == [fake::REFERENCE], "the fill reached the adapter before revocation");
        let path = if disconnect { LINK } else { "/api/vault/external" };
        let gone = api.signed(&owner, "DELETE", path, None)?;
        if !disconnect {
            put("external", fake::REFERENCE, json!({}))?;
        }
        paused.resume();
        let said = reply(s, &turn)?;
        s.ok(if disconnect { "a disconnect refuses a resolve already in flight" } else { "deleting and rebinding refuses a resolve already in flight" },
            gone.body["removed"] == true && said.starts_with("fetched 403"), &said);
        if !disconnect {
            let before = calls(s);
            let said = fetch(s, &command)?;
            s.ok("the revoked resolve did not seed the cache for the re-created binding", said.starts_with("fetched 200") && calls(s) == before + 1, &said);
        }
    }
    let kept = api.signed(&owner, "GET", "/api/vault", None)?;
    let after_revoke = calls(s);
    let said = fetch(s, &command)?;
    s.ok("disconnect keeps bindings and refuses the next fill", kept.body["secrets"][0]["from"]["ref"] == fake::REFERENCE
        && said.starts_with("fetched 403") && calls(s) == after_revoke && s.upstream.seen().len() == before + 1, &said);
    let other = connect(api, &owner, fake::OTHER)?;
    put("external-new-vault", "op://other/api/token", json!({}))?;
    let new_vault = format!("fetch https://{HOST}/verify with {}", ph(s, "external-new-vault"));
    let said = fetch(s, &command)?;
    let sibling = fetch(s, &new_vault)?;
    s.ok("a stale binding from a previous vault is refused without pausing fills in the newly connected vault", other.status == 200
        && said.starts_with("fetched 403") && sibling.starts_with("fetched 200")
        && s.upstream.seen().len() == before + 2, format!("{said} {sibling}"));
    let gone = api.signed(&owner, "DELETE", "/api/vault/external-new-vault", None)?;
    ensure!(gone.body["removed"] == true, "removing temporary new-vault binding: {gone}");
    let before = calls(s);
    let rotated = connect(api, &owner, fake::ROTATED)?;
    let said = fetch(s, &command)?;
    s.ok("a resolve interrupted by disconnect did not seed the cache on reconnect", rotated.status == 200
        && said.starts_with("fetched 200") && calls(s) == before + 1 && !said.contains(fake::ROTATED_VALUE), &said);

    let auth = format!("fetch https://{HOST}/verify with {}", ph(s, "external-auth"));
    let before = calls(s);
    let denied = fetch(s, &auth)?;
    let paused = fetch(s, &second)?;
    s.ok("a whole-call auth error pauses uncached resolves for the source", denied.starts_with("fetched 403")
        && paused.starts_with("fetched 403") && calls(s) == before + 1, format!("{denied} {paused}"));
    let linked = connect(api, &owner, fake::TOKEN)?;
    let said = fetch(s, &second)?;
    s.ok("reconnecting clears the auth cooldown immediately", linked.status == 200
        && said.starts_with("fetched 200") && calls(s) == before + 2, &said);

    let limited = format!("fetch https://{HOST}/verify with {}", ph(s, "external-limited"));
    let before = calls(s);
    let denied = fetch(s, &limited)?;
    let paused = fetch(s, &command)?;
    s.ok("a whole-call rate limit pauses uncached resolves for the source", denied.starts_with("fetched 429")
        && paused.starts_with("fetched 429") && calls(s) == before + 1, format!("{denied} {paused}"));
    let gone = api.signed(&owner, "DELETE", LINK, None)?;
    let disconnected = fetch(s, &command)?;
    let linked = connect(api, &owner, fake::TOKEN)?;
    let said = fetch(s, &command)?;
    s.ok("disconnect and reconnect clear the rate-limit cooldown", gone.body["removed"] == true
        && disconnected.starts_with("fetched 403") && linked.status == 200
        && said.starts_with("fetched 200") && calls(s) == before + 2, format!("{disconnected} {said}"));
    Ok(())
}
