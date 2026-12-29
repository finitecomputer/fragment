//! The wire contract between the fragment cell, the CLI, and the e2e.
//!
//! Every request body, response body, error code, and limit that crosses
//! the HTTP boundary is defined here once. The cell compiles this crate to
//! wasm32, so it holds data and pure functions only.

use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use serde_json::Value;

/// Limits every side enforces the same way (docs/MODEL.md, Limits).
pub mod limits {
    /// A fragment's name: one DNS label (decision 47), its label and a
    /// suffix (`NAME_SUFFIX_BYTES`) after a `--`.
    pub const NAME_MAX_BYTES: usize = 63;
    /// A label: the part of a name its maker gives it (an agent's name),
    /// `^[a-z0-9]([a-z0-9-]*[a-z0-9])?$` with no `--`, room left in a
    /// name for its suffix.
    pub const LABEL_MAX_BYTES: usize = NAME_MAX_BYTES - 2 - NAME_SUFFIX_BYTES;
    /// A name's suffix, of `NAME_SUFFIX_ALPHABET`: 2^20 names a label.
    pub const NAME_SUFFIX_BYTES: usize = 4;
    /// A fragment's host label, its name and a branch deployment's mark
    /// (`--<branch>`), is one DNS label: a create whose host label would be
    /// longer is refused, never cut (`label_room`).
    pub const HOST_LABEL_MAX_BYTES: usize = 63;
    /// A branch deployment's name (`valid_branch`): its fragments' and
    /// computers' host labels end in its mark, `--<branch>`.
    pub const BRANCH_MAX_BYTES: usize = 16;
    /// The room every deployment leaves for a label: the room under the
    /// longest branch's mark. A label this long fits any deployment's
    /// hosts.
    pub const LABEL_ROOM_MIN_BYTES: usize = LABEL_MAX_BYTES - "--".len() - BRANCH_MAX_BYTES;
    /// A profile picture (PNG, JPEG, WebP, or GIF).
    pub const PICTURE_MAX_BYTES: usize = 256 * 1024;
    /// An operation id: `^[A-Za-z0-9._:-]{1,128}$`.
    pub const OP_ID_MAX_BYTES: usize = 128;
    /// An operation name: `^[a-z][a-z0-9_]{0,63}$`.
    pub const OP_NAME_MAX_BYTES: usize = 64;
    /// Operation input is a request, not an upload.
    pub const INPUT_MAX_BYTES: usize = 256 * 1024;
    /// Operation results must fit a Workflows step result.
    pub const RESULT_MAX_BYTES: usize = 1024 * 1024;
    /// The app's source (`app.mjs` at the live pin).
    pub const SOURCE_MAX_BYTES: usize = 1024 * 1024;
    /// `fragment.json` at a pin.
    pub const MANIFEST_MAX_BYTES: usize = 256 * 1024;
    /// Declared operations per fragment.
    pub const OPERATIONS_MAX: usize = 256;
    /// An operation's `description`, in characters: what an agent reads to
    /// choose the operation (an MCP tool's description), a sentence or a
    /// paragraph, never a manual (`MANIFEST_MAX_BYTES` bounds them all
    /// together).
    pub const OP_DESCRIPTION_MAX_CHARS: usize = 1024;
    /// A fragment's title (an agent's name), in characters: given at its
    /// create, or set through its face (`PUT /api/f/{name}/face`).
    pub const TITLE_MAX_CHARS: usize = 120;
    /// An agent's role ("chief of staff"), in characters, set through its
    /// face: a tag beside its name, so a few words.
    pub const ROLE_MAX_CHARS: usize = 48;
    /// CPU per call into author code: the runtime's guard against a
    /// runaway call, each call's own (measured on a preview, 2026-11-01:
    /// e2e `capability-cost`). An app's subrequests have no limit of the
    /// platform's: the facet has no network, so they are its capability
    /// calls alone (docs/technical-debt-ledger.md, "An app facet's
    /// subrequests are the account's, for the facet's life").
    pub const APP_CPU_MS: u32 = 30_000;
    /// A NIP-98 event's `created_at` may differ from the cell's clock by this much.
    pub const AUTH_WINDOW_S: i64 = 60;
    /// Request bodies the router reads (to hash for NIP-98).
    pub const BODY_MAX_BYTES: usize = 2 * 1024 * 1024;
    /// A secret's value.
    pub const SECRET_MAX_BYTES: usize = 64 * 1024;
    /// The app facet's database (docs/MODEL.md): a mutation that leaves it
    /// larger rolls back (the platform checks).
    pub const APP_DB_MAX_BYTES: u64 = 16 * 1024 * 1024;
    /// Secrets per fragment.
    pub const SECRETS_MAX: usize = 100;
    /// Per-target cross-fragment call grants (`job.invoke`) per fragment.
    pub const CALL_GRANTS_MAX: usize = 32;
    /// Hosts one secret may go to (`fragment_core::secrets::may_fill`).
    pub const SECRET_HOSTS_MAX: usize = 8;
    /// A host a secret names: a DNS name's most.
    pub const SECRET_HOST_MAX_BYTES: usize = 253;
    /// Members per fragment.
    pub const MEMBERS_MAX: usize = 1000;
    /// Invites waiting per fragment.
    pub const INVITES_MAX: usize = 100;
    /// How long an invite waits on its email (decision 48).
    pub const INVITE_TTL_S: i64 = 30 * 24 * 3600;
    /// Invites one person may have mailed in a day (decision 48).
    pub const INVITE_MAILS_DAILY_MAX: u32 = 50;
    /// Invites waiting on one email, across the fleet's fragments.
    pub const INVITES_PER_EMAIL_MAX: usize = 100;
    /// How long a request for access to a fragment waits on its owner
    /// (FIN-502): as long as an invite waits on its person.
    pub const ACCESS_ASK_TTL_S: i64 = INVITE_TTL_S;
    /// How long after its owner dismissed it a request asked again tells
    /// them nothing (no notice, no mail).
    pub const ACCESS_ASK_QUIET_S: i64 = 7 * 24 * 3600;
    /// Requests for access one person may make in a day, across fragments.
    pub const ACCESS_ASKS_DAILY_MAX: u32 = 20;
    /// Requests waiting on one fragment's owner (dismissed ones counted
    /// while they keep a request asked again quiet).
    pub const ACCESS_ASKS_PER_FRAGMENT_MAX: usize = 50;
    /// Mails about requests one owner is sent in a day; past it, the
    /// request is their notice alone.
    pub const ACCESS_ASK_MAILS_DAILY_MAX: u32 = 20;
    /// Requests an owner's notices show, the newest first.
    pub const ACCESS_ASKS_NOTICED_MAX: usize = 20;
    /// Moves waiting on one new owner (a person, or an org's admins), across
    /// the fleet's fragments (FIN-222): past it, an offer waits on someone
    /// else's answer first.
    pub const MOVES_WAITING_MAX: usize = 50;
    /// A storage token's lifetime.
    pub const STORAGE_TOKEN_TTL_S: i64 = 900;
    /// A file path in the repo.
    pub const PATH_MAX_BYTES: usize = 300;
    /// Events per page of `GET events`.
    pub const EVENTS_PAGE: usize = 500;
    /// Records `events` and `ops` each keep (the oldest go first).
    pub const AUDIT_KEPT: i64 = 10_000;
    /// Records a channel people may post to keeps (a `post` role in
    /// fragment.json; the oldest go first, whoever appended them): at the
    /// public call limits a public chat would otherwise grow ~38 MB a
    /// minute, for good (FIN-415: about 150 MB a channel at a chat's
    /// typical 1.5 KB a record).
    pub const POSTED_KEPT: i64 = 100_000;
    /// Records one call of the `records` test lever fills (cell
    /// channels.rs `fill_records`): an e2e fixture's thousands in a few
    /// calls, each within a request's body.
    pub const RECORDS_FILL_MAX: usize = 1_000;
    /// Bytes of record bodies such a channel keeps, whichever bound comes
    /// first: a safety bound, not the policy (that is `POSTED_KEPT`).
    /// `POSTED_KEPT` records of `RECORD_BODY_MAX_BYTES` would be 6.1 GiB a
    /// channel, 12.2 GiB a chat, past a Durable Object's 10 GB of SQLite.
    /// At most the bodies the old 10,000-record cap allowed (625 MiB): a
    /// chat's two channels hold at most 1 GiB of bodies, far under the
    /// object's limit with their rows' and indexes' overhead. (Its files,
    /// blobs and transcript are not bounded by it: an export's
    /// `FRAGMENT_MAX_BYTES` is no promise that every chat fits.)
    pub const POSTED_BYTES_MAX: i64 = 512 * 1024 * 1024;
    /// `public`-role calls per minute by one principal that is not a member.
    pub const PUBLIC_CALLS_PER_MIN: u32 = 60;
    /// `public`-role calls per minute into one fragment by non-members.
    pub const PUBLIC_CALLS_PER_MIN_FRAGMENT: u32 = 600;
    /// A channel record's body.
    pub const RECORD_BODY_MAX_BYTES: usize = 64 * 1024;
    /// How long a mandate holds from its asker's record's writing
    /// (fragment_core::mandate): a day, a turn's whole life however long
    /// it works, and old words start nothing new.
    pub const MANDATE_LIFE_MS: i64 = 24 * 60 * 60 * 1000;
    /// A mandate's text, at most: its names are each bounded, so one the
    /// platform makes is about half this.
    pub const MANDATE_MAX_BYTES: usize = 1024;
    /// How long a card the platform asks on stays answerable (docs/api.md,
    /// "One ask"): a mandate's day, as its asker's request lasts.
    pub const ASK_LIFE_MS: i64 = MANDATE_LIFE_MS;
    /// The platform's cards open in one chat at once: past it an agent's
    /// next ask there is refused (429) until one is answered or runs out.
    pub const ASKS_OPEN_MAX: u64 = 8;
    /// Open turns an agent fragment holds as its places open them (cell
    /// runs_on.rs `turn_opened`): past it a turn is refused, and its ask
    /// waits.
    pub const TURNS_HELD_MAX: i64 = 64;
    /// How long an agent fragment holds a turn its place never said ended
    /// (the agent never ended it there): its mandate's day and as long
    /// again, then it is forgotten.
    pub const TURN_HELD_MS: i64 = 2 * MANDATE_LIFE_MS;
    /// How long an ask holds its agent before the agent claims it (Paul,
    /// 2026-11-27: ten minutes, FIN-825): past it the ask lets go, whatever
    /// its bridge did with the words, and the agent's claim of it, later,
    /// opens it again.
    pub const ASK_UNCLAIMED_MS: i64 = 10 * 60 * 1000;
    /// How long a turn holds from its ask, at the least, however soon its
    /// agent says it ended (cell `opened.rs`): an agent that ends someone
    /// else's turn early is held to it that long. None for now; its length
    /// is Paul's to choose.
    pub const TURN_HOLD_MS: i64 = 0;
    /// Records per page of a channel read.
    pub const CHANNEL_PAGE: usize = 1000;
    /// Post ids one `channels.held` ask names, at most (the bridge's
    /// copy, `HELD_IDS_MAX`, held to it by xtask's guards).
    pub const HELD_IDS_MAX: usize = 256;
    /// A page of a channel on the live socket also ends at about this many
    /// bytes of record frames (a record is at most `RECORD_BODY_MAX_BYTES`).
    pub const CHANNEL_PAGE_MAX_BYTES: usize = 1024 * 1024;
    /// A page of a channel over HTTP also ends at this many bytes of record
    /// bodies (at least one record a page): `CHANNEL_PAGE` records of
    /// `RECORD_BODY_MAX_BYTES` would be 64 MiB. Its `more` says whether
    /// records remain, so a page cut short is not read as the last.
    pub const CHANNEL_HTTP_PAGE_MAX_BYTES: usize = 4 * 1024 * 1024;
    /// Effects one mutation may have, of every kind together: the records
    /// it publishes, the files it writes, and its pushes.
    pub const EFFECTS_MAX: usize = 64;
    /// App channels per fragment.
    pub const CHANNELS_MAX: usize = 32;
    /// How long `events` and `ops` records are kept.
    pub const AUDIT_RETENTION_MS: i64 = 90 * 24 * 3600 * 1000;
    /// A socket's presence data.
    pub const PRESENCE_MAX_BYTES: usize = 4 * 1024;
    /// Presence changes one live socket may make a second, after a burst
    /// of `PRESENCE_BURST`: faster ones are dropped.
    pub const PRESENCE_PER_S: i64 = 10;
    pub const PRESENCE_BURST: i64 = 10;
    /// Live sockets one fragment holds open at once: each presence change
    /// and each mutation's change signal goes to all of them.
    pub const LIVE_SOCKETS_MAX: usize = 1000;
    /// Queries one principal may run over its live sockets between two
    /// changes to the fragment (a page's live views re-run after changes),
    /// and at once: its sockets share them, so reconnecting refills none.
    pub const LIVE_QUERIES_MAX: u32 = 16;
    /// Live sockets one principal holds open on a fragment at once (a
    /// person's tabs), so no one client takes every socket a fragment has.
    pub const LIVE_SOCKETS_PER_PRINCIPAL: usize = 8;
    /// How long a signed-in socket acts as who it connected as before the
    /// fragment asks the registry again, at the socket's next frame: a
    /// sign-out, an ended session, or a revoked key holds within this.
    pub const LIVE_IDENTITY_MS: i64 = 60_000;
    /// Sockets watching one person's list at once (`GET
    /// /api/fragments/watch`: their shell's tabs, and any CLI), each told
    /// of every change to it; past this one more is refused (429).
    pub const LIST_WATCHERS_MAX: usize = 16;
    /// A fragment's agents its row in a person's list names, the first
    /// added first (a page that needs every one reads its members).
    pub const LISTED_AGENTS_MAX: usize = 16;
    /// A chat's preview in a person's list: its newest message's first line.
    pub const LISTED_PREVIEW_MAX_BYTES: usize = 160;
    /// A chat's unread messages its row counts, at most: past it the count
    /// stops (the shell shows this many as "99+").
    pub const LISTED_UNREAD_MAX: u32 = 100;
    /// A channel's `listed` (`ListedDecl`): the kinds of record it lists,
    /// at most (`valid_listed_kind`).
    pub const LISTED_KINDS_MAX: usize = 8;
    /// The body's fields a listed record carries to a list, at most
    /// (`valid_listed_field`).
    pub const LISTED_FIELDS_MAX: usize = 4;
    /// A listed field's value: a longer string is cut to this many
    /// characters (an npub is 63).
    pub const LISTED_VALUE_MAX_CHARS: usize = 128;
    /// The posters a listed channel keeps records of, at most (the one who
    /// posted longest ago goes first), and the listed records a row in a
    /// person's list carries, at most: those asking its member first, so
    /// nothing else crowds out what waits on them, then the newest.
    pub const LISTED_POSTERS_MAX: usize = 16;
    /// The records a listed channel keeps of one poster, at most: their
    /// newest about each `ref` (a record with none is about its channel).
    /// Past it, one that asks no one goes first, then the one posted
    /// longest ago: so a poster has this many open questions there.
    pub const LISTED_REFS_MAX: usize = 16;
    /// How far a listed record's time may fall behind while its poster
    /// posts the same again: the newest is sent once it is this much newer
    /// than the one sent, so a list tells a poster still at it from one
    /// gone quiet to within a minute.
    pub const LISTED_FRESH_MS: i64 = 60_000;
    /// A fragment sends its listed records' rows at most once in this
    /// long: a move within it waits for its end and goes with every move
    /// till then, so an agent's turn costs a few fan-outs to its members'
    /// lists, not one a record.
    pub const LISTED_MIN_GAP_MS: i64 = 3_000;
    /// A channel's `newest` (`ChannelDecl::newest`): the kinds whose newest
    /// record each poster's it keeps, at most (`valid_listed_kind`).
    pub const NEWEST_KINDS_MAX: usize = 4;
    /// The newest records a channel keeps, at most, across its kinds and
    /// posters: past it, the one posted longest ago goes. So its read
    /// (`ChannelNewest`) holds at most this many, each a record's bounded
    /// body.
    pub const NEWEST_KEPT_MAX: usize = 32;
    /// Fragments `GET /api/access` asks for their members and invites, at
    /// most: those someone else is in or invited to, the first listed
    /// first. Past it, a fragment's row has its counts alone (its share
    /// sheet has the rest).
    pub const ACCESS_ASKED_MAX: usize = 64;
    /// Members (but its owner) a fragment's row in `GET /api/access` lists,
    /// at most: past it, `more` counts the rest.
    pub const ACCESS_MEMBERS_MAX: usize = 50;
    /// Fragments `GET /api/access` asks at once.
    pub const ACCESS_ASKED_AT_ONCE: usize = 16;
    /// Identities `GET /api/access` names by email, at most (eight of the
    /// registry's asks): past it, a member shows by their npub.
    pub const ACCESS_PROFILES_MAX: usize = 512;
    /// Modules an app may load besides `app.mjs` (`applib/`), and their total size.
    pub const APPLIB_FILES_MAX: usize = 64;
    pub const APP_MODULES_MAX_BYTES: usize = 4 * 1024 * 1024;
    /// Triggers per fragment.
    pub const TRIGGERS_MAX: usize = 32;
    /// The kinds of record one channel trigger starts runs for, at most
    /// (`TriggerDecl::kinds`): as many as a channel lists.
    pub const TRIGGER_KINDS_MAX: usize = LISTED_KINDS_MAX;
    /// Paths a fragment.json names as kept for good (`immutable`).
    pub const IMMUTABLE_MAX: usize = 16;
    /// How many hops a chain of triggered runs may take (a mutation's record
    /// triggering a run whose record triggers another …) before the next is
    /// blocked as a loop.
    pub const HOP_DEPTH_MAX: u32 = 16;
    /// Inbox records whose runs have not succeeded; past this a post is 429.
    pub const INBOX_PENDING_MAX: u64 = 1000;
    /// Steps one job run may take (an agent's turn waits in polls and sleeps).
    pub const JOB_STEPS_MAX: usize = 256;
    /// Every step result of one run together (the job re-reads them at each step).
    pub const JOB_RESULTS_MAX_BYTES: usize = 4 * 1024 * 1024;
    /// A job's `fetch`: its request body, its response body, and how long it may take.
    pub const FETCH_BODY_MAX_BYTES: usize = 256 * 1024;
    pub const FETCH_RESPONSE_MAX_BYTES: usize = 1024 * 1024;
    pub const FETCH_TIMEOUT_MS: u64 = 120_000;
    /// A triggered operation pauses itself after this many held runs within the window …
    pub const AUTO_PAUSE_HELD: u64 = 5;
    pub const AUTO_PAUSE_WINDOW_MS: i64 = 10 * 60 * 1000;
    /// … or after this many triggered runs within an hour.
    pub const TRIGGERED_RUNS_PER_HOUR: u64 = 120;
    /// A fragment's scheduled records (docs/api.md, "Scheduled records"):
    /// data schedules its editors add at run time, at most this many. The
    /// same bound as its code's triggers (`TRIGGERS_MAX`): a list a person
    /// reads, and a small alarm pass. What their fires start is its
    /// owner's ledger's to bound.
    pub const RECORD_SCHEDULES_MAX: usize = 32;
    /// A fragment's comments (docs/api.md, Comments), first comments and
    /// replies together: its list is answered whole, so at most this many,
    /// each held to the bounds below (some 3,400 characters with its
    /// target), keep that answer bounded.
    pub const COMMENTS_MAX: usize = 500;
    /// A comment's words, in characters.
    pub const COMMENT_TEXT_MAX_CHARS: usize = 2000;
    /// What a comment's target keeps of its element: its selector, its
    /// visible text and its HTML, each cut to these, in characters, and
    /// its page's path.
    pub const COMMENT_SELECTOR_MAX_CHARS: usize = 300;
    pub const COMMENT_ELEMENT_TEXT_MAX_CHARS: usize = 200;
    pub const COMMENT_ELEMENT_HTML_MAX_CHARS: usize = 600;
    pub const COMMENT_PATH_MAX_CHARS: usize = 300;
    /// The closest two fires of one scheduled record may be, in minutes:
    /// every 15 at most often. A record is what wakes a computer that
    /// follows its channel (an agent's `tasks`: a turn of model calls, and
    /// a computer that then stays awake 20 idle minutes, docs/computers.md)
    /// and what starts an app's channel triggers' runs, all its owner's to
    /// pay for, and a schedule is added at run time, by any editor (an
    /// agent among them), with no deploy. At 15 minutes one already keeps
    /// a computer awake around the clock (about $46 a month at
    /// `2vcpu-6gib`'s $0.064224 an hour) and makes 96 turns a day; every 5
    /// minutes would make 288 and buy no freshness a person notices. What
    /// must run more often is code's: an app's cron trigger and its job,
    /// which the trigger breakers watch (`TRIGGERED_RUNS_PER_HOUR`).
    pub const RECORD_SCHEDULE_EVERY_MIN_MINUTES: i64 = 15;
    /// A scheduled record's body, as JSON: an instruction of a paragraph or
    /// two (an agent's routine) or a small payload a job reads, well under
    /// a channel record's `RECORD_BODY_MAX_BYTES`, and every fire stores
    /// it again.
    pub const RECORD_SCHEDULE_BODY_MAX_BYTES: usize = 4 * 1024;
    /// A scheduled record's optional pre-fire `when` guard (`ScheduleWhen`):
    /// dotted field path length, maximum path segments, and canonical JSON
    /// input size.
    pub const SCHEDULE_WHEN_FIELD_MAX_BYTES: usize = 128;
    pub const SCHEDULE_WHEN_FIELD_SEGMENTS_MAX: usize = 8;
    pub const SCHEDULE_WHEN_INPUT_MAX_BYTES: usize = 1024;
    /// Sign-ins begun and not yet finished that the platform keeps when the
    /// fleet does not say (`FRAGMENT_SIGNINS_PENDING_MAX`): each is good for
    /// ten minutes, so the oldest is let go only past about 166 starts a
    /// second, sustained.
    pub const SIGNINS_PENDING_MAX_DEFAULT: u64 = 100_000;
    /// CLI codes one address may ask for a minute (`POST /cli/begin`) when
    /// the fleet does not say (`FRAGMENT_CLI_BEGINS_PER_IP_MINUTE`): a
    /// person logs in a machine or two; past it, 429 until the next minute.
    pub const CLI_BEGINS_PER_IP_MINUTE_DEFAULT: u32 = 30;
    /// CLI codes the whole fleet hands out a minute, at most: in a code's
    /// ten minutes that is far below the codes the registry keeps, so a
    /// flood from many addresses is refused before it can push out the
    /// codes real people are typing.
    pub const CLI_BEGINS_PER_MINUTE_MAX: u32 = 5_000;
    const _: () = assert!(CLI_BEGINS_PER_MINUTE_MAX as u64 * 10 < SIGNINS_PENDING_MAX_DEFAULT, "a code's ten minutes of the fleet's begins fit the codes it keeps");
    /// The sessions one browser's platform session keeps on one fragment's
    /// origin (past this, the oldest go first).
    pub const SITE_SESSIONS_PER_FRAGMENT_MAX: u64 = 4;
    /// Unspent single-use redemptions (a fragment origin's way in) one
    /// platform session holds: past this, the oldest go first.
    pub const REDEMPTIONS_PER_SESSION_MAX: u64 = 16;
    /// Live keys one identity holds at once (a person's machines, phones,
    /// homes and connected apps): past this, adding one is refused until
    /// one is revoked. Revoked keys don't count (Paul, 2026-12-16: "we can
    /// up the limit to 128, and revoked keys shouldn't count against the
    /// cap").
    pub const KEYS_PER_IDENTITY_MAX: u64 = 128;
    /// Keys one identity keeps in all, live and revoked, and so the most
    /// its view lists. A revoked key is kept so that it stays revoked. To
    /// add one past this, the registry lets go of the identity's oldest
    /// revoked key, of any kind (Paul, 2026-12-16: "sure, delete oldest
    /// revoked key that's fine"), but never the key the identity is named
    /// by; there is always one, as fewer are live. A key let go of comes
    /// back only as a new one does, added by its person again.
    pub const KEYS_KEPT_PER_IDENTITY_MAX: u64 = 512;
    const _: () = assert!(KEYS_PER_IDENTITY_MAX < KEYS_KEPT_PER_IDENTITY_MAX, "every live key is kept, with room for revoked ones");
    /// Agents one person owns.
    pub const AGENTS_PER_OWNER_MAX: u64 = 100;
    /// A file an app reads (a larger one is served from the site).
    pub const FILE_READ_MAX_BYTES: usize = 1024 * 1024;
    /// What one mutation or one job step may write to files, and in how many.
    pub const FILE_WRITE_MAX_BYTES: usize = 256 * 1024;
    pub const FILE_WRITES_MAX: usize = 16;
    /// What one `POST /api/f/{name}/files` may write in all, decoded: an
    /// editor's write (an image or a document, `fragment write`), larger
    /// than an app's; bigger files go through the CLI as blobs.
    pub const API_FILES_WRITE_MAX_BYTES: usize = 1024 * 1024;
    /// Push subscriptions a fragment holds.
    pub const PUSH_SUBS_MAX: u64 = 10_000;
    /// A push's `who`, the tag a page subscribed with, in characters
    /// (Unicode scalar values: `chars()` here, `[...who]` in JavaScript).
    pub const PUSH_WHO_MAX_CHARS: usize = 64;
    /// The largest blob an upload may carry (files of 1 MiB or more are
    /// blobs): a computer's file's bound, as a computer's requests never
    /// leave Cloudflare's network.
    pub const BLOB_MAX_BYTES: u64 = 256 * 1024 * 1024;
    /// One file a person sends (from a browser, a phone or a laptop), at
    /// most, unless the deployment names its own (`upload_max_bytes`):
    /// the request body Cloudflare takes on a Free or Pro zone, which each
    /// such upload passes. Clients read the deployment's (`UploadLimits`).
    pub const UPLOAD_MAX_BYTES_DEFAULT: u64 = 100_000_000;
    const _: () = assert!(UPLOAD_MAX_BYTES_DEFAULT <= BLOB_MAX_BYTES);
    /// Files one chat message carries, at most (docs/chat-records.md).
    pub const FILES_PER_MESSAGE: u32 = 8;
    /// Finished runs are kept this long, and at most this many, but for a
    /// run that ran and guards a call, kept past the count for the retry
    /// window (core `run_retention`).
    pub const RUN_RETENTION_MS: i64 = 30 * 24 * 3600 * 1000;
    pub const RUNS_KEPT: i64 = 10_000;
    /// A held run that guards a call is kept whole past `RUNS_KEPT` for the
    /// retry window (core `run_retention`) while it is among the newest
    /// this many held guards: a safety bound, so a window's held runs hold
    /// at most the inputs the count alone would. Older ones go, and a
    /// retry of one starts it again.
    pub const HELD_RUNS_GUARDED: i64 = 10_000;
    /// Search (docs/api.md, Search): the text of one record a fragment
    /// sends its people's lists. A longer message is searched by its
    /// first 4 KiB (its record keeps all of it).
    pub const SEARCH_TEXT_MAX_BYTES: usize = 4 * 1024;
    /// Entries a person's list keeps for one fragment, its newest, and the
    /// fragment's own log of what it sends: a tenth of what a chat keeps,
    /// so one long chat leaves room in a person's list for nine others
    /// (docs/technical-debt-ledger.md, "Search finds a chat's newest
    /// messages only").
    pub const SEARCH_ENTRIES_PER_FRAGMENT_MAX: i64 = 10_000;
    /// Entries a person's list keeps in all (ten full chats); past this
    /// the oldest go first, whichever fragment they came from.
    pub const SEARCH_ENTRIES_MAX: i64 = 100_000;
    /// Entries one delivery from a fragment to a person's list carries
    /// (at most 400 KiB of text).
    pub const SEARCH_BATCH_MAX: usize = 100;
    /// A query: its bytes, and its words.
    pub const SEARCH_QUERY_MAX_BYTES: usize = 256;
    pub const SEARCH_QUERY_WORDS_MAX: usize = 8;
    /// What one search answers: fragments whose title or name match, and
    /// message hits, newest first.
    pub const SEARCH_FRAGMENTS_MAX: usize = 20;
    pub const SEARCH_MESSAGES_MAX: usize = 50;
    /// A hit's snippet of its message.
    pub const SEARCH_SNIPPET_MAX_BYTES: usize = 300;
}

// A person's list keeps every entry one fragment sends it, and room for
// more than one fragment; one delivery is a small part of a fragment's.
const _: () = assert!(limits::SEARCH_ENTRIES_PER_FRAGMENT_MAX < limits::SEARCH_ENTRIES_MAX);
const _: () = assert!(limits::SEARCH_ENTRIES_PER_FRAGMENT_MAX <= limits::POSTED_KEPT);
// A postable channel's byte bound holds many records whole, and a chat's two
// channels at it stay no larger than at the old cap (10,000 of the largest).
const _: () = assert!(limits::POSTED_BYTES_MAX >= 1000 * limits::RECORD_BODY_MAX_BYTES as i64);
const _: () = assert!(limits::POSTED_BYTES_MAX <= 10_000 * limits::RECORD_BODY_MAX_BYTES as i64);
const _: () = assert!((limits::SEARCH_BATCH_MAX as i64) < limits::SEARCH_ENTRIES_PER_FRAGMENT_MAX);
const _: () = assert!(limits::SEARCH_BATCH_MAX * limits::SEARCH_TEXT_MAX_BYTES < limits::BODY_MAX_BYTES);
// A page over HTTP holds at least one record whole, and a socket's page
// is the smaller.
const _: () = assert!(limits::RECORD_BODY_MAX_BYTES < limits::CHANNEL_HTTP_PAGE_MAX_BYTES);
const _: () = assert!(limits::CHANNEL_PAGE_MAX_BYTES < limits::CHANNEL_HTTP_PAGE_MAX_BYTES);
// An editor's write through the API is an app's and more, in a body the
// router reads.
const _: () = assert!(limits::FILE_WRITE_MAX_BYTES < limits::API_FILES_WRITE_MAX_BYTES);
const _: () = assert!(limits::API_FILES_WRITE_MAX_BYTES < limits::BODY_MAX_BYTES);

/// A secret's name: `^[A-Z][A-Z0-9_]{0,63}$`.
pub fn valid_secret_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty() && b.len() <= 64 && b[0].is_ascii_uppercase() && b.iter().all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || *c == b'_')
}

/// A repo path the platform reads: relative, no `.` or `..` segments, no
/// empty segments, no control bytes or backslashes, not beginning with a
/// drive (`C:`, which Windows joins as another root), at most
/// `PATH_MAX_BYTES` bytes of UTF-8.
pub fn valid_repo_path(path: &str) -> bool {
    let b = path.as_bytes();
    let drive = b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':';
    !path.is_empty()
        && path.len() <= limits::PATH_MAX_BYTES
        && !path.starts_with('/')
        && !drive
        && path.split('/').all(|seg| !seg.is_empty() && seg != "." && seg != "..")
        && !path.bytes().any(|b| b < 0x20 || b == b'\\')
}

/// A repo path that passed `valid_repo_path`: `RepoPath::parse` is the
/// only way to make one, so holding one is the proof. A path from outside
/// (a listing, a request, a folder's scan) becomes one before anything
/// reads, writes, or joins it, and `under` is the one join onto a local
/// folder.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct RepoPath(String);

/// A path refused as a repo path (`valid_repo_path`), named as it came.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NotRepoPath(pub String);

impl std::fmt::Display for NotRepoPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "{:?} is not a repo path (relative; no `.`, `..`, or empty segments; no control bytes or backslashes; at most {} bytes)",
            self.0,
            limits::PATH_MAX_BYTES
        )
    }
}

impl std::error::Error for NotRepoPath {}

impl RepoPath {
    pub fn parse(path: &str) -> Result<RepoPath, NotRepoPath> {
        if valid_repo_path(path) {
            Ok(RepoPath(path.to_string()))
        } else {
            Err(NotRepoPath(path.to_string()))
        }
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The path under `root`. A repo path is relative and every segment
    /// is a name, so the join never replaces `root` (as an absolute path
    /// would) or climbs out of it (as `..` would); both are asserted.
    pub fn under(&self, root: &std::path::Path) -> std::path::PathBuf {
        let joined = root.join(&self.0);
        let rest = joined.strip_prefix(root).expect("a repo path joined onto a root stays under it");
        assert!(rest.components().all(|c| matches!(c, std::path::Component::Normal(_))), "a repo path's segments are names");
        joined
    }
}

impl TryFrom<String> for RepoPath {
    type Error = NotRepoPath;
    fn try_from(path: String) -> Result<RepoPath, NotRepoPath> {
        RepoPath::parse(&path)
    }
}

impl From<RepoPath> for String {
    fn from(path: RepoPath) -> String {
        path.0
    }
}

impl std::fmt::Display for RepoPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

impl PartialEq<str> for RepoPath {
    fn eq(&self, other: &str) -> bool {
        self.0 == other
    }
}

impl PartialEq<&str> for RepoPath {
    fn eq(&self, other: &&str) -> bool {
        self.0 == *other
    }
}

// A map keyed by repo paths is read with a `&str`: the newtype hashes and
// orders as its string does.
impl std::borrow::Borrow<str> for RepoPath {
    fn borrow(&self) -> &str {
        &self.0
    }
}

/// `valid_repo_path` for the app facet's in-app check (its `limits.js`,
/// `fragment_core::facet`), branch for branch: bytes are counted in UTF-8
/// as here, not in UTF-16 units, and a control byte of UTF-8 is a control
/// unit of UTF-16.
pub const VALID_REPO_PATH_JS: &str = r#"export function validRepoPath(path) {
  if (typeof path !== "string" || path.length === 0 || utf8Bytes(path) > PATH_MAX_BYTES || path.startsWith("/")) return false;
  if (/^[A-Za-z]:/.test(path)) return false;
  if (!path.split("/").every((seg) => seg !== "" && seg !== "." && seg !== "..")) return false;
  return !/[\x00-\x1f\\]/.test(path);
}"#;

/// A fragment's label (and an agent's name): lowercase letters, digits,
/// and single dashes, not starting or ending with one, at most
/// `LABEL_MAX_BYTES`. Never `--` (a host joins a branch's mark with it).
pub fn valid_label(label: &str) -> bool {
    let b = label.as_bytes();
    let alnum = |c: &u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    !b.is_empty()
        && b.len() <= limits::LABEL_MAX_BYTES
        && alnum(&b[0])
        && alnum(&b[b.len() - 1])
        && b.iter().all(|c| alnum(c) || *c == b'-')
        && !label.contains("--")
}

/// What a name's suffix is made of: lowercase letters and digits, less
/// those read as each other (`l`, `o`, `0`, `1`), 32 of them.
pub const NAME_SUFFIX_ALPHABET: &[u8; 32] = b"abcdefghijkmnpqrstuvwxyz23456789";

/// A fragment's name (decision 47): its label, then `--` and a suffix of
/// `NAME_SUFFIX_BYTES` from `NAME_SUFFIX_ALPHABET`, as `todo--k3x9`. A
/// label never holds `--`, so no label reads as a name (`reader-chat`
/// would, with one dash). One DNS label: its host under the fleet's
/// suffix, so one wildcard certificate covers every fragment, and its
/// code.storage repo's name.
pub fn valid_fragment_name(name: &str) -> bool {
    split_fragment_name(name).is_some()
}

/// (label, suffix) of a fragment's name.
pub fn split_fragment_name(name: &str) -> Option<(&str, &str)> {
    let (label, suffix) = name.rsplit_once("--")?;
    let suffix_ok = suffix.len() == limits::NAME_SUFFIX_BYTES && suffix.bytes().all(|c| NAME_SUFFIX_ALPHABET.contains(&c));
    (suffix_ok && valid_label(label)).then_some((label, suffix))
}

/// A fragment's name from its label and a suffix of 20 bits of
/// `random` (the caller's randomness: the platform's own, or for a name
/// that must come out the same each time, a digest's).
pub fn fragment_name(label: &str, random: [u8; 3]) -> String {
    assert!(valid_label(label), "a name is made from a valid label");
    let bits = u32::from_be_bytes([0, random[0], random[1], random[2]]);
    let suffix: String = (0..limits::NAME_SUFFIX_BYTES)
        .map(|i| char::from(NAME_SUFFIX_ALPHABET[((bits >> (5 * i)) & 31) as usize]))
        .collect();
    let name = format!("{label}--{suffix}");
    assert!(valid_fragment_name(&name), "a name made is a valid name");
    name
}

/// A branch deployment's name: 1 to 16 lowercase letters, digits, and
/// single dashes inside. It is served at `<branch>.<zone>`, and its
/// fragments' host labels end in its mark, `--<branch>`.
pub fn valid_branch(branch: &str) -> bool {
    let b = branch.as_bytes();
    (1..=limits::BRANCH_MAX_BYTES).contains(&b.len())
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'-')
        && b[0] != b'-'
        && b[b.len() - 1] != b'-'
        && !branch.contains("--")
}

/// A fragment's host label where the deployment's hosts carry `mark` (a
/// branch's `--<branch>`, or nothing): `<name><mark>`.
pub fn host_label(name: &str, mark: &str) -> Option<String> {
    valid_fragment_name(name).then(|| format!("{name}{mark}"))
}

/// How long a label may be where hosts carry `mark`, so that its name's
/// host label (`<label>--<suffix><mark>`) is one DNS label.
pub fn label_room(mark: &str) -> usize {
    limits::LABEL_MAX_BYTES.saturating_sub(mark.len())
}

pub fn valid_op_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= limits::OP_ID_MAX_BYTES
        && id.bytes().all(|c| c.is_ascii_alphanumeric() || b"._:-".contains(&c))
}

pub fn valid_op_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty()
        && b.len() <= limits::OP_NAME_MAX_BYTES
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_')
}

/// Names the App class answers for the runtime or the platform, never
/// operations: `fragment.json` may not declare one (a name that could not
/// match `valid_op_name` is listed too, since the facet's platform code
/// refuses to call any of them), and the facet never calls one as a
/// method (its `limits.js`). Methods beginning `__` are the platform's.
pub const RESERVED_OP_NAMES: [&str; 6] = ["constructor", "fetch", "alarm", "webSocketMessage", "webSocketClose", "webSocketError"];

/// A record's kind: `^[a-z][a-z0-9._-]{0,63}$`.
pub fn valid_kind(kind: &str) -> bool {
    let b = kind.as_bytes();
    !b.is_empty()
        && b.len() <= 64
        && b[0].is_ascii_lowercase()
        && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || b"._-".contains(c))
}

/// `valid_kind` for the app facet's in-app check (its `limits.js`): the
/// pattern is ASCII, so a string of UTF-16 units matches it exactly when
/// its UTF-8 bytes do.
pub const VALID_KIND_JS: &str = r#"export function validKind(kind) {
  return typeof kind === "string" && /^[a-z][a-z0-9._-]{0,63}$/.test(kind);
}"#;

/// The message of the one `not_found` a fragment never made, or deleted,
/// answers whatever it is asked (cell/src/fragment.rs `not_created`).
pub const NOT_CREATED: &str = "no such fragment";

/// Every refusal the platform answers with, as `{"error": code, "message"}`.
///
/// Open (`x-fragment-open`, docs/wire): a code this reader does not know
/// is read by its HTTP status (the CLI's `Resp::refusal`), so one is added
/// without breaking a shipped client.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(extend("x-fragment-open" = true)))]
#[serde(rename_all = "snake_case")]
pub enum ErrorCode {
    /// 400: the request is malformed or breaks a rule.
    InvalidRequest,
    /// 401: no valid NIP-98 signature.
    Unauthenticated,
    /// 403: signed, but this principal may not do this.
    Forbidden,
    /// 404: no such fragment or route.
    NotFound,
    /// 404: the fragment has no operation by that name.
    UnknownOperation,
    /// 404: the fragment's live commit has no `app.mjs`.
    NoCode,
    /// 409: the fragment already exists.
    AlreadyExists,
    /// 409: this operation id was used with a different input.
    ConflictingBody,
    /// 409: a write's precondition no longer holds (a search source's
    /// revision is not the one the write replaces).
    Conflict,
    /// 413: a body, input, or result is over its limit.
    TooLarge,
    /// 422: the author's code refused or failed.
    AppFailed,
    /// 429: too many calls; retry later.
    RateLimited,
    /// 500: the platform failed.
    HostFailed,
    /// 502: code.storage (or another service the platform calls) failed.
    UpstreamFailed,
    /// 503: the identity registry did not answer; nothing signed is
    /// decided without it (docs/cloudflare-v1.md, R15, rule 7).
    RegistryUnavailable,
    /// 402: the paying person's ledger refused the spend (no credit, a
    /// fragment's cap, a read-only overdraft; the message says which:
    /// docs/ledger.md).
    BudgetUsedUp,
    /// 507: the app's database is at its cap (`limits::APP_DB_MAX_BYTES`);
    /// the mutation was rolled back.
    StorageFull,
    /// 503: the runtime takes on no more work just now: the app is
    /// answering as many calls at once as the runtime lets it (a dynamic
    /// worker's concurrency limit), or the server has no room to run one
    /// of the platform's objects (an overloaded Durable Object, a
    /// self-hosted box out of memory). Nothing ran; try again shortly.
    NodeFull,
    /// 503: the computer won't wake (its starts kept failing); its owner
    /// can wake it to try again.
    WontWake,
    /// 403: a computer's swap found no account to swap in: the agent's
    /// owner has not connected that provider, or must connect it again.
    NotConnected,
    /// 500: the platform's object refuses its code's schema (fragment_core::
    /// migrate): it holds a newer version (a rollback), another code's step,
    /// or tables from before versions that need a reset. It answers nothing
    /// else until newer code is deployed or an operator resets it; the
    /// message names it and why.
    SchemaRefused,
    /// 503: a deploy is going out, and a call between the platform's own
    /// Worker and one of its objects met another release on the other
    /// side, which refused it before doing anything (docs/MODEL.md, "Calls
    /// between releases"); try again in a few seconds.
    Deploying,
}

impl ErrorCode {
    pub fn status(self) -> u16 {
        match self {
            ErrorCode::InvalidRequest => 400,
            ErrorCode::Unauthenticated => 401,
            ErrorCode::Forbidden => 403,
            ErrorCode::NotFound | ErrorCode::UnknownOperation | ErrorCode::NoCode => 404,
            ErrorCode::AlreadyExists | ErrorCode::ConflictingBody | ErrorCode::Conflict => 409,
            ErrorCode::TooLarge => 413,
            ErrorCode::AppFailed => 422,
            ErrorCode::RateLimited => 429,
            ErrorCode::HostFailed | ErrorCode::SchemaRefused => 500,
            ErrorCode::UpstreamFailed => 502,
            ErrorCode::RegistryUnavailable => 503,
            ErrorCode::BudgetUsedUp => 402,
            ErrorCode::StorageFull => 507,
            ErrorCode::NodeFull | ErrorCode::WontWake | ErrorCode::Deploying => 503,
            ErrorCode::NotConnected => 403,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ErrorBody {
    pub error: ErrorCode,
    pub message: String,
    /// Why, where one status means several causes a person acts on
    /// differently (billing's, seats' and orgs' refusals): the shell picks
    /// its plain words by it. Add-only: absent from every other refusal, and
    /// a client that knows none ignores it, and one that does not know this
    /// one reads none (`reason_or_none`).
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "reason_or_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub reason: Option<Reason>,
    /// How long to wait before asking again, in ms, where a refusal knows
    /// (a 429 `rate_limited` of an embeddings model's rate limit: its
    /// writer waits exactly this, then writes again). Add-only: absent
    /// from every other refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub retry_after_ms: Option<u64>,
}

/// A reason this reader does not know is none: reasons are add-only, so a
/// refusal of a newer platform still reads as its code and message.
fn reason_or_none<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<Reason>, D::Error> {
    Ok(Option::<String>::deserialize(d)?.and_then(|s| Reason::parse(&s)))
}

/// A refusal's cause, for the people who read it (`ErrorBody::reason`):
/// billing's, seats' and orgs' (docs/api.md, "Seats and orgs"). On the wire
/// as its snake_case name (`as_str`), written by hand rather than derived:
/// the cell's Wasm carries one name table, not serde's visitors.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Reason {
    /// No such trial code.
    TrialUnknown,
    /// The trial code was turned off, is past its expiry, or is of a seat
    /// no longer sold.
    TrialEnded,
    /// A trial is once a person, and they had theirs.
    TrialUsed,
    /// The trial code's places are taken.
    TrialTaken,
    /// A trial is for someone starting a seat of their own: not an org
    /// that paid before, nor a seat beside others.
    TrialNotHere,
    /// This deployment sells no seats, or not that one.
    NotSold,
    /// Stripe refused, or did not answer, the call the platform made for
    /// it (a Checkout, the portal): nothing the person asked is wrong.
    StripeRefused,
    /// They hold a seat already (here, or in this org).
    HoldsSeat,
    /// Their org pays for its seats: an admin adds theirs.
    OrgPays,
    /// They hold no seat.
    NoSeat,
    /// Only whoever pays for the org opens its billing.
    NotPayer,
    /// They pay for their org, and its subscription has not ended: they
    /// stay (an admin, a member) until it has.
    Pays,
    /// They are the last admin of an org other people are in.
    LastAdmin,
    /// An admin leaves only by stepping down first.
    StepDownFirst,
    /// That is whoever pays's seat or admin's place: theirs alone to give up.
    PayerOnly,
    /// The seat, offer or admin's place named is gone (withdrawn, answered,
    /// removed).
    Gone,
    /// The org pays for no seats now: it buys again first.
    OrgNotPaying,
    /// Only an org's admins do that.
    NotAdmin,
    /// That is not an email.
    NotAnEmail,
    /// That email holds a seat in the org, or is offered one, already.
    AlreadyOffered,
    /// The org holds as many seats as it may.
    OrgFull,
    /// The org has as many admins as it may, offered ones included.
    AdminsFull,
    /// That email is offered something by as many orgs as it may be.
    TooManyOffers,
    /// The org has mailed as many offers as it may today.
    OffersPerDay,
    /// The org's last paid seat: its subscription is canceled instead.
    LastPaidSeat,
    /// It holds a secret or a door (it has reach), so for now it is not
    /// given its link and not made public; people named by its owner may
    /// still be added or invited (Paul, 2026-11-01 and 2026-11-11,
    /// FIN-352; `Sharing::reach`).
    PrivateWhileReaching,
    /// Its link opens it (`link` or `public` visibility), so for now it
    /// takes no secret and no door: it is made members only first (FIN-352;
    /// `Sharing::beyond`).
    UnshareFirst,
    /// A trial is for a seat of one: while the org's subscription is a
    /// trial, it takes no further paid seat (offered, given or accepted).
    TrialSeatOfOne,
    /// The org pays by invoice, and its prepaid seats are all held or
    /// offered: an operator raises them.
    PrepaidSeatsTaken,
    /// The deployment shares nothing beyond its members (a private home,
    /// `FRAGMENT_SHARING=members`; FragmentStatus `membersOnlyHere`): no
    /// fragment here is given its link or made public.
    MembersOnlyHere,
    /// An operation answered what its declared `output` (`OpDecl::output`)
    /// does not admit: the answer is not passed on, and a mutation's
    /// change stands (it committed before it answered).
    OutputMismatch,
}

impl Reason {
    pub const ALL: [Reason; 31] = [
        Reason::TrialUnknown,
        Reason::TrialEnded,
        Reason::TrialUsed,
        Reason::TrialTaken,
        Reason::TrialNotHere,
        Reason::NotSold,
        Reason::StripeRefused,
        Reason::HoldsSeat,
        Reason::OrgPays,
        Reason::NoSeat,
        Reason::NotPayer,
        Reason::Pays,
        Reason::LastAdmin,
        Reason::StepDownFirst,
        Reason::PayerOnly,
        Reason::Gone,
        Reason::OrgNotPaying,
        Reason::NotAdmin,
        Reason::NotAnEmail,
        Reason::AlreadyOffered,
        Reason::OrgFull,
        Reason::AdminsFull,
        Reason::TooManyOffers,
        Reason::OffersPerDay,
        Reason::LastPaidSeat,
        Reason::PrivateWhileReaching,
        Reason::UnshareFirst,
        Reason::TrialSeatOfOne,
        Reason::PrepaidSeatsTaken,
        Reason::MembersOnlyHere,
        Reason::OutputMismatch,
    ];

    /// Its name on the wire.
    pub fn as_str(self) -> &'static str {
        match self {
            Reason::TrialUnknown => "trial_unknown",
            Reason::TrialEnded => "trial_ended",
            Reason::TrialUsed => "trial_used",
            Reason::TrialTaken => "trial_taken",
            Reason::TrialNotHere => "trial_not_here",
            Reason::NotSold => "not_sold",
            Reason::StripeRefused => "stripe_refused",
            Reason::HoldsSeat => "holds_seat",
            Reason::OrgPays => "org_pays",
            Reason::NoSeat => "no_seat",
            Reason::NotPayer => "not_payer",
            Reason::Pays => "pays",
            Reason::LastAdmin => "last_admin",
            Reason::StepDownFirst => "step_down_first",
            Reason::PayerOnly => "payer_only",
            Reason::Gone => "gone",
            Reason::OrgNotPaying => "org_not_paying",
            Reason::NotAdmin => "not_admin",
            Reason::NotAnEmail => "not_an_email",
            Reason::AlreadyOffered => "already_offered",
            Reason::OrgFull => "org_full",
            Reason::AdminsFull => "admins_full",
            Reason::TooManyOffers => "too_many_offers",
            Reason::OffersPerDay => "offers_per_day",
            Reason::LastPaidSeat => "last_paid_seat",
            Reason::PrivateWhileReaching => "private_while_reaching",
            Reason::UnshareFirst => "unshare_first",
            Reason::TrialSeatOfOne => "trial_seat_of_one",
            Reason::PrepaidSeatsTaken => "prepaid_seats_taken",
            Reason::MembersOnlyHere => "members_only_here",
            Reason::OutputMismatch => "output_mismatch",
        }
    }

    /// The reason a wire name names; none for one this reader does not know.
    pub fn parse(name: &str) -> Option<Reason> {
        Reason::ALL.into_iter().find(|r| r.as_str() == name)
    }
}

impl Serialize for Reason {
    fn serialize<S: serde::Serializer>(&self, s: S) -> Result<S::Ok, S::Error> {
        s.serialize_str(self.as_str())
    }
}

/// Written by hand as its `Serialize` is: its names, open (a reader that
/// does not know one reads none: `reason_or_none`).
#[cfg(feature = "schema")]
impl schemars::JsonSchema for Reason {
    fn schema_name() -> std::borrow::Cow<'static, str> {
        "Reason".into()
    }

    fn json_schema(_: &mut schemars::SchemaGenerator) -> schemars::Schema {
        schemars::json_schema!({
            "description": "A refusal's cause, for the people who read it: billing's, seats', orgs', reach's, a home's and an app's answer's. Open: a reason a reader does not know reads as none.",
            "type": "string",
            "enum": Reason::ALL.map(Reason::as_str),
            "x-fragment-open": true,
        })
    }
}

/// A member's role in a fragment. `Public` is the floor anyone who can see
/// the fragment holds; the others are granted. Ordered weakest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Role {
    Public,
    Viewer,
    Editor,
    Owner,
}

impl Role {
    pub fn as_str(self) -> &'static str {
        match self {
            Role::Public => "public",
            Role::Viewer => "viewer",
            Role::Editor => "editor",
            Role::Owner => "owner",
        }
    }

    pub fn parse(s: &str) -> Option<Role> {
        match s {
            "public" => Some(Role::Public),
            "viewer" => Some(Role::Viewer),
            "editor" => Some(Role::Editor),
            "owner" => Some(Role::Owner),
            _ => None,
        }
    }
}

/// What a fragment is to the people who use it (`fragment.json`'s `kind`,
/// decision 6): the shell lists each kind in its own place. An app unless
/// it says otherwise.
///
/// Open (`x-fragment-open`, docs/wire): a kind this build does not know
/// reads as `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(extend("x-fragment-open" = true)))]
#[serde(rename_all = "snake_case")]
pub enum FragmentKind {
    #[default]
    App,
    Chat,
    Agent,
    Brain,
    /// A person's managed skills (decision 17: the blessed `skills`
    /// template), which their agents' computers install.
    Skills,
    /// A person's session archive (the blessed `sessions` template): the
    /// conversations they had with an agent elsewhere, which `fragment
    /// session import` brings in (templates/sessions/README.md).
    Sessions,
    /// A kind this build does not know: one a newer platform's list,
    /// status or access view names (#587's), read as this so that one new
    /// kind breaks no shipped CLI or pinned image. It is only ever read:
    /// `parse` never answers it, so no `fragment.json` names it (the cell
    /// refuses its install, as any kind it does not know), and it is
    /// written only as `other`, a name no kind may take, never as a kind
    /// it is not. Last: serde's `other` must be.
    #[serde(other)]
    Other,
}

impl FragmentKind {
    pub fn as_str(self) -> &'static str {
        match self {
            FragmentKind::App => "app",
            FragmentKind::Chat => "chat",
            FragmentKind::Agent => "agent",
            FragmentKind::Brain => "brain",
            FragmentKind::Skills => "skills",
            FragmentKind::Sessions => "sessions",
            FragmentKind::Other => "other",
        }
    }

    /// A kind this build knows, as a `fragment.json` names it; never
    /// `Other`, which no manifest may name.
    pub fn parse(s: &str) -> Option<FragmentKind> {
        match s {
            "app" => Some(FragmentKind::App),
            "chat" => Some(FragmentKind::Chat),
            "agent" => Some(FragmentKind::Agent),
            "brain" => Some(FragmentKind::Brain),
            "skills" => Some(FragmentKind::Skills),
            "sessions" => Some(FragmentKind::Sessions),
            _ => None,
        }
    }
}

/// A blessed template's name (`fragment.json`'s `template`, decision 40).
pub fn valid_template_name(s: &str) -> bool {
    (1..=32).contains(&s.len()) && s.as_bytes()[0].is_ascii_lowercase() && s.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

/// Who can see a fragment: everyone, holders of its share link, or members.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum Visibility {
    Public,
    Link,
    Members,
}

impl Visibility {
    pub fn as_str(self) -> &'static str {
        match self {
            Visibility::Public => "public",
            Visibility::Link => "link",
            Visibility::Members => "members",
        }
    }

    pub fn parse(s: &str) -> Option<Visibility> {
        match s {
            "public" => Some(Visibility::Public),
            "link" => Some(Visibility::Link),
            "members" => Some(Visibility::Members),
            _ => None,
        }
    }

    /// Who may open a fragment made from `template` with no visibility
    /// asked: a chat or an agent (its SOUL and memories) only its members
    /// (Paul, 2026-10-13), as a session archive (a person's old chats) and
    /// a connector (a chat of its owner's direct messages, holding its
    /// keys: FIN-352); anything else anyone with its share link (decision 48).
    pub fn made_from(template: Option<&str>) -> Visibility {
        match template {
            Some("chat" | "agent" | "sessions" | "telegram" | "simplex" | "slack") => Visibility::Members,
            _ => Visibility::Link,
        }
    }
}

/// `POST /api/fragments`. The fragment's own key is made by the node's
/// `KEYS` and stays sealed there; no client sends one.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CreateFragment {
    /// The name to make, in full (`todo--k3x9`), for a client that must
    /// know it beforehand (an ask's chat, a test); a name taken is 409.
    /// Empty: the platform makes one from `label`.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = "")))]
    pub name: String,
    /// The label of a fragment the platform names (`todo` makes
    /// `todo--k3x9`, its suffix random: decision 47). A create names a
    /// label or a name, never both.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub label: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub visibility: Option<Visibility>,
    /// Starts the fragment from one of the platform's templates (`todo`,
    /// `blank`, …): its files are the first commit, and live. A blessed
    /// template (`chat`, `agent`: decision 40) is named, not copied: the
    /// first commit is a `fragment.json` that names it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub template: Option<String>,
    /// With `template`, the fragment's title, over the template's (at most
    /// `limits::TITLE_MAX_CHARS`): its face's from its making.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub title: Option<String>,
    /// One of its maker's own agents (its identity), an editor from the
    /// first moment: in every list row of the fragment, and its computer
    /// told it joined once its template is installed, as `PUT
    /// /api/f/{name}/members/{agent}` does after. Anyone else's is refused,
    /// as it is with a connector's template, and nothing is made.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub agent: Option<String>,
}

/// The answer to a create.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Created {
    pub name: String,
    pub npub: String,
    pub owner: String,
    pub visibility: Visibility,
    pub view_token: String,
    pub inbox_token: String,
    /// Its code.storage repo: `""` while not made yet (a chat's, made
    /// after the create answers: docs/api.md, Names).
    pub repo: String,
    pub canonical: String,
}

/// Where its refs point (`PINNED_REFS`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Pins {
    /// The commit `main` points at; none before its first.
    pub main: Option<String>,
    /// The commit installed as `live`; none before the first deploy.
    pub live: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Counts {
    /// Files at main.
    pub files: u64,
    /// Records of its `events` channel.
    pub events: u64,
    /// Its members.
    pub members: u64,
}

/// The app code installed from the `live` pin.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CodeStatus {
    /// The live commit the code was installed from; `None` without app code.
    pub sha: Option<String>,
    /// What runs: `app:<hash>` (the live commit's `app.mjs` and `applib/`),
    /// or `blessed:<template>@<release>` (the platform release's code, which
    /// a fragment on a blessed template runs whatever its commit: decision 40).
    pub id: Option<String>,
    pub operations: std::collections::BTreeMap<String, OpDecl>,
    /// Why the latest live commit's code was not installed, if it was not.
    pub error: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Urls {
    /// Its own origin, where its page is served.
    pub canonical: String,
    /// The platform's own origin, where people open its join links and
    /// send its inbox's webhooks: a client inside a computer reaches the
    /// API at an internal host, so a link for a person names this one.
    #[serde(default)]
    pub platform: String,
    /// Where outside senders send its inbox's webhooks instead, when that
    /// is not the platform's origin: a self-hosted box's public inbox
    /// (add-only; absent, `platform`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub inbox: Option<String>,
}

/// `GET /api/f/<name>/status` (viewer and up).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct FragmentStatus {
    pub name: String,
    /// What it is, as its live `fragment.json` last said (an app until it
    /// has), and its title, its face's (`PUT /api/f/{name}/face`).
    #[serde(default)]
    pub kind: FragmentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub title: Option<String>,
    /// An agent fragment's role, as its face says it (`ListedFragment`'s
    /// `agent_role`): what its runtime tells it it does.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub agent_role: Option<String>,
    pub npub: String,
    pub owner: String,
    /// The caller's role.
    pub role: Role,
    pub visibility: Visibility,
    /// Its code.storage repo: `""` while not made yet (a chat's, made
    /// after the create answers: docs/api.md, Names).
    pub repo: String,
    pub pins: Pins,
    pub counts: Counts,
    pub code: CodeStatus,
    /// The share link's token: its owner's alone (and their agent's,
    /// sharing for them, but on a connector), as the share sheet shows it. A member does not
    /// share by link: they ask its owner.
    pub view_token: Option<String>,
    /// It holds a secret or a door, so it has no share link and is not
    /// public, and the people its owner adds can use its keys (FIN-352,
    /// `Sharing::reach`): the share sheet says so. Add-only: left out when
    /// false.
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub reach: bool,
    /// Why its link and public stay shut, if they do (`LinkShut`): the
    /// reason its visibility refuses them with, which its share sheet
    /// shows. Left out while they may open it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub link_shut: Option<LinkShut>,
    /// This deployment shares nothing beyond its members
    /// (`FRAGMENT_SHARING=members`: a private home, FIN-1254): its
    /// `visibility` is `members` whatever its owner set before, and link
    /// and public are refused (`Reason::MembersOnlyHere`), so a client
    /// offers neither. Add-only: left out when false.
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub members_only_here: bool,
    /// Editors and up see the inbox token.
    pub inbox_token: Option<String>,
    pub urls: Urls,
    /// Files this large or larger are stored as blobs, their pointers in
    /// git (absent from hosts without blobs: the TypeScript runtime).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub blob_min_bytes: Option<u64>,
    /// What the page reported as its last preview card's shot loaded it
    /// (docs/api.md, Cards); absent before the first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub page: Option<PageReport>,
}

/// The errors a page reported as the platform loaded it for its preview
/// card, as a visitor without an account sees it: as it loaded and in
/// the second after, with no interaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PageReport {
    /// The live commit the shot loaded.
    pub live: String,
    /// When the shot landed (ms).
    pub at: i64,
    /// The first it reported, in order (at most `fragment_core::card::ERRORS_MAX`).
    pub errors: Vec<PageError>,
    /// How many more it reported past those.
    pub dropped: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PageError {
    pub kind: PageErrorKind,
    /// What the page or the browser said (cut to
    /// `fragment_core::card::ERROR_BYTES_MAX`, as `source` is).
    pub text: String,
    /// The script or resource it names (`url`, or `url:line:column`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub source: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum PageErrorKind {
    /// An uncaught exception or an unhandled rejection (a syntax error too).
    Exception,
    /// `console.error`, or a `console.assert` that failed.
    Console,
    /// A load that failed: the page itself, a script, an image, a fetch.
    Network,
    /// A load the browser refused for its security: a Content Security
    /// Policy violation, mixed content.
    Security,
}

/// A fragment the signer holds a role on: a row of `GET /api/fragments`
/// (and of a search's fragments), with the role they hold.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListedFragment {
    pub name: String,
    pub role: Role,
    /// What it is, as its live `fragment.json` last said (an app until it
    /// has).
    #[serde(default)]
    pub kind: FragmentKind,
    /// Its title, its face's (`PUT /api/f/{name}/face`): the one it was
    /// made with (`CreateFragment::title`), else its template's, so two
    /// made from one template may share it; `name` tells them apart.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub title: Option<String>,
    /// Its picture, as the address on the platform that serves it: an
    /// agent fragment's `avatar.png` at main (its agent's identity's
    /// `/api/identities/<npub>/picture?v=…`), any other's icon
    /// (`/api/f/<name>/icon?v=…`, docs/api.md, Icons).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub picture: Option<String>,
    /// An agent fragment's role, as its face says it (trimmed; none when
    /// it says nothing): the tag the shell shows beside its name. Never
    /// any other fragment's.
    #[serde(default, rename = "agentRole", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub agent_role: Option<String>,
    /// Its agent members, the first added (a chat's lead) first, at most
    /// `limits::LISTED_AGENTS_MAX`, as the fragment last said.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub agents: Vec<String>,
    /// A chat's newest message, its first line (at most
    /// `limits::LISTED_PREVIEW_MAX_BYTES`), as the signer's search holds it
    /// (none when it holds none: docs/api.md, Search).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub preview: Option<String>,
    /// With `preview`: when its message was said (ms), so a list can put
    /// its chats newest first.
    #[serde(default, rename = "previewAt", skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub preview_at: Option<i64>,
    /// A chat's messages the signer's search holds that came after the
    /// last they saw (`PUT /api/fragments/{name}/seen`), at most
    /// `limits::LISTED_UNREAD_MAX`; left out at 0.
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = 0)))]
    pub unread: u32,
    /// Its owner's row only: who else is in it, as the fragment last said
    /// (`None` until it has).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub sharing: Option<Sharing>,
    /// The signer archived it: their own view, not the fragment's (the
    /// shell's sidebar leaves it out; search still finds it).
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub archived: bool,
    /// On the signer's dock: their own choice, not the fragment's (`PUT
    /// /api/fragments/{name}/dock`), true until they take it off (the
    /// shell's dock shows apps and brains, less these and the archived).
    /// Left out while true, so a row from before the choice, or from an
    /// older platform, reads as on it.
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = true)))]
    pub dock: bool,
    /// The signer pinned it: their own view, not the fragment's (`PUT
    /// /api/fragments/{name}/pinned`; the shell's sidebar shows it first in
    /// its section). Left out while false, so a row from an older platform
    /// reads as not pinned.
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub pinned: bool,
    /// The signer lets its page use their microphone: their own yes, asked
    /// in the shell once (docs/api.md, "One ask"; `PUT
    /// /api/fragments/{name}/microphone`), one for every chat on the
    /// release's chat template. Left out while false.
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub microphone: bool,
    /// It runs the release's chat template, its page the platform's code,
    /// as its face says (its blessed release): `microphone` is then the
    /// signer's one yes for every such chat. Left out while false.
    #[serde(default, rename = "chatRelease", skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub chat_release: bool,
    /// Its signer's own and theirs alone (`Sharing::only_you`): the label
    /// "Only you", which a row they own without it reads as "Shared"
    /// (FIN-615 PR 18). Derived as the row is read, never kept; left out
    /// while false, and on a row they don't own.
    #[serde(default, rename = "onlyYou", skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub only_you: bool,
    /// An agent's list `for` someone: whether that someone owns it (beside
    /// the role the agent acts with there), as no name says any more.
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub owned: bool,
    /// What its members are doing, as its channels that declare `listed`
    /// last said (each member's newest such record about each `ref`, the
    /// newest first, at most `limits::LISTED_POSTERS_MAX`, those asking
    /// this row's member taken first): only those of channels this row's
    /// role may read; none when there are none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub listed: Vec<ListedRecord>,
}

/// `PUT /api/f/{name}/face` (editors and up): its new title, an agent's
/// new role (`""` takes it away), or both (docs/api.md, "An agent's
/// name and picture"); with `was`, only while its title is that
/// (else 409: a chat titled from its first message keeps a rename made
/// meanwhile). Answered with its face as its lists show it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FaceChange {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub was: Option<String>,
    /// Its picture's address, in an answer (a change never names one: an
    /// agent's picture is its `avatar.png`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

/// `PUT /api/fragments/{name}/archived`: the signer's own view of a
/// fragment they hold a role on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetArchived {
    pub archived: bool,
}

/// Its answer: the fragment, and whether it is archived now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Archived {
    pub name: String,
    pub archived: bool,
}

/// `PUT /api/fragments/{name}/dock`: the signer's own choice of whether
/// their dock shows a fragment they hold a role on.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetDock {
    pub dock: bool,
}

/// `PUT /api/fragments/{name}/microphone`: the signer's own yes (or its
/// taking back) to a fragment's page using their microphone; on a chat of
/// the release's chat template, their one yes for every such chat.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetMicrophone {
    pub microphone: bool,
}

/// Its answer: the fragment, and whether its page is lent the microphone now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Microphone {
    pub name: String,
    pub microphone: bool,
}

/// `PUT /api/fragments/{name}/pinned`: the signer's own choice of whether
/// a fragment they hold a role on is pinned in their sidebar.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SetPinned {
    pub pinned: bool,
}

/// Its answer: the fragment, and whether it is pinned now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Pinned {
    pub name: String,
    pub pinned: bool,
}

/// Its answer: the fragment, and whether it is on their dock now.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Docked {
    pub name: String,
    pub dock: bool,
}

/// A default of `true` (a row's `dock` that names none is on the dock).
fn default_true() -> bool {
    true
}

/// A `true` is left out, as its default is `true` (`default_true`).
fn is_true(b: &bool) -> bool {
    *b
}

/// `PUT /api/fragments/{name}/seen`'s answer: the signer has seen the
/// fragment's messages their search holds, so its row counts none unread.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Seen {
    pub name: String,
    /// Always 0: none of its messages is unread now.
    pub unread: u32,
}

fn is_default<T: Default + PartialEq>(v: &T) -> bool {
    *v == T::default()
}

/// `GET /api/search?q=` (any signer): the signer's fragments whose title
/// or name match every word of the query, then the messages that do,
/// newest first, including chat messages kept after leaving.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct SearchAnswer {
    pub fragments: Vec<ListedFragment>,
    pub messages: Vec<MessageHit>,
}

/// One record whose text matched: where it is, when it was written, and
/// a snippet of its text around the match (plain text, at most
/// `limits::SEARCH_SNIPPET_MAX_BYTES`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MessageHit {
    pub fragment: String,
    /// A received copy with no current membership. Show the snippet without a link.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub retained: bool,
    pub channel: String,
    /// The record's place in its channel.
    pub seq: i64,
    /// When it was written (ms).
    pub at: i64,
    pub snippet: String,
}

/// A fragment's sharing, in its owner's list (the platform's page): who
/// may open it, how many members it has, how many of them are guests
/// (neither the owner nor an agent of theirs), and how many invites wait
/// on an email (`None` in a row sent before rows counted them).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Sharing {
    pub visibility: Visibility,
    pub members: u64,
    pub guests: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub invites: Option<u64>,
    /// It holds a secret or a door, so it has no share link and is not
    /// public (FIN-352: `Reason::PrivateWhileReaching`,
    /// `Reason::UnshareFirst`). Add-only: left out when false, and a row
    /// from before it reads none.
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub reach: bool,
}

/// Why a fragment's link and public stay shut (FIN-615 PR 18): the one
/// reason, decided in its own cell (`FragmentCell::link_shut`), that its
/// visibility refuses them with, its status says and its share sheet shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub enum LinkShut {
    /// An agent's own page: its owner's alone (FIN-544).
    Alone,
    /// It holds a key or a door, so it is shared by name only (FIN-352).
    Reach,
}

impl Sharing {
    /// Whether anyone but its owner and their own agents is in it, or is
    /// invited (a row sent before invites were counted may have some).
    pub fn with_others(&self) -> bool {
        self.guests > 0 || self.invites.is_none_or(|n| n > 0)
    }

    /// Whether it is shared beyond the people named in it: its link opens
    /// it, or it is public (FIN-352; Paul, 2026-11-11: people named, at any
    /// role, are not beyond).
    pub fn beyond(&self) -> bool {
        self.visibility != Visibility::Members
    }

    /// Whether it is its owner's alone ("Only you", FIN-615: the label PR
    /// 18 shows): no link opens it and no one else is in it or invited, so
    /// no one but its owner and their own agents reads it or changes its
    /// code. What an app must be to read its owner's other apps as them
    /// (PR 16b, `job.read`).
    pub fn only_you(&self) -> bool {
        !self.beyond() && !self.with_others()
    }
}

/// `GET /api/access` (a person): who has access to each fragment they own
/// (docs/api.md, Sharing).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Access {
    pub fragments: Vec<AccessRow>,
}

/// One fragment its asker owns, and who may open it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessRow {
    pub name: String,
    pub kind: FragmentKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    /// Who may open it, and its counts, as its owner's list holds them
    /// (`None` until the fragment has sent them).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sharing: Option<Sharing>,
    /// Its agent members as the list names them (`ListedFragment::agents`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<String>,
    /// Its members but its owner, asked of the fragment when someone else
    /// may be in it or invited (`Sharing::with_others`), at most
    /// `limits::ACCESS_MEMBERS_MAX`; `None` when it was not asked (no one
    /// else is, or it is past `limits::ACCESS_ASKED_MAX` fragments asked).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub members: Option<Vec<AccessMember>>,
    /// Members past `ACCESS_MEMBERS_MAX`, not listed.
    #[serde(default, skip_serializing_if = "is_zero_u64")]
    pub more: u64,
    /// The invites waiting, when it was asked.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub invites: Vec<Invite>,
}

fn is_zero_u64(n: &u64) -> bool {
    *n == 0
}

/// A member as the access view shows them: a person by their email, an
/// agent by its name and by its owner's email (its owner reads what it
/// reads).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AccessMember {
    pub principal: String,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<IdentityKind>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    /// An agent's name: its agent fragment's label.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// An agent's title, as it shows: its agent fragment's.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub owner_email: Option<String>,
    /// A person's agents, who reach what the person does (Paul,
    /// 2026-10-13: a share is "all the pubkeys under the umbrella of this
    /// email"), each acting with at most its cap (R17).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub agents: Vec<AccessAgent>,
}

/// A member's agent, as the access view names it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AccessAgent {
    pub principal: String,
    /// Its agent fragment's label, when it was made from one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub name: Option<String>,
    /// Its agent fragment's title.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
}

/// `GET /api/fragments` (any signer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FragmentList {
    pub fragments: Vec<ListedFragment>,
    /// What a message of the signer's may carry here, which every client
    /// checks its files against before it sends them: a person's, the
    /// deployment's bound; an agent's (`?for=` too), a blob's (add-only:
    /// absent from an older platform, and from a list read inside).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub limits: Option<UploadLimits>,
}

/// The one statement of what a person's message may carry, as the
/// deployment sets it: on `GET /api/fragments` (the shell, the app) and
/// a page's hello (`fragment.me()`). A file over `uploadMaxBytes`, or
/// more files than `filesPerMessage`, is refused before it is sent.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct UploadLimits {
    /// One file's bytes (`limits::UPLOAD_MAX_BYTES_DEFAULT` unless named).
    pub upload_max_bytes: u64,
    /// `limits::FILES_PER_MESSAGE`.
    pub files_per_message: u32,
    /// One part's bytes for `fragment home files --store`, the same for
    /// every caller (person and agent alike) so a run resumed by someone
    /// else writes the same part paths (FIN-758): the deployment's person
    /// upload limit, capped at `limits::UPLOAD_MAX_BYTES_DEFAULT`.
    /// Add-only: absent from an older platform, where `--store` refuses
    /// before writing rather than risking mismatched part paths.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub store_part_bytes: Option<u64>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Member {
    /// The member's identity (an npub).
    pub principal: String,
    pub role: Role,
    /// Who granted it: the owner, or their agent for them (an invite's maker).
    pub added_by: String,
    pub added_at: i64,
    /// `person` or `agent`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub kind: Option<IdentityKind>,
    /// An agent member's owner, who reads what it reads.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub owner: Option<String>,
    /// A person member's email, as the share sheet shows it (decision
    /// 48): in `GET members` to the owner and their agent for them, and in
    /// no other list (add-only: absent from an older platform).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub email: Option<String>,
    /// On a connector bound as an agent's door, that agent's row alone: the
    /// door it is (`telegram`), while it is open (docs/api.md, "An agent's
    /// doors"). Its records relaying that agent's owner come through it, so
    /// the agent's bridge and its pages take them as its owner's words
    /// (docs/chat-records.md). Add-only: absent from an older platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub door: Option<String>,
    /// An agent member's lend here (the lend card), to its owner alone:
    /// what of theirs it may use for someone else's ask. Add-only: absent
    /// from an older platform.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub lend: Option<Lend>,
}

/// What an agent's owner lends it for someone else's ask in one place (the
/// lend card, FIN-720): working there as the one who asked, with no more
/// than their own role, is always lent; these two are the owner's to
/// choose. A place keeps each agent member's on its row, set by the
/// agent's owner; one never set is `Lend::DEFAULT`.
/// `PUT /api/f/{name}/members/{agent}/lend` sets it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Lend {
    /// The owner's credit, for paid tools (an operator's keys).
    pub spend: bool,
    /// The owner's accounts and keys: their connections, their own keys,
    /// their Vault's secrets.
    pub accounts: bool,
}

impl Lend {
    /// A place's lend until its agent's owner sets one: spend on, as
    /// before; accounts off.
    pub const DEFAULT: Lend = Lend { spend: true, accounts: false };
    /// What the owner's own ask lends: everything of theirs.
    pub const OWNER: Lend = Lend { spend: true, accounts: true };
    /// What no one's proven ask lends: nothing of the owner's.
    pub const NONE: Lend = Lend { spend: false, accounts: false };

    /// As a stored row writes it: 0 to 3.
    pub fn bits(self) -> u8 {
        u8::from(self.spend) + 2 * u8::from(self.accounts)
    }

    pub fn from_bits(bits: u8) -> Option<Lend> {
        (bits <= 3).then_some(Lend { spend: bits & 1 == 1, accounts: bits & 2 == 2 })
    }
}

/// `GET /api/f/<name>/members` (viewer).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct MemberList {
    pub members: Vec<Member>,
}

/// What an identity is (docs/cloudflare-v1.md, R15). A fragment's own key
/// stays the fragment's and is not registered. An agent has a designated
/// owner, a person.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum IdentityKind {
    Person,
    Agent,
}

impl IdentityKind {
    pub fn as_str(self) -> &'static str {
        match self {
            IdentityKind::Person => "person",
            IdentityKind::Agent => "agent",
        }
    }

    pub fn parse(s: &str) -> Option<IdentityKind> {
        match s {
            "person" => Some(IdentityKind::Person),
            "agent" => Some(IdentityKind::Agent),
            _ => None,
        }
    }
}

/// Who a key, a browser's session, or a lookup names, as the registry
/// holds them: the one description of an identity every hop shares (the
/// router's signer, a fragment's caller, a member being added).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Identity {
    /// The npub of the key it was made with (docs/cloudflare-v1.md,
    /// decision 45).
    pub id: String,
    pub kind: IdentityKind,
    /// An agent's owner.
    #[serde(default)]
    pub owner: Option<String>,
    /// An agent held below its owner (decision 36): the most it acts with
    /// anywhere. `None`: as its owner would.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub held: Option<Role>,
    /// The org whose apps they administer, as the registry answers it at
    /// their request (FIN-222: an org's admins are its apps' owner); an
    /// agent's, its owner's. `None` elsewhere (an identity a fragment makes
    /// up for a call of its own acts as no admin).
    #[serde(default, rename = "adminOf", skip_serializing_if = "Option::is_none")]
    pub admin_of: Option<String>,
}

/// One of a person's sign-ins, as their identity shows it: the email is an
/// attribute, refreshed at each sign-in and never the key.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Subject {
    /// `workos:<client id>`: the environment that vouches for it.
    pub issuer: String,
    pub email: Option<String>,
    pub linked_at: i64,
}

/// Headers only the router sets on a request it hands a fragment's
/// supervisor (the cell's `routed.rs` writes and reads them); the router
/// drops any a client sends.
pub mod routed {
    /// The fragment's full name.
    pub const NAME: &str = "x-fragment-name";
    /// The URL the request arrived on.
    pub const URL: &str = "x-fragment-url";
    /// Who is asking (JSON: the identity and the key it signed with).
    pub const SIGNED: &str = "x-fragment-signed";
    /// Who is asking a site request, not yet resolved (JSON: the key a
    /// signature was verified for, or the origin's session token).
    pub const CREDENTIAL: &str = "x-fragment-credential";
    pub const ALL: [&str; 4] = [NAME, URL, SIGNED, CREDENTIAL];
}

/// `POST /api/identities`: register an agent the signer owns, with a key
/// proof by the agent's key. People come from sign-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct Register {
    pub kind: IdentityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub proof: Option<String>,
}

/// `POST /api/identities/<id>/keys`: a key proof by the key to add.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct AddKey {
    pub proof: String,
}

/// `POST <platform>/cli/begin`'s answer (signed by a new key, which no one
/// holds yet): the code its person types at `url`, a page signed in to the
/// platform, by `expires_at` (ms), once.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CliCode {
    /// As shown: `WDJB-MJHT`.
    pub code: String,
    pub url: String,
    pub expires_at: i64,
}

/// One of an identity's keys, live or revoked (docs/api.md, Identities).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct KeyView {
    pub npub: String,
    /// When it was added, in ms.
    pub added_at: i64,
    /// The identity that added it.
    pub added_by: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub revoked_at: Option<i64>,
    /// The place whose key it is (docs/api.md, "Places"), by its origin:
    /// a private home of its person's, paired with no page between. A
    /// CLI's, an app's or an agent's names none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub place: Option<String>,
    /// What its holder is called, where the platform knows: an MCP
    /// client's connection, by the client's name and the host it sends
    /// its person back to (docs/api.md, "Connecting an MCP client").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub label: Option<String>,
    /// A live connection's: whether its person let it change things.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub writes: Option<bool>,
}

/// An identity as it, or its owner, sees it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct IdentityView {
    /// The npub of the key it was made with, which names it for good: a
    /// key added later (`keys`) signs as this identity, under this name
    /// (the live socket's `principal`).
    pub id: String,
    pub kind: IdentityKind,
    /// An agent's owner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub owner: Option<String>,
    /// A person's email: their latest sign-in's, verified (decision 45).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub email: Option<String>,
    /// Where a person's picture is served (`/api/identities/<npub>/picture`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub picture: Option<String>,
    pub created_at: i64,
    /// Its keys, live and revoked, the oldest first.
    pub keys: Vec<KeyView>,
    /// A person's agents, by id.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub agents: Vec<String>,
    /// A person's sign-ins.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub subjects: Vec<Subject>,
    /// Whether this answer made it (a registration's replay answers false).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub created: Option<bool>,
    /// `true` on a person's own `GET /api/identities/me` when they may put
    /// an agent on the platform (docs/cloudflare-v1.md, decision 15): one of
    /// the deployment's operators, while it runs agents there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub platform_agents: Option<bool>,
    /// On a person's own `GET /api/identities/me`, their private home,
    /// when the deployment lists one for them (docs/api.md, "A private
    /// agent"): where the shell frames it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub private_home: Option<PrivateHome>,
    /// On a person's own `GET /api/identities/me`, their other places
    /// (docs/api.md, "Places"): each private home the deployment lists for
    /// them, and whether its key is paired. None listed, none named.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub places: Vec<PlaceView>,
    /// On a person's own `GET /api/identities/me`, the messengers they may
    /// set up for their agents here (docs/api.md, "An agent's doors"): each
    /// a connector template's id (`simplex`, `telegram`, `slack`) that the
    /// deployment's connectors allow and it runs
    /// (`fragment_core::connectors::Policy::offered`); `[]` when none.
    /// Absent from a release before it, whose Settings offered all three.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub messengers: Option<Vec<String>>,
}

/// One of a person's other places, as their own view names it: its
/// origin, and the key it acts here with once paired (an npub: revoking
/// it unpairs the place), none until then.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceView {
    pub origin: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub key: Option<String>,
}

/// `POST /api/places/pair`'s body (docs/api.md, "Places"): the ticket
/// this deployment sent the place's page, redeemed signed by the key it
/// names.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PairPlace {
    pub ticket: String,
}

/// `POST /api/places/pair`'s answer: whose the key is now, as which
/// place's.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlacePaired {
    pub identity: String,
    pub origin: String,
}

/// `GET /api/places/key`'s answer, at a private home, to its owner's
/// session alone (docs/api.md, "Places"): the platform the home is theirs
/// at (`platform`, its origin), where its fragments are (`fragments`, an
/// origin with `{name}`), whose the home is (`email`, as that platform's
/// account names them), and the key the home keeps for them there, sealed
/// (`key`, its npub), and whether that platform took it (`paired`).
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceKey {
    pub platform: String,
    pub fragments: String,
    pub email: String,
    pub key: String,
    pub paired: bool,
}

/// `POST /api/places/sign`'s body: one call of the shell's to the home's
/// platform, to sign with the home's key: its method, its URL in full (on
/// that platform), and its body's SHA-256 (64 hex), when it sends one.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct PlaceSign {
    pub method: String,
    pub url: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub payload: Option<String>,
}

/// `POST /api/places/sign`'s answer: the call's `Authorization`, a NIP-98
/// signature by the home's key, good for a minute.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PlaceSigned {
    pub authorization: String,
}

/// `POST /api/fragments/watch/ticket`'s answer: a one-use ticket that
/// opens the signer's live list (`GET /api/fragments/watch?ticket=`)
/// from their place's page, which a browser's socket cannot sign.
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WatchTicket {
    pub ticket: String,
    pub expires_at: i64,
}

/// A person's private home, as their own view names it: its origin, which
/// the shell frames (and its page lets frame it).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct PrivateHome {
    pub origin: String,
}

/// `POST /api/admin/private-agent`'s answer (docs/api.md, "A private
/// agent"): where the browser goes, the person's own invite at their home
/// (`invited`), or, for an email with an account there, the home itself,
/// to sign in.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PrivateAgent {
    pub url: String,
    pub invited: bool,
}

/// `PUT /api/f/<name>/members/<npub>` (owner)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
#[serde(rename_all = "camelCase")]
pub struct SetRole {
    pub role: Role,
}

/// `POST /api/f/<name>/invites` (owner): share with whoever signs in as
/// `email` (decision 48).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, rename_all = "camelCase")]
pub struct CreateInvite {
    pub email: String,
    pub role: Role,
}

/// An invite waiting on an email: whoever signs in as it, and accepts it,
/// becomes a member at its role.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Invite {
    pub email: String,
    pub role: Role,
    pub expires_at: i64,
    pub created_by: String,
}

/// The answer to `POST /api/f/<name>/invites`: the invite, mailed, waiting
/// on its person's yes. `Member` is what it answered before invites waited
/// for one (the person who held the email, a member at once): no invite
/// answers it now, and clients still read it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Shared {
    Member(Member),
    Invited(Invite),
}

/// `GET /api/invites` (a person): the invites waiting on the emails they
/// sign in with, theirs to accept or decline, the soonest to run out
/// first.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InvitesWaiting {
    pub invites: Vec<WaitingInvite>,
}

/// An invite waiting on an email of the asker's: the fragment, the role
/// it grants, what it was called as it was sent, who shared it (their
/// email; null when no one signs in as them now), the email it waits on,
/// and when it runs out. The cell answers it as its registry reads it
/// (cell/src/registry/invites.rs `waiting_for`, which names each column
/// as this names its field), not through this type.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WaitingInvite {
    pub fragment: String,
    pub role: Role,
    pub title: String,
    #[serde(default)]
    pub from: Option<String>,
    pub email: String,
    pub expires_at: i64,
}

/// The answer to `POST /api/invites/<fragment>/accept`: the role they
/// hold there now (a stronger one they held already is kept), and the
/// fragment's page, which a client opens (FIN-458: an action's answer may
/// name a page to open). Add-only: an answer from before it names none.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InviteAccepted {
    pub fragment: String,
    pub role: Role,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub open: Option<String>,
}

/// `GET /api/f/<name>/invites` (owner): the invites waiting.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct InviteList {
    pub invites: Vec<Invite>,
}

/// The answer to `POST /api/f/<name>/rotate` (owner): the tokens as they
/// are now, and which of them this rotation renewed.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Rotated {
    pub inbox_token: String,
    pub view_token: String,
    /// The scopes renewed: `inbox`, `view`.
    pub rotated: Vec<String>,
}

/// `PUT /api/f/<name>/secrets/<KEY>` (editor): a secret's value and the
/// hosts it may go to, always together. Its hosts change only with its
/// value, so no editor widens where a value goes without holding it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PutSecret {
    pub value: String,
    /// At least one, at most `SECRET_HOSTS_MAX`, each as a URL names it
    /// (`fragment_core::secrets::secret_host`).
    pub hosts: Vec<String>,
}

/// A secret as `GET /api/f/<name>/secrets` (editor) shows it: its name and
/// where it may go. Values never leave.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretInfo {
    pub name: String,
    /// Empty for one set before secrets named hosts: it fills nowhere.
    pub hosts: Vec<String>,
}

/// `GET /api/f/<name>/secrets` (editor), by name.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SecretList {
    pub secrets: Vec<SecretInfo>,
}

/// `PUT /api/f/<name>/grants` (owner, in person): grant this fragment's jobs
/// permission to invoke `op` on `target` as this fragment's owner, while this
/// fragment remains theirs alone (`only_you`, never written by others, not
/// unmade). Checked live at use time.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PutCallGrant {
    pub target: String,
    pub op: String,
}

/// One granted cross-fragment operation call (`GET /api/f/<name>/grants`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CallGrant {
    pub target: String,
    pub op: String,
    pub granted_by: String,
    pub granted_at: i64,
}

/// `GET /api/f/<name>/grants` (viewer), ordered by `(target, op)`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CallGrantList {
    pub grants: Vec<CallGrant>,
}

/// `DELETE /api/f/<name>/grants/<target>/<op>` (owner, in person).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct CallGrantRemoved {
    pub ok: bool,
    pub target: String,
    pub op: String,
}

/// `PUT /api/f/<name>/visibility` (owner)
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetVisibility {
    pub visibility: Visibility,
}

/// The refs a fragment's git has that the platform follows (its pins).
pub const PINNED_REFS: [&str; 2] = ["main", "live"];

/// `POST /api/f/<name>/refresh`'s body: the ref its writer moved, which is
/// all the platform reads again (a sync moved main, a rollback live).
/// Without one (an older CLI's `{}`, or no body), both.
#[derive(Debug, Default, Clone, PartialEq, Serialize, Deserialize)]
pub struct Refresh {
    #[serde(rename = "ref", default, skip_serializing_if = "Option::is_none")]
    pub moved: Option<String>,
}

impl Refresh {
    /// The refs a refresh with this body reads again. A body that names
    /// no ref, or is not one (the route once read none), reads both; a ref
    /// the platform does not pin is refused.
    pub fn refs_of(body: &[u8]) -> Result<Vec<&'static str>, String> {
        let asked: Refresh = serde_json::from_slice(body).unwrap_or_default();
        match asked.moved.as_deref() {
            None => Ok(PINNED_REFS.to_vec()),
            Some(r) => PINNED_REFS.iter().find(|p| **p == r).map(|p| vec![*p]).ok_or_else(|| format!("ref is main or live, not {r:?}")),
        }
    }
}

/// `GET /api/f/<name>/storage-token` (an editor and up: `git:read` +
/// `git:write`), or with `?access=read` (a member, viewer and up:
/// `git:read` alone): a code.storage JWT scoped to this fragment's repo.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct StorageToken {
    pub token: String,
    pub repo: String,
    pub api: String,
    pub expires_at: i64,
    /// Whether it writes (`git:write`). A host before `?access=read`
    /// named none, and minted only writers' tokens.
    #[serde(default = "StorageToken::writes")]
    pub write: bool,
}

impl StorageToken {
    fn writes() -> bool {
        true
    }
}

/// What a storage token is asked for: `?access=read` asks for one that
/// only reads; none, for one that writes too.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StorageAccess {
    Write,
    Read,
}

impl StorageAccess {
    /// The query's `access`: none or `read`.
    pub fn parse(access: Option<&str>) -> Result<StorageAccess, String> {
        match access {
            None => Ok(StorageAccess::Write),
            Some("read") => Ok(StorageAccess::Read),
            Some(other) => Err(format!("access is read, or left out for a token that writes too, not {other:?}")),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "snake_case")]
pub enum OpKind {
    Query,
    Mutation,
    /// Runs as a Workflow, one durable step at a time.
    Job,
}

impl OpKind {
    pub fn as_str(self) -> &'static str {
        match self {
            OpKind::Query => "query",
            OpKind::Mutation => "mutation",
            OpKind::Job => "job",
        }
    }

    pub fn parse(s: &str) -> Option<OpKind> {
        [OpKind::Query, OpKind::Mutation, OpKind::Job].into_iter().find(|k| k.as_str() == s)
    }
}

/// An operation as `fragment.json` declares it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OpDecl {
    pub kind: OpKind,
    /// The weakest role that may call it.
    pub role: Role,
    /// Its input's JSON Schema (the supported subset); also its tool schema.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub input: Option<Value>,
    /// What it answers, a JSON Schema in the subset `input` takes (MCP's
    /// `outputSchema`; a query's or a mutation's alone): every answer is
    /// checked against it, and one it does not admit is refused
    /// (`app_failed`, reason `output_mismatch`), never passed on. None
    /// when the manifest declares none, and then absent from the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub output: Option<Value>,
    /// A mutation whose calls leave no ledger row (`"ephemeral": true`):
    /// no replay (the same id runs again) and no effects (docs/api.md, Apps).
    #[serde(default, skip_serializing_if = "is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub ephemeral: bool,
    /// What it does, in plain text, for a person or an agent choosing it
    /// (1 to `limits::OP_DESCRIPTION_MAX_CHARS` characters). None when the
    /// manifest gives none, and then absent from the wire.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub description: Option<String>,
}

/// A channel as `fragment.json` declares it (app channels), or a built-in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ChannelDecl {
    /// The weakest role that may read it.
    pub read: Role,
    /// The weakest role that may post to it (the platform appends the
    /// record: no app code runs); never weaker than `read`. `None`: the
    /// channel takes no posts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post: Option<Role>,
    /// Only a signed-in poster's post is appended (`"signedIn": true`): an
    /// anonymous visitor holding the `post` role is refused (401).
    #[serde(default, rename = "signedIn", skip_serializing_if = "std::ops::Not::not")]
    pub signed_in: bool,
    /// Only this kind of member posts (`"from": "agent"`): a poster who is
    /// no member of the fragment, a member of the other kind, or an agent
    /// acting for someone is refused (403), and an app publishes nothing
    /// there (a mutation's effect or a job step names whoever called it:
    /// `effects::check_record`), so a record there is that kind's own (a
    /// chat's `work`: its agents' steps, never a person's forgery of one).
    /// The same fact a channel trigger's `from` reads.
    /// `None`: whoever holds the `post` role.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<IdentityKind>,
    /// Its members' lists show each member's newest record of these kinds
    /// about each `ref`, a record with none being about its channel
    /// (`"listed": {"kinds": [...], "fields": [...]}`): what a chat's agents
    /// are doing, on their people's rows. The platform never reads what a
    /// kind means: it is the template's. `None`: nothing is listed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub listed: Option<ListedDecl>,
    /// Kinds of record it keeps each poster's newest of (`"newest":
    /// [...]`), which one read answers (`GET …/channels/{c}/newest`): the
    /// latest state each poster says, found however far back it was said
    /// (a chat's agents' helpers working). A kind is a body's `kind`, as
    /// for `listed`; nothing goes to its members' lists. Empty: none kept.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub newest: Vec<String>,
}

/// A channel's `listed`: the kinds of record whose newest, each member's
/// about each `ref` (a record with none is about its channel), its
/// members' lists show, and the fields of its body they carry. A
/// record's kind here is its body's `kind` (a string), as a template
/// writes it (a post's record kind is always `message`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct ListedDecl {
    /// 1 to `limits::LISTED_KINDS_MAX`, each `valid_listed_kind`, no repeats.
    pub kinds: Vec<String>,
    /// At most `limits::LISTED_FIELDS_MAX`, each `valid_listed_field`, no
    /// repeats; a body's field that is no string is left out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = [])))]
    pub fields: Vec<String>,
}

/// A listed record as a person's list carries it (`ListedFragment.listed`):
/// a member's newest record of a kind its channel lists, sent to the lists
/// of the members whose role may read that channel, and to no one else's.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ListedRecord {
    pub channel: String,
    /// Who posted it: a member of the fragment.
    pub principal: String,
    /// Its body's `kind`.
    pub kind: String,
    /// Its body's listed fields that are strings, each cut to
    /// `limits::LISTED_VALUE_MAX_CHARS` characters.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = {})))]
    pub fields: std::collections::BTreeMap<String, String>,
    /// When it was posted (ms); a poster who posts the same again moves it
    /// at most `limits::LISTED_FRESH_MS` behind.
    pub at: i64,
    /// Its place in its channel, which an answer to it names (docs/api.md,
    /// "Questions and answers"): the record whose words these are. None
    /// from a fragment before it sent one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub seq: Option<i64>,
    /// The role that reads its channel, so a list read for someone else
    /// (an agent's, for its owner) carries only what its reader's own role
    /// reads there (`fragment_core::listed::for_role`). None from a fragment
    /// before it sent one, which such a read never carries.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub read: Option<Role>,
}

/// A listed kind: `^[A-Za-z0-9._-]{1,64}$` (a chat's `turn.start`).
pub fn valid_listed_kind(kind: &str) -> bool {
    !kind.is_empty() && kind.len() <= 64 && kind.bytes().all(|c| c.is_ascii_alphanumeric() || b"._-".contains(&c))
}

/// A listed field: `^[A-Za-z][A-Za-z0-9_]{0,31}$`, and never `kind`, which
/// every listed record names already.
pub fn valid_listed_field(field: &str) -> bool {
    let b = field.as_bytes();
    !b.is_empty() && b.len() <= 32 && b[0].is_ascii_alphabetic() && b.iter().all(|c| c.is_ascii_alphanumeric() || *c == b'_') && field != "kind"
}

/// Who wrote a record, as the platform stamps it as it appends one, never
/// as its caller says (FIN-615): its principal is whom it was written as,
/// and this is what wrote the words. Only a person's or an agent's own post
/// is its principal's own words.
///
/// Open (`x-fragment-open`, docs/wire): an author this build does not know
/// reads as `Other`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[cfg_attr(feature = "schema", schemars(extend("x-fragment-open" = true)))]
#[serde(rename_all = "snake_case")]
pub enum Author {
    /// A person's post, signed or in their session (an anonymous visitor's
    /// too).
    Person,
    /// An agent's post, as itself or for its owner.
    Agent,
    /// App code: a mutation's effect or a job's step, in a fragment that
    /// runs its author's own code. It speaks for no one: its principal is
    /// whoever called the code, not who chose the words.
    Code,
    /// The platform: its own records (`events`, `ops`, a schedule firing),
    /// and what a release's code writes (a blessed template, unforked).
    Platform,
    /// A door: a relay its owner opened (a connector's release code, a
    /// door's signed post), or a delivery to the fragment's inbox.
    Door,
    /// An author this build does not know, which a newer platform names:
    /// read as this so that one new author breaks no shipped CLI or pinned
    /// image. Never written. Last: serde's `other` must be.
    #[serde(other)]
    Other,
}

impl Author {
    pub fn as_str(self) -> &'static str {
        match self {
            Author::Person => "person",
            Author::Agent => "agent",
            Author::Code => "code",
            Author::Platform => "platform",
            Author::Door => "door",
            Author::Other => "other",
        }
    }

    /// An author the platform writes, by its stored name: never `Other`.
    pub fn parse(s: &str) -> Option<Author> {
        match s {
            "person" => Some(Author::Person),
            "agent" => Some(Author::Agent),
            "code" => Some(Author::Code),
            "platform" => Some(Author::Platform),
            "door" => Some(Author::Door),
            _ => None,
        }
    }
}

/// One record in a channel. Records are appended by the platform (`events`,
/// `ops`, and posts to a channel its fragment.json declares postable) or by
/// mutations' effects (app channels), never by a client's own hand.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChannelRecord {
    pub channel: String,
    pub seq: i64,
    pub at: i64,
    /// npub, `anon:…`, or `platform`
    pub principal: String,
    /// Who wrote it, as the platform stamped it as it appended it. Absent
    /// on a record stored before the stamp, which reads as it did.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub author: Option<Author>,
    pub kind: String,
    /// The JSON text the cell stored, passed through as it is: the cell
    /// neither parses a body it just wrote nor one it reads back.
    pub body: Box<RawValue>,
    /// Whose ask the platform wrote it for, when it wrote it for someone: a
    /// schedule's fire, its maker's (FIN-720). Absent on any other record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub asker: Option<String>,
    /// The schedule id that fired this record (`record_schedules.id`; FIN-1081),
    /// stamped only on platform-appended schedule fires. Absent on all other records.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub schedule: Option<i64>,
    /// Proof that its asker asked the agent reading it (docs/api.md, "Who
    /// asked: mandates"): on a channel read by an agent member as itself,
    /// a record a person wrote to it (or a door relayed for them, or a
    /// schedule fired for them) carries one, which its calls carry in
    /// place of `for`. Absent elsewhere.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub mandate: Option<String>,
}

/// `POST /api/f/<name>/channels/<channel>` (the channel's `post` role): a
/// record the platform appends as the poster. `id` is the poster's own
/// (`^[A-Za-z0-9._:-]{1,128}$`): the same id with the same body answers the
/// record it appended and appends nothing; with another body it is 409.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PostRecord {
    pub id: String,
    /// At most `limits::RECORD_BODY_MAX_BYTES` of JSON.
    pub body: Value,
}

/// `PUT /api/f/<name>/channels/<channel>/draft`, by whoever may post
/// there: a record not written yet, as it is written (a reply as it
/// streams), shown to the channel's readers live and never stored (a
/// `draft` frame on `__live`); `text: null` stops it. The record its poster
/// then writes with the same `turn` replaces it on a page.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PutDraft {
    pub turn: String,
    /// At most `limits::RECORD_BODY_MAX_BYTES`.
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub text: Option<String>,
}

/// `POST /api/f/<name>/channels/<channel>/held`: the post ids (each one a
/// `PostRecord::id`) the asker wonders whether it posted there, at most
/// `limits::HELD_IDS_MAX`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct PostsHeldAsk {
    pub ids: Vec<String>,
}

/// Its answer: those of them the channel holds as the asker's own posts,
/// in the order asked. It never answers of another poster's.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct PostsHeld {
    pub held: Vec<String>,
}

/// A post's answer: the record, and whether this id had posted it before.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct Posted {
    pub record: ChannelRecord,
    pub replayed: bool,
}

/// The kind of every posted record (a mutation's publish names its own).
pub const POST_KIND: &str = "message";

/// `GET /api/f/<name>/channels` (a viewer): the fragment's channels, the
/// built-ins (`events`, `ops`, `inbox`) first, then the app's. `join`: with
/// `?joined=<channel>`, where a person's own membership starts reading that
/// channel (docs/api.md, Channels), when the platform knows it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChannelList {
    pub channels: Vec<ChannelListed>,
    /// None without `?joined=`, or when the platform knows no start.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub join: Option<ChannelJoin>,
}

/// `GET /api/f/<name>/files` (a viewer): the fragment's files at main, in
/// path order, and beneath them a blessed template's data from the release
/// (`release`), which the fragment holds no file of its own at.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct FileList {
    /// Main's commit they are listed at; null before its first.
    #[serde(rename = "ref")]
    pub at: Option<String>,
    pub files: Vec<ListedFile>,
}

/// One of a fragment's files as `GET /api/f/<name>/files` lists it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ListedFile {
    /// A relative repo path.
    pub path: String,
    /// Its bytes' length: a blob's, never its pointer's.
    pub size: u64,
    /// Its git mode (`100644`, `100755`, `120000`).
    pub mode: String,
    /// The commit that last changed it at main, which with its path names
    /// its bytes; a release's data file's is `release:` and the first 24 hex
    /// of its SHA-256.
    pub last_commit_sha: String,
    /// One of the fragment's own organs (`fragment.json`, `app.mjs`, a
    /// dotfile, `lib/`…), which its pages never serve
    /// (`fragment_core::site::is_machinery`).
    pub machinery: bool,
    /// Its bytes are a blob (docs/api.md, Blobs): git holds a pointer.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub blob: bool,
    /// A blob's SHA-256, lower-case hex.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub sha256: Option<String>,
    /// A blessed template's data, from the release, not the fragment's git.
    #[serde(default, skip_serializing_if = "crate::is_default")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = false)))]
    pub release: bool,
}

/// A channel as its fragment lists it: its declaration's rules
/// (`ChannelDecl`, each null where it declares none) and its newest seq.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ChannelListed {
    pub name: String,
    /// The weakest role that may read its records: the caller reads them
    /// when their role is at least this one (`Role` is ordered).
    pub read: Role,
    /// The weakest role that may post to it; null: it takes no posts.
    pub post: Option<Role>,
    /// Only a signed-in poster's post is appended.
    pub signed_in: bool,
    /// Only this kind of member posts; null: whoever holds `post`.
    pub from: Option<IdentityKind>,
    /// What its members' lists show of it; null: nothing.
    pub listed: Option<ListedDecl>,
    /// Its newest record's seq; 0 while it has none.
    pub seq: i64,
}

/// Where a person's own direct membership starts reading a channel: the
/// first subscription reads after `after`, the last seq at their join.
/// Progress saved for the same fragment's life (`fragment`, its npub),
/// person, channel and `version` resumes; `version` grows when they join
/// again and stays on a role change. It grants nothing: reads still check.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChannelJoin {
    pub fragment: String,
    /// The person's npub.
    pub principal: String,
    pub role: Role,
    pub version: i64,
    pub channel: String,
    pub after: i64,
}

/// `GET /api/f/<name>/channels/<channel>?after=` (the channel's reader):
/// A page in ascending seq order. `next` is its last seq for a forward
/// read, its first seq for a backwards read, or the input cursor if empty.
/// `more`: whether the channel holds records past the page in the
/// direction read (added 2026-11; absent from older releases' pages).
// no PartialEq: a record's body is raw JSON text (compare the JSON instead)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChannelPage {
    pub channel: String,
    pub records: Vec<ChannelRecord>,
    /// The next page's cursor: `after` it reading forward, `before` it
    /// reading back.
    pub next: i64,
    /// Whether records remain past the page in the direction read: a page
    /// cut short by its bytes (`limits::CHANNEL_HTTP_PAGE_MAX_BYTES`) says
    /// so here, so it is not read as the last.
    #[serde(default)]
    pub more: bool,
}

/// `GET /api/f/<name>/channels/<channel>/newest` (the channel's reader):
/// each poster's newest record of each kind the channel keeps the newest
/// of (`ChannelDecl::newest`), the newest first, at most
/// `limits::NEWEST_KEPT_MAX`. A record the channel no longer keeps (past
/// its retention) is none; a channel that keeps no kind answers none.
// no PartialEq: a record's body is raw JSON text (compare the JSON instead)
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ChannelNewest {
    pub channel: String,
    pub records: Vec<ChannelRecord>,
}

const _: () = assert!(limits::NEWEST_KEPT_MAX * limits::RECORD_BODY_MAX_BYTES < limits::CHANNEL_HTTP_PAGE_MAX_BYTES, "a newest read fits one page's bytes");

/// What a subscription's URL receives (`POST`, unsigned: the URL is the
/// subscriber's capability): one new record of the channel it follows.
#[derive(Debug, Clone, Serialize)]
pub struct Delivery {
    #[serde(rename = "type")]
    pub kind: DeliveryType,
    pub fragment: String,
    pub channel: String,
    pub record: ChannelRecord,
}

/// The kinds of `Delivery` (one so far).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum DeliveryType {
    Record,
}

/// Channel names: `^[a-z][a-z0-9_-]{0,63}$`.
pub fn valid_channel_name(name: &str) -> bool {
    let b = name.as_bytes();
    !b.is_empty() && b.len() <= 64 && b[0].is_ascii_lowercase() && b.iter().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == b'_' || *c == b'-')
}

/// The channels every fragment has.
pub const BUILTIN_CHANNELS: [&str; 3] = ["events", "ops", "inbox"];

/// What starts a triggered run, as `fragment.json`'s `triggers` declares it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum TriggerOn {
    /// A five-field schedule, UTC.
    Cron(String),
    /// Each record appended to this channel (`inbox`, or an app channel).
    Channel(String),
    /// A move of `main` that changes a path matching this pattern.
    Files(String),
    /// Each install of new code: a deploy that moves `live`, or a blessed
    /// template's changed release re-installed. Always `true` (the
    /// manifest refuses any other value).
    Installed(bool),
    /// The fragment's object waking for someone: the first request of its
    /// activation that a person or an agent made, never an alarm or the
    /// platform's own. At most once per activation. Always `true`.
    Woke(bool),
}

impl TriggerOn {
    /// What starts it, and on what: `("cron", schedule)`, `("channel",
    /// channel)`, `("files", pattern)`, `("installed", "")` or `("woke",
    /// "")`; the names are its wire keys.
    pub fn parts(&self) -> (&'static str, &str) {
        match self {
            TriggerOn::Cron(c) => ("cron", c),
            TriggerOn::Channel(c) => ("channel", c),
            TriggerOn::Files(f) => ("files", f),
            TriggerOn::Installed(_) => ("installed", ""),
            TriggerOn::Woke(_) => ("woke", ""),
        }
    }

    pub fn from_parts(kind: &str, target: String) -> Option<TriggerOn> {
        match kind {
            "cron" => Some(TriggerOn::Cron(target)),
            "channel" => Some(TriggerOn::Channel(target)),
            "files" => Some(TriggerOn::Files(target)),
            "installed" => Some(TriggerOn::Installed(true)),
            "woke" => Some(TriggerOn::Woke(true)),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct TriggerDecl {
    #[serde(flatten)]
    pub on: TriggerOn,
    /// The operation it runs (a mutation or a job).
    pub run: String,
    /// A channel trigger's posters: only a record posted by a member of
    /// this kind starts a run (a chat's agents' replies: `"from":
    /// "agent"`). None: every record.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub from: Option<IdentityKind>,
    /// A channel trigger's kinds of record: only a record whose body's
    /// `kind` is one of these starts a run (a chat's agents' questions:
    /// `"kinds": ["turn.prompt"]` on `work`), at most
    /// `limits::TRIGGER_KINDS_MAX`, each `valid_listed_kind`. Empty: every
    /// record.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub kinds: Vec<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RunStatus {
    /// Recorded; its Workflow is being started.
    Queued,
    Running,
    Succeeded,
    /// Failed after its retries: kept for a replay.
    Held,
    /// Not started: its operation was paused, or the chain was too deep.
    Blocked,
}

impl RunStatus {
    pub fn as_str(self) -> &'static str {
        match self {
            RunStatus::Queued => "queued",
            RunStatus::Running => "running",
            RunStatus::Succeeded => "succeeded",
            RunStatus::Held => "held",
            RunStatus::Blocked => "blocked",
        }
    }

    pub fn parse(s: &str) -> Option<RunStatus> {
        [RunStatus::Queued, RunStatus::Running, RunStatus::Succeeded, RunStatus::Held, RunStatus::Blocked].into_iter().find(|r| r.as_str() == s)
    }
}

/// How a run started: someone's call, another run's step, or a trigger.
///
/// This release tolerates what the next writes: a `via` it does not know
/// (a trigger kind a later release added, read after a rollback, or by an
/// older CLI) is `Unknown`, shown as written and taken as a trigger's, so
/// a new kind needs no forward-only step (FIN-328's needed one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "String", into = "String")]
pub enum Via {
    Call,
    /// A step of another run called it (`trigger` names the parent run).
    Job,
    Cron,
    Channel,
    Files,
    Installed,
    Woke,
    Unknown(String),
}

impl Via {
    const KNOWN: [Via; 7] = [Via::Call, Via::Job, Via::Cron, Via::Channel, Via::Files, Via::Installed, Via::Woke];

    pub fn as_str(&self) -> &str {
        match self {
            Via::Call => "call",
            Via::Job => "job",
            Via::Cron => "cron",
            Via::Channel => "channel",
            Via::Files => "files",
            Via::Installed => "installed",
            Via::Woke => "woke",
            Via::Unknown(s) => s,
        }
    }

    /// Started by a trigger: these runs act as the fragment, pause with
    /// their operation, and count toward its hourly ceiling. One this
    /// release does not know is a trigger's: calls and jobs are known.
    pub fn triggered(&self) -> bool {
        !matches!(self, Via::Call | Via::Job)
    }
}

impl From<String> for Via {
    fn from(s: String) -> Via {
        Via::KNOWN.into_iter().find(|v| v.as_str() == s).unwrap_or(Via::Unknown(s))
    }
}

impl From<Via> for String {
    fn from(v: Via) -> String {
        v.as_str().to_string()
    }
}

/// One run of an operation: a job, or a triggered mutation (`GET /api/f/<name>/runs`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub id: i64,
    pub op: String,
    pub via: Via,
    /// The cron schedule, channel, file pattern, or parent run.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trigger: Option<String>,
    pub principal: String,
    pub status: RunStatus,
    pub attempt: u32,
    pub depth: u32,
    pub created_at: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub finished_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// Only when one run is read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub input: Option<Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output: Option<Value>,
    /// What its paid steps were charged on the ledger that paid (micro-dollars).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cost_micros: Option<i64>,
    /// Its input and error are withheld from this reader: they may hold
    /// the record that started it (`via: channel`), of a channel the
    /// reader's role may not read, or one no longer declared.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub withheld: bool,
}

/// `GET /api/f/<name>/runs` (viewer): newest first, how many runs are in
/// each status (`queued`, `running`, …), and the operations whose triggers
/// are paused.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunList {
    pub runs: Vec<Run>,
    pub counts: std::collections::BTreeMap<String, u64>,
    pub paused: Vec<String>,
}

/// `POST /api/f/<name>/pause` (editor): triggers stop starting runs of
/// `op`; calls still work.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct SetPaused {
    pub op: String,
    pub paused: bool,
}

/// Optional generic pre-fire guard on a scheduled record (`AddSchedule.when`,
/// `Schedule.when`): before a tick appends its record, the platform runs
/// read-only query `op` on `fragment` (or this fragment when omitted) as the
/// schedule's asker, and fires only when `field` in the query's JSON answer is
/// truthy (`true`, a finite number > 0, or a non-empty string, array, or object).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct ScheduleWhen {
    /// Target fragment (`<label>--<suffix>`). Omit to query this fragment itself.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub fragment: Option<String>,
    /// Declared `query` operation on the target fragment.
    pub op: String,
    /// Optional JSON object passed as input to the query (defaults to `{}`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub input: Option<Value>,
    /// Dotted JSON field path in the query result (e.g. `"pending"` or `"counts.due"`).
    pub field: String,
}

/// `POST /api/f/<name>/schedules` (editor): a scheduled record (docs/api.md,
/// "Scheduled records"): at each minute `cron` names (UTC), the fragment
/// appends `record` to its channel `channel`, as itself (when `when`, if set,
/// matches).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct AddSchedule {
    pub cron: String,
    pub channel: String,
    pub record: Value,
    /// Optional pre-fire query guard evaluated as the schedule's asker.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub when: Option<ScheduleWhen>,
}

fn deserialize_some_value<'de, D>(deserializer: D) -> Result<Option<Value>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Value::deserialize(deserializer).map(Some)
}

/// `PUT /api/f/<name>/schedules/<id>` (editor): update a schedule's pause
/// state, cron, channel, and/or record in place (at least one field must be named).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetSchedule {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub paused: Option<bool>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cron: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub channel: Option<String>,
    #[serde(default, deserialize_with = "deserialize_some_value", skip_serializing_if = "Option::is_none")]
    pub record: Option<Value>,
    /// Optional optimistic-concurrency guard: when set, the server rejects the
    /// update with `409 Conflict` if the stored record no longer matches.
    #[serde(default, deserialize_with = "deserialize_some_value", skip_serializing_if = "Option::is_none")]
    pub if_record: Option<Value>,
}

/// `POST /api/f/<name>/schedules/<id>/fire` (editor): trigger a scheduled
/// record immediately outside its regular cron tick.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct FireSchedule {
    /// When true, bypass the `when.field` truthiness check while still
    /// enforcing live target access and role checks.
    #[serde(default)]
    pub force: bool,
}

/// A scheduled record, as a fragment's viewers read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub id: i64,
    pub cron: String,
    /// Its schedule in words (`fragment_core::schedule::said`).
    pub said: String,
    pub channel: String,
    /// The record's body each fire appends.
    pub record: Value,
    /// Optional pre-fire query guard, when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub when: Option<ScheduleWhen>,
    /// Who added it (an editor).
    pub created_by: String,
    pub created_at: i64,
    pub paused: bool,
    /// When it fires next (ms since the epoch); none while paused.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub next_at: Option<i64>,
    /// When it last fired; none before its first.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub last_at: Option<i64>,
}

/// `GET /api/f/<name>/schedules` (viewer): oldest first.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleList {
    pub schedules: Vec<Schedule>,
}

/// An add's answer: the schedule, and whether the same one was there
/// already (the same cron, channel, record, and `when` guard: added again,
/// it is that one).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleAdded {
    pub schedule: Schedule,
    pub replayed: bool,
}

/// `PUT /api/f/<name>/schedules/<id>` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleUpdated {
    pub schedule: Schedule,
}

/// `DELETE /api/f/<name>/schedules/<id>` answer.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleRemoved {
    pub ok: bool,
    pub removed: i64,
}

/// `POST /api/f/<name>/schedules/<id>/fire` answer.
#[derive(Debug, Clone, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct ScheduleFired {
    pub fired: bool,
    pub skipped: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    #[cfg_attr(feature = "schema", schemars(extend("default" = null)))]
    pub record: Option<ChannelRecord>,
    pub schedule: Schedule,
}

/// What a comment points at on a fragment's page (docs/api.md, Comments):
/// the element its author picked, as the page's own picker described it
/// (cell/comments.mjs). For agents: the shell shows the note and its pin,
/// not these. The page's code can say anything here, so it is a hint for
/// whoever acts on the comment, never a grant.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct CommentTarget {
    /// The page's path, from its root (`/`, `/settings.html`).
    pub path: String,
    /// A CSS selector that found the element as it was picked.
    pub selector: String,
    /// Its tag, lower case (`button`); none from an agent naming it by
    /// selector alone (`fragment comment add --on`).
    #[serde(default)]
    pub tag: String,
    /// The start of its visible text.
    #[serde(default)]
    pub text: String,
    /// The start of its HTML.
    #[serde(default)]
    pub html: String,
    /// Its size on screen, in CSS pixels.
    /// None (0) from an agent naming it by selector alone.
    #[serde(default)]
    pub width: u32,
    #[serde(default)]
    pub height: u32,
    /// How wide the page was when it was picked; none (0) from an agent.
    #[serde(default)]
    pub viewport: u32,
    /// Where in the element it was clicked, in thousandths of its width and
    /// height from its top left (`0..=1000`): its pin is drawn there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_x: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_y: Option<u16>,
    /// An area drawn on the page (a drag, not a click): its size in
    /// thousandths of the element's, from `at_x`, `at_y` (its top left).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_w: Option<u16>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub at_h: Option<u16>,
}

/// `POST /api/f/<name>/comments` (a member, signed in): a comment on an
/// element (`target`), or a reply to a thread (`replyTo`, its first
/// comment's id), never both.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", deny_unknown_fields)]
pub struct AddComment {
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<CommentTarget>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<i64>,
}

/// `PUT /api/f/<name>/comments/<id>` (editor): a thread resolved, or
/// reopened.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SetComment {
    pub resolved: bool,
}

/// A comment, as a fragment's members read it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Comment {
    pub id: i64,
    /// Its thread's first comment; none on a first comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_to: Option<i64>,
    /// Who wrote it (an npub).
    pub author: String,
    pub text: String,
    /// What a first comment points at; none on a reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<CommentTarget>,
    /// The live deploy its page showed when it was written, when one had.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live: Option<String>,
    pub created_at: i64,
    /// When its thread was resolved, and by whom; on a first comment.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resolved_by: Option<String>,
}

/// Someone a comment names, as its readers see them: a person's email
/// (to a member, of a member: decision 48), an agent's title.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CommentAuthor {
    pub kind: IdentityKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub email: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub picture: Option<String>,
}

/// `GET /api/f/<name>/comments` (a member, signed in): every comment,
/// oldest first, and the people they name.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CommentList {
    pub comments: Vec<Comment>,
    #[serde(default)]
    pub authors: std::collections::BTreeMap<String, CommentAuthor>,
}

/// `POST /api/f/<name>/replay` (editor): runs a held or blocked run again
/// with its original input.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Replay {
    pub run: i64,
}

/// `POST /api/f/<name>/ops/<op>` (and `reads/<op>`, a query alone): one
/// call of an operation the fragment's status declares.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct OpCall {
    /// The caller's for this call, `^[A-Za-z0-9._:-]{1,128}$` and not
    /// starting `job:`. A mutation or a job called again with the same id
    /// runs nothing more and answers `replayed`: a mutation its first
    /// result, a job its run as it stands. A query runs each time.
    pub id: String,
    /// What the operation's `input` schema asks; none when it declares none.
    #[serde(default)]
    pub input: Value,
}

/// An operation's answer.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[cfg_attr(feature = "schema", derive(schemars::JsonSchema))]
pub struct OpResult {
    /// What it answered: the app's own JSON; a job's is `{run, status}`.
    pub result: Value,
    /// True when this operation id already ran and the stored result is returned.
    pub replayed: bool,
}

/// The canonical form of an operation input: object keys sorted at every
/// level, so equal inputs serialize equally. Explicit rather than relying on
/// serde_json's map order, which a `preserve_order` feature anywhere in the
/// dependency graph would change.
pub fn canonical_json(v: &Value) -> String {
    let mut out = String::new();
    write_canonical(v, &mut out);
    out
}

/// The object key serde_json keeps for itself. Since 1.0.157 (the fix for
/// RUSTSEC-2026-0649) it refuses to keep JSON as raw JSON when an object
/// in it has this key first, and the platform keeps an operation's input,
/// a record's body and an app's answer as raw JSON, written with each
/// object's keys sorted (`canonical_json`; serde_json's own map sorts them
/// too). So JSON with an object whose least key is this one is refused
/// where it comes in (`kept_raw`), before anything is written.
pub const RESERVED_KEY: &str = "$serde_json::private::RawValue";

/// Why serde_json would not keep some JSON as raw JSON (its error, `e`),
/// in words.
pub fn unkept_raw(e: &serde_json::Error) -> String {
    format!("an object in it has {RESERVED_KEY:?} as its first key (keys sorted), which serde_json keeps for itself ({e})")
}

/// `json`, as `canonical_json` writes it, kept as serde_json keeps raw
/// JSON, or why it would not be (`unkept_raw`). Only for JSON the
/// platform wrote: any other refusal (whitespace, a syntax error) would be
/// named wrongly.
pub fn kept_raw(json: &str) -> Result<&RawValue, String> {
    serde_json::from_str(json).map_err(|e| unkept_raw(&e))
}

fn write_canonical(v: &Value, out: &mut String) {
    match v {
        Value::Object(map) => {
            let mut keys: Vec<&String> = map.keys().collect();
            keys.sort_unstable();
            out.push('{');
            for (i, k) in keys.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                out.push_str(&Value::String((*k).clone()).to_string());
                out.push(':');
                write_canonical(&map[k.as_str()], out);
            }
            out.push('}');
        }
        Value::Array(items) => {
            out.push('[');
            for (i, item) in items.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write_canonical(item, out);
            }
            out.push(']');
        }
        scalar => out.push_str(&scalar.to_string()),
    }
}

pub mod computer;
pub mod export;
pub mod ledger;
pub mod live;
pub mod manifest;
pub mod migrations;
pub mod notice;
pub mod org;
pub mod owner;
#[cfg(feature = "schema")]
pub mod routes;
pub mod search;
pub mod vault;
pub mod waiting;
pub mod wipe;

#[cfg(test)]
mod tests {
    use super::*;

    /// Goal: "Only you" (FIN-615, PR 16b's `job.read`, PR 18's label) is
    /// members only with no one else in it or invited. Method: each way
    /// past it, one at a time.
    #[test]
    fn only_you_is_members_only_with_no_one_else_in_or_invited() {
        let alone = Sharing { visibility: Visibility::Members, members: 3, guests: 0, invites: Some(0), reach: false };
        assert!(alone.only_you(), "its owner and their own agents alone");
        assert!(!Sharing { guests: 1, ..alone }.only_you(), "someone else in it");
        assert!(!Sharing { invites: Some(1), ..alone }.only_you(), "someone invited");
        assert!(!Sharing { invites: None, ..alone }.only_you(), "a row from before invites were counted");
        assert!(!Sharing { visibility: Visibility::Link, ..alone }.only_you(), "its link opens it");
        assert!(!Sharing { visibility: Visibility::Public, ..alone }.only_you(), "public");
    }

    /// Goal: a storage token says whether it writes, add-only. Method: a
    /// host before `?access=read` names no `write` (it minted writers'
    /// alone), a read token says false; `access` is read or left out.
    #[test]
    fn a_storage_token_says_whether_it_writes() {
        let older: StorageToken = serde_json::from_str(r#"{"token":"t","repo":"r","api":"https://a","expiresAt":1}"#).unwrap();
        assert!(older.write, "a host that names none minted a writer's");
        let read: StorageToken = serde_json::from_str(r#"{"token":"t","repo":"r","api":"https://a","expiresAt":1,"write":false}"#).unwrap();
        assert!(!read.write);
        assert_eq!(serde_json::to_value(&read).unwrap()["write"], false);
        assert_eq!(StorageAccess::parse(None), Ok(StorageAccess::Write));
        assert_eq!(StorageAccess::parse(Some("read")), Ok(StorageAccess::Read));
        assert!(StorageAccess::parse(Some("write")).is_err() && StorageAccess::parse(Some("")).is_err());
    }

    /// Goal: a refresh reads again the ref its writer names, and an older
    /// writer's body (`{}`, none, or not JSON: the route read no body
    /// before) both. Method: each body, and a ref the platform does not pin.
    #[test]
    fn a_refresh_reads_the_ref_it_names_or_both() {
        assert_eq!(Refresh::refs_of(br#"{"ref":"main"}"#), Ok(vec!["main"]));
        assert_eq!(Refresh::refs_of(br#"{"ref":"live"}"#), Ok(vec!["live"]));
        for older in [&b"{}"[..], b"", b"not json", br#"{"other":1}"#] {
            assert_eq!(Refresh::refs_of(older), Ok(vec!["main", "live"]), "{}", String::from_utf8_lossy(older));
        }
        assert!(Refresh::refs_of(br#"{"ref":"dev"}"#).is_err());
        let sent = serde_json::to_value(Refresh { moved: Some("main".into()) }).unwrap();
        assert_eq!(sent, serde_json::json!({ "ref": "main" }), "as a CLI sends it");
    }

    /// Goal: the typed identity and sign-in reads the same JSON the
    /// registry and `GET /api/identities/me` carried before (T4: the wire
    /// is unchanged). Method: the literal old forms, decoded and encoded.
    #[test]
    fn identity_and_subject_keep_their_wire_form() {
        let facts = r#"{"id":"npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6","kind":"agent","owner":"npub1paul"}"#;
        let who: Identity = serde_json::from_str(facts).unwrap();
        assert_eq!(who.kind, IdentityKind::Agent);
        assert_eq!(who.owner.as_deref(), Some("npub1paul"));
        let bare: Identity = serde_json::from_str(r#"{"id":"npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6","kind":"person"}"#).unwrap();
        assert_eq!(bare.owner, None);
        assert!(serde_json::from_str::<Identity>(r#"{"id":"npub180cvv07tjdrrgpa0j7j7tmnyl2yr6yr7l8j4s3evf6u64th6gkwsyjh6w6","kind":"robot"}"#).is_err(), "an unknown kind is refused");
        for kind in [IdentityKind::Person, IdentityKind::Agent] {
            assert_eq!(IdentityKind::parse(kind.as_str()), Some(kind), "a kind's column reads back as itself");
        }
        let subject = Subject { issuer: "workos:client_1".into(), email: None, linked_at: 7 };
        assert_eq!(serde_json::to_value(&subject).unwrap(), serde_json::json!({ "issuer": "workos:client_1", "email": null, "linkedAt": 7 }));
    }

    #[test]
    fn names() {
        assert!(valid_label("todo-1"));
        assert!(!valid_label("-todo"));
        assert!(!valid_label("todo-"));
        assert!(!valid_label("to--do"));
        assert!(!valid_label("Todo"));
        assert!(!valid_label("todo.paul"));
        assert!(valid_label(&"a".repeat(limits::LABEL_MAX_BYTES)));
        assert!(!valid_label(&"a".repeat(limits::LABEL_MAX_BYTES + 1)));
        assert!(valid_fragment_name("todo--k3x9"));
        assert!(valid_fragment_name("my-todo--k3x9"));
        assert_eq!(split_fragment_name("my-todo--k3x9"), Some(("my-todo", "k3x9")));
        // a label is never a name, whatever it ends in
        assert!(valid_label("reader-chat") && !valid_fragment_name("reader-chat"));
        for not in ["todo", "todo--", "--k3x9", "todo--k3x", "todo--k3x99", "todo--K3X9", "todo--k3l9", "todo--k3o9", "todo--k309", "todo--k319", "to--do--k3x9", "todo.paul", "todo-k3x9", "todo---k3x9"] {
            assert!(!valid_fragment_name(not), "{not}");
        }
        assert!(valid_branch("p5") && valid_branch("e2e") && valid_branch(&"b".repeat(16)) && valid_branch("my-branch"));
        for not in ["", "-b", "b-", "b--c", "B", "b.c", &"b".repeat(17)] {
            assert!(!valid_branch(not), "{not}");
        }
        let longest = format!("{}--k3x9", "a".repeat(limits::LABEL_MAX_BYTES));
        assert!(valid_fragment_name(&longest) && longest.len() == limits::NAME_MAX_BYTES);
        // 20 bits, five a character: the same bits make the same name, and
        // each character of the alphabet comes out of some bits
        assert_eq!(fragment_name("todo", [0, 0, 0]), "todo--aaaa");
        assert_eq!(fragment_name("todo", [0x0f, 0xff, 0xff]), "todo--9999");
        assert_eq!(fragment_name("todo", [1, 2, 3]), fragment_name("todo", [1, 2, 3]));
        let made: std::collections::BTreeSet<char> = (0..=255u8).flat_map(|b| fragment_name("t", [0, 0, b]).chars().skip(3).take(2).collect::<Vec<_>>()).collect();
        assert_eq!(made.len(), 32);
        assert!(valid_op_name("add_todo"));
        assert!(!valid_op_name("__mutate"));
        assert!(!valid_op_name("Add"));
        assert!(valid_op_id("turn-1:tool-0"));
        assert!(!valid_op_id("bad id"));
        assert!(!valid_op_id(""));
        assert!(valid_secret_name("OPENROUTER_API_KEY"));
        assert!(!valid_secret_name("lower"));
        assert!(!valid_secret_name("_X"));
        assert!(valid_repo_path("site/index.html"));
        assert!(!valid_repo_path("../x"));
        assert!(!valid_repo_path("/abs"));
        assert!(!valid_repo_path("a//b"));
        assert!(!valid_repo_path("a/./b"));
    }

    /// Goal: a `RepoPath` is made only of a valid repo path, from a string
    /// or from JSON, and joining one never leaves its root. Method: each
    /// refused shape by `parse` and by serde, then `under` for good paths.
    #[test]
    fn repo_path_is_made_only_of_a_valid_path() {
        for good in ["site/index.html", "a", ".gitignore", "notes/2026/x y.md", "ünï/çode.txt", "a/C:x", "ab:c", "1:x"] {
            let p = RepoPath::parse(good).expect(good);
            assert_eq!(p.as_str(), good);
            assert_eq!(serde_json::from_value::<RepoPath>(serde_json::json!(good)).unwrap(), p);
            assert_eq!(serde_json::to_value(&p).unwrap(), serde_json::json!(good));
        }
        let long = "a".repeat(limits::PATH_MAX_BYTES + 1);
        for bad in ["", "/tmp/x", "/", "../x", "a/../../x", "..", ".", "a/./b", "a//b", "a/", "a\\b", "..\\x", "a\nb", "a\0b", "C:/x", "c:x", "Z:", long.as_str()] {
            assert_eq!(RepoPath::parse(bad), Err(NotRepoPath(bad.to_string())), "{bad:?}");
            assert!(serde_json::from_value::<RepoPath>(serde_json::json!(bad)).is_err(), "{bad:?} from JSON");
        }
        assert!(RepoPath::parse(&"a".repeat(limits::PATH_MAX_BYTES)).is_ok(), "the longest is a path");

        let root = std::path::Path::new("/sync/folder");
        assert_eq!(RepoPath::parse("site/a.js").unwrap().under(root), std::path::PathBuf::from("/sync/folder/site/a.js"));
        assert_eq!(RepoPath::parse(".gitignore").unwrap().under(root), std::path::PathBuf::from("/sync/folder/.gitignore"));
    }

    /// Goal: a label of `label_room` bytes makes a host label of exactly
    /// 63, with or without a branch's mark; the mark takes from the room.
    /// Every deployment leaves `LABEL_ROOM_MIN_BYTES`, and a computer's
    /// host label fits under the longest branch's mark.
    #[test]
    fn a_host_label_is_one_dns_label() {
        assert_eq!(limits::LABEL_ROOM_MIN_BYTES, 39);
        assert_eq!(host_label("todo--k3x9", "").as_deref(), Some("todo--k3x9"));
        assert_eq!(host_label("todo--k3x9", "--p5").as_deref(), Some("todo--k3x9--p5"));
        assert_eq!(host_label("todo", "--p5"), None);
        assert_eq!((label_room(""), label_room("--p5")), (57, 53));
        for mark in ["", "--b", "--p5", &format!("--{}", "b".repeat(limits::BRANCH_MAX_BYTES))] {
            let room = label_room(mark);
            assert!(room >= limits::LABEL_ROOM_MIN_BYTES, "{mark}");
            let host = host_label(&fragment_name(&"l".repeat(room), [1, 2, 3]), mark).unwrap();
            assert_eq!(host.len(), limits::HOST_LABEL_MAX_BYTES, "{mark}");
        }
        for branch in 1..=limits::BRANCH_MAX_BYTES {
            let mark = format!("--{}", "b".repeat(branch));
            let computer = crate::computer::computer_label(&format!("computer:{}", "0".repeat(24))).unwrap();
            assert!(computer.len() + mark.len() <= limits::HOST_LABEL_MAX_BYTES, "{computer}{mark}");
        }
    }

    #[test]
    fn stored_names_are_the_wire_names() {
        for k in [OpKind::Query, OpKind::Mutation, OpKind::Job] {
            assert_eq!(OpKind::parse(k.as_str()), Some(k));
            assert_eq!(serde_json::to_value(k).unwrap(), k.as_str());
        }
        for on in [TriggerOn::Cron("0 9 * * *".into()), TriggerOn::Channel("inbox".into()), TriggerOn::Files("notes/**".into())] {
            let (kind, target) = on.parts();
            assert_eq!(TriggerOn::from_parts(kind, target.to_string()), Some(on.clone()));
            assert_eq!(serde_json::to_value(&on).unwrap(), serde_json::json!({ kind: target }));
        }
        let installed = TriggerOn::Installed(true);
        assert_eq!(TriggerOn::from_parts("installed", String::new()), Some(installed.clone()));
        assert_eq!(serde_json::to_value(&installed).unwrap(), serde_json::json!({ "installed": true }));
        let woke = TriggerOn::Woke(true);
        assert_eq!(TriggerOn::from_parts("woke", String::new()), Some(woke.clone()));
        assert_eq!(serde_json::to_value(&woke).unwrap(), serde_json::json!({ "woke": true }));
        assert_eq!(TriggerOn::from_parts("webhook", "x".into()), None);
    }

    #[test]
    fn kinds() {
        assert!(valid_kind("said") && valid_kind("a.b_c-9") && valid_kind(&"k".repeat(64)));
        assert!(!valid_kind("Said") && !valid_kind("9a") && !valid_kind("") && !valid_kind(&"k".repeat(65)) && !valid_kind("k\u{e9}"));
    }

    #[test]
    fn reserved_names_cover_the_app_class_handlers() {
        // `constructor` once deployed as an operation the facet then refused
        for name in ["constructor", "fetch", "alarm"] {
            assert!(valid_op_name(name) && RESERVED_OP_NAMES.contains(&name), "{name}");
        }
    }

    #[test]
    fn a_record_body_passes_through_as_stored() {
        // keys out of order and a float's spelling: a parsed body would sort
        // the keys and could respell the number; the stored text is kept
        let stored = r#"{"z":1,"a":[1.50,"x"]}"#;
        let record = ChannelRecord {
            channel: "room".into(),
            seq: 7,
            at: 1,
            principal: "platform".into(),
            author: None,
            kind: "said".into(),
            body: RawValue::from_string(stored.into()).unwrap(),
            asker: None,
            schedule: None,
            mandate: None,
        };
        let text = serde_json::to_string(&record).unwrap();
        assert_eq!(text, format!(r#"{{"channel":"room","seq":7,"at":1,"principal":"platform","kind":"said","body":{stored}}}"#));
    }

    /// Goal: who wrote a record says itself on the wire, and an older or a
    /// newer reader is untouched (FIN-615). Method: a stamped record writes
    /// its author; one stored before the stamp writes none and reads back
    /// with none; one a newer platform names reads as `Other`; and the
    /// stored names are the wire's, `Other` never one of them.
    #[test]
    fn a_record_says_who_wrote_it() {
        let record = |author: &str| format!(r#"{{"channel":"chat","seq":1,"at":1,"principal":"npub1ana",{author}"kind":"message","body":{{}}}}"#);
        let code: ChannelRecord = serde_json::from_str(&record(r#""author":"code","#)).unwrap();
        assert_eq!(code.author, Some(Author::Code));
        assert_eq!(serde_json::to_string(&code).unwrap(), r#"{"channel":"chat","seq":1,"at":1,"principal":"npub1ana","author":"code","kind":"message","body":{}}"#);
        let before: ChannelRecord = serde_json::from_str(&record("")).unwrap();
        assert_eq!(before.author, None, "a record stored before the stamp");
        assert_eq!(serde_json::to_string(&before).unwrap(), record(""), "reads and writes as it did");
        let newer: ChannelRecord = serde_json::from_str(&record(r#""author":"mandate","#)).unwrap();
        assert_eq!(newer.author, Some(Author::Other), "an author this build does not know");
        for author in [Author::Person, Author::Agent, Author::Code, Author::Platform, Author::Door] {
            assert_eq!(Author::parse(author.as_str()), Some(author));
            assert_eq!(serde_json::to_string(&author).unwrap(), format!("\"{}\"", author.as_str()), "its stored name is its wire name");
        }
        assert_eq!(Author::parse(Author::Other.as_str()), None, "`other` is never stored");
    }

    #[test]
    fn a_channel_without_post_reads_and_writes_as_before() {
        // code stored before posts (the code row's JSON columns) decodes
        let old: ChannelDecl = serde_json::from_str(r#"{"read":"viewer"}"#).unwrap();
        assert_eq!(old, ChannelDecl { read: Role::Viewer, post: None, signed_in: false, from: None, listed: None, newest: vec![] });
        assert_eq!(serde_json::to_string(&old).unwrap(), r#"{"read":"viewer"}"#);
        let postable = ChannelDecl { read: Role::Public, post: Some(Role::Public), signed_in: true, from: None, listed: None, newest: vec![] };
        assert_eq!(serde_json::from_str::<ChannelDecl>(&serde_json::to_string(&postable).unwrap()).unwrap(), postable);
        let agents = ChannelDecl { read: Role::Viewer, post: Some(Role::Editor), signed_in: false, from: Some(IdentityKind::Agent), listed: None, newest: vec![] };
        assert_eq!(serde_json::to_string(&agents).unwrap(), r#"{"read":"viewer","post":"editor","from":"agent"}"#);
        assert_eq!(serde_json::from_str::<ChannelDecl>(&serde_json::to_string(&agents).unwrap()).unwrap(), agents, "its posters' kind reads back");
        assert!(serde_json::from_str::<PostRecord>(r#"{"id":"a","body":1,"kind":"x"}"#).is_err(), "a post names only its id and body");
        assert!(serde_json::from_str::<PostRecord>(r#"{"id":"a"}"#).is_err(), "a post has a body");
    }

    /// A channel's `listed` reads back as it was written, and says nothing
    /// when there is none; a listed record's fields go when there are none.
    #[test]
    fn a_listed_channel_reads_and_writes() {
        let listed = ListedDecl { kinds: vec!["turn.start".into(), "turn.asked".into()], fields: vec!["asks".into()] };
        let work = ChannelDecl { read: Role::Viewer, post: Some(Role::Editor), signed_in: false, from: Some(IdentityKind::Agent), listed: Some(listed), newest: vec![] };
        let text = serde_json::to_string(&work).unwrap();
        assert_eq!(text, r#"{"read":"viewer","post":"editor","from":"agent","listed":{"kinds":["turn.start","turn.asked"],"fields":["asks"]}}"#);
        assert_eq!(serde_json::from_str::<ChannelDecl>(&text).unwrap(), work);
        let bare: ListedDecl = serde_json::from_str(r#"{"kinds":["a"]}"#).unwrap();
        assert!(bare.fields.is_empty() && serde_json::to_string(&bare).unwrap() == r#"{"kinds":["a"]}"#, "no fields: none written");
        assert!(serde_json::from_str::<ListedDecl>(r#"{"kinds":["a"],"what":1}"#).is_err(), "a listed names only kinds and fields");
        let record = ListedRecord { channel: "work".into(), principal: "npub1x".into(), kind: "turn.end".into(), fields: Default::default(), at: 5, seq: None, read: None };
        assert_eq!(serde_json::to_string(&record).unwrap(), r#"{"channel":"work","principal":"npub1x","kind":"turn.end","at":5}"#);
        let placed = ListedRecord { seq: Some(12), read: Some(Role::Viewer), ..record.clone() };
        assert_eq!(serde_json::to_string(&placed).unwrap(), r#"{"channel":"work","principal":"npub1x","kind":"turn.end","at":5,"seq":12,"read":"viewer"}"#, "its place and its channel's reader, once a fragment sends them");
        assert_eq!(serde_json::from_str::<ListedRecord>(r#"{"channel":"work","principal":"npub1x","kind":"turn.end","at":5}"#).unwrap(), record, "a row from before it reads as placed nowhere");
    }

    #[test]
    fn listed_kinds_and_fields() {
        assert!(valid_listed_kind("turn.prompt.closed") && valid_listed_kind("A-b_c.9") && valid_listed_kind(&"k".repeat(64)));
        assert!(!valid_listed_kind("") && !valid_listed_kind(&"k".repeat(65)) && !valid_listed_kind("turn start") && !valid_listed_kind("é"));
        assert!(valid_listed_field("asks") && valid_listed_field("a_1") && valid_listed_field(&"f".repeat(32)));
        assert!(!valid_listed_field("") && !valid_listed_field("1a") && !valid_listed_field("a.b") && !valid_listed_field(&"f".repeat(33)));
        assert!(!valid_listed_field("kind"), "every listed record names its kind already");
    }

    #[test]
    fn channel_names() {
        assert!(valid_channel_name("chat") && valid_channel_name("room-1") && valid_channel_name("a_b"));
        assert!(!valid_channel_name("Chat") && !valid_channel_name("1a") && !valid_channel_name(""));
    }

    #[test]
    fn roles_order_weakest_first() {
        assert!(Role::Public < Role::Viewer && Role::Viewer < Role::Editor && Role::Editor < Role::Owner);
        for r in [Role::Public, Role::Viewer, Role::Editor, Role::Owner] {
            assert_eq!(Role::parse(r.as_str()), Some(r));
            assert_eq!(serde_json::to_value(r).unwrap(), r.as_str());
        }
    }

    #[test]
    fn canonical_json_sorts_keys() {
        let a: Value = serde_json::from_str(r#"{"b":1,"a":{"d":2,"c":3}}"#).unwrap();
        let b: Value = serde_json::from_str(r#"{"a":{"c":3,"d":2},"b":1}"#).unwrap();
        assert_eq!(canonical_json(&a), canonical_json(&b));
        assert_eq!(canonical_json(&a), r#"{"a":{"c":3,"d":2},"b":1}"#);
    }

    /// JSON as a client may send it: the reserved key after another, which
    /// the parser keeps as an ordinary key (an object naming it first is
    /// serde_json's own form, refused or unwrapped as it is parsed).
    fn naming_it(before: &str) -> Value {
        serde_json::from_str(&format!(r#"{{"text":"hi","x":[1,{{"{before}":1,"{RESERVED_KEY}":2}}]}}"#)).unwrap()
    }

    /// `kept_raw` refuses what serde_json refuses: an object whose least
    /// key is `RESERVED_KEY` (`b` sorts after it, so it is written first),
    /// as `to_raw_value` does on the same value (the append's path). With a
    /// key that sorts before it (`!`), or none, both keep it. If serde_json
    /// renames its key or changes its rule, this fails.
    #[test]
    fn kept_raw_refuses_what_serde_json_refuses() {
        let named = naming_it("b");
        let why = kept_raw(&canonical_json(&named)).unwrap_err();
        assert!(why.contains(RESERVED_KEY), "{why}");
        assert!(serde_json::value::to_raw_value(&named).is_err());
        for kept in [naming_it("!"), serde_json::json!({ "text": "hi", "n": [1, { "m": 2 }] }), serde_json::json!({ "a": RESERVED_KEY })] {
            let text = canonical_json(&kept);
            assert_eq!(kept_raw(&text).map(RawValue::get), Ok(text.as_str()));
            assert!(serde_json::value::to_raw_value(&kept).is_ok());
        }
    }

    /// A delivery is its documented shape: `type` beside the record, whose
    /// body passes as it was stored.
    #[test]
    fn a_delivery_is_its_documented_shape() {
        let wire = serde_json::json!({ "type": "record", "fragment": "f", "channel": "chat",
            "record": { "channel": "chat", "seq": 7, "at": 1, "principal": "id:0123456789abcdef0123456789abcdef", "kind": "say", "body": { "text": "hi" } } });
        let record: ChannelRecord = serde_json::from_value(wire["record"].clone()).unwrap();
        let delivery = Delivery { kind: DeliveryType::Record, fragment: "f".into(), channel: "chat".into(), record };
        assert_eq!(serde_json::to_value(&delivery).unwrap(), wire);
    }

    /// The contract states the step limit with the code's number (it said
    /// 100 while the code kept 256).
    #[test]
    fn the_contract_names_the_step_limit() {
        let api = include_str!("../../../docs/api.md").split_whitespace().collect::<Vec<_>>().join(" ");
        let rule = format!("At most {} steps (`limits::JOB_STEPS_MAX`", limits::JOB_STEPS_MAX);
        assert!(api.contains(&rule), "docs/api.md should say: {rule}");
    }

    /// Goal: the list answers the cell builds through these types keep the
    /// wire form it built by hand (`json!`) before, the one docs/api.md
    /// names. Method: each type against that literal JSON.
    #[test]
    fn list_answers_keep_their_wire_form() {
        fn value(v: &impl Serialize) -> Value {
            serde_json::to_value(v).unwrap()
        }
        let listed = FragmentList { fragments: vec![ListedFragment { name: "notes-k3x9".into(), role: Role::Owner, kind: FragmentKind::App, title: None, picture: None, agent_role: None, agents: vec![], preview: None, preview_at: None, unread: 0, sharing: None, archived: false, dock: true, pinned: false, microphone: false, chat_release: false, only_you: false, owned: false, listed: vec![] }], limits: None };
        assert_eq!(value(&listed), serde_json::json!({ "fragments": [{ "name": "notes-k3x9", "role": "owner", "kind": "app" }] }));
        // the limits a person's client checks its files against, when the platform names them
        let limited = FragmentList { fragments: vec![], limits: Some(UploadLimits { upload_max_bytes: limits::UPLOAD_MAX_BYTES_DEFAULT, files_per_message: limits::FILES_PER_MESSAGE, store_part_bytes: None }) };
        assert_eq!(value(&limited), serde_json::json!({ "fragments": [], "limits": { "uploadMaxBytes": limits::UPLOAD_MAX_BYTES_DEFAULT, "filesPerMessage": 8 } }));
        assert_eq!(serde_json::from_value::<FragmentList>(value(&limited)).unwrap(), limited);
        let with_store_parts = FragmentList { fragments: vec![], limits: Some(UploadLimits { upload_max_bytes: limits::BLOB_MAX_BYTES, files_per_message: limits::FILES_PER_MESSAGE, store_part_bytes: Some(limits::UPLOAD_MAX_BYTES_DEFAULT) }) };
        assert_eq!(value(&with_store_parts), serde_json::json!({ "fragments": [], "limits": { "uploadMaxBytes": limits::BLOB_MAX_BYTES, "filesPerMessage": 8, "storePartBytes": limits::UPLOAD_MAX_BYTES_DEFAULT } }));
        assert_eq!(serde_json::from_value::<FragmentList>(value(&with_store_parts)).unwrap(), with_store_parts);
        let sharing = Sharing { visibility: Visibility::Link, members: 3, guests: 1, invites: Some(2), reach: false };
        let listed = FragmentList {
            fragments: vec![ListedFragment { name: "todo-k3x9".into(), role: Role::Owner, kind: FragmentKind::Chat, title: Some("Todo".into()), picture: None, agent_role: None, agents: vec!["npub1juniper".into()], preview: Some("hi".into()), preview_at: Some(1_760_000_000_000), unread: 3, sharing: Some(sharing), archived: true, dock: true, pinned: false, microphone: false, chat_release: false, only_you: false, owned: false, listed: vec![ListedRecord { channel: "work".into(), principal: "npub1juniper".into(), kind: "turn.asked".into(), fields: [("asks".to_string(), "npub1me".to_string())].into(), at: 1_760_000_000_001, seq: Some(3), read: Some(Role::Viewer) }] }],
            limits: None,
        };
        assert_eq!(
            value(&listed),
            serde_json::json!({ "fragments": [{ "name": "todo-k3x9", "role": "owner", "kind": "chat", "title": "Todo", "agents": ["npub1juniper"], "preview": "hi", "previewAt": 1_760_000_000_000_i64, "unread": 3, "sharing": { "visibility": "link", "members": 3, "guests": 1, "invites": 2 }, "archived": true, "listed": [{ "channel": "work", "principal": "npub1juniper", "kind": "turn.asked", "fields": { "asks": "npub1me" }, "at": 1_760_000_000_001_i64, "seq": 3, "read": "viewer" }] }] })
        );
        // a row not archived leaves the flag out, and reads back so
        let read: ListedFragment = serde_json::from_value(serde_json::json!({ "name": "notes-k3x9", "role": "viewer" })).unwrap();
        assert_eq!(read.kind, FragmentKind::App, "a row that names no kind is an app's");
        assert!(!read.archived && read.unread == 0);
        // a row on the person's dock leaves the choice out, and one without
        // it (from before it, or an older platform) reads back on it; one
        // taken off says so, and reads back so (#587)
        assert!(read.dock);
        let off = ListedFragment { dock: false, ..read.clone() };
        assert_eq!(value(&off), serde_json::json!({ "name": "notes-k3x9", "role": "viewer", "kind": "app", "dock": false }));
        assert_eq!(serde_json::from_value::<ListedFragment>(value(&off)).unwrap(), off);
        // a row not pinned leaves the flag out, and one without it (an older
        // platform's) reads back not pinned; one pinned says so (Paul, 2026-10-31)
        assert!(!read.pinned);
        let pinned = ListedFragment { pinned: true, ..read.clone() };
        assert_eq!(value(&pinned), serde_json::json!({ "name": "notes-k3x9", "role": "viewer", "kind": "app", "pinned": true }));
        assert_eq!(serde_json::from_value::<ListedFragment>(value(&pinned)).unwrap(), pinned);
        assert_eq!(value(&SetPinned { pinned: true }), serde_json::json!({ "pinned": true }));
        assert_eq!(value(&Pinned { name: "notes-k3x9".into(), pinned: false }), serde_json::json!({ "name": "notes-k3x9", "pinned": false }));
        for refused in [serde_json::json!({}), serde_json::json!({ "pinned": "yes" }), serde_json::json!({ "pinned": null })] {
            assert!(serde_json::from_value::<SetPinned>(refused.clone()).is_err(), "{refused}");
        }
        // the microphone, as pinned: left out while not lent
        let lent = ListedFragment { microphone: true, ..read.clone() };
        assert_eq!(value(&lent), serde_json::json!({ "name": "notes-k3x9", "role": "viewer", "kind": "app", "microphone": true }));
        let chat = ListedFragment { chat_release: true, ..read.clone() };
        assert_eq!(value(&chat), serde_json::json!({ "name": "notes-k3x9", "role": "viewer", "kind": "app", "chatRelease": true }));
        assert!(!serde_json::from_value::<ListedFragment>(value(&read)).unwrap().chat_release);
        assert!(!serde_json::from_value::<ListedFragment>(value(&read)).unwrap().microphone);
        assert_eq!(value(&SetMicrophone { microphone: true }), serde_json::json!({ "microphone": true }));
        assert!(serde_json::from_value::<SetMicrophone>(serde_json::json!({ "microphone": "yes" })).is_err());
        assert_eq!(value(&SetDock { dock: false }), serde_json::json!({ "dock": false }));
        assert_eq!(value(&Docked { name: "notes-k3x9".into(), dock: true }), serde_json::json!({ "name": "notes-k3x9", "dock": true }));
        for refused in [serde_json::json!({}), serde_json::json!({ "dock": "no" }), serde_json::json!({ "dock": null })] {
            assert!(serde_json::from_value::<SetDock>(refused.clone()).is_err(), "{refused}");
        }
        // a row's sharing sent before invites were counted reads back
        // without them: someone else may be invited, so the access view asks
        let old: Sharing = serde_json::from_value(serde_json::json!({ "visibility": "link", "members": 2, "guests": 0 })).unwrap();
        assert!(old.invites.is_none() && old.with_others());
        assert!(!Sharing { invites: Some(0), ..old }.with_others());
        assert!(Sharing { invites: Some(1), ..old }.with_others());
        assert!(Sharing { guests: 1, invites: Some(0), ..old }.with_others());
        // FIN-352: beyond the people named in it is its link or public,
        // never someone else in it or invited (2026-11-11); reach is sent
        // only when true, and a row from before it reads none
        let private = Sharing { visibility: Visibility::Members, members: 2, guests: 0, invites: Some(0), reach: true };
        assert!(!private.beyond());
        assert_eq!(value(&private), serde_json::json!({ "visibility": "members", "members": 2, "guests": 0, "invites": 0, "reach": true }));
        for named in [Sharing { guests: 1, members: 3, ..private }, Sharing { invites: Some(1), ..private }, Sharing { invites: None, ..private }] {
            assert!(!named.beyond(), "{named:?}");
        }
        for shared in [Sharing { visibility: Visibility::Link, ..private }, Sharing { visibility: Visibility::Public, ..private }] {
            assert!(shared.beyond(), "{shared:?}");
        }
        assert!(!old.reach && value(&Sharing { reach: false, ..private }).get("reach").is_none());
        // a chat and an agent are made members only; the rest by link
        assert_eq!([Some("chat"), Some("agent"), Some("sessions"), Some("telegram"), Some("simplex"), Some("slack")].map(Visibility::made_from), [Visibility::Members; 6]);
        assert_eq!([None, Some("todo"), Some("brain"), Some("blank"), Some("skills")].map(Visibility::made_from), [Visibility::Link; 5]);
        // a share is the person's and their agents' (Paul, 2026-10-13): no
        // field says otherwise, and one that tries is refused
        assert_eq!(value(&SetRole { role: Role::Editor }), serde_json::json!({ "role": "editor" }));
        assert!(serde_json::from_value::<SetRole>(serde_json::json!({ "role": "viewer", "peopleOnly": true })).is_err());
        let found = SearchAnswer {
            fragments: vec![],
            messages: vec![MessageHit { fragment: "talk.ann".into(), retained: false, channel: "chat".into(), seq: 4, at: 1, snippet: "water the tomatoes".into() }],
        };
        assert_eq!(
            value(&found),
            serde_json::json!({ "fragments": [], "messages": [{ "fragment": "talk.ann", "channel": "chat", "seq": 4, "at": 1, "snippet": "water the tomatoes" }] })
        );
        let members = MemberList { members: vec![] };
        assert_eq!(value(&members), serde_json::json!({ "members": [] }));
        let invites = InviteList { invites: vec![] };
        assert_eq!(value(&invites), serde_json::json!({ "invites": [] }));
        let runs = RunList { runs: vec![], counts: [("held".to_string(), 2)].into(), paused: vec!["digest".into()] };
        assert_eq!(value(&runs), serde_json::json!({ "runs": [], "counts": { "held": 2 }, "paused": ["digest"] }));
        let page = ChannelPage { channel: "chat".into(), records: vec![], next: 7, more: true };
        assert_eq!(value(&page), serde_json::json!({ "channel": "chat", "records": [], "next": 7, "more": true }));
        // an older release's page has no `more`: it reads as none said
        let old: ChannelPage = serde_json::from_value(serde_json::json!({ "channel": "chat", "records": [], "next": 7 })).unwrap();
        assert!(!old.more);
    }

    /// Goal: a list from a newer platform, one of whose fragments is of a
    /// kind this build does not know (#587's), reads whole, so one new
    /// kind breaks no shipped client; the kinds it knows read and write as
    /// themselves; and the fallback is never a kind. Method: each known
    /// kind through serde and `as_str`/`parse`, both ways; a list, a search
    /// answer and an access view naming `site`; `Other` written, read
    /// back, and parsed as a manifest's kind.
    #[test]
    fn a_kind_this_build_does_not_know_reads_as_other() {
        use FragmentKind::*;
        for kind in [App, Chat, Agent, Brain, Skills] {
            let wire = serde_json::to_value(kind).unwrap();
            assert_eq!(wire, Value::String(kind.as_str().into()), "{kind:?} is written as its name");
            assert_eq!(serde_json::from_value::<FragmentKind>(wire).unwrap(), kind, "{kind:?} reads back as itself");
            assert_eq!(FragmentKind::parse(kind.as_str()), Some(kind), "a manifest may name {kind:?}");
        }
        let rows = serde_json::json!([
            { "name": "home--k3x9", "role": "owner", "kind": "site", "title": "Home", "archived": true },
            { "name": "todo--m4pq", "role": "editor", "kind": "chat" },
        ]);
        let list: FragmentList = serde_json::from_value(serde_json::json!({ "fragments": rows })).unwrap();
        let read: Vec<_> = list.fragments.iter().map(|f| (f.name.as_str(), f.kind, f.title.as_deref(), f.archived)).collect();
        assert_eq!(read, [("home--k3x9", Other, Some("Home"), true), ("todo--m4pq", Chat, None, false)], "the row of a kind it does not know keeps the rest of itself");
        let found: SearchAnswer = serde_json::from_value(serde_json::json!({ "fragments": rows, "messages": [] })).unwrap();
        assert_eq!(found.fragments.iter().map(|f| f.kind).collect::<Vec<_>>(), [Other, Chat]);
        let access: Access = serde_json::from_value(serde_json::json!({ "fragments": [{ "name": "home--k3x9", "kind": "site" }] })).unwrap();
        assert_eq!(access.fragments[0].kind, Other);
        // the fallback is written as `other` alone, reads back as itself,
        // and no manifest may name it, nor a kind this build does not know
        assert_eq!(serde_json::to_value(Other).unwrap(), serde_json::json!("other"));
        assert_eq!(serde_json::from_value::<FragmentKind>(serde_json::json!("other")).unwrap(), Other);
        assert_eq!([FragmentKind::parse("other"), FragmentKind::parse("site"), FragmentKind::parse("App")], [None; 3]);
        // a kind that is no string is still refused
        for bad in [serde_json::json!(7), serde_json::json!(true), serde_json::json!(null)] {
            assert!(serde_json::from_value::<FragmentKind>(bad.clone()).is_err(), "{bad} is no kind");
        }
    }

    /// A rotation answers in the contract's camelCase, like every answer.
    #[test]
    fn a_rotation_answers_in_camel_case() {
        let r = Rotated { inbox_token: "i".into(), view_token: "v".into(), rotated: vec!["view".into()] };
        assert_eq!(serde_json::to_value(&r).unwrap(), serde_json::json!({ "inboxToken": "i", "viewToken": "v", "rotated": ["view"] }));
    }

    /// Goal: a `via` a later release writes is read, listed and kept as
    /// written (a rollback's object, an older CLI). Method: a run whose via
    /// no release knows yet reads as `Unknown`, a trigger's, and writes
    /// back unchanged.
    #[test]
    fn a_via_from_a_later_release_reads_as_written() {
        let future = Via::from("webhook".to_string());
        assert_eq!(future, Via::Unknown("webhook".into()));
        assert!(future.triggered(), "a via this release does not know is a trigger's");
        let wire = serde_json::json!({ "id": 7, "op": "tick", "via": "webhook", "principal": "npub1x", "status": "succeeded", "attempt": 1, "depth": 0, "createdAt": 1 });
        let run: Run = serde_json::from_value(wire.clone()).unwrap();
        assert_eq!(run.via.as_str(), "webhook");
        assert_eq!(serde_json::to_value(&run).unwrap(), wire, "and it lists as written");
    }

    #[test]
    fn stored_states_read_back_as_they_serialize() {
        for v in Via::KNOWN {
            assert_eq!(Via::from(v.as_str().to_string()), v);
            assert_eq!(serde_json::to_value(&v).unwrap(), v.as_str());
        }
        assert!(!Via::Call.triggered() && !Via::Job.triggered());
        assert!(Via::Cron.triggered() && Via::Channel.triggered() && Via::Files.triggered() && Via::Installed.triggered() && Via::Woke.triggered());
    }

    /// Every refusal reason is on the wire as its snake_case name and reads
    /// back; a body names one only when it has one, and one a reader does
    /// not know (a newer platform's) reads as none, the body still read.
    #[test]
    fn refusal_reasons_serialize_and_are_add_only() {
        use Reason::*;
        let all = [
            (TrialUnknown, "trial_unknown"),
            (TrialEnded, "trial_ended"),
            (TrialUsed, "trial_used"),
            (TrialTaken, "trial_taken"),
            (TrialNotHere, "trial_not_here"),
            (NotSold, "not_sold"),
            (StripeRefused, "stripe_refused"),
            (HoldsSeat, "holds_seat"),
            (OrgPays, "org_pays"),
            (NoSeat, "no_seat"),
            (NotPayer, "not_payer"),
            (Pays, "pays"),
            (LastAdmin, "last_admin"),
            (StepDownFirst, "step_down_first"),
            (PayerOnly, "payer_only"),
            (Gone, "gone"),
            (OrgNotPaying, "org_not_paying"),
            (NotAdmin, "not_admin"),
            (NotAnEmail, "not_an_email"),
            (AlreadyOffered, "already_offered"),
            (OrgFull, "org_full"),
            (AdminsFull, "admins_full"),
            (TooManyOffers, "too_many_offers"),
            (OffersPerDay, "offers_per_day"),
            (LastPaidSeat, "last_paid_seat"),
            (PrivateWhileReaching, "private_while_reaching"),
            (UnshareFirst, "unshare_first"),
            (TrialSeatOfOne, "trial_seat_of_one"),
            (PrepaidSeatsTaken, "prepaid_seats_taken"),
            (MembersOnlyHere, "members_only_here"),
            (OutputMismatch, "output_mismatch"),
        ];
        assert_eq!(all.len(), Reason::ALL.len(), "every reason is named here");
        for (reason, wire) in all {
            assert!(Reason::ALL.contains(&reason));
            assert_eq!(serde_json::to_value(reason).unwrap(), wire);
            assert_eq!(Reason::parse(wire), Some(reason));
            let body = ErrorBody { error: ErrorCode::AlreadyExists, message: "m".into(), reason: Some(reason), retry_after_ms: None };
            let text = serde_json::to_string(&body).unwrap();
            assert_eq!(text, format!(r#"{{"error":"already_exists","message":"m","reason":"{wire}"}}"#));
            assert_eq!(serde_json::from_str::<ErrorBody>(&text).unwrap(), body);
        }
        let none = ErrorBody { error: ErrorCode::AlreadyExists, message: "m".into(), reason: None, retry_after_ms: None };
        assert_eq!(serde_json::to_string(&none).unwrap(), r#"{"error":"already_exists","message":"m"}"#, "no reason, no field");
        let newer: ErrorBody = serde_json::from_str(r#"{"error":"already_exists","message":"m","reason":"one_from_later"}"#).unwrap();
        assert_eq!(newer, none, "a reason this reader does not know reads as none");
    }

    #[test]
    fn error_codes_serialize_snake_case() {
        let body = ErrorBody { error: ErrorCode::ConflictingBody, message: "x".into(), reason: None, retry_after_ms: None };
        assert_eq!(serde_json::to_string(&body).unwrap(), r#"{"error":"conflicting_body","message":"x"}"#);
        assert_eq!(ErrorCode::ConflictingBody.status(), 409);
        assert_eq!(serde_json::to_value(ErrorCode::Deploying).unwrap(), "deploying");
        assert_eq!(ErrorCode::Deploying.status(), 503, "a deploy going out is tried again, as a 503 is");
    }

    #[test]
    fn set_schedule_distinguishes_omitted_record_from_json_null() {
        let omitted: SetSchedule = serde_json::from_str(r#"{"cron":"0 * * * *"}"#).unwrap();
        assert_eq!(omitted.record, None);
        assert_eq!(omitted.if_record, None);
        let null_rec: SetSchedule = serde_json::from_str(r#"{"record":null,"if_record":null}"#).unwrap();
        assert_eq!(null_rec.record, Some(Value::Null));
        assert_eq!(null_rec.if_record, Some(Value::Null));
    }
}
