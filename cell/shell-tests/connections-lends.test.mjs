// cell/shell/connections.js's lent apps (FIN-1066): a connected
// connection's sheet lists each app of the person's it is lent to, by its
// title, with Remove (`DELETE /api/connections/{provider}/apps/{app}`); one
// made again since (`current: false`) says so, with Lend again; and Lend to
// an app… picks one of their own apps, says what a lend lets its editors do,
// and only then lends (`PUT …`). Every lend shows, connected or not, so each
// can be taken back.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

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
  addEventListener() {}
}
const walk = (n) => (n && typeof n === "object" ? [n, ...(n.children ?? []).flatMap(walk)] : []);

// The section's factory with the shell's list of `fragments`, each API call
// kept (`calls`) and answered by `answer`, and each reload's notice (`reloads`).
function connections(fragments, answer = () => ({})) {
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
  const calls = [];
  const reloads = [];
  const titles = new Map(fragments.map((f) => [f.name, f.title]));
  const made = createConnections({
    api: async (method, path, body) => {
      calls.push([method, path, body]);
      return answer(method, path, body);
    },
    el: (tag, cls, text) => new Node(tag, cls, typeof text === "string" ? text : ""),
    section: (title) => new Node("section", null, title),
    named: () => {},
    seg: (s) => s,
    computer: () => ({ agents: [] }),
    getAgents: () => new Map(),
    computerIs: () => false,
    asks: { now: () => 0, current: () => true },
    isOpen: () => true,
    reopenSettings: async (failed = null) => {
      reloads.push(failed);
    },
    fragments: () => fragments,
    own: (f) => f.role === "owner",
    titleOf: (name) => titles.get(name) ?? name,
  });
  return { ...made, calls, reloads };
}

const mine = [
  { name: "calendar--k3x9", title: "Calendar", kind: "app", role: "owner" },
  { name: "notes--m4p2", title: "Notes", kind: "app", role: "owner" },
  { name: "shared--q7r8", title: "Shared", kind: "app", role: "editor" },
  { name: "ada--z2z2", title: "Ada", kind: "chat", role: "owner" },
];
const google = (over = {}) => ({
  provider: "google",
  name: "Google",
  kind: "connection",
  state: "connected",
  access: "read",
  accesses: ["read", "write"],
  granted: ["https://www.googleapis.com/auth/calendar.readonly"],
  scopeNames: { "https://www.googleapis.com/auth/calendar.readonly": "Calendar (read)" },
  ...over,
});
const lentAt = Date.UTC(2026, 11, 3);

const apps = (s) => walk(s).filter((n) => n.className === "provider-app");
const button = (s, action) => walk(s).find((n) => n.tag === "button" && n.dataset.action === action);
const textOf = (n) => walk(n).map((c) => c.textContent).join(" ");

test("each lent app is listed by its title, since when it was lent, with Remove", () => {
  const { connectionsSection } = connections(mine);
  const s = connectionsSection({ providers: [google({ apps: [{ app: "calendar--k3x9", lentAt, current: true }] })] }, null);
  const rows = apps(s);
  assert.equal(rows.length, 1);
  assert.equal(rows[0].dataset.app, "calendar--k3x9");
  assert.equal(rows[0].dataset.state, "lent");
  assert.match(textOf(rows[0]), /Calendar/);
  assert.match(textOf(rows[0]), /Lent since/);
  assert.ok(button(rows[0], "unlend"), "a Remove");
  assert.equal(button(rows[0], "lend-again"), undefined, "lent now: nothing to lend again");
});

test("Remove takes it back: DELETE at the encoded path, then settings read again", async () => {
  const { connectionsSection, calls, reloads } = connections(mine);
  const s = connectionsSection({ providers: [google({ apps: [{ app: "calendar--k3x9", lentAt, current: true }] })] }, null);
  await button(apps(s)[0], "unlend").onclick();
  assert.deepEqual(calls, [["DELETE", "/api/connections/google/apps/calendar--k3x9", undefined]]);
  assert.deepEqual(reloads, [null]);
});

test("Lend to an app… picks among their own apps, says what it lends, and lends only on the second press", async () => {
  const { connectionsSection, calls, reloads } = connections(mine);
  const s = connectionsSection({ providers: [google({ apps: [{ app: "calendar--k3x9", lentAt, current: true }] })] }, null);
  const offer = walk(s).find((n) => n.className === "provider-lend");
  assert.equal(offer.hidden, true, "the picker waits for the press");
  button(s, "lend").onclick();
  assert.equal(offer.hidden, false);
  assert.equal(calls.length, 0, "nothing lent on the first press");
  const pick = walk(offer).find((n) => n.tag === "select");
  // their own apps, none lent now: not another's, not a chat
  assert.deepEqual(pick.children.map((o) => [o.value, o.textContent]), [["notes--m4p2", "Notes"]]);
  const consent = walk(offer).find((n) => n.className.includes("provider-lend-consent")).textContent;
  assert.match(consent, /Anyone who can edit Notes can make it act as you at Google/);
  assert.match(consent, /every Google account/);
  assert.match(consent, /Calendar \(read\)/);
  assert.match(consent, /share link/);
  await button(offer, "confirm-lend").onclick();
  assert.deepEqual(calls, [["PUT", "/api/connections/google/apps/notes--m4p2", {}]]);
  assert.deepEqual(reloads, [null]);
});

test("an app made again since is lent nothing: it says so, and Lend again asks before it lends that one", async () => {
  const { connectionsSection, calls } = connections(mine);
  const s = connectionsSection({ providers: [google({ apps: [{ app: "calendar--k3x9", lentAt, current: false }] })] }, null);
  const row = apps(s)[0];
  assert.equal(row.dataset.state, "made-again");
  assert.match(textOf(row), /Made again since: lend it again/);
  assert.ok(button(row, "unlend"), "still removable");
  button(row, "lend-again").onclick();
  const offer = walk(s).find((n) => n.className === "provider-lend");
  assert.equal(offer.hidden, false);
  const pick = walk(offer).find((n) => n.tag === "select");
  assert.equal(pick.value, "calendar--k3x9");
  assert.equal(calls.length, 0);
  await button(offer, "confirm-lend").onclick();
  assert.deepEqual(calls, [["PUT", "/api/connections/google/apps/calendar--k3x9", {}]]);
});

test("a refused removal is said over settings", async () => {
  const refused = Object.assign(new Error("google is not lent to calendar--k3x9"), { status: 404 });
  const { connectionsSection, reloads } = connections(mine, () => {
    throw refused;
  });
  const s = connectionsSection({ providers: [google({ apps: [{ app: "calendar--k3x9", lentAt, current: true }] })] }, null);
  await button(apps(s)[0], "unlend").onclick();
  assert.deepEqual(reloads, [["That was not changed", "google is not lent to calendar--k3x9"]]);
});

test("a disconnected connection still lists its lends, removable, and offers no new one", () => {
  const { connectionsSection } = connections(mine);
  const s = connectionsSection({ providers: [google({ state: "not_connected", granted: undefined, apps: [{ app: "calendar--k3x9", lentAt, current: false }] })] }, null);
  const row = apps(s)[0];
  assert.ok(button(row, "unlend"));
  assert.equal(button(s, "lend"), undefined);
  assert.equal(button(row, "lend-again"), undefined);
});

test("no lend and nothing to lend to: no Apps block on a disconnected row; a connected one says none is lent", () => {
  const { connectionsSection } = connections(mine);
  const off = connectionsSection({ providers: [google({ state: "not_connected" })] }, null);
  assert.equal(walk(off).filter((n) => n.className === "provider-block provider-apps").length, 0);
  const on = connectionsSection({ providers: [google()] }, null);
  const block = walk(on).find((n) => n.className === "provider-block provider-apps");
  assert.match(textOf(block), /Not lent to any app/);
  assert.ok(button(on, "lend"));
});
