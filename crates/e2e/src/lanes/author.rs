//! The author-facing API (slice C): input schemas, channels and the effects
//! that fill them, the live socket, custom routes, the CLI's call and
//! channel, and the todo template driven in a real browser.

use std::io::Write;
use std::process::Stdio;
use std::time::Duration;

use anyhow::Result;
use fragment_nip98::Keys;
use fragment_proto::live::LiveOut;
use fragment_proto::{limits, ErrorCode};
use serde_json::{json, Value};

use super::app::ship;
use crate::api::{self, Api, Call, Socket};
use crate::Suite;

const CHAT_APP: &[u8] = include_bytes!("../../fixtures/chat.mjs");
const CHAT_JSON: &[u8] = include_bytes!("../../fixtures/chat.json");
const FORMAT_MJS: &[u8] = include_bytes!("../../fixtures/format.mjs");

/// A public chat fragment with its applib module deployed.
pub(super) fn chat(s: &Suite, api: &Api, owner: &Keys, base: &str) -> Result<(String, Value)> {
    let name = s.named(api, owner, base)?;
    let c = s.create(api, owner, &name)?;
    api.signed(owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "public" })))?;
    s.commit(&c, &[("applib/format.mjs", Some(FORMAT_MJS))]);
    ship(s, &c, CHAT_APP, CHAT_JSON);
    Ok((name, c))
}

fn records(api: &Api, keys: &Keys, name: &str, channel: &str, after: i64) -> Result<crate::api::Reply> {
    api.signed(keys, "GET", &format!("/api/f/{name}/channels/{channel}?after={after}"), None)
}

pub fn schemas(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("schemas", &[]) {
        return Ok(());
    }
    let owner = api.person()?;
    let (name, c) = chat(s, api, &owner, "schemas")?;
    let r = api.op(&owner, &name, "say", "v1", json!({ "text": "hi" }))?;
    s.ok("an input that fits the schema runs", r.status == 200, &r);
    let r = api.op(&owner, &name, "say", "v2", json!({}))?;
    s.ok("a missing required field is 400 naming it", r.status == 400 && r.message() == "input /text: is required", &r);
    let r = api.op(&owner, &name, "say", "v3", json!({ "text": 7 }))?;
    s.ok("a wrong type is 400", r.status == 400 && r.message().contains("/text: must be string"), &r);
    let r = api.op(&owner, &name, "say", "v4", json!({ "text": "hi", "loud": true }))?;
    s.ok("an extra property is 400", r.status == 400 && r.message().contains("/loud: is not an allowed property"), &r);
    let r = api.op(&owner, &name, "say", "v5", json!({ "text": "x".repeat(101) }))?;
    s.ok("a string over maxLength is 400", r.status == 400 && r.message().contains("at most 100 characters"), &r);
    let r = api.op(&owner, &name, "count", "q", json!({}))?;
    s.ok("refused inputs write nothing", r.body["result"]["n"] == 1, &r);
    let r = api.status(&owner, &name)?;
    s.ok("status shows each operation's schema", r.body["code"]["operations"]["say"]["input"]["required"] == json!(["text"]), &r.body["code"]);
    let live = r.body["code"]["sha"].clone();
    s.commit(&c, &[("fragment.json", Some(br#"{"operations":{"say":{"kind":"mutation","input":{"type":"object","properties":{"text":{"pattern":"^a"}}}}}}"#))]);
    s.deploy(&c);
    let r = api.status(&owner, &name)?;
    s.ok(
        "a schema outside the subset is refused at deploy, naming the keyword",
        r.body["code"]["sha"] == live && r.body["code"]["error"].as_str().is_some_and(|e| e.contains("pattern")),
        &r.body["code"],
    );
    s.commit(&c, &[("fragment.json", Some(br#"{"operations":{"fetch":{"kind":"query"}}}"#))]);
    s.deploy(&c);
    let r = api.status(&owner, &name)?;
    s.ok("an operation named fetch is refused (it is the App's route handler)", r.body["code"]["error"].as_str().is_some_and(|e| e.contains("reserved")), &r.body["code"]);
    // the facet never calls a reserved name, so the manifest may not declare one
    s.commit(&c, &[("fragment.json", Some(br#"{"operations":{"constructor":{"kind":"mutation"}}}"#))]);
    let refused = s.deploy(&c);
    let r = api.status(&owner, &name)?;
    s.ok(
        "an operation named constructor is refused at deploy, not answered unknown later",
        r.body["code"]["sha"] == live && r.body["code"]["error"].as_str().is_some_and(|e| e.contains(&refused[..12]) && e.contains("\"constructor\" is reserved")),
        &r.body["code"],
    );
    Ok(())
}

pub fn channels(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("channels", &[crate::Need::Fakes, crate::Need::Levers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let viewer = api.person()?;
    let stranger = api.person()?;
    let (name, _) = chat(s, api, &owner, "channels")?;
    api.share(&name, viewer.pubkey_hex(), "viewer")?;
    let owner_id = api.identity(&owner)?;

    let r = api.op(&owner, &name, "say", "c1", json!({ "text": "one" }))?;
    s.ok("a mutation publishes", r.status == 200, &r);
    api.op(&owner, &name, "say", "c2", json!({ "text": "two" }))?;
    let r = records(api, &owner, &name, "room", 0)?;
    let recs = r.body["records"].as_array().cloned().unwrap_or_default();
    s.ok("the channel holds its records in order", recs.len() == 2 && recs[0]["seq"] == 1 && recs[1]["body"]["text"] == "two", &r);
    s.ok("a record names who published it and its kind", recs[0]["principal"] == owner_id.as_str() && recs[0]["kind"] == "said", &r);
    let r = records(api, &owner, &name, "room", 1)?;
    s.ok("after= reads from a cursor", r.body["records"].as_array().map_or(0, |a| a.len()) == 1 && r.body["next"] == 2, &r);
    let r = api.op(&owner, &name, "say", "c1", json!({ "text": "one" }))?;
    s.ok("a replay publishes nothing again", r.body["replayed"] == true && records(api, &owner, &name, "room", 0)?.body["records"].as_array().map_or(0, |a| a.len()) == 2, &r);
    let r = records(api, &owner, &name, "ops", 0)?;
    let ops: Vec<&Value> = r.body["records"].as_array().map(|a| a.iter().collect()).unwrap_or_default();
    s.ok("each applied mutation is one ops record", ops.len() == 2 && ops[0]["body"] == json!({ "op": "say", "id": "c1" }), &r);

    let r = api.op(&owner, &name, "undeclared", "u1", json!({ "text": "lost" }))?;
    s.ok("publishing to an undeclared channel refuses the mutation", r.status == 422 && r.message().contains("not declared"), &r);
    // a record's body is bounded in bytes of JSON; `bulk`'s is its
    // padding and this much around it
    let edge = limits::RECORD_BODY_MAX_BYTES - r#"{"i":0,"pad":""}"#.len();
    let r = api.op(&owner, &name, "bulk", "over", json!({ "n": 1, "size": edge + 1 }))?;
    s.ok(
        "a record one byte over its limit refuses the mutation",
        r.code() == Some(ErrorCode::AppFailed) && r.message().contains(&limits::RECORD_BODY_MAX_BYTES.to_string()),
        &r,
    );
    let r = api.op(&owner, &name, "count", "q", json!({}))?;
    s.ok("a refused mutation's writes roll back", r.body["result"]["n"] == 2, &r);

    // author code shares a realm with the in-app checks; the supervisor's hold
    let r = api.op(&owner, &name, "reach", "x1", json!({}))?;
    s.ok("author code gets no reference to the effects list (the mutation fails and rolls back)", r.status == 422 && r.error() == "app_failed", &r);
    let r = api.op(&owner, &name, "count", "q", json!({}))?;
    s.ok("and writes nothing", r.body["result"]["n"] == 2, &r);
    let r = api.op(&owner, &name, "patched", "x2", json!({}))?;
    s.ok(
        "a record for events that passes a patched in-app check is refused by the supervisor",
        r.status == 422 && r.message().contains("refused its effects") && r.message().contains("\"events\" is the platform's"),
        &r,
    );
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/events"), None)?;
    let events = r.body["events"].as_array().cloned().unwrap_or_default();
    s.ok(
        "nothing forged reaches the audit trail, and the refusal is in it",
        !events.iter().any(|e| e["kind"] == "forged" || e["summary"] == "forged")
            && events.iter().any(|e| e["kind"] == "effects.refused" && e["data"]["op"] == "patched" && e["data"]["id"] == "x2"),
        &r,
    );
    let r = api.op(&owner, &name, "patched", "x2", json!({}))?;
    s.ok("its replay answers the committed result and refuses nothing again", r.status == 200 && r.body["replayed"] == true, &r);
    let r = api.op(&owner, &name, "say", "c3", json!({ "text": "still here" }))?;
    s.ok("the app goes on after a refusal", r.status == 200 && records(api, &owner, &name, "room", 2)?.body["records"][0]["body"]["text"] == "still here", &r);

    api.op(&owner, &name, "note", "n1", json!({ "text": "staff only" }))?;
    let r = records(api, &viewer, &name, "staff", 0)?;
    s.ok("an editors channel is refused to a viewer", r.status == 403, &r);
    let r = records(api, &owner, &name, "staff", 0)?;
    s.ok("and read by an editor", r.status == 200 && r.body["records"][0]["body"]["text"] == "staff only", &r);
    let r = records(api, &stranger, &name, "room", 0)?;
    s.ok("a public channel on a public fragment is read by anyone", r.status == 200, &r);
    let r = records(api, &stranger, &name, "ops", 0)?;
    s.ok("the ops channel is for viewers", r.status == 403, &r);
    let r = records(api, &owner, &name, "nope", 0)?;
    s.ok("an unknown channel is 404", r.status == 404, &r);
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/channels"), None)?;
    let list = r.body["channels"].as_array().cloned().unwrap_or_default();
    let read_of = |n: &str| list.iter().find(|c| c["name"] == n).map(|c| c["read"].clone()).unwrap_or(Value::Null);
    s.ok(
        "the channel list names each channel's reader and position",
        read_of("room") == "public" && read_of("staff") == "editor" && read_of("events") == "viewer" && list.iter().any(|c| c["name"] == "room" && c["seq"] == 3),
        &r,
    );
    let r = api.op(&viewer, &name, "whoami", "w", json!({}))?;
    s.ok("a method sees who called it and their role", r.body["result"] == json!({ "principal": api.identity(&viewer)?, "role": "viewer" }), &r);
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/events"), None)?;
    s.ok("the event log reads from the events channel", r.status == 200 && r.body["events"][0]["kind"] == "create", &r);
    let r = api.op(&owner, &name, "bulk", "edge", json!({ "n": 1, "size": edge }))?;
    let size = records(api, &owner, &name, "room", 3)?.body["records"][0]["body"].to_string().len();
    s.ok("and a record of exactly the limit is published", r.status == 200 && size == limits::RECORD_BODY_MAX_BYTES, format!("{r}; a body of {size} bytes"));
    super::posts::posts(s, api)
}

pub fn live(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("live", &[crate::Need::Levers]) {
        return Ok(());
    }
    let owner = api.person()?;
    let (name, c) = chat(s, api, &owner, "live")?;
    api.op(&owner, &name, "say", "l1", json!({ "text": "before" }))?;

    let mut a = Socket::open(api, &name, "__live", None, None)?;
    let hello = a.next()?;
    s.ok("a visitor's socket says hello with its role", hello["type"] == "hello" && hello["role"] == "public" && hello["principal"].as_str().is_some_and(|p| p.starts_with("anon:")), &hello);
    a.send(&json!({ "type": "subscribe", "channel": "room", "after": 0 }))?;
    let first = a.until("record", 5)?;
    let sub = a.until("subscribed", 5)?;
    s.ok("subscribing replays the backlog, then says where it is", first["body"]["text"] == "before" && sub["next"] == 1 && sub["more"] == false, &sub);
    api.op(&owner, &name, "say", "l2", json!({ "text": "live one" }))?;
    let rec = a.until("record", 5)?;
    s.ok("a new record arrives live", rec["body"]["text"] == "live one" && rec["seq"] == 2, &rec);
    let changed = a.until("changed", 5)?;
    s.ok("and a change signal for live queries", changed["op"] == "say", &changed);
    a.send(&json!({ "type": "subscribe", "channel": "staff", "after": 0 }))?;
    let err = a.until("error", 5)?;
    s.ok("a channel above the socket's role is refused", err["message"].as_str().is_some_and(|m| m.contains("editor")), &err);
    a.send(&json!({ "type": "ping" }))?;
    let pong = a.until("pong", 5)?;
    s.ok("a ping is answered with a pong", pong == json!({ "type": "pong" }), &pong);
    // each malformed frame is refused by its decode, naming what is wrong
    let mut refusals = vec![];
    for (frame, says) in [
        (json!({ "type": "subscribe", "after": 0 }), "missing field `channel`"),
        (json!({ "type": "subscribe", "channel": "room" }), "after or last"),
        (json!({ "type": "subscribe", "channel": "room", "after": 0, "last": 5 }), "not both"),
        (json!({ "type": "unsubscribe" }), "missing field `channel`"),
        (json!({ "type": "shout" }), "unknown variant `shout`"),
    ] {
        a.send(&frame)?;
        let err = a.until("error", 5)?;
        refusals.push((err["message"].as_str().is_some_and(|m| m.contains(says)), err));
    }
    a.send(&json!({ "type": "ping" }))?;
    let still = a.until("pong", 5)?;
    s.ok(
        "a malformed frame is an error naming what is wrong, and the socket stays open",
        refusals.iter().all(|(ok, _)| *ok) && still["type"] == "pong",
        format!("{refusals:?}"),
    );
    let sent = [&hello, &first, &sub, &rec, &changed, &err, &pong];
    s.ok(
        "every frame the socket sent decodes as the protocol's LiveOut",
        sent.iter().all(|f| serde_json::from_value::<LiveOut>((*f).clone()).is_ok()) && refusals.iter().all(|(_, f)| serde_json::from_value::<LiveOut>(f.clone()).is_ok()),
        format!("{sent:?}"),
    );
    a.close();

    // resume from a cursor
    api.op(&owner, &name, "say", "l3", json!({ "text": "while away" }))?;
    let mut b = Socket::open(api, &name, "__live", None, None)?;
    b.send(&json!({ "type": "subscribe", "channel": "room", "after": 2 }))?;
    let rec = b.until("record", 5)?;
    let sub = b.until("subscribed", 5)?;
    s.ok("a reconnect resumes after its cursor", rec["body"]["text"] == "while away" && sub["next"] == 3, &sub);
    // the object forgets what it knew of its sockets beyond their
    // attachments, as when it wakes from hibernation: it gathers them
    // again, and the socket that follows still gets the next record
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "forget-live" })))?;
    s.ok("(the test fleet forgets the fragment's live sockets, as waking does)", r.status == 200, &r);
    api.op(&owner, &name, "say", "l3b", json!({ "text": "after waking" }))?;
    let rec = b.until("record", 5)?;
    s.ok("a socket that followed before the object woke still gets records", rec["body"]["text"] == "after waking" && rec["seq"] == 4, &rec);
    // what a ping brings back before its pong, or how the socket closed
    let fenced = |sock: &mut Socket| -> (Vec<Value>, Option<String>) {
        if let Err(e) = sock.send(&json!({ "type": "ping" })) {
            return (vec![], Some(e.to_string()));
        }
        let mut seen = vec![];
        loop {
            match sock.next() {
                Ok(f) if f["type"] == "pong" => return (seen, None),
                Ok(f) => seen.push(f),
                Err(e) => return (seen, Some(e.to_string())),
            }
        }
    };
    // a deploy that changes a channel's read role reopens the fragment's
    // sockets (4001), never skipping them: the visitor's, past record 4,
    // reconnects and is refused the room from its cursor while only viewers
    // read it; the deploy that makes it public again reopens that socket
    // too, so its subscribe from the cursor resumes, the record posted
    // meanwhile first: nothing missed
    let mut raised: Value = serde_json::from_slice(CHAT_JSON)?;
    raised["channels"]["room"]["read"] = json!("viewer");
    ship(s, &c, CHAT_APP, raised.to_string().as_bytes());
    api.op(&owner, &name, "say", "l3c", json!({ "text": "for viewers now" }))?;
    let (ahead, closed) = fenced(&mut b);
    let from_cursor = json!({ "type": "subscribe", "channel": "room", "after": 4 });
    let mut b2 = Socket::open(api, &name, "__live", None, None)?;
    b2.until("hello", 5)?;
    b2.send(&from_cursor)?;
    let refused = b2.until("error", 5)?;
    ship(s, &c, CHAT_APP, CHAT_JSON);
    let (_, reopened) = fenced(&mut b2);
    api.op(&owner, &name, "say", "l3d", json!({ "text": "for everyone again" }))?;
    let mut b3 = Socket::open(api, &name, "__live", None, None)?;
    b3.until("hello", 5)?;
    b3.send(&from_cursor)?;
    let (missed, again) = (b3.until("record", 5)?, b3.until("record", 5)?);
    s.ok(
        "a deploy that makes a channel viewers' reopens a visitor's socket that follows it (4001), not skipping it: refused it from its cursor while so, and the deploy that makes it public again reopens that one too, so it resumes from there, missing nothing",
        !ahead.iter().any(|f| f["type"] == "record")
            && closed.as_deref().is_some_and(|c| c.contains("4001"))
            && refused["message"].as_str().is_some_and(|m| m.contains("viewer"))
            && reopened.as_deref().is_some_and(|c| c.contains("4001"))
            && missed["seq"] == 5
            && missed["body"]["text"] == "for viewers now"
            && again["seq"] == 6
            && again["body"]["text"] == "for everyone again",
        json!({ "ahead": ahead, "closed": closed, "refused": refused, "reopened": reopened, "missed": missed, "again": again }),
    );
    // the visitor's socket from here, for presence below
    b = b3;

    // a socket's role holds only while its decision does (live.rs): Ana, a
    // member here, and her agent Juniper, editors both, its sockets
    // following the editors' staff. Ana holds Juniper at viewer. Once who it
    // is is due to be asked again (a test lever ages the check), each closes
    // (4001): one that pings at that frame, one that only listens at the
    // next draft, and another at the next record, none sent before its
    // close; reconnected, it is a viewer's, and staff is refused it
    let ana = api.person()?;
    let (juniper, juniper_id) = super::delegation::agent_of(api, &ana)?;
    let ana_id = api.identity(&ana)?;
    for who in [&ana_id, &juniper_id] {
        let r = api.share(&name, who, "editor")?;
        anyhow::ensure!(r.status == 200, "{who} an editor here: {r}");
    }
    let mut drafted: Value = serde_json::from_slice(CHAT_JSON)?;
    drafted["channels"]["staff"]["post"] = json!("editor");
    ship(s, &c, CHAT_APP, drafted.to_string().as_bytes());
    let hold = |held: Value| api.signed(&ana, "PUT", &format!("/api/identities/{juniper_id}/held"), Some(&json!({ "held": held })));
    let age = || api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "age-live", "ms": limits::LIVE_IDENTITY_MS })));
    let following = |what: &str| -> Result<(Socket, Value)> {
        let mut sock = Socket::open(api, &name, "__live", Some(&juniper), None)?;
        let hello = sock.until("hello", 5)?;
        sock.send(&json!({ "type": "subscribe", "channel": "staff", "after": 0 }))?;
        let followed = sock.until("subscribed", 50)?;
        anyhow::ensure!(hello["role"] == "editor" && followed["channel"] == "staff", "{what}: Juniper's socket follows staff as an editor: {hello} {followed}");
        Ok((sock, hello))
    };
    // the first frame a listening socket gets: what was sent, or its close
    let first = |sock: &mut Socket| match sock.next() {
        Ok(f) => format!("sent {}", f["type"].as_str().unwrap_or("?")),
        Err(e) => e.to_string(),
    };
    let (mut pings, _) = following("its pinging socket")?;
    let (mut listens, _) = following("its socket that only listens")?;
    let (held, aged) = (hold(json!("viewer"))?, age()?);
    let (_, at_its_frame) = fenced(&mut pings);
    let draft = api.signed(&owner, "PUT", &format!("/api/f/{name}/channels/staff/draft"), Some(&json!({ "turn": "t-staff", "text": "writing" })))?;
    let at_a_draft = first(&mut listens);
    let freed = hold(Value::Null)?;
    let (mut listens_too, _) = following("its next socket that only listens")?;
    let (held_again, aged_again) = (hold(json!("viewer"))?, age()?);
    let noted = api.op(&owner, &name, "note", "l3e", json!({ "text": "for editors" }))?;
    let at_a_record = first(&mut listens_too);
    let mut viewer = Socket::open(api, &name, "__live", Some(&juniper), None)?;
    let v_hello = viewer.until("hello", 5)?;
    viewer.send(&json!({ "type": "subscribe", "channel": "staff", "after": 0 }))?;
    let refused = viewer.until("error", 5)?;
    viewer.close();
    ship(s, &c, CHAT_APP, CHAT_JSON);
    s.ok(
        "an agent its owner holds lower keeps no reach its decision no longer gives: once who it is is due, its socket that pings closes at that frame, one that only listens at the next draft, another at the next record (4001), none sent it first; reconnected, it is a viewer's, refused staff",
        [&held, &aged, &freed, &held_again, &aged_again, &draft, &noted].iter().all(|r| r.status == 200)
            && at_its_frame.as_deref().is_some_and(|c| c.contains("4001"))
            && at_a_draft.contains("4001")
            && at_a_record.contains("4001")
            && v_hello["role"] == "viewer"
            && refused["message"].as_str().is_some_and(|m| m.contains("editor")),
        json!({ "at_its_frame": at_its_frame, "at_a_draft": at_a_draft, "at_a_record": at_a_record, "again": v_hello, "refused": refused }),
    );

    // a person joining reopens their agent's sockets here: Dana's agent Dee,
    // an editor here on its own, held at viewer by Dana (which applies only
    // beside her), follows staff as an editor. Dana accepts an invite as an
    // editor: Dee's socket closes (4001), sent no staff record after it, and
    // reconnected Dee is a viewer's, its hold applying now
    let dana = api.person()?;
    let (dee, dee_id) = super::delegation::agent_of(api, &dana)?;
    let r = api.share(&name, &dee_id, "editor")?;
    anyhow::ensure!(r.status == 200, "Dee an editor here: {r}");
    let dee_held = api.signed(&dana, "PUT", &format!("/api/identities/{dee_id}/held"), Some(&json!({ "held": "viewer" })))?;
    let mut d = Socket::open(api, &name, "__live", Some(&dee), None)?;
    let d_hello = d.until("hello", 5)?;
    d.send(&json!({ "type": "subscribe", "channel": "staff", "after": 0 }))?;
    let d_follows = d.until("subscribed", 50)?;
    let invited = api.signed(&owner, "POST", &format!("/api/f/{name}/invites"), Some(&json!({ "email": Api::email_of(&dana), "role": "editor" })))?;
    let accepted = api.signed(&dana, "POST", &format!("/api/invites/{name}/accept"), Some(&json!({})))?;
    let noted = api.op(&owner, &name, "note", "l3f", json!({ "text": "for editors, Dana in" }))?;
    let at_join = first(&mut d);
    let mut d2 = Socket::open(api, &name, "__live", Some(&dee), None)?;
    let d2_hello = d2.until("hello", 5)?;
    d2.close();
    s.ok(
        "a person joining reopens their agent's sockets here (4001), so what they hold it at applies at once: its editor socket is sent no staff record after the join, and it reconnects a viewer",
        dee_held.status == 200
            && d_hello["role"] == "editor"
            && d_follows["channel"] == "staff"
            && invited.status == 200
            && accepted.status == 200
            && noted.status == 200
            && at_join.contains("4001")
            && d2_hello["role"] == "viewer",
        json!({ "held": dee_held.status, "hello": d_hello, "invited": invited.status, "accepted": accepted.status, "at_join": at_join, "again": d2_hello }),
    );

    // the share link a socket comes by is decided as it opens: Eve, signed
    // in but no member, opens one on a link-visible chat by its link while
    // the owner rotates the link (a test lever holds the upgrade after who
    // she is was asked): it opens nothing by the old link
    let (linked, _) = chat(s, api, &owner, "live-link")?;
    let vis = api.signed(&owner, "PUT", &format!("/api/f/{linked}/visibility"), Some(&json!({ "visibility": "link" })))?;
    let token = api.status(&owner, &linked)?.body["viewToken"].as_str().unwrap_or("").to_string();
    let eve = api.person()?;
    let lever = |op: &str, on: Option<bool>| {
        let mut body = json!({ "fragment": linked, "op": op });
        if let Some(on) = on {
            body["on"] = json!(on);
        }
        api.unsigned("POST", "/api/test/fragment", Some(&body))
    };
    let by_link = format!("__live?view={token}");
    let before = Socket::open(api, &linked, &by_link, Some(&eve), None).and_then(|mut sock| sock.until("hello", 5)).map(|h| h["role"].clone()).unwrap_or(Value::Null);
    lever("hold-live", Some(true))?;
    let (raced, rotated) = std::thread::scope(|scope| -> Result<(String, u16)> {
        let opening = scope.spawn(|| match Socket::open(api, &linked, &by_link, Some(&eve), None) {
            Ok(mut sock) => sock.until("hello", 5).map(|h| format!("opened, {}", h["role"])).unwrap_or_else(|e| format!("{e:#}")),
            Err(e) => format!("refused: {e:#}"),
        });
        // until the upgrade waits there, then the link rotated, then on
        let mut held = false;
        for _ in 0..200 {
            if lever("live-held", None)?.body["held"] == true {
                held = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(50));
        }
        anyhow::ensure!(held, "the upgrade waited at the lever");
        let rotated = api.signed(&owner, "POST", &format!("/api/f/{linked}/rotate"), Some(&json!({ "scopes": ["view"] })))?;
        lever("hold-live", Some(false))?;
        Ok((opening.join().unwrap_or_else(|_| "panicked".to_string()), rotated.status))
    })?;
    s.ok(
        "a socket opened by the share link while the link is rotated opens nothing by it: the link it came by is decided as it opens",
        vis.status == 200 && before == "viewer" && rotated == 200 && raced.starts_with("refused"),
        json!({ "before": before, "rotated": rotated, "raced": raced }),
    );

    // presence: whole in hello, then one socket's change at a time
    let mut c = Socket::open(api, &name, "__live", Some(&owner), None)?;
    let c_hello = c.next()?;
    s.ok("a signed member's socket has their role, and its hello says no one shares presence yet", c_hello["role"] == "owner" && c_hello["presence"] == json!([]), &c_hello);
    c.send(&json!({ "type": "presence", "data": { "name": "owner" } }))?;
    let seen = b.until("presence", 10)?;
    let owner_here = json!({ "id": c_hello["id"], "principal": c_hello["principal"], "data": { "name": "owner" } });
    s.ok(
        "a presence change reaches the others as that one socket's change",
        seen == json!({ "type": "presence", "id": c_hello["id"], "principal": c_hello["principal"], "data": { "name": "owner" } }),
        &seen,
    );
    let mut d = Socket::open(api, &name, "__live", None, None)?;
    let d_hello = d.next()?;
    s.ok("a socket that connects later hears who is here in its hello", d_hello["presence"] == json!([owner_here]), &d_hello);
    // presence data is bounded in bytes of JSON: a string of n characters
    // is n + 2
    let edge = limits::PRESENCE_MAX_BYTES - 2;
    c.send(&json!({ "type": "presence", "data": "x".repeat(edge) }))?;
    let at_limit = d.until("presence", 5).map(|p| p["data"].as_str().map(str::len));
    s.ok("presence data of exactly its limit reaches the others", matches!(at_limit, Ok(Some(n)) if n == edge), format!("{at_limit:?}"));
    c.send(&json!({ "type": "presence", "data": "x".repeat(edge + 1) }))?;
    let err = c.until("error", 5);
    s.ok(
        "and a byte over it is refused",
        err.as_ref().is_ok_and(|e| e["message"].as_str().is_some_and(|m| m.contains(&limits::PRESENCE_MAX_BYTES.to_string()))),
        format!("{err:?}"),
    );
    // a flood of changes: a burst goes through at once, then ten a second;
    // the rest are dropped, each with an error, and the others hear only
    // the ones that went through
    let flood = 3 * limits::PRESENCE_BURST;
    for i in 0..flood {
        c.send(&json!({ "type": "presence", "data": { "n": i } }))?;
    }
    let (mut through, mut dropped) = (0, 0);
    for _ in 0..flood {
        let f = c.next()?;
        match f["type"].as_str() {
            Some("presence") => through += 1,
            Some("error") if f["message"].as_str().is_some_and(|m| m.contains("10 a second")) => dropped += 1,
            _ => anyhow::bail!("a flood of presence answered {f}"),
        }
    }
    // once the pace allows again, one last change marks the end of the flood
    std::thread::sleep(Duration::from_millis(1100));
    c.send(&json!({ "type": "presence", "data": { "name": "owner", "after": "the flood" } }))?;
    let mut heard = 0;
    for _ in 0..flood + 1 {
        let f = d.until("presence", 5)?;
        if f["data"]["after"] == "the flood" {
            break;
        }
        heard += 1;
    }
    s.ok(
        "presence faster than ten a second is dropped past a burst, and the others hear only what went through",
        through > 0 && dropped > 0 && through + dropped == flood && heard == through,
        format!("{through} went through, {dropped} dropped, the others heard {heard}"),
    );
    c.close();
    // past the flood's changes that went through (b heard them too)
    let mut gone = Value::Null;
    for _ in 0..flood + 2 {
        gone = b.until("presence", 5)?;
        if gone["data"].is_null() {
            break;
        }
    }
    s.ok("presence leaves when the socket closes", gone == json!({ "type": "presence", "id": c_hello["id"], "principal": c_hello["principal"], "data": null }), &gone);
    s.ok(
        "presence frames decode as LiveOut too",
        [&seen, &gone, &d_hello].iter().all(|f| serde_json::from_value::<LiveOut>((*f).clone()).is_ok()),
        format!("{seen} {gone} {d_hello}"),
    );
    d.close();

    // a page hears its own change, as the others do; and a visitor's
    // socket without a cookie gets one, as a call does, so its sockets
    // are one principal
    let (mut n, set) = Socket::open_answered(api, &name, "__live", None, None)?;
    let n_hello = n.until("hello", 5)?;
    n.send(&json!({ "type": "presence", "data": { "name": "new" } }))?;
    let own = n.until("presence", 5)?;
    s.ok("a page hears its own change", own == json!({ "type": "presence", "id": n_hello["id"], "principal": n_hello["principal"], "data": { "name": "new" } }), &own);
    n.close();
    s.ok("a visitor's socket without a cookie gets one, as a call does", set.iter().any(|c| api::plain_set_cookie(c).starts_with("fragment_anon=") && c.contains("HttpOnly")), format!("{set:?}"));
    let timing = Socket::accepted_timing(api, &name, "__live", None)?;
    let parts = crate::api::timing_parts(&timing);
    s.ok("a socket's accept says what it waited on (Server-Timing): who it is, and the accept", ["identity", "accept"].iter().all(|p| parts.iter().any(|w| w == p)), &timing);
    // b heard the new page's presence arrive and leave: past those two
    for _ in 0..2 {
        b.until("presence", 5)?;
    }
    // the pong says the unsubscribe was read; then a mutation's first
    // frame is its change signal, which a record still followed would precede
    b.send(&json!({ "type": "unsubscribe", "channel": "room" }))?;
    b.send(&json!({ "type": "ping" }))?;
    let pong = b.expect("pong");
    api.op(&owner, &name, "say", "l4", json!({ "text": "after unsubscribe" }))?;
    let next = b.expect("changed");
    s.ok("unsubscribing stops the records: the next frame is the change signal", pong.is_ok() && next.is_ok(), format!("{pong:?} {next:?}"));

    // a visitor's socket closes when the fragment stops being public
    api.signed(&owner, "PUT", &format!("/api/f/{name}/visibility"), Some(&json!({ "visibility": "link" })))?;
    let closed = loop {
        match b.next() {
            Ok(_) => continue,
            Err(e) => break e.to_string(),
        }
    };
    s.ok("a visitor's socket closes when the fragment stops being public (4003)", closed.contains("4003"), &closed);
    let r = Socket::open(api, &name, "__live", None, None);
    s.ok("and a new anonymous socket is refused", r.is_err(), "");

    // a backlog past a page, by count and then by bytes: page after page
    // until the last, then live; a record appended while the client pages
    // comes in its turn, never ahead of the pages it has not read
    let (paged, _) = chat(s, api, &owner, "pages")?;
    let total = fill_past_a_page(api, &owner, &paged, true)?;
    let mut p = Socket::open(api, &paged, "__live", None, None)?;
    p.until("hello", 5)?;
    p.send(&json!({ "type": "subscribe", "channel": "room", "after": 0 }))?;
    let (mut seqs, mut pages, mut appended) = (vec![], 0, false);
    for _ in 0..total as usize + 100 {
        let f = p.next()?;
        match f["type"].as_str() {
            Some("record") => seqs.push(f["seq"].as_i64().unwrap_or(0)),
            Some("subscribed") => {
                pages += 1;
                if f["more"] != true {
                    break;
                }
                if !appended {
                    api.op(&owner, &paged, "say", "between", json!({ "text": "between pages" }))?;
                    appended = true;
                }
                p.send(&json!({ "type": "subscribe", "channel": "room", "after": f["next"] }))?;
            }
            _ => {}
        }
    }
    api.op(&owner, &paged, "say", "after", json!({ "text": "live after the pages" }))?;
    let rec = p.until("record", 10)?;
    seqs.push(rec["seq"].as_i64().unwrap_or(0));
    let want: Vec<i64> = (1..=total + 2).collect();
    let gap = seqs.iter().zip(&want).position(|(a, b)| a != b);
    s.ok(
        "a backlog past a page comes a page at a time, then live, with no gap and nothing twice",
        seqs == want && pages >= 3 && rec["body"]["text"] == "live after the pages",
        format!("{pages} pages, {} records, first difference at {gap:?}", seqs.len()),
    );
    let mut q = Socket::open(api, &paged, "__live", None, None)?;
    q.until("hello", 5)?;
    q.send(&json!({ "type": "subscribe", "channel": "room", "last": 5 }))?;
    let mut tail = vec![];
    let sub = loop {
        let f = q.until("record", 10).and_then(|f| if f["type"] == "record" { Ok(f) } else { anyhow::bail!("{f}") });
        match f {
            Ok(f) => tail.push(f["seq"].as_i64().unwrap_or(0)),
            Err(_) => break Value::Null,
        }
        if tail.len() == 5 {
            break q.until("subscribed", 5)?;
        }
    };
    s.ok(
        "last: N starts that many records before the end, then live",
        tail == (total - 2..=total + 2).collect::<Vec<_>>() && sub["more"] == false && sub["next"] == total + 2,
        format!("{tail:?} {sub}"),
    );
    http_pages(s, api, &owner, &paged, total + 2)?;
    live_queries(s, api, &owner)
}

/// The same backlog over HTTP (`GET …/channels/{c}`): a page ends at
/// `CHANNEL_PAGE` records or about `CHANNEL_HTTP_PAGE_MAX_BYTES` of
/// bodies, and its `more` says whether records remain, so a page cut
/// short by its bytes is not the last. Read forward and back, every
/// record once.
fn http_pages(s: &mut Suite, api: &Api, owner: &Keys, name: &str, total: i64) -> Result<()> {
    let page = |q: &str| api.signed(owner, "GET", &format!("/api/f/{name}/channels/room?{q}&limit={}", limits::CHANNEL_PAGE), None);
    let first = page("after=0")?;
    let n = first.body["records"].as_array().map_or(0, Vec::len);
    s.ok("an HTTP page ends at CHANNEL_PAGE records, with more to read", first.status == 200 && n == limits::CHANNEL_PAGE && first.body["more"] == true, format!("{} {n} more {}", first.status, first.body["more"]));
    for back in [false, true] {
        let mut cursor = if back { total + 1 } else { 0 };
        let (mut seqs, mut sizes, mut more, mut cut) = (vec![], vec![], true, false);
        // bounded: every page holds at least one record
        for _ in 0..total {
            if !more {
                break;
            }
            let r = page(&if back { format!("before={cursor}") } else { format!("after={cursor}") })?;
            anyhow::ensure!(r.status == 200, "page: {r}");
            let records = r.body["records"].as_array().cloned().unwrap_or_default();
            let bytes: usize = records.iter().map(|r| r["body"].to_string().len()).sum();
            more = r.body["more"] == true;
            cut |= more && records.len() < limits::CHANNEL_PAGE;
            sizes.push(bytes);
            let got: Vec<i64> = records.iter().filter_map(|r| r["seq"].as_i64()).collect();
            cursor = r.body["next"].as_i64().unwrap_or(cursor);
            if back {
                seqs.splice(0..0, got);
            } else {
                seqs.extend(got);
            }
        }
        let want: Vec<i64> = (1..=total).collect();
        let gap = seqs.iter().zip(&want).position(|(a, b)| a != b);
        s.ok(
            &format!("read {}, HTTP pages cut by their bytes say more, and together hold every record once", if back { "back" } else { "forward" }),
            seqs == want && !more && cut && sizes.iter().all(|b| *b <= limits::CHANNEL_HTTP_PAGE_MAX_BYTES),
            format!("{} pages of {sizes:?} bytes, {} records, first difference at {gap:?}", sizes.len(), seqs.len()),
        );
    }
    Ok(())
}

/// Queries over the live socket: run as the socket's principal and role,
/// refused as `__op` would refuse them, and bounded by their principal's
/// budget between changes, never by the public call budget.
fn live_queries(s: &mut Suite, api: &Api, owner: &Keys) -> Result<()> {
    let (name, _) = chat(s, api, owner, "queries")?;
    let mut v = Socket::open(api, &name, "__live", None, None)?;
    let v_hello = v.until("hello", 5)?;
    let ask = |sock: &mut Socket, id: &str, op: &str, input: Value| -> Result<Value> {
        sock.send(&json!({ "type": "query", "id": id, "op": op, "input": input }))?;
        sock.until("result", 10)
    };
    let who = ask(&mut v, "who", "whoami", json!({}))?;
    s.ok(
        "a query over a visitor's socket answers as the socket's principal and role",
        who == json!({ "type": "result", "id": "who", "result": { "principal": v_hello["principal"], "role": "public" } }),
        &who,
    );
    let mut o = Socket::open(api, &name, "__live", Some(owner), None)?;
    let o_hello = o.until("hello", 5)?;
    let who_owner = ask(&mut o, "who", "whoami", json!({}))?;
    s.ok(
        "and over a member's socket, as the member and their role",
        who_owner["result"] == json!({ "principal": o_hello["principal"], "role": "owner" }) && o_hello["principal"] == api.identity(owner)?.as_str(),
        &who_owner,
    );
    let above = ask(&mut v, "staff", "backstage", json!({}))?;
    s.ok(
        "a query above the socket's role is refused as __op refuses it",
        above["id"] == "staff" && above["error"] == "forbidden" && above["status"] == 403 && above.get("result").is_none(),
        &above,
    );
    let act = ask(&mut v, "act", "say", json!({ "text": "over the socket" }))?;
    let count = ask(&mut v, "count", "count", json!({}))?;
    s.ok(
        "only a query runs over the socket: a mutation is refused there, and not run",
        act["error"] == "invalid_request" && act["status"] == 400 && count["result"] == json!({ "n": 0 }),
        format!("{act} {count}"),
    );
    let bad = ask(&mut v, "not an id!", "count", json!({}))?;
    let schema = ask(&mut v, "unknown", "no_such_query", json!({}))?;
    s.ok(
        "a bad id or an unknown query is refused, with the id it came with",
        bad["error"] == "invalid_request" && bad["id"] == "not an id!" && schema["error"] == "unknown_operation" && schema["status"] == 404,
        format!("{bad} {schema}"),
    );
    // the principal's budget: LIVE_QUERIES_MAX between two changes
    let r = api.op(owner, &name, "say", "refill-1", json!({ "text": "a change" }))?;
    let mut answered = vec![];
    for i in 0..=limits::LIVE_QUERIES_MAX {
        answered.push(ask(&mut v, &format!("n{i}"), "count", json!({}))?);
    }
    let ran = answered.iter().filter(|a| a["result"] == json!({ "n": 1 })).count();
    let last = answered.last().cloned().unwrap_or_default();
    s.ok(
        "a socket runs 16 queries between two changes; the 17th is refused (429)",
        r.status == 200 && ran == limits::LIVE_QUERIES_MAX as usize && last["error"] == "rate_limited" && last["status"] == 429,
        format!("{ran} ran; the last answered {last}"),
    );
    api.op(owner, &name, "say", "refill-2", json!({ "text": "another change" }))?;
    let after = ask(&mut v, "after", "count", json!({}))?;
    s.ok("and the next change refills it", after["result"] == json!({ "n": 2 }), &after);
    s.ok(
        "result frames decode as LiveOut",
        [&who, &who_owner, &above, &act, &bad, &last, &after].iter().all(|f| serde_json::from_value::<LiveOut>((*f).clone()).is_ok()),
        "",
    );

    // A principal's sockets share its budget: a socket opened again gets
    // no fresh one. (A cookie names the visitor, as a browser's does.)
    let visitor = format!("fragment_anon={}", "ab".repeat(32));
    api.op(owner, &name, "say", "refill-3", json!({ "text": "a third change" }))?;
    let mut w1 = Socket::open(api, &name, "__live", None, Some(&visitor))?;
    w1.until("hello", 5)?;
    let mut spent = 0;
    for i in 0..limits::LIVE_QUERIES_MAX {
        spent += usize::from(ask(&mut w1, &format!("w{i}"), "count", json!({}))?["result"] == json!({ "n": 3 }));
    }
    let mut w2 = Socket::open(api, &name, "__live", None, Some(&visitor))?;
    w2.until("hello", 5)?;
    let more = ask(&mut w2, "w-more", "count", json!({}))?;
    s.ok(
        "a visitor's sockets share one budget: a second socket runs nothing once the first spent it (429)",
        spent == limits::LIVE_QUERIES_MAX as usize && more["error"] == "rate_limited" && more["status"] == 429,
        format!("{spent} ran on the first; the second answered {more}"),
    );
    w1.close();
    w2.close();

    // a principal holds at most LIVE_SOCKETS_PER_PRINCIPAL sockets
    let tabs = format!("fragment_anon={}", "cd".repeat(32));
    let mut held = vec![];
    for _ in 0..limits::LIVE_SOCKETS_PER_PRINCIPAL {
        let mut t = Socket::open(api, &name, "__live", None, Some(&tabs))?;
        t.until("hello", 5)?;
        held.push(t);
    }
    let over = Socket::open(api, &name, "__live", None, Some(&tabs)).err().map(|e| e.to_string()).unwrap_or_default();
    s.ok(
        &format!("a principal holds at most {} sockets on a fragment; one more is refused (429)", limits::LIVE_SOCKETS_PER_PRINCIPAL),
        over.contains("429"),
        &over,
    );
    held.into_iter().for_each(Socket::close);

    // opening a socket at the public role is a public call: what a
    // visitor opens comes out of the calls it may make that minute
    let minute = || std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() / 60).unwrap_or(0);
    let opens = 3;
    let mut calls = (0, false);
    for attempt in 0..2 {
        let payer = format!("fragment_anon={}", format!("e{attempt}").repeat(32));
        let at = minute();
        for _ in 0..opens {
            Socket::open(api, &name, "__live", None, Some(&payer))?.close();
        }
        let mut went = 0;
        for i in 0..=limits::PUBLIC_CALLS_PER_MIN {
            if api.browser_op(&name, "count", &format!("pay-{attempt}-{i}"), json!({}), Some(&payer))?.status != 200 {
                break;
            }
            went += 1;
        }
        calls = (went, minute() == at);
        if calls.1 {
            break;
        }
    }
    s.ok(
        &format!("a visitor's {opens} socket opens are public calls: {} calls go through that minute, not {}", limits::PUBLIC_CALLS_PER_MIN - opens, limits::PUBLIC_CALLS_PER_MIN),
        calls == (limits::PUBLIC_CALLS_PER_MIN - opens, true),
        format!("{} went through (within one minute: {})", calls.0, calls.1),
    );

    // Who a signed-in socket is gets asked again once LIVE_IDENTITY_MS
    // passed (a test lever ages the check): the owner's key is still
    // theirs, and a key revoked meanwhile closes its socket (4001)
    let signer = api.person()?;
    let spare = Keys::generate();
    let add = "/api/identities/me/keys";
    let r = api.signed(&signer, "POST", add, Some(&json!({ "proof": api.proof(&spare, "POST", add, &signer) })))?;
    let mut k = Socket::open(api, &name, "__live", Some(&spare), None)?;
    let k_hello = k.until("hello", 5)?;
    s.ok("(a person's second key opens a socket as them)", r.status == 200 && k_hello["principal"] == api.identity(&signer)?.as_str(), &k_hello);
    let r = api.signed(&signer, "DELETE", &format!("/api/identities/me/keys/{}", fragment_core::npub::encode(spare.pubkey_hex())), None)?;
    let aged = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "age-live", "ms": limits::LIVE_IDENTITY_MS })))?;
    s.ok("(the test fleet ages the sockets' identity checks)", r.status == 200 && aged.status == 200 && aged.body["aged"].as_u64().is_some_and(|n| n >= 2), &aged);
    o.send(&json!({ "type": "ping" }))?;
    let still = o.until("pong", 5)?;
    s.ok("a signed-in socket asked about again goes on while its key is still its person's", still["type"] == "pong", &still);
    k.send(&json!({ "type": "ping" }))?;
    let closed = loop {
        match k.next() {
            Ok(_) => continue,
            Err(e) => break e.to_string(),
        }
    };
    s.ok("a socket whose key was revoked is closed at its next frame once asked again (4001)", closed.contains("4001"), &closed);

    // The object wakes (a test lever forgets what its activation held). A
    // key is public and kept in its socket's attachment, so a key's socket
    // is asked about again with it: the owner's goes on, and a key revoked
    // while the object slept still closes its own. A cookie's token is
    // never stored: a page's socket signed in by cookie is closed to
    // reconnect, never trusted as it was (4001).
    let closed_by = |sock: &mut Socket| loop {
        if let Err(e) = sock.next() {
            break e.to_string();
        }
    };
    let spare = Keys::generate();
    let r = api.signed(&signer, "POST", add, Some(&json!({ "proof": api.proof(&spare, "POST", add, &signer) })))?;
    let mut k = Socket::open(api, &name, "__live", Some(&spare), None)?;
    let k_hello = k.until("hello", 5)?;
    let site = format!("fragment_site={}", super::signin::site_cookie(api, &api.sign_in(&Api::email_of(owner))?, &name)?);
    let mut c = Socket::on_host(api, &name, "__live", None, Some(&site), Some(&api.site_origin(&name)))?;
    let c_hello = c.until("hello", 5)?;
    s.ok(
        "(another key of a person's, and the owner's page by its site cookie, open sockets as them)",
        r.status == 200 && k_hello["principal"] == api.identity(&signer)?.as_str() && c_hello["principal"] == o_hello["principal"],
        format!("{k_hello} {c_hello}"),
    );
    let forgot = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "forget-live" })))?;
    let revoked = api.signed(&signer, "DELETE", &format!("/api/identities/me/keys/{}", fragment_core::npub::encode(spare.pubkey_hex())), None)?;
    let aged = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "age-live", "ms": limits::LIVE_IDENTITY_MS })))?;
    s.ok(
        "(the test fleet forgets the sockets, as waking does; that key is revoked; the checks are aged)",
        forgot.status == 200 && revoked.status == 200 && aged.status == 200,
        format!("{forgot} {revoked} {aged}"),
    );
    o.send(&json!({ "type": "ping" }))?;
    let still = o.until("pong", 5).map_err(|e| e.to_string());
    s.ok("a key's socket asked again after the object woke goes on: its key is in its attachment", still.as_ref().is_ok_and(|p| p["type"] == "pong"), format!("{still:?}"));
    k.send(&json!({ "type": "ping" }))?;
    let closed = closed_by(&mut k);
    s.ok("a key revoked while the object slept closes its socket at its next frame once asked again (4001)", closed.contains("4001"), &closed);
    c.send(&json!({ "type": "ping" }))?;
    let closed = closed_by(&mut c);
    s.ok("a socket signed in by cookie, its object woken since, is closed to reconnect, never trusted as it was (4001)", closed.contains("4001"), &closed);

    // a socket's role is fixed while it is open: a member whose role
    // changes has theirs reopened (4001, which the library reconnects
    // after), and the new one runs queries at the new role
    let member = api.person()?;
    api.share(&name, member.pubkey_hex(), "editor")?;
    let mut m = Socket::open(api, &name, "__live", Some(&member), None)?;
    m.until("hello", 5)?;
    let as_editor = ask(&mut m, "staff", "backstage", json!({}))?;
    api.signed(owner, "PUT", &format!("/api/f/{name}/members/{}", member.pubkey_hex()), Some(&json!({ "role": "viewer" })))?;
    let mut closed = String::new();
    for _ in 0..20 {
        match m.next() {
            Ok(_) => continue,
            Err(e) => {
                closed = e.to_string();
                break;
            }
        }
    }
    s.ok(
        "an editor's queries run as an editor; their role changing closes their socket with 4001",
        as_editor["result"] == json!({ "role": "editor" }) && closed.contains("4001"),
        format!("{as_editor}; closed: {closed}"),
    );
    let mut m = Socket::open(api, &name, "__live", Some(&member), None)?;
    let again = m.until("hello", 5)?;
    let as_viewer = ask(&mut m, "staff", "backstage", json!({}))?;
    s.ok("their new socket has the new role, and its queries run at it", again["role"] == "viewer" && as_viewer["error"] == "forbidden", format!("{again} {as_viewer}"));
    Ok(())
}

/// Fills `room` past a page by count (more records than `CHANNEL_PAGE`)
/// and, when `bytes`, then past a page by size; answers how many records.
fn fill_past_a_page(api: &Api, keys: &Keys, name: &str, bytes: bool) -> Result<i64> {
    let mut total = 0;
    for i in 0..limits::CHANNEL_PAGE / limits::EFFECTS_MAX + 1 {
        let r = api.op(keys, name, "bulk", &format!("small-{i}"), json!({ "n": limits::EFFECTS_MAX, "size": 16 }))?;
        anyhow::ensure!(r.status == 200, "bulk: {r}");
        total += limits::EFFECTS_MAX as i64;
    }
    // records of 60 KiB, past the byte budget of one page (an HTTP page's,
    // the larger)
    let size = 60 * 1024;
    for i in 0..if bytes { limits::CHANNEL_HTTP_PAGE_MAX_BYTES / size + 3 } else { 0 } {
        let r = api.op(keys, name, "bulk", &format!("big-{i}"), json!({ "n": 1, "size": size }))?;
        anyhow::ensure!(r.status == 200, "bulk: {r}");
        total += 1;
    }
    Ok(total)
}

pub fn routes(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("routes", &[]) {
        return Ok(());
    }
    let owner = api.person()?;
    let (name, c) = chat(s, api, &owner, "routes")?;
    s.commit(&c, &[("site/index.html", Some(b"<p>the site</p>"))]);
    s.deploy(&c);
    let r = api.page(&name, "", None)?;
    s.ok("a site file wins over the app's routes", r.status == 200 && r.text.contains("the site"), &r);
    let r = api.page(&name, "hello", None)?;
    s.ok("any other path goes to the App's fetch, which imports applib/ modules (HELLO! is theirs)", r.status == 200 && r.text.contains("HELLO!"), &r);
    s.ok("and sees who is asking", r.text.contains("anonymous as public at /hello"), &r);
    let r = api.call(Call { method: "GET", url: api.site_url(&name, "hello"), keys: Some(&owner), ..Call::default() })?;
    s.ok("a signed member is named to the app", r.text.contains(&api.identity(&owner)?) && r.text.contains("as owner"), &r);
    let r = api.call(Call { method: "POST", url: api.site_url(&name, "echo"), body: Some(b"ping".to_vec()), content_type: Some("text/plain"), ..Call::default() })?;
    s.ok("the app's routes take other methods", r.status == 200 && r.text == "echo: ping", &r);
    let view = api.status(&owner, &name)?.body["viewToken"].as_str().unwrap_or("").to_string();
    let r = api.page(&name, &format!("query?a=1&view={view}&b=2"), None)?;
    s.ok("the app's fetch is handed its query without the share link's token", r.status == 200 && r.text == "query: ?a=1&b=2" && !view.is_empty(), &r);
    let r = api.page(&name, &format!("query?view={view}"), None)?;
    s.ok("and no query at all when the token was all of it", r.status == 200 && r.text == "query: ", &r);
    let r = api.page(&name, "missing", None)?;
    s.ok("the app answers its own 404s", r.status == 404 && r.text.contains("no such route"), &r);
    let r = api.page(&name, "__nothing", None)?;
    s.ok("__ paths never reach the app", r.status == 404 && !r.text.contains("no such route"), &r);
    Ok(())
}

fn apps_cli(s: &mut Suite, api: &Api, home: &std::path::Path, keys: &Keys) -> Result<()> {
    let name = s.named(api, keys, "cli-appearance")?;
    s.cli_json(api, home, &["create", &name, "--template", "blank", "--visibility", "public", "--json"])?;
    let before = api.signed(keys, "GET", &format!("/api/f/{name}/manifest"), None)?;
    s.ok("CLI template creation gives the app its own display name instead of Blank", before.body["meta"]["title"].as_str().is_some_and(|t| !t.is_empty() && t != "Blank"), &before.body);
    // work waiting on main, undeployed; then a rename (FIN-541)
    let waiting = api.signed(keys, "POST", &format!("/api/f/{name}/files"), Some(&json!({ "message": "not yet", "files": [{ "path": "site/waiting.txt", "text": "not deployed\n" }] })))?;
    let pins = api.status(keys, &name)?.body["pins"].clone();
    let renamed = s.cli_json(api, home, &["rename", &name, "Meals this week", "--json"])?;
    let status = api.status(keys, &name)?;
    let served = api.page(&name, "waiting.txt", None)?;
    s.ok(
        "CLI rename of an app with undeployed work on main deploys none of it (FIN-541): its pins stay, its page serves nothing of main's, and its name changes",
        waiting.status == 200 && status.body["pins"] == pins && served.status == 404 && status.body["title"] == "Meals this week",
        json!({ "pins": [pins, status.body["pins"]], "served": served.status, "title": status.body["title"] }),
    );
    // its fragment.json as main holds it (`GET manifest` says its face's title)
    let file = || api.signed(keys, "GET", &format!("/api/f/{name}/file?path=fragment.json"), None).map(|r| r.text);
    let after = file()?;
    let again = s.cli_json(api, home, &["rename", &name, "Meals this week", "--json"])?;
    s.ok(
        "CLI rename commits nothing (its fragment.json as it was), and is safe to repeat",
        !after.is_empty() && file()? == after && renamed["title"] == again["title"] && api.status(keys, &name)?.body["pins"] == pins,
        json!({ "manifest": after, "renamed": renamed, "again": again }),
    );
    let mut titles = vec![];
    for title in ["Meal archive", "Meals this week", "Meals this week"] {
        s.cli_json(api, home, &["rename", &name, title, "--json"])?;
        let status = api.status(keys, &name)?;
        let listed = super::faces::row(api, keys, &name);
        titles.push(json!({ "wanted": title, "status": status.body["title"], "list": listed["title"] }));
    }
    s.ok("CLI rename A to B to A and an immediate repeat each change the name its status and list show", titles.iter().all(|r| r["wanted"] == r["status"] && r["wanted"] == r["list"]), json!(titles));
    if s.shoots_cards() {
        let receipt = s.cli_json(api, home, &["preview", &name, "--json"])?;
        s.ok("CLI preview asks for a screenshot and returns its completion receipt", receipt["since"].is_i64() && receipt["live"].is_string(), &receipt);
    } else {
        s.skip_card("CLI preview asks for a screenshot and returns its completion receipt");
    }
    let label = name.split_once("--").expect("the name has a suffix").0;
    let claimed = s.cli_json(api, home, &["address", &name, label, "--json"])?;
    let read = s.cli_json(api, home, &["address", &name, "--json"])?;
    let replay = s.cli_json(api, home, &["address", &name, label, "--json"])?;
    s.ok("CLI address claims and reads the same permanent binding, including on retry", claimed == read && read == replay && claimed["address"]["label"] == label, &read);
    let second = s.named(api, keys, "cli-title")?;
    s.cli_json(api, home, &["create", &second, "--template", "blank", "--title", "My chosen name", "--json"])?;
    let mf = api.signed(keys, "GET", &format!("/api/f/{second}/manifest"), None)?;
    s.ok("CLI creation honours an explicit display name", mf.body["meta"]["title"] == "My chosen name", &mf.body);
    let init_name = s.named(api, keys, "cli-init-title")?;
    let work = s.dir("cli-init-title");
    let out = s.bare_cli().args(["init", &init_name, "--template", "blank", "--title", "Weekend plans", "--json"])
        .current_dir(&work).env("HOME", home).env("FRAGMENT_HOST", &api.base).env_remove("FRAGMENT_OUTPUT").output()?;
    let local: Value = serde_json::from_slice(&std::fs::read(work.join(&init_name).join("fragment.json"))?)?;
    let live = api.signed(keys, "GET", &format!("/api/f/{init_name}/manifest"), None)?;
    s.ok("CLI init puts its chosen name in both the working copy and the first live deploy", out.status.success() && local["meta"]["title"] == "Weekend plans" && live.body["meta"]["title"] == "Weekend plans", String::from_utf8_lossy(&out.stderr));
    let scaffold = s.dir("cli-new-title");
    let out = s.bare_cli().args(["new", ".", "--template", "blank"]).current_dir(&scaffold).output()?;
    let local: Value = serde_json::from_slice(&std::fs::read(scaffold.join("fragment.json"))?)?;
    s.ok("CLI new in the current directory uses that folder's name instead of Blank", out.status.success() && local["meta"]["title"] != "Blank", &local);
    Ok(())
}

/// `fragment archive`, `unarchive` and `rm` (Paul, 2026-11-17): archiving
/// is the caller's own list's, and unarchiving brings it back; `rm` is its
/// owner's alone, a script's as before (no terminal, no question), and at
/// a terminal only once its name is typed back.
fn archive_rm_cli(s: &mut Suite, api: &Api, home: &std::path::Path, keys: &Keys) -> Result<()> {
    let row = |name: &str| -> Result<Value> {
        let r = api.signed(keys, "GET", "/api/fragments", None)?;
        Ok(r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == name).cloned()).unwrap_or(Value::Null))
    };
    let name = s.named(api, keys, "cli-shelved")?;
    s.cli_json(api, home, &["create", &name, "--template", "blank", "--json"])?;
    let archived = s.cli_json(api, home, &["archive", &name, "--json"])?;
    let listed = row(&name)?;
    let unarchived = s.cli_json(api, home, &["unarchive", &name, "--json"])?;
    let back = row(&name)?;
    s.ok(
        "fragment archive archives it in the caller's own list, and fragment unarchive brings it back",
        archived == json!({ "name": name, "archived": true }) && listed["archived"] == true && unarchived == json!({ "name": name, "archived": false }) && back["archived"] != true && back["name"] == name.as_str(),
        json!({ "archived": archived, "listed": listed, "unarchived": unarchived, "back": back }),
    );

    // someone else's CLI: refused, and nothing deleted
    let other = s.dir("cli-home-other");
    s.login(api, &other);
    let out = s.cli(api, &other, &["rm", &name, "--yes", "--json"]);
    let refused: Value = serde_json::from_slice(&out.stdout).unwrap_or_default();
    let kept = api.status(keys, &name)?;
    s.ok(
        "fragment rm by anyone but its owner is refused, and deletes nothing",
        out.status.code() == Some(1) && ["forbidden", "not_found"].contains(&refused["error"]["code"].as_str().unwrap_or_default()) && kept.status == 200,
        json!({ "refused": refused, "status": kept.status }),
    );

    // a script (no terminal) is not asked, as before
    let gone = s.cli_json(api, home, &["rm", &name, "--json"])?;
    let after = api.status(keys, &name)?;
    s.ok(
        "fragment rm from a script (no terminal) deletes its owner's fragment unasked, as before: 404 after, out of their list",
        gone == json!({ "deleted": true, "name": name }) && after.status == 404 && row(&name)?.is_null(),
        json!({ "rm": gone, "status": after.status }),
    );

    // at a terminal (util-linux `script` gives the CLI one): only its name
    // typed back deletes it
    if !cfg!(target_os = "linux") {
        return Ok(());
    }
    let asked = s.named(api, keys, "cli-asked")?;
    s.cli_json(api, home, &["create", &asked, "--template", "blank", "--json"])?;
    let at_terminal = |typed: &str| -> Result<(Option<i32>, String)> {
        let mut child = std::process::Command::new("script")
            .args(["-qec", &format!("'{}' rm {asked}", s.cli.display()), "/dev/null"])
            .env("HOME", home)
            .env("FRAGMENT_HOST", &api.base)
            .env_remove("FRAGMENT_OUTPUT")
            .env_remove("XDG_CONFIG_HOME")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()?;
        child.stdin.take().expect("its stdin is piped").write_all(typed.as_bytes())?;
        let out = child.wait_with_output()?;
        Ok((out.status.code(), String::from_utf8_lossy(&out.stdout).into_owned()))
    };
    let (wrong_exit, wrong) = at_terminal("Cli asked\n")?;
    let still = api.status(keys, &asked)?;
    let (right_exit, right) = at_terminal(&format!("{asked}\n"))?;
    let after = api.status(keys, &asked)?;
    s.ok(
        "fragment rm at a terminal asks for its name typed back: anything else deletes nothing (exit 2); its name deletes it, saying its files go",
        wrong_exit == Some(2)
            && wrong.contains(&format!("Type {asked} to delete it"))
            && wrong.contains("nothing deleted")
            && still.status == 200
            && right_exit == Some(0)
            && right.contains(&format!("deleted {asked} for everyone in it"))
            && right.contains("data and files go")
            && after.status == 404,
        json!({ "wrong": [wrong_exit, wrong, still.status], "right": [right_exit, right, after.status] }),
    );
    Ok(())
}

pub fn cli(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("cli", &[]) {
        return Ok(());
    }
    let home = s.dir("cli-home");
    // the agent docs on the platform's origin are the CLI's own, for an agent
    // without it, filled in with this node's own platform and fragments; the
    // CLI prints the same, filled in with the host it calls
    let fragments = api.site_url("<name>", "").trim_end_matches('/').to_string();
    for (path, command, doc) in [("/llms.txt", "skill", &fragment_templates::SKILL_MD), ("/llms-full.txt", "guide", &fragment_templates::GUIDE_MD)] {
        let release = String::from_utf8_lossy(doc.bytes);
        let printed = String::from_utf8_lossy(&s.cli(api, &home, &[command]).stdout).into_owned();
        let r = api.unsigned("GET", path, None)?;
        let again = api.call(Call { method: "GET", url: format!("{}{path}", api.base), extra: vec![("if-none-match", r.header("etag"))], ..Call::default() })?;
        s.ok(
            &format!("{path} is `fragment {command}`'s text with this node's own platform and fragments, as plain text, revalidated"),
            r.status == 200
                && r.header("content-type") == "text/plain; charset=utf-8"
                && r.text == fragment_templates::agent_doc(&release, &api.base, &fragments)
                && printed == fragment_templates::agent_doc(&release, &api.base, fragment_templates::ANY_FRAGMENT)
                && again.status == 304,
            format!("{} {}: {} bytes, the CLI's {}; again {}", r.status, r.header("content-type"), r.text.len(), printed.len(), again.status),
        );
        s.ok(
            &format!("{path} says to sign in here ({}), names this node's fragments, and no other host", api.base),
            r.text.contains(&format!("fragment login --host {}\n", api.base))
                && r.text.contains(&fragments)
                && !r.text.contains("fragment.club")
                && !r.text.contains(fragment_templates::PLATFORM_BLANK)
                && !r.text.contains(fragment_templates::FRAGMENT_BLANK),
            &r.text[..r.text.len().min(400)],
        );
    }
    // the install they show, from this platform's `/cli/`: a `302`, never
    // cached, to that file of the exact CLI release the platform names
    // (`x-fragment-cli`: a local node's crate::CLI_VERSION, a deployment's
    // the one CI or finite.chat named as it deployed), never GitHub's
    // latest; a file no release holds is 404
    let named = api.unsigned("HEAD", "/healthz", None)?.header("x-fragment-cli");
    let file = "fragment-Linux-x86_64.tar.gz";
    let (got, head) = (api.unsigned("GET", &format!("/cli/{file}"), None)?, api.unsigned("HEAD", &format!("/cli/{file}"), None)?);
    let other = api.unsigned("GET", "/cli/fragment-Windows-x86_64.tar.gz", None)?;
    let to = format!("{}v{named}/{file}", fragment_core::release::CLI_DOWNLOADS);
    let sent = |r: &crate::api::Reply| r.status == 302 && r.header("location") == to && r.header("cache-control") == "no-store";
    s.ok(
        "the install's /cli/<file> sends each machine to that file of the exact CLI release this platform names, uncached; a file no release holds is 404",
        fragment_core::release::cli_version(&named).is_some()
            && (s.hosted() || named == crate::CLI_VERSION)
            && sent(&got)
            && sent(&head)
            && other.status == 404,
        json!({ "named": named, "get": [got.status, got.header("location"), got.header("cache-control")], "head": [head.status, head.header("location")], "other": other.status }),
    );
    s.login(api, &home);
    // `fragment login --host` names it once: with no FRAGMENT_HOST, the host
    // it logged in to is the CLI's from then on
    let bare = |s: &Suite, args: &[&str]| -> Value {
        let out = s.bare_cli().args(args).env("HOME", &home).env_remove("FRAGMENT_HOST").env_remove("FRAGMENT_OUTPUT").output();
        out.ok().and_then(|o| serde_json::from_slice(&o.stdout).ok()).unwrap_or_default()
    };
    let logged = bare(&*s, &["login", "--host", &api.base, "--no-browser", "--json"]);
    let (host, me) = (bare(&*s, &["host", "--json"]), bare(&*s, &["whoami", "--json"]));
    s.ok(
        "fragment login --host keeps the host it logged in to: later commands call it unnamed",
        logged["data"]["host"] == api.base.as_str() && host["data"]["host"] == api.base.as_str() && me["ok"] == true,
        json!({ "login": logged, "host": host, "whoami": me }),
    );
    let keys = s.cli_keys(&home).expect("the CLI logged in");
    apps_cli(s, api, &home, &keys)?;
    archive_rm_cli(s, api, &home, &keys)?;
    let (name, c) = chat(s, api, &keys, "cli")?;
    let r = s.cli_json(api, &home, &["call", &name, "say", "--input", r#"{"text":"from the cli"}"#, "--id", "cli-1", "--json"])?;
    s.ok("fragment call runs an operation", r["result"]["id"] == 1 && r["replayed"] == false, &r);
    let r = s.cli_json(api, &home, &["call", &name, "say", "--input", r#"{"text":"from the cli"}"#, "--id", "cli-1", "--json"])?;
    s.ok("the same --id replays", r["replayed"] == true, &r);
    let out = s.cli(api, &home, &["call", &name, "say", "--input", "{}"]);
    s.ok("a schema refusal is reported", !out.status.success() && String::from_utf8_lossy(&out.stderr).contains("/text: is required"), String::from_utf8_lossy(&out.stderr));
    // --json names a refusal by the host's own code (these were server_error)
    let refused = |s: &Suite, args: &[&str]| {
        let out = s.cli(api, &home, args);
        (out.status.code(), serde_json::from_slice::<Value>(&out.stdout).unwrap_or_default())
    };
    let (exit, v) = refused(s, &["call", &name, "say", "--input", "{}", "--json"]);
    s.ok("with --json it is invalid_request (exit 1)", exit == Some(1) && v["error"]["code"] == "invalid_request", &v);
    let (exit, v) = refused(s, &["call", &name, "say", "--input", r#"{"text":"other"}"#, "--id", "cli-1", "--json"]);
    s.ok("an --id reused with another input is conflicting_body", exit == Some(1) && v["error"]["code"] == "conflicting_body", &v);
    let (exit, v) = refused(s, &["call", &name, "say", "--input", "{not json", "--json"]);
    s.ok("input that is not JSON is invalid_usage (exit 2)", exit == Some(2) && v["error"]["code"] == "invalid_usage", &v);
    // an input over the 128 KiB one argument holds on Linux: from a file, or stdin
    let big = s.scratch.join("big-input.json");
    let chars = 200 * 1024;
    std::fs::write(&big, json!({ "text": "x".repeat(chars) }).to_string())?;
    let from_file = s.cli_json(api, &home, &["call", &name, "measure", "--input", &format!("@{}", big.display()), "--json"])?;
    let mut piped = s.bare_cli()
        .args(["call", &name, "measure", "--input", "-", "--json"])
        .env("HOME", &home)
        .env("FRAGMENT_HOST", &api.base)
        .env_remove("FRAGMENT_OUTPUT")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()?;
    std::io::Write::write_all(&mut piped.stdin.take().expect("its stdin is piped"), &std::fs::read(&big)?)?;
    let from_stdin: Value = serde_json::from_slice(&piped.wait_with_output()?.stdout).unwrap_or_default();
    s.ok(
        &format!("fragment call --input @file, or - for stdin, sends an input of {chars} characters whole"),
        from_file["result"]["chars"] == chars && from_stdin["data"]["result"]["chars"] == chars,
        json!({ "file": from_file, "stdin": from_stdin }),
    );
    let (exit, v) = refused(s, &["call", &name, "measure", "--input", "@/nowhere/at-all.json", "--json"]);
    s.ok("a file that is not there is invalid_usage (exit 2)", exit == Some(2) && v["error"]["code"] == "invalid_usage", &v);
    // `fragment schedule` (docs/api.md, "Scheduled records"; the triggers
    // section adds, fires and removes them on an app, the computers section
    // an agent's): off a computer it names its fragment, a record is JSON,
    // and an app lists none and keeps none on a channel that takes no posts
    let (unnamed_exit, unnamed) = refused(s, &["schedule", "list", "--json"]);
    let (listed_exit, listed) = refused(s, &["schedule", "list", &name, "--json"]);
    let (bad_exit, bad) = refused(s, &["schedule", "add", &name, "--cron", "0 * * * *", "--channel", "room", "--record", "{not json", "--json"]);
    let (room_exit, room) = refused(s, &["schedule", "add", &name, "--cron", "0 * * * *", "--channel", "room", "--record", r#"{"said":"hi"}"#, "--json"]);
    s.ok(
        "fragment schedule: no fragment named off a computer, and a record that is no JSON, are invalid_usage (exit 2); an app lists none, and schedules none on a channel that takes no posts (invalid_request, exit 1)",
        unnamed_exit == Some(2)
            && unnamed["error"]["code"] == "invalid_usage"
            && bad_exit == Some(2)
            && bad["error"]["code"] == "invalid_usage"
            && listed_exit == Some(0)
            && listed["data"]["schedules"] == json!([])
            && room_exit == Some(1)
            && room["error"]["code"] == "invalid_request"
            && room["error"]["message"].as_str().is_some_and(|m| m.contains("takes no posts")),
        json!({ "unnamed": unnamed, "bad": bad, "listed": listed, "room": room }),
    );
    // `fragment mcp`: the described operations as an MCP server's tools, over stdio
    let mcp_of = |s: &Suite, named: bool, write: bool, calls: &[(&str, Value)]| -> Result<Vec<Value>> {
        let mut args = vec!["mcp"];
        args.extend(named.then_some(name.as_str()));
        args.extend(write.then_some("--write"));
        let mut child = s.bare_cli().args(&args).env("HOME", &home).env("FRAGMENT_HOST", &api.base).stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
        let mut stdin = child.stdin.take().expect("its stdin is piped");
        let init = json!({ "protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": { "name": "e2e", "version": "1" } });
        writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": 0, "method": "initialize", "params": init }))?;
        writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "method": "notifications/initialized" }))?;
        writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": 1, "method": "tools/list" }))?;
        for (i, (tool, arguments)) in calls.iter().enumerate() {
            writeln!(stdin, "{}", json!({ "jsonrpc": "2.0", "id": i + 2, "method": "tools/call", "params": { "name": tool, "arguments": arguments } }))?;
        }
        drop(stdin);
        let out = child.wait_with_output()?;
        Ok(String::from_utf8_lossy(&out.stdout).lines().map(|l| serde_json::from_str(l).unwrap_or_else(|_| json!({ "not JSON-RPC": l }))).collect())
    };
    let tools = |list: &Value| list["result"]["tools"].as_array().map(|t| t.iter().filter_map(|t| t["name"].as_str().map(str::to_string)).collect::<Vec<_>>()).unwrap_or_default();
    let quote = json!({ "items": [{ "model": "cheap", "input": 1_000, "output": 100, "calls": 4 }] });
    let read = mcp_of(s, true, false, &[("count", json!({})), ("measure", json!({})), ("say", json!({ "text": "from mcp" })), ("fragment-quote", quote)])?;
    let wrote = mcp_of(s, true, true, &[("say", json!({ "text": "from mcp" }))])?;
    let said = api.signed(&keys, "GET", &format!("/api/f/{name}/channels/room"), None)?;
    s.ok(
        "fragment mcp serves the described queries over stdio, a reader's search and a quote, signed with the CLI's key: a call answers, a refused one is the tool's error with the platform's code, and a write without --write is refused",
        read.len() == 6
            && read[0]["result"]["serverInfo"]["title"] == name.as_str()
            && tools(&read[1]) == ["count", "measure", "fragment-search", "fragment-quote"]
            && read[2]["result"]["structuredContent"]["n"].is_u64()
            && read[3]["result"]["isError"] == true
            && read[3]["result"]["structuredContent"]["error"]["code"] == "invalid_request"
            && read[3]["result"]["structuredContent"]["error"]["message"].as_str().is_some_and(|m| m.contains("/text: is required"))
            && read[4]["error"]["message"].as_str().is_some_and(|m| m.contains("--write"))
            && read[5]["result"]["structuredContent"]["items"][0]["calls"] == 4
            && read[5]["result"]["structuredContent"]["totalMicros"].as_i64().is_some_and(|t| t > 0 && Some(t) == read[5]["result"]["structuredContent"]["items"][0]["chargeMicros"].as_i64())
            && read[5]["result"]["content"][0]["text"].as_str().is_some_and(|t| t.starts_with("about $")),
        json!(read),
    );
    s.ok(
        "with --write it serves the described mutation too, and a call of it runs once",
        tools(&wrote[1]) == ["count", "measure", "say", "fragment-search", "fragment-quote"]
            && wrote[2]["result"]["structuredContent"]["id"].is_u64()
            && said.body["records"].as_array().is_some_and(|r| r.iter().filter(|r| r["body"]["text"] == "from mcp").count() == 1),
        json!({ "mcp": wrote, "room": said.body }),
    );
    // `fragment mcp` naming no fragment: the platform's tools, every
    // fragment the key's person reaches (fragment_core::tools::agent)
    let text = |a: &Value| a["result"]["content"][0]["text"].as_str().unwrap_or_default().to_string();
    let target = json!({ "fragment": name });
    let call_say = json!({ "fragment": name, "operation": "say", "input": { "text": "from the platform's tools" } });
    let platform_read = mcp_of(s, false, false, &[
        ("fragment-list", json!({})),
        ("fragment-describe", target.clone()),
        ("fragment-query", json!({ "fragment": name, "operation": "count" })),
        ("fragment-call", call_say.clone()),
        ("fragment-query", json!({ "fragment": name, "operation": "say", "input": { "text": "x" } })),
    ])?;
    s.ok(
        "fragment mcp naming no fragment serves the platform's tools read-only, signed with the CLI's key: the list names the fragment, describe its queries, a query answers; a write is no tool, and a mutation is no query",
        platform_read.len() == 7
            && platform_read[0]["result"]["instructions"].as_str().is_some_and(|i| i.contains("Nothing here changes them"))
            && tools(&platform_read[1]) == ["fragment-list", "fragment-describe", "fragment-query", "fragment-read", "fragment-search", "fragment-quote"]
            && text(&platform_read[2]).lines().any(|l| l.starts_with(&format!("{name} (app, owner)")))
            && text(&platform_read[3]).contains("Its queries (fragment-query):\n- count")
            && !text(&platform_read[3]).contains("- say")
            && serde_json::from_str::<Value>(&text(&platform_read[4])).is_ok_and(|v| v["n"].is_u64())
            && platform_read[5]["error"]["message"].as_str().is_some_and(|m| m.contains("--write"))
            && platform_read[6]["result"]["isError"] == true
            && text(&platform_read[6]).contains("only reads"),
        json!(platform_read),
    );
    let platform_wrote = mcp_of(s, false, true, &[("fragment-describe", target), ("fragment-call", call_say), ("fragment-create", json!({ "template": "todo", "title": "From the platform's tools" }))])?;
    let made = text(&platform_wrote[4]);
    let made_name = made.strip_prefix("Made ").and_then(|m| m.split(',').next()).unwrap_or_default().to_string();
    let room = api.signed(&keys, "GET", &format!("/api/f/{name}/channels/room"), None)?;
    let made_status = api.signed(&keys, "GET", &format!("/api/f/{made_name}/status"), None)?;
    s.ok(
        "with --write it serves an operation that changes a fragment, run once, and a fragment made from a template, the person's own",
        tools(&platform_wrote[1]).len() == 8
            && text(&platform_wrote[2]).contains("Its operations that change it (fragment-call):\n- say")
            && platform_wrote[3]["result"]["isError"] == false
            && room.body["records"].as_array().is_some_and(|r| r.iter().filter(|r| r["body"]["text"] == "from the platform's tools").count() == 1)
            && made_status.status == 200
            && made_status.body["role"] == "owner"
            && made_status.body["title"] == "From the platform's tools",
        json!({ "mcp": platform_wrote, "made": made_status.body }),
    );
    // a quote of the vendors' units (FIN-616), through the CLI: each priced
    // as the ledger charges its row, a unit its vendor counts, none said,
    // said so; the lines a person reads printed here
    let asked = ["fal:flux-2-klein-9b", "1x", "2units", "xai:tick", "1234500ticks", "perplexity:call", "2x", "firecrawl:credit", "5credits", "elevenlabs:character", "200chars", "fal:flux-2-klein-9b"];
    let said = s.cli(api, &home, &[&["quote"][..], &asked].concat());
    let lines = String::from_utf8_lossy(&said.stdout).into_owned();
    println!("      (fragment quote {}:\n{})", asked.join(" "), lines.lines().map(|l| format!("        {l}")).collect::<Vec<_>>().join("\n"));
    let quoted = s.cli_json(api, &home, &[&["quote"][..], &asked, &["--json"]].concat())?;
    let charge = |key: &str, units: u64| {
        let (vendor, unit) = key.split_once(':').expect("a vendor's unit");
        let c = fragment_core::catalog::default_charges(vendor).into_iter().find(|c| c.unit == unit).expect("the book prices each unit");
        let (micros, per) = (c.price.micros, c.price.per);
        let book = fragment_core::price::PriceBook { keys: vec![fragment_core::price::KeyPrice { key: key.into(), micros, per }], ..fragment_core::price::PriceBook::defaults() };
        book.price(&fragment_core::price::Usage::Key { key: key.into(), units }).expect("a unit's row is priced").charge
    };
    let expect = [("fal:flux-2-klein-9b", 2, 1), ("xai:tick", 1_234_500, 1), ("perplexity:call", 1, 2), ("firecrawl:credit", 5, 1), ("elevenlabs:character", 200, 1)];
    let items = quoted["items"].as_array().cloned().unwrap_or_default();
    let priced = expect.iter().zip(&items).all(|((key, units, calls), q)| q["pricedAs"] == *key && q["calls"] == *calls && q["eachMicros"].as_i64() == Some(charge(key, *units)) && q["chargeMicros"].as_i64() == Some(charge(key, *units) * *calls));
    let total: i64 = expect.iter().map(|(key, units, calls)| charge(key, *units) * calls).sum();
    s.ok(
        "fragment quote prices each vendor's unit as the ledger charges its row: Klein's units, xAI's ticks, Perplexity's searches a call, Firecrawl's credits, speech by its characters; a unit its vendor counts, none said, is said so",
        said.status.success()
            && items.len() == 6
            && priced
            && items[5] == json!({ "pricedAs": "fal:flux-2-klein-9b", "calls": 1, "unknown": "no_units" })
            && quoted["totalMicros"].as_i64() == Some(total)
            && lines.starts_with(&format!("about {} for what is priced; you ", fragment_core::price::dollars(total)))
            && lines.contains("  fal:flux-2-klein-9b: say each call's units")
            && lines.lines().next().is_some_and(|l| l.ends_with(" left this month") && l.rsplit_once('.').is_some_and(|(_, cents)| cents.len() == 2 + " left this month".len())),
        json!({ "said": lines, "quoted": quoted }),
    );
    let r = s.cli_json(api, &home, &["channel", &name, "--json"])?;
    s.ok("fragment channel lists the channels", r["channels"].as_array().is_some_and(|a| a.iter().any(|c| c["name"] == "room")), &r);
    let r = s.cli_json(api, &home, &["channel", &name, "room", "--json"])?;
    s.ok("fragment channel reads one", r["records"][0]["body"]["text"] == "from the cli", &r);
    // the follower has read the channel's one record before the next is
    // published, so the next can only reach it live
    let log = s.scratch.join(format!("follow-{name}.log"));
    let mut follow = s.bare_cli()
        .args(["channel", &name, "room", "--follow"])
        .env("HOME", &home)
        .env("FRAGMENT_HOST", &api.base)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&log)?)
        .stderr(Stdio::null())
        .spawn()?;
    let caught_up = s.eventually(Duration::from_secs(10), || std::fs::read_to_string(&log).is_ok_and(|t| t.contains("from the cli")));
    api.op(&keys, &name, "say", "cli-2", json!({ "text": "followed" }))?;
    let seen = s.eventually(Duration::from_secs(10), || std::fs::read_to_string(&log).is_ok_and(|t| t.contains("followed")));
    let _ = follow.kill();
    let _ = follow.wait();
    s.ok("fragment channel --follow streams new records", caught_up && seen, std::fs::read_to_string(&log).unwrap_or_default());

    // --follow from the start of a channel past a page: every record in
    // order, page after page, then the live one
    fill_past_a_page(api, &keys, &name, false)?;
    let listed = s.cli_json(api, &home, &["channel", &name, "--json"])?;
    let head = listed["channels"].as_array().and_then(|a| a.iter().find(|c| c["name"] == "room")).and_then(|c| c["seq"].as_i64()).unwrap_or(0);
    let log = s.scratch.join(format!("follow-all-{name}.log"));
    let mut follow = s.bare_cli()
        .args(["channel", &name, "room", "--follow"])
        .env("HOME", &home)
        .env("FRAGMENT_HOST", &api.base)
        .stdin(Stdio::null())
        .stdout(std::fs::File::create(&log)?)
        .stderr(Stdio::null())
        .spawn()?;
    let lines = |log: &std::path::Path| std::fs::read_to_string(log).unwrap_or_default().lines().filter(|l| l.contains(r#""type":"record""#)).count() as i64;
    let backlog = s.eventually(Duration::from_secs(20), || lines(&log) >= head);
    api.op(&keys, &name, "say", "cli-3", json!({ "text": "after the pages" }))?;
    let live = s.eventually(Duration::from_secs(10), || lines(&log) > head);
    let _ = follow.kill();
    let _ = follow.wait();
    let seqs: Vec<i64> = std::fs::read_to_string(&log)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter_map(|v| v["seq"].as_i64())
        .collect();
    s.ok(
        "fragment channel --follow pages through a long backlog, then streams, with no gap",
        backlog && live && head > limits::CHANNEL_PAGE as i64 && seqs == (1..=head + 1).collect::<Vec<_>>(),
        format!("head {head}, {} lines", seqs.len()),
    );

    // rotate renews what the CLI names
    let r = s.cli_json(api, &home, &["rotate", &name, "--json"])?;
    s.ok(
        "fragment rotate renews the inbox token and the share link",
        r["rotated"] == json!(["inbox", "view"]) && r["viewToken"] != c["viewToken"] && r["inboxToken"] != c["inboxToken"],
        json!({ "rotated": r["rotated"], "view_changed": r["viewToken"] != c["viewToken"], "inbox_changed": r["inboxToken"] != c["inboxToken"] }),
    );

    // sharing by email (decision 48): anything with an `@` is an email
    let invited = format!("c-{}@e2e.test", &Keys::generate().pubkey_hex()[..12]);
    let r = s.cli_json(api, &home, &["members", "add", &name, &invited.to_uppercase(), "--role", "editor", "--json"])?;
    s.ok(
        "fragment members add <email>: no one signs in as it yet, so an invite waits on it (mailed), as typed in any case",
        r["invited"]["email"] == invited.as_str() && r["invited"]["role"] == "editor",
        &r,
    );
    let listed = s.cli_json(api, &home, &["invite", "list", &name, "--json"])?;
    let access = s.cli_json(api, &home, &["access", "--json"])?;
    let row = access["fragments"].as_array().and_then(|a| a.iter().find(|f| f["name"] == name.as_str())).cloned().unwrap_or_default();
    s.ok(
        "fragment access shows who can open each fragment they own: this one's invite waiting, by email",
        row["invites"].as_array().is_some_and(|i| i.iter().any(|i| i["email"] == invited.as_str() && i["role"] == "editor")) && row["sharing"]["invites"] == 1,
        &row,
    );
    let revoked = s.cli_json(api, &home, &["invite", "revoke", &name, &invited, "--json"])?;
    let after = s.cli_json(api, &home, &["invite", "list", &name, "--json"])?;
    s.ok(
        "fragment invite list shows it, and fragment invite revoke takes it back",
        listed["invites"].as_array().is_some_and(|a| a.iter().any(|i| i["email"] == invited.as_str()))
            && revoked["revoked"] == invited.as_str()
            && after["invites"].as_array().is_some_and(|a| a.iter().all(|i| i["email"] != invited.as_str())),
        json!([listed, revoked, after]),
    );
    // someone who signs in already is invited, and in once they accept
    // (decision 63); someone in already: `members add` is refused,
    // `members role` changes it
    let bea = api.person()?;
    let bea_email = Api::email_of(&bea);
    let added = s.cli_json(api, &home, &["members", "add", &name, &bea_email, "--json"])?;
    let yes = api.signed(&bea, "POST", &format!("/api/invites/{name}/accept"), Some(&json!({})))?;
    s.ok(
        "fragment members add <email> of someone who signs in already invites them too (mailed), and their yes makes them a member",
        added["invited"]["email"] == bea_email.as_str() && added["invited"]["role"] == "viewer" && yes.status == 200 && yes.body["role"] == "viewer",
        json!([added, yes.body]),
    );
    let (again, v) = {
        let out = s.cli(api, &home, &["members", "add", &name, &bea_email, "--role", "editor", "--json"]);
        (out.status.code(), serde_json::from_slice::<Value>(&out.stdout).unwrap_or_default())
    };
    let changed = s.cli_json(api, &home, &["members", "role", &name, &bea_email, "editor", "--json"])?;
    s.ok(
        "fragment members add: someone in already is refused (invalid_request, saying `fragment members role`), which changes their role",
        again == Some(1) && v["error"]["code"] == "invalid_request" && v["error"]["message"].as_str().is_some_and(|m| m.contains("fragment members role")) && changed["role"] == "editor",
        json!([v, changed]),
    );
    let listed = s.cli(api, &home, &["members", "list", &name]);
    let text = String::from_utf8_lossy(&listed.stdout).to_string();
    s.ok(
        "fragment members list shows its owner each person by email too, as the share sheet does (decision 48)",
        listed.status.success() && text.lines().any(|l| l.starts_with("editor\t") && l.ends_with(&format!("\t{bea_email}"))),
        &text,
    );
    // the invites waiting for the CLI's person's yes: listed, accepted by
    // label, declined by name (decision 63)
    let me_email = s.cli_keys(&home).map(|k| crate::cli_email(&fragment_core::npub::encode(k.pubkey_hex()))).transpose()?.unwrap_or_default();
    let (to_keep, to_drop) = (s.named(api, &bea, "cli-asks")?, s.named(api, &bea, "cli-asks-too")?);
    for f in [&to_keep, &to_drop] {
        s.create(api, &bea, f)?;
        let r = api.signed(&bea, "POST", &format!("/api/f/{f}/invites"), Some(&json!({ "email": me_email, "role": "viewer" })))?;
        anyhow::ensure!(r.status == 200, "an invite to the CLI's person on {f}: {r}");
    }
    let waiting = s.cli_json(api, &home, &["invites", "--json"])?;
    let listed: Vec<&str> = waiting["invites"].as_array().into_iter().flatten().filter_map(|i| i["fragment"].as_str()).collect();
    let label = fragment_proto::split_fragment_name(&to_keep).map(|(l, _)| l.to_string()).unwrap_or_default();
    let accepted = s.cli_json(api, &home, &["invites", "accept", &label, "--json"])?;
    let declined = s.cli_json(api, &home, &["invites", "decline", &to_drop, "--json"])?;
    let (again, gone) = {
        let out = s.cli(api, &home, &["invites", "accept", &to_drop, "--json"]);
        (out.status.code(), serde_json::from_slice::<Value>(&out.stdout).unwrap_or_default())
    };
    let mine = s.cli_json(api, &home, &["list", "--json"])?;
    let has = |f: &str| mine["fragments"].as_array().is_some_and(|l| l.iter().any(|x| x["name"] == f));
    s.ok(
        "fragment invites lists the invites waiting for its person's yes; `invites accept <label>` makes them a member, `invites decline <name>` takes one back, and one no longer waiting is not_found",
        listed.contains(&to_keep.as_str())
            && listed.contains(&to_drop.as_str())
            && accepted["role"] == "viewer"
            && declined["declined"] == to_drop.as_str()
            && again == Some(1)
            && gone["error"]["code"] == "not_found"
            && has(&to_keep)
            && !has(&to_drop),
        json!([waiting, accepted, declined, gone]),
    );
    let out = s.cli(api, &home, &["members", "add", &name, &invited, "--people-only", "--json"]);
    s.ok("--people-only is no flag now: a share is a person's and their agents'", out.status.code() == Some(2), String::from_utf8_lossy(&out.stderr));
    // inviting someone to a chat its owner's agent is in tells the owner
    // they can talk to it (Paul, 2026-10-23); before the agent is in,
    // nothing, nor on an app it is in: no agent hears one (10-24)
    let me = s.cli_keys(&home).ok_or_else(|| anyhow::anyhow!("the CLI's key"))?;
    let chat = s.named(api, &me, "cli-trust")?;
    let made = api.create_with(&me, json!({ "name": chat, "template": "chat" }))?;
    anyhow::ensure!(made.status == 200, "the CLI's person's chat: {made}");
    let app = s.named(api, &me, "cli-trust-app")?;
    let made = api.create_with(&me, json!({ "name": app, "template": "blank" }))?;
    anyhow::ensure!(made.status == 200, "the CLI's person's app: {made}");
    let invite = |to: &str| {
        let email = format!("t-{}@e2e.test", &Keys::generate().pubkey_hex()[..12]);
        String::from_utf8_lossy(&s.cli(api, &home, &["members", "add", to, &email]).stdout).into_owned()
    };
    let before = invite(&chat);
    let (_, agent) = super::delegation::agent_of(api, &me)?;
    s.cli_json(api, &home, &["members", "add", &chat, &agent, "--role", "editor", "--json"])?;
    s.cli_json(api, &home, &["members", "add", &app, &agent, "--role", "editor", "--json"])?;
    let after = invite(&chat);
    let in_app = invite(&app);
    let warning = fragment_core::permit::asked_here("your agent");
    let warning = warning.as_str();
    s.ok(
        "fragment members add <email> on a chat its owner's agent is in says people in it can ask their agent; on that chat before the agent is in, and on an app it is in, it does not",
        before.starts_with("invited ")
            && !before.contains(warning)
            && after.starts_with("invited ")
            && after.contains(warning)
            && in_app.starts_with("invited ")
            && !in_app.contains(warning),
        json!([before, after, in_app]),
    );
    // `fragment open` names a share link only where one opens it (this
    // chat is public: its address is its link)
    let public = s.cli_json(api, &home, &["open", &name, "--json"])?;
    s.cli_json(api, &home, &["visibility", &name, "link", "--json"])?;
    let linked = s.cli_json(api, &home, &["open", &name, "--json"])?;
    s.cli_json(api, &home, &["visibility", &name, "members", "--json"])?;
    let members_only = s.cli_json(api, &home, &["open", &name, "--json"])?;
    s.cli_json(api, &home, &["visibility", &name, "public", "--json"])?;
    s.ok(
        "fragment open: a public fragment's link is its address; a link one's its share link (`?view=`), beside its address; a members one has none (its token opens nothing)",
        public["shareLink"] == public["canonical"]
            && linked["shareLink"].as_str().is_some_and(|l| l.contains("?view="))
            && !linked["canonical"].as_str().unwrap_or("?").contains('?')
            && members_only["shareLink"].is_null(),
        json!([public, linked, members_only]),
    );
    // `fragment write` takes a file up to the files API's own cap (past an
    // app's), and refuses one past it before sending it, naming the cap
    let big = s.scratch.join("write-big.txt");
    std::fs::write(&big, "w".repeat(limits::FILE_WRITE_MAX_BYTES + 1))?;
    let wrote = s.cli_json(api, &home, &["write", &name, "notes/big.txt", "--from", &big.display().to_string(), "--json"])?;
    let read = api.signed(&keys, "GET", &format!("/api/f/{name}/file?path=notes/big.txt"), None)?;
    std::fs::write(&big, "w".repeat(limits::API_FILES_WRITE_MAX_BYTES + 1))?;
    let (exit, past) = refused(s, &["write", &name, "notes/past.txt", "--from", &big.display().to_string(), "--json"]);
    s.ok(
        &format!("fragment write commits a file past an app's {} KiB to main, and refuses one past the files API's {} KiB before sending it (invalid_usage)", limits::FILE_WRITE_MAX_BYTES / 1024, limits::API_FILES_WRITE_MAX_BYTES / 1024),
        wrote["commit"].is_string()
            && read.status == 200
            && read.bytes.len() == limits::FILE_WRITE_MAX_BYTES + 1
            && exit == Some(2)
            && past["error"]["code"] == "invalid_usage"
            && past["error"]["message"].as_str().is_some_and(|m| m.contains(&format!("at most {} KiB", limits::API_FILES_WRITE_MAX_BYTES / 1024))),
        json!({ "wrote": wrote, "read": read.status, "bytes": read.bytes.len(), "past": past }),
    );
    // `fragment write --dir`: several files in one commit, whole or not at
    // all, as a parent brain publishes its synthesis beside its revision
    // record. Over another writer's commit to one of them it lands both
    // (the files route commits onto main as it finds it); one path that is
    // not a repo path, or one file missing, sends nothing.
    let staged = s.scratch.join("write-batch");
    std::fs::create_dir_all(staged.join("out/wiki"))?;
    std::fs::create_dir_all(staged.join("out/datasets"))?;
    std::fs::write(staged.join("out/wiki/launch.md"), "synthesis v2\n")?;
    std::fs::write(staged.join("out/datasets/incorporated.json"), "{\"child\":{\"revision\":\"v2\"}}\n")?;
    let theirs = api.signed(&keys, "POST", &format!("/api/f/{name}/files"), Some(&json!({ "files": [{ "path": "out/wiki/launch.md", "text": "another writer's\n" }] })))?;
    let staged_s = staged.to_str().ok_or_else(|| anyhow::anyhow!("a utf-8 path"))?;
    let batch = s.cli_json(api, &home, &["write", &name, "out/wiki/launch.md", "out/datasets/incorporated.json", "--dir", staged_s, "--json"]).unwrap_or_else(|e| json!({ "error": format!("{e:#}") }));
    let listed = api.signed(&keys, "GET", &format!("/api/f/{name}/files"), None)?;
    let commit_of = |path: &str| listed.body["files"].as_array().and_then(|l| l.iter().find(|f| f["path"] == path)).map(|f| f["lastCommitSha"].clone()).unwrap_or_default();
    let text_of = |path: &str| api.signed(&keys, "GET", &format!("/api/f/{name}/file?path={path}"), None).map(|r| r.text).unwrap_or_default();
    s.ok(
        "fragment write --dir commits several files as one, over another writer's commit to one of them",
        theirs.status == 200
            && batch["commit"].is_string()
            && batch["paths"] == json!(["out/wiki/launch.md", "out/datasets/incorporated.json"])
            && commit_of("out/wiki/launch.md") == batch["commit"]
            && commit_of("out/datasets/incorporated.json") == batch["commit"]
            && text_of("out/wiki/launch.md") == "synthesis v2\n"
            && text_of("out/datasets/incorporated.json") == "{\"child\":{\"revision\":\"v2\"}}\n",
        json!({ "theirs": theirs.status, "batch": batch, "files": listed.body["files"] }),
    );
    std::fs::write(staged.join("out/wiki/launch.md"), "synthesis v3\n")?;
    let (bad_exit, bad) = refused(s, &["write", &name, "out/wiki/launch.md", "../outside.md", "--dir", staged_s, "--json"]);
    let (missing_exit, missing) = refused(s, &["write", &name, "out/wiki/launch.md", "out/wiki/none.md", "--dir", staged_s, "--json"]);
    let (one_exit, one) = refused(s, &["write", &name, "out/wiki/launch.md", "out/datasets/incorporated.json", "--text", "x", "--json"]);
    s.ok(
        "a write with a path outside the repo or a missing file sends nothing (exit 2, 1), and --text writes one file alone (exit 2)",
        bad_exit == Some(2) && bad["error"]["code"] == "invalid_usage" && missing_exit == Some(1) && one_exit == Some(2) && text_of("out/wiki/launch.md") == "synthesis v2\n",
        json!({ "bad": bad, "missing": missing, "one": one }),
    );
    Ok(())
}

const TODO_FILES: [(&str, &[u8]); 4] = [
    ("fragment.json", include_bytes!("../../../../templates/todo/fragment.json")),
    ("app.mjs", include_bytes!("../../../../templates/todo/app.mjs")),
    ("site/index.html", include_bytes!("../../../../templates/todo/site/index.html")),
    ("README.md", include_bytes!("../../../../templates/todo/README.md")),
];

pub fn browser(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("browser", &[crate::Need::Chrome, crate::Need::Levers]) {
        return Ok(());
    }
    // the template's list is bounded to its newest 500, oldest first as the page shows them
    let owner = api.person()?;
    let name = s.named(api, &owner, "todo-cap")?;
    let c = s.create(api, &owner, &name)?;
    let mut changes: Vec<(&str, Option<&[u8]>)> = TODO_FILES.iter().map(|(p, b)| (*p, Some(*b))).collect();
    // a worker the app would register: it would see every navigation on
    // its scope, a share link's `?view=` among them, before the origin does
    changes.push(("site/sw.js", Some(b"self.addEventListener('fetch', (e) => e.respondWith(fetch(e.request)));\n")));
    s.commit(&c, &changes);
    s.deploy(&c);
    for i in 1..=501 {
        let r = api.op(&owner, &name, "add", &format!("t{i}"), json!({ "text": format!("todo {i}") }))?;
        anyhow::ensure!(r.status == 200, "add {i}: {r}");
    }
    let r = api.op(&owner, &name, "list", "q", json!({}))?;
    let texts: Vec<&str> = r.body["result"]["todos"].as_array().map(|t| t.iter().filter_map(|t| t["text"].as_str()).collect()).unwrap_or_default();
    s.ok(
        "the todo template lists its newest 500, oldest first: the 501st todo shows, the first does not",
        texts.len() == 500 && texts.first() == Some(&"todo 2") && texts.last() == Some(&"todo 501"),
        format!("{} todos, first {:?}, last {:?}", texts.len(), texts.first(), texts.last()),
    );

    let Some(mut chrome) = s.browser()? else {
        s.ok("Chrome is installed for the browser lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let name = s.named(api, &owner, "todo")?;
    let c = s.create(api, &owner, &name)?;
    s.commit(&c, &changes);
    s.deploy(&c);
    let url = api.site_url(&name, &format!("?view={}", c["viewToken"].as_str().unwrap_or("")));
    let wait = Duration::from_secs(15);

    let a = chrome.open(&url)?;
    s.ok("the todo page loads and connects", chrome.until(&a, "document.getElementById('here')?.textContent === 'just you here'", wait), "");
    let token = c["viewToken"].as_str().unwrap_or("-");
    let seen = chrome.eval(&a, "JSON.stringify({ href: location.href, cookie: document.cookie, history: history.length })")?;
    s.ok(
        "the share link's page cannot read its token: its URL went on without `view`, and the cookie is HttpOnly",
        seen.as_str().is_some_and(|v| !v.contains(token) && !v.contains("view=") && v.contains(&api.site_url(&name, ""))),
        &seen,
    );
    let worker = |script: &str| format!("navigator.serviceWorker.register({script:?}, {{ scope: '/' }}).then(() => 'registered', (e) => 'refused: ' + e.name)");
    let app = chrome.eval(&a, &worker("sw.js"))?;
    let platform = chrome.eval(&a, &worker("__sw.js"))?;
    s.ok(
        "an app cannot register a service worker of its own (it would see a share link's navigation first); the platform's still registers",
        app.as_str().is_some_and(|v| v.starts_with("refused")) && platform == "registered",
        format!("app: {app}, platform: {platform}"),
    );
    let b = chrome.open(&url)?;
    s.ok("a second page sees the first", chrome.until(&b, "document.getElementById('here').textContent === 'you and 1 other here'", wait), "");
    s.ok("and the first sees the second", chrome.until(&a, "document.getElementById('here').textContent === 'you and 1 other here'", wait), "");
    chrome.eval(&a, "document.getElementById('text').value = 'milk'; document.getElementById('add').requestSubmit(); true")?;
    s.ok("adding in one page shows it there", chrome.until(&a, "[...document.querySelectorAll('#todos li span')].some(s => s.textContent === 'milk')", wait), "");
    s.ok("and live in the other", chrome.until(&b, "[...document.querySelectorAll('#todos li span')].some(s => s.textContent === 'milk')", wait), "");
    s.ok("the activity feed follows the channel", chrome.until(&b, "document.getElementById('activity').textContent.includes('added “milk”')", wait), "");
    chrome.eval(&b, "document.querySelector('#todos li input').click(); true")?;
    s.ok("toggling in the other page crosses it off in the first", chrome.until(&a, "document.querySelector('#todos li')?.className === 'done'", wait), "");
    chrome.eval(&a, "document.getElementById('text').value = ''.padEnd(201, 'x'); document.getElementById('text').removeAttribute('maxlength'); document.getElementById('add').requestSubmit(); true")?;
    s.ok("a refused input shows the schema's reason", chrome.until(&a, "document.getElementById('error').textContent.includes('at most 200 characters')", wait), "");
    chrome.close(b)?;
    s.ok("closing a page leaves the other alone", chrome.until(&a, "document.getElementById('here').textContent === 'just you here'", wait), "");
    chrome.reload(&a)?;
    s.ok("a reload finds the list and the activity where they were", chrome.until(&a, "document.querySelectorAll('#todos li.done').length === 1 && document.getElementById('activity').children.length === 2", wait), "");
    let n = api.op(&owner, &name, "list", "q", json!({}))?;
    s.ok("the browser's writes are the app's data", n.body["result"]["todos"].as_array().is_some_and(|t| t.len() == 1 && t[0]["done"] == true), &n);

    // the server drops the page's socket: it comes back by itself and
    // catches up on what it missed (counted from here on)
    chrome.eval(&a, "(() => { window.__sockets = 0; const W = window.WebSocket; window.WebSocket = class extends W { constructor(...args) { super(...args); window.__sockets += 1; } }; return true; })()")?;
    let r = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "drop-live", "code": 4000 })))?;
    s.ok("(the test fleet drops the fragment's live sockets)", r.status == 200, &r);
    api.op(&owner, &name, "add", "while-dropped", json!({ "text": "bread" }))?;
    let bread = "[...document.querySelectorAll('#todos li span')].some(s => s.textContent === 'bread') && document.getElementById('activity').textContent.includes('added “bread”')";
    s.ok("a page whose socket the server dropped reconnects by itself and catches up", chrome.until(&a, &format!("window.__sockets === 1 && {bread}"), wait), "");
    let lines = chrome.eval(&a, "[...document.getElementById('activity').children].filter((d) => d.textContent === 'added “bread”').length")?;
    s.ok("and shows the record it missed once", lines == 1, &lines);

    // a close the fragment means for good (4003: rotating the share link
    // ends link holders' sockets): the page stops and says why
    chrome.eval(&a, "import(new URL('./__fragment.js', location.href).href).then((f) => { f.closed((e) => { window.__ended = e.code; }); return true; })")?;
    let r = api.signed(&owner, "POST", &format!("/api/f/{name}/rotate"), Some(&json!({ "scopes": ["view"] })))?;
    s.ok("(the share link rotates)", r.status == 200, &r);
    s.ok("a page closed for good (4003) is told so", chrome.until(&a, "window.__ended === 4003 && document.getElementById('here').textContent.includes('reload')", wait), "");
    // following a channel would open a socket at once if the page still tried
    let sockets = chrome.eval(&a, "import(new URL('./__fragment.js', location.href).href).then((f) => { f.subscribe('activity', () => {}); return window.__sockets; })")?;
    s.ok("and opens no socket again, even to follow a channel", sockets == 1, &sockets);

    // a public list changing past 60 times a minute: an anonymous
    // visitor's live view re-runs over its socket, not as HTTP calls (which
    // the public rate limit counts), so it keeps up with every change. Ten
    // past the limit proves it; each change is a round trip to the page.
    let busy_changes = limits::PUBLIC_CALLS_PER_MIN + 10;
    let busy = s.named(api, &owner, "busy")?;
    let c = s.create(api, &owner, &busy)?;
    api.signed(&owner, "PUT", &format!("/api/f/{busy}/visibility"), Some(&json!({ "visibility": "public" })))?;
    s.commit(&c, &changes);
    s.deploy(&c);
    let v = chrome.open(&api.site_url(&busy, ""))?;
    s.ok("(an anonymous visitor opens the public list)", chrome.until(&v, "document.getElementById('here')?.textContent === 'just you here'", wait), "");
    let t0 = std::time::Instant::now();
    let mut kept_up = 0;
    for i in 1..=busy_changes {
        let r = api.op(&owner, &busy, "add", &format!("busy-{i}"), json!({ "text": format!("busy {i}") }))?;
        let shown = format!("[...document.querySelectorAll('#todos li span')].some((s) => s.textContent === 'busy {i}')");
        if r.status != 200 || !chrome.until(&v, &shown, Duration::from_secs(5)) {
            break;
        }
        kept_up = i;
    }
    let took = t0.elapsed();
    println!("      the visitor's page kept up with {kept_up} changes in {took:?}");
    let error = chrome.eval(&v, "document.getElementById('error').textContent")?;
    s.ok(
        &format!("an anonymous visitor's live view keeps up with {busy_changes} changes (past the public limit), one after another"),
        kept_up == busy_changes && error == "",
        format!("kept up with {kept_up} in {took:?}; the page says {error}"),
    );
    let calls = chrome.eval(&v, "performance.getEntriesByType('resource').filter((e) => e.name.includes('__op/list')).length")?;
    println!("      its page made {calls} HTTP calls to the query");
    s.ok("and asked the query over HTTP once, before its socket opened: every re-run went over the socket", calls == 1, format!("{calls} HTTP calls to list"));
    deploying_call(s, api, &mut chrome)?;
    click_aims(s, &mut chrome, &v, &api.base)?;
    super::posts::browser(s, api, &mut chrome)
}

/// The harness's `click` (browser.rs `CLICK_GUARD`) reaches the element it
/// aims at, or nothing of its page. A listener the page put on its window
/// before the click hears only the press that reaches it. Valid: a still
/// button, pressed once; a disabled button, pressed and never clicked, as a
/// hand's; a link that takes the page to another document. Invalid: one
/// the page moves under the mouse between the aim and the press (two
/// buttons swap places as the pointer comes, as a list drawn again moves
/// its rows): the press on the other is stopped before the page hears it,
/// and the next aim presses the button where it is now, once; the same
/// aimed once (`click_strict`), an error and nothing pressed; one covered
/// for good, by an element or a frame, an error naming its cover, which
/// hears nothing; one hidden, an error saying it has no box; a press that fails to dispatch, which leaves no guard
/// armed to take a later one; a frame drawn over the point between the aim
/// and the press (the guard's limit: the frame takes that press), a miss
/// said, never a success; and a document armed, left into the back/forward
/// cache and come back to, which holds no aim.
fn click_aims(s: &mut Suite, chrome: &mut crate::browser::Browser, page: &crate::browser::Page, base: &str) -> Result<()> {
    chrome.eval(
        page,
        "(() => { window.__heard = []; const heard = (what) => window.__heard.push(what); const box = document.createElement('div'); box.id = 'aims'; \
         Object.assign(box.style, { position: 'fixed', inset: '0', zIndex: '2147483647', background: 'white' }); document.body.append(box); \
         const put = (tag, id, left, top) => { const e = document.createElement(tag); e.id = id; if (tag !== 'iframe') e.textContent = id; \
           Object.assign(e.style, { position: 'absolute', left: `${left}px`, top: `${top}px`, width: '200px', height: '40px', margin: '0', padding: '0', border: '0', boxSizing: 'border-box' }); \
           box.append(e); if (tag === 'iframe') e.contentWindow.addEventListener('pointerdown', (ev) => { if (ev.isTrusted) heard(`frame ${id}`); }, true); \
           else for (const k of ['pointerdown', 'click']) e.addEventListener(k, () => heard(`${k} ${id}`)); return e; }; \
         const swap = (a, b) => { if (box.dataset.swap !== 'armed') return; box.dataset.swap = 'done'; [a.style.top, b.style.top, a.style.left, b.style.left] = [b.style.top, a.style.top, b.style.left, a.style.left]; }; \
         put('button', 'still', 20, 20); const moving = put('button', 'moving', 20, 80), other = put('button', 'other', 20, 140); \
         moving.addEventListener('pointermove', () => swap(moving, other)); \
         put('button', 'covered', 20, 200); put('div', 'cover', 20, 200); put('button', 'off', 20, 260).disabled = true; put('button', 'gone', 20, 380).hidden = true; \
         const away = put('a', 'away', 20, 320); away.href = `${location.pathname}?clicked`; \
         put('button', 'framed', 300, 20); put('iframe', 'frame-cover', 300, 20); \
         const late = put('button', 'framed-late', 300, 80), lateFrame = put('iframe', 'frame-late', 540, 80); \
         late.addEventListener('pointermove', () => { if (box.dataset.swap !== 'armed') return; box.dataset.swap = 'done'; lateFrame.style.left = '300px'; }); \
         addEventListener('pointerdown', (ev) => { if (ev.isTrusted) heard(`window ${ev.target.id}`); }, true); return true; })()",
    )?;
    let heard = |chrome: &mut crate::browser::Browser| -> Result<Value> { chrome.eval(page, "(() => { const h = window.__heard; window.__heard = []; return h; })()") };
    let arm = |chrome: &mut crate::browser::Browser| chrome.eval(page, "(document.getElementById('aims').dataset.swap = 'armed', true)");
    let err = |r: &Result<()>| r.as_ref().err().map(|e| e.to_string()).unwrap_or_default();

    chrome.click(page, "#still")?;
    let still = heard(chrome)?;
    s.ok("a click aimed at a still button presses it, once", still == json!(["window still", "pointerdown still", "click still"]), &still);

    arm(chrome)?;
    chrome.click(page, "#moving")?;
    let moved = heard(chrome)?;
    let swapped = chrome.eval(page, "document.getElementById('aims').dataset.swap")?;
    s.ok(
        "one moved under the mouse between its aim and its press: neither the other button nor the page's own window listener hears that press, and the next aim presses it where it is, once",
        swapped == "done" && moved == json!(["window moving", "pointerdown moving", "click moving"]),
        json!({ "swapped": swapped, "heard": moved }),
    );

    arm(chrome)?;
    let strict = chrome.click_strict(page, "#moving");
    let none = heard(chrome)?;
    s.ok(
        "the same aimed once (click_strict): an error naming what it would have pressed, and nothing pressed",
        err(&strict).contains("<button#other>") && none == json!([]),
        json!({ "click": err(&strict), "heard": none }),
    );

    let failed = chrome.click_aimed(page, "#moving", 1, |_, _, _| anyhow::bail!("a press that failed to dispatch"));
    let armed = chrome.eval(page, "window.__clickGuard.armed()")?;
    let at = chrome.eval(page, "(() => { const r = document.getElementById('still').getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; })()")?;
    chrome.click_at(page, (at[0].as_f64().unwrap_or(0.0), at[1].as_f64().unwrap_or(0.0)))?;
    let after = heard(chrome)?;
    s.ok(
        "a press that fails to dispatch is the click's error, and leaves no guard armed: a later press elsewhere is the page's",
        err(&failed).contains("a press that failed to dispatch") && armed == false && after == json!(["window still", "pointerdown still", "click still"]),
        json!({ "click": err(&failed), "armed": armed, "heard": after }),
    );

    let covered = chrome.click(page, "#covered");
    let under = heard(chrome)?;
    s.ok(
        "one covered for good: the click is an error naming its cover, which heard nothing",
        err(&covered).contains("<div#cover>") && under == json!([]),
        json!({ "click": err(&covered), "heard": under }),
    );

    let gone = chrome.click(page, "#gone");
    let unheard = heard(chrome)?;
    s.ok(
        "one hidden (no box): the click is an error saying so, and nothing is pressed",
        err(&gone).contains("it with no box") && unheard == json!([]),
        json!({ "click": err(&gone), "heard": unheard }),
    );

    let framed = chrome.click(page, "#framed");
    let under = heard(chrome)?;
    s.ok(
        "one covered by a frame: the click is an error naming the frame, which heard nothing",
        err(&framed).contains("<iframe#frame-cover>") && under == json!([]),
        json!({ "click": err(&framed), "heard": under }),
    );

    arm(chrome)?;
    let late = chrome.click(page, "#framed-late");
    let took = heard(chrome)?;
    s.ok(
        "a frame drawn over the point between the aim and the press takes that press (the guard's limit), which the click says is a miss, never a success: the button heard nothing, and the next aims find the frame over it",
        err(&late).contains("pressed nothing on this page") && err(&late).contains("<iframe#frame-late>") && took == json!(["frame frame-late"]),
        json!({ "click": err(&late), "heard": took }),
    );

    let off = chrome.click(page, "#off");
    let pressed = heard(chrome)?;
    s.ok(
        "a disabled button: pressed as a hand presses it, and never clicked",
        off.is_ok() && !pressed.as_array().into_iter().flatten().any(|h| h == "click off"),
        json!({ "click": err(&off), "heard": pressed }),
    );

    let path = chrome.eval(page, "location.pathname")?;
    chrome.click(page, "#away")?;
    let landed = chrome.until(page, "location.search === '?clicked' && document.readyState === 'complete' && !document.getElementById('aims')", Duration::from_secs(15));
    s.ok("a link that takes the page to another document: the click is done, the page there", landed, json!({ "from": path }));

    // armed, then left for another document and come back to from the
    // back/forward cache (a page of the platform's with no script and no
    // socket, so it may be cached): the outgoing document dropped its aim
    // (`pagehide`). Left once loaded: one left still parsing is not cached,
    // and one left with its fonts and background still coming is cached,
    // then finishes that load once restored, its first `pageshow` (not
    // persisted) after the restore's (FIN-460, run 42675327752). The
    // browser says how it came back (`back`), and the document that came is
    // the one marked before it left. Left by the harness's navigation,
    // answered once the new document is there: a click on the page's own
    // link could race its web font (`font-display: swap`), whose late swap
    // moves the link, between a press and its release too, and that click
    // goes to the paragraph (run 42438054022); `#away` above is the link click
    let legal = chrome.open(&format!("{base}/about"))?;
    let loaded = chrome.until(&legal, "document.readyState === 'complete'", Duration::from_secs(15));
    let armed = chrome.eval(&legal, "(window.__left = true, window.__clickGuard.arm('body', 1), window.__clickGuard.armed())")?;
    chrome.navigate(&legal, &format!("{base}/terms"))?;
    let left = chrome.eval(&legal, "location.pathname === '/terms'")? == true;
    let came = chrome.back(&legal)?;
    let back = chrome.eval(&legal, "({ at: location.pathname, marked: window.__left === true, armed: window.__clickGuard.armed() })")?;
    s.ok(
        "a document armed, left, and come back to from the back/forward cache holds no aim",
        loaded && armed == true && left && came == crate::browser::Came::Restored && back == json!({ "at": "/about", "marked": true, "armed": false }),
        json!({ "loaded": loaded, "armed": armed, "left": left, "came": came.to_string(), "back": back }),
    );
    chrome.close(legal)?;
    Ok(())
}

/// An app's call while a deploy goes out: the fragment's ask for its
/// member's session is refused as another release's (the Registry's
/// `skewFor` lever: the real refusal), so the call is 503 `deploying`. The
/// browser library's error says "Updating — back in a moment", its code
/// and status kept, the releases go to the console alone, and the same
/// call again once the refusals stop is done, once. Local only: a
/// preview's Registry is shared.
fn deploying_call(s: &mut Suite, api: &Api, chrome: &mut crate::browser::Browser) -> Result<()> {
    if api.signs_in_by_levers() {
        return Ok(());
    }
    let (owner, session) = super::templates::person(api)?;
    let name = s.named(api, &owner, "todo-deploying")?;
    let c = s.create(api, &owner, &name)?;
    let files: Vec<(&str, Option<&[u8]>)> = TODO_FILES.iter().map(|(p, b)| (*p, Some(*b))).collect();
    s.commit(&c, &files);
    s.deploy(&c);
    let context = chrome.another_context()?;
    chrome.set_cookie_in(&context, &format!("{}/", api.base), "fragment_session", &session)?;
    let page = chrome.open_in(&context, &api.site_url(&name, "__signin?return=/"))?;
    let here = chrome.until(&page, "document.getElementById('here')?.textContent === 'just you here'", Duration::from_secs(15));
    let skew = |times: u64| -> Result<()> {
        let r = api.unsigned("POST", "/api/test/registry", Some(&json!({ "skewFor": { "path": "/session", "times": times } })))?;
        anyhow::ensure!(r.status == 200, "setting release skew: {r}");
        Ok(())
    };
    // the library as the page has it, read before the refusals start
    chrome.eval(&page, "(async () => { window.__fragment = await import('./__fragment.js'); return true; })()")?;
    let add = "window.__fragment.call('add', { text: 'during a deploy' }, { id: 'during-a-deploy' })";
    // the most the lever takes; the call needs four (the fragment asks again)
    skew(100)?;
    let refused = chrome.eval(&page, &format!("(async () => {{
        const logged = [], info = console.info;
        console.info = (...a) => {{ logged.push(a.join(' ')); info.apply(console, a); }};
        try {{ await {add}; return {{ done: true, logged }}; }}
        catch (e) {{ return {{ message: e.message, code: e.code, status: e.status, logged }}; }}
        finally {{ console.info = info; }}
    }})()"))?;
    skew(0)?;
    let again = chrome.eval(&page, &format!("{add}.then(() => 'done', (e) => e.message)"))?;
    let r = api.op(&owner, &name, "list", "q", json!({}))?;
    let once = r.body["result"]["todos"].as_array().map(|t| t.iter().filter(|t| t["text"] == "during a deploy").count()).unwrap_or(0);
    let logged = refused["logged"].as_array().is_some_and(|l| l.iter().any(|t| t.as_str().is_some_and(|t| t.contains("reached release"))));
    s.ok(
        "an app's call refused as a deploy goes out says Updating, its code and status kept, the releases in the console alone; asked again, it is done once",
        here && refused["message"] == "Updating — back in a moment" && refused["code"] == "deploying" && refused["status"] == 503 && logged && again == "done" && once == 1,
        json!({ "here": here, "refused": refused, "again": again, "listed": once }),
    );
    chrome.close(page)?;
    Ok(())
}
