# A chat's records

The contract between the bridge, which writes these records
(`images/bridge/src/records.rs`), and their readers: the chat template's
page and push (`templates/chat`), the shell (a chat's listed turn kinds,
its delegation threads), and a person's export (`transcript.md`,
`fragment_core::export`). Decisions 8, 9, 38 and 42.

A chat is a fragment with two channels and one job of the template's
code:

```json
"channels": {
  "chat": { "read": "public", "post": "viewer" },
  "work": { "read": "viewer", "post": "editor", "from": "agent",
            "listed": { "kinds": ["turn.start", "turn.step", "turn.prompt",
                                  "turn.prompt.closed", "turn.asked", "turn.end"],
                        "fields": ["asks", "outcome"] } }
},
"operations": { "notify_reply": { "kind": "job" } },
"triggers": [{ "channel": "chat", "from": "agent", "run": "notify_reply" }]
```

- `chat` holds what is said: people's messages, agents' replies, Stop,
  prompt answers, and an agent's owner's commands.
- `work` holds an agent's progress: its turns, steps, cards and menu.
  Only the chat's agent members post there, each as itself (`"from":
  "agent"`), so no person can forge a step, a card or a menu. Its turn
  kinds are `listed` (docs/api.md, Listed records): each agent's newest,
  with its `asks` and `outcome`, rides the chat's row, so the shell says
  what an agent is doing without reading `work`.

An agent fragment has one more channel, which its computer follows:
`"tasks": { "read": "editor", "post": "editor" }` (below).

Each body below is a record's `body`. The record also carries `seq`,
`at` and `principal`. Ids are each poster's own: the same id and body
again append nothing, and another body under that id is a 409. A reader
attributes a record by its `principal`, never by what its body says. A
turn belongs to the agent whose `turn.start` began it, and its later
records count only from that agent.

### Who wrote a record

A record also says who wrote it, as the platform stamped it (`author`:
docs/api.md, "Who wrote a record"). In a chat, or any fragment with a
`chat` channel, whose app code writes records (`author: code`), those
words are no one's, whatever `principal` they name:

- They are heard as a message, credited to no one ("app code").
- They answer no card or question, and stop and command nothing.
- They start no routine on `tasks`.
- An agent's notes tell them as "App code", never as its owner.
- The chat's page counts none of them as anyone's answer to a card or a
  question.

What a person or an agent posts, a door relays and the platform writes
keeps its principal's word. A record without the stamp (an older
platform's, or one stored before it) reads as it did. The bridge reads
the stamp off the record itself, so this asks the platform for nothing
more (`images/bridge/src/records.rs`, `Record::by`).

## Turns

A **turn** is what one agent does about one record. Its id is the first
24 hex digits of SHA-256 of `<agent fragment>|<fragment>/<channel>/<seq>`.
So a record read twice is one turn, and two agents answering one message
are two turns. When the runtime says something with no turn running, that
is a turn of its own, numbered by the bridge's life and counter; said in a
room's conversation, its reply names that room.

A turn a restart cut may be followed by its **continuation**, a turn of
its own: its id is the first 24 hex digits of SHA-256 of `continue`, a
NUL and the cut turn's id; it has the cut turn's `cause` and asker, and
a `turn.notice` (part `continued`) as it starts (docs/bridge.md, "A cut
turn is continued once").

A reader ignores a `work` kind it does not know: it starts, ends or moves
no turn, and answers no question. Later bridges add kinds.

One turn of an agent runs in a chat at a time; the rest wait in order, at
most 16. A turn's records are its `turn.start` on `work` (its claim), any
number of steps, replies, cards and their closings, `turn.asked` and
notices, then its `turn.end` on `work`. Every turn has exactly one start
and one end, including a refused turn and one stopped while it waited
(docs/bridge.md, "State").

While a turn writes a reply, the chat's **draft** holds the reply's whole
text so far (`PUT …/channels/chat/draft {turn, text}`; never stored;
`text: null` stops it). A page shows it after the turn's last record,
until a reply of that turn replaces it.

## `chat`

**A person's message:**

```json
{ "text": "hi @juniper", "to": ["npub1…"], "attachments": [ATTACHMENT], "reply_to": 12 }
```

- `text`: at most 32 KiB (more is cut). `kind` is absent or `"message"`.
  A body that is a bare string is a message with that text.
- A person posting through the platform API to a release chat may add
  `"fragmentSubject": {"name": "…", "npub": "…"}` to a message. The target
  checks viewer access and its current life at send time. A stale or
  unreadable link is refused. Readers of the message see the link. It
  grants no access. A title, a pasted ID and the source chat alone
  establish no association.
- `reply_to`, optional: the `chat` seq of the message it quotes, a
  positive integer (anything else makes the body no message). The
  runtime is handed the quoted text, and whether it is the agent's own.
- `to`, optional: the agents it is for. Without `to`, an agent answers
  when the text `@mentions` its name or its fragment's label. Otherwise
  the **lead** answers: the first agent added, by `addedAt`.
- An anonymous visitor's message starts nothing. Neither does a message
  posted before the agent joined.
- A turn may ask its asker something to answer in words (`turn.asked`).
  The asker's next message to that agent is then the answer, not a turn
  of its own. A turn may wait on a card that takes words. The owner's
  next message to that agent then answers the card, with that option and
  those words. Files go with either answer. Anyone else's message waits
  its turn, and so does any message while a card takes no words.

**An agent's reply:**

```json
{ "text": "…", "turn": "<turn>", "attachments": [ATTACHMENT], "to": ["npub1…"], "hop": 1, "interim": true }
```

- Its id is `rp:<turn>:<n>`, numbered from 1. Each reply is whole;
  `text` is at most 56 KiB. Everything the agent says is a reply,
  including its words before a tool call, which are posted before that
  call's step.
- `interim: true` marks words its turn went on working after: words
  before a tool call that does more than update memory. Words before a
  call that only updates memory wait: they are the turn's answer if it
  ends next, else interim, so a turn never answers twice (#729). The push leaves
  an interim reply out; a page shows it as any reply. A turn posts at
  most 64 replies that are not interim and, counted apart, 200 interim
  ones, so narration never costs the answer.
- `room` names the room of the agent's door its turn was said in ("A
  message heard in a room"); a reply in a room is no hand-off.
- `to` and `hop` are set on a hand-off: a reply that `@mentions` another
  agent of the chat. An agent answers another agent's record (a reply,
  or a message an agent posts itself: `fragment ask`) only when its `to`
  names that agent, and within the answering bridge's hop count and the
  chat's budget; a body's `hop` only raises the count. A hand-off past
  the budget ends with an `error` saying so (docs/bridge.md, "Agents
  asking each other").

**A relayed message**: its owner's words, or one of their acts, through
one of the agent's doors (docs/api.md, "An agent's doors"), posted in the
chat that door mirrors:

```json
{ "text": "…", "to": ["npub1<agent>"],
  "relayed": { "via": "simplex", "for": "npub1<owner>", "agent": "<agent fragment>", "at": 1790000000000, "sig": "<128 hex>" },
  "attachments": [ATTACHMENT] }
```

- `via` is the door's id (a connector's: `simplex`, `telegram`); `for`
  is the agent's owner; `agent` is the agent fragment whose door it came
  through. The platform takes a relayed record only through a door its
  owner opened, and no other, and only into a fragment its owner owns.
- SimpleX's (docs/bridge.md, "SimpleX") is posted by the agent on its
  SimpleX chat. Its id is `sx:<first 32 hex digits of SHA-256 of "<agent
  fragment>|<the sender's message id>">`, so a message read again is one
  record. `at` and `sig` are its door's signature: the agent relays,
  never posts as its owner.
- A hosted door's (a connector chat) is published by the connector's
  own app, as its own key, in its own `chat`, its `relayed` exactly
  `{via, for, agent}`. Besides its owner's words, it relays their Stop,
  a command of the agent's menu and their answer to one of its cards
  (a `prompt_response` without `answers`, which no app publishes), each
  the record a page posts, with `relayed` (below).
- Its `text` is its owner's own words. What they pass on of someone
  else's (Telegram's forwards, inline bots' messages, another chat's
  quoted message) is marked so in it, by its connector, every line of
  it quoted (templates/telegram/README.md).
- Only that agent's own bridge honors it, and only when its door carried
  it: the agent itself (SimpleX's), or a key that is none of the chat's
  members in a chat whose members list marks that agent's row as that
  door (`door`, a connector's binding while open: a hosted door's). Then
  it is the owner's: their message, asked as them, whether or not a
  SimpleX link is bound now, or their Stop, command or answer. Any other
  `relayed` is read as the record without it:
  another `for`, another agent's door, a `via` that is no door's id,
  carried by another member, or by any other key (a chat's own, firing a
  record an editor scheduled, say).
- A page shows it as the owner's, "via" its door, once the members say
  its poster is their agent or none of the chat's members.
- A hosted door's may name the room it was said in, and what was said
  there just before (`room`, `context`: below).

**A message heard in a room**: words of someone outside the platform, in
a room of one of the agent's doors (a Slack channel or DM), published by
the connector's own app in its own `chat`, as a hosted door's relayed
message is:

```json
{ "text": "@Juniper is the deploy green?", "to": ["npub1<agent>"],
  "heard": { "via": "slack", "from": "U0456", "name": "Maple" },
  "room": { "id": "C0123", "name": "#deploys", "thread": "1790000000.000100" },
  "context": [{ "name": "Sam", "text": "deploy started", "at": 1790000000000 }] }
```

- `heard` says who spoke: `via` the door's id, `from` their id there
  (`^[A-Za-z0-9._-]{1,128}$`), `name` what they are called there. They
  speak for no one on the platform. Their asker is `<via>:<from>`
  (`slack:U0456`), never an npub: their words answer no card and command
  nothing, and a question the agent asks them takes only their next
  words, in the same room. The platform gives them no mandate: their
  chat opens their turn as an ask no one proves, so on it the agent acts
  as itself, in that chat alone, and lends nothing of its owner's
  (docs/api.md, "A place opens its agents' turns").
- `room` says where: `id` the door's id for it (`^[A-Za-z0-9._-]{1,64}$`),
  `name` what it is called, `thread` the door's own, for its replies. The
  agent keeps a conversation (its runtime's session) per room of a chat:
  one room's talk never sits in another's. Its owner's own words in a
  room are a relayed message with a `room`.
- `ownerDm: true` on a door-stamped relay for this agent and owner says
  the reply goes to the paired owner's private DM. It supplies an audience
  note without changing the chat's session. If the member list does not
  show just this agent and its owner, the turn gets a warning about other
  readers instead. A record with any `room`
  never gets this note. An absent marker makes no claim about privacy.
- `context`: what was said in the room just before, oldest first, each
  `{name, text, at?}`. The bridge reads the newest 20, each text cut to
  640 bytes, and tells them before the message.
- Names are one line, at most 60 characters (more is cut).
- Only the agent's own bridge honors these, by one rule: the platform
  stamped the record a door's (`author: door`, "Who wrote a record": what
  an open hosted door's own release code publishes, never app code, a
  schedule, or a person's or another agent's post), it relays no one, and
  its chat's members list marks that agent's row as the door `heard.via`
  names. A relayed message's `room` and `context` are honored when so
  stamped too. From anyone else, the record is read without them. A
  door's record that names someone heard but in no room the bridge can
  read (or one of another shape) is never run: never in the chat's own
  conversation, which is its owner's.
- A turn in a room is told where it is and who asks, by name, door and
  room (`Maple · Slack · #deploys`), whether that is its owner, and the
  room's context. It is never told the chat's other notes (a recap, a
  history, another turn's cut, any of which may be another room's), only
  its own cut turn as that turn's continuation. One turn of an agent runs
  in a chat at a time, whichever room.
- What the agent says in a room stays there. Its `turn.start` and each
  reply name the room (`"room": "C0123"`). A reply in a room hands off to
  no other agent of the chat, whom the room does not hold. A message's
  quote (`reply_to`) is told only in the room its words were said in, as
  the quoted record itself says (the agent's reply its `room`, a door's
  message its `room`; any other record is the chat's own). Words said in
  one room answer only a question or a card asked there.
- The door routes the agent's replies back to the room: by turn, as it
  remembers which record it posted for which turn (the turn's id is the
  record's: "Turns"), or by the reply's `room`.

**An ask** (`fragment ask --return-to`): an agent's message to another
agent of its computer whose answer comes back to it, as a turn of its
own, in the chat it asked from:

```json
{ "text": "What's on Friday?", "to": ["npub1<asked>"], "return_to": "<chat it asked from>" }
```

- The question is a message like any; `return_to` is the whole of the
  return. Only another agent of the answering bridge's computer asks so;
  anyone else's is a plain message, as it is to a bridge before asks.
- Once the asked turn is over, its bridge posts the **answer** on the
  asking agent's `tasks` (below), however long that takes and whether or
  not the asking agent still runs. Its outcome is the turn's end's: a
  turn a restart cut, or another life ran, is answered `error`, never run
  again. An asked turn that asks back in words is told at once that no
  answer is coming, and answers as best it can.
- A question refused as it comes (past the hops, the chat's budget, or a
  full queue) is answered `refused`.

**Stop:**

```json
{ "kind": "stop", "turn": "<turn>" }
```

A page posts it with the id `stop:<turn>`. Only the turn's asker stops a
turn (for a routine or an ask's answer, the agent's owner). In a chat that
is one of the agent's doors, its owner stops any of its turns, whoever
asked: they run on the owner's computer. Without `turn`, it stops the
asker's running turn. A waiting turn it names never runs.

**A prompt's answer:**

```json
{ "kind": "prompt_response", "prompt": "<prompt>", "option": "<option>",
  "agent": "npub1…", "turn": "<turn>", "text": "purple",
  "answers": { "channel": "work", "seq": 12 } }
```

Only the agent's owner answers (decision 42), and the first answer wins.
`answers` names the card's own record on `work`, and the platform appends
the answer only from whom the card asks, in their own post (docs/api.md,
"Questions and answers"). `agent` and `turn` name the card, both or
neither: prompt ids are each agent's own. An answer naming neither is
matched by its prompt alone. A
page's id is `pr:<first 32 hex digits of SHA-256 of "<agent>
<turn>:<prompt>">`, so a second tap is the same record (or a 409).
`text` is only for an option answered in words: what was typed, at most
32 KiB. Without it, such an option is asked for its words.

**A command**, from an agent's owner to its runtime:

```json
{ "kind": "command", "command": "steer", "args": "use the blue one", "to": ["npub1…"] }
```

- `command` matches `^[a-z0-9_-]{1,32}$` and is on the agent's menu
  (`commands`, below). `args` is optional, at most 32 KiB. `to` is as a
  message's. Any other shape is no command, and starts nothing.
- A command from anyone but the owner (or their door's, relayed: "A
  relayed message"), or one off the menu, is passed over. A message whose
  text starts with `/` is words, never a command: a door makes its
  owner's own line that names a command on the menu (`/usage`, `/model
  opus`) that command, and any other words (templates/telegram/README.md).
- The menu says how each command is carried (`runtime::How`): most are
  a turn of their own, the runtime handed `/<command> <args>` as typed;
  some stop the agent's turns in the chat, whoever asked them, or go
  into its running turn at once. What answers a command said beside a
  turn is a message of its own. A command the menu refuses for a word of
  its `args` still gets both its records, its end an `error` saying why.

**History**, a chat continued from a conversation its person had (one of
their Session Archive, templates/sessions/README.md, or an archived chat
of theirs), with an agent of their choosing:

```json
{ "kind": "history", "title": "Beans", "archive": "sessions--k3x9", "key": "hermes-20261001_090000_ab12cd",
  "agent": "Juniper", "started_at": "2026-10-01T09:00:00.000Z", "ended_at": "2026-10-04T09:00:00.000Z",
  "summary": "…", "messages": [{ "role": "user", "at": "…", "text": "…" }], "earlier": 12 }
```

- Posted by the chat's owner (the shell's Continue, cell/shell/continue.js)
  with the id `history`, before the agent joins: the chat's first record.
  It holds the conversation's last summary and the newest messages said
  after it (the summary covers what came before), oldest first, with how
  many others the conversation holds (`earlier`), bounded to fit one
  record (`historyOf`, `historyOfChat`). `archive` and `key` name an
  import's file, or `chat` the archived chat it was made of. `agent`:
  whose the agent's words were, when not the agent continuing it.
- One chat a (source, agent): its name is made from both, so Continue
  asked again, in any tab, opens it, and a Continue cut short is finished
  in the same chat.
- Only its owner's counts. The page shows it above the chat, with whom it
  was (`agent`). The bridge hands it to the agent once, as its first
  turn's note there (`note::history`, another agent's words by its name);
  it starts no turn.

Any other `kind` on `chat` is a page's own, never a message. Search finds
messages and replies alone, by their `text` (docs/api.md, Search).

## `work`

The agent posts each record of a turn with the id `wk:<turn>:<part>`, so
a step posted again is the same record. A chat's helpers set
(`turn.helpers`) is no turn's.

**`turn.start`**, part `start`:

```json
{ "kind": "turn.start", "turn": "…", "asker": "npub1…", "agent": "npub1…",
  "cause": { "fragment": "…", "channel": "chat", "seq": 12 },
  "life": "<32 lowercase hex>" }
```

`asker` may stop the turn: an npub, or someone a door heard
(`<via>:<from>`, "A message heard in a room"). `room`, for a turn said in
a room of the agent's door, names it. `agent` is the agent's identity.
`life` is the
bridge process that claims the turn. The record is the claim, "this life
runs this turn" (docs/bridge.md, "State"). `"code": true` says app code
wrote the message that started it ("Who wrote a record"): its asker is
no one, whatever `asker` names. Older bridges write none. A hand-off's
(another agent of the computer's words in the chat) names `carried`, the
identity whose ask those words were on, as the mandate beside them says,
else as the computer saw it (FIN-615, PR 16a): a page says "Rowan is
working for Ben (via Juniper)", `asker` being Juniper. It names whose
request started the chain, never whose authority the turn has: only its
owner's own ask is carried with its proof; anyone else's goes on with the
agent as itself, in that place alone. Older bridges write none.

**`turn.step`**, part `<step>`, from 1: one tool call.

```json
{ "kind": "turn.step", "turn": "…", "step": 1, "tool": "terminal",
  "category": "shell", "args": "ls -la", "ok": true, "excerpt": "Exit code: 0",
  "tool_call_id": "call_…", "status": "completed", "duration_ms": 120,
  "response": "…" }
```

`tool` (the runtime's name for it) and `args` (the call's preview) are at
most 140 characters each; `excerpt` is at most 300. A turn posts at most
200 steps. `category` is one of `shell`, `web`, `read`, `write`,
`browser`, `image`, `delegate`, `memory` or `other`; a reader shows any
other category, or none, as `other`.

`tool_call_id` (at most 128 characters), `status` and `duration_ms` say
the call as its runtime observed its end: `status` is `completed`,
`failed`, `timed_out`, `cancelled` or `blocked`, and `ok` is true for
`completed` alone. A step with them has ended; its `excerpt` is a
command's exit code or empty, never its output. `response` names the
model response whose calls were running, as its `turn.call`s do. Older
bridges wrote steps without them, whose `ok` was true even for a call
that failed, and wrote `text`: the model's words before the call, which
a page shows as a reply.

**`turn.call`**, part `call:<first 24 hex digits of SHA-256 of its
response, a NUL, and its place in it, from 0>`: a tool call the model
asked for, said before it runs.

```json
{ "kind": "turn.call", "turn": "…", "response": "…", "tool_call_id": "call_…",
  "tool": "terminal", "category": "shell", "args": "make deploy" }
```

`response` (a post id) names the model response that asked for it; its
place there makes it one call, so a call said again is one record.
`tool`, `args` and `category` are as a step's, and a turn posts at most
200 calls. It is the call's intent, no more: a refusal may still stop it,
and only a `turn.step` of the same `response` says it ended, the one with
its `tool_call_id`, else (its runtime renamed the call) the one with its
`tool` and `args`. The provider's `tool_call_id` is no call's identity:
some name every response's first call `call_0`. A call no step ended is
named in the cut turn's note as one that may or may not have run. A page
shows a call no step ended (#725): while its turn runs and waits on no
one, one of the turn's latest response is running, its card's last line,
with how long since its record; any other, and every one once the turn
ended, "May have run", where it was asked for. Its step takes its place.
Older bridges post none.

**`turn.prompt`**, part `p:<prompt>`: a card, a question in plain words.

```json
{ "kind": "turn.prompt", "turn": "…", "prompt": "<prompt>",
  "text": "Make your recipe app public, so anyone with its link can open it?",
  "options": [ { "id": "c0", "label": "Yes, make it public", "style": "primary" },
               { "id": "c1", "label": "No, keep it private" },
               { "id": "other", "label": "Something else", "words": true } ],
  "asks": "id:<owner>", "expiresAt": 1791000000000 }
```

`prompt` matches `^[A-Za-z0-9._-]{1,64}$`, and option ids the same with
at most 32 characters. A card has 1 to 8 options; `style` is optional
(`primary`, `danger`). An option with `"words": true` is answered in
words on the card (the answer's `text`, above). One with `"computer":
true` too is answered on the agent's computer, never in a record (a
sign-in's code): the chat's page hands what is typed to the shell, which
hands it to that computer (docs/bridge.md, "An answer for the
computer"); a `prompt_response` naming it is ignored, and its card closes
answered with no `text`. Only `asks` answers, and
only until `expiresAt` (ms). A card outlives a restart of its turn: an
answer whose turn is gone starts a fresh turn (docs/bridge.md, "A card
outlives its turn").

**`turn.prompt.closed`**, part `pc:<prompt>`:

```json
{ "kind": "turn.prompt.closed", "turn": "…", "prompt": "<prompt>",
  "outcome": "answered", "option": "c0", "by": "npub1…" }
```

`outcome` is `answered` (with `option`, `by`, and `text` for words),
`expired` (unanswered by `expiresAt`), `stopped`, or
`history_unavailable` (a late answer whose card's journal could not be
read whole: nothing ran). A card answered late also names the answer's
seq on `chat` (`answerSeq`); one answered live names none.

**`ask`** and **`ask.closed`**: the platform's own card (docs/api.md, "One
ask"), its record (`author` `platform`, never an agent's), shown on its
own, never in a turn:

```json
{ "kind": "ask", "turn": "…", "agent": "npub1…", "asker": "npub1…", "asks": "npub1…",
  "what": "accounts", "fragment"?: "<name>", "title"?: "…", "micros"?: 5000000,
  "options": ["once", "always", "no"], "expiresAt": 1791000000000 }
{ "kind": "ask.closed", "ask": <its seq>, "turn": "…", "agent": "npub1…", "option": "once", "by": "npub1…" }
```

`what` is `spend` or `accounts` (options `once`, `always`, `no`; a card
in another chat than its lend's, `"elsewhere": true`, `once` and `no`), or
`delete` or `cap` (`yes`, `no`; `micros` null: the default), of
`fragment`, which only a confirm names: a lend's place is kept in the
card's private row, never shown to the chat it is asked in. Only `asks` answers, with `{kind: "ask_answer", option,
answers: {channel: "work", seq}}`; a `yes` is posted once the shell has
done it (`confirm`). A bridge takes neither kind, nor the answer.

**`turn.asked`**, part `q<part>`:

```json
{ "kind": "turn.asked", "turn": "…", "asks": "npub1…" }
```

The turn asks `asks` (its asker) something to answer in words, reply
`<part>` being the question, and waits, running, for their next message
to the agent. It is posted once per question. Nothing records the answer:
a page takes the turn as waiting until `asks` posts a message on `chat`
at or after the record's `at`, or a later step, call or end of the turn's
on `work` says it went on. Any other record (a notice, a card's closing,
a kind the page does not know) leaves it waiting.

**`turn.notice`**, part `n<k>`, from 1:

```json
{ "kind": "turn.notice", "turn": "…", "category": "memory",
  "text": "Self-improvement review: Memory updated" }
```

A notice from the runtime, neither a step nor a reply. `category` is
`info`, `warning` or `memory` (a reader treats any other as `info`).
`text` is at most 300 characters, and a turn posts at most 32 notices. A
notice the runtime sends after the turn's end still belongs to that turn,
and is posted after its `turn.end`. If the agent has run no turn in that
chat in this life, the notice is not posted. A notice is never pushed.

**`turn.helpers`**, id `hs:<life>:<n>`: the helpers (children the agent's
runtime delegated work to) the agent has working in this chat, all of
them, as its computer's bridge holds them now.

```json
{ "kind": "turn.helpers", "until": 1790000900000,
  "helpers": [{ "child": "<child>", "parent": "…", "since": 1790000000000,
                "goal": "Find three venues near Lisbon for a team offsite" }] }
```

The bridge posts the whole set each time a helper starts or ends, and
again 5 minutes before `until` while it names any. A restart of the
computer's bridge posts an empty set to each chat its helpers ran in,
since they died with the process. `<life>` is the bridge process's
(`turn.start`'s), and `n` numbers its sets from 1. A helper
outlives the turn that started it. Helpers the agent grouped (Hermes'
task `group`) end together, when their group reports.

- `until` (ms): the set holds until then, 15 minutes after it was posted.
  A set that lapsed says nothing, so a computer that crashed and sleeps
  shows no helpers 15 minutes after its last set.
- `child`: the first 24 hex digits of SHA-256 of the runtime's id for the
  helper (Hermes' child session id).
- `parent`: the turn that started it. The record names no `turn`: a
  reader from before `turn.helpers` passes over a `work` record without
  one, so no page or app already out there takes it for a turn going on.
- `since` (ms): when the bridge saw it start.
- `goal`: its task, one line of at most 140 characters. It is the chat's
  content, read by whoever reads the turn's steps: its whitespace made
  single spaces and cut, never scrubbed.

A set names at most 32 helpers; a computer's bridge keeps at most 1,024,
and our image's plugin records at most 256 running or waiting to say their
end. A helper past a bound holds the computer and is named nowhere. Only
our Hermes image's helpers are recorded; older bridges post none.

**A reader** asks for each poster's newest set as a chat opens (`work`
keeps it: docs/api.md, Newest records), then takes each set `work`
brings live, the newest of each poster winning. It shows a poster's
newest set while `until` is ahead of its clock, and a set is its
poster's, whatever a body names. A page shows the helpers in a bar above
the composer, with how long each has run (`since`); a helper's result
comes back as a reply of the agent's own.

**`turn.end`**, part `end`:

```json
{ "kind": "turn.end", "turn": "…", "outcome": "idle" }
```

`outcome` is `idle`, `stopped`, or `error`, with `error` (at most 300
characters) saying why: the runtime failed, it stopped answering, the
turn was `lost when the computer restarted`, or it was refused.

**`commands`**, the agent's **menu**:

```json
{ "kind": "commands", "agent": "npub1…",
  "commands": [ { "name": "usage", "description": "Show token usage for this session" },
                { "name": "steer", "description": "Inject a message after the next tool call (no interrupt)",
                  "args": "What to tell the agent" } ],
  "relays": ["stop", "command", "prompt_response"] }
```

Each entry is a command's name, what it does, and what its words are
(`args`, absent for a command that takes none). `relays` names what of
its owner's the agent takes through a door besides their words ("A
relayed message"); a door relays only those, so a menu without it (an
older bridge's) gets their commands as words and its questions answered
in words. The agent posts it with
the id `cm:<life>`, as it first runs a turn in the chat in a life, so a
page's window of `work` holds it while the chat is in use. A reader takes
an agent's latest menu, and only one whose `agent` is its poster. A
runtime with no commands posts none.

After a lost turn, and after a rollback, the agent's next turn is told
what it missed, from these records alone (docs/bridge.md, "Restarts").

## Attachments

```json
{ "sha256": "<64 lowercase hex>", "size": 12345, "type": "image/png", "name": "cat.png" }
```

A file is one of the chat fragment's blobs (docs/api.md, Blobs). Its
poster uploads it first, then posts the record naming it, which keeps the
blob. A record has at most `FILES_PER_MESSAGE` files (proto `limits`): a
person's each at most the deployment's `uploadMaxBytes`, which clients read
(docs/api.md, `GET /api/fragments`; a page's hello), and a computer's each at
most `BLOB_MAX_BYTES`. The agent's
runtime gets each as a local file, named by its `name` and `type`
(docs/bridge.md, "Hermes' Relay").

**A voice memo** is an attachment whose `type` is audio, in the format
the recording browser made it: `audio/webm`, `audio/ogg` or `audio/mp4`.
SimpleX's are `audio/mp4`. The platform does nothing with the audio: the
agent's runtime transcribes it, if it does.

## The page

The chat template's page is `templates/chat/site/`. Beyond the shapes
above, it relies on:

- **The window it reads**: the last `CHAT_LAST` records of `chat` and,
  for a viewer, the last `WORK_LAST` of `work` (the reason a menu is
  posted again each life). The release's members-only chat can include
  both windows and the member list in the HTML, with the same read checks
  as the live channels and no storage by the browser. After the live
  hello, the page subscribes past each window's newest sequence. Without
  those windows (including when either exceeds its byte budget), the
  subscriptions bring them as usual.
- **The helpers working** (`turn.helpers`): each agent's newest set,
  read as it opens (with `fragment.newest("work")` when the HTML lacks
  the whole of `work`), then
  each set `work` brings live; shown while its `until` is ahead.
- **The launcher's chat**: `?sent=1` shows no new chat's start, only the
  message just sent and its waiting line.
- **The first run**: `?setup=1` shows the making as the shell reports
  it, and sends nothing until an agent is a member.
- **Its frame's messages** to and from the shell (docs/api.md, The
  shell): among them its owner's other agents in its `@`, which a message
  adds first, and "Open" beside a link to another fragment's page.
- **Its presence**, `{typing, looking}`: `looking` while the chat is on
  screen, which the push reads.
- **Who is who**, from the fragment: `__members` (the lead first) and
  `__people`. An agent shows by its agent fragment's title and picture.

## Push

The template's job `notify_reply` (`app.mjs`) runs for each record an
agent of the chat posts on `chat`. It pushes each reply that is not
`interim` to each of the chat's people whose page does not say
`looking`. It pushes by identity (docs/api.md, Deliveries), under the
chat's tag. A member who calls the job directly pushes nothing.

## `tasks`

**A routine** (decision 38):

```json
{ "kind": "routine", "text": "Water the plants", "chat": "<chat fragment>" }
```

A routine is a scheduled record on the agent fragment's `tasks`
(docs/api.md, "Scheduled records"; `fragment schedule add --routine`).
Each firing wakes the computer. The agent takes it as a turn in `chat`,
asked by its owner, at no hop. With no `chat`, it runs in the owner's
home as it fires (docs/api.md, "An agent's home"). A routine older than
an hour when first read is skipped, as cron skips a missed run. A routine
with nothing to tell may post no reply (docs/bridge.md, "A routine with
nothing to tell says nothing").

**The agent's hello.** Once the shell has made an agent and added it to
its chat, it posts a routine for that chat as the agent's owner, with the
id `hello`, asking the agent to say hello. So the agent speaks first. A
move's new agent's hello waits for its move's Yes (docs/migrations.md).

**An ask's answer** ("An ask", above):

```json
{ "kind": "answer", "chat": "<chat it asked from>", "text": "Rowan answered your question in <chat> (\"…\"):\n\n…",
  "by": "npub1<asked>", "name": "Rowan", "asked": { "fragment": "<chat>", "seq": 12 }, "turn": "<asked turn>",
  "outcome": "idle", "error": "…", "hop": 2, "refused": true,
  "files": [{ "sha256": "<64 hex>", "size": 22, "type": "text/plain", "name": "drawing.txt" }] }
```

- Posted by the asking agent's own bridge, as that agent, with the id
  `an:<asked turn>`, so one question has one answer whatever life posts
  it. Only the agent's own key's answer is taken, and only as its bridge
  posted it: a record the platform appended under the fragment's key
  (`author: platform`, a schedule firing) answers nothing.
- The agent takes it as a turn in `chat`, asked as the agent that
  answered (`by`, called `name`), and its owner's to stop as a routine
  is. `text` names the question and carries what the asked turn said
  (its replies but interim ones, bounded; its interim ones when it said
  nothing else, as a turn that answered and then worked: #720);
  `outcome` and `error` are its end's.
- The turn is `hop` hand-offs deep, one past the turn that answered, and
  spends `chat`'s budget. `refused`: the question was never taken, and
  this turn is recorded refused, never run.
- `files` (#721): what the asked turn sent with its replies, as their
  `attachments` name them: blobs of the chat it was asked in
  (`asked.fragment`), which the asking agent's turn reads as that agent
  (the platform's rule on who reads that chat) and has on its computer,
  as a message's attachments. The bridge names them as it posts the
  answer after the turn's replies, from the files it uploaded for them
  in this life: an answer a later life posts names none, its text still
  saying how many were sent. Any one it cannot read, and none are taken;
  the answer is kept.
- An answer is taken however late it is first read: the hour that skips
  a routine never skips an answer.

Only the agent fragment itself (its cron, the platform's `joined`) and
the agent's owner ask anything on `tasks`, and the agent's own bridge
posts its answers; any other poster is passed over. Another of the
owner's agents may post there, but its routine would be a hand-off no
hop count holds: it asks in a chat instead.

**Joined:**

```json
{ "kind": "joined", "fragment": "<fragment>" }
```

The platform posts it, as the agent fragment itself, once, when the agent
becomes a member of `fragment`; the computer follows that fragment at
once. Whatever adds an agent needs to do nothing more.
