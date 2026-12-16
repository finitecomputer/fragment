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
  // a tag, a class (`.a`) or both (`input.a`), or a list of them: enough
  // for what the page asks of its rows
  querySelectorAll(sel) {
    const one = (s) => {
      const [tag, cls] = s.trim().split(".");
      return (n) => (!tag || n.tag === tag) && (!cls || n.className.split(" ").includes(cls));
    };
    const tests = sel.split(",").map(one);
    return walk(this).filter((n) => tests.some((m) => m(n)));
  }
  querySelector(sel) {
    return this.querySelectorAll(sel)[0] ?? null;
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
  const frameRect = () => ({ left: 300, top: 0, right: 1000, bottom: 800, width: 700, height: 800 });
  const column = new Node("main", "chat");
  column.rect = frameRect();
  const dockBox = Object.assign(new Node("div", "ask-dock"), { hidden: true, offsetParent: column });
  const frames = { chat: Object.assign(new Node("iframe"), { rect: frameRect() }), other: Object.assign(new Node("iframe"), { rect: frameRect() }) };
  globalThis.document = { hidden: false, activeElement: null, body: null, addEventListener() {}, removeEventListener() {}, createElementNS: (ns, tag) => new Node(tag), getElementById: (id) => ({ "computer-notices": band, "must-answer": cover, "ask-dock": dockBox })[id] ?? null };
  const calls = [];
  const api = (method, path, body) => new Promise((ok, fail) => calls.push({ method, path, body, ok, fail }));
  const reads = { asked: 0, shown: 0, updating: false, listFailed: false, noticesFailed: false };
  const shell = { notices: first, opened: [], cardHeight: 180, open: { frame: frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] } };
  // real browser layout computes offsetHeight synchronously once unhidden
  Object.defineProperty(dockBox, "offsetHeight", {
    get() {
      if (this.hidden || !this.children.length) return 0;
      return this.children[0].className.includes("ask-done") ? 36 : shell.cardHeight;
    },
  });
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
  const render = () => ui.renderComputer();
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

// FIN-1144: a card for a secret its person keeps already, the field for
// a new value beside Allow, or leading when the agent asked to replace it
const kept = (o = {}) =>
  ask({
    title: "dome asks to use github-readonly",
    field: { placeholder: "Paste a new value" },
    actions: [
      { label: "Allow", post: ROUTE, body: { allow: true, held: "r1" }, done: "github-readonly allowed" },
      { label: "Replace", post: ROUTE, body: { replace: true, held: "r1" }, field: true, done: "github-readonly replaced in your Vault" },
      { label: "Decline", post: `${ROUTE}/decline`, body: {} },
    ],
    ...o,
  });
const replacing = () => kept({ title: "dome asks you to replace github-readonly", actions: kept().actions.slice(1) });

test("Replace beside Allow posts the paste as the new value, and says so a moment as Save does (FIN-1144)", async (t) => {
  const p = page(t, [kept()]);
  p.render();
  assert.deepEqual(p.buttons(p.dockBox), ["Allow", "Replace", "Decline"]);
  p.dockBox.querySelector("input").value = "github_pat_new";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Replace").onclick();
  assert.deepEqual([p.calls[0].path, p.calls[0].body], [ROUTE, { replace: true, held: "r1", value: "github_pat_new" }]);
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p.calls[1].ok({ notices: [] });
  await settle();
  p.render();
  assert.deepEqual(p.words(p.dockBox), ["github-readonly replaced in your Vault"], "the server's words, naming it");
});

test("Enter in the field presses its card's main answer alone: Save or a leading Replace, never Replace beside Allow (FIN-1144)", (t) => {
  const enter = (p) => {
    const input = p.dockBox.querySelector("input");
    input.value = "github_pat_new";
    let pressed = false;
    input.onkeydown({ key: "Enter", preventDefault: () => (pressed = true) });
    return pressed;
  };
  const p = page(t, [kept()]);
  p.render();
  assert.equal(enter(p), false);
  assert.equal(p.calls.length, 0, "beside Allow, Enter replaces nothing");
  p.shell.notices = [replacing()];
  p.render();
  assert.deepEqual(p.buttons(p.dockBox), ["Replace", "Decline"]);
  assert.equal(enter(p), true);
  assert.deepEqual([p.calls[0].path, p.calls[0].body], [ROUTE, { replace: true, held: "r1", value: "github_pat_new" }]);
  const q = page(t, [ask()]);
  q.render();
  assert.equal(enter(q), true);
  assert.deepEqual([q.calls[0].path, q.calls[0].body], [ROUTE, { held: "none", value: "github_pat_new" }], "a new secret's Save, as before");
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

test("a 1 px, too-narrow, or out-of-frame dock-at stays in the band so a chat page cannot hide the card", (t) => {
  // start with no asks so we can set hostile dock-at values before the first ask draws
  const p = page(t, []);
  const cases = [
    ["1 px sliver at the right edge", { left: 699, width: 1, bottom: 0 }],
    ["narrower than minimum width", { left: 70, width: 279, bottom: 120 }],
    ["runs past the frame's right edge", { left: 500, width: 300, bottom: 120 }],
    ["negative left", { left: -1, width: 300, bottom: 120 }],
    ["bottom past the frame's top", { left: 70, width: 560, bottom: 792 }],
  ];
  for (const [label, at] of cases) {
    p.shell.notices = [ask()];
    p.shell.open = { frame: p.frames.chat, at, agents: [AGENT] };
    p.render();
    assert.equal(p.band.children.length, 1, `${label}: stays in the band`);
    assert.equal(p.dockBox.hidden, true, `${label}: dock stays hidden`);
    assert.ok(!p.told.some(([, h]) => h > 0), `${label}: chat never asked to reserve room`);
  }
  // an already-docked card with a revealed secret sent a 1 px dock-at falls back to the band, re-masked
  p.shell.open = { frame: p.frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] };
  p.render();
  assert.equal(p.dockBox.hidden, false);
  p.dockBox.querySelector("input").value = "github_pat_keep";
  walk(p.dockBox).find((n) => n.className === "ask-eye").onclick();
  assert.equal(p.dockBox.querySelector("input").type, "text");
  p.shell.open = { frame: p.frames.chat, at: { left: 699, width: 1, bottom: 0 }, agents: [AGENT] };
  p.render();
  assert.equal(p.dockBox.hidden, true, "clipped dock cleared immediately");
  assert.equal(p.band.children.length, 1, "card moved to the band");
  assert.equal(p.band.querySelector("input").type, "password", "revealed secret re-masked in band");
  assert.equal(p.band.querySelector("input").value, "github_pat_keep");
  assert.deepEqual(p.told.at(-1), ["chat", 0], "chat's room closed");
});

test("a room shorter than the card stays in the band, and resizing moves it between band and dock", (t) => {
  const p = page(t, []);
  // frame 280 tall, composer bottom 120, gap 8 -> 152 px available < 180 px card
  p.frames.chat.rect = { left: 300, top: 0, right: 1000, bottom: 280, width: 700, height: 280 };
  p.shell.notices = [ask()];
  p.shell.open = { frame: p.frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] };
  p.render();
  assert.equal(p.band.children.length, 1, "too short: stays in the band");
  assert.equal(p.dockBox.hidden, true);
  assert.ok(!p.told.some(([, h]) => h > 0), "no room reserved when it never fit");
  // exact fit boundary: 120 + 8 + 180 = 308 (307 still in band, 308 docks)
  p.frames.chat.rect = { left: 300, top: 0, right: 1000, bottom: 307, width: 700, height: 307 };
  p.ui.placeDock();
  assert.equal(p.band.children.length, 1, "1 px short still stays in band");
  assert.equal(p.dockBox.hidden, true);
  p.frames.chat.rect = { left: 300, top: 0, right: 1000, bottom: 308, width: 700, height: 308 };
  p.ui.placeDock();
  assert.equal(p.band.children.length, 0, "grew to fit: moved out of band");
  assert.equal(p.dockBox.hidden, false, "and into the dock");
  assert.equal(p.dockBox.children[0].dataset.id, ASK);
  assert.deepEqual(p.told.at(-1), ["chat", 188]);
  // shrinking the window again moves the docked card back to the band and closes the room
  p.frames.chat.rect = { left: 300, top: 0, right: 1000, bottom: 280, width: 700, height: 280 };
  p.ui.placeDock();
  assert.equal(p.band.children.length, 1, "shrunk too short: back in band");
  assert.equal(p.dockBox.hidden, true);
  assert.deepEqual(p.told.at(-1), ["chat", 0], "room closed");
});

test("only the pressed action shows busy: Decline spins Decline, not Save to Vault", (t) => {
  const p = page(t, [ask()]);
  const btn = (label) => walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === label);
  btn("Decline").onclick();
  assert.equal(btn("Decline").classList.contains("busy"), true, "Decline shows busy");
  assert.equal(btn("Save to Vault").classList.contains("busy"), false, "Save to Vault does not spin");
  assert.equal(btn("Decline").disabled, true);
  assert.equal(btn("Save to Vault").disabled, true);
  // fresh page: Save to Vault spins only Save to Vault
  const p2 = page(t, [ask()]);
  const btn2 = (label) => walk(p2.dockBox).find((n) => n.tag === "button" && n.textContent === label);
  p2.dockBox.querySelector("input").value = "github_pat_x";
  btn2("Save to Vault").onclick();
  assert.equal(btn2("Save to Vault").classList.contains("busy"), true, "Save to Vault shows busy");
  assert.equal(btn2("Decline").classList.contains("busy"), false, "Decline does not spin");
});

test("a 1-frame stale dock-at during Save still shows the confirmation once the chat's room settles", async (t) => {
  const ASK2 = "vault_ask:eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee";
  const ask2 = ask({ id: ASK2, title: "dome asks for linear-key" });
  const p = page(t, [ask(), ask2]);
  p.dockBox.querySelector("input").value = "github_pat_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  // frame narrows before the chat's fresh dock-at arrives: stale left+width > frameWidth
  p.shell.open = { frame: p.frames.chat, at: { left: 260, width: 760, bottom: 120 }, agents: [AGENT] };
  p.render();
  assert.equal(p.dockBox.hidden, true, "never stays clipped during the resize gap");
  // POST and notice read finish while the stale dock-at is still in place
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p.calls[1].ok({ notices: [ask2] });
  await settle();
  p.render();
  assert.equal(p.dockBox.hidden, true, "still hidden until the room fits");
  // 10 ms later, the chat's fresh dock-at arrives: confirmation shows, ask2 waits in band
  p.c.tick(10);
  p.shell.open = { frame: p.frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] };
  p.ui.placeDock();
  assert.equal(p.dockBox.hidden, false);
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"], "confirmation recovered");
  assert.deepEqual(p.band.children.map((r) => r.dataset.id), [ASK2], "second ask waits in band");
  p.c.tick(2_600);
  p.c.tick(200);
  assert.equal(p.band.children.length, 0);
  assert.equal(p.dockBox.children[0].dataset.id, ASK2, "second ask rises once confirmation ends");
});

test("a deferred Save confirmation clears if the user leaves the chat or waits past DONE_MS", async (t) => {
  // leaving the chat clears it
  const p1 = page(t, [ask()]);
  p1.dockBox.querySelector("input").value = "github_pat_x";
  walk(p1.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  p1.shell.open = { frame: p1.frames.chat, at: { left: 260, width: 760, bottom: 120 }, agents: [AGENT] };
  p1.render();
  p1.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p1.calls[1].ok({ notices: [] });
  await settle();
  p1.shell.open = null;
  p1.render();
  p1.shell.open = { frame: p1.frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] };
  p1.render();
  assert.equal(p1.dockBox.hidden, true, "no stale confirmation after leaving the chat");
  // waiting past DONE_MS while narrow expires it
  const p2 = page(t, [ask()]);
  p2.dockBox.querySelector("input").value = "github_pat_x";
  walk(p2.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  p2.shell.open = { frame: p2.frames.chat, at: { left: 260, width: 760, bottom: 120 }, agents: [AGENT] };
  p2.render();
  p2.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  p2.calls[1].ok({ notices: [] });
  await settle();
  p2.c.tick(2_700);
  p2.shell.open = { frame: p2.frames.chat, at: { left: 70, width: 560, bottom: 120 }, agents: [AGENT] };
  p2.ui.placeDock();
  assert.equal(p2.dockBox.hidden, true, "no stale confirmation after DONE_MS elapsed");
});

test("a slow notice refresh (> DONE_MS) on a continuously fitting dock still shows the Save confirmation", async (t) => {
  const p = page(t, [ask()]);
  p.dockBox.querySelector("input").value = "github_pat_x";
  walk(p.dockBox).find((n) => n.tag === "button" && n.textContent === "Save to Vault").onclick();
  p.calls[0].ok({ id: "ae7a341ef9e1e6f9a645070bb874f1ae", state: "saved" });
  await settle();
  // notice refresh takes longer than DONE_MS without any resize
  p.c.tick(3_000);
  p.calls[1].ok({ notices: [] });
  await settle();
  p.render();
  assert.equal(p.dockBox.hidden, false);
  assert.deepEqual(p.words(p.dockBox), ["github-readonly saved to your Vault"], "slow refresh still confirms");
  p.c.tick(2_600);
  assert.ok(p.dockBox.children[0].classList.contains("leaving"));
  p.c.tick(200);
  assert.equal(p.dockBox.hidden, true);
  assert.deepEqual(p.told.at(-1), ["chat", 0]);
});

test("the inbox's Save to Vault focuses that ask's own field, docked over its chat or in the band", (t) => {
  // its agent's chat open: the ask is docked over it, the band empty
  const p = page(t, [ask()]);
  p.render();
  globalThis.document.activeElement = null;
  assert.equal(p.ui.focusNotice(ASK), true, "found where it is drawn");
  const docked = p.dockBox.querySelector("input");
  assert.ok(docked, "the docked card has its field");
  assert.equal(globalThis.document.activeElement, docked, "the docked card's masked field has the focus");
  // that chat closed: the same ask in the band, its field there
  p.shell.open = null;
  p.render();
  assert.equal(p.dockBox.hidden, true);
  globalThis.document.activeElement = null;
  assert.equal(p.ui.focusNotice(ASK), true);
  const row = p.band.children.find((r) => r.dataset.id === ASK);
  assert.equal(globalThis.document.activeElement, row.querySelector("input"), "the band row's masked field has the focus");
  assert.ok(walk(row).includes(globalThis.document.activeElement), "inside that row, not elsewhere");
  // one drawn nowhere is not found, and takes no focus
  globalThis.document.activeElement = null;
  assert.equal(p.ui.focusNotice("vault_ask:00000000000000000000000000000000"), false);
  assert.equal(globalThis.document.activeElement, null);
});
