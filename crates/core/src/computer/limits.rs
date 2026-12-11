//! The bounds a computer's lifecycle keeps: its holds, deadlines, pauses and
//! counts, each checked against the others as it builds.

/// With nothing open, how long a wake or a closed socket holds a computer
/// awake (decision 39): the one number (Paul, 2026-11-18).
pub const IDLE_MS: i64 = 20 * 60_000;
/// Starts that fail in a row before the computer stops trying.
pub const STARTS_FAILED_MAX: u32 = 3;
/// How long a computer that won't wake waits before a wake that is not its
/// owner's (a record, typing begun, a join, a port tab) tries one
/// start again: "won't wake" is never for good, since what failed may have
/// passed (a storage error, a disk a release made room on), yet a computer
/// that still fails costs at most one start this often, and only while
/// something wants it (2026-11-03: one storage error left a computer
/// refusing every wake for four days).
pub const WONT_WAKE_RETRY_MS: i64 = 30 * 60_000;
/// A Durable Object's alarm runs at most this long (Cloudflare's limits:
/// "Alarm handler invocations have a maximum wall time of 15 minutes"),
/// and a save's steps run inside the alarm whose events asked for them
/// (the cell's `drive_events`): an idle sleep's hold, save and stop, an
/// awake save's hold, save and unhold, all in one. Each of a computer's
/// drives is bounded to fit it (cell/src/computer.rs), a request's as an
/// alarm's: each start its events leave due is the next alarm's, never
/// made in what is left of a drive, so a self-hosted box's runtime gives
/// each handler this wall and a minute (crates/box).
pub const ALARM_WALL_MS: i64 = 15 * 60_000;
/// A start that has not reported ready by then has failed: a new image's
/// first pull at a location takes 24–40 s (spike S3b), and a start from a
/// save restores it whole first, 5.7 GB in 147 s on the production fleet
/// (2026-11-02). Three minutes cut a restore of 5.9 GB at 165 s, every
/// try, so that computer never started again (2026-11-03): a restore is
/// given nine minutes and more (the cell's `RESTORE_MS`, which also
/// leaves an alarm's other events room: a start made by an alarm fits it).
pub const START_DEADLINE_MS: i64 = 15 * 60_000;
/// A sleep's stop (snapshot, signal, five seconds of exit, destroy)
/// finishes within this, or it is asked again: its snapshot is given up to
/// five minutes, a full disk's first one (the cell's `SNAPSHOT_MAX_MS`),
/// and its other steps seconds.
pub const SLEEP_DEADLINE_MS: i64 = 6 * 60_000;
/// A stop under way is looked at this often (its alarm), so a new
/// isolate's look (the cell's `adopt`) finds one whose end its isolate lost,
/// its container gone, as soon as when its deadline was a minute.
pub const STOP_LOOK_MS: i64 = 60_000;
/// Awake time is metered at least this often.
pub const METER_EVERY_MS: i64 = 5 * 60_000;
/// What a computer keeps in the platform's bucket (its saves, its disk) is
/// counted this often, asleep or awake (`Stored`): daily, as a fragment's
/// storage is.
pub const STORED_EVERY_MS: i64 = 24 * 3_600_000;
/// A count of what it keeps, its listing and its row's send (a task of its
/// own, beside its alarm), ends within this, or is given up and tried again.
pub const STORED_PASS_MS: i64 = 30_000;
/// Its disk's listing gives up this long into a pass, leaving the pass the
/// rest for its row's send: a disk not listed whole by then is not counted
/// this time.
pub const STORED_LIST_MS: i64 = 20_000;
const _: () = assert!(STORED_LIST_MS < STORED_PASS_MS && STORED_PASS_MS < STORED_EVERY_MS, "a listing fits its pass, and a pass its day");
/// Its disk's cleaner's pass (cell/src/cleaner.rs), asked at most every
/// `STORED_EVERY_MS`, after its count's attempt however that ended, is
/// waited on this long, apart from the count's `STORED_PASS_MS`: a slow
/// pass never holds up a count, nor a slow count a pass; one not answered
/// by then is the next day's (what it deleted is gone; the rest is planned
/// again).
pub const STORED_CLEAN_MS: i64 = 60_000;
/// Its disk's compaction (`computer::compact`), asked with its cleaner's
/// pass, after it, is waited on this long: one not answered by then posts
/// nothing (what it put is named by no head, and goes with a later pass).
pub const STORED_COMPACT_MS: i64 = 60_000;
/// A running computer is heard from at least every `METER_EVERY_MS` (its
/// alarm), or each step of a save (`SAVE_DEADLINE_MS`), behind whose run
/// that alarm can wait (`ALARM_WALL_MS`). An event that comes
/// when nothing was heard of it for longer than this was heard late: its
/// alarms went unheard (a handler that failed before it asked for
/// another, or the platform's delay), and nothing shows it ran meanwhile,
/// so that time is not metered (FIN-511).
pub const ALARM_LATE_MS: i64 = 20 * 60_000;
/// No awake row longer than this is charged (`awake_batch`): the longest the
/// lifecycle meters is a meter's wait and a sleep's steps, each heard within
/// `ALARM_LATE_MS`, about twenty minutes in all, so one longer came from a
/// path it should not have, and is logged, never billed (FIN-511).
pub const AWAKE_ROW_MAX_MS: i64 = 60 * 60_000;
/// The pause before a failed start is tried again, doubled for each
/// failure before it.
pub const RETRY_PAUSE_MS: i64 = 5_000;
/// A takeover that failed (the cell's `take_over`: a new isolate's first
/// look at a container) is tried again by an alarm within this: each try is
/// one destroy, or one adopt, of a container, never a tight loop past a
/// deadline already gone.
pub const TAKE_OVER_RETRY_MS: i64 = 60_000;
/// After the guest's last keepalive closes, a save is asked for this much
/// later, unless one opens first: turns back to back save once.
pub const SAVE_SETTLE_MS: i64 = 30_000;
/// A port tab's use (a message from its page) is told to the lifecycle at
/// most this often, the first at once and the rest at the window's end or
/// its tab's close (cell/entry.mjs, `#used`: one lifecycle write a minute
/// for a person at work, not one a keystroke). So a use the lifecycle has
/// not heard yet is never more than this after the last it heard, while
/// that tab stays open (`Lifecycle`'s `tab_used_ms`).
pub const TAB_USED_EVERY_MS: i64 = 60_000;
/// While a keepalive stays open, it is saved this often (Cloudflare's
/// auto-save guide: a sandbox that never goes idle is saved on a timer).
pub const SAVE_EVERY_MS: i64 = 15 * 60_000;
/// The pause before a failed save is tried again, doubled for each failure
/// in a row before it, up to `SAVE_EVERY_MS`.
pub const SAVE_RETRY_MS: i64 = 60_000;
/// How long a computer stays awake for a sleep whose save keeps failing,
/// by default (`Rules`, the deployment's `computer_unsaved_max_ms`): thirty
/// minutes, Paul's (2026-10-08; docs/computers.md, Lifecycle).
pub const UNSAVED_MAX_MS_DEFAULT: i64 = 30 * 60_000;

/// How long its owner lets Finite diagnose it once they switch it on
/// (`PUT /api/computers/{id}/diagnose`): a day, Paul's (FIN-1108,
/// 2026-12-05). It ends by itself; they may end it sooner.
pub const DIAGNOSE_MS: i64 = 24 * 60 * 60_000;
/// An awake hold (FIN-1198; docs/computers.md, "Awake holds") is asked for
/// at most this long from its ask (FIN-1198's 8 h), and at least a minute:
/// an agent asks again from a turn to keep it longer.
pub const AWAKE_FOR_MAX_MS: i64 = 8 * 60 * 60_000;
pub const AWAKE_FOR_MIN_MS: i64 = 60_000;
/// An awake hold's reason, as its agent wrote it and its owner reads it:
/// one line of at most this many characters.
pub const AWAKE_REASON_MAX_CHARS: usize = 120;
/// Awake holds a start keeps at most: one an agent, and a computer runs at
/// most 16 agents (the cell's `AGENTS_MAX`).
pub const AWAKE_HOLDS_MAX: usize = 16;
/// An awake hold's agent is reminded this long before its end, once a hold
/// (a turn of its own: `Action::Remind`), unless it asked, or asked again,
/// with no more than this left: its turn then knew.
pub const AWAKE_REMIND_MS: i64 = 30 * 60_000;
/// Awake saves that fail in a row before its owner is told (`notices`): one
/// that fails is tried again a minute later, and a blip need not alarm
/// anyone. A sleep's that fails is told at once: the bound runs from it.
pub const UNSAVED_NOTICE_FAILURES: u32 = 2;
/// The words a failure keeps (`Failing::why`), cut at a character.
pub const FAILED_WHY_MAX_BYTES: usize = 300;
/// How long the DO waits for the guest's `held` after it touched the hold.
/// An image that never answers is saved anyway, not held.
pub const HOLD_WAIT_MS: i64 = 20_000;
/// A hold (the touch, the wait, the answer) reports within this, or it is
/// asked again.
pub const HOLD_DEADLINE_MS: i64 = 90_000;
/// A disk's sleep (docs/computers.md, "A disk") holds as long as this, at
/// most, for its disk to ship what it holds before its stop (fpac's
/// unshipped writes, read from `fpac status`): a wake meanwhile cancels the
/// sleep, as during any hold. One that does not drain keeps it awake and
/// tries again, as a failed save's sleep does; once drained, the stop, whose
/// final flush sends what was written since (`fpac::flush_kept`).
pub const DISK_DRAIN_MS: i64 = 45_000;
/// A disk's stop waits this long, at most, for its guest to exit after
/// SIGTERM: its final flush ships what is left, up to FPAC's 4 GiB
/// unshipped budget, about 85 s at the 50 MB/s a Cloudflare container
/// ships (Paul, 2026-11-20: after a burst a sleep may take as long as
/// shipping that takes). One still flushing past it (R2 unreachable: FPAC
/// tries again) keeps its container, its stop looked at again, within the
/// unsaved bound (`fpac::flush_kept`); its guest waits longer still
/// (`fpac::guest_flush_ms`, `FRAGMENT_DISK_FLUSH_MS`).
pub const DISK_EXIT_WAIT_MS: i64 = 150_000;
/// A disk's start waits this long, at most, for its guest's first read of
/// its view, which its boot makes once `/data` is mounted (its open, its
/// pack's head, a replay after a crash): one unheard by then failed, its
/// container destroyed. Our images bound their mount under it
/// (images/hermes/boot: `DISK_MOUNT_MS`).
pub const DISK_ALIVE_MS: i64 = 120_000;
const _: () = assert!(DISK_ALIVE_MS < START_DEADLINE_MS, "a disk's wait for its guest fits a start's deadline");
const _: () = assert!(DISK_DRAIN_MS < HOLD_DEADLINE_MS, "a disk's hold fits a hold's deadline");
const _: () = assert!(DISK_EXIT_WAIT_MS < SLEEP_DEADLINE_MS, "a disk's stop fits a stop's deadline");
/// A save reports within this, or it failed, as one that says so did. The
/// cell's own bounds on a save's steps end it sooner (cell/src/computer.rs,
/// `SAVE_STEPS_MS`: 12 minutes 10 seconds, its backups what a Durable
/// Object's alarm leaves them, so a full disk's save fits): this catches a
/// report its isolate lost.
pub const SAVE_DEADLINE_MS: i64 = 13 * 60_000;
/// How long a hold's markers (`hold_mark`: `hold` and `saving`) stand from
/// their write: the lifetime each carries, which its guest believes from
/// the file's mtime, on its own clock, no longer. The longest the
/// lifecycle holds a guest from one touch: a sleep's hold, save and stop,
/// each to its deadline (an awake save's hold, save and the disk read
/// after it end sooner; a hold asked again touches again; a move onto a
/// disk keeps it up, `HOLD_KEEP`). So a marker whose removal was lost ends
/// on its own, never retried, and none ends while the hold that wrote it
/// is under way (FIN-1176).
pub const MARKED_MS: i64 = HOLD_DEADLINE_MS + SAVE_DEADLINE_MS + SLEEP_DEADLINE_MS;
/// An image believes no marker whose end is further ahead than this, on
/// its own clock (docs/computers.md, "The hold"; images/bridge limits.rs
/// `MARKER_AHEAD_MAX_MS`): a file the platform did not write, or one dated
/// that far ahead (its clock set back after the write).
const MARKED_AHEAD_MAX_MS: i64 = 30 * 60_000;
const _: () = assert!(MARKED_MS + 5 * 60_000 <= MARKED_AHEAD_MAX_MS, "a marker is believed by a guest whose clock was set back minutes after its write");
/// Saves of `/data` kept: a wake restores the newest that restores, and
/// falls back to the one before it (docs/computers.md, "Saves and what a
/// wake restores"). Beside these, the save its running life came up from
/// is kept too, until a start comes up from a newer one: a long life saves
/// every 15 minutes, and its three newest would otherwise all be its own,
/// none a start ever came up from.
pub const SAVES_KEPT: usize = 3;
/// How long a save an operator set aside (`Saves::choose`) is kept past
/// the `SAVES_KEPT` rotation, from when it was set aside: time for its owner
/// to export it, or an operator to choose it again, once its computer starts
/// from an older one. Let go of at the first save or choice after it.
pub const SET_ASIDE_KEPT_MS: i64 = 30 * 24 * 60 * 60_000;
/// Saves set aside kept at most: two operators' choices' worth (each sets
/// aside at most `SAVES_KEPT`, the saves newer than the one chosen). Past
/// it, the oldest set aside are let go of.
pub const SET_ASIDE_MAX: usize = 2 * SAVES_KEPT;
/// Starts owed one after another at most (`Lifecycle::gone`, each due at
/// once): the one after its container went, one past a snapshot that
/// would not start, and one past each kept save that would not restore
/// (`restore_fallbacks`); the next failure is a strike, retried after a
/// pause. Each is made by an alarm of its own (`Lifecycle::start_due`),
/// as a start the container before it held up is (`Event::StartBlocked`):
/// a request that wakes it waits for its own start alone, and answers
/// `starting` while its alarms make the rest.
pub const STARTS_OWED_MAX: u32 = SAVES_KEPT as u32 + 2;
/// A start from a snapshot is up only once its guest has read its own view
/// (`GET /api/computer`, which an image reads as its entrypoint starts:
/// `alive`) within this of the DO's last step of that start: a container
/// Cloudflare restores from a snapshot can come up dead, taking execs for a
/// second and then nothing, its guest never heard from (#362). A healthy
/// guest reads it within 2 s (r4, r6); one whose first tries came before
/// its intercepts were set waits out its backoff, at most 30 s and half
/// again of jitter for our bridge's (`net::Backoff`).
pub const ALIVE_MS: i64 = 45_000;
/// Keepalives closed at most per event for want of a socket
/// (`Lifecycle::keepalives_lost`): each close is an event of its own, and
/// the next event closes the rest.
pub const KEEPALIVES_LOST_MAX: u32 = 16;

const _: () = assert!(RETRY_PAUSE_MS << STARTS_FAILED_MAX < START_DEADLINE_MS, "retries stay within a start's deadline");
const _: () = assert!(SAVE_SETTLE_MS < IDLE_MS, "work that ended is saved before an idle sleep would save it");
const _: () = assert!(TAB_USED_EVERY_MS < IDLE_MS && TAB_USED_EVERY_MS < SAVE_EVERY_MS, "a tab in use is heard well within its hold and its saves");
const _: () = assert!(SAVE_RETRY_MS < SAVE_EVERY_MS && SAVE_EVERY_MS < UNSAVED_MAX_MS_DEFAULT, "a failed save is tried again within its bound");
const _: () = assert!(HOLD_WAIT_MS < HOLD_DEADLINE_MS, "a hold's wait fits its deadline");
const _: () = assert!(STOP_LOOK_MS < SLEEP_DEADLINE_MS, "a stop is looked at before its deadline");
const _: () = assert!(SAVES_KEPT >= 2, "a save to fall back to");
const _: () = assert!(AWAKE_FOR_MIN_MS < IDLE_MS && IDLE_MS < AWAKE_FOR_MAX_MS && AWAKE_FOR_MAX_MS < 24 * 60 * 60_000, "an awake hold outlasts an idle wait, and stays within a day");
const _: () = assert!(AWAKE_FOR_MIN_MS < AWAKE_REMIND_MS && AWAKE_REMIND_MS < AWAKE_FOR_MAX_MS, "a long hold is reminded, a short one is not");
const _: () = assert!(SET_ASIDE_MAX >= SAVES_KEPT, "a choice's newer saves are all set aside");
const _: () = assert!(UNSAVED_NOTICE_FAILURES >= 1, "told after a failure, never before");
const _: () = assert!(ALIVE_MS < START_DEADLINE_MS, "a start's wait for its guest fits its deadline");
const _: () = assert!(WONT_WAKE_RETRY_MS > START_DEADLINE_MS, "a computer that won't wake tries one start at a time");
const _: () = assert!(ALARM_LATE_MS > SAVE_DEADLINE_MS && ALARM_LATE_MS > METER_EVERY_MS, "an alarm held up behind a save, or one meter's wait, is on time");
const _: () = assert!(
    METER_EVERY_MS + ALARM_LATE_MS + HOLD_DEADLINE_MS + SAVE_DEADLINE_MS + SLEEP_DEADLINE_MS < AWAKE_ROW_MAX_MS,
    "the longest row the lifecycle meters (a meter's wait heard late, then a sleep's steps) is charged"
);
