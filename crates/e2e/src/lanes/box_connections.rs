//! A self-hosted box's connections (FIN-883; docs/self-host/connections.md):
//! the node started again as a box (`Shape::Door`: people sign in through
//! the identity door, and the deployment keeps their connection tokens in
//! their own Vaults, `FRAGMENT_CONNECTION_TOKENS=vault`), with no WorkOS
//! Pipes anywhere. A person connects through the same sign-in as hosted's
//! (the stand-in OAuth provider's consent, the platform's callback), and
//! their agent uses it through its computer's swap, past its access
//! token's life, because the Vault refreshes it.
//!
//! Goal: a connection held in its person's Vault works as one at Pipes
//! does: listed, swapped, and refreshed before its token lapses, once a
//! token, never while one is fresh; a rotating refresh token (Slack's)
//! stored as it rotates, so a second refresh works; a provider's failure
//! keeps a live token in use and marks nothing; its refusal for good
//! marks the account for reconnecting, which a reconnect clears; a
//! Salesforce-shaped account's token goes to its own org's host alone,
//! through a refresh too; several accounts, the agent's pick; a disconnect
//! revokes the grant with its refresh token where the row names a
//! revocation; an operator's wipe of a person revokes each of their grants
//! before it deletes them; and Pipes is never asked a thing.
//! Method: the stub agent's `fetch … with <placeholder>` to each row's
//! host, which the swap sends to the upstream fake; the computer's
//! `expire-held` lever moves a held token's life to its end (the clock
//! gate: never waited out); the fake provider's refresh levers.

use std::time::Duration;

use anyhow::{Context, Result};
use fragment_core::catalog::Kind;
use fragment_fakes::oidc::Oidc;
use serde_json::json;

use super::computers::{agent_replies, lever_with, members_only, phase, turn_of, AGENT_JSON, CHAT_JSON};
use super::connections::{back, begin_as, granting_at, row};
use super::door::{door_on, sign_in, PROVIDER_CLIENT, PROVIDER_SECRET};
use super::jobs::records;
use crate::api::Api;
use crate::{Need, Suite, ORG_CONNECTION, ORG_CONNECTION_HOST, SEVERAL, SEVERAL_HOST, SLACK_SHAPED, SLACK_SHAPED_HOST};

const SECTION: &str = "box-connections";
/// The plain connection: the stand-in provider's, with a revocation.
const PLAIN: &str = "e2e-oauth";
const PLAIN_HOST: &str = "oauth.test";
/// A start of the stub, on either runtime.
const WAKE: Duration = Duration::from_secs(120);

/// The placeholder `agent` on computer `id` is given for the connection
/// `provider` (a local run holds the node's host secret, so it makes one
/// as the platform does).
fn placeholder(s: &Suite, id: &str, agent: &str, provider: &str) -> String {
    let tag = fragment_core::swap::TagKey::derive(&s.host_secret).tag(id, agent, provider);
    fragment_core::swap::Placeholder::new(Kind::Connection, provider, &tag).text()
}

/// The upstream fake's last request's bearer token, after `before` of them.
fn sent_after(s: &Suite, before: usize) -> Option<(String, String)> {
    let seen = s.upstream.seen();
    let last = seen.get(before..)?.last()?.clone();
    let token = last["auth"]["authorization"].as_str()?.strip_prefix("Bearer ")?.to_string();
    Some((last["host"].as_str().unwrap_or_default().to_string(), token))
}

pub fn box_connections(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section(SECTION, &[Need::Fakes, Need::Node, Need::Computers, Need::Levers, Need::Operator]) {
        return Ok(());
    }
    let provider = Oidc::start(PROVIDER_CLIENT, PROVIDER_SECRET)?;
    let callback = format!("{}/auth/callback", api.base);
    let door = door_on(&provider, crate::devstack::free_port()?, &callback)?;
    let url = door.url.clone();
    s.stop()?;
    let boxed = s.start_through_door(&url)?;
    let checked = cases(s, &boxed);
    // the node as the sections after expect it, whatever the cases did
    s.stop()?;
    s.start(false)?;
    drop(door);
    checked
}

fn cases(s: &mut Suite, api: &Api) -> Result<()> {
    // nothing below asks Pipes: these stay as they are, start to end
    let pipes_before = (s.workos.import_attempts(), s.workos.tokens(PLAIN).len(), s.workos.tokens(SEVERAL).len(), s.workos.tokens(SLACK_SHAPED).len(), s.workos.tokens(ORG_CONNECTION).len());

    // a person of the box, signed in through its door, with a key
    let owner = crate::Keys::generate();
    let trip = sign_in(api, &format!("box-{}@corp.e2e.test", &owner.pubkey_hex()[..10]))?;
    let session = trip.session().context("signed in through the door")?;
    let me = api.approve(&session, &owner)?;
    anyhow::ensure!(me.status == 200, "the box's person approves a key: {me}");

    // their computer, an agent on it, and a chat it is in, awake
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().context("a computer")?.to_string();
    let agent_name = s.named(api, &owner, "box-agent")?;
    let agent = s.create(api, &owner, &agent_name)?;
    s.commit(&agent, &[("fragment.json", Some(AGENT_JSON))]);
    s.deploy(&agent);
    members_only(api, &owner, &agent_name)?;
    let r = api.signed(&owner, "PUT", &format!("/api/computers/{id}/agents/{agent_name}"), Some(&json!({})))?;
    let identity = r.body["agents"][0]["identity"].as_str().context("the agent's identity")?.to_string();
    let chat_name = s.named(api, &owner, "box-chat")?;
    let chat = s.create(api, &owner, &chat_name)?;
    s.commit(&chat, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&chat);
    let r = api.signed(&owner, "PUT", &format!("/api/f/{chat_name}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "the agent joins the chat: {r}");
    let awake = s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    anyhow::ensure!(awake, "the box's computer wakes: {}", phase(api, &owner, &id));
    let subscribed = s.eventually(WAKE, || {
        api.signed(&owner, "GET", &format!("/api/f/{chat_name}/subscriptions"), None)
            .ok()
            .is_some_and(|r| r.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["channel"] == "chat")))
    });
    anyhow::ensure!(subscribed, "the agent follows its chat");
    let mut n = 0u32;
    let mut fetched = |s: &Suite, text: &str| -> Result<String> {
        n += 1;
        let r = api.signed(&owner, "POST", &format!("/api/f/{chat_name}/channels/chat"), Some(&json!({ "id": format!("box{n}"), "body": { "text": text } })))?;
        let turn = turn_of(&agent_name, &chat_name, "chat", r.body["record"]["seq"].as_i64().unwrap_or(0));
        let reply = || agent_replies(&records(api, &owner, &chat_name, "chat"), &identity).into_iter().find(|r| r["body"]["turn"] == turn.as_str());
        s.eventually(WAKE, || reply().is_some());
        Ok(reply().and_then(|r| r["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
    };
    let fetch = |s: &Suite, host: &str, provider: &str| format!("fetch https://{host}/v1/me with {}", placeholder(s, &id, &agent_name, provider));
    let expire = |provider: &str, ms: Option<u32>| lever_with(api, &id, json!({ "op": "expire-held", "provider": provider, "ms": ms }));
    // the person's own read of their connections: what settings shows, and
    // what tells their computer at once
    let listed = |provider: &str| row(api, &session, provider);

    // connected through the same sign-in as hosted's: the provider's
    // consent, then the platform's callback in the same browser, then
    // settings, which reads the list (and so tells the computer at once)
    let connect = |provider: &str, account: &str, access: &str| -> Result<crate::api::Reply> {
        let (to, cookie, _) = granting_at(api, &session, provider, account, None, access)?;
        let r = back(api, &to, Some(&session), Some(&cookie))?;
        listed(provider)?;
        Ok(r)
    };
    let r = connect(PLAIN, "ada", "read")?;
    let plain = listed(PLAIN)?;
    s.ok(
        "a box's person connects through the provider's consent and the platform's callback; their Vault keeps it, and settings lists it connected, its account and its grant",
        r.status == 200 && plain["state"] == "connected" && plain["account"] == "ada@oauth.test" && plain["access"] == "read" && s.workos.import_attempts() == pipes_before.0,
        json!({ "callback": r.status, "row": plain }),
    );

    // its agent uses it: the token its grant was given, swapped in
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let first = sent_after(s, seen);
    let given = first.as_ref().is_some_and(|(host, token)| host == PLAIN_HOST && s.workos.refresh_of(token).is_some() && !s.workos.refreshed().contains(token));
    s.ok("its agent's request to the row's host is swapped the access token its sign-in was given, refreshed by no one", said.starts_with("fetched 200") && given, json!({ "said": said, "sent": first }));
    let first = first.map(|(_, t)| t).unwrap_or_default();

    // past its life: refreshed once, then that one used while it is fresh
    let refreshed_before = s.workos.refreshed().len();
    let r = expire(PLAIN, None)?;
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let second = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    let renewed = s.workos.refreshed();
    s.ok(
        "past its access token's life, the next request is swapped a token the box refreshed, once, with its refresh token",
        r.status == 200 && r.body["expired"] == 1 && said.starts_with("fetched 200") && renewed.len() == refreshed_before + 1 && renewed.last() == Some(&second) && second != first && s.workos.refresh_of(&second) == s.workos.refresh_of(&first),
        json!({ "lever": r.body, "said": said, "renewed": renewed.len() - refreshed_before }),
    );
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let third = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    s.ok("while it is fresh, the next request uses it again: no refresh", said.starts_with("fetched 200") && third == second && s.workos.refreshed().len() == renewed.len(), &said);

    // the provider fails a refresh: a token still alive is used, nothing
    // marked, and the provider not asked again for a while
    s.workos.fail_next_refresh();
    expire(PLAIN, Some(60_000))?;
    let asks = s.workos.refresh_asks();
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let kept = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    let state = listed(PLAIN)?["state"].clone();
    s.ok("a refresh the provider fails keeps its token in use while it is alive, and marks nothing", said.starts_with("fetched 200") && kept == second && state == "connected" && s.workos.refresh_asks() == asks + 1, json!({ "said": said, "state": state }));
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let again = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    s.ok("and right after, the next request uses it too without asking the provider again (no burst queues behind a failing provider)", said.starts_with("fetched 200") && again == second && s.workos.refresh_asks() == asks + 1, &said);
    // the pause over (the lever moves time on): the next request refreshes
    expire(PLAIN, Some(60_000))?;
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let fourth = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    s.ok("and once the pause is over, the next request refreshes it", said.starts_with("fetched 200") && s.workos.refreshed().last() == Some(&fourth) && fourth != second, &said);
    s.workos.fail_next_refresh();
    expire(PLAIN, None)?;
    let asks = s.workos.refresh_asks();
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let again = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let state = listed(PLAIN)?["state"].clone();
    s.ok(
        "one past its life that the provider fails to refresh is refused, saying to try again, and reaches no provider; the next refused at once without asking the provider; still connected",
        !said.starts_with("fetched 200") && said.contains("try again") && !again.starts_with("fetched 200") && again.contains("try again") && s.upstream.seen().len() == seen && s.workos.refresh_asks() == asks + 1 && state == "connected",
        json!({ "said": said, "again": again, "state": state }),
    );
    // the pause over: the next refresh is asked, and refused for good below
    expire(PLAIN, None)?;

    // the provider refuses the grant for good: the person reconnects
    s.workos.refuse_next_refresh();
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let gone = listed(PLAIN)?;
    s.ok(
        "a grant the provider refuses for good (invalid_grant) is marked for reconnecting: the request refused, reaching no provider, and settings says so",
        said.starts_with("fetched 403") && said.contains("authorizing again") && s.upstream.seen().len() == seen && gone["state"] == "needs_reauthorization",
        json!({ "said": said, "row": gone }),
    );
    let r = connect(PLAIN, "ada", "read")?;
    let again = listed(PLAIN)?;
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    let fresh = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    s.ok("reconnected, it is connected again, one account, and its agent's next request is swapped the new grant's token", r.status == 200 && again["state"] == "connected" && said.starts_with("fetched 200") && s.workos.refresh_of(&fresh).is_some() && fresh != fourth, json!({ "row": again, "said": said }));

    // Slack's: its refresh token rotates, each new one kept
    let r = connect(SLACK_SHAPED, "ada", "read")?;
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, SLACK_SHAPED_HOST, SLACK_SHAPED))?;
    let given = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    let rotated_from = s.workos.refresh_of(&given).unwrap_or_default();
    let mut renewed = vec![];
    for _ in 0..2 {
        expire(SLACK_SHAPED, None)?;
        let seen = s.upstream.seen().len();
        let said = fetched(s, &fetch(s, SLACK_SHAPED_HOST, SLACK_SHAPED))?;
        renewed.push((said.starts_with("fetched 200"), sent_after(s, seen).map(|(_, t)| t).unwrap_or_default()));
    }
    let rotations: Vec<Option<String>> = renewed.iter().map(|(_, t)| s.workos.refresh_of(t)).collect();
    s.ok(
        "a Slack-shaped grant's refresh token rotates at each refresh, and the box keeps each new one: two refreshes in a row both work, the first refresh token spent",
        r.status == 200 && said.starts_with("fetched 200") && renewed.iter().all(|(ok, t)| *ok && s.workos.refreshed().contains(t)) && !s.workos.refreshes_with(&rotated_from) && rotations[0] != rotations[1] && rotations.iter().all(|r| r.as_deref() != Some(rotated_from.as_str())),
        json!({ "renewed": renewed.iter().map(|(ok, _)| ok).collect::<Vec<_>>() }),
    );

    // Salesforce's shape: no life named, its org's own host
    s.workos.omit_next_expires_in();
    let r = connect(ORG_CONNECTION, "acme", "read")?;
    let own = format!("acme.{}", fragment_fakes::workos::ACCOUNT_HOSTS_UNDER);
    let seen = s.upstream.seen().len();
    let at_own = fetched(s, &fetch(s, &own, ORG_CONNECTION))?;
    let to_own = sent_after(s, seen);
    let seen = s.upstream.seen().len();
    let elsewhere = fetched(s, &fetch(s, &format!("rival.{}", fragment_fakes::workos::ACCOUNT_HOSTS_UNDER), ORG_CONNECTION))?;
    s.ok(
        "a Salesforce-shaped account's token goes to its own org's host, as its grant named it, and to no other org's",
        r.status == 200 && at_own.starts_with("fetched 200") && to_own.as_ref().is_some_and(|(h, _)| *h == own) && elsewhere.starts_with("fetched 403") && elsewhere.contains(&format!("is at {own}")) && s.upstream.seen().len() == seen,
        json!({ "own": at_own, "elsewhere": elsewhere }),
    );
    expire(ORG_CONNECTION, None)?;
    let seen = s.upstream.seen().len();
    let at_own = fetched(s, &fetch(s, &own, ORG_CONNECTION))?;
    let renewed = sent_after(s, seen);
    let seen = s.upstream.seen().len();
    let at_login = fetched(s, &fetch(s, ORG_CONNECTION_HOST, ORG_CONNECTION))?;
    let at_login_sent = sent_after(s, seen);
    s.ok(
        "refreshed (its answers name no life), it still goes to its own org's host, and to the row's named host",
        at_own.starts_with("fetched 200") && renewed.as_ref().is_some_and(|(h, t)| *h == own && s.workos.refreshed().contains(t)) && at_login.starts_with("fetched 200") && at_login_sent.is_some_and(|(h, _)| h == ORG_CONNECTION_HOST),
        json!({ "own": at_own, "login": at_login }),
    );

    // several accounts: the oldest is the agent's, unless it picks another
    let (first_add, second_add) = (connect(SEVERAL, "work", "write")?, {
        let r = begin_as(api, &session, SEVERAL, json!({ "access": "write", "add": true }))?;
        anyhow::ensure!(r.status == 200, "begin another account: {r}");
        let cookie = r.cookies().into_iter().find(|c| c.starts_with("fragment_connection=")).context("connection cookie")?;
        let mut to = reqwest::Url::parse(r.body["url"].as_str().context("authorize URL")?)?;
        to.query_pairs_mut().append_pair("account", "home");
        let consent = api.external(to.as_str())?;
        let r = back(api, &consent.header("location"), Some(&session), Some(&cookie))?;
        listed(SEVERAL)?;
        r
    });
    let several = listed(SEVERAL)?;
    let accounts: Vec<(String, String)> = several["accounts"].as_array().map(|l| l.iter().map(|a| (a["id"].as_str().unwrap_or_default().to_string(), a["account"].as_str().unwrap_or_default().to_string())).collect()).unwrap_or_default();
    let id_of = |label: &str| accounts.iter().find(|(_, l)| l == label).map(|(id, _)| id.clone()).unwrap_or_default();
    let (work, home) = (id_of("work@oauth.test"), id_of("home@oauth.test"));
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, SEVERAL_HOST, SEVERAL))?;
    let default_token = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    let picked = api.signed(&owner, "PUT", &format!("/api/computers/{id}/agents/{agent_name}/accounts/{SEVERAL}"), Some(&json!({ "account": home })))?;
    let seen = s.upstream.seen().len();
    let said_picked = fetched(s, &fetch(s, SEVERAL_HOST, SEVERAL))?;
    let picked_token = sent_after(s, seen).map(|(_, t)| t).unwrap_or_default();
    s.ok(
        "several accounts at one connection, each its own grant: the agent's requests use the oldest, and the one its owner picks after",
        first_add.status == 200 && second_add.status == 200 && accounts.len() == 2 && work.starts_with("held_") && home.starts_with("held_")
            && said.starts_with("fetched 200") && said_picked.starts_with("fetched 200") && picked.status == 200
            && s.workos.refresh_of(&default_token).is_some() && s.workos.refresh_of(&picked_token).is_some() && s.workos.refresh_of(&default_token) != s.workos.refresh_of(&picked_token),
        json!({ "accounts": accounts, "said": said, "picked": said_picked }),
    );
    let home_refresh = s.workos.refresh_of(&picked_token).unwrap_or_default();
    let off = api.signed(&owner, "DELETE", &format!("/api/connections/{SEVERAL}?account={home}"), None)?;
    let left = listed(SEVERAL)?;
    s.ok(
        "disconnecting one of them revokes that grant with its refresh token at the provider, and leaves the other connected",
        off.status == 200 && off.body["revoked"] == true && s.workos.revoked().contains(&home_refresh) && !s.workos.refreshes_with(&home_refresh)
            && left["state"] == "connected" && left["accounts"].as_array().is_some_and(|l| l.len() == 1 && l[0]["id"] == work.as_str()),
        json!({ "off": off.body, "left": left }),
    );

    // a disconnect revokes where its row says, and ends every swap of it
    let plain_refresh = s.workos.refresh_of(&fresh).unwrap_or_default();
    let off = api.signed(&owner, "DELETE", &format!("/api/connections/{PLAIN}"), None)?;
    let seen = s.upstream.seen().len();
    let said = fetched(s, &fetch(s, PLAIN_HOST, PLAIN))?;
    s.ok(
        "a disconnect revokes the grant with its refresh token, deletes it from the Vault, and its agent's next request is refused, reaching no provider",
        off.status == 200 && off.body["revoked"] == true && off.body["state"] == "not_connected" && s.workos.revoked().contains(&plain_refresh) && said.starts_with("fetched 403") && s.upstream.seen().len() == seen,
        json!({ "off": off.body, "said": said }),
    );
    let off = api.signed(&owner, "DELETE", &format!("/api/connections/{SLACK_SHAPED}"), None)?;
    s.ok("one whose row names no revocation (Slack's) is deleted, said unrevoked, so settings tells its person to remove the app at the provider", off.status == 200 && off.body["revoked"] == false && off.body["state"] == "not_connected", &off.body);

    // an operator's wipe of a box person: each grant revoked at its
    // provider, with its refresh token, before it is deleted
    let wiper = s.wiper.clone().context("Need::Operator lends an operator key")?;
    let cy = crate::Keys::generate();
    let email = format!("box-wiped-{}@corp.e2e.test", &cy.pubkey_hex()[..10]);
    let cy_session = sign_in(api, &email)?.session().context("signed in through the door")?;
    anyhow::ensure!(api.approve(&cy_session, &cy)?.status == 200, "the wiped person's key");
    let cy_id = api.identity(&cy)?;
    let (to, cookie, _) = granting_at(api, &cy_session, PLAIN, "cy-wiped", None, "read")?;
    let r = back(api, &to, Some(&cy_session), Some(&cookie))?;
    let connected = row(api, &cy_session, PLAIN)?["state"] == "connected";
    let grants = s.workos.refresh_tokens_of("cy-wiped");
    let mut wiped = json!(null);
    for _ in 0..30 {
        let w = api.signed(&wiper, "POST", &format!("/api/people/{email}/wipe"), Some(&json!({ "confirm": cy_id })))?;
        wiped = w.body.clone();
        if w.status != 200 || w.body["state"] == "wiped" {
            break;
        }
    }
    api.wiped(&cy_id);
    let ran_connections = wiped["ran"].as_array().is_some_and(|l| l.iter().any(|x| x["step"] == "connections" && x["done"] == true));
    s.ok(
        "an operator's wipe of a box person revokes each of their held grants at its provider, with its refresh token, then finishes",
        r.status == 200 && connected && grants.len() == 1 && wiped["state"] == "wiped" && grants.iter().all(|g| s.workos.revoked().contains(g) && !s.workos.refreshes_with(g)),
        json!({ "wipe": wiped, "connections_step_seen": ran_connections }),
    );

    // and Pipes was never asked a thing
    let pipes_after = (s.workos.import_attempts(), s.workos.tokens(PLAIN).len(), s.workos.tokens(SEVERAL).len(), s.workos.tokens(SLACK_SHAPED).len(), s.workos.tokens(ORG_CONNECTION).len());
    s.ok("no import reached Pipes, and Pipes minted no token for any of them: the box holds and refreshes them itself", pipes_after == pipes_before, json!({ "before": pipes_before, "after": pipes_after }));
    Ok(())
}

