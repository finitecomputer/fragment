// The studio's app (templates/studio/app.mjs) against an in-memory SQLite
// (as a Durable Object's) and a job whose steps are recorded, and its
// page's geometry (site/area.js), which needs no page. Valid: a picture
// from words, one changed whole, a painted part blended, an upload, a
// crop. Invalid: a picture not there, not ready, a part outside it.
// Refusals: a model's no is the picture's, kept where it would be. Replay
// and races: a second page's blend, a picture removed while it is drawn.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { register } from "node:module";
import { DatabaseSync } from "node:sqlite";

const BASE = `export class DurableObject {
  constructor(ctx, env) { this.ctx = ctx; this.env = env; }
}`;
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "cloudflare:workers") return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(BASE))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));
const TEMPLATE = new URL("../../../templates/studio/", import.meta.url);
const { App, PAGE } = await import(new URL("app.mjs", TEMPLATE).href);
// the page's module, read as one: its folder is a site's, with no package
const area = await import("data:text/javascript," + encodeURIComponent(readFileSync(new URL("site/area.js", TEMPLATE), "utf8")));

const WHO = { principal: "id:ann", role: "editor" };
const SHA = "a".repeat(64);
const MASK = "data:image/png;base64,iVBORw0KGgoAAAA=";

function storage() {
  const db = new DatabaseSync(":memory:");
  return {
    exec(q, ...args) {
      const st = db.prepare(q);
      const rows = st.columns().length ? st.all(...args) : (st.run(...args), []);
      return { toArray: () => rows, one: () => rows[0] };
    },
  };
}

// A studio, its files at main, and what its jobs asked for. `on.image` and
// `on.write` run in place of a step: they may refuse it.
function studio(on = {}) {
  const app = new App({ storage: { sql: storage() } }, {});
  const files = new Map();
  const drawn = [];
  let commits = 0;
  const kept = (path, what) => {
    commits += 1;
    files.set(path, what);
    return { path, commit: `c${commits}` };
  };
  const call = { ...WHO, files: { remove: (path) => files.delete(path) } };
  const job = {
    call: async (op, input) => app[op](input, call),
    ai: {
      async image(ask) {
        drawn.push(ask);
        await on.image?.(ask);
        return { ...kept(ask.path, ask), width: 1184, height: 880 };
      },
    },
    files: {
      async write(path, data) {
        await on.write?.(path, data);
        return kept(path, data);
      },
      remove: async (path) => files.delete(path),
    },
  };
  const run = (op, input) => app[op](input, job);
  return { app, files, drawn, run, call, all: () => app.pictures({}).pictures };
}

test("words become a picture: its row, its file, and who asked", async () => {
  const s = studio();
  assert.deepEqual(await s.run("create", { prompt: "a fern", shape: "4:3" }), { id: 1, status: "ready", path: "pictures/1.jpg" });
  assert.deepEqual(s.drawn, [{ prompt: "a fern", aspect_ratio: "4:3", path: "pictures/1.jpg" }]);
  const [{ at, ...picture }] = s.all();
  assert.deepEqual(picture, { id: 1, kind: "create", prompt: "a fern", shape: "4:3", status: "ready", v: "c1", path: "pictures/1.jpg", width: 1184, height: 880, by: "id:ann" });
  assert.ok(Date.now() - at < 60_000);
  await s.run("create", { prompt: "a fern" });
  assert.equal(s.drawn[1].aspect_ratio, "1:1", "a square unless a shape is named");
});

test("a change is a new picture made from the one named, which stays", async () => {
  const s = studio();
  await s.run("create", { prompt: "a fern" });
  assert.deepEqual(await s.run("edit", { id: 1, prompt: "at dusk" }), { id: 2, status: "ready", path: "pictures/2.jpg" });
  assert.deepEqual(s.drawn[1], { prompt: "at dusk", images: ["pictures/1.jpg"], path: "pictures/2.jpg" });
  assert.deepEqual(s.all().map((p) => [p.id, p.kind, p.parent]), [[2, "edit", 1], [1, "create", undefined]]);
  assert.deepEqual([...s.files.keys()], ["pictures/1.jpg", "pictures/2.jpg"]);
});

const PART = { sha256: SHA, x: 10, y: 20, width: 300, height: 200, mask: MASK };

test("a painted part waits for a page to blend it, at its whole picture's size", async () => {
  const s = studio();
  await s.run("add", { sha256: SHA, width: 2000, height: 1500 });
  assert.deepEqual(await s.run("edit", { id: 1, prompt: "a blue cup", part: PART }), { id: 2, status: "blending", path: "parts/2.jpg" });
  const [asked] = s.drawn;
  assert.deepEqual(asked.images, [{ sha256: SHA }], "only the part goes to the model");
  assert.match(asked.prompt, /flat magenta area with: a blue cup\./);
  const { sha256, ...where } = PART;
  assert.deepEqual(s.app.picture({ id: 2 }).part, where);
  assert.deepEqual([s.all()[0].width, s.all()[0].height, s.all()[0].part], [2000, 1500, undefined]);
  assert.deepEqual(await s.run("blend", { id: 2, sha256: "b".repeat(64) }), { id: 2, status: "ready", path: "pictures/2.jpg" });
  assert.deepEqual(s.files.get("pictures/2.jpg"), { sha256: "b".repeat(64) });
  assert.deepEqual([...s.files.keys()], ["pictures/1.jpg", "pictures/2.jpg"], "its part goes once it is whole");
  const done = s.app.picture({ id: 2 });
  assert.deepEqual([done.status, done.kind, done.part, done.v], ["ready", "part", undefined, "c3"]);
  // another page's, later: nothing is written again
  assert.deepEqual(await s.run("blend", { id: 2, sha256: SHA }), { id: 2, status: "ready" });
  assert.equal(s.app.picture({ id: 2 }).v, "c3");
});

test("two pages may blend one part at once: neither is answered with the other's whole picture", async () => {
  let other = null;
  const s = studio({
    // another page's blend, whole, between this one's check and its write
    write: async (path, { sha256 }) => {
      if (!other || sha256 !== SHA || path !== "pictures/2.jpg") return;
      const theirs = other;
      other = null;
      await theirs();
    },
  });
  await s.run("add", { sha256: SHA, width: 2000, height: 1500 });
  await s.run("edit", { id: 1, prompt: "a blue cup", part: PART });
  assert.equal(s.app.picture({ id: 2 }).path, "parts/2.jpg", "what a page blends");
  other = () => s.run("blend", { id: 2, sha256: "b".repeat(64) });
  assert.equal((await s.run("blend", { id: 2, sha256: SHA })).status, "ready");
  const done = s.app.picture({ id: 2 });
  assert.deepEqual([done.status, done.path, done.width, done.part], ["ready", "pictures/2.jpg", 2000, undefined]);
  assert.deepEqual([...s.files.keys()], ["pictures/1.jpg", "pictures/2.jpg"]);
});

test("a part removed before it is blended leaves no file", async () => {
  const s = studio();
  await s.run("add", { sha256: SHA, width: 2000, height: 1500 });
  await s.run("edit", { id: 1, part: PART });
  s.app.remove({ id: 2 }, s.call);
  assert.deepEqual([...s.files.keys()], ["pictures/1.jpg"]);
});

test("tried again, a picture takes the failed one's place, or leaves it", async () => {
  let no = true;
  const s = studio({ image: () => no && Promise.reject(new Error("no credit left")) });
  await s.run("add", { sha256: SHA, width: 800, height: 600 });
  await s.run("edit", { id: 1, prompt: "at dusk" });
  no = false;
  s.app.remove({ id: 1 }, s.call);
  await assert.rejects(s.run("edit", { id: 1, prompt: "at dusk", instead: 2 }), /No picture 1/);
  assert.deepEqual(s.all().map((p) => [p.id, p.prompt, p.status]), [[2, "at dusk", "failed"]], "its words are not lost");
  await s.run("create", { prompt: "a fern", instead: 2 });
  assert.deepEqual(s.all().map((p) => [p.id, p.status]), [[3, "ready"]]);
  const drawn = s.drawn.length;
  await assert.rejects(s.run("create", { prompt: "a fern", instead: 2 }), /not one to try again/, "asked twice");
  await assert.rejects(s.run("create", { prompt: "a moss", instead: 3 }), /not one to try again/, "one that is ready");
  const { id } = s.app.begin({ kind: "create", prompt: "a moss" }, WHO);
  await assert.rejects(s.run("create", { prompt: "a moss", instead: id }), /not one to try again/, "one still drawing");
  assert.equal(s.drawn.length, drawn, "nothing is bought");
  s.app.ctx.storage.sql.exec("UPDATE pictures SET at = at - 600000 WHERE id = ?", id);
  await s.run("create", { prompt: "a moss", instead: id });
  assert.deepEqual(s.all().map((p) => p.id), [5, 3], "one whose drawing is long lost");
});

test("a part with no words is erased", async () => {
  const s = studio();
  await s.run("create", { prompt: "a fern" });
  await s.run("edit", { id: 1, part: PART });
  assert.match(s.drawn[1].prompt, /^Remove the flat magenta area/);
  assert.deepEqual([s.all()[0].kind, s.all()[0].prompt], ["erase", undefined]);
});

test("an upload and a crop are kept as files, a crop with what it is of", async () => {
  const s = studio();
  await s.run("add", { sha256: SHA, width: 800, height: 600 });
  await s.run("add", { sha256: SHA, width: 400, height: 400, parent: 1 });
  assert.deepEqual(s.all().map((p) => [p.kind, p.parent, p.width, p.height]), [["crop", 1, 400, 400], ["upload", undefined, 800, 600]]);
  assert.equal(s.drawn.length, 0, "no model is asked");
});

test("what a model or a file refuses is the picture's, said where it would be", async () => {
  const s = studio({ image: () => Promise.reject(new Error("budget_used_up: no credit left")), write: () => Promise.reject(new Error("no such blob")) });
  assert.deepEqual(await s.run("create", { prompt: "a fern" }), { id: 1, status: "failed", why: "budget_used_up: no credit left" });
  assert.equal((await s.run("add", { sha256: SHA, width: 8, height: 8 })).status, "failed");
  assert.deepEqual(s.all().map((p) => [p.status, p.why, p.path]), [["failed", "no such blob", undefined], ["failed", "budget_used_up: no credit left", undefined]]);
  await assert.rejects(s.run("edit", { id: 1, prompt: "at dusk" }), /isn't finished/, "nothing to change");
});

test("what no schema says is refused before a picture is begun", async () => {
  const s = studio();
  await s.run("create", { prompt: "a fern" });
  await assert.rejects(s.run("edit", { id: 9, prompt: "x" }), /No picture 9/);
  await assert.rejects(s.run("edit", { id: 1 }), /what to change/);
  await assert.rejects(s.run("edit", { id: 1, part: { ...PART, sha256: "Z".repeat(64) } }), /sha256/);
  for (const mask of ["x", "data:image/png;base64,AAAA", MASK.replace("png", "svg+xml"), `${MASK}"`]) {
    await assert.rejects(s.run("edit", { id: 1, part: { ...PART, mask } }), /mask is a PNG/, mask);
  }
  assert.equal(s.drawn.length, 1, "nothing is bought");
  await assert.rejects(s.run("edit", { id: 1, part: { ...PART, x: 1000 } }), /inside its picture/);
  await assert.rejects(s.run("add", { sha256: SHA, width: 8, height: 8, parent: 9 }), /No picture 9/);
  assert.equal(s.all().length, 1);
});

test("a picture removed is gone with its file; one still being drawn from is not", async () => {
  const s = studio();
  await s.run("create", { prompt: "a fern" });
  const { id } = s.app.begin({ kind: "edit", parent: 1, prompt: "at dusk" }, WHO);
  assert.throws(() => s.app.remove({ id: 1 }, s.call), /being made from this one/);
  s.app.settle({ id, status: "failed", why: "no" });
  assert.deepEqual(s.app.remove({ id: 1 }, s.call), { removed: 1 });
  assert.deepEqual(s.app.remove({ id: 1 }, s.call), { removed: 0 });
  assert.deepEqual([...s.files.keys()], []);
  assert.deepEqual(s.all().map((p) => p.id), [2], "what was made from it stays");
});

test("a picture removed while it is drawn leaves no file", async () => {
  const s = studio({ image: () => s.app.remove({ id: 1 }, s.call) });
  assert.deepEqual(await s.run("create", { prompt: "a fern" }), { id: 1, status: "removed" });
  assert.deepEqual([...s.files.keys()], []);
});

test("a failure never undoes a picture that is ready", async () => {
  const s = studio();
  await s.run("create", { prompt: "a fern" });
  assert.deepEqual(s.app.settle({ id: 1, status: "failed", why: "late" }), { gone: false });
  assert.deepEqual([s.all()[0].status, s.all()[0].why], ["ready", undefined]);
});

test("the gallery is read a page at a time, the newest first", async () => {
  const s = studio();
  for (let i = 0; i < PAGE + 3; i++) s.app.begin({ kind: "create", prompt: `take ${i}` }, WHO);
  const first = s.app.pictures({});
  assert.deepEqual([first.pictures.length, first.pictures[0].id, first.more], [PAGE, PAGE + 3, true]);
  const rest = s.app.pictures({ before: first.pictures.at(-1).id });
  assert.deepEqual([rest.pictures.map((p) => p.id), rest.more], [[3, 2, 1], false]);
  assert.equal(s.app.pictures({ limit: 2 }).pictures.length, 2);
});

test("a picture is made to fit, and never larger", () => {
  assert.deepEqual(area.fitted(4000, 3000, 2560), { width: 2560, height: 1920 });
  assert.deepEqual(area.fitted(300, 200, 511), { width: 300, height: 200 });
  assert.deepEqual(area.fitted(5000, 2, 500), { width: 500, height: 1 });
});

test("the box around a painted spot holds it, with room, inside the picture", () => {
  const spot = (size, ...points) => [{ size, points }];
  for (const [strokes, w, h] of [
    [spot(40, [500, 400]), 1200, 900],
    [spot(80, [10, 10], [60, 30]), 1200, 900],
    [spot(30, [0, 890], [1199, 899]), 1200, 900],
    [[...spot(20, [100, 100]), ...spot(20, [1100, 800])], 1200, 900],
    [spot(900, [600, 450]), 1200, 900],
    [spot(4, [5, 5]), 20, 2000],
  ]) {
    const box = area.boxAround(strokes, w, h);
    assert.ok(Object.values(box).every(Number.isInteger), JSON.stringify(box));
    assert.ok(box.x >= 0 && box.y >= 0 && box.x + box.width <= w && box.y + box.height <= h, JSON.stringify(box));
    for (const { size, points } of strokes) {
      for (const [x, y] of points) {
        const within = (at, from, long, most) => Math.max(0, at - size / 2) >= from - 1 && Math.min(most, at + size / 2) <= from + long + 1;
        assert.ok(within(x, box.x, box.width, w) && within(y, box.y, box.height, h), `${x},${y} in ${JSON.stringify(box)}`);
      }
    }
  }
  const small = area.boxAround(spot(40, [500, 400]), 1200, 900);
  assert.ok(small.width >= 270 && small.height >= 270, "a small spot is given room");
});

test("a crop stays in its picture, at its shape", () => {
  const inside = (b, w, h) => b.x >= -1e-9 && b.y >= -1e-9 && b.x + b.width <= w + 1e-9 && b.y + b.height <= h + 1e-9;
  assert.deepEqual(area.cropAt(null, 1200, 900), { x: 0, y: 0, width: 1200, height: 900 });
  assert.deepEqual(area.cropAt(1, 1200, 900), { x: 150, y: 0, width: 900, height: 900 });
  const square = { x: 100, y: 100, width: 300, height: 300 };
  assert.deepEqual(area.moved(square, -500, 900, 1200, 900), { x: 0, y: 600, width: 300, height: 300 });
  for (const right of [true, false]) {
    for (const bottom of [true, false]) {
      for (const [x, y] of [[-50, -50], [5000, 5000], [240, 250], [700, 20]]) {
        for (const ratio of [null, 1, 16 / 9, 9 / 16]) {
          const from = ratio ? { x: 300, y: 300, width: 200, height: 200 / ratio } : square;
          const b = area.resized(from, { right, bottom }, x, y, ratio, 1200, 900);
          assert.ok(inside(b, 1200, 900), JSON.stringify([right, bottom, x, y, ratio, b]));
          assert.ok(!ratio || Math.abs(b.width / b.height - ratio) < 1e-6, "its shape is kept");
          // the corner opposite the one dragged is still
          assert.ok(Math.abs((right ? b.x : b.x + b.width) - (right ? from.x : from.x + from.width)) < 1e-6);
          assert.ok(Math.abs((bottom ? b.y : b.y + b.height) - (bottom ? from.y : from.y + from.height)) < 1e-6);
        }
      }
    }
  }
  assert.deepEqual(area.whole({ x: -0.4, y: 899.8, width: 1200.4, height: 0.2 }, 1200, 900), { x: 0, y: 899, width: 1200, height: 1 });
});
