// cell/shell/connections.js's provider cards (FIN-458): a provider's name
// for people is the platform's (`ProviderView.name`), and a new shell may
// read an older release's `/api/connections` (a deploy going out, rolled
// back, a reload the release watcher put off), whose rows have none: it
// says the provider's id then, and Settings still draws.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { readFileSync } from "node:fs";
import { test } from "node:test";
import assert from "node:assert/strict";
import { createConnections } from "../shell/connections.js";

class Node {
  constructor(tag, cls, text) {
    Object.assign(this, { tag, className: cls ?? "", textContent: text ?? "", children: [], dataset: {}, attrs: {}, hidden: false });
    this.classList = { add: () => {}, remove: () => {}, toggle: () => {} };
    this.style = {};
  }
  append(...c) {
    for (const child of c) if (child instanceof Node) child.parentNode = this;
    this.children.push(...c);
  }
  prepend(...c) {
    this.children.unshift(...c);
  }
  replaceChildren(...c) {
    this.children = [...c];
  }
  setAttribute(k, v) {
    this.attrs[k] = v;
  }
  setAttributeNS(_, k, v) {
    this.attrs[k] = v;
  }
  addEventListener(event, fn) {
    (this.listeners ??= []).push({ event, fn });
  }
  showModal() { this.open = true; }
  focus() {}
  close() {
    this.open = false;
    for (const { event, fn } of this.listeners) if (event === "close") fn();
  }
  remove() {
    this.parentNode.children = this.parentNode.children.filter(child => child !== this);
  }
  removeAttribute(k) { delete this.attrs[k]; }
  get isConnected() { return true; }
}
const walk = (n) => (n && typeof n === "object" ? [n, ...(n.children ?? []).flatMap(walk)] : []);

function connections(options = {}) {
  globalThis.MutationObserver ??= class {
    observe() {}
    disconnect() {}
  };
  globalThis.document = {
    createElementNS: (_, tag) => new Node(tag),
    createElement: (tag) => new Node(tag),
    getElementById: () => null,
    querySelector: () => null,
    addEventListener() {},
    removeEventListener() {},
  };
  return createConnections({
    api: async () => ({}),
    el: (tag, cls, text) => new Node(tag, cls, typeof text === "string" ? text : ""),
    section: (title) => new Node("section", null, title),
    named: () => {},
    seg: (s) => s,
    computer: () => ({ agents: [] }),
    getAgents: () => new Map(),
    computerIs: () => false,
    asks: { now: () => 0, current: () => true },
    isOpen: () => true,
    reopenSettings: async () => {},
    ...options,
  });
}

// The cards' names as drawn: each card's `.provider-name`.
const names = (s) => walk(s).filter((n) => n.className === "provider-name").map((n) => n.textContent);

test("an older release's rows, with no name: each card says its provider's id, and Settings draws", () => {
  const { connectionsSection } = connections();
  const old = { providers: [{ provider: "openrouter", kind: "key", state: "unset" }, { provider: "firecrawl", kind: "operator", state: "set", charged: 15000 }] };
  let drawn = null;
  assert.doesNotThrow(() => (drawn = connectionsSection(old, null)));
  assert.deepEqual(names(drawn), ["openrouter", "firecrawl"]);
});

test("this release's rows: each card says the platform's name", () => {
  const { connectionsSection } = connections();
  const rows = { providers: [{ provider: "openrouter", name: "OpenRouter", kind: "key", state: "unset" }] };
  assert.deepEqual(names(connectionsSection(rows, null)), ["OpenRouter"]);
});

// A connected account's chips, as drawn: each `.provider-chips` child.
const chips = (s) => walk(s).filter((n) => n.className === "provider-chips").flatMap((n) => n.children.map((c) => c.textContent));

test("a connection's chips are the granted scopes its row names, and no other: the shell knows no scope (FIN-509)", () => {
  const { connectionsSection } = connections();
  const row = {
    provider: "google",
    name: "Google",
    kind: "connection",
    state: "connected",
    granted: ["openid", "https://www.googleapis.com/auth/userinfo.email", "offline_access", "https://www.googleapis.com/auth/gmail.readonly", "https://www.googleapis.com/auth/drive", "https://example.test/unnamed"],
    scopeNames: { "https://www.googleapis.com/auth/gmail.readonly": "Gmail (read)", "https://www.googleapis.com/auth/drive": "Drive", "https://www.googleapis.com/auth/calendar": "Calendar" },
  };
  assert.deepEqual(chips(connectionsSection({ providers: [row] }, null)), ["Gmail (read)", "Drive"]);
  // a row that names none (an older release's, or a config without them) draws no chip, and still draws
  const { scopeNames: _, ...unnamed } = row;
  assert.deepEqual(chips(connectionsSection({ providers: [unnamed] }, null)), []);
});

test("Signal pairs in a provider sheet and switches to the picker without a fragment or iframe", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  const calls = [];
  let state = { offer: null, chats: [] };
  const api = async (method, path, body) => {
    calls.push(path);
    if (path.endsWith("/start")) state = { offer: { state: "qr", qr: { size: 2, dark: "1001" } }, chats: [] };
    if (path.endsWith("/chat")) state = { ...state, chats: [{ ...state.chats[0], ...body }] };
    return state;
  };
  const section = connections({ api, signal: { brains: () => [] } }).connectionsSection({ providers: [], signalReader: true });
  await flush();
  const find = cls => walk(section).find(n => n.className === cls);
  assert.deepEqual(names(section), ["Signal"]);
  assert.equal(find("provider-foot").textContent, "Not connected");
  find("provider-open").onclick();
  assert.ok(find("activity-spinner"));
  await flush();
  assert.equal(find("provider-sheet").open, true);
  const svg = walk(section).find(n => n.attrs.class === "signal-qr");
  assert.equal(svg.attrs.stroke, "none");
  assert.deepEqual(svg.children.map(n => [n.attrs.fill, n.attrs.stroke]), [["#fff", "none"], ["#000", "none"]]);
  const css = readFileSync(new URL("../shell/shell.css", import.meta.url), "utf8");
  const rule = css.match(/\.signal-qr\s*\{([^}]+)\}/)[1];
  for (const style of ["fill: none", "stroke: none", "stroke-width: 0"]) assert.ok(rule.includes(style));
  assert.ok(!walk(section).some(n => n.tag === "iframe"));
  state = { offer: { state: "linked" }, accountHint: "9876", chats: [] };
  t.mock.timers.tick(600);
  await flush();
  assert.equal(find("provider-status-text").textContent, "Connected · •••• 9876");
  assert.ok(find("activity-spinner"));
  assert.ok(find("signal-skeleton"));
  assert.equal(find("signal-search"), undefined);
  assert.equal(find("signal-brain"), undefined);
  state = { ...state, chats: [{ name: "Alice", chatId: "dm:a", optedIn: false }] };
  t.mock.timers.tick(800);
  await flush();
  assert.ok(find("signal-search"));
  assert.equal(find("signal-brain"), undefined);
  const refresh = walk(section).find(n => n.textContent === "Refresh");
  const refreshing = refresh.onclick();
  assert.equal(refresh.disabled, true);
  assert.equal(refresh.textContent, "Refreshing…");
  await refreshing;
  assert.equal(refresh.disabled, false);
  assert.equal(find("provider-switch").attrs["aria-pressed"], "false");
  const sharing = find("provider-switch").onclick();
  assert.equal(find("provider-switch").attrs["aria-busy"], "true");
  assert.equal(find("provider-switch").attrs["aria-pressed"], "false");
  await sharing;
  assert.equal(find("provider-switch").attrs["aria-pressed"], "true");
  assert.equal(find("provider-foot").textContent, "Connected · 1 chat shared");
  find("provider-sheet").close();
  t.mock.timers.tick(10_000);
  assert.deepEqual(calls, ["/api/signal/state", "/api/signal/start", "/api/signal/state", "/api/signal/state", "/api/signal/refresh", "/api/signal/chat"]);
});

test("Signal keeps polling and sharing during refresh, including a later group matching the search", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  const pending = Promise.withResolvers();
  let state = { offer: { state: "linked" }, chats: [{ chatId: "dm:a", name: "Alice" }] };
  const api = async (method, path, body) => {
    if (path.endsWith("/refresh")) return pending.promise;
    if (path.endsWith("/chat")) state = { ...state, chats: state.chats.map(c => c.chatId === body.chatId ? { ...c, ...body } : c) };
    return state;
  };
  const section = connections({ api, signal: { brains: () => [] } }).connectionsSection({ providers: [], signalReader: true });
  const find = cls => walk(section).find(n => n.className === cls);
  await flush();
  find("provider-open").onclick();
  await flush();
  const stale = state;
  const refreshing = walk(section).find(n => n.textContent === "Refresh").onclick();
  find("signal-search").value = "wEeK";
  find("signal-search").oninput();
  state = { ...state, chats: [...state.chats, { chatId: "group:a+b/c=", name: "Weekend", kind: "group", memberCount: null }] };
  t.mock.timers.tick(6000);
  await flush();
  assert.ok(find("signal-group"));
  assert.equal(find("signal-search").value, "wEeK");
  await find("provider-switch").onclick();
  pending.resolve(stale);
  await refreshing;
  assert.equal(find("provider-switch").attrs["aria-pressed"], "true");
  find("provider-sheet").close();
});

test("only an advertised Signal reader draws a card or sends requests", async () => {
  const calls = [];
  const { connectionsSection } = connections({ signal: {}, api: async (_, path) => {
    calls.push(path);
    return { chats: [] };
  } });
  for (const flag of [undefined, false, "true"]) {
    const section = connectionsSection({ providers: [], signalReader: flag });
    await Promise.resolve();
    assert.deepEqual(names(section), []);
    assert.deepEqual(calls, []);
  }
  const section = connectionsSection({ signalReader: true, providers: [] });
  await Promise.resolve();
  assert.deepEqual(names(section), ["Signal"]);
  assert.deepEqual(calls, ["/api/signal/state"]);
});

test("Signal reads the archive, grants ingest before configuring, then revokes the previous destination", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  const state = { fragment: "archive--abcd", offer: { state: "linked" }, chats: [
    { name: "Alice", chatId: "dm:a", optedIn: true },
    { name: "Bob", chatId: "dm:b", optedIn: false },
  ] };
  const archive = { config: { brain: "old--abcd", wiki: "notes", paused: true }, chats: [{ chatId: "dm:a", sendToBrain: true }] };
  const writes = [];
  let reads = 0;
  const api = async (method, path, body) => {
    if (path.endsWith("/owner_state")) {
      assert.equal(path, "/api/f/archive--abcd/ops/owner_state");
      assert.deepEqual(body.input, {});
      reads++;
      return { result: structuredClone(archive) };
    }
    if (path.startsWith("/api/signal/") && !path.endsWith("/chat")) return state;
    writes.push([method, path, body?.input ?? body]);
    if (path.endsWith("/configure")) archive.config = body.input;
    if (path.endsWith("/chat")) archive.chats[0].sendToBrain = body.sendToBrain;
    return state;
  };
  const signal = { brains: () => [{ name: "new--abcd" }], titleOf: name => name.split("--")[0] };
  const section = connections({ api, signal }).connectionsSection({ providers: [], signalReader: true });
  const find = cls => walk(section).find(n => n.className === cls);
  await flush();
  find("provider-open").onclick();
  await flush();
  assert.ok(reads);
  const fields = () => walk(find("signal-brain"));
  const select = () => fields().find(n => n.tag === "select");
  const save = () => fields().find(n => n.textContent === "Save");
  const wiki = () => fields().find(n => n.tag === "input");
  const switches = () => fields().filter(n => n.className === "provider-switch");
  assert.equal(select().value, "old--abcd");
  assert.equal(wiki().value, "notes");
  assert.ok(fields().some(n => /paused/i.test(n.textContent)));
  assert.ok(walk(section).some(n => /your agents can read/i.test(n.textContent)));
  assert.ok(walk(section).some(n => /files already delivered/i.test(n.textContent)));
  assert.deepEqual(switches().map(n => n.attrs["aria-label"]), ["Sync to Brain, Alice"]);
  assert.equal(switches()[0].attrs["aria-pressed"], "true");
  await switches()[0].onclick();
  assert.deepEqual(writes.shift(), ["POST", "/api/signal/chat", { chatId: "dm:a", optedIn: true, sendToBrain: false }]);
  assert.equal(switches()[0].attrs["aria-pressed"], "false");
  select().value = "new--abcd";
  select().onchange();
  wiki().value = "people";
  wiki().oninput();
  state.accountHint = "1234";
  t.mock.timers.tick(6000);
  await flush();
  assert.equal(wiki().value, "people");
  await save().onclick();
  assert.deepEqual(writes.splice(0), [
    ["PUT", "/api/f/archive--abcd/grants", { target: "new--abcd", op: "ingest" }],
    ["POST", "/api/f/archive--abcd/ops/configure", { brain: "new--abcd", wiki: "people" }],
    ["DELETE", "/api/f/archive--abcd/grants/old--abcd/ingest", undefined],
  ]);
  select().value = "";
  select().onchange();
  await save().onclick();
  assert.deepEqual(writes, [
    ["DELETE", "/api/f/archive--abcd/grants/new--abcd/ingest", undefined],
    ["POST", "/api/f/archive--abcd/ops/configure", { brain: null, wiki: null }],
  ]);
  assert.equal(switches().length, 0);
  find("provider-sheet").close();
});

test("Signal keeps archived chats shared on cancel and waits for confirmation before purging", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  const chat = { name: "Alice", chatId: "dm:a", optedIn: true };
  let state = { offer: { state: "linked" }, fragment: "private--abc", chats: [chat] };
  const requests = [];
  const api = async (_, path, body) => {
    if (path.endsWith("/owner_state")) return { result: { config: {}, chats: [] } };
    if (path.endsWith("/chat")) {
      requests.push(body);
      if (!body.confirm) return { confirm: true };
      state = { ...state, chats: [{ ...chat, optedIn: false }] };
    }
    return state;
  };
  let approve = false;
  globalThis.confirm = message => {
    assert.match(message, /delete its archived messages/);
    return approve;
  };
  t.after(() => { delete globalThis.confirm; });
  const section = connections({ api, signal: { brains: () => [] } }).connectionsSection({ providers: [], signalReader: true });
  const find = cls => walk(section).find(n => n.className === cls);
  await flush();
  find("provider-open").onclick();
  await flush();
  assert.ok(find("quiet signal-archive"));
  await find("provider-switch").onclick();
  assert.equal(requests.length, 1);
  assert.equal(find("provider-switch").attrs["aria-pressed"], "true");
  assert.equal(find("provider-switch").disabled, false);
  assert.equal(find("signal-pending"), undefined);
  approve = true;
  await find("provider-switch").onclick();
  assert.deepEqual(requests.map(r => !!r.confirm), [false, false, true]);
  assert.equal(find("provider-switch").attrs["aria-pressed"], "false");
  find("provider-sheet").close();
});

test("Signal modal shows a linking spinner between QR scan and connection", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  const state = { offer: { state: "linking" }, chats: [] };
  const section = connections({ api: async () => state, signal: { brains: () => [] } }).connectionsSection({ providers: [], signalReader: true });
  const find = cls => walk(section).find(n => n.className === cls);
  await flush();
  find("provider-open").onclick();
  await flush();
  const box = find("signal-code");
  assert.ok(walk(box).some(n => n.className === "activity-spinner"));
  assert.ok(walk(box).some(n => n.textContent === "Linking your Signal account…"));
  find("provider-sheet").close();
});

test("Signal modal keeps 800ms polling during initial link and after manual Refresh even once contacts load", async t => {
  t.mock.timers.enable({ apis: ["setTimeout", "Date"] });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  let state = { offer: { state: "qr", qr: { size: 21, dark: "1".repeat(441) } }, chats: [] };
  let polls = 0;
  const api = async (method, path) => {
    if (path.endsWith("/state") && method === "GET") polls++;
    return state;
  };
  const section = connections({ api, signal: { brains: () => [] } }).connectionsSection({ providers: [], signalReader: true });
  const find = cls => walk(section).find(n => n.className === cls);
  await flush();
  find("provider-open").onclick();
  await flush();
  // Transition into linked with 1 contact already loaded: must stay at 800ms, not drop to 6000ms!
  state = { offer: { state: "linked" }, chats: [{ chatId: "dm:a", kind: "dm", name: "Alice", optedIn: false }] };
  polls = 0;
  t.mock.timers.tick(600);
  await flush();
  assert.equal(polls, 1);
  t.mock.timers.tick(800);
  await flush();
  assert.equal(polls, 2);
  // After 45s settle window expires, polling drops back to 6000ms.
  t.mock.timers.tick(45_000);
  await flush();
  const afterSettle = polls;
  t.mock.timers.tick(800);
  await flush();
  assert.equal(polls, afterSettle);
  // Clicking Refresh re-enables 800ms polling immediately.
  const refresh = walk(section).find(n => n.tag === "button" && n.textContent === "Refresh");
  await refresh.onclick();
  await flush();
  t.mock.timers.tick(800);
  await flush();
  assert.equal(polls, afterSettle + 1);
  find("provider-sheet").close();
});

test("Signal reconnects a revoked device and retries expired or failed offers", async t => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const flush = () => new Promise(resolve => setImmediate(resolve));
  for (const phase of ["revoked", "expired", "error"]) {
    let state = { offer: { state: phase }, chats: [] };
    const calls = [];
    const api = async (method, path) => {
      if (method === "POST") {
        calls.push(path);
        state = { offer: { state: "qr", qr: { size: 1, dark: "1" } }, chats: [] };
      }
      return state;
    };
    const section = connections({ api, signal: {} }).connectionsSection({ signalReader: true });
    await flush();
    walk(section).find(n => n.className === "provider-open").onclick();
    await flush();
    assert.deepEqual(calls, []);
    const revoked = phase === "revoked";
    const retry = walk(section).find(n => n.textContent === (revoked ? "Reconnect" : "Try again"));
    await retry.onclick({ currentTarget: retry });
    assert.deepEqual(calls, [revoked ? "/api/signal/reconnect" : "/api/signal/start"]);
    assert.ok(walk(section).some(n => n.attrs.class === "signal-qr"));
    walk(section).find(n => n.className === "provider-sheet").close();
  }
});

async function signalControls(t, write, config = { brain: "old--abcd", wiki: "notes" }) {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const state = { fragment: "archive--abcd", offer: { state: "linked" }, chats: [{ name: "Alice", chatId: "dm:a", optedIn: true }] };
  const api = async (method, path, body) => {
    if (path.endsWith("/owner_state")) return { result: { config: { ...config }, chats: [] } };
    if (method === "GET") return state;
    return write(method, path, body);
  };
  const signal = { brains: () => [{ name: "new--abcd" }], titleOf: name => name };
  const section = connections({ api, signal }).connectionsSection({ providers: [], signalReader: true });
  const find = predicate => walk(section).find(predicate);
  await new Promise(resolve => setImmediate(resolve));
  find(n => n.className === "provider-open").onclick();
  await new Promise(resolve => setImmediate(resolve));
  const sheet = find(n => n.className === "provider-sheet");
  t.after(() => sheet.close());
  return {
    sheet, find,
    alert: () => find(n => n.attrs.role === "alert").textContent,
    save(value) {
      const select = find(n => n.tag === "select");
      select.value = value;
      select.onchange();
      return find(n => n.textContent === "Save").onclick();
    },
  };
}

test("Signal rolls back a new grant after configuration fails", async t => {
  const writes = [];
  const ui = await signalControls(t, (method, path) => {
    writes.push([method, path]);
    if (path.endsWith("/configure")) throw Error("invalid wiki");
  });
  await ui.save("new--abcd");
  assert.match(ui.alert(), /invalid wiki/);
  assert.deepEqual(writes.at(-1), ["DELETE", "/api/f/archive--abcd/grants/new--abcd/ingest"]);
});

for (const value of ["", "new--abcd"]) {
  test("Signal reports failed grant removal when " + (value ? "switching" : "clearing"), async t => {
    const writes = [];
    const ui = await signalControls(t, method => {
      writes.push(method);
      if (method === "DELETE") throw Error("offline");
      return {};
    });
    await ui.save(value);
    assert.deepEqual(writes, value ? ["PUT", "POST", "DELETE"] : ["DELETE"]);
    assert.match(ui.alert(), /old--abcd.*offline/);
  });
}

test("Signal keeps the disconnect warning visible after the next poll interval", async t => {
  globalThis.confirm = () => true;
  t.after(() => { delete globalThis.confirm; });
  const warning = "Archive was modified and left untouched.";
  const ui = await signalControls(t, () => ({ chats: [], offer: null, warning }));
  const disconnect = ui.find(n => n.textContent === "Disconnect");
  await disconnect.onclick({ currentTarget: disconnect });
  t.mock.timers.tick(6000);
  await new Promise(resolve => setImmediate(resolve));
  assert.ok(ui.sheet.open);
  assert.equal(ui.alert(), warning);
});

test("Signal retains a failed old grant removal across a settings refresh", async t => {
  const config = { brain: "old--abcd", wiki: "notes" };
  const removed = [];
  const ui = await signalControls(t, (method, path, body) => {
    if (path.endsWith("/configure")) Object.assign(config, body.input);
    if (method === "DELETE") {
      removed.push(path);
      if (removed.length === 1) throw Error("offline");
    }
    return {};
  }, config);
  await ui.save("new--abcd");
  t.mock.timers.tick(6000);
  await new Promise(resolve => setImmediate(resolve));
  assert.match(ui.alert(), /old--abcd.*offline/);
  const retry = ui.find(n => n.textContent === "Save");
  assert.equal(retry.disabled, false);
  await retry.onclick();
  assert.deepEqual(removed, Array(2).fill("/api/f/archive--abcd/grants/old--abcd/ingest"));
  assert.equal(ui.alert(), "");
});

test("Signal keeps the new grant and revokes the old one when configure committed despite a lost response", async t => {
  const config = { brain: "old--abcd", wiki: "notes" };
  const writes = [];
  const ui = await signalControls(t, (method, path, body) => {
    writes.push([method, path]);
    if (path.endsWith("/configure")) {
      Object.assign(config, body.input);
      throw Error("network reset");
    }
    return {};
  }, config);
  await ui.save("new--abcd");
  assert.equal(ui.alert(), "");
  assert.deepEqual(writes, [
    ["PUT", "/api/f/archive--abcd/grants"],
    ["POST", "/api/f/archive--abcd/ops/configure"],
    ["DELETE", "/api/f/archive--abcd/grants/old--abcd/ingest"],
  ]);
});
