// cell/shell/app-ownership.js, an app's Ownership dialog (FIN-222): a
// refusal says why in the platform's words, since trying again changes
// nothing (an org with no credit of its own, say); only a fault or a
// dropped connection says Try again. The real `ownership`, its page faked;
// and `movesInto`, which decides whether Apps offers Ownership at all.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { movesInto, ownership } from "../shell/app-ownership.js";

class Node {
  constructor(tag, cls, text) {
    Object.assign(this, { tag, className: cls ?? "", textContent: text ?? "", children: [], dataset: {}, hidden: false, disabled: false, open: false, attrs: {}, parent: null });
  }
  append(...c) {
    for (const n of c) n.parent = this;
    this.children.push(...c);
  }
  replaceChildren(...c) {
    this.children = [];
    this.append(...c);
  }
  insertBefore(n, before) {
    n.parent = this;
    this.children.splice(this.children.indexOf(before), 0, n);
  }
  remove() {
    if (this.parent) this.parent.children = this.parent.children.filter((n) => n !== this);
  }
  setAttribute(k, v) {
    this.attrs[k] = v;
  }
  focus() {}
  showModal() {
    this.open = true;
  }
  close() {
    this.open = false;
    this.onclose?.();
  }
}
const walk = (n) => [n, ...n.children.flatMap(walk)];
const settle = async () => {
  for (let i = 0; i < 5; i++) await new Promise((r) => setTimeout(r, 0));
};

// A person's own app, the org they could move it into, and the move's
// answer as `fails` gives it.
async function moveRefused(fails) {
  const body = new Node("body");
  globalThis.document = { body };
  const api = async (method) => {
    if (method === "GET") return { owner: { kind: "person", id: "npub1me" }, yourOrg: { id: "org-1", name: "Acme" } };
    throw fails;
  };
  const open = ownership({ el: (tag, cls, text) => new Node(tag, cls, text), api }, { name: "trip", title: "Trip planner" }, () => {});
  await open.onclick();
  await settle();
  const dialog = body.children[0];
  const form = dialog.children[0];
  assert.equal(walk(form).find((n) => n.tag === "h2").textContent, "Move “Trip planner” to Acme?");
  await form.onsubmit({ preventDefault() {} });
  await settle();
  const error = walk(form).find((n) => n.className === "form-error");
  return { shown: !error.hidden, said: error.textContent, open: dialog.open };
}

test("a refusal says why in the platform's words, and the dialog stays open", async () => {
  const why = "Your org can't pay for this app yet: an org pays from credit of its own, which Finite adds. Nothing moved.";
  const refused = Object.assign(new Error(why), { status: 402, code: "budget_used_up", reason: null });
  assert.deepEqual(await moveRefused(refused), { shown: true, said: why, open: true });
});

test("a fault, a gateway's page or a dropped connection says Try again", async () => {
  const again = "Couldn’t change ownership. Try again.";
  const fault = Object.assign(new Error("the registry did not answer"), { status: 500, code: "internal" });
  assert.equal((await moveRefused(fault)).said, again);
  // a 4xx that is not the platform's JSON (no `error`): its status text says nothing
  const gateway = Object.assign(new Error("Payment Required"), { status: 402, code: undefined });
  assert.equal((await moveRefused(gateway)).said, again);
  assert.equal((await moveRefused(new TypeError("Failed to fetch"))).said, again);
});

test("Ownership is offered only into an org with someone else in it that takes apps now (GET /api/seat)", () => {
  const org = { id: "org-1", name: "Acme" };
  // someone else in it, and it takes apps: theirs could move there
  assert.deepEqual(movesInto({ alone: false, org }), org);
  assert.deepEqual(movesInto({ alone: false, seat: { org }, org: { id: "other" } }), org, "their seat's org first");
  // alone in it, or no seat answer at all: nowhere to move one
  assert.equal(movesInto({ alone: true, org }), null);
  assert.equal(movesInto(null), null);
  // it takes no app now (no credit of its own): no Ownership, so never a
  // Move to be refused, nor a dialog to say so
  const why = "An org pays for its apps from credit of its own, which Finite adds, and yours has none right now.";
  assert.equal(movesInto({ alone: false, org, cantMove: why }), null);
});
