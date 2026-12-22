// cell/shell/connections.js `createConnectors`: Settings' Telegram row, one
// per agent, and SimpleX's, as its connector's is the same (its own at the
// end). Which chat is whose is read, never guessed: each of the
// person's own chats with reach, its door as its owner reads it; a read
// that fails, or a list not read, shows no Set up (which would make a
// second chat beside one not read). Set up opens a bound chat's setup page;
// with none, it makes one, binds it as the agent's door, and opens its; a
// binding refused deletes the one it made. A bound chat's health is read
// beside its door (FIN-1294, B2): its trouble and a pause are said under its
// agent's name, a pause with its Resume. Run by `cargo xtask check` on the
// pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createConnectors } from "../shell/connections.js";

// a node as the section draws it: its tag, text, children and data
class Node {
  constructor(tag, cls, text) {
    Object.assign(this, { tag, className: cls ?? "", textContent: text ?? "", children: [], dataset: {}, hidden: false });
  }
  append(...c) {
    this.children.push(...c);
  }
  replaceChildren(...c) {
    this.children = [...c];
  }
  querySelectorAll(sel) {
    return sel === ":scope > h2" ? this.children.filter((c) => c.tag === "h2") : [];
  }
}
const all = (n) => [n, ...n.children.flatMap(all)];
const buttons = (row) => all(row).filter((n) => n.tag === "button");

// Robin's computer: two agents of theirs; their chats as the list says
const AGENTS = [{ fragment: "maple--a1b2", identity: "npub1maple" }, { fragment: "wren--c3d4", identity: "npub1wren" }];
const listOf = () => [
  { name: "maple-telegram--e5f6", kind: "chat", role: "owner", sharing: { reach: true }, agents: ["npub1maple"] },
  { name: "maple-chat--g7h8", kind: "chat", role: "owner" },
  { name: "keyed-chat--j9k2", kind: "chat", role: "owner", sharing: { reach: true } },
  { name: "sams-telegram--m3n4", kind: "chat", role: "viewer", sharing: { reach: true } },
];
const DOORS = { "maple-telegram--e5f6": { door: "telegram", agent: "maple--a1b2" }, "keyed-chat--j9k2": null };

// `link(name, body, doors)`: the binding's answer (its default binds it)
// `vault`: the person's Vault as its list answers it (none: its read fails)
// `computerRow`: SimpleX's row on an agent's computer, where it keeps one
// `messengers`: what the deployment offers, as their view names it (none: a release before it)
// `agents`: the agents on their computer
// `paused`, `refused`: each connector's health, as the platform and it say
// (none: nothing paused, no trouble); `sick`: those whose health reads fail
function world({ refuse = new Set(), listed = true, link = (name, body, doors) => (doors[name] = { door: name.includes("-simplex--") ? "simplex" : "telegram", agent: body.agent }), vault, computerRow, messengers, agents = AGENTS, paused = {}, refused = {}, sick = new Set() } = {}) {
  const doors = { ...DOORS };
  // the person's list as the platform holds it, and as this page last read it
  const server = listOf();
  const list = listOf();
  const asked = [];
  // each body of the API's writes, in order
  const bodies = [];
  const opened = [];
  const notices = [];
  // each chat Settings asked the shell to delete (its Remove)
  const removed = [];
  const at = { listed, loads: 0, made: 0, messengers };
  // each health read, apart from the reads and writes above
  const looked = [];
  const pauses = structuredClone(paused);
  const api = async (method, path, body) => {
    const health = path.match(/^\/api\/f\/([^/]+)\/(triggers|ops\/state)$/);
    if (health && (method === "GET") === (health[2] === "triggers")) {
      const [, name, what] = health;
      looked.push(`${name} ${what}`);
      if (sick.has(name)) throw Object.assign(new Error("refused"), { status: 500 });
      assert.ok(what === "triggers" || (typeof body?.id === "string" && body.id.length > 0 && body.input && Object.keys(body.input).length === 0), "a query called with an id, asking nothing");
      return what === "triggers" ? { triggers: [], paused: pauses[name] ?? [] } : { result: { refused: refused[name] ?? null }, replayed: false };
    }
    asked.push(`${method} ${path}`);
    if (method !== "GET") bodies.push(body);
    const door = path.match(/^\/api\/f\/([^/]+)\/door$/)?.[1];
    if (method === "GET" && door) {
      if (refuse.has(door)) throw Object.assign(new Error("refused"), { status: 500 });
      if (!(door in doors)) throw Object.assign(new Error("not found"), { status: 404 });
      return { bound: doors[door] };
    }
    if (method === "GET" && path === "/api/vault") {
      if (!vault) throw Object.assign(new Error("refused"), { status: 500 });
      return { secrets: vault };
    }
    if (method === "POST" && path === "/api/fragments") {
      const name = `${body.label}--n${++at.made}p4`;
      doors[name] = null;
      server.push({ name, kind: "chat", role: "owner" });
      return { name };
    }
    if (method === "POST" && door) {
      const answer = link(door, body, doors);
      // bound, it has reach, and its agent is in it (doors.rs)
      if (doors[door]) Object.assign(server.find((f) => f.name === door), { sharing: { reach: true }, agents: [AGENTS.find((a) => a.fragment === body.agent).identity] });
      return answer;
    }
    const lent = path.match(/^\/api\/vault\/([a-z0-9-]+)\/apps\/([a-z0-9-]+)$/);
    if (method === "PUT" && lent) {
      if (at.lendRefused) throw Object.assign(new Error("no secret telegram-maple--a1b2 in your vault"), { status: 404 });
      return { name: lent[1], apps: [{ app: lent[2], key: body.key }], setAt: 1 };
    }
    if (method === "DELETE" && /^\/api\/f\/[^/]+\/secrets\/[A-Z_]+$/.test(path)) return { ok: true, removed: false };
    const pause = path.match(/^\/api\/f\/([^/]+)\/pause$/)?.[1];
    if (method === "POST" && pause) {
      if (at.pauseRefused) throw Object.assign(new Error("not an editor of it"), { status: 403 });
      pauses[pause] = (pauses[pause] ?? []).filter((op) => op !== body.op);
      return { ok: true, op: body.op, paused: false };
    }
    if (method === "DELETE") {
      const name = path.split("/")[3];
      delete doors[name];
      server.splice(server.findIndex((f) => f.name === name), 1);
      return {};
    }
    throw new Error(`unexpected ${method} ${path}`);
  };
  const section = (title) => {
    const s = new Node("section", "settings-section");
    s.append(new Node("h2", null, title));
    return s;
  };
  const actionLine = (label, ...actions) => {
    const row = new Node("div", "settings-line settings-action-line");
    row.append(label, ...actions);
    return row;
  };
  // the page's listeners (`message`), and each frame it made, as `frameOf` makes one
  const listeners = [];
  globalThis.addEventListener = (type, fn) => type === "message" && listeners.push(fn);
  const frames = [];
  const frameOf = (src, title, name) => {
    const posted = [];
    const frame = { dataset: { src, fragment: name }, title, contentWindow: { postMessage: (m, origin) => posted.push([m, origin]) }, posted };
    frames.push(frame);
    return frame;
  };
  const originAt = (name) => `http://${name}.fragment.localhost`;
  // a message to the page, as the browser hands it to its listeners
  const message = async (e) => {
    for (const fn of listeners) await fn(e);
  };
  const telegram = createConnectors({
    api, el: (tag, cls, text) => new Node(tag, cls, text), section, actionLine, named: (node, f) => Object.assign(node, { textContent: f }), seg: (s) => s,
    computerAgents: () => agents, fragments: () => list, listed: () => at.listed, own: (f) => f.role === "owner", labelOf: (name) => name.replace(/--[a-z0-9]{4}$/, ""),
    connectorLabel: (agent, door) => `${agent.split("--")[0]}-${door}`, markOffer: (node, agent, what) => Object.assign(node, { offer: [agent, what] }),
    framed: (name, path) => `/auth/frame?name=${name}&return=${path}`, frameOf, originAt, pressSetup: () => 1, openSetup: (o) => opened.push(o), openChat: () => {}, removeChat: (name) => removed.push(name),
    titleOf: (agent) => `${agent[0].toUpperCase()}${agent.slice(1).split("--")[0]}`, computerRow, computerKey: () => "", messengers: () => at.messengers,
    notice: (...n) => notices.push(n), load: async () => {
      at.loads++;
      if (at.listFails) {
        at.listed = false;
        throw new Error("the list did not come");
      }
      list.splice(0, list.length, ...structuredClone(server));
      at.listed = true;
    },
  });
  let drawn = null;
  let sections = {};
  globalThis.document = { getElementById: (id) => sections[id] ?? null, querySelector: () => null };
  // `kind`: which connector's section (Telegram's, unless SimpleX's or
  // Slack's); `keep`: those drawn before stay on the page beside it
  const draw = (kind = "telegram", keep = false) => {
    drawn = kind === "simplex" ? telegram.simplexSection() : kind === "slack" ? telegram.slackSection() : telegram.telegramSection();
    sections = { ...(keep ? sections : {}), [`settings-${kind}`]: drawn };
    return drawn;
  };
  const rows = () => drawn.children.filter((c) => c.className.includes("settings-line"));
  const said = () => drawn.children.find((c) => c.tag === "p")?.textContent;
  const press = (i, text) => buttons(rows()[i]).find((b) => b.textContent === text).onclick();
  const shown = () => rows().map((r) => buttons(r).map((b) => b.textContent));
  // another tab's Set up: its connector made and bound, which this page's list does not show yet
  const elsewhere = (name, agent) => {
    server.push({ name, kind: "chat", role: "owner", sharing: { reach: true } });
    doors[name] = { door: "telegram", agent };
  };
  // what its row says under its agent's name
  const health = (i) => all(rows()[i]).filter((n) => n.className === "connector-health").map((n) => n.textContent);
  return { telegram, asked, bodies, frames, message, originAt, opened, notices, removed, draw, rows, said, press, shown, health, looked, pauses, doors, list, server, at, refuse, elsewhere };
}

test("its own chats with reach are read, and an agent's bound one is Open and Set up; another's Set up alone", async () => {
  const w = world();
  await w.telegram.readConnectors();
  w.draw();
  assert.deepEqual(w.asked.sort(), ["GET /api/f/keyed-chat--j9k2/door", "GET /api/f/maple-telegram--e5f6/door"], "no other's, and none without reach");
  assert.deepEqual(w.shown(), [["Open", "Set up"], ["Set up"]]);
  assert.equal(buttons(w.rows()[0])[0].dataset.telegramOpen, "maple-telegram--e5f6");
  assert.deepEqual(w.rows()[0].offer, ["maple--a1b2", "doors"], "shown only for a runtime with doors");
  assert.equal(w.said(), "Message your agents from Telegram.");
});

test("a door read that fails, or a list not read, shows no Set up: Try again", async () => {
  for (const w of [world({ refuse: new Set(["keyed-chat--j9k2"]) }), world({ listed: false })]) {
    await w.telegram.readConnectors();
    w.draw();
    assert.deepEqual(w.shown(), [["Try again"], ["Try again"]]);
    assert.equal(w.said(), "Couldn't read your Telegram chats.");
  }
});

test("a read that fails after one that answered shows no Set up either: its doors are the latest read's", async () => {
  const w = world();
  await w.telegram.readConnectors();
  w.draw();
  w.refuse.add("keyed-chat--j9k2");
  await w.telegram.refreshConnectors(true);
  assert.deepEqual(w.shown(), [["Try again"], ["Try again"]]);
});

test("Try again with the list not read reads the list, then its doors", async () => {
  const w = world({ listed: false });
  await w.telegram.readConnectors();
  w.draw();
  await w.press(1, "Try again");
  assert.equal(w.at.loads, 1);
  assert.deepEqual(w.shown(), [["Open", "Set up"], ["Set up"]]);
});

test("Set up opens a bound chat's setup page, making nothing", async () => {
  const w = world();
  await w.telegram.readConnectors();
  w.draw();
  await w.press(0, "Set up");
  assert.equal(w.opened.length, 1);
  assert.deepEqual({ ...w.opened[0], onClose: undefined, frame: undefined }, { pressed: 1, src: "/auth/frame?name=maple-telegram--e5f6&return=/setup.html", name: "maple-telegram--e5f6", agent: "maple--a1b2", title: "Telegram", tall: false, onClose: undefined, frame: undefined });
  // its frame, Settings' own, sent to its setup page
  assert.equal(w.opened[0].frame, w.frames[0]);
  assert.equal(w.frames[0].dataset.src, w.opened[0].src);
  assert.ok(!w.asked.some((a) => a.startsWith("POST")));
});

test("Set up names the bot its person's Vault holds for that agent, toward api.telegram.org alone, to its setup page (FIN-463 F11); none else", async () => {
  const vault = [
    { name: "telegram-wren--c3d4", hosts: ["api.telegram.org"], agents: ["wren--c3d4"] },
    { name: "two-hosts", hosts: ["api.telegram.org", "example.com"], agents: ["maple--a1b2"] },
    { name: "linear", hosts: ["api.linear.app"], agents: ["maple--a1b2"] },
    { name: "telegram-maple--a1b2", hosts: ["api.telegram.org"], agents: ["maple--a1b2"] },
  ];
  const w = world({ vault });
  await w.telegram.readConnectors();
  w.draw();
  await w.press(0, "Set up");
  assert.equal(w.opened[0].src, "/auth/frame?name=maple-telegram--e5f6&return=/setup.html?vault=telegram-maple--a1b2");
  // none of its: the page as before; nor with a Vault not read
  const none = world({ vault: vault.slice(0, 3) });
  await none.telegram.readConnectors();
  none.draw();
  await none.press(0, "Set up");
  assert.equal(none.opened[0].src, "/auth/frame?name=maple-telegram--e5f6&return=/setup.html");
});

test("Set up reads the list and its doors anew first: a chat another tab made since, which this page's list does not show yet, is opened, and none made", async () => {
  const w = world();
  await w.telegram.readConnectors();
  w.draw();
  w.elsewhere("wren-telegram--x1y2", "wren--c3d4");
  assert.ok(!w.list.some((f) => f.name === "wren-telegram--x1y2"), "this page's list is behind");
  await w.press(1, "Set up");
  assert.deepEqual(w.opened.map((o) => o.name), ["wren-telegram--x1y2"]);
  assert.ok(!w.asked.some((a) => a.startsWith("POST")), "none made");
  // and a list that comes showing it reads it, no press
  const v = world();
  await v.telegram.readConnectors();
  v.draw();
  v.elsewhere("wren-telegram--x1y2", "wren--c3d4");
  v.list.push(structuredClone(v.server.at(-1)));
  await v.telegram.refreshConnectors();
  assert.deepEqual(v.shown(), [["Open", "Set up"], ["Open", "Set up"]]);
});

test("Set up whose list or doors read fails makes nothing, and says so", async () => {
  const w = world();
  await w.telegram.readConnectors();
  w.draw();
  w.refuse.add("keyed-chat--j9k2");
  await w.press(1, "Set up");
  const v = world();
  await v.telegram.readConnectors();
  v.draw();
  v.at.listFails = true;
  await v.press(1, "Set up");
  for (const x of [w, v]) {
    assert.ok(!x.asked.some((a) => a.startsWith("POST")));
    assert.deepEqual(x.notices, [["Telegram was not set up", "Couldn't read your Telegram chats. Try again."]]);
  }
});

test("with none, Set up makes one, binds it as the agent's door, and opens its setup page, the list read first", async () => {
  const w = world();
  await w.telegram.readConnectors();
  w.draw();
  await w.press(1, "Set up");
  assert.deepEqual(w.asked.filter((a) => !a.startsWith("GET")), ["POST /api/fragments", "POST /api/f/wren-telegram--n1p4/door"]);
  assert.equal(w.at.loads, 2, "the list read before it, and after");
  assert.deepEqual(w.opened.map((o) => [o.name, o.agent]), [["wren-telegram--n1p4", "wren--c3d4"]]);
  assert.deepEqual(w.shown()[1], ["Open", "Set up"], "drawn bound at once");
  // read again, the list not yet knowing it has reach: read all the same
  await w.telegram.readConnectors();
  w.draw();
  assert.ok(w.asked.includes("GET /api/f/wren-telegram--n1p4/door"));
  assert.deepEqual(w.shown()[1], ["Open", "Set up"]);
});

test("a binding refused deletes the chat it made, and says so; nothing opens", async () => {
  const w = world({ link: () => { throw Object.assign(new Error("telegram is not allowed"), { status: 403 }); } });
  await w.telegram.readConnectors();
  w.draw();
  await w.press(1, "Set up");
  assert.deepEqual(w.asked.filter((a) => !a.startsWith("GET")), ["POST /api/fragments", "POST /api/f/wren-telegram--n1p4/door", "DELETE /api/f/wren-telegram--n1p4"]);
  assert.deepEqual(w.notices, [["Telegram was not set up", "telegram is not allowed"]]);
  assert.equal(w.opened.length, 0);
  assert.deepEqual(w.shown()[1], ["Set up"]);
});

test("a binding whose answer was lost is read: bound to its agent, it opens; to another meanwhile, it is theirs; not bound, it goes; unreadable, it is kept", async () => {
  const lost = (commit) => (name, body, doors) => {
    if (commit) doors[name] = { door: "telegram", agent: body.agent };
    throw Object.assign(new Error("Failed to fetch"), { status: commit === null ? 502 : undefined });
  };
  // bound, its answer lost on the way
  const w = world({ link: lost(true) });
  await w.telegram.readConnectors();
  w.draw();
  await w.press(1, "Set up");
  assert.deepEqual(w.opened.map((o) => o.name), ["wren-telegram--n1p4"]);
  assert.ok(!w.asked.some((a) => a.startsWith("DELETE")), "kept");
  // not bound (a 502): read, and deleted
  const v = world({ link: lost(null) });
  await v.telegram.readConnectors();
  v.draw();
  await v.press(1, "Set up");
  assert.ok(v.asked.includes("DELETE /api/f/wren-telegram--n1p4"));
  assert.equal(v.opened.length, 0);
  // its door unreadable: kept, and said
  const u = world({ link: (name, body, doors) => { u.refuse.add(name); throw Object.assign(new Error("Failed to fetch"), {}); } });
  await u.telegram.readConnectors();
  u.draw();
  await u.press(1, "Set up");
  assert.ok(!u.asked.some((a) => a.startsWith("DELETE")), "kept");
  assert.deepEqual(u.notices, [["Telegram was not set up", "Couldn't tell whether it was set up. Try again."]]);
  // bound, its answer lost, then bound again elsewhere to another agent before it was read: theirs, kept
  const t = world({ link: (name, body, doors) => {
    doors[name] = { door: "telegram", agent: "maple--a1b2" };
    throw Object.assign(new Error("Failed to fetch"), {});
  } });
  await t.telegram.readConnectors();
  t.draw();
  await t.press(1, "Set up");
  assert.ok(!t.asked.some((a) => a.startsWith("DELETE")), "kept: another agent's now");
  assert.equal(t.opened.length, 0);
  assert.deepEqual(t.notices, [["Telegram was not set up", "It was linked to another agent meanwhile."]]);
});

// Use it: the page asks Settings to lend the Vault's bot (`vault-lend`),
// since a page may not write a Vault (FIN-615, PR 12). Settings lends only
// what it offered that frame, to that connector, the rest of the secret as
// it was, and answers that frame alone.
const PLACE = { header: "authorization", format: "Bearer {}" };
const OFFERED = [{ name: "telegram-maple--a1b2", hosts: ["api.telegram.org"], place: PLACE, agents: ["maple--a1b2"], apps: [{ app: "old--x1y2", key: "BOT" }] }];
async function offered(opts = {}) {
  const w = world({ vault: OFFERED, ...opts });
  await w.telegram.readConnectors();
  w.draw();
  await w.press(0, "Set up");
  const frame = w.frames[0];
  const from = (data, over = {}) => w.message({ data, source: frame.contentWindow, origin: w.originAt("maple-telegram--e5f6"), ...over });
  return { w, frame, from };
}

test("Use it: Settings lends the bot it offered that frame to its connector, and nothing else of the secret, and answers it", async () => {
  const { w, frame, from } = await offered();
  await from({ fragment: "vault-lend", nonce: "n1", vault: "another-secret", hosts: ["evil.example.com"], name: "elsewhere--x1y2" });
  assert.deepEqual(w.asked.filter((a) => !a.startsWith("GET")).slice(-2), ["PUT /api/vault/telegram-maple--a1b2/apps/maple-telegram--e5f6", "DELETE /api/f/maple-telegram--e5f6/secrets/TELEGRAM_BOT_TOKEN"]);
  assert.deepEqual(w.bodies.at(-2), { key: "TELEGRAM_BOT_TOKEN" }, "what it offered, under the connector's name for it: never what the page names, nor the secret's hosts, place or agents");
  assert.deepEqual(frame.posted, [[{ fragment: "vault-lend", nonce: "n1", ok: true }, "http://maple-telegram--e5f6.fragment.localhost"]]);
  // again (its answer lost): lent as before
  await from({ fragment: "vault-lend", nonce: "n1b" });
  assert.deepEqual(w.asked.filter((a) => a.startsWith("PUT")).slice(-1), ["PUT /api/vault/telegram-maple--a1b2/apps/maple-telegram--e5f6"]);
});

test("a lend refused is said to that frame with its status, and the connector's own token is left be", async () => {
  const { w, frame, from } = await offered();
  w.at.lendRefused = true;
  await from({ fragment: "vault-lend", nonce: "n2" });
  assert.deepEqual(frame.posted, [[{ fragment: "vault-lend", nonce: "n2", ok: false, status: 404, error: "no secret telegram-maple--a1b2 in your vault" }, "http://maple-telegram--e5f6.fragment.localhost"]]);
  assert.ok(!w.asked.some((a) => a.startsWith("DELETE")));
});

test("no lend for a frame at another origin, another window, a frame offered nothing, or once its dialog closed", async () => {
  const { w, frame, from } = await offered();
  // its frame sent elsewhere, at another origin
  await from({ fragment: "vault-lend", nonce: "a" }, { origin: "https://evil.example.com" });
  // a window of no frame of Settings'
  await from({ fragment: "vault-lend", nonce: "b" }, { source: { postMessage: () => {} } });
  assert.ok(!w.asked.some((a) => a.startsWith("PUT")));
  assert.deepEqual(frame.posted, []);
  // with no bot in the Vault for its agent, its frame is offered nothing
  const none = world({ vault: [] });
  await none.telegram.readConnectors();
  none.draw();
  await none.press(0, "Set up");
  await none.message({ data: { fragment: "vault-lend", nonce: "c" }, source: none.frames[0].contentWindow, origin: none.originAt("maple-telegram--e5f6") });
  assert.ok(!none.asked.some((a) => a.startsWith("PUT")));
  // its dialog closed: its offer is gone
  w.opened[0].onClose();
  await from({ fragment: "vault-lend", nonce: "d" });
  assert.ok(!w.asked.some((a) => a.startsWith("PUT")));
});

// SimpleX's section is its connector's, as Telegram's is, on any seat:
// its kind's words, its setup page named for its agent at its QR code's
// height; and its computer's row instead where its computer keeps it
test("SimpleX's row makes its agent's connector, bound as its door, and opens its setup page named for that agent", async () => {
  const w = world();
  await w.telegram.readConnectors();
  const s = w.draw("simplex");
  assert.equal(s.id, "settings-simplex");
  assert.equal(w.said(), "Message your agents from SimpleX Chat.");
  const tags = s.children.find((c) => c.className === "connector-tags").children.map((t) => [t.textContent, t.title ?? ""]);
  assert.deepEqual(tags, [["Experimental", ""], ["Secure", "SimpleX's servers can't read these messages"]]);
  assert.deepEqual(w.shown(), [["Set up"], ["Set up"]], "Maple's Telegram is no SimpleX");
  assert.deepEqual(w.rows().map((r) => [buttons(r)[0].dataset.simplexFor, r.offer]), [["maple--a1b2", ["maple--a1b2", "doors"]], ["wren--c3d4", ["wren--c3d4", "doors"]]]);
  await w.press(1, "Set up");
  const made = w.bodies.find((b) => b?.template);
  assert.deepEqual(made, { label: "wren-simplex", template: "simplex" });
  const name = Object.keys(w.doors).find((n) => n.startsWith("wren-simplex--"));
  assert.deepEqual(w.doors[name], { door: "simplex", agent: "wren--c3d4" }, "bound as Wren's SimpleX door");
  assert.equal(w.opened.length, 1);
  assert.deepEqual([w.opened[0].title, w.opened[0].tall, w.opened[0].src], ["SimpleX", true, `/auth/frame?name=${name}&return=/setup.html?name=Wren`]);
  assert.ok(!w.asked.includes("GET /api/vault"), "no Vault offer: SimpleX has no bot to lend");
  assert.deepEqual(w.notices, []);
  w.draw("simplex");
  assert.deepEqual(w.shown(), [["Set up"], ["Open", "Set up"]], "its chat, to open");
});

test("where its computer keeps an agent's SimpleX, its row is its computer's; Telegram's never is", async () => {
  const kept = { tag: "div", className: "settings-line its-computer", textContent: "", children: [], dataset: {}, hidden: false };
  const w = world({ computerRow: (a) => (a.fragment === "maple--a1b2" ? kept : null) });
  await w.telegram.readConnectors();
  w.draw("simplex");
  assert.equal(w.rows()[0], kept);
  assert.deepEqual(buttons(w.rows()[1]).map((b) => b.textContent), ["Set up"]);
  w.draw("telegram");
  assert.ok(!w.rows().includes(kept));
});

test("while its doors are unread, SimpleX's row is Try again, never its computer's: its connector may be what looks like its computer's chat (FIN-947)", async () => {
  const kept = { tag: "div", className: "settings-line its-computer", textContent: "", children: [], dataset: {}, hidden: false };
  for (const w of [world({ refuse: new Set(["keyed-chat--j9k2"]), computerRow: () => kept }), world({ listed: false, computerRow: () => kept })]) {
    await w.telegram.readConnectors();
    w.draw("simplex");
    assert.ok(!w.rows().includes(kept));
    assert.deepEqual(w.shown(), [["Try again"], ["Try again"]]);
  }
});

test("nor while a chat with reach the list holds now is unread (another tab's connector, its read under way): its Set up, never its computer's, until it is read (FIN-947)", async () => {
  const kept = { tag: "div", className: "settings-line its-computer", textContent: "", children: [], dataset: {}, hidden: false };
  const w = world({ computerRow: (a) => (a.fragment === "maple--a1b2" ? kept : null) });
  await w.telegram.readConnectors();
  w.list.push({ name: "maple-simplex--n9p4", kind: "chat", role: "owner", sharing: { reach: true } });
  w.draw("simplex");
  assert.ok(!w.rows().includes(kept));
  assert.deepEqual(w.shown(), [["Set up"], ["Set up"]]);
  await w.telegram.readConnectors();
  w.draw("simplex");
  assert.equal(w.rows()[0], kept, "read, and bound to no agent: its computer's again");
});

// FIN-1289: the deployment's admin turned some off (a box's `messengers`), or
// it runs no doors (SimpleX's): Settings offers what it allows, and nothing
// else; a chat set up before is kept, Off on this platform: Open, and Remove.
test("one the deployment offers is drawn as before; a release that names none offers all three", async () => {
  for (const messengers of [undefined, ["telegram"], ["simplex", "telegram", "slack"]]) {
    const w = world({ messengers });
    await w.telegram.readConnectors();
    w.draw();
    assert.deepEqual(w.shown(), [["Open", "Set up"], ["Set up"]], JSON.stringify(messengers));
    assert.equal(w.said(), "Message your agents from Telegram.");
  }
});

test("one it does not offer has no Set up: an agent's chat set up before keeps its row, Off on this platform, with Open and Remove; none other is drawn", async () => {
  for (const messengers of [[], ["slack", "simplex"]]) {
    const w = world({ messengers });
    await w.telegram.readConnectors();
    const s = w.draw();
    assert.deepEqual(w.shown(), [["Open", "Remove"]], "maple's alone, its chat to open and Remove");
    const off = all(w.rows()[0]).find((n) => n.className === "settings-off");
    assert.equal(off?.textContent, "Off on this platform");
    assert.equal(off.dataset.telegramOff, "maple--a1b2");
    assert.equal(buttons(w.rows()[0])[0].dataset.telegramOpen, "maple-telegram--e5f6");
    assert.deepEqual(w.rows()[0].offer, ["maple--a1b2", "doors"], "still shown only for a runtime with doors");
    assert.equal(w.said(), "Telegram is off on this platform. Your chats are kept, and work again if it's turned back on.");
    assert.equal(s.hidden, false);
    // its way out: Remove, the shell's delete of it, never its setup page (round 2)
    assert.equal(buttons(w.rows()[0])[1].dataset.telegramRemove, "maple-telegram--e5f6");
    await w.press(0, "Remove");
    assert.deepEqual([w.removed, w.opened], [["maple-telegram--e5f6"], []], "the shell asked to delete it; no setup page");
    assert.ok(!w.asked.some((a) => !a.startsWith("GET")), "nothing made or bound");
  }
});

test("off with no chat set up before, the section is hidden, nav link and all; turned back on, it is drawn again with Set up", async () => {
  const w = world({ messengers: ["telegram"] });
  delete w.doors["maple-telegram--e5f6"];
  w.list.splice(0, 1);
  await w.telegram.readConnectors();
  const s = w.draw("simplex");
  assert.deepEqual(w.rows(), []);
  assert.equal(s.hidden, true, "SimpleX not offered and set up by no one: hidden");
  w.at.messengers = ["telegram", "simplex"];
  await w.telegram.refreshConnectors();
  assert.deepEqual(w.shown(), [["Set up"], ["Set up"]], "offered again: drawn again, as its view now says");
  assert.equal(s.hidden, false);
});

test("off, then turned back on with Settings open: the chat set up before is drawn as before, Open and Set up, its Off line gone, nothing made, bound or deleted; off again, its Off row again", async () => {
  const w = world({ messengers: [] });
  await w.telegram.readConnectors();
  const s = w.draw();
  assert.deepEqual(w.shown(), [["Open", "Remove"]], "off: maple's chat kept, Off on this platform");
  w.at.messengers = ["simplex", "telegram", "slack"];
  await w.telegram.refreshConnectors();
  assert.deepEqual(w.shown(), [["Open", "Set up"], ["Set up"]], "on again: drawn as before, its chat set up by no one again");
  assert.equal(buttons(w.rows()[0])[0].dataset.telegramOpen, "maple-telegram--e5f6", "the same chat");
  assert.ok(!all(s).some((n) => n.className === "settings-off"), "no Off line");
  assert.equal(w.said(), "Message your agents from Telegram.");
  assert.deepEqual(w.doors["maple-telegram--e5f6"], { door: "telegram", agent: "maple--a1b2" }, "its binding as it was");
  assert.ok(!w.asked.some((a) => !a.startsWith("GET")) && !w.removed.length, "nothing made, bound or deleted");
  w.at.messengers = [];
  await w.telegram.refreshConnectors();
  assert.deepEqual(w.shown(), [["Open", "Remove"]], "off again: its Off row again");
});

test("SimpleX not offered (no doors) keeps an agent's link on its computer as it was: its computer's row, never Off", async () => {
  const kept = { tag: "div", className: "settings-line its-computer", textContent: "", children: [], dataset: {}, hidden: false };
  const w = world({ messengers: ["telegram", "slack"], computerRow: (a) => (a.fragment === "maple--a1b2" ? kept : null) });
  await w.telegram.readConnectors();
  w.draw("simplex");
  assert.deepEqual(w.rows(), [kept], "its computer's, and no Set up for the other");
  assert.equal(w.said(), "Message your agents from SimpleX Chat.", "nothing said of off beside it");
});

// Review round 2 (Codex, #1932): an Off row is drawn from their own list,
// never from a door read. Slack's connector of maple's, set up before it went off
function withSlack(w) {
  const row = { name: "maple-slack--s5t6", kind: "chat", role: "owner", sharing: { reach: true }, agents: ["npub1maple"] };
  w.server.push(structuredClone(row));
  w.list.push(row);
  w.doors[row.name] = { door: "slack", agent: "maple--a1b2" };
  return row.name;
}
const offOf = (w, kind) => w.rows().map((r) => all(r).find((n) => n.className === "settings-off")?.dataset[`${kind}Off`] ?? null);
const SLACK_OFF = "Slack is off on this platform. Your chats are kept, and work again if it's turned back on.";

test("off, its row is drawn from their list whatever any door read answers: one agent, another chat's read failing, its own, or none read yet", async () => {
  for (const failing of ["keyed-chat--j9k2", "maple-slack--s5t6", null]) {
    const w = world({ messengers: ["simplex", "telegram"], agents: [AGENTS[0]] });
    withSlack(w);
    if (failing) {
      w.refuse.add(failing);
      await w.telegram.readConnectors();
    }
    const s = w.draw("slack");
    assert.deepEqual(offOf(w, "slack"), ["maple--a1b2"], `${failing}: maple's Off row`);
    assert.equal(w.said(), SLACK_OFF, `${failing}: off, never a read that failed (an Off row reads no door)`);
    assert.deepEqual(w.shown(), [["Open", "Remove"]], `${failing}`);
    assert.equal(s.hidden, false, `${failing}`);
  }
});

test("off, its row stays while another connector's setup completes (wren's Telegram) beside a door read that failed, and through the refresh after", async () => {
  let bindingAnswered;
  const answered = new Promise((r) => (bindingAnswered = r));
  // wren's binding is answered once the read below has failed
  const link = (name, body, doors) => ((doors[name] = { door: "telegram", agent: body.agent }), answered.then(() => doors[name]));
  const w = world({ messengers: ["simplex", "telegram"], link });
  withSlack(w);
  await w.telegram.readConnectors();
  const tg = w.draw("telegram");
  w.draw("slack", true);
  assert.deepEqual(offOf(w, "slack"), ["maple--a1b2"]);
  const setUp = buttons(tg.children.filter((c) => c.className.includes("settings-line"))[1]).find((b) => b.textContent === "Set up").onclick();
  while (!w.asked.some((a) => a.startsWith("POST /api/f/wren-telegram"))) await new Promise((r) => setTimeout(r, 0));
  w.refuse.add("keyed-chat--j9k2");
  await w.telegram.refreshConnectors(true);
  bindingAnswered();
  await setUp;
  assert.ok(w.opened.some((o) => o.agent === "wren--c3d4"), "wren's Telegram set up");
  assert.deepEqual(offOf(w, "slack"), ["maple--a1b2"], "Slack's Off row, as the setup completed");
  assert.equal(w.said(), SLACK_OFF);
  await w.telegram.refreshConnectors();
  assert.deepEqual(offOf(w, "slack"), ["maple--a1b2"], "and after the next refresh");
});

test("off, the SimpleX chat its computer keeps (the release's chat template, labelled as a connector is) is never an Off row, whatever its doors read", async () => {
  for (const failing of [null, "keyed-chat--j9k2"]) {
    const w = world({ messengers: ["telegram"] });
    w.list.push({ name: "maple-simplex--q2r3", kind: "chat", role: "owner", chatRelease: true, agents: ["npub1maple"] });
    if (failing) w.refuse.add(failing);
    await w.telegram.readConnectors();
    const s = w.draw("simplex");
    assert.ok(offOf(w, "simplex").every((off) => off === null), `${failing}: no Off row`);
    assert.ok(!w.shown().flat().includes("Remove"), `${failing}: nothing offers to delete it`);
    if (!failing) assert.equal(s.hidden, true);
  }
});

// ---- a door's health (FIN-1294, B2) ----

const MAPLE_TG = "maple-telegram--e5f6";
const TOKEN = "Telegram refused your bot's token: set it up again.";
const PAUSED = "Paused: nothing is relayed until you resume it.";

test("a bound chat's health is read beside its door, and none other's: its trouble and a pause said under its agent's name, a pause with Resume", async () => {
  const w = world({ paused: { [MAPLE_TG]: ["mirror", "intake"] }, refused: { [MAPLE_TG]: TOKEN } });
  await w.telegram.readConnectors();
  w.draw();
  assert.deepEqual(w.looked.sort(), [`${MAPLE_TG} ops/state`, `${MAPLE_TG} triggers`], "a chat bound to no agent has none read");
  assert.deepEqual(w.shown(), [["Resume", "Open", "Set up"], ["Set up"]]);
  assert.deepEqual(w.health(0), [TOKEN, PAUSED]);
  assert.deepEqual(w.health(1), []);
  assert.equal(buttons(w.rows()[0])[0].dataset.telegramResume, MAPLE_TG);
  assert.deepEqual(w.rows()[0].offer, ["maple--a1b2", "doors"], "its health is shown only where its row is");
  // healthy, it is drawn as before
  const fine = world();
  await fine.telegram.readConnectors();
  fine.draw();
  assert.deepEqual([fine.shown(), fine.health(0)], [[["Open", "Set up"], ["Set up"]], []]);
  assert.equal(fine.rows()[0].children[0].textContent, "maple--a1b2", "its agent's name alone, as before");
  // trouble alone, no pause: said, and no Resume
  const told = world({ refused: { [MAPLE_TG]: TOKEN } });
  await told.telegram.readConnectors();
  told.draw();
  assert.deepEqual([told.shown()[0], told.health(0)], [["Open", "Set up"], [TOKEN]]);
});

test("Resume resumes each operation of its paused, then reads it again: no pause, no Resume; pressed twice, once", async () => {
  const w = world({ paused: { [MAPLE_TG]: ["mirror", "intake"] } });
  await w.telegram.readConnectors();
  w.draw();
  const resume = buttons(w.rows()[0]).find((b) => b.textContent === "Resume");
  await Promise.all([resume.onclick(), resume.onclick()]);
  assert.deepEqual(w.asked.filter((a) => a.startsWith("POST")), [`POST /api/f/${MAPLE_TG}/pause`, `POST /api/f/${MAPLE_TG}/pause`]);
  assert.deepEqual(w.bodies, [{ op: "mirror", paused: false }, { op: "intake", paused: false }]);
  assert.deepEqual([w.pauses[MAPLE_TG], w.shown()[0], w.health(0)], [[], ["Open", "Set up"], []]);
});

test("a Resume refused says so, and its pause stays shown", async () => {
  const w = world({ paused: { [MAPLE_TG]: ["mirror"] } });
  await w.telegram.readConnectors();
  w.draw();
  w.at.pauseRefused = true;
  await w.press(0, "Resume");
  assert.deepEqual(w.notices, [["Telegram was not resumed", "not an editor of it"]]);
  assert.deepEqual([w.shown()[0], w.health(0)], [["Resume", "Open", "Set up"], [PAUSED]]);
});

test("Set up of a paused chat resumes it, then opens its setup page; a resume refused still opens it", async () => {
  const w = world({ paused: { [MAPLE_TG]: ["mirror"] } });
  await w.telegram.readConnectors();
  w.draw();
  await w.press(0, "Set up");
  assert.deepEqual(w.bodies, [{ op: "mirror", paused: false }]);
  assert.deepEqual(w.opened.map((o) => o.name), [MAPLE_TG]);
  assert.deepEqual(w.shown()[0], ["Open", "Set up"]);
  const v = world({ paused: { [MAPLE_TG]: ["mirror"] } });
  await v.telegram.readConnectors();
  v.draw();
  v.at.pauseRefused = true;
  await v.press(0, "Set up");
  assert.deepEqual([v.opened.map((o) => o.name), v.notices], [[MAPLE_TG], []]);
});

test("a health read that fails says nothing of it, and keeps its door's row as it was", async () => {
  const w = world({ sick: new Set([MAPLE_TG]) });
  await w.telegram.readConnectors();
  w.draw();
  assert.deepEqual([w.shown(), w.health(0), w.said()], [[["Open", "Set up"], ["Set up"]], [], "Message your agents from Telegram."]);
});

test("its health is the platform's and its connector's, read anew by each page: a page opened again sees the pause another lifted", async () => {
  const paused = { [MAPLE_TG]: ["mirror"] };
  const w = world({ paused });
  await w.telegram.readConnectors();
  w.draw();
  assert.deepEqual(w.health(0), [PAUSED]);
  const later = world({ paused: {} });
  await later.telegram.readConnectors();
  later.draw();
  assert.deepEqual([later.shown()[0], later.health(0)], [["Open", "Set up"], []]);
});
