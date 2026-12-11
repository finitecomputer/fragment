//! A private agent (docs/api.md, "A private agent"; FIN-622, milestone
//! 1): the deployment lists the suite's operator's private home
//! (`FRAGMENT_PRIVATE_HOMES`), whose door here is the real passkey door
//! (crates/identity-door), trusting the key the admin asks it with
//! (`PRIVATE_HOME_KEY`). Valid: the operator's own view names their home
//! and anyone else's nothing; the shell's page may frame it; asked, the
//! door is asked for the operator's own email, never the request's, and
//! its invite is where they go; Settings offers it and the sidebar frames
//! the home, at 1280 and 390. Replay: asked again, another invite (each
//! ask signed afresh, so the door's replay check refuses none of ours).
//! Invalid: anyone else is refused, the door never asked. Each answered
//! ask is in the operators' log. Local alone: a hosted run's deployment
//! lists no home of the suite's.

use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::Result;
use fragment_identity_door::passkeys::PasskeysConfig;
use fragment_identity_door::{Client, Config, Door};
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::api::Api;
use crate::devstack;
use crate::{Need, Suite};

/// The door's own secret (its state's seal, its verifiers and nonces).
const DOOR_SECRET: &[u8] = b"the e2e private home's door's own secret, 32 bytes or more";
const WAIT: Duration = Duration::from_secs(20);

/// The operator's private home, for the run: its door (the real one),
/// where it keeps its state, and the key it trusts to ask it for invites.
pub struct PrivateHome {
    pub url: String,
    pub state: PathBuf,
    pub inviter: Keys,
    _door: Door,
}

impl PrivateHome {
    /// A door on a port of its own under `scratch`, trusting a new key.
    pub fn start(scratch: &Path) -> Result<PrivateHome> {
        let port = devstack::free_port()?;
        let url = format!("http://localhost:{port}");
        let state = scratch.join("private-home-door");
        std::fs::create_dir_all(&state)?;
        std::fs::set_permissions(&state, std::os::unix::fs::PermissionsExt::from_mode(0o700))?;
        let inviter = Keys::generate();
        let passkeys = PasskeysConfig {
            rp_id: "localhost".into(),
            origin: reqwest::Url::parse(&url)?,
            rp_name: "A private home".into(),
            state_dir: state.clone(),
            inviter: Some(inviter.pubkey_hex().to_string()),
        };
        // the home's door signs people in to the home's own cell, its one
        // client: this run starts no such cell, so its callback goes unused
        let client = Client::with_secret(crate::DOOR_CLIENT, crate::DOOR_KEY, &[format!("{url}/auth/callback").as_str()])?;
        let door = Door::start(Config::with_passkeys(([127, 0, 0, 1], port).into(), &url, DOOR_SECRET.to_vec(), passkeys, vec![client])?)?;
        Ok(PrivateHome { url, state, inviter, _door: door })
    }

    /// The node's `FRAGMENT_PRIVATE_HOMES` and key: this home, `operator`'s.
    pub fn vars(&self, operator: &Keys) -> devstack::PrivateHomesVars {
        let homes = json!([{ "npub": fragment_core::npub::encode(operator.pubkey_hex()), "door": self.url }]).to_string();
        devstack::PrivateHomesVars { homes, key: self.inviter.secret_hex() }
    }

}

/// The emails the door keeping its state in `state` holds an invite for,
/// as its state file says.
fn invited_at(state: &Path) -> Vec<String> {
    let file: Value = std::fs::read(state.join("accounts.json")).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or(Value::Null);
    file["invites"].as_array().into_iter().flatten().filter_map(|i| i["email"].as_str().map(str::to_string)).collect()
}

pub fn private_agent(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("private-agent", &[Need::Node, Need::Deployment, Need::Chrome]) {
        return Ok(());
    }
    let Some(home) = s.private_home.as_ref() else {
        s.ok("the run's node lists the operator's private home", false, "no home started");
        return Ok(());
    };
    let (door, state) = (home.url.clone(), home.state.clone());
    let invited = || invited_at(&state);
    let email = "operator@e2e.test";
    let session = api.sign_in(email)?;
    let _ = api.approve(&session, &s.operator);
    let operator = s.operator.clone();
    let stranger = api.person()?;

    // whose home is where: the operator's own view, and the shell's page
    let me = api.signed(&operator, "GET", "/api/identities/me", None)?;
    let theirs = api.signed(&stranger, "GET", "/api/identities/me", None)?;
    s.ok(
        "the operator's own view names their private home, by its origin; anyone else's names none",
        me.status == 200 && me.body["privateHome"] == json!({ "origin": door }) && theirs.status == 200 && theirs.body.get("privateHome").is_none(),
        json!([me.body.get("privateHome"), theirs.body.get("privateHome")]),
    );
    let shell = api.external(&format!("{}/", api.base))?;
    let csp = shell.header("content-security-policy");
    s.ok("the shell's page may frame the private homes the deployment lists (frame-src)", csp.split(';').any(|d| d.trim().starts_with("frame-src") && d.split_whitespace().any(|w| w == door)), &csp);

    // the ask: the operator's own email, never anyone else's
    let refused = api.signed(&stranger, "POST", "/api/admin/private-agent", None)?;
    s.ok("anyone else is refused (403), the home's door never asked", refused.status == 403 && invited().is_empty(), &refused);
    let asked = api.signed(&operator, "POST", "/api/admin/private-agent", Some(&json!({ "email": "someone-else@e2e.test" })))?;
    let url = asked.body["url"].as_str().unwrap_or("").to_string();
    s.ok(
        "asked, the door's invite for the operator's own email (never the request's) is where they go",
        asked.status == 200 && asked.body["invited"] == true && url.starts_with(&format!("{door}/invite/")) && invited() == [email],
        json!([asked.body, invited()]),
    );
    let again = api.signed(&operator, "POST", "/api/admin/private-agent", None)?;
    s.ok(
        "asked again, another invite: each ask is signed afresh, so the door's replay check refuses none",
        again.status == 200 && again.body["invited"] == true && again.body["url"] != asked.body["url"] && invited() == [email],
        &again,
    );
    let log = api.signed(&operator, "GET", "/api/admin/log", None)?;
    let noted = log.body["entries"].as_array().into_iter().flatten().filter(|e| e["action"] == "private-agent" && e["target"] == me.body["id"]).count();
    s.ok("each answered ask is in the operators' log, naming the operator", noted == 2, format!("{noted} entries"));

    shell_offers(s, api, &session, &door)
}

/// The operator's shell: Settings offers Add a private agent, and the
/// sidebar frames their home; anyone else's offers neither.
fn shell_offers(s: &mut Suite, api: &Api, session: &str, door: &str) -> Result<()> {
    let Some(mut b) = s.browser()? else {
        s.ok("Chrome is installed for the operator's shell (set CHROME_BIN)", false, "no Chrome found");
        return Ok(());
    };
    let shots = s.dir("private-agent");
    let offer = "[...document.querySelectorAll('#settings-page button')].find(x => x.textContent.trim() === 'Add a private agent' && x.getClientRects().length)";
    let row = "document.getElementById('private-link')";
    b.set_cookie(&format!("{}/", api.base), "fragment_session", session)?;
    let page = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&page, 1280, 800, false)?;
    let shown = b.until(&page, &format!("location.pathname === '/settings' && !!{offer} && !{row}.hidden"), WAIT);
    b.eval(&page, &format!("({offer})?.scrollIntoView({{ block: 'center' }}), true"))?;
    let _ = b.screenshot(&page, &shots.join("offer-1280.png"));
    b.viewport(&page, 390, 844, true)?;
    b.eval(&page, &format!("({offer})?.scrollIntoView({{ block: 'center' }}), true"))?;
    let fits = b.until(&page, &format!("(() => {{ const r = ({offer})?.getBoundingClientRect(); return !!r && r.width > 0 && r.left >= 0 && r.right <= innerWidth; }})()"), WAIT);
    let _ = b.screenshot(&page, &shots.join("offer-390.png"));
    s.ok("the operator's Settings offer Add a private agent, whole at 1280 and at 390, and the sidebar a row for their home", shown && fits, b.eval(&page, "document.getElementById('settings-page')?.innerText ?? ''")?);

    // the sidebar's row frames the home, its passkeys let in
    b.viewport(&page, 1280, 800, false)?;
    b.eval(&page, &format!("{row}.click(), true"))?;
    let framed = format!("[...document.querySelectorAll('iframe')].find(f => f.src === {:?})", format!("{door}/"));
    let open = b.until(&page, &format!("!!{framed} && {framed}.checkVisibility()"), WAIT);
    let allow = b.eval(&page, &format!("{framed}?.allow ?? ''"))?;
    let _ = b.screenshot(&page, &shots.join("framed-1280.png"));
    b.viewport(&page, 390, 844, true)?;
    let _ = b.screenshot(&page, &shots.join("framed-390.png"));
    s.ok(
        "its row opens the home's own page in a frame, straight to its origin, its passkeys let in",
        open && allow.as_str().is_some_and(|a| a.contains(&format!("publickey-credentials-get {door}"))),
        &allow,
    );

    // pressed, the browser goes to the home's door, the invite's page
    b.viewport(&page, 1280, 800, false)?;
    b.eval(&page, "history.pushState(null, '', '/settings'); dispatchEvent(new PopStateEvent('popstate')); true")?;
    b.until(&page, &format!("!!{offer}"), WAIT);
    b.eval(&page, &format!("({offer}).click(), true"))?;
    let went = b.until(&page, &format!("location.href.startsWith({:?}) && document.querySelector('main')?.dataset.ready === '1'", format!("{door}/invite/")), WAIT);
    let _ = b.screenshot(&page, &shots.join("invite-1280.png"));
    s.ok("pressed, the browser goes to the operator's own invite at their home's door", went, b.eval(&page, "location.href")?);
    b.close(page)?;

    // anyone else: neither
    let other = api.sign_in(&format!("private-agent-stranger-{}@e2e.test", crate::api::now_s()))?;
    b.set_cookie(&format!("{}/", api.base), "fragment_session", &other)?;
    let theirs = b.open(&format!("{}/settings", api.base))?;
    b.viewport(&theirs, 1280, 800, false)?;
    let drawn = b.until(&theirs, "location.pathname === '/settings' && (document.getElementById('settings-page')?.innerText ?? '').includes('Agents')", WAIT);
    let offered = b.eval(&theirs, &format!("!!{offer} || !{row}.hidden"))?;
    let _ = b.screenshot(&theirs, &shots.join("none-1280.png"));
    s.ok("anyone else's shell offers no private agent, and no row for a home", drawn && offered == false, b.eval(&theirs, "document.getElementById('settings-page')?.innerText ?? ''")?);
    Ok(())
}
