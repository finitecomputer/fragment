// The todo app in Blood beside templates/todo/app.mjs.   side_by_side.mjs TODO.wasm
import assert from "node:assert/strict";
import { Dice, proof, refused } from "../../app/test/lab/proof.mjs";

await proof("todo", process.argv[2], {
  "the list as its page uses it": async (p) => {
    assert.deepEqual((await p.op("add", { text: "milk" })).result, { id: 1 });
    await p.op("add", { text: "eggs ❤️" }, { principal: "anon:00", role: "viewer" });
    assert.deepEqual((await p.op("toggle", { id: 1 })).effects, [{ channel: "activity", kind: "message", body: { did: "finished", id: 1, text: "milk", by: "npub1owner" } }]);
    await p.op("toggle", { id: 1 });
    await p.op("toggle", { id: 2 });
    assert.deepEqual((await p.op("list")).result.todos, [{ id: 1, text: "milk", done: false }, { id: 2, text: "eggs ❤️", done: true }]);
    refused(await p.op("toggle", { id: 9 }), "Error: no todo 9");
    refused(await p.op("remove", { id: 9 }), "Error: no todo 9");
    await p.op("remove", { id: 2 });
  },
  // crates/e2e/src/lanes/author.rs, "todo-cap"
  "it lists its newest 500, oldest first": async (p) => {
    for (let i = 1; i <= 501; i++) await p.op("add", { text: `todo ${i}` });
    const texts = (await p.op("list")).result.todos.map((t) => t.text);
    assert.deepEqual([texts.length, texts[0], texts.at(-1)], [500, "todo 2", "todo 501"]);
  },
  "a replay, and an id used for another input": async (p) => {
    await p.op("add", { text: "one" }, {}, { id: "a1" });
    assert.equal((await p.op("add", { text: "one" }, {}, { id: "a1" })).replayed, true);
    assert.equal((await p.op("add", { text: "two" }, {}, { id: "a1" })).error, "conflicting_body");
  },
  "any calls at all": async (p) => {
    const dice = new Dice(1);
    for (let i = 0; i < 1500; i++) {
      const who = { principal: dice.of(["npub1a", "npub1b", "anon:7"]) };
      const id = 1 + dice.int(60);
      const [op, input] = dice.of([["add", { text: dice.text(200) || "x" }], ["add", { text: dice.text(200) || "x" }], ["toggle", { id }], ["remove", { id }], ["toggle", { id }], ["list", {}]]);
      await p.op(op, input, who);
    }
  },
});
