# The bridge

`images/bridge`: the one process a computer image runs between its agent
runtimes and the fragment API (docs/computers.md). It owns nothing (lesson
1): a chat's `chat` channel owns what was said and its `work` channel
which turns started, the runtime owns the turn in flight, the Computer DO
owns the computer. The bridge keeps a cursor per followed channel and the
turns it admitted that have not ended, and writes docs/chat-records.md's
records. Its rules are listed once, in `engine.rs`'s header; every bound
is a const in `limits.rs`, with its reason.

Two runtimes ship (`runtime/`): `relay`, the connector Hermes' Relay
dials (below), and `script`, a deterministic agent (the stub image's), so
the platform's lanes run with no agent runtime. Another runtime is
another module there, or a bridge of its own: nothing the platform does
depends on which runs.

## Which runtime runs an agent

An agent runs on the runtime its `agent.json` `runtime` names, `hermes`
when it names none (`runtime::DEFAULT`). `BRIDGE_RUNTIME` is the module
run for `hermes`. A bridge runs at most `RUNTIMES_MAX`.

- **Read with the computer**: at start (the bridge waits for every
  agent's file, as it waits for the computer), then with every read of
  it. A file that does not read keeps what it named last; an agent first
  seen mid-life whose file does not read is left out until it does.
- **Each runtime holds only its own agents.** A turn is claimed only
  while its agent's runtime can take one (`Connected`); any runtime's
  `Working` holds the computer; its menu is its agents' commands. A turn
  stays with the runtime it was handed to, kept in memory only.
- **A runtime the bridge does not run is refused, never substituted**:
  each turn gets both its records, its end saying "this computer doesn't
  run <runtime> agents", and an ask's answer says so too.
- A runtime that ends ends the bridge.

## The routes it calls

Their shapes are docs/api.md's; `api.rs` has one method per route. Each
acts as one of the computer's agents (`x-fragment-agent`), but the
computer's own:

- the computer's: `GET /api/computer`, read at its start, at each
  `computer` notice (its notices socket opens with one:
  docs/computers.md), when its reach has news, and again on a backoff
  when a read fails or comes short (an `agent.json` unread, a view
  `partial`) (`?simplex=1` from an image that
  names a SimpleX core; on a disk, what its mount did, until a read has
  said it: `disk.rs`), `POST /api/computer/door`, and the WebSockets
  `GET /api/computer/keepalive`, `GET /api/computer/notices` and
  `GET /api/computer/relay`;
- what an agent follows: `GET /api/fragments`, and on each fragment
  `GET …/channels`, `…/channels/{c}`, `…/members` and `…/subscriptions`
  (`POST` one when it has none), and `GET /f/{f}/__people`;
- what it writes: `POST …/channels/chat`, `…/channels/work` and its own
  `…/channels/tasks` (an ask's answer), `PUT …/channels/chat/draft`,
  `PUT` and `GET …/blobs/{sha256}` (an upload refused, as a viewer's in
  a connector's chat, or one too large, 413, sends the reply's words
  alone, saying so);
- for its owner: `GET` and `POST /api/fragments?for=` (its home, its
  SimpleX chat), and on its own fragment `GET …/status` (its name) and
  `GET …/file?path=agent.json` (its home and runtime).

The script runtime also calls its own fragment's `…/schedules?for=`, and
a connector's `…/door?for=` (the lanes' refused bind). `hermes-boot`
calls its own fragment's `…/files`, `…/file` and `POST …/files`, and its
owner's skills' `…/files?for=` and `…/file?for=`.

## What it follows

Each agent follows its own `tasks` and the `chat` of every other
fragment it is in and may post in: a wake subscription made at first
sight (`LOOKS_AT_ONCE` such looks at a time, apart from reads), and the
channel read from the engine's cursor. The notices socket
(docs/computers.md) says which chat has news for which agent, and the
bridge reads that chat; each time the socket opens (a start, or again
after a deploy cut it), it reads every chat once, each agent's `tasks`
first, then the latest, `SWEEP_READS_AT_ONCE` at a time. A wake's notice
comes as it opens (the platform held it), so the chat that woke the
computer is read at once, not at its turn in that read; the log's
`notices.first` says how soon a socket's first notice came. A `joined` on
`tasks` names the chat to follow, and makes every view of that chat
stale before its next record. An agent's fragments are listed at a start
and every `DISCOVER_EVERY_MS`, one listing at a time: a chat never seen
is read, and one no longer listed is looked at again, where the bridge
finds its agent gone (a public chat still reads, but refuses a
non-member's subscription) and lets its turns there go. A fragment with no
chat the agent may post in is looked at again at each listing. Nothing
caps the chats followed but the listing's own answer: one idle costs a
subscription and a task that waits. A platform that refuses the socket
has every chat read every `NOTICES_REFUSED_SWEEP_MS` instead
(docs/technical-debt-ledger.md).

## Settings

`fragment-bridge run` reads environment variables; `main.rs` has each
with its default. What an image sets:

- `FRAGMENT_API`, required; `RESTORE_PENDING=1` to wait for
  `BRIDGE_RESTORED` before anything else (docs/computers.md).
- `BRIDGE_MOUNTS_DISK=1`: the bridge is its image's PID 1 (the stub's),
  so with `FRAGMENT_DISK=fpac` it mounts `/data` from the computer's disk
  before anything else and waits for its final flush before it exits, as
  long as `FRAGMENT_DISK_FLUSH_MS` says (140 s when unset; `disk.rs`;
  docs/computers.md, "A disk"); a head that will not open it
  says on its disk's route (`POST /unusable`). An image whose boot mounts it
  (our Hermes image's) leaves it unset.
- `BRIDGE_HOLD`, `BRIDGE_HELD`, and `BRIDGE_SAVING`, the platform's hold
  and save markers (docs/computers.md, "The hold"). The bridge claims no
  turn while the hold stands, and answers it only while no claim is in
  flight, so a save never misses a claim that lands after it.
  `BRIDGE_SAVING` stays past the hold while `/data/work` and the disk
  read after it run: the load watcher alone reads it, while new turns
  claim as ever (below, "Work left running"). Each marker holds how long
  it lasts, and is believed that long from its last write (its mtime),
  on the guest's own clock, its one expiry (`marker.rs`): one the
  platform failed to remove holds and says nothing past it (FIN-1176),
  and one touched again lasts that long from the touch. One whose end is
  further ahead than `MARKER_AHEAD_MAX_MS` (30 minutes) is no hold's. A
  marker with no lifetime, from a platform before it was written, is
  read as before: the hold while it exists, the save's for 15 minutes
  from its mtime (the debt ledger).
  `BRIDGE_HELD_LEAVE_OUT`: what the save may leave out. An image with
  more to quiet names another file and answers the platform itself.
- `BRIDGE_RUNTIME`: `relay` (with `BRIDGE_RELAY_SECRET_FILE`, the secret
  Hermes is given too, and `BRIDGE_RELAY_HOME`, Hermes' home, whose
  profiles hold each agent's memory) or `script` (`BRIDGE_SCRIPT_MEMORY`
  its stand-in for that memory). See "What a runtime forgot".
- `BRIDGE_AGENTS_FILE`: the agents the image has made ready, each with
  the runtime it is ready for (`ready.rs`; one named with none is ready for
  none): the turns of one whose `agent.json` names another wait, a claim
  answered meanwhile included, until the file names it for that one.
  Unset, every agent the platform lists runs.
- `BRIDGE_SCREEN_LISTEN`, `BRIDGE_SCREENS_FILE` and `BRIDGE_SCREEN_START`:
  each agent's screen (`screen.rs`, `screens.rs`, `lease.rs`).
- `BRIDGE_SIMPLEX_BIN`: SimpleX's core (below). Unset, nothing of SimpleX
  runs.
- `BRIDGE_CLAUDE_BIN`: the person's own unmodified `claude` (below, "The
  Claude runtime"), run as `BRIDGE_CLAUDE_USER` (`uid:gid`, never root)
  with `HOME` `BRIDGE_CLAUDE_HOME`, the person's, and its config that
  home's `.claude`, so the agent runs the Claude Code the person
  installed and signed in to there; its work and state under `/data`.
  Our Hermes image sets them to the person's install in `/data`
  (docs/computers.md, "Claude Code"). Unset, an agent whose `agent.json`
  names `claude` has its turns refused, saying so; set but not installed
  yet, each turn ends saying how to install it (`NOT_INSTALLED`).
- `BRIDGE_CODEX_BIN`: the person's own unmodified `codex` (below, "The
  Codex runtime"), the same way: `BRIDGE_CODEX_USER`, `BRIDGE_CODEX_HOME`
  and its config that home's `.codex` (`CODEX_HOME`). Our Hermes image
  sets them to the person's install in `/data` (docs/computers.md,
  "Codex in our Hermes image").
- `BRIDGE_ANTIGRAVITY_BIN`: the person's own unmodified `agy` (below,
  "The Antigravity runtime"), the same way: `BRIDGE_ANTIGRAVITY_USER` and
  `BRIDGE_ANTIGRAVITY_HOME`, its config that home's `.gemini`. Our Hermes
  image sets them too (docs/computers.md, "Antigravity in our Hermes
  image").

## State, and what it never does twice

Its state is a cache. The authority on which turns started is the
chat's `work` channel, so `/data` restored from any earlier save, or
lost, costs reads and runs nothing twice. A state of another format is
set aside for a fresh one; one that contradicts itself is refused.

It lives in `/data/bridge` (`store.rs`) as two files. `state.json` is
the whole state, in the format every earlier bridge read. `state.log`
holds what each step changed since then, one line per step, appended and
synced before the step's effects. The bridge writes `state.json` whole
again, with a fresh log, as it starts, once the log fills, and after a
hold. Under a hold it writes `state.json` whole, with an empty log,
before it answers, then `state.json` alone at each step while held, as
before the log, the empty log naming an earlier `state.json`. So a save
holds the state whole in `state.json`, which is all an older bridge
reads. A log whose
first line names another `state.json` (an older bridge wrote one since,
or a save copied the two at different moments) is read as none. A crash
mid-append leaves a torn last line, and the log is read up to it.

- **One life per turn.** Each bridge process is a life: 128 random bits,
  never written to `/data`. A turn runs only in the life whose claim (its
  `turn.start`, naming the life) the platform answered as its own. A 409
  is another life's claim, and the turn ends as lost. A 403 or 404 (the
  agent may not post on `work`) drops it, recorded nowhere. No answer
  runs nothing, and the turn is claimed again. So a turn runs at most
  once; one whose life ended first is lost, and the chat is told.
- **A claim waits** for the runtime (`Connected`) and for no hold, so a
  turn waits unclaimed, for whichever life comes next.
- **Whose ask a turn is is its place's** (FIN-720; docs/api.md, "A place
  opens its agents' turns"): the chat opens it as it hands the agent the
  record, before the bridge has it, and the bridge's claim and end there
  open and close it. Its claim of someone else's ask is answered only
  once the agent's fragment holds it (a 502 is no answer: the turn is
  claimed again). The bridge tells the platform nothing of its turns.
  Its runtimes still name their owner (`FRAGMENT_FOR`) on what is their
  owner's work; the egress says whose a call may be. A turn the bridge gives up on
  (gone quiet, or its agent gone from its chat) is interrupted at its
  runtime as it is forgotten (`Forget`: Claude Code's session and Hermes'
  relay alike, the relay's again at Hermes' next dial should it be
  lost).
- **In the journal's order.** A chat's turns are claimed in the order
  their causes were said (`Turn::said_at`, the platform's time, the same
  in every life), admission breaking ties. A new life that reads an
  agent's `tasks` before its chat claims them as the life before did.
- **Every turn has both records**, its start and its end, including a
  refused turn and one stopped while it waited. A turn leaves the state
  only once both are answered. A life that ends first leaves them to the
  next, which posts them again under the same ids and bodies.
- **An answer in words goes only to its turn's life** (`Tell`, `Answer`).
  A restart ends that turn as lost, so the next life reads the message as
  a turn of its own.

## Restarts

On SIGTERM the bridge exits within `SHUTDOWN_MS_MAX`. When it starts
again, every turn its state holds that is not queued was an earlier
life's. Each ends as lost (`lost when the computer restarted`, its
unexpired cards left answerable) and never runs again, though it may be
continued (below). Queued turns are claimed like any other.

### The turn after a cut one is told

A cut turn may have had effects, and Hermes keeps its message as the
session's last, joining the next message to it, so its model would redo
the cut request. Two parts close this:

- The agent's next turn in that chat carries a note (`note.rs`): the turn
  before was cut by a restart, check what it already did before doing it
  again, then what it was asked, each call it asked for that no step
  ended (it may or may not have run), its steps, cards and replies.
  Built from the chat's journal alone, it is the same in every life and
  said once. A journal that does not answer in time gives no note: a turn
  is never held back for one. Relay hands it as the inbound's `context`.
- Before the gateway starts, our image's `hermes-boot` settles each cut
  turn in its Hermes session as Hermes' own `/discard` does
  (`hermes::SETTLE_CUT_TURNS`): never run again, with Hermes' failed-turn
  boundary in the same transaction. Hermes (since v0.22) admits each
  relayed message durably and, left alone, pauses a chat behind a turn a
  restart cut until its sender sends `/discard`, which a person's chat
  never sends. So the next message is a user message of its own, and the
  chat is never paused.

### A cut turn is continued once

A turn a restart cut is picked up again by itself, once, so nobody types
"continue" and nothing runs twice (`engine.rs`, `continue_turn`).

- **Which**: a turn this life ended as lost, once that end lands on
  `work` as this life's own. A life that ran the turn to its end posted
  that end first, so this one's is refused and nothing is continued.
- **Not continued**: an ask's turn (its asker is answered `lost`), a
  command, a turn its asker stopped (a Stop is never undone), one waiting
  on its person (their answer is its next turn), and a continuation: a
  cut continuation is told to the turn after it, as any cut turn is. One
  rule (`engine.rs`, `continued`): a turn this life ran is judged by its
  state; one another life ran after the `/data` this life restored (its
  claim answered 409) by `work` (a card still open, or a `turn.asked`:
  `note::waited`), read once its lost end lands as this life's, in a task
  of its own within `NOTE_READ_MS_MAX`. No lane waits on that read, and
  one that fails or runs out continues the turn, unless its asker stopped
  it meanwhile or this life closed its card for a late answer (that answer
  is its next turn).
- **First**: until a cut turn is settled (its lost end answered and, for
  one another life ran, its read answered), its chat claims nothing
  (`engine.rs`, `settling`). Its continuation runs before anything said
  after it and is the one turn told of the cut; and a newer turn never
  holds the chat, on a card of its own, while the cut one still looks
  open. The end is first in the chat's lane anyway, so a chat waits at
  most the read's `NOTE_READ_MS_MAX`, and no other chat waits.
- **What it is**: a turn queued in the cut turn's place, with its cause,
  asker and depth, its id the cut turn's `records::continuation_id`, so
  its claim makes it one run in any life. The computer says it
  (`CONTINUE_TEXT`), never as its asker's words, and it carries the cut
  turn's note; the chat is told as it starts (`CONTINUE_NOTICE`). No
  runtime is asked to rerun a call.
- A state holding one is format 4, which an older bridge sets aside.

### A late message is told its age

Paul (2026-10-31): an agent handed a message late (a backlog after an
outage, a restart or a sleep) is told how old it is, and judges whether
it is still wanted; nothing is cut off. The engine keeps each turn's
cause time (`Turn::said_at`), and a turn handed at least
`MESSAGE_AGE_TOLD_MS` (5 minutes, five pre-wake holds: past an ordinary
claim, cold wake or queue) after it carries one plain line
(`TurnStart::age`, `note::age`), which the driver puts first in its
note, before a card's or a cut turn's: "This message was sent about 3
hours ago, and is only reaching you now. If it may no longer be wanted,
check before acting on it." A continuation is told the age of what its
cut turn answered. A routine (its message says its hour), a command,
and a state from before keep or tell none.

### An agent is told to make room

A computer whose disk fills may not start again from its save
(docs/computers.md, "Room to restore"), so its agents make room before
their person has to ask. The computer's view says its disk as the
platform last read it (`disk`: its `room`, whether it is `filling`, and
when it was read), which the bridge reads with the rest of the view. At
each agent's next turn after a read that finds it filling, the turn
carries one firm line, first in its note (`TurnStart::disk`,
`note::disk`): "Your computer is almost full: only 2.4 GB of room is left
before it can no longer start again from its save. Before anything else,
load the disk-space-finite skill and make room: move big files you are
not using to storage, then tell your owner what you moved." At no room
it says the computer may not start again after it sleeps. Each agent is
told once per read (a later turn is not told stale room while it makes
room), and again at a newer read still filling: one after each awake
save. Its first view counts, as each after it, and the newest read wins:
a view read before another that answers after it changes nothing. Never
a command's turn. Nothing of it is saved: a new life tells each agent
again.

### What a runtime forgot

A runtime's memory of a chat is on `/data`: Hermes' sessions in the
agent's profile, Claude Code's transcripts. A computer can go back to an
older save (docs/computers.md, "What its owner is told"), lose `/data`
or only that memory, and an agent can start on a computer that never ran
it. Then the runtime has forgotten turns the chat's records hold (Paul,
2026-11-18, M17: rebuild from the records).

The runtime says when it is behind (`seen.rs`). Beside its memory of
each agent (`Runtime::memory`: the profile; Claude Code's project
directory), the bridge keeps one marker per chat, `fragment-seen/<chat>`,
naming the turn the runtime last took there. The marker goes back,
and is lost, exactly when that memory does. As it hands a turn, the
bridge reads the chat's `work` back from the turn's claim
(`note::behind`). If a turn of the agent's there ran after the marker's
turn, or there is no marker, the runtime is behind. Refusals never
reached a runtime and don't count; a stop does (its words are on
`chat`). A chat the agent never took a turn in is behind nothing, and a
`/new` is a turn like any other. A behind runtime's turn is told the
chat (`note::recap`), and once the runtime has the turn
(`Event::Taken`: Hermes acked it, Claude Code was given it), the marker
names it. One it ended without taking moves the marker too when its
memory was current (the turn never reached it), never one that was to
tell it the chat. So a
sleep before anyone writes in a chat loses nothing, and a profile lost
alone is noticed. In the end state the agent fragment compares, and the
marker stays where it is.

- **A turn in a room** of the agent's door is told no recap: a recap
  is the whole chat's, every room's. Its marker, the chat's own
  conversation's, stays where it is, so that conversation's next turn
  is still told what it missed; and that conversation's own reads (what
  it missed, its recap, a turn cut before it) pass over every room's
  turns and words. What was said in the room just before
  is held in memory, never in the state: a turn queued across a
  restart is told its room and who asks, not that.
- **A read that failed** (the journal, or the recap, answered too
  slowly or not at all), or one that does not reach back far enough to
  say, leaves the marker as it was, so the next turn asks again.
- **Under a hold** a marker moves only once the hold is gone, so a save
  never holds a marker newer than Hermes' own copies, which the hold
  took first. Meanwhile, and until it is written, the turn after
  compares with the marker the hold keeps back, never the older one in
  memory (a save after each turn holds often), while that memory still
  holds what it held when its turn was taken: a memory lost meanwhile is
  neither hidden nor given the marker.
- **The runtime's user may change its memory's directory**, and the
  bridge is root. Each directory is opened once, never through a link,
  and everything in it is done relative to it. It reads only a plain
  file and writes a file of its own making. A directory it makes is its
  parent's owner's.
- **No marker at all** means a fresh computer or a lost memory, and also,
  once, every chat on a computer that first runs this release. So the
  recap's head says the memory "is behind, or may be".

The note holds:

- its messages before the turn's own, both sides, oldest first, since
  the agent joined and after the newest `/new` of its owner's it ran;
  each by its sayer (`You`, `Your owner`, anyone else by name);
- before each of its turns' first reply, that turn's steps on one line
  (a cut turn's are the cut note's);
- at most the 24 KiB a continued chat gets (`HISTORY_NOTE_MAX_BYTES`),
  the oldest dropped first, with where the rest is
  (`fragment channel <chat> chat`).

It is one bounded read, complete or nothing (`read_back`, `Budget`),
and runtime-neutral: Hermes gets it as relay's `context`, Claude Code
in its message. It opens "Your memory of this chat is behind, or may
be". A cut
turn is the cut note's to tell. What a rebuild loses is tool outputs
and the runtime's own summaries. After a `/new` nothing is told from
before it, nor the runtime's words about the `/new` itself.

In a chat with other members, the note hands the agent their words
again. That widens nothing. The bridge reads the chat as the agent,
which may read all of it with `fragment channel`, and only what was said
since it joined is told. The note is read-only context, never a message
or anyone's words to act on.

## An answer for the computer

A card's option may be answered on the agent's computer alone, never in
a record (`PromptOption::computer`: a sign-in's code, which no chat
should keep). The runtime asks it as a words option; the card shows a
masked field, and:

- **The chat's page** hands what is typed to the shell
  (templates/chat/site/frame-messages.js, `cardToComputer`), only from the
  person's own shell (the one that answered its `agents?`).
- **The shell** takes it only from a frame of the person's own fragment,
  for an agent of their own computer, and hands it to that computer's
  `/answer/` page on its screen port (answer.rs), framed unseen through a
  port ticket, its owner's alone. The page posts it to `POST /answer`
  (JSON from its own origin alone), and what came of it goes back to the
  chat, in words its person reads.
- **The engine** (`Input::ComputerAnswer`) takes it only for an open card
  of a running turn, an option that is the computer's, once: the runtime
  gets its words once the card's closure is on `work`; the closure says it
  was answered by the agent's owner, nothing of what. A record answering
  it is ignored, live or late. A card whose turn is gone (a restart) takes
  it no more, saying so: its person sends a message to start again. So
  such a card holds the computer while it is open, at most
  `COMPUTER_CARD_HOLD_MS` (10 minutes) or to its expiry if sooner
  (`Prompt::holds_until`): a sleep comes only after that.

The value is never logged or kept, here or on the platform, which only
carries the port's bytes. Something on the computer itself (the agent's
own tools) may also post to the port, but it already holds what such an
answer opens (the agent's own sign-in), so an answer of its own can
only fail.

## A card outlives its turn

Waiting on a person (a card, or a question in words) never holds the
computer, but for a card only this life can take ("An answer for the
computer"), so a sleep or a restart may cut a turn under its card. The
turn ends as lost; its cards stay answerable until `expiresAt`. An owner's
answer that no running turn of this life holds is late, and the engine
resolves it from the chat's journal, read back to the card (`cards.rs`):

- **The first valid answer starts one fresh turn**, caused by the
  answer's record, so a retry after any restart is the same claim. Its
  message is the owner's answer; its note is the card's turn as `note.rs`
  renders a cut one. The old turn never resumes. It also carries the
  answer as a runtime reads it (`TurnStart::late`, `LateCard`): which card,
  which option, and what the card's turn was asked, so a runtime that acts
  on its own cards (Claude's install card) honours it from that, never
  from the message's words.
- **Only a late closure rebuilds.** A late answer's closure names it
  (`answerSeq`). A live one names none, and the runtime gets a live
  answer only once its closure is on `work`, so a rollback to before the
  answer finds it answered live and starts nothing.
- **Otherwise nothing runs**: a card closed already, its turn stopped
  first, another option or another person's answer. An answer read after
  the card's life closes it `expired`; a journal that cannot be read whole
  closes it `history_unavailable`. A failed read is read again, never a
  closure.

A card answered live whose turn a crash then cut is answered and lost, as
at-most-once has it; the next turn's note says so. Our image gives
Hermes' approval and clarify waits the card's life
(`BRIDGE_PROMPT_TTL_MS`), so a runtime alive at its expiry times out with
it.

## Runtime work outside a turn

The keepalive is held while a turn is queued or runs (not while it waits
on a person, but for a card only this life can take), and while a
runtime says it has work of its own (`Working`):
in our image, delegated children still running after their parent
replied.

Our image's `fragment-activity` plugin holds
`ws://<BRIDGE_RELAY_LISTEN>/relay/activity` with the gateway's Relay
token. The bridge says `ready`, then answers each frame once its loop has
it, and the hook returns only then:

- `{"working": bool}` → `working`. True holds the computer until false,
  the socket's close, or 30 s silent. A socket opened again says its
  children's work first. Nothing of it is saved: a new process has none.
  Their results come back as ordinary Relay replies, a turn of the
  runtime's own. Our image sets Hermes' `delegation.independent_completions`,
  so each background child ends and reports as it finishes, not when the
  last of its batch does. A `group` the model gives tasks is one
  completion: Hermes reports it once, and stops its children only when
  the whole group joins (no supported hook says one child of a group
  finished), so its helpers end together.
- Beside `working`, optionally, a helper (docs/chat-records.md,
  `turn.helpers`): `{working, turn, child, goal}` as a child of a person's
  turn starts (Hermes' `subagent_start`: `turn` is ours, the plugin's map
  of Hermes' `parent_turn_id`; `child` its session id; `goal` its
  `child_goal`), and `{working, child, ended: true}` as it stops
  (`subagent_stop`, which names no goal and, by then, no turn of its).
  The answer is `working` still; a helper said wrongly is recorded
  nowhere, and its work holds all the same. An older bridge reads
  `working` alone. A child of no turn of ours (a nested one's) holds the
  computer, and is recorded nowhere.
- **The bridge owns each chat's helpers.** It keeps those running in its
  state (`State::children`, at most `HELPERS_PER_CHAT_MAX` a chat and
  `CHILDREN_OPEN_MAX` in all) and posts the chat's whole set, with an
  `until` lease (`HELPERS_LEASE_MS`, 15 minutes), at each start and end,
  and again `HELPERS_RENEW_BEFORE_MS` (5 minutes) before `until` while it
  names any. Readers hold no clock of their own: a set lost on the way,
  or a computer that crashed and sleeps, misleads until its `until` at
  most. A new life posts an empty set to each chat its state names (those
  helpers died with the earlier runtime) and keeps none; a later stop of
  one ends nothing. The bridge never outlives the gateway: `hermes-boot`
  stops it and exits when the gateway exits, so the next start says none
  run. A bridge restarted under a live gateway says none too; their
  results still come back as replies.
- **A helper's end reaches the bridge.** The plugin keeps each end it
  said until the bridge answers it, and says it again on the socket
  opened again. It never drops one: at most 256 recorded helpers run or
  wait to say their end, and a helper started past that holds the
  computer and is recorded nowhere.
- A call the model asked for, before Hermes runs any call of its
  response (Hermes' `post_api_request`): `{turn, response, call:
  {position, tool_call_id, tool, args}}` → `called`. It is the call's
  intent (docs/chat-records.md, `turn.call`), one record per turn,
  response and place (`records::call_id`), posted as soon as the lane
  can, so it may trail the call's start. `response` is the plugin's id
  for that response, given once. Hermes has no supported "call started"
  hook: `pre_tool_call` is a policy gate that blocks a slow hook.
- A tool call's end (Hermes' `post_tool_call`): `{turn, response, tool,
  args, excerpt, tool_call_id, status, duration_ms}` → `observed`, or
  `refused`. It is the turn's step (docs/chat-records.md, `turn.step`);
  `response` is the turn's latest, `args` Hermes' own preview of the call
  and `excerpt` a command's exit code, never its output. Only the person's
  turn's own calls are steps (`pre_llm_call` maps Hermes' run to our
  turn): its memory review's and a delegated child's are not. A call
  whose end is not observed is no step; nothing is guessed.

## Work left running

Work an agent leaves running outside its turns (a background command of
any runtime's, `nohup … &`, a download) holds the computer while the
computer is working, for at most `LEFT_RUNNING_HOLD_MS` (2 hours) after
its agents' work last held it: a turn queued or running, or a runtime's
own work. An idle server, an idle runtime and its desktop never do
(load.rs; `Input::Slice`).

- **Working** is read from the computer's own counters every
  `LOAD_SLICE_MS` (20 s): its CPU time (its cgroup's `cpu.stat`) and its
  network bytes both ways on every interface but loopback
  (`/proc/net/dev`). A slice over either floor
  (`LOAD_CPU_FLOOR_PERMILLE`, `LOAD_NET_FLOOR_BYTES_PER_S`) is work, and
  the computer is working while one of its last `LOAD_SLICES` (2
  minutes) was, counting only slices that began after its agents' work
  stopped holding it: a turn's own work (its last tool, the runtime's
  reply) never holds the computer on. A slice a platform save overlapped
  says nothing: the save's own work would hold the computer it saves, and
  its end save it again (FIN-1134). One did when the hold was up at any
  moment of it, or the save's marker (`BRIDGE_SAVING`) was believed at
  its start or its end: the marker is written with the hold and stands
  until the save is over, and the guest is held before a save's first
  work, so one look at each slice's ends sees it (the marker, then the
  counters, then the hold), each believed its lifetime (above). A hold
  stays as it was through a save, so a long one never ends it while
  work runs.
  Disk writes are no measure: idle
  write-back alone passes any useful floor. The measurements behind the
  floors are beside them.
- **The bound is this life's**, never saved: a new life (a restart, a
  wake) holds nothing until its own agents' work ends (an earlier life's
  turns it ends as lost are none of its), so a wake's own start never
  holds a computer woken for a look. The bound runs on the guest's clock,
  as every bound of the engine does: a clock set back holds that much
  longer. A bridge restarted alone
  loses the hold; the computer then sleeps after its idle wait unless a
  turn runs.
- A computer with no counters to read (`load.counters` says so) holds
  nothing for it. Its awake time is billed as any other.

## Agents asking each other

A person's agents hand work to each other in a chat they share. One
agent names another with an `@name` in a reply (the bridge stamps its
`to`), or posts a message naming the other in `to` (`fragment ask`; our
image's `fragment_ask`). In a room of an agent's door (docs/chat-records.md,
"A message heard in a room") a reply hands off to no one, since the other
agent is in no room, and `fragment_ask` refuses, saying it asks from a
chat of the agent's own. The bridge that answers decides whether this is
a turn:

- **It counts the hop** (`engine.rs`, `hop_of`). A record by an agent of
  this computer is one hop past the turn that agent is in. That is its
  turn in that chat, or the turn its `turn` names that ended within
  `ENDED_HOPS_MS`, or its deepest turn elsewhere, whichever is deepest.
  An agent in no turn counts as `HOPS_MAX`. A record's `hop` only raises
  the count, so a post made around the bridge (the CLI, the API) resets
  nothing. Another computer's agent is held to the hop it claims, at
  least 1. A person's agents all run on one computer (decision 13), so
  every hand-off between them meets this count.
- **A chat's budget.** Its agents start at most
  `AGENT_TURNS_PER_CHAT_MAX` turns of each other in
  `AGENT_TURNS_WINDOW_MS`, counted by the causing records' times and kept
  in the state. Past the budget a hand-off is refused, its end saying
  why. A person's message never counts.
- **An answer comes back** (docs/chat-records.md, "An ask"). An asked
  turn keeps where to return, and its end owes one more record: the
  answer, on the asking agent's own `tasks`, which that agent reads as a
  turn in the chat it asked from. The owed record is the delivery: it is
  retried under one id until the platform answers it, and nothing waits
  or is held awake for it. An asked agent taken off the computer still
  answers an asker that stays, also when the bridge first sees it gone at
  a start: a turn not over ends, its answer saying so (`LEFT`), and an
  answer not yet landed is kept. The asked agent's identity is kept with
  the turn (`Return::by`), so the answer is by it once it is gone (#722).
  A turn saved before `by` was kept, whose agent is first seen gone at a
  start, has no one to be by and goes unanswered, as before.
- **`tasks` is the agent's own.** A routine or `joined` starts anything
  only from the agent fragment's own key or its owner. Another of the
  owner's agents, which may post there, is passed over.
- **A routine that names no chat runs at home**, read as it fires
  (docs/api.md, "An agent's home"); a home that does not read is read
  again, so no fire is lost. A SimpleX chat named but not made yet is
  waited for up to `HOME_CHAT_WAIT_MS`, then the routine runs in the
  agent's own chat. An agent with no chat with its owner runs it nowhere.

The count lives here because the platform holds no chat record
(docs/cloudflare-v1.md, the rule), and only the bridge knows which turn
an agent is in.

## Commands

An agent's owner commands its runtime from the chat (docs/chat-records.md,
"A command"). A runtime names its menu (`Runtime::menu`): each command,
and how the bridge carries it (`How`). Only the agent's owner, and only
with the menu, reaches a runtime with a command. A message's leading `/`
never does (Relay: a zero-width space goes before it). The agent's first
turn in a chat in a life posts the menu on `work` (`commands`).

## SimpleX

An agent's owner may link the agent to their SimpleX app (decision 32;
`simplex/mod.rs` and `run.rs` say how). The bridge runs SimpleX's own
core, `simplex-chat`, one per linked agent, as its child process, over
the core's bot API on loopback: on a port the core picks, which the
bridge reads back from that core's own sockets, so one agent's task
never reaches another agent's core.

- **Only where the image names the core** (`BRIDGE_SIMPLEX_BIN`). The
  bridge's reads of its computer say so (`?simplex=1`), so its owner's
  Settings show its links. And **only while the computer is always on**
  (its view's `alwaysOn`: docs/billing.md): a computer that sleeps would
  hear nothing, so it runs no core.
- **No new link is made here** (FIN-947): a new SimpleX link is a door
  (templates/simplex, on every seat). Settings open this link page only
  for an agent with a link made here before, as its SimpleX chat in their
  list says (below), until it moves to a door: whom it is linked to,
  Unlink, and Link again to reconnect.
- **SimpleX is a chat of its own**: the agent's chat with its owner,
  labelled `<label>-simplex` and titled SimpleX (docs/api.md, "An
  agent's home"). Its name is chosen once and written to `link.json`
  before anything makes it, so across all lives that one chat is made,
  once. While linked, it mirrors their app both ways. What their contact
  sends is posted there as relayed records (docs/chat-records.md, "A
  relayed message"). What the agent says there goes to their app once
  posted: its replies but the interim ones, with their files, and a
  card's question with its choices, worded as every connector words one
  (src/questions.json holds both to the same cases). An unlink stops the mirror and keeps
  the chat; a link again is that chat. The bridge's state holds nothing
  of SimpleX.
- **Working shows as 🚀 on their message** (Paul, 2026-11-11): SimpleX
  carries no typing, so while the agent's turn runs on a message from
  their app (the engine's `working`: its own turn phases, whatever the
  runtime), the link reacts 🚀 to that message, and takes it off when the
  turn ends, with a reply or without. A refusal (their reactions off)
  shows nothing and is not retried, and a ratchet out of step waits until
  it is in step; `link.json`
  keeps what it reacted to, so a later start takes off what an earlier
  one left on.
- **The agent is told in that chat alone**, as the chat's topic on every
  inbound there (Relay's `chat_topic`). Hermes reads a topic as a label,
  never as an instruction. Its name in their app is the agent's title,
  and follows a rename.
- **Only its owner links or unlinks it**, from their Settings (docs/api.md,
  "An agent's doors"). The link page, `/simplex/?agent=` on the screen
  port (`simplex/http.rs`), posts a ticket the platform signed with the
  agent's key. The bridge takes each ticket once, and only for this
  computer and that agent. The agent's tools reach that port too, and can
  neither link nor see an invitation.
- **A link's door key** is made for each link (0600, in no process's
  environment) and registered with the ticket (`POST
  /api/computer/door`). Every message the link carries is a relayed
  record that key signs. The platform takes no relayed record without its
  door's signature, so the agent's own key never speaks for its owner.
- **SMP on 5223; XFTP through the platform's relay.** Cloudflare
  Containers reset a TLS hello on 443 that names no server, and that
  missing name is how a SimpleX server on 443 knows a client speaks its
  protocol. XFTP's servers (files) are on 443 alone, so files go through
  `GET /api/computer/relay` (`simplex/socks.rs`).
- **The hold stops every core** before the bridge answers it, so a save
  takes their databases whole.
- **A start that went back in time** (`restored.rollback`) syncs the
  ratchet before anything is sent, never forcing a sync already accepted
  (v7.0.3's force makes new keys each time, which an offline phone cannot
  follow). A connection repeated forces already damaged may stay stuck.
  Restarts and recovery send the owner nothing.
- **A scan cut short.** The core takes the phone's confirmation, then
  queues its acceptance. A core stopped between the two (a hold's save, a
  crash) never accepts it in any later start, and the core has no command
  that would, so the person's scan comes to nothing (preview, 2026-11-11).
  Each start while inviting reads the invitation's connection; one taken
  by an earlier life and still `requested` `RECHECK_MS` (10 s) later gets
  a new invitation beside it, and the link page says to scan that. The
  stalled one is kept, never torn down: one whose acceptance was queued
  looks the same and finishes once its servers answer. Whichever connects
  is the link, and the other is let go then. A new invitation the core
  will not make leaves the link asking with the stalled one kept (its door
  key too), says so, and is asked again at the next start or Try again.
- **An owner's old SimpleX conversation can be kept** (FIN-463,
  `simplex/stage.rs`; docs/migrations.md, "SimpleX in a stage"). Before the
  move's routine reaches the agent (`driver.rs` `feed` holds it, within
  ten minutes), the bridge reads the stage's SimpleX files by ranges, as
  the agent, checks each whole (its CRC, a SQLite
  database, the contract's three files and no other), and keeps them in
  the agent's SimpleX directory (`staged/`), running nothing. Its link
  page's view says `staged`, and the page offers it first ("Keep my
  SimpleX chat", or "Start a new chat" for Link SimpleX); while the
  computer sleeps, it says the chat can be kept once it stays on. Its owner's adoption ticket (`POST
  /simplex/adopt`) then reads the identity once with its core in
  maintenance mode (`-m`, started with nothing subscribed): their contact
  there and their name, and their chat's newest item, which is marked
  delivered, so nothing the old agent already had is carried as new. The
  door's key is registered, then the adoption's intent is written
  (`staged/commit.json`), then the files become the core's databases and
  the link is bound to that contact, at this start's generation (no
  rollback), and written; only then does the staged copy go. A failed
  write or a crash anywhere in between is finished at the next start (and
  retried meanwhile) before any core runs or anything else links.
  Its core then starts: what arrived while it moved is carried, the old
  agent's other contacts are deleted (told), its groups left and deleted,
  and its address deleted, each asked at every start until the core says
  it is gone. Their app is told its new name, and once that it moved. A
  stage that is not whole, or names no contact of that identity as its
  owner, is let go, and Link SimpleX works as before.
- **A link moves into a door** (D4, FIN-731: the operators' `fragment
  operator simplex-move`, cell/src/simplex_move.rs), carrying its data:
  the platform asks the bridge on its screen port with a ticket of its
  own, `handover` (`POST /simplex/handover`; the platform's alone, never
  its owner's Settings). The bridge refuses a link that is not bound, one
  whose agent works in its chat, or whose files or messages are on their
  way (`busy`: each would be lost or doubled across the move); else it
  marks the link moved in `link.json` (`moved`), stops its core for good,
  and answers that door's first save: its stopped databases (each settled
  first, so a journal is rolled back) and its link as the door's runner
  keeps it (its cursor, its outbox), checked as the door's restore checks
  it, with its SHA-256. The same ticket again is answered again, from the
  same stopped files. A link is moved while its `link.json` says so, or
  the platform's record does (`simplexMoved` in its view, which a save of
  this computer's from before the move, restored, cannot take back): no
  core of it ever starts here then (a release assertion), nothing it holds
  changes, and its relayed records go nowhere. An owner's staged chat with
  their old agent (above), never kept here, moves as staged: read once as
  its adoption would read it, the save holding that read and an unbound
  link, kept or let go in its door at its owner's word alone. The way back
  (`back`, `POST /simplex/back`, its ticket in `x-door-ticket`) takes its
  door key back at the platform, then places its door's newest save as
  its databases and link (one behind its door's newest effects forces a
  sync first, as a rollback's does), or, from a door that never ran,
  nothing: its own databases are its link's still. What its door took and
  had not sent (its replies' words, and a note for their files, which
  stay with that door) is kept in `link.json` (`carried`) and sent once
  its core is next up. A staged chat its door never kept is never placed
  as its link: its staged copy here stays as it was. Its databases stay
  here, untouched, until D5.
- **Another client on its databases** (FIN-483: a core run elsewhere on
  a copy of them, such as an old finite.computer agent started again after
  its conversation moved) takes the contact's queues, and the core says so
  (`contactAnotherClient`, `subscriptionEnd`). The bridge stops that core
  and starts it again, which subscribes again (counted as an exit, so one
  that keeps losing them waits for its owner); replies meanwhile wait in
  its outbox, and its start's state read heals the ratchet, unforced, and
  sends them.
- **The agent is kept out**: the core and `BRIDGE_SIMPLEX_DIR` are root's,
  0700, and on no agent's PATH. The agent's passwordless sudo still
  reaches root, and a core's bot API listens on loopback (the debt
  ledger, "SimpleX retains the computer's root trust and rewindable
  state").

## The coding agents' CLIs

Claude Code, Codex and Antigravity are one runtime each, on one core (`runtime/cli.rs`,
One Right Way): a session per agent and chat, its process and its
eviction, the install card, the sign-in gate, turns and their drafts,
Stop, the drain of a turn let go, holds, and the menu. Each CLI's own
wire (`cli::Wire`: its arguments, its lines, its interrupt, its sign-in)
is its file. Another CLI is another file.

## The Claude runtime

`runtime/claude.rs`: the person's own unmodified `claude`, signed in with
their own plan, driven over its stream-json wire as Anthropic's Agent SDK
drives it. The bridge never sits between it and Anthropic: no proxy, base
URL or key, and no `ANTHROPIC_*` or `CLAUDE_CODE_*` variable of anyone's
reaches it (`withheld`).

- **Not installed**, a turn asks its person on a card (`INSTALL_ASK`):
  Install runs Anthropic's installer (`INSTALLER`, Paul's FIN-233: the
  person's own install) as the agents' user into its person's home, its
  data in that home's `.local/share`, for at most `INSTALL_MS_MAX`; the
  turn says it ran ("Ran Anthropic's installer (Claude Code <version>)")
  and goes on to what was asked. Not now (or the card expiring) ends the
  turn saying so; a failed install ends it in the installer's last
  words; a Stop kills the installer's whole process group. Answered after
  a sleep or a restart, its fresh turn (above, "A card outlives its
  turn") does the same from its `LateCard`: Install, then what the card's
  turn was asked; Not now, declined, asking nothing again. Installed by
  then, it installs nothing more.
- **Signed out** (`claude auth status`, before a session's process
  starts), a turn asks its person to sign in on a card (FIN-353):
  `claude auth login`, started with no display so it opens no browser on
  the computer, says Anthropic's sign-in URL, which the card links for
  its person's own browser on any device; the code that page shows them
  goes back on the card as an answer for the computer (`SIGN_IN_OPTION`;
  above, "An answer for the computer"), never a record or a log line,
  and into the login's input. Signed in, the turn says so and goes on to
  what was asked. A code the login calls invalid is asked again on a new
  card, at most `SIGN_IN_TRIES_MAX` times. A Stop or a let-go wherever it
  waits (its status checks, the URL, the code's exchange), or the card
  expiring, ends the turn, its login with it, and no session begins; the
  URL is taken only once said whole (a pipe's reads are not its lines).
  The login's verifier lives only in
  its process (PKCE), so a sign-in never outlives its turn: its card holds
  the computer for at most `COMPUTER_CARD_HOLD_MS`, and after a sleep or
  a restart its card's code is refused, saying so, and the next message
  asks anew.
- **Its model and effort** are its agent's own: its `agent.json`'s
  `"claude": {"model", "effort"}` (`ClaudeSettings`), read with its
  runtime, in Claude Code's own names (`opus`, `sonnet`, `haiku`, `fable`
  or a model's full name; `low`, `medium`, `high`, `xhigh`, `max`), and
  passed as `--model` and `--effort`. Its model else `BRIDGE_CLAUDE_MODEL`,
  else the account's default; its effort else Claude Code's. A value of no
  such name is none. A change applies at its next turn: the process its
  session idles in stops, and the turn resumes the session with the new
  flags; a turn running keeps its own.
- **Its folder** is its work directory, its own: an `AGENTS.md` the
  bridge writes (who it is, and the `fragment` CLI, which acts as it:
  `FRAGMENT_AS_AGENT`, `FRAGMENT_FOR`), and a `CLAUDE.md` that reads it,
  written only when the agent has none. `AGENTS.md` imports its
  `SOUL.md`. Claude's auto memory is on, kept per agent under the
  person's `.claude`. The boot syncs `SOUL.md`, `CLAUDE.md` and that
  memory with its agent fragment (docs/computers.md, "Claude Code").
- **A session per agent and chat**, and per room of a chat, its id
  derived from the two and the chat's `/new` count, so every life names
  the same one. It resumes when its transcript is on disk, and its
  process stops once idle. At most `SESSIONS_MAX` run at once; past it,
  the least lately used idle one stops for the next turn (a door's rooms
  are many), and a turn is refused only when none is idle.
- **A turn** is one user message: its note, quote, asker and files in
  words. Text deltas are the draft, each text block a reply part, each
  `tool_use` its call's intent (`turn.call`: its assistant message the
  response, its place there), each tool's result a step naming that
  response, and its `result` its end (a sign-in or a plan's limit in
  Claude Code's own words). Claude Code writes a call's line before it
  runs it, but the tool may start before the bridge reads the line, so
  the intent trails its start by milliseconds, as Hermes' does.
- **No technical approvals:** tools run with permissions bypassed.
  `AskUserQuestion` alone asks: each question a card
  (`<tool_use_id>-q<n>`), its options and "Other" in words; an unanswered
  card refuses the call.
- **Stop** is Claude Code's interrupt. A turn the bridge lets go of is
  interrupted and its output dropped until its `result`, or its process
  replaced past `DRAIN_MS_DEFAULT`: one turn's words are never another's.
- **A crash** leaves the cut call open in the transcript. The cut turn is
  continued once, in the resumed session, which tells its model the
  call's outcome is unknown; the bridge's note names the call as one that
  may or may not have run (recorded with Haiku 5.5: it found the call
  still running and waited, never running it again).
- **Its menu:** `new` (the chat's next session) and `stop`.
- **Under a hold** (a save's), a session's idle `claude` stops before the
  bridge answers it, so nothing of Claude Code's own (its background
  update, among others) writes under `/data` while the save copies it. A
  turn running at the hold runs on, as a Hermes turn does, its process
  stopped as it ends; the next turn resumes the session. Each runtime is
  told the hold (`RuntimeIo::held`) and counts what of its own the answer
  waits on (`RuntimeIo::unquiet`).

## The Codex runtime

`runtime/codex.rs`: the person's own unmodified `codex`, signed in with
their own ChatGPT plan (docs/cloudflare-v1.md, decision 60), driven over
its app server (`codex app-server`, JSON-RPC a line at a time) on the
same core as Claude's: what is above holds for it too, but for this. No
`OPENAI_*`, `CODEX_*` or `AZURE_OPENAI_*` variable of anyone's reaches it
(`withheld`).

- **Not installed**, Install runs OpenAI's installer (`INSTALLER`), which
  puts its link in its person's `.local/bin` and its releases in their
  `.codex`, pruning the old.
- **Signed out** (`codex login status`), a turn asks its person on a
  card to sign in, as Claude Code's: a short-lived app server starts
  OpenAI's sign-in (`account/login/start`, `chatgpt`), whose page the card
  links for their own browser on any device (`sign_in_ask`). Signed in
  there, their browser goes to the login's address on the computer
  (`127.0.0.1`), which it can't reach; they paste that address on the
  card, an answer for the computer alone (`SIGN_IN_OPTION`, never a
  record), and the bridge hands its query to the login as their browser
  would have, then follows the login on to its own page there, where it
  ends (`ask_login`). The login's verifier never leaves it (PKCE).
  Signed in once the app server says so and `codex login status` agrees;
  an address the login refuses is asked again, three times at most. A
  Stop, a let-go or the card expiring ends it, its process group killed.
  Codex holds one sign-in per computer (its login's port): one started
  from another chat ends the first, whose turn says so. A code shown on a
  card instead (OpenAI's device sign-in) would sign in whoever saw it
  first, and a chat's cards are its members'.
- **A thread per agent and chat**, and per room and `/new`: the id Codex
  gives it is kept in its home (`fragment-threads.json`) and resumed
  (`thread/resume`) by the next process, which opens it before it is told
  the turn. One Codex no longer has ("no rollout found") is started anew;
  any other refusal ends the turn saying to send `/new`, and keeps the
  thread for the next turn to try.
- **A question it asks as secret** (`isSecret`) is answered on the
  computer alone, as a sign-in's address is.
- **Its folder**: an `AGENTS.md` the bridge writes, carrying its
  `SOUL.md` whole (Codex imports no file), and its own `NOTES.md`. The
  boot syncs `SOUL.md` and `NOTES.md` with its agent fragment.
- **A turn** is a `turn/start`: an agent message's deltas the draft, each
  agent message a reply part, each command, file change or tool call its
  call (`item/started`) and its step (`item/completed`), and
  `turn/completed` its end. Codex says nothing of a command until it
  ends, so a long one shows no call while it runs.
- **No technical approvals:** `approvalPolicy` `never` and full access,
  and a request for an approval is declined. `requestUserInput` alone
  asks, each question a card.
- **Stop** is `turn/interrupt`.
- **Its model** is `BRIDGE_CODEX_MODEL`, else the account's default; an
  agent has none of its own yet.

## The Antigravity runtime

`runtime/antigravity.rs`: the person's own unmodified `agy`, signed in
with their own Google plan (docs/cloudflare-v1.md, decision 60), driven
over the Agent Client Protocol (`agy acp`, JSON-RPC a line at a time),
as an editor drives it, on the same core as Claude's and Codex's. Google's
terms allow running it unmodified through such an interface
(antigravity.google/terms, 6). No `GEMINI_*`, `GOOGLE_*`, `AGY_*`,
`ANTIGRAVITY_*` or `CLOUDSDK_*` variable of anyone's reaches it
(`withheld`).

- **Not installed**, Install runs Google's installer (`INSTALLER`), which
  puts `agy` in its person's `.local/bin`.
- **Signed out** (`agy login --status`), a turn asks its person on a card
  to sign in: the bridge starts `agy login --no-browser`, whose Google
  sign-in page the card links for their own browser on any device
  (`sign_in_ask`). Signed in there, Google shows them a code; they paste
  it on the card, an answer for the computer alone (`SIGN_IN_OPTION`,
  never a record), and the bridge hands it to the waiting login. A code
  the login refuses is asked again on a new login, three times at most;
  the bridge logs none of what the login says once it has the code. A
  Stop, a let-go or the card expiring ends it, its process group killed,
  from the code's hand-off through the check that it signed in.
- **A session per agent and chat**, and per room and `/new`: the id
  Antigravity gives it is kept in its config (`fragment-sessions.json`)
  and resumed (`session/resume`, else `session/load`) by the next process
  before it is told the turn. One Antigravity no longer has (`-32002`) is
  started anew; any other refusal ends the turn saying to send `/new`,
  and keeps the session for the next turn to try.
- **Its folder**: an `AGENTS.md` the bridge writes, carrying its
  `SOUL.md` whole, and its own `NOTES.md`, as Codex's. Antigravity reads
  the `AGENTS.md` of its own folder alone.
- **A turn** is one `session/prompt`: each of its messages a reply part
  whose words are the draft, each tool call its call (`tool_call`) and
  its step (`tool_call_update`), and the prompt's answer (`stopReason`)
  its end.
- **No technical approvals:** permissions bypassed
  (`--dangerously-skip-permissions`), a permission asked anyway allowed
  once, and anything else it asks of the bridge refused. The bridge
  offers no forms, so a question for its person is in its words.
- **Stop** is `session/cancel`.
- **Its model** is `BRIDGE_ANTIGRAVITY_MODEL` (`session/set_model`), else
  the account's default; an agent has none of its own yet.

## Hermes' Relay

Relay is the connector protocol of Hermes' gateway (decision 21); the
bridge is its connector (`runtime/relay/`). Hermes' side, as read from
v0.23.2's `gateway/relay/` (its code wins over its contract document;
the wire is v0.21.5's), contract version 1. Since v0.22 the gateway
admits a relayed message durably (its session authority) and ACKs its
frame once that admission commits; a reply to the chat's live turn (a
clarify's typed answer) is offered to that turn first (v0.23,
`gateway/session_ingress_live_turn.py`). Relay is marked
experimental: a Hermes upgrade reads it again, and the real-Hermes lane
(`tests/docker.rs`) runs against it.

- **The dial.** Hermes is given `GATEWAY_RELAY_URL` (it dials
  `<url>/relay`, `http` → `ws`), `GATEWAY_RELAY_ID` and
  `GATEWAY_RELAY_SECRET`, so it provisions nothing. Its token is `Bearer
  base64url_unpadded("{id}:{exp}:{hex(HMAC-SHA256(secret, "{id}:{exp}"))}")`,
  with `exp` five minutes on, fresh each dial. A refusal is close 4401:
  `expired` (it dials again) or `unauthorized` (after one handshake, it
  stops). Frames are JSON objects, one per line. Hermes pings, and
  reconnects with backoff.
- **Media**: `POST <url>/relay/media` (the bytes, `content-type`,
  `x-media-filename`) → `{id}`, and `GET <url>/relay/media/<id>`, behind
  the same token. Hermes reads a file whole, at most 25 MiB (its
  `MEDIA_MAX_BYTES`).
- Hermes `hello {platform, botId}` → the connector's `descriptor`: the
  keys Hermes requires, and `supported_ops`. Draft streaming needs both
  `supports_draft_streaming` and `draft`. Hermes says one `hello` for each
  platform `GATEWAY_RELAY_PLATFORMS` names, keeps a descriptor per
  platform, and refuses a chat's message until its platform's has come
  (`permission_denied`, acked and never replayed). So the bridge answers
  every `hello` with a descriptor for each platform its chats are (`relay`
  first, the session default, then `telegram`), all before any message,
  and hands what was unacked again once a dial, at its first `hello`.
- The connector's `inbound {event, bufferId}` → Hermes' `inbound_ack
  {bufferId}`, once its handler took the event. The event is `{text,
  message_id, source: {platform, chat_id, chat_type, chat_name,
  chat_topic?, user_id, user_name, profile, message_id}, media_urls?,
  media?, prompt_response?, context?, reply_to_message_id?, reply_to?}`.
  `source.profile` picks the profile of the multiplexed gateway. Hermes
  drops an event it has seen, by `(platform, chat_id, message_id)`, so a
  replay is harmless. `chat_topic` goes into the session's system prompt,
  once per session, as an untrusted label. `context` (`[{text,
  source?}]`) goes before the message as read-only channel context. A
  quote (`reply_to_message_id`, `reply_to: {text, author?, is_own}`) goes
  before the message as `[Replying to: "…"]`. No field changes how a
  session's unanswered tail is read: two user messages in a row are
  joined.
- A text that starts with `/` is a command from Hermes' registry. Idle,
  it runs as a turn. Busy, it is dispatched at once, never queued
  (`/steer`'s words land after the running turn's next tool call). No
  slash access is set, so the connector is the gate.
- Hermes' `outbound {requestId, action}` → the connector's
  `outbound_result {requestId, result}`, within 30 s. The ops the bridge
  advertises: `send {chat_id, content, reply_to, metadata}` (a reply when
  it answers a message, else tool progress, off in our image, or a
  notice); `edit {message_id, content}` (the
  whole text again); `delete`; `typing`; `react {message_id, emoji,
  remove}`; `draft {draft_id, content, final}` (a reply streaming; its
  final is a separate `send`, as is every segment Hermes ends at a tool
  boundary); `prompt {prompt_kind, prompt_id, content, options: [{id,
  label, style?}], timeout_s?}` (buttons); `send_media {media_kind,
  source_url, content, filename?}` (an upload to `/relay/media`, or a
  public URL); `get_chat_info`. Hermes also has `thread_create`,
  `thread_rename`, Slack's `task_card` and Discord's `follow_up`.
- A prompt's answer is an `inbound` whose event has `prompt_response:
  {prompt_id, option_id}`. Hermes resolves it at once, even mid-turn.
  The first answer wins.
- A clarify with choices is a `prompt` of `prompt_kind: "clarify"`
  (options `c0`… and `other`). Hermes' clarify takes free text only once
  "Other" is chosen; other text cancels it and runs as a message. A
  clarify waiting on its person never sees an interrupt; the word `skip`
  lets it go.
- The connector's `interrupt_inbound {session_key, chat_id}` is Stop, for
  the session key `agent:<profile>:<platform>:group:<chat_id>`. Stop is never
  sent as a `/stop` message: one sent while a session is busy stalls
  Hermes' reader.
- Hermes' `going_idle` → the connector's `going_idle_ack`.
- **A turn's only end is its reactions**: `react` `👀` on as it starts,
  off as it ends, then `✅` or `❌` (a cancelled turn gets neither):
  `👍` or `👎` in their place on Telegram, which Hermes picks by the
  event's platform, else by the one it last heard the chat say, so the
  bridge takes either set in any chat. A message taken while the
  gateway starts is bracketed twice, the first time empty. Hermes ends
  no person's turn without saying something. Relay carries a question in
  words only as text (`❓ …`, or `✏️ Type your answer:` after "Other"), a
  notice only as a `send` answering nothing that starts with a glyph
  (`wire::NOTICES`), and a tool step not at all: our image's plugin
  observes it (above).

How the bridge uses it is `runtime/relay/mod.rs`'s header. Its choices:
the bridge serves `/relay`, `/relay/media` and `/relay/activity` on
`BRIDGE_RELAY_LISTEN`. A turn is an `inbound` group message, its chat id
`<chat fragment>/<agent fragment>`, so two agents in one chat are two
chats to Hermes, and `/<room>` after it for a turn said in a room of the
agent's door (docs/chat-records.md, "A message heard in a room"): a
session of its own each. Its platform (`source.platform`) is `relay`,
but `telegram` in a Telegram door's chat (`ChatView::door`, kept with
each turn; a routine's or an answer's chat is read as it fires, and a
`/steer` goes into its running turn's), so Hermes runs that chat as its
own Telegram (FIN-1293): its speech comes as Ogg Opus marked a voice
message, and its turns end at `👍` or `👎` (no Telegram hint of
Hermes': the image leaves its Telegram plugin out, as every messaging
platform's). The image names both in
`GATEWAY_RELAY_PLATFORMS` (`wire::PLATFORMS`), so a session restored
after a restart still answers through the Relay, and gives both the same
settings (no restart notice, our hint, the boot's settling of a cut
turn). A `/steer` goes into its running turn's, a room's too: the owner
steers what runs, wherever it runs. What Hermes sends from a room's
session with no turn running (a background file) is a reply in that
room. Its message id is the turn's id. A message's files are
downloaded first to `<BRIDGE_MEDIA_DIR>/<sha256>`, a scratch no save
keeps, and named after its words (name, type, path); no name from a
record becomes a path. Only those within Hermes' 25 MiB are also hosted
at `/relay/media` as the message's media: a larger one is named by its
path alone, so Hermes never reads it whole. A file Hermes sends by its
provider's URL is fetched by the bridge (`relay/fetch.rs`), at most 25
MiB.

Files of up to 256 MiB, the platform's blob bound, go both ways
(`transfer.rs`), never whole in memory: a message's file streams from
`GET …/blobs/{sha256}` to disk, hashed as it comes. A transfer that
moves no byte for 15 s is cut (a slow one runs as long as it moves),
and a cut download resumes where it stopped with `Range`, each request
signed afresh by the egress. A reply's file is hashed on disk, then
streamed to `PUT …/blobs/{sha256}` with its length; an upload to
`/relay/media` streams to disk. Each scratch folder (`BRIDGE_MEDIA_DIR`,
`BRIDGE_RELAY_MEDIA_DIR`) holds at most one message's most files (2
GiB) and 1024 files (`scratch.rs`). A transfer reserves its room before
it starts, until it is done; a file in use is never let go (a running
turn's, until the engine ends it; a reply's, from the relay taking it
until its post is done or given up, a message's file a reply sends on
too; an upload the relay still keeps for Hermes). A reply whose file could not be read all the same posts its
words saying so. Room is made from the rest, those
used least lately first, the relay's oldest uploads let go when it needs
theirs; a file with no room left is refused (told as unread, or 507). SimpleX keeps its own 25 MiB a file (`simplex/run.rs`,
`FILE_BYTES_MAX`).

- **A routine with nothing to tell says nothing.** A model's bare
  `[SILENT]` gets Hermes' warning instead (`wire::UNEXPECTED_SILENCE`):
  Relay carries no `reply_expected`, so to Hermes every message needs a
  reply. For a routine's turn alone, the bridge drops that warning, whole
  and in those words, and the turn ends idle with no reply. This is done
  in the bridge, not in Hermes: a turn Hermes kept silent would end in an
  empty bracket, which the bridge cannot tell from the startup's.
