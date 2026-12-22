// The connectors' question module (templates/simplex/applib/question.mjs,
// every connector's: blessed.rs `every_connector_tells_one_way`)
// against the cases the bridge's own SimpleX wording is held to
// (images/bridge/src/questions.json, driver.rs
// `a_question_is_worded_as_every_door_words_it`): one way for every door.
import { test } from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { asked, buttoned } from "../../../templates/simplex/applib/question.mjs";

const { cases } = JSON.parse(readFileSync(new URL("../../../images/bridge/src/questions.json", import.meta.url), "utf8"));

test("a question is worded as every door words it", () => {
  assert.ok(cases.length >= 8, `${cases.length} cases`);
  for (const c of cases) assert.equal(asked(c.body), c.said, c.of);
});

test("a door that shows buttons words it with the options its owner presses", () => {
  for (const c of cases) assert.deepEqual(buttoned(c.body), c.buttoned, c.of);
});

test("an option a button can't carry is no button", () => {
  const body = { kind: "turn.prompt", turn: "t1", prompt: "p", text: "Which?", asks: "npub1owner", options: [{ id: "has space", label: "A" }, { id: "b", label: "" }, { id: "c" }, { id: "d", label: "D" }] };
  assert.deepEqual(buttoned(body), { text: "Which?", buttons: [{ id: "d", label: "D" }] });
});

test("what is no card is no question", () => {
  for (const body of [undefined, null, "turn.prompt", 7, [], { kind: "message", text: "hi" }]) {
    assert.equal(asked(body), null, JSON.stringify(body));
    assert.equal(buttoned(body), null, JSON.stringify(body));
  }
});
