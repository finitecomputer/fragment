// Runs the test Worker (test/app) in the repo's pinned workerd, through its
// miniflare, on a free port. `test.sh` builds it and calls this.
import assert from "node:assert/strict";
import { readFileSync, readdirSync } from "node:fs";
import { createHash } from "node:crypto";
import http from "node:http";
import { after, before, test } from "node:test";
import { fileURLToPath, pathToFileURL } from "node:url";
import path from "node:path";

const here = path.dirname(fileURLToPath(import.meta.url));
const out = process.env.WORKER_OUT ?? path.join(here, "..", "out");
const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));

// the cell's (cell/wrangler.jsonc)
const RUNTIME = { compatibilityDate: "2026-01-01", compatibilityFlags: ["nodejs_compat"] };
/** With it, the runtime tells a request that its client went away. */
const SIGNAL = "enable_request_signal";
const wait = (ms) => new Promise((resolve) => setTimeout(resolve, ms));
const text = (contents) => contents.toString("utf8");

const logged = [];
let mf;
let base;

const built = [
  { type: "ESModule", path: "entry.mjs", contents: text(readFileSync(path.join(here, "entry.mjs"))) },
  ...readdirSync(out).filter((f) => /\.m?js$/.test(f)).map((f) => ({ type: "ESModule", path: f, contents: text(readFileSync(path.join(out, f))) })),
  { type: "CompiledWasm", path: "index_bg.wasm", contents: readFileSync(path.join(out, "index_bg.wasm")) },
];
const upstream = [{ type: "ESModule", path: "upstream.mjs", contents: text(readFileSync(path.join(here, "upstream.mjs"))) }];

/** The test Worker in a workerd of its own; `base` is where it is. */
const started = async (flags, modules = built) => {
  const running = new Miniflare(convertV4MiniflareOptions({
    host: "127.0.0.1",
    port: 0,
    // or miniflare asks Cloudflare what `request.cf` should be
    cf: false,
    handleStructuredLogs: ({ message }) => logged.push(`${message}\n`),
    workers: [
      {
        name: "app",
        modules,
        ...RUNTIME,
        compatibilityFlags: [...RUNTIME.compatibilityFlags, ...flags],
        durableObjects: { ROOM: { className: "Room", useSQLite: true } },
        r2Buckets: ["BUCKET"],
        queueProducers: { ORDERS: "orders" },
        queueConsumers: { orders: { maxBatchSize: 10, maxBatchTimeout: 0.05, maxRetries: 3 } },
        outboundService: "upstream",
      },
      { name: "upstream", modules: upstream, ...RUNTIME },
    ],
  }));
  return { running, at: String(await running.ready).replace(/\/$/, "") };
};

/** Asks a Worker of its own, with these flags and modules, instead. */
const elsewhere = async (flags, modules, ask) => {
  const { running, at } = await started(flags, modules);
  const first = base;
  base = at;
  try {
    await ask();
  } finally {
    base = first;
    await running.dispose();
  }
};

before(async () => {
  const { running, at } = await started([]);
  mf = running;
  base = at;
});

after(async () => {
  await mf?.dispose();
  if (process.env.SHOW_LOG) console.error(logged.join(""));
});

const get = async (url, init) => {
  const resp = await fetch(base + url, init);
  return { status: resp.status, headers: resp.headers, text: await resp.text() };
};
const body = async (url, init) => (await get(url, init)).text;
const json = async (url, init) => {
  const { status, text: said } = await get(url, init);
  assert.equal(status, 200, said);
  return JSON.parse(said);
};
/** Of the instance, once V8 has collected; `gc` false leaves that to V8. */
const stats = (gc = true) => json(`/__stats?gc=${gc}`);
const told = (room) => json(`/room/${room}/told`);
/** Until `look` is true, or 5 s are over. */
const until = async (look) => {
  for (let i = 0; i < 100; i += 1) {
    if (await look()) return;
    await wait(50);
  }
  assert.fail(`still not: ${look}`);
};

test("a request and its answer", async () => {
  const hello = await get("/hello");
  assert.equal(hello.text, "hello from Blood");
  assert.equal(hello.headers.get("content-type"), "text/plain; charset=utf-8");
  assert.deepEqual(await json("/text", { method: "PUT", body: "né ✓", headers: { "content-type": "text/x" } }), { length: 7, text: "né ✓", method: "PUT", kind: "text/x" });
  assert.equal(await body("/twice", { method: "POST", body: "once" }), "once; body has already been read");
  assert.equal((await get("/nowhere")).status, 404);
});

test("a handler's failure is a 500, and is logged", async () => {
  const failed = await get("/fails");
  assert.equal(failed.status, 500);
  assert.equal(failed.text, "INTERNAL SERVER ERROR");
  await until(() => logged.join("").includes("this route fails"));
});

test("fetch out: a body, headers, a status, and one aborted", async () => {
  const out = await get("/out", { method: "POST", body: "quiet" });
  assert.equal(out.status, 201);
  assert.equal(out.text, "QUIET");
  assert.equal(out.headers.get("x-saw"), "POST blood");
  assert.equal(out.headers.get("x-kind"), "text/shout");
  assert.equal(out.headers.get("x-slow"), "gave up");
});

test("streams both ways, neither held whole", async () => {
  assert.equal(await body("/count?lines=4"), "line 0\nline 1\nline 2\nline 3\n");
  const pieces = Array.from({ length: 64 }, (_, i) => new Uint8Array(20_000).fill(i));
  const sent = createHash("sha256");
  const source = new ReadableStream({
    async pull(controller) {
      const piece = pieces.shift();
      if (!piece) return controller.close();
      sent.update(piece);
      controller.enqueue(piece);
    },
  });
  const resp = await fetch(`${base}/echo`, { method: "POST", body: source, duplex: "half" });
  const got = createHash("sha256");
  for await (const piece of resp.body) got.update(piece);
  assert.equal(got.digest("hex"), sent.digest("hex"));
});

/**
 * A request whose client goes away after `then`, or at the answer's first
 * bytes. By a reset: workerd hears of a plain close only once it writes.
 */
const abandoned = (url, then = null) => new Promise((resolve) => {
  const req = http.get(base + url, { agent: false }, (resp) => {
    resp.on("error", () => {});
    if (!then) resp.once("data", leave);
  });
  const leave = () => {
    req.socket.resetAndDestroy();
    resolve();
  };
  req.on("error", () => resolve());
  then?.then(leave, leave);
});

test("a stream nobody reads any more stops its writer", async () => {
  const was = await stats();
  await Promise.all(Array.from({ length: 10 }, () => abandoned("/count?lines=100000&pause=5")));
  await until(async () => (await stats()).live <= was.live);
});

test("SQLite: rows, every kind of value, a refused query", async () => {
  await body("/room/sql/say?line=one");
  await body("/room/sql/say?line=two");
  assert.deepEqual((await told("sql")).lines, ["one", "two"]);
  assert.equal(await body("/room/sql/raw"), "null, int -9007199254740991, float 0.5, text né ✓, blob 0001feff, int 1, int 2, int 3, int 4, int 5");
  const unfit = await get("/room/sql/unfit");
  assert.equal(unfit.status, 500);
  assert.match(logged.join(""), /no such column: nope/);
});

test("a transaction writes all, or nothing", async () => {
  assert.equal(await body("/room/tx/both"), "wrote 2");
  const back = await get("/room/tx/both?fail=1");
  assert.equal(back.status, 409);
  assert.equal(back.text, "rolled back: asked to");
  assert.deepEqual((await told("tx")).lines, ["first of two", "second of two"]);
});

test("the object's keys", async () => {
  assert.equal(await body("/room/kv/kv"), "kept 2 8 true true");
});

test("an alarm rings once", async () => {
  assert.equal(await body("/room/alarm/alarm"), "set true");
  await until(async () => (await told("alarm")).lines.length > 0);
  await wait(150);
  const after = await told("alarm");
  assert.deepEqual(after.lines, ["alarm 0"]);
  assert.equal(after.alarm, false);
});

test("a hibernating socket: text, bytes, its attachment, tags and close", async () => {
  const ws = new WebSocket(`${base.replace("http", "ws")}/room/ears/ws?who=ann`);
  ws.binaryType = "arraybuffer";
  const heard = [];
  ws.onmessage = ({ data }) => heard.push(typeof data === "string" ? data : `${new Uint8Array(data)}`);
  const closed = new Promise((resolve) => {
    ws.onclose = resolve;
  });
  await new Promise((resolve, reject) => {
    ws.onopen = resolve;
    ws.onerror = reject;
  });
  ws.send("hi");
  await until(() => heard.length === 1);
  ws.send(new Uint8Array([1, 2, 3]));
  await until(() => heard.length === 2);
  ws.send("bye");
  const { code, reason } = await closed;
  assert.deepEqual(heard, ["ann: hi (1, ears+ann, 2)", "1,2,3"]);
  assert.deepEqual([code, reason], [4001, "asked"]);
});

test("a socket this side opens", async () => {
  assert.equal(await body("/room/caller/client"), "heard ping, 5 bytes, closed 4002 done");
});

test("R2: put with a digest, a range, a list, an upload in parts, delete", async () => {
  const sha = createHash("sha256").update("the quick brown fox").digest("hex");
  const { refused, ...rest } = await json("/bucket");
  assert.deepEqual(rest, { size: 19, sha, part: "quick", listed: ["a/fox", "a/joined"], missing: true, kind: "text/fox", joined: "only part" });
  assert.match(refused, /SHA-256/);
});

test("a page of a listing, read at once", async () => {
  assert.equal(await body("/pages?n=1000"), String(1000 * (340 * 3 + 5)));
});

test("a queue: sent, sent as a batch, heard, and tried again", async () => {
  await body("/send?room=orders");
  await until(async () => (await told("orders")).lines.length === 3);
  assert.deepEqual((await told("orders")).lines.sort(), ["one.1", "three.1", "two.2"]);
});

test("work that goes on after the answer", async () => {
  assert.equal(await body("/later?room=after&line=afterwards"), "soon");
  await body("/room/after/later");
  await until(async () => (await told("after")).lines.length === 2);
  assert.deepEqual((await told("after")).lines.sort(), ["a task's line", "afterwards"]);
});

test("at once: join_all, select, within, a lock, a channel", async () => {
  const { took_ms: took, ...rest } = await json("/together");
  assert.deepEqual(rest, { all: [60, 20, 40], first: "right", late: true, order: "<11><22><33>", passed: ["item 0", "item 1", "item 2"], tried: true });
  assert.ok(took < 250, `took ${took} ms`);
});

test("a lock kept past its event goes when it is forgotten", async () => {
  const was = await stats();
  assert.equal(await body("/locks?n=200"), "200");
  await until(async () => (await stats()).locks <= was.locks);
});

test("a lock held across a wait keeps an object's calls in turn", async () => {
  const said = await Promise.all(Array.from({ length: 20 }, () => body("/room/turns/slow")));
  assert.deepEqual(said.map(Number).sort((a, b) => a - b), Array.from({ length: 20 }, (_, i) => i));
});

test("JavaScript values, a callback, bindings that are not there", async () => {
  const { missing, wrong, thrown, ...rest } = await json("/values");
  assert.deepEqual(rest, { names: ["b", "a"], called: 7, uuid: 36, random: 16, date: 1234, doubled: 42 });
  assert.equal(missing, "Binding `NOPE` is undefined.");
  assert.equal(wrong, "Binding cannot be cast to the type R2Bucket from DurableObjectNamespace");
  assert.match(thrown, /^TypeError: Cannot read properties of null/);
});

test("methods JavaScript calls by name, at once and waiting", async () => {
  assert.deepEqual(await json("/__calls"), { now: "hello you", later: "later you", refused: "hello nobody" });
});

test("an object's failure is its caller's", async () => {
  assert.equal((await get("/room/fails/fails")).status, 500);
  assert.match(logged.join(""), /this room fails/);
});

test("200 requests that all wait, six times each, nested eight deep", async () => {
  for (let round = 0; round < 3; round += 1) {
    const said = await Promise.all(Array.from({ length: 200 }, (_, id) => body(`/waits?id=${id}`)));
    // turns 0..6 of its own, and turn 0 of each of the eight below
    assert.deepEqual(said, said.map((_, id) => `${id} ${6 * id * 1000 + 15 + 8 * id * 1000}`));
  }
  assert.ok((await stats()).peak >= 100, "they did not overlap");
});

const crowdSum = (id) => `${629 * id + 6}`;
/** `n` requests that all wait, each with branches; what each says. */
const crowd = (n, more = "") => Promise.all(Array.from({ length: n }, (_, id) => body(`/crowded?id=${id}${more}`)));
const crowdSays = (n) => Array.from({ length: n }, (_, id) => crowdSum(id));

test("many that wait share a few stacks, their branches and those that are cancelled too", async () => {
  await body("/hello");
  const was = await stats();
  const here = until(async () => (await stats(false)).live >= was.live + 50);
  const all = crowd(150);
  const gone = Array.from({ length: 50 }, (_, id) => abandoned(`/crowded?id=${id}&ms=400`, here));
  assert.deepEqual(await all, crowdSays(150));
  await Promise.all(gone);
  await until(async () => (await stats(false)).live <= was.live);
  const { stacks, shares, peak, instances } = await stats();
  assert.ok(peak >= 200, `${peak} at once: they did not overlap`);
  // sixteen of them, and what objects before left their states on
  assert.ok(!shares || stacks <= 40, `${stacks} stacks`);
  assert.equal(instances, was.instances);
});

test("those that are dropped where they wait leave the others' stacks be", async () => {
  await body("/hello");
  const was = await stats();
  // each `select` drops a loser, with three branches, among the others' waits
  assert.deepEqual(await crowd(150, "&lose=3"), crowdSays(150));
  const now = await stats();
  assert.deepEqual([now.live, now.instances], [was.live, was.instances]);
  // and here the runtime says that half of the clients went away
  await elsewhere([SIGNAL], built, async () => {
    await body("/hello");
    const { live, instances } = await stats();
    const here = until(async () => (await stats(false)).live >= live + 100);
    const gone = Array.from({ length: 100 }, (_, id) => abandoned(`/crowded?id=${id}&ms=60000`, here));
    for (let i = 0; i < 4; i += 1) assert.deepEqual(await crowd(100), crowdSays(100));
    await Promise.all(gone);
    assert.deepEqual(await crowd(100), crowdSays(100));
    await until(async () => (await stats(false)).live <= live);
    assert.equal((await stats()).instances, instances);
  });
});

test("a trap ends all that share, and the next have an instance of their own", async () => {
  await body("/hello");
  const was = await stats();
  const under = Array.from({ length: 100 }, (_, id) => get(`/crowded?id=${id}&ms=5000`));
  await until(async () => (await stats(false)).live >= was.live + 100);
  assert.equal((await get("/trap")).status, 500);
  assert.deepEqual([...new Set((await Promise.all(under)).map((r) => r.status))], [500]);
  assert.deepEqual(await crowd(100), crowdSays(100));
  assert.equal((await stats()).instances, was.instances + 1);
});

test("objects keep their states on their stacks while many share those", async () => {
  await body("/hello");
  const { instances } = await stats();
  const rooms = Array.from({ length: 40 }, (_, i) => `/room/shared-${i}/held`);
  const under = crowd(150, "&ms=100");
  // made among the others, and heard while they wait
  const first = await Promise.all(rooms.map((room) => body(room)));
  assert.deepEqual(await under, crowdSays(150));
  for (const said of first) assert.match(said, /^one of (\w+), two of \1$/);
  const [again] = await Promise.all([Promise.all(rooms.map((room) => body(`${room}?ms=30`))), crowd(150)]);
  assert.deepEqual(again, first);
  assert.equal((await stats()).instances, instances);
});

test("where the build could not show that they may share, each has a stack", async () => {
  const apart = built.map((m) => (m.path === "index.js" ? { ...m, contents: m.contents.replace('"shares": true', '"shares": false') } : m));
  await elsewhere([], apart, async () => {
    assert.deepEqual(await crowd(150), crowdSays(150));
    const { stacks, shares } = await stats();
    assert.equal(shares, false);
    // each request, and its three branches
    assert.ok(stacks >= 600, `${stacks} stacks`);
  });
});

test("an arena that spans waits, in 50 requests at once", async () => {
  const said = await Promise.all(Array.from({ length: 50 }, (_, n) => body(`/arena?n=${n}`)));
  assert.deepEqual(said, said.map((_, n) => `${n} 50`));
  assert.equal(await body("/arena?n=3&big=2000000"), "3 50");
});

/** Requests whose clients go away while they wait `ms`: all they held comes back. */
const givesBack = async (ms) => {
  // one request first, for what the first makes and keeps
  await body("/hello");
  const was = await stats();
  const cancelled = async (url, n) => {
    const there = until(async () => (await stats(false)).live >= was.live + n);
    await Promise.all([there, ...Array.from({ length: n }, () => abandoned(url, there))]);
    await until(async () => (await stats(false)).live <= was.live);
  };
  await cancelled(`/hang?ms=${ms}`, 50);
  // each holds an arena of a megabyte, or of three: 110 MB a round, 660 in all
  for (let i = 0; i < 6; i += 1) {
    await cancelled(`/arena?hold=${ms}`, 50);
    await cancelled(`/arena?hold=${ms}&big=2000000`, 20);
  }
  const { memory, instances } = await stats();
  assert.ok(memory < 110_000_000, `${memory} bytes: more than one round's`);
  assert.equal(instances, was.instances);
  assert.equal(await body("/hello"), "hello from Blood");
};

test("a cancelled request goes on to its end, and gives all it held back", async () => {
  await givesBack(1500);
});

test("with the request's signal it ends at once, where it waits", async () => {
  await elsewhere([SIGNAL], built, () => givesBack(20_000));
});

test("a hundred objects cost their states, not a stack each", async () => {
  const was = await stats();
  for (let i = 0; i < 100; i += 1) await body(`/room/crowd-${i}/say?line=here`);
  const { objects, stacks } = await stats(false);
  assert.ok(objects >= was.objects + 90, `${objects} objects`);
  assert.ok(stacks <= was.stacks + 5, `${stacks} stacks, from ${was.stacks}`);
  assert.deepEqual((await told("crowd-7")).lines, ["here"]);
});

test("an object's call goes on when its caller's client went away", async () => {
  await body("/hello");
  const was = await stats();
  // the five wait for its lock, and leave once all have reached it: a set
  // time would, on a busy machine, end before some were even heard
  const first = body("/room/left/slow?ms=1000");
  const there = until(async () => (await stats(false)).live >= was.live + 12);
  await Promise.all([there, ...Array.from({ length: 5 }, () => abandoned("/room/left/slow?ms=20", there))]);
  assert.equal(await first, "0");
  await until(async () => (await told("left")).lines.length === 6);
  assert.equal(await body("/room/left/slow"), "6");
});

test("an object that is let go lets go of its state", async () => {
  await body("/hello");
  const was = await stats();
  for (let i = 0; i < 20; i += 1) {
    await body(`/room/leaver-${i}/say?line=here`);
    assert.equal((await get(`/room/leaver-${i}/leave`)).status, 500);
  }
  await until(async () => (await stats()).objects <= was.objects);
  assert.equal((await stats()).instances, was.instances, logged.slice(-3).join(""));
});

test("a trap fails who is under way, and nobody after", async () => {
  await body("/room/trap/say?line=kept");
  const was = await stats();
  const [waiting, trapped] = await Promise.all([get("/hang?ms=3000"), wait(20).then(() => get("/trap"))]);
  assert.equal(trapped.status, 500);
  assert.equal(waiting.status, 500);
  assert.equal(await body("/hello"), "hello from Blood");
  assert.equal((await stats()).instances, was.instances + 1);
  assert.match(logged.join(""), /the trap route/);
  // an object is made again, with what it stored and none of what it held
  assert.equal((await get("/room/trap/trap")).status, 500);
  const again = await told("trap");
  assert.deepEqual([again.lines, again.heard], [["kept"], 1]);
  assert.equal((await stats()).instances, was.instances + 2);
});

test("a lock forgotten while it is held is a trap", async () => {
  const was = await stats();
  assert.equal((await get("/locks?n=0&held=1")).status, 500);
  assert.equal(await body("/hello"), "hello from Blood");
  assert.equal((await stats()).instances, was.instances + 1);
  assert.match(logged.join(""), /forgotten while somebody holds it/);
});

test("JSON as deep as it is read fits a small stack", async () => {
  // this Worker's have 64 KB, the Registry's 128: a reader that LLVM made
  // one large frame of (base/shape_plain.blood) took 118 of them
  const nested = (n) => '{"a":'.repeat(n) + "1" + "}".repeat(n);
  assert.equal(await body("/nested", { method: "POST", body: nested(127) }), "an object");
  assert.equal((await get("/nested", { method: "POST", body: nested(128) })).status, 500); // refused, not a trap
  assert.equal(await body("/hello"), "hello from Blood");
});

test("a stack that overflows is a trap", async () => {
  // a little over is found by the guard at its end, much over by V8; how
  // deep a little over is, the build's flags decide
  for (const [from, most] of [[500, 5000], [8000, 8000]]) {
    const was = await stats();
    const before = logged.length;
    let [depth, status] = [from, 200];
    for (; status === 200 && depth <= most; depth += Math.ceil(depth / 10)) status = (await get(`/waits?id=1&turns=1&depth=${depth}`)).status;
    assert.equal(status, 500, `less than ${depth} calls deep`);
    await until(async () => /Critical/.test(logged.slice(before).join("")));
    assert.equal(await body("/waits?id=3"), "3 42015");
    assert.equal((await stats()).instances, was.instances + 1);
  }
});
