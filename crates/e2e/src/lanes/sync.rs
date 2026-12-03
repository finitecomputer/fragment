//! Folder sync through the real CLI against the cell and code.storage:
//! an exit code as a script reads it, continuous sync with the change
//! feed, a viewer's read-only sync, and the event log's tail. What one pass does (conflicts, a
//! commit whose answer is lost, modes, verify, the mirror source, what
//! syncs, the mass-deletion guard) is host-tested in cli/src/sync/
//! against the same code.storage fake, and large files are the `blobs`
//! section's.

use std::path::Path;
use std::process::Stdio;
use std::time::Duration;

use anyhow::{Context, Result};
use fragment_core::npub;
use serde_json::{json, Value};

use crate::api::Api;
use crate::Suite;

fn code(out: &std::process::Output) -> i32 {
    out.status.code().unwrap_or(-1)
}

pub fn folder_sync(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section("sync", &[crate::Need::Fakes, crate::Need::Levers]) {
        return Ok(());
    }
    let home = s.dir("sync-home");
    s.login(api, &home);
    let keys = s.cli_keys(&home).context("the CLI logged in")?;
    let create = |s: &Suite, base: &str| -> Result<(String, Value)> {
        let c = s.cli_json(api, &home, &["create", &s.name(base), "--show-tokens", "--json"])?;
        s.owned(&c, &keys);
        Ok((c["name"].as_str().unwrap_or("").to_string(), c))
    };
    let dir_of = |p: &Path| p.to_str().expect("utf-8 path").to_string();

    // a both-sides change exits 3 through the process, as a script reads
    // it (cli/src/sync/ has the rest of a conflict, and each exit code)
    let (name, c) = create(s, "sync-conflict")?;
    let dir = s.dir("sync-conflict");
    std::fs::write(dir.join("doc.md"), "base")?;
    s.cli(api, &home, &["sync", &name, "--dir", &dir_of(&dir)]);
    s.commit(&c, &[("doc.md", Some(b"theirs"))]);
    std::fs::write(dir.join("doc.md"), "ours")?;
    let out = s.cli(api, &home, &["sync", &name, "--dir", &dir_of(&dir)]);
    s.ok("a both-sides change exits 3", code(&out) == 3, String::from_utf8_lossy(&out.stdout));

    // a folder pulled, then several files changed and one deleted (as an
    // rsync from a newer template does), pushes as one commit: the pack
    // streamed a chunk for the delete, which code.storage refuses
    let (name, c) = create(s, "sync-delete")?;
    let repo = c["repo"].as_str().unwrap_or("").to_string();
    let files = ["a.md", "b.md", "c.md"];
    s.commit(&c, &[("a.md", Some(b"a")), ("b.md", Some(b"b")), ("c.md", Some(b"c")), ("gone.md", Some(b"gone"))]);
    let dir = s.dir("sync-delete");
    s.cli(api, &home, &["sync", &name, "--dir", &dir_of(&dir), "--mode", "pull"]);
    for f in files {
        std::fs::write(dir.join(f), format!("new {f}"))?;
    }
    std::fs::remove_file(dir.join("gone.md"))?;
    let packs = s.mark(&repo);
    let out = s.cli(api, &home, &["sync", &name, "--dir", &dir_of(&dir), "--mode", "push"]);
    let at = |f: &str| s.file_at(&repo, "main", f);
    let landed = files.iter().all(|f| at(f) == Some(format!("new {f}").into_bytes())) && at("gone.md").is_none();
    let one = s.commits_since(&repo, &packs) == 1;
    s.ok("a push of three changed files and one deletion lands as one commit", code(&out) == 0 && landed && one, String::from_utf8_lossy(&out.stderr));

    // a viewer syncs read-only (its token only reads): its mirror pulls,
    // sends nothing and keeps its edits, named, exiting 5; its push is an
    // editor's, refused in the host's words
    let (name, c) = create(s, "sync-viewer")?;
    let repo = c["repo"].as_str().unwrap_or("").to_string();
    s.commit(&c, &[("doc.md", Some(b"theirs"))]);
    let reader = s.dir("sync-viewer-home");
    s.login(api, &reader);
    let reader_keys = s.cli_keys(&reader).context("the viewer's CLI logged in")?;
    let r = api.share(&name, &npub::encode(reader_keys.pubkey_hex()), "viewer")?;
    anyhow::ensure!(r.status == 200, "adding the CLI's viewer: {r}");
    let dir = s.dir("sync-viewer");
    let pulled = s.cli(api, &reader, &["sync", &name, "--dir", &dir_of(&dir)]);
    let packs = s.mark(&repo);
    std::fs::write(dir.join("doc.md"), "mine")?;
    std::fs::write(dir.join("new.md"), "new")?;
    let held = s.cli(api, &reader, &["sync", &name, "--dir", &dir_of(&dir)]);
    let pushed = s.cli(api, &reader, &["sync", &name, "--dir", &dir_of(&dir), "--mode", "push"]);
    let said = String::from_utf8_lossy(&held.stdout).to_string();
    let refused = String::from_utf8_lossy(&pushed.stderr).to_string();
    s.ok(
        "a viewer's mirror pulls, sends nothing and keeps its edits, listed as not sent (exit 5); its push is refused as an editor's",
        code(&pulled) == 0
            && code(&held) == 5
            && said.contains("NOT SENT (2)")
            && std::fs::read_to_string(dir.join("doc.md")).is_ok_and(|t| t == "mine")
            && dir.join("new.md").is_file()
            && s.file_at(&repo, "main", "doc.md").as_deref() == Some(&b"theirs"[..])
            && s.commits_since(&repo, &packs) == 0
            && code(&pushed) != 0
            && refused.contains("editor"),
        json!({ "pulled": String::from_utf8_lossy(&pulled.stderr), "held": said, "pushed": refused }),
    );

    // continuous: the change feed pulls a remote write; a local edit pushes
    let (name, c) = create(s, "sync-watch")?;
    let dir = s.dir("sync-watch");
    std::fs::write(dir.join("seed.md"), "seed")?;
    s.cli(api, &home, &["sync", &name, "--dir", &dir_of(&dir)]);
    // a file the watcher's first pass pushes, and logs: after that line a
    // remote write reaches the folder only by the change feed (nothing
    // changes locally, and the next sweep is a minute away)
    std::fs::write(dir.join("first.md"), "first")?;
    let log_path = s.scratch.join(format!("sync-watch-{name}.log"));
    let log = std::fs::File::create(&log_path)?;
    let mut child = s.bare_cli()
        .args(["sync", &name, "--dir", &dir_of(&dir), "--watch"])
        .env("HOME", &home)
        .env("FRAGMENT_HOST", &api.base)
        .stdin(Stdio::null())
        .stdout(log.try_clone()?)
        .stderr(log)
        .spawn()?;
    let first_pass = s.eventually(Duration::from_secs(15), || std::fs::read_to_string(&log_path).is_ok_and(|t| t.contains("pushed 1")));
    s.commit(&c, &[("remote.md", Some(b"from the server"))]);
    let pulled = s.eventually(Duration::from_secs(15), || std::fs::read_to_string(dir.join("remote.md")).is_ok_and(|t| t == "from the server"));
    s.ok("continuous sync pulls a remote write within seconds", first_pass && pulled, std::fs::read_to_string(&log_path).unwrap_or_default());
    std::fs::write(dir.join("local.md"), "from the client")?;
    let repo = c["repo"].as_str().unwrap_or("").to_string();
    let pushed = s.eventually(Duration::from_secs(15), || s.file_at(&repo, "main", "local.md").as_deref() == Some(&b"from the client"[..]));
    s.ok("continuous sync pushes a local edit", pushed, "");
    // a save is one pass by the watcher (one head read, one listing, one
    // commit), and the feed's echo of its commit starts none: two saves,
    // each waited for, so the first's echo has come before the second
    let counted = s.store_levers();
    if counted {
        s.fake.take_requests("");
    }
    let mut saved = true;
    for (file, text) in [("second.md", "two"), ("third.md", "three")] {
        std::fs::write(dir.join(file), text)?;
        saved &= s.eventually(Duration::from_secs(15), || s.file_at(&repo, "main", file).as_deref() == Some(text.as_bytes()));
    }
    const TWO_PASSES: &str = "two saves are two passes of one head read, one listing, and one commit each";
    if counted {
        let asked = s.fake.take_requests("editor:");
        let expected: std::collections::BTreeMap<String, u32> = [("GET branch", 2), ("GET files/metadata", 2), ("POST commit-pack", 2)].iter().map(|(r, n)| (r.to_string(), *n)).collect();
        s.ok(TWO_PASSES, saved && asked == expected, format!("{asked:?}"));
    } else {
        s.ok("(two saves, each pushed by the watcher)", saved, "");
        s.skip_lever(TWO_PASSES, "request counts");
    }
    let err = s.scratch.join(format!("sync-watch-second-{name}.log"));
    let mut second = s.bare_cli()
        .args(["sync", &name, "--dir", &dir_of(&dir), "--watch"])
        .env("HOME", &home)
        .env("FRAGMENT_HOST", &api.base)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(std::fs::File::create(&err)?)
        .spawn()?;
    // a watcher that is not refused runs forever: give it ten seconds
    let exited = s.eventually(Duration::from_secs(10), || second.try_wait().ok().flatten().is_some());
    if !exited {
        let _ = second.kill();
    }
    let status = second.wait()?;
    let stderr = std::fs::read_to_string(&err).unwrap_or_default();
    s.ok("a second watcher on the folder is refused", exited && !status.success() && stderr.contains("another fragment sync"), &stderr);
    let _ = child.kill();
    let _ = child.wait();

    // the log a failed sync points to: `fragment events --tail` shows the
    // newest events once the log outgrows a page (it showed the oldest
    // page's last few)
    let (name, _) = create(s, "sync-events")?;
    let keys = s.cli_keys(&home).expect("the CLI logged in");
    let page = fragment_proto::limits::EVENTS_PAGE;
    let rotations = page + 100;
    let mut refused = 0;
    for _ in 0..rotations {
        let r = api.signed(&keys, "POST", &format!("/api/f/{name}/rotate"), Some(&json!({ "scopes": ["inbox"] })))?;
        refused += usize::from(r.status != 200);
    }
    let channels = api.signed(&keys, "GET", &format!("/api/f/{name}/channels"), None)?;
    let newest = channels.body["channels"].as_array().and_then(|a| a.iter().find(|c| c["name"] == "events")).and_then(|c| c["seq"].as_i64()).unwrap_or(0);
    let tail = s.cli_json(api, &home, &["events", &name, "--tail", "5", "--json"])?;
    let ids: Vec<i64> = tail["events"].as_array().into_iter().flatten().filter_map(|e| e["id"].as_i64()).collect();
    s.ok(
        &format!("with {} events, --tail 5 shows the newest five, oldest first", rotations + 1),
        refused == 0 && newest > page as i64 && ids == (newest - 4..=newest).collect::<Vec<_>>(),
        json!({ "refused": refused, "newest": newest, "ids": ids }),
    );
    let bad: Vec<u16> = ["tail=0".to_string(), format!("tail={}", page + 1), "tail=x".into(), "tail=5&since=3".into()]
        .iter()
        .map(|q| api.signed(&keys, "GET", &format!("/api/f/{name}/events?{q}"), None).map(|r| r.status).unwrap_or(0))
        .collect();
    s.ok("a tail outside 1-500, or beside since, is refused", bad == [400, 400, 400, 400], json!(bad));
    quiet_poll(s, api)
}

/// The poll backstop (`FRAGMENT_POLL_INTERVAL_S`, cell/src/config.rs): a fragment
/// whose pins may lag its repo (a storage token was minted for it in the
/// last day) is polled every interval, so an editor's push through
/// code.storage syncs within it; one nothing touches is never polled, its
/// daily pass included, and a refresh leaves it so.
fn quiet_poll(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let name = s.named(api, &owner, "quiet")?;
    let c = s.create(api, &owner, &name)?;
    let repo = c["repo"].as_str().unwrap_or("").to_string();
    let interval = Duration::from_secs(u64::from(crate::POLL_S));
    let interval_ms = i64::from(crate::POLL_S) * 1000;
    let day_ms: i64 = 24 * 3600 * 1000;
    let hook = |op: &str, ms: Option<i64>| -> Value {
        let body = json!({ "fragment": name, "op": op, "ms": ms });
        api.unsigned("POST", "/api/test/fragment", Some(&body)).map(|r| r.body).unwrap_or_default()
    };
    // how far off the next pass (`pollAt`) or the alarm (`alarmAt`) is
    let ahead = |alarm: &Value, key: &str| alarm[key].as_i64().zip(alarm["now"].as_i64()).map_or(i64::MIN, |(at, now)| at - now);
    let read = |path: &str| api.signed(&owner, "GET", &format!("/api/f/{name}/file?path={path}"), None).is_ok_and(|r| r.status == 200);
    // the first request reads the branches once: made now, nothing after it
    // reads them but the poll
    let requested_minute = crate::api::now_s() / 60;
    api.signed(&owner, "GET", &format!("/api/f/{name}/files"), None)?;

    let quiet = s.eventually(interval * 5, || ahead(&hook("alarm", None), "pollAt") > day_ms - 60_000);
    // the alarm also wakes for the request just counted: at its minute's end
    // at the latest (cell/src/meter.rs `meter_soon`), when the minute closes
    // into a meter row on its own. The alarm is read first, then the meter:
    // a minute still open at the second read was open at the first. No
    // alarm is armed sooner than `soonMs` after it is (fragment.rs `arm`),
    // and every arming came before the read: one in the minute's last
    // `soonMs`, or after its end, is that much later (run 41353476592: the
    // minute's end + 18 ms, read 1 ms after it)
    let alarm = hook("alarm", None);
    let meter = hook("meter", None);
    let open = meter["counted"].as_array().and_then(|c| c.iter().filter_map(|m| m["minute"].as_i64()).min());
    let latest = |minute: i64| alarm["now"].as_i64().zip(alarm["soonMs"].as_i64()).map(|(now, soon)| ((minute + 1) * 60_000).max(now) + soon);
    let armed = match open {
        Some(minute) => alarm["alarmAt"].as_i64().zip(latest(minute)).is_some_and(|(at, latest)| at <= latest),
        // closed already, on its own: its minute is over
        None => crate::api::now_s() >= (requested_minute + 1) * 60,
    };
    s.ok("its request's minute is counted, and its alarm set to close it at the minute's end", armed, json!({ "alarm": alarm, "meter": meter }));
    // the minute closed now (the `meter-now` lever, docs/api.md) rather than
    // waited out: its meter batch goes to the ledger and is acknowledged
    let closed = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "meter-now", "sample": false })))?;
    let idle = s.eventually(Duration::from_secs(30), || ahead(&hook("alarm", None), "alarmAt") > day_ms - 180_000);
    let alarm = hook("alarm", None);
    s.ok(
        "a fragment no one pushes to has its next pass, and its alarm, a day away",
        quiet && closed.status == 200 && idle,
        &alarm,
    );
    // macrofiche's reads are not counted (`Suite::requests`): there the
    // checks below see only that the commit waits
    let reads = s.requests(&repo, "GET branch");
    let asked = |s: &Suite| s.requests(&repo, "GET branch").zip(reads).map(|(now, before)| now - before);
    s.unannounced_commit(&repo, &[("quiet.md", Some(b"unannounced"))], "unannounced");
    std::thread::sleep(interval * 4);
    let quiet_asked = asked(s);
    // a check names what it measured: uncounted, only that the commit waits
    let counted = reads.is_some();
    s.ok(
        match counted {
            true => "and asks code.storage nothing for four poll intervals: a commit no one announced waits",
            false => "a commit no one announced waits four poll intervals",
        },
        quiet_asked.is_none_or(|n| n == 0) && !read("quiet.md"),
        format!("{quiet_asked:?} branch reads"),
    );
    // its daily pass, brought in by the lever
    let pass = api.unsigned("POST", "/api/test/fragment", Some(&json!({ "fragment": name, "op": "poll-now" })))?;
    let passed = s.eventually(interval * 5, || ahead(&hook("alarm", None), "pollAt") > day_ms - 60_000);
    let daily_asked = asked(s);
    s.ok(
        match counted {
            true => "its daily pass asks code.storage nothing either",
            false => "its daily pass comes a day on, and leaves the commit waiting",
        },
        pass.status == 200 && passed && daily_asked.is_none_or(|n| n == 0) && !read("quiet.md"),
        format!("{daily_asked:?} branch reads, {}", hook("alarm", None)),
    );
    if !counted {
        s.skip_lever("its branch reads counted, none in four poll intervals nor in its daily pass", "request counts");
    }

    // an editor who may push through code.storage: a storage token
    let r = api.signed(&owner, "GET", &format!("/api/f/{name}/storage-token"), None)?;
    let found = s.eventually(interval * 5, || read("quiet.md"));
    let alarm = hook("alarm", None);
    s.ok(
        "a storage token minted brings the poll back to its interval, which finds a commit no one announced",
        r.status == 200 && found && ahead(&alarm, "pollAt") <= interval_ms,
        &alarm,
    );
    let reads = s.requests(&repo, "GET branch");
    std::thread::sleep(interval * 4);
    if let Some((now, before)) = s.requests(&repo, "GET branch").zip(reads) {
        println!("      busy, {} branch reads in four poll intervals; quiet, none", now - before);
    }
    hook("age-outside", Some(day_ms));
    let quiet = s.eventually(interval * 5, || ahead(&hook("alarm", None), "pollAt") > day_ms - 60_000);
    s.ok("a day after the token, its next pass is a day away again", quiet, hook("alarm", None));
    s.commit(&c, &[("announced.md", Some(b"refreshed"))]);
    let alarm = hook("alarm", None);
    s.ok("a refresh moves the pin and leaves the poll quiet: the move it announced is followed", read("announced.md") && ahead(&alarm, "pollAt") > day_ms - 120_000, &alarm);
    Ok(())
}
