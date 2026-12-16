// The shell alone draws the private mailbox approval over a chat.
import { test } from "node:test";
import assert from "node:assert/strict";
import { createAgentSettings } from "../shell/agent-settings.js";

const agent = "juniper--a1b2";
const chat = "juniper-chat--a1b2";
const address = "juniper@example.org";
const settings = { enabled: true, chat };
const message = {
  id: "123", address, sender: "alex@example.org", cc: ["pat@example.org"],
  subject: "A question", state: "draft", draft: "First line\n<plain text>",
};

function read(page) {
  const { mailReview } = createAgentSettings({
    seg: encodeURIComponent,
    titleOf: () => "Juniper",
    api: async (method, path) => {
      assert.equal(method, "GET");
      assert.equal(path, `/api/f/${agent}/mailbox?reviewIn=${chat}`);
      return page;
    },
  });
  return mailReview(agent, chat);
}

test("an approval sends only the displayed draft against its own mailbox id", async () => {
  const card = await read({ address, settings, message });
  assert.equal(card.agent, agent);
  assert.deepEqual(card.actions.map(({ label, post, body }) => [label, post, body]), [
    ["Send reply to all", `/api/f/${agent}/mailbox/123`, { action: "send", text: message.draft }],
    ["Discard", `/api/f/${agent}/mailbox/123`, { action: "discard" }],
  ]);
  const single = await read({ address, settings, message: { ...message, cc: [] } });
  assert.equal(single.actions[0].label, "Send reply");
});

test("no approval for another chat, changed address, disabled email or a closed draft", async () => {
  const base = { address, settings, message };
  for (const change of [
    { settings: { ...settings, chat: "elsewhere" } },
    { settings: { ...settings, enabled: false } },
    { address: "different@example.org" },
    { message: null },
    ...["sent", "discarded", "uncertain", "received", "review"].map((state) => ({ message: { ...message, state } })),
  ]) {
    assert.equal(await read({ ...base, ...change }), null);
  }
});
