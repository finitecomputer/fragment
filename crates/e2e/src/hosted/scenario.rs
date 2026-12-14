//! The hosted half of xtask scenario. Use the same sign-in, key pairing,
//! browser and run-scoped sweep as an e2e. This is not a scored test lane.
use super::{api, browser, preflight, read_secret, suite, sweep, Api};
use anyhow::{bail, ensure, Context, Result};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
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

fn list(api: &Api, session: &str) -> Result<Vec<String>> {
    let reply = sweep::shell(api, session, "GET", "/api/fragments")?;
    ensure!(reply.status == 200, "listing the scenario's fragments returned {}", reply.status);
    reply.body["fragments"]
        .as_array()
        .context("expected fragments")?
        .iter()
        .map(|f| f["name"].as_str().map(String::from).context("a fragment name"))
        .collect()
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

fn open(dir: &Path, base: &str, session: &str, start: u64, capture: bool) -> Result<()> {
    ensure!(std::env::var_os("CHROME_BIN").is_some(), "set CHROME_BIN to your isolated browser launcher");
    let mut browser = browser::Browser::launch_mode(dir, &[], None, capture)?.context("browser unavailable")?;
    browser.set_cookie(&format!("{base}/"), "fragment_session", session)?;
    let page = browser.open(&format!("{base}/schedules"))?;
    if capture {
        browser.viewport(&page, 1280, 900, false)?;
    }
    // A fresh profile starts on today's week. Reopen the fixture's week
    // even after Sunday night, without changing the browser clock.
    ensure!(
        browser.until(&page, "!!document.querySelector('.schedules-cal-controls')", Duration::from_secs(30)),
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
    browser.eval(&page, &navigate)?;
    let visible =
        r#"location.pathname === '/schedules' && [...document.querySelectorAll('.schedules-ev-block')].some(e => e.offsetWidth && e.textContent.includes('Design review'))"#;
    if capture {
        ensure!(browser.until(&page, visible, Duration::from_secs(30)), "Design review missing from the calendar");
        browser.screenshot(&page, &dir.join("calendar.png"))?;
    } else {
        eprintln!("Signed-in browser open. Press Enter here to close it.");
        std::io::stdin().read_line(&mut String::new())?;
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
/// Recovery uses only this directory's paired key, never a checkout's
/// last-run pointer or a deployment-wide list of people.
fn pair(s: &crate::Suite, api: &Api, home: &Path) -> Result<()> {
    fs::create_dir(home)?;
    // Pass an explicit host so the exported CLI home remembers the
    // preview even when a consumer has no FRAGMENT_HOST environment.
    let pending = s.cli_json(api, home, &["--host", &api.base, "login", "--no-wait", "--json"])?;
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
        "fragments":{"calendar":api.site_url(&name,"")},"people":{"owner":{"id":owner}},
        "providers":{"calendar":"native","sign_in":"fake_workos","mail":"fake","code_storage":"fake","paid_calls":0}});
    let public = root.join("scenario.json");
    let private = dir.join("paths.json");
    save(&public, &manifest)?;
    save(&private, &json!({"run":run,"cli_home":home,"storage_state":dir.join("storage.json")}))?;
    let result = std::process::Command::new(driver)
        .env("FRAGMENT_SCENARIO", public)
        .env("FRAGMENT_SCENARIO_PATHS", private)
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
        hosted.max_paid_calls == 0 && hosted.preview.branch != "preview",
        "expected a dedicated preview without paid calls"
    );
    let secret = read_secret(hosted.secret_file.as_deref().context("missing test secret")?)?;
    let shared = api::Run::signing_in_by_levers(secret, 0);
    let api = Api::hosted(&hosted.preview, &shared);
    let live = preflight(&api)?;
    // A rollout does not change the identity of a test person. Recovery
    // still requires the same deployment secret, run label and paired key.
    ensure!(action == "sweep" || live == *release, "the preview release changed");
    let mut s = suite(None, vec![], &hosted, shared, crate::cli_binary()?, dir.to_owned());
    s.run.clone_from(run);
    let home = dir.join("cli");
    if action == "seed" {
        pair(&s, &api, &home)?;
    }
    // The consumer can replace its CLI key. Sweep the original person even
    // then, and only after authenticating them against the original id.
    let record = dir.join("paired");
    if action == "sweep" {
        if !record.try_exists()? {
            return Ok(()); // no fragment is created before this record
        }
        let mut emails = Vec::new();
        let mut sessions = Vec::new();
        for path in [record, dir.join("paired-viewer")] {
            if !path.try_exists()? {
                continue;
            }
            let paired: Value = serde_json::from_slice(&fs::read(path)?)?;
            let email = paired["email"].as_str().context("missing recorded email")?.to_owned();
            let (session, owner) = api.e2e_session(&email)?;
            ensure!(paired["owner"] == owner && paired["run"] == *run, "wrong owner or run");
            emails.push(email);
            sessions.push(session);
        }
        let result = sweep::sweep_on(&api, &sweep::Scope::Run(run.clone()), sweep::Who::These(&emails), api::now_ms());
        ensure!(result.left.is_empty(), "cleanup incomplete for {run}, retry to finish it");
        for session in sessions {
            let remaining = list(&api, &session)?;
            ensure!(!remaining.iter().any(|name| sweep::run_of(name) == Some(run)), "run {run} still has fragments");
        }
        return Ok(());
    }
    let keys = s.cli_keys(&home).context("missing paired key")?;
    let email = crate::cli_email(&fragment_core::npub::encode(keys.pubkey_hex()))?;
    let owner = api.identity(&keys)?;
    let state = dir.join("storage.json");
    let cached = fs::read(&state).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let session = match cached.as_ref().and_then(|v| v["cookies"][0]["value"].as_str()) {
        Some(value) if api.who(value)?["id"] == owner => value.to_owned(),
        _ => {
            let value = api.sign_in(&email)?;
            ensure!(api.who(&value)?["id"] == owner, "browser and CLI identities differ");
            save(&state, &storage(&api.base, &value)?)?;
            value
        }
    };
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
        "open" | "capture" => open(dir, &api.base, &session, start, action == "capture")?,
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
