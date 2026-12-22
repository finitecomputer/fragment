//! The hosted half of xtask scenario. Use the same sign-in, key pairing,
//! browser and run-scoped sweep as an e2e. This is not a scored test lane.
use super::{api, browser, preflight, read_secret, suite, sweep, Api};
use anyhow::{bail, ensure, Context, Result};
use fragment_devstack::scenario::{check_path, check_role, role_dir, roles};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::Duration;

fn save(file: &Path, value: &Value) -> Result<()> {
    use std::io::Write;
    let tmp = file.with_extension(format!("{}.tmp", fragment_devstack::random_hex(8)));
    let mut f = fs::OpenOptions::new().write(true).create_new(true).mode(0o600).open(&tmp)?;
    f.write_all(&serde_json::to_vec(value)?)?;
    f.sync_all()?;
    fs::rename(tmp, file)?;
    Ok(())
}

// A Playwright storage state. Keep this file and the paired CLI home out of
// the run description. Use exactly the host-only cookie the harness sets.
fn storage(base: &str, session: &str) -> Result<Value> {
    let url = reqwest::Url::parse(base)?;
    ensure!(
        url.scheme() == "https" || (url.scheme() == "http" && url.host_str() == Some("127.0.0.1") && url.port().is_some()),
        "expected HTTPS or a disposable loopback node"
    );
    let mut cookie = browser::cookie(base, "fragment_session", session);
    cookie.as_object_mut().context("a session cookie")?.remove("url");
    cookie["path"] = json!("/");
    cookie["domain"] = json!(url.host_str().context("a preview host")?);
    cookie["expires"] = json!(-1);
    Ok(json!({"cookies":[cookie], "origins":[]}))
}

fn list_entries(api: &Api, session: &str) -> Result<Vec<(String, String)>> {
    let reply = sweep::shell(api, session, "GET", "/api/fragments")?;
    ensure!(reply.status == 200, "listing the scenario's fragments returned {}", reply.status);
    reply.body["fragments"]
        .as_array()
        .context("expected fragments")?
        .iter()
        .map(|f| {
            let name = f["name"].as_str().map(String::from).context("a fragment name")?;
            let role = f["role"].as_str().unwrap_or("").to_owned();
            Ok((name, role))
        })
        .collect()
}

fn list(api: &Api, session: &str) -> Result<Vec<String>> {
    Ok(list_entries(api, session)?.into_iter().map(|(name, _)| name).collect())
}

fn seed(api: &Api, keys: &fragment_nip98::Keys, name: &str, run: &str, start: u64) -> Result<()> {
    let created = api.create_with(keys, json!({"name":name,"template":"calendar","visibility":"members","title":"My Calendar"}))?;
    ensure!(
        created.status == 200,
        "creating a calendar returned {}. Does this release include the calendar template?",
        created.status
    );
    let event = json!({"id":format!("review-{run}"),"input":{
        "calendar":"personal","title":"Design review","start":start,"end":start+3_600_000
    }});
    let add = || api.signed(keys, "POST", &format!("/api/f/{name}/ops/add"), Some(&event));
    let first = add()?;
    ensure!(
        first.status == 200 && first.body["result"]["event"]["title"] == "Design review",
        "seeding the event returned {}",
        first.status
    );
    let replay = add()?;
    ensure!(
        replay.status == 200 && replay.body["result"] == first.body["result"],
        "replaying the insert changed the event"
    );
    Ok(())
}

fn world_ready_expr(base: &str) -> Result<String> {
    // Shell pages (cell/shell/index.html) mount #layout / #first-run / #still-loading
    // and reveal #layout or #first-run once signed in. Standalone platform pages
    // (such as /cli via share::sheet_page) omit those shell containers; require a
    // loaded same-origin page that did not bounce to sign-in.
    Ok(format!(
        r#"(() => {{
            if (location.origin !== {base} || document.readyState !== 'complete') return false;
            if (location.pathname.startsWith('/auth/')) return false;
            const shell = !!(document.getElementById('layout') || document.getElementById('first-run') || document.getElementById('still-loading'));
            if (shell) {{
                return !document.getElementById('still-loading')
                    && !document.querySelector('#first-run-card a[href^="/auth/login"]')
                    && !!document.querySelector('#layout:not([hidden]), #first-run:not([hidden])');
            }}
            if (document.querySelector('meta[http-equiv="refresh" i]')) return false;
            if (document.querySelector('a[href^="/auth/login"], form[action^="/auth/login"]')) return false;
            if (document.title === 'Not signed in') return false;
            return !!document.body && document.body.innerText.trim().length > 0;
        }})()"#,
        base = serde_json::to_string(base)?
    ))
}

fn world_target_path(facts: &Value, base: &str, override_path: Option<&str>) -> Result<String> {
    let landing = facts["url"].as_str().and_then(|url| url.strip_prefix(base)).context("wrong landing URL")?;
    let path = override_path.unwrap_or(landing);
    check_path(path)?;
    Ok(path.to_owned())
}

fn open(dir: &Path, base: &str, session: &str, path: &str, calendar: Option<u64>, capture: bool) -> Result<()> {
    ensure!(std::env::var_os("CHROME_BIN").is_some(), "set CHROME_BIN to your isolated browser launcher");
    let mut browser = browser::Browser::launch_mode(dir, &[], None, capture)?.context("browser unavailable")?;
    open_in(&mut browser, dir, base, session, path, calendar, capture, Duration::from_secs(30))
}

#[allow(clippy::too_many_arguments)]
fn open_in(
    browser: &mut browser::Browser,
    dir: &Path,
    base: &str,
    session: &str,
    path: &str,
    calendar: Option<u64>,
    capture: bool,
    timeout: Duration,
) -> Result<()> {
    browser.set_cookie(&format!("{base}/"), "fragment_session", session)?;
    check_path(path)?;
    let page = browser.open(&format!("{base}{path}"))?;
    if capture {
        browser.viewport(&page, 1280, 900, false)?;
    }
    if let Some(start) = calendar {
        calendar_week(browser, &page, start, capture)?;
    } else if capture {
        let ready = world_ready_expr(base)?;
        ensure!(browser.until(&page, &ready, timeout), "signed-in page did not open");
        browser.eval(&page, "document.fonts.ready.then(() => new Promise(r => requestAnimationFrame(() => requestAnimationFrame(r))))")?;
    }
    if capture {
        browser.screenshot(&page, &dir.join("capture.png"))?;
    } else {
        eprintln!("Signed-in browser open. Press Enter here to close it.");
        std::io::stdin().read_line(&mut String::new())?;
    }
    Ok(())
}

fn calendar_week(browser: &mut browser::Browser, page: &browser::Page, start: u64, capture: bool) -> Result<()> {
    // A fresh profile starts on today's week. Reopen the fixture's week
    // even after Sunday night, without changing the browser clock.
    ensure!(
        browser.until(page, "!!document.querySelector('.schedules-cal-controls')", Duration::from_secs(30)),
        "calendar did not open"
    );
    let navigate = r#"(() => {
        const controls = document.querySelector('.schedules-cal-controls');
        const monday = date => {
            date.setDate(date.getDate() - (date.getDay() + 6) % 7);
            return Date.UTC(date.getFullYear(), date.getMonth(), date.getDate());
        };
        const weeks = (monday(new Date(SEED_MS)) - monday(new Date())) / 604800000;
        if (!weeks) return true;
        controls.querySelector('[data-view="week"]').click();
        const direction = weeks < 0 ? 'Previous' : 'Next';
        for (let i = 0; i < Math.abs(weeks); ++i)
            document.querySelector('.schedules-cal-controls button[aria-label="' + direction + '"]').click();
        return true;
    })()"#
        .replace("SEED_MS", &start.to_string());
    browser.eval(page, &navigate)?;
    let visible =
        r#"location.pathname === '/schedules' && [...document.querySelectorAll('.schedules-ev-block')].some(e => e.offsetWidth && e.textContent.includes('Design review'))"#;
    if capture {
        ensure!(browser.until(page, visible, Duration::from_secs(30)), "Design review missing from the calendar");
    }
    Ok(())
}

type Files = std::collections::BTreeMap<String, Vec<u8>>;

// A skill is an explicit package. Never follow a link out of the named
// directory, include local dotfiles or copy neighbouring packages.
fn package(dir: &Path) -> Result<(String, Files)> {
    fn collect(dir: &Path, prefix: &str, files: &mut Files) -> Result<()> {
        for file in fs::read_dir(dir)? {
            let file = file?;
            let part = file.file_name().into_string().map_err(|_| anyhow::anyhow!("non-UTF8 skill path"))?;
            if part.starts_with('.') {
                continue;
            }
            let path = format!("{prefix}/{part}");
            let kind = file.file_type()?;
            if kind.is_dir() {
                collect(&file.path(), &path, files)?;
            } else {
                ensure!(kind.is_file(), "a skill package may not contain links or special files");
                files.insert(path, fs::read(file.path())?);
            }
        }
        Ok(())
    }
    let slug = dir.file_name().and_then(|s| s.to_str()).context("skill directory name")?;
    ensure!(!slug.starts_with('.') && !slug.contains('\\'), "invalid skill directory");
    let prefix = format!("skills/{slug}");
    let mut files = Files::new();
    collect(dir, &prefix, &mut files)?;
    ensure!(files.contains_key(&format!("{prefix}/SKILL.md")), "expected SKILL.md in the skill directory");
    Ok((prefix, files))
}

fn batches(changes: Vec<(Value, usize)>) -> Result<Vec<Vec<Value>>> {
    use fragment_proto::limits::{API_FILES_WRITE_MAX_BYTES, FILE_WRITES_MAX};
    let mut batches = Vec::new();
    let mut writes = Vec::new();
    let mut size = 0;
    for (file, n) in changes {
        ensure!(n <= API_FILES_WRITE_MAX_BYTES, "one skill file exceeds Fragment's file write limit");
        if writes.len() == FILE_WRITES_MAX || size + n > API_FILES_WRITE_MAX_BYTES {
            batches.push(std::mem::take(&mut writes));
            size = 0;
        }
        size += n;
        writes.push(file);
    }
    if !writes.is_empty() {
        batches.push(writes);
    }
    Ok(batches)
}

fn install(api: &Api, keys: &fragment_nip98::Keys, name: &str, exists: bool, dir: &Path) -> Result<()> {
    use base64::Engine;
    let (prefix, files) = package(dir)?;
    if !exists {
        let made = api.create_with(keys, json!({"name":name,"template":"agent","visibility":"members","title":"Scenario agent"}))?;
        ensure!(made.status == 200 && made.body["name"] == name, "creating the private agent returned {}", made.status);
    }
    let endpoint = format!("/api/f/{name}/files");
    let remote = api.signed(keys, "GET", &endpoint, None)?;
    ensure!(remote.status == 200, "listing the agent profile returned {}", remote.status);
    let mut changes = vec![];
    let mut present = std::collections::BTreeSet::new();
    let subtree = format!("{prefix}/");
    for row in remote.body["files"].as_array().context("missing agent files")? {
        let path = row["path"].as_str().context("missing profile path")?;
        if path.starts_with(&subtree) && !files.contains_key(path) && row["release"] != true {
            changes.push((json!({"path":path,"delete":true}), 0));
        }
        present.insert(path);
    }
    let read = |path: &str| api.signed(keys, "GET", &format!("/api/f/{name}/file?path={}", api::url_enc(path)), None);
    for (path, bytes) in &files {
        if present.contains(path.as_str()) {
            let old = read(path)?;
            ensure!(old.status == 200, "reading the skill returned {}", old.status);
            if old.bytes == *bytes {
                continue;
            }
        }
        changes.push((json!({"path":path,"base64":base64::engine::general_purpose::STANDARD.encode(bytes)}), bytes.len()));
    }
    for files in batches(changes)? {
        // Include the starting revisions so A -> B -> A writes A again.
        let key = fragment_core::blob::sha256_hex(&serde_json::to_vec(&(&remote.body["files"], &files))?);
        let data = json!({"key":key,"files":files,"message":"Update scenario skill"});
        let wrote = api.signed(keys, "POST", &endpoint, Some(&data))?;
        ensure!(wrote.status == 200, "writing the skill returned {}", wrote.status);
    }
    // Repeating the deploy also recovers a previous interrupted upload.
    let deployed = api.signed(keys, "POST", &format!("/api/f/{name}/deploy"), Some(&json!({})))?;
    ensure!(deployed.status == 200, "deploying the profile returned {}", deployed.status);
    for (path, bytes) in files {
        let got = read(&path)?;
        ensure!(got.status == 200 && got.bytes == bytes, "the skill did not read back from the agent");
    }
    Ok(())
}

/// xtask owns the lock and journals the run before starting this process.
/// Recovery uses only this directory's identity records, never a checkout's
/// last-run pointer or a deployment-wide list of people.
fn begin_pair(s: &crate::Suite, api: &Api, home: &Path) -> Result<Value> {
    fs::DirBuilder::new().mode(0o700).create(home)?;
    // Pass an explicit host so the exported CLI home remembers the
    // preview even when a consumer has no FRAGMENT_HOST environment.
    s.cli_json(api, home, &["--host", &api.base, "login", "--no-wait", "--json"])
}

fn pair(s: &crate::Suite, api: &Api, home: &Path) -> Result<()> {
    let pending = begin_pair(s, api, home)?;
    if api.base.starts_with("http://127.0.0.1:") {
        // A fresh guest's wall clock can lag the host. Submit the
        // actual forms it served, respecting their arming delay.
        let npub = pending["npub"].as_str().context("missing pending key")?;
        let code = pending["code"].as_str().context("missing code")?;
        let session = api.sign_in(&crate::cli_email(npub)?)?;
        let mut page = api.call(api::Call {
            method: "GET",
            url: format!("{}/cli", api.base),
            cookie: Some(format!("fragment_session={session}")),
            ..Default::default()
        })?;
        for path in ["/cli", "/cli/approve"] {
            ensure!(page.status == 200, "pairing page returned {}", page.status);
            let html = std::str::from_utf8(&page.bytes)?;
            let token = html
                .split_once("name=\"form\" value=\"")
                .and_then(|(_, rest)| rest.split_once('"'))
                .context("missing approval form")?
                .0;
            std::thread::sleep(Duration::from_millis(fragment_core::form::DELAY_MS as u64));
            page = api.cli_form(&session, path, &[("form", token), ("code", code)])?;
        }
        ensure!(page.status == 200, "pairing failed with {}", page.status);
    } else {
        crate::approve_login(api, &pending)?;
    }
    finish_pair(s, api, home)
}

fn finish_pair(s: &crate::Suite, api: &Api, home: &Path) -> Result<()> {
    ensure!(s.cli(api, home, &["login", "--no-browser"]).status.success(), "hosted CLI pairing failed");
    Ok(())
}

// A new node, its fake vendors and data all die with the callback. The
// guest receives no preview session, model key or deployment credential.
pub fn once(s: &crate::Suite, api: &Api, target: &str, root: &Path, driver: &Path, source: &str) -> Result<()> {
    let run = &s.run;
    let dir = root.join(run);
    let home = dir.join("cli");
    pair(s, api, &home)?;
    let keys = s.cli_keys(&home).context("missing key")?;
    let owner = api.identity(&keys)?;
    let session = api.sign_in(&crate::cli_email(&fragment_core::npub::encode(keys.pubkey_hex()))?)?;
    ensure!(api.who(&session)?["id"] == owner, "browser and CLI identities differ");
    save(&dir.join("storage.json"), &storage(&api.base, &session)?)?;
    let name = api.qualified(&keys, &sweep::label(run, "cal"))?;
    let start = api::now_s() as u64 / 60 * 60_000;
    seed(api, &keys, &name, run, start)?;
    let manifest = json!({"version":1,"target":target,"scenario":"calendar","disposable":true,
        "branch":format!("{target}-{run}"),"source":source,"release":&source[..12],"run":run,
        "platform":api.base,"url":format!("{}/schedules",api.base),"event_start_ms":start,
        "label_prefix":format!("{}{run}-",fragment_core::levers::E2E_LABEL_PREFIX),"label_room":fragment_proto::label_room(&api.host_mark()),
        "fragments":{"calendar":api.site_url(&name,"")},"people":{"owner":{"id":owner}},
        "providers":{"calendar":"native","sign_in":"fake_workos","mail":"fake","code_storage":"fake","paid_calls":0}});
    let public = root.join("scenario.json");
    let private = dir.join("paths.json");
    save(&public, &manifest)?;
    let owner_paths = json!({"cli_home":home,"storage_state":dir.join("storage.json")});
    save(&private, &json!({"run":run,"cli_home":home,"storage_state":dir.join("storage.json"),"people":{"owner":owner_paths}}))?;
    let result = std::process::Command::new(driver)
        .env("FRAGMENT_SCENARIO", public)
        .env("FRAGMENT_SCENARIO_PATHS", private)
        .env_remove("FRAGMENT_SCENARIO_RECEIPT")
        .env_remove("CLOUDFLARE_API_TOKEN")
        .status()?;
    ensure!(result.success(), "scenario callback exited with {result}");
    Ok(())
}

// Serve a synthetic events.list response from a second, members-only
// fragment. This exercises importing a vendor response, not OAuth or sync.
fn team(s: &crate::Suite, api: &Api, dir: &Path, owner: &fragment_nip98::Keys, calendar: &str, start: u64) -> Result<Value> {
    use base64::Engine;
    let run = &s.run;
    let home = dir.join("viewer");
    pair(s, api, &home)?;
    let keys = s.cli_keys(&home).context("missing viewer key")?;
    let id = api.identity(&keys)?;
    let email = crate::cli_email(&fragment_core::npub::encode(keys.pubkey_hex()))?;
    let session = api.sign_in(&email)?;
    ensure!(api.who(&session)?["id"] == id && id != api.identity(owner)?, "wrong viewer identity");
    save(&dir.join("paired-viewer"), &json!({"owner":id,"email":email,"run":run}))?;
    save(&dir.join("viewer.json"), &storage(&api.base, &session)?)?;
    let day = start / 86_400_000;
    let date = |d: u64| {
        let (y, m, d) = fragment_core::cron::civil(d as i64);
        format!("{y:04}-{m:02}-{d:02}")
    };
    let feed = s.named(api, owner, "feed")?;
    let made = api.create_with(owner, json!({"name":feed,"template":"blank","visibility":"members","title":"Simulated provider"}))?;
    ensure!(made.status == 200, "creating provider returned {}", made.status);
    let response = json!({"kind":"calendar#events","items":[{
        "kind":"calendar#event","id":run,"summary":"Google Offsite","status":"confirmed",
        "start":{"date":date(day)},"end":{"date":date(day+1)}
    }]});
    let path = "site/calendar/v3/calendars/primary/events.json";
    let payload = base64::engine::general_purpose::STANDARD.encode(serde_json::to_vec(&response)?);
    let write = api.signed(
        owner,
        "POST",
        &format!("/api/f/{feed}/files"),
        Some(&json!({
            "key":format!("feed-{run}"),"files":[{"path":path,"base64":payload}],"message":"Seed a simulated Calendar list"
        })),
    )?;
    ensure!(write.status == 200, "writing provider returned {}", write.status);
    let deploy = api.signed(owner, "POST", &format!("/api/f/{feed}/deploy"), Some(&json!({})))?;
    ensure!(deploy.status == 200, "publishing provider returned {}", deploy.status);
    let read = api.signed(owner, "GET", &format!("/api/f/{feed}/file?path={}", api::url_enc(path)), None)?;
    ensure!(read.status == 200, "reading provider returned {}", read.status);
    let list: Value = serde_json::from_slice(&read.bytes)?;
    ensure!(list == response, "hosted feed mismatch");
    let item = &list["items"][0];
    let midnight = |value: &Value| -> Result<u64> {
        let d = [day, day + 1].into_iter().find(|d| value["date"] == date(*d)).context("unexpected feed date")?;
        Ok(d * 86_400_000)
    };
    let from = midnight(&item["start"])?;
    let to = midnight(&item["end"])?;
    let event = json!({"calendar":"personal","title":item["summary"],"allDay":true,"start":from,"end":to});
    let imported = api.op(owner, calendar, "add", &format!("import-{run}"), event.clone())?;
    ensure!(imported.status == 200, "import returned {}", imported.status);
    let query = |key: &str| api.op(&keys, calendar, "events", key, json!({"from":from,"to":to}));
    ensure!(matches!(query("before")?.status, 401 | 403 | 404), "unshared event visible");
    let grant = api.share(calendar, keys.pubkey_hex(), "viewer")?;
    ensure!(grant.status == 200, "granting viewer returned {}", grant.status);
    let shown = query("after")?;
    ensure!(
        shown.status == 200
            && shown.body["result"]["events"].as_array().is_some_and(|events| events
                .iter()
                .any(|e| e["title"] == item["summary"] && e["start"] == from && e["end"] == to && e["allDay"] == true)),
        "viewer cannot see imported event"
    );
    ensure!(api.op(&keys, calendar, "add", "denied", event)?.status == 403, "expected a read-only viewer");
    Ok(json!({"viewer":id,"feed":api.site_url(&feed,"calendar/v3/calendars/primary/events.json")}))
}

// Record a fresh identity before approving its key. A crash anywhere after
// approval can then be swept without trusting the consumer's CLI home.
fn seed_world(s: &crate::Suite, api: &Api, dir: &Path, roles: &[String], paid: u64) -> Result<()> {
    let run = &s.run;
    let mut paired = json!({});
    let mut people = json!({});
    for role in roles {
        let person = role_dir(dir, role)?;
        if role != "owner" {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(&person)?;
        }
        let home = person.join("cli");
        let pending = begin_pair(s, api, &home)?;
        ensure!(pending["pending"] == true && pending["url"] == format!("{}/cli", api.base), "expected a new CLI login");
        let email = crate::cli_email(pending["npub"].as_str().context("missing pending key")?)?;
        let (session, owner) = api.fresh_e2e_session(&email)?;
        paired[role] = json!({"owner":owner,"email":email,"run":run});
        save(&dir.join("paired-world"), &paired)?;
        crate::approve_code(api, &session, pending["code"].as_str().context("missing code")?)?;
        finish_pair(s, api, &home)?;
        let keys = s.cli_keys(&home).context("missing paired key")?;
        ensure!(api.identity(&keys)? == owner && api.who(&session)?["id"] == owner, "wrong identity for {role}");
        save(&person.join("storage.json"), &storage(&api.base, &session)?)?;
        people[role] = json!({"id":owner});
    }
    // Only the owner borrows, once, after every pairing succeeded. All
    // later sessions (including sweep and sync) leave this allowance alone.
    if paid > 0 {
        let email = paired["owner"]["email"].as_str().context("missing owner email")?;
        let (session, owner) = api.e2e_sign_in(email, paid)?;
        ensure!(paired["owner"]["owner"] == owner, "wrong paid identity");
        save(&dir.join("storage.json"), &storage(&api.base, &session)?)?;
    }
    save(&dir.join("facts.json"), &json!({
        "scenario":"world","run":run,"platform":api.base,"url":format!("{}/",api.base),
        "people":people,"fragments":{},"providers":{"sign_in":"test","paid_calls":paid}
    }))
}

fn world_action(s: &crate::Suite, api: &Api, dir: &Path, action: &str) -> Result<()> {
    ensure!(matches!(action, "check" | "open" | "capture"), "unknown world action");
    let facts: Value = serde_json::from_slice(&fs::read(dir.join("facts.json"))?)?;
    ensure!(facts["run"] == s.run && facts["platform"] == api.base && facts["scenario"] == "world", "wrong world");
    let paired: Value = serde_json::from_slice(&fs::read(dir.join("paired-world"))?)?;
    let role = std::env::var("FRAGMENT_SCENARIO_ROLE").unwrap_or_else(|_| "owner".into());
    let people = facts["people"].as_object().context("missing people")?;
    ensure!(people.contains_key(&role), "unknown role");
    for (name, person) in people {
        if action != "check" && name != &role {
            continue;
        }
        let home = role_dir(dir, name)?;
        let keys = s.cli_keys(&home.join("cli")).context("missing paired key")?;
        let owner = api.identity(&keys)?;
        let email = crate::cli_email(&fragment_core::npub::encode(keys.pubkey_hex()))?;
        let record = &paired[name];
        ensure!(person["id"] == owner && record["owner"] == owner && record["run"] == s.run && record["email"] == email, "wrong identity for {name}");
        let session = browser_session(api, &home, &email, &owner)?;
        if action != "check" {
            let path = world_target_path(&facts, &api.base, std::env::var("FRAGMENT_SCENARIO_PATH").ok().as_deref())?;
            return open(dir, &api.base, &session, &path, None, action == "capture");
        }
    }
    Ok(())
}

fn recover(api: &Api, dir: &Path, run: &str) -> Result<()> {
    let mut records = Vec::new();
    for (file, role) in [("paired", "owner"), ("paired-viewer", "viewer")] {
        let path = dir.join(file);
        if path.try_exists()? {
            records.push((role.to_owned(), serde_json::from_slice::<Value>(&fs::read(path)?)?, false));
        }
    }
    let path = dir.join("paired-world");
    if path.try_exists()? {
        let paired: Value = serde_json::from_slice(&fs::read(path)?)?;
        let people = paired.as_object().context("missing world pairings")?;
        ensure!(people.contains_key("owner"), "missing world owner");
        for (role, record) in people {
            check_role(role)?;
            records.push((role.clone(), record.clone(), true));
        }
    }
    // A completed seed must not silently lose a journal entry. A partial
    // seed has no facts yet and is recovered entirely from the journal.
    let facts = dir.join("facts.json");
    if facts.try_exists()? {
        let facts: Value = serde_json::from_slice(&fs::read(facts)?)?;
        ensure!(facts["run"] == run && facts["platform"] == api.base, "wrong run or platform");
        for (role, person) in facts["people"].as_object().context("missing people")? {
            ensure!(records.iter().any(|(r, p, _)| r == role && p["owner"] == person["id"]), "missing pairing for {role}");
        }
    }
    let mut sessions = Vec::new();
    for (role, record, exclusive) in &records {
        let email = record["email"].as_str().context("missing recorded email")?;
        ensure!(record["run"] == run && fragment_core::levers::valid_e2e_email(email), "wrong run or email for {role}");
        let (session, owner) = api.e2e_session(email)?;
        ensure!(record["owner"] == owner, "wrong owner for {role}");
        sessions.push((role, email, session, *exclusive));
    }
    let mut result = sweep::Swept::default();
    let scope = sweep::Scope::Run(run.to_owned());
    for (_, email, session, exclusive) in &sessions {
        sweep::sweep_session(api, &scope, email, session, api::now_ms(), *exclusive, &mut result);
    }
    for (role, _, session, exclusive) in sessions {
        let remaining = list_entries(api, &session)?;
        for (name, frag_role) in remaining {
            let label = fragment_proto::split_fragment_name(&name).map_or(name.as_str(), |(label, _)| label);
            ensure!(sweep::run_of(label) != Some(run), "run {run} still has fragments for {role}");
            ensure!(
                !exclusive || frag_role != "owner",
                "unexpected fragment {name} left for world role {role}. Remove it and retry cleanup"
            );
        }
    }
    ensure!(result.left.is_empty(), "cleanup incomplete for {run}, retry to finish it");
    Ok(())
}

fn browser_session(api: &Api, dir: &Path, email: &str, owner: &str) -> Result<String> {
    let state = dir.join("storage.json");
    let cached = fs::read(&state).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let session = match cached.as_ref().and_then(|v| v["cookies"][0]["value"].as_str()) {
        Some(value) if api.who(value)?["id"] == owner => value.to_owned(),
        _ => {
            let value = api.sign_in(email)?;
            ensure!(api.who(&value)?["id"] == owner, "browser and CLI identities differ");
            save(&state, &storage(&api.base, &value)?)?;
            value
        }
    };
    Ok(session)
}

pub fn run(args: &[String]) -> Result<()> {
    let [action, directory, run, release, rest @ ..] = args else {
        bail!("use cargo xtask scenario")
    };
    ensure!(sweep::is_run(run), "invalid run id");
    let dir = Path::new(directory);
    ensure!(
        dir.file_name().and_then(|s| s.to_str()) == Some(run) && fs::symlink_metadata(dir)?.is_dir() && dir.metadata()?.permissions().mode() & 0o077 == 0,
        "expected a private run directory"
    );
    let hosted = super::parse(rest)?.hosted.context("scenario requires a preview")?;
    ensure!(
        hosted.preview.branch != "preview" && (hosted.max_paid_calls == 0
            || (action == "seed-world" && hosted.max_paid_calls <= fragment_core::levers::E2E_PAID_CALLS_MAX)),
        "expected a dedicated preview and a valid scenario budget"
    );
    let secret = read_secret(hosted.secret_file.as_deref().context("missing test secret")?)?;
    let shared = api::Run::signing_in_by_levers(secret, hosted.max_paid_calls);
    let api = Api::hosted(&hosted.preview, &shared);
    let live = preflight(&api)?;
    // A rollout does not change the identity of a test person. Recovery
    // still requires the same deployment secret, run label and identity.
    ensure!(action == "sweep" || live == *release, "the preview release changed");
    let mut s = suite(None, vec![], &hosted, shared, crate::cli_binary()?, dir.to_owned());
    s.run.clone_from(run);
    if action == "sweep" {
        return recover(&api, dir, run);
    }
    if action == "seed-world" {
        let csv = std::env::var("FRAGMENT_SCENARIO_ROLES").context("missing world roles")?;
        return seed_world(&s, &api, dir, &roles(&csv)?, hosted.max_paid_calls);
    }
    if dir.join("paired-world").try_exists()? {
        return world_action(&s, &api, dir, action);
    }
    let home = dir.join("cli");
    if action == "seed" {
        pair(&s, &api, &home)?;
    }
    let record = dir.join("paired");
    let keys = s.cli_keys(&home).context("missing paired key")?;
    let email = crate::cli_email(&fragment_core::npub::encode(keys.pubkey_hex()))?;
    let owner = api.identity(&keys)?;
    let session = browser_session(&api, dir, &email, &owner)?;
    let name = s.named(&api, &keys, "cal")?;
    let start = if action == "seed" {
        ensure!(list(&api, &session)?.is_empty(), "new scenario identity already has data");
        let start = api::now_s() as u64 / 60 * 60_000;
        save(&record, &json!({"owner":owner, "email":email, "run":run, "start":start}))?;
        seed(&api, &keys, &name, run, start)?;
        start
    } else {
        let paired: Value = serde_json::from_slice(&fs::read(record)?)?;
        ensure!(paired["owner"] == owner && paired["run"] == *run, "the paired identity changed");
        paired["start"].as_u64().context("missing event start")?
    };
    let owned = list(&api, &session)?;
    ensure!(owned.contains(&name), "missing calendar for {run}");
    let mut fragments = json!({"calendar":api.site_url(&name,"")});
    let agent = s.named(&api, &keys, "agent")?;
    if action == "skill" {
        let package = std::env::var_os("FRAGMENT_SCENARIO_SKILL").context("missing skill directory")?;
        install(&api, &keys, &agent, owned.contains(&agent), Path::new(&package))?;
    }
    if action == "skill" || owned.contains(&agent) {
        fragments["agent"] = json!(api.site_url(&agent, ""));
    }
    match action.as_str() {
        "seed" | "check" | "skill" | "team" => (),
        "open" | "capture" => open(dir, &api.base, &session, "/schedules", Some(start), action == "capture")?,
        _ => bail!("unknown scenario action"),
    }
    let mut people = json!({"owner":{"id":owner}});
    if action == "team" {
        let fixture = team(&s, &api, dir, &keys, &name, start)?;
        people["viewer"] = json!({"id":fixture["viewer"]});
        fragments["feed"] = fixture["feed"].clone();
    }
    save(
        &dir.join("facts.json"),
        &json!({"run":run,"release":release,"platform":api.base,
        "url":format!("{}/schedules",api.base),"fragments":fragments,
        "event_start_ms":start,"people":people}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fragment_fakes::http::{Response, Server};
    use std::sync::{Arc, Mutex};

    const RUN: &str = "0123456789";

    fn scratch() -> Result<std::path::PathBuf> {
        let dir = fragment_devstack::repo_root().join("target/scenario-tests").join(fragment_devstack::random_hex(12));
        fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
        Ok(dir)
    }

    #[test]
    fn seven_fresh_people_are_journaled_before_approval_and_only_owner_borrows() -> Result<()> {
        let dir = scratch()?;
        let journal = dir.join("paired-world");
        let calls = Arc::new(Mutex::new(Vec::new()));
        let log = calls.clone();
        let server = Server::start(0, Arc::new(move |req| {
            let mut calls = log.lock().unwrap();
            let body = match req.path.as_str() {
                "/api/test/signin" => {
                    let data: Value = serde_json::from_slice(&req.body).unwrap();
                    let email = data["email"].as_str().unwrap().to_owned();
                    let paid = data["paidCalls"].as_u64();
                    let created = !calls.iter().any(|(e, _)| e == &email);
                    let id = calls.iter().position(|(e, _)| e == &email).unwrap_or(calls.len());
                    calls.push((email, paid));
                    json!({"session":format!("session{id}"), "identity":format!("person{id}"),"created":created,"paidCalls":paid.unwrap_or(0)})
                }
                "/cli" | "/cli/approve" => {
                    let entries: Value = serde_json::from_slice(&fs::read(&journal).unwrap()).unwrap();
                    assert_eq!(entries.as_object().unwrap().len(), calls.len());
                    json!({})
                }
                "/api/identities/me" => json!({"id":format!("person{}",calls.len()-1)}),
                _ => return Response::json(404, &json!({})),
            };
            Response::json(200, &body)
        }))?;
        let shared = api::Run::signing_in_by_levers("a".repeat(64), 13);
        let api = Api::new(server.port, "example.org", &shared);
        let args = "--hosted --zone dev.example --branch p5 --dry-run".split_whitespace().map(String::from).collect::<Vec<_>>();
        let hosted = super::super::parse(&args)?.hosted.unwrap();
        let cli = dir.join("test-cli");
        let mut script = String::from(r#"#!/bin/sh
set -eu
[ "$1" = --host ] || exit 0
mkdir -p "$HOME/.config/fragment"
case "$HOME" in
"#);
        let names = roles("a,b,c,d,e,f")?;
        for role in &names {
            let keys = fragment_nip98::Keys::generate();
            let pending = json!({"ok":true,"data":{"pending":true,"url":format!("{}/cli",api.base),"npub":fragment_core::npub::encode(keys.pubkey_hex()),"code":"123456"}});
            let config = json!({"secret_key":keys.secret_hex()});
            let suffix = if role == "owner" { format!("/{}/cli", dir.file_name().unwrap().to_string_lossy()) } else { format!("/roles/{role}/cli") };
            script.push_str(&format!("  *{suffix}) echo '{config}' > \"$HOME/.config/fragment/config.json\"; echo '{pending}';;\n"));
        }
        fs::write(&cli, format!("{script}esac\n"))?;
        fs::set_permissions(&cli, fs::Permissions::from_mode(0o700))?;
        let mut s = suite(None, vec![], &hosted, shared, cli, dir.clone());
        s.run = RUN.into();
        seed_world(&s, &api, &dir, &names, 13)?;
        let facts: Value = serde_json::from_slice(&fs::read(dir.join("facts.json"))?)?;
        assert_eq!(facts["people"].as_object().unwrap().len(), 7);
        assert_eq!(facts["providers"]["paid_calls"], 13);
        assert_eq!(api.paid_calls_left(), 0);
        assert!(!facts.to_string().contains("@e2e.test"));
        for role in names {
            let home = role_dir(&dir, &role)?;
            for (file, mode) in [(home.clone(), 0o700), (home.join("cli"), 0o700), (home.join("storage.json"), 0o600)] {
                assert_eq!(file.metadata()?.permissions().mode() & 0o777, mode);
            }
        }
        let owner = calls.lock().unwrap()[0].0.clone();
        assert!(api.fresh_e2e_session(&owner).is_err());
        let calls = calls.lock().unwrap();
        assert_eq!(calls.iter().filter(|(_, n)| n.is_some()).collect::<Vec<_>>(), [&(owner, Some(13))]);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn recovery_checks_each_owner_and_sleeps_even_an_empty_world() -> Result<()> {
        let dir = scratch()?;
        let events = Arc::new(Mutex::new(Vec::new()));
        let log = events.clone();
        let name = fragment_proto::fragment_name(&sweep::label(RUN, "demo"), [1, 2, 3]);
        let server = Server::start(0, Arc::new(move |req| {
            let session = req.header("cookie").unwrap_or_default().strip_prefix("fragment_session=").unwrap_or_default();
            let mut events = log.lock().unwrap();
            let body = match (req.method.as_str(), req.path.as_str()) {
                ("POST", "/api/test/signin") => {
                    let data: Value = serde_json::from_slice(&req.body).unwrap();
                    assert!(data.get("paidCalls").is_none());
                    let person = data["email"].as_str().unwrap().split('@').next().unwrap();
                    json!({"session":person,"identity":person})
                }
                ("GET", "/api/fragments") if session == "leak" && !events.contains(&"delete leak".to_owned()) =>
                    json!({"fragments":[{"name":"skills--mx3c","role":"owner"}]}),
                ("GET", "/api/fragments") if session == "other_run" =>
                    json!({"fragments":[{"name":"e2e-aaaaaaaaaa-other--abcd","role":"owner"}]}),
                ("GET", "/api/fragments") if session == "shared" => json!({"fragments":[{"name":"collab--abcd","role":"viewer"}]}),
                ("GET", "/api/fragments") if !matches!(session, "empty" | "leak") && !events.contains(&format!("delete {session}")) =>
                    json!({"fragments":[{"name":name,"role":"owner"}]}),
                ("GET", "/api/fragments") => json!({"fragments":[]}),
                ("DELETE", path) if path == format!("/api/f/{name}") || path == "/api/f/skills--mx3c" => {
                    events.push(format!("delete {session}"));
                    json!({})
                }
                ("GET", "/api/computers") => json!({"computers":[{"computer":"box","phase":"awake"}]}),
                ("POST", "/api/computers/box/sleep") => {
                    events.push(format!("sleep {session}"));
                    let phase = match session {
                        "stuck" => "awake",
                        "empty" => "sleeping",
                        _ => "asleep",
                    };
                    json!({"phase":phase})
                }
                _ => return Response::json(404, &json!({})),
            };
            Response::json(200, &body)
        }))?;
        let api = Api::new(server.port, "example.org", &api::Run::signing_in_by_levers("b".repeat(64), 0));
        let record = |person: &str| json!({"run":RUN,"email":format!("{person}@e2e.test"),"owner":person});
        // Interrupted during provisioning, with no complete manifest or CLI homes.
        let journal = dir.join("paired-world");
        save(&journal, &json!({"owner":record("alice"),"other":record("empty")}))?;
        assert!(recover(&api, &dir, "aaaaaaaaaa").is_err());
        let mut wrong = record("empty");
        wrong["owner"] = json!("someone-else");
        save(&journal, &json!({"owner":record("alice"),"other":wrong}))?;
        assert!(recover(&api, &dir, RUN).is_err());
        assert!(events.lock().unwrap().is_empty());
        save(&journal, &json!({"owner":record("alice"),"other":record("empty")}))?;
        save(&dir.join("paired"), &record("legacy"))?;
        save(&dir.join("paired-viewer"), &record("viewer"))?;
        recover(&api, &dir, RUN)?;
        let observed = events.lock().unwrap().clone();
        for person in ["alice", "legacy", "viewer"] {
            assert!(observed.contains(&format!("delete {person}")));
            assert!(observed.contains(&format!("sleep {person}")));
        }
        assert!(observed.contains(&"sleep empty".to_owned()));
        save(&journal, &json!({"owner":record("shared")}))?;
        recover(&api, &dir, RUN)?;
        save(&journal, &json!({"owner":record("leak")}))?;
        recover(&api, &dir, RUN)?;
        assert!(events.lock().unwrap().contains(&"delete leak".to_owned()));
        save(&journal, &json!({"owner":record("other_run")}))?;
        assert!(recover(&api, &dir, RUN).unwrap_err().to_string().contains("unexpected fragment"));
        save(&journal, &json!({"owner":record("stuck")}))?;
        assert!(recover(&api, &dir, RUN).unwrap_err().to_string().contains("cleanup incomplete"));
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn skill_changes_are_split_at_the_api_limits_before_writing() {
        use fragment_proto::limits::{API_FILES_WRITE_MAX_BYTES as MAX, FILE_WRITES_MAX as COUNT};
        let change = |n| (serde_json::json!({"path":"skill"}), n);
        let many = super::batches(vec![change(0); COUNT + 1]).unwrap();
        assert_eq!((many[0].len(), many[1].len()), (COUNT, 1));
        assert_eq!(super::batches(vec![change(MAX), change(1)]).unwrap().len(), 2);
        assert!(super::batches(vec![change(MAX + 1)]).is_err());
        assert!(super::batches(vec![]).unwrap().is_empty());
    }

    #[test]
    fn skill_packages_only_include_regular_files_under_one_skill() -> anyhow::Result<()> {
        use std::fs;
        let root = std::env::temp_dir().join(fragment_devstack::random_hex(12));
        let dir = root.join("one");
        fs::create_dir_all(dir.join("assets"))?;
        assert!(super::package(&dir).is_err());
        fs::write(dir.join("SKILL.md"), "skill")?;
        fs::write(dir.join(".env"), "excluded")?;
        fs::write(dir.join("assets/data"), [0, 255])?;
        let (prefix, files) = super::package(&dir)?;
        assert_eq!(prefix, "skills/one");
        assert_eq!(files.len(), 2);
        assert_eq!(files["skills/one/assets/data"], [0, 255]);
        std::os::unix::fs::symlink(dir.join(".env"), dir.join("outside"))?;
        assert!(super::package(&dir).is_err());
        fs::remove_dir_all(root)?;
        Ok(())
    }
    #[test]
    fn world_target_path_resolves_explicit_and_receipt_landing_paths() -> Result<()> {
        let base = "https://sc-abc.example.org";
        let facts_cli = json!({"url": format!("{base}/cli")});
        let facts_apps = json!({"url": format!("{base}/apps")});
        assert_eq!(world_target_path(&facts_cli, base, None)?, "/cli");
        assert_eq!(world_target_path(&facts_apps, base, None)?, "/apps");
        assert_eq!(world_target_path(&facts_apps, base, Some("/cli"))?, "/cli");
        assert_eq!(world_target_path(&facts_cli, base, Some("/apps"))?, "/apps");
        for bad in ["https://elsewhere.invalid/cli", "http://sc-abc.example.org/cli", ""] {
            assert!(world_target_path(&json!({"url": bad}), base, None).is_err(), "{bad:?}");
        }
        for bad_override in ["", "cli", "//elsewhere.invalid/cli", "/\\evil"] {
            assert!(world_target_path(&facts_apps, base, Some(bad_override)).is_err(), "{bad_override:?}");
        }
        let expr = world_ready_expr(base)?;
        assert!(expr.contains("still-loading") && expr.contains("/auth/") && expr.contains("Not signed in"));
        Ok(())
    }

    #[test]
    #[ignore = "needs Chrome"]
    fn world_capture_handles_shell_standalone_receipt_and_rejects_unauth() -> Result<()> {
        let dir = scratch()?;
        let server = Server::start(0, Arc::new(move |req| {
            let signed_in = req.header("cookie").is_some_and(|c| c.contains("fragment_session=good-session"));
            let html = |status: u16, body: &str| Response::bytes(status, "text/html; charset=utf-8", body.as_bytes().to_vec());
            match req.path.as_str() {
                "/apps" if signed_in => html(
                    200,
                    r#"<!doctype html><html><head><title>Finite.Computer</title></head><body>
                    <p id="still-loading">Still loading...</p>
                    <div id="layout" hidden><main>Apps directory</main></div>
                    <script>setTimeout(() => { document.getElementById('still-loading').remove(); document.getElementById('layout').hidden = false; }, 60);</script>
                    </body></html>"#,
                ),
                "/apps" => html(
                    200,
                    r#"<!doctype html><html><head><title>Finite.Computer</title></head><body>
                    <div id="first-run"><div id="first-run-card"><a href="/auth/login">Sign in</a></div></div>
                    </body></html>"#,
                ),
                "/apps-stuck" => html(
                    200,
                    r#"<!doctype html><html><head><title>Finite.Computer</title></head><body>
                    <p id="still-loading">Still loading...</p>
                    <div id="layout" hidden><main>Apps directory</main></div>
                    </body></html>"#,
                ),
                "/cli" if signed_in => {
                    let mut resp = html(
                        200,
                        r#"<!doctype html><html lang="en"><head><meta charset="utf-8"><title>Add a fragment CLI</title></head>
                        <body><main><h1>Add a fragment CLI</h1><form method="post" action="/cli"><input name="code"><button>Continue</button></form></main></body></html>"#,
                    );
                    resp.headers.push(("content-security-policy".into(), "default-src 'none'; style-src 'self'; form-action 'self'".into()));
                    resp
                }
                "/cli" => Response {
                    status: 302,
                    headers: vec![("location".into(), "/auth/login?return=%2Fcli".into())],
                    body: vec![],
                    unanswered: false,
                    upgrade: None,
                },
                "/auth/login" => html(200, r#"<!doctype html><html><head><title>Sign in</title></head><body><main>Sign in required</main></body></html>"#),
                "/not-signed-in" => html(400, r#"<!doctype html><html><head><title>Not signed in</title></head><body><main>This page is out of date.</main></body></html>"#),
                _ => html(404, "not found"),
            }
        }))?;
        let base = format!("http://127.0.0.1:{}", server.port);
        let facts_cli = json!({"url": format!("{base}/cli")});
        let facts_apps = json!({"url": format!("{base}/apps")});

        let mut browser = browser::Browser::launch_mode(&dir, &[], None, true)?.context("browser unavailable")?;
        let capture_file = dir.join("capture.png");

        // Shell page (/apps) via explicit path and receipt landing_path.
        for path in [world_target_path(&facts_apps, &base, Some("/apps"))?, world_target_path(&facts_apps, &base, None)?] {
            let _ = fs::remove_file(&capture_file);
            open_in(&mut browser, &dir, &base, "good-session", &path, None, true, Duration::from_secs(5))?;
            assert!(fs::metadata(&capture_file)?.len() > 0, "expected PNG for {path}");
        }

        // Standalone page (/cli) via explicit path and receipt landing_path.
        for path in [world_target_path(&facts_apps, &base, Some("/cli"))?, world_target_path(&facts_cli, &base, None)?] {
            let _ = fs::remove_file(&capture_file);
            open_in(&mut browser, &dir, &base, "good-session", &path, None, true, Duration::from_secs(5))?;
            assert!(fs::metadata(&capture_file)?.len() > 0, "expected PNG for {path}");
        }

        // Unauthenticated /cli redirect, signed-out shell, stuck shell, and not-signed-in sheet fail closed.
        let short = Duration::from_millis(700);
        for (session, path) in [
            ("bad-session", "/cli"),
            ("bad-session", "/apps"),
            ("good-session", "/apps-stuck"),
            ("good-session", "/not-signed-in"),
        ] {
            let _ = fs::remove_file(&capture_file);
            assert!(
                open_in(&mut browser, &dir, &base, session, path, None, true, short).is_err(),
                "expected capture failure for {path} ({session})"
            );
            assert!(!capture_file.exists(), "must not write capture.png on failed {path}");
        }

        drop(browser);
        fs::remove_dir_all(dir)?;
        Ok(())
    }

    #[test]
    fn storage_is_for_one_host_only() {
        let v = super::storage("https://sc-abc.example.org", "test-session").unwrap();
        let cookie = &v["cookies"][0];
        assert_eq!(cookie["name"], "__Host-fragment_session");
        assert_eq!(cookie["domain"], "sc-abc.example.org");
        assert_eq!(cookie["secure"], true);
        assert_eq!(cookie["httpOnly"], true);
        assert!(cookie.get("url").is_none());
        assert!(super::storage("http://example.org", "test-session").is_err());
    }
}
