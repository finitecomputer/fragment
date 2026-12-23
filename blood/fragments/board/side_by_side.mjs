// The board app in Blood beside templates/board/app.mjs.   side_by_side.mjs BOARD.wasm
// The repo's own tests of it (crates/templates/tests/board_app.test.mjs) run
// on the Blood app as they are: app/test/as_blood.
import assert from "node:assert/strict";
import { Dice, anyCalls, proof, refused } from "../../app/test/lab/proof.mjs";

const put = (p, input) => p.op("put_frame", input, { agent: "npub1agent" });
const ids = ["home", "a", "b-2", "x".repeat(48), "-a", "Home", "a/b", "é", "0"];
const files = ["index.html", "a.HTM", "p/q.html", "a.png", "b.JPEG", "deep/er/x.svg", "../up.html", ".hidden.html", "a//b.html", "/a.html", "a.html/", "page.txt", "x.html.txt", "a b.html", "é.png", "f.gif", ".png"];

await proof("board", process.argv[2], {
  "frames put, put again, and taken off": async (p) => {
    for (const size of ["desktop", "tablet", "mobile"]) await put(p, { id: `home-${size}`, kind: "html", label: " Home\u3000 page ", size });
    await put(p, { id: "wide", kind: "html", label: "Wide", width: 1920 });
    await put(p, { id: "shot", kind: "image", label: "Shot", file: "shot.png", width: 1440, x: -10, y: 20 });
    assert.deepEqual((await put(p, { id: "wide", kind: "html", label: "Wide", size: "mobile" })).result, { id: "wide", rev: 6, created: false });
    await p.op("remove_frame", { id: "shot" });
    assert.deepEqual((await p.op("remove_frame", { id: "shot" })).result, { removed: 0 });
    assert.equal((await p.op("frames")).result.frames.length, 4);
  },
  "a board is full at 48": async (p) => {
    for (let i = 0; i < 48; i++) await put(p, { id: `f${i}`, kind: "html", label: `F${i}` });
    refused(await put(p, { id: "more", kind: "html", label: "x" }), "Error: A board holds 48 frames: remove one first.");
    await put(p, { id: "f3", kind: "html", label: "again" });
  },
  "a caller the platform would never name": async (p) => {
    for (const who of [{ principal: "" }, { principal: "é".repeat(64) }, { principal: "😀".repeat(33) }, { agent: "x".repeat(65) }]) await p.op("put_frame", { id: "a", kind: "html", label: "x" }, who);
    // a row over its bytes: a label of characters JSON writes as six
    await put(p, { id: "a", kind: "html", label: "\u0001".repeat(80), file: `${"a".repeat(195)}.html` });
    await p.op("put_frame", { id: "b", kind: "html", label: "日".repeat(80), file: `${"a".repeat(195)}.html` }, { principal: "\u0001".repeat(64), agent: "\u0002".repeat(64) });
    await p.op("put_frame", { id: "c", kind: "html", label: "\u0001".repeat(80), file: `${"a".repeat(195)}.html` }, { principal: "\u0001".repeat(64), agent: "\u0002".repeat(64) });
  },
  "a frame's route": async (p) => {
    await p.worlds({ files: { "frames/home/index.html": "<p>", "frames/a/p/q.html": "x" } });
    await put(p, { id: "home", kind: "html", label: "x" });
    await put(p, { id: "a", kind: "html", label: "x", file: "p/q.html" });
    await put(p, { id: "early", kind: "html", label: "x" });
    assert.equal((await p.route("https://b.example/frames/a?r=3#x", { redirect: "manual" })).headers.location, "/__file?path=frames%2Fa%2Fp%2Fq.html&v=c1");
    for (const path of ["/", "", "/frames/", "/frames/home", "/frames/home?", "/frames/none", "/frames/early", "/frames/Home", "/frames/home/", "/frames/home/index.html", "/x/../frames/home", "/frames/h%6fme", "/frames/é", `/frames/${"x".repeat(49)}`]) {
      await p.route(`https://b.example${path}`, { redirect: "manual" });
      await p.route(`https://b.example${path}`, { method: "POST", body: "x" });
      await p.route(`https://b.example${path}`, { method: "HEAD", redirect: "manual" });
    }
  },
  "any calls at all": async (p) => {
    const dice = new Dice(5);
    const hints = { id: () => dice.of(ids), file: () => dice.of(files), label: () => dice.of(["x", " ", dice.text(80) || "y"]), width: () => 240 + dice.int(100), height: () => 240 + dice.int(100) };
    console.log(await anyCalls(p, dice, 2500, { hints, weights: { put_frame: 6 } }));
  },
});
