// cell/shell/agent-runtimes.js: what each of the person's agents' runtime
// offers beyond its chats, from its agent.json's `runtime`: a Claude agent
// a door but no profile and no screen, a Hermes one all three; unread, or unreadable, as
// before; a runtime the shell does not know, nothing. The controls drawn
// for it (Settings' Open, its Screens) are hidden as its runtime is read.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createRuntimes, ownComputer, RUNTIME_OFFERS } from "../shell/agent-runtimes.js";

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
