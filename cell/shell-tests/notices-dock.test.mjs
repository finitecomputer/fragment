// cell/shell/computer.js's docked card (FIN-1056): a notice about one of
// the person's agents (`agent`: a Vault ask's) is drawn over that agent's
// open chat, above its composer, where the chat said it keeps room
// (`dock-at`), and the chat is told how tall a room to keep (`dock`); any
// other stays in the band, docking once its agent's chat is opened. It
// rises in once, a Save from it says so a moment in the server's words
// (`done`), and anything else folds it away; the chat's room closes after.
// The real `createComputer`, its page faked as far as the band and the
// dock.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createComputer } from "../shell/computer.js";

class Node {
  constructor(tag, cls, text) {
    Object.assign(this, { tag, className: cls ?? "", textContent: text ?? "", children: [], dataset: {}, hidden: false, disabled: false, onclick: null, attrs: {}, offsetHeight: 0 });
    this.classList = {
      add: (c) => (this.className += ` ${c}`),
      contains: (c) => this.className.split(" ").includes(c),
    };
    this.style = {};
  }
  append(...c) {
    this.children.push(...c);
  }
  replaceChildren(...c) {
    this.children = [...c];
  }
  get firstElementChild() {
    return this.children[0] ?? null;
  }
  setAttribute(k, v) {
    this.attrs[k] = v;
  }
  querySelector(tag) {
    return walk(this).find((n) => n.tag === tag) ?? null;
  }
  focus() {
    globalThis.document.activeElement = this;
  }
  addEventListener(type, heard) {
    (this.listeners ??= []).push({ type, heard });
  }
  getBoundingClientRect() {
    return this.rect ?? { left: 0, top: 0, right: 0, bottom: 0, width: 0, height: 0 };
  }
}
const walk = (n) => [n, ...n.children.flatMap(walk)];
const settle = () => new Promise((r) => setTimeout(r, 0));

function clock(start = 0) {
  let now = start;
  let next = 1;
  const due = new Map();
  return {
    now: () => now,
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

const AGENT = "dome--d3qt";
const ASK = "vault_ask:ae7a341ef9e1e6f9a645070bb874f1ae";
const ROUTE = "/api/vault/asks/ae7a341ef9e1e6f9a645070bb874f1ae";
const ask = (o = {}) => ({
  id: ASK, kind: "vault_ask", level: "info", agent: AGENT,
  title: "dome asks for github-readonly", text: "Read-only access to your GitHub",
  detail: "Only github.com, api.github.com would receive it. dome gets a stand-in to send there, never the secret itself.",
  until: { at: Date.now() + 600_000, said: "Expires" },
  field: { placeholder: "Paste it here" },
  actions: [{ label: "Save to Vault", post: ROUTE, body: { held: "none" }, field: true, done: "github-readonly saved to your Vault" }, { label: "Decline", post: `${ROUTE}/decline`, body: {} }],
  ...o,
});

// the cover's watcher (computer.js), heard nothing here
globalThis.MutationObserver = class {
  observe() {}
  disconnect() {}
};

function page(t, first) {
  const c = clock(Date.now());
  const band = new Node("div", "computer-notices");
  const cover = Object.assign(new Node("dialog", "must-answer"), { open: false, showModal() {}, close() {} });
  // the chat column, its frame, and the dock over it: the frame from 300 to
  // 1000 across and 0 to 800 down, the column the same
  const column = new Node("main", "chat");
  column.rect = { left: 300, top: 0, right: 1000, bottom: 800, width: 700, height: 800 };
  const dockBox = Object.assign(new Node("div", "ask-dock"), { hidden: true, offsetParent: column });
  const frames = { chat: Object.assign(new Node("iframe"), { rect: { left: 300, top: 0, right: 1000, bottom: 800, width: 700, height: 800 } }), other: new Node("iframe") };
  globalThis.document = { hidden: false, activeElement: null, body: null, addEventListener() {}, removeEventListener() {}, createElementNS: (ns, tag) => new Node(tag), getElementById: (id) => ({ "computer-notices": band, "must-answer": cover, "ask-dock": dockBox })[id] ?? null };
  const calls = [];
  const api = (method, path, body) => new Promise((ok, fail) => calls.push({ method, path, body, ok, fail }));
  const reads = { asked: 0, shown: 0, updating: false, listFailed: false, noticesFailed: false };
  const shell = { notices: first, opened: [], open: { frame: frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] } };
  const told = [];
  let ui = null;
  const load = async () => {
    const answer = await api("GET", "/api/notices");
    shell.notices = answer.notices;
    ui.renderComputer();
  };
  const stub = () => new Node("div");
  ui = createComputer({
    api, el: (tag, cls, text) => new Node(tag, cls, text), seg: (s) => s, named: (n) => n, section: stub, line: stub, actionLine: stub,
    computer: () => ({ computer: "computer:aa", phase: "awake", generation: 3, notices: [] }), notices: () => shell.notices, agents: () => new Map(), computerFailed: () => false, setupPending: () => true,
    made: () => {}, computerIs: () => {}, openScreen: () => {}, markOffer: () => {}, reads: () => reads, load, timers: c, now: c.now, openPage: () => {},
    dock: () => shell.open, agentChat: (fragment) => (shell.open?.agents.includes(fragment) ? null : () => shell.opened.push(fragment)), tellDock: (frame, height) => told.push([frame === frames.chat ? "chat" : "other", height]),
  });
  // the card as drawn is 180 tall
  const render = () => {
    ui.renderComputer();
    dockBox.offsetHeight = dockBox.hidden ? 0 : 180;
  };
  render();
  t.after(() => ui.dispose());
  const words = (n) => walk(n).filter((x) => x.tag === "strong" || x.tag === "p" || x.tag === "span").map((x) => x.textContent).filter(Boolean);
  const buttons = (n) => walk(n).filter((x) => x.tag === "button" && !x.className.includes("ask-eye")).map((x) => x.textContent);
  return { c, band, dockBox, frames, shell, calls, told, render, ui, words, buttons };
}

test("an ask from the open chat's agent is docked above its composer, not in the band, and the chat keeps room for it", (t) => {
  const p = page(t, [ask()]);
  assert.ok(p.dockBox.children[0].classList.contains("rising"), "it rises in");
  // drawn again (a minute's countdown, its height known): it rises only once
  p.render();
  assert.equal(p.band.children.length, 0, "not in the band");
  assert.equal(p.dockBox.hidden, false);
  const card = p.dockBox.children[0];
  assert.equal(card.dataset.id, ASK);
  assert.ok(!card.classList.contains("rising"));
  assert.deepEqual(p.words(card).slice(0, 2), ["dome asks for github-readonly", "Read-only access to your GitHub"]);
  assert.ok(p.words(card).some((w) => w.startsWith("Expires in")), "its time");
  assert.ok(p.words(card).some((w) => w.startsWith("Only github.com, api.github.com would receive it")), "where it goes, in the server's words");
  assert.deepEqual(p.buttons(card), ["Save to Vault", "Decline"], "the main answer first (drawn last, at the right)");
  // placed where the chat said, over its frame: 8 over the room's bottom
  assert.deepEqual(p.dockBox.style, { left: "70px", width: "560px", bottom: "128px" });
  // the room as tall as the card and its gap
  assert.deepEqual(p.told.at(-1), ["chat", 188]);
});

test("its field is masked, shown and hidden again by its eye, and kept through a redraw", (t) => {
  const p = page(t, [ask()]);
  p.render();
  const input = p.dockBox.querySelector("input");
  assert.equal(input.type, "password");
  input.value = "github_pat_x";
  walk(p.dockBox).find((n) => n.className.includes("ask-eye")).onclick();
  const again = p.dockBox.querySelector("input");
  assert.equal(again, input, "the same input, what was pasted with it");
  assert.equal(again.type, "text");
  assert.equal(walk(p.dockBox).find((n) => n.className.includes("ask-eye")).attrs["aria-pressed"], "true");
  walk(p.dockBox).find((n) => n.className.includes("ask-eye")).onclick();
  assert.equal(p.dockBox.querySelector("input").type, "password");
});

test("one about another agent, a page shown, or a chat that never said where, stays in the band", (t) => {
  const p = page(t, [ask({ agent: "juniper--k3x9" })]);
  p.render();
  assert.equal(p.band.children.length, 1);
  assert.equal(p.dockBox.hidden, true);
  p.shell.notices = [ask()];
  p.shell.open = null;
  p.render();
  assert.equal(p.band.children.length, 1, "no chat open, or one that keeps no room");
  assert.equal(p.dockBox.hidden, true);
  assert.ok(!p.told.some(([, h]) => h > 0), "no chat asked to keep room");
});

test("Save from it posts the paste, says so a moment, then closes the chat's room", async (t) => {
  const p = page(t, [ask()]);
  p.render();
  p.dockBox.querySelector("input").value = "github_pat_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  assert.deepEqual([p.calls[0].path, p.calls[0].body], [ROUTE, { held: "none", value: "github_pat_x" }]);
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  // drawn again before the read without it lands (the chat's room
  // resized, an older read come late, still with it)
  p.render();
  p.calls[1].ok({ notices: [] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"], "the server's words, naming it");
  assert.equal(p.dockBox.hidden, false);
  p.c.tick(2_600);
  assert.ok(p.dockBox.children[0].classList.contains("leaving"), "it fades");
  p.c.tick(200);
  assert.equal(p.dockBox.hidden, true);
  assert.deepEqual(p.told.at(-1), ["chat", 0], "the chat's room closed");
});

test("a read without it that lands before Save's own answer keeps it, busy, and the answer then says Saved", async (t) => {
  const p = page(t, [ask()]);
  p.render();
  p.dockBox.querySelector("input").value = "github_pat_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  // the change told the page first: its read, without the ask, lands
  p.shell.notices = [];
  p.render();
  assert.equal(p.dockBox.hidden, false);
  assert.equal(p.dockBox.children[0].dataset.id, ASK, "the card kept, as it was");
  assert.ok(!p.dockBox.children[0].classList.contains("leaving"));
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p.calls[1].ok({ notices: [] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"], "the server's words, naming it");
});

test("one that came while its chat wasn't open waits in the band, and docks over that chat once it is opened", (t) => {
  const p = page(t, [ask()]);
  // settings opened: no chat says where (what was docked folds away)
  p.shell.open = null;
  p.render();
  p.c.tick(200);
  assert.equal(p.band.children.length, 1, "in the band, its title naming the agent");
  assert.equal(p.dockBox.hidden, true);
  // that agent's chat opened
  p.shell.open = { frame: p.frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] };
  p.render();
  assert.equal(p.band.children.length, 0, "gone from the band");
  assert.equal(p.dockBox.hidden, false);
  assert.equal(p.dockBox.children[0].dataset.id, ASK);
  assert.ok(p.dockBox.children[0].classList.contains("rising"), "it rises in there");
  assert.deepEqual(p.dockBox.style, { left: "70px", width: "560px", bottom: "128px" });
  assert.deepEqual(p.told.at(-1), ["chat", 188]);
});

test("waiting in the band, it offers a way to its agent's chat; docked, or about no agent, it doesn't", (t) => {
  const p = page(t, [ask()]);
  const way = () => walk(p.band).find((n) => n.className === "notice-open-chat") ?? null;
  assert.equal(way(), null, "docked: no way, it is there");
  p.shell.open = null;
  p.render();
  p.c.tick(200);
  const go = way();
  assert.ok(go, "in the band: a way to its chat");
  assert.equal(go.dataset.openChat, AGENT);
  assert.equal(go.tag, "button");
  go.onclick();
  assert.deepEqual(p.shell.opened, [AGENT], "that agent's chat asked for");
  // a notice about no agent (the computer's own) offers none
  p.shell.notices = [ask({ id: "computer:update", kind: "update", agent: undefined })];
  p.render();
  assert.equal(way(), null);
});

test("an answer whose server says no words of its own says Done", async (t) => {
  const p = page(t, [ask({ field: null, actions: [{ label: "Allow", post: ROUTE, body: { allow: true, held: "r1" } }, { label: "Decline", post: `${ROUTE}/decline`, body: {} }] })]);
  p.render();
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Allow").onclick();
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p.calls[1].ok({ notices: [] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["Done"]);
});

test("declined, expired or answered elsewhere, it folds away with nothing said", (t) => {
  const p = page(t, [ask()]);
  p.render();
  p.shell.notices = [];
  p.render();
  assert.ok(p.dockBox.children[0].classList.contains("leaving"));
  assert.ok(!p.words(p.dockBox).some((w) => w.includes("saved to your Vault")));
  p.c.tick(200);
  assert.equal(p.dockBox.hidden, true);
  assert.deepEqual(p.told.at(-1), ["chat", 0]);
});

test("another chat opened: the one it was docked over closes its room", (t) => {
  const p = page(t, [ask()]);
  p.render();
  p.shell.open = { frame: p.frames.other, at: { left: 0, width: 500, bottom: 100 }, agents: ["juniper--k3x9"] };
  p.render();
  assert.equal(p.band.children.length, 1, "back in the band");
  p.c.tick(200);
  assert.ok(p.told.some(([which, h]) => which === "chat" && h === 0));
});

test("a field revealed while docked is masked again in the band, keeping what was pasted", (t) => {
  const p = page(t, [ask()]);
  p.render();
  p.dockBox.querySelector("input").value = "github_pat_secret";
  walk(p.dockBox).find((n) => n.className === "ask-eye").onclick();
  assert.equal(p.dockBox.querySelector("input").type, "text");
  // moving to a page with no chat (Settings): band has no Hide toggle, so it re-masks
  p.shell.open = null;
  p.render();
  const inBand = p.band.querySelector("input");
  assert.equal(inBand.type, "password", "re-masked in the band");
  assert.equal(inBand.value, "github_pat_secret", "pasted value kept");
  // back in the agent's chat, revealed again, then switching to another agent's chat
  p.shell.open = { frame: p.frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] };
  p.render();
  assert.equal(p.dockBox.querySelector("input").type, "password");
  assert.equal(walk(p.dockBox).find((n) => n.className === "ask-eye").attrs["aria-pressed"], "false");
  walk(p.dockBox).find((n) => n.className === "ask-eye").onclick();
  assert.equal(p.dockBox.querySelector("input").type, "text");
  p.shell.open = { frame: p.frames.other, at: { left: 0, width: 500, bottom: 100 }, agents: ["juniper--k3x9"] };
  p.render();
  assert.equal(p.band.querySelector("input").type, "password", "re-masked when switching chats");
  assert.equal(p.band.querySelector("input").value, "github_pat_secret");
});

test("two asks for the same agent: Save shows the first's confirmation before the second rises in", async (t) => {
  const ASK2 = "vault_ask:bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
  const ask2 = ask({ id: ASK2, title: "dome asks for stripe-key" });
  const p = page(t, [ask(), ask2]);
  p.render();
  assert.equal(p.dockBox.children[0].dataset.id, ASK);
  assert.deepEqual(p.band.children.map((r) => r.dataset.id), [ASK2]);
  p.dockBox.querySelector("input").value = "github_pat_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  // refresh arrives after Save's answer with the second ask still pending
  p.calls[1].ok({ notices: [ask2] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"], "first ask's confirmation shows");
  assert.deepEqual(p.band.children.map((r) => r.dataset.id), [ASK2], "second ask stays in the band while confirmation shows");
  // another redraw during DONE_MS keeps the confirmation up and the second ask in the band
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"]);
  assert.deepEqual(p.band.children.map((r) => r.dataset.id), [ASK2]);
  p.c.tick(2_600);
  assert.ok(p.dockBox.children[0].classList.contains("leaving"));
  assert.deepEqual(p.band.children.map((r) => r.dataset.id), [ASK2], "still waiting while confirmation fades");
  p.c.tick(200);
  assert.equal(p.band.children.length, 0, "second ask left the band");
  assert.equal(p.dockBox.hidden, false);
  assert.equal(p.dockBox.children[0].dataset.id, ASK2, "second ask rose into the dock");
  assert.ok(p.dockBox.children[0].classList.contains("rising"));
});

test("two asks for the same agent: a refresh before Save's answer keeps the first busy, then confirms, then docks the second", async (t) => {
  const ASK2 = "vault_ask:cccccccccccccccccccccccccccccccc";
  const ask2 = ask({ id: ASK2, title: "dome asks for stripe-key" });
  const p = page(t, [ask(), ask2]);
  p.render();
  p.dockBox.querySelector("input").value = "github_pat_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  // refresh lands before POST resolves, dropping ask1 and leaving ask2
  p.shell.notices = [ask2];
  p.render();
  assert.equal(p.dockBox.hidden, false);
  assert.equal(p.dockBox.children[0].dataset.id, ASK, "first ask stays busy in the dock");
  assert.deepEqual(p.band.children.map((r) => r.dataset.id), [ASK2], "second ask does not preempt it");
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p.calls[1].ok({ notices: [ask2] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"], "first ask's confirmation still shows");
  assert.deepEqual(p.band.children.map((r) => r.dataset.id), [ASK2]);
  p.c.tick(2_600);
  p.c.tick(200);
  assert.equal(p.band.children.length, 0);
  assert.equal(p.dockBox.children[0].dataset.id, ASK2, "second ask rises once confirmation ends");
  assert.ok(p.dockBox.children[0].classList.contains("rising"));
});

test("leaving the chat while a confirmation is showing clears it and lets another chat dock its own ask", async (t) => {
  const OTHER = "juniper--k3x9";
  const otherAsk = ask({ id: "vault_ask:dddddddddddddddddddddddddddddddd", agent: OTHER, title: "juniper asks for linear-key" });
  // direct chat-to-chat switch during confirmation
  const p = page(t, [ask(), otherAsk]);
  p.render();
  p.dockBox.querySelector("input").value = "github_pat_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p.calls[1].ok({ notices: [otherAsk] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"]);
  p.shell.open = { frame: p.frames.other, at: { left: 0, width: 500, bottom: 100 }, agents: [OTHER] };
  p.render();
  assert.equal(p.dockBox.hidden, false);
  assert.equal(p.dockBox.children[0].dataset.id, otherAsk.id, "other chat's ask docks immediately");
  assert.equal(p.band.children.length, 0);
  assert.ok(p.told.some(([which, h]) => which === "chat" && h === 0), "previous chat's room closed");
  // switching to Settings during confirmation clears it and closes the chat's room
  p.dockBox.querySelector("input").value = "lin_api_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  p.calls[2].ok({ id: "dddddddddddddddddddddddddddddddd", state: "saved" });
  await settle();
  p.calls[3].ok({ notices: [] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"]);
  p.shell.open = null;
  p.render();
  assert.equal(p.dockBox.hidden, true);
  assert.deepEqual(p.told.at(-1), ["other", 0]);
});
