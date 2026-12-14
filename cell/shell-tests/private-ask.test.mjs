// cell/shell/agent-settings.js `privateAsker`: New agent's New private
// agent asks the platform for the person's own invite at their home's door
// and goes there. One ask at a time, and its answer goes somewhere only
// while the dialog that asked is still asking: an answer that comes after
// the dialog was dismissed (Cancel, Escape) or its form submitted for
// another agent goes nowhere, since the door's next invite for the person
// replaces the one before (#1863 review). Each ask here is a promise the
// test answers: no time passes.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { privateAsker } from "../shell/agent-settings.js";

// asks the test answers, where it went, and what it said
function harness() {
  const asks = [];
  const went = [];
  const said = [];
  const asker = privateAsker(
    () => new Promise((resolve, reject) => asks.push({ resolve, reject })),
    (url) => went.push(url),
    (words) => said.push(words),
  );
  return { asks, went, said, asker };
}

test("pressed in a dialog still asking, the answer is where the browser goes, and it stays asked", async () => {
  const h = harness();
  const pressed = h.asker.press(() => true);
  assert.equal(h.asker.pending(), true);
  h.asks[0].resolve({ url: "https://h1.example/__door/invite/a" });
  await pressed;
  assert.deepEqual(h.went, ["https://h1.example/__door/invite/a"]);
  assert.equal(h.asker.pending(), true, "the page is leaving: no second ask");
});

test("pressed again while one is out, no second ask is made", async () => {
  const h = harness();
  const first = h.asker.press(() => true);
  const second = h.asker.press(() => true);
  assert.equal(h.asks.length, 1);
  h.asks[0].resolve({ url: "https://h1.example/__door/invite/a" });
  await Promise.all([first, second]);
  assert.deepEqual(h.went, ["https://h1.example/__door/invite/a"]);
});

test("dismissed before its answer, the answer goes nowhere, and a failure says nothing", async () => {
  const h = harness();
  const answered = h.asker.press(() => true);
  h.asker.drop();
  h.asks[0].resolve({ url: "https://h1.example/__door/invite/a" });
  await answered;
  assert.deepEqual(h.went, []);
  assert.equal(h.asker.pending(), false);
  const failed = h.asker.press(() => true);
  h.asker.drop();
  h.asks[1].reject(new Error("the home did not answer"));
  await failed;
  assert.deepEqual(h.said, []);
});

test("dismissed and asked again, only the new ask's answer is followed, whichever comes first", async () => {
  const h = harness();
  const old = h.asker.press(() => true);
  h.asker.drop();
  const fresh = h.asker.press(() => true);
  assert.equal(h.asks.length, 2, "reopened, the dialog asks afresh");
  h.asks[0].resolve({ url: "https://h1.example/__door/invite/dead" });
  await old;
  assert.deepEqual(h.went, [], "the replaced invite is never followed");
  assert.equal(h.asker.pending(), true, "the new ask is still out");
  h.asks[1].resolve({ url: "https://h1.example/__door/invite/live" });
  await fresh;
  assert.deepEqual(h.went, ["https://h1.example/__door/invite/live"]);
});

test("its form submitted for another agent meanwhile (not still asking), the answer goes nowhere and the next press asks", async () => {
  const h = harness();
  let asking = true;
  const pressed = h.asker.press(() => asking);
  asking = false;
  h.asks[0].resolve({ url: "https://h1.example/__door/invite/a" });
  await pressed;
  assert.deepEqual(h.went, []);
  assert.equal(h.asker.pending(), false);
});

test("a failure while still asking is said, and the next press asks again", async () => {
  const h = harness();
  const pressed = h.asker.press(() => true);
  h.asks[0].reject(new Error("this home's owner invites its people"));
  await pressed;
  assert.deepEqual(h.said, ["this home's owner invites its people"]);
  assert.equal(h.asker.pending(), false);
  h.asker.press(() => true);
  assert.equal(h.asks.length, 2);
});
