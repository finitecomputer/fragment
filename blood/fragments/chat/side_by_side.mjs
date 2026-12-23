// The chat app in Blood beside templates/chat/app.mjs.   side_by_side.mjs CHAT.wasm
import assert from "node:assert/strict";
import { Dice, proof } from "../../app/test/lab/proof.mjs";

const AGENT = "npub1agent";
const members = [{ principal: AGENT, role: "editor", kind: "agent" }, { principal: "npub1a", role: "owner", kind: "person" }, { principal: "npub1b", role: "viewer", kind: "person" }];
const reply = (body, principal = AGENT) => ({ record: { seq: 4, principal, body: { text: "hello", turn: "t1", ...body } } });
const world = (w = {}) => (kind) => ({
  members: { value: { members: w.members ?? members } }, presence: { value: { here: w.here ?? [] } }, push: { value: { queued: w.queued ?? 1 } },
  people: { value: { profiles: w.profiles ?? { [AGENT]: { kind: "agent", name: "ada", picture: null } } } },
})[kind];
const notify = (p, input, w, who = {}) => p.job("notify_reply", input, { via: "channel", ...who }, world(w));
const pushes = (r) => r.steps.filter((s) => s.kind === "push").length;

await proof("chat", process.argv[2], {
  "a reply reaches who is away": async (p) => {
    const r = await notify(p, reply({}));
    assert.deepEqual([r.ok, pushes(r)], [{ done: true, output: { pushed: 2, to: 2 } }, 2]);
    assert.deepEqual((await notify(p, reply({}), { here: [{ id: "1", principal: "npub1a", data: { looking: true } }, { id: "2", principal: "npub1b", data: { looking: "yes" } }, { id: "3", principal: "anon:1" }] })).ok.output, { pushed: 1, to: 1 });
    await notify(p, reply({}), { here: members.map((m) => ({ principal: m.principal, data: { looking: true } })) });
    await notify(p, reply({}), { queued: 0 });
  },
  "what it does not push": async (p) => {
    for (const input of [{}, { record: null }, { record: {} }, { record: { body: [] } }, { record: { body: "x" } }, reply({ turn: 5 }), reply({ kind: "x" }), reply({ kind: null }), reply({ kind: "message" }), reply({ interim: true }), reply({ interim: "true" }), reply({}, "npub1a"), reply({}, "npub1none")]) await notify(p, input);
    assert.equal((await notify(p, reply({}), {}, { via: "call" })).ok.output.why, "only the chat's trigger pushes");
    assert.deepEqual((await p.job("notify_reply", reply({}), { via: "channel" }, () => ({ error: "gone" }))).ok, { failed: "StepError: gone" });
  },
  "what a notification says": async (p) => {
    const texts = ["", " \n ", "one\n\ntwo\u3000three", "x".repeat(120), "x".repeat(121), "😀".repeat(121), " ".repeat(200) + "a", null, 5];
    for (const text of texts) await notify(p, reply({ text }));
    const files = [[], [{ type: "audio/ogg" }], [{ type: "image/png" }], [{ type: "a" }, null, 5], [null, { type: "audio/x" }], {}, "ab"];
    for (const attachments of files) await notify(p, reply({ text: "", attachments }));
    const faces = [{ title: "Ada L" }, { title: "", name: "ßa" }, { name: "élan" }, { name: "😀a" }, { name: "ŉx" }, { name: "" }, { name: 5 }, { picture: "/p/1" }, { picture: "" }, undefined];
    for (const face of faces) await notify(p, reply({}), { profiles: face ? { [AGENT]: face } : {} });
  },
  "many people": async (p) => {
    const crowd = [members[0], ...Array.from({ length: 40 }, (_, i) => ({ principal: `npub1p${i}`, kind: "person" }))];
    assert.deepEqual((await notify(p, reply({}), { members: crowd })).ok.output, { pushed: 32, to: 32 });
  },
  "any replies at all": async (p) => {
    const dice = new Dice(4);
    for (let i = 0; i < 300; i++) {
      const body = dice.yes(0.8) ? { text: dice.text(200), turn: "t", ...(dice.yes(0.2) ? { attachments: dice.json(2) } : {}), ...(dice.yes(0.1) ? { kind: dice.json(1) } : {}) } : dice.json(3);
      await notify(p, { record: { principal: dice.of([AGENT, AGENT, AGENT, "npub1a"]), body } }, { profiles: { [AGENT]: { name: dice.text(8), ...(dice.yes(0.3) ? { title: dice.text(9) } : {}), picture: dice.of([null, "/x", 5]) } } });
    }
  },
});
