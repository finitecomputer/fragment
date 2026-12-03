//! State survives a graceful restart and a crash of the node (a sleeping
//! job, sealed secrets and keys, sessions, and a channel's sequence
//! included). The graceful restart comes back with one operator key's row
//! more in its configuration, and the crash's without it again, as an
//! operator adds a row and then rolls it back: each time, a ledger made
//! before charges with the book its release configured, no version raised
//! (#451; it keeps none of its own: decision 62). Where the cell's secrets
//! are OpenBao's (docs/self-host.md, seam 12), OpenBao itself stops and
//! starts under a node.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use anyhow::Result;
use fragment_fakes::http::{Handler, Response, Server};
use fragment_fakes::workers_ai::Reply;
use fragment_nip98::Keys;
use fragment_proto::limits;
use serde_json::{json, Value};

use super::ai_tools;
use super::app::ship;
use super::jobs;
use super::posts;
use super::signin::{site_cookie, who};
use crate::api::{Api, Call};
use crate::{Suite, ADDED_KEY};

/// Why a check of a computer's is a skip on celld, which runs none.
const NO_COMPUTERS: &str = "celld runs no computers here: they need egress intercepts and snapshots its Docker engine lacks (docs/self-host.md, seam 2)";

const TODO_APP: &[u8] = include_bytes!("../../fixtures/todo.mjs");
const TODO_JSON: &[u8] = include_bytes!("../../fixtures/todo.json");
const LEDGER_APP: &[u8] = include_bytes!("../../fixtures/ledger.mjs");
const LEDGER_JSON: &[u8] = include_bytes!("../../fixtures/ledger.json");
const SECRET: &str = "sk-e2e-restart-5b2e07";
/// An own key a computer kept from before the move (M16), across the restart.
const OWN_KEPT: &str = "mail-own-e2e-restart-41f6";
const MEMBER_EMAIL: &str = "restart-member@e2e.test";

fn count(api: &Api, keys: &Keys, name: &str) -> i64 {
    api.op(keys, name, "count", "q", json!({})).ok().and_then(|r| r.body["result"]["n"].as_i64()).unwrap_or(-1)
}

/// The price book `owner`'s ledger charges with (the ledger's `book`
/// lever: its release's), and its status's `priceBook`.
fn book_of(api: &Api, owner: &Keys) -> Result<(Value, Value)> {
    let status = api.signed(owner, "GET", "/api/ledger", None)?;
    let identity = api.identity(owner)?;
    let held = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": identity, "op": "book" })))?;
    anyhow::ensure!(status.status == 200 && held.status == 200, "the ledger's book: {status} {held}");
    Ok((held.body["book"].clone(), status.body["priceBook"].clone()))
}

/// The book's price for `ADDED_KEY`'s calls, when it has one.
fn added_key_price(book: &Value) -> Option<Value> {
    book["keys"].as_array()?.iter().find(|k| k["key"] == ADDED_KEY.0).cloned()
}

/// Each of `paths`' cache policy on public fragment `name`, revalidated
/// (`public, max-age=60`) or not: `{ok, paths: {path: [status, cache]}}`.
fn revalidated(api: &Api, name: &str, paths: &[&str]) -> Result<Value> {
    let mut seen = serde_json::Map::new();
    let mut ok = true;
    for path in paths {
        let r = api.page(name, path, None)?;
        ok &= r.status == 200 && r.header("cache-control") == "public, max-age=60";
        seen.insert(path.to_string(), json!([r.status, r.header("cache-control")]));
    }
    Ok(json!({ "ok": ok, "paths": seen }))
}

/// A public site that keeps `assets/**` for good (its first deploy, checked
/// so), then a deploy of `manifest` (`immutable` gone or changed, and a
/// refused field) adding `added`: its install refused, its tree served
/// with none of the first's kept paths. Its name, and `added` under `site/`.
fn kept_then_refused(s: &mut Suite, api: &Api, owner: &Keys, label: &str, manifest: &[u8], added: &str) -> Result<(String, String)> {
    let name = s.named(api, owner, label)?;
    let c = s.create(api, owner, &name)?;
    api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "public" })))?;
    s.commit(&c, &[("fragment.json", Some(br#"{"immutable":["assets/**"]}"#)), ("site/index.html", Some(b"<p>kept</p>")), ("site/assets/a-Ikq0sZO3.js", Some(b"1"))]);
    s.deploy(&c);
    let first = api.page(&name, "assets/a-Ikq0sZO3.js", None)?;
    s.ok(&format!("{label}: its first deploy keeps assets/** for good"), first.status == 200 && first.header("cache-control") == "public, max-age=31536000, immutable", &first);
    let added_bytes: &[u8] = b"2";
    s.commit(&c, &[("fragment.json", Some(manifest)), (added, Some(added_bytes))]);
    let live = s.deploy(&c);
    let status = api.status(owner, &name)?;
    let added = added.strip_prefix("site/").expect("a site file").to_string();
    let seen = revalidated(api, &name, &["assets/a-Ikq0sZO3.js", &added])?;
    s.ok(
        &format!("{label}: a deploy whose install is refused (fragment.json {}) is served with none of the last install's kept paths: its old and new files revalidated", String::from_utf8_lossy(manifest)),
        status.body["code"]["error"].as_str().is_some_and(|e| e.contains(&live[..12])) && seen["ok"] == true,
        json!({ "code": status.body["code"], "seen": seen }),
    );
    Ok((name, added))
}

/// A public site's blob-backed asset: its name, its path under `site/`,
/// and the commit that last changed it before the cut refresh.
struct Blobbed {
    name: String,
    /// Its two blob-backed assets.
    path: String,
    other: String,
    /// Its live commit, and the next one, whose refresh the caller replays.
    commit: String,
    next: String,
}

/// The asset's cache policy by its path and by its version (`__file?v=`):
/// `{kept, asset: [status, cache, bytes], version: [status, cache]}`,
/// `kept` whether either is kept for good.
fn blob_caching(api: &Api, b: &Blobbed) -> Result<Value> {
    let asset = api.page(&b.name, b.path.strip_prefix("site/").expect("a site file"), None)?;
    let version = api.page(&b.name, &format!("__file?path={}&v={}", b.path, b.commit), None)?;
    let kept = [&asset, &version].iter().any(|r| r.header("cache-control").contains("immutable"));
    Ok(json!({ "kept": kept, "asset": [asset.status, asset.header("cache-control"), asset.text], "version": [version.status, version.header("cache-control")] }))
}

/// The other asset's bytes, by its path (`[status, bytes]`).
fn other_asset(api: &Api, b: &Blobbed) -> Result<Value> {
    let r = api.page(&b.name, b.other.strip_prefix("site/").expect("a site file"), None)?;
    Ok(json!([r.status, r.text]))
}

/// What `blobs_never_kept` and the crash after it check, each a skip where
/// the fake's levers are not the lanes'.
const BLOBBED_CHECKS: [&str; 6] = [
    "a declared asset stored as a blob is served its bytes, revalidated, and so is its version: never kept for good",
    "a refresh held between its two pointer reads serves the commit before it whole: its pin, and both assets' bytes, the first commit's (FIN-407)",
    "released, the refresh publishes the next commit whole: its pin and both assets' bytes",
    "a refresh cut between its two pointer reads publishes nothing: live still the commit before, both assets' bytes its own, neither kept for good",
    "after a crash, a refresh cut between its pointer reads kept nothing of it: live the commit before, both assets' bytes its own, revalidated, never kept for good",
    "its refresh replayed lands the next commit whole, its pin and both assets' bytes; replayed again, the same",
];

/// FIN-391 and FIN-407: a blob's bytes come by the pointer table, which a
/// refresh publishes with the tree and its pin, all or none, after every
/// pointer is read: so a refresh mid-read serves the commit before it,
/// whole, and a refresh cut between two reads (the second failing)
/// publishes nothing, which the caller checks again after a crash, then
/// replays. A declared asset stored as a blob is still never kept for
/// good, nor its version (FIN-391). The cut read stays failing until the
/// caller clears it.
fn blobs_never_kept(s: &mut Suite, api: &Api, owner: &Keys) -> Result<Blobbed> {
    let name = s.named(api, owner, "restart-blobbed")?;
    let c = s.create(api, owner, &name)?;
    api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "public" })))?;
    let upload = |text: &str| -> Result<String> {
        let bytes = text.as_bytes().to_vec();
        let sha = hex::encode(<sha2::Sha256 as sha2::Digest>::digest(&bytes));
        let r = api.call(Call { method: "PUT", url: format!("{}/api/f/{name}/blobs/{sha}", api.base), body: Some(bytes.clone()), keys: Some(owner), ..Call::default() })?;
        anyhow::ensure!(r.status == 200, "a blob's upload: {r}");
        Ok(fragment_core::blob::pointer(&sha, bytes.len() as u64))
    };
    let (a, b) = ("site/assets/a-Ikq0sZO3.js", "site/assets/b-S4M26L7U.js");
    let (a1, b1) = (upload("console.log('a, first')")?, upload("console.log('b, first')")?);
    let first = s.commit(&c, &[("fragment.json", Some(br#"{"immutable":["assets/**"]}"#)), ("site/index.html", Some(b"<p>blobs</p>")), (a, Some(a1.as_bytes())), (b, Some(b1.as_bytes()))]);
    s.deploy(&c);
    let mut blobbed = Blobbed { name: name.clone(), path: a.into(), other: b.into(), commit: first.clone(), next: String::new() };
    let deployed = blob_caching(api, &blobbed)?;
    s.ok(
        "a declared asset stored as a blob is served its bytes, revalidated, and so is its version: never kept for good",
        deployed["kept"] == false && deployed["asset"][2] == "console.log('a, first')" && deployed["version"][0] == 200,
        &deployed,
    );

    // a refresh racing a change of both: live's refresh to the next commit
    // held at its second pointer read, a reader meanwhile served the first
    // commit whole (its pin, its tree and its pointers); released, the next
    let (a2, b2) = (upload("console.log('a, second')")?, upload("console.log('b, second')")?);
    let second = s.commit(&c, &[(a, Some(a2.as_bytes())), (b, Some(b2.as_bytes()))]);
    let repo = c["repo"].as_str().filter(|r| !r.is_empty()).ok_or_else(|| anyhow::anyhow!("{name}'s repo: {c}"))?.to_string();
    s.fake.hold_file_read(Some(b));
    s.fake.set_branch(&repo, "live", &second);
    let (held, during, released) = std::thread::scope(|scope| -> Result<(bool, Value, Value)> {
        let refreshing = scope.spawn(|| api.signed(owner, "POST", &format!("/api/f/{name}/refresh"), Some(&json!({}))));
        let held = s.eventually(Duration::from_secs(30), || s.fake.read_held());
        let during = json!({ "pins": api.status(owner, &name)?.body["pins"], "a": blob_caching(api, &blobbed)?, "b": other_asset(api, &blobbed)? });
        s.fake.hold_file_read(None);
        let r = refreshing.join().expect("the refresh's thread")?;
        Ok((held, during, json!({ "status": r.status, "pins": api.status(owner, &name)?.body["pins"], "a": blob_caching(api, &blobbed)?, "b": other_asset(api, &blobbed)? })))
    })?;
    s.ok(
        "a refresh held between its two pointer reads serves the commit before it whole: its pin, and both assets' bytes, the first commit's (FIN-407)",
        held && during["pins"]["live"] == first.as_str() && during["a"]["asset"][2] == "console.log('a, first')" && during["b"] == json!([200, "console.log('b, first')"]) && during["a"]["kept"] == false,
        json!({ "held": held, "during": during }),
    );
    s.ok(
        "released, the refresh publishes the next commit whole: its pin and both assets' bytes",
        released["status"] == 200 && released["pins"]["live"] == second.as_str() && released["a"]["asset"][2] == "console.log('a, second')" && released["b"] == json!([200, "console.log('b, second')"]),
        &released,
    );

    // a refresh cut between two pointer reads (the second failing): nothing
    // published, before a crash and after it (the caller's), then replayed
    let (a3, b3) = (upload("console.log('a, third')")?, upload("console.log('b, third')")?);
    let third = s.commit(&c, &[(a, Some(a3.as_bytes())), (b, Some(b3.as_bytes()))]);
    s.fake.fail_file_read(Some(b));
    s.fake.set_branch(&repo, "live", &third);
    let refused = api.signed(owner, "POST", &format!("/api/f/{name}/refresh"), Some(&json!({})))?;
    let cut = json!({ "status": refused.status, "pins": api.status(owner, &name)?.body["pins"], "a": blob_caching(api, &blobbed)?, "b": other_asset(api, &blobbed)? });
    s.ok(
        "a refresh cut between its two pointer reads publishes nothing: live still the commit before, both assets' bytes its own, neither kept for good",
        refused.status != 200 && cut["pins"]["live"] == second.as_str() && cut["a"]["asset"][2] == "console.log('a, second')" && cut["b"] == json!([200, "console.log('b, second')"]) && cut["a"]["kept"] == false,
        &cut,
    );
    blobbed.commit = second;
    blobbed.next = third;
    Ok(blobbed)
}

pub fn restart(s: &mut Suite, _: &Api) -> Result<()> {
    // an own key's computer from before the move, where the run makes computers
    if !s.section_using("restart", &[crate::Need::Node, crate::Need::Deployment, crate::Need::Levers], &[crate::Need::Computers]) {
        return Ok(());
    }
    let api = s.api();
    let owner = api.person()?;
    // the member signs in with a browser too: its sessions must outlive the restart
    let member_session = api.sign_in(MEMBER_EMAIL)?;
    let member = Keys::generate();
    api.approve(&member_session, &member)?;
    let name = s.named(&api, &owner, "restart")?;
    let c = s.create(&api, &owner, &name)?;
    api.share(&name, member.pubkey_hex(), "editor")?;
    let live = ship(s, &c, TODO_APP, TODO_JSON);
    // a site session on the fragment, and the fragment's VAPID key (sealed like a secret)
    let member_site = site_cookie(&api, &member_session, &name)?;
    // and the member's key's own, as a native app opens the fragment (native.rs)
    let member_key_site = super::native::key_site_cookie(&api, &member, &name)?;
    let push_key = |api: &Api| api.page(&name, "__push-key", Some(&format!("fragment_site={member_site}")));
    let r = push_key(&api)?;
    anyhow::ensure!(r.status == 200 && r.body["key"].is_string(), "push key setup: {r}");
    let vapid = r.body["key"].clone();
    let first = api.op(&owner, &name, "add_todo", "r1", json!({ "text": "survives" }))?;
    // the registry: a key added, and one revoked, before the restart
    let (added, revoked) = (Keys::generate(), api.person()?);
    let add = "/api/identities/me/keys";
    let r = api.signed(&revoked, "POST", add, Some(&json!({ "proof": api.proof(&added, "POST", add, &revoked) })))?;
    let r2 = api.signed(&added, "DELETE", &format!("/api/identities/me/keys/{}", revoked.pubkey_hex()), None)?;
    anyhow::ensure!(r.status == 200 && r2.status == 200, "registry setup: {r} {r2}");
    // a ledger: a month with something spent
    let paid = s.named(&api, &owner, "restart-paid")?;
    let pc = s.create(&api, &owner, &paid)?;
    ship(s, &pc, LEDGER_APP, LEDGER_JSON);
    // the deploy lands: a query answers once it has
    s.eventually(Duration::from_secs(30), || api.op(&owner, &paid, "notes", "q", json!({})).is_ok_and(|r| r.status == 200));
    let r = api.op(&owner, &paid, "summarize", "before", json!({ "text": "before the restart" }))?;
    jobs::settle(&api, &owner, &paid, jobs::started(&r), &["succeeded"], Duration::from_secs(40));
    // a scheduled record (docs/api.md, "Scheduled records"), due next new year
    let scheduled = api.signed(&owner, "POST", &format!("/api/f/{paid}/schedules"), Some(&json!({ "cron": "0 0 1 1 *", "channel": "talk", "record": { "text": "kept" } })))?;
    anyhow::ensure!(scheduled.status == 200, "a scheduled record: {scheduled}");
    let paid_npub = api.status(&owner, &paid)?.body["npub"].as_str().unwrap_or("").to_string();
    // A held run bought its first decision, but the second was refused.
    // Restart and replay must reuse the first decision's durable receipt.
    let decider = s.named(&api, &owner, "restart-decide")?;
    let dc = s.create(&api, &owner, &decider)?;
    ship(s, &dc, LEDGER_APP, LEDGER_JSON);
    let decision = json!({ "input": "chips", "questions": { "snack": { "type": "predicate", "instructions": "Is it a snack?" } } });
    s.ai.pass_next(1);
    s.ai.fail_next(&[400]);
    let r = api.op(&owner, &decider, "decide_twice", "before", decision.clone())?;
    let decision_held = jobs::settle(&api, &owner, &decider, jobs::started(&r), &["held"], Duration::from_secs(40));
    anyhow::ensure!(decision_held["status"] == "held", "decision restart setup: {decision_held}");
    let decisions_before = s.ai.calls().iter().filter(|c| c.model == fragment_core::decide::Model::ClefFlash.id()).count();
    // an operator's grant and the fragment's cap: commands the ledger keeps
    let op_session = api.sign_in("operator@e2e.test")?;
    let op_id = api.approve(&op_session, &s.operator)?.body["id"].as_str().unwrap_or("").to_string();
    let owner_id = api.identity(&owner)?;
    let grant = json!({ "id": "restart-g", "micros": 1_000_000, "by": op_id, "why": "before the restart" });
    let r = api.signed(&s.operator, "POST", &format!("/api/ledger/{owner_id}/grant"), Some(&grant))?;
    let cap = json!({ "id": "restart-c", "micros": 7_000_000 });
    let r2 = api.signed(&owner, "PUT", &format!("/api/f/{paid}/cap"), Some(&cap))?;
    anyhow::ensure!(r.status == 200 && r2.status == 200, "ledger setup: {r} {r2}");
    // the step's charge goes with the fragment's meters, just after it
    let step_rows = || api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": owner_id, "op": "entries", "prefix": format!("step:{paid}@") }))).map(|r| r.body["entries"].as_array().map_or(0, Vec::len)).unwrap_or(0);
    s.eventually(Duration::from_secs(40), || step_rows() == 1);
    let balance = api.signed(&owner, "GET", "/api/ledger", None)?.body["balanceMicros"].clone();
    let (book_before, version) = book_of(&api, &owner)?;
    anyhow::ensure!(book_before["models"].is_array() && added_key_price(&book_before).is_none(), "the ledger's book before the restart: {book_before}");
    // what a fragment's members are doing (listed.rs): the fragment's own
    // copy of its agent's newest turn, and the owner's row that carries it
    let busy = s.named(&api, &owner, "restart-listed")?;
    let bc = s.create(&api, &owner, &busy)?;
    let (hand, hand_id) = super::delegation::agent_of(&api, &owner)?;
    let r = api.signed(&owner, "PUT", &format!("/api/f/{busy}/members/{hand_id}"), Some(&json!({ "role": "editor" })))?;
    s.commit(&bc, &[("fragment.json", Some(posts::LISTED_JSON.as_bytes()))]);
    s.deploy(&bc);
    let asked = json!({ "id": "r1", "body": { "kind": "turn.asked", "turn": "t1", "asks": owner_id } });
    let r2 = api.signed(&hand, "POST", &format!("/api/f/{busy}/channels/work"), Some(&asked))?;
    let listed_before = s.eventually(Duration::from_secs(20), || !posts::listed_of(&api, &owner, &busy).is_empty()).then(|| posts::listed_of(&api, &owner, &busy));
    anyhow::ensure!(r.status == 200 && r2.status == 200 && listed_before.as_ref().is_some_and(|l| l[0].2 == "turn.asked"), "listed setup: {r} {r2} {listed_before:?}");
    // a paused operation: its pause is a row, not a cached list
    let r = api.signed(&owner, "POST", &format!("/api/f/{paid}/pause"), Some(&json!({ "op": "summarize", "paused": true })))?;
    anyhow::ensure!(r.status == 200, "pause setup: {r}");
    // a fragment with code, triggers, and a channel
    let (stored, sc) = jobs::jobs_fragment(s, &api, &owner, "restart-code", |m| m["operations"]["save"]["description"] = json!("Save texts to the feed."))?;
    // a sealed secret its job fetches with, and a channel with records in it
    let r = jobs::set_secret(&api, &owner, &stored, SECRET, &["127.0.0.1"])?;
    anyhow::ensure!(r.status == 200, "secret setup: {r}");
    let r = api.op(&owner, &stored, "save", "before", json!({ "texts": ["one", "two"], "source": "restart" }))?;
    let seq_before = jobs::records(&api, &owner, &stored, "feed").last().and_then(|r| r["seq"].as_i64()).unwrap_or(0);
    anyhow::ensure!(r.status == 200 && seq_before == 2, "channel setup: {r} (feed at {seq_before})");
    let code_before = api.status(&owner, &stored)?.body["code"].clone();
    anyhow::ensure!(code_before["operations"]["save"]["kind"] == "mutation" && code_before["operations"]["save"]["description"] == "Save texts to the feed.", "code setup: {code_before}");
    // a person's search, archiving, dock and pins (principal.rs), and a chat's search outbox (search.rs)
    let talk = s.named(&api, &owner, "restart-talk")?;
    let r = api.create_with(&owner, json!({ "name": talk, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "chat setup: {r}");
    let say = |api: &Api, id: &str, text: &str| api.signed(&owner, "POST", &format!("/api/f/{talk}/channels/chat"), Some(&json!({ "id": id, "body": { "text": text } })));
    let found = |api: &Api, q: &str| {
        let r = api.signed(&owner, "GET", &format!("/api/search?q={q}"), None);
        r.ok().and_then(|r| r.body["messages"].as_array().map(|l| l.iter().filter(|m| m["fragment"] == talk.as_str()).count())).unwrap_or(0)
    };
    let said = s.eventually(Duration::from_secs(30), || say(&api, "k1", "kale outlives restarts").is_ok_and(|r| r.status == 200));
    let r = api.signed(&owner, "PUT", &format!("/api/fragments/{talk}/archived"), Some(&json!({ "archived": true })))?;
    // and their dock (#587): an app of theirs taken off it
    let docked = api.signed(&owner, "PUT", &format!("/api/fragments/{stored}/dock"), Some(&json!({ "dock": false })))?;
    // and their pins (Paul, 2026-10-31): the chat pinned
    let pinned = api.signed(&owner, "PUT", &format!("/api/fragments/{talk}/pinned"), Some(&json!({ "pinned": true })))?;
    let searched = s.eventually(Duration::from_secs(30), || found(&api, "kale") == 1);
    anyhow::ensure!(said && r.status == 200 && docked.status == 200 && pinned.status == 200 && searched, "search setup: {r} {docked} {pinned}");
    // sharing: an invite waiting, and who has access as the access view says it
    let invitee = format!("restart-invitee-{}@e2e.test", &Keys::generate().pubkey_hex()[..8]);
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/invites"), Some(&json!({ "email": invitee, "role": "viewer" })))?;
    anyhow::ensure!(r.status == 200 && !r.body["invited"].is_null(), "invite setup: {r}");
    // and one to someone who signs in already, waiting for their yes (decision 63)
    let asked_person = api.person()?;
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/invites"), Some(&json!({ "email": Api::email_of(&asked_person), "role": "viewer" })))?;
    anyhow::ensure!(r.status == 200 && !r.body["invited"].is_null(), "an invite waiting for a yes, setup: {r}");
    let access_row = |api: &Api| -> Value {
        let r = api.signed(&owner, "GET", "/api/access", None).ok();
        r.and_then(|r| r.body["fragments"].as_array().and_then(|a| a.iter().find(|f| f["name"] == name.as_str()).cloned())).unwrap_or_default()
    };
    let access_before = access_row(&api);
    anyhow::ensure!(
        access_before["members"].as_array().is_some_and(|m| m.iter().any(|m| m["email"] == MEMBER_EMAIL && m["role"] == "editor")) && access_before["invites"][0]["email"] == invitee.as_str(),
        "access setup: {access_before}"
    );
    // an agent's name and picture (faces.rs): its fragment's, in its own
    // storage and its git, shown from its face. An agent's identity is its
    // computer's to give: none on celld
    let face = match s.on_celld() {
        true => None,
        false => {
            let (face_owner, face_session) = super::templates::person(&api)?;
            let (faced, face_id) = super::faces::agent_of(s, &api, &face_owner, "restart-face", "Juniper")?;
            let faced = faced["name"].as_str().unwrap_or("").to_string();
            let face_png = super::faces::orange();
            let (w, d) = super::faces::set_face(&api, &face_owner, &faced, Some("Frank"), Some(Some(&face_png)), None)?;
            let face_path = super::faces::picture_path(&face_id, &face_png);
            let shown = s.eventually(Duration::from_secs(30), || super::faces::row(&api, &face_owner, &faced)["picture"] == face_path.as_str());
            anyhow::ensure!(w.status == 200 && d.is_some_and(|d| d.status == 200) && shown, "face setup: {w}");
            Some((face_owner, face_session, faced, face_png, face_path))
        }
    };
    // a tool loop held after the call it bought (a tool call), its next
    // call refused for good (ai_tools.rs)
    let tooled = ai_tools::tools_fragment(s, &api, &owner, "restart-tools")?;
    s.ai.reply_next(&[Reply::Tools(vec![("lookup".into(), json!({ "word": "shard" }))])]);
    s.ai.pass_next(1);
    s.ai.fail_next(&[400]);
    let tools_held = ai_tools::look_up(&api, &owner, &tooled, "before", json!({ "question": "What is a shard?" }), Duration::from_secs(40))?;
    anyhow::ensure!(tools_held["status"] == "held", "tool loop setup: {tools_held}");
    let tool_calls_before = s.ai.calls().len();
    // a CLI's code asked for and an own key's sign-in begun, each left
    // under way across the restart: their state is the registry's and the
    // person's Vault's rows, and the browser's cookie; and an own key their
    // computer kept from before the move (M16), owed to their Vault
    let pending_key = Keys::generate();
    let pending_code = api.cli_begin(&pending_key)?.body["code"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(!pending_code.is_empty(), "pending CLI code setup");
    // an own key's computer from before the move: none on celld
    let own_key = match s.on_celld() {
        true => None,
        false => {
            let connector = api.person()?;
            let connector_session = api.sign_in(&Api::email_of(&connector))?;
            let made = api.signed(&connector, "POST", "/api/computers", Some(&json!({})))?;
            let computer = made.body["computer"].as_str().unwrap_or_default().to_string();
            let kept = api.unsigned("POST", "/api/test/computer", Some(&json!({ "computer": computer, "op": "legacy-own-key", "provider": crate::SWAP_OWN, "key": OWN_KEPT })))?;
            let asked = super::credentials::shell_authorize(&api, &connector_session)?;
            let bound = super::credentials::own_key_cookie(&asked);
            let back = super::credentials::sent_back(&api, asked.body["url"].as_str().unwrap_or_default())?;
            anyhow::ensure!(made.status == 200 && kept.body["held"] == json!([crate::SWAP_OWN]) && asked.status == 200 && !bound.is_empty() && back.contains("code="), "pending sign-ins setup: {made} {kept} {asked} {back}");
            Some((connector, connector_session, bound, back, computer))
        }
    };
    // a month of uses its computer owes its ledger from before the move
    // (M16, Computer step 7), made last month's as the step keeps one, and
    // handed over by no request before the restart
    let last_month = fragment_core::ledger::Month(fragment_core::ledger::Month::of(crate::api::now_ms()).0 - 1).label();
    let owed_uses = json!([{ "agent": "restart-agent--a1b2", "provider": "github", "calls": 3, "micros": 0 }, { "agent": "restart-agent--a1b2", "provider": "perplexity", "calls": 2, "micros": 15_000 }]);
    if let Some((_, _, _, _, computer)) = &own_key {
        let r = api.unsigned("POST", "/api/test/computer", Some(&json!({ "computer": computer, "op": "legacy-uses", "month": last_month, "row": owed_uses })))?;
        anyhow::ensure!(r.status == 200 && r.body["owed"][&last_month] == owed_uses, "owed uses setup: {r}");
    }

    s.stop()?;
    let api = s.start_with_a_key_more()?;
    let (book, shown) = book_of(&api, &owner)?;
    s.ok(
        "after a restart whose configuration adds an operator key's row, its version as it was, a ledger made before charges with that book: the key at its row's price",
        added_key_price(&book) == Some(json!({ "key": ADDED_KEY.0, "micros": 20_000, "per": 1 })) && shown == version,
        format!("{} (version {shown}, before {version})", book["keys"]),
    );
    let kept = api.signed(&owner, "GET", &format!("/api/f/{paid}/schedules"), None)?;
    let kept_talk = |api: &Api| jobs::records(api, &owner, &paid, "talk").into_iter().filter(|r| r["body"] == json!({ "text": "kept" })).collect::<Vec<_>>();
    let lever = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": paid, "op": "cron-now" })))?;
    let fired = s.eventually(Duration::from_secs(30), || kept_talk(&api).len() == 1);
    s.ok(
        "after a restart a fragment's scheduled record is kept as it was, and fires, as the fragment",
        kept.body["schedules"] == json!([scheduled.body["schedule"]]) && lever.body["records"] == 1 && fired && kept_talk(&api)[0]["principal"] == paid_npub.as_str(),
        json!({ "kept": kept.body, "lever": lever.body, "talk": kept_talk(&api) }),
    );
    let typed = api.type_code(&member_session, &pending_code)?;
    let pressed = api.add_code(&member_session, &pending_code)?;
    let theirs = api.signed(&pending_key, "GET", "/api/identities/me", None)?;
    s.ok(
        "after a restart a CLI's code asked for before it is still good: typed, it adds its key",
        typed.status == 200 && pressed.status == 200 && theirs.status == 200 && theirs.body["email"] == MEMBER_EMAIL,
        json!({ "typed": typed.status, "added": pressed.status, "me": theirs.body }),
    );
    const OWN_KEY: &str = "after a restart an own key's sign-in begun before it finishes, in the browser that began it, signed in: connected";
    const OWN_KEY_KEPT: &str = "after a restart an own key its computer kept from before the move is still owed, and goes to its person's Vault as they read their connections: set, and the computer holds it no more";
    const OWED_USES: &str = "after a restart a computer's month of uses from before the move, owed, is handed to its owner's ledger as its owner reads its view, once, whole";
    match own_key {
        Some((connector, connector_session, bound, back, computer)) => {
            let page = super::credentials::came_back(&api, &back, &[&bound, &format!("fragment_session={connector_session}")])?;
            let state = api.signed(&connector, "GET", "/api/connections", None)?;
            let state_of = |p: &str| state.body["providers"].as_array().and_then(|l| l.iter().find(|x| x["provider"] == p)).map(|x| x["state"].clone()).unwrap_or(Value::Null);
            s.ok(OWN_KEY, page.status == 200 && page.text.contains("is connected") && state_of(crate::SWAP_ROUTER) == "set", json!({ "page": page.to_string(), "connections": state.body }));
            let held = api.unsigned("POST", "/api/test/computer", Some(&json!({ "computer": computer, "op": "legacy-own-key", "provider": crate::SWAP_OWN })))?;
            s.ok(OWN_KEY_KEPT, state_of(crate::SWAP_OWN) == "set" && held.body["held"] == json!([]) && !state.text.contains(OWN_KEPT), json!({ "state": state_of(crate::SWAP_OWN), "held": held.body["held"] }));
            // its owner reads its view (the shell, Settings)
            let looked = api.signed(&connector, "GET", &format!("/api/computers/{computer}"), None)?;
            let owed = || api.unsigned("POST", "/api/test/computer", Some(&json!({ "computer": computer, "op": "legacy-uses" }))).map(|r| r.body["owed"].clone()).unwrap_or(Value::Null);
            let taken = s.eventually(Duration::from_secs(30), || owed() == json!({}));
            let got = api.signed(&connector, "GET", &format!("/api/ledger/uses/{last_month}"), None)?;
            let once = json!([{ "provider": "github", "agent": "restart-agent--a1b2", "calls": 3, "micros": 0 }, { "provider": "perplexity", "agent": "restart-agent--a1b2", "calls": 2, "micros": 15_000 }]);
            s.ok(OWED_USES, looked.status == 200 && taken && got.body["uses"] == once, json!({ "taken": taken, "ledger": got.body }));
        }
        None => {
            s.skip(OWN_KEY, NO_COMPUTERS);
            s.skip(OWN_KEY_KEPT, NO_COMPUTERS);
            s.skip(OWED_USES, NO_COMPUTERS);
        }
    }
    const FACE: &str = "after a restart an agent keeps its name and picture: its owner's list, its picture's address, and the share sheet show them";
    match face {
        Some((face_owner, face_session, faced, face_png, face_path)) => {
            let face_row = super::faces::row(&api, &face_owner, &faced);
            let face_got = super::faces::fetched(&api, &face_path)?;
            let face_sheet = super::signin::with_session(&api, "GET", &format!("/share/{faced}"), &face_session)?;
            s.ok(
                FACE,
                face_row["title"] == "Frank" && face_row["picture"] == face_path.as_str() && face_got.status == 200 && face_got.bytes == face_png && face_sheet.text.contains("Frank") && face_sheet.text.contains(&face_path),
                json!({ "row": face_row, "picture": face_got.status, "sheet": face_sheet.status }),
            );
        }
        None => s.skip(FACE, NO_COMPUTERS),
    }
    let access_after = access_row(&api);
    s.ok(
        "after a restart the access view answers as it did: who is in, by email, and the invite waiting",
        access_after == access_before,
        format!("{access_before} → {access_after}"),
    );
    let waiting = api.signed(&asked_person, "GET", "/api/invites", None)?;
    let yes = api.signed(&asked_person, "POST", &format!("/api/invites/{name}/accept"), Some(&json!({})))?;
    let theirs = api.status(&asked_person, &name)?;
    s.ok(
        "after a restart an invite waiting for its person's yes still waits for them, and their yes makes them a member",
        waiting.body["invites"].as_array().is_some_and(|l| l.iter().any(|i| i["fragment"] == name.as_str() && i["role"] == "viewer"))
            && yes.status == 200
            && theirs.body["role"] == "viewer",
        format!("{waiting} {yes} {theirs}"),
    );
    // the row a member added now gets is made from the fragment's own copy:
    // only a copy that survived the restart carries the agent's turn
    let listed_after = posts::listed_of(&api, &owner, &busy);
    let newcomer = api.person()?;
    let r = api.share(&busy, &api.identity(&newcomer)?, "viewer")?;
    let theirs = s.eventually(Duration::from_secs(20), || posts::listed_of(&api, &newcomer, &busy) == listed_after);
    s.ok(
        "after a restart a list keeps what an agent was doing, and the fragment its own copy: a member added after it is sent the agent's turn",
        listed_before.as_ref() == Some(&listed_after) && r.status == 200 && theirs,
        json!({ "before": listed_before, "after": listed_after, "newcomer": posts::listed_of(&api, &newcomer, &busy) }),
    );
    s.ai.say_next(&["A small piece of something larger."]);
    api.signed(&owner, "POST", &format!("/api/f/{tooled}/replay"), Some(&json!({ "run": tools_held["id"] })))?;
    let tools_done = jobs::settle(&api, &owner, &tooled, tools_held["id"].as_i64().unwrap_or(0), &["succeeded", "held"], Duration::from_secs(40));
    let made = s.ai.calls()[tool_calls_before..].to_vec();
    let kept = &tools_done["output"]["answers"][0];
    s.ok(
        "after a restart a replayed tool loop reuses the tool call it bought (its message and timing as kept), and buys only the call refused before",
        tools_done["status"] == "succeeded"
            && made.len() == 1
            && kept["finish_reason"] == "tool_calls"
            && kept["timing"]["calls"] == 1
            && made[0].body["messages"][1] == kept["message"]
            && made[0].body["messages"][2]["content"] == "a small piece of something larger"
            && tools_done["output"]["text"] == "A small piece of something larger.",
        json!({ "run": tools_done, "calls": made.len() }),
    );
    let r = api.op(&owner, &name, "add_todo", "r1", json!({ "text": "survives" }))?;
    s.ok("after a restart the replay returns the stored result", r.body["replayed"] == true && r.body["result"] == first.body["result"], &r);
    api.signed(&owner, "POST", &format!("/api/f/{decider}/replay"), Some(&json!({ "run": decision_held["id"] })))?;
    let decision_done = jobs::settle(&api, &owner, &decider, decision_held["id"].as_i64().unwrap_or(0), &["succeeded", "held"], Duration::from_secs(40));
    let decisions_after = s.ai.calls().iter().filter(|c| c.model == fragment_core::decide::Model::ClefFlash.id()).count();
    s.ok("after a restart a replay reuses the first paid decision and buys only the previously refused second", decision_done["status"] == "succeeded" && decision_done["output"]["one"] == decision_done["output"]["two"] && decisions_after == decisions_before + 1, &decision_done);
    s.ok("after a restart the app's rows survive", count(&api, &owner, &name) == 1, "count");
    let r = api.status(&member, &name)?;
    s.ok("after a restart members survive", r.status == 200 && r.body["role"] == "editor", &r);
    let r = api.signed(&added, "GET", "/api/identities/me", None)?;
    s.ok("after a restart the registry still knows an added key", r.status == 200, &r);
    let r = api.signed(&revoked, "GET", "/api/fragments", None)?;
    s.ok("and a revoked key stays revoked", r.status == 401, &r);
    let r = api.signed(&owner, "GET", "/api/ledger", None)?;
    let steps = api.unsigned("POST", "/api/test/ledger", Some(&json!({ "identity": owner_id, "op": "entries", "prefix": format!("step:{paid}@") })))?;
    let settled = steps.body["entries"].as_array().is_some_and(|e| e.len() == 1 && super::ledger::charged(&e[0]).is_some());
    // the fragments' meters land when their batches do: requests and a few
    // dynamic workers' days (3000 µ$ each) may have charged the owner since
    let kept = r.body["balanceMicros"].as_i64().zip(balance.as_i64()).is_some_and(|(now, then)| now <= then && then - now < 50_000 && then < 51_000_000 && then > 50_000_000);
    s.ok("after a restart the ledger is what it was: the step's charge, the balance less it", r.status == 200 && settled && kept, json!({ "ledger": r.body, "then": balance, "steps": steps.body }));
    let capped = r.body["fragments"].as_array().is_some_and(|f| f.iter().any(|f| f["fragment"] == paid.as_str() && f["capMicros"] == 7_000_000));
    let again = api.signed(&s.operator, "POST", &format!("/api/ledger/{owner_id}/grant"), Some(&grant))?;
    let other = api.signed(&s.operator, "POST", &format!("/api/ledger/{owner_id}/grant"), Some(&json!({ "id": "restart-g", "micros": 2_000_000, "by": op_id, "why": "" })))?;
    let cap_again = api.signed(&owner, "PUT", &format!("/api/f/{paid}/cap"), Some(&cap))?;
    let after = api.signed(&owner, "GET", "/api/ledger", None)?;
    s.ok(
        "and its commands: the cap holds, a grant or a cap again changes nothing, another body under a grant's id is 409",
        capped && again.status == 200 && other.status == 409 && cap_again.status == 200 && after.body["purchasedMicros"] == r.body["purchasedMicros"],
        format!("{again} | {other} | {cap_again} | {}", after.body),
    );

    let r = api.signed(&owner, "GET", &format!("/api/f/{paid}/runs?limit=1"), None)?;
    s.ok("after a restart a paused operation is still paused", r.status == 200 && r.body["paused"] == json!(["summarize"]), &r);
    let r = api.status(&owner, &stored)?;
    s.ok("after a restart the installed code is the same: its operations, schemas and descriptions", r.body["code"] == code_before, &r.body["code"]);
    let r = api.signed(&owner, "GET", &format!("/api/f/{stored}/triggers"), None)?;
    let on: Vec<Value> = r.body["triggers"].as_array().into_iter().flatten().map(|t| t["run"].clone()).collect();
    s.ok("and its triggers, in their order", on == vec![json!("ingest"), json!("ping"), json!("boom"), json!("tick")], &r);
    let r = api.signed(&owner, "GET", &format!("/api/f/{stored}/channels/feed"), None)?;
    s.ok("and its channels", r.status == 200, &r);
    let r = api.op(&owner, &stored, "save", "after", json!({ "texts": ["three"], "source": "restart" }))?;
    let next = jobs::records(&api, &owner, &stored, "feed").iter().find(|r| r["body"]["text"] == "three").and_then(|r| r["seq"].as_i64());
    s.ok("after a restart a channel's sequence goes on: the next record is n + 1", r.status == 200 && next == Some(seq_before + 1), format!("{next:?} after {seq_before}"));
    let token = sc["inboxToken"].as_str().unwrap_or("");
    let r = jobs::inbox(&api, &stored, token, &json!({ "source": "migrated", "payload": { "items": ["after the move"] } }), None)?;
    let run = r.body["runs"][0].as_i64().unwrap_or(0);
    let ran = jobs::settle(&api, &owner, &stored, run, &["succeeded", "held"], Duration::from_secs(40));
    let items = api.op(&owner, &stored, "items", "q", json!({}))?;
    s.ok(
        "and its channel trigger starts its run",
        ran["status"] == "succeeded" && items.body["result"].as_array().is_some_and(|a| a.iter().any(|i| i["text"] == "after the move" && i["source"] == "migrated")),
        &items,
    );
    // a job's fetch opens the secret sealed before the restart
    let seen: Arc<Mutex<Vec<String>>> = Arc::default();
    let log = Arc::clone(&seen);
    let handler: Handler = Arc::new(move |req| {
        log.lock().expect("upstream log").push(req.header("authorization").unwrap_or("").to_string());
        Response::json(200, &json!({ "items": ["fetched after the restart"] }))
    });
    let upstream = Server::start(0, handler)?;
    let r = api.op(&owner, &stored, "digest", "after", json!({ "url": format!("{}/data", upstream.url) }))?;
    let ran = jobs::settle(&api, &owner, &stored, jobs::started(&r), &["succeeded", "held"], Duration::from_secs(40));
    let got = seen.lock().expect("upstream log").clone();
    s.ok("after a restart a sealed secret opens: the job's fetch carries it", ran["status"] == "succeeded" && got == [format!("Bearer {SECRET}")], format!("{ran} {got:?}"));
    // and, holding it, it is still its owner's and their agents' alone
    // (FIN-352): its link refused as before the restart
    let shared = api.signed(&owner, "PUT", &format!("/api/f/{stored}/visibility"), Some(&json!({ "visibility": "link" })))?;
    let status = api.status(&owner, &stored)?;
    s.ok(
        "after a restart a fragment holding a key still has reach, and its link is refused (403 private_while_reaching)",
        shared.status == 403 && shared.body["reason"] == "private_while_reaching" && status.body["reach"] == true && status.body["visibility"] == "members",
        format!("{shared} {status}"),
    );
    // a browser's sessions, and the key its push subscriptions were made with
    let r = who(&api, &member_session)?;
    s.ok("after a restart a browser's platform session still signs it in", r.to_string().contains(MEMBER_EMAIL), &r);
    let r = push_key(&api)?;
    s.ok("and its site session on a fragment still works", r.status == 200, &r);
    let r = api.page(&name, "__push-key", Some(&member_key_site))?;
    s.ok("and so does a site session a key opened (native.rs)", r.status == 200, &r);
    s.ok("the fragment's VAPID key is the one it had (sealed, and opened again)", r.body["key"].is_string() && r.body["key"] == vapid, format!("{} vs {vapid}", r.body["key"]));
    s.ok("after a restart a person's search finds what it found", found(&api, "kale") == 1, "");
    let r = api.signed(&owner, "GET", "/api/fragments", None)?;
    let held = r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == talk.as_str() && f["archived"] == true));
    s.ok("and their archiving holds", held, &r);
    let off = r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == stored.as_str() && f["dock"] == false));
    s.ok("and the app they took off their dock is off it still", off, &r);
    let pin_held = r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == talk.as_str() && f["pinned"] == true));
    s.ok("and the chat they pinned is pinned still", pin_held, &r);
    let r = say(&api, "k2", "kale and chard")?;
    let next = s.eventually(Duration::from_secs(30), || found(&api, "kale") == 2);
    s.ok("and a chat's new message reaches it: its search outbox goes on", r.status == 200 && next, &r);

    let r = api.op(&owner, &name, "add_todo", "r2", json!({ "text": "before the crash" }))?;
    s.ok("a mutation before the crash", r.status == 200, &r);
    // Local workerd's Workflows keep a sleep as a timer in the process
    // (miniflare's engine: no alarm behind it), so one sleeping through a
    // crash of `wrangler dev` never wakes; Cloudflare's do, and celld's
    // (each instance a cell, its sleep an alarm: docs/self-host.md, seam 1).
    let napper = match s.durable_workflows() {
        true => Some(jobs::jobs_fragment(s, &api, &owner, "restart-jobs", |_| {})?.0),
        false => {
            s.skip("a job sleeping through a crash wakes and finishes, once", "local Workflows do not outlive their process");
            None
        }
    };
    // a delete whose cleanup the crash cuts short (cell ended.rs): the
    // fragment's alarm finishes it after
    let ended = s.named(&api, &owner, "restart-ended")?;
    s.create(&api, &owner, &ended)?;
    api.share(&ended, member.pubkey_hex(), "viewer")?;
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": ended, "op": "members", "fill": limits::MEMBERS_MAX })))?;
    anyhow::ensure!(r.status == 200, "members setup: {r}");
    let r = api.signed(&owner, "DELETE", &format!("/api/f/{ended}"), None)?;
    anyhow::ensure!(r.status == 200, "delete setup: {r}");
    let left = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": ended, "op": "ended" })))?;
    let lists_left = left.body["ended"][0]["lists"].as_i64().unwrap_or(0);
    s.ai.decide_next(&[json!({ "answers": {}, "usage": { "input_tokens": 300 } })]);
    let r = api.op(&owner, &decider, "decide", "bad-before-crash", decision)?;
    let bad_decision = jobs::settle(&api, &owner, &decider, jobs::started(&r), &["held"], Duration::from_secs(40));
    let calls_before_crash = s.ai.calls().iter().filter(|c| c.model == fragment_core::decide::Model::ClefFlash.id()).count();
    // a file's version (FIN-340), named before the crash
    s.commit(&c, &[("kept.md", Some(b"the same bytes"))]);
    let site = format!("fragment_site={member_site}");
    let files = api.call(Call { method: "GET", url: api.site_url(&name, "__files"), cookie: Some(site.clone()), extra: vec![("accept", "application/json".into())], ..Call::default() })?;
    let kept = files.body["files"].as_array().and_then(|a| a.iter().find(|f| f["path"] == "kept.md")).and_then(|f| f["commit"].as_str()).unwrap_or_default().to_string();
    anyhow::ensure!(fragment_core::site::valid_version(&kept), "a version before the crash: {files}");
    // FIN-391: a site's paths kept for good describe the commit they were
    // read from: a deploy whose install is refused leaves its tree served
    // with none of the last one's, before a crash and after it
    let unkept = kept_then_refused(s, &api, &owner, "restart-unkept", br#"{"operations":3}"#, "site/assets/new-B4k9Qz2m.js")?;
    let moved = kept_then_refused(s, &api, &owner, "restart-moved", br#"{"immutable":["fonts/**"],"operations":3}"#, "site/fonts/new.woff2")?;
    // the race is held and cut by the code.storage fake's levers
    let blobbed = match s.store_levers() {
        true => Some(blobs_never_kept(s, &api, &owner)?),
        false => {
            for label in BLOBBED_CHECKS {
                s.skip_lever(label, "held and failed file reads");
            }
            None
        }
    };
    // the nap starts last, just before the crash: running, its sleep under
    // way and its record not yet written when the node dies
    let nap = match napper {
        Some(jobs) => {
            let r = api.op(&owner, &jobs, "nap", "through-the-crash", json!({ "ms": 4000 }))?;
            let started = jobs::started(&r);
            let running = s.eventually(Duration::from_secs(10), || jobs::run(&api, &owner, &jobs, started).is_ok_and(|r| r.body["status"] == "running"));
            let asleep = running && !jobs::records(&api, &owner, &jobs, "feed").iter().any(|r| r["kind"] == "nap");
            anyhow::ensure!(asleep, "the nap sleeps when the node crashes");
            Some((jobs, started))
        }
        None => None,
    };
    s.crash()?;
    let api = s.start(false)?;
    if let Some((jobs, started)) = nap {
        let woke = jobs::settle(&api, &owner, &jobs, started, &["succeeded", "held"], Duration::from_secs(60));
        let naps = jobs::records(&api, &owner, &jobs, "feed").iter().filter(|r| r["kind"] == "nap").count();
        s.ok("a job sleeping through a crash wakes and finishes, once", woke["status"] == "succeeded" && naps == 1, format!("{woke} ({naps} nap records)"));
    }
    if let Some(blobbed) = blobbed {
        let seen = json!({ "pins": api.status(&owner, &blobbed.name)?.body["pins"], "a": blob_caching(&api, &blobbed)?, "b": other_asset(&api, &blobbed)? });
        s.ok(
            "after a crash, a refresh cut between its pointer reads kept nothing of it: live the commit before, both assets' bytes its own, revalidated, never kept for good",
            seen["pins"]["live"] == blobbed.commit.as_str() && seen["a"]["asset"][2] == "console.log('a, second')" && seen["b"] == json!([200, "console.log('b, second')"]) && seen["a"]["kept"] == false && seen["a"]["version"][0] == 200,
            &seen,
        );
        // its replay, the read answering again: the next commit whole; and again, the same
        s.fake.fail_file_read(None);
        let refresh = |api: &Api| api.signed(&owner, "POST", &format!("/api/f/{}/refresh", blobbed.name), Some(&json!({})));
        let (once, twice) = (refresh(&api)?, refresh(&api)?);
        let replayed = json!({ "once": once.status, "twice": twice.status, "pins": api.status(&owner, &blobbed.name)?.body["pins"], "a": blob_caching(&api, &blobbed)?, "b": other_asset(&api, &blobbed)? });
        s.ok(
            "its refresh replayed lands the next commit whole, its pin and both assets' bytes; replayed again, the same",
            once.status == 200 && twice.status == 200 && replayed["pins"]["live"] == blobbed.next.as_str() && replayed["a"]["asset"][2] == "console.log('a, third')" && replayed["b"] == json!([200, "console.log('b, third')"]),
            &replayed,
        );
    }
    let after: Vec<Value> = [&unkept, &moved].iter().map(|(name, added)| revalidated(&api, name, &["assets/a-Ikq0sZO3.js", added])).collect::<Result<_>>()?;
    s.ok(
        "after a crash a refused deploy's tree is still served with none of the last install's kept paths: its files revalidated, the new ones too",
        after.iter().all(|r| r["ok"] == true),
        json!(after),
    );
    let (book, shown) = book_of(&api, &owner)?;
    s.ok(
        "after a crash back on the configuration from before the key's row (a rollback), the ledger charges with that book again",
        book == book_before && shown == version,
        format!("{} (before: {})", book["keys"], book_before["keys"]),
    );
    api.signed(&owner, "POST", &format!("/api/f/{decider}/replay"), Some(&json!({ "run": bad_decision["id"] })))?;
    let bad_again = jobs::settle(&api, &owner, &decider, bad_decision["id"].as_i64().unwrap_or(0), &["held"], Duration::from_secs(40));
    s.ok("after a crash a malformed paid decision remains rejected without another vendor call", bad_again["error"] == bad_decision["error"] && bad_again["status"] == "held" && s.ai.calls().iter().filter(|c| c.model == fragment_core::decide::Model::ClefFlash.id()).count() == calls_before_crash, &bad_again);
    let r = api.op(&owner, &name, "add_todo", "r2", json!({ "text": "before the crash" }))?;
    s.ok("after a crash an acknowledged mutation replays", r.body["replayed"] == true, &r);
    s.ok("after a crash no acknowledged write is lost", count(&api, &owner, &name) == 2, "count");
    let r = api.status(&owner, &name)?;
    s.ok("after a crash pins and code survive", r.body["pins"]["live"] == live.as_str() && r.body["code"]["sha"] == live.as_str(), &r);
    let r = api.page(&name, &format!("__file?path=kept.md&v={kept}"), Some(&site))?;
    s.ok("after a crash a file's version still answers its bytes, kept for good", r.status == 200 && r.text == "the same bytes" && r.header("cache-control") == "private, max-age=31536000, immutable", &r);
    let r = api.signed(&member, "GET", "/api/fragments", None)?;
    s.ok("after a crash the member's list survives", r.text.contains(&name), &r);
    s.ok("and a person's search, both messages in it", found(&api, "kale") == 2, "");
    s.commit(&c, &[("after.md", Some(b"refreshes still land"))]);
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/file?path=after.md"), None)?;
    s.ok("after a crash a refresh still moves the pins", r.status == 200 && r.text == "refreshes still land", &r);
    let (cleaned, last) = s.ended_cleaned(&api, &ended);
    s.ok(&format!("after a crash a delete's cleanup it cut short finishes ({lists_left} lists were left to tell)"), lists_left > 0 && cleaned, last);
    let r = api.signed(&member, "GET", "/api/fragments", None)?;
    s.ok("and the deleted fragment has left its member's list", r.status == 200 && !r.text.contains(&format!("\"{ended}\"")), &r);
    openbao_restart(s)
}

/// The checks of OpenBao behind the cell's secrets, across its stop and
/// start (docs/self-host.md, seam 12).
const OPENBAO: [&str; 2] = [
    "with OpenBao down, a sign-in fails at once as the platform's own failure, with a reference and no word of OpenBao (fragment_core::public_error): the cell's read of its sign-in's secrets is an error, never a hang",
    "OpenBao started again unseals itself from its key file, initialised once, and the next sign-in reads its secrets: the cell not restarted",
];

/// OpenBao down, then up, under a node started fresh: no isolate holds the
/// secrets a sign-in reads (WorkOS's client id as it begins).
fn openbao_restart(s: &mut Suite) -> Result<()> {
    if !s.has_openbao() {
        for label in OPENBAO {
            s.skip(label, "the run's secrets are not OpenBao's (FRAGMENT_E2E_SECRETS=vars, or wrangler's own store)");
        }
        return Ok(());
    }
    s.stop()?;
    let api = s.start(false)?;
    s.openbao_down()?;
    let t0 = std::time::Instant::now();
    let r = api.unsigned("GET", "/auth/login?return=/&login_hint=openbao-down%40e2e.test", None)?;
    let took = t0.elapsed();
    s.ok(OPENBAO[0], r.status == 500 && r.error() == "host_failed" && r.message().contains("(reference ") && !r.text.contains("OpenBao") && took < Duration::from_secs(10), format!("{r} in {took:?}"));
    let up = s.openbao_up()?;
    let r = api.workos_callback("openbao-up@e2e.test")?;
    let signed = r.cookies().into_iter().any(|c| c.starts_with("fragment_session=") && c.len() > "fragment_session=".len() + 1);
    let once = s.openbao_initialisations()?;
    s.ok(OPENBAO[1], r.status == 302 && signed && once == 1, format!("{r} (OpenBao up again in {up:?}, initialised {once} time(s))"));
    Ok(())
}
