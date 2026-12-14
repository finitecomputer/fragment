//! A platform another site's page embeds (`FRAGMENT_EMBEDDED_BY`;
//! docs/api.md, Embedded), the `embed` section, after `passkeys`: a
//! private home's shell shows in finite.chat's page, and its person signs
//! in there, in the frame, through the home's passkey door. The node is
//! started again as a box bound to that door and embedded by a page of
//! another site (`http://embedder.localhost:<port>`), and plain after.
//!
//! Goal: without an embedder no page frames the platform's; with one, its
//! page alone frames the shell and the door's sign-in (never the door's
//! other pages), and a fragment's answer in the shell's frames names it
//! too. Nothing that grants access is pressed in the frame: the share
//! sheet shows in no frame there, the Apps page's Sharing and an ask for
//! access's answer are links to the home's own tab, and Settings' Secrets
//! reads. The person signs in in the frame by their passkey, the sign-in
//! they make anywhere, its session's cookie kept in the embedder's
//! partition alone: the home's own page stays signed out, and signs in
//! top-level with a cookie of its own, as before. An app opens in the
//! shell's frame there, two frames deep, through the platform's mint, and
//! sees the person: its frame cookie in that partition too. The frame's cookie
//! rides on every request the embedder's own page makes to the home, so
//! the home refuses each write from it by its Origin and Fetch Metadata
//! (`shell_session`, `auth::same_origin`), never by SameSite. Signing out
//! in the frame ends the session and its cookie.
//! Method: Chrome, its virtual authenticator as the person's device: the
//! invite's passkey made at the door's page top-level, then the
//! embedder's page, its frame driven through the shell's own Sign In; the
//! embedder page's requests watched (DevTools sees the status of a
//! `no-cors` answer, and the cookies a request carried).

use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use fragment_fakes::http::{Response, Server};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use super::passkeys::{ask, door_on, ready, said, shown_words, shows, sign_in, type_back, WAIT};
use crate::api::{url_enc, Api, Call};
use crate::browser::{Lease, Page, Watched};
use crate::{Need, Suite, DOOR_CLIENT};

/// The shell's own question, in a frame: who is signed in here.
const SIGNED_IN: &str = "fetch('/api/identities/me', { headers: { 'x-fragment-shell': '1' } }).then((r) => r.status)";

/// An app's page that says whom its fragment sees (`me()`).
const ME_PAGE: &str = r#"<p id="me">me?</p>
<script type="module">
import * as fragment from "./__fragment.js";
const show = (text) => { document.getElementById("me").textContent = text; };
fragment.me().then((m) => show("me:" + m.principal), (e) => show("refused " + e.status));
</script>"#;

pub(super) fn embed(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("embed", &[Need::Node, Need::Chrome]) {
        return Ok(());
    }
    // the plain node first: no page of another site frames the platform's
    let plain = api.external(&format!("{}/", api.base))?;
    s.ok(
        "without an embedder no page frames the shell's: frame-ancestors 'none', X-Frame-Options DENY",
        plain.status == 200 && plain.header("content-security-policy").ends_with("frame-ancestors 'none'") && plain.header("x-frame-options") == "DENY",
        format!("{} / {}", plain.header("content-security-policy"), plain.header("x-frame-options")),
    );
    // the embedder's page: the home's shell in a frame, as finite.chat's
    // is (PR 9), passkeys let into it
    let shell = format!("{}/", api.base);
    let page = Arc::new(move |_: &fragment_fakes::http::Request| Response::bytes(200, "text/html; charset=utf-8", embedder_page(&shell).into_bytes()));
    let server = Server::start(0, page)?;
    let embedder = format!("http://embedder.localhost:{}", server.port);
    let inviter = Keys::generate();
    let state = s.dir("embed-door");
    std::fs::set_permissions(&state, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
    let port = crate::devstack::free_port()?;
    let door = door_on(port, &state, &inviter, &format!("{}/auth/callback", api.base), Some(&embedder))?;
    s.stop()?;
    let node = s.start_embedded(&format!("http://localhost:{port}"), &embedder)?;
    let checked = cases(s, &node, port, &inviter, &embedder);
    drop((door, server));
    // the node as the sections after expect it, whatever the cases did
    s.stop()?;
    s.start(false)?;
    checked
}

fn embedder_page(shell: &str) -> String {
    format!(
        "<!doctype html><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>An embedder</title>\
<style>html,body{{margin:0;height:100%}}body{{display:flex;flex-direction:column;font:13px system-ui,sans-serif}}\
header{{padding:8px 12px;background:#1f2937;color:#f9fafb}}iframe{{display:block;flex:1;width:100%;border:0}}</style>\
<header>embedder.localhost: another site's page, the home in its frame</header>\
<iframe id=\"home\" src=\"{shell}\" allow=\"publickey-credentials-get *\"></iframe>"
    )
}

/// Polls `expr` in the frame whose URL holds `part` until it is true (or
/// a promise of true, or of 200).
fn until_in_frame(b: &mut Lease, page: &Page, part: &str, expr: &str) -> bool {
    let end = Instant::now() + WAIT;
    while Instant::now() < end {
        match b.eval_in_frame(page, part, expr) {
            Ok(Value::Bool(true)) => return true,
            Ok(v) if v == json!(200) => return true,
            _ => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    false
}

/// The status of the embedder page's POST to `url`, and whether it
/// carried the home's session cookie (none of its cookies blocked).
fn posted(w: &Watched, url: &str) -> Option<(u64, bool)> {
    let sent = |e: &&Value| e["method"] == "Network.requestWillBeSent" && e["params"]["request"]["url"] == url && e["params"]["request"]["method"] == "POST";
    let id = w.events.iter().find(sent)?["params"]["requestId"].clone();
    let status = w.events.iter().find(|e| e["method"] == "Network.responseReceived" && e["params"]["requestId"] == id)?["params"]["response"]["status"].as_u64()?;
    let carried = w.events.iter().any(|e| {
        e["method"] == "Network.requestWillBeSentExtraInfo"
            && e["params"]["requestId"] == id
            && e["params"]["associatedCookies"].as_array().is_some_and(|cs| cs.iter().any(|c| c["cookie"]["name"] == "fragment_session" && c["blockedReasons"].as_array().is_some_and(Vec::is_empty)))
    });
    Some((status, carried))
}

/// The shell's reads of its notices (`/api/notices`, its query and all)
/// in its document as it stands, by the browser's own resource timing (in
/// the shell's own process, a frame of another site's page included).
const NOTICES_READ: &str = "performance.getEntriesByType('resource').map((e) => e.name).filter((u) => u === location.origin + '/api/notices' || u.startsWith(location.origin + '/api/notices?'))";

fn cases(s: &mut Suite, api: &Api, port: u16, inviter: &Keys, embedder: &str) -> Result<()> {
    let base = api.base.clone();
    let door = format!("http://localhost:{port}");

    // who may frame what: the embedder's page, and only where it shows the home
    let shell = api.external(&format!("{base}/"))?;
    let csp = shell.header("content-security-policy");
    s.ok(
        "with an embedder, its page alone frames the shell's (no X-Frame-Options, which cannot name it)",
        shell.status == 200 && csp.ends_with(&format!("frame-ancestors {embedder}")) && shell.header("x-frame-options").is_empty(),
        format!("{csp} / {}", shell.header("x-frame-options")),
    );
    let callback = url_enc(&format!("{base}/auth/callback"));
    let signin = api.external(&format!("http://127.0.0.1:{port}/user_management/authorize?client_id={DOOR_CLIENT}&redirect_uri={callback}&response_type=code&state=e2e"))?;
    let manage = api.external(&format!("http://127.0.0.1:{port}/passkeys"))?;
    s.ok(
        "the door's sign-in shows in the embedder's page too, and its passkey page (adding one, recovery) in none",
        signin.status == 200
            && signin.header("content-security-policy").ends_with(&format!("frame-ancestors {embedder}"))
            && signin.header("x-frame-options").is_empty()
            && manage.header("content-security-policy").ends_with("frame-ancestors 'none'")
            && manage.header("x-frame-options") == "DENY",
        format!("{} / {}", signin.header("content-security-policy"), manage.header("content-security-policy")),
    );
    // a frame's navigation to the platform's own pages: the sign-in's round
    // trip may go on in the embedder's frame; a page that acts for the
    // person (here a CLI's key: its "sign in first", needing no session)
    // shows in no frame
    let as_frame = || vec![("sec-fetch-dest", "iframe".to_string()), ("sec-fetch-mode", "navigate".into()), ("sec-fetch-site", "cross-site".into())];
    let sign_out = api.call(Call { method: "GET", url: format!("{base}/auth/logout"), extra: as_frame(), ..Call::default() })?;
    let mut cli_extra = as_frame();
    cli_extra.push(("origin", base.clone()));
    let cli = api.call(Call { method: "POST", url: format!("{base}/cli"), body: Some(b"code=AAAA-AAAA".to_vec()), content_type: Some("application/x-www-form-urlencoded"), extra: cli_extra, ..Call::default() })?;
    s.ok(
        "in the embedder's frame the platform's sign-in pages show (here its sign-out), and a page that acts for the person (a CLI's key) refuses every frame",
        sign_out.status == 200
            && sign_out.header("content-security-policy").ends_with(&format!("frame-ancestors {embedder}"))
            && sign_out.header("x-frame-options").is_empty()
            && cli.status == 401
            && cli.header("content-security-policy") == "frame-ancestors 'none'"
            && cli.header("x-frame-options") == "DENY",
        format!(
            "sign-out {} {} / cli {} {} {}",
            sign_out.status,
            sign_out.header("content-security-policy"),
            cli.status,
            cli.header("content-security-policy"),
            cli.header("x-frame-options")
        ),
    );
    let framed = api.call(Call {
        method: "GET",
        url: api.site_url("e2e-embed-none", "/"),
        extra: vec![("sec-fetch-dest", "iframe".into()), ("sec-fetch-mode", "navigate".into()), ("sec-fetch-site", "cross-site".into())],
        ..Call::default()
    })?;
    let fragment_csp = framed.header("content-security-policy");
    s.ok(
        "a fragment's answer to a frame names the embedder beside the platform: a frame in the shell has the embedder's page above it too",
        fragment_csp.contains(&format!("frame-ancestors 'self' {base} {embedder}")),
        &fragment_csp,
    );

    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the embedder's page (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let page = b.open_watched("about:blank")?;
    let phone = b.authenticator(&page)?;
    // an email of its own: the passkeys section's door made ada's on this
    // node, and the platform keeps an email to the one account it met
    let eve = "eve@embed.e2e.test";
    let (asked, _, _) = ask(port, inviter, eve, "embed")?;
    let invite = asked.body["invite"].as_str().unwrap_or("").to_string();
    b.navigate(&page, &invite)?;
    anyhow::ensure!(ready(&mut b, &page), "the invite's page is ready");
    // the backup words first, typed back, then the passkey
    let words = shown_words(&mut b, &page);
    type_back(&mut b, &page, &words)?;
    b.until(&page, &shows("enroll"), WAIT);
    b.eval(&page, "document.querySelector('#enroll button').click()")?;
    let made = b.until(&page, &shows("made"), WAIT) && b.passkeys_on(&page, &phone)? == 1;
    anyhow::ensure!(made, "the invite made the person's passkey: {:?}", said(&mut b, &page));
    // the first account at this door, so the home's owner: its Continue
    // goes back to the page that embeds the home (its embedder, not the
    // platform the door signs in to), the home's window asked for
    let onward = b.eval(&page, "document.querySelector('#made a')?.href ?? ''")?;
    s.ok("the home's owner, their account made, goes back from its Continue to the page that embeds the home (the door's embedder alone), the home's window asked for", onward == json!(format!("{embedder}/#private")), &onward);

    // the embedder's page: the home's shell in its frame, signed out
    b.navigate(&page, &format!("{embedder}/"))?;
    let first_run = until_in_frame(&mut b, &page, &base, "document.querySelector('a.splash-secondary') !== null");
    s.ok("the embedder's page shows the home's shell in its frame, signed out: its first run, with Sign In", first_run, &base);
    anyhow::ensure!(first_run, "the shell showed in the embedder's frame");

    // Sign In, all in the frame: the platform's sign-in, the door's page,
    // the passkey, the platform's callback
    b.eval_in_frame(&page, &base, "document.querySelector('a.splash-secondary').click()")?;
    anyhow::ensure!(until_in_frame(&mut b, &page, &door, "document.querySelector('main')?.dataset.ready === '1'"), "the frame reached the door's sign-in");
    let fill = format!("(() => {{ const f = document.getElementById('signin'); f.email.value = {}; f.requestSubmit(); }})()", json!(eve));
    b.eval_in_frame(&page, &door, &fill)?;
    let signed_in = until_in_frame(&mut b, &page, &base, SIGNED_IN);
    let me = b.eval_in_frame(&page, &base, "fetch('/api/identities/me', { headers: { 'x-fragment-shell': '1' } }).then((r) => r.json()).then((j) => j.email)").unwrap_or(Value::Null);
    let session = |c: &Value| c["name"] == "fragment_session" && c["value"].as_str().is_some_and(|v| !v.is_empty());
    // what a FAIL may print of the jar: names and partitions, no values
    let shown = |jar: &[Value]| jar.iter().map(|c| json!({ "name": c["name"], "domain": c["domain"], "partitionKey": c["partitionKey"] })).collect::<Vec<_>>();
    let jar: Vec<Value> = b.cookies()?.into_iter().filter(session).collect();
    let partitioned = !jar.is_empty() && jar.iter().all(|c| c["partitionKey"]["topLevelSite"] == "http://embedder.localhost");
    let own = b.open(&format!("{base}/"))?;
    let at_home = b.eval(&own, SIGNED_IN)?;
    b.close(own)?;
    s.ok(
        "the person signs in in the frame by their passkey, as anywhere; the session's cookie lives in the embedder's partition alone, and the home's own page stays signed out (401)",
        signed_in && me == eve && partitioned && at_home == json!(401),
        json!({ "signed in": signed_in, "email": me, "cookies": shown(&jar), "home's own page": at_home }),
    );
    let shots = s.dir("embed");
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        std::thread::sleep(Duration::from_millis(800));
        let _ = b.screenshot(&page, &shots.join(format!("embedded-{width}.png")));
    }
    b.viewport(&page, 1280, 800, false)?;

    // the share sheet grants access, so it shows in no frame of another
    // site's page: in the embedder's frame a frame of it is refused (its
    // `frame-ancestors 'self'` names no embedder), as a page laid over it
    // could steer a press there
    let made = b.eval_in_frame(
        &page,
        &base,
        "(async () => { const r = await fetch('/api/fragments', { method: 'POST', headers: { 'x-fragment-shell': '1', 'content-type': 'application/json' }, body: JSON.stringify({ label: 'embedded-share' }) }); const j = await r.json(); \
if (!j.name) return `no app: ${r.status}`; const f = document.createElement('iframe'); f.id = 'e2e-share'; f.onload = () => { f.dataset.loaded = '1'; }; f.src = `/share/${encodeURIComponent(j.name)}`; document.body.append(f); return j.name; })()",
    )?;
    let loaded = until_in_frame(&mut b, &page, &base, "document.getElementById('e2e-share')?.dataset.loaded === '1'");
    // a sheet refused is the browser's error page, of no origin the shell can read
    let sheet = b.eval_in_frame(&page, &base, "(() => { try { return document.getElementById('e2e-share').contentDocument?.title ?? 'refused' } catch { return 'refused' } })()").unwrap_or(Value::Null);
    let _ = b.eval_in_frame(&page, &base, "document.getElementById('e2e-share')?.remove()");
    s.ok(
        "in the embedder's frame, an app's share sheet shows in no frame: it grants access, so it is refused under another site's page",
        made.as_str().is_some_and(|n| !n.starts_with("no app")) && loaded && sheet == json!("refused"),
        json!({ "app": made, "loaded": loaded, "the sheet": sheet }),
    );
    let made = made.as_str().unwrap_or("").to_string();

    // an app opens in the shell's frame as the shell opens any (the
    // platform's mint, `/auth/frame`), two frames under the embedder's page
    let opened = b.eval_in_frame(
        &page,
        &base,
        &format!(
            "(async () => {{ const h = {{ 'x-fragment-shell': '1', 'content-type': 'application/json' }}; \
const id = (await (await fetch('/api/identities/me', {{ headers: h }})).json()).id; \
const r = await fetch('/api/fragments', {{ method: 'POST', headers: h, body: JSON.stringify({{ label: 'embedded-app', template: 'blank' }}) }}); const j = await r.json(); \
if (!j.name) return [`no app: ${{r.status}}`, id]; const n = encodeURIComponent(j.name); \
const w = await fetch(`/api/f/${{n}}/files`, {{ method: 'POST', headers: h, body: JSON.stringify({{ message: 'its page', files: [{{ path: 'site/index.html', text: {me_page} }}] }}) }}); \
if (!w.ok) return [`files: ${{w.status}}`, id]; const d = await fetch(`/api/f/${{n}}/deploy`, {{ method: 'POST', headers: h, body: '{{}}' }}); \
if (!d.ok) return [`deploy: ${{d.status}}`, id]; \
const f = document.createElement('iframe'); f.id = 'e2e-app'; f.src = `/auth/frame?name=${{n}}&return=/`; document.body.append(f); return [j.name, id]; }})()",
            me_page = json!(ME_PAGE)
        ),
    )?;
    let (app, id) = (opened[0].as_str().unwrap_or("").to_string(), opened[1].as_str().unwrap_or("").to_string());
    let host = api.site_url(&app, "").split("//").nth(1).unwrap_or("").trim_end_matches('/').to_string();
    let sees = !id.is_empty() && until_in_frame(&mut b, &page, &host, &format!("document.getElementById('me')?.textContent === {}", json!(format!("me:{id}"))));
    let theirs: Vec<Value> = b.cookies()?.into_iter().filter(|c| c["domain"].as_str().is_some_and(|d| !app.is_empty() && d.trim_start_matches('.').starts_with(&app))).collect();
    let kept = !theirs.is_empty() && theirs.iter().all(|c| c["partitionKey"]["topLevelSite"] == "http://embedder.localhost");
    let _ = b.eval_in_frame(&page, &base, "document.getElementById('e2e-app')?.remove()");
    s.ok(
        "in the embedder's frame, an app opens in the shell's frame through the platform's mint and sees the person; its frame cookie lives in the embedder's partition too",
        sees && kept,
        json!({ "app": opened, "sees the person": sees, "cookies": shown(&theirs) }),
    );

    // a grant is never pressed in one click in the embedder's frame: the
    // shell there reads its notices as a client that draws no field, so a
    // Vault ask's card is Open (in the home's own tab) and Decline (the
    // credentials section proves such cards; here, what the frame reads)
    let framed_reads = b.eval_in_frame(&page, &base, NOTICES_READ).unwrap_or(Value::Null);
    let framed: Vec<&str> = framed_reads.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    s.ok(
        "in the embedder's frame, the shell reads its notices without field=1, so a Vault ask's card there grants nothing in one press: Open, in the home's own tab, and Decline",
        !framed.is_empty() && framed.iter().all(|u| *u == format!("{base}/api/notices")),
        &framed_reads,
    );

    // someone asks the person for access to their app: in the embedder's
    // frame its notice has no Share (each grants access), but a link to
    // the home's own tab, where it is answered; Dismiss stays
    let (kit, _) = api.e2e_session("kit.embed@e2e.test")?;
    let ask_at = format!("/auth/fragment/ask?name={made}&return=/");
    let asking = super::signin::with_session(api, "GET", &ask_at, &kit)?;
    std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64 + 100));
    let sent = super::share::post(api, &ask_at, &kit, &base, &[("form", &super::share::form_of(&asking)), ("life", &super::share::value_of(&asking, "name=\"life\""))])?;
    anyhow::ensure!(sent.status == 200 && sent.text.contains("Request sent"), "kit's request for access: {sent}");
    b.eval_in_frame(&page, &base, "location.reload()")?;
    let asked_row = format!("document.querySelector('#notifications-popover .notif-item[data-id^=\"asked:{made}:\"]')");
    let open_inbox = format!(
        "(() => {{ const p = document.getElementById('notifications-popover'); if (p.hidden) document.getElementById('notifications-button').click(); return !p.hidden && !!{asked_row}; }})()"
    );
    let listed = until_in_frame(&mut b, &page, &base, &open_inbox);
    let answers = format!(
        "[...({asked_row}?.querySelectorAll('.notif-action') ?? [])].map((a) => [a.tagName, a.textContent, a.target ?? '', a.href ?? ''])"
    );
    let answers = b.eval_in_frame(&page, &base, &answers).unwrap_or(Value::Null);
    let shares = b.eval_in_frame(&page, &base, "[...document.querySelectorAll('button, a')].filter((n) => n.textContent.startsWith('Share as')).length").unwrap_or(Value::Null);
    s.ok(
        "in the embedder's frame, someone's ask for access to the person's app has no Share in the frame (each grants access), but a link to the home's own tab, where it is answered, and Dismiss",
        listed && answers == json!([["A", "Answer in this home's own tab", "_blank", format!("{base}/")], ["BUTTON", "Dismiss", "", ""]]) && shares == json!(0),
        json!({ "listed": listed, "answers": answers, "Share buttons": shares }),
    );
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        std::thread::sleep(Duration::from_millis(800));
        // a resize closes the inbox: open it again at each width
        let _ = until_in_frame(&mut b, &page, &base, &open_inbox);
        std::thread::sleep(Duration::from_millis(300));
        let _ = b.screenshot(&page, &shots.join(format!("asked-{width}.png")));
    }
    b.viewport(&page, 1280, 800, false)?;

    // the Apps page's Sharing, in the embedder's frame: a link to the
    // sheet in the home's own tab, never the sheet in a frame
    b.eval_in_frame(&page, &base, "location.assign('/apps')")?;
    let row = format!("document.querySelector('#apps-page .app-row[data-fragment=\"{made}\"]')");
    let listed = until_in_frame(&mut b, &page, &base, &format!("!!{row}?.querySelector('button[data-action=sharing]')"));
    if listed {
        b.eval_in_frame(&page, &base, &format!("{row}.querySelector('button[data-action=sharing]').click()"))?;
    }
    let link = listed && until_in_frame(&mut b, &page, &base, &format!("!!{row}?.querySelector('.app-sharing-own-tab a')"));
    let sharing = b
        .eval_in_frame(&page, &base, &format!("(() => {{ const a = {row}?.querySelector('.app-sharing-own-tab a'); return [a?.href ?? null, a?.target ?? null, !!{row}?.querySelector('iframe')]; }})()"))
        .unwrap_or(Value::Null);
    s.ok(
        "in the embedder's frame, the Apps page's Sharing is a link to the app's share sheet in the home's own tab, with no frame of it",
        link && sharing == json!([format!("{base}/share/{made}"), "_blank", false]),
        json!({ "listed": listed, "sharing": sharing }),
    );
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        std::thread::sleep(Duration::from_millis(800));
        let _ = b.eval_in_frame(&page, &base, &format!("{row}?.querySelector('.app-sharing-own-tab')?.scrollIntoView({{ block: 'center' }})"));
        std::thread::sleep(Duration::from_millis(300));
        let _ = b.screenshot(&page, &shots.join(format!("sharing-{width}.png")));
    }
    b.viewport(&page, 1280, 800, false)?;

    // connecting an account needs the home's own tab: the frame says so,
    // and opens no window that could not finish it
    b.eval_in_frame(&page, &base, "location.assign('/settings')")?;
    let offered = until_in_frame(&mut b, &page, &base, "!!document.querySelector('#settings-connections [data-action=connect]')");
    // as a person does: the provider's card opens its sheet, then Connect in it
    let pressed = "(() => { const go = document.querySelector('#settings-connections [data-action=connect]'); \
if (!go.closest('dialog')?.open) go.closest('[data-provider]').querySelector('[data-action=open]').click(); go.click(); \
const said = go.closest('[data-provider]').querySelector('.provider-said'); const a = said?.querySelector('a[target=_blank]'); return [!!said?.textContent.includes(\"this home's own tab\"), a?.href ?? null]; })()";
    let said = if offered { b.eval_in_frame(&page, &base, pressed)? } else { Value::Null };
    s.ok(
        "in the embedder's frame, Connect says connecting works in the home's own tab and links to it, opening no window",
        offered && said == json!([true, format!("{base}/settings")]),
        json!({ "offered": offered, "said": said }),
    );
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        std::thread::sleep(Duration::from_millis(800));
        // at each width the sheet open and its answer shown (pressed again)
        let _ = b.eval_in_frame(&page, &base, pressed);
        std::thread::sleep(Duration::from_millis(300));
        let _ = b.screenshot(&page, &shots.join(format!("connect-{width}.png")));
    }
    b.viewport(&page, 1280, 800, false)?;
    let _ = b.eval_in_frame(&page, &base, "document.querySelector('dialog.provider-sheet[open]')?.close()");

    // Settings' Secrets, in the embedder's frame: the list reads, and
    // adding a secret or changing what may use one is a link to the home's
    // own tab, with nothing to press in the frame
    let secrets = b
        .eval_in_frame(
            &page,
            &base,
            "(() => { const s = document.getElementById('settings-secrets'); const a = s?.querySelector('.secret-own-tab a'); \
return [a?.href ?? null, a?.target ?? null, s ? s.querySelectorAll('button, input, dialog, .provider-switch').length : null]; })()",
        )
        .unwrap_or(Value::Null);
    s.ok(
        "in the embedder's frame, Settings' Secrets reads, and adding or changing a secret is a link to the home's own tab, with nothing to press there",
        secrets == json!([format!("{base}/settings"), "_blank", 0]),
        &secrets,
    );
    for (width, height, mobile) in [(1280, 800, false), (390, 844, true)] {
        b.viewport(&page, width, height, mobile)?;
        std::thread::sleep(Duration::from_millis(800));
        let _ = b.eval_in_frame(&page, &base, "document.getElementById('settings-secrets')?.scrollIntoView({ block: 'start' })");
        std::thread::sleep(Duration::from_millis(300));
        let _ = b.screenshot(&page, &shots.join(format!("secrets-{width}.png")));
    }
    b.viewport(&page, 1280, 800, false)?;

    // the embedder's own page writes nothing as the person: its requests
    // carry the frame's cookie, and the home refuses them by their origin
    let posts = format!(
        "Promise.all([['/auth/logout', ''], ['/auth/switch', ''], ['/api/fragments', JSON.stringify({{ label: 'from the embedder' }})]].map(([p, body]) => fetch({} + p, {{ method: 'POST', mode: 'no-cors', credentials: 'include', body }}).then(() => 'sent', (e) => String(e)))).then((r) => r.join())",
        json!(base)
    );
    let sent = b.eval(&page, &posts)?;
    std::thread::sleep(Duration::from_millis(500));
    let w = b.watched(&page)?;
    let answers: Vec<Option<(u64, bool)>> = ["/auth/logout", "/auth/switch", "/api/fragments"].iter().map(|p| posted(&w, &format!("{base}{p}"))).collect();
    let still = until_in_frame(&mut b, &page, &base, SIGNED_IN);
    s.ok(
        "the embedder's top-level page POSTs to the home with the frame's cookie (sign-out, switch, a new fragment), and the home refuses each by its origin (403, 403, 401): the frame stays signed in",
        answers == [Some((403, true)), Some((403, true)), Some((401, true))] && still,
        json!({ "sent": sent, "answers": answers, "still signed in": still }),
    );

    // another account, in the frame: the switch's pages show there, on to
    // the door's sign-in, and the person signs in again
    b.eval_in_frame(&page, &base, "(() => { const f = document.createElement('form'); f.method = 'post'; f.action = '/auth/switch'; document.body.append(f); f.submit(); })()")?;
    let at_door = until_in_frame(&mut b, &page, &door, "document.querySelector('main')?.dataset.ready === '1'");
    if at_door {
        b.eval_in_frame(&page, &door, &fill)?;
    }
    let again = at_door && until_in_frame(&mut b, &page, &base, SIGNED_IN);
    s.ok("\"Use another account\" in the frame goes on there to the door's sign-in (not a page the browser blocks), and signs the person in again", at_door && again, json!({ "at the door": at_door, "signed in again": again }));

    // the session lapses while an app shows in the shell's frame: the app's
    // frame says signed out, and its Sign in (the shell's note over it, and
    // the mint's own page under it) signs in again in the embedder's frame,
    // never taking the embedder's page away
    let lapsed = format!(
        "(async () => {{ await fetch('/auth/logout', {{ method: 'POST' }}); const f = document.createElement('iframe'); f.id = 'e2e-lapsed'; f.dataset.fragment = {app}; \
f.dataset.src = `/auth/frame?name=${{encodeURIComponent({app})}}&return=/`; f.src = f.dataset.src; document.body.append(f); return true; }})()",
        app = json!(app)
    );
    let _ = b.eval_in_frame(&page, &base, &lapsed);
    let noted = until_in_frame(&mut b, &page, &base, "document.querySelector('.frame-note a.allow')?.target === '_self'");
    // the mint's page, read from the shell's frame (one origin, one process:
    // a frame in a frame of another site is no target of its own); by its
    // id, since the shell's own app frames carry `data-fragment` too
    let mint_link = b.eval_in_frame(&page, &base, "document.getElementById('e2e-lapsed')?.contentDocument?.querySelector('a[href=\"/auth/login\"]')?.target ?? null").unwrap_or(Value::Null);
    if noted {
        b.eval_in_frame(&page, &base, "document.querySelector('.frame-note a.allow').click()")?;
    }
    let to_door = noted && until_in_frame(&mut b, &page, &door, "document.querySelector('main')?.dataset.ready === '1'");
    let top = b.eval(&page, "location.origin")?;
    if to_door {
        b.eval_in_frame(&page, &door, &fill)?;
    }
    let back = to_door && until_in_frame(&mut b, &page, &base, SIGNED_IN);
    s.ok(
        "a session that lapses while an app shows in the embedder's frame: the app's Sign in (the shell's note, and the mint's page under it) goes on in that frame to the door's sign-in, the embedder's page staying, and signs the person in again there",
        noted && mint_link == json!("_parent") && to_door && top == json!(embedder) && back,
        json!({ "the shell's note targets _self": noted, "the mint's link targets": mint_link, "at the door": to_door, "the top": top, "signed in again": back }),
    );

    // signing out in the frame (the shell's form) ends it
    b.eval_in_frame(&page, &base, "(() => { const f = document.createElement('form'); f.method = 'post'; f.action = '/auth/logout'; document.body.append(f); f.submit(); })()")?;
    let out = until_in_frame(&mut b, &page, &base, &format!("{SIGNED_IN}.then((s) => s === 401)"));
    let left: Vec<Value> = b.cookies()?.into_iter().filter(session).collect();
    s.ok("signing out in the frame ends the session, and its cookie leaves the embedder's partition", out && left.is_empty(), json!({ "signed out": out, "cookies": shown(&left) }));

    // top-level, the same platform signs in as it always did: its own cookie
    let top = sign_in(&mut b, &page, api, &door, eve)?;
    let own: Vec<Value> = b.cookies()?.into_iter().filter(session).collect();
    // its shell, top-level, reads them with their field, as before
    b.navigate(&page, &format!("{base}/"))?;
    let with_field = b.until(&page, &format!("{NOTICES_READ}.includes(location.origin + '/api/notices?field=1')"), WAIT);
    let reads = b.eval(&page, NOTICES_READ).unwrap_or(Value::Null);
    s.ok(
        "signed in top-level on the same platform, the session's cookie is the platform's own (no partition), and the shell reads its notices with field=1 (a Vault ask's Allow here), as without an embedder",
        top.is_some() && own.len() == 1 && own[0]["partitionKey"].is_null() && with_field,
        json!({ "cookies": shown(&own), "notices read": reads }),
    );
    Ok(())
}
