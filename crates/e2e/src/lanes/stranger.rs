//! The stranger client (clients/desktop-blood): a desktop client written in
//! Blood that learns the wire only from its published description
//! (docs/wire/openapi.json), as someone who never read this repo would. Its
//! run is the benchmark of whether every route and type it needs is written
//! down: built with the pinned Blood (devstack::blood), it says what the
//! description lacks (`stranger gaps`), then signs in with a key of its own
//! and says who it is, then discovers, describes (what live runs too),
//! lists and reads the files of, calls, watches and reads a todo.

use std::fs;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use fragment_devstack as devstack;
use fragment_nip98::Keys;
use serde_json::{json, Value};

use crate::api::Api;
use crate::Suite;

const SECTION: &str = "stranger";
/// A cold fetch of Blood's packages and a cold build take about 10 s here.
const BUILD_LIMIT: Duration = Duration::from_secs(600);
/// The client waits at most 15 s on each frame and 60 s on each request.
const RUN_LIMIT: Duration = Duration::from_secs(300);

/// A program's end: how it exited and what it said.
struct Ran {
    what: String,
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

impl Ran {
    fn ok(&self) -> bool {
        self.code == Some(0)
    }
}

impl std::fmt::Display for Ran {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let tail = |s: &str| s.lines().rev().take(40).collect::<Vec<_>>().into_iter().rev().collect::<Vec<_>>().join("\n");
        write!(f, "{} exited {:?}\n--- stdout\n{}\n--- stderr\n{}", self.what, self.code, tail(&self.stdout), tail(&self.stderr))
    }
}

/// Runs `cmd` to its end, within `limit` (killed past it), its output in
/// `dir` as `<label>.out` and `<label>.err`.
fn bounded(mut cmd: Command, dir: &Path, label: &str, limit: Duration) -> Result<Ran> {
    let (out, err) = (dir.join(format!("{label}.out")), dir.join(format!("{label}.err")));
    cmd.stdin(Stdio::null()).stdout(fs::File::create(&out)?).stderr(fs::File::create(&err)?);
    let mut child = cmd.spawn().with_context(|| format!("start {label}"))?;
    let t0 = Instant::now();
    // bounded: `limit`
    let code = loop {
        if let Some(status) = child.try_wait()? {
            break status.code();
        }
        if t0.elapsed() > limit {
            let _ = child.kill();
            let _ = child.wait();
            break None;
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    Ok(Ran { what: label.to_string(), code, stdout: fs::read_to_string(&out).unwrap_or_default(), stderr: fs::read_to_string(&err).unwrap_or_default() })
}

pub fn stranger(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section(SECTION, &[]) {
        return Ok(());
    }
    let root = devstack::repo_root();
    let client = root.join("clients/desktop-blood");
    let wire = root.join("docs/wire/openapi.json");
    let tools = root.join(devstack::TOOLS_DIR);
    let pin = devstack::blood::tarball_for(std::env::consts::OS, std::env::consts::ARCH).map(|t| tools.join(t.dir_name()));
    if let Some(home) = pin.filter(|h| h.is_dir()) {
        eprintln!("stranger: Blood {} already in {}: nothing fetched", devstack::blood::BLOOD_VERSION, home.display());
    }
    let blood = devstack::blood::locate(&tools)?;
    let state = devstack::blood::state_home(&root)?;
    let dir = s.dir(SECTION);
    let bin = dir.join("stranger");
    let blood_in = |args: &[&str]| {
        let mut c = blood.command(&state, &root);
        c.current_dir(&client).args(args);
        c
    };

    // what the fetch added to Blood's package cache, said in the run's log:
    // none when a cache (CI's) held them all, and nothing was fetched
    let cached = || fs::read_dir(state.join("pkgs")).map(|d| d.filter_map(|e| e.ok().map(|e| e.file_name())).collect::<std::collections::BTreeSet<_>>()).unwrap_or_default();
    let before = cached();
    let fetched = bounded(blood_in(&["pkg", "fetch"]), &dir, "pkg-fetch", BUILD_LIMIT)?;
    let added = cached().difference(&before).count();
    eprintln!("stranger: Blood {}'s packages: {added} entries fetched into {}, {} already there", devstack::blood::BLOOD_VERSION, state.join("pkgs").display(), before.len());
    s.ok("the client's packages are fetched as its lock pins them", fetched.ok(), &fetched);
    let tested = bounded(blood_in(&["--frozen", "test"]), &dir, "test", BUILD_LIMIT)?;
    s.ok("its own tests pass: BIP-340's vectors, a NIP-98 event, the wire's lookups", tested.ok(), &tested);
    // the window (app/) draws what the core answers: it must keep up with it
    let checked = bounded(blood_in(&["--frozen", "check"]), &dir, "check", BUILD_LIMIT)?;
    s.ok("its desktop window checks against its core", checked.ok(), &checked);
    let built = bounded(blood_in(&["--frozen", "build", "stranger.main", "-o", &bin.to_string_lossy()]), &dir, "build", BUILD_LIMIT)?;
    s.ok("it builds with the pinned Blood", built.ok() && bin.is_file(), &built);
    if !bin.is_file() {
        return Ok(());
    }
    let stranger = |args: &[&str]| {
        let mut c = Command::new(&bin);
        c.args(args);
        c
    };
    let wire_arg = wire.to_string_lossy().to_string();

    // Its needs, each checked against the description; the list is the benchmark.
    let gaps = bounded(stranger(&["gaps", "--wire", &wire_arg]), &dir, "gaps", RUN_LIMIT)?;
    s.ok("the published wire names every route and field the client needs (no gaps)", gaps.ok() && gaps.stdout.trim().is_empty(), &gaps);

    // A key of its own, added by a person as the CLI's is: its code, typed.
    let keys = Keys::generate();
    let key_file = dir.join("key");
    fs::write(&key_file, keys.secret_hex())?;
    let key_arg = key_file.to_string_lossy().to_string();
    let signed = ["--host", api.base.as_str(), "--key", key_arg.as_str(), "--wire", wire_arg.as_str()];
    let begun = bounded(stranger(&[&["begin"][..], &signed[..]].concat()), &dir, "begin", RUN_LIMIT)?;
    let code = serde_json::from_str::<Value>(begun.stdout.trim()).ok().and_then(|v| v["code"].as_str().map(str::to_string));
    s.ok("it asks for a code, signed by its own key", begun.ok() && code.is_some(), &begun);
    let Some(code) = code else { return Ok(()) };
    let session = api.sign_in(&Api::email_of(&keys))?;
    let typed = api.type_code(&session, &code)?;
    let added = api.add_code(&session, &code)?;
    s.ok("a person adds its key by that code", typed.status == 200 && added.status == 200, &added);

    // Discover, publish, describe, watch around a call, read, call again.
    let name = s.named(api, &keys, "stranger")?;
    let words = format!("bread from a stranger {}", &keys.pubkey_hex()[..8]);
    let ran = bounded(stranger(&[&["run"][..], &signed[..], &["--name", &name, "--text", &words][..]].concat()), &dir, "run", RUN_LIMIT)?;
    let summary = ran.stdout.lines().last().and_then(|l| serde_json::from_str::<Value>(l).ok()).unwrap_or(Value::Null);
    s.ok(
        "it discovers its fragments, makes a todo, describes it, calls add, watches the change live and reads it back",
        ran.ok() && summary["fragment"] == json!(name) && summary["called"] == "add" && summary["changed"] == "add" && summary["replayed"] == true,
        &ran,
    );

    // Who it said it is, and the files it read, as the platform tells anyone holding its key.
    let me = api.signed(&keys, "GET", "/api/identities/me", None)?;
    let own = json!(fragment_core::npub::encode(keys.pubkey_hex()));
    s.ok(
        "it says who it signs as, the identity its key was added to and not the key's own npub",
        me.status == 200 && summary["identity"] == me.body["id"] && summary["identity"] != own,
        &ran,
    );
    let files = api.signed(&keys, "GET", &format!("/api/f/{name}/files"), None)?;
    let listed = files.body["files"].as_array().map_or(0, Vec::len);
    s.ok(
        "it lists the todo's files and reads its fragment.json whole, naming the todo",
        files.status == 200 && listed > 0 && summary["files"] == json!(listed) && summary["fileRead"] == "fragment.json",
        &ran,
    );
    let status = api.status(&keys, &name)?;
    s.ok(
        "it reads the todo's list by the name its declared output gives, as status publishes it",
        summary["answers"] == "todos" && status.body["code"]["operations"]["list"]["output"]["required"] == json!(["todos"]),
        &ran,
    );
    s.ok(
        "it reads what live runs, typed (`fragments.manifestLive`), as status describes it, its code from the commit status names",
        summary["live"].as_str().is_some_and(|sha| !sha.is_empty()) && summary["live"] == status.body["code"]["sha"],
        &ran,
    );

    // What it did, seen from outside it.
    let read = api.signed(&keys, "POST", &format!("/api/f/{name}/reads/list"), Some(&json!({ "id": "e2e", "input": {} })))?;
    s.ok("the item it added is the todo's, as anyone reads it", read.status == 200 && read.body["result"].to_string().contains(&words), &read);
    Ok(())
}
