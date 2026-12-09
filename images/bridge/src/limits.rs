//! Every bound the bridge keeps, with its reason (docs/engineering-style.md:
//! "put a limit on everything"). A bound reached is either refused as a
//! value (a message past `QUEUED_PER_CHAT_MAX` gets a `turn.end` saying so)
//! or is a bug the bridge crashes on, as each use says.

/// A WebSocket frame (Relay's, or the platform's) is at most this many
/// bytes. Hermes' Relay keeps its own frames under 1 MiB; the platform's
/// notices are a few hundred bytes.
pub const FRAME_MAX_BYTES: usize = 1024 * 1024;

/// An HTTP answer the bridge reads whole is at most this many bytes, but a
/// page of a channel's records (`PAGE_ANSWER_MAX_BYTES`): nothing else it
/// reads is larger.
pub const ANSWER_MAX_BYTES: usize = 2 * 1024 * 1024;

/// A page of a channel read over HTTP ends at this many bytes of its
/// records' bodies, past its first record, its `more` saying records
/// remain (proto's `CHANNEL_HTTP_PAGE_MAX_BYTES`; xtask's guards hold it
/// so): 1000 records of the platform's 64 KiB most would be 64 MiB.
pub const CHANNEL_PAGE_MAX_BYTES: usize = 4 * 1024 * 1024;
/// A page of records is read whole up to this many bytes: its bodies
/// (`CHANNEL_PAGE_MAX_BYTES`, and the one record of at most 64 KiB that
/// may pass it), and each record's fields beside its body.
pub const PAGE_ANSWER_MAX_BYTES: usize = 6 * 1024 * 1024;

/// The agents one computer runs, at most (`GET /api/computer`). A person has
/// a handful; past this the computer's guest refuses to start rather than
/// thrash.
pub const AGENTS_MAX: usize = 32;

/// The runtimes one bridge runs, at most (`runtime::Runtimes`): one per kind
/// of agent its image carries (Hermes today; Claude Code and Codex in view).
pub const RUNTIMES_MAX: usize = 4;

/// Reads of the chats an agent follows under way at once, across agents:
/// a sweep (a start, a notices socket opened again) reads every one, own
/// `tasks` first, then the newest, this many at a time.
pub const SWEEP_READS_AT_ONCE: usize = 8;

/// First looks at a channel under way at once, across agents: whether its
/// fragment has a chat the agent may post in, and its wake subscription
/// made (a start's every chat, a listing's new ones and those it no longer
/// names, a join's). Apart from `SWEEP_READS_AT_ONCE`, so that looks at
/// many fragments (an agent in hundreds of apps, looked at each listing)
/// never hold up a read of a chat followed.
pub const LOOKS_AT_ONCE: usize = 4;

/// While the platform refuses the notices socket (a release before it: a
/// rolled-back cell), every chat followed is read this often instead
/// (docs/technical-debt-ledger.md).
pub const NOTICES_REFUSED_SWEEP_MS: u64 = 30_000;

/// Turns waiting in one chat for one agent (the one running not counted).
/// Past it a message is answered with a `turn.end` saying so: a person who
/// sends this many while one turn runs is better told than queued.
pub const QUEUED_PER_CHAT_MAX: usize = 16;

/// Turns the bridge holds open across every agent and chat, at most: the
/// state file stays small, and a computer past this is stuck, not busy.
pub const TURNS_OPEN_MAX: usize = 512;

/// A message's text handed to a runtime, at most (a record's body is at most
/// 64 KiB; a message longer than this is cut, marked with `…`).
pub const MESSAGE_TEXT_MAX_BYTES: usize = 32 * 1024;

/// The text of a message a person's message quotes (`reply_to`), handed to
/// a runtime, at most: enough for a reply's list or code whole (Hermes
/// keeps a quote whole, "a preview silently loses later list items"), cut
/// past it.
pub const QUOTE_TEXT_MAX_BYTES: usize = 4096;

/// A room's context (docs/chat-records.md, "A message heard in a room"):
/// what was said there just before a message, as the agent's door sends
/// it. Its newest lines are read, at most this many, each one's text cut
/// to `ROOM_CONTEXT_LINE_MAX_BYTES`: a turn in a room is told them all
/// (note.rs, `place`), within `PLACE_NOTE_MAX_BYTES`.
pub const ROOM_CONTEXT_LINES_MAX: usize = 20;
pub const ROOM_CONTEXT_LINE_MAX_BYTES: usize = 640;
/// A name a door gives (a room's, a speaker's), at most this many
/// characters, on one line.
pub const ROOM_NAME_MAX_CHARS: usize = 60;
/// What a turn in a room is told of it (note.rs, `place`), at most: where
/// it is, whose words they are, and the room's context.
pub const PLACE_NOTE_MAX_BYTES: usize = 20 * 1024;
/// Where it is and whose words they are, at most: the line a queued turn
/// keeps in the state (engine.rs, `Turn::place`; its context it does not).
pub const PLACE_LINE_MAX_BYTES: usize = 1024;

/// A reply's text posted as one record, at most: under the platform's
/// 64 KiB body cap with room for the turn, attachments, and `to`.
pub const REPLY_TEXT_MAX_BYTES: usize = 56 * 1024;

/// A draft's text, at most (the platform caps a draft at 64 KiB).
pub const DRAFT_TEXT_MAX_BYTES: usize = 56 * 1024;

/// Drafts of one turn are sent at most this often; the platform allows a
/// fragment 10 a second, and the next draft carries the whole text anyway.
pub const DRAFT_INTERVAL_MS: u64 = 250;

/// Steps one turn posts, at most; the rest are counted, not posted.
pub const STEPS_PER_TURN_MAX: u32 = 200;

/// Replies one turn posts, at most (a runtime that sends more is looping),
/// its interim ones apart: the model's words before a tool call never
/// spend what its answer and questions may say.
pub const REPLIES_PER_TURN_MAX: u32 = 64;
/// Interim replies (the words before a tool call) one turn posts, at most:
/// one before each step it posts. Past it the words go unposted, its
/// answer still posts.
pub const INTERIM_REPLIES_PER_TURN_MAX: u32 = STEPS_PER_TURN_MAX;

/// Notices one turn posts, at most (each a line of the chat's, quietly);
/// the rest are dropped.
pub const NOTICES_PER_TURN_MAX: u32 = 32;
/// A notice's text, at most.
pub const NOTICE_TEXT_MAX_CHARS: usize = 300;
/// Chats whose last turn the engine keeps for its runtime's notices, at
/// most (one per agent and chat it ran a turn in this life): past it, the
/// one longest unused goes.
pub const NOTICE_CHATS_MAX: usize = AGENTS_MAX * 64;

/// Helpers running in one chat (one agent's there) that its set names, at
/// most (`turn.helpers`); the rest go unrecorded, and their work still
/// holds the computer.
pub const HELPERS_PER_CHAT_MAX: usize = 32;
/// Helpers the bridge's state keeps, at most: every agent's chats at once.
pub const CHILDREN_OPEN_MAX: usize = AGENTS_MAX * HELPERS_PER_CHAT_MAX;
/// A helper's task, at most: one line, cut as a step's arguments are.
pub const CHILD_GOAL_MAX_CHARS: usize = STEP_ARGS_MAX_CHARS;
/// How long a chat's helpers set holds (`turn.helpers`' `until`): a reader
/// shows it until then. While any helper runs it is posted again
/// `HELPERS_RENEW_BEFORE_MS` before it lapses, so a computer that crashed
/// and sleeps shows none at most this long after its last set, and a set
/// whose post was lost misleads no longer than this.
pub const HELPERS_LEASE_MS: u64 = 15 * 60 * 1000;
pub const HELPERS_RENEW_BEFORE_MS: u64 = 5 * 60 * 1000;
const _: () = assert!(HELPERS_RENEW_BEFORE_MS < HELPERS_LEASE_MS, "a set is renewed before it lapses");
// a whole set, each helper's goal at its bound (a char escaped as \uXXXX at
// most), its turn and child ids and start, fits one record's body
const _: () = assert!(HELPERS_PER_CHAT_MAX * (CHILD_GOAL_MAX_CHARS * 6 + 300) < 64 * 1024, "a chat's set is one record");

/// Prompts one turn asks, at most.
pub const PROMPTS_PER_TURN_MAX: usize = 16;

/// Options one prompt offers, at most (a card has room for a few buttons).
pub const PROMPT_OPTIONS_MAX: usize = 8;

/// A prompt's text, at most.
pub const PROMPT_TEXT_MAX_CHARS: usize = 2000;

/// A step's tool name and its arguments, at most (as the in-fragment
/// agent's steps: crates/core/src/work.rs).
pub const STEP_TOOL_MAX_CHARS: usize = 140;
pub const STEP_ARGS_MAX_CHARS: usize = 140;
/// A step's result excerpt, at most. (The model's words before it are a
/// reply of their own, held to a reply's bound.)
pub const STEP_EXCERPT_MAX_CHARS: usize = 300;
/// A step that reaches the relay while the model's words before it still
/// stream waits at most this long for them, so they post first: Hermes'
/// stream consumer ends the draft segment with its `send` as the tool
/// starts, and the tool's progress, polled every 0.3 s, can come just
/// before that `send`. Past it, the step posts, and the words after it.
pub const STEP_HOLD_MS: u64 = 3_000;
/// A turn's events that wait in the relay behind what is not whole yet (a
/// reply's image links being fetched, words still streaming), at most:
/// what Hermes says within those bounds is far fewer; past it they all go,
/// a file still coming then too late for its reply.
pub const QUEUED_EVENTS_MAX: usize = 1024;
/// A failed turn's error, at most.
pub const ERROR_MAX_CHARS: usize = 300;

/// Attachments one message or reply carries, at most: the platform's
/// (`fragment_proto::limits::FILES_PER_MESSAGE`; a copy, held to it by
/// xtask/src/guards.rs until the bridge depends on proto).
pub const ATTACHMENTS_MAX: usize = 8;
/// One attachment's bytes, at most: the platform's blob cap
/// (`fragment_proto::limits::BLOB_MAX_BYTES`; a copy, held to it the same
/// way), not a person's upload's bound, which a computer's never meets.
/// Each streams to disk (transfer.rs), never whole in memory.
pub const ATTACHMENT_MAX_BYTES: u64 = 256 * 1024 * 1024;
/// A file Hermes takes as media, at most: its own cap (its
/// `MEDIA_MAX_BYTES`), which it reads whole into memory. A message's file
/// past it is named to Hermes by its path alone, never hosted for it at
/// `/relay/media` (relay/mod.rs, `start`); a file Hermes sends by URL is
/// fetched, whole, within it (relay/fetch.rs).
pub const HERMES_MEDIA_MAX_BYTES: u64 = 25 * 1024 * 1024;
/// A file's transfer (a blob's download or upload, Hermes' upload to
/// `/relay/media`) that moves no byte this long is cut: a slow transfer
/// that moves runs as long as it takes, a stuck one never holds its lane.
pub const TRANSFER_STALL_MS: u64 = 15_000;
/// Requests one blob's download makes, at most: each after the first
/// resumes where the last was cut (`Range`), signed afresh by the egress
/// (NIP-98's `created_at` is checked as a request starts).
pub const DOWNLOAD_TRIES_MAX: u32 = 8;
/// Each scratch folder's bytes (the message files downloaded for a
/// runtime; Hermes' uploads and fetches), at most: one message's most files
/// whole. Past it, the files used least lately go (scratch.rs): a computer
/// has a 20 GB disk, which has filled before.
pub const SCRATCH_MAX_BYTES: u64 = ATTACHMENTS_MAX as u64 * ATTACHMENT_MAX_BYTES;
/// Files in one scratch folder, at most, the same way (each pass that
/// makes room reads the folder whole).
pub const SCRATCH_FILES_MAX: usize = 1024;

/// A prompt waits this long for its answer unless the runtime says
/// otherwise. An hour: the person may be away from the chat. A card
/// outlives its turn, answerable this long (docs/bridge.md, "A card
/// outlives its turn").
pub const PROMPT_TTL_MS_DEFAULT: u64 = 60 * 60 * 1000;
/// The note a turn after a cut one carries (note.rs), at most: its bytes
/// (its first line says what it is and what to do, so a cut keeps that,
/// and its parts below fit whole unless they are far from ASCII); what the
/// cut turn was asked, each step's tool and arguments, each card's text and
/// each reply it had said, in characters; and the steps, cards and replies
/// it names (the rest of the steps are counted). A late card answer's turn
/// is told its card's turn's request at more length (note.rs, `late`): the
/// answer is to it.
pub const NOTE_MAX_BYTES: usize = 4096;

/// A message handed to its agent at least this long after it was said is
/// told its age (note.rs, `age`; Paul, 2026-10-31, FIN-236): five times a
/// pre-wake's hold (`fragment_core::computer::PREWAKE_MS`, the platform's
/// own allowance for a wake), past what an ordinary hand-off takes (a
/// claim, a cold wake and its restore, a message behind a typical turn),
/// so the line marks a message that waited through an outage, a long
/// restart or a backlog, and is not noise the agent learns to skip.
pub const MESSAGE_AGE_TOLD_MS: u64 = 5 * 60_000;
/// That line, at most (its longest, a continuation's in days, is under 150).
pub const AGE_NOTE_MAX_BYTES: usize = 256;
/// The line telling an agent its computer's disk is filling (note.rs,
/// `disk`), at most.
pub const DISK_NOTE_MAX_BYTES: usize = 400;
pub const NOTE_ASKED_MAX_CHARS: usize = 300;
pub const NOTE_LATE_ASKED_MAX_CHARS: usize = 1500;
pub const NOTE_TOOL_MAX_CHARS: usize = 40;
pub const NOTE_ARGS_MAX_CHARS: usize = 80;
pub const NOTE_CARD_MAX_CHARS: usize = 200;
pub const NOTE_REPLY_MAX_CHARS: usize = 200;
pub const NOTE_STEPS_MAX: usize = 8;
pub const NOTE_CARDS_MAX: usize = 3;
pub const NOTE_REPLIES_MAX: usize = 2;
/// A chat continued from its owner's Session Archive (docs/chat-records.md,
/// "History"): its agent's first turn there is told what was said, at most
/// this (the record's summary and newest messages, the oldest dropped first
/// past it), and its `history` record is looked for among the chat's first
/// this many records (the shell posts it first).
pub const HISTORY_NOTE_MAX_BYTES: usize = 24 * 1024;
pub const HISTORY_SCAN_RECORDS: u32 = 8;
/// A runtime that forgot a chat (a rollback or a loss of `/data`: note.rs,
/// `recap`) is told the chat in the same bound as a continued one
/// (`HISTORY_NOTE_MAX_BYTES`, the oldest dropped first past it): each
/// message on a line of at most this, its sayer's name at most this many
/// characters (a file's too).
pub const RECAP_MESSAGE_MAX_BYTES: usize = HISTORY_NOTE_MAX_BYTES / 4;
pub const RECAP_NAME_MAX_CHARS: usize = 60;
/// Its read of the chat goes back in pages of this many records, at most
/// this many: a chat's long messages fill a page of 100 past one answer
/// (`ANSWER_MAX_BYTES`), and a page of these is one answer even when every
/// record is a long reply, escaped twice over (or a record at the
/// platform's own most, proto's `RECORD_BODY_MAX_BYTES`). The names of
/// whoever else said them are read in this long, or told as `Someone`.
pub const RECAP_PAGE_RECORDS: u32 = 16;
pub const RECAP_SCAN_RECORDS: usize = 192;
pub const NAMES_READ_MS_MAX: u64 = 1_500;
/// The last of a note's time (`NOTE_READ_MS_MAX`) that the names never
/// take: the recap is told with what it has (each name it lacks
/// `Someone`), never dropped for a name.
pub const RECAP_SPARE_MS: u64 = 1_000;
/// The journal a note or a late card's answer reads, at most: pages of
/// this many records, back from the turn's claim on `work` (to the agent's
/// turn before it, or to the card) and back from the chat's tail (to that
/// turn's start, for its replies), at most `NOTE_SCAN_RECORDS_MAX` records
/// each. A turn before it further back than that is told nothing; a card
/// further back is closed `history_unavailable`.
pub const NOTE_PAGE_RECORDS: u32 = 100;
pub const NOTE_SCAN_RECORDS_MAX: usize = 1000;
/// One read's bounds in all (history.rs): its calls, its bodies' bytes and
/// its records: both channels' scans, the channel list and a cause in
/// another channel.
pub const HISTORY_PAGES_MAX: usize = 24;
pub const HISTORY_BYTES_MAX: usize = 8 * 1024 * 1024;
pub const HISTORY_RECORDS_MAX: usize = 2000;
/// A note's reads are given this long in all: a turn waits for its note
/// at most this, and past it is handed without one.
pub const NOTE_READ_MS_MAX: u64 = 5_000;
/// A late card answer's read is given this long at a time, its chat's
/// follower held meanwhile; past it, or a call failed (`HTTP_TIMEOUT_MS`
/// among them), the follower reads again from its cursor after a wait
/// (`Unavailable::Read`): a slow or deploying platform delays the card,
/// never closes it.
pub const CARD_READ_MS_MAX: u64 = 30_000;

/// A runtime's own prompt lifetime is honored within these bounds.
pub const PROMPT_TTL_MS_MIN: u64 = 10 * 1000;
pub const PROMPT_TTL_MS_MAX: u64 = 24 * 60 * 60 * 1000;

/// A running turn that hears nothing from its runtime this long is ended as
/// an error. Hermes' own liveness watchdog fires at 10 minutes.
pub const TURN_IDLE_MS_MAX: u64 = 15 * 60 * 1000;

/// A message an agent writes to another agent (`to`) is answered only this
/// many hops deep, so two agents handing off to each other stop. The bridge
/// that answers counts the hops itself (engine.rs, `hop_of`): never fewer
/// than the record claims, and for an agent of its own computer from the
/// turn that agent is in, so a post made outside the bridge (the CLI, the
/// API) resets nothing.
pub const HOPS_MAX: u32 = 3;

/// What an asked agent's turn said that its answer carries back to the
/// asking agent (its replies but interim ones), at most; past it, cut. The
/// replies themselves stay whole in the chat it was asked in.
pub const ANSWER_TEXT_MAX_BYTES: usize = 16 * 1024;
/// The question an answer names, at most, so the asking agent knows which
/// of its asks it answers.
pub const ANSWER_ASKED_MAX_BYTES: usize = 300;
/// The answering agent's name an answer carries, at most (its title may
/// be 120 characters, 480 bytes): cut as it is written, so its reader,
/// which takes none longer, takes every answer.
pub const ANSWER_NAME_MAX_BYTES: usize = 200;

/// Turns agents start of each other in one chat (a record an agent posts
/// whose `to` names an agent), at most this many in `AGENT_TURNS_WINDOW_MS`
/// by the causing records' own times (the platform's clock, so every life
/// counts alike). Past it the turn is refused, and its end says why in the
/// chat. A backstop under `HOPS_MAX`: a hand-off fanned out to several
/// agents multiplies at each hop, and an agent of another computer is held
/// only by the hop it claims. A person's message is never counted.
pub const AGENT_TURNS_PER_CHAT_MAX: usize = 20;
pub const AGENT_TURNS_WINDOW_MS: i64 = 5 * 60 * 1000;
/// Chats whose agent turns are counted at once, at most (the state keeps
/// them; past it the chat counted least lately is let go).
pub const AGENT_TURN_CHATS_MAX: usize = 256;

/// A turn of this computer's that ended is remembered this long, at most
/// this many at once (never written to `/data`): its agent's reply, read
/// after the turn was let go, is one hop past it. One read later than that
/// (a follower that was down, a restart) counts as said outside any turn.
pub const ENDED_HOPS_MS: u64 = 5 * 60 * 1000;
pub const ENDED_HOPS_MAX: usize = 256;

/// Reconnects wait a jittered backoff (lesson 5): from this, doubling, up to
/// the max, each wait a uniform 0.5–1.5 of it.
pub const RECONNECT_MS_MIN: u64 = 1_000;
pub const RECONNECT_MS_MAX: u64 = 30_000;

/// An HTTP call to the fragment API is given this long.
pub const HTTP_TIMEOUT_MS: u64 = 15_000;
/// A file Hermes sends by URL is fetched within this long, its redirects
/// included (Hermes waits 30 s for an op's answer), following at most this
/// many redirects (runtime/relay/fetch.rs).
pub const MEDIA_FETCH_MS: u64 = 20_000;
pub const MEDIA_REDIRECTS_MAX: usize = 3;
/// The bridge looks at the platform's hold this often, to answer it (the
/// platform waits 20 s for the answer: docs/computers.md).
pub const HOLD_POLL_MS: u64 = 100;
/// The platform's markers (`BRIDGE_HOLD` and `BRIDGE_SAVING`, marker.rs)
/// hold how long they hold from their write, 20.5 minutes
/// (docs/computers.md, "The hold"). One whose end is further ahead than
/// this, on this clock, is no hold's: a file it did not write, or one
/// dated that far ahead (a clock set back after its write).
/// A marker is a line of digits: at most this long.
pub const MARKER_AHEAD_MAX_MS: u64 = 30 * 60 * 1000;
pub const MARKER_MAX_BYTES: usize = 32;
/// A platform from before the lifetime was written only touches `saving`
/// (FIN-1134's `touch`), so one with none is believed this long from its
/// mtime: that platform's save's bound (the debt ledger).
pub const SAVING_MARKER_MAX_AGE_MS: u64 = 15 * 60 * 1000;
/// An answer to the hold (what the save may leave out) is at most this
/// long: the platform reads it whole, and refuses a longer one.
pub const HELD_ANSWER_MAX_BYTES: usize = 2048;
/// Patterns an answer names at most, each at most this long.
pub const HELD_PATTERNS_MAX: usize = 16;
pub const HELD_PATTERN_MAX_BYTES: usize = 128;
/// A WebSocket's connect and its first frame are given this long.
pub const WS_OPEN_TIMEOUT_MS: u64 = 10_000;
/// The keepalive and the notices socket ping this often
/// (`BRIDGE_KEEPALIVE_PING_MS`), and are opened again after twice that with
/// nothing heard. A deploy can cut the platform's side of one with no close
/// reaching the bridge (#557): the platform then counts a keepalive closed,
/// and its computer would sleep under the turn that holds it; and a
/// notices socket would hear nothing.
pub const KEEPALIVE_PING_MS: u64 = 15_000;
/// Work left running (load.rs) holds the computer at most this long after
/// its agents' work last did: what a forgotten loop costs, at most.
pub const LEFT_RUNNING_HOLD_MS: u64 = 2 * 60 * 60 * 1000;
/// A card only this life can take (a sign-in's code) holds the computer
/// at most this long while open, or to its expiry if sooner: a person
/// signs in within minutes.
pub const COMPUTER_CARD_HOLD_MS: u64 = 10 * 60 * 1000;
/// The counters are read every slice; the computer works while one of its
/// last `LOAD_SLICES` was over a floor (a pause in the work holds on).
pub const LOAD_SLICE_MS: u64 = 20_000;
pub const LOAD_SLICES: usize = 6;
/// The floors: CPU in thousandths of a core, network both ways. Measured
/// in the Hermes image (#1349): idle at most 29 and 1,700 B/s; a busy loop
/// about 1,000; a 200 KB/s download only 7–11 of CPU.
pub const LOAD_CPU_FLOOR_PERMILLE: u64 = 50;
pub const LOAD_NET_FLOOR_BYTES_PER_S: u64 = 50_000;

/// A post the platform did not take is tried this many times, waiting a
/// jittered backoff between (ids make every retry the same record).
pub const POST_TRIES_MAX: u32 = 10;

/// Post ids one ask of a chat's `held` names, at most: the platform's
/// `fragment_proto::limits::HELD_IDS_MAX` (xtask's guards hold it so).
pub const HELD_IDS_MAX: usize = 256;

/// One read of a chat takes at most this many pages (1000 records each),
/// then reads again.
pub const CATCHUP_PAGES_MAX: u32 = 20;
/// A page of records asked for (the platform's own page size).
pub const CATCHUP_PAGE_RECORDS: u32 = 1000;

/// How long a chat's members (the lead, the agents in it) and its writers'
/// names are reused before they are read again (sooner when one of the
/// computer's agents joins it).
pub const VIEW_TTL_MS: u64 = 30_000;

/// A `tasks` record (a routine firing) older than this when first read is
/// history: a routine missed while the computer could not wake is skipped,
/// as cron skips a missed run.
pub const TASKS_BACKLOG_MS: u64 = 60 * 60 * 1000;

/// A routine whose home is its agent's SimpleX chat, named and not made yet
/// (api.rs, `home_chat`), waits for it at most this long after it fired,
/// then runs in the agent's own chat. Its making is tried every 30 s
/// (simplex/run.rs, `CHAT_LOOK_MS`), and at once as a computer starts.
pub const HOME_CHAT_WAIT_MS: u64 = 10 * 60 * 1000;
const _: () = assert!(HOME_CHAT_WAIT_MS < TASKS_BACKLOG_MS);

/// The chats whose members a routine's home reads, at most, to find the
/// chat bound as its agent's SimpleX door (api.rs, `door_candidates`): one
/// read each, those labelled as its SimpleX chat first, so one is the
/// usual; as a routine fires, at most every 15 minutes a schedule.
pub const HOME_DOORS_MAX: usize = 8;

/// `GET /api/computer` is read again this often while awake, so an agent
/// assigned to the computer meanwhile is followed within it
/// (`BRIDGE_COMPUTER_EVERY_MS`: the stub image's is shorter, for the
/// platform's lanes that wait on a read; images/stub/Dockerfile).
pub const COMPUTER_EVERY_MS: u64 = 60 * 1000;

/// The agent's fragments are listed again this often while awake, for a
/// chat never seen (a new one is announced on its `tasks` channel, which is
/// immediate), one it left (read once more, its agent found gone) and one
/// that gained a chat it may post in. A listing that failed is asked again
/// on the reconnect backoff, never left to this (`BRIDGE_LIST_EVERY_MS`).
pub const DISCOVER_EVERY_MS: u64 = 5 * 60 * 1000;

/// SIGTERM means stop now (docs/computers.md): the bridge is gone within
/// this, under the platform's 5 s.
pub const SHUTDOWN_MS_MAX: u64 = 3_000;

/// The state file is at most this many bytes (cursors and open turns only),
/// and so is its log (store.rs).
pub const STATE_FILE_MAX_BYTES: usize = 4 * 1024 * 1024;

/// The state's log may hold at least this many bytes before the state is
/// written whole again, or the snapshot's size if more (store.rs, `room`):
/// thousands of steps of a few hundred bytes each, between compactions of
/// a state of a few KiB.
pub const STATE_LOG_FLOOR_BYTES: usize = 1024 * 1024;

/// The engine's inbox holds at most this many inputs; a reader waits for
/// room (back pressure, never a drop). So does what follows the chats
/// (driver.rs, `Router`).
pub const INBOX_MAX: usize = 1024;

/// Effects queued for one fragment, at most; past it the producer waits.
pub const LANE_MAX: usize = 4096;

// Design checks that run before the program does.
const _: () = assert!(REPLY_TEXT_MAX_BYTES < 64 * 1024);
const _: () = assert!(DRAFT_TEXT_MAX_BYTES <= 64 * 1024);
const _: () = assert!(MESSAGE_TEXT_MAX_BYTES <= REPLY_TEXT_MAX_BYTES);
const _: () = assert!(RECONNECT_MS_MIN < RECONNECT_MS_MAX);
const _: () = assert!(PROMPT_TTL_MS_MIN <= PROMPT_TTL_MS_DEFAULT && PROMPT_TTL_MS_DEFAULT <= PROMPT_TTL_MS_MAX);
const _: () = assert!(SHUTDOWN_MS_MAX < 5_000, "the platform kills the guest 5 s after SIGTERM");
const _: () = assert!(QUEUED_PER_CHAT_MAX < TURNS_OPEN_MAX);
const _: () = assert!(STATE_LOG_FLOOR_BYTES < STATE_FILE_MAX_BYTES, "a small state's log has room before its bound");
const _: () = assert!(NOTICES_REFUSED_SWEEP_MS >= RECONNECT_MS_MAX, "a refused socket is asked again no sooner than a failed one");
const _: () = assert!(PAGE_ANSWER_MAX_BYTES >= CHANNEL_PAGE_MAX_BYTES + 64 * 1024 + CATCHUP_PAGE_RECORDS as usize * 1024, "a page whole: its bodies, one past their bound, and 1 KiB of fields a record");
const _: () = assert!(CARD_READ_MS_MAX > HTTP_TIMEOUT_MS, "one hung call fits a card's read");
const _: () = assert!(2 * KEEPALIVE_PING_MS < 60_000, "a cut keepalive is opened again well within the platform's idle hold (20 minutes)");
const _: () = assert!(NOTE_MAX_BYTES < MESSAGE_TEXT_MAX_BYTES, "a note is small beside the message it comes with");
const _: () = assert!(DISK_NOTE_MAX_BYTES + AGE_NOTE_MAX_BYTES + NOTE_MAX_BYTES + HISTORY_NOTE_MAX_BYTES + 6 <= MESSAGE_TEXT_MAX_BYTES, "a turn's notes together (its disk, its age, a cut turn's or a card's, a chat's history or a recap) are told in no more than a message holds");
const _: () = assert!(RECAP_MESSAGE_MAX_BYTES + 1024 < HISTORY_NOTE_MAX_BYTES, "a recap's newest line fits beside its head and where the rest is (under 1 KiB: note.rs, `recap`)");
const _: () = assert!(RECAP_PAGE_RECORDS as usize * (2 * REPLY_TEXT_MAX_BYTES + 1024) < ANSWER_MAX_BYTES, "a page of the longest replies is one answer");
const _: () = assert!(RECAP_PAGE_RECORDS <= NOTE_PAGE_RECORDS && RECAP_PAGE_RECORDS as usize <= RECAP_SCAN_RECORDS && RECAP_SCAN_RECORDS + NOTE_SCAN_RECORDS_MAX <= HISTORY_RECORDS_MAX);
const _: () = assert!(RECAP_SCAN_RECORDS.div_ceil(RECAP_PAGE_RECORDS as usize) + NOTE_SCAN_RECORDS_MAX / (NOTE_PAGE_RECORDS as usize) < HISTORY_PAGES_MAX, "a recap's reads (the chat, `work`, and the channel list's one page) are one budget");
const _: () = assert!(NAMES_READ_MS_MAX < NOTE_READ_MS_MAX && RECAP_SPARE_MS < NOTE_READ_MS_MAX, "names are a note's detail");
const _: () = assert!(HISTORY_NOTE_MAX_BYTES <= MESSAGE_TEXT_MAX_BYTES, "a chat's history is told in no more than a message holds");
// a line: "> ", its name (at most 4 bytes a character, and a mark of
// 11: note.rs `sayer`), ": ", its text, a newline; and its header
const _: () = assert!(ROOM_CONTEXT_LINES_MAX * (ROOM_CONTEXT_LINE_MAX_BYTES + 4 * ROOM_NAME_MAX_CHARS + 20) + 1024 <= PLACE_NOTE_MAX_BYTES, "a room's context is told whole");
const _: () = assert!(2 * 4 * ROOM_NAME_MAX_CHARS + 4 * 32 + 160 <= PLACE_LINE_MAX_BYTES, "a room's line holds both names and a door's at their bound");
const _: () = assert!(TURNS_OPEN_MAX * PLACE_LINE_MAX_BYTES <= STATE_FILE_MAX_BYTES / 8, "every open turn's room line is a small part of the state");
const _: () = assert!(PLACE_NOTE_MAX_BYTES <= HISTORY_NOTE_MAX_BYTES, "a turn in a room is told its room in place of a chat's history or recap (driver.rs, `note_for`)");
const _: () = assert!(NOTE_PAGE_RECORDS as usize <= NOTE_SCAN_RECORDS_MAX && NOTE_PAGE_RECORDS <= CATCHUP_PAGE_RECORDS);
const _: () = assert!(2 * NOTE_SCAN_RECORDS_MAX <= HISTORY_RECORDS_MAX && 2 * NOTE_SCAN_RECORDS_MAX / NOTE_PAGE_RECORDS as usize + 2 <= HISTORY_PAGES_MAX, "a read's bounds hold both scans");
const _: () = assert!(HOPS_MAX >= 1, "an agent's record is one hop at least");
const _: () = assert!(ANSWER_TEXT_MAX_BYTES + ANSWER_ASKED_MAX_BYTES + 1024 < MESSAGE_TEXT_MAX_BYTES, "an answer, its question and its framing are a turn's message whole");
const _: () = assert!(2 * (ANSWER_TEXT_MAX_BYTES + ANSWER_ASKED_MAX_BYTES + ANSWER_NAME_MAX_BYTES + 1024) < 64 * 1024, "an answer's body, escaped (no control characters: at most twice its bytes), is a post the platform takes");
const _: () = assert!(AGENT_TURNS_PER_CHAT_MAX > HOPS_MAX as usize, "the budget is a backstop, past one chain of hand-offs");
const _: () = assert!(AGENT_TURNS_WINDOW_MS > 0 && ENDED_HOPS_MS > 0);
const _: () = assert!(MEDIA_FETCH_MS < 30_000, "Hermes waits 30 s for an op's answer, a fetched file's included");
const _: () = assert!(HERMES_MEDIA_MAX_BYTES < ATTACHMENT_MAX_BYTES && ATTACHMENT_MAX_BYTES <= SCRATCH_MAX_BYTES, "a file past Hermes' cap still fits, and so does the largest file in scratch");
const _: () = assert!(DOWNLOAD_TRIES_MAX >= 2, "a cut download resumes");
