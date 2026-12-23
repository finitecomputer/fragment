// The notes of an app that takes them (doc, slides) beside its JavaScript.
import assert from "node:assert/strict";
import { Dice, anyCalls, refused } from "../../app/test/lab/proof.mjs";

const reader = { principal: "npub1reader", role: "viewer" };
const stranger = { principal: "npub1stranger", role: "public" };
const owner = { principal: "npub1owner", role: "owner" };
const agent = { principal: "npub1owner", agent: "npub1agent", role: "editor" };

export const notes = {
  // crates/e2e/src/lanes/doc.rs
  "a thread on a paragraph, from its first note to its end": async (p) => {
    const { id: first } = (await p.op("annotate", { anchor: "lede", quote: "the way a  shared\n document", text: " Which document? " }, reader, { id: "r1" })).result;
    const { id: reply, thread } = (await p.op("annotate", { reply_to: first, text: "Any you share." }, agent)).result;
    assert.equal(thread, first);
    assert.equal((await p.op("annotate", { anchor: "lede", quote: "the way a  shared\n document", text: " Which document? " }, reader, { id: "r1" })).replayed, true);
    assert.equal((await p.op("annotate", { anchor: "lede", text: "Something else" }, reader, { id: "r1" })).error, "conflicting_body");
    refused(await p.op("annotate", { anchor: "lede", text: "anonymous" }, { principal: "anon:12", role: "public" }), "Error: Sign in to leave a note.");
    for (const input of [{ anchor: "not an id!", text: "x" }, { text: "on nothing" }, { reply_to: first, anchor: "notes-1", text: "elsewhere" }, { reply_to: first, quote: "", text: "quoting" }, { reply_to: 99, text: "x" }, { anchor: "a", text: " \u3000\n" }]) refused(await p.op("annotate", input, reader));
    refused(await p.op("resolve", { id: first, resolved: true }, stranger), "Error: Only the thread's author or the page's owner resolves it.");
    refused(await p.op("remove_note", { id: reply }, stranger), "Error: Only a note's author or the page's owner deletes it.");
    assert.deepEqual((await p.op("resolve", { id: reply, resolved: true }, reader)).effects.map((e) => e.kind), ["resolved"]);
    assert.deepEqual((await p.op("resolve", { id: reply, resolved: true }, owner)).effects, []);
    assert.equal((await p.op("annotate", { reply_to: reply, text: "Not done yet." }, stranger)).effects[0].body.reopened, true);
    await p.op("resolve", { id: first, resolved: true }, owner);
    await p.op("resolve", { id: first, resolved: false }, owner);
    assert.deepEqual((await p.op("remove_note", { id: reply }, owner)).result, { removed: 1 });
    assert.deepEqual((await p.op("remove_note", { id: reply }, owner)).result, { removed: 0 });
    assert.deepEqual((await p.op("remove_note", { id: first }, reader)).result, { removed: 2 });
    refused(await p.op("annotate", { reply_to: first, text: "to a note that is gone" }, reader), "Error: That note is gone.");
    assert.deepEqual((await p.op("notes")).result, { notes: [] });
  },
  "a page holds so many notes, and so much of their text": async (p) => {
    // each a byte or two over 2,000 characters of three bytes
    for (let i = 0; i < 109; i++) await p.op("annotate", { anchor: "a", text: "日".repeat(2000), quote: "é".repeat(280) }, reader);
    refused(await p.op("annotate", { anchor: "a", text: "日".repeat(2000) }, reader), "Error: This page holds as many notes as it can: delete some first.");
    await p.op("remove_note", { id: 1 }, reader);
    for (const text of ["\u0001".repeat(1000), "\"".repeat(500), "日".repeat(1500), "x"]) await p.op("annotate", { anchor: "a", text }, reader);
  },
  "a thousand small ones": async (p) => {
    for (let i = 0; i < 1000; i++) await p.op("annotate", { anchor: `p${i % 7}`, text: `${i}` }, reader);
    refused(await p.op("annotate", { anchor: "a", text: "one more" }, reader), /as many notes as it can/);
    assert.equal((await p.op("notes")).result.notes.length, 1000);
  },
  "a caller the platform would never name": async (p) => {
    for (const who of [{ principal: "" }, { principal: `npub1${"x".repeat(60)}` }, { principal: "npub1a", agent: "x".repeat(65) }, { principal: "npub1a", role: "admin" }, { principal: "npub1a", role: "" }]) refused(await p.op("annotate", { anchor: "a", text: "x" }, who));
  },
  "any calls at all": async (p) => {
    const dice = new Dice(6);
    const hints = { id: () => 1 + dice.int(80), reply_to: () => 1 + dice.int(80), anchor: () => dice.of(["lede", "a", "b_-9", "é", "a b", "x".repeat(64)]) };
    console.log(await anyCalls(p, dice, 2500, { hints, who: [reader, stranger, owner, agent, { principal: "anon:1", role: "public" }], weights: { annotate: 5 } }));
  },
};
