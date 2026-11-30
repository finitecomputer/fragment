//! An org's seat history (docs/billing.md, "Seat history"; FIN-855): each
//! path that changes a seat writes exactly one entry in its org's
//! governance log, naming the seat, its person, the change and who made it
//! (an admin's add and removal, a staff comp, its kind and its end, an
//! offer accepted, a move between orgs, a Stripe lapse); the same step
//! again writes none; and the seats held on each day of the month are
//! worked out from the log alone.

use std::collections::BTreeSet;
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_core::ledger::{Month, DAY_MS};
use fragment_core::seat_log::{self, Detail, Entry};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::billing::{seat, subscription_of};
use crate::api::{now_ms, Api};
use crate::{Need, Suite};

/// How long a Checkout's seat may take to be held (Stripe's events).
const HELD: Duration = Duration::from_secs(20);
/// Pages of an org's log read at most: an e2e org's are few.
const PAGES_MAX: usize = 10;

fn email(i: &str) -> String {
    format!("seats-{i}-{}@e2e.test", &Keys::generate().pubkey_hex()[..10])
}

/// `org`'s seat entries, oldest first, every page of its log.
fn seat_log(s: &Suite, api: &Api, org: &str) -> Result<Vec<Value>> {
    let mut out = vec![];
    let mut before: Option<u64> = None;
    for _ in 0..PAGES_MAX {
        let q = before.map(|b| format!("?before={b}")).unwrap_or_default();
        let r = api.signed(&s.operator, "GET", &format!("/api/admin/orgs/{org}/content{q}"), None)?;
        anyhow::ensure!(r.status == 200, "{org}'s log: {r}");
        let log = r.body["log"].as_array().cloned().unwrap_or_default();
        out.extend(log.into_iter().filter(|e| e["action"].as_str().and_then(seat_log::Action::parse).is_some()));
        match r.body["next"].as_u64() {
            Some(n) => before = Some(n),
            None => {
                out.reverse();
                return Ok(out);
            }
        }
    }
    anyhow::bail!("{org}'s log is more than {PAGES_MAX} pages")
}

/// The entries after the first `n` (none: none).
fn after(log: &[Value], n: usize) -> &[Value] {
    log.get(n..).unwrap_or(&[])
}

/// The `n`th entry (none: null).
fn at(log: &[Value], n: usize) -> &Value {
    log.get(n).unwrap_or(&Value::Null)
}

/// Whether `entries` are one entry: `action` on `seat` by `by` (its
/// actor `actor`), its person `person`.
fn one(entries: &[Value], action: seat_log::Action, seat: &str, by: &str, actor: &str, person: Option<&str>) -> bool {
    let [e] = entries else { return false };
    e["action"] == action.as_str() && e["subject"] == seat && e["detail"]["by"] == by && e["actor"] == actor && e["detail"]["person"] == json!(person)
}

/// An org's seat entries read back as the rebuild takes them.
fn entries(log: &[Value]) -> Result<Vec<Entry>> {
    log.iter()
        .map(|e| {
            let detail: Detail = serde_json::from_value(e["detail"].clone()).context("a seat entry's detail")?;
            Ok(Entry { at: e["at"].as_i64().context("an entry's time")?, seat: e["subject"].as_str().context("an entry's seat")?.to_string(), detail })
        })
        .collect()
}

/// Whether the seats held on each day of this month, from `log` alone, are
/// `want` today and none on any other day (the section runs within a
/// second; now to the millisecond). A run that crossed midnight (UTC) since
/// its first entry is held to the month's seats alone. Answers the days
/// that held any.
fn held_today(log: &[Value], want: &BTreeSet<String>) -> Result<(bool, Value)> {
    let now = now_ms();
    let month = Month::of(now);
    let today = usize::try_from(now / DAY_MS - month.days().start)?;
    let first = log.first().and_then(|e| e["at"].as_i64()).context("an org's first entry")?;
    let by_day = seat_log::held_by_day(&entries(log)?, month, now);
    let held = match first / DAY_MS == now / DAY_MS {
        true => by_day.iter().enumerate().all(|(d, seats)| if d == today { seats == want } else { seats.is_empty() }),
        false => &by_day.iter().flatten().cloned().collect::<BTreeSet<_>>() == want,
    };
    let days: Vec<Value> = by_day.iter().enumerate().filter(|(_, seats)| !seats.is_empty()).map(|(d, seats)| json!({ "day": d + 1, "seats": seats })).collect();
    Ok((held, json!(days)))
}

pub fn seat_history(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section_using("seat-history", &[Need::Fakes], &[Need::Chrome]) {
        return Ok(());
    }
    let op_session = api.sign_in("operator@e2e.test")?;
    // the ledger section approves the operator's key when it runs first
    let _ = api.approve(&op_session, &s.operator);
    let operator = s.operator.clone();
    let op = api.identity(&operator)?;
    let comp = |body: Value| api.signed(&operator, "POST", "/api/admin/seats", Some(&body));

    // ---- a staff comp: one entry, the seat added and held
    let ada = api.person()?;
    let ada_id = api.identity(&ada)?;
    let r = comp(json!({ "email": Api::email_of(&ada), "kind": "seat_always_on" }))?;
    let org_a = r.body["org"]["id"].as_str().unwrap_or("").to_string();
    let ada_seat = r.body["seat"]["id"].as_str().unwrap_or("").to_string();
    let log = seat_log(s, api, &org_a)?;
    s.ok(
        "a staff comp writes one entry in its org's log: the seat added, its person, by staff, as it was (none) and as it became (held, comped)",
        r.status == 200
            && one(&log, seat_log::Action::Added, &ada_seat, "staff", &op, Some(&ada_id))
            && at(&log, 0)["detail"]["from"].is_null()
            && at(&log, 0)["detail"]["to"] == json!({ "person": ada_id, "kind": "seat_always_on", "comped": true, "good": true }),
        json!([r.body, log]),
    );
    let again = comp(json!({ "email": Api::email_of(&ada), "kind": "seat_always_on" }))?;
    let marked = api.signed(&operator, "PUT", &format!("/api/admin/orgs/{org_a}/invoiced"), Some(&json!({ "id": format!("seats-{}", &Keys::generate().pubkey_hex()[..12]), "invoiced": true })))?;
    let log = seat_log(s, api, &org_a)?;
    s.ok(
        "the same comp again, and the org marked invoiced (its seat a comp already), write none",
        again.status == 200 && again.body["created"] == false && marked.status == 200 && log.len() == 1,
        json!([again.status, marked.status, log]),
    );

    // ---- an admin's add (an offer), its accept, and its removal
    let bea_email = email("bea");
    let add = |who: &Keys, email: &str| api.signed(who, "POST", "/api/org/seats", Some(&json!({ "email": email, "kind": "seat_always_on" })));
    let r = add(&ada, &bea_email)?;
    let bea_seat = r.body["seat"]["id"].as_str().unwrap_or("").to_string();
    let log = seat_log(s, api, &org_a)?;
    s.ok(
        "an admin's add writes one entry: the seat offered (no one's yet: no person), by the admin, a comp (the org is invoiced)",
        r.status == 200 && one(after(&log, 1), seat_log::Action::Offered, &bea_seat, "admin", &ada_id, None) && at(&log, 1)["detail"]["to"]["comped"] == true,
        json!([r.body, log]),
    );
    let again = add(&ada, &bea_email)?;
    s.ok("the same add again writes none", again.status == 200 && again.body["created"] == false && seat_log(s, api, &org_a)?.len() == 2, &again);
    let bea = Keys::generate();
    let bea_session = api.sign_in(&bea_email)?;
    let bea_id = api.approve(&bea_session, &bea)?.body["id"].as_str().unwrap_or("").to_string();
    let accept = |who: &Keys, offer: &str| api.signed(who, "POST", &format!("/api/seat/offers/{offer}/accept"), Some(&json!({})));
    let r = accept(&bea, &bea_seat)?;
    let log = seat_log(s, api, &org_a)?;
    s.ok(
        "its accept writes one entry: the seat accepted, held by them, by them",
        r.status == 200 && one(after(&log, 2), seat_log::Action::Accepted, &bea_seat, "person", &bea_id, Some(&bea_id)) && at(&log, 2)["detail"]["from"]["person"].is_null(),
        json!([r.body, log]),
    );
    let again = accept(&bea, &bea_seat)?;
    s.ok("the same accept again writes none", again.status == 200 && seat_log(s, api, &org_a)?.len() == 3, &again);
    let remove = |seat: &str| api.signed(&ada, "DELETE", &format!("/api/org/seats/{seat}"), None);
    let r = remove(&bea_seat)?;
    let log = seat_log(s, api, &org_a)?;
    s.ok(
        "an admin's removal writes one entry: the seat removed, as it was (held by them) and as it became (none), by the admin",
        r.status == 200 && one(after(&log, 3), seat_log::Action::Removed, &bea_seat, "admin", &ada_id, Some(&bea_id)) && at(&log, 3)["detail"]["from"]["person"] == bea_id.as_str() && at(&log, 3)["detail"]["to"].is_null(),
        json!([r.body, log]),
    );
    let again = remove(&bea_seat)?;
    s.ok("the same removal again (404) writes none", again.status == 404 && seat_log(s, api, &org_a)?.len() == 4, &again);

    // ---- a move: someone holding a seat in A accepts a comp in B
    let cal_email = email("cal");
    let cal_seat = add(&ada, &cal_email)?.body["seat"]["id"].as_str().unwrap_or("").to_string();
    let cal = Keys::generate();
    let cal_session = api.sign_in(&cal_email)?;
    let cal_id = api.approve(&cal_session, &cal)?.body["id"].as_str().unwrap_or("").to_string();
    let held = accept(&cal, &cal_seat)?;
    let dee = api.person()?;
    let dee_id = api.identity(&dee)?;
    let r = comp(json!({ "email": Api::email_of(&dee), "kind": "seat_always_on" }))?;
    let org_b = r.body["org"]["id"].as_str().unwrap_or("").to_string();
    let dee_seat = r.body["seat"]["id"].as_str().unwrap_or("").to_string();
    let r = comp(json!({ "email": cal_email, "kind": "seat_always_on", "org": org_b }))?;
    let moving = r.body["seat"]["id"].as_str().unwrap_or("").to_string();
    let (a0, b0) = (seat_log(s, api, &org_a)?, seat_log(s, api, &org_b)?);
    s.ok(
        "a staff comp into another org for someone in one is offered them: one entry there, offered, by staff",
        held.status == 200 && a0.len() == 6 && one(after(&b0, 1), seat_log::Action::Offered, &moving, "staff", &op, None),
        json!([held.body, r.body, b0]),
    );
    let r = accept(&cal, &moving)?;
    let (a1, b1) = (seat_log(s, api, &org_a)?, seat_log(s, api, &org_b)?);
    s.ok(
        "its accept moves them: one entry in each org's log, their seat moved out of A (to B) and in to B (from A), by them",
        r.status == 200
            && r.body["seat"]["org"]["id"] == org_b.as_str()
            && one(after(&a1, 6), seat_log::Action::MovedOut, &cal_seat, "person", &cal_id, Some(&cal_id))
            && at(&a1, 6)["detail"]["org"] == org_b.as_str()
            && one(after(&b1, 2), seat_log::Action::MovedIn, &moving, "person", &cal_id, Some(&cal_id))
            && at(&b1, 2)["detail"]["org"] == org_a.as_str(),
        json!([r.body, a1, b1]),
    );
    let again = accept(&cal, &moving)?;
    s.ok(
        "the same accept again writes none in either",
        again.status == 200 && seat_log(s, api, &org_a)?.len() == 7 && seat_log(s, api, &org_b)?.len() == 3,
        &again,
    );

    // ---- staff change a comp's kind, and end it
    let kind = api.signed(&operator, "PATCH", &format!("/api/admin/seats/{dee_seat}"), Some(&json!({ "kind": "seat" })))?;
    let log = seat_log(s, api, &org_b)?;
    s.ok(
        "staff changing a comp's kind write one entry: its kind, from always-on to one that sleeps",
        kind.status == 200 && one(after(&log, 3), seat_log::Action::Kind, &dee_seat, "staff", &op, Some(&dee_id)) && at(&log, 3)["detail"]["to"]["kind"] == "seat",
        json!([kind.body, log]),
    );
    let end = api.signed(&operator, "DELETE", &format!("/api/admin/seats/{dee_seat}"), None)?;
    let log = seat_log(s, api, &org_b)?;
    s.ok("staff ending a comp write one entry: removed, by staff", end.status == 200 && one(after(&log, 4), seat_log::Action::Removed, &dee_seat, "staff", &op, Some(&dee_id)), json!([end.body, log]));

    // ---- a card's seat, and its lapse
    let eve = api.person()?;
    let eve_id = api.identity(&eve)?;
    let r = api.signed(&eve, "POST", "/api/billing/checkout", Some(&json!({ "kind": "seat_always_on" })))?;
    let session = r.body["session"].as_str().unwrap_or("").to_string();
    let asked = s.stripe.requests().into_iter().rev().find(|a| a.path == "/v1/checkout/sessions").context("a Checkout was asked for")?;
    let org_c = asked.form.get("metadata[fragment_org]").cloned().unwrap_or_default();
    s.stripe.complete(&session).map_err(anyhow::Error::msg)?;
    let paid = s.eventually(HELD, || seat(api, &eve)["seat"]["good"] == true);
    let back = api.signed(&eve, "POST", &format!("/api/billing/sessions/{session}"), Some(&json!({})))?;
    let log = seat_log(s, api, &org_c)?;
    let eve_seat = seat(api, &eve)["seat"]["id"].as_str().unwrap_or("").to_string();
    s.ok(
        "a Checkout paid writes one entry (its return again, none): the seat added, paid, held by its buyer, by them",
        paid && back.status == 200 && one(&log, seat_log::Action::Added, &eve_seat, "person", &eve_id, Some(&eve_id)) && at(&log, 0)["detail"]["to"]["comped"] == false,
        json!([back.body, log]),
    );
    let sub = subscription_of(s, &org_c).context("the org's subscription")?;
    s.stripe.set_status(&sub, "past_due").map_err(anyhow::Error::msg)?;
    let good = seat(api, &eve)["seat"]["good"] == true;
    s.ok("past due is still good: no entry", good && seat_log(s, api, &org_c)?.len() == 1, seat(api, &eve));
    s.stripe.set_status(&sub, "canceled").map_err(anyhow::Error::msg)?;
    let lapsed = s.eventually(HELD, || seat(api, &eve)["seat"]["good"] == false);
    let log = seat_log(s, api, &org_c)?;
    s.ok(
        "a Stripe lapse writes one entry: the seat lapsed (still theirs, not good), by Stripe",
        lapsed && one(after(&log, 1), seat_log::Action::Lapsed, &eve_seat, "stripe", "stripe", Some(&eve_id)) && at(&log, 1)["detail"]["to"]["good"] == false && at(&log, 1)["detail"]["from"]["good"] == true,
        json!(log),
    );
    let object = s.stripe.subscription_json(&sub).context("the subscription")?;
    let (body, sig) = s.stripe.signed_event("customer.subscription.deleted", object, None);
    let replayed = s.stripe.deliver_raw(&body, Some(&sig)).map_err(anyhow::Error::msg)?;
    s.ok("its event again writes none", replayed == 200 && seat_log(s, api, &org_c)?.len() == 2, replayed);

    // ---- an offer never accepted, and a content admin's view of the log
    let r = add(&ada, &email("fay"))?;
    let fay_seat = r.body["seat"]["id"].as_str().unwrap_or("").to_string();
    let log = seat_log(s, api, &org_a)?;
    s.ok("an offer no one accepts: one entry, offered", r.status == 200 && one(after(&log, 7), seat_log::Action::Offered, &fay_seat, "admin", &ada_id, None), json!(log));
    // a content admin (decision 69): an operator's recovery offer, accepted
    let recovery = json!({ "id": format!("seats-{}", &Keys::generate().pubkey_hex()[..12]), "email": Api::email_of(&ada) });
    let offered = api.signed(&operator, "POST", &format!("/api/admin/orgs/{org_a}/content-admin-offers"), Some(&recovery))?;
    let offer = offered.body["id"].as_str().unwrap_or("").to_string();
    let took = api.signed(&ada, "POST", &format!("/api/orgs/{org_a}/content-admin-offers/{offer}/accept"), Some(&json!({})))?;
    let theirs = api.signed(&ada, "GET", &format!("/api/orgs/{org_a}/content"), None)?;
    let actions: Vec<&str> = theirs.body["log"].as_array().into_iter().flatten().filter_map(|e| e["action"].as_str()).collect();
    s.ok(
        "a content admin's view of the org's log leaves its seat history out (billing's, decision 69): its own entries only; an operator's holds it",
        offered.status == 200 && took.status == 200 && theirs.status == 200 && !actions.is_empty() && actions.iter().all(|a| seat_log::Action::parse(a).is_none()) && seat_log(s, api, &org_a)?.len() == 8,
        json!([took.body, theirs.body["log"]]),
    );

    // ---- the month's seats held, from the log alone
    let (a, b, c) = (seat_log(s, api, &org_a)?, seat_log(s, api, &org_b)?, seat_log(s, api, &org_c)?);
    let set = |ids: &[&str]| ids.iter().map(|i| i.to_string()).collect::<BTreeSet<_>>();
    let (held_a, days_a) = held_today(&a, &set(&[&ada_seat, &bea_seat, &cal_seat]))?;
    let (held_b, days_b) = held_today(&b, &set(&[&dee_seat, &moving]))?;
    let (held_c, days_c) = held_today(&c, &set(&[&eve_seat]))?;
    s.ok(
        "the seats held on each day of this month are worked out from each org's log alone: today, every seat accepted or given (removed, moved out or lapsed since, too), no offer never accepted; no other day",
        held_a && held_b && held_c,
        json!({ "a": days_a, "b": days_b, "c": days_c }),
    );
    admin_view(s, api, &op_session, &Api::email_of(&ada), a.len())
}

/// The org `name`d's seat history on the operator's admin page, where the
/// run has Chrome: each of its `entries`, newest first, kept as screenshots
/// for review (wide and narrow, light and dark).
fn admin_view(s: &mut Suite, api: &Api, session: &str, name: &str, entries: usize) -> Result<()> {
    if !s.runs("seat-history", &[Need::Chrome]) {
        return Ok(());
    }
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the admin's page (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let wait = Duration::from_secs(15);
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    // on its orgs tab, not its glance: the glance's read of the logs is the
    // admin sections' to count, and is kept a minute once read
    let page = b.open(&format!("{}/admin#orgs", api.base))?;
    let ready = b.until(&page, "document.getElementById('me')?.textContent === 'operator@e2e.test' && !document.getElementById('orgs').hidden", wait);
    s.ok("the operator's admin page opens on its orgs", ready, b.eval(&page, "document.body.innerText.slice(0, 200)")?);
    // the orgs are listed a page at a time, by id: More until it is there
    let listed = b.until(
        &page,
        &format!("[...document.querySelectorAll('#org-rows tr')].some(r => r.textContent.includes({name:?})) || (document.getElementById('orgs-more').hidden || document.getElementById('orgs-more').click(), false)"),
        Duration::from_secs(60),
    );
    if listed {
        b.eval(&page, &format!("[...document.querySelectorAll('#org-rows tr')].find(r => r.textContent.includes({name:?})).click()"))?;
    }
    let rows = "[...document.querySelectorAll('#org h3 + table tbody tr')].map(t => t.cells[1].textContent)";
    let want = json!(["offered", "moved out to", "accepted", "offered", "removed", "accepted", "offered", "added"]);
    let shown = listed && entries == 8 && b.until(&page, &format!("JSON.stringify({rows}.map(c => c.replace(/ org-[0-9a-f]+$/, ''))) === {:?}", want.to_string()), wait);
    s.ok("the org's view in the admin's page lists its seat history, newest first, a change a row", shown, b.eval(&page, rows)?);
    let shots = s.dir("seat-history");
    for scheme in ["light", "dark"] {
        b.color_scheme(&page, scheme)?;
        for (width, height, mobile) in [(1280, 900, false), (390, 844, true)] {
            b.viewport(&page, width, height, mobile)?;
            b.eval(&page, "document.querySelector('#org h3')?.scrollIntoView()")?;
            let _ = b.screenshot(&page, &shots.join(format!("admin-seat-history-{width}-{scheme}.png")));
        }
    }
    Ok(())
}
