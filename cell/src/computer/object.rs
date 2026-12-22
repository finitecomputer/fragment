//! The Computer's object (computer.rs): one Durable Object per computer,
//! which alone talks to its container. Moved out of computer.rs as it was
//! (FIN-986), apart from the cell's side (the askers, the forwarders, the
//! origin, the egress), so it can build into a Wasm module of its own
//! (FIN-983, decision 72).

use std::cell::RefCell;
use std::rc::Rc;
use std::collections::BTreeMap;

use fragment_core::catalog::{self, AccountHost, Kind, Takes};
use fragment_core::computer::{
    alive, awake_ask_refused, awake_batch, disk_of_df, disk_of_sizes, sizes_read, refused_for_room, unplanned_start, reads_disk_after, restore_found_no_room, does_simplex, image_running, notices, said, valid_version, version_running, Action, Alive, Event, Images, Lifecycle, NotChosen, Phase, Plan as Restore, Rules, VaultAsked, Save, SaveNote, Saves, Saving, Socket, Step, Wake, ALARM_LATE_MS, ALARM_WALL_MS, ALIVE_MS, DISK_ALIVE_MS, DISK_DRAIN_MS, DISK_EXIT_WAIT_MS, DISK_READ, HOLD_DEADLINE_MS, HOLD_WAIT_MS, MARKED_MS, SAVE_DEADLINE_MS,
    SAVED_DIRS, SLEEP_DEADLINE_MS, START_DEADLINE_MS, STORED_CLEAN_MS, STORED_COMPACT_MS, STORED_EVERY_MS, STORED_LIST_MS, STORED_PASS_MS, TAKE_OVER_RETRY_MS, Stored,
};
use fragment_core::computer::fpac;
use fragment_core::computer::written::{self, Written};
use fragment_core::computer::start_line::{self, DiskFacts, Facts, SleepFacts, Starts, Woke};
use fragment_core::ledger::uses;
use fragment_core::ledger::{Meter, Month, Spend};
use fragment_core::own_signin;
use fragment_core::swap::{self, Placeholder};
use fragment_core::connection_accounts::{Held, Unchosen};
use fragment_core::glance::unpathed;
use fragment_core::grants::{self, Grants};
use fragment_core::permit::{self, Lent};
use fragment_proto::computer::{valid_port_path, AgentAccount, AwakeHeld, AwakeStop, AgentConnections, AgentCredential, ComputerAgent, ComputerNotice, ComputerPhase, ComputerView, NoticeSeen, PortTicket, PortTicketAsk, ProviderState, RestartAsk, RestoreSource, UpdateLater, PORT_PATH_MAX_BYTES};
use fragment_proto::{ErrorCode, Lend};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use worker::wasm_bindgen::{self, JsCast};

use crate::ReadJson;
use crate::error::{CellError, CellResult};
use crate::fragment::{body_json, json_response};
use crate::routed::{decode, reply};
use calls::Call;
use crate::js;

use super::*;

mod levers;
mod moving;

/// R2 pages (up to 1000 keys each) one `computer/wipe` deletes under its
/// saves' prefix; the rest are the next call's.
const WIPE_PAGES_PER_CALL: usize = 10;
/// The Durable Object class a sealed own key names (`keys::scope`).
const SEAL_CLASS: &str = "Computer";
/// After a hand-over of its owed uses failed (its owner's ledger did not
/// answer), how long before a request tries again.
const USES_RETRY_MS: i64 = 60_000;
/// The `meta` keys of the months of uses it owes (its step 7):
/// `uses_owed:<month's index>`.
const USES_OWED: &str = "uses_owed:";
/// How long a connection's state, as Pipes said it, is believed: the
/// guest reads its credentials every few seconds, and asking WorkOS that
/// often is not ours to do. The person's own read of their connections
/// tells it at once (`computer/own-keys`), and so does each swap (what
/// Pipes answered for its token).
const STATES_TTL_MS: i64 = 60_000;
/// After WorkOS did not answer, its states are asked again no sooner.
const STATES_RETRY_MS: i64 = 10_000;
/// What its guest is told on its notices socket when its view changed.
const VIEW_CHANGED: &str = r#"{"type":"computer"}"#;

/// Agent fragments one computer runs.
const AGENTS_MAX: u64 = 16;
/// A ticket is spent within this, once.
const TICKET_TTL_MS: i64 = 2 * 60_000;
/// A browser's session on a computer's origin.
const SESSION_TTL_MS: i64 = 12 * 3_600_000;
/// Tickets and sessions kept at once (the oldest go first).
const TICKETS_MAX: u64 = 64;
const SESSIONS_MAX: u64 = 64;
/// The runtime's idle stop: only the safety net under the cell's own sleep
/// (spike S3: the container gets SIGTERM about 70 s past it).
const RUNTIME_IDLE_MS: i64 = fragment_core::computer::IDLE_MS + 10 * 60_000;
/// How long a start waits for the container to take an exec before it
/// restores into it.
const EXEC_READY_MS: i64 = 120_000;
/// A signalled guest exits within this (docs/computers.md: five seconds).
const EXIT_WAIT_MS: i64 = 5_000;
/// The markers the DO leaves in the container (docs/computers.md, "What
/// every image carries"): the restore gate's, and a save's hold, which the
/// guest reads as "claim no turn, and say `held` once nothing is claimed
/// and what you keep is copied" (docs/computers.md, "The hold").
/// A hold clears the last answer before it asks, so only an answer to it
/// counts. Each needs only `sh` (and its `test` and `printf`), `mkdir`,
/// `touch`, `rm` and `cat`, which every image carries. The hold's own is
/// `fragment_core::computer::hold_mark`, whose markers carry how long they
/// last (`MARKED_MS` from their write, on the guest's clock): one whose
/// removal is lost ends then, never retried.
const RESTORED_MARK: &str = "mkdir -p /run/computer && touch /run/computer/restored";
/// Releases the claim hold once home is copied (`home_saved`), leaving
/// `saving` in place while `/data/work` is backed up (FIN-1134).
const HOLD_UNMARK: &str = "rm -f /run/computer/hold /run/computer/held /run/computer/unheld";
/// Releases both the claim hold and `saving` once the save ends (or was
/// cancelled, or after a snapshot wake or a container that outlived its sleep).
const SAVE_UNMARK: &str = "rm -f /run/computer/hold /run/computer/held /run/computer/unheld /run/computer/saving";
const HELD_TEST: &str = "test -e /run/computer/held";
/// A disk's daemon's status (docs/computers.md, "A disk"), within
/// `DISK_STATUS_EXEC_MS`, every `DISK_DRAIN_EVERY_MS` while a sleep waits.
const DISK_STATUS: &str = "/usr/local/bin/fpac status";
const DISK_STATUS_EXEC_MS: i64 = 5_000;
const DISK_DRAIN_EVERY_MS: u64 = 500;
const _: () = assert!(SIZES_READ_MS + DISK_DRAIN_MS + DISK_STATUS_EXEC_MS + (DISK_DRAIN_EVERY_MS as i64) < HOLD_DEADLINE_MS, "a disk's wait, its measure and its last read too, fits a hold's deadline");
const HELD_READ: &str = "cat /run/computer/held";
/// A guest's word on a hold it has not answered (docs/computers.md, "The
/// hold"), read only once the hold's wait ran out, as logged.
const UNHELD_READ: &str = "cat /run/computer/unheld 2>/dev/null || true";
/// The read of it answers within this, or the hold's line says so.
const UNHELD_EXEC_MS: i64 = 5_000;
/// A read of its disk (`DISK_READ`) answers within this, or it is not read:
/// a start's, made before its guest is let go, is in the start's deadline.
const DISK_READ_MS: i64 = 5_000;
/// A read of its disk and of what its `/data` restores to (`sizes_read`:
/// `du` walks it, after an awake save whose backups just read it all)
/// answers within this, or it is not read. A walk of a 4 GB tree of 121,000
/// files took about a second; this is what an awake save's alarm leaves.
const SIZES_READ_MS: i64 = 30_000;
const _: () = assert!(fragment_core::computer::SIZES_LISTED_BY_S as i64 * 1000 + 5_000 <= SIZES_READ_MS, "a size summary's listing ends with time to spare in its read, its records read before it");
/// The image's check of what a start restored (docs/computers.md, "Data and
/// the restore gate"), when it carries one: run after the restore and
/// before the gate opens. Its exit `CHECK_UNUSABLE` says the save is
/// unusable; any other but 0 says the check itself failed.
const CHECK: &str = "test ! -x /usr/local/bin/computer-check || exec /usr/local/bin/computer-check";
const CHECK_EXEC_MS: i64 = 120_000;
const CHECK_UNUSABLE: i64 = 3;
/// What `/data`'s record leaves out (`fragment_core::computer::SAVED_DIRS`):
/// its work, a record of its own.
const WORK_LEFT_OUT: &str = "/work/";
/// The lever's failed saves at most at once (`fail-saves`).
const FAIL_SAVES_MAX: u32 = 100;
/// The lever's `hang-backups`: the guest's `sandbox-shim`, which its saves'
/// backups run, swapped for one that never answers, as a sick container's
/// (r4, r6), the real one kept beside it; and put back.
const SHIM_HANG: &str = "cd /usr/local/bin && { test -e sandbox-shim.real || cp sandbox-shim sandbox-shim.real; } && printf '#!/bin/sh\\nexec sleep 3600\\n' > sandbox-shim.hang && chmod +x sandbox-shim.hang && mv sandbox-shim.hang sandbox-shim";
const SHIM_UNHANG: &str = "cd /usr/local/bin && { test ! -e sandbox-shim.real || mv sandbox-shim.real sandbox-shim; }";
/// SIGSTOP: the lever's `alive-check` with `freeze` stops the guest's PID 1
/// once its container is up, so it never reads its view, as a dead one's
/// guest never does (#362).
const SIGSTOP: f64 = 19.0;
/// SIGKILL: what ends that stopped guest once its start is dead. Stopped,
/// it takes no SIGTERM, so a destroy waits out the runtime's own kill;
/// on a loaded host that ran past `DESTROY_MS` and refused the same wake's
/// next start (the e2e `computers` lane's #362 check). A dead guest that
/// is not stopped takes its destroy at once, as this one then does.
const SIGKILL: f64 = 9.0;
/// A marker's exec answers within this, or it failed: a sleep goes on
/// without its hold, a start fails.
const MARK_EXEC_MS: i64 = 30_000;
/// What an alarm's other events take beside those steps (its adopt, a
/// meter's flush, its owner told), each a call of about a second. Kept
/// free, not enforced: those calls take no bound of their own (the
/// ledger's `ask`, `principal::calls::Changed`), and one that hung would be
/// ended by the alarm's wall, its step then tried again.
const ALARM_OTHER_MS: i64 = 60_000;
/// A save's backups, its records one after the other, answer within this
/// together, or the save fails (entry.mjs's `Overdue`), as one that says so
/// does: the Sandbox SDK "never times out anything" (r4, r6: a sick
/// container's backup never returned, so its sleep never ended). It is
/// what an alarm leaves after a sleep's other steps, the most any save can
/// have. A 20 GB disk holds about 17 GB of a person's (a fresh computer
/// uses 2.4 GB), 10.8 GB saved at the 1.6 to 1 the largest save showed;
/// 577 saves over 1 GB on production moved 9 to 156 MB a second
/// (2026-10-27 to 11-03), so eight minutes would cut 18% of such a save's
/// tries and this cuts 6%, each tried again a minute later. A save bigger
/// or slower than an alarm allows needs saves that are not whole copies.
const BACKUPS_MS: i64 = ALARM_WALL_MS - ALARM_OTHER_MS - HOLD_STEPS_MS - MARK_EXEC_MS - FORGET_PASS_MS - STOP_STEPS_MS;
/// A start's restores, its save's records together, answer within this, or
/// the start failed (tried again, on the same save): what the start's own
/// deadline leaves after the waits around them (the container taking an
/// exec, the image's check, the disk's read, the gate's mark) and an
/// alarm's other events, so a slow restore fails as itself,
/// saying so, before the lifecycle fails the start unexplained, and a
/// start fits an alarm of its own (a retry's, or one owed after a sleep:
/// `Lifecycle::start_due`).
const RESTORE_MS: i64 = START_DEADLINE_MS - EXEC_READY_MS - CHECK_EXEC_MS - MARK_EXEC_MS - DISK_READ_MS - ALARM_OTHER_MS;
/// The lever's `slow-tell` waits at most this: a restart's request is held
/// no longer than a request's wait in the lane.
const SLOW_TELL_MAX_MS: u64 = 30_000;
/// A tell to its owner's open pages waits at most this. A call to their
/// list takes a few ms; past this the computer goes on without it, so a
/// slow or stuck owner never holds a start, a wake's answer or a sleep
/// (#1381), and a page that did not hear reads it again at its next change
/// or as it reconnects.
const TELL_MAX_MS: u64 = 3_000;
/// The lever's `stall-failing-start` waits at most this.
const STALL_FAILING_START_MAX_MS: u64 = 10 * 60_000;
/// The lever's `fail-starts` and `fail-takeover-destroys` count at most this.
const LEVER_FAILS_MAX: u32 = 10;
/// The lever's `clock` moves a computer's clock on by at most this at once:
/// longer than any deadline a test drives (a start's, 15 minutes), and a
/// day at most, so a slip in a test never puts it years ahead.
const CLOCK_MOVE_MAX_MS: u32 = 24 * 3_600_000;
/// A wait on a clock the lever may move (`wait_clock`) looks at it again
/// this often, so a move ends it within this.
const CLOCK_LOOK_MS: i64 = 100;
/// A pass of deletes of the records let go of (`forget`) ends within this:
/// an R2 delete answers in well under a second, and what a pass leaves is
/// the next save's, as a delete that failed is.
const FORGET_PASS_MS: i64 = 30_000;
/// A sleep's snapshot answers within what its steps' bound
/// (`SLEEP_STEPS_MS`) leaves once its hold and save are done, less the
/// stop's steps after it (`snapshot_ms`), or its sleep goes on without one
/// (its wake then restores the save): never less than this, the share a
/// hold and a save that took all of theirs leave it. A snapshot is
/// incremental: one after little changed takes 4–8 s, and the first after
/// a disk grew 27 s for 1 GB and about 85 s for 9 GB (preview, 2026-11-18),
/// so 30 s for every snapshot lost each one over about 1.5 GB.
const SNAPSHOT_MIN_MS: i64 = 30_000;
/// The most a sleep's snapshot is given: those measures (about 20 s and
/// 7.3 s a GB of new data) put a full 20 GB disk's first snapshot near
/// 165 s, and this is nearly twice it. Neither bound frees the container
/// sooner: the runtime's snapshot takes no signal, and holds it until it
/// ends. This one bounds how long a wake that came during the stop
/// (`owes_start`) waits for a sick one.
const SNAPSHOT_MAX_MS: i64 = 5 * 60_000;
/// A destroy, and the wait for `running` to fall after it, end within
/// this: the wait was 10 s, after a destroy whose own answer was awaited
/// for good.
const DESTROY_MS: i64 = 15_000;
/// A sleep's word to a container that outlived its destroy (its hold let
/// go) answers within this: one that took no destroy is likely sick, and
/// the stop is not held for it.
const UNMARK_EXEC_MS: i64 = 5_000;
/// A hold's steps (its mark, the wait for the guest's answer, the read of
/// its word) end within this, before the lifecycle's deadline for it.
const HOLD_STEPS_MS: i64 = MARK_EXEC_MS + HOLD_WAIT_MS + UNHELD_EXEC_MS;
/// A save's: the read of the held guest's answer, its backups, a pass of
/// deletes.
const SAVE_STEPS_MS: i64 = MARK_EXEC_MS + BACKUPS_MS + FORGET_PASS_MS;
/// A stop's steps after its snapshot: five seconds for the guest, its
/// destroy, a word to a container that outlived it.
const AFTER_SNAPSHOT_MS: i64 = EXIT_WAIT_MS + DESTROY_MS + UNMARK_EXEC_MS;
/// A sleep's end, its share of the sleep's steps: its snapshot's least,
/// and the steps after it; or, its save failed, its hold let go.
const STOP_STEPS_MS: i64 = {
    let stop = SNAPSHOT_MIN_MS + AFTER_SNAPSHOT_MS;
    if stop > MARK_EXEC_MS {
        stop
    } else {
        MARK_EXEC_MS
    }
};
/// An owner's sleep (`POST /api/computers/{id}/sleep`)
/// answers within the sum of its steps' bounds (docs/api.md), beside the
/// Durable Objects it tells (its owner's ledger, their open pages).
const SLEEP_STEPS_MS: i64 = HOLD_STEPS_MS + SAVE_STEPS_MS + STOP_STEPS_MS;
/// What a sleep's snapshot is given at `now_ms` (`SNAPSHOT_MIN_MS`), its
/// sleep's steps to end by `until_ms`.
fn snapshot_ms(until_ms: i64, now_ms: i64) -> i64 {
    (until_ms - now_ms - AFTER_SNAPSHOT_MS).clamp(SNAPSHOT_MIN_MS, SNAPSHOT_MAX_MS)
}
const _: () = assert!(HOLD_STEPS_MS < HOLD_DEADLINE_MS, "a hold reports before its deadline");
const _: () = assert!(SAVE_STEPS_MS < SAVE_DEADLINE_MS, "a save reports before its deadline, which then only catches a report its isolate lost");
const _: () = assert!(SNAPSHOT_MIN_MS < SNAPSHOT_MAX_MS && SNAPSHOT_MAX_MS + AFTER_SNAPSHOT_MS < SLEEP_STEPS_MS, "a sleep's snapshot is given more when its hold and save leave it room");
const _: () = assert!(SNAPSHOT_MAX_MS + AFTER_SNAPSHOT_MS < SLEEP_DEADLINE_MS, "a stop, its snapshot given the most, reports before its deadline");
const _: () = assert!(EXEC_READY_MS + RESTORE_MS + CHECK_EXEC_MS + DISK_READ_MS + MARK_EXEC_MS <= START_DEADLINE_MS && EXEC_READY_MS + DISK_READ_MS + MARK_EXEC_MS + ALIVE_MS < START_DEADLINE_MS, "a start's waits, its disk's read among them, fit its deadline");
const _: () = assert!(RESTORE_MS >= 9 * 60_000, "a restore of a full disk's save (17 GB at 31 MB/s; 5.7 GB took 147 s) is given nine minutes at least");
const _: () = assert!(START_DEADLINE_MS <= ALARM_WALL_MS && EXEC_READY_MS + RESTORE_MS + CHECK_EXEC_MS + DISK_READ_MS + MARK_EXEC_MS + ALARM_OTHER_MS <= ALARM_WALL_MS, "a start, its disk's read among its steps, and an alarm's other events fit an alarm of its own");
const _: () = assert!(SLEEP_STEPS_MS + ALARM_OTHER_MS <= ALARM_WALL_MS, "a sleep's steps, and an alarm's other events, fit the one alarm they run in");
const _: () = assert!(HOLD_STEPS_MS + SAVE_STEPS_MS + 3 * UNMARK_EXEC_MS + SIZES_READ_MS + ALARM_OTHER_MS <= ALARM_WALL_MS, "an awake save, its unhold past its home, before the read of its disk and /data and at its end, and that read fit the one alarm they run in");
const _: () = assert!(HOLD_DEADLINE_MS + SAVE_DEADLINE_MS + UNMARK_EXEC_MS + SIZES_READ_MS <= MARKED_MS, "an awake save's markers stand through its hold, its save, and the let-go and read after it");
const _: () = assert!(SAVE_STEPS_MS + UNMARK_EXEC_MS < SAVE_DEADLINE_MS, "an awake save, its unhold past its home among its steps, reports before its deadline");
const _: () = assert!(BACKUPS_MS >= 11 * 60_000, "a full disk's save (10.8 GB at 16.1 MB/s) is given eleven minutes at least");
const _: () = assert!(SLEEP_STEPS_MS <= 14 * 60_000, "docs/api.md: a sleep answers within 14 minutes");
const _: () = assert!(ALARM_WALL_MS + ALARM_OTHER_MS < ALARM_LATE_MS, "an alarm held up behind one alarm's run is on time, metered as it was");
/// A port number the platform proxies to.
const PORT_MAX: u16 = 65_535;
/// A port's request to a computer still starting is asked again after
/// this: one held-up try's destroy wait (`DESTROY_MS`).
const PORT_RETRY_MS: u64 = DESTROY_MS as u64;
/// Its bridge's screen port, where an agent's SimpleX routes are
/// (images/bridge simplex/http.rs): the operators' move calls them.
const SIMPLEX_PORT: u16 = 6080;
/// Awake intervals one flush sends (one is made every five minutes awake).
const METER_ROWS_MAX: u64 = 64;
/// The batches of its awake time a wipe's call sends before it marks the
/// computer (`settle_awake`); more, the next call goes on.
const SETTLE_BATCHES_MAX: u32 = 8;
/// Pages of its disk's objects (up to 1000 each) a count of what it keeps
/// lists, in one pass (`Count`): 100,000 objects, far past a disk's live
/// ones (FPAC's 16,384 live segments at most, 8 MiB each, and their map
/// pages) and what a day of rewrites leaves beside them, which the
/// platform's cleaner deletes. A disk with more is not counted that day
/// (logged), its time charged by the next count that lists it whole.
const STORED_LIST_PAGES: usize = 100;
/// A count of what it keeps, or the send of its row, that failed is tried
/// again this long after.
const STORED_RETRY_MS: i64 = 5 * 60_000;

#[derive(Clone, Copy)]
enum MetaKey {
    Id,
    Owner,
    Image,
    CreatedAt,
    Lifecycle,
    /// What the DO knows of its saves (`fragment_core::computer::Saves`):
    /// the newest saves of `/data` with their `DirectoryBackup` records
    /// (the authority on what a wake restores, handed back to restore and
    /// to delete them), the snapshot that caches the current one, what each
    /// start restored, its rollbacks, and the records let go of until their
    /// deletes worked. The one save kept before several
    /// were (the old `backup` key) is not read: a hard cut.
    Saves,
    /// Why the last wake was refused.
    Note,
    /// What its saves' failures say (`SaveNote`): a sleep that kept its
    /// container, or slept unsaved; gone once a save works.
    SaveNote,
    /// The test lever's saves still to fail (`fail-saves`).
    FailSaves,
    /// The test lever's bound on its saves' backups while its shim hangs
    /// (`hang-backups`), in ms.
    HangBackups,
    /// Until when its owner lets Finite diagnose it (FIN-1108, ms):
    /// `crate::diagnose`'s lines say what its agents did while so.
    DiagnoseUntil,
    /// What its guest last said of reaching what its agents need
    /// (`fragment_core::computer::reach::Reach`, JSON): its owner's notice.
    Reach,
    /// The test lever's check of its next start (`alive-check`): `{ms,
    /// freeze}`, taken by that start.
    AliveCheck,
    /// The owner's WorkOS user, once the registry named it
    /// (`workos_user`): `{owner, issuer, subject}`.
    WorkosUser,
    /// What it knows of the image its next start runs
    /// (`fragment_core::computer::Images`): the reference its pinned name
    /// stood for as it last looked, and the version its owner put off.
    Images,
    /// The version whose bridge last said it does SimpleX (`GET
    /// /api/computer?simplex=1`: `fragment_core::computer::does_simplex`).
    Simplex,
    /// What its XFTP relays carried on their UTC day (`fragment_core::relay`):
    /// `<day> <bytes>`.
    RelayDay,
    /// The test lever's slow owner notification for its next restart
    /// (`slow-tell`), in ms.
    SlowTell,
    /// The test lever's wait before a start's owner is told (`slow-start-tell`), in ms.
    SlowStartTell,
    /// Its disk's last fallback: `{generation, found, to}` (the fpac lever's).
    DiskFell,
    /// When its wipe first found its container gone (its disk's settle).
    WipeGone,
    /// When its disk's sleep first signalled its guest: `<generation> <ms>`
    /// (`fpac::flush_wait_ms` counts from it, its final flush awaited).
    DiskFlushing,
    /// How long a disk's start's sleep keeps its container for its final
    /// flush, as that start told its guest: `<generation> <ms>`.
    DiskFlushKept,
    /// The test lever's outage of its disk's route at its next stop
    /// (`fpac-refuse-at-stop`), in ms from that stop's signal: `<ms>`, or
    /// `<ms> pages` when only its gets of map pages are refused
    /// (`fpac-refuse-pages-at-stop`: its final checkpoint's loads).
    RefuseAtStop,
    /// The test lever's slow snapshot for its next sleep (`slow-snapshot`),
    /// in ms.
    SlowSnapshot,
    /// The test lever's bound on its next sleep's snapshot
    /// (`snapshot-bound`), in ms.
    SnapshotBound,
    /// The test lever's wait between a failing start's `StartFailing` and
    /// its destroy (`stall-failing-start`), in ms.
    StallFailingStart,
    /// The test lever's starts still to fail (`fail-starts`).
    FailStarts,
    /// The test lever's wait before a takeover's destroy (`stall-takeover`),
    /// in ms.
    StallTakeOver,
    /// The test lever's takeover destroys still to fail
    /// (`fail-takeover-destroys`).
    FailTakeOverDestroys,
    /// The rows from before the grants' move its agents' fragments had not
    /// taken when step 6 dropped them (`fragment_core::grants::Owed`): each
    /// handed over at its agent's next ask, then forgotten. None owed, no row.
    GrantsOwed,
    /// The test lever's hold on its saves (`hold-saves`): while set, each
    /// save waits before its backups until the lever lets it go.
    HoldSaves,
    /// The test lever's hold on its saves' work (`hold-work`, #1801's):
    /// while set, each save waits past its home's backup, before its
    /// work's, until the lever lets it go; `waiting` once one waits there.
    HoldWork,
    /// The test lever's wait in its next let-go of a hold (`stall-unhold`),
    /// between its look and its command, in ms.
    StallUnhold,
    /// The test lever's let-gos of a hold still to fail (`fail-unhold`),
    /// each before its command, as an `rm` that failed.
    FailUnhold,
    /// The test lever's save whose restore stops for want of room
    /// (`fail-restore`): its number.
    FailRestore,
    /// What takes its disk, as the read after its newest awake save found
    /// it (`fragment_core::computer::sizes_of`, `ComputerSizes`): a cache
    /// its owner's view shows, its own row so its saves' stay small.
    Sizes,
    /// The operators' moves of its agents' SimpleX links into doors of
    /// their own (docs/bridge.md, "SimpleX"), by agent: `{connector, door,
    /// step, moved, ticket, chat}`, kept until each is done or gone back.
    /// One `moved` is never started on its computer again (`simplexMoved`
    /// in its guest's view), whatever a save restored there says.
    SimplexMoves,
    /// A move onto a disk under way (moving.rs): the start whose stop runs
    /// it, `<generation>`. Its disk's route takes that life's heads.
    MoveLife,
    /// The move's disk's head, as the head's rules took it.
    MoveHead,
    /// Its moves that failed (`moving::TRIES_MAX` at most).
    MoveTries,
    /// A move's try may have left objects under its disk's prefix: the
    /// next try deletes them first, and a wipe does.
    MoveLeftovers,
    /// When it moved onto its disk (ms): its saves from before go a week on.
    MovedAt,
    /// The test lever `fpac-move-fail`: the step its next move fails at.
    MoveFail,
    /// A move's step under way and when the move began
    /// (`fragment_core::computer::moving::write_step`): its stop stays open
    /// while it is kept.
    MoveStep,
    /// What it last counted of what it keeps in the bucket, and the row
    /// that count left owed to its owner's ledger (`fragment_core::computer::Stored`).
    Stored,
    /// What its disk's writes were charged up to, and its row owed
    /// (`fragment_core::computer::written::Written`, a text of its own).
    Written,
    /// The test lever's age floor for its disk's cleaner (`clean-age`), in ms:
    /// a test fleet's disk has nothing a day old.
    CleanAge,
    /// When its alarm last asked its disk's cleaner for a pass (ms, on its
    /// clock): one a day at most (`clean_due`).
    Cleaned,
    /// The epoch it last minted for its disk's compaction, a life of the
    /// platform's own (`compact_ask`): it alone may post a head while none
    /// runs, until a start comes after it (`fpac::poster`).
    Compacting,
    /// How far the test lever `clock` moved its clock on from real time,
    /// in ms (`ComputerCell::now`). Only ever grows; read on a local test
    /// fleet alone.
    Clock,
}

impl MetaKey {
    fn key(self) -> &'static str {
        match self {
            MetaKey::Id => "id",
            MetaKey::Owner => "owner",
            MetaKey::Image => "image",
            MetaKey::CreatedAt => "created_at",
            MetaKey::Lifecycle => "lifecycle",
            MetaKey::Saves => "saves",
            MetaKey::Note => "note",
            MetaKey::SaveNote => "save_note",
            MetaKey::FailSaves => "fail_saves",
            MetaKey::HangBackups => "hang_backups",
            MetaKey::DiagnoseUntil => "diagnose_until",
            MetaKey::Reach => "reach",
            MetaKey::AliveCheck => "alive_check",
            MetaKey::WorkosUser => "workos_user",
            MetaKey::Images => "images",
            MetaKey::Simplex => "simplex",
            MetaKey::RelayDay => "relay_day",
            MetaKey::SlowTell => "slow_tell",
            MetaKey::SlowStartTell => "slow_start_tell",
            MetaKey::DiskFell => "disk_fell",
            MetaKey::WipeGone => "wipe_gone",
            MetaKey::DiskFlushing => "disk_flushing",
            MetaKey::DiskFlushKept => "disk_flush_kept",
            MetaKey::RefuseAtStop => "refuse_at_stop",
            MetaKey::SlowSnapshot => "slow_snapshot",
            MetaKey::SnapshotBound => "snapshot_bound",
            MetaKey::StallFailingStart => "stall_failing_start",
            MetaKey::FailStarts => "fail_starts",
            MetaKey::StallTakeOver => "stall_take_over",
            MetaKey::FailTakeOverDestroys => "fail_take_over_destroys",
            MetaKey::GrantsOwed => "grants_owed",
            MetaKey::HoldSaves => "hold_saves",
            MetaKey::HoldWork => "hold_work",
            MetaKey::StallUnhold => "stall_unhold",
            MetaKey::FailUnhold => "fail_unhold",
            MetaKey::FailRestore => "fail_restore",
            MetaKey::Sizes => "sizes",
            MetaKey::SimplexMoves => "simplex_moves",
            MetaKey::MoveLife => "move_life",
            MetaKey::MoveHead => "move_head",
            MetaKey::MoveTries => "move_tries",
            MetaKey::MoveLeftovers => "move_leftovers",
            MetaKey::MovedAt => "moved_at",
            MetaKey::MoveFail => "move_fail",
            MetaKey::MoveStep => "move_step",
            MetaKey::Stored => "stored",
            MetaKey::Written => "written",
            MetaKey::CleanAge => "clean_age",
            MetaKey::Cleaned => "cleaned",
            MetaKey::Compacting => "compacting",
            MetaKey::Clock => "clock",
        }
    }
}

/// A computer's clock (`ComputerCell::clock`), as a task of its own holds
/// it (a count of what it keeps, a hand-over of its uses): its offset from
/// real time, which only the lever moves.
#[derive(Clone, Copy)]
struct Clock {
    offset_ms: i64,
}

impl Clock {
    fn now(self) -> i64 {
        js::now_ms() + self.offset_ms
    }

    /// `real`, a time another object gave (real time, as every object but
    /// this keeps), on this clock: what it compares that time with reads it
    /// so. Taken with the offset as it stands, a time from before a later
    /// move reads later than it was, never earlier: a record's wake is
    /// owed, not taken up; an export waits for a newer save, not an older.
    fn own(self, real: i64) -> i64 {
        real + self.offset_ms
    }

    /// `meter`, as its owner's ledger is handed it: its rows' times (on
    /// this clock) less the lever's offset, so the ledger's own checks of
    /// time (`CLOCK_SKEW_MS`, a row's month) read real time, as every
    /// other object keeps. Its references keep this clock's times: names,
    /// which nothing compares. A row taken before a later move reads
    /// earlier than it was, never later. Its batch is named by the offset
    /// too, as `awake_batch` names a guarded one: a batch sent again after
    /// a move is another batch, never one id with another body (which the
    /// ledger refuses for good, so its rows would stay queued); its rows'
    /// references charge each once. With no offset, the batch as it was.
    fn real(self, mut meter: Meter) -> Meter {
        if self.offset_ms == 0 {
            return meter;
        }
        for row in &mut meter.rows {
            row.at_ms -= self.offset_ms;
        }
        meter.batch = format!("{}:clock{}", meter.batch, self.offset_ms);
        meter
    }
}

/// What a start restores, as it was chosen at its beginning.
struct Planned {
    plan: Restore,
    /// The pinned image's name, and its reference now (what the start runs).
    image: String,
    reference: Option<String>,
    /// The save it restores (its records), when there is one.
    save: Option<Save>,
    /// How long it waits for its guest to read its view before it is up: a
    /// start from a snapshot's (`ALIVE_MS`, #362), or the lever's.
    alive_ms: Option<i64>,
    /// The lever's `alive-check` with `freeze`: its guest stopped as it starts.
    freeze: bool,
    /// What its start's line says it restores (`start_line`).
    facts: Facts,
}

/// The heads a disk's start was handed (`Computer::disk_handed`): its
/// generation, the head and the one before it, and what its guest found of
/// the head it could not mount.
type Handed = (u64, Option<fpac::Head>, Option<fpac::Head>, fpac::Unopened);

/// A computer's disk row (`Computer::disk`).
#[derive(Debug, Clone, Copy)]
struct DiskRow {
    volume: u64,
    head: Option<fpac::Head>,
    back: Option<fpac::Head>,
    slept_unshipped: Option<u64>,
    /// A life of this disk came up (its guest ran): what it holds is
    /// someone's, never started over.
    came_up: bool,
}

/// Why a start did not come up.
enum Unstarted {
    /// The container, the runtime or the platform failed: it may pass.
    Failed(CellError),
    /// The save it restored never will (its archive is gone or altered).
    Unusable(String),
    /// The save's restore found no room on its disk
    /// (`fragment_core::computer::restore_found_no_room`).
    NoRoom(String),
    /// It came up, and its guest never read its view within its wait: a
    /// container Cloudflare restored from a snapshot dead (#362), answered
    /// as a snapshot that would not start.
    Dead(String),
    /// Overtaken as it started (entry.mjs `start`: a start after it, or a
    /// destroy begun meanwhile, a sleep's or a wipe's): nothing of it ran
    /// but what that destroy ends, and nothing it would restore is at
    /// fault. Answered as a start held up (`StartBlocked`: made again, no
    /// strike, when its lifecycle still wants it; nothing once it moved on),
    /// its snapshot kept.
    Overtaken,
}

impl From<CellError> for Unstarted {
    fn from(e: CellError) -> Unstarted {
        Unstarted::Failed(e)
    }
}

// exported by the Computer's own module's build alone (lib.rs, "One Worker,
// several Wasm modules")
#[cfg_attr(feature = "computer", durable_object)]
pub struct ComputerCell {
    state: State,
    raw: JsValue,
    cfg: &'static crate::config::Computer,
    env: Env,
    /// Whether this isolate has taken the computer over: looked for a
    /// container an earlier one left running (lesson 6: `adopt`), and done
    /// what that look asked. Set only once it has.
    adopted: std::cell::Cell<bool>,
    /// Held while this isolate takes the computer over (`take_over`): an
    /// event that comes meanwhile waits for it, never acting on a lifecycle
    /// whose takeover is still destroying a container (a second review on
    /// #1079: a deadline's alarm applied during that destroy failed the
    /// start for good, its container left running).
    taking_over: futures_util::lock::Mutex<()>,
    /// One hold marker command at a time (`hold`, `unhold`): a touch waits
    /// for a let-go in flight, so a let-go never lands after a newer touch;
    /// a let-go never waits for a touch in flight, whose answer lets go
    /// again if its sleep was cancelled (`Lifecycle`'s late `Held`).
    /// The same turn orders a start's let-go of its snapshot's hold and
    /// an awake save's let-go past its home (#1378).
    marking: futures_util::lock::Mutex<()>,
    /// What the newest save left out (its held guest's patterns): the read
    /// of `/data` after an awake save (`read_disk`) leaves the same out of
    /// what a restore writes. In memory only: a read with none counts all.
    left_out: RefCell<Vec<String>>,
    /// The owner's connections' states as Pipes last said them, and until
    /// when they are believed (`STATES_TTL_MS`). In memory only. What the
    /// guest's view lists, and what a swap may use: a token is asked of
    /// Pipes for each swap of a connection these say is connected.
    states: RefCell<Option<(BTreeMap<String, ProviderState>, i64)>>,
    /// Believed with them: the owner's accounts at each connection that
    /// takes several (its row's `accounts_max`), in their list's order,
    /// which a swap chooses its agent's from (`connection_accounts::chosen`).
    accounts: RefCell<BTreeMap<String, Vec<Held>>>,
    /// How many times the owner's reads (and disconnects) told it their
    /// states (`computer/own-keys`): a read of its own begun before one
    /// answers older states, and does not draw over them.
    states_told: std::cell::Cell<u64>,
    /// Whether the states it holds are the nothing a failed read of them
    /// left (`connection_states`): the guest's view says it is partial.
    states_failed: std::cell::Cell<bool>,
    /// Its owner was wiped (`wiped`'s row, read as it starts, or set by
    /// the wipe): no write lands, and it answers as no computer.
    wiped: std::cell::Cell<bool>,
    /// When its guest last read its own view (`computer/guest`): what a
    /// start that waits for its guest waits for (`alive`). In memory only:
    /// a start and its guest's reads are one isolate's.
    heard_ms: std::cell::Cell<Option<i64>>,
    /// Its disk's start under way found its head would not mount, as its
    /// guest said (`computer/disk-unusable`): that start's generation, why,
    /// and whether its device was blank. In memory only, as `heard_ms`.
    disk_unusable: RefCell<Option<(u64, String, fpac::Unopened)>>,
    /// Its disk's sleep's wait, for its stop's line: the generation, what
    /// its daemon said last, and how long it waited. In memory only.
    disk_drained: RefCell<Option<(u64, Option<fpac::Status>, i64)>>,
    /// The heads its disk's start was handed (the head it opens from, and
    /// the one before it), its generation, and, once its guest found the
    /// head would not open, whether its device was blank: what its fallback
    /// is decided from (`fpac::fallback`). In memory only.
    disk_handed: RefCell<Option<Handed>>,
    /// Its start under way, and the wake asked it answers, for that start's
    /// log line (`start_line`). In memory only: a line its isolate took
    /// with it is not written.
    starts: RefCell<Starts>,
    /// Its XFTP relays open now (`fragment_core::relay::Leases`). In memory
    /// only: a restart forgets them, and they lapse on their own bounds.
    relays: RefCell<fragment_core::relay::Leases>,
    /// The hosts its egress catches, as its running start's `arm` set them
    /// (its generation's): a guest's read of its view arms again when its
    /// agents' Vault secrets name a host more. In memory only: a new
    /// isolate arms again at the next read.
    armed: RefCell<Option<(u64, Vec<String>)>>,
    /// Until when its disk's route refuses, as R2 down would, and whether
    /// only its gets of map pages (the levers `fpac-refuse-at-stop` and
    /// `fpac-refuse-pages-at-stop`, from a stop's signal). In memory only.
    refuse_until: std::cell::Cell<Option<(i64, bool)>>,
    /// Its schema as it started (schema.rs): ready, or refused.
    schema: crate::schema::Schema,
    /// When its owner's next look hands over the uses it owes
    /// (`uses_later`): at once in a new activation; never again once one ran
    /// (a lever's plant asks again); a minute on after one failed. In memory
    /// only, shared with the task that hands them over.
    uses_due_ms: Rc<std::cell::Cell<i64>>,
    /// The e2e's lever `fail-read`: how many more reads of its SimpleX
    /// move records marked moved fail, as a computer gone unreachable once
    /// its core stopped would. In memory only.
    failing_reads: std::cell::Cell<u32>,
    /// The e2e's lever `fail-set`: the step, and how many more sets to it fail.
    failing_sets: RefCell<(String, u32)>,
    /// A pass of a move onto a disk runs in this isolate now (moving.rs):
    /// a stop asked meanwhile finds it under way. In memory only: the
    /// move's own state is meta (`MoveStep`), which any isolate goes on with.
    moving: std::cell::Cell<bool>,
    /// Its storage's turn is under way: a count of what it keeps in the
    /// bucket (`count_task`), or its disk's cleaner's pass, which follows
    /// its alarm's count in the same turn (`count_stored_later`) or is the
    /// lever's own. One at a time, so no pass deletes while a count lists.
    counting: Rc<std::cell::Cell<bool>>,
    /// A count of what it keeps, or the send of its row, that failed (its
    /// owner's ledger did not answer, the bucket's listing failed) is tried
    /// again no sooner than this (`stored_due`). In memory only: a new
    /// activation tries at once.
    stored_retry_ms: Rc<std::cell::Cell<i64>>,
    /// Its clock's offset from real time (`MetaKey::Clock`), as this
    /// isolate read it or the lever moved it (`clock`): none until read.
    clock_offset: std::cell::Cell<Option<i64>>,
    /// The wake notices its guest had no socket of its running start open
    /// to hear (`send_notice`), said as the next opens (`notices_socket`).
    /// In memory only, as a start and its guest's reads are one
    /// isolate's: one an isolate took with it costs its guest only the
    /// wait for the read of every chat that opening makes.
    unheard: RefCell<fragment_core::computer::Unheard>,
}

#[cfg(feature = "computer")]
impl DurableObject for ComputerCell {
    fn new(state: State, env: Env) -> Self {
        let raw: JsValue = state._inner().into();
        let state = State::from(raw.clone().unchecked_into::<worker_sys::DurableObjectState>());
        let sql = state.storage().sql();
        let schema = crate::schema::Schema::start(&raw, sql.clone(), &fragment_core::migrate::COMPUTER, &state.id().to_string());
        let wiped = schema.wiped(&sql);
        let cfg = crate::config::Computer::from_env(&env);
        ComputerCell {
            state,
            raw,
            cfg,
            env,
            adopted: std::cell::Cell::new(false),
            taking_over: futures_util::lock::Mutex::new(()),
            marking: futures_util::lock::Mutex::new(()),
            left_out: RefCell::default(),
            states: RefCell::default(),
            accounts: RefCell::default(),
            states_told: std::cell::Cell::new(0),
            states_failed: std::cell::Cell::new(false),
            wiped: std::cell::Cell::new(wiped),
            heard_ms: std::cell::Cell::new(None),
            disk_unusable: RefCell::new(None),
            disk_drained: RefCell::new(None),
            disk_handed: RefCell::new(None),
            starts: RefCell::default(),
            armed: RefCell::new(None),
            refuse_until: std::cell::Cell::new(None),
            relays: RefCell::default(),
            schema,
            uses_due_ms: Rc::new(std::cell::Cell::new(0)),
            failing_reads: std::cell::Cell::new(0),
            failing_sets: RefCell::default(),
            moving: std::cell::Cell::new(false),
            counting: Rc::new(std::cell::Cell::new(false)),
            stored_retry_ms: Rc::new(std::cell::Cell::new(0)),
            clock_offset: std::cell::Cell::new(None),
            unheard: RefCell::default(),
        }
    }

    async fn fetch(&self, req: Request) -> Result<Response> {
        if let Some(refused) = crate::routed::refused(&req, &self.cfg.deploy_id)? {
            return Ok(refused);
        }
        if let Some(probed) = crate::routed::probed(&req, &self.schema)? {
            return Ok(probed);
        }
        match self.route(req).await {
            Ok(r) => Ok(r),
            Err(e) => e.response(),
        }
    }

    async fn alarm(&self) -> Result<Response> {
        if self.schema.refused_alarm(&self.state, None).await? {
            return Response::ok("");
        }
        if self.wiped.get() {
            return Response::ok("");
        }
        let made = self.meta(MetaKey::Id).map(|id| id.is_some());
        if made.as_ref().is_ok_and(|made| *made) {
            // what it keeps in the bucket, when due: a task of its own, so
            // the alarm its events set is theirs or the count's next
            self.count_stored_later();
            if let Err(e) = self.drive(Event::Alarm).await {
                self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "failed": "alarm", "error": e.code }), json!({ "message": e.message }));
            }
        }
        // a made computer always has an alarm after one (its lifecycle's, or
        // its count's, every day): one whose events, or whose read of itself,
        // failed before any was set gets one in `TAKE_OVER_RETRY_MS`, which
        // drives them again (Codex on #1597)
        let unarmed = match &made {
            Err(_) => true,
            Ok(true) => !self.wiped.get() && self.state.storage().get_alarm().await?.is_none(),
            Ok(false) => false,
        };
        if unarmed {
            self.alarm_by(self.now() + TAKE_OVER_RETRY_MS).await.map_err(|e| worker::Error::RustError(e.message))?;
        }
        if let Err(e) = made {
            console_error!("computer alarm: its id unread, again in {TAKE_OVER_RETRY_MS} ms: {:?}", e.code);
        }
        Response::ok("")
    }

    async fn websocket_message(&self, ws: WebSocket, message: WebSocketIncomingMessage) -> Result<()> {
        // the keepalive says nothing the cell needs; a ping is answered
        if let WebSocketIncomingMessage::String(s) = message {
            if crate::json_text::<Value>(&s).is_ok_and(|v| v["type"] == "ping") {
                ws.send_with_str(r#"{"type":"pong"}"#)?;
            }
        }
        Ok(())
    }

    async fn websocket_close(&self, ws: WebSocket, code: usize, reason: String, _clean: bool) -> Result<()> {
        let code = if code == 1005 || code == 1006 { 1000 } else { code as u16 };
        let _ = ws.close(Some(code), Some(reason));
        self.keepalive_closed(&ws).await;
        Ok(())
    }

    async fn websocket_error(&self, ws: WebSocket, _error: worker::Error) -> Result<()> {
        // closed here too, so the keepalives held open count it no more
        let _ = ws.close(Some(1011), None::<&str>);
        self.keepalive_closed(&ws).await;
        Ok(())
    }
}

/// What it last counted of what it keeps in the bucket (`Stored`): none
/// counted when it has no row, or one this release does not read (logged),
/// so its next count starts afresh and charges nothing for the time before
/// it. A read that failed is an error: never taken for none, which a write
/// after it would put over a count and its rows owed.
fn stored_of(sql: &SqlStorage) -> CellResult<Stored> {
    let rows: Vec<Value> = sql.exec("SELECT value FROM meta WHERE key = ?", vec![MetaKey::Stored.key().into()])?.to_array()?;
    let Some(text) = rows.first().and_then(|r| r["value"].as_str()) else { return Ok(Stored::default()) };
    Ok(Stored::read(text).unwrap_or_else(|| {
        console_error!("computer stored: an unread count, counted afresh: {text}");
        Stored::default()
    }))
}

/// Its count kept, unless it was wiped since: a wipe's mark refuses it, in
/// the one statement, and the task stops there, sending nothing it did not
/// keep (a task of its own outlives no wipe's record).
fn set_stored_of(sql: &SqlStorage, stored: &Stored) -> CellResult<()> {
    let written = sql.exec(
        "INSERT INTO meta (key, value) SELECT ?, ? WHERE NOT EXISTS (SELECT 1 FROM wiped) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        vec![MetaKey::Stored.key().into(), stored.text().into()],
    )?;
    if written.rows_written() == 0 {
        return Err(wiped_computer());
    }
    Ok(())
}

/// Sends the row `stored` owes to `owner`'s ledger, and forgets it once the
/// ledger has it, charged now or before, or refused for good (logged: a
/// refusal changed nothing there). A ledger that did not answer keeps it
/// owed, sent again `STORED_RETRY_MS` later (`stored_due`). Its row's
/// time in real time (`Clock::real`).
async fn send_stored(env: &Env, sql: &SqlStorage, id: &str, owner: &str, mut stored: Stored, clock: Clock) -> CellResult<Stored> {
    let Some(batch) = stored.owed_batch(id).map(|b| clock.real(b)) else { return Ok(stored) };
    match crate::ledger::ask(env, owner, &batch).await {
        Ok(metered) if metered.refused.is_empty() => {}
        Ok(metered) => console_error!("computer stored: {} refused: {:?}", batch.batch, metered.refused.first().map(|r| &r.why)),
        Err(e) if e.refused.is_some() => console_error!("computer stored: {} refused: {:?}", batch.batch, e.code),
        Err(e) => return Err(e.into()),
    }
    stored.took();
    set_stored_of(sql, &stored)?;
    Ok(stored)
}

/// Its meta row `k`, through `sql` (the object's own handle, or a task's).
fn meta_of(sql: &SqlStorage, k: MetaKey) -> CellResult<Option<String>> {
    let rows: Vec<Value> = sql.exec("SELECT value FROM meta WHERE key = ?", vec![k.key().into()])?.to_array()?;
    Ok(rows.first().and_then(|r| r["value"].as_str()).map(str::to_string))
}

/// Its lifecycle, through `sql`, and whether it was read from the flags a
/// release before FIN-395 C kept (`ComputerCell::lifecycle` says so).
fn lifecycle_of(sql: &SqlStorage) -> CellResult<(Lifecycle, bool)> {
    match meta_of(sql, MetaKey::Lifecycle)? {
        Some(text) => Lifecycle::read(&text).map_err(|e| CellError::host(format!("the stored lifecycle: {e}"))),
        None => Ok((Lifecycle::new(), false)),
    }
}

/// Its disk (docs/computers.md, "A disk"; Computer step 10), when it is on
/// one: its volume, its head, the head before its newest life's, and what
/// its last sleep left unshipped. A row whose head is half there is
/// corruption, never read as a head.
fn disk_of(sql: &SqlStorage) -> CellResult<Option<DiskRow>> {
    let rows: Vec<Value> = sql
        .exec(
            "SELECT volume_bytes, head_epoch, head_ck_epoch, head_ck_seq, head_ck_sum, head_clean, back_epoch, back_ck_epoch, back_ck_seq, back_ck_sum, back_clean, slept_unshipped, came_up FROM disk WHERE id = 0",
            vec![],
        )?
        .to_array()?;
    let Some(r) = rows.first() else { return Ok(None) };
    let head_of = |p: &str| -> CellResult<Option<fpac::Head>> {
        let Some(epoch) = r[format!("{p}_epoch")].as_u64() else { return Ok(None) };
        let ck = (r[format!("{p}_ck_epoch")].as_u64(), r[format!("{p}_ck_seq")].as_u64(), r[format!("{p}_ck_sum")].as_str());
        let checkpoint = match ck {
            (None, None, None) => None,
            (Some(epoch), Some(seq), Some(sum)) => {
                let mut s = [0u8; 32];
                hex::decode_to_slice(sum, &mut s).map_err(|_| CellError::host(format!("its disk's {p} names a checkpoint sum that is not one")))?;
                Some(fpac::CheckpointRef { epoch, seq, sum: s })
            }
            _ => return Err(CellError::host(format!("its disk's {p} names half a checkpoint"))),
        };
        let head = fpac::Head { epoch, checkpoint, clean: r[format!("{p}_clean")].as_i64() == Some(1) };
        // stored only as `decide` took it: it reads back as one spelling
        assert_eq!(fpac::Head::decode(&head.encode()), Some(head), "a stored head is a head");
        Ok(Some(head))
    };
    let volume = r["volume_bytes"].as_u64().ok_or_else(|| CellError::host("its disk names no volume"))?;
    Ok(Some(DiskRow { volume, head: head_of("head")?, back: head_of("back")?, slept_unshipped: r["slept_unshipped"].as_u64(), came_up: r["came_up"].as_i64() == Some(1) }))
}

/// Its disk's head and the head before its newest life's, written, unless
/// it was wiped since (as `set_written_of`).
fn set_disk_heads_of(sql: &SqlStorage, head: Option<&fpac::Head>, back: Option<&fpac::Head>) -> CellResult<()> {
    let mut binds = Vec::with_capacity(10);
    for h in [head, back] {
        let ck = h.and_then(|h| h.checkpoint);
        binds.push(h.map_or(SqlStorageValue::Null, |h| SqlStorageValue::from(h.epoch as i64)));
        binds.push(ck.map_or(SqlStorageValue::Null, |c| SqlStorageValue::from(c.epoch as i64)));
        binds.push(ck.map_or(SqlStorageValue::Null, |c| SqlStorageValue::from(c.seq as i64)));
        binds.push(ck.map_or(SqlStorageValue::Null, |c| SqlStorageValue::from(hex::encode(c.sum))));
        binds.push(SqlStorageValue::from(i64::from(h.is_some_and(|h| h.clean))));
    }
    let set = sql.exec(
        "UPDATE disk SET head_epoch = ?, head_ck_epoch = ?, head_ck_seq = ?, head_ck_sum = ?, head_clean = ?, back_epoch = ?, back_ck_epoch = ?, back_ck_seq = ?, back_ck_sum = ?, back_clean = ? WHERE id = 0 AND NOT EXISTS (SELECT 1 FROM wiped)",
        binds,
    )?;
    if set.rows_written() == 0 {
        return Err(wiped_computer());
    }
    Ok(())
}

/// A head its disk's life `epoch` posts: the running life's (cell/fpac.mjs,
/// through `ComputerEgress::disk_head`), or, while none runs, its
/// compaction's (`compact_within`), until a start comes after it
/// (`fpac::poster`, the one rule for both). Taken by the head's rules
/// against the stored one. A new life's first head keeps the one before as
/// `back` (what a start falls back to past a head that will not mount); a
/// later head of the same life moves only the head. Answers `{answer}` or
/// `{refused, status}`.
fn take_head(sql: &SqlStorage, epoch: u64, line: &str) -> CellResult<Value> {
    let refused = |why: &str, status: u16| Ok(json!({ "refused": why, "status": status }));
    let Some(disk) = disk_of(sql)? else { return refused("this computer is on no disk", 404) };
    let Some(proposed) = fpac::Head::decode(line) else { return refused("a malformed head", 400) };
    // the poster's life is its props' (the start's) or its minted epoch, the
    // head's its own word: both must be the life that may post now
    let (life, _) = lifecycle_of(sql)?;
    let compacting = meta_of(sql, MetaKey::Compacting)?.and_then(|e| e.parse::<u64>().ok());
    if fpac::poster(life.running(), life.generation(), compacting) != Some(epoch) || proposed.epoch != epoch {
        return refused("only the running life posts a head", 409);
    }
    match fpac::decide(disk.head.as_ref(), epoch, &proposed) {
        fpac::Decision::Take => {
            let back = match disk.head {
                Some(h) if h.epoch < proposed.epoch => Some(h),
                Some(_) => disk.back,
                None => None,
            };
            set_disk_heads_of(sql, Some(&proposed), back.as_ref())?;
            assert_eq!(disk_of(sql)?.and_then(|d| d.head), Some(proposed), "the head taken is the head stored");
            Ok(json!({ "answer": "taken" }))
        }
        fpac::Decision::Same => Ok(json!({ "answer": "same" })),
        fpac::Decision::Refuse(why) => refused(why, 409),
    }
}

/// What its disk's writes were charged up to (`Written`): none when it has
/// no row, or one this release does not read (logged), so its next count
/// starts afresh and charges nothing. A read that failed is an error.
fn written_of(sql: &SqlStorage) -> CellResult<Option<Written>> {
    let rows: Vec<Value> = sql.exec("SELECT value FROM meta WHERE key = ?", vec![MetaKey::Written.key().into()])?.to_array()?;
    let Some(text) = rows.first().and_then(|r| r["value"].as_str()) else { return Ok(None) };
    Ok(Written::read(text).or_else(|| {
        console_error!("computer written: an unread row, counted afresh: {text}");
        None
    }))
}

/// Its disk's writes as charged kept, unless it was wiped since (as
/// `set_stored_of`).
fn set_written_of(sql: &SqlStorage, written: &Written) -> CellResult<()> {
    let kept = sql.exec(
        "INSERT INTO meta (key, value) SELECT ?, ? WHERE NOT EXISTS (SELECT 1 FROM wiped) ON CONFLICT (key) DO UPDATE SET value = excluded.value",
        vec![MetaKey::Written.key().into(), written.text().into()],
    )?;
    if kept.rows_written() == 0 {
        return Err(wiped_computer());
    }
    Ok(())
}

/// Sends the row its disk's writes owe to `owner`'s ledger, and forgets it
/// once the ledger has it, charged now or before, or refused for good
/// (logged); a ledger that did not answer keeps it owed (as `send_stored`,
/// its row's time in real time).
async fn send_written(env: &Env, sql: &SqlStorage, id: &str, owner: &str, clock: Clock) -> CellResult<()> {
    let Some(mut written) = written_of(sql)? else { return Ok(()) };
    let Some(batch) = written.owed_batch(id).map(|b| clock.real(b)) else { return Ok(()) };
    match crate::ledger::ask(env, owner, &batch).await {
        Ok(metered) if metered.refused.is_empty() => {}
        Ok(metered) => console_error!("computer written: {} refused: {:?}", batch.batch, metered.refused.first().map(|r| &r.why)),
        Err(e) if e.refused.is_some() => console_error!("computer written: {} refused: {:?}", batch.batch, e.code),
        Err(e) => return Err(e.into()),
    }
    written.took();
    set_written_of(sql, &written)
}

/// What a count reads of its computer before it awaits anything
/// (`ComputerCell::count_task`).
struct Count {
    /// Its disk's prefix, when it is on one.
    disk: Option<String>,
    saves_bytes: u64,
    /// Its computer's clock, which its count's time reads.
    clock: Clock,
    /// How long after a newer life a life's writes settle
    /// (`written::SETTLE_MS`; a test fleet's `clean-age`, less).
    settle_ms: i64,
    /// Its newest start: every life before it was followed by a newer one,
    /// whether or not that one wrote.
    began: u64,
}

impl Count {
    /// The count itself: its saves', and its disk's as the bucket lists them
    /// in one pass (`STORED_LIST_PAGES`, `STORED_LIST_MS`). A disk that does
    /// not fit it is not counted this time: its count's time moves on
    /// nothing but the whole of it.
    async fn counted(&self, env: &Env, sql: &SqlStorage, mut stored: Stored) -> CellResult<Stored> {
        // its disk's objects by life, FPAC's names alone: what each life wrote
        let mut lives = Vec::new();
        let mut by_life = |name: &str, size: u64| {
            if let Some(epoch) = fpac::object_epoch(name) {
                written::Life::add(&mut lives, epoch, size);
            }
        };
        let disk = match &self.disk {
            // the listing's own bound is real time, as js.rs reads it
            Some(prefix) => js::blob_bytes_under(env, js::BLOBS, prefix, STORED_LIST_PAGES, js::now_ms() + STORED_LIST_MS, &mut by_life)
                .await?
                .ok_or_else(|| CellError::host(format!("its disk was not listed whole in one pass ({STORED_LIST_PAGES} pages, {STORED_LIST_MS} ms): not counted this time")))?,
            None => 0,
        };
        let now = self.clock.now();
        stored.count(now, self.saves_bytes, disk);
        set_stored_of(sql, &stored)?;
        // and what its disk's lives wrote since the last count, from the same
        // listing (none with no disk listed), from its row as it is now: a
        // row owed sent before the listing is taken (Codex on PR 4)
        if self.disk.is_some() {
            set_written_of(sql, &Written::count_settling(written_of(sql)?.as_ref(), &lives, now, self.settle_ms, self.began))?;
        }
        Ok(stored)
    }
}

/// Tells `owner`'s open pages to read their computers again
/// (`principal::calls::Changed`), within `TELL_MAX_MS`: best effort.
async fn tell_changed(env: &Env, owner: &str) -> Result<(), String> {
    let told = crate::principal::ask(env, owner, &crate::principal::calls::Changed {});
    let bound = Delay::from(std::time::Duration::from_millis(TELL_MAX_MS));
    match futures_util::future::select(Box::pin(told), Box::pin(bound)).await {
        futures_util::future::Either::Left((Ok(()), _)) => Ok(()),
        futures_util::future::Either::Left((Err(e), _)) => Err(e.message),
        futures_util::future::Either::Right(_) => Err(format!("no answer in {TELL_MAX_MS} ms: gone on without it")),
    }
}

/// Its disk's cleaner's pass (`ComputerCell::clean_due`), after its count's
/// attempt, waited on `STORED_CLEAN_MS` at most, apart from the count's
/// bound. One that failed, or was not answered in time, changes nothing
/// here: the next day's pass plans again. A health line: the computer's
/// id, what the pass counted and did, and an error's code alone (FIN-1108).
async fn clean_within(env: &Env, mut ask: crate::cleaner::Clean) {
    // the turn it is given ends with this wait, on the real clock the
    // cleaner Worker reads (never the lever's): the pass deletes nothing
    // after it, whatever this side stops waiting for
    ask.until_ms = js::now_ms() + STORED_CLEAN_MS;
    let ask = &ask;
    let bound = Delay::from(std::time::Duration::from_millis(STORED_CLEAN_MS as u64));
    let failed = match futures_util::future::select(Box::pin(crate::cleaner::ask(env, ask)), Box::pin(bound)).await {
        futures_util::future::Either::Left((Ok(done), _)) => return console_log!("{}", json!({ "computer": ask.computer, "cleaned": done, "delete": ask.delete })),
        futures_util::future::Either::Left((Err(e), _)) => format!("{:?}", e.code),
        futures_util::future::Either::Right(_) => format!("not answered in {STORED_CLEAN_MS} ms"),
    };
    console_error!("{}", json!({ "computer": ask.computer, "cleaned": "failed", "error": failed }));
}

/// Its disk's compaction (`compact_ask`), after its cleaner's pass, waited
/// on `STORED_COMPACT_MS` at most: the head it answers is posted by the
/// head's one rule (`take_head`), which refuses it once a start came after
/// its epoch (a wake meanwhile wins). One that failed, or was not answered
/// in time, posts nothing: what it put is named by no head.
async fn compact_within(env: &Env, sql: &SqlStorage, mut ask: crate::cleaner::Compact) {
    // its turn starts now, after the count's and the pass's (Codex on PR 5)
    ask.until_ms = js::now_ms() + STORED_COMPACT_MS;
    let bound = Delay::from(std::time::Duration::from_millis(STORED_COMPACT_MS as u64));
    let done = match futures_util::future::select(Box::pin(crate::cleaner::ask_compact(env, &ask)), Box::pin(bound)).await {
        futures_util::future::Either::Left((Ok(done), _)) => done,
        futures_util::future::Either::Left((Err(e), _)) => return console_error!("{}", json!({ "computer": ask.computer, "compacted": "failed", "epoch": ask.epoch, "error": format!("{:?}", e.code) })),
        futures_util::future::Either::Right(_) => return console_error!("{}", json!({ "computer": ask.computer, "compacted": "failed", "epoch": ask.epoch, "error": format!("not answered in {STORED_COMPACT_MS} ms") })),
    };
    let head = match &done.head {
        Some(line) => take_head(sql, ask.epoch, line).unwrap_or_else(|e| json!({ "refused": format!("{:?}", e.code) })),
        None => Value::Null,
    };
    console_log!("{}", json!({ "computer": ask.computer, "compacted": done, "epoch": ask.epoch, "head": head }));
}

/// Ends its storage's turn (`counting`) however its task ends: done,
/// failed, or dropped by its bound.
struct Ends(Rc<std::cell::Cell<bool>>);

impl Drop for Ends {
    fn drop(&mut self) {
        self.0.set(false);
    }
}

/// Each month of uses computer `id` owes `owner`'s ledger, handed over
/// (`uses::TakeUses`, under `<computer>:<month>`, its rows sent as step 7
/// kept them, unread here: the ledger reads them), and forgotten once the
/// ledger took it: taken once by its id, so one sent again (its answer
/// lost, the computer gone between) adds nothing twice. A month the ledger
/// refuses (its person wiped, or rows it will never take) is said aloud
/// whole and forgotten; one it did not answer stays owed.
async fn hand_over_uses(sql: &SqlStorage, env: &Env, id: &str, owner: &str) -> CellResult<()> {
    let owed: Vec<Value> = sql.exec("SELECT key, value FROM meta WHERE key LIKE 'uses_owed:%' ORDER BY key", None)?.to_array()?;
    let mut left = owed.len();
    // bounded by the months step 7 found (13 kept)
    for r in owed {
        let (Some(key), Some(value)) = (r["key"].as_str(), r["value"].as_str()) else { continue };
        let month = key.strip_prefix(USES_OWED).and_then(|m| m.parse().ok()).map(Month).ok_or_else(|| CellError::host(format!("an owed month {key:?}")))?;
        let take_id = serde_json::to_string(&format!("{id}:{}", month.0)).expect("a string serializes");
        let take = format!(r#"{{"id":{take_id},"month":{},"rows":{value}}}"#, month.0);
        match crate::ledger::asked(env, owner, <uses::TakeUses as crate::ledger::Route>::PATH, take).await {
            Ok(_) => {}
            // how many, never whose or what (its agents' calls: FIN-1108)
            Err(e) if e.refused.is_some() => console_error!("{}", json!({ "computer": id, "uses_refused": month.label(), "rows": crate::json_text::<Vec<serde::de::IgnoredAny>>(value).map(|r| r.len()).ok(), "error": e.code })),
            Err(e) => return Err(e.into()),
        }
        sql.exec("DELETE FROM meta WHERE key = ?", vec![key.into()])?;
        left -= 1;
        console_log!("{}", json!({ "computer": id, "uses_owed": left, "handed": month.label() }));
    }
    Ok(())
}

/// A wiped computer's answer: as no computer.
fn wiped_computer() -> CellError {
    CellError::new(ErrorCode::NotFound, "no such computer (its owner was wiped)")
}

/// A view whose agents' grants are not yet asked of their fragments: each
/// reads as none until `asked` fills them in, and none goes out unasked.
struct Unasked(ComputerView);

/// A start's line, once it ends (`start_line`; docs/computers.md, "The
/// start line").
fn log_start(line: Option<String>) {
    if let Some(line) = line {
        console_log!("{line}");
    }
}

fn sha_hex(s: &str) -> String {
    hex::encode(Sha256::digest(s.as_bytes()))
}

impl ComputerCell {
    fn sql(&self) -> SqlStorage {
        self.state.storage().sql()
    }

    fn rows(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<Vec<Value>> {
        Ok(self.sql().exec(q, binds)?.to_array::<Value>()?)
    }

    /// Every write the computer makes (its meta, saves, lifecycle, agents,
    /// meters): none once it is wiped, so nothing under way when its wipe
    /// began (a save, a start's report) writes it again.
    fn exec(&self, q: &str, binds: Vec<SqlStorageValue>) -> CellResult<()> {
        if self.wiped.get() {
            return Err(wiped_computer());
        }
        self.sql().exec(q, binds)?;
        Ok(())
    }

    fn meta(&self, k: MetaKey) -> CellResult<Option<String>> {
        meta_of(&self.sql(), k)
    }

    fn must(&self, k: MetaKey) -> CellResult<String> {
        self.meta(k)?.ok_or_else(|| CellError::new(ErrorCode::NotFound, "no such computer"))
    }

    fn set_meta(&self, k: MetaKey, v: &str) -> CellResult<()> {
        self.exec("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO UPDATE SET value = excluded.value", vec![k.key().into(), v.into()])
    }

    fn lifecycle(&self) -> CellResult<Lifecycle> {
        let (life, old) = lifecycle_of(&self.sql())?;
        // its phase filled from the flags a release before FIN-395 C
        // kept: the debt goes once these lines stop
        // (docs/technical-debt-ledger.md)
        if old {
            self.say(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "lifecycle_old_flags": unpathed(json!(life.phase)) }), json!({ "lifecycle_old_flags": life.phase }));
        }
        Ok(life)
    }

    fn saves(&self) -> CellResult<Saves> {
        match self.meta(MetaKey::Saves)? {
            Some(text) => crate::json_text(&text).map_err(|e| CellError::host(format!("the stored saves: {e}"))),
            None => Ok(Saves::default()),
        }
    }

    fn images(&self) -> CellResult<Images> {
        match self.meta(MetaKey::Images)? {
            Some(text) => crate::json_text(&text).map_err(|e| CellError::host(format!("the stored images: {e}"))),
            None => Ok(Images::default()),
        }
    }

    /// One fact about the image its next start runs, applied as stored
    /// (nothing awaits between the read and the write), and written when
    /// `f` answers true (a look that found nothing new writes nothing).
    fn update_images(&self, f: impl FnOnce(&mut Images) -> bool) -> CellResult<bool> {
        let mut images = self.images()?;
        let took = f(&mut images);
        if took {
            let text = serde_json::to_string(&images).map_err(|e| CellError::host(e.to_string()))?;
            self.set_meta(MetaKey::Images, &text)?;
        }
        Ok(took)
    }

    /// One fact about its saves, applied to them as stored. `f` is not
    /// async, so nothing runs between the read and the write: a handler
    /// beside this one applies its own fact before or after, never between.
    /// A read of its disk, kept when newer than the one kept (`measured`);
    /// its guest reads it then (a disk filling is told to its agents).
    fn disk_measured(&self, d: fragment_core::computer::ComputerDisk) -> CellResult<bool> {
        let kept = self.update_saves(|s| s.measured(d))?;
        if kept {
            self.view_changed();
        }
        Ok(kept)
    }

    fn update_saves<T>(&self, f: impl FnOnce(&mut Saves) -> T) -> CellResult<T> {
        let mut saves = self.saves()?;
        let out = f(&mut saves);
        let text = serde_json::to_string(&saves).map_err(|e| CellError::host(e.to_string()))?;
        self.set_meta(MetaKey::Saves, &text)?;
        Ok(out)
    }

    fn delete_meta(&self, k: MetaKey) -> CellResult<()> {
        self.exec("DELETE FROM meta WHERE key = ?", vec![k.key().into()])
    }

    /// The deployment's rules for its lifecycle.
    fn rules(&self) -> Rules {
        Rules { unsaved_max_ms: self.cfg.computer_unsaved_max_ms }
    }

    fn host(&self) -> CellResult<JsValue> {
        let host = js::property(&self.raw, "computerHost")?;
        if host.is_undefined() {
            return Err(CellError::host("this Durable Object has no container host (entry.mjs's Computer class)"));
        }
        // its steps' bounds read its clock: told it before each call where
        // it moves (a new isolate's host knows only real time)
        if self.clock_moves() {
            js::invoke_now(&host, "clock", &[JsValue::from_f64(self.clock().offset_ms as f64)])?;
        }
        Ok(host)
    }

    /// Whether its clock can move: on a local test fleet alone (the lever
    /// `clock`). A preview's computers bill real time, and production has no
    /// levers.
    fn clock_moves(&self) -> bool {
        self.cfg.test_hooks && !self.cfg.levers_scoped
    }

    /// Its clock (docs/api.md, Test levers): real time, which a local test
    /// fleet's lever `clock` moves on, so a test drives its deadlines rather
    /// than wait them out (the engineering style's gates: the clock is one
    /// a test shims). Whatever it decides by reads it: its lifecycle's
    /// events and alarms, its saves' and counts' times, its tickets, the
    /// levers' waits (`wait_clock`), and its container host's bounds
    /// (entry.mjs `clock`). Elsewhere it is real time, read from nothing.
    fn clock(&self) -> Clock {
        if !self.clock_moves() {
            return Clock { offset_ms: 0 };
        }
        if let Some(offset_ms) = self.clock_offset.get() {
            return Clock { offset_ms };
        }
        // a read that failed is real time, read again next time
        let Ok(kept) = self.meta(MetaKey::Clock) else { return Clock { offset_ms: 0 } };
        let offset_ms = kept.map_or(0, |ms| ms.parse::<i64>().expect("the clock's offset is the lever's whole ms"));
        assert!(offset_ms >= 0, "a computer's clock only moves on");
        self.clock_offset.set(Some(offset_ms));
        Clock { offset_ms }
    }

    /// Now, on its clock (`clock`).
    fn now(&self) -> i64 {
        self.clock().now()
    }

    /// Waits until its clock is `ms` on (the levers' waits), looking at it
    /// every `CLOCK_LOOK_MS`, so the lever's move ends it at once. Bounded:
    /// the clock never runs slower than real time, so it ends within `ms`.
    async fn wait_clock(&self, ms: i64) {
        let until = self.now() + ms;
        loop {
            let left = until - self.now();
            if left <= 0 {
                return;
            }
            Delay::from(std::time::Duration::from_millis(left.min(CLOCK_LOOK_MS) as u64)).await;
        }
    }

    async fn call(&self, method: &str, args: &[JsValue]) -> CellResult<JsValue> {
        js::invoke(&self.host()?, method, args).await
    }

    /// Applies `first` and every event its actions report back, each
    /// against the state as stored: a handler running beside this one (a
    /// wake while a start is under way) applies its own event between, and
    /// the generations keep a late report from changing anything.
    async fn drive(&self, first: Event) -> CellResult<Option<String>> {
        self.drive_after(Some(first)).await
    }

    /// `drive`, after closing the keepalives its lifecycle counts that the
    /// runtime no longer holds open (`keepalives_lost`); with no `first`,
    /// those alone (a keepalive's close).
    ///
    /// A request drives as the DO's alarm does. Each start its events leave
    /// due (a sleep's end, a crash, a fallback past a bad save, one held up:
    /// `Lifecycle::start_due`) is made by the alarm they ask for, an
    /// invocation of its own, never in what is left of this one: a drive
    /// fits one alarm's wall (`ALARM_WALL_MS`), and its start, or its
    /// sleep's steps, took most of it. So a request that wakes it waits for
    /// that one start at most, and answers `starting` while the alarm makes
    /// the next (FIN-1176), and a self-hosted box gives each handler one
    /// alarm's wall (crates/box `HANDLER_BUDGET_S`). An owner's restart
    /// answers `starting` so on every path (`restart`), and its sleep within
    /// its steps' bound (docs/api.md).
    async fn drive_after(&self, first: Option<Event>) -> CellResult<Option<String>> {
        self.drive_answering(first, None).await
    }

    /// `drive_after`, its answer taken as its start is owed when `answer` is
    /// asked for (an owner's restart: `drive_events`).
    async fn drive_answering(&self, first: Option<Event>, mut answer: Option<&mut Option<Unasked>>) -> CellResult<Option<String>> {
        let told = (self.notices()?, phase_told(&self.lifecycle()?, self.now()));
        // a deploy since its last look is news, told as any change is
        self.look_logged().await;
        let refused = self.drive_events(first, answer.as_deref_mut()).await;
        if answer.is_some() {
            // the lever's slow owner notification (`slow-tell`): the window
            // in which the alarm makes the start a restart owed
            self.slow_tell().await;
        }
        // what its owner is told changed (its notices, or its phase): their
        // open pages read it again (whatever the events did, a step that
        // failed half way included)
        if self.notices().and_then(|n| Ok((n, phase_told(&self.lifecycle()?, self.now())))).is_ok_and(|now| now != told) {
            self.tell_owner().await;
        }
        refused
    }

    /// The lever's `slow-tell`, taken once: the restart that takes it waits
    /// its ms before its owner is told, as a slow principal answers.
    async fn slow_tell(&self) {
        self.lever_wait(MetaKey::SlowTell, SLOW_TELL_MAX_MS).await;
    }

    /// A lever's ms (`key`'s), taken once.
    fn take_ms(&self, key: MetaKey) -> Option<i64> {
        let ms = self.meta(key).ok().flatten()?.parse::<i64>().ok();
        let _ = self.delete_meta(key);
        ms
    }

    /// A lever's wait (`key`'s ms, at most `max_ms`), taken once: the wait
    /// `slow-tell` and `stall-failing-start` put where they say. On its
    /// clock (`wait_clock`): a test that has seen what it waits for there
    /// moves the clock on, rather than wait it out.
    async fn lever_wait(&self, key: MetaKey, max_ms: u64) {
        let Ok(Some(ms)) = self.meta(key) else { return };
        let _ = self.delete_meta(key);
        let ms = ms.parse::<u64>().unwrap_or(0).min(max_ms);
        console_log!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "lever": key.key(), "waits": ms }));
        self.wait_clock(ms as i64).await;
    }

    /// Until when its owner lets Finite diagnose it, while that is ahead
    /// (FIN-1108): the one flag `crate::diagnose` reads, carried to its
    /// egress in its intercepts' props.
    fn diagnose_until(&self) -> CellResult<Option<i64>> {
        let now = self.now();
        Ok(self.meta(MetaKey::DiagnoseUntil)?.and_then(|u| u.parse::<i64>().ok()).filter(|u| *u > now))
    }

    /// Its own log line (FIN-1108): `line`, what happened to it, naming it
    /// as a line of its health does (its id, codes, numbers), always;
    /// `diagnosed`, an error's words or what its agents did (a path, a host,
    /// a job's words), only while its owner lets Finite diagnose it.
    fn say(&self, line: Value, diagnosed: Value) {
        crate::diagnose::line(self.diagnose_until().ok().flatten(), self.now(), line, diagnosed);
    }

    /// `say`, of a failure: written as an error.
    fn say_failed(&self, line: Value, diagnosed: Value) {
        crate::diagnose::failed(self.diagnose_until().ok().flatten(), self.now(), line, diagnosed);
    }

    /// What its owner is told of it now (`fragment_core::computer::notices`).
    fn notices(&self) -> CellResult<Vec<ComputerNotice>> {
        self.told(&self.lifecycle()?, &self.saves()?, &self.images()?)
    }

    /// What its owner is told, the one place each reader asks (its view,
    /// `GET /api/notices`): its lifecycle's, and its guest's reach (FIN-1108).
    fn told(&self, life: &Lifecycle, saves: &Saves, images: &Images) -> CellResult<Vec<ComputerNotice>> {
        let mut told = notices(life, saves, images, &self.rules());
        told.extend(self.reach()?.notices(self.now(), life.running()));
        Ok(told)
    }

    /// What its guest last said of reaching what its agents need (FIN-1108).
    fn reach(&self) -> CellResult<fragment_core::computer::reach::Reach> {
        Ok(self.meta(MetaKey::Reach)?.and_then(|r| crate::json_text::<fragment_core::computer::reach::Reach>(&r).ok()).unwrap_or_default())
    }

    /// Its guest's read on start `life` said `heard`: kept when it changes,
    /// one row (`MetaKey::Reach`). Whether it changed.
    fn reach_heard(&self, heard: &fragment_core::computer::reach::Heard, life: u64) -> CellResult<bool> {
        let (was, now) = (self.reach()?, self.now());
        let next = was.heard(heard, now, life);
        if next == was {
            return Ok(false);
        }
        self.set_meta(MetaKey::Reach, &serde_json::to_string(&next).map_err(|e| CellError::host(e.to_string()))?)?;
        Ok(true)
    }

    /// Its storage count as its owner is shown it (`kept`):
    /// best effort, so a read that fails never stops what its notices are
    /// read beside (a wake's events, a view); its billing reads it strictly.
    fn stored_shown(&self) -> Option<Stored> {
        self.stored().inspect_err(|e| console_error!("computer stored: not shown: {:?}", e.code)).ok()
    }

    /// What its owner is told now, in words (FIN-458, `GET /api/notices`).
    fn said(&self) -> CellResult<Vec<fragment_proto::notice::Notice>> {
        let (id, life) = (self.must(MetaKey::Id)?, self.lifecycle()?);
        let changelog = self.cfg.changelog_url();
        let agents_own = id != fragment_core::computer::default_computer_of(&self.must(MetaKey::Owner)?);
        let facts = said::Facts { computer: &id, generation: life.generation(), always_on: life.always_on(), support: self.cfg.support_url.as_deref(), changelog: changelog.as_deref(), now_ms: self.now(), agents_own };
        Ok(said::said(&self.told(&life, &self.saves()?, &self.images()?)?, &facts))
    }

    /// Operator key `provider`'s calls this hour from this computer: its
    /// SQLite's (`key_calls`), so an eviction or a restart counts on.
    fn key_hour(&self, provider: &str) -> CellResult<fragment_core::ratelimit::Hourly> {
        let rows = self.rows("SELECT hour, used FROM key_calls WHERE provider = ?", vec![provider.into()])?;
        Ok(rows.first().map_or(fragment_core::ratelimit::Hourly::default(), |r| fragment_core::ratelimit::Hourly { hour: r["hour"].as_i64().unwrap_or(0), used: r["used"].as_u64().and_then(|u| u32::try_from(u).ok()).unwrap_or(u32::MAX) }))
    }

    /// Refused, 429, with the wait to the hour's end, once this hour has had
    /// operator key `provider`'s row's calls an hour (`calls_an_hour`) from
    /// this computer. Nothing is counted here: a call is counted as it goes
    /// (`called`), past its Vault, its plan and its owner's standing, so a
    /// request refused before it is sent costs none. Calls asked side by
    /// side pass it together: past it by those in flight at most. No row's
    /// limit, no check.
    fn within_hour(&self, provider: &catalog::Provider) -> CellResult<()> {
        let Some(max) = provider.calls_an_hour else { return Ok(()) };
        self.key_hour(&provider.name)?.take(max, self.now()).map_err(|wait| {
            let minutes = wait.div_euclid(60_000) + 1;
            CellError::new(ErrorCode::RateLimited, format!("{} takes at most {max} calls an hour from this computer: try again in about {minutes} minutes", provider.name)).retry_after(wait.unsigned_abs())
        })
    }

    /// A call sent now on each of `providers`' keys (`egress_swap`), counted
    /// once in the hour of each whose row has calls an hour (`within_hour`).
    fn called(&self, mut providers: Vec<String>) -> CellResult<()> {
        if providers.len() > swap::PLACEHOLDERS_MAX {
            return Err(CellError::invalid(format!("a call names at most {} keys", swap::PLACEHOLDERS_MAX)));
        }
        providers.sort_unstable();
        providers.dedup();
        for row in providers.iter().filter_map(|p| self.cfg.providers.get(p)).filter(|row| row.calls_an_hour.is_some()) {
            let mut hourly = self.key_hour(&row.name)?;
            // sent already: counted whatever the hour has had
            let _ = hourly.take(u32::MAX, self.now());
            self.exec(
                "INSERT INTO key_calls (provider, hour, used) VALUES (?, ?, ?) ON CONFLICT (provider) DO UPDATE SET hour = excluded.hour, used = excluded.used",
                vec![row.name.as_str().into(), hourly.hour.into(), i64::from(hourly.used).into()],
            )?;
        }
        Ok(())
    }

    /// The image its next start runs, as the deployment has it now: the
    /// runtime's reference for its pinned name (entry.mjs's `imageRef`, the
    /// Worker version's `containers` images, which a deploy that changed the
    /// image changes, as a pin does), recorded (`Images::looked`), so a
    /// deploy is a change of its state at its next touch: every event, and
    /// every read of its view (`computer/view`, its owner's every route).
    /// None for a computer not made, or a deployment with no image by its
    /// pinned name.
    async fn look(&self) -> CellResult<Option<String>> {
        let Some(image) = self.meta(MetaKey::Image)? else { return Ok(None) };
        let reference = self.call("imageRef", &[image.as_str().into()]).await?.as_string();
        if self.update_images(|i| i.looked(reference.as_deref()))? {
            console_log!("{}", json!({ "computer": self.meta(MetaKey::Id)?, "image": image, "looked": reference }));
        }
        Ok(reference)
    }

    /// `look`, its failure logged: what it would tell waits for the next.
    async fn look_logged(&self) {
        if let Err(e) = self.look().await {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "look": "image", "error": e.code }), json!({ "message": e.message }));
        }
    }

    /// Looks (`look`) outside an event (its owner reading its view, a pin),
    /// and tells its owner's open pages when what they are told changed.
    async fn look_and_tell(&self) {
        let told = self.notices();
        self.look_logged().await;
        // a computer asleep since before it counted what it keeps: its owner's
        // look arms its first count (its alarm, set by its events, does after)
        if let Ok(Some(due)) = self.stored_due() {
            if let Err(e) = self.alarm_by(due).await {
                console_error!("computer stored: not armed: {:?}", e.code);
            }
        }
        if told.is_ok_and(|told| self.notices().is_ok_and(|now| now != told)) {
            self.tell_owner().await;
        }
    }

    /// Tells its owner's open pages to read it again, within `TELL_MAX_MS`.
    /// One that did not hear reads it as it reconnects, or at its next
    /// change: logged, never failed.
    async fn tell_owner(&self) {
        self.tell_owner_after(None).await;
    }

    /// `tell_owner`, a lever's wait (`lever`'s ms: `slow-start-tell`) first,
    /// the two within `TELL_MAX_MS` together: a slow owner, as the lane makes one.
    async fn tell_owner_after(&self, lever: Option<MetaKey>) {
        let Ok(Some(owner)) = self.meta(MetaKey::Owner) else { return };
        let told = async {
            if let Some(key) = lever {
                self.lever_wait(key, SLOW_TELL_MAX_MS).await;
            }
            crate::principal::ask(&self.env, &owner, &crate::principal::calls::Changed {}).await
        };
        let bound = Delay::from(std::time::Duration::from_millis(TELL_MAX_MS));
        let (error, message) = match futures_util::future::select(Box::pin(told), Box::pin(bound)).await {
            futures_util::future::Either::Left((Ok(()), _)) => return,
            futures_util::future::Either::Left((Err(e), _)) => (json!(e.code), Some(e.message)),
            futures_util::future::Either::Right(_) => (json!(format!("no answer in {TELL_MAX_MS} ms: gone on without it")), None),
        };
        self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "told": "owner", "error": error }), json!({ "message": message }));
    }

    /// `answer`, when asked for and still empty, takes the view as its
    /// lifecycle first says it is starting (`Lifecycle::starting`): stored,
    /// before anything awaits that would let its alarm make that start
    /// first, so an owner's restart answers `starting` on every path, its
    /// owner's notification however slow (Codex on #1053: the alarm could
    /// make the start and its `Ready` while the request awaited that).
    async fn drive_events(&self, first: Option<Event>, mut answer: Option<&mut Option<Unasked>>) -> CellResult<Option<String>> {
        // a sleep's steps these events lead to end by then (`snapshot_ms`)
        let until_ms = self.now() + SLEEP_STEPS_MS;
        let mut queue: Vec<Event> = first.into_iter().collect();
        if let Some(exited) = self.take_over().await? {
            // the event that brought this isolate up applies after the exit
            queue.push(exited);
        }
        // before them all, the keepalives it counts that the runtime no
        // longer holds open close, as their closes would have (#557: a deploy
        // disconnects every socket, and the guest's close after it reaches no
        // release); one the runtime holds never does
        let lost = self.lifecycle()?.keepalives_lost(self.keepalives_held()?);
        queue.extend((0..lost).map(|_| Event::Closed { socket: Socket::Keepalive }));
        let mut refused = None;
        let rules = self.rules();
        // bounded: each event's actions report at most one event each, and a
        // chain of them ends at an action that reports none (a meter, an
        // unhold), or at a start or a sleep's end
        while let Some(event) = queue.pop() {
            let mut life = self.lifecycle()?;
            let was = phase_told(&life, self.now());
            let logged = json!(event);
            let applied = event.clone();
            let now = self.now();
            // an owner's restart it takes asks its start as it applies
            self.starts.borrow_mut().applying(&applied, &life, now);
            let mut step = life.apply_with(event, now, &rules);
            // one line per event (lesson 14): what happened, and what it led to
            // (its reasons as the glance shows them, and a save's note only
            // said to be; whole only while it is diagnosed: FIN-1108)
            let mut line = json!({ "computer": self.meta(MetaKey::Id)?, "event": unpathed(logged.clone()), "phase": unpathed(json!(life.phase)), "actions": step.actions.iter().map(|a| unpathed(json!(a))).collect::<Vec<_>>() });
            let mut whole = json!({ "event": logged, "phase": life.phase });
            if let Some(ended) = step.ended {
                line["ended"] = json!(ended);
            }
            if let SaveNote::Says(note) = &step.note {
                (line["note"], whole["note"]) = (json!(true), json!(note));
            }
            self.say(line, whole);
            // the start under way came up, took a turn, or ended: its line
            log_start(self.starts.borrow_mut().after(&applied, &life, self.now()));
            self.set_meta(MetaKey::Lifecycle, &serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?)?;
            // in the same write as the lifecycle (nothing awaits between), and
            // before its actions: the start it may make reads how this life ended
            if let Some(ended) = step.ended {
                self.update_saves(|s| s.ended(ended))?;
            }
            match &step.note {
                SaveNote::Same => {}
                SaveNote::Says(note) => self.set_meta(MetaKey::SaveNote, note)?,
                SaveNote::Clear => self.delete_meta(MetaKey::SaveNote)?,
            }
            if let Some(slot) = answer.as_deref_mut().filter(|slot| slot.is_none()) {
                if life.starting(self.now()) {
                    *slot = Some(self.view_unasked()?);
                }
            }
            self.alarm_at(step.alarm_ms).await?;
            // a start begins: its owner's open pages read it again before
            // its steps (a chat says its agent is getting ready while it
            // starts); every other change is told as the drive ends. Awaited,
            // never a task of its own: background work on a lifecycle route
            // slowed container destroys (#1343)
            let start = step.actions.iter().find_map(|a| if let Action::Start { generation } = a { Some(*generation) } else { None });
            if let Some(g) = start.filter(|_| phase_told(&life, self.now()) != was) {
                self.tell_owner_after(Some(MetaKey::SlowStartTell)).await;
                // what came in as it was told (its owner's sleep, a newer
                // wake) may have ended this start: then none is made
                if !matches!(self.lifecycle()?.phase, Phase::Starting { generation, .. } if generation == g) {
                    console_log!("{}", json!({ "computer": self.meta(MetaKey::Id)?, "start": g, "superseded": "as its owner was told" }));
                    step.actions.retain(|a| !matches!(a, Action::Start { .. }));
                }
            }
            refused = refused.or(step.refused.clone());
            // its disk and what its /data restores to, once an awake save
            // worked: read before the save's final unmark removes
            // `/run/computer/saving`, so `du` over `/data` never trips the
            // guest's load watcher either (FIN-1134), and only once its claim
            // is let go, by the let-go just before it: a waiting turn never
            // waits behind it (the findings of #1801). One that did not land
            // skips the read, which is best effort; the let-go at its end
            // follows at once.
            if let Some(generation) = reads_disk_after(&applied, &life) {
                if self.unhold(generation, true, true).await {
                    self.read_disk(generation, true).await;
                }
            }
            // a save's end waits for the marker's turn: its let-go is the one
            // try at its marker, never skipped for a touch in flight
            for next in self.perform(step, until_ms, matches!(applied, Event::Held { .. } | Event::Saved { .. } | Event::SaveFailed { .. } | Event::Alarm)).await? {
                queue.push(next);
            }
        }
        Ok(refused)
    }

    /// This isolate's first look, once (`adopt`): the exit to apply when the
    /// container it should find is gone.
    ///
    /// Not taken over (any error of `adopt`), it looks again at the next
    /// event, and an alarm within `TAKE_OVER_RETRY_MS` is one: its caller
    /// (a request, or the alarm that woke it, which spends itself) stops at
    /// this error before it sets any alarm of its own, and nothing else may
    /// come (a start destroying on its last strike: Codex on #1079).
    async fn take_over(&self) -> CellResult<Option<Event>> {
        if self.adopted.get() {
            return Ok(None);
        }
        let _taking = match self.taking_over.try_lock() {
            Some(taking) => taking,
            None => {
                // an event that comes as another takes it over waits for
                // that (a test sees it here, then lets the other end)
                console_log!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "take_over": "waits" }));
                self.taking_over.lock().await
            }
        };
        if self.adopted.get() {
            // the event it waited for took it over (what that asked is
            // stored: nothing awaits between this lock's release and it)
            return Ok(None);
        }
        let found = self.adopt().await;
        if found.is_ok() {
            self.adopted.set(true);
        }
        if let Err(e) = &found {
            let now = self.now();
            let at = now + TAKE_OVER_RETRY_MS;
            let kept = self.alarm_by(at).await;
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "take_over": e.code, "at": now, "again_by": at, "alarm": kept.as_ref().err().map(|e| e.code) }), json!({ "message": e.message, "alarmMessage": kept.err().map(|e| e.message) }));
        }
        found
    }

    /// The DO's alarm fires by `at`: one due sooner stays.
    async fn alarm_by(&self, at: i64) -> CellResult<()> {
        if self.alarm_due().await?.is_some_and(|set| set <= at) {
            return Ok(());
        }
        self.alarm_at(Some(at)).await
    }

    /// When its alarm is set to fire, on its clock (the runtime keeps it in
    /// real time).
    async fn alarm_due(&self) -> CellResult<Option<i64>> {
        let offset_ms = self.clock().offset_ms;
        Ok(self.state.storage().get_alarm().await?.map(|real| real + offset_ms))
    }

    /// A new isolate's first look (lesson 6): a container its lifecycle says
    /// is running is taken over (watched again, its intercepts and idle
    /// stop armed again, never destroyed: `/data` may be unsaved), or, gone,
    /// reported as exited; or, gone in a sleep's stop (lost with the isolate
    /// before this one, which would have reported its end), as asleep.
    async fn adopt(&self) -> CellResult<Option<Event>> {
        let life = self.lifecycle()?;
        if let Phase::Starting { generation, since_ms, destroying: true } = life.phase {
            // a start that failed was destroying what it started when its
            // isolate went, and its own report (why, and whether it is a
            // strike) went with it: its container destroyed, one failure.
            // This isolate's host owns no start yet, so its destroy is of
            // whatever runs (`0`, as a new start's is): the lifecycle names
            // no start after this one, so only its container can run. One
            // still running after its destroy is no failure told yet: the
            // next event tries again, the alarm `take_over` keeps at the
            // latest.
            // (the levers: `stall-takeover` holds it here, an event coming
            // meanwhile; `fail-takeover-destroys`, one that leaves it running)
            self.lever_wait(MetaKey::StallTakeOver, STALL_FAILING_START_MAX_MS).await;
            if self.lever_take(MetaKey::FailTakeOverDestroys) || !self.destroy(0, "its start failed").await? {
                return Err(CellError::host(format!("start {generation}'s container still runs {}s after its destroy", DESTROY_MS / 1000)));
            }
            // one that set its save aside as too big for its disk (stored
            // before its destroy) fell back: the save before it is next, no
            // strike, as its own report would have said (Codex on the
            // no-room PR)
            if self.saves()?.set_aside_too_big_since(since_ms) {
                return Ok(Some(Event::RestoreFailed { generation, why: "its save did not fit its disk, and the isolate that saw it went before it said so".into(), older: true }));
            }
            return Ok(Some(Event::StartFailed { generation, why: "its start failed, and the isolate that saw why went before it said so".into() }));
        }
        if let Some(generation) = unplanned_start(&life, &self.saves()?) {
            // its isolate went as the start made sure the container before
            // it was gone: whatever runs is that one, never taken over as
            // this start's; the start is made again, as one held up
            return Ok(Some(Event::StartBlocked { generation }));
        }
        let Some(generation) = life.running() else { return Ok(None) };
        let g = JsValue::from_f64(generation as f64);
        if self.call("adopt", std::slice::from_ref(&g)).await?.as_bool() != Some(true) {
            return Ok(Some(match life.saving() {
                Some(Saving::Stop { .. }) => self.stopped(generation),
                _ => Event::Exited { generation, no_room: false },
            }));
        }
        let id = self.must(MetaKey::Id)?;
        let hosts = self.swap_hosts().await?;
        self.arm(generation, &id, hosts).await?;
        Ok(None)
    }

    /// Its alarm at `at`, its lifecycle's; with none (asleep), at its next
    /// count of what it keeps in the bucket (`count_stored_later`). A count
    /// due while its lifecycle wants alarms rides on them (one at least
    /// every `METER_EVERY_MS` awake), so no alarm fires early for it, and
    /// none of the lifecycle's moves for it (Codex on #1597).
    async fn alarm_at(&self, at: Option<i64>) -> CellResult<()> {
        let at = match at {
            Some(at) => Some(at),
            None => self.stored_due()?,
        };
        let storage = self.state.storage();
        match at {
            // `at` is on its clock, the runtime's alarm in real time: one the
            // lever's move left due fires at once
            Some(ms) => storage.set_alarm(ScheduledTime::new(js_sys::Date::new(&JsValue::from_f64((ms - self.clock().offset_ms) as f64)))).await?,
            None => storage.delete_alarm().await?,
        }
        Ok(())
    }

    /// Performs a step's actions: the events they report, in order, a
    /// sleep's steps ending by `until_ms`. `after_held`: the step answered a
    /// hold, so its let-go is a late answer's, which waits for the marker's
    /// turn (`unhold`).
    async fn perform(&self, step: Step, until_ms: i64, after_held: bool) -> CellResult<Vec<Event>> {
        let mut reported = vec![];
        for action in step.actions {
            match action {
                Action::Start { generation } => reported.push(self.start(generation).await),
                Action::Sleep { generation } => reported.extend(self.hold(generation, true).await),
                Action::Hold { generation } => reported.extend(self.hold(generation, false).await),
                Action::Save { generation, held, seq } => reported.push(self.save(generation, held, seq).await),
                Action::Unhold { generation } => {
                    self.unhold(generation, after_held, false).await;
                }
                Action::Stop { generation, saved } => reported.extend(self.stop(generation, saved, until_ms).await),
                Action::Look { generation } => {
                    if !self.container_running().await {
                        // a disk's stop whose final flush it kept for ends here,
                        // as its own stop's end would (`stop_disk`)
                        let on_disk = self.lifecycle().is_ok_and(|l| l.disk());
                        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
                        reported.push(match on_disk {
                            true => self.stop_disk(generation, &id, true).await.unwrap_or_else(|| self.stopped(generation)),
                            false => self.stopped(generation),
                        });
                    } else if self.lifecycle().is_ok_and(|l| l.disk()) && self.flushing_since(generation).is_some() {
                        // a disk's stop kept for its flush, still running: past
                        // what it keeps, it goes (`stop_disk`), looked at each minute
                        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
                        reported.extend(self.stop_disk(generation, &id, true).await);
                    } else if self.move_under_way(generation) {
                        // a move onto a disk under way keeps its stop open:
                        // each look follows it (moving.rs)
                        let saved = matches!(self.lifecycle().map(|l| l.saving()), Ok(Some(Saving::Stop { saved: true, .. })));
                        reported.extend(self.stop(generation, saved, until_ms).await);
                    }
                }
                Action::Remind { agent, key, text } => self.remind(&agent, key, text).await,
                Action::Meter { from_ms, to_ms } => {
                    // kept until the owner's ledger has it: a flush that fails
                    // is tried again at the next interval, or the next wake
                    self.exec("INSERT INTO awake (from_ms, to_ms) VALUES (?, ?) ON CONFLICT (from_ms) DO NOTHING", vec![from_ms.into(), to_ms.into()])?;
                    self.flush_awake().await;
                }
            }
        }
        Ok(reported)
    }

    /// A wake, unless the owner's ledger refuses it (decision 27: at zero
    /// credit, no wakes). A computer already up is not asked about. A
    /// ledger that does not answer lets it wake (docs/ledger.md).
    async fn wake(&self, why: Wake) -> CellResult<()> {
        let asked = self.now();
        if !matches!(self.lifecycle()?.phase, Phase::Awake { .. } | Phase::Starting { .. }) {
            self.may_start(json!(why)).await?;
            // what the start it brings counts its time from (a read that
            // fails costs the line its ask, never the wake)
            if let Ok(life) = self.lifecycle() {
                self.starts.borrow_mut().asked(Woke::Wake(why), &life.phase, asked);
            }
        }
        // a wake that started nothing says why
        if let Some(why) = self.drive(Event::Wake { why }).await? {
            return Err(CellError::new(ErrorCode::WontWake, why));
        }
        // a move onto a disk under way gives way to it (moving.rs)
        self.move_look_now().await;
        Ok(())
    }

    /// Whether its owner's ledger lets it start (decision 27: at zero
    /// credit, no wakes; `asked` names what asked, for the log). A refusal
    /// is kept as its view's `why` until a start comes up. A ledger that
    /// does not answer lets it (docs/ledger.md).
    async fn may_start(&self, asked: Value) -> CellResult<()> {
        let owner = self.must(MetaKey::Owner)?;
        let may = crate::ledger::MaySpend { spend: Spend::Wake, fragment: None, by_owner: true };
        if let Err(e) = crate::ledger::ask(&self.env, &owner, &may).await {
            if e.refused.is_some() {
                self.set_meta(MetaKey::Note, &e.message)?;
                self.say(json!({ "computer": self.meta(MetaKey::Id)?, "wake": asked, "refused": e.code }), json!({ "message": e.message }));
                return Err(CellError::new(e.code, e.message));
            }
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id)?, "wake": asked, "ledger": e.code }), json!({ "message": e.message }));
        }
        self.flush_awake().await;
        Ok(())
    }

    /// Its owner's restart (`POST /api/computers/{id}/restart`): the way
    /// back to working (docs/computers.md, "What its owner is told"). Of the
    /// start their view named (`asked`, 0 for whatever runs): one already
    /// restarted is nothing, so the same press twice restarts once. Running,
    /// it saves if it can and starts again whether or not it did; asleep or
    /// won't wake, it starts. Either way the start is fresh: from the image
    /// and the newest good save (or, past one that fails its check, an older
    /// one), never a snapshot, which could carry what broke it outside
    /// `/data`. A restart starts a container, so the ledger is asked first,
    /// as for a wake, whatever runs now: at zero credit it is refused, and
    /// what runs runs on (decision 27).
    ///
    /// It answers once the restart is under way: its save done or failed and
    /// its stop ended, the start after it owed (`Lifecycle::starting`). That
    /// start is its alarm's, never this request's (`drive_after`), so the
    /// answer says `starting` on every path, the stub's and a real
    /// image's alike (FIN-399: the alarm the owed start asks for raced this
    /// request to make it, so it answered `awake` or `starting` by timing).
    /// Its owner's page follows the phase from there to awake.
    async fn restart(&self, asked: u64) -> CellResult<ComputerView> {
        let life = self.lifecycle()?;
        if !life.restarts(asked) {
            console_log!("{}", json!({ "computer": self.meta(MetaKey::Id)?, "restart": asked, "made": "already", "generation": life.generation() }));
            return self.view().await;
        }
        if !matches!(life.phase, Phase::Starting { .. }) {
            // the start under way is the restart's, asked of no ledger again
            self.may_start(json!("restart")).await?;
            self.update_saves(|s| s.restart_fresh())?;
            self.say(json!({ "computer": self.meta(MetaKey::Id)?, "restart": life.generation(), "phase": unpathed(json!(life.phase)) }), json!({ "phase": life.phase }));
        }
        // its answer, the view as its start was owed (`drive_events`); one
        // that never was (a sleep under way, now the restart's) as it ends
        let mut answer = None;
        self.drive_answering(Some(Event::Restart { generation: asked }), Some(&mut answer)).await?;
        match answer {
            Some(unasked) => self.asked(unasked).await,
            None => self.view().await,
        }
    }

    /// The months of uses it owes its owner's ledger (its step 7), handed
    /// over as its owner reads its view (the shell or Settings opening),
    /// never in that read's way: once an activation, and again a minute
    /// after one that failed (`uses_due_ms`). Never from a request of its
    /// life (a start, an exit, a takeover, a guest's), and never through
    /// the request's `waitUntil`: the e2e found a takeover's container
    /// destroy, polled within `DESTROY_MS`, running past it when the
    /// request that took the computer over had begun one (#1343). A task
    /// of its own, holding its own handles, which a computer gone mid-way
    /// leaves to the next look: taken once by its id, nothing counts twice.
    fn uses_later(&self) {
        if self.wiped.get() || self.now() < self.uses_due_ms.get() {
            return;
        }
        self.uses_due_ms.set(i64::MAX);
        let (Ok(Some(id)), Ok(Some(owner))) = (self.meta(MetaKey::Id), self.meta(MetaKey::Owner)) else { return };
        let (sql, env, due, clock) = (self.sql(), self.env.clone(), self.uses_due_ms.clone(), self.clock());
        worker::wasm_bindgen_futures::spawn_local(async move {
            if let Err(e) = hand_over_uses(&sql, &env, &id, &owner).await {
                console_error!("{}", json!({ "computer": id, "uses_owed": "failed", "error": e.code }));
                due.set(clock.now() + USES_RETRY_MS);
            }
        });
    }

    /// Sends the awake intervals the ledger has not taken to the owner's
    /// ledger (each once, by its reference), and forgets those it took. A
    /// failure is logged; they go with the next flush.
    async fn flush_awake(&self) {
        if let Err(e) = self.try_flush_awake().await {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "failed": "awake-flush", "error": e.code }), json!({ "message": e.message }));
        }
    }

    async fn try_flush_awake(&self) -> Result<(), crate::ledger::LedgerError> {
        let (id, owner) = (self.must(MetaKey::Id)?, self.must(MetaKey::Owner)?);
        let rows = self.rows("SELECT from_ms, to_ms FROM awake ORDER BY from_ms LIMIT ?", vec![(METER_ROWS_MAX as i64).into()])?;
        let intervals: Vec<(i64, i64)> = rows.iter().filter_map(|r| Some((r["from_ms"].as_i64()?, r["to_ms"].as_i64()?))).collect();
        let Some((first, _)) = intervals.first().copied() else { return Ok(()) };
        let last = intervals.last().map_or(first, |(from, _)| *from);
        let (meter, too_long) = awake_batch(&id, &intervals);
        if let Some(meter) = meter.map(|m| self.clock().real(m)) {
            let metered = crate::ledger::ask(&self.env, &owner, &meter).await?;
            for r in &metered.refused {
                // a row the ledger refused changed nothing there: it is logged, not kept
                console_error!("{}", json!({ "computer": id, "awake": meter.rows.get(r.index as usize).map(|m| &m.reference), "refused": r.why }));
            }
        }
        self.exec("DELETE FROM awake WHERE from_ms >= ? AND from_ms <= ?", vec![first.into(), last.into()])?;
        // charged nothing (`AWAKE_ROW_MAX_MS`): logged once, as it was
        // deleted with its batch, to find the path that metered it
        for (from_ms, to_ms) in too_long {
            console_error!("{}", json!({ "computer": id, "payer": owner, "awake_not_charged": { "from_ms": from_ms, "to_ms": to_ms } }));
        }
        Ok(())
    }

    /// What it last counted of what it keeps in the bucket (`Stored`).
    fn stored(&self) -> CellResult<Stored> {
        stored_of(&self.sql())
    }

    /// When its alarm next counts what it keeps in the bucket, or sends a row
    /// a count left owed: none once wiped, or before it is made. A pass of
    /// it after this pass when one runs (`counting`), and never before
    /// `STORED_RETRY_MS` after one that failed, so its alarm never spins.
    fn stored_due(&self) -> CellResult<Option<i64>> {
        if self.wiped.get() || self.meta(MetaKey::Id)?.is_none() || self.meta(MetaKey::Owner)?.is_none() {
            return Ok(None);
        }
        let now = self.now();
        let stored = self.stored()?;
        // a row owed, its storage's or its disk writes', is sent at once
        let owed = stored.owed_from_ms.is_some() || written_of(&self.sql())?.is_some_and(|w| w.owed.is_some());
        let due = if self.counting.get() { now + STORED_PASS_MS } else if owed { i64::MIN } else { stored.due_ms() };
        Ok(Some(due.max(self.stored_retry_ms.get()).max(now)))
    }

    /// Its alarm's count of what it keeps (docs/ledger.md, "A computer's
    /// storage"; FIN-783), when one is due: a task of its own (as
    /// `uses_later`'s), so its listing and its ledger's answer never hold
    /// the alarm, nor the next one, which its lifecycle's events may want
    /// at once (a restart's start). Within `STORED_PASS_MS`; one cut short
    /// wrote nothing it would not write again, and is tried again after
    /// `STORED_RETRY_MS`.
    fn count_stored_later(&self) {
        if !self.stored_due().is_ok_and(|due| due.is_some_and(|at| at <= self.now())) {
            return;
        }
        // its disk's cleaner's pass, at most daily: after the count's
        // attempt however it ends (a disk that can't be counted, its listing
        // too slow, is still cleaned), never during it (what it deletes
        // between the listing's pages would make the count part before and
        // part after)
        let clean = self.must(MetaKey::Id).and_then(|id| self.clean_due(&id)).unwrap_or_else(|e| {
            console_error!("computer clean: not asked: {:?}", e.code);
            None
        });
        // and its compaction, after the pass, in the same turn
        let compact = clean.as_ref().and_then(|c| {
            self.compact_ask(&c.computer).unwrap_or_else(|e| {
                console_error!("computer compact: not asked: {:?}", e.code);
                None
            })
        });
        let task = match self.count_task(0, true) {
            Ok(task) => Some(task),
            Err(e) => {
                self.stored_retry_ms.set(self.now() + STORED_RETRY_MS);
                console_error!("computer stored: not counted: {:?}", e.code);
                None
            }
        };
        match (&task, &clean) {
            (None, None) => return,
            // no count to take the turn (`count_task` does, now): the pass
            // takes it here, before anything else may run
            (None, Some(_)) => self.counting.set(true),
            (Some(_), _) => {}
        }
        // what its owner is shown of it (`kept`)
        // changes with a count that lands after its alarm compared what it
        // tells: their open pages read it again, after the count and its
        // send, off their bound (Codex on #1631)
        let (retry, env, before, clock, counting, sql) = (self.stored_retry_ms.clone(), self.env.clone(), self.stored_shown().map(|s| (s.at_ms, s.owed_from_ms)), self.clock(), self.counting.clone(), self.sql());
        let owner = self.meta(MetaKey::Owner).ok().flatten();
        worker::wasm_bindgen_futures::spawn_local(async move {
            if let Some(task) = task {
                let bound = Delay::from(std::time::Duration::from_millis(STORED_PASS_MS as u64));
                // the count's task, done or (past its bound) dropped by the
                // end of this statement, its turn ended with it
                let counted = match futures_util::future::select(Box::pin(task), Box::pin(bound)).await {
                    futures_util::future::Either::Left((done, _)) => done.map_err(|e| format!("{:?}", e.code)),
                    futures_util::future::Either::Right(_) => Err(format!("not done in {STORED_PASS_MS} ms")),
                };
                // the turn goes on through the pass, taken again with no
                // await since the count's ended: so no count lists while
                // the pass may delete
                if clean.is_some() {
                    counting.set(true);
                }
                match counted {
                    Ok(stored) => {
                        // a count that moved, or rows owed now sent (a send
                        // that failed before: Codex on #1631)
                        if let (true, Some(owner)) = (Some((stored.at_ms, stored.owed_from_ms)) != before, owner) {
                            if tell_changed(&env, &owner).await.is_err() {
                                console_error!("{}", json!({ "told": "owner", "counted": true, "failed": true }));
                            }
                        }
                    }
                    Err(error) => {
                        retry.set(clock.now() + STORED_RETRY_MS);
                        console_error!("computer stored: not counted: {error}");
                    }
                }
            }
            // the turn, the count's or the one taken above, ends with the pass
            if let Some(ask) = clean {
                let _ends = Ends(counting);
                clean_within(&env, ask).await;
                if let Some(ask) = compact {
                    compact_within(&env, &sql, ask).await;
                }
            }
        });
    }

    /// The lever's count, here and now (`count_task`): its `back_ms` puts its
    /// last count that much earlier (a day passing), its `send` false keeps
    /// the row owed, as a ledger that did not answer would.
    async fn count_stored(&self, back_ms: i64, send: bool) -> CellResult<Stored> {
        let counted = self.count_task(back_ms, send)?.await;
        if counted.is_err() {
            self.stored_retry_ms.set(self.now() + STORED_RETRY_MS);
        }
        counted
    }

    /// Its disk's cleaner's pass, when its alarm is to ask one: one may run
    /// (`clean_ask`), and none was asked in the last `STORED_EVERY_MS` on
    /// its clock (`Cleaned`, marked now: a pass that fails is the next day's).
    fn clean_due(&self, id: &str) -> CellResult<Option<crate::cleaner::Clean>> {
        let now = self.now();
        let last = self.meta(MetaKey::Cleaned)?.and_then(|ms| ms.parse::<i64>().ok());
        if last.is_some_and(|at| (at..at.saturating_add(STORED_EVERY_MS)).contains(&now)) {
            return Ok(None);
        }
        let Some(ask) = self.clean_ask(id)? else { return Ok(None) };
        self.set_meta(MetaKey::Cleaned, &now.to_string())?;
        Ok(Some(ask))
    }

    /// Its disk's cleaner's pass, when one may run (docs/computers.md, "A
    /// disk"; FIN-783): on a disk, asleep (no life runs to write beside it),
    /// its head a clean sleep's, and the deployment binding the cleaner. From
    /// the heads it stores alone, never a guest's word. A wake meanwhile is
    /// safe: the plan deletes only what none of those heads' kept
    /// checkpoints, nor any life from the older of them on, needs. Its turn
    /// ends on the real clock the cleaner Worker reads (`until_ms`).
    fn clean_ask(&self, id: &str) -> CellResult<Option<crate::cleaner::Clean>> {
        let Some(disk) = self.disk()? else { return Ok(None) };
        let Some(head) = disk.head.filter(|h| h.clean) else { return Ok(None) };
        if self.lifecycle()?.running().is_some() || self.env.service(crate::cleaner::BINDING).is_err() {
            return Ok(None);
        }
        let age_ms_min = match self.meta(MetaKey::CleanAge)?.and_then(|ms| ms.parse().ok()) {
            Some(ms) if self.cfg.test_hooks => ms,
            _ => fragment_core::computer::clean::CLEAN_AGE_MS_MIN,
        };
        Ok(Some(crate::cleaner::Clean { computer: id.to_string(), head: head.encode(), back: disk.back.map(|b| b.encode()), age_ms_min, delete: self.cfg.disk_cleaner_deletes, until_ms: js::now_ms() + STORED_CLEAN_MS, charged: Some(written_of(&self.sql())?.map_or(0, |w| w.settled)) }))
    }

    /// Its disk's compaction (`computer::compact`), asked with its cleaner's
    /// pass when the deployment's cleaner deletes (a compaction alone only
    /// adds objects): on a disk counted once at least, asleep with no start
    /// due, its head a clean sleep's. Mints its epoch (`Lifecycle::mint`),
    /// marks it the one compacting, and makes its life the platform's in
    /// what its disk's writes are charged (`Written::platform`), with
    /// nothing awaited between: no start, no count comes in the middle.
    /// Its turn ends on the real clock the cleaner Worker reads (`until_ms`).
    fn compact_ask(&self, id: &str) -> CellResult<Option<crate::cleaner::Compact>> {
        if !self.cfg.disk_cleaner_deletes || self.env.service(crate::cleaner::BINDING).is_err() {
            return Ok(None);
        }
        let Some(head) = self.disk()?.and_then(|d| d.head).filter(|h| h.clean) else { return Ok(None) };
        let sql = self.sql();
        // a row with room for its life (a full one would not read back)
        let Some(mut written) = written_of(&sql)?.filter(Written::has_room) else { return Ok(None) };
        let mut life = self.lifecycle()?;
        let Some(epoch) = life.mint() else { return Ok(None) };
        self.set_meta(MetaKey::Lifecycle, &serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?)?;
        self.set_meta(MetaKey::Compacting, &epoch.to_string())?;
        written.platform(epoch);
        set_written_of(&sql, &written)?;
        Ok(Some(crate::cleaner::Compact { computer: id.to_string(), head: head.encode(), epoch, until_ms: js::now_ms() + STORED_COMPACT_MS }))
    }

    /// A count of what it keeps in the bucket, as a task holding its own
    /// handles: what it reads of the computer is read now, with nothing
    /// awaited between (its saves' bytes, its disk, its life), and the task
    /// lists, counts and sends. One at a time (`counting`, until the task
    /// ends or is dropped); already under way, the count as it stands.
    fn count_task(&self, back_ms: i64, send: bool) -> CellResult<std::pin::Pin<Box<dyn std::future::Future<Output = CellResult<Stored>>>>> {
        if self.counting.get() {
            let stored = self.stored()?;
            return Ok(Box::pin(async move { Ok(stored) }));
        }
        let (id, owner) = (self.must(MetaKey::Id)?, self.must(MetaKey::Owner)?);
        let mut stored = self.stored()?;
        // never a row owed's: it is made again the same until it is taken
        if back_ms > 0 && stored.owed_from_ms.is_none() {
            stored.at_ms = stored.at_ms.map(|at| at - back_ms);
            self.set_meta(MetaKey::Stored, &stored.text())?;
        }
        let clock = self.clock();
        // a test fleet's `clean-age` settles its lives' writes as soon: its
        // disk has nothing a day old (as the cleaner's age floor)
        let settle_ms = match self.meta(MetaKey::CleanAge)?.and_then(|ms| ms.parse().ok()) {
            Some(ms) if self.cfg.test_hooks => ms,
            _ => written::SETTLE_MS,
        };
        let count = Count { disk: self.lifecycle()?.disk().then(|| fpac::disk_prefix(&id)).flatten(), saves_bytes: self.saves()?.stored_bytes(), clock, settle_ms, began: self.lifecycle()?.generation() };
        let (env, sql, counting) = (self.env.clone(), self.sql(), self.counting.clone());
        counting.set(true);
        Ok(Box::pin(async move {
            let _ends = Ends(counting);
            // its disk writes' row owed goes before its listing, which may
            // fail on a disk grown past one pass (Codex on this change's
            // first head): best effort, tried again after the count
            if send {
                if let Err(e) = send_written(&env, &sql, &id, &owner, clock).await {
                    console_error!("computer written: not sent before its count: {:?}", e.code);
                }
            }
            // a row owed goes before any count after it: the count is the next pass's
            if stored.owed_from_ms.is_none() && clock.now() >= stored.due_ms() {
                stored = count.counted(&env, &sql, stored).await?;
            }
            if send {
                stored = send_stored(&env, &sql, &id, &owner, stored, clock).await?;
                send_written(&env, &sql, &id, &owner, clock).await?;
            }
            Ok(stored)
        }))
    }

    /// The hosts the swap intercepts that need no round trip: every
    /// provider's in the catalog (an account host's as its glob, `*.under`).
    fn catalog_hosts(&self) -> Vec<String> {
        let mut hosts = self.cfg.providers.intercepts();
        hosts.sort_unstable();
        hosts.dedup();
        hosts
    }

    /// The hosts the swap intercepts: the catalog's, and each its agents'
    /// Vault secrets go to (`vault_hosts`).
    async fn swap_hosts(&self) -> CellResult<Vec<String>> {
        let mut hosts = self.catalog_hosts();
        hosts.extend(self.vault_hosts().await);
        hosts.sort_unstable();
        hosts.dedup();
        Ok(hosts)
    }

    /// The hosts its agents' Vault secrets go to, as its owner's Vault
    /// answers (`vault_usable`): none, logged, when its agents or its Vault
    /// cannot be read, so a start never fails for them.
    async fn vault_hosts(&self) -> Vec<String> {
        let agents: Vec<(String, String)> = match self.agents() {
            Ok(agents) => agents.into_iter().map(|a| (a.fragment, a.identity)).collect(),
            Err(e) => {
                self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "vault": "agents", "error": e.code }), json!({ "message": e.message }));
                return vec![];
            }
        };
        let (names, org) = self.vault_usable(&agents).await;
        let org = org.map(|(_, usable)| usable).unwrap_or_default();
        names.unwrap_or_default().0.into_iter().chain(org).flat_map(|u| u.2).collect()
    }

    /// Sets its running start `generation`'s egress intercepts again
    /// (entry.mjs `arm`: a takeover's; its start registered them before it
    /// began, `try_start`): the platform's own hosts and `hosts`, kept as
    /// armed. False: that start was superseded.
    async fn arm(&self, generation: u64, id: &str, hosts: Vec<String>) -> CellResult<bool> {
        let g = JsValue::from_f64(generation as f64);
        let disk = self.disk_props(id, generation)?;
        // a disk's stop kept for its flush keeps its idle stop moved past
        // what its guest waits, an adoption's arm too (Codex on #1567)
        let idle = match self.flushing_since(generation) {
            Some(_) => fpac::guest_flush_ms(self.flush_kept_for(generation)),
            // a move onto a disk under way: its container kept past its
            // bound, whatever its last use (moving.rs)
            None if self.move_under_way(generation) => fragment_core::computer::moving::MOVE_MAX_MS + RUNTIME_IDLE_MS,
            None => RUNTIME_IDLE_MS,
        };
        let diagnose = JsValue::from_f64(self.diagnose_until()?.unwrap_or(0) as f64);
        let armed = self.call("arm", &[g, id.into(), JsValue::from_f64(idle as f64), js::to_js(&hosts), self.codestorage_through_egress(), disk, diagnose]).await?;
        let done = armed.as_bool() == Some(true);
        if done {
            *self.armed.borrow_mut() = Some((generation, hosts));
        }
        Ok(done)
    }

    /// `arm_vault` for its guest's read of its view (a Vault secret set
    /// since its start), its failure logged: the read goes on, and the
    /// placeholder then goes out uncaught, and fills nothing.
    async fn arm_more(&self, vault_hosts: Vec<String>) {
        if let Err(e) = self.arm_vault(vault_hosts).await {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "arm": "vault", "error": e.code }), json!({ "message": e.message }));
        }
    }

    /// Has its running start's swap catch each of `vault_hosts` it does
    /// not catch yet (entry.mjs `armSwap`: those alone), so a guest that
    /// reads a placeholder reaches the swap with it: those its start asked
    /// for beside the container's start (`try_start`, whose failure this
    /// is), and any set since (its guest's view answers only after,
    /// `guest_view`). False: its start was superseded meanwhile.
    async fn arm_vault(&self, vault_hosts: Vec<String>) -> CellResult<bool> {
        let Some(generation) = self.lifecycle()?.running() else { return Ok(true) };
        // the start's own or a takeover's, as armed: the catalog's at least
        let armed = self.armed.borrow().clone().filter(|(g, _)| *g == generation).map(|(_, h)| h).unwrap_or_default();
        let mut more: Vec<String> = vault_hosts.into_iter().filter(|h| !armed.contains(h)).collect();
        more.sort_unstable();
        more.dedup();
        if more.is_empty() {
            return Ok(true);
        }
        let id = self.must(MetaKey::Id)?;
        let g = JsValue::from_f64(generation as f64);
        if self.call("armSwap", &[g, id.as_str().into(), js::to_js(&more)]).await?.as_bool() != Some(true) {
            return Ok(false);
        }
        // added to what is armed now, which another read's or its start's
        // may have changed meanwhile
        let mut hosts = self.armed.borrow().clone().filter(|(g, _)| *g == generation).map(|(_, h)| h).unwrap_or_default();
        hosts.extend(more);
        hosts.sort_unstable();
        hosts.dedup();
        *self.armed.borrow_mut() = Some((generation, hosts));
        Ok(true)
    }

    /// The Vault secrets each of its agents (`agents`, each its fragment and
    /// the identity it acts as) may use, and its owner's own keys, as its
    /// owner's Vault answers (vault.rs `names`); and beside them, asked side
    /// by side, those of the org its owner is in now (FIN-1299), with its
    /// name: each their own shadows none of, within the hosts its egress
    /// catches (`rules::beside`). A Vault, or a registry, that does not
    /// answer is logged and lends none (none): the catalog's other
    /// credentials never wait on it.
    async fn vault_usable(&self, agents: &[(String, String)]) -> (Option<crate::vault::Names>, Option<(String, Vec<crate::vault::Usable>)>) {
        let owner = match self.meta(MetaKey::Owner) {
            Ok(Some(owner)) if !agents.is_empty() => owner,
            _ => return (Some(crate::vault::Names::default()), Some((String::new(), vec![]))),
        };
        let theirs = crate::vault::names(&self.env, &owner, &owner, agents);
        let org = async {
            let Some(org) = crate::vault::org_of(&self.env, &owner).await? else { return Ok((String::new(), crate::vault::Names::default())) };
            Ok::<_, CellError>((org.name, crate::vault::names(&self.env, &fragment_core::vault::org_vault(&org.id), &owner, agents).await?))
        };
        let (theirs, org) = futures_util::future::join(theirs, org).await;
        let failed = |what: &str, e: &CellError| self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "vault": what, "error": e.code }), json!({ "message": e.message }));
        let theirs = theirs.inspect_err(|e| failed("names", e)).ok();
        let org = org.inspect_err(|e| failed("org-names", e)).ok().map(|(name, org)| {
            let tuple = |u: crate::vault::Usable| (u.0, u.1, u.2);
            let mine: Vec<_> = theirs.iter().flat_map(|t| t.0.iter().cloned().map(tuple)).collect();
            let (kept, left) = fragment_core::vault::beside(&mine, org.0.into_iter().map(tuple).collect());
            if left > 0 {
                failed("org-hosts", &CellError::invalid(format!("{left} of {name}'s secrets go past the hosts a computer catches")));
            }
            (name, kept.into_iter().map(|(a, n, h)| crate::vault::Usable(a, n, h)).collect())
        });
        (theirs, org)
    }

    /// The `own` providers `owner` holds a key for, in their Vault (none
    /// unless `asked`): one that does not answer is logged, and lends none.
    async fn own_names(&self, owner: &str, asked: bool) -> Vec<String> {
        if !asked {
            return vec![];
        }
        match crate::vault::names(&self.env, owner, owner, &[]).await {
            Ok(names) => names.1,
            Err(e) => {
                self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "vault": "own-keys", "error": e.code }), json!({ "message": e.message }));
                vec![]
            }
        }
    }

    /// The own keys its owner gave it before the move (M16: theirs, in
    /// their Vault since), handed over: each opened and sent to their Vault,
    /// one hop between the two, and never logged. The Vault takes one only
    /// where its person set or removed none since (`vault::hand_over`); each
    /// handed goes from here, taken or not, and one written while it went
    /// stays. The providers taken. None held: no hop. A Vault that does not
    /// answer leaves them owed to the next (docs/technical-debt-ledger.md,
    /// "A computer keeps its owner's own keys from before the move").
    async fn hand_over_own(&self) -> CellResult<Vec<String>> {
        let mut taken = vec![];
        // bounded: each batch deletes the rows it handed, so every key kept
        // goes before the Vault is read (Codex, #1345); past
        // `OWN_HANDOVER_BATCHES` batches the rest go at the next touch
        for _ in 0..OWN_HANDOVER_BATCHES {
            let rows = self.rows(&format!("SELECT provider, sealed, set_at FROM own_keys ORDER BY provider LIMIT {}", fragment_core::vault::SECRETS_MAX), vec![])?;
            if rows.is_empty() {
                break;
            }
            let owner = self.must(MetaKey::Owner)?;
            let scope = crate::keys::scope(SEAL_CLASS, &self.state);
            let text = |r: &Value, k: &str| r[k].as_str().unwrap_or_default().to_string();
            let mut keys = Vec::with_capacity(rows.len());
            for r in &rows {
                let opened = crate::keys::open(&self.env, &scope, &text(r, "sealed")).await?;
                let key = String::from_utf8(opened.plaintext).map_err(|_| CellError::host("an own key that is not text"))?;
                keys.push(crate::vault::Handed(text(r, "provider"), key, r["set_at"].as_i64().unwrap_or(0)));
            }
            let batch = crate::vault::hand_over(&self.env, &owner, &keys).await?;
            for r in &rows {
                self.exec("DELETE FROM own_keys WHERE provider = ? AND sealed = ?", vec![text(r, "provider").into(), text(r, "sealed").into()])?;
            }
            // its providers and counts, never a key
            console_log!("{{\"computer\":{:?},\"ownKeys\":\"handed\",\"handed\":{},\"taken\":{:?},\"owed\":{}}}", self.meta(MetaKey::Id)?.unwrap_or_default(), rows.len(), batch, self.owed_own()?.len());
            taken.extend(batch);
        }
        Ok(taken)
    }

    /// `hand_over_own`, its failure logged: those not handed stay owed.
    /// Started only by its owner's view reads (`GET /api/computers[/{id}]`)
    /// and connections read (`computer/own-keys`), and its agent's own call
    /// (`credentials`): never by a start, an exit, a takeover or its guest's
    /// request, whose work in the background slowed a frozen container's
    /// destroy past its bound (#1343).
    async fn hand_over_logged(&self) {
        if let Err(e) = self.hand_over_own().await {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "ownKeys": "owed", "error": e.code }), json!({ "message": e.message }));
        }
    }

    /// The providers it still holds an own key for from before the move,
    /// owed to its owner's Vault.
    fn owed_own(&self) -> CellResult<Vec<String>> {
        let rows = self.rows("SELECT provider FROM own_keys ORDER BY provider", vec![])?;
        Ok(rows.iter().filter_map(|r| r["provider"].as_str().map(str::to_string)).collect())
    }

    /// Whether the guest reaches code.storage through its egress
    /// (`egress_codestorage`): a local fleet's, at a loopback address.
    fn codestorage_through_egress(&self) -> JsValue {
        JsValue::from_bool(fragment_core::codestorage::guest_api(&self.cfg.codestorage().api).is_some())
    }

    /// The environment every image may rely on (docs/computers.md).
    fn guest_env(&self, id: &str, image: &str, plan: &Restore) -> Value {
        let mut env = json!({
            "FRAGMENT_COMPUTER": id,
            "FRAGMENT_API": "http://api.fragment.internal",
            "FRAGMENT_MODEL": "http://model.fragment.internal",
            "FRAGMENT_IMAGE": image,
        });
        // the address its runtime's intercepts take every name at: the
        // guest pins the platform's names to it before it looks one up
        if let Some(pin) = &self.cfg.computer_pin {
            env["FRAGMENT_INTERNAL_PIN"] = json!(pin);
        }
        match plan {
            Restore::Backup => env["RESTORE_PENDING"] = json!("1"),
            // its boot mounts /data from its disk (docs/computers.md, "A disk"),
            // and on SIGTERM waits for its final flush past the platform's own wait
            Restore::Disk => {
                env["FRAGMENT_DISK"] = json!("fpac");
                env["FRAGMENT_DISK_FLUSH_MS"] = json!(fpac::guest_flush_ms(fpac::flush_kept_ms(self.rules().unsaved_max_ms)).to_string());
            }
            Restore::Snapshot { .. } | Restore::Nothing => {}
        }
        env
    }

    /// What its disk's route answers start `generation`'s guest
    /// (cell/fpac.mjs's `disk`): the only disk it reaches, the only life it
    /// writes under (its epoch, the generation), and the head it opens
    /// from, as stored now. Null for a computer on no disk.
    fn disk_props(&self, id: &str, generation: u64) -> CellResult<JsValue> {
        // on no disk, a move's while one runs (moving.rs), else none
        let Some(disk) = self.disk()? else { return self.move_props(id, generation) };
        let prefix = fpac::disk_prefix(id).ok_or_else(|| CellError::host(format!("{id} names no disk")))?;
        let name = prefix.trim_start_matches("disks/").trim_end_matches('/').to_string();
        let mut props = json!({ "prefix": prefix, "name": name, "epoch": generation, "volume": disk.volume, "head": disk.head.map(|h| h.encode()) });
        // the lever's outage (`fpac-refuse-at-stop`): its route answers 503
        // until then, to map pages' gets alone when `refusePages`
        if let Some((until, pages)) = self.refuse_until.get().filter(|(u, _)| *u > self.now()) {
            props["refuseUntil"] = json!(until);
            props["refusePages"] = json!(pages);
        }
        Ok(js::to_js(&props))
    }

    /// One start: from the snapshot when it caches the current save for the
    /// pinned image, else the image (restoring the save, behind the restore
    /// gate; docs/computers.md, "Saves and what a wake restores"). Any
    /// failure destroys what started. A start from the snapshot that fails
    /// forgets the snapshot and reports `SnapshotFailed`, which the lifecycle
    /// answers with a start from the image and the save in the same wake, no
    /// strike against the computer . A start whose save will never
    /// restore (its archive gone or altered) marks it unusable and reports
    /// `RestoreFailed`, which starts it again at once from the save before
    /// it, when there is one . A start that comes up records what it
    /// restored, and logs it (P7).
    async fn start(&self, generation: u64) -> Event {
        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
        log_start(self.starts.borrow_mut().begin(&id, generation, self.now()));
        // lesson 6: a container a new isolate found running is never ours to
        // reuse half-known, nor is an earlier start's that is not gone yet:
        // it goes before this one starts. One that outlives its destroy (a
        // sleep's snapshot the runtime still takes holds it) holds this
        // start up: nothing of it ran or was planned, and nothing is forgotten
        match self.earlier_runs().await {
            Ok(false) => {}
            Ok(true) => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Blocked);
                return Event::StartBlocked { generation };
            }
            Err(e) => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Start);
                return Event::StartFailed { generation, why: e.message };
            }
        }
        let planned = match self.plan(generation).await {
            Ok(p) => p,
            Err(e) => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Start);
                return Event::StartFailed { generation, why: e.message };
            }
        };
        self.starts.borrow_mut().planned(generation, planned.facts);
        if planned.plan == Restore::Disk {
            // what its last sleep left unshipped, the DO's own reading then
            let slept_unshipped = self.disk().ok().flatten().and_then(|d| d.slept_unshipped);
            self.starts.borrow_mut().disk(generation, DiskFacts { slept_unshipped, ..Default::default() });
        }
        let from = planned.plan.source();
        let save_id = planned.save.as_ref().map(|s| s.id.clone());
        let started = self.try_start(generation, &planned).await;
        // overtaken, nothing of it is this start's to destroy or report failed
        if started.as_ref().is_err_and(|e| !matches!(e, Unstarted::Overtaken)) {
            // what it destroys below ends as this start's failure, reported
            // by the event this answers, so the end is not a crash too: it
            // would count a second strike, and start again with no pause
            // (#1004). Stored, so an isolate after this one knows it too.
            self.start_failing(generation);
            self.stall_failing_start().await;
            if planned.freeze {
                // its exit is this failure's now (`start_failing`), no crash
                let _ = self.call("signal", &[JsValue::from_f64(generation as f64), JsValue::from_f64(SIGKILL)]).await;
            }
        }
        match started {
            Ok(()) => {
                // (a disk's guest that read its view kept it as come up:
                // `computer/guest`)
                let came_up = |s: &mut Saves| s.came_up(generation, from, save_id.as_deref(), planned.reference.as_deref(), self.now()).map(|r| (r, s.rollbacks()));
                match self.update_saves(came_up) {
                    // one line per start that came up (lesson 14): what it restored
                    Ok(Some((restored, rollbacks))) => console_log!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "restored": restored, "rollbacks": rollbacks })),
                    Ok(None) => {}
                    Err(e) => self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "failed": "restored", "generation": generation, "error": e.code }), json!({ "message": e.message })),
                }
                // a wake refused before (the ledger's why) is no longer so
                if let Err(e) = self.delete_meta(MetaKey::Note) {
                    self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "failed": "note", "generation": generation, "error": e.code }), json!({ "message": e.message }));
                }
                Event::Ready { generation }
            }
            Err(Unstarted::Overtaken) => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Blocked);
                console_log!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "start": generation, "overtaken": "as it started" }));
                Event::StartBlocked { generation }
            }
            Err(Unstarted::Unusable(why)) if from == RestoreSource::Disk => {
                // its guest found its disk's head would not mount: the head
                // before its newest life's is next, at once and no strike
                // (that life's writes lost, and logged); with none, a strike
                self.starts.borrow_mut().failing(generation, start_line::Failed::Unusable);
                // decided from the heads this start was handed (its guest's
                // own claim may have moved the stored one since: that is this
                // start's, never another life's), while this start still runs
                // (one after it, begun as this one awaited, is not this
                // start's to roll back under) and the head stored is the one
                // handed or this start's own (Codex on #1552)
                let handed = self.disk_handed.borrow_mut().take().filter(|h| h.0 == generation);
                let runs = self.lifecycle().ok().and_then(|l| l.running()) == Some(generation);
                let disk = self.disk().ok().flatten();
                let stored = disk.and_then(|d| d.head);
                // a disk none of whose lives came up holds nothing of anyone's
                let came_up = disk.is_none_or(|d| d.came_up);
                let (fell, older) = match handed {
                    Some((_, head, back, found)) if runs && (stored == head || stored.is_some_and(|s| s.epoch == generation)) => match fpac::fallback(head.as_ref(), back.as_ref(), found, came_up) {
                        fpac::Fallback::To(b) => {
                            let moved = self.set_disk_heads(Some(&b), None).is_ok();
                            (Some(b.encode()), moved)
                        }
                        fpac::Fallback::Fresh => {
                            // a new disk: none of its lives has come up yet
                            let moved = self.set_disk_heads(None, None).is_ok() && self.exec("UPDATE disk SET came_up = 0 WHERE id = 0", vec![]).is_ok();
                            (Some("none (a new disk)".to_string()), moved)
                        }
                        fpac::Fallback::Nowhere => (None, false),
                    },
                    _ => (None, false),
                };
                let found = handed.map_or(fpac::Unopened::Unusable, |h| h.3);
                if let Some(to) = fell.as_ref().filter(|_| older) {
                    if let Err(e) = self.set_meta(MetaKey::DiskFell, &json!({ "generation": generation, "found": found.name(), "to": to }).to_string()) {
                        self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "disk": "fell unkept", "error": e.code }), json!({ "message": e.message }));
                    }
                }
                self.say(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "disk": "unusable", "generation": generation, "found": found.name(), "head": stored.map(|h| h.encode()), "fellBackTo": fell.filter(|_| older) }), json!({ "why": why }));
                let _ = self.destroy(generation, "its disk would not mount").await;
                Event::RestoreFailed { generation, why, older }
            }
            Err(Unstarted::Unusable(why)) => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Unusable);
                let id = save_id.expect("only a start from a save finds it unusable");
                let older = self.update_saves(|s| s.unusable(&id)).unwrap_or(false);
                self.say(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "save": "unusable", "id": id, "generation": generation, "older": older }), json!({ "why": why }));
                let _ = self.destroy(generation, "its save would not restore").await;
                Event::RestoreFailed { generation, why, older }
            }
            Err(Unstarted::NoRoom(why)) => {
                // Paul, 2026-11-20: "rollback is preferred to being stuck".
                // It is set aside, kept and exportable, and the save before
                // it is next, at once and no strike; with none older, a
                // strike as any failed start, its save kept current
                self.starts.borrow_mut().failing(generation, start_line::Failed::NoRoom);
                let id = save_id.expect("only a start from a save restores one");
                let set = self.update_saves(|s| s.too_big(&id, self.now()));
                let older = matches!(set, Ok(Some(_)));
                self.say(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "save": "no_room", "id": id, "generation": generation, "setAside": older }), json!({ "why": why }));
                for record in set.ok().flatten().unwrap_or_default() {
                    console_error!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "unforgotten": record["id"] }));
                }
                let _ = self.destroy(generation, "its save did not fit its disk").await;
                Event::RestoreFailed { generation, why, older }
            }
            Err(Unstarted::Failed(e)) if from == RestoreSource::Snapshot => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Snapshot);
                // forgotten before the destroy: any start after it restores
                // the save
                let forgot = self.update_saves(|s| s.snapshot_failed());
                self.say(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "snapshot": "failed", "generation": generation, "forgot": forgot.ok().flatten() }), json!({ "why": e.message }));
                let _ = self.destroy(generation, "the snapshot did not start").await;
                Event::SnapshotFailed { generation, why: e.message }
            }
            Err(Unstarted::Dead(why)) if from == RestoreSource::Disk => {
                // its guest never read its view: its disk not mounted in
                // time, or its boot stuck. A failed start, as any
                self.starts.borrow_mut().failing(generation, start_line::Failed::Dead);
                self.say(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "disk": "dead", "generation": generation }), json!({ "why": why }));
                let _ = self.destroy(generation, "its disk start came up dead").await;
                Event::StartFailed { generation, why }
            }
            Err(Unstarted::Dead(why)) => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Dead);
                // as a snapshot that would not start : its snapshot
                // forgotten and its container destroyed, whose exit is this
                // report's to make (`start_failing`), and the same wake starts the
                // image and the save, no strike. Its own line, so the logs
                // count how often a snapshot's restore comes up dead (#362).
                let forgot = self.update_saves(|s| s.snapshot_failed());
                self.say(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "snapshot": "dead", "generation": generation, "from": from, "forgot": forgot.ok().flatten() }), json!({ "why": why }));
                let _ = self.destroy(generation, "it came up dead").await;
                Event::SnapshotFailed { generation, why }
            }
            Err(Unstarted::Failed(e)) => {
                self.starts.borrow_mut().failing(generation, start_line::Failed::Start);
                let _ = self.destroy(generation, "the start failed").await;
                Event::StartFailed { generation, why: e.message }
            }
        }
    }

    /// What the start `generation` restores, recorded as the start under
    /// way. Nothing awaits between reading the saves and recording it.
    async fn plan(&self, generation: u64) -> CellResult<Planned> {
        let image = self.must(MetaKey::Image)?;
        // what the start runs is what it looked at: the version it comes up on
        let reference = self.look().await?;
        // a disk's start restores nothing: its guest mounts its disk, and
        // the start waits for its first read of its view, made once it is
        // mounted (the lever's `alive-check` may shorten that wait)
        if self.disk()?.is_some() {
            let new_image = self.update_saves(|s| {
                let new_image = s.last_image().map(|ran| Some(ran) != reference.as_deref());
                s.starting(generation, Restore::Disk.source());
                new_image
            })?;
            let lever = self.take_alive_check()?;
            let alive_ms = Some(lever.map_or(DISK_ALIVE_MS, |(ms, _)| ms));
            let facts = Facts { path: Restore::Disk.source(), why: None, bytes: None, new_image };
            return Ok(Planned { plan: Restore::Disk, image, reference, save: None, alive_ms, freeze: lever.is_some_and(|(_, freeze)| freeze), facts });
        }
        let snapshots = reference.as_deref().filter(|_| self.cfg.computer_snapshots);
        let fell_back = self.lifecycle().is_ok_and(|l| l.fell_back());
        let (plan, save, facts) = self.update_saves(|s| {
            let plan = s.plan(snapshots);
            // its line's: why a whole restore, and whether it runs another image
            // (what it runs: a snapshot's own image, `Saves::plan`)
            let runs = match &plan {
                Restore::Snapshot { image, .. } => Some(image.as_str()),
                Restore::Backup | Restore::Nothing | Restore::Disk => reference.as_deref(),
            };
            let (why, new_image) = (s.full_why(snapshots, fell_back), s.last_image().map(|ran| Some(ran) != runs));
            s.starting(generation, plan.source());
            let save = s.current().cloned().filter(|_| plan != Restore::Nothing);
            let bytes = save.as_ref().map(|s| s.records.iter().filter_map(|r| r["size"].as_u64()).sum());
            let facts = Facts { path: plan.source(), why, bytes, new_image };
            (plan, save, facts)
        })?;
        assert_eq!(plan == Restore::Nothing, save.is_none(), "a start restores the save there is");
        // a snapshot runs the image it was taken of: the pinned one, or the
        // one it ran while its update waits for room (`Saves::plan`)
        let reference = match &plan {
            Restore::Snapshot { image, .. } => Some(image.clone()),
            Restore::Backup | Restore::Nothing | Restore::Disk => reference,
        };
        // a start from a snapshot waits for its guest (#362); the lever's
        // `alive-check` makes its next start wait so, whatever it restores
        let lever = self.take_alive_check()?;
        let alive_ms = match (&plan, lever) {
            (_, Some((ms, _))) => Some(ms),
            (Restore::Snapshot { .. }, None) => Some(ALIVE_MS),
            (Restore::Backup | Restore::Nothing | Restore::Disk, None) => None,
        };
        let freeze = lever.is_some_and(|(_, freeze)| freeze);
        Ok(Planned { plan, image, reference, save, alive_ms, freeze, facts })
    }

    /// The lever's `alive-check` for the start that takes it, once: `(ms,
    /// freeze)`.
    fn take_alive_check(&self) -> CellResult<Option<(i64, bool)>> {
        let Some(text) = self.meta(MetaKey::AliveCheck)? else { return Ok(None) };
        self.delete_meta(MetaKey::AliveCheck)?;
        let v: Value = crate::json_text(&text).map_err(|e| CellError::host(format!("the alive-check lever's record: {e}")))?;
        let ms = v["ms"].as_i64().filter(|ms| *ms > 0 && *ms <= ALIVE_MS).ok_or_else(|| CellError::host("the alive-check lever's record names no ms"))?;
        Ok(Some((ms, v["freeze"] == true)))
    }

    /// Whether a container still runs here once destroyed (`0`: whatever
    /// runs, an earlier start's or one an isolate before this one left).
    async fn earlier_runs(&self) -> CellResult<bool> {
        Ok(js::invoke(&self.host()?, "running", &[]).await?.as_bool() == Some(true) && !self.destroy(0, "a new start").await?)
    }

    async fn try_start(&self, generation: u64, planned: &Planned) -> Result<(), Unstarted> {
        let id = self.must(MetaKey::Id)?;
        let g = JsValue::from_f64(generation as f64);
        if planned.plan == Restore::Disk {
            // what its sleep keeps its container for, as its guest is told
            // (`flush_kept_for`): a bound changed later never outlasts it
            let kept = fpac::flush_kept_ms(self.rules().unsaved_max_ms);
            self.set_meta(MetaKey::DiskFlushKept, &format!("{generation} {kept}")).map_err(Unstarted::Failed)?;
        }
        let env = js::to_js(&self.guest_env(&id, &planned.image, &planned.plan));
        let snapshot_js = match &planned.plan {
            Restore::Snapshot { id, .. } => JsValue::from_str(id),
            Restore::Backup | Restore::Nothing | Restore::Disk => JsValue::NULL,
        };
        let disk = match planned.plan {
            Restore::Disk => {
                let d = self.disk()?.ok_or_else(|| CellError::host("a disk start of a computer on no disk"))?;
                *self.disk_handed.borrow_mut() = Some((generation, d.head, d.back, fpac::Unopened::Unusable));
                self.disk_props(&id, generation)?
            }
            _ => JsValue::NULL,
        };
        // the size its awake time is priced at (decision 13's, by default)
        let size = fragment_core::price::instance_size(fragment_core::price::INSTANCE).map_err(CellError::host)?;
        // what its egress catches before it starts: the platform's hosts and
        // the catalog's, asking nothing; its agents' Vault secrets' hosts
        // too when its guest may run at once (nothing restored, a disk, a
        // snapshot), asked first as before, so no guest ever runs with one
        // uncaught (`Plan::vault_asked`)
        let asked = planned.plan.vault_asked();
        let mut hosts = self.catalog_hosts();
        if asked == VaultAsked::Before {
            hosts.extend(self.vault_hosts().await);
            hosts.sort_unstable();
            hosts.dedup();
        }
        // a wipe that began while this start awaited starts nothing: one
        // begun before the host's start is seen here, and one begun while
        // the host registers the intercepts is the host's to see (its
        // destroy overtakes the start, which answers false)
        if self.wiped.get() {
            return Err(wiped_computer().into());
        }
        let started_ms = self.now();
        // every intercept registered before the container starts, all at
        // once: its guest's first call never races them (entry.mjs `start`)
        let diagnose = JsValue::from_f64(self.diagnose_until()?.unwrap_or(0) as f64);
        let args = [g.clone(), planned.image.as_str().into(), snapshot_js, env, js::to_js(&size), id.as_str().into(), js::to_js(&hosts), self.codestorage_through_egress(), JsValue::from_f64(RUNTIME_IDLE_MS as f64), disk, diagnose];
        // as armed from its start, for a read of its view during it to add to
        *self.armed.borrow_mut() = Some((generation, hosts));
        // a guest held until the start lets it go (a restore's gate): its
        // Vault hosts asked beside the start, never before it, and caught
        // before the start lets it go (any set since, its view's read
        // catches before it answers; `arm_more`)
        let beside = async {
            match asked {
                VaultAsked::Beside => self.vault_hosts().await,
                VaultAsked::Before => vec![],
            }
        };
        let (started, vault) = futures_util::future::join(self.call("start", &args), beside).await;
        if started?.as_bool() != Some(true) {
            return Err(Unstarted::Overtaken);
        }
        // before its guest is let go (a restore's gate): a host that will
        // not register fails the start, as any intercept does
        if !self.arm_vault(vault).await? {
            return Err(Unstarted::Overtaken);
        }
        if self.lever_take(MetaKey::FailStarts) {
            // the lever's `fail-starts`: a start that fails with its container up
            return Err(CellError::host(format!("start {generation} failed (the test lever)")).into());
        }
        if planned.freeze {
            // the lever's dead start: its guest stopped once its container is
            // up, before a restore's gate opens, so it never reads its view
            self.exec_ready(&g).await?;
            if self.call("signal", &[g.clone(), JsValue::from_f64(SIGSTOP)]).await?.as_bool() != Some(true) {
                return Err(CellError::host(format!("start {generation}'s guest could not be stopped (the lever's freeze)")).into());
            }
        }
        match &planned.plan {
            Restore::Backup => {
                self.exec_ready(&g).await?;
                self.starts.borrow_mut().up(generation, self.now());
                let save = planned.save.as_ref().expect("a start from the save has its records");
                // the lever's `fail-restore`: a restore of this save stops for
                // want of room, as the sandbox runtime's guard stops one on a
                // disk it no longer fits (2026-11-20), heard as that is
                let lever = self.meta(MetaKey::FailRestore)?.is_some_and(|n| n == save.number.to_string());
                // a directory's record before any inside it, as it was taken;
                // together within `RESTORE_MS`, each given what is left
                let until = self.now() + RESTORE_MS;
                for record in &save.records {
                    let left = JsValue::from_f64((until - self.now()).max(1) as f64);
                    let restored = match lever {
                        true => Err(CellError::host(format!("restore stopped with ~203 MB free, below the 268435456 byte floor (the test lever's fail-restore of save {})", save.number))),
                        false => self.call("restore", &[g.clone(), js::to_js(record), left]).await,
                    };
                    let of = |why: &str| format!("save {}'s {}: {why}", save.number, record["dir"].as_str().unwrap_or("?"));
                    // a save that no longer fits its disk (the host's typed
                    // `ENOSPC`, or the runtime's guard in its words), told
                    // from every other failure, which may pass
                    let answer = match restored {
                        Err(e) if restore_found_no_room(&e.message) => return Err(Unstarted::NoRoom(of(&e.message))),
                        r => js::from_js(&r?).map_err(CellError::host)?,
                    };
                    if let Some(why) = answer["noRoom"].as_str() {
                        return Err(Unstarted::NoRoom(of(why)));
                    }
                    if let Some(why) = answer["unusable"].as_str() {
                        return Err(Unstarted::Unusable(of(why)));
                    }
                }
                // the image's check, behind the gate: nothing reads /data yet
                let argv = js::to_js(&json!(["sh", "-c", CHECK]));
                let out = js::from_js(&self.call("exec", &[g.clone(), argv, JsValue::from_f64(CHECK_EXEC_MS as f64)]).await?).map_err(CellError::host)?;
                let said = out["output"].as_str().unwrap_or("").trim().chars().rev().take(300).collect::<String>().chars().rev().collect::<String>();
                match out["exitCode"].as_i64() {
                    Some(0) => {}
                    Some(CHECK_UNUSABLE) => return Err(Unstarted::Unusable(format!("save {}'s check: {said}", save.number))),
                    code => return Err(CellError::host(format!("the image's check of save {} exited {code:?}: {said}", save.number)).into()),
                }
                // its disk as restored, before the gate lets its guest go:
                // read after, the read raced the guest's first seconds, the
                // start's slowest moment (FIN-462)
                self.read_disk(generation, false).await;
                self.mark(&g, RESTORED_MARK, MARK_EXEC_MS).await.map_err(|e| CellError::host(format!("opening the restore gate: {}", e.message)))?;
                self.starts.borrow_mut().data(generation, self.now());
            }
            Restore::Snapshot { .. } => {
                // its sleep held the guest before it took the snapshot: a
                // container started from it must not wake held
                self.exec_ready(&g).await?;
                self.starts.borrow_mut().up(generation, self.now());
                // its disk, before its guest is let go (as a restore's)
                self.read_disk(generation, false).await;
                // unless its owner's sleep held it meanwhile (`lets_go`, Codex
                // on #1378), in one try as any let-go: its guest may already
                // run, its markers' lifetime past (a snapshot keeps their
                // write's time), so a failed let-go fails no start, whose
                // fallback would drop what it did (Codex on FIN-1176)
                self.unhold(generation, true, false).await;
            }
            // its boot mounts its disk and its guest runs: nothing to restore
            Restore::Nothing | Restore::Disk => {}
        }
        if let Some(bound) = planned.alive_ms {
            let waited = self.heard_from(generation, started_ms, bound).await?;
            console_log!("{}", json!({ "computer": id, "alive": generation, "heardInMs": waited }));
        }
        Ok(())
    }

    /// Reads the disk of start `generation`'s container and keeps it
    /// (`Saves::measured`), which its owner's notices tell: in its start
    /// (`DISK_READ`), its restore in place and its guest not yet let go
    /// (`try_start`), and after each awake save (`reads_disk_after`), with
    /// what its `/data` restores to (`sizes`: `sizes_read`, leaving out what
    /// that save did), a line of its own. Best effort: a read that fails is
    /// logged and changes nothing.
    async fn read_disk(&self, generation: u64, sizes: bool) -> Option<fragment_core::computer::ComputerDisk> {
        let at = self.now();
        let (read, bound, keep) = if sizes { (sizes_read(&self.left_out.borrow()), SIZES_READ_MS, fragment_core::computer::SIZES_READ_MAX_BYTES) } else { (DISK_READ.to_string(), DISK_READ_MS, 4096) };
        // on a disk, its /data is a filesystem of its own (Codex on #1552),
        // whose used bytes are its data: its own count, never a walk's
        let on_disk = self.lifecycle().is_ok_and(|l| l.disk());
        let read = if on_disk { fragment_core::computer::read_on_disk(&read) } else { read };
        let argv = js::to_js(&json!(["sh", "-c", read]));
        let read = self.call("exec", &[JsValue::from_f64(generation as f64), argv, JsValue::from_f64(bound as f64), JsValue::from_f64(keep as f64)]).await.and_then(|o| js::from_js(&o).map_err(CellError::host));
        // a sizes read's answer is read whatever its exit (a walk that a
        // file vanished from still printed its df: Codex on #1421)
        let (out, exit, failed) = match read {
            Ok(o) if sizes || o["exitCode"] == 0 => (o["output"].as_str().unwrap_or_default().to_string(), o["exitCode"].clone(), None),
            Ok(o) => (String::new(), o["exitCode"].clone(), None),
            // its code alone: a timeout's message holds the command, and its
            // patterns name a person's files (Codex on #1426)
            Err(e) => (String::new(), Value::Null, Some(format!("{:?}", e.code))),
        };
        let disk = if on_disk { fragment_core::computer::disk_of_df_on_disk(&out, at, generation) } else if sizes { disk_of_sizes(&out, at, generation) } else { disk_of_df(&out, at, generation) };
        let kept = disk.map(|d| self.disk_measured(d));
        // what takes its disk, its owner's Storage: a cache of its own (paths
        // of a person's files: kept, never logged)
        if let Some(found) = sizes.then(|| fragment_core::computer::sizes_of(&out, at)).flatten() {
            let stored = serde_json::to_string(&found).map_err(|e| CellError::host(e.to_string())).and_then(|j| self.set_meta(MetaKey::Sizes, &j));
            match stored {
                Ok(()) => console_log!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "sizes": { "folders": found.folders.len(), "files": found.files.len() }, "generation": generation })),
                Err(e) => self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "sizes": "unkept", "error": e.code }), json!({ "message": e.message })),
            }
        }
        match (disk, kept) {
            // one line per read (lesson 14): its size, what is free, what its
            // /data restores to, and the room that leaves (as kept)
            (Some(d), Some(Ok(_))) => {
                let room = self.saves().ok().and_then(|s| s.disk()).map(|k| fragment_core::computer::room(&k));
                console_log!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "disk": { "total": d.total, "free": d.free, "data": d.data, "room": room }, "generation": generation }))
            }
            // its exit and its answer's length alone: its answer names a
            // person's files (Codex on #1426); the exec's error's code, if any
            _ => console_error!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "disk": "unread", "generation": generation, "exit": exit, "answerBytes": out.len(), "error": failed })),
        }
        disk
    }

    /// A disk's Storage as it sleeps (docs/computers.md, "A disk"): one
    /// `df` of its `/data` (`DISK_SLEEP_ARGV`, run as it is: core pins it to
    /// that command alone, no walk beside it), its used bytes its data, kept
    /// and told as any read's (`read_disk`'s line). Best effort, as a read is.
    async fn measure_asleep(&self, generation: u64) {
        let at = self.now();
        let argv = js::to_js(&fragment_core::computer::DISK_SLEEP_ARGV);
        let read = self.call("exec", &[JsValue::from_f64(generation as f64), argv, JsValue::from_f64(DISK_READ_MS as f64), JsValue::from_f64(4096.0)]).await.and_then(|o| js::from_js(&o).map_err(CellError::host));
        let (out, exit, failed) = match read {
            Ok(o) if o["exitCode"] == 0 => (o["output"].as_str().unwrap_or_default().to_string(), o["exitCode"].clone(), None),
            Ok(o) => (String::new(), o["exitCode"].clone(), None),
            Err(e) => (String::new(), Value::Null, Some(format!("{:?}", e.code))),
        };
        let disk = fragment_core::computer::disk_of_df_on_disk(&out, at, generation);
        match disk.map(|d| (d, self.disk_measured(d))) {
            Some((d, Ok(_))) => {
                let room = self.saves().ok().and_then(|s| s.disk()).map(|k| fragment_core::computer::room(&k));
                console_log!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "disk": { "total": d.total, "free": d.free, "data": d.data, "room": room }, "generation": generation }))
            }
            _ => console_error!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "disk": "unread", "generation": generation, "exit": exit, "answerBytes": out.len(), "error": failed })),
        }
    }

    /// Waits, at most `bound_ms`, for the guest of the start made at
    /// `started_ms` to read its own view (`fragment_core::computer::alive`):
    /// a container Cloudflare restores from a snapshot can come up dead,
    /// taking the DO's execs for a moment and then nothing, its guest never
    /// heard from (#362). Answers how long it waited.
    /// A disk's boot that found its head would not mount says so before
    /// it exits (`computer/disk-unusable`): answered at once as `Unusable`.
    async fn heard_from(&self, generation: u64, started_ms: i64, bound_ms: i64) -> Result<i64, Unstarted> {
        let waiting = self.now();
        // bounded: `alive` answers `Dead` once `bound_ms` pass
        loop {
            let now = self.now();
            let unusable = self.disk_unusable.borrow_mut().take_if(|(g, _, _)| *g == generation);
            if let Some((_, why, found)) = unusable {
                if let Some(handed) = self.disk_handed.borrow_mut().as_mut().filter(|h| h.0 == generation) {
                    handed.3 = found;
                }
                return Err(Unstarted::Unusable(format!("its disk's head: {why}")));
            }
            match alive(self.heard_ms.get(), started_ms, waiting, now, bound_ms) {
                Alive::Heard => return Ok(now - waiting),
                Alive::Dead => return Err(Unstarted::Dead(format!("its guest did not read its view within {} s of its start", bound_ms / 1000))),
                Alive::Waiting => Delay::from(std::time::Duration::from_millis(100)).await,
            }
        }
    }

    /// Waits for the container of start `g` to take an exec.
    async fn exec_ready(&self, g: &JsValue) -> CellResult<()> {
        let up = self.call("execReady", &[g.clone(), JsValue::from_f64(EXEC_READY_MS as f64)]).await?;
        if up.as_bool() != Some(true) {
            return Err(CellError::host(format!("the container took no exec within {}s", EXEC_READY_MS / 1000)));
        }
        Ok(())
    }

    /// Runs one of the DO's markers (`script`, through `sh -c`) in the
    /// container of start `g`, within `ms`.
    async fn mark(&self, g: &JsValue, script: &str, ms: i64) -> CellResult<()> {
        let argv = js::to_js(&json!(["sh", "-c", script]));
        let out = js::from_js(&self.call("exec", &[g.clone(), argv, JsValue::from_f64(ms as f64)]).await?).map_err(CellError::host)?;
        if out["exitCode"] != 0 {
            return Err(CellError::host(format!("`{script}` answered {}: {}", out["exitCode"], out["output"])));
        }
        Ok(())
    }

    /// An exit of start `generation`'s container, as the lifecycle should
    /// hear it: one its start found failed and destroys is that start's to
    /// report (`StartFailed`, `RestoreFailed`, `SnapshotFailed`), so its wake
    /// goes on in one place: nothing here. One from the snapshot that
    /// stopped on its own before it came up is the start's own failure (the
    /// snapshot is forgotten), never a strike. `why`: the runtime's own
    /// word on it, when it said one: logged, and read only for whether it
    /// refused the start for want of room (`refused_for_room`); its owner
    /// never reads it (docs/security/error-responses.md).
    fn exit_of(&self, generation: u64, why: Option<String>) -> CellResult<Option<Event>> {
        if let Some(why) = &why {
            console_log!("{}", json!({ "computer": self.meta(MetaKey::Id)?, "exited": generation, "why": why }));
        }
        // a failing start's own destroy is the lifecycle's to tell from a
        // crash (`Phase::Starting`'s `destroying`): reported as it is
        let starting = matches!(self.lifecycle()?.phase, Phase::Starting { generation: g, destroying: false, .. } if g == generation);
        if starting && self.saves()?.start_from(generation) == Some(RestoreSource::Snapshot) {
            let forgot = self.update_saves(|s| s.snapshot_failed())?;
            console_log!("{}", json!({ "computer": self.meta(MetaKey::Id)?, "snapshot": "stopped", "generation": generation, "forgot": forgot }));
            return Ok(Some(Event::SnapshotFailed { generation, why: "its container stopped as it started from the snapshot".into() }));
        }
        let no_room = why.as_deref().is_some_and(refused_for_room);
        Ok(Some(Event::Exited { generation, no_room }))
    }

    /// Its start `generation` failed and destroys what it started next:
    /// the lifecycle keeps that (`Event::StartFailing`), so the container's
    /// exit is no crash, whichever isolate hears it. Its step changes
    /// nothing else (no action, the same deadline). Logged, never failed:
    /// one missed is that exit counted as a crash, as before it was kept.
    fn start_failing(&self, generation: u64) {
        let applied = (|| -> CellResult<()> {
            let mut life = self.lifecycle()?;
            let event = Event::StartFailing { generation };
            let logged = json!(event);
            let step = life.apply_with(event, self.now(), &self.rules());
            assert!(step.actions.is_empty() && step.ended.is_none(), "a start's failing asks for nothing");
            self.say(json!({ "computer": self.meta(MetaKey::Id)?, "event": unpathed(logged.clone()), "phase": unpathed(json!(life.phase)) }), json!({ "event": logged, "phase": life.phase }));
            self.set_meta(MetaKey::Lifecycle, &serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?)
        })();
        if let Err(e) = applied {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "start_failing": generation, "error": e.code }), json!({ "message": e.message }));
        }
    }

    /// The lever's `stall-failing-start`, taken once: a failing start waits
    /// its ms between storing that it fails and its destroy, the gap an
    /// isolate that goes leaves (a test crashes the node in it).
    /// A lever's count of failures still to make (`key`), one taken:
    /// whether there was one (`fail-starts`, `fail-takeover-destroys`).
    fn lever_take(&self, key: MetaKey) -> bool {
        let Ok(Some(n)) = self.meta(key) else { return false };
        let n = n.parse::<u32>().unwrap_or(0);
        let _ = if n <= 1 { self.delete_meta(key) } else { self.set_meta(key, &(n - 1).to_string()) };
        n > 0
    }

    async fn stall_failing_start(&self) {
        self.lever_wait(MetaKey::StallFailingStart, STALL_FAILING_START_MAX_MS).await;
    }

    /// Whether a container runs here now.
    async fn container_running(&self) -> bool {
        self.call("running", &[]).await.is_ok_and(|r| r.as_bool() == Some(true))
    }

    /// Destroys the container of start `generation` (0: whatever runs) and
    /// waits for it to be gone, within `DESTROY_MS`: whether it is.
    async fn destroy(&self, generation: u64, reason: &str) -> CellResult<bool> {
        let gone = self.call("destroy", &[JsValue::from_f64(generation as f64), reason.into(), JsValue::from_f64(DESTROY_MS as f64)]).await?;
        Ok(gone.as_bool() == Some(true))
    }

    /// A save's hold (docs/computers.md, "The hold"): the DO touches
    /// `/run/computer/hold` and waits `HOLD_WAIT_MS` for the guest's
    /// `/run/computer/held` (no claim in flight, and what it keeps copied).
    /// An image that never answers is saved anyway, recorded as not held. A
    /// sleep (`sleeping`) whose container is gone already is over; an awake
    /// save of one fails. What it answers is told only while the hold it was
    /// asked for is still under way, or nothing is (a wake cancelled its
    /// sleep: the lifecycle lets go again): never as a newer hold's answer.
    /// One cancelled before it began does nothing.
    async fn hold(&self, generation: u64, sleeping: bool) -> Option<Event> {
        let asked = self.lifecycle().ok().and_then(|l| l.saving()).filter(|s| matches!(s, Saving::Hold { .. }))?;
        // a disk's sleep waits for it to ship; its export's save is held as any
        let drains = sleeping && self.lifecycle().is_ok_and(|l| l.disk());
        let answer = if drains { self.drain(generation, asked).await } else { self.hold_once(generation, sleeping).await };
        let now = self.lifecycle().ok().and_then(|l| l.saving());
        (now == Some(asked) || now.is_none()).then_some(answer)
    }

    /// `hold`'s touch, wait and answer.
    async fn hold_once(&self, generation: u64, sleeping: bool) -> Event {
        let g = JsValue::from_f64(generation as f64);
        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
        if !self.container_running().await {
            if sleeping {
                let _ = self.destroy(generation, "asleep").await;
                return Event::Asleep { generation };
            }
            return Event::SaveFailed { generation, seq: 0, why: "its container is not running".into() };
        }
        if sleeping {
            // a sleep closes its port tabs as it begins, before its hold,
            // saying why (docs/computers.md, Ports): nothing a person sends
            // after reaches the container its save holds
            let why = if matches!(self.lifecycle().map(|l| l.phase), Ok(Phase::Sleeping { restarting: true, .. })) { "restarting" } else { "asleep" };
            let _ = self.call("closeTabs", &[why.into()]).await;
        }
        let t0 = self.now();
        // its mark's bound counts the wait for an unhold under way (at most
        // `UNMARK_EXEC_MS`): the hold's steps stay within `HOLD_STEPS_MS`
        let marked = {
            let _marking = self.marking.lock().await;
            self.mark(&g, &fragment_core::computer::hold_mark(), (MARK_EXEC_MS - (self.now() - t0)).max(1)).await
        };
        if let Err(e) = marked {
            // a guest the DO cannot mark is saved as it is
            self.say_failed(json!({ "computer": id, "hold": "failed", "generation": generation, "error": e.code }), json!({ "message": e.message }));
            return Event::Held { generation, held: false };
        }
        let argv = js::to_js(&json!(["sh", "-c", HELD_TEST]));
        // `{ok, tries, last}`: whether it answered, the looks it took, and the last one's answer
        let polled: Value = match self.call("execUntil", &[g.clone(), argv, JsValue::from_f64(HOLD_WAIT_MS as f64)]).await {
            Ok(r) => js::from_js(&r).unwrap_or(Value::Null),
            Err(e) => json!({ "ok": false, "error": e.code, "last": { "error": e.message } }),
        };
        let held = polled["ok"] == true;
        // one line per hold; one unanswered says what the guest said of it
        let unheld = if held { None } else { Some(self.unheld(&g).await) };
        // its exec's error code; its last try's words and what its guest
        // said of the hold only while it is diagnosed
        self.say(
            json!({ "computer": id, "hold": generation, "held": held, "sleep": sleeping, "ms": self.now() - t0, "tries": polled["tries"], "error": polled["error"], "unheld": unheld.is_some() }),
            json!({ "last": polled["last"], "unheld": unheld }),
        );
        Event::Held { generation, held }
    }

    /// A disk's sleep's wait (docs/computers.md, "A disk"): its port tabs
    /// closed, its daemon's writes shipping while its guest still runs, read
    /// from its status until nothing is unshipped, `DISK_DRAIN_MS` pass, or
    /// a wake cancels the sleep (`asked` is no longer under way). Nothing
    /// is held: what is left ships in its final flush, on the stop's signal.
    /// What it read last, and how long it waited, are the stop's line's.
    async fn drain(&self, generation: u64, asked: Saving) -> Event {
        let g = JsValue::from_f64(generation as f64);
        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
        if !self.container_running().await {
            let _ = self.destroy(generation, "asleep").await;
            return Event::Asleep { generation };
        }
        let why = if matches!(self.lifecycle().map(|l| l.phase), Ok(Phase::Sleeping { restarting: true, .. })) { "restarting" } else { "asleep" };
        let _ = self.call("closeTabs", &[why.into()]).await;
        // what takes its disk, its owner's Storage, as it sleeps: a disk is
        // never saved, so this is its measure (Codex on #1552): its
        // filesystem's own count, one `df`, never a walk of its files, which
        // grows with them (nothing in a sleep may)
        self.measure_asleep(generation).await;
        let t0 = self.now();
        let argv = js::to_js(&json!(["sh", "-c", DISK_STATUS]));
        let mut last = None;
        // bounded: at most `DISK_DRAIN_MS`, each read within its own bound
        loop {
            let read = self.call("exec", &[g.clone(), argv.clone(), JsValue::from_f64(DISK_STATUS_EXEC_MS as f64)]).await.and_then(|o| js::from_js(&o).map_err(CellError::host));
            if let Some(status) = read.ok().and_then(|o| fpac::Status::read(o["output"].as_str().unwrap_or_default())) {
                last = Some(status);
            }
            let wanted = self.lifecycle().ok().and_then(|l| l.saving()) == Some(asked);
            if last.is_some_and(|s| s.unshipped_bytes == 0) || self.now() - t0 >= DISK_DRAIN_MS || !wanted {
                break;
            }
            Delay::from(std::time::Duration::from_millis(DISK_DRAIN_EVERY_MS)).await;
        }
        let waited = self.now() - t0;
        *self.disk_drained.borrow_mut() = Some((generation, last, waited));
        console_log!("{}", json!({ "computer": id, "drain": generation, "ms": waited, "unshipped": last.map(|s| s.unshipped_bytes) }));
        // held only once it saw nothing left to ship: a disk never stops
        // with writes in it unshipped (Codex on #1552)
        Event::Held { generation, held: last.is_some_and(|s| s.unshipped_bytes == 0) }
    }

    /// What the guest of start `g` says of a hold it has not answered (its
    /// `/run/computer/unheld`, `fragment_core::computer::unheld`): `null`
    /// when it says nothing, as an image need not.
    async fn unheld(&self, g: &JsValue) -> Value {
        let argv = js::to_js(&json!(["sh", "-c", UNHELD_READ]));
        match self.call("exec", &[g.clone(), argv, JsValue::from_f64(UNHELD_EXEC_MS as f64)]).await.and_then(|o| js::from_js(&o).map_err(CellError::host)) {
            Ok(out) => json!(fragment_core::computer::unheld(out["output"].as_str().unwrap_or_default())),
            Err(e) => json!(format!("(unread: {})", e.message)),
        }
    }

    /// Saves `/data` as save `seq` of start `generation` (`held`: its guest
    /// answered the hold), and keeps it: the newest of the saves kept, the
    /// oldest past `SAVES_KEPT` let go of (`forget`). Any record of it
    /// already taken when a later one fails is let go of too. The test
    /// lever's failed saves (`fail-saves`) fail here first.
    async fn save(&self, generation: u64, held: bool, seq: u64) -> Event {
        let g = JsValue::from_f64(generation as f64);
        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
        let t0 = self.now();
        if let Some(n) = self.meta(MetaKey::FailSaves).ok().flatten().and_then(|n| n.parse::<u32>().ok()).filter(|n| *n > 0) {
            let left = if n > 1 { self.set_meta(MetaKey::FailSaves, &(n - 1).to_string()) } else { self.delete_meta(MetaKey::FailSaves) };
            if let Err(e) = left {
                self.say_failed(json!({ "computer": id, "lever": "fail-saves", "error": e.code }), json!({ "message": e.message }));
            }
            console_log!("{}", json!({ "computer": id, "save": seq, "generation": generation, "failed": "the test lever failed it", "left": n - 1 }));
            return Event::SaveFailed { generation, seq, why: "the test lever failed it".into() };
        }
        // what a held guest copied to names the save keeps, it leaves out
        let left_out = if held { self.left_out(&g).await } else { vec![] };
        // the read of /data after it leaves the same out
        self.left_out.replace(left_out.clone());
        let mut records: Vec<Value> = Vec::with_capacity(SAVED_DIRS.len());
        // its backups together within `BACKUPS_MS` (the lever's
        // `hang-backups`: its own), each given what is left
        let budget = self.meta(MetaKey::HangBackups).ok().flatten().and_then(|ms| ms.parse::<i64>().ok()).filter(|ms| (1..=BACKUPS_MS).contains(ms)).unwrap_or(BACKUPS_MS);
        let mut until = self.now() + budget;
        // the lever's `hold-saves`: held here, within its backups' budget,
        // until the lever lets it go (a test posts as a sleep saves), looked
        // at every 100 ms
        while self.meta(MetaKey::HoldSaves).ok().flatten().is_some() && self.now() < until {
            Delay::from(std::time::Duration::from_millis(100)).await;
        }
        // each record's stored bytes and time, by what it holds
        let mut took = json!({});
        for dir in SAVED_DIRS {
            // the lever's `hold-work`: held here, past its home, as
            // `hold-saves` holds before it (a test cancels a sleep whose
            // home is in), within its backups' budget
            if dir != "/data" && self.meta(MetaKey::HoldWork).ok().flatten().is_some() {
                let _ = self.set_meta(MetaKey::HoldWork, "waiting");
                while self.meta(MetaKey::HoldWork).ok().flatten().is_some() && self.now() < until {
                    Delay::from(std::time::Duration::from_millis(100)).await;
                }
            }
            // the guest's own state (its home) leaves its work out (a record
            // of its own) and what it copied or named; its work leaves out
            // only the caches it named in it
            let (name, exclude) = match dir {
                "/data" => ("home", std::iter::once(WORK_LEFT_OUT.to_string()).chain(left_out.iter().cloned()).collect::<Vec<_>>()),
                // what it named in its work (its agents' caches), relative to it
                _ => ("work", fragment_core::computer::work_left_out(&left_out)),
            };
            let exclude = js::to_js(&json!(exclude));
            let t = self.now();
            let left = JsValue::from_f64((until - t).max(1) as f64);
            match self.call("backup", &[g.clone(), dir.into(), exclude, left]).await.and_then(|r| js::from_js(&r).map_err(CellError::host)) {
                Ok(record) => {
                    took[name] = json!({ "bytes": record["size"], "ms": self.now() - t });
                    records.push(record);
                    // its home is in, the copies its guest made under the
                    // hold with it: an awake save lets go of its hold before
                    // it takes its work's (`Lifecycle`'s `HomeSaved`)
                    // (its time, at most `UNMARK_EXEC_MS`, is not the backups')
                    if dir == "/data" {
                        until += self.home_saved(generation, seq).await;
                    }
                }
                Err(e) => {
                    self.say(json!({ "computer": id, "save": seq, "generation": generation, "dir": dir, "failed": e.code, "ms": self.now() - t0 }), json!({ "message": e.message }));
                    match self.update_saves(|s| s.let_go(std::mem::take(&mut records))) {
                        Ok(lost) => self.forget(lost).await,
                        Err(kept) => self.say_failed(json!({ "computer": id, "save": seq, "unforgotten": kept.code }), json!({ "message": kept.message })),
                    }
                    return Event::SaveFailed { generation, seq, why: e.message };
                }
            }
        }
        let bytes: u64 = records.iter().filter_map(|r| r["size"].as_u64()).sum();
        // a newer save of its start was kept as this one ran (its owner's
        // sleep, once its guest went on): never kept ahead of it
        if self.saves().is_ok_and(|s| s.overtaken(generation, seq)) {
            console_log!("{}", json!({ "computer": id, "save": seq, "generation": generation, "overtaken": true, "ms": self.now() - t0 }));
            match self.update_saves(|s| s.let_go(records)) {
                Ok(lost) => self.forget(lost).await,
                Err(kept) => self.say_failed(json!({ "computer": id, "save": seq, "unforgotten": kept.code }), json!({ "message": kept.message })),
            }
            return Event::SaveFailed { generation, seq, why: "a newer save was kept as it ran".into() };
        }
        match self.keep_save(generation, records, seq, held).await {
            Ok(save) => {
                // one line per save (lesson 14): which, how big, how long,
                // and its home's and its work's apart
                // what it left out names its owner's files: diagnosed alone (FIN-1108)
                self.say(json!({ "computer": id, "saved": save.number, "id": save.id, "generation": generation, "held": held, "leftOut": left_out.len(), "bytes": bytes, "ms": self.now() - t0, "home": took["home"], "work": took["work"] }), json!({ "leftOut": left_out }));
                Event::Saved { generation, seq }
            }
            Err(e) => {
                self.say_failed(json!({ "computer": id, "save": seq, "generation": generation, "unkept": e.code }), json!({ "message": e.message }));
                Event::SaveFailed { generation, seq, why: e.message }
            }
        }
    }

    /// Save `seq`'s home's record is taken: told to its lifecycle as the
    /// drive tells any event (`drive_events`: stored, one line), within the
    /// save, and the unhold it asks for (an awake save's, once) made at once,
    /// so its guest claims turns again while its work is copied. It asks for
    /// nothing else: no life ends, nothing of its saves is said, and its
    /// alarm stays the save's deadline. Answers how long its unhold took.
    async fn home_saved(&self, generation: u64, seq: u64) -> i64 {
        let event = Event::HomeSaved { generation, seq };
        let logged = json!(event);
        let applied = self.lifecycle().and_then(|mut life| {
            let step = life.apply_with(event, self.now(), &self.rules());
            // (whether it lets go, not its actions: their encoder costs the Wasm)
            self.say(json!({ "computer": self.meta(MetaKey::Id)?, "event": unpathed(logged.clone()), "phase": unpathed(json!(life.phase)), "unhold": !step.actions.is_empty() }), json!({ "event": logged, "phase": life.phase }));
            self.set_meta(MetaKey::Lifecycle, &serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?)?;
            Ok(step)
        });
        let t = self.now();
        match applied {
            Ok(step) => {
                assert!(step.ended.is_none() && step.note == SaveNote::Same, "a save's home ends no life and says nothing of its saves");
                for action in step.actions {
                    let Action::Unhold { generation } = action else { unreachable!("a save's home asks for its unhold alone") };
                    self.unhold(generation, true, false).await;
                }
            }
            // held on to its end, as before: its end lets go
            Err(e) => self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "save": seq, "homeSaved": "untold", "error": e.code }), json!({ "message": e.message })),
        }
        self.now() - t
    }

    /// What the held guest of start `g` names as left out of its save (its
    /// answer's lines: `fragment_core::computer::left_out`). An answer the
    /// DO cannot read, or refuses, leaves nothing out: the guest is saved
    /// whole, and the refusal logged.
    async fn left_out(&self, g: &JsValue) -> Vec<String> {
        let argv = js::to_js(&json!(["sh", "-c", HELD_READ]));
        // one byte past the bound: an answer that long is refused, never cut
        let keep = JsValue::from_f64((fragment_core::computer::HELD_ANSWER_MAX_BYTES + 1) as f64);
        let read = self.call("exec", &[g.clone(), argv, JsValue::from_f64(MARK_EXEC_MS as f64), keep]).await.and_then(|o| js::from_js(&o).map_err(CellError::host));
        let answer = match read {
            Ok(out) if out["exitCode"] == 0 => out["output"].as_str().unwrap_or_default().to_string(),
            Ok(out) => {
                console_error!("{}", json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "held": "unread", "exit": out["exitCode"] }));
                return vec![];
            }
            Err(e) => {
                self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "held": "unread", "error": e.code }), json!({ "message": e.message }));
                return vec![];
            }
        };
        fragment_core::computer::left_out(&answer).unwrap_or_else(|why| {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "held": "refused" }), json!({ "why": why }));
            vec![]
        })
    }

    /// Save `seq` worked, and was not overtaken (checked just before, with
    /// no await between): it is the newest save, and the ones it pushed out
    /// of the newest `SAVES_KEPT` are let go of (`forget`). Answers it.
    async fn keep_save(&self, generation: u64, records: Vec<Value>, seq: u64, held: bool) -> CellResult<Save> {
        let at = self.now();
        let lost = self.update_saves(|s| s.saved(generation, records, seq, at, held))?;
        let saves = self.saves()?;
        let save = saves.all().first().cloned().ok_or_else(|| CellError::host("no save after one was kept"))?;
        assert_eq!((save.generation, save.at_ms), (generation, at), "the save kept is the one just taken");
        self.forget(lost).await;
        Ok(save)
    }

    /// Deletes each record let go of (`Saves::forgetting`), and forgets it
    /// once its delete worked: one that failed stays, for the next save's
    /// pass (a delete of what is gone already works), as one the pass had
    /// no time left for is (`FORGET_PASS_MS`). `lost`: records pushed out
    /// unforgotten, whose archives stay in R2, logged.
    async fn forget(&self, lost: Vec<Value>) {
        let id = self.meta(MetaKey::Id).ok().flatten();
        for record in &lost {
            console_error!("{}", json!({ "computer": id, "unforgotten": record["id"] }));
        }
        let pending = self.saves().map(|s| s.forgetting().to_vec()).unwrap_or_default();
        let until = self.now() + FORGET_PASS_MS;
        // bounded: at most FORGETTING_MAX, within FORGET_PASS_MS
        for (i, record) in pending.iter().enumerate() {
            let left = until - self.now();
            if left <= 0 {
                console_log!("{}", json!({ "computer": id, "forget": "deferred", "records": pending.len() - i, "why": format!("the pass's {} s ran out: the next save's pass deletes them", FORGET_PASS_MS / 1000) }));
                break;
            }
            let rid = record["id"].as_str().unwrap_or_default().to_string();
            let done = match self.call("forget", &[js::to_js(record), JsValue::from_f64(left as f64)]).await {
                Ok(_) => self.update_saves(|s| s.forgot(&rid)),
                Err(e) => Err(e),
            };
            if let Err(e) = done {
                self.say_failed(json!({ "computer": id, "forget": rid, "error": e.code }), json!({ "message": e.message }));
            }
        }
    }

    /// Lets go of the guest's hold, within `UNMARK_EXEC_MS` (an `rm`), in
    /// one try: an awake save past its home, before the read of its disk,
    /// or at its end; a start from a snapshot.
    /// One that fails, or never runs, is not tried again: the markers it
    /// would remove end on their own (`hold_mark`). Whether its `rm` landed. A container
    /// that is gone has nothing to let go, and one a
    /// newer hold, save or stop holds now is that one's (`Lifecycle::lets_go`:
    /// its owner's sleep just after a wake cancelled one, or one asked as an
    /// awake save copied its work): left as it is. It takes the marker's turn
    /// (`marking`) for its look and its command, so a newer touch waits for
    /// it. With the turn taken it does nothing, never waiting on a person's
    /// path (a wake's): a touch in flight hands it to its answer's let-go.
    /// That one (`after_held`, a late hold's answer, or an awake save's
    /// let-go past its home, in an alarm) waits for the turn, so it lands
    /// after a let-go in flight, whether or not that one did. `keep_marker`:
    /// the claim alone, its save's marker kept (before the disk read after
    /// a save: FIN-1134).
    async fn unhold(&self, generation: u64, after_held: bool, keep_marker: bool) -> bool {
        let _marking = match after_held {
            true => self.marking.lock().await,
            false => match self.marking.try_lock() {
                Some(turn) => turn,
                None => return false,
            },
        };
        if !self.lifecycle().is_ok_and(|l| l.lets_go(generation)) || !self.container_running().await {
            return false;
        }
        // (the lever's `stall-unhold`: a let-go slow to land, after its look)
        self.lever_wait(MetaKey::StallUnhold, STALL_FAILING_START_MAX_MS).await;
        // looked at again as its command goes (its turn still taken): an awake
        // save past its home lets go of the claim alone, its marker kept while
        // its work is copied (FIN-1134); any other let-go removes the marker too
        let cmd = match self.lifecycle().map(|l| (l.lets_go(generation), l.saving())) {
            Ok((true, Some(Saving::Save { unheld: true, .. }))) => HOLD_UNMARK,
            Ok((true, _)) if keep_marker => HOLD_UNMARK,
            Ok((true, _)) => SAVE_UNMARK,
            _ => return false,
        };
        let g = JsValue::from_f64(generation as f64);
        let landed = match self.lever_take(MetaKey::FailUnhold) {
            // (the lever's `fail-unhold`: a let-go whose `rm` failed)
            true => Err(CellError::host("the lever's fail-unhold")),
            false => self.mark(&g, cmd, UNMARK_EXEC_MS).await,
        };
        if let Err(e) = &landed {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "unhold": "failed", "generation": generation, "error": e.code }), json!({ "message": e.message }));
        }
        landed.is_ok()
    }

    /// A sleep's end (docs/computers.md): its snapshot (only after its save
    /// worked, since a snapshot is only ever a cache of a save, and only of
    /// that save), the signal, five seconds for the guest, the destroy, each
    /// within its bound, its sleep's steps by `until_ms` (`snapshot_ms`). A
    /// snapshot that fails forgets nothing: the one kept is still its own
    /// save's.
    async fn stop(&self, generation: u64, saved: bool, until_ms: i64) -> Option<Event> {
        let g = JsValue::from_f64(generation as f64);
        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
        if self.lifecycle().is_ok_and(|l| l.disk()) {
            return self.stop_disk(generation, &id, false).await;
        }
        // its move onto a disk, after its save (moving.rs)
        // none once it moved (its disk is what it wakes on), nor with a
        // move's job not seen to end
        let snapshot = match self.try_move(generation, &id, saved, until_ms).await {
            moving::Moved::Under => return None,
            moving::Moved::Switched | moving::Moved::Unkilled => false,
            moving::Moved::No => true,
        };
        let t0 = self.now();
        let mut exited = None;
        if self.container_running().await {
            let saves = self.saves().ok();
            let newest = saves.as_ref().and_then(|s| s.all().first().cloned()).filter(|s| s.generation == generation);
            // a restart's start is fresh from the image: no snapshot for it
            let fresh = saves.as_ref().is_some_and(Saves::fresh);
            // the lever's `slow-snapshot` takes one where the runtime takes none
            let snapshots = self.cfg.computer_snapshots || (self.cfg.test_hooks && self.meta(MetaKey::SlowSnapshot).ok().flatten().is_some());
            if let (true, true, false, true, Some(save)) = (saved, snapshots, fresh, snapshot, newest) {
                self.snapshot(generation, &save.id, until_ms).await;
            }
            let _ = self.call("signal", &[g.clone(), JsValue::from_f64(15.0)]).await;
            exited = self.call("exited", &[JsValue::from_f64(EXIT_WAIT_MS as f64)]).await.ok().and_then(|r| r.as_bool());
        }
        let gone = self.destroy(generation, "asleep").await.unwrap_or(false);
        // still this sleep's: no exit of it has been heard, nor a start after it
        let ours = matches!(self.lifecycle().map(|l| l.phase), Ok(Phase::Sleeping { generation: s, .. }) if s == generation);
        if !gone && ours && self.container_running().await {
            // a container that outlives its sleep would claim no turn again:
            // the hold is the sleep's alone
            if let Err(e) = self.mark(&g, SAVE_UNMARK, UNMARK_EXEC_MS).await {
                self.say_failed(json!({ "computer": id, "unhold": "failed", "generation": generation, "error": e.code }), json!({ "message": e.message }));
            }
        }
        // one line per stop (lesson 14): whether its guest went on its
        // signal, whether the destroy took, and how long the stop took
        console_log!("{}", json!({ "computer": id, "stopped": generation, "saved": saved, "exited": exited, "gone": gone, "ms": self.now() - t0 }));
        Some(Event::Asleep { generation })
    }

    /// A disk's sleep's end (docs/computers.md, "A disk"): the signal, its
    /// guest's final flush awaited (`DISK_EXIT_WAIT_MS`), the destroy. No
    /// snapshot: its disk is what it wakes on. Its line says what its wait
    /// left unshipped and whether its head is clean after it; what it left
    /// is kept for its next start's line.
    /// A guest still flushing past its wait (R2 unreachable: FPAC tries
    /// again) keeps its container, nothing reported, its stop looked at
    /// again (`Action::Look`, an overdue `Action::Stop`, which signals it no
    /// more), until its flush lands and it exits, or `fpac::flush_kept`'s
    /// bound passes from its first signal: then it goes, that life unsaved
    /// (FIN-783).
    async fn stop_disk(&self, generation: u64, id: &str, look: bool) -> Option<Event> {
        let g = JsValue::from_f64(generation as f64);
        let t0 = self.now();
        let mut exited = false;
        // what its start's guest was told it waits (`flush_kept_for`), and
        // its first signal's time, a stop kept for its flush already begun
        let kept = self.flush_kept_for(generation);
        let mut signalled = self.flushing_since(generation);
        // what it keeps now: its exit wait alone once its final flush
        // landed, nothing left to ship (FIN-1194)
        let keeps = || fpac::flush_keeps_ms(kept, self.flushed(generation));
        let within = |since: i64| fpac::flush_wait_ms(since, self.now(), keeps()) > 0;
        if self.container_running().await {
            if signalled.is_none() && !look {
                // the lever's outage of its route, from this signal
                self.refuse_at_stop(generation, id).await;
                // its runtime's idle stop past what its guest waits, which it
                // would otherwise cut short (`RUNTIME_IDLE_MS` from its last
                // use, about 10 minutes into a sleep)
                let idle = fpac::guest_flush_ms(kept);
                if self.call("idleFor", &[g.clone(), JsValue::from_f64(idle as f64)]).await.ok().and_then(|r| r.as_bool()) != Some(true) {
                    console_error!("{}", json!({ "computer": id, "disk": "idle stop unmoved", "generation": generation }));
                }
                // kept for its flush only once its signal went: one unsent is
                // waited for, then destroyed, as before
                let now = self.now();
                if self.call("signal", &[g.clone(), JsValue::from_f64(15.0)]).await.ok().and_then(|r| r.as_bool()) == Some(true) {
                    match self.set_meta(MetaKey::DiskFlushing, &format!("{generation} {now}")) {
                        Ok(()) => signalled = Some(now),
                        Err(e) => self.say_failed(json!({ "computer": id, "disk": "flushing unkept", "generation": generation, "error": e.code }), json!({ "message": e.message })),
                    }
                } else {
                    console_error!("{}", json!({ "computer": id, "disk": "unsignalled", "generation": generation }));
                }
            }
            // a look waits for nothing; a stop, its exit wait, never past what it keeps
            let wait = match (look, signalled) {
                (true, _) => 0,
                (false, Some(since)) => fpac::flush_wait_ms(since, self.now(), keeps()),
                (false, None) => DISK_EXIT_WAIT_MS,
            };
            exited = wait > 0 && self.call("exited", &[JsValue::from_f64(wait as f64)]).await.ok().and_then(|r| r.as_bool()) == Some(true);
            match signalled {
                Some(since) if !exited && within(since) => {
                    // one line per look while it flushes (lesson 14)
                    console_log!("{}", json!({ "computer": id, "disk": "flushing", "generation": generation, "ms": self.now() - since }));
                    return None;
                }
                // a look at a stop that signalled nothing yet: its own stop's
                None if look => return None,
                _ => {}
            }
        } else if signalled.is_some() {
            // a stop kept for its flush, its container gone on its own since
            exited = true;
        }
        let gone = self.destroy(generation, "asleep").await.unwrap_or(false);
        if !gone {
            console_error!("{}", json!({ "computer": id, "stopped": generation, "gone": false }));
            // still there: while its guest's own wait lasts from its signal
            // (`fpac::guest_flush_ms`, past which it exits by itself), its
            // stop goes on, its destroy asked again at each look (Codex on
            // #1567). Past it, or with no signal sent, its life ends and the
            // next start waits for the container to go, as any start after a
            // destroy that failed does (`earlier_runs`, `StartBlocked`: no
            // strike at first, and nothing starts beside it): bounded, its
            // queued wake kept
            if signalled.is_some_and(|since| self.now() < since.saturating_add(fpac::guest_flush_ms(kept))) {
                return None;
            }
        }
        let _ = self.delete_meta(MetaKey::DiskFlushing);
        let (status, drain_ms) = match self.disk_drained.borrow_mut().take() {
            Some((d, status, ms)) if d == generation => (status, ms),
            _ => (None, 0),
        };
        let clean = self.flushed(generation);
        // its stop's time from its first signal, a stop kept for its flush too
        let facts = SleepFacts { generation, unshipped: status.map(|s| s.unshipped_bytes), misses: status.map(|s| s.misses), refetches: status.map(|s| s.refetches), drain_ms, stop_ms: self.now() - signalled.unwrap_or(t0), exited, clean };
        console_log!("{}", start_line::sleep_line(id, &facts));
        let kept_row = self.exec("UPDATE disk SET slept_unshipped = ? WHERE id = 0", vec![facts.unshipped.map_or(SqlStorageValue::Null, |u| SqlStorageValue::from(u as i64))]);
        if let Err(e) = kept_row {
            self.say_failed(json!({ "computer": id, "slept": "unkept", "generation": generation, "error": e.code }), json!({ "message": e.message }));
        }
        // the saves it had before it moved onto its disk, a week on
        self.trim_moved().await;
        // a final flush that posted no clean head: its last moments' writes
        // may not have shipped, and its life ends unsaved, saying so
        Some(if clean { Event::Asleep { generation } } else { Event::AsleepUnshipped { generation } })
    }

    /// Whether start `generation`'s final flush landed: its disk's head is
    /// that life's own, marked clean (FPAC marks it only once its last
    /// flush shipped everything).
    fn flushed(&self, generation: u64) -> bool {
        self.disk().ok().flatten().and_then(|d| d.head).is_some_and(|h| h.epoch == generation && h.clean)
    }

    /// When start `generation`'s disk's sleep first signalled its guest
    /// (`MetaKey::DiskFlushing`), if it did.
    fn flushing_since(&self, generation: u64) -> Option<i64> {
        let kept = self.meta(MetaKey::DiskFlushing).ok().flatten()?;
        let (g, ms) = kept.split_once(' ')?;
        (g.parse::<u64>().ok()? == generation).then(|| ms.parse::<i64>().ok()).flatten()
    }

    /// How long start `generation`'s sleep keeps its container for its
    /// final flush (`fpac::flush_kept_ms`), as its start told its guest
    /// (`MetaKey::DiskFlushKept`): a bound changed since never outlasts
    /// what the guest waits. A start that recorded none (a release before)
    /// keeps its exit wait alone, as then.
    fn flush_kept_for(&self, generation: u64) -> i64 {
        let told = self.meta(MetaKey::DiskFlushKept).ok().flatten().and_then(|t| {
            let (g, ms) = t.split_once(' ')?;
            (g.parse::<u64>().ok()? == generation).then(|| ms.parse::<i64>().ok()).flatten()
        });
        told.map_or(DISK_EXIT_WAIT_MS, fpac::flush_kept_ms)
    }

    /// The test lever `fpac-refuse-at-stop`: its route refuses (503, as R2
    /// down) for its ms from this stop's signal, its intercepts armed again
    /// with that in their props; `fpac-refuse-pages-at-stop`'s, only its
    /// gets of map pages. Taken once.
    async fn refuse_at_stop(&self, generation: u64, id: &str) {
        let Some(asked) = self.cfg.test_hooks.then(|| self.meta(MetaKey::RefuseAtStop).ok().flatten()).flatten() else { return };
        let _ = self.delete_meta(MetaKey::RefuseAtStop);
        let (ms, pages) = asked.strip_suffix(" pages").map_or((asked.as_str(), false), |ms| (ms, true));
        let Ok(ms) = ms.parse::<i64>() else { return };
        self.refuse_until.set(Some((self.now() + ms, pages)));
        let hosts = self.armed.borrow().as_ref().filter(|(a, _)| *a == generation).map(|(_, h)| h.clone()).unwrap_or_default();
        match self.arm(generation, id, hosts).await {
            Ok(true) => console_log!("{}", json!({ "computer": id, "lever": "fpac-refuse-at-stop", "generation": generation, "ms": ms, "pages": pages })),
            other => console_error!("{}", json!({ "computer": id, "lever": "fpac-refuse-at-stop", "armed": other.ok() })),
        }
    }

    /// A stop of start `generation` found ended (its container gone): on a
    /// disk, unsaved unless its final flush posted that life's clean head,
    /// whichever path finds it (the stop's own, an isolate's adoption, an
    /// alarm's look: Codex on #1552).
    fn stopped(&self, generation: u64) -> Event {
        let on_disk = self.lifecycle().is_ok_and(|l| l.disk());
        if on_disk && !self.flushed(generation) {
            Event::AsleepUnshipped { generation }
        } else {
            Event::Asleep { generation }
        }
    }

    /// A sleep's snapshot, taken after its save `save`: kept as that save's
    /// cache, for the image its start ran (not the one pinned now: a pin
    /// while it ran is the next start's), within what its sleep's steps
    /// leave it by `until_ms` (`snapshot_ms`).
    async fn snapshot(&self, generation: u64, save: &str, until_ms: i64) {
        let g = JsValue::from_f64(generation as f64);
        let id = self.meta(MetaKey::Id).ok().flatten().unwrap_or_default();
        let name = format!("{}-{generation}", id.replace(':', "-"));
        // the levers', each taken once on a test fleet: `snapshot-bound`,
        // what a slow save would leave it; `slow-snapshot`, where the
        // runtime takes none, one made up that takes its ms
        let lever = |key| if self.cfg.test_hooks { self.take_ms(key) } else { None };
        let (t0, bound) = (self.now(), lever(MetaKey::SnapshotBound).unwrap_or_else(|| snapshot_ms(until_ms, self.now())));
        let slow = if self.cfg.computer_snapshots { 0 } else { lever(MetaKey::SlowSnapshot).unwrap_or(0) };
        let taken = self.call("snapshot", &[g, name.into(), JsValue::from_f64(bound as f64), JsValue::from_f64(slow as f64)]).await.map(|s| s.as_string());
        let reference = self.saves().ok().and_then(|s| s.image_of(generation).map(str::to_string));
        match (taken, reference) {
            (Ok(Some(snapshot)), Some(reference)) => match self.update_saves(|s| s.snapshotted(save, &snapshot, &reference)) {
                // one line per snapshot (lesson 14): how long it took, of what it was given
                Ok(true) => console_log!("{}", json!({ "computer": id, "snapshot": "kept", "generation": generation, "ms": self.now() - t0, "bound": bound })),
                Ok(false) => console_log!("{}", json!({ "computer": id, "snapshot": "unkept", "generation": generation, "why": "its save is no longer the current one" })),
                Err(e) => self.say_failed(json!({ "computer": id, "snapshot": "unkept", "generation": generation, "error": e.code }), json!({ "message": e.message })),
            },
            (Ok(_), _) => console_error!("{}", json!({ "computer": id, "snapshot": "unkept", "generation": generation, "why": "no snapshot id, or the image its start ran is unknown here" })),
            // a wake without it restores the save; the one kept is still its own save's
            (Err(e), _) => self.say(json!({ "computer": id, "snapshot": "failed", "generation": generation, "error": e.code }), json!({ "message": e.message })),
        }
    }

    /// Its agents as it keeps them, unasked what each may use: none, until
    /// `asked` asks each one's fragment.
    fn agents(&self) -> CellResult<Vec<ComputerAgent>> {
        let rows = self.rows("SELECT fragment, identity, owner FROM agents ORDER BY added_at", vec![])?;
        assert!(rows.len() as u64 <= AGENTS_MAX, "a computer runs at most AGENTS_MAX agents");
        let unasked = Grants::none();
        Ok(rows
            .into_iter()
            .map(|r| {
                let fragment = r["fragment"].as_str().unwrap_or_default().to_string();
                let label = fragment_proto::split_fragment_name(&fragment).map(|(label, _)| label.to_string()).unwrap_or_default();
                ComputerAgent {
                    identity: r["identity"].as_str().unwrap_or_default().to_string(),
                    owner: r["owner"].as_str().unwrap_or_default().to_string(),
                    model_providers: vec![],
                    accounts: unasked.accounts.clone(),
                    account_sets: unasked.account_sets.clone(),
                    fragment,
                    label,
                    connections: unasked.connections.clone(),
                    credentials: vec![],
                    key: None,
                    grants_unread: false,
                }
            })
            .collect())
    }

    /// The view, each agent's grants asked of its fragment (`grants_of`):
    /// one that does not answer is logged, and shown as it is used
    /// meanwhile, with no provider; one that did not answer at all (no
    /// refusal) is marked `grants_unread`, so no one takes that for what it
    /// was granted. Whose models each may run is read from
    /// its owner's own keys: their Vault's (`own_names`), asked beside the
    /// grants, and any this computer still owes it from before the move. It
    /// hands none over: a view answers lifecycle and guest requests too
    /// (`hand_over_logged`'s callers).
    async fn asked(&self, Unasked(mut view): Unasked) -> CellResult<ComputerView> {
        let grants = futures_util::future::join_all(view.agents.iter().map(|a| self.grants_of(&a.fragment, &a.identity, None)));
        let (asked, mut own) = futures_util::future::join(grants, self.own_names(&view.owner, !view.agents.is_empty())).await;
        own.extend(self.owed_own()?);
        let id = view.computer.clone();
        for (agent, grants) in view.agents.iter_mut().zip(asked) {
            let grants = grants.unwrap_or_else(|e| {
                self.say_failed(json!({ "computer": id, "agent": agent.fragment, "grants": "unasked", "error": e.code }), json!({ "message": e.message }));
                // a refusal is its fragment's answer: it runs elsewhere now
                // (its move cut short), or is gone or made again, and takes
                // no row from here later; a failure that may pass is unread
                agent.grants_unread = !matches!(e.code, ErrorCode::Forbidden | ErrorCode::NotFound);
                Grants::none()
            });
            agent.model_providers = self.cfg.providers.model_providers(&own, grants.connections.as_deref());
            agent.connections = grants.connections;
            agent.accounts = grants.accounts;
            agent.account_sets = grants.account_sets;
        }
        Ok(view)
    }

    /// What agent fragment `fragment` (its agent `identity`) may use, asked
    /// of it, with its owner's change when they make one (its fields:
    /// runs_on.rs `grants`). While this computer owes it the row it kept
    /// before the move (`owed`), the ask carries it (`taken`); once
    /// answered, it is forgotten. A fragment holding grants of its own
    /// ignores a row, so one sent late or again changes nothing
    /// (`grants::answered`). A row kept for another agent of that name (its
    /// fragment made again since) is no one's to take, and goes.
    async fn grants_of(&self, fragment: &str, identity: &str, change: Option<(&str, Value)>) -> CellResult<Grants> {
        let owed = self.owed()?.0.remove(fragment);
        let taken = owed.as_ref().filter(|(kept_for, _)| kept_for == identity).map(|(_, row)| row.value());
        let mut ask = json!({ "computer": self.must(MetaKey::Id)?, "identity": identity, "taken": taken });
        if let Some((owner, change)) = change {
            ask["owner"] = json!(owner);
            for (k, v) in change.as_object().into_iter().flatten() {
                ask[k] = v.clone();
            }
        }
        let grants = self.ask_grants(fragment, &ask).await?;
        if owed.is_some() {
            self.forget_owed(fragment)?;
        }
        Ok(grants)
    }

    async fn ask_grants(&self, fragment: &str, ask: &Value) -> CellResult<Grants> {
        let grants: Grants = crate::routed::ask_object(&self.env, "FRAGMENT", fragment, "computer/grants", ask).await?;
        Some(grants).filter(Grants::valid).ok_or_else(|| CellError::host(format!("{fragment} answered grants no agent may hold")))
    }

    /// The rows it owes its agents' fragments (`MetaKey::GrantsOwed`).
    fn owed(&self) -> CellResult<grants::Owed> {
        match self.meta(MetaKey::GrantsOwed)? {
            Some(stored) => grants::Owed::read(&stored, AGENTS_MAX as usize).map_err(|e| CellError::host(format!("its owed grants: {e}"))),
            None => Ok(grants::Owed::default()),
        }
    }

    /// `fragment`'s owed row forgotten (read again: an ask may have answered
    /// meanwhile); the last one, its row too. Logged with how many are left
    /// (`grants_owed`), so production says when none is.
    fn forget_owed(&self, fragment: &str) -> CellResult<()> {
        let mut owed = self.owed()?;
        if owed.0.remove(fragment).is_none() {
            return Ok(());
        }
        match owed.stored() {
            Some(stored) => self.set_meta(MetaKey::GrantsOwed, &stored)?,
            None => self.delete_meta(MetaKey::GrantsOwed)?,
        }
        console_log!("{}", json!({ "computer": self.meta(MetaKey::Id)?, "grants_owed": owed.0.len(), "forgot": fragment }));
        Ok(())
    }

    /// Hands `fragment`'s owed row to its fragment before its agent leaves
    /// here: its fragment keeps what it may use, should it run here again.
    /// A fragment gone, or made again since, has no one to take it, and
    /// `unassign` forgets it.
    async fn hand_over(&self, fragment: &str) -> CellResult<()> {
        if !self.owed()?.0.contains_key(fragment) {
            return Ok(());
        }
        let Ok(identity) = self.runs(fragment) else { return Ok(()) };
        match self.grants_of(fragment, &identity, None).await {
            Err(e) if !matches!(e.code, ErrorCode::NotFound | ErrorCode::Forbidden) => Err(e),
            _ => Ok(()),
        }
    }

    /// Its bridge said its image does SimpleX: of the image its running
    /// start came up on (`version_running`), kept until another's says so,
    /// and its owner's open pages told when that is news (their Settings
    /// offer SimpleX from then). While it starts, its word is not taken: the
    /// image its next start runs may already be another (a pin, a deploy),
    /// and the bridge says so again at its next read, once it is up (Alex's
    /// review). It says so at each read, so this writes only for news.
    async fn said_simplex(&self) -> CellResult<()> {
        let Some(version) = version_running(&self.lifecycle()?, &self.saves()?) else { return Ok(()) };
        if self.meta(MetaKey::Simplex)?.as_deref() != Some(version.as_str()) {
            self.set_meta(MetaKey::Simplex, &version)?;
            self.tell_owner().await;
        }
        Ok(())
    }

    /// What this computer's relays may reach: the targets of each connector
    /// the policy allows one of its agents. The relay's bounds stay the
    /// computer's, whichever connector a relay is for.
    fn relay_targets(&self) -> CellResult<Vec<fragment_proto::computer::RelayTarget>> {
        let owner = self.must(MetaKey::Owner)?;
        let agents = self.agents()?;
        let policy = &self.cfg.connectors;
        let mut targets = Vec::new();
        for c in policy.entries().iter().filter(|c| agents.iter().any(|a| policy.authorize(&owner, &a.fragment, &c.id, fragment_core::connectors::Action::Relay).is_ok())) {
            for t in &c.relay_targets {
                if !targets.contains(t) {
                    targets.push(t.clone());
                }
            }
        }
        Ok(targets)
    }

    /// The guest's own view (`GET /api/computer`): its agents, each with
    /// the credentials it may use now (a connection its owner connected, an
    /// operator key the deployment holds, an own key its owner gave; none
    /// its owner narrowed it from), each a placeholder naming the agent.
    async fn guest_view(&self) -> CellResult<ComputerView> {
        let mut view = self.view().await?;
        // what its owner is told is theirs (its guest reads `restored`)
        view.notices = vec![];
        view.diagnose_until = None;
        // what takes its disk names its owner's files: theirs to see
        view.sizes = None;
        view.kept = None;
        // what its XFTP relay carries: its bridge sends its core's files through it
        let targets = self.relay_targets()?;
        view.relay = Some(fragment_proto::computer::RelayOffer { hosts: targets.iter().filter(|t| t.port == fragment_core::relay::PORT).map(|t| t.host.clone()).collect(), port: fragment_core::relay::PORT });
        view.relay_targets = Some(targets);
        // the agents whose SimpleX link moved: their cores never start here
        view.simplex_moved = self.simplex_moves()?.into_iter().filter(|(_, r)| r["moved"] == true).map(|(agent, _)| agent).collect();
        // the key each agent's fragment signs as: a door's ticket is checked with it
        for agent in &mut view.agents {
            agent.key = fragment_core::npub::parse(&agent.identity);
        }
        let catalog = &self.cfg.providers;
        view.credential_env = catalog.env_names();
        if view.agents.is_empty() {
            return Ok(view);
        }
        let keys = crate::keys::tag_keys(&self.env).await?;
        // each agent's person's Vault's secrets bound to it, as own keys with
        // no variable (FIN-466): their hosts caught before the guest can know one
        let agents: Vec<(String, String)> = view.agents.iter().map(|a| (a.fragment.clone(), a.identity.clone())).collect();
        let (names, org) = self.vault_usable(&agents).await;
        // a Vault that did not answer lends nothing now: its guest reads again
        view.partial = names.is_none() || org.is_none();
        let crate::vault::Names(usable, mut own) = names.unwrap_or_default();
        // with any it still owes its owner's Vault: never handed over from its guest's request
        own.extend(self.owed_own()?);
        // their org's beside, each named its org's (FIN-1299)
        let (org, of_org) = org.unwrap_or_default();
        let usable: Vec<(crate::vault::Usable, Option<String>)> = usable.into_iter().map(|u| (u, None)).chain(of_org.into_iter().map(|u| (u, Some(org.clone())))).collect();
        self.arm_more(usable.iter().flat_map(|(u, _)| u.2.iter().cloned()).collect()).await;
        for (crate::vault::Usable(of, name, hosts), org) in usable {
            if let Some(agent) = view.agents.iter_mut().find(|a| a.fragment == of) {
                let tag = keys[0].tag(&view.computer, &agent.fragment, &name);
                agent.credentials.push(AgentCredential {
                    provider: name.clone(),
                    kind: Kind::Own,
                    env: vec![],
                    placeholder: Placeholder::new(Kind::Own, &name, &tag).text(),
                    hosts,
                    model_base: None,
                    account_id: None,
                    account: None,
                    nickname: None,
                    default: false,
                    access: None,
                    granted: None,
                    org,
                });
            }
        }
        if catalog.is_empty() {
            return Ok(view);
        }
        let states = self.connection_states(&view.owner).await;
        view.partial |= self.states_failed.get();
        let all_accounts = self.accounts.borrow().clone();
        for agent in &mut view.agents {
            let agent_grants = Grants { connections: agent.connections.clone(), accounts: agent.accounts.clone(), account_sets: agent.account_sets.clone(), lend: None };
            for p in catalog.providers() {
                if !grants::allows(agent.connections.as_deref(), &p.name) {
                    continue;
                }
                if p.kind == Kind::Connection && p.several() {
                    let held = all_accounts.get(&p.name).map(Vec::as_slice).unwrap_or_default();
                    let allowed = agent_grants.allowed_accounts(&p.name, held);
                    let active = fragment_core::connection_accounts::active_for(allowed.as_deref(), agent.accounts.get(&p.name).map(String::as_str), held);
                    if !active.is_empty() {
                        // Provider-level placeholder populates the standard env var (e.g.
                        // GOOGLE_OAUTH_ACCESS_TOKEN) so unqualified calls from an already-running
                        // shell always follow the current owner/agent default at swap time.
                        let tag = keys[0].tag(&view.computer, &agent.fragment, &p.name);
                        agent.credentials.push(AgentCredential {
                            provider: p.name.clone(),
                            kind: p.kind,
                            env: p.env.clone(),
                            placeholder: Placeholder::new(p.kind, &p.name, &tag).text(),
                            hosts: p.hosts.clone(),
                            model_base: None,
                            account_id: None,
                            account: None,
                            nickname: None,
                            default: false,
                            access: None,
                            granted: None,
                            org: None,
                        });
                    }
                    for (acct, is_default) in active {
                        let tag = keys[0].account_tag(&view.computer, &agent.fragment, &p.name, &acct.id);
                        agent.credentials.push(AgentCredential {
                            provider: p.name.clone(),
                            kind: p.kind,
                            env: vec![],
                            placeholder: Placeholder::new(p.kind, &p.name, &tag).text(),
                            hosts: p.hosts.clone(),
                            model_base: None,
                            account_id: Some(acct.id.clone()),
                            account: acct.account.clone(),
                            nickname: acct.nickname.clone(),
                            default: is_default,
                            access: acct.access,
                            granted: acct.granted.clone(),
                            org: None,
                        });
                    }
                    continue;
                }
                let available = match p.kind {
                    Kind::Connection => {
                        states.get(&p.name) == Some(&ProviderState::Connected)
                            && agent_grants.allows_single_account(&p.name, None)
                    }
                    Kind::Operator => crate::keys::holds_operator_key(&self.env, &p.name),
                    Kind::Own => own.contains(&p.name),
                };
                if !available {
                    continue;
                }
                let tag = keys[0].tag(&view.computer, &agent.fragment, &p.name);
                agent.credentials.push(AgentCredential {
                    provider: p.name.clone(),
                    kind: p.kind,
                    env: p.env.clone(),
                    placeholder: Placeholder::new(p.kind, &p.name, &tag).text(),
                    hosts: p.hosts.clone(),
                    model_base: p.models.as_ref().map(|m| m.base_url.clone()),
                    account_id: None,
                    account: None,
                    nickname: None,
                    default: false,
                    access: None,
                    granted: None,
                    org: None,
                });
            }
        }
        Ok(view)
    }

    /// The owner's connections' states: as Pipes last said them while
    /// that is believed, else asked again (no token minted). WorkOS not
    /// answering is logged and reads as nothing connected, asked again
    /// shortly.
    async fn connection_states(&self, owner: &str) -> BTreeMap<String, ProviderState> {
        let now = self.now();
        if let Some((states, until)) = self.states.borrow().as_ref() {
            if *until > now {
                return states.clone();
            }
        }
        let told = self.states_told.get();
        let mut listed = crate::connections::ListedAccounts::default();
        let (states, until, failed) = match crate::connections::connection_states(&self.env, self.cfg, owner, self.workos_user(owner), Some(&mut listed)).await {
            Ok(s) => (s, now + STATES_TTL_MS, false),
            Err(e) => {
                self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "failed": "connection-states", "error": e.code }), json!({ "message": e.message }));
                (BTreeMap::new(), now + STATES_RETRY_MS, true)
            }
        };
        // told newer ones meanwhile (a disconnect's), which stand, or told to
        // forget them (a sign-in's: `forget_states`): what this read found
        // may be older than that, and is kept by no one
        if self.states_told.get() != told {
            return self.states.borrow().as_ref().map_or(states, |(newer, _)| newer.clone());
        }
        *self.states.borrow_mut() = Some((states.clone(), until));
        self.states_failed.set(failed);
        *self.accounts.borrow_mut() = crate::connections::held_of(self.cfg, &listed);
        states
    }

    /// The WorkOS user the owner signed in as, whose connections Pipes
    /// keeps: asked of the registry until it names one, then kept here for
    /// that issuer. A fact, not a cache: the first subject a person signed
    /// in as with an issuer is theirs for good, since the registry never
    /// relinks or forgets a sign-in (registry/signin.rs `person_for`).
    async fn workos_user(&self, owner: &str) -> CellResult<Option<String>> {
        let issuer = crate::keys::workos(&self.env, self.cfg).await?.issuer();
        let kept: Option<Value> = self.meta(MetaKey::WorkosUser)?.and_then(|t| crate::json_text(&t).ok());
        if let Some(subject) = kept.as_ref().filter(|k| k["owner"] == owner && k["issuer"] == issuer.as_str()).and_then(|k| k["subject"].as_str()) {
            return Ok(Some(subject.to_string()));
        }
        let subject = crate::ask_registry(&self.env, &crate::registry::calls::SubjectOf { identity: owner.into(), issuer: issuer.clone() }).await?.subject;
        if let Some(s) = &subject {
            self.set_meta(MetaKey::WorkosUser, &json!({ "owner": owner, "issuer": issuer, "subject": s }).to_string())?;
        }
        Ok(subject)
    }

    /// Its owner's connections changed where they are kept (a sign-in:
    /// `calls::ViewChanged`): the states it kept are forgotten, read again
    /// at their next use, and a read of them under way keeps nothing it
    /// found (`connection_states`).
    fn forget_states(&self) {
        *self.states.borrow_mut() = None;
        self.states_failed.set(false);
        self.states_told.set(self.states_told.get() + 1);
    }

    /// One connection's state, as a swap just learned it from Pipes: its
    /// guest is told when that changed what its view lists.
    fn note_state(&self, provider: &str, state: ProviderState) {
        if self.noted_state(provider, state) {
            self.view_changed();
        }
    }

    /// Whether `state` changed the one kept for `provider`.
    fn noted_state(&self, provider: &str, state: ProviderState) -> bool {
        match self.states.borrow_mut().as_mut() {
            Some((states, _)) => states.insert(provider.to_string(), state) != Some(state),
            None => false,
        }
    }

    /// One of several accounts' state, as a swap just learned it: the
    /// connection's is connected while another of them is.
    fn note_account(&self, provider: &str, id: &str, state: ProviderState) {
        let mut accounts = self.accounts.borrow_mut();
        let Some(held) = accounts.get_mut(provider) else { return };
        let mut changed = false;
        for a in held.iter_mut().filter(|a| a.id == id) {
            changed |= a.state != state;
            a.state = state;
        }
        let connected = held.iter().any(|a| a.state == ProviderState::Connected);
        drop(accounts);
        if self.noted_state(provider, if connected { ProviderState::Connected } else { state }) || changed {
            self.view_changed();
        }
    }

    /// The sign-in `nonce` names, begun here before the move (M16: a
    /// person's Vault begins them since), finished: gone at once (a replay
    /// finds nothing), and its verifier answered if it was `provider`'s and
    /// is unexpired. Its key goes to its person's Vault once exchanged.
    async fn signed_in(&self, provider: &str, nonce: &str) -> CellResult<String> {
        let key = own_signin::nonce_key(nonce);
        let rows = self.rows("SELECT provider, sealed, expires_at FROM own_signins WHERE nonce = ?", vec![key.as_str().into()])?;
        self.exec("DELETE FROM own_signins WHERE nonce = ?", vec![key.into()])?;
        let unknown = || CellError::invalid("this sign-in is not one under way here (finished already, expired, or never made): connect again from settings");
        let row = rows.first().ok_or_else(unknown)?;
        if row["provider"] != provider || row["expires_at"].as_i64().is_none_or(|t| t <= self.now()) {
            return Err(unknown());
        }
        let sealed = row["sealed"].as_str().ok_or_else(|| CellError::host("a sign-in kept with no verifier"))?;
        let opened = crate::keys::open(&self.env, &crate::keys::scope(SEAL_CLASS, &self.state), sealed).await?;
        String::from_utf8(opened.plaintext).map_err(|_| CellError::host("a sign-in's verifier that is not text"))
    }

    /// Its view: what its owner is told of it, and its agents, each with
    /// what it may use, asked of its fragment.
    /// Boxed: its callers (about twenty routes) each hold a pointer to it,
    /// not its state machine inlined (4 KB of the cell's Wasm).
    fn view(&self) -> futures_util::future::LocalBoxFuture<'_, CellResult<ComputerView>> {
        Box::pin(async move { self.asked(self.view_unasked()?).await })
    }

    fn view_unasked(&self) -> CellResult<Unasked> {
        let id = self.must(MetaKey::Id)?;
        let life = self.lifecycle()?;
        let phase = life.shown(self.now());
        let why = match &life.phase {
            Phase::Failed { why, .. } => Some(why.clone()),
            _ => None,
        };
        let origin = self.cfg.computer_origin(&id).ok_or_else(|| CellError::host(format!("{id} is no computer's id")))?;
        let saves = self.saves()?;
        // why it won't wake; else what its saves' failures say (a sleep that
        // kept its container, or slept unsaved); else why a wake was refused
        let why = match why {
            Some(why) => Some(why),
            None => match self.meta(MetaKey::SaveNote)? {
                Some(note) => Some(note),
                None => self.meta(MetaKey::Note)?,
            },
        };
        let images = self.images()?;
        let stored = self.stored_shown();
        let owner = self.must(MetaKey::Owner)?;
        let agents_own = id != fragment_core::computer::default_computer_of(&owner);
        Ok(Unasked(ComputerView {
            computer: id,
            owner,
            image: self.must(MetaKey::Image)?,
            version: version_running(&life, &saves),
            latest: images.latest(),
            phase,
            generation: life.generation(),
            why,
            notices: self.told(&life, &saves, &images)?,
            diagnose_until: self.diagnose_until()?,
            agents: self.agents()?,
            origin,
            credential_env: vec![],
            // not secret: its owner's pages show each agent's model by its id
            models: Some(self.cfg.models.ids_by_name()),
            restored: saves.restored().cloned(),
            rollbacks: saves.rollbacks(),
            saves: saves.views(),
            always_on: life.always_on(),
            agents_own,
            simplex: does_simplex(self.meta(MetaKey::Simplex)?.as_deref(), &life, &saves, &images),
            relay: None,
            relay_targets: None,
            disk: saves.disk_view(),
            // a disk's breakdown as of its last read alone: its sleep reads
            // its total by itself (Codex on #1552)
            sizes: self
                .meta(MetaKey::Sizes)?
                .and_then(|j| crate::json_text::<fragment_proto::computer::ComputerSizes>(&j).ok())
                .filter(|s| !life.disk() || fragment_core::computer::sizes_current(s.at, saves.disk_view().map(|d| d.at)))
                .map(|mut s| {
                    s.kinds = fragment_core::computer::storage_kinds(&s);
                    s
                }),
            room_first: saves.update_waits(),
            simplex_moved: vec![],
            partial: false,
            kept: stored.and_then(|s| s.kept(&self.cfg.book)),
        }))
    }

    /// Where its saves are in R2: entry.mjs's `DirectoryBackup` prefix,
    /// named by this object's id.
    fn backups_prefix(&self) -> String {
        format!("computers/{}/backups/", self.state.id())
    }

    /// Its owner's wipe (docs/api.md, Operators): marked wiped first (from
    /// here no write lands and it answers as no computer), its alarm and
    /// its container gone, each save's record deleted (the delete a save's
    /// own `forget` makes), then whatever else is under its saves' prefix
    /// (an upload its destroy cut short), at most `WIPE_PAGES_PER_CALL`
    /// pages a call; once none is left, its tables dropped and made again
    /// empty, the snapshot's id with them. Answers `{destroyed, records,
    /// objects, more, settleMs}`: `more`, its prefix holds more (call
    /// again), or its disk still settles, `settleMs` more (`fpac::wipe_settle_left`).
    /// Each part is idempotent: a wipe cut anywhere is done by the next call.
    async fn wipe(&self) -> CellResult<calls::Wiped> {
        let id = self.meta(MetaKey::Id)?;
        // wiped already, to its end (its record emptied, the mark kept): done
        // at once, so a wipe over a person's computers, or an agent's delete
        // asked again, gets past one an earlier call finished
        if self.wiped.get() && id.is_none() && self.saves()?.every_record().is_empty() {
            return Ok(calls::Wiped { destroyed: true, records: 0, objects: 0, more: false, settle_ms: 0 });
        }
        if !self.wiped.get() {
            self.settle_awake().await?;
            self.sql().exec("INSERT INTO wiped (at) VALUES (?)", vec![self.now().into()])?;
            self.wiped.set(true);
            console_log!("{}", json!({ "computer": id, "wipe": "marked" }));
        }
        self.state.storage().delete_alarm().await?;
        // whatever start runs it (`0`), and waited out
        let destroyed = self.destroy(0, "its owner was wiped").await?;
        if !destroyed {
            return Err(CellError::host("its container is still running: the wipe goes on once it is gone"));
        }
        // when its container was first seen gone: its disk's settle runs from
        // then (no put its route takes after it). The wipe's own write, as
        // its mark is: past `exec`, which refuses a wiped computer's writes
        if self.meta(MetaKey::WipeGone)?.is_none() {
            self.sql().exec("INSERT INTO meta (key, value) VALUES (?, ?) ON CONFLICT (key) DO NOTHING", vec![MetaKey::WipeGone.key().into(), self.now().to_string().into()])?;
        }
        let records = self.saves()?.every_record();
        // bounded: a computer's records are (Saves::every_record), each
        // delete within a pass's bound; one that passes it fails this call,
        // and the next call deletes it
        for record in &records {
            self.call("forget", &[js::to_js(record), JsValue::from_f64(FORGET_PASS_MS as f64)]).await?;
        }
        let (mut objects, mut more) = js::blob_delete_under(&self.env, js::BLOBS, &self.backups_prefix(), WIPE_PAGES_PER_CALL).await?;
        let mut settle_ms = 0;
        // then its disk's, every life's objects (docs/computers.md, "A
        // disk"): at most `WIPE_PAGES_PER_CALL` pages more
        // a move's tries too (moving.rs), and a disk it went back from
        let on_disk = self.disk()?.is_some() || self.meta(MetaKey::MoveLeftovers)?.is_some();
        if let (false, true, Some(prefix)) = (more, on_disk, id.as_deref().and_then(fpac::disk_prefix)) {
            // its last list is one begun once any put its route took has had
            // `WIPE_SETTLE_MS` to land since its container was gone: one that
            // landed after an earlier list, or whose own delete failed, goes
            // too (Codex on #1552); until then, more (the next call lists again)
            let gone = self.meta(MetaKey::WipeGone)?.and_then(|t| t.parse::<i64>().ok()).unwrap_or(i64::MAX);
            let left = fpac::wipe_settle_left(gone, self.now());
            let (disk_objects, disk_more) = js::blob_delete_under(&self.env, js::BLOBS, &prefix, WIPE_PAGES_PER_CALL).await?;
            objects += disk_objects;
            more = disk_more || left > 0;
            // what its wipe's call waits out before asking again (wipe.rs)
            settle_ms = if disk_more { 0 } else { left };
        }
        if !more {
            // one step, no await: its record emptied, the mark kept
            crate::schema::remake(self.sql(), &fragment_core::migrate::COMPUTER)?;
            assert!(self.meta(MetaKey::Id)?.is_none() && self.saves()?.every_record().is_empty(), "a wiped computer keeps no record");
        }
        console_log!("{}", json!({ "computer": id, "wipe": if more { "partly" } else { "done" }, "records": records.len(), "objects": objects }));
        Ok(calls::Wiped { destroyed, records: records.len() as u64, objects, more, settle_ms })
    }

    /// What it owes its owner, before a wipe marks it: its awake time to now
    /// (`Lifecycle::metered_to_end`) and every interval its ledger has not
    /// taken, sent now. An agent's delete leaves its person's ledger, which
    /// would never be told otherwise; a person's wipe empties theirs after
    /// its computers (`fragment_core::wipe::STEPS`) (Codex, FIN-1223). Sent a
    /// batch at a time, at most `SETTLE_BATCHES_MAX` a call: any left, or a
    /// send that failed, fails the call, which its wipe asks again, going on
    /// from what was sent. The ledger's own refusal (its person wiped, or a
    /// plan that takes no meter) is owed nowhere: asking again changes
    /// nothing, so it is logged as never charged, and the wipe goes on.
    async fn settle_awake(&self) -> CellResult<()> {
        let (Some(id), Some(owner)) = (self.meta(MetaKey::Id)?, self.meta(MetaKey::Owner)?) else { return Ok(()) };
        let mut life = self.lifecycle()?;
        let spans = life.metered_to_end(self.now());
        if !spans.is_empty() {
            for (from_ms, to_ms) in &spans {
                self.exec("INSERT INTO awake (from_ms, to_ms) VALUES (?, ?) ON CONFLICT (from_ms) DO NOTHING", vec![(*from_ms).into(), (*to_ms).into()])?;
            }
            self.set_meta(MetaKey::Lifecycle, &serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?)?;
        }
        let left = || -> CellResult<bool> { Ok(!self.rows("SELECT from_ms FROM awake LIMIT 1", vec![])?.is_empty()) };
        for _ in 0..SETTLE_BATCHES_MAX {
            if !left()? {
                return Ok(());
            }
            match self.try_flush_awake().await {
                Ok(()) => {}
                Err(e) if e.refused.is_some() => {
                    console_error!("{}", json!({ "computer": id, "payer": owner, "awake_not_charged": { "refused": e.message } }));
                    return Ok(());
                }
                Err(e) => return Err(e.into()),
            }
        }
        match left()? {
            true => Err(CellError::host("its awake time is sent a batch at a time: the next call sends on")),
            false => Ok(()),
        }
    }

    /// That `owner` owns it (an export's reads: anyone else finds none).
    fn owned_by(&self, owner: &str) -> CellResult<()> {
        match self.meta(MetaKey::Owner)? {
            Some(o) if permit::owner_is(owner, &o) => Ok(()),
            _ => Err(CellError::new(ErrorCode::NotFound, "no such computer")),
        }
    }

    /// A range of one record of a save it keeps that restores, as stored
    /// (`DirectoryBackup`'s tar+zstd): its owner's export copies it a piece
    /// at a time. A record no such save names (pushed out by newer saves
    /// since the export looked) is 404, as is a range past its end.
    async fn export_read(&self, b: &calls::ExportRead) -> CellResult<Response> {
        let saves = self.saves()?;
        let record = saves.every_save().into_iter().filter(|s| !s.unusable).flat_map(|s| s.records.iter()).find(|r| r["id"].as_str() == Some(b.record.as_str()));
        let Some(record) = record else {
            return Err(CellError::new(ErrorCode::NotFound, format!("no save keeps the record {}: the computer saved again since", b.record)));
        };
        let size = record["size"].as_u64().ok_or_else(|| CellError::host(format!("the record {} names no size", b.record)))?;
        if b.length == 0 || b.length > fragment_core::export::limits::PIECE_BYTES as u64 || b.offset >= size {
            return Err(CellError::invalid(format!("a read is 1 to {} bytes, within the record's {size}", fragment_core::export::limits::PIECE_BYTES)));
        }
        let last = (b.offset + b.length).min(size) - 1;
        let key = format!("{}{}.tar.zst", self.backups_prefix(), b.record);
        let blob = js::blob_get(&self.env, js::BLOBS, &key, Some(&format!("bytes={}-{last}", b.offset))).await?;
        let blob = blob.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("the record {}'s archive is gone", b.record)))?;
        if blob.size != size {
            return Err(CellError::new(ErrorCode::NotFound, format!("the record {}'s archive is {} bytes, not the {size} it says", b.record, blob.size)));
        }
        let mut resp = Response::from_body(ResponseBody::Stream(blob.body))?;
        resp.headers_mut().set("content-range", &format!("bytes {}-{last}/{size}", b.offset))?;
        Ok(resp)
    }

    /// What a wipe finds of it (docs/api.md, Operators): whether it is
    /// wiped, made, its phase, its saves, how many objects its saves' prefix
    /// holds (one page: `more` past it), and whether it keeps a snapshot.
    async fn wipe_view(&self) -> CellResult<Value> {
        let made = self.meta(MetaKey::Id)?.is_some();
        let phase = match made {
            true => Some(self.view_unasked()?.0.phase),
            false => None,
        };
        let saves = self.saves()?;
        let (keys, more) = js::blob_list(&self.env, js::BLOBS, &self.backups_prefix()).await?;
        // its disk's objects, one page (`diskMore` past it)
        // its disk's objects, a computer on one alone (Codex on #1552)
        let listed = self.disk().is_ok_and(|d| d.is_some()) || self.meta(MetaKey::MoveLeftovers).ok().flatten().is_some();
        let disk = match self.meta(MetaKey::Id)?.as_deref().and_then(fpac::disk_prefix).filter(|_| listed) {
            Some(prefix) => Some(js::blob_list(&self.env, js::BLOBS, &prefix).await?),
            None => None,
        };
        Ok(json!({ "wiped": self.wiped.get(), "made": made, "phase": phase, "saves": saves.every_save().len(), "backups": keys.len(), "more": more, "snapshot": saves.has_snapshot(), "disk": disk.as_ref().map(|(k, _)| k.len()), "diskMore": disk.is_some_and(|(_, m)| m) }))
    }

    async fn route(&self, mut req: Request) -> CellResult<Response> {
        let path = req.path();
        // a wiped computer answers as none, its wipe's own calls aside;
        // those end one that refuses its schema too, and the levers' look
        // at its schema answers on it (schema.rs)
        let wipe = matches!(path.as_str(), calls::Wipe::PATH | calls::WipeView::PATH);
        if self.wiped.get() && !wipe {
            return Err(wiped_computer());
        }
        if !wipe && path != calls::Lever::PATH {
            self.schema.ready()?;
        }
        match req.headers().get(KIND_HEADER)?.as_deref() {
            Some("keepalive") => return self.keepalive(&req).await,
            Some("notices") => return self.notices_socket(&req),
            Some("port") => return self.port(req).await,
            Some("api") => return self.api(req).await,
            _ => {}
        }
        if req.headers().get(INTERNAL_HEADER)?.is_none() {
            return Err(CellError::new(ErrorCode::NotFound, format!("no route {path}")));
        }
        // its body a stream, its asks headers: no JSON call
        if path == calls::SIMPLEX_HAND {
            return self.simplex_hand(req).await;
        }
        let body = req.bytes().await?;
        match path.as_str() {
            calls::View::PATH => {
                // its owner reading it (the shell, as it opens): a deploy since its last look is news
                self.look_and_tell().await;
                self.uses_later();
                reply::<calls::View>(self.view().await)
            }
            // an operator's view of it (orgs.rs, the person page): the whole
            // references of the image it runs and of the one its next start
            // runs, which a promotion copies (docs/computers.md, "Preview and
            // production"); its owner's view names their versions alone
            calls::References::PATH => {
                self.must(MetaKey::Id)?;
                self.look_and_tell().await;
                let (life, saves, images) = (self.lifecycle()?, self.saves()?, self.images()?);
                reply::<calls::References>(Ok(calls::ImageReferences { running: image_running(&life, &saves).map(str::to_string), next: images.next().map(str::to_string) }))
            }
            calls::Wipe::PATH => reply::<calls::Wipe>(self.wipe().await),
            // the agents it runs, for its owner's list of their computers
            // (computer.rs `theirs`): none made, or another's, 404
            calls::AgentsRun::PATH => {
                let b: calls::AgentsRun = decode(&body)?;
                self.owned_by(&b.owner)?;
                let rows = self.rows("SELECT identity FROM agents ORDER BY added_at, fragment", vec![])?;
                assert!(rows.len() as u64 <= AGENTS_MAX, "a computer runs at most AGENTS_MAX agents");
                let agents = rows.iter().filter_map(|r| r["identity"].as_str().map(str::to_string)).collect();
                reply::<calls::AgentsRun>(Ok(calls::Running { agents }))
            }
            calls::WipeView::PATH => reply::<calls::WipeView>(self.wipe_view().await),
            // its owner's export (export.rs): the newest save that restores,
            // and a range of one of its records, read here so its saves have
            // one reader (and one place to open them, were they sealed)
            calls::Export::PATH => {
                let b: calls::Export = decode(&body)?;
                self.owned_by(&b.owner)?;
                let saves = self.saves()?;
                // and, beside it, the newest set aside: its files may be
                // newer, and the computer never goes back to it
                let of = |s: &Save| json!({ "number": s.number, "id": s.id, "at": s.at_ms, "generation": s.generation, "held": s.held, "records": s.records });
                let life = self.lifecycle()?;
                if life.disk() {
                    // a disk keeps no save of its own: one taken awake for this
                    // export (docs/computers.md, "A disk"), it waking it; one
                    // that won't wake has none to give
                    // its export's beginning, on its clock (`Clock::own`)
                    let since = b.since.map_or(0, |since| self.clock().own(since));
                    if let Some(save) = saves.all().iter().find(|s| !s.unusable && s.at_ms >= since) {
                        return json_response(&json!({ "save": of(save), "setAside": null }));
                    }
                    if matches!(life.phase, Phase::Failed { .. }) {
                        return json_response(&json!({ "save": null, "setAside": null, "unsaved": "it would not wake" }));
                    }
                    // its events here make no start (`drive_after`): a start
                    // owed is its alarm's, never the export's to wait for
                    // (Codex on #1552)
                    if !b.wake {
                        self.drive(Event::ExportDropped).await?;
                        return json_response(&json!({ "pending": true }));
                    }
                    // woken as its owner's wake is; one refused (no credit) or
                    // that starts nothing has no save to give, and the export
                    // goes on without it, saying why: never fails the archive,
                    // and asks nothing a later wake would take (Codex on #1552)
                    match self.wake(Wake::Owner).await {
                        Err(e) if e.code != ErrorCode::HostFailed => {
                            return json_response(&json!({ "save": null, "setAside": null, "unsaved": format!("it could not wake: {}", e.message) }));
                        }
                        r => r?,
                    }
                    // a save that landed as it woke is this export's: no second
                    // (Codex on #1552); its ask names when its export began,
                    // and asks nothing once a save landed since
                    if let Some(save) = self.saves()?.all().iter().find(|s| !s.unusable && s.at_ms >= since) {
                        return json_response(&json!({ "save": of(save), "setAside": null }));
                    }
                    // then due, its alarm takes it: this ask only looks; due for
                    // this life alone, the export asking again while it waits
                    self.drive(Event::ExportAsked { since_ms: since }).await?;
                    return json_response(&json!({ "pending": true }));
                }
                let save = saves.all().iter().find(|s| !s.unusable);
                let set_aside = saves.aside().iter().find(|s| !s.unusable);
                json_response(&json!({ "save": save.map(of), "setAside": set_aside.map(of) }))
            }
            calls::ExportRead::PATH => {
                let b: calls::ExportRead = decode(&body)?;
                self.owned_by(&b.owner)?;
                self.export_read(&b).await
            }
            calls::WakeUp::PATH => {
                let b: calls::WakeUp = decode(&body)?;
                let id = self.must(MetaKey::Id)?;
                // an agent's own computer before its agent is assigned there
                // (an Add cut short: runs_on.rs `own`) runs nothing, and a
                // wake starts nothing its person would pay for (Codex, FIN-1223)
                if id != fragment_core::computer::default_computer_of(&self.must(MetaKey::Owner)?) && self.agents()?.is_empty() {
                    return reply::<calls::WakeUp>(self.view().await);
                }
                // its guest told first, before the bookkeeping below
                if let Some(n) = &b.notice {
                    self.send_notice(n);
                }
                // work for its guest, unless taken up already (docs/computers.md, Lifecycle)
                if let Some(at) = b.at.filter(|_| matches!(b.why, Wake::Record | Wake::Joined)) {
                    // its record's time, on its clock (`Clock::own`)
                    self.drive(Event::Posted { at_ms: self.clock().own(at) }).await?;
                }
                self.wake(b.why).await?;
                reply::<calls::WakeUp>(self.view().await)
            }
            // its guest's import read its move's stage (`egress_api`): held
            // while it runs, nothing otherwise (`Event::Worked`)
            calls::Worked::PATH => {
                decode::<calls::Worked>(&body)?;
                self.must(MetaKey::Id)?;
                self.drive(Event::Worked).await?;
                reply::<calls::Worked>(Ok(calls::Done {}))
            }
            // one of its agents' awake holds, asked or ended (FIN-1198)
            calls::Awake::PATH => {
                let b: calls::Awake = decode(&body)?;
                reply::<calls::Awake>(self.awake(b).await)
            }
            <AwakeStop as Call>::PATH => {
                let b: AwakeStop = decode(&body)?;
                self.runs(&b.agent)?;
                self.awake_ended(&b.agent, b.since).await?;
                reply::<AwakeStop>(Ok(AwakeHeld { since: None, until: None, always_on: self.lifecycle()?.always_on() }))
            }
            // its owner's seat, as the registry pushes it (registry/orgs.rs)
            calls::AlwaysOn::PATH => {
                let b: calls::AlwaysOn = decode(&body)?;
                let (id, owner) = (self.must(MetaKey::Id)?, self.must(MetaKey::Owner)?);
                // an agent's own always sleeps when idle: never pushed one
                // (registry/object/orgs.rs pushes their own alone), and
                // refused should one come
                if b.on && !fragment_core::computer::may_be_always_on(&id, &owner) {
                    return reply::<calls::AlwaysOn>(Err(CellError::new(ErrorCode::Conflict, "an agent's own computer always sleeps when idle: a seat keeps its person's own awake")));
                }
                if self.lifecycle()?.always_on() != b.on {
                    self.drive(Event::AlwaysOn { on: b.on }).await?;
                    // its owner's open pages read it again (Settings' SimpleX
                    // says what always on means for it), and its guest (its
                    // SimpleX runs only while it is)
                    self.tell_owner().await;
                    self.view_changed();
                }
                reply::<calls::AlwaysOn>(self.view().await)
            }
            calls::ViewChanged::PATH => {
                let b: calls::ViewChanged = decode(&body)?;
                self.must(MetaKey::Id)?;
                if b.connections {
                    self.forget_states();
                }
                self.view_changed();
                reply::<calls::ViewChanged>(Ok(calls::Done {}))
            }
            // an operator's pin (orgs.rs); its owner's is `PUT …/image`
            // the operators' SimpleX move of one of its agents (admin.rs
            // `simplex_move`): its record, and its bridge's word on its link
            calls::SimplexMoves::PATH => reply::<calls::SimplexMoves>(self.simplex_record(&decode(&body)?).await),
            calls::Pin::PATH => reply::<calls::Pin>(self.pin(&decode::<calls::Pin>(&body)?.image).await),
            // an operator's start from a save it keeps (orgs.rs)
            calls::StartFrom::PATH => reply::<calls::StartFrom>(self.choose_save(decode::<calls::StartFrom>(&body)?.save).await),
            calls::Unassign::PATH => {
                let b: calls::Unassign = decode(&body)?;
                reply::<calls::Unassign>(self.unassign(&b.fragment, b.identity.as_deref()).await)
            }
            calls::Credentials::PATH => reply::<calls::Credentials>(self.credentials(decode(&body)?).await),
            // a call on operator keys going now (`egress_swap`): its calls an hour
            calls::Called::PATH => {
                self.called(decode::<calls::Called>(&body)?.providers)?;
                reply::<calls::Called>(Ok(calls::Done {}))
            }
            calls::SignedIn::PATH => {
                let b: calls::SignedIn = decode(&body)?;
                self.must(MetaKey::Id)?;
                reply::<calls::SignedIn>(Ok(calls::Verifier { verifier: self.signed_in(&b.provider, &b.nonce).await? }))
            }
            calls::OwnKeys::PATH => {
                let b: calls::OwnKeys = decode(&body)?;
                self.must(MetaKey::Id)?;
                // the owner just read their connections: believed as fresh
                if let Some(states) = b.connections {
                    let accounts = b.accounts.unwrap_or_default();
                    // its guest reads its agents' connections again when they changed
                    let changed = self.states.borrow().as_ref().is_none_or(|(held, _)| *held != states) || *self.accounts.borrow() != accounts;
                    *self.states.borrow_mut() = Some((states, self.now() + STATES_TTL_MS));
                    self.states_failed.set(false);
                    *self.accounts.borrow_mut() = accounts;
                    self.states_told.set(self.states_told.get() + 1);
                    if changed {
                        self.view_changed();
                    }
                }
                // the own keys it kept before the move go to the Vault first;
                // those still owed are its owner's set ones too (the router
                // reads their Vault's after this)
                self.hand_over_logged().await;
                reply::<calls::OwnKeys>(Ok(calls::Owed { providers: self.owed_own()? }))
            }
            calls::Redeem::PATH => {
                let b: calls::Redeem = decode(&body)?;
                let now = self.now();
                let rows = self.rows("SELECT port, identity, expires_at FROM tickets WHERE hash = ?", vec![sha_hex(&b.ticket).into()])?;
                self.exec("DELETE FROM tickets WHERE hash = ? OR expires_at < ?", vec![sha_hex(&b.ticket).into(), now.into()])?;
                let Some(t) = rows.first().filter(|t| t["expires_at"].as_i64().unwrap_or(0) >= now) else {
                    return Err(CellError::new(ErrorCode::Unauthenticated, "this link was used or is too old: open the computer again"));
                };
                // 32 bytes, as every session's: its cookie is read as one (`auth::cookie_of`)
                let session = js::random_hex::<32>();
                let identity = t["identity"].as_str().unwrap_or_default();
                self.exec(
                    "INSERT INTO sessions (hash, identity, expires_at) VALUES (?, ?, ?)",
                    vec![sha_hex(&session).into(), identity.into(), (now + SESSION_TTL_MS).into()],
                )?;
                self.trim("sessions", SESSIONS_MAX)?;
                let port = t["port"].as_u64().and_then(|p| u16::try_from(p).ok()).ok_or_else(|| CellError::host("a ticket's port is no port"))?;
                reply::<calls::Redeem>(Ok(calls::Redeemed { session, port, max_age_s: SESSION_TTL_MS / 1000 }))
            }
            calls::Guest::PATH => {
                let b: calls::Guest = decode(&body)?;
                // on a disk, only the life that runs is heard: a read in
                // flight from a start that ended names that start (Codex on
                // #1552)
                let on_disk = self.disk()?;
                if fpac::read_is_running_lifes(on_disk.is_some(), b.epoch, self.lifecycle()?.running()) {
                    // a guest that reads its view runs on its disk: what the
                    // disk holds is someone's from here (`fpac::fallback`),
                    // kept before the read is heard or answered, so no
                    // isolate that goes after it leaves a disk that ran as
                    // one never up (Codex on #1552)
                    if on_disk.is_some_and(|d| !d.came_up) {
                        self.exec("UPDATE disk SET came_up = 1 WHERE id = 0", vec![])?;
                    }
                    // its guest is alive: what a start that waits for it waits for
                    let now = self.now();
                    self.heard_ms.set(Some(now));
                    let disk = Some(DiskFacts { mount_ms: b.disk.mount_ms, misses: b.disk.misses, refetches: b.disk.refetches, slept_unshipped: None }).filter(|d| d.mount_ms.is_some() || d.misses.is_some() || d.refetches.is_some());
                    log_start(self.starts.borrow_mut().heard(now, disk));
                    // what its guest says of reaching what its agents need, its
                    // owner's open pages told as it changes (FIN-1108)
                    let life = self.lifecycle()?;
                    if !b.reach.is_empty() && self.reach_heard(&b.reach, life.running().unwrap_or(life.generation()))? {
                        self.tell_owner().await;
                    }
                }
                if b.simplex {
                    self.said_simplex().await?;
                }
                reply::<calls::Guest>(self.guest_view().await)
            }
            calls::RelayOpen::PATH => {
                // a place for one more XFTP relay (fragment_core::relay), or why not
                self.must(MetaKey::Id)?;
                let b: calls::RelayOpen = decode(&body)?;
                if !self.relay_targets()?.iter().any(|t| t.host == b.host && t.port == b.port) {
                    return Err(CellError::new(ErrorCode::Forbidden, format!("{}:{} is no relay target of this computer's connectors", b.host, b.port)));
                }
                let lease = js::random_hex::<16>();
                let spent = fragment_core::relay::parse_spent(self.meta(MetaKey::RelayDay)?.as_deref());
                let (open, kept) = {
                    let mut leases = self.relays.borrow_mut();
                    (leases.open(&lease, self.now(), spent), leases.spent())
                };
                // a lapsed lease counted as it lapsed
                if kept != spent {
                    self.set_meta(MetaKey::RelayDay, &fragment_core::relay::format_spent(kept))?;
                }
                let allowance = match open {
                    Ok(a) => a,
                    Err(refusal) => {
                        self.say(json!({ "computer": self.meta(MetaKey::Id)?, "relay": "refused" }), json!({ "host": b.host, "why": refusal.message() }));
                        return Err(CellError::new(ErrorCode::RateLimited, refusal.message()));
                    }
                };
                // what it may carry: reserved against the day's budget (Alex's review)
                reply::<calls::RelayOpen>(Ok(calls::Lease { lease, bytes_max: allowance, ms_max: fragment_core::relay::MS_MAX }))
            }
            calls::RelayClose::PATH => {
                let b: calls::RelayClose = decode(&body)?;
                let spent = fragment_core::relay::parse_spent(self.meta(MetaKey::RelayDay)?.as_deref());
                let kept = {
                    let mut leases = self.relays.borrow_mut();
                    leases.close(&b.lease, b.bytes, self.now(), spent);
                    leases.spent()
                };
                if kept != spent {
                    self.set_meta(MetaKey::RelayDay, &fragment_core::relay::format_spent(kept))?;
                }
                reply::<calls::RelayClose>(Ok(calls::Noted { ok: true }))
            }
            calls::DiskUnusable::PATH => {
                // its start under way waits for this or its guest's first
                // read (`heard_from`): the start falls back past the head.
                // Only the life that runs says so of itself: one heard late,
                // from a start that ended, fails no start after it
                let b: calls::DiskUnusable = decode(&body)?;
                let why: String = b.why.chars().take(fragment_core::computer::FAILED_WHY_MAX_BYTES).collect();
                let ours = self.lifecycle()?.running() == Some(b.epoch);
                if ours {
                    let found = match (b.blank, b.unmountable) {
                        (true, _) => fpac::Unopened::Blank,
                        (_, true) => fpac::Unopened::Unmountable,
                        _ => fpac::Unopened::Unusable,
                    };
                    *self.disk_unusable.borrow_mut() = Some((b.epoch, why, found));
                }
                reply::<calls::DiskUnusable>(Ok(calls::Taken { taken: ours }))
            }
            calls::DiskHead::PATH => {
                let b: calls::DiskHead = decode(&body)?;
                reply::<calls::DiskHead>(self.disk_head(b.epoch, &b.line))
            }
            calls::Exited::PATH => {
                let b: calls::Exited = decode(&body)?;
                if let Some(event) = self.exit_of(b.generation, b.why)? {
                    self.drive(event).await?;
                }
                reply::<calls::Exited>(Ok(calls::Noted { ok: true }))
            }
            calls::Lever::PATH if self.cfg.test_hooks => {
                let b: calls::Lever = decode(&body)?;
                if b.op != "schema" {
                    self.schema.ready()?;
                }
                reply::<calls::Lever>(self.lever(&b).await)
            }
            calls::Tab::PATH => {
                let b: calls::Tab = decode(&body)?;
                let socket = Socket::Tab;
                // a close that carries a use not told yet: the use, then the close
                if b.used {
                    self.drive(Event::TabUsed).await?;
                }
                if !(b.open && b.used) {
                    self.drive(if b.open { Event::Opened { socket } } else { Event::Closed { socket } }).await?;
                }
                reply::<calls::Tab>(Ok(calls::Noted { ok: true }))
            }
            p => Err(CellError::new(ErrorCode::NotFound, format!("no route {p}"))),
        }
    }

    /// `/api/computers/{id}/…`, as the router forwards it (`forward`): its
    /// owner's routes (docs/api.md, Computers). Anyone else finds no
    /// computer, as they would one never made. Each begins as its owner's
    /// read does: a deploy since its last look is news.
    async fn api(&self, mut req: Request) -> CellResult<Response> {
        let who = req.headers().get(SIGNER_HEADER)?.ok_or_else(|| CellError::host("no signer from the router"))?;
        let path = req.path();
        let segments: Vec<&str> = path.trim_start_matches('/').split('/').collect();
        let rest = match (req.method(), segments.as_slice()) {
            // the person's own computer (the router found it by them): made
            // the person's own computer, or their agent's own (the router
            // found it by them, or by the key its agent fragment named)
            (Method::Post, ["api", "computers"]) => {
                let agent = req.url()?.query_pairs().find(|(k, _)| k == "agent").map(|(_, v)| v.into_owned());
                return self.make(&who, agent.as_deref()).await;
            }
            // what its owner is told, in words (`notices::route`): theirs,
            // or none while it is not made, a deploy since its last look news
            (Method::Get, ["api", "notices"]) => {
                let notices = match self.owned_by(&who) {
                    Ok(()) => {
                        self.look_and_tell().await;
                        self.said()?
                    }
                    Err(e) if e.code == ErrorCode::NotFound => vec![],
                    Err(e) => return Err(e),
                };
                return json_response(&fragment_proto::notice::NoticeList { notices, changelog: None });
            }
            // listed: theirs, or none yet
            (Method::Get, ["api", "computers"]) => {
                let list = match self.owned_by(&who) {
                    Ok(()) => {
                        self.look_and_tell().await;
                        // its owner reading it: what it kept before the move goes over first
                        self.hand_over_logged().await;
                        vec![self.view().await?]
                    }
                    Err(e) if e.code == ErrorCode::NotFound => vec![],
                    Err(e) => return Err(e),
                };
                // where its owner gets help when it will not start
                return json_response(&json!({ "computers": list, "support": self.cfg.support_url }));
            }
            // the router found this computer by the id it names
            (_, ["api", "computers", _, rest @ ..]) => rest,
            (m, _) => return Err(CellError::new(ErrorCode::NotFound, format!("no route {} /api/computers/{}", m.as_ref(), segments.get(2..).unwrap_or_default().join("/")))),
        };
        self.owned_by(&who)?;
        self.look_and_tell().await;
        match (req.method(), rest) {
            (Method::Get, []) => {
                // its owner reading it: what it kept before the move goes over first
                self.hand_over_logged().await;
                self.uses_later();
                json_response(&self.view().await?)
            }
            (Method::Post, ["wake"]) => {
                self.wake(Wake::Owner).await?;
                json_response(&self.view().await?)
            }
            (Method::Post, ["files", "delete"]) => {
                // its owner's Delete in Storage (docs/computers.md, "Room to
                // restore"): one regular file of its work, removed by the
                // platform in its container, no agent asked; awake alone
                let body = req.bytes().await?;
                let asked: fragment_proto::computer::FileAsk = serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))?;
                let read = fragment_core::computer::delete_read(&asked.path).map_err(CellError::invalid)?;
                let Phase::Awake { generation, .. } = self.lifecycle()?.phase else {
                    return Err(CellError::new(ErrorCode::Conflict, "it is not awake: wake it to delete a file"));
                };
                let argv = js::to_js(&json!(["sh", "-c", read]));
                // an exec that failed (a timeout's message names the command,
                // and so the path): its outcome unknown, said without either
                // (Codex on #1429)
                let unknown = |code| CellError::new(code, "its computer did not finish the delete: the file may or may not be gone (Storage says after its next save)");
                let out = js::from_js(&self.call("exec", &[JsValue::from_f64(generation as f64), argv, JsValue::from_f64(MARK_EXEC_MS as f64)]).await.map_err(|e| unknown(e.code))?).map_err(|_| unknown(ErrorCode::HostFailed))?;
                // one line (lesson 14), never the path: it names a person's file
                console_log!("{}", json!({ "computer": self.meta(MetaKey::Id)?, "deleted": out["exitCode"] == 0, "exit": out["exitCode"], "generation": generation }));
                match out["exitCode"].as_i64() {
                    Some(0) => {}
                    Some(fragment_core::computer::DELETE_REFUSED) => return Err(CellError::new(ErrorCode::NotFound, "no such file in its work: none there, a folder or a link")),
                    code => return Err(CellError::host(format!("its delete exited {code:?}"))),
                }
                // its room and what takes its disk, read again
                self.read_disk(generation, true).await;
                json_response(&self.view().await?)
            }
            (Method::Post, ["sleep"]) => {
                // a start a wake during its stop owes is its alarm's, as a
                // restart's is: the sleep answers within its steps' bound
                self.drive(Event::Sleep).await?;
                json_response(&self.view().await?)
            }
            (Method::Post, ["restart"]) => {
                // no body restarts whatever runs; a start named is restarted once
                let body = req.bytes().await?;
                let asked: RestartAsk = if body.iter().all(u8::is_ascii_whitespace) { RestartAsk::default() } else { serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))? };
                json_response(&self.restart(asked.generation.unwrap_or(0)).await?)
            }
            (Method::Put, ["image"]) => json_response(&self.pin(&image_named(&req.bytes().await?)?).await?),
            (Method::Post, ["notices", "seen"]) => {
                let b: NoticeSeen = body_json(&mut req).await?;
                if !self.update_saves(|s| s.saw_notice(b.life, b.too_big))? {
                    return Err(CellError::invalid(format!("no notice told here names start {}: read the computer again", b.life)));
                }
                // its owner's other pages read it again, and tell it no more
                self.tell_owner().await;
                json_response(&self.view().await?)
            }
            (Method::Put, ["diagnose"]) => {
                // its owner lets Finite diagnose it for a day, or no more
                // (FIN-1108); its running start's egress takes it in its
                // intercepts' props, armed again, as a lever's re-arm does.
                // One that did not take it keeps the flag as it was, armed
                // back so, and its owner is told: the flag says what it does
                let b: fragment_proto::computer::DiagnoseAsk = body_json(&mut req).await?;
                let (was, running) = (self.meta(MetaKey::DiagnoseUntil)?, self.lifecycle()?.running());
                let hosts = match running {
                    Some(_) => self.swap_hosts().await?,
                    None => vec![],
                };
                let set = |until: Option<String>| match until {
                    Some(u) => self.set_meta(MetaKey::DiagnoseUntil, &u),
                    None => self.delete_meta(MetaKey::DiagnoseUntil),
                };
                set(b.on.then(|| (self.now() + fragment_core::computer::DIAGNOSE_MS).to_string()))?;
                if let Some(generation) = running {
                    let id = self.must(MetaKey::Id)?;
                    if !matches!(self.arm(generation, &id, hosts.clone()).await, Ok(true)) {
                        set(was)?;
                        // the start that runs now, one begun meanwhile (a
                        // restart's, which read the flag as it was set) too
                        if let Some(now) = self.lifecycle()?.running() {
                            let _ = self.arm(now, &id, hosts).await;
                        }
                        return Err(CellError::host("its computer did not take the change: try again"));
                    }
                }
                self.tell_owner().await;
                json_response(&self.view().await?)
            }
            (Method::Post, ["awake", "stop"]) => {
                // its owner's Stop of an agent's awake hold (FIN-1198): it
                // sleeps as it would have with none, held or not
                let b: AwakeStop = body_json(&mut req).await?;
                self.awake_ended(&b.agent, b.since).await?;
                json_response(&self.view().await?)
            }
            (Method::Post, ["notices", "later"]) => {
                let b: UpdateLater = body_json(&mut req).await?;
                if !valid_version(&b.version) {
                    return Err(CellError::invalid(format!("a version is {} hex digits, as an update notice names it", fragment_core::computer::VERSION_HEX)));
                }
                if !self.update_images(|i| i.later(&b.version))? {
                    return Err(CellError::invalid(format!("no update to {} here: read the computer again", b.version)));
                }
                // its owner's other pages read it again, and tell it no more
                self.tell_owner().await;
                json_response(&self.view().await?)
            }
            (Method::Put, ["agents", fragment]) => {
                // a computer full refuses before the agent fragment takes it,
                // which then names it as its computer; asked again after, as
                // another assign may have come in meanwhile
                let full = |cell: &ComputerCell| -> CellResult<()> {
                    let n = cell.rows("SELECT COUNT(*) AS n FROM agents WHERE fragment != ?", vec![(*fragment).into()])?;
                    match n.first().and_then(|r| r["n"].as_u64()).unwrap_or(0) >= AGENTS_MAX {
                        true => Err(CellError::invalid(format!("a computer runs at most {AGENTS_MAX} agents"))),
                        false => Ok(()),
                    }
                };
                full(self)?;
                // the agent fragment takes the computer first (its owner must
                // be the computer's), and its key becomes the agent's identity
                let took = crate::fragment::ask(&self.env, fragment, "computer/assign", &json!({ "host": self.must(MetaKey::Id)?, "owner": who })).await?;
                let identity = took["identity"].as_str().ok_or_else(|| CellError::host("the agent fragment named no identity"))?;
                full(self)?;
                // what it may use is its fragment's (a new agent's every
                // connection its owner has: decision 44), kept as it was when
                // assigned again
                self.exec(
                    "INSERT INTO agents (fragment, identity, owner, added_at) VALUES (?, ?, ?, ?) ON CONFLICT (fragment) DO UPDATE SET identity = excluded.identity",
                    vec![(*fragment).into(), identity.into(), who.as_str().into(), self.now().into()],
                )?;
                let id = self.must(MetaKey::Id)?;
                if id != fragment_core::computer::default_computer_of(&who) {
                    // an agent's own computer runs that agent alone: its
                    // fragment refused any other (runs_on.rs, `may_run`)
                    assert_eq!(id, fragment_core::computer::default_computer_of(identity), "an agent's own computer runs its own agent");
                    let n = self.rows("SELECT COUNT(*) AS n FROM agents", vec![])?.first().and_then(|r| r["n"].as_u64()).unwrap_or(0);
                    assert!(n <= fragment_core::computer::AGENTS_ON_OWN_MAX, "an agent's own computer runs one agent");
                }
                self.view_changed();
                let view = self.view().await?;
                // it comes in where its person is (decision 64), once both the
                // fragment and the computer hold it, so its computer hears each
                // join; a replay joins nothing twice
                crate::members::agent_made(&self.env, &who, identity).await;
                json_response(&view)
            }
            (Method::Delete, ["agents", fragment]) => {
                // an agent's own computer runs it for its whole life: its
                // delete ends both (ended.rs), so no agent is left with no
                // computer, nor a computer with no agent
                if self.must(MetaKey::Id)? != fragment_core::computer::default_computer_of(&who) {
                    return Err(CellError::new(ErrorCode::Conflict, "this is its agent's own computer: it runs that agent until the agent is deleted"));
                }
                // what it may use stays its fragment's: a row still owed from
                // before the move is handed over before the agent goes
                self.hand_over(fragment).await?;
                // an agent fragment gone (deleted: its own delete unassigns it,
                // ended.rs) has nothing to say: its computer runs it no more
                match crate::fragment::ask(&self.env, fragment, "computer/unassign", &json!({ "host": self.must(MetaKey::Id)?, "owner": who })).await {
                    Err(e) if e.code != ErrorCode::NotFound => return Err(e),
                    _ => {}
                }
                json_response(&self.unassign(fragment, None).await?)
            }
            (Method::Post, ["agents", fragment, "door"]) => {
                // a ticket to link or unlink the agent's door, its owner's alone
                // (fragment_core::door): the agent fragment makes and signs it
                let v: Value = body_json(&mut req).await?;
                let asked = json!({ "computer": self.must(MetaKey::Id)?, "owner": who, "door": v["door"], "act": v["act"] });
                json_response(&crate::fragment::ask(&self.env, fragment, "computer/door-ticket", &asked).await?)
            }
            (Method::Put, ["agents", fragment, "connections"]) => {
                // a body that forgot the field is not a reset to every provider
                let named = body_json::<AgentConnections>(&mut req).await;
                let AgentConnections { mut connections } = named.map_err(|e| CellError::invalid(format!("name connections: a list of providers, or null for every provider its owner has ({})", e.message)))?;
                if let Some(list) = connections.as_mut() {
                    if list.len() > catalog::PROVIDERS_MAX || list.iter().any(|c| !catalog::valid_name(c)) {
                        return Err(CellError::invalid(format!("connections are at most {} provider names, or null", catalog::PROVIDERS_MAX)));
                    }
                    list.sort_unstable();
                    list.dedup();
                    if let Some(c) = list.iter().find(|c| self.cfg.providers.get(c).is_none()) {
                        let offered: Vec<&str> = self.cfg.providers.providers().iter().map(|p| p.name.as_str()).collect();
                        return Err(CellError::invalid(format!("no provider {c:?} on this deployment (its providers: {offered:?})")));
                    }
                }
                let identity = self.runs(fragment)?;
                let set = self.grants_of(fragment, &identity, Some((&who, json!({ "connections": connections })))).await?;
                assert_eq!(set.connections, connections, "its fragment holds the providers as its owner named them");
                // its owner's other pages read it again (the agent's page:
                // which model it runs), and its guest
                self.tell_owner().await;
                self.view_changed();
                json_response(&self.view().await?)
            }
            (Method::Put, ["agents", fragment, "accounts", provider]) => {
                // a body that forgot the field is not a reset to the default
                let named = body_json::<AgentAccount>(&mut req).await;
                let AgentAccount { account, mut accounts } = named.map_err(|e| CellError::invalid(format!("name an account: its id, as GET /api/connections lists it, or null for the default ({})", e.message)))?;
                let row = self.cfg.providers.get(provider).filter(|p| p.kind == Kind::Connection);
                let clearing = account.is_none() && accounts.is_none();
                let is_several = row.is_some_and(|p| p.several());
                if row.is_none() || (!is_several && !clearing) {
                    return Err(CellError::invalid(format!("{provider} is no connection here that takes several accounts")));
                }
                if !is_several {
                    let identity = self.runs(fragment)?;
                    let current = self.grants_of(fragment, &identity, None).await?;
                    if !current.has_account_restriction(provider) {
                        return Err(CellError::invalid(format!("{provider} is no connection here that takes several accounts")));
                    }
                }
                if let Some(list) = accounts.as_mut() {
                    if list.len() > usize::from(catalog::ACCOUNTS_MAX) || list.iter().any(|a| !fragment_core::connection_accounts::valid_account_id(a)) {
                        return Err(CellError::invalid(format!("accounts are at most {} account ids, as GET /api/connections lists them", catalog::ACCOUNTS_MAX)));
                    }
                    list.sort_unstable();
                    list.dedup();
                }
                if let (Some(def), Some(list)) = (&account, &accounts) {
                    if !list.iter().any(|a| a == def) {
                        return Err(CellError::invalid("the agent's default account must be one of its allowed accounts"));
                    }
                }
                let needs_list = account.is_some() || accounts.as_ref().is_some_and(|l| !l.is_empty());
                if needs_list {
                    // every named account must be one of the owner's non-fenced accounts there
                    let mut listed = crate::connections::ListedAccounts::default();
                    crate::connections::connection_states(&self.env, self.cfg, &who, self.workos_user(&who), Some(&mut listed)).await?;
                    let theirs = listed.accounts.get(*provider).map(Vec::as_slice).unwrap_or_default();
                    let owns = |id: &str| theirs.iter().any(|a| !a.fenced && a.id.as_deref() == Some(id));
                    if let Some(a) = &account {
                        if !owns(a) {
                            return Err(CellError::new(ErrorCode::NotFound, format!("no {provider} account {a:?} of yours: GET /api/connections lists them")));
                        }
                        if !fragment_core::connection_accounts::valid_account_id(a) {
                            return Err(CellError::invalid("an account is its id, as GET /api/connections lists it"));
                        }
                    }
                    if let Some(list) = &accounts {
                        if let Some(bad) = list.iter().find(|a| !owns(a)) {
                            return Err(CellError::new(ErrorCode::NotFound, format!("no {provider} account {bad:?} of yours: GET /api/connections lists them")));
                        }
                    }
                }
                let identity = self.runs(fragment)?;
                let change = json!({ "provider": provider, "account": account, "accounts": accounts });
                let set = self.grants_of(fragment, &identity, Some((&who, change))).await?;
                assert_eq!(set.account(provider), account.as_deref(), "its fragment holds the account as its owner picked it");
                assert_eq!(set.account_set(provider), accounts.as_deref(), "its fragment holds the account set as its owner narrowed it");
                // its owner's other pages read it again, and its guest
                self.tell_owner().await;
                self.view_changed();
                json_response(&self.view().await?)
            }
            (Method::Post, ["ports", port, "ticket"]) => {
                let port: u16 = port.parse().ok().filter(|p| (1..=PORT_MAX).contains(p)).ok_or_else(|| CellError::invalid("a port is 1-65535"))?;
                // where on the port it lands: a path and query the image reads
                // (an agent's screen: `/?agent=<agent>`), carried, never read
                let body = req.bytes().await?;
                let asked: PortTicketAsk = if body.iter().all(u8::is_ascii_whitespace) { PortTicketAsk::default() } else { serde_json::from_slice(&body).map_err(|e| CellError::invalid(format!("body: {e}")))? };
                let path = asked.path.unwrap_or_else(|| "/".into());
                if !valid_port_path(&path) {
                    return Err(CellError::invalid(format!("a ticket's path is a path on its port: `/`, then at most {PORT_PATH_MAX_BYTES} visible characters, no `//`, `#`, `\\`, `.` or `..`")));
                }
                let id = self.must(MetaKey::Id)?;
                let origin = self.cfg.computer_origin(&id).ok_or_else(|| CellError::host(format!("{id} is no computer's id")))?;
                let ticket = js::random_hex::<24>();
                let expires_at = self.now() + TICKET_TTL_MS;
                self.exec(
                    "INSERT INTO tickets (hash, port, identity, expires_at) VALUES (?, ?, ?, ?)",
                    vec![sha_hex(&ticket).into(), i64::from(port).into(), who.as_str().into(), expires_at.into()],
                )?;
                self.trim("tickets", TICKETS_MAX)?;
                let next: String = url::form_urlencoded::byte_serialize(format!("/p/{port}{path}").as_bytes()).collect();
                json_response(&PortTicket { url: format!("{origin}/__ticket?t={ticket}&next={next}"), expires_at })
            }
            (m, _) => Err(CellError::new(ErrorCode::NotFound, format!("no route {} /api/computers/{}", m.as_ref(), segments[2..].join("/")))),
        }
    }

    /// Its disk, when it is on one (`disk_of`).
    fn disk(&self) -> CellResult<Option<DiskRow>> {
        disk_of(&self.sql())
    }

    /// Its disk's head and the head before its newest life's, written.
    fn set_disk_heads(&self, head: Option<&fpac::Head>, back: Option<&fpac::Head>) -> CellResult<()> {
        set_disk_heads_of(&self.sql(), head, back)
    }

    /// A head its disk's life `epoch` posts (`take_head`); on no disk, a
    /// move's while one runs (moving.rs).
    fn disk_head(&self, epoch: u64, line: &str) -> CellResult<Value> {
        if self.disk()?.is_none() {
            return self.move_head(epoch, line);
        }
        take_head(&self.sql(), epoch, line)
    }

    /// Made, for `who`, whose computer this is: their own
    /// (`default_computer_of` of them), or their agent `agent`'s own (of its
    /// key, which its fragment named to the router), asleep on the
    /// deployment's image, its view; made again, the same.
    async fn make(&self, who: &str, agent: Option<&str>) -> CellResult<Response> {
        let id = fragment_core::computer::default_computer_of(agent.unwrap_or(who));
        match self.meta(MetaKey::Owner)? {
            Some(owner) if !permit::owner_is(who, &owner) => return Err(CellError::new(ErrorCode::Forbidden, "this computer is someone else's")),
            Some(_) => {}
            None => {
                let image = self.cfg.computer_image.clone().ok_or_else(|| CellError::host("this deployment makes no computers (FRAGMENT_COMPUTER_IMAGE)"))?;
                self.set_meta(MetaKey::Id, &id)?;
                self.set_meta(MetaKey::Owner, who)?;
                self.set_meta(MetaKey::Image, &image)?;
                self.set_meta(MetaKey::CreatedAt, &self.now().to_string())?;
                // made on a disk while its image is one the deployment puts
                // on disks (`computers.disks`): new computers only, for good
                if self.cfg.computer_disks.contains(&image) {
                    let mut life = self.lifecycle()?;
                    life.set_disk();
                    self.exec("INSERT INTO disk (id, volume_bytes) VALUES (0, ?)", vec![SqlStorageValue::from(fpac::DISK_VOLUME_BYTES as i64)])?;
                    self.set_meta(MetaKey::Lifecycle, &serde_json::to_string(&life).map_err(|e| CellError::host(e.to_string()))?)?;
                }
            }
        }
        let made = self.view().await?;
        // its seat's push asked for, or the making failed (made again, it
        // asks again): their own computer's alone, as an agent's own is
        // never always on (`may_be_always_on`)
        if agent.is_none() {
            crate::orgs::computer_made(&self.env, who).await?;
        }
        json_response(&made)
    }

    /// Runs `fragment` no more (only while its agent is `identity`, when
    /// named): its view after.
    async fn unassign(&self, fragment: &str, identity: Option<&str>) -> CellResult<ComputerView> {
        let gone = match identity {
            Some(identity) => self.rows("DELETE FROM agents WHERE fragment = ? AND identity = ? RETURNING fragment", vec![fragment.into(), identity.into()])?,
            None => self.rows("DELETE FROM agents WHERE fragment = ? RETURNING fragment", vec![fragment.into()])?,
        };
        assert!(gone.len() <= 1, "a computer runs a fragment once");
        if !gone.is_empty() {
            // a row still owed has no one to take it now, nor a hold its job
            self.forget_owed(fragment)?;
            self.view_changed();
            self.awake_ended(fragment, None).await?;
        }
        let view = self.view().await?;
        if !gone.is_empty() {
            // its owner's pages read its agents again (an agent
            // fragment's delete unassigns it unseen: ended.rs)
            self.tell_owner().await;
        }
        Ok(view)
    }

    /// One of its agents' ask to keep it awake (FIN-1198), checked before
    /// (`awake_ask_refused`): its hold, or a 409 why it keeps none (not
    /// awake, not asked from a turn, `AWAKE_HOLDS_MAX` kept). One always on
    /// keeps none, and says so.
    async fn awake(&self, b: calls::Awake) -> CellResult<AwakeHeld> {
        self.must(MetaKey::Id)?;
        self.runs(&b.agent)?;
        if let Some(why) = awake_ask_refused(&b.reason, b.for_ms) {
            return Err(CellError::invalid(why));
        }
        let agent = b.agent.clone();
        // its line is the event's (`drive`, one line per event)
        if let Some(why) = self.drive(Event::AwakeAsked { agent: b.agent, reason: b.reason, for_ms: b.for_ms }).await? {
            return Err(CellError::new(ErrorCode::Conflict, why));
        }
        let life = self.lifecycle()?;
        let hold = life.awake_holds().find(|h| h.agent == agent);
        Ok(AwakeHeld { since: hold.map(|h| h.since_ms), until: hold.map(|h| h.until_ms), always_on: life.always_on() })
    }

    /// Its agent reminded of its awake hold's end (FIN-1198): a routine on
    /// its own `tasks`, as its owner's ask, in their home, posted once by
    /// its key, while that hold (its key's start and end) is held still: an
    /// owner's Stop, its agent's end or a later end asked, heard while an
    /// action before this one was under way, leaves none to remind of. One
    /// that fails is logged, never tried again: the hold still ends at its
    /// time, and its owner sees it.
    async fn remind(&self, agent: &str, key: String, text: String) {
        // a hold ended since is its event's line; one posted, its routine
        if !self.lifecycle().is_ok_and(|life| life.awake_reminds_of(agent, &key, self.now())) {
            return;
        }
        if let Err(e) = crate::fragment::call(&self.env, agent, &crate::fragment::calls::Routine { key, text, chat: None }).await {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "awake": "unreminded", "error": e.code }), json!({ "agent": agent, "message": e.message }));
        }
    }

    /// An agent's awake hold ended (its own end, its owner's Stop of the
    /// hold asked at `since`, its agent gone from here): it sleeps as it
    /// would have with none. Nothing when it holds none (or none asked then).
    async fn awake_ended(&self, agent: &str, since: Option<i64>) -> CellResult<()> {
        if self.lifecycle()?.awake_holds().any(|h| h.agent == agent && since.is_none_or(|s| s == h.since_ms)) {
            self.drive(Event::AwakeEnded { agent: agent.to_string(), since }).await?;
        }
        Ok(())
    }

    /// The agent of an agent fragment that runs here, or refuses.
    fn runs(&self, fragment: &str) -> CellResult<String> {
        let rows = self.rows("SELECT identity FROM agents WHERE fragment = ?", vec![fragment.into()])?;
        let identity = rows.first().and_then(|r| r["identity"].as_str()).map(str::to_string);
        identity.ok_or_else(|| CellError::new(ErrorCode::NotFound, format!("{fragment} does not run on this computer")))
    }

    /// An operator's choice of save `number` for its next start (orgs.rs
    /// `start_from`; docs/api.md, Operators), only while it runs no
    /// container (409 once a start, a life or a sleep runs: its saves are
    /// that life's to change). Looked at and chosen in one turn (nothing
    /// awaits between), so no start planned before the choice restores
    /// another save. The newer saves are set aside (`Saves::choose`), and
    /// its strikes counted anew (`Event::SaveChosen`): its next wake or
    /// restart starts it from that save, and no start is made here. Again,
    /// the same. Answers its view.
    async fn choose_save(&self, number: u64) -> CellResult<ComputerView> {
        let id = self.must(MetaKey::Id)?;
        if self.lifecycle()?.running().is_some() {
            return Err(CellError::new(ErrorCode::Conflict, "it is running: a save is chosen only while it is asleep or won't wake"));
        }
        // one it had before it moved onto its disk takes it off, in the
        // same transaction (moving.rs)
        let now = self.now();
        let chosen = match self.way_back(&id, number, now)? {
            Some(chosen) => chosen,
            // a disk's start restores no save: a choice would answer and
            // change nothing (Codex on FIN-851)
            None if self.lifecycle()?.disk() => {
                return Err(CellError::invalid("its /data is a disk, which no start restores a save onto: only a save it had before it moved onto its disk takes it back off"));
            }
            None => self.update_saves(|s| s.choose(number, now))?,
        };
        let lost = chosen.map_err(|e| match e {
            NotChosen::NotKept { kept } => CellError::invalid(format!("it keeps no save {number}: it keeps {kept:?}")),
            NotChosen::Unusable => CellError::invalid(format!("save {number} was found unusable: no start restores it")),
        })?;
        for record in &lost {
            console_error!("{}", json!({ "computer": id, "unforgotten": record["id"] }));
        }
        let aside: Vec<u64> = self.saves()?.aside().iter().map(|s| s.number).collect();
        console_log!("{}", json!({ "computer": id, "chosen": number, "aside": aside }));
        // unasked: a start due meanwhile (a retry's) is its alarm's, never
        // this call's, which answers at once (Codex on this PR)
        self.drive(Event::SaveChosen).await?;
        self.view().await
    }

    /// Pins `image`, its owner's or an operator's: the next start takes it.
    async fn pin(&self, image: &str) -> CellResult<ComputerView> {
        // a computer made, never one a pin would leave half made
        self.must(MetaKey::Id)?;
        let images = js::from_js(&self.call("images", &[]).await?).map_err(CellError::host)?;
        if !images.as_array().is_some_and(|names| names.iter().any(|n| n == image)) {
            return Err(CellError::invalid(format!("no image {image:?} on this deployment (its images: {images})")));
        }
        // a disk's `/data` only an image that mounts it reads: never pinned
        // to one that would start on an empty disk of its own
        if self.disk()?.is_some() && !self.cfg.computer_disks.iter().any(|d| d == image) {
            return Err(CellError::invalid(format!("this computer's /data is a disk, and {image:?} is not an image that mounts one")));
        }
        // a snapshot of the old image no longer matches, so it starts from
        // this one and restores /data (decision 19); awake on another, its
        // owner is told an update is ready
        self.set_meta(MetaKey::Image, image)?;
        self.look_and_tell().await;
        self.view().await
    }

    /// The secrets to swap in for a request's placeholders (`b`, a request
    /// to `b.host`), when their tags name one agent that runs here now and
    /// that agent may use each provider: `{agent, identity, owner, secrets:
    /// [{provider, tag, secret}]}`, so the egress gates a key's call on the
    /// agent's owner's standing, charges it to them and counts each call as
    /// the agent's. A tag that names
    /// no agent of this computer (forged, another computer's, or an agent
    /// removed since) is refused. An agent may use every provider its owner
    /// has unless its owner narrowed it to a list (decision 44: a person's
    /// agents are not fenced from each other, so the list is a role's
    /// specialization, not a wall), as its fragment answers for each request.
    async fn credentials(&self, b: calls::Credentials) -> CellResult<calls::Found> {
        if b.placeholders.is_empty() || b.placeholders.len() > swap::PLACEHOLDERS_MAX {
            return Err(CellError::invalid(format!("ask for 1 to {} placeholders", swap::PLACEHOLDERS_MAX)));
        }
        let id = self.must(MetaKey::Id)?;
        let computer_owner = self.must(MetaKey::Owner)?;
        let rows = self.rows("SELECT fragment, owner, identity FROM agents ORDER BY added_at", vec![])?;
        let fragments: Vec<String> = rows.iter().filter_map(|r| r["fragment"].as_str().map(str::to_string)).collect();
        let keys = crate::keys::tag_keys(&self.env).await?;
        let has_several = b.placeholders.iter().any(|p| p.connection && self.cfg.providers.named(&p.provider, true).is_some_and(|row| row.several()));
        if has_several {
            let _ = self.connection_states(&computer_owner).await;
        }
        let mut agent: Option<&str> = None;
        let mut targets: Vec<Option<String>> = Vec::with_capacity(b.placeholders.len());
        for p in &b.placeholders {
            // a key's name no catalog key has is its agent's person's Vault's to answer
            if let Some(provider) = self.cfg.providers.named(&p.provider, p.connection) {
                if provider.takes(&b.host).is_none() {
                    return Err(CellError::new(ErrorCode::Forbidden, format!("{} is for {}, not {}", provider.name, provider.where_taken().join(", "), b.host)));
                }
            }
            let held_ids: Vec<String> = if p.connection && self.cfg.providers.named(&p.provider, true).is_some_and(|row| row.several()) {
                self.accounts.borrow().get(&p.provider).map(|l| l.iter().map(|h| h.id.clone()).collect()).unwrap_or_default()
            } else {
                vec![]
            };
            let (named, target_account) = swap::target_of(&keys, &id, &fragments, &p.provider, &held_ids, &p.tag).ok_or_else(|| {
                CellError::new(
                    ErrorCode::Forbidden,
                    format!("this {} placeholder names no agent on this computer: forged, another computer's, an agent removed from it, or an account disconnected since (read GET /api/computer again)", p.provider),
                )
            })?;
            if agent.is_some_and(|a| a != named) {
                return Err(CellError::invalid("one request's placeholders name one agent: send another's in a request of its own"));
            }
            agent = Some(named);
            targets.push(target_account.map(str::to_string));
        }
        let agent = agent.expect("at least one placeholder, each naming an agent");
        let row = rows.iter().find(|r| r["fragment"] == agent).expect("the agent named is one of the rows read");
        let owner = row["owner"].as_str().unwrap_or_default().to_string();
        let identity = row["identity"].as_str().unwrap_or_default().to_string();
        // asked of its fragment at each use: one its owner took away is
        // refused from their next request on (its time logged), and what
        // someone else's open ask is lent of them (FIN-720), a Vault's
        // secrets among them
        // its owner's own keys asked for are their Vault's (M16), asked
        // beside its fragment's grants, so the swap waits on no hop more;
        // one this computer kept before the move goes to the Vault first (a
        // hand-over that fails is logged: the keys their Vault holds still go)
        let mut own: Vec<&str> = b.placeholders.iter().filter_map(|p| self.cfg.providers.named(&p.provider, p.connection)).filter(|p| p.kind == Kind::Own).map(|p| p.name.as_str()).collect();
        own.sort_unstable();
        own.dedup();
        let asked_at = self.now();
        let grants = async {
            let grants = self.grants_of(agent, &identity, None).await?;
            Ok::<_, CellError>((grants, Some(self.now() - asked_at)))
        };
        // each wait timed from one start (`grantsMs`, `ownMs`): asked side by
        // side, the request waits the longer, never the two added
        let keys = async {
            if own.is_empty() {
                return Ok((vec![], None));
            }
            self.hand_over_logged().await;
            let keys = crate::vault::own_keys(&self.env, &owner, &own).await?;
            Ok((keys, Some(self.now() - asked_at)))
        };
        // and, for a Vault's secret, the org its owner is in now (FIN-1299),
        // asked of the registry beside them: whose Vault its egress asks too
        let vaulted = b.placeholders.iter().any(|p| self.cfg.providers.named(&p.provider, p.connection).is_none());
        // A registry that does not answer takes no one's own Vault with it:
        // logged, and the org's secrets go unasked (refused), while their
        // person's still fill
        let org = async {
            if !vaulted {
                return Ok(None);
            }
            Ok(match crate::vault::org_of(&self.env, &owner).await {
                Ok(org) => org.map(|o| o.id),
                Err(e) => {
                    self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "vault": "org", "error": e.code }), json!({ "message": e.message }));
                    None
                }
            })
        };
        let ((grants, grants_ms), (keys, own_ms), org) = futures_util::future::try_join3(grants, keys, org).await?;
        let mut secrets = vec![];
        // each operator key counted once a request, whatever tags name it
        let mut counted: Vec<&str> = vec![];
        // a Vault's secret (a key's name no catalog key has) is its egress's to ask
        // the agent's person's Vault for, this agent's now that its tag says so
        for (p, target_account) in b.placeholders.iter().zip(targets.iter()).filter(|(p, _)| self.cfg.providers.named(&p.provider, p.connection).is_some()) {
            let provider = self.cfg.providers.named(&p.provider, p.connection).expect("a catalog's, filtered so");
            // what its owner granted it, and on someone else's ask what the
            // place lends of it, else asked of them on a card (owner_ask.rs):
            // `permit::may_use` (FIN-1277)
            let takes = if provider.kind == Kind::Operator { Lent::Spend } else { Lent::Accounts };
            let hand = permit::Hand::Agent(permit::Agent { lend: grants.lend, takes, narrowed: !grants.may_use(&provider.name) });
            if let Err(why) = permit::may_use(hand, permit::What::Lent) {
                if let permit::NotUsable::Unlent(lent) = why {
                    let unasked = format!("{agent}: {}", why.message());
                    return Err(crate::owner_ask::refused(&self.env, agent, None, (&owner, true), crate::owner_ask::lend_card(permit::Ask::Lend(lent)), &unasked).await);
                }
                let list = grants.connections.as_deref().unwrap_or_default();
                return Err(CellError::new(
                    ErrorCode::Forbidden,
                    format!(
                        "{agent} may not use {}: its owner narrowed it to {} (null lets it use every provider its owner has)",
                        provider.name,
                        if list.is_empty() { "none".to_string() } else { list.join(", ") }
                    ),
                ));
            }
            let secret = match provider.kind {
                Kind::Connection => {
                    // a host under its account host: the account's own alone
                    let at = match provider.takes(&b.host) {
                        Some(Takes::Account(a)) => Some((a, b.host.as_str())),
                        _ => None,
                    };
                    let allowed = if provider.several() {
                        let held = self.accounts.borrow().get(&provider.name).cloned().unwrap_or_default();
                        if let Some(acct_id) = target_account.as_deref() {
                            if !grants.allows_account(&provider.name, acct_id, &held) {
                                return Err(CellError::new(
                                    ErrorCode::Forbidden,
                                    format!("{agent} may not use that {} account: its owner narrowed which {} accounts it may use", provider.name, provider.name),
                                ));
                            }
                        }
                        grants.allowed_accounts(&provider.name, &held)
                    } else {
                        if !grants.allows_single_account(&provider.name, None) {
                            return Err(CellError::new(
                                ErrorCode::Forbidden,
                                format!("{agent} may not use {}: its saved account restriction cannot be verified now that {} allows a single account", provider.name, provider.name),
                            ));
                        }
                        None
                    };
                    self.connection_token(&owner, &provider.name, agent, allowed.as_deref(), grants.account(&provider.name), target_account.as_deref(), at).await?
                }
                // its call gated on its owner's standing and charged after
                // (`egress_swap`), within its calls an hour here, and counted
                // in them as it goes
                Kind::Operator => {
                    if !counted.contains(&provider.name.as_str()) {
                        self.within_hour(provider)?;
                        counted.push(&provider.name);
                    }
                    crate::keys::operator_key(&self.env, &provider.name).await?
                }
                Kind::Own => {
                    let key = own.iter().position(|o| *o == provider.name).and_then(|i| keys[i].clone());
                    key.ok_or_else(|| CellError::new(ErrorCode::NotConnected, format!("give your own {} key first (PUT /api/connections/{}/key)", provider.name, provider.name)))?
                }
            };
            if secret.is_empty() || !secret.bytes().all(|b| (0x21..=0x7e).contains(&b)) {
                return Err(CellError::new(ErrorCode::UpstreamFailed, format!("{}'s credential is not a printable token", provider.name)));
            }
            secrets.push(calls::Secret { provider: provider.name.clone(), tag: p.tag.clone(), connection: p.connection, secret });
        }
        // a Vault's secret names no catalog provider (the Vault holds whom
        // it is granted to): what the ask's place lends of their accounts
        let theirs = permit::Agent { lend: grants.lend, takes: Lent::Accounts, narrowed: false };
        let accounts = permit::may_use(permit::Hand::Agent(theirs), permit::What::Lent).is_ok();
        Ok(calls::Found { agent: agent.to_string(), owner, identity, secrets, accounts, grants_ms, own_ms, org })
    }

    /// `owner`'s token for `provider`: WorkOS Pipes', for the WorkOS user
    /// `owner` signed in as, asked for each swap (Pipes holds and refreshes
    /// it), so a connection disconnected or revoked stops at the next
    /// request. What Pipes answers is the connection's state too, as the
    /// guest's view lists it (`note_state`). Where the owner connects
    /// several accounts there, it is the token of the one `agent` uses: its
    /// pick, else the default (`connection_accounts::chosen`), named to
    /// Pipes by its id; only an account the owner's list named is ever named.
    /// `at`, a request to a host under the row's account host: the token is
    /// Pipes' credential's, and only if the metadata Pipes keeps of the
    /// account names that very host (`AccountHost::of_metadata`): a host
    /// under the suffix is anyone's (a Salesforce org anyone makes), so a
    /// token goes to its own account's alone.
    #[allow(clippy::too_many_arguments)]
    async fn connection_token(&self, owner: &str, provider: &str, agent: &str, allowed: Option<&[String]>, pick: Option<&str>, target: Option<&str>, at: Option<(&AccountHost, &str)>) -> CellResult<String> {
        // only one its states say is connected, as the guest's view lists
        // them: one its owner disconnected stays refused, whatever Pipes
        // may hold for it since (an import landed late: registry/
        // connection_signin.rs `fence_connection`), and no token is asked
        match self.connection_states(owner).await.get(provider) {
            Some(ProviderState::Connected) => {}
            Some(ProviderState::NeedsReauthorization) => return Err(CellError::new(ErrorCode::NotConnected, format!("connect {provider} again: its account needs authorizing again"))),
            _ => return Err(CellError::new(ErrorCode::NotConnected, format!("connect {provider} first: no account is connected"))),
        }
        let account = match self.cfg.providers.get(provider).is_some_and(|p| p.several()) {
            true => {
                let held = self.accounts.borrow().get(provider).cloned().unwrap_or_default();
                match fragment_core::connection_accounts::chosen_for(allowed, pick, target, &held) {
                    Ok(id) => Some(id.to_string()),
                    Err(Unchosen::NeedsReauthorization) => return Err(CellError::new(ErrorCode::NotConnected, format!("connect {provider} again: the account {agent} uses needs authorizing again"))),
                    Err(Unchosen::NotConnected) => return Err(CellError::new(ErrorCode::NotConnected, format!("connect {provider} first: no account is connected"))),
                }
            }
            false => None,
        };
        let user = self.workos_user(owner).await?.ok_or_else(|| CellError::new(ErrorCode::NotConnected, format!("{owner} has no WorkOS account to connect {provider} with")))?;
        let api = &self.cfg.workos()?.api;
        // Pipes', or held in the owner's Vault (`custody`), refreshed there first when due
        let whose = crate::custody::Whose { person: owner, user: &user };
        let (status, answer) = crate::custody::token(&self.env, self.cfg, api, provider, whose, account.as_deref(), at.is_some()).await?;
        if status != 200 {
            crate::error::vendor_said("WorkOS", "token", status, answer["message"].as_str().unwrap_or_default());
            return Err(CellError::new(ErrorCode::UpstreamFailed, format!("WorkOS refused {provider}'s token ({status})")));
        }
        if answer["active"] != true {
            // the guest's next read lists the connection no more
            let (state, why) = match answer["error"].as_str() {
                Some("needs_reauthorization") => (ProviderState::NeedsReauthorization, format!("connect {provider} again: its account needs authorizing again")),
                _ => (ProviderState::NotConnected, format!("connect {provider} first: no account is connected")),
            };
            match &account {
                Some(id) => self.note_account(provider, id, state),
                None => self.note_state(provider, state),
            }
            return Err(CellError::new(ErrorCode::NotConnected, why));
        }
        let token = match at {
            None => answer["access_token"]["access_token"].as_str(),
            Some(_) => answer["credential"]["value"].as_str(),
        };
        let token = token.filter(|t| !t.is_empty()).ok_or_else(|| CellError::new(ErrorCode::UpstreamFailed, "WorkOS answered no token"))?;
        match &account {
            Some(id) => self.note_account(provider, id, ProviderState::Connected),
            None => self.note_state(provider, ProviderState::Connected),
        }
        if let Some((a, host)) = at {
            match a.of_metadata(&answer["credential"]["metadata"]) {
                Some(its) if its == host => {}
                Some(its) => return Err(CellError::new(ErrorCode::Forbidden, format!("this {provider} account is at {its}, not {host}: send its calls there"))),
                None => return Err(CellError::new(ErrorCode::UpstreamFailed, format!("WorkOS names no host under {} for this {provider} account: connect {provider} again", a.under))),
            }
        }
        Ok(token.to_string())
    }

    /// Keeps the newest `max` rows of `table` (by expiry).
    fn trim(&self, table: &str, max: u64) -> CellResult<()> {
        assert!(matches!(table, "tickets" | "sessions"), "a table of this file's");
        self.exec(&format!("DELETE FROM {table} WHERE hash NOT IN (SELECT hash FROM {table} ORDER BY expires_at DESC LIMIT {max})"), vec![])
    }

    /// A keepalive closed: it counts only if its container is the running
    /// one, and as the lifecycle's count coming down to the keepalives still
    /// open (`drive_after`): one closed already for want of its socket (a
    /// deploy's, its close late) counts once.
    async fn keepalive_closed(&self, ws: &WebSocket) {
        let current = self.lifecycle().map(|l| format!("g{}", l.generation())).unwrap_or_default();
        if !self.state.get_tags(ws).contains(&current) {
            return;
        }
        if let Err(e) = self.drive_after(None).await {
            self.say_failed(json!({ "computer": self.meta(MetaKey::Id).ok().flatten(), "failed": "keepalive-closed", "error": e.code }), json!({ "message": e.message }));
        }
    }

    /// The running start's keepalives the runtime holds open: each socket
    /// accepted for that start (tagged with its generation) and open, so not
    /// one closing (its close handler closed it first) nor one a deploy
    /// disconnected (the runtime lists none such).
    fn keepalives_held(&self) -> CellResult<usize> {
        let tag = format!("g{}", self.lifecycle()?.generation());
        let open = |ws: &WebSocket| AsRef::<worker_sys::web_sys::WebSocket>::as_ref(ws).ready_state() == worker_sys::web_sys::WebSocket::OPEN;
        Ok(self.state.get_websockets_with_tag(&tag).iter().filter(|ws| open(ws)).count())
    }

    /// The guest's keepalive: accepted here, so it is the Computer DO's own
    /// activity (spike S3), and counted by the lifecycle while it is open.
    async fn keepalive(&self, req: &Request) -> CellResult<Response> {
        if req.headers().get("upgrade")?.is_none_or(|u| !u.eq_ignore_ascii_case("websocket")) {
            return Err(CellError::invalid("the keepalive is a WebSocket"));
        }
        let pair = WebSocketPair::new()?;
        // tagged with its container's start: a late close from an earlier one counts for nothing
        let generation = format!("g{}", self.lifecycle()?.generation());
        self.state.accept_websocket_with_tags(&pair.server, &["keepalive", &generation]);
        self.drive(Event::Opened { socket: Socket::Keepalive }).await?;
        Ok(Response::from_websocket(pair.client)?)
    }

    /// The guest's notices socket (`GET /api/computer/notices`): told which
    /// chat has a new record (`send_notice`). Unlike the keepalive it holds
    /// nothing awake: tagged `n{generation}`, never `g{generation}`, so the
    /// lifecycle never counts it, and its close is no keepalive's. One at a
    /// time: a guest opens another only once it has given up on the last,
    /// so those before it are closed (bounded, however its connections end).
    /// It opens saying the view changed (`view_changed`): the guest reads
    /// its view at that, and a guest that hears nothing of it knows it
    /// speaks with a cell before such notices (bridge.rs `notices`).
    fn notices_socket(&self, req: &Request) -> CellResult<Response> {
        if req.headers().get("upgrade")?.is_none_or(|u| !u.eq_ignore_ascii_case("websocket")) {
            return Err(CellError::invalid("the notices socket is a WebSocket"));
        }
        for before in self.state.get_websockets_with_tag("notices") {
            let _ = before.close(Some(1000), Some("replaced"));
        }
        let pair = WebSocketPair::new()?;
        // tagged with its container's start: an earlier start's is told nothing
        let life = self.lifecycle()?;
        let generation = format!("n{}", life.generation());
        self.state.accept_websocket_with_tags(&pair.server, &["notices", &generation]);
        pair.server.send_with_str(VIEW_CHANGED)?;
        // then the wakes it was not open to hear, for its agents still:
        // the chat that woke it is read first, not at its turn in the
        // read of every chat this opening makes. Only a running start's
        // socket takes them, as `to_guest` tells only one.
        let unheard = match life.running() {
            Some(_) => self.unheard.borrow_mut().take(),
            None => vec![],
        };
        if !unheard.is_empty() {
            let runs = self.agents_run().unwrap_or_default();
            for (_, frame) in unheard.iter().filter(|(agent, _)| runs.contains(agent)) {
                let _ = pair.server.send_with_str(frame);
            }
        }
        Ok(Response::from_websocket(pair.client)?)
    }

    /// A wake's notice (its frame, as the fragment wrote it), sent to each
    /// notices socket of the running start, for an agent it runs: one moved
    /// off it keeps its wake subscriptions elsewhere, and its chats are no
    /// longer its guest's to hear of. With none open (a wake of it asleep,
    /// or its socket opening again), held for the next (`Unheard`). One
    /// not sent is passed over, never the wake's failure: the guest reads
    /// every chat as it opens its socket again.
    fn send_notice(&self, frame: &str) {
        let Ok(v) = crate::json_text::<Value>(frame) else { return };
        let (Some(agent), Some(fragment), Some(channel)) = (v["agent"].as_str(), v["fragment"].as_str(), v["channel"].as_str()) else { return };
        if !self.agents_run().is_ok_and(|runs| runs.iter().any(|a| a == agent)) {
            return;
        }
        if !self.to_guest(frame) {
            self.unheard.borrow_mut().hold(agent, fragment, channel, frame);
        }
    }

    /// The identities (npubs, as a notice names them) of the agents it runs.
    fn agents_run(&self) -> CellResult<Vec<String>> {
        // bounded: at most AGENTS_MAX rows
        let rows = self.rows("SELECT identity FROM agents", vec![])?;
        Ok(rows.iter().filter_map(|r| r["identity"].as_str().map(fragment_core::npub::display)).collect())
    }

    /// What its guest reads of it (`GET /api/computer`) changed: its guest
    /// is told to read it again (`{"type":"computer"}`), as it reads it at
    /// no other time but its start and each opening of its notices socket.
    /// One not sent is passed over: a guest that missed it opens its socket
    /// again, and reads its view then.
    fn view_changed(&self) {
        let _ = self.to_guest(VIEW_CHANGED);
    }

    /// `frame` sent on each notices socket of the running start: whether
    /// one was open to take it. None while none runs: asleep, a socket of
    /// its ended start may not have closed yet, and takes what it never
    /// hears (Codex on FIN-1203).
    fn to_guest(&self, frame: &str) -> bool {
        let open = self.state.get_websockets_with_tag("notices");
        if open.is_empty() {
            return false;
        }
        let Some(running) = self.lifecycle().ok().and_then(|life| life.running()) else { return false };
        let tag = format!("n{running}");
        let mut sent = false;
        for ws in open.iter().filter(|ws| self.state.get_tags(ws).contains(&tag)) {
            sent |= ws.send_with_str(frame).is_ok();
        }
        sent
    }

    /// A request to one of its ports, from its owner (a session the router
    /// read from the cookie, or a signer it resolved).
    /// The operators' SimpleX moves, by agent (`MetaKey::SimplexMoves`).
    /// The record this object wrote; one that does not decode is
    /// corruption, said so, never read as no moves (which would let a
    /// computer start a core for a link its door runs).
    fn simplex_moves(&self) -> CellResult<serde_json::Map<String, Value>> {
        match self.meta(MetaKey::SimplexMoves)? {
            None => Ok(serde_json::Map::new()),
            Some(t) => crate::json_text::<serde_json::Map<String, Value>>(&t).map_err(|e| CellError::host(format!("its SimpleX move record does not decode: {e}"))),
        }
    }

    fn set_simplex_moves(&self, moves: &serde_json::Map<String, Value>) -> CellResult<()> {
        match moves.is_empty() {
            true => self.exec("DELETE FROM meta WHERE key = ?", vec![MetaKey::SimplexMoves.key().into()])?,
            false => self.set_meta(MetaKey::SimplexMoves, &Value::Object(moves.clone()).to_string())?,
        }
        // its guest's view names the agents whose SimpleX moved
        self.view_changed();
        Ok(())
    }

    /// A call to its bridge's SimpleX routes (images/bridge simplex/http.rs,
    /// on its screen port), as the operators' move makes them, its answer
    /// used only whole: each names its SHA-256 (`x-door-sha256`), a save's
    /// its save's, which its door's bucket checks as it stores it (a
    /// handover's, streamed on, never held here). None: damaged on its way
    /// (FIN-775; Codex's round on f434be3bb), its bytes not what it names.
    async fn simplex_call(&self, req: worker_sys::web_sys::Request) -> CellResult<Option<Response>> {
        let out = self.call("port", &[JsValue::from_f64(f64::from(SIMPLEX_PORT)), JsValue::from(req), JsValue::from_f64(0.0)]).await?;
        let resp: worker_sys::web_sys::Response = out.dyn_into().map_err(|_| CellError::host("the port answered no Response"))?;
        let mut r = Response::from(resp);
        if r.status_code() == 200 && r.headers().get("x-door-length")?.is_some() {
            return Ok(Some(r));
        }
        let (status, headers) = (r.status_code(), r.headers().clone());
        // an older image's bridge names none: no move begins on it
        let named = headers.get("x-door-sha256")?.ok_or_else(|| CellError::new(ErrorCode::Conflict, "its bridge names no SHA-256 for its answers, as an older image's: restart its computer onto this release's image"))?;
        let bytes = r.bytes().await?;
        if named != hex::encode(Sha256::digest(&bytes)) {
            return Ok(None);
        }
        Ok(Some(Response::from_bytes(bytes)?.with_status(status).with_headers(headers)))
    }

    /// One agent's SimpleX move record (`op`): `read` (it, whether its
    /// computer is awake, and its bridge's word on its link then), `set`
    /// (its connector, door, step and chat, as its move goes on; never its
    /// mark, which only its handover and way back set), or `forget` (done
    /// or gone back; never one still marked moved). A `set` names the step
    /// it moves on from (`from`, "" for none: a `go` claiming it), and is
    /// refused when the record stands elsewhere: two `go`s at once never
    /// both act on one step (two connectors made, two cores of one link).
    /// Whether the `fail-set` lever fails this set (to `step`), counted.
    fn failing_set(&self, step: &Value) -> bool {
        let mut f = self.failing_sets.borrow_mut();
        let fails = f.1 > 0 && *step == f.0.as_str();
        f.1 -= u32::from(fails);
        fails
    }

    async fn simplex_record(&self, b: &calls::SimplexMoves) -> CellResult<Value> {
        let agent = Some(b.agent.as_str()).filter(|a| fragment_proto::valid_fragment_name(a)).ok_or_else(|| CellError::invalid("name its agent"))?;
        if self.rows("SELECT 1 FROM agents WHERE fragment = ?", vec![agent.into()])?.is_empty() {
            return Err(CellError::new(ErrorCode::NotFound, format!("{agent} is not on this computer")));
        }
        let mut moves = self.simplex_moves()?;
        match b.op.as_str() {
            "read" if self.failing_reads.get() > 0 && moves.get(agent).is_some_and(|r| r["moved"] == true) => {
                self.failing_reads.set(self.failing_reads.get() - 1);
                Err(CellError::host("the test lever's failed read"))
            }
            "read" => {
                // whether it is awake and always on, its own word (its
                // bridge's view of always-on is read a minute late)
                let life = self.lifecycle()?;
                let awake = matches!(life.phase, Phase::Awake { .. });
                let mut link = Value::Null;
                if awake {
                    let asked = worker_sys::web_sys::Request::new_with_str(&format!("http://computer/simplex/state?agent={agent}")).map_err(|_| CellError::host("a request"))?;
                    // its bridge still starting answers nothing yet: said so;
                    // one damaged on its way says so too, read as nothing
                    link = match self.simplex_call(asked).await {
                        Ok(Some(mut r)) => json!({ "status": r.status_code(), "said": r.read_json::<Value>().await.unwrap_or(Value::Null) }),
                        Ok(None) => json!({ "status": 0, "said": "its answer came damaged on its way: ask again" }),
                        Err(e) => json!({ "status": 0, "said": e.message }),
                    };
                }
                Ok(json!({ "record": moves.get(agent), "awake": awake, "alwaysOn": life.always_on(), "link": link }))
            }
            "set" if self.failing_set(b.record.as_ref().map_or(&Value::Null, |r| &r["step"])) => Err(CellError::host("the test lever's failed set")),
            "set" => {
                let from = b.from.as_deref().ok_or_else(|| CellError::invalid("a set names the step it moves on from (from)"))?;
                let at = moves.get(agent).map(|r| r["step"].as_str().unwrap_or("").to_string());
                if at.as_deref().unwrap_or("") != from || (at.is_some() && from.is_empty()) {
                    return Err(CellError::new(ErrorCode::Conflict, format!("{agent}'s SimpleX move is at {:?}, not {from:?}: {MOVED_ON}; ask again", at.unwrap_or_default())));
                }
                // a `go`'s own claim, when it names one: another's claim
                // (this one let go by a `back`, then claimed again) is not it
                if let Some(claim) = b.claim.as_deref() {
                    if moves.get(agent).is_some_and(|r| r["claim"].as_str() != Some(claim)) {
                        return Err(CellError::new(ErrorCode::Conflict, format!("{agent}'s SimpleX move is another `go`'s now: this one stops")));
                    }
                }
                let rec = moves.entry(agent.to_string()).or_insert_with(|| json!({ "moved": false }));
                for k in ["connector", "door", "step", "chat", "staged", "claim"] {
                    if let Some(v) = b.record.as_ref().and_then(|r| r.get(k)).filter(|v| v.is_string() || v.is_boolean()) {
                        rec[k] = v.clone();
                    }
                }
                let rec = rec.clone();
                self.set_simplex_moves(&moves)?;
                Ok(rec)
            }
            "forget" => {
                if moves.get(agent).is_some_and(|r| r["moved"] == true) {
                    return Err(CellError::new(ErrorCode::Conflict, format!("{agent}'s SimpleX is marked moved: its way back first")));
                }
                moves.remove(agent);
                self.set_simplex_moves(&moves)?;
                Ok(json!({ "forgot": agent }))
            }
            op => Err(CellError::invalid(format!("no op {op:?}: read, set or forget"))),
        }
    }

    /// An operator's SimpleX move of an agent (`x-door-agent`) at its
    /// bridge, its computer awake (asleep, it is woken, and asked again):
    /// its handover (`x-door-act: handover`), marked moved before its
    /// bridge is asked, so no start after this one runs its core; its
    /// ticket kept, so an answer lost is asked again with the same one,
    /// which its bridge answers with the same save. Or its way back
    /// (`back`): its door's newest save the
    /// body (`x-door-behind` passed on), marked moved no more once its
    /// bridge placed it. Its bridge's answer is passed on as it came; a
    /// handover it refused at its first ask (a 4xx but `moved`: it changed
    /// nothing) is marked moved no more, a retried one's never
    /// (`fragment_core::door::handover_refusal_unmarks`).
    async fn simplex_hand(&self, req: Request) -> CellResult<Response> {
        let header = |k: &str| req.headers().get(k).ok().flatten().unwrap_or_default();
        let (act, agent, behind) = (header("x-door-act"), header("x-door-agent"), header("x-door-behind"));
        if !matches!(self.lifecycle()?.phase, Phase::Awake { .. }) {
            self.wake(Wake::Tab).await?;
            return Err(CellError::new(ErrorCode::Conflict, "its computer is waking: ask again in a moment").retry_after(PORT_RETRY_MS));
        }
        let rec = self.simplex_moves()?.get(&agent).cloned().ok_or_else(|| CellError::new(ErrorCode::Conflict, format!("no SimpleX move of {agent:?} begun here")))?;
        let computer = self.must(MetaKey::Id)?;
        let handover = match act.as_str() {
            "handover" => true,
            "back" => false,
            _ => return Err(CellError::invalid("x-door-act: handover or back")),
        };
        // asked again with the ticket it was given (its first ask's answer
        // lost, or its save damaged on its way)
        let retried = handover && rec["moved"] == true && rec["ticket"].is_object();
        let ticket = match rec["ticket"].clone() {
            t if retried => t,
            _ => crate::fragment::ask(&self.env, &agent, "computer/simplex-move", &json!({ "computer": computer, "act": act })).await?,
        };
        // a handover marked before its bridge is asked; a way back unmarked
        // only once its bridge placed its door's save (until then a retry
        // is the way back again, never a connector deleted beside a link
        // still moved)
        if handover {
            // its record as it stands after that wait, looked at and marked
            // with nothing awaited between: a `back` that let the move go
            // meanwhile leaves no move to mark, so no core is stopped for
            // none (Codex's round on 8cacd32d1)
            if self.simplex_moves()?.get(&agent).map(|r| r["step"].clone()) != Some(json!("made")) {
                return Err(CellError::new(ErrorCode::Conflict, format!("{agent}'s SimpleX move was let go, or went on, as its handover began: nothing handed over")));
            }
            self.simplex_move_update(&agent, |r| {
                r["moved"] = json!(true);
                r["ticket"] = ticket.clone();
            })?;
            // a snapshot from before its link moved is let go (it is only a
            // cache): a start from it could boot an image whose bridge knows
            // no move, its old core beside its door's (Codex's round on f434be3bb)
            self.update_saves(|s| s.snapshot_failed())?;
        }
        let headers = worker_sys::web_sys::Headers::new().map_err(|_| CellError::host("headers"))?;
        let init = worker_sys::web_sys::RequestInit::new();
        init.set_method("POST");
        if handover {
            headers.set("content-type", "application/json").map_err(|_| CellError::host("a header"))?;
            init.set_body(&JsValue::from_str(&ticket.to_string()));
        } else {
            headers.set("x-door-ticket", &ticket.to_string()).map_err(|_| CellError::host("a header"))?;
            headers.set("x-door-behind", if behind == "1" { "1" } else { "0" }).map_err(|_| CellError::host("a header"))?;
            // its SHA-256, the door's, which the bridge checks before it
            // places it (a copy damaged on its way, seen once on Cloudflare,
            // is refused and asked for again); streamed, never held whole
            // here (a save may be 64 MiB, past what an isolate holds twice)
            if let Some(sha) = req.headers().get("x-door-sha256")?.filter(|s| s.len() == 64) {
                headers.set("x-door-sha256", &sha).map_err(|_| CellError::host("a header"))?;
            }
            if let Some(body) = req.inner().body() {
                init.set_body(&body);
            }
        }
        init.set_headers(&headers);
        let path = if handover { "handover" } else { "back" };
        let asked = worker_sys::web_sys::Request::new_with_str_and_init(&format!("http://computer/simplex/{path}?agent={agent}"), &init).map_err(|_| CellError::host("a request"))?;
        // its answer damaged on its way: nothing marked or unmarked here (it
        // may have placed its save, or refused), asked again as damaged, as
        // its bridge's own refusal of a damaged save is
        let Some(mut answer) = self.simplex_call(asked).await? else {
            return Ok(json_response(&json!({ "error": "damaged", "message": "its bridge's answer came damaged on its way (FIN-775): ask again" }))?.with_status(422));
        };
        let status = answer.status_code();
        let unmark = |r: &mut Value| {
            r["moved"] = json!(false);
            r["ticket"] = Value::Null;
        };
        // its bridge's link not moved: placed by a way back whose answer
        // was lost before this one, or never handed over; either way its
        // computer runs it, so the mark goes (a retry is never stuck)
        let not_moved = !handover && status == 409 && {
            let said: Value = answer.read_json().await.unwrap_or(Value::Null);
            let not = said["error"] == "not_moved";
            answer = json_response(&said)?.with_status(status);
            not
        };
        if !handover && (status == 200 || not_moved) {
            self.simplex_move_update(&agent, unmark)?;
            if not_moved {
                return json_response(&json!({ "back": "already" }));
            }
        } else if handover && status == 200 {
            if let Some(chat) = answer.headers().get("x-simplex-chat")?.filter(|c| fragment_proto::valid_fragment_name(c)) {
                self.simplex_move_update(&agent, |r| r["chat"] = json!(chat))?;
            }
        } else if handover && (400..500).contains(&status) {
            let said: Value = answer.read_json().await.unwrap_or(Value::Null);
            if fragment_core::door::handover_refusal_unmarks(said["error"].as_str().unwrap_or(""), retried) {
                self.simplex_move_update(&agent, unmark)?;
            }
            return Ok(json_response(&said)?.with_status(status));
        }
        Ok(answer)
    }

    /// One agent's move record changed as it stands now: read again with
    /// nothing awaited before its write, so another agent's move written
    /// meanwhile (its own request's turn) is never put back as it was.
    fn simplex_move_update(&self, agent: &str, change: impl FnOnce(&mut Value)) -> CellResult<()> {
        let mut moves = self.simplex_moves()?;
        if let Some(rec) = moves.get_mut(agent) {
            change(rec);
            self.set_simplex_moves(&moves)?;
        }
        Ok(())
    }

    async fn port(&self, req: Request) -> CellResult<Response> {
        let owner = self.must(MetaKey::Owner)?;
        let who = match (req.headers().get(SESSION_HEADER)?, req.headers().get(SIGNER_HEADER)?) {
            (Some(session), _) => {
                let rows = self.rows("SELECT identity, expires_at FROM sessions WHERE hash = ?", vec![sha_hex(&session).into()])?;
                rows.first().filter(|r| r["expires_at"].as_i64().unwrap_or(0) >= self.now()).and_then(|r| r["identity"].as_str().map(str::to_string))
            }
            (None, Some(signer)) => Some(signer),
            (None, None) => None,
        };
        if !who.as_deref().is_some_and(|w| permit::owner_is(w, &owner)) {
            return Err(CellError::new(ErrorCode::Unauthenticated, "sign in to this computer: its owner opens it from the platform"));
        }
        let port: u16 = req.headers().get(PORT_HEADER)?.and_then(|p| p.parse().ok()).filter(|p| (1..=PORT_MAX).contains(p)).ok_or_else(|| CellError::invalid("name a port"))?;
        // a request to a sleeping computer's port wakes it, as a tab does
        if !matches!(self.lifecycle()?.phase, Phase::Awake { .. } | Phase::Sleeping { .. }) {
            self.wake(Wake::Tab).await?;
            // only to its own start's container: still asleep (a start owed,
            // one held up), or not yet past the container before it, the one
            // that answers would be that earlier one
            let life = self.lifecycle()?;
            if matches!(life.phase, Phase::Asleep { .. }) || unplanned_start(&life, &self.saves()?).is_some() {
                return Err(CellError::new(ErrorCode::Conflict, "its computer is still starting: try again in a moment").retry_after(PORT_RETRY_MS));
            }
        }
        // one going to sleep, read after any wait (a sleep may have begun
        // during the wake's): woken after it, and its container, which the
        // sleep saves, hears nothing of this request. Nothing is awaited
        // from here until entry.mjs's `port` has read the sleeps begun,
        // which closes one that begins as its upgrade waits
        if matches!(self.lifecycle()?.phase, Phase::Sleeping { .. }) {
            self.wake(Wake::Tab).await?;
            return Ok(Response::error("its computer is going to sleep, and wakes again after: try again in a moment", 503)?);
        }
        let every = JsValue::from_f64(fragment_core::computer::TAB_USED_EVERY_MS as f64);
        let out = self.call("port", &[JsValue::from_f64(f64::from(port)), JsValue::from(req.inner()), every]).await?;
        let resp: worker_sys::web_sys::Response = out.dyn_into().map_err(|_| CellError::host("the port answered no Response"))?;
        // the image's answer is never the platform's refusal, whatever it sent
        Ok(crate::error::foreign(Response::from(resp))?)
    }
}

/// Batches of `vault::SECRETS_MAX` own keys one hand-over sends at most
/// (`ComputerCell::hand_over_own`): far more than a catalog has ever offered
/// own providers, one row each.
const OWN_HANDOVER_BATCHES: usize = 16;

/// What its owner's pages show of its phase, and so are told of as it
/// changes: the phase its view shows (`Lifecycle::shown`), and the stored
/// one, as a start due (shown starting before its alarm) is made.
fn phase_told(life: &Lifecycle, now_ms: i64) -> (std::mem::Discriminant<Phase>, ComputerPhase) {
    (std::mem::discriminant(&life.phase), life.shown(now_ms))
}
