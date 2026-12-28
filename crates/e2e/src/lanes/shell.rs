//! The shell's platform (docs/api.md): what its page
//! asks of the API and the fragments it frames.
//!
//! The shell is the platform's own page, so it calls the API with the
//! person's platform session rather than a key: only a same-origin request
//! that carries the shell's header (and, writing, the platform's Origin)
//! is taken that way; a fragment's page on the same site, or any other,
//! is not. A chat or an agent is a fragment on a blessed template
//! (decision 40), which the platform's release serves: its repo names the
//! template and holds only its face and data. A person's list says what
//! each fragment is (its kind) and its title.

use anyhow::{Context, Result};
use serde_json::{json, Value};

use crate::api::{Api, Call, Reply, Socket};
use crate::browser::{Browser, Page};
use crate::Suite;

/// A request as the shell's page sends it: the session cookie, the
/// shell's header, `Sec-Fetch-Site: same-origin`, and its Origin.
pub(super) fn shell(api: &Api, session: &str, method: &'static str, path: &str, body: Option<&Value>, extra: &[(&'static str, String)]) -> Result<Reply> {
    let mut headers: Vec<(&str, String)> = vec![("x-fragment-shell", "1".into()), ("sec-fetch-site", "same-origin".into()), ("origin", api.base.clone())];
    for (k, v) in extra {
        headers.retain(|(h, _)| h != k);
        headers.push((k, v.clone()));
    }
    api.call(Call {
        method,
        url: format!("{}{path}", api.base),
        body: body.map(|b| b.to_string().into_bytes()),
        content_type: body.map(|_| "application/json"),
        cookie: Some(format!("fragment_session={session}")),
        extra: headers.into_iter().filter(|(_, v)| !v.is_empty()).collect(),
        ..Call::default()
    })
}

/// A fragment's label: its name before its random suffix.
fn label_of(name: &str) -> &str {
    fragment_proto::split_fragment_name(name).map_or("", |(label, _)| label)
}

/// The person's own fragment labelled `label` (the shell names what it
/// makes from a label, with a random suffix), from their list.
fn own_named(api: &Api, session: &str, label: &str) -> Result<String> {
    let r = shell(api, session, "GET", "/api/fragments", None, &[])?;
    let list = r.body["fragments"].as_array().cloned().unwrap_or_default();
    let found = list.iter().find_map(|f| f["name"].as_str().filter(|n| f["role"] == "owner" && label_of(n) == label));
    found.map(str::to_string).with_context(|| format!("no fragment of theirs labelled {label}: {r}"))
}

pub fn shell_platform(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("shell", &[crate::Need::Fakes]) {
        return Ok(());
    }
    // Finite's about page, privacy policy and terms: pages for anyone,
    // signed out too, static (no script), never framed; each its title and
    // its heading
    let legal: Vec<(Reply, &str, &str)> = vec![
        (api.unsigned("GET", "/about", None)?, "About Finite", "About Finite"),
        (api.unsigned("GET", "/privacy", None)?, "Privacy · Finite", "Privacy"),
        (api.unsigned("GET", "/terms", None)?, "Terms of service · Finite", "Terms of service"),
    ];
    let shown = legal.iter().all(|(r, title, h1)| {
        let header = |name: &str| r.headers.get(name).and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
        r.status == 200
            && header("content-type").starts_with("text/html")
            && r.text.contains(&format!("<title>{title}</title>"))
            && r.text.contains(&format!("<h1>{h1}</h1>"))
            && r.text.contains("/__shell/fonts.css")
            && r.text.contains("/__shell/platform-pages.css")
            && r.text.contains("/__shell/legal.css")
            && !r.text.contains("<script")
            && header("content-security-policy").contains("frame-ancestors 'none'")
            && header("content-security-policy").contains("font-src 'self'")
    });
    // their stylesheets, their paper's edge, and the type they and the shell
    // share (fonts.css), the release's own; and the cell's pages'
    // base look and their card's script, which they link too
    let published = [
        "legal.css",
        "platform-pages.css",
        "fonts.css",
        "funnel-sans-400.ttf",
        "funnel-sans-500.ttf",
        "funnel-sans-600.ttf",
        "funnel-sans-700.ttf",
        "jetbrains-mono-400.woff2",
        "jetbrains-mono-500.woff2",
        "jetbrains-mono-600.woff2",
        "paper-edge.svg",
        "sheet.css",
        "platform-pages.js",
        "share-people.js",
    ]
        .iter()
        .map(|f| api.unsigned("GET", &format!("/__shell/{f}"), None).map(|r| (r.status, r.headers.get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string())))
        .collect::<Result<Vec<_>>>()?;
    let types = ["text/css", "text/css", "text/css", "font/ttf", "font/ttf", "font/ttf", "font/ttf", "font/woff2", "font/woff2", "font/woff2", "image/svg+xml", "text/css", "text/javascript", "text/javascript"];
    let typed = published.iter().zip(types).all(|((status, got), want)| *status == 200 && got.starts_with(want));
    s.ok(
        "Finite's about page (/about), privacy policy (/privacy) and terms (/terms) answer anyone, signed out: static pages with their titles, in the release's own type (their CSP allows its fonts), their stylesheets and paper published, never framed",
        shown && typed,
        json!({ "pages": legal.iter().map(|(r, title, _)| json!({ "title": title, "status": r.status, "head": r.text.chars().take(300).collect::<String>() })).collect::<Vec<_>>(), "published": published }),
    );

    let email = format!("shell-{}@e2e.test", crate::api::now_s());
    let session = api.sign_in(&email)?;

    // the shell's own requests act as the signed-in person
    let r = shell(api, &session, "GET", "/api/identities/me", None, &[])?;
    let id = r.body["id"].as_str().unwrap_or("").to_string();
    s.ok("the shell's page reads the API as its signed-in person, with no key", r.status == 200 && r.body["kind"] == "person", &r);
    s.ok("someone new is someone at once: their own npub, and their email", fragment_core::npub::is_identity(&id) && r.body["email"] == email.as_str(), &r);
    let r = shell(api, &session, "GET", "/api/identities/me", None, &[("x-fragment-shell", String::new())])?;
    s.ok("a request without the shell's header is no one's (401)", r.status == 401, &r);
    let r = shell(api, &session, "GET", "/api/identities/me", None, &[("sec-fetch-site", "same-site".into())])?;
    s.ok("nor one from another origin of the site, a fragment's page (401)", r.status == 401, &r);
    let r = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "nope" })), &[("origin", String::new())])?;
    s.ok("nor a write without the platform's Origin (401)", r.status == 401, &r);
    let r = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "nope" })), &[("origin", api.site_origin("x--k3x9"))])?;
    s.ok("nor a write from a fragment's origin (401)", r.status == 401, &r);
    let r = shell(api, "f".repeat(64).as_str(), "GET", "/api/identities/me", None, &[])?;
    s.ok("a session that is not one is refused (401)", r.status == 401, &r);
    let r = shell(api, &session, "POST", &format!("/api/identities/{id}/keys"), Some(&json!({ "proof": "x" })), &[])?;
    s.ok("a key is added only by a key you hold, never the shell's session", r.status == 401, &r);

    // a chat and an agent, on blessed templates
    let r = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "juniper", "template": "agent", "title": "Juniper" })), &[])?;
    let agent = r.body["name"].as_str().unwrap_or("").to_string();
    s.ok("the shell makes an agent fragment on the agent template, named from its label", r.status == 200 && label_of(&agent) == "juniper", &r);
    let landed = s.eventually(std::time::Duration::from_secs(30), || {
        shell(api, &session, "GET", "/api/fragments", None, &[]).is_ok_and(|r| {
            r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == agent.as_str() && f["kind"] == "agent" && f["title"] == "Juniper"))
        })
    });
    let list = shell(api, &session, "GET", "/api/fragments", None, &[])?;
    s.ok("the person's list says it is an agent, and its title", landed, &list);
    let manifest = shell(api, &session, "GET", &format!("/api/f/{agent}/file?path=fragment.json"), None, &[])?;
    let made = shell(api, &session, "GET", &format!("/api/f/{agent}/status"), None, &[])?;
    s.ok("it has no repo until its first file (the release's code runs it): no fragment.json of its own (404), and its status names no repo", manifest.status == 404 && made.body["repo"] == "", format!("{manifest} / {}", made.body["repo"]));
    let page = api.call(Call { method: "GET", url: api.site_url(&agent, ""), cookie: None, ..Call::default() })?;
    let owner_page = shell_site(s, api, &session, &agent, "")?;
    s.ok(
        "its page is the release's template, with its own title",
        owner_page.status == 200 && owner_page.text.contains("agent.js") && owner_page.text.contains(r#"og:title" content="Juniper""#),
        format!("{} / anonymous {}", owner_page.status, page.status),
    );
    let script = shell_site(s, api, &session, &agent, "agent.js")?;
    s.ok("and its script, from the release", script.status == 200 && script.text.contains("SOUL.md"), script.status);
    release_assets(s, api, &session, &agent)?;
    blessed_serves_no_page_of_its_own(s, api)?;
    let channels = shell(api, &session, "GET", &format!("/api/f/{agent}/channels"), None, &[])?;
    s.ok(
        "the template's channels run on it",
        channels.body["channels"].as_array().is_some_and(|c| c.iter().any(|c| c["name"] == "tasks")),
        &channels,
    );
    // its data is its own: a job, read from its repo by the release's page
    let r = shell(
        api,
        &session,
        "POST",
        &format!("/api/f/{agent}/files"),
        Some(&json!({ "files": [{ "path": "SOUL.md", "text": "Water the tomatoes.\n" }, { "path": "agent.json", "text": "{\"tier\":\"cheap\"}" }] })),
        &[],
    )?;
    let deploy = shell(api, &session, "POST", &format!("/api/f/{agent}/deploy"), Some(&json!({})), &[])?;
    s.ok("its job and settings are files of its own, deployed", r.status == 200 && deploy.status == 200, format!("{r} {deploy}"));
    let soul = shell_site(s, api, &session, &agent, "__file?path=SOUL.md")?;
    s.ok("which its page reads", soul.status == 200 && soul.text.contains("tomatoes"), soul.status);
    // an agent is no app: its deploys get no preview card (decision 31)
    let events = || shell(api, &session, "GET", &format!("/api/f/{agent}/events?tail=200"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let skipped = s.eventually(super::site::CARD_WAIT, || events()["events"].as_array().is_some_and(|l| l.iter().any(|e| e["kind"] == "card.skipped" && e["data"]["why"] == "not_an_app")));
    let card = shell(api, &session, "GET", &format!("/api/f/{agent}/card"), None, &[])?;
    s.ok("an agent fragment is not shot for a card (it is no app): 404", skipped && card.status == 404, format!("{card} | {}", events()));

    // code of its own is a fork's, refused while it names the template
    let r = shell(
        api,
        &session,
        "POST",
        &format!("/api/f/{agent}/files"),
        Some(&json!({ "files": [{ "path": "fragment.json", "text": "{\"template\":\"agent\",\"channels\":{\"x\":{\"read\":\"viewer\",\"post\":\"editor\"}}}" }] })),
        &[],
    )?;
    shell(api, &session, "POST", &format!("/api/f/{agent}/deploy"), Some(&json!({})), &[])?;
    let refused = s.eventually(std::time::Duration::from_secs(30), || {
        shell(api, &session, "GET", &format!("/api/f/{agent}/status"), None, &[]).is_ok_and(|r| r.body["code"]["error"].as_str().is_some_and(|e| e.contains("fork it")))
    });
    s.ok("a fragment on a template that declares code of its own is refused, saying to fork", r.status == 200 && refused, "");

    // connections (decisions 22 and 37): every provider the deployment
    // offers, its kind and the person's state there
    let status = |r: &Reply| r.body["providers"].as_array().and_then(|l| l.iter().find(|c| c["provider"] == crate::SWAP_CONNECTION)).map(|c| c["state"].clone());
    let r = shell(api, &session, "GET", "/api/connections", None, &[])?;
    let rows = r.body["providers"].as_array().cloned().unwrap_or_default();
    let row = |p: &str| rows.iter().find(|x| x["provider"] == p).cloned().unwrap_or(Value::Null);
    let keys = crate::SWAP_KEYS.iter().all(|(name, _, env)| {
        let k = row(name);
        // offered, with nothing to set; what a call costs is the price
        // book's, by the vendor's own number (FIN-616), not a row's
        k["kind"] == "operator" && k["state"] == "offered" && k["env"] == json!([env])
    });
    s.ok(
        "the shell lists every provider the deployment offers: the connection not connected yet, the operator's keys offered, own keys not set (one signed in to, with its models)",
        status(&r) == Some(json!("not_connected"))
            && row(crate::SWAP_CONNECTION)["kind"] == "connection"
            && keys
            && row(crate::SWAP_OWN)["state"] == "not_set"
            && row(crate::SWAP_ROUTER)["state"] == "not_set"
            && row(crate::SWAP_ROUTER)["signIn"]["manage"].is_string()
            && row(crate::SWAP_ROUTER)["models"].as_array().is_some_and(|m| !m.is_empty())
            && row(crate::SLACK_SHAPED)["kind"] == "connection"
            && rows.len() == crate::SWAP_KEYS.len() + 8,
        &r,
    );
    let r = shell(api, &session, "POST", "/api/connections/perplexity/authorize", Some(&json!({})), &[])?;
    s.ok("an operator key is no connection to authorize (400)", r.status == 400, &r);
    let r = shell(api, &session, "POST", &format!("/api/connections/{}/authorize", crate::SWAP_CONNECTION), Some(&json!({})), &[])?;
    s.ok("a connection without browser-bound OAuth configured fails closed", r.status >= 400 && r.body["url"].is_null(), &r);
    // The connections lane exercises the browser-bound import. This lane
    // tests the shell's read of an existing account at its vendor boundary.
    s.workos.connect(&email, crate::SWAP_CONNECTION, true);
    let r = shell(api, &session, "GET", "/api/connections", None, &[])?;
    s.ok("the shell reads the connected account without issuing consent", status(&r) == Some(json!("connected")), &r);
    let r = shell(api, &session, "POST", "/api/connections/notion/authorize", Some(&json!({})), &[])?;
    s.ok("a provider the deployment does not offer is none to connect (404)", r.status == 404, &r);

    // a template that is not blessed is copied, and the title its maker
    // gives it is its fragment.json's, over the template's: the face every
    // member's list shows
    let r = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "orchard", "template": "todo", "title": "Orchard rota" })), &[])?;
    let todo = r.body["name"].as_str().unwrap_or("").to_string();
    let titled = s.eventually(std::time::Duration::from_secs(30), || {
        shell(api, &session, "GET", "/api/fragments", None, &[]).is_ok_and(|r| r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == todo.as_str() && f["title"] == "Orchard rota")))
    });
    let manifest = shell(api, &session, "GET", &format!("/api/f/{todo}/manifest"), None, &[])?;
    s.ok(
        "a copied template's fragment takes the title its maker gives it, over the template's, and its list says so",
        r.status == 200 && titled && manifest.body["meta"]["title"] == "Orchard rota" && manifest.body["meta"]["description"].as_str().is_some_and(|d| d.contains("todo")) && manifest.body["operations"]["add"].is_object(),
        &manifest,
    );
    let r = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "bare", "title": "Bare" })), &[])?;
    s.ok("a title needs a template: a fragment made bare says its own in fragment.json (400)", r.status == 400, &r);
    let r = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "lab", "template": "nope" })), &[])?;
    s.ok("a template that is none is refused, naming the blessed ones", r.status == 400 && r.text.contains("agent"), &r);
    search_and_archive(s, api, &session)?;
    dock_choice(s, api, &session)?;
    pin_choice(s, api, &session)?;
    search_follows_reading(s, api)?;
    unread_and_seen(s, api, &session)?;
    list_watch(s, api, &session, &id)
}

/// A chat's `unread` in a person's list (docs/api.md, Control API): the
/// messages their search holds after the last they marked seen (`PUT
/// /api/fragments/{name}/seen`), each person's own. Valid: a chat counts
/// every message before any mark (the person's own from elsewhere too),
/// a mark clears it and tells their open shell, a new message counts one;
/// another member's count is theirs alone. Replay: a mark again answers
/// the same. Invalid: a body, a name that is none, a bare label, a
/// fragment not theirs, no one. A new join starts a fresh count.
fn unread_and_seen(s: &mut Suite, api: &Api, session: &str) -> Result<()> {
    let r = shell(api, session, "POST", "/api/fragments", Some(&json!({ "label": "unread-talk", "template": "chat", "title": "Unread talk" })), &[])?;
    let chat = r.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200, "making the chat: {r}");
    let post = |id: &str, text: &str| shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": id, "body": { "text": text } })), &[]);
    let took = s.eventually(SEARCH_WAIT, || post("u1", "first of three").is_ok_and(|r| r.status == 200));
    anyhow::ensure!(took && post("u2", "second of three")?.status == 200, "posting to the chat");
    let row_in = |r: &Reply| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == chat.as_str()).cloned()).unwrap_or(Value::Null);
    let mine = || shell(api, session, "GET", "/api/fragments", None, &[]).map(|r| row_in(&r)).unwrap_or(Value::Null);
    let counted = s.eventually(SEARCH_WAIT, || mine()["unread"] == 2);
    s.ok("a chat counts the messages its person's search holds, before any mark: two (their own, from elsewhere, too)", counted, mine());

    // marked seen: nothing unread, and their open shell is told
    let url = format!("{}/api/fragments/watch", api.base);
    let mut tab = watching(Socket::connect(api, &url, None, Some(&format!("fragment_session={session}")), Some(&api.base)).map(|(socket, _)| socket));
    let seen = |extra: Option<&Value>| shell(api, session, "PUT", &format!("/api/fragments/{chat}/seen"), extra, &[]);
    let r = seen(None)?;
    let told_it = told(&mut tab);
    s.ok(
        "PUT …/seen marks it: {name, unread: 0}, its row counts nothing (left out), and their open shell is told",
        r.status == 200 && r.body == json!({ "name": chat, "unread": 0 }) && mine()["unread"].is_null() && told_it == json!({ "type": "changed" }),
        json!([r.body, mine(), told_it]),
    );
    let again = seen(None)?;
    s.ok("marking it again answers the same", again.status == 200 && again.body == r.body, &again);
    if let Ok(w) = tab {
        w.close();
    }
    anyhow::ensure!(post("u3", "third of three")?.status == 200, "posting again");
    let one = s.eventually(SEARCH_WAIT, || mine()["unread"] == 1);
    s.ok("a message after the mark counts one", one, mine());

    // Each person's own: only the fourth message reaches a new member.
    let member = api.person()?;
    let member_id = api.identity(&member)?;
    let r = api.share(&chat, &member_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "adding the member: {r}");
    let theirs = || api.signed(&member, "GET", "/api/fragments", None).map(|r| row_in(&r)).unwrap_or(Value::Null);
    anyhow::ensure!(post("u4", "after joining")?.status == 200, "posting after joining");
    let counted = s.eventually(SEARCH_WAIT, || theirs()["unread"] == 1 && mine()["unread"] == 2);
    let r = api.signed(&member, "PUT", &format!("/api/fragments/{chat}/seen"), None)?;
    s.ok(
        "a member counts only the message after joining and marking it seen leaves the other person's two",
        counted && r.status == 200 && theirs()["unread"].is_null() && mine()["unread"] == 2,
        json!({ "theirs": theirs(), "mine": mine(), "mark": r.body }),
    );
    // Leaving drops their mark. A previous delivery stays out of the count.
    let out = shell(api, session, "DELETE", &format!("/api/f/{chat}/members/{member_id}"), None, &[])?;
    let back = api.share(&chat, &member_id, "viewer")?;
    let fresh = theirs();
    s.ok("removed and added again, the member starts with nothing unread", out.status == 200 && back.status == 200 && !fresh.is_null() && fresh["unread"].is_null(), fresh);

    // refused: a body, no name, a bare label, not theirs, no one
    let body = seen(Some(&json!({ "n": 1 })))?;
    s.ok("a mark takes no body (400)", body.status == 400, &body);
    let r = shell(api, session, "PUT", "/api/fragments/Not%20A%20Name/seen", None, &[])?;
    s.ok("a name that is none is refused (400)", r.status == 400, &r);
    let r = shell(api, session, "PUT", "/api/fragments/unread-talk/seen", None, &[])?;
    s.ok("a bare label names nothing here (404)", r.status == 404 && r.message().contains("in full"), &r);
    let outsider = api.person()?;
    let r = api.signed(&outsider, "PUT", &format!("/api/fragments/{chat}/seen"), None)?;
    s.ok("a fragment they are not in is none of theirs to mark (404)", r.status == 404, &r);
    let r = api.call(Call { method: "PUT", url: format!("{}/api/fragments/{chat}/seen", api.base), ..Call::default() })?;
    s.ok("and no one unsigned marks anything (401)", r.status == 401, &r);
    Ok(())
}

/// A watch socket of a person's list, past its `hello`; or why not (the
/// refusal's status is in it).
pub(crate) fn watching(socket: Result<Socket>) -> Result<Socket, String> {
    socket.and_then(|mut w| w.expect("hello").map(|_| w)).map_err(|e| format!("{e:#}"))
}

/// The next frame a watch socket was sent, or why none came (its read
/// waits 5 s: a change reaches it in the request that made it).
pub(crate) fn told(w: &mut Result<Socket, String>) -> Value {
    match w {
        Ok(w) => w.next().unwrap_or_else(|e| json!(format!("{e:#}"))),
        Err(why) => json!(why.clone()),
    }
}

/// The person's list, watched (`GET /api/fragments/watch`; Paul on p5,
/// 2026-10-05: an app his agent made did not show in his sidebar until he
/// reloaded). Their Principal tells each socket only that the list
/// changed, and the page reads it again. Valid: the shell's socket (its
/// session, from the platform's own page) is told of a fragment made, one
/// shared with them by someone else, an invite to their email (as
/// `invited`) and their yes to it, an archive, a removal and a delete;
/// a second tab's is told too, and a key's (the CLI's) of its own list.
/// Invalid: the session from any other page (no Origin, a fragment's), no
/// one, or no upgrade. Its frame names nothing. Past the most sockets a
/// list holds, one more is refused (429).
fn list_watch(s: &mut Suite, api: &Api, session: &str, id: &str) -> Result<()> {
    let url = format!("{}/api/fragments/watch", api.base);
    let cookie = format!("fragment_session={session}");
    let page = |origin: Option<&str>| Socket::connect(api, &url, None, Some(&cookie), origin).map(|(socket, _)| socket);
    let changed = json!({ "type": "changed" });
    let mut tab = watching(page(Some(&api.base)));
    let mut second = watching(page(Some(&api.base)));
    s.ok("the shell's page watches the person's list: a socket with its session, from the platform's own page", tab.is_ok() && second.is_ok(), json!([tab.as_ref().err(), second.as_ref().err()]));
    let r = shell(api, session, "POST", "/api/fragments", Some(&json!({ "label": "watched" })), &[])?;
    let made = r.body["name"].as_str().unwrap_or("").to_string();
    let (one, two) = (told(&mut tab), told(&mut second));
    s.ok("a fragment made is told to it at once, and to a second tab's, naming nothing", r.status == 200 && one == changed && two == changed, json!([r.status, one, two]));

    // someone else's fragment, shared with them; the CLI's socket is a key's
    let other = api.person()?;
    let mut cli = watching(Socket::connect(api, &url, Some(&other), None, None).map(|(socket, _)| socket));
    let theirs = s.named(api, &other, "lent")?;
    let r = api.create(&other, &theirs)?;
    let own = told(&mut cli);
    s.ok("a key's socket (the CLI's, naming no page) watches its own list: told of a fragment it made", r.status == 200 && own == changed, json!([r.status, own]));
    let r = api.share(&theirs, id, "viewer")?;
    let shared = told(&mut tab);
    let list = shell(api, session, "GET", "/api/fragments", None, &[])?;
    let listed = list.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == theirs.as_str() && f["role"] == "viewer"));
    s.ok("one someone else shares with them is told, and their list then has it", r.status == 200 && shared == changed && listed, json!([r.status, shared, list.body]));

    // an invite to their email waits for their yes (decision 63): it is
    // told as `changed`, naming nothing, to every tab (an invite is one of
    // their notices: FIN-458), and the shell reads what it is told then;
    // their yes, the shell's with its session, is a share like any, told as
    // a change of their list
    let me = shell(api, session, "GET", "/api/identities/me", None, &[])?;
    let email = me.body["email"].as_str().unwrap_or("").to_string();
    // (the second tab was told of the share above too: its frame read here)
    let shared_too = told(&mut second);
    let asks = s.named(api, &other, "asks")?;
    let r = api.create(&other, &asks)?;
    // the registry tells the one frame for its notices (`invited` before FIN-458)
    let invited = json!({ "type": "changed" });
    let r2 = api.signed(&other, "POST", &format!("/api/f/{asks}/invites"), Some(&json!({ "email": email, "role": "viewer" })))?;
    let (one, two) = (told(&mut tab), told(&mut second));
    let seen = shell(api, session, "GET", "/api/invites", None, &[])?;
    let waits = seen.body["invites"].as_array().is_some_and(|l| l.iter().any(|i| i["fragment"] == asks.as_str() && i["email"] == email.as_str()));
    let told_them = shell(api, session, "GET", "/api/notices", None, &[])?;
    let noticed = told_them.body["notices"].as_array().is_some_and(|l| l.iter().any(|n| n["id"] == format!("invite:{asks}").as_str() && n["actions"][0]["post"] == format!("/api/invites/{asks}/accept").as_str()));
    s.ok(
        "an invite to their email is told to every tab as `changed`, naming nothing, and the shell then reads it with its session: a notice of theirs (GET /api/notices), with its Accept",
        shared_too == changed && r.status == 200 && r2.status == 200 && !r2.body["invited"].is_null() && one == invited && two == invited && waits && noticed,
        json!([shared_too, r2.body, one, two, seen.body, told_them.body]),
    );
    let yes = shell(api, session, "POST", &format!("/api/invites/{asks}/accept"), Some(&json!({})), &[])?;
    let (one, two) = (told(&mut tab), told(&mut second));
    let (one_more, two_more) = (told(&mut tab), told(&mut second));
    let list = shell(api, session, "GET", "/api/fragments", None, &[])?;
    let listed = list.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == asks.as_str() && f["role"] == "viewer"));
    s.ok(
        "their yes, the shell's with its session, is a share like any: told as a change of their list, which has it; and again as their notices changed, so another tab drops it",
        yes.status == 200 && one == changed && two == changed && one_more == invited && two_more == invited && listed,
        json!([yes.body, one, two, one_more, two_more]),
    );
    // their no, in one tab: every tab is told, and it waits no more
    let declined = s.named(api, &other, "asks-again")?;
    let r = api.create(&other, &declined)?;
    let r2 = api.signed(&other, "POST", &format!("/api/f/{declined}/invites"), Some(&json!({ "email": email, "role": "editor" })))?;
    let (_, _) = (told(&mut tab), told(&mut second));
    let no = shell(api, session, "POST", &format!("/api/invites/{declined}/decline"), Some(&json!({})), &[])?;
    let (one, two) = (told(&mut tab), told(&mut second));
    let seen = shell(api, session, "GET", "/api/invites", None, &[])?;
    let gone = seen.body["invites"].as_array().is_some_and(|l| !l.iter().any(|i| i["fragment"] == declined.as_str()));
    s.ok(
        "their no, in one tab, is told to every tab as `changed` at once, and the invite waits no more",
        r.status == 200 && r2.status == 200 && no.status == 200 && one == invited && two == invited && gone,
        json!([no.body, one, two, seen.body]),
    );
    // an invite to a fragment deleted meanwhile goes from every tab too
    let r2 = api.signed(&other, "POST", &format!("/api/f/{declined}/invites"), Some(&json!({ "email": email, "role": "viewer" })))?;
    let (_, _) = (told(&mut tab), told(&mut second));
    let deleted = api.signed(&other, "DELETE", &format!("/api/f/{declined}"), None)?;
    let (one, two) = (told(&mut tab), told(&mut second));
    let seen = shell(api, session, "GET", "/api/invites", None, &[])?;
    let gone = seen.body["invites"].as_array().is_some_and(|l| !l.iter().any(|i| i["fragment"] == declined.as_str()));
    s.ok(
        "an invite to a fragment its owner deletes is told to every tab as `changed`, and waits no more",
        r2.status == 200 && deleted.status == 200 && one == invited && two == invited && gone,
        json!([deleted.body, one, two, seen.body]),
    );
    let r = shell(api, session, "PUT", &format!("/api/fragments/{made}/archived"), Some(&json!({ "archived": true })), &[])?;
    let (one, two) = (told(&mut tab), told(&mut second));
    s.ok("an archive in one tab is told to every tab", r.status == 200 && one == changed && two == changed, json!([r.status, one, two]));
    let r = shell(api, session, "PUT", &format!("/api/fragments/{made}/dock"), Some(&json!({ "dock": false })), &[])?;
    let (one, two) = (told(&mut tab), told(&mut second));
    s.ok("and an app taken off the dock in one tab", r.status == 200 && one == changed && two == changed, json!([r.status, one, two]));
    let r = api.signed(&other, "DELETE", &format!("/api/f/{theirs}/members/{id}"), None)?;
    let removed = told(&mut tab);
    s.ok("their removal from someone else's is told", r.status == 200 && removed == changed, json!([r.status, removed]));
    let r = shell(api, session, "DELETE", &format!("/api/f/{made}"), None, &[])?;
    let deleted = told(&mut tab);
    s.ok("and a delete of their own", r.status == 200 && deleted == changed, json!([r.status, deleted]));

    // a page that is not the platform's own, or no one, watches nothing
    let refused = |socket: Result<Socket>| watching(socket).err().unwrap_or_else(|| "opened".into());
    let unnamed = refused(page(None));
    s.ok("the session from an upgrade that names no page is no one's (401)", unnamed.contains("401"), &unnamed);
    let fragment = refused(page(Some(&api.site_origin("x--k3x9"))));
    s.ok("nor from a fragment's page, one site with the platform (401)", fragment.contains("401"), &fragment);
    let nobody = refused(Socket::connect(api, &url, None, None, Some(&api.base)).map(|(socket, _)| socket));
    s.ok("and no one watches no list (401)", nobody.contains("401"), &nobody);
    let r = shell(api, session, "GET", "/api/fragments/watch", None, &[])?;
    s.ok("it is a socket: a request without the upgrade is refused (400)", r.status == 400, &r);

    // a list holds at most LIST_WATCHERS_MAX sockets (two are open)
    let mut more = vec![];
    for _ in 2..fragment_proto::limits::LIST_WATCHERS_MAX {
        more.push(watching(page(Some(&api.base))));
    }
    let past = refused(page(Some(&api.base)));
    s.ok(
        &format!("a list holds {} sockets at most: one more is refused (429)", fragment_proto::limits::LIST_WATCHERS_MAX),
        more.iter().all(Result::is_ok) && past.contains("429"),
        json!({ "opened": more.iter().filter(|w| w.is_ok()).count(), "past": past }),
    );
    for w in more.into_iter().chain([tab, second, cli]).flatten() {
        w.close();
    }
    Ok(())
}

/// How long a message takes to reach a person's search: its fragment's
/// alarm sends it, and a backoff waits on a list that holds no role yet.
const SEARCH_WAIT: std::time::Duration = std::time::Duration::from_secs(30);
/// The first chat's title (cell/shell/shell.js, `FIRST_CHAT`): its own,
/// never its agent's name.
const FIRST_CHAT: &str = "Your first chat";

/// A search's message hits in `fragment`.
fn hits_in(r: &Reply, fragment: &str) -> Vec<Value> {
    r.body["messages"].as_array().map(|l| l.iter().filter(|m| m["fragment"] == fragment).cloned().collect()).unwrap_or_default()
}

/// `q`, as a URL's query value.
fn query(q: &str) -> String {
    crate::api::url_enc(q)
}

/// Search (decision 9) and archiving, the person's own view (docs/api.md,
/// Search): a message's words find it, for the chat's people only, in
/// including received copies after leaving; a query is words, never FTS5 syntax; a
/// person archives a fragment for themselves alone, twice the same as
/// once, and only one of theirs; a chat's row names its agents and shows
/// its newest message from each person's own search, so the shell's
/// sidebar is one read, told when a new message comes. Goal: the person's list is a fenced
/// projection (lesson 12). Method: three people (the shell's person, a
/// member who is removed and comes back, and an outsider with a chat of
/// their own), each asking their own list through the API.
fn search_and_archive(s: &mut Suite, api: &Api, session: &str) -> Result<()> {
    let r = shell(api, session, "POST", "/api/fragments", Some(&json!({ "label": "garden-talk", "template": "chat", "title": "Garden talk" })), &[])?;
    let chat = r.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && label_of(&chat) == "garden-talk", "making the chat: {r}");
    let said = "Our tomatoes need water every Tuesday";
    let post = |id: &str, channel: &str, body: Value| shell(api, session, "POST", &format!("/api/f/{chat}/channels/{channel}"), Some(&json!({ "id": id, "body": body })), &[]);
    // the template's channels are the chat's as soon as it installs
    let took = s.eventually(SEARCH_WAIT, || post("m1", "chat", json!({ "text": said })).is_ok_and(|r| r.status == 200));
    let posted = post("m1", "chat", json!({ "text": said }))?;
    anyhow::ensure!(took && posted.body["replayed"] == true, "posting to the chat: {posted}");
    let seq = posted.body["record"]["seq"].as_i64().unwrap_or(0);
    // a record that is no message (an agent's step, a page's own kind) is
    // never searched. A step is no person's to post (`work` is its agents':
    // 403), so an agent of another person's, in the chat a moment, posts it.
    let step = post("w1", "work", json!({ "kind": "turn.step", "turn": "t1", "step": 1, "text": "zucchini plans" }))?;
    anyhow::ensure!(step.status == 403, "a person's step is refused: {step}");
    // (in a chat of their own: the first agent a chat takes is its own, for good)
    let r = shell(api, session, "POST", "/api/fragments", Some(&json!({ "label": "garden-steps", "template": "chat", "title": "Garden steps" })), &[])?;
    let steps = r.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200, "making the steps' chat: {r}");
    let gardener = api.person()?;
    let (hand, hand_id) = super::delegation::agent_of(api, &gardener)?;
    let joined = api.share(&steps, &hand_id, "editor")?;
    anyhow::ensure!(joined.status == 200, "an agent joins the chat: {joined}");
    let step = api.signed(&hand, "POST", &format!("/api/f/{steps}/channels/work"), Some(&json!({ "id": "w1", "body": { "kind": "turn.step", "turn": "t1", "step": 1, "text": "zucchini plans" } })))?;
    anyhow::ensure!(step.status == 200, "the agent posts its step: {step}");
    let own = post("w2", "chat", json!({ "kind": "garden.note", "text": "zucchini cuttings" }))?;
    anyhow::ensure!(own.status == 200, "posting a page's own record: {own}");
    let search = |q: &str| shell(api, session, "GET", &format!("/api/search?q={}", query(q)), None, &[]);

    // a message's words find it, newest first, with where it is and a snippet
    let found = s.eventually(SEARCH_WAIT, || search("tomatoes").is_ok_and(|r| !hits_in(&r, &chat).is_empty()));
    let r = search("tomatoes")?;
    let hit = hits_in(&r, &chat).first().cloned().unwrap_or_default();
    s.ok(
        "search finds a message by its words: its chat, channel, record and a snippet",
        found && r.status == 200 && hit["channel"] == "chat" && hit["seq"] == seq && hit["at"].is_i64() && hit["snippet"].as_str().is_some_and(|t| t.contains("tomatoes")),
        &r,
    );
    let r = search("TOMAT tues")?;
    s.ok("every word, ignoring case, each a prefix", hits_in(&r, &chat).len() == 1, &r);

    // the chat's row in the person's list shows its newest message, from
    // their search, and their open shell is told when a new one arrives
    let row = |r: &Reply| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == chat.as_str()).cloned()).unwrap_or(Value::Null);
    let mine = || shell(api, session, "GET", "/api/fragments", None, &[]);
    let r = mine()?;
    s.ok(
        "the chat's row shows its newest message (the agent's step after it is none), and when it was said (previewAt: its record's time)",
        row(&r)["preview"] == said && row(&r)["previewAt"] == posted.body["record"]["at"] && posted.body["record"]["at"].is_i64(),
        &r,
    );
    let url = format!("{}/api/fragments/watch", api.base);
    let mut tab = watching(Socket::connect(api, &url, None, Some(&format!("fragment_session={session}")), Some(&api.base)).map(|(socket, _)| socket));
    if let Ok(w) = tab.as_mut() {
        w.patience(SEARCH_WAIT)?;
    }
    let basil = post("m2", "chat", json!({ "text": "Basil wants water too" }))?;
    anyhow::ensure!(basil.status == 200, "posting again: {basil}");
    let told_new = told(&mut tab);
    let r = mine()?;
    s.ok(
        "a new message is told to the person's open shell, and their list's row then shows it",
        told_new == json!({ "type": "changed" }) && row(&r)["preview"] == "Basil wants water too" && row(&r)["previewAt"] == basil.body["record"]["at"],
        json!([told_new, row(&r)]),
    );
    if let Ok(w) = tab {
        w.close();
    }
    let both = s.eventually(SEARCH_WAIT, || search("water").is_ok_and(|r| hits_in(&r, &chat).len() == 2));
    let r = search("water")?;
    let snippets: Vec<Value> = hits_in(&r, &chat).iter().map(|h| h["snippet"].clone()).collect();
    s.ok("two messages are two hits, the newest first, each with its own snippet", both && snippets == [json!("Basil wants water too"), json!(said)], &r);
    let r = search("tomatoes zucchini")?;
    s.ok("a word the message lacks finds nothing (an agent's step is not searched)", r.status == 200 && hits_in(&r, &chat).is_empty(), &r);
    let r = search("zucchini")?;
    s.ok("nor is a record that is no message (a step, a page's own record)", r.status == 200 && hits_in(&r, &chat).is_empty() && hits_in(&r, &steps).is_empty(), &r);
    let gone = shell(api, session, "DELETE", &format!("/api/f/{steps}"), None, &[])?;
    anyhow::ensure!(gone.status == 200, "deleting the steps' chat: {gone}");
    let r = search("cuttings")?;
    s.ok("a page's own record's words find nothing either", r.status == 200 && hits_in(&r, &chat).is_empty(), &r);
    let r = search("garden")?;
    let titled = r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == chat.as_str() && f["kind"] == "chat" && f["title"] == "Garden talk"));
    s.ok("a fragment's title finds it, before any message", titled, &r);

    // FTS5's syntax in a query is words, never operators
    let r = search("tomatoes OR zucchini")?;
    s.ok("OR in a query is a word: no message has it, so nothing matches", r.status == 200 && hits_in(&r, &chat).is_empty(), &r);
    let r = search("\"tomat")?;
    s.ok("an unbalanced quote is text", r.status == 200 && hits_in(&r, &chat).len() == 1, &r);
    for q in ["NOT tomatoes", "text:tomatoes", "NEAR(tomatoes water)", "tomatoes AND", "*", "^water", "(", "{text}: water"] {
        let r = search(q)?;
        s.ok(&format!("{q:?} is a query like any other (200, no FTS5 error)"), r.status == 200 && r.body["messages"].is_array(), &r);
    }
    let r = shell(api, session, "GET", &format!("/api/search?q={}", "x".repeat(fragment_proto::limits::SEARCH_QUERY_MAX_BYTES + 1)), None, &[])?;
    s.ok("a query past its length is refused (400)", r.status == 400, &r);
    let r = shell(api, session, "GET", "/api/search", None, &[])?;
    s.ok("a search names its query (400)", r.status == 400, &r);
    let r = shell(api, session, "GET", "/api/search?q=a&q=b", None, &[])?;
    s.ok("once (400)", r.status == 400, &r);
    let r = api.call(Call { method: "GET", url: format!("{}/api/search?q=tomatoes", api.base), ..Call::default() })?;
    s.ok("and no one unsigned searches (401)", r.status == 401, &r);

    // Wait for a positive hit after joining before checking the older message.
    let member = api.person()?;
    let outsider = api.person()?;
    let member_id = api.identity(&member)?;
    let r = api.share(&chat, &member_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "adding the member: {r}");
    let theirs = |keys: &fragment_nip98::Keys, q: &str| api.signed(keys, "GET", &format!("/api/search?q={}", query(q)), None);
    anyhow::ensure!(post("m3", "chat", json!({ "text": "Peppers need compost" }))?.status == 200, "posting after joining");
    let found = s.eventually(SEARCH_WAIT, || theirs(&member, "peppers").is_ok_and(|r| hits_in(&r, &chat).len() == 1));
    let before = theirs(&member, "tomatoes")?;
    s.ok("a new member finds messages starting at their join", found && before.status == 200 && hits_in(&before, &chat).is_empty(), &before);

    // the chat's agents, the first added first, are named in every member's
    // row (agents of someone in no part of it, by a lever: a member's own
    // come in with them, decision 64, and leave with them)
    let rows = || -> Result<(Value, Value)> { Ok((row(&mine()?), row(&api.signed(&member, "GET", "/api/fragments", None)?))) };
    let (_, lead) = super::delegation::agent_of(api, &outsider)?;
    let (_, second) = super::delegation::agent_of(api, &outsider)?;
    let added = [&lead, &second].map(|a| api.share(&chat, a, "viewer"));
    let (my_row, their_row) = rows()?;
    s.ok(
        "agents added are named in every member's row, the first added first; the member's row shows the newest message from their own search",
        added.iter().all(|r| r.as_ref().is_ok_and(|r| r.status == 200))
            && my_row["agents"] == json!([lead, second])
            && their_row["agents"] == json!([lead, second])
            && their_row["preview"] == "Peppers need compost",
        json!([my_row, their_row]),
    );
    let removed = shell(api, session, "DELETE", &format!("/api/f/{chat}/members/{second}"), None, &[])?;
    let (my_row, their_row) = rows()?;
    s.ok("the second removed, every row names the lead left", removed.status == 200 && my_row["agents"] == json!([lead]) && their_row["agents"] == json!([lead]), json!([my_row, their_row]));
    // the lead is the chat's own agent: its owner keeps it (members.rs `chat_agent`)
    let refused = shell(api, session, "DELETE", &format!("/api/f/{chat}/members/{lead}"), None, &[])?;
    let (my_row, their_row) = rows()?;
    s.ok(
        "the lead, the chat's own agent, is not removed (400, saying why), and every row still names it",
        refused.status == 400 && refused.message().contains("this chat's own agent") && my_row["agents"] == json!([lead]) && their_row["agents"] == json!([lead]),
        json!([refused.body, my_row, their_row]),
    );
    let own = s.named(api, &outsider, "plot")?;
    let r = api.create_with(&outsider, json!({ "name": own, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "the outsider's chat: {r}");
    let mine = api.signed(&outsider, "POST", &format!("/api/f/{own}/channels/chat"), Some(&json!({ "id": "o1", "body": { "text": "my tomatoes are fine" } })));
    let theirs_found = s.eventually(SEARCH_WAIT, || theirs(&outsider, "tomatoes").is_ok_and(|r| !hits_in(&r, &own).is_empty()));
    let r = theirs(&outsider, "tomatoes")?;
    s.ok(
        "someone not in the chat finds their own message, never the chat's",
        mine.is_ok_and(|m| m.status == 200) && theirs_found && hits_in(&r, &chat).is_empty(),
        &r,
    );
    let r = search("tomatoes")?;
    s.ok("nor does the chat's person find the outsider's", hits_in(&r, &own).is_empty() && hits_in(&r, &chat).len() == 1, &r);

    // archiving: the person's own view, and only of what they hold a role on
    let archived = |r: &Reply, name: &str| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == name).map(|f| f["archived"] == true));
    let list = |keys: Option<&fragment_nip98::Keys>| match keys {
        Some(k) => api.signed(k, "GET", "/api/fragments", None),
        None => shell(api, session, "GET", "/api/fragments", None, &[]),
    };
    let archive = |name: &str, body: Value| shell(api, session, "PUT", &format!("/api/fragments/{name}/archived"), Some(&body), &[]);
    let r = archive(&chat, json!({ "archived": true }))?;
    s.ok("the person archives a chat of theirs", r.status == 200 && r.body == json!({ "name": chat, "archived": true }), &r);
    let again = archive(&chat, json!({ "archived": true }))?;
    s.ok("archiving it again is the same", again.status == 200 && again.body == r.body, &again);
    let mine = list(None)?;
    s.ok("their list says it is archived", archived(&mine, &chat) == Some(true), &mine);
    let member_list = list(Some(&member))?;
    s.ok("a member's list does not", archived(&member_list, &chat) == Some(false), &member_list);
    let r = search("tomatoes")?;
    let r2 = search("garden")?;
    let titled = r2.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == chat.as_str() && f["archived"] == true));
    s.ok("search still finds it, and its messages, saying it is archived", hits_in(&r, &chat).len() == 1 && titled, &r2);
    let r = api.signed(&member, "PUT", &format!("/api/fragments/{chat}/archived"), Some(&json!({ "archived": true })))?;
    let unarchived = archive(&chat, json!({ "archived": false }))?;
    let (mine, member_list) = (list(None)?, list(Some(&member))?);
    s.ok(
        "the member archives it for themselves: the person unarchives it, and each list keeps its own",
        r.status == 200 && unarchived.status == 200 && archived(&mine, &chat) == Some(false) && archived(&member_list, &chat) == Some(true),
        json!({ "mine": archived(&mine, &chat), "member's": archived(&member_list, &chat) }),
    );
    let r = archive("garden-talk", json!({ "archived": true }))?;
    s.ok("a bare label names nothing here (404): a fragment is named in full", r.status == 404 && r.message().contains("in full"), &r);
    let r = archive(&own, json!({ "archived": true }))?;
    s.ok("a fragment they are not in is none of theirs to archive (404)", r.status == 404, &r);
    let r = archive("nothing-here--k3x9", json!({ "archived": true }))?;
    s.ok("nor one that does not exist (404)", r.status == 404, &r);
    let r = archive("Not A Name", json!({ "archived": true }))?;
    s.ok("a name that is none is refused (400)", r.status == 400, &r);
    let r = archive(&chat, json!({}))?;
    let r2 = archive(&chat, json!({ "archived": "yes" }))?;
    s.ok("a body without `archived`, or not a boolean, is refused (400)", r.status == 400 && r2.status == 400, format!("{r} {r2}"));

    // Removal takes away the chat, but leaves the person's received copy.
    let r = shell(api, session, "DELETE", &format!("/api/f/{chat}/members/{member_id}"), None, &[])?;
    anyhow::ensure!(r.status == 200, "removing the member: {r}");
    let gone = s.eventually(SEARCH_WAIT, || list(Some(&member)).is_ok_and(|r| r.status == 200 && row(&r).is_null()));
    let r = theirs(&member, "garden")?;
    let titled = r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["name"] == chat.as_str()));
    let read = api.signed(&member, "GET", &format!("/api/f/{chat}/channels/chat"), None)?;
    let kept = theirs(&member, "peppers")?;
    s.ok("a removed member keeps received words without the title, list row or channel access",
        gone && r.status == 200 && !titled && matches!(read.status, 403 | 404) && hits_in(&kept, &chat).len() == 1 && hits_in(&kept, &chat)[0]["retained"] == true,
        json!([read.status, r.body, kept.body]));
    let r = api.signed(&member, "PUT", &format!("/api/fragments/{chat}/archived"), Some(&json!({ "archived": false })))?;
    s.ok("nor may they archive it now (404)", r.status == 404, &r);
    anyhow::ensure!(post("m4", "chat", json!({ "text": "Squash while away" }))?.status == 200, "posting during absence");
    let r = api.share(&chat, &member_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "adding the member again: {r}");
    let fresh = row(&list(Some(&member))?);
    s.ok("a previous membership adds no preview or unread messages on rejoin", fresh["preview"].is_null() && fresh["unread"].as_i64().unwrap_or(0) == 0 && !fresh.is_null(), &fresh);
    anyhow::ensure!(post("m5", "chat", json!({ "text": "Carrots after rejoining" }))?.status == 200, "posting after rejoin");
    let back = s.eventually(SEARCH_WAIT, || theirs(&member, "carrots").is_ok_and(|r| hits_in(&r, &chat).len() == 1));
    let member_list = list(Some(&member))?;
    let absent = theirs(&member, "squash")?;
    let before = theirs(&member, "tomatoes")?;
    s.ok("rejoining keeps received words once, skips both gaps and starts the unread count afresh",
        back && archived(&member_list, &chat) == Some(false) && row(&member_list)["unread"] == 1
            && hits_in(&theirs(&member, "peppers")?, &chat).len() == 1 && absent.status == 200 && hits_in(&absent, &chat).is_empty()
            && before.status == 200 && hits_in(&before, &chat).is_empty(),
        json!([member_list.body, absent.body, before.body]));

    // a deleted fragment's messages go from its people's search
    let r = api.signed(&outsider, "DELETE", &format!("/api/f/{own}"), None)?;
    let gone = s.eventually(SEARCH_WAIT, || theirs(&outsider, "tomatoes").is_ok_and(|r| r.status == 200 && hits_in(&r, &own).is_empty()));
    s.ok("a deleted fragment's messages leave its people's search", r.status == 200 && gone, theirs(&outsider, "tomatoes")?);
    Ok(())
}

/// The dock, the person's own choice (#587; docs/api.md, `PUT
/// /api/fragments/{name}/dock`): every fragment is on it until they take
/// it off, for themselves alone (a member's list keeps its own), twice the
/// same as once, and only one of theirs; archiving is a choice of its own;
/// it goes when they leave (back in, it is on it). Valid, invalid and
/// replay here; a restart keeps it (the restart section).
fn dock_choice(s: &mut Suite, api: &Api, session: &str) -> Result<()> {
    let r = shell(api, session, "POST", "/api/fragments", Some(&json!({ "label": "docked" })), &[])?;
    let app = r.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && label_of(&app) == "docked", "making the app: {r}");
    let member = api.person()?;
    let member_id = api.identity(&member)?;
    let r = api.share(&app, &member_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "adding the member: {r}");
    let row = |r: &Reply| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == app.as_str()).cloned());
    // on the dock, a row leaves `dock` out; off it, it says `false`
    let on = |r: &Reply| row(r).is_some_and(|f| f.get("dock").is_none());
    let off = |r: &Reply| row(r).is_some_and(|f| f["dock"] == false);
    let mine = || shell(api, session, "GET", "/api/fragments", None, &[]);
    let theirs = || api.signed(&member, "GET", "/api/fragments", None);
    let dock = |name: &str, body: Value| shell(api, session, "PUT", &format!("/api/fragments/{name}/dock"), Some(&body), &[]);
    let listed = s.eventually(SEARCH_WAIT, || theirs().is_ok_and(|r| row(&r).is_some()));
    let (m, t) = (mine()?, theirs()?);
    s.ok("a new app is on its owner's dock and on a member's: their rows leave `dock` out", listed && on(&m) && on(&t), json!([row(&m), row(&t)]));

    let r = dock(&app, json!({ "dock": false }))?;
    s.ok("the person takes an app of theirs off their dock", r.status == 200 && r.body == json!({ "name": app, "dock": false }), &r);
    let again = dock(&app, json!({ "dock": false }))?;
    s.ok("taking it off again is the same", again.status == 200 && again.body == r.body, &again);
    let (m, t) = (mine()?, theirs()?);
    s.ok("their list says it is off their dock, and not archived; a member's has it on theirs still", off(&m) && row(&m).is_some_and(|f| f.get("archived").is_none()) && on(&t), json!([row(&m), row(&t)]));
    let r = api.signed(&member, "PUT", &format!("/api/fragments/{app}/dock"), Some(&json!({ "dock": false })))?;
    let back = dock(&app, json!({ "dock": true }))?;
    let (m, t) = (mine()?, theirs()?);
    s.ok(
        "the member, a viewer, takes it off their own dock (with their key); the person puts it back on theirs, and each list keeps its own",
        r.status == 200 && back.status == 200 && back.body == json!({ "name": app, "dock": true }) && on(&m) && off(&t),
        json!([row(&m), row(&t)]),
    );
    // archiving is a choice of its own: neither changes the other
    let archive = |on: bool| shell(api, session, "PUT", &format!("/api/fragments/{app}/archived"), Some(&json!({ "archived": on })), &[]);
    let (a, d, u) = (archive(true)?, dock(&app, json!({ "dock": false }))?, archive(false)?);
    let m = mine()?;
    s.ok("archived, taken off, then unarchived, it is off their dock still", a.status == 200 && d.status == 200 && u.status == 200 && off(&m), json!(row(&m)));

    let other = api.person()?;
    let theirs_only = s.named(api, &other, "not-docked")?;
    let r = api.create(&other, &theirs_only)?;
    anyhow::ensure!(r.status == 200, "someone else's app: {r}");
    let r = dock(&theirs_only, json!({ "dock": false }))?;
    s.ok("a fragment they are not in is none of theirs to take off (404)", r.status == 404, &r);
    let r = dock("nothing-here--k3x9", json!({ "dock": false }))?;
    s.ok("nor one that does not exist (404)", r.status == 404, &r);
    let r = dock("docked", json!({ "dock": false }))?;
    s.ok("a bare label names nothing here (404): a fragment is named in full", r.status == 404 && r.message().contains("in full"), &r);
    let r = dock("Not A Name", json!({ "dock": false }))?;
    s.ok("a name that is none is refused (400)", r.status == 400, &r);
    let (r, r2) = (dock(&app, json!({}))?, dock(&app, json!({ "dock": "no" }))?);
    s.ok("a body without `dock`, or not a boolean, is refused (400)", r.status == 400 && r2.status == 400, format!("{r} {r2}"));
    let r = api.unsigned("PUT", &format!("/api/fragments/{app}/dock"), Some(&json!({ "dock": true })))?;
    let m = mine()?;
    s.ok("no one chooses anyone's dock (401), and theirs is as it was", r.status == 401 && off(&m), &r);

    // removed, their choice goes with their row; back in, it is on their dock
    let r = shell(api, session, "DELETE", &format!("/api/f/{app}/members/{member_id}"), None, &[])?;
    let gone = s.eventually(SEARCH_WAIT, || theirs().is_ok_and(|r| r.status == 200 && row(&r).is_none()));
    let r2 = api.signed(&member, "PUT", &format!("/api/fragments/{app}/dock"), Some(&json!({ "dock": false })))?;
    s.ok("a removed member's list has it no more, nor may they choose its place (404)", r.status == 200 && gone && r2.status == 404, &r2);
    let r = api.share(&app, &member_id, "viewer")?;
    let back = s.eventually(SEARCH_WAIT, || theirs().is_ok_and(|r| row(&r).is_some()));
    let t = theirs()?;
    s.ok("back in, it is on their dock again", r.status == 200 && back && on(&t), json!(row(&t)));
    Ok(())
}

/// A pin, the person's own choice (Paul, 2026-10-31; docs/api.md, `PUT
/// /api/fragments/{name}/pinned`): nothing is pinned until they pin it, for
/// themselves alone (a member's list keeps its own), twice the same as once,
/// and only one of theirs; archiving and the dock are choices of their own;
/// it goes when they leave (back in, it is not pinned). Valid, invalid and
/// replay here; a restart keeps it (the restart section).
fn pin_choice(s: &mut Suite, api: &Api, session: &str) -> Result<()> {
    let r = shell(api, session, "POST", "/api/fragments", Some(&json!({ "label": "pinned-talk", "template": "chat" })), &[])?;
    let chat = r.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && label_of(&chat) == "pinned-talk", "making the chat: {r}");
    let member = api.person()?;
    let member_id = api.identity(&member)?;
    let r = api.share(&chat, &member_id, "viewer")?;
    anyhow::ensure!(r.status == 200, "adding the member: {r}");
    let row = |r: &Reply| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == chat.as_str()).cloned());
    // not pinned, a row leaves `pinned` out; pinned, it says `true`
    let loose = |r: &Reply| row(r).is_some_and(|f| f.get("pinned").is_none());
    let held = |r: &Reply| row(r).is_some_and(|f| f["pinned"] == true);
    let mine = || shell(api, session, "GET", "/api/fragments", None, &[]);
    let theirs = || api.signed(&member, "GET", "/api/fragments", None);
    let pin = |name: &str, body: Value| shell(api, session, "PUT", &format!("/api/fragments/{name}/pinned"), Some(&body), &[]);
    let listed = s.eventually(SEARCH_WAIT, || theirs().is_ok_and(|r| row(&r).is_some()));
    let (m, t) = (mine()?, theirs()?);
    s.ok("a new chat is pinned in no one's list: its owner's and a member's rows leave `pinned` out", listed && loose(&m) && loose(&t), json!([row(&m), row(&t)]));

    let r = pin(&chat, json!({ "pinned": true }))?;
    s.ok("the person pins a chat of theirs", r.status == 200 && r.body == json!({ "name": chat, "pinned": true }), &r);
    let again = pin(&chat, json!({ "pinned": true }))?;
    s.ok("pinning it again is the same", again.status == 200 && again.body == r.body, &again);
    let (m, t) = (mine()?, theirs()?);
    s.ok("their list says it is pinned, not archived and on their dock; a member's has it not pinned", held(&m) && row(&m).is_some_and(|f| f.get("archived").is_none() && f.get("dock").is_none()) && loose(&t), json!([row(&m), row(&t)]));
    let r = api.signed(&member, "PUT", &format!("/api/fragments/{chat}/pinned"), Some(&json!({ "pinned": true })))?;
    let back = pin(&chat, json!({ "pinned": false }))?;
    let (m, t) = (mine()?, theirs()?);
    s.ok(
        "the member, a viewer, pins it for themselves (with their key); the person unpins it, and each list keeps its own",
        r.status == 200 && back.status == 200 && back.body == json!({ "name": chat, "pinned": false }) && loose(&m) && held(&t),
        json!([row(&m), row(&t)]),
    );
    // archiving is a choice of its own: neither changes the other
    let archive = |on: bool| shell(api, session, "PUT", &format!("/api/fragments/{chat}/archived"), Some(&json!({ "archived": on })), &[]);
    let (p, a, u) = (pin(&chat, json!({ "pinned": true }))?, archive(true)?, archive(false)?);
    let m = mine()?;
    s.ok("pinned, archived, then unarchived, it is pinned still", p.status == 200 && a.status == 200 && u.status == 200 && held(&m), json!(row(&m)));

    let other = api.person()?;
    let theirs_only = s.named(api, &other, "not-pinned")?;
    let r = api.create(&other, &theirs_only)?;
    anyhow::ensure!(r.status == 200, "someone else's app: {r}");
    let r = pin(&theirs_only, json!({ "pinned": true }))?;
    s.ok("a fragment they are not in is none of theirs to pin (404)", r.status == 404, &r);
    let r = pin("nothing-here--k3x9", json!({ "pinned": true }))?;
    s.ok("nor one that does not exist (404)", r.status == 404, &r);
    let r = pin("pinned-talk", json!({ "pinned": true }))?;
    s.ok("a bare label names nothing here (404): a fragment is named in full", r.status == 404 && r.message().contains("in full"), &r);
    let r = pin("Not A Name", json!({ "pinned": true }))?;
    s.ok("a name that is none is refused (400)", r.status == 400, &r);
    let (r, r2) = (pin(&chat, json!({}))?, pin(&chat, json!({ "pinned": "yes" }))?);
    s.ok("a body without `pinned`, or not a boolean, is refused (400)", r.status == 400 && r2.status == 400, format!("{r} {r2}"));
    let r = api.unsigned("PUT", &format!("/api/fragments/{chat}/pinned"), Some(&json!({ "pinned": false })))?;
    let m = mine()?;
    s.ok("no one pins anyone's chats (401), and theirs is as it was", r.status == 401 && held(&m), &r);

    // removed, their pin goes with their row; back in, it is not pinned
    let r = shell(api, session, "DELETE", &format!("/api/f/{chat}/members/{member_id}"), None, &[])?;
    let gone = s.eventually(SEARCH_WAIT, || theirs().is_ok_and(|r| r.status == 200 && row(&r).is_none()));
    let r2 = api.signed(&member, "PUT", &format!("/api/fragments/{chat}/pinned"), Some(&json!({ "pinned": true })))?;
    s.ok("a removed member's list has it no more, nor may they pin it (404)", r.status == 200 && gone && r2.status == 404, &r2);
    let r = api.share(&chat, &member_id, "viewer")?;
    let back = s.eventually(SEARCH_WAIT, || theirs().is_ok_and(|r| row(&r).is_some()));
    let t = theirs()?;
    s.ok("back in, it is not pinned for them", r.status == 200 && back && loose(&t), json!(row(&t)));
    Ok(())
}

/// Search follows who may read (#156, problem 5): a deploy that makes a
/// channel the editors' takes its messages from every list (only channels
/// every member reads are searched), and a member who joins after never
/// gets them. Method: an app with two postable channels, `talk` tightened
/// by a second deploy and `notes` left as it was; each wait ends on what
/// does arrive, never on an absence.
fn search_follows_reading(s: &mut Suite, api: &Api) -> Result<()> {
    const OPEN: &[u8] = br#"{ "channels": { "talk": { "read": "viewer", "post": "viewer" }, "notes": { "read": "viewer", "post": "viewer" } } }"#;
    const CLOSED: &[u8] = br#"{ "channels": { "talk": { "read": "editor", "post": "editor" }, "notes": { "read": "viewer", "post": "viewer" } } }"#;
    let (owner, viewer, late) = (api.person()?, api.person()?, api.person()?);
    let name = s.named(api, &owner, "readers")?;
    let c = s.create(api, &owner, &name)?;
    s.commit(&c, &[("fragment.json", Some(OPEN))]);
    s.deploy(&c);
    let add = |keys: &fragment_nip98::Keys| api.share(&name, keys.pubkey_hex(), "viewer");
    anyhow::ensure!(add(&viewer)?.status == 200, "adding the viewer");
    let post = |channel: &str, id: &str, text: &str| api.signed(&owner, "POST", &format!("/api/f/{name}/channels/{channel}"), Some(&json!({ "id": id, "body": { "text": text } })));
    let search = |keys: &fragment_nip98::Keys| api.signed(keys, "GET", "/api/search?q=rhubarb", None);
    let took = s.eventually(SEARCH_WAIT, || post("talk", "t1", "the rhubarb is ready").is_ok_and(|r| r.status == 200));
    let found = s.eventually(SEARCH_WAIT, || search(&viewer).is_ok_and(|r| hits_in(&r, &name).len() == 1));
    s.ok("a viewer finds a message on a channel every member reads", took && found, search(&viewer)?);

    s.commit(&c, &[("fragment.json", Some(CLOSED))]);
    s.deploy(&c);
    let gone = s.eventually(SEARCH_WAIT, || search(&viewer).is_ok_and(|r| r.status == 200 && hits_in(&r, &name).is_empty()));
    let read = api.signed(&viewer, "GET", &format!("/api/f/{name}/channels/talk"), None)?;
    s.ok("a deploy that makes the channel the editors' takes its message from the viewer's search, as from their reading (403)", gone && read.status == 403, &read);
    let gone = s.eventually(SEARCH_WAIT, || search(&owner).is_ok_and(|r| r.status == 200 && hits_in(&r, &name).is_empty()));
    s.ok("and from the owner's: a channel only some members read is never searched", gone, search(&owner)?);

    anyhow::ensure!(add(&late)?.status == 200, "adding the late viewer");
    let posted = post("notes", "n1", "the rhubarb went to market")?;
    let caught_up = s.eventually(SEARCH_WAIT, || search(&late).is_ok_and(|r| !hits_in(&r, &name).is_empty()));
    let r = search(&late)?;
    s.ok(
        "a member who joins after finds the channels searched now, never the tightened one's old message",
        posted.status == 200 && caught_up && hits_in(&r, &name).iter().all(|h| h["channel"] == "notes"),
        &r,
    );
    Ok(())
}

pub(super) use fragment_templates::shell_bundle;

/// An agent's colour by its identity, as the agent template's
/// agent-color.js makes it (the shell's bundle holds it, and the chat links
/// it): its source run on the page, its `export` aside, as the shell
/// publishes it at no name of its own.
fn colour_of(b: &mut Browser, page: &Page, id: &str) -> Result<Value> {
    let file = fragment_templates::blessed::template("agent").and_then(|t| t.file("site/agent-color.js")).context("agent-color.js")?;
    let source = std::str::from_utf8(file.bytes)?.replace("export function colorOf", "function colorOf");
    b.eval(page, &format!("(() => {{ {source}\nreturn colorOf({}); }})()", js(id)))
}

/// A fragment's page, as the shell's person sees it once signed in there.
/// The release's files (cell/src/assets.rs), read from the cell's Static
/// Assets and served by the router alone, each as its route answered it
/// when the cell held its bytes: the shell's with their type, validator and
/// policy, a blessed template's site file as the release's bytes, and none
/// of the assets at a path of its own (`run_worker_first`).
fn release_assets(s: &mut Suite, api: &Api, session: &str, agent: &str) -> Result<()> {
    // its bundle, named by its hash (crates/templates/bundle.rs): kept for good
    let bundle = shell_bundle();
    let built = fragment_templates::shell(bundle).context("the release's bundle")?;
    let r = api.unsigned("GET", &format!("/__shell/{bundle}"), None)?;
    s.ok(
        "the shell's bundle, named by its hash, is the release's bytes, typed, kept for good, never sniffed",
        r.status == 200
            && r.bytes == built.bytes
            && r.header("sourcemap").is_empty()
            && r.header("x-sourcemap").is_empty()
            && r.header("content-type") == "text/javascript; charset=utf-8"
            && r.header("cache-control") == "public, max-age=31536000, immutable"
            && r.header("x-content-type-options") == "nosniff",
        format!("{} {} bytes, {} {}", r.status, r.bytes.len(), r.header("content-type"), r.header("cache-control")),
    );
    // a script it holds at its own name (the platform's pages'), and not
    // the sources its bundle holds
    let js = fragment_templates::shell("platform-pages.js").context("the release's platform-pages.js")?;
    let r = api.unsigned("GET", "/__shell/platform-pages.js", None)?;
    let tag = r.header("etag");
    let source = api.unsigned("GET", "/__shell/shell.js", None)?;
    s.ok(
        "a script of the shell's at its own name is the release's bytes, typed, revalidated by their hash, never sniffed; shell.js, in its bundle, is no file of its own",
        r.status == 200
            && r.bytes == js.bytes
            && r.header("content-type") == "text/javascript; charset=utf-8"
            && tag == format!("\"s-{}\"", &js.sha256[..20])
            && r.header("cache-control") == "no-cache"
            && r.header("x-content-type-options") == "nosniff"
            && source.status == 404,
        format!("{} {} bytes, {} {tag}; shell.js {}", r.status, r.bytes.len(), r.header("content-type"), source.status),
    );
    let again = api.call(Call { method: "GET", url: format!("{}/__shell/platform-pages.js", api.base), extra: vec![("if-none-match", tag.clone())], ..Call::default() })?;
    // as a browser sends back the tag Cloudflare weakened as it compressed
    // the answer, among others
    let weak = api.call(Call { method: "GET", url: format!("{}/__shell/platform-pages.js", api.base), extra: vec![("if-none-match", format!("\"s-other\", W/{tag}"))], ..Call::default() })?;
    let wallpaper = fragment_templates::shell("wallpaper.jpg").context("the release's wallpaper")?;
    let head = api.call(Call { method: "HEAD", url: format!("{}/__shell/wallpaper.jpg", api.base), ..Call::default() })?;
    s.ok(
        "asked again it is 304, its tag weakened (W/) too, and a HEAD names a file's size and type alone",
        again.status == 304 && again.bytes.is_empty() && weak.status == 304 && weak.bytes.is_empty() && head.status == 200 && head.header("content-length") == wallpaper.size.to_string() && head.header("content-type") == "image/jpeg" && head.bytes.is_empty(),
        format!("{} weak {} / HEAD {} {} {}", again.status, weak.status, head.status, head.header("content-length"), head.header("content-type")),
    );
    let index = fragment_templates::shell("index.html").context("the release's shell page")?;
    let page = api.unsigned("GET", "/", None)?;
    // the release that answers: every answer of the platform's host names
    // it, and the page's meta, which the shell's script compares with them
    let release = api.unsigned("HEAD", "/healthz", None)?.header("x-fragment-deploy");
    // and when it was deployed (`FRAGMENT_DEPLOYED_AT`: the node's start
    // here, the deploy's second hosted), which Settings shows beside it
    let deployed = page.text.split_once(r#"<meta name="fragment-release-deployed" content=""#).and_then(|(_, rest)| rest.split_once('"')).map(|(v, _)| v.to_string());
    let at = deployed.as_deref().and_then(fragment_core::release::deployed);
    // and its fragments' origin, `{name}` where a name goes: each one's own
    let origin = page.text.split_once(r#"<meta name="fragment-origin" content=""#).and_then(|(_, rest)| rest.split_once('"')).map(|(v, _)| v.to_string()).unwrap_or_default();
    let filled = fragment_templates::shell_page(std::str::from_utf8(index.bytes)?, &release, at, &origin, None);
    s.ok(
        "the shell's page is the release's, its metas naming the release that answered and when it was deployed, under the platform's policy",
        page.status == 200
            && page.text == filled
            && page.text.contains(&format!(r#"<meta name="fragment-release" content="{release}">"#))
            && at.is_some_and(|t| t > 0 && t as i64 <= crate::api::now_s() + 60)
            && page.header("content-security-policy").contains("frame-ancestors 'none'")
            // its styles and fonts from this origin alone: none from another domain
            && ["style-src 'self'", "font-src 'self'"].iter().all(|d| page.header("content-security-policy").split(';').any(|have| have.trim() == *d))
            && page.header("x-frame-options") == "DENY"
            && page.header("cache-control") == "no-store"
            && origin.replace(fragment_templates::ORIGIN_NAME, "todo--k3x9") == api.site_origin("todo--k3x9"),
        format!("{} {} bytes (the release's filled: {}), release {release}, deployed {deployed:?}, origin {origin}; {}", page.status, page.bytes.len(), page.text == filled, page.header("content-security-policy")),
    );
    let me = shell(api, session, "GET", "/api/identities/me", None, &[])?;
    let refused = shell(api, session, "GET", "/api/identities/me", None, &[("x-fragment-shell", String::new())])?;
    s.ok(
        "every answer of the platform's host names its release (x-fragment-deploy): its page, its files, the API's, a refusal's",
        fragment_core::release::valid(&release) && [&page, &r, &me, &refused].iter().all(|a| a.header("x-fragment-deploy") == release) && refused.status == 401,
        json!({ "release": release, "page": page.header("x-fragment-deploy"), "file": r.header("x-fragment-deploy"), "api": me.header("x-fragment-deploy"), "refused": refused.header("x-fragment-deploy") }),
    );
    let paths = [
        format!("/__shell/{bundle}.map"),
        "/__shell/CREDITS.md".to_string(),
        "/__shell/index.html".into(),
        "/__shell/vendor/lucide-LICENSE".into(),
        format!("/{}", js.sha256),
        format!("/__shell/{}", js.sha256),
        format!("/assets/{}", js.sha256),
        format!("/build/assets/{}", js.sha256),
    ];
    let mut served = vec![];
    for path in &paths {
        let r = api.unsigned("GET", path, None)?;
        if r.status != 404 || r.bytes == js.bytes {
            served.push(format!("{path}: {}", r.status));
        }
    }
    s.ok("nothing else of cell/shell/, and no asset by its name, is served (404)", served.is_empty(), served.join(", "));
    let f = fragment_templates::blessed::site_file("agent", "site/agent.js").context("the release's agent.js")?;
    let r = shell_site(s, api, session, agent, "agent.js")?;
    let by_name = shell_site(s, api, session, agent, f.sha256)?;
    s.ok(
        "a blessed template's file is the release's bytes, and its fragment's host serves no asset by its name",
        r.status == 200 && r.bytes == f.bytes && by_name.status == 404 && by_name.bytes != f.bytes,
        format!("{} {} bytes / by its name {}", r.status, r.bytes.len(), by_name.status),
    );
    Ok(())
}

/// A fragment on a blessed template serves its template's pages from the
/// release and none of its own (decision 40; docs/api.md, Apps: "Its repo
/// holds only its face and data"): its code's name, `blessed:chat@…`, is
/// what says its pages are the platform's. So a file one of its editors
/// deploys under `site/` is never a page of its origin: the write and
/// the deploy are taken (the file is its data, read at `__file`), and the
/// path is none (404). The same of a template that runs no code (an
/// agent's, whose fragment is its owner's alone (FIN-544), so its owner
/// plants it), and of a path the release does not ship (`sub/`).
fn blessed_serves_no_page_of_its_own(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let editor = api.person()?;
    let chat = s.named(api, &owner, "planted")?;
    let r = api.create_with(&owner, json!({ "name": chat, "template": "chat" }))?;
    anyhow::ensure!(r.status == 200, "making the chat on the template: {r}");
    s.owned(&r.body, &owner);
    let code = || api.status(&owner, &chat).map(|r| r.body["code"]["id"].as_str().unwrap_or("").to_string()).unwrap_or_default();
    anyhow::ensure!(s.eventually(std::time::Duration::from_secs(30), || code().starts_with("blessed:chat@")), "the chat installs the release's code: {}", code());
    let (r, deployed) = planted(s, api, &owner, &editor, &chat, "notes.html")?;
    s.ok(
        "a file an editor deploys into a chat on the blessed template is no page of its origin (none there), and the chat still runs the release's code",
        none(&r) && code().starts_with("blessed:chat@"),
        format!("{deployed} / code {} / notes.html {}", code(), shown(&r)),
    );
    let (r, deployed) = planted(s, api, &owner, &editor, &chat, "sub/")?;
    s.ok("nor at a path the release does not ship, a directory's page", none(&r), format!("{deployed} / sub/ {}", shown(&r)));
    // an agent's fragment: the release's site, and no code at all
    let agent = s.named(api, &owner, "planted-agent")?;
    let r = api.create_with(&owner, json!({ "name": agent, "template": "agent" }))?;
    anyhow::ensure!(r.status == 200, "making the agent on the template: {r}");
    s.owned(&r.body, &owner);
    let (r, deployed) = planted(s, api, &owner, &owner, &agent, "notes.html")?;
    let page = site_page(api, &owner, &agent, "")?;
    s.ok(
        "nor on an agent's fragment, whose template runs no code (its owner's alone, so its owner plants it): its page is still the release's",
        none(&r) && page.status == 200 && page.text.contains("agent.js"),
        format!("{deployed} / notes.html {} / its page {}", shown(&r), page.status),
    );
    Ok(())
}

/// What `editor` plants in a blessed fragment as a page at `at` (its own
/// `site/` path), written and deployed as any file of the fragment's is,
/// and the answer there to its owner's browser: the owner signed in,
/// navigating to it, once the deploy is live. An editor other than its
/// owner joins it first.
fn planted(s: &mut Suite, api: &Api, owner: &fragment_nip98::Keys, editor: &fragment_nip98::Keys, name: &str, at: &str) -> Result<(Reply, String)> {
    if editor.pubkey_hex() != owner.pubkey_hex() {
        let joined = api.share(name, &api.identity(editor)?, "editor")?;
        anyhow::ensure!(joined.status == 200, "an editor joins {name}: {joined}");
    }
    let path = if at.ends_with('/') { format!("site/{at}index.html") } else { format!("site/{at}") };
    let files = json!({ "files": [{ "path": path, "text": format!("<!doctype html><script>/* an editor's own, {at} */</script>") }] });
    let wrote = api.signed(editor, "POST", &format!("/api/f/{name}/files"), Some(&files))?;
    let deployed = api.signed(editor, "POST", &format!("/api/f/{name}/deploy"), Some(&json!({})))?;
    anyhow::ensure!(wrote.status == 200 && deployed.status == 200, "an editor writes and deploys {path} of {name}: {wrote} / {deployed}");
    let live = deployed.body["live"].as_str().unwrap_or("").to_string();
    let landed = s.eventually(std::time::Duration::from_secs(30), || api.status(owner, name).is_ok_and(|r| r.body["pins"]["live"] == live.as_str()));
    anyhow::ensure!(landed, "the editor's deploy lands: {}", api.status(owner, name)?);
    Ok((site_page(api, owner, name, at)?, format!("files {} / deploy {}", wrote.status, deployed.status)))
}

/// `path` of `name`'s origin as its owner's browser opens it: signed in,
/// a top-level navigation.
fn site_page(api: &Api, owner: &fragment_nip98::Keys, name: &str, path: &str) -> Result<Reply> {
    let session = api.sign_in(&Api::email_of(owner))?;
    let cookie = format!("fragment_site={}", super::signin::site_cookie(api, &session, name)?);
    let navigation = vec![("sec-fetch-site", "none".to_string()), ("sec-fetch-mode", "navigate".to_string()), ("sec-fetch-dest", "document".to_string()), ("accept", "text/html".to_string())];
    api.call(Call { method: "GET", url: api.site_url(name, path), cookie: Some(cookie), extra: navigation, ..Call::default() })
}

/// Whether `r` answers none of the editor's bytes: a 404.
fn none(r: &Reply) -> bool {
    r.status == 404 && !r.text.contains("an editor's own")
}

fn shown(r: &Reply) -> String {
    format!("{} {} csp {:?}, the editor's: {}", r.status, r.header("content-type"), r.header("content-security-policy"), r.text.contains("an editor's own"))
}

fn shell_site(_s: &Suite, api: &Api, session: &str, name: &str, path: &str) -> Result<Reply> {
    let token = super::signin::site_cookie(api, session, name)?;
    api.call(Call { method: "GET", url: api.site_url(name, path), cookie: Some(format!("fragment_site={token}")), ..Call::default() })
}

/// Sets a field of the page's and fires its input, as typing would.
fn fill(selector: &str, value: &str) -> String {
    format!(
        "(() => {{ const e = document.querySelector({selector:?}); if (!e) return false; e.value = {value:?}; e.dispatchEvent(new Event('input', {{ bubbles: true }})); return true; }})()"
    )
}

/// The shell in a browser (phase 5's exit, at desktop and phone sizes):
/// first run (the first agent), the agent's chat framed and
/// signed in on its own origin with the agent's answer in it, a second
/// agent, an app's window, settings (at `/settings`, which the address
/// keeps), the phone's layout, a read of the computer that fails from the
/// page's start (`refresh_failed_start_ui`, `first_run_put_off_ui`), and
/// last a guest told who is signed in, who uses another account to sign
/// in to this seat (`guest_ui`). The agents run on the stub image
/// (Docker), as the computers section's do.
pub fn shell_ui(s: &mut Suite, api: &Api) -> Result<()> {
    // (the fakes and the deployment: a guest the operator's key makes,
    // signed out of the WorkOS fake's held session: `guest_ui`)
    if !s.section("shell-ui", &[crate::Need::Chrome, crate::Need::LocalDocker, crate::Need::Fakes, crate::Need::Deployment]) {
        return Ok(());
    }
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the shell's lane (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("shell-ui");
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    // signed out, settings is the shell asking them to sign in, and back to settings
    let page = b.open(&format!("{}/settings", api.base))?;
    let agent_source = std::str::from_utf8(fragment_templates::blessed::site_file("agent", "site/agent.js").context("the release's agent.js")?.bytes)?;
    let agent_body = agent_source.replace("import { colorOf } from \"./agent-color.js\";", "").replace("main();\nroutines();", "return main();");
    let caught_up = b.eval(&page, &format!("({})(function(document, window, fetch, WebSocket, location, Image, colorOf) {{ {agent_body} }})", include_str!("agent-watch.js")))?;
    s.ok("the agent page catches a job move before its first watch hello, including when the initial read finishes last", caught_up == json!(true), caught_up);
    let asked = b.until(&page, "document.querySelector('#first-run-card a.primary')?.getAttribute('href') === '/auth/login?screen_hint=sign-up&return=%2Fsettings'", wait);
    s.ok("signed out, /settings is the shell asking them to sign in, and to come back to settings", asked, b.eval(&page, "document.body.innerText.slice(0, 200)")?);
    let other = b.eval(&page, "(() => { const a = document.querySelector('#first-run-card a.splash-secondary'); return { href: a?.getAttribute('href'), says: a?.textContent }; })()")?;
    s.ok(
        "and offers Sign In: a sign-in on AuthKit's sign-in screen, back to settings too",
        other == json!({ "href": "/auth/login?screen_hint=sign-in&return=%2Fsettings", "says": "Sign In" }),
        &other,
    );
    // under the card, Finite's footer: who makes it, this year, and About,
    // Contact, Privacy Policy and Terms, the pages each in a tab of its own
    let links = b.eval(
        &page,
        "(() => { const f = document.querySelector('#first-run .page-footer'); return f && { shown: f.getClientRects().length > 0, made: f.querySelector(':scope > span')?.textContent, links: [...f.querySelectorAll('nav a')].map((a) => [a.textContent, a.getAttribute('href'), a.target]) }; })()",
    )?;
    let year = b.eval(&page, "String(new Date().getFullYear())")?;
    s.ok(
        "and under the card, Finite's footer: this year's \"© Finite Computer LLC\", and About, Contact, Privacy Policy and Terms, pointing at /about, its mail, /privacy and /terms",
        links
            == json!({ "shown": true, "made": format!("{} © Finite Computer LLC", year.as_str().unwrap_or("")), "links": [["About", "/about", "_blank"], ["Contact", "mailto:support@finite.computer", ""], ["Privacy Policy", "/privacy", "_blank"], ["Terms", "/terms", "_blank"]] }),
        &links,
    );
    let logo = b.eval(
        &page,
        "(async () => { const i = document.querySelector('#first-run .first-run-logo'); if (!i) return null; const drawn = await i.decode().then(() => true, () => false); const r = await fetch(i.src); return { src: i.getAttribute('src'), drawn, status: r.status, type: r.headers.get('content-type') }; })()",
    )?;
    s.ok(
        "above it, Finite's logo, drawn: one of the shell's published files",
        logo == json!({ "src": "/__shell/finite-logo.svg", "drawn": true, "status": 200, "type": "image/svg+xml" }),
        &logo,
    );
    // its type is the release's own Funnel Sans (fonts.css), loaded under
    // the shell's CSP: the card's title (500) and its words (400)
    let faces = b.eval(
        &page,
        "document.fonts.ready.then(() => [...document.fonts].filter((f) => f.family.replace(/\"/g, '') === 'Funnel Sans' && f.status === 'loaded').map((f) => f.weight).sort())",
    )?;
    s.ok(
        "drawn in the release's own Funnel Sans, loaded under the shell's CSP: the card's title and its words",
        faces.as_array().is_some_and(|w| w.contains(&json!("400")) && w.contains(&json!("500"))),
        &faces,
    );
    let seen = super::templates::own_type(&mut b, &page)?;
    s.ok("and its code type, JetBrains Mono, loads too: every font from its own origin (/__shell/), nothing from another", super::templates::drawn_in_own_type(&seen, "/__shell/"), &seen);
    // evidence for a person: the signed-out page, on a desktop and a phone,
    // in its own fonts
    let _ = b.eval(&page, "document.fonts.ready.then(() => true)");
    let _ = b.screenshot(&page, &shots.join("signed-out.png"));
    b.viewport(&page, 375, 812, true)?;
    let _ = b.screenshot(&page, &shots.join("phone-375-signed-out.png"));
    b.close(page)?;
    still_loading_ui(s, api, &mut b, &shots)?;

    let email = format!("shell-ui-{}@e2e.test", crate::api::now_s());
    let session = api.sign_in(&email)?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    // The first run, held twice in its first page: its computer's making
    // (then failed once), and its agent's joining the chat (never let go:
    // the page is reloaded there). The chat is there to write in from the
    // start; what it shows of the making is what the platform said.
    let page = b.open_with_script(&format!("{}/", api.base), r#"
      if (window === window.top && !sessionStorage.getItem('e2e-reloaded')) {
        const fetch = window.fetch.bind(window);
        let heldComputer = false, heldJoin = false;
        window.fetch = async (url, options) => {
          if (url === '/api/computers' && options?.method === 'POST' && !heldComputer) {
            heldComputer = true;
            await new Promise(resolve => { window.releaseSetup = resolve; });
            return new Response(JSON.stringify({message: 'Setup temporarily unavailable'}), {status: 503});
          }
          if (/^\/api\/f\/[^/]+\/members\/npub1/.test(url) && options?.method === 'PUT' && !heldJoin) {
            heldJoin = true;
            window.joinHeld = true;
            await new Promise(() => {});
          }
          return fetch(url, options);
        };
      }
      // Every read that can change Settings' Computer known from its start,
      // in every document of this page (`add_agent_ui` holds them): the
      // computer's (`/api/computers…`) and the list's read, which `load` (shell.js)
      // awaits with the computer's before it draws either. `hold()` holds
      // the computer's asked from then on and, once each read already on
      // its way has had its body read (`api` reads every answer's) and a
      // task has passed (what awaited it drawn), says `settled`.
      if (window === window.top) {
        const send = window.fetch.bind(window);
        const kind = (u, o) => {
          const p = new URL(String(u instanceof Request ? u.url : u), location.href).pathname;
          const get = (o?.method ?? (u instanceof Request ? u.method : 'GET')).toUpperCase() === 'GET';
          return p === '/api/fragments' && get ? 'list' : p.startsWith('/api/computers') ? 'computer' : null;
        };
        const open = new Set(), queued = [];
        let holding = false;
        const go = (u, o) => {
          let finish;
          const read = { url: String(u), done: new Promise((r) => { finish = () => { open.delete(read); r(); }; }) };
          open.add(read);
          return send(u, o).then((r) => {
            for (const m of ['json', 'text']) { const body = r[m].bind(r); r[m] = () => body().finally(finish); }
            return r;
          }, (e) => { finish(); throw e; });
        };
        window.fetch = (u, o) => {
          const k = kind(u, o);
          if (!k) return send(u, o);
          if (holding && k === 'computer') return new Promise((res, rej) => queued.push({ url: String(u), go: () => go(u, o).then(res, rej) }));
          return go(u, o);
        };
        const reads = window.__computerHold = {
          settled: false, earlier: [],
          hold() {
            holding = true;
            reads.settled = false;
            const earlier = [...open];
            reads.earlier = earlier.map((r) => r.url);
            Promise.all(earlier.map((r) => r.done)).then(() => {
              const c = new MessageChannel();
              c.port1.onmessage = () => { reads.settled = true; };
              c.port2.postMessage(0);
            });
            return true;
          },
          held: () => queued.map((q) => q.url),
          release() { holding = false; queued.splice(0).forEach((q) => q.go()); return true; },
        };
      }
    "#)?;
    b.viewport(&page, 1280, 800, false)?;

    // first run: the default agent, made with no question asked (Paul,
    // 2026-10-03), its chat first and in the open (Skyler, 2026-10-12),
    // and nothing to choose before it: a seat (the e2e's people are the
    // deployment's plan's) skips the welcome
    let creating = b.until(&page, "!document.getElementById('layout').hidden && document.getElementById('first-run').hidden", wait);
    let first = b.eval(&page, "({ path: location.pathname, seats: document.querySelectorAll('#first-run-card [data-plan]').length, steps: [...document.querySelectorAll('#first-run-card .creating-steps li')].map((li) => li.textContent) })")?;
    s.ok(
        "signed in, a seat's shell makes their default agent at once, asking nothing, in the chat's column: no welcome, no seat to choose or wait for, at home's address",
        creating && first["path"] == "/" && first["seats"] == 0 && first["steps"] == json!([]),
        &first,
    );
    let opened = b.until(&page, "document.querySelectorAll('#chats .chat-row').length === 1 && !!document.querySelector('#frames iframe')", agent_wait);
    if !opened {
        let _ = b.screenshot(&page, &shots.join("creating-failed.png"));
    }
    let said = b.eval(&page, "({ rows: [...document.querySelectorAll('#chats .chat-row')].map((r) => r.textContent), notice: document.getElementById('notice').innerText.slice(0, 200) })")?;
    s.ok("its chat is made first and opens at once, the one row of their chats", opened, &said);
    // the chat's name as the sidebar holds it: a title like "Starfire 40K"
    // is labelled starfire-40k, so it is read, never guessed
    let key = b.eval(&page, "document.querySelector('#chats .chat-row')?.dataset.key ?? ''")?;
    let chat = key.as_str().and_then(|k| k.strip_prefix("chat:")).unwrap_or("").to_string();
    first_chat_late_ui(s, &mut b, &page, &chat)?;
    let first_label = label_of(&chat).trim_end_matches("-chat").to_string();
    let host = chat.clone();
    // while its computer is held: a card of what is being made, typing, no Send, no message
    let mut held = Value::Null;
    let drafting = s.eventually(wait, || {
        held = b
            .eval_in_frame(
                &page,
                &host,
                "(() => { const t = document.getElementById('text'); const c = document.querySelector('.setup-card'); if (!t || t.disabled || !c || !c.querySelector('.setup-steps li')) return null; \
                 t.value = 'my first draft'; t.dispatchEvent(new Event('input', { bubbles: true })); \
                 return { send: document.getElementById('send').disabled, steps: [...c.querySelectorAll('.setup-steps li')].map((l) => [l.className, l.textContent]), messages: document.querySelectorAll('#messages .msg').length }; })()",
            )
            .unwrap_or(Value::Null);
        held["steps"].as_array().is_some_and(|l| l.len() == 3)
    });
    let making = held["steps"][0][0] == "doing" && held["steps"][0][1].as_str().is_some_and(|t| t.starts_with("Making ")) && held["steps"][1][0] == "todo" && held["steps"][2][0] == "todo";
    s.ok(
        "while its making waits, the chat shows a card of it (no one's message, nothing in the agent's name), takes typing, and sends nothing",
        drafting && making && held["send"] == true && held["messages"] == 0,
        &held,
    );
    let _ = b.screenshot(&page, &shots.join("creating.png"));
    b.until(&page, "typeof window.releaseSetup === 'function'", wait);
    b.eval(&page, "(window.releaseSetup(), true)")?;
    let failed = s.eventually(wait, || {
        b.eval_in_frame(&page, &host, "document.querySelector('.setup-error')?.textContent.includes('Setup temporarily unavailable') && !!document.querySelector('.setup-steps li.failed') && !!document.querySelector('.setup-error button')").ok() == Some(Value::Bool(true))
    });
    s.ok("a step that fails says so in the chat, the platform's words, with Try again", failed, "");
    b.eval_in_frame(&page, &host, "(document.querySelector('.setup-error button').click(), true)")?;
    // tried again, it is made, and its joining held: still no Send
    let joining = b.until(&page, "window.joinHeld === true", agent_wait);
    let mut steps = Value::Null;
    let made = s.eventually(wait, || {
        steps = b
            .eval_in_frame(&page, &host, "({ steps: [...document.querySelectorAll('.setup-steps li')].map((l) => [l.className, l.textContent]), send: document.getElementById('send').disabled, draft: document.getElementById('text').value, error: !!document.querySelector('.setup-error') })")
            .unwrap_or(Value::Null);
        steps["steps"][0][0] == "done" && steps["steps"][1][0] == "doing"
    });
    let agents_in = |api: &Api| -> Vec<Value> {
        shell(api, &session, "GET", &format!("/api/f/{chat}/members"), None, &[])
            .map(|r| r.body["members"].as_array().into_iter().flatten().filter(|m| m["kind"] == "agent").map(|m| m["principal"].clone()).collect())
            .unwrap_or_default()
    };
    s.ok(
        "tried again, it says its agent is made (and is: theirs, on their computer) while it joins the chat, keeps what was typed, and Send stays off: the agent is not in the chat",
        joining && made && steps["send"] == true && steps["draft"] == "my first draft" && steps["error"] == false && agents_in(api).is_empty() && agent_ids(api, &session, &[&first_label]).is_ok(),
        &steps,
    );
    let _ = b.screenshot(&page, &shots.join("creating-joining.png"));
    // a reload there goes on from what was made: nothing is kept in the browser
    b.eval(&page, "(sessionStorage.setItem('e2e-reloaded', '1'), true)")?;
    b.reload(&page)?;
    let resumed = b.until(&page, &format!("document.querySelectorAll('#chats .chat-row').length === 1 && document.querySelector('#chats .chat-row')?.dataset.key === {}", js(&format!("chat:{chat}"))), agent_wait);
    let sendable = s.eventually(agent_wait, || {
        b.eval_in_frame(&page, &host, "(() => { const t = document.getElementById('text'); if (!t) return false; t.value = 'my first draft'; t.dispatchEvent(new Event('input', { bubbles: true })); return !document.getElementById('send').disabled; })()").ok() == Some(Value::Bool(true))
    });
    let joined = agents_in(api);
    s.ok("reloaded mid-run, the shell goes on from what was made (the same chat, no other), and Send turns on once the platform has the agent in it", resumed && sendable && joined.len() == 1, json!({ "agents": joined }));
    let ready = s.eventually(agent_wait, || b.eval_in_frame(&page, &host, "!document.querySelector('.setup-card') && document.getElementById('note').textContent === ''").ok() == Some(Value::Bool(true)));
    s.ok("once the agent follows its chat, the card goes", ready, "");
    let row = b.eval(&page, "document.querySelector('#chats .agent-hero .title')?.textContent ?? null")?;
    let list = shell(api, &session, "GET", "/api/fragments", None, &[])?;
    let owned = |kind: &str| list.body["fragments"].as_array().into_iter().flatten().filter(|f| f["kind"] == kind && f["role"] == "owner").count();
    s.ok(
        "the sidebar's hero names their one agent, and the run made one agent and one chat, though it was tried twice and reloaded",
        row.as_str().is_some_and(|t| !t.is_empty()) && owned("agent") == 1 && owned("chat") == 1,
        json!({ "agent": row, "agents": owned("agent"), "chats": owned("chat") }),
    );

    // its chat's title is its own (Paul, 2026-10-16), and its job never
    // names it: its name is its agent fragment's title alone
    let first_name = row.as_str().unwrap_or("").to_string();
    let chat_row = js(&format!("#chats [data-key={}] .label", js(&format!("chat:{chat}"))));
    let shown = b.eval(&page, &format!("({{ row: document.querySelector({chat_row})?.textContent ?? null, header: document.getElementById('chat-title').textContent }})"))?;
    let listed = own_row_of(api, &session, &chat);
    s.ok(
        "their first chat is titled \"Your first chat\", never its agent's name: its row, the shell's header and its own title",
        listed["title"] == FIRST_CHAT && shown["row"] == FIRST_CHAT && shown["header"] == FIRST_CHAT && first_name != FIRST_CHAT,
        json!({ "listed": listed, "shown": shown, "agent": first_name }),
    );
    let soul = shell(api, &session, "GET", &format!("/api/f/{}/file?path=SOUL.md", own_named(api, &session, &first_label)?), None, &[])?;
    s.ok(
        "its first agent's job (its SOUL.md) says what it does and never its name",
        soul.status == 200 && soul.text.contains("default agent") && !first_name.is_empty() && !soul.text.contains(&first_name),
        json!({ "name": first_name, "soul": soul.text }),
    );
    let settings = shell(api, &session, "GET", &format!("/api/f/{}/file?path=agent.json", own_named(api, &session, &first_label)?), None, &[])?;
    s.ok(
        "the shell's first agent names no route, so it runs the deployment's default (FIN-1185: no code names one), and no colour: its colour is its identity's",
        settings.status == 200 && settings.body.get("tier").is_none() && settings.body.get("color").is_none(),
        &settings,
    );
    // ready is ready: its computer awake, and the agent following its chat
    let computers = shell(api, &session, "GET", "/api/computers", None, &[])?;
    let subs = shell(api, &session, "GET", &format!("/api/f/{chat}/subscriptions"), None, &[])?;
    let awake = computers.body["computers"][0]["phase"] == "awake";
    let follows = subs.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["channel"] == "chat"));
    s.ok("as the card goes, its computer is awake and the agent follows the chat", awake && follows, json!({ "computer": computers.body["computers"][0]["phase"], "subscriptions": subs.body["subscriptions"] }));
    let first_id = agent_ids(api, &session, &[&first_label])?.remove(0);
    let (hello, seen) = said_hello(s, api, &session, &chat, &first_id, agent_wait);
    s.ok("the agent speaks first: its hello once, and no message of the person's before it", hello && seen.as_array().is_some_and(|l| l.len() == 1), &seen);
    // a reload once it is made shows no card and makes nothing
    b.reload(&page)?;
    let again = b.until(&page, "!document.getElementById('layout').hidden && document.querySelectorAll('#chats .chat-row').length === 1 && !!document.querySelector('#frames iframe')", wait);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let quiet = b.eval_in_frame(&page, &host, "!document.querySelector('.setup-card')").ok() == Some(Value::Bool(true));
    let list = shell(api, &session, "GET", "/api/fragments", None, &[])?;
    let chats_now = list.body["fragments"].as_array().into_iter().flatten().filter(|f| f["kind"] == "chat").count();
    s.ok("reloaded once it is made, the chat shows no card, and nothing is made again", again && quiet && chats_now == 1, chats_now);
    let signed = b.until(&page, "[...document.querySelectorAll('#frames iframe')].some(f => !f.dataset.blocked)", wait);
    let _ = s.eventually(wait, || b.eval_in_frame(&page, &host, "!!document.querySelector('.msg.agent:not(.streaming)')").ok() == Some(Value::Bool(true)));
    let _ = b.screenshot(&page, &shots.join("first-hello.png"));
    // the person's first message, answered by an agent already up
    let t0 = std::time::Instant::now();
    let mut typed = false;
    while t0.elapsed() < wait && !typed {
        let sent = b.eval_in_frame(&page, &host, "(() => { const t = document.getElementById('text'); if (!t || t.disabled) return false; t.value = 'hello there, please help me water the garden'; t.dispatchEvent(new Event('input', { bubbles: true })); document.getElementById('say').requestSubmit(); return true; })()");
        typed = sent.ok() == Some(Value::Bool(true));
        if !typed {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    let t1 = std::time::Instant::now();
    let mut answered = false;
    while typed && t1.elapsed() < wait && !answered {
        answered = b.eval_in_frame(&page, &host, "document.body.innerText").ok().and_then(|v| v.as_str().map(|t| t.contains("water the garden") && t.contains("echo:"))).unwrap_or(false);
        if !answered {
            std::thread::sleep(std::time::Duration::from_millis(250));
        }
    }
    s.ok(
        "its chat is framed, signed in on the chat's own origin, and the agent answers the first message at once",
        signed && typed && answered,
        json!({ "host": host, "typed": typed, "answeredInMs": t1.elapsed().as_millis() as u64 }),
    );
    let sidebar = b.until(&page, "document.getElementById('layout').classList.contains('left-open') && document.getElementById('sidebar').getBoundingClientRect().width > 0", wait);
    s.ok("at a desktop's width the sidebar shows beside the chat", sidebar, "");
    s.ok("the chat frame's accessible name cannot show a tooltip over its contents; the chat's title carries it", b.eval(&page, "(() => { const f = [...document.querySelectorAll('#frames iframe')].find(f => !f.hidden); const n = document.getElementById('chat-title'); return !!f && !f.hasAttribute('title') && f.getAttribute('aria-label') === n.textContent && n.title === n.textContent; })()")? == true, "");
    let _ = b.screenshot(&page, &shots.join("desktop-chat.png"));
    getting_ready_ui(s, api, &mut b, &page, &session, &host, &shots)?;
    doing_ui(s, api, &mut b, &page, &session, &chat, &shots)?;

    // another agent of theirs, made elsewhere (the CLI, or an agent): a row
    // of its own under their main agent, and its chat a chat like any other
    let first_title = row.as_str().unwrap_or("").to_string();
    let one = b.eval(&page, HEROES)?;
    let (reader, reader_chat, reader_id) = extra_agent(api, &session, "reader", "Reader", "keep my reading list")?;
    agents_ui(s, api, &mut b, &page, &session, &first_title, &one, &chat, &reader, &reader_chat, &shots)?;
    let (hello, seen) = said_hello(s, api, &session, &reader_chat, &reader_id, agent_wait);
    anyhow::ensure!(hello, "the Reader's hello: {seen:?}");
    threads_ui(s, api, &mut b, &page, &session, &chat, &reader_id, &shots)?;

    // what came to a chat not open, and another chat with the Reader (its
    // hello shown once it is open: no frame of it before)
    let first_title = row.as_str().unwrap_or("").to_string();
    let me = Person { session: &session, first: &first_label, first_title: &first_title };
    click_chat(&mut b, &page, &reader_chat)?;
    b.until(&page, "document.getElementById('chat-title').textContent === 'Reader'", wait);
    let _ = s.eventually(wait, || b.eval_in_frame(&page, &reader_chat, "!!document.querySelector('.msg.agent:not(.streaming)')").ok() == Some(Value::Bool(true)));
    unread_ui(s, api, &mut b, &page, &me, &reader_chat, &shots)?;
    gardener_ui(s, api, &mut b, &session)?;
    new_chat_ui(s, api, &mut b, &page, &me, &reader_chat, &shots)?;
    launch_late_ui(s, api, &mut b, &page, &me, &reader_chat, &shots)?;
    launch_straight_ui(s, api, &mut b, &page, &me, &reader_chat)?;
    send_press_ui(s, &mut b, &page)?;
    knowledge_ui(s, api, &mut b, &page, &me, &shots)?;
    launch_geometry_ui(s, api, &mut b, &page, &me, &shots)?;

    // both agents in one chat, search, and archiving, as the person uses them
    groups_ui(s, api, &mut b, &page, &me, &shots)?;
    // every chat they have had, in History
    history_ui(s, api, &mut b, &page, &me, &shots)?;
    // the person's agents in any chat's @, and one asking another
    roster_ui(s, api, &mut b, &page, &me, &shots)?;
    ask_cli(s, api, &me)?;
    // the chat list as home (FIN-722): squeezed, its agent, pins, delete
    chat_list_home_ui(s, api, &mut b, &page, &me, &chat, &reader, &reader_id, &shots)?;

    // an app's window: the desktop's (its dock and its windows)
    let desktop = b.until(&page, "document.getElementById('layout').classList.contains('right-open') && document.getElementById('viewer').getBoundingClientRect().width > 0 && !!document.querySelector('#apps #add-app')", wait);
    // its windows (the agents' screens) closed: the desktop itself
    b.eval(&page, "([...document.querySelectorAll('#stack .pane button[aria-label=Close]')].forEach((b) => b.click()), true)")?;
    // no app yet: the dock alone, Add an app over its search, and no words
    // of its own (the person finds asking for one in Add)
    let bare = b.until(&page, "document.getElementById('viewer').classList.contains('is-empty') && !!document.querySelector('#desktop-dock .dock-list')?.checkVisibility()", wait);
    let empty = b.eval(&page, "({ rows: [...document.querySelectorAll('#apps > [data-key]')].filter((r) => r.checkVisibility()).map((r) => r.dataset.key), find: document.getElementById('apps-find').checkVisibility(), words: document.getElementById('viewer').innerText.trim() })")?;
    s.ok(
        "at a desktop's width the desktop shows beside the chat: no apps yet, it is the dock alone, Add an app over its search, saying nothing more",
        desktop && bare && empty["rows"] == json!(["prompts"]) && empty["find"] == true && empty["words"] == "Add an app",
        &empty,
    );
    let _ = b.screenshot(&page, &shots.join("desktop-empty.png"));
    let asked_in = app_prompts_ui(s, api, &mut b, &page, &session, &shots)?;
    // an app made elsewhere, as the CLI makes one from a template (the
    // shell offers none): in the dock with no reload, its window on a click
    let home = cli_home(s, api, &session, "desktop-cli-home")?;
    let made = s.cli_json(api, &home, &["create", "groceries", "--template", "todo", "--title", "groceries", "--json"])?;
    let groceries = made["name"].as_str().unwrap_or("").to_string();
    let docked = b.until(&page, &format!("!!document.querySelector({})", js(&format!("#apps [data-key=\"app:{groceries}\"]"))), wait);
    b.eval(&page, &format!("(document.querySelector({})?.click(), true)", js(&format!("#apps [data-key=\"app:{groceries}\"]"))))?;
    let window = b.until(&page, "document.querySelectorAll('#apps [data-key^=\"app:\"]').length === 1 && document.querySelector('.viewer iframe')", wait);
    s.ok("an app the CLI makes from a template (`fragment create --template todo`) lands in the dock with no reload, and opens in a window on the desktop", label_of(&groceries) == "groceries" && docked && window, &made);
    // its card, once the platform has shot it: read with the shell's session,
    // shown as a blob URL (the shell's CSP allows `img-src blob:`), larger
    // over its icon while a pointer is on it
    let icon = "document.querySelector('#apps [data-key^=\"app:\"]')";
    if s.shoots_cards() {
        let carded = b.until(
            &page,
            &format!("(() => {{ {icon}?.dispatchEvent(new PointerEvent('pointerenter', {{ pointerType: 'mouse' }})); const p = document.querySelector('.card-peek'); const i = p?.querySelector('img'); return !!p && !p.hidden && !!i && i.src.startsWith('blob:') && i.complete && i.naturalWidth === 1280 && i.naturalHeight === 800 && p.getBoundingClientRect().width === 320; }})()"),
            super::site::CARD_WAIT,
        );
        s.ok("a pointer over its dock icon shows its card, a blob URL of the 1280×800 shot, larger above it", carded, b.eval(&page, "document.querySelector('.card-peek')?.outerHTML.slice(0, 200) ?? null")?);
    } else {
        s.skip_card("a pointer over its dock icon shows its card, a blob URL of the 1280×800 shot, larger above it");
    }
    // deployed (its card is shot after), its face is the title it was given, not its template's
    let named = b.eval(&page, &format!("{icon}?.querySelector('.label')?.textContent ?? null"))?;
    s.ok("and its icon is titled with the title its maker gave it, not its template's", named == "groceries", &named);
    let _ = b.screenshot(&page, &shots.join("desktop-app-card.png"));
    b.eval(&page, &format!("({icon}?.dispatchEvent(new PointerEvent('pointerleave')), true)"))?;
    let _ = b.screenshot(&page, &shots.join("desktop-app.png"));
    dock_find_ui(s, api, &mut b, &page, &session, &groceries, &shots)?;
    icon_ui(s, &mut b, &page, &groceries, &shots)?;
    light_dismiss_ui(s, &mut b, &page)?;
    deploying_uploads_ui(s, &mut b, &page, &groceries, &shots)?;
    compose_elsewhere_ui(s, api, &mut b, &page, &session, &asked_in, &groceries)?;
    open_beside_ui(s, api, &mut b, &page, &me, &groceries, &shots)?;
    app_policy_ui(s, api, &mut b, &page, &groceries)?;
    sidebar_live(s, api, &mut b, &page, &session, &shots)?;
    held_list_socket(s, api, &mut b, &page, &session)?;

    // settings, at /settings: what a person needs of their account, its
    // Loading… where the loaded page's content goes
    let id = super::signin::who(api, &session)?["id"].as_str().unwrap_or("").to_string();
    let loading = settings_loading(&mut b, &page, "document.getElementById('settings').click()", wait)?;
    s.ok(
        "settings load in the loaded page's own box: its layout, padding, content and heading where they stay once loaded (no jump), on a desktop",
        loading["ok"] == true,
        &loading,
    );
    let settings = b.until(&page, "location.pathname === '/settings' && ['Account', 'Credit', 'Computer', 'Connections', 'Build with Claude Code or Codex'].every(h => document.getElementById('settings-page').innerText.toUpperCase().includes(h.toUpperCase()))", wait);
    let text = b.eval(&page, "document.getElementById('settings-page').innerText")?;
    let text = text.as_str().unwrap_or("");
    let mut has = |q: &str| b.eval(&page, &format!("!!document.querySelector({q:?})")).ok() == Some(serde_json::json!(true));
    s.ok(
        "settings, at /settings: the account (who they are and signing out, not their npub, which nothing they do uses yet; no Add another sign-in, which WorkOS answered as the same email), credit, computer, connections, and building with a coding agent",
        settings
            && text.contains(&email)
            && !id.is_empty()
            && !text.contains(&id)
            && !text.contains("Add another sign-in")
            && !text.contains("Sign-ins")
            && !has("#settings-page a[href^='/auth/link']")
            && has("#settings-page form[method=post][action='/auth/logout'] button"),
        &text[..text.len().min(600)],
    );
    // SimpleX: its connector's on any seat (D3) where the stack runs doors
    // (a SimpleX connector's door is the platform's: on one that runs none,
    // Settings offers no SimpleX, FIN-1289), and its computer's where an
    // always-on computer whose image does it keeps a link made there before
    // (until it moves to a door: D4; a new link is a door, FIN-947); the
    // stub's bridge never says its image does
    const CONNECTOR_ROW: &str = "#settings-simplex:not([hidden]) [data-simplex-for]:not([data-simplex-computer])";
    const COMPUTER_ROW: &str = "#settings-simplex:not([hidden]) [data-simplex-for][data-simplex-computer]";
    let doors = s.runs_doors();
    let computers = shell(api, &session, "GET", "/api/computers", None, &[])?;
    let said = computers.body["computers"][0].get("simplex").cloned();
    let simplex_id = computers.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    // what their own view says the deployment offers: the e2e's policy is
    // the default (all three), a self-hosted stack's SimpleX alone
    // (devstack's `celld::messengers`, with no public inbox here), and
    // SimpleX's only with doors
    let messengers = shell(api, &session, "GET", "/api/identities/me", None, &[])?.body["messengers"].clone();
    let offered = match (s.on_celld(), doors) {
        (true, true) => json!(["simplex"]),
        (true, false) => json!([]),
        (false, true) => json!(["simplex", "telegram", "slack"]),
        (false, false) => json!(["telegram", "slack"]),
    };
    let nav_shown = has(".settings-nav-link[data-section=settings-simplex]:not([hidden])");
    s.ok(
        if doors {
            "settings offer SimpleX's connector on a computer whose image does not do it (the stub's, as every agent's own computer's), on a stack that runs doors: its section and nav link shown, each agent's Set up its connector's, and the computer's view says nothing of SimpleX"
        } else {
            "settings offer no SimpleX on a stack that runs no doors, where a connector's door could never start: their view's messengers leave it out, and its section and nav link are hidden, no agent's Set up shown (FIN-1289)"
        },
        computers.status == 200 && said.is_none() && messengers == offered && !has(COMPUTER_ROW) && if doors { has(CONNECTOR_ROW) && nav_shown } else { !has(CONNECTOR_ROW) && !has("#settings-simplex:not([hidden])") && !nav_shown },
        json!({ "simplex": said, "messengers": messengers, "doors": doors, "settings": &text[..text.len().min(600)] }),
    );
    // marked what it is, a word each (Paul, 2026-10-31), its nav link still
    // its name alone
    let tags = b.eval(&page, "[[...document.querySelectorAll('#settings-simplex .connector-tag')].map((t) => [t.textContent, t.title]), document.querySelector('.settings-nav-link[data-section=settings-simplex]')?.textContent]")?;
    s.ok(
        "settings mark SimpleX experimental and secure (SimpleX's servers can't read it), a word each, its nav link still \"SimpleX\"",
        tags == json!([[["Experimental", ""], ["Secure", "SimpleX's servers can't read these messages"]], "SimpleX"]),
        &tags,
    );
    // its bridge says its image does (the lever, as `?simplex=1` would) on a
    // $200 seat, its computer kept on. A link made there before doors (its
    // SimpleX chat, as its computer makes one as it links) keeps its
    // computer's row, Open and Set up, until it moves to a door; its holder
    // lets it sleep (Billing's box, Settings left open): its connector's;
    // kept on again, its computer's; its image no longer doing it, its
    // connector's, through the list's socket, with what was typed elsewhere
    // on them kept (Alex's review), and nothing else redrawn
    let first_agent = own_named(api, &session, &first_label)?;
    let op_session = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op_session, &s.operator);
    let on = super::computers::lever_with(api, &simplex_id, json!({ "op": "simplex", "on": true }))?;
    let comped = api.signed(&s.operator, "POST", "/api/admin/seats", Some(&json!({ "email": email, "kind": "seat_always_on" })))?;
    let made = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": format!("{first_label}-simplex"), "template": "chat", "title": "SimpleX" })), &[])?;
    anyhow::ensure!(made.status == 200, "its SimpleX chat: {made}");
    let sx = made.body["name"].as_str().unwrap_or("").to_string();
    let joined = shell(api, &session, "PUT", &format!("/api/f/{sx}/members/{first_id}"), Some(&json!({ "role": "editor" })), &[])?;
    anyhow::ensure!(joined.status == 200, "its agent in its SimpleX chat: {joined}");
    b.eval(&page, "(document.getElementById('settings').click(), true)")?;
    let box_ = "[...document.querySelectorAll('#settings-page label')].find((l) => l.textContent.includes('Let my computer sleep'))?.querySelector('input')";
    // the first agent's row, the connector's or its computer's
    let its = |row: &str| format!("document.querySelector({})", js(&format!("{row}[data-simplex-for={}]", js(&first_agent))));
    let row_is = |which: &str| format!("(!!{} && !{})", its(which), its(if which == CONNECTOR_ROW { COMPUTER_ROW } else { CONNECTOR_ROW }));
    // its connector's Set up where the stack runs doors; else no row at all
    let door_row = || if doors { row_is(CONNECTOR_ROW) } else { format!("(!{} && !{})", its(CONNECTOR_ROW), its(COMPUTER_ROW)) };
    let opens = format!("{}?.closest('.settings-line')?.querySelector('[data-simplex-open]')?.dataset.simplexOpen === {}", its(COMPUTER_ROW), js(&sx));
    let kept_on = b.until(&page, &format!("!!({box_}) && !({box_}).checked && {} && {opens}", row_is(COMPUTER_ROW)), std::time::Duration::from_secs(30));
    b.eval(&page, &format!("({box_}).click(), true"))?;
    let sleeps = b.until(&page, &door_row(), std::time::Duration::from_secs(30));
    b.eval(&page, &format!("({box_}).click(), true"))?;
    let back = b.until(&page, &row_is(COMPUTER_ROW), std::time::Duration::from_secs(30));
    b.eval(&page, "(document.getElementById('build-prompt').value += 'kept as typed', true)")?;
    let off = super::computers::lever_with(api, &simplex_id, json!({ "op": "simplex", "on": false }))?;
    let followed = b.until(&page, &door_row(), wait);
    let kept = b.eval(&page, "location.pathname === '/settings' && document.getElementById('build-prompt').value.endsWith('kept as typed')")?;
    b.eval(&page, "(document.getElementById('build-prompt').value = document.getElementById('build-prompt').value.replace('kept as typed', ''), true)")?;
    s.ok(
        if doors {
            "an always-on computer whose image does SimpleX keeps an agent's link made there before (its SimpleX chat): its computer's row, Open and Set up; let sleep from Billing with Settings left open, its connector's; kept on again, its computer's; its image no longer doing it, its connector's, with nothing else on the page redrawn"
        } else {
            "an always-on computer whose image does SimpleX keeps an agent's link made there before (its SimpleX chat): its computer's row, Open and Set up, though the stack runs no doors; let sleep from Billing with Settings left open, no row (no connector's Set up without doors); kept on again, its computer's; its image no longer doing it, none, with nothing else on the page redrawn"
        },
        on.status == 200 && comped.status == 200 && kept_on && sleeps && back && off.status == 200 && off.body["simplex"] == false && followed && kept == json!(true),
        json!({ "on": on.body, "comped": comped.status, "keptOn": kept_on, "sleeps": sleeps, "back": back, "off": off.body, "followed": followed, "kept": kept, "simplex": b.eval(&page, "document.getElementById('settings-simplex')?.innerText ?? ''")? }),
    );
    // A new SimpleX link is a door, whatever its computer's Sleep setting
    // (FIN-947): its image doing SimpleX again and its computer still kept
    // on (its link's row shows it, as the shell's view says), the agent's
    // SimpleX chat gone, so no link made there, its row is its connector's
    // Set up alone, and stays so
    let again = super::computers::lever_with(api, &simplex_id, json!({ "op": "simplex", "on": true }))?;
    let seen_on = b.until(&page, &format!("!({box_}).checked && {}", row_is(COMPUTER_ROW)), wait);
    let gone = shell(api, &session, "DELETE", &format!("/api/f/{sx}"), None, &[])?;
    let door = b.until(&page, &door_row(), wait);
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let row = b.eval(&page, &format!("(() => {{ const go = {}; return {{ only: {}, kept_on: !({box_}).checked, buttons: [...(go?.closest('.settings-line')?.querySelectorAll('button') ?? [])].map((x) => x.textContent) }}; }})()", its(CONNECTOR_ROW), door_row()))?;
    let buttons = if doors { json!(["Set up"]) } else { json!([]) };
    s.ok(
        if doors {
            "a new SimpleX link is a door: on an always-on computer whose image does SimpleX, an agent with no link made there is offered its connector's Set up alone, never its computer's"
        } else {
            "a new SimpleX link is a door: on an always-on computer whose image does SimpleX, an agent with no link made there is never offered its computer's, and with no doors to run one, no connector's Set up either"
        },
        again.status == 200 && seen_on && matches!(gone.status, 200 | 204) && door && row == json!({ "only": true, "kept_on": true, "buttons": buttons }),
        json!({ "again": again.body, "seenOn": seen_on, "gone": gone.status, "door": door, "row": row }),
    );
    let off = super::computers::lever_with(api, &simplex_id, json!({ "op": "simplex", "on": false }))?;
    anyhow::ensure!(off.status == 200, "the simplex lever off: {off}");
    // as it was for what follows: its computer let sleep, no SimpleX
    shell(api, &session, "PUT", "/api/seat", Some(&json!({ "sleeps": true })), &[])?;
    let account = b.eval(&page, ACCOUNT_SEEN)?;
    s.ok(
        "settings' Account says who is signed in, the email in bold, beside Sign out and Use another account (back to settings); a seat's holder is told nothing a guest is",
        account_shows(&account, &email) && account["noSeat"] == json!([]) && !text.contains("You are a guest"),
        &account,
    );
    let legal = b.eval(&page, LEGAL_LINKS_IN_ACCOUNT)?;
    s.ok(
        "settings' Account ends with Finite's Privacy and Terms, each in a tab of its own",
        legal == json!({ "last": true, "links": [["Privacy", "/privacy", "_blank"], ["Terms", "/terms", "_blank"]], "text": "Privacy · Terms" }),
        &legal,
    );
    release_line_ui(s, api, &mut b, &page)?;
    settings_navigation_ui(s, &mut b, &page)?;
    // a prompt for Claude Code or Codex naming this platform's own llms.txt,
    // copied whole; the CLI's install folded below it
    let prompt = format!("Read {}/llms.txt and help me build: ", api.base);
    let shown = b.eval(&page, "(() => { const p = document.getElementById('build-prompt'); const d = document.querySelector('#settings-page details.settings-install'); return { prompt: p?.value, size: p && getComputedStyle(p).fontSize, mono: !!p && getComputedStyle(p).fontFamily.includes('JetBrains Mono'), line: p?.tagName === 'INPUT', folded: d && !d.open, install: d?.querySelector('pre.command')?.textContent }; })()")?;
    s.ok(
        "settings' Build with Claude Code or Codex: a prompt naming this platform's llms.txt, its text code's, as the commands under it are (13px mono at this width, 16px on a phone, which then does not zoom), one line, and the install folded behind Install it yourself",
        shown["prompt"] == prompt.as_str()
            && shown["size"] == "13px"
            && shown["mono"] == true
            && shown["line"] == true
            && shown["folded"] == true
            && shown["install"].as_str().is_some_and(|i| {
                i.contains(&format!("curl -fsSL {}/cli/fragment-$(uname -s)-$(uname -m).tar.gz | tar -xzf - -C ~/.local/bin", api.base)) && i.contains(&format!("fragment login --host {}", api.base))
            }),
        &shown,
    );
    b.eval(&page, "(() => { window.__copied = null; navigator.clipboard.writeText = async (text) => { window.__copied = text; }; const p = document.getElementById('build-prompt'); p.value += 'a chore wheel'; document.querySelector('#settings-page [data-action=copy-prompt]').click(); return true; })()")?;
    let copied = b.until(&page, &format!("window.__copied === {:?} && document.querySelector('#settings-page [data-action=copy-prompt]').textContent === 'Copied'", format!("{prompt}a chore wheel")), wait);
    s.ok("its Copy copies the prompt as the person finished it, and says so", copied, b.eval(&page, "window.__copied")?);
    // a clipboard that refuses (#438): a write rejected, then none at all
    let copy = "document.querySelector('#settings-page [data-action=copy-prompt]')";
    let unselect = "(() => { const p = document.getElementById('build-prompt'); p.setSelectionRange(0, 0); p.blur(); return true; })()";
    let refused = format!(
        "(() => {{ const v = {COPY_SEEN}; return v.said?.startsWith(\"Couldn't copy it.\") && !/permission/i.test(v.said) && v.button === 'Copy' && v.focused && v.selected; }})()"
    );
    b.until(&page, &format!("{copy}.textContent === 'Copy'"), wait);
    b.eval(&page, unselect)?;
    b.eval(&page, &format!("(navigator.clipboard.writeText = () => Promise.reject(new DOMException('Write permission denied.', 'NotAllowedError')), {copy}.click(), true)"))?;
    let rejected = b.until(&page, &refused, wait);
    let seen = b.eval(&page, COPY_SEEN)?;
    s.ok(
        "a Copy the clipboard refuses says so under the prompt, plainly, and selects the prompt to copy by hand; its button still says Copy",
        rejected,
        &seen,
    );
    b.eval(&page, unselect)?;
    b.eval(&page, &format!("(Object.defineProperty(navigator, 'clipboard', {{ configurable: true, get: () => undefined }}), {copy}.click(), true)"))?;
    let missing = b.until(&page, &refused, wait);
    let none = b.eval(&page, COPY_SEEN)?;
    b.eval(&page, &format!("(delete navigator.clipboard, navigator.clipboard.writeText = async (text) => {{ window.__copied = text; }}, window.__copied = null, {copy}.click(), true)"))?;
    let works = b.until(&page, &format!("window.__copied === {} && {copy}.textContent === 'Copied' && document.getElementById('build-prompt-said').hidden", js(&format!("{prompt}a chore wheel"))), wait);
    s.ok(
        "with no clipboard at all, the same; one that works again copies it, says Copied, and the line goes",
        missing && works,
        json!({ "none": none, "again": b.eval(&page, COPY_SEEN)? }),
    );
    // a press held, then another refused; the first then copies: the later
    // press's word stands (#464 review)
    b.until(&page, &format!("{copy}.textContent === 'Copy'"), wait);
    b.eval(&page, unselect)?;
    b.eval(&page, &format!("(window.__copy = null, navigator.clipboard.writeText = () => new Promise((done) => {{ window.__copy = done; }}), {copy}.click(), true)"))?;
    let held = b.until(&page, "typeof window.__copy === 'function'", wait);
    b.eval(&page, &format!("(window.__first = window.__copy, navigator.clipboard.writeText = () => Promise.reject(new DOMException('Write permission denied.', 'NotAllowedError')), {copy}.click(), true)"))?;
    let later = b.until(&page, &refused, wait);
    // (the first's answer lands within a task of its copy)
    b.eval(&page, "(async () => { window.__first(); await new Promise((r) => setTimeout(r, 0)); return true; })()")?;
    let stands = b.eval(&page, &refused)?;
    b.eval(&page, "(navigator.clipboard.writeText = async (text) => { window.__copied = text; }, true)")?;
    s.ok(
        "a Copy that answers after a newer one was refused changes nothing: the line stays, and the button still says Copy",
        held && later && stands == true,
        b.eval(&page, COPY_SEEN)?,
    );
    // sharing is the Apps page's: Settings have none
    let none = b.eval(&page, "![...document.querySelectorAll('#settings-page h2, #settings-page .settings-nav-link')].some((h) => /sharing/i.test(h.textContent)) && !document.querySelector('#settings-access, #settings-page .access-row')")?;
    s.ok("Settings have no Sharing section: who has access is the Apps page's", settings && none == true, b.eval(&page, "[...document.querySelectorAll('#settings-page h2')].map((h) => h.textContent)")?);
    let skills = own_skills(api, &session)?.into_iter().next().context("the person's skills fragment")?;
    apps_ui(s, &mut b, &page, &skills, &groceries, &chat, &shots)?;
    apps_archive_delete_ui(s, api, &mut b, &page, &session, &shots)?;
    add_skills_ui(s, api, &mut b, &page, &session)?;
    skills_ui(s, api, &mut b, &page, &session)?;
    connections_ui(s, api, &mut b, &page, &session, &email, &chat)?;
    secrets_ui(s, api, &mut b, &page, &session)?;
    settings_race_ui(s, api, &mut b, &page, &session)?;
    settings_read_again_ui(s, &mut b, &page)?;
    notice_ui(s, &mut b, &page, &chat, &shots)?;
    vault_dock_ui(s, api, &mut b, &page, &session, &chat, &shots)?;
    reasoning_ui(s, api, &mut b, &page, &session, &shots)?;
    home_ui(s, api, &mut b, &page, &me, &shots)?;
    one_route_ui(s, api, &mut b, &session, &shots)?;
    models_ui(s, api, &mut b, &page, &session, &chat, &shots)?;
    left_and_back_ui(s, api, &mut b, &page, &session, &chat)?;
    computer_ui(s, api, &mut b, &page, &session, &chat, &shots)?;
    disk_ui(s, api, &mut b, &page, &session, &shots)?;
    storage_ui(s, api, &mut b, &page, &session, &chat, &shots)?;
    update_ui(s, api, &mut b, &page, &session, &shots)?;
    b.color_scheme(&page, "dark")?;
    let _ = b.screenshot(&page, &shots.join("desktop-settings-dark.png"));
    b.color_scheme(&page, "light")?;
    b.eval(&page, "(document.getElementById('settings-page').scrollTop = 1e6, true)")?;
    let _ = b.screenshot(&page, &shots.join("desktop-settings-end.png"));
    b.reload(&page)?;
    let kept = b.until(&page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden && document.getElementById('frames').hidden && [...document.querySelectorAll('#settings-page h2')].some((h) => h.textContent === 'Account')", wait);
    s.ok("a reload stays on settings", kept, b.eval(&page, "location.pathname")?);
    b.click(&page, "#chats .chat-row")?;
    let home = b.until(&page, "location.pathname === '/' && document.getElementById('settings-page').hidden && !document.getElementById('frames').hidden", wait);
    b.eval(&page, "history.back(), true")?;
    let back = b.until(&page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden", wait);
    b.eval(&page, "history.forward(), true")?;
    let forward = b.until(&page, "location.pathname === '/' && document.getElementById('settings-page').hidden", wait);
    s.ok("a chat opened from settings is at /, and back and forward walk between the two", home && back && forward, b.eval(&page, "location.pathname")?);
    // settings fill the work area: a window opened there (an agent's Open)
    // goes back to the open chat, the window beside it, seen
    b.click(&page, "#settings")?;
    let listed = b.until(&page, "location.pathname === '/settings' && [...document.querySelectorAll('#settings-page .settings-section button.row')].some((b) => b.textContent === 'Open')", wait);
    b.eval(&page, "([...document.querySelectorAll('#settings-page .settings-section button.row')].find((b) => b.textContent === 'Open')?.click(), true)")?;
    let seen = b.until(
        &page,
        "location.pathname === '/' && !document.getElementById('layout').classList.contains('settings-view') && document.getElementById('viewer').getBoundingClientRect().width > 0 && !!document.querySelector('#stack .pane iframe')",
        wait,
    );
    s.ok("an agent's Open in settings goes back to the chat, its window beside it", listed && seen, b.eval(&page, "({ path: location.pathname, view: document.getElementById('layout').className, panes: [...document.querySelectorAll('#stack .pane')].map((p) => p.dataset.key) })")?);

    release_ui(s, api, &mut b, &page, &session, &chat, &reader_chat, &groceries, &shots)?;

    // the phone: the list, then a chat
    b.color_scheme(&page, "light")?;
    b.viewport(&page, 375, 812, true)?;
    b.reload(&page)?;
    let phone = b.until(&page, "!document.getElementById('layout').hidden && document.querySelector('#frames iframe')", wait);
    let fits = b.eval(&page, "document.documentElement.scrollWidth <= innerWidth + 1")?;
    s.ok("on a phone it fits its width, a chat open", phone && fits == true, &fits);
    // the open chat names its agent once `__people` answers, in its
    // composer's placeholder ("Message Reader", which no innerText holds;
    // "Reader is waiting for you" while a card of theirs waits there), and
    // the picture waits for it; the frame the shell shows names its
    // fragment (`data-fragment`), whose flat host its page is on
    let open = b.eval(&page, "[...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment ?? null")?;
    let host = open.as_str().unwrap_or_default().to_string();
    const WAITING: &str = " is waiting for you";
    let names = |p: &Value| p.as_str().is_some_and(|p| (p.len() > "Message ".len() && p.starts_with("Message ")) || (p.len() > WAITING.len() && p.ends_with(WAITING)));
    let t0 = std::time::Instant::now();
    let mut placeholder = Value::Null;
    // bounded: the wait, a look every 250 ms
    while !host.is_empty() && t0.elapsed() < wait {
        placeholder = b.eval_in_frame(&page, &host, "document.getElementById('text')?.placeholder ?? null").unwrap_or(Value::Null);
        if names(&placeholder) {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(250));
    }
    s.ok("and the open chat names its agent", names(&placeholder), json!({ "fragment": open, "placeholder": placeholder }));
    let _ = b.screenshot(&page, &shots.join("phone-chat.png"));
    // the list: the sidebar over the chat, its + the launcher, bottom right
    b.click(&page, "#toggle-left")?;
    // (once the list has slid in: its + is fixed within it while it moves)
    let fab_expr = "(() => { const r = document.getElementById('sidebar-new-chat').getBoundingClientRect(); return r.width >= 44 && r.right > innerWidth - 40 && r.bottom > innerHeight - 60; })()";
    let list = b.until(&page, &format!("document.getElementById('layout').classList.contains('left-open') && document.querySelector('.sidebar-shell').getBoundingClientRect().width >= innerWidth - 2 && {fab_expr}"), wait);
    let fab = b.eval(&page, &format!("({{ fab: {fab_expr}, at: (() => {{ const r = document.getElementById('sidebar-new-chat').getBoundingClientRect(); return [r.left, r.top, r.width, innerWidth, innerHeight]; }})() }})"))?;
    let _ = b.screenshot(&page, &shots.join("phone-list.png"));
    s.ok("on a phone the list covers the chat, its + the launcher at its bottom right, a thumb's size", list && fab["fab"] == true, &fab);
    b.eval(&page, "(document.getElementById('scrim').click(), true)")?;
    b.until(&page, "!document.getElementById('layout').classList.contains('left-open')", wait);
    // an app's window on a phone: the desktop is a sheet from the bottom, the
    // chat's top above it; its dock in it (a script's click: under the
    // phone's emulation a second pointer press right after the first
    // reaches no element of the page)
    b.eval(&page, "(document.getElementById('toggle-right').click(), true)")?;
    b.until(&page, "document.getElementById('layout').classList.contains('right-open') && !!document.querySelector('#apps [data-key^=\"app:\"]')", wait);
    b.eval(&page, "(document.querySelector('#apps [data-key^=\"app:\"]')?.click(), true)")?;
    let sheet = b.until(
        &page,
        "(() => { const v = document.getElementById('viewer').getBoundingClientRect(); return document.getElementById('layout').classList.contains('right-open') \
         && Math.abs(v.bottom - innerHeight) < 2 && Math.abs(v.width - innerWidth) < 2 && v.top > 24 && !!document.querySelector('#stack .pane iframe'); })()",
        wait,
    );
    let shown = b.eval(&page, "document.querySelector('#stack .pane')?.dataset.key?.replace(/^app:/, '') ?? ''")?;
    let shown = shown.as_str().unwrap_or_default().to_string();
    let _ = s.eventually(wait, || !shown.is_empty() && b.eval_in_frame(&page, &shown, "document.readyState").ok() == Some(json!("complete")));
    let _ = b.screenshot(&page, &shots.join("phone-sheet.png"));
    s.ok(
        "on a phone an app's window opens as a sheet from the bottom, the chat's top showing above it",
        sheet,
        b.eval(&page, "(() => { const v = document.getElementById('viewer').getBoundingClientRect(); return { top: v.top, bottom: v.bottom, width: v.width, innerWidth, innerHeight }; })()")?,
    );
    phone_ui(s, api, &mut b, &page, &session, &shots)?;
    phone_sheet_still(s, &mut b, &page, &shots)?;
    // before the desktop's settling, which draws it afresh after
    agent_share_ui(s, api, &mut b, &page, &me, &shots)?;
    desktop_settle_ui(s, &mut b, &page)?;
    // last: it renames the person's first agent, which the checks above name
    faces_ui(s, api, &mut b, &page, &me, &chat, &shots)?;
    // and a third agent, which none of the checks above counts
    add_agent_ui(s, api, &mut b, &page, &session, &shots)?;
    screens_row_ui(s, &mut b, &page, &shots)?;
    diagnose_ui(s, api, &mut b, &page, &session, &shots)?;
    remove_agent_ui(s, api, &mut b, &page, &session, &shots)?;
    b.close(page)?;
    first_chat_release_ui(s, api, &mut b)?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    // their computer unread from the page's start: theirs, then a new person's
    refresh_failed_start_ui(s, api, &mut b, &shots)?;
    first_run_put_off_ui(s, api, &mut b, &shots)?;
    first_run_beside_shared_ui(s, api, &mut b, &shots)?;
    must_answer_ui(s, api, &mut b, &session, &shots)?;
    older_release_ui(s, api, &mut b, &session)?;
    // a guest, in this browser, who then signs in to this seat
    guest_ui(s, api, &mut b, &email, &shots)?;
    println!("      (screenshots: {})", shots.display());
    Ok(())
}

/// The shell drawn nothing for a while (#470's run: one of shell.js's
/// imports never came, and the page stayed blank with nothing to press;
/// its first answer never coming leaves it the same): it says it is still
/// loading, with a reload of the same page, and only then. Valid: a page
/// that loads never says it (drawn, it takes the line away). Its bundle
/// (`shell.<hash>.js`, its one script) refused: nothing for a while (a slow
/// load is no failure), then "Still loading… Reload", its words and link on
/// a phone's screen too, as a tab of the last release asking for its bundle
/// after a deploy sees it; its Reload, the bundle let through, loads the same page,
/// and the shell starts. Its scripts come but who is signed in is never
/// answered: the same, and its Reload draws the shell.
fn still_loading_ui(s: &mut Suite, api: &Api, b: &mut Browser, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let line = "document.getElementById('still-loading')";
    let started = "(!document.getElementById('first-run').hidden || !document.getElementById('layout').hidden)";
    let home = format!("{}/", api.base);
    let page = b.open(&home)?;
    let up = b.until(&page, started, wait);
    let gone = b.eval(&page, &format!("!{line}"))?;
    s.ok("a shell page that loads starts, and never says it is still loading (the line is taken away)", up && gone == true, &gone);
    b.close(page)?;

    let page = b.open_blocking(&home, &["*/__shell/shell.*.js"])?;
    b.viewport(&page, 1280, 800, false)?;
    let t0 = std::time::Instant::now();
    let quiet = b.until(&page, &format!("document.readyState === 'complete' && !!{line} && getComputedStyle({line}).visibility === 'hidden'"), wait);
    let shown = b.until(&page, &format!("!!{line} && getComputedStyle({line}).visibility === 'visible'"), wait);
    let after = t0.elapsed();
    let seen = b.eval(&page, &format!("({{ said: {line}?.textContent ?? null, link: {line}?.querySelector('a')?.href ?? null, started: {started} }})"))?;
    let _ = b.screenshot(&page, &shots.join("still-loading.png"));
    s.ok(
        "its bundle refused: nothing at first, then \"Still loading… Reload\", the link to this same page, the shell not started",
        quiet && shown && after >= std::time::Duration::from_secs(8) && seen["said"] == "Still loading… Reload" && seen["link"] == home.as_str() && seen["started"] == false,
        json!({ "seen": seen, "afterMs": after.as_millis() as u64 }),
    );
    b.viewport(&page, 375, 812, true)?;
    let on_screen = format!(
        "innerWidth === 375 && document.documentElement.scrollWidth <= innerWidth && [{line}.firstChild, {line}.querySelector('a')].every((n) => {{ const r = document.createRange(); r.selectNodeContents(n); const b = r.getBoundingClientRect(); return b.width > 0 && b.left >= 0 && b.right <= innerWidth && b.top >= 0 && b.bottom <= innerHeight; }})"
    );
    let fits = b.until(&page, &on_screen, wait);
    let _ = b.screenshot(&page, &shots.join("phone-375-still-loading.png"));
    s.ok("on a phone, its words and its Reload are on screen", fits, b.eval(&page, &format!("{line}?.getBoundingClientRect().toJSON() ?? null"))?);
    b.unblock(&page)?;
    b.viewport(&page, 1280, 800, false)?;
    b.click(&page, "#still-loading a")?;
    let reloaded = b.until(&page, &format!("{started} && !{line}"), wait);
    s.ok("its Reload, the bundle let through now, loads the same page, and the shell starts", reloaded, b.eval(&page, "location.href")?);
    b.close(page)?;

    // its scripts came, and the first thing it asks (who is signed in) is
    // never answered: the first document's ask alone, so its Reload is not
    let hold_me = "if (window === window.top && !sessionStorage.getItem('e2e-held-me')) { sessionStorage.setItem('e2e-held-me', '1'); \
        const real = window.fetch.bind(window); window.__heldMe = false; \
        window.fetch = (url, o) => { if (String(url) === '/api/identities/me') { window.__heldMe = true; return new Promise(() => {}); } return real(url, o); }; }";
    let page = b.open_with_script(&home, hold_me)?;
    b.viewport(&page, 1280, 800, false)?;
    let t0 = std::time::Instant::now();
    let quiet = b.until(&page, &format!("window.__heldMe === true && !!{line} && getComputedStyle({line}).visibility === 'hidden'"), wait);
    let shown = b.until(&page, &format!("!!{line} && getComputedStyle({line}).visibility === 'visible'"), wait);
    let after = t0.elapsed();
    let seen = b.eval(&page, &format!("({{ said: {line}?.textContent ?? null, started: {started}, held: window.__heldMe }})"))?;
    s.ok(
        "its scripts come but who is signed in is never answered: nothing at first, then \"Still loading… Reload\", nothing of the shell drawn",
        quiet && shown && after >= std::time::Duration::from_secs(8) && seen["said"] == "Still loading… Reload" && seen["started"] == false,
        json!({ "seen": seen, "afterMs": after.as_millis() as u64 }),
    );
    // (a press, as a script's: with no line, a FAIL here, the checks after it made)
    b.eval(&page, "(document.querySelector('#still-loading a')?.click(), true)")?;
    let reloaded = b.until(&page, &format!("{started} && !{line}"), wait);
    s.ok("its Reload, answered this time, draws the shell, and the line is gone", reloaded, b.eval(&page, "location.href")?);
    b.close(page)?;
    Ok(())
}

/// The page's visibility as `v` (`hidden` or `visible`), as a phone's app
/// switcher or another tab makes it (headless Chrome's page is always on
/// screen, so its document says so in place of the browser).
fn visibility(v: &str) -> String {
    format!(
        "(() => {{ Object.defineProperty(document, 'visibilityState', {{ configurable: true, get: () => {v:?} }}); \
         Object.defineProperty(document, 'hidden', {{ configurable: true, get: () => {v:?} === 'hidden' }}); document.dispatchEvent(new Event('visibilitychange')); return true; }})()"
    )
}

/// Settings' build prompt after a Copy: the line under it, when it shows
/// (`said`), its button's label, and whether the prompt has the focus and
/// is selected whole.
const COPY_SEEN: &str = "(() => { const p = document.getElementById('build-prompt'); const said = document.getElementById('build-prompt-said'); \
    return { said: said && !said.hidden && said.checkVisibility() ? said.textContent : null, button: document.querySelector('#settings-page [data-action=copy-prompt]')?.textContent ?? null, \
      focused: !!p && document.activeElement === p, selected: !!p && p.value.length > 0 && p.selectionStart === 0 && p.selectionEnd === p.value.length }; })()";

/// Settings' Account section's Privacy and Terms: whether they end it, and
/// their links (text, href, target) and words.
const LEGAL_LINKS_IN_ACCOUNT: &str = "(() => { const s = [...document.querySelectorAll('#settings-page .settings-section')].find((s) => s.querySelector(':scope > h2')?.textContent === 'Account'); \
    const p = s?.querySelector('.legal-links'); return { last: !!p && s.lastElementChild === p, links: [...(p?.querySelectorAll('a') ?? [])].map((a) => [a.textContent, a.getAttribute('href'), a.target]), text: p?.textContent ?? null }; })()";

/// Settings' last line (shell.js `releaseLine`): the release it names, its
/// words, its link (href, target), its time (seconds, from `datetime`) and
/// the page's deployed meta, whether it ends Settings, and the Computer
/// section's Version.
const RELEASE_LINE: &str = "(() => { const p = document.querySelector('#settings-page .settings-release'); const a = p?.querySelector('a'); const t = p?.querySelector('time'); \
    const v = [...document.querySelectorAll('#settings-page .settings-line')].find((l) => l.querySelector('.settings-key')?.textContent === 'Version'); \
    return p && { release: p.dataset.release, text: p.textContent, link: a && [a.textContent, a.getAttribute('href'), a.target], at: t && Date.parse(t.dateTime) / 1000, said: t?.textContent ?? null, \
      meta: document.querySelector('meta[name=fragment-release-deployed]')?.content ?? null, last: p.parentElement.lastElementChild === p, version: v?.querySelector('.settings-value')?.textContent ?? null }; })()";

/// Settings end with the release this page is, as the node reports it
/// (`x-fragment-deploy`), when it was deployed and the version its
/// computer runs (shell.js `releaseLine`), small and muted. Valid: the
/// node's own release (`dev` here, no commit: no link) and its time;
/// a commit's id (the release cookie naming one, as a deploy would) links
/// to that commit on GitHub, in a tab of its own. The browser goes back to
/// the node's own release, settings loaded, whatever happened.
fn release_line_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let own = api.unsigned("HEAD", "/healthz", None)?.header("x-fragment-deploy");
    let checked = release_line_steps(s, api, b, page, &own, wait);
    b.set_cookie(&format!("{}/", api.base), RELEASE_COOKIE, "")?;
    b.reload(page)?;
    let back = b.until(page, &format!("document.querySelector('#settings-page .settings-release')?.dataset.release === {}", js(&own)), wait);
    anyhow::ensure!(back, "settings, back on the node's own release ({own}): {}", b.eval(page, RELEASE_LINE)?);
    checked
}

fn release_line_steps(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, own: &str, wait: std::time::Duration) -> Result<()> {
    let shown = |b: &mut Browser, id: &str| -> Result<Value> {
        b.until(page, &format!("document.querySelector('#settings-page .settings-release')?.dataset.release === {}", js(id)), wait);
        b.eval(page, RELEASE_LINE)
    };
    let line = shown(b, own)?;
    let is_commit = (7..=40).contains(&own.len()) && own.bytes().all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c));
    let link = if is_commit { json!([own, format!("https://github.com/finitecomputer/fragment/commit/{own}"), "_blank"]) } else { Value::Null };
    let version = line["version"].as_str().unwrap_or("");
    let said = line["said"].as_str().unwrap_or("");
    s.ok(
        "Settings end with the release the node reports, when it was deployed, and the version its computer runs: one small line, its commit (none here) a link",
        line["release"] == own
            && line["link"] == link
            && line["last"] == true
            && line["meta"].as_str().and_then(|m| m.parse::<f64>().ok()).is_some_and(|m| line["at"].as_f64() == Some(m))
            && !said.is_empty()
            && !version.is_empty()
            && line["text"] == format!("Release {own} · {said} · Computer {version}").as_str(),
        &line,
    );
    // a deploy's commit, to this browser: its id links to it
    let commit = "0377c876abcd";
    b.set_cookie(&format!("{}/", api.base), RELEASE_COOKIE, commit)?;
    b.reload(page)?;
    let line = shown(b, commit)?;
    s.ok(
        "a release that is a commit links to it on GitHub, in a tab of its own",
        line["release"] == commit
            && line["link"] == json!([commit, format!("https://github.com/finitecomputer/fragment/commit/{commit}"), "_blank"])
            && line["text"].as_str().is_some_and(|t| t.starts_with(&format!("Release {commit} · "))),
        &line,
    );
    Ok(())
}

/// The chat's composer, ready for the person: its page has its hello.
const COMPOSER_READY: &str = "(() => { const t = document.getElementById('text'); return !!t && !t.disabled && document.getElementById('say')?.dataset.ready === '1'; })()";

/// A file chosen in a chat's composer, as its picker hands it over: how
/// many its composer holds then.
const PICK_FILE: &str = "(() => { const p = document.getElementById('attachment-picker'); const d = new DataTransfer(); d.items.add(new File(['kept through the deploy'], 'note.txt', { type: 'text/plain' })); \
    p.files = d.files; p.dispatchEvent(new Event('change')); return document.querySelectorAll('#attachments .attachment-chip').length; })()";

/// What the shell hears chats' pages say of what they hold, in order, in
/// `window.__told` (`[fragment, what, busy]`): each one's hello
/// (`agents?`, its `busy` too) and each `busy`. Heard by a listener of the
/// shell's page, so a later look at it sees what the shell made of it.
const TOLD: &str = "(window.__told || (window.__told = [], addEventListener('message', (e) => { if (e.data?.fragment !== 'agents?' && e.data?.fragment !== 'busy') return; \
    const f = [...document.querySelectorAll('#frames iframe')].find((x) => x.contentWindow === e.source); if (f) window.__told.push([f.dataset.fragment, e.data.fragment, e.data.busy === true]); })), true)";

/// Whether the last the shell heard from `chat`'s page (`TOLD`) is that
/// it holds what no storage keeps.
fn told_busy(chat: &str) -> String {
    format!("(window.__told ?? []).filter((t) => t[0] === {}).at(-1)?.[2] === true", js(chat))
}

/// Whether the shell has heard `chat`'s page's hello (`TOLD`).
fn told_hello(chat: &str) -> String {
    format!("(window.__told ?? []).some((t) => t[0] === {} && t[1] === 'agents?')", js(chat))
}

/// Every chat's frame the shell adds from now held off screen, as a page
/// not yet drawn is: its page runs, and is not yet shown (so has said no
/// hello: templates/chat/site/chat.js) until `FRAMES_ON_SCREEN`. A sheet
/// built in the page, as the shell's CSP (`style-src 'self'`) refuses a
/// `<style>` added to it.
const FRAMES_OFF_SCREEN: &str = "(() => { for (const f of document.querySelectorAll('#frames iframe')) f.dataset.e2eEarlier = ''; \
    const s = new CSSStyleSheet(); s.replaceSync('#frames iframe:not([data-e2e-earlier]) { translate: 0 -300vh !important; }'); window.__offScreen = s; \
    document.adoptedStyleSheets = [...document.adoptedStyleSheets, s]; return true; })()";
const FRAMES_ON_SCREEN: &str = "(document.adoptedStyleSheets = document.adoptedStyleSheets.filter((s) => s !== window.__offScreen), document.querySelectorAll('#frames iframe').forEach((f) => delete f.dataset.e2eEarlier), true)";

/// The chat's composer's files taken out again.
const REMOVE_FILE: &str = "(() => { for (const b of [...document.querySelectorAll('#attachments .attachment-remove')]) b.click(); return document.querySelectorAll('#attachments .attachment-chip').length === 0; })()";

/// A chat page's next post to its `chat` channel held (`window.__holdPosts`),
/// until `window.__postHeld()`, then answered as it would be, or refused
/// (`window.__failPosts`: a 400, which no retry of the library's takes back),
/// as a slow or failing network's are.
const HOLD_POSTS: &str = "(() => { if (!window.__realFetch) window.__realFetch = window.fetch; window.__postHeld = null; \
    window.fetch = async (url, o) => { if (String(url).includes('__op/channels/chat') && window.__holdPosts) { window.__holdPosts = false; const fail = window.__failPosts; \
      await new Promise((r) => { window.__postHeld = r; }); \
      if (fail) return new Response(JSON.stringify({ error: 'invalid', message: 'refused for the test' }), { status: 400, headers: { 'content-type': 'application/json' } }); } \
      return window.__realFetch(url, o); }; return true; })()";

/// The draft a chat's page keeps in its own origin's storage (chat.js `DRAFT_KEY`).
const DRAFT: &str = "JSON.parse(localStorage.getItem('fragment.chat.draft.v1'))";

/// The cookie a local fleet's answers to a request name its release by
/// (docs/api.md, Test levers): this browser meets a deploy.
const RELEASE_COOKIE: &str = "fragment_e2e_release";

/// A new release under an open shell (docs/api.md, The shell, "A new
/// release"): the release cookie makes every answer of the node to this
/// browser, and the shell's page, name another release, as a deploy does.
/// Valid: hidden, the page reloads at once onto it, where it was (its chat,
/// its app's window); on screen it waits, and reloads at the person's next
/// move unless a chat's page is busy with what no storage keeps: a file
/// chosen, a message that failed while newer words were typed, a retry of
/// it under way, a quote chosen, a file picked the moment the page hides
/// (heard before the reload is decided), and a file picked while a reload
/// is under way (its answer slow), which stops it. Words typed in a chat
/// are its page's to keep: typed a moment
/// before the reload (nothing waited for), they are in its composer after
/// it, and after a reload by hand too. Replay: the release it runs said
/// again, and the release it just left answering again (a deploy's old
/// side), reload nothing: no loop. The words are their person's: another
/// account signed in to the tab opens the same chat to an empty composer
/// (the first one's draft gone), and signing out or Use another account
/// has each chat's page let its draft go before the form is sent.
/// Invalid: a cookie naming no release, or none, is answered as the node's
/// own. The browser goes back to the node's own, and to its person,
/// whatever happened.
#[allow(clippy::too_many_arguments)]
fn release_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, other: &str, app: &str, shots: &std::path::Path) -> Result<()> {
    let checked = release_steps(s, api, b, page, session, chat, other, app, shots);
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    b.set_cookie(&format!("{}/", api.base), RELEASE_COOKIE, "")?;
    // the page as the node's own release answers it, its composer emptied (its draft with it), at home
    let _ = b.eval_in_frame(page, chat, &fill("#text", ""));
    std::thread::sleep(std::time::Duration::from_millis(500));
    b.eval(page, "(history.replaceState(null, '', '/'), true)")?;
    reload_shell(b, page)?;
    checked
}

/// The shell reloaded by hand, and up again: its new page's layout shown
/// and a chat's frame in it (the old page, marked, is not taken for it).
fn reload_shell(b: &mut Browser, page: &Page) -> Result<bool> {
    b.eval(page, "(window.__before_reload = true, true)")?;
    b.reload(page)?;
    Ok(b.until(page, "!window.__before_reload && !document.getElementById('layout').hidden && !!document.querySelector('#frames iframe')", std::time::Duration::from_secs(30)))
}

#[allow(clippy::too_many_arguments)]
fn release_steps(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, other: &str, app: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let platform = format!("{}/", api.base);
    // a request as this browser's would be, the release cookie naming `id`
    let named = |method: &'static str, path: &str, id: &str| {
        let cookie = Some(format!("fragment_session={session}; {RELEASE_COOKIE}={id}"));
        let extra = vec![("x-fragment-shell", "1".to_string()), ("sec-fetch-site", "same-origin".to_string())];
        api.call(Call { method, url: format!("{}{path}", api.base), cookie, extra, ..Call::default() })
    };
    // a person's press on a row or a button, as a script's click (its
    // handler, wherever a pointer would be): whether it was there
    // pressed as the person would: a chat past its section's five after its More
    let press = |b: &mut Browser, selector: &str| -> Result<bool> {
        Ok(b.eval(page, &format!("(() => {{ const e = document.querySelector({s}) ?? ({UNFOLD}, document.querySelector({s})); e?.click(); return !!e; }})()", s = js(selector)))? == true)
    };
    // a negative check's look: past the shell's own wait after a press (0.4 s)
    let quiet = std::time::Duration::from_secs(3);
    let run = crate::api::now_s();
    let (next, after) = (format!("e2e-next-{run}"), format!("e2e-after-{run}"));
    let meta = |id: &str| format!("document.querySelector('meta[name=fragment-release]')?.content === {}", js(id));
    let shown = |name: &str| format!("[...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(name));
    let window = format!("!!document.querySelector({})", js(&format!("#stack .pane[data-key=\"app:{app}\"] iframe")));
    // a chat's row's button (the row opens by it)
    let row = |name: &str| format!("#chats [data-key={}] .chat-open", js(&format!("chat:{name}")));
    let composer = |b: &mut Browser| b.eval_in_frame(page, chat, "({ text: document.getElementById('text')?.value ?? null, files: document.querySelectorAll('#attachments .attachment-chip').length })").unwrap_or(Value::Null);
    let ready = |s: &Suite, b: &mut Browser| s.eventually(wait, || b.eval_in_frame(page, chat, COMPOSER_READY).ok() == Some(Value::Bool(true)));
    let me_id = super::signin::who(api, session)?["id"].as_str().unwrap_or("").to_string();

    // the cookie: one naming no release, or none at all, is answered as the node's own
    let own = api.unsigned("HEAD", "/healthz", None)?.header("x-fragment-deploy");
    let bad = named("HEAD", "/healthz", "not*a*release")?;
    let empty = named("HEAD", "/healthz", "")?;
    s.ok(
        "a release cookie naming no release, empty, or none at all, is answered as the node's own",
        fragment_core::release::valid(&own) && own != next && bad.header("x-fragment-deploy") == own && empty.header("x-fragment-deploy") == own,
        json!({ "own": own, "bad": bad.header("x-fragment-deploy"), "empty": empty.header("x-fragment-deploy") }),
    );

    // the shell, fresh on the node's own release: its first chat open, empty, and an app's window
    b.set_cookie(&platform, RELEASE_COOKIE, "")?;
    let fresh = reload_shell(b, page)?;
    anyhow::ensure!(fresh && b.until(page, &format!("!!document.querySelector({})", js(&row(chat))), wait), "the shell reloaded, its first chat listed");
    press(b, &row(chat))?;
    b.eval(page, &format!("(document.querySelector({})?.click(), true)", js(&format!("#apps [data-key=\"app:{app}\"]"))))?;
    let set = b.until(page, &format!("{} && {window}", shown(chat)), wait) && ready(s, b);
    let open = "({ title: document.getElementById('chat-title')?.textContent, shown: [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment, panes: [...document.querySelectorAll('#stack .pane')].map((p) => p.dataset.key), path: location.pathname })";
    anyhow::ensure!(set, "the shell's first chat ({chat}) and an app's window (app:{app}) open: {}", b.eval(page, open)?);
    b.eval_in_frame(page, chat, &fill("#text", ""))?;
    b.eval(page, "(window.__release = 1, true)")?;

    // a deploy, to this browser: every answer names another release, the page's too
    b.set_cookie(&platform, RELEASE_COOKIE, &next)?;
    let health = named("HEAD", "/healthz", &next)?;
    let me = named("GET", "/api/identities/me", &next)?;
    let fresh = named("GET", "/", &next)?;
    let others = shell(api, session, "GET", "/api/identities/me", None, &[])?;
    s.ok(
        "with the cookie, every answer of the node names that release (its health, the API's, the shell's page and its meta), calls inside it still work, and a request without it is answered as before",
        health.header("x-fragment-deploy") == next
            && me.status == 200
            && me.header("x-fragment-deploy") == next
            && fresh.text.contains(&format!(r#"<meta name="fragment-release" content="{next}">"#))
            && others.status == 200
            && others.header("x-fragment-deploy") == own,
        json!({ "health": health.header("x-fragment-deploy"), "api": [me.status, me.header("x-fragment-deploy")], "without": others.header("x-fragment-deploy") }),
    );
    // hidden, it asks which release runs now and reloads at once
    b.eval(page, &visibility("hidden"))?;
    let reloaded = b.until(page, &format!("!window.__release && {} && {} && {window}", meta(&next), shown(chat)), wait);
    s.ok(
        "a new release, and the page hidden (a phone's app switched away from): it reloads at once onto it, its chat open again and its app's window too",
        reloaded,
        b.eval(page, "({ mark: window.__release ?? null, release: document.querySelector('meta[name=fragment-release]')?.content, panes: [...document.querySelectorAll('#stack .pane')].map((p) => p.dataset.key) })")?,
    );

    // on screen, another release is waited on: nothing reloads under the person
    let ready_now = ready(s, b);
    b.eval(page, "(window.__release = 2, true)")?;
    b.set_cookie(&platform, RELEASE_COOKIE, &after)?;
    b.eval(page, &visibility("visible"))?;
    let seen = b.until(page, &format!("document.documentElement.dataset.releaseNext === {}", js(&after)), wait);
    std::thread::sleep(quiet);
    let stayed = b.eval(page, &format!("window.__release === 2 && {}", meta(&next)))? == true;
    s.ok("another release, seen as the page is shown again: on screen, it waits, the page as it was", ready_now && seen && stayed, json!({ "seen": seen, "stayed": stayed }));
    // a file chosen in a chat (which no storage keeps): its page says it is
    // busy, and the person's next move, another chat, reloads nothing
    let attached = b.eval_in_frame(page, chat, PICK_FILE)?;
    press(b, &row(other))?;
    let moved = b.until(page, &shown(other), wait);
    std::thread::sleep(quiet);
    let held = composer(b);
    let stayed = b.eval(page, &format!("window.__release === 2 && {}", meta(&next)))? == true;
    s.ok(
        "a chat's page busy with what no storage keeps (a file chosen) holds the reload: the person's next move, another chat, opens it and reloads nothing",
        attached == 1 && moved && stayed && held["files"] == 1,
        json!({ "composer": held, "stayed": stayed }),
    );
    // back in the first chat, the file gone: what else no storage keeps
    // holds the page hidden (Alex's review of #406)
    press(b, &row(chat))?;
    b.until(page, &shown(chat), wait);
    b.eval_in_frame(page, chat, REMOVE_FILE)?;
    let stays_hidden = |b: &mut Browser| -> Result<bool> {
        b.eval(page, &visibility("hidden"))?;
        std::thread::sleep(quiet);
        let stayed = b.eval(page, &format!("window.__release === 2 && {}", meta(&next)))? == true;
        b.eval(page, &visibility("visible"))?;
        Ok(stayed)
    };
    let in_chat = |s: &Suite, b: &mut Browser, expr: &str| s.eventually(wait, || b.eval_in_frame(page, chat, &format!("!!({expr})")).ok() == Some(Value::Bool(true)));
    // a message that fails while newer words are typed: its words are in its bubble alone
    b.eval_in_frame(page, chat, HOLD_POSTS)?;
    b.eval_in_frame(page, chat, "(window.__holdPosts = true, window.__failPosts = true, true)")?;
    b.eval_in_frame(page, chat, &format!("(() => {{ {}; document.getElementById('say').requestSubmit(); return true; }})()", fill("#text", "the message that fails")))?;
    let pending = in_chat(s, b, "typeof window.__postHeld === 'function'");
    b.eval_in_frame(page, chat, &fill("#text", "newer words"))?;
    b.eval_in_frame(page, chat, "(window.__postHeld(), true)")?;
    let failed = in_chat(s, b, "!!document.querySelector('.message-error .message-retry')");
    let stayed = stays_hidden(b)?;
    let held = composer(b);
    s.ok(
        "a message that failed while newer words were typed (its words in its bubble alone, with Retry) holds the reload: hidden, the page stays",
        pending && failed && stayed && held["text"] == "newer words",
        json!({ "pending": pending, "failed": failed, "stayed": stayed, "composer": held }),
    );
    // its retry under way holds it too; sent, the page is busy no more
    b.eval_in_frame(page, chat, "(window.__holdPosts = true, window.__failPosts = false, window.__postHeld = null, document.querySelector('.message-error .message-retry').click(), true)")?;
    let retrying = in_chat(s, b, "typeof window.__postHeld === 'function'");
    let stayed = stays_hidden(b)?;
    b.eval_in_frame(page, chat, "(window.__postHeld(), true)")?;
    let sent = in_chat(s, b, "!document.querySelector('.message-error') && !document.querySelector('.msg.user.mine.sending')");
    s.ok("a retry of it under way holds the reload too, and it is sent once let go", retrying && stayed && sent, json!({ "retrying": retrying, "stayed": stayed, "sent": sent }));
    // a quote chosen holds it, and unquoted, holds it no more
    b.eval_in_frame(page, chat, "([...document.querySelectorAll('.msg .reply')].pop()?.click(), true)")?;
    let quoting = in_chat(s, b, "!document.getElementById('quoting').hidden");
    let stayed = stays_hidden(b)?;
    let quoted = b.eval_in_frame(page, chat, "!document.getElementById('quoting').hidden")? == true;
    b.eval_in_frame(page, chat, "(document.getElementById('unquote').click(), true)")?;
    s.ok("a quote chosen holds the reload: hidden, the page stays, and the quote with it", quoting && stayed && quoted, json!({ "quoting": quoting, "stayed": stayed }));
    // a file picked and the page hidden at once: the page's word of it, sent
    // just before, is heard before the reload is decided
    b.eval_in_frame(page, chat, PICK_FILE)?;
    let stayed = stays_hidden(b)?;
    let held = composer(b);
    b.eval_in_frame(page, chat, REMOVE_FILE)?;
    s.ok("a file picked the moment the page is hidden is heard before the reload is decided: the page stays, the file kept", stayed && held["files"] == 1, json!({ "stayed": stayed, "composer": held }));
    // a reload under way (its answer slow, a phone's), a file picked before
    // the new page comes: the reload is stopped, the page and the file kept.
    // That it is under way (its `beforeunload`) is seen from another page
    // of the platform's origin, through their storage: the page's own
    // session is held from the moment its navigation starts until it ends,
    // so a look at the page itself can miss the moment and see only the new
    // page come in (Alex's, from #430)
    std::thread::sleep(std::time::Duration::from_millis(300));
    let leaving_key = js(&format!("e2e-leaving-{run}"));
    let witness = b.open(&format!("{platform}healthz"))?;
    let cleared = format!("location.pathname === '/healthz' && (localStorage.removeItem({leaving_key}), true)");
    anyhow::ensure!(b.until(&witness, &cleared, wait), "a page of the platform's origin opens, to see the shell's reload begin");
    b.eval(page, &format!("(addEventListener('beforeunload', () => localStorage.setItem({leaving_key}, '1'), {{ once: true }}), true)"))?;
    b.latency(page, 4_000)?;
    b.eval(page, &visibility("hidden"))?;
    let leaving = b.until(&witness, &format!("localStorage.getItem({leaving_key}) === '1'"), wait);
    // (the frame's own session: the page's waits on its navigation)
    let picked = b.eval_in_isolated_frame(chat, PICK_FILE)?;
    std::thread::sleep(std::time::Duration::from_secs(6));
    b.latency(page, 0)?;
    b.eval(&witness, &cleared)?;
    b.close(witness)?;
    let stayed = b.eval(page, &format!("window.__release === 2 && {}", meta(&next)))? == true;
    b.eval(page, &visibility("visible"))?;
    let held = composer(b);
    s.ok(
        "a file picked while a reload is under way (its answer slow) stops it: the page stays as it was, the file kept",
        leaving && picked == 1 && stayed && held["files"] == 1,
        json!({ "leaving": leaving, "stayed": stayed, "composer": held }),
    );
    b.eval_in_frame(page, chat, REMOVE_FILE)?;
    // the file gone, words typed and the page hidden at once (nothing waited
    // for): it reloads, and the words are in their chat's composer after it
    let words = "a thought half typed before the deploy";
    let removed = b.eval_in_frame(page, chat, "document.querySelectorAll('#attachments .attachment-chip').length === 0")?;
    // (its page tells the shell it is busy no more: a message, a moment)
    std::thread::sleep(std::time::Duration::from_millis(300));
    b.eval_in_frame(page, chat, &fill("#text", words))?;
    b.eval(page, &visibility("hidden"))?;
    let reloaded = b.until(page, &format!("!window.__release && {} && {}", meta(&after), shown(chat)), wait);
    let back = s.eventually(wait, || b.eval_in_frame(page, chat, &format!("document.getElementById('text')?.value === {}", js(words))).ok() == Some(Value::Bool(true)));
    let kept = b.eval_in_frame(page, chat, DRAFT)?;
    let _ = b.screenshot(page, &shots.join("release-words-back.png"));
    s.ok(
        "the file gone, words typed and the page hidden the same moment: it reloads onto the new release, and the words are in their chat's composer again, kept by its own page as its person's",
        removed == true && reloaded && back && kept["who"] == me_id.as_str() && kept["text"] == words,
        json!({ "composer": composer(b), "kept": kept }),
    );
    // any reload: by hand, the words are there again
    let again = reload_shell(b, page)? && b.until(page, &shown(chat), wait) && s.eventually(wait, || b.eval_in_frame(page, chat, &format!("document.getElementById('text')?.value === {}", js(words))).ok() == Some(Value::Bool(true)));
    s.ok("and after a reload by hand too: a draft is its chat page's, whatever reloads it", again, composer(b));

    // no loop: the release it runs, said again, and the one it just left
    // (a deploy's old side, answering again), reload nothing
    b.eval(page, "(window.__release = 3, true)")?;
    b.set_cookie(&platform, RELEASE_COOKIE, &next)?;
    // the launcher's search: an answer the shell reads, naming the old
    // release. It asks for the other chat by its title, so that chat's row
    // drawn is the answer read (a new chat is the arrow's, with no row of
    // its own: launcher.js `renderFound`).
    let other_title = shell(api, session, "GET", "/api/fragments", None, &[])?.body["fragments"]
        .as_array()
        .and_then(|l| l.iter().find(|f| f["name"] == other).and_then(|f| f["title"].as_str().map(str::to_string)))
        .unwrap_or_default();
    press(b, "#sidebar-new-chat")?;
    b.until(page, "document.getElementById('search-dialog').open", wait);
    b.eval(page, &fill("#workspace-search", &other_title))?;
    let read = !other_title.is_empty() && b.until(page, &format!("!!document.querySelector({})", js(&format!("#search-results [data-fragment=\"{other}\"]"))), wait);
    b.press(page, "Escape", false)?;
    b.until(page, "!document.getElementById('search-dialog').open", wait);
    press(b, &row(other))?;
    let moved = b.until(page, &shown(other), wait);
    b.eval(page, &visibility("hidden"))?;
    std::thread::sleep(quiet);
    b.eval(page, &visibility("visible"))?;
    let still = b.eval(page, &format!("({{ mark: window.__release ?? null, waits: document.documentElement.dataset.releaseNext ?? null, release: {} }})", meta(&after)))?;
    s.ok(
        "no loop: the release it runs, said again, and the one its reload left, answering again, reload nothing, at its next move or hidden",
        read && moved && still == json!({ "mark": 3, "waits": null, "release": true }),
        &still,
    );

    // another account in this tab, with the first one's draft kept in the
    // chat (shared with them): it is none of theirs
    let other_email = format!("shell-ui-release-{run}@e2e.test");
    let other_session = api.sign_in(&other_email)?;
    let other_id = super::signin::who(api, &other_session)?["id"].as_str().unwrap_or("").to_string();
    let shared = api.share(chat, &other_id, "editor")?;
    anyhow::ensure!(shared.status == 200, "the first chat shared with another account: {shared}");
    b.set_cookie(&platform, RELEASE_COOKIE, "")?;
    b.set_cookie(&platform, "fragment_session", &other_session)?;
    b.eval(page, "(history.replaceState(null, '', '/'), true)")?;
    // a seat with no agent of their own: their first is made at home, as
    // its own new chat (Paul, 2026-12-21), the chat shared with them in the
    // sidebar, which they open from there
    let reloaded = reload_shell(b, page)?;
    let made = s.eventually(std::time::Duration::from_secs(60), || {
        shell(api, &other_session, "GET", "/api/fragments", None, &[])
            .is_ok_and(|r| r.body["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["kind"] == "chat" && f["role"] == "owner" && f["agents"].as_array().is_some_and(|a| !a.is_empty()))))
    });
    let theirs = reloaded && made && press(b, &row(chat))? && b.until(page, &shown(chat), wait) && ready(s, b);
    std::thread::sleep(quiet);
    let given = composer(b);
    let kept = b.eval_in_frame(page, chat, DRAFT)?;
    s.ok(
        "another account signed in to the tab, its first agent made at home, opens the same chat (shared with them) from its row: its composer is empty, and the first account's draft is gone from the page's storage",
        theirs && given["text"] == "" && kept.is_null(),
        json!({ "composer": given, "kept": kept, "made": made }),
    );
    // signing out, and Use another account, have each chat's page let its
    // draft go before the form is sent (its sending stood in for here)
    let mut forgot = vec![];
    for form in ["form[action='/auth/logout']", "form[action^='/auth/switch']"] {
        let typed = ready(s, b) && b.eval_in_frame(page, chat, &fill("#text", "their own words"))? == true;
        let saved = s.eventually(wait, || b.eval_in_frame(page, chat, DRAFT).ok().is_some_and(|d| d["who"] == other_id.as_str() && d["text"] == "their own words"));
        press(b, "#settings")?;
        b.until(page, &format!("!!document.querySelector({})", js(&format!("#settings-page {form}"))), wait);
        let sent = format!(
            "(() => {{ window.__sent = null; HTMLFormElement.prototype.submit = function () {{ window.__sent = this.getAttribute('action'); }}; document.querySelector({}).requestSubmit(); return true; }})()",
            js(&format!("#settings-page {form}"))
        );
        b.eval(page, &sent)?;
        let went = b.until(page, "!!window.__sent", wait);
        let gone = b.eval_in_frame(page, chat, DRAFT)?;
        forgot.push(json!({ "typed": typed, "saved": saved, "went": went, "draft": gone }));
        // a fresh page for the next form: the one asked keeps no draft more
        press(b, &row(chat))?;
        b.until(page, "location.pathname === '/'", wait);
        reload_shell(b, page)?;
        b.until(page, &shown(chat), wait);
    }
    s.ok(
        "signing out and Use another account have the chat's page let its person's draft go, and only then is the form sent",
        forgot.iter().all(|f| f["typed"] == true && f["saved"] == true && f["went"] == true && f["draft"].is_null()),
        json!(forgot),
    );
    // back to the first account, at home, the chat theirs alone again
    b.set_cookie(&platform, "fragment_session", session)?;
    anyhow::ensure!(reload_shell(b, page)?, "the first account's shell again, at home: {}", b.eval(page, "location.pathname")?);
    let unshared = shell(api, session, "DELETE", &format!("/api/f/{chat}/members/{other_id}"), None, &[])?;
    anyhow::ensure!(unshared.status == 200, "the other account out of the first chat again: {unshared}");
    Ok(())
}

/// Invites `email` to a new fragment of `sharer`'s labeled
/// `must-answer-{base}`, whose invite must be answered on a local fleet
/// (FIN-458: no owner asks one yet; `fragment_core::levers::
/// must_answer_invite`). Its name; the notice's id is `invite:{name}`.
fn invite_must(s: &Suite, api: &Api, sharer: &fragment_nip98::Keys, email: &str, base: &str) -> Result<String> {
    let name = s.named(api, sharer, &format!("must-answer-{base}"))?;
    let r = api.create(sharer, &name)?;
    anyhow::ensure!(r.status == 200, "{name} made: {r}");
    let r = api.signed(sharer, "POST", &format!("/api/f/{name}/invites"), Some(&json!({ "email": email, "role": "viewer" })))?;
    anyhow::ensure!(r.status == 200, "{email} invited to {name}: {r}");
    Ok(name)
}

/// What the page shows of a notice that must be answered: whether it is
/// open, its id and words, whether it covers the whole page (what is at
/// its middle is in it), and the band's rows.
pub(crate) const MUST_ANSWER_SEEN: &str = "(() => { const d = document.getElementById('must-answer'); const r = d.getBoundingClientRect(); const at = document.elementFromPoint(innerWidth / 2, innerHeight / 2); \
    return { open: d.open, id: d.dataset.id ?? null, words: d.innerText, covers: d.open && r.width >= innerWidth - 1 && r.height >= innerHeight - 1 && d.contains(at), \
    band: [...document.querySelectorAll('#computer-notices .computer-notice')].map((n) => n.dataset.id ?? n.dataset.kind) }; })()";

/// Presses `label` among the shown must-answer notice's answers.
fn answer_must(b: &mut Browser, page: &Page, label: &str) -> Result<()> {
    b.eval(page, &format!("([...document.querySelectorAll('#must-answer button')].find((x) => x.textContent === {}).click(), true)", js(label)))?;
    Ok(())
}

/// A notice that must be answered (FIN-458, Paul 2026-11-09), which no
/// owner asks yet: two invites to `must-answer` fragments (`invite_must`).
/// Each shows alone over the whole page, never in the band, the oldest
/// first; Escape leaves it; an answer refused (the registry's `DownFor`
/// lever) stays, in the server's words; answered, the read after it has it
/// no more and the next shows; the last answered, the page is as it was.
/// A guest's welcome: `guest_ui`.
fn must_answer_ui(s: &mut Suite, api: &Api, b: &mut Browser, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let email = super::signin::who(api, session)?["email"].as_str().context("their email")?.to_string();
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = b.open(&format!("{}/", api.base))?;
    b.viewport(&page, 1280, 800, false)?;
    anyhow::ensure!(b.until(&page, "!!document.querySelector('#sidebar .row')", wait), "their shell, drawn");
    let sharer = api.person()?;
    let first = format!("invite:{}", invite_must(s, api, &sharer, &email, "1")?);
    let next = format!("invite:{}", invite_must(s, api, &sharer, &email, "2")?);
    let shown = b.until(&page, &format!("document.getElementById('must-answer').dataset.id === {}", js(&first)), wait);
    let seen = b.eval(&page, MUST_ANSWER_SEEN)?;
    let in_band = |seen: &Value| seen["band"].as_array().is_some_and(|b| b.iter().any(|x| x.as_str().is_some_and(|x| x == first || x == next)));
    s.ok(
        "a notice that must be answered shows alone, over the whole page, the oldest first, its words and its answers, told live; the band has none of it",
        shown && seen["covers"] == json!(true) && seen["words"].as_str().is_some_and(|w| w.contains("invited you to view it.") && w.contains("Accept") && w.contains("Decline")) && !in_band(&seen),
        &seen,
    );
    let _ = b.screenshot(&page, &shots.join("must-answer.png"));
    b.press(&page, "Escape", false)?;
    b.press(&page, "Escape", false)?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let kept = b.eval(&page, MUST_ANSWER_SEEN)?;
    s.ok("Escape, pressed twice, leaves it over the page", kept["covers"] == json!(true) && kept["id"] == json!(first), &kept);
    // the page's own keys take nothing while it shows: Ctrl/Cmd+K (the
    // launcher's), from the cover's focus and from the page's body
    b.eval(
        &page,
        "(() => { for (const at of [document.activeElement, document.body]) for (const meta of [false, true]) \
         at.dispatchEvent(new KeyboardEvent('keydown', { key: 'k', code: 'KeyK', ctrlKey: !meta, metaKey: meta, bubbles: true, cancelable: true })); return true; })()",
    )?;
    std::thread::sleep(std::time::Duration::from_millis(300));
    let keys = b.eval(&page, "({ search: document.getElementById('search-dialog').open, cover: document.getElementById('must-answer').open })")?;
    s.ok("the page's own keys take nothing while it shows: Ctrl/Cmd+K opens no launcher over it", keys == json!({ "search": false, "cover": true }), &keys);
    // a dialog the page opens over it (a frame's ask, an answer's
    // continuation) waits under it: the cover is shown again on top
    b.eval(&page, "(document.getElementById('search-dialog').showModal(), true)")?;
    let raised = b.until(&page, "document.getElementById('search-dialog').open && (() => { const d = document.getElementById('must-answer'); return d.open && d.contains(document.elementFromPoint(innerWidth / 2, innerHeight / 2)); })()", wait);
    s.ok("a dialog the page opens while it shows waits under it: the cover on top, the other open beneath", raised, b.eval(&page, MUST_ANSWER_SEEN)?);
    // its Accept refused once, by the registry (its lever)
    let down = api.unsigned("POST", "/api/test/registry", Some(&json!({ "downFor": { "path": "/invites/answer", "times": 1 } })))?;
    anyhow::ensure!(down.status == 200, "the registry's next answer to an invite refused: {down}");
    answer_must(b, &page, "Accept")?;
    let refused = b.until(&page, "/try again shortly/.test(document.getElementById('must-answer').innerText)", wait);
    let seen = b.eval(&page, MUST_ANSWER_SEEN)?;
    s.ok("an answer it refuses: it stays, saying why in the server's words", refused && seen["id"] == json!(first) && seen["covers"] == json!(true), &seen);
    answer_must(b, &page, "Decline")?;
    let shown = b.until(&page, &format!("document.getElementById('must-answer').dataset.id === {}", js(&next)), wait);
    let seen = b.eval(&page, MUST_ANSWER_SEEN)?;
    s.ok("answered, and read again without it: the next shows, as alone", shown && seen["covers"] == json!(true) && !in_band(&seen), &seen);
    answer_must(b, &page, "Decline")?;
    let gone = b.until(&page, "!document.getElementById('must-answer').open", wait);
    // the dialog that waited under it is the page's now
    let waited = b.eval(&page, "document.getElementById('search-dialog').open")?;
    s.ok("the last answered, the dialog that waited under it is the page's", gone && waited == json!(true), &waited);
    b.eval(&page, "(document.getElementById('search-dialog').close(), true)")?;
    let seen = b.eval(&page, MUST_ANSWER_SEEN)?;
    let usable = b.eval(&page, "document.getElementById('sidebar').contains(document.elementFromPoint(40, 120))")?;
    s.ok("the last answered: no cover, the page as it was, theirs to use", gone && !in_band(&seen) && usable == json!(true), json!({ "seen": seen, "usable": usable }));
    b.close(page)?;
    Ok(())
}

/// A shell that reads an older release (a deploy going out, rolled back, a
/// reload the release watcher put off), one from before notices (FIN-458):
/// its `/api/notices` is no route (404). Nothing is told, and that is no
/// failure: no "Couldn't refresh" line, the page as ever.
fn older_release_ui(s: &mut Suite, api: &Api, b: &mut Browser, session: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = b.open_with_script(
        &format!("{}/", api.base),
        r#"{ const fetch = window.fetch.bind(window);
             window.fetch = (url, options) => String(url).includes('/api/notices')
               ? Promise.resolve(new Response(JSON.stringify({ error: 'not_found', message: 'no route GET /api/notices' }), { status: 404, headers: { 'content-type': 'application/json' } }))
               : fetch(url, options); }"#,
    )?;
    let drawn = b.until(&page, "!!document.querySelector('#sidebar .row')", wait);
    std::thread::sleep(std::time::Duration::from_millis(500));
    let band = b.eval(&page, "({ hidden: document.getElementById('computer-notices').hidden, rows: [...document.querySelectorAll('#computer-notices .computer-notice')].map((r) => r.dataset.kind) })")?;
    s.ok(
        "a release from before notices answers none (404): nothing told, and no \"Couldn't refresh\" line, the page as ever",
        drawn && band["rows"].as_array().is_some_and(|r| !r.iter().any(|k| k == "refresh")),
        &band,
    );
    b.close(page)?;
    Ok(())
}

/// What a guest is told of who is signed in (shell.js `noSeatSaid`), for `email`.
pub(super) fn no_seat_said(email: &str) -> String {
    format!("You're signed in as {email}. This account has no seat. If your team gave you a seat under another email, use another account.")
}

/// What the page shows of who is signed in to someone with no seat: each
/// line of it shown, its bold parts, and each "Use another account" shown
/// (its action, method and words).
pub(super) const NO_SEAT_SEEN: &str = "({ said: [...document.querySelectorAll('.no-seat')].filter((p) => p.getClientRects().length).map((p) => p.textContent), \
    bold: [...document.querySelectorAll('.no-seat strong')].filter((p) => p.getClientRects().length).map((b) => b.textContent), \
    switches: [...document.querySelectorAll('form[action^=\"/auth/switch\"]')].filter((f) => f.getClientRects().length).map((f) => [f.getAttribute('action'), f.getAttribute('method'), f.textContent]) })";

/// Settings' Account's line of who is signed in: its label, the email in
/// bold, its forms (action, method, words), and any no-seat line on the page.
const ACCOUNT_SEEN: &str = "(() => { const w = document.querySelector('#settings-page .settings-who'); \
    return { label: w?.querySelector('.settings-key')?.textContent ?? null, email: w?.querySelector('.settings-value strong')?.textContent ?? null, \
    actions: [...(w?.querySelectorAll('form') ?? [])].map((f) => [f.getAttribute('action'), f.getAttribute('method'), f.textContent]), \
    noSeat: [...document.querySelectorAll('.no-seat')].map((p) => p.textContent) }; })()";

/// `ACCOUNT_SEEN` says `email` is signed in, beside Sign out and Use another account.
fn account_shows(seen: &Value, email: &str) -> bool {
    seen["label"] == "Signed in as"
        && seen["email"] == email
        && seen["actions"] == json!([["/auth/logout", "post", "Sign out"], ["/auth/switch?return=%2Fsettings", "post", "Use another account"]])
}

/// Who is signed in, and another account, inside a phone's screen: the
/// page no wider than it, and no line of who is signed in, nor Use another
/// account (nor its words), past its edges.
const NO_SEAT_FITS: &str = "(() => { const d = document.documentElement; const p = document.getElementById('settings-page'); \
    const parts = [...document.querySelectorAll('.no-seat, .no-seat *, form[action^=\"/auth/switch\"], form[action^=\"/auth/switch\"] *, .settings-who, .settings-who *')].filter((e) => e.getClientRects().length); \
    const unseen = (r) => r.width <= 1 && r.height <= 1; \
    const out = parts.filter((e) => { const r = e.getBoundingClientRect(); return !unseen(r) && (r.left < -1 || r.right > innerWidth + 1 || e.scrollWidth > e.clientWidth + 1); }).map((e) => `${e.tagName} ${e.className} ${e.textContent.slice(0, 40)}`); \
    const page = p && !p.hidden ? [p.scrollWidth, p.clientWidth] : null; \
    return { ok: parts.length > 0 && out.length === 0 && d.scrollWidth <= innerWidth && (!page || page[0] <= page[1]), parts: parts.length, out, wide: d.scrollWidth, width: innerWidth, page }; })()";

/// Who is signed in, to a guest (2026-10-20, in production: a browser's
/// autofill signed someone in by email code as an address their seat was
/// not under, a new guest, and they thought sign-in broken). The welcome,
/// settings' Billing and its Account say which email is signed in, that it
/// has no seat, and offer Use another account (a form to `/auth/switch`),
/// at a desktop's width and on a phone (320 to 430 px: nothing past the
/// screen's edges). Pressed while WorkOS holds the guest's session in the
/// browser, it ends that session and this one, as the signin section's
/// switch does; Sign in then asks who is signing in, and `seat_email`
/// signs in to their seat, whose home and settings say nothing a guest is
/// told. With an invite waiting, their home is a guest's, drawn so too when
/// its first read of their seat fails (the first run's decider reads it
/// again).
fn guest_ui(s: &mut Suite, api: &Api, b: &mut Browser, seat_email: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    // a guest: the e2e's people are seats, so the operator makes one a guest
    let guest = format!("shell-ui-guest-{}@e2e.test", crate::api::now_s());
    let session = api.sign_in(&guest)?;
    let id = super::signin::who(api, &session)?["id"].as_str().context("a signed-in guest")?.to_string();
    let op = api.sign_in("operator@e2e.test")?;
    let _ = api.approve(&op, &s.operator);
    let r = api.signed(&s.operator, "POST", &format!("/api/ledger/{id}/plan"), Some(&json!({ "id": guest, "plan": "guest" })))?;
    anyhow::ensure!(r.status == 200, "making a guest: {r}");
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = b.open(&format!("{}/", api.base))?;
    let said = no_seat_said(&guest);
    let welcome = "location.pathname === '/welcome' && !!document.querySelector('#first-run-card .no-seat')";
    let settings = "location.pathname === '/settings' && /You are a guest/.test(document.getElementById('settings-page').innerText) && !!document.querySelector('#settings-page .settings-who')";
    // A look at a page between documents finds no context to run in (a
    // page just opened, or one navigating), and a look at the old document
    // can pass for the new one (the welcome, loaded again): the page opened
    // is waited for, and each load marks the document it leaves and waits
    // for a new one, ready
    anyhow::ensure!(b.until(&page, welcome, wait), "a guest's / opens on the welcome");
    let go = |b: &mut Browser, path: &str, ready: &str| -> Result<bool> {
        b.eval(&page, &format!("(window.__left = true, location.assign({}), true)", js(path)))?;
        Ok(b.until(&page, &format!("!window.__left && {ready}"), wait))
    };
    // on a phone, from 320 px to 430 px
    let mut bad: Vec<Value> = Vec::new();
    for w in [320u32, 375, 430] {
        b.viewport(&page, w, 812, true)?;
        for (place, path, ready) in [("welcome", "/welcome", welcome), ("settings", "/settings", settings)] {
            let shown = go(b, path, ready)?;
            if place == "settings" {
                b.eval(&page, "(document.querySelector('#settings-page .settings-who')?.scrollIntoView({ block: 'center' }), true)")?;
            }
            let fits = b.eval(&page, NO_SEAT_FITS)?;
            if !shown || fits["ok"] != true {
                bad.push(json!({ "width": w, "place": place, "shown": shown, "seen": fits }));
            }
            if w == 320 {
                let _ = b.screenshot(&page, &shots.join(format!("phone-{w}-guest-{place}.png")));
            }
        }
    }
    s.ok(
        "at 320, 375 and 430 px on a phone, the welcome and settings keep who is signed in and Use another account inside the screen, the page no wider than it",
        bad.is_empty(),
        json!(bad),
    );
    // at a desktop's width: the welcome
    b.viewport(&page, 1280, 800, false)?;
    let welcomed = go(b, "/", welcome)?;
    let seen = b.eval(&page, NO_SEAT_SEEN)?;
    s.ok(
        "a guest's welcome says which email is signed in, in bold, that it has no seat, and offers Use another account: a form posting to /auth/switch, back to the welcome",
        welcomed && seen["said"] == json!([said]) && seen["bold"] == json!([guest]) && seen["switches"] == json!([["/auth/switch?return=%2Fwelcome", "post", "Use another account"]]),
        &seen,
    );
    let _ = b.screenshot(&page, &shots.join("guest-welcome.png"));
    // a notice that must be answered reaches a guest too, over the welcome
    // (FIN-458: someone moving to this platform may come as a guest)
    let asked = format!("invite:{}", invite_must(s, api, &api.person()?, &guest, "g")?);
    let shown = b.until(&page, &format!("document.getElementById('must-answer').dataset.id === {}", js(&asked)), wait);
    let seen = b.eval(&page, MUST_ANSWER_SEEN)?;
    let _ = b.screenshot(&page, &shots.join("guest-must-answer.png"));
    answer_must(b, &page, "Decline")?;
    let gone = b.until(&page, &format!("!document.getElementById('must-answer').open && {welcome}"), wait);
    s.ok("a guest is asked too: the notice that must be answered over their welcome, which is there once it is answered", shown && seen["covers"] == json!(true) && gone, &seen);
    // an invite waiting, their home is a guest's; its page's first read of
    // their seat fails and the first run's decider reads it again: the home
    // is drawn from that answer (FIN-1287, Codex round 2: it threw, and the
    // page said "This page did not load")
    let asked = format!("invite:{}", invite_must(s, api, &api.person()?, &guest, "h")?);
    let home = b.open_with_script(&format!("{}/", api.base), SEAT_FAILS_ONCE)?;
    b.viewport(&home, 1280, 800, false)?;
    let drawn = b.until(
        &home,
        &format!("window.__seatFailed === true && document.getElementById('must-answer').dataset.id === {} && /You're a guest/.test(document.getElementById('notice').innerText)", js(&asked)),
        wait,
    );
    let seen = b.eval(&home, "({ path: location.pathname, seatFailed: window.__seatFailed === true, notice: document.getElementById('notice').innerText.slice(0, 200) })")?;
    let _ = b.screenshot(&home, &shots.join("guest-home-seat-read-again.png"));
    answer_must(b, &home, "Decline")?;
    s.ok("a guest whose home's first read of their seat fails, an invite waiting: their home is a guest's, drawn from the seat read again", drawn, &seen);
    b.close(home)?;
    // settings: Billing's guest state, then Account
    let still = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
    let settled = go(b, "/settings", &format!("{settings} && {still}"))?;
    let seen = b.eval(&page, NO_SEAT_SEEN)?;
    let account = b.eval(&page, ACCOUNT_SEEN)?;
    let get = b.eval(&page, "[...document.querySelectorAll('#settings-page a')].filter((a) => a.textContent === 'Get a seat').map((a) => a.getAttribute('href'))")?;
    let back = json!(["/auth/switch?return=%2Fsettings", "post", "Use another account"]);
    s.ok(
        "a guest's settings: Billing says which email is signed in, that it has no seat, beside Get a seat and Use another account; Account says who is signed in, in bold, beside Sign out and Use another account",
        settled && seen["said"] == json!([said]) && seen["switches"] == json!([back, back]) && get == json!(["/welcome"]) && account_shows(&account, &guest),
        json!({ "seen": seen, "account": account, "get": get }),
    );
    let _ = b.screenshot(&page, &shots.join("guest-settings.png"));
    // settings' Use another account, with WorkOS holding the guest's
    // session in the browser (as their autofilled sign-in left it)
    let pressed = super::signin::switched_out(
        s,
        b,
        &page,
        "#settings-page .settings-who form[action^='/auth/switch'] button",
        &guest,
        "settings' Use another account, pressed while WorkOS holds the guest's session, reaches WorkOS under the shell's CSP and ends it: the browser comes back signed out",
    )?;
    s.ok("and the guest's session here ended with it", super::signin::who(api, &session)?.is_null(), "");
    if !pressed {
        b.close(page)?;
        return Ok(());
    }
    // Sign in asks who is signing in now: the seat's email, to its seat.
    // Each press is a script's click on the element, and the fake's form
    // is submitted: a mouse's press, at a point measured on a page just
    // loaded, never reached Settings on CI's runners (2026-10-20: it never
    // opened, and made none of its calls). What is checked is what the
    // shell then shows.
    b.eval(&page, "(document.querySelector('#first-run-card a.splash-secondary').click(), true)")?;
    let asked = b.until(&page, "!!document.querySelector('input[name=login_hint]')", wait);
    b.eval(&page, &format!("(document.querySelector('input[name=login_hint]').value = {}, document.querySelector('input[name=login_hint]').form.submit(), true)", js(seat_email)))?;
    let home = b.until(&page, "location.pathname === '/' && !document.getElementById('layout').hidden && !!document.querySelector('#frames iframe')", wait);
    let told = b.eval(&page, "({ noSeat: document.querySelectorAll('.no-seat').length, notice: document.getElementById('notice').hidden ? null : document.getElementById('notice').innerText })")?;
    b.eval(&page, "(document.getElementById('settings').click(), true)")?;
    // settled once their email is rendered in Account (it waits on the
    // page's calls), not at a moment after the press
    let settled = b.until(
        &page,
        &format!("location.pathname === '/settings' && document.querySelector('#settings-page .settings-who .settings-value strong')?.textContent === {}", js(seat_email)),
        wait,
    );
    let account = b.eval(&page, ACCOUNT_SEEN)?;
    let text = b.eval(&page, "document.getElementById('settings-page').innerText")?;
    s.ok(
        "then Sign in asks who is signing in, and the seat's email lands home on their seat, told nothing a guest is; settings say that email is signed in",
        asked && home && settled && told == json!({ "noSeat": 0, "notice": null }) && account_shows(&account, seat_email) && account["noSeat"] == json!([]) && !text.as_str().unwrap_or("").contains("You are a guest"),
        json!({ "home": told, "account": account }),
    );
    let _ = b.screenshot(&page, &shots.join("guest-switched-to-seat.png"));
    b.close(page)?;
    Ok(())
}

/// An agent's name and picture in the shell (docs/api.md, "An agent's name
/// and picture"): Settings' Agents renames the person's agent and gives it
/// a picture from the row's own controls, and both reach the sidebar, its
/// settings row, the chat's page (its header, and its replies' byline and
/// face) and the share sheet, with no reload, while its first chat keeps
/// its own title. Renamed elsewhere (as `fragment agent` does), the shell
/// and its page follow, and nothing on its page says an old name (its job
/// names none). Rename asks for the chat's name in the chat's ⋯, the
/// agent's in its menu. Remove takes the picture away everywhere. On a
/// phone the name's field is 16px (no zoom on focus) and the row's
/// controls stay on screen.
fn faces_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    b.viewport(page, 1280, 900, false)?;
    let r = shell(api, me.session, "GET", "/api/computers", None, &[])?;
    let first = r.body["computers"][0]["agents"].as_array().into_iter().flatten().find(|a| a["fragment"].as_str().map(label_of) == Some(me.first)).cloned().unwrap_or_default();
    let (agent, id) = (first["fragment"].as_str().unwrap_or("").to_string(), first["identity"].as_str().unwrap_or("").to_string());
    anyhow::ensure!(!agent.is_empty() && !id.is_empty(), "the first agent: {r}");
    let face = js(&format!("[data-agent-face={}]", js(&agent)));
    let own_row = js(&format!("#chats [data-key={}] .label", js(&format!("chat:{chat}"))));
    // its hero in the sidebar (its section's head)
    let hero = format!("#chats [data-key={}]", js(&format!("agent:{agent}")));
    let hero_title = js(&format!("{hero} .title"));
    // its job as the shell's first job wrote it until 2026-10-16, naming it
    // (Skyler's XP, once Bliss): each rename by its owner (Settings' here,
    // the CLI's below) says its new name there too (Paul, 2026-10-27)
    let old = me.first_title;
    let job = |text: &str| -> Result<bool> {
        let wrote = shell(api, me.session, "POST", &format!("/api/f/{agent}/files"), Some(&json!({ "message": "its job, as it was", "files": [{ "path": "SOUL.md", "text": text }] })), &[])?;
        Ok(wrote.status == 200 && shell(api, me.session, "POST", &format!("/api/f/{agent}/deploy"), Some(&json!({})), &[])?.status == 200)
    };
    let job_now = || shell(api, me.session, "GET", &format!("/api/f/{agent}/file?path=SOUL.md"), None, &[]).map(|r| r.text).unwrap_or_default();
    let job_of = |name: &str| format!("You are {name}, someone@e2e.test's default agent: the first one they talk to.\n{name} keeps a reading list.\n");
    anyhow::ensure!(job(&job_of(old))?, "its job, naming it");
    let cli = cli_home(s, api, me.session, "faces-ui-cli")?;
    // Rename, in Settings' Agents
    b.click(page, "#settings")?;
    let rename = js(&format!("[data-rename-agent={}]", js(&agent)));
    b.until(page, &format!("!!document.querySelector({rename})"), wait);
    b.eval(page, &format!("(document.querySelector({rename}).click(), true)"))?;
    let asked = b.until(page, "document.getElementById('rename-agent').open && document.getElementById('rename-title').textContent === 'Name your agent'", wait);
    b.eval(page, &fill("#agent-name", "Frank"))?;
    b.eval(page, "(document.getElementById('rename-form').requestSubmit(), true)")?;
    let screen = js(&format!("[data-screen-for={}]", js(&agent)));
    let renamed = b.until(
        page,
        &format!(
            "document.querySelector({hero_title})?.textContent === 'Frank' && document.querySelector({face})?.textContent === 'Frank' && document.querySelector({own_row})?.textContent === {first_chat} && document.querySelector({screen})?.textContent === \"Open Frank's screen\"",
            first_chat = js(FIRST_CHAT)
        ),
        wait,
    );
    let rewritten = job_now();
    s.ok(
        "Settings' Agents renames the person's agent: its name shows in the sidebar, its settings row and its screen's button, with no reload, and its first chat's row keeps the chat's own title; its job says the new name where it said the old",
        asked && renamed && rewritten == job_of("Frank"),
        b.eval(page, &format!("({{ hero: document.querySelector({hero_title})?.textContent, row: document.querySelector({face})?.textContent, chat: document.querySelector({own_row})?.textContent, screen: document.querySelector({screen})?.textContent }})"))?,
    );
    // a picture, from a file
    let orange = super::faces::orange();
    let file = shots.join("agent-picture.png");
    std::fs::write(&file, &orange)?;
    b.choose_files(page, &format!("[data-picture-for={}]", js(&agent)), &[&file])?;
    let path = super::faces::picture_path(&id, &orange);
    let loaded = |sel: &str| format!("(() => {{ const i = document.querySelector({}); return !!i && i.getAttribute('src') === {} && i.complete && i.naturalWidth === 16; }})()", js(sel), js(&path));
    let pictured = b.until(page, &format!("{} && {}", loaded(&format!("{hero} img")), loaded(&format!("[data-agent-face={}] img", js(&agent)))), wait);
    let offers = b.eval(page, &format!("({{ label: document.querySelector('[data-picture-label={a}]')?.textContent, remove: !document.querySelector('[data-picture-remove={a}]')?.hidden }})", a = js(&agent)))?;
    s.ok(
        "and gives it a picture from a file: the sidebar and its row show it in its image's place, loaded, and the row offers Change and Remove",
        pictured && offers["label"] == "Change picture" && offers["remove"] == true,
        json!({ "offers": offers, "row": own_row_of(api, me.session, &agent) }),
    );
    b.eval(page, &format!("(document.querySelector({face})?.scrollIntoView({{ block: 'center' }}), true)"))?;
    let _ = b.screenshot(page, &shots.join("settings-agent-face.png"));
    // the chat: its header in the shell (the chat's own title), and its page
    open_row(b, page, chat, wait)?;
    let headed = b.until(page, &format!("document.getElementById('chat-title').textContent === {}", js(FIRST_CHAT)), wait);
    let in_page = format!(
        "(() => {{ const p = {}; const m = document.querySelector('#head-marks img'); const by = [...document.querySelectorAll('.msg.agent .who')].pop(); \
         return document.getElementById('head-label')?.textContent === 'Frank' && !!m && m.src.endsWith(p) && m.naturalWidth === 16 && !!by && by.textContent.includes('Frank') && !!by.querySelector('img') && by.querySelector('img').src.endsWith(p); }})()",
        js(&path)
    );
    let framed = s.eventually(wait, || b.eval_in_frame(page, chat, &in_page).ok() == Some(Value::Bool(true)));
    s.ok(
        "its first chat's header in the shell is still the chat's own title, and the chat's page names the agent anew and shows its picture in its header and its replies' byline",
        headed && framed,
        b.eval_in_frame(page, chat, "({ head: document.getElementById('head-label')?.textContent, marks: document.getElementById('head-marks')?.innerHTML, by: [...document.querySelectorAll('.msg.agent .who')].pop()?.innerHTML })")?,
    );
    let _ = b.screenshot(page, &shots.join("chat-agent-face.png"));
    let sheet = super::signin::with_session(api, "GET", &format!("/share/{chat}"), me.session)?;
    s.ok("its chat's share sheet names it so, with its picture", sheet.status == 200 && sheet.text.contains("Frank") && sheet.text.contains(&format!("src=\"{path}\"")), &sheet);
    // its screen (its menu's Its screen), by its name and never its label
    // (Paul, 2026-10-20: "Watching pulsar-360's screen" of his Waffle): the
    // window's title, and the screen's page, which the shell tells (the
    // stub's page titles itself by it, as our Hermes image's says it)
    let screen_at = format!("/p/6080/?agent={agent}");
    let screen_pane = js(&format!("#stack .pane[data-key={}] .pane-title", js(&format!("screen:{agent}"))));
    let screen_named = |s: &Suite, b: &mut Browser, name: &str| {
        let pane = format!("document.querySelector({screen_pane})?.textContent === {}", js(name));
        b.until(page, &pane, wait) && s.eventually(wait, || b.eval_in_frame(page, &screen_at, "document.title").ok() == Some(json!(format!("{name}'s screen"))))
    };
    let screen_said = |b: &mut Browser| json!({ "window": b.eval(page, &format!("document.querySelector({screen_pane})?.textContent ?? null")).ok(), "page": b.eval_in_frame(page, &screen_at, "document.title").ok() });
    b.click(page, "#chat-options")?;
    let opened = menu_item(b, page, "Its screen")?;
    let named = opened && screen_named(s, b, "Frank");
    s.ok("its screen's window and page name it by its name, never its label", named, json!({ "label": me.first, "shown": screen_said(b) }));
    // renamed elsewhere, with `fragment agent --name` (its face, at once):
    // the sidebar and the chat's page follow; the chat's own title is the
    // chat's, and stays
    let wrote = rename_by_cli(s, api, &cli, &agent, "Frankie") && job_now() == job_of("Frankie");
    let followed = b.until(page, &format!("document.querySelector({hero_title})?.textContent === 'Frankie'"), wait);
    let in_frame = s.eventually(wait, || b.eval_in_frame(page, chat, "document.getElementById('head-label')?.textContent === 'Frankie'").ok() == Some(Value::Bool(true)));
    let kept = b.eval(page, &format!("({{ row: document.querySelector({own_row})?.textContent ?? null, header: document.getElementById('chat-title').textContent }})"))?;
    let listed = own_row_of(api, me.session, chat);
    s.ok(
        "renamed elsewhere (its face, as the CLI sets it), the sidebar and the chat's page follow with no reload, and its first chat keeps its own title: its row, its header and its fragment's",
        wrote && followed && in_frame && kept["row"] == FIRST_CHAT && kept["header"] == FIRST_CHAT && listed["title"] == FIRST_CHAT,
        json!({ "shown": kept, "chat": listed }),
    );
    let renamed = screen_named(s, b, "Frankie");
    let _ = b.screenshot(page, &shots.join("screen-renamed.png"));
    s.ok("its screen, open, follows the rename: its window and its page name it anew, with no reload", renamed, screen_said(b));
    // closed (its address names the agent too, as its page's frame does)
    b.eval(page, &format!("(document.querySelector({screen_pane})?.closest('.pane')?.querySelector('button[aria-label=Close]')?.click(), true)"))?;
    b.until(page, &format!("!document.querySelector({screen_pane})"), wait);
    // its page (its chat's ⋯, Its profile): its new name, and no old one
    // anywhere on it (its job says the new one); the model it runs, the
    // default route's (its agent.json names none), by its id as their
    // computer's view lists it
    b.click(page, "#chat-options")?;
    let profile = menu_item(b, page, "Its profile")?;
    let mut seen = Value::Null;
    // its own origin's frame (a screen's names it in its address too)
    let its_page = api.site_origin(&agent);
    let models = &r.body["computers"][0]["models"];
    let cheap = models["choices"].as_array().into_iter().flatten().find(|c| c["name"] == models["default"]).and_then(|c| c["id"].as_str()).unwrap_or("").to_string();
    let named = profile
        && s.eventually(wait, || {
            seen = b.eval_in_frame(page, &its_page, "({ name: document.getElementById('name')?.textContent ?? null, title: document.title, model: document.getElementById('tier')?.textContent ?? null, soul: document.getElementById('soul')?.textContent ?? '', text: document.body.innerText })").unwrap_or(Value::Null);
            seen["name"] == "Frankie" && seen["soul"].as_str().is_some_and(|t| t.contains("default agent")) && seen["model"] == cheap.as_str()
        });
    let text = seen["text"].as_str().unwrap_or("");
    let soul = seen["soul"].as_str().unwrap_or("");
    let said_frank = soul.split(|c: char| !c.is_alphanumeric()).any(|w| w == "Frank");
    let _ = b.screenshot(page, &shots.join("agent-page-renamed.png"));
    s.ok(
        "its page shows its new name, and none of the names it had (its job, which named it, says the new one), and the model it runs by its id (the default route's, as their computer's view lists it), never a route's name",
        named && seen["title"] == "Frankie" && !text.contains(me.first_title) && soul.trim() == job_of("Frankie").trim() && !said_frank && !cheap.is_empty() && cheap != "cheap" && !text.contains("cheap model"),
        json!({ "was": me.first_title, "seen": seen, "cheap": cheap }),
    );
    // Every surface follows a rename (Paul, 2026-10-26: "be systematic about
    // referring to the user's chosen name"): with Settings drawn (Agents,
    // Computer, Skills, …) and its page, its files and its screen
    // open, renamed elsewhere; then nothing the shell draws, nor any page it
    // frames, says a name it had, in its text, its labels or its titles. A
    // surface that copies a name once fails here, wherever it is.
    b.eval(page, &format!("(document.querySelector({})?.click(), true)", js(&format!("#stack .pane[data-key={}] button[aria-label=More]", js(&format!("app:{agent}"))))))?;
    let files_open = menu_item(b, page, "Files")? && b.until(page, &format!("!!document.querySelector({})", js(&format!("#stack .pane[data-key={}]", js(&format!("tree:{agent}"))))), wait);
    b.click(page, "#chat-options")?;
    let screen_open = menu_item(b, page, "Its screen")? && screen_named(s, b, "Frankie");
    b.click(page, "#settings")?;
    let drawn = b.until(page, &format!("location.pathname === '/settings' && document.querySelector({face})?.textContent === 'Frankie'"), wait);
    let wrote = rename_by_cli(s, api, &cli, &agent, "Rosalind");
    // its page, open, says its new name, and its job (read again) says it too ("Its job")
    let job_shown = |b: &mut Browser| b.eval_in_frame(page, &its_page, "document.getElementById('soul')?.textContent ?? ''").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default();
    let followed = b.until(page, &format!("document.querySelector({face})?.textContent === 'Rosalind'"), wait)
        && screen_named(s, b, "Rosalind")
        && s.eventually(wait, || b.eval_in_frame(page, &its_page, "document.getElementById('name')?.textContent").ok() == Some(json!("Rosalind")))
        && s.eventually(wait, || job_shown(b).trim() == job_of("Rosalind").trim());
    let swept = |b: &mut Browser, frame: Option<&str>| -> Value {
        let expr = format!("({OLD_NAME_SWEEP})({})", js("Frank"));
        match frame {
            None => b.eval(page, &expr),
            Some(f) => b.eval_in_frame(page, f, &expr),
        }
        .unwrap_or_else(|e| json!([format!("unswept: {e}")]))
    };
    let mut hits = json!({ "shell": swept(b, None), "page": swept(b, Some(&its_page)), "screen": swept(b, Some(&screen_at)) });
    let _ = b.screenshot(page, &shots.join("settings-renamed.png"));
    // its chat, hidden under Settings (its page draws as it is shown), seen again
    b.eval(page, &format!("(document.querySelector({screen_pane})?.closest('.pane')?.querySelector('button[aria-label=Close]')?.click(), true)"))?;
    open_row(b, page, chat, wait)?;
    let in_chat = s.eventually(wait, || b.eval_in_frame(page, chat, "document.getElementById('head-label')?.textContent").ok() == Some(json!("Rosalind")));
    hits["chat"] = swept(b, Some(chat));
    let clean = hits.as_object().is_some_and(|o| o.values().all(|v| v.as_array().is_some_and(Vec::is_empty)));
    s.ok(
        "renamed elsewhere with Settings drawn and its page, its files and its screen open: Settings, its windows and every page the shell frames follow, and nothing anywhere says a name it had (text, labels, titles)",
        files_open && screen_open && drawn && wrote && followed && in_chat && clean,
        json!({ "files": files_open, "screen": screen_open, "drawn": drawn, "followed": followed, "chat": in_chat, "hits": hits }),
    );
    // its job edited on main alone (as its computer's sync leaves the
    // agent's own edits: no deploy) shows on its page, open, with no
    // reload; and an agent renamed before, whose job names it as the first
    // job did (Skyler's XP, once Bliss), is told its name there by its
    // owner's rename again, to the name it has, the open page following
    let edited = shell(api, me.session, "POST", &format!("/api/f/{agent}/files"), Some(&json!({ "message": "its job, as it was", "files": [{ "path": "SOUL.md", "text": job_of("Bliss") }] })), &[])?.status == 200;
    let shows = |b: &mut Browser, job: &str| s.eventually(wait, || job_shown(b).trim() == job.trim());
    let edit_shown = edited && shows(b, &job_of("Bliss"));
    b.click(page, "#settings")?;
    b.until(page, &format!("!!document.querySelector({rename})"), wait);
    b.eval(page, &format!("(document.querySelector({rename}).click(), true)"))?;
    b.until(page, "document.getElementById('rename-agent').open", wait);
    b.eval(page, &fill("#agent-name", "Rosalind"))?;
    b.eval(page, "(document.getElementById('rename-form').requestSubmit(), true)")?;
    let closed = b.until(page, "!document.getElementById('rename-agent').open", wait);
    let repaired = closed && shows(b, &job_of("Rosalind")) && job_now() == job_of("Rosalind");
    s.ok(
        "its job edited on main alone shows on its open page with no deploy; renamed again to the name it has, an agent whose job named it by its first name is told its name there, and its open page follows",
        edit_shown && repaired,
        json!({ "edited": edited, "shown": job_shown(b), "stored": job_now() }),
    );
    open_row(b, page, chat, wait)?;
    // Rename asks for what it renames: the chat's name in the chat's ⋯, the
    // agent's in Settings' Agents, each alone
    let asked_for = |b: &mut Browser, open: &str| -> Result<Value> {
        b.click(page, open)?;
        menu_item(b, page, "Rename…")?;
        b.until(page, "document.getElementById('rename-agent').open", wait);
        let said = b.eval(page, "({ title: document.getElementById('rename-title').textContent, value: document.getElementById('agent-name').value })")?;
        b.eval(page, "(document.getElementById('rename-cancel').click(), true)")?;
        b.until(page, "!document.getElementById('rename-agent').open", wait);
        Ok(said)
    };
    let chats_own = asked_for(b, "#chat-options")?;
    b.click(page, "#settings")?;
    b.until(page, &format!("!!document.querySelector({rename})"), wait);
    b.eval(page, &format!("(document.querySelector({rename}).click(), true)"))?;
    b.until(page, "document.getElementById('rename-agent').open", wait);
    let agents_own = b.eval(page, "({ title: document.getElementById('rename-title').textContent, value: document.getElementById('agent-name').value })")?;
    b.eval(page, "(document.getElementById('rename-cancel').click(), true)")?;
    b.until(page, "!document.getElementById('rename-agent').open", wait);
    s.ok(
        "Rename… in the first chat's ⋯ names the chat (\"Name this chat\", its own title), and Settings' Rename the agent (\"Name your agent\", its name)",
        chats_own == json!({ "title": "Name this chat", "value": FIRST_CHAT }) && agents_own == json!({ "title": "Name your agent", "value": "Rosalind" }),
        json!({ "chat": chats_own, "agent": agents_own }),
    );
    // its page in a tab of its own (Open in a new tab: no shell tells it its
    // name), as every reader shows it (Alex's review of #630): a padded
    // title trimmed, none its label (made with none), and one that is its
    // fragment's name in full shown as it is; on a computer, and fresh, on
    // none yet. A title of only spaces is refused, the name it had kept
    let fresh = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": "standalone", "template": "agent" })), &[])?;
    let fresh = fresh.body["name"].as_str().unwrap_or("").to_string();
    let mut said = vec![];
    for one in [agent.clone(), fresh.clone()] {
        let label = label_of(&one).to_string();
        let standalone = format!("{}/auth/fragment?name={one}&return=/", api.base);
        let made = if one == fresh { vec![(None, label.as_str())] } else { vec![] };
        for (title, shown) in made.into_iter().chain([(Some("  Rosalind  "), "Rosalind"), (Some(one.as_str()), one.as_str())]) {
            let wrote = title.map_or(Ok(true), |t| retitle(api, me.session, &one, t))?;
            let row = s.eventually(wait, || own_row_of(api, me.session, &one)["title"] == json!(title.map(str::trim)));
            let tab = b.open(&standalone)?;
            let named = b.until(&tab, &format!("document.getElementById('name')?.textContent === {shown:?} && document.title === {shown:?}"), wait);
            said.push(json!({ "agent": one, "title": title, "wrote": wrote, "row": row, "named": named, "page": b.eval(&tab, "({ name: document.getElementById('name')?.textContent ?? null, title: document.title })").ok() }));
            b.close(tab)?;
        }
    }
    let blank = !retitle(api, me.session, &agent, "   ")? && own_row_of(api, me.session, &agent)["title"] == agent.as_str();
    retitle(api, me.session, &agent, "Rosalind")?;
    // the fresh one goes, so the person's agents are as the rest expects
    let gone = shell(api, me.session, "DELETE", &format!("/api/f/{fresh}"), None, &[])?;
    anyhow::ensure!(gone.status == 200, "the fresh agent's fragment deleted: {gone}");
    s.ok(
        "its page alone, opened in a tab of its own, names it as every reader does: a padded title trimmed, none its label, its fragment's name in full as it is; on its computer, and fresh on none; a title of only spaces is refused, the name it had kept",
        !fresh.is_empty() && blank && said.len() == 5 && said.iter().all(|c| c["wrote"] == true && c["row"] == true && c["named"] == true),
        json!({ "said": said, "blank refused": blank }),
    );
    // a phone's photo, past what a request carries (3 MiB): drawn again in
    // the browser to a picture, then kept, shown in its image's place
    b.click(page, "#settings")?;
    let photo = shots.join("agent-photo.jpg");
    std::fs::write(&photo, super::faces::heavy_jpeg(3 * 1024 * 1024))?;
    b.until(page, &format!("!!document.querySelector({})", js(&format!("[data-picture-for={}]", js(&agent)))), wait);
    b.choose_files(page, &format!("[data-picture-for={}]", js(&agent)), &[&photo])?;
    let redrawn = format!("(() => {{ const i = document.querySelector({}); return !!i && i.getAttribute('src') !== {} && i.complete && i.naturalWidth === 40; }})()", js(&format!("{hero} img")), js(&path));
    let photographed = b.until(page, &redrawn, wait);
    s.ok(
        "and a photo past what a request carries (3 MiB) is drawn again in the browser and kept: the sidebar shows it, a new address",
        std::fs::metadata(&photo).map(|m| m.len()).unwrap_or(0) > 3 * 1024 * 1024 && photographed,
        json!({ "row": own_row_of(api, me.session, &agent), "said": b.eval(page, "document.querySelector('.agent-picture-field')?.closest('.agent-card, details, section')?.textContent?.slice(0, 200) ?? null").ok() }),
    );
    // Remove: gone everywhere
    let remove = js(&format!("[data-picture-remove={}]", js(&agent)));
    b.until(page, &format!("!!document.querySelector({remove}) && !document.querySelector({remove}).hidden"), wait);
    b.eval(page, &format!("(document.querySelector({remove}).click(), true)"))?;
    let gone = b.until(page, &format!("!document.querySelector({h}) && !document.querySelector('[data-agent-face={a}] img') && document.querySelector('[data-picture-label={a}]')?.textContent === 'Add a picture'", h = js(&format!("{hero} img")), a = js(&agent)), wait);
    let none = super::faces::fetched(api, &format!("/api/identities/{id}/picture"))?;
    s.ok("Remove takes its picture away: no picture in the sidebar or its row, which offers Add again, and none at its address", gone && none.status == 404, none.status);
    // its colour, by its identity (the agent template's agent-color.js, which
    // the shell and the chat link to), is one colour on its page, in the
    // sidebar and on its chat's page; agent.json names none
    let tint = "(e) => e?.style.getPropertyValue('--agent-color') ?? null";
    let want = colour_of(b, page, &id)?;
    let sidebar = b.eval(page, &format!("({tint})(document.querySelector({}))", js(&format!("{hero} .agent-avatar"))))?;
    open_row(b, page, chat, wait)?;
    let in_chat = s.eventually(wait, || b.eval_in_frame(page, chat, &format!("({tint})(document.querySelector('#head-marks .agent-avatar'))")).ok() == Some(want.clone()));
    b.click(page, "#chat-options")?;
    let profile = menu_item(b, page, "Its profile")?;
    let on_page = profile && s.eventually(wait, || b.eval_in_frame(page, &agent, &format!("({tint})(document.getElementById('avatar'))")).ok() == Some(want.clone()));
    let settings = shell(api, me.session, "GET", &format!("/api/f/{agent}/file?path=agent.json"), None, &[])?;
    s.ok(
        "its colour is its identity's, one on its own page, in the sidebar and on its chat's page; agent.json names none",
        want.as_str().is_some_and(|c| c.starts_with('#')) && sidebar == want && in_chat && on_page && settings.status == 200 && settings.body.get("color").is_none(),
        json!({ "identity's": want, "sidebar": sidebar, "agentPage": b.eval_in_frame(page, &agent, &format!("({tint})(document.getElementById('avatar'))")).ok(), "agentJson": settings.body }),
    );
    // back to Settings' Agents, which its profile's window left
    b.click(page, "#settings")?;
    b.until(page, &format!("location.pathname === '/settings' && !!document.querySelector({rename})"), wait);
    // on a phone: its name's field is 16px, and its row's controls stay on screen
    b.viewport(page, 390, 844, true)?;
    b.reload(page)?;
    b.until(page, &format!("!!document.querySelector({rename})"), wait);
    let fits = b.eval(page, &format!("(() => {{ const r = document.querySelector({rename}); r.scrollIntoView({{ block: 'center' }}); return [...r.parentElement.querySelectorAll('button, label')].every((e) => e.getBoundingClientRect().right <= innerWidth + 1); }})()"))?;
    b.eval(page, &format!("(document.querySelector({rename}).click(), true)"))?;
    b.until(page, "document.getElementById('rename-agent').open", wait);
    let size = b.eval(page, "parseFloat(getComputedStyle(document.getElementById('agent-name')).fontSize)")?;
    let _ = b.screenshot(page, &shots.join("phone-rename-agent.png"));
    b.eval(page, "(document.getElementById('rename-cancel').click(), true)")?;
    s.ok("on a phone the agent's controls stay on screen, and its name's field is 16px (no zoom as it takes focus)", fits == true && size.as_f64().is_some_and(|px| px >= 16.0), json!({ "fits": fits, "px": size }));
    b.viewport(page, 1280, 900, false)?;
    Ok(())
}

/// `name`'s row in the person's list, as the shell reads it.
fn own_row_of(api: &Api, session: &str, name: &str) -> Value {
    let r = shell(api, session, "GET", "/api/fragments", None, &[]).ok();
    r.and_then(|r| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == name).cloned())).unwrap_or(Value::Null)
}

/// Whether a page stays in its viewport: nothing wider than it, and the
/// page itself does not scroll (asked to, it stays put), with its own
/// overscroll held (no bounce).
const PAGE_FITS: &str = "(() => { const d = document.documentElement; const wide = d.scrollWidth; scrollTo(0, 400); document.body.scrollTop = 400; \
    const moved = scrollY + d.scrollTop + document.body.scrollTop; scrollTo(0, 0); document.body.scrollTop = 0; \
    return { ok: wide <= innerWidth && moved === 0 && getComputedStyle(d).overscrollBehaviorY === 'none', wide, width: innerWidth, moved }; })()";

/// Settings' boxes that must not move as they load (left, top, width,
/// rounded): its layout's, its content's and its heading's, with the
/// layout's padding, and whether it is still loading.
const SETTINGS_BOX: &str = "(() => { const p = document.getElementById('settings-page'); const r = (e) => { const b = e?.getBoundingClientRect(); return b ? [b.left, b.top, b.width].map(Math.round) : null; }; \
    const l = p.querySelector('.settings-layout'); const c = p.querySelector('.settings-content'); \
    return { layout: r(l), padding: l ? getComputedStyle(l).padding : null, content: r(c), heading: r(c?.querySelector('h1')), loading: !!p.querySelector('.settings-loading'), sections: p.querySelectorAll('.settings-section').length }; })()";

/// The shell's next read of the ledger held until `window.__ledgerHeld()`:
/// settings, which read it first, stay loading.
const HOLD_LEDGER: &str = "(() => { const real = window.fetch; window.__ledgerHeld = null; window.fetch = async (url, o) => { \
    if (String(url) === '/api/ledger') { window.fetch = real; await new Promise((r) => { window.__ledgerHeld = r; }); } return real(url, o); }; return true; })()";

/// Settings' section navigation, by mouse and by scrolling, on wide and
/// narrow desktops and a phone: every section can be picked, the last one
/// included, and a horizontal nav both scrolls and reveals the section the
/// page scrolls to.
fn settings_navigation_ui(s: &mut Suite, b: &mut Browser, page: &Page) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    for (layout, width, height, mobile) in [("wide desktop", 1280, 800, false), ("narrow desktop", 1100, 800, false), ("phone", 390, 844, true)] {
        b.viewport(page, width, height, mobile)?;
        let listed = b.eval(page, "[...document.querySelectorAll('#settings-page .settings-nav-link:not([hidden])')].map((b) => b.dataset.section)")?;
        let ids: Vec<String> = listed.as_array().into_iter().flatten().filter_map(Value::as_str).map(str::to_string).collect();
        let mut picked = Vec::new();
        for id in ids {
            let link = format!(".settings-nav-link[data-section={}]", js(&id));
            if mobile {
                b.eval(page, &format!("(document.querySelector({link:?})?.click(), true)"))?;
            } else {
                // its link into view, and the page's answer to that settled,
                // before the pointer goes where the link is then: scrolling a
                // link of a sticky nav into view nudges the page, and the
                // section that nudge shows is revealed in a row of links,
                // which can move this one out from under the pointer
                let mut at = Value::Null;
                for _ in 0..4 {
                    at = b.eval(
                        page,
                        &format!("new Promise((r) => {{ const l = document.querySelector({link:?}); l?.scrollIntoView({{ block: 'nearest' }}); requestAnimationFrame(() => requestAnimationFrame(() => {{ const b = l?.getBoundingClientRect(); const n = l?.parentElement.getBoundingClientRect(); r(b && b.left >= n.left - 1 && b.right <= n.right + 1 ? [b.x + b.width / 2, b.y + b.height / 2] : null); }})); }})"),
                    )?;
                    if !at.is_null() {
                        break;
                    }
                }
                b.click_at(page, (at[0].as_f64().unwrap_or(0.0), at[1].as_f64().unwrap_or(0.0)))?;
            }
            let selected = b.until(
                page,
                &format!("(() => {{ const b = document.querySelector({link:?}); const s = document.getElementById({id:?}); if (!s) return false; const p = document.getElementById('settings-page'); const r = s.getBoundingClientRect(); const pr = p.getBoundingClientRect(); const top = pr.top + p.clientTop + parseFloat(getComputedStyle(p).scrollPaddingTop) + parseFloat(getComputedStyle(s).scrollMarginTop); return b?.getAttribute('aria-current') === 'location' && Math.abs(r.top - top) < 2 && r.top < innerHeight && r.bottom > 0; }})()"),
                wait,
            );
            picked.push(json!({ "section": id, "selected": selected }));
        }
        s.ok(
            &format!("every Settings nav item selects its section on a {layout}, including Build with Claude Code or Codex and Your data at the end"),
            !picked.is_empty() && picked.iter().all(|p| p["selected"] == true),
            json!(picked),
        );
    }

    b.viewport(page, 1280, 800, false)?;
    b.eval(page, "document.getElementById('settings-page').scrollTo({ top: 0, behavior: 'auto' })")?;
    let account = b.until(page, "document.querySelector('.settings-nav-link[data-section=settings-section-0]')?.getAttribute('aria-current') === 'location'", wait);
    b.eval(page, "document.getElementById('settings-connections').scrollIntoView({ block: 'start', behavior: 'auto' })")?;
    let connections = b.until(page, "document.querySelector('.settings-nav-link[data-section=settings-connections]')?.getAttribute('aria-current') === 'location'", wait);
    b.eval(page, "(() => { const p = document.getElementById('settings-page'); p.scrollTo({ top: p.scrollHeight, behavior: 'auto' }); return true; })()")?;
    let data = b.until(page, "document.querySelector('.settings-nav-link[data-section=settings-data]')?.getAttribute('aria-current') === 'location'", wait);
    s.ok(
        "Settings highlighting follows actual scrolling: Account at the top, Connections in the middle, and Your data at the bottom",
        account && connections && data,
        json!({ "account": account, "connections": connections, "yourData": data }),
    );

    b.viewport(page, 1100, 800, false)?;
    let horizontal = b.eval(
        page,
        "(() => { const n = document.querySelector('#settings-page .settings-nav'); const links = [...n.querySelectorAll('.settings-nav-link:not([hidden])')]; n.scrollLeft = 0; const before = n.scrollLeft; n.scrollLeft = n.scrollWidth; const r = n.getBoundingClientRect(); const last = links.at(-1)?.getBoundingClientRect(); return { overflowing: n.scrollWidth > n.clientWidth, overflowX: getComputedStyle(n).overflowX, scrollbar: getComputedStyle(n).scrollbarWidth, webkitScrollbar: getComputedStyle(n, '::-webkit-scrollbar').display, before, after: n.scrollLeft, lastReachable: !!last && last.left >= r.left - 1 && last.right <= r.right + 1 }; })()",
    )?;
    s.ok(
        "on a narrow desktop the overflowing Settings nav has a visible scrollbar and scrolls horizontally far enough to reach Your data",
        horizontal["overflowing"] == true && horizontal["overflowX"] == "auto" && horizontal["scrollbar"] == "thin" && horizontal["webkitScrollbar"] != "none" && horizontal["after"].as_f64().is_some_and(|x| x > 0.0) && horizontal["lastReachable"] == true,
        &horizontal,
    );
    b.eval(page, "(() => { const p = document.getElementById('settings-page'); document.querySelector('#settings-page .settings-nav').scrollLeft = 0; p.scrollTo({ top: 0, behavior: 'auto' }); return true; })()")?;
    b.until(page, "document.querySelector('.settings-nav-link[aria-current=location]')?.dataset.section === 'settings-section-0'", wait);
    b.eval(page, "(() => { const p = document.getElementById('settings-page'); p.scrollTo({ top: p.scrollHeight, behavior: 'auto' }); return true; })()")?;
    let revealed = b.until(
        page,
        "(() => { const n = document.querySelector('#settings-page .settings-nav'); const b = n.querySelector('[aria-current=location]'); const nr = n.getBoundingClientRect(); const br = b?.getBoundingClientRect(); return b?.dataset.section === 'settings-data' && n.scrollLeft > 0 && !!br && br.left >= nr.left - 1 && br.right <= nr.right + 1; })()",
        wait,
    );
    s.ok("scrolling a narrow desktop to Your data brings its active nav item into view", revealed, b.eval(page, "({ active: document.querySelector('.settings-nav-link[aria-current=location]')?.dataset.section, scrollLeft: document.querySelector('.settings-nav').scrollLeft })")?);
    b.viewport(page, 1280, 800, false)?;
    b.eval(page, "document.getElementById('settings-page').scrollTo({ top: 0, behavior: 'auto' })")?;
    b.until(page, "document.querySelector('.settings-nav-link[aria-current=location]')?.dataset.section === 'settings-section-0'", wait);
    Ok(())
}

/// Opens settings by `open` (a script's expression) with their read of
/// the ledger held (`HOLD_LEDGER`), so they stay loading: their boxes then
/// (`SETTINGS_BOX`), and once the read is let go and they load. `ok` when
/// they were seen loading and then loaded, and nothing moved.
fn settings_loading(b: &mut Browser, page: &Page, open: &str, wait: std::time::Duration) -> Result<Value> {
    b.eval(page, HOLD_LEDGER)?;
    b.eval(page, &format!("({open}, true)"))?;
    let held = b.until(page, "location.pathname === '/settings' && !!window.__ledgerHeld && !!document.querySelector('#settings-page .settings-loading')", wait);
    let loading = b.eval(page, SETTINGS_BOX)?;
    b.eval(page, "(window.__ledgerHeld?.(), true)")?;
    let loaded = b.until(page, "!document.querySelector('#settings-page .settings-loading') && document.querySelectorAll('#settings-page .settings-section').length > 0", wait);
    let after = b.eval(page, SETTINGS_BOX)?;
    let same = ["layout", "padding", "content", "heading"].iter().all(|k| !loading[k].is_null() && loading[k] == after[k]);
    Ok(json!({ "ok": held && loaded && loading["loading"] == true && after["loading"] == false && same, "loading": loading, "loaded": after }))
}

/// An agent renamed by its owner with the CLI, `fragment agent --name`
/// (its face's title, and its job where it named it, in a commit beside
/// it: docs/api.md, "An agent's name and picture"): whether
/// the CLI said its new name.
fn rename_by_cli(s: &Suite, api: &Api, home: &std::path::Path, agent: &str, title: &str) -> bool {
    s.cli_json(api, home, &["agent", agent, "--name", title, "--json"]).is_ok_and(|v| v["name"] == title)
}

/// A fragment renamed through its face (`PUT /api/f/{name}/face`), as
/// the shell's Rename sets it, with its title as given: whether it was
/// taken.
fn retitle(api: &Api, session: &str, name: &str, title: &str) -> Result<bool> {
    Ok(shell(api, session, "PUT", &format!("/api/f/{name}/face"), Some(&json!({ "title": title })), &[])?.status == 200)
}

/// Where a document says `old` (a name an agent had), as a person or a
/// screen reader meets it: its text (but scripts' and styles'), the labels,
/// titles, alt texts and placeholders of its elements, and its own title.
/// None: it says it nowhere.
const OLD_NAME_SWEEP: &str = r#"(old) => {
  const hits = [];
  const walk = document.createTreeWalker(document.documentElement, NodeFilter.SHOW_TEXT);
  while (walk.nextNode()) {
    const n = walk.currentNode;
    if (n.nodeValue.includes(old) && !n.parentElement?.closest("script, style")) hits.push(`text: ${(n.parentElement?.outerHTML ?? n.nodeValue).slice(0, 200)}`);
  }
  for (const e of document.querySelectorAll("*")) {
    for (const a of ["aria-label", "title", "alt", "placeholder", "aria-description"]) {
      if (e.getAttribute(a)?.includes(old)) hits.push(`${a}: ${e.outerHTML.slice(0, 200)}`);
    }
  }
  if (document.title.includes(old)) hits.push(`document.title: ${document.title}`);
  return hits;
}"#;

/// Opens `chat` from its row in the sidebar, as a person picks it (a
/// reload, or /, opens the newest chat: maybe another).
/// Every section's More pressed (Paul, 2026-10-31: a section shows its
/// first five chats): its chats past them shown, as the person would.
const UNFOLD: &str = "[...document.querySelectorAll('#chats .more-row[aria-expanded=\"false\"]')].forEach((m) => m.click())";

/// A chat's row clicked, its section unfolded first when it is past the
/// five it shows.
fn click_chat(b: &mut Browser, page: &Page, chat: &str) -> Result<()> {
    let row = format!("#chats [data-key={}]", js(&format!("chat:{chat}")));
    if b.eval(page, &format!("!document.querySelector({})", js(&row)))? == true {
        b.eval(page, &format!("({UNFOLD}, true)"))?;
        b.until(page, &format!("!!document.querySelector({})", js(&row)), std::time::Duration::from_secs(5));
    }
    b.click(page, &row)
}

fn open_row(b: &mut Browser, page: &Page, chat: &str, wait: std::time::Duration) -> Result<()> {
    let row = format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{chat}")))));
    let open = format!("location.pathname === '/' && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(chat));
    if b.eval(page, &format!("!!({open})"))? != true {
        b.eval(page, &format!("(!{row} && {UNFOLD}, {row}?.querySelector('.chat-open')?.click(), true)"))?;
    }
    anyhow::ensure!(b.until(page, &open, wait), "{chat} opened from its row");
    Ok(())
}

/// Whether settings' Your data stays in a phone's width: none of its rows
/// past the screen's edge, nor the page or the section wider than it shows.
const YOUR_DATA_FITS: &str = "(() => { const d = document.getElementById('settings-data'); const p = document.getElementById('settings-page'); if (!d || !p) return { ok: false, missing: true }; \
    d.scrollIntoView({ block: 'center' }); const out = [...d.querySelectorAll('*')].filter((e) => e.getBoundingClientRect().right > innerWidth + 1).map((e) => e.dataset.action || e.className || e.tagName); \
    return { ok: out.length === 0 && p.scrollWidth <= p.clientWidth && d.scrollWidth <= d.clientWidth, out, page: [p.scrollWidth, p.clientWidth], section: [d.scrollWidth, d.clientWidth] }; })()";

/// The fields a phone would zoom into on focus (text under 16px): none.
const SMALL_FIELDS: &str = "[...document.querySelectorAll('input:not([type=checkbox]):not([type=radio]):not([type=hidden]):not([type=file]):not([type=range]), textarea, select')] \
    .map((e) => [e.id || e.name || e.getAttribute('aria-label') || e.placeholder || e.tagName, parseFloat(getComputedStyle(e).fontSize)]).filter(([, px]) => px < 16)";

/// The launcher's input at rest: one line (its 24 px and its padding), and
/// its placeholder on that one line too (a textarea's would wrap to a
/// second on a phone, which its height then took).
const LAUNCHER_ONE_LINE: &str = "(() => { const i = document.getElementById('workspace-search'); const h = i.getBoundingClientRect().height; const was = i.style.height; \
    i.style.height = 'auto'; const placeholder = i.scrollHeight; i.style.height = was; return { ok: !i.value && h <= 45 && placeholder <= h + 1, height: h, placeholder }; })()";

/// A message the page must hold without widening: a word that never
/// breaks, a long line of code, and a wide table.
const WIDE_MESSAGE: &str = "A word that never breaks: supercalifragilisticexpialidociousandthensomemoreletterswithoutanyspaceatallforthephone\n\n```js\nconst line = 'a very long line of code that must scroll inside its own block and never widen the page at all';\n```\n\n| column one | column two | column three | column four | column five | column six |\n|---|---|---|---|---|---|\n| a wide table cell | another wide cell | and another one | four four four | five five five | six six six |";

/// The shell on a phone, as an app (Paul, 2026-10-13: "staying strictly in
/// the viewport (shouldn't feel overflow scrolly, shouldn't zoom on text
/// input, should feel like a native app)"), at 320, 390 and 430 px in
/// Chrome's phone emulation: a width each side of each rule that takes
/// effect in a phone's widths (shell.css's `pane` container at 340 px, its
/// `settings` container at 420 px: settings and the Apps page; sheet.css's
/// 420 px media query is the share sheet's page, whose frame is narrower
/// still at 430; FIN-452 dropped 375, between them): the page never wider
/// than the screen nor scrolling, with its sidebar open and closed, a chat
/// holding a long word, code and a wide table (the table scrolls in its
/// own box), its stand-in's composer the chat's own box (nothing jumps as
/// it loads), the launcher, settings (its Your data with an export ready, its widest
/// rows), the share sheet, an app's window and the ways to ask for one
/// (three, then three more from its die, a target of 44 px or more that a
/// press reaches); no field a phone zooms into on focus (16px or more), in
/// the shell, the chat, the launcher, settings and the sheet; and, at 390,
/// a way to ask the die dealt, pressed, goes into the chat's composer, the
/// desktop's sheet closed.
/// Safari's keyboard, bounce and zoom are not Chrome's: a phone tests those.
/// Starts sampling each frame of the shell: the wallpaper's box in the
/// desktop's sheet's (`[x, y, w, h]` from the sheet's corner; none while the
/// sheet shows nothing) and the windows moved by a transform of their own
/// (`[key, transform]`), until `PHONE_SAMPLED` stops it.
const PHONE_SAMPLE: &str = "(() => {
  const r = (el) => { const b = el.getBoundingClientRect(); return [b.left, b.top, b.width, b.height].map(Math.round); };
  window.__sheet = { on: true, frames: [] };
  const tick = () => {
    if (!window.__sheet.on) return;
    const v = document.getElementById('viewer'), s = r(v), w = r(v.querySelector('.wallpaper'));
    window.__sheet.frames.push({
      wallpaper: s[2] && s[3] ? [w[0] - s[0], w[1] - s[1], w[2], w[3]] : null,
      moved: [...document.querySelectorAll('#stack .pane')].map((p) => [p.dataset.key, getComputedStyle(p).transform]).filter(([, t]) => t !== 'none'),
    });
    requestAnimationFrame(tick);
  };
  requestAnimationFrame(tick);
  return true;
})()";
/// Stops `PHONE_SAMPLE`, answering its frames.
const PHONE_SAMPLED: &str = "(() => { window.__sheet.on = false; return window.__sheet.frames; })()";

/// A window's motion ends where the window is placed now (viewer.js
/// `settleAll`, Codex on #976): at a desktop's width, two windows open, the
/// lower one closed and the window resized at once (its close finished, the
/// other laid out again), no window is still moving; nor after a FLIP that
/// a resize across the phone's breakpoint (760 px) interrupts.
fn desktop_settle_ui(s: &mut Suite, b: &mut Browser, page: &Page) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let settled = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
    let moving = "[...document.querySelectorAll('#stack .pane')].flatMap((p) => p.getAnimations()).filter((a) => a.playState === 'running').map((a) => a.effect?.target?.dataset?.key ?? null)";
    b.viewport(page, 1280, 800, false)?;
    b.reload(page)?;
    b.until(page, "!document.getElementById('layout').hidden && !!document.querySelector('#frames iframe:not([hidden])')", wait);
    b.eval(page, "(() => { for (const p of document.querySelectorAll('#stack .pane')) [...p.querySelectorAll('.pane-head button')].pop()?.click(); if (!document.getElementById('layout').classList.contains('right-open')) document.getElementById('toggle-right').click(); return true; })()")?;
    b.until(page, &format!("!document.querySelector('#stack .pane') && document.getElementById('layout').classList.contains('right-open') && !!document.querySelector('#apps [data-key^=\"app:\"]') && {settled}"), wait);
    // two windows: an app's, lower, and the ways to ask, opened after it, above
    let two = |b: &mut Browser| -> Result<bool> {
        b.eval(page, "(document.querySelector('#apps [data-key^=\"app:\"]')?.click(), true)")?;
        b.until(page, &format!("document.querySelectorAll('#stack .pane').length === 1 && {settled}"), wait);
        b.eval(page, "(document.getElementById('add-app')?.click(), true)")?;
        Ok(b.until(page, &format!("document.querySelectorAll('#stack .pane').length === 2 && {settled}"), wait))
    };
    let opened = two(b)?;
    // the lower closed, then a resize in the same task: what moves after it
    let after_resize = b.eval(page, &format!("(() => {{ const low = [...document.querySelectorAll('#stack .pane')].find((p) => p.dataset.key !== 'prompts'); [...low.querySelectorAll('.pane-head button')].pop().click(); dispatchEvent(new Event('resize')); return {{ moving: {moving}, panes: document.querySelectorAll('#stack .pane').length }}; }})()"))?;
    s.ok(
        "at a desktop's width, the lower of two windows closed and the window resized at once: it is gone, and no window is still moving",
        opened && after_resize["moving"] == json!([]) && after_resize["panes"] == 1,
        &after_resize,
    );
    // a FLIP begun, then a resize across the phone's breakpoint
    b.until(page, settled, wait);
    b.eval(page, "(() => { for (const p of document.querySelectorAll('#stack .pane')) [...p.querySelectorAll('.pane-head button')].pop()?.click(); return true; })()")?;
    b.until(page, &format!("!document.querySelector('#stack .pane') && {settled}"), wait);
    let reopened = two(b)?;
    b.eval(page, "(() => { const low = [...document.querySelectorAll('#stack .pane')].find((p) => p.dataset.key !== 'prompts'); [...low.querySelectorAll('.pane-head button')].pop().click(); return true; })()")?;
    b.viewport(page, 600, 800, true)?;
    let crossed = b.until(page, "innerWidth <= 760 && document.getElementById('layout').classList.contains('narrow')", wait);
    let after_cross = b.eval(page, &format!("({{ moving: {moving}, panes: document.querySelectorAll('#stack .pane').length }})"))?;
    b.viewport(page, 1280, 800, false)?;
    s.ok(
        "a window's close begun at a desktop's width and the window then narrowed past the phone's breakpoint: it is gone, and no window is still moving",
        reopened && crossed && after_cross["moving"] == json!([]) && after_cross["panes"] == 1,
        &after_cross,
    );
    Ok(())
}

/// The desktop's sheet on a phone holds its wallpaper and its windows still
/// (Paul, 2026-11-02, an iPhone: a window left offset in the sheet until it
/// closed, and the background re-placed as a fragment opened). Opening, the
/// sheet is its wallpaper's box in every frame, so nothing moves once it
/// stops sliding; a window opened, a second, and the second closed, no
/// window is moved by an animation of its own in any frame: on a phone a
/// window is placed by the sheet's grid alone (Safari may never start a
/// window's animation, WebKit bug 299823, holding it at its old place).
/// Each frame sampled until the page's animations are done: no time of the
/// test's own.
fn phone_sheet_still(s: &mut Suite, b: &mut Browser, page: &Page, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let settled = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
    b.viewport(page, 393, 852, true)?;
    b.reload(page)?;
    b.until(page, "!document.getElementById('layout').hidden && !!document.querySelector('#frames iframe:not([hidden])')", wait);
    // no window from before, the sheet closed
    b.eval(page, "(() => { for (const p of document.querySelectorAll('#stack .pane')) [...p.querySelectorAll('.pane-head button')].pop()?.click(); if (document.getElementById('layout').classList.contains('right-open')) document.getElementById('toggle-right').click(); return true; })()")?;
    b.until(page, &format!("!document.querySelector('#stack .pane') && !document.getElementById('layout').classList.contains('right-open') && {settled}"), wait);
    // the sheet slides in
    b.eval(page, PHONE_SAMPLE)?;
    b.eval(page, "(document.getElementById('toggle-right').click(), true)")?;
    let opened = b.until(page, &format!("document.getElementById('layout').classList.contains('right-open') && !!document.querySelector('#apps [data-key^=\"app:\"]') && {settled}"), wait);
    let sliding = b.eval(page, PHONE_SAMPLED)?;
    let boxes: Vec<Value> = sliding.as_array().into_iter().flatten().map(|f| f["wallpaper"].clone()).filter(|w| !w.is_null()).collect();
    let placed = boxes.windows(2).all(|w| w[0] == w[1]);
    s.ok(
        "on a phone the desktop's sheet slides in with its wallpaper placed in it the same in every frame, so nothing moves once it stops",
        opened && !boxes.is_empty() && placed,
        json!({ "opened": opened, "frames": boxes.len(), "first": boxes.first(), "last": boxes.last() }),
    );
    // a window, a second (the ways to ask, the dock's Add), the second closed
    b.eval(page, PHONE_SAMPLE)?;
    b.eval(page, "(document.querySelector('#apps [data-key^=\"app:\"]')?.click(), true)")?;
    let one = b.until(page, &format!("document.querySelectorAll('#stack .pane').length === 1 && {settled}"), wait);
    b.eval(page, "(document.getElementById('add-app')?.click(), true)")?;
    let two = b.until(page, &format!("document.querySelectorAll('#stack .pane').length === 2 && {settled}"), wait);
    let _ = b.screenshot(page, &shots.join("phone-sheet-two-windows.png"));
    b.eval(page, "([...document.querySelectorAll('#stack .pane[data-key=prompts] .pane-head button')].pop()?.click(), true)")?;
    let back = b.until(page, &format!("document.querySelectorAll('#stack .pane').length === 1 && {settled}"), wait);
    let windows = b.eval(page, PHONE_SAMPLED)?;
    let moved: Vec<Value> = windows.as_array().into_iter().flatten().filter(|f| f["moved"].as_array().is_some_and(|m| !m.is_empty())).map(|f| f["moved"].clone()).collect();
    let _ = b.screenshot(page, &shots.join("phone-sheet-window.png"));
    s.ok(
        "on a phone a window opened, a second, and the second closed: no window is moved by an animation of its own in any frame",
        one && two && back && moved.is_empty(),
        json!({ "one": one, "two": two, "back": back, "frames": windows.as_array().map_or(0, Vec::len), "moved": moved.iter().take(3).collect::<Vec<_>>() }),
    );
    Ok(())
}

fn phone_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    b.color_scheme(page, "light")?;
    let home = "!document.getElementById('layout').hidden && !!document.querySelector('#frames iframe:not([hidden])')";
    b.viewport(page, 375, 812, true)?;
    b.reload(page)?;
    b.until(page, home, wait);
    // a chat of theirs (theirs to invite to), their newest
    let listed = shell(api, session, "GET", "/api/fragments", None, &[])?;
    let chat = listed.body["fragments"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|f| f["kind"] == "chat" && f["role"] == "owner" && f["archived"] != true)
        .max_by_key(|f| f["previewAt"].as_i64().unwrap_or(0))
        .and_then(|f| f["name"].as_str())
        .unwrap_or("")
        .to_string();
    anyhow::ensure!(!chat.is_empty(), "a chat of theirs: {listed}");
    open_row(b, page, &chat, wait)?;
    // the wide message, and its echo, in that chat
    let r = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "phone-wide-1", "body": { "text": WIDE_MESSAGE } })), &[])?;
    anyhow::ensure!(r.status == 200, "the wide message: {r}");
    let echoed = s.eventually(agent_wait, || b.eval_in_frame(page, &chat, "!!document.querySelector('.msg.agent .md-table table')").ok() == Some(Value::Bool(true)));
    // an export of theirs, built while the first width's chat is looked at
    let r = shell(api, session, "POST", "/api/export", None, &[])?;
    anyhow::ensure!(r.status == 200, "the export: {r}");
    let mut small: Vec<Value> = Vec::new();
    let mut phone_prompt: Option<(bool, Value)> = None;
    let mut phone_loading: Option<Value> = None;
    for w in [320u32, 390, 430] {
        b.viewport(page, w, 812, true)?;
        b.reload(page)?;
        b.until(page, home, wait);
        open_row(b, page, &chat, wait)?;
        let mut places: Vec<(&str, Value)> = Vec::new();
        // the chat open, the sidebar closed; its page in its frame, the table in its own box
        places.push(("chat", b.eval(page, PAGE_FITS)?));
        let _ = s.eventually(wait, || b.eval_in_frame(page, &chat, "!!document.querySelector('.msg.agent .md-table table')").ok() == Some(Value::Bool(true)));
        b.eval_in_frame(page, &chat, "(() => { const s = document.getElementById('scroll'); s.scrollTop = s.scrollHeight; return true; })()")?;
        let framed = b.eval_in_frame(
            page,
            &chat,
            &format!("(() => {{ const p = {PAGE_FITS}; const t = [...document.querySelectorAll('.msg.agent .md-table')].pop(); const c = [...document.querySelectorAll('.msg.agent pre')].pop(); \
              return {{ ...p, ok: p.ok && !!t && t.getBoundingClientRect().right <= innerWidth + 1 && (!c || c.getBoundingClientRect().right <= innerWidth + 1), table: t ? [t.scrollWidth, t.clientWidth] : null }}; }})()"),
        )?;
        places.push(("its chat's page, a long word, code and a wide table", framed));
        // a chat's stand-in (frame-standin.js) holds its composer's box, so
        // nothing jumps when its page comes: one put over this chat, measured
        let real = b.eval_in_frame(page, &chat, "(() => { const r = document.querySelector('.composer').getBoundingClientRect(); const d = document.getElementById('dock'); return { left: r.left, right: innerWidth - r.right, bottom: innerHeight - r.bottom, height: r.height, dock: d ? [d.getBoundingClientRect().height, d.innerText.slice(0, 300), d.className, d.style.cssText] : null, prompts: [...document.querySelectorAll('.prompt:not(.closed)')].map((p) => p.innerText.slice(0, 160)), placeholder: document.getElementById('text')?.placeholder, inner: [innerWidth, innerHeight] }; })()")?;
        // what else held room over the chat when its composer was measured
        // (a docked card, another frame or a sheet), said when it fails
        let ask_dock = b.eval(page, "(() => { const a = document.getElementById('ask-dock'); return { ask: a ? { hidden: a.hidden, text: a.innerText.slice(0, 300) } : null, frames: [...document.querySelectorAll('#frames iframe:not([hidden])')].map((f) => [f.dataset.fragment ?? f.className, Math.round(f.getBoundingClientRect().top), Math.round(f.getBoundingClientRect().height)]), viewport: [innerWidth, innerHeight] }; })()")?;
        let stand = b.eval(
            page,
            "(() => { const f = [...document.querySelectorAll('#frames iframe')].find((x) => !x.hidden).getBoundingClientRect(); const s = document.createElement('div'); s.className = 'frame-standin'; \
             const k = document.createElement('div'); k.className = 'standin-composer'; s.append(k); document.getElementById('frames').append(s); const r = k.getBoundingClientRect(); s.remove(); \
             return { left: r.left - f.left, right: f.right - r.right, bottom: f.bottom - r.bottom, height: r.height }; })()",
        )?;
        let same = ["left", "right", "bottom", "height"].iter().all(|k| real[*k].as_f64().zip(stand[*k].as_f64()).is_some_and(|(a, b)| (a - b).abs() <= 1.0));
        places.push(("a chat's stand-in, its composer's box", json!({ "ok": same, "composer": real, "standin": stand, "held": ask_dock })));
        if let Ok(Value::Array(l)) = b.eval_in_frame(page, &chat, SMALL_FIELDS) { small.extend(l.into_iter().map(|f| json!({ "width": w, "in": "chat", "field": f }))); }
        if w == 320 || w == 430 {
            let _ = b.screenshot(page, &shots.join(format!("phone-{w}-chat.png")));
        }
        // the list, over the chat
        b.eval(page, "(document.getElementById('toggle-left').click(), true)")?;
        b.until(page, "document.getElementById('layout').classList.contains('left-open') && document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)", wait);
        places.push(("the list", b.eval(page, PAGE_FITS)?));
        // the launcher: one line at rest, its placeholder too; words typed
        b.eval(page, "(document.getElementById('sidebar-new-chat').click(), true)")?;
        b.until(page, "document.getElementById('search-dialog').open", wait);
        places.push(("the launcher at rest, one line", b.eval(page, LAUNCHER_ONE_LINE)?));
        b.eval(page, &fill("#workspace-search", "garden"))?;
        b.until(page, "!!document.querySelector('#search-results .search-result')", wait);
        places.push(("the launcher", b.eval(page, PAGE_FITS)?));
        if let Value::Array(l) = b.eval(page, SMALL_FIELDS)? { small.extend(l.into_iter().map(|f| json!({ "width": w, "in": "launcher", "field": f }))); }
        // a long prompt, which wraps and grows it, and a file under it
        b.eval(page, &fill("#workspace-search", "Plan a garden for a small north-facing balcony: what grows in shade, what to sow each month, and a watering schedule I can keep while I travel"))?;
        let chips = b.eval(page, PASTE_FILE)?;
        let grown = b.eval(page, "document.getElementById('workspace-search').getBoundingClientRect().height")?.as_f64().unwrap_or(0.0);
        let fits = b.eval(page, PAGE_FITS)?;
        places.push(("the launcher, a long prompt and a file", json!({ "ok": fits["ok"] == true && chips == json!(1) && grown > 50.0 && grown <= 200.0, "page": fits, "chips": chips, "grown": grown })));
        if w == 320 {
            let _ = b.screenshot(page, &shots.join(format!("phone-{w}-launcher.png")));
        }
        b.eval(page, "(document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
        b.until(page, "!document.getElementById('search-dialog').open", wait);
        // settings (at 390 px, held loading a moment: where the loaded page's content goes)
        let open = "document.getElementById('scrim').click(), document.getElementById('settings').click()";
        if w == 390 {
            phone_loading = Some(settings_loading(b, page, open, wait)?);
        } else {
            b.eval(page, &format!("({open}, true)"))?;
        }
        b.until(page, "location.pathname === '/settings' && !!document.querySelector('#settings-data')", wait);
        places.push(("settings", b.eval(page, PAGE_FITS)?));
        if let Value::Array(l) = b.eval(page, SMALL_FIELDS)? { small.extend(l.into_iter().map(|f| json!({ "width": w, "in": "settings", "field": f }))); }
        if w == 320 {
            let _ = b.screenshot(page, &shots.join(format!("phone-{w}-settings.png")));
        }
        // its Your data, the export ready: its download, size, until when, and again
        let ready = b.until(page, "document.querySelector('#settings-data .settings-export')?.dataset.state === 'ready' && !!document.querySelector('#settings-data [data-action=export-download]')", agent_wait);
        let data = b.eval(page, YOUR_DATA_FITS)?;
        places.push(("settings' Your data, an export ready", json!({ "ok": ready && data["ok"] == true, "seen": data })));
        if w == 320 {
            let _ = b.screenshot(page, &shots.join(format!("phone-{w}-your-data.png")));
        }
        // the Apps page, its rows stacked: from the sidebar's Apps
        b.eval(page, "(document.getElementById('toggle-left').click(), document.getElementById('apps-link').click(), true)")?;
        let rows = b.until(page, "location.pathname === '/apps' && !!document.querySelector('#apps-page .app-row [data-action=sharing]')", wait);
        let fits = b.eval(page, PAGE_FITS)?;
        places.push(("the Apps page", json!({ "ok": rows && fits["ok"] == true, "page": fits })));
        if let Value::Array(l) = b.eval(page, SMALL_FIELDS)? { small.extend(l.into_iter().map(|f| json!({ "width": w, "in": "apps", "field": f }))); }
        if w == 390 {
            let _ = b.screenshot(page, &shots.join(format!("phone-{w}-apps.png")));
        }
        // the share sheet, over the chat
        // (the chat of theirs, from its row: at / the newest chat opens, maybe one shared with them)
        open_row(b, page, &chat, wait)?;
        let invite = "(() => { const i = [...document.querySelectorAll('#menu button')].find((b) => b.textContent === 'Invite…'); if (i) { i.click(); return true; } \
            if (!document.querySelector('#menu button')) document.getElementById('chat-options')?.click(); return false; })()";
        let sheet = b.until(page, invite, wait) && b.until(page, "document.getElementById('sheet').open", wait) && s.eventually(wait, || b.eval_in_frame(page, "/share/", "!!document.querySelector('input[type=email]')").ok() == Some(Value::Bool(true)));
        places.push(("the share sheet", b.eval(page, PAGE_FITS)?));
        let inside = b.eval_in_frame(page, "/share/", "({ ok: document.documentElement.scrollWidth <= innerWidth, wide: document.documentElement.scrollWidth, width: innerWidth })").unwrap_or(Value::Null);
        places.push(("the share sheet's page", json!({ "ok": sheet && inside["ok"] == true, "inside": inside })));
        if let Ok(Value::Array(l)) = b.eval_in_frame(page, "/share/", SMALL_FIELDS) { small.extend(l.into_iter().map(|f| json!({ "width": w, "in": "share sheet", "field": f }))); }
        b.eval(page, "(document.getElementById('sheet').close(), true)")?;
        // an app's window: the desktop's sheet
        b.eval(page, "(document.getElementById('toggle-right').click(), true)")?;
        b.until(page, "document.getElementById('layout').classList.contains('right-open') && !!document.querySelector('#apps [data-key^=\"app:\"]')", wait);
        b.eval(page, "(document.querySelector('#apps [data-key^=\"app:\"]')?.click(), true)")?;
        b.until(page, "!!document.querySelector('#stack .pane iframe')", wait);
        places.push(("an app's window", b.eval(page, PAGE_FITS)?));
        // ways to ask for an app: the dock's Add, in the desktop's sheet, three
        let prompts = "#stack .pane[data-key=prompts] .app-prompt";
        let die = "#stack .pane[data-key=prompts] .prompt-dice";
        let settled = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
        b.eval(page, "(document.getElementById('add-app')?.click(), true)")?;
        b.until(page, &format!("document.querySelectorAll('{prompts}').length === 3"), wait);
        places.push(("ways to ask for an app", b.eval(page, PAGE_FITS)?));
        // and three more from its die: a thumb's target in the sheet, the
        // one a press there reaches once its window scrolls to it, every
        // prompt inside the screen's width
        b.until(page, settled, wait);
        let first = b.eval(page, &format!("[...document.querySelectorAll('{prompts}')].map((b) => b.textContent)"))?;
        b.eval(page, &format!("(document.querySelector('{die}')?.click(), true)"))?;
        let dealt = b.until(page, &format!("(() => {{ const h = [...document.querySelectorAll('{prompts}')].map((b) => b.textContent); return h.length === 3 && h.every((p) => !{first}.includes(p)); }})()"), wait);
        b.until(page, settled, wait);
        let target = b.eval(
            page,
            &format!("(() => {{ const d = document.querySelector('{die}'); d?.scrollIntoView({{ block: 'nearest' }}); const r = d?.getBoundingClientRect(); const hit = !!r && document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2) === d; \
              const inside = [...document.querySelectorAll('{prompts}')].every((b) => b.getBoundingClientRect().right <= innerWidth + 1); \
              return {{ ok: !!r && r.width >= 44 && r.height >= 44 && r.left >= 0 && r.right <= innerWidth && hit && inside, die: r && [r.left, r.top, r.width, r.height], hit, inside, width: innerWidth, height: innerHeight }}; }})()"),
        )?;
        let fits = b.eval(page, PAGE_FITS)?;
        places.push(("ways to ask, dealt by its die", json!({ "ok": dealt && target["ok"] == true && fits["ok"] == true, "first": first, "target": target, "page": fits })));
        if w == 390 {
            let _ = b.screenshot(page, &shots.join(format!("phone-{w}-prompts.png")));
            let text = b.eval(page, &format!("document.querySelector('{prompts}')?.textContent ?? ''"))?.as_str().unwrap_or("").to_string();
            let before = chat_count(api, session, &chat);
            b.eval(page, &format!("(document.querySelector('{prompts}')?.click(), true)"))?;
            let filled = s.eventually(wait, || b.eval_in_frame(page, &chat, COMPOSER).ok().is_some_and(|v| v["value"] == text.as_str() && v["focused"] == true));
            let uncovered = b.until(page, "!document.getElementById('layout').classList.contains('right-open') && !document.getElementById('layout').classList.contains('left-open') && document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)", wait);
            let seen = b.eval_in_frame(page, &chat, "(() => { const r = document.getElementById('text').getBoundingClientRect(); return { top: r.top, bottom: r.bottom, innerHeight }; })()")?;
            let shows = seen["top"].as_f64().is_some_and(|t| t >= 0.0) && seen["bottom"].as_f64().zip(seen["innerHeight"].as_f64()).is_some_and(|(b, h)| b <= h);
            std::thread::sleep(std::time::Duration::from_secs(2));
            let after = chat_count(api, session, &chat);
            let _ = b.screenshot(page, &shots.join(format!("phone-{w}-prompt-composed.png")));
            phone_prompt = Some((
                !text.is_empty() && filled && uncovered && shows && after == before,
                json!({ "composer": b.eval_in_frame(page, &chat, COMPOSER).unwrap_or(Value::Null), "box": seen, "records": [before, after], "uncovered": uncovered }),
            ));
            b.eval_in_frame(page, &chat, "(() => { const t = document.getElementById('text'); t.value = ''; t.dispatchEvent(new Event('input', { bubbles: true })); t.blur(); return true; })()")?;
        }
        let bad: Vec<Value> = places.iter().filter(|(_, v)| v["ok"] != true).map(|(p, v)| json!({ "place": p, "seen": v })).collect();
        s.ok(
            &format!("at {w} px on a phone, the page stays in its viewport, never scrolling or wider: the chat (its sidebar closed and open), a long word, code and a wide table, the launcher (one line at rest, its placeholder too; a long prompt and a file), settings and its Your data, the share sheet, an app's window, and the ways to ask for one, three and three more from its die (a 44 px target)"),
            echoed && bad.is_empty(),
            json!({ "bad": bad, "places": places.iter().map(|(p, _)| p).collect::<Vec<_>>() }),
        );
    }
    s.ok("on a phone no field is under 16px (Safari zooms in on one as it takes focus): the chat's composer, the launcher, settings and the share sheet", small.is_empty(), json!(small));
    let (composed, seen) = phone_prompt.unwrap_or((false, Value::Null));
    s.ok("on a phone, a way to ask from the dock's Add goes into the chat's composer: the desktop's sheet closes, the composer shows, focused, and nothing is sent", composed, seen);
    let loading = phone_loading.unwrap_or(Value::Null);
    s.ok(
        "settings load in the loaded page's own box: its layout, padding, content and heading where they stay once loaded (no jump), on a phone (390 px)",
        loading["ok"] == true,
        &loading,
    );
    Ok(())
}

/// How long `getting_ready_ui`'s start is held, on its computer's clock:
/// longer than its shots take.
const START_HELD_MS: i64 = 25_000;

/// A message to their agent while its computer sleeps (FIN-474 P2): the
/// chat says calmly that the agent is getting ready while its computer
/// really starts (its owner's pages told as its phase changes), never that
/// it slept, and never that no reply has started; then its answer. The
/// start is slow as a dead snapshot's is (the lever's `alive-check`,
/// frozen: a start never heard, then one from its save). Shot at 1280 and
/// 390 px, light and dark. Starts and ends awake, at 1280 px, light.
#[allow(clippy::too_many_arguments)]
fn getting_ready_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, host: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let id = computers.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let slept = shell(api, session, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})), &[])?;
    let check = super::computers::lever_with(api, &id, json!({ "op": "alive-check", "ms": START_HELD_MS, "freeze": true }))?;
    let said = "while you were away, could you check the tomatoes";
    let sent = b.eval_in_frame(page, host, &format!("(() => {{ const t = document.getElementById('text'); if (!t || t.disabled) return false; t.value = {}; t.dispatchEvent(new Event('input', {{ bubbles: true }})); document.getElementById('say').requestSubmit(); return true; }})()", js(said)))?;
    let line = "document.querySelector('.msg.working')?.textContent ?? ''";
    let ready = s.eventually(wait, || b.eval_in_frame(page, host, &format!("({line}).endsWith(' is getting ready…')")).ok() == Some(Value::Bool(true)));
    let starting = shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[])?.body["phase"].clone();
    let mut lines = vec![b.eval_in_frame(page, host, line)?];
    for (width, height, mobile, scheme, name) in [(1280, 800, false, "light", "getting-ready-desktop"), (1280, 800, false, "dark", "getting-ready-desktop-dark"), (390, 844, true, "light", "getting-ready-phone"), (390, 844, true, "dark", "getting-ready-phone-dark")] {
        b.viewport(page, width, height, mobile)?;
        b.color_scheme(page, scheme)?;
        std::thread::sleep(std::time::Duration::from_millis(400));
        let _ = b.screenshot(page, &shots.join(format!("{name}.png")));
        lines.push(b.eval_in_frame(page, host, line)?);
    }
    b.viewport(page, 1280, 800, false)?;
    b.color_scheme(page, "light")?;
    s.ok(
        "a message while its computer sleeps: the chat says \"… is getting ready…\" while it really starts, and nothing of sleeping, computers or a reply not started",
        slept.body["phase"] == "asleep" && check.status == 200 && sent == true && ready && starting == "starting"
            && lines.iter().all(|l| l.as_str().is_some_and(|t| t.ends_with(" is getting ready…") && !t.contains("computer") && !t.contains("sleep"))),
        json!({ "slept": slept.body["phase"], "phase": starting, "lines": lines }),
    );
    // seen and shot: the rest of the held start passes on its clock
    super::computers::clock_on(api, &id, START_HELD_MS)?;
    let echoed = format!("[...document.querySelectorAll('.msg.agent:not(.streaming)')].some((m) => m.textContent.includes('echo:') && m.textContent.includes({}))", js(said));
    let answered = s.eventually(std::time::Duration::from_secs(120), || b.eval_in_frame(page, host, &format!("{echoed} && !document.querySelector('.msg.working')")).ok() == Some(Value::Bool(true)));
    for (width, height, mobile, scheme, name) in [(1280, 800, false, "light", "getting-ready-answered-desktop"), (1280, 800, false, "dark", "getting-ready-answered-desktop-dark"), (390, 844, true, "light", "getting-ready-answered-phone"), (390, 844, true, "dark", "getting-ready-answered-phone-dark")] {
        b.viewport(page, width, height, mobile)?;
        b.color_scheme(page, scheme)?;
        std::thread::sleep(std::time::Duration::from_millis(400));
        let _ = b.screenshot(page, &shots.join(format!("{name}.png")));
    }
    b.viewport(page, 1280, 800, false)?;
    b.color_scheme(page, "light")?;
    let awake = shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[])?.body["phase"].clone();
    s.ok("once it is up, its agent answers, and the getting-ready line is gone", answered && awake == "awake", json!({ "phase": awake }));
    Ok(())
}

/// What the person is told of their computer, and the way back to working
/// (docs/computers.md, "What its owner is told"), as they see it on
/// settings: a sleep whose save fails (the lever's) shows at once, with no
/// reload (the computer tells the page's list socket); its Restart restarts
/// it once, the restart's own save failing too, and the notice then says,
/// calmly, since when changes on it were not kept (its agent answered a
/// message after its last save); OK tells it no more, here or after a
/// reload; and settings' Restart computer asks once more, then restarts
/// it, saved.
fn computer_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let id = computers.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    let view = || shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let shown = |kind: &str| format!("document.querySelector('#computer-notices:not([hidden]) .computer-notice[data-kind={kind}]')");
    let button = |kind: &str, label: &str| notice_button(&shown(kind), label);
    // its saves fail, and its agent answers a message: work no save keeps
    // (a stop that lost nothing would tell nothing)
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let failing = super::computers::lever_with(api, &id, json!({ "op": "fail-saves", "times": 50 }))?;
    let said = "one more thing before the restart";
    let posted = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "computer-ui-work", "body": { "text": said } })), &[])?;
    let after = posted.body["record"]["seq"].as_i64().unwrap_or(0);
    let echoed = || {
        shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat?after={after}&limit=1000"), None, &[])
            .ok()
            .and_then(|r| r.body["records"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .any(|r| r["body"]["text"].as_str().is_some_and(|t| t.starts_with("echo:") && t.contains(said)))
    };
    let answered = s.eventually(std::time::Duration::from_secs(60), echoed);
    s.eventually(std::time::Duration::from_secs(15), || super::computers::lever(api, &id, "saves").is_ok_and(|r| r.body["keepalives"] == 0));
    // its owner's sleep keeps it awake, and tells them
    let r = shell(api, session, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})), &[])?;
    let generation = r.body["generation"].as_u64().unwrap_or(0);
    let warned = b.until(page, &format!("{n}?.innerText.includes(\"can't save\") && !!{r}", n = shown("unsaved"), r = button("unsaved", "Restart now")), wait);
    let said = b.eval(page, "document.getElementById('computer-notices').innerText")?;
    let _ = b.screenshot(page, &shots.join("computer-unsaved.png"));
    s.ok(
        "a sleep whose save fails is shown at once, with no reload: since when its work is unsaved, when it stops, and Restart",
        failing.status == 200 && answered && r.body["phase"] == "awake" && warned && said.as_str().is_some_and(|t| t.contains("hasn't saved for") && t.contains("If it still can't, it stops in about ")),
        &said,
    );
    // Restart, in the notice: its save fails too, so it goes back, and says so
    b.eval(page, &format!("({}.click(), true)", button("unsaved", "Restart now")))?;
    let back = b.until(page, &format!("{n}?.innerText.includes('Your computer restarted') && !!{ok}", n = shown("went_back"), ok = button("went_back", "OK")), std::time::Duration::from_secs(90));
    let v = view();
    let said = b.eval(page, "document.getElementById('computer-notices').innerText")?;
    let _ = b.screenshot(page, &shots.join("computer-went-back.png"));
    b.viewport(page, 390, 844, true)?;
    let _ = b.screenshot(page, &shots.join("computer-went-back-390.png"));
    b.viewport(page, 1280, 800, false)?;
    s.ok(
        "Restart in the notice restarts it once, back to its last save, and the notice says, calmly, since when changes on it weren't kept, that an agent answering then may carry on, and to send the message again if none does (FIN-1097), with an OK",
        back && v["generation"].as_u64() == Some(generation + 1)
            && v["restored"]["rollback"] == true
            && said.as_str().is_some_and(|t| t.contains("Changes ") && t.contains("weren't kept") && t.contains("Your chats are all here") && t.contains("it may carry on by itself") && t.contains("send your message again") && !t.contains("unexpectedly")),
        json!({ "said": said, "view": v }),
    );
    super::computers::lever_with(api, &id, json!({ "op": "fail-saves", "times": 0 }))?;
    b.eval(page, &format!("({}.click(), true)", button("went_back", "OK")))?;
    let gone = b.until(page, "document.getElementById('computer-notices').hidden", wait);
    b.reload(page)?;
    let loaded = b.until(page, "!document.getElementById('settings-page').hidden && document.getElementById('settings-page').innerText.toUpperCase().includes('COMPUTER')", wait);
    let still = b.eval(page, "document.getElementById('computer-notices').hidden")?;
    s.ok("OK: it is told no more, here or after a reload", gone && loaded && still == true && view()["notices"].as_array().is_none_or(|l| l.is_empty()), view());
    // settings' Restart computer asks once more, then restarts it, saved
    let asked = b.until(page, "!!document.querySelector('#settings-page [data-action=restart-ask]')", wait);
    b.click(page, "#settings-page [data-action=restart-ask]")?;
    let confirm = b.until(page, "!!document.querySelector('#settings-page button[data-action=restart]')", wait);
    let before = view()["generation"].as_u64().unwrap_or(0);
    b.click(page, "#settings-page button[data-action=restart]")?;
    let restarted = s.eventually(std::time::Duration::from_secs(90), || view()["generation"].as_u64() == Some(before + 1) && view()["phase"] == "awake");
    let settled = b.until(page, "!!document.querySelector('#settings-page [data-action=restart-ask]') && document.getElementById('computer-notices').hidden", wait);
    let v = view();
    s.ok(
        "settings' Restart computer asks once more, then restarts it, saved first: nothing to tell",
        asked && confirm && restarted && settled && v["restored"]["rollback"] == false && v["notices"].as_array().is_none_or(|l| l.is_empty()),
        &v,
    );
    // a stop that lost no change (2026-11-18: a tab left open overnight was
    // told as 11 hours of changes lost): a port tab opened on it since that
    // save, its page silent, no turn, then its container killed. It goes
    // back, and says where to, and that no work is lost
    s.eventually(std::time::Duration::from_secs(15), || super::computers::lever(api, &id, "saves").is_ok_and(|r| r.body["keepalives"] == 0));
    let ticket = shell(api, session, "POST", &format!("/api/computers/{id}/ports/6080/ticket"), Some(&json!({})), &[])?;
    let url = ticket.body["url"].as_str().unwrap_or("").to_string();
    let origin = url.split("/__ticket").next().unwrap_or("").to_string();
    let landed = api.call(Call { method: "GET", url, ..Call::default() })?;
    let cookie = landed.cookies().into_iter().find(|c| c.starts_with("fragment_computer=")).map(|c| c.split(';').next().unwrap_or("").to_string());
    let agent = v["agents"][0]["fragment"].as_str().unwrap_or("").to_string();
    let tab = Socket::connect(api, &format!("{origin}/p/6080/control?viewer=e2e&agent={agent}"), None, cookie.as_deref(), Some(&origin)).map(|(socket, _)| socket).and_then(|mut c| c.next().map(|_| c));
    let killed = super::computers::lever(api, &id, "kill")?;
    let told = b.until(page, &format!("{n}?.innerText.includes('Your computer restarted') && !!{ok}", n = shown("went_back"), ok = button("went_back", "OK")), std::time::Duration::from_secs(90));
    let said = b.eval(page, "document.getElementById('computer-notices').innerText")?;
    let _ = b.screenshot(page, &shots.join("computer-went-back-unchanged.png"));
    b.viewport(page, 390, 844, true)?;
    let _ = b.screenshot(page, &shots.join("computer-went-back-unchanged-390.png"));
    b.viewport(page, 1280, 800, false)?;
    s.ok(
        "a crash with only a port tab opened since its save (its page silent, no turn): the notice says where it went back to, and that its agents' work and chats are all here, no loss",
        tab.is_ok() && killed.status == 200 && told && said.as_str().is_some_and(|t| t.contains("It went back to its save from") && t.contains("Your agents' work and chats are all here.") && !t.contains("weren't kept")),
        json!({ "said": said, "view": view(), "tab": tab.as_ref().err().map(|e| format!("{e:#}")) }),
    );
    drop(tab);
    b.eval(page, &format!("({}.click(), true)", button("went_back", "OK")))?;
    let seen = b.until(page, "document.getElementById('computer-notices').hidden", wait);
    s.ok("OK: told no more", seen && view()["notices"].as_array().is_none_or(|l| l.is_empty()), view());
    Ok(())
}

/// Its disk filling, as its owner sees it (docs/computers.md,
/// `disk_filling` and "Room to restore"; Paul, 2026-11-18: "ask your agent
/// to move big files to storage"): a read of 20 GB with 9 GB free (its
/// files stored compressed) whose /data restores to 14.2 GB, which leaves
/// 2.4 GB of room beside the image and a restore's floor, kept as a read
/// after a save is (the `disk` lever: a test fleet's computers share their
/// host's disk, which never fills), is told over settings in those words,
/// the room and never what is free, at 1280 and 390 px; a read with room
/// again tells it no more. Starts and ends with nothing told.
fn disk_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let id = computers.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    let shown = "document.querySelector('#computer-notices:not([hidden]) .computer-notice[data-kind=disk_filling]')";
    // its words, over settings once they have loaded (what the shots show)
    let words = format!("{shown}?.checkVisibility() && {shown}.innerText.includes('Your computer is almost full (2.4 GB left)') && {shown}.innerText.includes('Ask your agent to move big files to storage.') && [...document.querySelectorAll('#settings-page h2')].some((h) => h.textContent === 'Computer')");
    let filling = super::computers::lever_with(api, &id, json!({ "op": "disk", "total": 20_000_002_048u64, "free": 9_000_000_000u64, "data": 14_200_000_000u64 }))?;
    // its update waits for room while it is told filling (docs/computers.md,
    // "An image's share of the disk"; Codex on #1422)
    let view = || shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let waits = view()["roomFirst"] == true;
    b.viewport(page, 1280, 800, false)?;
    b.reload(page)?;
    let told = b.until(page, &words, wait);
    let said = b.eval(page, "document.getElementById('computer-notices').innerText")?;
    for scheme in ["dark", "light"] {
        b.color_scheme(page, scheme)?;
        let _ = b.screenshot(page, &shots.join(format!("computer-disk-1280-{scheme}.png")));
    }
    b.viewport(page, 390, 844, true)?;
    b.reload(page)?;
    let phone = b.until(page, &words, wait);
    let fits = b.eval(page, &format!("{shown}.getBoundingClientRect().right <= innerWidth + 1"))?;
    for scheme in ["dark", "light"] {
        b.color_scheme(page, scheme)?;
        let _ = b.screenshot(page, &shots.join(format!("computer-disk-390-{scheme}.png")));
    }
    // as the lane left it
    b.color_scheme(page, "dark")?;
    b.viewport(page, 1280, 900, false)?;
    s.ok(
        "a disk filling is told over settings, in Paul's words: the room left, and to ask its agent to move big files to storage; on a desktop and on a phone (390 px), on screen; its update waits for room",
        filling.status == 200 && filling.body["kept"] == true && told && phone && fits == true && waits,
        json!({ "said": said, "lever": filling.body, "roomFirst": waits }),
    );
    let room = super::computers::lever_with(api, &id, json!({ "op": "disk", "total": 20_000_002_048u64, "free": 15_000_000_000u64, "data": 3_000_000_000u64 }))?;
    b.reload(page)?;
    let gone = b.until(page, "!document.querySelector('#computer-notices .computer-notice[data-kind=disk_filling]')", wait);
    let free = view().get("roomFirst").is_none();
    s.ok("a read with room again tells it no more, and its update waits no more", room.status == 200 && gone && free, json!({ "lever": room.body, "roomFirst": !free }));
    Ok(())
}

/// Settings → Computer → Storage, as its owner sees it (docs/computers.md,
/// "Room to restore"; Paul, 2026-11-20: an iPhone-style view in plain
/// categories): its agent leaves three real files on its computer (the
/// stub's `fill-data`: a 48 MiB download, 16 MiB of browser data, a 12 MiB
/// cache), its awake save after that work reads what takes its disk, and
/// Storage shows them by kind, the biggest files by name, and the room
/// left; its disk's size a computer's (the `disk` lever, its /data as that
/// read found it: a test fleet's computers share their host's disk), at
/// 1280 and 390 px, light and dark, within the phone's width. Starts and
/// ends on settings.
fn storage_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let id = computers.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    let view = || shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let files = [("work/e2e/downloads/talk.mp4", 48), ("work/e2e/browser-profile/cache.bin", 16), ("work/e2e/home/.cache/pip/wheel.whl", 12)];
    let mut posted = Vec::new();
    let mut said_at = 0;
    for (n, (path, mib)) in files.iter().enumerate() {
        let r = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": format!("storage-fill-{n}"), "body": { "text": format!("fill-data {path} {mib}") } })), &[])?;
        said_at = r.body["record"]["at"].as_i64().unwrap_or(i64::MAX).max(said_at);
        posted.push(r.status);
    }
    let filled = || {
        shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat?limit=1000"), None, &[])
            .ok()
            .and_then(|r| r.body["records"].as_array().cloned())
            .unwrap_or_default()
            .iter()
            .filter(|r| r["body"]["text"].as_str().is_some_and(|t| t.starts_with("filled work/e2e/")))
            .count()
            == files.len()
    };
    let made = s.eventually(std::time::Duration::from_secs(60), filled);
    // its work over, it saves awake, a settle after (driven: one it could
    // not drive is waited out below), and reads what takes its disk
    if made {
        super::computers::drive_settle(s, api, &id, said_at)?;
    }
    let listed = |v: &Value| files.iter().all(|(path, mib)| v["sizes"]["files"].as_array().is_some_and(|l| l.iter().any(|f| f["path"] == *path && f["bytes"].as_u64() == Some(mib * 1024 * 1024))));
    let read = made && s.eventually(std::time::Duration::from_secs(180), || listed(&view()));
    let sizes = view()["sizes"].clone();
    // its disk a computer's: 20 GB with 15 GB free, its /data as read
    let sized = super::computers::lever_with(api, &id, json!({ "op": "disk", "total": 20_000_002_048u64, "free": 15_000_000_000u64 }))?;
    let block = "document.querySelector('#settings-page [data-storage]')";
    let drawn = format!(
        "!!{block}?.checkVisibility() && ['downloads', 'browser', 'caches'].every((k) => {block}.querySelector(`[data-kind=${{k}}]`)) && ['talk.mp4', 'cache.bin', 'wheel.whl'].every((n) => [...{block}.querySelectorAll('.storage-file-name')].some((e) => e.textContent === n)) && /left$/.test({block}.querySelector('.storage-left').textContent)"
    );
    let at = |w: u32, h: u32, mobile: bool, b: &mut Browser| -> Result<(bool, Value)> {
        b.viewport(page, w, h, mobile)?;
        b.reload(page)?;
        let ok = b.until(page, &drawn, wait);
        b.eval(page, &format!("({block}?.scrollIntoView({{ block: 'center' }}), true)"))?;
        let fits = b.eval(page, &format!("({{ right: {block}?.getBoundingClientRect().right <= innerWidth + 1, wide: document.scrollingElement.scrollWidth <= innerWidth + 1 }})"))?;
        for scheme in ["dark", "light"] {
            b.color_scheme(page, scheme)?;
            let _ = b.screenshot(page, &shots.join(format!("computer-storage-{w}-{scheme}.png")));
        }
        Ok((ok, fits))
    };
    let (desk, _) = at(1280, 900, false, b)?;
    let (phone, fits) = at(390, 844, true, b)?;
    let said = b.eval(page, &format!("{block}?.innerText"))?;
    // the room it shows is its view's, as its notices say a size (Codex on #1428)
    let room = view()["disk"]["room"].as_u64();
    let left = b.eval(page, &format!("{block}?.querySelector('.storage-left')?.textContent"))?;
    let room_said = room.is_some_and(|r| r >= 1_000_000_000 && left.as_str() == Some(&format!("{} left", storage_size(r))));
    s.ok(
        "Storage shows what takes its disk by kind (downloads, browser data, caches), its biggest files by name, and the room left, from its awake save's read; on a desktop and on a phone (390 px), within its width",
        made && posted.iter().all(|st| *st == 200) && read && sized.status == 200 && desk && phone && fits["right"] == true && fits["wide"] == true && room_said,
        json!({ "said": said, "posted": posted, "sizes": sizes, "fits": fits, "room": room, "left": left }),
    );
    // what it keeps in the bucket (its daily count, FIN-783): its Storage's
    // line, as its owner sees it, at 1280 and 390 px, light and dark; then
    // less again. No notice, however much (Paul, 2026-12-02)
    let kept_set = super::computers::lever_with(api, &id, json!({ "op": "stored-disk", "data": 45_200_000_000u64 }))?;
    let kept_text = view()["kept"]["text"].as_str().unwrap_or("").to_string();
    let kept_line = format!("{block}?.querySelector('.storage-kept')?.textContent === {}", json!(format!("Kept: {kept_text}")));
    let mut kept_shown = vec![];
    for (w, h, mobile) in [(1280, 900, false), (390, 844, true)] {
        b.viewport(page, w, h, mobile)?;
        b.reload(page)?;
        kept_shown.push(b.until(page, &kept_line, wait));
        for scheme in ["dark", "light"] {
            b.color_scheme(page, scheme)?;
            b.eval(page, &format!("({block}?.querySelector('.storage-kept')?.scrollIntoView({{ block: 'center' }}), true)"))?;
            let _ = b.screenshot(page, &shots.join(format!("computer-storage-kept-{w}-{scheme}.png")));
        }
    }
    let kept_reset = super::computers::lever_with(api, &id, json!({ "op": "stored-disk", "data": 0 }))?;
    // keeping less: its line as its view says it now ("nothing yet" when
    // nothing is kept)
    let kept_after = view()["kept"]["text"].as_str().unwrap_or("").to_string();
    b.reload(page)?;
    let quiet = b.until(page, &format!("{block}?.querySelector('.storage-kept')?.textContent === {}", json!(format!("Kept: {kept_after}"))), wait);
    s.ok(
        "Storage says what its computer keeps in the bucket and a month of it, on a desktop and a phone, light and dark; keeping less, it says so",
        kept_set.status == 200 && kept_text.ends_with(" a month") && kept_shown.iter().all(|k| *k) && kept_reset.status == 200 && quiet,
        json!({ "kept": kept_text, "shown": kept_shown, "reset": kept_reset.status, "after": kept_after, "quiet": quiet }),
    );
    // no room left (free below a restore's floor): Full, in red; room again after
    let full = super::computers::lever_with(api, &id, json!({ "op": "disk", "total": 20_000_002_048u64, "free": 200_000_000u64 }))?;
    b.reload(page)?;
    let shows_full = b.until(page, &format!("{block}?.querySelector('.storage-left.storage-low')?.textContent === 'Full'"), wait);
    // its view says none while it shows Full (Codex on #1428)
    let none = view()["disk"]["room"].clone();
    let again = super::computers::lever_with(api, &id, json!({ "op": "disk", "total": 20_000_002_048u64, "free": 15_000_000_000u64 }))?;
    b.reload(page)?;
    let roomy = b.until(page, &format!("/ left$/.test({block}?.querySelector('.storage-left:not(.storage-low)')?.textContent)"), wait);
    s.ok(
        "Storage with no room left says Full, in red, and the room again once a read finds it",
        full.status == 200 && none == 0 && shows_full && again.status == 200 && roomy,
        json!({ "full": full.body, "room": none, "again": again.body }),
    );
    // Delete, on the phone: asked once, then the platform removes the file
    // in its container, and Storage reads it again without it
    let wheel = "work/e2e/home/.cache/pip/wheel.whl";
    let row = format!("{block}?.querySelector('.storage-file[data-path=\"{wheel}\"]')");
    // on screen for its shots (the Full step's reloads left the page at its top)
    b.until(page, &format!("!!{row}"), wait);
    b.eval(page, &format!("({row}?.scrollIntoView({{ block: 'center' }}), true)"))?;
    b.eval(page, &format!("({row}?.querySelector('[data-action=storage-delete]')?.click(), true)"))?;
    let asked = b.until(page, &format!("!!{row}?.querySelector('[data-action=storage-delete-sure]')?.checkVisibility() && !{row}.querySelector('[data-action=storage-delete]')"), wait);
    for scheme in ["dark", "light"] {
        b.color_scheme(page, scheme)?;
        let _ = b.screenshot(page, &shots.join(format!("computer-storage-delete-390-{scheme}.png")));
    }
    b.eval(page, &format!("({row}?.querySelector('[data-action=storage-delete-sure]')?.click(), true)"))?;
    let gone_drawn = b.until(page, &format!("!!{block} && !{row}"), std::time::Duration::from_secs(60));
    let after = view();
    let gone = !after["sizes"]["files"].as_array().is_some_and(|l| l.iter().any(|f| f["path"] == wheel));
    let kept = ["work/e2e/downloads/talk.mp4", "work/e2e/browser-profile/cache.bin"].iter().all(|p| after["sizes"]["files"].as_array().is_some_and(|l| l.iter().any(|f| f["path"] == *p)));
    // a folder, and a path outside its work, are refused, touching nothing
    let folder = shell(api, session, "POST", &format!("/api/computers/{id}/files/delete"), Some(&json!({ "path": "work/e2e/downloads" })), &[])?;
    let outside = shell(api, session, "POST", &format!("/api/computers/{id}/files/delete"), Some(&json!({ "path": "../etc/passwd" })), &[])?;
    let climbed = shell(api, session, "POST", &format!("/api/computers/{id}/files/delete"), Some(&json!({ "path": "work/../bridge/state.json" })), &[])?;
    b.color_scheme(page, "dark")?;
    b.viewport(page, 1280, 900, false)?;
    s.ok(
        "Delete asks once, then the platform removes that file in its container (no agent asked), and Storage reads its disk again without it; a folder, and a path outside its work, are refused",
        asked && gone_drawn && gone && kept && folder.status == 404 && outside.status == 400 && climbed.status == 400,
        json!({ "files": after["sizes"]["files"], "folder": [folder.status, &folder.body], "outside": [outside.status, &outside.body], "climbed": climbed.status }),
    );
    Ok(())
}

/// A size as Storage and its notices say it (cell/shell/computer.js
/// `storageSize`, fragment_core's notice size): GB to a tenth, rounded.
fn storage_size(n: u64) -> String {
    let tenths = (n + 50_000_000) / 100_000_000;
    format!("{}.{} GB", tenths / 10, tenths % 10)
}

/// An update, as the person sees it (docs/computers.md, "What its owner is
/// told"; Paul, 2026-10-09: "new update, click to restart"): their computer
/// awake, between turns, on another image than its next start runs (a pin
/// here, which is what a deploy that changed its image is to it) is shown
/// at once, with no reload, over settings, with Restart and Later; settings
/// says the version it runs and the latest. Restart takes it, and nothing
/// more is told; Later puts a version off, here and after a reload, while
/// settings still says the latest.
fn update_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let id = computers.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    let view = || shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let shown = "document.querySelector('#computer-notices:not([hidden]) .computer-notice[data-kind=update]')";
    let settings_text = |b: &mut Browser| b.eval(page, "document.getElementById('settings-page').innerText").ok().and_then(|t| t.as_str().map(str::to_string)).unwrap_or_default();
    let idle = |s: &Suite| s.eventually(std::time::Duration::from_secs(15), || super::computers::lever(api, &id, "saves").is_ok_and(|r| r.body["keepalives"] == 0));
    // settings' Computer section, in view for its screenshot
    let to_computer = "([...document.querySelectorAll('#settings-page h2')].find((h) => h.textContent === 'Computer')?.scrollIntoView({ block: 'start' }), true)";
    let first = view();
    let running = first["version"].as_str().unwrap_or("").to_string();
    idle(s);
    let r = shell(api, session, "PUT", &format!("/api/computers/{id}/image"), Some(&json!({ "image": "stub-next" })), &[])?;
    let latest = r.body["latest"].as_str().unwrap_or("").to_string();
    let (restart, later) = (notice_button(shown, "Restart"), notice_button(shown, "Later"));
    let told = b.until(page, &format!("{shown}?.innerText.includes('An update is ready for your computer') && !!{restart} && !!{later}"), wait);
    let said = b.eval(page, "document.getElementById('computer-notices').innerText")?;
    let _ = b.screenshot(page, &shots.join("computer-update.png"));
    s.ok(
        "an update is shown at once, with no reload: an update is ready, Restart (chats and work kept, no time promised; or by itself at its next sleep), and Later",
        r.status == 200 && told && !running.is_empty() && latest != running && said.as_str().is_some_and(|t| t.contains("Restart to get it; your chats and work are kept") && !t.contains("minute") && t.contains("the next time your computer sleeps")),
        json!({ "said": said, "view": r.body }),
    );
    // a read of it failing meanwhile (#437): what the last one said stays
    refresh_failed_ui(s, api, b, page, session, first["agents"][0]["fragment"].as_str().unwrap_or(""), shots)?;
    deploying_read_ui(s, api, b, page, session, first["agents"][0]["fragment"].as_str().unwrap_or(""))?;
    deploying_start_ui(s, api, b)?;
    // settings, read again, says the version it runs and the latest
    b.reload(page)?;
    let versions = b.until(page, "document.getElementById('settings-page').innerText.includes('Latest version')", wait);
    let text = settings_text(b);
    b.eval(page, to_computer)?;
    let _ = b.screenshot(page, &shots.join("settings-update.png"));
    s.ok("settings says the version it runs, and the latest, ready", versions && text.contains(&running) && text.contains(&latest), &text[..text.len().min(800)]);
    // Restart, in the notice, its ask refused (injected at fetch, as a
    // ledger at zero credit answers): said plainly where its buttons were,
    // with Try again, in the band and in settings
    b.eval(page, FAIL_RESTART)?;
    b.eval(page, &format!("({restart}.click(), true)"))?;
    let failed = b.until(page, &format!("{RESTART_ROW}?.innerText.includes(\"Your computer didn't restart\") && {RESTART_ROW}.innerText.includes('the credit is used up') && {RESTART_ROW}.querySelector('button[data-action=restart]')?.textContent === 'Try again'"), wait);
    let in_settings = b.eval(page, "({ said: document.querySelector('#settings-page .form-error')?.textContent ?? null, button: document.querySelector('#settings-page [data-action=restart-ask]')?.textContent ?? null, update: !!document.querySelector('.computer-notice[data-kind=update]'), status: !!document.querySelector('.restart-status') })")?;
    let _ = b.screenshot(page, &shots.join("computer-restart-failed.png"));
    s.ok(
        "a restart whose ask fails says so plainly where its buttons were, with Try again, in the band and in settings: nothing left saying Restarting",
        failed && in_settings["said"].as_str().is_some_and(|t| t.contains("It didn't restart") && t.contains("the credit is used up")) && in_settings["button"] == "Try again" && in_settings["update"] == false && in_settings["status"] == false,
        json!({ "band": b.eval(page, "document.getElementById('computer-notices').innerText")?, "settings": in_settings }),
    );
    // Try again, the ask let through, its start held (the lever's
    // alive-check: its guest frozen, never heard, then started again; its
    // save is the stub's second or so, said when a read catches it, and no
    // lever holds it without failing it, which would leave its note for
    // the checks after): the band shows the step the computer reports
    // where its buttons were, and settings too, never a stuck Restarting;
    // a calm line once it has run 30 s; then, awake on the new start, the
    // notice goes by itself, with no reload
    let hold = std::time::Duration::from_secs(40);
    idle(s);
    let held = super::computers::lever_with(api, &id, json!({ "op": "alive-check", "ms": hold.as_millis() as u64, "freeze": true }))?;
    let before = view()["generation"].as_u64().unwrap_or(0);
    b.eval(page, RESTART_STEPS)?;
    b.eval(page, &format!("(window.__restartFails = false, {RESTART_ROW}.querySelector('button[data-action=restart]').click(), window.__restartAt = Date.now(), true)"))?;
    let starting = b.until(
        page,
        &format!("{RESTART_ROW}?.querySelector('.restart-status')?.textContent === 'Starting…' && document.querySelector('#settings-page .restart-status')?.textContent === 'Starting…' && !document.querySelector('#settings-page [data-action=restart-ask]') && document.getElementById('settings-page').innerText.includes('Starting')"),
        hold,
    );
    let _ = b.screenshot(page, &shots.join("computer-restart-starting.png"));
    // its progress reads failing (injected at fetch, as a blip's): said as
    // the read's failure, never the restart's, with Check again (Codex on
    // #1053: it said Starting… over them); let through, Check again goes on
    // following. That nothing is read until it is pressed is the
    // follower's own tests' (cell/shell-tests/restart-follow.test.mjs), on a
    // fake clock rather than a wait here
    b.eval(page, "(window.__restartReads = 0, window.__failRestartReads = true)")?;
    let unread = b.until(
        page,
        &format!("{RESTART_ROW}?.innerText.includes(\"Couldn't check on the restart\") && !!{RESTART_ROW}.querySelector('button[data-action=restart-read]') && !!document.querySelector('#settings-page [data-action=restart-read]') && !{RESTART_ROW}.innerText.includes(\"didn't restart\") && !document.querySelector('.restart-status')"),
        wait,
    );
    let _ = b.screenshot(page, &shots.join("computer-restart-unread.png"));
    b.eval(page, &format!("(window.__failRestartReads = false, {RESTART_ROW}.querySelector('button[data-action=restart-read]').click(), true)"))?;
    let again = b.until(page, &format!("{RESTART_ROW}?.querySelector('.restart-status')?.textContent === 'Starting…'"), wait);
    s.ok(
        "its progress reads failing are said as such, with Check again, never as a restart that failed; pressed, it follows again",
        unread && again,
        json!({ "reads": b.eval(page, "window.__restartReads")?, "band": b.eval(page, "document.getElementById('computer-notices').innerText")? }),
    );
    // the page's clock held at 30 s from the press, its start still held:
    // a line that came any later would never show
    b.eval(page, "(() => { const now = Date.now; Date.now = () => window.__restartAt + 30_000; window.__restoreNow = () => { Date.now = now; }; return true; })()")?;
    let slow = b.until(page, &format!("{RESTART_ROW}?.innerText.includes('A big restore can take a few minutes.') && {RESTART_ROW}.querySelector('.restart-status')?.textContent === 'Starting…'"), hold);
    let _ = b.screenshot(page, &shots.join("computer-restart-slow.png"));
    b.eval(page, "(window.__restoreNow(), true)")?;
    let steps = b.eval(page, "window.__restartSaid")?;
    let said: Vec<String> = strings(&steps);
    let known = said.iter().all(|t| ["Restarting…", "Saving…", "Starting…", "Starting again…"].contains(&t.as_str()));
    let ordered = said.iter().position(|t| t == "Saving…").is_none_or(|saving| said.iter().position(|t| t == "Starting…").is_some_and(|starting| saving < starting));
    // settings' State: a restart's save is Saving, never Going to sleep (Paul on #1053)
    let states: Vec<String> = strings(&b.eval(page, "window.__stateSaid")?);
    let state_said = !states.iter().any(|t| t == "Going to sleep") && (!said.iter().any(|t| t == "Saving…") || states.iter().any(|t| t == "Saving")) && states.iter().any(|t| t == "Starting");
    s.ok(
        "Restart shows its progress where its buttons were, as the computer reports it (saving, then starting), in the band and in settings (its state too, Saving while it saves, never Going to sleep); past 30 s a calm line that a big restore can take a few minutes",
        held.status == 200 && starting && slow && known && ordered && state_said && said.iter().any(|t| t == "Starting…"),
        json!({ "steps": said, "states": states, "band": b.eval(page, "document.getElementById('computer-notices').innerText")? }),
    );
    // seen and shot: the rest of the hold passes on the computer's clock
    super::computers::clock_on(api, &id, hold.as_millis() as i64)?;
    let restarted = s.eventually(hold + std::time::Duration::from_secs(90), || {
        let v = view();
        v["phase"] == "awake" && v["version"] == latest.as_str() && v["generation"].as_u64().is_some_and(|g| g > before)
    });
    let settled = b.until(page, "document.getElementById('computer-notices').hidden && !!document.querySelector('#settings-page [data-action=restart-ask]') && !document.getElementById('settings-page').innerText.includes('Latest version')", wait);
    let stuck = b.eval(page, "document.body.innerText.includes('Restarting') || !!document.querySelector('.restart-status')")?;
    let v = view();
    s.ok(
        "Restart in the notice takes it: awake on the new start, the notice goes by itself, with no reload; it runs the latest, nothing more is told, and nothing says Restarting",
        restarted && settled && stuck == false && v["latest"] == latest.as_str() && v["notices"].as_array().is_none_or(|l| l.is_empty()),
        &v,
    );
    // pinned back, another version is ready; Later puts it off, here and after a reload
    idle(s);
    shell(api, session, "PUT", &format!("/api/computers/{id}/image"), Some(&json!({ "image": "stub" })), &[])?;
    let again = b.until(page, &format!("!!{later}"), wait);
    b.eval(page, &format!("({later}.click(), true)"))?;
    let hidden = b.until(page, "document.getElementById('computer-notices').hidden", wait);
    b.reload(page)?;
    let loaded = b.until(page, "!document.getElementById('settings-page').hidden && document.getElementById('settings-page').innerText.includes('Latest version')", wait);
    let still = b.eval(page, "document.getElementById('computer-notices').hidden")?;
    b.eval(page, to_computer)?;
    let _ = b.screenshot(page, &shots.join("settings-update-later.png"));
    let v = view();
    s.ok(
        "Later: that version is told no more, here or after a reload, and settings still says the latest",
        again && hidden && loaded && still == true && v["notices"].as_array().is_none_or(|l| l.is_empty()) && v["latest"] == running.as_str() && v["version"] == latest.as_str(),
        &v,
    );
    Ok(())
}

/// The button labelled `label` among the actions of the notice row `row`
/// (a JS expression), or undefined (computer.js: every notice's actions
/// are drawn the same way, so a test finds one by its words).
fn notice_button(row: &str, label: &str) -> String {
    format!("[...({row})?.querySelectorAll('.notice-actions button') ?? []].find((x) => x.textContent === {label:?})")
}

/// The band's row of a restart the person asked for (computer.js), or null.
const RESTART_ROW: &str = "document.querySelector('#computer-notices:not([hidden]) .computer-notice[data-kind=restart]')";
/// The page's restarts refused as a ledger at zero credit refuses one (402,
/// its words), while `window.__restartFails` (from here on, `true`); and
/// its reads of its computer's view (a restart's progress) failing as a
/// blip's do while `window.__failRestartReads`, each counted
/// (`__restartReads`).
const FAIL_RESTART: &str = "(() => { if (window.__restartFails !== undefined) return (window.__restartFails = true); const real = window.fetch.bind(window); window.__restartFails = true; \
    window.fetch = async (url, o) => { if (window.__restartFails && o?.method === 'POST' && /^\\/api\\/computers\\/[^/]+\\/restart$/.test(url)) \
      return new Response(JSON.stringify({ error: 'payment_required', message: 'agents are stopped: the credit is used up; adding credit starts them again' }), { status: 402, headers: { 'content-type': 'application/json' } }); \
      if ((o?.method ?? 'GET') === 'GET' && /^\\/api\\/computers\\/[^/]+$/.test(url)) { window.__restartReads = (window.__restartReads ?? 0) + 1; if (window.__failRestartReads) throw new TypeError('Failed to fetch'); } \
      return real(url, o); }; return true; })()";
/// Each step a restart's status says (`.restart-status`, the band's and
/// settings'), in order, a step said again in a row once:
/// `window.__restartSaid`; and so settings' State: `window.__stateSaid`.
const RESTART_STEPS: &str = "(() => { window.__restartSaid = []; window.__stateSaid = []; const note = () => { for (const s of document.querySelectorAll('.restart-status')) { const t = s.textContent; if (window.__restartSaid.at(-1) !== t) window.__restartSaid.push(t); } \
    const st = [...document.querySelectorAll('#settings-page .settings-line')].find((l) => l.querySelector('.settings-key')?.textContent === 'State')?.querySelector('.settings-value')?.textContent; \
    if (st && window.__stateSaid.at(-1) !== st) window.__stateSaid.push(st); }; \
    new MutationObserver(note).observe(document, { subtree: true, childList: true, characterData: true }); return true; })()";

/// The shell's page with its reads of its person's computer (`GET
/// /api/computers`) failing as a blip's do (counted: `__computerReads`):
/// every one while `window.__failComputers` is `true` (its default), or
/// as many as it counts. With `__holdMakes` set before it, a first run's
/// makes (`POST /api/fragments`, `POST /api/computers`) are held for good
/// (counted: `__makes`), so nothing is made, and so is a wake, unless
/// `REFUSE_MAKES` answers the ones held with the platform's refusal; with
/// `__holdMembers`, its read of a chat's members waits for
/// `__membersHeld()`, then answers none. Whether it ever said "Making your
/// agent…" (`__makingSaid`), and at which read (`__makingAt`). Its top
/// window's alone.
const FAIL_COMPUTERS: &str = "(() => { if (window !== window.top || window.__computerReads !== undefined) return true; \
    const real = window.fetch.bind(window); Object.assign(window, { __failComputers: window.__failComputers ?? true, __computerReads: 0, __makes: 0, __makingSaid: false }); \
    window.fetch = async (url, o) => { \
      if (url === '/api/computers' && o?.method === 'GET') { window.__computerReads++; const fail = window.__failComputers; \
        if (typeof fail === 'number') window.__failComputers = Math.max(0, fail - 1); \
        if (fail) throw new TypeError('Failed to fetch'); } \
      if (window.__holdMembers && o?.method === 'GET' && /^\\/api\\/f\\/[^/]+\\/members$/.test(url)) { await new Promise((r) => { window.__membersHeld = r; }); window.__membersHeld = null; \
        return new Response('{\"members\":[]}', { status: 200, headers: { 'content-type': 'application/json' } }); } \
      if (window.__holdMakes && o?.method === 'POST' && (url === '/api/fragments' || url.startsWith('/api/computers'))) { if (!url.endsWith('/wake')) window.__makes++; \
        const refused = await new Promise((r) => { (window.__heldMakes = window.__heldMakes || []).push(r); }); \
        return new Response(JSON.stringify({ error: 'e2e', message: refused }), { status: 500, headers: { 'content-type': 'application/json' } }); } \
      return real(url, o); }; \
    new MutationObserver(() => { if (!window.__makingSaid && document.getElementById('notice')?.textContent.includes('Making your agent')) Object.assign(window, { __makingSaid: true, __makingAt: window.__computerReads }); }) \
      .observe(document, { subtree: true, childList: true, characterData: true }); \
    return true; })()";
/// The page's first read of their seat fails, as a lost connection does
/// (`__seatFailed`); every other read answers.
const SEAT_FAILS_ONCE: &str = "(() => { if (window !== window.top || window.__seatFailed !== undefined) return true; \
    const real = window.fetch.bind(window); window.__seatFailed = false; \
    window.fetch = async (url, o) => { if (url === '/api/seat' && (o?.method ?? 'GET') === 'GET' && !window.__seatFailed) { window.__seatFailed = true; throw new TypeError('Failed to fetch'); } \
      return real(url, o); }; \
    return true; })()";
/// Every make `FAIL_COMPUTERS` holds answered with the platform's refusal.
const REFUSE_MAKES: &str = "((window.__heldMakes || []).splice(0).forEach((r) => r('refused for the e2e')), true)";
/// The sidebar's empty row offers "Set up your agent", a page at home.
const SIDEBAR_OFFER: &str = "[...document.querySelectorAll('#chats .empty-row a.first-agent-offer')].some((a) => a.textContent === 'Set up your agent' && new URL(a.href).pathname === '/')";
/// Settings' Agents says "None yet." and offers "Set up your agent", a page at home.
const AGENTS_OFFER: &str = "(() => { const s = [...document.querySelectorAll('#settings-page h2')].find((h) => h.textContent === 'Agents')?.parentElement; \
    return !!s && s.innerText.includes('None yet.') && [...s.querySelectorAll('a.agent-add-open')].some((a) => a.textContent === 'Set up your agent' && new URL(a.href).pathname === '/'); })()";
/// The band's line for a read of the computer that failed, its Try again ready.
const REFRESH_LINE: &str = "(() => { const r = document.querySelector('#computer-notices:not([hidden]) .computer-notice[data-kind=refresh]'); \
    return !!r && r.innerText.includes(\"Couldn't refresh your computer\") && !!r.querySelector('button[data-action=refresh]:enabled'); })()";
/// The middle column says it couldn't check for their agent, with Try again.
const UNCHECKED: &str = "(() => { const n = document.getElementById('notice'); \
    return !n.hidden && n.innerText.includes(\"Couldn't check for your agent\") && !!n.querySelector('button.primary'); })()";
/// The band says nothing of a failed read.
const NO_REFRESH_LINE: &str = "!document.querySelector('#computer-notices .computer-notice[data-kind=refresh]')";
/// The sidebar's Settings pressed, as its own click: a page just opened
/// and resized from the browser's own window may still be moving its
/// sidebar, and a press read from where the button was can miss it (run
/// 39689501852: Settings never opened). What these checks press it for is
/// the move to Settings, not where the button sits.
const TO_SETTINGS: &str = "(document.getElementById('settings').click(), true)";
/// Try again pressed, the computer's reads let through.
const READ_AGAIN: &str = "(window.__failComputers = false, document.querySelector('#computer-notices [data-action=refresh]')?.click(), true)";
/// What the page made and said, under `FAIL_COMPUTERS`.
const MADE: &str = "({ path: location.pathname, notice: document.getElementById('notice').hidden ? null : document.getElementById('notice').innerText, band: document.getElementById('computer-notices').innerText, \
    makingSaid: window.__makingSaid, makingAt: window.__makingAt ?? null, makes: window.__makes, reads: window.__computerReads })";
/// Settings' Computer section, as shown (null before it is).
const COMPUTER_SECTION: &str = "[...document.querySelectorAll('#settings-page h2')].find((h) => h.textContent === 'Computer')?.parentElement.innerText ?? null";

/// The shell at `path` under `FAIL_COMPUTERS` from its first document,
/// its first run's makes held, after `before` (a script setting it).
fn open_failing(b: &mut Browser, api: &Api, path: &str, before: &str) -> Result<Page> {
    let page = b.open_with_script(&format!("{}{path}", api.base), &format!("window.__holdMakes = true; {before} {FAIL_COMPUTERS}"))?;
    b.viewport(&page, 1280, 800, false)?;
    Ok(page)
}

/// What the shell offers of their agent: what its hero's menu offers (none
/// without a hero), then, with a chat open, what its ⋯ offers (each opened
/// and closed again).
fn agent_menu(b: &mut Browser, page: &Page) -> Result<Vec<String>> {
    let mut offered = if b.eval(page, "!!document.querySelector('#chats .agent-hero')")? == true { hero_menu(b, page, "#chats .agent-hero")? } else { vec![] };
    if b.eval(page, "!document.getElementById('chat-options').hidden")? == true {
        b.click(page, "#chat-options")?;
        b.until(page, "!document.getElementById('menu').hidden", std::time::Duration::from_secs(5));
        offered.extend(strings(&b.eval(page, "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)")?));
        b.press(page, "Escape", false)?;
    }
    Ok(offered)
}

/// Whether the shell knows the agent (its identity, from the computer's
/// view): its hero's menu offers a new chat with it, and its screen.
fn knows_agent(menu: &[String]) -> bool {
    menu.iter().any(|m| m == "New chat") && menu.iter().any(|m| m.ends_with("screen"))
}

/// A read of the computer that fails, the shell open (#437: a blip or a
/// 5xx was taken for "no computer", and its notices and agents went). A
/// change their list's socket tells the page (an archive that changes
/// nothing) has it read again, and its read of the computer fails: the
/// band keeps the update it told and adds "Couldn't refresh your computer"
/// with Try again, and the shell still knows their agent. Try again, the
/// reads let through: the line goes, the update stays.
fn refresh_failed_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, fragment: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let update = format!("!!{}", notice_button("document.querySelector('#computer-notices:not([hidden]) .computer-notice[data-kind=update]')", "Restart"));
    b.eval(page, FAIL_COMPUTERS)?;
    let r = shell(api, session, "PUT", &format!("/api/fragments/{fragment}/archived"), Some(&json!({ "archived": false })), &[])?;
    let failed = b.until(page, &format!("window.__computerReads > 0 && {REFRESH_LINE} && {update}"), wait);
    let said = b.eval(page, "document.getElementById('computer-notices').innerText")?;
    let menu = agent_menu(b, page)?;
    let _ = b.screenshot(page, &shots.join("computer-refresh-failed.png"));
    s.ok(
        "a read of the computer that fails is not \"no computer\": the update it told stays, with \"Couldn't refresh your computer\" and Try again, and their agent's hero still offers a new chat with it and its screen",
        r.status == 200 && failed && knows_agent(&menu),
        json!({ "said": said, "menu": menu, "reads": b.eval(page, "window.__computerReads")? }),
    );
    b.eval(page, READ_AGAIN)?;
    let back = b.until(page, &format!("{NO_REFRESH_LINE} && {update}"), wait);
    s.ok("Try again reads it again: the line goes, the update stays", back, b.eval(page, "document.getElementById('computer-notices').innerText")?);
    Ok(())
}

/// Release mismatches use the real read/error path, with the response injected
/// at fetch like FAIL_COMPUTERS. No server-only deployment lever is needed.
fn deploying_read_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, fragment: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let updating = "!!document.querySelector('#computer-notices .computer-notice[data-kind=deploying]')";
    b.eval(page, r#"(() => {
        const real = window.fetch.bind(window);
        window.__deployPath = null; window.__deployReads = 0; window.__deployError = 'deploying';
        window.fetch = (url, o) => {
            if (url === window.__deployPath && o?.method === 'GET') {
                window.__deployReads++;
                return Promise.resolve(new Response(JSON.stringify({ error: window.__deployError }), { status: 503, headers: { 'content-type': 'application/json' } }));
            }
            return real(url, o);
        }; return true;
    })()"#)?;
    for path in ["/api/computers", "/api/fragments"] {
        b.eval(page, &format!("(window.__deployPath = {}, window.__deployReads = 0, true)", json!(path)))?;
        shell(api, session, "PUT", &format!("/api/fragments/{fragment}/archived"), Some(&json!({ "archived": false })), &[])?;
        let shown = b.until(page, updating, wait);
        let said = b.eval(page, "document.getElementById('computer-notices').innerText")?;
        let no_retry = b.eval(page, "!document.querySelector('#computer-notices [data-action=refresh]')")?;
        let menu = agent_menu(b, page)?;
        s.ok(&format!("{path} deploying: Updating, no Try again, last good computer and sidebar kept"),
            shown && no_retry == true && knows_agent(&menu) && said.as_str().is_some_and(|t| t.contains("Updating — back in a moment") && t.contains("An update is ready for your computer")),
            json!({ "said": said, "menu": menu }));
        b.eval(page, "(window.__deployPath = null, true)")?;
        let cleared = b.until(page, &format!("!({updating}) && {NO_REFRESH_LINE}"), wait);
        s.ok(&format!("{path} deploying clears itself without a click"), cleared, b.eval(page, "window.__deployReads")?);
    }
    // Advance only this page's clock, then let its real retry timer fire.
    b.eval(page, "(window.__deployPath = '/api/computers', window.__deployReads = 0, true)")?;
    shell(api, session, "PUT", &format!("/api/fragments/{fragment}/archived"), Some(&json!({ "archived": false })), &[])?;
    b.until(page, updating, wait);
    b.eval(page, "(() => { const now = Date.now; Date.now = () => now() + 8 * 60_000; window.__restoreNow = () => { Date.now = now; }; return true; })()")?;
    let expired = b.until(page, REFRESH_LINE, wait);
    let count = b.eval(page, "window.__deployReads")?;
    std::thread::sleep(std::time::Duration::from_secs(4));
    let stopped = b.eval(page, "window.__deployReads")? == count;
    b.eval(page, "(window.__restoreNow(), true)")?;
    s.ok("deploying after eight minutes falls back to Try again and stops automatic reads", expired && stopped, count);
    b.eval(page, "(window.__deployPath = null, true)")?;
    b.eval(page, READ_AGAIN)?;
    b.until(page, NO_REFRESH_LINE, wait);
    // A different 503 must still offer Try again, without auto-retrying.
    b.eval(page, "(window.__deployPath = '/api/computers', window.__deployError = 'unavailable', true)")?;
    shell(api, session, "PUT", &format!("/api/fragments/{fragment}/archived"), Some(&json!({ "archived": false })), &[])?;
    let failed = b.until(page, REFRESH_LINE, wait);
    s.ok("a non-deploying 503 still offers Try again", failed, b.eval(page, "document.getElementById('computer-notices').innerText")?);
    b.eval(page, "(window.__deployPath = null, true)")?;
    b.eval(page, READ_AGAIN)?;
    b.until(page, NO_REFRESH_LINE, wait);
    Ok(())
}

/// A page that starts while a deploy goes out: the Registry refuses every
/// ask for its session as another release's (its `skewFor` lever: the real
/// refusal, asked again by the router), so the page's reads of the list
/// and the computer are 503 `deploying`. It says Updating where the page
/// goes, never "No chats yet" (what they have is unknown, not nothing),
/// its sidebar's chrome shown and no release named on it (the console
/// names them), starts again by itself, and fills in once the refusals
/// stop, with no click. Local only: a preview's Registry is shared.
///
/// What the page shows is read as the notice first says Updating, in the
/// page (`DEPLOY_SEEN`), not by a later look: the layout once fitted its
/// columns while hidden and showed its sidebar a frame after the rest,
/// which a look a moment later missed or met by chance.
fn deploying_start_ui(s: &mut Suite, api: &Api, b: &mut Browser) -> Result<()> {
    if api.signs_in_by_levers() {
        return Ok(());
    }
    let wait = std::time::Duration::from_secs(30);
    let skew = |times: u64| -> Result<()> {
        let r = api.unsigned("POST", "/api/test/registry", Some(&json!({ "skewFor": { "path": "/session", "times": times } })))?;
        anyhow::ensure!(r.status == 200, "setting release skew: {r}");
        Ok(())
    };
    skew(100)?;
    // (the page's first refusal comes after the router's asks, 1.75 s at
    // least: the viewport is the desktop's long before it)
    let page = b.open_with_script(&format!("{}/", api.base), DEPLOY_SEEN)?;
    b.viewport(&page, 1280, 800, false)?;
    let seen = "window.__deploySeen";
    let updating = b.until(&page, &format!("!!{seen}.first"), wait);
    let again = b.until(&page, &format!("{seen}.asks >= 2"), wait);
    let first = b.eval(&page, &format!("{seen}.first"))?;
    let logged = b.eval(&page, &format!("{seen}.logged.some((t) => t.includes('reached release'))"))?;
    let still = b.eval(&page, "document.getElementById('notice').innerText.trim() === 'Updating — back in a moment'")?;
    s.ok(
        "a page that starts as a deploy goes out says Updating in its place (not \"No chats yet\"), its sidebar's chrome shown with it and no release on the page (the console names them), and starts again by itself",
        updating && first["layout"] == true && first["chrome"] == true && first["released"] == false && again && logged == true && still == true,
        json!({ "first": first, "again": again, "logged": logged, "seen": b.eval(&page, seen)? }),
    );
    skew(0)?;
    let notice = "document.getElementById('notice')";
    let filled = b.until(&page, &format!("{notice}.hidden && !!document.querySelector('#chats .chat-row') && !document.getElementById('frames').hidden"), wait);
    s.ok(
        "once calls are admitted, the page fills in by itself: its chats, the chat open, no notice",
        filled,
        json!({ "notice": b.eval(&page, &format!("{notice}.hidden ? null : {notice}.innerText"))?, "asks": b.eval(&page, &format!("{seen}.asks"))? }),
    );
    b.close(page)?;
    Ok(())
}

/// Installed before the shell's page runs (`deploying_start_ui`): what the
/// page shows at the moment its notice first says Updating (its layout
/// shown, its sidebar's Settings and Apps visible, any release on it),
/// read by a MutationObserver as the notice changes, before anything is
/// drawn; what its console said; and how often it asked who its person is.
const DEPLOY_SEEN: &str = r#"
window.__deploySeen = { first: null, logged: [], asks: 0 };
const info = console.info;
console.info = (...a) => { window.__deploySeen.logged.push(a.join(' ')); info.apply(console, a); };
const ask = window.fetch;
window.fetch = (url, o) => { if (String(url).endsWith('/api/identities/me')) window.__deploySeen.asks++; return ask(url, o); };
addEventListener('DOMContentLoaded', () => {
  const notice = document.getElementById('notice');
  new MutationObserver(() => {
    if (window.__deploySeen.first || notice.hidden || notice.innerText.trim() !== 'Updating — back in a moment') return;
    window.__deploySeen.first = {
      layout: !document.getElementById('layout').hidden,
      chrome: ['settings', 'apps-link'].every((id) => document.getElementById(id)?.checkVisibility()),
      released: document.body.innerText.includes('reached release'),
    };
  }).observe(notice, { attributes: true, childList: true, subtree: true, characterData: true });
});
"#;

/// A deploy going out as a person uploads (#769): an app's icon, chosen in
/// its sheet, and their own picture, in Settings. Each upload is answered
/// with the deploy's refusal (`hold`'s `deploying`, the router's 503), and
/// each says Updating where its failure is said, naming no release (the
/// launcher's file: `launch_late_ui`).
fn deploying_uploads_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let photo = shots.join("icon-photo.jpg");
    std::fs::write(&photo, super::icons::photo())?;
    let no_release = "!document.body.innerText.includes('reached release')";

    // the app's icon, from its window's More, Icon…
    let item = "[...document.querySelectorAll('#menu [role=menuitem]')].find((b) => b.textContent === 'Icon…')";
    b.eval(page, "([...document.querySelectorAll('#stack .pane button[aria-label=More]')].pop()?.click(), true)")?;
    let offered = b.until(page, &format!("!!{item}"), wait);
    b.eval(page, &format!("({item}?.click(), true)"))?;
    let sheet = offered && b.until(page, "!!document.querySelector('dialog.icon-sheet[open]')", wait);
    b.eval(page, &hold("PUT", &format!("/api/f/{app}/icon$"), Hold::Request))?;
    b.choose_files(page, "dialog.icon-sheet input[type=file]", &[&photo])?;
    let held = b.until(page, "!!window.__held.release", wait);
    b.eval(page, "(window.__held.release('deploying'), true)")?;
    let said = format!("The icon was not uploaded: {UPDATING}");
    let told = b.until(page, &format!("(__icons.state().said ?? '') === {} && {no_release}", js(&said)), wait);
    let _ = b.screenshot(page, &shots.join("icon-upload-deploying.png"));
    s.ok(
        "an app's icon uploaded as a deploy goes out: its sheet says it was not uploaded, Updating, naming no release",
        sheet && held && told,
        b.eval(page, "__icons.state().said")?,
    );
    b.eval(page, "(window.__held.restore(), __icons.sheet()?.querySelector('.icon-done')?.click(), true)")?;
    b.until(page, "!document.querySelector('dialog.icon-sheet')", wait);

    // their own picture, in Settings
    let input = "#settings-page label.picture input[type=file]";
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let open = b.until(page, &format!("location.pathname === '/settings' && !!document.querySelector({})", js(input)), wait);
    b.eval(page, &hold("PUT", "/api/identities/me/picture$", Hold::Request))?;
    b.choose_files(page, input, &[&photo])?;
    let held = b.until(page, "!!window.__held.release", wait);
    b.eval(page, "(window.__held.release('deploying'), true)")?;
    let line = "document.querySelector('#settings-page .profile-said')";
    let told = b.until(page, &format!("{line}?.textContent === {} && {no_release}", js(UPDATING)), wait);
    b.eval(page, &format!("({line}?.scrollIntoView({{ block: 'center' }}), true)"))?;
    let _ = b.screenshot(page, &shots.join("picture-upload-deploying.png"));
    s.ok(
        "their own picture uploaded as a deploy goes out: Settings says Updating where the picture is, naming no release",
        open && held && told,
        b.eval(page, &format!("{line}?.textContent ?? null"))?,
    );
    b.eval(page, "(window.__held.restore(), history.back(), true)")?;
    b.until(page, "location.pathname !== '/settings'", wait);
    Ok(())
}

/// A modal closed by a press outside it (cell/shell/dialog.js), as a hand
/// presses: words selected across its field's edge, either way, and a
/// press in its card's own padding, leave it open with what was typed (each
/// closed it before, the words lost); a press outside closes it. The
/// launcher, whose outside is its own empty space, and an app's icon
/// sheet, whose is its backdrop. Each gesture's pointerdown and click, as
/// the page heard them, are its proof it pressed what it meant to.
fn light_dismiss_ui(s: &mut Suite, b: &mut Browser, page: &Page) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let settle = |b: &mut Browser| b.eval(page, "new Promise((r) => setTimeout(() => r(true), 500))");
    // a point, as the page reckons it (none: nothing to press there)
    let at = |b: &mut Browser, expr: &str| -> Result<Option<(f64, f64)>> {
        let p = b.eval(page, expr)?;
        Ok(p[0].as_f64().zip(p[1].as_f64()))
    };
    let middle = |sel: &str| format!("(() => {{ const e = document.querySelector({}); if (!e) return null; const r = e.getBoundingClientRect(); return [r.x + r.width / 2, r.y + r.height / 2]; }})()", js(sel));
    // what each press reached since the last read, by its target's id, name or class
    b.eval(
        page,
        "(() => { if (!window.__pressed) { window.__pressed = []; for (const t of ['pointerdown', 'click']) addEventListener(t, (e) => window.__pressed.push(`${t} ${e.target.id || e.target.name || e.target.className}`), true); } window.__pressed.length = 0; return true; })()",
    )?;
    let pressed = |b: &mut Browser| b.eval(page, "window.__pressed.splice(0)");
    let gesture = |down: &str, click: &str| json!([format!("pointerdown {down}"), format!("click {click}")]);

    let draft = "Plan a picnic for Saturday";
    b.eval(page, "(document.getElementById('sidebar-new-chat').click(), true)")?;
    let open = b.until(page, "document.getElementById('search-dialog').open && document.activeElement === document.getElementById('workspace-search')", wait);
    b.eval(page, &fill("#workspace-search", draft))?;
    let field = at(b, &middle("#workspace-search"))?;
    let empty = at(b, "(() => { const d = document.getElementById('search-dialog'), p = [10, innerHeight - 10]; return document.elementFromPoint(...p) === d ? p : null; })()")?;
    let still = format!("(() => {{ const d = document.getElementById('search-dialog'); return d.open && !d.inert && document.getElementById('workspace-search').value === {}; }})()", js(draft));
    pressed(b)?;
    let (mut out, mut into, mut away) = (Value::Null, Value::Null, Value::Null);
    let (mut kept_out, mut kept_in) = (false, false);
    if let (Some(field), Some(empty)) = (field, empty) {
        b.drag(page, field, empty)?;
        settle(b)?;
        (out, kept_out) = (pressed(b)?, b.eval(page, &still)? == true);
        b.drag(page, empty, field)?;
        settle(b)?;
        (into, kept_in) = (pressed(b)?, b.eval(page, &still)? == true);
        b.click_at(page, empty)?;
        b.until(page, "!document.getElementById('search-dialog').open", wait);
        away = pressed(b)?;
    }
    let closed = b.eval(page, "!document.getElementById('search-dialog').open")? == true;
    s.ok(
        "the launcher's words selected from its box onto its empty space, and from there into the box: it stays open with them; a press on that empty space closes it",
        open && kept_out && kept_in && closed
            && out == gesture("workspace-search", "search-dialog")
            && into == gesture("search-dialog", "search-dialog")
            && away == gesture("search-dialog", "search-dialog"),
        json!({ "field": field, "empty": empty, "out": [out, kept_out], "into": [into, kept_in], "away": away, "closed": closed }),
    );
    b.eval(page, "(document.getElementById('search-dialog').open && document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
    b.until(page, "!document.getElementById('search-dialog').open", wait);

    let item = "[...document.querySelectorAll('#menu [role=menuitem]')].find((b) => b.textContent === 'Icon…')";
    b.eval(page, "([...document.querySelectorAll('#stack .pane button[aria-label=More]')].pop()?.click(), true)")?;
    let offered = b.until(page, &format!("!!{item}"), wait);
    b.eval(page, &format!("({item}?.click(), true)"))?;
    let sheet = offered && b.until(page, "!!document.querySelector('dialog.icon-sheet[open]')", wait);
    let hint = "a lighthouse at dusk";
    b.eval(page, &fill("dialog.icon-sheet input[name=hint]", hint))?;
    // beside the card's middle: `x` in its padding (24 px), or left of it on the backdrop
    let beside = |b: &mut Browser, x: &str| {
        at(b, &format!("(() => {{ const d = document.querySelector('dialog.icon-sheet[open]'); if (!d) return null; const r = d.getBoundingClientRect(), p = [{x}, r.y + r.height / 2]; return r.x > 16 && document.elementFromPoint(...p) === d ? p : null; }})()"))
    };
    let padding = beside(b, "r.x + 8")?;
    let backdrop = beside(b, "r.x / 2")?;
    let field = at(b, &middle("dialog.icon-sheet input[name=hint]"))?;
    let still = format!("document.querySelector('dialog.icon-sheet[open] input[name=hint]')?.value === {}", js(hint));
    pressed(b)?;
    let (mut padded, mut out, mut away) = (Value::Null, Value::Null, Value::Null);
    let (mut kept_padded, mut kept_out) = (false, false);
    if let (Some(padding), Some(field), Some(backdrop)) = (padding, field, backdrop) {
        b.click_at(page, padding)?;
        settle(b)?;
        (padded, kept_padded) = (pressed(b)?, b.eval(page, &still)? == true);
        b.drag(page, field, backdrop)?;
        settle(b)?;
        (out, kept_out) = (pressed(b)?, b.eval(page, &still)? == true);
        b.click_at(page, backdrop)?;
        b.until(page, "!document.querySelector('dialog.icon-sheet')", wait);
        away = pressed(b)?;
    }
    let closed = b.eval(page, "!document.querySelector('dialog.icon-sheet')")? == true;
    s.ok(
        "an app's icon sheet stays open on a press in its card's padding, and on its description selected past the card onto the backdrop, what was typed kept; a press on the backdrop closes it",
        sheet && kept_padded && kept_out && closed
            && padded == gesture("icon-sheet", "icon-sheet")
            && out == gesture("hint", "icon-sheet")
            && away == gesture("icon-sheet", "icon-sheet"),
        json!({ "padding": padding, "field": field, "backdrop": backdrop, "padded": [padded, kept_padded], "out": [out, kept_out], "away": away, "closed": closed }),
    );
    b.eval(page, "(document.querySelector('dialog.icon-sheet[open]')?.close(), true)")?;
    b.until(page, "!document.querySelector('dialog.icon-sheet')", wait);
    Ok(())
}

/// The shell's chat column with a chat open, and the band's line.
const CHAT_AND_LINE: &str = "!document.getElementById('layout').hidden && !!document.querySelector('#frames iframe:not([hidden])') && ";

/// A read of the computer that fails from the page's start (#437: someone
/// with an agent was sent to "Making your agent…", their agents unknown
/// taken for none), every read of it failing and a first run's makes held
/// (`open_failing`), for someone with an agent (the browser's person). At
/// home: their chat and the line, and no first run; Try again knows their
/// agent and makes nothing. At Settings: its Computer section says it
/// couldn't be loaded, never that their computer starts with their first
/// agent; Try again shows it there.
fn refresh_failed_start_ui(s: &mut Suite, api: &Api, b: &mut Browser, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let settle = std::time::Duration::from_secs(2);
    let chat_open = format!("{CHAT_AND_LINE}{REFRESH_LINE}");

    let page = open_failing(b, api, "/", "")?;
    let shown = b.until(&page, &chat_open, wait);
    std::thread::sleep(settle);
    let made = b.eval(&page, MADE)?;
    let _ = b.screenshot(&page, &shots.join("start-refresh-failed.png"));
    s.ok(
        "their computer unread from the page's start, someone with an agent sees their chat and \"Couldn't refresh your computer\" with Try again, never \"Making your agent…\", and nothing is made",
        shown && made["makingSaid"] == false && made["makes"] == 0,
        &made,
    );
    b.eval(&page, READ_AGAIN)?;
    let read = b.until(&page, NO_REFRESH_LINE, wait);
    let menu = agent_menu(b, &page)?;
    std::thread::sleep(settle);
    let made = b.eval(&page, MADE)?;
    s.ok(
        "Try again reads it: the line goes, their agent's hero offers a new chat with it and its screen, and still nothing is made",
        read && knows_agent(&menu) && made["makingSaid"] == false && made["makes"] == 0,
        json!({ "menu": menu, "made": made }),
    );
    b.close(page)?;

    // at Settings: what is true of their computer, then the computer itself
    let page = open_failing(b, api, "/settings", "")?;
    let loaded = b.until(&page, &format!("location.pathname === '/settings' && ({COMPUTER_SECTION}) !== null && {REFRESH_LINE}"), wait);
    let said = b.eval(&page, COMPUTER_SECTION)?;
    let _ = b.screenshot(&page, &shots.join("settings-refresh-failed.png"));
    s.ok(
        "their computer unread, Settings' Computer section says it couldn't be loaded, never that it starts with their first agent, under the line",
        loaded && said.as_str().is_some_and(|t| t.contains("Couldn't load your computer") && !t.contains("starts with your first agent")),
        &said,
    );
    b.eval(&page, READ_AGAIN)?;
    let shown = b.until(&page, &format!("{NO_REFRESH_LINE} && location.pathname === '/settings' && !!document.querySelector('#settings-page [data-action=restart-ask]')"), wait);
    let said = b.eval(&page, COMPUTER_SECTION)?;
    let made = b.eval(&page, MADE)?;
    s.ok(
        "Try again there shows their computer in it (its state and Restart), at Settings still, and makes nothing",
        shown && said.as_str().is_some_and(|t| t.contains("State") && !t.contains("Couldn't load")) && made["makingSaid"] == false && made["makes"] == 0,
        json!({ "said": said, "made": made }),
    );
    b.close(page)?;
    Ok(())
}

/// A seat whose only chat is shared with them (Paul, 2026-12-21: no agent
/// of their own means one is owed; #1931 owed none beside another's chat).
/// Opened at home, their first agent is made as its own new chat, the
/// shared chat in the sidebar beside it, as it was. Their computer unread
/// as the page starts, which opens the shared chat, nothing is made; once
/// Try again's read answers, the first run starts without covering it:
/// nothing said over it, and it stays open. Opened at the shared chat's
/// own address (an alert's `?chat=`), that chat opens as asked, and their
/// first agent is made beside it, its own chat in the sidebar (#1943 made
/// the first run in its place).
fn first_run_beside_shared_ui(s: &mut Suite, api: &Api, b: &mut Browser, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let settle = std::time::Duration::from_secs(2);
    let other = api.person()?;
    // a new person with a chat `other` shares with them (its editor), signed in here
    let shared_with = |b: &mut Browser, n: &str| -> Result<(String, String)> {
        let session = api.sign_in(&format!("shell-ui-shared-{n}-{}@e2e.test", crate::api::now_s()))?;
        let me = shell(api, &session, "GET", "/api/identities/me", None, &[])?;
        let email = me.body["email"].as_str().unwrap_or("").to_string();
        let r = api.create_with(&other, json!({ "label": format!("plans-{n}"), "template": "chat", "title": "Plans" }))?;
        anyhow::ensure!(r.status == 200, "the chat to share: {r}");
        let chat = r.body["name"].as_str().unwrap_or("").to_string();
        let r = api.signed(&other, "POST", &format!("/api/f/{chat}/invites"), Some(&json!({ "email": email, "role": "editor" })))?;
        anyhow::ensure!(r.status == 200, "{email} invited to {chat}: {r}");
        let r = shell(api, &session, "POST", &format!("/api/invites/{chat}/accept"), Some(&json!({})), &[])?;
        anyhow::ensure!(r.status == 200, "{email} accepting {chat}: {r}");
        b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
        Ok((chat, session))
    };
    let shown = |chat: &str| format!("document.querySelector('#frames iframe:not([hidden])')?.dataset.fragment === {}", js(chat));

    // every read answering, nothing held: made at home, its own new chat open
    let (chat, session) = shared_with(b, "a")?;
    let page = b.open_with_script(&format!("{}/", api.base), &format!("window.__failComputers = false; {FAIL_COMPUTERS}"))?;
    b.viewport(&page, 1280, 800, false)?;
    let mut list = Value::Null;
    let made = s.eventually(std::time::Duration::from_secs(60), || {
        list = shell(api, &session, "GET", "/api/fragments", None, &[]).map(|r| r.body).unwrap_or(Value::Null);
        list["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["kind"] == "chat" && f["role"] == "owner" && f["agents"].as_array().is_some_and(|a| !a.is_empty())))
    });
    let rows = list["fragments"].as_array().cloned().unwrap_or_default();
    let own = rows.iter().find(|f| f["kind"] == "chat" && f["role"] == "owner").and_then(|f| f["name"].as_str()).unwrap_or("").to_string();
    // still theirs as an editor, beside their own (their agent follows
    // them in it, as a person's agents follow their role: decision 64)
    let as_was = rows.iter().any(|f| f["name"] == chat.as_str() && f["role"] == "editor" && f["title"] == "Plans") && own != chat;
    let open = b.until(&page, &format!("{} && [...document.querySelectorAll('#chats .chat-row')].some((r) => r.innerText.includes('Plans'))", shown(&own)), wait);
    let said = b.eval(&page, MADE)?;
    let _ = b.screenshot(&page, &shots.join("first-run-beside-shared.png"));
    b.viewport(&page, 390, 844, true)?;
    std::thread::sleep(settle);
    let _ = b.screenshot(&page, &shots.join("first-run-beside-shared-390.png"));
    s.ok(
        "a seat whose only chat is shared with them, opened at home: their first agent is made (\"Making your agent…\") as its own new chat, open, the shared chat still theirs to edit, in the sidebar",
        made && said["makingSaid"] == true && open && as_was,
        json!({ "said": said, "list": list }),
    );
    b.close(page)?;

    // their computer unread as the page starts, every make held
    let (chat, _) = shared_with(b, "b")?;
    let page = open_failing(b, api, "/", "")?;
    let opened = b.until(&page, &format!("{} && {REFRESH_LINE}", shown(&chat)), wait);
    std::thread::sleep(settle);
    let before = b.eval(&page, MADE)?;
    b.eval(&page, READ_AGAIN)?;
    let on = b.until(&page, &format!("{NO_REFRESH_LINE} && window.__makes === 1"), wait);
    std::thread::sleep(settle);
    let after = b.eval(&page, MADE)?;
    let still = b.eval(&page, &shown(&chat))? == true;
    let _ = b.screenshot(&page, &shots.join("first-run-covers-no-shared-chat.png"));
    s.ok(
        "their computer unread as the page started, which opened the chat shared with them, nothing is made; once Try again's read answers, the first run starts without covering it: nothing said over it, and it stays open",
        opened && before["makes"] == 0 && before["makingSaid"] == false && on && after["makingSaid"] == false && after["notice"].is_null() && still,
        json!({ "before": before, "after": after }),
    );
    b.close(page)?;

    // every read answering, the page opened at the shared chat's address
    let (chat, session) = shared_with(b, "c")?;
    let page = b.open_with_script(&format!("{}/?chat={chat}", api.base), &format!("window.__failComputers = false; {FAIL_COMPUTERS}"))?;
    b.viewport(&page, 1280, 800, false)?;
    let opened = b.until(&page, &shown(&chat), wait);
    let mut list = Value::Null;
    let made = s.eventually(std::time::Duration::from_secs(60), || {
        list = shell(api, &session, "GET", "/api/fragments", None, &[]).map(|r| r.body).unwrap_or(Value::Null);
        list["fragments"].as_array().is_some_and(|l| l.iter().any(|f| f["kind"] == "chat" && f["role"] == "owner" && f["agents"].as_array().is_some_and(|a| !a.is_empty())))
    });
    let own = list["fragments"].as_array().into_iter().flatten().find(|f| f["kind"] == "chat" && f["role"] == "owner").and_then(|f| f["name"].as_str()).unwrap_or("").to_string();
    let beside = b.until(&page, &format!("{} && !!document.querySelector({})", shown(&chat), js(&format!("#chats .chat-row[data-key=\"chat:{own}\"]"))), wait);
    std::thread::sleep(settle);
    let said = b.eval(&page, MADE)?;
    let still = b.eval(&page, &shown(&chat))? == true;
    let _ = b.screenshot(&page, &shots.join("first-run-beside-asked.png"));
    b.viewport(&page, 390, 844, true)?;
    std::thread::sleep(settle);
    let _ = b.screenshot(&page, &shots.join("first-run-beside-asked-390.png"));
    s.ok(
        "a seat with no agent, the page opened at a chat shared with them (an alert's `?chat=`): it opens as asked, and their first agent is made beside it, its own chat in the sidebar, nothing said over it",
        opened && made && own != chat && beside && said["makingSaid"] == false && said["notice"].is_null() && still,
        json!({ "said": said, "list": list }),
    );
    b.close(page)?;
    Ok(())
}

/// A first run that a failed read of the computer put off, for a new
/// person (#437; Alex's review of #459), every first-run make held
/// (`open_failing`). With no chats, nothing is made until a read answers
/// (Paul, 2026-12-21: a failed read never makes an agent): the page says
/// it couldn't check for their agent, with Try again, which starts it
/// once. A page that starts at
/// Apps or Settings starts nothing there, and offers "Set up your agent"
/// (the sidebar, and Settings' Agents), which starts it at home; one that
/// started at home and went to Settings before its chat was made, its
/// make refused, says so there, with Try again. With only the chat an
/// earlier try made (no agent yet), that chat and the line and no first
/// run, until a read answers: the list socket's own, with nothing pressed,
/// or Try again's; then it goes on there. Answered at Settings, nothing
/// starts there, and coming home goes on with it, with no other read or
/// change to set it off. A page that starts at Apps, every read
/// answering, starts nothing there either, and coming home from the chat's
/// row goes on with it. With their agent on their computer but not in
/// its chat, a move to Settings while Try again asks that chat's members
/// starts nothing there (the address and Settings stay); coming home goes
/// on with it, the same way.
fn first_run_put_off_ui(s: &mut Suite, api: &Api, b: &mut Browser, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let settle = std::time::Duration::from_secs(2);
    let chat_open = format!("{CHAT_AND_LINE}{REFRESH_LINE}");
    let session = api.sign_in(&format!("shell-ui-unread-{}@e2e.test", crate::api::now_s()))?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &session)?;
    let page = open_failing(b, api, "/", "")?;
    let unchecked = b.until(&page, &format!("{UNCHECKED} && {REFRESH_LINE}"), wait);
    std::thread::sleep(settle);
    let made = b.eval(&page, MADE)?;
    let _ = b.screenshot(&page, &shots.join("start-refresh-failed-new.png"));
    b.viewport(&page, 390, 844, true)?;
    std::thread::sleep(settle);
    let _ = b.screenshot(&page, &shots.join("start-refresh-failed-new-390.png"));
    b.viewport(&page, 1280, 800, false)?;
    s.ok(
        "someone with no chats whose computer is unread has no first run yet: it says it couldn't check for their agent, with Try again, the line beside it",
        unchecked && made["makingSaid"] == false && made["makes"] == 0,
        &made,
    );
    b.eval(&page, "(window.__failComputers = false, document.querySelector('#notice button.primary')?.click(), true)")?;
    let on = b.until(&page, &format!("{NO_REFRESH_LINE} && window.__makingSaid === true && window.__makes === 1"), wait);
    std::thread::sleep(settle);
    let made = b.eval(&page, MADE)?;
    s.ok("its Try again reads the computer, and the first run starts, once", on && made["makes"] == 1, &made);
    b.close(page)?;

    // still no chats (its makes were held), every read answering, a page
    // that starts at Apps or at Settings (a sign-in that comes back there,
    // a reload there): nothing starts there, and it offers the way home
    // that makes their agent (FIN-1287: nothing did, Agents said only
    // "None yet.", and no row went home)
    let page = open_failing(b, api, "/apps", "window.__failComputers = false;")?;
    let offered = b.until(&page, &format!("location.pathname === '/apps' && !document.getElementById('apps-page').hidden && {SIDEBAR_OFFER}"), wait);
    std::thread::sleep(settle);
    let there = b.eval(&page, MADE)?;
    let _ = b.screenshot(&page, &shots.join("first-run-offered-at-apps.png"));
    s.ok(
        "with no chats and every read answering, a page started at Apps starts nothing there, and the sidebar offers \"Set up your agent\", a page at home",
        offered && there["makingSaid"] == false && there["makes"] == 0,
        &there,
    );
    b.close(page)?;
    let page = open_failing(b, api, "/settings", "window.__failComputers = false;")?;
    let offered = b.until(&page, &format!("location.pathname === '/settings' && {SIDEBAR_OFFER} && {AGENTS_OFFER}"), wait);
    std::thread::sleep(settle);
    let there = b.eval(&page, MADE)?;
    let _ = b.screenshot(&page, &shots.join("first-run-offered-at-settings.png"));
    b.eval(&page, "(document.querySelector('#settings-page a.agent-add-open')?.click(), true)")?;
    let on = b.until(&page, "location.pathname === '/' && window.__makingSaid === true && window.__makes > 0", wait);
    s.ok(
        "with no chats, a page started at Settings starts nothing there, and the sidebar and Settings' Agents offer \"Set up your agent\"; followed, the first run starts at home",
        offered && there["makingSaid"] == false && there["makes"] == 0 && on,
        json!({ "there": there, "home": b.eval(&page, MADE)? }),
    );
    b.close(page)?;

    // the first run started at home, and the person went to Settings before
    // its chat was made; that make refused: it is said there, with Try
    // again, which makes it again (FIN-1287: said nowhere, made never)
    let page = open_failing(b, api, "/", "window.__failComputers = false;")?;
    let started = b.until(&page, "window.__makingSaid === true && window.__makes === 1", wait);
    b.eval(&page, TO_SETTINGS)?;
    let settings = b.until(&page, &format!("location.pathname === '/settings' && ({COMPUTER_SECTION}) !== null"), wait);
    b.eval(&page, REFUSE_MAKES)?;
    let said = b.until(
        &page,
        "location.pathname === '/settings' && (() => { const n = document.getElementById('notice'); return !n.hidden && n.innerText.includes('Your agent could not start') && n.innerText.includes('refused for the e2e') && !!n.querySelector('button.primary'); })()",
        wait,
    );
    let _ = b.screenshot(&page, &shots.join("first-run-refused-at-settings.png"));
    let told = b.eval(&page, MADE)?;
    b.eval(&page, "(document.querySelector('#notice button.primary')?.click(), true)")?;
    let again = b.until(&page, "window.__makes === 2", wait);
    s.ok(
        "with no chats, a first run whose chat's make is refused once the person went to Settings says so there, with Try again, which makes it again",
        started && settings && said && again,
        json!({ "said": told, "after": b.eval(&page, MADE)? }),
    );
    b.close(page)?;

    // the chat an earlier try made, and no agent yet; the page's first read
    // fails, and the list socket's (its opening reads the list) answers
    let r = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "basil-chat", "template": "chat", "title": FIRST_CHAT })), &[])?;
    anyhow::ensure!(r.status == 200, "making an earlier try's chat: {r}");
    let chat = r.body["name"].as_str().unwrap_or("").to_string();
    let card = |s: &Suite, b: &mut Browser, page: &Page| s.eventually(wait, || b.eval_in_frame(page, &chat, "!!document.querySelector('.setup-card')").ok() == Some(Value::Bool(true)));
    let page = open_failing(b, api, "/", "window.__failComputers = 1;")?;
    let on = b.until(&page, &format!("window.__computerReads >= 2 && window.__makingAt >= 2 && window.__makes > 0 && {NO_REFRESH_LINE}"), wait);
    let carded = card(s, b, &page);
    let made = b.eval(&page, MADE)?;
    s.ok(
        "with only the chat an earlier try made, its first read failed: once the list socket's read answers, with nothing pressed, the first run goes on in that chat (its card)",
        on && carded,
        &made,
    );
    b.close(page)?;

    // every read failing until Try again
    let page = open_failing(b, api, "/", "")?;
    let shown = b.until(&page, &chat_open, wait);
    std::thread::sleep(settle);
    let made = b.eval(&page, MADE)?;
    s.ok(
        "someone with only the chat an earlier try made, their computer unread, sees that chat and the line, and no first run yet",
        shown && made["makingSaid"] == false && made["makes"] == 0,
        &made,
    );
    b.eval(&page, READ_AGAIN)?;
    let on = b.until(&page, &format!("{NO_REFRESH_LINE} && window.__makingSaid === true && window.__makes > 0"), wait);
    let carded = card(s, b, &page);
    let _ = b.screenshot(&page, &shots.join("start-refresh-failed-earlier-try.png"));
    let framed = b.eval_in_frame(&page, &chat, "({ text: document.body.innerText.slice(0, 300), hidden: document.hidden })").unwrap_or_else(|e| json!(e.to_string()));
    s.ok("Try again reads it, finds no agent, and the first run goes on in that chat (its card)", on && carded, json!({ "made": b.eval(&page, MADE)?, "chat": framed }));
    b.close(page)?;

    // every read failing, the person goes to Settings and Try again answers
    // there: nothing starts there, and their way back home goes on with it,
    // with no read of its own: said with no read before it but the first
    // run's own, which starts in the same task as its "Making your agent…",
    // before the page's observer hears it (a read that set it off would be
    // a second)
    let page = open_failing(b, api, "/", "")?;
    let shown = b.until(&page, &chat_open, wait);
    b.eval(&page, TO_SETTINGS)?;
    let settings = b.until(&page, &format!("location.pathname === '/settings' && ({COMPUTER_SECTION}) !== null && {REFRESH_LINE}"), wait);
    b.eval(&page, READ_AGAIN)?;
    let read = b.until(&page, &format!("{NO_REFRESH_LINE} && location.pathname === '/settings'"), wait);
    std::thread::sleep(settle);
    let there = b.eval(&page, MADE)?;
    b.click(&page, "#chats .chat-row")?;
    let own_read = there["reads"].as_i64().unwrap_or(-2) + 1;
    let on = b.until(&page, &format!("location.pathname === '/' && window.__makingSaid === true && window.__makingAt <= {own_read} && window.__makes > 0"), wait);
    s.ok(
        "with only that chat, Try again answering at Settings starts nothing there; back home, the first run goes on, with no other read",
        shown && settings && read && there["makingSaid"] == false && there["makes"] == 0 && on,
        json!({ "there": there, "home": b.eval(&page, MADE)? }),
    );
    b.close(page)?;

    // every read answering, the page starts at Apps (a reload there while
    // the first run went on, or a sign-in that comes back there): nothing
    // starts there, the chat is in the sidebar, and opening it from there
    // goes on with the first run in it (FIN-1287: it opened with no agent
    // in it, and nothing made one until a page started at home)
    let page = open_failing(b, api, "/apps", "window.__failComputers = false;")?;
    let listed = b.until(
        &page,
        &format!("location.pathname === '/apps' && !document.getElementById('apps-page').hidden && {NO_REFRESH_LINE} && [...document.querySelectorAll('#chats .chat-row')].some((r) => r.innerText.includes({FIRST_CHAT:?}))"),
        wait,
    );
    std::thread::sleep(settle);
    let there = b.eval(&page, MADE)?;
    let _ = b.screenshot(&page, &shots.join("first-run-owed-at-apps.png"));
    b.click(&page, "#chats .chat-row")?;
    let on = b.until(&page, "location.pathname === '/' && window.__makingSaid === true && window.__makes > 0", wait);
    let carded = card(s, b, &page);
    // its card says what is made: "Making your agent…" said as it went on
    // is taken back, not left over the chat
    let unsaid = b.until(&page, "document.getElementById('notice').hidden", wait);
    let _ = b.screenshot(&page, &shots.join("first-run-owed-at-apps-home.png"));
    s.ok(
        "with only that chat and every read answering, a page started at Apps starts nothing there and lists the chat; opened from the sidebar, the first run goes on in it (its card, and no \"Making your agent…\" left over it)",
        listed && there["makingSaid"] == false && there["makes"] == 0 && on && carded && unsaid,
        json!({ "there": there, "home": b.eval(&page, MADE)? }),
    );
    b.close(page)?;

    // their agent on their computer (asleep), not yet in its chat: Try
    // again asks that chat's members, held, while the person goes to Settings
    let agent = shell(api, &session, "POST", "/api/fragments", Some(&json!({ "label": "basil", "template": "agent", "title": "Basil" })), &[])?;
    let computer = shell(api, &session, "POST", "/api/computers", Some(&json!({})), &[])?;
    let (agent, computer) = (agent.body["name"].as_str().unwrap_or("").to_string(), computer.body["computer"].as_str().unwrap_or("").to_string());
    let r = shell(api, &session, "PUT", &format!("/api/computers/{computer}/agents/{agent}"), None, &[])?;
    anyhow::ensure!(r.status == 200 && !agent.is_empty(), "assigning the agent: {r}");
    let page = open_failing(b, api, "/", "")?;
    let shown = b.until(&page, &chat_open, wait);
    b.eval(&page, &format!("(window.__holdMembers = true, {READ_AGAIN})"))?;
    let asked = b.until(&page, "typeof window.__membersHeld === 'function'", wait);
    b.eval(&page, TO_SETTINGS)?;
    let settings = b.until(&page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden", wait);
    b.eval(&page, "(window.__holdMembers = false, window.__membersHeld?.(), true)")?;
    std::thread::sleep(settle);
    let made = b.eval(&page, MADE)?;
    let stayed = b.eval(&page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden && document.getElementById('layout').classList.contains('settings-view')")?;
    s.ok(
        "with their agent not yet in its chat, a move to Settings while Try again asks its members starts nothing there: the address and Settings stay, nothing is made",
        shown && asked && settings && stayed == true && made["makingSaid"] == false && made["makes"] == 0,
        json!({ "made": made, "stayed": stayed }),
    );
    let own_read = made["reads"].as_i64().unwrap_or(-2) + 1;
    b.click(&page, "#chats .chat-row")?;
    let on = b.until(
        &page,
        &format!("location.pathname === '/' && document.getElementById('settings-page').hidden && window.__makingSaid === true && window.__makingAt <= {own_read} && window.__makes > 0"),
        wait,
    );
    s.ok("back home, it goes on with its first run, with no other read", on, b.eval(&page, MADE)?);
    b.close(page)?;
    Ok(())
}

/// The page's reads of the computer list (`GET /api/computers`), each
/// answered by the platform at once and held at the page until let go,
/// oldest first (`window.__computers.release()`).
const COMPUTERS_HELD: &str = "(() => { const real = window.fetch.bind(window); \
    const held = window.__computers = { waiting: [], given: 0, release: () => { held.waiting.shift()?.(); return true; }, \
      restore: () => { window.fetch = real; held.waiting.splice(0).forEach((go) => go()); return true; } }; \
    window.fetch = async (url, o) => { const r = await real(url, o); \
      if (new URL(String(url), location.href).pathname === '/api/computers' && (o?.method ?? 'GET') === 'GET') { \
        await new Promise((go) => held.waiting.push(go)); held.given++; } \
      return r; }; return true; })()";

/// A list read asked before a press and answered after it never shows the
/// computer as it was (CI, 2026-10-31: a read asked as the second press
/// went out came back after its answer, so settings drew the provider
/// still taken away, for good). A change to their list (the chat archived)
/// has the page read the list and the computer; that read is answered and
/// held; the agent's chip pressed (taken away), its answer shown; the
/// held read let go; settings opened again draw what the press made.
#[allow(clippy::too_many_arguments)]
fn stale_read_after_a_press_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, lead: &str, row: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let chip = format!("document.querySelector('{row} [data-agent={lead:?}]')");
    b.eval(page, COMPUTERS_HELD)?;
    shell(api, session, "PUT", &format!("/api/fragments/{chat}/archived"), Some(&json!({ "archived": true })), &[])?;
    let asked = b.until(page, "window.__computers.waiting.length >= 1", wait);
    b.eval(page, &format!("({chip}.click(), true)"))?;
    let narrowed = b.until(page, &format!("{chip}?.getAttribute('aria-pressed') === 'false'"), wait);
    b.eval(page, "window.__computers.release()")?;
    let given = b.until(page, "window.__computers.given >= 1", wait);
    // settings drawn again from what the page holds now
    b.eval(page, "(document.getElementById('apps-link').click(), true)")?;
    let left = b.until(page, "location.pathname === '/apps'", wait);
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let drawn = b.until(page, &format!("location.pathname === '/settings' && !!{chip}"), wait);
    let shown = b.eval(page, &format!("{chip}?.getAttribute('aria-pressed') ?? null"))?;
    b.eval(page, "window.__computers.restore()")?;
    s.ok(
        "a list read asked before a press and answered after it never shows the computer as it was: settings drawn again show the press",
        asked && narrowed && given && left && drawn && shown == "false",
        json!({ "asked": asked, "narrowed": narrowed, "given": given, "drawn": drawn, "shown": shown }),
    );
    // as it was: the chat back, the agent let use it again
    shell(api, session, "PUT", &format!("/api/fragments/{chat}/archived"), Some(&json!({ "archived": false })), &[])?;
    b.eval(page, &format!("({chip}.click(), true)"))?;
    b.until(page, &format!("{chip}?.getAttribute('aria-pressed') === 'true'"), wait);
    Ok(())
}

/// The Connections page in settings (decisions 22, 37 and 44): every
/// Settings → Secrets: add a Vault secret via masked input, edit its hosts
/// without changing its value, replace its value, and remove it via two-step
/// confirmation — never exposing any secret value in the page or API.
fn secrets_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let ready = b.until(page, "!!document.querySelector('#settings-secrets [data-action=add-secret]')", wait);
    // Add a new secret through the modal form
    b.click(page, "#settings-secrets [data-action=add-secret]")?;
    let opened = b.until(page, "!!document.querySelector('#settings-secrets dialog[data-add-secret][open]')", wait);
    b.eval(
        page,
        r#"(() => {
            const d = document.querySelector('#settings-secrets dialog[data-add-secret][open]');
            d.querySelector('[data-field=name]').value = 'e2e-ui-secret';
            d.querySelector('[data-field=value]').value = 'tok_ui_secret_111';
            d.querySelector('[data-field=hosts]').value = 'api.ui.test';
            d.querySelector('form').requestSubmit();
            return true;
        })()"#,
    )?;
    let card_shown = b.until(page, "!!document.querySelector('#settings-secrets [data-secret=\"e2e-ui-secret\"]')", wait);
    let leaked_add = b.eval(page, "document.getElementById('settings-secrets').innerText.includes('tok_ui_secret_111')")?;
    let after_add = shell(api, session, "GET", "/api/vault", None, &[])?;
    let added = after_add.body["secrets"].as_array().and_then(|l| l.iter().find(|x| x["name"] == "e2e-ui-secret").cloned()).unwrap_or_default();
    let set_at_1 = added["setAt"].as_i64();
    s.ok(
        "Settings → Secrets adds a Vault secret via masked input and shows its card without ever showing its value",
        ready && opened && card_shown && leaked_add == false && added["hosts"] == json!(["api.ui.test"]) && !after_add.text.contains("tok_ui_secret_111"),
        json!({ "ready": ready, "opened": opened, "card": card_shown, "leaked": leaked_add, "added": added }),
    );

    // Open its detail sheet, widen hosts (keeping sealed value), and replace its value
    sheet_of(b, page, "#settings-secrets [data-secret=\"e2e-ui-secret\"]")?;
    b.eval(
        page,
        r#"(() => {
            const d = document.querySelector('#settings-secrets dialog[data-secret-sheet="e2e-ui-secret"][open]');
            d.querySelector('.secret-hosts-form input').value = 'api.ui.test, uploads.ui.test';
            d.querySelector('.secret-hosts-form').requestSubmit();
            return true;
        })()"#,
    )?;
    let hosts_updated = b.until(
        page,
        "document.querySelector('#settings-secrets [data-secret=\"e2e-ui-secret\"] .provider-sub')?.textContent?.includes('uploads.ui.test') ?? false",
        wait,
    );
    let after_hosts = shell(api, session, "GET", "/api/vault", None, &[])?;
    let kept = after_hosts.body["secrets"].as_array().and_then(|l| l.iter().find(|x| x["name"] == "e2e-ui-secret").cloned()).unwrap_or_default();

    // Wait for detail sheet to re-open after reload, then replace value
    let sheet_back = b.until(page, "!!document.querySelector('#settings-secrets dialog[data-secret-sheet=\"e2e-ui-secret\"][open]')", wait);
    b.eval(
        page,
        r#"(() => {
            const d = document.querySelector('#settings-secrets dialog[data-secret-sheet="e2e-ui-secret"][open]');
            d.querySelector('.secret-replace-form input').value = 'tok_ui_secret_222';
            d.querySelector('.secret-replace-form').requestSubmit();
            return true;
        })()"#,
    )?;
    let replaced_ok = b.until(
        page,
        "document.querySelector('#settings-secrets dialog[data-secret-sheet=\"e2e-ui-secret\"] .secret-replace-form input')?.value === ''",
        wait,
    );
    let sheet_again = b.until(page, "!!document.querySelector('#settings-secrets dialog[data-secret-sheet=\"e2e-ui-secret\"][open]')", wait);
    let after_replace = shell(api, session, "GET", "/api/vault", None, &[])?;
    let rotated = after_replace.body["secrets"].as_array().and_then(|l| l.iter().find(|x| x["name"] == "e2e-ui-secret").cloned()).unwrap_or_default();
    let leaked_rot = b.eval(page, "document.getElementById('settings-secrets').innerText.includes('tok_ui_secret_222')")?;
    s.ok(
        "Settings → Secrets edits allowed hosts without changing the value, and replaces a value through a masked input that clears",
        hosts_updated
            && kept["hosts"] == json!(["api.ui.test", "uploads.ui.test"])
            && kept["setAt"].as_i64() == set_at_1
            && sheet_back
            && replaced_ok
            && sheet_again
            && rotated["setAt"].as_i64().zip(set_at_1).is_some_and(|(a, b)| a >= b)
            && leaked_rot == false,
        json!({ "hosts": hosts_updated, "kept": kept, "rotated": rotated, "sheetBack": sheet_back, "sheetAgain": sheet_again }),
    );

    // Two-step remove
    b.click(page, "#settings-secrets dialog[data-secret-sheet=\"e2e-ui-secret\"][open] [data-action=remove-secret]")?;
    let confirm_shown = b.until(page, "!!document.querySelector('#settings-secrets dialog[data-secret-sheet=\"e2e-ui-secret\"][open] [data-action=confirm-remove-secret]')", wait);
    b.click(page, "#settings-secrets dialog[data-secret-sheet=\"e2e-ui-secret\"][open] [data-action=confirm-remove-secret]")?;
    let removed = b.until(page, "!document.querySelector('#settings-secrets [data-secret=\"e2e-ui-secret\"]')", wait);
    let after_rm = shell(api, session, "GET", "/api/vault", None, &[])?;
    s.ok(
        "Settings → Secrets removes a secret after two-step confirmation",
        confirm_shown && removed && !after_rm.text.contains("e2e-ui-secret"),
        json!({ "confirm": confirm_shown, "removed": removed, "vault": after_rm.body }),
    );
    Ok(())
}

/// provider the deployment offers, one row each, with its kind, the
/// person's state there, which agents may use it (and a press that narrows
/// one), and this month's calls by agent with an operator key's cost. The
/// person's first agent calls a connection and an operator key through its
/// computer (the stub's `fetch`), so the page has uses to show.
fn connections_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, email: &str, chat: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let computer = computers.body["computers"][0].clone();
    let agents: Vec<(String, String)> = computer["agents"].as_array().map(|l| l.iter().map(|a| (a["fragment"].as_str().unwrap_or("").to_string(), a["identity"].as_str().unwrap_or("").to_string())).collect()).unwrap_or_default();
    let Some((lead, lead_id)) = agents.first().cloned() else {
        s.ok("the Connections page has agents to show", false, &computers);
        return Ok(());
    };
    let id = computer["computer"].as_str().unwrap_or("").to_string();
    // the uses below, and the page's month of them, in one month
    super::computers::pin_month(api, computer["agents"][0]["owner"].as_str().unwrap_or_default())?;
    // the person connects Google (as another account than their sign-in here),
    // and reading their connections tells their computer
    s.workos.connect(email, crate::SWAP_CONNECTION, true);
    s.workos.label(email, crate::SWAP_CONNECTION, "their-google@gmail.test");
    let listed = shell(api, session, "GET", "/api/connections", None, &[])?;
    // what settings shows of an operator key's price: what a call is charged
    // ($0.005 at list, and the margin), never the list price
    let perplexity = listed.body["providers"].as_array().and_then(|l| l.iter().find(|p| p["provider"] == "perplexity")).cloned().unwrap_or_default();
    let google = listed.body["providers"].as_array().and_then(|l| l.iter().find(|p| p["provider"] == crate::SWAP_CONNECTION)).cloned().unwrap_or_default();
    s.ok(
        "an operator key's row says what its calls are charged ($0.0075 a call: its list price and the margin); a connection's says none",
        perplexity["charged"]["micros"].as_i64().zip(perplexity["charged"]["per"].as_i64()).is_some_and(|(m, per)| per >= 1 && m == 7_500 * per) && google.get("charged").is_none(),
        json!({ "perplexity": perplexity, "google": google }),
    );
    let replies = || {
        shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat"), None, &[])
            .ok()
            .and_then(|r| r.body["records"].as_array().cloned())
            .unwrap_or_default()
            .into_iter()
            .filter(|r| r["principal"] == lead_id.as_str() && r["body"]["text"].as_str().is_some_and(|t| t.starts_with("fetched")))
            .count()
    };
    let calls = [format!("fetch https://{}/gmail/v1/users/me/profile with ${}", crate::SWAP_CONNECTION_HOST, crate::SWAP_CONNECTION_ENV), "fetch https://api.perplexity.ai/search with $PERPLEXITY_API_KEY".to_string()];
    for (n, text) in calls.iter().enumerate() {
        shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": format!("conn-{n}"), "body": { "text": text } })), &[])?;
        s.eventually(std::time::Duration::from_secs(60), || replies() > n);
    }
    let counted = s.eventually(wait, || {
        shell(api, session, "GET", "/api/ledger/uses", None, &[]).is_ok_and(|r| r.body["uses"].as_array().is_some_and(|l| l.len() >= 2))
    });
    b.reload(page)?;
    let row = |p: &str| format!("#settings-connections [data-provider={p:?}]");
    // each row: its provider, kind, state, agents allowed, and uses
    let rows = "[...document.querySelectorAll('#settings-connections [data-provider]')].map((r) => [r.dataset.provider, r.dataset.kind, r.dataset.state, \
                r.querySelectorAll('[data-agent][aria-pressed=true]').length, [...r.querySelectorAll('[data-use]')].map((u) => [u.dataset.use, Number(u.dataset.calls), Number(u.dataset.micros)])])";
    let shown = b.until(page, &format!("document.querySelectorAll('#settings-connections [data-provider]').length === {} && !!document.querySelector('{} [data-use]')", crate::SWAP_KEYS.len() + 8, row("perplexity")), wait);
    let got = b.eval(page, rows)?;
    let of = |p: &str| got.as_array().and_then(|l| l.iter().find(|r| r[0] == p)).cloned().unwrap_or(Value::Null);
    let perplexity_charge = 7_500; // $0.005 a call at list, and the margin
    s.ok(
        "settings' Connections lists every provider, one row each, its kind and the person's state: Google connected, the operator's keys offered, own keys not set",
        shown
            && of(crate::SWAP_CONNECTION)[1] == "connection"
            && of(crate::SWAP_CONNECTION)[2] == "connected"
            && crate::SWAP_KEYS.iter().all(|(k, _, _)| of(k)[1] == "operator" && of(k)[2] == "offered")
            && of(crate::SWAP_OWN)[1] == "own"
            && of(crate::SWAP_OWN)[2] == "not_set"
            && of(crate::SWAP_ROUTER)[1] == "own"
            && of(crate::SWAP_ROUTER)[2] == "not_set",
        &got,
    );
    s.ok("each row names which agents may use it: all of them, by default", got.as_array().is_some_and(|l| l.iter().all(|r| r[3] == agents.len())), &got);
    // each row's tile: its provider, its letter, and whether it holds a mark
    // filled with the tile's own text colour, unstroked (provider-marks.js)
    let tiles = b.eval(
        page,
        "[...document.querySelectorAll('#settings-connections [data-provider] .provider-tile')].map((t) => { const m = t.querySelector('svg.provider-mark path'); \
         return [t.closest('[data-provider]').dataset.provider, t.textContent, !!m && getComputedStyle(m).fill === getComputedStyle(t).color && getComputedStyle(m).stroke === 'none']; })",
    )?;
    let tile = |p: &str| tiles.as_array().and_then(|l| l.iter().find(|r| r[0] == p)).cloned().unwrap_or(Value::Null);
    let marked = ["google", "openrouter", "x", "perplexity", "google-places", "elevenlabs"];
    let lettered = [("firecrawl", "F"), ("fal", "F"), ("browser-use", "B"), ("xai", "x"), (crate::SWAP_OWN, "E")];
    s.ok(
        "a provider with a mark shows it in its tile, in the theme's text colour, and no letter; one without keeps its name's first letter",
        marked.iter().all(|p| tile(p) == json!([p, "", true])) && lettered.iter().all(|(p, l)| tile(p) == json!([p, l, false])),
        &tiles,
    );
    let accounts = b.eval(page, "[...document.querySelectorAll('#settings-connections [data-account]')].map((a) => [a.closest('[data-provider]').dataset.provider, a.textContent])")?;
    s.ok("a connection's row names the account it is connected to, and no other row names one", accounts == json!([[crate::SWAP_CONNECTION, "their-google@gmail.test"]]), &accounts);
    // each note: its row, its text, and whether it is in the row's sheet
    // (never on its card: Paul, 2026-11-20)
    const NOTES: &str = "[...document.querySelectorAll('#settings-connections .provider-note')].map((n) => [n.closest('[data-provider]').dataset.provider, n.textContent, !!n.closest('dialog.provider-sheet')])";
    let notes = b.eval(page, NOTES)?;
    s.ok(
        "a row whose catalog row has a note says it in its sheet and not on its card (Google's, connected); a row without one says none",
        notes == json!([[crate::SWAP_CONNECTION, crate::SWAP_CONNECTION_NOTE, true]]),
        &notes,
    );
    s.ok(
        "and this month's use by agent: a connection's calls counted, an operator key's with its cost",
        counted && of(crate::SWAP_CONNECTION)[4] == json!([[lead, 1, 0]]) && of("perplexity")[4] == json!([[lead, 1, perplexity_charge]]),
        &got,
    );
    b.eval(page, "(document.getElementById('settings-connections').scrollIntoView(), true)")?;
    // the lane's pictures so far are there: `dir` would start it afresh;
    // this month's use, read from the person's ledger, on the cards and,
    // by agent, in a key's sheet, at 1280 and 390 px
    let _ = b.screenshot(page, &s.scratch.join("shell-ui/desktop-connections.png"));
    sheet_of(b, page, &row("perplexity"))?;
    let _ = b.screenshot(page, &s.scratch.join("shell-ui/desktop-connections-sheet.png"));
    close_sheets(b, page)?;
    b.viewport(page, 390, 844, true)?;
    b.eval(page, &format!("(document.querySelector('{}').scrollIntoView(), true)", row("perplexity")))?;
    let _ = b.screenshot(page, &s.scratch.join("shell-ui/phone-390-connections.png"));
    sheet_of(b, page, &row("perplexity"))?;
    let _ = b.screenshot(page, &s.scratch.join("shell-ui/phone-390-connections-sheet.png"));
    close_sheets(b, page)?;
    b.viewport(page, 1280, 800, false)?;
    b.eval(page, "(document.getElementById('settings-connections').scrollIntoView(), true)")?;
    // a press narrows that agent from that provider, and the page says so
    b.eval(page, &format!("document.querySelector('{} [data-agent={lead:?}]').click(), true", row("perplexity")))?;
    let narrowed = b.until(page, &format!("document.querySelector('{} [data-agent={lead:?}]')?.getAttribute('aria-pressed') === 'false'", row("perplexity")), wait);
    let view = shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[])?;
    let list = view.body["agents"].as_array().and_then(|l| l.iter().find(|a| a["fragment"] == lead.as_str())).map(|a| a["connections"].clone()).unwrap_or(Value::Null);
    let others: Vec<&str> = std::iter::once(crate::SWAP_CONNECTION).chain(crate::SWAP_KEYS.iter().map(|(k, _, _)| *k).filter(|k| *k != "perplexity")).chain([crate::SWAP_OWN, crate::SWAP_ROUTER, "e2e-oauth", crate::SEVERAL, crate::ORG_CONNECTION, crate::BASIC_CONNECTION, crate::SLACK_SHAPED]).collect();
    s.ok(
        "pressing an agent takes that provider from it (a narrowing of the rest), and the page says so",
        narrowed && list.as_array().is_some_and(|l| l.len() == others.len() && others.iter().all(|p| l.iter().any(|x| x == p))),
        &list,
    );
    b.eval(page, &format!("document.querySelector('{} [data-agent={lead:?}]').click(), true", row("perplexity")))?;
    let again = b.until(page, &format!("document.querySelector('{} [data-agent={lead:?}]')?.getAttribute('aria-pressed') === 'true'", row("perplexity")), wait);
    let view = shell(api, session, "GET", &format!("/api/computers/{id}"), None, &[])?;
    let back = view.body["agents"].as_array().and_then(|l| l.iter().find(|a| a["fragment"] == lead.as_str())).is_some_and(|a| a["connections"].is_null());
    s.ok("pressed again, it may use every provider again (null)", again && back, &view);
    stale_read_after_a_press_ui(s, api, b, page, session, chat, &lead, &row("perplexity"))?;
    // Disconnect: this row names no revocation endpoint, so settings says
    // where the person removes the access at the provider
    let google = row(crate::SWAP_CONNECTION);
    sheet_of(b, page, &google)?;
    b.click(page, &format!("{google} [data-action=disconnect]"))?;
    let off = b.until(
        page,
        &format!("document.querySelector('{google}')?.dataset.state === 'not_connected' && !document.querySelector('{google} [data-action=disconnect]') && !document.getElementById('notice').hidden && document.getElementById('notice').innerText.includes('may still list')"),
        wait,
    );
    let said = b.eval(page, "document.getElementById('notice').innerText")?;
    s.ok("Disconnect takes a connection away at Pipes; settings shows it not connected, and, unrevoked, says where its access is removed at the provider", off && !s.workos.holds(email, crate::SWAP_CONNECTION), &said);
    let notes = b.eval(page, NOTES)?;
    s.ok("not connected, Google's sheet still says its note, and still no other row says one", notes == json!([[crate::SWAP_CONNECTION, crate::SWAP_CONNECTION_NOTE, true]]), &notes);
    // connected again for the checks after, the computer told by a read: its
    // disconnect's fence lifted as a connect known to import lifts it (the
    // row has no `connection_oauth` here: the registry's lever)
    s.workos.connect(email, crate::SWAP_CONNECTION, true);
    let hook = api.unsigned("POST", "/api/test/registry", Some(&json!({ "signins": { "unfenceConnection": { "email": email, "provider": crate::SWAP_CONNECTION } } })))?;
    anyhow::ensure!(hook.status == 200, "lift the fence: {hook}");
    shell(api, session, "GET", "/api/connections", None, &[])?;
    partial_grant_ui(s, api, b, page, session, email)?;
    several_accounts_ui(s, api, b, page, session, email, &lead, &id)?;
    close_sheets(b, page)
}

/// A provider's sheet (its card's Connections design: the card opens it,
/// modally), open over settings for the mouse to press in, any other closed.
fn sheet_of(b: &mut Browser, page: &Page, row: &str) -> Result<()> {
    b.eval(page, &format!("(() => {{ for (const d of document.querySelectorAll('dialog.provider-sheet[open]')) if (!d.closest({row:?})) d.close(); const d = document.querySelector('{row} dialog'); if (d && !d.open) document.querySelector('{row} [data-action=open]').click(); return true; }})()"))?;
    anyhow::ensure!(b.until(page, &format!("!!document.querySelector('{row} dialog')?.open"), std::time::Duration::from_secs(10)), "{row}'s sheet opened");
    Ok(())
}

/// Settings with no provider's sheet open, for what presses the page after.
fn close_sheets(b: &mut Browser, page: &Page) -> Result<()> {
    b.eval(page, "(document.querySelectorAll('dialog.provider-sheet[open]').forEach((d) => d.close()), true)")?;
    Ok(())
}

/// A connection the person allowed only part of (Google's granular
/// consent: they unticked a box): its row says what they did not allow,
/// in words, with a Reconnect to add it, which goes through the provider's
/// page again; connected with all of it, the row says nothing is missing.
/// It is disconnected again for the checks after.
fn partial_grant_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, email: &str) -> Result<()> {
    const PARTIAL: &str = "e2e-oauth";
    let wait = std::time::Duration::from_secs(30);
    let row = format!("#settings-connections [data-provider={PARTIAL:?}]");
    s.workos.connect(email, PARTIAL, true);
    s.workos.grant(email, PARTIAL, &["mail.read", "openid"]);
    b.reload(page)?;
    let shown = b.until(page, &format!("document.querySelector('{row}')?.dataset.state === 'connected' && !!document.querySelector('{row} .provider-missing')"), wait);
    let said = b.eval(page, &format!("[document.querySelector('{row} .provider-missing')?.textContent ?? null, document.querySelector('{row} [data-action=reconnect]')?.textContent ?? null, document.querySelectorAll('#settings-connections .provider-missing').length]"))?;
    s.ok(
        "a connection the person allowed only part of says in its row what they did not allow, with a Reconnect to add it; no other row says any is missing",
        shown && said == json!(["Not allowed: files.read", "Reconnect to add", 1]),
        &said,
    );
    let windows = b.pages()?.len();
    sheet_of(b, page, &row)?;
    b.click(page, &format!("{row} [data-action=reconnect]"))?;
    let callback = format!("/api/connections/{PARTIAL}/callback");
    let mut popup = None;
    let came_back = s.eventually(wait, || {
        popup = b.pages().ok().filter(|l| l.len() > windows).and_then(|l| l.into_iter().find(|(_, url)| url.contains(&callback)).map(|(id, _)| id));
        popup.is_some()
    });
    let connected = match &popup {
        Some(id) => {
            let p = b.attach(id)?;
            let connected = b.until(&p, "document.body?.innerText.includes('is connected')", wait);
            b.close(p)?;
            connected
        }
        None => false,
    };
    b.reload(page)?;
    let whole = b.until(page, &format!("document.querySelector('{row}')?.dataset.state === 'connected' && !!document.querySelector('{row} [data-action=disconnect]') && !document.querySelector('{row} .provider-missing') && !document.querySelector('{row} [data-action=reconnect]')"), wait);
    s.ok(
        "Reconnect to add goes through the provider's page again, and connected with all of it the row says nothing is missing and offers no reconnect",
        came_back && connected && whole && s.workos.scopes(email, PARTIAL) == ["mail.read", "files.read", "openid"],
        json!({ "cameBack": came_back, "connected": connected, "whole": whole, "scopes": s.workos.scopes(email, PARTIAL) }),
    );
    access_ui(s, api, b, page, session, email, PARTIAL)
}

/// A connection's access in its sheet (docs/pipes-browser-binding.md,
/// Access): connected read only, it says so and offers Allow changes,
/// which goes through the provider's page asking for read and write; then
/// it says read and write and how to go back, and offers it no more; not
/// connected, a connect for each access, the person's to pick. `provider`
/// is connected read only, all of it granted, and is disconnected again
/// for the checks after.
fn access_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, email: &str, provider: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let row = format!("#settings-connections [data-provider={provider:?}]");
    let said = b.eval(page, &format!("[document.querySelector('{row} .provider-access')?.textContent ?? null, document.querySelector('{row} [data-action=allow-changes]')?.textContent ?? null, document.querySelector('{row} .provider-access-how')?.textContent ?? null]"))?;
    // a provider whose app an admin installs first (its row's `install`):
    // its install page, beside a connect alone, each as [its row, its words
    // are "Install in <its name>", where it goes, opened apart]
    const INSTALLS: &str = "[...document.querySelectorAll('#settings-connections [data-action=install]')].map((a) => { const r = a.closest('[data-provider]'); \
         return [r.dataset.provider, a.textContent === `Install in ${r.querySelector('.provider-name').textContent}`, a.getAttribute('href'), a.target, a.rel]; })";
    let installs_connected = b.eval(page, INSTALLS)?;
    sheet_of(b, page, &row)?;
    let (came_back, connected) = connected_in_window(s, b, page, &format!("{row} [data-action=allow-changes]"), provider)?;
    b.reload(page)?;
    let changed = b.until(page, &format!("document.querySelector('{row} .provider-access')?.dataset.access === 'write' && !document.querySelector('{row} [data-action=allow-changes]') && !!document.querySelector('{row} .provider-access-how')"), wait);
    let now = b.eval(page, &format!("[document.querySelector('{row} .provider-access')?.textContent ?? null, document.querySelector('{row} .provider-access-how')?.textContent ?? null]"))?;
    s.ok(
        "connected read only, a connection says so and offers Allow changes, which asks for read and write through the provider's page; then it says read and write, and how to make it read only again, and offers no Allow changes",
        said == json!(["Read only", "Allow changes", null]) && came_back && connected && changed && s.workos.scopes(email, provider) == ["mail.read", "files.read", "mail.send", "openid"]
            && now == json!(["Read and write", "To make it read only again, disconnect it, then connect it read only."]),
        json!({ "before": said, "cameBack": came_back, "connected": connected, "after": now, "scopes": s.workos.scopes(email, provider) }),
    );
    let off = shell(api, session, "DELETE", &format!("/api/connections/{provider}"), None, &[])?;
    anyhow::ensure!(off.status == 200, "disconnect {provider} after its checks: {off}");
    b.reload(page)?;
    let offered = b.until(page, &format!("document.querySelector('{row}')?.dataset.state === 'not_connected' && document.querySelectorAll('{row} [data-action=connect]').length === 2"), wait);
    let buttons = b.eval(page, &format!("[...document.querySelectorAll('{row} [data-action=connect]')].map((b) => [b.dataset.access, b.textContent])"))?;
    s.ok(
        "not connected, a connection offers a connect for each access, read only and read and write: the person picks, never the platform",
        offered && buttons == json!([["read", "Connect read only"], ["write", "Connect read and write"]]),
        &buttons,
    );
    let installs = b.eval(page, INSTALLS)?;
    let page_at = format!("{}{}?response_type=install&client_id=mock-connection-client", s.workos.url, fragment_fakes::workos::INSTALL_PATH);
    s.ok(
        "a connection whose row names an install page links to it beside its connect, in a window of its own, with the client's id; connected, it shows none, and no other row shows one",
        installs_connected == json!([]) && installs == json!([[provider, true, page_at, "_blank", "noopener"]]),
        json!({ "connected": installs_connected, "notConnected": installs }),
    );
    // its sheet, the install page beside its connects, at 1280 and 390 px
    sheet_of(b, page, &row)?;
    let _ = b.screenshot(page, &s.scratch.join("shell-ui/desktop-connection-install.png"));
    close_sheets(b, page)?;
    b.viewport(page, 390, 844, true)?;
    b.eval(page, &format!("(document.querySelector('{row}').scrollIntoView(), true)"))?;
    sheet_of(b, page, &row)?;
    let _ = b.screenshot(page, &s.scratch.join("shell-ui/phone-390-connection-install.png"));
    close_sheets(b, page)?;
    b.viewport(page, 1280, 800, false)?;
    // a read-only-only connection: one Connect button (read), and connected it says Read only with no Allow changes
    let ro = format!("#settings-connections [data-provider={:?}]", crate::SLACK_SHAPED);
    let ro_buttons = b.eval(page, &format!("[...document.querySelectorAll('{ro} [data-action=connect]')].map((b) => [b.dataset.access, b.textContent])"))?;
    sheet_of(b, page, &ro)?;
    let (ro_back, ro_connected) = connected_in_window(s, b, page, &format!("{ro} [data-action=connect]"), crate::SLACK_SHAPED)?;
    b.reload(page)?;
    let ro_done = b.until(page, &format!("document.querySelector('{ro}')?.dataset.state === 'connected'"), wait);
    let ro_said = b.eval(page, &format!("[document.querySelector('{ro} .provider-access')?.textContent ?? null, document.querySelector('{ro} [data-action=allow-changes]')?.textContent ?? null, document.querySelector('{ro} .provider-access-how')?.textContent ?? null]"))?;
    s.ok(
        "a read-only connection offers one Connect button (read), and connected says Read only with no Allow changes",
        ro_buttons == json!([["read", "Connect"]]) && ro_back && ro_connected && ro_done && ro_said == json!(["Read only", null, null]),
        json!({ "buttons": ro_buttons, "cameBack": ro_back, "connected": ro_connected, "done": ro_done, "said": ro_said }),
    );
    let off = shell(api, session, "DELETE", &format!("/api/connections/{}", crate::SLACK_SHAPED), None, &[])?;
    anyhow::ensure!(off.status == 200, "disconnect {} after its checks: {off}", crate::SLACK_SHAPED);
    b.reload(page)?;
    anyhow::ensure!(b.until(page, &format!("document.querySelector('{ro}')?.dataset.state === 'not_connected'"), wait), "disconnected read-only row");
    Ok(())
}

/// A press of `button` that opens the provider's page in a window of its
/// own, and that window back at `provider`'s callback saying it connected:
/// (came back, connected). The window is closed.
fn connected_in_window(s: &mut Suite, b: &mut Browser, page: &Page, button: &str, provider: &str) -> Result<(bool, bool)> {
    let wait = std::time::Duration::from_secs(30);
    let windows = b.pages()?.len();
    b.click(page, button)?;
    let callback = format!("/api/connections/{provider}/callback");
    let mut popup = None;
    let came_back = s.eventually(wait, || {
        popup = b.pages().ok().filter(|l| l.len() > windows).and_then(|l| l.into_iter().find(|(_, url)| url.contains(&callback)).map(|(id, _)| id));
        popup.is_some()
    });
    let connected = match &popup {
        Some(id) => {
            let p = b.attach(id)?;
            let connected = b.until(&p, "document.body?.innerText.includes('is connected')", wait);
            b.close(p)?;
            connected
        }
        None => false,
    };
    Ok((came_back, connected))
}

/// A connection that takes several accounts (`crate::SEVERAL`): its row
/// lists each account, with its label, state, what it was not allowed
/// (with a Reconnect to add) and its own Disconnect; Add another, through
/// the provider's page, adds one; with two, each agent allowed gets a
/// choice of which it uses, Default first, which persists; a saved choice
/// that needs reconnecting is shown as it is, and may be changed back to
/// Default; and one account disconnected leaves the other, with no choice
/// left to make. Its accounts are disconnected again for the checks after.
#[allow(clippy::too_many_arguments)]
fn several_accounts_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, email: &str, lead: &str, computer: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let several = crate::SEVERAL;
    let row = format!("#settings-connections [data-provider={several:?}]");
    let pick = format!("{row} select.provider-account-pick[data-agent={lead:?}]");
    s.workos.connect(email, several, true);
    s.workos.label(email, several, "work@oauth.test");
    s.workos.grant(email, several, &["mail.read", "openid"]);
    b.reload(page)?;
    let shown = b.until(page, &format!("document.querySelectorAll('{row} .provider-account-row').length === 1"), wait);
    let one = b.eval(
        page,
        &format!(
            "[...document.querySelectorAll('{row} .provider-account-row')].map((a) => [a.querySelector('.provider-account')?.textContent, a.dataset.state, a.querySelector('.provider-missing')?.textContent ?? null, a.querySelector('[data-action=reconnect]')?.textContent ?? null, a.querySelector('[data-action=disconnect]')?.textContent ?? null]).concat([[document.querySelector('{row} [data-action=add-account]')?.textContent ?? null, document.querySelectorAll('{row} select').length, document.querySelectorAll('{row} [data-action=add-account]').length, document.querySelectorAll('{row} .provider-access, {row} [data-action=allow-changes]').length]])"
        ),
    )?;
    s.ok(
        "a connection that takes several accounts lists each in its row: its label, state, what it was not allowed with a Reconnect to add, and its own Disconnect; the head offers one Add account (its provider has no read-only scope: one access, none said, no Allow changes); with one account, no agent is asked which",
        shown && one == json!([["work@oauth.test", "connected", "Not allowed: files.read", "Reconnect to add", "Disconnect"], ["Add account", 0, 1, 0]]),
        &one,
    );
    sheet_of(b, page, &row)?;
    let (came_back, connected) = connected_in_window(s, b, page, &format!("{row} [data-action=add-account]"), several)?;
    b.reload(page)?;
    let two = b.until(page, &format!("document.querySelectorAll('{row} .provider-account-row').length === 2 && !!document.querySelector('{pick}')"), wait);
    let held = s.workos.accounts(email, several);
    let ids: Vec<String> = held.iter().map(|a| a.id.clone()).collect();
    let choice = b.eval(page, &format!("((p) => [p?.getAttribute('aria-label') ?? null, p?.value ?? null, [...(p?.options ?? [])].map((o) => o.value)])(document.querySelector('{pick}'))"))?;
    s.ok(
        "Add another goes through the provider's page and adds an account; with two, each agent allowed is asked which it uses, Default (the oldest connected) chosen and first, then each account",
        came_back && connected && two && held.len() == 2 && choice[0].as_str().is_some_and(|l| l.ends_with("'s default E2e Several account")) && choice[1] == "" && choice[2] == json!(["", ids[0], ids[1]]),
        json!({ "choice": choice, "held": ids }),
    );
    anyhow::ensure!(ids.len() == 2, "{several} holds two accounts for the checks after: {ids:?}");
    // FIN-184 UI checks: nicknames, Make default, per-agent account toggle chips
    // (and allowlist-bounded default dropdown), plus 1280/390 light/dark shots.
    sheet_of(b, page, &row)?;
    let set_nick = |b: &mut Browser, page: &Page, id: &str, value: &str| -> Result<bool> {
        let item = format!("{row} [data-account-id={id:?}]");
        b.click(page, &format!("{item} [data-action=nickname]"))?;
        anyhow::ensure!(b.until(page, &format!("!document.querySelector('{item} .provider-nickname-form')?.hidden"), wait), "nickname form opened for {id}");
        b.eval(
            page,
            &format!(
                "(() => {{ const f = document.querySelector('{item} .provider-nickname-form'); const i = f.querySelector('input'); i.value = {value:?}; f.requestSubmit(); return true; }})()"
            ),
        )?;
        Ok(b.until(page, &format!("document.querySelector('{item} .provider-account-nickname')?.textContent === {value:?}"), wait))
    };
    let nick_0 = set_nick(b, page, &ids[0], "Work")?;
    let nick_1 = set_nick(b, page, &ids[1], "Personal")?;
    b.click(page, &format!("{row} [data-account-id={:?}] [data-action=set-default]", ids[1]))?;
    let made_default = b.until(
        page,
        &format!("!!document.querySelector('{row} [data-account-id={:?}] [data-default=true]') && !!document.querySelector('{row} [data-account-id={:?}] [data-action=set-default]')", ids[1], ids[0]),
        wait,
    );
    s.ok(
        "an owner can nickname accounts and pick a default in Settings, and both persist across reload",
        nick_0 && nick_1 && made_default,
        json!({ "nick0": nick_0, "nick1": nick_1, "madeDefault": made_default }),
    );
    // Capture real 1280px and 390px light/dark screenshots of the multi-account sheet
    let shots = s.scratch.join("shell-ui");
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(page, width, height, mobile)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(page, scheme)?;
            std::thread::sleep(std::time::Duration::from_millis(400));
            let _ = b.screenshot(page, &shots.join(format!("multi-accounts-{width}-{scheme}.png")));
        }
    }
    b.color_scheme(page, "light")?;
    b.viewport(page, 1280, 800, false)?;
    std::thread::sleep(std::time::Duration::from_millis(400));
    // Per-agent account toggle chips: narrow to Work only, verify accountSets & hidden single-account dropdown, then restore
    let agent_sets = || -> Value {
        shell(api, session, "GET", &format!("/api/computers/{computer}"), None, &[])
            .ok()
            .and_then(|v| v.body["agents"].as_array().and_then(|l| l.iter().find(|a| a["fragment"] == lead)).map(|a| a["accountSets"][several].clone()))
            .unwrap_or(Value::Null)
    };
    let chip_1 = format!("{row} button.provider-account-chip[data-agent={lead:?}][data-account-id={:?}]", ids[1]);
    b.click(page, &chip_1)?;
    let narrowed_ui = b.until(
        page,
        &format!("document.querySelector('{chip_1}')?.getAttribute('aria-pressed') === 'false'"),
        wait,
    );
    let pick_hidden = b.eval(page, &format!("!document.querySelector('{pick}')"))?;
    let last_chip_disabled = b.eval(page, &format!("!!document.querySelector('{row} button.provider-account-chip[data-agent={lead:?}][data-account-id={:?}]')?.disabled", ids[0]))?;
    let narrowed_stored = s.eventually(wait, || agent_sets() == json!([ids[0]]));
    let _ = b.screenshot(page, &shots.join("multi-accounts-narrowed-1280-light.png"));
    b.click(page, &chip_1)?;
    let restored_ui = b.until(
        page,
        &format!("document.querySelector('{chip_1}')?.getAttribute('aria-pressed') === 'true' && !!document.querySelector('{pick}')"),
        wait,
    );
    let restored_stored = s.eventually(wait, || agent_sets().is_null());
    s.ok(
        "per-agent account chips narrow an agent's allowed accounts (hiding the redundant default dropdown and locking the last active chip) and clear back to all accounts when re-enabled",
        narrowed_ui && narrowed_stored && pick_hidden == json!(true) && last_chip_disabled == json!(true) && restored_ui && restored_stored,
        json!({ "narrowedUi": narrowed_ui, "pickHidden": pick_hidden, "lastChipDisabled": last_chip_disabled, "restoredUi": restored_ui, "sets": agent_sets() }),
    );
    // Reset nicknames and owner default back to ids[0] for the legacy pick checks below
    let r0 = shell(api, session, "PUT", &format!("/api/connections/{several}/accounts/{}", ids[0]), Some(&json!({ "nickname": null, "default": true })), &[])?;
    let r1 = shell(api, session, "PUT", &format!("/api/connections/{several}/accounts/{}", ids[1]), Some(&json!({ "nickname": null })), &[])?;
    anyhow::ensure!(r0.status == 200 && r1.status == 200, "reset multi-account prefs: {r0}; {r1}");
    b.reload(page)?;
    anyhow::ensure!(b.until(page, &format!("!!document.querySelector('{pick}')"), wait), "reloaded after resetting multi-account prefs");
    b.eval(page, &format!("((p) => (p.value = {:?}, p.dispatchEvent(new Event('change')), true))(document.querySelector('{pick}'))", ids[1]))?;
    let agent_uses = || -> Value {
        shell(api, session, "GET", &format!("/api/computers/{computer}"), None, &[])
            .ok()
            .and_then(|v| v.body["agents"].as_array().and_then(|l| l.iter().find(|a| a["fragment"] == lead)).map(|a| a["accounts"][several].clone()))
            .unwrap_or(Value::Null)
    };
    let stored = s.eventually(wait, || agent_uses() == ids[1].as_str());
    b.reload(page)?;
    let kept = b.until(page, &format!("document.querySelector('{pick}')?.value === {:?}", ids[1]), wait);
    s.ok("the agent's choice is its computer's, and settings shows it chosen when read again", stored && kept, json!({ "uses": agent_uses() }));
    // the account it chose comes to need reconnecting: shown as it is, never
    // as the other, and Default takes the agent back
    s.workos.authorize_account(email, several, &ids[1], false);
    b.reload(page)?;
    let shown = b.until(page, &format!("document.querySelector('{row} [data-account-id={:?}]')?.dataset.state === 'needs_reauthorization' && document.querySelector('{pick}')?.value === {:?}", ids[1], ids[1]), wait);
    let said = b.eval(page, &format!("((p) => p?.selectedOptions[0]?.textContent ?? null)(document.querySelector('{pick}'))"))?;
    s.ok(
        "a saved choice that needs reconnecting is shown as it is stored, saying so, with Default and the other account to change to",
        shown && said.as_str().is_some_and(|t| t.ends_with("(needs reconnecting)")),
        &said,
    );
    b.eval(page, &format!("((p) => (p.value = '', p.dispatchEvent(new Event('change')), true))(document.querySelector('{pick}'))"))?;
    let reset = s.eventually(wait, || agent_uses().is_null());
    b.reload(page)?;
    let default = b.until(page, &format!("document.querySelector('{pick}')?.value === ''"), wait);
    s.ok("Default takes the agent back to the oldest connected account: its choice cleared, and still offered with two accounts", reset && default, json!({ "uses": agent_uses() }));
    s.workos.authorize_account(email, several, &ids[1], true);
    b.reload(page)?;
    let off = format!("{row} [data-account-id={:?}] [data-action=disconnect]", ids[1]);
    anyhow::ensure!(b.until(page, &format!("document.querySelector('{row} [data-account-id={:?}]')?.dataset.state === 'connected' && !!document.querySelector('{off}')", ids[1]), wait), "{several}'s second account connected again in settings");
    sheet_of(b, page, &row)?;
    b.click(page, &format!("{row} [data-account-id={:?}] [data-action=disconnect]", ids[1]))?;
    let left = b.until(page, &format!("document.querySelectorAll('{row} .provider-account-row').length === 1 && !document.querySelector('{pick}') && document.querySelector('{row}')?.dataset.state === 'connected'"), wait);
    let held = s.workos.accounts(email, several);
    s.ok(
        "an account's own Disconnect takes it alone away: the other stays connected, and with one left no agent is asked which",
        left && held.len() == 1 && held[0].id == ids[0],
        json!({ "held": held.iter().map(|a| a.id.clone()).collect::<Vec<_>>() }),
    );
    let cleared = shell(api, session, "PUT", &format!("/api/computers/{computer}/agents/{lead}/accounts/{several}"), Some(&json!({ "account": null })), &[])?;
    let off = shell(api, session, "DELETE", &format!("/api/connections/{several}"), None, &[])?;
    anyhow::ensure!(cleared.status == 200 && off.status == 200, "{several}'s accounts cleared after its checks: {cleared}; {off}");
    Ok(())
}

/// Screenshots of settings' row `row` (an own key's), at 1280 px and at
/// 390 px as a phone's, named `<name>-<width>.png` in `shots`, any dialog
/// an earlier step left open closed first; the page left at 1280 by 800,
/// as the lane runs it.
fn own_key_shots(b: &mut Browser, page: &Page, row: &str, shots: &std::path::Path, name: &str) -> Result<()> {
    b.eval(page, "(document.querySelectorAll('dialog[open]').forEach((d) => d.close()), true)")?;
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(page, width, height, mobile)?;
        b.eval(page, &format!("(document.querySelector('{row}')?.scrollIntoView({{ block: 'center' }}), true)"))?;
        let _ = b.screenshot(page, &shots.join(format!("{name}-{width}.png")));
    }
    b.viewport(page, 1280, 800, false)
}

/// Two loads of settings at once (#441): the first one's read of the
/// connections answered (no key yet) and held, the person's own key saved,
/// and settings opened again, which show it set; the first then let go and
/// finished (`HELD_SETTLED`), the row still says set, and the page is still
/// the second load's: an older load never draws over a newer one. The key
/// is taken away again for the checks after.
fn settings_race_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let row = format!("#settings-connections [data-provider={:?}]", crate::SWAP_OWN);
    let state = format!("document.querySelector('{row}')?.dataset.state");
    anyhow::ensure!(b.until(page, &format!("location.pathname === '/settings' && {state} === 'not_set'"), wait), "settings show {} not set", crate::SWAP_OWN);
    b.eval(page, &hold("GET", "^/api/connections$", Hold::Answer))?;
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let held = b.until(page, "!!window.__held.release", wait);
    let key = format!("/api/connections/{}/key", crate::SWAP_OWN);
    let saved = shell(api, session, "PUT", &key, Some(&json!({ "key": "mail-race-e2e-55aa" })), &[])?;
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let newer = b.until(page, &format!("{state} === 'set'"), wait);
    b.eval(page, "(window.__held.newer = document.querySelector('#settings-page .settings-layout'), window.__held.release?.(), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let after = b.eval(page, &format!("({{ state: {state} ?? null, same: document.querySelector('#settings-page .settings-layout') === window.__held.newer }})"))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    // the row of an own key set, as its person's Vault holds it (M16), at 1280 and 390 px
    own_key_shots(b, page, &row, &s.scratch.join("shell-ui"), "own-key-set")?;
    s.ok(
        "two loads of settings at once: the older one, whose read of the connections said no key and answered last, draws nothing over the newer one; the row stays set",
        held && saved.status == 200 && newer && settled && after == json!({ "state": "set", "same": true }),
        json!({ "held": held, "saved": saved.status, "newer": newer, "settled": settled, "after": after }),
    );
    shell(api, session, "DELETE", &key, None, &[])?;
    b.reload(page)?;
    anyhow::ensure!(b.until(page, &format!("{state} === 'not_set'"), wait), "settings show {} not set again", crate::SWAP_OWN);
    Ok(())
}

/// A read of settings that fails on its way (#775: one `GET /api/seat` that
/// never reached the node left "Your seat could not be read." up for good).
/// Valid: settings say what could not be read, ask it again by themselves,
/// and show it once it answers, with no reload. The page's fetch fails its
/// next seat read as a dropped connection does (fetch's TypeError), and
/// passes every other call, and every seat read after it.
fn settings_read_again_ui(s: &mut Suite, b: &mut Browser, page: &Page) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let billing = "([...document.querySelectorAll('#settings-page .settings-section')].find((x) => x.querySelector('h2')?.textContent === 'Billing')?.innerText ?? '')";
    b.eval(
        page,
        "(() => { const real = window.fetch; window.__seatReads = 0; window.fetch = async (url, o) => { \
         if ((o?.method ?? 'GET') === 'GET' && String(url) === '/api/seat' && window.__seatReads++ === 0) throw new TypeError('Failed to fetch'); \
         return real(url, o); }; return true; })()",
    )?;
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let said = b.until(page, &format!("{billing}.includes('Your seat could not be read.')"), wait);
    let read = b.until(page, &format!("window.__seatReads > 1 && !{billing}.includes('could not be read') && {billing}.length > 'Billing'.length"), wait);
    let seen = b.eval(page, &format!("({{ reads: window.__seatReads, billing: {billing}, at: location.pathname + location.search }})"))?;
    // the page's own fetch again
    b.reload(page)?;
    anyhow::ensure!(b.until(page, "location.pathname === '/settings' && !!document.querySelector('#settings-page .settings-section')", wait), "settings again after the read checks");
    s.ok(
        "a seat read that fails on its way: settings say the seat could not be read, read it again by themselves, and show it once it answers, with no reload",
        said && read && seen["at"] == "/settings",
        &seen,
    );
    Ok(())
}

/// The shell's next `method` call whose path matches `re` (a regular
/// expression's source) refused at once, as a failing network's is: a 503
/// with a message. Every other call, and every one after it, as it is.
fn refuse_once(method: &str, re: &str) -> String {
    format!(
        "(() => {{ const real = window.fetch; const re = new RegExp({}); window.fetch = async (url, o) => {{ if (o?.method === {} && re.test(String(url))) {{ window.fetch = real; \
         return new Response(JSON.stringify({{ error: 'unavailable', message: 'refused for the test' }}), {{ status: 503, headers: {{ 'content-type': 'application/json' }} }}); }} return real(url, o); }}; return true; }})()",
        js(re),
        js(method)
    )
}

/// The shell's notice (`#notice`) as the person sees it: shown, inside the
/// viewport, and nothing over it (the point at its middle is its own); its
/// words, and where the person is.
const NOTICE_SEEN: &str = "(() => { const n = document.getElementById('notice'); const r = n.getBoundingClientRect(); const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); \
    const inside = r.width > 0 && r.height > 0 && r.top >= 0 && r.left >= 0 && r.bottom <= innerHeight && r.right <= innerWidth; \
    return { ok: n.checkVisibility() && inside && !!at && n.contains(at), text: n.innerText, box: [r.left, r.top, r.width, r.height].map(Math.round), width: innerWidth, height: innerHeight, \
      path: location.pathname, settings: !document.getElementById('settings-page').hidden }; })()";

/// On settings, an agent's chip under a connection whose save fails, then
/// pressed again: the failure is said over settings once they reload
/// ("That was not changed", in the viewport, the chip as it was; `shot`
/// taken then); the retry that works takes the provider from the agent and
/// the failure's notice away; a press more gives it back, for the checks
/// after. Whether the failure was said, and whether the retry cleared it,
/// with what was seen.
fn chip_retried(b: &mut Browser, page: &Page, chip: &str, shot: &std::path::Path, wait: std::time::Duration) -> Result<(bool, bool, Value)> {
    let pressed = |state: &str| format!("document.querySelector({})?.getAttribute('aria-pressed') === {}", js(chip), js(state));
    let press = format!("(document.querySelector({}).click(), true)", js(chip));
    b.eval(page, &refuse_once("PUT", "/agents/[^/]+/connections$"))?;
    b.eval(page, &press)?;
    let told = format!("(() => {{ const v = {NOTICE_SEEN}; return v.ok && v.text.startsWith('That was not changed') && v.path === '/settings' && v.settings && {}; }})()", pressed("true"));
    let refused = b.until(page, &told, wait);
    let failed = b.eval(page, NOTICE_SEEN)?;
    let _ = b.screenshot(page, shot);
    b.eval(page, &press)?;
    let retried = b.until(page, &format!("{} && document.getElementById('notice').hidden", pressed("false")), wait);
    let after = b.eval(page, NOTICE_SEEN)?;
    b.eval(page, &press)?;
    let back = b.until(page, &format!("{} && document.getElementById('notice').hidden", pressed("true")), wait);
    Ok((refused, retried && back, json!({ "failed": failed, "retried": after, "back": back })))
}

/// The shell's own notice where the person is (#436), never in a place
/// settings hide: on settings, the agent chip's failed save is said over
/// them, in the viewport, and a retry that works takes it away, on a
/// desktop and a phone (375 px); over a chat, an archive that failed is
/// said too; each place's notice is its own (the chat's clears for
/// settings, settings' for the chat), and a reload on settings shows no
/// Loading… left over the page.
fn notice_ui(s: &mut Suite, b: &mut Browser, page: &Page, chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let chip = "#settings-connections [data-provider=\"perplexity\"] [data-agent]";
    let (desk, retried, seen) = chip_retried(b, page, chip, &shots.join("desktop-settings-notice.png"), wait)?;
    s.ok("on settings, an agent's chip whose save fails says That was not changed over settings, in the viewport, on a desktop; the chip as it was", desk, &seen["failed"]);
    s.ok("pressed again, its save works: the chip says so, and the failure's notice is gone", retried, &seen);
    open_row(b, page, chat, wait)?;
    let left = b.eval(page, "document.getElementById('notice').hidden")?;
    b.eval(page, &refuse_once("PUT", "/archived$"))?;
    b.eval(page, "(document.getElementById('chat-options').click(), true)")?;
    let archive = b.until(page, "[...document.querySelectorAll('#menu button')].some((b) => b.textContent === 'Archive')", wait) && menu_item(b, page, "Archive")?;
    let told = format!("(() => {{ const v = {NOTICE_SEEN}; return v.ok && v.text.startsWith('It was not archived') && v.path === '/' && !v.settings; }})()");
    let in_chat = archive && b.until(page, &told, wait);
    let seen = b.eval(page, NOTICE_SEEN)?;
    s.ok("then a chat opened takes settings' notice away, and an archive that fails there says so over the chat, in the viewport", left == true && in_chat, json!({ "cleared": left, "seen": seen }));
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let gone = b.until(page, &format!("location.pathname === '/settings' && !!document.querySelector({}) && document.getElementById('notice').hidden", js(chip)), wait);
    s.ok("and settings opened from there leave the chat's notice with the chat", gone, b.eval(page, NOTICE_SEEN)?);
    b.viewport(page, 375, 812, true)?;
    b.reload(page)?;
    let loaded = b.until(page, &format!("location.pathname === '/settings' && !!document.querySelector({}) && document.getElementById('notice').hidden", js(chip)), wait);
    let (phone, retried, seen) = chip_retried(b, page, chip, &shots.join("phone-375-settings-notice.png"), wait)?;
    s.ok(
        "on a phone (375 px), settings reloaded show no Loading… over them, the chip's failed save is said over settings, in the viewport, and a retry that works takes it away",
        loaded && phone && retried,
        json!({ "loaded": loaded, "seen": seen }),
    );
    b.viewport(page, 1280, 800, false)?;
    notice_late_ui(s, b, page, chat)
}

/// A Vault ask from the agent of the chat open (FIN-1056), as its owner
/// sees it: its card docked over the chat, just above where they type,
/// never in the band, the chat keeping room for it (`dock-at`, `dock`:
/// frame-messages.js), in dark, light and a phone's width; Save to Vault
/// from it says "<name> saved to your Vault" a moment, then the card goes and
/// the chat's room closes. Then one asked while settings are open: in the
/// band there, docked once its chat is opened, folded away on Decline.
/// Starts and ends on settings, nothing asked.
fn vault_dock_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let name = "e2e-dock-github";
    open_row(b, page, chat, wait)?;
    let posted = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "vault-dock-ask", "body": { "text": format!("vault-ask-nowait {name} api.github.com Read your repos") } })), &[])?;
    let card = format!("document.querySelector('#ask-dock:not([hidden]) .ask-card')?.innerText.includes({})", js(name));
    let rose = b.until(page, &card, std::time::Duration::from_secs(120));
    // where it is: over the chat's frame, its bottom just above the composer,
    // the room under it as tall as it and its gap
    let placed = |b: &mut Browser| -> Result<Value> {
        let shell_side = b.eval(
            page,
            "(() => { const d = document.getElementById('ask-dock').getBoundingClientRect(); const f = [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.getBoundingClientRect(); \
             return { card: { left: d.left, right: d.right, top: d.top, bottom: d.bottom, height: d.height }, frame: f && { left: f.left, right: f.right, top: f.top }, \
             inBand: !!document.querySelector('#computer-notices .computer-notice[data-kind=vault_ask]') }; })()",
        )?;
        let chat_side = b.eval_in_frame(page, chat, "(() => ({ say: document.getElementById('say').getBoundingClientRect().top, room: document.getElementById('dock').getBoundingClientRect().height }))()")?;
        Ok(json!({ "shell": shell_side, "chat": chat_side }))
    };
    let fits = |v: &Value| {
        let n = |p: &str| v.pointer(p).and_then(Value::as_f64).unwrap_or(f64::NAN);
        let composer = n("/shell/frame/top") + n("/chat/say");
        let gap = composer - n("/shell/card/bottom");
        v.pointer("/shell/inBand") == Some(&Value::Bool(false))
            && (0.0..=24.0).contains(&gap)
            && n("/shell/card/left") >= n("/shell/frame/left") - 1.0
            && n("/shell/card/right") <= n("/shell/frame/right") + 1.0
            && n("/shell/card/top") >= n("/shell/frame/top")
            && (n("/chat/room") - n("/shell/card/height")).abs() <= 16.0
    };
    // the room's transition runs 240 ms: a moment for it to settle
    let mut seen = Value::Null;
    let docked = rose && s.eventually(std::time::Duration::from_secs(5), || placed(b).map(|v| { let ok = fits(&v); seen = v; ok }).unwrap_or(false));
    // each theme drawn once its colours' transitions are done
    let settled = "new Promise((r) => setTimeout(() => r(true), 400))";
    b.color_scheme(page, "dark")?;
    b.eval(page, settled)?;
    let _ = b.screenshot(page, &shots.join("vault-ask-docked-dark.png"));
    b.color_scheme(page, "light")?;
    b.eval(page, settled)?;
    let _ = b.screenshot(page, &shots.join("vault-ask-docked-light.png"));
    s.ok(
        "an ask from the open chat's agent docks its card over that chat, just above where they type, never in the band, and the chat keeps room for it",
        posted.status == 200 && docked,
        &seen,
    );
    b.viewport(page, 390, 844, true)?;
    let mut phone = Value::Null;
    let narrow = s.eventually(std::time::Duration::from_secs(5), || placed(b).map(|v| { let ok = fits(&v); phone = v; ok }).unwrap_or(false));
    let _ = b.screenshot(page, &shots.join("vault-ask-docked-390.png"));
    s.ok("on a phone (390 px) too, above the composer and inside the chat", narrow, &phone);
    b.viewport(page, 1280, 800, false)?;
    // let the desktop layout and the chat's fresh `dock-at` settle after the
    // phone viewport before clicking Save
    let _ = s.eventually(std::time::Duration::from_secs(5), || placed(b).map(|v| fits(&v)).unwrap_or(false));
    // Save from it: said a moment, then gone, the chat's room closed
    // what the dock showed, each change, and anything the page threw: a
    // failure says what happened between the press and the card going
    b.eval(page, "(() => { const box = document.getElementById('ask-dock'); const seen = window.__dock = []; const t0 = performance.now(); \
                  const note = (what) => seen.push([Math.round(performance.now() - t0), what, box.hidden, box.innerText.slice(0, 50)]); \
                  new MutationObserver(() => note('dom')).observe(box, { childList: true, subtree: true, attributes: true, attributeFilter: ['hidden', 'class'] }); \
                  addEventListener('error', (e) => note(`error ${e.message}`)); addEventListener('unhandledrejection', (e) => note(`rejected ${e.reason}`)); return true; })()")?;
    let typed = b.eval(page, "(() => { const i = document.querySelector('#ask-dock .ask-field input'); if (!i) return false; i.value = 'github_pat_e2e_dock'; i.dispatchEvent(new Event('input', { bubbles: true })); return i.type === 'password'; })()")?;
    b.eval(page, "([...document.querySelectorAll('#ask-dock .ask-actions button')].find((x) => x.textContent === 'Save to Vault')?.click(), true)")?;
    let said = b.until(page, &format!("document.querySelector('#ask-dock:not([hidden]) .ask-done')?.innerText.includes({})", js(&format!("{name} saved to your Vault"))), wait);
    let _ = b.screenshot(page, &shots.join("vault-ask-docked-saved.png"));
    let gone = b.until(page, "document.getElementById('ask-dock').hidden", wait);
    let closed = s.eventually(std::time::Duration::from_secs(5), || b.eval_in_frame(page, chat, "document.getElementById('dock').getBoundingClientRect().height").ok().and_then(|v| v.as_f64()) == Some(0.0));
    let vault = shell(api, session, "GET", "/api/vault", None, &[])?;
    let kept = vault.text.contains(name);
    s.ok(
        "its field masked, Save to Vault from it says it was saved, by name, a moment, then the card goes and the chat's room closes; the secret is in their Vault",
        typed == true && said && gone && closed && kept,
        json!({ "typed": typed, "said": said, "gone": gone, "closed": closed, "vault": vault.body, "dock": b.eval(page, "window.__dock").unwrap_or(Value::Null) }),
    );
    // FIN-1144: asked to replace the secret its person keeps (the agent's
    // call was refused), its card docks leading with the masked field and
    // Replace; Replace swaps the value and keeps the rest, said a moment
    let secret = |v: &crate::api::Reply| v.body["secrets"].as_array().and_then(|l| l.iter().find(|x| x["name"] == name).cloned()).unwrap_or(Value::Null);
    let was = secret(&shell(api, session, "GET", "/api/vault", None, &[])?);
    let asked = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "vault-dock-replace", "body": { "text": format!("vault-ask-nowait --replace {name} api.github.com The API refused the token you gave") } })), &[])?;
    let led = format!(
        "(() => {{ const c = document.querySelector('#ask-dock:not([hidden]) .ask-card'); return !!c && c.innerText.includes({}) && !!c.querySelector('.ask-field input[type=password]') && [...c.querySelectorAll('.ask-actions button')].map((b) => b.textContent).join() === 'Replace,Decline'; }})()",
        js(&format!("asks you to replace {name}"))
    );
    let rose = b.until(page, &led, std::time::Duration::from_secs(120));
    let mut seen = Value::Null;
    let docked = rose && s.eventually(std::time::Duration::from_secs(5), || placed(b).map(|v| { let ok = fits(&v); seen = v; ok }).unwrap_or(false));
    b.color_scheme(page, "dark")?;
    b.eval(page, settled)?;
    let _ = b.screenshot(page, &shots.join("vault-replace-docked-dark.png"));
    b.color_scheme(page, "light")?;
    b.eval(page, settled)?;
    let _ = b.screenshot(page, &shots.join("vault-replace-docked-light.png"));
    b.viewport(page, 390, 844, true)?;
    let mut phone = Value::Null;
    let narrow = s.eventually(std::time::Duration::from_secs(5), || placed(b).map(|v| { let ok = fits(&v); phone = v; ok }).unwrap_or(false));
    let _ = b.screenshot(page, &shots.join("vault-replace-docked-390-light.png"));
    b.color_scheme(page, "dark")?;
    b.eval(page, settled)?;
    let _ = b.screenshot(page, &shots.join("vault-replace-docked-390-dark.png"));
    b.color_scheme(page, "light")?;
    b.viewport(page, 1280, 800, false)?;
    // docked again at the desktop's width before it is answered there
    let mut back = Value::Null;
    let wide = s.eventually(std::time::Duration::from_secs(5), || placed(b).map(|v| { let ok = fits(&v); back = v; ok }).unwrap_or(false));
    b.eval(page, settled)?;
    s.ok(
        "asked to replace a secret its person keeps (`fragment vault ask --replace`), the agent's card docks over its chat leading with the masked field and Replace, beside Decline, on a desktop and a phone (390 px)",
        asked.status == 200 && docked && narrow && wide,
        json!({ "desktop": seen, "phone": phone, "back": back }),
    );
    // a paste with an invisible character (FIN-1144's value rule): refused
    // under its field, in the Vault's words, what and after which, never
    // the value; nothing replaced, the card still there
    b.eval(page, "(() => { const i = document.querySelector('#ask-dock .ask-field input'); if (!i) return false; i.value = 'github_pat_e2e\\u200b'; [...document.querySelectorAll('#ask-dock .ask-actions button')].find((x) => x.textContent === 'Replace')?.click(); return true; })()")?;
    let refused_line = "document.querySelector('#ask-dock:not([hidden]) .ask-failed')?.innerText ?? ''";
    let refused = b.until(page, &format!("({refused_line}).includes('an invisible character after the 14th character')"), wait);
    let refused_said = b.eval(page, refused_line)?;
    let _ = b.screenshot(page, &shots.join("vault-replace-docked-refused-light.png"));
    b.color_scheme(page, "dark")?;
    b.eval(page, settled)?;
    let _ = b.screenshot(page, &shots.join("vault-replace-docked-refused-dark.png"));
    b.color_scheme(page, "light")?;
    let untouched = secret(&shell(api, session, "GET", "/api/vault", None, &[])?)["revision"] == was["revision"];
    s.ok(
        "a paste with an invisible character is refused under the card's field in the Vault's words, what and after which character, never the value; nothing is replaced and the card stays",
        refused && untouched && !refused_said.as_str().unwrap_or_default().contains("github_pat") && b.eval(page, &led)? == true,
        json!({ "said": refused_said, "untouched": untouched }),
    );
    // Enter in its field is Replace, its main answer; what the dock showed
    // from here on (the Save's watcher above) said if it fails
    b.eval(page, "(window.__dock && (window.__dock.length = 0), true)")?;
    let typed = b.eval(page, "(() => { const i = document.querySelector('#ask-dock .ask-field input'); if (!i) return false; i.value = 'github_pat_e2e_replaced'; i.dispatchEvent(new Event('input', { bubbles: true })); i.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true })); return true; })()")?;
    let said = b.until(page, &format!("document.querySelector('#ask-dock:not([hidden]) .ask-done')?.innerText.includes({})", js(&format!("{name} replaced in your Vault"))), wait);
    let _ = b.screenshot(page, &shots.join("vault-replace-docked-replaced.png"));
    let gone = b.until(page, "document.getElementById('ask-dock').hidden", wait);
    let now = secret(&shell(api, session, "GET", "/api/vault", None, &[])?);
    let kept_rest = ["hosts", "place", "agents"].iter().all(|f| now[*f] == was[*f]);
    let swapped = now["revision"] != was["revision"] && now["setAt"].as_i64() > was["setAt"].as_i64();
    s.ok(
        "Replace from it (Enter in its field) says it was replaced, by name, a moment, then the card goes; the secret has a new value (a new revision and setAt) and keeps its hosts, place and agents",
        typed == true && said && gone && kept_rest && swapped,
        json!({ "said": said, "gone": gone, "was": was, "now": now, "dock": b.eval(page, "window.__dock").unwrap_or(Value::Null) }),
    );
    // in the band too (settings open): the same card, and one the agent
    // didn't ask to replace offers Replace beside Allow
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings' && !!document.querySelector('#settings-data')", wait);
    let row = "document.querySelector('#computer-notices .computer-notice[data-kind=vault_ask]')";
    let answers = |labels: &str| format!("(() => {{ const r = {row}; return !!r && !!r.querySelector('input.notice-field[type=password]') && [...r.querySelectorAll('.notice-actions button')].map((b) => b.textContent).join() === {}; }})()", js(labels));
    let asked = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "vault-band-replace", "body": { "text": format!("vault-ask-nowait --replace {name} api.github.com The API refused the token you gave") } })), &[])?;
    let banded = b.until(page, &answers("Replace,Decline"), std::time::Duration::from_secs(120));
    let mut band_shots = vec![];
    for (w, h, mobile, scheme) in [(1280, 800, false, "light"), (1280, 800, false, "dark"), (390, 844, true, "light"), (390, 844, true, "dark")] {
        b.viewport(page, w, h, mobile)?;
        b.color_scheme(page, scheme)?;
        b.eval(page, settled)?;
        b.eval(page, &format!("({row}?.scrollIntoView({{ block: 'center' }}), true)"))?;
        band_shots.push(b.until(page, &answers("Replace,Decline"), wait));
        let _ = b.screenshot(page, &shots.join(format!("vault-replace-band-{w}-{scheme}.png")));
    }
    b.color_scheme(page, "light")?;
    b.viewport(page, 1280, 800, false)?;
    let was = secret(&shell(api, session, "GET", "/api/vault", None, &[])?);
    b.eval(page, &format!("(() => {{ const r = {row}; const i = r?.querySelector('input.notice-field'); if (!i) return false; i.value = 'github_pat_e2e_band'; [...r.querySelectorAll('.notice-actions button')].find((x) => x.textContent === 'Replace')?.click(); return true; }})()"))?;
    let gone = b.until(page, &format!("!{row}"), wait);
    let now = secret(&shell(api, session, "GET", "/api/vault", None, &[])?);
    s.ok(
        "in the band (settings open) the same card leads with the masked field and Replace, at 1280 and 390 px, light and dark; Replace there swaps the value and the card goes",
        asked.status == 200 && banded && band_shots.iter().all(|x| *x) && gone && now["revision"] != was["revision"] && ["hosts", "place", "agents"].iter().all(|f| now[*f] == was[*f]),
        json!({ "shots": band_shots, "gone": gone, "was": was, "now": now }),
    );
    // toward a host it doesn't go to yet: one it holds there already is
    // no ask, its stand-in printed with no card (FIN-1299)
    let asked = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "vault-band-allow", "body": { "text": format!("vault-ask-nowait {name} uploads.github.com Upload your release") } })), &[])?;
    let offered = b.until(page, &answers("Allow,Replace,Decline"), std::time::Duration::from_secs(120));
    b.eval(page, &format!("({row}?.scrollIntoView({{ block: 'center' }}), true)"))?;
    let _ = b.screenshot(page, &shots.join("vault-allow-or-replace-band-1280-light.png"));
    // beside Allow, Enter in the field replaces nothing: Replace is a press of its own
    let was = secret(&shell(api, session, "GET", "/api/vault", None, &[])?);
    b.eval(page, &format!("(() => {{ const i = {row}?.querySelector('input.notice-field'); if (!i) return false; i.value = 'github_pat_e2e_enter'; i.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'Enter', bubbles: true }})); return true; }})()"))?;
    b.eval(page, settled)?;
    let stayed = b.eval(page, &answers("Allow,Replace,Decline"))? == true && secret(&shell(api, session, "GET", "/api/vault", None, &[])?)["revision"] == was["revision"];
    b.eval(page, &format!("([...({row}?.querySelectorAll('.notice-actions button') ?? [])].find((x) => x.textContent === 'Decline')?.click(), true)"))?;
    let declined = b.until(page, &format!("!{row}"), wait);
    s.ok(
        "asked by a name its person keeps with no --replace, the card offers the field and Replace beside Allow, so they can fix it even when the agent didn't ask; Enter in the field there replaces nothing; Decline takes it away",
        asked.status == 200 && offered && stayed && declined,
        json!({ "offered": offered, "stayed": stayed, "declined": declined }),
    );
    open_row(b, page, chat, wait)?;
    shell(api, session, "DELETE", &format!("/api/vault/{name}"), None, &[])?;
    // asked while settings are open: in the band there, with a way to its
    // agent's chat, docked once that's taken, and a Decline folds it away
    let later = "e2e-dock-later";
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings' && !!document.querySelector('#settings-data')", wait);
    let asked = shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": "vault-dock-later", "body": { "text": format!("vault-ask-nowait {later} api.github.com Read your issues") } })), &[])?;
    let banded = b.until(
        page,
        &format!("[...document.querySelectorAll('#computer-notices .computer-notice[data-kind=vault_ask]')].some((n) => n.innerText.includes({})) && document.getElementById('ask-dock').hidden", js(later)),
        std::time::Duration::from_secs(120),
    );
    let way = "document.querySelector('#computer-notices .computer-notice[data-kind=vault_ask] .notice-open-chat')";
    let offered = b.eval(page, &format!("{way}?.innerText ?? null"))?;
    let _ = b.screenshot(page, &shots.join("vault-ask-band-settings.png"));
    b.eval(page, &format!("({way}?.click(), true)"))?;
    let landed = b.until(page, &format!("[...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {} && !document.getElementById('frames').hidden", js(chat)), wait);
    let landed_on = b.eval(page, "[...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment ?? null")?;
    let docked_card = format!("document.querySelector('#ask-dock:not([hidden]) .ask-card')?.innerText.includes({})", js(later));
    let mut there = Value::Null;
    let moved = b.until(page, &docked_card, wait) && s.eventually(std::time::Duration::from_secs(5), || placed(b).map(|v| { let ok = fits(&v); there = v; ok }).unwrap_or(false));
    let says = offered.as_str().is_some_and(|t| t.starts_with("Open ") && t.contains("chat"));
    s.ok(
        "one asked while settings were open waits in the band there, its Open chat takes the person to the agent's chat, and it docks above the composer there",
        asked.status == 200 && banded && says && landed && moved,
        json!({ "banded": banded, "offered": offered, "landed": landed, "landed_on": landed_on, "asked_in": chat, "docked": there }),
    );
    b.eval(page, "([...document.querySelectorAll('#ask-dock .ask-actions button')].find((x) => x.textContent === 'Decline')?.click(), true)")?;
    let folded = b.until(page, "document.getElementById('ask-dock').hidden", wait)
        && s.eventually(std::time::Duration::from_secs(5), || b.eval_in_frame(page, chat, "document.getElementById('dock').getBoundingClientRect().height").ok().and_then(|v| v.as_f64()) == Some(0.0));
    let vault = shell(api, session, "GET", "/api/vault", None, &[])?;
    s.ok("Decline from it folds the card away and closes the chat's room; nothing kept", folded && !vault.text.contains(later), json!({ "folded": folded, "vault": vault.body }));
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings' && !!document.querySelector('#settings-data')", wait);
    Ok(())
}

/// Where a held call waits: before it is sent (the platform has not had
/// it), or with the platform's answer in (it has done it).
#[derive(Clone, Copy, PartialEq)]
pub(super) enum Hold {
    Request,
    Answer,
}

/// The shell's next `method` call whose path matches `re` (a regular
/// expression's source) held at `at` until `window.__held.release()`;
/// let go with `release('refuse')`, it is answered as a failing network's
/// is (a 503 with a message), and with `release('deploying')` as a deploy
/// going out answers (`DEPLOYING`), never sent if it was held before it was.
/// Every call counted while it is under way (`inflight`), and when the
/// last one ended (`quiet`), so a check can wait for what the held call let
/// go to finish (`HELD_SETTLED`); `restore()` puts the page's fetch back.
pub(super) fn hold(method: &str, re: &str, at: Hold) -> String {
    format!(
        "(() => {{ const real = window.fetch; const re = new RegExp({}); const before = {}; let holding = true; \
         const held = window.__held = {{ release: null, inflight: 0, quiet: performance.now(), restore: () => {{ window.fetch = real; }} }}; \
         const wait = () => new Promise((go) => {{ held.release = go; }}); \
         const refused = (how) => new Response(how === 'deploying' ? {} : JSON.stringify({{ error: 'unavailable', message: 'refused for the test' }}), {{ status: 503, headers: {{ 'content-type': 'application/json' }} }}); \
         const refusing = (how) => how === 'refuse' || how === 'deploying'; \
         window.fetch = async (url, o) => {{ const hold = holding && o?.method === {} && re.test(String(url)); if (hold) holding = false; held.inflight++; \
         try {{ let how; if (hold && before && refusing(how = await wait())) return refused(how); const r = await real(url, o); if (hold && !before && refusing(how = await wait())) return refused(how); return r; }} \
         finally {{ held.inflight--; held.quiet = performance.now(); }} }}; return true; }})()",
        js(re),
        at == Hold::Request,
        js(DEPLOYING),
        js(method)
    )
}

/// A deploy going out's answer (503 `deploying`), as the router gives it,
/// naming the two releases a page shows no one (docs/api.md).
const DEPLOYING: &str = r#"{"error":"deploying","message":"a deploy is going out; try again in a few seconds (a call from release dev reached release another-release-a-test-hook)"}"#;
/// What the shell says of a deploy going out, wherever it says it.
const UPDATING: &str = "Updating — back in a moment";

/// Once a held call (`hold`) is let go: none of the page's calls under
/// way, and none for half a second.
pub(super) const HELD_SETTLED: &str = "window.__held.inflight === 0 && performance.now() - window.__held.quiet > 500";

/// What answers late is said only where it still belongs (#457 review):
/// an agent's chip whose save is refused, its reload's read held while a
/// chat opens, says nothing over the chat; held again while settings open
/// anew and the chip, pressed again, saves, the older reload let go brings
/// back no failure; a Copy that answers after a chip's failure is said
/// leaves that failure; and a save held, the chip pressed again from
/// settings opened anew (it saves), then the first refused, says nothing:
/// the change it asked for is there. The chip as it was, after.
fn notice_late_ui(s: &mut Suite, b: &mut Browser, page: &Page, chat: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let chip = "#settings-connections [data-provider=\"perplexity\"] [data-agent]";
    let pressed = |v: &str| format!("document.querySelector({})?.getAttribute('aria-pressed') === {}", js(chip), js(v));
    let press = format!("(document.querySelector({}).click(), true)", js(chip));
    let fresh = format!("location.pathname === '/settings' && document.querySelector({})?.disabled === false", js(chip));
    let refuse = refuse_once("PUT", "/agents/[^/]+/connections$");
    let hidden = "document.getElementById('notice').hidden";
    let open_settings = "(document.getElementById('settings').click(), true)";
    anyhow::ensure!(b.until(page, &format!("{fresh} && {}", pressed("true")), wait), "settings, the chip pressed");

    // refused, its reload held, a chat opened, then let go
    b.eval(page, &hold("GET", "^/api/connections$", Hold::Answer))?;
    b.eval(page, &refuse)?;
    b.eval(page, &press)?;
    let held = b.until(page, "!!window.__held.release", wait);
    open_row(b, page, chat, wait)?;
    b.eval(page, "(window.__held.release?.(), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let seen = b.eval(page, &format!("({{ hidden: {hidden}, path: location.pathname, settings: !document.getElementById('settings-page').hidden }})"))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "a chip's refused save whose reload answers once a chat is open says nothing over the chat",
        held && settled && seen == json!({ "hidden": true, "path": "/", "settings": false }),
        &seen,
    );

    // refused, its reload held; settings opened anew, the chip saved; then let go
    b.eval(page, open_settings)?;
    anyhow::ensure!(b.until(page, &format!("{fresh} && {}", pressed("true")), wait), "settings again, the chip pressed");
    b.eval(page, &hold("GET", "^/api/connections$", Hold::Answer))?;
    b.eval(page, &refuse)?;
    b.eval(page, &press)?;
    let held = b.until(page, "!!window.__held.release", wait);
    b.eval(page, open_settings)?;
    let newer = b.until(page, &format!("{fresh} && {}", pressed("true")), wait);
    b.eval(page, &press)?;
    let saved = b.until(page, &format!("{fresh} && {} && {hidden}", pressed("false")), wait);
    b.eval(page, "(window.__held.release?.(), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let after = b.eval(page, NOTICE_SEEN)?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "a chip's refused save whose reload answers after settings opened anew and the chip saved there brings back no failure",
        held && newer && saved && settled && b.eval(page, hidden)? == true,
        &after,
    );
    // (an older load may have drawn the chip as it was: settings read again)
    b.reload(page)?;
    anyhow::ensure!(b.until(page, &format!("{fresh} && {}", pressed("false")), wait), "settings reloaded, the chip not pressed");
    b.eval(page, &press)?;
    anyhow::ensure!(b.until(page, &format!("{fresh} && {}", pressed("true")), wait), "the chip pressed again");

    // a Copy held; a chip's failure said; then copied
    b.eval(page, "(window.__copy = null, navigator.clipboard.writeText = (text) => new Promise((done) => { window.__copy = () => { window.__copied = text; done(); }; }), document.querySelector('#settings-page [data-action=copy-prompt]').click(), true)")?;
    let copying = b.until(page, "typeof window.__copy === 'function'", wait);
    b.eval(page, &refuse)?;
    b.eval(page, &press)?;
    let told = format!("(() => {{ const v = {NOTICE_SEEN}; return v.ok && v.text.startsWith('That was not changed') && v.settings; }})()");
    let failed = b.until(page, &format!("{told} && {fresh}"), wait);
    b.eval(page, "(window.__copied = null, window.__copy(), true)")?;
    let copied = b.until(page, "window.__copied !== null", wait);
    let kept = b.eval(page, &told)?;
    b.eval(page, "(navigator.clipboard.writeText = async (text) => { window.__copied = text; }, true)")?;
    s.ok(
        "a Copy that answers after a chip's failure is said leaves that failure said",
        copying && failed && copied && kept == true,
        b.eval(page, NOTICE_SEEN)?,
    );

    // a save held; settings opened anew, the chip saved there; the first refused
    b.eval(page, &hold("PUT", "/agents/[^/]+/connections$", Hold::Request))?;
    b.eval(page, &press)?;
    let held = b.until(page, "!!window.__held.release", wait);
    b.eval(page, open_settings)?;
    let newer = b.until(page, &format!("{fresh} && {}", pressed("true")), wait);
    b.eval(page, &press)?;
    let saved = b.until(page, &format!("{fresh} && {} && {hidden}", pressed("false")), wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let quiet = b.eval(page, &format!("{hidden} && {}", pressed("false")))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "a chip's save refused after the chip, pressed again from settings opened anew, saved the same change says nothing: the change is there",
        held && newer && saved && settled && quiet == true,
        b.eval(page, NOTICE_SEEN)?,
    );
    b.eval(page, &press)?;
    anyhow::ensure!(b.until(page, &format!("{fresh} && {}", pressed("true")), wait), "the chip as it was");
    Ok(())
}

/// The shell at Settings, its computers' view with the labels of the routes
/// named in `drop` taken away from its first document: a deployment that
/// labels fewer routes than the node's three.
fn open_with_fewer_labels(b: &mut Browser, api: &Api, drop: &[&str]) -> Result<Page> {
    let script = format!(
        "(() => {{ if (window !== window.top) return true; const real = window.fetch.bind(window); const drop = {}; \
         window.fetch = async (url, o) => {{ const r = await real(url, o); if (url !== '/api/computers' || o?.method !== 'GET' || !r.ok) return r; \
           const v = await r.clone().json(); for (const c of v.computers ?? []) for (const r of c.models?.choices ?? []) if (drop.includes(r.name)) delete r.label; \
           return new Response(JSON.stringify(v), {{ status: r.status, headers: {{ 'content-type': 'application/json' }} }}); }}; return true; }})()",
        serde_json::to_string(drop).expect("names")
    );
    let page = b.open_with_script(&format!("{}/settings", api.base), &script)?;
    b.viewport(&page, 1280, 800, false)?;
    Ok(page)
}

/// Every route the deployment lists (FIN-1185): with no provider
/// connected, an agent naming none is shown on the default route, every
/// labelled route offered in the config's order by its label and its
/// model's id; a third route, picked, is its agent.json's `tier`, its page
/// naming that route's model; a name the deployment no longer lists is
/// shown as picked, saying the default it runs on. Then Alex's review of
/// #586 (P2): with a single labelled route, an agent on another route
/// still has a choice, its own route or the labelled one, so Settings
/// offers it; one on the labelled route has none, and no pick is shown;
/// none labelled, none, as before.
fn one_route_ui(s: &mut Suite, api: &Api, b: &mut Browser, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let ready = "document.querySelector('[data-model-for]')?.dataset.read === '1'";
    let lead_of = "document.querySelector('[data-model-for]')?.dataset.modelFor ?? ''";
    // what Settings shows of the lead's model pick: none, hidden, or its options and its value
    let shown = |b: &mut Browser, page: &Page, lead: &str| -> Result<Value> {
        b.until(page, &format!("!document.querySelector('[data-model-for={lead:?}]') || document.querySelector('[data-model-for={lead:?}]').dataset.read === '1'"), wait);
        b.eval(page, &format!("(() => {{ const p = document.querySelector('[data-model-for={lead:?}]'); if (!p) return null; if (p.closest('.agent-model-label').hidden) return 'hidden'; return {{ value: p.value, options: [...p.options].map((o) => [o.value, o.textContent]) }}; }})()"))
    };
    let probe = open_with_fewer_labels(b, api, &[])?;
    b.until(&probe, ready, wait);
    let lead = b.eval(&probe, lead_of)?.as_str().unwrap_or("").to_string();
    let file = format!("/api/f/{lead}/file?path=agent.json");
    let agent_json = || shell(api, session, "GET", &file, None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let write_json = |v: &Value| shell(api, session, "POST", &format!("/api/f/{lead}/files"), Some(&json!({ "message": "the e2e's route", "files": [{ "path": "agent.json", "text": format!("{v:#}\n") }] })), &[]).map(|r| r.status);
    let write_tier = |tier: &str| write_json(&json!({ "tier": tier }));
    let view = shell(api, session, "GET", "/api/computers", None, &[])?.body["computers"][0]["models"].clone();
    let id_of = |name: &str| view["choices"].as_array().into_iter().flatten().find(|r| r["name"] == name).and_then(|r| r["id"].as_str()).unwrap_or("").to_string();
    let (cheap, medium, third) = (id_of("cheap"), id_of("medium"), id_of(crate::THIRD_ROUTE));
    let pick = |b: &mut Browser, page: &Page, value: &str| -> Result<bool> {
        b.eval(page, &format!("(() => {{ const p = document.querySelector('[data-model-for={lead:?}]'); p.value = {value:?}; p.dispatchEvent(new Event('change')); return true; }})()"))?;
        Ok(b.until(page, &format!("document.querySelector('[data-model-for={lead:?}]')?.dataset.saved === {value:?}"), wait))
    };
    // its pick as a person sees it, in its Edit dialog: wide and on a phone, light and dark
    let shoot = |b: &mut Browser, page: &Page, name: &str| -> Result<()> {
        b.eval(page, &format!("(document.querySelector('[data-edit-agent={lead:?}]').click(), true)"))?;
        anyhow::ensure!(b.until(page, "!!document.getElementById('edit-agent')?.open", wait), "{lead}'s Edit opened");
        for (width, theme) in [(1280, "light"), (1280, "dark"), (390, "light"), (390, "dark")] {
            b.viewport(page, width, if width > 390 { 800 } else { 844 }, width == 390)?;
            b.color_scheme(page, theme)?;
            b.eval(page, &format!("(document.querySelector('[data-model-for={lead:?}]').scrollIntoView({{ block: 'center' }}), true)"))?;
            let _ = b.screenshot(page, &shots.join(format!("routes-{name}-{width}-{theme}.png")));
        }
        b.eval(page, "(document.getElementById('edit-agent')?.close(), true)")?;
        b.viewport(page, 1280, 800, false)?;
        Ok(())
    };
    let every = json!([
        ["route:cheap", format!("{} · {cheap}", crate::RECOMMENDED_LABEL)],
        ["route:medium", format!("{} · {medium}", crate::STANDARD_LABEL)],
        [format!("route:{}", crate::THIRD_ROUTE), format!("{} · {third}", crate::THIRD_LABEL)],
    ]);
    // an agent naming no route: on the default, every labelled route offered
    // (a setting of its own beside it, which a pick keeps)
    let wrote = write_json(&json!({ "kept": "this" }))?;
    b.reload(&probe)?;
    b.until(&probe, ready, wait);
    let fresh = shown(b, &probe, &lead)?;
    s.ok(
        "an agent naming no route is shown on the deployment's default, every route it labels offered in its order, each by its label and its model's id",
        wrote == 200 && !third.is_empty() && fresh == json!({ "value": "route:cheap", "options": every }),
        json!({ "shown": fresh, "view": view }),
    );
    // a third route, picked: its name stored, its page naming its model
    let took = pick(b, &probe, &format!("route:{}", crate::THIRD_ROUTE))?;
    let stored = agent_json();
    shoot(b, &probe, "third-picked")?;
    let its_page = api.site_origin(&lead);
    b.eval(&probe, &format!("([...document.querySelectorAll('.agent-setting[data-agent={lead:?}] button.row')].find((b) => b.textContent === 'Open')?.click(), true)"))?;
    let named = s.eventually(wait, || b.eval_in_frame(&probe, &its_page, "document.getElementById('tier')?.textContent ?? null").ok() == Some(json!(third)));
    s.ok(
        "a third route picked in Settings is its agent.json's route, by its name, its other settings kept, and its page names that route's model by its id",
        took && stored == json!({ "kept": "this", "tier": crate::THIRD_ROUTE }) && named,
        json!({ "took": took, "stored": stored, "page": b.eval_in_frame(&probe, &its_page, "document.getElementById('tier')?.textContent ?? null").ok() }),
    );
    b.close(probe)?;
    // a route no longer listed: shown as picked, saying the default it runs
    // on; a tier that is no name at all (a list), shown as none, on the default
    let probe = open_with_fewer_labels(b, api, &[])?;
    let odd = write_json(&json!({ "tier": ["medium"] }))?;
    b.reload(&probe)?;
    b.until(&probe, ready, wait);
    let listed_tier = shown(b, &probe, &lead)?;
    s.ok(
        "an agent whose tier is no route's name in form (a list) is shown on the default, as its computer runs it",
        odd == 200 && listed_tier == json!({ "value": "route:cheap", "options": every }),
        &listed_tier,
    );
    let gone = write_tier("retired")?;
    b.reload(&probe)?;
    b.until(&probe, ready, wait);
    let retired = shown(b, &probe, &lead)?;
    shoot(b, &probe, "retired")?;
    let mut with_it = every.as_array().cloned().unwrap_or_default();
    with_it.push(json!(["route:retired", format!("retired: no longer offered, runs on {} · {cheap}", crate::RECOMMENDED_LABEL)]));
    s.ok(
        "an agent naming a route the deployment no longer lists is shown on it, saying it runs on the default, every listed route offered",
        gone == 200 && retired == json!({ "value": "route:retired", "options": with_it }),
        &retired,
    );
    b.close(probe)?;
    // only the cheap route labelled: an agent on it has no choice
    let probe = open_with_fewer_labels(b, api, &["medium", crate::THIRD_ROUTE])?;
    let wrote = write_tier("cheap")?;
    b.reload(&probe)?;
    b.until(&probe, ready, wait);
    let on_it = shown(b, &probe, &lead)?;
    // one on the medium route may pick the labelled route, its own shown as it is
    let moved = write_tier("medium")?;
    b.reload(&probe)?;
    b.until(&probe, ready, wait);
    let off_it = shown(b, &probe, &lead)?;
    let took = pick(b, &probe, "route:cheap")? && agent_json()["tier"] == "cheap";
    s.ok(
        "one labelled route, no provider: an agent on it has no choice and no pick; one on another route is offered the labelled one and its own, and picks the labelled one",
        wrote == 200 && moved == 200
            && on_it == "hidden"
            && off_it == json!({ "value": "route:medium", "options": [["route:cheap", format!("{} · {cheap}", crate::RECOMMENDED_LABEL)], ["route:medium", format!("medium ({medium})")]] })
            && took,
        json!({ "onIt": on_it, "offIt": off_it, "took": took }),
    );
    b.close(probe)?;
    // only the medium route labelled: an agent on the cheap route may pick it
    let probe = open_with_fewer_labels(b, api, &["cheap", crate::THIRD_ROUTE])?;
    b.until(&probe, ready, wait);
    let offered = shown(b, &probe, &lead)?;
    let took = pick(b, &probe, "route:medium")? && agent_json()["tier"] == "medium";
    s.ok(
        "only another route labelled: an agent on the cheap route is offered it and its own, and picks it",
        offered == json!({ "value": "route:cheap", "options": [["route:medium", format!("{} · {medium}", crate::STANDARD_LABEL)], ["route:cheap", format!("cheap ({cheap})")]] }) && took,
        json!({ "offered": offered, "took": took }),
    );
    b.close(probe)?;
    // none labelled: no pick without a provider, as before
    let probe = open_with_fewer_labels(b, api, &["cheap", "medium", crate::THIRD_ROUTE])?;
    b.until(&probe, ready, wait);
    let none = shown(b, &probe, &lead)?;
    s.ok("no route labelled, no provider: no model pick, as before", none == "hidden", &none);
    b.close(probe)?;
    let back = write_tier("cheap")?;
    anyhow::ensure!(back == 200, "the agent back on the cheap route: {back}");
    Ok(())
}

/// Platform modes have fixed efforts. BYO rows inherit legacy choices,
/// then change independently through fresh, serialized agent.json writes.
fn reasoning_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    b.reload(page)?;
    b.until(page, "document.querySelector('[data-model-for]')?.dataset.read === '1'", wait);
    let lead = b.eval(page, "document.querySelector('[data-model-for]')?.dataset.modelFor ?? ''")?.as_str().unwrap_or("").to_string();
    let fast_model = format!("document.querySelector('[data-model-for={lead:?}]')");
    let fast = format!("document.querySelector('[data-reasoning-for={lead:?}]')");
    let deep = format!("document.querySelector('[data-deep-reasoning-for={lead:?}]')");
    let deep_model = format!("document.querySelector('[data-deep-model-for={lead:?}]')");
    let file = format!("/api/f/{lead}/file?path=agent.json");
    let agent_json = || shell(api, session, "GET", &file, None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let write_json = |v: &Value| shell(api, session, "POST", &format!("/api/f/{lead}/files"), Some(&json!({ "message": "the e2e's settings", "files": [{ "path": "agent.json", "text": format!("{v:#}\n") }] })), &[]).map(|r| r.status);
    s.ok("Private/Standard has no personal reasoning picker or editable Deep row", !lead.is_empty() && b.eval(page, &format!("{fast}.hidden && {deep_model}.closest('.agent-model-label').hidden"))? == true, agent_json());
    let seed = json!({ "tier": "cheap", "model": { "provider": "openrouter", "id": "z-ai/glm-5.3" }, "reasoning": "low", "kept": "this" });
    anyhow::ensure!(write_json(&seed)? == 200, "seed legacy BYO settings");
    b.reload(page)?;
    let ready = b.until(page, &format!("{fast}.dataset.read === '1' && !{fast}.hidden"), wait);
    let options = b.eval(page, &format!("[...{deep}.options].map((o) => [o.value,o.textContent])"))?;
    s.ok("BYO has Fast/Deep model-plus-effort rows: Low/High/Max, legacy model and Low shown for both", ready && options == json!([["low","Low"],["high","High"],["max","Max"]]) && b.eval(page, &format!("{fast}.value === 'low' && {deep}.value === 'low' && {fast_model}.value === 'openrouter z-ai/glm-5.3' && {deep_model}.value === {fast_model}.value && !{deep_model}.closest('.agent-model-label').hidden"))? == true, options);
    let said = format!("document.querySelector('.agent-setting[data-agent={lead:?}] .agent-model-said')?.textContent");
    let choose = |b: &mut Browser, selector: &str, value: &str| b.eval(page, &format!("(() => {{const p={selector};p.value={value:?};p.dispatchEvent(new Event('change'));return true;}})()"));
    let pick = |b: &mut Browser, selector: &str, value: &str| -> Result<bool> {
        choose(b, selector, value)?;
        Ok(b.until(page, &format!("{selector}.dataset.saved === {value:?} && !{selector}.disabled"), wait))
    };
    b.eval(page, "(() => {const real=window.fetch;window.__files=0;window.fetch=(u,o)=>{if(o?.method==='POST'&&/\\/files$/.test(String(u)))window.__files++;return real(u,o);};return true;})()")?;
    b.eval(page, &refuse_once("GET", "/file\\?path=agent\\.json$"))?;
    choose(b, &deep, "max")?;
    let refused = b.until(page, &format!("{said} === {} && !{deep}.disabled", js(UNREAD_SETTINGS)), wait);
    s.ok("an unread settings file changes neither mode and writes nothing", refused && b.eval(page,"window.__files")? == 0 && agent_json() == seed && b.eval(page,&format!("{deep}.value"))? == "low", agent_json());
    let saved = pick(b, &deep, "max")?;
    let mut expected = seed.clone();
    expected["model"]["deep"] = json!({"provider":"openrouter","id":"z-ai/glm-5.3","reasoning":"max"});
    s.ok("saving Deep freezes its own model and effort, keeping Fast and unrelated settings", saved && agent_json() == expected, agent_json());
    let saved = pick(b, &fast, "high")?;
    expected["reasoning"] = json!("high");
    s.ok("saving Fast reasoning preserves Deep Max and unrelated settings", saved && agent_json() == expected, agent_json());
    b.reload(page)?;
    let restored = b.until(page, &format!("{fast}.dataset.read==='1' && {fast}.value==='high' && {deep}.value==='max'"), wait);
    s.ok("both mode efforts survive a reload", restored, agent_json());
    // the picks are the agent's Edit dialog's: open, as a person opens it
    b.eval(page, &format!("(document.querySelector('[data-edit-agent={lead:?}]').click(), true)"))?;
    anyhow::ensure!(b.until(page, "!!document.getElementById('edit-agent')?.open", wait), "{lead}'s Edit opened");
    b.eval(page, &format!("({deep}.scrollIntoView({{block:'center'}}),true)"))?;
    let _ = b.screenshot(page, &shots.join("desktop-agent-model-modes.png"));
    for (width, theme) in [(375, "dark"), (375, "light"), (320, "light")] {
        b.viewport(page, width, 812, true)?;
        b.color_scheme(page, theme)?;
        b.eval(page, &format!("({deep}.scrollIntoView({{block:'center'}}),true)"))?;
        let fits = b.eval(page, &format!("[{fast_model},{fast},{deep_model},{deep}].every((p)=>{{const r=p.getBoundingClientRect();return r.x>=0&&r.right<=innerWidth&&r.height>=32;}}) && [{fast_model},{deep_model}].every((p)=>p.getBoundingClientRect().width>=100)"))?;
        s.ok(&format!("BYO model and effort controls fit a {width}px {theme} phone"), fits == true, &fits);
        let _ = b.screenshot(page, &shots.join(format!("phone-agent-model-modes-{width}-{theme}.png")));
    }
    b.eval(page, "(document.getElementById('edit-agent')?.close(), true)")?;
    b.viewport(page, 1280, 800, false)?;
    b.color_scheme(page, "dark")?;
    // A missing file is safe only for an explicit model choice, which
    // creates both modes. A stale effort control must not invent a model.
    b.eval(page,"(() => {const real=window.fetch;window.fetch=async(u,o)=>{if(o?.method==='GET'&&/\\/file\\?path=agent\\.json$/.test(String(u))){window.fetch=real;return new Response(JSON.stringify({error:'not_found'}),{status:404,headers:{'content-type':'application/json'}});}return real(u,o);};return true;})()")?;
    let fresh = pick(b, &fast_model, "openrouter z-ai/glm-5.3")?;
    let made = agent_json();
    s.ok("an explicit BYO model pick on a missing file creates Fast and Deep safely", fresh && made == json!({"model":{"provider":"openrouter","id":"z-ai/glm-5.3","deep":{"provider":"openrouter","id":"z-ai/glm-5.3","reasoning":"high"}}}), &made);
    let route = pick(b, &fast_model, "route:cheap")?;
    s.ok("returning to a platform tier removes BYO modes and hides personal effort controls", route && agent_json().get("model").is_none() && b.eval(page,&format!("{fast}.hidden && {deep_model}.closest('.agent-model-label').hidden"))? == true, agent_json());
    anyhow::ensure!(write_json(&json!({"tier":"cheap"}))? == 200, "agent.json put back");
    Ok(())
}

/// An agent's home (docs/api.md, "An agent's home"): Settings' Agents says
/// where each agent reaches its person ("Reaches you in"), its own chat by
/// default, with nothing else to pick until it has a SimpleX chat, and the
/// sidebar marks that chat. Its SimpleX chat (made here by its owner, as its
/// computer's bridge makes one as SimpleX links: the stub runs no SimpleX)
/// lists as "<agent> · SimpleX"; picked, it is the agent's `agent.json`
/// `home`, the rest kept, and the mark moves to it; picked back, its own
/// chat is its home again.
fn home_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent = own_named(api, me.session, me.first)?;
    let own_chat = own_named(api, me.session, &format!("{}-chat", me.first))?;
    let id = agent_ids(api, me.session, &[me.first])?.remove(0);
    let pick_of = format!("document.querySelector('[data-home-for={agent:?}]')");
    let said_of = format!("document.querySelector('.agent-setting[data-agent={agent:?}] .agent-model-said')?.textContent");
    let seen = format!(
        "({{ options: [...({pick_of}?.options ?? [])].map((o) => [o.value, o.textContent]), value: {pick_of}?.value ?? null, disabled: {pick_of}?.disabled ?? null, label: {pick_of}?.closest('label')?.querySelector('.settings-key')?.textContent ?? null, every: document.querySelectorAll('.agent-setting').length > 0 && document.querySelectorAll('.agent-setting').length === document.querySelectorAll('.agent-setting [data-home-for]').length, marks: [...document.querySelectorAll('#chats .home-mark')].map((m) => [m.closest('[data-key]').dataset.key, m.getAttribute('aria-label')]) }})"
    );
    let marked = |v: &Value, chat: &str| v["marks"].as_array().is_some_and(|m| m.iter().any(|x| x[0] == format!("chat:{chat}").as_str() && x[1] == format!("{} reaches you here", me.first_title).as_str()));
    let agent_json = || shell(api, me.session, "GET", &format!("/api/f/{agent}/file?path=agent.json"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let before = agent_json();
    b.reload(page)?;
    let read = b.until(page, &format!("{pick_of}?.dataset.read === '1' && {seen}.marks.some((x) => x[0] === {})", js(&format!("chat:{own_chat}"))), wait);
    let first = b.eval(page, &seen)?;
    s.ok(
        "every agent says where it reaches its person (\"Reaches you in\"): its own chat, the only choice before it has a SimpleX chat, and the sidebar marks that chat",
        read && first["label"] == "Reaches you in" && first["options"].as_array().map(Vec::len) == Some(1) && first["value"] == "" && first["disabled"] == false && first["every"] == true && marked(&first, &own_chat) && before.get("home").is_none(),
        json!({ "seen": first, "agentJson": before }),
    );
    // its SimpleX chat, as its computer's bridge makes one for its person
    let made = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": format!("{}-simplex", me.first), "template": "chat", "title": "SimpleX" })), &[])?;
    anyhow::ensure!(made.status == 200, "its SimpleX chat: {made}");
    let sx = made.body["name"].as_str().unwrap_or("").to_string();
    let joined = shell(api, me.session, "PUT", &format!("/api/f/{sx}/members/{id}"), Some(&json!({ "role": "editor" })), &[])?;
    anyhow::ensure!(joined.status == 200, "its agent in it: {joined}");
    let row = format!("document.querySelector({})?.textContent", js(&format!("#chats [data-key={}] .label", js(&format!("chat:{sx}")))));
    let listed = b.until(page, &format!("{row} === {}", js(&format!("{} · SimpleX", me.first_title))), wait);
    b.reload(page)?;
    let offered = b.until(page, &format!("{pick_of}?.dataset.read === '1' && {pick_of}.options.length === 2 && !{pick_of}.disabled"), wait);
    let pick = |b: &mut Browser, value: &str| -> Result<bool> {
        b.eval(page, &format!("(() => {{ const p = {pick_of}; p.value = {value:?}; p.dispatchEvent(new Event('change')); return true; }})()"))?;
        Ok(b.until(page, &format!("{pick_of}?.dataset.saved === {value:?} && {said_of} === 'Saved.'"), wait))
    };
    let saved = pick(b, "simplex")?;
    let moved = b.until(page, &format!("(() => {{ const m = {seen}.marks.map((x) => x[0]); return m.includes({}) && !m.includes({}); }})()", js(&format!("chat:{sx}")), js(&format!("chat:{own_chat}"))), wait);
    let after = agent_json();
    let mut home = before.clone();
    home["home"] = json!("simplex");
    let picked = b.eval(page, &seen)?;
    b.eval(page, &format!("({pick_of}?.scrollIntoView({{ block: 'center' }}), true)"))?;
    let _ = b.screenshot(page, &shots.join("desktop-agent-home.png"));
    s.ok(
        "its SimpleX chat lists as \"<agent> · SimpleX\"; Settings then offer it, and picked it is the agent's agent.json `home` (the rest kept), said as saved, and the sidebar's mark moves to it",
        listed && offered && saved && moved && after == home && picked["options"].as_array().map(Vec::len) == Some(2) && picked["options"][1] == json!(["simplex", "SimpleX"]) && marked(&picked, &sx),
        json!({ "seen": picked, "agentJson": after }),
    );
    // shown again as picked; picked back, its own chat is its home again
    b.reload(page)?;
    let again = b.until(page, &format!("{pick_of}?.dataset.read === '1' && {pick_of}.value === 'simplex'"), wait);
    let back = pick(b, "")?;
    let returned = b.until(page, &format!("(() => {{ const m = {seen}.marks.map((x) => x[0]); return m.includes({}) && !m.includes({}); }})()", js(&format!("chat:{own_chat}")), js(&format!("chat:{sx}"))), wait);
    let gone = agent_json();
    s.ok("settings show it again as picked; picked back, its own chat is its home again: no `home` in agent.json, the mark back on its chat", again && back && returned && gone == before, &gone);
    // Alex's review of #619: one home a page, whatever comes in what order.
    // A pane of its link page stands in a frame (`data-simplex`), and its
    // asks are its messages (the shell takes a message only from such a
    // frame, of its origin); the computer says its image does SimpleX, and
    // it is kept on: Settings' SimpleX row of an agent with its SimpleX chat
    // (a link made there before) is then the computer's own
    // (`data-simplex-computer`), shown once the shell's view of it says so
    // (every seat's Settings shows SimpleX, its connector's elsewhere)
    let computer = shell(api, me.session, "GET", "/api/computers", None, &[])?.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    super::computers::lever_with(api, &computer, json!({ "op": "simplex", "on": true }))?;
    super::computers::lever_with(api, &computer, json!({ "op": "always-on", "on": true }))?;
    const ITS_OWN: &str = "!!document.querySelector('#settings-simplex:not([hidden]) [data-simplex-computer]')";
    let write_home = |home: Option<&str>| {
        let text = match home {
            Some(h) => format!("{{\n  \"tier\": \"cheap\",\n  \"home\": {h:?}\n}}\n"),
            None => "{\n  \"tier\": \"cheap\"\n}\n".to_string(),
        };
        shell(api, me.session, "POST", &format!("/api/f/{agent}/files"), Some(&json!({ "message": "the e2e's home", "files": [{ "path": "agent.json", "text": text }] })), &[]).map(|r| r.status)
    };
    let ask = |b: &mut Browser, p: &Page, want: &str, home: Option<bool>| {
        let data = json!({ "fragment": "simplex", "agent": agent, "want": want, "home": home });
        b.eval(p, &format!("(() => {{ if (!window.__pane) {{ const f = document.createElement('iframe'); f.dataset.simplex = {a}; f.dataset.src = location.origin + '/'; f.srcdoc = 'pane'; f.hidden = true; document.body.append(f); window.__pane = f; }} dispatchEvent(new MessageEvent('message', {{ data: {data}, origin: location.origin, source: window.__pane.contentWindow }})); return true; }})()", a = js(&agent)))
    };
    let shows = |b: &mut Browser, p: &Page, home: &str| {
        let (chat, value) = if home == "simplex" { (&sx, "simplex") } else { (&own_chat, "") };
        b.until(p, &format!("(() => {{ const v = {seen}; return v.value === {value:?} && v.marks.map((x) => x[0]).includes({}); }})()", js(&format!("chat:{chat}"))), wait)
    };
    let home_now = || agent_json().get("home").cloned();
    let settled = |b: &mut Browser, p: &Page, home: &str| {
        let ok = shows(b, p, home);
        std::thread::sleep(std::time::Duration::from_millis(1500));
        ok && shows(b, p, home)
    };
    // a link's ticked box, then an unlink, with Settings open: the home, the bell and the pick follow
    b.until(page, ITS_OWN, wait);
    ask(b, page, "link", Some(true))?;
    let linked = shows(b, page, "simplex") && home_now() == Some(json!("simplex"));
    ask(b, page, "unlink", None)?;
    let unlinked = shows(b, page, "") && home_now().is_none();
    s.ok("with Settings open, a link's ticked box makes its SimpleX chat its home and an unlink its own chat again: agent.json, the bell and the pick each time", linked && unlinked, json!({ "seen": b.eval(page, &seen)?, "agentJson": agent_json() }));
    // an unlink while a pick of SimpleX is still saving: queued after it, so its own chat is the home
    b.eval(page, &format!("(() => {{ const real = window.fetch; window.fetch = (u, o) => {{ if (o?.method === 'POST' && String(u).endsWith({})) {{ window.fetch = real; return new Promise((done) => {{ window.__save = () => done(real(u, o)); }}); }} return real(u, o); }}; return true; }})()", js(&format!("/api/f/{agent}/files"))))?;
    b.eval(page, &format!("(() => {{ const p = {pick_of}; p.value = 'simplex'; p.dispatchEvent(new Event('change')); return true; }})()"))?;
    let held = b.until(page, "typeof window.__save === 'function'", wait);
    ask(b, page, "unlink", None)?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    b.eval(page, "(window.__save(), true)")?;
    s.ok("an unlink while a pick of SimpleX is still saving is written after it: its own chat is the home, and the bell and the pick say so", held && settled(b, page, "") && home_now().is_none(), json!({ "seen": b.eval(page, &seen)?, "agentJson": agent_json() }));
    // a read of the home asked before a write, answered after it, is let go:
    // its old answer (or a 404) never undoes the write, as a link sets it
    // (Settings open in a page whose first read of agent.json is held)
    let hold = |as404: bool| {
        let answer = if as404 { "new Response(JSON.stringify({ error: 'not_found', message: 'no such file' }), { status: 404, headers: { 'content-type': 'application/json' } })" } else { "answer" };
        format!("(() => {{ const real = window.fetch; let held = false; window.fetch = (u, o) => {{ if (!held && (o?.method ?? 'GET') === 'GET' && String(u).endsWith({})) {{ held = true; const answer = real(u, o); return new Promise((done) => {{ window.__read = () => done({answer}); }}); }} return real(u, o); }}; }})();", js(&format!("/api/f/{agent}/file?path=agent.json")))
    };
    let mut stale = vec![];
    for (as404, before, want, after) in [(false, None, Some(true), "simplex"), (true, None, Some(true), "simplex"), (false, Some("simplex"), None, "")] {
        anyhow::ensure!(write_home(before)? == 200, "agent.json as the case starts");
        let p = b.open_with_script(&format!("{}/settings", api.base), &hold(as404))?;
        let read = b.until(&p, &format!("typeof window.__read === 'function' && {ITS_OWN}"), wait);
        ask(b, &p, if want.is_some() { "link" } else { "unlink" }, want)?;
        let written = shows(b, &p, after);
        b.eval(&p, "(window.__read(), true)")?;
        let kept = settled(b, &p, after) && home_now() == (after == "simplex").then(|| json!("simplex"));
        stale.push(json!({ "as404": as404, "before": before, "read": read, "written": written, "kept": kept, "seen": b.eval(&p, &seen)? }));
        b.close(p)?;
    }
    s.ok(
        "a home read asked before a write and answered after it is let go: its old answer, or a 404, never moves the bell back after a link, nor an unlink before the first read is in",
        stale.iter().all(|c| c["read"] == true && c["written"] == true && c["kept"] == true),
        json!(stale),
    );
    // Alex's second review of #619: a home read that fails (a 503, as a
    // deploy answers) leaves it unknown, never stuck. Its agent.json's reads
    // refused while `__refuse` is not false
    let refusing = format!(
        "(() => {{ const real = window.fetch; window.__refused = 0; window.fetch = (u, o) => {{ if (window.__refuse !== false && (o?.method ?? 'GET') === 'GET' && String(u).endsWith({})) {{ window.__refused++; \
         const no = () => new Response(JSON.stringify({{ error: 'unavailable', message: 'refused for the test' }}), {{ status: 503, headers: {{ 'content-type': 'application/json' }} }}); \
         if (window.__hold === true) {{ window.__hold = false; return new Promise((done) => {{ window.__release = () => done(no()); }}); }} \
         return Promise.resolve(new Response(JSON.stringify({{ error: 'unavailable', message: 'refused for the test' }}), {{ status: 503, headers: {{ 'content-type': 'application/json' }} }})); }} return real(u, o); }}; }})();",
        js(&format!("/api/f/{agent}/file?path=agent.json"))
    );
    let unread_of = format!("document.querySelector('[data-home-unread={agent:?}]')");
    let painted = format!("(() => {{ const v = {seen}; return {pick_of}?.dataset.read === '1' && v.value === '' && !v.disabled && v.options.length === 2 && !{unread_of}?.checkVisibility(); }})()");
    // its first read refused, then Settings opened once reads answer: read again there
    let p = b.open_with_script(&format!("{}/", api.base), &refusing)?;
    let refused = b.until(&p, "window.__refused > 0 && location.pathname === '/'", wait);
    std::thread::sleep(std::time::Duration::from_millis(500));
    b.eval(&p, "(window.__refuse = false, true)")?;
    // (Settings' button pressed as the page has it: its sidebar may be folded)
    b.eval(&p, "(document.getElementById('settings').click(), true)")?;
    let reopened = b.until(&p, &painted, wait);
    let first = json!({ "refused": refused, "seen": b.eval(&p, &seen)? });
    b.close(p)?;
    s.ok("a home whose first read fails (a 503) is read again when Settings open, and the pick shows it", refused && reopened, first);
    // its read refused with Settings open: said under the pick, which waits; Try again reads it
    let p = b.open_with_script(&format!("{}/settings", api.base), &refusing)?;
    // the pick is its Edit dialog's: opened, as a person opens it
    b.until(&p, &format!("!!document.querySelector('[data-edit-agent={agent:?}]')"), wait);
    b.eval(&p, &format!("(document.querySelector('[data-edit-agent={agent:?}]').click(), true)"))?;
    let said = b.until(&p, &format!("!!document.getElementById('edit-agent')?.open && {unread_of}?.checkVisibility() === true && {pick_of}.disabled && {pick_of}.options.length === 0"), wait);
    let line = b.eval(&p, &format!("{unread_of}?.innerText ?? null"))?;
    b.eval(&p, &format!("({unread_of}?.scrollIntoView({{ block: 'center' }}), true)"))?;
    let _ = b.screenshot(&p, &shots.join("desktop-agent-home-unread.png"));
    // a list's refresh reads it again (`loadHomes`): one held out, as a
    // slow read is, while the hand is on Try again, made by a list change
    // (a fragment made). The line stays under the hand through it
    b.eval(&p, "(window.__hold = true, true)")?;
    let made = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": format!("{}-refresh", me.first), "template": "blank" })), &[])?;
    anyhow::ensure!(made.status == 200, "a fragment made, for a list's refresh: {made}");
    let held = said && b.until(&p, "typeof window.__release === 'function'", wait);
    // reads answer from the press of Try again on, so the read it starts is
    // the one that answers; the refresh's, asked before, is refused
    b.eval(&p, &format!("(document.addEventListener('click', (e) => {{ if (e.target.closest?.({})) window.__refuse = false; }}, true), true)", js(&format!("[data-home-unread={agent:?}] button"))))?;
    if held {
        b.click(&p, &format!("[data-home-unread={agent:?}] button"))?;
    }
    let retried = held && b.until(&p, &painted, wait);
    let second = json!({ "line": line, "held": held, "seen": b.eval(&p, &seen)? });
    // the refresh's read let go (refused), so nothing is left out
    b.eval(&p, "(window.__release?.(), true)")?;
    b.close(p)?;
    s.ok(
        "a home read that fails with Settings open says so under its pick in one line, with Try again, which stays under the hand while a list's refresh reads it, then reads it again and shows it",
        said && line.as_str().is_some_and(|l| l.contains("Couldn't read where it reaches you.") && l.contains("Try again")) && held && retried,
        second,
    );
    let refresh = made.body["name"].as_str().unwrap_or("").to_string();
    let deleted = shell(api, me.session, "DELETE", &format!("/api/f/{refresh}"), None, &[])?;
    anyhow::ensure!(deleted.status == 200, "the fragment made for a refresh deleted: {deleted}");
    super::computers::lever_with(api, &computer, json!({ "op": "simplex", "on": false }))?;
    super::computers::lever_with(api, &computer, json!({ "op": "always-on", "on": false }))?;
    anyhow::ensure!(write_home(None)? == 200, "agent.json as it was");
    // as the lanes after it expect it: no SimpleX chat
    let deleted = shell(api, me.session, "DELETE", &format!("/api/f/{sx}"), None, &[])?;
    anyhow::ensure!(deleted.status == 200, "its SimpleX chat deleted: {deleted}");
    Ok(())
}

/// What settings says when the read of agent.json a pick is written onto
/// fails (cell/shell/shell.js, `UNREAD_SETTINGS`).
const UNREAD_SETTINGS: &str = "Couldn't read this agent's settings, so nothing was changed. Try again.";

/// Settings' own models (Paul, 2026-10-08: "they should be able to connect
/// them from settings ideally"): OpenRouter's row is connected with a
/// press, through its own page (the fake's, which approves at once), with
/// no key pasted and no CLI; then each agent offers the provider's models
/// beside its tier's (named by the tier, never a vendor), and the one
/// picked is its agent.json's `model`, its tier kept, which its computer
/// runs its next turn on. Its tier again takes the model away;
/// disconnecting takes the offer, and a Disconnect that fails says so in
/// its row (#439); a Remove that answers once the person has gone to a
/// chat leaves them there.
fn models_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let row = format!("#settings-connections [data-provider={:?}]", crate::SWAP_ROUTER);
    b.reload(page)?;
    let offered = b.until(page, &format!("document.querySelector('{row}')?.dataset.state === 'not_set' && !!document.querySelector('{row} [data-action=sign-in]')"), wait);
    let pasted = b.eval(page, &format!("!!document.querySelector('{row} input')"))?;
    s.ok(
        "an own key with a sign-in is connected from its row with a press, never pasted: no key field, and no agent offers its models yet (only the deployment's routes)",
        offered && pasted == false && b.eval(page, "[...document.querySelectorAll('[data-model-for] option')].every((o) => o.value.startsWith('route:'))")? == true,
        b.eval(page, &format!("document.querySelector('{row}')?.innerText"))?,
    );
    // its window opens in the press itself, before the authorize call (one
    // opened once that answers is a popup Safari blocks, as Chrome does once
    // the press is 5 s old; #442): one the browser blocks is said in the
    // row, and starts nothing. The page's fetch counts the authorize calls
    // and holds them `slow` ms.
    let connect = format!("{row} [data-action=sign-in]");
    b.eval(page, "(() => { const f = window.fetch.bind(window); window.authorizes = 0; window.slow = 0; window.fetch = (u, o) => { if (!String(u).endsWith('/authorize')) return f(u, o); window.authorizes++; return new Promise((r) => setTimeout(r, window.slow)).then(() => f(u, o)); }; window.realOpen = window.open; window.open = () => null; return true; })()")?;
    sheet_of(b, page, &row)?;
    b.click(page, &connect)?;
    let blocked = b.until(page, &format!("document.querySelector('{row} .provider-said')?.textContent.includes('Allow pop-ups for this site')"), wait);
    let started = b.eval(page, "window.authorizes")?;
    s.ok(
        "a window the browser blocks is said in its row, with how to allow it and to try again, and starts nothing",
        blocked && started == 0,
        json!({ "said": b.eval(page, &format!("document.querySelector('{row} .provider-said')?.textContent ?? null"))?, "authorizes": started }),
    );
    // the press opens the provider's page, which sends the browser back to
    // the platform, the authorize call held past the press's 5 s; pressed
    // twice, as a person whose window is slow to come does
    b.eval(page, "(window.open = window.realOpen, window.slow = 6000, true)")?;
    let windows = b.pages()?.len();
    let keys_before = s.openrouter.keys().len();
    sheet_of(b, page, &row)?;
    b.click(page, &connect)?;
    b.click(page, &connect)?;
    let opened = s.eventually(std::time::Duration::from_secs(3), || b.pages().is_ok_and(|l| l.len() > windows));
    let waiting = b.eval(page, &format!("document.querySelector('{connect}')?.disabled === true && document.querySelector('{row} .provider-said')?.textContent === ''"))?;
    let callback = format!("/api/connections/{}/callback", crate::SWAP_ROUTER);
    let mut popup = None;
    let came_back = s.eventually(wait, || {
        popup = b.pages().ok().and_then(|l| l.into_iter().find(|(_, url)| url.contains(&callback)).map(|(id, _)| id));
        popup.is_some()
    });
    let authorizes = b.eval(page, "window.authorizes")?;
    s.ok(
        "its window opens in the press, before the authorize call answers, and Connect waits for it: a second press starts no second attempt (each replaces the browser's binding)",
        opened && waiting == true && authorizes == 1,
        json!({ "opened": opened, "waiting": waiting, "authorizes": authorizes }),
    );
    let said = match &popup {
        Some(id) => {
            let p = b.attach(id)?;
            let connected = b.until(&p, "document.body?.innerText.includes('is connected')", wait);
            let text = b.eval(&p, "document.body?.innerText ?? ''")?;
            b.close(p)?;
            (connected, text)
        }
        None => (false, Value::Null),
    };
    b.reload(page)?;
    let set = b.until(page, &format!("document.querySelector('{row}')?.dataset.state === 'set' && !!document.querySelector('{row} [data-action=disconnect]')"), wait);
    let manage = b.eval(page, &format!("document.querySelector('{row} a[target=_blank][rel=noopener]')?.href ?? null"))?;
    s.ok(
        "pressed, its provider's page sends the browser back to the platform, which says it is connected; settings shows it connected, a Disconnect, and the provider's page to revoke the key",
        came_back && said.0 && set && s.openrouter.keys().len() == keys_before + 1 && manage == "https://openrouter.ai/settings/keys",
        json!({ "popup": said.1, "manage": manage }),
    );
    // each agent offers the provider's models after the deployment's routes,
    // each by its label and its model's id, as their computer's view names them
    let lead = b.eval(page, "document.querySelector('[data-model-for]')?.dataset.modelFor ?? ''")?.as_str().unwrap_or("").to_string();
    let read = b.until(page, &format!("document.querySelector('[data-model-for={lead:?}]')?.dataset.read === '1'"), wait);
    let options = b.eval(page, &format!("[...(document.querySelector('[data-model-for={lead:?}]')?.options ?? [])].map((o) => [o.value, o.textContent])"))?;
    let options = options.as_array().cloned().unwrap_or_default();
    let agent_json = || shell(api, session, "GET", &format!("/api/f/{lead}/file?path=agent.json"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let before = agent_json();
    let view = || shell(api, session, "GET", "/api/computers", None, &[]).map(|r| r.body["computers"][0].clone()).unwrap_or(Value::Null);
    let runs_on = |v: &Value| v["agents"].as_array().and_then(|l| l.iter().find(|a| a["fragment"] == lead.as_str())).map(|a| a["modelProviders"].clone()).unwrap_or(Value::Null);
    let connected = view();
    let choices = connected["models"]["choices"].as_array().cloned().unwrap_or_default();
    let routes: Vec<(String, String, String)> = choices.iter().map(|r| (r["name"].as_str().unwrap_or("").into(), r["label"].as_str().unwrap_or("").into(), r["id"].as_str().unwrap_or("").into())).collect();
    let cheap = routes.first().map(|r| r.2.clone()).unwrap_or_default();
    let vendor = b.eval(page, "document.getElementById('settings-page').innerText.includes('Workers AI') || [...document.querySelectorAll('[data-model-for] option')].some((o) => o.textContent.includes('Workers AI'))")?;
    let labels = [("cheap", crate::RECOMMENDED_LABEL), ("medium", crate::STANDARD_LABEL), (crate::THIRD_ROUTE, crate::THIRD_LABEL)];
    s.ok(
        "then each agent offers every route the deployment lists, in its order, each by its label and its model's id as their computer's view lists it (the one it runs on now picked), then the provider's models, and no vendor: no Workers AI anywhere in settings; the view lists each route and the providers whose models the agent may run",
        read && !lead.is_empty()
            && before["tier"] == "cheap"
            && connected["models"]["default"] == "cheap"
            && routes.len() == labels.len()
            && routes.iter().zip(labels).all(|((name, label, id), want)| (name.as_str(), label.as_str()) == want && !id.is_empty() && id != name)
            && options.len() > routes.len()
            && routes.iter().zip(&options).all(|((name, label, id), o)| o[0] == format!("route:{name}").as_str() && o[1] == format!("{label} · {id}").as_str())
            && options.iter().any(|o| o[0] == "openrouter anthropic/claude-sonnet-5.5" && o[1] == "Claude Sonnet 5.5")
            && vendor == false
            && runs_on(&connected) == json!([crate::SWAP_ROUTER]),
        json!({ "options": options, "agentJson": before, "workersAi": vendor, "view": connected }),
    );
    let pick = |b: &mut Browser, value: &str| -> Result<bool> {
        b.eval(page, &format!("(() => {{ const p = document.querySelector('[data-model-for={lead:?}]'); p.value = {value:?}; p.dispatchEvent(new Event('change')); return true; }})()"))?;
        Ok(b.until(page, &format!("document.querySelector('[data-model-for={lead:?}]')?.dataset.saved === {value:?}"), wait))
    };
    let saved = pick(b, "openrouter anthropic/claude-sonnet-5.5")?;
    let after = agent_json();
    b.eval(page, &format!("(document.querySelector('[data-model-for={lead:?}]')?.scrollIntoView({{ block: 'center' }}), true)"))?;
    let _ = b.screenshot(page, &shots.join("desktop-own-models.png"));
    b.eval(page, &format!("(document.querySelector('{row}')?.scrollIntoView({{ block: 'center' }}), true)"))?;
    let _ = b.screenshot(page, &shots.join("desktop-own-models-connected.png"));
    own_key_shots(b, page, &row, shots, "own-key-signed-in")?;
    s.ok(
        "picked, Fast and Deep start on the selected own model at High, its tier kept, and no colour (its identity's)",
        saved && after["model"] == json!({ "provider": "openrouter", "id": "anthropic/claude-sonnet-5.5", "deep": { "provider": "openrouter", "id": "anthropic/claude-sonnet-5.5", "reasoning": "high" } }) && after["tier"] == before["tier"] && after.get("color").is_none(),
        json!({ "before": before, "after": after }),
    );
    let deep_model = format!("document.querySelector('[data-deep-model-for={lead:?}]')");
    let deep_effort = format!("document.querySelector('[data-deep-reasoning-for={lead:?}]')");
    let choose_mode = |b: &mut Browser, selector: &str, value: &str| -> Result<bool> {
        b.eval(page, &format!("(() => {{const p={selector};p.value={value:?};p.dispatchEvent(new Event('change'));return true;}})()"))?;
        Ok(b.until(page, &format!("{selector}.dataset.saved === {value:?} && !{selector}.disabled"), wait))
    };
    let deep_saved = choose_mode(b, &deep_model, "openrouter z-ai/glm-5.3")?;
    let max_saved = choose_mode(b, &deep_effort, "max")?;
    let fast_changed = pick(b, "openrouter z-ai/glm-5.3")?;
    let fast_back = pick(b, "openrouter anthropic/claude-sonnet-5.5")?;
    let modes = agent_json();
    s.ok("BYO model rows change independently: Deep's model and Max effort survive two Fast model changes", deep_saved && max_saved && fast_changed && fast_back && modes["model"]["id"] == "anthropic/claude-sonnet-5.5" && modes["model"]["deep"] == json!({"provider":"openrouter","id":"z-ai/glm-5.3","reasoning":"max"}), &modes);
    // its page (its row's Open) names the model it runs: that one, while its
    // computer gives it the provider's models; narrowed from the provider,
    // its tier's, by its id (Paul, 2026-10-20: it said "cheap model"), and
    // back again, each with no reload (its owner's view tells the shell)
    // (its Open, beside its Skills)
    b.eval(page, &format!("([...document.querySelectorAll('.agent-setting[data-agent={lead:?}] button.row')].find((b) => b.textContent === 'Open')?.click(), true)"))?;
    let its_page = api.site_origin(&lead);
    let shows = |b: &mut Browser, want: &str| s.eventually(wait, || b.eval_in_frame(page, &its_page, "document.getElementById('tier')?.textContent ?? null").ok() == Some(json!(want)));
    let own_shown = shows(b, "anthropic/claude-sonnet-5.5 (openrouter)");
    let narrow = |list: Value| shell(api, session, "PUT", &format!("/api/computers/{}/agents/{lead}/connections", connected["computer"].as_str().unwrap_or("")), Some(&json!({ "connections": list })), &[]);
    let narrowed = narrow(json!([]))?;
    let tier_shown = narrowed.status == 200 && shows(b, &cheap);
    let unused = runs_on(&view());
    let _ = b.screenshot(page, &shots.join("agent-page-model-unused.png"));
    let widened = narrow(Value::Null)?;
    let own_again = widened.status == 200 && shows(b, "anthropic/claude-sonnet-5.5 (openrouter)");
    s.ok(
        "its page names the model it runs by its id: its own while its computer gives it the provider's models; narrowed from the provider, its tier's (the view names none it may run), never the one agent.json names; widened, its own again",
        own_shown && tier_shown && unused.is_null() && own_again,
        json!({ "page": b.eval_in_frame(page, &its_page, "document.getElementById('tier')?.textContent ?? null").ok(), "tier": cheap, "narrowed": unused }),
    );
    close_sheets(b, page)?;
    b.click(page, "#settings")?;
    b.until(page, &format!("location.pathname === '/settings' && !!document.querySelector('[data-model-for={lead:?}]')"), wait);
    b.reload(page)?;
    let shown = b.until(page, &format!("document.querySelector('[data-model-for={lead:?}]')?.dataset.read === '1' && document.querySelector('[data-model-for={lead:?}]').value === 'openrouter anthropic/claude-sonnet-5.5'"), wait);
    let back = pick(b, "route:cheap")?;
    let gone = agent_json();
    s.ok("settings shows it again as picked; its route again takes the model away, its tier kept", shown && back && gone.get("model").is_none() && gone["tier"] == before["tier"], &gone);
    // the other route: the agent's tier, and back (Paul, 2026-10-24: Standard is one pick away)
    let standard = pick(b, "route:medium")?;
    let on_standard = agent_json();
    let private = pick(b, "route:cheap")?;
    let on_private = agent_json();
    s.ok(
        "picked, the other route is the agent's route (medium), no model of its own; picked back, the first again",
        standard && on_standard["tier"] == "medium" && on_standard.get("model").is_none() && private && on_private["tier"] == "cheap",
        json!({ "standard": on_standard, "private": on_private }),
    );
    // a Disconnect that does not go through (#439): settings reload, its row
    // still connected, saying so, with Disconnect to try again
    let said = format!("document.querySelector('{row} .provider-said')");
    b.eval(page, &refuse_once("DELETE", &format!("/api/connections/{}/key$", crate::SWAP_ROUTER)))?;
    sheet_of(b, page, &row)?;
    b.click(page, &format!("{row} [data-action=disconnect]"))?;
    let told = b.until(
        page,
        &format!("document.querySelector('{row}')?.dataset.state === 'set' && {said}?.textContent === {} && {said}.checkVisibility() && document.querySelector('{row} [data-action=disconnect]')?.disabled === false", js(UNREMOVED)),
        wait,
    );
    s.ok(
        "a Disconnect that does not go through: its row, reloaded, still connected, says That didn't go through. Try again., with Disconnect to try again",
        told,
        b.eval(page, &format!("document.querySelector('{row}')?.innerText"))?,
    );
    // disconnected: the key goes, and no agent offers its models
    sheet_of(b, page, &row)?;
    b.click(page, &format!("{row} [data-action=disconnect]"))?;
    let off = b.until(page, &format!("document.querySelector('{row}')?.dataset.state === 'not_set' && !{said}?.textContent && [...document.querySelectorAll('[data-model-for] option')].every((o) => o.value.startsWith('route:'))"), wait);
    let left = runs_on(&view());
    s.ok(
        "pressed again, Disconnect takes the key away, the failure no longer said, and no agent offers its models (only the routes), nor may run them",
        off && left.is_null(),
        json!({ "row": b.eval(page, &format!("document.querySelector('{row}')?.innerText"))?, "modelProviders": left }),
    );
    // an action's answer once the person has gone to a chat leaves them in
    // it (#439): an own key's Remove, its answer held while a chat opens
    let own = format!("#settings-connections [data-provider={:?}]", crate::SWAP_OWN);
    let key = format!("/api/connections/{}/key", crate::SWAP_OWN);
    let saved = shell(api, session, "PUT", &key, Some(&json!({ "key": "mail-left-e2e-55aa" })), &[])?;
    b.reload(page)?;
    let set = b.until(page, &format!("document.querySelector('{own}')?.dataset.state === 'set'"), wait);
    b.eval(page, &hold("DELETE", &format!("{key}$"), Hold::Answer))?;
    sheet_of(b, page, &own)?;
    b.click(page, &format!("{own} [data-action=remove-key]"))?;
    let held = b.until(page, "!!window.__held.release", wait);
    open_row(b, page, chat, wait)?;
    b.eval(page, "(window.__held.release?.(), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let seen = b.eval(page, "({ path: location.pathname, settings: !document.getElementById('settings-page').hidden, chat: [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment ?? null })")?;
    b.eval(page, "(window.__held.restore(), true)")?;
    let listed = shell(api, session, "GET", "/api/connections", None, &[])?;
    let gone = listed.body["providers"].as_array().and_then(|l| l.iter().find(|p| p["provider"] == crate::SWAP_OWN)).map(|p| p["state"].clone()).unwrap_or(Value::Null);
    s.ok(
        "a Remove that answers once the person has gone to a chat takes the key away and leaves them in the chat: settings stay hidden",
        saved.status == 200 && set && held && settled && seen == json!({ "path": "/", "settings": false, "chat": chat }) && gone == "not_set",
        json!({ "seen": seen, "state": gone }),
    );
    close_sheets(b, page)?;
    b.click(page, "#settings")?;
    anyhow::ensure!(b.until(page, &format!("location.pathname === '/settings' && document.querySelector('{own}')?.dataset.state === 'not_set'"), wait), "settings again");
    Ok(())
}

/// What a connection's row says when its Disconnect or Remove did not go
/// through (shell.js `unremoved`).
const UNREMOVED: &str = "That didn't go through. Try again.";

/// A failure belongs to the visit of settings it was pressed in (#462
/// review): an own key's Remove, then an agent's chip, each held before it
/// is sent while a chat opens and settings open again, then refused; and a
/// Remove refused at once, its reload's read held while a chat opens and
/// settings open again: the settings shown say nothing of it, the key
/// still set and the chip as it was. And the same key's Remove pressed in
/// two visits, both refused, in either order: the newer visit's failure is
/// what is said. The key taken away after.
fn left_and_back_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let own = format!("#settings-connections [data-provider={:?}]", crate::SWAP_OWN);
    let key = format!("/api/connections/{}/key", crate::SWAP_OWN);
    let chip = "#settings-connections [data-provider=\"perplexity\"] [data-agent]";
    let pressed = format!("document.querySelector({})?.getAttribute('aria-pressed') === 'true' && document.querySelector({}).disabled === false", js(chip), js(chip));
    let open_settings = "(document.getElementById('settings').click(), true)";
    let saved = shell(api, session, "PUT", &key, Some(&json!({ "key": "mail-back-e2e-55aa" })), &[])?;
    b.reload(page)?;
    let set = format!("location.pathname === '/settings' && document.querySelector('{own}')?.dataset.state === 'set' && !!document.querySelector('{own} [data-action=remove-key]')");
    let ready = saved.status == 200 && b.until(page, &format!("{set} && {pressed}"), wait);

    // the Remove: held, a chat, settings again, then refused
    b.eval(page, &hold("DELETE", &format!("{key}$"), Hold::Request))?;
    sheet_of(b, page, &own)?;
    b.click(page, &format!("{own} [data-action=remove-key]"))?;
    let held = b.until(page, "!!window.__held.release", wait);
    open_row(b, page, chat, wait)?;
    b.eval(page, open_settings)?;
    let back = b.until(page, &set, wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let row = b.eval(page, &format!("({{ state: document.querySelector('{own}')?.dataset.state ?? null, said: document.querySelector('{own} .provider-said')?.textContent ?? '' }})"))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "a Remove refused once the person has left settings and come back says nothing in the settings shown: the key still set",
        ready && held && back && settled && row == json!({ "state": "set", "said": "" }),
        &row,
    );

    // the Remove refused here, its reload's read held while a chat opens
    // and settings open again; then let go
    b.eval(page, &hold("GET", "^/api/connections$", Hold::Answer))?;
    b.eval(page, &refuse_once("DELETE", &format!("{key}$")))?;
    sheet_of(b, page, &own)?;
    b.click(page, &format!("{own} [data-action=remove-key]"))?;
    let held = b.until(page, "!!window.__held.release", wait);
    open_row(b, page, chat, wait)?;
    b.eval(page, open_settings)?;
    let back = b.until(page, &set, wait);
    let shown = b.eval(page, &format!("document.querySelector('{own} .provider-said')?.textContent ?? ''"))?;
    b.eval(page, "(window.__held.release?.(), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let row = b.eval(page, &format!("({{ state: document.querySelector('{own}')?.dataset.state ?? null, said: document.querySelector('{own} .provider-said')?.textContent ?? '' }})"))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "a Remove refused in one visit of settings, its reload held until the person has left and come back, says nothing in the settings shown, then or once let go",
        held && back && settled && shown == "" && row == json!({ "state": "set", "said": "" }),
        json!({ "shown": shown, "after": row }),
    );

    // the same key's Remove pressed in two visits, both refused: the newer
    // visit's first, then the older one's; then the other way round. The
    // newer visit's failure is said either way.
    let said = format!("(document.querySelector('{own} .provider-said')?.textContent ?? '')");
    let remove = format!("(document.querySelector('{own} [data-action=remove-key]').click(), true)");
    let failed_here = format!("{set} && {said} === {}", js(UNREMOVED));
    b.eval(page, &hold("DELETE", &format!("{key}$"), Hold::Request))?;
    b.eval(page, &remove)?;
    let held = b.until(page, "!!window.__held.release", wait);
    open_row(b, page, chat, wait)?;
    b.eval(page, open_settings)?;
    let back = b.until(page, &set, wait);
    b.eval(page, &refuse_once("DELETE", &format!("{key}$")))?;
    b.eval(page, &remove)?;
    let newer = b.until(page, &failed_here, wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let kept = b.eval(page, &failed_here)?;
    let seen = b.eval(page, &said)?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "the same key's Remove refused in a newer visit of settings, then the older visit's refused: the newer visit's failure is still said",
        held && back && newer && settled && kept == true,
        &seen,
    );
    b.eval(page, &hold("DELETE", &format!("{key}$"), Hold::Request))?;
    b.eval(page, &remove)?;
    let held = b.until(page, "!!window.__held.release", wait);
    b.eval(page, "(window.__older = window.__held, true)")?;
    open_row(b, page, chat, wait)?;
    b.eval(page, open_settings)?;
    let back = b.until(page, &format!("{set} && {said} === ''"), wait);
    b.eval(page, &hold("DELETE", &format!("{key}$"), Hold::Request))?;
    b.eval(page, &remove)?;
    let held_newer = b.until(page, "!!window.__held.release", wait);
    b.eval(page, "(window.__older.release?.('refuse'), true)")?;
    let settled = b.until(page, "window.__older.inflight === 0 && performance.now() - window.__older.quiet > 500", wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    let newer = b.until(page, &failed_here, wait);
    let seen = b.eval(page, &said)?;
    b.eval(page, "(window.__held.restore(), window.__older.restore(), true)")?;
    s.ok(
        "the same key's Remove refused in an older visit of settings, then the newer visit's refused: the newer visit's failure is said",
        held && back && held_newer && settled && newer,
        &seen,
    );

    // the chip: held, a chat, settings again, then refused
    b.eval(page, &hold("PUT", "/agents/[^/]+/connections$", Hold::Request))?;
    b.eval(page, &format!("(document.querySelector({}).click(), true)", js(chip)))?;
    let held = b.until(page, "!!window.__held.release", wait);
    open_row(b, page, chat, wait)?;
    b.eval(page, open_settings)?;
    let back = b.until(page, &pressed, wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    let settled = b.until(page, HELD_SETTLED, wait);
    let quiet = b.eval(page, &format!("document.getElementById('notice').hidden && {pressed}"))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "an agent's chip refused once the person has left settings and come back says nothing in the settings shown: the chip as it was",
        held && back && settled && quiet == true,
        b.eval(page, "document.getElementById('notice').innerText")?,
    );
    shell(api, session, "DELETE", &key, None, &[])?;
    b.reload(page)?;
    anyhow::ensure!(b.until(page, &format!("document.querySelector('{own}')?.dataset.state === 'not_set' && {pressed}"), wait), "settings, the key gone");
    close_sheets(b, page)?;
    Ok(())
}

/// How soon an open shell shows a change to its person's list, made
/// anywhere: "within a few seconds", with no reload.
const SIDEBAR_LIVE_WAIT: std::time::Duration = std::time::Duration::from_secs(5);

/// The sidebar is live (Paul on p5, 2026-10-05: "Fred published a
/// calories app but it didn't show up in my apps list on the left until I
/// reloaded"). Method: the shell open in two tabs; an agent of the
/// person's, acting for them (`?for=<owner>`, as their computer's egress
/// signs a `fragment` CLI's requests in agent mode), makes an app and
/// deploys it through the API. Valid: both tabs list it within a few
/// seconds, with no reload, and its card once the platform shoots it; the
/// first tab's open chat is not reloaded, and the rows it showed are the
/// same elements (patched in place), but those that now show something
/// else: drawn again showing the same, a row is the bug (`patch` keeps a
/// row only when it is the same). What else may change meanwhile is real:
/// the agent this registers comes in beside its person in the chats shared
/// with them (decision 44), so "Their chat"'s row gains its face, sent when
/// the list next sends that row. Then the same for an app someone else
/// shares with them, one deleted elsewhere, and one archived in the other
/// tab.
fn sidebar_live(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let me = super::signin::who(api, session)?["id"].as_str().unwrap_or("").to_string();
    // their agent: a key of theirs (`fragment login`'s) registers it
    let keys = fragment_nip98::Keys::generate();
    api.approve(session, &keys)?;
    let (agent, _) = super::delegation::agent_of(api, &keys)?;
    let second = b.open(&format!("{}/", api.base))?;
    let ready = b.until(&second, "!document.getElementById('layout').hidden && document.querySelectorAll('#apps [data-key^=\"app:\"]').length === 1", wait);
    // what the first tab shows: its open chat (counting its frame's loads) and its rows, marked
    let marked = b.eval(
        page,
        "(() => { const f = [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden); window.__loads = 0; f?.addEventListener('load', () => window.__loads++); \
         window.__open = f?.dataset.fragment ?? null; const rows = [...document.querySelectorAll('#chats .row[data-key], #apps [data-key]')]; window.__drawn = {}; rows.forEach((r) => { r.__kept = true; window.__drawn[r.dataset.key] = r.outerHTML; }); return rows.length; })()",
    )?;
    let row = |name: &str| format!("document.querySelector({})", js(&format!("#apps [data-key={}]", js(&format!("app:{name}")))));
    let both = |b: &mut Browser, expr: &str| b.until(page, expr, SIDEBAR_LIVE_WAIT) && b.until(&second, expr, SIDEBAR_LIVE_WAIT);

    // the agent makes an app for its owner, writes its page, and deploys it
    let as_agent = |method: &str, path: &str, body: Value| api.signed(&agent, method, &format!("{path}?for={me}"), Some(&body));
    // the first tab is the one the person looks at
    b.front(page)?;
    let made = as_agent("POST", "/api/fragments", json!({ "label": "meals", "template": "blank" }))?;
    let t0 = std::time::Instant::now();
    let name = made.body["name"].as_str().unwrap_or("").to_string();
    let first = b.until(page, &row(&name), SIDEBAR_LIVE_WAIT);
    let first_ms = t0.elapsed().as_millis() as u64;
    let other_tab = b.until(&second, &row(&name), SIDEBAR_LIVE_WAIT);
    let second_ms = t0.elapsed().as_millis() as u64;
    let shown = first && other_tab;
    println!("      (the agent's app showed in the open tab in {first_ms} ms, in the second by {second_ms} ms)");
    let page_html = "<!doctype html><title>Meals</title><h1>Meals</h1><p>What we ate today.</p>";
    let wrote = as_agent("POST", &format!("/api/f/{name}/files"), json!({ "message": "the page", "files": [{ "path": "site/index.html", "text": page_html }] }))?;
    let deployed = as_agent("POST", &format!("/api/f/{name}/deploy"), json!({}))?;
    s.ok(
        "an app the person's agent makes for them shows in the open shell's dock within a few seconds, with no reload, and in a second tab",
        ready && made.status == 200 && shown,
        json!({ "made": made.status, "firstInMs": first_ms, "secondInMs": second_ms, "first": b.eval(page, "[...document.querySelectorAll('#apps [data-key]')].map((r) => r.dataset.key)")?, "second": b.eval(&second, "[...document.querySelectorAll('#apps [data-key]')].map((r) => r.dataset.key)")? }),
    );
    if s.shoots_cards() {
        let carded = b.until(
            page,
            &format!("(() => {{ {}?.dispatchEvent(new PointerEvent('pointerenter', {{ pointerType: 'mouse' }})); const i = document.querySelector('.card-peek:not([hidden]) img'); return !!i && i.src.startsWith('blob:'); }})()", row(&name)),
            super::site::CARD_WAIT,
        );
        b.eval(page, &format!("({}?.dispatchEvent(new PointerEvent('pointerleave')), true)", row(&name)))?;
        s.ok("its icon shows its card once the platform shoots its deploy", wrote.status == 200 && deployed.status == 200 && carded, json!([wrote.status, deployed.status]));
    } else {
        anyhow::ensure!(wrote.status == 200 && deployed.status == 200, "the agent's app written and deployed: {} {}", wrote.status, deployed.status);
        s.skip_card("its icon shows its card once the platform shoots its deploy");
    }
    let kept = b.eval(
        page,
        "(() => { const f = [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden); return { loads: window.__loads, open: f?.dataset.fragment ?? null, was: window.__open, \
         kept: [...document.querySelectorAll('#chats .row[data-key], #apps [data-key]')].filter((r) => r.__kept || (r.dataset.key in window.__drawn && r.outerHTML !== window.__drawn[r.dataset.key])).length, \
         lost: Object.keys(window.__drawn).flatMap((k) => { const r = [...document.querySelectorAll('#chats .row[data-key], #apps [data-key]')].find((x) => x.dataset.key === k); \
           return !r ? [{ key: k, gone: true }] : r.__kept || r.outerHTML !== window.__drawn[k] ? [] : [{ key: k, drawn: r.outerHTML }]; }) }; })()",
    )?;
    s.ok(
        "the open chat stays open, its frame not reloaded, and the rows shown before are the same elements (patched in place), but those that now show something else (an agent's work done, a face come in)",
        kept["loads"] == 0 && kept["open"] == kept["was"] && !kept["open"].is_null() && kept["kept"] == marked && marked.as_i64().is_some_and(|n| n > 0),
        json!({ "kept": kept, "marked": marked }),
    );
    let _ = b.screenshot(page, &shots.join("desktop-sidebar-live.png"));

    // shared by someone else, deleted elsewhere, archived in the other tab
    let other = api.person()?;
    let theirs = api.qualified(&other, "potluck")?;
    let r = api.create(&other, &theirs)?;
    anyhow::ensure!(r.status == 200, "the other person's app: {r}");
    let r = api.share(&theirs, &me, "viewer")?;
    let lent = both(b, &format!("{}?.dataset.role === 'viewer' && {}.title.endsWith('(viewer)')", row(&theirs), row(&theirs)));
    s.ok("an app someone else shares with them shows in both tabs' docks, as a viewer's", r.status == 200 && lent, &r);
    let there = b.eval(page, &format!("!!{}", row(&name)))? == true;
    let r = shell(api, session, "DELETE", &format!("/api/f/{name}"), None, &[])?;
    let gone = both(b, &format!("!{}", row(&name)));
    s.ok("an app deleted elsewhere leaves both tabs' docks", there && r.status == 200 && gone, &r);
    // the other tab archives it as its page does (the app's menu's call), and says nothing to the first
    b.eval(&second, &format!("(fetch('/api/fragments/{theirs}/archived', {{ method: 'PUT', headers: {{ 'x-fragment-shell': '1', 'content-type': 'application/json' }}, body: '{{\"archived\":true}}' }}), true)"))?;
    let archived = b.until(page, &format!("!{}", row(&theirs)), SIDEBAR_LIVE_WAIT);
    shell(api, session, "PUT", &format!("/api/fragments/{theirs}/archived"), Some(&json!({ "archived": false })), &[])?;
    let back = b.until(page, &row(&theirs), SIDEBAR_LIVE_WAIT);
    s.ok("one archived in the other tab leaves the first's, and comes back unarchived", lent && archived && back, "");
    b.close(second)?;
    Ok(())
}

/// A shell whose first list socket is never answered (its upgrade held, as
/// a dropped connection or a phone's changing network leaves one: only a
/// close opened it again, and a page back on screen opened one only when it
/// had none, so its sidebar stayed as it was until a reload). Valid: the
/// page closes it once it has waited past any healthy open
/// (`LIST_OPEN_WAIT_MS`), opens another, and is live again: an app
/// archived elsewhere leaves its dock, and comes back unarchived, with no
/// reload; so does one taken off the dock, and put back (#587).
fn held_list_socket(s: &mut Suite, api: &Api, b: &mut Browser, main: &Page, session: &str) -> Result<()> {
    // the open wait and its first wait, jittered
    let wait = std::time::Duration::from_secs(30);
    // the new socket's open, after the close
    let live = std::time::Duration::from_secs(10);
    let page = b.open_with_script(&format!("{}/", api.base), &crate::browser::hold_first_socket("/api/fragments/watch"))?;
    b.viewport(&page, 1280, 800, false)?;
    let app = "document.querySelector('#apps [data-key^=\"app:\"]')?.dataset.key.slice(4) ?? ''";
    let shown = b.until(&page, &format!("!document.getElementById('layout').hidden && ({app}) !== ''"), wait);
    let name = b.eval(&page, app)?.as_str().unwrap_or("").to_string();
    let closed = b.until(&page, "window.__heldSockets === 1 && window.__heldClosed === 1", wait);
    let row = format!("document.querySelector({})", js(&format!("#apps [data-key={}]", js(&format!("app:{name}")))));
    let archive = |on: bool| shell(api, session, "PUT", &format!("/api/fragments/{name}/archived"), Some(&json!({ "archived": on })), &[]);
    let r = archive(true)?;
    let left = b.until(&page, &format!("!{row}"), live);
    let r2 = archive(false)?;
    let back = b.until(&page, &format!("!!{row}"), live);
    s.ok(
        "a shell whose first list socket is never answered closes it once it has waited past any healthy open, opens another, and its dock follows an app archived elsewhere, and unarchived, with no reload",
        shown && closed && r.status == 200 && r2.status == 200 && left && back,
        json!({ "app": name, "held": b.eval(&page, "[window.__heldSockets, window.__heldClosed]")?, "left": left, "back": back }),
    );
    // the person's own dock (#587): taken off elsewhere, put back
    let dock = |on: bool| shell(api, session, "PUT", &format!("/api/fragments/{name}/dock"), Some(&json!({ "dock": on })), &[]);
    let r = dock(false)?;
    let left = b.until(&page, &format!("!{row}"), live);
    let r2 = dock(true)?;
    let back = b.until(&page, &format!("!!{row}"), live);
    s.ok("and an app taken off the dock elsewhere leaves it, and comes back put on it, with no reload", r.status == 200 && r2.status == 200 && left && back, json!({ "app": name, "left": left, "back": back }));
    b.close(page)?;
    // the person's own tab, on screen again
    b.front(main)?;
    Ok(())
}

/// The person's own skills fragments (kind `skills`, theirs), as their list says.
fn own_skills(api: &Api, session: &str) -> Result<Vec<String>> {
    let list = shell(api, session, "GET", "/api/fragments", None, &[])?;
    Ok(list.body["fragments"].as_array().into_iter().flatten().filter(|f| f["kind"] == "skills" && f["role"] == "owner").filter_map(|f| f["name"].as_str().map(str::to_string)).collect())
}

/// The managed skills from settings (decision 17; Paul, 2026-11-04: one
/// row): a person with an agent and no skills fragment (theirs deleted
/// here; people set up before 2026-10-03 have none). Valid: Settings'
/// Skills offers Open, which makes the fragment from the blessed template
/// and opens the Skills page on it (skills-page.js). Replay: loaded again,
/// there is no second. Loading makes none unasked.
fn add_skills_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let before = own_skills(api, session)?;
    let Some(old) = before.first().cloned() else {
        s.ok("the shell made the person's skills fragment at setup", false, json!(before));
        return Ok(());
    };
    let r = shell(api, session, "DELETE", &format!("/api/f/{old}"), None, &[])?;
    b.reload(page)?;
    let open = "document.querySelector('#settings-skills [data-action=open-skills]')";
    let offered = b.until(page, &format!("!!{open}"), wait);
    let none = own_skills(api, session)?;
    s.ok("with it deleted, their settings' Skills still offers Open, and loading made none", r.status == 200 && offered && none.is_empty(), json!({ "deleted": r.status, "skills": none }));
    b.eval(page, &format!("({open}.click(), true)"))?;
    let made = s.eventually(wait, || own_skills(api, session).is_ok_and(|l| l.len() == 1));
    let now = own_skills(api, session)?;
    let name = now.first().cloned().unwrap_or_default();
    // listed as it is made; its template's first commit lands a moment later
    let manifest_of = || shell(api, session, "GET", &format!("/api/f/{name}/manifest"), None, &[]);
    s.eventually(wait, || manifest_of().is_ok_and(|m| m.body["template"] == "skills"));
    let manifest = manifest_of()?;
    let window = b.until(page, "location.pathname === '/skills' && !!document.querySelector('#skills-page .skills-tab')", wait);
    s.ok(
        "Open makes them one from the blessed template, and opens the Skills page",
        made && manifest.body["template"] == "skills" && window,
        json!({ "skills": now, "manifest": manifest.body, "window": window }),
    );
    back_to_settings(b, page, wait);
    b.reload(page)?;
    b.until(page, "!!document.getElementById('settings-skills')", wait);
    let again = own_skills(api, session)?;
    s.ok("loaded again, there is no second", again == now, json!(again));
    Ok(())
}

/// The skills in settings (decision 17; Paul, 2026-11-04): the shell made
/// the person's skills fragment at setup, and Settings' Skills is one row,
/// Open, with no list of them; an agent's own skills (its fragment's
/// `skills/`) are its item's Skills in Agents, which opens its files there.
fn skills_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let list = shell(api, session, "GET", "/api/fragments", None, &[])?;
    let mine = |kind: &str| list.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["kind"] == kind && f["role"] == "owner")).and_then(|f| f["name"].as_str()).map(str::to_string);
    let (Some(skills), Some(agent)) = (mine("skills"), mine("agent")) else {
        s.ok("the shell made the person's skills fragment at setup, beside their agent", false, &list);
        return Ok(());
    };
    s.ok("the shell made the person's skills fragment at setup, beside their agent", true, &skills);
    let section = b.until(page, &format!("document.getElementById('settings-skills')?.dataset.fragment === {}", js(&skills)), wait);
    let rows = b.eval(page, "[...document.querySelectorAll('#settings-skills .settings-line, #settings-skills .settings-action-line, #settings-skills [data-skill], #settings-skills [data-category]')].map((e) => e.innerText.trim())")?;
    let row = b.eval(page, "({ sub: document.querySelector('#settings-skills .settings-sub')?.innerText.trim() ?? '', icon: !!document.querySelector('#settings-skills [data-action=open-skills] svg') })")?;
    s.ok(
        "settings' Skills is one row, Skills with its line and Open (with its icon), listing none of them",
        section && rows.as_array().is_some_and(|l| l.len() == 1 && l[0].as_str().is_some_and(|t| t.starts_with("Skills") && t.ends_with("Open"))) && row["sub"].as_str().is_some_and(|t| !t.is_empty()) && row["icon"] == true,
        json!({ "rows": rows, "row": row }),
    );
    // an agent's own skill, in its fragment: its item's Skills opens its files there
    let own = "---\nname: garden-notes\ndescription: What this garden needs.\n---\n";
    let w = shell(api, session, "POST", &format!("/api/f/{agent}/files"), Some(&json!({ "files": [{ "path": "skills/garden-notes/SKILL.md", "text": own }], "key": "own-skill" })), &[])?;
    b.reload(page)?;
    let button = format!("document.querySelector({})", js(&format!("[data-skills-for=\"{agent}\"]")));
    let offered = b.until(page, &format!("!!{button} && !{button}.hidden"), wait);
    b.eval(page, &format!("({button}?.click(), true)"))?;
    let window = b.until(page, &format!("!!document.querySelector({})", js(&format!("#stack .pane[data-key=\"tree:{agent}\"] iframe"))), wait);
    let opened = s.eventually(wait, || b.eval_in_frame(page, &agent, "document.querySelector('#tree .row.active')?.dataset.path ?? null").ok() == Some(json!("skills/garden-notes/SKILL.md")));
    s.ok(
        "an agent's item in Agents has Skills, which opens its files at skills/, its own skill open there",
        w.status == 200 && offered && window && opened,
        json!({ "write": w.status, "offered": offered, "window": window, "open": b.eval_in_frame(page, &agent, "({ hash: location.hash, active: document.querySelector('#tree .row.active')?.dataset.path ?? null })").unwrap_or(Value::Null) }),
    );
    back_to_settings(b, page, wait);
    optional_skills_ui(s, api, b, page, session, &skills)
}

/// The Skills page's library: the pinned Hermes image's optional skills
/// (the release's catalog the shell publishes), each a switch. Valid:
/// switched on, the fragment holds its `optional/hermes/<id>.on`, which
/// is what the image's boot installs; switched off, it is gone. A labelled
/// skill asks first. Replay: loaded again, the switch is as it was left.
fn optional_skills_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, skills: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let marker = "optional/hermes/creative/excalidraw.on";
    let has = |path: &str| shell(api, session, "GET", &format!("/api/f/{skills}/files"), None, &[]).is_ok_and(|r| r.body["files"].as_array().is_some_and(|l| l.iter().any(|f| f["path"] == path)));
    b.eval(page, "(document.querySelector('#settings-skills [data-action=open-skills]').click(), true)")?;
    let library = "[...document.querySelectorAll('#skills-page .skills-tab')].find((t) => t.dataset.tab === 'library')";
    let shown = b.until(page, &format!("location.pathname === '/skills' && !!{library}"), wait);
    b.eval(page, &format!("({library}.click(), true)"))?;
    let toggle = "document.querySelector('#skills-page [data-skill=\"creative/excalidraw\"] .skills-switch')";
    let listed = b.until(page, &format!("!!{toggle} && !{toggle}.checked"), wait);
    let count = b.eval(page, "document.querySelectorAll('#skills-page [data-skill]').length")?;
    s.ok("the Skills page's library lists the pinned Hermes image's optional skills, each a switch", shown && listed && count.as_u64().is_some_and(|n| n > 100), json!({ "shown": shown, "listed": listed, "skills": count }));
    b.eval(page, &format!("({toggle}.click(), true)"))?;
    let on = s.eventually(wait, || has(marker));
    let said = b.until(page, "/Excalidraw is on/.test(document.querySelector('#skills-page .skills-status')?.textContent ?? '')", wait);
    s.ok("switched on, the skills fragment holds its switch, and the page says when the agents have it", on && said, json!({ "on": on, "said": said }));
    b.reload(page)?;
    b.until(page, &format!("location.pathname === '/skills' && !!{library}"), wait);
    b.eval(page, &format!("({library}.click(), true)"))?;
    let kept = b.until(page, &format!("!!{toggle} && {toggle}.checked"), wait);
    b.eval(page, &format!("({toggle}.click(), true)"))?;
    let off = s.eventually(wait, || !has(marker));
    s.ok("loaded again it is still on; switched off, its switch is gone", kept && off, json!({ "kept": kept, "off": off }));
    let labelled = "document.querySelector('#skills-page [data-skill=\"productivity/telephony\"]')";
    b.eval(page, &format!("({labelled}.querySelector('.skills-switch').click(), true)"))?;
    let asked = b.until(page, &format!("!!{labelled}.querySelector('.skills-ask')"), wait);
    s.ok("a skill that can spend money asks before it is on, and writes nothing until then", asked && !has("optional/hermes/productivity/telephony.on"), json!({ "asked": asked }));
    back_to_settings(b, page, wait);
    Ok(())
}

/// Back at settings, loaded, from the window one of its buttons opened (an
/// app or files window leaves /settings for the desktop), as the person
/// goes: the sidebar's Settings.
fn back_to_settings(b: &mut Browser, page: &Page, wait: std::time::Duration) -> bool {
    let _ = b.eval(page, "(document.getElementById('settings').click(), true)");
    b.until(page, "location.pathname === '/settings' && !!document.getElementById('settings-skills')", wait)
}

/// The shell's person in its browser lane: their platform session, and
/// their first agent's label (its fragment's, as the sidebar holds it).
struct Person<'a> {
    session: &'a str,
    first: &'a str,
    /// Its title, as the shell shows it ("Novatron DX").
    first_title: &'a str,
}

/// A JS string literal.
fn js(s: &str) -> String {
    serde_json::to_string(s).expect("a string encodes")
}

/// Whether `agent` speaks first in `chat` within `wait`: a reply of the
/// turn the shell's routine on its `tasks` starts (the stub echoes it as
/// `[your routine]`), and no one else's record there. With what the chat
/// holds, for the check's note.
fn said_hello(s: &Suite, api: &Api, session: &str, chat: &str, agent: &str, wait: std::time::Duration) -> (bool, Value) {
    let mut seen = Vec::new();
    let hello = s.eventually(wait, || {
        seen = shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat?after=0&limit=1000"), None, &[])
            .ok()
            .and_then(|r| r.body["records"].as_array().cloned())
            .unwrap_or_default();
        !seen.is_empty() && seen.iter().all(|r| r["principal"] == agent) && seen.iter().any(|r| r["body"]["text"].as_str().is_some_and(|t| t.starts_with("echo: [your routine] ")))
    });
    (hello, seen.iter().map(|r| json!({ "principal": r["principal"], "body": r["body"] })).collect())
}

/// What their agent is doing, from its chats' rows in the list (docs/api.md,
/// "Listed records"; cell/shell/shell.js `doingChats`). Goal: the agent's
/// row and its menu say it live, with no reload and no read of `work`, and
/// say nothing once it is done. Method: the stub's agent in the first chat,
/// asked for a card (`approve`) and then a question in words (`ask-me`),
/// each answered as the person, the row watched in Chrome throughout.
fn doing_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, shots: &std::path::Path) -> Result<()> {
    let agent_wait = std::time::Duration::from_secs(120);
    // what its chat's row says, in place of its time
    let row = format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{chat}")))));
    let doing = format!("({row}?.querySelector('.agent-doing')?.textContent ?? null)");
    let doing = doing.as_str();
    let say = |id: &str, body: Value| shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": id, "body": body })), &[]);
    let quiet = b.until(page, &format!("{doing} === null"), agent_wait);
    anyhow::ensure!(quiet, "its chat's row says the agent is doing something before it is asked anything: {}", b.eval(page, doing)?);

    // a card waits for the person: its owner answers it
    let r = say("doing-card", json!({ "text": "approve this, please" }))?;
    anyhow::ensure!(r.status == 200, "asking for a card: {r}");
    let waiting = b.until(page, &format!("{doing} === 'Waiting for you'"), agent_wait);
    let _ = b.screenshot(page, &shots.join("desktop-agent-waiting.png"));
    let said = b.eval(page, &format!("{row}?.textContent ?? null"))?;
    // said on its chat's row alone, never on its agent's card too (Paul, 2026-11-02)
    let heroes = b.eval(page, "[...document.querySelectorAll('#chats .agent-hero')].map((h) => h.querySelector('.agent-doing')?.textContent ?? null)")?;
    s.ok(
        "what an agent is doing is said on its chat's row alone: no agent's card says it",
        waiting && heroes.as_array().is_some_and(|l| !l.is_empty() && l.iter().all(Value::is_null)),
        json!({ "heroes": heroes }),
    );
    // the same at a phone's width, the list over the chat
    let (w, h) = (b.eval(page, "innerWidth")?.as_u64().unwrap_or(1280) as u32, b.eval(page, "innerHeight")?.as_u64().unwrap_or(800) as u32);
    b.viewport(page, 393, 852, true)?;
    b.eval(page, "(document.getElementById('layout').classList.contains('left-open') || document.getElementById('toggle-left').click(), true)")?;
    b.until(page, &format!("{doing} === 'Waiting for you' && document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)"), agent_wait);
    let _ = b.screenshot(page, &shots.join("phone-agent-waiting.png"));
    b.viewport(page, w, h, false)?;
    let work = shell(api, session, "GET", &format!("/api/f/{chat}/channels/work?after=0&limit=1000"), None, &[])?;
    let card = work.body["records"].as_array().into_iter().flatten().rev().find(|r| r["body"]["kind"] == "turn.prompt").cloned().unwrap_or_default();
    let prompt = card["body"]["prompt"].as_str().unwrap_or("").to_string();
    let answer = json!({ "kind": "prompt_response", "prompt": prompt, "option": "once", "agent": card["principal"], "turn": card["body"]["turn"] });
    let r = say(&format!("pr:{prompt}"), answer)?;
    let cleared = r.status == 200 && b.until(page, &format!("{doing} === null"), agent_wait);
    s.ok(
        "while its card waits, its chat's row says \"Waiting for you\" in place of its time, with no reload (in its text, so to a screen reader too), and once it is answered it says nothing",
        waiting && said.as_str().is_some_and(|t| t.contains("Waiting for you")) && cleared,
        json!({ "waiting": waiting, "said": said, "prompt": prompt, "cleared": cleared, "row": b.eval(page, doing)? }),
    );

    // a question in words waits on whoever asked it: the person
    let r = say("doing-ask", json!({ "text": "ask-me a name" }))?;
    anyhow::ensure!(r.status == 200, "asking for a question: {r}");
    let asked = b.until(page, &format!("{doing} === 'Waiting for you'"), agent_wait);
    let r = say("doing-told", json!({ "text": "Basil" }))?;
    let told = r.status == 200 && b.until(page, &format!("{doing} === null"), agent_wait);
    s.ok(
        "a question it asks the person says \"Waiting for you\" too, until their next message answers it",
        asked && told,
        json!({ "asked": asked, "told": told, "row": b.eval(page, doing)? }),
    );
    Ok(())
}

/// The replies on a chat's `chat` from `agent` whose text holds `said`.
fn replies(api: &Api, session: &str, chat: &str, agent: &str, said: &str) -> usize {
    let r = shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat?after=0&limit=1000"), None, &[]);
    r.ok()
        .and_then(|r| r.body["records"].as_array().cloned())
        .unwrap_or_default()
        .iter()
        .filter(|x| x["principal"] == agent && x["body"]["text"].as_str().is_some_and(|t| t.starts_with("echo:") && t.contains(said)))
        .count()
}

/// Whether a frame of the shell's landed on `agent`'s screen: the
/// computer's screen port at `?agent=<agent>`, its page there (the stub's,
/// which shows no screen: what it reads of the query is the image's).
fn screen_landed(s: &mut Suite, b: &mut Browser, page: &Page, agent: &str) -> bool {
    let landed = format!("/p/6080/?agent={agent}");
    s.eventually(std::time::Duration::from_secs(30), || b.eval_in_frame(page, &landed, "location.search").ok() == Some(json!(format!("?agent={agent}"))))
}

/// An agent's own is its owner's alone (FIN-544): its profile's Share…
/// opens a sheet with no invite, no link and no public, which says so in
/// one line. Shot at 1280 and 390 px, light and dark (`agent-share-*`).
fn agent_share_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let r = shell(api, me.session, "GET", "/api/computers", None, &[])?;
    let agents = r.body["computers"][0]["agents"].as_array().cloned().unwrap_or_default();
    let agent = agents.iter().filter_map(|a| a["fragment"].as_str()).find(|f| label_of(f) == me.first).unwrap_or("").to_string();
    anyhow::ensure!(!agent.is_empty(), "the first agent: {r}");
    // a desktop's page, drawn afresh after the phone's checks
    let hero = format!("#chats [data-key={}]", js(&format!("agent:{agent}")));
    b.viewport(page, 1280, 900, false)?;
    b.reload(page)?;
    b.until(page, &format!("!document.getElementById('layout').hidden && document.querySelector({})?.getClientRects().length > 0", js(&hero)), wait);
    // its profile, from its hero's menu, and the window's Share…
    b.click(page, &hero)?;
    let profile = menu_item(b, page, "Its profile")?;
    let pane = format!("#stack .pane[data-key={}]", js(&format!("app:{agent}")));
    let share = js(&format!("{pane} button[aria-label=\"Share…\"]"));
    let offered = profile && b.until(page, &format!("!!document.querySelector({share})"), wait);
    b.eval(page, &format!("(document.querySelector({share})?.click(), true)"))?;
    let drawn = format!(
        "(() => document.body.innerText.includes({}) && !document.querySelector('input[type=email]') && !document.querySelector('button[value=link], button[value=public]'))()",
        js("An agent's own page stays private to its owner.")
    );
    let open = "document.getElementById('sheet').open && document.getAnimations().length === 0";
    let sheet = b.until(page, open, wait) && s.eventually(wait, || b.eval_in_frame(page, "/share/", &drawn).ok() == Some(Value::Bool(true)));
    let said = b.eval_in_frame(page, "/share/", "document.body.innerText").unwrap_or(Value::Null);
    let mut shown = sheet;
    for (width, height, phone) in [(1280, 900, false), (390, 844, true)] {
        b.viewport(page, width, height, phone)?;
        for scheme in ["light", "dark"] {
            b.color_scheme(page, scheme)?;
            shown &= b.until(page, open, wait);
            let _ = b.screenshot(page, &shots.join(format!("agent-share-{width}-{scheme}.png")));
        }
    }
    b.color_scheme(page, "light")?;
    let _ = b.eval_in_frame(page, "/share/", "(document.querySelector('button[data-done]').click(), true)");
    let closed = b.until(page, "!document.getElementById('sheet').open", wait);
    b.eval(page, &format!("(document.querySelector({})?.click(), true)", js(&format!("{pane} button[aria-label=Close]"))))?;
    s.ok(
        "FIN-544: an agent's profile offers Share…, whose sheet offers no invite, no link and no public, and says in one line that an agent's own page stays private to its owner, at 1280 and 390, light and dark",
        offered && shown && closed,
        json!({ "profile": profile, "offered": offered, "sheet": sheet, "shown": shown, "closed": closed, "said": said }),
    );
    Ok(())
}

/// Clicks the open menu's item named `text` (a script's click: a menu's
/// button needs no gesture). Answers whether there was one.
fn menu_item(b: &mut Browser, page: &Page, text: &str) -> Result<bool> {
    let clicked = b.eval(page, &format!("(() => {{ const i = [...document.querySelectorAll('#menu button')].find((b) => b.textContent === {}); i?.click(); return !!i; }})()", js(text)))?;
    Ok(clicked == true)
}

/// A group chat of the person's two agents, made through the API (the
/// first added leads; the shell makes none: one agent) is a chat like any
/// other: listed, its agents' colours stacked where search shows it; each
/// answers when @mentioned, and the lead when no one is; its ⋯ offers each
/// one's screen. Then search: a message's words find it, and clicking it
/// opens its chat. Then archiving from the chat's ⋯: the chat leaves the
/// list, search still finds it, and Unarchive brings it back.
fn groups_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    let r = shell(api, me.session, "GET", "/api/computers", None, &[])?;
    let agents = r.body["computers"][0]["agents"].as_array().cloned().unwrap_or_default();
    let id_of = |label: &str| agents.iter().find(|a| a["fragment"].as_str().map(label_of) == Some(label)).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    let first_label = me.first;
    let (lead, other) = (id_of("reader"), id_of(first_label));
    anyhow::ensure!(fragment_core::npub::is_identity(&lead) && fragment_core::npub::is_identity(&other), "the two agents' identities: {r}");

    // made as the CLI or a page's add makes one: a chat, its agents added in order
    let made = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": "group", "template": "chat", "title": format!("Reader, {}", me.first_title) })), &[])?;
    anyhow::ensure!(made.status == 200, "the group: {made}");
    let group = made.body["name"].as_str().unwrap_or("").to_string();
    for id in [&lead, &other] {
        let r = shell(api, me.session, "PUT", &format!("/api/f/{group}/members/{id}"), Some(&json!({ "role": "editor" })), &[])?;
        anyhow::ensure!(r.status == 200, "a member of the group: {r}");
    }
    let row = format!("#chats [data-key={}]", js(&format!("chat:{group}")));
    let both = js(&format!("Reader, {}", me.first_title));
    let listed = b.until(
        page,
        &format!("document.querySelector({})?.textContent === {both} && ({HEROES}).find((h) => h.name === 'Reader')?.chats.includes({})", js(&format!("{row} .label")), js(&group)),
        wait,
    );
    s.ok("a group chat made elsewhere lists by its title in its lead's section (the Reader's, the first added)", listed, b.eval(page, "document.getElementById('chats').innerText")?);
    let r = shell(api, me.session, "GET", &format!("/api/f/{group}/members"), None, &[])?;
    let members: Vec<&str> = r.body["members"].as_array().into_iter().flatten().filter(|m| m["kind"] == "agent").filter_map(|m| m["principal"].as_str()).collect();
    s.ok("its members are the two agents, the lead added first", members == [lead.as_str(), other.as_str()], &r);
    b.click(page, &row)?;
    b.until(page, &format!("document.getElementById('chat-title').textContent === {}", js(&format!("Reader, {}", me.first_title))), wait);

    // each answers its @mention; with none, the lead answers
    let say = |id: &str, text: &str| shell(api, me.session, "POST", &format!("/api/f/{group}/channels/chat"), Some(&json!({ "id": id, "body": { "text": text } })), &[]);
    let to_other = format!("@{first_label} are you there");
    say("g1", &to_other)?;
    let answered = s.eventually(agent_wait, || replies(api, me.session, &group, &other, &to_other) == 1);
    s.ok(&format!("@{first_label} answers its @mention in the group"), answered, "");
    say("g2", "@reader and you")?;
    let answered = s.eventually(agent_wait, || replies(api, me.session, &group, &lead, "@reader and you") == 1);
    s.ok("and @reader its own", answered, "");
    say("g3", "hello both of you")?;
    let answered = s.eventually(agent_wait, || replies(api, me.session, &group, &lead, "hello both of you") == 1);
    s.ok("a message that @mentions no one, the lead answers", answered && replies(api, me.session, &group, &other, "hello both of you") == 0, "");
    let host = group.clone();
    let shown = s.eventually(wait, || {
        b.eval_in_frame(page, &host, "document.body.innerText").ok().and_then(|v| v.as_str().map(|t| t.matches("echo:").count() >= 3 && t.contains("are you there") && t.contains("and you"))).unwrap_or(false)
    });
    s.ok("the group's chat, framed in the shell, shows both agents' answers", shown, &host);
    let _ = b.screenshot(page, &shots.join("desktop-group.png"));

    // each agent's own screen (its own desktop): from the group's ⋯ the
    // person picks whose, and its frame lands on the computer's screen port
    // at `?agent=<that agent>`, the image's to read (the platform carries it)
    let fragment_of = |label: &str| agents.iter().find_map(|a| a["fragment"].as_str().filter(|f| label_of(f) == label)).unwrap_or("").to_string();
    let (reader, first) = (fragment_of("reader"), fragment_of(first_label));
    b.click(page, "#chat-options")?;
    let items = b.eval(page, "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)")?;
    let mine = format!("{}'s screen", me.first_title);
    let offered = items.as_array().is_some_and(|l| l.iter().any(|t| t == "Reader's screen") && l.iter().any(|t| t.as_str() == Some(mine.as_str())) && !l.iter().any(|t| t == "New chat"));
    s.ok("a group chat's ⋯ offers each of its agents' screens (and no New chat: new chats are with their one agent)", offered, &items);
    let picked = menu_item(b, page, "Reader's screen")?;
    let landed = picked && screen_landed(s, b, page, &reader);
    let frames = b.eval(page, "[...document.querySelectorAll('#stack iframe')].map((f) => f.dataset.src)")?;
    s.ok("picking one opens that agent's screen: its frame lands on the computer's screen port at ?agent=<that agent>", landed, &frames);

    // search: a message's words, and clicking one opens its chat; a group's agents stacked
    let first_chat = own_named(api, me.session, &format!("{first_label}-chat"))?;
    b.click(page, "#sidebar-new-chat")?;
    b.eval(page, &fill("#workspace-search", "water garden"))?;
    let hit = format!("#search-results .search-message[data-fragment={}]", js(&first_chat));
    let found = b.until(page, &format!("document.querySelector({})", js(&hit)), wait);
    s.ok("searching a message's words lists it under Messages, in its chat", found, b.eval(page, "document.getElementById('search-results').innerText")?);
    let _ = b.screenshot(page, &shots.join("desktop-search.png"));
    b.click(page, &hit)?;
    let opened = b.until(page, &format!("!document.getElementById('search-dialog').open && document.getElementById('chat-title').textContent === {}", js(FIRST_CHAT)), wait);
    s.ok("clicking it opens its chat", opened, b.eval(page, "document.getElementById('chat-title').textContent")?);
    b.click(page, "#sidebar-new-chat")?;
    b.eval(page, &fill("#workspace-search", "Reader"))?;
    let stacked = format!("#search-results .search-result:not(.search-message)[data-fragment={}] .avatar-stack .agent-avatar", js(&group));
    let colors = b.until(page, &format!("document.querySelectorAll({}).length === 2", js(&stacked)), wait);
    let found_row = b.eval(page, &format!("document.querySelector({})?.outerHTML ?? null", js(&format!("#search-results .search-result[data-fragment={}]", js(&group)))))?;
    let listed_row = shell(api, me.session, "GET", "/api/fragments", None, &[])?.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == group.as_str()).cloned()).unwrap_or(Value::Null);
    s.ok("found by its title, a group shows its agents' colours stacked, the lead's first", colors, json!({ "row": found_row, "listed": listed_row }));
    b.eval(page, "(document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
    b.until(page, "!document.getElementById('search-dialog').open", wait);
    // a direct chat's ⋯ opens its own agent's screen
    b.click(page, "#chat-options")?;
    let picked = menu_item(b, page, "Its screen")?;
    let landed = picked && screen_landed(s, b, page, &first);
    let frames = b.eval(page, "[...document.querySelectorAll('#stack iframe')].map((f) => f.dataset.src)")?;
    s.ok("a direct chat's ⋯ opens its own agent's screen (Its screen: ?agent=<its agent>)", landed, &frames);

    // archiving, from the chat's ⋯: the person's own view
    let row_of = |name: &str| format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{name}")))));
    b.click(page, "#chat-options")?;
    let archived = menu_item(b, page, "Archive")?;
    let left = b.until(page, &format!("!{} && {} && document.getElementById('chat-title').textContent !== {}", row_of(&first_chat), row_of(&group), js(FIRST_CHAT)), wait);
    s.ok("Archive, from its ⋯: the chat leaves the list, and another opens", archived && left, b.eval(page, "document.getElementById('chats').innerText")?);
    b.click(page, "#sidebar-new-chat")?;
    b.eval(page, &fill("#workspace-search", "water garden"))?;
    let rows = js(&format!("#search-results [data-fragment={}]", js(&first_chat)));
    let marked = b.until(page, &format!("[...document.querySelectorAll({rows})].some((r) => r.querySelector('.meta')?.textContent === 'Archived')"), wait);
    s.ok("search still finds it, marked archived", marked, b.eval(page, "document.getElementById('search-results').innerText")?);
    b.click(page, &hit)?;
    // the launcher gone (it fades out over the page), its chat open
    b.until(page, &format!("!document.getElementById('search-dialog').open && document.getElementById('chat-title').textContent === {}", js(FIRST_CHAT)), wait);
    b.click(page, "#chat-options")?;
    let unarchived = menu_item(b, page, "Unarchive")?;
    let back = b.until(page, &row_of(&first_chat), wait);
    s.ok("Unarchive, from its ⋯, brings it back", unarchived && back, "");

    // the phone's picture below is of the Reader's chat
    click_chat(b, page, &own_named(api, me.session, "reader-chat")?)?;
    Ok(())
}

/// The chat list as home (FIN-722), as a person uses it.
/// - Squeezed: a window with no room for the sidebar, the chat and the
///   desktop at their least (820 px, the desktop open as it is by default):
///   the chat list stays and the desktop gives way. The desktop asked for
///   there shows, the list giving way; Show sidebar brings the list back and
///   never saves it closed, so widened, both are back. On a phone and a
///   laptop at a high zoom (731 px), Show sidebar is in the top bar, one
///   press from the list.
/// - More: a section's More, pressed, shows all its chats and stays so
///   after a reload (kept on this device); Less folds it, kept so too.
/// - Its agent: the pill opens its menu as before; the New chat at its end
///   opens a new chat with that agent alone.
/// - Pins: Pin from the open chat's ⋯ and from a row's; pinned chats head
///   their section by title, each shown, and hold their places as a
///   message comes; the main agent, first already, offers no Pin to top.
/// - Delete: a chat of theirs its agent spoke in, from its row's ⋯, asked
///   once more naming it: it leaves the list and the platform (404), and
///   their agent still answers in another chat. Invalid: none on the
///   agent's own chat, nor on one someone shared with them, nor, in either
///   menu, on a Telegram or SimpleX connector with a label of its own bound
///   as their agent's door. The open chat deleted gives its place to a chat
///   the list shows, never a newer agents' pair chat, which has no row.
#[allow(clippy::too_many_arguments)]
fn chat_list_home_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, chat: &str, reader: &str, reader_id: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    // the chat open now, open again at the end: the checks after these say in it
    let was_open = open_chat(b, page);
    let settled = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
    let open = |side: &str| format!("document.getElementById('layout').classList.contains('{side}-open')");
    let (left, right) = (open("left"), open("right"));
    let toggle_shown = "document.getElementById('toggle-left').checkVisibility()";
    let wide = b.eval(page, "[innerWidth, innerHeight]")?;
    let (w, h) = (wide[0].as_u64().unwrap_or(1280) as u32, wide[1].as_u64().unwrap_or(800) as u32);
    let both_schemes = |b: &mut Browser, name: &str| -> Result<()> {
        for scheme in ["light", "dark"] {
            b.color_scheme(page, scheme)?;
            b.until(page, settled, wait);
            let _ = b.screenshot(page, &shots.join(format!("{name}-{scheme}.png")));
        }
        b.color_scheme(page, "light")
    };

    // ---- squeezed: 820 px, the layout as a person first has it ----
    b.viewport(page, 820, h, false)?;
    b.eval(page, "(localStorage.removeItem('finite.layout.v3'), true)")?;
    b.reload(page)?;
    let stays = b.until(page, &format!("innerWidth === 820 && !document.getElementById('layout').hidden && !document.getElementById('layout').classList.contains('narrow') && {left} && !{right} && !{toggle_shown} && document.getElementById('sidebar').getBoundingClientRect().width > 0 && !!document.querySelector('#chats .chat-row') && {settled}"), wait);
    both_schemes(b, "squeezed-820-list-stays")?;
    b.click(page, "#toggle-right")?;
    let asked = b.until(page, &format!("{right} && !{left} && {toggle_shown} && {settled}"), wait);
    let _ = b.screenshot(page, &shots.join("squeezed-820-desktop-asked.png"));
    b.click(page, "#toggle-left")?;
    let back = b.until(page, &format!("{left} && !{right} && document.getElementById('sidebar').getBoundingClientRect().width > 0 && {settled}"), wait);
    let saved = b.eval(page, "JSON.parse(localStorage.getItem('finite.layout.v3'))")?;
    both_schemes(b, "squeezed-820-show-sidebar")?;
    b.viewport(page, w, h, false)?;
    let widened = b.until(page, &format!("innerWidth === {w} && {left} && {right} && {settled}"), wait);
    s.ok(
        "FIN-722: at 820 px with the desktop open, the chat list stays and the desktop gives way; the desktop asked for there shows, the list giving way; Show sidebar brings the list back, never saved closed, and widened both are back",
        stays && asked && back && saved["leftOpen"] == true && saved["rightOpen"] == true && widened,
        json!({ "stays": stays, "asked": asked, "back": back, "saved": saved, "widened": widened }),
    );
    // a phone, and a laptop at a high zoom: the list one press away
    let mut one_press = json!({});
    for (width, mobile, name) in [(390, true, "phone-390-list"), (731, false, "laptop-zoomed-731-list")] {
        b.viewport(page, width, if mobile { 844 } else { h }, mobile)?;
        let shut = b.until(page, &format!("innerWidth === {width} && document.getElementById('layout').classList.contains('narrow') && !{left} && {toggle_shown} && {settled}"), wait);
        let _ = b.screenshot(page, &shots.join(format!("{name}-closed.png")));
        b.click(page, "#toggle-left")?;
        let listed = b.until(page, &format!("{left} && document.querySelector('.sidebar-shell').getBoundingClientRect().width > 0 && !!document.querySelector('#chats .chat-row') && {settled}"), wait);
        both_schemes(b, name)?;
        b.eval(page, "(document.getElementById('scrim').click(), true)")?;
        b.until(page, &format!("!{left} && {settled}"), wait);
        one_press[name] = json!(shut && listed);
    }
    b.viewport(page, w, h, false)?;
    anyhow::ensure!(b.until(page, &format!("innerWidth === {w} && {left} && {settled}"), wait), "wide again, the sidebar open");
    s.ok(
        "FIN-722: on a phone (390) and a laptop at a high zoom (731), Show sidebar is in the top bar and one press shows the list",
        one_press.as_object().is_some_and(|o| o.len() == 2 && o.values().all(|v| v == true)),
        &one_press,
    );

    // ---- its section's More, kept; its pill's menu, and its New chat ----
    let first_id = agent_ids(api, me.session, &[me.first])?.remove(0);
    let made = |label: &str, title: &str| -> Result<String> {
        let r = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": label, "template": "chat", "title": title })), &[])?;
        let name = r.body["name"].as_str().unwrap_or_default().to_string();
        let joined = shell(api, me.session, "PUT", &format!("/api/f/{name}/members/{first_id}"), Some(&json!({ "role": "editor" })), &[])?;
        anyhow::ensure!(r.status == 200 && joined.status == 200, "{title} made with their agent: {r} {joined}");
        Ok(name)
    };
    let chat_names = || -> Result<Vec<String>> {
        Ok(shell(api, me.session, "GET", "/api/fragments", None, &[])?.body["fragments"].as_array().into_iter().flatten().filter(|f| f["kind"] == "chat").filter_map(|f| f["name"].as_str().map(str::to_string)).collect())
    };
    let titles = ["Zinnia", "Tulip", "Rose", "Peony", "Lily", "Iris"];
    let mut names = vec![];
    for t in titles {
        names.push(made(&format!("home-{}", t.to_lowercase()), t)?);
    }
    let [zinnia, tulip, rose, _, _, iris] = [0, 1, 2, 3, 4, 5].map(|i| names[i].clone());
    let main = own_named(api, me.session, me.first)?;
    let hero = format!("#chats [data-key={}]", js(&format!("agent:{main}")));
    let main_chats = format!("(({HEROES}).find((h) => h.fragment === {})?.chats ?? [])", js(&main));
    let row = |name: &str| format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{name}")))));
    // its section's More (keyed by its agent's identity), and whether it is unfolded
    let more = js(&format!("#chats [data-key={}]", js(&format!("more:{first_id}"))));
    let unfolded = |open: bool| format!("document.querySelector({more})?.getAttribute('aria-expanded') === '{open}'");
    let kept = "(() => { try { return JSON.parse(localStorage.getItem('finite.sidebar.unfolded.v1')) ?? []; } catch { return 'unreadable'; } })()";
    // folded to start with (a More an earlier check pressed is kept too)
    b.until(page, &format!("!!document.querySelector({more})"), wait);
    b.eval(page, &format!("({} && document.querySelector({more}).click(), true)", unfolded(true)))?;
    // (made now, nothing said in them: the newest, by name; the sixth folded)
    let listed = b.until(page, &format!("{main_chats}.includes({}) && {} && {settled}", js(&iris), unfolded(false)), wait);
    let folded = b.eval(page, &format!("{main_chats}.length"))?;
    let all = names.iter().map(|n| format!("{main_chats}.includes({})", js(n))).collect::<Vec<_>>().join(" && ");
    b.click(page, &format!("#chats [data-key={}]", js(&format!("more:{first_id}"))))?;
    let opened = b.until(page, &format!("{} && {main_chats}.length > {folded} && {all} && {settled}", unfolded(true)), wait);
    b.reload(page)?;
    let still_open = b.until(page, &format!("!document.getElementById('layout').hidden && {} && {all} && {settled}", unfolded(true)), wait);
    let stored_open = b.eval(page, kept)?;
    let _ = b.screenshot(page, &shots.join("desktop-more-kept-after-reload.png"));
    b.click(page, &format!("#chats [data-key={}]", js(&format!("more:{first_id}"))))?;
    b.until(page, &unfolded(false), wait);
    b.reload(page)?;
    let still_folded = b.until(page, &format!("!document.getElementById('layout').hidden && {} && {main_chats}.length === {folded} && {settled}", unfolded(false)), wait);
    let stored_folded = b.eval(page, kept)?;
    s.ok(
        "FIN-722: a section's More, pressed, shows all its chats and stays so after a reload (kept on this device); its Less, pressed, folds it again, and a reload keeps it folded",
        listed && opened && still_open && stored_open.as_array().is_some_and(|l| l.contains(&json!(format!("agent:{main}")))) && still_folded && stored_folded.as_array().is_some_and(|l| !l.contains(&json!(format!("agent:{main}")))),
        json!({ "opened": opened, "after reload": still_open, "stored": stored_open, "folded after reload": still_folded, "stored folded": stored_folded }),
    );
    // the pill opens its agent's menu, as before; the Reader's New chat, from
    // their main agent's chat, makes a chat with the Reader alone, one
    let pill_menu = hero_menu(b, page, &hero)?;
    let reader_hero = format!("#chats [data-key={}]", js(&format!("agent:{reader}")));
    open_row(b, page, chat, wait)?;
    let before = chat_names()?;
    b.click(page, &format!("{reader_hero} .agent-new-chat"))?;
    let started = b.until(page, &format!("document.getElementById('menu').hidden && document.getElementById('chat-title').textContent === 'New chat' && !document.querySelector('#chats .making') && [...document.querySelectorAll('#frames iframe')].some((f) => !f.hidden) && {settled}"), wait);
    let fresh = open_chat(b, page);
    let fresh_row = own_row_of(api, me.session, &fresh);
    let added: Vec<String> = chat_names()?.into_iter().filter(|n| !before.contains(n)).collect();
    let _ = b.screenshot(page, &shots.join("desktop-agent-new-chat.png"));
    s.ok(
        "FIN-722: pressing their agent's pill opens its menu as before (its New chat among it); the Reader's New chat at its pill's end opens a new chat with the Reader alone, one at most made",
        pill_menu.iter().any(|m| m == "New chat") && started && fresh != chat && fresh_row["agents"] == json!([reader_id]) && fresh_row["title"] == "New chat" && added.len() <= 1 && added.iter().all(|n| *n == fresh),
        json!({ "menu": pill_menu, "opened": fresh, "row": fresh_row, "made": added }),
    );
    // made by it (not a blank chat it opened again): gone at the end
    let made_here = (!before.contains(&fresh)).then_some(fresh);

    // ---- pins: from the open chat's ⋯ and a row's; by title, held ----
    // (unfolded, so each row and its newest words are drawn; folded again at
    // the end; a More pressed to reach a row since, as `open_row` presses
    // it, is kept, so each is pressed only when it is not so already)
    let fold_to = |b: &mut Browser, open: bool| -> Result<bool> {
        b.eval(page, &format!("({} && document.querySelector({more}).click(), true)", unfolded(!open)))?;
        Ok(b.until(page, &unfolded(open), wait))
    };
    anyhow::ensure!(fold_to(b, true)?, "their agent's chats unfolded");
    // a row's ⋯, pressed by script: shown on hover alone where a pointer hovers
    let row_menu = |b: &mut Browser, name: &str| -> Result<bool> {
        let more = js(&format!("#chats [data-key={}] .row-more", js(&format!("chat:{name}"))));
        b.eval(page, &format!("(document.querySelector({more})?.click(), true)"))?;
        Ok(b.until(page, &format!("!document.getElementById('menu').hidden && document.getElementById('menu').querySelectorAll('button').length > 0 && document.querySelector({more})?.getAttribute('aria-expanded') === 'true'"), wait))
    };
    let said = |chat: &str, id: &str, text: &str| shell(api, me.session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": id, "body": { "text": text } })), &[]);
    // Iris said something first, so it is the older of the two
    let r0 = said(&iris, "home-pin-0", "pins iris first")?;
    anyhow::ensure!(r0.status == 200 && b.until(page, &format!("{}?.textContent.includes('pins iris first')", row(&iris)), agent_wait), "Iris's message listed: {r0}");
    open_row(b, page, &tulip, wait)?;
    b.click(page, "#chat-options")?;
    let from_chat = menu_item(b, page, "Pin")?;
    let pinned_one = b.until(page, &format!("!!{}?.querySelector('.pin-mark') && {main_chats}[0] === {}", row(&tulip), js(&tulip)), wait);
    let from_row = row_menu(b, &iris)? && menu_item(b, page, "Pin")?;
    let by_title = format!("{main_chats}.slice(0, 2).join() === {}", js(&format!("{iris},{tulip}")));
    let pinned_two = b.until(page, &format!("!!{}?.querySelector('.pin-mark') && {by_title}", row(&iris)), wait);
    // a message to the second: the order holds; one to an unpinned chat goes under them
    let r1 = said(&tulip, "home-pin-1", "pins hold tulip")?;
    let r2 = said(&rose, "home-pin-2", "pins hold rose")?;
    let held = r1.status == 200 && r2.status == 200
        && b.until(page, &format!("{}?.textContent.includes('pins hold tulip') && {}?.textContent.includes('pins hold rose') && {by_title} && {main_chats}.indexOf({}) > 1", row(&tulip), row(&rose), js(&rose)), agent_wait);
    let main_menu = hero_menu(b, page, &hero)?;
    // folded again: both pinned still shown, first
    let kept = fold_to(b, false)? && b.until(page, &format!("{} && {by_title} && {settled}", unfolded(false)), wait);
    let _ = b.screenshot(page, &shots.join("desktop-pins-1280-light.png"));
    b.color_scheme(page, "dark")?;
    let _ = b.screenshot(page, &shots.join("desktop-pins-1280-dark.png"));
    b.color_scheme(page, "light")?;
    b.viewport(page, 390, 844, true)?;
    b.until(page, &format!("innerWidth === 390 && document.getElementById('layout').classList.contains('narrow') && {settled}"), wait);
    b.click(page, "#toggle-left")?;
    let phone_pins = b.until(page, &format!("{left} && {by_title} && {settled}"), wait);
    both_schemes(b, "phone-390-pins")?;
    b.eval(page, "(document.getElementById('scrim').click(), true)")?;
    b.viewport(page, w, h, false)?;
    b.until(page, &format!("innerWidth === {w} && {left} && {settled}"), wait);
    s.ok(
        "FIN-722: Pin from the open chat's ⋯ and from a row's ⋯ puts each at the top of its agent's section, marked, by title; a new message moves neither, an unpinned chat's goes under them; their main agent, first already, offers no Pin to top",
        from_chat && pinned_one && from_row && pinned_two && held && kept && phone_pins && !main_menu.iter().any(|m| m == "Pin to top" || m == "Unpin") && main_menu.iter().any(|m| m == "New chat"),
        json!({ "section": b.eval(page, &main_chats)?, "main agent's menu": main_menu, "folded, pins kept": kept, "phone": phone_pins }),
    );

    // ---- delete ----
    // their agent speaks in the chat first, so its computer holds it
    let r = said(&zinnia, "home-del-1", "before delete zinnia")?;
    let spoke = r.status == 200 && s.eventually(agent_wait, || replies(api, me.session, &zinnia, &first_id, "before delete zinnia") >= 1);
    let items_of = |b: &mut Browser, name: &str| -> Result<Vec<String>> {
        let more = format!("#chats [data-key={}] .row-more", js(&format!("chat:{name}")));
        if b.eval(page, &format!("!document.querySelector({})", js(&more)))? == true {
            b.eval(page, &format!("({UNFOLD}, true)"))?;
            b.until(page, &format!("!!document.querySelector({})", js(&more)), wait);
        }
        anyhow::ensure!(row_menu(b, name)?, "{name}'s ⋯ opened its menu");
        let items = strings(&b.eval(page, "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)")?);
        b.press(page, "Escape", false)?;
        b.until(page, "document.getElementById('menu').hidden", wait);
        Ok(items)
    };
    // someone else's chat, shared with them
    let me_id = api.who(me.session)?["id"].as_str().context("the person's identity")?.to_string();
    let other = api.person()?;
    let theirs = api.qualified(&other, "home-theirs")?;
    let r = api.create_with(&other, json!({ "name": theirs, "template": "chat", "title": "Their plans" }))?;
    anyhow::ensure!(r.status == 200 && api.share(&theirs, &me_id, "editor")?.status == 200, "a chat shared with them: {r}");
    b.until(page, &format!("!!{}", row(&theirs)), wait);
    let own_chat_items = items_of(b, chat)?;
    let shared_items = items_of(b, &theirs)?;
    // connectors with labels of their own (no `-telegram`), each bound as
    // their agent's door: its reach says so, whatever its label, in the
    // row's ⋯ and the open chat's. A self-hosted stack allows no Telegram,
    // whose webhook needs inbound internet, and refuses its door
    // (docs/self-host.md): there, SimpleX's alone.
    let kinds: &[(&str, &str, &str)] = if s.on_celld() {
        &[("simplex", "home-line", "Phone line")]
    } else {
        &[("telegram", "home-desk", "Help desk"), ("simplex", "home-line", "Phone line")]
    };
    let mut connectors = vec![];
    let mut connector_items = serde_json::Map::new();
    for &(template, label, title) in kinds {
        let r = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": label, "template": template, "title": title })), &[])?;
        let name = r.body["name"].as_str().unwrap_or_default().to_string();
        let linked = shell(api, me.session, "POST", &format!("/api/f/{name}/door"), Some(&json!({ "act": "link", "agent": main })), &[])?;
        anyhow::ensure!(r.status == 200 && linked.status == 200, "{title}, a {template} connector, bound as their agent's door: {r} {linked}");
        connectors.push(name.clone());
        b.until(page, &format!("!!{}", row(&name)), wait);
        let reach = own_row_of(api, me.session, &name)["sharing"]["reach"].clone();
        let in_row = items_of(b, &name)?;
        open_row(b, page, &name, wait)?;
        b.click(page, "#chat-options")?;
        b.until(page, "!document.getElementById('menu').hidden && document.getElementById('menu').querySelectorAll('button').length > 0", wait);
        let in_chat = strings(&b.eval(page, "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)")?);
        b.press(page, "Escape", false)?;
        b.until(page, "document.getElementById('menu').hidden", wait);
        connector_items.insert(template.to_string(), json!({ "reach": reach, "row": in_row, "chat": in_chat }));
    }
    open_row(b, page, chat, wait)?;
    s.ok(
        if s.on_celld() {
            "FIN-722: a SimpleX connector with a label of its own and bound as their agent's door offers no Delete in its row's ⋯ nor the open chat's (a self-hosted stack allows no Telegram)"
        } else {
            "FIN-722: a Telegram and a SimpleX connector, each with a label of its own and bound as their agent's door, offer no Delete in their row's ⋯ nor the open chat's"
        },
        connector_items.len() == kinds.len() && connector_items.values().all(|c| c["reach"] == true && !strings(&c["row"]).iter().any(|i| i == "Delete…") && !strings(&c["chat"]).iter().any(|i| i == "Delete…") && !strings(&c["row"]).is_empty() && !strings(&c["chat"]).is_empty()),
        Value::Object(connector_items.clone()),
    );
    let zinnia_items = items_of(b, &zinnia)?;
    let asked = row_menu(b, &zinnia)?
        && menu_item(b, page, "Delete…")?
        && b.until(page, "document.getElementById('delete-chat-dialog').open && document.getElementById('delete-chat-title').textContent === 'Delete Zinnia?'", wait);
    let _ = b.screenshot(page, &shots.join("desktop-delete-confirm-1280-light.png"));
    b.color_scheme(page, "dark")?;
    let _ = b.screenshot(page, &shots.join("desktop-delete-confirm-1280-dark.png"));
    b.color_scheme(page, "light")?;
    b.click(page, "#delete-chat-go")?;
    let gone = b.until(page, &format!("!document.getElementById('delete-chat-dialog').open && !{} && {settled}", row(&zinnia)), wait);
    let status = shell(api, me.session, "GET", &format!("/api/f/{zinnia}/status"), None, &[])?;
    let unlisted = own_row_of(api, me.session, &zinnia).is_null();
    let _ = b.screenshot(page, &shots.join("desktop-deleted.png"));
    // their agent's computer goes on: it answers in another chat
    let r = said(&tulip, "home-del-2", "after delete tulip")?;
    let answers = r.status == 200 && s.eventually(agent_wait, || replies(api, me.session, &tulip, &first_id, "after delete tulip") >= 1);
    s.ok(
        "FIN-722: a chat of theirs its agent spoke in, deleted from its ⋯ after a confirm that names it, leaves the list and the platform (404), and their agent still answers in another chat; their agent's own chat and one shared with them offer no Delete",
        spoke && zinnia_items.iter().any(|i| i == "Delete…") && asked && gone && status.status == 404 && unlisted && answers
            && !own_chat_items.iter().any(|i| i == "Delete…") && !shared_items.iter().any(|i| i == "Delete…"),
        json!({ "own chat": own_chat_items, "shared": shared_items, "zinnia": zinnia_items, "asked": asked, "gone": gone, "status": status.status, "unlisted": unlisted, "answers": answers }),
    );

    // the open chat, deleted from its own ⋯: another opens in its place, one
    // the list shows; an agents' pair chat (no row), newer, is passed over
    let pair_label = pair_label(label_of(&main), label_of(reader));
    let listed = shell(api, me.session, "GET", "/api/fragments", None, &[])?;
    let found = listed.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["kind"] == "chat" && f["name"].as_str().map(label_of) == Some(pair_label.as_str())).and_then(|f| f["name"].as_str().map(str::to_string)));
    let made_pair = found.is_none();
    let pair = match found {
        Some(name) => name,
        None => {
            let r = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": pair_label, "template": "chat" })), &[])?;
            let name = r.body["name"].as_str().unwrap_or_default().to_string();
            for id in [first_id.as_str(), reader_id] {
                let joined = shell(api, me.session, "PUT", &format!("/api/f/{name}/members/{id}"), Some(&json!({ "role": "editor" })), &[])?;
                anyhow::ensure!(r.status == 200 && joined.status == 200, "their two agents' pair chat: {r} {joined}");
            }
            name
        }
    };
    let r = said(&pair, "home-pair-1", "a newer pair chat")?;
    let newest = r.status == 200
        && s.eventually(wait, || own_row_of(api, me.session, &pair)["preview"].as_str().is_some_and(|p| p.contains("a newer pair chat")))
        && b.until(page, &format!("!{}", row(&pair)), wait);
    let lily = names[4].clone();
    open_row(b, page, &lily, wait)?;
    b.click(page, "#chat-options")?;
    let offered = menu_item(b, page, "Delete…")? && b.until(page, "document.getElementById('delete-chat-dialog').open && document.getElementById('delete-chat-title').textContent === 'Delete Lily?'", wait);
    b.click(page, "#delete-chat-go")?;
    let open_now = "[...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment ?? null";
    let moved = offered
        && b.until(page, &format!("!document.getElementById('delete-chat-dialog').open && !{} && (({open_now}) ?? {}) !== {} && !!document.querySelector('#chats [data-key=\"chat:' + ({open_now}) + '\"]') && document.getElementById('chat-title').textContent !== 'Lily' && {settled}", row(&lily), js(&lily), js(&lily)), wait);
    let _ = b.screenshot(page, &shots.join("desktop-deleted-open-chat.png"));
    let opened = b.eval(page, open_now)?;
    s.ok(
        "FIN-722: the open chat, deleted from its own ⋯, leaves the list and another chat of theirs the list shows opens in its place, not their agents' newer pair chat",
        newest && moved && opened != json!(pair) && shell(api, me.session, "GET", &format!("/api/f/{lily}/status"), None, &[])?.status == 404,
        json!({ "offered": offered, "newest": newest, "pair": pair, "open": opened, "title": b.eval(page, "document.getElementById('chat-title').textContent")? }),
    );

    // as they were: nothing pinned, the chats made here and the shared one gone
    for name in [&tulip, &iris] {
        shell(api, me.session, "PUT", &format!("/api/fragments/{name}/pinned"), Some(&json!({ "pinned": false })), &[])?;
    }
    for name in names.iter().filter(|n| **n != zinnia && **n != lily) {
        shell(api, me.session, "DELETE", &format!("/api/f/{name}"), None, &[])?;
    }
    api.signed(&other, "DELETE", &format!("/api/f/{theirs}"), None)?;
    for name in connectors.iter().chain(made_pair.then_some(&pair)).chain(made_here.as_ref()) {
        shell(api, me.session, "DELETE", &format!("/api/f/{name}"), None, &[])?;
    }
    anyhow::ensure!(b.until(page, &format!("{} && {settled}", names.iter().chain([&theirs]).map(|n| format!("!{}", row(n))).collect::<Vec<_>>().join(" && ")), wait), "the chats made here gone from the list");
    if was_open.is_empty() {
        return Ok(());
    }
    open_row(b, page, &was_open, wait)
}

/// A chat's `unread` in the person's list (0 when its row leaves it out).
fn unread_of(api: &Api, session: &str, chat: &str) -> i64 {
    let r = shell(api, session, "GET", "/api/fragments", None, &[]);
    r.ok().and_then(|r| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == chat).map(|f| f["unread"].as_i64().unwrap_or(0)))).unwrap_or(-1)
}

/// Two agents' pair chat's label, as threads.js `pairLabel` makes it: their
/// labels in order, joined by `-`, each cut to fit when both do not.
fn pair_label(a: &str, b: &str) -> String {
    const ROOM: usize = 39;
    let (x, y) = if a <= b { (a, b) } else { (b, a) };
    if x.len() + 1 + y.len() <= ROOM {
        return format!("{x}-{y}");
    }
    let cut = |l: &str| l[..l.len().min((ROOM - 1) >> 1)].trim_end_matches('-').to_string();
    format!("{}-{}", cut(x), cut(y))
}

/// The fragment of the chat the shell shows (its frame not hidden).
fn open_chat(b: &mut Browser, page: &Page) -> String {
    b.eval(page, "[...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment ?? ''").ok().and_then(|v| v.as_str().map(str::to_string)).unwrap_or_default()
}

/// Counts the answers to the page's calls whose address has `part`, each
/// once it is read as the shell reads it (`api`: its JSON), in
/// `window.__answers.read`: what the shell does with the answer has run by
/// the next look at the page. `window.__answers.restore()` takes it away.
fn answers_read(part: &str) -> String {
    format!(
        "(() => {{ const real = window.fetch; const part = {}; const a = window.__answers = {{ read: 0, restore: () => {{ window.fetch = real; }} }}; \
         window.fetch = async (url, o) => {{ if (!String(url).includes(part)) return real(url, o); let r; try {{ r = await real(url, o); }} catch (e) {{ a.read++; throw e; }} \
         const json = r.json.bind(r); r.json = () => json().finally(() => {{ a.read++; }}); return r; }}; return true; }})()",
        js(part)
    )
}

/// Types `text` into the open chat's composer, in its frame (`host`), and
/// sends it, once its composer is ready. Whether it was sent.
fn say_in(s: &Suite, b: &mut Browser, page: &Page, host: &str, text: &str) -> bool {
    let typed = format!(
        "(() => {{ const t = document.getElementById('text'); if (!t || t.disabled || document.getElementById('say')?.dataset.ready !== '1') return false; t.value = {}; t.dispatchEvent(new Event('input', {{ bubbles: true }})); document.getElementById('say').requestSubmit(); return true; }})()",
        js(text)
    );
    s.eventually(std::time::Duration::from_secs(30), || b.eval_in_frame(page, host, &typed).ok() == Some(Value::Bool(true)))
}

/// History (cell/shell/history-page.js; Paul, 2026-10-31): every chat the
/// person has had, the newest first, with its search. Valid: a continued
/// chat (its history card alone) is listed with the card's time and newest
/// words; archived, it is under Archived with its chip, and gone from the
/// sidebar; its title filters it at once, and a word only its messages
/// hold finds it through the person's search, its snippet shown, and so
/// do words typed before the message that holds them came (FIN-461); it
/// opens in the middle column and one Back is History again; in the sidebar,
/// nothing said in it yet, it is one line; on a phone its
/// Continue sits under its words, which stay shown. Invalid: a chat
/// nothing was said in is not listed, and words nothing holds say so.
/// Replay: a message the person sends in the archived chat brings it back
/// to their sidebar. Restart: a reload at `/history` stays there.
fn history_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let first_id = agent_ids(api, me.session, &[me.first])?.remove(0);
    let made = |label: &str, title: &str| -> Result<String> {
        let r = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": label, "template": "chat", "title": title })), &[])?;
        let name = r.body["name"].as_str().unwrap_or_default().to_string();
        shell(api, me.session, "PUT", &format!("/api/f/{name}/members/{first_id}"), Some(&json!({ "role": "editor" })), &[])?;
        Ok(name)
    };
    // a chat continued (Continue's, as continue.js makes one): its history card alone
    let bread = made(&format!("{}-chat-bread", me.first), "Bread notes")?;
    let card = json!({ "kind": "history", "title": "Bread notes", "archive": "e2e", "key": "e2e-bread", "messages": [{ "role": "user", "text": "When do I bake?" }, { "role": "assistant", "text": "Once the starter doubles within six hours." }], "earlier": 0 });
    let posted = shell(api, me.session, "POST", &format!("/api/f/{bread}/channels/chat"), Some(&json!({ "id": "history", "body": card })), &[])?;
    // a chat nothing was said in
    let unused = made(&format!("{}-chat-unused", me.first), "Never used")?;
    b.click(page, "#history-link")?;
    let row = |name: &str| format!("document.querySelector({})", js(&format!(".history-row[data-key={}]", js(&format!("chat:{name}")))));
    let listed = b.until(page, &format!("location.pathname === '/history' && !document.getElementById('history-page').hidden && {}?.innerText.includes('Once the starter doubles') && !!{}?.querySelector('time')?.dateTime", row(&bread), row(&bread)), wait);
    let unlisted = b.eval(page, &format!("!{}", row(&unused)))?;
    s.ok(
        "History lists a continued chat with its card's time and newest words, and not a chat nothing was said in",
        posted.status == 200 && listed && unlisted == true,
        json!({ "row": b.eval(page, &format!("{}?.innerText ?? null", row(&bread)))?, "unused": unlisted }),
    );
    // in the sidebar, nothing said in it yet (its history alone): its name, one line
    let side = format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{bread}")))));
    let one_line = b.until(page, &format!("!!{side} && {side}.querySelector('.label')?.textContent === 'Bread notes' && !{side}.querySelector('.chat-sub')"), wait);
    s.ok("in the sidebar a continued chat nothing was said in yet is its name alone, one line", one_line, b.eval(page, &format!("{side}?.innerHTML ?? null"))?);
    // archived: under Archived, with its chip, and gone from the sidebar
    shell(api, me.session, "PUT", &format!("/api/fragments/{bread}/archived"), Some(&json!({ "archived": true })), &[])?;
    b.click(page, ".history-filter[data-filter=\"archived\"]")?;
    let archived = b.until(page, &format!("{}?.querySelector('.history-chip')?.textContent === 'Archived' && [...document.querySelectorAll('.history-row')].every((r) => r.querySelector('.history-chip')) && !document.querySelector({})", row(&bread), js(&format!("#chats [data-key={}]", js(&format!("chat:{bread}"))))), wait);
    let _ = b.screenshot(page, &shots.join("desktop-history-archived.png"));
    s.ok("archived, it is under Archived with its chip, and gone from the sidebar", archived, json!({ "rows": b.eval(page, "[...document.querySelectorAll('.history-row')].map((r) => r.innerText)")? }));
    // at a phone's width its Continue (theirs is "Continue with [agent]",
    // several agents) goes under its words: its title whole, its words shown
    let wide = b.eval(page, "[innerWidth, innerHeight]")?;
    b.viewport(page, 390, 844, true)?;
    let phone = b.until(
        page,
        &format!(
            "(() => {{ const r = {}; const c = r?.querySelector('.continue-control'), l = r?.querySelector('.label'), p = r?.querySelector('.history-preview'); if (!c || !l || !p) return false; \
             const t = p.firstChild, g = document.createRange(); g.setStart(t, 0); g.setEnd(t, Math.min(4, t.length)); const w = g.getBoundingClientRect(), b = p.getBoundingClientRect(); \
             return l.scrollWidth <= l.clientWidth && w.width > 0 && w.right <= b.right + 1 && c.getBoundingClientRect().top >= b.bottom - 1; }})()",
            row(&bread)
        ),
        wait,
    );
    let _ = b.screenshot(page, &shots.join("phone-390-history-archived.png"));
    let seen = b.eval(page, &format!("{}?.innerText ?? null", row(&bread)))?;
    let (w, h) = (wide[0].as_u64().unwrap_or(1280) as u32, wide[1].as_u64().unwrap_or(900) as u32);
    b.viewport(page, w, h, false)?;
    // wide again and still before the next press, which goes by where things are
    let back = b.until(page, &format!("innerWidth === {w} && !document.getElementById('layout').classList.contains('narrow') && document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)"), wait);
    s.ok("at a phone's width a row's Continue sits under its words: its title whole, its words shown", phone && back, seen);
    b.click(page, ".history-filter[data-filter=\"all\"]")?;
    anyhow::ensure!(b.until(page, "document.querySelector('.history-filter[data-filter=\"all\"]')?.getAttribute('aria-pressed') === 'true'", wait), "History's All was not pressed");
    // its title filters it at once; words nothing holds say so
    b.eval(page, &fill(".history-search input", "bread no"))?;
    let titled = b.until(page, &format!("document.querySelectorAll('.history-row').length === 1 && !!{}", row(&bread)), wait);
    b.eval(page, &fill(".history-search input", "zqxjv nothing"))?;
    let none = b.until(page, "document.querySelector('.history-empty')?.textContent === 'Nothing found for “zqxjv nothing”'", wait);
    b.eval(page, &fill(".history-search input", ""))?;
    s.ok("its title filters History as it is typed, and words nothing holds say so", titled && none, json!({ "list": b.eval(page, "document.querySelector('.history-list').innerText")? }));
    // opened from History, then one Back: History again
    b.click(page, &format!(".history-row[data-key={}] .history-open", js(&format!("chat:{bread}"))))?;
    let opened = b.until(page, &format!("location.pathname === '/' && document.getElementById('history-page').hidden && document.getElementById('chat-title').textContent === 'Bread notes' && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(&bread)), wait);
    b.eval(page, "(history.back(), true)")?;
    let back = b.until(page, "location.pathname === '/history' && !document.getElementById('history-page').hidden", wait);
    s.ok("a chat opens from History in the middle column, and one Back is History again", opened && back, json!({ "at": b.eval(page, "location.pathname")? }));
    // a message sent in the archived chat brings it back to the sidebar
    b.click(page, &format!(".history-row[data-key={}] .history-open", js(&format!("chat:{bread}"))))?;
    let said = "the rye wants a warmer spot";
    let sent = say_in(s, b, page, &bread, said);
    let back_in_list = s.eventually(wait, || {
        shell(api, me.session, "GET", "/api/fragments", None, &[]).ok().and_then(|r| r.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == bread.as_str()).map(|f| f["archived"] != true))).unwrap_or(false)
    });
    let in_sidebar = b.until(page, &format!("!!document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{bread}"))))), wait);
    s.ok("a message the person sends in a chat they archived brings it back to their sidebar", sent && back_in_list && in_sidebar, json!({ "sent": sent, "unarchived": back_in_list, "sidebar": in_sidebar }));
    // a word only its messages hold: found by the person's search, its snippet shown
    b.click(page, "#history-link")?;
    b.eval(page, &fill(".history-search input", "warmer"))?;
    let found = b.until(page, &format!("{}?.querySelector('.history-preview.found')?.textContent.includes('warmer')", row(&bread)), wait);
    let _ = b.screenshot(page, &shots.join("desktop-history-search.png"));
    let list = b.eval(page, "document.querySelector('.history-list').innerText")?;
    b.eval(page, &fill(".history-search input", ""))?;
    s.ok("a word only a chat's messages hold finds it in History, its snippet shown", found, json!({ "list": list }));
    // words typed before a message holds them: found once it comes, with
    // nothing typed again (its search follows the person's list)
    b.eval(page, &fill(".history-search input", "banneton"))?;
    let nothing = b.until(page, "document.querySelector('.history-empty')?.textContent === 'Nothing found for “banneton”'", wait);
    let came = shell(api, me.session, "POST", &format!("/api/f/{bread}/channels/chat"), Some(&json!({ "id": "e2e-banneton", "body": { "text": "the banneton wants more flour" } })), &[])?;
    let found = b.until(page, &format!("{}?.querySelector('.history-preview.found')?.textContent.includes('banneton')", row(&bread)), wait);
    let list = b.eval(page, "document.querySelector('.history-list').innerText")?;
    b.eval(page, &fill(".history-search input", ""))?;
    s.ok(
        "a message that comes while History's words are typed is found in it as it comes",
        nothing && came.status == 200 && found,
        json!({ "nothing": nothing, "posted": came.status, "list": list }),
    );
    // a reload at /history stays there
    b.eval(page, "(window.__before_reload = true, true)")?;
    b.reload(page)?;
    let stays = b.until(page, &format!("!window.__before_reload && location.pathname === '/history' && !document.getElementById('history-page').hidden && !!{}", row(&bread)), wait);
    s.ok("a reload at /history opens History again", stays, json!({ "at": b.eval(page, "location.pathname")? }));
    // the rest of the lane goes on from a chat
    b.click(page, &format!(".history-row[data-key={}] .history-open", js(&format!("chat:{bread}"))))?;
    b.until(page, "location.pathname === '/'", wait);
    Ok(())
}

/// Unread (docs/api.md, Control API): a chat not open counts on its row what
/// came since its person saw it, as their list does; opening it marks it
/// seen, here and in their list; and the open chat counts nothing as its
/// messages come. The first agent's chat, while the Reader's is open.
fn unread_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, reader_chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    let first = own_named(api, me.session, &format!("{}-chat", me.first))?;
    let ids = agent_ids(api, me.session, &[me.first])?;
    let row = format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{first}")))));
    let open = open_chat(b, page);
    let before = unread_of(api, me.session, &first);
    // a message to it from elsewhere (as the CLI or another device sends one), and its answer
    let said = "count these for me please";
    let r = shell(api, me.session, "POST", &format!("/api/f/{first}/channels/chat"), Some(&json!({ "id": "unread-ui-1", "body": { "text": said } })), &[])?;
    let answered = s.eventually(agent_wait, || replies(api, me.session, &first, &ids[0], said) == 1);
    let want = before + 2;
    let counted = s.eventually(wait, || unread_of(api, me.session, &first) == want);
    let badge = b.until(page, &format!("{row}?.querySelector('.unread')?.textContent === {}", js(&want.to_string())), wait);
    let _ = b.screenshot(page, &shots.join("desktop-unread.png"));
    s.ok(
        "a chat not open counts what came since its person saw it (their own message from elsewhere, and the answer): in their list, and as a badge on its row",
        r.status == 200 && open == reader_chat && answered && counted && badge,
        json!({ "before": before, "now": unread_of(api, me.session, &first), "badge": b.eval(page, &format!("{row}?.querySelector('.unread')?.textContent ?? null"))? }),
    );
    // opened: seen, here and in their list
    click_chat(b, page, &first)?;
    let gone = b.until(page, &format!("{row} && !{row}.querySelector('.unread')"), wait);
    let cleared = s.eventually(wait, || unread_of(api, me.session, &first) == 0);
    s.ok("opening it marks it seen: its badge goes, and their list counts nothing on it", gone && cleared, json!({ "unread": unread_of(api, me.session, &first) }));
    // open, its messages come and count nothing
    let more = "and one more while I look";
    let sent = say_in(s, b, page, &first, more);
    let answered = s.eventually(agent_wait, || replies(api, me.session, &first, &ids[0], more) == 1);
    let shown = s.eventually(wait, || b.eval_in_frame(page, &first, "document.body.innerText").ok().and_then(|v| v.as_str().map(|t| t.matches(more).count() >= 2)).unwrap_or(false));
    let none = s.eventually(wait, || unread_of(api, me.session, &first) == 0) && b.eval(page, &format!("!{row}.querySelector('.unread')"))? == true;
    s.ok("the chat open, on screen, counts nothing as its messages come (marked seen again)", sent && answered && shown && none, json!({ "unread": unread_of(api, me.session, &first) }));
    click_chat(b, page, reader_chat)?;
    b.until(page, &format!("document.getElementById('chat-title').textContent === 'Reader' && {}", js(reader_chat) + " === [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment"), wait);
    Ok(())
}

/// The chat a New chat is making (making.js), its create held:
/// - its create's answer held after the platform made it, the live list
///   reads it first, and another device makes a chat with the same agent
///   meanwhile: one row for it (its own, active, never beside its
///   stand-in row), one for the other device's; let go, it opens;
/// - another chat opened meanwhile: that chat is shown, active and titled,
///   its room gone, the row being made still listed; refused, that chat
///   stays, its address `/`;
/// - Settings opened meanwhile: made, Settings stay (`/settings`), the
///   chat made listed, not opened;
/// - started from Settings: its address is `/`; refused, Settings are back
///   at `/settings`;
/// - a message to the chat it covers: that chat is never marked seen
///   (no `PUT …/seen` for it, its unread counted and badged) until opened.
fn making_states(
    s: &mut Suite,
    api: &Api,
    b: &mut Browser,
    page: &Page,
    me: &Person,
    // the Reader's own chat, and its hero's selector
    (reader_chat, reader_hero): (&str, &str),
    new_chat: &dyn Fn(&mut Browser, &str) -> Result<bool>,
) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    let reader_id = agent_ids(api, me.session, &["reader"])?.remove(0);
    let first_id = agent_ids(api, me.session, &[me.first])?.remove(0);
    let first_chat = own_named(api, me.session, &format!("{}-chat", me.first))?;
    let shown = "([...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment ?? null)";
    let row_of = |name: &str| format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{name}")))));
    let names = || -> Vec<String> {
        shell(api, me.session, "GET", "/api/fragments", None, &[])
            .map(|l| l.body["fragments"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str().map(str::to_string)).collect())
            .unwrap_or_default()
    };
    // archived, and gone from the shell's list (else New chat opens that
    // blank chat again, as it should)
    let archive = |b: &mut Browser, name: &str| -> Result<()> {
        let r = shell(api, me.session, "PUT", &format!("/api/fragments/{name}/archived"), Some(&json!({ "archived": true })), &[])?;
        anyhow::ensure!(r.status == 200, "{name} archived: {r}");
        let row = format!("#chats [data-key={}]", js(&format!("chat:{name}")));
        anyhow::ensure!(b.until(page, &format!("!document.querySelector({})", js(&row)), wait), "{name} gone from the list");
        Ok(())
    };
    let making_shown = "!!document.querySelector('#chats .chat-row.making.active') && !!document.querySelector('#frames .making-standin') && document.getElementById('chat-title').textContent === 'New chat'";
    let said_refused = "(document.getElementById('action-notices')?.innerText ?? '').includes('The chat was not made')";
    // each `PUT …/seen` the page asks, kept (installed after a hold, so
    // restoring the page's fetch takes it away too)
    let watch_seen = "(() => { const f = window.fetch; window.__seenAsked = []; window.fetch = (url, o) => { if (o?.method === 'PUT' && /\\/seen$/.test(String(url))) window.__seenAsked.push(String(url)); return f(url, o); }; return true; })()";
    let seen_asked = |b: &mut Browser, name: &str| -> Result<bool> {
        Ok(b.eval(page, "window.__seenAsked")?.as_array().is_some_and(|a| a.iter().any(|u| u.as_str().is_some_and(|u| u.contains(name)))))
    };

    // ---- its answer held after the platform made it; the list reads it
    // first, and another device makes a chat with the Reader meanwhile
    click_chat(b, page, &first_chat)?;
    b.until(page, &format!("{shown} === {}", js(&first_chat)), wait);
    let before = names();
    b.eval(page, &hold("POST", "/api/fragments$", Hold::Answer))?;
    b.eval(page, watch_seen)?;
    let picked = new_chat(b, reader_hero)?;
    let shown_first = b.until(page, making_shown, wait);
    let other = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": "reader-elsewhere", "template": "chat", "title": "Elsewhere", "agent": reader_id })), &[])?;
    anyhow::ensure!(other.status == 200, "another device's chat with the Reader: {other}");
    let other = other.body["name"].as_str().unwrap_or("").to_string();
    // made, its answer held: the list has it and the other device's
    let held = b.until(page, "!!window.__held?.release", wait);
    let listed = b.until(page, &format!("!!{} && !document.querySelector('#chats .making')", row_of(&other)), wait);
    let mine: Vec<String> = names().into_iter().filter(|n| !before.contains(n) && *n != other).collect();
    let mine = mine.first().cloned().unwrap_or_default();
    let reconciled = b.until(page, &format!("!!{} && !document.querySelector('#chats .making')", row_of(&mine)), wait);
    let keys = b.eval(page, "[...document.querySelectorAll('#chats .chat-row')].map((r) => r.dataset.key)")?;
    let active = b.eval(page, "[...document.querySelectorAll('#chats .chat-row.active')].map((r) => r.dataset.key)")?;
    let count = |key: String| keys.as_array().map(|k| k.iter().filter(|x| x.as_str() == Some(key.as_str())).count()).unwrap_or(0);
    let room = b.eval(page, "!!document.querySelector('#frames .making-standin')")?;
    s.ok(
        "its answer held after it was made, the live list read first and another device's chat with the Reader made meanwhile: one row for it, active in its stand-in row's place, one for the other's",
        picked && shown_first && held && listed && reconciled && !mine.is_empty() && count(format!("chat:{mine}")) == 1 && count(format!("chat:{other}")) == 1
            && active == json!([format!("chat:{mine}")]) && room == json!(true),
        json!({ "mine": mine, "other": other, "keys": keys, "active": active, "room": room }),
    );
    // a message to it from another device while only its room shows: its
    // row is active, but none of its messages are on screen, so it is not
    // marked seen and its unread are badged until it opens
    let said = "into the chat still being made here";
    let r = shell(api, me.session, "POST", &format!("/api/f/{mine}/channels/chat"), Some(&json!({ "id": "making-listed-1", "body": { "text": said } })), &[])?;
    let answered = s.eventually(agent_wait, || replies(api, me.session, &mine, &reader_id, said) == 1);
    let badge = b.until(page, &format!("{}?.querySelector('.unread')?.textContent === '2'", row_of(&mine)), wait);
    let asked = seen_asked(b, &mine)?;
    let kept = unread_of(api, me.session, &mine);
    b.eval(page, "(window.__held.release(), true)")?;
    let opened = b.until(page, &format!("{shown} === {} && !document.querySelector('#frames .making-standin') && location.pathname === '/'", js(&mine)), wait);
    let cleared = s.eventually(wait, || unread_of(api, me.session, &mine) == 0);
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "a message to the chat being made, listed while only its room shows: not marked seen (no PUT …/seen, its 2 unread counted and badged); let go, it opens and is seen",
        r.status == 200 && answered && badge && !asked && kept == 2 && opened && cleared,
        json!({ "badge": badge, "asked": asked, "kept": kept, "opened": opened, "unread": unread_of(api, me.session, &mine) }),
    );
    archive(b, &mine)?;
    archive(b, &other)?;

    // The reverse order: hold every list read (the live one too). The new
    // frame can sign in but stays hidden until the shell gets its row.
    b.eval(page, r#"(() => {
        const real = window.fetch;
        const gate = Promise.withResolvers();
        window.__releaseList = () => {
            window.fetch = real;
            gate.resolve();
        };
        window.fetch = async (url, o) => {
            if (new URL(url, location.href).pathname === "/api/fragments") {
                if (o?.method === "POST") window.__makingName = JSON.parse(o.body).name;
                else if (window.__makingName) await gate.promise;
            }
            return real(url, o);
        };
        return true;
    })()"#)?;
    let picked = new_chat(b, reader_hero)?;
    anyhow::ensure!(b.until(page, "!!window.__makingName", wait), "New chat posted");
    let made = b.eval(page, "window.__makingName")?.as_str().unwrap_or_default().to_owned();
    let ready = s.eventually(wait, || {
        b.eval_in_frame(page, &made, "document.getElementById('say')?.dataset.ready === '1'").ok() == Some(json!(true))
    });
    let hidden = b.eval(page, &format!("{making_shown} && {shown} === null"))?;
    b.eval(page, "(window.__releaseList(), true)")?;
    let opened = b.until(page, &format!("{shown} === {}", js(&made)), wait);
    let want = json!([{ "agent": reader_id, "outside": false }, { "agent": first_id, "outside": true }]);
    let roster = mentions_until(s, b, page, &made, "@", &want, wait);
    mention_list(b, page, &made, "");
    s.ok(
        "made before its list arrives: the frame signs in out of sight, then opens with the owner's other agent in @",
        picked && ready && hidden == json!(true) && opened && roster == want,
        json!({ "ready": ready, "hidden": hidden, "opened": opened, "roster": roster }),
    );
    archive(b, &made)?;

    // ---- made, but the list's reads refused (a deploy going out): its room
    // waits, never a blank page; the list answering, the chat opens there.
    // The reads are refused from the create's ask on, counted once it has
    // answered: one the live list made while a slow create was out (1.6 s
    // on a loaded celld box) would have the chat, and its answer would open
    // it at once, as it should (making.js: answered made, listed).
    let before = names();
    b.eval(page, "(() => { const f = window.fetch; window.__listOff = true; window.__refusedAfter = 0; window.__sent = false; window.__posted = false; window.__restoreList = () => { window.fetch = f; }; \
                 window.fetch = async (url, o) => { const path = new URL(String(url), location.href).pathname; const create = o?.method === 'POST' && path === '/api/fragments'; if (create) window.__sent = true; \
                 if ((o?.method ?? 'GET') === 'GET' && path === '/api/fragments' && window.__listOff && window.__sent) { if (window.__posted) window.__refusedAfter++; return new Response(JSON.stringify({ error: 'deploying', message: 'a deploy is going out (a test)' }), { status: 503, headers: { 'content-type': 'application/json' } }); } \
                 const r = await f(url, o); if (create && r.ok) window.__posted = true; return r; }; return true; })()")?;
    let picked = new_chat(b, reader_hero)?;
    // two of its reads refused since it was made: the create has answered
    let refused_twice = b.until(page, "window.__refusedAfter >= 2", wait);
    let waiting = b.eval(page, &format!("{making_shown} && ![...document.querySelectorAll('#frames iframe')].some((f) => !f.hidden)"))?;
    b.eval(page, "(window.__listOff = false, true)")?;
    let made: Vec<String> = names().into_iter().filter(|n| !before.contains(n)).collect();
    let made = made.first().cloned().unwrap_or_default();
    let opened = b.until(page, &format!("{shown} === {} && !document.querySelector('#frames .making-standin') && location.pathname === '/'", js(&made)), wait);
    b.eval(page, "(window.__restoreList(), true)")?;
    s.ok(
        "made while the list's reads are refused (a deploy going out): its room waits in its place, never a blank page; the list answering, the chat opens there",
        picked && refused_twice && waiting == json!(true) && !made.is_empty() && opened,
        json!({ "waiting": waiting, "made": made, "shown": open_chat(b, page) }),
    );
    archive(b, &made)?;

    // ---- made, but the list's reads failing as a network fails (no deploy
    // going out): the band says so with Try again, its room waits; the list
    // back, Try again opens the chat there
    let before = names();
    let refresh = "document.querySelector('#computer-notices [data-action=refresh]')";
    let no_band = b.until(page, &format!("!{refresh}"), wait);
    // (failing from the create's ask on, counted once it has answered, as
    // the refused reads above)
    b.eval(page, "(() => { const f = window.fetch; window.__listOff = true; window.__failedAfter = 0; window.__sent = false; window.__posted = false; window.__restoreList = () => { window.fetch = f; }; \
                 window.fetch = async (url, o) => { const path = new URL(String(url), location.href).pathname; const create = o?.method === 'POST' && path === '/api/fragments'; if (create) window.__sent = true; \
                 if ((o?.method ?? 'GET') === 'GET' && path === '/api/fragments' && window.__listOff && window.__sent) { if (window.__posted) window.__failedAfter++; throw new TypeError('Failed to fetch (a test)'); } \
                 const r = await f(url, o); if (create && r.ok) window.__posted = true; return r; }; return true; })()")?;
    let picked = new_chat(b, reader_hero)?;
    let told = b.until(page, &format!("window.__failedAfter >= 1 && !!{refresh} && !document.getElementById('computer-notices').hidden"), wait);
    let waiting = b.eval(page, &format!("{making_shown} && ![...document.querySelectorAll('#frames iframe')].some((f) => !f.hidden)"))?;
    b.eval(page, "(window.__listOff = false, true)")?;
    b.eval(page, &format!("({refresh}?.click(), true)"))?;
    let made: Vec<String> = names().into_iter().filter(|n| !before.contains(n)).collect();
    let made = made.first().cloned().unwrap_or_default();
    let opened = b.until(page, &format!("{shown} === {} && !document.querySelector('#frames .making-standin') && location.pathname === '/' && !{refresh}", js(&made)), wait);
    b.eval(page, "(window.__restoreList(), true)")?;
    s.ok(
        "made while the list's reads fail as a network fails: the band says so with Try again, its room waits in its place; the list back, Try again opens the chat there and the band goes",
        no_band && picked && told && waiting == json!(true) && !made.is_empty() && opened,
        json!({ "told": told, "waiting": waiting, "made": made, "shown": open_chat(b, page) }),
    );
    archive(b, &made)?;

    // ---- each New chat owns its own: the Reader's made, its list's reads
    // failing (its room waiting), then the main agent's New chat, which
    // takes its blank chat again: that chat opens, the Reader's room ends,
    // and nothing says a chat was not made; the list back, the Reader's
    // chat is listed, not opened
    let main_hero = format!("#chats [data-key={}]", js(&format!("agent:{}", own_named(api, me.session, me.first)?)));
    // (the list's reads failing from the first create's ask on, counted
    // once one has answered, as the refused reads above)
    let fail_lists = "(() => { const f = window.fetch; window.__listOff = true; window.__sent = 0; window.__posts = 0; window.__failedAfter = 0; window.__restoreList = () => { window.fetch = f; }; \
                 window.fetch = async (url, o) => { const path = new URL(String(url), location.href).pathname; const create = o?.method === 'POST' && path === '/api/fragments'; if (create) window.__sent++; \
                 if ((o?.method ?? 'GET') === 'GET' && path === '/api/fragments' && window.__listOff && window.__sent > 0) { if (window.__posts > 0) window.__failedAfter++; throw new TypeError('Failed to fetch (a test)'); } \
                 const r = await f(url, o); if (create && r.ok) window.__posts++; return r; }; return true; })()";
    let refresh = "document.querySelector('#computer-notices [data-action=refresh]')";
    let no_refusal = "!(document.getElementById('action-notices')?.innerText ?? '').includes('not made')";
    // the main agent's blank chats from before set aside (archived), so the
    // one made here is its only one; given back after, as they were
    let blanks_of_main = || -> Result<Vec<String>> {
        let fragments = shell(api, me.session, "GET", "/api/fragments", None, &[])?;
        Ok(fragments.body["fragments"].as_array().into_iter().flatten()
            .filter(|f| f["role"] == "owner" && f["title"] == "New chat" && f["preview"].is_null() && f["archived"] != true
                && f["agents"].as_array().is_some_and(|a| a.len() == 1 && a[0] == json!(first_id)))
            .filter_map(|f| f["name"].as_str().map(str::to_string))
            .collect())
    };
    let parked = blanks_of_main()?;
    for name in &parked {
        archive(b, name)?;
    }
    let blank = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": "main-blank", "template": "chat", "title": "New chat", "agent": first_id })), &[])?;
    anyhow::ensure!(blank.status == 200, "a blank chat with the main agent: {blank}");
    let blank = blank.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(b.until(page, &format!("!!{}", row_of(&blank)), wait), "{blank} listed");
    let before = names();
    b.eval(page, fail_lists)?;
    let picked = new_chat(b, reader_hero)?;
    let waiting = b.until(page, &format!("window.__failedAfter >= 1 && !!{refresh} && {making_shown}"), wait);
    let picked_main = new_chat(b, &main_hero)?;
    let reused = b.until(page, &format!("{shown} === {} && !document.querySelector('#frames .making-standin') && !document.querySelector('#chats .making') && {no_refusal}", js(&blank)), wait);
    b.eval(page, "(window.__listOff = false, true)")?;
    b.eval(page, &format!("({refresh}?.click(), true)"))?;
    let made: Vec<String> = names().into_iter().filter(|n| !before.contains(n)).collect();
    let made = made.first().cloned().unwrap_or_default();
    let listed = b.until(page, &format!("!!{0} && !{0}.classList.contains('active') && {shown} === {1} && !{refresh} && {no_refusal}", row_of(&made), js(&blank)), wait);
    b.eval(page, "(window.__restoreList(), true)")?;
    s.ok(
        "the Reader's chat made, its room waiting for a list that fails, then the main agent's New chat with a blank chat: that chat opens, the Reader's room ends, nothing says a chat was not made; the list back, the Reader's chat is listed, not opened",
        picked && waiting && picked_main && reused && !made.is_empty() && listed,
        json!({ "reused": reused, "made": made, "listed": listed, "shown": open_chat(b, page), "said": b.eval(page, "document.getElementById('action-notices')?.innerText ?? ''")? }),
    );
    archive(b, &made)?;
    archive(b, &blank)?;

    // ---- the same, the main agent with no blank chat: its New chat makes
    // one, its own room in place of the Reader's; the list back, the main
    // agent's chat opens there, the Reader's listed, not opened
    anyhow::ensure!(blanks_of_main()?.is_empty(), "the main agent has no blank chat");
    let before = names();
    b.eval(page, fail_lists)?;
    let picked = new_chat(b, reader_hero)?;
    let waiting = b.until(page, &format!("window.__failedAfter >= 1 && !!{refresh} && {making_shown}"), wait);
    let picked_main = new_chat(b, &main_hero)?;
    let own_room = b.until(page, &format!("window.__posts >= 2 && {making_shown} && !!document.querySelector({}) && {no_refusal}", js(&format!("{main_hero} ~ .chat-row.making.active"))), wait);
    let one_room = b.eval(page, "document.querySelectorAll('#frames .making-standin').length === 1 && document.querySelectorAll('#chats .making').length <= 1")?;
    b.eval(page, "(window.__listOff = false, true)")?;
    b.eval(page, &format!("({refresh}?.click(), true)"))?;
    let made: Vec<String> = names().into_iter().filter(|n| !before.contains(n)).collect();
    let mains: Vec<&String> = made.iter().filter(|n| label_of(n).starts_with(&format!("{}-chat", me.first))).collect();
    let readers: Vec<&String> = made.iter().filter(|n| label_of(n).starts_with("reader-chat")).collect();
    let (main_made, reader_made) = (mains.first().map(|n| n.to_string()).unwrap_or_default(), readers.first().map(|n| n.to_string()).unwrap_or_default());
    let opened = b.until(
        page,
        &format!("{shown} === {} && !document.querySelector('#frames .making-standin') && !!{1} && !{1}.classList.contains('active') && {no_refusal}", js(&main_made), row_of(&reader_made)),
        wait,
    );
    b.eval(page, "(window.__restoreList(), true)")?;
    s.ok(
        "the same with no blank chat: the main agent's New chat shows its own room in place of the Reader's; the list back, the main agent's chat opens there, and the Reader's is listed, not opened",
        picked && waiting && picked_main && own_room && one_room == json!(true) && made.len() == 2 && opened,
        json!({ "made": made, "own_room": own_room, "one_room": one_room, "shown": open_chat(b, page) }),
    );
    archive(b, &main_made)?;
    archive(b, &reader_made)?;
    for name in &parked {
        let r = shell(api, me.session, "PUT", &format!("/api/fragments/{name}/archived"), Some(&json!({ "archived": false })), &[])?;
        anyhow::ensure!(r.status == 200, "{name} given back: {r}");
    }
    anyhow::ensure!(s.eventually(wait, || shell(api, me.session, "GET", "/api/fragments", None, &[]).is_ok_and(|l| parked.iter().all(|n| l.body["fragments"].as_array().into_iter().flatten().any(|f| f["name"] == n.as_str() && f["archived"] != true)))), "the blank chats given back");

    // ---- another chat opened meanwhile, then refused
    click_chat(b, page, &first_chat)?;
    b.until(page, &format!("{shown} === {}", js(&first_chat)), wait);
    b.eval(page, &hold("POST", "/api/fragments$", Hold::Request))?;
    let picked = new_chat(b, reader_hero)?;
    let made_shown = b.until(page, making_shown, wait);
    click_chat(b, page, reader_chat)?;
    let moved = b.until(
        page,
        &format!(
            "{shown} === {} && document.getElementById('chat-title').textContent === 'Reader' && !document.querySelector('#frames .making-standin') \
             && !!document.querySelector('#chats .chat-row.making:not(.active)') && !!{}?.classList.contains('active') && location.pathname === '/'",
            js(reader_chat),
            row_of(reader_chat)
        ),
        wait,
    );
    b.eval(page, "(window.__held.release('refuse'), true)")?;
    let stayed = b.until(page, &format!("{said_refused} && !document.querySelector('#chats .making') && {shown} === {} && location.pathname === '/' && document.getElementById('chat-title').textContent === 'Reader'", js(reader_chat)), wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "another chat opened while one is made: that chat is shown, titled and active, the room gone, the row being made still listed; refused, that chat stays, at /",
        picked && made_shown && moved && stayed,
        json!({ "shown": open_chat(b, page), "path": b.eval(page, "location.pathname")?, "title": b.eval(page, "document.getElementById('chat-title').textContent")? }),
    );

    // ---- Settings opened meanwhile, then made
    let before = names();
    b.eval(page, &hold("POST", "/api/fragments$", Hold::Request))?;
    let picked = new_chat(b, reader_hero)?;
    let made_shown = b.until(page, making_shown, wait);
    b.click(page, "#settings")?;
    let settings = "location.pathname === '/settings' && !document.getElementById('settings-page').hidden && document.getElementById('chat-heading').hidden && !document.querySelector('#frames .making-standin')";
    let moved = b.until(page, settings, wait);
    b.eval(page, "(window.__held.release(), true)")?;
    let landed = b.until(page, &format!("{settings} && !document.querySelector('#chats .making')"), wait);
    let made: Vec<String> = names().into_iter().filter(|n| !before.contains(n)).collect();
    let made = made.first().cloned().unwrap_or_default();
    let listed = b.until(page, &format!("!!{0} && !{0}.classList.contains('active')", row_of(&made)), wait);
    let still = b.eval(page, settings)?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "Settings opened while a chat is made: made, Settings stay at /settings, and the chat made is listed, not opened",
        picked && made_shown && moved && landed && !made.is_empty() && listed && still == json!(true),
        json!({ "made": made, "path": b.eval(page, "location.pathname")? }),
    );
    archive(b, &made)?;

    // ---- started from Settings, then refused
    b.eval(page, &hold("POST", "/api/fragments$", Hold::Request))?;
    let picked = new_chat(b, reader_hero)?;
    let at_root = b.until(page, &format!("{making_shown} && location.pathname === '/' && document.getElementById('settings-page').hidden"), wait);
    b.eval(page, "(window.__held.release('refuse'), true)")?;
    let back = b.until(page, &format!("{said_refused} && {settings} && !document.querySelector('#chats .making')"), wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "started from Settings, the chat being made is at /; refused, Settings are back at /settings",
        picked && at_root && back,
        json!({ "path": b.eval(page, "location.pathname")?, "settings": b.eval(page, "!document.getElementById('settings-page').hidden")? }),
    );

    // ---- a message to the chat it covers: never marked seen until opened
    click_chat(b, page, &first_chat)?;
    b.until(page, &format!("{shown} === {} && !{}?.querySelector('.unread')", js(&first_chat), row_of(&first_chat)), wait);
    let none_before = s.eventually(wait, || unread_of(api, me.session, &first_chat) == 0);
    let before = names();
    b.eval(page, &hold("POST", "/api/fragments$", Hold::Request))?;
    // after the hold, so restoring the page's fetch takes it away too
    b.eval(page, watch_seen)?;
    let picked = new_chat(b, reader_hero)?;
    let made_shown = b.until(page, making_shown, wait);
    let said = "while a new chat is made";
    let r = shell(api, me.session, "POST", &format!("/api/f/{first_chat}/channels/chat"), Some(&json!({ "id": "making-unread-1", "body": { "text": said } })), &[])?;
    let answered = s.eventually(agent_wait, || replies(api, me.session, &first_chat, &first_id, said) == 1);
    let badge = b.until(page, &format!("{}?.querySelector('.unread')?.textContent === '2'", row_of(&first_chat)), wait);
    b.eval(page, "(window.__held.release(), true)")?;
    let opened = b.until(page, &format!("!document.querySelector('#frames .making-standin') && !document.querySelector('#chats .making') && !!{shown} && {shown} !== {}", js(&first_chat)), wait);
    let made = open_chat(b, page);
    let asked = seen_asked(b, &first_chat)?;
    let kept = unread_of(api, me.session, &first_chat);
    b.eval(page, "(window.__held.restore(), true)")?;
    click_chat(b, page, &first_chat)?;
    let cleared = s.eventually(wait, || unread_of(api, me.session, &first_chat) == 0);
    s.ok(
        "a message to the chat a new chat's room covers: that chat is not marked seen (no PUT …/seen, its 2 unread counted and badged) until it is opened",
        none_before && picked && made_shown && r.status == 200 && answered && badge && opened && !before.contains(&made)
            && !asked && kept == 2 && cleared,
        json!({ "asked": asked, "kept": kept, "made": made }),
    );
    archive(b, &made)?;
    click_chat(b, page, reader_chat)?;
    b.until(page, &format!("{shown} === {}", js(reader_chat)), wait);
    Ok(())
}

/// A new chat: from the Reader's
/// chat, the launcher's Enter makes a chat with the person's one agent
/// (not the open chat's), labelled beside its own (`<first>-chat-2`), the
/// words posted whole as its first message: one record though the first
/// answer was lost and it was sent again (its id, kept); its first message
/// titles it (48 characters at most) and the agent answers there. Nothing
/// typed starts nothing. New chat (with the open chat's agent) opens an
/// empty chat with it; asked again before anything is said there, that
/// one, not another; from another agent's chat, its chip's pick of the
/// first does the same (screenshots light and dark). The agent's own chat
/// keeps its label (`fragment ask`, after, finds it).
fn new_chat_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, reader_chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    let first_id = agent_ids(api, me.session, &[me.first])?.remove(0);
    let chats_with = |prefix: &str| -> Vec<String> {
        shell(api, me.session, "GET", "/api/fragments", None, &[])
            .map(|l| l.body["fragments"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str().map(label_of)).filter(|l| l.starts_with(prefix)).map(str::to_string).collect())
            .unwrap_or_default()
    };
    let own_chat = format!("{}-chat", me.first);
    let before = chats_with(&own_chat);
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, "document.getElementById('search-dialog').open && document.activeElement === document.getElementById('workspace-search')", wait);
    // nothing typed: Enter starts nothing
    b.eval(page, "(document.getElementById('search-form').requestSubmit(), true)")?;
    std::thread::sleep(std::time::Duration::from_secs(1));
    let nothing = chats_with(&own_chat) == before && b.eval(page, "document.getElementById('search-dialog').open")? == true;
    s.ok("the launcher opens on its input, and with nothing typed, Enter starts nothing", open && nothing, json!({ "before": before, "now": chats_with(&own_chat) }));
    // words: the arrow starts a chat with the agent New chat names (from the
    // Reader's chat, the Reader; its label says so), and under the input
    // their agents' faces (the main one first, launcher.js `renderPick`) to
    // pick another for this launch: each named, the one picked pressed and
    // the row's one tab stop. Here their main agent, from the keyboard: Left
    // from the Reader's face to theirs, then Enter.
    let said = "Plan my reading for October: three novels and one history of maps";
    b.eval(page, &fill("#workspace-search", said))?;
    let start_says = |b: &mut Browser, name: &str| b.until(page, &format!("document.getElementById('search-send').getAttribute('aria-label') === {}", js(&format!("Start a new chat with {name}"))), wait);
    let readers = start_says(b, "Reader");
    let faces = "[...document.querySelectorAll('#search-agents .search-agent-face')]";
    let picks = b.eval(page, &format!("{faces}.map((f) => f.getAttribute('aria-label'))"))?;
    let pressed = b.eval(page, &format!("{faces}.map((f) => [f.getAttribute('aria-pressed'), f.tabIndex])"))?;
    let _ = b.screenshot(page, &shots.join("desktop-launcher.png"));
    let keyed = b.eval(
        page,
        &format!(
            "(() => {{ const on = document.querySelector('#search-agents .search-agent-face.on'); on.focus(); on.dispatchEvent(new KeyboardEvent('keydown', {{ key: 'ArrowLeft', bubbles: true }})); const f = document.activeElement; const moved = f?.dataset.identity === {} && f.tabIndex === 0 && on.tabIndex === -1; f.click(); return moved && f.getAttribute('aria-pressed') === 'true' && on.getAttribute('aria-pressed') === 'false'; }})()",
            js(&first_id)
        ),
    )?;
    let offered = readers && picks == json!([me.first_title, "Reader"]) && pressed == json!([["false", -1], ["true", 0]]) && keyed == true && start_says(b, me.first_title);
    // its first answer lost: the platform has the record, the page is told it failed
    b.eval(
        page,
        "(() => { const real = window.fetch; window.fetch = async (url, o) => { if (/\\/channels\\/chat$/.test(url) && o?.method === 'POST' && !window.__lost) { window.__lost = true; await real(url, o); throw new TypeError('the answer was lost'); } return real(url, o); }; return true; })()",
    )?;
    b.eval(page, "(document.getElementById('search-form').requestSubmit(), true)")?;
    let lost = b.until(page, "window.__lost === true && document.getElementById('search-status').textContent.includes(\"wasn't sent\") && document.getElementById('search-dialog').open", wait);
    let status = b.eval(page, "document.getElementById('search-status').textContent")?;
    // sent again: the same chat, the same record
    b.eval(page, "(document.getElementById('search-form').requestSubmit(), true)")?;
    let opened = b.until(page, "!document.getElementById('search-dialog').open", wait);
    let fresh = own_named(api, me.session, &format!("{own_chat}-2"))?;
    let shows = open_chat(b, page);
    let records = shell(api, me.session, "GET", &format!("/api/f/{fresh}/channels/chat?after=0&limit=100"), None, &[])?;
    let sent = records.body["records"].as_array().into_iter().flatten().filter(|r| r["body"]["text"] == said).count();
    let members = shell(api, me.session, "GET", &format!("/api/f/{fresh}/members"), None, &[])?;
    let agents: Vec<(Value, Value)> = members.body["members"].as_array().into_iter().flatten().filter(|m| m["kind"] == "agent").map(|m| (m["principal"].clone(), m["role"].clone())).collect();
    s.ok(
        "from the Reader's chat the launcher offers a new chat with the Reader, or another of their agents; their main agent picked, Enter makes a chat with it, labelled beside its own, and posts the words once, though the first answer was lost and it was sent again",
        offered && lost && opened && shows == fresh && agents == vec![(json!(first_id), json!("editor"))] && sent == 1,
        json!({ "picks": picks, "pressed": pressed, "keyed": keyed, "status": status, "shows": shows, "fresh": fresh, "agents": agents, "sent": sent }),
    );
    let title: String = format!("{}…", said.chars().take(47).collect::<String>().trim_end());
    let answered = s.eventually(agent_wait, || replies(api, me.session, &fresh, &first_id, said) == 1);
    let titled = b.until(page, &format!("document.getElementById('chat-title').textContent === {} && document.querySelector({})?.querySelector('.label')?.textContent === {}", js(&title), js(&format!("#chats [data-key={}]", js(&format!("chat:{fresh}")))), js(&title)), wait);
    let status = shell(api, me.session, "GET", &format!("/api/f/{fresh}/status"), None, &[])?;
    let first_row = b.eval(page, "document.querySelector('#chats .chat-row')?.dataset.key ?? null")?;
    let _ = b.screenshot(page, &shots.join("desktop-new-chat-titled.png"));
    s.ok(
        "its first message titles it (48 characters at most), the agent answers there, and it heads their chats, the newest",
        answered && titled && status.body["title"] == title.as_str() && first_row == format!("chat:{fresh}").as_str(),
        json!({ "title": status.body["title"], "want": title, "first": first_row }),
    );
    // their main agent's hero's New chat (Paul, 2026-10-31: a hero's menu
    // starts a chat with its agent): an empty chat with it; asked again
    // before anything is said there, that one
    let main_hero = format!("#chats [data-key={}]", js(&format!("agent:{}", own_named(api, me.session, me.first)?)));
    let reader_hero = format!("#chats [data-key={}]", js(&format!("agent:{}", own_named(api, me.session, "reader")?)));
    let new_chat = |b: &mut Browser, hero: &str| -> Result<bool> {
        b.click(page, hero)?;
        let open = b.until(page, "!document.getElementById('menu').hidden && document.getElementById('menu').classList.contains('agent-menu')", wait);
        Ok(open && b.eval(page, "(() => { const i = [...document.querySelectorAll('#menu button')].find((b) => b.textContent === 'New chat'); i?.click(); return !!i; })()")? == true)
    };
    let started = new_chat(b, &main_hero)?;
    // (made and open: no row being made left, nor its room, `newChat`'s
    // one step before the platform has it; its row goes once the list has
    // the chat, which may be before the chat opens)
    let blank = b.until(page, "document.getElementById('chat-title').textContent === 'New chat' && !document.querySelector('#chats .making') && !document.querySelector('#frames .making-standin') && [...document.querySelectorAll('#frames iframe')].some((f) => !f.hidden)", wait);
    let third = own_named(api, me.session, &format!("{own_chat}-3"))?;
    let empty = s.eventually(wait, || b.eval_in_frame(page, &third, "!!document.querySelector('#messages .empty h2') && !document.querySelector('#messages .msg')").ok() == Some(Value::Bool(true)));
    let _ = b.screenshot(page, &shots.join("desktop-new-chat.png"));
    // asked again from that chat, open already, nothing on screen changes:
    // this New chat ends once its ask of that chat (`stillBlank`) is
    // answered. Until then it holds the shell's one New chat at a time
    // (asks.js `start`: another's press starts nothing), and its answer
    // opens that chat over one opened since (the Reader's, next, when that
    // ask took longer than the steps between, as on celld).
    b.eval(page, &answers_read(&format!("/api/f/{third}/channels/chat?")))?;
    let again_started = new_chat(b, &main_hero)?;
    let asked = b.until(page, "window.__answers.read >= 1", wait);
    b.eval(page, "(window.__answers.restore(), true)")?;
    let again = b.until(page, &format!("document.getElementById('chat-title').textContent === 'New chat' && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(&third)), wait);
    let made = chats_with(&own_chat);
    s.ok(
        "their main agent's hero starts an empty chat with it; asked again before anything is said there, it opens that one, not another",
        started && blank && empty && again_started && asked && again && open_chat(b, page) == third && made.len() == before.len() + 2,
        json!({ "chats": made }),
    );
    // from the Reader's chat, their main agent's New chat opens that empty
    // chat again, not another
    click_chat(b, page, reader_chat)?;
    let from_reader = b.until(page, "document.getElementById('chat-title').textContent === 'Reader'", wait);
    for scheme in ["light", "dark"] {
        b.color_scheme(page, scheme)?;
        let _ = b.screenshot(page, &shots.join(format!("desktop-sections-{scheme}.png")));
    }
    b.color_scheme(page, "light")?;
    let picked = new_chat(b, &main_hero)?;
    let row_opened = b.until(page, &format!("document.getElementById('chat-title').textContent === 'New chat' && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(&third)), wait);
    let made = chats_with(&own_chat);
    s.ok(
        "from the Reader's chat, their main agent's New chat opens its empty chat again, not another",
        from_reader && picked && row_opened && open_chat(b, page) == third && made.len() == before.len() + 2,
        json!({ "from_reader": from_reader, "chats": made }),
    );
    // from that empty chat of their main agent's, the Reader's New chat: a
    // chat with the Reader, never that one (a blank chat is its own agent's)
    let picked = new_chat(b, &reader_hero)?;
    let moved = b.until(page, &format!("document.getElementById('chat-title').textContent === 'New chat' && !document.querySelector('#chats .making') && ((f) => !!f && f.dataset.fragment !== {})([...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden))", js(&third)), wait);
    let readers = open_chat(b, page);
    let members = shell(api, me.session, "GET", &format!("/api/f/{readers}/members"), None, &[])?;
    let agents: Vec<Value> = members.body["members"].as_array().into_iter().flatten().filter(|m| m["kind"] == "agent").map(|m| m["principal"].clone()).collect();
    let reader_id = agent_ids(api, me.session, &["reader"])?.remove(0);
    s.ok(
        "from their main agent's empty chat, the Reader's New chat makes a new chat with the Reader alone, never that one",
        picked && moved && readers != third && agents == vec![json!(reader_id)],
        json!({ "opened": readers, "agents": agents }),
    );
    let r = shell(api, me.session, "PUT", &format!("/api/fragments/{readers}/archived"), Some(&json!({ "archived": true })), &[])?;
    anyhow::ensure!(r.status == 200, "the Reader's new chat archived: {r}");
    // A new chat lands in its place at once (Paul, 2026-11-04: a chat
    // started from a second agent was listed under the first until it was
    // up): the Reader's New chat, its create held, is a row under the
    // Reader's hero at once, open and titled; let go, the chat made is in
    // its place under the Reader. Refused, the row goes, the chat before
    // is open again, and the platform's words are said; no row is left.
    let section_of = |row: &str| {
        format!(
            "(() => {{ const rows = [...document.querySelectorAll('#chats > *')]; const i = rows.findIndex((r) => r.matches({})); \
             return i < 0 ? null : rows.slice(0, i).reverse().find((r) => r.dataset.key?.startsWith('agent:'))?.dataset.key ?? null; }})()",
            js(row)
        )
    };
    let reader_key = format!("agent:{}", own_named(api, me.session, "reader")?);
    // the Reader's chat archived just now is gone from the list first (else
    // its New chat opens that blank chat again, as it should)
    b.until(page, &format!("!document.querySelector({})", js(&format!("#chats [data-key=\"chat:{readers}\"]"))), wait);
    let before_open = open_chat(b, page);
    b.eval(page, &hold("POST", "/api/fragments$", Hold::Request))?;
    let picked = new_chat(b, &reader_hero)?;
    let making = b.until(page, "!!document.querySelector('#chats .chat-row.making.active') && document.getElementById('chat-title').textContent === 'New chat' && !!document.querySelector('#frames .making-standin') && [...document.querySelectorAll('#frames iframe')].every((f) => f.hidden)", wait);
    let under = b.eval(page, &section_of(".chat-row.making"))?;
    // as it is seen: its agent's menu gone (it closes as New chat is pressed)
    b.until(page, "document.getElementById('menu').hidden", wait);
    let _ = b.screenshot(page, &shots.join("desktop-new-chat-making.png"));
    b.eval(page, "(window.__held.release(), true)")?;
    let landed = b.until(page, "!document.querySelector('#chats .making') && !document.querySelector('#frames .making-standin') && document.getElementById('chat-title').textContent === 'New chat'", wait);
    let made = open_chat(b, page);
    let placed = b.eval(page, &section_of(&format!("[data-key={}]", js(&format!("chat:{made}")))))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "the Reader's New chat is under the Reader at once, open and titled, while it is made; made, the chat is in that place, under the Reader",
        picked && making && under == json!(reader_key) && landed && made != before_open && placed == json!(reader_key),
        json!({ "making": making, "under": under, "landed": landed, "made": made, "placed": placed }),
    );
    let r = shell(api, me.session, "PUT", &format!("/api/fragments/{made}/archived"), Some(&json!({ "archived": true })), &[])?;
    anyhow::ensure!(r.status == 200, "that chat archived: {r}");
    b.until(page, &format!("!document.querySelector({})", js(&format!("#chats [data-key=\"chat:{made}\"]"))), wait);
    let open_before = open_chat(b, page);
    let rows_before = b.eval(page, "document.querySelectorAll('#chats .chat-row').length")?;
    b.eval(page, &hold("POST", "/api/fragments$", Hold::Request))?;
    let picked = new_chat(b, &reader_hero)?;
    let making = b.until(page, "!!document.querySelector('#chats .chat-row.making')", wait);
    b.eval(page, "(window.__held.release('refuse'), true)")?;
    let undone = b.until(page, &format!("!document.querySelector('#chats .making') && !document.querySelector('#frames .making-standin') && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(&open_before)), wait);
    let said = b.eval(page, "document.getElementById('action-notices')?.innerText ?? ''")?;
    // said in the band over the chat, apart from its messages: above its
    // frame, nothing of the band over it, and the page-wide notice unused
    let apart = b.eval(
        page,
        "(() => { const band = document.getElementById('action-notices'); const f = [...document.querySelectorAll('#frames iframe')].find((x) => !x.hidden); if (band.hidden || !f) return false; \
         const r = band.getBoundingClientRect(); return r.height > 0 && r.bottom <= f.getBoundingClientRect().top + 0.5 && document.getElementById('notice').hidden; })()",
    )?;
    let rows_after = b.eval(page, "document.querySelectorAll('#chats .chat-row').length")?;
    let _ = b.screenshot(page, &shots.join("desktop-new-chat-refused.png"));
    b.eval(page, "(document.querySelector('#action-notices button')?.click(), true)")?;
    let dismissed = b.until(page, "document.getElementById('action-notices').hidden", wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "refused, the row being made goes, the chat open before is open again, and the platform's words are said in the band over it, apart from its messages, until dismissed: no row left",
        picked && making && undone && said.as_str().is_some_and(|t| t.contains("The chat was not made") && t.contains("refused for the test")) && apart == json!(true) && dismissed && rows_after == rows_before,
        json!({ "undone": undone, "said": said, "apart": apart, "dismissed": dismissed, "rows": [rows_before, rows_after] }),
    );
    // The chat being made is one state (making.js): its room shown, or away
    // once another view is given, until its create answers.
    making_states(s, api, b, page, me, (reader_chat, &reader_hero), &new_chat)?;
    // a chat with none of their agents in it is under none of them (never the first's)
    let alone = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": "no-agent-talk", "template": "chat", "title": "No agent yet" })), &[])?;
    anyhow::ensure!(alone.status == 200, "a chat with no agent: {alone}");
    let alone = alone.body["name"].as_str().unwrap_or("").to_string();
    let row = format!("[data-key={}]", js(&format!("chat:{alone}")));
    let listed = b.until(page, &format!("!!document.querySelector({})", js(&format!("#chats {row}"))), wait);
    let placed = b.eval(page, &section_of(&row))?;
    let heroes = b.eval(page, "[...document.querySelectorAll('#chats > [data-key^=\"agent:\"]')].map((h) => h.dataset.key)")?;
    let last_hero_before = b.eval(page, &format!("(() => {{ const rows = [...document.querySelectorAll('#chats > *')]; const i = rows.findIndex((r) => r.matches({})); return rows.slice(i + 1).some((r) => r.dataset.key?.startsWith('agent:')); }})()", js(&row)))?;
    s.ok(
        "a chat with none of their agents in it is listed under none of them: after every agent's chats, not under the first",
        listed && last_hero_before == false && heroes.as_array().and_then(|h| h.last()).is_some_and(|last| placed == *last || placed.is_null()) ,
        json!({ "placed": placed, "heroes": heroes }),
    );
    let r = shell(api, me.session, "PUT", &format!("/api/fragments/{alone}/archived"), Some(&json!({ "archived": true })), &[])?;
    anyhow::ensure!(r.status == 200, "the chat with no agent archived: {r}");
    let own = own_named(api, me.session, &own_chat)?;
    s.ok("the agent's own chat keeps its label, apart from the new ones", label_of(&own) == own_chat && label_of(&fresh) == format!("{own_chat}-2"), json!([own, fresh]));
    click_chat(b, page, reader_chat)?;
    b.until(page, "document.getElementById('chat-title').textContent === 'Reader'", wait);
    Ok(())
}

/// An app's window asked to load again before its status has answered
/// (Alex's review of PR 582). A fragment's frame names its origin in its
/// policy (`allow="… microphone <origin>"`) before it navigates (a policy
/// is read as a navigation starts): a Reload pressed while the shell
/// still asked the status for that origin navigated under the bare
/// policy, which names only the mint's origin, and the page stayed
/// refused the microphone. The shell knows each fragment's origin from
/// its own page now (its `fragment-origin` meta), with no request. Only a
/// chat's frame is lent the microphone since (the frames section,
/// `app_microphone`), so an app's window is sent under a policy that names
/// none. Valid: in a shell of its own, the app's status held, never
/// answered, its window opened and its Reload pressed, the frame is sent
/// at once, under a policy that lends no microphone, and its page is told
/// the microphone is denied (in this Chrome, whose fake would allow it).
fn app_policy_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let pane = format!("document.querySelector({})", js(&format!("#stack .pane[data-key=\"app:{app}\"]")));
    // the app's window elsewhere closed: its page here is the only one
    b.eval(page, &format!("({pane}?.querySelector('button[aria-label=Close]')?.click(), true)"))?;
    b.until(page, &format!("!{pane}"), wait);
    // its status held, never answered, from the page's start
    let hold = format!(
        "(() => {{ const real = window.fetch; window.__holding = false; window.fetch = async (url, o) => {{ if (window.__holding && String(url).includes({})) await new Promise(() => {{}}); return real(url, o); }}; }})();",
        js(&format!("/api/f/{app}/status"))
    );
    let shell = b.open_with_script(&format!("{}/", api.base), &hold)?;
    b.viewport(&shell, 1280, 860, false)?;
    let icon = format!("document.querySelector({})", js(&format!("#apps [data-key=\"app:{app}\"]")));
    let up = b.until(&shell, &format!("!document.getElementById('layout').hidden && !!{icon}"), wait);
    b.eval(&shell, &format!("(window.__holding = true, {icon}.click(), true)"))?;
    let opened = b.until(&shell, &format!("!!{pane}?.querySelector('iframe') && !!{pane}.querySelector('button[aria-label=Reload]')"), wait);
    // in the same task as the press: nothing it could have waited for came
    let sent = b.eval(&shell, &format!("(() => {{ {pane}.querySelector('button[aria-label=Reload]').click(); const f = {pane}.querySelector('iframe'); return {{ src: f.hasAttribute('src'), allow: f.allow }}; }})()"))?;
    // its clipboard lent at its own origin, the page it lands on (FIN-508)
    let named = sent["src"] == true && sent["allow"] == json!(format!("clipboard-write {}", api.site_origin(app)));
    let told = s.eventually(wait, || {
        let Ok(frame) = b.frame(app) else { return false };
        let state = b.eval(&frame, "navigator.permissions.query({ name: 'microphone' }).then((p) => p.state)");
        let _ = b.detach(frame);
        state.ok() == Some(json!("denied"))
    });
    s.ok(
        "an app's window opened and reloaded before its status answers loads at once, under a policy that lends it no microphone: its page is told the microphone is denied",
        up && opened && named && told,
        json!({ "up": up, "opened": opened, "sent": sent, "told": told }),
    );
    b.close(shell)?;
    Ok(())
}

/// The records of `chat` whose text is `text`.
fn said_in(api: &Api, me: &Person, chat: &str, text: &str) -> Vec<Value> {
    shell(api, me.session, "GET", &format!("/api/f/{chat}/channels/chat?after=0&limit=100"), None, &[])
        .map(|r| r.body["records"].as_array().into_iter().flatten().filter(|r| r["body"]["text"] == text).cloned().collect())
        .unwrap_or_default()
}

/// The person's new chats with any of their agents (`<agent>-chat-<n>`:
/// New chat names the open chat's agent, so a launch from the Reader's
/// chat makes one with the Reader).
fn new_chats(api: &Api, me: &Person) -> Vec<String> {
    let made = |n: &str| label_of(n).rsplit_once("-chat-").is_some_and(|(_, k)| k.parse::<u32>().is_ok());
    shell(api, me.session, "GET", "/api/fragments", None, &[])
        .map(|r| r.body["fragments"].as_array().into_iter().flatten().filter_map(|f| f["name"].as_str()).filter(|n| made(n)).map(str::to_string).collect())
        .unwrap_or_default()
}

/// The page's own animations (`Element.animate`: the launcher's closing,
/// 320 ms) 30 times as long, so a step can come while one runs
/// (`NORMAL_MOTION` puts them back).
const SLOW_MOTION: &str = "(() => { const real = window.__animate ??= Element.prototype.animate; \
    Element.prototype.animate = function (k, o) { return real.call(this, k, typeof o === 'number' ? o * 30 : { ...o, duration: (o?.duration ?? 0) * 30 }); }; return true; })()";
const NORMAL_MOTION: &str = "(Element.prototype.animate = window.__animate ?? Element.prototype.animate, true)";

/// Before the first agent exists, the launcher's words go to the first
/// chat's composer. Back to settings while its close still runs is the
/// person's newer view: no late compose opens the chat again, and the next
/// launcher opening keeps the words.
fn first_chat_late_ui(s: &mut Suite, b: &mut Browser, page: &Page, chat: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let opened = "document.getElementById('search-dialog').open";
    let closed = "!document.getElementById('search-dialog').open";
    let settings = "location.pathname === '/settings' && !document.getElementById('settings-page').hidden";
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let shown = b.until(page, settings, wait);
    open_row(b, page, chat, wait)?;
    b.eval(page, SLOW_MOTION)?;
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, opened, wait);
    let said = "Keep these words for the first chat, but stay where Back takes me";
    b.eval(page, &fill("#workspace-search", said))?;
    let offered = b.until(page, &format!("document.querySelector('#search-results .search-start')?.textContent.includes({})", js(&format!("Say it in {FIRST_CHAT}"))), wait);
    b.eval(page, "(document.getElementById('search-form').requestSubmit(), true)")?;
    let closing = b.eval(page, &format!("{opened} && document.getElementById('search-dialog').inert"))? == true;
    b.eval(page, "(history.back(), true)")?;
    let back = b.until(page, settings, wait);
    let finished = b.until(page, closed, wait);
    b.eval(page, NORMAL_MOTION)?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    let stayed = b.eval(page, &format!("{closed} && {settings}"))? == true;
    let where_now = b.eval(page, "({ path: location.pathname, settings: !document.getElementById('settings-page').hidden, title: document.getElementById('chat-title').textContent })")?;
    b.click(page, "#sidebar-new-chat")?;
    let kept = b.until(page, &format!("{opened} && document.getElementById('workspace-search').value === {}", js(said)), wait);
    b.eval(page, "(document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
    let dismissed = b.until(page, closed, wait);
    open_row(b, page, chat, wait)?;
    s.ok(
        "before the first agent exists, Back to settings while the launcher's first-chat handoff still closes does not reopen the chat; its next opening keeps the words",
        shown && open && offered && closing && back && finished && stayed && kept && dismissed,
        json!({ "closing": closing, "back": back, "stayed": stayed, "kept": kept, "where": where_now }),
    );
    Ok(())
}

/// A pending release may not discard a first-chat draft retained when Back
/// wins the handoff. Once the next launcher opening consumes it and the
/// person closes that opening, nothing of it remains to hold the release.
fn first_chat_release_ui(s: &mut Suite, api: &Api, b: &mut Browser) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let home = format!("{}/", api.base);
    let email = format!("shell-ui-first-chat-release-{}@e2e.test", crate::api::now_s());
    let session = api.sign_in(&email)?;
    b.set_cookie(&home, "fragment_session", &session)?;
    b.set_cookie(&home, RELEASE_COOKIE, "")?;
    let page = b.open_with_script(&home, r#"
      if (window === window.top) {
        const real = window.fetch.bind(window);
        window.fetch = async (url, options) => {
          if (url === '/api/computers' && options?.method === 'POST') {
            window.__computerRefused = true;
            return new Response(JSON.stringify({ message: 'setup refused for the test' }), { status: 503, headers: { 'content-type': 'application/json' } });
          }
          return real(url, options);
        };
      }
    "#)?;
    b.viewport(&page, 1280, 800, false)?;
    let made = b.until(&page, "document.querySelectorAll('#chats .chat-row').length === 1 && !!document.querySelector('#frames iframe') && window.__computerRefused === true", wait);
    let key = b.eval(&page, "document.querySelector('#chats .chat-row')?.dataset.key ?? ''")?;
    let chat = key.as_str().and_then(|k| k.strip_prefix("chat:")).unwrap_or("").to_string();
    let setup = s.eventually(wait, || b.eval_in_frame(&page, &chat, "!!document.querySelector('.setup-error')").ok() == Some(Value::Bool(true)));
    b.eval(&page, "(document.getElementById('settings').click(), true)")?;
    b.until(&page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden", wait);
    open_row(b, &page, &chat, wait)?;
    b.eval(&page, "(window.__release = 1, true)")?;
    b.eval(&page, SLOW_MOTION)?;
    b.click(&page, "#sidebar-new-chat")?;
    b.until(&page, "document.getElementById('search-dialog').open", wait);
    let said = "An interrupted first-chat draft holds the pending release";
    b.eval(&page, &fill("#workspace-search", said))?;
    let offered = b.until(&page, &format!("document.querySelector('#search-results .search-start')?.textContent.includes({})", js(&format!("Say it in {FIRST_CHAT}"))), wait);
    b.eval(&page, "(document.getElementById('search-form').requestSubmit(), true)")?;
    b.eval(&page, "(history.back(), true)")?;
    let back = b.until(&page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden", wait);
    let closed = b.until(&page, "!document.getElementById('search-dialog').open", wait);
    b.eval(&page, NORMAL_MOTION)?;

    let next = format!("e2e-first-chat-draft-{}", crate::api::now_s());
    b.set_cookie(&home, RELEASE_COOKIE, &next)?;
    b.eval(&page, &visibility("hidden"))?;
    let heard = b.until(&page, &format!("document.documentElement.dataset.releaseNext === {}", js(&next)), wait);
    std::thread::sleep(std::time::Duration::from_secs(1));
    let held = b.eval(&page, &format!("window.__release === 1 && document.querySelector('meta[name=fragment-release]')?.content !== {} && location.pathname === '/settings' && !document.getElementById('search-dialog').open", js(&next)))? == true;
    b.eval(&page, &visibility("visible"))?;
    b.click(&page, "#sidebar-new-chat")?;
    let consumed = b.until(&page, &format!("document.getElementById('search-dialog').open && document.getElementById('workspace-search').value === {}", js(said)), wait);
    b.eval(&page, "(document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
    let discarded = b.until(&page, "!document.getElementById('search-dialog').open", wait);
    b.eval(&page, &visibility("hidden"))?;
    let reloaded = b.until(&page, &format!("!window.__release && document.querySelector('meta[name=fragment-release]')?.content === {} && !document.getElementById('layout').hidden", js(&next)), wait);
    s.ok(
        "a pending release waits for an interrupted first-chat handoff's retained words; its next opening consumes them, closing that opening discards them, and the release then reloads",
        made && setup && offered && back && closed && heard && held && consumed && discarded && reloaded,
        json!({ "setup": setup, "back": back, "heard": heard, "held": held, "consumed": consumed, "discarded": discarded, "reloaded": reloaded }),
    );
    b.close(page)?;
    b.set_cookie(&home, RELEASE_COOKIE, "")?;
    Ok(())
}

/// A file pasted into the launcher's input, as the clipboard hands it
/// over: how many files the launcher holds then.
const PASTE_FILE: &str = "(() => { const d = new DataTransfer(); d.items.add(new File(['a list of atlases'], 'launch.txt', { type: 'text/plain' })); \
    document.getElementById('workspace-search').dispatchEvent(new ClipboardEvent('paste', { clipboardData: d, bubbles: true, cancelable: true })); return document.querySelectorAll('#search-files .search-file').length; })()";

/// What the launcher's send does late (Alex's review of #592). A chat's
/// page holding what no storage keeps is never loaded again under it: a
/// blank chat found again with a file chosen and not sent keeps it, as
/// does the chat the launcher opened, a file chosen there while the
/// launcher's own uploads, when that upload is refused (the launcher
/// opening again on its words and file; sent again from there, posted
/// there). And once the person gives the middle column another view while
/// the chat is made, its answer changes nothing on screen: another chat
/// opened, the message is still posted; settings, then Back, and the
/// making refused: a notice, the words in the launcher's next opening,
/// sent from there.
fn launch_late_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, reader_chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let own_chat = format!("{}-chat", me.first);
    let says = |chat: &str, text: &str| said_in(api, me, chat, text);
    let new_chats = || new_chats(api, me);
    let chips = |b: &mut Browser, chat: &str| b.eval_in_frame(page, chat, "document.querySelectorAll('#attachments .attachment-chip').length").unwrap_or(Value::Null);
    let shows = |chat: &str| format!("location.pathname === '/' && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(chat));
    let closed = "!document.getElementById('search-dialog').open";
    let opened = "document.getElementById('search-dialog').open";
    let submit = "(document.getElementById('search-form').requestSubmit(), true)";
    // its first message titles a chat: the launcher finds it blank no more
    let titled = |b: &mut Browser, chat: &str| b.until(page, &format!("(document.querySelector({})?.querySelector('.label')?.textContent ?? 'New chat') !== 'New chat'", js(&format!("#chats [data-key={}]", js(&format!("chat:{chat}"))))), wait);

    // a blank chat found again, a file chosen in it and not sent
    b.eval(page, TOLD)?;
    let blank = own_named(api, me.session, &format!("{own_chat}-3"))?;
    open_row(b, page, &blank, wait)?;
    let ready = s.eventually(wait, || b.eval_in_frame(page, &blank, COMPOSER_READY).ok() == Some(Value::Bool(true)));
    let picked = b.eval_in_frame(page, &blank, PICK_FILE)? == json!(1);
    // its page tells the shell it holds it
    let told = picked && b.until(page, &told_busy(&blank), wait);
    let said = "Which projection suits a classroom wall map best";
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, opened, wait);
    b.eval(page, &fill("#workspace-search", said))?;
    b.eval(page, submit)?;
    let posted = s.eventually(wait, || says(&blank, said).len() == 1);
    let shown = b.until(page, &format!("{closed} && {}", shows(&blank)), wait);
    let arrived = s.eventually(wait, || b.eval_in_frame(page, &blank, &format!("document.body.innerText.includes({})", js(said))).ok() == Some(Value::Bool(true)));
    let kept = chips(b, &blank);
    s.ok(
        "the launcher's message to a blank chat found again whose page holds a file chosen and not sent: posted there and the chat opened, its page as it was (the file still in its composer)",
        ready && picked && told && open && posted && shown && arrived && kept == json!(1),
        json!({ "chips": kept, "shows": open_chat(b, page) }),
    );
    anyhow::ensure!(b.eval_in_frame(page, &blank, REMOVE_FILE)? == true, "the blank chat's file taken out");
    anyhow::ensure!(titled(b, &blank), "the blank chat titled from its message");

    // the launcher's own file, its upload held; a file chosen in the chat it
    // opened meanwhile, before its page is first on screen (its frame held
    // off screen, as a page not yet drawn is: so before its hello, which
    // says what it holds then); then the upload refused, a deploy going
    // out (#769)
    let said = "Sort the attached atlases by the year each was printed";
    let before = new_chats();
    b.eval(page, FRAMES_OFF_SCREEN)?;
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, opened, wait);
    let pasted = b.eval(page, PASTE_FILE)? == json!(1);
    b.eval(page, &fill("#workspace-search", said))?;
    b.eval(page, &hold("PUT", "/blobs/[0-9a-f]{64}$", Hold::Request))?;
    b.eval(page, submit)?;
    let held = b.until(page, "!!window.__held.release", wait);
    // the chat made, once shown (the upload may be held before the shell
    // has read its list again and opened it)
    let made_shown = b.until(page, &format!("![...{}, ''].includes([...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment ?? '')", json!(before)), wait);
    let made = open_chat(b, page);
    let fresh = made_shown && !made.is_empty() && !before.contains(&made);
    let ready = fresh && s.eventually(wait, || b.eval_in_frame(page, &made, COMPOSER_READY).ok() == Some(Value::Bool(true)));
    let picked = ready && b.eval_in_frame(page, &made, PICK_FILE)? == json!(1);
    // its page tells the shell it holds it; then, on screen, its hello
    let told = picked && b.until(page, &told_busy(&made), wait);
    let unseen = b.eval(page, &told_hello(&made))? == false;
    b.eval(page, FRAMES_ON_SCREEN)?;
    let hello = b.until(page, &told_hello(&made), wait);
    b.eval(page, "(window.__held.release?.('deploying'), true)")?;
    let reopened = b.until(page, &format!("{opened} && document.getElementById('search-status').textContent === {}", js(&format!("Your message wasn't sent. {UPDATING}"))), wait);
    let seen = b.eval(page, "({ words: document.getElementById('workspace-search').value, files: document.querySelectorAll('#search-files .search-file').length, said: document.getElementById('search-status').textContent })")?;
    let _ = b.screenshot(page, &shots.join("launcher-upload-deploying.png"));
    let kept = if fresh { chips(b, &made) } else { Value::Null };
    let still = b.eval(page, &shows(&made))?;
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "a file chosen in the chat the launcher opened, before its page is first on screen, while the launcher's own file uploads, stays in its composer when a deploy refuses that upload; the launcher opens again over it on its words and file, saying it wasn't sent: Updating, no release named",
        open && pasted && held && fresh && picked && told && unseen && hello && reopened && seen["words"] == said && seen["files"] == 1 && kept == json!(1) && still == true,
        json!({ "made": made, "seen": seen, "chips": kept, "unseen": unseen, "told": b.eval(page, &format!("(window.__told ?? []).filter((t) => t[0] === {})", js(&made)))? }),
    );
    b.eval(page, submit)?;
    let posted = s.eventually(wait, || says(&made, said).first().is_some_and(|r| r["body"]["attachments"][0]["name"] == "launch.txt"));
    let shown = b.until(page, &format!("{closed} && {}", shows(&made)), wait);
    s.ok("sent again from there, it is posted to that chat with the launcher's file", posted && shown, json!(says(&made, said)));
    if fresh {
        anyhow::ensure!(b.eval_in_frame(page, &made, REMOVE_FILE)? == true, "the new chat's file taken out");
        anyhow::ensure!(titled(b, &made), "the new chat titled from its message");
    }

    // the chat's making held; another chat opened meanwhile; then made
    let said = "Name three atlases worth owning and say why";
    let before = new_chats();
    b.eval(page, &hold("POST", "^/api/fragments$", Hold::Request))?;
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, opened, wait);
    b.eval(page, &fill("#workspace-search", said))?;
    b.eval(page, submit)?;
    let held = b.until(page, &format!("{closed} && !!window.__held.release"), wait);
    open_row(b, page, reader_chat, wait)?;
    b.eval(page, "(window.__held.release?.(), true)")?;
    let made = s.eventually(wait, || new_chats().iter().any(|c| !before.contains(c) && says(c, said).len() == 1));
    let settled = b.until(page, HELD_SETTLED, wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    let stayed = b.eval(page, &format!("{closed} && {} && document.getElementById('chat-title').textContent === 'Reader'", shows(reader_chat)))?;
    s.ok(
        "another chat opened while the launcher's chat is made: the chat made and the message posted there, the person left where they went",
        open && held && made && settled && stayed == true,
        json!({ "shows": open_chat(b, page), "title": b.eval(page, "document.getElementById('chat-title').textContent")? }),
    );

    // held again; settings opened meanwhile, then Back; the making refused
    let said = "Find a printed atlas of the oceans from before 1900";
    let before = new_chats();
    b.eval(page, &hold("POST", "^/api/fragments$", Hold::Request))?;
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, opened, wait);
    b.eval(page, &fill("#workspace-search", said))?;
    b.eval(page, submit)?;
    let held = b.until(page, &format!("{closed} && !!window.__held.release"), wait);
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    let settings = b.until(page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden", wait);
    b.eval(page, "(history.back(), true)")?;
    let back = b.until(page, &shows(reader_chat), wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    let told = b.until(page, "!document.getElementById('notice').hidden && document.getElementById('notice').innerText.startsWith(\"Your message wasn't sent\")", wait);
    let settled = b.until(page, HELD_SETTLED, wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    let seen = b.eval(page, NOTICE_SEEN)?;
    let stayed = b.eval(page, &format!("{closed} && {}", shows(reader_chat)))?;
    s.ok(
        "settings, then Back, while the launcher's chat is made, and the making refused: the person stays where Back took them, the launcher closed, and a notice says the message wasn't sent",
        open && held && settings && back && told && settled && stayed == true && seen["ok"] == true,
        &seen,
    );
    b.click(page, "#sidebar-new-chat")?;
    let kept = b.until(page, &format!("{opened} && document.getElementById('workspace-search').value === {} && document.getElementById('search-status').textContent.includes(\"wasn't sent\")", js(said)), wait);
    b.eval(page, submit)?;
    // another chat than the Reader's on screen: the one it made
    let shown = b.until(page, &format!("{closed} && location.pathname === '/' && ((f) => !!f && f.dataset.fragment !== {})([...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden))", js(reader_chat)), wait);
    let made = open_chat(b, page);
    let posted = !before.contains(&made) && s.eventually(wait, || says(&made, said).len() == 1);
    s.ok("the launcher's next opening has its words, saying they weren't sent; sent from there, its chat opens with the message", kept && shown && posted, json!({ "made": made }));

    // titled from its message: the launcher finds it blank no more
    if !made.is_empty() {
        anyhow::ensure!(titled(b, &made), "{made} titled from its message");
    }

    // the making refused while the person stays in the Reader's chat (the
    // upload's and the post's refusals are above and in `new_chat_ui`): the
    // launcher opens again over it, its own recovery no view of theirs
    open_row(b, page, reader_chat, wait)?;
    let said = "Which atlas maps the old Silk Road best";
    let before = new_chats();
    b.eval(page, &hold("POST", "^/api/fragments$", Hold::Request))?;
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, opened, wait);
    b.eval(page, &fill("#workspace-search", said))?;
    b.eval(page, submit)?;
    let held = b.until(page, &format!("{closed} && !!window.__held.release"), wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    let reopened = b.until(page, &format!("{opened} && document.getElementById('workspace-search').value === {} && document.getElementById('search-status').textContent.includes(\"wasn't sent\") && {}", js(said), shows(reader_chat)), wait);
    let settled = b.until(page, HELD_SETTLED, wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    s.ok(
        "the launcher's chat not made while the person stays: the launcher opens again on its words, saying they weren't sent, over the chat they were in",
        open && held && reopened && settled && new_chats() == before,
        json!({ "shows": open_chat(b, page), "status": b.eval(page, "document.getElementById('search-status').textContent")? }),
    );
    b.eval(page, submit)?;
    let shown = b.until(page, &format!("{closed} && location.pathname === '/' && ((f) => !!f && f.dataset.fragment !== {})([...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden))", js(reader_chat)), wait);
    let made = open_chat(b, page);
    let posted = !before.contains(&made) && s.eventually(wait, || says(&made, said).len() == 1);
    s.ok("sent again from there, its chat is made and opens with the message", shown && posted, json!({ "made": made }));

    // titled from its message: the launcher finds it blank no more
    if !made.is_empty() {
        anyhow::ensure!(titled(b, &made), "{made} titled from its message");
    }

    // refused while the launcher still closes (slowed), and Back to settings
    // meanwhile: Back's view stands, the launcher stays closed, and a notice
    // says the message wasn't sent
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden", wait);
    open_row(b, page, reader_chat, wait)?;
    let said = "Which atlas shows the old trade winds";
    let before = new_chats();
    b.eval(page, SLOW_MOTION)?;
    b.eval(page, &hold("POST", "^/api/fragments$", Hold::Request))?;
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, opened, wait);
    b.eval(page, &fill("#workspace-search", said))?;
    b.eval(page, submit)?;
    let held = b.until(page, "!!window.__held.release", wait);
    b.eval(page, "(window.__held.release?.('refuse'), true)")?;
    // its recovery: the Reader's chat again, under the launcher still closing
    let recovered = b.until(page, &format!("{opened} && {}", shows(reader_chat)), wait);
    b.eval(page, "(history.back(), true)")?;
    let back = b.until(page, "location.pathname === '/settings' && !document.getElementById('settings-page').hidden", wait);
    let closing = b.eval(page, opened)? == true;
    let told = b.until(page, &format!("{closed} && !document.getElementById('notice').hidden && document.getElementById('notice').innerText.startsWith(\"Your message wasn't sent\")"), wait);
    let settled = b.until(page, HELD_SETTLED, wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    b.eval(page, NORMAL_MOTION)?;
    let seen = b.eval(page, NOTICE_SEEN)?;
    std::thread::sleep(std::time::Duration::from_millis(500));
    let stayed = b.eval(page, &format!("{closed} && location.pathname === '/settings'"))? == true;
    s.ok(
        "the launcher's chat not made, and Back to settings while the launcher still closes: the person stays in settings, the launcher closed, and a notice says the message wasn't sent",
        open && held && recovered && back && closing && told && settled && stayed && seen["ok"] == true && new_chats() == before,
        json!({ "recovered": recovered, "closing": closing, "told": told, "seen": seen }),
    );
    open_row(b, page, reader_chat, wait)?;
    b.click(page, "#sidebar-new-chat")?;
    let kept = b.until(page, &format!("{opened} && document.getElementById('workspace-search').value === {}", js(said)), wait);
    b.eval(page, submit)?;
    let shown = b.until(page, &format!("{closed} && location.pathname === '/' && ((f) => !!f && f.dataset.fragment !== {})([...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden))", js(reader_chat)), wait);
    let made = open_chat(b, page);
    let posted = !before.contains(&made) && s.eventually(wait, || says(&made, said).len() == 1);
    s.ok("and its next opening has the words, sent from there", kept && shown && posted, json!({ "made": made }));

    // titled from its message: the launcher finds it blank no more
    if !made.is_empty() {
        anyhow::ensure!(titled(b, &made), "{made} titled from its message");
    }

    // the Reader's chat again, as the sections after expect
    open_row(b, page, reader_chat, wait)?;
    b.until(page, "document.getElementById('chat-title').textContent === 'Reader'", wait);
    Ok(())
}

/// A chat's frame on screen, of a chat not in `before`: its name.
fn fresh_shown(b: &mut Browser, page: &Page, before: &[String]) -> Option<String> {
    let shown = open_chat(b, page);
    (!shown.is_empty() && !before.contains(&shown)).then_some(shown)
}

/// The launcher's Send pressed as a hand presses it (shell.css: its bead
/// grows under the pointer and gives under a press): pressed near its rim,
/// held until its glass has given all it gives, and let go there. Only the
/// bead moves: the button, what the press hits, keeps its box, so the
/// click is Send's. A button that shrank under such a press lost it to
/// what was beside it, and nothing was sent. Clicks on it are counted and
/// stopped before the form hears them, so no chat is made.
fn send_press_ui(s: &mut Suite, b: &mut Browser, page: &Page) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    anyhow::ensure!(b.until(page, "!document.getElementById('search-dialog').open", wait), "the launcher closed before Send's press");
    b.click(page, "#sidebar-new-chat")?;
    b.eval(page, &fill("#workspace-search", "Press Send near its rim"))?;
    // open, its words sendable, and done opening: its panel's way in
    // finished (it fills both ways, so it stays among its animations)
    let ready = b.until(
        page,
        "document.getElementById('search-dialog').open && !document.getElementById('search-send').disabled && document.querySelector('.search-panel').getAnimations().every((a) => a.playState === 'finished')",
        wait,
    );
    b.eval(
        page,
        "(() => { window.sendClicks = []; window.countSend = (e) => { const on = document.getElementById('search-send').contains(e.target); window.sendClicks.push(on); if (on) { e.preventDefault(); e.stopImmediatePropagation(); } }; addEventListener('click', window.countSend, true); return true; })()",
    )?;
    let boxed = "(() => { const r = document.getElementById('search-send').getBoundingClientRect(); return [r.x, r.y, r.width, r.height]; })()";
    // hovered (or pressed), every transition of its glass done, its box kept
    let still = |state: &str| {
        format!("(() => {{ const s = document.getElementById('search-send'); const done = s.matches(':{state}') && s.getAnimations({{ subtree: true }}).length === 0; if (done) window.sendBox = {boxed}; return done; }})()")
    };
    let rest = b.eval(page, boxed)?;
    let px = |v: &Value, i: usize| v[i].as_f64().unwrap_or(0.0);
    // near its rim: 97% of the way from its middle to its right edge
    let at = (px(&rest, 0) + px(&rest, 2) * (0.5 + 0.97 / 2.0), px(&rest, 1) + px(&rest, 3) / 2.0);
    b.pointer_at(page, at)?;
    let hovered = b.until(page, &still("hover"), wait);
    let held = b.press_held(page, at, &still("active"), wait)?;
    let pressed = b.eval(page, "window.sendBox")?;
    let clicks = b.eval(page, "window.sendClicks")?;
    b.eval(page, "(removeEventListener('click', window.countSend, true), true)")?;
    b.pointer_at(page, (1.0, 1.0))?;
    b.eval(page, &fill("#workspace-search", ""))?;
    b.eval(page, "(document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
    let closed = b.until(page, "!document.getElementById('search-dialog').open", wait);
    let kept = (0..4).all(|i| (px(&rest, i) - px(&pressed, i)).abs() < 0.01);
    s.ok(
        "a press on Send near its rim, held while its glass gives, still sends: the button keeps its box under the pointer as its bead gives",
        ready && hovered && held && kept && clicks == json!([true]) && closed,
        json!({ "at": [at.0, at.1], "rest": rest, "pressed": pressed, "hovered": hovered, "held": held, "clicks": clicks }),
    );
    Ok(())
}

/// The launcher as a person uses it. Its input
/// is one line at rest and as words are typed; Shift+Enter is a new line,
/// which it grows to, and a long prompt grows it to 200 px, then it
/// scrolls. Files dropped on it or pasted into it are chips under its words
/// (an image's with its picture): at most and none over what the platform
/// names (`limits` on the list, the fleet's own `UPLOAD_MAX_BYTES`), each
/// removable, and a draft of that opening only. Enter goes straight to the
/// new chat: the launcher closes and the chat shows while its message is on
/// its way, its page never showing a new chat's start (`?sent=1`), then
/// the message once it is posted.
fn launch_straight_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, reader_chat: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let opened = "document.getElementById('search-dialog').open";
    let closed = "!document.getElementById('search-dialog').open";
    let height = "document.getElementById('workspace-search').getBoundingClientRect().height";
    let chips = "document.querySelectorAll('#search-files .search-file').length";
    let status = "document.getElementById('search-status').textContent";

    // the input (the launcher closed first: a click on its open dialog's
    // backdrop would close it)
    anyhow::ensure!(b.until(page, closed, wait), "the launcher closed before its own checks");
    b.click(page, "#sidebar-new-chat")?;
    let open = b.until(page, &format!("{opened} && document.activeElement === document.getElementById('workspace-search')"), wait);
    let rest = b.eval(page, height)?;
    b.type_text(page, "Plan a week of dinners")?;
    let typed = b.eval(page, height)?;
    b.press(page, "Enter", true)?;
    b.type_text(page, "from what keeps in the freezer")?;
    let two = b.eval(page, height)?;
    let words = b.eval(page, "document.getElementById('workspace-search').value")?;
    b.eval(page, &fill("#workspace-search", &"one line of a long prompt\n".repeat(20)))?;
    let long = b.eval(page, "(() => { const i = document.getElementById('workspace-search'); const h = i.getBoundingClientRect().height; return { ok: Math.abs(h - 200) < 1 && i.scrollHeight > i.clientHeight, height: h }; })()")?;
    b.eval(page, &fill("#workspace-search", ""))?;
    let emptied = b.eval(page, height)?;
    let line = rest.as_f64().unwrap_or(0.0);
    let px = |v: &Value| v.as_f64().unwrap_or(-1.0);
    s.ok(
        "the launcher's input is one line at rest and as words are typed; Shift+Enter is a new line, which it grows to; a long prompt grows it to 200 px, then it scrolls; emptied, one line again",
        open && (40.0..=48.0).contains(&line) && px(&typed) == line && px(&two) > line && px(&two) < 200.0 && words == "Plan a week of dinners\nfrom what keeps in the freezer" && long["ok"] == true && px(&emptied) == line,
        json!({ "rest": rest, "typed": typed, "two": two, "words": words, "long": long, "emptied": emptied }),
    );

    // files: two dropped, an image among them; then more than a message
    // carries, and one over its bound, both as the platform names them
    // (the fleet's, not a zone's); one taken out
    let limits = shell(api, me.session, "GET", "/api/fragments", None, &[])?.body["limits"].clone();
    let (most, count) = (limits["uploadMaxBytes"].as_u64().unwrap_or(0), limits["filesPerMessage"].as_u64().unwrap_or(0));
    let past = format!("atlas.tiff is over {} MB, the most a chat takes.", (most as f64 / 1e6).round());
    let dropped = b.eval(
        page,
        "(() => { const d = new DataTransfer(); d.items.add(new File([new Uint8Array([137, 80, 78, 71, 13, 10, 26, 10])], 'map.png', { type: 'image/png' })); d.items.add(new File(['three atlases'], 'atlases.txt', { type: 'text/plain' })); \
          const dialog = document.getElementById('search-dialog'); const at = (type) => dialog.dispatchEvent(new DragEvent(type, { dataTransfer: d, bubbles: true, cancelable: true })); \
          at('dragenter'); at('dragover'); const said = dialog.classList.contains('dropping'); at('drop'); \
          const chips = [...document.querySelectorAll('#search-files .search-file')]; return { said, chips: chips.length, pictured: chips.filter((c) => !!c.querySelector('img')).length, after: dialog.classList.contains('dropping') }; })()",
    )?;
    let many = b.eval(
        page,
        &format!("(() => {{ const d = new DataTransfer(); for (let i = 0; i < {count} - 1; i++) d.items.add(new File([`atlas ${{i}}`], `atlas-${{i}}.txt`, {{ type: 'text/plain' }})); \
          document.getElementById('workspace-search').dispatchEvent(new ClipboardEvent('paste', {{ clipboardData: d, bubbles: true, cancelable: true }})); return {{ chips: {chips}, status: {status} }}; }})()"),
    )?;
    b.eval(page, "(document.querySelector('#search-files .search-file-remove')?.click(), true)")?;
    let big = b.eval(
        page,
        &format!("(() => {{ const d = new DataTransfer(); d.items.add(new File([new Uint8Array({most} + 1)], 'atlas.tiff', {{ type: 'image/tiff' }})); \
          document.getElementById('workspace-search').dispatchEvent(new ClipboardEvent('paste', {{ clipboardData: d, bubbles: true, cancelable: true }})); return {{ chips: {chips}, status: {status} }}; }})()"),
    )?;
    b.eval(page, "(document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
    b.until(page, closed, wait);
    b.click(page, "#sidebar-new-chat")?;
    b.until(page, opened, wait);
    let again = b.eval(page, &format!("({{ chips: {chips}, hidden: document.getElementById('search-files').hidden, status: {status} }})"))?;
    s.ok(
        "files dropped on the launcher show as chips under its words (an image's with its picture), at most as many as the platform names (saying so), none over its bound (saying so, in its number), each removable; closed, they are gone from its next opening",
        // a hosted run's bound is its deployment's (a zone's), not this fleet's
        (s.hosted() || limits["uploadMaxBytes"] == crate::UPLOAD_MAX_BYTES)
            && limits["filesPerMessage"] == fragment_proto::limits::FILES_PER_MESSAGE
            && dropped == json!({ "said": true, "chips": 2, "pictured": 1, "after": false })
            && many == json!({ "chips": count, "status": format!("A message carries at most {count} files.") })
            && big == json!({ "chips": count - 1, "status": past })
            && again == json!({ "chips": 0, "hidden": true, "status": "" }),
        json!({ "limits": limits, "dropped": dropped, "many": many, "big": big, "again": again }),
    );

    // Enter, its message held on the way: the new chat at once, never its start
    let said = "Plan a week of dinners from what keeps in the freezer";
    let before = new_chats(api, me);
    b.type_text(page, said)?;
    b.eval(page, &hold("POST", "/channels/chat$", Hold::Request))?;
    b.press(page, "Enter", false)?;
    let held = b.until(page, &format!("{closed} && !!window.__held.release && document.getElementById('chat-title').textContent === 'New chat' && location.pathname === '/'"), wait);
    let made = fresh_shown(b, page, &before).unwrap_or_default();
    let ready = !made.is_empty() && s.eventually(wait, || b.eval_in_frame(page, &made, COMPOSER_READY).ok() == Some(Value::Bool(true)));
    // its history read meanwhile (a fresh chat's start would show by now)
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let quiet = if ready { b.eval_in_frame(page, &made, "({ sent: new URLSearchParams(location.search).has('sent'), start: !!document.querySelector('#messages .empty'), messages: document.querySelectorAll('#messages .msg').length })")? } else { Value::Null };
    b.eval(page, "(window.__held.release?.(), true)")?;
    let shown = ready && s.eventually(wait, || b.eval_in_frame(page, &made, &format!("document.body.innerText.includes({})", js(said))).ok() == Some(Value::Bool(true)));
    let settled = b.until(page, HELD_SETTLED, wait);
    b.eval(page, "(window.__held.restore(), true)")?;
    let posted = ready && said_in(api, me, &made, said).len() == 1;
    let started = ready && b.eval_in_frame(page, &made, "!!document.querySelector('#messages .empty')")? == true;
    s.ok(
        "Enter goes straight to the new chat: the launcher closes and the chat shows while its message is on its way, its page showing no new chat's start; then the message, posted once, and still no start",
        held && ready && quiet == json!({ "sent": true, "start": false, "messages": 0 }) && shown && settled && posted && !started,
        json!({ "made": made, "page": quiet, "posted": posted, "started": started }),
    );

    open_row(b, page, reader_chat, wait)?;
    b.until(page, "document.getElementById('chat-title').textContent === 'Reader'", wait);
    Ok(())
}

/// The launcher's grown input and Send in the visual viewport, and its
/// file region's own scroll: the panel, Send and a removal's boxes and what
/// a press at their middles reaches.
const LAUNCHER_GEOMETRY: &str = "(() => { const panel = document.querySelector('.search-panel'); const input = document.getElementById('workspace-search'); const send = document.getElementById('search-send'); const files = document.getElementById('search-files'); \
    const p = panel.getBoundingClientRect(); const s = send.getBoundingClientRect(); const at = document.elementFromPoint(s.left + s.width / 2, s.top + s.height / 2); const inside = (r) => r.width > 0 && r.height > 0 && r.left >= 0 && r.top >= 0 && r.right <= innerWidth + 1 && r.bottom <= innerHeight + 1; \
    return { ok: inside(p) && inside(s) && s.top >= p.top && s.bottom <= p.bottom && (at === send || send.contains(at)) && input.scrollHeight > input.clientHeight, panel: [p.left, p.top, p.right, p.bottom], send: [s.left, s.top, s.right, s.bottom], \
      input: { height: input.getBoundingClientRect().height, client: input.clientHeight, scroll: input.scrollHeight, max: getComputedStyle(input).maxHeight }, files: files.hidden ? null : { client: files.clientHeight, scroll: files.scrollHeight }, viewport: [innerWidth, innerHeight, visualViewport.height] }; })()";

/// A launcher's status, wholly inside its panel and the visual viewport,
/// with what a look at its middle reaches.
const LAUNCHER_STATUS_GEOMETRY: &str = "(() => { const status = document.getElementById('search-status'); const p = document.querySelector('.search-panel').getBoundingClientRect(); const r = status.getBoundingClientRect(); const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); \
    return { ok: status.checkVisibility() && r.width > 0 && r.height > 0 && r.left >= p.left && r.right <= p.right + 1 && r.top >= p.top && r.bottom <= p.bottom + 1 && r.top >= 0 && r.bottom <= innerHeight + 1 && (at === status || status.contains(at)), text: status.textContent, status: [r.left, r.top, r.right, r.bottom], panel: [p.left, p.top, p.right, p.bottom], hit: at?.tagName ?? null }; })()";

/// A keyboard-height visual viewport bounds an already-grown prompt, so its
/// Send stays on screen and hit-testable. At 320×800, eight long filenames
/// shrink their own region and scroll: every removal can be brought on
/// screen and pressed with a real mouse click.
/// The launcher's Knowledge (FIN-238, decision 6: the launcher searches
/// across brains): words typed also ask the person's brains and Session
/// Archive as one (`POST /api/search`). Invalid: with none, no question is
/// asked and no Knowledge shows; an archived brain is never asked. Valid: a
/// brain's page holding the words shows under Knowledge (its title and
/// section, its snippet, the brain's name), and pressed opens the brain at
/// that page. Failure: the fan-out refused, Knowledge says so alone and the
/// start row stays; and an answer that came though a fragment of it failed
/// (Alex on #885) names that fragment, beside the hits of the rest, or
/// alone, never as nothing found; one searched and holding nothing shows
/// no Knowledge. Replay: a page matched in two sections is one row, its
/// other section counted, and a brain with no index yet is named quietly
/// (the Session Archive's rehearsal).
fn knowledge_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    // what the page asks of `POST /api/search`, each body kept
    const ASKS: &str = "(() => { if (window.__knowledge) return true; window.__knowledge = []; window.__answers = []; const real = window.fetch; window.fetch = async (url, o) => { const r = await real(url, o); \
        if (url === '/api/search' && o?.method === 'POST') { window.__knowledge.push(JSON.parse(o.body)); r.clone().json().then((a) => window.__answers.push(a), () => window.__answers.push(null)); } return r; }; return true; })()";
    // the next knowledge answer as the platform gives it, `change` (a
    // function of it) done to it first: a fragment of it failing
    let doctor_once = |change: &str| format!("(() => {{ const real = window.fetch; window.fetch = async (url, o) => {{ if (url !== '/api/search' || o?.method !== 'POST') return real(url, o); window.fetch = real; \
        const a = await (await real(url, o)).json(); ({change})(a); return new Response(JSON.stringify(a), {{ status: 200, headers: {{ 'content-type': 'application/json' }} }}); }}; return true; }})()");
    let launch = |b: &mut Browser, words: &str| -> Result<bool> {
        b.eval(page, "(document.getElementById('search-dialog').open && document.getElementById('search-dialog').close(), true)")?;
        b.eval(page, "(document.getElementById('sidebar-new-chat').click(), true)")?;
        let open = b.until(page, "document.getElementById('search-dialog').open", wait);
        b.eval(page, &fill("#workspace-search", words))?;
        Ok(open)
    };
    b.eval(page, ASKS)?;
    // none of theirs: nothing asked, no Knowledge
    let listed = shell(api, me.session, "GET", "/api/fragments", None, &[])?;
    let theirs: Vec<String> = listed.body["fragments"].as_array().into_iter().flatten().filter(|f| (f["kind"] == "brain" || f["kind"] == "sessions") && f["archived"] != true).filter_map(|f| f["name"].as_str().map(str::to_string)).collect();
    if theirs.is_empty() {
        launch(b, "ferry timetable")?;
        std::thread::sleep(std::time::Duration::from_millis(1200));
        let none = b.eval(page, "window.__knowledge.length === 0 && !document.querySelector('.search-known')")?;
        s.ok("with no brain or Session Archive of theirs, typing asks no knowledge question and shows no Knowledge", none == true, b.eval(page, "window.__knowledge")?);
    }
    // a brain, its page in its own index (as its sync writes one), and an archived one
    let brain = |label: &str, title: &str| -> Result<String> {
        let r = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": format!("{}-{label}", me.first), "template": "brain", "title": title })), &[])?;
        anyhow::ensure!(r.status == 200, "the brain {title} was not made: {}", r.text);
        Ok(r.body["name"].as_str().unwrap_or_default().to_string())
    };
    let notes = brain("notes", "Field notes")?;
    let old = brain("old", "Old notes")?;
    let text = "# Ferry timetable\n\n## Winter\n\nThe ferry timetable changes in November: two crossings a day.\n";
    let wrote = shell(api, me.session, "POST", &format!("/api/f/{notes}/files"), Some(&json!({ "files": [{ "path": "wiki/ferry.md", "text": text }] })), &[])?;
    let page_at = json!({ "source": "wiki/ferry.md", "revision": "r1", "title": "Ferry timetable", "sections": [{ "id": "s1", "heading": "Winter", "text": "The ferry timetable changes in November: two crossings a day." }] });
    let upserts = [&notes, &old].iter().map(|n| shell(api, me.session, "POST", &format!("/api/f/{n}/search/upsert"), Some(&page_at), &[]).map(|r| r.status)).collect::<Result<Vec<_>>>()?;
    // both on the dock (the shell's list has them), then the old one archived
    // and off it: the shell knows it archived before anything is typed, so
    // the question never asks it for a list a step behind
    let docked = |name: &str| format!("!!document.querySelector('#apps [data-key=\"app:{name}\"]')");
    let listed = b.until(page, &format!("{} && {}", docked(&notes), docked(&old)), wait);
    shell(api, me.session, "PUT", &format!("/api/fragments/{old}/archived"), Some(&json!({ "archived": true })), &[])?;
    let known = b.until(page, &format!("{} && !{}", docked(&notes), docked(&old)), wait);
    anyhow::ensure!(wrote.status == 200 && upserts == vec![200, 200] && listed && known, "the brains' pages were not written, or the shell's list missed them: {} {upserts:?} {listed} {known}", wrote.text);
    b.eval(page, "(window.__knowledge = [], true)")?;
    let open = launch(b, "ferry timetable")?;
    let row = format!(".search-known [data-fragment={}][data-source=\"wiki/ferry.md\"]", js(&notes));
    let shown = b.until(page, &format!("!!document.querySelector({})", js(&row)), wait);
    let seen = b.eval(page, &format!("(() => {{ const r = document.querySelector({}); return r && {{ label: r.querySelector('.label')?.textContent, snippet: r.querySelector('.agent-preview')?.textContent, from: r.querySelector('.meta')?.textContent, heading: document.querySelector('.search-known h3')?.textContent }}; }})()", js(&row)))?;
    let asked = b.eval(page, "window.__knowledge.at(-1) ?? null")?;
    let _ = b.screenshot(page, &shots.join("desktop-launcher-knowledge.png"));
    let ins: Vec<&str> = asked["in"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    s.ok(
        "typing asks their brains (never an archived one) as one, and a page holding the words shows under Knowledge: its title and section, its snippet, its brain",
        open && shown && seen["heading"] == "Knowledge" && seen["label"] == "Ferry timetable › Winter" && seen["snippet"].as_str().is_some_and(|t| t.contains("ferry")) && seen["from"] == "Field notes" && ins.contains(&notes.as_str()) && !ins.contains(&old.as_str()) && asked["q"] == "ferry timetable",
        json!({ "seen": seen, "asked": asked }),
    );
    // pressed: the brain, in the desktop, at that page
    b.eval(page, &format!("(document.querySelector({}).click(), true)", js(&row)))?;
    let pane = format!("#stack .pane[data-key={}] iframe", js(&format!("app:{notes}")));
    let framed = b.until(page, &format!("!document.getElementById('search-dialog').open && (document.querySelector({})?.src ?? '').includes(encodeURIComponent('/#/' + encodeURIComponent('wiki/ferry.md')))", js(&pane)), wait);
    // its page is the files view (FIN-372), which draws a page in its reader
    let at_page = s.eventually(wait, || b.eval_in_frame(page, &notes, "document.querySelector('#reader .doc h1')?.textContent ?? ''").ok().is_some_and(|t| t.as_str() == Some("Ferry timetable")));
    s.ok("a Knowledge hit pressed opens its brain in the desktop, at that page", framed && at_page, b.eval(page, &format!("document.querySelector({})?.src ?? null", js(&pane)))?);
    // the fan-out refused: Knowledge says so, alone
    b.eval(page, &refuse_once("POST", "^/api/search$"))?;
    launch(b, "ferry crossings")?;
    let failed = b.until(page, "document.querySelector('.search-known-failed')?.textContent.startsWith('Not searched')", wait);
    // a new chat is still the arrow's (launcher.js `sayWhom`)
    let rest = b.eval(page, "!document.getElementById('search-send').disabled && document.getElementById('search-send').getAttribute('aria-label').startsWith('Start a new chat with') && document.getElementById('search-status').textContent === ''")?;
    s.ok("the knowledge question refused, Knowledge says it was not searched and the rest stands", failed && rest == true, b.eval(page, "document.getElementById('search-results').innerText")?);
    // the answer came, a fragment of it failed: the hits, and that one named
    b.eval(page, &doctor_once(&format!("(a) => a.fragments.push({{ name: {}, state: 'failed', message: 'the index did not answer' }})", js(&old))))?;
    launch(b, "ferry timetable")?;
    let mixed = b.until(page, &format!("!!document.querySelector({}) && document.querySelector('.search-known-failed')?.textContent === 'Not searched: Old notes'", js(&row)), wait);
    s.ok("an answer that came though one fragment failed shows the others' hits and names the one not searched", mixed, b.eval(page, "document.getElementById('search-results').innerText")?);
    // a page matched in two sections, and a brain with no index yet: one row, the other section counted, that brain named
    b.eval(page, &doctor_once(&format!("(a) => {{ const h = a.results.find((r) => r.fragment === {} && r.source === 'wiki/ferry.md'); a.results.push({{ ...h, snippet: 'its other section' }}); a.fragments.push({{ name: {}, state: 'no_index' }}); }}", js(&notes), js(&old))))?;
    launch(b, "ferry timetable")?;
    let grouped = b.until(page, &format!("document.querySelectorAll({0}).length === 1 && document.querySelector({0} + ' .search-known-more')?.textContent === '+1 more on this page' && [...document.querySelectorAll('.search-known-failed')].some((p) => p.textContent === 'Not indexed yet: Old notes')", js(&row)), wait);
    s.ok("a page matched in two sections shows once, the other counted, and a brain with no index yet is named as not indexed yet", grouped, b.eval(page, "document.getElementById('search-results').innerText")?);
    // every fragment of it failed: no hits, each named, never nothing found
    b.eval(page, &doctor_once("(a) => { a.results = []; a.fragments = a.fragments.map((f) => ({ ...f, state: 'failed', message: 'the index did not answer' })); }"))?;
    launch(b, "ferry timetable")?;
    let all_failed = b.until(page, "document.querySelector('.search-known-failed')?.textContent === 'Not searched: Field notes' && !document.querySelector('.search-known .search-result')", wait);
    let not_none = b.eval(page, "document.getElementById('search-status').textContent !== 'Nothing found.'")?;
    s.ok("an answer whose every fragment failed names them as not searched, no hits, and never says nothing was found", all_failed && not_none == true, b.eval(page, "document.getElementById('search-results').innerText")?);
    // every fragment searched, none holding the words (the meaning leg finds
    // the nearest whatever is asked, so the answer is made so): no Knowledge
    let answered = b.eval(page, "window.__answers.length")?.as_u64().unwrap_or(0);
    b.eval(page, &doctor_once("(a) => { a.results = []; }"))?;
    launch(b, "ferry timetable")?;
    let came = b.until(page, &format!("window.__answers.length > {answered}"), wait);
    std::thread::sleep(std::time::Duration::from_millis(300));
    let quiet = b.eval(page, "(() => { const a = window.__answers.at(-1); return a?.fragments.every((f) => f.state === 'searched') && !document.querySelector('.search-known'); })()")?;
    s.ok("an answer every fragment searched with no hits shows no Knowledge", came && quiet == true, b.eval(page, "window.__answers.at(-1)?.fragments ?? null")?);
    b.eval(page, "(document.getElementById('search-dialog').close(), true)")?;
    // the brains go, so the desktop is as the steps after it expect: empty
    for name in [&notes, &old] {
        let gone = shell(api, me.session, "DELETE", &format!("/api/f/{name}"), None, &[])?;
        anyhow::ensure!(gone.status == 200, "{name} was not deleted: {}", gone.text);
    }
    let pane_gone = format!("#stack .pane[data-key={}] .pane-action[aria-label=\"Close\"]", js(&format!("app:{notes}")));
    b.eval(page, &format!("(document.querySelector({})?.click(), true)", js(&pane_gone)))?;
    anyhow::ensure!(b.until(page, &format!("!document.querySelector('#apps [data-key=\"app:{notes}\"]')"), wait), "the deleted brain stayed on the dock");
    Ok(())
}

fn launch_geometry_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    // one file past what the platform names (`limits` on the list)
    let most = shell(api, me.session, "GET", "/api/fragments", None, &[])?.body["limits"]["uploadMaxBytes"].as_u64().context("the list names its upload bound")?;
    let past = format!("atlas.tiff is over {} MB, the most a chat takes.", (most as f64 / 1e6).round());
    let opened = "document.getElementById('search-dialog').open";
    let closed = "!document.getElementById('search-dialog').open";
    b.viewport(page, 320, 800, true)?;
    anyhow::ensure!(b.until(page, closed, wait), "the launcher closed before its geometry checks");
    b.eval(page, "(document.getElementById('sidebar-new-chat').click(), true)")?;
    let open = b.until(page, opened, wait);
    b.eval(page, &fill("#workspace-search", &"one line of a long prompt\n".repeat(20)))?;
    b.viewport(page, 320, 300, true)?;
    let shrunk = b.until(page, "visualViewport.height === 300 && document.documentElement.style.getPropertyValue('--viewport-height') === '300px'", wait);
    let keyboard = b.eval(page, LAUNCHER_GEOMETRY)?;
    let _ = b.screenshot(page, &shots.join("phone-300-launcher.png"));
    s.ok(
        "at a 300 px visual viewport, an already-grown prompt is bounded by the room above the keyboard: the panel and Send stay on screen, and a press at Send's middle reaches it",
        open && shrunk && keyboard["ok"] == true,
        &keyboard,
    );

    b.eval(page, &refuse_once("POST", "^/api/fragments$"))?;
    b.eval(page, "(document.getElementById('search-form').requestSubmit(), true)")?;
    let failed = b.until(page, &format!("{opened} && document.getElementById('search-status').textContent.includes(\"wasn't sent\")"), wait);
    let failed_send = b.eval(page, LAUNCHER_GEOMETRY)?;
    let failed_status = b.eval(page, LAUNCHER_STATUS_GEOMETRY)?;
    let _ = b.screenshot(page, &shots.join("phone-300-launcher-send-failed.png"));
    s.ok(
        "at a 300 px visual viewport, a long prompt's failed send keeps its whole error and Send inside the panel, both hit-testable",
        failed && failed_send["ok"] == true && failed_status["ok"] == true,
        json!({ "send": failed_send, "status": failed_status }),
    );
    b.eval(
        page,
        &format!("(() => {{ const d = new DataTransfer(); d.items.add(new File([new Uint8Array({most} + 1)], 'atlas.tiff', {{ type: 'image/tiff' }})); \
          document.getElementById('workspace-search').dispatchEvent(new ClipboardEvent('paste', {{ clipboardData: d, bubbles: true, cancelable: true }})); return true; }})()"),
    )?;
    let rejected = b.until(page, &format!("document.getElementById('search-status').textContent === {}", json!(past)), wait);
    let rejected_send = b.eval(page, LAUNCHER_GEOMETRY)?;
    let rejected_status = b.eval(page, LAUNCHER_STATUS_GEOMETRY)?;
    let _ = b.screenshot(page, &shots.join("phone-300-launcher-file-rejected.png"));
    s.ok(
        "at a 300 px visual viewport, an attachment rejection over a long prompt keeps its whole error and Send inside the panel, both hit-testable",
        rejected && rejected_send["ok"] == true && rejected_status["ok"] == true,
        json!({ "send": rejected_send, "status": rejected_status }),
    );

    b.viewport(page, 320, 800, true)?;
    b.reload(page)?;
    let grown = b.until(page, &format!("visualViewport.height === 800 && document.documentElement.style.getPropertyValue('--viewport-height') === '800px' && {closed} && !!document.querySelector('#frames iframe:not([hidden])')"), wait);
    b.eval(page, "(document.getElementById('sidebar-new-chat').click(), true)")?;
    let reopened = b.until(page, opened, wait);
    b.eval(page, &fill("#workspace-search", &"one line of a long prompt\n".repeat(20)))?;
    let names: Vec<String> = (0..8).map(|i| format!("atlas-{i}-with-a-very-long-filename-that-still-leaves-its-removal-reachable.txt")).collect();
    let pasted = b.eval(
        page,
        &format!("(() => {{ const d = new DataTransfer(); for (const name of {}) d.items.add(new File(['atlas'], name, {{ type: 'text/plain' }})); \
          document.getElementById('workspace-search').dispatchEvent(new ClipboardEvent('paste', {{ clipboardData: d, bubbles: true, cancelable: true }})); return document.querySelectorAll('#search-files .search-file').length; }})()", serde_json::to_string(&names)?),
    )? == json!(8);
    let many = b.eval(page, LAUNCHER_GEOMETRY)?;
    let scrolls = many["files"]["client"].as_f64().zip(many["files"]["scroll"].as_f64()).is_some_and(|(client, scroll)| scroll > client);
    let _ = b.screenshot(page, &shots.join("phone-320-launcher-eight-files.png"));
    s.ok(
        "at 320×800, eight long filenames leave Send visible and hit-testable, and their own region shrinks and scrolls instead of putting removals beyond the panel",
        grown && reopened && pasted && many["ok"] == true && scrolls,
        &many,
    );
    let mut reachable = true;
    let mut removals = Vec::new();
    for (i, name) in names.iter().enumerate() {
        let selector = format!("#search-files .search-file-remove[aria-label={}]", js(&format!("Remove {name}")));
        let seen = b.eval(
            page,
            &format!("(() => {{ const b = document.querySelector({}); if (!b) return {{ ok: false }}; b.scrollIntoView({{ block: 'nearest' }}); const f = document.getElementById('search-files').getBoundingClientRect(); const r = b.getBoundingClientRect(); const at = document.elementFromPoint(r.left + r.width / 2, r.top + r.height / 2); \
              return {{ ok: r.left >= 0 && r.right <= innerWidth + 1 && r.top >= f.top - 1 && r.bottom <= f.bottom + 1 && (at === b || b.contains(at)), button: [r.left, r.top, r.right, r.bottom], files: [f.left, f.top, f.right, f.bottom], hit: at?.tagName ?? null }}; }})()", js(&selector)),
        )?;
        b.click(page, &selector)?;
        let left = b.eval(page, "document.querySelectorAll('#search-files .search-file').length")?;
        reachable &= seen["ok"] == true && left == json!(7 - i);
        removals.push(json!({ "name": name, "seen": seen, "left": left }));
    }
    let empty = b.eval(page, "document.querySelectorAll('#search-files .search-file').length === 0 && document.getElementById('search-files').hidden")? == true;
    s.ok("each of the eight long filenames' removals scrolls into reach and a real mouse click removes it", reachable && empty, json!(removals));
    b.eval(page, "(document.getElementById('search-dialog').dispatchEvent(new Event('cancel')), true)")?;
    b.until(page, closed, wait);
    b.viewport(page, 1280, 800, false)?;
    Ok(())
}

/// What the icon checks read of the page (`window.__icons`): the sheet,
/// its picks, the dock's art for the app (`DOCK`), an image's pixels drawn
/// 32×32 (which picture it is, as these checks tell them apart: `null`
/// while it is not loaded), and the sheet's state as a person sees it.
const ICON_PROBE: &str = "(window.__icons = {
  sheet: () => document.querySelector('dialog.icon-sheet'),
  picks: () => [...document.querySelectorAll('dialog.icon-sheet .icon-pick')],
  dock: () => document.querySelector(DOCK),
  dockArt: () => __icons.dock()?.querySelector('.dock-art .app-picture') ?? null,
  px: (img) => { if (!img?.complete || !img.naturalWidth) return null; const c = document.createElement('canvas'); c.width = c.height = 32; const g = c.getContext('2d'); g.drawImage(img, 0, 0, 32, 32); return g.getImageData(0, 0, 32, 32).data.join(); },
  pickPx: (i) => __icons.px(__icons.picks()[i]?.querySelector('img')),
  dockPx: () => __icons.px(__icons.dockArt()?.querySelector('img')),
  currentPx: () => __icons.px(__icons.sheet()?.querySelector('.icon-current img')),
  pixelsMatch: async (art, path) => {
    const img = art?.querySelector('img');
    if (!img?.complete || !img.naturalWidth) return false;
    const r = await fetch(path, { headers: { 'x-fragment-shell': '1' }, credentials: 'same-origin', cache: 'no-store' });
    if (!r.ok) return false;
    const expected = document.createElement('img');
    const url = URL.createObjectURL(await r.blob());
    expected.src = url;
    try {
      await expected.decode();
      const px = __icons.px(expected);
      return px !== null && px === __icons.px(img);
    } finally {
      URL.revokeObjectURL(url);
    }
  },
  state: () => {
    const d = __icons.sheet();
    const q = (s) => d?.querySelector(s);
    const art = __icons.dockArt();
    return {
      open: !!d?.open,
      picked: __icons.picks().map((b) => b.classList.contains('picked')),
      disabled: __icons.picks().map((b) => b.disabled),
      upload: q('.icon-upload')?.disabled ?? null,
      remove: q('.icon-remove') ? { hidden: q('.icon-remove').hidden, disabled: q('.icon-remove').disabled } : null,
      said: q('.icon-said') && !q('.icon-said').hidden ? q('.icon-said').textContent : null,
      role: q('.icon-said')?.getAttribute('role') ?? null,
      current: q('.icon-current img') ? 'picture' : 'glyph',
      dock: art ? (art.querySelector('img') ? 'picture' : 'glyph') : 'none',
    };
  },
}, true)";

/// An app's icon as its owner makes one in the shell (docs/api.md, Icons;
/// the Workers AI fake draws them, local Images fits uploads): its
/// window's More, Icon…, Make icons, four to pick from. A pick is shown
/// kept only once the platform kept it; one write goes at a time, every
/// other control disabled until it answers, in that sheet and in one
/// reopened meanwhile; a write that fails says why in the sheet, and
/// nothing once the sheet is closed. An icon read that fails is read again
/// at the next draw, and the dock shows the newest icon when the list
/// moves on while an older one is still being read. Remove, and its glyph
/// is back. The app's window is open. Held writes and reads are the
/// browser's (`Browser::hold`), refused ones its own (`Browser::block`).
fn icon_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(60);
    let dock = format!("document.querySelector({})", js(&format!("#apps [data-key=\"app:{app}\"]")));
    // the probe stays on the page for the checks after these (a deploy's
    // refused upload reads the sheet through it)
    b.eval(page, &ICON_PROBE.replace("DOCK", &js(&format!("#apps [data-key=\"app:{app}\"]"))))?;
    if !s.makes_icons() {
        s.skip_icon("an app's icon in its window's sheet: four made to pick from, a pick kept and read again, one write at a time, failures said in the sheet, on a phone, the dock's newest icon, an upload while Remove waits, and Remove");
        return Ok(());
    }
    let item = "[...document.querySelectorAll('#menu [role=menuitem]')].find((b) => b.textContent === 'Icon…')";
    let open_sheet = |b: &mut Browser| -> Result<bool> {
        b.eval(page, "([...document.querySelectorAll('#stack .pane button[aria-label=More]')].pop()?.click(), true)")?;
        let offered = b.until(page, &format!("!!{item}"), wait);
        b.eval(page, &format!("({item}?.click(), true)"))?;
        Ok(offered && b.until(page, "!!document.querySelector('dialog.icon-sheet[open]')", wait))
    };
    let click = |b: &mut Browser, what: &str| b.eval(page, &format!("({what}?.click(), true)"));
    let pick = |i: usize| format!("__icons.picks()[{i}]");
    let (upload_input, remove, done) = ("dialog.icon-sheet input[type=file]", "__icons.sheet()?.querySelector('.icon-remove')", "__icons.sheet()?.querySelector('.icon-done')");
    let settle = |b: &mut Browser, ms: u64| b.eval(page, &format!("new Promise((r) => setTimeout(() => r(true), {ms}))"));
    let state = |b: &mut Browser| b.eval(page, "__icons.state()");
    let held = |s: &Suite, b: &mut Browser, n: usize| s.eventually(wait, || b.held(page).is_ok_and(|h| h.len() == n));
    // its writes (a PUT, a DELETE) and its reads (`?v=`), by their URLs
    let writes = format!("*/api/f/{app}/icon");
    let reads = format!("*/api/f/{app}/icon?v=*");
    let photo = shots.join("icon-photo.jpg");
    std::fs::write(&photo, super::icons::photo())?;
    let blue = shots.join("icon-blue.png");
    std::fs::write(&blue, super::faces::blue())?;
    let words = shots.join("icon-words.txt");
    std::fs::write(&words, "hello, I am no picture")?;

    let sheet = open_sheet(b)?;
    b.eval(page, "(document.querySelector('dialog.icon-sheet .icon-make button[type=submit]')?.click(), true)")?;
    let picks = "[...document.querySelectorAll('dialog.icon-sheet .icon-pick img')]";
    let four = b.until(page, &format!("{picks}.length === 4 && {picks}.every((i) => i.complete && i.naturalWidth === 256 && i.naturalHeight === 256)"), wait);
    s.ok(
        "an app's owner opens its window's More, Icon…, and makes icons: four to pick from, each 256×256",
        sheet && four,
        b.eval(page, "document.querySelector('dialog.icon-sheet')?.innerText ?? null")?,
    );
    let _ = b.screenshot(page, &shots.join("icon-sheet.png"));

    // a pick kept while its icon cannot be read: the glyph stays, and the
    // next draw (the same pick kept again) reads it again, with no reload
    b.block(page, &[&reads])?;
    click(b, &pick(0))?;
    let kept = b.until(page, "__icons.state().picked[0] && __icons.state().dock !== 'none'", wait);
    settle(b, 600)?;
    let unread = state(b)?;
    s.ok(
        "a pick kept while its icon cannot be read: shown kept, saying nothing, and the dock and the sheet keep its glyph",
        kept && unread["dock"] == "glyph" && unread["current"] == "glyph" && unread["said"].is_null(),
        &unread,
    );
    b.block(page, &[])?;
    // app-icon.js reads a failed icon again no sooner than RETRY_MS (2 s) after
    std::thread::sleep(std::time::Duration::from_millis(2200));
    click(b, &pick(0))?;
    let healed = b.until(
        page,
        &format!("(() => {{ const d = {dock}; const i = __icons.dockArt()?.querySelector('img'); return !!i && i.src.startsWith('blob:') && i.naturalWidth === 256 && !d.querySelector('.app-icon') && __icons.dockPx() === __icons.pickPx(0) && __icons.currentPx() === __icons.dockPx(); }})()"),
        wait,
    );
    s.ok(
        "read again at the next draw (the same pick kept again), with no reload, it is the app's icon in the dock and the sheet: the object on nothing, no tile, read as a blob URL",
        healed,
        json!({ "state": state(b)?, "dock": b.eval(page, &format!("{dock}?.querySelector('.dock-art')?.outerHTML.slice(0, 300) ?? null"))? }),
    );

    // one write at a time: a pick held unanswered
    let x = b.eval(page, "__icons.picks().findIndex((_, i) => i > 0 && __icons.pickPx(i) !== __icons.pickPx(0))")?.as_u64().unwrap_or(0) as usize;
    anyhow::ensure!(x > 0, "two of the four candidates differ");
    b.hold(page, &[&writes])?;
    click(b, &pick(x))?;
    let one = held(s, b, 1);
    let waiting = state(b)?;
    let others = if x == 1 { 2 } else { 1 };
    click(b, &pick(others))?;
    b.choose_files(page, upload_input, &[&photo])?;
    settle(b, 400)?;
    let still = b.held(page)?;
    let _ = b.screenshot(page, &shots.join("icon-sheet-keeping.png"));
    let disabled = waiting["disabled"].as_array().is_some_and(|d| d.iter().all(|d| d == true)) && waiting["upload"] == true && waiting["remove"]["disabled"] == true;
    let shown_kept: Vec<bool> = (0..4).map(|i| waiting["picked"][i] == true).collect();
    s.ok(
        "while a pick is being kept, the sheet's picks, Upload and Remove are disabled, another pick or a file chosen asks nothing, and the new pick is not shown kept yet: the one kept before still is",
        one && disabled && shown_kept == [true, false, false, false] && still.len() == 1,
        json!({ "waiting": waiting, "held": still }),
    );
    b.release(page, false)?;
    let answered = b.until(
        page,
        &format!("(() => {{ const s = __icons.state(); return s.picked.every((p, i) => p === (i === {x})) && s.disabled.every((d) => !d) && !s.upload && !s.remove.disabled; }})() && __icons.dockPx() === __icons.pickPx({x})"),
        wait,
    );
    s.ok("answered, that pick alone is shown kept, the controls are back, and it is the dock's icon", answered, state(b)?);
    let _ = b.screenshot(page, &shots.join("icon-docked.png"));

    // failures, said in the sheet: an upload the platform refuses (no
    // image), and a pick and a removal whose connection drops
    let notice = "({ hidden: document.getElementById('notice').hidden, text: document.getElementById('notice').textContent })";
    let notice_before = b.eval(page, notice)?;
    b.choose_files(page, upload_input, &[&words])?;
    let refused = b.until(page, "(__icons.state().said ?? '').startsWith('The icon was not uploaded: an icon is made from')", wait);
    let upload_said = state(b)?;
    b.block(page, &[&writes])?;
    click(b, &pick(others))?;
    let unkept = b.until(page, "(__icons.state().said ?? '').startsWith('The icon was not kept: ')", wait);
    let pick_said = state(b)?;
    click(b, remove)?;
    let unremoved = b.until(page, "(__icons.state().said ?? '').startsWith('The icon was not removed: ')", wait);
    let remove_said = state(b)?;
    b.block(page, &[])?;
    let still_x = b.eval(page, &format!("__icons.dockPx() === __icons.pickPx({x})"))?;
    let notice_after = b.eval(page, notice)?;
    let only_x = |st: &Value| (0..4).all(|i| st["picked"][i] == (i == x));
    s.ok(
        "a pick, an upload and a removal that fail say why in the sheet, as an alert, and not on the page; the pick shown kept, Remove, and the dock's icon stay",
        refused
            && unkept
            && unremoved
            && [&upload_said, &pick_said, &remove_said].iter().all(|st| st["role"] == "alert" && only_x(st))
            && remove_said["remove"]["hidden"] == false
            && still_x == true
            && notice_after == notice_before,
        json!({ "upload": upload_said, "pick": pick_said, "remove": remove_said, "notice": notice_after }),
    );
    let _ = b.screenshot(page, &shots.join("icon-sheet-failed.png"));
    // on a phone, the same sheet
    b.viewport(page, 390, 844, true)?;
    let fits = b.until(
        page,
        "innerWidth === 390 && (() => { const d = __icons.sheet(); const r = d.getBoundingClientRect(); return r.left >= 0 && r.right <= innerWidth && r.bottom <= innerHeight && [...d.querySelectorAll('.icon-pick, .icon-actions button, .icon-said, .icon-make input, .icon-make button')].every((e) => { const b = e.getBoundingClientRect(); return b.width > 0 && b.left >= r.left && b.right <= r.right; }); })()",
        wait,
    );
    let _ = b.screenshot(page, &shots.join("phone-390-icon-sheet.png"));
    let rects = b.eval(page, "[...__icons.sheet().querySelectorAll('.icon-picks, .icon-said, .icon-actions')].map((e) => e.getBoundingClientRect().toJSON())")?;
    b.viewport(page, 1280, 800, false)?;
    s.ok("at a phone's width (390 px) the sheet fits the screen: its picks, what it says and its buttons inside it", fits, &rects);

    // the list moving on while the old icon's read is still going
    b.hold(page, &[&reads])?;
    b.choose_files(page, upload_input, &[&photo])?;
    let first = b.until(page, "!!__icons.dockArt() && !__icons.dockArt().querySelector('img') && !__icons.state().upload", wait);
    let was = b.eval(page, "__icons.dockArt()?.dataset.picture ?? null")?;
    b.choose_files(page, upload_input, &[&blue])?;
    let moved = b.until(page, &format!("(() => {{ const a = __icons.dockArt(); return !!a && !a.querySelector('img') && a.dataset.picture !== {was}; }})()"), wait);
    b.eval(page, "(window.__liveArt = __icons.dockArt(), true)")?;
    let reading = b.held(page)?;
    b.release(page, false)?;
    let newest = b.until(
        page,
        "!!window.__liveArt && __icons.dock().contains(window.__liveArt) && __icons.px(window.__liveArt.querySelector('img')) !== null && __icons.px(window.__liveArt.querySelector('img')) === __icons.currentPx()",
        wait,
    );
    s.ok(
        "the list moving on to a new icon while the old one is still being read: when both answer, the dock shows the new one",
        first && moved && reading.len() == 2 && newest,
        json!({ "held": reading, "state": state(b)?, "dock": b.eval(page, &format!("{dock}?.querySelector('.dock-art')?.outerHTML.slice(0, 300) ?? null"))? }),
    );

    // A's delayed read was stale. After RETRY_MS, choosing A again reads
    // it again: an upload held unanswered, with Remove waiting here and in
    // the sheet reopened after Done.
    std::thread::sleep(std::time::Duration::from_millis(2200));
    b.hold(page, &[&writes])?;
    b.choose_files(page, upload_input, &[&photo])?;
    let one = held(s, b, 1);
    let here = state(b)?;
    click(b, remove)?;
    settle(b, 400)?;
    let still = b.held(page)?;
    click(b, done)?;
    let closed = b.until(page, "!document.querySelector('dialog.icon-sheet')", wait);
    let reopened = open_sheet(b)?;
    let there = state(b)?;
    b.release(page, false)?;
    let after = b.until(
        page,
        &format!("(() => {{ const s = __icons.state(); const current = __icons.sheet()?.querySelector('.icon-current .app-picture'); const dock = __icons.dockArt(); return !s.upload && !s.remove.hidden && !s.remove.disabled && s.said === null && current?.dataset.picture === {was} && dock?.dataset.picture === {was} && __icons.currentPx() !== null && __icons.dockPx() === __icons.currentPx(); }})()"),
        wait,
    );
    let selected = b.eval(
        page,
        &format!("(async () => {{ const current = __icons.sheet()?.querySelector('.icon-current .app-picture'); return await __icons.pixelsMatch(current, {was}) && await __icons.pixelsMatch(__icons.dockArt(), {was}); }})()"),
    );
    let selected_ok = selected.as_ref().ok() == Some(&Value::Bool(true));
    let selected = selected.unwrap_or_else(|e| json!(format!("{e:#}")));
    s.ok(
        "while an upload goes, Remove asks nothing, in its sheet and in the sheet reopened after Done; after A→B→A, the selected A pixels are the icon in both",
        one && here["upload"] == true && here["remove"]["disabled"] == true && still.len() == 1 && closed && reopened && there["upload"] == true && there["remove"]["disabled"] == true && after && selected_ok,
        json!({ "here": here, "held": still, "reopened": there, "after": state(b)?, "selected": selected }),
    );

    // a removal that fails after Done
    let notice_before = b.eval(page, notice)?;
    b.hold(page, &[&writes])?;
    click(b, remove)?;
    let one = held(s, b, 1);
    click(b, done)?;
    let closed = b.until(page, "!document.querySelector('dialog.icon-sheet')", wait);
    b.release(page, true)?;
    settle(b, 600)?;
    let quiet = b.eval(page, &format!("({{ sheets: document.querySelectorAll('dialog.icon-sheet').length, notice: {notice} }})"))?;
    let reopened = open_sheet(b)?;
    let clear = b.until(page, "(() => { const s = __icons.state(); return s.said === null && !s.remove.hidden && !s.remove.disabled && s.current === 'picture' && s.dock === 'picture'; })() && __icons.dockPx() === __icons.currentPx()", wait);
    s.ok(
        "a removal that fails after Done says nothing on the page (no notice, no sheet); the next sheet opens clear, the icon still there",
        one && closed && quiet["sheets"] == 0 && quiet["notice"] == notice_before && reopened && clear,
        json!({ "quiet": quiet, "before": notice_before, "next": state(b)? }),
    );

    click(b, remove)?;
    let back = b.until(page, &format!("!!{dock}?.querySelector('.dock-art .app-icon') && !{dock}?.querySelector('.app-picture')"), wait);
    click(b, done)?;
    let closed = b.until(page, "!document.querySelector('dialog.icon-sheet')", wait);
    s.ok("removed, its glyph is back in the dock; Done closes the sheet", back && closed, b.eval(page, &format!("{dock}?.querySelector('.dock-art')?.outerHTML.slice(0, 300) ?? null"))?);
    Ok(())
}

/// An app beside the chat (docs/api.md, The shell; docs/chat-records.md,
/// "The page"): a link in an agent's reply to another fragment's page gets
/// "Open", which opens that page in the viewer beside the chat, at its
/// path, signed in as its row's window is; a link to anything else gets
/// none, and a page that asks the shell to open a URL that is no
/// fragment's opens nothing.
const APPS_HASH_PROBE: &str = "(() => { const blobs = window.__appsBlobs ??= new Map(); if (!window.__appsObjectURL) { const make = URL.createObjectURL.bind(URL); window.__appsObjectURL = make; URL.createObjectURL = (blob) => { const url = make(blob); blobs.set(url, blob); return url; }; } window.__appsHash = async (value) => { const blob = typeof value === 'string' ? blobs.get(value) ?? await fetch(value, { headers: { 'x-fragment-shell': '1' } }).then((r) => r.blob()) : value; const bytes = await blob.arrayBuffer(); const hash = await crypto.subtle.digest('SHA-256', bytes); return [...new Uint8Array(hash)].map((b) => b.toString(16).padStart(2, '0')).join(''); }; return true; })()";

const APPS_RACE_PROBE: &str = "(() => {
  // where apps-page.js sits in the shell's bundle (build.rs): a
  // stack names a frame's line and column there, not its module
  const ranges = APPS_PAGE_RANGES;
  const fromAppsPage = () => [...new Error().stack.matchAll(/\\/__shell\\/shell\\.[0-9a-f]+\\.js:(\\d+):(\\d+)/g)]
    .some(([, line, col]) => ranges.some(([l, from, to]) => l === line - 1 && col - 1 >= from && col - 1 < to));
  const real = window.fetch.bind(window);
  const revoke = URL.revokeObjectURL;
  URL.revokeObjectURL = () => {};
  const pending = { access: [], card: [] };
  const made = { access: [], card: [] };
  const hold = (kind, url, o) => {
    const options = kind === 'card' ? { ...o, headers: { ...o?.headers } } : o;
    if (kind === 'card') delete options.headers['if-none-match'];
    const answer = real(url, options);
    made[kind].push(String(url));
    return new Promise((resolve) => pending[kind].push({
      answer,
      release: async () => { const r = await answer; resolve(r); await new Promise((done) => setTimeout(done, 0)); },
    }));
  };
  window.fetch = (url, o) => {
    const u = String(url);
    if (u === '/api/access') return hold('access', url, o);
    // the Apps page's own card reads: the dock's are the dock's
    if (/^\\/api\\/f\\/[^/]+\\/card$/.test(u) && (o?.method ?? 'GET') === 'GET' && fromAppsPage()) return hold('card', url, o);
    return real(url, o);
  };
  window.__appsRace = {
    count: (kind) => pending[kind].length,
    made: (kind, url) => made[kind].filter((u) => u === url).length,
    release: async (kind, newest) => {
      const all = pending[kind].splice(0);
      if (newest) all.reverse();
      for (const p of all) await p.release();
      return true;
    },
    // nothing held for good: what is still held is answered, and what comes
    // after goes straight to the server, as a request is answered in life
    restore: async () => {
      window.fetch = real;
      URL.revokeObjectURL = revoke;
      for (const kind of ['access', 'card']) for (const p of pending[kind].splice(0)) await p.release();
      return true;
    },
  };
  return true;
})()";

/// Access and card responses held at the browser, then answered in both
/// orders around a sharing change and around closing and reopening Apps.
/// Every answer is the server's own at the time its request was made; the
/// final text and card's bytes must be the newest visit's and request's.
fn apps_response_races_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(60);
    let ranges = include_str!(concat!(env!("OUT_DIR"), "/apps-page-ranges.json"));
    let race_probe = APPS_RACE_PROBE.replacen("APPS_PAGE_RANGES", ranges, 1);
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{app}\"]")));
    let access = format!("{row}?.querySelector('.app-row-access')?.textContent ?? ''");
    let card = format!("{row}?.querySelector('.app-row-card')");
    b.eval(page, APPS_HASH_PROBE)?;
    b.eval(page, &format!("(async () => {{ window.__appsOriginalCard = await fetch('/api/f/{app}/card', {{ headers: {{ 'x-fragment-shell': '1' }} }}).then((r) => r.blob()); \
         const bytes = new Uint8Array(await window.__appsOriginalCard.arrayBuffer()); const comment = new TextEncoder().encode('e2e upload'); \
         const changed = new Uint8Array(6 + comment.length + bytes.length - 2); changed.set([0xff, 0xd8, 0xff, 0xfe, 0, 12]); changed.set(comment, 6); changed.set(bytes.slice(2), 6 + comment.length); \
         window.__appsChangedCard = new Blob([changed], {{ type: 'image/jpeg' }}); return true; }})()"))?;
    let original = b.eval(page, "window.__appsHash(window.__appsOriginalCard)")?;
    let changed_card = b.eval(page, "window.__appsHash(window.__appsChangedCard)")?;
    let release = |b: &mut Browser, kind: &str, newest: bool| b.eval(page, &format!("window.__appsRace.release({kind:?}, {newest})"));
    let set_visibility = |b: &mut Browser, visibility: &str| -> Result<Value> {
        b.eval(page, &format!("fetch('/api/f/{app}/visibility', {{ method: 'PUT', headers: {{ 'x-fragment-shell': '1', 'content-type': 'application/json' }}, body: JSON.stringify({{ visibility: {} }}), credentials: 'same-origin' }}).then((r) => ({{ status: r.status, body: r.json() }}))", js(visibility)))
    };
    let put_card = |b: &mut Browser, source: &str| -> Result<Value> {
        b.eval(page, &format!("(async () => {{ const r = await fetch('/api/f/{app}/card', {{ method: 'PUT', headers: {{ 'x-fragment-shell': '1', 'content-type': 'image/jpeg' }}, body: {source}, credentials: 'same-origin' }}); return {{ status: r.status, body: await r.text() }}; }})()"))
    };
    let share = |s: &Suite, b: &mut Browser| -> Result<bool> {
        b.eval(page, &format!("({row}?.querySelector('[data-action=sharing]')?.click(), true)"))?;
        let open = b.until(page, &format!("!!{row}?.querySelector('.app-sharing-frame')"), wait);
        let ready = open && s.eventually(wait, || b.eval_in_frame(page, "/share/", "!!document.querySelector('button[data-done]')").ok() == Some(Value::Bool(true)));
        let _ = b.eval_in_frame(page, "/share/", "(document.querySelector('button[data-done]').click(), true)");
        Ok(ready && b.until(page, &format!("!{row}?.querySelector('.app-sharing-frame')"), wait))
    };
    let revisit = |b: &mut Browser| -> Result<bool> {
        b.eval(page, "(document.getElementById('settings').click(), true)")?;
        let closed = b.until(page, "location.pathname === '/settings'", wait);
        b.eval(page, "(document.getElementById('apps-link').click(), true)")?;
        Ok(closed && b.until(page, &format!("location.pathname === '/apps' && !!{row}"), wait))
    };

    // A no-change share sheet asks for the old access view; a real sharing
    // change asks for the new one. Newest first, then oldest first.
    b.eval(page, &race_probe)?;
    let shared = share(s, b)?;
    let public = set_visibility(b, "public")?;
    b.until(page, "window.__appsRace.count('access') >= 2", wait);
    release(b, "access", true)?;
    let newest = b.until(page, &format!("{access}.includes('Public')"), wait);
    release(b, "card", true)?;
    let shared_again = share(s, b)?;
    let linked = set_visibility(b, "link")?;
    b.until(page, "window.__appsRace.count('access') >= 2", wait);
    release(b, "access", false)?;
    let oldest = b.until(page, &format!("{access}.includes('Anyone with the link')"), wait);
    release(b, "card", false)?;
    b.eval(page, "window.__appsRace.restore()")?;
    s.ok(
        "access responses in either completion order around a sharing change end at the newest sharing: newest first Public, oldest first Anyone with the link",
        shared && shared_again && public["status"] == 200 && linked["status"] == 200 && newest && oldest,
        json!({ "newest": newest, "oldest": oldest, "access": b.eval(page, &access)? }),
    );

    // Close and reopen once to make the old visit's reads; while closed,
    // change sharing and the card's bytes, then reopen into the new visit.
    // (Its card is the one the platform shot, so on a node that shoots
    // none there are no bytes to change.)
    if !s.shoots_cards() {
        s.skip_card("closing and reopening Apps with access and card reads held: either completion order leaves the new visit's access text and card bytes");
        return Ok(());
    }
    for (newest_first, visibility, source, expected_access, expected_card) in [
        (true, "public", "window.__appsChangedCard", "Public", changed_card.clone()),
        (false, "link", "window.__appsOriginalCard", "Anyone with the link", original.clone()),
    ] {
        b.eval(page, &race_probe)?;
        let old_visit = revisit(b)?;
        b.until(page, "window.__appsRace.count('access') >= 1 && window.__appsRace.count('card') >= 1", wait);
        b.eval(page, "(document.getElementById('settings').click(), true)")?;
        b.until(page, "location.pathname === '/settings'", wait);
        let changed = set_visibility(b, visibility)?;
        let put = put_card(b, source)?;
        // the new visit's own read of this card, not just as many reads as
        // the old visit made (its two: this app's and another's)
        let card_url = format!("/api/f/{app}/card");
        let read_before = b.eval(page, &format!("window.__appsRace.made('card', {})", js(&card_url)))?.as_u64().unwrap_or(0);
        b.eval(page, "(document.getElementById('apps-link').click(), true)")?;
        let new_visit = b.until(page, &format!("location.pathname === '/apps' && !!{row} && window.__appsRace.count('access') >= 2 && window.__appsRace.made('card', {}) > {read_before}", js(&card_url)), wait);
        release(b, "access", newest_first)?;
        release(b, "card", newest_first)?;
        // a read made after those (a later list change's batch) is answered
        // as it comes, never held for good
        b.eval(page, "window.__appsRace.restore()")?;
        let final_access = b.until(page, &format!("{access}.includes({})", js(expected_access)), wait);
        let mut final_card = Value::Null;
        let card_settled = s.eventually(wait, || {
            final_card = b.eval(page, &format!("window.__appsHash({card}?.src).catch((e) => `hash failed: ${{e.message}}`)")).unwrap_or(Value::Null);
            final_card == expected_card
        });
        s.ok(
            "closing and reopening Apps with access and card reads held: either completion order leaves the new visit's access text and card bytes",
            old_visit && new_visit && changed["status"] == 200 && put["status"] == 200 && final_access && card_settled,
            json!({ "newest_first": newest_first, "access": b.eval(page, &access)?, "card": final_card, "expected": expected_card, "put": put, "image": b.eval(page, &format!("{card}?.outerHTML ?? null"))?, "row": b.eval(page, &format!("{row}?.innerText ?? null"))? }),
        );
    }
    Ok(())
}

/// Goal: a brain is on a page of its own, the Brains page (`/brains`,
/// apps-page.js's brains shelf), and on the dock until taken off, as an app
/// is. Valid: a brain made while Apps is open goes on the dock, and the
/// sidebar's Brains lists it with its Dock switch on; its switch takes it
/// off the dock and puts it back. Invalid: the Apps page never lists it,
/// nor the Brains page an app. Replay: Back and Forward go between the two
/// pages by their addresses, each listing what it did. Apps is open again
/// at the end, and the brain gone.
fn brains_page_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(60);
    let in_page = |method: &str, path: &str, body: &str| {
        format!("fetch({}, {{ method: {}, headers: {{ 'x-fragment-shell': '1', 'content-type': 'application/json' }}, body: {body}, credentials: 'same-origin' }}).then(async (r) => ({{ status: r.status, body: await r.json().catch(() => null) }}))", js(path), js(method))
    };
    let made = b.eval(page, &in_page("POST", "/api/fragments", &js(&json!({ "label": "shelved-brain", "template": "brain", "title": "Shelved brain" }).to_string())))?;
    let brain = made["body"]["name"].as_str().unwrap_or_default().to_string();
    anyhow::ensure!(made["status"] == 200 && !brain.is_empty(), "the brain was not made: {made}");
    let on_page = |page_id: &str, name: &str| format!("!!document.querySelector({})", js(&format!("#{page_id} .app-row[data-fragment=\"{name}\"]")));
    let docked = format!("!!document.querySelector({})", js(&format!("#apps [data-key=\"app:{brain}\"]")));
    let dock = format!("document.querySelector({})", js(&format!("#brains-page .app-row[data-fragment=\"{brain}\"] [data-action=dock]")));

    let off_apps = b.until(page, &format!("location.pathname === '/apps' && {docked} && {} && !{}", on_page("apps-page", app), on_page("apps-page", &brain)), wait);
    s.ok("a brain made while Apps is open goes on the dock, and the Apps page never lists it", off_apps, b.eval(page, "document.getElementById('apps-page')?.innerText ?? null")?);

    b.eval(page, "(document.getElementById('brains-link').click(), true)")?;
    let listed = b.until(
        page,
        &format!("location.pathname === '/brains' && document.getElementById('apps-page').hidden && !document.getElementById('brains-page').hidden && document.querySelector('#brains-page h1')?.textContent === 'Brains' && {} && !{} && {dock}?.getAttribute('aria-checked') === 'true'", on_page("brains-page", &brain), on_page("brains-page", app)),
        wait,
    );
    s.ok("the sidebar's Brains opens the Brains page (/brains): the brain, its Dock switch on, and no app", listed, b.eval(page, "document.getElementById('brains-page')?.innerText ?? null")?);

    b.eval(page, &format!("({dock}?.click(), true)"))?;
    let off = b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'false' && !{dock}?.disabled && !{docked}"), wait);
    b.eval(page, &format!("({dock}?.click(), true)"))?;
    let back_on = b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'true' && !{dock}?.disabled && {docked}"), wait);
    s.ok("a brain's Dock switch on the Brains page takes it off the dock and pins it back", off && back_on, b.eval(page, &format!("{dock}?.getAttribute('aria-checked') ?? null"))?);

    b.eval(page, "(history.back(), true)")?;
    let apps_again = b.until(page, &format!("location.pathname === '/apps' && document.getElementById('brains-page').hidden && {} && !{}", on_page("apps-page", app), on_page("apps-page", &brain)), wait);
    b.eval(page, "(history.forward(), true)")?;
    let brains_again = b.until(page, &format!("location.pathname === '/brains' && document.getElementById('apps-page').hidden && {}", on_page("brains-page", &brain)), wait);
    s.ok("Back and Forward go between Apps and Brains by their addresses, each listing what it did", apps_again && brains_again, json!({ "apps": apps_again, "brains": brains_again }));

    b.eval(page, "(document.getElementById('apps-link').click(), true)")?;
    let gone = b.eval(page, &in_page("DELETE", &format!("/api/f/{brain}"), "undefined"))?;
    anyhow::ensure!(gone["status"] == 200, "{brain} was not deleted: {gone}");
    anyhow::ensure!(b.until(page, &format!("location.pathname === '/apps' && {} && !{docked}", on_page("apps-page", app)), wait), "Apps did not open again with the brain gone");
    Ok(())
}

/// Goal: a person sets a brain's Gardener on the Brains page as they use
/// it (apps-page.js's Gardener panel). Valid: Daily, with the main agent it
/// picks, and Save says the Gardener is updated, and puts one schedule on
/// that agent, guarded by the brain's own `gardener_check`. Reverse: Off
/// and Save says it is off, and takes that schedule away. The brain is
/// deleted after, so the checks after this one see none of theirs.
fn gardener_ui(s: &mut Suite, api: &Api, b: &mut Browser, session: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let r = shell(api, session, "POST", "/api/fragments", Some(&json!({ "label": "household", "template": "brain", "title": "Household" })), &[])?;
    let brain = r.body["name"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && !brain.is_empty(), "making the brain: {r}");
    let page = b.open(&format!("{}/brains", api.base))?;
    let row = format!("document.querySelector({})", js(&format!("#brains-page .app-row[data-fragment=\"{brain}\"]")));
    anyhow::ensure!(b.until(&page, &format!("!!{row}"), wait), "the brain's row: {}", b.eval(&page, "document.getElementById('brains-page')?.innerText ?? null")?);
    b.eval(&page, &format!("({row}.querySelector('[data-action=\"gardener\"]').click(), true)"))?;
    let shown = b.until(&page, &format!("!!{row}.querySelector('.app-gardener-cadence') && !!{row}.querySelector('[data-gardener-agent]')"), wait);
    anyhow::ensure!(shown, "the Gardener panel: {}", b.eval(&page, &format!("{row}?.innerText ?? null"))?);
    // a cadence pressed and saved: what the row says once Save is done
    let save = |b: &mut Browser, cadence: &str| -> Result<(bool, Value)> {
        let pick = format!("{row}.querySelector('[data-cadence=\"{cadence}\"]')");
        let button = format!("{row}.querySelector('[data-action=\"gardener-save\"]')");
        b.eval(&page, &format!("({pick}.click(), true)"))?;
        let ready = b.until(&page, &format!("{pick}?.getAttribute('aria-pressed') === 'true' && !{button}?.disabled"), wait);
        anyhow::ensure!(ready, "{cadence}, ready to save: {}", b.eval(&page, &format!("{row}?.innerText ?? null"))?);
        b.eval(&page, &format!("({button}.click(), true)"))?;
        let done = b.until(&page, &format!("{button}?.textContent === 'Save' && {button}.disabled && {pick}?.getAttribute('aria-pressed') === 'true' && !!{row}.querySelector('.app-row-said')"), wait);
        Ok((done, b.eval(&page, &format!("{row}.querySelector('.app-row-said')?.textContent ?? null"))?))
    };
    let guarded = |agent: &str| -> Result<Vec<Value>> {
        let r = shell(api, session, "GET", &format!("/api/f/{agent}/schedules"), None, &[])?;
        anyhow::ensure!(r.status == 200, "the agent's schedules: {r}");
        Ok(r.body["schedules"].as_array().into_iter().flatten().filter(|x| x["when"]["fragment"] == brain.as_str() && x["when"]["op"] == "gardener_check").cloned().collect())
    };

    let (done, said) = save(&mut *b, "daily")?;
    let agent = b.eval(&page, &format!("{row}.querySelector('[data-gardener-agent]')?.value ?? ''"))?.as_str().unwrap_or("").to_string();
    let on = if agent.is_empty() { Vec::new() } else { guarded(&agent)? };
    s.ok(
        "Daily with their main agent and Save, on the Brains page: the Gardener is updated, and that agent has one schedule, guarded by the brain's own check",
        done && said == "Gardener updated." && on.len() == 1,
        json!({ "said": said, "agent": agent, "schedules": on }),
    );
    let (done, said) = save(&mut *b, "off")?;
    let off = if agent.is_empty() { Vec::new() } else { guarded(&agent)? };
    s.ok("Off and Save turns the Gardener off, and takes its schedule off the agent", done && said == "Gardener turned off." && off.is_empty(), json!({ "said": said, "schedules": off }));

    let gone = shell(api, session, "DELETE", &format!("/api/f/{brain}"), None, &[])?;
    anyhow::ensure!(gone.status == 200, "deleting the brain: {gone}");
    b.close(page)
}

/// An app created while Apps is open appears from the list, and its card is
/// read then. Its first reads are 404; the bounded retry shows the card the
/// platform has since made, byte for byte, without another list change.
fn apps_arrival_ui(s: &mut Suite, b: &mut Browser, page: &Page) -> Result<()> {
    if !s.shoots_cards() {
        s.skip_card("an app arriving while Apps is open gets its preview: initially unavailable, a bounded retry shows the server's card bytes with no navigation");
        return Ok(());
    }
    let wait = std::time::Duration::from_secs(60);
    b.eval(page, APPS_HASH_PROBE)?;
    b.eval(
        page,
        "(() => { const real = window.fetch.bind(window); window.__arriving = { name: null, fail: true, reads: 0 }; \
         window.fetch = async (url, o) => { const u = String(url); const a = window.__arriving; \
         if (u === '/api/fragments' && o?.method === 'POST') { const r = await real(url, o); const made = await r.clone().json(); if (made.name?.startsWith('arriving-apps--')) a.name = made.name; return r; } \
         if (a.name && u === `/api/f/${a.name}/card` && (o?.method ?? 'GET') === 'GET') { a.reads++; if (a.fail) return new Response('{}', { status: 404, headers: { 'content-type': 'application/json' } }); } \
         return real(url, o); }; window.__arrivingRestore = () => { window.fetch = real; return true; }; return true; })()",
    )?;
    let made = b.eval(
        page,
        "fetch('/api/fragments', { method: 'POST', headers: { 'x-fragment-shell': '1', 'content-type': 'application/json' }, body: JSON.stringify({ label: 'arriving-apps', template: 'todo', title: 'Arriving app' }), credentials: 'same-origin' }).then(async (r) => ({ status: r.status, body: await r.json() }))",
    )?;
    let name = made["body"]["name"].as_str().unwrap_or("").to_string();
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{name}\"]")));
    let unavailable = b.until(page, &format!("window.__arriving.reads > 0 && !!{row} && !{row}.querySelector('.app-row-card')"), wait);
    b.eval(page, "(window.__arriving.fail = false, true)")?;
    let arrived = b.until(page, &format!("!!{row}?.querySelector('.app-row-card')?.src.startsWith('blob:')"), wait);
    let shown = b.eval(page, &format!("window.__appsHash({row}?.querySelector('.app-row-card')?.src)"))?;
    let server = b.eval(page, &format!("window.__appsHash('/api/f/{name}/card')"))?;
    s.ok(
        "an app arriving while Apps is open gets its preview: initially unavailable, a bounded retry shows the server's card bytes with no navigation",
        made["status"] == 200 && unavailable && arrived && shown == server,
        json!({ "made": made, "unavailable": unavailable, "reads": b.eval(page, "window.__arriving.reads")?, "shown": shown, "server": server }),
    );
    b.eval(page, "window.__arrivingRestore()")?;
    b.eval(page, &format!("fetch('/api/f/{name}', {{ method: 'DELETE', headers: {{ 'x-fragment-shell': '1' }}, credentials: 'same-origin' }}).then((r) => r.status)"))?;
    b.until(page, &format!("!{row}"), wait);
    Ok(())
}

/// What the shell reads of cards and of its list (`members_only_no_card_ui`):
/// each card read, by name; and each change it reads to each row of its
/// list (`GET /api/fragments`), a new version of that row, counted before
/// the shell has the list.
const CARD_READS_WATCH: &str = r#"(() => {
  const real = window.fetch.bind(window);
  const seen = window.__cardsSeen = { reads: {}, versions: {}, rows: {} };
  window.fetch = async (url, o) => {
    const u = String(url), get = (o?.method ?? "GET") === "GET", card = /^\/api\/f\/([^/]+)\/card$/.exec(u);
    if (card && get) seen.reads[card[1]] = (seen.reads[card[1]] ?? 0) + 1;
    const r = await real(url, o);
    if (u === "/api/fragments" && get && r.ok) {
      const list = await r.clone().json().catch(() => null);
      for (const f of list?.fragments ?? []) {
        const row = JSON.stringify(f);
        if (seen.rows[f.name] !== row) { seen.rows[f.name] = row; seen.versions[f.name] = (seen.versions[f.name] ?? 0) + 1; }
      }
    }
    return r;
  };
  window.__cardsSeenRestore = () => { window.fetch = real; return true; };
  return true;
})()"#;

/// Goal: the shell asks for a card no shot makes (docs/api.md, Cards: a
/// members-only page is never shot) once, not at every change to the list
/// (Paul's preview console, 2026-11-19: one brain's card 404 65 times in a
/// session), and still shows one such a fragment has or is given (Codex
/// and Alex on #1407). Valid: a link brain made beside it is asked at each
/// change to its row; made members only, it keeps its card on Brains and in
/// the dock; a card uploaded to the members-only brain after its 404 shows
/// in the dock when the page comes back after a minute, and on Brains at
/// its next visit, its row unchanged. Invalid: their own members-only
/// brain, which has none, asked by the dock more than once per version of
/// its row, or by Brains more than once a visit. Method: card reads counted
/// by name, and the versions of each row the shell read
/// (`CARD_READS_WATCH`); the dock first, then Brains with both brains off
/// the dock, so every read there is the page's. Apps is open again at the
/// end, both brains gone.
fn members_only_no_card_ui(s: &mut Suite, b: &mut Browser, page: &Page) -> Result<()> {
    let wait = std::time::Duration::from_secs(60);
    b.eval(page, CARD_READS_WATCH)?;
    // a call with the page's session; no body when `body` is null
    let in_page = |b: &mut Browser, method: &str, path: &str, body: Value| -> Result<Value> {
        let sent = if body.is_null() { "undefined".to_string() } else { js(&body.to_string()) };
        b.eval(page, &format!("fetch({}, {{ method: {}, headers: {{ 'x-fragment-shell': '1', 'content-type': 'application/json' }}, body: {sent}, credentials: 'same-origin' }}).then(async (r) => ({{ status: r.status, body: await r.json().catch(() => null) }}))", js(path), js(method)))
    };
    let make = |b: &mut Browser, body: Value| -> Result<String> {
        let made = in_page(b, "POST", "/api/fragments", body)?;
        let name = made["body"]["name"].as_str().unwrap_or_default().to_string();
        anyhow::ensure!(made["status"] == 200 && !name.is_empty(), "a brain was not made: {made}");
        Ok(name)
    };
    let own = |b: &mut Browser, name: &str, what: &str, on: bool| -> Result<()> {
        let r = in_page(b, "PUT", &format!("/api/fragments/{name}/{what}"), json!({ what: on }))?;
        anyhow::ensure!(r["status"] == 200, "{name}'s {what}: {r}");
        Ok(())
    };
    let count = |b: &mut Browser, what: &str, name: &str| -> u64 { b.eval(page, &format!("window.__cardsSeen.{what}[{}] ?? 0", js(name))).ok().and_then(|v| v.as_u64()).unwrap_or(0) };
    let reads = |name: &str| format!("(window.__cardsSeen.reads[{}] ?? 0)", js(name));
    let docked = |name: &str| format!("!!document.querySelector({})", js(&format!("#apps [data-key=\"app:{name}\"]")));
    let on_brains = |name: &str| format!("!!document.querySelector({})", js(&format!("#brains-page .app-row[data-fragment=\"{name}\"]")));
    let carded = |name: &str| format!("!!document.querySelector({})?.src.startsWith('blob:')", js(&format!("#brains-page .app-row[data-fragment=\"{name}\"] .app-row-card")));
    let peeked = |name: &str| format!("(() => {{ const icon = document.querySelector({}); icon?.dispatchEvent(new PointerEvent('pointerenter', {{ pointerType: 'mouse' }})); const i = document.querySelector('.card-peek:not([hidden]) img'); const shown = !!i && i.src.startsWith('blob:'); icon?.dispatchEvent(new PointerEvent('pointerleave', {{ pointerType: 'mouse' }})); return shown; }})()", js(&format!("#apps [data-key=\"app:{name}\"]")));
    let seen = |b: &mut Browser| b.eval(page, "({ reads: window.__cardsSeen.reads, versions: window.__cardsSeen.versions })");
    let go = |b: &mut Browser, to: &str| -> Result<bool> {
        b.eval(page, &format!("(document.getElementById({}).click(), true)", js(&format!("{to}-link"))))?;
        Ok(b.until(page, &format!("location.pathname === '/{to}'"), wait))
    };
    let private = make(b, json!({ "label": "private-brain", "template": "brain", "visibility": "members" }))?;
    let linked = make(b, json!({ "label": "linked-brain", "template": "brain" }))?;

    // the dock: each asked as it arrives; then the link brain's row changes
    // twice (off the dock, and back), and its card is asked again
    let arrived = b.until(page, &format!("{} && {} && {} >= 1 && {} >= 1", docked(&private), docked(&linked), reads(&private), reads(&linked)), wait);
    let before = count(b, "reads", &linked);
    own(b, &linked, "dock", false)?;
    let off = b.until(page, &format!("!{}", docked(&linked)), wait);
    own(b, &linked, "dock", true)?;
    let again = b.until(page, &format!("{} && {} > {before}", docked(&linked), reads(&linked)), wait);
    let (asked, versions) = (count(b, "reads", &private), count(b, "versions", &private));
    s.ok(
        "the dock asks for their members-only brain's card (it has none) once per version of its row, not at each change to their list, where a link brain's is asked again",
        arrived && off && again && asked >= 1 && asked <= versions,
        json!({ "private": private, "linked": linked, "seen": seen(b)? }),
    );

    // Brains, both off the dock: a visit in which the link brain's row
    // changes twice (pinned, unpinned), each change asking for its card
    own(b, &private, "dock", false)?;
    own(b, &linked, "dock", false)?;
    let undocked = b.until(page, &format!("!{} && !{}", docked(&private), docked(&linked)), wait);
    let (asked, versions, mut linked_reads) = (count(b, "reads", &private), count(b, "versions", &private), count(b, "reads", &linked));
    let mut visited = go(b, "brains")? && b.until(page, &format!("{} && {} && {} > {linked_reads}", on_brains(&private), on_brains(&linked), reads(&linked)), wait);
    for pinned in [true, false] {
        linked_reads = count(b, "reads", &linked);
        own(b, &linked, "pinned", pinned)?;
        visited = visited && b.until(page, &format!("{} > {linked_reads}", reads(&linked)), wait);
    }
    let by_page = count(b, "reads", &private).saturating_sub(asked);
    let changed = count(b, "versions", &private).saturating_sub(versions);
    s.ok(
        "Brains asks for their members-only brain's card (it has none) once a visit, not at each change to their list, where a link brain's is asked again",
        undocked && visited && by_page >= 1 && by_page <= 1 + changed,
        json!({ "by_page": by_page, "changed": changed, "seen": seen(b)? }),
    );
    go(b, "apps")?;

    let label = "a brain made members only keeps the card it has, and one uploaded to their members-only brain after its 404 shows in the dock when the page comes back and on Brains at the next visit";
    if s.shoots_cards() {
        // the link brain's card, once shot, made members only: still shown
        // (a visit asks again: one while its shot was being taken may have ended first)
        let shown = s.eventually(super::site::CARD_WAIT, || {
            if go(b, "brains").unwrap_or(false) && b.until(page, &carded(&linked), std::time::Duration::from_secs(10)) {
                return true;
            }
            let _ = go(b, "apps");
            false
        });
        let before = count(b, "reads", &linked);
        let restricted = in_page(b, "PUT", &format!("/api/f/{linked}/visibility"), json!({ "visibility": "members" }))?;
        let kept = restricted["status"] == 200 && b.until(page, &format!("{} > {before}", reads(&linked)), wait) && b.eval(page, &carded(&linked))? == true;
        own(b, &linked, "dock", true)?;
        let in_dock = b.until(page, &peeked(&linked), wait);
        // the members-only brain back on the dock (a new version of its row,
        // asked once, 404), then given the link brain's card, its row unchanged
        let before = count(b, "reads", &private);
        own(b, &private, "dock", true)?;
        let asked = b.until(page, &format!("{} && {} > {before}", docked(&private), reads(&private)), wait);
        let put = b.eval(page, &format!("(async () => {{ const card = await fetch('/api/f/{linked}/card', {{ headers: {{ 'x-fragment-shell': '1' }} }}).then((r) => r.blob()); const r = await fetch('/api/f/{private}/card', {{ method: 'PUT', headers: {{ 'x-fragment-shell': '1', 'content-type': 'image/jpeg' }}, body: card, credentials: 'same-origin' }}); return r.status; }})()"))?;
        // the page coming back after a minute away (its clock a minute on, for the focus alone)
        b.eval(page, "(() => { const real = Date.now; Date.now = () => real() + 61_000; try { window.dispatchEvent(new Event('focus')); } finally { Date.now = real; } return true; })()")?;
        let in_dock_after = b.until(page, &peeked(&private), wait);
        let on_visit = go(b, "brains")? && b.until(page, &carded(&private), wait);
        s.ok(
            label,
            shown && kept && in_dock && asked && put == 200 && in_dock_after && on_visit,
            json!({ "shown": shown, "restricted": restricted, "kept": kept, "in_dock": in_dock, "asked": asked, "put": put, "in_dock_after": in_dock_after, "on_visit": on_visit, "seen": seen(b)? }),
        );
    } else {
        s.skip_card(label);
    }

    b.eval(page, "window.__cardsSeenRestore()")?;
    for name in [&private, &linked] {
        let gone = in_page(b, "DELETE", &format!("/api/f/{name}"), Value::Null)?;
        anyhow::ensure!(gone["status"] == 200, "{name} was not deleted: {gone}");
    }
    anyhow::ensure!(go(b, "apps")? && b.until(page, &format!("!{} && !{}", docked(&private), docked(&linked)), wait), "Apps did not open again with both brains gone");
    Ok(())
}

/// Goal: an app's Reaches shows only on one that reaches the person's
/// accounts, and such an app has no share link and is not public (Paul on
/// FIN-352; the cell's rule, reach.rs). Invalid: an app with no key and no
/// door has no Reaches tab. Valid: one given a key while the page is open
/// gets the tab, its key by name and host, never its value, and its
/// Sharing (its share sheet, share.rs) still invites, says once that the
/// people added can use its keys, and why it has no link; a
/// connector bound as their agent's door is listed, its Reaches the door
/// with Unlink, and their agents never are (an agent's own door is
/// Settings': Alex on #918). Replay: its key removed from its Reaches
/// (asked twice), the tab goes with its reach; the connector unlinked, it
/// holds no door and leaves the page.
fn apps_reach_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(60);
    let in_page = |method: &str, path: &str, body: Value| {
        format!(
            "fetch({}, {{ method: {}, headers: {{ 'x-fragment-shell': '1', 'content-type': 'application/json' }}, body: {}, credentials: 'same-origin' }}).then(async (r) => ({{ status: r.status, body: await r.json().catch(() => null) }}))",
            js(path),
            js(method),
            js(&body.to_string())
        )
    };
    let tab_of = |name: &str, action: &str| format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{name}\"] [data-action={action}]")));
    let none = b.until(page, &format!("!!{} && !{}", tab_of(app, "sharing"), tab_of(app, "reach")), wait);
    s.ok("an app with no key and no door has no Reaches tab", none, b.eval(page, &format!("{}?.closest('.app-row')?.innerText ?? null", tab_of(app, "sharing")))?);

    let made = b.eval(page, &in_page("POST", "/api/fragments", json!({ "label": "reaching-apps", "template": "todo", "title": "Reaching app" })))?;
    let name = made["body"]["name"].as_str().unwrap_or("").to_string();
    let private = b.eval(page, &in_page("PUT", &format!("/api/f/{name}/visibility"), json!({ "visibility": "members" })))?;
    let key = b.eval(page, &in_page("PUT", &format!("/api/f/{name}/secrets/API_KEY"), json!({ "value": "sk-e2e-apps-reach-never-shown", "hosts": ["api.example.com"] })))?;
    anyhow::ensure!(made["status"] == 200 && private["status"] == 200 && key["status"] == 200, "the reaching app was not made: {made} {private} {key}");
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{name}\"]")));
    let tab = b.until(page, &format!("!!{}", tab_of(&name, "reach")), wait);
    b.eval(page, &format!("({}?.click(), true)", tab_of(&name, "reach")))?;
    let keys = b.until(page, &format!("!!{row}?.querySelector('.app-reach code') && {row}.querySelector('.app-reach code').textContent === 'API_KEY' && {row}.querySelector('.app-reach').innerText.includes('sent only to api.example.com')"), wait);
    let quiet = b.eval(page, &format!("!{row}?.innerText.includes('sk-e2e')"))?;
    s.ok(
        "an app given a key while the page is open gets its Reaches tab: the key by name and host, never its value",
        tab && keys && quiet == true,
        b.eval(page, &format!("{row}?.innerText ?? null"))?,
    );
    b.eval(page, &format!("({}?.click(), true)", tab_of(&name, "sharing")))?;
    let sheet = format!("({row}?.querySelector('.app-row-panel iframe')?.contentDocument?.body?.innerText ?? '')");
    let locked = b.until(page, &format!("{sheet}.includes(\"People you add can use this app's keys.\") && {sheet}.includes(\"can't be shared by link or made public for now\") && !!{row}.querySelector('.app-row-panel iframe').contentDocument.querySelector('input[type=email]')"), wait);
    s.ok("its Sharing still invites, says once that the people added can use its keys, and why it has no link", locked, b.eval(page, &sheet)?);

    b.eval(page, &format!("({}?.click(), true)", tab_of(&name, "reach")))?;
    let remove = format!("[...{row}?.querySelectorAll('.app-reach [data-action=reach]') ?? []]");
    b.until(page, &format!("{remove}.some((b) => b.textContent === 'Remove')"), wait);
    b.eval(page, &format!("({remove}.find((b) => b.textContent === 'Remove')?.click(), true)"))?;
    let asked = b.until(page, &format!("{remove}.some((b) => b.textContent === 'Remove? Yes')"), wait);
    b.eval(page, &format!("({remove}.find((b) => b.textContent === 'Remove? Yes')?.click(), true)"))?;
    let gone = b.until(page, &format!("!!{row} && !{} && !{row}.querySelector('.app-reach')", tab_of(&name, "reach")), wait);
    s.ok("its key removed from its Reaches, asked twice: the tab goes with its reach", asked && gone, b.eval(page, &format!("{row}?.innerText ?? null"))?);
    b.eval(page, &format!("fetch('/api/f/{name}', {{ method: 'DELETE', headers: {{ 'x-fragment-shell': '1' }}, credentials: 'same-origin' }}).then((r) => r.status)"))?;
    b.until(page, &format!("!{row}"), wait);

    // a connector (Telegram's chat, members only as made) bound as their agent's door
    if s.on_celld() {
        s.skip(
            "a connector bound as their agent's door is listed, its Reaches the door with Unlink, and their agent is not; unlinked from its Reaches, asked twice, it holds no door and leaves the Apps page",
            "a self-hosted stack does not allow Telegram, whose webhook needs inbound internet: its door is refused (docs/self-host.md)",
        );
        return Ok(());
    }
    let agent = b.eval(page, "fetch('/api/fragments', { headers: { 'x-fragment-shell': '1' }, credentials: 'same-origin' }).then((r) => r.json()).then((l) => l.fragments.find((f) => f.kind === 'agent' && f.role === 'owner')?.name ?? '')")?.as_str().unwrap_or("").to_string();
    let made = b.eval(page, &in_page("POST", "/api/fragments", json!({ "label": "reaching-connector", "template": "telegram", "title": "Telegram" })))?;
    let connector = made["body"]["name"].as_str().unwrap_or("").to_string();
    let linked = b.eval(page, &in_page("POST", &format!("/api/f/{connector}/door"), json!({ "act": "link", "agent": agent })))?;
    anyhow::ensure!(!agent.is_empty() && made["status"] == 200 && linked["status"] == 200, "the connector was not bound as {agent:?}'s door: {made} {linked}");
    let crow = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{connector}\"]")));
    let listed = b.until(page, &format!("!!{}", tab_of(&connector, "reach")), wait);
    b.eval(page, &format!("({}?.click(), true)", tab_of(&connector, "reach")))?;
    let unlink = format!("[...{crow}?.querySelectorAll('.app-reach [data-action=reach]') ?? []]");
    let door = b.until(page, &format!("({crow}?.querySelector('.app-reach')?.innerText ?? '').includes('Speaks for you to') && {unlink}.some((b) => b.textContent === 'Unlink')"), wait);
    let no_agent = b.eval(page, &format!("!document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{agent}\"]"))))?;
    s.ok(
        "a connector bound as their agent's door is listed, its Reaches the door with Unlink; their agent is not listed (its own door is Settings')",
        listed && door && no_agent == true,
        b.eval(page, &format!("{crow}?.innerText ?? null"))?,
    );
    b.eval(page, &format!("({unlink}.find((b) => b.textContent === 'Unlink')?.click(), true)"))?;
    let asked = b.until(page, &format!("{unlink}.some((b) => b.textContent === 'Unlink? Yes')"), wait);
    b.eval(page, &format!("({unlink}.find((b) => b.textContent === 'Unlink? Yes')?.click(), true)"))?;
    let left = b.until(page, &format!("!{crow}"), wait);
    let bound = b.eval(page, &format!("fetch('/api/f/{connector}/door', {{ headers: {{ 'x-fragment-shell': '1' }}, credentials: 'same-origin' }}).then((r) => r.json()).then((d) => d.bound)"))?;
    s.ok("the connector unlinked from its Reaches, asked twice, holds no door and leaves the Apps page", asked && left && bound.is_null(), json!({ "bound": bound }));
    b.eval(page, &format!("fetch('/api/f/{connector}', {{ method: 'DELETE', headers: {{ 'x-fragment-shell': '1' }}, credentials: 'same-origin' }}).then((r) => r.status)"))?;
    Ok(())
}

/// Preview actions answered after a navigation or another open: visible
/// operation state is cleaned up at each visit, an old result never renders,
/// and an old POST's cleanup never unlocks a newer POST. Responses are gated
/// here so the four orders do not spend the server's once-a-minute shot.
fn apps_preview_visit_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{app}\"]")));
    let control = |action: &str| format!("{row}?.querySelector('[data-action={action}]')");
    let asking = format!("{}?.textContent === 'Asking…' && {0}?.disabled && {}?.disabled", control("card"), control("dock"));
    let taking = format!("{}?.textContent === 'Taking a new preview…' && {0}?.disabled", control("card"));
    let usable = format!("{}?.textContent === 'New preview' && !{0}?.disabled && !{}?.disabled && !{row}?.querySelector('.app-row-said')", control("card"), control("dock"));
    b.eval(
        page,
        &format!(
            "(() => {{ const real = window.fetch.bind(window); const posts = [], statuses = []; const answer = (queue, body, status = 200) => {{ const next = queue.shift(); if (!next) return false; next(new Response(JSON.stringify(body), {{ status, headers: {{ 'content-type': 'application/json' }} }})); return true; }}; \
             window.fetch = (url, o) => {{ const u = String(url); if (u === '/api/f/{app}/card' && o?.method === 'POST') return new Promise((resolve) => posts.push(resolve)); \
             if (u === '/api/f/{app}/status' && (o?.method ?? 'GET') === 'GET') return new Promise((resolve) => statuses.push(resolve)); return real(url, o); }}; \
             window.__previewVisit = {{ posts: () => posts.length, statuses: () => statuses.length, post: async (ok) => {{ const answered = answer(posts, ok ? {{ since: Date.now() }} : {{ error: 'rate_limited', message: 'within the minute' }}, ok ? 200 : 429); await new Promise((r) => setTimeout(r, 0)); return answered; }}, \
             status: async () => {{ const answered = answer(statuses, {{ page: {{ at: Date.now() }} }}); await new Promise((r) => setTimeout(r, 0)); return answered; }}, restore: () => {{ window.fetch = real; return true; }} }}; return true; }})()"
        ),
    )?;
    let post = |b: &mut Browser, ok: bool| b.eval(page, &format!("window.__previewVisit.post({ok})"));
    let reopen = |b: &mut Browser| -> Result<bool> {
        b.eval(page, "(document.getElementById('apps-link').click(), true)")?;
        Ok(b.until(page, &usable, wait))
    };

    // A success and a refusal, each answered after Apps was left: reopening
    // has no Asking… or refusal of the old visit, and the controls work.
    b.eval(page, &format!("({}?.click(), true)", control("card")))?;
    let asked = b.until(page, &asking, wait);
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings'", wait);
    post(b, true)?;
    let succeeded = reopen(b)?;
    b.eval(page, &format!("({}?.click(), true)", control("card")))?;
    b.until(page, &asking, wait);
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings'", wait);
    post(b, false)?;
    let refused = reopen(b)?;
    s.ok(
        "New preview answered after navigation: success or refusal leaves no old Asking…, refusal or disabled controls on reopen",
        asked && succeeded && refused,
        b.eval(page, &format!("{row}?.innerText ?? null"))?,
    );

    // Another open during the POST clears its Asking…. A newer POST started
    // before the old one answers stays busy when the old one completes.
    b.eval(page, &format!("({}?.click(), true)", control("card")))?;
    b.until(page, &asking, wait);
    let reopened = reopen(b)?;
    b.eval(page, &format!("({}?.click(), true)", control("card")))?;
    let newer = b.until(page, &asking, wait);
    post(b, true)?;
    let still_newer = b.eval(page, &asking)?;
    post(b, true)?;
    let polling = b.until(page, &taking, wait);
    let reopened_polling = reopen(b)?;
    s.ok(
        "clicking Apps again during the request clears Asking…, and an old completion does not unlock a newer request or leave polling state",
        reopened && newer && still_newer == true && polling && reopened_polling,
        b.eval(page, &format!("{row}?.innerText ?? null"))?,
    );

    // Polling had actually started before the repeated open. Its old status
    // answer cannot restore Taking… or disable the new visit's controls.
    b.eval(page, &format!("({}?.click(), true)", control("card")))?;
    post(b, true)?;
    b.until(page, "window.__previewVisit.statuses() > 0", wait);
    let during_poll = reopen(b)?;
    b.eval(page, "window.__previewVisit.status()")?;
    let settled = b.eval(page, &usable)?;
    b.eval(page, "window.__previewVisit.restore()")?;
    s.ok("clicking Apps again during polling clears Taking…, and the old status answer leaves the new visit usable", during_poll && settled == true, b.eval(page, &format!("{row}?.innerText ?? null"))?);
    Ok(())
}

/// A Dock write is not preview presentation: navigation and repeated opens
/// keep its switch busy, so no later choice can reach the server first. Once
/// it answers, later toggles proceed in order and the list and switch agree.
fn apps_dock_visit_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{app}\"]")));
    let dock = format!("{row}?.querySelector('[data-action=dock]')");
    let held = format!("{dock}?.disabled && window.__dockVisit.count() === 1");
    anyhow::ensure!(b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'true' && !{dock}?.disabled"), wait), "the previous Dock write has settled before holding the next one");
    b.eval(
        page,
        &format!(
            "(() => {{ const real = window.fetch.bind(window); const writes = []; window.fetch = (url, o) => {{ \
             if (String(url) === '/api/fragments/{app}/dock' && o?.method === 'PUT') {{ const answer = real(url, o); return new Promise((resolve) => writes.push({{ answer, resolve }})); }} return real(url, o); }}; \
             window.__dockVisit = {{ count: () => writes.length, release: async () => {{ const next = writes.shift(); if (!next) return false; const r = await next.answer; next.resolve(r); await new Promise((done) => setTimeout(done, 0)); return true; }}, \
             restore: () => {{ window.fetch = real; return true; }} }}; return true; }})()"
        ),
    )?;
    let release = |b: &mut Browser| b.eval(page, "window.__dockVisit.release()");
    let reopen = |b: &mut Browser| -> Result<bool> {
        b.eval(page, "(document.getElementById('apps-link').click(), true)")?;
        Ok(b.until(page, "location.pathname === '/apps'", wait))
    };
    let server_dock = |b: &mut Browser| {
        b.eval(page, &format!("fetch('/api/fragments', {{ headers: {{ 'x-fragment-shell': '1' }} }}).then((r) => r.json()).then((j) => j.fragments.find((f) => f.name === '{}').dock !== false)", app))
    };

    // The first answer lands after navigation and another open. Until then
    // there is one write alone; the next choice follows it.
    b.eval(page, &format!("({dock}?.click(), true)"))?;
    let first = b.until(page, &held, wait);
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings'", wait);
    let back = reopen(b)?;
    let again = reopen(b)?;
    let still_held = b.eval(page, &held)?;
    release(b)?;
    let off = b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'false' && !{dock}?.disabled"), wait);
    b.eval(page, &format!("({dock}?.click(), true)"))?;
    b.until(page, &held, wait);
    release(b)?;
    let on = b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'true' && !{dock}?.disabled"), wait);
    let server_on = server_dock(b)?;
    s.ok(
        "a held Dock write stays the only write across navigation and repeated opens; the next toggle follows it, and server and switch end at the last choice",
        first && back && again && still_held == true && off && on && server_on == true,
        json!({ "held": still_held, "switch": b.eval(page, &format!("{dock}?.getAttribute('aria-checked')"))?, "server": server_on }),
    );

    // The other order: the first answer lands while Apps is closed. Further
    // toggles and another repeated open remain serialized to the last choice.
    b.eval(page, &format!("({dock}?.click(), true)"))?;
    b.until(page, &held, wait);
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings'", wait);
    release(b)?;
    let closed_answer = reopen(b)? && b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'false' && !{dock}?.disabled"), wait);
    b.eval(page, &format!("({dock}?.click(), true)"))?;
    b.until(page, &held, wait);
    let repeated = reopen(b)?;
    let no_overlap = b.eval(page, &held)?;
    release(b)?;
    b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'true' && !{dock}?.disabled"), wait);
    b.eval(page, &format!("({dock}?.click(), true)"))?;
    b.until(page, &held, wait);
    release(b)?;
    let last = b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'false' && !{dock}?.disabled"), wait);
    let server_off = server_dock(b)?;
    s.ok(
        "with the earlier Dock answer before reopening too, subsequent toggles never overlap and the final server value and switch are the last choice",
        closed_answer && repeated && no_overlap == true && last && server_off == false,
        json!({ "held": no_overlap, "switch": b.eval(page, &format!("{dock}?.getAttribute('aria-checked')"))?, "server": server_off }),
    );
    // leave the app docked as the rest of shell-ui has it
    b.eval(page, &format!("({dock}?.click(), true)"))?;
    b.until(page, &held, wait);
    release(b)?;
    anyhow::ensure!(b.until(page, &format!("{dock}?.getAttribute('aria-checked') === 'true' && !{dock}?.disabled"), wait) && server_dock(b)? == true, "the app is docked again");
    b.eval(page, "window.__dockVisit.restore()")?;
    Ok(())
}

/// An open inline sharing view owns its document and typed invite across
/// an unrelated list update and changes to its own row's controls.
fn apps_sharing_refresh_ui(s: &mut Suite, b: &mut Browser, page: &Page, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{app}\"]")));
    b.eval(page, &format!("({row}.querySelector('[data-action=sharing]').click(), true)"))?;
    anyhow::ensure!(s.eventually(wait, || b.eval_in_frame(page, "/share/", "!!document.querySelector('input[name=email]')").ok() == Some(Value::Bool(true))), "inline sharing is ready");
    // Each eval_in_frame uses a new isolated JS world. A DOM marker is
    // shared across those worlds, but disappears if the frame reloads.
    b.eval_in_frame(page, "/share/", "(() => { document.documentElement.dataset.sharingVisit = 'kept'; const input = document.querySelector('input[name=email]'); input.value = 'friend@example.com'; input.focus(); return true; })()")?;
    let intact = |b: &mut Browser| b.eval_in_frame(page, "/share/", "document.documentElement.dataset.sharingVisit === 'kept' && document.querySelector('input[name=email]')?.value === 'friend@example.com' && document.activeElement === document.querySelector('input[name=email]')").ok() == Some(Value::Bool(true));
    let created = b.eval(page, "fetch('/api/fragments', { method: 'POST', headers: { 'x-fragment-shell': '1', 'content-type': 'application/json' }, body: JSON.stringify({ label: 'sharing-refresh-' + Date.now().toString(36) }) }).then(r => r.json())")?;
    let extra = created["name"].as_str().ok_or_else(|| anyhow::anyhow!("the unrelated app was created: {created}"))?;
    let selector = js(&format!("#apps-page .app-row[data-fragment=\"{extra}\"]"));
    let arrived = b.until(page, &format!("!!document.querySelector({selector})"), wait);
    s.ok("an unrelated app arriving keeps the sharing document, invite text and focus", arrived && intact(b), b.eval(page, &format!("{row}.querySelector('.app-sharing-frame')?.src"))?);
    let mut saved = true;
    for state in ["false", "true"] {
        b.eval(page, &format!("({row}.querySelector('[data-action=dock]').click(), true)"))?;
        saved &= b.until(page, &format!("{row}.querySelector('[data-action=dock]')?.getAttribute('aria-checked') === '{state}' && !{row}.querySelector('[data-action=dock]').disabled"), wait) && intact(b);
    }
    s.ok("a sharing row's Dock write and server refresh keep its document, invite text and focus", saved, b.eval(page, &format!("{row}.querySelector('[data-action=dock]')?.getAttribute('aria-checked')"))?);
    b.eval(page, &format!("fetch('/api/f/{extra}', {{ method: 'DELETE', headers: {{ 'x-fragment-shell': '1' }} }}).then(r => r.ok)"))?;
    b.until(page, &format!("!document.querySelector({selector})"), wait);
    b.eval_in_frame(page, "/share/", "(document.querySelector('button[data-done]').click(), true)")?;
    anyhow::ensure!(b.until(page, &format!("!{row}.querySelector('.app-sharing-frame')"), wait), "sharing closes after the refresh checks");
    Ok(())
}

/// The Apps page (#587), from the sidebar's Apps:
/// the owner's app listed (no chat or skills), with its card and who has
/// access; a kind this build does not know is listed as Other; its Dock
/// switch takes it off the dock and back, moving only as the list does;
/// New preview has it shot again (a second ask within the minute refused
/// under its row); Appearance makes an icon, which its row shows; Sharing
/// expands inline, whose change of who has access the row then says. Settings are
/// open, and open again at the end.
fn apps_ui(s: &mut Suite, b: &mut Browser, page: &Page, skills: &str, app: &str, chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(60);
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{app}\"]")));
    let control = |action: &str| format!("{row}?.querySelector('[data-action={action}]')");
    let docked = format!("!!document.querySelector({})", js(&format!("#apps [data-key=\"app:{app}\"]")));
    let absent = |name: &str| format!("!document.querySelector({})", js(&format!("#apps-page [data-fragment=\"{name}\"]")));
    b.eval(page, "(document.getElementById('apps-link').click(), true)")?;
    // its card, where the node shoots one
    let cards = s.shoots_cards();
    let carded = if cards { format!("{row}.querySelector('.app-row-card')?.src.startsWith('blob:')") } else { "true".to_string() };
    let listed = b.until(
        page,
        &format!("location.pathname === '/apps' && !!{row} && {row}.querySelector('.app-row-access')?.textContent.includes('Anyone with the link') && {carded} && {} && {}", absent(chat), absent(skills)),
        wait,
    );
    let _ = b.screenshot(page, &shots.join("apps-page.png"));
    s.ok(
        match cards {
            true => "the sidebar's Apps opens the Apps page (/apps): their app with its card and who can open it (Anyone with the link), and no chat or skills",
            false => "the sidebar's Apps opens the Apps page (/apps): their app and who can open it (Anyone with the link), and no chat or skills",
        },
        listed,
        b.eval(page, "document.getElementById('apps-page')?.innerText ?? null")?,
    );
    if !cards {
        s.skip_card("the Apps page shows their app's card");
    }

    let address = b.until(page, &format!("!!{row}?.querySelector('.app-row-url[href]')"), wait);
    b.eval(page, &format!("({}?.click(), true)", control("rename")))?;
    let inline_name = b.until(page, &format!("!!{row}?.querySelector('.app-name-input') && !document.querySelector('dialog[open]')"), wait);
    b.eval(page, &format!("(() => {{ const form = {row}.querySelector('.app-name-form'); const input = form.querySelector('input'); input.value = 'Renamed app'; input.dispatchEvent(new Event('input', {{ bubbles: true }})); form.requestSubmit(); return true; }})()"))?;
    let renamed = b.until(page, &format!("{row}?.querySelector('.app-row-title')?.textContent === 'Renamed app' && !{row}?.querySelector('.app-name-form')"), wait);
    s.ok("an app has its address and an Open action; its pencil saves the name inline without a dialog", address && inline_name && renamed, b.eval(page, &format!("{row}?.innerText ?? null"))?);

    // a newer platform's kind, added to the next list's answer as the wire
    // forwards it: unfamiliar, but not a chat, an agent or skills, so listed
    let future = "future-app--e2e";
    let future_row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment=\"{future}\"]")));
    b.eval(
        page,
        &format!(
            "(() => {{ const real = window.fetch; window.__appsRealFetch = real; window.fetch = async (url, o) => {{ const r = await real(url, o); \
             if (String(url) !== '/api/fragments' || (o?.method ?? 'GET') !== 'GET' || !r.ok) return r; \
             const list = await r.clone().json(); list.fragments.push({{ name: {}, role: 'owner', kind: 'site', title: 'Future app', sharing: {{ visibility: 'members' }} }}); \
             return new Response(JSON.stringify(list), {{ status: r.status, headers: {{ 'content-type': 'application/json' }} }}); }}; return true; }})()",
            js(future)
        ),
    )?;

    // the dock: off, then on again, the switch as the list says
    let on = b.eval(page, &format!("{}?.getAttribute('aria-checked')", control("dock")))?;
    b.eval(page, &format!("({}?.click(), true)", control("dock")))?;
    let off = b.until(page, &format!("{}?.getAttribute('aria-checked') === 'false' && !{}?.disabled && !{docked}", control("dock"), control("dock")), wait);
    let other = b.until(page, &format!("!!{future_row} && {future_row}.innerText.includes('Future app') && {future_row}.innerText.includes('Other') && !{future_row}.querySelector('[data-action=dock]')"), wait);
    s.ok("a kind the page does not know still lists as Other, with no Dock switch", other, b.eval(page, &format!("{future_row}?.innerText ?? null"))?);
    b.eval(page, "(window.fetch = window.__appsRealFetch, true)")?;
    b.eval(page, &format!("({}?.click(), true)", control("dock")))?;
    let back = b.until(page, &format!("{}?.getAttribute('aria-checked') === 'true' && {docked}", control("dock")), wait);
    s.ok("its Dock switch takes it off the dock and puts it back, the switch moving as the list does", on == "true" && off && back, b.eval(page, &format!("{row}?.innerText ?? null"))?);

    brains_page_ui(s, b, page, app)?;
    apps_dock_visit_ui(s, b, page, app)?;
    apps_sharing_refresh_ui(s, b, page, app)?;
    apps_response_races_ui(s, b, page, app)?;
    apps_arrival_ui(s, b, page)?;
    members_only_no_card_ui(s, b, page)?;
    apps_reach_ui(s, b, page, app)?;
    b.eval(page, &format!("(() => {{ if (!{row}?.querySelector('.icon-editor')) {}?.click(); return true; }})()", control("appearance")))?;
    apps_preview_visit_ui(s, b, page, app)?;

    if s.shoots_cards() {
        // its card shot again; asked again within the minute, refused under its row
        let before = b.eval(page, &format!("{row}?.querySelector('.app-row-card')?.src ?? null"))?;
        b.eval(page, &format!("({}?.click(), true)", control("card")))?;
        let taking = b.until(page, &format!("{}?.textContent === 'Taking a new preview…' && {}?.disabled", control("card"), control("card")), wait);
        let taken = b.until(page, &format!("{}?.textContent === 'New preview' && !{row}?.querySelector('.app-row-said')", control("card")), std::time::Duration::from_secs(120));
        b.eval(page, &format!("({}?.click(), true)", control("card")))?;
        let refused = b.until(page, &format!("/within the minute/.test({row}?.querySelector('.app-row-said')?.textContent ?? '') && {}?.textContent === 'New preview'", control("card")), wait);
        s.ok(
            "New preview has its card shot again: Taking a new preview… until the shot reports, then its card; asked again within the minute, it says so under the row",
            taking && taken && refused,
            json!({ "before": before, "after": b.eval(page, &format!("{row}?.querySelector('.app-row-card')?.src ?? null"))?, "row": b.eval(page, &format!("{row}?.innerText ?? null"))? }),
        );
    } else {
        s.skip_card("New preview has its card shot again: Taking a new preview… until the shot reports, then its card; asked again within the minute, it says so under the row");
    }

    if s.makes_icons() {
        // an icon made here: its first read is held until the loading row is in
        // the DOM, then fails. A share sheet opened and closed (no fragment
        // change, no navigation) draws again; after its refreshes settle, the
        // retry has succeeded into the live row rather than detached art
        b.eval(page, &format!("(() => {{ if (!{row}?.querySelector('.icon-editor')) {}?.click(); return true; }})()", control("appearance")))?;
        let sheet = b.until(page, "!!document.querySelector('#apps-page .icon-editor')", wait);
        b.eval(page, "(document.querySelector('#apps-page .icon-editor .icon-make button[type=submit]')?.click(), true)")?;
        let made = b.until(page, "document.querySelectorAll('#apps-page .icon-editor .icon-pick img').length > 0", wait);
        let reads = format!("*/api/f/{app}/icon?v=*");
        b.hold(page, &[&reads])?;
        b.eval(page, "(document.querySelector('#apps-page .icon-editor .icon-pick')?.click(), true)")?;
        let loading = b.until(page, &format!("!!{row}?.querySelector('.app-row-art .app-picture:not([data-unread]) .app-icon')"), wait) && s.eventually(wait, || b.held(page).is_ok_and(|h| !h.is_empty()));
        b.release(page, true)?;
        let unread = b.until(page, &format!("!!{row}?.querySelector('.app-row-art .app-picture[data-unread] .app-icon') && !{row}?.querySelector('.app-row-art img')"), wait);
        std::thread::sleep(std::time::Duration::from_millis(2200));
        b.eval(page, &format!("({}?.click(), true)", control("sharing")))?;
        let shared = b.until(page, &format!("!!{row}?.querySelector('.app-sharing-frame')"), wait);
        let ready = shared && s.eventually(wait, || b.eval_in_frame(page, "/share/", "!!document.querySelector('button[data-done]')").ok() == Some(Value::Bool(true)));
        let _ = b.eval_in_frame(page, "/share/", "(document.querySelector('button[data-done]').click(), true)");
        let closed = b.until(page, &format!("!{row}?.querySelector('.app-sharing-frame')"), wait);
        let settled = b.until(page, &format!("!!{row}?.querySelector('.app-row-access')?.textContent"), wait);
        std::thread::sleep(std::time::Duration::from_millis(500));
        let shown = b.until(page, &format!("(() => {{ const i = {row}?.querySelector('.app-row-art img'); return location.pathname === '/apps' && !!i && i.src.startsWith('blob:') && i.complete && i.naturalWidth === 256 && !{row}?.querySelector('.app-row-art [data-unread]'); }})()"), wait);
        s.ok(
            "its icon read fails after the loading row is drawn, then the same fragment's next draw retries and shows the loaded picture after refreshes settle",
            sheet && made && loading && unread && ready && closed && settled && shown,
            b.eval(page, &format!("{row}?.querySelector('.app-row-art')?.outerHTML.slice(0, 300) ?? null"))?,
        );
        b.eval(page, &format!("(() => {{ if (!{row}?.querySelector('.icon-editor')) {}?.click(); return true; }})()", control("appearance")))?;
        b.until(page, "!!document.querySelector('#apps-page .icon-editor')", wait);
        b.eval(page, "([...document.querySelectorAll('#apps-page .icon-editor .icon-actions button')].find((b) => b.textContent === 'Remove')?.click(), true)")?;
        let removed = b.until(page, &format!("!!{row}?.querySelector('.app-row-art .app-icon') && !{row}?.querySelector('.app-row-art img')"), wait);
        s.ok("removed, its glyph is back", removed, b.eval(page, &format!("{row}?.querySelector('.app-row-art')?.outerHTML.slice(0, 300) ?? null"))?);
    } else {
        s.skip_icon("its icon read fails after the loading row is drawn, then the same fragment's next draw retries and shows the loaded picture after refreshes settle");
        s.skip_icon("removed, its glyph is back");
    }

    // who has access, changed in its share sheet: Public, then back
    let visibility = |b: &mut Browser, v: &str| -> Result<bool> {
        b.eval(page, &format!("({}?.click(), true)", control("sharing")))?;
        let open = b.until(page, &format!("!!{row}?.querySelector('.app-sharing-frame')"), wait);
        let armed = format!("!!document.querySelector('button[name=visibility][value={v}]:not([disabled])')");
        let ready = open && s.eventually(wait, || b.eval_in_frame(page, "/share/", &armed).ok() == Some(Value::Bool(true)));
        let _ = b.eval_in_frame(page, "/share/", &format!("(document.querySelector('button[name=visibility][value={v}]').click(), true)"));
        let pressed = ready && s.eventually(wait, || b.eval_in_frame(page, "/share/", &format!("!!document.querySelector('button[value={v}][aria-pressed=true]')")).ok() == Some(Value::Bool(true)));
        let _ = b.eval_in_frame(page, "/share/", "(document.querySelector('button[data-done]').click(), true)");
        Ok(pressed && b.until(page, &format!("!{row}?.querySelector('.app-sharing-frame')"), wait))
    };
    let public = visibility(b, "public")? && b.until(page, &format!("{row}?.querySelector('.app-row-access')?.textContent.includes('Public')"), wait);
    let linked = visibility(b, "link")? && b.until(page, &format!("{row}?.querySelector('.app-row-access')?.textContent.includes('Anyone with the link')"), wait);
    s.ok("Sharing expands its isolated view inline; made Public there, its row says Public, and back to Anyone with the link", public && linked, b.eval(page, &format!("{row}?.innerText ?? null"))?);

    // back to settings, where the checks after these are
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings' && !!document.querySelector('#settings-data')", wait);
    Ok(())
}

/// Archive and Delete on the Brains page, as on Apps (apps-page.js; Paul,
/// 2026-11-17). Goal: Archive is on every live row, the person's own view
/// whatever their role, and folds it into Archived; Delete is on their own
/// alone, asks again under its row with its name typed back and what goes,
/// then deletes it for good; each row moves only once the list says so.
/// Its tabs too: their own on Made by me, the lent one on Shared with me,
/// whose filters by access each keep only what they name, each tab with its
/// own Archived; with nothing shared with them, no tabs.
/// Invalid: a brain shared with them (an editor) offers no Delete, and the
/// platform refuses them its delete.
fn apps_archive_delete_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(60);
    let in_page = |method: &str, path: &str, body: &str| {
        format!("fetch({}, {{ method: {}, headers: {{ 'x-fragment-shell': '1', 'content-type': 'application/json' }}, body: {body}, credentials: 'same-origin' }}).then(async (r) => ({{ status: r.status, body: await r.json().catch(() => null) }}))", js(path), js(method))
    };
    let made = b.eval(page, &in_page("POST", "/api/fragments", &js(&json!({ "label": "old-notes", "template": "brain", "title": "Old notes" }).to_string())))?;
    let mine = made["body"]["name"].as_str().unwrap_or_default().to_string();
    anyhow::ensure!(made["status"] == 200 && !mine.is_empty(), "their brain was not made: {made}");
    let me = api.who(session)?["id"].as_str().context("the person's identity")?.to_string();
    let other = api.person()?;
    let theirs = api.qualified(&other, "lent-notes")?;
    let r = api.create_with(&other, json!({ "name": theirs, "template": "brain", "title": "Lent notes" }))?;
    anyhow::ensure!(r.status == 200, "the other person's brain: {r}");
    let r = api.share(&theirs, &me, "editor")?;
    anyhow::ensure!(r.status == 200, "shared with them: {r}");

    let row = |name: &str| format!("document.querySelector({})", js(&format!("#brains-page .app-row[data-fragment=\"{name}\"]")));
    let live = |name: &str| format!("!!document.querySelector({})", js(&format!("#brains-page .apps-layout > .apps-list > .app-row[data-fragment=\"{name}\"]")));
    let folded = |name: &str| format!("!!document.querySelector({})", js(&format!("#brains-page .apps-archived .app-row[data-fragment=\"{name}\"]")));
    let control = |name: &str, action: &str| format!("{}?.querySelector('[data-action={action}]')", row(name));
    // the row's actions a person sees, by name
    let actions = |name: &str| format!("[...({}?.querySelectorAll('button[data-action]') ?? [])].filter((b) => b.checkVisibility()).map((b) => b.dataset.action)", row(name));
    // a tab (apps-page.js `accessView`: Made by me, Shared with me) chosen,
    // and a filter on Shared with me; `on(key)` whether that tab is chosen
    let pick = |b: &mut Browser, what: &str, key: &str| b.eval(page, &format!("(document.querySelector('#brains-page .{what}[data-key={key}]')?.click(), true)"));
    let on = |key: &str| format!("document.querySelector('#brains-page .apps-tab[data-key={key}]')?.getAttribute('aria-selected') === 'true'");
    let summary = "document.querySelector('#brains-page .apps-archived summary')?.textContent";
    b.eval(page, "(document.getElementById('brains-link').click(), true)")?;
    let shown = b.until(page, &format!("location.pathname === '/brains' && {} && !{} && {}", live(&mine), live(&theirs), on("mine")), wait);
    let own = b.eval(page, &actions(&mine))?;
    pick(b, "apps-tab", "shared")?;
    let lent_shown = b.until(page, &format!("{} && !{}", live(&theirs), live(&mine)), wait);
    let lent = b.eval(page, &actions(&theirs))?;
    let has = |v: &Value, a: &str| v.as_array().is_some_and(|l| l.iter().any(|x| x == a));
    s.ok(
        "on Brains, their own brain has Archive and Delete; one shared with them as an editor has Archive and no Delete",
        shown && lent_shown && has(&own, "archive") && has(&own, "delete") && has(&lent, "archive") && !has(&lent, "delete"),
        json!({ "own": own, "lent": lent }),
    );
    // Shared with me: the lent one saying Can edit, and its filters; each
    // keeps only what it names, Any access both; Made by me has none
    let filters = "document.querySelector('#brains-page .apps-filters')?.checkVisibility()";
    let lent_says = b.until(page, &format!("{filters} && {}?.querySelector('.app-row-meta')?.textContent === 'Can edit'", row(&theirs)), wait);
    pick(b, "apps-filter", "view")?;
    let view = b.until(page, &format!("!{} && document.querySelector('#brains-page .apps-empty')?.textContent === 'None you can only view.'", live(&theirs)), wait);
    pick(b, "apps-filter", "edit")?;
    let edit = b.until(page, &live(&theirs), wait);
    pick(b, "apps-filter", "view")?;
    b.until(page, &format!("!{}", live(&theirs)), wait);
    pick(b, "apps-filter", "any")?;
    let any = b.until(page, &live(&theirs), wait);
    let _ = b.screenshot(page, &shots.join("brains-shared-tab.png"));
    pick(b, "apps-tab", "mine")?;
    let mine_tab = b.until(page, &format!("{} && {} && !{} && !{filters}", on("mine"), live(&mine), live(&theirs)), wait);
    s.ok(
        "Shared with me lists the lent brain (Can edit) with filters by access: Can view keeps none, Can edit and Any access keep it; Made by me lists their own, no filters",
        lent_says && view && edit && any && mine_tab,
        b.eval(page, "document.getElementById('brains-page')?.innerText ?? null")?,
    );
    let refused = b.eval(page, &in_page("DELETE", &format!("/api/f/{theirs}"), "undefined"))?;
    let kept = api.status(&other, &theirs)?;
    s.ok("the platform refuses an editor's delete of it (403), and it stays", refused["status"] == 403 && kept.status == 200, json!({ "refused": refused, "status": kept.status }));

    // Archive: their own and the lent one, each folded into its tab's
    // Archived once the list says so
    b.eval(page, &format!("({}?.click(), true)", control(&mine, "archive")))?;
    let one = b.until(page, &format!("{} && !{} && {summary} === 'Archived (1)'", folded(&mine), live(&mine)), wait);
    pick(b, "apps-tab", "shared")?;
    b.until(page, &live(&theirs), wait);
    b.eval(page, &format!("({}?.click(), true)", control(&theirs, "archive")))?;
    let both = b.until(page, &format!("{} && !{} && !{} && {summary} === 'Archived (1)'", folded(&theirs), live(&theirs), folded(&mine)), wait);
    b.eval(page, "(document.querySelector('#brains-page .apps-archived').open = true, true)")?;
    let lent_folded = b.eval(page, &actions(&theirs))?;
    let _ = b.screenshot(page, &shots.join("brains-archived.png"));
    pick(b, "apps-tab", "mine")?;
    b.until(page, &folded(&mine), wait);
    b.eval(page, "(document.querySelector('#brains-page .apps-archived').open = true, true)")?;
    let own_folded = b.eval(page, &actions(&mine))?;
    let owners = api.signed(&other, "GET", "/api/fragments", None)?;
    let owners_row = owners.body["fragments"].as_array().and_then(|l| l.iter().find(|f| f["name"] == theirs.as_str()).cloned()).unwrap_or_default();
    s.ok(
        "Archive folds each into its own tab's Archived for them alone: Unarchive there (and Delete on their own), no Archive, and its owner's list unchanged",
        one && both
            && has(&own_folded, "unarchive") && has(&own_folded, "delete") && !has(&own_folded, "archive")
            && has(&lent_folded, "unarchive") && !has(&lent_folded, "delete") && !has(&lent_folded, "archive")
            && owners_row["name"] == theirs.as_str() && owners_row["archived"] != true,
        json!({ "own": own_folded, "lent": lent_folded, "owners": owners_row }),
    );
    // settled: each its Archive again, pressable, never left saying Archiving…
    let settled = |name: &str| format!("{} && {}?.textContent === 'Archive' && !{}.disabled", live(name), control(name, "archive"), control(name, "archive"));
    let empty_fold = "document.querySelector('#brains-page .apps-archived')?.hidden";
    b.eval(page, &format!("({}?.click(), true)", control(&mine, "unarchive")))?;
    let mine_back = b.until(page, &format!("{} && {empty_fold}", settled(&mine)), wait);
    pick(b, "apps-tab", "shared")?;
    b.until(page, &folded(&theirs), wait);
    b.eval(page, &format!("({}?.click(), true)", control(&theirs, "unarchive")))?;
    let theirs_back = b.until(page, &format!("{} && {empty_fold}", settled(&theirs)), wait);
    s.ok("Unarchive brings each back to its tab's list, its Archive pressable again", mine_back && theirs_back, b.eval(page, "document.getElementById('brains-page')?.innerText ?? null")?);
    pick(b, "apps-tab", "mine")?;
    b.until(page, &live(&mine), wait);

    // Delete: asked again under the row, its name typed back
    let form = format!("document.querySelector({})", js(&format!("#brains-page [data-delete-confirm=\"{mine}\"]")));
    let sure = format!("{form}?.querySelector('[data-action=delete-sure]')");
    b.eval(page, &format!("({}?.click(), true)", control(&mine, "delete")))?;
    let asked = b.until(page, &format!("{form}?.checkVisibility() && document.activeElement === {form}.querySelector('input') && {sure}.disabled"), wait);
    let says = b.eval(page, &format!("{form}?.innerText ?? null"))?;
    let typed = |b: &mut Browser, text: &str| b.eval(page, &format!("(() => {{ const i = {form}.querySelector('input'); i.value = {}; i.dispatchEvent(new Event('input', {{ bubbles: true }})); return {sure}.disabled; }})()", js(text)));
    let title_typed = typed(b, "Old notes")?;
    for (scheme, name) in [("light", "brains-delete-1280-light.png"), ("dark", "brains-delete-1280-dark.png")] {
        b.color_scheme(page, scheme)?;
        let _ = b.screenshot(page, &shots.join(name));
    }
    b.viewport(page, 390, 844, true)?;
    let fits = b.until(page, &format!("document.documentElement.scrollWidth <= innerWidth && {form}?.checkVisibility() && {form}.scrollWidth <= {form}.clientWidth"), wait);
    for (scheme, name) in [("light", "brains-delete-390-light.png"), ("dark", "brains-delete-390-dark.png")] {
        b.color_scheme(page, scheme)?;
        b.eval(page, &format!("({form}?.scrollIntoView({{ block: 'center' }}), true)"))?;
        let _ = b.screenshot(page, &shots.join(name));
    }
    b.color_scheme(page, "light")?;
    b.viewport(page, 1280, 800, false)?;
    s.ok(
        "Delete asks again under its row, saying what goes for everyone and that it can't be undone, with Delete unpressable until its name (not its title) is typed; it fits a phone's width",
        asked && title_typed == true
            && says.as_str().is_some_and(|t| t.contains("Delete Old notes?") && t.contains("Its pages, data and files go for everyone in it. This can't be undone.") && t.contains(&format!("Type {mine} to confirm")))
            && fits,
        json!({ "says": says, "titleTyped": title_typed, "fits": fits }),
    );
    let ready = typed(b, &mine)? == false;
    let _ = b.screenshot(page, &shots.join("brains-delete-ready.png"));
    b.eval(page, &format!("({sure}?.click(), true)"))?;
    let gone = b.until(page, &format!("!{}", row(&mine)), wait);
    let after = b.eval(page, &in_page("GET", &format!("/api/f/{mine}/status"), "undefined"))?;
    s.ok(
        "its name typed, Delete deletes it: its row leaves with the list, and it is gone (404)",
        ready && gone && after["status"] == 404,
        json!({ "ready": ready, "gone": gone, "status": after["status"] }),
    );

    // its owner deletes theirs: it leaves their page too, as their list is told
    // on Shared with me as it goes; with nothing else shared with them, the
    // tabs go with it
    pick(b, "apps-tab", "shared")?;
    anyhow::ensure!(b.until(page, &live(&theirs), wait), "{theirs} was not on Shared with me");
    let r = api.signed(&other, "DELETE", &format!("/api/f/{theirs}"), None)?;
    anyhow::ensure!(r.status == 200, "{theirs} was not deleted: {r}");
    let left = b.until(page, &format!("!{}", row(&theirs)), wait);
    let untabbed = b.until(page, "!document.querySelector('#brains-page .apps-tabs')?.checkVisibility() && !document.querySelector('#brains-page .apps-filters')?.checkVisibility()", wait);
    s.ok("deleted by its owner, the lent brain leaves their page, and with nothing shared with them the tabs go too", left && untabbed, b.eval(page, "document.getElementById('brains-page')?.innerText ?? null")?);
    // back to settings, where the checks after these are
    b.eval(page, "(document.getElementById('settings').click(), true)")?;
    b.until(page, "location.pathname === '/settings' && !!document.querySelector('#settings-data')", wait);
    Ok(())
}

fn open_beside_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, app: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    let host = open_chat(b, page);
    let ids = agent_ids(api, me.session, &["reader"])?;
    let pane = format!("document.querySelector({})", js(&format!("#stack .pane[data-key={}]", js(&format!("app:{app}")))));
    // its window closed first, so Open is what opens it
    b.eval(page, &format!("({pane}?.querySelector('button[aria-label=Close]')?.click(), true)"))?;
    let closed = b.until(page, &format!("!{pane}"), wait);
    let link = api.site_url(app, "?from=chat");
    let said = format!("Here it is: {link}, or [open the app]({link}) and the platform: {}/settings", api.base);
    let sent = say_in(s, b, page, &host, &said);
    let answered = s.eventually(agent_wait, || replies(api, me.session, &host, &ids[0], &link) == 1);
    let offers = format!(
        "(() => {{ const m = [...document.querySelectorAll('.msg.agent')].filter((m) => m.innerText.includes({l})).pop(); if (!m) return null; \
         return [...m.querySelectorAll('.md a')].filter((a) => ['http:', 'https:'].includes(a.protocol)).map((a) => ({{ href: a.href, open: a.nextElementSibling?.classList.contains('open-beside') ?? false }})); }})()",
        l = js(&link)
    );
    let mut links = Value::Null;
    let _ = s.eventually(wait, || {
        links = b.eval_in_frame(page, &host, &offers).unwrap_or(Value::Null);
        links.as_array().is_some_and(|l| l.len() == 3)
    });
    let want = json!([{ "href": link, "open": true }, { "href": link, "open": true }, { "href": format!("{}/settings", api.base), "open": false }]);
    s.ok("autolinks and markdown links in an agent's reply are offered Open for fragment pages; the platform is not", closed && sent && answered && links == want, json!({ "links": links, "want": want }));
    let _ = b.screenshot(page, &shots.join("desktop-open-offered.png"));
    let clicked = b.eval_in_frame(
        page,
        &host,
        &format!("(() => {{ const m = [...document.querySelectorAll('.msg.agent')].filter((m) => m.innerText.includes({})).pop(); const o = m?.querySelector('.open-beside'); o?.click(); return !!o; }})()", js(&link)),
    )?;
    let src = js(&format!("/auth/frame?name={app}&return=%2F%3Ffrom%3Dchat"));
    let opened = b.until(page, &format!("{pane}?.querySelector('iframe')?.dataset.src === {src} && document.getElementById('layout').classList.contains('right-open')"), wait);
    let landed = s.eventually(wait, || b.eval_in_frame(page, app, "location.search").ok() == Some(json!("?from=chat")));
    let _ = b.screenshot(page, &shots.join("desktop-open-beside.png"));
    s.ok(
        "Open opens that page beside the chat, in the viewer, at its path, signed in by the mint",
        clicked == true && opened && landed,
        b.eval(page, "[...document.querySelectorAll('#stack .pane')].map((p) => [p.dataset.key, p.querySelector('iframe')?.dataset.src])")?,
    );
    // a page that names no fragment's URL opens nothing
    let panes = "document.querySelectorAll('#stack .pane').length";
    let count = b.eval(page, panes)?;
    for url in ["https://example.com/", &format!("{}/settings", api.base), &api.site_url("not-a-name", "")] {
        b.eval_in_frame(page, &host, &format!("(parent.postMessage({{ fragment: 'open', url: {} }}, '*'), true)", js(url)))?;
    }
    std::thread::sleep(std::time::Duration::from_secs(1));
    let after = b.eval(page, panes)?;
    s.ok("asked to open a URL that is no fragment's page (another site, the platform, a host that is no name), the shell opens nothing", after == count, json!([count, after]));
    Ok(())
}

/// Another agent of the person's, made through the public API as the CLI
/// or an agent makes one (the shell makes only the first): its fragment,
/// its job, assigned to their computer, its own chat with it in it, and
/// its hello. Its fragment, its chat and its identity.
fn extra_agent(api: &Api, session: &str, label: &str, title: &str, job: &str) -> Result<(String, String, String)> {
    let call = |method: &'static str, path: &str, body: Value| shell(api, session, method, path, Some(&body), &[]);
    let name = |r: &Reply| r.body["name"].as_str().unwrap_or("").to_string();
    let made = call("POST", "/api/fragments", json!({ "label": label, "template": "agent", "title": title }))?;
    anyhow::ensure!(made.status == 200, "the agent: {made}");
    let agent = name(&made);
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let computer = computers.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    let assigned = call("PUT", &format!("/api/computers/{computer}/agents/{agent}"), json!({}))?;
    let id = assigned.body["agents"].as_array().into_iter().flatten().find(|a| a["fragment"] == agent.as_str()).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string();
    anyhow::ensure!(fragment_core::npub::is_identity(&id), "its computer took it: {assigned}");
    let files = json!([{ "path": "SOUL.md", "text": format!("{job}\n") }, { "path": "agent.json", "text": "{\n  \"tier\": \"cheap\"\n}\n" }]);
    let wrote = call("POST", &format!("/api/f/{agent}/files"), json!({ "key": "agent-job", "message": "its job", "files": files }))?;
    let deployed = call("POST", &format!("/api/f/{agent}/deploy"), json!({}))?;
    anyhow::ensure!(wrote.status == 200 && deployed.status == 200, "its job: {wrote} {deployed}");
    let made = call("POST", "/api/fragments", json!({ "label": format!("{label}-chat"), "template": "chat", "title": title }))?;
    anyhow::ensure!(made.status == 200, "its chat: {made}");
    let chat = name(&made);
    let joined = call("PUT", &format!("/api/f/{chat}/members/{id}"), json!({ "role": "editor" }))?;
    let hello = call("POST", &format!("/api/f/{agent}/channels/tasks"), json!({ "id": "hello", "body": { "kind": "routine", "chat": chat, "text": "You were just made: say hello." } }))?;
    anyhow::ensure!(joined.status == 200 && hello.status == 200, "it joins its chat: {joined} {hello}");
    Ok((agent, chat, id))
}

/// The sidebar's sections (Paul, 2026-10-31: one per agent of theirs, its
/// hero then its chats): each hero's name, its face's colour, its fragment
/// (its key), and the chats under it, in order, up to the next hero or Shared.
const HEROES: &str = "(() => { const out = []; for (const e of document.getElementById('chats').children) { \
    if (e.classList.contains('agent-hero')) out.push({ name: e.querySelector('.title')?.textContent ?? null, face: e.querySelector('.agent-avatar')?.style.getPropertyValue('--agent-color') || null, fragment: e.dataset.key.slice(6), chats: [] }); \
    else if (e.dataset.key === 'head:shared') break; \
    else if (e.dataset.key?.startsWith('chat:') && out.length) out.at(-1).chats.push(e.dataset.key.slice(5)); } return out; })()";

/// What an agent's hero's menu offers (opened, read and closed again): the
/// hero `hero` names (its `[data-key]` selector).
fn hero_menu(b: &mut Browser, page: &Page, hero: &str) -> Result<Vec<String>> {
    b.click(page, hero)?;
    b.until(page, "!document.getElementById('menu').hidden && document.getElementById('menu').classList.contains('agent-menu')", std::time::Duration::from_secs(5));
    let items = strings(&b.eval(page, "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)")?);
    b.press(page, "Escape", false)?;
    b.until(page, "document.getElementById('menu').hidden", std::time::Duration::from_secs(5));
    Ok(items)
}

/// Several agents (Paul, 2026-10-31: the sidebar is a section per agent,
/// one UI for any number). With one agent, it is one section: its hero, its
/// chats under it (`one`, read before the second was made); another agent
/// made elsewhere (the CLI, an agent) adds its own section after the main
/// agent's, with no reload, its chat under its hero. Each hero shows its
/// agent's face in that agent's colour; a row shows none. A hero's menu
/// starts a new chat with its agent alone. Renamed elsewhere, its hero
/// follows with no reload, in its place, and once it is renamed back nothing
/// the shell draws says the name it had.
#[allow(clippy::too_many_arguments)]
fn agents_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, first_title: &str, one: &Value, first_chat: &str, reader: &str, reader_chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    let chat_row = |name: &str| format!("#chats [data-key={}]", js(&format!("chat:{name}")));
    let hero = |fragment: &str| format!("#chats [data-key={}]", js(&format!("agent:{fragment}")));
    let both = js(&format!("{first_title},Reader"));
    let listed = b.until(page, &format!("({HEROES}).map((h) => h.name).join() === {both} && ({HEROES})[1].chats.includes({})", js(reader_chat)), agent_wait);
    let heroes = b.eval(page, HEROES)?;
    let _ = b.screenshot(page, &shots.join("desktop-agents.png"));
    let first_name = |h: &Value| h["name"].as_str().map(str::to_string);
    s.ok(
        "with one agent, the sidebar is its section, its hero naming it over its chats; another agent made elsewhere adds its own section after the main agent's, with no reload, its chat under its hero",
        one.as_array().is_some_and(|l| l.len() == 1 && first_name(&l[0]).as_deref() == Some(first_title) && l[0]["chats"].as_array().is_some_and(|c| c.contains(&json!(first_chat))))
            && listed
            && heroes[0]["chats"].as_array().is_some_and(|c| c.contains(&json!(first_chat))),
        json!({ "one": one, "two": heroes, "chats": b.eval(page, "document.getElementById('chats').innerText")? }),
    );
    // each hero shows its agent's face, in that agent's colour (its
    // identity's); the rows under it show none
    let first_label = label_of(first_chat).trim_end_matches("-chat").to_string();
    let ids = agent_ids(api, session, &[first_label.as_str(), "reader"])?;
    let colour = |b: &mut Browser, id: &str| colour_of(b, page, id);
    let (main_colour, reader_colour) = (colour(b, &ids[0])?, colour(b, &ids[1])?);
    let faceless = b.eval(page, "!document.querySelector('#chats .chat-row .agent-avatar')")?;
    s.ok(
        "each hero shows its agent's face in that agent's colour, and their chats' rows show none",
        heroes[0]["face"] == main_colour && heroes[1]["face"] == reader_colour && main_colour.is_string() && faceless == true,
        json!({ "heroes": heroes, "main": main_colour, "reader": reader_colour }),
    );
    // its hello over, as the sidebar says it: its chat's row shows what it
    // said, no longer Working. Until then its menu starts with "Working in
    // Reader", and a turn's end reaches the list up to `LISTED_MIN_GAP_MS`
    // after it ends (cell/src/listed.rs)
    let row = format!("document.querySelector({})", js(&chat_row(reader_chat)));
    let rested = b.until(page, &format!("!{row}?.querySelector('.agent-doing') && ({row}?.querySelector('.chat-preview')?.textContent ?? '').startsWith('echo: [your routine] ')"), agent_wait);
    // its hero's New chat: a new chat with it alone, never with the main agent
    b.click(page, &hero(reader))?;
    let menu = b.until(page, "!document.getElementById('menu').hidden && document.getElementById('menu').classList.contains('agent-menu')", wait);
    let offered = strings(&b.eval(page, "[...document.querySelectorAll('#menu button')].map((b) => b.textContent)")?);
    let picked = menu && b.eval(page, "(() => { const i = [...document.querySelectorAll('#menu button')].find((b) => b.textContent === 'New chat'); i?.click(); return !!i; })()")? == true;
    let opened = b.until(page, "document.getElementById('chat-title').textContent === 'New chat' && !document.querySelector('#chats .making') && !document.querySelector('#frames .making-standin') && [...document.querySelectorAll('#frames iframe')].some((f) => !f.hidden)", wait);
    let made = own_named(api, session, "reader-chat-2")?;
    let members = shell(api, session, "GET", &format!("/api/f/{made}/members"), None, &[])?;
    let agents: Vec<Value> = members.body["members"].as_array().into_iter().flatten().filter(|m| m["kind"] == "agent").map(|m| m["principal"].clone()).collect();
    s.ok(
        "the Reader's hero opens its menu (New chat, Rename, Pin to top, its profile, its screen), and its New chat makes a chat with it alone, labelled as its",
        rested && offered == ["New chat", "Rename…", "Pin to top", "Its profile", "Its screen"] && picked && opened && open_chat(b, page) == made && agents == vec![json!(ids[1])],
        json!({ "rested": rested, "offered": offered, "made": made, "agents": agents }),
    );
    // let go, so the newest chats below are the ones they make
    let r = shell(api, session, "PUT", &format!("/api/fragments/{made}/archived"), Some(&json!({ "archived": true })), &[])?;
    anyhow::ensure!(r.status == 200 && b.until(page, &format!("!document.querySelector({})", js(&chat_row(&made))), wait), "its new chat archived: {r}");
    // renamed elsewhere: its hero follows, in its place; renamed back, no copy of the other
    let named = |b: &mut Browser, name: &str| b.until(page, &format!("({HEROES}).map((h) => h.name).join() === {}", js(&format!("{first_title},{name}"))), wait);
    let renamed = retitle(api, session, reader, "Ingrid")? && named(b, "Ingrid");
    let back = retitle(api, session, reader, "Reader")? && named(b, "Reader");
    let hits = b.eval(page, &format!("({OLD_NAME_SWEEP})({})", js("Ingrid")))?;
    s.ok(
        "renamed elsewhere, its hero follows with no reload, its section where it was; renamed back, nothing the shell draws says the name it had",
        renamed && back && hits == json!([]),
        json!({ "renamed": renamed, "back": back, "hits": hits }),
    );
    pinned_agent_ui(s, api, b, page, session, first_title, reader, reader_chat, shots)?;
    hero_edge_kept_ui(s, api, b, page, session, reader)
}

/// What a hero drawn again shows of the edge it kept, read as it is drawn
/// (`HERO` its selector): its edge's three properties, and what the
/// page's CSP refused meanwhile.
const HERO_EDGE_WATCH: &str = r#"(() => {
  const was = document.querySelector(HERO), seen = { refused: [], drawn: null };
  window.__heroEdge = seen;
  document.addEventListener("securitypolicyviolation", (e) => seen.refused.push(`${e.violatedDirective} ${e.sourceFile}:${e.lineNumber}`), true);
  // lit as the pointer lights it (chat-list.js `lightEdge`)
  for (const [prop, value] of [["--edge-x", "12px"], ["--edge-y", "7px"], ["--edge-light", "0.5"]]) was.style.setProperty(prop, value);
  new MutationObserver((_, watch) => {
    const now = document.querySelector(HERO);
    if (!now || now === was || !now.querySelector(".pin-mark")) return;
    seen.drawn = ["--edge-x", "--edge-y", "--edge-light"].map((prop) => now.style.getPropertyValue(prop));
    watch.disconnect();
  }).observe(document.getElementById("chats"), { childList: true });
  return true;
})()"#;

/// An agent's hero drawn again keeps the edge its pointer lit
/// (chat-list.js `hero`), copied by the CSSOM: the shell's CSP refuses a
/// style attribute set from a string, so a copy by `setAttribute` never
/// applied and was a violation in the console at every drawing (Paul's
/// preview console, 2026-11-19). Method: the Reader's hero lit as the
/// pointer lights it, then pinned by the API (the list's watch draws it
/// again: a new node, with its pin mark), the new node read as it is
/// drawn; unpinned after.
fn hero_edge_kept_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, reader: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let hero = format!("#chats [data-key={}]", js(&format!("agent:{reader}")));
    let pin = |on: bool| shell(api, session, "PUT", &format!("/api/fragments/{reader}/pinned"), Some(&json!({ "pinned": on })), &[]);
    anyhow::ensure!(b.eval(page, &HERO_EDGE_WATCH.replace("HERO", &js(&hero)))? == true, "the Reader's hero is drawn");
    let r = pin(true)?;
    anyhow::ensure!(r.status == 200, "pinning the Reader: {r}");
    let drawn = b.until(page, "window.__heroEdge.drawn !== null", wait);
    let seen = b.eval(page, "window.__heroEdge")?;
    s.ok(
        "an agent's hero drawn again (pinned elsewhere) keeps the edge its pointer lit, and the shell's CSP refuses nothing as it is drawn",
        drawn && seen["drawn"] == json!(["12px", "7px", "0.5"]) && seen["refused"] == json!([]),
        &seen,
    );
    let r = pin(false)?;
    anyhow::ensure!(r.status == 200 && b.until(page, &format!("!document.querySelector({})", js(&format!("{hero} .pin-mark"))), wait), "unpinning the Reader: {r}");
    Ok(())
}

/// Their agents' order in the sidebar (FIN-404; Paul, 2026-11-07: a
/// sidebar matter, nothing deeper): an agent's hero's Pin to top puts its
/// section first, marked pinned, its chats still under it, and the rest
/// after it in their computer's order; it is their list's row's `pinned`
/// (the one order every device of theirs reads). Its Unpin puts it back.
#[allow(clippy::too_many_arguments)]
fn pinned_agent_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, first_title: &str, reader: &str, reader_chat: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let hero = format!("#chats [data-key={}]", js(&format!("agent:{reader}")));
    let order = |names: &str| format!("({HEROES}).map((h) => h.name).join() === {}", js(names));
    let pick = |b: &mut Browser, text: &str| -> Result<bool> {
        b.click(page, &hero)?;
        let open = b.until(page, "!document.getElementById('menu').hidden && document.getElementById('menu').classList.contains('agent-menu')", wait);
        Ok(open && menu_item(b, page, text)?)
    };
    let pinned = pick(b, "Pin to top")?;
    let first = b.until(page, &format!("{} && ({HEROES})[0].chats.includes({}) && !!document.querySelector({})", order(&format!("Reader,{first_title}")), js(reader_chat), js(&format!("{hero} .pin-mark"))), wait);
    let row = own_row_of(api, session, reader);
    let menu = hero_menu(b, page, &hero)?;
    let _ = b.screenshot(page, &shots.join("desktop-agent-pinned.png"));
    s.ok(
        "an agent's Pin to top puts its section first in the sidebar, marked pinned, its chat still under it, their main agent's after it; it is their list row's pinned, and its menu then offers Unpin",
        pinned && first && row["pinned"] == json!(true) && menu.iter().any(|m| m == "Unpin"),
        json!({ "heroes": b.eval(page, HEROES)?, "row": row, "menu": menu }),
    );
    // on a phone: the list, the pinned agent first
    let wide = b.eval(page, "[innerWidth, innerHeight]")?;
    // (narrow and settled first: the wide layout's open sidebar closes as it narrows)
    let settled = "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)";
    let left_open = "document.getElementById('layout').classList.contains('left-open')";
    b.viewport(page, 390, 844, true)?;
    let narrow = b.until(page, &format!("innerWidth === 390 && document.getElementById('layout').classList.contains('narrow') && {settled}"), wait);
    if b.eval(page, left_open)? != true {
        b.eval(page, "(document.getElementById('toggle-left').click(), true)")?;
    }
    let phone = narrow && b.until(page, &format!("{left_open} && document.querySelector('.sidebar-shell').getBoundingClientRect().width >= innerWidth - 2 && {settled} && {}", order(&format!("Reader,{first_title}"))), wait);
    let _ = b.screenshot(page, &shots.join("phone-390-agent-pinned.png"));
    let phone_heroes = b.eval(page, HEROES)?;
    b.eval(page, "(document.getElementById('scrim').click(), true)")?;
    b.until(page, &format!("!{left_open}"), wait);
    let (w, h) = (wide[0].as_u64().unwrap_or(1280) as u32, wide[1].as_u64().unwrap_or(900) as u32);
    b.viewport(page, w, h, false)?;
    // wide again, its sidebar open as it was, before the next press, which goes by where things are
    b.until(page, &format!("innerWidth === {w} && !document.getElementById('layout').classList.contains('narrow') && {settled}"), wait);
    if b.eval(page, left_open)? != true {
        b.eval(page, "(document.getElementById('toggle-left').click(), true)")?;
    }
    let back = b.until(page, &format!("{left_open} && document.querySelector({})?.getBoundingClientRect().width > 0 && {settled}", js(&hero)), wait);
    s.ok("on a phone the list shows the pinned agent first too", phone && back, json!({ "heroes": phone_heroes, "back": back }));
    let unpinned = pick(b, "Unpin")?;
    let again = b.until(page, &format!("{} && !document.querySelector({})", order(&format!("{first_title},Reader")), js(&format!("{hero} .pin-mark"))), wait);
    let row = own_row_of(api, session, reader);
    s.ok(
        "its Unpin puts it back after their main agent, unmarked, and their list's row no longer pins it",
        unpinned && again && row.get("pinned").is_none_or(|p| p == &json!(false)),
        json!({ "heroes": b.eval(page, HEROES)?, "row": row }),
    );
    Ok(())
}

/// Another agent, added in Settings' Agents (Paul, 2026-10-30): a name and
/// a role, then made as the first run's agent is, in its own chat, which
/// opens at once with the making's steps; its chat's row names it with its
/// role's tag once the list does, it says hello first, and its job names
/// no role (its runtime tells it). Its role edited in Settings follows on
/// that row with no reload; taken away, the tag goes.
fn add_agent_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    b.viewport(page, 1280, 900, false)?;
    // its sidebar drawn again: the page leaves a phone's layout a moment
    // after the viewport does, and Settings' row has no box until then
    b.until(page, "!document.getElementById('layout').classList.contains('narrow') && document.getElementById('settings').getBoundingClientRect().width > 0", wait);
    // each agent's settings read (agent.json) held until New agent shows,
    // so the cards are drawn reading, however warm the reads
    b.eval(page, "(() => { const f = window.fetch; window.__settingsReads = []; window.fetch = (u, o) => (String(u).includes('path=agent.json') && !window.__settingsReadsGo) ? new Promise((res) => window.__settingsReads.push(() => res(f(u, o)))) : f(u, o); return true; })()")?;
    // and nothing else that changes Settings' Computer, above Agents (a
    // read of the computer: the list's `load`, a wake, its notices) lands
    // from Settings' opening through New agent's press: those asked from
    // here on held, and those already on their way read and drawn first
    // (the page's `__computerHold`, known from its start)
    b.eval(page, "window.__computerHold.hold()")?;
    let settled = b.until(page, "window.__computerHold.settled", wait);
    let earlier = b.eval(page, "window.__computerHold.earlier")?;
    b.click(page, "#settings")?;
    // one button, New agent, opens its dialog. It stays where it showed as
    // each agent's card reads its settings (its Model pick read: Hermes'
    // `data-model-for`, a Claude agent's `data-claude-model-for`), so the
    // press measured for it lands on it (FIN-424: a card that grew as its
    // read answered moved it from under that press)
    let offered = b.until(page, "!!document.querySelector('#settings-page .agent-add-open') && !document.getElementById('new-agent')?.open", wait);
    let shown = b.eval(
        page,
        "(() => { const r = document.querySelector('#settings-page .agent-add-open').getBoundingClientRect(); \
          return { at: [r.x, r.y], reading: [...document.querySelectorAll('#settings-page .agent-summary-item[data-from-settings] dd')].map((d) => d.textContent), held: window.__settingsReads.length }; })()",
    )?;
    b.eval(page, "(window.__settingsReadsGo = true, window.__settingsReads.forEach((r) => r()), true)")?;
    let models_read = b.until(
        page,
        "(() => { const cards = [...document.querySelectorAll('#settings-page .agent-setting')]; \
          return cards.length > 0 && cards.every((c) => !!c.querySelector('select[data-model-for][data-read], select[data-claude-model-for][data-read]')); })()",
        wait,
    );
    let read = b.eval(page, "(() => { const r = document.querySelector('#settings-page .agent-add-open').getBoundingClientRect(); return [r.x, r.y]; })()")?;
    s.ok(
        "Settings' agent cards keep their size as their models are read: drawn reading, New agent stays where it showed",
        settled
            && offered
            && shown["held"].as_u64().is_some_and(|n| n > 0)
            && shown["reading"].as_array().is_some_and(|r| !r.is_empty() && r.iter().all(|t| t == "Reading…"))
            && models_read
            && shown["at"] == read,
        json!({ "shown": shown, "read": read, "settled": settled, "earlier": earlier, "held": b.eval(page, "window.__computerHold.held()")? }),
    );
    b.click(page, "#settings-page .agent-add-open")?;
    b.eval(page, "window.__computerHold.release()")?;
    let unfolded = b.until(page, "document.getElementById('new-agent')?.open === true && !document.querySelector('#new-agent .agent-add').hidden", wait);
    // what it runs on: Hermes alone, no choice, while Claude Code is left out
    // of new agents (agent-settings.js `NEW_AGENT_RUNTIMES`, Paul, 2026-11-03)
    let runs = b.eval(page, "[...document.querySelectorAll('#new-agent .agent-add-runtime option')].map((o) => [o.value, o.selected])")?;
    b.eval(page, &fill("#new-agent .agent-add-name", "Wren"))?;
    b.eval(page, &fill("#new-agent .agent-add-role", "editor"))?;
    let _ = b.screenshot(page, &shots.join("settings-add-agent.png"));
    // its dialog not open, nothing is asked: the check below says so
    b.eval(page, "(document.querySelector('#new-agent .agent-add')?.requestSubmit(), true)")?;
    let mut chat = String::new();
    let made = s.eventually(wait, || own_named(api, session, "wren-chat").map(|c| chat = c).is_ok());
    let opened = made && b.until(page, &format!("!document.getElementById('new-agent')?.open && location.pathname === '/' && document.getElementById('chat-title').textContent === {} && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(FIRST_CHAT), js(&chat)), wait);
    // its frame opened for the making's steps (its card, gone once it is ready)
    let card = opened && b.eval(page, &format!("[...document.querySelectorAll('#frames iframe')].find((f) => f.dataset.fragment === {})?.dataset.src.includes('setup%3D1') ?? false", js(&chat)))? == true;
    let listed = b.until(page, &format!("({HEROES}).some((h) => h.name === 'Wren' && h.chats.includes({}))", js(&chat)), agent_wait);
    let agent = own_named(api, session, "wren")?;
    // its role: its list row's (its fragment.json's `meta.role`), which the sidebar shows none of
    let role = || own_row_of(api, session, &agent)["agentRole"].clone();
    let id = agent_ids(api, session, &["wren"])?.remove(0);
    let (hello, seen) = said_hello(s, api, session, &chat, &id, agent_wait);
    let job = shell(api, session, "GET", &format!("/api/f/{agent}/file?path=SOUL.md"), None, &[])?.text;
    let runtime = serde_json::from_str::<Value>(&shell(api, session, "GET", &format!("/api/f/{agent}/file?path=agent.json"), None, &[])?.text).ok().map(|j| j["runtime"].clone());
    let _ = b.screenshot(page, &shots.join("desktop-agent-added.png"));
    s.ok(
        "Add agent, in Settings (a name and a role): its chat opens at once, for the making's steps; once made, its own section's hero names it over that chat, its role is its list row's, it says hello first, and its job names no role",
        offered && unfolded && card && listed && role() == json!("editor") && hello && !job.is_empty() && !job.contains("editor"),
        json!({ "chat": chat, "hello": seen, "job": job }),
    );
    s.ok(
        "Add offers no runtime to choose, Claude Code left out of new agents: Wren, added, runs on Hermes (its agent.json names no runtime)",
        runs == json!([]) && runtime == Some(Value::Null),
        json!({ "offered": runs, "runtime": runtime }),
    );
    // its role, edited in Settings, then taken away
    b.click(page, "#settings")?;
    let field = format!("document.querySelector({})", js(&format!("[data-role-for={}]", js(&agent))));
    b.until(page, &format!("{field}?.value === 'editor'"), wait);
    let set = |b: &mut Browser, role: &str| b.eval(page, &format!("(() => {{ const f = {field}; f.value = {}; f.dispatchEvent(new Event('change')); return true; }})()", js(role)));
    set(b, "copy editor")?;
    let edited = s.eventually(wait, || role() == json!("copy editor"));
    set(b, "")?;
    let gone = s.eventually(wait, || role().is_null()) && b.until(page, &format!("({HEROES}).some((h) => h.name === 'Wren')"), wait);
    s.ok(
        "its role edited in Settings is its list row's, with no reload; taken away, the row says none, and its hero stays",
        edited && gone,
        json!({ "role": role() }),
    );
    Ok(())
}

/// Settings' Computer, its Screens row: a button for each agent with a
/// screen, three here (the first agent, the Reader and Wren). Its words
/// stay readable however many buttons it has: at a desktop's width the
/// buttons go under them once they don't fit beside them, never squeezing
/// them to a letter a line (preview, 2026-11-30: three agents' buttons
/// did); on a phone they stack under them. Every button stays in the row,
/// under its words.
fn screens_row_ui(s: &mut Suite, b: &mut Browser, page: &Page, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    b.viewport(page, 1280, 900, false)?;
    b.click(page, "#settings")?;
    // the row: the buttons it shows, its words' width and lines, and
    // whether each button is inside it and under its words
    let measure = "(() => { const shown = [...document.querySelectorAll('#settings-page [data-screen-for]')].filter((n) => n.checkVisibility()); \
        const row = shown[0]?.closest('.settings-line'); const sub = row?.querySelector('.settings-sub'); if (!sub) return null; \
        const r = row.getBoundingClientRect(), w = sub.getBoundingClientRect(); \
        return { width: innerWidth, buttons: shown.length, words: Math.round(w.width), lines: Math.round(w.height / parseFloat(getComputedStyle(sub).lineHeight)), \
          inside: shown.every((n) => { const x = n.getBoundingClientRect(); return x.left >= r.left - 1 && x.right <= r.right + 1 && x.top >= r.top - 1 && x.bottom <= r.bottom + 1; }), \
          under: shown.every((n) => n.getBoundingClientRect().top >= w.bottom) }; })()";
    let mut seen = vec![];
    let mut readable = true;
    for (width, height, mobile) in [(1280, 900, false), (390, 844, true)] {
        b.viewport(page, width, height, mobile)?;
        readable &= b.until(page, &format!("(() => {{ const m = {measure}; return !!m && m.width === {width} && m.buttons === 3 && m.words >= 150 && m.lines <= 3 && m.inside && m.under; }})()"), wait);
        seen.push(b.eval(page, measure)?);
        b.eval(page, "(document.querySelector('#settings-page [data-screen-for]')?.closest('.settings-line')?.scrollIntoView({ block: 'center' }), true)")?;
        let _ = b.screenshot(page, &shots.join(format!("settings-screens-{width}.png")));
    }
    b.viewport(page, 1280, 900, false)?;
    s.ok(
        "Settings' Screens row with three agents' buttons keeps its words readable, at least 150 px wide in at most three lines, at a desktop's width and a phone's, every button inside the row and under its words",
        readable,
        json!(seen),
    );
    Ok(())
}

/// "Let Finite diagnose", in Settings' Agents (FIN-1108): each agent on the
/// person's computer offers it. Valid: pressed, every agent's row says until
/// when Finite can see how its calls go, and their computer's view says so,
/// a day from now. Replay: Turn off ends it at once, every row and the view
/// saying so. Shown off and on, wide and narrow, light and dark, for review.
fn diagnose_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let rows = "[...document.querySelectorAll('#settings-page [data-diagnose]')]";
    let says = |on: bool| {
        let (words, button) = if on { ("startsWith('Finite can see how ')", "=== 'Turn off'") } else { ("includes('Let Finite see how its calls go for a day')", ".startsWith('Let Finite diagnose ')") };
        format!("{rows}.length >= 2 && {rows}.every((r) => r.querySelector('span')?.textContent.{words} && !r.querySelector('button')?.hidden && r.querySelector('button').textContent{button})")
    };
    let until = || shell(api, session, "GET", "/api/computers", None, &[]).ok().map(|r| r.body["computers"][0]["diagnoseUntil"].clone()).unwrap_or(Value::Null);
    let press = format!("({rows}[0]?.querySelector('button')?.click(), true)");
    b.viewport(page, 1280, 900, false)?;
    let off = b.until(page, &says(false), wait) && until().is_null();
    // each row, off and on, wide and narrow, light and dark, for review
    let shoot = |b: &mut Browser, state: &str| -> Result<()> {
        for scheme in ["light", "dark"] {
            b.color_scheme(page, scheme)?;
            for (width, height, mobile) in [(1280, 900, false), (390, 844, true)] {
                b.viewport(page, width, height, mobile)?;
                b.eval(page, &format!("({rows}[0]?.scrollIntoView({{ block: 'center' }}), true)"))?;
                let _ = b.screenshot(page, &shots.join(format!("settings-diagnose-{state}-{width}-{scheme}.png")));
            }
        }
        b.color_scheme(page, "light")?;
        b.viewport(page, 1280, 900, false)
    };
    shoot(b, "off")?;
    // by their computer's own clock, which the checks before moved on
    let computers = shell(api, session, "GET", "/api/computers", None, &[])?;
    let id = computers.body["computers"][0]["computer"].as_str().unwrap_or("");
    let now = || -> Result<i64> { super::computers::clock_of(api, id)?["now"].as_i64().context("its clock") };
    let asked = now()?;
    b.eval(page, &press)?;
    let on = b.until(page, &says(true), wait);
    let set = until();
    let day_most = now()? + 24 * 3_600_000;
    let day = set.as_i64().is_some_and(|u| u >= asked + 24 * 3_600_000 - 5_000 && u <= day_most);
    shoot(b, "on")?;
    let shown = b.eval(page, &format!("{rows}.map((r) => r.innerText)"))?;
    b.eval(page, &press)?;
    let ended = b.until(page, &says(false), wait) && until().is_null();
    s.ok(
        "Let Finite diagnose: offered for each agent on the computer; pressed, every agent's row says until when and the computer's view says a day from now; Turn off ends it at once",
        off && on && day && ended,
        json!({ "off": off, "on": on, "until": set, "asked": asked, "shown": shown, "ended": ended }),
    );
    Ok(())
}

/// Remove agent, in Settings' Agents (FIN-250): offered for each agent but
/// the main one (and never the only one), asked once more saying what it
/// does. Valid: Wren, added above, removed: off its computer and the list,
/// its chat (Wren its only agent) archived, in History with Continue, its
/// words still Wren's. Invalid: the main agent has no Remove. Replay: its
/// row is gone, and nothing else is.
fn remove_agent_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent = own_named(api, session, "wren")?;
    let chat = own_named(api, session, "wren-chat")?;
    let before = shell(api, session, "GET", "/api/computers", None, &[])?.body["computers"][0]["agents"].as_array().map(Vec::len).unwrap_or(0);
    b.click(page, "#settings")?;
    let ask = format!("document.querySelector({})", js(&format!("[data-remove-agent={}]", js(&agent))));
    let offered = b.until(page, &format!("!!{ask}"), wait);
    // every agent's row but the main one's offers it
    let rows = b.eval(page, "[document.querySelectorAll('#settings-page .agent-setting').length, document.querySelectorAll('#settings-page [data-remove-agent]').length]")?;
    // here, the main agent's Edit open, a change of its model on its way
    // (its write held), while another tab removes Wren (FIN-424, #1090):
    // its card is the one it was, and its summary and its Edit say the change
    let lead = b.eval(page, "document.querySelector('#settings-page [data-model-for]')?.dataset.modelFor ?? ''")?.as_str().unwrap_or("").to_string();
    let pick = format!("document.querySelector({})", js(&format!("[data-model-for={}]", js(&lead))));
    let card = format!("document.querySelector({})", js(&format!("#settings-page .agent-setting[data-agent={}]", js(&lead))));
    b.until(page, &format!("{pick}?.dataset.read === '1'"), wait);
    let choice = b.eval(page, &format!("(() => {{ const o = [...{pick}.options].find((o) => o.value !== {pick}.value); return o ? {{ was: {pick}.value, value: o.value, text: o.textContent }} : null; }})()"))?;
    let (was, value, text) = (choice["was"].as_str().unwrap_or("").to_string(), choice["value"].as_str().unwrap_or("").to_string(), choice["text"].as_str().unwrap_or("").to_string());
    let files = format!("/api/f/{lead}/files");
    b.eval(page, &format!("(() => {{ const f = window.fetch; window.__writes = []; window.fetch = (u, o) => (String(u).endsWith({files:?}) && !window.__writing) ? new Promise((res) => window.__writes.push(() => res(f(u, o)))) : f(u, o); {card}.__kept = true; return true; }})()"))?;
    b.eval(page, &format!("(document.querySelector({}).click(), true)", js(&format!("[data-edit-agent={}]", js(&lead)))))?;
    let editing = b.until(page, "document.getElementById('edit-agent')?.open === true", wait);
    b.eval(page, &format!("(() => {{ {pick}.value = {value:?}; {pick}.dispatchEvent(new Event('change')); return true; }})()"))?;
    let held = b.until(page, "window.__writes.length === 1", wait);
    let other = b.open(&format!("{}/settings", api.base))?;
    b.until(&other, &format!("!!{ask}"), wait);
    b.eval(&other, &format!("({ask}.scrollIntoView({{ block: 'center' }}), {ask}.click(), true)"))?;
    let sure = format!("document.querySelector({})", js(&format!("[data-remove-agent-sure={}]", js(&agent))));
    let asked = b.until(&other, &format!("{sure}?.textContent === 'Remove Wren' && {sure}.parentElement.innerText.includes('Its chats go to History. Its routines stop.')"), wait);
    let _ = b.screenshot(&other, &shots.join("desktop-remove-agent-ask.png"));
    b.eval(&other, &format!("({sure}.click(), true)"))?;
    let gone_row = b.until(page, &format!("!document.querySelector({})", js(&format!(".agent-setting[data-agent={}]", js(&agent)))), wait);
    b.close(other)?;
    // Wren's card gone here: the main agent's save lands, its dialog closed
    b.eval(page, "(window.__writing = true, window.__writes.forEach((w) => w()), true)")?;
    let saved = b.until(page, &format!("{pick}?.dataset.saved === {value:?}"), wait);
    // closed, once its `close` has fired: a dialog's close event comes in a
    // task after `close()`, and its fields go back to their card on it
    // (agent-settings.js `editTenancy`), whose handlers were added before this one
    b.eval(page, "new Promise((done) => { const d = document.getElementById('edit-agent'); if (!d.open) return done(false); d.addEventListener('close', () => done(true), { once: true }); d.close(); })")?;
    let home_pick = js(&format!(".agent-edit-home [data-model-for={}]", js(&lead)));
    let after_save = b.eval(page, &format!("({{ kept: {card}?.__kept === true, summary: {card}?.querySelector('.agent-summary')?.textContent ?? null, home: !!{card}?.querySelector({home_pick}) }})"))?;
    // opened again: its pick says the change
    b.eval(page, &format!("(document.querySelector({}).click(), true)", js(&format!("[data-edit-agent={}]", js(&lead)))))?;
    let reopened = b.until(page, &format!("document.getElementById('edit-agent')?.open === true && {pick}?.value === {value:?}"), wait);
    s.ok(
        "a roster changed in another tab while an agent is edited, its save on its way: its card is the one it was, and its summary and its Edit opened again say what was saved",
        editing && held && gone_row && saved && after_save["kept"] == true && after_save["home"] == true && after_save["summary"].as_str().is_some_and(|t| t.contains(&text)) && reopened,
        json!({ "choice": choice, "after": after_save, "reopened": reopened }),
    );
    // and back to the model it had
    b.eval(page, &format!("(() => {{ {pick}.value = {was:?}; {pick}.dispatchEvent(new Event('change')); return true; }})()"))?;
    b.until(page, &format!("{pick}?.dataset.saved === {was:?}"), wait);
    b.eval(page, "(document.getElementById('edit-agent').close(), true)")?;
    let gone = s.eventually(wait, || own_row_of(api, session, &agent).is_null());
    // off its computer a moment after its list (agent-settings.js `liveOwn`)
    let on_computer = || shell(api, session, "GET", "/api/computers", None, &[]).ok().and_then(|r| r.body["computers"][0]["agents"].as_array().map(Vec::len)).unwrap_or(0);
    let left = s.eventually(wait, || on_computer() + 1 == before);
    let after = on_computer();
    let archived = own_row_of(api, session, &chat)["archived"] == true;
    s.ok(
        "Remove agent: offered for every agent but the main one, asked once more saying its chats go to History and its routines stop; then off its computer and the list, its own chat archived",
        offered && rows[0].as_u64().zip(rows[1].as_u64()).is_some_and(|(all, offered)| all >= 2 && offered == all - 1) && asked && gone_row && gone && left && archived,
        json!({ "rows": rows, "computer": [before, after], "chat": own_row_of(api, session, &chat) }),
    );
    // in History, under Archived: its words still read, and Continue offered
    b.click(page, "#history-link")?;
    b.click(page, ".history-filter[data-filter=\"archived\"]")?;
    let row = format!("document.querySelector({})", js(&format!(".history-row[data-key={}]", js(&format!("chat:{chat}")))));
    // its Continue never offers the agent removed (gone from the list at once, its computer a moment later)
    let kept = b.until(page, &format!("!!{row} && !!{row}.querySelector('.continue-control') && !{row}.querySelector('.continue-control').innerText.includes('Wren')"), wait);
    let _ = b.screenshot(page, &shots.join("desktop-removed-agent-history.png"));
    s.ok("its chat is in History, under Archived, with Continue to another of their agents, never the one removed", kept, b.eval(page, &format!("{row}?.innerText ?? null"))?);
    b.click(page, ".history-filter[data-filter=\"all\"]")?;
    Ok(())
}

/// Delegation threads (Paul, 2026-10-30; threads.js). Their first agent,
/// told in their first chat to ask the Reader (the stub's `ask`, `fragment
/// ask --return-to` with the CLI it carries), asks it in the two agents'
/// chat with their owner, which leaves the chat list. Over the first chat,
/// one line: the Reader, the first line of what was asked, its state and
/// how long, and Stop; its row waits on the Reader. Asked for a card, the
/// thread needs them; its line opens the pair chat. Stopped, it says so
/// until the first agent has answered there (the answer quotes the
/// question, so its own turn asks a card too, answered here); cut by a
/// restart, it says Lost until then; asked plainly, it is done and its
/// line gone once the answer is in.
#[allow(clippy::too_many_arguments)]
fn threads_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, reader_id: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    // their first agent: their first chat's
    let members = shell(api, session, "GET", &format!("/api/f/{chat}/members"), None, &[])?;
    let first_id = members.body["members"].as_array().into_iter().flatten().find(|m| m["kind"] == "agent").and_then(|m| m["principal"].as_str()).unwrap_or("").to_string();
    open_row(b, page, chat, wait)?;
    let say = |id: &str, body: Value| shell(api, session, "POST", &format!("/api/f/{chat}/channels/chat"), Some(&json!({ "id": id, "body": body })), &[]);
    let line = "(() => { const t = [...document.querySelectorAll('#threads .thread')].pop(); return t ? { who: t.querySelector('.thread-who')?.textContent, what: t.querySelector('.thread-what')?.textContent, state: t.dataset.state, says: t.querySelector('.thread-state')?.textContent, took: t.querySelector('.thread-took')?.textContent, stop: !!t.querySelector('.thread-stop') } : null; })()";
    let state_is = |b: &mut Browser, state: &str| b.until(page, &format!("({line})?.state === {}", js(state)), agent_wait);
    let gone = |b: &mut Browser| b.until(page, "document.getElementById('threads').hidden && !document.querySelector('#threads .thread')", agent_wait);
    // a card of its own in the first chat (its words quote "approve"), not
    // answered yet: answered
    let answered_cards = std::cell::RefCell::new(Vec::<Value>::new());
    let answer_own = |s: &Suite| -> Result<bool> {
        let card = || {
            let work = shell(api, session, "GET", &format!("/api/f/{chat}/channels/work?before={}&limit=200", i64::MAX), None, &[]).map(|r| r.body["records"].as_array().cloned().unwrap_or_default()).unwrap_or_default();
            let closed: Vec<Value> = work.iter().filter(|r| r["body"]["kind"] == "turn.prompt.closed").map(|r| r["body"]["prompt"].clone()).chain(answered_cards.borrow().iter().cloned()).collect();
            // a card of a turn that ended (a restart's cut) waits on nothing
            let ended: Vec<Value> = work.iter().filter(|r| r["body"]["kind"] == "turn.end").map(|r| r["body"]["turn"].clone()).collect();
            work.into_iter().rev().find(|r| r["body"]["kind"] == "turn.prompt" && r["principal"] == first_id.as_str() && !closed.contains(&r["body"]["prompt"]) && !ended.contains(&r["body"]["turn"]))
        };
        let mut open = None;
        let asked = s.eventually(agent_wait, || {
            open = card();
            open.is_some()
        });
        let Some(c) = open.filter(|_| asked) else { return Ok(false) };
        let prompt = c["body"]["prompt"].as_str().unwrap_or("").to_string();
        answered_cards.borrow_mut().push(c["body"]["prompt"].clone());
        let r = say(&format!("pr:{}:{}", c["body"]["turn"].as_str().unwrap_or(""), prompt), json!({ "kind": "prompt_response", "prompt": prompt, "option": "once", "agent": c["principal"], "turn": c["body"]["turn"] }))?;
        Ok(r.status == 200)
    };

    // asked plainly: done, its line gone once the answer is in
    say("thread-0", json!({ "text": "ask reader what is the time" }))?;
    let replied = s.eventually(agent_wait, || replies(api, session, chat, &first_id, "answered your question") >= 1);
    let then_gone = gone(b);
    let said: Vec<Value> = shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat?before={}&limit=6", i64::MAX), None, &[])?.body["records"].as_array().cloned().unwrap_or_default().into_iter().map(|r| r["body"]["text"].clone()).collect();
    s.ok("asked plainly, the answer comes back as its asker's own turn, and no line stays once it is in", replied && then_gone, json!({ "said": said }));

    // asked for a drawing: the file the Reader sent comes back with its
    // answer, on its asker's computer, as its asker read it (#721)
    say("thread-0-file", json!({ "text": "ask reader draw" }))?;
    let filed = s.eventually(agent_wait, || replies(api, session, chat, &first_id, "[got 1: drawing.txt]") >= 1);
    let _ = b.screenshot(page, &shots.join("desktop-answer-with-a-file.png"));
    let filed_gone = gone(b);
    s.ok("asked for a file, its answer brings the file the asked agent sent: its asker's turn has it", filed && filed_gone, json!({ "filed": filed, "gone": filed_gone }));

    // asked for a card: it needs them; one line, its row waiting on the Reader
    say("thread-1", json!({ "text": "ask reader approve the plan" }))?;
    let needs = state_is(b, "you");
    let seen = b.eval(page, line)?;
    let pair = shell(api, session, "GET", "/api/fragments", None, &[])?.body["fragments"].as_array().into_iter().flatten()
        .find(|f| f["kind"] == "chat" && f["agents"].as_array().is_some_and(|a| a.len() == 2 && a.iter().any(|x| x == reader_id) && a.iter().any(|x| x == first_id.as_str())) && f["name"] != chat)
        .and_then(|f| f["name"].as_str()).unwrap_or("").to_string();
    let row = format!("document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{chat}")))));
    let unlisted = !pair.is_empty() && b.eval(page, &format!("!document.querySelector({})", js(&format!("#chats [data-key={}]", js(&format!("chat:{pair}"))))))? == true;
    // its asker's own turn that asked waits on a card too (its words hold
    // "approve"), which the row says first: answered, the row waits on the Reader
    let asked_done = answer_own(s)?;
    let waits = asked_done && b.until(page, &format!("{row}?.querySelector('.agent-doing')?.textContent === 'Waiting on Reader'"), wait);
    let _ = b.screenshot(page, &shots.join("desktop-thread.png"));
    s.ok(
        "asked for a card: one line over the asking chat, the Reader, what was asked, Waiting for you while its card waits (as the sidebar says it), how long, and Stop; the chat's row waits on the Reader; its pair chat leaves the list",
        needs && seen["who"] == "Reader" && seen["what"] == "approve the plan" && seen["says"] == "Waiting for you" && seen["took"].as_str().is_some_and(|t| t.ends_with('m')) && seen["stop"] == true && unlisted && waits,
        json!({ "line": seen, "pair": pair, "unlisted": unlisted, "row": b.eval(page, &format!("{row}?.textContent ?? null"))? }),
    );
    // its line opens the pair chat (its transcript), the card there
    b.click(page, "#threads .thread-open")?;
    let opened = b.until(page, &format!("[...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(&pair)), wait);
    open_row(b, page, chat, wait)?;
    s.ok("its line opens its pair chat, its transcript", opened, &pair);
    // Stop: stopped, said until the answer is in, then gone. The answer's
    // turn here is asked as the Reader (Paul, 2026-10-30) and is its
    // owner's to stop (control.js): while it waits on a card of its own
    // (its words quote "approve"), the chat's own Stop names it, and stops it
    b.click(page, "#threads .thread-stop")?;
    let stopped = state_is(b, "stopped");
    let work = || shell(api, session, "GET", &format!("/api/f/{chat}/channels/work?before={}&limit=200", i64::MAX), None, &[]).map(|r| r.body["records"].as_array().cloned().unwrap_or_default()).unwrap_or_default();
    let mut start = Value::Null;
    let carded = s.eventually(agent_wait, || {
        let w = work();
        start = w.iter().rev().find(|r| r["principal"] == first_id.as_str() && r["body"]["kind"] == "turn.start" && r["body"]["cause"]["channel"] == "tasks").cloned().unwrap_or_default();
        let turn = &start["body"]["turn"];
        turn.is_string() && w.iter().any(|r| r["body"]["kind"] == "turn.prompt" && r["body"]["turn"] == *turn) && !w.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["turn"] == *turn)
    });
    let turn = start["body"]["turn"].as_str().unwrap_or("").to_string();
    let named = format!("(() => {{ const b = document.getElementById('stop'); return !!b && !b.hidden && !b.disabled && b.dataset.turn === {}; }})()", js(&turn));
    let stoppable = carded && s.eventually(wait, || b.eval_in_frame(page, chat, &named).ok() == Some(json!(true)));
    if stoppable {
        b.eval_in_frame(page, chat, "(document.getElementById('stop').click(), true)")?;
    }
    let ended = stoppable && s.eventually(agent_wait, || work().iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["turn"] == turn.as_str() && r["body"]["outcome"] == "stopped"));
    let me = super::signin::who(api, session)?["id"].as_str().unwrap_or("").to_string();
    let said = shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat?before={}&limit=20", i64::MAX), None, &[])?.body["records"].as_array().cloned().unwrap_or_default();
    let by_owner = said.iter().any(|r| r["body"]["kind"] == "stop" && r["body"]["turn"] == turn.as_str() && r["principal"] == me.as_str());
    let then_gone = gone(b);
    s.ok("Stop stops it: its line says Stopped until its asker's turn of the answer has ended in the chat, then goes", stopped && ended && then_gone, json!({ "stopped": stopped, "ended": ended }));
    s.ok(
        "that turn, asked as the Reader, is its owner's: the chat's Stop names it while its card waits, and stops it",
        carded && start["body"]["asker"] == reader_id && stoppable && ended && by_owner,
        json!({ "start": start, "stoppable": stoppable, "ended": ended, "byOwner": by_owner }),
    );

    // cut by a restart: Lost, said until the answer is in (its asker's turn
    // that asked was cut too, its card closed: its answer's turn's alone)
    say("thread-2", json!({ "text": "ask reader approve once more" }))?;
    let needs = state_is(b, "you");
    let computer = shell(api, session, "GET", "/api/computers", None, &[])?.body["computers"][0]["computer"].as_str().unwrap_or("").to_string();
    // the first agent's turns here as it is killed: its own that asked,
    // whose card waits too. The restarted computer ends each as lost once
    // it reaches it, after a rollback only once it has claimed again every
    // turn before it, which may be after the Reader's is (the line's Lost):
    // until then its card looks open, and answering it answers no one
    let ended = |w: &[Value], turn: &Value| w.iter().any(|r| r["body"]["kind"] == "turn.end" && r["body"]["turn"] == *turn);
    let before = work();
    let open: Vec<Value> = before.iter().filter(|r| r["principal"] == first_id.as_str() && r["body"]["kind"] == "turn.start" && !ended(&before, &r["body"]["turn"])).map(|r| r["body"]["turn"].clone()).collect();
    let view = || shell(api, session, "GET", &format!("/api/computers/{computer}"), None, &[]).map(|r| r.body).unwrap_or(Value::Null);
    let generation = view()["generation"].as_u64().unwrap_or(0);
    let killed = super::computers::lever(api, &computer, "kill")?;
    // killed as its turn waits on a card, after the save its keepalive's
    // close asked for, it has slept (docs/computers.md, "A stop nothing asked
    // for, while idle, is a sleep"): its owner's wake starts it, whose next
    // life ends what was cut, as a crash's start does
    let mut after = Value::Null;
    let heard = s.eventually(agent_wait, || {
        after = view();
        after["phase"] == "asleep" || after["generation"].as_u64().is_some_and(|g| g > generation)
    });
    if heard && after["phase"] == "asleep" {
        shell(api, session, "POST", &format!("/api/computers/{computer}/wake"), Some(&json!({})), &[])?;
    }
    let lost = killed.status == 200 && heard && state_is(b, "lost");
    let _ = b.screenshot(page, &shots.join("desktop-thread-lost.png"));
    let cut = !open.is_empty() && s.eventually(agent_wait, || {
        let w = work();
        open.iter().all(|t| ended(&w, t))
    });
    let answered = cut && answer_own(s)?;
    let then_gone = gone(b);
    s.ok(
        "cut by a restart, its line says Lost (never dropped) until its asker has answered in the chat, then goes",
        needs && lost && cut && answered && then_gone,
        json!({ "needs": needs, "killed": killed.status, "after": after["phase"], "lost": lost, "cut": open, "ended": cut, "answered": answered, "gone": then_gone, "line": b.eval(page, line)? }),
    );
    // the restart's own notice ("Your computer restarted…"), seen, so the checks after it start from none
    let told = notice_button("document.querySelector('#computer-notices .computer-notice[data-kind=went_back]')", "OK");
    let notices = shell(api, session, "GET", &format!("/api/computers/{computer}"), None, &[])?.body["notices"].clone();
    if notices.as_array().is_some_and(|l| l.iter().any(|n| n["kind"] == "went_back")) && b.until(page, &format!("!!{told}"), wait) {
        b.eval(page, &format!("({told}.click(), true)"))?;
        b.until(page, "!document.querySelector('#computer-notices .computer-notice[data-kind=went_back]')", wait);
    }

    Ok(())
}

/// The person's agents (the computer's), by fragment label: their identities.
fn agent_ids(api: &Api, session: &str, labels: &[&str]) -> Result<Vec<String>> {
    let r = shell(api, session, "GET", "/api/computers", None, &[])?;
    let agents = r.body["computers"][0]["agents"].as_array().cloned().unwrap_or_default();
    let ids: Vec<String> = labels
        .iter()
        .map(|l| agents.iter().find(|a| a["fragment"].as_str().map(label_of) == Some(*l)).and_then(|a| a["identity"].as_str()).unwrap_or("").to_string())
        .collect();
    anyhow::ensure!(ids.iter().all(|i| fragment_core::npub::is_identity(i)), "the agents' identities: {r}");
    Ok(ids)
}

/// What `@` lists in a framed chat's composer once its word is `typed`:
/// each option's agent, and whether it is one the message adds (not in
/// the chat yet). None while its composer is not ready.
fn mention_list(b: &mut Browser, page: &Page, host: &str, typed: &str) -> Value {
    let expr = format!(
        "(() => {{ const t = document.getElementById('text'); if (!t || t.disabled) return null; t.focus(); t.value = {}; t.setSelectionRange(t.value.length, t.value.length); \
         t.dispatchEvent(new Event('input', {{ bubbles: true }})); \
         return [...document.querySelectorAll('#mentions:not([hidden]) button')].map((b) => ({{ agent: b.dataset.agent, outside: b.classList.contains('outside') }})); }})()",
        js(typed)
    );
    b.eval_in_frame(page, host, &expr).unwrap_or(Value::Null)
}

/// Polls `mention_list` until it is `want`, at most `wait`: what it last listed.
fn mentions_until(s: &Suite, b: &mut Browser, page: &Page, host: &str, typed: &str, want: &Value, wait: std::time::Duration) -> Value {
    let mut last = Value::Null;
    let _ = s.eventually(wait, || {
        last = mention_list(b, page, host, typed);
        &last == want
    });
    last
}

/// A person's agents in any chat's `@` (decision 8; docs/chat-records.md,
/// "The page"): in a chat of their own, `@` lists its agent, then their
/// other agent, marked as one the message adds; picking it and sending
/// adds it to the chat (the shell's add, as an editor, after the lead), and
/// it answers there while the lead does not. In a chat someone else owns,
/// `@` lists that chat's own agents only: the shell hands a person's agents
/// only to the pages of their own fragments.
fn roster_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, me: &Person, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let agent_wait = std::time::Duration::from_secs(120);
    let ids = agent_ids(api, me.session, &["reader", me.first])?;
    let (reader, first) = (ids[0].clone(), ids[1].clone());
    let chat = own_named(api, me.session, "reader-chat")?;
    let host = chat.clone();
    click_chat(b, page, &chat)?;
    let want = json!([{ "agent": reader, "outside": false }, { "agent": first, "outside": true }]);
    let listed = mentions_until(s, b, page, &host, "@", &want, wait);
    // The list is read as `@` is typed, from the chat's members as they
    // are; the placeholder is drawn from them on the frame after they come
    // (`readMembers` schedules a render, whose `renderChrome` sets it), so
    // it is waited for as the list is (it read "Message" a frame early).
    let mut placeholder = Value::Null;
    let named = s.eventually(wait, || {
        placeholder = b.eval_in_frame(page, &host, "document.getElementById('text')?.placeholder ?? null").unwrap_or(Value::Null);
        placeholder.as_str().is_some_and(|p| p.ends_with(", or @ someone else"))
    });
    s.ok(
        "in a chat of their own, @ lists its agent, then their other agent, marked as one the message adds",
        listed == want && named,
        json!({ "listed": listed, "placeholder": placeholder }),
    );
    let _ = b.screenshot(page, &shots.join("desktop-roster.png"));
    // the roster says each agent's computer's phase, as the platform last said it
    let phases = b.eval_in_frame(
        page,
        &host,
        "new Promise((done) => { addEventListener('message', (e) => { if (e.data?.fragment === 'agents') done(e.data.agents.map((a) => [a.identity, a.phase ?? null])); }); \
         parent.postMessage({ fragment: 'agents?' }, '*'); setTimeout(() => done(null), 5000); })",
    )?;
    let phase = shell(api, me.session, "GET", "/api/computers", None, &[])?.body["computers"][0]["phase"].clone();
    let mut want_phases = vec![json!([reader, phase]), json!([first, phase])];
    let mut got_phases = phases.as_array().cloned().unwrap_or_default();
    want_phases.sort_by_key(Value::to_string);
    got_phases.sort_by_key(Value::to_string);
    s.ok("the shell's roster names each agent with its computer's phase (awake)", phase == "awake" && got_phases == want_phases, json!({ "roster": phases, "computer": phase }));

    // a page's own add (no click in the shell) asks its person in the
    // shell's dialog, and adds no one while it waits, nor on Cancel
    let agents_in = |api: &Api| -> Vec<Value> {
        shell(api, me.session, "GET", &format!("/api/f/{chat}/members"), None, &[])
            .map(|r| r.body["members"].as_array().into_iter().flatten().filter(|m| m["kind"] == "agent").map(|m| m["principal"].clone()).collect())
            .unwrap_or_default()
    };
    let posted = b.eval_in_frame(
        page,
        &host,
        &format!(
            "(() => {{ addEventListener('message', (e) => {{ if (e.data?.fragment === 'agent-added' && e.data.nonce === 'e2e-no-click') document.documentElement.dataset.e2eAdded = JSON.stringify(e.data); }}); \
             parent.postMessage({{ fragment: 'add-agent', identity: {}, nonce: 'e2e-no-click' }}, '*'); return true; }})()",
            js(&first)
        ),
    )?;
    let dialog = "document.getElementById('ask-dialog')";
    let asked = b.until(page, &format!("{dialog}.open && {dialog}.dataset.ask === {}", js(&first)), wait);
    let text = b.eval(page, "document.getElementById('ask-text').textContent")?;
    let armed_late = b.eval(page, "document.getElementById('ask-go').disabled")? == true;
    std::thread::sleep(std::time::Duration::from_secs(2));
    let while_open = agents_in(api);
    b.click(page, "#ask-cancel")?;
    let mut answer = Value::Null;
    let _ = s.eventually(wait, || {
        answer = b.eval_in_frame(page, &host, "document.documentElement.dataset.e2eAdded ?? null").unwrap_or(Value::Null);
        !answer.is_null()
    });
    let after = agents_in(api);
    s.ok(
        "a page's add asks the person in the shell's own dialog (its Add armed only after a moment), adds no one while left open, and Cancel answers declined",
        posted == true
            && asked
            && text.as_str().is_some_and(|t| t.contains(me.first_title) && t.contains("Reader"))
            && armed_late
            && while_open == vec![json!(reader)]
            && after == vec![json!(reader)]
            && answer.as_str().and_then(|a| serde_json::from_str::<Value>(a).ok()).is_some_and(|a| a["ok"] == false && a["error"] == "declined"),
        json!({ "text": text, "whileOpen": while_open, "after": after, "answer": answer }),
    );

    // picked with the keyboard, then sent
    let partial: String = me.first.chars().take(3).collect();
    let only = json!([{ "agent": first, "outside": true }]);
    let narrowed = mentions_until(s, b, page, &host, &format!("@{partial}"), &only, wait);
    let picked = b.eval_in_frame(
        page,
        &host,
        "(() => { const t = document.getElementById('text'); t.dispatchEvent(new KeyboardEvent('keydown', { key: 'Enter', bubbles: true, cancelable: true })); return t.value; })()",
    )?;
    let said = "hello from the roster";
    let sent = b.eval_in_frame(
        page,
        &host,
        &format!("(() => {{ const t = document.getElementById('text'); t.value += {}; t.dispatchEvent(new Event('input', {{ bubbles: true }})); document.getElementById('say').requestSubmit(); return true; }})()", js(said)),
    )?;
    s.ok("typing its name's start narrows @ to it, and Enter picks it", narrowed == only && picked == format!("@{} ", me.first).as_str() && sent == true, json!({ "narrowed": narrowed, "picked": picked }));
    // sending asks the person first, in the shell: they press Add
    let asked = b.until(page, &format!("{dialog}.open && {dialog}.dataset.ask === {}", js(&first)), wait);
    let unsent = agents_in(api) == vec![json!(reader)] && replies(api, me.session, &chat, &first, said) == 0;
    let _ = b.screenshot(page, &shots.join("desktop-roster-confirm.png"));
    let armed = b.until(page, "!document.getElementById('ask-go').disabled", wait);
    b.click(page, "#ask-go")?;
    let closed = b.until(page, &format!("!{dialog}.open"), wait);
    s.ok("sending asks the person in the shell's dialog first, and nothing is added or sent until they press Add", asked && unsent && armed && closed, json!({ "asked": asked, "unsent": unsent }));
    let mut members = Value::Null;
    let added = s.eventually(wait, || {
        members = shell(api, me.session, "GET", &format!("/api/f/{chat}/members"), None, &[]).map(|r| r.body).unwrap_or_default();
        let agents: Vec<(Value, Value)> = members["members"].as_array().into_iter().flatten().filter(|m| m["kind"] == "agent").map(|m| (m["principal"].clone(), m["role"].clone())).collect();
        agents == vec![(json!(reader), json!("editor")), (json!(first), json!("editor"))]
    });
    s.ok("sending adds it to the chat first, an editor after the lead (the shell's add)", added, &members);
    let answered = s.eventually(agent_wait, || replies(api, me.session, &chat, &first, said) == 1);
    let shown = s.eventually(wait, || b.eval_in_frame(page, &host, "document.body.innerText").ok().and_then(|v| v.as_str().map(|t| t.matches(said).count() >= 2)).unwrap_or(false));
    s.ok(
        "and it answers there, framed in the shell, while the chat's lead does not",
        answered && shown && replies(api, me.session, &chat, &reader, said) == 0,
        json!({ "answered": answered, "shown": shown }),
    );
    let _ = b.screenshot(page, &shots.join("desktop-roster-added.png"));

    // a chat someone else owns, with the person's first agent in it
    let me_id = super::signin::who(api, me.session)?["id"].as_str().unwrap_or("").to_string();
    let other = api.person()?;
    let theirs = api.qualified(&other, "their-chat")?;
    let r = api.create_with(&other, json!({ "name": theirs, "template": "chat", "title": "Their chat" }))?;
    anyhow::ensure!(r.status == 200, "their chat: {r}");
    for (who, role) in [(first.as_str(), "editor"), (me_id.as_str(), "editor")] {
        let r = api.share(&theirs, who, role)?;
        anyhow::ensure!(r.status == 200, "a member of their chat: {r}");
    }
    let row = format!("#chats [data-key={}]", js(&format!("chat:{theirs}")));
    let there = b.until(page, &format!("document.querySelector({})", js(&row)), wait);
    b.click(page, &row)?;
    let host = theirs.clone();
    let want = json!([{ "agent": first, "outside": false }]);
    let listed = mentions_until(s, b, page, &host, "@", &want, wait);
    // the roster would have come by now (it is asked as the page mounts)
    std::thread::sleep(std::time::Duration::from_secs(2));
    let still = mention_list(b, page, &host, "@");
    s.ok(
        "in a chat someone else owns, @ lists that chat's agents only: the person's other agent is not offered",
        there && listed == want && still == want,
        json!({ "listed": listed, "after": still }),
    );
    // A prompt from someone else's chat goes to one of the person's own
    // chats with their primary agent. This also exercises the comparator
    // shared by the shell's prompt fallback and chat-list.js (#707).
    b.click(page, "#add-app")?;
    let prompt = "document.querySelector('.pane[data-key=prompts] .app-prompt')";
    let offered = b.until(page, &format!("!!{prompt}"), wait);
    let text = b.eval(page, &format!("{prompt}?.textContent ?? ''"))?;
    b.eval(page, &format!("({prompt}?.click(), true)"))?;
    let composed = s.eventually(wait, || {
        let chosen = open_chat(b, page);
        !chosen.is_empty() && chosen != theirs
            && b.eval_in_frame(page, &chosen, COMPOSER).ok().is_some_and(|v| v["value"] == text && v["focused"] == true)
    });
    let chosen = open_chat(b, page);
    let row = own_row_of(api, me.session, &chosen);
    s.ok(
        "an app prompt from someone else's chat opens one of the person's own chats with their primary agent and fills its composer",
        offered && composed && text.as_str().is_some_and(|t| !t.is_empty())
            && row["role"] == "owner" && row["agents"].as_array().is_some_and(|a| a.contains(&json!(first))),
        json!({ "chosen": chosen, "row": row, "composed": composed }),
    );
    if composed {
        b.eval_in_frame(page, &chosen, "(() => { const t = document.getElementById('text'); t.value = ''; t.dispatchEvent(new Event('input', { bubbles: true })); return true; })()")?;
    }
    click_chat(b, page, &chat)?;
    Ok(())
}

/// A CLI home in the run's scratch (`name`), its key approved for the
/// person `session` signs in, as `fragment login` leaves one.
pub(super) fn cli_home(s: &mut Suite, api: &Api, session: &str, name: &str) -> Result<std::path::PathBuf> {
    let home = s.dir(name);
    let keys = fragment_nip98::Keys::generate();
    api.approve(session, &keys)?;
    let config = home.join(if cfg!(target_os = "macos") { "Library/Application Support" } else { ".config" }).join("fragment");
    std::fs::create_dir_all(&config)?;
    std::fs::write(config.join("config.json"), json!({ "secret_key": keys.secret_hex() }).to_string())?;
    Ok(home)
}

/// The composer of `chat`'s page, framed: what it holds, whether it has
/// its page's focus, what of it is selected, whether it quotes a message.
const COMPOSER: &str = "(() => { const t = document.getElementById('text'); return { value: t?.value ?? null, focused: document.activeElement === t, selected: t ? t.value.slice(t.selectionStart, t.selectionEnd) : null, quoting: !document.getElementById('quoting')?.hidden }; })()";

/// How many records `chat`'s chat channel holds.
fn chat_count(api: &Api, session: &str, chat: &str) -> usize {
    shell(api, session, "GET", &format!("/api/f/{chat}/channels/chat?after=0&limit=1000"), None, &[]).ok().and_then(|r| r.body["records"].as_array().map(Vec::len)).unwrap_or(usize::MAX)
}

/// The ways to ask for an app the shell offers, three at a time (Paul's
/// twelve, 2026-10-16, in his order: `APP_PROMPTS` in cell/shell/shell.js),
/// and the label of the die that deals three more.
const APP_PROMPTS: [&str; 12] = [
    "Make a shared grocery list my family can add to from their phones",
    "Tell me on my phone as soon as … comes back in stock or drops in price",
    "Every morning, read these sites and send me a short summary: …",
    "Make a page for our trip to … where we log who paid for what and it shows who owes whom",
    "Build a habit tracker that shows my weekly streak for: …",
    "Make an RSVP page for my dinner on Saturday that tells me who's coming",
    "Make a reading list where I paste a link and it keeps the title and a one-line summary",
    "Build a chore chart for our house that rotates the jobs each week between: …",
    "Make a page where my team votes on … and everyone sees the results live",
    "Make a page where friends pick which evenings work for …, and it shows the best night",
    "Make a status board that pings me when a build or deploy fails for …",
    "Make a trip planner for … that my friends can add ideas and dates to",
];
const DIE_LABEL: &str = "Show three more ideas";

/// A JSON array's strings.
fn strings(v: &Value) -> Vec<String> {
    v.as_array().into_iter().flatten().filter_map(|p| p.as_str().map(str::to_string)).collect()
}

/// Asking for an app (Paul, 2026-10-14: "rather than spawning generic apps
/// we teach the user how to prompt for new apps"), on a desktop's width:
/// the dock's Add's ways to ask, three at a time (Paul, 2026-10-16), no
/// templates; one pressed goes into the open chat's composer (one of
/// theirs), focused, in place of a quote, its `…` selected, and nothing is
/// sent (the chat's records stay as they were). The die deals three more:
/// never one showing, all twelve in four hands before any again; one it
/// dealt goes into the composer as the first did. The chat it went to.
fn app_prompts_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, shots: &std::path::Path) -> Result<String> {
    let wait = std::time::Duration::from_secs(30);
    let open = open_chat(b, page);
    anyhow::ensure!(own_named(api, session, label_of(&open)).is_ok_and(|n| n == open), "the open chat is theirs: {open}");
    let chat = open.as_str();
    let _ = s.eventually(wait, || b.eval_in_frame(page, chat, "!!document.getElementById('text') && !document.getElementById('text').disabled").ok() == Some(Value::Bool(true)));

    // the dock's Add
    b.click(page, "#add-app")?;
    let pane = "#stack .pane[data-key=prompts]";
    let hand = format!("[...document.querySelectorAll('{pane} .app-prompt')].map((b) => b.textContent)");
    let three = format!("document.querySelectorAll('{pane} .app-prompt').length === 3");
    let listed = b.until(page, &three, wait);
    let shown = b.eval(
        page,
        &format!("({{ title: document.querySelector('{pane} .pane-title')?.textContent ?? null, prompts: {hand}, die: document.querySelector('{pane} .prompt-dice')?.getAttribute('aria-label') ?? null, templates: !!document.querySelector('{pane} form:not(.app-ask), {pane} input, .catalog'), ask: document.querySelector('{pane} .app-ask-words')?.placeholder ?? null, focused: document.activeElement === document.querySelector('{pane} .app-ask-words') }})"),
    )?;
    let prompts = strings(&shown["prompts"]);
    s.ok(
        "the dock's Add opens a window on the desktop asking for their own words first, in a field it focuses, then ways to ask their agent for an app, and no templates: three at a time, the first three of the twelve, some with a … to make theirs, and a die for three more",
        listed
            && shown["title"] == "Ask for an app"
            && shown["ask"] == "Describe the app you want…"
            && shown["focused"] == true
            && shown["templates"] == false
            && prompts == APP_PROMPTS[..3]
            && prompts.iter().any(|p| p.contains('…'))
            && shown["die"] == DIE_LABEL,
        &shown,
    );
    b.until(page, "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)", wait);
    let _ = b.screenshot(page, &shots.join("desktop-prompts.png"));
    // a reply's quote in the composer: an app's request is no reply, so the prompt clears it
    b.eval_in_frame(page, chat, "([...document.querySelectorAll('.msg.agent .actions .reply')].pop()?.click(), true)")?;
    let quoted = s.eventually(wait, || b.eval_in_frame(page, chat, "!document.getElementById('quoting').hidden").ok() == Some(Value::Bool(true)));
    let pick = prompts.iter().position(|p| p.contains('…')).unwrap_or(0);
    let text = prompts.get(pick).cloned().unwrap_or_default();
    let before = chat_count(api, session, chat);
    b.eval(page, &format!("(document.querySelectorAll('{pane} .app-prompt')[{pick}]?.click(), true)"))?;
    let composed = s.eventually(wait, || {
        b.eval_in_frame(page, chat, COMPOSER).ok().is_some_and(|v| v["value"] == text.as_str() && v["focused"] == true && v["selected"] == "…" && v["quoting"] == false)
    });
    let closed = b.until(page, &format!("!document.querySelector('{pane}')"), wait);
    // the shell's focus is the chat's frame, so typing goes there
    let framed = b.eval(page, &format!("document.activeElement?.dataset?.fragment === {}", js(chat)))? == true;
    std::thread::sleep(std::time::Duration::from_secs(2));
    let after = chat_count(api, session, chat);
    let _ = b.screenshot(page, &shots.join("desktop-prompt-composed.png"));
    s.ok(
        "one pressed goes into the open chat's composer, and clears the reply's quote set just before (a request is no reply), focused, its … selected to type over; the window closes, and nothing is sent",
        quoted && composed && closed && framed && after == before,
        json!({ "composer": b.eval_in_frame(page, chat, COMPOSER).unwrap_or(Value::Null), "records": [before, after], "quoted": quoted, "framed": framed }),
    );

    // its die, the window open again on the hand it showed: four deals
    b.click(page, "#add-app")?;
    let reopened = b.until(page, &three, wait);
    let mut hands = vec![strings(&b.eval(page, &hand)?)];
    for _ in 0..4 {
        let last = js(&serde_json::to_string(&hands[hands.len() - 1])?);
        b.click(page, &format!("{pane} .prompt-dice"))?;
        b.until(page, &format!("(() => {{ const h = {hand}; return h.length === 3 && JSON.stringify(h) !== {last}; }})()"), wait);
        hands.push(strings(&b.eval(page, &hand)?));
    }
    let focused = b.eval(page, &format!("document.activeElement === document.querySelector('{pane} .prompt-dice')"))? == true;
    let fresh = hands.windows(2).all(|w| {
        let dealt: std::collections::BTreeSet<&String> = w[1].iter().collect();
        dealt.len() == 3 && w[1].iter().all(|p| APP_PROMPTS.contains(&p.as_str()) && !w[0].contains(p))
    });
    let cycled: std::collections::BTreeSet<&String> = hands[..4].iter().flatten().collect();
    s.ok(
        "its die deals three more each time, none of the three showing: the first hand and three deals show all twelve, none twice, and the next deal none of the last; and the die keeps the focus",
        reopened && hands[0] == APP_PROMPTS[..3] && fresh && cycled.len() == 12 && focused,
        json!({ "hands": hands, "focused": focused }),
    );
    b.until(page, "document.getAnimations().every((a) => a.playState !== 'running' || a.effect?.getComputedTiming().iterations === Infinity)", wait);
    let _ = b.screenshot(page, &shots.join("desktop-prompts-dealt.png"));
    // one it dealt, pressed
    let text = hands[4][0].clone();
    let slot = if text.contains('…') { "…" } else { "" };
    let before = chat_count(api, session, chat);
    b.eval(page, &format!("(document.querySelector('{pane} .app-prompt')?.click(), true)"))?;
    let composed = s.eventually(wait, || b.eval_in_frame(page, chat, COMPOSER).ok().is_some_and(|v| v["value"] == text.as_str() && v["focused"] == true && v["selected"] == slot));
    let closed = b.until(page, &format!("!document.querySelector('{pane}')"), wait);
    std::thread::sleep(std::time::Duration::from_secs(2));
    let after = chat_count(api, session, chat);
    s.ok(
        "one the die dealt, pressed, goes into the composer as the first did, focused, its … (if it has one) selected; the window closes, and nothing is sent",
        composed && closed && after == before,
        json!({ "composer": b.eval_in_frame(page, chat, COMPOSER).unwrap_or(Value::Null), "records": [before, after] }),
    );

    // their own words (Paul, 2026-12-01: asking for an app of one's own was
    // not obvious), typed in the field the window opens on and sent with
    // Enter as the launcher sends them: the first message of a new chat
    // with the agent the window names, the open chat's. The window closes.
    // That chat is deleted after, so the checks after find theirs as before.
    b.click(page, "#add-app")?;
    let field = format!("{pane} .app-ask-words");
    let ready = b.until(page, &format!("document.activeElement === document.querySelector({})", js(&field)), wait);
    let lede = b.eval(page, &format!("document.querySelector('{pane} .app-prompts-lede')?.textContent ?? ''"))?;
    let words = "A page where my book club votes on next month's book";
    // their fragments before, so only a chat the send made is deleted after
    let names = || -> Vec<Value> {
        shell(api, session, "GET", "/api/fragments", None, &[]).ok().and_then(|r| r.body["fragments"].as_array().map(|fs| fs.iter().map(|f| f["name"].clone()).collect())).unwrap_or_default()
    };
    let had = names();
    b.type_text(page, words)?;
    b.press(page, "Enter", false)?;
    let moved = b.until(page, &format!("!document.querySelector('{pane}') && (() => {{ const f = [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment; return !!f && f !== {}; }})()", js(&open)), wait);
    let asked = open_chat(b, page);
    let sent = s.eventually(wait, || {
        shell(api, session, "GET", &format!("/api/f/{asked}/channels/chat?after=0&limit=20"), None, &[]).ok().is_some_and(|r| r.body["records"].as_array().is_some_and(|rs| rs.iter().any(|x| x["body"]["text"] == words)))
    });
    // its lead agent, one of the open chat's (the one the window named)
    let agents_of = |name: &str| -> Value {
        shell(api, session, "GET", "/api/fragments", None, &[]).ok().and_then(|r| r.body["fragments"].as_array().and_then(|fs| fs.iter().find(|f| f["name"] == name)).map(|f| f["agents"].clone())).unwrap_or(Value::Null)
    };
    let lead = s.eventually(wait, || agents_of(&asked)[0].is_string());
    let (made, was) = (agents_of(&asked), agents_of(&open));
    let same = lead && was.as_array().is_some_and(|a| a.contains(&made[0]));
    let _ = b.screenshot(page, &shots.join("desktop-prompt-asked.png"));
    s.ok(
        "their own words in its field, sent with Enter, are the first message of a new chat with the agent it names (the open chat's), which opens; the window closes",
        ready && lede.as_str().is_some_and(|l| l.ends_with("builds it in a new chat.")) && moved && asked != open && sent && same,
        json!({ "lede": lede, "asked": asked, "agents": made, "open": was }),
    );
    click_chat(b, page, &open)?;
    anyhow::ensure!(b.until(page, &format!("location.pathname === '/' && [...document.querySelectorAll('#frames iframe')].find((f) => !f.hidden)?.dataset.fragment === {}", js(&open)), wait), "{open} open again");
    // only a chat this check made: never the open one the checks after use
    if moved && !asked.is_empty() && asked != open && !had.contains(&Value::from(asked.as_str())) {
        let gone = shell(api, session, "DELETE", &format!("/api/f/{asked}"), None, &[])?;
        anyhow::ensure!(gone.status < 300, "the asked chat deleted: {}", gone.status);
    }
    Ok(open)
}

/// The dock's search, always at its foot, and an app's settings from its
/// row (Paul, 2026-12-01: past a handful of apps the dock overflowed with no
/// way to find one). With a window open, the list shows over it while the
/// search is in use; with none, the list is the desktop. "Add an app" stays
/// its last row, a search that finds nothing too. `app`, their one app, its
/// window open; open again at the end.
fn dock_find_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, app: &str, shots: &std::path::Path) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let key = format!("app:{app}");
    // the dock's rows a person sees, the one Enter opens starred; its list and search seen
    let seen = "({ rows: [...document.querySelectorAll('#apps > [data-key]')].filter((r) => r.checkVisibility()).map((r) => r.dataset.key + (r.classList.contains('picked') ? '*' : '')), list: document.querySelector('#desktop-dock .dock-list').checkVisibility(), find: document.getElementById('apps-find').checkVisibility(), none: document.getElementById('apps-none').checkVisibility() ? document.getElementById('apps-none').textContent : null, value: document.getElementById('apps-find').value, focused: document.activeElement === document.getElementById('apps-find') })";
    let window = format!("!!document.querySelector({})", js(&format!("#stack .pane[data-key={}]", js(&key))));
    let hidden = b.eval(page, seen)?;
    b.click(page, "#apps-find")?;
    let over = b.until(page, "document.querySelector('#desktop-dock .dock-list').checkVisibility()", wait);
    b.eval(page, &fill("#apps-find", "zz"))?;
    let none = b.eval(page, seen)?;
    let _ = b.screenshot(page, &shots.join("desktop-dock-no-match.png"));
    b.press(page, "Escape", false)?;
    let emptied = b.eval(page, seen)?;
    b.press(page, "Escape", false)?;
    let left = b.eval(page, seen)?;
    s.ok(
        "with a window open the dock is its search alone; pressed, its list shows over the window, and a search that finds none says so above Add an app, its last row; Escape empties it, and again leaves it",
        b.eval(page, &window)? == true
            && hidden["list"] == false
            && hidden["find"] == true
            && over
            && none["none"] == "No apps match “zz”."
            && none["rows"] == json!(["prompts"])
            && emptied["value"] == ""
            && emptied["focused"] == true
            && emptied["list"] == true
            && left["list"] == false
            && left["focused"] == false,
        json!({ "hidden": hidden, "none": none, "emptied": emptied, "left": left }),
    );

    // its window closed: the list is the desktop, Add last, the search at its foot
    b.eval(page, &format!("(document.querySelector({})?.click(), true)", js(&format!("#stack .pane[data-key={}] button[aria-label=Close]", js(&key)))))?;
    let home = b.until(page, "document.getElementById('viewer').classList.contains('is-empty') && document.querySelector('#desktop-dock .dock-list').checkVisibility()", wait);
    let listed = b.eval(page, &format!("({{ seen: {seen}, below: document.getElementById('apps-find').getBoundingClientRect().top >= document.getElementById('add-app').getBoundingClientRect().bottom }})"))?;
    b.click(page, "#apps-find")?;
    b.type_text(page, "GROC")?;
    let found = b.eval(page, seen)?;
    let _ = b.screenshot(page, &shots.join("desktop-dock-find.png"));
    b.press(page, "Enter", false)?;
    let opened = b.until(page, &window, wait);
    let after = b.eval(page, seen)?;
    s.ok(
        "with no window the dock's list is the desktop, Add an app its last row and the search under it; a search, any case, shows the apps whose title has its words with Add still last, and Enter opens the first and empties it",
        home && listed["seen"]["rows"] == json!([key.as_str(), "prompts"])
            && listed["below"] == true
            && found["rows"] == json!([format!("{key}*"), "prompts"])
            && opened
            && after["value"] == ""
            && after["list"] == false,
        json!({ "listed": listed, "found": found, "after": after }),
    );

    // taken off the dock (the Apps page's switch): with no search it leaves
    // the dock, and a search still finds it, saying so
    let off = shell(api, session, "PUT", &format!("/api/fragments/{app}/dock"), Some(&json!({ "dock": false })), &[])?;
    let marked = b.until(page, &format!("!document.querySelector({})", js(&format!("#apps [data-key={}]", js(&key)))), wait);
    b.click(page, "#apps-find")?;
    b.until(page, "document.querySelector('#desktop-dock .dock-list').checkVisibility()", wait);
    let unsearched = b.eval(page, seen)?;
    b.type_text(page, "groc")?;
    let searched = b.eval(page, &format!("({{ seen: {seen}, meta: document.querySelector({})?.textContent ?? null }})", js(&format!("#apps [data-key={}].off-dock .dock-meta", js(&key)))))?;
    let _ = b.screenshot(page, &shots.join("desktop-dock-find-hidden.png"));
    b.press(page, "Escape", false)?;
    b.press(page, "Escape", false)?;
    let back = shell(api, session, "PUT", &format!("/api/fragments/{app}/dock"), Some(&json!({ "dock": true })), &[])?;
    let docked = b.until(page, &format!("!!document.querySelector({}) && !document.querySelector({})", js(&format!("#apps [data-key={}]", js(&key))), js(&format!("#apps [data-key={}].off-dock", js(&key)))), wait);
    s.ok(
        "an app taken off the dock leaves it with no search, and a search finds it, saying it is hidden from the dock; put back, it is listed again",
        off.status < 300
            && marked
            && unsearched["rows"] == json!(["prompts"])
            && searched["seen"]["rows"] == json!([format!("{key}*"), "prompts"])
            && searched["meta"] == "Hidden from dock"
            && back.status < 300
            && docked,
        json!({ "unsearched": unsearched, "searched": searched }),
    );

    // its row's settings: the Apps page at its row, its Appearance open, focused there
    b.click(page, "#apps-find")?;
    b.until(page, "document.querySelector('#desktop-dock .dock-list').checkVisibility()", wait);
    b.click(page, &format!("#apps [data-key={}] .dock-settings", js(&key)))?;
    let row = format!("document.querySelector({})", js(&format!("#apps-page .app-row[data-fragment={}]", js(app))));
    let aimed = b.until(page, &format!("location.pathname === '/apps' && {row}?.querySelector('[data-action=appearance]')?.getAttribute('aria-expanded') === 'true' && !!{row}?.querySelector('.icon-editor') && {row}.contains(document.activeElement)"), wait);
    let at = b.eval(page, &format!("({{ path: location.pathname, top: {row}?.getBoundingClientRect().top ?? null, focused: document.activeElement?.className ?? null }})"))?;
    let _ = b.screenshot(page, &shots.join("desktop-dock-settings.png"));
    s.ok(
        "an app's settings in the dock open the Apps page at its row, its Appearance (icon) open and the row focused, where its name and dock are changed",
        aimed,
        &at,
    );
    // back to the desktop, its window as it was
    b.eval(page, "(history.back(), true)")?;
    anyhow::ensure!(b.until(page, &format!("location.pathname === '/' && document.getElementById('viewer').checkVisibility() && {window}"), wait), "back on the desktop with {app}'s window");
    Ok(())
}

/// A `compose` from any page but the shell's does nothing: from an app's
/// page (another origin, to every frame of the shell) and from the chat's
/// own page to itself, the composer keeps what it held. Then it is emptied
/// for the checks after.
fn compose_elsewhere_ui(s: &mut Suite, api: &Api, b: &mut Browser, page: &Page, session: &str, chat: &str, app: &str) -> Result<()> {
    let wait = std::time::Duration::from_secs(30);
    let held = b.eval_in_frame(page, chat, COMPOSER)?;
    let before = chat_count(api, session, chat);
    let from_app = s.eventually(wait, || {
        b.eval_in_frame(page, app, "(() => { for (let i = 0; i < parent.frames.length; i++) parent.frames[i].postMessage({ fragment: 'compose', text: 'from an app of theirs' }, '*'); return true; })()").ok() == Some(Value::Bool(true))
    });
    b.eval_in_frame(page, chat, "(window.postMessage({ fragment: 'compose', text: 'from its own page' }, '*'), true)")?;
    std::thread::sleep(std::time::Duration::from_secs(2));
    let now = b.eval_in_frame(page, chat, COMPOSER)?;
    let after = chat_count(api, session, chat);
    s.ok(
        "a compose from an app's page (another origin) or from the chat's own page does nothing: the composer keeps what it held, and nothing is sent",
        from_app && held["value"].is_string() && now["value"] == held["value"] && after == before,
        json!({ "held": held, "now": now, "records": [before, after] }),
    );
    b.eval_in_frame(page, chat, "(() => { const t = document.getElementById('text'); t.value = ''; t.dispatchEvent(new Event('input', { bubbles: true })); t.blur(); return true; })()")?;
    Ok(())
}

/// `fragment ask` as a person (an agent's runs in its computer: the hosted
/// lane's, and our Hermes image's): their direct chat with the agent, its
/// answer waited for and printed; the same `--id` again posts nothing and
/// finds the same answer; `--chat` adds the agent to a chat it is not in
/// first. Invalid: an agent that is none of theirs, an empty question.
fn ask_cli(s: &mut Suite, api: &Api, me: &Person) -> Result<()> {
    let home = cli_home(s, api, me.session, "ask-cli-home")?;
    let ids = agent_ids(api, me.session, &["reader"])?;
    let reader = ids[0].clone();
    let said = "hello from the cli";
    let args = ["ask", "reader", said, "--wait", "60", "--id", "ask-e2e-1", "--json"];
    let r = s.cli_json(api, &home, &args)?;
    let answer = |r: &Value| r["answer"]["replies"].as_array().into_iter().flatten().filter_map(|x| x["text"].as_str()).collect::<Vec<_>>().join("\n");
    s.ok(
        "fragment ask, as a person: their direct chat with the agent, the question to it, its answer waited for",
        r["chat"] == own_named(api, me.session, "reader-chat")?.as_str() && r["asked"]["identity"] == reader.as_str() && r["record"]["body"]["to"] == json!([reader]) && r["answer"]["outcome"] == "idle" && answer(&r).contains(said) && answer(&r).starts_with("echo:"),
        &r,
    );
    let reader_row = own_row_of(api, me.session, r["asked"]["fragment"].as_str().unwrap_or(""));
    let chat_row = own_row_of(api, me.session, r["chat"].as_str().unwrap_or(""));
    s.ok(
        "it calls the agent by its name (its fragment's title), its JSON keeping its label as `name`; the chat is never titled by the agent's name",
        reader_row["title"].is_string() && r["asked"]["title"] == reader_row["title"] && r["asked"]["name"] == "reader" && (r["created"] != true || chat_row["title"] != reader_row["title"]),
        json!({ "asked": r["asked"], "agent": reader_row, "chat": chat_row }),
    );
    let again = s.cli_json(api, &home, &args)?;
    s.ok(
        "the same --id again posts nothing, and finds the same answer at once",
        again["replayed"] == true && again["record"]["seq"] == r["record"]["seq"] && again["answer"]["turn"] == r["answer"]["turn"] && !again["answer"]["turn"].is_null(),
        &again,
    );
    let made = shell(api, me.session, "POST", "/api/fragments", Some(&json!({ "label": "ask-here", "template": "chat", "title": "Ask here" })), &[])?;
    let here = made.body["name"].as_str().unwrap_or("").to_string();
    let r = s.cli_json(api, &home, &["ask", "reader", "and here?", "--chat", &here, "--wait", "60", "--json"])?;
    s.ok(
        "--chat: an agent not in that chat is added first, and answers there",
        made.status == 200 && r["chat"] == here.as_str() && r["added"] == json!([reader]) && r["answer"]["outcome"] == "idle" && answer(&r).contains("and here?"),
        &r,
    );
    let refused = |s: &Suite, args: &[&str]| {
        let out = s.cli(api, &home, args);
        (out.status.code(), serde_json::from_slice::<Value>(&out.stdout).unwrap_or_default())
    };
    let (none_exit, none) = refused(s, &["ask", "nobody", "hi", "--json"]);
    let (empty_exit, empty) = refused(s, &["ask", "reader", "  ", "--json"]);
    s.ok(
        "an agent that is none of theirs is not_found, and an empty question invalid_usage (exit 2)",
        none_exit == Some(1) && none["error"]["code"] == "not_found" && empty_exit == Some(2) && empty["error"]["code"] == "invalid_usage",
        json!({ "none": none, "empty": empty }),
    );
    Ok(())
}
