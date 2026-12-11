import { test } from "node:test";
import assert from "node:assert/strict";
import { calendarSetup } from "../shell/calendar-setup.js";
import { calendarConnections } from "../../templates/calendar/src/connections.mjs";

class Element {
  constructor(tag, className, textContent) {
    Object.assign(this, { tag, className, textContent, dataset: {}, children: [] });
  }
  append(...nodes) { this.children.push(...nodes); }
  prepend(node) { this.children.unshift(node); }
  replaceChildren(...nodes) { this.children = nodes; }
  setAttribute(k, v) { this[k] = v; }
  contains(n) { return this === n || this.children.some((c) => c.contains(n)); }
  querySelectorAll(tag) { return [...(this.tag === tag ? [this] : []), ...this.children.flatMap((c) => c.querySelectorAll(tag))]; }
  addEventListener() {}
  showModal() { this.open = true; }
  close() { this.open = false; }
}
const draw = (...a) => new Element(...a);
const settle = () => new Promise((resolve) => setImmediate(resolve));

for (const recipe of calendarConnections) {
  test(recipe.label + " waits for approval, retries the same app, and uses the account chosen", async (t) => {
    const doc = globalThis.document;
    globalThis.document = { body: draw("body"), createElementNS: (_, tag) => draw(tag) };
    t.after(() => { globalThis.document = doc; });
    const writes = [];
    let added;
    const api = async (method, url, body) => {
      if (method === "GET") return { providers: [{ provider: recipe.provider, kind: "connection", accounts: [
        { id: "old", state: "connected", disconnecting: true },
        { id: "personal", state: "connected" },
        { id: "work", state: "connected", approval: "shown" },
      ] }] };
      writes.push({ method, url, body });
      if (method === "POST") return { name: "cal--abc", npub: "selected-life" };
      if (writes.length === 2) throw new Error("Try again");
    };
    const sheet = calendarSetup({ el: draw, api, onAdded: (app) => { added = app; } });
    await settle();
    const buttons = () => sheet.querySelectorAll("button");
    buttons().find((b) => b.dataset.provider === recipe.provider).onclick();
    assert.deepEqual(buttons().filter((b) => b.className === "primary").map((b) => b["aria-label"]), ["Allow personal", "Allow work"]);
    assert.deepEqual(writes, []);
    const allow = buttons().find((b) => b["aria-label"] === "Allow work");
    await Promise.all([allow.onclick(), allow.onclick()]);
    assert.equal(sheet.open, true);
    assert.equal(added, undefined);
    await allow.onclick();
    assert.equal(added, "cal--abc");
    assert.equal(sheet.open, false);
    assert.deepEqual(writes.map((w) => w.method), ["POST", "PUT", "PUT"]);
    assert.equal(writes[0].body.visibility, "members");
    assert.equal(writes[0].body.template, recipe.template);
    assert.equal(writes[1].url, "/api/connections/" + recipe.provider + "/apps/cal--abc");
    assert.deepEqual(writes[1].body, { key: recipe.key, account: "work", approval: "shown", life: "selected-life" });
    assert.deepEqual(writes[1], writes[2]);
  });
}

test("switching a single account requires a fresh Allow and reuses the private app", async (t) => {
  const doc = globalThis.document;
  globalThis.document = { body: draw("body"), createElementNS: (_, tag) => draw(tag) };
  t.after(() => { globalThis.document = doc; });
  const recipe = calendarConnections[0];
  const approvals = [];
  let made = 0;
  const api = async (method, url, body) => {
    if (method === "GET") {
      const account = approvals.length ? "work" : "personal";
      return { providers: [{ provider: recipe.provider, kind: "connection", account, approval: account, state: "connected" }] };
    }
    if (method === "POST") { made++; return { name: "cal--abc", npub: "life" }; }
    approvals.push(body.approval);
    if (approvals.length === 1) throw Object.assign(new Error("Connection changed"), { status: 409 });
  };
  const sheet = calendarSetup({ el: draw, api, onAdded() {} });
  await settle();
  const press = (label) => sheet.querySelectorAll("button").find((b) => b["aria-label"] === label).onclick();
  sheet.querySelectorAll("button").find((b) => b.dataset.provider === recipe.provider).onclick();
  await press("Allow personal");
  assert.equal(sheet.open, true);
  assert.deepEqual(approvals, ["personal"]);
  await press("Allow work");
  assert.deepEqual(approvals, ["personal", "work"]);
  assert.equal(made, 1);
  assert.equal(sheet.open, false);
});
