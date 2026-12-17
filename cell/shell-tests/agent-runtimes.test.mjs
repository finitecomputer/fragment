// cell/shell/agent-runtimes.js: what each of the person's agents' runtime
// offers beyond its chats, from its agent.json's `runtime`: a Claude agent
// a door but no profile and no screen, a Hermes one all three; unread, or unreadable, as
// before; a runtime the shell does not know, nothing. The controls drawn
// for it (Settings' Open, its Screens) are hidden as its runtime is read.
// One that runs alone, on its person's own computer still (made before
// FIN-1223), goes to a computer of its own (`moveAlone`) while it does
// nothing, which is woken once after.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createRuntimes, moveAlone, ownComputer, RUNTIME_OFFERS } from "../shell/agent-runtimes.js";

// Robin's agents on their computer, each agent.json as the platform answers
// it (`null`: a read that fails; absent: none, 404), and Sam's agent, which
// Robin's list holds as another's.
const HELD = { "clio--a1b2": { runtime: "claude" }, "juniper--c3d4": { tier: "cheap" }, "wren--e5f6": null, "quill--g7h8": { runtime: "a-runtime-from-later" }, "hazel--p5q6": { runtime: "codex" }, "ash--r7s8": { runtime: "antigravity" } };
function world() {
  const roster = ["clio--a1b2", "juniper--c3d4", "wren--e5f6", "quill--g7h8", "hazel--p5q6", "ash--r7s8", "rook--j9k2", "sams--m3n4"].map((fragment) => ({ fragment, identity: `npub1${fragment}` }));
  const asked = [];
  const agentJson = async (agent) => {
    asked.push(agent);
    if (!(agent in HELD)) throw Object.assign(new Error("not found"), { status: 404 });
    if (HELD[agent] === null) throw Object.assign(new Error("refused"), { status: 500 });
    return structuredClone(HELD[agent]);
  };
  const runtimes = createRuntimes({
    agentJson, agents: () => new Map(roster.map((a) => [a.identity, a])),
    own: (f) => f.role === "owner", byName: (name) => ({ name, role: name === "sams--m3n4" ? "editor" : "owner" }),
  });
  return { runtimes, asked };
}
const ALL = ["profile", "screen", "skills", "doors"];
const offered = (r, agent) => ALL.filter((what) => r.offers(agent, what));

test("a Claude, Codex or Antigravity agent offers a door, but neither its profile nor its screen; a Hermes one all; none named is Hermes", async () => {
  const { runtimes } = world();
  await runtimes.loadRuntimes();
  assert.deepEqual(offered(runtimes, "clio--a1b2"), ["doors"]);
  assert.deepEqual(offered(runtimes, "hazel--p5q6"), ["doors"], "Codex");
  assert.deepEqual(offered(runtimes, "ash--r7s8"), ["doors"], "Antigravity");
  assert.deepEqual(offered(runtimes, "juniper--c3d4"), ALL);
  assert.deepEqual(offered(runtimes, "rook--j9k2"), ALL, "no agent.json (404): Hermes");
});

test("unread, or its read failed, an agent is offered what it was before; a runtime not known here, nothing", async () => {
  const { runtimes } = world();
  assert.deepEqual(offered(runtimes, "clio--a1b2"), ALL, "not read yet");
  await runtimes.loadRuntimes();
  assert.deepEqual(offered(runtimes, "wren--e5f6"), ALL, "its read failed");
  assert.deepEqual(offered(runtimes, "quill--g7h8"), [], "a runtime this shell does not know");
});

test("each of the person's agents is read once a page, another's never", async () => {
  const { runtimes, asked } = world();
  const first = runtimes.loadRuntimes();
  await runtimes.loadRuntimes(); // its reads begun already: none again
  await first;
  await runtimes.loadRuntimes();
  assert.deepEqual(asked.filter((a) => a !== "wren--e5f6").sort(), ["ash--r7s8", "clio--a1b2", "hazel--p5q6", "juniper--c3d4", "quill--g7h8", "rook--j9k2"]);
  assert.ok(!asked.includes("sams--m3n4"), "not theirs");
});

test("a control drawn before its agent's runtime is read is hidden once it is, and a line of them with it", async () => {
  const { runtimes } = world();
  const node = () => ({ dataset: {}, hidden: false });
  const clioOpen = runtimes.markOffer(node(), "clio--a1b2", "profile");
  const clioScreen = runtimes.markOffer(node(), "clio--a1b2", "screen");
  const juniperScreen = runtimes.markOffer(node(), "juniper--c3d4", "screen");
  const screens = { dataset: { offers: "" }, hidden: false, querySelectorAll: () => [clioScreen] };
  assert.equal(clioOpen.hidden, false, "drawn unread: as before");
  globalThis.document = { querySelectorAll: (sel) => (sel === "[data-offer]" ? [clioOpen, clioScreen, juniperScreen] : [screens]) };
  try {
    await runtimes.loadRuntimes();
  } finally {
    delete globalThis.document;
  }
  assert.deepEqual([clioOpen.hidden, clioScreen.hidden, juniperScreen.hidden, screens.hidden], [true, true, false, true]);
});

test("a section of them (Settings' Telegram) with none shown goes, and its link in Settings' nav with it", async () => {
  const { runtimes } = world();
  const node = () => ({ dataset: {}, hidden: false });
  const quill = runtimes.markOffer(node(), "quill--g7h8", "doors");
  const juniper = runtimes.markOffer(node(), "juniper--c3d4", "doors");
  const only = (rows, id) => ({ id, dataset: { offers: "" }, hidden: false, querySelectorAll: () => rows });
  const unknowns = only([quill], "settings-telegram");
  const both = only([quill, juniper], "settings-both");
  const links = { "settings-telegram": { hidden: false }, "settings-both": { hidden: false } };
  globalThis.document = {
    querySelectorAll: (sel) => (sel === "[data-offer]" ? [quill, juniper] : [unknowns, both]),
    querySelector: (sel) => links[sel.match(/data-section="([^"]+)"/)?.[1]] ?? null,
  };
  try {
    await runtimes.loadRuntimes();
  } finally {
    delete globalThis.document;
  }
  assert.deepEqual([quill.hidden, juniper.hidden], [true, false]);
  assert.deepEqual([unknowns.hidden, links["settings-telegram"].hidden], [true, true], "an agent's alone whose runtime this shell does not know: the section and its link go");
  assert.deepEqual([both.hidden, links["settings-both"].hidden], [false, false], "a Hermes agent's shown: both stay");
});

test("Claude Code, Codex and Antigravity offer a hosted door alone beyond their chats; Hermes its profile, its screen, its own skills and a hosted door; the platform's own runtime nothing beyond its chats", () => {
  assert.deepEqual(RUNTIME_OFFERS, { hermes: ["profile", "screen", "skills", "doors"], claude: ["doors"], codex: ["doors"], antigravity: ["doors"], finite: [] });
});

// Where a new agent runs (FIN-1223): Hermes on its person's own computer,
// the platform's own runtime on none, every other runtime on a computer of
// its own (onboarding.js `makeAgent`).
test("a Hermes agent runs on its person's computer; every other runtime with one, on its own", () => {
  assert.equal(ownComputer("hermes"), false);
  assert.equal(ownComputer("finite"), false, "the platform's own runtime has no computer");
  for (const runtime of ["claude", "codex", "antigravity", "a-runtime-from-later"]) assert.equal(ownComputer(runtime), true, runtime);
});

// An agent made before its runtime ran alone (FIN-1223), on its person's
// own computer, goes to its own at a load when it does nothing
// (`moveAlone`): made, assigned there, taken off theirs, then woken.
function moving({ failAssign = 0, failWake = false } = {}) {
  // Robin's own computer runs clio (Claude), juniper (Hermes) and quill (a
  // runtime from later); wren's own computer runs wren already
  const computers = [
    { computer: "computer:robin", agents: [{ fragment: "clio--a1b2" }, { fragment: "juniper--c3d4" }, { fragment: "quill--g7h8" }] },
    { computer: "computer:wren", agentsOwn: true, agents: [{ fragment: "wren--e5f6" }] },
  ];
  const calls = [];
  // what its chats say each is doing (`busy`)
  const busy = new Set();
  const on = (agent) => computers.find((c) => c.agents.some((a) => a.fragment === agent)) ?? null;
  const move = moveAlone({
    computerFor: on,
    computerOf: async (agent) => {
      calls.push(["make", agent]);
      const id = `computer:${agent.split("--")[0]}`;
      if (!computers.some((c) => c.computer === id)) computers.push({ computer: id, agentsOwn: true, agents: [] });
      return { computer: id };
    },
    assign: async (id, agent) => {
      calls.push(["assign", id, agent]);
      if (failAssign-- > 0) throw new Error("refused");
      const c = computers.find((x) => x.computer === id);
      if (!c.agents.some((a) => a.fragment === agent)) c.agents.push({ fragment: agent });
    },
    unassign: async (id, agent) => {
      calls.push(["unassign", id, agent]);
      const c = computers.find((x) => x.computer === id);
      c.agents = c.agents.filter((a) => a.fragment !== agent);
    },
    busy: (agent) => busy.has(agent),
    wake: async (id) => {
      calls.push(["wake", id]);
      if (failWake) throw new Error("no room");
    },
  });
  return { move, calls, computers, on, busy };
}

test("an agent that runs alone, on its person's computer, goes to its own: made, assigned there, taken off theirs, then its own woken (its bridge follows its chats)", async () => {
  const { move, calls, on } = moving();
  assert.equal(await move("clio--a1b2", "claude"), true);
  assert.deepEqual(calls, [["make", "clio--a1b2"], ["assign", "computer:clio", "clio--a1b2"], ["unassign", "computer:robin", "clio--a1b2"], ["wake", "computer:clio"]]);
  assert.equal(on("clio--a1b2").computer, "computer:clio");
  assert.equal(await move("quill--g7h8", "codex"), true, "a runtime from later runs alone too");
});

test("a Hermes agent, the platform's, one on its own computer already, or one on no computer of theirs stays where it is", async () => {
  const { move, calls } = moving();
  assert.equal(await move("juniper--c3d4", "hermes"), false);
  assert.equal(await move("juniper--c3d4", "finite"), false);
  assert.equal(await move("wren--e5f6", "claude"), false, "on its own computer already");
  assert.equal(await move("rook--j9k2", "claude"), false, "on no computer of theirs (another place's, or none)");
  assert.deepEqual(calls, []);
});

test("a move cut short leaves it on their computer, and the next load goes on with it; one under way is not begun again", async () => {
  const { move, calls, on } = moving({ failAssign: 1 });
  await assert.rejects(move("clio--a1b2", "claude"));
  assert.equal(on("clio--a1b2").computer, "computer:robin", "not taken off theirs before its own runs it");
  const [a, b] = await Promise.all([move("clio--a1b2", "claude"), move("clio--a1b2", "claude")]);
  assert.deepEqual([a, b], [true, false]);
  assert.deepEqual(calls.filter(([what]) => what === "unassign"), [["unassign", "computer:robin", "clio--a1b2"]]);
  assert.equal(on("clio--a1b2").computer, "computer:clio");
});

// Codex on the move: its bridge on their computer drops a turn under way
// as it leaves, so it goes only while its chats say it does nothing; a
// wake refused (no room) leaves it moved, its next start following its chats.
test("one working or waiting in a chat (or not known: the list not live) is not moved, until a load finds it doing nothing", async () => {
  const { move, calls, on, busy } = moving();
  busy.add("clio--a1b2");
  assert.equal(await move("clio--a1b2", "claude"), false);
  assert.deepEqual(calls, [], "nothing asked while it works");
  assert.equal(on("clio--a1b2").computer, "computer:robin");
  busy.delete("clio--a1b2");
  assert.equal(await move("clio--a1b2", "claude"), true, "the next load, it done");
  assert.equal(on("clio--a1b2").computer, "computer:clio");
});

test("its own computer's wake refused, it is moved all the same", async () => {
  const { move, calls, on } = moving({ failWake: true });
  const said = console.error;
  console.error = () => {};
  try {
    assert.equal(await move("clio--a1b2", "claude"), true);
  } finally {
    console.error = said;
  }
  assert.deepEqual(calls.at(-1), ["wake", "computer:clio"]);
  assert.equal(on("clio--a1b2").computer, "computer:clio");
});

// Codex on the move: a row of its grants their computer kept from before
// is handed to its fragment only by an ask it answers; moved after one it
// did not, the row would be lost, and it would run with all its owner has.
test("one whose grants their computer's view could not read is not moved, until a load reads them", async () => {
  const { move, calls, on, computers } = moving();
  const row = computers[0].agents.find((a) => a.fragment === "clio--a1b2");
  row.grantsUnread = true;
  assert.equal(await move("clio--a1b2", "claude"), false);
  assert.deepEqual(calls, [], "nothing asked while its grants are unread");
  assert.equal(on("clio--a1b2").computer, "computer:robin");
  delete row.grantsUnread;
  assert.equal(await move("clio--a1b2", "claude"), true, "the next load, read");
  assert.equal(on("clio--a1b2").computer, "computer:clio");
});

test("each runtime read is told as it lands and at each load after, never read again", async () => {
  const told = [];
  const roster = ["clio--a1b2", "juniper--c3d4", "wren--e5f6"].map((fragment) => ({ fragment, identity: `npub1${fragment}` }));
  const runtimes = createRuntimes({
    agentJson: async (agent) => {
      if (HELD[agent] === null) throw Object.assign(new Error("refused"), { status: 500 });
      return structuredClone(HELD[agent]);
    },
    agents: () => new Map(roster.map((a) => [a.identity, a])), own: () => true, byName: (name) => ({ name }),
    read: (agent, runtime) => told.push([agent, runtime]),
  });
  await runtimes.loadRuntimes();
  assert.deepEqual(told.sort(), [["clio--a1b2", "claude"], ["juniper--c3d4", "hermes"]], "a failed read is told nothing");
  told.length = 0;
  await runtimes.loadRuntimes();
  assert.deepEqual(told.sort(), [["clio--a1b2", "claude"], ["juniper--c3d4", "hermes"]], "told again at the next load, from what was read");
});

// Codex on the move: a page left open while an agent is deleted and made
// again under its name (a Hermes agent now) must not tell the new one the
// old one's runtime, which would move it off its person's computer.
test("an agent made again under its name since is read afresh, never told the runtime read of the one before", async () => {
  const told = [];
  const held = { "clio--a1b2": { runtime: "claude" } };
  const roster = [{ fragment: "clio--a1b2", identity: "npub1first" }];
  const runtimes = createRuntimes({
    agentJson: async (agent) => structuredClone(held[agent]),
    agents: () => new Map(roster.map((a) => [a.identity, a])), own: () => true, byName: (name) => ({ name }),
    read: (agent, runtime) => told.push([agent, runtime]),
  });
  await runtimes.loadRuntimes();
  assert.deepEqual(told, [["clio--a1b2", "claude"]]);
  told.length = 0;
  roster[0] = { fragment: "clio--a1b2", identity: "npub1again" };
  held["clio--a1b2"] = {};
  await runtimes.loadRuntimes();
  assert.deepEqual(told, [["clio--a1b2", "hermes"]], "the one made again, read afresh: Hermes");
  assert.equal(runtimes.offers("clio--a1b2", "profile"), true, "it offers what Hermes does");
});
