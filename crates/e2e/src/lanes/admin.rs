//! The operators' admin (docs/api.md, Operators; decision 59): people and
//! orgs a page at a time, searched by email; a person's page with their
//! ledger and computer; their computer pinned to another image and back
//! (docs/computers.md, "Preview and production"); a computer that won't
//! wake, its newest save too big for its disk, started from an older save
//! (docs/computers.md, "Saves and what a wake restores"); billing's health;
//! a trial mailed; and the log of what operators did. An operator key no person holds reaches it, as a
//! wipe's does; no one else. Its page, `/admin`, is an operator's session's
//! alone: to anyone else it is the 404 of a path that is not there. Valid
//! and invalid.

use std::io::Read;
use std::path::Path;
use std::time::Duration;

use anyhow::Result;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::computers::{lever, lever_with, notice, QUEUE_DRAIN};

use crate::api::{Api, Call, Reply};
use crate::{Need, Suite};

pub fn admin(s: &mut Suite, api: &Api) -> Result<()> {
    // its operator's pin of a person's computer, where the run makes them
    if !s.section_using("admin", &[Need::Deployment, Need::Operator], &[Need::Computers, Need::Node, Need::Fakes]) {
        return Ok(());
    }
    let op_session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op_session, &s.operator);
    let operator = s.operator.clone();
    let get = |keys: &Keys, path: &str| api.signed(keys, "GET", &format!("/api/admin{path}"), None);

    // ---- people, found by email
    let ivy = api.person()?;
    let ivy_id = api.identity(&ivy)?;
    let ivy_email = Api::email_of(&ivy);
    let r = api.signed(&operator, "POST", "/api/admin/seats", Some(&json!({ "email": ivy_email, "kind": "seat" })))?;
    let org = r.body["org"]["id"].as_str().unwrap_or("").to_string();
    let found = get(&operator, &format!("/people?q={}", ivy_email[..10].to_uppercase()))?;
    let row = found.body["people"].as_array().into_iter().flatten().find(|p| p["npub"] == ivy_id.as_str()).cloned().unwrap_or(Value::Null);
    s.ok(
        "an operator finds a person by the start of their email (any case): their npub, email, org, and comped seat",
        found.status == 200 && row["email"] == ivy_email.as_str() && row["org"]["id"] == org.as_str() && row["seat"]["comped"] == true && row["seat"]["good"] == true && row["admin"] == true,
        &found,
    );
    let none = get(&operator, "/people?q=nobody-signs-in-as-this")?;
    let wild = get(&operator, "/people?q=%25")?;
    s.ok("a search no one matches finds none; its wildcards are only themselves", none.body["people"] == json!([]) && wild.body["people"] == json!([]), json!([none.body, wild.body]));
    let page = get(&operator, "/people")?;
    let listed = page.body["people"].as_array().map(Vec::len).unwrap_or(0);
    s.ok("the list is a page at a time, by npub", page.status == 200 && (1..=100).contains(&listed) && (listed < 100) == page.body["next"].is_null(), format!("{listed} people, next {}", page.body["next"]));
    let theirs = get(&operator, &format!("/people/{ivy_id}"))?;
    s.ok(
        "a person's page: as listed, with their ledger, and no computer",
        theirs.status == 200 && theirs.body["person"] == row && theirs.body["ledger"]["plan"] == "seat" && theirs.body["computer"].is_null() && theirs.body["references"].is_null(),
        &theirs,
    );
    let missing = get(&operator, "/people/npub1qqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqqq")?;
    s.ok("no one by that npub is 404", missing.status == 404, &missing);
    glance(s, api, &operator, &ivy, &ivy_id, &ivy_email)?;

    // ---- a person's computer pinned by an operator (docs/computers.md,
    // "Preview and production"): onto another image, and back
    let pin = |keys: &Keys, image: &str| api.signed(keys, "PUT", &format!("/api/admin/people/{ivy_id}/computer/image"), Some(&json!({ "image": image })));
    let none_yet = pin(&operator, "stub")?;
    s.ok("an operator's pin of a person with no computer yet is 404", none_yet.status == 404, &none_yet);
    const PINNED: &str = "an operator pins a person's computer to another image: its view names it, its next start runs another version, asleep it is told nothing, and the person's page gives both images' whole references";
    const PINNED_BACK: &str = "`fragment operator pin` with the operator key's file pins it back, and the log holds the pin";
    let computers = s.runs("admin", &[Need::Computers]);
    // locally, the stub's two builds; hosted, its own image again (a
    // deployment's names are its config's)
    let mut first = String::new();
    if !computers {
        for label in [PINNED, "an image the deployment lacks is refused (400)", PINNED_BACK] {
            s.skip(label, "this deployment makes no computers");
        }
    } else {
        let made = api.signed(&ivy, "POST", "/api/computers", Some(&json!({})))?;
        first = made.body["image"].as_str().unwrap_or("").to_string();
        let other = if s.hosted() { first.clone() } else { "stub-next".to_string() };
        let r = pin(&operator, &other)?;
        let page = get(&operator, &format!("/people/{ivy_id}"))?;
        let next = page.body["references"]["next"].as_str().unwrap_or("").to_string();
        s.ok(
            PINNED,
            made.status == 200
                && r.status == 200
                && r.body["image"] == other.as_str()
                && (s.hosted() || r.body["latest"] != made.body["latest"])
                && r.body["notices"].as_array().is_none_or(|n| n.is_empty())
                && page.body["computer"]["image"] == other.as_str()
                && page.body["references"]["running"].is_null()
                && !next.is_empty()
                && r.body["latest"] == fragment_core::computer::version_of(&next).as_str(),
            json!({ "made": made.body, "pinned": r.body, "references": page.body["references"] }),
        );
        let unknown = pin(&operator, "no-such-image")?;
        s.ok("an image the deployment lacks is refused (400)", unknown.status == 400, &unknown);
    }

    // ---- orgs and billing's health
    let orgs = get(&operator, "/orgs")?;
    let listed = orgs.body["orgs"].as_array().into_iter().flatten().find(|o| o["id"] == org.as_str()).cloned().unwrap_or(Value::Null);
    s.ok("an operator lists orgs: each one's seats, admins and Stripe status", orgs.status == 200 && listed["comped_seats"].is_null() && listed["compedSeats"] == 1 && listed["admins"] == 1 && listed["status"].is_null(), &listed);
    let health = get(&operator, "/health")?;
    s.ok(
        "billing's health: orgs paying and seats, the queues, and nothing failing",
        health.status == 200 && health.body["seatsComped"].as_u64().is_some_and(|n| n >= 1) && health.body["failing"] == json!([]),
        &health,
    );

    // ---- a trial mailed
    let code = api.signed(&operator, "POST", "/api/admin/trials", Some(&json!({ "name": "Admin's", "days": 14, "capacity": 5 })))?;
    let code_id = code.body["id"].as_str().unwrap_or("").to_string();
    let to = format!("admin-trial-{}@example.com", &Keys::generate().pubkey_hex()[..8]);
    let sent = api.signed(&operator, "POST", &format!("/api/admin/trials/{code_id}/send"), Some(&json!({ "email": to })))?;
    if !s.hosted() {
        let mail = s.mail.sent_to(&to);
        s.ok(
            "an operator mails a trial: its days of the always-on seat (the one sold, a code naming no kind), its code, and where to start it, the welcome with its code",
            sent.status == 200
                && code.body["kind"] == "seat_always_on"
                && mail.len() == 1
                && mail[0].text.contains("14 days of a seat with an always-on computer")
                && mail[0].text.contains(code.body["code"].as_str().unwrap_or("?"))
                && mail[0].text.contains(&format!("/welcome?trial={}\n", code.body["code"].as_str().unwrap_or("?"))),
            format!("{sent} {mail:?}"),
        );
    }
    let ended = api.signed(&operator, "PATCH", &format!("/api/admin/trials/{code_id}"), Some(&json!({ "revision": 1, "active": false })))?;
    let not_sent = api.signed(&operator, "POST", &format!("/api/admin/trials/{code_id}/send"), Some(&json!({ "email": to })))?;
    s.ok("an ended code is mailed to no one (400)", ended.status == 200 && not_sent.status == 400, &not_sent);

    // ---- the log
    let grant = api.signed(&operator, "POST", &format!("/api/ledger/{ivy_id}/grant"), Some(&json!({ "id": "admin-log-1", "micros": 1_000_000, "by": api.identity(&operator)?, "why": "a thank-you" })))?;
    let log = get(&operator, "/log")?;
    let actions: Vec<String> = log.body["entries"].as_array().into_iter().flatten().filter_map(|e| e["action"].as_str().map(str::to_string)).collect();
    let target_of = |action: &str| log.body["entries"].as_array().into_iter().flatten().find(|e| e["action"] == action).map(|e| e["target"].clone()).unwrap_or(Value::Null);
    s.ok(
        "the log holds what operators did, newest first: the grant, the trial's end and mailing, its making, the comp",
        grant.status == 200
            && actions.iter().position(|a| a == "ledger-grant") < actions.iter().position(|a| a == "trial-change")
            && ["ledger-grant", "trial-change", "trial-send", "trial-new", "comp"].iter().all(|a| actions.iter().any(|x| x == a))
            && target_of("ledger-grant") == ivy_id.as_str()
            && target_of("trial-new") == code_id.as_str(),
        format!("{actions:?}"),
    );

    // ---- who reaches it
    let wiper = s.wiper.clone().unwrap_or_else(Keys::generate);
    let by_key = get(&wiper, "/health")?;
    s.ok("an operator key no person holds reaches it (no registry asked of it)", by_key.status == 200, &by_key);
    // the CLI, with that key's file
    let dir = s.dir("admin-operator");
    let file = dir.join("operator.key");
    std::fs::write(&file, format!("{}\n", wiper.secret_hex()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o600))?;
    }
    let home = s.dir("admin-cli");
    let path = file.to_string_lossy().to_string();
    let listed = s.cli_json(api, &home, &["operator", "people", "--q", &ivy_email, "--key-file", &path, "--json"]);
    s.ok(
        "`fragment operator people --q` with the operator key's file finds them too, their seat saying whether they let its computer sleep",
        listed.as_ref().is_ok_and(|v| v["people"].as_array().is_some_and(|p| p.iter().any(|p| p["npub"] == ivy_id.as_str() && p["seat"]["sleeps"] == false))),
        format!("{listed:?}"),
    );
    let made = s.cli_json(api, &home, &["operator", "trials", "--name", "From the CLI", "--days", "30", "--capacity", "1", "--key-file", &path, "--json"]);
    s.ok(
        "`fragment operator trials --name` makes a code of the always-on seat, the one sold, up to 30 days",
        made.as_ref().is_ok_and(|v| v["kind"] == "seat_always_on" && v["days"] == 30 && v["capacity"] == 1),
        format!("{made:?}"),
    );
    if computers {
        let back = s.cli_json(api, &home, &["operator", "pin", &ivy_id, &first, "--key-file", &path, "--json"]);
        let log = get(&operator, "/log")?;
        let pins: Vec<&Value> = log.body["entries"].as_array().into_iter().flatten().filter(|e| e["action"] == "pin" && e["target"] == ivy_id.as_str()).collect();
        s.ok(
            PINNED_BACK,
            back.as_ref().is_ok_and(|v| v["image"] == first.as_str()) && pins.len() == 2 && pins[0]["detail"] == first.as_str() && pins[0]["operator"] == fragment_core::npub::encode(wiper.pubkey_hex()).as_str(),
            json!({ "cli": format!("{back:?}"), "pins": pins }),
        );
    }
    if s.runs("admin", &[Need::Computers, Need::Levers]) {
        start_from_checks(s, api, &operator, &home, &path)?;
    } else {
        for label in START_FROM_CHECKS {
            s.skip(label, "this deployment makes no computers, or pulls no levers");
        }
    }
    let stranger = api.person()?;
    let refused = [
        get(&stranger, "/people")?,
        get(&stranger, "/health")?,
        api.signed(&stranger, "POST", "/api/admin/trials", Some(&json!({ "name": "x", "kind": "seat", "days": 1, "capacity": 1 })))?,
        pin(&stranger, "stub")?,
    ];
    let unsigned = api.unsigned("GET", "/api/admin/people", None)?;
    s.ok(
        "anyone else is refused (403), unsigned is 401",
        refused.iter().all(|r| r.status == 403) && unsigned.status == 401,
        json!([refused.iter().map(|r| r.status).collect::<Vec<_>>(), unsigned.status]),
    );

    // ---- broadcast notifications (`/api/admin/notifications`, `GET /api/notices`, read/dismiss)
    let ann_before_guest = api.person()?;
    let ann_created = api.signed(
        &operator,
        "POST",
        "/api/admin/notifications",
        Some(&json!({
            "title": "New connection: Linear",
            "text": "Connect Linear in Settings.",
            "audience": "seats",
            "level": "info",
            "quiet": true,
            "actionLabel": "Connections",
            "actionOpen": "/settings#settings-connections",
        })),
    )?;
    let ann_id = ann_created.body["id"].as_str().unwrap_or("").to_string();
    let ann_notice_id = format!("announce:{ann_id}");
    let ann_list = get(&operator, "/notifications")?;
    // the shell's read, and a client's that asks nothing more (iOS's): one
    // answer, the quiet broadcast in both (`?inbox=1` gated it until 2026-12-08)
    let ivy_notices = api.signed(&ivy, "GET", "/api/notices?field=1", None)?;
    let ivy_plain = api.signed(&ivy, "GET", "/api/notices", None)?;
    let ann_of = |r: &Reply| r.body["notices"].as_array().into_iter().flatten().find(|n| n["id"] == ann_notice_id.as_str()).cloned().unwrap_or(Value::Null);
    let ivy_hit = ann_of(&ivy_notices);
    let ivy_plain_hit = ann_of(&ivy_plain);
    let late_person = api.person()?;
    let late_notices = api.signed(&late_person, "GET", "/api/notices?field=1", None)?;
    let guest_seat = api.signed(&ann_before_guest, "GET", "/api/seat", None)?;
    let is_guest = guest_seat.body["guest"] == true;
    let guest_notices = api.signed(&ann_before_guest, "GET", "/api/notices?field=1", None)?;
    let guest_saw = guest_notices.body["notices"].as_array().into_iter().flatten().any(|n| n["id"] == ann_notice_id.as_str());
    // Also verify a guests-only broadcast is hidden from active seats (`ivy`).
    let guest_only = api.signed(
        &operator,
        "POST",
        "/api/admin/notifications",
        Some(&json!({ "title": "Upgrade to a seat", "audience": "guests", "level": "info", "quiet": true })),
    )?;
    let guest_only_id = guest_only.body["id"].as_str().unwrap_or("").to_string();
    let guest_only_notice_id = format!("announce:{guest_only_id}");
    let ivy_sees_guest_only = api.signed(&ivy, "GET", "/api/notices?field=1", None)?.body["notices"]
        .as_array()
        .into_iter()
        .flatten()
        .any(|n| n["id"] == guest_only_notice_id.as_str());
    if !guest_only_id.is_empty() {
        let _ = api.signed(&operator, "DELETE", &format!("/api/admin/notifications/{guest_only_id}"), None);
    }
    let expected_open = format!("{}/settings#settings-connections", api.base.trim_end_matches('/'));
    s.ok(
        "an operator publishes a quiet seats-only broadcast: listed, visible to existing seated users, the same to a client that asks with no parameter, absolute action URL, hidden from mismatched audiences and users who joined after",
        ann_created.status == 200
            && ann_list.status == 200
            && ann_list.body["announcements"].as_array().is_some_and(|a| a.iter().any(|x| x["id"] == ann_id.as_str()))
            && ivy_hit["quiet"] == true
            && ivy_hit["dismissible"] == true
            && !ivy_hit["read"].as_bool().unwrap_or(false)
            && ivy_hit["actions"][0]["open"] == expected_open.as_str()
            && ivy_plain.status == 200
            && ivy_plain_hit["quiet"] == true
            && ivy_plain_hit["id"] == ivy_hit["id"]
            && (guest_saw != is_guest)
            && !ivy_sees_guest_only
            && !late_notices.body["notices"].as_array().into_iter().flatten().any(|n| n["id"] == ann_notice_id.as_str()),
        json!({ "created": ann_created.body, "ivy": ivy_hit, "expected_open": expected_open, "plain": ivy_plain_hit, "is_guest": is_guest, "guest_saw": guest_saw, "ivy_sees_guest_only": ivy_sees_guest_only, "late": late_notices.body }),
    );
    let read_r = api.signed(&ivy, "POST", "/api/notices/read", Some(&json!({ "ids": [ann_notice_id] })))?;
    let ivy_after_read = api.signed(&ivy, "GET", "/api/notices?field=1", None)?;
    let ivy_read_hit = ivy_after_read.body["notices"].as_array().into_iter().flatten().find(|n| n["id"] == ann_notice_id.as_str()).cloned().unwrap_or(Value::Null);
    let dismiss_r = api.signed(&ivy, "POST", "/api/notices/dismiss", Some(&json!({ "id": ann_notice_id })))?;
    let ivy_after_dismiss = api.signed(&ivy, "GET", "/api/notices?field=1", None)?;
    let retracted = api.signed(&operator, "DELETE", &format!("/api/admin/notifications/{ann_id}"), None)?;
    let cli_notify = s.cli_json(api, &home, &["operator", "notify", "--title", "Release Dec 4", "--changelog", "2026-12-04", "--key-file", &path, "--json"]);
    let cli_ann_id = cli_notify.as_ref().ok().and_then(|v| v["id"].as_str()).unwrap_or("").to_string();
    let cli_retract = if cli_ann_id.is_empty() { Ok(Value::Null) } else { s.cli_json(api, &home, &["operator", "unnotify", &cli_ann_id, "--key-file", &path, "--json"]) };
    s.ok(
        "marking read sets read:true, dismissing hides the broadcast for that user, retracting removes it, and CLI notify/unnotify work",
        read_r.status == 200
            && ivy_read_hit["read"] == true
            && dismiss_r.status == 200
            && !ivy_after_dismiss.body["notices"].as_array().into_iter().flatten().any(|n| n["id"] == ann_notice_id.as_str())
            && retracted.status == 200
            && !retracted.body["retractedAt"].is_null()
            && cli_notify.as_ref().is_ok_and(|v| v["actionOpen"] == "changelog#2026-12-04")
            && cli_retract.as_ref().is_ok_and(|v| !v["retractedAt"].is_null()),
        json!({ "read": ivy_read_hit, "dismiss": dismiss_r.status, "retracted": retracted.body, "cli": format!("{cli_notify:?} / {cli_retract:?}") }),
    );

    // ---- sign-in allowlist (`/api/admin/allowlist`)
    let guest_email = "allowlist-guest@e2e.test";
    let guest_unrestricted_session = api.sign_in(guest_email)?;
    let al_before = get(&operator, "/allowlist")?;
    let al_bad = api.signed(&operator, "POST", "/api/admin/allowlist", Some(&json!({ "email": "not-an-email" })))?;
    let al_added = api.signed(&operator, "POST", "/api/admin/allowlist", Some(&json!({ "email": "  Allowlist-Guest@E2E.Test ", "note": "demo" })))?;
    let al_listed = get(&operator, "/allowlist")?;
    let al_forbid = api.signed(&ivy, "GET", "/api/admin/allowlist", None)?;
    let al_removed = api.signed(&operator, "DELETE", &format!("/api/admin/allowlist?email={guest_email}"), None)?;
    let al_after = get(&operator, "/allowlist")?;
    let guest_still_signed_in = api.call(Call {
        method: "GET",
        url: format!("{}/api/identities/me", api.base),
        cookie: Some(format!("fragment_session={guest_unrestricted_session}")),
        extra: vec![("x-fragment-shell", "1".into()), ("sec-fetch-site", "same-origin".into())],
        ..Call::default()
    })?;
    s.ok(
        "operators can list, add (normalized), and remove sign-in allowlist guests without revoking sessions on unrestricted deployments, while invalid emails and non-operators are refused",
        al_before.status == 200
            && al_before.body["restricted"] == false
            && al_bad.status == 400
            && al_added.status == 200
            && al_added.body["email"] == guest_email
            && al_added.body["note"] == "demo"
            && al_listed.status == 200
            && al_listed.body["added"].as_array().into_iter().flatten().any(|e| e["email"] == guest_email)
            && al_forbid.status == 403
            && al_removed.status == 200
            && al_removed.body["removed"] == true
            && al_removed.body["sessionsRevoked"] == 0
            && guest_still_signed_in.status == 200
            && !al_after.body["added"].as_array().into_iter().flatten().any(|e| e["email"] == guest_email),
        json!({ "before": al_before.body, "bad": al_bad.status, "added": al_added.body, "listed": al_listed.body, "forbid": al_forbid.status, "removed": al_removed.body, "stillSignedIn": guest_still_signed_in.status, "after": al_after.body }),
    );

    // ---- its page, an operator's session's alone (shell.rs `admin_page`)
    let page = |path: &str, session: Option<&str>| api.call(Call { method: "GET", url: format!("{}{path}", api.base), cookie: session.map(|t| format!("fragment_session={t}")), ..Call::default() });
    let missing = page("/no-such-page", None)?;
    // the router's 404 names the path it has no route for
    let as_missing = |r: &Reply| r.status == 404 && r.header("content-type") == missing.header("content-type") && r.text == missing.text.replace("/no-such-page", "/admin");
    let stranger_session = api.sign_in(&Api::email_of(&stranger))?;
    let not_live = "0".repeat(64);
    let others = [page("/admin", None)?, page("/admin", Some(&stranger_session))?, page("/admin", Some(&not_live))?];
    s.ok(
        "to anyone but an operator, `/admin` is the 404 a path that is not there is, word for word: signed out, signed in, or with a session that is not live",
        missing.status == 404 && missing.text.contains("/no-such-page") && others.iter().all(as_missing),
        format!("{} / {missing}", others.iter().map(Reply::to_string).collect::<Vec<_>>().join(" / ")),
    );
    let theirs = page("/admin", Some(&op_session))?;
    s.ok(
        "an operator's session gets the page, never framed",
        theirs.status == 200
            && theirs.header("content-type").starts_with("text/html")
            && theirs.text.contains("<title>fragment admin</title>")
            && theirs.header("content-security-policy").contains("frame-ancestors 'none'")
            && theirs.header("x-frame-options") == "DENY",
        &theirs,
    );
    if s.runs("admin", &[Need::Node, Need::Fakes]) {
        allowlist_restricted(s, &operator)?;
    }
    Ok(())
}

/// Live enforcement of `FRAGMENT_ALLOWED_EMAILS`: configured emails sign in,
/// unlisted emails are refused (403) before creating an identity/session,
/// operator-added guests can sign in, and removing a guest revokes their
/// active session immediately and blocks future sign-ins.
fn allowlist_restricted(s: &mut Suite, operator: &Keys) -> Result<()> {
    s.stop()?;
    let checked = match s.start_allowlist() {
        Ok(restricted) => {
            let run = (|| -> Result<()> {
                let list = restricted.signed(operator, "GET", "/api/admin/allowlist", None)?;
                let team = restricted.workos_callback("team@e2e.test")?;
                let outsider_blocked = restricted.workos_callback("outsider@e2e.test")?;
                s.ok(
                    "FRAGMENT_ALLOWED_EMAILS lets configured emails sign in and refuses unlisted emails with 403",
                    list.status == 200
                        && list.body["restricted"] == true
                        && list.body["configured"] == json!(["team@e2e.test"])
                        && team.status == 302
                        && team.cookies().iter().any(|c| c.starts_with("fragment_session="))
                        && outsider_blocked.status == 403
                        && outsider_blocked.text.contains("not on this deployment"),
                    json!({ "list": list.body, "team": team.status, "outsider": outsider_blocked.status, "outsiderText": outsider_blocked.text }),
                );
                let added = restricted.signed(
                    operator,
                    "POST",
                    "/api/admin/allowlist",
                    Some(&json!({ "email": "outsider@e2e.test", "note": "guest demo" })),
                )?;
                let guest_in = restricted.workos_callback("outsider@e2e.test")?;
                let guest_session = guest_in
                    .cookies()
                    .into_iter()
                    .find_map(|c| c.strip_prefix("fragment_session=").map(str::to_string))
                    .unwrap_or_default();
                let me_before = restricted.call(Call {
                    method: "GET",
                    url: format!("{}/api/identities/me", restricted.base),
                    cookie: Some(format!("fragment_session={guest_session}")),
                    extra: vec![("x-fragment-shell", "1".into()), ("sec-fetch-site", "same-origin".into())],
                    ..Call::default()
                })?;
                // Approve a device key for the guest and mint+redeem a fragment
                // session so an existing device-key parent row is live before
                // guest removal.
                let guest_key = Keys::generate();
                restricted.approve(&guest_session, &guest_key)?;
                let guest_frag = s.named(&restricted, &guest_key, "allowlist-key")?;
                let guest_made = restricted.create_with(&guest_key, json!({ "name": guest_frag, "template": "brain", "visibility": "members" }))?;
                let mint_before = restricted.signed(&guest_key, "POST", &format!("/api/f/{guest_frag}/session"), Some(&json!({})))?;
                let redeem_before = if let Some(u) = mint_before.body["url"].as_str() {
                    Some(restricted.call(Call { method: "GET", url: u.to_string(), ..Call::default() })?)
                } else {
                    None
                };
                let removed = restricted.signed(operator, "DELETE", "/api/admin/allowlist?email=outsider@e2e.test", None)?;
                let me_after = restricted.call(Call {
                    method: "GET",
                    url: format!("{}/api/identities/me", restricted.base),
                    cookie: Some(format!("fragment_session={guest_session}")),
                    extra: vec![("x-fragment-shell", "1".into()), ("sec-fetch-site", "same-origin".into())],
                    ..Call::default()
                })?;
                let guest_blocked_again = restricted.workos_callback("outsider@e2e.test")?;
                let readded = restricted.signed(
                    operator,
                    "POST",
                    "/api/admin/allowlist",
                    Some(&json!({ "email": "outsider@e2e.test", "note": "guest demo back" })),
                )?;
                let mint_after = restricted.signed(&guest_key, "POST", &format!("/api/f/{guest_frag}/session"), Some(&json!({})))?;
                let redeem_after = if let Some(u) = mint_after.body["url"].as_str() {
                    Some(restricted.call(Call { method: "GET", url: u.to_string(), ..Call::default() })?)
                } else {
                    None
                };
                let redeemed_ok = |r: &Option<Reply>| {
                    r.as_ref().is_some_and(|rep| rep.status == 302 && rep.cookies().iter().any(|c| c.starts_with("fragment_site=")))
                };
                s.ok(
                    "adding a guest lets them sign in, removing them immediately revokes their browser session and blocks re-login, and an existing approved device key still redeems after removal and re-addition",
                    added.status == 200
                        && guest_in.status == 302
                        && !guest_session.is_empty()
                        && me_before.status == 200
                        && guest_made.status == 200
                        && mint_before.status == 200
                        && redeemed_ok(&redeem_before)
                        && removed.status == 200
                        && removed.body["removed"] == true
                        && removed.body["sessionsRevoked"].as_u64().unwrap_or(0) >= 1
                        && me_after.status == 401
                        && guest_blocked_again.status == 403
                        && readded.status == 200
                        && mint_after.status == 200
                        && redeemed_ok(&redeem_after),
                    json!({
                        "added": added.body,
                        "guestIn": guest_in.status,
                        "meBefore": me_before.status,
                        "guestMade": guest_made.status,
                        "mintBefore": mint_before.status,
                        "redeemBefore": redeem_before.as_ref().map(|r| r.status),
                        "removed": removed.body,
                        "meAfter": me_after.status,
                        "blockedAgain": guest_blocked_again.status,
                        "readded": readded.body,
                        "mintAfter": mint_after.status,
                        "redeemAfter": redeem_after.as_ref().map(|r| r.status),
                    }),
                );
                Ok(())
            })();
            s.stop()?;
            run
        }
        Err(e) => Err(e.context("starting the node with FRAGMENT_ALLOWED_EMAILS")),
    };
    let _ = s.start(false)?;
    checked
}

const START_FROM_CHECKS: [&str; 7] = [
    "an operator's start from a save is refused while its computer runs (409)",
    "a computer whose starts keep failing, not for room (the lever's fail-starts), fails each start, a strike each, and won't wake",
    "an operator starts it from the older save it keeps: asleep, its strikes counted anew, its newer save set aside, and its owner told nothing more of a computer that won't wake",
    "a save it does not keep, or a body naming anything else, is refused (400); anyone else, 403",
    "`fragment operator start-from` with the operator key's file, again, changes nothing (its time set aside kept), and the log holds both, with the save set aside",
    "its owner's export copies the save its next start restores and, beside it, the one set aside, each record as stored",
    "its next wake comes up from the save chosen, a rollback, and its owner is told where it went back to",
];

/// A computer that won't wake, started again from an older save by an
/// operator (`POST /api/admin/people/{npub}/computer/start-from`;
/// docs/computers.md, "Saves and what a wake restores"): the lever's
/// `fail-starts` fails its starts, a strike each, so it ends `wont_wake`
/// (a save too big for its disk falls back by itself: `computer-room`,
/// computers.rs); the choice sets the newer
/// save aside (kept, exported, never restored), and the next wake comes up
/// from the save chosen. Valid, invalid (running, a save not kept, a field
/// it does not know, anyone else), replay (the CLI's same choice).
fn start_from_checks(s: &mut Suite, api: &Api, operator: &Keys, home: &Path, key_file: &str) -> Result<()> {
    const WAKE: Duration = Duration::from_secs(90);
    let una = api.person()?;
    let una_id = api.identity(&una)?;
    let made = api.signed(&una, "POST", "/api/computers", Some(&json!({})))?;
    let id = made.body["computer"].as_str().unwrap_or("").to_string();
    let view = || api.signed(&una, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let choose = |keys: &Keys, body: Value| api.signed(keys, "POST", &format!("/api/admin/people/{una_id}/computer/start-from"), Some(&body));
    let wake = || api.signed(&una, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let awake = |s: &Suite| s.eventually(WAKE, || view()["phase"] == "awake");
    let asleep = |s: &Suite| {
        std::thread::sleep(QUEUE_DRAIN);
        s.eventually(WAKE, || api.signed(&una, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({}))).is_ok_and(|r| r.body["phase"] == "asleep"))
    };
    // two lives, each saved as it slept: save 1, and save 2 of the life
    // that came up from it
    let _ = wake();
    let up = made.status == 200 && awake(s);
    let running = choose(operator, json!({ "save": 1 }))?;
    s.ok(START_FROM_CHECKS[0], up && running.status == 409, &running);
    let mut saved = asleep(s);
    let _ = wake();
    saved &= awake(s) && view()["restored"]["save"].is_string() && asleep(s);
    let saves = lever(api, &id, "saves")?.body["saves"].clone();
    let (newest, older) = (saves[0].clone(), saves[1].clone());
    anyhow::ensure!(saved && newest["number"] == 2 && older["number"] == 1, "two saves, 2 of the life that came up from 1: {saves}");
    // its starts keep failing (not for room, which falls back by itself)
    let failing = lever_with(api, &id, json!({ "op": "fail-starts", "times": fragment_core::computer::STARTS_FAILED_MAX }))?;
    let _ = wake();
    let mut gave_up = Value::Null;
    let stuck = s.eventually(Duration::from_secs(180), || {
        gave_up = view();
        gave_up["phase"] == "wont_wake"
    });
    let why = notice(&gave_up, "wont_wake")["why"].as_str().unwrap_or("").to_string();
    s.ok(START_FROM_CHECKS[1], failing.status == 200 && stuck && why.contains("the test lever"), &gave_up);
    // the operator chooses save 1
    let chosen = choose(operator, json!({ "save": 1 }))?;
    let levered = lever(api, &id, "saves")?.body;
    let set_aside = chosen.body["saves"][0]["setAside"].clone();
    s.ok(
        START_FROM_CHECKS[2],
        chosen.status == 200
            && chosen.body["phase"] == "asleep"
            && notice(&chosen.body, "wont_wake").is_null()
            && levered["failures"] == 0
            && chosen.body["saves"][0]["number"] == 2
            && set_aside.is_i64()
            && chosen.body["saves"][1]["number"] == 1
            && chosen.body["saves"][1].get("setAside").is_none(),
        json!({ "chosen": chosen.body, "failures": levered["failures"] }),
    );
    let not_kept = choose(operator, json!({ "save": 9 }))?;
    let unknown = choose(operator, json!({ "save": 1, "image": "stub" }))?;
    let stranger = api.person()?;
    let theirs = choose(&stranger, json!({ "save": 1 }))?;
    s.ok(START_FROM_CHECKS[3], not_kept.status == 400 && unknown.status == 400 && theirs.status == 403, format!("{not_kept} / {unknown} / {theirs}"));
    let again = s.cli_json(api, home, &["operator", "start-from", &una_id, "1", "--key-file", key_file, "--json"]);
    let log = api.signed(operator, "GET", "/api/admin/log", None)?;
    let logged: Vec<&Value> = log.body["entries"].as_array().into_iter().flatten().filter(|e| e["action"] == "start-from" && e["target"] == una_id.as_str()).collect();
    s.ok(
        START_FROM_CHECKS[4],
        again.as_ref().is_ok_and(|v| v["phase"] == "asleep" && v["saves"] == chosen.body["saves"]) && logged.len() == 2 && logged.iter().all(|e| e["detail"] == "save 1; set aside 2"),
        json!({ "cli": format!("{again:?}"), "logged": logged }),
    );
    // its owner's export: the newest save, the one set aside
    let exported = exported_save(s, api, &una, &id, &older, &newest)?;
    s.ok(START_FROM_CHECKS[5], exported["ok"] == true, &exported);
    // its next wake: from save 1, a rollback, told
    let _ = wake();
    let back = awake(s);
    let v = view();
    let told = notice(&v, "went_back");
    s.ok(
        START_FROM_CHECKS[6],
        back && v["restored"]["save"] == older["id"] && v["restored"]["rollback"] == true && told["pending"] == false && told["save"] == 1 && told["savedAt"] == older["atMs"],
        &v,
    );
    let _ = lever_with(api, &id, json!({ "op": "fail-starts", "times": 0 }));
    Ok(())
}

/// `keys`' export, made and read: whether its computer `id`'s save is
/// `save`, and the one set aside beside it `set_aside` (each as the `saves`
/// lever lists it), each of their records as stored (`{ok, export, save,
/// setAside, records}`).
pub(super) fn exported_save(s: &Suite, api: &Api, keys: &Keys, id: &str, save: &Value, set_aside: &Value) -> Result<Value> {
    let pressed = api.signed(keys, "POST", "/api/export", None)?;
    let mut export = Value::Null;
    let built = s.eventually(Duration::from_secs(120), || {
        export = api.signed(keys, "GET", "/api/export", None).map(|r| r.body["export"].clone()).unwrap_or(Value::Null);
        export["state"] != "building"
    });
    let download = api.signed(keys, "GET", &format!("/api/export/{}/download", export["id"].as_str().unwrap_or("")), None)?;
    let mut files = std::collections::BTreeMap::new();
    for entry in tar::Archive::new(download.bytes.as_slice()).entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().to_string();
        let mut bytes = vec![];
        entry.read_to_end(&mut bytes)?;
        files.insert(path, bytes);
    }
    let root = fragment_core::export::ROOT;
    let hex = id.strip_prefix("computer:").unwrap_or("");
    let meta: Value = files.get(&format!("{root}/computers/{hex}/meta.json")).and_then(|b| serde_json::from_slice(b).ok()).unwrap_or(Value::Null);
    let stored = |s: &Value, path: fn(&str, &str) -> String| {
        let records = s["records"].as_array().cloned().unwrap_or_default();
        !records.is_empty() && records.iter().all(|r| files.get(&path(id, r["dir"].as_str().unwrap_or("/data"))).is_some_and(|b| fragment_core::blob::sha256_hex(b) == r["sha256"].as_str().unwrap_or("-")))
    };
    let both = stored(save, fragment_core::export::save_path) && stored(set_aside, fragment_core::export::set_aside_path);
    let ok = pressed.status == 200 && built && export["state"] == "ready" && meta["save"]["id"] == save["id"] && meta["setAside"]["id"] == set_aside["id"] && both;
    Ok(json!({ "ok": ok, "export": export, "save": meta["save"], "setAside": meta["setAside"], "stored": both }))
}

/// The admin's page (`/admin`) in Chrome, with an operator's own session:
/// a person who holds a key the deployment lists (decision 59). It lists
/// people and comps a seat, makes a trial code, shows the orgs, billing's
/// health and the log; to anyone else `/admin` is a 404, and nothing of it.
pub fn admin_page(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("admin-page", &[Need::Chrome, Need::Deployment]) {
        return Ok(());
    }
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the admin's page (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let wait = std::time::Duration::from_secs(15);
    // the operator: a person who holds the deployment's operator key
    let session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&session, &s.operator);
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    // the glance first, its default tab: a person whose computer the logs
    // say is awake and won't wake (lines planted in the fake, a local run's)
    let glancer = api.person()?;
    let glancer_id = api.identity(&glancer)?;
    let glancer_email = Api::email_of(&glancer);
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;
    if !s.hosted() {
        let computer = fragment_core::computer::default_computer_of(&glancer_id);
        let script = crate::OBSERVABILITY_SCRIPT;
        s.observability.log(now - 30_000, json!({ "$workers.scriptName": script, "computer": computer, "phase": { "phase": "awake" } }));
        s.observability.log(now - 20_000, json!({ "$workers.scriptName": script, "computer": computer, "phase": { "phase": "failed" } }));
        s.observability.log(now - 10_000, json!({ "$workers.scriptName": script, "computer": computer, "event": { "event": "save_failed", "generation": 1, "seq": 1, "why": "backup '/data': No space left on device (os error 28)" } }));
    }
    let page = b.open(&format!("{}/admin", api.base))?;
    let tiles = b.until(&page, "document.querySelectorAll('#tiles .tile').length === 4 && /Updated/.test(document.getElementById('glance-at').textContent)", wait);
    let shown = b.eval(&page, "[...document.querySelectorAll('#tiles .tile')].map(t => t.querySelector('.label').textContent + ': ' + t.querySelector('.big').textContent)")?;
    let me = b.eval(&page, "document.getElementById('me').textContent")?;
    s.ok("an operator's session opens the admin's page on its glance: four tiles, and says who they are", tiles && me == "operator@e2e.test", &shown);
    // the glance as an operator sees it, for review (`dir` clears it: once)
    let shots = s.dir("admin-page");
    let _ = b.screenshot(&page, &shots.join("glance.png"));
    if !s.hosted() {
        let day = b.eval(&page, "(() => { const d = new Date(); d.setHours(0, 0, 0, 0); return d.getTime(); })()")?;
        let read = api.signed(&s.operator, "GET", &format!("/api/admin/glance?dayStart={day}"), None)?;
        let awake = read.body["logs"]["computersAwakeNow"].as_u64().unwrap_or(0);
        let rows = b.until(
            &page,
            &format!(
                "[...document.querySelectorAll('#trouble-rows tr')].some(r => r.textContent.includes({glancer_email:?}) && r.textContent.includes(\"won't wake\")) && [...document.querySelectorAll('#new-rows tr')].some(r => r.textContent.includes({glancer_email:?}) && r.textContent.endsWith('yes'))"
            ),
            wait,
        );
        let tile = |b: &mut crate::browser::Browser| b.eval(&page, "[...document.querySelectorAll('#tiles .tile')].find(t => t.querySelector('.label').textContent === 'Computers awake now').querySelector('.big').textContent");
        let before = tile(&mut b)?;
        s.ok(
            "its tiles are the glance's numbers, its trouble names the person whose computer won't wake, and its new people say whose computer came up",
            rows && before == json!(awake.to_string()),
            json!({ "page": shown, "glance": read.body["logs"] }),
        );
        let said = b.until(
            &page,
            &format!("[...document.querySelectorAll('#trouble-rows tr')].some(r => r.textContent.includes({glancer_email:?}) && r.textContent.includes('a save failed') && /^disk full · \\d{{4}}-\\d\\d-\\d\\d \\d\\d:\\d\\d · backup '\\/data': No space left on device \\(os error 28\\)$/.test(r.querySelector('.why')?.textContent))"),
            wait,
        );
        s.ok("its trouble says why a save failed: the kind's short label, when, and the reason its newest line gave", said, b.eval(&page, "document.getElementById('trouble-rows').innerText")?);
        // the glance says how old the logs' numbers are (a read is kept
        // two minutes: `fragment_core::glance::LOGS_FRESH_MS`)
        let aged = b.until(&page, "/^Updated .* · logs read just now; again each minute\\.$/.test(document.getElementById('glance-at').textContent)", wait);
        s.ok("it says when the logs' numbers were read", aged, b.eval(&page, "document.getElementById('glance-at').textContent")?);
        // the trouble rows as an operator sees them, wide and narrow, light
        // and dark, for review
        for scheme in ["light", "dark"] {
            b.color_scheme(&page, scheme)?;
            for (width, height, mobile) in [(1280, 900, false), (390, 844, true)] {
                b.viewport(&page, width, height, mobile)?;
                let _ = b.screenshot(&page, &shots.join(format!("glance-trouble-{width}-{scheme}.png")));
            }
        }
        b.color_scheme(&page, "light")?;
        b.viewport(&page, 1280, 900, false)?;
        // a computer awake since, and the glance read again within the two
        // minutes: the read kept, its numbers as they were, saying when
        s.observability.log(now, json!({ "$workers.scriptName": crate::OBSERVABILITY_SCRIPT, "computer": "computer:000000000000000000000a11", "phase": { "phase": "awake" } }));
        let asked = s.observability.asked().len();
        // cleared, so its line said again is this read's
        b.eval(&page, "document.getElementById('glance-at').textContent = ''")?;
        b.click(&page, "#tabs button[data-tab=glance]")?;
        let again = b.until(&page, "/^Updated .* · logs read (just now|a minute ago); again each minute\\.$/.test(document.getElementById('glance-at').textContent)", wait);
        s.ok(
            "read again within two minutes, the glance asks the logs nothing and shows the read it kept, saying when it was read: a computer awake since counts at the next read",
            again && tile(&mut b)? == before && s.observability.asked().len() == asked,
            json!({ "tile": tile(&mut b)?, "asked": s.observability.asked().len() - asked, "at": b.eval(&page, "document.getElementById('glance-at').textContent")? }),
        );
        b.eval(&page, &format!("[...document.querySelectorAll('#trouble-rows tr')].find(r => r.textContent.includes({glancer_email:?})).click()"))?;
        let opened = b.until(&page, &format!("!document.getElementById('people').hidden && !document.getElementById('person').hidden && document.getElementById('person').textContent.includes({glancer_email:?})"), wait);
        s.ok("a person in trouble opens their page", opened, b.eval(&page, "document.getElementById('person').textContent")?);
    }
    b.click(&page, "#tabs button[data-tab=people]")?;
    let listed = b.until(&page, "document.querySelectorAll('#people-rows tr').length > 0 && /people/.test(document.getElementById('status').textContent)", wait);
    s.ok("its People tab lists people", listed, b.eval(&page, "document.getElementById('status').textContent")?);

    let email = format!("admin-page-{}@e2e.test", &Keys::generate().pubkey_hex()[..10]);
    b.eval(&page, &format!("(() => {{ const f = document.getElementById('comp'); f.email.value = {email:?}; f.kind.value = 'seat_always_on'; f.requestSubmit(); }})()"))?;
    let comped = b.until(&page, &format!("document.getElementById('status').textContent.startsWith('comped: {email}')"), wait);
    s.ok("it comps a seat for an email", comped, b.eval(&page, "document.getElementById('status').textContent")?);
    b.eval(&page, "(() => { const f = document.getElementById('search'); f.q.value = 'operator@'; f.requestSubmit(); })()")?;
    let found = b.until(&page, "[...document.querySelectorAll('#people-rows tr')].length === 1 && document.querySelector('#people-rows tr').textContent.includes('operator@e2e.test')", wait);
    s.ok("it finds a person by the start of their email", found, b.eval(&page, "document.getElementById('people-rows').textContent")?);
    // an always-on seat's holder who lets its computer sleep: the list and
    // their page say so, why their computer is not always on
    let sleeper = api.person()?;
    let sleeper_email = Api::email_of(&sleeper);
    let r = api.signed(&s.operator, "POST", "/api/admin/seats", Some(&json!({ "email": sleeper_email, "kind": "seat_always_on" })))?;
    let chose = api.signed(&sleeper, "PUT", "/api/seat", Some(&json!({ "sleeps": true })))?;
    anyhow::ensure!(r.status == 200 && chose.status == 200, "an always-on seat, let sleep: {r} {chose}");
    b.eval(&page, &format!("(() => {{ const f = document.getElementById('search'); f.q.value = {sleeper_email:?}; f.requestSubmit(); }})()"))?;
    let listed = b.until(&page, "[...document.querySelectorAll('#people-rows tr')].length === 1 && document.querySelector('#people-rows tr').textContent.includes('always-on comped, lets it sleep')", wait);
    if listed {
        b.click(&page, "#people-rows tr")?;
    }
    let shown = listed && b.until(&page, "!document.getElementById('person').hidden && document.getElementById('person').textContent.includes('always-on comped, lets it sleep')", wait);
    s.ok("a seat whose holder lets its computer sleep says so, listed and on their page", shown, b.eval(&page, "[document.getElementById('people-rows').textContent, document.getElementById('person').textContent]")?);

    b.click(&page, "#tabs button[data-tab=trials]")?;
    b.eval(&page, "(() => { const f = document.getElementById('trial-new'); f.elements.name.value = 'From the page'; f.elements.days.value = '9'; f.requestSubmit(); })()")?;
    let made = b.until(&page, "document.getElementById('status').textContent.startsWith('made ') && [...document.querySelectorAll('#trial-rows tr')].some(r => r.textContent.includes('From the page') && r.textContent.includes('9 days, always-on'))", wait);
    s.ok("it makes a trial code of the always-on seat (no kind to choose), and lists it", made, b.eval(&page, "document.getElementById('status').textContent")?);

    b.click(&page, "#tabs button[data-tab=orgs]")?;
    let orgs = b.until(&page, &format!("[...document.querySelectorAll('#org-rows tr')].some(r => r.textContent.includes({email:?}))"), wait);
    s.ok("its orgs list holds the comp's new org of one", orgs, "");
    org_acts(s, api, &mut b, &page, &email, &shots)?;

    b.click(&page, "#tabs button[data-tab=notifications]")?;
    b.eval(
        &page,
        "(() => { const f = document.getElementById('notify-new'); f.elements.title.value = 'New Linear connector'; f.elements.text.value = 'Connect Linear in Settings.'; f.elements.preset.value = 'connections'; f.dispatchEvent(new Event('input', { bubbles: true })); })()",
    )?;
    let previewed = b.until(
        &page,
        "document.getElementById('notify-preview-inbox').textContent.includes('New Linear connector') && document.getElementById('notify-preview-inbox').textContent.includes('Connections')",
        wait,
    );
    if previewed {
        let _ = b.screenshot(&page, &shots.join("admin-notifications-preview.png"));
    }
    b.eval(&page, "document.getElementById('notify-new').requestSubmit()")?;
    let published = previewed
        && b.until(
            &page,
            "document.getElementById('status').textContent.startsWith('published ann_') && [...document.querySelectorAll('#notify-rows tr')].some(r => r.textContent.includes('New Linear connector') && r.textContent.includes('live'))",
            wait,
        );
    b.eval(&page, "window.confirm = () => true; [...document.querySelectorAll('#notify-rows tr')].find(r => r.textContent.includes('New Linear connector'))?.querySelector('button')?.click()")?;
    let retracted = published
        && b.until(
            &page,
            "document.getElementById('status').textContent.startsWith('retracted ann_') && [...document.querySelectorAll('#notify-rows tr')].some(r => r.textContent.includes('New Linear connector') && r.textContent.includes('retracted'))",
            wait,
        );
    s.ok("its Notifications tab previews, publishes, lists, and retracts a broadcast", retracted, b.eval(&page, "[document.getElementById('status').textContent, document.getElementById('notify-rows').textContent]")?);

    // End-to-end shell notifications inbox check in Chrome: first boot at phone width (390px)
    // to verify narrow layout startup without TDZ crash and collapsed-sidebar
    // toggle badge; then open the popover, verify clicking an unread item keeps
    // the popover open while marking read, click Billing to open #settings-billing,
    // and dismiss to empty state.
    let inbox_ann = api.signed(
        &s.operator,
        "POST",
        "/api/admin/notifications",
        Some(&json!({
            "title": "Billing check",
            "text": "Review your monthly included credit in Settings.",
            "audience": "all",
            "level": "warn",
            "quiet": true,
            "actionLabel": "Billing",
            "actionOpen": "/settings#settings-billing",
        })),
    )?;
    let inbox_ann_id = inbox_ann.body["id"].as_str().unwrap_or("").to_string();
    let phone_page = b.open("about:blank")?;
    b.viewport(&phone_page, 390, 844, true)?;
    b.navigate(&phone_page, &format!("{}/apps", api.base))?;
    let phone_ok = inbox_ann.status == 200
        && b.until(
            &phone_page,
            "!document.getElementById('layout')?.hidden && document.getElementById('layout').classList.contains('narrow') && !document.getElementById('notifications-toggle-badge')?.hidden && document.getElementById('notifications-toggle-badge').textContent.trim() === '1'",
            wait,
        );
    if phone_ok {
        let _ = b.screenshot(&phone_page, &shots.join("shell-phone-390-badge.png"));
    }
    s.ok(
        "the shell boots cleanly at phone width (390px) and mirrors unread count onto #toggle-left",
        phone_ok,
        b.eval(&phone_page, "[document.getElementById('layout')?.className, document.getElementById('notifications-toggle-badge')?.textContent, document.getElementById('notifications-toggle-badge')?.hidden]")?,
    );
    let shell_page = b.open(&format!("{}/apps", api.base))?;
    b.viewport(&shell_page, 1280, 900, false)?;
    let badged = inbox_ann.status == 200
        && b.until(
            &shell_page,
            "!document.getElementById('layout')?.hidden && !document.getElementById('notifications-badge')?.hidden && document.getElementById('notifications-badge').textContent.trim() === '1' && !document.getElementById('notifications-toggle-badge')?.hidden && document.getElementById('notifications-toggle-badge').textContent.trim() === '1'",
            wait,
        );
    if badged {
        let left_open = b.eval(&shell_page, "document.getElementById('layout').classList.contains('left-open')")?.as_bool().unwrap_or(false);
        if !left_open {
            b.click(&shell_page, "#toggle-left")?;
            let _ = b.until(&shell_page, "document.getElementById('layout').classList.contains('left-open')", wait);
        }
        b.click(&shell_page, "#notifications-button")?;
    }
    let popover_ok = badged
        && b.until(
            &shell_page,
            "!document.getElementById('notifications-popover').hidden && document.getElementById('notifications-popover').textContent.includes('Billing check')",
            wait,
        );
    if popover_ok {
        for scheme in ["dark", "light"] {
            let _ = b.color_scheme(&shell_page, scheme);
            let _ = b.eval(&shell_page, "document.fonts.ready.then(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))))");
            let _ = b.screenshot(&shell_page, &shots.join(format!("shell-inbox-popover-{scheme}.png")));
        }
        let _ = b.color_scheme(&shell_page, "dark");
    }
    // Click the unread item row itself: must mark read AND keep the popover open.
    let stayed_open_on_read = if popover_ok {
        b.click(&shell_page, "#notifications-popover .notif-item.unread .notif-title")?;
        b.until(
            &shell_page,
            "!document.getElementById('notifications-popover').hidden && document.getElementById('notifications-badge').hidden && !document.querySelector('#notifications-popover .notif-item.unread')",
            wait,
        )
    } else {
        false
    };
    if stayed_open_on_read {
        b.eval(
            &shell_page,
            "[...document.querySelectorAll('#notifications-popover .notif-action')].find(a => a.textContent.trim() === 'Billing')?.click()",
        )?;
    }
    let billing_opened = stayed_open_on_read
        && b.until(
            &shell_page,
            "document.getElementById('notifications-popover').hidden && document.getElementById('notifications-badge').hidden && !!document.getElementById('settings-billing')",
            wait,
        );
    if billing_opened {
        b.click(&shell_page, "#notifications-button")?;
        let _ = b.until(&shell_page, "!document.getElementById('notifications-popover').hidden && !!document.querySelector('#notifications-popover .notif-dismiss')", wait);
        b.click(&shell_page, "#notifications-popover .notif-dismiss")?;
    }
    let dismissed_ok = billing_opened
        && b.until(
            &shell_page,
            "document.getElementById('notifications-popover').textContent.includes('all caught up')",
            wait,
        );
    if !inbox_ann_id.is_empty() {
        let _ = api.signed(&s.operator, "DELETE", &format!("/api/admin/notifications/{inbox_ann_id}"), None);
    }
    s.ok(
        "the shell notifications inbox badges a broadcast, keeps the popover open when clicking unread to mark read, opens Settings at #settings-billing, and dismisses to empty state",
        dismissed_ok,
        b.eval(&shell_page, "[document.getElementById('notifications-badge')?.textContent, document.getElementById('notifications-badge')?.hidden, !!document.getElementById('settings-billing'), document.getElementById('notifications-popover')?.textContent]")?,
    );

    b.click(&page, "#tabs button[data-tab=health]")?;
    let health = b.until(&page, "document.querySelectorAll('#health-facts dt').length >= 8", wait);
    s.ok("it shows billing's health", health, "");
    b.click(&page, "#tabs button[data-tab=log]")?;
    let log = b.until(&page, &format!("[...document.querySelectorAll('#log-rows tr')].some(r => r.textContent.includes('comp') && r.textContent.includes({email:?}))"), wait);
    s.ok("its log holds the comp, by this operator", log, "");

    // anyone else
    let other = api.sign_in(&format!("admin-page-stranger-{}@e2e.test", crate::api::now_s()))?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &other)?;
    let theirs = b.open(&format!("{}/admin", api.base))?;
    let missing = b.until(&theirs, "document.readyState === 'complete' && !document.getElementById('status') && document.body.innerText.includes('no route /admin')", wait);
    s.ok("to anyone else it is the 404 of a path that is not there: nothing of the page", missing, b.eval(&theirs, "document.body.innerText")?);
    Ok(())
}

/// An org's own acts on the admin's page (docs/billing.md, "An org paid by
/// invoice", "An org's own credit"), each through the route the CLI uses:
/// the org of one `email`'s comp made is marked paid by invoice with its
/// prepaid seats, a seat is comped into it for someone in another org (an
/// offer: FIN-562), it is credited under a payment's id, its budget set
/// and its payer named, and the mark cleared (its seats stay). Each reads
/// back from the API as the page said.
fn org_acts(s: &mut Suite, api: &Api, b: &mut crate::browser::Browser, page: &crate::browser::Page, email: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(15);
    let status = |b: &mut crate::browser::Browser| b.eval(page, "document.getElementById('status').textContent");
    b.eval(page, &format!("[...document.querySelectorAll('#org-rows tr')].find(r => r.textContent.includes({email:?})).click()"))?;
    let opened = b.until(page, &format!("!document.getElementById('org').hidden && document.querySelector('#org h2')?.textContent === {email:?} && /paid by invoice/.test(document.getElementById('org').textContent)"), wait);
    let org = b.eval(page, "document.querySelector('#org dl dd').textContent")?.as_str().unwrap_or("").to_string();
    s.ok("an org opens with its id, whether it is paid by invoice, its credit, and its acts", opened && fragment_core::org::valid_org_id(&org), b.eval(page, "document.getElementById('org').innerText")?);
    // the form's own submit, as a press is (each form is the org view's, in order)
    let submit = |b: &mut crate::browser::Browser, n: usize, values: &[&str]| -> Result<()> {
        let values = serde_json::to_string(values)?;
        b.eval(page, &format!("(() => {{ const f = document.querySelectorAll('#org form')[{n}]; const v = {values}; [...f.elements].filter(e => e.tagName !== 'BUTTON').forEach((e, i) => {{ if (v[i] !== undefined) e.value = v[i]; }}); f.requestSubmit(); }})()"))?;
        Ok(())
    };
    submit(b, 0, &["3"])?;
    let marked = b.until(page, "/is paid by invoice, 3 prepaid seats/.test(document.getElementById('status').textContent) && /yes: 1 of 3 prepaid seats taken/.test(document.getElementById('org').textContent)", wait);
    let view = api.signed(&s.operator, "GET", &format!("/api/admin/orgs/{org}"), None)?;
    s.ok("it marks the org paid by invoice with 3 prepaid seats, and says so", marked && view.body["invoiced"]["seats"] == 3, json!([status(b)?, view.body["invoiced"]]));
    // the org's view as an operator sees it, wide and narrow, light and dark
    for scheme in ["light", "dark"] {
        b.color_scheme(page, scheme)?;
        for (width, height, mobile) in [(1280, 900, false), (390, 844, true)] {
            b.viewport(page, width, height, mobile)?;
            b.eval(page, "document.getElementById('org').scrollIntoView()")?;
            let _ = b.screenshot(page, &shots.join(format!("org-invoiced-{width}-{scheme}.png")));
        }
    }
    b.color_scheme(page, "light")?;
    b.viewport(page, 1280, 900, false)?;
    // someone in another org: offered its seat, not moved
    let elsewhere = api.person()?;
    let theirs = api.signed(&s.operator, "POST", "/api/admin/seats", Some(&json!({ "email": Api::email_of(&elsewhere), "kind": "seat" })))?;
    anyhow::ensure!(theirs.status == 200, "a comp of their own: {theirs}");
    submit(b, 1, &[&Api::email_of(&elsewhere), "seat_always_on"])?;
    // mailed too, where the deployment sends mail
    let offered = b.until(page, &format!("/^comped: {} in {email}, offered: theirs once they accept it(, mailed)?$/.test(document.getElementById('status').textContent)", regex_text(&Api::email_of(&elsewhere))), wait);
    let seat = api.signed(&elsewhere, "GET", "/api/seat", None)?;
    s.ok(
        "it comps a seat into the org for someone in another org: offered it, they stay where they are",
        offered && seat.body["org"]["id"] == theirs.body["org"]["id"] && seat.body["offered"].as_array().into_iter().flatten().any(|o| o["org"]["id"] == org.as_str() && o["comped"] == true),
        json!([status(b)?, seat.body]),
    );
    // its seat history (docs/billing.md, "Seat history"), newest first: the
    // comp offered them, then the one that made the org, each by staff
    let rows = "[...document.querySelectorAll('#org h3 + table tbody tr')].map(t => [...t.cells].map(c => c.textContent))";
    let history = b.until(
        page,
        &format!(
            "(() => {{ const r = {rows}; return r.length === 2 && r.every(c => c[1] === 'offered' && c[3] === 'none → always-on comped, offered' && c[4].startsWith('staff, ')) && r[0][2] === {:?} && r[1][2] === {email:?}; }})()",
            Api::email_of(&elsewhere)
        ),
        wait,
    );
    s.ok("its seat history lists each change to its seats, newest first: whose, the seat as it was and became, and who made it", history, b.eval(page, rows)?);
    for scheme in ["light", "dark"] {
        b.color_scheme(page, scheme)?;
        for (width, height, mobile) in [(1280, 900, false), (390, 844, true)] {
            b.viewport(page, width, height, mobile)?;
            b.eval(page, "document.querySelector('#org h3').scrollIntoView()")?;
            let _ = b.screenshot(page, &shots.join(format!("org-seat-history-{width}-{scheme}.png")));
        }
    }
    b.color_scheme(page, "light")?;
    b.viewport(page, 1280, 900, false)?;
    let payment = format!("inv-{}", &Keys::generate().pubkey_hex()[..10]);
    submit(b, 2, &["12.50", "an invoice paid", &payment])?;
    let credited = b.until(page, &format!("document.getElementById('status').textContent === 'credited {email} $12.50' && /\\$12\\.50 left/.test(document.getElementById('org').textContent)"), wait);
    submit(b, 3, &["40"])?;
    let budgeted = b.until(page, &format!("document.getElementById('status').textContent === \"{email}'s budget is $40 a month\" && /of its \\$40\\.00 budget/.test(document.getElementById('org').textContent)"), wait);
    let ledger = api.signed(&s.operator, "GET", &format!("/api/admin/orgs/{org}/ledger"), None)?;
    s.ok(
        "it credits the org under the payment's id, and sets its budget: its ledger says so",
        credited && budgeted && ledger.body["balanceMicros"] == 12_500_000 && ledger.body["budgetMicros"] == 40_000_000,
        json!([status(b)?, ledger.body]),
    );
    // a person who signs in (the comp's email waits on its yes, no one's yet)
    let payer = Api::email_of(&elsewhere);
    submit(b, 4, &[&payer])?;
    let named = b.until(page, &format!("document.getElementById('status').textContent === \"{email}'s credit is invoiced to {payer}\""), wait);
    let content = api.signed(&s.operator, "GET", &format!("/api/admin/orgs/{org}/content"), None)?;
    let logged = |action: &str| content.body["log"].as_array().into_iter().flatten().filter(|e| e["action"] == action).count();
    s.ok(
        "it names who the org's credit is invoiced to; its governance log holds the mark, the grant, the budget and the payer, once each",
        named && logged("invoiced") == 1 && logged("ledger-grant") == 1 && logged("ledger-budget") == 1 && logged("payer-named") == 1,
        json!([status(b)?, content.body["log"]]),
    );
    b.eval(page, "window.confirm = () => true")?;
    b.eval(page, "[...document.querySelectorAll('#org button')].find(x => x.textContent === 'Clear the mark').click()")?;
    let cleared = b.until(page, &format!("document.getElementById('status').textContent === \"{email} is no longer paid by invoice: its seats stay; its admins can't add more\" && /paid by invoiceno/.test(document.querySelector('#org dl').textContent)"), wait);
    let view = api.signed(&s.operator, "GET", &format!("/api/admin/orgs/{org}"), None)?;
    let seats = view.body["members"].as_array().map_or(0, |m| m.iter().filter(|m| m["seat"].is_string()).count());
    s.ok("it clears the mark, saying its seats stay: the org's seat and the offer are there still", cleared && view.body["invoiced"].is_null() && seats == 2, json!([status(b)?, view.body]));
    Ok(())
}

/// `text`, matched as itself in a JavaScript regular expression.
fn regex_text(text: &str) -> String {
    text.chars().flat_map(|c| if ".+*?^$()[]{}|\\/".contains(c) { vec!['\\', c] } else { vec![c] }).collect()
}

/// The operators' glance (`GET /api/admin/glance`), the admin Worker's:
/// the registry's people, and the logs' numbers from lines planted in the
/// Workers Observability fake (a local run's), kept a short while and
/// answered with when they were read; an operator's alone. Valid, replay
/// (read again within the while: nothing asked, the same read and its
/// time), invalid (another caller, a day that is not today), and the
/// logs' read failing (the registry's numbers stay). Each case after the
/// first names a day of its own (a millisecond apart), which no kept read
/// answers. Hosted, it answers its shape.
fn glance(s: &mut Suite, api: &Api, operator: &Keys, ivy: &Keys, ivy_id: &str, ivy_email: &str) -> Result<()> {
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;
    let day = now - 3_600_000;
    let ask = |keys: &Keys, day: i64| api.signed(keys, "GET", &format!("/api/admin/glance?dayStart={day}"), None);
    if s.hosted() {
        let r = ask(operator, day)?;
        s.ok("the glance answers an operator: the registry's people, and the logs' numbers or why not", r.status == 200 && r.body["signups"]["total"].as_u64().is_some() && r.body["logs"]["state"].is_string(), &r);
        return Ok(());
    }
    let theirs = fragment_core::computer::default_computer_of(ivy_id);
    let stranger = "computer:00000000000000000000beef".to_string();
    let saver = "computer:0000000000000000000005a7".to_string();
    // the node's Worker's lines, and another deployment's in the same
    // account (a branch's), which name the same person's computer (a hash
    // of them) and are never counted
    let of = |script: &str, mut line: Value| {
        line["$workers.scriptName"] = json!(script);
        line
    };
    let (ours, foreign) = (crate::OBSERVABILITY_SCRIPT, "fragment-elsewhere");
    s.observability.log(now - 60_000, of(ours, json!({ "computer": theirs, "event": { "event": "alarm" }, "phase": { "phase": "awake" } })));
    s.observability.log(now - 2 * 3_600_000, of(ours, json!({ "computer": stranger, "phase": { "phase": "awake" } })));
    for ago in [10_000, 20_000] {
        s.observability.log(now - ago, of(ours, json!({ "computer": theirs, "phase": { "phase": "failed", "why": "its container kept stopping" } })));
    }
    s.observability.log(now - 30_000, of(ours, json!({ "computer": stranger, "disk": { "total": 20_000_000_000_u64, "free": 1_000_000_000_u64, "room": 731_564_544_u64 }, "generation": 3 })));
    // its saves failed twice: the newest says why, naming a person's file
    // (its phase left out of the lines, so it counts as awake nowhere)
    let failed = |seq: u64, why: &str| json!({ "computer": saver, "event": { "event": "save_failed", "generation": 2, "seq": seq, "why": why } });
    s.observability.log(now - 40_000, of(ours, failed(1, "its container is not running")));
    s.observability.log(now - 15_000, of(ours, failed(2, "backup '/data': open /data/home/Tax Return.pdf: Permission denied (os error 13)")));
    s.observability.log(now - 5_000, of(foreign, json!({ "computer": "computer:0000000000000000000f0e1d", "phase": { "phase": "awake" } })));
    s.observability.log(now - 5_000, of(foreign, json!({ "computer": theirs, "phase": { "phase": "failed" } })));
    s.observability.log(now - 5_000, of(foreign, json!({ "computer": theirs, "event": { "event": "save_failed", "why": "another deployment's" } })));
    s.observability.log(now - 1_000, of(foreign, json!({ "computer": saver, "event": { "event": "save_failed", "why": "another deployment's" } })));
    let asked_at = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH)?.as_millis() as i64;
    let r = ask(operator, day)?;
    let b = &r.body;
    let listed = b["newPeople"].as_array().into_iter().flatten().find(|p| p["npub"] == ivy_id).cloned().unwrap_or(Value::Null);
    s.ok(
        "an operator's glance: signups in the last hour, today and the week, and the newest people, each with their email, seat, and computer, which the logs say came up",
        r.status == 200
            && b["signups"]["hour"].as_u64() >= Some(1)
            && b["signups"]["today"].as_u64() >= Some(1)
            && b["signups"]["total"].as_u64() >= b["signups"]["week"].as_u64()
            && listed["email"] == ivy_email
            && listed["seat"]["comped"] == true
            && listed["computer"] == theirs.as_str()
            && listed["computerUp"] == true,
        b,
    );
    let read = &b["logs"];
    let trouble = read["trouble"].as_array().cloned().unwrap_or_default();
    s.ok(
        "its logs' numbers, of this deployment's Worker's lines alone: computers awake now (a line in ten minutes), today and this week, and computers in trouble, each named with its person when it is one's, a failed save with why its newest did, a person's file left out (another deployment's lines about the same computers count for nothing)",
        read["state"] == "read"
            && read["computersAwakeNow"] == 1
            && read["computersAwakeToday"] == 1
            && read["computersAwakeWeek"] == 2
            && trouble.first() == Some(&json!({ "computer": theirs, "kind": "wont_wake", "lines": 2, "npub": ivy_id, "email": ivy_email }))
            && trouble.get(1) == Some(&json!({ "computer": saver, "kind": "saves_failing", "lines": 2, "npub": null, "email": null, "why": { "at": now - 15_000, "text": "backup …: Permission denied (os error 13)" } }))
            && trouble.get(2) == Some(&json!({ "computer": stranger, "kind": "disk_filling", "lines": 1, "npub": null, "email": null }))
            && trouble.len() == 3
            && read.get("whyUnread").is_none(),
        read,
    );
    let asked = s.observability.asked();
    let questions = fragment_core::glance::Question::ALL.len();
    s.ok(
        "its read asks one query a question, with the account's read-only key, each of this deployment's Worker, and says when it read them",
        asked.len() == questions
            && asked.iter().all(|q| q["queryId"] == fragment_core::glance::QUERY_ID && q["parameters"]["filters"][0]["value"] == crate::OBSERVABILITY_SCRIPT)
            && read["at"].as_i64().is_some_and(|at| (asked_at..=b["at"].as_i64().unwrap_or(0)).contains(&at))
            && read.get("whyKept").is_none(),
        json!({ "asked": asked.len(), "at": read["at"], "asked at": asked_at }),
    );
    // replay: within the while the read is kept, a load asks nothing and
    // answers the same read, with when it was read; the registry's numbers,
    // read every load, count a person who joined since
    api.person()?;
    let again = ask(operator, day)?;
    let total = |r: &Value| r["signups"]["total"].as_u64().unwrap_or(0);
    s.ok(
        "read again at once, the glance asks the logs nothing: the same numbers and trouble, read when they were, and the registry's read anew (a person who joined since counted)",
        again.status == 200 && s.observability.asked().len() == questions && again.body["logs"] == *read && again.body["at"].as_i64() >= b["at"].as_i64() && total(&again.body) == total(b) + 1,
        json!({ "asked": s.observability.asked().len(), "logs": again.body["logs"], "signups": [&b["signups"], &again.body["signups"]] }),
    );
    let person = ask(ivy, day)?;
    let tomorrow = ask(operator, now + 3_600_000)?;
    let stale = ask(operator, now - 2 * 24 * 3_600_000)?;
    // the integers' ends: refused, never an overflow past the bound
    let least = ask(operator, i64::MIN)?;
    let most = ask(operator, i64::MAX)?;
    s.ok(
        "anyone else's glance is refused (403), and a day that is not today is invalid (400), the integers' ends too",
        person.status == 403 && [&tomorrow, &stale, &least, &most].iter().all(|r| r.status == 400),
        json!([person.status, tomorrow.status, stale.status, least.status, most.status]),
    );
    // why saves failed is the lines themselves, which may run past the
    // cell's bound on an answer: its read failing alone takes nothing else
    s.observability.fail_next_events(400, "too many events to answer");
    let partial = ask(operator, day - 1)?;
    let logs = &partial.body["logs"];
    let rows = logs["trouble"].as_array().cloned().unwrap_or_default();
    s.ok(
        "when only why saves failed can't be read, the logs' numbers and trouble stand, no row says why, and the glance says why not",
        partial.status == 200
            && logs["state"] == "read"
            && logs["computersAwakeWeek"] == read["computersAwakeWeek"]
            && rows.iter().map(|t| (&t["computer"], &t["kind"])).eq(trouble.iter().map(|t| (&t["computer"], &t["kind"])))
            && rows.iter().all(|t| t.get("why").is_none())
            && logs["whyUnread"].as_str().is_some_and(|w| w.contains("SaveWhys") && w.contains("too many events to answer"))
            && s.observability.asked().len() == 2 * questions,
        logs,
    );
    s.observability.fail_next(403, "Authentication error");
    let before = s.observability.asked().len();
    let failed = ask(operator, day - 2)?;
    // the read stops at the refusal: the questions in flight then, and
    // no more (the fake records the refused one in none of them, so a read
    // that went on records the other eight)
    let asked = s.observability.asked().len() - before;
    s.ok(
        "when the logs refuse their key, the glance says why and keeps the registry's numbers; whether a computer came up is unknown; and the read stops at the refusal, never asking every question",
        failed.status == 200
            && failed.body["logs"]["state"] == "failed"
            && failed.body["logs"]["why"].as_str().is_some_and(|w| w.contains("Authentication error"))
            && failed.body["signups"] == again.body["signups"]
            && failed.body["newPeople"].as_array().into_iter().flatten().all(|p| p["computerUp"].is_null())
            && asked + 1 < questions,
        json!({ "asked": asked, "glance": failed.body }),
    );
    Ok(())
}
