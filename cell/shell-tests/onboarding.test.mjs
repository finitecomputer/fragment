// cell/shell/onboarding.js's Add agent (Settings' Agents) against a fake
// platform: its calls answered as docs/api.md says, one of them cut (as a
// lost connection: before it is done, or done with its answer lost), and a
// reload as a page of its own, made again from what the platform holds.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";

// What the module reaches for beyond what it is handed: the first run's
// card listens to the page, and a making puts the address back at home.
globalThis.matchMedia = () => ({ matches: false });
globalThis.addEventListener = () => {};
globalThis.history = { replaceState() {} };
const { createOnboarding } = await import("../shell/onboarding.js");

const SUFFIX = "abcdefghjkmnpqrstuvwxyz23456789";
const labelOf = (name) => name.replace(/--[a-km-np-z2-9]{4}$/, "");

// The platform: fragments as the list says them, files at main, members,
// one computer, each agent's `tasks`, and the moves whose Yes landed
// (each old agent's offer naming its new one). `first`: their first agent made
// and talked to already (none: a mover's account, whose first agent is the
// move's).
function platform({ first: seeded = true, guest = false } = {}) {
  const rows = [];
  const files = new Map();
  const members = new Map();
  const tasks = new Map();
  const moves = new Map();
  const computer = { computer: "c1", phase: "awake", agents: [] };
  let made = 0;
  let cut = null;
  // reads of the ledger that still say guest: a seat given that has not reached it
  let lag = 0;
  const writes = [];
  // calls held until `release` (FIN-1287: two tabs at once)
  let hold = null;
  const held = [];
  let calls = 0;
  const row = (name) => rows.find((f) => f.name === name);
  // a chat another person shares with them (they edit it), that person's agent in it
  const shared = (label, title) => {
    const name = make(label, "chat", title);
    row(name).role = "editor";
    join(name, "npub1theirs");
    return name;
  };
  const make = (label, kind, title) => {
    const n = made++;
    const name = `${label}--${[0, 1, 2, 3].map((i) => SUFFIX[Math.floor(n / SUFFIX.length ** i) % SUFFIX.length]).join("")}`;
    rows.push({ name, role: "owner", kind, title, agents: [] });
    files.set(name, new Map([["fragment.json", JSON.stringify({ template: kind, meta: { title } })]]));
    members.set(name, new Set());
    return name;
  };
  const join = (chat, id) => {
    members.get(chat).add(id);
    if (!row(chat).agents.includes(id)) row(chat).agents.push(id);
  };
  const answer = (method, path, body) => {
    let m;
    // a create refused while the ledger says guest, as `permit::guest` refuses it
    if (method === "POST" && path === "/api/fragments") {
      if (lag > 0) throw Object.assign(new Error("a guest makes nothing"), { status: 403 });
      return { name: make(body.label, body.template, body.title) };
    }
    if (method === "GET" && path === "/api/ledger") return lag > 0 ? (lag--, { plan: "guest" }) : { plan: "seat", seat: "active" };
    if (method === "GET" && path === "/api/computers") return { computers: [computer] };
    if (method === "GET" && path === "/api/seat") return { guest, seat: null };
    if ((m = path.match(/^\/api\/computers\/c1\/agents\/([^/]+)$/)) && method === "PUT") {
      if (!computer.agents.some((a) => a.fragment === m[1])) computer.agents.push({ fragment: m[1], identity: `npub1${labelOf(m[1])}` });
      return { agents: computer.agents };
    }
    if (path === "/api/computers/c1/wake") return computer;
    if (method === "GET" && path === "/api/migrations/offers") return { offers: [...moves].map(([old, { agent, state }]) => ({ old, state, agent })) };
    if (!(m = path.match(/^\/api\/f\/([^/]+)\/([^?]+)(?:\?(.*))?$/))) throw new Error(`no route: ${method} ${path}`);
    const [, name, rest, query] = m;
    assert.ok(row(name), `${method} ${path}: no such fragment`);
    if (method === "GET" && rest === "file") {
      const text = files.get(name).get(new URLSearchParams(query).get("path"));
      if (text === undefined) throw Object.assign(new Error("not found"), { status: 404 });
      // JSON as the shell's api answers it
      return path.includes(".json") ? JSON.parse(text) : { text };
    }
    if (method === "GET" && rest === "manifest") return JSON.parse(files.get(name).get("fragment.json"));
    if (method === "POST" && rest === "files") {
      for (const f of body.files) files.get(name).set(f.path, f.text);
      return { commit: "c" };
    }
    if (method === "POST" && rest === "deploy") return {};
    // its face: its title, and an agent's role ("" takes it away)
    if (method === "PUT" && rest === "face") {
      if (body.title) row(name).title = body.title.trim();
      if (body.role !== undefined) row(name).agentRole = body.role.trim() || undefined;
      return { title: row(name).title, role: row(name).agentRole };
    }
    if (method === "GET" && rest === "members") return { members: [...members.get(name)].map((principal) => ({ principal })) };
    if (method === "PUT" && rest.startsWith("members/")) return (join(name, decodeURIComponent(rest.slice("members/".length))), {});
    if (method === "GET" && rest === "subscriptions") return { subscriptions: [...members.get(name)].map((principal) => ({ wake: true, principal, channel: "chat" })) };
    if (method === "POST" && rest === "channels/tasks") {
      const kept = tasks.get(name) ?? new Map();
      tasks.set(name, kept);
      // a post's id again is the same post only with the same body
      // (cell/src/channels.rs `posted`): else 409
      if (kept.has(body.id) && JSON.stringify(kept.get(body.id)) !== JSON.stringify(body.body)) {
        throw Object.assign(new Error("this post id was already used with a different body"), { status: 409, code: "conflicting_body" });
      }
      if (!kept.has(body.id)) kept.set(body.id, body.body);
      return {};
    }
    throw new Error(`no route: ${method} ${path}`);
  };
  const api = async (method, path, body) => {
    calls++;
    if (method !== "GET") writes.push(`${method} ${path}`);
    if (hold && hold(method, path, body)) {
      const failed = await new Promise((r) => held.push(r));
      if (failed) throw new Error("Failed to fetch");
    }
    if (cut && cut.when(method, path, body)) {
      const { done } = cut;
      cut = null;
      if (done) answer(method, path, body);
      throw new Error("Failed to fetch");
    }
    return structuredClone(answer(method, path, body));
  };
  // Their first agent, made and talked to: on their computer, in its chat.
  if (seeded) {
    const first = make("xbt-2000", "agent", "XBT-2000");
    const firstChat = make("xbt-2000-chat", "chat", "Your first chat");
    computer.agents.push({ fragment: first, identity: "npub1xbt" });
    files.get(first).set("agent.json", "{}");
    join(firstChat, "npub1xbt");
    Object.assign(row(firstChat), { preview: "Hello!", previewAt: 1 });
  }
  const before = rows.length;
  return {
    before,
    api,
    rows: () => structuredClone(rows),
    computer: () => structuredClone(computer),
    files: (name) => files.get(name),
    tasks: (name) => tasks.get(name),
    members: (name) => members.get(name),
    make,
    shared,
    // a move's Yes landed: its offer names the agent `id`, in `state`
    yes: (old, id, state = "asked") => moves.set(old, { agent: id, state }),
    // what was asked to change since the last ask
    writes: () => writes.splice(0),
    // the next call `when` names fails; `done`, after it was done
    cut: (when, done = false) => { cut = { when, done }; },
    // every call `when` names waits until `release` (each failing, `failed`)
    hold: (when) => { hold = when; },
    holding: () => held.length,
    release: (failed = false) => {
      hold = null;
      for (const r of held.splice(0)) r(failed);
    },
    // an agent of theirs on their computer, as an earlier making left it
    assign: (fragment, identity) => computer.agents.push({ fragment, identity }),
    // their seat reaches the ledger only after `n` more reads of it
    lagSeat: (n) => { lag = n; },
    // until no call has been made for a while: every making there is, done
    quiet: async () => {
      for (let n = -1; n !== calls; ) {
        n = calls;
        await new Promise((r) => setTimeout(r, 30));
      }
    },
  };
}

// A page of the shell over it: its own reads of the platform, and the
// onboarding made as shell.js makes it; `at` the page open (Settings'
// "settings"), or none (home), and the notices it drew. `atHere`: at a
// private home, which names are the home's own (shell.js's `places`); the
// rest are its platform's, shown beside them.
function page(world, { at = null, atHere, guest = false, asked = null, seat = null } = {}) {
  // `asked`: the chat the page was asked to show (an alert's `?chat=`, or the one it was on)
  const state = { fragments: [], computer: null, agents: new Map(), frames: new Set(), current: asked };
  const notices = [];
  // where the page is (null: home), and their seat as the page read it (null: unread)
  let here = at;
  let guestNow = guest;
  let action = null;
  // their computer's read failing (shell.js `state.computerFailed`)
  let unread = false;
  // the notice shown (its ask: shell.js `asks`), which a chat opened takes away
  let told = 0;
  // each chat the making opened, and whether its card was there to show (`setupFor`)
  const openings = [];
  const load = async () => {
    state.fragments = world.rows();
    state.computer = world.computer();
    state.agents = new Map(state.computer.agents.map((a) => [a.identity, a]));
  };
  const node = () => ({ style: { setProperty() {} }, classList: { add() {}, remove() {} }, addEventListener() {}, replaceChildren() {}, append() {}, remove() {}, hidden: false });
  const own = (f) => f.role === "owner";
  const chats = () => state.fragments.filter((f) => f.kind === "chat");
  const titleOf = (name) => state.fragments.find((f) => f.name === name)?.title || labelOf(name);
  const onboarding = createOnboarding({
    api: world.api,
    ui: { $: node, el: node, notice: (title, text, act) => { action = act ?? null; notices.push(title); return ++told; }, hideNotice: () => { told++; }, noticeCurrent: (ask) => ask === told },
    account: { person: () => ({ email: "kim@e2e.test" }), isGuest: () => guestNow, setGuest: (g) => { guestNow = g; }, hasInvites: () => 0 },
    fragments: {
      // shell.js's: the page's own place's rows
      allFragments: () => state.fragments.filter((f) => !atHere || atHere(f.name)),
      chats,
      own,
      labelOf,
      titleOf,
      // shell.js's: their first agent on a computer, else, before one took
      // it, their agent fragment
      primaryAgent: (where = () => true) => {
        const first = [...state.agents.values()].find((a) => where(a.fragment));
        if (first) return { fragment: first.fragment, identity: first.identity };
        const f = state.fragments.find((x) => x.kind === "agent" && own(x) && where(x.name) && (!atHere || atHere(x.name)));
        return f ? { fragment: f.name, identity: null } : null;
      },
      // chat-list.js's: their agents, as their computer lists them, theirs by their list's role
      ownAgents: () => [...state.agents.values()].filter((a) => state.fragments.some((f) => f.name === a.fragment && own(f))),
      agentsOwnChat: (agent, where = () => true) => chats().find((f) => own(f) && where(f.name) && labelOf(f.name) === `${labelOf(agent)}-chat`) ?? null,
      atHere,
      freeLabel: (base) => {
        const taken = new Set(state.fragments.map((f) => labelOf(f.name)));
        for (let i = 1; ; i++) {
          const l = i === 1 ? base : `${base}-${i}`;
          if (!taken.has(l) && !taken.has(`${l}-chat`)) return l;
        }
      },
      slug: (s) => s.toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-+|-+$/g, ""),
      seg: (s) => encodeURIComponent(s),
    },
    computer: {
      computerView: () => state.computer, computerFailed: () => unread, agents: () => state.agents, computerOf: async () => state.computer, computerIs() {},
      // the line's Try again (computer.js `readAgain`): a read, which goes on with what was put off once it answers (shell.js `load`)
      readAgain: async () => {
        await load();
        if (!unread && onboarding.putOff()) await onboarding.resumeFirstRun();
      },
    },
    navigation: {
      start() {}, openChat: (name) => { told++; openings.push([name, !!onboarding.setupFor(name)]); state.frames.add(name); state.current = name; }, atHome: () => !here, hasFrame: (name) => state.frames.has(name), page: () => here, welcomePath: "/welcome",
      // the chat on screen at home (shell.js's)
      shownChat: () => (!here && state.frames.has(state.current) ? state.current : null),
    },
    reads: () => ({ listFailed: false, updating: false }),
    load,
    skillsFragment: async () => ({}),
    rosterChanged() {},
  });
  // A page as the shell opens it: read, then a making owed or cut short
  // goes on at home, unless a chat it was asked to show is one it does not
  // go on in: that opens, and it goes on beside it; away from home, it is
  // put off to the way home (shell.js `start`).
  const opened = async () => {
    await load();
    const asking = state.fragments.some((f) => f.name === state.current) ? state.current : null;
    const beside = !here && !!onboarding.beside?.(asking);
    const owed = await onboarding.owesFirstAgent();
    if (here) onboarding.putOffFirstRun();
    else if (!beside && owed === "owed") await onboarding.creatingAgent();
    else if (!beside && owed === "not owed" && (await onboarding.resumeAdd?.())) await world.quiet();
    else {
      // the chat it opens, or with none, what it says there
      const pick = asking ?? chats()[0]?.name;
      if (pick) {
        told++;
        openings.push([pick, !!onboarding.setupFor(pick)]);
        state.frames.add(pick);
        state.current = pick;
      } else onboarding.nothingYet?.();
      // `seat`: a seat of theirs (shell.js `start`'s `mine.seat`), waited for
      if (owed === "owed") await onboarding.creatingAgent(seat);
      else if (beside || owed !== "not owed") await onboarding.resumeFirstRun();
    }
    await load();
  };
  // a read of their list and computer that answered, on any page (shell.js `load`)
  const refreshed = async () => {
    await load();
    if (unread) return;
    if (onboarding.putOff()) await onboarding.resumeFirstRun();
    else await onboarding.offerAgain();
  };
  // home from a page (a chat's row: shell.js `openChat`), and on with what was put off
  const home = async (chat = null) => {
    here = null;
    if (chat) {
      told++;
      state.frames.add(chat);
      state.current = chat;
    }
    if (onboarding.putOff()) await onboarding.resumeFirstRun();
  };
  // to a page (Settings), as a person goes
  const go = (where) => { here = where; };
  // the last notice's action pressed (Try again)
  const press = () => action?.onclick();
  return { onboarding, opened, refreshed, home, go, press, load, notices, frames: () => [...state.frames], current: () => state.current, openings: () => openings, unread: (u) => { unread = u; } };
}

// Wren made whole: one agent of that name with its role and job, on the
// computer, in one chat of its own, its hello posted there (`said`; none,
// a move's before its Yes); and nothing else made (no default agent, no
// second chat).
function madeWhole(world, { said = true } = {}) {
  const rows = world.rows();
  const wrens = rows.filter((f) => f.kind === "agent" && f.title === "Wren");
  assert.equal(wrens.length, 1, "one agent named Wren");
  const [wren] = wrens;
  const chats = rows.filter((f) => f.kind === "chat" && labelOf(f.name).startsWith("wren"));
  assert.deepEqual(chats.map((f) => labelOf(f.name)), ["wren-chat"], "one chat of Wren's");
  assert.equal(rows.length, world.before + 2, "nothing else made");
  const id = world.computer().agents.find((a) => a.fragment === wren.name)?.identity;
  assert.ok(id, "Wren is on the computer");
  assert.ok(world.members(chats[0].name).has(id), "Wren is in its chat");
  assert.equal(wren.agentRole, "Researcher", "its role, its face's");
  assert.match(world.files(wren.name).get("SOUL.md"), /one of kim@e2e\.test's agents/, "its job");
  if (said) assert.equal(world.tasks(wren.name)?.get("hello")?.chat, chats[0].name, "its hello, in its chat");
  else assert.equal(world.tasks(wren.name)?.get("hello"), undefined, "no hello yet");
  return { wren: wren.name, id };
}

const adding = async (p) => p.onboarding.addAgent({ name: "Wren", role: "Researcher" });
const create = (label) => (method, path, body) => method === "POST" && path === "/api/fragments" && body.label === label;
const at = (re, method) => (m, path) => m === method && re.test(path);

// FIN-1266: at a private home, the platform's agent, in a chat of its own
// there, is shown beside the home's things; the home's first agent is
// still owed, and made at the home.
test("at a home, the platform's agent in its own chat there owes the home its first agent all the same", async () => {
  const world = platform();
  const theirs = new Set(world.rows().map((f) => f.name));
  const p = page(world, { atHere: (name) => !theirs.has(name) });
  await p.load();
  assert.equal(await p.onboarding.owesFirstAgent(), "owed", "the home has no agent of its own");
  // where they are the page's own, its first agent is made already
  const home = page(world);
  await home.load();
  assert.equal(await home.onboarding.owesFirstAgent(), "not owed", "the platform's own page: its agent is its first");
});

test("Add makes the agent whole, uncut", async () => {
  const world = platform();
  const p = page(world);
  await p.load();
  await adding(p);
  madeWhole(world);
});

// Each place a reload may cut it: the page that asked is gone, and the
// next one opened finishes it from what was made.
for (const [where, when, done] of [
  ["its agent made, its answer lost", create("wren"), true],
  ["its job and role written, its answer lost", at(/\/files$/, "POST"), true],
  ["its chat made, its answer lost", create("wren-chat"), true],
  ["its chat made, before its computer took it", at(/\/agents\/wren--/, "PUT"), false],
  ["on its computer, before its deploy", at(/^\/api\/f\/wren--[^/]+\/deploy$/, "POST"), false],
  ["deployed, before it joined its chat", at(/\/members\/npub1wren$/, "PUT"), false],
  ["in its chat, before its hello", at(/^\/api\/f\/wren--[^/]+\/channels\/tasks$/, "POST"), false],
]) {
  test(`a reload with Add cut short (${where}) finishes it`, async () => {
    const world = platform();
    const first = page(world);
    await first.load();
    world.cut(when, done);
    await adding(first);
    // made before its chat, the agent cut short is the one Add makes on
    const again = page(world);
    await again.opened();
    if (!world.rows().some((f) => f.kind === "chat" && labelOf(f.name) === "wren-chat")) await adding(again);
    madeWhole(world);
  });
}

// FIN-250: what an added agent runs on, chosen in Add alone, written as the
// bridge reads it (agent.json `runtime`; none named, Hermes on the
// deployment's default route, which it names none of: FIN-1185).
test("Add's Runs on: Claude Code, Codex or Antigravity is agent.json's runtime; Hermes names none", async () => {
  for (const [runtime, json] of [["claude", { runtime: "claude" }], ["codex", { runtime: "codex" }], ["antigravity", { runtime: "antigravity" }], ["hermes", {}], [undefined, {}]]) {
    const world = platform();
    const p = page(world);
    await p.load();
    await p.onboarding.addAgent({ name: "Wren", role: "Researcher", ...(runtime ? { runtime } : {}) });
    madeWhole(world);
    const wren = world.rows().find((f) => f.kind === "agent" && f.title === "Wren");
    assert.deepEqual(JSON.parse(world.files(wren.name).get("agent.json")), json, String(runtime));
  }
});

// Paul, 11-01: "Making your agent…" floated over Settings. Asked from a
// page, the making draws nothing over it (its chat opens when made); at
// home, the middle column says it until its chat is.
test("Add from Settings draws nothing over it; at home the making is said", async () => {
  const world = platform();
  const settings = page(world, { at: "settings" });
  await settings.load();
  await adding(settings);
  madeWhole(world);
  assert.deepEqual(settings.notices, []);
  const home = page(platform());
  await home.load();
  await home.onboarding.addAgent({ name: "Wren", role: "Researcher" });
  assert.deepEqual(home.notices, ["Making your agent…"]);
});

// A making that fails before its chat exists, asked from Settings: Add says
// why (it rejects), nothing is drawn over the page, and Add again goes on
// with what was made, the agent made once.
test("Add failing before its chat, from Settings, says so in Add; Add again finishes it", async () => {
  const world = platform();
  const p = page(world, { at: "settings" });
  await p.load();
  world.cut(create("wren-chat"));
  await assert.rejects(adding(p), /Failed to fetch/);
  assert.deepEqual(p.notices, []);
  await p.load();
  await adding(p);
  madeWhole(world);
  assert.deepEqual(p.notices, []);
});

test("Try again on the same page finishes what failed", async () => {
  const world = platform();
  const p = page(world);
  await p.load();
  world.cut(at(/\/members\/npub1wren$/, "PUT"));
  await adding(p);
  const chat = p.onboarding.setupChat();
  assert.ok(chat && p.onboarding.setupFor(chat).error, "its chat says what failed");
  await assert.rejects(adding(p), /Another agent is being made/);
  p.onboarding.retrySetup(chat);
  await p.onboarding.creatingAgent();
  madeWhole(world);
});

// Made whole, its chat still quiet (its hello not answered yet): a page
// opened then posts its hello again, the same record, and nothing else; a
// second chat of its label (a create whose answer was lost) is left be.
for (const stray of [false, true]) {
  test(`a page opened on a made agent's quiet chat makes nothing${stray ? ", nor of a stray chat of its label" : ""}`, async () => {
    const world = platform();
    const p = page(world);
    await p.load();
    await adding(p);
    if (stray) world.make("wren-chat", "chat", "Your first chat");
    world.writes();
    const before = JSON.stringify([world.rows(), world.computer()]);
    await page(world).opened();
    assert.equal(JSON.stringify([world.rows(), world.computer()]), before);
    assert.deepEqual(world.writes().map((w) => w.replace(/--[a-z0-9]{4}/g, "")), ["POST /api/f/wren/channels/tasks"]);
  });
}

// FIN-492 (11-22): a move's new agent is empty until its import's routine
// runs, minutes later, so its hello says its upgrade is under way, never a
// new agent's "who I am" (one greeted its person as a stranger, in
// Chinese). Every hello names the language their browser is set to.
// FIN-817: that hello is said only once its Yes has landed, by the move's
// page after it (`moveHello`): its making says none.
const said = (world) => world.tasks(world.rows().find((f) => f.kind === "agent" && f.title === "Wren").name).get("hello").text;
const language = `browser is set to (${globalThis.navigator?.language || "en"}) until they write to you in another.`;
const moving = (p) => p.onboarding.addAgent({ name: "Wren", role: "Researcher", quiet: true, from: "old1" });

test("a move's agent says its upgrade is under way, once its Yes landed; an added one says who it is; each in the browser's language", async () => {
  for (const from of [null, "old1"]) {
    const world = platform();
    const p = page(world, from ? { at: "move" } : {});
    await p.load();
    const made = await p.onboarding.addAgent({ name: "Wren", role: "Researcher", ...(from ? { quiet: true, from } : {}) });
    if (from) {
      madeWhole(world, { said: false });
      world.yes(from, made.id);
      await p.onboarding.moveHello(made, from);
    }
    madeWhole(world);
    const text = said(world);
    if (from) {
      assert.match(text, /your upgrade is under way/, "the move's hello");
      assert.match(text, /never guess who they are/, "and it says nothing as if it knew them");
      assert.doesNotMatch(text, /SOUL\.md/, "never a new agent's");
    } else {
      assert.match(text, /what you will do for them \(your SOUL\.md\)/, "a new agent's hello");
      assert.doesNotMatch(text, /upgrade/, "never the move's");
    }
    assert.ok(text.endsWith(language), `in the browser's language: ${text}`);
  }
});

// FIN-817: the move's agent made, its Yes never arrived (the connection
// dropped, the tab closed). No page says its upgrade is under way, nor any
// other hello; once a Yes lands (Upgrade pressed again), its hello follows,
// and one lost then is said by the page opened next.
const helloCut = at(/^\/api\/f\/wren--[^/]+\/channels\/tasks$/, "POST");
test("a move's Yes that never arrived: no page says its upgrade is under way; once a Yes lands, its hello, one lost said by the page opened next", async () => {
  const world = platform();
  const p = page(world, { at: "move" });
  await p.load();
  const made = await moving(p);
  await page(world).opened();
  madeWhole(world, { said: false });
  world.yes("old1", made.id);
  world.cut(helloCut);
  await assert.rejects(p.onboarding.moveHello(made, "old1"));
  madeWhole(world, { said: false });
  await page(world).opened();
  madeWhole(world);
  assert.match(said(world), /your upgrade is under way/);
});

// The move's hello says its upgrade is under way, so it is said only while
// that is so: not before the move names its agent, and not once it imports
// (an archived one's Yes imports at once, its routine before any hello) or
// is held; asked or staging, it is.
test("a move's hello is due only while its move names its agent and is asked or staging", async () => {
  for (const [state, due] of [[null, false], ["importing", false], ["held", false], ["asked", true], ["staging", true]]) {
    const world = platform();
    const p = page(world, { at: "move" });
    await p.load();
    const made = await moving(p);
    if (state) world.yes("old1", made.id, state);
    await p.onboarding.moveHello(made, "old1");
    await page(world).opened();
    madeWhole(world, { said: due });
  }
});

// Each place a move's Add may be cut once its chat is made: the page opened
// next (home's, which knows nothing of the move) makes it on from what was
// made, saying no hello (its Yes never sent); once its Yes lands, a page
// opened says the move's, from its agent.json's `from`.
for (const [where, when, done] of [
  ["its chat made, its answer lost", create("wren-chat"), true],
  ["its chat made, before its computer took it", at(/\/agents\/wren--/, "PUT"), false],
  ["on its computer, before its deploy", at(/^\/api\/f\/wren--[^/]+\/deploy$/, "POST"), false],
  ["deployed, before it joined its chat", at(/\/members\/npub1wren$/, "PUT"), false],
]) for (const seeded of [true, false]) {
  // none before it: the page opened next owes their first agent, and makes it on as the first run's
  test(`a move's agent cut short (${where})${seeded ? "" : ", their first here"}: the page opened next says no hello; once its Yes lands, the move's`, async () => {
    const world = platform({ first: seeded });
    const first = page(world, { at: "move" });
    await first.load();
    world.cut(when, done);
    await assert.rejects(moving(first));
    await page(world).opened();
    const { id } = madeWhole(world, { said: false });
    world.yes("old1", id);
    await page(world).opened();
    madeWhole(world);
    assert.match(said(world), /your upgrade is under way/);
  });
}

// Its hello posted, its answer lost, and asked again in other words (a
// browser set to another language, or an older release's hello): the hello
// already there is its hello, kept.
for (const how of ["on the same page", "after a reload"]) {
  test(`a move's hello there in other words is kept, asked again ${how}`, async () => {
    const world = platform();
    const first = page(world, { at: "move" });
    await first.load();
    const made = await moving(first);
    world.yes("old1", made.id);
    world.cut(helloCut, true);
    await assert.rejects(first.onboarding.moveHello(made, "old1"));
    world.tasks(made.agent).get("hello").text = "Older words.";
    if (how === "after a reload") await page(world).opened();
    else await first.onboarding.moveHello(made, "old1");
    madeWhole(world);
    assert.equal(said(world), "Older words.", "the hello there is kept");
  });
}

// An agent.json already written is its own whatever it holds (here JSON
// `null`, as one set up by hand may be): a making gone on with writes
// neither it nor its job again.
test("a making gone on with keeps an agent.json of null, and its job", async () => {
  const world = platform();
  const first = page(world);
  await first.load();
  world.cut(at(/\/agents\/wren--/, "PUT"));
  await adding(first);
  const wren = world.rows().find((f) => f.kind === "agent" && f.title === "Wren").name;
  world.files(wren).set("agent.json", "null");
  world.files(wren).set("SOUL.md", "Its own job.\n");
  await page(world).opened();
  assert.equal(world.files(wren).get("agent.json"), "null", "its agent.json kept");
  assert.equal(world.files(wren).get("SOUL.md"), "Its own job.\n", "its job kept");
  assert.equal(world.tasks(wren)?.get("hello")?.chat, world.rows().find((f) => labelOf(f.name) === "wren-chat").name, "made whole: its hello in its chat");
});

// Its Yes landed, its hello lost, and on the page opened next its
// agent.json or its move unread: no hello yet, never the other one; it
// waits for a read that answers.
for (const [unread, cut] of [["its agent.json", at(/\/file\?path=agent\.json$/, "GET")], ["its move", at(/^\/api\/migrations\/offers$/, "GET")]]) {
  test(`a move's agent whose hello was lost, ${unread} unread next: its hello waits for a read`, async () => {
    const world = platform();
    const first = page(world, { at: "move" });
    await first.load();
    const made = await moving(first);
    world.yes("old1", made.id);
    const next = page(world);
    world.cut(cut);
    await next.opened();
    assert.equal(world.tasks(made.agent)?.get("hello"), undefined, `no hello on ${unread} unread`);
    assert.ok(next.onboarding.putOff(), "put off till a read answers");
    await next.onboarding.resumeFirstRun();
    madeWhole(world);
    assert.match(said(world), /your upgrade is under way/);
  });
}

// Cut short before it joined its chat, its agent.json unread next: the
// making says what failed, and its Try again makes it whole, saying no
// hello (its Yes never sent), never the other one.
for (const seeded of [true, false]) {
  test(`a move's agent cut short before it joined its chat, its agent.json unread next${seeded ? "" : ", their first here"}: its Try again says no hello`, async () => {
    const world = platform({ first: seeded });
    const first = page(world, { at: "move" });
    await first.load();
    world.cut(at(/\/members\/npub1wren$/, "PUT"));
    await assert.rejects(moving(first));
    const next = page(world);
    world.cut(at(/\/file\?path=agent\.json$/, "GET"));
    await next.opened();
    const wren = world.rows().find((f) => f.kind === "agent" && f.title === "Wren").name;
    assert.equal(world.tasks(wren)?.get("hello"), undefined, "no hello on an unread agent.json");
    // an agent of theirs on their computer (their first or not), made on as
    // Add's: it failed before its chat was set, and home says it, with its
    // Try again
    const chat = next.onboarding.setupChat();
    assert.deepEqual(next.notices.slice(-1), ["Your agent could not start"], "home says what failed");
    if (chat) next.onboarding.retrySetup(chat);
    await next.onboarding.creatingAgent();
    madeWhole(world, { said: false });
  });
}

// The move's page (FIN-463 F6): a quiet Add made for an old agent (`from`),
// cut short, is gone on with as the agent it made, handed back to Add
// (`agent`): never found again by its name, nor passed over because its
// chat was made. Made whole, there is one Wren and one chat of its.
for (const [where, when, done] of [
  ["its chat made, before its computer took it", at(/\/agents\/wren--/, "PUT"), false],
  ["its chat made, its answer lost", create("wren-chat"), true],
  ["its agent made, its answer lost", create("wren"), true],
]) {
  // the page asks Add by the old agent's name each time; Add, handed the
  // agent made, keeps that agent's own name whatever it is asked
  for (const [how, name] of [["on the same page", "Wren"], ["after a reload", "Wren"], ["after a reload, asked by another name", "Wren Two"]]) {
    // made no further than its fragment, nothing names it but its name
    if (where.startsWith("its agent made") && name !== "Wren") continue;
    test(`the move's page: a quiet Add cut short (${where}) is gone on with ${how}, never a second`, async () => {
      const world = platform();
      const first = page(world, { at: "move" });
      await first.load();
      world.cut(when, done);
      await assert.rejects(first.onboarding.addAgent({ name: "Wren", role: "Researcher", quiet: true, from: "old1" }));
      const p = how.startsWith("after") ? page(world, { at: "move" }) : first;
      await p.load();
      // the agent the page finds for the old one (its agent.json's `from`): the one made, if its making got that far
      const made = world.rows().find((f) => f.kind === "agent" && f.title === "Wren");
      const wrote = made && world.files(made.name).get("agent.json");
      const agent = wrote && JSON.parse(wrote).from === "old1" ? made.name : null;
      const again = await p.onboarding.addAgent({ name, role: "Researcher", quiet: true, from: "old1", agent });
      madeWhole(world, { said: false });
      const wren = world.rows().find((f) => f.kind === "agent" && f.title === "Wren");
      assert.equal(again?.id, world.computer().agents.find((a) => a.fragment === wren.name)?.identity, "Add answers the one it made");
    });
  }
}

// FIN-1287: the first run's one decider answers owed, not owed or unknown,
// and what offers it, puts it off or makes it asks that alone. Made, it is
// one agent in one chat, however many tabs or Try agains asked.
const firstRunMade = (world) => {
  const rows = world.rows();
  const made = rows.filter((f) => f.kind === "agent");
  assert.equal(made.length, 1, `one agent: ${made.map((f) => f.name)}`);
  const chats = rows.filter((f) => f.kind === "chat");
  assert.equal(chats.length, 1, `one chat: ${chats.map((f) => f.name)}`);
  const id = world.computer().agents.find((a) => a.fragment === made[0].name)?.identity;
  assert.ok(id && world.members(chats[0].name).has(id), "it is in its chat");
};
const until = async (done) => {
  for (let i = 0; !done(); i++) {
    assert.ok(i < 200, "never came");
    await new Promise((r) => setTimeout(r, 5));
  }
};
// a first run's earlier try as it was left: its chat made, its agent made,
// written and on their computer, not yet in its chat
const leftUnjoined = (world) => {
  const chat = world.make("xbt-2000-chat", "chat", "Your first chat");
  const agent = world.make("xbt-2000", "agent", "XBT-2000");
  world.files(agent).set("agent.json", "{}");
  world.files(agent).set("SOUL.md", "Its job.\n");
  world.assign(agent, "npub1xbt");
  return { chat, agent };
};

test("two tabs: one making the first agent, the other arriving home meanwhile makes none of its own", async () => {
  const world = platform({ first: false });
  world.hold((method, path, body) => method === "POST" && path === "/api/fragments" && body.template === "agent");
  const a = page(world);
  const making = a.opened();
  await until(() => world.holding() === 1);
  // the other tab, started at Apps: owed there, put off; then home
  const b = page(world, { at: "apps" });
  await b.opened();
  assert.ok(b.onboarding.putOff(), "put off to the way home");
  await b.home(world.rows().find((f) => f.kind === "chat")?.name);
  await new Promise((r) => setTimeout(r, 20));
  world.release();
  await making;
  await world.quiet();
  firstRunMade(world);
  assert.equal(await b.onboarding.owesFirstAgent(), "not owed");
  assert.equal(b.onboarding.offered(), false, "nothing offered once it is made");
});

test("two tabs opened at home at once: one makes the first agent, the other opens its chat", async () => {
  const world = platform({ first: false });
  world.hold((method, path, body) => method === "POST" && path === "/api/fragments" && body.template === "agent");
  const a = page(world);
  const making = a.opened();
  await until(() => world.holding() === 1);
  const b = page(world);
  const waiting = b.opened();
  await new Promise((r) => setTimeout(r, 20));
  world.release();
  await Promise.all([making, waiting]);
  await world.quiet();
  firstRunMade(world);
  const chat = world.rows().find((f) => f.kind === "chat").name;
  assert.deepEqual(b.frames(), [chat], "the other tab shows its chat, not an empty home");
});

// Codex on e0ca502f3 (FIN-1287): the other tab, waiting its turn, finds
// the agent made and on their computer, so none is owed; what the first
// tab left (its joining, failed) is finished as any arrival home finishes
// it (`resumeAdd`), once the making has let go.
test("two tabs at home: one's joining fails while the other waits its turn; the other finishes it", async () => {
  const world = platform({ first: false });
  // the other tab opens while the first's agent is not yet on their computer: owed there too
  world.hold((method, path) => method === "PUT" && /^\/api\/computers\/c1\/agents\//.test(path));
  const a = page(world);
  const making = a.opened();
  await until(() => world.holding() === 1);
  const b = page(world);
  const waiting = b.opened();
  await new Promise((r) => setTimeout(r, 20));
  // then its agent is on their computer, and its joining fails
  world.cut(at(/\/members\/npub1[^/]*$/, "PUT"));
  world.release();
  await Promise.all([making, waiting]);
  await world.quiet();
  firstRunMade(world);
});

test("Try again after another tab made the first agent makes no second agent or chat", async () => {
  const world = platform({ first: false });
  const random = Math.random;
  try {
    // each tab picks its own name: this one the first of NAMES, the other the last
    Math.random = () => 0;
    const a = page(world);
    world.cut(create("xbt-2000-chat"));
    await a.opened();
    assert.deepEqual(a.notices.slice(-1), ["Your agent could not start"], "the failure is said, with Try again");
    Math.random = () => 0.99;
    await page(world).opened();
    await world.quiet();
    firstRunMade(world);
    await a.press();
    await world.quiet();
    firstRunMade(world);
  } finally {
    Math.random = random;
  }
});

// Their agent on their computer, not yet in its chat: an agent of theirs,
// so none is owed, and its making is finished as an Add cut short is
// (`resumeAdd`), at home alone; its chat's members unread there, put off
// to the next arrival home.
test("a first run cut short before its agent joined its chat, the page started at Apps: the way home goes on with it, a failed read of its members put off to the next", async () => {
  const world = platform({ first: false });
  const { chat } = leftUnjoined(world);
  const p = page(world, { at: "apps" });
  await p.opened();
  assert.ok(p.onboarding.putOff(), "away from home: put off to the way home");
  assert.equal(p.onboarding.offered(), false, "an agent of theirs: nothing offered");
  assert.deepEqual(world.writes(), [], "nothing made at Apps");
  world.cut(at(/\/members$/, "GET"));
  await p.home(chat);
  await world.quiet();
  assert.ok(p.onboarding.putOff(), "its members unread: put off");
  assert.deepEqual(world.writes(), [], "nothing made");
  await p.home(chat);
  await world.quiet();
  firstRunMade(world);
});

// shell-ui's "reloaded mid-run" (FIN-1287): a reload at home once its agent
// is on their computer, before it joined its chat. None is owed (an agent
// of theirs), and the making left goes on (`resumeAdd`) before the page
// opens a chat, so its chat opens as its making's, its card there (Send off
// until its agent is in it), never first as a plain chat that takes a
// message its agent would never hear.
// The page on that chat as it reloaded asked for the making's own chat:
// it goes on in it, the same.
for (const on of [false, true]) {
  test(`reloaded at home before its agent joined its chat${on ? ", the page on that chat" : ""}: its chat opens as its making's, never first without its card`, async () => {
    const world = platform({ first: false });
    const { chat } = leftUnjoined(world);
    const p = page(world, { asked: on ? chat : null });
    await p.opened();
    await world.quiet();
    firstRunMade(world);
    assert.deepEqual(p.openings(), [[chat, true]]);
  });
}

test("their seat unread: the first run is unknown, nothing offered; read, a guest owes none", async () => {
  for (const guest of [false, true]) {
    const world = platform({ first: false, guest });
    const p = page(world, { at: "apps", guest: null });
    await p.load();
    world.cut(at(/^\/api\/seat$/, "GET"));
    assert.equal(await p.onboarding.owesFirstAgent(), "unknown", "their seat unread");
    assert.equal(p.onboarding.offered(), false, "nothing offered");
    assert.equal(await p.onboarding.owesFirstAgent(), guest ? "not owed" : "owed", "their seat read");
    assert.equal(p.onboarding.offered(), !guest, guest ? "a guest is offered nothing" : "a seat is offered it");
  }
});

test("an agent of theirs on their computer and no chats: no first agent owed, nothing offered", async () => {
  const world = platform({ first: false });
  const agent = world.make("xbt-2000", "agent", "XBT-2000");
  world.files(agent).set("agent.json", "{}");
  world.assign(agent, "npub1xbt");
  const p = page(world, { at: "settings" });
  await p.load();
  assert.equal(await p.onboarding.owesFirstAgent(), "not owed");
  assert.equal(p.onboarding.offered(), false);
  // and opened at home, nothing is made
  world.writes();
  await page(world).opened();
  await world.quiet();
  assert.deepEqual(world.writes(), []);
});

// Master's e2e on #1931 (sessions-ui, FIN-1287): their agent on their
// computer, its fragment listed as an app (its live fragment.json names no
// kind: the list says an app until it has), and no chats. Started at
// Settings, the decider read "no agent of theirs" from the list's kinds
// alone, said owed and put the first run off; their way home made a
// second agent and "Your first chat" over what they had opened. The
// computer's word that it is theirs and set up is enough.
test("an agent of theirs on their computer, listed as an app, and no chats: nothing owed at Settings, nothing made on the way home", async () => {
  const world = platform({ first: false });
  const agent = world.make("juniper", "app", "Juniper");
  world.assign(agent, "npub1juniper");
  const p = page(world, { at: "settings" });
  world.writes();
  await p.opened();
  assert.equal(await p.onboarding.owesFirstAgent(), "not owed");
  assert.equal(p.onboarding.offered(), false, "nothing offered");
  await p.home();
  await world.quiet();
  assert.deepEqual(world.writes(), [], "nothing made");
});

// Paul, 2026-12-21 (FIN-1287), after the Codex round: a failed read never
// makes an agent. A new person whose computer is unread waits for a read
// that answers: the page says it couldn't check for their agent, with Try
// again, and Try again's read, once it answers, makes it (#459 had it owed
// all the same while they had no chats).
test("their computer unread and no chats: nothing made, it says it couldn't check for their agent; Try again's read, answering, makes it", async () => {
  const world = platform({ first: false });
  const p = page(world);
  p.unread(true);
  await p.opened();
  await world.quiet();
  assert.equal(await p.onboarding.owesFirstAgent(), "unknown");
  assert.equal(p.onboarding.offered(), false, "nothing offered");
  assert.deepEqual(world.writes(), [], "nothing made");
  assert.equal(p.notices.at(-1), "Couldn't check for your agent", "said, with Try again");
  await p.press();
  await world.quiet();
  assert.deepEqual(world.writes(), [], "still unread: nothing made");
  p.unread(false);
  await p.press();
  await world.quiet();
  firstRunMade(world);
});

// their first agent, made as its own new chat, beside the chat shared with
// them, which is as it was
const madeBeside = (world, shared) => {
  const rows = world.rows();
  const made = rows.filter((f) => f.kind === "agent");
  assert.equal(made.length, 1, `one agent: ${made.map((f) => f.name)}`);
  const own = rows.filter((f) => f.kind === "chat" && f.role === "owner");
  assert.equal(own.length, 1, `one chat of theirs: ${own.map((f) => f.name)}`);
  const id = world.computer().agents.find((a) => a.fragment === made[0].name)?.identity;
  assert.ok(id && world.members(own[0].name).has(id), "it is in its own chat");
  // (the platform's agents follow their person in it: decision 64; the making joins nothing there)
  assert.deepEqual([...world.members(shared)], ["npub1theirs"], "the making joined nothing to the shared chat");
  return own[0].name;
};

// Paul, 2026-12-21 (FIN-1287), after the Codex round: no agent of their
// own means one is owed, whatever is shared with them; it is made at home
// as its own new chat (#1931 owed none beside another's chat, and New agent
// shows only beside an agent: they had no way to make one).
test("a seat with only a chat shared with them owes their first agent: offered at Settings, made at home as its own new chat", async () => {
  const world = platform({ first: false });
  const shared = world.shared("plans", "Plans");
  const p = page(world, { at: "settings" });
  await p.opened();
  assert.equal(await p.onboarding.owesFirstAgent(), "owed");
  assert.equal(p.onboarding.offered(), true, "offered at Settings");
  assert.deepEqual(world.writes(), [], "nothing made at Settings");
  const home = page(world);
  await home.opened();
  await world.quiet();
  const chat = madeBeside(world, shared);
  assert.deepEqual(home.frames(), [chat], "its own chat opened at home");
  assert.deepEqual(home.notices, ["Making your agent…"]);
});

// ...and the first run never covers a chat shared with them that is open
// (the page's start opened it, or they did): made all the same, nothing
// said over it, its chat in the sidebar; a failure before its chat is put
// off to the next read, said over nothing.
test("the first run covers no chat shared with them that is open: made all the same, nothing said over it", async () => {
  // their computer unread as the page started, which opened that chat;
  // then a read answers
  {
    const world = platform({ first: false });
    const shared = world.shared("plans", "Plans");
    const p = page(world);
    p.unread(true);
    await p.opened();
    await p.home(shared);
    assert.deepEqual(world.writes(), [], "unread: nothing made");
    const said = p.notices.length;
    p.unread(false);
    await p.refreshed();
    await world.quiet();
    madeBeside(world, shared);
    assert.equal(p.current(), shared, "the shared chat stays open");
    assert.deepEqual(p.notices.slice(said), [], "nothing said over it");
  }
  // a making at home, and they open the shared chat before its own is made
  {
    const world = platform({ first: false });
    const shared = world.shared("plans", "Plans");
    world.hold(at(/^\/api\/fragments$/, "POST"));
    const p = page(world);
    const making = p.opened();
    await until(() => world.holding() === 1);
    await p.home(shared);
    world.release();
    await making;
    await world.quiet();
    madeBeside(world, shared);
    assert.equal(p.current(), shared, "the shared chat stays open");
  }
  // ...and its chat's make fails: said over nothing, put off; the next read goes on
  {
    const world = platform({ first: false });
    const shared = world.shared("plans", "Plans");
    world.hold(at(/^\/api\/fragments$/, "POST"));
    const p = page(world);
    const making = p.opened();
    await until(() => world.holding() === 1);
    await p.home(shared);
    const said = p.notices.length;
    world.release(true);
    await making;
    await world.quiet();
    assert.deepEqual(p.notices.slice(said), [], "nothing said over it");
    assert.ok(p.onboarding.putOff(), "put off to the next read");
    await p.refreshed();
    await world.quiet();
    madeBeside(world, shared);
    assert.equal(p.current(), shared, "the shared chat stays open");
  }
});

// Codex round 2 on 614a328f9 (FIN-1287).
// A new person on Settings whose seat read failed: unknown, nothing offered;
// a read that answers later, still on Settings, offers it there.
// FIN-1287's second re-land: a page asked to show a chat (an alert's
// `?chat=`, or the chat it was on as it reloaded) opens it, whatever is
// owed. #1943 made the first run at home before any chat opened, so a
// person with no agent of their own who opened an alert, or reloaded on a
// chat, saw "Making your agent…" in its place (master's frames lane). The
// first run never takes the place of what was asked: it goes on beside
// it, its chat coming to the sidebar, nothing said over it.
for (const whose of ["their own", "shared with them"]) {
  test(`a page asked to show a chat ${whose}, no agent of theirs: it opens as asked, and their first agent is made beside it, its chat to the sidebar`, async () => {
    const world = platform({ first: false });
    const asked = whose === "their own" ? world.make("notes", "chat", "Notes") : world.shared("plans", "Plans");
    const p = page(world, { asked });
    await p.opened();
    await world.quiet();
    assert.deepEqual(p.openings(), [[asked, false]], "the chat asked, and nothing else, opened");
    assert.equal(p.current(), asked, "it stays open");
    assert.deepEqual(p.notices, [], "nothing said over it");
    const rows = world.rows();
    const made = rows.filter((f) => f.kind === "agent");
    assert.equal(made.length, 1, `one agent: ${made.map((f) => f.name)}`);
    const own = rows.filter((f) => f.kind === "chat" && f.role === "owner" && f.name !== asked);
    assert.equal(own.length, 1, `its own new chat: ${own.map((f) => f.name)}`);
    const id = world.computer().agents.find((a) => a.fragment === made[0].name)?.identity;
    assert.ok(id && world.members(own[0].name).has(id), "it is in its own chat");
  });
}

// ...and a seat of theirs that has not reached the ledger yet (just
// given): waited for there, as at home, never refused and dropped; nothing
// said over the chat (Codex, on this re-land: beside it, the first run
// skipped the wait, its create was refused, and nothing tried again).
test("a page asked to show a chat shared with them, their seat not yet in the ledger: it is waited for beside it, and their first agent made, nothing said over it", async () => {
  const world = platform({ first: false });
  const asked = world.shared("plans", "Plans");
  world.lagSeat(2);
  const p = page(world, { asked, seat: {} });
  await p.opened();
  await world.quiet();
  madeBeside(world, asked);
  assert.deepEqual(p.openings(), [[asked, false]], "the chat asked, and nothing else, opened");
  assert.deepEqual(p.notices, [], "nothing said over it");
});

// ...and an Add a reload cut short, none owed, goes on beside the chat
// asked, never in its place.
test("a page asked to show another chat, an Add a reload cut short: it opens as asked, and the Add goes on beside it", async () => {
  const world = platform();
  const first = page(world);
  await first.load();
  world.cut(at(/\/agents\/wren--/, "PUT"), false);
  await adding(first);
  const asked = world.rows().find((f) => f.kind === "chat" && labelOf(f.name) === "xbt-2000-chat").name;
  const again = page(world, { asked });
  await again.opened();
  await world.quiet();
  madeWhole(world);
  assert.deepEqual(again.openings(), [[asked, false]], "the chat asked, and nothing else, opened");
  assert.equal(again.current(), asked, "it stays open");
});

test("their seat unread on Settings, then a read that answers: the first agent offered there, nothing made", async () => {
  const world = platform({ first: false });
  const p = page(world, { at: "settings", guest: null });
  world.cut(at(/^\/api\/seat$/, "GET"));
  await p.opened();
  assert.equal(p.onboarding.offered(), false, "unknown: nothing offered yet");
  await p.refreshed();
  assert.equal(p.onboarding.offered(), true, "owed: offered on Settings");
  assert.deepEqual(world.rows(), [], "nothing made away from home");
});

// The first run's agent made and in its chat, a step after it lost (its
// joining's answer, or its hello): Try again finishes what is left.
for (const [what, when, done] of [
  ["its joining's answer was lost", at(/\/members\/npub1[^/]*$/, "PUT"), true],
  ["its hello failed", at(/^\/api\/f\/[^/]+\/channels\/tasks$/, "POST"), false],
]) {
  test(`a first run cut short once ${what}: Try again finishes it, its hello said in its chat`, async () => {
    const world = platform({ first: false });
    const p = page(world);
    world.cut(when, done);
    await p.opened();
    const chat = p.onboarding.setupChat();
    assert.ok(chat && p.onboarding.setupFor(chat).error, "its chat says what failed");
    p.onboarding.retrySetup(chat);
    await p.onboarding.creatingAgent();
    await world.quiet();
    firstRunMade(world);
    const agent = world.rows().find((f) => f.kind === "agent").name;
    assert.equal(world.tasks(agent)?.get("hello")?.chat, chat, "its hello, in its chat");
  });
}

// A move cut short once its agent was written, before its chat (their
// first agent here): on no computer, it is not set up, and the page opened
// next makes it whole, saying no hello (its Yes never sent).
test("a move cut short before its chat, their first here: the page opened next makes its agent whole", async () => {
  const world = platform({ first: false });
  const first = page(world, { at: "move" });
  await first.load();
  world.cut(create("wren-chat"));
  await assert.rejects(moving(first));
  await page(world).opened();
  await world.quiet();
  madeWhole(world, { said: false });
});
