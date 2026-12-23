// The calories app in Blood beside templates/calories/app.mjs.   side_by_side.mjs CALORIES.wasm
import assert from "node:assert/strict";
import { Dice, anyCalls, proof, refused } from "../../app/test/lab/proof.mjs";

const said = (text, principal = "npub1a") => ({ record: { seq: 1, principal, body: { text } } });
const model = (text) => (kind) => (kind === "ai.text" ? { value: { text, finish_reason: "stop" } } : { value: { seq: 3 } });
const heard = async (p, text, answer) => (await p.job("heard", said(text), { via: "channel" }, model(answer))).ok;

await proof("calories", process.argv[2], {
  "a person's own log": async (p) => {
    const [a, b] = [{ principal: "npub1a" }, { principal: "npub1b", role: "viewer" }];
    assert.deepEqual((await p.op("log_food", { who: "npub1a", food: "2 eggs", calories: 140 }, a)).result, { id: 1, food: "2 eggs", calories: 140 });
    await p.op("log_food", { who: "npub1b", food: "toast", calories: 80 }, a);
    assert.deepEqual((await p.op("today", {}, b)).result.total, 80);
    refused(await p.op("forget", { id: 1 }, b), "Error: no entry 1 of yours");
    await p.op("forget", { id: 1 }, a);
    p.at += 25 * 3600 * 1000;
    assert.deepEqual((await p.op("today", {}, b)).result, { entries: [], total: 0 });
    assert.deepEqual((await p.op("today", { since: 0 }, b)).result.total, 80);
  },
  "what someone said, read by a model": async (p) => {
    const eggs = '{"items": [{"food": " 2 eggs ", "calories": 139.5}, {"food": "toast", "calories": 80}]}';
    assert.deepEqual(await heard(p, "2 eggs and toast", `Here:\n${eggs} there`), { done: true, output: { logged: [{ food: "2 eggs", calories: 140 }, { food: "toast", calories: 80 }] } });
    const answers = ["", "{", "}", "}{", "{}", "[]", "none", '{"items": null}', '{"items": {}}', '{"items": "ab"}', '{"items": [null]}', '{"items": [1, "a", [], {}]}',
      '{"items": [{"food": "x", "calories": 5}, null]}', '{"items": [{"food": "", "calories": 5}, {"food": "\\ufeff", "calories": 5}, {"food": 5, "calories": 5}, {"food": "ok", "calories": "5"}]}',
      '{"items": [{"food": "big", "calories": 1e400}, {"food": "less", "calories": -3.5}, {"food": "more", "calories": 1e9}, {"food": "h", "calories": 0.5}, {"food": "q", "calories": 0.49}]}',
      `{"items": [${Array(12).fill('{"food": "one", "calories": 1}').join(",")}]}`, `{"items": [{"food": "${"é".repeat(300)}", "calories": 1}]}`, `${eggs}${eggs}`,
      '{"items": [], "items": [{"food": "twice", "calories": 2}]}', '{"items": [{"food": "\\u00e9\\n", "calories": 2.50}],}'];
    for (const a of answers) await heard(p, "x", a);
    for (const text of [undefined, 5, null, "", "é".repeat(700)]) await heard(p, text, eggs);
    assert.deepEqual((await p.job("heard", said("x"), {}, () => ({ error: "no model" }))).ok, { failed: "StepError: no model" });
  },
  "a day in a sentence": async (p) => {
    await p.job("summarize", {}, { principal: "npub1self" }, model("nothing"));
    await p.op("log_food", { who: "npub1self", food: "2 eggs", calories: 140 });
    await p.op("log_food", { who: "npub1self", food: "é, x", calories: 0 });
    assert.deepEqual((await p.job("summarize", {}, { principal: "npub1self" }, model("a light day"))).ok.output, { text: "a light day" });
  },
  "any calls at all": async (p) => {
    const dice = new Dice(3);
    const who = ["npub1a", "npub1b", "anon:1"].map((principal) => ({ principal }));
    console.log(await anyCalls(p, dice, 1500, { who, hints: { who: () => dice.of(who).principal, id: () => 1 + dice.int(300), since: () => p.at - dice.int(2e6) } }));
    for (let i = 0; i < 150; i++) {
      const items = Array.from({ length: dice.int(14) }, () => (dice.yes(0.9) ? { food: dice.yes(0.9) ? dice.text(30) : dice.json(1), calories: dice.yes(0.8) ? (dice.int(3000) - 100) / dice.of([1, 2, 3]) : dice.json(1) } : dice.json(1)));
      await heard(p, dice.text(100), dice.text(5) + JSON.stringify({ items }) + dice.text(5));
    }
  },
});
