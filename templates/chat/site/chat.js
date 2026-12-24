// The chat template's page (docs/chat-records.md; docs/cloudflare-v1.md,
// decisions 8, 9 and 40). A chat is a fragment with two channels, you and
// your agents its members, and one job of the template's (app.mjs, served
// from the platform's release like this page) that pushes an agent's reply
// to the chat's people who are away:
//
//   - `chat`: what is said. People's messages (`{text, to?, attachments?}`,
//     posted here with an id of their own), agents' replies (`{text, turn,
//     attachments?}`), Stop (`{kind: "stop", turn}`), and prompt answers
//     (`{kind: "prompt_response", prompt, option, agent, turn, answers}`:
//     the card's own agent and turn, so an answer to one agent's card is
//     never another agent's that reused its prompt id, and its record on
//     `work`, `answers: {channel, seq}`, which the platform takes only from
//     whom the card asks; id `pr:<a hash of the three>`).
//   - `work`: an agent's progress, which only the chat's agents post
//     (`"from": "agent"`): `turn.start`, `turn.call` (a tool call asked
//     for, before it runs), `turn.step` (one ended), `turn.prompt`,
//     `turn.prompt.closed`, `turn.end`; and the platform's own cards
//     (`ask`, `ask.closed`: docs/api.md, "One ask"), shown on their own,
//     answered `{kind: "ask_answer", option, answers}`; a Delete… or Set
//     cap… is the shell's to ask and do (`{fragment: KIND.confirm}`).
//
// The page follows both (`subscribe`, from near their ends), and the chat's
// drafts: a turn's draft shows after the turn's last record, and the reply
// with the same `turn` replaces it. It lays them out in time: a person's
// message, an agent's steps as one card, its approvals as cards with
// buttons (enabled only for the identity the card asks), its replies, and
// how the turn ended when that was not plainly. Names come from the
// fragment (`__members`: its agents, the lead first; `__people`: names and
// pictures); an agent's color is chosen by its identity (agent-color.js,
// the agent template's), and the chat takes its lead's. Files go both ways as the chat's
// blobs (`fragment.blob`, read at `__blob/<sha256>`); a voice memo is one,
// recorded here (MediaRecorder) and shown as a player wherever audio is.
// "Notify me" subscribes this browser for its person, from a click
// (`fragment.push.register`; framed by the shell, the shell holds the
// subscription, `{fragment: KIND.alerts}`), and the page's presence says
// whether the chat is on screen (`looking`), so its person is not pushed
// while it is.
// `@` lists the chat's agents, then (when the shell framing it is its
// owner's) the owner's other agents, which the shell hands over on asking
// (`{fragment: KIND.agentsAsk}`); a message to one of those asks the shell to
// add it first (`{fragment: KIND.addAgent}`; the shell asks its person, in
// its own dialog), then names it in `to`.
// `/` lists the commands an agent's runtime takes from its owner (its menu,
// `{kind: "commands"}` on `work`), for the agent's owner alone; one typed
// whole is sent as `{kind: "command", command, args, to}`. A message sent
// while its agent works is marked queued until its turn starts, and its
// owner may Steer the running turn with it instead (`/steer`); one its
// card's asker sends while a card that takes words is open answers that
// card, and waits for nothing (the composer says so). Reply quotes
// a message (`reply_to`, its seq), shown above the one that quotes it.
//
// It speaks only chat records: nothing here knows which runtime an agent
// runs. The look is Skyler's (the Fragment UI handoff, 2026-10-02).

import * as fragment from "./__fragment.js";
import { colorOf } from "./agent-color.js";
import { controlledBy, controllerOf, running as ran } from "./control.js";
import { icon } from "./icons.js";
import { inline, renderMarkdown } from "./markdown.js";
import { renderAttachments as renderMessageAttachments } from "./media.js";
import { share, feedback } from "./response-actions.js";
import "./tooltips.js";
import { KIND } from "./frame-messages.js";
import { moreOf } from "./pages.js";
import { over, refusal } from "./limits.js";
import { contextOf, heardSpeaker, noteSaid, parseDoorFields, relayedOwner as relayedOwnerOf, roomOf, saidSince, speakerOf, viaLabel } from "./speakers.js";

// A message's text and files (docs/chat-records.md).
const TEXT_MAX_BYTES = 32 * 1024;
// The composer's draft in this origin's storage (`saveDraft`): {who, text, at},
// kept this long after a change.
const DRAFT_KEY = "fragment.chat.draft.v1";
const DRAFT_SAVE_MS = 300;
// The backlog a page reads: the chat's last messages, and enough of `work`
// for their turns (each turn writes two records or more there). Older
// messages come a page of CHAT_LAST at a time as the reader scrolls up.
const CHAT_LAST = 100;
const WORK_LAST = 1000;
// How far above (or below) the reader's view the next page starts loading.
const EARLIER_MARGIN_PX = 800;
// The messages a page holds at most, a window over the chat: past it, the
// side away from the reader goes, read again as the reader comes back.
const WINDOW_MAX = 600;
// Messages come while the reader is up the chat, kept aside for when the
// window reaches the end (each counted when it comes); the newest kept.
const ASIDE_MAX = 1000;
// After a message of one's own, wait for the agent's turn. Past this long
// the line says plainly that no reply has started; a wake can be slow, so
// while its computer starts (or owes a start) it doesn't count, and once
// it is up it counts from then.
const PENDING_MS = 90000;
const GETTING_READY = new Set(["starting", "sleeping"]);
// Typing shows to others until this long after the last keystroke.
const TYPING_MS = 4000;
// A draft no word came for in this long is let go (its writer went away).
const DRAFT_STALE_MS = 120000;
// Faces shown in the "here" line; more are counted.
const HERE_FACES_MAX = 5;
// Helpers the open bar lists, the oldest first; more are counted.
const HELPERS_SHOWN_MAX = 4;
// The `work` kinds of a turn this page reads (docs/chat-records.md). Any
// other (a later bridge's) is kept for paging, and changes nothing shown.
const TURN_KINDS = new Set(["turn.start", "turn.step", "turn.call", "turn.notice", "turn.prompt", "turn.prompt.closed", "turn.asked", "turn.end"]);
// Those that say a turn went on past its question in words (`turn.asked`):
// it waits on no one then. Its asker's answer is read from the chat.
const WENT_ON = new Set(["turn.step", "turn.call", "turn.end"]);
// Identities one `__people` call names (the platform's limit).
const PROFILES_PER_ASK = 64;
// The members are read again at most this often (an agent added later).
const MEMBERS_AGAIN_MS = 5000;
// A timer's longest wait (setTimeout's own bound).
const TIMER_MAX_MS = 2 ** 31 - 1;
// The shell's answer to adding an agent is waited for this long: its person
// answers its own dialog first (it gives up on that after 90 s).
const ADD_WAIT_MS = 120000;
// The owner's agents a shell may hand over, at most (a computer runs 32).
const ROSTER_MAX = 64;
// The shell's answer to what this browser holds for the chat's alerts is
// waited for this long (none: no shell frames the page), and to turning
// them on or off this long (its person answers the browser's question first).
const ALERTS_READ_MS = 5000;
const ALERTS_ASK_MS = 120000;
// A sending message's bubble's opacity (chat.css `.msg.user.sending`).
const SENDING_OPACITY = 0.55;
// The first run's steps a shell may show here (its `setup`), and their states.
const SETUP_STEPS_MAX = 6;
const SETUP_STEP = ["done", "doing", "todo", "failed"];
// A code for the computer alone (`computerField`): masked by CSS where it
// can be, and each password manager's own hint to leave its field be.
const MASKS = typeof CSS !== "undefined" && CSS.supports("-webkit-text-security", "disc");
const IGNORED_BY_MANAGERS = [["data-bwignore", "true"], ["data-1p-ignore", "true"], ["data-lpignore", "true"], ["data-form-type", "other"]];
const HANDLE = /^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?$/;
// A command's name (docs/chat-records.md), and the commands one agent's
// menu offers, at most.
const COMMAND = /^[a-z0-9_-]{1,32}$/;
const MENU_MAX = 64;
// A quoted message, as its quote shows it: its first characters.
const QUOTE_SHOWN_CHARS = 140;
const ROLES = ["public", "viewer", "editor", "owner"];
const atLeast = (role, floor) => ROLES.indexOf(role) >= ROLES.indexOf(floor);
const SUGGESTIONS = ["Build something", "Explore an idea", "Make a plan"];
const SHA256 = /^[0-9a-f]{64}$/;
// The recorder validates its finished clip against the cell's audio types.
const SHOWN_AUDIO = /^audio\/(webm|ogg|mp4|mpeg|wav)$/;
// A voice memo: the recorder's audio, asked for in this order (Chrome and
// Firefox record Opus, Safari AAC), at a voice's bitrate, for at most this
// long (it stops itself, and is sent), named by its type.
const MEMO_TYPES = ["audio/webm;codecs=opus", "audio/ogg;codecs=opus", "audio/mp4", "audio/webm"];
const MEMO_BITS_PER_S = 64000;
const MEMO_MAX_MS = 5 * 60 * 1000;
const MEMO_EXT = { "audio/webm": "webm", "audio/ogg": "ogg", "audio/mp4": "m4a", "audio/mpeg": "mp3", "audio/wav": "wav" };

// What a step does (its `category`, docs/chat-records.md): an icon, the
// verb it is named by while it runs and once it ran (its icon's name for
// assistive technology, and its words where the icon cannot say it), and
// what ends the verb before its arguments. A step of any other (`other`, or
// one from before steps said) is its tool's own name, in no tense.
const STEP_SAYS = {
  shell: ["terminal", "Running", "Ran", ""],
  web: ["globe", "Searching the web", "Searched the web", " for"],
  read: ["book-open", "Reading", "Read", ""],
  write: ["pencil", "Writing", "Wrote", ""],
  browser: ["app-window", "Browsing", "Browsed", ""],
  image: ["image", "Making an image", "Made an image", ":"],
  delegate: ["users", "Delegating", "Delegated", ":"],
  memory: ["brain", "Updating memory", "Updated memory", ":"],
};

// How a step's call ended, when its runtime says (its `status`), other than
// done: the words before its verb.
const ENDED = { failed: "Failed", timed_out: "Timed out", cancelled: "Cancelled", blocked: "Blocked" };

// What a runtime's notice is about (its `category`): its icon. Any other is `info`.
const NOTICE_ICON = { info: "info", warning: "alert", memory: "brain" };

/// A step as a line reads it: `{icon, verb, args}` ("Ran", `npm test`), as
/// it runs (`now`) or once it ran ("Failed running", for `ok: false`;
/// "Timed out running", for its `status`); the
/// verb ends as it joins its arguments ("Searched the web for") unless it
/// stands alone (`joined` false: an icon's name). A call whose turn ended
/// with no step for it (`maybe`) may have run: no more is known.
export function stepSays(s, now = false, joined = true) {
  const args = typeof s.args === "string" ? s.args : "";
  if (s.maybe) return { icon: Object.hasOwn(STEP_SAYS, s.category) ? STEP_SAYS[s.category][0] : "wrench", verb: "May have run", args };
  const failed = Object.hasOwn(ENDED, s.status) ? `${ENDED[s.status]} ` : s.ok === false ? "Failed " : "";
  if (!Object.hasOwn(STEP_SAYS, s.category)) {
    const tool = typeof s.tool === "string" && s.tool ? s.tool : "a tool";
    return { icon: "wrench", verb: `${failed}${tool}${args && joined ? ":" : ""}`, args };
  }
  const [icon, doing, did, joins] = STEP_SAYS[s.category];
  const verb = failed ? `${failed}${doing.charAt(0).toLowerCase()}${doing.slice(1)}` : now ? doing : did;
  return { icon, verb: `${verb}${args && joined ? joins : ""}`, args };
}

// How long a helper has run, as its bar says it: "<1 min", "4 min", "1h 5m".
function minutes(ms) {
  const m = Math.floor(Math.max(0, ms) / 60000);
  if (m < 1) return "<1 min";
  if (m < 60) return `${m} min`;
  return `${Math.floor(m / 60)}h ${m % 60}m`;
}

// How long, as a card's head says it: "40s", "3m 05s", "1h 5m".
function took(ms) {
  const s = Math.max(1, Math.round(ms / 1000));
  if (s < 60) return `${s}s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m}m ${String(s % 60).padStart(2, "0")}s`;
  return `${Math.floor(m / 60)}h ${m % 60}m`;
}

// Only the posting agent's own workspace is home. Other agents' paths
// remain distinct; the full arguments stay in the line's title.
function shortStepArgs(text, agent) {
  return text.replace(/\/data\/work\/([^/\s]+)\/(home\/)?/g, (path, owner, home) => owner === agent ? (home ? "~/" : "work/") : path)
    .replaceAll("/data/hermes/managed-skills/", "skills/");
}

/// Whether a turn's replies hold words an older bridge also kept on one of
/// its steps (`text`, at most 300 characters, cut with "…"): the turn's
/// answer said beside a housekeeping call was both, and shows once.
function repliedWith(replies, said) {
  const cut = said.endsWith("…");
  const words = cut ? said.slice(0, -1).trimEnd() : said;
  return replies.some((r) => (cut ? r.startsWith(words) : r === words));
}

// Keep a path's beginning and its filename, removing directories first.
// Arguments are bounded by the record; no tool name or shell syntax is parsed.
function middlePaths(text, room) {
  return text.replace(/(^|[\s=("'`])((?:~\/|\/|work\/|skills\/)[^\s"'`<>]+)/g, (match, before, path) => {
    if (path.length <= room) return match;
    const slash = path.lastIndexOf("/");
    const tail = path.slice(slash);
    if (slash <= 0 || tail.length + 2 >= path.length) return match;
    const head = path.indexOf("/") + 1;
    return `${before}${path.slice(0, Math.max(head, room - tail.length - 1))}…${tail}`;
  });
}

// Fit after layout and again on resize/open: a step is one line, its
// directories shortened in the middle before it ends in an ellipsis, so
// its filename stays, on phones too.
function fitStepArgs(node) {
  const text = node.dataset.short;
  node.textContent = text;
  if (!node.clientWidth) return; // a folded card's line, or one rolled past, is measured when shown
  if (node.scrollWidth <= node.clientWidth) return;
  let low = 1, high = text.length;
  while (low < high) {
    const room = Math.ceil((low + high) / 2);
    node.textContent = middlePaths(text, room);
    if (node.scrollWidth <= node.clientWidth) low = room;
    else high = room - 1;
  }
  node.textContent = middlePaths(text, low);
}

/// A media type without its parameters (`audio/webm;codecs=opus` is `audio/webm`).
export function essence(type) {
  return String(type ?? "").split(";")[0].trim().toLowerCase();
}

/// A duration as a clock shows it: `m:ss`.
export function clock(ms) {
  const s = Math.max(0, Math.floor(ms / 1000));
  return `${Math.floor(s / 60)}:${String(s % 60).padStart(2, "0")}`;
}

/// The `@name` words of a message, lowercased, in order, as an agent's
/// bridge reads them: a word is `[A-Za-z0-9_-]+` right after an `@` that
/// does not follow a word character, so an email address is no mention.
export function mentions(text) {
  return [...String(text).matchAll(/(?<![A-Za-z0-9_])@([A-Za-z0-9_-]+)/g)].map((m) => m[1].toLowerCase());
}

// A fragment's name at the start of its host's first label (docs/api.md, Names).
const NAME_AT = /^[a-z0-9](?:-?[a-z0-9])*--[a-km-np-z2-9]{4}/;

/// Whether `href` is a page of another fragment of this one's deployment:
/// its host is this page's with another fragment's name in front (a
/// branch's mark and the zone, the scheme and the port the same). The
/// shell that frames the chat decides again before it opens one.
export function fragmentPage(href, here = location) {
  let url;
  try {
    url = new URL(href);
  } catch {
    return false;
  }
  const mine = here.hostname.match(NAME_AT);
  const theirs = url.hostname.match(NAME_AT);
  return !!mine && !!theirs && url.protocol === here.protocol && url.port === here.port && url.hostname !== here.hostname && url.hostname.slice(theirs[0].length) === here.hostname.slice(mine[0].length);
}

/// `text` cut to at most `max` bytes of UTF-8, at a character's edge.
export function cutBytes(text, max) {
  const bytes = new TextEncoder().encode(text);
  if (bytes.length <= max) return text;
  let end = max;
  // back to the first byte of a character (not 10xxxxxx)
  while (end > 0 && (bytes[end] & 0xc0) === 0x80) end--;
  return new TextDecoder().decode(bytes.subarray(0, end));
}

function el(tag, cls, text) {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
}

const time = (at) => new Date(at).toLocaleTimeString([], { hour: "numeric", minute: "2-digit" });
const capital = (s) => s.charAt(0).toUpperCase() + s.slice(1);
const plural = (n, one) => `${n} ${one}${n === 1 ? "" : "s"}`;

function size(bytes) {
  if (!Number.isFinite(bytes)) return "";
  if (bytes < 1024) return `${bytes} B`;
  if (bytes < 1024 * 1024) return `${Math.round(bytes / 1024)} KB`;
  return `${(bytes / 1024 / 1024).toFixed(1)} MB`;
}

/// An agent's mark: its picture when it has one (its agent fragment's
/// `avatar.png`, served by the platform), else its image in its color. A
/// picture that does not load leaves the image.
function avatar(color, extra = "", picture = null) {
  const mark = el("span", `agent-avatar ${extra}`);
  mark.style.setProperty("--agent-color", color);
  mark.setAttribute("aria-hidden", "true");
  if (picture) {
    const img = el("img");
    img.alt = "";
    img.src = picture;
    img.onerror = () => {
      img.remove();
      mark.classList.remove("picture");
    };
    mark.classList.add("picture");
    mark.append(img);
  }
  return mark;
}

/// A record's files, as docs/chat-records.md names them: at most the
/// platform's `filesPerMessage`, each a blob of this fragment by its hash.
function attachmentsOf(body) {
  if (!Array.isArray(body.attachments)) return [];
  return body.attachments
    .filter((a) => a && typeof a === "object" && SHA256.test(a.sha256))
    .slice(0, fragment.limits()?.filesPerMessage)
    .map((a) => ({ sha256: a.sha256, size: Number(a.size), type: typeof a.type === "string" ? a.type : "", name: typeof a.name === "string" ? a.name : "" }));
}

/// Mounts the chat in `root` (the page's body).
export function mount(root) {
  const framed = window.parent !== window;
  // The shell opens its person's first chat before their first agent is in
  // it (`?setup=1`): the page then shows the making as the shell reads it
  // from the platform (its roster's `setup`: each step, and what failed),
  // never as a message, and sends nothing until an agent is a member (a
  // message from before its joining starts nothing). Typing waits for
  // nothing.
  let setup = framed && new URLSearchParams(location.search).has("setup") ? { steps: [], error: null } : null;
  // The shell's launcher opens a chat as it posts its first message
  // (`?sent=1`): the page shows no new chat's start, only that message
  // once it is here.
  const sent = framed && new URLSearchParams(location.search).has("sent");
  root.classList.add("fragment-chat");
  // What is visible: the page is as tall as the visual viewport, from where
  // it is (chat.css, --viewport-*). A phone's keyboard shrinks that viewport
  // and Safari pans it, leaving the layout viewport be, so the page follows
  // it and the composer sits just above the keyboard; the page itself never
  // scrolls under it. Framed, the frame is the viewport, as tall as the
  // shell gives it (the shell follows the keyboard the same way). Only the
  // page on its own, with no keyboard up, sits on the screen's bottom edge
  // and keeps clear of its inset (the home indicator's; chat.css,
  // --inset-bottom): framed, the shell keeps its frame off that edge, and a
  // keyboard up covers it (what is visible is shorter than the layout
  // viewport, whose bottom Safari may pan into view above the keyboard).
  document.documentElement.toggleAttribute("data-framed", framed);
  const visible = window.visualViewport;
  const fitViewport = () => {
    if (!visible) return;
    const html = document.documentElement;
    html.style.setProperty("--viewport-height", `${Math.round(visible.height)}px`);
    html.style.setProperty("--viewport-top", `${Math.round(visible.offsetTop)}px`);
    html.toggleAttribute("data-keyboard", visible.height * visible.scale < html.clientHeight - 1);
  };
  visible?.addEventListener("resize", fitViewport);
  visible?.addEventListener("scroll", fitViewport);
  fitViewport();
  // the page's parts, from its <template> (index.html): markup the page
  // ships, never text it was given; each icon slot gets its icon
  const page = document.getElementById("chat-page");
  if (!(page instanceof HTMLTemplateElement)) throw new Error("chat: the page has no #chat-page template");
  // the page drawn: what was there goes, "Still loading…" (index.html) with it
  root.replaceChildren(page.content.cloneNode(true));
  for (const slot of root.querySelectorAll("[data-icon]")) slot.replaceWith(icon(slot.dataset.icon));
  const $ = (id) => root.querySelector(`#${id}`);
  const input = $("text");
  input.maxLength = TEXT_MAX_BYTES;
  const composer = $("say");
  // the composer's draft as kept (`saveDraft`), and what the shell was told
  // of what no storage keeps (`tellBusy`)
  let draftTimer = 0;
  let draftsForgotten = false;
  let busyTold = false;
  let answersOnTheirWay = 0; // a card's answers posted, not yet answered
  $("head").hidden = framed;

  const state = {
    me: null, // { id, principal, role } once the socket said hello
    members: [], // the fragment's members (`__members`), the first added first
    chat: [], // the window's messages, commands and replies (`windowed`), in the order read: { seq, at, n, principal, text, command, turn, to, attachments, replyTo }
    spoke: new Map(), // `principal relayed.by relayed.for` -> { m: {principal, relayed}, at }: when each said something not of a turn (`waitsOnWords`), its speaker found as members say now
    history: null, // the chat's first `history` record, as its poster wrote it: { seq, principal, body } (shown only its owner's)
    seen: new Set(), // the chat's seqs taken
    turns: new Map(), // `turnKey(agent, turn)` -> its records (`turnOf`)
    drafts: new Map(), // `turnKey(poster, turn)` -> { principal, turn, text, at }: a reply as it streams
    answers: new Map(), // `cardKey` (or a bare prompt id) -> Map(poster -> option): each poster's first prompt_response on `chat`
    answering: new Map(), // `cardKey` (a platform card's `ask:<seq>`) -> the option this page posted, until its card closes
    asks: new Map(), // a platform card's seq on `work` -> what it asks (`onAsk`)
    askClosed: new Map(), // a platform card's seq -> how it closed: { option, by, at }
    typed: new Map(), // `cardKey` -> what is typed in its card's field (an option answered in words)
    handed: new Map(), // `cardKey` -> what came of an answer this page handed its agent's computer, in words
    toComputer: new Map(), // a nonce -> the `cardKey` whose answer it handed the shell, until the shell says
    stopping: new Set(), // turns this page asked to stop
    pending: null, // { seq, at, n, target }: this page's message no turn has started on yet
    readyAt: 0, // when this page last heard its agents' computer come up
    here: [], // the fragment's presence: [{ id, principal, data }]
    toggled: new Map(), // a step card's key -> true, once someone opened it whole
    openSteps: new Set(), // turn:step, a step someone opened to its arguments and result
    roster: [], // the owner's agents, from the shell that frames the chat: [{ identity, name, title, picture }]
    failed: new Map(), // post id -> the message and its transport error
    sending: new Map(), // post id -> a message of this page's the platform has not answered yet
    menus: new Map(), // agent -> { seq, commands: [{ name, description, args }] }: what its runtime takes from its owner
    replyTo: null, // { seq, principal, m }: the message the composer quotes
    helpers: new Map(), // agent -> { seq, until, helpers: [{ child, parent, goal, since }] }: its newest helpers set (`turn.helpers`)
    helpersOpen: false, // the helpers' bar shows each one's task
  };
  const sendReducedMotion = matchMedia("(prefers-reduced-motion: reduce)");
  const outgoingOrigins = new Map(); // post id -> the composer's place as it was sent: its bubble's one entrance
  const sentIds = new Map(); // seq -> the post id of this page's that made it
  const messageFlights = new Map(); // post id -> its entrance's end
  // A message or command of this page's, as posted: sending until the
  // platform answers with its record (or the socket brings it first),
  // failed if it does not. Never shown as sent before then.
  const outgoing = (id, body, extra) => ({
    id, body, seq: `${extra.error ? "failed" : "sending"}:${id}`, at: Date.now(), n: Number.MAX_SAFE_INTEGER, principal: state.me?.principal,
    text: body.kind === "command" ? (typeof body.args === "string" ? body.args : "") : body.text ?? "", command: body.kind === "command" ? body.command : null,
    to: Array.isArray(body.to) ? body.to : [], replyTo: Number.isInteger(body.reply_to) && body.reply_to > 0 ? body.reply_to : null,
    attachments: attachmentsOf(body), ...extra,
  });
  fragment.observePosts(({ channel, id, body, status, record, error }) => {
    if (channel !== "chat" || !body || body.kind && body.kind !== "message" && body.kind !== "command") return;
    const message = body.kind !== "command";
    if (status === "posting") {
      const failed = state.failed.get(id);
      if (failed) failed.retrying = true;
      else state.sending.set(id, outgoing(id, body, { sending: true }));
    } else if (status === "failed") {
      state.sending.delete(id);
      outgoingOrigins.delete(id);
      // a command's failure is said in the composer's banner, its words put back
      if (message) state.failed.set(id, outgoing(id, body, { error: error.message, retrying: false }));
    } else {
      state.sending.delete(id);
      sentIds.set(record.seq, id);
      const retried = state.failed.delete(id);
      onChat(record);
      if (retried) {
        $("banner").hidden = true;
        expectTurn(record, body.to ?? [], body.text ?? "");
      }
    }
    schedule();
    tellBusy();
  });
  // where the shell that handed the roster is (its answers come from there)
  let rosterOrigin = null;
  // Each channel's seq keeps history ordered even when a page arrives
  // backwards and several records have the same timestamp. `done`: the
  // chat's first record is read (no older page to ask for).
  // `live`: the window reaches the chat's newest message (else `last` is
  // the newest it holds, and `aside` what came past it); `gen` changes as
  // Jump to latest starts the window again, so a page read before is let go.
  const history = { first: { chat: null, work: null }, workAt: Infinity, workDone: false, workReady: false, workFailed: false, loading: false, done: false, failed: false, watch: false, anchor: null, live: true, last: null, aside: [], gen: 0, laterFailed: false };
  const workSeen = new Set();
  const workLatest = new Map(); // each progress field's newest seq
  function remember(channel, record) {
    const first = history.first[channel];
    history.first[channel] = first === null ? record.seq : Math.min(first, record.seq);
    if (channel === "work") history.workAt = Math.min(history.workAt, record.at);
  }

  // The work of the oldest message shown: `work` read back a page at a time
  // until its records reach that message's time (every record tied at it
  // included), however many pages that is (a turn may write dozens of
  // records a message), whether or not older messages remain. Bounded by
  // the channel: each page moves its cursor back.
  async function earlierWork() {
    // (the oldest shown read again before each page: one shown meanwhile, an
    // older page of messages come while a read was out, widens it)
    const oldest = () => Math.min(...state.chat.map((m) => m.at));
    while (history.workReady && !history.workDone && history.workAt >= oldest()) {
      const page = await fragment.read("work", { before: history.first.work ?? Number.MAX_SAFE_INTEGER, limit: WORK_LAST });
      for (const record of page.records) onWork(record);
      // (the cursor moves past the page whatever it held)
      if (page.records.length) history.first.work = Math.min(history.first.work ?? Infinity, page.records[0].seq);
      history.workDone = !moreOf(page, WORK_LAST);
    }
  }
  // Older messages come as the reader nears the top: a sentinel above the
  // timeline, watched once the newest page is drawn (`watchEarlier`). A
  // page that leaves it in view is followed by the next once drawn.
  // What the top says, from the history's state: a read in flight, or what
  // failed (older messages, or the work of those shown: each its own, so the
  // chat's start reached never hides the work's Try again).
  function historyStatus() {
    $("history-status").textContent = history.loading ? "Loading earlier messages…"
      : history.failed ? "Couldn't load earlier messages."
      : history.workFailed ? "Couldn't load earlier progress."
      : "";
    $("earlier-again").hidden = history.loading || !(history.failed || history.workFailed);
    // (kept while a page loads, so a keyboard's focus stays on it, and
    // after a failure: only the chat's start takes it away)
    $("earlier-load").hidden = history.done || !caughtUp;
    $("earlier-load").setAttribute("aria-disabled", String(history.loading));
    $("scroll").dataset.history = history.loading ? "loading" : history.failed || history.workFailed ? "failed" : history.done ? "done" : "more";
  }
  // The work of the oldest message shown read back, once at a time (its
  // subscription's readiness, a page of older messages, a retry). A caller
  // that comes while a read is out asks for a pass more, made before that
  // read's promise settles, so none sees the work as read before it covers
  // what it shows. A failure is said, with Try again, until a read succeeds.
  let readingWork = null;
  let workAgain = false;
  function readWork() {
    if (readingWork) {
      workAgain = true;
      return readingWork;
    }
    readingWork = (async () => {
      try {
        // bounded: a pass more only when asked during the one before
        do {
          workAgain = false;
          await earlierWork();
        } while (workAgain);
        history.workFailed = false;
      } catch (err) {
        history.workFailed = true;
        console.error("chat: earlier progress", err);
      } finally {
        readingWork = null;
        historyStatus();
        schedule();
      }
    })();
    return readingWork;
  }
  async function earlier() {
    if (history.loading || history.done || history.failed || !caughtUp) return;
    const gen = history.gen;
    history.anchor = visibleAnchor();
    history.loading = true;
    historyStatus();
    schedule();
    try {
      if (history.first.chat !== null) {
        const page = await fragment.read("chat", { before: history.first.chat, limit: CHAT_LAST });
        if (gen !== history.gen) return;
        for (const record of page.records) onChat(record, true);
        // (the cursor goes by the page, whatever of it was seen before: a
        // reply's card answer, a Stop, shown or not, never holds it)
        if (page.records.length) history.first.chat = Math.min(history.first.chat, page.records[0].seq);
        history.done = !moreOf(page, CHAT_LAST);
        windowed("older");
      } else history.done = true;
      history.loading = false;
      await readWork();
    } catch (err) {
      if (gen !== history.gen) return;
      history.loading = false;
      history.failed = true;
      console.error("chat: earlier messages", err);
      historyStatus();
    } finally {
      history.watch = true;
      schedule();
    }
  }
  // The window kept to WINDOW_MAX messages: reading `older`, its newest go
  // (the reader is up the chat); reading newer, its oldest.
  function windowed(reading) {
    if (state.chat.length <= WINDOW_MAX) return;
    state.chat.sort((a, b) => a.seq - b.seq);
    const gone = reading === "older" ? state.chat.splice(WINDOW_MAX) : state.chat.splice(0, state.chat.length - WINDOW_MAX);
    for (const m of gone) state.seen.delete(m.seq);
    if (reading === "older") {
      history.live = false;
      history.last = state.chat.at(-1).seq;
    } else {
      history.done = false;
      history.first.chat = state.chat[0].seq;
    }
    windowStatus();
  }
  function windowStatus() {
    $("scroll").dataset.window = history.live ? "live" : "up";
    $("later").hidden = history.live;
  }
  // The window reaches the chat's end: what came meanwhile joins it.
  function reachedEnd() {
    history.live = true;
    history.last = null;
    const aside = history.aside;
    history.aside = [];
    // (counted as each came)
    for (const record of aside) onChat(record, true);
    windowStatus();
  }
  // The page below the window, as the reader nears its bottom.
  async function later() {
    if (history.live || history.loading || history.laterFailed || !caughtUp) return;
    const gen = history.gen;
    history.loading = true;
    schedule();
    try {
      const page = await fragment.read("chat", { after: history.last, limit: CHAT_LAST });
      if (gen !== history.gen) return;
      for (const record of page.records) onChat(record, true);
      history.last = Math.max(history.last, page.next);
      if (!moreOf(page, CHAT_LAST)) reachedEnd();
      windowed("newer");
      history.loading = false;
    } catch (err) {
      if (gen !== history.gen) return;
      history.loading = false;
      // (said where the reader is; Jump to latest reads again)
      history.laterFailed = true;
      console.error("chat: later messages", err);
      problem("Couldn't load later messages. Jump to latest to try again.");
    } finally {
      history.watch = true;
      schedule();
    }
  }
  // Jump to latest, the window up the chat: it starts again at the newest page.
  // Answers whether the window is at the end now (a failed read leaves it
  // where it was, said in the banner, Jump to latest there to try again).
  async function toLatest() {
    const gen = ++history.gen;
    history.loading = true;
    history.failed = false;
    history.laterFailed = false;
    historyStatus();
    try {
      const page = await fragment.read("chat", { before: Number.MAX_SAFE_INTEGER, limit: CHAT_LAST });
      if (gen !== history.gen) return false;
      for (const m of state.chat) state.seen.delete(m.seq);
      state.chat = [];
      history.first.chat = null;
      for (const record of page.records) onChat(record, true);
      // (by the page, not what of it is shown: a page of answers alone, seen
      // before, still says where older messages are)
      history.first.chat = page.records[0]?.seq ?? null;
      history.done = !moreOf(page, CHAT_LAST);
      reachedEnd();
      // (what came meanwhile joins it: the window at its bound again)
      windowed("newer");
      return true;
    } catch (err) {
      if (gen !== history.gen) return false;
      console.error("chat: latest messages", err);
      problem("Couldn't show the latest messages.");
      return false;
    } finally {
      if (gen === history.gen) {
        history.loading = false;
        history.watch = true;
        historyStatus();
      }
      schedule();
    }
  }
  const earlierSeen = new IntersectionObserver((entries) => {
    if (entries.at(-1).isIntersecting) earlier();
    $("scroll").dataset.watching = "1";
  }, { root: $("scroll"), rootMargin: `${EARLIER_MARGIN_PX}px 0px 0px 0px` });
  // (again after a draw: an observer says only what changes, and a page
  // drawn while the sentinel stays in view changes nothing)
  const laterSeen = new IntersectionObserver((entries) => {
    if (entries.at(-1).isIntersecting) later();
  }, { root: $("scroll"), rootMargin: `0px 0px ${EARLIER_MARGIN_PX}px 0px` });
  function watchEarlier() {
    earlierSeen.unobserve($("earlier"));
    earlierSeen.observe($("earlier"));
    laterSeen.unobserve($("later"));
    laterSeen.observe($("later"));
  }
  // a keyboard's or a screen reader's way to the page above: the
  // sentinel's loader (nothing while a page is in flight)
  // (a try again after a failure, too)
  $("earlier-load").onclick = () => {
    history.failed = false;
    earlier();
  };
  $("earlier-again").onclick = () => {
    if (history.failed) {
      history.failed = false;
      return earlier();
    }
    readWork();
  };

  // ---- who: names and pictures from the fragment (`__people`), asked in
  // batches; an agent by its name, a person by email ----
  const profiles = new Map(); // principal -> its profile, or null while asked
  const asking = new Set();
  let askTimer = 0;
  function want(principal) {
    if (typeof principal !== "string" || !principal.startsWith("npub1") || profiles.has(principal)) return;
    profiles.set(principal, null);
    asking.add(principal);
    if (!askTimer) askTimer = setTimeout(ask, 20);
  }
  // An agent's name and picture change while the page is open (it renamed
  // itself in a turn): it is asked again as each of its turns ends, its
  // profile shown as it was until the answer comes.
  function again(principal) {
    if (!profiles.get(principal) || asking.has(principal)) return;
    asking.add(principal);
    if (!askTimer) askTimer = setTimeout(ask, 20);
  }
  async function ask() {
    askTimer = 0;
    const ids = [...asking];
    asking.clear();
    // bounded: one call per PROFILES_PER_ASK ids asked
    for (let i = 0; i < ids.length; i += PROFILES_PER_ASK) {
      const batch = ids.slice(i, i + PROFILES_PER_ASK);
      let found = null;
      try {
        const query = batch.map((id) => `id=${encodeURIComponent(id)}`).join("&");
        const r = await fetch(`./__people?${query}`, { credentials: "same-origin" });
        if (r.ok) found = (await r.json()).profiles ?? {};
      } catch {
        // unnamed for now: shown by what the records say
      }
      // unanswered, one known already stays as it was
      for (const id of batch) profiles.set(id, found ? (found[id] ?? {}) : (profiles.get(id) ?? {}));
      schedule();
    }
  }
  const inRoster = (principal) => state.roster.find((r) => r.identity === principal) ?? null;
  function isAgent(principal) {
    const p = profiles.get(principal);
    if (p && p.kind) return p.kind === "agent";
    return state.members.some((m) => m.principal === principal && m.kind === "agent") || [...state.turns.values()].some((t) => started(t) && t.agent === principal) || !!inRoster(principal);
  }
  /// How a principal shows: `{agent, name, color?, picture?, initial?}`.
  function who(principal) {
    if (typeof principal !== "string" || !principal.startsWith("npub1")) return { agent: false, name: "a visitor", initial: "?" };
    want(principal);
    const p = profiles.get(principal);
    if (isAgent(principal)) {
      // its agent fragment's title and picture: the owner's shell's roster
      // as its list says now, else the fragment's `__people`
      const r = inRoster(principal);
      const name = r?.title ?? p?.title ?? (p?.name ? capital(p.name) : "Agent");
      const picture = r ? r.picture : typeof p?.picture === "string" ? p.picture : null;
      return { agent: true, name, color: colorOf(principal), picture };
    }
    // a member's email shows to a member (decision 48); anyone else is their npub's end
    const name = p?.email ?? (p ? `npub…${principal.slice(-6)}` : "…");
    return { agent: false, name, picture: typeof p?.picture === "string" ? p.picture : null, initial: name.replace(/^npub…/, "").charAt(0).toUpperCase() || "?" };
  }
  /// The word that @mentions an agent: its name (its fragment's label).
  function handleOf(principal) {
    const p = profiles.get(principal);
    if (typeof p?.name === "string") return p.name.toLowerCase();
    return inRoster(principal)?.name ?? null;
  }
  const chatAgents = () => state.members.filter((m) => m.kind === "agent").map((m) => m.principal);
  /// Who `@` may name: the chat's agents (the lead first), then the
  /// owner's others the shell handed over, which a message adds first.
  const mentionable = () => {
    const here = chatAgents();
    return [...here, ...state.roster.map((r) => r.identity).filter((id) => !here.includes(id))];
  };
  const lead = () => chatAgents()[0] ?? [...state.turns.values()].find(started)?.agent ?? null;
  // Both backlogs in (chat's, `caughtUp`; work's, `workReady`). They come
  // a record at a time, so before then an ended turn's start may be here
  // without its end, or a question without the answer said after it: no
  // turn is shown running until then (each load said an idle agent was
  // working for a moment).
  const settled = () => caughtUp && history.workReady;
  const running = (t) => settled() && ran(t);
  // this page's person's turn running now, the newest: theirs to stop and
  // command (an answer come back is its agent's owner's: control.js)
  const myTurn = () => (settled() ? controlledBy(state.turns.values(), state.members, state.me?.principal) : null);
  // an agent's turn running in the chat, whoever asked it
  const workingOn = (agent) => [...state.turns.values()].find((t) => running(t) && t.agent === agent) ?? null;
  // whom a command goes to: the agent working for this person, else the lead
  const commandTarget = () => myTurn()?.agent ?? lead();
  /// The commands this page's person may send `agent`: its runtime's menu,
  /// when they are its owner (`__members` names an agent's owner); none
  /// for anyone else, whose `/` stays words.
  function menuOf(agent) {
    if (!agent || !state.me) return [];
    const member = state.members.find((m) => m.principal === agent);
    if (!member || member.owner !== state.me.principal) return [];
    return state.menus.get(agent)?.commands ?? [];
  }
  /// `text` as a command of the target's menu (`/name args`), or null.
  function typedCommand(text) {
    const typed = text.match(/^\/([a-z0-9_-]{1,32})(?:\s+([\s\S]*))?$/);
    if (!typed) return null;
    const target = commandTarget();
    const c = menuOf(target).find((x) => x.name === typed[1]);
    return c ? { target, name: c.name, args: (typed[2] ?? "").trim() } : null;
  }

  function face(principal, w = who(principal), agentSize = "tiny") {
    if (w.agent) return avatar(w.color, agentSize, w.picture);
    const f = el("span", "face");
    if (w.picture) {
      const img = el("img");
      img.src = w.picture;
      img.alt = "";
      f.append(img);
    } else f.textContent = w.initial ?? "?";
    return f;
  }
  function byline(principal, w = who(principal), tag = null) {
    const line = el("div", "who");
    line.append(face(principal, w, "small"), w.name);
    if (tag) line.append(el("span", "room-tag", tag));
    return line;
  }

  // ---- the members: the chat's agents, its lead the first added ----
  let membersAt = 0;
  async function readMembers() {
    membersAt = Date.now();
    try {
      const r = await fetch("./__members", { credentials: "same-origin" });
      if (!r.ok) return;
      const v = await r.json();
      state.members = Array.isArray(v.members) ? v.members.filter((m) => m && typeof m.principal === "string") : [];
      for (const m of state.members) want(m.principal);
      arrive();
      schedule();
    } catch {
      // a visitor who may not list them: the records name who wrote
    }
  }
  function membersAgain() {
    if (Date.now() - membersAt > MEMBERS_AGAIN_MS) readMembers();
  }

  // ---- records ----
  // A turn by its agent and its id: neither an npub nor a turn id holds a space.
  const turnKey = (agent, id) => `${agent} ${id}`;
  /// `agent`'s turn `id`. It shows, and counts as the agent's, only once
  /// that agent's own `turn.start` for it is read (`started`): records that
  /// come before it (a page of history read backwards) wait in it unshown.
  function turnOf(agent, id) {
    const key = turnKey(agent, id);
    if (!state.turns.has(key)) {
      state.turns.set(key, { key, id, agent, asker: null, cause: null, room: null, startAt: null, lastAt: null, lastN: 0, steps: new Map(), calls: new Map(), prompts: new Map(), closed: new Map(), notices: new Map(), asked: null, end: null });
    }
    return state.turns.get(key);
  }
  const started = (t) => t.startAt !== null;
  // The calls a turn asked for (`turn.call`, recorded before each ran) that
  // no step ended: a step ends a call of its own response (any, for a step
  // that names none), by its `tool_call_id`, else (its runtime renamed the
  // call) by its tool and arguments; one step to one call, the first still
  // open (docs/chat-records.md).
  function unended(t) {
    if (!t.calls.size) return [];
    const open = [...t.calls.values()].sort((a, b) => a.n - b.n);
    const steps = [...t.steps.values()];
    const paired = new Set();
    const rules = [(c, s) => typeof s.tool_call_id === "string" && c.tool_call_id === s.tool_call_id, (c, s) => c.tool === s.tool && c.args === s.args];
    for (const same of rules) {
      for (const s of steps) {
        if (paired.has(s)) continue;
        const i = open.findIndex((c) => (s.response === undefined || c.response === s.response) && same(c, s));
        if (i < 0) continue;
        open.splice(i, 1);
        paired.add(s);
      }
    }
    return open;
  }
  // A card by its turn and its prompt: prompt ids are each agent's own, so
  // two agents' cards may share one.
  const cardKey = (turnKey, prompt) => `${turnKey}:${prompt}`;
  // the turn's latest record, by time then arrival: its draft shows after it
  function touch(t, at, n) {
    if (t.lastAt === null || at > t.lastAt || (at === t.lastAt && n > t.lastN)) {
      t.lastAt = at;
      t.lastN = n;
    }
  }
  const expired = (p) => Number.isFinite(p.expiresAt) && Date.now() > p.expiresAt;
  // a turn waiting on a person: its open card says so, not a working line
  const waiting = (t) => [...t.prompts.values()].some((p) => !t.closed.has(p.prompt) && !expired(p));
  // a turn waiting on its asker's words (`turn.asked`): until they say
  // something to the chat after it, or the turn goes on or ends
  // A relayed or heard message (docs/chat-records.md): an owner's words
  // relayed through a door, or an outside speaker's words heard in a room.
  // Trust is checked against `state.members` as last read (speakers.js).
  const relayedOwner = (m) => relayedOwnerOf(m, state.members);
  const speaker = (m) => speakerOf(m, state.members);
  function whoMessage(m) {
    const h = heardSpeaker(m, state.members);
    if (h) return { agent: false, name: h.name, picture: null, initial: h.name.charAt(0).toUpperCase() || "?" };
    return who(speaker(m));
  }
  // Display name of a room (`#deploys`, `DM`, …) from the highest-seq trusted
  // message seen in it (paging up appends older history unsorted until the
  // window trims), falling back to its room id.
  function roomLabel(roomId) {
    if (!roomId) return "";
    let bestSeq = -1;
    let bestName = "";
    for (const m of state.chat) {
      const r = roomOf(m, state.members);
      if (r?.id === roomId && r.name && m.seq > bestSeq) {
        bestSeq = m.seq;
        bestName = r.name;
      }
    }
    return bestName || roomId;
  }
  const causeMessage = (t) => (t?.cause?.channel === "chat" ? state.chat.find((x) => x.seq === t.cause.seq) ?? null : null);
  const waitsOnWords = (t) => running(t) && !!t.asked && !saidSince(state.spoke, state.members, t.asked.asks, t.asked.at);
  // a card that takes words (an option answered in words): its asker's
  // message in the chat while it is open answers it as that option, as if
  // typed on the card (docs/chat-records.md, "A person's message")
  // a card answered in words in the message box too: never one whose words
  // are the computer's alone (a sign-in's code), which no message carries
  const takesWords = (p) => p.options.some((o) => o.words === true && o.computer !== true);
  const cardFor = (t, principal) => running(t) && [...t.prompts.values()].some((p) => takesWords(p) && p.asks === principal && !t.closed.has(p.prompt) && !expired(p));
  // an agent waiting on this person's words, or on their card that takes
  // words: what they type is the answer
  const answeringMe = () => [...state.turns.values()].find((t) => (waitsOnWords(t) && t.asked.asks === state.me?.principal) || (!t.room && cardFor(t, state.me?.principal)));
  // a card this page's person may answer now: theirs, neither closed nor
  // gone (expired, or its turn stopped); open past its turn's end, as a
  // card outlives its turn (docs/bridge.md)
  const mayAnswer = (t, p) => !!state.me && p.asks === state.me.principal && !t.closed.has(p.prompt) && !expired(p) && t.end?.outcome !== "stopped";
  // whether message `m` answered one of turn `t`'s cards: by its asker in the
  // same room (outside speakers never answer cards), said after the card and
  // before its close
  const answeredCard = (t, m) => !m.code && !heardSpeaker(m, state.members) && (roomOf(m, state.members)?.id ?? null) === (t.room ?? null) && [...t.prompts.values()].some((p) => takesWords(p) && p.asks === speaker(m) && p.at <= m.at && t.closed.get(p.prompt)?.outcome === "answered" && t.closed.get(p.prompt).at >= m.at);

  // A message the window holds; one past its newest end while the reader is
  // up the chat is kept aside (and read again as the window reaches it).
  // At the end, the window lets its oldest go as new ones come.
  function keep(record, historical, m) {
    // app code's words are no one's: they answer no one's question here
    if (!m.code) noteSaid(state.spoke, m);
    if (!historical && !history.live && record.seq > history.last) {
      state.seen.delete(record.seq);
      history.aside.push(record);
      if (history.aside.length > ASIDE_MAX) history.aside.shift();
      return;
    }
    state.chat.push(m);
    // at the end, the oldest go; the reader up the window, the newest (the
    // window goes up: what comes is counted and read again as it reaches it)
    if (!historical) windowed(stuck ? "newer" : "older");
  }

  function onChat(record, historical = false) {
    if (state.seen.has(record.seq)) return;
    state.seen.add(record.seq);
    remember("chat", record);
    // the socket may bring a post's record before its answer does: the same body ends its sending
    if (!historical && record.principal === state.me?.principal && !sentIds.has(record.seq)) {
      const said = JSON.stringify(record.body);
      for (const [id, m] of state.sending) {
        if (JSON.stringify(m.body) !== said) continue;
        state.sending.delete(id);
        sentIds.set(record.seq, id);
        break;
      }
    }
    let body = record.body;
    // a bare string is a message with that text
    if (typeof body === "string") body = { text: body };
    if (body === null || typeof body !== "object" || Array.isArray(body)) return;
    const n = record.seq;
    // what app code wrote (the platform's stamp, docs/chat-records.md "Who
    // wrote a record") is no one's word, as the agent's computer hears it:
    // it answers no card and no question here either
    const author = typeof record.author === "string" ? record.author : null;
    const code = author === "code";
    if (body.kind === "prompt_response") {
      // each poster's first answer, for the card it names (its agent's turn
      // and prompt; an answer naming none, the API's, is the prompt's); a
      // card counts only its asker's, so no one else's answer can disable
      // or answer it here
      if (!code && typeof body.prompt === "string") {
        const named = typeof body.agent === "string" && typeof body.turn === "string";
        const key = named ? cardKey(turnKey(body.agent, body.turn), body.prompt) : body.prompt;
        if (!state.answers.has(key)) state.answers.set(key, new Map());
        const by = state.answers.get(key);
        if (!by.has(record.principal)) by.set(record.principal, body.option);
      }
      return schedule();
    }
    const to = Array.isArray(body.to) ? body.to.filter((x) => typeof x === "string") : [];
    if (body.kind === "command") {
      // a person's command for an agent's runtime: shown as they typed it,
      // as its owner's when relayed through its agent's door (Telegram's)
      if (typeof body.command !== "string" || !COMMAND.test(body.command)) return;
      const { relayed } = parseDoorFields(body, record.principal, null, code);
      keep(record, historical, { seq: record.seq, at: record.at, n, principal: record.principal, text: typeof body.args === "string" ? body.args : "", command: body.command, turn: null, to, attachments: [], replyTo: null, post: sentIds.get(record.seq) ?? null, relayed, author, code });
      if (caughtUp && !stuck && !historical && record.seq > latestSeq) newMessages++;
      latestSeq = Math.max(latestSeq, record.seq);
      want(record.principal);
      return schedule();
    }
    // a chat continued from its person's Session Archive: what was said
    // there, above the chat (docs/chat-records.md, "History")
    if (body.kind === "history") {
      if (!state.history || n < state.history.seq) state.history = { seq: n, principal: record.principal, body };
      return schedule();
    }
    // Stop shows as how its turn ended; any other kind is a page's own
    if (body.kind !== undefined && body.kind !== "message") return;
    const turn = typeof body.turn === "string" ? body.turn : null;
    const replyTo = Number.isInteger(body.reply_to) && body.reply_to > 0 ? body.reply_to : null;
    // a message relayed from its owner or heard from an outside speaker in a room
    const { relayed, heard, room, context } = parseDoorFields(body, record.principal, turn, code);
    keep(record, historical, { seq: record.seq, at: record.at, n, principal: record.principal, text: typeof body.text === "string" ? body.text : "", command: null, turn, to, attachments: attachmentsOf(body), replyTo, post: sentIds.get(record.seq) ?? null, relayed, heard, room, context, author, code });
    if (caughtUp && !stuck && !historical && record.seq > latestSeq) newMessages++;
    latestSeq = Math.max(latestSeq, record.seq);
    if (turn) {
      // a reply belongs to its poster's turn of that id, never another's
      touch(turnOf(record.principal, turn), record.at, n);
      // its record replaces the draft as it stood (a later part drafts again)
      state.drafts.delete(turnKey(record.principal, turn));
    }
    if (state.pending && record.seq === state.pending.seq) state.pending.n = n;
    want(record.principal);
    arrive();
    schedule();
  }

  // A card the platform asked on (`ask`), and how it closed (`ask.closed`).
  const ASK_WHAT = ["spend", "accounts", "delete", "cap"];
  function onAsk(record, b) {
    if (b.kind === "ask") {
      // a confirm names the fragment it is about; a lend's card names none
      const named = b.fragment;
      const about = typeof named === "string" ? named : null;
      if (typeof b.asks !== "string" || typeof b.agent !== "string" || !ASK_WHAT.includes(b.what) || (about === null && (b.what === "delete" || b.what === "cap"))) return;
      const options = Array.isArray(b.options) ? b.options.filter((o) => typeof o === "string") : [];
      state.asks.set(record.seq, { seq: record.seq, at: record.at, n: record.seq, agent: b.agent, asker: typeof b.asker === "string" ? b.asker : null, asks: b.asks, what: b.what, fragment: about, title: typeof b.title === "string" ? b.title : null, micros: Number.isSafeInteger(b.micros) ? b.micros : null, elsewhere: b.elsewhere === true, options, expiresAt: b.expiresAt });
      expiryTimer();
    } else if (Number.isInteger(b.ask) && typeof b.option === "string") {
      state.askClosed.set(b.ask, { option: b.option, by: typeof b.by === "string" ? b.by : null, at: record.at });
      state.answering.delete(`ask:${b.ask}`);
      tellBusy();
    }
    schedule();
  }

  function onWork(record) {
    if (workSeen.has(record.seq)) return;
    workSeen.add(record.seq);
    remember("work", record);
    const b = record.body;
    if (b?.kind === "commands") return onMenu(record, b);
    // a helpers set moves nothing in the chat: its bar alone (it names no
    // `turn`, so pages from before it pass it over)
    if (b?.kind === "turn.helpers") return onHelpers(record, b);
    // the platform's own card: its record alone, never an agent's, so no
    // agent makes one or closes one
    if (record.author === "platform" && (b?.kind === "ask" || b?.kind === "ask.closed")) return onAsk(record, b);
    if (b === null || typeof b !== "object" || typeof b.turn !== "string") return;
    // a kind this page does not know moves nothing: no turn, no place, no question
    if (!TURN_KINDS.has(b.kind)) return;
    // A turn is its poster's: the platform stamps `record.principal`, and
    // only the chat's agents post on `work` (`"from": "agent"`). Whatever a
    // body says of an agent, a record counts toward, and can replace a card
    // of, only the turn of that id its own poster began (`turn.start`):
    // one agent's records never touch another's turn.
    const t = turnOf(record.principal, b.turn);
    // (a call is one record: its own seq)
    const field = `${t.key}:${b.kind}:${b.kind === "turn.call" ? record.seq : b.step ?? b.prompt ?? ""}`;
    if ((workLatest.get(field) ?? 0) > record.seq) return;
    workLatest.set(field, record.seq);
    const n = record.seq;
    touch(t, record.at, n);
    // the turn went on past its question: it waits on no one now
    if (t.asked && WENT_ON.has(b.kind) && record.seq > t.asked.seq) t.asked = null;
    if (b.kind === "turn.asked" && typeof b.asks === "string") {
      if (!t.asked || record.seq > t.asked.seq) t.asked = { asks: b.asks, at: record.at, seq: record.seq };
      want(b.asks);
    } else if (b.kind === "turn.start") {
      t.asker = typeof b.asker === "string" ? b.asker : null;
      // a hand-off's: whose ask its agent's words were on (FIN-615, PR 16a)
      t.carried = typeof b.carried === "string" ? b.carried : null;
      t.cause = b.cause ?? null;
      t.room = typeof b.room === "string" && b.room.trim() ? b.room : null;
      t.startAt = record.at;
      if (state.pending && b.cause?.channel === "chat" && b.cause?.seq === state.pending.seq) state.pending = null;
    } else if (b.kind === "turn.step" && Number.isInteger(b.step)) {
      t.steps.set(b.step, { ...b, at: record.at, n });
    } else if (b.kind === "turn.call" && typeof b.tool === "string") {
      t.calls.set(record.seq, { ...b, at: record.at, n });
    } else if (b.kind === "turn.notice" && typeof b.text === "string" && b.text.trim()) {
      t.notices.set(record.seq, { text: b.text, category: Object.hasOwn(NOTICE_ICON, b.category) ? b.category : "info", at: record.at, n, seq: record.seq });
    } else if (b.kind === "turn.prompt" && typeof b.prompt === "string") {
      t.prompts.set(b.prompt, { ...b, options: Array.isArray(b.options) ? b.options.filter((o) => o && typeof o.id === "string") : [], at: record.at, n });
      expiryTimer();
    } else if (b.kind === "turn.prompt.closed" && typeof b.prompt === "string") {
      t.closed.set(b.prompt, { ...b, at: record.at });
      state.answering.delete(cardKey(t.key, b.prompt));
      state.typed.delete(cardKey(t.key, b.prompt));
      tellBusy();
    } else if (b.kind === "turn.end") {
      t.end = { outcome: b.outcome, error: typeof b.error === "string" ? b.error : "", at: record.at, n };
      state.drafts.delete(t.key);
      state.stopping.delete(b.turn);
      if (history.workReady) again(t.agent);
    }
    want(t.agent);
    // an agent this page did not know is in the chat: it was added since
    if (t.agent && !state.members.some((m) => m.principal === t.agent)) membersAgain();
    schedule();
  }

  // An agent's helpers set (`turn.helpers`): every helper it has working in
  // this chat, as its computer's bridge holds them, shown until `until`.
  // Its poster's, whatever a body names; its newest wins (the newest read
  // as the page opens and the live stream may bring one twice, or an older
  // one after).
  function onHelpers(record, b) {
    if (!Array.isArray(b.helpers) || !Number.isFinite(b.until)) return;
    if ((state.helpers.get(record.principal)?.seq ?? 0) >= record.seq) return;
    const helpers = b.helpers.filter((h) => typeof h?.goal === "string" && Number.isFinite(h.since));
    state.helpers.set(record.principal, { seq: record.seq, until: b.until, helpers });
    want(record.principal);
    // an agent this page did not know is in the chat: it was added since
    if (!state.members.some((m) => m.principal === record.principal)) membersAgain();
    schedule();
  }

  // An agent's menu, as it posted it itself (its latest): what `/` offers
  // its owner.
  function onMenu(record, b) {
    if (typeof b.agent !== "string" || b.agent !== record.principal || !Array.isArray(b.commands)) return;
    if ((state.menus.get(b.agent)?.seq ?? -1) > record.seq) return;
    const commands = b.commands
      .filter((c) => c && typeof c.name === "string" && COMMAND.test(c.name))
      .slice(0, MENU_MAX)
      .map((c) => ({ name: c.name, description: typeof c.description === "string" ? c.description : "", args: typeof c.args === "string" && c.args ? c.args : null }));
    state.menus.set(b.agent, { seq: record.seq, commands });
    schedule();
  }

  // A draft's next text is drawn in its own node alone (`redrawDrafts`); a
  // draft come or gone changes the timeline, drawn whole.
  function onDraft(d) {
    if (typeof d.turn !== "string" || typeof d.principal !== "string") return;
    const key = turnKey(d.principal, d.turn);
    const had = state.drafts.has(key);
    if (typeof d.text !== "string") state.drafts.delete(key);
    else state.drafts.set(key, { principal: d.principal, turn: d.turn, text: d.text, at: Date.now() });
    want(d.principal);
    if (had && typeof d.text === "string") {
      drafted.add(key);
      drawNext();
    } else schedule();
  }

  // A card's expiry shows without a record: the page looks again then.
  let expiryAt = 0;
  let expiryHandle = 0;
  function expiryTimer() {
    const cards = [...state.turns.values()].flatMap((t) => [...t.prompts.values()].filter((p) => !t.closed.has(p.prompt)));
    const asks = [...state.asks.values()].filter((a) => !state.askClosed.has(a.seq));
    const next = Math.min(...[...cards, ...asks].filter((p) => Number.isFinite(p.expiresAt) && p.expiresAt > Date.now()).map((p) => p.expiresAt));
    if (!Number.isFinite(next) || next === expiryAt) return;
    clearTimeout(expiryHandle);
    expiryAt = next;
    expiryHandle = setTimeout(() => {
      expiryAt = 0;
      schedule();
      expiryTimer();
    }, Math.min(next - Date.now() + 50, TIMER_MAX_MS));
  }

  // ---- the timeline: everything in time, a turn's draft (or its working
  // line) after its last record, and a turn's consecutive steps as one card ----
  function timeline() {
    const items = [];
    // the history its owner continued it from, before everything
    const h = state.history;
    if (h && history.done && state.members.some((m) => m.principal === h.principal && m.role === "owner")) items.push({ at: -Infinity, n: 0, type: "history", h });
    // the window's span: a turn shows when it runs (outside the window, so
    // Stop and its working line stay), or when it meets the span
    let lo = Infinity;
    let hi = -Infinity;
    for (const m of state.chat) {
      lo = Math.min(lo, m.at);
      hi = Math.max(hi, m.at);
    }
    if (history.done) lo = -Infinity;
    if (history.live) hi = Infinity;
    // each turn's replies, by its agent: the words an older bridge kept on a
    // step that its turn also replied with show once, as the reply
    const replies = new Map();
    // each turn's calls no step ended, as many as there are, and when it
    // last said something
    const open = new Map();
    const lastSaid = new Map();
    for (const m of state.chat) {
      items.push({ at: m.at, n: m.n, type: "message", m });
      if (!m.turn) continue;
      const key = turnKey(m.principal, m.turn);
      lastSaid.set(key, Math.max(lastSaid.get(key) ?? -Infinity, m.at));
      if (!replies.has(key)) replies.set(key, []);
      replies.get(key).push(m.text.trim());
    }
    for (const t of state.turns.values()) {
      // a turn its agent never began here (no turn.start of its own) shows nothing
      if (!started(t)) continue;
      if (!running(t) && (t.lastAt < lo || t.startAt > hi)) continue;
      for (const s of t.steps.values()) {
        // what an older bridge recorded as a step's `text`, the agent's words
        // before the call: they are its reply, shown whole just before the
        // step, never in the card (a bridge now posts them as a reply)
        const said = typeof s.text === "string" ? s.text.trim() : "";
        if (said && !repliedWith(replies.get(t.key) ?? [], said)) items.push({ at: s.at, n: s.n - 0.5, type: "said", t, s, text: said });
        items.push({ at: s.at, n: s.n, type: "step", t, s });
      }
      // a call no step ended: while its turn works (and waits on no one),
      // one of its latest response's is running, its live line after all
      // the turn said (its words before the call are a reply the step
      // comes after); any other may have run (a runtime ends a response's
      // calls before it asks again), shown where it was asked for, as is
      // every one once the turn ended
      const calls = unended(t);
      const latest = [...t.calls.values()].reduce((a, c) => (!a || c.n > a.n ? c : a), null)?.response;
      const live = running(t);
      const now = live ? calls.filter((c) => c.response === latest) : [];
      open.set(t.key, now.length);
      const after = Math.max(t.lastAt, lastSaid.get(t.key) ?? -Infinity);
      for (const c of calls) {
        const runs = now.includes(c);
        if (runs && (waiting(t) || waitsOnWords(t))) continue;
        const s = { ...c, step: `c${c.n}`, call: true, maybe: !runs };
        items.push(runs ? { at: after, n: Number.MAX_SAFE_INTEGER - now.length + now.indexOf(c), type: "step", t, s } : { at: c.at, n: c.n, type: "step", t, s });
      }
      for (const p of t.prompts.values()) items.push({ at: p.at, n: p.n, type: "prompt", t, p });
      for (const x of t.notices.values()) items.push({ at: x.at, n: x.n, type: "notice", t, x });
      if (t.end && t.end.outcome !== "idle") items.push({ at: t.end.at, n: t.end.n, type: "end", t });
    }
    const now = Date.now();
    for (const [key, d] of state.drafts) if (now - d.at > DRAFT_STALE_MS) state.drafts.delete(key);
    for (const [key, d] of state.drafts) {
      // a draft shows after the last record of its poster's turn; with no
      // turn.start of its read (a visitor who may not read `work`), only an
      // agent's shows (its kind as the platform says it), last
      const t = state.turns.get(key);
      if (t && started(t)) items.push({ at: t.lastAt, n: t.lastN + 0.5, type: "draft", key, d });
      else if (isAgent(d.principal)) items.push({ at: t?.lastAt ?? Infinity, n: (t?.lastN ?? 0) + 0.5, type: "draft", key, d });
    }
    for (const t of state.turns.values()) {
      // (a live call's card says it works)
      if (running(t) && !state.drafts.has(t.key) && !waiting(t) && !(open.get(t.key) && !waitsOnWords(t))) items.push({ at: t.lastAt, n: t.lastN + 0.5, type: waitsOnWords(t) ? "asked" : "working", t });
    }
    for (const a of state.asks.values()) if (a.at >= lo && a.at <= hi) items.push({ at: a.at, n: a.n, type: "ask", a });
    if (state.pending) items.push({ at: state.pending.at, n: state.pending.n + 0.5, type: "working", t: null });
    for (const m of state.sending.values()) items.push({ at: m.at, n: m.n, type: "message", m });
    for (const m of state.failed.values()) items.push({ at: m.at, n: m.n, type: "message", m });
    items.sort((a, b) => a.at - b.at || a.n - b.n);
    const out = [];
    for (const it of items) {
      const prev = out[out.length - 1];
      if (it.type === "step" && prev?.type === "steps" && prev.t === it.t) {
        prev.steps.push(it.s);
        continue;
      }
      // a running card's head says its turn works: no working line under it
      if (prev?.type === "steps" && it.type === "working" && prev.t === it.t) continue;
      out.push(it.type === "step" ? { type: "steps", t: it.t, steps: [it.s] } : it);
    }
    return out;
  }

  // ---- rendering: one node per item, made again only when what it shows
  // changed, so a card being clicked is never swapped out under the hand ----
  const nodes = new Map(); // key -> { sig, node }
  const keyOf = new WeakMap(); // node -> its item's key, so a place survives its node made again
  const fresh = new Set(); // bubbles made since the last fit
  function cached(key, sig, make) {
    const c = nodes.get(key);
    if (c && c.sig === sig) return c.node;
    const node = make();
    nodes.set(key, { sig, node });
    keyOf.set(node, key);
    return node;
  }

  // What the next frame draws: the whole timeline (`schedule`), or only the
  // drafts whose text alone changed (`drafted`).
  let scheduled = false;
  let drawAsked = false;
  const drafted = new Set();
  function drawNext() {
    if (drawAsked) return;
    drawAsked = true;
    requestAnimationFrame(() => {
      drawAsked = false;
      const whole = scheduled;
      const drafts = [...drafted];
      scheduled = false;
      drafted.clear();
      if (whole || (drafts.length && !redrawDrafts(drafts))) render();
    });
  }
  function schedule() {
    scheduled = true;
    drawNext();
  }

  function itemNode(it) {
    switch (it.type) {
      case "message":
        return messageNode(it.m);
      case "steps":
        return stepsNode(it.t, it.steps);
      case "said":
        return saidNode(it.t, it.s, it.text);
      case "prompt":
        return promptNode(it.t, it.p);
      case "ask":
        return askNode(it.a);
      case "end":
        return endNode(it.t);
      case "notice":
        return noticeNode(it.t, it.x);
      case "draft":
        return draftNode(it.key, it.d);
      case "asked":
        return askedNode(it.t);
      case "history":
        return historyNode(it.h);
      default:
        return workingNode(it.t);
    }
  }

  // An item the page cannot draw (a record shaped as nothing here expects,
  // a renderer's fault) is a quiet line in its place, said once to the
  // console: no one record keeps the rest of the chat from drawing.
  function drawn(it) {
    try {
      return itemNode(it);
    } catch (err) {
      const key = `x:${it.type}:${it.m?.seq ?? it.key ?? it.t?.key ?? "pending"}:${it.steps?.[0].step ?? it.s?.step ?? it.p?.prompt ?? it.x?.seq ?? ""}`;
      if (!nodes.has(key)) console.error("chat: a part of the chat could not be shown", it, err);
      return [key, cached(key, "", () => {
        const line = el("div", "msg notice unshown");
        line.replaceChildren(icon("alert"));
        line.append(el("span", null, "This part of the chat could not be shown."));
        return line;
      })];
    }
  }

  // On opening, draw from the end until the viewport is full. Double
  // the batch each time so even a page of short lines needs few layouts.
  // The next draw adds the rest above it, keeping the reader's place as
  // when a page of older messages comes in.
  function firstScreen(items, col) {
    const height = $("scroll").clientHeight;
    const rows = [];
    let end = items.length;
    while (end) {
      const start = Math.max(0, end - Math.max(1, rows.length));
      const batch = items.slice(start, end).map(drawn);
      col.prepend(...batch.map(([, node]) => node));
      rows.unshift(...batch);
      end = start;
      if (end && col.offsetHeight >= height) {
        requestAnimationFrame(schedule);
        break;
      }
    }
    return rows;
  }

  function render(opening = false) {
    scheduled = false;
    const col = $("messages");
    const { node: anchor, top } = history.anchor ?? (!stuck ? visibleAnchor() : {});
    const used = new Set();
    const shown = [];
    for (const [key, node] of setupNodes()) {
      used.add(key);
      shown.push(node);
    }
    const items = timeline();
    const rows = opening && stuck && !col.childElementCount && col.clientWidth ? firstScreen(items, col) : items.map(drawn);
    for (const [key, node] of rows) {
      used.add(key);
      shown.push(node);
    }
    // a new chat's start shows once its history is read and holds nothing,
    // never before (it would flash) nor while the launcher's message is on its way
    if (!shown.length && caughtUp && !sent) {
      const [key, node] = emptyNode();
      used.add(key);
      shown.push(node);
    }
    for (const key of nodes.keys()) if (!used.has(key)) nodes.delete(key);
    // only what moved is moved
    shown.forEach((node, i) => {
      if (col.children[i] !== node) col.insertBefore(node, col.children[i] ?? null);
    });
    while (col.children.length > shown.length) col.lastElementChild.remove();
    fitUserBubbles([...fresh]);
    fresh.clear();
    renderChrome();
    renderHere();
    renderHelpers();
    // The reader's place is its item, not its node: one made again in this
    // draw (its poster's name come since, say, while earlier messages load)
    // is found by its key, so the place holds through the draw that adds
    // the messages above it.
    const placed = anchor?.isConnected ? anchor : nodes.get(keyOf.get(anchor))?.node;
    if (stuck) toEnd();
    else if (placed?.isConnected) {
      $("scroll").scrollTop += placed.getBoundingClientRect().top - top;
      if (history.anchor) history.anchor.node = placed;
      held = { node: placed, top };
    }
    if (!history.loading) history.anchor = null;
    if (history.watch && !history.loading) {
      history.watch = false;
      watchEarlier();
    }
    showLatest();
    animateSentMessages();
  }

  // Drafts whose text alone changed, each drawn in its node: a draft's place
  // is its turn's, which its text does not move. One not shown, or made
  // anew (its poster's name changed), another gone stale (`timeline` drops
  // it), or earlier messages loading (their place is `render`'s): false,
  // and the whole timeline is drawn.
  function redrawDrafts(keys) {
    const now = Date.now();
    if (history.anchor || history.watch || [...state.drafts.values()].some((d) => now - d.at > DRAFT_STALE_MS)) return false;
    const { node: anchor, top } = !stuck ? visibleAnchor() : {};
    for (const key of keys) {
      const d = state.drafts.get(key);
      const shown = nodes.get(`d:${key}`)?.node;
      if (!d || !shown?.isConnected || draftNode(key, d)[1] !== shown) return false;
    }
    if (stuck) toEnd();
    else if (anchor?.isConnected) {
      $("scroll").scrollTop += anchor.getBoundingClientRect().top - top;
      held = { node: anchor, top };
    }
    showLatest();
    return true;
  }

  // A message sent from this page rises from the composer into the thread
  // as it shows, sending (its bubble dimmed, "Sending…" for its time): a
  // visual copy crosses the scroll boundary above the composer while the
  // real bubble keeps its layout and accessibility, and follows it if its
  // record replaces it on the way (the same post id) or a reply scrolls it.
  function animateSentMessages() {
    const col = $("messages");
    const of = (id) => col.querySelector(`.msg.user.mine[data-post="${CSS.escape(id)}"]`);
    for (const [id, origin] of outgoingOrigins) {
      const message = of(id);
      if (!message && performance.now() - origin.at < 4000) continue;
      outgoingOrigins.delete(id);
      const bubble = message?.querySelector(":scope > .bubble");
      if (!bubble || sendReducedMotion.matches || document.hidden) continue;
      const target = bubble.getBoundingClientRect();
      const viewport = $("scroll").getBoundingClientRect();
      if (!target.height || target.bottom < viewport.top || target.top > viewport.bottom) continue;
      const copy = bubble.cloneNode(true);
      copy.classList.add("send-flight");
      copy.setAttribute("aria-hidden", "true");
      copy.style.width = `${target.width}px`;
      root.append(copy);
      const recent = performance.now() - origin.at < 1200;
      const startY = Math.max(recent ? origin.y : 0, target.top + target.height / 2 + 16);
      const began = performance.now();
      let frame = 0;
      const finish = () => {
        cancelAnimationFrame(frame);
        copy.remove();
        of(id)?.classList.remove("send-arriving");
        messageFlights.delete(id);
      };
      const tick = (now) => {
        const current = of(id);
        const destination = current?.querySelector(":scope > .bubble");
        if (!destination || sendReducedMotion.matches || document.hidden) return finish();
        current.classList.add("send-arriving");
        const rect = destination.getBoundingClientRect();
        const t = Math.min(1, (now - began) / 280);
        // The same restrained spring as the desktop's panels and menus.
        const p = t === 1 ? 1 : 1 - Math.exp(-8 * t) * (Math.cos(6 * t) + 4 / 3 * Math.sin(6 * t));
        const y = rect.top + (startY - rect.top - rect.height / 2) * (1 - p);
        // Start at the bubble's final horizontal position: only travel upward.
        copy.style.transform = `translate(${rect.left}px, ${y}px)`;
        // as dim as its bubble is now: sending, then sent (chat.css `.sending`)
        const dim = current.classList.contains("sending") ? SENDING_OPACITY : 1;
        copy.style.opacity = String(dim * Math.min(1, .25 + .75 * p));
        if (t === 1) finish(); else frame = requestAnimationFrame(tick);
      };
      messageFlights.set(id, finish);
      tick(began);
    }
    // A record may replace a sending message during its entrance.
    for (const id of messageFlights.keys()) of(id)?.classList.add("send-arriving");
  }
  const stopMessageFlights = () => { for (const finish of [...messageFlights.values()]) finish(); };
  sendReducedMotion.addEventListener("change", () => { if (sendReducedMotion.matches) stopMessageFlights(); });
  addEventListener("resize", stopMessageFlights);
  document.addEventListener("visibilitychange", () => { if (document.hidden) stopMessageFlights(); });
  $("scroll").addEventListener("wheel", stopMessageFlights, { passive: true });
  $("scroll").addEventListener("touchstart", stopMessageFlights, { passive: true });

  // The first run's making, as the shell says the platform has it: one
  // card above the chat (no one's message), each step done, being done,
  // not yet, or failed, and Try again when it failed.
  // Until an agent is a member, nothing is sent.
  const setupHolds = () => !!setup && !chatAgents().length;
  function setupNodes() {
    if (!setup) return [];
    const key = "setup";
    return [[key, cached(key, JSON.stringify(setup), () => {
      const card = el("div", "setup-card");
      card.setAttribute("role", "status");
      card.append(el("p", "setup-title", "Setting up your agent"));
      const steps = el("ol", "setup-steps");
      for (const s of setup.steps) steps.append(el("li", s.state, s.text));
      if (setup.steps.length) card.append(steps);
      if (setup.error) {
        const error = el("div", "setup-error");
        error.setAttribute("role", "alert");
        error.append(el("p", null, setup.error));
        const retry = el("button", null, "Try again");
        retry.type = "button";
        retry.onclick = () => {
          if (!rosterOrigin) return;
          retry.disabled = true;
          window.parent.postMessage({ fragment: KIND.retrySetup }, rosterOrigin);
        };
        error.append(retry);
        card.append(error);
      }
      return card;
    })]];
  }

  // The chat's color (its lead's), its name, Stop, and the placeholder.
  function renderChrome() {
    const agents = chatAgents();
    const first = lead();
    root.style.setProperty("--chat-agent-color", colorOf(first));
    const names = agents.map((a) => who(a).name);
    const title = names.length ? names.join(", ") : "Chat";
    if (document.title !== title) document.title = title;
    $("head-label").textContent = title;
    // its agents' faces, drawn again only when one changed (a picture's image is kept)
    const marked = (agents.length ? agents : [first]).slice(0, 3);
    const marks = JSON.stringify(marked.map((a) => [a, a ? who(a).picture : null]));
    if ($("head-marks").dataset.shown !== marks) {
      $("head-marks").dataset.shown = marks;
      $("head-marks").replaceChildren(...marked.map((a) => (a ? face(a, who(a)) : avatar(colorOf(a), "tiny"))));
    }
    const mine = myTurn();
    const stop = $("stop");
    stop.disabled = !mine || state.stopping.has(mine.id);
    stop.dataset.turn = mine?.id ?? "";
    if (canPost()) {
      const firstName = first ? who(first).name : null;
      const others = mentionable().length > 1;
      // while it works, a message waits its turn (marked queued); its owner may steer it instead
      const steers = mine && menuOf(mine.agent).some((c) => c.name === "steer");
      const askedMe = answeringMe();
      // one waiting on a card of theirs no message answers (its buttons, or
      // a code only their computer reads): it waits for them, not works
      const waitsOnMe = [...state.turns.values()].find((t) => [...t.prompts.values()].some((p) => mayAnswer(t, p)));
      input.placeholder = askedMe
        ? `Your answer for ${who(askedMe.agent).name}`
        : waitsOnMe
          ? `${who(waitsOnMe.agent).name} is waiting for you`
          : mine
            ? `${who(mine.agent).name} is working: a message waits its turn${steers ? ", or Steer it now" : ""}`
            : !firstName
              ? "Message"
              : others
                ? `Message ${firstName}, or @ someone else`
                : `Message ${firstName}`;
    }
    refreshSend();
    if (setupHolds()) {
      input.placeholder = "Write your first message…";
      $("note").textContent = "Send turns on once your agent is in this chat.";
    } else if (setup) $("note").textContent = "";
  }

  // What a chat continued from the Session Archive was: where it came from,
  // its summary folded, and the newest of what was said, as the chat's own
  // messages look; then the line it goes on from. Read-only, never quoted.
  function historyNode(h) {
    const b = h.body;
    const key = `h:${h.seq}`;
    return [key, cached(key, JSON.stringify(b), () => {
      const box = el("section", "history-block");
      const day = (at) => (typeof at === "string" && at ? new Date(at).toLocaleDateString(undefined, { year: "numeric", month: "short", day: "numeric" }) : "");
      const when = [day(b.started_at), day(b.ended_at)].filter((d, i, all) => d && all.indexOf(d) === i).join(" – ");
      // from an import (`archive`, `key`) or an archived chat (`chat`); `agent`:
      // who it was with, when not this chat's agent
      const from = typeof b.title === "string" ? b.title : "an earlier chat";
      box.append(el("p", "history-head", [`From “${from}”`, typeof b.agent === "string" && b.agent ? `with ${b.agent}` : "", when].filter(Boolean).join(" · ")));
      if (typeof b.summary === "string" && b.summary.trim()) {
        const d = el("details", "tools");
        const s = el("summary");
        s.append(el("span", null, "Earlier, summarized"), icon("chevron", "chev"));
        const detail = el("div", "step-detail");
        detail.append(el("pre", null, b.summary));
        d.append(s, detail);
        box.append(d);
      }
      if (Number.isInteger(b.earlier) && b.earlier > 0) box.append(el("p", "history-head", `${b.earlier} earlier ${b.earlier === 1 ? "message" : "messages"} ${typeof b.chat === "string" ? `in “${from}”` : "in your Session Archive"}`));
      for (const m of Array.isArray(b.messages) ? b.messages : []) {
        if (typeof m?.text !== "string" || !m.text.trim()) continue;
        const msg = el("div", `msg ${m.role === "user" ? "user mine" : "agent"}`);
        if (m.role === "user") msg.append(el("div", "bubble", m.text));
        else {
          const md = el("div", "md");
          md.append(renderMarkdown(m.text));
          msg.append(md);
        }
        box.append(msg);
      }
      box.append(el("p", "history-foot", "Continued here"));
      return box;
    })];
  }

  function messageNode(entry) {
    // a relayed message shows as its owner's; a heard message shows as its outside speaker
    const owner = relayedOwner(entry);
    const heard = heardSpeaker(entry, state.members);
    const room = roomOf(entry, state.members);
    const context = contextOf(entry, state.members);
    const via = viaLabel(entry, state.members);
    const m = owner ? { ...entry, principal: owner, heard: null, via, room, context } : { ...entry, heard, via, room, context };
    const w = whoMessage(entry);
    const mine = !heard && m.principal === state.me?.principal;
    const key = `m:${m.seq}`;
    const quoted = m.replyTo ? (state.chat.find((x) => x.seq === m.replyTo) ?? null) : null;
    const waits = !w.agent && queued(m);
    const turnRoom = w.agent && m.turn ? roomLabel(state.turns.get(turnKey(m.principal, m.turn))?.room) : "";
    const ctxSig = context.length ? `${context.length}:${context[0].name}:${context[context.length - 1].text.length}` : "";
    const sig = [w.name, w.agent, mine, w.picture ?? "", w.color ?? "", canPost(), waits, quoted ? `${quoted.seq}:${whoMessage(quoted).name}` : m.replyTo ?? "", m.error ?? "", m.retrying ?? false, m.sending ?? false, m.post ?? "", m.via ?? "", heard?.from ?? "", room?.id ?? "", room?.name ?? "", ctxSig, turnRoom].join("|");
    return [key, cached(key, sig, () => (w.agent ? agentMessage(m, w, true, turnRoom || null) : userMessage(m, w, mine, quoted, waits)))];
  }

  /// Whether a person's message waits for its agent: no turn started on it
  /// yet, while the agent it is for runs a turn that started before it,
  /// one that is not asking them something (its last word before the
  /// message a reply of its own: the message is likely its answer).
  function queued(m) {
    if (m.command || m.error || m.sending) return false;
    const turns = [...state.turns.values()];
    if (turns.some((t) => t.cause?.channel === "chat" && t.cause?.seq === m.seq)) return false;
    const named = chatAgents().filter((a) => mentions(m.text).includes(handleOf(a)));
    const targets = m.to.length ? m.to : named.length ? named : [lead()];
    return turns.some((t) => {
      if (!running(t) || !targets.includes(t.agent) || t.startAt > m.at) return false;
      // it answered the turn's card: it waits for nothing
      if (answeredCard(t, m)) return false;
      if ((t.room ?? null) !== (roomOf(m, state.members)?.id ?? null)) return true;
      // owner Stop on an outside speaker's door turn does not make an owner's
      // message an answer to that turn
      if (t.cause?.channel !== "tasks" && t.asker !== m.principal) return true;
      if (controllerOf(t, state.members) !== m.principal) return true;
      // Chat and work have independent sequence cursors. Compare their
      // times so loading older work cannot change whether a reply waits.
      const said = Math.max(-1, ...state.chat.filter((r) => r.turn === t.id && r.principal === t.agent && r.seq < m.seq).map((r) => r.at));
      const did = Math.max(-1, ...[...t.steps.values(), ...t.prompts.values()].filter((s) => s.at <= m.at).map((s) => s.at));
      return !(said >= 0 && said > did);
    });
  }

  // A message's Reply: the composer quotes it (`reply_to`).
  function replyButton(m) {
    const b = el("button", "icon-button reply");
    b.type = "button";
    b.title = "Reply";
    b.setAttribute("aria-label", "Reply");
    b.replaceChildren(icon("reply"));
    b.onclick = () => quote(m);
    return b;
  }

  // What a message quotes, above it: who said it and its first words; a
  // click shows it.
  function quoteNode(m, quoted) {
    const q = el("button", "quote");
    q.type = "button";
    if (!quoted) {
      q.append(el("span", "quote-text", "a message from earlier"));
      q.disabled = true;
      return q;
    }
    q.append(el("span", "quote-who", whoMessage(quoted).name), quoteText(el("span", "quote-text"), quoted));
    q.onclick = () => $("messages").querySelector(`[data-seq="${quoted.seq}"]`)?.scrollIntoView({ block: "center", behavior: "smooth" });
    return q;
  }
  const quotedText = (m) => (m.command ? `/${m.command}${m.text ? ` ${m.text}` : ""}` : m.text || m.attachments.map((a) => a.name).join(", "));
  const shownQuote = (m) => {
    const line = quotedText(m).replace(/\s+/g, " ").trim();
    return line.length > QUOTE_SHOWN_CHARS ? `${line.slice(0, QUOTE_SHOWN_CHARS)}…` : line;
  };
  // a quote's words in `span`: an agent's as its markdown shows them inline
  // (bold, code; a link its words alone, never a link in a button), a
  // person's as typed
  function quoteText(span, m) {
    const line = shownQuote(m);
    if (!isAgent(m.principal)) {
      span.textContent = line;
      return span;
    }
    inline(span, line);
    for (const a of span.querySelectorAll("a")) a.replaceWith(a.textContent);
    return span;
  }

  // Recent room messages carried beside a room message (`context`), folded
  // quietly above the bubble so the timeline stays calm until opened.
  function roomContextNode(context, room) {
    const d = el("details", "room-context");
    const s = el("summary");
    const where = room?.name ? ` in ${room.name}` : "";
    s.append(icon("chevron", "chev"), el("span", null, `${plural(context.length, "earlier message")}${where}`));
    const list = el("div", "room-context-list");
    for (const c of context) {
      const row = el("div", "room-context-item");
      row.append(el("span", "room-context-who", c.name), el("span", "room-context-text", c.text));
      list.append(row);
    }
    d.append(s, list);
    return d;
  }

  function userMessage(m, w, mine, quoted, waits) {
    const wrap = el("div", `msg user ${mine ? "mine" : "other"}${m.sending ? " sending" : ""}`);
    wrap.dataset.seq = m.seq;
    // this page's post: the same id while it sends and once it is sent
    const post = m.sending ? m.id : m.post;
    if (post) wrap.dataset.post = post;
    if (!mine) wrap.append(byline(m.principal, w, m.heard ? m.via : null));
    if (m.context?.length) wrap.append(roomContextNode(m.context, m.room));
    if (m.replyTo) wrap.append(quoteNode(m, quoted));
    if (m.attachments.length) wrap.append(attachmentsNode(m.attachments));
    if (m.command) {
      // a command, as it was typed: its name, then its words
      const bubble = el("div", "bubble command");
      bubble.append(el("code", "command-name", `/${m.command}`));
      if (m.text) bubble.append(` ${m.text}`);
      fresh.add(bubble);
      wrap.append(bubble);
    } else if (m.text) {
      const bubble = el("div", "bubble", m.text);
      fresh.add(bubble);
      wrap.append(bubble);
    }
    const actions = el("div", "actions");
    if (canPost() && !m.error && !m.sending) actions.append(replyButton(m));
    if (waits) {
      // its agent answers it after the turn it is in now
      const label = el("span", "queued");
      label.replaceChildren(icon("clock"));
      label.append("Queued");
      actions.append(label);
    }
    // said elsewhere (through its agent's door), and relayed here
    if (m.via && !m.heard) actions.append(el("span", "via", `via ${m.via}`));
    // sent once the platform has its record: until then it says so, no time
    actions.append(m.sending ? el("span", "time", "Sending…") : el("span", "time", time(m.at)));
    wrap.append(actions);
    if (m.error) {
      const error = el("div", "message-error");
      error.setAttribute("role", "status");
      const retry = el("button", "message-retry", m.retrying ? "Retrying…" : "Retry");
      retry.type = "button";
      retry.disabled = m.retrying;
      retry.onclick = async () => {
        try { await fragment.post("chat", m.body, { id: m.id }); }
        catch { /* the post observer updates this message's error */ }
      };
      error.append(el("span", null, `Could not post: ${m.error}`), retry);
      wrap.append(error);
    }
    return wrap;
  }

  function agentMessage(m, w, quotable = true, roomTag = null) {
    const wrap = el("div", "msg agent");
    if (m.seq !== null) wrap.dataset.seq = m.seq;
    if (m.turn) wrap.dataset.turn = m.turn;
    const body = el("div", "md");
    body.append(renderMarkdown(m.text));
    openBeside(body);
    wrap.append(byline(m.principal, w, roomTag), body);
    if (m.attachments.length) wrap.append(attachmentsNode(m.attachments));
    const actions = el("div", "actions");
    const copy = el("button", "icon-button copy");
    copy.type = "button";
    copy.title = "Copy";
    copy.setAttribute("aria-label", "Copy reply");
    copy.replaceChildren(icon("copy"));
    copy.onclick = () => copyText(m.text, copy);
    const shareButton = el("button", "icon-button share");
    shareButton.type = "button";
    shareButton.title = "Share reply";
    shareButton.setAttribute("aria-label", "Share reply");
    shareButton.replaceChildren(icon("share"));
    shareButton.onclick = () => feedback(shareButton, () => share({ text: m.text, title: document.title }));
    if (canPost() && quotable) actions.append(replyButton(m));
    actions.append(copy, shareButton, el("span", "time", time(m.at)));
    wrap.append(actions);
    return wrap;
  }

  // What an older bridge kept as a step's words (`text`, the model's words
  // before the call): the agent said them, so they are its reply, whole as
  // recorded, just before the step and never in its card, as a bridge now
  // posts them (docs/chat-records.md). No Reply: no record of `chat` holds
  // them for a message to quote.
  function saidNode(t, s, text) {
    const key = `c:${t.key}:${s.step}`;
    const w = who(t.agent);
    const sig = [w.name, w.picture ?? "", w.color ?? "", text].join("|");
    return [
      key,
      cached(key, sig, () => {
        const node = agentMessage({ seq: null, at: s.at, principal: t.agent, text, turn: t.id, attachments: [] }, w, false);
        node.dataset.step = String(s.step);
        return node;
      }),
    ];
  }

  const attachmentsNode = renderMessageAttachments;

  // A link to another fragment's page (an app an agent made) gets "Open":
  // the shell that frames the chat opens it beside the chat, in its viewer
  // (`{fragment: KIND.open, url}`; docs/api.md, The shell). The link itself
  // still opens a tab.
  function openBeside(md) {
    if (!framed) return;
    for (const a of md.querySelectorAll("a[href]:not(.md-image-link)")) {
      if (!fragmentPage(a.href)) continue;
      const open = el("button", "open-beside");
      open.type = "button";
      open.title = "Open beside the chat";
      open.replaceChildren(icon("panel"));
      open.append("Open");
      open.onclick = () => window.parent.postMessage({ fragment: KIND.open, url: a.href }, "*");
      a.after(open);
    }
  }

  // A turn's consecutive steps, one card: a quiet timeline of its tool
  // steps alone (whatever the agent says is a reply, between its cards).
  // While its turn works the card's head says for how long, and only its
  // last three steps show under it (chat.css), each older one fainter; once
  // done it folds to one line, how long it worked. Opened, it is every step
  // on a line of its own: its icon, which names its verb in the tense it is
  // in, and its arguments. A step opened shows its whole arguments and what
  // came of it.
  // Reading widths inside closed details forces the browser to lay out
  // hidden steps. Fit a card when it opens, and only open cards on resize.
  function fitSteps(card) {
    if (!card.open || !card.isConnected) return;
    for (const args of card.querySelectorAll(".step-args")) fitStepArgs(args);
  }
  let stepWidth = 0;
  const stepWidths = new ResizeObserver(([entry]) => {
    if (entry.contentRect.width === stepWidth) return;
    stepWidth = entry.contentRect.width;
    for (const card of $("messages").querySelectorAll("details.tools[open]")) fitSteps(card);
  });
  stepWidths.observe($("messages"));
  // Each live card's head counts the time its turn has worked.
  setInterval(() => {
    for (const n of $("messages").querySelectorAll(".tools [data-since]")) n.textContent = `Working for ${took(Date.now() - Number(n.dataset.since))}`;
    for (const n of $("messages").querySelectorAll(".tools [data-running-since]")) n.textContent = took(Date.now() - Number(n.dataset.runningSince));
    for (const n of $("helpers").querySelectorAll("[data-since]")) n.textContent = minutes(Date.now() - Number(n.dataset.since));
    // (a set whose `until` passed leaves the bar)
    renderHelpers();
  }, 1000);
  // Where a card's work ends: the first record of its own turn after its
  // last step (a reply, a card, a notice, its next step), else the turn's
  // end; never anything else in the chat (a later message, another
  // agent's turn), which says nothing of how long this turn worked. Null
  // while its turn runs with nothing after it.
  function cardEnd(t, steps) {
    const last = steps[steps.length - 1];
    let end = t.end?.at ?? null;
    const sooner = (at) => {
      if (end === null || at < end) end = at;
    };
    // `work`'s records are ordered by time, then seq; a reply on `chat`, by time
    const after = (x) => x.at > last.at || (x.at === last.at && x.n > last.n);
    for (const x of [...t.steps.values(), ...t.prompts.values(), ...t.notices.values()]) if (after(x)) sooner(x.at);
    for (const m of state.chat) if (m.turn === t.id && m.principal === t.agent && m.at > last.at) sooner(m.at);
    return end;
  }
  function stepsNode(t, steps) {
    const key = `s:${t.key}:${steps[0].step}`;
    const last = steps[steps.length - 1];
    const live = running(t) && (last.n === t.lastN || (last.call && !last.maybe));
    const agent = profiles.get(t.agent)?.fragment ?? null;
    const until = live ? null : cardEnd(t, steps);
    const sig = JSON.stringify([steps, live, agent, until]);
    const before = nodes.get(key)?.node;
    return [
      key,
      cached(key, sig, () => {
        const d = el("details", "tools");
        d.dataset.turn = t.id;
        d.style.setProperty("--step-agent", colorOf(t.agent));
        // the turn's first card counts from its start, any later one from its first step
        const first = Math.min(...[...t.steps.values(), ...steps].map((s) => s.at));
        const from = steps[0].at === first ? t.startAt : steps[0].at;
        const summary = el("summary");
        if (live) {
          summary.append(el("span", "step-dot"));
          const since = el("span", "shimmer", `Working for ${took(Date.now() - from)}`);
          since.dataset.since = String(from);
          summary.append(since);
        } else {
          const kinds = el("span", "step-kinds");
          for (const name of [...new Set(steps.map((s) => stepSays(s).icon))].slice(0, 4)) {
            const i = el("i");
            i.append(icon(name));
            kinds.append(i);
          }
          summary.append(kinds, el("span", null, `Worked for ${took((until ?? t.lastAt) - from)}`));
        }
        summary.append(el("span", null, `· ${plural(steps.length, "step")}`), icon("chevron", "chev"));
        // the step it is on now: the last of a card its turn works in, unless
        // it failed (a runtime's progress may say `ok` before its result) or
        // is a call's observed end (`status`: it ran already)
        const lines = steps.map((s, i) => stepLine(t, s, (live && i === steps.length - 1 && s.ok !== false && !s.status) || (live && s.call && !s.maybe), agent));
        d.dataset.lines = String(lines.length);
        d.append(summary, ...lines);
        // a line come since the last draw arrives as the ones before it step back
        if (live && before && Number(before.dataset.lines) < lines.length) {
          d.classList.add("advanced");
          setTimeout(() => d.classList.remove("advanced"), 400);
        }
        const show = () => {
          const whole = state.toggled.get(key) === true;
          d.open = live || whole;
          d.classList.toggle("rolling", live && !whole);
          if (d.open) requestAnimationFrame(() => fitSteps(d));
        };
        const toggle = () => {
          if (state.toggled.get(key) === true) state.toggled.delete(key);
          else state.toggled.set(key, true);
          d.classList.remove("advanced");
          show();
        };
        summary.onclick = (e) => {
          e.preventDefault();
          toggle();
        };
        // the rolling lines open the card whole too
        d.onclick = (e) => {
          if (d.classList.contains("rolling") && !summary.contains(e.target)) toggle();
        };
        show();
        return d;
      }),
    ];
  }

  // A step's line: its icon, its arguments. The icon says the verb (its
  // accessible name, in the tense the step is in), so the verb shows in
  // words only where the icon cannot say it: a step with no arguments,
  // another tool's (its wrench names none), and a failed one (its colour
  // alone would say so).
  function stepLine(t, s, now, agent) {
    const says = stepSays(s, now);
    const step = el("div", `step${s.ok === false ? " error" : ""}${now ? " running" : ""}${s.maybe ? " maybe" : ""}`);
    const known = Object.hasOwn(STEP_SAYS, s.category);
    step.dataset.category = known ? s.category : "other";
    const opens = !!(says.args || s.excerpt);
    const line = el(opens ? "button" : "div", "step-name");
    const label = el("span", "step-label");
    const glyph = icon(says.icon);
    if (known && says.args && s.ok !== false && !s.maybe) {
      glyph.removeAttribute("aria-hidden");
      glyph.setAttribute("role", "img");
      glyph.setAttribute("aria-label", stepSays(s, now, false).verb);
    } else label.append(el("span", `step-verb${now ? " shimmer" : ""}`, says.verb));
    if (says.args) {
      const args = el("span", `step-args${now ? " shimmer" : ""}`, shortStepArgs(says.args, agent));
      args.title = says.args;
      args.dataset.short = args.textContent;
      label.append(args);
    }
    // a call running now: for how long, since it was asked for
    if (s.call && now) {
      const since = el("span", "step-since", took(Date.now() - s.at));
      since.dataset.runningSince = String(s.at);
      label.append(since);
    }
    line.append(glyph, label);
    step.append(line);
    if (!opens) return step;
    line.type = "button";
    const id = `${t.key}:${s.step}`;
    const detail = el("div", "step-detail");
    if (says.args) detail.append(el("pre", "step-call", shortStepArgs(says.args, agent)));
    if (s.excerpt) detail.append(el("pre", "step-result", s.excerpt));
    const show = () => {
      const open = state.openSteps.has(id);
      detail.hidden = !open;
      line.setAttribute("aria-expanded", String(open));
    };
    line.onclick = () => {
      if (state.openSteps.has(id)) state.openSteps.delete(id);
      else state.openSteps.add(id);
      show();
    };
    show();
    step.append(detail);
    return step;
  }

  // An approval: the agent's question and its options, which only the
  // identity it asks may press (docs/chat-records.md, decision 42); once
  // closed, what came of it.
  function promptNode(t, p) {
    const key = `p:${t.key}:${p.prompt}`;
    const closed = t.closed.get(p.prompt) ?? null;
    // only the card's asker's answer counts here, as only theirs counts to the agent
    const card = cardKey(t.key, p.prompt);
    const sent = state.answering.get(card) ?? state.answers.get(card)?.get(p.asks) ?? state.answers.get(p.prompt)?.get(p.asks) ?? null;
    const handed = state.handed.get(card) ?? null;
    const gone = !closed && (expired(p) || t.end?.outcome === "stopped");
    const theirs = mayAnswer(t, p);
    const asks = who(p.asks);
    const by = closed?.by ? who(closed.by).name : "";
    const roomTag = t.room ? roomLabel(t.room) : "";
    const sig = JSON.stringify([closed?.outcome, closed?.option, by, sent, handed, !!rosterOrigin, gone, theirs, asks.name, who(t.agent).name, roomTag]);
    return [
      key,
      cached(key, sig, () => {
        const card = el("div", `prompt${closed || gone ? " closed" : ""}`);
        card.dataset.prompt = p.prompt;
        card.dataset.turn = t.id;
        const head = el("div", "prompt-head");
        head.replaceChildren(icon("shield"));
        head.append(closed || gone ? `${who(t.agent).name} asked` : `${who(t.agent).name} asks`);
        if (roomTag) head.append(el("span", "room-tag", roomTag));
        card.append(head, inline(el("div", "prompt-text"), typeof p.text === "string" ? p.text : ""));
        const label = (id) => p.options.find((o) => o.id === id)?.label ?? id;
        const answered = typeof closed?.text === "string" && closed.text ? closed.text : label(closed?.option);
        if (closed?.outcome === "answered") card.append(outcome("answered", "check", `${answered}${by ? ` · ${by}` : ""}`));
        else if (closed?.outcome === "history_unavailable") card.append(outcome("stopped", "stopped", "Not acted on: ask again"));
        else if (closed?.outcome === "expired") card.append(outcome("expired", "clock", "Expired: no answer in time"));
        else if (closed) card.append(outcome("stopped", "stopped", "Stopped"));
        else if (gone) card.append(outcome("expired", "clock", t.end ? "Closed" : "Expired: no answer in time"));
        else {
          const options = el("div", "options");
          for (const o of p.options) {
            if (o.computer) {
              // answered on its agent's computer alone, never a record
              options.append(computerField(t, p.prompt, o, !theirs || sent !== null || !rosterOrigin));
              continue;
            }
            if (o.words) {
              // answered in words: typed on the card, Enter sends them with it
              options.append(wordsField(t, p.prompt, o, !theirs || sent !== null));
              continue;
            }
            const b = el("button", o.style === "primary" || o.style === "danger" ? o.style : "", o.label || o.id);
            b.type = "button";
            b.dataset.option = o.id;
            b.disabled = !theirs || sent !== null;
            if (sent === o.id) b.classList.add("chosen");
            b.onclick = () => answer(t, p.prompt, o.id);
            options.append(b);
          }
          card.append(options);
          const onComputer = p.options.some((o) => o.computer);
          const note = !theirs ? `Only ${asks.name} can answer this.` : sent !== null ? "Sent…" : onComputer && !rosterOrigin ? "Open this chat in Finite to answer it." : onComputer ? handed ?? "This goes straight to your computer. It isn't kept in this chat." : "";
          if (note) card.append(el("div", "prompt-note", note));
        }
        return card;
      }),
    ];
  }
  // The platform's card (docs/api.md, "One ask"): what the agent asks of
  // whom, worded for whoever reads it, and its buttons, which only whom it
  // asks may press. A lend's are answered here; a Delete… or Set cap… asks
  // the shell, which asks its person in its own dialog and does it as them
  // (`confirm`), and the card is answered once it is done. Once closed,
  // what came of it.
  const ASK_LABELS = {
    lend: { once: "Allow once", always: "Always here", no: "No" },
    delete: { yes: "Delete…", no: "No" },
    cap: { yes: "Set cap…", no: "No" },
  };
  const ASK_SAID = {
    once: "Allowed once",
    always: "Always allowed here",
    no: { lend: "Not allowed", delete: "Not deleted", cap: "Cap not set" },
    yes: { delete: "Deleted", cap: "Cap set" },
  };
  const dollars = (micros) => (micros === null ? "the default" : `$${(micros / 1e6).toFixed(micros % 1e6 ? 2 : 0)}`);
  function askText(a) {
    const me = state.me?.principal;
    const agent = who(a.agent).name;
    const of = a.asks === me ? "your" : `${who(a.asks).name}'s`;
    const asker = a.asker === me ? "you" : a.asker ? who(a.asker).name : "";
    const forWhom = a.asker && a.asker !== a.asks ? ` for ${asker}` : "";
    const what = a.title || a.fragment;
    // a lend kept in another chat, which is no "here" (never named: its title is its own people's)
    const where = a.elsewhere ? " in another chat" : "";
    if (a.what === "accounts") return `${agent} wants to use ${of} accounts${forWhom}${where}.`;
    if (a.what === "spend") return `${agent} wants to spend ${of} credit${forWhom}${where}.`;
    if (a.what === "delete") return `${agent} wants to delete ${what}${forWhom}.`;
    return `${agent} wants to set ${what}'s cap to ${dollars(a.micros)}${forWhom}.`;
  }
  function askNode(a) {
    const key = `ask:${a.seq}`;
    const closed = state.askClosed.get(a.seq) ?? null;
    const sent = state.answering.get(key) ?? null;
    const gone = !closed && expired(a);
    const theirs = !!state.me && a.asks === state.me.principal && !closed && !gone;
    const confirm = a.what === "delete" || a.what === "cap";
    const labels = confirm ? ASK_LABELS[a.what] : ASK_LABELS.lend;
    const by = closed?.by ? who(closed.by).name : "";
    const text = askText(a);
    const sig = JSON.stringify([closed?.option, by, sent, gone, theirs, text, who(a.agent).name, who(a.asks).name]);
    return [
      key,
      cached(key, sig, () => {
        const card = el("div", `prompt${closed || gone ? " closed" : ""}`);
        card.dataset.ask = String(a.seq);
        const head = el("div", "prompt-head");
        head.replaceChildren(icon("shield"));
        head.append(closed || gone ? `${who(a.agent).name} asked` : `${who(a.agent).name} asks`);
        card.append(head, el("div", "prompt-text", text));
        if (closed) {
          const said = typeof ASK_SAID[closed.option] === "object" ? ASK_SAID[closed.option][confirm ? a.what : "lend"] : ASK_SAID[closed.option] ?? closed.option;
          card.append(outcome(closed.option === "no" ? "stopped" : "answered", closed.option === "no" ? "stopped" : "check", `${said}${by ? ` · ${by}` : ""}`));
        } else if (gone) card.append(outcome("expired", "clock", "Expired: no answer in time"));
        else {
          const options = el("div", "options");
          for (const o of a.options) {
            if (!labels[o]) continue;
            const style = o === "once" ? "primary" : o === "yes" ? (a.what === "delete" ? "danger" : "primary") : "";
            const b = el("button", style, labels[o]);
            b.type = "button";
            b.dataset.option = o;
            // a confirm is the shell's to ask and do: only framed by it
            b.disabled = !theirs || sent !== null || (confirm && o === "yes" && !framed);
            if (sent === o) b.classList.add("chosen");
            b.onclick = () => (confirm && o === "yes" ? confirmAsk(a) : answerAsk(a, o));
            options.append(b);
          }
          card.append(options);
          const note = !theirs ? `Only ${who(a.asks).name} can answer this.` : sent !== null ? "Sent…" : confirm && !framed ? "Open this chat in Finite to answer it." : "";
          if (note) card.append(el("div", "prompt-note", note));
        }
        return card;
      }),
    ];
  }
  // An answer to the platform's card: one record, its id the card's, so a
  // second tap is the same; never words, so it starts no turn.
  async function answerAsk(a, option) {
    const key = `ask:${a.seq}`;
    state.answering.set(key, option);
    schedule();
    answersOnTheirWay++;
    tellBusy();
    try {
      await fragment.post("chat", { kind: "ask_answer", option, answers: { channel: "work", seq: a.seq } }, { id: `aa:${a.seq}` });
    } catch (err) {
      // 409: answered first elsewhere; the card says so once closed
      if (err.status !== 409) {
        state.answering.delete(key);
        problem(`Your answer was not sent: ${err.message}`);
      }
      schedule();
    } finally {
      answersOnTheirWay--;
      tellBusy();
    }
  }
  // A Delete… or Set cap…: the shell asks its person and does it; then the card is answered.
  const CONFIRM_ASK_MS = 120_000;
  async function confirmAsk(a) {
    if (!framed || !state.me) return;
    const done = await askShell({ fragment: KIND.confirm, what: a.what, name: a.fragment, micros: a.micros }, CONFIRM_ASK_MS);
    if (done?.ok === true) return answerAsk(a, "yes");
    if (done && !["declined", "not answered"].includes(done.error)) problem(`It wasn't done: ${done.error ?? "the page around this chat did not answer"}`);
  }

  // An option answered in words (a clarify's "Other"): a field on the card,
  // its label the hint; what is typed outlives the card's redraws.
  function wordsField(t, prompt, o, disabled) {
    const card = cardKey(t.key, prompt);
    const form = el("form", "words");
    const field = el("input");
    field.type = "text";
    field.dataset.option = o.id;
    field.placeholder = o.label || o.id;
    field.setAttribute("aria-label", o.label || o.id);
    field.maxLength = TEXT_MAX_BYTES;
    field.enterKeyHint = "send";
    field.value = state.typed.get(card) ?? "";
    field.disabled = disabled;
    const go = el("button", "send");
    go.type = "submit";
    go.title = "Send answer (Enter)";
    go.setAttribute("aria-label", "Send answer");
    go.replaceChildren(icon("send"));
    const ready = () => (go.disabled = disabled || !field.value.trim());
    field.oninput = () => {
      state.typed.set(card, field.value);
      tellBusy();
      ready();
    };
    ready();
    form.onsubmit = (e) => {
      e.preventDefault();
      const words = cutBytes(field.value.trim(), TEXT_MAX_BYTES);
      if (words && !disabled) answer(t, prompt, o.id, words);
    };
    form.append(field, go);
    return form;
  }
  // An option answered on the agent's computer, never in a record (a
  // sign-in's code: docs/chat-records.md, `computer`): typed on the card,
  // masked, and handed to the shell (`KIND.cardToComputer`), which hands it
  // to that computer alone; what came of it is said on the card. Neither
  // kept nor shown here.
  //
  // Masked by its look, not as a password: a password field is one every
  // password manager offers to save, and a code used once is not one to
  // keep (Paul, 2026-11-02, Bitwarden). So a text field, masked by CSS
  // (`.masked`), with each manager's own hint to leave it be, no name, and
  // no form history; a password field only where the CSS is unsupported.
  function computerField(t, prompt, o, disabled) {
    const card = cardKey(t.key, prompt);
    const form = el("form", "words");
    form.autocomplete = "off";
    const field = el("input", "masked");
    field.type = MASKS ? "text" : "password";
    field.autocomplete = "off";
    field.spellcheck = false;
    field.setAttribute("autocapitalize", "off");
    field.setAttribute("autocorrect", "off");
    for (const [name, value] of IGNORED_BY_MANAGERS) field.setAttribute(name, value);
    field.dataset.option = o.id;
    field.placeholder = o.label || o.id;
    field.setAttribute("aria-label", o.label || o.id);
    field.maxLength = TEXT_MAX_BYTES;
    field.enterKeyHint = "send";
    field.disabled = disabled;
    const go = el("button", "send");
    go.type = "submit";
    go.title = "Send to your computer (Enter)";
    go.setAttribute("aria-label", "Send to your computer");
    go.replaceChildren(icon("send"));
    const ready = () => (go.disabled = disabled || !field.value.trim());
    field.oninput = ready;
    ready();
    form.onsubmit = (e) => {
      e.preventDefault();
      const value = field.value.trim();
      if (!value || disabled || !rosterOrigin) return;
      const nonce = crypto.randomUUID();
      state.toComputer.set(nonce, card);
      state.handed.set(card, "Sending to your computer…");
      field.value = "";
      window.parent.postMessage({ fragment: KIND.cardToComputer, agent: t.agent, turn: t.id, prompt, option: o.id, value, nonce }, rosterOrigin);
      schedule();
    };
    form.append(field, go);
    return form;
  }
  function outcome(kind, glyph, text) {
    const line = el("div", `outcome ${kind}`);
    line.replaceChildren(icon(glyph));
    line.append(text);
    return line;
  }

  // How a turn ended when it was not plainly (`idle`): quietly.
  function endNode(t) {
    const key = `e:${t.key}`;
    const name = who(t.agent).name;
    const sig = `${t.end.outcome}|${name}`;
    return [
      key,
      cached(key, sig, () => {
        const line = el("div", `msg notice ${t.end.outcome}`);
        line.dataset.turn = t.id;
        const said = el("span");
        if (t.end.outcome === "stopped") {
          line.replaceChildren(icon("stopped"));
          said.textContent = "Stopped.";
        } else if (t.end.outcome === "error") {
          line.replaceChildren(icon("alert"));
          said.append(`${name} could not finish`);
          if (t.end.error) said.append(": ", el("span", "why", t.end.error));
          else said.append(".");
        } else {
          line.replaceChildren(icon("alert"));
          said.textContent = `${name} stopped (${t.end.outcome}).`;
        }
        line.append(said);
        return line;
      }),
    ];
  }

  // A notice of the agent's runtime (`turn.notice`): a quiet line in the
  // turn, its icon saying what it is about.
  function noticeNode(t, x) {
    const key = `n:${x.seq}`;
    return [
      key,
      cached(key, `${x.category}|${x.text}`, () => {
        const line = el("div", `msg notice runtime ${x.category}`);
        line.dataset.turn = t.id;
        line.dataset.category = x.category;
        line.replaceChildren(icon(NOTICE_ICON[x.category]));
        line.append(el("span", "said", x.text));
        return line;
      }),
    ];
  }

  // A reply as it streams: its draft, the cursor at the end of its text.
  function draftNode(turnKey, d) {
    const key = `d:${turnKey}`;
    const w = who(d.principal);
    const roomTag = roomLabel(state.turns.get(turnKey)?.room);
    const sig = `${w.name}|${roomTag}`;
    let c = nodes.get(key);
    if (!c || c.sig !== sig) {
      const node = el("div", "msg agent streaming");
      node.dataset.turn = d.turn;
      node.append(byline(d.principal, w, roomTag || null), el("div", "md"));
      c = { sig, node, text: null };
      nodes.set(key, c);
    }
    if (c.text !== d.text) {
      const md = c.node.querySelector(".md");
      md.replaceChildren(renderMarkdown(d.text));
      const last = md.lastElementChild;
      (last && last.tagName === "P" ? last : md).append(el("span", "cursor"));
      c.text = d.text;
    }
    return [key, c.node];
  }

  function workingNode(t) {
    const agent = t ? t.agent : state.pending?.target;
    // whose ask it works on: someone a door heard, by name, in their room;
    // an ask carried on from another agent names both ("for Ben (via
    // Juniper)"); its reader's own, no one
    const me = state.me?.principal;
    const cause = causeMessage(t);
    const heard = cause ? heardSpeaker(cause, state.members) : null;
    const room = t?.room ? roomLabel(t.room) : "";
    const inRoom = room ? ` in ${room}` : "";
    const forWhom = heard
      ? ` for ${heard.name}${inRoom}`
      : t?.carried && t.carried !== me && t.asker
        ? ` for ${who(t.carried).name} (via ${who(t.asker).name})${inRoom}`
        : t?.asker && t.asker !== me
          ? (!t.room || state.members.some((m) => m.principal === t.asker) ? ` for ${who(t.asker).name}${inRoom}` : inRoom)
          : inRoom;
    const name = agent ? who(agent).name : "The agent";
    const phase = inRoster(agent)?.phase;
    const present = state.here.some((p) => p.principal === agent);
    const readying = GETTING_READY.has(phase);
    const late = !t && !readying && state.pending && Date.now() - Math.max(state.pending.since, state.readyAt) >= PENDING_MS;
    const said = t ? `${name} is working${forWhom}`
      : phase === "wont_wake" ? `${name}'s computer could not start. Open the computer settings to restart it.`
      : late ? `${name} hasn't picked this up yet.`
      : readying || phase === "asleep" ? `${name} is getting ready…`
      : present ? `Waiting for ${name} to start a reply…` : `Waiting for ${name}…`;
    const key = `w:${t ? t.key : "pending"}`;
    return [
      key,
      cached(key, said, () => {
        const line = el("div", "msg working");
        const hint = el("span", "hint");
        const dots = el("span", "dots");
        dots.append(el("i"), el("i"), el("i"));
        if (!late && phase !== "wont_wake") hint.append(dots);
        hint.append(said);
        line.append(hint);
        return line;
      }),
    ];
  }

  // A turn waiting on its asker's words, in place of its working line: whose.
  function askedNode(t) {
    const asks = t.asked.asks;
    const cause = causeMessage(t);
    const heard = cause ? heardSpeaker(cause, state.members) : null;
    const room = t.room ? roomLabel(t.room) : "";
    const said = asks === state.me?.principal
      ? "Waiting for your answer"
      : heard && asks === cause.principal
        ? `Waiting for ${heard.name}'s answer${room ? ` in ${room}` : ""}`
        : `Waiting for ${who(asks).name}'s answer`;
    const key = `q:${t.key}`;
    return [
      key,
      cached(key, said, () => {
        const line = el("div", "msg working asked");
        line.dataset.turn = t.id;
        const hint = el("span", "hint");
        hint.replaceChildren(icon("asked"));
        hint.append(said);
        line.append(hint);
        return line;
      }),
    ];
  }

  // A new chat: its lead, and a start.
  function emptyNode() {
    const agents = chatAgents();
    const names = agents.map((a) => who(a).name);
    const sig = `${names.join(",")}|${agents.map((a) => who(a).picture ?? "").join(",")}|${canPost()}`;
    return [
      "empty",
      cached("empty", sig, () => {
        const wrap = el("div", "empty");
        wrap.append(agents[0] ? face(agents[0], who(agents[0]), "large") : avatar(colorOf(null), "large"), el("h2", null, names.length ? names.join(", ") : "New chat"));
        wrap.append(el("p", null, !canPost() ? "Nothing has been said here yet." : names.length ? "A fresh start. What should we work on together?" : "No agent is in this chat yet."));
        if (canPost() && names.length) {
          const chips = el("div", "suggestions");
          for (const s of SUGGESTIONS) {
            const b = el("button", null, s);
            b.type = "button";
            b.onclick = () => send(s);
            chips.append(b);
          }
          wrap.append(chips);
        }
        return wrap;
      }),
    ];
  }

  // Who else is here (each person once, whatever their tabs), and who of
  // them is writing.
  function renderHere() {
    const others = new Map();
    for (const p of state.here) {
      if (p.principal === state.me?.principal) continue;
      const was = others.get(p.principal);
      others.set(p.principal, { typing: !!(was?.typing || p.data?.typing) });
    }
    const line = $("here");
    line.hidden = others.size === 0;
    if (!others.size) return line.replaceChildren();
    const faces = el("span", "faces");
    for (const principal of [...others.keys()].slice(0, HERE_FACES_MAX)) faces.append(face(principal));
    const names = [...others.keys()].map((p) => who(p).name);
    const typing = [...others].filter(([, v]) => v.typing).map(([p]) => who(p).name);
    const list = (xs) => (xs.length === 1 ? xs[0] : xs.length === 2 ? `${xs[0]} and ${xs[1]}` : `${xs[0]} and ${xs.length - 1} others`);
    const said = typing.length ? `${list(typing)} ${typing.length === 1 ? "is" : "are"} writing…` : `${list(names)} ${names.length === 1 ? "is" : "are"} here`;
    line.replaceChildren(faces, el("span", null, said));
  }

  // The helpers working now (each agent's newest set, until its `until`), in
  // a bar above the composer: how many, and opened, each one's task (the
  // oldest first, at most HELPERS_SHOWN_MAX) and how long it has run. In a
  // chat of several agents, whose they are, by face. None working, it hides.
  let helpersSig = "";
  function renderHelpers() {
    const bar = $("helpers");
    const now = Date.now();
    const running = [...state.helpers].filter(([, set]) => set.until > now).flatMap(([principal, set]) => set.helpers.map((h) => ({ ...h, principal }))).sort((a, b) => a.since - b.since);
    if (!running.length) state.helpersOpen = false;
    const agents = [...new Set(running.map((h) => h.principal))];
    const group = agents.length > 1 || chatAgents().length > 1;
    const sig = JSON.stringify([state.helpersOpen, group, running.map((h) => [h.principal, h.goal, h.since]), agents.map((a) => [who(a).name, who(a).picture ?? ""])]);
    if (sig === helpersSig) return;
    helpersSig = sig;
    bar.hidden = !running.length;
    bar.classList.toggle("open", state.helpersOpen);
    if (!running.length) return bar.replaceChildren();
    const focused = bar.contains(document.activeElement);
    const head = el("button", "helpers-head");
    head.type = "button";
    head.setAttribute("aria-expanded", String(state.helpersOpen));
    head.setAttribute("aria-controls", "helpers-list");
    head.addEventListener("click", () => {
      state.helpersOpen = !state.helpersOpen;
      renderHelpers();
    });
    const count = `${plural(running.length, "helper")} working`;
    if (group) {
      const faces = el("span", "faces");
      for (const a of agents.slice(0, HERE_FACES_MAX)) faces.append(face(a));
      const names = agents.map((a) => who(a).name);
      const list = names.length === 1 ? names[0] : names.length === 2 ? `${names[0]} and ${names[1]}` : `${names[0]} and ${names.length - 1} others`;
      head.append(faces, el("span", "helpers-said", `${list}: ${count}`));
    } else head.append(icon("users", "helpers-icon"), el("span", "helpers-said", count));
    head.append(icon("chevron", "chev"));
    const parts = [head];
    if (state.helpersOpen) {
      const list = el("ul", "helpers-list");
      list.id = "helpers-list";
      for (const h of running.slice(0, HELPERS_SHOWN_MAX)) {
        const line = el("li", "helper");
        if (group) line.append(face(h.principal));
        const goal = el("span", "helper-goal", h.goal || "A task");
        goal.title = h.goal;
        const since = el("span", "helper-since", minutes(now - h.since));
        since.dataset.since = String(h.since);
        line.append(goal, since);
        list.append(line);
      }
      const more = running.length - HELPERS_SHOWN_MAX;
      if (more > 0) list.append(el("li", "helpers-more", `and ${more} more`));
      parts.push(list);
    }
    bar.replaceChildren(...parts);
    if (focused) head.focus();
  }

  // A wrapped bubble shrinks to its longest line, not the width cap.
  function fitUserBubbles(bubbles = [...$("messages").querySelectorAll(".bubble")]) {
    const live = bubbles.filter((b) => b.isConnected);
    if (!live.length) return;
    for (const bubble of live) bubble.style.removeProperty("width");
    const range = document.createRange();
    const widths = live.map((bubble) => {
      range.selectNodeContents(bubble);
      const longest = Math.max(0, ...Array.from(range.getClientRects(), (rect) => rect.width));
      const css = getComputedStyle(bubble);
      const inset = [css.paddingLeft, css.paddingRight, css.borderLeftWidth, css.borderRightWidth].reduce((sum, v) => sum + parseFloat(v), 0);
      return Math.min(bubble.getBoundingClientRect().width, Math.ceil(longest + inset));
    });
    live.forEach((bubble, i) => {
      bubble.style.width = `${widths[i]}px`;
    });
  }
  // A column that changed width fits its bubbles again; one that grew (a
  // picture that loaded, a font) stays at its end while the reader is there.
  let columnWidth = 0;
  new ResizeObserver(([entry]) => {
    if (entry.contentRect.width !== columnWidth) {
      columnWidth = entry.contentRect.width;
      fitUserBubbles();
    }
    if (stuck) toEnd();
    else keepPlace();
  }).observe($("messages"));
  document.fonts?.ready.then(() => fitUserBubbles());

  async function copyText(text, button) {
    try {
      await navigator.clipboard.writeText(text);
    } catch {
      const t = el("textarea");
      t.value = text;
      document.body.append(t);
      t.select();
      document.execCommand("copy");
      t.remove();
    }
    button.replaceChildren(icon("check"));
    button.setAttribute("aria-label", "Copied");
    setTimeout(() => {
      button.replaceChildren(icon("copy"));
      button.setAttribute("aria-label", "Copy");
    }, 1200);
  }

  // ---- scrolling: follow the end while the reader is there. Only the
  // reader scrolling up lets go of it: content that grows (a picture that
  // loads) moves nothing back, so it never does ----
  let stuck = true;
  let lastTop = 0;
  let caughtUp = false;
  let latestSeq = 0;
  let newMessages = 0;
  // The reader's item and where it was, as last scrolled or drawn: an item
  // above it that grows (a picture that loaded) moves it back, as a
  // browser's scroll anchoring would; Safari before 27 has none.
  let held = null;
  function keepPlace() {
    if (!held?.node?.isConnected) return;
    const moved = held.node.getBoundingClientRect().top - held.top;
    if (Math.abs(moved) > 0.5) $("scroll").scrollTop += moved;
  }
  function visibleAnchor() {
    const top = $("scroll").getBoundingClientRect().top;
    const node = [...$("messages").children].find((item) => item.getBoundingClientRect().bottom > top);
    return { node, top: node?.getBoundingClientRect().top };
  }
  // A reader who moves while an older page is in flight chooses a new
  // position. Automatic scroll events from restoring the anchor do not.
  for (const event of ["wheel", "touchmove", "keydown"]) $("scroll").addEventListener(event, () => { history.anchor = null; }, { passive: true });
  // (written only when it changed: a draft's frame writes nothing else)
  function showLatest() {
    const said = newMessages ? `Jump to latest · ${plural(newMessages, "new message")}` : "Jump to latest";
    if ($("latest").hidden !== stuck) $("latest").hidden = stuck;
    if ($("latest").textContent !== said) $("latest").textContent = said;
  }
  const toEnd = () => {
    const s = $("scroll");
    s.scrollTop = s.scrollHeight;
    lastTop = s.scrollTop;
    newMessages = 0;
    showLatest();
  };
  // ---- a card of the shell's above the composer (FIN-1056): one of this
  // chat's agent's, a Vault ask's, drawn on the shell's own page over this
  // frame, so its field is never this page's. The page keeps the room
  // (`#dock`, as tall as the shell says) and says where it is (`dock-at`),
  // to its owner's shell alone (the one that answered `agents`), whenever
  // the composer under it moves. ----
  let dockSaid = "";
  function sayDock() {
    if (!framed || !rosterOrigin) return;
    const r = $("dock").getBoundingClientRect();
    const at = { left: Math.round(r.left), width: Math.round(r.width), bottom: Math.round(innerHeight - r.bottom) };
    const said = JSON.stringify(at);
    if (said === dockSaid) return;
    dockSaid = said;
    window.parent.postMessage({ fragment: KIND.dockAt, ...at }, rosterOrigin);
  }
  // as tall as asked, never more than most of the page: the messages keep
  // room above it (a page shorter than its card shows it over them)
  function keepDock(height) {
    const h = Number.isFinite(height) ? Math.max(0, Math.min(Math.round(height), Math.round(innerHeight * 0.6))) : 0;
    $("dock").style.height = `${h}px`;
  }
  // the reader at the end stays there as the room opens and closes (the
  // messages' box shrinks or grows under them, frame by frame)
  const dockMoved = new ResizeObserver(() => {
    if (stuck) toEnd();
    sayDock();
  });
  dockMoved.observe($("say"));
  dockMoved.observe($("scroll"));
  addEventListener("resize", sayDock);
  $("latest").onclick = async () => {
    if (!history.live && !(await toLatest())) return;
    stuck = true;
    toEnd();
  };
  $("scroll").addEventListener("scroll", () => {
    const s = $("scroll");
    // (the window's bottom is the chat's end only once it reaches it)
    if (history.live && s.scrollHeight - s.scrollTop - s.clientHeight < 160) stuck = true;
    else if (s.scrollTop < lastTop) stuck = false;
    held = stuck ? null : visibleAnchor();
    lastTop = s.scrollTop;
    if (stuck) newMessages = 0;
    showLatest();
  });

  // ---- the composer's edge: a subtle glow that follows the cursor near it ----
  const hoverPointer = matchMedia("(hover: hover) and (pointer: fine)");
  let edgeFrame = 0;
  let edgePointer = null;
  function clearEdgeLight() {
    cancelAnimationFrame(edgeFrame);
    edgeFrame = 0;
    composer.style.setProperty("--edge-light", "0");
  }
  root.addEventListener("pointermove", (event) => {
    if (!hoverPointer.matches || event.pointerType === "touch") return;
    edgePointer = { x: event.clientX, y: event.clientY };
    if (edgeFrame) return;
    edgeFrame = requestAnimationFrame(() => {
      edgeFrame = 0;
      const rect = composer.getBoundingClientRect();
      const x = edgePointer.x - rect.left;
      const y = edgePointer.y - rect.top;
      const radius = parseFloat(getComputedStyle(composer).borderRadius);
      // lit throughout the input; it fades only outside its edge
      const qx = Math.abs(x - rect.width / 2) - rect.width / 2 + radius;
      const qy = Math.abs(y - rect.height / 2) - rect.height / 2 + radius;
      const distance = Math.max(0, Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - radius);
      const proximity = Math.max(0, 1 - distance / 64);
      composer.style.setProperty("--edge-radius", `${Math.max(180, rect.height)}px`);
      composer.style.setProperty("--edge-x", `${x}px`);
      composer.style.setProperty("--edge-y", `${y}px`);
      composer.style.setProperty("--edge-light", String(proximity * proximity));
    });
  });
  root.addEventListener("pointerleave", clearEdgeLight);
  addEventListener("blur", clearEdgeLight);

  // ---- the composer: one line that grows; Enter sends, Shift+Enter adds a
  // line (a phone's return adds one: `touchTyping`) ----
  const canPost = () => !!state.me && atLeast(state.me.role, "viewer");
  // a file is one of the chat's blobs, which editors upload (the chat's people)
  const canAttach = () => canPost() && atLeast(state.me.role, "editor") && state.me.principal.startsWith("npub1");
  let attachments = []; // { file, name, size, type, uploading }
  let sending = false;
  let recording = null; // the voice memo being recorded (`startMemo`)
  // the page's access ended (`fragment.closed`): nothing records after it
  let ended = false;
  function refreshSend() {
    const typed = !!input.value.trim() || attachments.length > 0 || !!recording;
    $("send").disabled = sending || !typed || !canPost() || setupHolds();
    // while their turn runs the circle is Stop, until they type: then it
    // sends (what the agent asked them, or more for it)
    const stops = !!$("stop").dataset.turn && !typed;
    $("stop").hidden = !stops;
    $("send").hidden = stops;
    // words typed while its agent works: Send queues them, Steer tells the
    // running turn at once (its owner's `/steer`); while an agent waits for
    // their answer, what they type is that answer, so no Steer
    const words = input.value.trim();
    const target = commandTarget();
    const steers = !!words && !words.startsWith("/") && !attachments.length && !recording && !!workingOn(target) && menuOf(target).some((c) => c.name === "steer") && !answeringMe();
    $("steer").hidden = !steers;
    $("steer").disabled = sending;
    tellBusy();
  }
  // The message the composer quotes, above what is typed.
  function quote(m) {
    if (!canPost()) return;
    state.replyTo = { seq: m.seq, principal: m.principal, m };
    renderQuoting();
    input.focus();
  }
  function renderQuoting() {
    const q = state.replyTo;
    $("quoting").hidden = !q;
    $("quoting-who").textContent = q ? `Replying to ${whoMessage(q.m).name}` : "";
    $("quoting-text").replaceChildren();
    if (q) quoteText($("quoting-text"), q.m);
    // a quote chosen is kept by no storage: the shell is told
    tellBusy();
  }
  $("unquote").onclick = () => {
    state.replyTo = null;
    renderQuoting();
    input.focus();
  };
  // A way to ask for an app the shell puts here (its Add, its empty
  // desktop's): the person's to change and send, so nothing is sent. It
  // replaces what is typed and any quote (a request of its own), and
  // selects its first `…`, the part to make theirs. Taken only from the
  // frame's parent at the platform's own origin, as the hello names it.
  function compose(event, text, preserve = false) {
    fragment.me().then((hello) => {
      if (event.origin !== hello.platform || !canPost() || input.disabled) return;
      if (!text.trim() || new TextEncoder().encode(text).length > TEXT_MAX_BYTES) return;
      const kept = preserve && input.value.trim() ? input.value.trimEnd() : "";
      if (kept) {
        const joined = `${kept}\n\n${text}`;
        if (new TextEncoder().encode(joined).length <= TEXT_MAX_BYTES) {
          input.value = joined;
        }
      } else {
        state.replyTo = null;
        renderQuoting();
        input.value = text;
      }
      closeMentions();
      closeCommands();
      grow();
      input.focus();
      const val = input.value;
      const slot = val.indexOf("…");
      if (slot >= 0) input.setSelectionRange(slot, slot + 1);
      else input.setSelectionRange(val.length, val.length);
    });
  }
  $("steer").onclick = () => {
    const words = input.value.trim();
    if (words) send(`/steer ${words}`);
  };
  // the field as tall as its lines, measured once Send, Stop and Steer are
  // as the words have them: on a phone they share its row (chat.css)
  function grow() {
    refreshSend();
    fit();
    draftChanged();
  }
  function fit() {
    input.style.height = "auto";
    input.style.height = `${Math.min(Math.max(input.scrollHeight, 27), 220)}px`;
  }
  // on a phone its width moves with the buttons beside it (recording's
  // clock and Discard, Steer as the agent starts and stops), so its lines
  // are measured again whenever its width changes, not only as it is typed in
  let fieldWidth = 0;
  new ResizeObserver(([entry]) => {
    const width = Math.round(entry.contentRect.width);
    if (width === fieldWidth) return;
    fieldWidth = width;
    fit();
  }).observe(input);
  // ---- the composer's draft: kept in this origin's storage as its
  // person's, a moment after each change and as the page goes, and put
  // back as it loads, so words typed survive any reload of the page (the
  // shell's for a new release, a crash, a quit app). Only the person it is
  // signed in as gets theirs back: a draft of anyone else's is let go, and
  // the shell asks for it to go as its person signs out (`forget-draft`).
  // A browser that keeps no storage for this frame keeps no draft. ----
  function saveDraft() {
    clearTimeout(draftTimer);
    const who = state.me?.principal;
    if (!who || draftsForgotten || !canPost()) return;
    try {
      if (input.value.trim()) localStorage.setItem(DRAFT_KEY, JSON.stringify({ who, text: input.value, at: Date.now() }));
      else localStorage.removeItem(DRAFT_KEY);
    } catch {}
  }
  function draftChanged() {
    clearTimeout(draftTimer);
    draftTimer = setTimeout(saveDraft, DRAFT_SAVE_MS);
  }
  addEventListener("pagehide", saveDraft);
  document.addEventListener("visibilitychange", () => { if (document.hidden) saveDraft(); });
  // as the page knows its person: their draft back in an empty composer
  function restoreDraft(who) {
    let kept = null;
    try {
      kept = JSON.parse(localStorage.getItem(DRAFT_KEY));
    } catch {}
    if (!kept) return;
    if (kept.who !== who || typeof kept.text !== "string" || kept.text.length > TEXT_MAX_BYTES) {
      try {
        localStorage.removeItem(DRAFT_KEY);
      } catch {}
      return;
    }
    if (canPost() && !input.value.trim()) input.value = kept.text;
  }
  // its person signing out, or in with another account (the shell asks):
  // the draft goes, and nothing more is kept from this page
  function forgetDraft(event) {
    draftsForgotten = true;
    clearTimeout(draftTimer);
    try {
      localStorage.removeItem(DRAFT_KEY);
    } catch {}
    window.parent.postMessage({ fragment: KIND.draftForgotten }, event.origin);
  }
  // ---- what this page holds that no storage keeps: files chosen, a voice
  // memo, a message on its way, one that failed (its Retry, and a retry
  // under way: newer words may be in the composer), a quote chosen, a
  // card's answer typed and not sent, or on its way. The shell that frames
  // it is told in its hello (`agents?`) and as it changes (`{fragment:
  // KIND.busy, busy}`), and reloads it for a new release only while it is
  // not, and stops a reload under way if it becomes so. ----
  function holding() {
    const answerTyped = [...state.typed].some(([card, text]) => text.trim() && !state.answering.has(card));
    return attachments.length > 0 || !!recording || sending || state.sending.size > 0 || state.failed.size > 0 || !!state.replyTo || answersOnTheirWay > 0 || answerTyped;
  }
  function tellBusy() {
    const busy = holding();
    if (!framed || !state.me || busy === busyTold) return;
    busyTold = busy;
    window.parent.postMessage({ fragment: KIND.busy, busy }, state.me.platform);
  }
  function renderAttachments() {
    const list = $("attachments");
    list.hidden = !attachments.length;
    list.replaceChildren(
      ...attachments.map((a) => {
        const chip = el("div", `attachment-chip${a.uploading ? " uploading" : ""}`);
        chip.replaceChildren(icon(a.uploading ? "loader" : "file"));
        chip.append(el("span", "attachment-name", a.name), el("span", "attachment-size", size(a.size)));
        if (!a.uploading) {
          const remove = el("button", "icon-button attachment-remove");
          remove.type = "button";
          remove.setAttribute("aria-label", `Remove ${a.name}`);
          remove.replaceChildren(icon("x"));
          remove.onclick = () => {
            attachments = attachments.filter((x) => x !== a);
            renderAttachments();
            grow();
          };
          chip.append(remove);
        }
        return chip;
      }),
    );
  }
  // the platform's word now (limits.js): a deploy may change it while the
  // page is open, and `send` checks the files again
  function addFiles(files) {
    if (!canAttach()) return;
    const limits = fragment.limits();
    for (const file of files) {
      const why = refusal(limits, [file], attachments.length);
      if (why) {
        problem(why);
        if (attachments.length >= limits.filesPerMessage) break;
        continue;
      }
      attachments.push({ file, name: file.name || "a file", size: file.size, type: file.type, uploading: false });
    }
    renderAttachments();
    grow();
  }
  $("attach").onclick = () => $("attachment-picker").click();
  $("attachment-picker").onchange = (event) => {
    addFiles([...event.target.files]);
    event.target.value = "";
    input.focus();
  };
  input.addEventListener("paste", (e) => {
    const files = [...(e.clipboardData?.files ?? [])];
    if (files.length && canAttach()) {
      e.preventDefault();
      addFiles(files);
    }
  });
  composer.addEventListener("dragover", (e) => {
    if (canAttach() && e.dataTransfer?.types.includes("Files")) e.preventDefault();
  });
  composer.addEventListener("drop", (e) => {
    if (!canAttach() || !e.dataTransfer?.files.length) return;
    e.preventDefault();
    addFiles([...e.dataTransfer.files]);
  });

  // ---- a voice memo: the mic records (MediaRecorder) until it is pressed
  // again (or Send, or MEMO_MAX_MS), then the clip is sent as the message's
  // audio file, with whatever was typed; the x lets it go. A chat's files
  // are its editors' (`canAttach`), so only they record. The platform does
  // nothing with the audio: an agent's runtime hears it ----
  const recordable = () => typeof MediaRecorder !== "undefined" && !!navigator.mediaDevices?.getUserMedia;
  // the mic's face changes only with the state, so a press is never lost
  // to its button being drawn again; the clock ticks on its own
  function renderRecording() {
    const on = !!recording;
    const mic = $("record");
    if (mic.classList.contains("on") !== on) {
      mic.classList.toggle("on", on);
      mic.replaceChildren(icon(on ? "stop" : "mic"));
      const label = on ? "Stop and send the voice memo" : "Record a voice memo";
      mic.setAttribute("aria-label", label);
      if (mic.hasAttribute("title")) mic.title = label;
      else mic.dataset.actionTitle = label;
      mic.setAttribute("aria-pressed", String(on));
      $("discard").hidden = !on;
      $("recording").hidden = !on;
    }
    tickRecording();
    refreshSend();
  }
  function tickRecording() {
    if (recording) $("recording-time").textContent = clock(Date.now() - recording.startedAt);
  }
  async function startMemo() {
    if (ended || recording || !canAttach() || !recordable()) return;
    const full = refusal(fragment.limits(), [{ size: 0 }], attachments.length);
    if (full) return problem(full);
    const memo = { recorder: null, stream: null, chunks: [], bytes: 0, startedAt: Date.now(), timer: 0, tick: 0, stopped: false, discard: false, failed: null, tooLarge: null };
    // held while the browser asks for the microphone, so a second press waits
    recording = memo;
    renderRecording();
    try {
      memo.stream = await navigator.mediaDevices.getUserMedia({ audio: true });
      const type = MEMO_TYPES.find((t) => MediaRecorder.isTypeSupported(t));
      memo.recorder = new MediaRecorder(memo.stream, { ...(type ? { mimeType: type } : {}), audioBitsPerSecond: MEMO_BITS_PER_S });
    } catch (err) {
      memo.stream?.getTracks().forEach((t) => t.stop());
      recording = null;
      renderRecording();
      if (ended) return;
      return err?.name === "NotAllowedError" ? showMicCard() : problem(`Could not record: ${err?.message ?? err}`);
    }
    // pressed again while the browser asked: nothing was recorded to send
    if (memo.stopped) {
      memo.discard = true;
      return finishMemo(memo);
    }
    memo.recorder.ondataavailable = (e) => {
      if (!e.data?.size) return;
      memo.chunks.push(e.data);
      memo.bytes += e.data.size;
      const limits = fragment.limits();
      if (limits && memo.bytes > limits.uploadMaxBytes && memo.recorder.state !== "inactive") {
        memo.tooLarge = limits;
        memo.recorder.stop();
      }
    };
    memo.recorder.onerror = (e) => {
      memo.failed = e.error?.message ?? "the recorder failed";
      if (memo.recorder.state !== "inactive") memo.recorder.stop();
    };
    memo.recorder.onstop = () => finishMemo(memo);
    memo.startedAt = Date.now();
    // a piece a second, so its size is known as it grows
    memo.recorder.start(1000);
    memo.timer = setTimeout(() => stopMemo(false), MEMO_MAX_MS);
    memo.tick = setInterval(tickRecording, 500);
    renderRecording();
  }
  function stopMemo(discard) {
    const memo = recording;
    if (!memo) return;
    memo.stopped = true;
    memo.discard ||= discard;
    // still asking for the microphone: it ends once the browser answers
    if (!memo.recorder) return;
    if (memo.recorder.state !== "inactive") memo.recorder.stop();
    else finishMemo(memo);
  }
  function finishMemo(memo) {
    clearTimeout(memo.timer);
    clearInterval(memo.tick);
    memo.stream?.getTracks().forEach((t) => t.stop());
    if (recording !== memo) return;
    recording = null;
    renderRecording();
    if (memo.discard) return;
    if (memo.failed) return problem(`Your voice memo was not kept: ${memo.failed}`);
    if (memo.tooLarge) return problem(`That voice memo is ${over(memo.tooLarge)}.`);
    const type = essence(memo.recorder?.mimeType || memo.chunks[0]?.type);
    if (!memo.bytes || !SHOWN_AUDIO.test(type)) return problem("Nothing was recorded.");
    const file = new File(memo.chunks, `voice-memo.${MEMO_EXT[type]}`, { type });
    attachments.push({ file, name: file.name, size: file.size, type, uploading: false });
    renderAttachments();
    send(input.value);
  }
  // The microphone is the shell's to lend (FIN-615 PR 11): framed by it, a
  // voice memo asks it first, from its press (`microphone?`). The shell asks
  // its person once, for every chat, and makes this frame again, lent it (a
  // frame made after their yes is lent from the first); then comes the
  // browser's own prompt. One the browser refused says where it is allowed
  // again (the page can do nothing more: Okay closes it).
  const MIC_ASK_MS = 120_000;
  const MIC_DENIED = ["Your browser needs microphone permissions", "Turn on the microphone in your browser's settings.", "Okay"];
  async function micPermission() {
    try { return (await navigator.permissions.query({ name: "microphone" })).state; } catch { return null; }
  }
  function showMicCard() {
    const [title, text, go] = MIC_DENIED;
    const card = $("mic-card");
    $("mic-card-title").textContent = title;
    $("mic-card-text").textContent = text;
    $("mic-card-go").textContent = go;
    $("banner").hidden = true;
    card.hidden = false;
    $("mic-card-go").focus();
  }
  const hideMicCard = () => { $("mic-card").hidden = true; };
  $("mic-card-close").onclick = () => {
    hideMicCard();
    input.focus();
  };
  $("mic-card-go").onclick = () => $("mic-card-close").onclick();
  $("record").onclick = async () => {
    if (recording) return stopMemo(false);
    if (!canAttach() || !recordable()) return;
    if (framed && state.me) {
      // asked in this click's own turn: the shell reads the click
      const lent = await askShell({ fragment: KIND.micAsk }, MIC_ASK_MS);
      // not lent (Not now, or no shell), or this frame is being made again, lent it
      if (ended || lent?.ok !== true || lent.reload === true) return;
    }
    const mic = await micPermission();
    // its access ended while the browser was asked
    if (ended) return;
    if (mic === "denied") return showMicCard();
    startMemo();
  };
  $("discard").onclick = () => {
    stopMemo(true);
    input.focus();
  };

  // @mentions: the agents whose name the word before the caret starts, the
  // chat's first, then the owner's others (a message adds them first)
  let picking = null; // { start, end, matches, index }
  function closeMentions() {
    picking = null;
    $("mentions").hidden = true;
  }
  function updateMentions() {
    const caret = input.selectionStart;
    if (caret !== input.selectionEnd) return closeMentions();
    const typed = input.value.slice(0, caret).match(/(?<![A-Za-z0-9_])@([A-Za-z0-9_-]*)$/);
    if (!typed) return closeMentions();
    const partial = typed[1].toLowerCase();
    const matches = mentionable().filter((a) => handleOf(a)?.startsWith(partial));
    if (!matches.length) return closeMentions();
    picking = { start: caret - typed[1].length - 1, end: caret, matches, index: Math.min(picking?.index ?? 0, matches.length - 1) };
    const here = chatAgents();
    $("mentions").hidden = false;
    $("mentions").replaceChildren(
      ...matches.map((a, i) => {
        const b = el("button");
        b.type = "button";
        b.setAttribute("role", "option");
        b.setAttribute("aria-selected", String(i === picking.index));
        b.dataset.agent = a;
        b.append(face(a, who(a)), who(a).name);
        // someone else's agent shows under its person, in with them
        // (docs/cloudflare-v1.md, decision 64): "theirs", by their name
        const whose = state.members.find((m) => m.principal === a)?.owner;
        if (whose && whose !== state.me?.principal) b.append(el("span", "mention-note", `${who(whose).name}'s agent`));
        if (!here.includes(a)) {
          b.classList.add("outside");
          b.append(el("span", "mention-note", "adds them to this chat"));
        }
        // before the textarea's blur
        b.onpointerdown = (e) => e.preventDefault();
        b.onclick = () => pick(a);
        return b;
      }),
    );
  }
  function pick(agent) {
    if (!picking) return;
    input.setRangeText(`@${handleOf(agent)} `, picking.start, picking.end, "end");
    closeMentions();
    grow();
    input.focus();
  }
  /// The agents a message's @mentions name: its `to` (once each is in the
  /// chat: `send` adds the owner's others first).
  function addressed(text) {
    const words = mentions(text);
    return mentionable().filter((a) => words.includes(handleOf(a)));
  }

  // `/` at the start: the commands the target agent's runtime takes from
  // its owner (its menu), whose names start with what is typed; picking one
  // writes it, and Enter on one typed whole that takes no words sends it
  let choosing = null; // { typed, matches, index }
  function closeCommands() {
    choosing = null;
    $("commands").hidden = true;
  }
  function updateCommands() {
    const caret = input.selectionStart;
    const typed = caret === input.selectionEnd ? input.value.slice(0, caret).match(/^\/([a-z0-9_-]*)$/) : null;
    const matches = typed ? menuOf(commandTarget()).filter((c) => c.name.startsWith(typed[1])) : [];
    if (!matches.length) return closeCommands();
    const was = choosing?.matches[choosing.index]?.name;
    const index = Math.max(0, matches.findIndex((c) => c.name === was));
    choosing = { typed: typed[1], matches, index };
    $("commands").hidden = false;
    $("commands").replaceChildren(
      ...matches.map((c, i) => {
        const b = el("button");
        b.type = "button";
        b.setAttribute("role", "option");
        b.setAttribute("aria-selected", String(i === index));
        b.dataset.command = c.name;
        const what = el("span", "command-about");
        what.append(el("span", "command-description", c.description));
        if (c.args) what.append(el("span", "command-args", c.args));
        b.append(el("code", "command-name", `/${c.name}`), what);
        // before the textarea's blur
        b.onpointerdown = (e) => e.preventDefault();
        b.onclick = () => choose(c);
        return b;
      }),
    );
  }
  function choose(c) {
    const rest = input.value.slice(input.selectionEnd).replace(/^\S*/, "").trimStart();
    input.value = `/${c.name}${c.args || rest ? " " : ""}${rest}`;
    input.setSelectionRange(input.value.length, input.value.length);
    closeCommands();
    grow();
    input.focus();
  }

  // ---- the owner's other agents: the shell that frames the chat hands
  // them over when its person owns it (a guest's shell, or no shell, hands
  // none, and `@` lists the chat's own), and adds one on asking ----
  const adding = new Map(); // nonce -> { resolve, reject, timer }
  function addAgent(identity) {
    return new Promise((resolve, reject) => {
      if (!framed || !rosterOrigin) return reject(new Error("only the shell adds an agent to a chat"));
      const nonce = crypto.randomUUID();
      const timer = setTimeout(() => {
        adding.delete(nonce);
        reject(new Error("the shell did not answer"));
      }, ADD_WAIT_MS);
      adding.set(nonce, { resolve, reject, timer });
      window.parent.postMessage({ fragment: KIND.addAgent, identity, nonce }, rosterOrigin);
    });
  }
  function fromShell(event) {
    const d = event.data;
    // the room the shell's card keeps above the composer (`dock`)
    if (d?.fragment === KIND.dock && event.origin === rosterOrigin) {
      keepDock(d.height);
      return;
    }
    // what came of an answer this page handed its agent's computer
    if (d?.fragment === KIND.computerAnswered && typeof d.nonce === "string" && event.origin === rosterOrigin) {
      const card = state.toComputer.get(d.nonce);
      state.toComputer.delete(d.nonce);
      if (card) state.handed.set(card, d.ok === true ? "Sent to your computer." : typeof d.error === "string" && d.error ? d.error.slice(0, 300) : "Your computer did not take it: try again.");
      schedule();
      return;
    }
    if (d?.fragment === KIND.agents && Array.isArray(d.agents)) {
      rosterOrigin = event.origin;
      sayDock();
      const was = new Map(state.roster.map((a) => [a.identity, a.phase]));
      state.roster = d.agents
        .filter((a) => a && typeof a.identity === "string" && a.identity.startsWith("npub1") && typeof a.name === "string" && HANDLE.test(a.name))
        .slice(0, ROSTER_MAX)
        .map((a) => ({ identity: a.identity, name: a.name, title: typeof a.title === "string" && a.title ? a.title : capital(a.name), picture: typeof a.picture === "string" && /^https?:\/\//.test(a.picture) ? a.picture : null, phase: ["asleep", "starting", "awake", "sleeping", "wont_wake"].includes(a.phase) ? a.phase : null }));
      // its computer came up: a message waiting on it is late only PENDING_MS from now
      if (state.roster.some((a) => a.phase === "awake" && was.get(a.identity) && was.get(a.identity) !== "awake")) {
        state.readyAt = Date.now();
        if (state.pending) setTimeout(schedule, PENDING_MS + 50);
      }
      if (d.setup && typeof d.setup === "object" && Array.isArray(d.setup.steps)) {
        setup = {
          steps: d.setup.steps
            .filter((s) => s && typeof s.text === "string" && SETUP_STEP.includes(s.state))
            .slice(0, SETUP_STEPS_MAX)
            .map((s) => ({ text: s.text.slice(0, 120), state: s.state })),
          error: typeof d.setup.error === "string" ? d.setup.error.slice(0, 1000) : null,
        };
        // a step done may be its joining: the members say whether it is in
        if (setupHolds()) readMembers();
      } else setup = null;
      schedule();
      if (picking) updateMentions();
    } else if ([KIND.alerts, KIND.confirmed, KIND.micAnswer].includes(d?.fragment) && event.origin === state.me?.platform) {
      if (typeof d.nonce !== "string") return;
      const waiting = askingShell.get(d.nonce);
      if (!waiting) return;
      askingShell.delete(d.nonce);
      waiting(d);
    } else if (d?.fragment === KIND.agentAdded && typeof d.nonce === "string" && event.origin === rosterOrigin) {
      const waiting = adding.get(d.nonce);
      if (!waiting) return;
      adding.delete(d.nonce);
      clearTimeout(waiting.timer);
      if (d.ok === true) waiting.resolve();
      else waiting.reject(new Error(typeof d.error === "string" ? d.error : "it was not added"));
    }
  }

  // this page's typing, to everyone here: on while there is text and a key
  // came lately, off after a send or TYPING_MS of quiet
  // with whether the chat is on screen (`looking`), which keeps the
  // chat's code from pushing its replies to this page's person (app.mjs)
  // A hidden frame shares its tab's visibility. It can load before the
  // shell has the chat's row. Only a displayed chat is being read, and
  // only then can the shell answer its roster and notification requests.
  let displayed = !framed;
  const onScreen = () => displayed && document.visibilityState === "visible";
  const shared = { typing: false, looking: onScreen() };
  let typingTimer = 0;
  function setTyping(on) {
    clearTimeout(typingTimer);
    if (on) typingTimer = setTimeout(() => setTyping(false), TYPING_MS);
    if (on === shared.typing) return;
    shared.typing = on;
    fragment.presence.set({ ...shared });
  }
  function looking() {
    if (onScreen() === shared.looking) return;
    shared.looking = onScreen();
    fragment.presence.set({ ...shared });
  }
  document.addEventListener("visibilitychange", looking);
  const shown = new Promise((resolve) => {
    if (!framed) return resolve();
    new IntersectionObserver((entries) => {
      displayed = entries.at(-1).isIntersecting;
      looking();
      if (displayed) resolve();
    }).observe(document.documentElement);
  });
  input.addEventListener("input", () => {
    grow();
    setTyping(!!input.value.trim());
    updateMentions();
    updateCommands();
  });
  input.addEventListener("click", () => {
    updateMentions();
    updateCommands();
  });
  input.addEventListener("blur", () => {
    closeMentions();
    closeCommands();
  });
  input.addEventListener("keyup", (e) => {
    if (["ArrowLeft", "ArrowRight", "Home", "End"].includes(e.key)) {
      updateMentions();
      updateCommands();
    }
  });
  input.addEventListener("keydown", (e) => {
    if (choosing) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        const n = choosing.matches.length;
        choosing.index = (choosing.index + (e.key === "ArrowDown" ? 1 : n - 1)) % n;
        const name = choosing.matches[choosing.index].name;
        for (const b of $("commands").children) b.setAttribute("aria-selected", String(b.dataset.command === name));
        return;
      }
      const c = choosing.matches[choosing.index];
      // typed whole, and it takes no words: Enter sends it
      const whole = e.key === "Enter" && !e.shiftKey && c.name === choosing.typed && !c.args;
      if (((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") && !whole) {
        e.preventDefault();
        return choose(c);
      }
      if (e.key === "Escape") return closeCommands();
      if (whole) closeCommands();
    }
    if (picking) {
      if (e.key === "ArrowDown" || e.key === "ArrowUp") {
        e.preventDefault();
        picking.index = (picking.index + (e.key === "ArrowDown" ? 1 : picking.matches.length - 1)) % picking.matches.length;
        return updateMentions();
      }
      if ((e.key === "Enter" && !e.shiftKey) || e.key === "Tab") {
        e.preventDefault();
        return pick(picking.matches[picking.index]);
      }
      if (e.key === "Escape") return closeMentions();
    }
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing && (!touchTyping.matches || e.metaKey || e.ctrlKey)) {
      e.preventDefault();
      composer.requestSubmit();
    }
  });
  // A phone's keyboard writes lines (Paul, 2026-10-14: "can we get 'enter'
  // on the mobile keyboard to be newline?"): on a touch screen with no
  // finer pointer beside it (no mouse or trackpad, so most likely no
  // keyboard either) return is a newline, so labelled, and the send button
  // sends (or ⌘ or Ctrl+Enter, from a keyboard after all). Anywhere else
  // Enter sends and Shift+Enter is a newline.
  const touchTyping = matchMedia("(pointer: coarse) and (not (any-pointer: fine))");
  const fitReturn = () => { input.enterKeyHint = touchTyping.matches ? "enter" : "send"; };
  touchTyping.addEventListener("change", fitReturn);
  fitReturn();
  composer.addEventListener("submit", (e) => {
    e.preventDefault();
    // a memo being recorded goes with the message: it stops, then sends
    if (recording) return stopMemo(false);
    send(input.value);
  });
  // Send, Steer and Stop leave the focus where it was, as Enter does. A
  // press that took it would leave nothing focused while the message posts
  // (the button disabled or hidden under it), so words dictated then (a
  // tool such as Wispr Flow pastes into the focused field) or typed went
  // nowhere (FIN-1251). Tab still reaches them.
  for (const id of ["send", "steer", "stop"]) $(id).addEventListener("mousedown", (e) => e.preventDefault());

  function problem(text) {
    $("banner-text").textContent = text;
    $("banner").hidden = false;
  }
  $("banner-dismiss").onclick = () => {
    $("banner").hidden = true;
  };

  // A message, its files uploaded first. Its id is its own: a send that
  // failed and is sent again unchanged is the same record (docs/api.md).
  let unsent = null; // { id, body }
  async function send(text) {
    if (sending || !canPost() || setupHolds()) return;
    if (!text.trim() && !attachments.length) return;
    // said away from the end (the window up the chat, or the reader up within
    // it): the window goes to the end first, where the message shows. Its
    // words stay in the composer until it is there, so a read that fails
    // keeps them (and whatever was typed meanwhile, sent with them after).
    if (!history.live || !stuck) {
      const fromComposer = text === input.value;
      sending = true;
      let there = true;
      try {
        if (!history.live) there = await toLatest();
      } finally {
        sending = false;
      }
      if (!there) return problem("Your message was not sent: the latest messages could not be shown.");
      stuck = true;
      toEnd();
      if (fromComposer) text = input.value;
      if (!text.trim() && !attachments.length) return;
    }
    text = cutBytes(text.trim(), TEXT_MAX_BYTES);
    const files = attachments.slice();
    if (!text && !files.length) return;
    // a command of the agent's menu, typed whole by its owner (a file goes
    // with a message alone)
    const command = files.length ? null : typedCommand(text);
    sending = true;
    const typed = input.value;
    const source = input.getBoundingClientRect();
    const sendOrigin = { y: source.top + Math.min(source.height, 48) / 2, at: performance.now() };
    input.value = "";
    grow();
    setTyping(false);
    closeMentions();
    closeCommands();
    for (const f of files) f.uploading = true;
    renderAttachments();
    try {
      if (command) {
        const body = { kind: "command", command: command.name, ...(command.args ? { args: command.args } : {}), to: [command.target] };
        const id = unsent && JSON.stringify(unsent.body) === JSON.stringify(body) ? unsent.id : crypto.randomUUID();
        unsent = { id, body };
        if (!sendReducedMotion.matches) outgoingOrigins.set(id, sendOrigin);
        await fragment.post("chat", body, { id });
        unsent = null;
        $("banner").hidden = true;
        tellSaid();
        return;
      }
      // its files against the platform's word now, which a deploy may have
      // changed since they were taken: refused, the message stays to send
      const why = refusal(fragment.limits(), files);
      if (why) throw new Error(why);
      const to = addressed(text);
      // an agent of the owner's not in the chat yet is added first, so its
      // bridge follows the chat and takes the message (bounded: the roster)
      const outside = to.filter((a) => !chatAgents().includes(a));
      for (const a of outside) {
        try {
          await addAgent(a);
        } catch (err) {
          const why = err.message === "declined" ? "you did not add them" : err.message;
          throw new Error(`${who(a).name} was not added to this chat (${why})`);
        }
      }
      if (outside.length) await readMembers();
      const named = [];
      // bounded: at most the platform's filesPerMessage (just checked)
      for (const f of files) named.push(await fragment.blob(f.file, { name: f.name }));
      const replyTo = state.replyTo?.seq ?? null;
      const body = { text, ...(to.length ? { to } : {}), ...(named.length ? { attachments: named } : {}), ...(replyTo ? { reply_to: replyTo } : {}) };
      const id = unsent && JSON.stringify(unsent.body) === JSON.stringify(body) ? unsent.id : crypto.randomUUID();
      unsent = { id, body };
      if (!sendReducedMotion.matches) outgoingOrigins.set(id, sendOrigin);
      const record = await fragment.post("chat", body, { id });
      unsent = null;
      attachments = attachments.filter((a) => !files.includes(a));
      renderAttachments();
      if (state.replyTo?.seq === replyTo) state.replyTo = null;
      renderQuoting();
      $("banner").hidden = true;
      expectTurn(record, to, text);
      tellSaid();
    } catch (err) {
      if (!input.value) input.value = typed;
      for (const f of files) f.uploading = false;
      renderAttachments();
      problem(`Your ${command ? "command" : "message"} was not sent: ${err.message}`);
    } finally {
      sending = false;
      grow();
      input.focus();
    }
  }

  // The shell that frames this page is told the person sent a message here
  // (`{fragment: KIND.said}`): a chat they archived comes back to their
  // sidebar (frame-messages.js, `said`).
  function tellSaid() {
    if (framed && state.me) window.parent.postMessage({ fragment: KIND.said }, state.me.platform);
  }

  // Someone signed in, in a chat with an agent: a turn starts on it soon
  // (the one it names, else the lead), unless that agent is busy.
  function expectTurn(record, to, text, since = Date.now()) {
    if (!record || !state.me?.principal.startsWith("npub1")) return;
    const target = to[0] ?? chatAgents().find((a) => mentions(text).includes(handleOf(a))) ?? lead();
    if (!target) return;
    const turns = [...state.turns.values()];
    if (turns.some((t) => t.cause?.channel === "chat" && t.cause?.seq === record.seq)) return;
    if (turns.some((t) => t.agent === target && running(t))) return;
    const n = state.chat.find((m) => m.seq === record.seq)?.n ?? Number.MAX_SAFE_INTEGER;
    state.pending = { seq: record.seq, at: record.at, n, target, since };
    schedule();
    setTimeout(schedule, Math.max(0, since + PENDING_MS - Date.now()) + 50);
  }

  // Arriving at a chat whose newest message is this person's own, said
  // under PENDING_MS ago and answered by no one yet (one the launcher sent,
  // or a reload just after a send): its agent's waiting line shows at once,
  // as it would have on the page that sent it. Once, when the history, who
  // this page is, and the chat's agents are all known (and, opened by the
  // launcher, its message is here).
  let arrived = false;
  function arrive() {
    if (arrived || !caughtUp || !state.me || !lead() || (sent && !state.chat.length)) return;
    arrived = true;
    const last = state.chat.reduce((newest, m) => (!newest || m.seq > newest.seq ? m : newest), null);
    if (!last || last.command || last.principal !== state.me.principal || Date.now() - last.at >= PENDING_MS) return;
    expectTurn(last, last.to, last.text, last.at);
  }

  // Answering a card: one record, its id the card's, so a second tap is the same.
  // An option answered in words carries them (`text`).
  // An answer to turn `t`'s card `prompt`, naming the card's agent and turn
  // (its bridge takes no answer naming another). Its id is the card's own,
  // a second tap the same record: a hash, as an npub, a turn and a prompt
  // together pass a post id's 128 characters.
  async function answer(t, prompt, option, text) {
    const card = cardKey(t.key, prompt);
    state.answering.set(card, option);
    schedule();
    answersOnTheirWay++;
    tellBusy();
    try {
      const digest = new Uint8Array(await crypto.subtle.digest("SHA-256", new TextEncoder().encode(card)));
      const id = `pr:${[...digest.slice(0, 16)].map((b) => b.toString(16).padStart(2, "0")).join("")}`;
      const answers = { channel: "work", seq: t.prompts.get(prompt).n };
      await fragment.post("chat", { kind: "prompt_response", prompt, option, agent: t.agent, turn: t.id, answers, ...(text ? { text } : {}) }, { id });
    } catch (err) {
      // 409: another option was sent first, from another page: the card says which once closed
      if (err.status !== 409) {
        state.answering.delete(card);
        problem(`Your answer was not sent: ${err.message}`);
      }
      schedule();
    } finally {
      answersOnTheirWay--;
      tellBusy();
    }
  }

  $("stop").onclick = async () => {
    const turn = $("stop").dataset.turn;
    if (!turn) return;
    state.stopping.add(turn);
    render();
    try {
      await fragment.post("chat", { kind: "stop", turn }, { id: `stop:${turn}` });
    } catch (err) {
      state.stopping.delete(turn);
      render();
      problem(`Could not stop it: ${err.message}`);
    }
  };

  // ---- "Notify me": this browser subscribes for its person, from a click
  // only, and the chat's code pushes an agent's reply to its people while
  // they are away (app.mjs). In a tab of its own the page subscribes
  // (`fragment.push.register(<their identity>)`). A browser lets no
  // cross-origin frame ask for notifications, so framed by the shell, the
  // shell asks on the platform's origin and holds the subscription
  // (docs/api.md, The shell, "A chat's alerts are the shell's"): the page
  // hands it this fragment's key, and stores what it subscribed as its
  // person, as `register` does. Framed by a page that does not answer, it
  // says so, and opens the chat in a tab ----
  const pushable = () => "serviceWorker" in navigator && typeof PushManager !== "undefined" && typeof Notification !== "undefined";
  const canNotify = () => pushable() && canPost() && state.me.principal.startsWith("npub1");
  const NOTIFY = {
    off: ["bell", "Notify me of replies while I'm away"],
    working: ["loader", "Turning notifications on…"],
    on: ["bell-ring", "Notifications are on: click to turn them off"],
    denied: ["bell-off", "Notifications are blocked for this chat in your browser's settings"],
    framed: ["bell", "Open this chat in its own tab to turn on notifications"],
    failed: ["bell", "Notifications could not be turned on: click to try again"],
  };
  let notifying = "off";
  // the shell around this page holds its alerts (it answered `alerts?`)
  let shellAlerts = false;
  const askingShell = new Map(); // nonce -> its answer's resolve
  function askShell(ask, ms) {
    return new Promise((resolve) => {
      const nonce = crypto.randomUUID();
      const timer = setTimeout(() => {
        askingShell.delete(nonce);
        resolve(null);
      }, ms);
      askingShell.set(nonce, (answer) => {
        clearTimeout(timer);
        resolve(answer);
      });
      window.parent.postMessage({ ...ask, nonce }, state.me.platform);
    });
  }
  async function pushPost(path, body) {
    try {
      const r = await fetch(path, { method: "POST", headers: { "content-type": "application/json" }, body: JSON.stringify(body), credentials: "same-origin" });
      const j = await r.json().catch(() => ({}));
      return r.ok ? j : { ok: false, reason: "server", error: j.message || `http ${r.status}` };
    } catch (err) {
      return { ok: false, reason: "error", error: err.message };
    }
  }
  // the shell's answer that is no subscription, as `register` says it
  const unsubscribed = (a) =>
    a?.state === "denied" ? { ok: false, reason: "denied" } : a?.state === "off" ? { ok: false, reason: "dismissed" } : { ok: false, reason: "error", error: a?.error ?? "the page around this chat did not answer" };
  async function alertsOn() {
    const { key } = await fetch("./__push-key", { credentials: "same-origin" }).then((r) => r.json()).catch(() => ({}));
    if (typeof key !== "string" || !key) return { ok: false, reason: "error", error: "this chat has no key to push with" };
    const a = await askShell({ fragment: KIND.alerts, on: true, key }, ALERTS_ASK_MS);
    if (a?.state !== "on" || !a.subscription) return unsubscribed(a);
    const stored = await pushPost("./__push-sub", { who: state.me.principal, ...a.subscription });
    // not stored here: the shell lets it go
    if (stored.ok === false) await askShell({ fragment: KIND.alerts, on: false }, ALERTS_ASK_MS);
    return stored;
  }
  async function alertsOff() {
    const a = await askShell({ fragment: KIND.alerts, on: false }, ALERTS_ASK_MS);
    if (a?.state !== "off") return unsubscribed(a);
    return a.endpoint ? pushPost("./__push-unsub", { endpoint: a.endpoint }) : { ok: true, removed: 0 };
  }
  function setNotify(to) {
    notifying = to;
    const b = $("notify");
    const [glyph, title] = NOTIFY[to];
    b.replaceChildren(icon(glyph, to === "working" ? "spin" : ""));
    b.title = title;
    b.setAttribute("aria-label", title);
    b.classList.toggle("on", to === "on");
    b.dataset.state = to;
    b.disabled = to === "working" || to === "denied";
  }
  // what this browser holds already, asked without asking anything of the person
  async function readNotify() {
    $("notify").hidden = !canNotify();
    if (!canNotify()) return;
    if (framed) {
      // shown once it is known whose it is (a press before would ask the frame)
      $("notify").hidden = true;
      const a = await askShell({ fragment: KIND.alertsAsk }, ALERTS_READ_MS);
      shellAlerts = !!a;
      if (a?.state === "unsupported") return;
      $("notify").hidden = false;
      if (!a) return setNotify("framed");
      return setNotify(["on", "denied"].includes(a.state) ? a.state : "off");
    }
    if (Notification.permission === "denied") return setNotify("denied");
    try {
      const registration = await navigator.serviceWorker.getRegistration(location.href);
      const subscribed = Notification.permission === "granted" && !!(await registration?.pushManager.getSubscription());
      setNotify(subscribed ? "on" : "off");
    } catch {
      setNotify("off");
    }
  }
  $("notify").onclick = async () => {
    if (notifying === "framed") return void window.open(location.href, "_blank", "noopener");
    if (notifying === "working" || !canNotify()) return;
    const was = notifying;
    setNotify("working");
    const answer = shellAlerts ? await (was === "on" ? alertsOff() : alertsOn()) : was === "on" ? await fragment.push.unregister() : await fragment.push.register(state.me.principal);
    if (answer.ok !== false) return setNotify(was === "on" ? "off" : "on");
    if (answer.reason === "denied") return setNotify(framed && !shellAlerts ? "framed" : "denied");
    // the browser's question closed unanswered: nothing changed
    if (answer.reason === "dismissed") return setNotify(was);
    setNotify(was === "on" ? "on" : "failed");
    problem(`Notifications were not turned ${was === "on" ? "off" : "on"}: ${answer.error ?? answer.reason}`);
  };

  // The shell that frames the chat may say light or dark, hand over its
  // person's agents, answer an add, and put a prompt in the composer. Only
  // its frame listens, and only to its parent.
  addEventListener("message", (event) => {
    if (!framed || event.source !== window.parent) return;
    const d = event.data;
    if (d && d.fragment === KIND.theme && (d.mode === "light" || d.mode === "dark")) {
      document.documentElement.dataset.theme = d.mode;
      if (typeof d.mobile === "boolean") document.documentElement.dataset.mobile = String(d.mobile);
    }
    else if (d && d.fragment === KIND.compose && typeof d.text === "string") compose(event, d.text, !!d.preserve);
    else if (d && d.fragment === KIND.forgetDraft) forgetDraft(event);
    else fromShell(event);
  });
  // asks once: a shell that is its owner's answers (and again on a change).
  // The shell takes it as a new page's hello (session-refresh.js `greet`),
  // and it comes as the page is first shown, which can be after the page
  // holds something (a file chosen as the chat opened, before its first
  // frame was drawn): it says that too, `busy`, and tells it again after,
  // as a shell of an older release forgets what a hello holds
  // (docs/technical-debt-ledger.md, "A chat page tells a shell twice
  // what it held at its hello").
  if (framed) shown.then(() => {
    busyTold = holding();
    const to = state.me?.platform || "*";
    window.parent.postMessage({ fragment: KIND.agentsAsk, ...(state.me?.principal ? { principal: state.me.principal } : {}), ...(busyTold ? { busy: true } : {}) }, to);
    if (busyTold) window.parent.postMessage({ fragment: KIND.busy, busy: true }, to);
  });
  addEventListener("keydown", event => {
    if (!framed || event.isComposing || event.repeat || !(event.metaKey || event.ctrlKey) || event.altKey || event.shiftKey || event.code !== "KeyK") return;
    event.preventDefault();
    window.parent.postMessage({ fragment: KIND.openLauncher }, rosterOrigin || "*");
  });

  // ---- who this page is, then the channels it may read, and who is here ----
  // The member's page can carry the same identity, members and newest pages
  // we would get over live. A backwards page's `next` points to its oldest
  // record. Subscribe after the newest one so posts made while the document
  // loaded come too.
  const initial = document.getElementById("chat-bootstrap");
  const first = initial && JSON.parse(initial.textContent);
  const { chat, work } = first?.channels ?? {};
  const from = (page, last) => page ? { after: page.records.at(-1)?.seq ?? 0 } : { last };
  let workSubscribed = false;
  const subscribeWork = () => {
    if (workSubscribed) return;
    workSubscribed = true;
    fragment.subscribe("work", onWork, { ...from(work, WORK_LAST), onReady: async () => {
      history.workReady = true;
      schedule();
      await readWork();
    } });
    // the helpers working, however long ago each agent last said so: its
    // newest set (the live stream brings the next; a failure, until then)
    if (!work || work.more) fragment.newest("work").then((page) => {
      for (const record of page.records) if (record.body?.kind === "turn.helpers") onHelpers(record, record.body);
    }, (err) => console.error("chat: helpers working", err));
  };
  const applyMe = (hello) => {
    state.me = hello;
    if (atLeast(hello.role, "viewer")) subscribeWork();
    // what they had typed here before the page last went (any reload), theirs alone; anyone else's goes
    restoreDraft(hello.principal);
    const note = $("note");
    note.replaceChildren();
    if (!canPost()) {
      note.textContent = "You can read this chat.";
      input.placeholder = "Only people in this chat can write here";
    } else {
      input.disabled = false;
      if (hello.principal.startsWith("anon:")) {
        const a = el("a", null, "Sign in");
        a.href = "./__signin?return=/";
        note.append(a, " so an agent answers you.");
      }
    }
    $("attach").disabled = !canAttach();
    $("record").hidden = !recordable();
    $("record").disabled = !canAttach();
    shown.then(readNotify);
    arrive();
    composer.dataset.ready = "1";
  };
  fragment.subscribe("chat", onChat, { ...from(chat, CHAT_LAST), onDraft, onReady: () => {
    // the chat's first record shown: nothing older to read (a trimmed
    // chat's oldest kept is found by one read that comes back with none)
    if (!caughtUp && (history.first.chat === null || history.first.chat <= 1)) history.done = true;
    caughtUp = true;
    // connected again (a reconnect after a blip): older messages that failed
    // are read again as the sentinel is next seen, or from the button; work
    // that failed is read again now (its Try again said until it is in)
    history.failed = false;
    history.laterFailed = false;
    if (history.workFailed && history.workReady) readWork();
    historyStatus();
    windowStatus();
    history.watch = true;
    arrive();
    schedule();
  } });
  if (first?.me) {
    membersAt = Date.now();
    state.members = first.members;
    for (const member of state.members) want(member.principal);
    for (const record of chat.records) onChat(record);
    history.done = !chat.more;
    if (work) {
      for (const record of work.records) onWork(record);
      history.workDone = !work.more;
    }
    applyMe(first.me);
  } else if (!first) {
    readMembers();
  }
  fragment.presence.set({ ...shared });
  fragment.presence.on((list) => {
    state.here = list;
    schedule();
  });
  fragment.me().then((hello) => {
    // When the page already bootstrapped with the same identity and role,
    // adopt the live hello without clearing rendered messages.
    if (first?.me && state.me?.principal === hello.principal && state.me?.role === hello.role) {
      state.me = hello;
      return;
    }
    if (first && !first.me) {
      membersAt = Date.now();
      state.members = first.members;
      for (const member of state.members) want(member.principal);
      for (const record of chat.records) onChat(record);
      history.done = !chat.more;
      if (work) {
        for (const record of work.records) onWork(record);
        history.workDone = !work.more;
      }
    } else {
      // Without a first page (or if identity/role changed), clear any prior nodes.
      nodes.clear();
    }
    applyMe(hello);
    render(!!first);
    grow();
  });
  fragment.closed(({ code }) => {
    problem(code === 4004 ? "This chat was deleted." : "Your access to this chat changed: reload the page.");
    input.disabled = true;
    $("attach").disabled = true;
    ended = true;
    stopMemo(true);
    hideMicCard();
    $("record").disabled = true;
  });
  render(!!first?.me);
  if (first?.me) grow();
}
