// cell/shell/computer.js's pre-wake (Paul, 2026-11-18: a computer is
// awake while it is used, then twenty minutes; only real interaction is a
// use): as its person picks a chat or opens the launcher (shell.js calls
// `prewake` for each), the shell races their computer's start with their
// own wake (`POST …/wake`, held the idle wait). Only another such sign
// asks again, one ask a minute at most: nothing the page does on its own
// (a timer, the tab shown again) asks, so a tab left open lets the
// computer sleep. The real `createComputer`, its page faked as far as the
// pre-wake.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createComputer } from "../shell/computer.js";
import { createLauncher } from "../shell/launcher.js";
import { KIND } from "../shell/frame-messages.js";
import { readFileSync } from "node:fs";

const COMPUTER = "computer:aa";
const WAKE = `/api/computers/${COMPUTER}/wake`;
const settle = () => new Promise((r) => setTimeout(r, 0));

// The page's clock and timers, a test's: nothing runs unless it ticks.
function clock(start) {
  let now = start;
  let next = 1;
  const due = new Map();
  return {
    now: () => now,
    pending: () => [...due.values()].map((t) => t.at),
    setTimeout(fn, ms) {
      due.set(next, { at: now + ms, fn });
      return next++;
    },
    clearTimeout(id) {
      due.delete(id);
    },
    tick(ms) {
      now += ms;
      for (const [id, t] of [...due]) {
        if (t.at <= now) {
          due.delete(id);
          t.fn();
        }
      }
    },
  };
}

// The shell as far as its computer's pre-wake: its view (`phase`), the first
// run (`setup`), the page shown or hidden, and every call it makes, each
// answered at once with the view (awake, once a wake has asked), or refused
// while `refusing` is set.
function page(t, { phase = "asleep", setup = false, start = 1_700_000_000_000 } = {}) {
  const listeners = [];
  globalThis.document = {
    hidden: false,
    addEventListener: (type, fn) => listeners.push({ type, fn }),
    removeEventListener: (type, fn) => listeners.splice(listeners.findIndex((l) => l.type === type && l.fn === fn) >>> 0, 1),
    getElementById: () => null,
  };
  globalThis.MutationObserver = class {
    observe() {}
    disconnect() {}
  };
  const c = clock(start);
  const shell = { computer: { computer: COMPUTER, phase, generation: 3, notices: [], agents: [] }, setup };
  const calls = [];
  const it = { refusing: null };
  const api = (method, path) => {
    calls.push({ method, path, at: c.now() });
    return it.refusing ? Promise.reject(it.refusing) : Promise.resolve({ ...shell.computer, phase: "awake" });
  };
  const stub = () => ({ append() {}, replaceChildren() {}, dataset: {}, classList: { add() {} } });
  const ui = createComputer({
    api, el: stub, seg: (s) => s, named: (n) => n, section: stub, line: stub, actionLine: stub,
    computer: () => shell.computer, notices: () => [], agents: () => new Map(), computerFailed: () => false, setupPending: () => shell.setup,
    made: () => {}, computerIs: (v) => (shell.computer = v), openScreen: () => {}, markOffer: () => {}, reads: () => ({}), load: async () => {}, openPage: () => {},
    timers: c, now: c.now,
  });
  t.after(() => ui.dispose());
  return Object.assign(it, {
    ui, calls, clock: c, shell,
    // the routes the page posted to its computer, in order
    posted: () => calls.filter((x) => x.method === "POST").map((x) => x.path),
    // the page shown again, or hidden (the browser's `visibilitychange`)
    shown(visible) {
      document.hidden = !visible;
      for (const l of listeners.filter((l) => l.type === "visibilitychange")) l.fn();
    },
  });
}

test("a sign asks the owner's wake", async (t) => {
  const p = page(t);
  p.ui.prewake();
  assert.deepEqual(p.posted(), [WAKE]);
  await settle();
  assert.equal(p.shell.computer.phase, "awake", "its answer is the computer's view, taken");
});

test("a tab left open asks nothing more: no timer of its own renews the pre-wake", (t) => {
  const p = page(t);
  p.ui.prewake();
  assert.deepEqual(p.clock.pending(), [], "it set no timer");
  for (let i = 0; i < 40; i++) p.clock.tick(60_000);
  assert.deepEqual(p.posted(), [WAKE], "forty minutes open, one wake: the computer sleeps twenty minutes after it");
});

test("each sign the person gives asks again, signs within a minute of the last ask one sign, while the computer is awake too", async (t) => {
  const p = page(t);
  p.ui.prewake();
  await settle();
  assert.equal(p.shell.computer.phase, "awake");
  // chats picked in turn: a sign every 20 s for three minutes
  for (let s = 20; s <= 180; s += 20) {
    p.clock.tick(20_000);
    p.ui.prewake();
  }
  const at = p.calls.map((x) => x.at - p.calls[0].at);
  assert.deepEqual(at, [0, 60_000, 120_000, 180_000], "each ask holds it the idle wait, the next sign within it renewing it");
  // and then nothing for as long as the person gives no sign
  p.clock.tick(20 * 60_000);
  assert.equal(p.calls.length, 4);
});

test("the tab shown again is no sign: it asks nothing; and a hidden page asks nothing for a sign either", (t) => {
  const p = page(t);
  p.shown(false);
  p.shown(true);
  assert.deepEqual(p.posted(), [], "back to the tab: the next sign asks, not the tab");
  p.shown(false);
  p.ui.prewake();
  assert.deepEqual(p.posted(), [], "hidden: no one is there");
  p.shown(true);
  p.ui.prewake();
  assert.deepEqual(p.posted(), [WAKE]);
});

test("a computer that won't wake, or one the first run has not set up, is not pre-woken", (t) => {
  const p = page(t, { phase: "wont_wake" });
  p.ui.prewake();
  p.shown(true);
  assert.deepEqual(p.posted(), [], "won't wake: the next start is its owner's to ask for");
  const q = page(t, { setup: true });
  q.ui.prewake();
  assert.deepEqual(q.posted(), [], "the first run starts it once its agent is in its chat");
  q.shell.setup = false;
  q.ui.prewake();
  assert.deepEqual(q.posted(), [WAKE]);
});

test("a wake refused (no credit, a deploy) is quiet, and the next is asked on the next thing the person does", async (t) => {
  const p = page(t);
  p.refusing = Object.assign(new Error("no credit"), { status: 402 });
  p.ui.prewake();
  await settle();
  assert.equal(p.shell.computer.phase, "asleep", "a refusal is no view");
  p.refusing = null;
  p.clock.tick(60_000);
  p.ui.prewake();
  await settle();
  assert.deepEqual(p.posted(), [WAKE, WAKE]);
  assert.equal(p.shell.computer.phase, "awake");
});

// A computer per agent (FIN-1223): a sign wakes the computers of the
// agents the person is about to use (shell.js `wakeTargets`: the open
// chat's), each on its own minute, and none that won't wake.
test("a sign wakes each computer the open chat's agents run on, each on its own minute", (t) => {
  const p = page(t);
  const theirs = { computer: "computer:bb", agentsOwn: true, phase: "asleep", generation: 1, notices: [], agents: [] };
  const broken = { computer: "computer:cc", agentsOwn: true, phase: "wont_wake", generation: 1, notices: [], agents: [] };
  let targets = [p.shell.computer, theirs, broken];
  const ui = createComputer({
    api: (method, path) => { p.calls.push({ method, path, at: p.clock.now() }); return Promise.resolve({}); },
    el: () => ({}), seg: (s) => s, named: (n) => n, section: () => ({}), line: () => ({}), actionLine: () => ({}),
    computer: () => p.shell.computer, computers: () => [p.shell.computer, theirs, broken], wakeTargets: () => targets,
    notices: () => [], computerFailed: () => false, setupPending: () => false,
    made: () => {}, computerIs: () => {}, openScreen: () => {}, markOffer: () => {}, reads: () => ({}), load: async () => {}, openPage: () => {},
    timers: p.clock, now: p.clock.now,
  });
  t.after(() => ui.dispose());
  ui.prewake();
  assert.deepEqual(p.posted(), [WAKE, "/api/computers/computer:bb/wake"], "each, once; one that won't wake is its owner's to restart");
  p.clock.tick(20_000);
  targets = [theirs];
  ui.prewake();
  assert.equal(p.posted().length, 2, "within its minute, the same sign");
  p.clock.tick(40_000);
  ui.prewake();
  assert.deepEqual(p.posted().slice(2), ["/api/computers/computer:bb/wake"], "a minute on, only the computer now asked for");
});

// The launcher as far as its pre-wake (review of #1351): the person's own
// opening (its button, ⌘K in the shell) races their computer's start; a
// framed page's ask (`openLauncher`, which a page's code may send on its
// own, late, while its frame keeps focus) opens it and asks nothing. The
// real `createLauncher`, its page stood in for by elements that take
// whatever is asked of them.
function element(own = {}) {
  const t = { dataset: {}, style: { setProperty() {} }, children: [], classList: { add() {}, remove() {}, toggle() {}, contains: () => false }, value: "", hidden: false, open: false, offsetParent: null, textContent: "", ...own };
  return new Proxy(t, {
    get: (o, k) => (k in o || typeof k === "symbol" ? o[k] : () => element()),
    set: (o, k, v) => ((o[k] = v), true),
  });
}
function launcherPage(t, messages = []) {
  const listeners = [];
  const els = new Map();
  // the input keeps what listens to it; every element made is kept (`made`)
  const listening = () => ({ heard: {}, addEventListener(type, fn) { this.heard[type] = fn; } });
  const $ = (id) => {
    if (!els.has(id)) els.set(id, element(id === "search-dialog" ? { showModal() { this.open = true; } } : id === "workspace-search" ? listening() : {}));
    return els.get(id);
  };
  const made = [];
  const frameWindow = {};
  const frame = element({ dataset: { fragment: "talk--k3x9" }, contentWindow: frameWindow });
  globalThis.document = { activeElement: frame, querySelectorAll: () => [frame], elementFromPoint: () => null, addEventListener() {}, removeEventListener() {} };
  globalThis.addEventListener = (type, fn) => listeners.push({ type, fn });
  globalThis.matchMedia = () => ({ matches: true });
  t.after(() => { delete globalThis.addEventListener; delete globalThis.matchMedia; });
  const woken = [];
  createLauncher({
    $, el: (tag, cls, text) => { const e = element({ tag, cls, textContent: text ?? "" }); made.push(e); return e; },
    api: async (method, path) => (path.startsWith("/api/search") ? { fragments: [{ name: "talk--k3x9", kind: "chat" }], messages } : {}),
    seg: (s) => s, state: { fragments: [], agents: new Map(), current: null },
    byName: (name) => ({ name, kind: "chat" }), isChat: () => true, titleOf: (n) => n, chatTitle: (n) => n, mark: () => element(), iconOf: () => element(),
    primaryAgent: () => null, newChatAgent: () => null, agentsOwnChat: () => null, UNTITLED: "New chat",
    openChat() {}, openApp() {}, chatFrame() {}, composeIn() {}, newChat: async () => null, leaveSidebar() {}, closeMenu() {}, notice() {},
    prewake: () => woken.push("wake"), originOf: async () => "https://talk--k3x9.example", offers: () => false,
    views: () => 0, busy: () => false, setupChat: () => null,
  });
  const fire = async (type, event) => { for (const l of listeners.filter((l) => l.type === type)) await l.fn(event); };
  return { $, woken, frame, frameWindow, fire, made };
}

test("a framed page's ask opens the launcher and wakes nothing, however late it comes: only the person's own opening races their computer", async (t) => {
  const p = launcherPage(t);
  await p.fire("message", { data: { fragment: KIND.openLauncher }, source: p.frameWindow, origin: "https://talk--k3x9.example" });
  assert.equal(p.$("search-dialog").open, true, "the frame's ask opened it");
  assert.deepEqual(p.woken, [], "a page's ask, which it may send on its own, renews no hold");
  p.$("search-dialog").open = false;
  p.$("sidebar-new-chat").onclick();
  assert.deepEqual(p.woken, ["wake"], "its button, pressed in the shell");
  p.$("search-dialog").open = false;
  await p.fire("keydown", { metaKey: true, code: "KeyK", preventDefault() {} });
  assert.deepEqual(p.woken, ["wake", "wake"], "⌘K in the shell");
});

test("a retained hit shows the snippet without an open action even with a stale list", async (t) => {
  const p = launcherPage(t, [{ retained: true, fragment: "old--abcd", seq: 3, at: 5, snippet: "two peppers" }]);
  await p.fire("message", { data: { fragment: KIND.openLauncher }, source: p.frameWindow, origin: "https://talk--k3x9.example" });
  const input = p.$("workspace-search");
  input.value = "peppers";
  input.heard.input();
  await new Promise((r) => setTimeout(r, 300));
  const copy = p.made.find((e) => e.cls === "search-result search-retained");
  assert.equal(copy.tag, "div");
  assert.equal(Object.hasOwn(copy, "onclick"), false);
  assert.ok(p.made.some((e) => e.cls === "search-snippet" && e.textContent === "two peppers"));
  assert.ok(!p.made.some((e) => e.dataset.fragment === "old--abcd"));
});

test("a chat picked from the launcher's results is a pick: it races the computer, however the launcher was opened or long ago", async (t) => {
  const p = launcherPage(t);
  // opened by a framed page's ask: no wake for that
  await p.fire("message", { data: { fragment: KIND.openLauncher }, source: p.frameWindow, origin: "https://talk--k3x9.example" });
  assert.deepEqual(p.woken, []);
  const input = p.$("workspace-search");
  input.value = "talk";
  input.heard.input();
  await new Promise((r) => setTimeout(r, 300));
  const row = p.made.find((e) => e.cls === "row search-result" && e.dataset.fragment === "talk--k3x9");
  assert.ok(row, "the chat found is a row");
  row.onclick();
  assert.deepEqual(p.woken, ["wake"], "the person's pick of a result");
});

// shell.js itself does not load here (it is the page), so its wirings
// are read from its source: Continue's Open (continue.js
// `navigation.openChat`) is a pick, through `pickChat`; the chat its start
// opens (`?chat=` included, which any page may send its tab to) is not.
test("shell.js: Continue's chats are picks (`pickChat`); the chat its start opens, `?chat=` included, is no pick", () => {
  const shell = readFileSync(new URL("../shell/shell.js", import.meta.url), "utf8");
  const continuing = shell.slice(shell.indexOf("const continuing = createContinue("), shell.indexOf("const sessionArchive = createSessionArchive("));
  assert.match(continuing, /navigation: \{ openChat: pickChat, leaveSidebar \}/, "Continue opens its chats as picks");
  const start = shell.slice(shell.indexOf("async function start(open)"), shell.indexOf("// ---- a guest"));
  assert.match(start, /else if \(pick\) openChat\(pick, !state\.focusAsk\);/, "start opens its chat as a load, not a pick");
  assert.doesNotMatch(start, /\b(pickChat|prewake)\(/, "nothing in start wakes the computer");
});

// Codex on FIN-1223: an agent's own computer is named by its agent's key,
// and a name deleted and made again is another agent, with another
// computer: no making of one is kept past its answer. Their own is made
// once. Asks at once share one making.
test("an agent's own computer is asked for again at each making, asks at once sharing one; their own is made once", async (t) => {
  const p = page(t);
  const agentMakings = () => p.calls.filter((x) => x.method === "POST" && x.path === "/api/computers").length;
  const [a, b] = [p.ui.computerOf("rook--abcd"), p.ui.computerOf("rook--abcd")];
  assert.equal(a, b, "asks at once share one making");
  await a;
  await settle();
  await p.ui.computerOf("rook--abcd");
  assert.equal(agentMakings(), 2, "its agent deleted and made again under its name: asked again");
  await p.ui.computerOf();
  await p.ui.computerOf();
  assert.equal(agentMakings(), 3, "their own, once");
});
