import { test } from "node:test";
import assert from "node:assert/strict";
import { registerHooks } from "node:module";
import { DatabaseSync } from "node:sqlite";

const base = "export class DurableObject { constructor(ctx,env){ this.ctx=ctx; this.env=env; } } export class WorkerEntrypoint extends DurableObject {}";
registerHooks({ resolve(spec, ctx, next) {
  if (spec === "./build/index.js") return { url: "data:text/javascript," + encodeURIComponent("export const SignalArchive = { call: (env, person, action, data) => env.archive(person, action, JSON.parse(data)) }"), shortCircuit: true };
  return spec === "cloudflare:workers" ? { url: "data:text/javascript," + encodeURIComponent(base), shortCircuit: true } : next(spec, ctx);
} });
const { SignalReader } = await import("../signal-reader.mjs");
const person = "npub1" + "a".repeat(58);
const chat = { chatId: "dm:alice", kind: "dm", name: "Alice" };
function reader() {
  const db = new DatabaseSync(":memory:");
  const sql = { exec(query, ...args) {
    const st = db.prepare(query);
    const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
    return { toArray: () => rows, one: () => rows[0], [Symbol.iterator]: () => rows.values() };
  } };
  const tasks = [];
  const ctx = {
    storage: { sql, async setAlarm(at) { this.alarm = at; }, async deleteAlarm() { this.alarm = null; } },
    exports: { SignalEgress: ({ props }) => props },
    container: {
      running: false,
      interceptOutboundHttp(host, props) { this.host = host; this.props = props; },
      start() { this.running = true; },
      async destroy() { this.running = false; },
      getTcpPort() { return { fetch: async () => Response.json({ ok: true }) }; },
    },
    waitUntil(p) { tasks.push(p); },
  };
  const saves = new Map();
  const env = {
    BLOBS: {
      async put(key, data) { saves.set(key, data); },
      async list({ prefix, cursor }) {
        const keys = [...saves.keys()].filter(k => k.startsWith(prefix) && (!cursor || k > cursor)).sort();
        return { objects: keys.slice(0, 1).map(key => ({ key })), truncated: keys.length > 1, cursor: keys[0] };
      },
      async delete(keys) { for (const k of [keys].flat()) saves.delete(k); },
    },
  };
  let obj = new SignalReader(ctx, env);
  async function call(path, input = {}, generation = ctx.container?.props?.generation, release = "dev") {
    const headers = { "x-signal-generation": generation || "", "x-fragment-wipe": "1" };
    if (release) headers["x-fragment-release"] = release;
    const egress = path.startsWith("egress/");
    const body = egress ? input : { person, input };
    const target = path.startsWith("wipe/") ? path : "signal/" + path;
    const r = await obj.fetch(new Request("http://reader/" + target, { method: "POST", headers, body: JSON.stringify(body) }));
    await Promise.all(tasks);
    return { status: r.status, ...await r.json() };
  }
  return { call, ctx, env, saves, alarm: () => obj.alarm(), restart() { obj = new SignalReader(ctx, env); } };
}

test("a scan and directory are visible before an archive exists, even after restart", async () => {
  const { call, ctx, restart } = reader();
  await call("start", {});
  await call("egress/link-offer", { state: "linked", accountHint: "0123" });
  assert.equal((await call("state")).offer.state, "linked");
  const delivered = await call("egress/directory", { chats: [chat] });
  assert.equal(delivered.status, 200);
  const group = { chatId: "group:a+b/c=", kind: "group", name: "Weekend", memberCount: null };
  await call("egress/directory", { chats: [group, { ...group, name: "Weekend trip" }] });
  restart();
  const state = await call("state");
  assert.equal(state.chats.length, 2);
  assert.equal(state.chats.find(c => c.chatId === group.chatId).name, "Weekend trip");
  assert.equal(state.chats[0].name, "Alice");
  assert.equal(state.chats[0].optedIn, false);
  assert.equal(state.accountHint, "0123");
  assert.equal(ctx.container.host, "signal.fragment.internal");
});

test("missing and mismatched releases cannot touch the reader", async () => {
  const { call, ctx } = reader();
  for (const release of [null, "other"]) {
    const r = await call("start", {}, null, release);
    assert.equal(r.status, 503);
    assert.equal(r.error, "deploying");
    assert.equal(ctx.container.running, false);
  }
});

test("a cold linked reader rotates its generation and keeps its watch alarm", async () => {
  const { call, ctx, alarm } = reader();
  await call("start");
  const old = ctx.container.props.generation;
  await call("egress/link-offer", { state: "linked" });
  await ctx.container.destroy();
  await ctx.storage.deleteAlarm();
  await alarm();
  await call("state");
  assert.notEqual(ctx.container.props.generation, old);
  assert.ok(ctx.storage.alarm > Date.now());
  assert.equal((await call("egress/save", {}, old)).status, 409);
});

test("wipe erases every life, fences late uploads and alarms, and works without a container", async () => {
  const { call, ctx, env, saves, alarm, restart } = reader();
  await call("start");
  const generation = ctx.container.props.generation;
  await call("egress/link-offer", { state: "linked" });
  await call("egress/directory", { chats: [chat] });
  for (const name of ["a", "b", "c"]) saves.set(`signal/${person}/${name}`, 1);
  saves.set("signal/other/save", 1);
  assert.equal((await call("wipe/view")).held, true);
  const started = Promise.withResolvers(), release = Promise.withResolvers();
  env.BLOBS.put = async (key, data) => { started.resolve(); await release.promise; saves.set(key, data); };
  const upload = call("egress/save");
  await started.promise;
  const wiping = call("wipe/end");
  await new Promise(resolve => setImmediate(resolve));
  release.resolve();
  assert.equal((await upload).status, 409);
  assert.equal((await wiping).status, 200);
  assert.equal(ctx.container.running, false);
  assert.equal(ctx.storage.alarm, null);
  restart();
  await alarm();
  assert.equal(ctx.storage.alarm, null);
  assert.equal((await call("egress/save", {}, generation)).status, 409);
  assert.deepEqual((await call("state")).chats, []);
  delete ctx.container;
  saves.set(`signal/${person}/abandoned`, 1);
  assert.equal((await call("wipe/end")).deleted, 1);
  assert.equal((await call("wipe/end")).deleted, 0);
  assert.equal((await call("wipe/view")).held, false);
  assert.deepEqual([...saves.keys()], ["signal/other/save"]);
});

test("first opt-in provisions a private archive, only selected events arrive, removal fences inbox replay", async () => {
  const { call, ctx, env } = reader();
  const { App } = await import("../../templates/signal-chute/app.mjs");
  const { inboxSignature } = await import("../door-rules.mjs");
  const app = new App(ctx, {});
  const job = { via: "channel", call: (op, body) => app[op](body, { selfJob: true }) };
  let made = 0, secret, record;
  const binding = { fragment: "signal-reader--abcd", life: "original", code: "seed" };
  env.archive = async (owner, action, { archive, input }) => {
    assert.equal(owner, person);
    if (action === "create") {
      made++;
      return { result: binding };
    }
    assert.deepEqual(archive, binding);
    if (action === "secret") {
      secret = input;
      return { result: null };
    }
    if (action === "inbox") {
      assert.equal(input.signature, await inboxSignature(secret, input.body));
      assert.ok(!input.body.includes("private message"));
      assert.ok(Buffer.byteLength(input.body) < 65536);
      record = { body: JSON.parse(input.body) };
      await app.intake({ record }, job);
      return { result: null };
    }
    return { result: app[action](input) };
  };
  await call("start", {});
  const generation = ctx.container.props.generation;
  await call("egress/link-offer", { state: "linked", account: "first" });
  await call("egress/directory", { chats: [chat, { ...chat, chatId: "dm:bob" }] });
  assert.equal(made, 0);
  const share = { chatId: chat.chatId, optedIn: true };
  await ctx.container.destroy();
  const result = await call("chat", share);
  assert.ok(ctx.container.running);
  assert.equal(result.status, 200);
  assert.equal(made, 1);
  assert.equal(app.owner_state().chats.length, 1);
  assert.ok(!JSON.stringify(result).includes(secret));
  const event = { chatId: chat.chatId, epoch: result.chats[0].epoch, kind: "message", msgId: "m",
    body: "private message", tsMs: 1700000000000, attachments: [{ id: "a", contentType: "image/jpeg", sizeBytes: 33000, totalChunks: 1 }] };
  await call("egress/events", { events: [{ ...event, chatId: "dm:bob" }] });
  assert.equal(record, undefined);
  assert.equal((await call("egress/events", { events: [event] })).status, 200);
  const original = record;
  app.configure({ brain: "brain--abcd", wiki: "work" });
  await call("chat", { ...share, sendToBrain: true });
  assert.equal(app.brain_sync_plan().snapshots.length, 1);
  app.configure({ brain: null, wiki: null });
  assert.equal(app.owner_state().summary.brainEnabledChats, 0);
  const chunk = { chatId: chat.chatId, epoch: event.epoch, kind: "attachment_chunk", attachmentId: "a",
    chunkIndex: 0, totalChunks: 1, dataB64: Buffer.alloc(33000).toString("base64") };
  assert.equal((await call("egress/events", { events: [chunk] })).status, 200);
  assert.equal(app.read_attachment({ attachmentId: "a" }).ready, true);
  assert.equal((await call("chat", { ...share, optedIn: false })).confirm, true);
  assert.equal(app.search({ q: "private" }).count, 1);
  await call("chat", { ...share, optedIn: false, confirm: true });
  assert.equal(app.search({ q: "private" }).count, 0);
  assert.throws(() => app.read_attachment({ attachmentId: "a" }));
  await call("chat", share);
  assert.ok((await app.intake({ record: original }, job)).ignored);
  assert.equal(made, 1);
  await call("egress/link-offer", { state: "revoked" });
  assert.equal((await call("state")).offer.state, "revoked");
  await call("reconnect", {});
  assert.equal((await call("egress/link-offer", { state: "linked", account: "other" })).status, 409);
  assert.equal((await call("state")).offer.state, "revoked");
  await call("reconnect", {});
  await call("egress/link-offer", { state: "linked", account: "first" });
  assert.equal((await call("state")).chats[0].optedIn, true);
  await call("unlink", {});
  await call("start", {});
  assert.equal((await call("egress/link-offer", { state: "linked" }, generation)).status, 409);
  assert.deepEqual((await call("state")).chats, []);
});

test("a hung container refresh is bounded and does not lock other owner changes", async t => {
  const { call, ctx } = reader();
  await call("start", {});
  await call("egress/link-offer", { state: "linked" });
  const controller = new AbortController();
  t.mock.method(AbortSignal, "timeout", () => controller.signal);
  const waiting = Promise.withResolvers();
  ctx.container.getTcpPort = () => ({ fetch: async (_, { signal }) => {
    waiting.resolve(signal);
    if (!signal) throw Error("unbounded");
    await new Promise((_, reject) => signal.addEventListener("abort", () => reject(signal.reason)));
  } });
  const refresh = call("refresh", {});
  assert.equal(await waiting.promise, controller.signal);
  assert.equal((await call("chat", { chatId: "absent" })).status, 400);
  controller.abort(new Error("Timed out"));
  assert.equal((await refresh).status, 500);
  assert.equal((await call("chat", { chatId: "absent" })).status, 400);
});

test("a cold refresh wakes the reader and preserves cached conversations", async () => {
  const { call, ctx } = reader();
  await call("start", {});
  await call("egress/link-offer", { state: "linked" });
  await call("egress/directory", { chats: [chat] });
  await ctx.container.destroy();
  const result = await call("refresh", {});
  assert.equal(result.chats[0].name, "Alice");
  assert.ok(ctx.container.running);
});

async function daemon(t, scenario = "", onEvent) {
  const { spawn } = await import("node:child_process");
  const { createServer } = await import("node:http");
  const { once } = await import("node:events");
  const { resolve } = await import("node:path");
  const { mkdtempSync, mkdirSync, writeFileSync, rmSync, readFileSync } = await import("node:fs");
  mkdirSync("target", { recursive: true });
  const dir = mkdtempSync(resolve("target/signal-test-"));
  let child;
  t.after(async () => {
    if (child && child.exitCode == null && child.signalCode == null) {
      const closed = once(child, "close");
      process.kill(-child.pid, "SIGTERM");
      await closed;
    }
    rmSync(dir, { recursive: true, force: true });
  });
  const fake = (name, source) => writeFileSync(resolve(dir, name), "#!" + process.execPath + "\n" + source, { mode: 0o700 });
  fake("qrencode", 'console.log("##".repeat(21).concat("\\n").repeat(21))');
  fake("signal-cli", `
    const readline = require("node:readline");
    if (process.argv.includes("-a") || !process.argv.includes("jsonRpc")) process.exit(2);
    const fs = require("node:fs");
    let groups = 0;
    let step = 0, subscribed = false, syncRequested = false;
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const { id, method, params } = JSON.parse(line);
      fs.appendFileSync(__dirname + "/calls", method + "\\n");
      let result;
      if (method === "listAccounts" && step++ === 0) result = [];
      else if (method === "startLink" && step++ === 1) result = { deviceLinkUri: "sgnl://test" };
      else if (method === "finishLink" && step++ === 2 && params.deviceLinkUri === "sgnl://test") result = { number: null, aci: "self" };
      else if (params.account !== "self") process.exit(3);
      ${scenario}
      else if (method === "subscribeReceive") { subscribed = true; result = 0; }
      else if (method === "sendSyncRequest") { if (!subscribed) process.exit(4); syncRequested = true; result = {}; }
      else if (method === "listContacts") result = syncRequested ? [{ uuid: "alice", name: "Alice" }] : [];
      else result = [];
      console.log(JSON.stringify({ id, result }));
    });
  `);
  const seen = [], directories = [];
  const synced = Promise.withResolvers(), revoked = Promise.withResolvers();
  const mock = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    if (req.url === "/save" && req.method === "GET") return res.writeHead(404).end();
    if (req.url === "/allowlist") return res.end(JSON.stringify({ chats: [{ chatId: chat.chatId, epoch: 1 }] }));
    if (req.url === "/events") {
      const { events: [event] } = JSON.parse(Buffer.concat(chunks));
      return res.writeHead(onEvent(event)).end("{}");
    }
    if (req.url === "/save") seen.push("save");
    if (req.url === "/link-offer") {
      const offer = JSON.parse(Buffer.concat(chunks));
      seen.push(offer.state);
      if (offer.state === "revoked") revoked.resolve();
    }
    if (req.url === "/directory") {
      const dir = JSON.parse(Buffer.concat(chunks));
      directories.push(dir.chats);
      if (dir.chats.length) synced.resolve(dir);
    }
    res.end(JSON.stringify({ chats: [] }));
  }).listen(0, "127.0.0.1");
  await once(mock, "listening");
  t.after(() => { mock.closeAllConnections(); mock.close(); });
  child = spawn(process.execPath, ["images/signal-reader/server.mjs"], {
    detached: true, env: { ...process.env, PATH: dir + ":" + process.env.PATH, SIGNAL_DATA_DIR: resolve(dir, "data"),
      SIGNAL_RETRY_MS: "15", SIGNAL_PORT: "0", SIGNAL_EGRESS: "http://signal.fragment.internal:" + mock.address().port, SIGNAL_INTERNAL_PIN: "127.0.0.1" },
  });
  const stop = new Promise((_, reject) => {
    child.on("exit", () => reject(new Error("Daemon exited")));
    setTimeout(() => reject(new Error("Daemon timed out")), 12_000).unref();
  });
  const [line] = await Promise.race([once(child.stdout, "data"), stop]);
  const post = path => fetch("http://127.0.0.1:" + JSON.parse(line).port + path, { method: "POST" });
  await post("/start");
  const directory = await Promise.race([synced.promise, stop]);
  const calls = () => readFileSync(resolve(dir, "calls"), "utf8").trim().split("\n");
  return { directory, seen, post, calls, directories, revoked, stop };
}

test("the hosted daemon uses one multi-account process and posts completion before saving", async t => {
  const { directory, seen, post, revoked, stop } = await daemon(t, `
      else if (method === "listDevices" && step++ > 3) return console.log(JSON.stringify({ id, error: { message: "Unregistered" } }));
  `);
  assert.deepEqual(directory.chats, [chat]);
  assert.deepEqual(seen.slice(0, 2), ["qr", "linked"]);
  await post("/refresh");
  await Promise.race([revoked.promise, stop]);
});

test("contacts do not end discovery before a later group batch", async t => {
  const { directory, directories } = await daemon(t, `
      else if (method === "listContacts") result = [{ uuid: "alice", name: "Alice" }];
      else if (method === "listGroups") result = ++groups === 1 ? [] :
        [{ id: "a+b/c=", name: "Weekend", isMember: true, members: [{ uuid: "alice" }] }];
  `);
  assert.deepEqual(directory.chats, [chat]);
  await t.waitFor(() => assert.ok(directories.some(chats => chats.some(c => c.kind === "group"))), { timeout: 5000 });
  assert.deepEqual(directories.at(-1).find(c => c.kind === "group"),
    { chatId: "group:a+b/c=", kind: "group", name: "Weekend", memberCount: 1 });
});

test("a sync envelope during a group read gets a trailing read even if contacts hang", async t => {
  const { directory, directories, calls } = await daemon(t, `
      else if (method === "listContacts") return;
      else if (method === "listGroups" && ++groups === 1) {
        for (let i = 0; i < 4; i++) console.log(JSON.stringify({
          method: "receive", params: { result: { account: "self", envelope: { syncMessage: {} } } }
        }));
        setTimeout(() => console.log(JSON.stringify({ id, result: [{ id: "a" }] })), 750);
        return;
      }
      else if (method === "listGroups") result = [{ id: "a", name: "Weekend", isMember: true }];
  `);
  assert.equal(directory.chats[0].name, "Signal group");
  await t.waitFor(() => assert.equal(directories.at(-1)[0].name, "Weekend"), { timeout: 1500 });
  assert.equal(calls().filter(m => m === "listContacts").length, 1);
  assert.equal(calls().filter(m => m === "listGroups").length, 2);
});

test("refresh answers even when a directory RPC never replies and subsequent reads recover", async t => {
  const { post, directories } = await daemon(t, `
      else if (method === "listContacts") result = [{ uuid: "alice", name: "Alice" }];
      else if (method === "listGroups") {
        if (++groups === 2) return;
        result = groups > 2 ? [{ id: "late", name: "Late" }] : [];
      }
  `);
  const response = await Promise.race([post("/refresh"), new Promise((_, reject) =>
    setTimeout(() => reject(Error("Refresh still pending")), 800).unref())]);
  assert.equal(response.status, 200);
  await t.waitFor(() => assert.ok(directories.some(chats => chats.some(c => c.chatId === "group:late"))), { timeout: 11_000 });
});

test("concurrent refreshes coalesce while a directory read is in flight", async t => {
  const { post, calls } = await daemon(t, `
      else if (method === "listContacts") result = [{ uuid: "alice", name: "Alice" }];
      else if (method === "listGroups" && ++groups > 1) {
        setTimeout(() => console.log(JSON.stringify({ id, result: [] })), 400);
        return;
      }
  `);
  await Promise.all(Array.from({ length: 5 }, () => post("/refresh")));
  await t.waitFor(() => assert.ok(calls().filter(m => m === "listGroups").length >= 2));
  assert.equal(calls().filter(m => m === "listGroups").length, 2);
});

test("daemon emits linking state on scan, reads contacts from account.db without listContacts, and batches unresolved group_v2 rows", async t => {
  const { createServer } = await import("node:http");
  const { once } = await import("node:events");
  const { spawn } = await import("node:child_process");
  const { resolve } = await import("node:path");
  const { mkdtempSync, mkdirSync, writeFileSync, rmSync } = await import("node:fs");
  mkdirSync("target", { recursive: true });
  const dir = mkdtempSync(resolve("target/signal-db-test-"));
  let child;
  t.after(async () => {
    if (child && child.exitCode == null && child.signalCode == null) {
      const closed = once(child, "close");
      process.kill(-child.pid, "SIGTERM");
      await closed;
    }
    rmSync(dir, { recursive: true, force: true });
  });

  // Create a real signal-cli 0.14.11 account.db with 2 contacts (+ blocked/self) and 7 unresolved group_v2 rows.
  const dataRoot = resolve(dir, "data", "data");
  const accDir = resolve(dataRoot, "12345.d");
  mkdirSync(accDir, { recursive: true });
  writeFileSync(resolve(dataRoot, "accounts.json"), JSON.stringify({
    accounts: [{ path: "12345", number: "+15550009999", uuid: "self-uuid" }],
  }));
  const dbPath = resolve(accDir, "account.db");
  const db = new DatabaseSync(dbPath);
  db.exec(`
    CREATE TABLE recipient (
      _id INTEGER PRIMARY KEY AUTOINCREMENT, aci TEXT, number TEXT, username TEXT,
      given_name TEXT, family_name TEXT, nick_name TEXT, nick_name_given_name TEXT,
      nick_name_family_name TEXT, profile_given_name TEXT, profile_family_name TEXT,
      blocked INTEGER NOT NULL DEFAULT 0, hidden INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE group_v2 (
      _id INTEGER PRIMARY KEY, group_id BLOB UNIQUE NOT NULL, group_data BLOB,
      blocked INTEGER NOT NULL DEFAULT 0, permission_denied INTEGER NOT NULL DEFAULT 0
    );
    CREATE TABLE group_v1 (
      _id INTEGER PRIMARY KEY, group_id BLOB UNIQUE NOT NULL, name TEXT,
      blocked INTEGER NOT NULL DEFAULT 0
    );
  `);
  db.prepare(`INSERT INTO recipient (aci, number, given_name, family_name, blocked, hidden) VALUES (?, ?, ?, ?, ?, ?)`).run("self-uuid", "+15550009999", "Me", "", 0, 0);
  db.prepare(`INSERT INTO recipient (aci, number, given_name, family_name, blocked, hidden) VALUES (?, ?, ?, ?, ?, ?)`).run("alice-uuid", "+15550001111", "Alice", "Smith", 0, 0);
  db.prepare(`INSERT INTO recipient (aci, number, profile_given_name, profile_family_name, blocked, hidden) VALUES (?, ?, ?, ?, ?, ?)`).run("bob-uuid", null, "Bob", "", 0, 0);
  db.prepare(`INSERT INTO recipient (aci, number, given_name, blocked, hidden) VALUES (?, ?, ?, ?, ?)`).run("blocked-uuid", "+15550002222", "Blocked", 1, 0);
  const groupIds = [];
  for (let i = 1; i <= 7; i++) {
    const raw = Buffer.from(`group-bytes-${i}`.padEnd(32, "0"));
    groupIds.push(raw.toString("base64"));
    db.prepare(`INSERT INTO group_v2 (_id, group_id, group_data, blocked, permission_denied) VALUES (?, ?, NULL, 0, 0)`).run(i, raw);
  }
  db.close();

  const fake = (name, source) => writeFileSync(resolve(dir, name), "#!" + process.execPath + "\n" + source, { mode: 0o700 });
  fake("qrencode", 'console.log("##".repeat(21).concat("\\n").repeat(21))');
  fake("signal-cli", `
    const readline = require("node:readline");
    const { DatabaseSync } = require("node:sqlite");
    const db = new DatabaseSync(${JSON.stringify(dbPath)});
    const groupBatches = [];
    readline.createInterface({ input: process.stdin }).on("line", line => {
      const { id, method, params } = JSON.parse(line);
      if (method === "listAccounts") return console.log(JSON.stringify({ id, result: [] }));
      if (method === "startLink") return console.log(JSON.stringify({ id, result: { deviceLinkUri: "sgnl://test" } }));
      if (method === "finishLink") {
        process.stderr.write("INFO  ProvisioningManagerImpl - Received link information from +15550009999, linking in progress ...\\n");
        return setTimeout(() => console.log(JSON.stringify({ id, result: { number: "+15550009999", aci: "self-uuid" } })), 80);
      }
      if (method === "subscribeReceive") return console.log(JSON.stringify({ id, result: 0 }));
      if (method === "listContacts") return; // Deliberately hang: DB sync must NOT depend on listContacts!
      if (method === "listGroups") {
        if (Array.isArray(params.groupId)) {
          groupBatches.push(params.groupId.length);
          const out = params.groupId.map((gid, idx) => {
            db.prepare("UPDATE group_v2 SET group_data = X'01' WHERE group_id = ?").run(Buffer.from(gid, "base64"));
            return { id: gid, name: "Group " + gid.slice(0, 6) + "-" + idx, isMember: true, members: [{ uuid: "self-uuid" }] };
          });
          return console.log(JSON.stringify({ id, result: out }));
        }
        return console.log(JSON.stringify({ id, result: [] }));
      }
      console.log(JSON.stringify({ id, result: [] }));
    });
  `);

  const states = [];
  const chatsById = new Map();
  let groupPosts = 0;
  let totalGroupRowsSent = 0;
  const done = Promise.withResolvers();
  const mock = createServer(async (req, res) => {
    const chunks = [];
    for await (const chunk of req) chunks.push(chunk);
    if (req.url === "/save" && req.method === "GET") return res.writeHead(404).end();
    if (req.url === "/link-offer") states.push(JSON.parse(Buffer.concat(chunks)).state);
    if (req.url === "/directory") {
      const { chats } = JSON.parse(Buffer.concat(chunks));
      const groupsInPost = chats.filter(c => c.kind === "group");
      if (groupsInPost.length) {
        groupPosts += 1;
        totalGroupRowsSent += groupsInPost.length;
      }
      for (const c of chats) chatsById.set(c.chatId, c);
      if (chatsById.size >= 9) done.resolve(); // 2 contacts + 7 groups
    }
    res.end(JSON.stringify({ chats: [] }));
  }).listen(0, "127.0.0.1");
  await once(mock, "listening");
  t.after(() => { mock.closeAllConnections(); mock.close(); });

  child = spawn(process.execPath, ["images/signal-reader/server.mjs"], {
    detached: true,
    env: {
      ...process.env,
      PATH: dir + ":" + process.env.PATH,
      SIGNAL_DATA_DIR: resolve(dir, "data"),
      SIGNAL_PORT: "0",
      SIGNAL_EGRESS: "http://signal.fragment.internal:" + mock.address().port,
      SIGNAL_INTERNAL_PIN: "127.0.0.1",
    },
  });
  const stop = new Promise((_, reject) => {
    child.on("exit", () => reject(new Error("Daemon exited")));
    setTimeout(() => reject(new Error("Timed out waiting for fast DB sync")), 6000).unref();
  });
  const [line] = await Promise.race([once(child.stdout, "data"), stop]);
  await fetch("http://127.0.0.1:" + JSON.parse(line).port + "/start", { method: "POST" });
  await Promise.race([done.promise, stop]);

  assert.deepEqual(states.slice(0, 3), ["qr", "linking", "linked"]);
  assert.equal(chatsById.get("dm:alice-uuid")?.name, "Alice Smith");
  assert.equal(chatsById.get("dm:bob-uuid")?.name, "Bob");
  assert.equal(chatsById.has("dm:self-uuid"), false);
  assert.equal(chatsById.has("dm:blocked-uuid"), false);
  for (const gid of groupIds) assert.ok(chatsById.has(`group:${gid}`), `missing group ${gid}`);
  // First group resolved individually (1), then 5, then 1 = 3 incremental posts totaling 7 rows (no rewrites!).
  assert.equal(groupPosts, 3);
  assert.equal(totalGroupRowsSent, 7);
});

for (const status of [404, 409]) {
  test("unlink releases a missing or changed archive after " + status, async () => {
    const { call, env, restart } = reader();
    const binding = { fragment: "archive--abcd", life: "original", code: "seed" };
    env.archive = async (_, action, { archive }) => {
      if (action === "create") return { result: binding };
      assert.deepEqual(archive, binding);
      if (action === "disconnect_wipe") return { status, error: "refused" };
      return { result: { epoch: 1 } };
    };
    await call("start");
    await call("egress/link-offer", { state: "linked" });
    await call("egress/directory", { chats: [chat] });
    assert.equal((await call("chat", { chatId: chat.chatId, optedIn: true })).fragment, binding.fragment);
    const result = await call("unlink");
    assert.equal(result.status, 200);
    if (status === 409) assert.match(result.warning, /archive--abcd.*untouched/);
    restart();
    const state = await call("state");
    assert.deepEqual(state.chats, []);
    assert.equal(state.fragment, null);
    assert.equal(state.offer, null);
    assert.equal((await call("start")).status, 200);
  });
}

for (const phase of ["expired", "error"]) {
  test("interrupted linking becomes retryable after " + phase, async () => {
    const { call, ctx, alarm } = reader();
    await call("start");
    const generation = ctx.container.props.generation;
    await call("egress/link-offer", { state: "linking" });
    if (phase === "error") await ctx.container.destroy();
    else ctx.storage.sql.exec("UPDATE connection SET touched = 0");
    await alarm();
    const { offer } = await call("state");
    assert.equal(offer.state, phase);
    assert.match(offer.message, /interrupted/);
    assert.equal((await call("egress/link-offer", { state: "linked" }, generation)).status, 409);
    assert.equal((await call("start")).offer, null);
    assert.notEqual(ctx.container.props.generation, generation);
  });
}

test("a failed receive subscription heals and delivers a subsequent message", async t => {
  const received = [];
  const { calls } = await daemon(t, `
    else if (method === "subscribeReceive" && ++groups <= 3)
      return console.log(JSON.stringify({ id, error: { message: "temporarily unavailable" } }));
    else if (method === "subscribeReceive") {
      subscribed = true;
      result = 0;
      console.log(JSON.stringify({ method: "receive", params: { envelope: { sourceUuid: "alice", dataMessage: { message: "recovered" } } } }));
    }
    else if (method === "listContacts") result = [{ uuid: "alice", name: "Alice" }];
  `, event => { received.push(event); return 200; });
  await t.waitFor(() => assert.equal(received[0]?.body, "recovered"), { timeout: 2000 });
  assert.equal(calls().filter(m => m === "subscribeReceive").length, 4);
});

test("delivery retries only the failed chunk in order and stops on a consent refusal", async t => {
  const attempts = [], chunks = [];
  await daemon(t, `
    else if (method === "listContacts" && !groups++) {
      result = [{ uuid: "alice", name: "Alice" }];
      const dir = process.env.SIGNAL_DATA_DIR + "/attachments";
      fs.mkdirSync(dir, { recursive: true });
      fs.writeFileSync(dir + "/file", Buffer.alloc(66001, 42));
      for (const dataMessage of [
        { timestamp: 1, message: "file", attachments: [{ id: "file" }] },
        { timestamp: 2, message: "refused" },
        { timestamp: 3, message: "after" },
      ]) console.log(JSON.stringify({ method: "receive", params: { envelope: { sourceUuid: "alice", dataMessage } } }));
    }
  `, event => {
    attempts.push(event.body ?? event.chunkIndex);
    if (event.body === "refused") return 409;
    if (event.chunkIndex === 1 && attempts.filter(i => i === 1).length <= 2) return attempts.length === 3 ? 503 : 429;
    if (event.dataB64) chunks.push(Buffer.from(event.dataB64, "base64"));
    return 200;
  });
  await t.waitFor(() => assert.ok(attempts.includes("after")), { timeout: 2000 });
  assert.deepEqual(attempts, ["file", 0, 1, 1, 1, 2, "refused", "after"]);
  assert.deepEqual(Buffer.concat(chunks), Buffer.alloc(66001, 42));
});
