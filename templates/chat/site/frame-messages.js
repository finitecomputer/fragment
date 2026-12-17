// The messages between the shell (the platform's page) and the pages it
// frames: a person's fragments (a chat, an app's window, an agent's page)
// and their computer's ports (an agent's screen, its SimpleX link page).
// This module is their one definition (Paul's Fragment Way: the code is the
// truth; FIN-341): every message is `{fragment: <kind>, ...}`, its kind one
// of these, and docs/api.md (The shell) points here.
//
// The rules around them: the shell takes a message only from a frame it
// made, at that frame's own origin, and answers that frame alone; a framed
// page takes messages only from its parent at the platform's origin (the
// `__live` hello's `platform`). A page's message asks, never grants.
//
// The shell (cell/shell/, a symlink to this file) and the chat's page
// (templates/chat, telegram's too) name every kind through `KIND`; the
// pages that cannot import this file (the other templates, the cell's own
// `__files` and `__signin` pages, the alerts worker, the computer's ports
// in images/) send and take the same kinds as literals, held to these by
// cell/shell-tests/frame-messages.test.mjs, which also finds every kind
// here sent and taken.

export const MESSAGES = Object.freeze({
  // ---- a frame of the person's own fragment asks for their agents ----
  agentsAsk: {
    kind: "agents?",
    from: "a frame of a fragment the person owns → the shell",
    fields: "{principal?, busy?}",
    says: "Asks for their agents, answered `agents`, again whenever they change. A frame of a fragment shared with them gets no answer. `principal` (when known from bootstrap) lets the shell detect a stale cross-account frame cookie on direct opens. The shell takes it as a new page's hello: sent as the page is first shown, which may be after it holds something, it says so with `busy` (true), as `busy` would.",
  },
  agents: {
    kind: "agents",
    from: "the shell → that frame",
    fields: "{agents: [{identity, fragment, name, title, picture?, phase?, modelProviders?}], models?, setup}",
    says: "The agents their computer runs (`name` the label `@` uses, `title` and `picture` the face, `phase` the computer's), `models` and `modelProviders` from its view (`GET /api/computers/{id}`); `setup` the first run's chat's steps while its agent is made (`{steps: [{text, state: done | doing | todo | failed}], error}`), else null.",
  },
  addAgent: {
    kind: "add-agent",
    from: "a frame of a fragment the person owns → the shell",
    fields: "{identity, nonce}",
    says: "Asks to add one of their agents: the shell asks the person in its one ask dialog (\"Add Fred to …?\", Add armed after 800 ms) and only on Add makes the agent an editor of the frame's fragment. Nothing is remembered.",
  },
  agentAdded: {
    kind: "agent-added",
    from: "the shell → that frame",
    fields: "{nonce, identity, ok, error?}",
    says: "`add-agent`'s answer: `error` is \"declined\", \"not answered\" (90 s), \"busy\", or the API's refusal.",
  },
  retrySetup: {
    kind: "retry-setup",
    from: "the first run's chat → the shell",
    fields: "{}",
    says: "Tries a failed setup step again.",
  },
  // ---- a chat's page and the shell ----
  compose: {
    kind: "compose",
    from: "the shell → a chat it framed, once the chat asked `agents?`",
    fields: "{text}",
    says: "The chat replaces what was typed with it and focuses its composer; sends nothing; taken only from a person who may post.",
  },
  busy: {
    kind: "busy",
    from: "a chat → the shell",
    fields: "{busy}",
    says: "Whether it holds what no storage keeps (files chosen, a memo, a message on its way or failed, …): the shell does not reload under it.",
  },
  said: {
    kind: "said",
    from: "a chat → the shell",
    fields: "{}",
    says: "The person's message was sent there: a chat they archived is unarchived (`PUT /api/fragments/{name}/archived`), back in their sidebar.",
  },
  dockAt: {
    kind: "dock-at",
    from: "a chat → the shell, once its owner's shell answered `agents`",
    fields: "{left, width, bottom}",
    says: "Where the room above its composer is, in its frame's pixels (`bottom` up from the frame's bottom edge), again whenever it moves: the shell draws a card of the chat's agent there (a Vault ask's, FIN-1056), on its own page over the frame, never in it.",
  },
  dock: {
    kind: "dock",
    from: "the shell → that chat",
    fields: "{height}",
    says: "How tall a room to keep above its composer (0: none), under the shell's card: its messages scroll above it.",
  },
  forgetDraft: {
    kind: "forget-draft",
    from: "the shell → each chat, before signing out",
    fields: "{}",
    says: "The chat drops its stored draft, answered `draft-forgotten`.",
  },
  draftForgotten: {
    kind: "draft-forgotten",
    from: "a chat → the shell",
    fields: "{}",
    says: "`forget-draft`'s answer: its draft is gone.",
  },
  alertsAsk: {
    kind: "alerts?",
    from: "a frame of one of the person's chats → the shell",
    fields: "{nonce}",
    says: "Asks for the state of its alerts (docs/api.md, A chat's alerts are the shell's), answered `alerts`.",
  },
  alerts: {
    kind: "alerts",
    from: "a chat → the shell, and the shell's answer back",
    fields: "asked: {nonce, on, key?}; answered: {nonce, state: on | off | denied | unsupported | failed, subscription?, endpoint?, error?}",
    says: "Turns its alerts on or off (on: the release's chat alone), and the shell's answer to it or to `alerts?`.",
  },
  micAsk: {
    kind: "microphone?",
    from: "a frame of a fragment on the person's list → the shell",
    fields: "{nonce}",
    says: "Asks to use the person's microphone: the shell asks them once per app in its one ask dialog (\"Let Recipes use your microphone?\", \"an app shared with you\" when not theirs; one yes for every release chat), one ask open at a time across every frame, and none from a frame told Not now until the shell loads it again (a release chat's, its mic pressed again, asks again); Allow is kept on their row and the frame is made again, lent it. Answered `microphone`.",
  },
  micAnswer: {
    kind: "microphone",
    from: "the shell → that frame",
    fields: "{nonce, ok, error?, reload?}",
    says: "`microphone?`'s answer: ok when lent (at once if lent already); `reload` when its frame is being made again, lent it (made before the yes); `error` \"declined\" (Not now, or this frame told it before and not loaded again since), \"not answered\", \"busy\" (another ask is open), or the API's refusal.",
  },
  confirm: {
    kind: "confirm",
    from: "the release's chat → the shell",
    fields: "{nonce, what: delete | cap, name, micros?}",
    says: "A platform card's Delete… or Set cap…: the shell asks the person in its one ask dialog (\"Delete Recipes?\", armed after 800 ms) and on its button deletes the fragment `name`, or sets its cap to `micros` (null: the default), as them. Nothing is remembered.",
  },
  confirmed: {
    kind: "confirmed",
    from: "the shell → that chat",
    fields: "{nonce, ok, error?}",
    says: "`confirm`'s answer: `error` is \"declined\", \"not answered\" (90 s), \"busy\", or the API's refusal.",
  },
  // ---- any frame and the shell ----
  open: {
    kind: "open",
    from: "any frame the shell made → the shell",
    fields: "{url, title?}",
    says: "A URL of the frame's own origin opens a file's window; a page of another fragment of the deployment (the frame's origin with another name in its place) opens as that fragment's window. Anything else opens nothing.",
  },
  openLauncher: {
    kind: "open-launcher",
    from: "the focused frame of a listed fragment → the shell",
    fields: "{}",
    says: "Opens the launcher (⌘K inside a frame).",
  },
  theme: {
    kind: "theme",
    from: "the shell → a frame",
    fields: "{mode, mobile}",
    says: "Its light or dark mode, and whether it is laid out for a phone.",
  },
  sessionArchive: {
    kind: "session-archive",
    from: "the person's Session Archive's frame → the shell",
    fields: "{key} | {continue}",
    says: "`key`: the conversation it shows (null: its list); `continue`: a conversation to pick up as a new chat (the shell asks with which of their agents, or opens the chat one made of it).",
  },
  signinBlocked: {
    kind: "signin-blocked",
    from: "a fragment's `__signin`, or a page of it refused in a frame as signed out (`why: \"refused\"`), or `/auth/frame`'s note → the parent",
    fields: "{name, why?}",
    says: "The frame could not sign in, and why (docs/api.md, Frame sessions): the shell says so in its place; a minted frame refused says its browser kept its cookie from it.",
  },
  // ---- the computer's ports, Settings' and the desktop's ----
  screen: {
    kind: "screen",
    from: "the shell → an agent's screen page",
    fields: "{agent, name} | {agent, active: true}",
    says: "The agent's name, as the page loads and on a rename; `active`: its person is at the shell (a key, a press, the pointer, a touch), told to the screens on view at most every 30 s (screen-active.js), so a screen beside what they work in keeps streaming and one no one is at pauses (images/hermes/screen/attend.js).",
  },
  simplex: {
    kind: "simplex",
    from: "the shell → a SimpleX link page, and that page (Settings framed it, for its own agent) → the shell",
    fields: "to the page: {agent, name}; asked: {agent, want: link | unlink, home?}; answered: {agent, for, ticket?, error?, home?, homeError?}",
    says: "The agent's name as the page loads and on a rename; a door ticket for a link (docs/api.md, An agent's doors), a link's `home` setting its home and an unlink's taking it back.",
  },
  vaultLend: {
    kind: "vault-lend",
    from: "a Telegram connector's setup page (Settings framed it, offering a bot of its owner's Vault) → the shell, and the shell's answer",
    fields: "asked: {nonce}; answered: {nonce, ok, status?, error?}",
    says: "Use it: the shell lends the Vault secret it offered that frame to that connector as its `TELEGRAM_BOT_TOKEN` (`PUT /api/vault/{secret}/apps/{app}`: nothing else of the secret changes), and removes the connector's own token of that name, which would fill first: a Vault write a page may not ask itself (docs/secrets.md). The secret stays in the Vault. The page names nothing: only the frame's own offer is lent. `status` is the API's refusal's.",
  },
  // ---- an answer for the computer (docs/bridge.md, "An answer for the computer") ----
  cardToComputer: {
    kind: "card-to-computer",
    from: "a chat → the shell; the shell → its agent's computer's `/answer/` page",
    fields: "{agent, turn, prompt, option, value, nonce} (`agent`: to the shell its identity, to the page its fragment)",
    says: "A card's option answered on its agent's computer, never in a record (`computer` on the option: a sign-in's code). The shell takes it only from a frame of the person's own fragment and for an agent of their own computer, frames that computer's `/answer/` page unseen through a port ticket, and hands it on once the page says it is ready. Never kept, never logged.",
  },
  computerReady: {
    kind: "computer-ready",
    from: "a computer's `/answer/` page → the shell",
    fields: "{agent}",
    says: "Loaded, and ready for its `card-to-computer`.",
  },
  computerAnswered: {
    kind: "computer-answered",
    from: "a computer's `/answer/` page → the shell; the shell → that chat",
    fields: "{nonce, ok, error?}",
    says: "What came of a `card-to-computer`: taken, or why not, in words its person reads.",
  },
  // ---- an app's page and its comments (cell/comments.mjs; docs/api.md, Comments) ----
  commentsAsk: {
    kind: "comments?",
    from: "the comment picker in an app's page → the shell",
    fields: "{}",
    says: "Loaded: asks for its comments' state, answered `comments` (picking off and no pins while its window's Comments are closed).",
  },
  comments: {
    kind: "comments",
    from: "the shell → the comment picker in an app's page",
    fields: "{on, quiet?, pins: [{id, n, path, selector, atX?, atY?, atW?, atH?, resolved?}], focus?, puff?}",
    says: "Whether it picks (`on`: the pointer lights elements, and a click sends `comment-pick` instead of acting on the page; `quiet`, a box of the shell's open: nothing lit, and a press sends `comment-dismiss`), and the pins to draw, each at the spot it was clicked (`atX`, `atY`, thousandths of its element) on the element its selector finds on its page (none while its window's comment mode is off); `focus`, a thread picked from the window's list: its element brought into view, and its pin's place sent as `comment-open`; `puff`, a thread deleted: its pin goes up in smoke where it stood; `draft`, a new comment's spot while its box is open: an empty pin there (and its area, dashed).",
  },
  commentPick: {
    kind: "comment-pick",
    from: "the comment picker → the shell",
    fields: "{target: {path, selector, tag, text, html, width, height, viewport, atX, atY, atW?, atH?}, x, y}",
    says: "The element clicked while picking, or an area dragged out (`atW`, `atH`: its size in thousandths of the element holding it), as the page describes it (a hint, never a grant), and where (`x`, `y` in the page's view): the shell opens a box there for the comment's words.",
  },
  commentOpen: {
    kind: "comment-open",
    from: "the comment picker → the shell",
    fields: "{id, x, y}",
    says: "Its pin was pressed (or its thread brought into view for `focus`), at `x`, `y` in the page's view: the shell shows that thread beside it.",
  },
  commentPeek: {
    kind: "comment-peek",
    from: "the comment picker → the shell",
    fields: "{id?, x, y}",
    says: "The pointer came onto a thread's pin (`id`, its place `x`, `y` in the page's view): the shell shows a glance at that thread beside it; with no `id`, it left the pins and the glance goes.",
  },
  commentCancel: {
    kind: "comment-cancel",
    from: "the comment picker → the shell",
    fields: "{}",
    says: "Escape pressed in the page while picking: the shell stops picking.",
  },
  commentToggle: {
    kind: "comment-toggle",
    from: "the comment picker → the shell",
    fields: "{}",
    says: "C pressed in the page (not typing, no modifier, the page's own code not having taken it): the shell turns its window's comment mode on or off.",
  },
  commentDismiss: {
    kind: "comment-dismiss",
    from: "the comment picker → the shell",
    fields: "{}",
    says: "A press on the page while a comment box is open (`quiet`): the shell closes the box; the press acts on nothing.",
  },
  commentMissing: {
    kind: "comment-missing",
    from: "the comment picker → the shell",
    fields: "{ids}",
    says: "The threads of this page whose elements it cannot find now: the shell counts them apart, as the page having changed.",
  },
  // ---- the alerts worker ----
  openChat: {
    kind: "open-chat",
    from: "the alerts worker → an open shell",
    fields: "{name}",
    says: "Opens the chat an alert was for.",
  },
});

// Each message's kind by its name here (`KIND.busy` is "busy"): what the
// shell and the chat's page send and compare, so no kind is spelled twice.
export const KIND = Object.freeze(Object.fromEntries(Object.entries(MESSAGES).map(([name, m]) => [name, m.kind])));
