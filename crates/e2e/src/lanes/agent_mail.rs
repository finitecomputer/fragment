//! FIN-1253. A real agent fragment on the stub computer. SMTP and the
//! provider are fakes. The bridge, signed agent requests and shell are real.
use std::time::Duration;

use anyhow::{ensure, Context, Result};
use serde_json::{json, Value};

use super::computers::{agent_replies, turn_of};
use super::jobs::records;
use crate::{api::Api, Need, Suite};

pub fn agent_mail(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("agent-mail", &[Need::LocalDocker, Need::Chrome, Need::Fakes, Need::Levers]) {
        return Ok(());
    }
    let wait = Duration::from_secs(90);
    let home = s.dir("mail-cli");
    s.login(api, &home);
    let owner = s.cli_keys(&home).context("CLI owner")?;
    let owner_id = api.identity(&owner)?;
    let me = api.signed(&owner, "GET", "/api/identities/me", None)?;
    let email = me.body["email"].as_str().context("owner email")?;
    let session = api.sign_in(email)?;
    let (made, identity) = super::faces::agent_of(s, api, &owner, "juniper", "Juniper")?;
    let name = made["name"].as_str().context("agent name")?;
    let label = fragment_proto::split_fragment_name(name).unwrap().0;
    let made = api.create_with(&owner, json!({"label":format!("{label}-chat"),"template":"chat","agent":identity,"title":"Juniper"}))?;
    let chat = made.body["name"].as_str().with_context(|| format!("home chat: {made}"))?;
    let path = format!("/api/f/{name}/mailbox");
    let get = || api.signed(&owner, "GET", &path, None);
    let settings = |on| json!({"enabled":on,"chat":chat,"allowedSenders":["alex@example.org"]});
    let configure = |on| api.signed(&owner, "PUT", &path, Some(&settings(on)));
    let initial = get()?;
    let addr = initial.body["address"].as_str().with_context(|| format!("agent address: {initial}"))?;
    ensure!(addr == format!("{name}@fragment.localhost") && initial.body["settings"]["enabled"] == false, "{initial}");
    let deliver = |from: &str, auth: &str, mid: &str| {
        let domain = from.split_once('@').unwrap().1;
        let raw = format!("Authentication-Results: mx; dmarc={auth} header.from={domain}\r\nFrom: {from}\r\nTo: Paul <paul@example.org>, {from}\r\nCc: {addr}, PAUL@example.org\r\nSubject: Friday demo\r\nMessage-ID: <{mid}@example.org>\r\n\r\nCan we move the demo to 3 pm?\r\n");
        api.unsigned("POST", "/api/test/inbound-email", Some(&json!({"from":from,"to":addr,"raw":raw})))
    };
    let other = api.person()?;
    let (sibling, sibling_id) = api.own_agent(&owner)?;
    let off = deliver(email, "pass", "off")?;
    let denied = api.signed(&sibling, "PUT", &format!("{path}?for={owner_id}"), Some(&settings(true)))?;
    let other_id = api.identity(&other)?;
    let member = format!("/api/f/{chat}/members/{other_id}");
    let shared = api.share(chat, &other_id, "viewer")?;
    let blocked = configure(true)?;
    let removed = api.signed(&owner, "DELETE", &member, None)?;
    // A second agent owned by the same person also breaks `heard::owner_alone`!
    let sib_member = format!("/api/f/{chat}/members/{sibling_id}");
    let sib_added = api.share(chat, &sibling_id, "editor")?;
    let sib_blocked = configure(true)?;
    let sib_removed = api.signed(&owner, "DELETE", &sib_member, None)?;
    s.ok(
        "a shared chat or a chat with another of the owner's agents cannot receive email routines",
        shared.status == 200
            && blocked.status == 400
            && removed.status == 200
            && sib_added.status == 200
            && sib_blocked.status == 400
            && sib_removed.status == 200,
        json!([shared.status, blocked.body, removed.status, sib_added.status, sib_blocked.body, sib_removed.status]),
    );
    let on = configure(true)?;
    let spoof = deliver(email, "fail", "spoof")?;
    let unknown = deliver("stranger@example.com", "pass", "unknown")?;
    s.ok(
        "agent mail starts off, only its owner enables it, and unauthenticated or unlisted senders reach no inbox",
        off.body["reject"].is_string()
            && denied.status == 403
            && on.status == 200
            && spoof.body["reject"].is_string()
            && unknown.body["reject"].is_string()
            && get()?.body["message"].is_null(),
        json!([off.body, denied.body, on.body, spoof.body, unknown.body]),
    );
    let received = deliver(email, "pass", "demo")?;
    let id = received.body["externalId"].as_str().with_context(|| format!("received: {received}"))?;
    let replay = deliver(email, "pass", "demo")?;
    let item = format!("{path}/{id}");
    let routine = || {
        records(api, &owner, name, "tasks")
            .into_iter()
            .filter(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains(id)))
            .collect::<Vec<_>>()
    };
    let tasks = routine();
    ensure!(tasks.len() == 1, "one task: {tasks:?}");
    let turn = turn_of(name, name, "tasks", tasks[0]["seq"].as_i64().unwrap());
    let answer = |turn: &str| {
        agent_replies(&records(api, &owner, chat, "chat"), &identity)
            .into_iter()
            .find(|r| r["body"]["turn"] == turn)
    };
    let acted = s.eventually(wait, || answer(&turn).is_some());
    s.ok(
        "one delivery and its replay cause one real turn at home, with no email content in the owner's routine",
        acted && replay.body["status"] == "duplicate" && !tasks[0].to_string().contains("demo") && tasks[0]["author"] == "platform",
        json!({"tasks":tasks,"answer":answer(&turn),"replay":replay.body}),
    );
    let read = s.cli_json(api, &home, &["mail", id, "--agent", name, "--json"])?;
    let private = api.signed(&other, "GET", &item, None)?;
    let sibling_read = api.signed(&sibling, "GET", &format!("{item}?for={owner_id}"), None)?;
    s.ok(
        "the CLI reads the message and only its own agent and owner can see it",
        read["cc"] == json!(["paul@example.org"]) && read["text"].as_str().is_some_and(|t| t.contains("3 pm")) && private.status != 200 && sibling_read.status != 200,
        json!([read, private.status, sibling_read.status]),
    );
    let act = |action: Value| api.signed(&owner, "POST", &item, Some(&action));
    let text = "Friday at 3 pm works for us. See you then!";
    let draft = json!({"action":"draft","text":text});
    let send = json!({"action":"send","text":text});
    let as_agent = |s: &Suite, n, item: &str, action: &Value| -> Result<String> {
        let msg = format!("fetch http://api.fragment.internal{item}?for={owner_id} with {name} in x-fragment-agent posting {action}");
        let r = api.signed(
            &owner,
            "POST",
            &format!("/api/f/{chat}/channels/chat"),
            Some(&json!({"id":format!("mail-{n}"),"body":{"text":msg}})),
        )?;
        let turn = turn_of(name, chat, "chat", r.body["record"]["seq"].as_i64().with_context(|| format!("ask: {r}"))?);
        s.eventually(wait, || answer(&turn).is_some());
        Ok(answer(&turn).and_then(|r| r["body"]["text"].as_str().map(String::from)).unwrap_or_default())
    };
    let before = s.mail.sent_to(email).len();
    let proposed = as_agent(s, 1, &item, &draft)?;
    let refused = as_agent(s, 2, &item, &send)?;
    let changed = act(json!({"action":"send","text":"something else"}))?;
    s.ok(
        "the agent can propose a reply but never approve it, and the owner must approve exactly the saved text",
        proposed.starts_with("fetched 200") && refused.starts_with("fetched 403") && changed.status == 409 && s.mail.sent_to(email).len() == before,
        json!([proposed, refused, changed.body]),
    );
    ensure!(get()?.body["message"]["state"] == "draft", "no draft: {}", get()?);
    s.mail.fail_next("E_RATE_LIMIT_EXCEEDED");
    let retry = act(send.clone())?;
    ensure!(retry.status == 429 && get()?.body["message"]["state"] == "draft", "a refusal keeps the draft: {retry}");
    let shots = s.dir("mail-shots");
    let mut b = s.browser()?.context("the agent settings browser")?;
    let context = b.another_context()?;
    b.set_cookie_in(&context, &format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open_in(&context, &format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 900, false)?;
    let button = format!("[data-mailbox='{name}']");
    ensure!(
        b.until(&page, &format!("!!document.querySelector({button:?})"), wait),
        "mailbox missing: {}",
        b.eval(&page, "document.body.innerText.slice(0,1000)")?
    );
    b.eval(&page, &format!("(document.querySelector({button:?}).click(),true)"))?;
    ensure!(
        b.until(&page, "!!document.querySelector('.agent-mail [data-mail=send]')", wait),
        "draft missing: {}",
        b.eval(&page, "document.querySelector('.agent-mail')?.innerText")?
    );
    let visible = b.eval(&page, "document.querySelector('.agent-mail').innerText")?;
    super::chat::shell_shots(&mut b, &page, &shots, "reply", (1280, 900))?;
    b.click(&page, "[data-mail=send]")?;
    let sent = b.until(&page, "!!document.querySelector('.agent-mail [data-state=sent]')", wait);
    let again = act(send)?;
    let out = s.mail.sent_to(email);
    s.ok(
        "the owner sees the text and recipients, approves in Settings, and one threaded reply goes from the agent even on replay",
        visible.as_str().is_some_and(|v| [addr, email, "paul@example.org", text].iter().all(|x| v.contains(x)))
            && sent
            && again.body["state"] == "sent"
            && out.len() == before + 1
            && out.last().is_some_and(|m| {
                m.from == addr && m.cc == json!(["paul@example.org"]) && m.text == text && m.subject == "Re: Friday demo" && m.headers["In-Reply-To"] == "<demo@example.org>"
            }),
        json!([visible, sent, again.body]),
    );
    let pending = deliver("alex@example.org", "pass", "second")?;
    let external = pending.body["externalId"].as_str().with_context(|| format!("external delivery: {pending}"))?;
    let delivered = get()?;
    let tasks_for = || {
        records(api, &owner, name, "tasks")
            .iter()
            .filter(|r| r["body"]["text"].as_str().is_some_and(|t| t.contains(external)))
            .count()
    };
    let held = tasks_for() == 0 && delivered.body["message"]["state"] == "review";
    let ask = || api.signed(&owner, "POST", &format!("{path}/{external}"), Some(&json!({"action":"ask"})));
    let asked = ask()?;
    let again = ask()?;
    s.ok(
        "an outside email needs its owner's Ask agent, and repeating that action starts just one turn",
        held && asked.status == 200 && again.status == 200 && tasks_for() == 1,
        json!([delivered.body, asked.body, again.body]),
    );
    let off = configure(false)?;
    let after = deliver(email, "pass", "after")?;
    let old = api.signed(&owner, "GET", &format!("{path}?before={}", off.body["before"]), None)?;
    s.ok(
        "a listed teammate reaches the inbox, disabling it closes pending replies, and sent history remains available",
        pending.body["status"] == "received" && off.body["message"]["state"] == "discarded" && old.body["message"]["sentAt"].is_number() && after.body["reject"].is_string(),
        json!([pending.body, off.body, old.body, after.body]),
    );
    // Re-enable with a legacy client's settings. A proposal is held for
    // review even when another, newer email comes in before the chat opens.
    let enabled = configure(true)?;
    ensure!(enabled.status == 200, "{enabled}");
    let incoming = |mid| -> Result<String> {
        let r = deliver(email, "pass", mid)?;
        let id = r.body["externalId"].as_str().with_context(|| format!("{r}"))?;
        Ok(format!("{path}/{id}"))
    };
    let reply = json!({"action":"reply","text":text});
    let first = incoming("manual")?;
    let before = s.mail.sent_to(email).len();
    let proposed = as_agent(s, 3, &first, &reply)?;
    let second = incoming("untrusted-cc")?;
    let elsewhere = api.signed(&owner, "GET", &format!("{path}?reviewIn=elsewhere"), None)?;
    let in_chat = format!("{path}?reviewIn={chat}");
    let review = || api.signed(&owner, "GET", &in_chat, None);
    s.ok(
        "an older draft in ask mode is available only in the designated chat, with no provider call",
        proposed.starts_with("fetched 200") && elsewhere.body["message"].is_null() && review()?.body["message"]["draft"] == text && s.mail.sent_to(email).len() == before,
        json!([proposed, elsewhere.body, review()?.body]),
    );
    b.navigate(&page, &format!("{}/", api.base))?;
    let row = format!("#chats .row[data-key='chat:{chat}']");
    ensure!(b.until(&page, &format!("!!document.querySelector({row:?})"), wait), "no private chat row");
    b.click(&page, &row)?;
    let card = "#ask-dock:not([hidden]) .ask-card[data-kind=mail_reply]";
    let showing = format!("document.querySelector({card:?})?.innerText.includes({text:?})");
    ensure!(b.until(&page, &showing, wait), "no email approval: {}", b.eval(&page, "document.body.innerText.slice(0,1200)")?);
    let shown = b.eval(&page, &format!("document.querySelector({card:?}).innerText"))?;
    super::chat::shell_shots(&mut b, &page, &shots, "chat-approval", (1280, 900))?;
    // After the phone screenshots, wait for the chat frame to report
    // its desktop composer again before aiming a click at the dock.
    let ready = format!("((c) => c?.offsetWidth > 390 && !c.getAnimations().length)(document.querySelector({card:?}))");
    ensure!(b.until(&page, &ready, wait), "email approval did not return to its desktop position");
    b.click(&page, &format!("{card} button.primary"))?;
    let accepted = s.eventually(wait, || api.signed(&owner, "GET", &first, None).is_ok_and(|r| r.body["state"] == "sent"));
    let sent = api.signed(&owner, "GET", &first, None)?;
    s.ok(
        "the chat approval shows the actual draft, subject and full audience and sends once from the agent",
        accepted && sent.body["state"] == "sent" && s.mail.sent_to(email).len() == before + 1 && review()?.body["message"].is_null()
            && shown.as_str().is_some_and(|v| [addr, email, "paul@example.org", "Friday demo", text, "Send reply to all"].iter().all(|x| v.contains(x))),
        json!([shown, sent.body]),
    );

    // Configure trust through the owner UI. Inbound grants stay independent.
    let settings_page = b.open_in(&context, &format!("{}/settings", api.base))?;
    b.viewport(&settings_page, 1280, 900, false)?;
    ensure!(b.until(&settings_page, &format!("!!document.querySelector({button:?})"), wait), "no agent");
    b.eval(&settings_page, &format!("(document.querySelector({button:?}).click(), true)"))?;
    ensure!(b.until(&settings_page, "document.querySelector('[data-mail=reply-mode]')?.value === 'ask'", wait), "missing default approval");
    b.eval(&settings_page, &format!(r#"(() => {{
        document.querySelector('.agent-mail summary').click();
        const m = document.querySelector('[data-mail=reply-mode]');
        m.value = 'trusted'; m.dispatchEvent(new Event('change'));
        document.querySelector('[data-mail=trusted]').value = {email:?};
        return true;
    }})()"#))?;
    super::chat::shell_shots(&mut b, &settings_page, &shots, "trusted-settings", (1280, 900))?;
    b.click(&settings_page, "[data-mail=enable]")?;
    ensure!(s.eventually(wait, || get().is_ok_and(|r| r.body["settings"]["replyMode"] == "trusted")), "trusted mode was not saved");
    let saved = get()?.body["settings"].clone();
    b.close(settings_page)?;
    let held = as_agent(s, 4, &second, &json!({"action":"reply", "text":"Check with the studio first."}))?;
    let appeared = b.until(&page, &format!("document.querySelector({card:?})?.innerText.includes('Check with the studio first.')"), wait);
    s.ok(
        "one untrusted Cc keeps a reply in the open chat for review without reloading",
        saved["allowedSenders"] == json!(["alex@example.org"]) && saved["trustedRecipients"] == json!([email]) && appeared
            && held.starts_with("fetched 200") && s.mail.sent_to(email).len() == before + 1,
        json!([saved, held, appeared]),
    );
    if appeared {
        b.click(&page, &format!("{card} button:not(.primary)"))?;
    }
    let discarded = s.eventually(wait, || api.signed(&owner, "GET", &second, None).is_ok_and(|r| r.body["state"] == "discarded"));
    s.ok("discard in chat closes the draft without sending", discarded && s.mail.sent_to(email).len() == before + 1, review()?.body);
    let change = |mode: &str, recipients: Value| {
        let mut next = settings(true);
        next["replyMode"] = json!(mode);
        next["trustedRecipients"] = recipients;
        api.signed(&owner, "PUT", &path, Some(&next))
    };
    let invalid = change("trusted", json!(["broken"]))?;
    let both = change("trusted", json!([email, "@EXAMPLE.org"]))?;
    let third = incoming("trusted")?;
    let automatic = as_agent(s, 5, &third, &reply)?;
    let replay = as_agent(s, 6, &third, &reply)?;
    let sent = api.signed(&owner, "GET", &third, None)?;
    s.ok(
        "all recipients trusted sends immediately exactly once, including on agent retry",
        invalid.status == 400 && both.status == 200 && automatic.starts_with("fetched 200") && replay.starts_with("fetched 409")
            && sent.body["state"] == "sent" && s.mail.sent_to(email).len() == before + 2,
        json!([invalid.status, both.body["settings"], automatic, replay, sent.body]),
    );
    let anyone = change("anyone", json!([]))?;
    let fourth = incoming("anyone")?;
    let unrestricted = as_agent(s, 7, &fourth, &reply)?;
    let fifth = incoming("draft-only")?;
    let explicit = as_agent(s, 8, &fifth, &draft)?;
    let pending = review()?;
    let mut stale = anyone.body["settings"].clone();
    stale["allowedSenders"] = json!([]);
    let revoked = change("ask", json!([]))?;
    let conflict = api.signed(&owner, "PUT", &path, Some(&stale))?;
    s.ok(
        "an old sender-list edit cannot restore a revoked automatic reply grant",
        revoked.status == 200 && conflict.status == 409 && get()?.body["settings"]["replyMode"] == "ask",
        json!([revoked.status, conflict.body]),
    );
    let _ = change("anyone", json!([]))?;
    let disabled = api.signed(&owner, "PUT", &path, Some(&json!({"enabled":false,"chat":chat,"allowedSenders":[],"replyMode":"anyone"})))?;
    s.ok(
        "anyone mode sends replies but still honors explicit drafts and turning off resets the grant",
        anyone.status == 200 && unrestricted.starts_with("fetched 200") && explicit.starts_with("fetched 200")
            && api.signed(&owner, "GET", &fourth, None)?.body["state"] == "sent" && s.mail.sent_to(email).len() == before + 3
            && pending.body["message"]["draft"] == text && disabled.body["settings"]["replyMode"].is_null() && review()?.body["message"].is_null(),
        json!([unrestricted, explicit, pending.body, disabled.body]),
    );
    b.close(page)?;
    Ok(())
}
