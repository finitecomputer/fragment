// The shell: the platform's one page (docs/cloudflare-v1.md, decisions
// 6–12). Its sidebar is the person's fragments by kind: their chats (a
// direct chat with one agent, in its colour, or a group of several, their
// colours stacked) and their apps, less the ones they archived. The open
// chat fills the middle column and apps open as windows in the viewer;
// each is a frame of the fragment's own origin, signed in there by the
// platform's frame mint (`/auth/frame`), for this page only. This page
// holds no key: it calls the API with the person's platform session
// (`x-fragment-shell`, same-origin only). It knows nothing of Hermes:
// everything in a frame is a fragment. Design: Skyler's handoff
// (2026-10-02); what it did not draw is the older prototype's, in its look.
// first, so the root says light or dark before anything is drawn
import { THEMES, chooseTheme, themeChoice, themeMode, onThemeChange } from "./theme.js";
import "./tooltips.js";
import { avatar } from "./agent-identity.js";
import { colorOf } from "./agent-color.js";
import { icon } from "./icons.js";
import { appArt, openIconSheet, readIconsWith } from "./app-icon.js";
import { addApp, onPhone } from "./phone.js";
import { createAppsPage, shelfOf, shoots } from "./apps-page.js";
import { movesInto } from "./app-ownership.js";
import { createHistoryPage } from "./history-page.js";
import { createSchedulesPage } from "./schedules-page.js";
import { createSkillsPage } from "./skills-page.js";
import { createMovePage } from "./move-page.js";
import { createTitles } from "./fragment-title.js";
import { createLayout, store, reducedMotion, springFrames } from "./layout.js";
import { closeOnOutsidePress } from "./dialog.js";
import { createViewer } from "./viewer.js";
import { seatGives } from "./billing.js";
import { createChatList, newestChat } from "./chat-list.js";
import { createSessionArchive } from "./session-archive.js";
import { createContinue } from "./continue.js";
import { createSessionRefresh } from "./session-refresh.js";
import { createOnboarding, signInHref } from "./onboarding.js";
import { createComputer } from "./computer.js";
import { EMBEDDED, framedNotice } from "./embedded.js";
import { createNotifications, openChangelog } from "./notifications.js";
import { createWaiting, untilDelay } from "./waiting.js";
import { createAgentSettings } from "./agent-settings.js";
import { createRuntimes, moveAlone } from "./agent-runtimes.js";
import { createConnections, createAgentHomes, createSimplex, createConnectors, DOOR_CHAT } from "./connections.js";
import { createSecrets } from "./secrets.js";
import { createConnectorSetup } from "./connector-setup.js";
import { el, section, line, actionLine, createSettings } from "./settings.js";
import { createLauncher } from "./launcher.js";
import { createThreads } from "./threads.js";
import { KIND } from "./frame-messages.js";
import { createComments } from "./comments.js";
import { answerTo } from "./computer-answer.js";
import { standIns } from "./frame-standin.js";
import * as making from "./making.js";
import { createAsks } from "./asks.js";
import { screenActive } from "./screen-active.js";
import { ApiError, UPDATING, servedFrom } from "./place.ts";
import { createDirectory } from "./directory.ts";
import { createHomePlace } from "./home-place.ts";

const $ = (id) => document.getElementById(id);
const CURRENT = "shell.chat.v1";
// How to ask an agent for an app (Paul, 2026-10-14: "rather than spawning
// generic apps we teach the user how to prompt for new apps"): each says
// who it is for and what it does, `…` the part to make their own. The
// dock's Add shows three of them at a time, and a die
// deals three more (`promptDeck`); pressed, one goes into their chat's
// composer, theirs to change and send (`composeApp`). Suggestions, not
// data: nothing is made or sent, and nothing pretends to exist. Paul's
// twelve (2026-10-16), in his order; change them here, in threes.
const APP_PROMPTS = [
  "Make a shared grocery list my family can add to from their phones",
  "Tell me on my phone as soon as … comes back in stock or drops in price",
  "Every morning, read these sites and send me a short summary: …",
  "Make a page for our trip to … where we log who paid for what and it shows who owes whom",
  "Build a habit tracker that shows my weekly streak for: …",
  "Make an RSVP page for my dinner on Saturday that tells me who's coming",
  "Make a reading list where I paste a link and it keeps the title and a one-line summary",
  "Build a chore chart for our house that rotates the jobs each week between: …",
  "Make a page where my team votes on … and everyone sees the results live",
  "Make a page where friends pick which evenings work for …, and it shows the best night",
  "Make a status board that pings me when a build or deploy fails for …",
  "Make a trip planner for … that my friends can add ideas and dates to",
];
// The ways to ask on screen, three of APP_PROMPTS' (Paul, 2026-10-16: "we
// shouldn't overwhelm people with prompts. we could even just show three
// at a time, and then have a 'dice roll' button that reveals a fresh set
// of 3"): one hand a page load, wherever it shows, the first three first.
// The die deals the next three off a deck of the rest, shuffled; dealt
// out, the next deck is every one shuffled again, none of the hand on
// screen in its first three. So a deal never repeats what shows, and every
// way shows once before any shows again. Not kept: a reload deals 1–3.
const PROMPT_HAND = 3;
if (APP_PROMPTS.length < 2 * PROMPT_HAND || APP_PROMPTS.length % PROMPT_HAND) throw new Error(`APP_PROMPTS holds whole hands of ${PROMPT_HAND}, at least two: ${APP_PROMPTS.length}`);
const promptDeck = { hand: APP_PROMPTS.map((_, i) => i).slice(0, PROMPT_HAND), deck: shuffled(APP_PROMPTS.map((_, i) => i).slice(PROMPT_HAND)) };

// me: the signed-in person; guest: whether they are a guest (`GET /api/seat`), who
// makes nothing (decision 49); their list (name, role, kind, title,
// agents, preview, sharing, archived: a chat's agents the lead first, and
// its newest message) is each place's, in the directory (`places`, below):
// `fragments` reads them together, never a copy; computers: every computer
// of theirs as `GET /api/computers` lists them, each with its agents (their
// own first, then each agent's own: `computerFor`); computer: their own, of those;
// agents: by identity; computerFailed: whether the last read of their computer
// failed (what an earlier one said stays: a failure is not "none");
// notices: what they are told, in the server's words (`GET /api/notices`):
// their computer's, and the invites waiting on their emails;
// seat: theirs, as Settings last read it (`GET /api/seat`'s; none unread)
// What a late answer may still do: one latest ask a kind (asks.js)
const asks = createAsks();
const state = { me: null, guest: false, get fragments() { return places.all(); }, limits: null, notices: [], changelog: null, computers: [], computer: null, agents: new Map(), computerFailed: false, current: store.get(CURRENT, null), frames: new Map(), page: null, seat: null, making: null, focusAsk: null };

// ---- where the person's things are (directory.ts): each call goes to
// its place: the one that served this page, called with the person's
// session there (place.ts), and, at a private home, its platform too
// (home-place.ts), each call signed by the home's key ----
// A fragment's origin here, as the cell names it on this page (its
// `fragment-origin` meta, `{name}` where the name goes: the origin its
// status's canonical URL names).
const ORIGIN = document.querySelector('meta[name="fragment-origin"]').content;
const places = createDirectory(servedFrom({ heard: (r) => heard(r), fragments: ORIGIN }));
const api = places.api;
readIconsWith((path) => places.read(path));
// the home's platform, where this is a private home: its things beside the home's
// a private home's platform (its `fragment-home-platform` meta), or "" at any other cell
const HOME_PLATFORM = document.querySelector('meta[name="fragment-home-platform"]')?.content ?? "";
const homePlace = createHomePlace({ platform: HOME_PLATFORM, here: places.here, changed: (s) => placeChanged(s) });

const byName = (name) => places.find(name);
// this page's place's own rows: where the person's one of a kind (their
// skills, their sessions' archive, a first run's agent) is looked for and
// made, never another place's
const hereFragments = () => places.rowsAt(places.here);
// a name is its label and a random suffix (decision 47): `todo--k3x9`
const labelOf = (name) => name.replace(/--[a-km-np-z2-9]{4}$/, "");
const own = (f) => f.role === "owner";
// A fragment's title: an agent's is its name, its agent fragment's alone
// (docs/api.md, "An agent's name and picture"); a chat's is its own,
// whoever is in it.
const titleOf = (name) => byName(name)?.title || labelOf(name);
// What names a fragment (an agent above all) is drawn through `named`: the
// node's text, or one of its attributes, made from the fragment's title as
// the list says now (`make`), and made again at every change of the list
// (`renderNames`, from `load`), wherever the node is (a sheet, a pane, a
// dialog). So no copy of a name outlives a rename, whatever draws it once.
// Its fragment's name stays on the node (`data-named`), for a reader.
const namers = new WeakMap();
function named(node, fragment, make = (t) => t, attr = "text") {
  const each = namers.get(node) ?? new Map();
  each.set(attr, { fragment, make });
  namers.set(node, each);
  node.dataset.named = fragment;
  nameNode(node, attr, each.get(attr));
  return node;
}
function nameNode(node, attr, { fragment, make }) {
  const said = make(titleOf(fragment));
  if (attr === "text") {
    if (node.textContent !== said) node.textContent = said;
  } else if (node.getAttribute(attr) !== said) node.setAttribute(attr, said);
}
function renderNames() {
  for (const node of document.querySelectorAll("[data-named]")) for (const [attr, n] of namers.get(node) ?? []) nameNode(node, attr, n);
  // a pane's title, whatever opened it: an app's (an agent's own page), its
  // files or an agent's screen
  for (const pane of document.querySelectorAll("#stack .pane[data-key]")) {
    const of = pane.dataset.key.match(/^(?:app|tree|screen):(.+)$/)?.[1];
    const title = of && pane.querySelector(".pane-title");
    if (title && title.textContent !== titleOf(of)) title.textContent = titleOf(of);
  }
  for (const f of document.querySelectorAll("iframe[data-simplex]")) nameSimplex(f);
}
const chats = () => state.fragments.filter((f) => f.kind === "chat");
const isChat = (name) => byName(name)?.kind === "chat";
const apps = () => state.fragments.filter((f) => f.kind === "app" || f.kind === "brain");
// the sidebar's: what the person has not archived (search still finds the rest)
const shown = (list) => list.filter((f) => !f.archived);
// the dock's: their apps shown, less those they took off it (`dock: false`)
const docked = () => shown(apps()).filter((f) => f.dock !== false);
// a frame of one of the person's fragments, signed in there by the platform
// A path segment: the API's ids keep their ":" (`computer:…`) as
// sent, since the router matches segments as they are, not decoded.
const seg = (s) => encodeURIComponent(s).replace(/%3A/gi, ":");
const framed = (name, path = "/") => places.frame(name, path);
// A fragment's origin, at its place (`places.originAt`), with no request;
// `originOf` as a promise, as its callers ask it.
const originAt = (name) => places.originAt(name);
const originOf = (name) => Promise.resolve(originAt(name));
// A page of `name`'s place for a tab of its own (its own sign-in, its
// share sheet): `path` here, or there at another place, where the person
// is signed in on its own page.
const atItsPlace = (name, path) => {
  const at = places.of(name);
  return at === places.here ? path : `${at.origin}${path}`;
};
// An agent's face: its colour, by its identity (agent-color.js, the one
// its own page and its chats' pages choose by), and its picture (its agent
// fragment's icon, as the person's list last said: an address on this
// platform), shown instead of its tinted image when it has one.
// A picture is an address here, which an `img` loads with this page's
// session: an agent at another place (`places.of`) shows its tinted image.
const agentFace = (fragment, id) => ({ color: colorOf(id), picture: (places.of(fragment) === places.here && byName(fragment)?.picture) || null });
const faceOf = (id) => agentFace(state.agents.get(id)?.fragment, id);
// The identity of the agent a fragment is (`maple--k3x9`), or of a direct
// chat's (`maple-chat--p2m4`, labeled for it), while its row names no agents.
const agentOf = (name) => {
  const direct = labelOf(name).match(/^(.+)-chat$/)?.[1];
  return [...state.agents.values()].find((a) => a.fragment === name || labelOf(a.fragment) === direct)?.identity ?? null;
};
// A chat's agents, the lead first, as its row names them; a direct chat's
// agent while it names none.
const agentsOf = (name) => byName(name)?.agents ?? [agentOf(name)].filter(Boolean);
const isGroup = (name) => agentsOf(name).length >= 2;
// a chat's face: its title, its lead agent's face, and its agents' faces
const identity = (name) => {
  const faces = agentsOf(name).map(faceOf);
  return { title: titleOf(name), ...(faces[0] ?? faceOf(null)), faces, preview: byName(name)?.preview ?? "" };
};
// A chat's mark: its agent's avatar, or a group's agents' stacked (at most
// three, the lead first), as the chat's page shows them.
function mark(name, size = "") {
  const who = identity(name);
  if (!isGroup(name)) return avatar(who, size);
  const stack = el("span", `avatar-stack ${size}`);
  const faces = who.faces.slice(0, 3);
  stack.dataset.count = String(faces.length);
  stack.setAttribute("aria-hidden", "true");
  stack.append(...faces.map((face) => avatar(face)));
  return stack;
}

// A list's rows, put in place (`data-key` names each): a row the same as
// one shown keeps that element (its focus, its card, the scroll around
// it), a new one goes where it belongs, and one no longer listed goes.
function patch(box, rows) {
  const shown = new Map([...box.children].filter((e) => e.dataset.key).map((e) => [e.dataset.key, e]));
  const next = rows.map((row) => {
    const was = shown.get(row.dataset.key);
    return was?.isEqualNode(row) ? was : row;
  });
  next.forEach((row, i) => {
    if (box.children[i] !== row) box.insertBefore(row, box.children[i] ?? null);
  });
  while (box.children.length > next.length) box.lastElementChild.remove();
}

// Each notice shown, and each one taken away (a chat or settings opened,
// settings loaded again), is a new ask of the notice (asks.js): what
// finishes later says or takes away a notice only under its own, never
// over a newer notice or another page (#457 review).
function hideNotice() {
  $("notice").hidden = true;
  return asks.ask("notice");
}
// `text`: a line, or lines and elements; `action`: one, or several in a row;
// its ask
function notice(title, text, action = null) {
  const n = $("notice");
  n.replaceChildren(el("strong", null, title));
  if (text) n.append(...[text].flat().map((t) => (typeof t === "string" ? el("span", null, t) : t)));
  if (action) {
    const row = el("div", "notice-row");
    row.append(...[action].flat());
    n.append(row);
  }
  n.hidden = false;
  return asks.ask("notice");
}

// What one of the person's own actions came to when it failed (a New chat
// refused): `title` and the platform's `words`, a row of the band over the
// chat (#action-notices, the computer notices' look), never drawn over its
// messages; gone when dismissed, or when another view is given (`newView`).
function said(title, words) {
  const box = $("action-notices");
  const copy = el("div", "notice-copy");
  copy.append(el("strong", null, title), ...(words ? [el("p", null, words)] : []));
  const dismiss = el("button", null, "Dismiss");
  dismiss.type = "button";
  dismiss.onclick = unsaid;
  const actions = el("div", "notice-actions");
  actions.append(dismiss);
  const row = el("div", "computer-notice");
  row.append(copy, actions);
  box.replaceChildren(row);
  box.hidden = false;
}
function unsaid() {
  $("action-notices").replaceChildren();
  $("action-notices").hidden = true;
}

// ---- layout: sidebar | chat | viewer ----
let closeNotifications = () => {};
const layout = createLayout({
  grid: $("layout"),
  gutters: [$("gutter-left"), $("gutter-right")],
  onChange: (shown) => {
    $("scrim").classList.toggle("on", $("layout").classList.contains("narrow") && (shown.left || shown.right));
    if (!shown.left) closeNotifications();
  },
});
const viewer = createViewer({
  stack: $("stack"),
  // a phone's sheet: its windows hold still (viewer.js `animatePane`)
  still: () => layout.narrow,
  onChange: (keys) => {
    $("viewer").classList.toggle("is-empty", !keys.length);
    $("viewer-count").hidden = !keys.length;
    $("viewer-count").textContent = keys.length;
    for (const row of document.querySelectorAll("#apps .dock-app[data-key]")) row.classList.toggle("open", keys.includes(row.dataset.key));
  },
});
$("toggle-left").onclick = () => layout.toggle("left");
$("toggle-right").onclick = () => layout.toggle("right");
$("scrim").onclick = () => { layout.hide("left"); layout.hide("right"); };
addEventListener("keydown", (e) => {
  if (!(e.metaKey || e.ctrlKey) || e.code !== "KeyB") return;
  e.preventDefault();
  layout.toggle(e.altKey ? "right" : "left");
});
const leaveSidebar = () => { if (layout.narrow) layout.hide("left"); };
// A window is seen beside the chat: settings fill the work area, so one
// opened from there (an agent's Open, a screen, the skills) goes back to
// the open chat first, or, with none, lets the viewer show beside them.
function show(spec) {
  if (state.page && byName(state.current)) openChat(state.current);
  else $("layout").classList.remove("settings-view");
  viewer.open(spec);
  layout.show("right");
}

// Frames whose page heard Not now (or left the dialog unanswered): they ask
// nothing more until the shell loads them again (`go`: their Reload, a yes
// lent or taken back; or opened again, a new frame), so a page can't ask
// again and again. Its own reload keeps it: a page that reloads itself to
// ask again is the spam this stops.
const micDeclined = new WeakSet();
// A fragment's page's policy, as its row says now: the microphone lent by
// its person's yes alone (`microphone`: asked once, `micAsk` below; a chat
// of the release's, their one yes for every such chat). No row (a
// visitor's), none; a page that `lends` nothing (a setup's, a files
// view's), its clipboard alone. A bare feature is the src's origin's, the
// mint's on this page's; the page lands at the fragment's own, which the
// browser would refuse (its clipboard, in silence; its microphone, without
// asking), so it names that origin for both (known here, no request).
function allowOf(name, lends = true, preparingChat = false) {
  const at = originAt(name);
  const mic = byName(name)?.microphone === true || (preparingChat && state.fragments.some((f) => f.chatRelease && f.microphone === true));
  return lends && mic ? `clipboard-write ${at}; microphone ${at}` : `clipboard-write ${at}`;
}
// Chat origins that already hold a partitioned frame cookie in this browser
// (scoped per signed-in person, bounded to 64 names, holding no credentials).
// Opening one goes straight to its origin and falls back once to `/auth/frame`
// if the cookie expired or was cleared.
const WARM_FRAMES_MAX = 64;
const directFrames = new WeakSet();
// One browser-global record (`{ who, names }`): each fragment origin has a
// single cookie jar per browser, so switching accounts invalidates the prior
// account's warm-frame hints immediately.
const WARM_FRAMES_KEY = "shell.framed.v1";
function clearWarmFrames() {
  try { localStorage.removeItem(WARM_FRAMES_KEY); } catch {}
}
function syncWarmFrames(who) {
  const saved = store.get(WARM_FRAMES_KEY, null);
  if (!who || !saved || saved.who !== who) clearWarmFrames();
}
function readWarmFrames() {
  const who = state.me?.id;
  if (!who) return [];
  const saved = store.get(WARM_FRAMES_KEY, null);
  return saved?.who === who && Array.isArray(saved.names) ? saved.names : [];
}
function markWarmFrame(name) {
  const who = state.me?.id;
  if (!who || !name) return;
  const next = [name, ...readWarmFrames().filter((n) => n !== name)].slice(0, WARM_FRAMES_MAX);
  store.set(WARM_FRAMES_KEY, { who, names: next });
}
function forgetWarmFrame(name) {
  const who = state.me?.id;
  if (!who || !name) return;
  const prev = readWarmFrames();
  const next = prev.filter((n) => n !== name);
  if (next.length !== prev.length) store.set(WARM_FRAMES_KEY, { who, names: next });
}
function canDirectChat(name, path) {
  // a page at another place is signed in by its mint alone (`/auth/frame?at=`)
  if (!name || path.includes("setup=") || places.of(name) !== places.here) return false;
  const row = byName(name);
  // Require explicit members-only visibility (owner's row carries `sharing`)
  // so a shared chat flipped to public never silently opens as anonymous.
  if (!row?.chatRelease || row.sharing?.visibility !== "members") return false;
  return readWarmFrames().includes(name);
}

// A frame of `src` (the mint's, for fragment `name`; a port's ticket). A
// fragment's page (`lends`: its chat's, its window's) has `allowOf`'s
// policy, read again at each navigation `go` makes (a policy holds from a
// navigation on); any other frame (a files view's, a setup's, a port's) is
// lent no microphone, and asks for none. `initialSrc`, when given, is used
// only for the first navigation while `dataset.src` stays the canonical
// `/auth/frame` URL for focus reloads and permission upgrades.
function frameOf(src, title, name = null, { lends = false, initialSrc = null, direct = false, preparingChat = false } = {}) {
  // the changelog's stranger's view of this fragment goes first: one origin,
  // its page could reach into this frame (`openPublicFragment`)
  if (name && document.querySelector(`#stack .pane[data-key="public:changelog"] iframe`)?.dataset.changelog === name) viewer.close("public:changelog");
  const frame = el("iframe");
  frame.setAttribute("aria-label", title);
  frame.allow = name ? allowOf(name, lends, preparingChat) : "clipboard-write";
  frame.dataset.src = src;
  if (name) frame.dataset.fragment = name;
  if (name && lends) frame.dataset.lends = "";
  if (direct) directFrames.add(frame);
  frame.src = initialSrc || src;
  frame.addEventListener("load", () => theme(frame));
  return frame;
}
// the middle column's frames' stand-ins while their pages come (frame-standin.js)
const standins = standIns(el);
// A frame sent to `src`: at once, or, its origin not known yet, once it is.
// `replace`: in place of the page it shows, adding nothing to the tab's
// history (a cross-origin frame's `location.replace` is one it may call).
function go(frame, src, replace = false) {
  directFrames.delete(frame);
  if (frame.dataset.lends !== undefined) frame.allow = allowOf(frame.dataset.fragment);
  micDeclined.delete(frame);
  if (replace && frame.contentWindow) frame.contentWindow.location.replace(new URL(src, location.href).href);
  else frame.src = src;
  // a page of the middle column sent elsewhere: its stand-in again until it comes
  standins.again(frame);
}

// A frame that could not sign in says so, and how on (the mint's note,
// auth.rs `frame_note`, or a fragment's page whose browser keeps its frame
// cookie from it): in this page's look, in the frame's place (a note
// before it, the frame hidden), tried again when the person comes back
// from the tab it sent them to.
const BLOCKED = {
  consent: (t) => [`Open ${t} to continue`, "It isn't yours, and no one shared it with you: it learns who you are only once you say so, in a tab of its own.", "Open it in a tab", "_blank"],
  cookies: (t) => [`${t} can't sign in here`, "This browser keeps a window's own sign-in from it. Open it in a tab instead.", "Open it in a tab", "_blank"],
  // in this page's own place (`_self`): the top only while nothing frames it
  "signed-out": (t) => [`Sign in to see ${t}`, "You're signed out.", "Sign in", "_self"],
};
const blockedNote = (frame) => (frame.previousElementSibling?.classList.contains("frame-note") ? frame.previousElementSibling : null);
// A fragment's frame is sent signed in, through the mint (`framed`): its
// page refused as signed out there (`why: "refused"`, auth.rs `refused`,
// from the fragment's own origin) came with a frame cookie its browser
// kept from it.
const minted = (frame) => frame.dataset.src?.startsWith("/auth/frame?") ?? false;
addEventListener("message", async (event) => {
  const d = event.data;
  if (d?.fragment !== KIND.signinBlocked) return;
  const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === event.source);
  if (!frame || frame.dataset.fragment !== d.name) return;
  const refused = d.why === "refused" && minted(frame) && event.origin === (await originOf(d.name).catch(() => null));
  // A warm direct frame whose cookie expired or was cleared falls back once
  // through the platform mint before treating cookies as blocked.
  if (refused && directFrames.has(frame)) {
    directFrames.delete(frame);
    forgetWarmFrame(d.name);
    go(frame, frame.dataset.src, true);
    return;
  }
  const why = refused ? "cookies" : d.why;
  if (!Object.hasOwn(BLOCKED, why)) return;
  const [title, text, action, target] = BLOCKED[why](titleOf(d.name));
  // in a tab, the page the frame was sent to (a connector's setup page), else its front
  const page = (minted(frame) && new URL(frame.dataset.src, location.href).searchParams.get("return")) || "/";
  const href = why === "signed-out" ? `/auth/login?return=${encodeURIComponent(location.pathname)}` : atItsPlace(d.name, `/auth/fragment?name=${encodeURIComponent(d.name)}&return=${encodeURIComponent(page)}`);
  frame.dataset.blocked = why;
  // no chat's page is in it: it holds nothing, and is busy with nothing
  refresh.resetFrame(frame);
  const allow = el("a", "allow", action);
  Object.assign(allow, { href, target, rel: "noopener" });
  const notice = el("div", "notice");
  notice.append(el("strong", null, title), el("span", null, text), allow);
  const note = el("div", "frame-note");
  note.append(notice);
  blockedNote(frame)?.remove();
  frame.before(note);
});
addEventListener("focus", () => {
  for (const frame of document.querySelectorAll("iframe[data-blocked]")) {
    delete frame.dataset.blocked;
    blockedNote(frame)?.remove();
    refresh.resetFrame(frame);
    go(frame, frame.dataset.src);
  }
});
// The frames follow this page's light or dark (theme.js: the person's choice,
// or the system's), which they may not see for themselves.
const mobileChat = matchMedia("(max-width: 760px)");
// Load and decode both landscapes once. Hold the current one until its
// replacement is ready; a failed load keeps it, and a rapid theme reversal
// never applies an image that is no longer wanted.
function loadWallpaper(file) {
  const image = new Image();
  image.src = `/__shell/${file}`;
  return image.decode().then(() => image, () => null);
}
const wallpapers = {
  light: loadWallpaper("wallpaper.jpg"),
  dark: loadWallpaper("wallpaper-dark.jpg"),
};
document.documentElement.style.setProperty("--wallpaper-dark-opacity", themeMode() === "dark" ? "1" : "0");
async function updateWallpaper() {
  const mode = themeMode();
  const image = await wallpapers[mode];
  if (image && mode === themeMode()) {
    document.documentElement.style.setProperty("--wallpaper-dark-opacity", mode === "dark" ? "1" : "0");
  }
}
function theme(frame) {
  try {
    frame.contentWindow?.postMessage({ fragment: KIND.theme, mode: themeMode(), mobile: mobileChat.matches }, "*");
  } catch {}
}
onThemeChange(() => {
  void updateWallpaper();
  for (const f of document.querySelectorAll("iframe")) theme(f);
});
mobileChat.addEventListener("change", () => { for (const f of document.querySelectorAll("iframe")) theme(f); });

// ---- what is visible: the page is as tall as the visual viewport, from
// where it is (shell.css, --viewport-*). A phone's keyboard shrinks that
// viewport and Safari pans it, leaving the layout viewport be (it ignores
// `interactive-widget`), so the body follows it: a chat's composer, the
// launcher's input and a window's fields sit just above the keyboard, and
// the page itself never scrolls under it. While a keyboard is up, what is
// visible is shorter than the layout viewport: the screen's bottom edge is
// under the keyboard, though Safari may pan the layout viewport's bottom
// into view above it, and nothing keeps clear of that edge's inset (the
// home indicator's; shell.css, data-keyboard). ----
const visible = window.visualViewport;
function fitViewport() {
  if (!visible) return;
  const root = document.documentElement;
  root.style.setProperty("--viewport-height", `${Math.round(visible.height)}px`);
  root.style.setProperty("--viewport-top", `${Math.round(visible.offsetTop)}px`);
  root.toggleAttribute("data-keyboard", visible.height * visible.scale < root.clientHeight - 1);
}
visible?.addEventListener("resize", fitViewport);
visible?.addEventListener("scroll", fitViewport);
fitViewport();

// ---- the person's agents, for a page of theirs that asks (a chat's @) ----
// A frame of a fragment the person owns may ask for their agents
// (`{fragment: KIND.agentsAsk}`); the shell answers it, at that fragment's own
// origin only (its status's canonical URL), `{fragment: KIND.agents, agents:
// [{identity, fragment, name, title, picture?, phase?, modelProviders?}],
// models?}` (`picture` its picture's address, whole, on this platform;
// `phase` their computer's, as the platform last said: `asleep`,
// `starting`, `awake`, `sleeping` or `wont_wake`; `modelProviders` and
// `models` as their computer's view says them: the providers whose models
// each may run now, and the model route's models' ids by its names, which
// with an agent's `agent.json` say the model it runs), and again whenever
// any of it changes: a rename or a new picture reaches the page as it
// reaches this one.
// It may then ask for one of them in its fragment (`{fragment: KIND.addAgent,
// identity, nonce}`): the shell asks its person, in its one ask dialog
// (`askPerson`), "Add Fred to <title>?", and only on their Add adds that
// agent as an editor, as making a chat does (decision 36: an owner shares
// their own fragment with their own agent). It answers `{fragment:
// "agent-added", nonce, identity, ok, error?}`: `error` "declined" on
// Cancel, "not answered" after ASK_MS, "busy" while another ask is
// open. Nothing is remembered: every add is asked. A frame of a fragment
// the person does not own (shared with them) learns nothing and adds no
// one, and no page adds anyone but the person's own agents. It names no
// template: any page of theirs may use it.
const rosterTo = new Map(); // a frame's window -> its fragment's origin
const roster = () => {
  return [...state.agents.values()].map((a) => {
    const picture = agentFace(a.fragment, a.identity).picture;
    const phase = computerFor(a.fragment)?.phase;
    return { identity: a.identity, fragment: a.fragment, name: a.name || labelOf(a.fragment), title: titleOf(a.fragment), ...(picture ? { picture: new URL(picture, location.origin).href } : {}), ...(phase ? { phase } : {}), ...(a.modelProviders?.length ? { modelProviders: a.modelProviders } : {}) };
  });
};
// the answer to `name`'s frame
const rosterFor = (name) => ({ fragment: KIND.agents, agents: roster(), ...(modelsNow() ? { models: modelsNow() } : {}), setup: setupFor(name) });
let rosterSent = "";
function rosterChanged() {
  // the first run's chat named too: its steps are the same before it is
  // named, and a chat already open (`readAgain`) hears them only then
  const now = JSON.stringify([roster(), modelsNow(), onboarding.setupState()]);
  if (now === rosterSent) return;
  rosterSent = now;
  const live = new Set([...document.querySelectorAll("iframe[data-fragment]")].map((f) => f.contentWindow));
  for (const [win, origin] of rosterTo) {
    if (!live.has(win)) rosterTo.delete(win);
    else {
      const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === win);
      win.postMessage(rosterFor(frame?.dataset.fragment), origin);
    }
  }
}
// Where each chat of theirs keeps room above its composer (`dock-at`), by
// its name, in its frame's pixels: a notice about its agent is drawn there
// (computer.js `drawDock`). A chat that never said has none, and its
// agent's notices stay in the band.
const docks = new Map();
const DOCK_AT = ["left", "width", "bottom"];
addEventListener("message", async (event) => {
  const d = event.data;
  if (![KIND.agentsAsk, KIND.addAgent, KIND.retrySetup, KIND.dockAt].includes(d?.fragment)) return;
  // the frame that sent it shows one of the person's own fragments, and
  // the page in it is that fragment's
  const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === event.source);
  const name = frame?.dataset.fragment;
  if (!name || byName(name)?.role !== "owner") return;
  let origin;
  try {
    origin = await originOf(name);
  } catch {
    return;
  }
  if (event.origin !== origin || frame.contentWindow !== event.source) return;
  if (d.fragment === KIND.retrySetup) {
    onboarding.retrySetup(name);
    return;
  }
  if (d.fragment === KIND.dockAt) {
    if (!DOCK_AT.every((k) => Number.isFinite(d[k]) && d[k] >= 0 && d[k] <= 100_000)) return;
    docks.set(name, Object.fromEntries(DOCK_AT.map((k) => [k, d[k]])));
    renderComputer();
    return;
  }
  if (d.fragment === KIND.agentsAsk) {
    if (d.principal && state.me?.id && d.principal !== state.me.id) return;
    rosterTo.set(event.source, origin);
    event.source.postMessage(rosterFor(name), origin);
    // a prompt pressed before its chat's page was there (`composeApp`)
    const text = composing.get(name);
    composing.delete(name);
    if (text !== undefined) event.source.postMessage({ fragment: KIND.compose, text }, origin);
    return;
  }
  const asker = event.source;
  const answer = (ok, error) => asker.postMessage({ fragment: KIND.agentAdded, nonce: d.nonce, identity: d.identity, ok, ...(error ? { error } : {}) }, origin);
  if (typeof d.nonce !== "string" || d.nonce.length > 64) return;
  const agent = state.agents.get(d.identity);
  if (!agent) return answer(false, "that is not one of your agents");
  const who = titleOf(agent.fragment);
  const said = await askPerson({ of: agent.identity, title: `Add ${who}?`, text: `Add ${who} to ${titleOf(name)}? ${who} will be able to read and edit it.`, go: "Add" });
  if (said !== "yes") return answer(false, said);
  // the frame may have gone, or shown another page, while its person read
  if (frame.contentWindow !== asker || !frame.isConnected) return;
  try {
    await api("PUT", `/api/f/${seg(name)}/members/${seg(agent.identity)}`, { role: "editor" });
    answer(true);
  } catch (e) {
    answer(false, e.message);
  }
});
// ---- one ask (docs/api.md, "One ask"): the shell's own dialog for what a
// page asks of its person (adding one of their agents; a dangerous action
// their agent asked for, from its card). Never in the frame: a page is
// code its author or an agent wrote, so it asks and never grants. Its
// answer: "yes" on its button; "declined" on Cancel or Escape; "not
// answered" when left ASK_MS. One at a time: another ask while it is open
// is "busy". Its button arms ASK_ARM_MS after it shows, so the click or key
// that sent the page's message cannot confirm it (the share sheet's 800 ms).
// Nothing is remembered: each is asked. ----
const ASK_MS = 90_000;
const ASK_ARM_MS = 800;
const askDialog = $("ask-dialog");
let asking = null; // { resolve, timer, arm, outcome }
// `of` names what it asks (`data-ask`): the agent added, or `delete:<name>`.
function askPerson({ of, title, text = "", go, cancel = "Cancel", danger = false }) {
  if (asking) return Promise.resolve("busy");
  return new Promise((resolve) => {
    askDialog.dataset.ask = of;
    $("ask-cancel").textContent = cancel;
    $("ask-title").textContent = title;
    $("ask-text").textContent = text;
    $("ask-text").hidden = !text;
    $("ask-go").textContent = go;
    $("ask-go").classList.toggle("danger", danger);
    $("ask-go").disabled = true;
    asking = {
      resolve,
      outcome: "declined",
      arm: setTimeout(() => { $("ask-go").disabled = false; }, ASK_ARM_MS),
      timer: setTimeout(() => {
        if (asking) asking.outcome = "not answered";
        askDialog.close();
      }, ASK_MS),
    };
    askDialog.showModal();
    $("ask-cancel").focus();
  });
}
// whatever closes it (its button, Cancel, Escape, the timeout) settles the ask once
askDialog.addEventListener("close", () => {
  if (!asking) return;
  const { resolve, timer, arm, outcome } = asking;
  asking = null;
  clearTimeout(timer);
  clearTimeout(arm);
  resolve(outcome);
});
$("ask-form").onsubmit = (e) => {
  e.preventDefault();
  if ($("ask-go").disabled || !asking) return;
  asking.outcome = "yes";
  askDialog.close();
};
$("ask-cancel").onclick = () => askDialog.close();

// A fragment's page asks for its person's microphone (`{fragment:
// KIND.micAsk, nonce}`; FIN-615 PR 11): once per app, in the one ask dialog
// ("Let Recipes use your microphone?"; "…, an app shared with you, …" when
// not theirs, its owner's email not theirs to see, decision 48; for a chat
// of the release's chat template, one yes for every such chat). The
// consent is the dialog's Allow, which arms after `ASK_ARM_MS` and no page
// can press; against spam, one ask is open at a time, across every frame
// (another is answered "busy"), and a frame told Not now asks nothing more
// until the shell loads it again (`micDeclined`), but a release chat's (its
// page the platform's, asking only from its own mic button). Allow
// is kept on their row (`PUT /api/fragments/{name}/microphone`), and its
// frame is made again, lent it (for chats, once: their next frames are made
// lent); Not now keeps nothing. Answered `{fragment: KIND.micAnswer, nonce,
// ok, error?, reload?}` (`reload`: its frame is being made again, lent it).
// A frame of a fragment not on their list (no row to keep it on: a
// visitor's) is answered nothing.
addEventListener("message", async (event) => {
  const d = event.data;
  if (d?.fragment !== KIND.micAsk || typeof d.nonce !== "string" || d.nonce.length > 64) return;
  const frame = [...document.querySelectorAll("iframe[data-lends]")].find((f) => f.contentWindow === event.source);
  const name = frame?.dataset.fragment;
  const row = name && byName(name);
  if (!row) return;
  let origin;
  try {
    origin = await originOf(name);
  } catch {
    return;
  }
  if (event.origin !== origin || frame.contentWindow !== event.source) return;
  const answer = (ok, error, reload = false) => event.source.postMessage({ fragment: KIND.micAnswer, nonce: d.nonce, ok, ...(error ? { error } : {}), ...(reload ? { reload } : {}) }, origin);
  // lent: at once, its frame made again first if it was made before the yes (in another window, or tab)
  const lent = () => {
    const stale = frame.allow !== allowOf(name);
    answer(true, null, stale);
    if (stale) relend(name);
  };
  if (row.microphone) return lent();
  // a release chat's page is the platform's, asking only from its own mic
  // button: its ask again is its person pressing it again, never held
  const holds = !row.chatRelease;
  if (holds && micDeclined.has(frame)) return answer(false, "declined");
  // the words and the yes kept, both from its row's one fact (`chatRelease`)
  const title = titleOf(name);
  const asked = row.chatRelease ? "Use your microphone in chats?" : own(row) ? `Let ${title} use your microphone?` : `Let ${title}, an app shared with you, use your microphone?`;
  const said = await askPerson({ of: `mic:${name}`, title: asked, go: "Allow", cancel: "Not now" });
  if (holds && (said === "declined" || said === "not answered")) micDeclined.add(frame);
  if (said !== "yes") return answer(false, said);
  try {
    await api("PUT", `/api/fragments/${seg(name)}/microphone`, { microphone: true });
    await load();
  } catch (e) {
    return answer(false, e.message);
  }
  if (!byName(name)?.microphone) return answer(false, "not kept");
  lent();
});
// Fragments' pages made again whose policy their rows say otherwise now (a
// policy holds from a navigation on): `only`'s, for its own yes; with none,
// every page lent what its row no longer lends (a yes taken back, here or in
// another tab; every chat's, for a chat's), as the list says each change
// (`load`). A page lent nothing is made again only by its own ask
// (`micAsk`), never under the person's hand.
function relend(only = null) {
  for (const frame of document.querySelectorAll("iframe[data-lends]")) {
    const name = frame.dataset.fragment;
    const now = allowOf(name);
    // lent nothing now: by its whole policy, never a word in it (its origin may say "microphone")
    if (frame.allow === now || (only ? name !== only : frame.allow === allowOf(name, false))) continue;
    go(frame, frame.dataset.src);
  }
}
// A card of the platform's in a chat it framed (docs/chat-records.md,
// `ask`) asks its person to confirm what their agent asked for
// (`{fragment: KIND.confirm, nonce, what: "delete" | "cap", name, micros?}`):
// the shell asks them in its one ask dialog, naming the fragment as their
// own list does, and on its button does it as them, in person: the same
// request their own Delete or cap would make. It answers `{fragment:
// KIND.confirmed, nonce, ok, error?}` (`error` as `add-agent`'s, or the
// API's refusal). Only the release's chat asks (its page is the
// platform's code, as with alerts); the API decides the rest, as for any
// request of theirs.
addEventListener("message", async (event) => {
  const d = event.data;
  if (d?.fragment !== KIND.confirm || typeof d.nonce !== "string" || d.nonce.length > 64) return;
  const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === event.source);
  const chat = frame?.dataset.fragment;
  if (!chat || byName(chat)?.kind !== "chat" || typeof d.name !== "string" || !["delete", "cap"].includes(d.what)) return;
  if (d.what === "cap" && d.micros !== null && !Number.isSafeInteger(d.micros)) return;
  let status;
  try {
    status = await api("GET", `/api/f/${seg(chat)}/status`);
  } catch {
    return;
  }
  const origin = new URL(status.urls.canonical).origin;
  if (event.origin !== origin || frame.contentWindow !== event.source || !String(status.code?.id ?? "").startsWith("blessed:chat@")) return;
  const answer = (ok, error) => event.source.postMessage({ fragment: KIND.confirmed, nonce: d.nonce, ok, ...(error ? { error } : {}) }, origin);
  const title = titleOf(d.name);
  const cap = d.micros === null ? "the default" : `$${(d.micros / 1e6).toFixed(d.micros % 1e6 ? 2 : 0)}`;
  const of = `${d.what}:${d.name}`;
  const said = await (d.what === "delete" ? askPerson({ of, title: `Delete ${title}?`, go: "Delete", danger: true }) : askPerson({ of, title: `Set ${title}'s cap to ${cap}?`, go: "Set cap" }));
  if (said !== "yes") return answer(false, said);
  try {
    if (d.what === "delete") await api("DELETE", `/api/f/${seg(d.name)}`);
    else await api("PUT", `/api/f/${seg(d.name)}/cap`, { id: crypto.randomUUID(), micros: d.micros });
    answer(true);
  } catch (e) {
    answer(false, e.message);
  }
});

// ---- a chat's alerts (docs/api.md, The shell, "A chat's alerts are the
// shell's"; docs/chat-records.md, Push). A browser lets no cross-origin
// frame ask for notifications, so the shell asks, on this origin, for the
// chats it frames, and holds their subscriptions: one registration of its
// alerts worker (alerts-sw.js) a chat, its scope /__shell/alerts/<chat>/,
// subscribed with that chat's own VAPID key, which its page hands over.
// The page stores the subscription on its fragment as its person
// (`__push-sub`), as in a tab of its own, so whose alerts are on stays
// each chat's, and only that chat's fragment can push to it. Only a frame
// of one of the person's chats on the release's chat template asks, from
// its fragment's own origin. The scope names its person too: the worker
// shows nothing once another, or no one, is signed in here, and lets itself
// go (alerts-sw.js), whatever ended the session ----
const ALERTS_WORKER = "/__shell/alerts-sw.js";
const ALERTS_SCOPE = "/__shell/alerts/";
const alertsScope = (name) => new URL(`${ALERTS_SCOPE}${encodeURIComponent(state.me.id)}/${encodeURIComponent(name)}/`, location.origin).href;
// the person leaving (signing out, or in as another): no alerts are
// turned on from then, and one made as they left lets go at once
let alertsEnded = false;
const alertable = () => "serviceWorker" in navigator && typeof PushManager !== "undefined" && typeof Notification !== "undefined";
const b64u = (buf) => btoa(String.fromCharCode(...new Uint8Array(buf))).replaceAll("+", "-").replaceAll("/", "_").replaceAll("=", "");
// a P-256 public key, uncompressed (65 bytes): a VAPID key
function vapidKey(s) {
  try {
    const key = Uint8Array.from(atob(s.replaceAll("-", "+").replaceAll("_", "/")), (c) => c.charCodeAt(0));
    return key.length === 65 && key[0] === 4 ? key : null;
  } catch {
    return null;
  }
}
// a chat's registration (none when its alerts are off)
async function alertsOf(name) {
  const reg = await navigator.serviceWorker.getRegistration(alertsScope(name));
  return reg?.scope === alertsScope(name) ? reg : null;
}
// a registration's worker, once it may hold a subscription
function activated(reg) {
  const w = reg.installing ?? reg.waiting;
  if (!w) return Promise.resolve(reg);
  return new Promise((resolve, reject) => {
    w.addEventListener("statechange", () => {
      if (w.state === "activated") resolve(reg);
      else if (w.state === "redundant") reject(new Error("the alerts worker did not start"));
    });
  });
}
async function alertsOn(name, key) {
  // the press in the frame is this page's too: the browser asks once
  if (Notification.permission === "default") await Notification.requestPermission();
  if (Notification.permission !== "granted") return { state: Notification.permission === "denied" ? "denied" : "off" };
  const reg = await activated(await navigator.serviceWorker.register(ALERTS_WORKER, { scope: alertsScope(name) }));
  const sub = (await reg.pushManager.getSubscription()) ?? (await reg.pushManager.subscribe({ userVisibleOnly: true, applicationServerKey: key }));
  if (alertsEnded) {
    await alertsOff(name);
    return { state: "failed", error: "signed out" };
  }
  return { state: "on", subscription: { endpoint: sub.endpoint, p256dh: b64u(sub.getKey("p256dh")), auth: b64u(sub.getKey("auth")) } };
}
async function alertsOff(name) {
  const reg = await alertsOf(name);
  const sub = await reg?.pushManager.getSubscription();
  await sub?.unsubscribe();
  await reg?.unregister();
  return { state: "off", ...(sub ? { endpoint: sub.endpoint } : {}) };
}
addEventListener("message", async (event) => {
  const d = event.data;
  if (![KIND.alertsAsk, KIND.alerts].includes(d?.fragment) || typeof d.nonce !== "string" || d.nonce.length > 64 || alertsEnded) return;
  const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === event.source);
  const name = frame?.dataset.fragment;
  if (!name || byName(name)?.kind !== "chat") return;
  let status;
  try {
    status = await api("GET", `/api/f/${seg(name)}/status`);
  } catch {
    return;
  }
  const origin = new URL(status.urls.canonical).origin;
  if (event.origin !== origin || frame.contentWindow !== event.source) return;
  // alerts are turned on for the release's chat alone, whose page is the
  // platform's own code (decision 40): a fork's is its author's, which
  // could push anything in this origin's name (the worker, too, shows
  // nothing of a chat that left it). Read and turned off, any chat's: one
  // that left the release may let go of what it had
  const blessed = String(status.code?.id ?? "").startsWith("blessed:chat@");
  const answer = (a) => event.source.postMessage({ fragment: KIND.alerts, nonce: d.nonce, ...a }, origin);
  if (!alertable()) return answer({ state: "unsupported" });
  try {
    if (d.fragment === KIND.alertsAsk) {
      if (Notification.permission === "denied") return answer({ state: "denied" });
      const on = Notification.permission === "granted" && !!(await (await alertsOf(name))?.pushManager.getSubscription());
      return answer({ state: on ? "on" : "off" });
    }
    const key = d.on === true && typeof d.key === "string" ? vapidKey(d.key) : null;
    if (key) return answer(blessed ? await alertsOn(name, key) : { state: "failed", error: "only the release's chat turns alerts on" });
    if (d.on === false) return answer(await alertsOff(name));
  } catch (e) {
    const denied = e?.name === "NotAllowedError" || e?.name === "PermissionDeniedError";
    return answer(denied ? { state: "denied" } : { state: "failed", error: String(e?.message ?? e) });
  }
});
// every chat's alerts this browser holds, let go (signing out: the next
// person in it gets none of the last one's)
async function dropAlerts() {
  if (!alertable()) return;
  const regs = await navigator.serviceWorker.getRegistrations().catch(() => []);
  await Promise.all(
    regs
      .filter((r) => new URL(r.scope).pathname.startsWith(ALERTS_SCOPE))
      .map(async (r) => {
        await (await r.pushManager.getSubscription().catch(() => null))?.unsubscribe().catch(() => {});
        await r.unregister().catch(() => {});
      }),
  );
}
// an alert clicked: its chat, here (alerts-sw.js; one opened for it comes
// with `?chat=`, at the page's start)
navigator.serviceWorker?.addEventListener("message", (event) => {
  const d = event.data;
  if (d?.fragment === KIND.openChat && typeof d.name === "string" && byName(d.name)?.kind === "chat") {
    pickChat(d.name);
    leaveSidebar();
  }
});
navigator.serviceWorker?.startMessages();

// ---- sharing: the platform's own sheet, framed (it is this origin's) ----
// "Only you" or "Shared" (FIN-615 PR 18): the list's own word for a
// fragment of theirs (`onlyYou`, `Sharing::only_you`), never worked out
// here; someone else's is shared with them; one of theirs whose sharing has
// not come yet says nothing.
const sharedWord = (f) => (!own(f) ? "Shared" : f.sharing ? (f.onlyYou ? "Only you" : "Shared") : null);
// A window's word, and the globe while a link opens it: the one warning
// worth more than a word.
function badges(f) {
  const out = [];
  const word = sharedWord(f);
  if (word) {
    const b = el("span", "shared", word);
    const { guests = 0, invites = 0 } = f.sharing ?? {};
    b.title = [
      guests > 0 ? `Shared with ${guests} ${guests === 1 ? "person" : "people"}` : "",
      invites > 0 ? `${invites} ${invites === 1 ? "invite waits" : "invites wait"} on an email` : "",
    ].filter(Boolean).join("; ");
    out.push(b);
  }
  const visibility = f.sharing?.visibility;
  if (visibility === "link" || visibility === "public") {
    const b = el("span", "shared");
    b.replaceChildren(icon("globe"));
    b.title = visibility === "public" ? "Anyone can open it" : "Anyone with the link can open it";
    out.push(b);
  }
  return out;
}
const sheet = $("sheet");
// Its owner shares it; anyone else in it sees who is, and may leave
// (the sheet decides who may do what: share.rs).
const someoneElses = (name) => !!byName(name) && !own(byName(name));
const shareItem = (name) => (someoneElses(name) ? { icon: "people", text: "People…", onClick: () => share(name) } : { icon: "invite", text: "Invite…", onClick: () => share(name) });
function share(name) {
  // in another site's page, the sheet is the home's own tab's: it grants
  // access, and refuses any frame of another site (embedded.js); one at
  // another place is that place's sheet, in a tab of its own there
  if (EMBEDDED || places.of(name) !== places.here) {
    window.open(atItsPlace(name, `/share/${encodeURIComponent(name)}`), "_blank", "noopener");
    return;
  }
  const frame = el("iframe");
  named(frame, name, (t) => (someoneElses(name) ? `Who has access to ${t}` : `Share ${t}`), "aria-label");
  frame.allow = "clipboard-write";
  frame.src = `/share/${encodeURIComponent(name)}`;
  sheet.replaceChildren(frame);
  sheet.showModal();
}
addEventListener("message", (e) => {
  const frame = sheet.querySelector("iframe");
  if (!sheet.open || e.source !== frame?.contentWindow || e.origin !== location.origin) return;
  if (Number.isFinite(e.data?.height)) frame.style.height = `${e.data.height}px`;
  if (e.data?.share === "done") sheet.close();
});
closeOnOutsidePress(sheet);
sheet.onclose = () => {
  sheet.replaceChildren();
  load().catch(() => {});
  // the Apps and Brains pages say who has access as the sheet may have changed it
  for (const shelf of Object.values(shelves)) shelf.page.shared().catch(() => {});
};

// ---- one menu, for whichever button asked ----
const menu = $("menu");
// An agent's hero's menu hangs from it, one surface with it (chat-list.js
// `hero`): its edge, drawn over both while it is open.
const menuEdge = el("div", "agent-menu-edge");
menuEdge.hidden = true;
menuEdge.setAttribute("aria-hidden", "true");
document.body.append(menuEdge);
let menuFor = null;
let menuClosing = false;
let menuAnimations = [];
let menuParts = [];
let menuMotionId = 0;
function cancelMenuMotion() {
  ++menuMotionId;
  for (const animation of menuAnimations) animation.cancel();
  menuAnimations = [];
}
function finishMenuClose() {
  cancelMenuMotion();
  if (!menuFor) return;
  menuFor.button.setAttribute("aria-expanded", "false");
  menuFor = null;
  menu.hidden = true;
  menuEdge.hidden = true;
  // a closed menu keeps nothing it said (a name renamed since, among them)
  menu.replaceChildren();
  menu.inert = false;
  menuClosing = false;
  menu.classList.remove("agent-menu");
  menu.style.removeProperty("width");
  menu.style.removeProperty("max-height");
  edgeAgain();
}
function animateMenu(opening) {
  const current = menuParts.map(({ node }) => ({ opacity: getComputedStyle(node).opacity, transform: getComputedStyle(node).transform }));
  cancelMenuMotion();
  if (reducedMotion.matches) { if (!opening) finishMenuClose(); return; }
  const id = menuMotionId;
  // a hero's menu hangs over the rows below it: it scales, never fades, so
  // they never show through it
  const solid = (node) => node === menuFor.anchor || (node === menu && menu.classList.contains("agent-menu"));
  menuAnimations = menuParts.map(({ node, origin }, i) => node.animate(opening
    ? springFrames(t => ({ opacity: solid(node) ? 1 : Math.min(1, t), transform: `scale(${.97 + .03 * t})`, transformOrigin: origin }))
    : [{ ...current[i], transformOrigin: origin }, { opacity: solid(node) ? 1 : 0, transform: node === menuFor.anchor ? "scale(1)" : "scale(.97)", transformOrigin: origin }],
  { duration: opening ? 280 : 160, easing: opening ? "linear" : "cubic-bezier(.4, 0, 1, 1)", fill: "both" }));
  Promise.all(menuAnimations.map(a => a.finished)).then(() => {
    if (id !== menuMotionId) return;
    if (opening) cancelMenuMotion(); else finishMenuClose();
  }).catch(() => {});
}
function closeMenu(immediate = false) {
  if (!menuFor) return;
  if (immediate === true || reducedMotion.matches) return finishMenuClose();
  if (menuClosing) return;
  menuClosing = true;
  menu.inert = true;
  animateMenu(false);
}
reducedMotion.addEventListener("change", () => {
  if (reducedMotion.matches) { if (menuClosing) finishMenuClose(); else cancelMenuMotion(); }
});
// `items`: each `{icon, text, onClick}`, or an agent's `{face, text, tag?,
// current?}`: its face in the icon's place, its role a tag, and whether it
// is the one picked now.
function openMenu(button, items) {
  const again = menuFor?.button === button && !menuClosing;
  if (again) return closeMenu();
  closeMenu(true);
  // what it hangs from: an agent's hero, for its face and name; else the button
  const hero = button.closest("#chats .agent-hero");
  menuFor = { button, anchor: hero ?? button };
  menu.replaceChildren(...items.map((it) => {
    const b = el("button");
    b.type = "button";
    b.setAttribute("role", "menuitem");
    b.replaceChildren(it.face ?? icon(it.icon));
    b.append(it.face ? el("span", "name", it.text) : it.text);
    if (it.tag) b.append(el("span", "role-tag", it.tag));
    if (it.current) b.setAttribute("aria-current", "true");
    b.onclick = () => { closeMenu(); it.onClick(); };
    return b;
  }));
  button.setAttribute("aria-expanded", "true");
  const attached = !!hero;
  menu.classList.toggle("agent-menu", attached);
  menu.hidden = false;
  const r = menuFor.anchor.getBoundingClientRect();
  if (attached) {
    menu.style.width = `${r.width}px`;
    menu.style.maxHeight = `${Math.max(0, innerHeight - r.bottom - 8)}px`;
    menu.style.top = `${r.bottom - 1}px`;
    menu.style.left = `${r.left}px`;
    menuEdge.style.left = `${r.left}px`;
    menuEdge.style.top = `${r.top}px`;
    menuEdge.style.width = `${r.width}px`;
    menuEdge.style.height = `${menu.getBoundingClientRect().bottom - r.top}px`;
    menuEdge.hidden = false;
  } else {
    menu.style.top = `${Math.min(r.bottom + 4, innerHeight - menu.offsetHeight - 8)}px`;
    menu.style.left = `${Math.max(8, Math.min(r.left, innerWidth - menu.offsetWidth - 8))}px`;
  }
  menu.querySelector("button")?.focus();
  edgeAgain();
  const bounds = attached ? menuEdge.getBoundingClientRect() : menu.getBoundingClientRect();
  menuParts = (attached ? [menu, hero, menuEdge] : [menu]).map((node) => {
    const rect = node.getBoundingClientRect();
    return { node, origin: `${bounds.left + bounds.width / 2 - rect.left}px ${bounds.top + bounds.height / 2 - rect.top}px` };
  });
  animateMenu(true);
}
addEventListener("pointerdown", (e) => { if (menuFor && !menu.contains(e.target) && !menuFor.button.contains(e.target)) closeMenu(); });
addEventListener("keydown", (e) => {
  if (!menuFor || menuClosing) return;
  if (e.key === "Escape") {
    const trigger = menuFor.button;
    closeMenu();
    trigger.focus();
    e.preventDefault();
  } else if (["ArrowDown", "ArrowUp"].includes(e.key)) {
    const buttons = [...menu.querySelectorAll("button")];
    const i = buttons.indexOf(document.activeElement);
    buttons[(i + (e.key === "ArrowDown" ? 1 : -1) + buttons.length) % buttons.length]?.focus();
    e.preventDefault();
  } else if (e.key === "Tab") closeMenu();
});
addEventListener("blur", closeMenu);
addEventListener("resize", () => closeMenu(true));

const watching = { on: false, socket: null, wait: 1000, timer: null, settle: null };
const listLive = () => watching.socket?.readyState === WebSocket.OPEN;
const { renderHeading, renderChats, primaryAgent, newChatAgent, askedAgent, ownAgents, markSeen, edgeAgain, doingOf } = createChatList({
  api, ui: { $, el, patch, agentFace, mark, notice },
  data: { byName, own, chats, shown, titleOf, chatTitle: (name) => (byName(name)?.kind === "sessions" ? sessionArchive.title() : chatTitle(name)), homeMark: (f) => homeMark(f), isGroup, agentOfChat: (name) => agentOfChat(name), agentsOf,
    agents: () => state.agents, allFragments: () => state.fragments, computerFor, isGuest: () => state.guest, personId: () => state.me?.id,
    isThread: (f) => threads.isPair(f), waitingOn: (name) => threads.waitingOn(name), renderThreads: () => threads.render(),
    offers: (agent, what) => offers(agent, what), firstAgentOffer },
  selection: { current: () => state.current, page: () => state.page, getFrame: (name) => state.frames.get(name), making: () => state.making,
    onScreen: () => making.shownChat(state.making, state.current, state.page),
    reading: () => making.readChat(state.making, state.current, state.page) },
  menus: { menu, menuEdge, menuOwner: () => menuFor, openMenu, closeMenu, shareItem, archiveItem, pinItem, micItem, deleteItems },
  navigation: { newChat, rename: (name) => rename(name), openChat: pickChat, openApp, openScreen, leaveSidebar, seg },
  listLive, load, store,
});
// Continue: a conversation (an import, an archived chat) as a new chat with
// an agent of the person's choosing (continue.js)
const continuing = createContinue({
  api, ui: { el, notice },
  data: { allFragments: () => state.fragments, agents: () => state.agents, primaryAgent: () => primaryAgent(), titleOf, seg, chatBase: (agent) => chatBase(agent) },
  navigation: { openChat: pickChat, leaveSidebar }, load: () => load(), store,
});
const sessionArchive = createSessionArchive({
  api, ui: { renderHeading: () => renderHeading() },
  // the archive is this place's own, as its computer's sessions are
  data: { allFragments: () => hereFragments(), own, seg },
  selection: { getFrame: (name) => state.frames.get(name) },
  navigation: { openChat, leaveSidebar }, continuing, store, changed: () => historyPage.render(),
});

// Delegation threads: a line each over the chat an agent asked from, its
// pair chat its transcript (threads.js)
const threads = createThreads({
  $, el, patch, api, seg, avatar,
  data: { byName, own, chats, titleOf, labelOf, agentFace, ownAgents, current: () => state.current, page: () => state.page },
  navigation: { openChat: pickChat, leaveSidebar },
  rendered: () => renderChats(),
});

// The identity of the person's own agent a direct chat is with (its row's
// one agent, or the agent its label is for while its row names none:
// `agentsOf`); null for a group, or a chat with someone else's agent.
function chatAgentOf(name) {
  if (!name || isGroup(name)) return null;
  const id = agentsOf(name)[0];
  return id && state.agents.has(id) ? id : null;
}
// the agent fragment a direct chat is with (a group's agents keep names of their own)
const agentOfChat = (name) => state.agents.get(chatAgentOf(name))?.fragment ?? null;
// An agent's own chat: the one the shell made with it first, `<label>-chat`
// beside its `<label>` (defaultAgent), which Hermes' Bot Mode messages
// (images/hermes/boot/src/bots.rs, `bot_chat`) and `fragment ask` find. It
// is titled on its own, as any chat ("Your first chat": FIRST_CHAT), and
// never by its agent: the agent's name is its fragment's alone.
// `at`: of the chats it names alone (a home's first run: its own)
const agentsOwnChat = (agent, at = () => true) => chats().find((f) => own(f) && at(f.name) && labelOf(f.name) === `${labelOf(agent)}-chat`) ?? null;
const { faceControls, renderAgentFaces, renderDiagnose, agentSettings, addAgentForm, agentJson, writeAgentJson, savePick, settingLabel, modelOption } = createAgentSettings({
  api, el, seg, byName, agentFace, titleOf, agents: () => state.agents, named, rename: (name) => rename(name), retitle: (name, title) => retitle(name, title), load, nameScreen, renderNames,
  computerFor, models: () => modelsNow(), computerIs: (v) => computerIs(v), homePicker: (a, said) => homePicker(a, said), addAgent: (spec) => onboarding.addAgent(spec),
  primaryAgent: () => primaryAgent(), chats, own, me: () => state.me,
});
// what each agent's runtime offers beyond its chats (agent-runtimes.js),
// from its agent.json as Settings reads it; one read that runs alone, on
// their own computer still, goes to its own (`moveAlone`) at a load when
// none of its chats says it works or waits (none known while the list is
// not live), and one put off or failed is tried again at the next load
const toOwn = moveAlone({
  computerFor, computerOf: (agent) => computerOf(agent),
  assign: async (id, agent) => computerIs(await api("PUT", `/api/computers/${seg(id)}/agents/${seg(agent)}`, {})),
  unassign: async (id, agent) => computerIs(await api("DELETE", `/api/computers/${seg(id)}/agents/${seg(agent)}`)),
  busy: (agent) => {
    const identity = [...state.agents.values()].find((a) => a.fragment === agent)?.identity;
    const doing = identity ? doingOf(identity) : null;
    return doing === null || doing.length > 0;
  },
  wake: async (id) => computerIs(await api("POST", `/api/computers/${seg(id)}/wake`, {})),
});
const { loadRuntimes, offers, markOffer } = createRuntimes({
  agentJson: (agent) => agentJson(agent), agents: () => state.agents, own, byName,
  read: (agent, runtime) => toOwn(agent, runtime).then((moved) => moved && load().catch(() => {}), (e) => console.error("Its own computer:", agent, e.message)),
});
const { chatTitle, moveChatOf, routineChatOf, homeMark, loadHomes, homePicker, paintHomes, setHome, simplexChatOf, forgetDoors } = createAgentHomes({
  el, icon, named, actionLine, settingLabel, modelOption, savePick,
  agents: () => state.agents, chats, own, labelOf, byName, titleOf, agentsOwnChat,
  agentJson: (agent) => agentJson(agent), writeAgentJson, renderChats,
  // a connector's binding, as its owner reads it (a deleted one binds nothing)
  readDoor: (name) => api("GET", `/api/f/${seg(name)}/door`).then((r) => r.bound ?? null, (e) => (e.status === 404 ? null : Promise.reject(e))),
  onHomeChange: () => movePage.redraw(),
});

// Each time the middle column is given a view (a chat, settings, Apps,
// History, a chat being made): a launch's late answer changes the screen
// only if none was given since (launcher.js), and a chat being made shown
// there is away from then on (making.js `left`), its room hidden.
let makingRoom = null;
function newView() {
  asks.ask("view");
  unsaid();
  stepMaking({ type: "left" });
  // a notice docked in the chat left goes back to the band, or to the
  // chat opened (once the view is given: computer.js `drawDock`)
  queueMicrotask(() => renderComputer());
}
// `path`: the page of it to show (the session archive's list, or one of
// its conversations: session-archive.js), its frame sent there.
function openChat(name, push = true, path = null) {
  if (!byName(name)) return;
  newView();
  if (push) at("/");
  state.page = null;
  $("layout").classList.remove("settings-view");
  $("settings-page").hidden = true;
  leaveApps();
  leaveHistory();
  leaveSchedules();
  leaveSkills();
  leaveMove();
  $("frames").hidden = false;
  state.current = name;
  store.set(CURRENT, name);
  hideNotice();
  const made = !state.frames.has(name);
  chatFrame(name, path ?? undefined);
  const arriving = state.frames.get(name);
  if (preparing.delete(arriving)) {
    arriving.setAttribute("aria-label", titleOf(name));
    // A microphone already granted applies from navigation, never later.
    if (arriving.allow !== allowOf(name)) go(arriving, arriving.dataset.src);
  }
  // a frame shown before goes to the page asked in place of the one it
  // showed, so Back goes to the view before (History), not to that page
  if (path && !made) go(state.frames.get(name), framed(name, path), true);
  for (const [n, frame] of state.frames) {
    frame.hidden = n !== name;
    standins.sync(frame);
  }
  renderHeading();
  renderChats();
  // the ways to ask for an app ask the open chat's agent
  for (const lede of document.querySelectorAll(".app-prompts-lede")) namePromptsLede(lede);
  markSeen();
  navigated();
  // home: a first run a failed read put off goes on from here too
  if (onboarding.putOff()) resumeFirstRun();
}

// A chat the person picked (its row, a thread's, History's, an alert's, a
// notice's action): opened, and a sign they mean to use their agent, so
// their computer's start is raced (computer.js `prewake`). A chat the page
// opens on its own (as it loads, after an archive), or a framed page asks
// to open, is no sign.
function pickChat(name) {
  openChat(name);
  prewake();
}

// A chat's frame let go (the launcher's, to load it again), its stand-in
// with it.
function dropFrame(name) {
  const frame = state.frames.get(name);
  if (!frame) return;
  blockedNote(frame)?.remove();
  preparing.delete(frame);
  directFrames.delete(frame);
  standins.drop(frame);
  state.frames.delete(name);
  docks.delete(name);
}
// A successful create can start the normal sign-in while the shell reads
// the list. Only openChat, with the real row, can show the frame.
const preparing = new WeakSet();
function chatFrame(name, path = setupFor(name) ? "/?setup=1" : "/", prepare = false) {
  if (state.frames.has(name)) return;
  const direct = !prepare && canDirectChat(name, path);
  const initialSrc = direct ? `${originAt(name)}${path}` : null;
  const frame = frameOf(framed(name, path), titleOf(name), name, { lends: true, initialSrc, direct, preparingChat: prepare });
  if (prepare) {
    frame.hidden = true;
    preparing.add(frame);
  }
  $("frames").append(frame);
  state.frames.set(name, frame);
  standins.add(frame);
  standins.sync(frame);
  return frame;
}

// ---- apps: every other fragment, each a window in the viewer ----
function paneIcon(name) {
  const i = el("span", "pane-icon");
  i.replaceChildren(icon(name));
  return i;
}
const iconOf = (name) => appArt(byName(name), labelOf(name));
// An app's card: its page as the platform shot it after its last deploy
// (`GET /api/f/<name>/card`, read with this page's session and shown as a
// blob URL), shown larger over its dock icon (`showPeek`).
const cards = new Map();
// "new", "same", or "none" (no card yet)
async function loadCard(name) {
  const known = cards.get(name);
  const r = await places.read(`/api/f/${seg(name)}/card`, known ? { "if-none-match": known.etag } : {});
  if (r.status === 304) return "same";
  if (r.status === 404 && !known) return "none";
  if (!r.ok) return "same";
  const url = URL.createObjectURL(await r.blob());
  if (known) URL.revokeObjectURL(known.url);
  cards.set(name, { etag: r.headers.get("etag"), url });
  return "new";
}
// every listed app's, again after a deploy may have made one: an app with
// none yet is asked again, waiting longer each time (2 s to a minute), and
// the rest when the page comes back after a minute away. `only` (a set of
// names, after a change to the list): those, and the apps still without one.
// One whose card no shot makes (`shoots`: a members-only one of theirs) and
// that has none is asked once while its row is the same (`cardless`, its row
// as it was asked: only its 404 keeps it there), and again with the rest when
// the page comes back (an upload shows then).
const cardsLoad = { wait: 0, timer: null, at: 0 };
const cardless = new Map();
async function loadCards(only = null) {
  clearTimeout(cardsLoad.timer);
  cardsLoad.at = Date.now();
  const listed = docked();
  for (const [name, card] of cards) if (!listed.some((f) => f.name === name)) { URL.revokeObjectURL(card.url); cards.delete(name); }
  const asked = listed.filter((f) => (!only || only.has(f.name) || !cards.has(f.name)) && cardless.get(f.name) !== JSON.stringify(f));
  for (const f of asked) if (!shoots(f) && !cards.has(f.name)) cardless.set(f.name, JSON.stringify(f));
  const got = await Promise.all(asked.map(async (f) => [f, await loadCard(f.name).catch(() => "same")]));
  for (const [f, result] of got) if (result !== "none" && cardless.get(f.name) === JSON.stringify(f)) cardless.delete(f.name);
  if (got.some(([, result]) => result === "new")) renderApps();
  if (got.some(([f, result]) => result === "none" && shoots(f)) && cardsLoad.wait < 60_000) {
    cardsLoad.wait = Math.min(60_000, cardsLoad.wait ? cardsLoad.wait * 2 : 2_000);
    cardsLoad.timer = setTimeout(() => loadCards().catch(() => {}), cardsLoad.wait);
  }
}
addEventListener("focus", () => {
  if (Date.now() - cardsLoad.at <= 60_000) return;
  cardless.clear();
  loadCards().catch(() => {});
});
// a pointer over an app's row in the dock shows its card larger: beside
// the desktop where there is room, else above the row
const peek = el("div", "card-peek");
peek.hidden = true;
peek.setAttribute("aria-hidden", "true");
peek.append(el("img"));
document.body.append(peek);
function showPeek(row, name) {
  const card = cards.get(name);
  if (!card) return;
  peek.firstChild.src = card.url;
  peek.hidden = false;
  const r = row.getBoundingClientRect();
  const [w, h] = [peek.offsetWidth, peek.offsetHeight];
  const beside = r.left - w - 12 >= 8;
  peek.style.left = `${beside ? r.left - w - 12 : Math.max(8, Math.min(r.left + r.width / 2 - w / 2, innerWidth - w - 8))}px`;
  peek.style.top = `${beside ? Math.max(8, Math.min(r.top + r.height / 2 - h / 2, innerHeight - h - 8)) : Math.max(8, r.top - h - 12)}px`;
}
const hidePeek = () => { peek.hidden = true; };
// what a role lets them do, said under one shared with them (the Apps page's words)
const ROLE_SAID = { public: "Can view", viewer: "Can view", editor: "Can edit" };
// The desktop's dock: the person's apps (their list's, less the archived),
// a row each of its icon and title, one shared with them saying their role
// there, and its settings (the Apps page, at its row); then, for a seat,
// Add (how to ask for one: `showPrompts`). The search at its foot hides the
// rows whose title lacks a word of it (`findApps`); one they took off the
// dock is drawn only while a search finds it (`offDockFound`), saying so,
// so with no search the dock holds what it shows. Add stays, the last row,
// under a search that found none.
function renderApps() {
  hidePeek();
  const rows = [...docked(), ...offDockFound()].map((f) => {
    const key = `app:${f.name}`;
    const title = titleOf(f.name);
    const off = f.dock === false;
    const row = el("div", `dock-app${off ? " off-dock" : ""}${viewer.keys.includes(key) ? " open" : ""}`);
    row.dataset.key = key;
    row.dataset.role = f.role;
    row.title = own(f) ? title : `${title} (${f.role})`;
    // as the search shows it now, so a row the same as one shown keeps
    // that element (`patch`), its focus too
    row.hidden = !finds(title);
    row.classList.toggle("picked", key === picked);
    const go = el("button", "dock-open");
    go.type = "button";
    const art = el("span", "dock-art");
    art.append(iconOf(f.name));
    const words = el("span", "dock-words");
    words.append(el("span", "label", title));
    const meta = [own(f) ? "" : ROLE_SAID[f.role] ?? f.role, off ? "Hidden from dock" : ""].filter(Boolean).join(" · ");
    if (meta) words.append(el("span", "dock-meta", meta));
    go.append(art, words);
    const settings = el("button", "icon-button dock-settings");
    settings.type = "button";
    settings.title = "Settings";
    settings.setAttribute("aria-label", `Settings for ${title}`);
    settings.append(icon("settings"));
    settings.onclick = (e) => { e.stopPropagation(); appSettings(f.name); };
    row.append(go, settings);
    // the row's, so a press anywhere on it but its settings opens it
    row.onclick = () => openDocked(f.name);
    row.onpointerenter = (e) => { if (e.pointerType !== "touch") showPeek(row, f.name); };
    row.onpointerleave = hidePeek;
    return row;
  });
  if (!state.guest) {
    const add = el("div", "dock-app dock-add");
    add.id = "add-app";
    add.title = "Ask for an app";
    add.dataset.key = "prompts";
    add.classList.toggle("picked", picked === "prompts");
    const go = el("button", "dock-open");
    go.type = "button";
    const art = el("span", "dock-art");
    art.replaceChildren(icon("plus"));
    const words = el("span", "dock-words");
    words.append(el("span", "label", "Add an app"));
    go.append(art, words);
    add.append(go);
    add.onclick = () => { hidePeek(); closeFind(); showPrompts(); leaveSidebar(); };
    rows.push(add);
  }
  patch($("apps"), rows);
  // its search stays while they have any app, one off the dock too (a
  // guest's alone, with no Add, is found only by it)
  $("desktop-dock").hidden = !rows.length && !shown(apps()).length;
  findApps();
}
// ---- the dock's search: its words, each in a row's title, any case and
// accent; Enter opens the row picked (the first app shown, or a row Up and
// Down moved to: none, with no app found); Escape empties it, then leaves it. With windows open, the
// list shows over them while it is in use (`finding`): from a press or
// focus on the field until an app opens, Escape, or a press or focus
// elsewhere (a window's frame) ----
const fold = (s) => s.normalize("NFD").replace(/\p{M}/gu, "").toLowerCase();
const findQuery = () => $("apps-find").value.trim();
const finds = (title, q = findQuery()) => fold(q).split(/\s+/).filter(Boolean).every((w) => fold(title).includes(w));
// the apps they took off the dock that a search finds: none with no search
const offDockFound = (q = findQuery()) => (q ? shown(apps()).filter((f) => f.dock === false && finds(titleOf(f.name), q)) : []);
let picked = null;
function findApps() {
  const q = findQuery();
  // the apps off the dock it finds drawn, and no other (renderApps draws
  // them, then asks here again)
  const drawn = [...$("apps").querySelectorAll(":scope > .off-dock")].map((row) => row.dataset.key);
  if (JSON.stringify(drawn) !== JSON.stringify(offDockFound(q).map((f) => `app:${f.name}`))) return renderApps();
  const rows = [...$("apps").children];
  for (const row of rows) if (row.id !== "add-app") row.hidden = !finds(row.querySelector(".label").textContent, q);
  const shown = rows.filter((row) => !row.hidden);
  const found = shown.filter((row) => row.id !== "add-app");
  // a search picks its first app, Up and Down another row
  if (!shown.some((row) => row.dataset.key === picked)) picked = q ? found[0]?.dataset.key ?? null : null;
  for (const row of rows) row.classList.toggle("picked", row.dataset.key === picked);
  const none = $("apps-none");
  none.textContent = q && !found.length ? `No apps match “${q}”.` : "";
  none.hidden = !none.textContent;
  $("apps-find-clear").hidden = !$("apps-find").value;
}
function finding(on) {
  $("desktop-dock").classList.toggle("finding", on);
  fitFind();
}
// The list over the windows fits in the desktop above the search, however
// short it is (a phone's keyboard up), its rows scrolling in that room.
function fitFind() {
  const dock = $("desktop-dock");
  if (!dock.classList.contains("finding")) return;
  const room = dock.getBoundingClientRect().top - $("viewer").getBoundingClientRect().top - 16;
  dock.style.setProperty("--find-room", `${Math.max(0, Math.round(room))}px`);
}
function closeFind() {
  const input = $("apps-find");
  if (input.value) {
    input.value = "";
    findApps();
  }
  finding(false);
  if (document.activeElement === input) input.blur();
}
function openDocked(name) {
  hidePeek();
  closeFind();
  openApp(name);
}
// an app's settings: its row on the Apps page (a brain's, on Brains),
// opened to its icon, name and dock
function appSettings(name) {
  hidePeek();
  closeFind();
  if (layout.narrow) layout.hide("right");
  openShelf(shelfOf(byName(name) ?? {}) === "brains" ? "Brains" : "Apps", true, name);
}
{
  const input = $("apps-find");
  // a new search picks its first app again
  input.oninput = () => { picked = null; finding(true); findApps(); };
  input.onfocus = () => finding(true);
  input.onpointerdown = () => finding(true);
  input.onkeydown = (e) => {
    if (e.key === "Escape") {
      e.preventDefault();
      e.stopPropagation();
      if (input.value) {
        input.value = "";
        findApps();
      } else closeFind();
    } else if (e.key === "ArrowDown" || e.key === "ArrowUp") {
      e.preventDefault();
      finding(true);
      const shown = [...$("apps").children].filter((row) => !row.hidden);
      if (!shown.length) return;
      const i = shown.findIndex((row) => row.dataset.key === picked);
      const next = i < 0 ? (e.key === "ArrowDown" ? 0 : shown.length - 1) : (i + (e.key === "ArrowDown" ? 1 : -1) + shown.length) % shown.length;
      picked = shown[next].dataset.key;
      findApps();
      shown[next].scrollIntoView({ block: "nearest" });
    }
  };
  $("apps-find-form").onsubmit = (e) => {
    e.preventDefault();
    [...$("apps").children].find((row) => !row.hidden && row.dataset.key === picked)?.click();
  };
  $("apps-find-clear").onclick = () => {
    input.value = "";
    findApps();
    input.focus();
  };
  addEventListener("pointerdown", (e) => { if (!$("desktop-dock").contains(e.target)) finding(false); }, true);
  // focus gone into a window's frame, or out of the page
  addEventListener("blur", () => finding(false));
  // Escape on a row leaves the search as on its field; focus moved out of
  // the dock (Tab, Shift+Tab) closes its list
  $("desktop-dock").addEventListener("keydown", (e) => {
    if (e.key !== "Escape" || e.target === input || !$("desktop-dock").classList.contains("finding")) return;
    e.preventDefault();
    e.stopPropagation();
    closeFind();
  });
  $("desktop-dock").addEventListener("focusout", (e) => { if (e.relatedTarget && !$("desktop-dock").contains(e.relatedTarget)) finding(false); });
  addEventListener("resize", fitFind);
  visualViewport?.addEventListener("resize", fitFind);
}
// An app's window, at `path` (a link's, from a chat). One its row has not
// reached yet (an agent's app, just made) opens all the same, by its name:
// the mint signs it in, or its frame says why not. Already open, it shows
// the page asked for.
function openApp(name, path = "/") {
  const f = byName(name);
  const shown = document.querySelector(`#stack .pane[data-key="${CSS.escape(`app:${name}`)}"] iframe`);
  if (shown && path !== "/") go(shown, framed(name, path));
  const frame = named(frameOf(framed(name, path), titleOf(name), name, { lends: true }), name, (t) => t, "aria-label");
  const status = el("span", "pane-sharing");
  status.dataset.fragment = name;
  if (f) status.append(...badges(f));
  show({
    key: `app:${name}`, title: titleOf(name), subtitle: !f || own(f) ? undefined : f.role, icon: iconOf(name), body: frame, status,
    actions: windowActions(name, frame, path, () => show({ key: `tree:${name}`, title: titleOf(name), subtitle: "files", icon: paneIcon("folder"), body: filesFrame(name), actions: windowActions(name, null, "/__files") })),
  });
  navigated();
}

// A fragment's files (its `__files` view) as a pane's frame, at `folder`
// (`skills/`: the view opens a folder its hash names) or its own first page.
const filesAt = (folder) => (folder ? `/__files#/${folder.split("/").map(encodeURIComponent).join("/")}` : "/__files");
const filesFrame = (name, folder = "") => named(frameOf(framed(name, filesAt(folder)), `${titleOf(name)} files`, name), name, (t) => `${t} files`, "aria-label");
// A fragment's files in a window, at `folder` (an agent's `skills/`, from
// Settings): one open already goes there.
function openFiles(name, folder = "") {
  const shown = document.querySelector(`#stack .pane[data-key="${CSS.escape(`tree:${name}`)}"] iframe`);
  if (shown) go(shown, framed(name, filesAt(folder)));
  show({ key: `tree:${name}`, title: titleOf(name), subtitle: "files", icon: paneIcon("folder"), body: filesFrame(name, folder), actions: windowActions(name, null, filesAt(folder)) });
  navigated();
}

// A fragment window's actions, its app's or its files' (FIN-372: the files
// view has the window's too): Share (its owner), Comments (an app's),
// Reload, and More, which holds the rest, its files (`files`, but on the
// files pane itself) and a tab of its own first. `frame`, the pane's frame
// (its files', when none: found when asked).
// An app window's comments (comments.js), made the first time a window asks
let comments = null;
// The person's agent a comment on `app` may be sent to (comments.js, Send
// to): one of theirs in the app, else their main agent, when they may edit
// it and the agent has its own chat; none otherwise.
function commentAgent(app) {
  const f = byName(app);
  if (!f || !["owner", "editor"].includes(f.role)) return null;
  const mine = [...state.agents.values()].filter((a) => own(byName(a.fragment) ?? {}));
  const agent = mine.find((a) => (f.agents ?? []).includes(a.identity)) ?? primaryAgent();
  const chat = agent?.fragment && agentsOwnChat(agent.fragment);
  return chat ? { identity: agent.identity, title: titleOf(agent.fragment), chat: chat.name } : null;
}
const commentsOf = () => (comments ??= createComments({ api, el, icon, byName, originOf, personId: () => state.me?.id, notice, agentFor: commentAgent, titleOf }));
function windowActions(name, frame, path, files) {
  const f = byName(name);
  // its own URL, for a tab of its own or the clipboard
  const at = originOf(name).then((o) => `${o}${path}`);
  at.catch(() => {});
  const shown = () => frame || document.querySelector(`#stack .pane[data-key="${CSS.escape(`tree:${name}`)}"] iframe`);
  return [
    ...(f && own(f) ? [{ icon: "share", title: "Share…", onClick: () => share(name) }] : []),
    // comments on its pages: an app's (or a brain's) window, to its members
    ...(files && f && ["app", "brain"].includes(f.kind ?? "app") ? [{ icon: "comment", title: "Comments", onClick: (e) => commentsOf().toggle(name, shown(), e.currentTarget), setup: (b) => commentsOf().menuOn(b, name, shown) }] : []),
    { icon: "reload", title: "Reload", onClick: () => shown() && go(shown(), framed(name, path)) },
    {
      icon: "more", title: "More", onClick: (e) => openMenu(e.currentTarget, [
        ...(files ? [{ icon: "folder", text: "Files", onClick: files }] : []),
        { icon: "external", text: "Open in a new tab", onClick: () => window.open(atItsPlace(name, `/auth/fragment?name=${encodeURIComponent(name)}&return=${encodeURIComponent(path)}`), "_blank", "noopener") },
        { icon: "link", text: "Copy link", onClick: () => at.then((u) => navigator.clipboard.writeText(u)).catch((err) => notice("The link was not copied", err.message)) },
        // an app's, on a phone: never its files', which are the same app's
        ...(onPhone && files ? [{ icon: "addPhone", text: "Add to phone", onClick: () => addApp(titleOf(name), appArt(f, labelOf(name)), () => window.open(atItsPlace(name, `/auth/fragment?name=${encodeURIComponent(name)}&return=${encodeURIComponent("/__add")}`), "_blank", "noopener")) }] : []),
        // someone else's: who else is in it, and leaving it
        ...(f && !own(f) ? [shareItem(name)] : []),
        ...(f && (own(f) || f.role === "editor") ? [{ icon: "image", text: "Icon…", onClick: () => openIconSheet(iconHelpers, name, titleOf(name), byName(name)) }] : []),
        ...micItem(name),
        ...(f ? [archiveItem(name)] : []),
      ]),
    },
  ];
}

// the icon sheet's (app-icon.js): the list again, which takes a new icon to the dock
const iconHelpers = { api, reload: () => load() };

// the microphone lent by the person's yes: shown only while it is, the
// item takes it back (one yes for every release chat, so a chat's says so)
function micItem(name) {
  const f = byName(name);
  if (!f?.microphone) return [];
  return [{ icon: "mic", text: f.chatRelease ? "Turn off microphone (all chats)" : "Turn off microphone", onClick: () => setMicrophone(name, false) }];
}
async function setMicrophone(name, microphone) {
  try {
    await api("PUT", `/api/fragments/${seg(name)}/microphone`, { microphone });
    await load();
  } catch (e) {
    notice("The microphone was not turned off", e.message);
  }
}

// ---- archiving: the person's own view (their list's row), not the fragment's ----
// Pinned, a chat heads its section of the sidebar (Paul, 2026-10-31), and
// an agent heads the sidebar (chat-list.js `pinnedAgentsFirst`): the
// person's own view of it, as archiving is (`PUT …/pinned`).
function pinItem(name, pin = "Pin") {
  const pinned = !!byName(name)?.pinned;
  return { icon: "pin", text: pinned ? "Unpin" : pin, onClick: () => setPinned(name, !pinned) };
}
async function setPinned(name, pinned) {
  try {
    await api("PUT", `/api/fragments/${seg(name)}/pinned`, { pinned });
    await load();
  } catch (e) {
    notice(pinned ? "It was not pinned" : "It was not unpinned", e.message);
  }
}
// ---- deleting a chat (FIN-722): the owner's `DELETE /api/f/{name}`, gone
// for everyone in it. Offered on a chat of theirs alone, never one someone
// shared with them, nor one an agent of theirs needs: its own chat
// (`agentsOwnChat`), a connector's (`connectorLabel`'s, its door's:
// Settings removes it), or any chat with reach (its row's `sharing.reach`:
// it holds a key or is bound as a door, whatever its label; the Apps page
// and Settings manage those), nor an agents' pair chat (`threads.isPair`,
// which the list never shows). An agent's home is one of those (connections.js
// `homeChatOf`), so this is known from the list alone, before any door is
// read. Asked once more in the shell's dialog, which names it, and asked
// again as it is confirmed (`may`: Settings' Remove of a connector whose
// way in is off, which asks whether it is theirs still: connections.js
// `offRow`). ----
function deleteItems(name) {
  const f = byName(name);
  if (!f || f.kind !== "chat" || !own(f) || f.sharing?.reach === true || DOOR_CHAT.test(labelOf(name)) || threads.isPair(f)) return [];
  if (state.fragments.some((a) => a.kind === "agent" && own(a) && agentsOwnChat(a.name)?.name === name)) return [];
  return [{ icon: "trash", text: "Delete…", onClick: () => askDelete(name) }];
}
const deleteDialog = $("delete-chat-dialog");
// the chat whose delete is on its way: until it answers, the dialog stays
let deleting = null;
// its place when Delete was asked (`places.held`): the delete goes there, or nowhere
let deleteAt = null;
// whether it may be deleted still, asked as it is confirmed
let deleteMay = () => false;
function askDelete(name, may = () => deleteItems(name).length > 0) {
  if (deleting) return;
  deleteDialog.dataset.fragment = name;
  deleteAt = places.held(name);
  deleteMay = may;
  named($("delete-chat-title"), name, (t) => `Delete ${t}?`);
  $("delete-chat-error").hidden = true;
  $("delete-chat-go").textContent = "Delete";
  deleteDialog.showModal();
  $("delete-chat-cancel").focus();
}
$("delete-chat-cancel").onclick = () => { if (!deleting) deleteDialog.close(); };
deleteDialog.addEventListener("cancel", (e) => { if (deleting) e.preventDefault(); });
$("delete-chat-form").onsubmit = async (e) => {
  e.preventDefault();
  const name = deleteDialog.dataset.fragment;
  const at = deleteAt;
  if (!name || !at || deleting) return;
  // gone from there meanwhile (its name another place's now): nothing to delete
  if (!at.holds() || !deleteMay()) return deleteDialog.close();
  deleting = name;
  for (const id of ["delete-chat-go", "delete-chat-cancel"]) $(id).disabled = true;
  $("delete-chat-go").textContent = "Deleting…";
  $("delete-chat-error").hidden = true;
  try {
    await at.api("DELETE", `/api/f/${seg(name)}`);
  } catch (err) {
    $("delete-chat-error").textContent = err.message;
    $("delete-chat-error").hidden = false;
    $("delete-chat-go").textContent = "Delete";
    return;
  } finally {
    deleting = null;
    for (const id of ["delete-chat-go", "delete-chat-cancel"]) $(id).disabled = false;
  }
  deleteDialog.close();
  // the open chat, deleted, gives its place to another the list shows: the
  // newest shown, else the newest archived one; never an agents' pair chat,
  // which has no row
  const others = chats().filter((f) => f.name !== name && !threads.isPair(f));
  const newest = (list) => [...list].sort(newestChat)[0];
  const next = (newest(shown(others)) ?? newest(others))?.name ?? null;
  if (state.current === name) {
    if (next && !state.page) openChat(next);
    else {
      state.current = next;
      store.set(CURRENT, next);
    }
  }
  dropFrame(name);
  await load().catch(() => {});
};
function archiveItem(name) {
  const archived = !!byName(name)?.archived;
  return { icon: "archive", text: archived ? "Unarchive" : "Archive", onClick: () => setArchived(name, !archived) };
}
async function setArchived(name, archived) {
  try {
    await api("PUT", `/api/fragments/${seg(name)}/archived`, { archived });
    await load();
    // the open chat, archived, gives the middle column to another
    const next = shown(chats()).find((f) => f.name !== name);
    if (archived && state.current === name && !state.page && next) openChat(next.name);
  } catch (e) {
    notice(archived ? "It was not archived" : "It was not unarchived", e.message);
  }
}
// A frame asks for a page as a window (`{fragment: KIND.open, url}`): a file of
// its own origin (a fragment's file viewer) opens as a file's window; a page
// of another fragment of this deployment (a link in a chat: "Open"), as that
// fragment's window beside the chat, signed in by the mint as its row's is.
// Anything else opens nothing: the frame names a URL, the shell decides
// whether it is a fragment's (`fragmentAt`).
addEventListener("message", async (e) => {
  const ask = e.data;
  if (ask?.fragment !== KIND.open || typeof ask.url !== "string") return;
  const from = [...document.querySelectorAll("iframe")].find((f) => f.contentWindow === e.source);
  if (!from) return;
  let url;
  try {
    url = new URL(ask.url, e.origin);
  } catch {
    return;
  }
  if (url.origin === e.origin) {
    const path = url.searchParams.get("path") || String(ask.title || "");
    const frame = el("iframe");
    frame.src = url.href;
    frame.setAttribute("aria-label", path);
    show({ key: `file:${url.href}`, title: path.split("/").pop(), icon: paneIcon("folder"), body: frame });
    return;
  }
  const sender = from.dataset.fragment;
  if (!sender || !byName(sender)) return;
  let origin;
  try {
    origin = await originOf(sender);
  } catch {
    return;
  }
  // the page in the frame is still its fragment's own
  if (e.origin !== origin || from.contentWindow !== e.source) return;
  const name = fragmentAt(url, sender, origin);
  if (!name) return;
  // a page's ask, which it may send on its own: no sign of the person's
  if (isChat(name)) openChat(name);
  else openApp(name, `${url.pathname}${url.search}${url.hash}`);
});
// A page an action's answer names (FIN-458: an invite's app, a checkout),
// an http(s) address alone. One of this deployment's fragments (its host
// `ORIGIN`'s) opens here as its row would if their list has it, else
// nothing does: its caller asks after the read that follows the action,
// and `load` lets the newest read to land win, so the list it reads then
// was read after the answer. Any other address, this page goes to.
// A public, read-only fragment (the deployment's changelog), read as a
// stranger (`openChangelog`): in the viewer only in a credentialless frame,
// which sends none of the person's cookies (a session of theirs on it,
// a frame's or a tab's) and changes none, never through `/auth/frame`; where
// the browser has no such frame, in a tab of its own instead.
// A frame of the same fragment open beside it (its app or its files, signed
// in) is one origin with it, which its page could reach into: a tab then
// too; and one opened after closes it (`frameOf`).
function openPublicFragment(href, title = "What’s new") {
  const name = fragmentOfUrl(new URL(href, location.href));
  const beside = !!name && [...document.querySelectorAll("iframe[data-fragment]")].some((f) => f.dataset.fragment === name);
  openChangelog(href, { beside, frame: (url) => framePublic(url, title, name), tab: (url) => window.open(url, "_blank", "noopener,noreferrer") });
}
function framePublic(href, title, name) {
  const key = "public:changelog";
  const shown = document.querySelector(`#stack .pane[data-key="${CSS.escape(key)}"] iframe`);
  if (shown) {
    shown.dataset.src = href;
    shown.dataset.changelog = name ?? "";
    shown.src = href;
    show({ key, title });
    navigated();
    return;
  }
  const frame = frameOf(href, title);
  // set before it is shown, so its first load is credentialless too
  frame.credentialless = true;
  frame.dataset.changelog = name ?? "";
  show({
    key,
    title,
    icon: paneIcon("inbox"),
    body: frame,
    persist: false,
    actions: [
      {
        icon: "reload",
        title: "Reload",
        onClick: () => {
          const f = document.querySelector(`#stack .pane[data-key="${CSS.escape(key)}"] iframe`) || frame;
          const target = f.dataset.src || href;
          // Assigning an identical URL that carries a #hash is a browser no-op;
          // reset through about:blank so Reload always fetches fresh entries.
          f.src = "about:blank";
          requestAnimationFrame(() => { f.src = target; });
        },
      },
      { icon: "external", title: "Open in a new tab", onClick: () => { const f = document.querySelector(`#stack .pane[data-key="${CSS.escape(key)}"] iframe`) || frame; window.open(f.dataset.src || href, "_blank", "noopener,noreferrer"); } },
    ],
  });
  navigated();
}

// The fragment `url` is a page of on this deployment (its host `ORIGIN`'s),
// or none.
function fragmentOfUrl(url) {
  const [before, after] = ORIGIN.split("{name}");
  const name = url.origin.startsWith(before) && url.origin.endsWith(after) ? url.origin.slice(before.length, url.origin.length - after.length) : null;
  return name && FRAGMENT_NAME.test(name) ? name : null;
}

// Whether `url` is hosted on this deployment's fragment origin (`ORIGIN`),
// so framing it inside the viewer won't be blocked by another deployment's
// `frame-ancestors` policy.
function isLocalFragmentUrl(url) {
  const [before, after] = ORIGIN.split("{name}");
  return Boolean(before && after && url.origin.startsWith(before) && url.origin.endsWith(after) && url.origin.length > before.length + after.length);
}

// Intercept notice links the shell can open natively: in-app `/settings#…`
// anchors first, then a local changelog fragment on this deployment (framed
// anonymously in the desktop viewer). External changelog URLs return false
// so they open cleanly in a new tab instead of hitting cross-deployment CSP.
function openNoticeLink(href) {
  let url;
  try {
    url = new URL(href, location.href);
  } catch {
    return false;
  }
  if (url.origin === location.origin && url.pathname === SETTINGS) {
    const hash = url.hash.slice(1);
    openSettings()
      .then(() => { if (hash) document.getElementById(hash)?.scrollIntoView?.({ behavior: "smooth", block: "start" }); })
      .catch((e) => notice("Settings did not open", e.message));
    leaveSidebar();
    return true;
  }
  if (state.changelog) {
    try {
      const logUrl = new URL(state.changelog, location.href);
      const prefix = logUrl.pathname.replace(/\/+$/, "");
      const pathOk = !prefix || url.pathname === prefix || url.pathname.startsWith(`${prefix}/`);
      if (url.origin === logUrl.origin && pathOk && isLocalFragmentUrl(url)) {
        openPublicFragment(url.href, "What’s new");
        leaveSidebar();
        return true;
      }
    } catch {}
  }
  return false;
}

function openPage(href) {
  let url;
  try {
    url = new URL(href, location.href);
  } catch {
    return;
  }
  if (url.protocol !== "https:" && url.protocol !== "http:") return;
  const [before, after] = ORIGIN.split("{name}");
  const name = url.origin.startsWith(before) && url.origin.endsWith(after) ? url.origin.slice(before.length, url.origin.length - after.length) : null;
  if (!name || !FRAGMENT_NAME.test(name)) return location.assign(url.href);
  if (!byName(name)) return;
  if (isChat(name)) pickChat(name);
  else openApp(name, `${url.pathname}${url.search}${url.hash}`);
}
// A fragment's name, when `url` is a page of one on this deployment: its
// host is the asking fragment's (`sender`, at `origin`, its status's
// canonical URL) with another fragment's name in its place (a branch's mark
// and the zone, the scheme and the port all the same). Else null.
const FRAGMENT_NAME = /^[a-z0-9](?:-?[a-z0-9])*--[a-km-np-z2-9]{4}$/;
function fragmentAt(url, sender, origin) {
  const own = new URL(origin);
  if (!own.hostname.startsWith(sender) || url.protocol !== own.protocol || url.port !== own.port || url.username || url.password) return null;
  const tail = own.hostname.slice(sender.length);
  if (!url.hostname.endsWith(tail)) return null;
  const name = url.hostname.slice(0, url.hostname.length - tail.length);
  return FRAGMENT_NAME.test(name) ? name : null;
}

// ---- an answer for the computer (docs/bridge.md, "An answer for the
// computer"): a card's option its agent's runtime takes on its computer
// alone, never in a record (a sign-in's code), handed by the chat's page.
// Taken only from a frame of the person's own fragment, for an agent of
// their own computer (computer-answer.js); handed to that computer's `/answer/` page, framed
// unseen through a port ticket (its owner's alone) and dropped once it
// answered; what came of it told to the chat. Never kept. ----
const COMPUTER_ANSWER_WAIT_MS = 90_000;
addEventListener("message", async (event) => {
  const d = event.data;
  if (d?.fragment !== KIND.cardToComputer || typeof d.nonce !== "string" || typeof d.value !== "string") return;
  const frame = [...document.querySelectorAll("iframe[data-fragment]")].find((f) => f.contentWindow === event.source);
  const name = frame?.dataset.fragment;
  let origin = null;
  if (name && byName(name)?.role === "owner") {
    try {
      origin = await originOf(name);
    } catch {
      return;
    }
  }
  const on = computerFor(state.agents.get(d.agent)?.fragment);
  const to = answerTo({ frame: name, role: name && byName(name)?.role, origin, sentFrom: event.origin, agent: d.agent, agents: state.agents, computer: on });
  if (!to || frame.contentWindow !== event.source) return;
  const reply = (ok, error) => event.source.postMessage({ fragment: KIND.computerAnswered, nonce: d.nonce, ok, ...(error ? { error } : {}) }, origin);
  if (to.refused) return reply(false, to.refused);
  const agent = to.agent;
  let ticket;
  try {
    ticket = await api("POST", `/api/computers/${seg(on.computer)}/ports/6080/ticket`, { path: `/answer/?agent=${encodeURIComponent(agent)}` });
  } catch {
    return reply(false, "Your computer could not be reached: try again.");
  }
  const port = document.createElement("iframe");
  port.hidden = true;
  port.setAttribute("aria-hidden", "true");
  port.title = "An answer for your computer";
  const portOrigin = new URL(ticket.url).origin;
  let timer = 0;
  const heard = (e) => {
    const m = e.data;
    if (e.source !== port.contentWindow || e.origin !== portOrigin || m?.agent !== agent) return;
    if (m.fragment === KIND.computerReady) {
      port.contentWindow.postMessage({ fragment: KIND.cardToComputer, agent, turn: d.turn, prompt: d.prompt, option: d.option, value: d.value, nonce: d.nonce }, portOrigin);
    } else if (m.fragment === KIND.computerAnswered && m.nonce === d.nonce) {
      finish(m.ok === true, typeof m.error === "string" ? m.error : undefined);
    }
  };
  const finish = (ok, error) => {
    removeEventListener("message", heard);
    clearTimeout(timer);
    port.remove();
    reply(ok, error);
  };
  addEventListener("message", heard);
  // a computer asleep wakes for its port, which takes a while; one that
  // never answers is said so
  timer = setTimeout(() => finish(false, "Your computer didn't answer: try again."), COMPUTER_ANSWER_WAIT_MS);
  port.src = ticket.url;
  document.body.append(port);
});

// ---- an agent's screen: its own desktop, a port of its computer's own
// origin, through a ticket that lands on the agent's page (docs/computers.md, Ports) ----
async function openScreen(agent) {
  const on = computerFor(agent);
  if (!on || !agent) return;
  try {
    const t = await api("POST", `/api/computers/${seg(on.computer)}/ports/6080/ticket`, { path: `/?agent=${encodeURIComponent(agent)}` });
    const frame = frameOf(t.url, `${titleOf(agent)}'s screen`);
    frame.dataset.screen = agent;
    frame.addEventListener("load", () => nameScreen(frame));
    show({ key: `screen:${agent}`, title: titleOf(agent), subtitle: "screen", icon: paneIcon("screen"), body: frame, persist: false });
  } catch (e) {
    notice("Its screen did not open", e.message);
  }
}
// Whose screen it is, by the agent's name as the person's list says it now
// (its fragment's title): its window's, and its page's, told at the port's
// own origin as it loads and again on a rename (`{fragment: KIND.screen,
// agent, name}`; docs/computers.md, Ports). Its computer knows the agent by
// its label alone, which is no name.
function nameScreen(frame) {
  const agent = frame.dataset.screen;
  frame.setAttribute("aria-label", `${titleOf(agent)}'s screen`);
  const title = frame.closest(".pane")?.querySelector(".pane-title");
  if (title) title.textContent = titleOf(agent);
  try {
    frame.contentWindow?.postMessage({ fragment: KIND.screen, agent, name: titleOf(agent) }, new URL(frame.dataset.src).origin);
  } catch {}
}

// The person at the shell, told to the agents' screens on view, so one
// beside what they work in keeps streaming (screen-active.js): a key, a
// press, the pointer or a touch while the page is in sight.
const screensActive = screenActive({
  now: () => Date.now(),
  frames: () => [...document.querySelectorAll("iframe[data-screen]")].filter((f) => f.checkVisibility()),
  tell: (frame) => frame.contentWindow?.postMessage({ fragment: KIND.screen, agent: frame.dataset.screen, active: true }, new URL(frame.dataset.src).origin),
});
for (const type of ["pointerdown", "pointermove", "keydown", "wheel", "touchstart"]) addEventListener(type, () => document.hidden || screensActive(), { capture: true, passive: true });

const { pressSetup, openSetup } = createConnectorSetup({ el, named, frameOf });
// an agent's SimpleX on its computer, where its computer keeps it, as a row
// of Settings' SimpleX (`computerRow`); the connectors' sections, each
// agent's Telegram and SimpleX
const { computerRow, computerKey, nameSimplex } = createSimplex({
  api, el, actionLine, named, seg, computer: () => state.computer,
  titleOf, frameOf, pressSetup, openSetup, simplexChatOf, openChat, notice, setHome, markOffer, refresh: () => refreshConnectors(),
});
const { telegramSection, slackSection, simplexSection, refreshConnectors, readConnectors } = createConnectors({
  api, el, section, actionLine, named, seg, computerAgents, fragments: () => state.fragments, listed: () => !reads.listFailed, own,
  labelOf, connectorLabel, markOffer, framed, frameOf, originAt, pressSetup, openSetup, openChat, notice, load, titleOf, computerRow, computerKey,
  removeChat: (name) => askDelete(name, () => own(byName(name) ?? {})),
  doorsRead: () => (forgetDoors(), renderChats()),
  messengers: () => state.me?.messengers,
});
// Their seat as an action answered it (Billing's sleep choice, #609's
// review): Settings' SimpleX follows it at once.
function seatIs(seat) {
  state.seat = seat;
  refreshConnectors();
}

// ---- making the agent: its fragment, its computer, its chat (decision 10, 16) ----
// A label from a name, short enough that with freeLabel's `-<n>` and a
// chat's `-chat` its address fits any deployment's hosts (docs/api.md,
// Names: every deployment leaves 39 bytes for labels); never ending in a
// dash.
const LABEL_ROOM = 39;
const slug = (s) => s.toLowerCase().normalize("NFKD").replace(/[^a-z0-9]+/g, "-").replace(/^-+/, "").slice(0, LABEL_ROOM - "-99-chat".length).replace(/-+$/, "") || "agent";
function freeLabel(base) {
  const taken = new Set(state.fragments.map((f) => labelOf(f.name)));
  for (let i = 1; ; i++) {
    const l = i === 1 ? base : `${base}-${i}`;
    // an agent's chats are its label's: none an earlier agent left is taken over
    if (!taken.has(l) && !taken.has(`${l}-chat`) && !taken.has(`${l}-simplex`)) return l;
  }
}
// ---- another chat with an agent: a fresh start (its context is the chat's:
// a runtime keys an agent's session by its chat), titled from its first
// message unless renamed. Its own chat (`<label>-chat`) stays its own. ----
const UNTITLED = "New chat";
// a title from a first message, as finite-mono's: at most 48 characters (the rename field's)
const TITLE_MAX_CHARS = 48;
// A chat's label: its agent's, `-chat` and a number (`maple-chat-2`), short
// enough for any deployment's hosts with four digits' room.
// an agent's chats' label, before freeLabel numbers it (Continue's names
// add a hash to it: continue.js)
const chatBase = (agent) => `${labelOf(agent).slice(0, LABEL_ROOM - "-chat-9999".length).replace(/-+$/, "")}-chat`;
const chatLabel = (agent) => freeLabel(chatBase(agent));
// A connector's label, its agent's and the door's (`maple-telegram`), free.
function connectorLabel(agent, door) {
  return freeLabel(`${labelOf(agent).slice(0, LABEL_ROOM - `-${door}-9999`.length).replace(/-+$/, "")}-${door}`);
}
// An untitled chat with only this agent that no one has said anything in
// yet is the one to open again, not another.
const blank = (identity) => chats().find((f) => own(f) && !f.archived && f.title === UNTITLED && !f.preview && agentsOf(f.name).length === 1 && agentsOf(f.name)[0] === identity);
// A chat's first message with words, from its records (docs/chat-records.md:
// a body with text and no kind but "message"), or undefined.
const firstSaid = (records) => (records ?? []).map((x) => (typeof x.body === "string" ? x.body : (x.body?.kind ?? "message") === "message" ? x.body?.text : null)).find((t) => typeof t === "string" && t.trim());
// Whether a chat the list shows blank is blank still, asked of the chat: the
// list as last read may not show a message said a moment ago (this page's
// own launch, read again only once its socket is told; another tab's), and
// the next launch went into that chat, the person's new message beside the
// one before (CI's "settings, then Back", runs 40898440541 and #743's).
async function stillBlank(name) {
  const r = await api("GET", `/api/f/${seg(name)}/channels/chat?after=0&limit=20`);
  return !firstSaid(r.records);
}
// The one thing the shell shows before the platform has it (Paul,
// 2026-11-04: "we don't need to lean on optimistic UI yet", this alone): a
// chat its agent's New chat is making, at once under that agent, open in
// the middle column (its empty room's stand-in, frame-standin.js) and
// titled, until the create answers. Its states and their moves are
// making.js's; what each move shows is here.
function showMaking(identity, name, by) {
  const before = { page: state.page, current: state.current };
  // its agent's menu (or the launcher's) gone before its room shows
  closeMenu(true);
  newView();
  at("/");
  stepMaking({ type: "start", by, agent: identity, name, title: UNTITLED, before });
  state.page = null;
  hideNotice();
  $("layout").classList.remove("settings-view");
  $("settings-page").hidden = true;
  leaveApps();
  leaveHistory();
  leaveSchedules();
  leaveSkills();
  leaveMove();
  $("frames").hidden = false;
  for (const frame of state.frames.values()) {
    frame.hidden = true;
    standins.sync(frame);
  }
  makingRoom = el("div", "frame-standin making-standin");
  makingRoom.setAttribute("aria-hidden", "true");
  makingRoom.append(el("span", "standin-wait"), el("div", "standin-composer"));
  $("frames").append(makingRoom);
  renderHeading();
  renderChats();
  leaveSidebar();
}
// A step of the chat being made (making.js `step`): its state after, its
// room gone once it no longer has the middle column, and what shows
// (`then`): its chat opened in its place (true), the view it was started
// from back, or the list drawn as it is.
//
// A pair the table does not take (making.js `MakingError`) is the shell's
// mistake: it never leaves the page stuck in a room. It is logged, the
// chat being made ends (its room gone), and the list is read again, the
// truth of what was made.
function stepMaking(event) {
  const m = state.making;
  let stepped;
  try {
    stepped = making.step(m, event);
  } catch (e) {
    if (!(e instanceof making.MakingError)) throw e;
    console.error("New chat:", e.message, { phase: m?.phase ?? "none", event: event.type });
    stepped = { next: null, then: "stay" };
    load().catch(() => {});
  }
  const { next, then } = stepped;
  state.making = next;
  if (!making.holdsView(next) && makingRoom) {
    makingRoom.remove();
    makingRoom = null;
  }
  if (then === "open") {
    openChat(m.name);
    return true;
  }
  if (then === "restore") restoreView(m.before);
  else if (then === "stay" && m && !next) {
    renderHeading();
    renderChats();
  }
  return false;
}
// The view a chat being made was started from, back in its place, its
// address with it (in place of the chat's `/` it was given)
function restoreView({ page, current }) {
  const path = { Settings: SETTINGS, Apps: APPS, Brains: BRAINS, History: HISTORY, Schedules: SCHEDULES, Skills: SKILLS, Upgrade: MOVE }[page] ?? "/";
  if (location.pathname !== path) history.replaceState(null, "", path);
  if (page === "Settings") openSettings(false).catch((e) => notice("Settings did not open", e.message));
  else if (page === "Apps") openApps(false);
  else if (page === "Brains") openBrains(false);
  else if (page === "History") openHistory(false);
  else if (page === "Schedules") openSchedules(false);
  else if (page === "Skills") openSkills(false);
  else if (page === "Upgrade") openMove(false);
  else if (byName(current)) openChat(current, false);
  else {
    renderHeading();
    renderChats();
  }
}
// A name drawn that someone holds already is drawn again, as the platform
// draws a label's (cell/src/lib.rs NAME_DRAWS)
const NAME_DRAWS = 3;
// The launcher opens the chat itself as it posts the first message.
// It knows whether the person has picked another view in the meantime, and
// can start posting as soon as creation succeeds (`onMade`).
async function newChat(identity, { quiet = false, launching = null, onMade = null } = {}) {
  const open = !launching;
  const agent = state.agents.get(identity);
  // one at a time: a second press while one is made starts nothing
  const start = agent ? asks.hold("start") : null;
  if (!start) return;
  // this New chat's own chat being made, if it shows one (its hold is its
  // token): an earlier one still waiting for its list is not it, and ends
  // as this one gives the middle column a view (`newView`: `left`)
  const ours = () => making.owns(state.making, start);
  try {
    let name = blank(identity)?.name;
    // one that cannot be asked is not taken: a new chat is made
    if (name && !(await stillBlank(name).catch(() => false))) name = null;
    if (!name) {
      // named here, before it is made, so its row is known as it
      // whichever comes first, the list's read or the create's answer
      const label = chatLabel(agent.fragment);
      name = making.drawName(label);
      if (open) showMaking(identity, name, start);
      // made with its agent in it, in one step: its row names its agent
      // from the start, and its computer is told it joined (`joined`)
      const framePath = open ? "/" : "/?sent=1";
      for (let draw = 1; ; draw++) {
        try {
          // at its agent's place, whose list will hold it
          const at = agent.place ?? places.here;
          await at.api("POST", "/api/fragments", { name, template: "chat", title: UNTITLED, agent: identity });
          places.expect(name, at);
          break;
        } catch (e) {
          if (e.status !== 409 || draw >= NAME_DRAWS) throw e;
          name = making.drawName(label);
          if (ours()) stepMaking({ type: "renamed", by: start, name });
        }
      }
      onMade?.(name);
      // Open as soon as both the create and the list have answered, in
      // either order. The frame needs its row's permissions, but it need
      // not wait for the rest of a refresh (or a second read of that row).
      const listed = !!byName(name);
      if (open && stepMaking({ type: "answered", by: start, outcome: "made", listed })) leaveSidebar();
      if (!listed) {
        const wanted = open ? () => ours() && making.holdsView(state.making) : launching;
        const frame = wanted() && chatFrame(name, framePath, true);
        try {
          await load();
        } catch (e) {
          // A blank room waits for Try again. The launcher keeps its words.
          if (!open) throw e;
        } finally {
          // Another list read may already have opened this chat. It owns
          // its drafts and files from then on, even if now out of sight.
          if (preparing.has(frame) && (!byName(name) || !wanted())) dropFrame(name);
        }
      }
    } else if (open) {
      openChat(name);
      leaveSidebar();
    }
    return name;
  } catch (e) {
    // refused: nothing of it is left shown, and the view it was started
    // from is back if it was still shown (one made already waits for its
    // list, and is no refusal)
    if (ours() && ["shown", "away"].includes(state.making.phase)) stepMaking({ type: "answered", by: start, outcome: "refused" });
    if (quiet) throw e;
    said("The chat was not made", e.message);
  } finally {
    asks.letGo(start);
  }
}
// A chat of the person's still titled UNTITLED that has a message is titled
// from its first message with words (its first line's words, cut to
// TITLE_MAX_CHARS); one renamed in the meantime keeps its name. Once per
// chat a page, after the list says it has a message (held while it is
// titled, and once titled: asks.js `title`).
async function titleFromFirst(name) {
  const title = asks.hold("title", name);
  if (!title) return;
  try {
    const r = await api("GET", `/api/f/${seg(name)}/channels/chat?after=0&limit=20`);
    // a message is a body with text and no kind but "message" (docs/chat-records.md)
    const said = firstSaid(r.records);
    if (!said) return asks.letGo(title);
    const words = said.trim().split("\n").find((l) => l.trim()).replace(/\s+/g, " ").trim();
    const titled = [...words].length > TITLE_MAX_CHARS ? `${[...words].slice(0, TITLE_MAX_CHARS - 1).join("").trimEnd()}…` : words;
    // only while it is still untitled: a rename meanwhile keeps its name (409)
    await retitle(name, titled, UNTITLED);
  } catch {
    asks.letGo(title);
  }
}

// ---- asking for an app: the dock's Add, a window of ways to ask
// (APP_PROMPTS). An app is a message to the person's agent like any other;
// one pressed goes into their chat's composer, to change and send. The
// templates stay the CLI's and the agents' (`fragment create --template`).
function shuffled(items) {
  const a = [...items];
  for (let i = a.length - 1; i > 0; i--) {
    const j = Math.floor(Math.random() * (i + 1));
    [a[i], a[j]] = [a[j], a[i]];
  }
  return a;
}
// The hand on screen, in a list (its buttons `cls`), and the die that
// deals the next one to every list showing it.
function promptHand(listCls, cls) {
  const list = el("div", listCls);
  list.dataset.prompts = cls;
  list.setAttribute("aria-live", "polite");
  dealTo(list);
  const die = el("button", "prompt-dice", "🎲");
  die.type = "button";
  die.title = "Show three more ideas";
  die.setAttribute("aria-label", die.title);
  die.onclick = rollPrompts;
  return [list, die];
}
function dealTo(list) {
  list.replaceChildren(...promptDeck.hand.map((i) => {
    const b = el("button", list.dataset.prompts, APP_PROMPTS[i]);
    b.type = "button";
    b.onclick = () => composeApp(APP_PROMPTS[i]);
    return b;
  }));
}
function rollPrompts() {
  if (!promptDeck.deck.length) {
    const deck = shuffled(APP_PROMPTS.map((_, i) => i).filter((i) => !promptDeck.hand.includes(i)));
    for (const i of promptDeck.hand) deck.splice(PROMPT_HAND + Math.floor(Math.random() * (deck.length - PROMPT_HAND + 1)), 0, i);
    promptDeck.deck = deck;
  }
  promptDeck.hand = promptDeck.deck.splice(0, PROMPT_HAND);
  for (const list of document.querySelectorAll("[data-prompts]")) {
    list.classList.add("dealt");
    dealTo(list);
  }
}
const promptsLede = (who) => `Describe the app you want: who it's for and what it does. ${who} builds it in a new chat.`;
// The Add window's first line names the agent its words and prompts ask
// (`askedAgent`), named again as another chat opens.
function namePromptsLede(node) {
  const asked = askedAgent();
  // which agent it names, for the words sent from its window (`askForApp`)
  node.dataset.agent = asked?.fragment ?? "";
  if (asked) named(node, asked.fragment, promptsLede);
  else node.textContent = promptsLede("Your agent");
  return node;
}
// The Add window (Paul, 2026-12-01: asking for an app of their own was not
// obvious): their words first, sent to the agent it names as the
// launcher's Enter sends them (launcher.js `send`), then the ways to ask
// (`promptHand`), each put in their chat's composer to make theirs.
function showPrompts() {
  const box = el("div", "app-prompts");
  const lede = namePromptsLede(el("p", "app-prompts-lede"));
  box.append(lede, askForm(lede));
  box.append(el("p", "app-prompts-or", "Or start from one of these:"));
  box.append(...promptHand("app-prompt-list", "app-prompt"));
  show({ key: "prompts", title: "Ask for an app", icon: paneIcon("plus"), body: box, persist: false });
  // a keyboard's at once; a phone's keyboard waits for a tap
  if (!layout.narrow) box.querySelector("textarea").focus({ preventScroll: true });
}
// The words, Enter to send (Shift+Enter a new line), and the send; sent,
// the field empties, so the window shown again holds nothing to send twice.
function askForm(lede) {
  const form = el("form", "app-ask");
  const words = el("textarea", "app-ask-words");
  words.rows = 2;
  words.maxLength = 4000;
  words.placeholder = "Describe the app you want…";
  words.setAttribute("aria-label", "Describe the app you want");
  words.setAttribute("enterkeyhint", "send");
  const send = el("button", "icon-button search-send app-ask-send");
  send.type = "submit";
  send.disabled = true;
  send.title = "Ask for it";
  send.setAttribute("aria-label", "Ask for it");
  const bead = el("span", "bead");
  bead.append(icon("send"));
  send.append(bead);
  words.oninput = () => { send.disabled = !words.value.trim(); };
  words.onkeydown = (e) => {
    if (e.key !== "Enter" || e.shiftKey || e.isComposing) return;
    e.preventDefault();
    form.requestSubmit();
  };
  form.onsubmit = (e) => {
    e.preventDefault();
    const text = words.value.trim();
    if (!text || !askForApp(text, lede)) return;
    words.value = "";
    send.disabled = true;
  };
  form.append(words, send);
  return form;
}
// Their words to the agent the window names (`lede`): the window closes
// (on a phone, the desktop's sheet too) and the chat shows. One that no
// longer names the agent they would go to (an agent removed meanwhile) is
// named again, and nothing is sent. Whether they were sent.
function askForApp(text, lede) {
  const asked = askedAgent();
  if ((asked?.fragment ?? "") !== lede.dataset.agent) {
    namePromptsLede(lede);
    return false;
  }
  const sent = asked ? launcher.send(text, asked.identity) : "none";
  if (sent === "none") notice("No agent yet", "Ask for an app once your agent is in your chat.");
  if (sent !== "sent") return false;
  viewer.close("prompts");
  if (layout.narrow) {
    layout.hide("right");
    layout.hide("left");
  }
  return true;
}
// The chat a prompt goes to: the open one when it is the person's own;
// else their agent's newest, or a new chat with it (`newChat`).
async function promptChat() {
  const open = !state.page && byName(state.current);
  if (open && open.kind === "chat" && own(open)) return open.name;
  const primary = primaryAgent();
  if (!primary?.identity) return null;
  const theirs = shown(chats()).filter((f) => own(f) && agentsOf(f.name).includes(primary.identity)).sort(newestChat)[0];
  return theirs?.name ?? (await newChat(primary.identity, { quiet: true })) ?? null;
}
// A prompt waiting for its chat's page to ask `agents?` (a frame just
// made): chat -> text.
const composing = new Map();
// Puts `text` in the composer of the person's chat and focuses it, sending
// nothing: `{fragment: KIND.compose, text}` to its frame, at its fragment's
// origin (docs/api.md, The shell). On a phone the desktop's sheet goes, so
// the composer is what shows.
async function composeApp(text) {
  let name;
  try {
    name = await promptChat();
  } catch (e) {
    return said("The chat was not made", e.message);
  }
  if (!name) return notice("No agent yet", "Ask for an app once your agent is in your chat.");
  viewer.close("prompts");
  if (layout.narrow) {
    layout.hide("right");
    layout.hide("left");
  }
  composeIn(name, text);
}
function composeIn(name, text) {
  if (state.page || state.current !== name) openChat(name);
  const frame = state.frames.get(name);
  frame?.focus();
  const origin = frame && rosterTo.get(frame.contentWindow);
  if (origin) frame.contentWindow.postMessage({ fragment: KIND.compose, text }, origin);
  else composing.set(name, text);
}

// The same display-name editor for chats, agents and Apps.
const { retitle, rename } = createTitles({ $, api, seg, byName, titleOf, reload: () => load() });

// ---- the launcher (launcher.js): one input for starting a chat or finding one again ----
const launcher = createLauncher({
  $, el, api, seg, state, byName, isChat, titleOf, chatTitle, mark, faceOf, iconOf, primaryAgent, newChatAgent, agentsOwnChat, UNTITLED,
  openChat, openApp, chatFrame, composeIn, newChat, leaveSidebar, closeMenu, notice, prewake: () => prewake(), originOf, offers,
  views: () => asks.now("view").n,
  busy: (name) => refresh.isBusy(state.frames.get(name)),
  preparing: (name) => preparing.has(state.frames.get(name)),
  setupChat: () => onboarding.setupChat(),
  dropFrame,
  // the agent an imported conversation was with, as its archive's index names it
  sessionAgent: (key) => sessionArchive.entries().find((e) => e.key === key)?.agent ?? null,
});

// Each view of the computer taken in from an action's answer (`computerIs`,
// `made`) is a new ask of the computer (asks.js), so a list read (`load`)
// asked before it never shows the computer as it was before: answered
// after it, the read would undo it.
const ASK_PATH = /^\/vault\/ask\/([0-9a-f]{32})$/;
let renderNotifications = () => {};
const { computerOf, prewake, renderComputer, restartComputer, computerSection, placeDock, act: actNotice, focusNotice, noticeError, noticePending, readAgain } = createComputer({
  api, el, seg, named, section, line, actionLine, computer: () => state.computer, computers: () => state.computers, wakeTargets,
  notices: () => state.notices, computerFailed: () => state.computerFailed,
  setupPending: () => onboarding.setupPending(),
  made: (c) => { asks.ask("computer"); viewTaken(c); }, computerIs, reopenSettings, openScreen, markOffer,
  reads: () => reads, load, signInHref, openPage: (url) => openPage(url), openNoticeLink,
  onRender: () => renderNotifications(),
  focusedNotice: () => state.focusAsk,
  // the open chat, its agents and where it keeps room, for a notice about
  // one of them (none on a page, or from a chat that never said)
  dock: () => {
    const name = state.current;
    const frame = name && !state.page ? state.frames.get(name) : null;
    if (!frame || frame.hidden || $("frames").hidden || !docks.has(name)) return null;
    return { frame, at: docks.get(name), agents: agentsOf(name).map((id) => state.agents.get(id)?.fragment).filter(Boolean) };
  },
  // a way to an agent's chat, for a notice about it waiting in the band:
  // the chat the list shows where something was said last (likeliest where
  // it asked; an empty one, which the list puts first, only failing that),
  // or a new one; none while one of its chats is open (there it docks) or
  // it isn't the person's
  agentChat: (fragment) => {
    const agent = [...state.agents.values()].find((a) => a.fragment === fragment);
    if (!agent?.identity) return null;
    if (!state.page && state.current && agentsOf(state.current).includes(agent.identity)) return null;
    return () => {
      const theirs = shown(chats()).filter((f) => own(f) && !threads.isPair(f) && agentsOf(f.name).includes(agent.identity)).sort((a, b) => (b.previewAt ?? 0) - (a.previewAt ?? 0) || newestChat(a, b))[0];
      if (theirs) pickChat(theirs.name);
      else newChat(agent.identity).then(() => prewake(), () => {});
    };
  },
  tellDock: (frame, height) => {
    const name = frame.dataset.fragment;
    if (name) originOf(name).then((origin) => frame.contentWindow?.postMessage({ fragment: KIND.dock, height }, origin), () => {});
  },
  clearFocusedNotice: (answered) => {
    if (!state.focusAsk) return;
    state.focusAsk = null;
    if (ASK_PATH.test(location.pathname)) history.replaceState(null, "", "/");
    if (!answered) said("That secret request is no longer waiting", "It may have already been answered, declined, or expired.");
  },
});
// the docked card follows its chat's frame as the layout moves (a gutter
// dragged, the desktop shown or hidden): the chat says only its own pixels
if (typeof ResizeObserver === "function") new ResizeObserver(() => placeDock()).observe($("frames"));
// What the person is told, as the shell draws it: a Vault ask with its
// field and its Allow (`field=1`), except in another site's page (the home
// embedded: docs/api.md, Embedded), which could lay controls of its own over
// a grant and steer the press. There each ask is a card that grants nothing
// in the frame: Open, its page in this home's own tab, and Decline (vault.rs
// `linked`); and any other answer that grants is a link to that tab
// (embedded.js `framedNotice`).
const NOTICES = EMBEDDED ? "/api/notices" : "/api/notices?field=1";
function applyNotices(told, ticket) {
  // a release from before notices (FIN-458) has no such read (404: one going
  // out, or rolled back): nothing told, and no failure
  const noticesRead = told.error?.status === 404 ? { value: { notices: [] } } : told;
  if (ticket < reads.noticesShown) return false;
  reads.noticesShown = ticket;
  reads.noticesFailed = !noticesRead.value;
  if (noticesRead.value) {
    state.notices = (noticesRead.value.notices ?? []).map((n) => framedNotice(n, location.origin));
    state.changelog = noticesRead.value.changelog ?? null;
  }
  return true;
}
async function refreshNotices() {
  if (!state.me) return;
  const ticket = ++reads.noticesAsked;
  const told = await shellRead(NOTICES);
  // Background refreshes (poll, focus, wake, inbox-open) keep the last known
  // notices on transient errors or 503 deploys rather than raising the top
  // error band or discarding an older load() that succeeds afterwards.
  if (!told.value && told.error?.status !== 404) return;
  if (applyNotices(told, ticket)) renderComputer();
}
// What any fragment waits on the person for (waiting.js), from their list:
// drawn atop the inbox, again as the first of them stops counting.
let waitTimer = 0;
const waiting = createWaiting({
  api,
  seg,
  fragments: () => state.fragments,
  me: () => state.me?.id,
  open: (name, path) => { leaveSidebar(); openApp(name, path); },
  changed: () => renderNotifications(),
});
function waitsChanged() {
  clearTimeout(waitTimer);
  const next = waiting.nextUntil();
  if (Number.isFinite(next)) waitTimer = setTimeout(waitsChanged, untilDelay(next, Date.now()));
  renderNotifications();
}
const notificationsInbox = createNotifications({
  button: $("notifications-button"),
  badge: $("notifications-badge"),
  toggleButton: $("toggle-left"),
  toggleBadge: $("notifications-toggle-badge"),
  popover: $("notifications-popover"),
  el,
  api,
  notices: () => state.notices,
  changelog: () => state.changelog,
  act: actNotice,
  noticeError,
  noticePending,
  focusBanner: (id) => { leaveSidebar(); focusNotice(id); },
  openLink: openNoticeLink,
  canRefresh: () => Boolean(state.me),
  refresh: refreshNotices,
  load,
  waits: waiting,
  titleOf,
});
renderNotifications = () => notificationsInbox.render();
closeNotifications = () => notificationsInbox.close();
// A computer as the platform last answered: shown at once.
function computerIs(v) {
  if (!v?.computer) return;
  asks.ask("computer");
  viewTaken(v);
  renderComputer();
  renderChats();
  rosterChanged();
  refreshConnectors();
  renderDiagnose();
}
// Their computers as `GET /api/computers` listed them: their own, the one
// without `agentsOwn`, is `state.computer`.
function computersAre(list) {
  state.computers = list;
  state.computer = list.find((c) => !c.agentsOwn) ?? null;
}
// One computer's view taken in, in its place in the list (a new one last).
function viewTaken(v) {
  const known = state.computers.some((c) => c.computer === v.computer);
  computersAre(known ? state.computers.map((c) => (c.computer === v.computer ? v : c)) : [...state.computers, v]);
}
// The computer that runs agent fragment `fragment`: its person's, or its
// own (a computer per agent, FIN-1223); none while no computer of theirs
// has it (not read yet, the platform's own runtime, another person's).
function computerFor(fragment) {
  return (fragment && state.computers.find((c) => (c.agents ?? []).some((a) => a.fragment === fragment))) || null;
}
// Every agent on a computer of theirs, their own computer's first.
function computerAgents() {
  return state.computers.flatMap((c) => c.agents ?? []);
}
// The deployment's model routes, as any computer of theirs lists them
// (each lists the same).
function modelsNow() {
  return (state.computer ?? state.computers[0])?.models ?? null;
}
// What a sign of use wakes (computer.js `prewake`): the open chat's
// agents' computers, else their own (else their first agent's).
function wakeTargets() {
  const name = !state.page ? state.current : null;
  const of = name ? agentsOf(name).map((id) => computerFor(state.agents.get(id)?.fragment)).filter(Boolean) : [];
  const first = state.computer ?? state.computers[0];
  return [...new Map((of.length ? of : first ? [first] : []).map((c) => [c.computer, c])).values()];
}

// ---- where the page is: `/` its chats, `/settings` its settings, `/apps`
// its apps, `/brains` its brains, `/history` every chat they have had, `/schedules` every
// scheduled job of theirs, `/welcome` a new person's
// welcome; each view says so in the address, so a reload or a link stays
// put ----
const SETTINGS = "/settings";
const APPS = "/apps";
const BRAINS = "/brains";
const HISTORY = "/history";
const SCHEDULES = "/schedules";
const SKILLS = "/skills";
const WELCOME = "/welcome";
const MOVE = "/move";
function at(path) {
  if (location.pathname !== path) history.pushState(null, "", path);
}
addEventListener("popstate", () => {
  const shown = !$("layout").hidden;
  if (shown && location.pathname === SETTINGS) openSettings(false).catch((e) => notice("Settings did not open", e.message));
  else if (shown && location.pathname === APPS) openApps(false);
  else if (shown && location.pathname === BRAINS) openBrains(false);
  else if (shown && location.pathname === HISTORY) openHistory(false);
  else if (shown && location.pathname === SCHEDULES) openSchedules(false);
  else if (shown && location.pathname === SKILLS) openSkills(false);
  else if (shown && location.pathname === MOVE) openMove(false);
  else if (shown && location.pathname === "/" && byName(state.current)) openChat(state.current, false);
  else startOrWait();
});

// ---- the Apps and Brains pages (apps-page.js): every fragment of theirs
// but chats and agents, its dock, card, icon and who has access, in the
// work area as settings are; a brain on Brains, the rest on Apps, each
// page one shelf of the same module ----
const shelfHelpers = {
  api,
  read: (path, headers) => places.read(path, headers),
  held: (name) => places.held(name),
  sharedWord,
  asks,
  el,
  icon,
  named,
  titleOf,
  art: (name) => iconOf(name),
  share: (name) => share(name),
  // a page of an app's place for a tab of its own, and whether it is another place's
  atItsPlace,
  elsewhere: (name) => places.of(name) !== places.here,
  iconSheet: (name) => openIconSheet(iconHelpers, name, titleOf(name), byName(name)),
  retitle,
  originOf,
  openApp,
  primaryAgent,
  reload: () => load(),
  state,
};
// by `state.page`: its address, its section, and its page
const shelves = {
  Apps: { path: APPS, section: $("apps-page"), page: createAppsPage($("apps-page"), shelfHelpers, "apps") },
  Brains: { path: BRAINS, section: $("brains-page"), page: createAppsPage($("brains-page"), shelfHelpers, "brains") },
};
// `focus`: an app's name, its row shown and opened (the dock's settings)
function openShelf(which, push = true, focus = null) {
  const shelf = shelves[which];
  if (push) at(shelf.path);
  if (state.page !== which) newView();
  hideNotice();
  state.page = which;
  $("layout").classList.add("settings-view");
  $("frames").hidden = true;
  $("settings-page").hidden = true;
  leaveApps(which);
  leaveHistory();
  leaveSchedules();
  leaveSkills();
  leaveMove();
  shelf.section.hidden = false;
  renderHeading();
  renderChats();
  leaveSidebar();
  shelf.page.open(focus).catch((e) => notice(`${which} did not open`, e.message));
}
function openApps(push = true) { openShelf("Apps", push); }
function openBrains(push = true) { openShelf("Brains", push); }
// a chat, settings or the other shelf in its place: every shelf but `kept` closes
function leaveApps(kept = null) {
  for (const [which, shelf] of Object.entries(shelves)) {
    if (which === kept) continue;
    shelf.section.hidden = true;
    shelf.page.close();
  }
}
$("apps-link").onclick = () => openApps();
$("brains-link").onclick = () => openBrains();

// ---- the History page (history-page.js): every chat the person has had,
// archived and imported ones too, and its search, in the work area as the
// Apps page is ----
const historyPage = createHistoryPage($("history-page"), {
  api, el, icon, seg, mark: (name, size) => mark(name, size), chats, isThread: (f) => threads.isPair(f), own, chatTitle: (name) => chatTitle(name),
  agentsOf, agents: () => state.agents, titleOf,
  archive: { name: () => sessionArchive.archive(), entries: () => sessionArchive.entries(), openSession: (key) => sessionArchive.openSession(key), search: (q) => sessionArchive.search(q) },
  continueControl: (source) => continuing.continueControl(source),
  openChat: pickChat, leaveSidebar,
});
function openHistory(push = true) {
  if (push) at(HISTORY);
  if (state.page !== "History") newView();
  hideNotice();
  state.page = "History";
  $("layout").classList.add("settings-view");
  $("frames").hidden = true;
  $("settings-page").hidden = true;
  leaveApps();
  leaveSchedules();
  leaveSkills();
  leaveMove();
  $("history-page").hidden = false;
  renderHeading();
  renderChats();
  leaveSidebar();
  historyPage.open();
}
// a chat, settings or apps in its place
function leaveHistory() {
  $("history-page").hidden = true;
  historyPage.close();
}
$("history-link").onclick = () => openHistory();

// ---- the Schedules page (schedules-page.js): every scheduled job across
// the person's own fragments, read-only, in the work area as History is ----
const schedulesPage = createSchedulesPage($("schedules-page"), {
  api, el, seg, art: (name) => iconOf(name), named, fragments: () => state.fragments, openApp, leaveSidebar,
});
function openSchedules(push = true) {
  if (push) at(SCHEDULES);
  if (state.page !== "Schedules") newView();
  hideNotice();
  state.page = "Schedules";
  $("layout").classList.add("settings-view");
  $("frames").hidden = true;
  $("settings-page").hidden = true;
  leaveApps();
  leaveHistory();
  leaveMove();
  leaveSkills();
  $("schedules-page").hidden = false;
  renderHeading();
  renderChats();
  leaveSidebar();
  schedulesPage.open();
}
// a chat, settings, apps or History in its place
function leaveSchedules() {
  $("schedules-page").hidden = true;
  schedulesPage.close();
}
$("schedules-link").onclick = () => openSchedules();

// ---- the person's private home (docs/api.md, "A private agent"): its own
// page in a window of the viewer, framed straight from its origin (where
// its TLS ends), its passkeys lent to it. This page can neither read nor
// change it, and the home runs nothing that grants access inside a frame.
// The row shows when their own view names one (`privateHome`), read again
// at each new view of them: a window of a home not theirs (another tab
// switched accounts) goes, its frame at once ----
const privateKey = (origin) => `private:${origin}`;
function renderPrivateHome() {
  const origin = state.me?.privateHome?.origin;
  $("private-link").hidden = !origin;
  for (const pane of document.querySelectorAll('#stack .pane[data-key^="private:"]')) {
    if (origin && pane.dataset.key === privateKey(origin)) continue;
    pane.querySelector("iframe")?.remove();
    viewer.close(pane.dataset.key);
  }
}
function openPrivateHome() {
  const origin = state.me?.privateHome?.origin;
  if (!origin) return;
  const key = privateKey(origin);
  const title = "Private agent";
  const src = `${origin}/`;
  const shown = document.querySelector(`#stack .pane[data-key="${CSS.escape(key)}"] iframe`);
  if (shown) {
    show({ key, title });
    leaveSidebar();
    return;
  }
  const frame = frameOf(src, title);
  frame.allow = `publickey-credentials-get ${origin}; clipboard-write ${origin}`;
  show({
    key,
    title,
    icon: paneIcon("lock"),
    body: frame,
    persist: false,
    actions: [
      { icon: "reload", title: "Reload", onClick: () => { const f = document.querySelector(`#stack .pane[data-key="${CSS.escape(key)}"] iframe`) || frame; f.src = src; } },
      { icon: "external", title: "Open in a new tab", onClick: () => window.open(src, "_blank", "noopener,noreferrer") },
    ],
  });
  leaveSidebar();
}
$("private-link").onclick = () => openPrivateHome();

// ---- at a private home, its platform (home-place.ts): the person's
// things there beside the home's own, in one sidebar, dock and Apps.
// Its list and computer are read with the home's (`load`), its live list
// is a socket of its own (`watchThere`), and each of its things is acted
// on there (directory.ts). The row says when it needs a tap: a key never
// paired or revoked there (Connect), an account there that is not the
// home's owner's, or no answer (Retry); connected, it shows nothing ----
// the platform's list and computer, read for `load`: either may fail alone
async function readThere(there) {
  const [list, computers] = await Promise.all([
    there.api("GET", "/api/fragments").catch(() => null),
    there.api("GET", "/api/computers").catch(() => null),
  ]);
  return { list, computers };
}
const hostOf = (origin) => {
  try {
    return new URL(origin).host;
  } catch {
    return origin;
  }
};
function placeChanged(s) {
  // what of it is shown (`homePlace.place`): nothing until its account is seen to be the owner's
  const there = homePlace.place();
  // its things go with it: a key revoked, another account
  for (const p of places.places()) if (p !== places.here && p !== there) places.drop(p);
  if (!there) state.elsewhere = null;
  renderPlaceRow(s);
  if (!state.me) return;
  state.agents = agentsNow();
  renderChats();
  renderApps();
  rosterChanged();
  if (there) watchThere();
  else watchingThere.socket?.close?.();
}
function renderPlaceRow(s) {
  const row = $("place-link");
  const label = row.querySelector(".label");
  const host = s.kind === "none" ? "" : hostOf(s.platform);
  const said = {
    none: null,
    connected: null,
    pairing: `Connecting ${host}…`,
    unpaired: `Connect ${host}`,
    mismatch: `${host}: another account`,
    unanswered: `${host} isn't answering`,
  }[s.kind];
  row.hidden = !said;
  if (said) label.textContent = said;
  row.disabled = s.kind === "pairing";
  row.title = s.kind === "mismatch" ? `${host} is signed in as ${s.email}, not this home's owner (${s.owner}): nothing of it is shown here.` : s.kind === "unpaired" && s.revoked ? `${host} disconnected this home. Connect it again to see your things there here.` : "";
}
$("place-link").onclick = async () => {
  const s = homePlace.status();
  // asked again: its account first (never shown unchecked), then its things
  if (s.kind === "unanswered") return homePlace.check().then(() => load()).catch(() => {});
  if (s.kind === "mismatch") return notice(`${hostOf(s.platform)} is another account`, [`It is signed in as ${s.email}. This home is ${s.owner}'s, so nothing of that account is shown here.`, `Disconnect this home in that account's Settings, then sign in there as ${s.owner} and connect again.`]);
  if (s.kind === "unpaired") await homePlace.connect().catch((e) => notice("This didn't connect", e.message));
};

// ---- the Skills page (skills-page.js): what their agents know, and the
// optional skills they switch on, in the work area as Schedules is;
// reached from Settings' Skills ----
// a file's text, as `api` reads JSON: a SKILL.md
async function fileText(name, path) {
  const r = await places.read(`/api/f/${seg(name)}/file?path=${encodeURIComponent(path)}`);
  if (!r.ok) throw new ApiError(r.status, null, r.statusText);
  return r.text();
}
// a file of the release the shell publishes (`/__shell/<file>`), as JSON
async function releaseJson(file) {
  const r = await fetch(`/__shell/${file}`, { credentials: "same-origin" });
  if (!r.ok) throw new ApiError(r.status, null, r.statusText);
  return r.json();
}
const skillsPage = createSkillsPage($("skills-page"), { api, el, seg, skillsFragment: () => skillsFragment(), text: fileText, releaseJson, openApp, openFiles });
function openSkills(push = true) {
  if (push) at(SKILLS);
  if (state.page !== "Skills") newView();
  hideNotice();
  state.page = "Skills";
  $("layout").classList.add("settings-view");
  $("frames").hidden = true;
  $("settings-page").hidden = true;
  leaveApps();
  leaveHistory();
  leaveSchedules();
  leaveMove();
  $("skills-page").hidden = false;
  renderHeading();
  renderChats();
  leaveSidebar();
  skillsPage.open();
}
// a chat, settings, apps, History or Schedules in its place
function leaveSkills() {
  $("skills-page").hidden = true;
  skillsPage.close();
}

// ---- the move's page (move-page.js, FIN-463): a person's old
// finite.computer agents, which to bring over, and where each move is, in
// the work area as the Apps page is; reached from its offer's Yes ----
const movePage = createMovePage($("move-page"), {
  api, el, setGuest, named, reload: () => load(),
  addAgent: (spec) => onboarding.addAgent(spec),
  hello: (made, from) => onboarding.moveHello(made, from),
  ownAgents: () => state.fragments.filter((f) => f.kind === "agent" && own(f)).map((f) => f.name),
  identityOf: (fragment) => [...state.agents.values()].find((a) => a.fragment === fragment)?.identity ?? null,
  // the chat a Yes into one of theirs names (FIN-702), and where a move
  // whose Yes named none ran: each an agent identity's, by its fragment
  chatOf: (identity) => agentsChat(identity, moveChatOf),
  homeOf: (identity) => agentsChat(identity, routineChatOf),
  hasChat: (name) => !!byName(name),
  // a move's chat, shown in their list again if they had archived it
  revealChat: (name) => unarchive(name),
  openChat: (name) => {
    unarchive(name);
    openChat(name);
  },
});
function agentsChat(identity, pick) {
  const agent = [...state.agents.values()].find((a) => a.identity === identity);
  return agent ? pick(agent.fragment)?.name ?? null : null;
}
function unarchive(name) {
  if (byName(name)?.archived) setArchived(name, false);
}
function openMove(push = true) {
  if (push) at(MOVE);
  if (state.page !== "Upgrade") newView();
  hideNotice();
  // its name, the page's title: the move is the agent's upgrade
  state.page = "Upgrade";
  $("layout").classList.add("settings-view");
  $("frames").hidden = true;
  $("settings-page").hidden = true;
  leaveApps();
  leaveHistory();
  leaveSchedules();
  leaveSkills();
  $("move-page").hidden = false;
  renderComputer();
  renderHeading();
  renderChats();
  leaveSidebar();
  movePage.open().catch((e) => notice("This page did not open", e.message));
}
// another view in its place: an offer that must be answered, which this
// page answers, covers the page again (computer.js `answeredHere`)
function leaveMove() {
  if ($("move-page").hidden) return;
  $("move-page").hidden = true;
  movePage.close();
  renderComputer();
}

const settings = createSettings({
  api, $, asks,
  account: { person: () => state.me, setPerson: (p) => { state.me = p; renderPrivateHome(); }, isGuest: () => state.guest, setGuest,
    setSeat: (mine) => { state.seat = mine?.seat ?? null; state.org = movesInto(mine); }, support: () => state.support, seatIs,
    switchForm: (...args) => switchForm(...args), noSeatSaid: () => noSeatSaid() },
  navigation: { at, path: SETTINGS, isOpen: () => state.page === "Settings",
    enter: () => {
      if (state.page !== "Settings") newView();
      state.page = "Settings";
      $("layout").classList.add("settings-view");
      $("frames").hidden = true;
      leaveApps();
      leaveHistory();
      leaveSchedules();
      leaveSkills();
      leaveMove();
    },
    entered: () => { renderHeading(); renderChats(); leaveSidebar(); } },
  notices: { hideNotice, noticeCurrent: (gen) => asks.current(gen), notice },
  sections: { computerSection, connectionsSection: (...args) => connectionsSection(...args), secretsSection: (...args) => secretsSection(...args), secretsChanged: () => secretsChanged(), orgKeys: (...args) => orgKeys(...args), simplexSection, telegramSection, slackSection, readConnectors },
  agents: { getComputer: () => state.computer, getComputers: () => state.computers, getAgents: () => state.agents, faceControls, agentSettings, addAgentForm, firstAgentOffer, firstAgentOffered: () => onboarding.offered(), renderAgentFaces, paintHomes },
  releaseInfo: () => ({ mine: release.mine, deployed: DEPLOYED }),
  // their skills fragment is this place's own, as its computers pick it
  allFragments: () => hereFragments(), own, freeLabel, load, named, openApp, openFiles, openSkills: () => openSkills(), markOffer,
  theme: { themes: THEMES, choice: themeChoice, choose: chooseTheme },
});
function openSettings(push = true, failed = null) { return settings.openSettings(push, failed); }
function reopenSettings(failed = null) { return settings.reopenSettings(failed); }
function settingsAgentsChanged() { settings.agentsChanged(); }
function skillsFragment() { return settings.skillsFragment(); }
$("settings").onclick = () => openSettings().catch((e) => notice("Settings did not open", e.message));

const { connectionsSection } = createConnections({
  api, el, section, named, seg, computerAgents, computerFor, getAgents: () => state.agents,
  computerIs: (v) => {
    computerIs(v);
    state.agents = agentsNow();
  },
  asks, isOpen: () => state.page === "Settings", reopenSettings,
});

const { secretsSection, secretsChanged, orgKeys } = createSecrets({
  api, el, section, named, computerAgents,
  apps: () => apps().filter((f) => own(f)),
  asks, isOpen: () => state.page === "Settings", reopenSettings, me: () => state.me,
});

const onboarding = createOnboarding({
  api, ui: { $, el, notice, hideNotice, noticeCurrent: (gen) => asks.current(gen) },
  account: { person: () => state.me, isGuest: () => state.guest, setGuest, told: () => state.notices.length },
  // a first run makes its agent and chat here, and finds them here
  fragments: { allFragments: () => hereFragments(), chats, own, labelOf, titleOf, primaryAgent, ownAgents, agentsOwnChat, freeLabel, slug, seg, atHere: (name) => places.of(name) === places.here },
  // the first run is put off while their agents could not be read: their
  // computer's, or an operator's on the platform (`readPlatformAgents`)
  computer: { computerView: () => state.computer, computerFor, computerFailed: () => state.computerFailed || platformUnread(), agents: () => state.agents, computerOf, computerIs, readAgain },
  navigation: { start, openChat, atHome: () => location.pathname === "/" && !state.page, hasFrame: (name) => state.frames.has(name), page: () => state.page, welcomePath: WELCOME,
    // the chat whose messages are on screen (making.js `readChat`), opened on this page
    shownChat: () => {
      const on = making.readChat(state.making, state.current, state.page);
      return on && state.frames.has(on) ? on : null;
    } },
  reads: () => reads, load, skillsFragment, rosterChanged, platformHosted: (fragment, identity) => platformHosted(fragment, identity),
  // "Set up your agent" offered or taken away (`firstAgentOffer`)
  offerChanged: () => { renderChats(); settingsAgentsChanged(); },
});
const { signIn, showLayout, welcome, switchForm, noSeatSaid, setupFor, owesFirstAgent, resumeFirstRun, creatingAgent } = onboarding;

// A first agent owed is made by a page that starts at home (`start`:
// `owesFirstAgent`, then `creatingAgent`); a page that starts anywhere else
// opens as asked and starts nothing, and with no chat there is no row that
// goes home. So the sidebar's empty row and Settings' Agents offer the way
// there, a page started at home, which makes it (FIN-1287): exactly while
// the decider says owed and nothing is making it (onboarding.js `offered`).
function firstAgentOffer(cls) {
  if (!onboarding.offered()) return [];
  const go = el("a", cls, "Set up your agent");
  go.href = "/";
  return [go];
}

// ---- the person's things, read again whenever they may have changed ----
// One read of their list is the sidebar: each chat's row names its agents
// and its newest message. After a change their list told this page of
// (`watchList`: `changed`), only the apps whose rows it touched (new, or
// not as they were) have their card read again. An older read's answer
// that comes after a newer one's is not shown.
// Cloudflare can keep busy objects on the previous release for minutes.
// Retry only a confirmed release mismatch, at 3, 6, 12, 24, then 30s,
// bounded by eight minutes; other failures keep their usual Try again.
const READ_DEPLOY_WAIT_MS = 8 * 60_000;
const reads = { asked: 0, shown: 0, noticesAsked: 0, noticesShown: 0, since: null, wait: 3000, timer: null, updating: false, listFailed: false, noticesFailed: false, signedOut: false };
async function shellRead(path) {
  try { return { value: await api("GET", path) }; }
  catch (error) { return { error, deploying: error.status === 503 && error.code === "deploying" }; }
}
// A person's agents: their computer's, and, for an operator, those on the
// platform (docs/cloudflare-v1.md, decision 15), which no computer lists.
// Each agent fragment of theirs no computer runs is asked once a page
// whether it runs there (`GET /api/platform/agents/{name}`, its answer
// kept in `answered`; one made there is answered as it is, `platformHosted`).
// One whose fragment is gone from their list (Remove) goes with it; one
// taken off the platform another way is listed until the page is read
// again. Until each is answered, their agents are unread (`platformUnread`).
const platform = { agents: new Map(), answered: new Set(), reading: new Set() };
// this page's own: an agent at another place is that place's to host
const unhosted = () => {
  const onComputer = new Set(computerAgents().map((a) => a.fragment));
  return state.fragments.filter((f) => f.kind === "agent" && own(f) && !onComputer.has(f.name) && places.of(f.name) === places.here);
};
const platformUnread = () => !!state.me?.platformAgents && unhosted().some((f) => !platform.answered.has(f.name));
async function readPlatformAgents() {
  if (!state.me?.platformAgents) return;
  const listed = (name) => places.find(name) !== undefined;
  for (const [id, a] of platform.agents) {
    if (!listed(a.fragment)) platform.agents.delete(id);
  }
  const unasked = unhosted().filter((f) => !platform.answered.has(f.name) && !platform.reading.has(f.name));
  await Promise.all(unasked.map(async (f) => {
    platform.reading.add(f.name);
    try {
      const hosted = await api("GET", `/api/platform/agents/${seg(f.name)}`);
      // one removed while it was asked is not put back
      if (hosted?.identity && listed(f.name)) platformHosted(f.name, hosted.identity);
      else platform.answered.add(f.name);
    } catch {
      // asked again by the next read
    } finally {
      platform.reading.delete(f.name);
    }
  }));
}
function platformHosted(fragment, identity) {
  platform.answered.add(fragment);
  platform.agents.set(identity, { fragment, identity, label: labelOf(fragment), owner: state.me?.id });
}
// and, at a private home, its platform's computers' (`state.elsewhere`:
// their own, then each agent's own), each with its place, where a chat
// with it is made (`newChat`)
const elsewhereAgents = () => {
  const there = homePlace.place();
  return there ? (state.elsewhere ?? []).flatMap((c) => c.agents ?? []).map((a) => [a.identity, { ...a, place: there }]) : [];
};
const agentsNow = () => new Map([...computerAgents().map((a) => [a.identity, a]), ...platform.agents, ...elsewhereAgents()]);
async function load(changed = false) {
  const mine = ++reads.asked;
  const noticeTicket = ++reads.noticesAsked;
  const taken = asks.now("computer");
  const there = homePlace.place();
  const [listRead, computerRead, told, thereRead] = await Promise.all([shellRead("/api/fragments"), shellRead("/api/computers"), shellRead(NOTICES), there ? readThere(there) : null]);
  // a release from before notices (FIN-458) has no such read (404: one going
  // out, or rolled back): nothing told, and no failure
  const noticesRead = told.error?.status === 404 ? { value: { notices: [] } } : told;
  if (mine < reads.shown) return;
  reads.shown = mine;
  clearTimeout(reads.timer);
  // A list's ordinary failure still goes to its caller, as before, and is
  // known first: its band says so with Try again (computer.js
  // `renderComputer`) whoever asked, so a caller that goes on without the
  // list (the live list's refresh; a chat made, its room waiting for the
  // list: `newChat`) leaves the person a way on. A read that answers clears it.
  if (listRead.error && !listRead.deploying) {
    reads.updating = false;
    reads.listFailed = true;
    signedOutIs(listRead.error.status === 401);
    renderComputer();
    throw listRead.error;
  }
  const deploying = listRead.deploying || computerRead.deploying || noticesRead.deploying;
  if (deploying) reads.since ??= Date.now();
  else { reads.since = null; reads.wait = 3000; }
  const left = deploying ? READ_DEPLOY_WAIT_MS - (Date.now() - reads.since) : 0;
  reads.updating = left > 0 && ![listRead, computerRead, noticesRead].some((r) => r.error && !r.deploying);
  reads.listFailed = !!listRead.error;
  signedOutIs(false);
  if (reads.updating) {
    reads.timer = setTimeout(() => load().catch(() => {}), Math.min(reads.wait, left));
    reads.wait = Math.min(reads.wait * 2, 30_000);
  }
  const list = listRead.value, computers = computerRead.value;
  const before = new Map(state.fragments.map((f) => [f.name, JSON.stringify(f)]));
  if (list) places.listed(places.here, list.fragments ?? []);
  // the platform's, at a private home: what it listed last stays while it doesn't answer
  if (thereRead && homePlace.place() === there) {
    homePlace.answered(!!thereRead.list);
    if (thereRead.list) places.listed(there, thereRead.list.fragments ?? []);
    if (thereRead.computers) state.elsewhere = thereRead.computers.computers ?? null;
  }
  if (list) relend();
  // each open window's word, as its row says now (a share made since)
  if (list) for (const s of document.querySelectorAll(".pane-sharing[data-fragment]")) {
    const f = byName(s.dataset.fragment);
    s.replaceChildren(...(f ? badges(f) : []));
  }
  // what a message of theirs may carry (the launcher's files): the platform's
  if (list) state.limits = list.limits ?? null;
  // a chat being made, made, opens once the list has it (making.js `listed`)
  if (list && stepMaking({ type: "listed", has: (name) => !!byName(name) })) leaveSidebar();
  // failed, it is not "no computer": what was read before stays, and is said to be old
  const unknown = state.computerFailed && !state.computers.length;
  state.computerFailed = !computers;
  if (computers) {
    // a view taken in while this read was out (an action's answer) is
    // newer than the one it brings: the next read brings the computer on
    if (asks.current(taken)) {
      computersAre(computers.computers ?? []);
      await readPlatformAgents();
      state.agents = agentsNow();
      renderDiagnose();
    }
    state.support = computers.support ?? null;
  }
  // what they are told (FIN-458): failed, what the last read said stays,
  // and the band says it couldn't refresh, with Try again (computer.js)
  applyNotices(told, noticeTicket);
  if (list) waitsChanged();
  renderChats();
  threads.refresh().catch(() => {});
  sessionArchive.load().catch(() => {});
  renderApps();
  for (const shelf of Object.values(shelves)) shelf.page.listed().catch(() => {});
  historyPage.listed();
  renderHeading();
  renderComputer();
  rosterChanged();
  // Settings shown: their Agents drawn again in place, an agent come or gone
  settingsAgentsChanged();
  refreshConnectors();
  markSeen();
  launcher.agentsRead();
  renderAgentFaces();
  loadHomes();
  loadRuntimes();
  for (const f of chats()) if (own(f) && f.title === UNTITLED && f.preview) titleFromFirst(f.name);
  // answered, it goes on with what a failure put off, whoever asked
  if (computers && unknown) reopenSettings().catch(() => {});
  if (list && computers && onboarding.putOff()) resumeFirstRun();
  // else asked again all the same, on any page, so what offers it is the decider's word now
  else if (list && computers) onboarding.offerAgain();
  const touched = changed ? new Set(state.fragments.filter((f) => before.get(f.name) !== JSON.stringify(f)).map((f) => f.name)) : null;
  cardsLoad.wait = 0;
  loadCards(touched).catch(() => {});
}

// ---- live: the person's list tells this page when it changes ----
// An app their agent makes, one someone shares with them, a delete or an
// archive elsewhere (Paul on p5, 2026-10-05: his agent's app showed only
// after a reload), a chat's new message: their Principal tells this page's socket
// (`GET /api/fragments/watch`, which names nothing), and a moment after,
// so a burst is one read, the page reads the list again and patches the
// sidebar in place. A socket that closes is opened again after a jittered
// wait (1 s, doubling to 30 s); each opening reads the list again, for
// what changed while it was shut. One not open within LIST_OPEN_WAIT_MS
// (and its wait) is closed, and so opened again: an upgrade never answered
// would otherwise hold the page's one socket for good (the fragment
// library's OPEN_WAIT_MS, cell/client.mjs, says why ten seconds).
const LIST_SETTLE_MS = 200;
const LIST_OPEN_WAIT_MS = 10_000;
function listChanged() {
  clearTimeout(watching.settle);
  watching.settle = setTimeout(() => load(true).catch(() => {}), LIST_SETTLE_MS);
}
function watchList() {
  watchOn(watching, () => places.here);
}
// At a private home, its platform's live list too (its own socket, opened
// by a ticket its key asks for: place.ts `signedAt`), while it is shown.
const watchingThere = { on: false, socket: null, wait: 1000, timer: null, settle: null };
function watchThere() {
  watchOn(watchingThere, () => homePlace.place());
}
function watchOn(watching, placeOf) {
  watching.on = true;
  clearTimeout(watching.timer);
  if (watching.socket) return;
  const place = placeOf();
  if (!place) {
    watching.on = false;
    return;
  }
  // held while its ticket is asked for, so a second ask opens no second socket
  watching.socket = { readyState: WebSocket.CONNECTING, close() {} };
  place.watch().then((ws) => {
    if (placeOf() !== place) return ws.close();
    socketOn(watching, ws, placeOf);
  }, () => {
    watching.socket = null;
    if (reads.signedOut) return;
    watching.timer = setTimeout(() => watchOn(watching, placeOf), watching.wait * (0.5 + Math.random()));
    watching.wait = Math.min(watching.wait * 2, 30_000);
  });
}
// Whether no one is signed in here any more (their session ran out, or
// ended in another tab): each read of the list says (`load`), and nothing
// else. Then no wait brings a live list back, so none is waited for, and
// the band says so with Sign in (computer.js `pageRow`). The page stays as
// it is, for an app's window may hold words this page can't see. Looked at
// again, it reads the list again, and once that answers its live lists
// open again.
function signedOutIs(on) {
  const before = reads.signedOut;
  reads.signedOut = on;
  if (on) for (const w of [watching, watchingThere]) clearTimeout(w.timer);
  else if (before) watchAgain();
}
// each live list that is shut opens again now
function watchAgain() {
  if (watching.on && !watching.socket) watchList();
  if (watchingThere.on && !watchingThere.socket) watchThere();
}
// A browser hides why an upgrade was refused, so a socket that shut before
// it opened asks who is signed in, as the fragment library's does
// (cell/client.mjs, `checkedFrameCookie`): no one, and the list is read again.
const askWho = () => api("GET", "/api/identities/me").catch((e) => { if (e.status === 401) listChanged(); });
function socketOn(watching, ws, placeOf) {
  watching.socket = ws;
  let opened = false;
  const opening = setTimeout(() => ws.close(), LIST_OPEN_WAIT_MS + watching.wait);
  ws.onopen = () => {
    opened = true;
    clearTimeout(opening);
    watching.wait = 1000;
    listChanged();
  };
  ws.onmessage = (e) => {
    try {
      const type = JSON.parse(e.data).type;
      // what changed is named nothing: the list and what they are told, read
      // again (`invited`, which no release sends since FIN-458, the same)
      if (type === "changed" || type === "invited") listChanged();
    } catch {}
  };
  ws.onclose = () => {
    clearTimeout(opening);
    watching.socket = null;
    // what the agent is doing goes until the socket is back to hear it
    renderChats();
    // a place no longer shown (its key revoked, another account) opens none
    if (!placeOf()) {
      watching.on = false;
      return;
    }
    if (reads.signedOut) return;
    // (the platform's own, at a private home, is refused by its key's: home-place.ts)
    if (!opened && placeOf() === places.here) askWho();
    watching.timer = setTimeout(() => watchOn(watching, placeOf), watching.wait * (0.5 + Math.random()));
    watching.wait = Math.min(watching.wait * 2, 30_000);
  };
}
// back on the page, a socket waiting to open again opens now
document.addEventListener("visibilitychange", () => {
  if (document.hidden) return;
  if (reads.signedOut) listChanged();
  else watchAgain();
});

const refresh = createSessionRefresh({
  held: () => !menu.hidden || places.writing() > 0 || composing.size > 0 || launcher.holds() || asks.held("start"),
  getFrames: () => state.frames.values(), personId: () => state.me?.id,
  viewerKeys: () => viewer.keys, validFragment: (name) => FRAGMENT_NAME.test(name), openApp, originOf,
  endAlerts: () => { alertsEnded = true; }, dropAlerts, onSignOut: clearWarmFrames,
});
const { heard, navigated, reopenWindows, release, DEPLOYED } = refresh;
const frameOfWindow = (win) => [...state.frames.values()].find((f) => f.contentWindow === win);
// a frame's page that speaks to the shell is drawn: its stand-in goes (frame-standin.js)
addEventListener("message", (event) => {
  const frame = frameOfWindow(event.source);
  if (frame) standins.spoke(frame);
});
// A chat's page says the person sent a message there (`said`): a chat they
// archived comes back to their sidebar, as an email thread does once it is
// written in again (the History page; Paul, 2026-10-31). Their own flag,
// of the frame's own chat.
addEventListener("message", (event) => {
  if (event.data?.fragment !== KIND.said) return;
  const name = frameOfWindow(event.source)?.dataset.fragment;
  if (name && byName(name)?.kind === "chat" && byName(name).archived) setArchived(name, false);
});
addEventListener("message", (event) => {
  const d = event.data;
  if (d?.fragment !== KIND.agentsAsk && d?.fragment !== KIND.busy) return;
  const frame = frameOfWindow(event.source);
  if (!frame) return;
  if (d.fragment === KIND.agentsAsk) {
    if (directFrames.has(frame) && d.principal && state.me?.id && d.principal !== state.me.id) {
      directFrames.delete(frame);
      if (frame.dataset.fragment) forgetWarmFrame(frame.dataset.fragment);
      go(frame, frame.dataset.src, true);
      return;
    }
    directFrames.delete(frame);
    if (frame.dataset.fragment) markWarmFrame(frame.dataset.fragment);
    refresh.greet(frame, d.busy === true);
  } else if (d.busy === true) {
    refresh.busy(frame, true);
    // busy as the reload is under way (a file picked, a memo begun, a
    // message failed while its answer was slow): the reload is stopped

  } else refresh.busy(frame, false);
});

async function start(open) {
  let me;
  try {
    me = await api("GET", "/api/identities/me");
  } catch (e) {
    if (e.status === 401) { clearWarmFrames(); return signIn(); }
    throw e;
  }
  state.me = me;
  syncWarmFrames(me.id);
  renderPrivateHome();
  // at a private home, its platform, found as their list is read (a cell
  // that is no home names no platform and asks nothing, so its page waits
  // on nothing of it): on its way to pair, this tab goes there and comes
  // back; connected, its things are read before the page is drawn; any
  // failure leaves the home's own alone
  const [found, , mine] = await Promise.all([homePlace.find().catch(() => true), load(), api("GET", "/api/seat").catch(() => null)]);
  if (!found) return;
  if (homePlace.place()) await load();
  // a deploy refused their list (`load` throws any other failure): what
  // they have is unknown, not nothing, so the page waits as it starts
  if (reads.listFailed) throw new ApiError(503, "deploying", UPDATING);
  // their seat unread: unknown, not a seat (`owesFirstAgent` asks it again)
  state.org = movesInto(mine);
  setGuest(mine ? !!mine.guest : null);
  watchList();
  if (!open && location.pathname === WELCOME) return welcome();
  // the first agent is made at home; settings open as asked, chats or not;
  // a guest makes nothing (decision 49): with nothing shared with them, nor
  // an invite waiting, their home is the welcome; once something is (an
  // invitee's), it is what is shared with them, and a seat offered. A seat
  // of theirs (not the deployment's plan) may reach their ledger a moment
  // after it is given: its first run waits for it (`seatFirst`)
  // settings or the Apps page, as the address asks
  const settings = !open && [SETTINGS, APPS, BRAINS, HISTORY, SCHEDULES, SKILLS, MOVE].includes(location.pathname);
  // The first run never takes the place of what the page was asked to
  // show: the chat at its address (an alert's `?chat=`) or the one it was
  // on (`state.current`). With nothing asked, or the making's own chat,
  // owed, it is made at home, before any chat opens; not owed, a making a
  // reload cut short goes on there first too, so its chat opens as its
  // making's (`resumeAdd`). A chat asked that it does not go on in opens,
  // and it goes on beside it, its chat coming to the sidebar
  // (`resumeFirstRun`, below). A page that starts away from home (a
  // reload at Apps while it went on) makes nothing there, and their way
  // home asks again and goes on with what is owed (`resumeFirstRun`), as
  // after a failed read; unknown, it is put off until a read answers
  // their seat: as first read, else as the decider read it again
  const seat = () => mine ?? onboarding.seat();
  const asked = byName(state.current) ? state.current : null;
  const beside = !open && !settings && onboarding.beside(asked);
  let owed = null;
  if (!open) {
    owed = await owesFirstAgent();
    if (settings) onboarding.putOffFirstRun();
    else if (!beside && owed === "owed") return creatingAgent(seat()?.seat ? {} : null);
    else if (!beside && owed === "not owed" && (await onboarding.resumeAdd())) return;
  }
  if (!state.fragments.length && !state.notices.length && !open && !settings && state.guest) return welcome();
  showLayout();
  const askMatch = !open ? location.pathname.match(ASK_PATH) : null;
  state.focusAsk = askMatch ? `vault_ask:${askMatch[1]}` : null;
  const pick = open ?? asked ?? (shown(chats())[0] ?? chats()[0])?.name;
  if (settings && location.pathname === APPS) openApps(false);
  else if (settings && location.pathname === BRAINS) openBrains(false);
  else if (settings && location.pathname === HISTORY) openHistory(false);
  else if (settings && location.pathname === SCHEDULES) openSchedules(false);
  else if (settings && location.pathname === SKILLS) openSkills(false);
  else if (settings && location.pathname === MOVE) openMove(false);
  else if (settings) await openSettings(false);
  // a chat an alert's click opened with no shell open (`?chat=`) too:
  // `?chat=` is an address any page may send its tab to, so its load is
  // no sign. An alert comes as its agent replies, so its computer is
  // awake then, and for the idle wait after (computer.js `prewake`).
  // an ask's link keeps its path until the ask is answered or gone
  else if (pick) openChat(pick, !state.focusAsk);
  else if (state.guest) guestHome(seat()?.offer);
  else if (!state.focusAsk) onboarding.nothingYet();
  if (state.focusAsk) renderComputer();
  // owed beside what was asked: made there, its seat waited for, nothing
  // said over it; a making a reload cut short beside it, or unknown, asked
  // again (`resumeFirstRun`: their seat, if it was unread)
  if (!settings && owed === "owed") creatingAgent(seat()?.seat ? {} : null);
  else if (!settings && (beside || owed !== "not owed")) resumeFirstRun().catch(() => {});
  // an invite waits, and nothing it shares is open yet: a phone's sidebar,
  // where it is answered, shows over the page
  // after a reload for a new release, its windows where they were
  reopenWindows(settings);
}

// ---- a guest (`GET /api/seat`'s `guest`: no seat, and no plan of their
// own) sees and edits what is shared with them, and makes nothing
// (decision 49), so no button offers to make something ----
function setGuest(guest) {
  state.guest = guest;
  renderChats();
  renderApps();
  renderHeading();
}
// With no chat to show: the first app shared with them in its window, and
// beside it what a guest may do, what a seat gives (the welcome's; where
// nothing is sold, that seats are not open, and no Get a seat), and who is
// signed in, with another account.
function guestHome(offer) {
  const app = shown(apps())[0];
  if (app) openApp(app.name);
  const seat = el("a", "allow", "Get a seat");
  seat.href = WELCOME;
  seat.onclick = (e) => {
    e.preventDefault();
    at(WELCOME);
    welcome().catch((err) => notice("This page did not load", err.message));
  };
  notice("You're a guest", [`You see and edit what people share with you, once you accept their invite. ${seatGives(offer)}`, noSeatSaid()], [...(offer ? [seat] : []), switchForm("/", "allow")]);
}

// a chat's alert clicked with no shell open (alerts-sw.js): that chat
const alerted = location.pathname === "/" ? new URLSearchParams(location.search).get("chat") : null;
if (alerted) {
  state.current = alerted;
  history.replaceState(null, "", "/");
}
// A deploy going out as the page starts (503 `deploying`): it says
// Updating where the page goes, and starts again by itself as reads wait
// (3 s doubling to 30 s, for READ_DEPLOY_WAIT_MS), then offers Try again;
// any other failure is said as it is.
const starts = { since: null, wait: 3000, timer: null };
function startOrWait() {
  clearTimeout(starts.timer);
  start().then(() => { starts.since = null; starts.wait = 3000; }, (e) => {
    showLayout();
    const deploying = e.status === 503 && e.code === "deploying";
    if (deploying) starts.since ??= Date.now();
    if (!deploying) return notice("This page did not load", e.message);
    if (Date.now() - starts.since >= READ_DEPLOY_WAIT_MS) {
      starts.since = null;
      starts.wait = 3000;
      const again = el("button", "primary", "Try again");
      again.onclick = () => { again.disabled = true; startOrWait(); };
      return notice("This page did not load", null, again);
    }
    notice(UPDATING);
    starts.timer = setTimeout(startOrWait, starts.wait);
    starts.wait = Math.min(starts.wait * 2, 30_000);
  });
}
startOrWait();
