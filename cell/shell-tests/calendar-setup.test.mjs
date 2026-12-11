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
        { id: "work", state: "connected" },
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
    assert.deepEqual(writes[1].body, { key: recipe.key, account: "work", life: "selected-life" });
    assert.deepEqual(writes[1], writes[2]);
  });
}
