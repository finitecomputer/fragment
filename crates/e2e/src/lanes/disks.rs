//! Computers on disks (docs/computers.md, "A disk"), on a node whose stub's
//! new computers go on them (`Shape::Disks`) and a runtime that gives a
//! container FUSE (krun's: `Need::Disks`). A computer made there is on a
//! disk for good: each start mounts `/data` from FPAC through its route,
//! nothing restored and no gate; each sleep is a signal and a wait, its
//! daemon's final flush posting a clean head; awake, nothing is saved.
//!
//! Valid: a new disk, a write read after each of `cycles()` sleeps.
//! Invalid: a head that will not open, fallen back past to the one before;
//! a new disk's first life killed before anything of it shipped, its device
//! blank, begun again as a new disk. Replay: a crash while it runs, its
//! acknowledged writes replayed by the next mount; a first life killed as
//! its flushes ship, mounted as it shipped. Restart: every wake is a new
//! life on the same disk, each sleep's head that life's and clean.

use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::{json, Value};

use super::computers::{agent_replies, lever, lever_with, members_only, phase, put_to_sleep, stored_checks, told, AGENT_JSON, CHAT_JSON};
use crate::api::Api;
use crate::{Need, Suite};

/// A start on a disk: its container, its mount, its guest's first read.
const WAKE: Duration = Duration::from_secs(120);
/// The writes of a life that runs on land in its disk's bucket about a
/// second after they are synced (its daemon's flush): waited out before a
/// crash, so a write the guest acknowledged is one the store has.
const SHIPPED_WITHIN: Duration = Duration::from_secs(5);

/// Sleeps and wakes, each with a write before it, beside the first's
/// (`FRAGMENT_E2E_DISK_CYCLES`: a longer run's, at most `CYCLES_MAX`).
fn cycles() -> u32 {
    std::env::var("FRAGMENT_E2E_DISK_CYCLES").ok().and_then(|n| n.parse().ok()).unwrap_or(3).clamp(1, CYCLES_MAX)
}
const CYCLES_MAX: u32 = 1_000;
/// Each `CRASH_EVERY`th cycle crashes its computer instead of sleeping it,
/// a fill of `FILL_MIB` still shipping, its write before shipped.
const CRASH_EVERY: u32 = 10;
const FILL_MIB: u32 = 64;

/// The disks' cleaner (FIN-783), checked beside DISK_CHECKS.
const CLEAN_CHECK: &str = "asleep after many lives, its disk's cleaner (its age floor lowered: a test fleet's disk has nothing a day old) deletes what no kept checkpoint names, a second pass finds nothing more (a plan-only deployment's: plans it, deletes nothing, and plans the same again), and each head the pass planned from opens whole after it, every file read: its `back` (the life before, its segments replayed), then its head";

/// The disks' compaction (FIN-783), checked beside DISK_CHECKS.
const COMPACT_CHECK: &str = "asleep after a life that wrote three in four of the last life's files again, its disk's compaction (a life of the platform's own, minted after its count's, never charged) moves the live extents of the mostly dead segments into new ones, reads each back from the bucket against the old head before its head is taken, and its next wake opens that head, every file read; then a whole life on it writes, sleeps clean, and the wake after reads every file";
const COMPACT_WAKE_CHECK: &str = "a wake during its disk's compaction wins: the compaction's head, posted after the wake began, is refused, and the wake opens the head before it, every file read";
/// Files a compaction's checks write, a MiB each: three segments' worth.
const COMPACT_FILES: usize = 24;
/// How long the second compaction's head waits after its answer (the
/// lever's `ms`), a wake asked meanwhile.
const COMPACT_HOLD_MS: u32 = 15_000;

const DISK_CHECKS: [&str; 17] = [
    "a computer made while its image goes on disks is on one: a new disk of 20,000 MiB, no head yet",
    "its first start mounts the new disk: the start line's path is disk, saying how long its mount took",
    "a sleep is a signal and a wait: its daemon's final flush posts that life's head, clean, its sleep line saying so, and no save is taken",
    "a wake mounts the disk as it slept: what it wrote is there, nothing restored, its line saying what its last sleep left unshipped",
    "every write is read after the wake that follows it, each sleep clean, each tenth a crash as a fill ships (its daemon's last status, read by the kill just before its signal, holding bytes unshipped)",
    "a crash while it runs loses no write it acknowledged: the start after it mounts the disk as that life left it",
    "a head that will not open is fallen back past: that start fails as unusable, the next mounts the head before it, no strike",
    "awake or asleep, no save of a disk is taken for itself",
    "its owner's export of it asleep wakes it and copies a save taken for that export, its files whole",
    "a sleep reads its owner's Storage with one df of its /data, its used bytes its data, no walk of its files",
    "after an export's walk and a sleep, its owner's Storage is the sleep's total at the sleep's time, the older breakdown not shown beside it",
    "a new disk's guest that reads its view has its disk kept as come up before its read is heard: no reading of its row shows its guest heard and its disk never up",
    "its owner's wipe from the CLI (`fragment operator wipe --yes`) finishes, its disk's settle waited out within its calls, and deletes every object of its disk's lives",
    "a computer on a disk restores no save, so a restore's retry never touches it: damage armed for its next restores (the lever `damage-restores`) stays unspent through a blank first life's fall back to a new disk, and through a wake after an export took a save, no save found unusable and its writes read there",
    "a sleep whose disk's storage is unreachable at its final flush (the lever `fpac-refuse-at-stop`, past the old 150 s wait) keeps its container until that flush lands: a write made at its stop, which only that flush ships, is there after the next wake, its sleep clean",
    "a sleep whose storage refuses only the map pages its final checkpoint loads (the lever `fpac-refuse-pages-at-stop`, far past FPAC v0.1.0's six quick tries; the pages of a file its owner deleted from Storage, which that life never loaded) asks for them again until they answer: its stop lasts the outage, its head clean, and its life's write is there after the next wake",
    "a sleep whose guest posts its clean head but stays up (the stub's `linger-at-stop`, past the unsaved bound) has its container destroyed once its exit wait passes, not at that bound: its sleep line says it never exited and slept clean, and a write made at its stop is there after the next wake (FIN-1194)",
];

pub fn disks(s: &mut Suite, api: &Api) -> Result<()> {
    if !s.section_using("disks", &[Need::Disks, Need::Computers, Need::Levers], &[Need::Node]) {
        return Ok(());
    }
    // hosted, the deployment's new computers are on disks already (its
    // config's `computers.disks`); locally, a node of that shape
    if s.hosted() {
        return disk_checks(s, api);
    }
    s.stop()?;
    let on = s.start_on_disks()?;
    let checked = disk_checks(s, &on);
    s.stop()?;
    s.start(false)?;
    checked
}

fn disk_checks(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && id.starts_with("computer:"), "a computer: {r}");
    // its checks talk to the stub's script: hosted, a branch whose new
    // computers are the stub's; its lines are the node's logs, local only
    if s.hosted() && r.body["image"] != "stub" {
        for check in DISK_CHECKS {
            s.skip(check, "it needs the stub's scripted runtime, and this deployment's new computers run another image");
        }
        return image_on_disk(s, api);
    }
    let local = !s.hosted();
    let row = || lever(api, &id, "fpac").map(|r| r.body).unwrap_or(Value::Null);
    let made = row();
    s.ok(DISK_CHECKS[0], made["disk"] == true && made["volume"] == 20_000u64 << 20 && made["head"].is_null() && made["back"].is_null(), &made);
    if local && std::env::var("FRAGMENT_E2E_DISK_GROWTH").is_ok() {
        sleeps_as_it_grows(s, api)?;
    }
    came_up_as_heard(s, api)?;
    moves(s, api)?;
    stale_pack(s, api)?;
    let fell_unspent = first_lives(s, api)?;

    // its agent, and a chat it is in: its join wakes the computer
    let (agent_name, chat, identity) = agent_in_chat(s, api, &owner, &id, &[])?;
    let awake = |s: &Suite| s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    let woke = awake(s);
    let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let first = view();
    let lines = |s: &Suite| lines_of(s, &id);
    // what its agent says to `write` and `read` (the stub's script)
    let talk = Talk { api, owner: &owner, chat: &chat, agent: &agent_name, identity: &identity, n: std::cell::Cell::new(0), bound: WAKE };
    let wrote = talk.said(s, "write disk/first.txt one")?;
    // its start's line is written at its first turn (that write's)
    let line1 = || lines_of(s, &id).0.into_iter().find(|l| l["generation"] == 1).unwrap_or(Value::Null);
    let _ = !local || s.eventually(Duration::from_secs(10), || !line1().is_null());
    let line1 = line1();
    s.ok(
        DISK_CHECKS[1],
        woke && first["restored"]["from"] == "disk" && (!local || (line1["path"] == "disk" && line1["end"] == "ready" && line1["disk"]["mountMs"].is_u64() && line1.get("bytes").is_none())),
        json!({ "view": first["restored"], "line": line1 }),
    );
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let after = row();
    let sleep1 = lines(s).1.into_iter().find(|l| l["sleep"]["generation"] == 1).unwrap_or(Value::Null);
    let saves = lever(api, &id, "saves")?.body["saves"].clone();
    s.ok(
        DISK_CHECKS[2],
        wrote == "wrote disk/first.txt" && slept && head_of(&after["head"]).is_some_and(|(epoch, clean)| epoch == 1 && clean) && (!local || (sleep1["sleep"]["clean"] == true && sleep1["sleep"]["exited"] == true)) && saves.as_array().is_some_and(Vec::is_empty),
        json!({ "wrote": wrote, "row": after, "line": sleep1, "saves": saves }),
    );
    // its Storage, as its sleep measured it: one `df` of /data, its used
    // bytes its data, no walk of its files (which grows with them). The node's
    // logs say which read ran; hosted, none are read here (the command
    // itself is core's `a_disks_sleep_reads_one_df_and_walks_nothing`)
    if local {
        let measured = measures_of(s, &id).into_iter().filter(|m| m["generation"] == 1).collect::<Vec<_>>();
        let read = measured.iter().any(|m| m["disk"]["data"].as_u64().is_some_and(|d| d > 0));
        let walked = measured.iter().any(|m| m.get("sizes").is_some());
        s.ok(DISK_CHECKS[9], read && !walked, json!({ "measured": measured }));
    } else {
        s.skip(DISK_CHECKS[9], "it reads the node's logs, which a hosted run has none of; core's a_disks_sleep_reads_one_df_and_walks_nothing pins the command");
    }
    // what its disk keeps in the bucket, counted a day on (it has no saves)
    stored_checks(s, api, &api.identity(&owner)?, &id, true)?;

    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let woke = awake(s);
    let read = talk.said(s, "read disk/first.txt")?;
    let again = view();
    let generation = again["restored"]["generation"].as_u64().unwrap_or(0);
    let line = lines(s).0.into_iter().find(|l| l["generation"] == generation).unwrap_or(Value::Null);
    s.ok(
        DISK_CHECKS[3],
        woke && first_line(&read) == "read disk/first.txt: one" && again["restored"]["from"] == "disk" && (!local || (line["path"] == "disk" && line["disk"]["sleptUnshipped"].is_u64())),
        json!({ "read": read, "restored": again["restored"], "line": line }),
    );

    // every write read after the wake that follows it, each sleep clean;
    // every `CRASH_EVERY`th a crash instead, while a fill still ships
    let (mut failed, mut crashes, t0) = (vec![], 0u32, std::time::Instant::now());
    let mut unshipped_at_kill = vec![];
    for i in 0..cycles() {
        let token = format!("cycle-{i}");
        let wrote = talk.said(s, &format!("write disk/cycle.txt {token}"))?;
        // each tenth, and the last of a run shorter than ten
        let crash = i % CRASH_EVERY == CRASH_EVERY - 1 || (cycles() < CRASH_EVERY && i + 1 == cycles());
        let (ended, head) = if crash {
            std::thread::sleep(SHIPPED_WITHIN);
            let before = view()["restored"]["generation"].as_u64().unwrap_or(0);
            let filled = talk.said(s, &format!("fill-data disk/fill.bin {FILL_MIB}"))?;
            // killed while its daemon says the fill is shipping: bytes it
            // holds unshipped, by its own count, as the kill goes
            let mut shipping = 0u64;
            let _ = s.eventually(SHIPPED_WITHIN * 2, || {
                shipping = lever(api, &id, "fpac-status").ok().and_then(|r| r.body["unshipped"].as_u64()).unwrap_or(0);
                shipping > 0
            });
            let kill = lever(api, &id, "kill").ok();
            let killed = kill.as_ref().is_some_and(|r| r.status == 200);
            // its daemon's own count, read by the kill itself just before
            // its signal: the fill still shipping as it was killed
            let at_kill = kill.as_ref().and_then(|r| r.body["unshipped"].as_u64()).unwrap_or(0);
            crashes += 1;
            unshipped_at_kill.push(at_kill);
            let back = s.eventually(WAKE + WAKE, || view()["restored"]["generation"].as_u64().is_some_and(|g| g > before) && phase(api, &owner, &id) == "awake");
            if !(filled.starts_with("filled ") && at_kill > 0 && killed && back) {
                println!("      (crash {i}: filled {filled:?}, unshipped {shipping} then {at_kill} at its kill, killed {killed}, back {back})");
            }
            (filled.starts_with("filled ") && at_kill > 0 && killed && back, None)
        } else {
            let (slept, _) = put_to_sleep(s, api, &owner, &id);
            let head = head_of(&row()["head"]);
            let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
            (slept && head.is_some_and(|(_, clean)| clean) && awake(s), head)
        };
        let read = talk.said(s, "read disk/cycle.txt")?;
        if !(wrote == "wrote disk/cycle.txt" && ended && first_line(&read) == format!("read disk/cycle.txt: {token}")) {
            let f = json!({ "i": i, "crash": crash, "wrote": wrote, "ended": ended, "read": read, "head": head.map(|(e, c)| json!([e, c])) });
            println!("      (cycle {i} failed: {f})");
            failed.push(f);
        }
        if (i + 1) % 10 == 0 {
            println!("      ({} of {} cycles, {crashes} crashes, {} failed, {:.0?})", i + 1, cycles(), failed.len(), t0.elapsed());
        }
    }
    s.ok(DISK_CHECKS[4], failed.is_empty(), json!({ "cycles": cycles(), "crashes": crashes, "unshippedAtKill": unshipped_at_kill, "failed": failed, "took": format!("{:.0?}", t0.elapsed()) }));

    // a crash while it runs: what it acknowledged, shipped, is mounted again
    let wrote = talk.said(s, "write disk/crash.txt synced")?;
    std::thread::sleep(SHIPPED_WITHIN);
    let before = view()["restored"]["generation"].as_u64().unwrap_or(0);
    let killed = lever(api, &id, "kill")?;
    let came_back = s.eventually(WAKE + WAKE, || view()["restored"]["generation"].as_u64().is_some_and(|g| g > before) && phase(api, &owner, &id) == "awake");
    let read = talk.said(s, "read disk/crash.txt")?;
    s.ok(DISK_CHECKS[5], wrote == "wrote disk/crash.txt" && killed.status == 200 && came_back && first_line(&read) == "read disk/crash.txt: synced", json!({ "read": read, "killed": killed.body, "view": view()["restored"] }));

    // its disk's cleaner, asleep after its lives: what no kept checkpoint
    // names goes; then each head it planned from opens whole, its `back`
    // first (the head a start falls back to), then its head (nothing
    // planned between: no pass runs but these)
    let last = format!("cycle-{}", cycles() - 1);
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let heads = row();
    let aged = lever_with(api, &id, json!({ "op": "clean-age", "ms": 0 }))?;
    // its writes counted first, settled at once on this fleet (as a day
    // later): the cleaner deletes nothing whose writes are not charged yet
    let charged = lever_with(api, &id, json!({ "op": "stored", "ms": fragment_core::computer::STORED_EVERY_MS, "on": false }))?;
    let first = lever(api, &id, "clean")?.body;
    let again = lever(api, &id, "clean")?.body;
    lever(api, &id, "clean-age")?;
    let (mut opened, mut reads) = (vec![], vec![]);
    for which in ["back", "head"] {
        let asleep = which == "back" || put_to_sleep(s, api, &owner, &id).0;
        let set = lever_with(api, &id, json!({ "op": "fpac-head", "head": heads[which] }))?;
        // opened as set, never fallen back past (a fall back is kept: `fell`)
        let fell = row()["fell"].clone();
        let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
        opened.push(asleep && heads[which].is_string() && set.status == 200 && awake(s) && row()["fell"] == fell);
        for (path, want) in [("disk/first.txt", "one"), ("disk/cycle.txt", last.as_str()), ("disk/crash.txt", "synced")] {
            let read = talk.said(s, &format!("read {path}"))?;
            reads.push((first_line(&read) == format!("read {path}: {want}"), format!("{which}: {read}")));
        }
    }
    let woke = opened.iter().all(|o| *o);
    let (done, more) = (&first["cleaned"], &again["cleaned"]);
    println!("      (its cleaner: {} of {} objects planned ({} of {} bytes), {} deleted; a second pass planned {})", done["planned"], done["objects"], done["plannedBytes"], done["bytes"], done["deleted"], more["planned"]);
    // a deployment that deletes (the e2e node's), or plans alone (a hosted
    // run on one whose config says nothing: preview's default)
    let passes = match first["delete"].as_bool() {
        Some(true) => done["deleted"].as_u64().is_some_and(|d| d > 0) && done["deleted"] == done["planned"] && more["planned"] == 0,
        Some(false) => done["planned"].as_u64().is_some_and(|p| p > 0) && done["deleted"] == 0 && more["planned"] == done["planned"] && more["deleted"] == 0,
        None => false,
    };
    s.ok(
        CLEAN_CHECK,
        slept && aged.status == 200 && charged.status == 200 && charged.body["written"]["settled"].is_u64() && done["skipped"].is_null() && passes && woke && reads.iter().all(|(ok, _)| *ok),
        json!({ "heads": { "head": heads["head"], "back": heads["back"] }, "first": first, "again": again, "opened": opened, "reads": reads.iter().map(|(_, r)| r).collect::<Vec<_>>() }),
    );

    compact_checks(s, api, &owner, &id, &talk, first["delete"] == true)?;

    // a head that will not open: one naming a checkpoint never written
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let good = row()["head"].clone();
    let epoch = head_of(&good).map(|(e, _)| e).unwrap_or(0);
    let broken = format!("{epoch} {epoch} 999999 {}", "0".repeat(64));
    let set = lever_with(api, &id, json!({ "op": "fpac-head", "head": broken }))?;
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let woke = awake(s);
    let read = talk.said(s, "read disk/crash.txt")?;
    let fell = row();
    let started = lines(s).0;
    let unusable = started.iter().find(|l| l["end"] == "failed" && l["failed"] == "unusable" && l["path"] == "disk").cloned();
    let failures = lever(api, &id, "saves")?.body["failures"].clone();
    s.ok(
        DISK_CHECKS[6],
        slept && set.status == 200 && woke && first_line(&read) == "read disk/crash.txt: synced" && (!local || unusable.is_some()) && head_of(&fell["head"]).is_some_and(|(e, _)| e > epoch) && failures == 0,
        json!({ "set": set.body, "read": read, "unusable": unusable, "row": fell, "failures": failures }),
    );

    let saves = lever(api, &id, "saves")?.body;
    s.ok(DISK_CHECKS[7], saves["saves"].as_array().is_some_and(Vec::is_empty) && saves["aside"].as_array().is_none_or(Vec::is_empty), &saves["saves"]);

    // its export, asleep: a save taken for it, awake
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let exported = disk_exported(s, api, &owner, &id)?;
    s.ok(DISK_CHECKS[8], slept && exported["ok"] == true, &exported);

    // its export walked it (a breakdown, its df the same moment); a sleep
    // after reads its total alone, and its Storage shows that total and
    // its time, the older breakdown not beside it
    let walked = view();
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let after = view();
    let (disk_at, sizes_at) = (after["disk"]["at"].as_i64(), after["sizes"]["at"].as_i64());
    let current = after["disk"]["data"].is_u64() && disk_at > walked["disk"]["at"].as_i64() && sizes_at.is_none_or(|at| disk_at.is_some_and(|d| at >= d));
    s.ok(DISK_CHECKS[10], walked["sizes"].is_object() && slept && current, json!({ "exported": { "disk": walked["disk"], "sizesAt": walked["sizes"]["at"] }, "slept": { "disk": after["disk"], "sizesAt": sizes_at } }));

    // a restore's retry (FIN-784) is a save's: armed to damage its next
    // restores, a wake of it after its export took a save spends none, and
    // finds none unusable (a blank first life's fall back, `first_lives`)
    let armed = lever_with(api, &id, json!({ "op": "damage-restores", "times": RESTORE_DAMAGE }))?;
    let before = view()["restored"]["generation"].as_u64().unwrap_or(0);
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let woke = s.eventually(WAKE, || view()["restored"]["generation"].as_u64().is_some_and(|g| g > before) && phase(api, &owner, &id) == "awake");
    let read = talk.said(s, "read disk/crash.txt")?;
    let from = view()["restored"]["from"].clone();
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let left = lever_with(api, &id, json!({ "op": "damage-restores", "times": 0 }))?.body["unspent"].as_u64();
    let saves = lever(api, &id, "saves")?.body;
    let unusable = saves["saves"].as_array().is_some_and(|l| l.iter().any(|v| v["unusable"] == true));
    s.ok(
        DISK_CHECKS[13],
        armed.status == 200 && woke && from == "disk" && first_line(&read) == "read disk/crash.txt: synced" && slept && left == Some(u64::from(RESTORE_DAMAGE)) && !unusable && fell_unspent == Some(u64::from(RESTORE_DAMAGE)),
        json!({ "fellBack": { "unspent": fell_unspent }, "afterExport": { "from": from, "read": read, "unspent": left, "saves": saves["saves"] } }),
    );

    // FIN-783: its storage unreachable from its stop's signal for longer
    // than the old wait (its guest's 140 s, the platform's 150 s): its
    // container kept until its final flush lands, a write made at the stop
    // (the stub's `at-stop`) shipped by that flush alone
    let at_stop = talk.said(s, "at-stop disk/last-words.txt said at the stop")?;
    let life = view()["restored"]["generation"].as_u64().unwrap_or(0);
    let armed = lever_with(api, &id, json!({ "op": "fpac-refuse-at-stop", "ms": REFUSE_MS }))?;
    let t0 = Instant::now();
    let slept = s.eventually(Duration::from_millis(REFUSE_MS) + WAKE + WAKE, || {
        let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
        phase(api, &owner, &id) == "asleep"
    });
    let took_ms = t0.elapsed().as_millis() as u64;
    let after = row();
    let clean = head_of(&after["head"]).is_some_and(|(e, c)| e == life && c);
    let read = talk.said(s, "read disk/last-words.txt")?;
    let last_sleep = lines(s).1.into_iter().rev().find(|l| l["sleep"]["generation"] == life).map(|l| l["sleep"].clone());
    // asleep again, as every check before leaves it
    let (slept_again, _) = put_to_sleep(s, api, &owner, &id);
    s.ok(
        DISK_CHECKS[14],
        at_stop == "at stop: disk/last-words.txt" && armed.status == 200 && slept && took_ms >= REFUSE_MS && clean && first_line(&read) == "read disk/last-words.txt: said at the stop" && (!local || last_sleep.as_ref().is_some_and(|l| l["clean"] == true)) && slept_again,
        json!({ "atStop": at_stop, "armed": armed.body, "slept": slept, "tookMs": took_ms, "head": after["head"], "read": read, "sleepLine": last_sleep, "sleptAgain": slept_again }),
    );

    // FIN-1194: a guest that posts its clean head and stays up (the stub's
    // `linger-at-stop`, past its node's unsaved bound): its stop destroys
    // its container once its exit wait passes, not at that bound
    let lingers = talk.said(s, &format!("linger-at-stop {LINGER_S}"))?;
    let at_stop = talk.said(s, "at-stop disk/lingered.txt said before it lingered")?;
    let life = view()["restored"]["generation"].as_u64().unwrap_or(0);
    let t0 = Instant::now();
    let asleep = || {
        let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
        phase(api, &owner, &id) == "asleep"
    };
    let slept = s.eventually(LINGER_SLEEP, asleep);
    let took_ms = t0.elapsed().as_millis() as u64;
    // one held to the bound (before FIN-1194) is still left asleep, as
    // every check leaves it, the lane going on past it
    let _ = slept || s.eventually(Duration::from_millis(crate::DISKS_UNSAVED_MAX_MS) + WAKE, asleep);
    let after = row();
    let clean = head_of(&after["head"]).is_some_and(|(e, c)| e == life && c);
    let last_sleep = lines(s).1.into_iter().rev().find(|l| l["sleep"]["generation"] == life).map(|l| l["sleep"].clone());
    let read = talk.said(s, "read disk/lingered.txt")?;
    let (slept_again, _) = put_to_sleep(s, api, &owner, &id);
    let exit_wait = fragment_core::computer::DISK_EXIT_WAIT_MS as u64;
    let line_says = |l: &Value| l["exited"] == false && l["clean"] == true && l["stopMs"].as_u64().is_some_and(|ms| (exit_wait..LINGER_STOP_MS).contains(&ms));
    s.ok(
        DISK_CHECKS[16],
        lingers == format!("linger at stop: {LINGER_S} s") && at_stop == "at stop: disk/lingered.txt" && slept && took_ms >= exit_wait && clean && first_line(&read) == "read disk/lingered.txt: said before it lingered" && (!local || last_sleep.as_ref().is_some_and(line_says)) && slept_again,
        json!({ "lingers": lingers, "atStop": at_stop, "slept": slept, "tookMs": took_ms, "head": after["head"], "read": read, "sleepLine": last_sleep, "sleptAgain": slept_again }),
    );

    // a sleep whose storage refuses the map pages its final checkpoint
    // loads, on a disk of its own (`pages_refused`)
    pages_refused(s, api)?;
    wiped(s, api, &owner, &id)
}

/// How many times `pages_refused` runs: once, or `FRAGMENT_E2E_PAGES_RUNS`
/// (at most `PAGES_RUNS_MAX`), its proof that the check holds run after run
/// (FIN-934: ten in a row).
const PAGES_RUNS_MAX: usize = 20;
/// Fresh disks one run tries, at most, for a sleep whose final checkpoint
/// loads the deleted file's pages (`pages_refused`).
const PAGES_TRIES: usize = 3;

/// A sleep whose storage refuses only the map pages its final checkpoint
/// loads (DISK_CHECKS[15]). Its premise, that the life deleting a file never
/// loaded that file's map pages, is ext4's to keep or not: a punch at a
/// file's unaligned end, or a block of its metadata, loads a page in that
/// life, and then its sleep loads none, ending in seconds and testing
/// nothing (FIN-934: one run in five on the lane's shared disk, one in ten
/// on a disk of its own). So each run asserts its premise: on a fresh disk
/// each try, up to `PAGES_TRIES`, until a stop holds the refusal; every
/// try's sleep, held or not, is clean, and its write read back.
fn pages_refused(s: &mut Suite, api: &Api) -> Result<()> {
    let runs = std::env::var("FRAGMENT_E2E_PAGES_RUNS").ok().and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=PAGES_RUNS_MAX).contains(n)).unwrap_or(1);
    let (mut failed, mut last) = (vec![], Value::Null);
    for n in 1..=runs {
        let mut tries = vec![];
        let held = loop {
            let (sound, facts) = pages_refused_once(s, api)?;
            // held: its life's final checkpoint asked for map pages its
            // storage refused (the route's lines: the refusal is armed at
            // its stop alone), and its sleep was still sound, its head clean,
            // so those loads were answered once the refusal ended. Not its
            // sleep's time, whose drain comes before the refusal, nor its
            // stop's, whose refusal is armed a moment before its signal
            // (Codex on FIN-934). Hosted, with no lines to read, its whole
            // sleep's time.
            let held = sound
                && if s.hosted() {
                    facts["tookMs"].as_u64().is_some_and(|ms| ms >= PAGES_REFUSE_MS)
                } else {
                    facts["refused"].as_u64().is_some_and(|n| n > 0)
                };
            tries.push(facts);
            // an unsound sleep fails at once; one whose stop loaded no page
            // tries a fresh disk
            if held || !sound || tries.len() == PAGES_TRIES {
                break held;
            }
        };
        let held_by = tries.last().map(|t| format!("{} page gets refused, its stop {} ms", t["refused"], t["sleepLine"]["stopMs"])).unwrap_or_default();
        println!("      (refused pages, run {n} of {runs}: {} after {} {}; {held_by})", if held { "held" } else { "FAILED" }, tries.len(), if tries.len() == 1 { "try" } else { "tries" });
        last = json!({ "tries": tries });
        if !held {
            failed.push(last.clone());
        }
    }
    s.ok(DISK_CHECKS[15], failed.is_empty(), json!({ "runs": runs, "failed": failed, "last": last }));
    Ok(())
}

/// One try of `pages_refused`, on a new person's computer: whether its
/// sleep was sound (clean, its head clean, its write read back), and what it
/// saw (`tookMs`: whether its stop held the refusal).
fn pages_refused_once(s: &mut Suite, api: &Api) -> Result<(bool, Value)> {
    let local = !s.hosted();
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && id.starts_with("computer:"), "a computer: {r}");
    let (agent_name, chat, identity) = agent_in_chat(s, api, &owner, &id, &[])?;
    let _ = s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    let row = || lever(api, &id, "fpac").map(|r| r.body).unwrap_or(Value::Null);
    let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let lines = |s: &Suite| lines_of(s, &id);
    let talk = Talk { api, owner: &owner, chat: &chat, agent: &agent_name, identity: &identity, n: std::cell::Cell::new(0), bound: WAKE };
    // FPAC v0.1.1: a life fills two files in its work. Those pages are
    // its boot's (written in its first minute), which the next open loads,
    // so a life between writes a little else, its checkpoint naming its
    // own boot's pages alone. The one after deletes the second file from
    // its owner's Storage, and ext4's discards punch extents in pages that
    // life never loaded (a punch, like a whole extent's write, needs no
    // page loaded), which its sleep's checkpoint must load: a file's
    // punches in fewer segments than a periodic checkpoint waits for
    // (`CHECKPOINT_AFTER_SEGMENTS`), so none loads them first. Its storage
    // refuses those gets alone, past v0.1.0's six quick tries (which
    // exited unclean at once): the checkpoint asks again until they
    // answer. A stop that loaded no page would end in seconds: its time
    // proves the loads were asked for.
    let mut filled = vec![];
    for i in 0..BIG_FILES {
        filled.push(talk.said(s, &format!("fill-data work/big{i}.bin 256"))?);
    }
    let (filled_slept, _) = put_to_sleep(s, api, &owner, &id);
    let between = talk.said(s, "write disk/between.txt a life between")?;
    let (between_slept, _) = put_to_sleep(s, api, &owner, &id);
    let wrote = talk.said(s, "write disk/pages.txt asked again")?;
    let deleted = api.signed(&owner, "POST", &format!("/api/computers/{id}/files/delete"), Some(&json!({ "path": format!("work/big{}.bin", BIG_FILES - 1) }))).map_or(0, |r| r.status);
    let life = view()["restored"]["generation"].as_u64().unwrap_or(0);
    let armed = lever_with(api, &id, json!({ "op": "fpac-refuse-pages-at-stop", "ms": PAGES_REFUSE_MS }))?;
    let t0 = Instant::now();
    let slept = s.eventually(Duration::from_millis(PAGES_REFUSE_MS) + WAKE + WAKE, || {
        let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
        phase(api, &owner, &id) == "asleep"
    });
    let took_ms = t0.elapsed().as_millis() as u64;
    let after = row();
    let clean = head_of(&after["head"]).is_some_and(|(e, c)| e == life && c);
    let read = talk.said(s, "read disk/pages.txt")?;
    let last_sleep = lines(s).1.into_iter().rev().find(|l| l["sleep"]["generation"] == life).map(|l| l["sleep"].clone());
    let refused = if local { pages_refused_of(s, &id, life) } else { 0 };
    let (slept_again, _) = put_to_sleep(s, api, &owner, &id);
    let ok = filled.iter().all(|f| f.starts_with("filled")) && filled_slept && between == "wrote disk/between.txt" && between_slept && wrote == "wrote disk/pages.txt" && deleted == 200 && armed.status == 200 && armed.body["pages"] == true && slept && clean && first_line(&read) == "read disk/pages.txt: asked again" && (!local || last_sleep.as_ref().is_some_and(|l| l["clean"] == true && l["exited"] == true)) && slept_again;
    Ok((ok, json!({ "computer": id, "refused": refused, "filled": filled, "deleted": deleted, "armed": armed.body, "slept": slept, "tookMs": took_ms, "head": after["head"], "read": read, "sleepLine": last_sleep, "sleptAgain": slept_again })))
}

/// FIN-933 on a disk of its own (its 1.25 GiB of fill would slow every
/// later check's export of a shared one): a file its last clean sleep
/// packed (that life's writes are the next wake's pack), rewritten, a
/// periodic checkpoint after it (past `STALE_PACK_FILL_MIB` landed: 128
/// segments), then a crash. The wake after reads it as last written, never
/// the pack's older copy.
fn stale_pack(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && id.starts_with("computer:"), "a computer: {r}");
    let (agent_name, chat, identity) = agent_in_chat(s, api, &owner, &id, &[])?;
    let awake = |s: &Suite| s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    let _ = awake(s);
    let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let talk = Talk { api, owner: &owner, chat: &chat, agent: &agent_name, identity: &identity, n: std::cell::Cell::new(0), bound: WAKE };
    let first = talk.said(s, "write disk/packed.txt first")?;
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let woke = awake(s);
    let second = talk.said(s, "write disk/packed.txt second")?;
    let mut filled = vec![];
    for k in 0..STALE_PACK_FILL_MIB / 256 {
        filled.push(talk.said(s, &format!("fill-data disk/packed-fill-{k}.bin 256"))?);
    }
    // its checkpoint taken and everything landed, by its daemon's own count
    let mut status = Value::Null;
    let checkpointed = s.eventually(STALE_PACK_SETTLE, || {
        status = lever(api, &id, "fpac-status").map(|r| r.body).unwrap_or(Value::Null);
        status["checkpoints"].as_u64().is_some_and(|c| c > 0) && status["unshipped"] == 0
    });
    let before = view()["restored"]["generation"].as_u64().unwrap_or(0);
    let killed = lever(api, &id, "kill")?;
    let came_back = s.eventually(WAKE + WAKE, || view()["restored"]["generation"].as_u64().is_some_and(|g| g > before) && phase(api, &owner, &id) == "awake");
    let read = talk.said(s, "read disk/packed.txt")?;
    s.ok(
        STALE_PACK_CHECK,
        first == "wrote disk/packed.txt" && slept && woke && second == "wrote disk/packed.txt" && filled.iter().all(|f| f.starts_with("filled ")) && checkpointed && killed.status == 200 && came_back && first_line(&read) == "read disk/packed.txt: second",
        json!({ "read": read, "status": status, "killed": killed.body, "view": view()["restored"] }),
    );
    Ok(())
}

/// FIN-933 (FPAC v0.1.3): a crash wake took a pack's older copy of an
/// extent its last life rewrote, where that extent's map page was not yet
/// loaded.
const STALE_PACK_CHECK: &str = "a file its last clean sleep packed, rewritten, a periodic checkpoint after it, then a crash: the wake after reads it as last written, never the pack's older copy (FIN-933)";
/// What its life writes after the rewrite: past 128 segments of about
/// 8 MiB, FPAC's periodic checkpoint (`CHECKPOINT_AFTER_SEGMENTS`).
const STALE_PACK_FILL_MIB: u32 = 1280;
/// How long its daemon has to take that checkpoint and land everything.
const STALE_PACK_SETTLE: Duration = Duration::from_secs(300);

const MOVE_CHECKS: [&str; 12] = [
    "a computer with saves (made as one before its deployment put computers on disks) moves onto a disk at a sleep whose save worked: one switch, a disk of 20,000 MiB, its head that life's and clean, came up, its move's state gone, its saves set aside and kept",
    "its next wake mounts the disk and finds the file it wrote on its saves; its sleep after is a disk's (that life's clean head, no save taken)",
    "an operator's start from a save it had before its move takes it back off its disk: its next wake restores that save, the file there, and its sleeps never move it again; on its disk, a start from any other save is refused",
    "a move whose copy's job is killed as it runs leaves it on its saves: the next wake restores them, the file there, a try spent",
    "a move whose final flush can't post a clean head (its route refuses it) leaves it on its saves, a try spent",
    "a move whose check can't mount the disk (handed no head) leaves it on its saves, a try spent; its three tries spent, its next sleep doesn't move it",
    "a move whose check finds files not as its copy read them (every hash its manifest holds changed) leaves it on its saves, a try spent",
    "a move whose isolate went as it ran (the lever's cut, after its copy) is gone on with by its stop's next look, from the step its meta keeps: it moves, its move's state gone",
    "a move after failed tries deletes what they left under its disk's prefix first, then moves it: its next wake is a disk's, the file there",
    "its owner's Restart of a computer with saves moves it, after a move that gave way: the start after is a disk's, the file there",
    "a wake asked as it moves ends that sleep's move, no try spent, its stop looked at once (not at its next minute): it wakes on its saves, the file there, what the move put kept for the next try to delete",
    "a computer with saves whose container's disk has too little room for a move's (crowded, as a big restored /data leaves it) waits at its sleep, no try spent, its line saying it waits for room, and its owner is told its computer is almost full; a later sleep with room moves it (FIN-1204)",
];

/// A computer with saves on a node whose new computers go on disks: made,
/// then made one with saves (the lever `fpac-saves`, before its first
/// start: as one made before its deployment put computers on disks), its
/// agent in a chat, a file written by its agent on its first life.
fn saves_computer(s: &Suite, api: &Api) -> Result<(crate::Keys, String, Talker)> {
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    let saves = lever(api, &id, "fpac-saves")?;
    anyhow::ensure!(r.status == 200 && saves.status == 200 && lever(api, &id, "fpac")?.body["disk"] == false, "a computer with saves: {r} {saves}");
    let (agent, chat, identity) = agent_in_chat(s, api, &owner, &id, &[])?;
    let _ = s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    let talker = Talker { agent, chat, identity, n: std::cell::Cell::new(0) };
    let wrote = talker.said(s, api, &owner, "write disk/moved.txt one")?;
    anyhow::ensure!(wrote == "wrote disk/moved.txt", "its first life writes: {wrote}");
    Ok((owner, id, talker))
}

/// Its agent and chat, owned: `Talk` for each message, each its own id.
struct Talker {
    agent: String,
    chat: String,
    identity: String,
    n: std::cell::Cell<u32>,
}

impl Talker {
    fn said(&self, s: &Suite, api: &Api, owner: &crate::Keys, text: &str) -> Result<String> {
        self.n.set(self.n.get() + 1);
        let talk = Talk { api, owner, chat: &self.chat, agent: &self.agent, identity: &self.identity, n: std::cell::Cell::new(self.n.get() * 10), bound: WAKE };
        talk.said(s, text)
    }
}

/// A sleep its owner asked for, a move inside it: waited for longer than
/// `put_to_sleep`'s, as a move cut by its isolate ends at its stop's look.
fn moving_sleep(s: &Suite, api: &Api, owner: &crate::Keys, id: &str) -> bool {
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    s.eventually(MOVE_SLEEP, || api.signed(owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({}))).is_ok_and(|r| r.body["phase"] == "asleep"))
}
const MOVE_SLEEP: Duration = Duration::from_secs(240);

/// Its owner's wake, then its agent's read of the file: what it read, and
/// where that start's `/data` came from.
fn woke_and_read(s: &Suite, api: &Api, owner: &crate::Keys, id: &str, talker: &Talker) -> Result<(String, Value)> {
    let before = api.signed(owner, "GET", &format!("/api/computers/{id}"), None)?.body["restored"]["generation"].as_u64().unwrap_or(0);
    let _ = api.signed(owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let _ = s.eventually(WAKE, || phase(api, owner, id) == "awake");
    let read = talker.said(s, api, owner, "read disk/moved.txt")?;
    let restored = api.signed(owner, "GET", &format!("/api/computers/{id}"), None)?.body["restored"].clone();
    anyhow::ensure!(restored["generation"].as_u64().is_some_and(|g| g > before), "a new start: {restored}");
    Ok((first_line(&read).to_string(), restored))
}

/// Its row and its move's state (the lever `fpac`).
fn moved_state(api: &Api, id: &str) -> Value {
    lever(api, id, "fpac").map(|r| r.body).unwrap_or(Value::Null)
}

/// A failed move at `step` (the lever `fpac-move-fail`) at its next sleep:
/// still on its saves, its next wake restoring them, the file there, its
/// tries one more.
fn failed_move(s: &Suite, api: &Api, owner: &crate::Keys, id: &str, talker: &Talker, step: &str) -> Result<(bool, Value)> {
    let tries = moved_state(api, id)["move"]["tries"].as_u64().unwrap_or(0);
    let armed = lever_with(api, id, json!({ "op": "fpac-move-fail", "step": step }))?;
    let slept = moving_sleep(s, api, owner, id);
    let after = moved_state(api, id);
    let (read, restored) = woke_and_read(s, api, owner, id, talker)?;
    let ok = armed.status == 200 && slept && after["disk"] == false && after["move"]["tries"] == tries + 1 && after["move"]["life"].is_null() && read == "read disk/moved.txt: one" && restored["from"] != "disk";
    Ok((ok, json!({ "step": step, "armed": armed.body, "slept": slept, "row": after, "read": read, "restored": restored })))
}

/// Computers with saves moved onto disks at their sleeps (docs/computers.md,
/// "A move onto a disk"; FIN-851). Valid: a move, its next wakes a disk's;
/// a Restart's; with `FRAGMENT_E2E_MOVE_FILL_MIB`, a big one. Invalid:
/// each step failed (the copy killed, the flush refused, the check
/// refused, a hash changed), each leaving it on its saves; its tries
/// spent; a wake as it moves, which it gives way to; too little room, which
/// it waits for, its owner told. Restart: its isolate
/// gone as it moves, gone on with at its stop's next look. Replay: a move
/// after failed tries, their leftovers deleted first. The way back: an
/// operator's start from an old save.
fn moves(s: &mut Suite, api: &Api) -> Result<()> {
    let local = !s.hosted();
    let lines = |s: &Suite, id: &str| move_lines_of(s, id);

    // a move, and the wake after it
    let (owner, id, talker) = saves_computer(s, api)?;
    let life = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None)?.body["restored"]["generation"].as_u64().unwrap_or(0);
    let slept = moving_sleep(s, api, &owner, &id);
    let row = moved_state(api, &id);
    let kept = lever(api, &id, "saves")?.body;
    let saves = kept["aside"].clone();
    let switched = lines(s, &id).into_iter().find(|l| l["move"] == "switched").unwrap_or(Value::Null);
    s.ok(
        MOVE_CHECKS[0],
        slept && row["disk"] == true && row["volume"] == 20_000u64 << 20 && head_of(&row["head"]).is_some_and(|(e, c)| e == life && c) && row["cameUp"] == true && row["move"]["life"].is_null() && row["move"]["movedAt"].is_i64() && kept["saves"].as_array().is_some_and(Vec::is_empty) && saves.as_array().is_some_and(|l| !l.is_empty()) && (!local || switched["generation"] == life),
        json!({ "life": life, "row": row, "saves": kept, "line": switched }),
    );
    let (read, restored) = woke_and_read(s, api, &owner, &id, &talker)?;
    let disk_life = restored["generation"].as_u64().unwrap_or(0);
    let start = lines_of(s, &id).0.into_iter().find(|l| l["generation"] == disk_life).unwrap_or(Value::Null);
    let slept = moving_sleep(s, api, &owner, &id);
    let row = moved_state(api, &id);
    let after = lever(api, &id, "saves")?.body["aside"].clone();
    s.ok(
        MOVE_CHECKS[1],
        read == "read disk/moved.txt: one" && restored["from"] == "disk" && (!local || start["path"] == "disk") && slept && head_of(&row["head"]).is_some_and(|(e, c)| e == disk_life && c) && after == saves,
        json!({ "read": read, "restored": restored, "line": start, "row": row, "saves": after }),
    );

    // the way back: an operator's start from the save it had
    if s.meets(Need::Operator) {
        let session = api.sign_in("operator@e2e.test")?;
        let _ = api.approve(&session, &s.operator);
        let person = api.identity(&owner)?;
        let newest = saves[0]["number"].as_u64().unwrap_or(0);
        // on its disk, a save it did not have before its move is refused:
        // no start would restore it (Codex on FIN-851)
        let other = api.signed(&s.operator, "POST", &format!("/api/admin/people/{person}/computer/start-from"), Some(&json!({ "save": newest + 100 })))?;
        let refused = other.status == 400 && other.body["message"].as_str().is_some_and(|m| m.contains("is a disk"));
        let chosen = api.signed(&s.operator, "POST", &format!("/api/admin/people/{person}/computer/start-from"), Some(&json!({ "save": newest })))?;
        let row = moved_state(api, &id);
        let (read, restored) = woke_and_read(s, api, &owner, &id, &talker)?;
        let slept = moving_sleep(s, api, &owner, &id);
        let again = moved_state(api, &id);
        s.ok(
            MOVE_CHECKS[2],
            refused && chosen.status == 200 && row["disk"] == false && row["move"]["tries"] == u64::from(fragment_core::computer::moving::TRIES_MAX) && read == "read disk/moved.txt: one" && restored["from"] != "disk" && slept && again["disk"] == false,
            json!({ "other": other.body, "chosen": chosen.status, "row": row, "read": read, "restored": restored, "after": again }),
        );
    } else {
        s.skip(MOVE_CHECKS[2], "it needs the run's operator key (a hosted run's `--operator-key-file`)");
    }

    // a try failed at each step, three on one computer (its tries spent)
    let (owner, id, talker) = saves_computer(s, api)?;
    let mut tried = vec![];
    for (step, check) in [("copy", 3), ("flush", 4), ("check", 5)] {
        let (ok, seen) = failed_move(s, api, &owner, &id, &talker, step)?;
        if check != 5 {
            s.ok(MOVE_CHECKS[check], ok, &seen);
        }
        tried.push((ok, seen));
    }
    let (last_ok, last) = tried.pop().unwrap_or((false, Value::Null));
    let slept = moving_sleep(s, api, &owner, &id);
    let row = moved_state(api, &id);
    let spent = lines(s, &id).into_iter().any(|l| l["move"] == "not now" && l["why"] == "TriesSpent");
    s.ok(MOVE_CHECKS[5], last_ok && slept && row["disk"] == false && row["move"]["tries"] == 3 && (!local || spent), json!({ "check": last, "slept": slept, "row": row, "toldSpent": spent }));

    // a hash changed; then a move whose isolate goes as it runs, its
    // leftovers deleted first, gone on with at its stop's next look
    // its owner lets Finite diagnose it (FIN-1108): its failed line says
    // what its check found (`said`, its job's words, which name a file)
    let (owner, id, talker) = saves_computer(s, api)?;
    let diagnosed = api.signed(&owner, "PUT", &format!("/api/computers/{id}/diagnose"), Some(&json!({ "on": true })))?;
    let (ok, seen) = failed_move(s, api, &owner, &id, &talker, "mismatch")?;
    let found = lines(s, &id).into_iter().any(|l| l["move"] == "failed" && l["why"] == "its check failed" && l["said"].as_str().is_some_and(|w| w.contains("found")));
    s.ok(MOVE_CHECKS[6], diagnosed.status == 200 && ok && (!local || found), json!({ "diagnosed": diagnosed.status, "seen": seen, "lineSaysFound": found }));
    let leftovers = moved_state(api, &id)["move"]["leftovers"] == true;
    let armed = lever_with(api, &id, json!({ "op": "fpac-move-fail", "step": "cut" }))?;
    let slept = moving_sleep(s, api, &owner, &id);
    let row = moved_state(api, &id);
    let said = lines(s, &id);
    let cut = said.iter().position(|l| l["move"] == "under way" && l["why"] == "the lever's cut");
    let switched = said.iter().rposition(|l| l["move"] == "switched");
    let deleted = said.iter().any(|l| l["move"] == "leftovers deleted");
    s.ok(
        MOVE_CHECKS[7],
        armed.status == 200 && slept && row["disk"] == true && row["move"]["life"].is_null() && row["move"]["step"].is_null() && (!local || cut.zip(switched).is_some_and(|(c, w)| c < w)),
        json!({ "row": row, "lineSaysCut": cut, "lineSaysSwitched": switched }),
    );
    let (read, restored) = woke_and_read(s, api, &owner, &id, &talker)?;
    s.ok(
        MOVE_CHECKS[8],
        leftovers && slept && row["disk"] == true && row["move"]["leftovers"] == false && (!local || deleted) && read == "read disk/moved.txt: one" && restored["from"] == "disk",
        json!({ "leftoversBefore": leftovers, "row": row, "linesSayDeleted": deleted, "read": read, "restored": restored }),
    );
    let _ = moving_sleep(s, api, &owner, &id);

    // a wake as it moves: the move gives way (the lever's cut leaves its
    // move under way until its stop's next look, a minute at most)
    let (owner, id, talker) = saves_computer(s, api)?;
    let armed = lever_with(api, &id, json!({ "op": "fpac-move-fail", "step": "cut" }))?;
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let asked = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})))?;
    let under = s.eventually(MOVE_SLEEP, || moved_state(api, &id)["move"]["step"].is_string());
    let (read, restored) = woke_and_read(s, api, &owner, &id, &talker)?;
    let row = moved_state(api, &id);
    let said = lines(s, &id);
    // between its passes (the cut left it to its stop's next look): the
    // wake asked for that look at once, then the move gave way
    let asked_look = said.iter().position(|l| l["move"] == "look asked");
    let gave_way = said.iter().rposition(|l| l["move"] == "not now" && l["why"] == "woken as it moved");
    let gave_way = asked_look.zip(gave_way).is_some_and(|(a, g)| a < g);
    s.ok(
        MOVE_CHECKS[10],
        armed.status == 200 && asked.status == 200 && under && row["disk"] == false && row["move"]["tries"] == 0 && row["move"]["life"].is_null() && row["move"]["leftovers"] == true && read == "read disk/moved.txt: one" && restored["from"] != "disk" && (!local || gave_way),
        json!({ "under": under, "row": row, "read": read, "restored": restored, "lineSaysGaveWay": gave_way }),
    );

    // its owner's Restart moves it
    let asked = api.signed(&owner, "GET", &format!("/api/computers/{id}"), None)?.body["generation"].as_u64().unwrap_or(0);
    let (r, view, done) = super::computers::restart_followed(s, api, &owner, &id, asked, MOVE_SLEEP + WAKE)?;
    let read = first_line(&talker.said(s, api, &owner, "read disk/moved.txt")?).to_string();
    let row = moved_state(api, &id);
    s.ok(
        MOVE_CHECKS[9],
        r.status == 200 && done && view["restored"]["from"] == "disk" && row["disk"] == true && row["move"]["leftovers"] == false && read == "read disk/moved.txt: one",
        json!({ "restart": r.status, "view": view["restored"], "row": row, "read": read }),
    );
    let _ = moving_sleep(s, api, &owner, &id);

    // too little room on its container's disk (FIN-1204): its move waits,
    // its owner told, until a sleep with room moves it (its agent takes
    // the crowd back: a start from its container's snapshot still has it)
    let (owner, id, talker) = saves_computer(s, api)?;
    let crowded = talker.said(s, api, &owner, &format!("crowd {CROWD_FREE_MIB}"))?;
    let slept = moving_sleep(s, api, &owner, &id);
    let row = moved_state(api, &id);
    let notices = api.signed(&owner, "GET", "/api/notices", None)?.body["notices"].clone();
    let told = notices.as_array().is_some_and(|n| n.iter().any(|v| v["kind"] == "disk_filling"));
    let waited = lines(s, &id).into_iter().any(|l| l["move"] == "not now" && l["why"] == "its copy waits for room");
    let (read, restored) = woke_and_read(s, api, &owner, &id, &talker)?;
    let roomy = talker.said(s, api, &owner, &format!("crowd {UNCROWD_MIB}"))?;
    let moved = moving_sleep(s, api, &owner, &id);
    let after = moved_state(api, &id);
    s.ok(
        MOVE_CHECKS[11],
        first_line(&crowded).starts_with("crowded ") && slept && row["disk"] == false && row["move"]["tries"] == 0 && row["move"]["life"].is_null() && told && (!local || waited) && read == "read disk/moved.txt: one" && restored["from"] != "disk" && first_line(&roomy).starts_with("crowded ") && moved && after["disk"] == true,
        json!({ "crowded": crowded, "row": row, "notices": notices, "lineSaysWaits": waited, "read": read, "restored": restored, "roomy": roomy, "after": after }),
    );
    let _ = moving_sleep(s, api, &owner, &id);
    big_move(s, api)
}

/// What `crowd` leaves free on a container's disk: under the 3 GiB a
/// move's copy needs (images/bridge/src/moving.rs, `COPY_ROOM_BYTES`), at
/// most the room its owner is told at, and room enough for its sleep's save.
const CROWD_FREE_MIB: u32 = 2048;
/// More than any container's disk has free: `crowd` takes nothing.
const UNCROWD_MIB: u32 = 1 << 20;

/// A big move, asked for by `FRAGMENT_E2E_MOVE_FILL_MIB` (MiB of `/data`,
/// written 256 MiB a message): too slow for every run, and on a node
/// whose containers' disks hold it. Its files are text (`fill-data …
/// text`): its sleep's save compresses them to almost nothing, as a store
/// that holds no object past about 1 GB (celld's, SQLite's blobs) needs,
/// while the move copies and checks every byte (FPAC compresses nothing).
const BIG_MOVE: &str = "a computer with saves whose /data holds FRAGMENT_E2E_MOVE_FILL_MIB MiB moves onto a disk at its sleep: its next wake is a disk's, its files there";
const BIG_MOVE_SLEEP: Duration = Duration::from_secs(60 * 60);

fn big_move(s: &mut Suite, api: &Api) -> Result<()> {
    let Some(mib) = std::env::var("FRAGMENT_E2E_MOVE_FILL_MIB").ok().and_then(|m| m.parse::<u32>().ok()).filter(|m| *m > 0) else { return Ok(()) };
    let (owner, id, talker) = saves_computer(s, api)?;
    let mut filled = vec![];
    for i in 0..mib.div_ceil(256) {
        let n = (mib - i * 256).min(256);
        filled.push(talker.said(s, api, &owner, &format!("fill-data big/{i}.txt {n} text"))?);
    }
    let t0 = std::time::Instant::now();
    std::thread::sleep(super::computers::QUEUE_DRAIN);
    let slept = s.eventually(BIG_MOVE_SLEEP, || api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({}))).is_ok_and(|r| r.body["phase"] == "asleep"));
    let sleep_ms = t0.elapsed().as_millis();
    let row = moved_state(api, &id);
    let (read, restored) = woke_and_read(s, api, &owner, &id, &talker)?;
    // its last file there (its every byte's hash was the move's check)
    let last_file = mib.div_ceil(256) - 1;
    let last = talker.said(s, api, &owner, &format!("read big/{last_file}.txt"))?;
    let said: Vec<Value> = move_lines_of(s, &id).into_iter().filter(|l| l["move"] != "not now" || l["why"] != "NotOnDisks").collect();
    s.ok(
        BIG_MOVE,
        filled.iter().all(|f| f.starts_with("filled ")) && slept && row["disk"] == true && read == "read disk/moved.txt: one" && restored["from"] == "disk" && first_line(&last).starts_with(&format!("read big/{last_file}.txt: big/{last_file}.txt line 000000000000")),
        json!({ "mib": mib, "sleepMs": sleep_ms, "row": row, "read": read, "restored": restored, "lines": said }),
    );
    let _ = moving_sleep(s, api, &owner, &id);
    Ok(())
}

/// Its move's lines (`{"computer", "move", ...}`), as the node logs them
/// (their keys sorted: a line may begin with another).
fn move_lines_of(s: &Suite, id: &str) -> Vec<Value> {
    super::vault::logs(s)
        .lines()
        .filter(|l| l.contains(r#""move":""#))
        .filter_map(|l| l.find('{').map(|at| &l[at..]))
        .filter_map(|l| serde_json::Deserializer::from_str(l).into_iter::<Value>().next().and_then(Result::ok))
        .filter(|v| v["computer"] == id && v["move"].is_string())
        .collect()
}

/// The 256 MiB files a life fills on `pages_refused`'s own disk; a later
/// life deletes the last, whose map pages (256 MiB of the volume each) no
/// other check's writes share.
/// Its punches are a few dozen segments, far under the count after which
/// a periodic checkpoint would load its pages before the stop (FPAC's
/// `CHECKPOINT_AFTER_SEGMENTS`; a GiB's punches reached it).
const BIG_FILES: u32 = 2;

/// How long its storage refuses its map pages' gets from its stop's signal
/// (`fpac-refuse-pages-at-stop`): far past FPAC v0.1.0's six quick tries,
/// which took milliseconds, and past a stop that loads nothing.
const PAGES_REFUSE_MS: u64 = 30_000;

/// How long its disk's route refuses from its stop's signal
/// (`fpac-refuse-at-stop`): past the old wait (the guest's 140 s, the
/// platform's 150 s), so a stop that kept no container lost its last write.
const REFUSE_MS: u64 = 180_000;
// kept within its node's unsaved bound, past its stop's exit wait and a look
const _: () = assert!(REFUSE_MS + fragment_core::computer::DISK_EXIT_WAIT_MS as u64 + fragment_core::computer::STOP_LOOK_MS as u64 <= crate::DISKS_UNSAVED_MAX_MS, "the lane's outage ends within its node's unsaved bound");

/// How long the stub's guest stays up past its final flush
/// (`linger-at-stop`, in seconds; the stub's own bound is an hour): past
/// its node's unsaved bound and the look after it, and past a deployment's
/// default bound (30 minutes), so a stop held to that bound is seen held.
const LINGER_S: u64 = 2_400;
const _: () = assert!(LINGER_S * 1_000 > crate::DISKS_UNSAVED_MAX_MS + fragment_core::computer::STOP_LOOK_MS as u64 + fragment_core::computer::DISK_EXIT_WAIT_MS as u64 && LINGER_S <= 3_600);
/// Its sleep's stop, from its signal, at most: its exit wait and a look
/// (a look a moment early finds its exit wait not yet passed), well under
/// its node's unsaved bound, which a stop held to it reaches.
const LINGER_STOP_MS: u64 = fragment_core::computer::DISK_EXIT_WAIT_MS as u64 + 2 * fragment_core::computer::STOP_LOOK_MS as u64;
/// Its sleep, from its ask: its hold and drain before its stop, that stop,
/// and a look's lag.
const LINGER_SLEEP: Duration = Duration::from_millis(LINGER_STOP_MS + 120_000);
const _: () = assert!(LINGER_STOP_MS + 120_000 < crate::DISKS_UNSAVED_MAX_MS, "a stop held to its node's unsaved bound fails the check");

/// Restores the checks arm to come damaged (the lever `damage-restores`'s
/// `times`): a disk's start spends none.
const RESTORE_DAMAGE: u32 = 3;

/// A new computer's first wake, its row read as often as the lever
/// answers until its guest is heard: every reading after it heard shows
/// its disk come up (`computer/guest` keeps it before the read is heard;
/// a start that kept it only once it saw the read left a window in which
/// an isolate that went left its disk never up: Codex on #1552).
fn came_up_as_heard(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && id.starts_with("computer:"), "a computer: {r}");
    let (readings, not_up) = std::thread::scope(|sc| {
        let waking = sc.spawn(|| api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({}))).map(|r| r.status).ok());
        let (mut readings, mut not_up) = (0u32, vec![]);
        let t0 = Instant::now();
        // bounded: until heard, or WAKE
        while t0.elapsed() < WAKE {
            let row = lever(api, &id, "fpac").map(|r| r.body).unwrap_or(Value::Null);
            if row["heard"].is_i64() {
                readings += 1;
                if row["cameUp"] != true {
                    not_up.push(row.clone());
                }
                // a few readings past its first read
                if readings >= 20 {
                    break;
                }
            }
        }
        let _ = waking.join();
        (readings, not_up)
    });
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    s.ok(DISK_CHECKS[11], readings > 0 && not_up.is_empty() && slept, json!({ "computer": id, "readingsHeard": readings, "heardNotUp": not_up, "slept": slept }));
    Ok(())
}

/// Its owner wiped by the CLI with the run's operator key: the call goes
/// on through its disk's settle (`fpac::WIPE_SETTLE_MS`, its container
/// gone), each of its calls waiting it out, and finishes; locally, its
/// wipe's lines delete at least the objects its disk's lives held.
fn wiped(s: &mut Suite, api: &Api, owner: &crate::Keys, id: &str) -> Result<()> {
    let Some(wiper) = s.wiper.clone().filter(|_| s.meets(Need::Operator)) else {
        s.skip(DISK_CHECKS[12], "it needs the run's operator key (a hosted run's `--operator-key-file`)");
        return Ok(());
    };
    let person = api.identity(owner)?;
    // lent no paid call (the stub's): the run's spend reads no ledger of theirs once wiped
    api.wiped(&person);
    // what its last life put in the bucket (a page at most)
    let last = lever(api, id, "fpac").ok().and_then(|r| head_of(&r.body["head"])).map_or(0, |(epoch, _)| epoch);
    let held = lever_with(api, id, json!({ "op": "fpac-objects", "epoch": last })).ok().and_then(|r| r.body["objects"].as_array().map(Vec::len)).unwrap_or(0) as u64;
    let file = super::wipe::key_file(s, &wiper)?;
    let t0 = Instant::now();
    let cli = super::wipe::cli_wipe(s, api, &file, &[&person, "--yes"]);
    let took_s = t0.elapsed().as_secs();
    let w = cli.as_ref().map(Value::clone).unwrap_or_else(|e| json!({ "error": format!("{e:#}") }));
    let finished = w["report"]["done"] == true && w["report"]["state"] == "wiped";
    let r = lever(api, id, "fpac")?;
    // its wipe's own lines (local; a hosted run's are its Workers Logs):
    // what each call deleted, the last done
    let deleted = s.hosted() || {
        let lines: Vec<Value> = super::vault::logs(s)
            .lines()
            .filter_map(|l| l.find(r#"{"computer":"#).map(|at| l[at..].to_string()))
            .filter_map(|l| serde_json::Deserializer::from_str(&l).into_iter::<Value>().next().and_then(Result::ok))
            .filter(|v| v["computer"] == id && v["wipe"].is_string() && v["wipe"] != "marked")
            .collect();
        let objects: u64 = lines.iter().filter_map(|l| l["objects"].as_u64()).sum();
        lines.last().is_some_and(|l| l["wipe"] == "done") && objects >= held
    };
    s.ok(
        DISK_CHECKS[12],
        held > 0 && finished && r.status == 404 && deleted,
        json!({ "lastLife": last, "itsObjects": held, "cli": w, "tookS": took_s, "lever": r.status, "linesDeleted": deleted }),
    );
    Ok(())
}

/// A new disk's first life, killed this long after its daemon's claim (the
/// head its open posts): at once, before its first flush (a second after
/// its daemon starts) can ship anything, or later, as its flushes ship.
const FIRST_KILLS_MS: [u64; 14] = [0, 0, 250, 500, 600, 700, 800, 900, 1_000, 1_200, 1_500, 2_000, 4_000, 8_000];
const FIRST_LIVES: &str = "a new disk's first life killed as it starts, at once after its claim, or later as its flushes ship: one whose next start found its device blank fell back once to a new disk, one that shipped mounted what it shipped, both seen; each next start's head its own, each sleep after clean, and a write it acknowledged and shipped is there";

/// Each kill of `FIRST_KILLS_MS`, on a new computer of its own, then a
/// first life that wrote, its write shipped, killed. Which kills shipped
/// nothing is in the bucket (that life's objects,
/// `disks/<hex>/e<generation>/`), listed after a hosted run beside the
/// platform's lines of the starts that fell back (a blank device begun
/// again as a new disk, and no other); a local run's logs say here which
/// fell back.
fn first_lives(s: &mut Suite, api: &Api) -> Result<Option<u64>> {
    let local = !s.hosted();
    let mut lives = vec![];
    // the first kill's restores armed to come damaged: its fall back, blank,
    // to a new disk spends none (DISK_CHECKS[13])
    let mut fell_unspent = None;
    let row = |id: &str| lever(api, id, "fpac").map(|r| r.body).unwrap_or(Value::Null);
    for (n, after) in FIRST_KILLS_MS.into_iter().enumerate() {
        let owner = api.person()?;
        let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
        let id = r.body["computer"].as_str().unwrap_or("").to_string();
        anyhow::ensure!(r.status == 200 && id.starts_with("computer:"), "a computer: {r}");
        if n == 0 {
            lever_with(api, &id, json!({ "op": "damage-restores", "times": RESTORE_DAMAGE }))?;
        }
        let t0 = Instant::now();
        // its wake answers once its start is up: its claim is looked for as
        // it starts, so the kill lands as soon after the claim as it can
        let shared: &Suite = s;
        let (claim, claimed, claimed_ms, mut life) = std::thread::scope(|sc| {
            let waking = sc.spawn(|| api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({}))).map(|r| r.status).ok());
            let mut claim = Value::Null;
            let claimed = shared.eventually(WAKE, || {
                claim = row(&id)["head"].clone();
                !claim.is_null()
            });
            let claimed_ms = t0.elapsed().as_millis() as u64;
            std::thread::sleep(Duration::from_millis(after));
            let life = killed_and_back(shared, api, &owner, &id);
            let _ = waking.join();
            (claim, claimed, claimed_ms, life)
        });
        let (slept, _) = put_to_sleep(s, api, &owner, &id);
        if n == 0 {
            fell_unspent = lever_with(api, &id, json!({ "op": "damage-restores", "times": 0 }))?.body["unspent"].as_u64();
            life["restoreDamageUnspent"] = json!(fell_unspent);
        }
        let (killed, next) = (life["killed"].as_u64().unwrap_or(0), life["generation"].as_u64().unwrap_or(0));
        let clean = head_of(&row(&id)["head"]).is_some_and(|(e, c)| e == next && c);
        // its next start the one after its kill, mounting what shipped (its
        // open replayed it, and checkpointed in its own life); or the one
        // after that, its first having found the device blank and fallen
        // back once: a new disk, its head its own bare claim, none before it
        let checkpoint = fragment_core::computer::fpac::Head::decode(life["head"].as_str().unwrap_or("")).map(|h| h.checkpoint.map(|c| c.epoch));
        let kept = next == killed + 1 && checkpoint == Some(Some(next));
        let fell = next == killed + 2 && checkpoint == Some(None) && life["back"].is_null();
        // which it should have been, by what the bucket and the DO said at
        // its kill, apart from the rules that decided it: a life that fell
        // back shipped nothing (its device blank), or shipped what never came
        // up and would not mount (its format cut short); one kept had
        // shipped (Codex on #1552)
        let shipped = life["shipped"].as_array().map(Vec::len);
        let never_up = life["cameUp"] == false;
        let found = life["fellRecord"]["found"].as_str().unwrap_or("");
        let evidenced = match shipped {
            Some(0) if fell => found == "blank",
            Some(_) if fell => never_up && found == "unmountable",
            Some(n) => n > 0,
            None => false,
        };
        // the node's lines say what it found as it fell back: its device
        // blank (nothing shipped), or its filesystem unmountable (a format
        // cut short)
        let told = !local || {
            let fallen = unusable_of(s, &id);
            let why = if shipped == Some(0) { "blank" } else { "unmountable" };
            let said = fallen.iter().all(|u| u["fellBackTo"] == "none (a new disk)" && u["found"] == why);
            life["fellBack"] = json!(fallen);
            said && fallen.len() == usize::from(fell)
        };
        life["n"] = json!(n);
        life["afterMs"] = json!(after);
        life["claimed"] = json!(claimed);
        life["claimedMs"] = json!(claimed_ms);
        life["claim"] = claim;
        life["fell"] = json!(fell);
        life["slept"] = json!(slept);
        life["clean"] = json!(clean);
        life["ok"] = json!(claimed && life["sent"] == true && life["woke"] == true && life["from"] == "disk" && life["own"] == true && (kept || fell) && evidenced && told && slept && clean);
        println!("      FIRSTLIFE {life}");
        lives.push(life);
    }
    // both ways seen: a blank device fallen back past, and what shipped kept
    let both = lives.iter().any(|l| l["fell"] == true) && lives.iter().any(|l| l["fell"] == false);
    // a first life that acknowledged a write, shipped before its kill
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && id.starts_with("computer:"), "a computer: {r}");
    let (agent, chat, identity) = agent_in_chat(s, api, &owner, &id, &[])?;
    let talk = Talk { api, owner: &owner, chat: &chat, agent: &agent, identity: &identity, n: std::cell::Cell::new(0), bound: WAKE };
    let wrote = talk.said(s, "write disk/first-life.txt shipped")?;
    std::thread::sleep(SHIPPED_WITHIN);
    let mut life = killed_and_back(s, api, &owner, &id);
    let read = talk.said(s, "read disk/first-life.txt")?;
    let (slept, _) = put_to_sleep(s, api, &owner, &id);
    let generation = life["generation"].as_u64().unwrap_or(0);
    let clean = head_of(&row(&id)["head"]).is_some_and(|(e, c)| e == generation && c);
    life["n"] = json!("wrote");
    life["wrote"] = json!(wrote);
    life["read"] = json!(read);
    life["slept"] = json!(slept);
    life["clean"] = json!(clean);
    if local {
        life["fellBack"] = json!(unusable_of(s, &id));
    }
    let next = life["generation"].as_u64().unwrap_or(0);
    let replayed = fragment_core::computer::fpac::Head::decode(life["head"].as_str().unwrap_or("")).and_then(|h| h.checkpoint).is_some_and(|c| c.epoch == next);
    let kept = life["killed"].as_u64().is_some_and(|k| next == k + 1) && replayed && life["cameUp"] == true && life["shipped"].as_array().is_some_and(|o| !o.is_empty());
    life["ok"] = json!(wrote == "wrote disk/first-life.txt" && first_line(&read) == "read disk/first-life.txt: shipped" && life["sent"] == true && life["woke"] == true && life["own"] == true && kept && (!local || life["fellBack"].as_array().is_some_and(Vec::is_empty)) && slept && clean);
    println!("      FIRSTLIFE {life}");
    lives.push(life);
    s.ok(FIRST_LIVES, both && lives.iter().all(|l| l["ok"] == true), json!(lives));
    Ok(fell_unspent)
}

/// Kills computer `id`'s life (again while its container is not yet one
/// its object signals), lets nothing more of it ship, and wakes it: what
/// its next start did.
fn killed_and_back(s: &Suite, api: &Api, owner: &crate::Keys, id: &str) -> Value {
    let row = || lever(api, id, "fpac").map(|r| r.body).unwrap_or(Value::Null);
    let view = || api.signed(owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let t0 = Instant::now();
    let mut killed = Value::Null;
    let sent = s.eventually(Duration::from_secs(30), || {
        killed = lever(api, id, "kill").ok().filter(|r| r.status == 200).map(|r| r.body).unwrap_or(Value::Null);
        killed["killed"].is_u64()
    });
    let kill_ms = t0.elapsed().as_millis() as u64;
    let generation = killed["killed"].as_u64().unwrap_or(0);
    // its container gone, nothing more of that life ships: what it shipped
    // is in the bucket, and whether it came up the DO's to say
    std::thread::sleep(SHIPPED_WITHIN);
    let at_kill = row();
    let (left, came_up) = (at_kill["head"].clone(), at_kill["cameUp"].clone());
    let shipped = lever_with(api, id, json!({ "op": "fpac-objects", "epoch": generation })).map(|r| r.body["objects"].clone()).unwrap_or(Value::Null);
    let _ = api.signed(owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
    let woke = s.eventually(WAKE * 3, || view()["restored"]["generation"].as_u64().is_some_and(|g| g > generation) && phase(api, owner, id) == "awake");
    let up = view();
    let now = up["restored"]["generation"].as_u64().unwrap_or(0);
    // its life's first head lands from its daemon's flusher beside its
    // mount (a replay's checkpoint shipped first: FPAC's `first_head`), so
    // its guest can be up before it: looked for within SHIPPED_WITHIN
    let mut now_row = row();
    let own = s.eventually(SHIPPED_WITHIN, || {
        now_row = row();
        head_of(&now_row["head"]).is_some_and(|(e, _)| e == now)
    });
    let (head, back, fell_record) = (now_row["head"].clone(), now_row["back"].clone(), now_row["fell"].clone());
    json!({ "computer": id, "sent": sent, "killMs": kill_ms, "killed": generation, "left": left, "cameUp": came_up, "shipped": shipped, "woke": woke, "from": up["restored"]["from"], "generation": now, "head": head, "back": back, "fellRecord": fell_record, "own": own })
}

/// What a sleep takes as its disk grows (`FRAGMENT_E2E_DISK_GROWTH`: a
/// local run's measure, printed, no check): at each step (new; 1 GiB more;
/// 10 GiB in all; 100,000 files more), one sleep and wake that ships what
/// the step wrote, then three sleeps, each timed from its owner's ask to
/// asleep, beside its line's drain and stop and what its measure read.
fn sleeps_as_it_grows(s: &mut Suite, api: &Api) -> Result<()> {
    let owner = api.person()?;
    let r = api.signed(&owner, "POST", "/api/computers", Some(&json!({})))?;
    let id = r.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && id.starts_with("computer:"), "a computer: {r}");
    let (agent, chat, identity) = agent_in_chat(s, api, &owner, &id, &[])?;
    let talk = Talk { api, owner: &owner, chat: &chat, agent: &agent, identity: &identity, n: std::cell::Cell::new(0), bound: WAKE * 5 };
    let view = || api.signed(&owner, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let woken = |s: &Suite| {
        let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
        s.eventually(WAKE, || phase(api, &owner, &id) == "awake")
    };
    // its owner's sleep, asked once, to asleep: what it wrote ships first
    // (a step's gigabytes take their drain and their final flush)
    let slept = |s: &Suite| {
        let t0 = Instant::now();
        let _ = api.signed(&owner, "POST", &format!("/api/computers/{id}/sleep"), Some(&json!({})));
        (s.eventually(Duration::from_secs(600), || phase(api, &owner, &id) == "asleep"), t0.elapsed().as_millis() as u64)
    };
    let _ = s.eventually(WAKE, || phase(api, &owner, &id) == "awake");
    let steps: [(&str, Vec<String>); 4] = [
        ("new", vec![]),
        ("1 GiB", (0..4).map(|i| format!("fill-data grow/a{i}.bin 256")).collect()),
        ("10 GiB", (4..40).map(|i| format!("fill-data grow/a{i}.bin 256")).collect()),
        ("100,000 files more", (0..4).map(|i| format!("fill-files grow/files{i} 25000")).collect()),
    ];
    for (step, says) in steps {
        let mut prepared = true;
        for text in &says {
            let said = talk.said(s, text)?;
            if !said.starts_with("filled") {
                prepared = false;
                println!("      (growth: {text:?} answered {said:?})");
            }
        }
        // what the step wrote, shipped: a sleep and a wake
        std::thread::sleep(super::computers::QUEUE_DRAIN);
        prepared &= slept(s).0;
        prepared &= woken(s);
        for k in 0..3 {
            std::thread::sleep(super::computers::QUEUE_DRAIN);
            let generation = view()["restored"]["generation"].as_u64().unwrap_or(0);
            let (asleep, sleep_ms) = slept(s);
            let line = lines_of(s, &id).1.into_iter().find(|l| l["sleep"]["generation"] == generation).unwrap_or(Value::Null);
            let measured = measures_of(s, &id).into_iter().filter(|m| m["generation"] == generation).collect::<Vec<_>>();
            let data = measured.iter().find_map(|m| m["disk"]["data"].as_u64());
            let walked = measured.iter().any(|m| m.get("sizes").is_some());
            println!("      GROWTH {}", json!({ "step": step, "prepared": prepared, "k": k, "generation": generation, "asleep": asleep, "sleepMs": sleep_ms, "drainMs": line["sleep"]["drainMs"], "stopMs": line["sleep"]["stopMs"], "walked": walked, "data": data }));
            woken(s);
        }
    }
    let _ = slept(s);
    Ok(())
}

/// The platform's lines of computer `id`'s Storage measures, as the node
/// logs them: `{"disk": {total, free, data, room}, …}` for each read,
/// `{"sizes": {folders, files}, …}` for each that walked its files.
fn measures_of(s: &Suite, id: &str) -> Vec<Value> {
    super::vault::logs(s)
        .lines()
        .filter_map(|l| l.find(r#"{"computer":"#).map(|at| l[at..].to_string()))
        .filter_map(|l| serde_json::Deserializer::from_str(&l).into_iter::<Value>().next().and_then(Result::ok))
        .filter(|v| v["computer"] == id && (v["disk"].is_object() || v["sizes"].is_object()))
        .collect()
}

/// The platform's lines of the starts that found computer `id`'s head
/// unusable (`{"disk": "unusable", …}`), as the node logs them.
fn unusable_of(s: &Suite, id: &str) -> Vec<Value> {
    super::vault::logs(s)
        .lines()
        .filter_map(|l| l.find(r#"{"computer":"#).map(|at| l[at..].to_string()))
        .filter_map(|l| serde_json::Deserializer::from_str(&l).into_iter::<Value>().next().and_then(Result::ok))
        .filter(|v| v["computer"] == id && v["disk"] == "unusable")
        .collect()
}

/// An agent on computer `id` (a plain fragment made members only, `files`
/// beside its fragment.json), and a chat it is in: its join wakes the
/// computer. Its name, its chat's, and its identity.
fn agent_in_chat(s: &Suite, api: &Api, owner: &crate::Keys, id: &str, files: &[(&str, Option<&[u8]>)]) -> Result<(String, String, String)> {
    let agent_name = s.named(api, owner, "aspen")?;
    let agent = s.create(api, owner, &agent_name)?;
    let mut changes = vec![("fragment.json", Some(AGENT_JSON))];
    changes.extend_from_slice(files);
    s.commit(&agent, &changes);
    s.deploy(&agent);
    members_only(api, owner, &agent_name)?;
    let r = api.signed(owner, "PUT", &format!("/api/computers/{id}/agents/{agent_name}"), Some(&json!({})))?;
    let identity = r.body["agents"][0]["identity"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(r.status == 200 && !identity.is_empty(), "its agent assigned: {r}");
    let chat = s.named(api, owner, "chat")?;
    let c = s.create(api, owner, &chat)?;
    s.commit(&c, &[("fragment.json", Some(CHAT_JSON))]);
    s.deploy(&c);
    let r = api.signed(owner, "PUT", &format!("/api/f/{chat}/members/{identity}"), Some(&json!({ "role": "editor" })))?;
    anyhow::ensure!(r.status == 200, "its agent joins the chat: {r}");
    let _ = s.eventually(Duration::from_secs(10), || told(api, owner, &agent_name, &chat).len() == 1);
    Ok((agent_name, chat, identity))
}

/// The deployment's own image's lives on a disk (hosted, ours: Hermes).
const LIVES: usize = 10;
/// The lives (from 0) that export its owner's data, then say a message to
/// its agent (a turn of the cheap tier's: a paid call, and Hermes' title
/// one more), and the life that crashes after both instead of sleeping.
/// Three exports, a person's most a day (`limits::PER_DAY`).
const EXPORTS_IN: [usize; 3] = [1, 4, 9];
const SAID_IN: [usize; 4] = [0, 1, 4, 7];
const CRASHED_IN: usize = 4;
/// What the run lends its person: its turns' calls, with room.
const IMAGE_PAID_CALLS: u64 = 9;
/// A turn of the cheap tier's, on a computer that just woke.
const TURN: Duration = Duration::from_secs(6 * 60);
const IMAGE_ON_DISK: &str = "the deployment's own image on a disk: each of ten wakes mounts it, each sleep's final flush posts that life's head, clean, and the start after a crash mounts it";
const IMAGE_HELD: &str = "its databases stay live on a disk: each export's copy of Hermes' state.db (its hold's, the live file left out) holds every message said before it, those said after an earlier export's hold included, so no boot put a hold's copies back";

/// The deployment's own image on a disk (hosted, ours: Hermes): a person
/// lent `IMAGE_PAID_CALLS`, their computer, and its agent on the cheap
/// tier. `LIVES` lives, each start mounting the disk and each sleep's final
/// flush posting that life's head, clean, one a crash instead. An export
/// holds the computer (Hermes' boot copies each SQLite database into
/// `/data/held-copies` for that save); on a disk no boot puts those copies
/// back, its live databases being newer, so each export's copy of Hermes'
/// `state.db` holds every message said before it.
fn image_on_disk(s: &mut Suite, api: &Api) -> Result<()> {
    // its messages are its agent's turns, a model's: only where the run
    // offers models and has the calls to lend; else its lives alone
    let paid = s.meets(Need::Models) && api.paid_calls_left() >= IMAGE_PAID_CALLS;
    let keys = if paid {
        let keys = crate::Keys::generate();
        let (session, _) = api.e2e_sign_in(&Api::email_of(&keys), IMAGE_PAID_CALLS)?;
        let me = api.approve(&session, &keys)?;
        anyhow::ensure!(me.status == 200 && me.body["id"].is_string(), "an approved key works: {me}");
        keys
    } else {
        api.person()?
    };
    let made = api.signed(&keys, "POST", "/api/computers", Some(&json!({})))?;
    let id = made.body["computer"].as_str().unwrap_or("").to_string();
    anyhow::ensure!(made.status == 200 && id.starts_with("computer:"), "a computer: {made}");
    let view = || api.signed(&keys, "GET", &format!("/api/computers/{id}"), None).map(|r| r.body).unwrap_or(Value::Null);
    let talker = if paid { Some(agent_in_chat(s, api, &keys, &id, &[("agent.json", Some(br#"{ "tier": "cheap" }"#))])?) } else { None };
    let (agent, chat, identity) = talker.clone().unwrap_or_default();
    let talk = Talk { api, owner: &keys, chat: &chat, agent: &agent, identity: &identity, n: std::cell::Cell::new(0), bound: TURN };
    let evidence = s.dir("disks-held");
    let (mut lives, mut exports, mut said) = (vec![], vec![], Vec::<String>::new());
    let mut generation = 0u64;
    for life in 0..LIVES {
        // its agent's join woke the first, if it has one
        if life > 0 || !paid {
            let _ = api.signed(&keys, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
        }
        let woke = s.eventually(WAKE * 5, || view()["restored"]["generation"].as_u64().is_some_and(|g| g > generation) && phase(api, &keys, &id) == "awake");
        let up = view();
        generation = up["restored"]["generation"].as_u64().unwrap_or(generation);
        if life == 0 && paid {
            // its agent follows its chat (the shell's ready) before it is told anything
            let following = || {
                api.signed(&keys, "GET", &format!("/api/f/{chat}/subscriptions"), None)
                    .ok()
                    .is_some_and(|r| r.body["subscriptions"].as_array().is_some_and(|l| l.iter().any(|x| x["wake"] == true && x["principal"] == identity.as_str() && x["channel"] == "chat")))
            };
            let _ = s.eventually(TURN, following);
        }
        let mut l = json!({ "life": life + 1, "woke": woke, "from": up["restored"]["from"], "generation": generation });
        if paid && EXPORTS_IN.contains(&life) {
            let e = held_state(s, api, &keys, &id, &agent, &said, &evidence.join(format!("state-{}.db", life + 1)))?;
            println!("      (life {}'s export: {e})", life + 1);
            l["export"] = e["ok"].clone();
            exports.push(e);
        }
        if paid && SAID_IN.contains(&life) {
            let token = format!("{}-{}", s.name("held"), life + 1);
            let reply = talk.said(s, &format!("Please answer with the single word ok. ({token})"))?;
            l["said"] = json!(token);
            l["answered"] = json!(!reply.is_empty());
            said.push(token);
        }
        if life == CRASHED_IN {
            // its turn's writes on its disk, and shipped
            std::thread::sleep(SHIPPED_WITHIN * 3);
            l["killed"] = json!(lever(api, &id, "kill").is_ok_and(|r| r.status == 200));
        } else {
            let (slept, _) = put_to_sleep(s, api, &keys, &id);
            let head = head_of(&lever(api, &id, "fpac").map(|r| r.body["head"].clone()).unwrap_or(Value::Null));
            l["slept"] = json!(slept);
            l["head"] = json!(head.map(|(e, c)| json!([e, c])));
        }
        println!("      (life {}: {l})", life + 1);
        lives.push(l);
    }
    let ok = lives.iter().all(|l| l["woke"] == true && l["from"] == "disk" && (l["killed"] == true || (l["slept"] == true && l["head"][1] == true && l["head"][0] == l["generation"])));
    s.ok(IMAGE_ON_DISK, ok, json!({ "image": view()["image"], "lives": lives }));
    if !paid {
        s.skip(IMAGE_HELD, &format!("its messages are its agent's turns, {IMAGE_PAID_CALLS} paid calls lent, and this run offers no models or has fewer to lend"));
        return Ok(());
    }
    let counts: Vec<i64> = exports.iter().map(|e| e["messages"].as_i64().unwrap_or(-1)).collect();
    let answered = lives.iter().filter(|l| l["said"].is_string()).all(|l| l["answered"] == true);
    let held = exports.len() == EXPORTS_IN.len() && exports.iter().all(|e| e["ok"] == true) && counts.windows(2).all(|w| w[0] <= w[1]) && answered;
    s.ok(IMAGE_HELD, held, json!({ "exports": exports, "said": said, "answered": answered }));
    Ok(())
}

/// Its owner's export, and its agent's Hermes `state.db` as it holds it
/// (each agent's sessions are its own profile's,
/// `/data/hermes/profiles/<agent>/state.db`: images/hermes/boot agents.rs;
/// Hermes' own home's stays empty): the copy its hold made
/// (`/data/held-copies`, as its manifest names it, kept at `keep`), the
/// live file left out of the save, and each message of `said` in that copy.
fn held_state(s: &Suite, api: &Api, keys: &crate::Keys, id: &str, agent: &str, said: &[String], keep: &std::path::Path) -> Result<Value> {
    use std::io::Read;
    let (summary, files) = exported(s, api, keys, id)?;
    let record = files.get(&fragment_core::export::save_path(id, "/data")).cloned().unwrap_or_default();
    let tar = unzstd(&record)?;
    let (mut held, mut names) = (std::collections::BTreeMap::new(), vec![]);
    for entry in tar::Archive::new(tar.as_slice()).entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().to_string();
        let path = path.trim_start_matches("./").trim_start_matches('/');
        let path = path.strip_prefix("data/").unwrap_or(path).to_string();
        if path.starts_with("held-copies/") || (path.starts_with("hermes/") && path.contains("state.db")) {
            let mut bytes = vec![];
            entry.read_to_end(&mut bytes)?;
            held.insert(path.clone(), bytes);
        }
        if names.len() < 12 {
            names.push(path);
        }
    }
    let manifest: Value = held.get("held-copies/manifest.json").and_then(|b| serde_json::from_slice(b).ok()).unwrap_or(Value::Null);
    let copies = manifest["copies"].as_array().cloned().unwrap_or_default();
    let path = format!("/data/hermes/profiles/{agent}/state.db");
    let chosen = copies.iter().find(|c| c["path"] == path.as_str());
    let copy = chosen.and_then(|c| c["file"].as_str()).map(|f| format!("held-copies/{f}"));
    let (mut messages, mut found) = (-1i64, vec![]);
    if let Some(bytes) = copy.as_ref().and_then(|c| held.get(c)) {
        std::fs::write(keep, bytes)?;
        let db = rusqlite::Connection::open_with_flags(keep, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        messages = db.query_row("SELECT count(*) FROM messages", [], |r| r.get(0))?;
        for token in said {
            let n: i64 = db.query_row("SELECT count(*) FROM messages WHERE role = 'user' AND content LIKE ?1", [format!("%{token}%")], |r| r.get(0))?;
            found.push(n > 0);
        }
    }
    let live_left_out = chosen.is_some() && !held.contains_key(path.trim_start_matches("/data/"));
    let ok = summary["ok"] == true && messages > 0 && found.len() == said.len() && found.iter().all(|f| *f) && live_left_out;
    let paths: Vec<&str> = copies.iter().filter_map(|c| c["path"].as_str()).collect();
    Ok(json!({ "ok": ok, "built": summary["ok"], "save": summary["save"]["id"], "path": path, "copy": copy, "copies": paths, "messages": messages, "said": said, "found": found, "liveLeftOut": live_left_out, "first": names }))
}

/// A save's record, its zstd undone (the box's `zstd`).
fn unzstd(bytes: &[u8]) -> Result<Vec<u8>> {
    use std::io::Write;
    use std::process::{Command, Stdio};
    let mut child = Command::new("zstd").arg("-dcq").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn()?;
    let mut stdin = child.stdin.take().ok_or_else(|| anyhow::anyhow!("zstd's stdin"))?;
    let input = bytes.to_vec();
    let writer = std::thread::spawn(move || stdin.write_all(&input));
    let out = child.wait_with_output()?;
    writer.join().map_err(|_| anyhow::anyhow!("the write to zstd panicked"))??;
    anyhow::ensure!(out.status.success(), "zstd -dc: {}", out.status);
    Ok(out.stdout)
}

/// Its owner's export, pressed with the computer asleep: built (its disk's
/// save taken awake for it on the way), its meta naming that save, taken
/// after the press, each record's file whole in the archive.
fn disk_exported(s: &Suite, api: &Api, keys: &crate::Keys, id: &str) -> Result<Value> {
    Ok(exported(s, api, keys, id)?.0)
}

/// Its owner's export, as `disk_exported` checks it, and its archive's files.
fn exported(s: &Suite, api: &Api, keys: &crate::Keys, id: &str) -> Result<(Value, std::collections::BTreeMap<String, Vec<u8>>)> {
    use std::io::Read;
    let pressed_at = super::computers::now_ms();
    let pressed = api.signed(keys, "POST", "/api/export", None)?;
    let mut export = Value::Null;
    let built = s.eventually(WAKE * 4, || {
        export = api.signed(keys, "GET", "/api/export", None).map(|r| r.body["export"].clone()).unwrap_or(Value::Null);
        export["state"] != "building"
    });
    let download = api.signed(keys, "GET", &format!("/api/export/{}/download", export["id"].as_str().unwrap_or("")), None)?;
    let mut files = std::collections::BTreeMap::new();
    for entry in tar::Archive::new(download.bytes.as_slice()).entries()? {
        let mut entry = entry?;
        let path = entry.path()?.to_string_lossy().to_string();
        let mut bytes = vec![];
        entry.read_to_end(&mut bytes)?;
        files.insert(path, bytes);
    }
    let hex = id.strip_prefix("computer:").unwrap_or("");
    let meta: Value = files.get(&format!("{}/computers/{hex}/meta.json", fragment_core::export::ROOT)).and_then(|b| serde_json::from_slice(b).ok()).unwrap_or(Value::Null);
    let save = &meta["save"];
    let records = save["records"].as_array().cloned().unwrap_or_default();
    let whole = !records.is_empty() && records.iter().all(|r| files.get(&fragment_core::export::save_path(id, r["dir"].as_str().unwrap_or("/data"))).is_some_and(|b| fragment_core::blob::sha256_hex(b) == r["sha256"].as_str().unwrap_or("-")));
    let kept = lever(api, id, "saves")?.body["saves"].clone();
    let ok = pressed.status == 200 && built && export["state"] == "ready" && save["at"].as_i64().is_some_and(|at| at >= pressed_at) && whole && kept[0]["id"] == save["id"];
    Ok((json!({ "ok": ok, "export": export, "save": save, "whole": whole, "skipped": meta["skipped"], "kept": kept }), files))
}

/// Its agent's chat, as the stub's script answers it.
struct Talk<'a> {
    api: &'a Api,
    owner: &'a crate::Keys,
    chat: &'a str,
    agent: &'a str,
    identity: &'a str,
    n: std::cell::Cell<u32>,
    /// How long its answer is waited for: the stub's script, or a model's.
    bound: Duration,
}

impl Talk<'_> {
    /// Its agent's answer to `text`, said to it in the chat.
    fn said(&self, s: &Suite, text: &str) -> Result<String> {
        self.n.set(self.n.get() + 1);
        let body = json!({ "id": format!("d{}", self.n.get()), "body": { "text": text } });
        let r = self.api.signed(self.owner, "POST", &format!("/api/f/{}/channels/chat", self.chat), Some(&body))?;
        let seq = r.body["record"]["seq"].as_i64().unwrap_or(0);
        let turn = super::computers::turn_of(self.agent, self.chat, "chat", seq);
        // the records after its message: a chat of a thousand cycles is more
        // than a page from its start
        let after = || self.api.signed(self.owner, "GET", &format!("/api/f/{}/channels/chat?after={seq}", self.chat), None).ok().and_then(|r| r.body["records"].as_array().cloned()).unwrap_or_default();
        let reply = || agent_replies(&after(), self.identity).into_iter().find(|x| x["body"]["turn"] == turn.as_str());
        s.eventually(self.bound, || reply().is_some());
        Ok(reply().and_then(|x| x["body"]["text"].as_str().map(str::to_string)).unwrap_or_default())
    }
}

/// A reply's first line: what the stub's script answered. After a crash its
/// bridge may add a note that its memory of the chat is behind (its memory
/// is a file, and the crash took its last unsynced write).
fn first_line(reply: &str) -> &str {
    reply.lines().next().unwrap_or_default()
}

/// Its disk's compaction (cell/src/cleaner.rs; FPAC's own `clean::compact`),
/// from a computer awake on a disk: a life writes `COMPACT_FILES` files,
/// the next three in four of them again, so the first's segments are about a
/// quarter live; asleep, its compaction moves what lives of them, and the
/// wake after opens its head. Then a compaction a wake overtakes. A
/// deployment whose cleaner plans alone (`deletes` false) compacts nothing.
fn compact_checks(s: &mut Suite, api: &Api, owner: &crate::Keys, id: &str, talk: &Talk<'_>, deletes: bool) -> Result<()> {
    if !deletes {
        s.skip(COMPACT_CHECK, "this deployment's cleaner plans alone, so it compacts nothing");
        s.skip(COMPACT_WAKE_CHECK, "this deployment's cleaner plans alone, so it compacts nothing");
        return Ok(());
    }
    let row = || lever(api, id, "fpac").map(|r| r.body).unwrap_or(Value::Null);
    let awake = |s: &Suite| s.eventually(WAKE, || phase(api, owner, id) == "awake");
    let wake = |s: &Suite| {
        let _ = api.signed(owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({})));
        awake(s)
    };
    let files: Vec<String> = (0..COMPACT_FILES).map(|i| format!("disk/churn/f{i}.bin")).collect();
    let again = |s: &mut Suite, keep: &dyn Fn(usize) -> bool| -> Result<Vec<String>> {
        files.iter().enumerate().filter(|(i, _)| !keep(*i)).map(|(_, f)| talk.said(s, &format!("fill-data {f} 1"))).collect()
    };
    // every file, as each check reads it
    let reads = |s: &mut Suite| -> Result<Vec<(bool, String)>> {
        let mut out = Vec::new();
        for (path, want) in [("disk/first.txt", "one"), ("disk/crash.txt", "synced"), ("disk/churn/kept.txt", "kept through a compaction")] {
            let read = talk.said(s, &format!("read {path}"))?;
            out.push((first_line(&read) == format!("read {path}: {want}"), read));
        }
        Ok(out)
    };

    let mut filled = again(s, &|_| false)?;
    let kept = talk.said(s, "write disk/churn/kept.txt kept through a compaction")?;
    let (slept_a, _) = put_to_sleep(s, api, owner, id);
    let woke_b = wake(s);
    filled.extend(again(s, &|i| i % 4 == 0)?);
    let (slept_b, _) = put_to_sleep(s, api, owner, id);
    let before = row();
    let done = lever(api, id, "compact")?.body;
    let after = row();
    let written = lever(api, id, "stored")?.body["written"].clone();
    let epoch = done["epoch"].as_u64().unwrap_or(0);
    let c = &done["compacted"];
    // its head taken: the disk's head is its, clean, the head before it its `back`
    let taken = done["head"]["answer"] == "taken" && head_of(&after["head"]) == Some((epoch, true)) && after["back"] == before["head"];
    let platforms = written["open"].as_array().is_some_and(|o| o.iter().any(|l| l[0] == epoch && l[1] == u64::MAX && l[2] == u64::MAX));
    let fell = after["fell"].clone();
    let woke_c = wake(s);
    let read_c = reads(s)?;
    // then a whole life on the compacted head: it writes (a file of its own,
    // and a MiB of churn again), sleeps clean, and the wake after reads every
    // file, that life's too
    let life_c = head_of(&row()["head"]).map_or(0, |(e, _)| e);
    let wrote_c = talk.said(s, "write disk/churn/after.txt written after a compaction")?;
    let refilled = talk.said(s, &format!("fill-data {} 1", files[1]))?;
    let (slept_c, _) = put_to_sleep(s, api, owner, id);
    let head_c = row()["head"].clone();
    let sleep_c = lines_of(s, id).1.into_iter().rev().find(|l| l["sleep"]["generation"] == life_c).map(|l| l["sleep"].clone());
    let woke_d = wake(s);
    let mut read_d = reads(s)?;
    let after_c = talk.said(s, "read disk/churn/after.txt")?;
    read_d.push((first_line(&after_c) == "read disk/churn/after.txt: written after a compaction", after_c));
    let whole_life = life_c > epoch && wrote_c == "wrote disk/churn/after.txt" && refilled.starts_with("filled ") && slept_c
        && head_of(&head_c) == Some((life_c, true)) && (s.hosted() || sleep_c.as_ref().is_some_and(|l| l["clean"] == true && l["exited"] == true)) && woke_d && read_d.iter().all(|(ok, _)| *ok);
    println!("      (its compaction: {} segments, {} extents moved, {} objects ({} bytes) put, in {} rounds)", c["segments"], c["extents"], c["objects"], c["bytes"], c["rounds"]);
    s.ok(
        COMPACT_CHECK,
        filled.iter().all(|f| f.starts_with("filled ")) && kept == "wrote disk/churn/kept.txt" && slept_a && woke_b && slept_b
            && c["skipped"].is_null() && c["segments"].as_u64().is_some_and(|n| n > 0) && c["extents"].as_u64().is_some_and(|n| n > 0)
            && epoch > head_of(&before["head"]).map_or(u64::MAX, |(e, _)| e) && taken && platforms
            && woke_c && row()["fell"] == fell && read_c.iter().all(|(ok, _)| *ok) && whole_life,
        json!({ "compacted": done, "before": { "head": before["head"], "back": before["back"] }, "after": { "head": after["head"], "back": after["back"] }, "written": written, "reads": read_c.iter().map(|(_, r)| r).collect::<Vec<_>>(), "life": { "epoch": life_c, "head": head_c, "sleep": sleep_c, "reads": read_d.iter().map(|(_, r)| r).collect::<Vec<_>>() } }),
    );

    // a wake during its compaction: asleep after another life that wrote
    // half of those files again, a compaction whose head is posted
    // COMPACT_HOLD_MS after its answer, and a wake asked meanwhile
    let filled = again(s, &|i| i % 4 == 0 || i % 4 == 3)?;
    let (slept_d, _) = put_to_sleep(s, api, owner, id);
    let before = row();
    let (held, asked) = std::thread::scope(|scope| {
        let pass = scope.spawn(|| lever_with(api, id, json!({ "op": "compact", "ms": COMPACT_HOLD_MS })));
        std::thread::sleep(Duration::from_secs(2));
        let asked = api.signed(owner, "POST", &format!("/api/computers/{id}/wake"), Some(&json!({}))).map(|r| r.status).unwrap_or(0);
        (pass.join().expect("the compaction's lever"), asked)
    });
    let held = held?.body;
    let woke_e = awake(s);
    let read_e = reads(s)?;
    let after = row();
    let epoch = held["epoch"].as_u64().unwrap_or(0);
    // refused: its head never the disk's; the wake's life (later) opened the head before
    let refused = held["compacted"]["head"].is_string() && held["head"]["status"] == 409 && head_of(&after["head"]).is_some_and(|(e, _)| e > epoch) && after["back"] == before["head"];
    s.ok(
        COMPACT_WAKE_CHECK,
        filled.iter().all(|f| f.starts_with("filled ")) && slept_d && asked == 200 && refused && woke_e && read_e.iter().all(|(ok, _)| *ok),
        json!({ "compacted": held, "asked": asked, "before": { "head": before["head"] }, "after": { "head": after["head"], "back": after["back"] }, "reads": read_e.iter().map(|(_, r)| r).collect::<Vec<_>>() }),
    );
    Ok(())
}

/// A head's line's epoch, and whether it marks a clean sleep
/// (`fragment_core::computer::fpac::Head`'s spelling).
fn head_of(v: &Value) -> Option<(u64, bool)> {
    let head = fragment_core::computer::fpac::Head::decode(v.as_str()?)?;
    Some((head.epoch, head.clean))
}

/// Its start lines' `start`s and its sleep lines, as the node logs them
/// (docs/computers.md, "The start line" and "The sleep line").
/// The map pages' gets its disk's route refused life `epoch` of computer
/// `id` under the lever's outage (cell/fpac.mjs's `fpacRefused` lines): how
/// many. A later life's refused open is not that life's.
fn pages_refused_of(s: &Suite, id: &str, epoch: u64) -> usize {
    let logs = super::vault::logs(s);
    let marker = r#"{"fpacRefused":"#;
    logs.lines()
        .filter_map(|l| l.find(marker).map(|at| &l[at..]))
        .filter_map(|l| serde_json::Deserializer::from_str(l).into_iter::<Value>().next().and_then(Result::ok))
        .filter(|v| v["fpacRefused"]["computer"] == id && v["fpacRefused"]["epoch"] == epoch && v["fpacRefused"]["page"] == true)
        .count()
}

fn lines_of(s: &Suite, id: &str) -> (Vec<Value>, Vec<Value>) {
    let logs = super::vault::logs(s);
    let of = |marker: &str| -> Vec<Value> {
        logs.lines()
            .filter_map(|l| l.find(marker).map(|at| &l[at..]))
            .filter_map(|l| serde_json::Deserializer::from_str(l).into_iter::<Value>().next().and_then(Result::ok))
            .filter(|v| v["computer"] == id)
            .collect()
    };
    (of(r#"{"start":{"generation":"#).into_iter().map(|v| v["start"].clone()).collect(), of(r#"{"sleep":{"generation":"#))
}
