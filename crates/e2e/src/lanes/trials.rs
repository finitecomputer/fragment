//! Trials (docs/billing.md, "Trials"; decision 56), on the Stripe fake: an
//! operator makes a code; a person who never paid redeems it through a
//! Checkout that asks no card, with Stripe's trial of its days; its end
//! with no card cancels it, and they pay again with one; its places are
//! held by open Checkouts and subscriptions; one trial per person.
//! Operators list, raise, edit and end codes, compare-and-set. Valid,
//! invalid, replay.

use std::time::Duration;

use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::api::{Api, Socket};
use crate::{Need, Suite};

const PUSHED: Duration = Duration::from_secs(20);

/// The moves of a trial's end Stripe was asked for, on `sub`.
fn trial_moves(stripe: &fragment_fakes::stripe::Stripe, sub: &str) -> usize {
    let path = format!("/v1/subscriptions/{sub}");
    stripe.requests().iter().filter(|a| a.method == "POST" && a.path == path && a.form.contains_key("trial_end")).count()
}

fn seat(api: &Api, keys: &fragment_nip98::Keys) -> Value {
    api.signed(keys, "GET", "/api/seat", None).map(|r| r.body).unwrap_or(Value::Null)
}

pub fn trials(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("trials", &[Need::Fakes, Need::Deployment]) {
        return Ok(());
    }
    let op_session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op_session, &s.operator);
    let operator = s.operator.clone();
    let admin = |method: &str, path: &str, body: Option<&Value>| api.signed(&operator, method, &format!("/api/admin{path}"), body);

    // ---- an operator makes a code: a month of the one seat sold
    let r = admin("POST", "/trials", Some(&json!({ "name": "Launch month", "kind": "seat_always_on", "days": 30, "capacity": 2 })))?;
    let id = r.body["id"].as_str().unwrap_or("").to_string();
    let code = r.body["code"].as_str().unwrap_or("").to_string();
    s.ok(
        "an operator makes a trial code: 16 unambiguous characters in fours, its kind (the always-on seat), 30 days and its places",
        r.status == 200
            && code.len() == 19
            && fragment_core::org::trial_code(&code).is_some()
            && r.body["kind"] == "seat_always_on"
            && r.body["days"] == 30
            && r.body["capacity"] == 2
            && r.body["active"] == true
            && r.body["revision"] == 1
            && r.body["subscribed"] == 0,
        &r,
    );
    let stranger = api.person()?;
    let r = api.signed(&stranger, "POST", "/api/admin/trials", Some(&json!({ "name": "x", "days": 7, "capacity": 1 })))?;
    s.ok("someone who is no operator makes none (403)", r.status == 403, &r);
    let hundred = admin("POST", "/trials", Some(&json!({ "name": "Old seat", "kind": "seat", "days": 30, "capacity": 1 })))?;
    let listed = admin("GET", "/trials", None)?;
    s.ok(
        "a trial code of the $100 seat, no longer sold, is refused (400) and made nowhere",
        hundred.status == 400 && hundred.message().contains("not sold") && listed.body["codes"].as_array().is_some_and(|c| c.iter().all(|c| c["name"] != "Old seat")),
        &hundred,
    );

    // ---- a person redeems it, as typed
    let kim = api.person()?;
    let typed = code.to_lowercase().replace('-', " ");
    let r = api.signed(&kim, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": typed })))?;
    let session = r.body["session"].as_str().unwrap_or("").to_string();
    let asked = s.stripe.requests().into_iter().rev().find(|a| a.path == "/v1/checkout/sessions").context("a Checkout")?;
    let f = |k: &str| asked.form.get(k).cloned().unwrap_or_default();
    s.ok(
        "a code as typed (any case, spaces) opens a Checkout: Stripe's 30-day trial of one always-on seat, no card asked (its end with none cancels it), no discount on top, back to the welcome paid or canceled",
        r.status == 200
            && f("success_url").ends_with("/welcome?checkout={CHECKOUT_SESSION_ID}")
            && f("cancel_url").ends_with("/welcome?checkout=canceled")
            && f("subscription_data[trial_period_days]") == "30"
            && f("subscription_data[trial_settings][end_behavior][missing_payment_method]") == "cancel"
            && f("payment_method_collection") == "if_required"
            && f("line_items[0][quantity]") == "1"
            && !asked.form.contains_key("allow_promotion_codes")
            && f("metadata[fragment_kind]") == "seat_always_on"
            && f("metadata[fragment_trial]") == id,
        format!("{:?}", asked.form),
    );
    s.stripe.complete(&session).map_err(anyhow::Error::msg)?;
    let trialing = s.eventually(PUSHED, || seat(api, &kim)["seat"]["good"] == true);
    let mine = seat(api, &kim);
    let sub = s.stripe.requests().iter().rev().find_map(|a| a.path.strip_prefix("/v1/subscriptions/").map(str::to_string)).context("the trial's subscription")?;
    let items = s.stripe.subscription(&sub).map(|x| x.items.iter().map(|(_, k, q)| (k.clone(), *q)).collect::<Vec<_>>()).unwrap_or_default();
    s.ok(
        "through the fake's Checkout, with no card, they hold a good $200 always-on seat in its 30-day trial, which says when it ends, on the always-on price alone",
        trialing
            && mine["seat"]["kind"] == "seat_always_on"
            && mine["seat"]["trialEnds"].as_i64().is_some_and(|t| t > crate::api::now_s() + 29 * 86_400 && t <= crate::api::now_s() + 30 * 86_400)
            && items == vec![("fragment_seat_always_on_month".to_string(), 1)],
        json!({ "seat": mine, "items": format!("{items:?}") }),
    );
    // what they are told of their seat (FIN-458): a trial in its last three
    // days alone, in words true with a card or without, with Payment and
    // invoices for whoever pays for it (they do: their own org's)
    let told = |k: &fragment_nip98::Keys| api.signed(k, "GET", "/api/notices", None).map(|r| r.body["notices"].clone()).unwrap_or(Value::Null);
    let of = |notices: &Value, id: &str| notices.as_array().into_iter().flatten().find(|n| n["id"] == id).cloned();
    let early = told(&kim);
    // their pages watch: a trial's end that changes is told them
    let url = format!("{}/api/fragments/watch", api.base);
    let mut tab = Socket::connect(api, &url, Some(&kim), None, None).map(|(w, _)| w).and_then(|mut w| w.expect("hello").map(|_| w));
    let quiet = tab.as_mut().map(|w| (0..10).take_while(|_| w.next().is_ok()).count() < 10).unwrap_or(false);
    let end = crate::api::now_s() + 2 * 86_400;
    s.stripe.set_trial_end(&sub, end).map_err(anyhow::Error::msg)?;
    let near = s.eventually(PUSHED, || seat(api, &kim)["seat"]["trialEnds"] == json!(end));
    let changed = tab.as_mut().map(|w| w.next().unwrap_or_else(|e| json!(format!("{e:#}")))).unwrap_or_else(|e| json!(format!("{e:#}")));
    let notices = told(&kim);
    let ending = of(&notices, "seat-ends").unwrap_or_default();
    s.ok(
        "a trial is told in its last three days alone (its pages told when its end moves): \"Your trial ends on …\", true with a card or without, with Payment and invoices (Stripe's portal) for whoever pays",
        of(&early, "seat-ends").is_none()
            && near
            && quiet
            && changed == json!({ "type": "changed" })
            && ending["title"] == format!("Your trial ends on {}", fragment_core::notice::date(end * 1000))
            && ending["text"] == "Your seat continues with a card on file; without one it lapses then. Nothing of yours is deleted."
            && ending["level"] == "info"
            && ending["actions"] == json!([{ "label": "Payment and invoices", "post": "/api/billing/portal", "body": {} }]),
        json!({ "early": early, "notices": notices, "quiet": quiet, "changed": changed }),
    );

    // ---- an operator moves its end (FIN-898): a month more, on Stripe's subscription
    let kim_org = mine["seat"]["org"]["id"].as_str().unwrap_or("").to_string();
    let trial_at = format!("/orgs/{kim_org}/trial");
    let month = crate::api::now_s() + 32 * 86_400;
    let before = trial_moves(&s.stripe, &sub);
    let r = admin("PUT", &trial_at, Some(&json!({ "trialEnd": month })))?;
    let asked = s.stripe.requests().into_iter().rev().find(|a| a.form.contains_key("trial_end")).context("the trial's end, asked of Stripe")?;
    // the registry's copy is the webhook's to write, as any change of Stripe's
    let written = s.eventually(PUSHED, || seat(api, &kim)["seat"]["trialEnds"] == json!(month));
    let theirs = seat(api, &kim);
    let notices = told(&kim);
    let view = admin("GET", &format!("/orgs/{kim_org}"), None)?;
    s.ok(
        "an operator gives a running trial a month more: Stripe's subscription ends its trial then, charging nothing now; the answer says so, and once its webhook lands the org's view and its holder's seat do too, their trial no longer told as ending",
        r.status == 200
            && r.body["trialEnd"] == json!(month)
            && written
            && view.body["trialEnd"] == json!(month)
            && trial_moves(&s.stripe, &sub) == before + 1
            && asked.form.get("trial_end") == Some(&month.to_string())
            && asked.form.get("proration_behavior").map(String::as_str) == Some("none")
            && s.stripe.subscription(&sub).is_some_and(|x| x.status == "trialing" && x.trial_end == Some(month))
            && theirs["seat"]["trialEnds"] == json!(month)
            && of(&notices, "seat-ends").is_none(),
        json!({ "answer": r.body, "seat": theirs, "notices": notices, "view": view.body }),
    );
    let again = admin("PUT", &trial_at, Some(&json!({ "trialEnd": month })))?;
    s.ok("the same end again asks Stripe nothing and answers the org as it is (replay)", again.status == 200 && again.body["trialEnd"] == json!(month) && trial_moves(&s.stripe, &sub) == before + 1, &again.body);
    // a slip undone: back to the end it had, then the month again, each
    // asked of Stripe on a key of its own (the month's first key again
    // would be answered by Stripe's saved reply, and change nothing)
    let back = admin("PUT", &trial_at, Some(&json!({ "trialEnd": end })))?;
    let at_back = s.stripe.subscription(&sub).and_then(|x| x.trial_end);
    let forth = admin("PUT", &trial_at, Some(&json!({ "trialEnd": month })))?;
    s.ok(
        "an end moves back to the one it had (a way back), then to the month again, Stripe's subscription with it each time",
        back.status == 200 && back.body["trialEnd"] == json!(end) && at_back == Some(end) && forth.status == 200 && forth.body["trialEnd"] == json!(month) && s.stripe.subscription(&sub).is_some_and(|x| x.trial_end == Some(month)) && trial_moves(&s.stripe, &sub) == before + 3,
        json!([back.body, at_back, forth.body]),
    );
    let entries = admin("GET", "/log", None)?.body["entries"].as_array().cloned().unwrap_or_default();
    let logged: Vec<&Value> = entries.iter().filter(|x| x["action"] == "trial-end" && x["target"] == kim_org.as_str()).collect();
    s.ok(
        "every ask that passed its checks is in the operators' log, before Stripe was asked (so a move whose answer was lost is still someone's), the replay too",
        logged.len() == 4 && logged.iter().filter(|x| x["detail"].as_str().is_some_and(|d| d.contains("as it was already"))).count() == 1,
        json!(logged),
    );
    let refused = [
        ("an end in the past (400)", admin("PUT", &trial_at, Some(&json!({ "trialEnd": crate::api::now_s() - 60 })))?, 400),
        ("more than 90 days from now (400)", admin("PUT", &trial_at, Some(&json!({ "trialEnd": crate::api::now_s() + 91 * 86_400 })))?, 400),
        ("a body with more than the end (400)", admin("PUT", &trial_at, Some(&json!({ "trialEnd": month + 60, "days": 30 })))?, 400),
        ("an org there is none of (404)", admin("PUT", "/orgs/org-0123456789abcdef/trial", Some(&json!({ "trialEnd": month })))?, 404),
        ("from someone who is no operator (403)", api.signed(&stranger, "PUT", &format!("/api/admin{trial_at}"), Some(&json!({ "trialEnd": month + 60 })))?, 403),
    ];
    s.ok(
        "refused, and Stripe's subscription untouched: an end in the past, past the cap, a body with more, an org that isn't, or someone who is no operator",
        refused.iter().all(|(_, r, want)| r.status == *want) && trial_moves(&s.stripe, &sub) == before + 3 && s.stripe.subscription(&sub).is_some_and(|x| x.trial_end == Some(month)),
        json!(refused.iter().map(|(what, r, want)| json!([what, want, r.status, r.message()])).collect::<Vec<_>>()),
    );
    // a trial its payer canceled in the portal ends then however it moves,
    // and one in its last hour may be Stripe's to end now: both are left alone
    s.stripe.set_cancel_at_end(&sub, true).map_err(anyhow::Error::msg)?;
    let canceling = admin("PUT", &trial_at, Some(&json!({ "trialEnd": month + 86_400 })))?;
    s.stripe.set_cancel_at_end(&sub, false).map_err(anyhow::Error::msg)?;
    s.stripe.set_trial_end(&sub, crate::api::now_s() + 1_800).map_err(anyhow::Error::msg)?;
    let ending = admin("PUT", &trial_at, Some(&json!({ "trialEnd": month })))?;
    s.ok(
        "a trial set to cancel (400, its payer resumes it in the portal first) or ending within the hour (400) is not moved, and Stripe is asked nothing",
        canceling.status == 400 && canceling.message().contains("portal") && ending.status == 400 && ending.message().contains("within the hour") && trial_moves(&s.stripe, &sub) == before + 3,
        json!([canceling.status, canceling.message(), ending.status, ending.message()]),
    );

    // ---- its places: one bought, one held by an open Checkout, then none
    let lee = api.person()?;
    let held = api.signed(&lee, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    let again = api.signed(&lee, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    let max = api.person()?;
    let full = api.signed(&max, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    s.ok(
        "a second person's open Checkout holds the last place (they may open another); a third finds none (409)",
        held.status == 200 && again.status == 200 && full.status == 409 && full.message().contains("places"),
        json!([held.status, again.status, full.status, full.message()]),
    );
    let view = admin("GET", &format!("/trials/{id}"), None)?;
    s.ok(
        "an operator sees its uses: one subscribed (trialing), one open",
        view.status == 200 && view.body["subscribed"] == 1 && view.body["open"] == 1 && view.body["uses"].as_array().is_some_and(|u| u.iter().any(|u| u["status"] == "trialing")),
        &view,
    );
    let stale = admin("PATCH", &format!("/trials/{id}"), Some(&json!({ "revision": 0, "capacity": 3 })))?;
    let fewer = admin("PATCH", &format!("/trials/{id}"), Some(&json!({ "revision": 1, "capacity": 1 })))?;
    let raised = admin("PATCH", &format!("/trials/{id}"), Some(&json!({ "revision": 1, "capacity": 4 })))?;
    let now_room = api.signed(&max, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    s.ok(
        "a change on a stale revision is refused (409), places never fall below those taken (400, saying so); raised, there is room again",
        stale.status == 409
            && fewer.status == 400
            && fewer.message().contains("1 bought and 1 held")
            && raised.status == 200
            && raised.body["revision"] == 2
            && now_room.status == 200,
        json!([stale.status, fewer.status, fewer.message(), raised.body, now_room.status]),
    );
    let lowered = admin("PATCH", &format!("/trials/{id}"), Some(&json!({ "revision": 2, "capacity": 3 })))?;
    let ned = api.person()?;
    let none_left = api.signed(&ned, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    s.ok(
        "lowered to the places taken (one bought, two open), it keeps them and is full: a fourth finds none (409)",
        lowered.status == 200
            && lowered.body["capacity"] == 3
            && lowered.body["revision"] == 3
            && lowered.body["subscribed"] == 1
            && lowered.body["open"] == 2
            && none_left.status == 409,
        json!([lowered.body, none_left.status, none_left.message()]),
    );

    // ---- once a person; for those who never paid
    let mine_again = api.signed(&kim, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    s.ok("someone with a seat redeems none (409)", mine_again.status == 409, &mine_again);
    // its end with no card added: Stripe cancels it (`missing_payment_method: cancel`)
    s.stripe.set_status(&sub, "canceled").map_err(anyhow::Error::msg)?;
    let lapsed = s.eventually(PUSHED, || seat(api, &kim)["seat"]["good"] == false);
    let twice = api.signed(&kim, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    let hundred = api.signed(&kim, "POST", "/api/billing/checkout", Some(&json!({ "kind": "seat" })))?;
    let paid = api.signed(&kim, "POST", "/api/billing/checkout", Some(&json!({})))?;
    s.ok(
        "a trial ended with no card lapses its seat; a trial is once a person (409), but they may buy the seat sold (not a $100 one: 400)",
        lapsed && twice.status == 409 && hundred.status == 400 && hundred.message().contains("not sold") && paid.status == 200,
        json!([seat(api, &kim), twice.status, twice.message(), hundred.status, paid.status]),
    );
    let notices = told(&kim);
    let gone = of(&notices, "seat").unwrap_or_default();
    s.ok(
        "lapsed, they are told so in Settings' words, with Pay again (their org's admin, seats sold), whose answer names its Checkout to open; its trial is told as ending no more",
        gone["title"] == "Your seat lapsed"
            && gone["text"] == "Your agents are stopped. Nothing of yours is gone."
            && gone["level"] == "warn"
            && gone["actions"] == json!([{ "label": "Pay again", "post": "/api/billing/checkout", "body": {} }])
            && of(&notices, "seat-ends").is_none()
            && paid.body["url"].is_string()
            && paid.body["open"] == paid.body["url"],
        json!({ "notices": notices, "paid": paid.body }),
    );
    // ---- they pay again (Billing's Pay again), a card now, and keep the org they trialed in
    let org = mine["seat"]["org"]["id"].clone();
    let asked = s.stripe.requests().into_iter().rev().find(|a| a.path == "/v1/checkout/sessions").context("Pay again's Checkout")?;
    let f = |k: &str| asked.form.get(k).cloned().unwrap_or_default();
    let own = s.stripe.subscription(&sub).map(|x| x.customer).context("the trial's customer")?;
    s.stripe.complete(paid.body["session"].as_str().unwrap_or("")).map_err(anyhow::Error::msg)?;
    let again = s.eventually(PUSHED, || seat(api, &kim)["seat"]["good"] == true);
    let back = seat(api, &kim);
    s.ok(
        "paying again takes a card, no trial, on the trial's own customer, and its seat is good again in the org they trialed in, its trial over",
        f("payment_method_collection") == "always"
            && !asked.form.contains_key("subscription_data[trial_period_days]")
            && f("customer") == own
            && again
            && back["seat"]["org"]["id"] == org
            && back["seat"]["trialEnds"].is_null(),
        json!({ "seat": back, "form": format!("{:?}", asked.form) }),
    );
    let notices = told(&kim);
    s.ok("paid again, they are told nothing of their seat", of(&notices, "seat").is_none() && of(&notices, "seat-ends").is_none(), &notices);
    let paying = admin("PUT", &trial_at, Some(&json!({ "trialEnd": crate::api::now_s() + 86_400 })))?;
    let view = admin("GET", &format!("/orgs/{kim_org}"), None)?;
    s.ok(
        "an org that pays is in no trial: its end is moved no more (400, saying what it is), and operators see none",
        paying.status == 400 && paying.message().contains("active") && view.body.get("trialEnd").is_none(),
        json!([paying.status, paying.message(), view.body]),
    );

    // ---- codes that refuse
    let r = admin("POST", "/trials", Some(&json!({ "name": "Typed", "days": 30, "capacity": 5, "code": "fragment-launch" })))?;
    let typed_id = r.body["id"].as_str().unwrap_or("").to_string();
    let dup = admin("POST", "/trials", Some(&json!({ "name": "Dup", "days": 3, "capacity": 5, "code": "FRAGMENT LAUNCH" })))?;
    s.ok("an operator types a code; the same one again (any case) is refused (409)", r.status == 200 && r.body["code"] == "FRAG-MENT-LAUN-CH" && dup.status == 409, json!([r.body["code"], dup.status]));
    let off = admin("PATCH", &format!("/trials/{typed_id}"), Some(&json!({ "revision": 1, "active": false })))?;
    let nia = api.person()?;
    let ended = api.signed(&nia, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": "fragment-launch" })))?;
    let unknown = api.signed(&nia, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": "ZZZZ-ZZZZ-ZZZZ-ZZZZ" })))?;
    let wrong_kind = api.signed(&nia, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code, "kind": "seat" })))?;
    let hundred = api.signed(&nia, "POST", "/api/billing/checkout", Some(&json!({ "kind": "seat" })))?;
    s.ok(
        "an ended code (400), an unknown one (404), a code with the $100 seat (400), or the $100 seat alone (400, not sold) is refused, and no org is made for it",
        off.status == 200
            && ended.status == 400
            && unknown.status == 404
            && wrong_kind.status == 400
            && hundred.status == 400
            && hundred.message().contains("not sold")
            && seat(api, &nia)["org"].is_null(),
        json!([ended.status, unknown.status, wrong_kind.status, hundred.status, hundred.message(), seat(api, &nia)]),
    );
    let bad = [
        admin("POST", "/trials", Some(&json!({ "name": "x", "days": 31, "capacity": 1 })))?,
        admin("POST", "/trials", Some(&json!({ "name": "x", "days": 7, "capacity": 0 })))?,
        admin("POST", "/trials", Some(&json!({ "name": "", "days": 7, "capacity": 1 })))?,
        admin("POST", "/trials", Some(&json!({ "name": "x", "days": 7, "capacity": 1, "expiresAt": 1 })))?,
        admin("POST", "/trials", Some(&json!({ "name": "x", "days": 7, "capacity": 1, "code": "OOOO-IIII" })))?,
    ];
    s.ok(
        "a trial past 30 days, no places, no name, an expiry past, or a code outside the alphabet is refused (400)",
        bad.iter().all(|r| r.status == 400),
        json!(bad.iter().map(|r| r.status).collect::<Vec<_>>()),
    );
    let list = admin("GET", "/trials", None)?;
    s.ok(
        "an operator lists the codes, newest first",
        list.status == 200 && list.body["codes"][0]["id"] == typed_id.as_str() && list.body["codes"].as_array().is_some_and(|c| c.iter().any(|c| c["id"] == id.as_str())),
        &list,
    );

    // ---- a Checkout Stripe refuses gives back the place it held at once
    // (a code of one place): refused for one person, another's Checkout
    // takes the place; then that one's open Checkout keeps it, through a
    // retry of theirs Stripe refuses too, and a third finds none
    let r = admin("POST", "/trials", Some(&json!({ "name": "One place", "kind": "seat_always_on", "days": 7, "capacity": 1 })))?;
    let one = r.body["code"].as_str().unwrap_or("").to_string();
    let ora = api.person()?;
    let pip = api.person()?;
    let quo = api.person()?;
    let try_code = |who: &fragment_nip98::Keys| api.signed(who, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": one })));
    s.stripe.fail("POST", "/v1/checkout/sessions", true);
    let refused = try_code(&ora)?;
    s.stripe.fail("POST", "/v1/checkout/sessions", false);
    let taken = try_code(&pip)?;
    s.stripe.fail("POST", "/v1/checkout/sessions", true);
    let pip_again = try_code(&pip)?;
    s.stripe.fail("POST", "/v1/checkout/sessions", false);
    let full = try_code(&quo)?;
    let mine = try_code(&ora)?;
    let view = admin("GET", &format!("/trials/{}", r.body["id"].as_str().unwrap_or("")), None)?;
    s.ok(
        "a trial's Checkout Stripe refuses gives its place back at once: another person's Checkout with that code takes it; theirs, made, keeps it through a retry Stripe refuses, so others find none (409), the first person too",
        r.status == 200
            && refused.status >= 500
            && taken.status == 200
            && pip_again.status >= 500
            && full.status == 409
            && full.message().contains("places")
            && mine.status == 409
            && view.body["open"] == 1,
        json!({ "refused": refused.status, "taken": taken.status, "again": pip_again.status, "full": [full.status, full.message()], "mine": mine.status, "view": view.body }),
    );

    // ---- overlapping Checkouts of one person's place (#484's review),
    // Stripe slow (a 3 s wait on its Checkouts): A under way, then B; both
    // refused, the place goes once both have (another's Checkout takes
    // it); A refused while B was made meanwhile, it stays B's (another
    // finds none)
    let codes = [admin("POST", "/trials", Some(&json!({ "name": "Both fail", "kind": "seat_always_on", "days": 7, "capacity": 1 })))?, admin("POST", "/trials", Some(&json!({ "name": "One made", "kind": "seat_always_on", "days": 7, "capacity": 1 })))?];
    let code_of = |i: usize| codes[i].body["code"].as_str().unwrap_or("").to_string();
    let checkout = |who: &fragment_nip98::Keys, code: &str| api.signed(who, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })));
    let sessions = || s.stripe.requests().iter().filter(|r| r.path == "/v1/checkout/sessions").count();
    // A under way (its Checkout at Stripe), then `b` asked while it waits; A's answer
    let overlapping = |who: &fragment_nip98::Keys, code: &str, b: &dyn Fn() -> Result<crate::api::Reply>| -> Result<(u16, u16)> {
        let before = sessions();
        std::thread::scope(|scope| {
            let a = scope.spawn(|| checkout(who, code));
            let arrived = s.eventually(Duration::from_secs(10), || sessions() > before);
            anyhow::ensure!(arrived, "A's Checkout reached Stripe");
            let b = b()?;
            let a = a.join().map_err(|_| anyhow::anyhow!("A's call panicked"))??;
            Ok((a.status, b.status))
        })
    };
    let (rae, sal, tom, uli) = (api.person()?, api.person()?, api.person()?, api.person()?);
    s.stripe.delay("POST", "/v1/checkout/sessions", Some(Duration::from_secs(3)));
    s.stripe.fail("POST", "/v1/checkout/sessions", true);
    let (a_both, b_both) = overlapping(&rae, &code_of(0), &|| checkout(&rae, &code_of(0)))?;
    s.stripe.fail("POST", "/v1/checkout/sessions", false);
    s.stripe.delay("POST", "/v1/checkout/sessions", None);
    let freed = checkout(&sal, &code_of(0))?;
    s.stripe.delay("POST", "/v1/checkout/sessions", Some(Duration::from_secs(3)));
    s.stripe.fail("POST", "/v1/checkout/sessions", true);
    let (a_one, b_one) = overlapping(&tom, &code_of(1), &|| {
        // A refused as it arrived; B, after it, made at once
        s.stripe.fail("POST", "/v1/checkout/sessions", false);
        s.stripe.delay("POST", "/v1/checkout/sessions", None);
        checkout(&tom, &code_of(1))
    })?;
    let kept = checkout(&uli, &code_of(1))?;
    s.ok(
        "overlapping Checkouts of one person's trial place: both refused, it goes once both have (another person's Checkout takes it); one refused while the other was made, it stays (another finds none, 409)",
        a_both >= 500 && b_both >= 500 && freed.status == 200 && a_one >= 500 && b_one == 200 && kept.status == 409 && kept.message().contains("places"),
        json!({ "both": [a_both, b_both, freed.status], "one_made": [a_one, b_one, kept.status, kept.message()] }),
    );
    Ok(())
}

/// A trial is for a seat of one (docs/billing.md, "Trials"; team trials
/// are not in v1): while its org's subscription is trialing, its admin
/// offers no further paid seat, so no one is granted a seat's included
/// credit on a trial's place they did not redeem. An offer made before
/// the org trialed waits for it to be paid; the same seat asked again is
/// answered as it is, and an admin's place and an operator's comp are
/// given as ever (`fragment_core::org::seating`). Valid, invalid, replay.
pub fn trial_seats(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("trial-seats", &[Need::Fakes, Need::Deployment]) {
        return Ok(());
    }
    let op_session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op_session, &s.operator);
    let operator = s.operator.clone();
    let ledger = |k: &fragment_nip98::Keys| api.signed(k, "GET", "/api/ledger", None).map(|r| r.body).unwrap_or(Value::Null);

    // ---- a code of one place, redeemed with no card: an org of one, trialing
    let r = api.signed(&operator, "POST", "/api/admin/trials", Some(&json!({ "name": "One seat", "kind": "seat_always_on", "days": 30, "capacity": 1 })))?;
    let code = r.body["code"].as_str().unwrap_or("").to_string();
    let kim = api.person()?;
    let r = api.signed(&kim, "POST", "/api/billing/checkout", Some(&json!({ "trialCode": code })))?;
    s.stripe.complete(r.body["session"].as_str().unwrap_or("")).map_err(anyhow::Error::msg)?;
    anyhow::ensure!(s.eventually(PUSHED, || seat(api, &kim)["seat"]["good"] == true), "the trial's seat holds: {}", seat(api, &kim));
    let sub = s.stripe.requests().iter().rev().find_map(|a| a.path.strip_prefix("/v1/subscriptions/").map(str::to_string)).context("the trial's subscription")?;
    let seats = |s: &Suite| s.stripe.subscription(&sub).map(|x| (x.status.clone(), x.items.iter().map(|(_, _, q)| *q).sum::<u64>()));
    anyhow::ensure!(seats(s) == Some(("trialing".to_string(), 1)), "a trial of one seat: {:?}", seats(s));

    // ---- someone who redeemed nothing: a guest (the e2e's people are
    // seats, so an operator makes them one; the month's grant of the seat
    // they had stays, so what counts is that it does not rise)
    let lee = api.person()?;
    let lee_id = api.identity(&lee)?;
    let r = api.signed(&operator, "POST", &format!("/api/ledger/{lee_id}/plan"), Some(&json!({ "id": "trial-seats-guest", "plan": "guest" })))?;
    anyhow::ensure!(r.status == 200, "making a guest: {r}");
    let before = ledger(&lee);
    anyhow::ensure!(before["plan"] == "guest", "a guest: {before}");

    let offered = api.signed(&kim, "POST", "/api/org/seats", Some(&json!({ "email": Api::email_of(&lee) })))?;
    let row = offered.body["seat"]["id"].as_str().unwrap_or("").to_string();
    // were it offered, Stripe's count would follow it
    let billed = offered.status == 200 && s.eventually(PUSHED, || seats(s).is_some_and(|(_, q)| q > 1));
    let view = api.signed(&kim, "GET", "/api/org", None)?;
    s.ok(
        "while its trial runs, an org's admin offers no further paid seat (a trial is for a seat of one): refused, no offer made, and Stripe's subscription stays one seat, trialing",
        offered.status == 400 && offered.body["reason"] == "trial_seat_of_one" && view.body["members"].as_array().map(Vec::len) == Some(1) && !billed && seats(s) == Some(("trialing".to_string(), 1)),
        json!({ "offered": [offered.status, offered.body.clone()], "members": view.body["members"], "stripe": format!("{:?}", seats(s)) }),
    );
    // were it offered, its accept would seat them, and their ledger follow
    let took = match row.is_empty() {
        true => None,
        false => Some(api.signed(&lee, "POST", &format!("/api/seat/offers/{row}/accept"), Some(&json!({})))?),
    };
    let seated = took.as_ref().is_some_and(|r| r.status == 200);
    let granted = seated && s.eventually(PUSHED, || ledger(&lee)["includedGrantedMicros"] != before["includedGrantedMicros"]);
    let after = ledger(&lee);
    s.ok(
        "so no one is granted a seat's included credit on a trial's place they did not redeem: who was offered it holds no seat, and their ledger is as it was (a guest, granted nothing more)",
        !seated && !granted && seat(api, &lee)["seat"].is_null() && after["plan"] == "guest" && after["includedGrantedMicros"] == before["includedGrantedMicros"] && after["balanceMicros"] == before["balanceMicros"],
        json!({ "accept": took.map(|r| r.status), "seat": seat(api, &lee)["seat"], "before": before, "after": after }),
    );

    // ---- the same seat asked again is answered as it is, adding nothing
    let again = api.signed(&kim, "POST", "/api/org/seats", Some(&json!({ "email": Api::email_of(&kim) })))?;
    s.ok(
        "while it trials, its admin asking for a seat already held (their own) is answered as it is (200, created: false), and Stripe stays one seat",
        again.status == 200 && again.body["created"] == false && seats(s) == Some(("trialing".to_string(), 1)),
        json!({ "again": [again.status, again.body.clone()], "stripe": format!("{:?}", seats(s)) }),
    );

    // ---- an admin's place is no paid seat: offered as ever; a seat joining it is refused
    let place = api.signed(&kim, "POST", "/api/org/admins", Some(&json!({ "email": Api::email_of(&lee) })))?;
    let joined = api.signed(&kim, "POST", "/api/org/seats", Some(&json!({ "email": Api::email_of(&lee) })))?;
    let view = api.signed(&kim, "GET", "/api/org", None)?;
    let waiting = view.body["members"].as_array().and_then(|m| m.iter().find(|m| m["email"] == Api::email_of(&lee)).cloned()).unwrap_or(Value::Null);
    s.ok(
        "while it trials, an admin's place is offered as ever (200), but a seat to join that offer is refused (400 trial_seat_of_one): the offer stays an admin's place alone, and Stripe one seat",
        place.status == 200 && joined.status == 400 && joined.body["reason"] == "trial_seat_of_one" && waiting["admin"] == true && waiting["seat"].is_null() && seats(s) == Some(("trialing".to_string(), 1)),
        json!({ "place": place.status, "joined": [joined.status, joined.body.clone()], "offer": waiting, "stripe": format!("{:?}", seats(s)) }),
    );

    // ---- an operator's comp is no paid seat: given in a trialing org as
    // ever, to a person at once, and to an email by an offer accepted there
    let kim_org = seat(api, &kim)["seat"]["org"]["id"].as_str().unwrap_or("").to_string();
    let comp = |body: Value| api.signed(&operator, "POST", "/api/admin/seats", Some(&body));
    let mo = api.person()?;
    let given = comp(json!({ "email": Api::email_of(&mo), "kind": "seat", "org": kim_org }))?;
    let held = seat(api, &mo)["seat"].clone();
    s.ok(
        "while it trials, an operator comps a seat in it for a person as ever (200): theirs at once, comped, and Stripe stays one seat, trialing",
        given.status == 200 && held["comped"] == true && held["good"] == true && held["org"]["id"] == kim_org.as_str() && seats(s) == Some(("trialing".to_string(), 1)),
        json!({ "comp": [given.status, given.body.clone()], "seat": held, "stripe": format!("{:?}", seats(s)) }),
    );
    let nia_email = format!("trial-seats-nia-{}@e2e.test", &fragment_nip98::Keys::generate().pubkey_hex()[..10]);
    let offered = comp(json!({ "email": nia_email, "kind": "seat", "org": kim_org }))?;
    let nia = fragment_nip98::Keys::generate();
    let session = api.sign_in(&nia_email)?;
    api.approve(&session, &nia)?;
    let took = api.signed(&nia, "POST", &format!("/api/seat/offers/{}/accept", offered.body["seat"]["id"].as_str().unwrap_or("")), Some(&json!({})))?;
    let held = seat(api, &nia)["seat"].clone();
    s.ok(
        "and a comp offered to an email no one signed in with is accepted while it trials (a comp is not the trial's seat): they hold it, comped, and Stripe stays one seat",
        offered.status == 200 && took.status == 200 && held["comped"] == true && held["org"]["id"] == kim_org.as_str() && seats(s) == Some(("trialing".to_string(), 1)),
        json!({ "comp": [offered.status, offered.body.clone()], "accept": [took.status, took.body.clone()], "seat": held, "stripe": format!("{:?}", seats(s)) }),
    );

    // ---- an offer of a seat made before its org trialed waits until it is paid
    let pat = api.person()?;
    let pat_org = super::billing::buys(s, api, &pat)?;
    let pat_sub = super::billing::subscription_of(s, &pat_org).context("pat's subscription")?;
    let ned = api.person()?;
    let ned_id = api.identity(&ned)?;
    let r = api.signed(&operator, "POST", &format!("/api/ledger/{ned_id}/plan"), Some(&json!({ "id": "trial-seats-ned", "plan": "guest" })))?;
    anyhow::ensure!(r.status == 200, "making a guest: {r}");
    let r = api.signed(&pat, "POST", "/api/org/seats", Some(&json!({ "email": Api::email_of(&ned) })))?;
    anyhow::ensure!(r.status == 200, "an offer while it pays: {r}");
    let offer = r.body["seat"]["id"].as_str().unwrap_or("").to_string();
    let ned_before = ledger(&ned);
    s.stripe.set_status(&pat_sub, "trialing").map_err(anyhow::Error::msg)?;
    let mut held = None;
    let waited = s.eventually(PUSHED, || {
        let r = super::billing::answer(api, &ned, &offer, "accept").ok();
        let refused = r.as_ref().is_some_and(|r| r.status == 400 && r.body["reason"] == "trial_seat_of_one");
        held = r.map(|r| [r.status.into(), r.body]);
        refused
    });
    let ned_during = ledger(&ned);
    s.ok(
        "an offer of a seat made before its org trialed is not accepted while it trials (400 trial_seat_of_one): who was offered it holds no seat, and is granted nothing",
        waited && seat(api, &ned)["seat"].is_null() && ned_during["plan"] == "guest" && ned_during["includedGrantedMicros"] == ned_before["includedGrantedMicros"],
        json!({ "accept": held, "seat": seat(api, &ned)["seat"], "before": ned_before, "during": ned_during }),
    );
    s.stripe.set_status(&pat_sub, "active").map_err(anyhow::Error::msg)?;
    let mut took = None;
    let accepted = s.eventually(PUSHED, || {
        let r = super::billing::answer(api, &ned, &offer, "accept").ok();
        let ok = r.as_ref().is_some_and(|r| r.status == 200);
        took = r.map(|r| [r.status.into(), r.body]);
        ok
    });
    let seated = s.eventually(PUSHED, || seat(api, &ned)["seat"]["good"] == true && ledger(&ned)["plan"] == "seat_always_on");
    s.ok(
        "once its org pays, the same offer is accepted (200) and its seat holds, as ever",
        accepted && seated,
        json!({ "accept": took, "seat": seat(api, &ned)["seat"], "ledger": ledger(&ned)["plan"] }),
    );
    Ok(())
}
