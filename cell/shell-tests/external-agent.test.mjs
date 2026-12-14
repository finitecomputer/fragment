import { test } from "node:test";
import assert from "node:assert/strict";
import { routineToken } from "../shell/cloud-bot.js";
import { createSettings } from "../shell/settings.js";

test("retrying external setup completes the same fragment after a partial failure", async () => {
  const name = "grok--abcd";
  let creates = 0;
  let writes = 0;
  const settings = createSettings({
    account: { person: () => ({ id: "owner" }) }, navigation: {}, notices: {}, sections: {}, agents: {},
    freeLabel: (label) => label, slug: (text) => text.toLowerCase(), load: async () => {},
    api: async (method, path) => {
      assert.equal(method, "POST");
      if (path === "/api/fragments") {
        creates++;
        return { name };
      }
      assert.equal(path, "/api/f/" + name + "/files");
      if (++writes === 1) throw new Error("offline");
    },
  });
  await assert.rejects(settings.newExternal({ name: "Grok" }), /offline/);
  assert.deepEqual(await settings.newExternal({ name: "Grok" }), { fragment: name, title: "Grok" });
  assert.equal(creates, 1);
  assert.equal(writes, 2);
});

test("a routine token can be pasted on its own or as the full header", () => {
  for (const input of ["example.value", "Bearer example.value", " Authorization: Bearer example.value ", "authorization: bearer example.value"]) {
    assert.equal(routineToken(input), "example.value");
  }
});
