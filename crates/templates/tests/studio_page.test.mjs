// The studio's page away from a browser: what it knows of its pictures
// (site/album.js) and how a changed part is finished (site/finish.js),
// against a platform client that answers from a list held here. Past the
// newest page: a picture that finishes, one removed while it is open.
// Failure: a part whose download fails is tried again, and again after the
// next change; one another page finished, or removed, is left alone.
import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";

const SITE = new URL("../../../templates/studio/site/", import.meta.url).href;
const FRAGMENT = `const f = globalThis.studio;
export const live = (...a) => f.live(...a), call = (...a) => f.call(...a), blob = (...a) => f.blob(...a);`;
const PIXELS = `const f = globalThis.studio;
export const opened = (url) => f.opened(url), blended = () => ({ file: "whole" });`;
const STUBS = { "./__fragment.js": FRAGMENT, "./pixels.js": PIXELS };
register("data:text/javascript," + encodeURIComponent(`
const STUBS = ${JSON.stringify(Object.fromEntries(Object.entries(STUBS).map(([name, code]) => [name, "data:text/javascript," + encodeURIComponent(code)])))};
export async function resolve(specifier, context, next) {
  if (STUBS[specifier] && context.parentURL?.startsWith(${JSON.stringify(SITE)})) return { url: STUBS[specifier], shortCircuit: true };
  const found = await next(specifier, context);
  return found.url.startsWith(${JSON.stringify(SITE)}) ? { ...found, format: "module" } : found;
}`));

const PAGE = 60;
const ME = { principal: "id:ann" };
const row = (id, more = {}) => ({ id, kind: "create", prompt: `take ${id}`, status: "ready", v: "c1", path: `pictures/${id}.jpg`, by: ME.principal, at: Date.now(), ...more });

// The studio the page asks: `rows` are its pictures, `change` a change of
// them, after which each live query runs again.
const studio = {
  rows: [],
  lives: new Set(),
  asked: [],
  open: async () => "an image",
  answer(op, { id, before = Infinity, limit = PAGE } = {}) {
    if (op === "picture") return this.rows.find((p) => p.id === id) ?? null;
    const from = this.rows.filter((p) => p.id < before).sort((a, b) => b.id - a.id);
    return { pictures: from.slice(0, limit), more: from.length > limit };
  },
  live(op, input, got) {
    const one = { op, input, got };
    this.lives.add(one);
    queueMicrotask(() => this.lives.has(one) && got(this.answer(op, input)));
    return () => this.lives.delete(one);
  },
  async call(op, input) {
    this.asked = [...this.asked, [op, input]];
    const answer = op === "blend" ? { run: 1 } : this.answer(op, input);
    if (answer === null) throw new Error(`No picture ${input.id} in this studio.`);
    return answer;
  },
  blob: async () => ({ sha256: "whole" }),
  opened(url) {
    return this.open(url);
  },
  async change(rows) {
    this.rows = rows;
    for (const one of [...this.lives]) if (this.lives.has(one)) one.got(this.answer(one.op, one.input));
    await settled();
  },
};
globalThis.studio = studio;
const settled = async () => {
  for (let i = 0; i < 20; i++) await Promise.resolve();
};

studio.rows = Array.from({ length: PAGE + 5 }, (_, i) => row(i + 1, i === 2 ? { status: "drawing", v: undefined, path: undefined } : {}));
const { album, lost, watch } = await import(SITE + "album.js");
const { finishParts } = await import(SITE + "finish.js");
await settled();
const without = (id) => studio.rows.filter((p) => p.id !== id);
const as = (id, more) => studio.rows.map((p) => (p.id === id ? { ...p, ...more } : p));
const blends = () => studio.asked.filter(([op]) => op === "blend").length;

test("an older picture still being made is followed until it is", async () => {
  assert.equal(studio.lives.size, 1, "the newest page alone");
  await album.showOlder();
  await settled();
  assert.deepEqual([album.pictures.length, album.more, studio.lives.size], [PAGE + 5, false, 2]);
  await studio.change(as(3, { status: "ready", v: "c9", path: "pictures/3.jpg" }));
  assert.deepEqual([album.get(3).status, album.get(3).v], ["ready", "c9"]);
  assert.equal(studio.lives.size, 1, "and no longer");
});

test("an older picture removed elsewhere while it is open is gone from here", async () => {
  let told = 0;
  watch(() => (told += 1));
  album.opened(2);
  await settled();
  assert.equal(studio.lives.size, 2);
  assert.equal(album.get(2).id, 2);
  await studio.change(without(2));
  assert.equal(album.get(2), null);
  assert.ok(told > 0 && album.pictures.every((p) => p.id !== 2));
  album.opened(null);
  assert.equal(studio.lives.size, 1);
});

test("an older failure tried again stays until the new one takes its place", async () => {
  await studio.change(as(4, { status: "failed" }));
  await album.showOlder();
  studio.rows = as(4, { status: "failed" });
  album.again(4);
  await settled();
  await studio.change(studio.rows);
  assert.ok(album.get(4), "its words are not lost");
  await studio.change([...without(4), row(PAGE + 6)]);
  assert.equal(album.get(4), null);
  assert.ok(album.pictures.every((p) => p.id !== 4));
  assert.equal(studio.lives.size, 1);
});

test("a picture of the newest page is not asked for twice", async () => {
  album.opened(PAGE + 6);
  assert.equal(studio.lives.size, 1);
  album.opened(null);
});

test("only a drawing long past is lost", () => {
  const long = Date.now() - 11 * 60_000;
  assert.deepEqual([["drawing", long], ["drawing", Date.now()], ["blending", long], ["ready", long]].map(([status, at]) => lost({ status, at })), [true, false, false, false]);
});

test("a part whose picture does not come is tried again, and afresh after the next change", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const said = [];
  const pass = async (ms) => {
    t.mock.timers.tick(ms);
    await settled();
  };
  const part = { status: "blending", parent: 10, path: "parts/70.jpg", part: { mask: "m" } };
  await studio.change([...studio.rows, row(70, part)]);
  studio.open = async (url) => {
    if (url.includes("parts")) throw new Error("offline");
  };
  finishParts(ME, (e) => said.push(e.message));
  for (const ms of [0, 2_000, 8_000]) await pass(ms);
  assert.deepEqual([said, blends()], [[], 0], "nothing is said while it may yet come");
  await pass(30_000);
  assert.deepEqual([said, blends()], [["offline"], 0]);
  finishParts(ME, (e) => said.push(e.message));
  await pass(0);
  studio.open = async () => "an image";
  finishParts(ME, (e) => said.push(e.message));
  await pass(2_000);
  assert.deepEqual([said.length, blends()], [1, 1], "once, whatever changed meanwhile");
  finishParts(ME, (e) => said.push(e.message));
  await pass(60_000);
  assert.equal(blends(), 1, "sent, it is not sent again");
});

test("a part opened by its link, past the pages shown, is finished too", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const before = blends();
  const rows = Array.from({ length: 2 * PAGE + 10 }, (_, i) => row(200 + i, i === 0 ? { status: "blending", parent: 201, path: "parts/200.jpg", part: { mask: "m" } } : {}));
  await studio.change(rows);
  assert.equal(album.get(200), null);
  assert.equal((await album.find(200)).status, "blending");
  finishParts(ME, assert.fail);
  t.mock.timers.tick(0);
  await settled();
  assert.equal(blends() - before, 1);
});

test("a part another page finished, or someone removed, is left alone", async (t) => {
  t.mock.timers.enable({ apis: ["setTimeout"] });
  const before = blends();
  const said = [];
  const theirs = { status: "blending", parent: 10, by: "id:bob", path: "parts/x.jpg", part: { mask: "m" } };
  await studio.change([...studio.rows, row(71, theirs), row(72, theirs)]);
  finishParts(ME, (e) => said.push(e.message));
  await studio.change(as(71, { status: "ready" }).filter((p) => p.id !== 72));
  t.mock.timers.tick(12_000);
  await settled();
  assert.deepEqual([blends() - before, said], [0, []]);
});
