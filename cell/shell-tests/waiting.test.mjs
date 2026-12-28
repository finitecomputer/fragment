// cell/shell/waiting.js and its rows in the inbox (notifications.js): what
// waits on the person, from their list's rows, read as fragment_proto::
// waiting reads it; its record read once for what it offers; an answer
// posted as the questions convention names it, the wait hidden once taken
// and back with the error when refused; and the inbox drawing every wait
// the same way, counted in its badge. Run by `cargo xtask check`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { waitsOn, isPlace, offered, answerOf, createWaiting, untilDelay, DISMISSED } from "../shell/waiting.js";
import { createNotifications } from "../shell/notifications.js";

const ME = "id:bob";
const row = (kind, fields, extra = {}) => ({ channel: "asks", principal: "id:alice", kind, fields, at: 10, seq: 7, read: "viewer", ...extra });
const list = (...listed) => [{ name: "trip", listed }];

test("a wait on the person is one of `waiting`, asking them, titled, numbered and not past its time", () => {
  const ok = row("waiting", { asks: ME, title: "Buy tickets", text: "alice asked you.", until: "100" });
  assert.deepEqual(waitsOn(list(ok), ME, 50), [{ key: "trip\nasks\n7", name: "trip", channel: "asks", seq: 7, from: "id:alice", title: "Buy tickets", text: "alice asked you.", until: 100, at: 10 }]);
  assert.equal(waitsOn(list(ok), ME, 100).length, 0, "its time passed");
  assert.equal(waitsOn(list(ok), "id:carol", 50).length, 0, "it asks someone else");
  assert.equal(waitsOn(list(ok), null, 50).length, 0, "no one signed in");
  for (const bad of [
    row("turn.asked", { asks: ME, title: "x" }),
    row("waiting.done", { asks: ME, title: "x" }),
    row("waiting", { asks: ME }),
    row("waiting", { asks: ME, title: "  " }),
    row("waiting", { asks: ME, title: "x" }, { seq: undefined }),
    row("waiting", { asks: ME, title: "x" }, { seq: 0 }),
  ]) assert.equal(waitsOn(list(bad), ME, 0).length, 0, JSON.stringify(bad));
  assert.equal(waitsOn(list(row("waiting", { asks: ME, title: "x", until: "soon" })), ME, 1e15)[0].until, null, "an until that is no time is none");
  const newer = row("waiting", { asks: ME, title: "newer" }, { at: 20, seq: 9, channel: "other" });
  assert.deepEqual(waitsOn(list(ok, newer), ME, 0).map((w) => w.title), ["newer", "Buy tickets"], "the newest first");
});

test("a record offers its first actions with labels cut, never Dismiss's kind or another site", () => {
  const body = { open: "//elsewhere.example", ref: "5", actions: [{ label: "Done", op: "done" }, { label: "x", op: "not a kind" }, { label: "No", op: DISMISSED }, { label: "L".repeat(40), op: "a" }, { label: "b", op: "b" }, { label: "c", op: "c" }] };
  const o = offered(body);
  assert.deepEqual(o.actions.map((a) => a.op), ["done", "a", "b"]);
  assert.equal(o.actions[1].label.length, 32);
  assert.deepEqual([o.open, o.ref], ["/", "5"]);
  assert.equal(offered({ open: "/trip#day-2" }).open, "/trip#day-2");
  assert.deepEqual(offered(null), { open: "/", actions: [], ref: null });
  for (const p of ["/", "/trip", "/#n", "/a?b=c"]) assert.ok(isPlace(p), p);
  for (const p of ["", "trip", "//x", "/\\x", "https://x", "javascript:alert(1)", "/a\nb", `/${"a".repeat(512)}`, 5]) assert.ok(!isPlace(p), String(p));
});

test("an answer is the questions convention's, its ref carried back", () => {
  const w = { channel: "asks", seq: 7 };
  assert.deepEqual(answerOf(w, "done", "5"), { kind: "done", answers: { channel: "asks", seq: 7 }, ref: "5" });
  assert.deepEqual(answerOf(w, DISMISSED, null), { kind: "dismissed", answers: { channel: "asks", seq: 7 } });
});

test("the inbox draws again as a wait's time passes, its timer never past what a browser waits", () => {
  assert.equal(untilDelay(5_000, 1_000), 4_000);
  assert.equal(untilDelay(1_200, 1_000), 1_000, "a second at least");
  assert.equal(untilDelay(30 * 86_400_000, 0), 2 ** 31 - 1, "30 days: woken early, then waits again");
});

function harness({ refuse = false, failReads = 0 } = {}) {
  let rows = list(row("waiting", { asks: ME, title: "Buy tickets", text: "alice asked you." }));
  const calls = [];
  const opened = [];
  let changes = 0;
  const api = async (method, path, body) => {
    calls.push({ method, path, body });
    if (method === "GET" && failReads-- > 0) throw new Error("offline");
    if (method === "GET") return { records: [{ seq: 7, body: { kind: "waiting", asks: ME, title: "Buy tickets", open: "/#todo-3", actions: [{ label: "Done", op: "done" }], ref: "3" } }] };
    if (refuse) throw Object.assign(new Error("a question is answered only by whom it asks, in their own post"), { status: 403 });
    return { record: { seq: 8 }, replayed: false };
  };
  const waiting = createWaiting({ api, fragments: () => rows, me: () => ME, open: (name, path) => opened.push([name, path]), changed: () => changes++, now: () => 50 });
  return { waiting, calls, opened, setRows: (r) => (rows = r), changes: () => changes };
}

test("a wait's record is read once, then its answer posted and the wait hidden until the list drops it", async () => {
  const h = harness();
  const [w] = h.waiting.list();
  assert.equal(h.waiting.detail(w), null, "being read");
  h.waiting.list();
  await new Promise((r) => setTimeout(r));
  assert.equal(h.calls.filter((c) => c.method === "GET").length, 1, "read once");
  assert.equal(h.calls[0].path, "/api/f/trip/channels/asks?after=6&limit=1");
  assert.deepEqual(h.waiting.detail(w), { open: "/#todo-3", actions: [{ label: "Done", op: "done" }], ref: "3" });
  h.waiting.open(w);
  assert.deepEqual(h.opened, [["trip", "/#todo-3"]]);
  assert.equal(await h.waiting.answer(w, "done"), true);
  assert.deepEqual(h.calls.at(-1), { method: "POST", path: "/api/f/trip/channels/asks", body: { id: "wait:asks:7", body: { kind: "done", answers: { channel: "asks", seq: 7 }, ref: "3" } } });
  assert.equal(h.waiting.list().length, 0, "hidden once its answer is taken");
  h.setRows(list());
  assert.equal(h.waiting.list().length, 0);
  h.setRows(list(row("waiting", { asks: ME, title: "Buy tickets" })));
  assert.equal(h.waiting.list().length, 1, "listed again (asked again): shown again");
});

test("two waits with one seq on two channels are answered as two posts", async () => {
  const h = harness();
  h.setRows(list(row("waiting", { asks: ME, title: "Buy tickets" }), row("waiting", { asks: ME, title: "Sweep" }, { channel: "chores" })));
  const [a, b] = h.waiting.list();
  await new Promise((r) => setTimeout(r));
  await h.waiting.answer(a, "done");
  await h.waiting.answer(b, "done");
  const ids = h.calls.filter((c) => c.method === "POST").map((c) => c.body.id);
  assert.deepEqual(ids, ["wait:asks:7", "wait:chores:7"], "a post id is the poster's across the fragment, so it names the channel");
});

test("an answer refused keeps the wait, with the platform's words", async () => {
  const h = harness({ refuse: true });
  const [w] = h.waiting.list();
  await new Promise((r) => setTimeout(r));
  assert.equal(await h.waiting.answer(w, DISMISSED), false);
  assert.equal(h.waiting.list().length, 1);
  assert.equal(h.waiting.error(w), "a question is answered only by whom it asks, in their own post");
  assert.equal(h.waiting.busy(w), false);
});

// The inbox's rows, in a DOM just big enough for them.
function node(tag, cls = "", text = "") {
  const n = {
    tagName: tag.toUpperCase(), className: cls, textContent: text ?? "", hidden: false, disabled: false, dataset: {}, style: {}, children: [], parentNode: null, listeners: {},
    classList: { add() {}, remove() {}, toggle() {}, contains: (c) => cls.split(" ").includes(c) },
    attrs: {},
    setAttribute(k, v) { n.attrs[k] = String(v); },
    getAttribute: (k) => n.attrs[k] ?? null,
    getBoundingClientRect: () => ({ left: 0, right: 10, top: 0, bottom: 10 }),
    append(...kids) { for (const k of kids) if (k) { k.parentNode = n; n.children.push(k); } },
    replaceChildren(...kids) { n.children = []; n.append(...kids); },
    addEventListener(type, fn) { (n.listeners[type] ??= []).push(fn); },
    contains: (o) => o === n || n.children.some((c) => c.contains(o)),
    closest: () => null,
    focus() {},
    querySelector: () => null,
  };
  return n;
}
const all = (n, pred, out = []) => { if (pred(n)) out.push(n); for (const c of n.children) all(c, pred, out); return out; };
const texts = (n) => all(n, (x) => x.textContent).map((x) => x.textContent);

test("the inbox draws a wait atop its notices, counted in its badge, with its answers and Dismiss", async () => {
  const doc = globalThis.document;
  globalThis.document = { hidden: false, activeElement: null, createElement: (t) => node(t), createElementNS: (_n, t) => node(t), addEventListener() {} };
  try {
    const h = harness();
    const button = node("button"), badge = node("span"), popover = node("div");
    popover.hidden = true;
    const inbox = createNotifications({
      button, badge, popover, el: (t, c, x) => node(t, c || "", x ?? ""), api: async () => ({}),
      notices: () => [{ id: "announce:1", kind: "release", quiet: true, read: false, title: "New release" }],
      changelog: () => null, act: () => {}, openLink: () => false, load: async () => {},
      timers: { setInterval: () => 1, clearInterval() {} }, now: () => 50,
      waits: h.waiting, titleOf: (name) => (name === "trip" ? "Trip list" : name),
    });
    inbox.render();
    assert.equal(badge.textContent, "2", "a wait and an unread notice");
    inbox.toggle();
    await new Promise((r) => setTimeout(r));
    inbox.render();
    const shown = texts(popover);
    assert.deepEqual(shown.filter((t) => ["Waiting for you", "Unread", "Buy tickets", "In Trip list", "Done", "Dismiss", "New release"].includes(t)), ["Waiting for you", "Buy tickets", "In Trip list", "Done", "Dismiss", "Unread", "New release"]);
    const done = all(popover, (x) => x.tagName === "BUTTON" && x.textContent === "Done")[0];
    done.onclick({ stopPropagation() {} });
    await new Promise((r) => setTimeout(r));
    assert.equal(h.calls.at(-1).body.body.kind, "done");
    inbox.render();
    assert.equal(badge.textContent, "1", "answered: the notice alone");
    assert.ok(!texts(popover).includes("Waiting for you"), "and no group with nothing in it");
  } finally {
    globalThis.document = doc;
  }
});

test("a record whose read failed says so with Try again, which reads it again", async () => {
  const doc = globalThis.document;
  globalThis.document = { hidden: false, activeElement: null, createElement: (t) => node(t), createElementNS: (_n, t) => node(t), addEventListener() {} };
  try {
    const h = harness({ failReads: 1 });
    const button = node("button"), badge = node("span"), popover = node("div");
    popover.hidden = true;
    const inbox = createNotifications({
      button, badge, popover, el: (t, c, x) => node(t, c || "", x ?? ""), api: async () => ({}),
      notices: () => [], changelog: () => null, act: () => {}, openLink: () => false, load: async () => {},
      timers: { setInterval: () => 1, clearInterval() {} }, now: () => 50, waits: h.waiting,
    });
    inbox.toggle();
    await new Promise((r) => setTimeout(r));
    inbox.render();
    const shown = texts(popover);
    assert.ok(shown.includes("Couldn’t load its answers.") && shown.includes("Try again") && !shown.includes("Dismiss") && !shown.includes("Done"), shown.join(" | "));
    // no answer before its record is read: one without its `ref` would leave the app's ask open
    assert.equal(await h.waiting.answer(h.waiting.list()[0], DISMISSED), false);
    assert.equal(h.calls.filter((c) => c.method === "POST").length, 0, "nothing posted");
    const again = all(popover, (x) => x.tagName === "BUTTON" && x.textContent === "Try again")[0];
    again.onclick({ stopPropagation() {} });
    await new Promise((r) => setTimeout(r));
    inbox.render();
    const after = texts(popover);
    assert.equal(h.calls.filter((c) => c.method === "GET").length, 2, "read again");
    assert.ok(after.includes("Done") && after.includes("Dismiss") && !after.includes("Try again") && !after.includes("Couldn’t load its answers."), after.join(" | "));
  } finally {
    globalThis.document = doc;
  }
});
