// The inbox app in Blood beside templates/inbox/app.mjs.   side_by_side.mjs INBOX.wasm
import assert from "node:assert/strict";
import { Dice, proof } from "../../app/test/lab/proof.mjs";

const delivery = (payload, source = "github") => ({ record: { seq: 1, principal: "npub1self", body: { source, payload } } });
const page = (body, status = 200) => () => ({ value: { status, headers: { "Content-Type": "text/html" }, body } });
const run = (p, input, steps) => p.job("ingest", input, { via: "channel" }, steps);
const newest = async (p) => (await p.op("list")).result.items[0];

await proof("inbox", process.argv[2], {
  "a delivery becomes a line": async (p) => {
    assert.deepEqual((await run(p, delivery({ text: "a push" }))).ok, { done: true, output: { id: 1 } });
    assert.equal((await newest(p)).text, "a push");
    await run(p, delivery("plain words"));
    await run(p, delivery({ b: [1, "é\u2028"], a: { c: null } }, 5));
    assert.equal((await newest(p)).text, '{"b":[1,"é\u2028"],"a":{"c":null}}');
    for (const payload of [null, 5, true, [], [1, [2]], { text: null, x: 1 }, ""]) await run(p, delivery(payload));
    for (const source of [null, { a: 1 }, [1, null, [2, "x"]], true, 1.5, "x".repeat(300)]) await run(p, delivery("x", source));
  },
  "a url becomes its page's title": async (p) => {
    const url = "https://example.com/a";
    const titles = ["<html><title>A page</title>", "<TITLE lang=en>\n Up \n</TITLE>", "<title></title>", "<title>a<b></title>", "<title>x</title >", "<titles>odd</title>", "no title", "", "<title", "<title>", "<title>a", "<title><title>second</title>", "<title a=\"<\">q</title>", "é<title>İ é ß</title>"];
    for (const t of titles) await run(p, delivery({ url, text: "unused" }), page(t, 200));
    await run(p, delivery({ url }), page("<title>gone</title>", 404));
    assert.equal((await newest(p)).text, "gone (404)");
    assert.deepEqual((await run(p, delivery({ url }), () => ({ error: "the site is down" }))).ok, { failed: "StepError: the site is down" });
  },
  "a delivery without words it can use fails alike": async (p) => {
    assert.deepEqual((await run(p, delivery({ text: 5 }))).ok, { failed: "TypeError: text.slice is not a function" });
    assert.deepEqual((await run(p, delivery(undefined))).ok, { failed: "TypeError: Cannot read properties of undefined (reading 'slice')" });
  },
  "long words are cut as JavaScript cuts them": async (p) => {
    await run(p, delivery("é".repeat(3000), "s".repeat(201)));
    await run(p, delivery("😀".repeat(1500)));
    assert.equal((await newest(p)).text.length, 2000);
  },
  "any deliveries at all": async (p) => {
    const dice = new Dice(2);
    for (let i = 0; i < 400; i++) {
      const payload = dice.yes(0.3) ? { url: `https://e.com/${i}` } : dice.json(3);
      await run(p, delivery(payload, dice.yes() ? dice.text(30) : dice.json(1)), page(dice.text(20) + dice.of(["<title>", "<Title >", "<title"]) + dice.text(30) + dice.of(["</title>", "</TITLE>", ""]), dice.of([200, 404])));
      if (dice.yes(0.2)) await p.op("list");
    }
  },
});
