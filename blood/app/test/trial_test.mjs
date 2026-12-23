// What an app asks of the platform, from Blood and from JavaScript alike, in
// the repo's pinned workerd behind the cell's own platform.mjs; then what
// only a Wasm module can do wrong.   trial_test.mjs TRIAL.wasm
import assert from "node:assert/strict";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { lab, javascript, blood, Pair, manifestOf } from "./lab/lab.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const dir = path.join(here, "trial");
const l = await lab();
await l.put("trial", { js: javascript(dir), blood: blood(process.argv[2]) });
let failed = 0;
let ran = 0;
async function test(name, body) {
  const pair = new Pair(l, "trial", `room-${++ran}`, manifestOf(dir));
  try {
    await body(pair);
    console.log(`ok   ${name}`);
  } catch (e) {
    failed += 1;
    console.log(`FAIL ${name}\n${e.stack.slice(0, 1500)}`);
  }
}

await test("a mutation's rows, record, push and files", async (p) => {
  const first = await p.op("write", { text: "é\u0000 \u2028\"\\ 😀", size: 1.5 });
  assert.equal(first.effects.length, 5);
  const second = await p.op("write", { text: "b" }, { principal: "npub1x", agent: "npub1agent", role: "editor" }, { id: "again" });
  assert.deepEqual(second.result, { id: 2, size: null, by: "npub1x", agent: "npub1agent", role: "editor" });
  assert.deepEqual(second.effects, [
    { channel: "activity", kind: "note", body: { id: 2, text: "b" } }, { push: "*", payload: { title: "b" } },
    { file: "notes/2.md", text: "b" }, { file: "notes/2.bin", base64: "AMj/" }, { file: "old.md" }]);
  assert.equal((await p.op("write", { text: "other" }, {}, { id: "again" })).error, "conflicting_body");
  await p.rows();
});

await test("what a mutation is refused, and that nothing of it stays", async (p) => {
  await p.op("write", { text: "kept" });
  for (const how of ["own", "sql", "kind", "path", "one", "many"]) {
    const no = await p.op("refuse", { how });
    assert.match(no.threw, /^Error: /, how);
  }
  assert.equal((await p.op("refuse", { how: "caught" })).result.caught, "channel nowhere is not declared in fragment.json");
  assert.match((await p.op("undeclared")).threw, /not declared/);
  assert.match((await p.op("publish_in_query")).threw, /a query cannot publish/);
  assert.deepEqual((await p.op("count")).result, { n: 2 });
  await p.rows();
});

await test("a query waits for files and for search", async (p) => {
  await p.worlds({ files: { "a/b": "text é", "a/c": "", other: "x" } });
  assert.equal((await p.op("read", { path: "a/b" })).result.text, "text é");
  assert.equal((await p.op("read", { path: "a/c" })).result.size, 0);
  assert.equal((await p.op("read", { path: "none" })).result.text, null);
  assert.deepEqual((await p.op("find", { q: "é" })).result, { semantic: "off", chunks: 1, code: null, fence: null, why: null });
  await p.worlds({ refuse: [{ code: "limit_exceeded", status: 409, fence: 7 }] });
  assert.equal((await p.op("find", { q: "x" })).result.fence, 7);
  await p.asked();
});

await test("a job's steps, its failures and its fetches", async (p) => {
  await p.op("write", { text: "x" });
  const door = { relayed: { via: "t", for: "npub1o", agent: "npub1a" }, to: "npub1a" };
  const steps = (kind) => ({
    sleep: { value: null }, publish: { value: { seq: 41 } }, "files.list": { value: [{ path: "a/b", size: 1 }] }, "files.read": { value: { text: "hello" } },
    "files.stat": { value: null }, "files.write_batch": { value: { commit: "c" } }, members: { value: { members: [{ principal: "npub1o" }] } },
  })[kind];
  const walked = await p.job("walk", { n: 5 }, { door }, steps);
  assert.deepEqual(walked.ok.output, { sum: 5, seq: 41, files: 1, text: "hello", sha: null, members: 1, via: "call", to: "npub1a", relayed: door.relayed });
  assert.equal(walked.steps.length, 12);
  assert.deepEqual((await p.job("caught", { hand_on: false })).ok, { done: true, output: { said: "not today" } });
  assert.deepEqual((await p.job("caught", { hand_on: true })).ok, { failed: "StepError: not today" });
  const sent = await p.job("sends", {}, {}, (kind, args) => (kind === "ai.text" ? { value: { text: "hey" } } : { value: { status: 200, headers: { "Content-Type": "a/b" }, body: "ok", ...(args.keep ? { blob: { sha256: "ff", size: 2 } } : {}) } }));
  assert.deepEqual(sent.ok.output, { ok: true, status: 200, kind: "a/b", body: "ok", blob: "ff", heard: "hey" });
});

await test("a route of the app's own", async (p) => {
  await p.op("write", { text: "x" });
  assert.deepEqual(await p.route("http://it/some/where", { method: "POST", headers: { "X-A": "b" } }), { status: 201, headers: { "content-type": "text/plain", "x-n": "1" }, body: "POST /some/where 1 b" });
  assert.equal((await p.route("http://it/none")).status, 204);
  await p.route("http://it/no");
});

await test("a trap says why, and leaves neither rows nor a broken app", async (p) => {
  await p.op("write", { text: "kept" });
  const only = async (name, input) => {
    const decl = p.manifest.operations[name];
    const r = await l.raw(p.room, { app: "trial", side: "blood", at: 1e12, args: [`only:${name}:${Math.random()}`, name, "sha", JSON.stringify(input), p.meta({}, { run: 900, ledgerMs: 1e9 })], method: decl.kind === "mutation" ? "__mutate" : "__query" });
    return r.threw;
  };
  const said = {
    overflow: await only("overflow", { id: 1 }), deep: await only("deep", { id: 1e7 }),
    waits: await only("wait_in_mutation", { path: "a/b" }), badly: await only("badly", {}), shape: await only("write", { text: 5 }),
  };
  console.log(said);
  assert.match(said.overflow, /^Error: the app stopped: integer overflow$/);
  assert.match(said.deep, /^Error: the app stopped: /);
  assert.equal(said.waits, "Error: a mutation is synchronous: it may not wait for files, search or a step");
  assert.equal(said.badly, "Error: the app stopped: a promise of its own");
  assert.match(said.shape, /^Error: the input: /);
  await p.op("write", { text: "after" });
  assert.deepEqual((await p.op("count")).result, { n: 2 });
  await p.rows();
});

await test("calls that wait run side by side", async (p) => {
  await p.worlds({ files: { "a/b": "x" } });
  const one = (n) => l.raw(p.room, { app: "trial", side: "blood", method: "__query", args: ["slow", JSON.stringify({ n }), p.meta({})] });
  const answers = await Promise.all(Array.from({ length: 24 }, (_, i) => one(i + 1)));
  assert.deepEqual(answers.map((a) => JSON.parse(a.ok).result.n), Array.from({ length: 24 }, (_, i) => i + 1));
});

await l.stop();
console.log(`${ran - failed} of ${ran}`);
process.exit(failed ? 1 : 0);
