// cell/shell/threads.js against a world of its own: two agents of one
// person, the chat the first asks from and their pair chat, each row's
// listed records published only when the test says, as the list coalesces
// them (docs/api.md, Listed records: each poster's newest record, sent at
// most once in 3 s), and the public API's newest records read from it.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test, mock } from "node:test";
import assert from "node:assert/strict";
import { createThreads, pairLabel } from "../shell/threads.js";

const ANN = { identity: "npub1ann", fragment: "ann--abcd" };
const BOB = { identity: "npub1bob", fragment: "bob--efgh" };
const ASKING = "ann-chat--wxyz";
const PAIR = "ann-bob--k2m3";
const CHANNEL_PAGE = 1000;

// `cut`: the records a page holds at most, as a page cut at its bytes
// (docs/api.md) holds fewer than asked; `legacy`: pages as an older
// release answers them, with no `more`.
function world({ cut = Infinity, legacy = false } = {}) {
  const records = new Map();
  const rows = new Map([
    [ASKING, { name: ASKING, role: "owner", kind: "chat", agents: [ANN.identity] }],
    [PAIR, { name: PAIR, role: "owner", kind: "chat", agents: [ANN.identity, BOB.identity] }],
  ]);
  let now = 1_000;
  const post = (name, channel, principal, body) => {
    const key = `${name}/${channel}`;
    const list = records.get(key) ?? [];
    records.set(key, list);
    const r = { seq: list.length + 1, at: (now += 1_000), principal, body };
    list.push(r);
    return r;
  };
  // A row as the list sends it now: each member's newest `work` record,
  // and when its newest message was said.
  const publish = (name) => {
    const work = records.get(`${name}/work`) ?? [];
    const newest = new Map(work.map((r) => [r.principal, r]));
    const said = records.get(`${name}/chat`) ?? [];
    Object.assign(rows.get(name), {
      listed: [...newest.values()].reverse().map((r) => ({ channel: "work", principal: r.principal, kind: r.body.kind, at: r.at })),
      previewAt: said.at(-1)?.at,
    });
  };
  // a page, as the platform answers it: ascending; backwards, its `next`
  // the first seq, forwards its last; `more` whether records remain past
  // it; at most `CHANNEL_PAGE` (crates/proto, 1000 in every release; an
  // older release's pages, with no `more`, were never cut at their bytes).
  // `read` counts the pages asked for and the records they hold.
  const read = { pages: 0, records: 0 };
  // `hooks.read(path)`: called as each page is asked for, before it is
  // read; the page waits for what it returns, and fails if it throws
  const hooks = {};
  const api = async (method, path) => {
    const m = path.match(/^\/api\/f\/([^/]+)\/channels\/([a-z]+)\?(before|after)=(\d+)&limit=(\d+)$/);
    assert.ok(method === "GET" && m, `${method} ${path}`);
    await hooks.read?.(path);
    const [cursor, limit] = [Number(m[4]), Math.min(Number(m[5]), CHANNEL_PAGE, cut)];
    const all = records.get(`${m[1]}/${m[2]}`) ?? [];
    const past = m[3] === "before" ? all.filter((r) => r.seq < cursor) : all.filter((r) => r.seq > cursor);
    const page = m[3] === "before" ? past.slice(-limit) : past.slice(0, limit);
    read.pages += 1;
    read.records += page.length;
    const next = m[3] === "before" ? page[0]?.seq ?? cursor : page.at(-1)?.seq ?? cursor;
    return { records: page, next, ...(legacy ? {} : { more: past.length > page.length }) };
  };
  const el = (tag, cls = "", text = "") => ({ tag, className: cls, textContent: text, dataset: {}, children: [], append(...c) { this.children.push(...c); } });
  const strip = el("div");
  const threads = createThreads({
    $: (id) => (assert.equal(id, "threads"), strip),
    el,
    patch: (box, lines) => { box.children = lines; },
    api,
    seg: (s) => s,
    avatar: () => el("span"),
    data: {
      byName: (name) => rows.get(name),
      own: (f) => f.role === "owner",
      chats: () => [...rows.values()],
      titleOf: (name) => name,
      labelOf: (name) => name.replace(/--[a-km-np-z2-9]{4}$/, ""),
      agentFace: () => ({}),
      ownAgents: () => [ANN, BOB],
      current: () => ASKING,
      page: () => null,
    },
    navigation: { openChat() {}, leaveSidebar() {} },
    rendered: () => { shown.states = drawn(); },
  });
  // what the shell drew last as a refresh asked it to (`rendered`)
  const shown = { states: null };
  // The asking chat's lines as drawn now (the chat list drawn again draws
  // them), as their states; and once read again.
  const drawn = () => {
    threads.render();
    return strip.hidden ? [] : strip.children.map((line) => line.dataset.state);
  };
  const lines = async () => {
    await threads.refresh();
    return drawn();
  };
  // The first agent asks the second in their pair chat; the second's turn
  // of it; the first's answer turn in the asking chat.
  const ask = (text) => post(PAIR, "chat", ANN.identity, { text, to: [BOB.identity], return_to: ASKING });
  const work = (name, who, kind, turn, more = {}) => post(name, "work", who.identity, { kind, turn, ...more });
  const answer = (turn) => {
    const a = post(ANN.fragment, "tasks", ANN.identity, { kind: "answer", turn, text: "found it" });
    work(ASKING, ANN, "turn.start", `answer-${turn}`, { cause: { fragment: ANN.fragment, channel: "tasks", seq: a.seq } });
    work(ASKING, ANN, "turn.end", `answer-${turn}`, { outcome: "idle" });
  };
  return { publish, lines, drawn, shown, hooks, ask, work, answer, post, read, records, rows, threads, strip };
}

test("the pair chat's label is the CLI's (cli/src/ask.rs pair_label)", () => {
  assert.equal(pairLabel("bob", "ann"), "ann-bob");
  assert.equal(pairLabel("a".repeat(30), "b".repeat(30)), `${"a".repeat(19)}-${"b".repeat(19)}`);
});

// Alex's first case (#779): the question read before its turn started,
// and the row's next send already past the start.
for (const [kind, state] of [["turn.step", "working"], ["turn.prompt", "you"]]) {
  test(`a turn that started unseen, its row already at ${kind}, says ${state}`, async () => {
    mock.timers.enable({ apis: ["setTimeout"] });
    try {
      const w = world();
      const q = w.ask("look it up");
      w.publish(PAIR);
      w.publish(ASKING);
      assert.deepEqual(await w.lines(), ["asked"]);
      w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
      w.work(PAIR, BOB, kind, "t1");
      w.publish(PAIR);
      assert.deepEqual(await w.lines(), [state]);
    } finally {
      mock.timers.reset();
    }
  });
}

// Alex's second case (#779): two asks returning to one chat, the asking
// chat's row sent with both answers in before the pair's row says the
// second ended.
test("an answer that came before its thread's end was read still takes its line away", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world();
    const q1 = w.ask("first");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q1.seq } });
    w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
    const q2 = w.ask("second");
    w.work(PAIR, BOB, "turn.start", "t2", { cause: { channel: "chat", seq: q2.seq } });
    w.publish(PAIR);
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), ["done", "working"]);
    w.answer("t1");
    w.work(PAIR, BOB, "turn.end", "t2", { outcome: "idle" });
    w.answer("t2");
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), ["working"], "the first's answer is in; the pair's row has not said the second ended");
    w.publish(PAIR);
    assert.deepEqual(await w.lines(), [], "the second's end read, its answer is found");
    assert.deepEqual(await w.lines(), [], "and stays found");
  } finally {
    mock.timers.reset();
  }
});

// The shell drawn again by another read (a computer's answer, the list)
// while a fresh read's answers are looked for: a thread that ended and was
// answered before the page came is never drawn meanwhile, so its line never
// takes the chat's room for a moment and gives it back (#1901's phone check:
// the chat's page fitted to the room left, its composer 148 px up).
test("a pair chat read afresh is drawn only once its threads' answers are looked for", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world();
    const q = w.ask("what is the time");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
    w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
    w.answer("t1");
    w.publish(PAIR);
    w.publish(ASKING);
    let open;
    const held = new Promise((resolve) => { open = resolve; });
    let reached = false;
    w.hooks.read = (path) => { if (path.includes("/channels/tasks?")) { reached = true; return held; } };
    const refreshing = w.threads.refresh();
    for (let i = 0; i < 100 && !reached; i++) await new Promise((resolve) => setImmediate(resolve));
    assert.ok(reached, "its answer is being looked for");
    w.threads.render();
    assert.deepEqual([w.strip.hidden, w.strip.children.length], [true, 0], "nothing drawn while its answer is looked for");
    open();
    await refreshing;
    w.threads.render();
    assert.deepEqual([w.strip.hidden, w.strip.children.length], [true, 0], "its answer found: never drawn");
  } finally {
    mock.timers.reset();
  }
});

// One not answered yet is drawn once its answer is looked for, and stays.
test("as a page loads, a thread not answered yet is drawn once its answer is looked for", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world();
    const q = w.ask("still out");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
    w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
    w.publish(PAIR);
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), ["done"]);
    assert.deepEqual(w.drawn(), ["done"]);
  } finally {
    mock.timers.reset();
  }
});

// Codex's check of the above: a refresh asked for while another runs, the
// earlier one's answers slow to come. One runs at a time (#1914): the later
// runs once the earlier is done, and keeps what it read (the second thread
// ended and answered); the earlier keeps nothing older over it.
test("a refresh asked for while another runs keeps nothing older over what it read", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world();
    const q1 = w.ask("first");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q1.seq } });
    w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
    w.answer("t1");
    const q2 = w.ask("second");
    w.work(PAIR, BOB, "turn.start", "t2", { cause: { channel: "chat", seq: q2.seq } });
    w.publish(PAIR);
    w.publish(ASKING);
    let open;
    let gate = new Promise((resolve) => { open = resolve; });
    let reached = false;
    w.hooks.read = (path) => { if (gate && path.includes("/channels/tasks?")) { reached = true; return gate; } };
    const earlier = w.threads.refresh();
    for (let i = 0; i < 100 && !reached; i++) await new Promise((resolve) => setImmediate(resolve));
    assert.ok(reached, "the earlier refresh looks for its answers");
    gate = null;
    w.work(PAIR, BOB, "turn.end", "t2", { outcome: "idle" });
    w.answer("t2");
    w.publish(PAIR);
    w.publish(ASKING);
    const later = w.lines();
    open();
    await earlier;
    assert.deepEqual(await later, [], "the later refresh: both answered");
    w.threads.render();
    assert.deepEqual([w.strip.hidden, w.strip.children.length], [true, 0], "the earlier one, done first: still none");
  } finally {
    mock.timers.reset();
  }
});

// Codex's review of #1914: refreshes that overlap. Ann asked twice; the
// first's answer came, the second runs. A refresh whose look for the
// first's answer is held, and one asked for meanwhile, are drawn as the
// later one read: neither keeps, nor draws, what the other read past.
const overlapping = () => {
  const w = world();
  const q1 = w.ask("first");
  w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q1.seq } });
  w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
  w.answer("t1");
  w.publish(PAIR);
  w.publish(ASKING);
  let release;
  const held = new Promise((r) => { release = r; });
  let holding = true;
  w.hooks.read = (path) => { if (path.startsWith(`/api/f/${ASKING}/channels/work?`) && holding) { holding = false; return held; } };
  const older = w.lines();
  const second = () => {
    const q2 = w.ask("second");
    w.work(PAIR, BOB, "turn.start", "t2", { cause: { channel: "chat", seq: q2.seq } });
    w.work(PAIR, BOB, "turn.step", "t2");
  };
  return { w, older, release, second };
};
const settle = () => new Promise((r) => setImmediate(r));

test("refreshes that overlap: the later one's failed read leaves the running thread drawn", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const { w, older, release, second } = overlapping();
    second();
    w.publish(PAIR);
    await settle();
    w.post(PAIR, "chat", BOB.identity, { text: "on it", turn: "t2" });
    w.publish(PAIR);
    const prior = w.hooks.read;
    w.hooks.read = (path) => { if (path.startsWith(`/api/f/${PAIR}/`)) throw new Error("offline"); return prior(path); };
    const newer = w.lines();
    await settle();
    release();
    await older;
    await newer;
    assert.deepEqual(w.shown.states, ["working"], "drawn last: nothing, its Stop gone");
  } finally {
    mock.timers.reset();
  }
});

test("refreshes that overlap: a pair chat no longer a pair stays gone", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const { w, older, release, second } = overlapping();
    second();
    w.publish(PAIR);
    await settle();
    w.rows.get(PAIR).agents = [ANN.identity];
    const newer = w.lines();
    await settle();
    release();
    await older;
    await newer;
    assert.deepEqual(w.drawn(), [], "the older refresh put its threads back");
    assert.deepEqual(w.shown.states, []);
  } finally {
    mock.timers.reset();
  }
});

// Codex's review of #1914: one asking chat's answers failing to be
// read draws nothing until every other's have been: a thread answered in
// the chat open is not drawn because another chat's read failed first.
test("one asking chat's failed read doesn't draw another's answered thread", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world();
    const OTHER = "ann-other--abcd";
    w.rows.set(OTHER, { name: OTHER, role: "owner", kind: "chat", agents: [ANN.identity] });
    const q1 = w.ask("answered here");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q1.seq } });
    w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
    w.answer("t1");
    const q2 = w.post(PAIR, "chat", ANN.identity, { text: "asked elsewhere", to: [BOB.identity], return_to: OTHER });
    w.work(PAIR, BOB, "turn.start", "t2", { cause: { channel: "chat", seq: q2.seq } });
    w.work(PAIR, BOB, "turn.end", "t2", { outcome: "idle" });
    w.publish(PAIR);
    w.publish(ASKING);
    w.publish(OTHER);
    let release;
    const held = new Promise((r) => { release = r; });
    w.hooks.read = (path) => {
      if (path.startsWith(`/api/f/${ASKING}/channels/work?`)) return held;
      if (path.startsWith(`/api/f/${OTHER}/channels/work?`)) throw new Error("offline");
    };
    const lines = w.lines();
    await new Promise((r) => setImmediate(r));
    release();
    assert.deepEqual(await lines, [], "drawn before its answer was read");
  } finally {
    mock.timers.reset();
  }
});

// Alex's review of #1070: a page cut at its bytes holds fewer records than
// asked. An ask behind 80 large replies is still among the pair chat's
// newest 100, read page after page, and its line says working; an answer
// behind many of its asker's `tasks` records is still found.
test("an ask behind large replies, read in pages cut at their bytes, still shows working", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world({ cut: 7 });
    const q = w.ask("look it up");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
    for (let i = 0; i < 80; i++) w.post(PAIR, "chat", BOB.identity, { text: `part ${i}`, turn: "t1" });
    w.work(PAIR, BOB, "turn.step", "t1");
    w.publish(PAIR);
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), ["working"]);
  } finally {
    mock.timers.reset();
  }
});

test("an answer behind many tasks records, read in pages cut at their bytes, still takes its line away", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world({ cut: 5 });
    const q = w.ask("first");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
    w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
    w.answer("t1");
    for (let i = 0; i < 40; i++) w.post(ANN.fragment, "tasks", ANN.identity, { kind: "routine", turn: `r${i}` });
    w.publish(PAIR);
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), []);
  } finally {
    mock.timers.reset();
  }
});

// An older release's pages (no `more`): a full page reads on, a short one
// is the last.
test("pages with no more, as an older release answers, read on while full", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world({ legacy: true });
    const q = w.ask("look it up");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
    w.publish(PAIR);
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), ["working"]);
  } finally {
    mock.timers.reset();
  }
});

// Untangle M4 (FIN-453): a push reads the records new since the last read,
// not each channel's newest hundreds again. A delegation behind a long
// history, its turn's steps pushed one at a time: each push's state is
// shown, and each reads its pair chat's new records alone; so too with
// pages cut at their bytes, and an older release's pages.
for (const [how, options] of [["", {}], [", pages cut at their bytes", { cut: 3 }], [", pages with no more", { legacy: true }]]) {
  test(`each push reads only the records new since the last, and shows what it changed${how}`, async () => {
    mock.timers.enable({ apis: ["setTimeout"] });
    try {
      const w = world(options);
      for (let i = 0; i < 150; i++) w.post(PAIR, "chat", BOB.identity, { text: `old ${i}` });
      for (let i = 0; i < 450; i++) w.work(PAIR, BOB, "turn.step", `old-${i >> 4}`);
      const q = w.ask("look it up");
      w.publish(PAIR);
      w.publish(ASKING);
      assert.deepEqual(await w.lines(), ["asked"]);
      const first = { ...w.read };
      const states = [];
      const pushes = [["turn.start", "working"], ["turn.prompt", "you"], ["turn.step", "working"], ["turn.prompt", "you"], ["turn.end", "done"]];
      for (const [kind, state] of pushes) {
        w.work(PAIR, BOB, kind, "t1", kind === "turn.start" ? { cause: { channel: "chat", seq: q.seq } } : kind === "turn.end" ? { outcome: "idle" } : {});
        w.post(PAIR, "chat", BOB.identity, { text: `about ${kind}`, turn: "t1" });
        w.publish(PAIR);
        states.push((await w.lines())[0]);
      }
      assert.deepEqual(states, pushes.map(([, state]) => state), "each push's change is shown");
      w.answer("t1");
      w.publish(ASKING);
      assert.deepEqual(await w.lines(), [], "its answer, come, takes its line away");
      const pushed = { pages: w.read.pages - first.pages, records: w.read.records - first.records };
      if (!how) console.log(`threads: first read ${first.records} records in ${first.pages} pages; ${pushes.length} pushes then ${pushed.records} records in ${pushed.pages} pages`);
      // and the asking chat's few work and tasks records, once its thread ended
      assert.ok(pushed.records <= pushes.length * 4 + 3, `${pushed.records} records read for ${pushes.length} pushes`);
    } finally {
      mock.timers.reset();
    }
  });
}

// A held channel's newest record not there as it was: its name's fragment
// was made again (docs/api.md), its records new. They are read whole, and
// what the old one said is gone.
test("a pair chat made again under its name is read whole, its old threads gone", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world();
    const q = w.ask("old question");
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
    w.work(PAIR, BOB, "turn.step", "t1");
    w.publish(PAIR);
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), ["working"]);
    w.records.delete(`${PAIR}/chat`);
    w.records.delete(`${PAIR}/work`);
    w.post(PAIR, "chat", BOB.identity, { text: "hello" });
    w.post(PAIR, "chat", BOB.identity, { text: "again" });
    w.ask("new question");
    w.publish(PAIR);
    assert.deepEqual(await w.lines(), ["asked"]);
  } finally {
    mock.timers.reset();
  }
});

// More records past the newest held than a read keeps: the newest are read
// back from the end, as a first read does.
test("a burst past what a read keeps is read back from the newest", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const w = world();
    const q = w.ask("look it up");
    w.publish(PAIR);
    w.publish(ASKING);
    assert.deepEqual(await w.lines(), ["asked"]);
    w.work(PAIR, BOB, "turn.start", "t1", { cause: { channel: "chat", seq: q.seq } });
    for (let i = 0; i < 500; i++) w.work(PAIR, BOB, "turn.step", "t1");
    w.work(PAIR, BOB, "turn.prompt", "t1");
    w.publish(PAIR);
    assert.deepEqual(await w.lines(), ["asked"], "its turn's start is past the newest 400");
    w.work(PAIR, BOB, "turn.end", "t1", { outcome: "idle" });
    w.publish(PAIR);
    assert.deepEqual(await w.lines(), ["asked"], "as a whole read says");
  } finally {
    mock.timers.reset();
  }
});

// Alex's review of #1133: a hundred records past the newest held, read
// forward in one page an older release answers (no `more`) or in pages cut
// at their bytes, the held one among them first: the new question shows.
for (const [how, options] of [["pages with no more", { legacy: true }], ["pages cut at their bytes", { cut: 7 }]]) {
  test(`a hundred records come since the last read, in ${how}, and the newest shows`, async () => {
    mock.timers.enable({ apis: ["setTimeout"] });
    try {
      const w = world(options);
      w.post(PAIR, "chat", BOB.identity, { text: "hello" });
      w.publish(PAIR);
      w.publish(ASKING);
      assert.deepEqual(await w.lines(), []);
      for (let i = 0; i < 99; i++) w.post(PAIR, "chat", BOB.identity, { text: `reply ${i}` });
      w.ask("look it up");
      w.publish(PAIR);
      assert.deepEqual(await w.lines(), ["asked"]);
    } finally {
      mock.timers.reset();
    }
  });
}
