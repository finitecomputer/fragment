// The Telegram connector in Blood beside templates/telegram/app.mjs.
//   VENDORS=<fragments/vendors, built> side_by_side.mjs TELEGRAM.wasm
import assert from "node:assert/strict";
import { Dice, anyCalls, proof, refused } from "../../app/test/lab/proof.mjs";
import { steps, vendors } from "../../app/test/lab/vendor.mjs";
import { FILES, PAUL, STRANGER, delivery, message, prompt, telegramMessage, telegramText } from "./updates.mjs";

const v = await vendors();
const FILE = { file_id: "f2", file_size: 5 };
const DOOR = { to: "npub1juniper", relayed: { via: "telegram", for: "npub1paul", agent: "juniper--k3x9" } };
const INBOX = "https://juniper-tg--k3x9.example/_inbox/abc?x=1&y=é";
const RUN = { principal: "npub1self", via: "channel", door: DOOR, inbox: INBOX };
const SECRETS = { TELEGRAM_BOT_TOKEN: "7001000:fake", TELEGRAM_WEBHOOK_SECRET: "s3cret" };
const said = (body, more = {}) => ({ record: { seq: 9, channel: "chat", principal: DOOR.to, body, ...more } });
const work = (body, more = {}) => said(body, { channel: "work", ...more });
const MENU = { kind: "commands", agent: DOOR.to, commands: [{ name: "usage", description: "What it cost" }, { name: "model", description: "" }, { name: "big-one", description: "x" }], relays: ["stop", "command", "prompt_response"] };

for (const f of FILES) await v.ask("/telegram/file", f);

const run = async (p, name, input, who, answers) => {
  const { ok, threw, error } = await p.job(name, input, who, answers);
  return ok?.output ?? { failed: ok?.failed ?? threw ?? error };
};
const tally = (seen, out) => {
  const how = String(out.ignored ?? out.why ?? (out.failed ? `failed: ${out.failed}` : Object.keys(out).filter((k) => out[k]).join(" "))).slice(0, 60);
  seen[how] = (seen[how] ?? 0) + 1;
};

/** Steps whose sleeps pass on the app's clock. */
const real = (p, more = {}) => {
  const take = steps(SECRETS, more);
  return async (kind, args) => {
    if (kind === "sleep") {
      await more.asleep?.();
      p.at += args.ms;
    }
    return take(kind, args);
  };
};

async function connected(p, answers = real(p), more = {}) {
  const out = await run(p, "connect", { api: `${v.telegram}/ignored?path`, attempt: "one", ...more }, { principal: "npub1paul", inbox: INBOX, door: DOOR }, answers);
  assert.deepEqual(out, { connected: true, bot: "e2e_fragment_bot" });
}

let updates = 1000;
const next = () => ++updates;

async function paired(p, answers = real(p), by = "code") {
  const { code, link } = (await p.op("pair")).result;
  const text = by === "code" ? `${code.slice(0, 3)}-${code.slice(3)}` : `/start ${link.split("start=")[1]}`;
  const out = await run(p, "intake", delivery(next(), message(PAUL, next(), { text })), RUN, answers);
  assert.deepEqual(out, { proposed: true, conflict: false });
  await p.op("confirm", { user: PAUL.id });
}

/** Telegram on a bad day: now and then a step that fails, or an answer of any shape. */
const REFUSALS = ["Bad Request: chat not found", "Forbidden: bot was BLOCKED by the user", "Forbidden: user is deactivated", "Unauthorized", "Bad Request: can't parse entities", "file is too big", "Request Entity Too Large", ""];
const badDay = (dice, p) => (kind, args) => {
  if (kind !== "fetch" || !dice.yes(p)) return null;
  const text = (status, x) => ({ value: { status, headers: {}, body: typeof x === "string" ? x : JSON.stringify(x), ...(args.keep && dice.yes(0.3) ? { blob: { sha256: "a".repeat(64), size: 5, type: null } } : {}) } });
  const code = dice.of([400, 400, 400, 401, 403, 413, 429, 500]);
  return dice.of([
    () => ({ error: "fetch: its tries ran out" }),
    () => text(code, { ok: false, error_code: code, description: dice.of(REFUSALS) }),
    () => text(code, { ok: false, error_code: dice.of([400, 401, 403, "400", null]), description: dice.of(REFUSALS) }),
    () => text(200, { ok: true, result: dice.json(2) }),
    () => text(200, { ok: true, result: { message_id: dice.of([7, "7", 7.5, null]), url: INBOX, file_path: dice.of(["a/b.jpg", "a/../b", "/a", "a/b/c/d/e", "a b", "", 5]) } }),
    () => text(dice.of([200, 500]), dice.json(2)),
    () => text(dice.of([200, 404]), dice.of(["", "null", "[]", "5", "\"x\"", "{", "<html>"])),
  ])();
};

await proof("telegram", process.argv[2], {
  "its fake bot: connected, paired, heard and answered": async (p) => {
    const published = [];
    const answers = real(p, { published });
    p.tick = 10;
    assert.deepEqual(await run(p, "connect", { api: v.telegram }, { inbox: INBOX }, steps({})), { connected: false });
    assert.match((await p.op("state")).result.error, /^Telegram didn't take that bot token \(Unauthorized\)/);
    await connected(p, answers);
    await paired(p, answers, "link");
    assert.deepEqual((await p.op("state")).result.paired, { name: "Paul 😀 Ó" });
    assert.deepEqual(await run(p, "mirror", work(MENU), RUN, answers), { sent: 0, menu: 3, set: true });
    // an album of two, the second come while its leader waits, and the words before it
    const album = { media_group_id: "g1" };
    const photo = (id, more = {}) => delivery(next(), message(PAUL, next(), { photo: [{ file_id: id, file_size: 9 }], ...album, ...more }));
    let waits = 0;
    const together = real(p, { published, asleep: async () => {
      if (++waits === 1) tally({}, await run(p, "intake", photo("f2", { caption: "two" }), RUN, answers));
    } });
    const out = await run(p, "intake", photo("f1", { caption: "one" }), RUN, together);
    assert.deepEqual(out, { relayed: true, file: true, typing: 1, parts: 2 });
    assert.equal(published.at(-1).body.text, "one\n\ntwo");
    assert.equal(published.at(-1).body.attachments.length, 2);
    assert.deepEqual(await run(p, "intake", delivery(next(), message(PAUL, next(), { text: "/model  opus" })), RUN, answers), { relayed: true, command: "model" });
    await p.swap();
    const { ok } = await p.job("typing", { chat: PAUL.id, id: 1 }, { ...RUN, via: "job" }, answers);
    assert.deepEqual(ok.output, { rounds: 60, why: "cap" });
    const turn = "t1";
    assert.deepEqual(await run(p, "mirror", work(prompt(turn, "p1")), RUN, answers), { sent: 1 });
    const shown = (await v.ask("/telegram")).sent.at(-1);
    const tap = { id: "cq1", from: PAUL, message: { message_id: shown.message_id, chat: { id: PAUL.id, type: "private" } }, data: shown.reply_markup.inline_keyboard[1][0].callback_data };
    assert.deepEqual(await run(p, "intake", { record: { body: { payload: { update_id: next(), callback_query: tap } } } }, RUN, answers), { answered: "no" });
    assert.deepEqual(published.at(-1).body, { kind: "prompt_response", prompt: "p1", option: "no", agent: DOOR.to, turn, relayed: DOOR.relayed });
    assert.deepEqual(await run(p, "mirror", work({ kind: "turn.prompt.closed", turn, prompt: "p1", outcome: "answered" }), RUN, answers), { sent: 0, unbuttoned: true });
    const file = (name, type, size = 5) => ({ sha256: name.charCodeAt(0).toString(16).repeat(32), name, type, size });
    assert.deepEqual(await run(p, "mirror", said({ turn, text: "#89 is\n# Done\nmail me@example.com", attachments: [file("a.png", "image/png"), file("b.ogg", "audio/ogg"), file("c.mp3", "audio/mpeg; x"), file("d\u0007 é.txt", "text/plain"), file("e.zip", "zip", 60 * 1024 * 1024)] }), RUN, answers), { sent: 6, files: 4 });
    const world = await v.ask("/telegram");
    assert.deepEqual(world.uploads.map((u) => [u.method, u.name, u.content_type]), [["sendPhoto", "a.png", "image/png"], ["sendVoice", "b.ogg", "audio/ogg"], ["sendAudio", "c.mp3", "audio/mpeg"], ["sendDocument", "d  é.txt", "text/plain"]]);
    assert.match(world.sent.at(-1).text, /^“e\.zip” is 60 MB, more than a Telegram bot can send \(50 MB\)/);
    assert.equal(world.webhook, INBOX);
    refused(await p.op("pair", {}, { agent: "juniper--k3x9" }), "Error: its owner pairs it, in person");
  },
  "a refusal no retry mends, until its chat reaches it again": async (p) => {
    const refuses = (status, description) => real(p, { meddle: (kind, args) => (kind === "fetch" && /send(Rich)?Message$/.test(args.url) ? { value: { status, headers: {}, body: JSON.stringify({ ok: false, error_code: status, description }) } } : null) });
    await connected(p);
    await paired(p);
    for (const [status, description] of [[403, "Forbidden: bot was blocked by the user"], [403, "Forbidden: x"], [400, "Bad Request: chat not found"], [401, "Unauthorized"], [500, "odd"]]) {
      for (const input of [said({ turn: "t", text: "hi" }), work({ kind: "turn.end", turn: "t", outcome: "error" }), work(prompt("t", `p${status}`))]) {
        const out = await run(p, "mirror", input, RUN, refuses(status, description));
        assert.ok(status === 500 ? out.failed : out.refused, JSON.stringify(out));
      }
      await p.op("state");
      await run(p, "intake", delivery(next(), message(PAUL, next(), { text: "hi" })), RUN, real(p));
      assert.equal((await p.op("state")).result.refused === null, status !== 401 && status !== 500);
    }
  },
  // the platform reads a run's whole input with serde_json, which takes 127 levels: a quote's texts are 8 into it
  "a quote nested as deep as the platform reads one": async (p) => {
    await connected(p);
    await paired(p);
    await run(p, "mirror", work(MENU), RUN, real(p));
    const reply_to_message = { message_id: 900, from: { id: 7001000, is_bot: true }, chat: { id: PAUL.id, type: "private" }, date: 1 };
    const heard = [];
    for (const levels of [0, 1, 7, 15, 16, 17, 30, 31, 32, 33, 64, 100, 118, 119]) {
      let deep = "too deep";
      for (let i = 0; i < levels; i++) deep = i % 2 ? { type: "bold", text: deep } : [deep];
      const published = [];
      const quote = { text: "", rich_texts: [["shallow ", deep]], position: 0 };
      const out = await run(p, "intake", delivery(next(), message(PAUL, next(), { text: "ok", reply_to_message, quote })), RUN, real(p, { published }));
      assert.equal(out.relayed, true, JSON.stringify(out));
      const { text } = published.find((r) => r.body.text).body;
      assert.match(text, /^> shallow/m);
      heard.push(text.includes("too deep"));
    }
    assert.ok(heard[0] && !heard.at(-1), "some are cut, and some are not");
  },
  "anything Telegram delivers": async (p) => {
    const dice = new Dice(31);
    const seen = {};
    const recent = [];
    const contents = new Map();
    for (let i = 0; i < 1100; i++) {
      p.tick = dice.of([0, 1, 5, 40, 300, 1000]);
      if (i % 275 === 0) {
        await connected(p);
        await p.op("unpair");
        if (i !== 275) await paired(p, real(p), dice.of(["code", "link"]));
        if (i !== 550) await run(p, "mirror", work({ ...MENU, relays: i ? MENU.relays : [] }, { seq: 10 + i }), RUN, real(p));
      }
      if (i === 560) await p.swap();
      if (i % 90 === 0) p.at += dice.of([60_000, 400_000, 90_000_000]);
      const deliver = async (depth, before = null) => {
        const from = dice.yes(0.93) ? PAUL : dice.of([STRANGER, { id: PAUL.id, is_bot: true }, { id: "x" }, null]);
        const again = dice.yes(0.08) ? dice.of(recent) : undefined;
        const id = again ?? next();
        recent.push(id);
        if (recent.length > 30) recent.shift();
        let content = telegramMessage(dice, recent);
        if (dice.yes(0.05)) {
          const { code, link } = (await p.op("pair")).result;
          content = { text: dice.of([code, `${code.slice(0, 2)} ${code.slice(2)}\n`, "000000", "٠١٢٣٤٥", "𝟘𝟙𝟚𝟛-𝟜𝟝", `/start ${link.slice(-32)}`, `/start@e2e_fragment_bot   ${link.slice(-32)}`, `/start ${"0".repeat(32)}`, "/start", "/start@", "/start x", "/started"]) };
        }
        // what goes together: an album's items, a burst of photos, words before a file
        if (before && dice.yes(0.7)) content = dice.of([{ ...content, photo: undefined, text: "more" }, { photo: [FILE], caption: dice.of(["cap", ""]), media_group_id: before.media_group_id }, { photo: [FILE], media_group_id: before.media_group_id, reply_to_message: before.reply_to_message }, { document: FILE }]);
        // an edit that changes nothing, or its formatting alone
        if (again && dice.yes(0.6)) content = contents.get(again) ?? content;
        contents.set(id, content);
        const m = message(from, id, content);
        if (dice.yes(0.02)) m.chat = dice.of([{ id: 5, type: "group" }, { id: 77, type: "private" }, null]);
        const kind = dice.yes(again ? 0.1 : 0.95) ? "message" : "edited_message";
        const input = dice.yes(0.97) ? delivery(dice.yes(0.96) ? next() : updates, m, kind) : dice.of([{}, { record: null }, { record: { body: { payload: { update_id: 5 } } } }, { record: { body: "x" } }]);
        const who = { ...RUN, ...(dice.yes(0.03) ? { door: null } : {}), ...(dice.yes(0.02) ? { via: "call" } : {}) };
        // others come while this one's batch waits
        const asleep = async () => { if (depth < 2 && dice.yes(0.5)) await deliver(depth + 1, m); };
        tally(seen, await run(p, "intake", input, who, real(p, { meddle: badDay(dice, 0.06), asleep })));
      };
      await deliver(0);
      if (dice.yes(0.1)) await p.op("state");
      if (dice.yes(0.02)) await run(p, "typing", { chat: PAUL.id, id: (await p.op("owe", { chat: PAUL.id })).result.id }, { ...RUN, via: "job" }, real(p, { meddle: badDay(dice, 0.05) }));
    }
    console.log(seen);
  },
  "anything its agent posts": async (p) => {
    const dice = new Dice(32);
    const seen = {};
    await connected(p);
    await paired(p);
    const prompts = [];
    let shown = 20_000;
    for (let i = 0; i < 900; i++) {
      p.tick = dice.of([1, 100, 5000]);
      if (i % 200 === 0) await run(p, "mirror", work({ ...MENU, relays: i === 400 ? ["command"] : MENU.relays }, { seq: 10 + i }), RUN, real(p));
      if (i === 450) await p.swap();
      if (i % 150 === 149) await p.op("known", { bot: { id: 7001000, username: "b" }, api: v.telegram, updates: ["message"] });
      const turn = dice.of(["t1", "t2", "t3", `t${i}`]);
      if (dice.yes(0.2)) await p.op("took", { turn, chat: PAUL.id, message: 100 + i, bot: 7001000 });
      const SHA = ["a", "b", "0"].map((c) => c.repeat(64));
      const file = () => dice.of([{ sha256: dice.of(SHA), name: dice.of([dice.text(300), "", undefined, "é".repeat(150), "x.pdf"]), type: dice.of([undefined, 5, "image/png", "IMAGE/JPEG ; q=1", "audio/ogg", "audio/mpeg", "x".repeat(200), "a/b/c", "text/"]), size: dice.of([5, 5, 5, 5, 5, 5, 0, -1, 5.5, "5", 11 * 1024 * 1024, 51 * 1024 * 1024]) }, { sha256: SHA[0], name: "b.png", type: "image/png", size: 5 }, null, "x", { sha256: SHA[0].toUpperCase(), size: 5 }]);
      const words = () => dice.of([dice.text(200), telegramText(dice), "", " ", 5, `${"word ".repeat(dice.int(9000))}\n\n${"#x\n".repeat(dice.int(900))}`]);
      if (dice.yes(0.3)) prompts.push([turn, `p${prompts.length}`]);
      const [pt, pp] = dice.of(prompts) ?? ["t", "p"];
      const reply = () => ({ turn: dice.yes(0.97) ? turn : 5, text: words(), ...(dice.yes(0.4) ? { attachments: dice.of([[], "x", Array.from({ length: dice.int(4) }, file), Array.from({ length: dice.int(12) }, file)]) } : {}), ...(dice.yes(0.1) ? { kind: dice.of(["message", "x", null]) } : {}), ...(dice.yes(0.05) ? { interim: dice.of([true, 1]) } : {}) });
      const body = dice.of([
        reply, reply, reply, reply, reply, reply, reply,
        () => prompt(pt, pp, dice),
        () => prompt(pt, pp, dice),
        () => ({ kind: "turn.prompt.closed", turn: pt, prompt: dice.yes(0.95) ? pp : 5, outcome: dice.of(["answered", "expired", undefined, 5, "x".repeat(40)]) }),
        () => ({ kind: dice.of(["turn.end", "turn.start"]), turn, outcome: dice.of(["idle", "error"]), error: dice.of([dice.text(60), undefined, "x. . "]) }),
        () => ({ kind: "ask", agent: DOOR.to, asks: "npub1paul", what: dice.of(["spend", "cap", "delete", "x"]), title: dice.text(20), micros: 5e6 }),
        () => ({ ...MENU, commands: dice.of([MENU.commands, [], "x", [{ name: "a b" }, { name: "ok", description: dice.text(300) }, null]]) }),
        () => ({ kind: "tap" }),
        () => ({ kind: "tap" }),
        () => dice.json(1),
      ])();
      const answers = real(p, { meddle: badDay(dice, 0.06), asleep: null });
      if (body?.kind === "tap") {
        const n = 1 + dice.int(prompts.length + 1);
        const from = dice.yes(0.93) ? PAUL : dice.of([STRANGER, null, { id: 5, is_bot: 1 }]);
        const at = (await v.ask("/telegram")).sent.filter((s) => s.reply_markup).at(-1 - dice.int(3));
        const q = { id: dice.yes(0.97) ? "cq" : 5, from, message: dice.yes(0.97) ? { message_id: dice.yes(0.8) && at ? at.message_id : shown, chat: { id: PAUL.id } } : dice.of([null, {}]), data: dice.yes(0.8) && at ? dice.of(at.reply_markup.inline_keyboard)[0].callback_data : dice.of([`q:${n}:0`, `q:${n}:9`, "q:1", "q::1", "q:1:111", "x", 5, `q:${"0".repeat(14)}1:0`]) };
        tally(seen, await run(p, "intake", { record: { body: { payload: { update_id: next(), callback_query: q } } } }, { ...RUN, ...(dice.yes(0.04) ? { door: null } : {}) }, answers));
        continue;
      }
      // unpaired, or another paired, while it goes
      const between = dice.yes(0.1) ? dice.int(24) : -1;
      if (between >= 0 && body && typeof body === "object") Object.assign(body, { attachments: Array.from({ length: 5 }, () => ({ sha256: SHA[0], name: "b.png", type: "image/png", size: 5 })) });
      const input = { record: { seq: dice.of([i, i, i, "x", undefined]), channel: body?.kind && body.kind !== "message" ? "work" : "chat", principal: body?.kind === "ask" ? "npub1self" : dice.of([DOOR.to, DOOR.to, DOOR.to, DOOR.to, DOOR.to, DOOR.to, "npub1x"]), body } };
      const who = { ...RUN, ...(dice.yes(0.03) ? { door: null } : {}), ...(dice.yes(0.02) ? { via: "call" } : {}), ...(dice.yes(0.03) ? { inbox: null } : {}) };
      let n = 0;
      const meddled = async (kind, args) => {
        if (++n === between) await p.op("unpair");
        return answers(kind, args);
      };
      tally(seen, await run(p, "mirror", input, who, meddled));
      if (between >= 0) {
        const { code } = (await p.op("pair")).result;
        await p.op("propose", { code, user: PAUL.id, chat: PAUL.id, name: "Paul" });
        await p.op("confirm", { user: PAUL.id });
      }
    }
    console.log(seen);
  },
  "connect, whatever is there": async (p) => {
    const dice = new Dice(33);
    const seen = {};
    for (let i = 0; i < 150; i++) {
      if (i === 75) await p.swap();
      if (dice.yes(0.3)) await run(p, "mirror", work({ ...MENU, commands: Array.from({ length: dice.int(5) }, () => ({ name: dice.of(["a", "b_1", "c-d", dice.text(9)]), description: dice.text(300) })), relays: dice.of([MENU.relays, [], undefined]) }, { seq: i }), RUN, real(p, { meddle: badDay(dice, 0.2) }));
      const input = { ...(dice.yes(0.9) ? { api: v.telegram } : { api: dice.of(["", "x", "https://A.example:443/x", "ftp://b/c"]) }), ...(dice.yes() ? { attempt: dice.text(60) } : {}), ...(dice.yes(0.3) ? { platform: "p" } : {}) };
      tally(seen, await run(p, "connect", input, { inbox: dice.of([INBOX, INBOX, null]), door: dice.of([DOOR, DOOR, null]) }, real(p, { meddle: badDay(dice, input.api === v.telegram ? 0.2 : 1) })));
      if (dice.yes(0.3)) await p.op("hold");
      await p.op("state");
      await p.op("route");
    }
    console.log(seen);
  },
  "any calls at all": async (p) => {
    const dice = new Dice(34);
    const words = () => dice.of(["w1", "w2", dice.text(30)]);
    const hints = {
      bot: () => dice.of([7001000, 7001000, 5]), chat: () => dice.of([42, 42, 42, 43]), user: () => dice.of([42, 42, 43]), message: () => dice.of([100 + dice.int(12), 100 + dice.int(2500)]), id: () => dice.int(12), update: () => dice.of([dice.int(60), dice.int(3000)]),
      batch: () => 1 + dice.int(40), last: () => dice.yes(0.2), bytes: () => dice.of([dice.int(300), 20_000]), files: () => dice.int(2), kind: () => dice.of(["words", "words", "photos", "file", "album:1", "album:2", "x"]), chars: () => dice.of([5, 400, 2000, 4500]), edit: () => dice.yes(0.3),
      part: () => ({ text: dice.text(40), message: 100 + dice.int(12), words: words(), ...(dice.yes(0.3) ? { reply_to: dice.int(3) } : {}), ...(dice.yes(0.1) ? { attachment: 5 } : {}) }), attachment: () => ({ sha256: "a", size: 5 }),
      turn: () => `t${dice.int(9)}`, agent: () => dice.of(["npub1a", "npub1a", "npub1b"]), prompt: () => `p${dice.int(9)}`, n: () => 1 + dice.int(20), i: () => dice.of([0, 0, 1, 2, -1]), seq: () => 1 + dice.int(200), at: () => dice.of(["42", "43", "x"]), outcome: () => dice.of(["taken", "elsewhere", "unanswered"]),
      commands: () => dice.of([MENU.commands, [{ name: "a" }, null, 5, { name: "a", description: 5 }]]), relays: () => dice.of([MENU.relays, ["x", "x", 5, "Y"]]), options: () => dice.of([[{ id: "a", label: "A" }, { id: "b", label: "B" }], [{}, null, { id: 5, label: { a: 1 } }, "x"], []]), code: () => dice.of(["123456", "x"]), nonce: () => "0".repeat(32), name: () => dice.text(80), error: () => dice.of(["", dice.text(290)]),
    };
    const all = {};
    for (let i = 0; i < 130; i++) {
      p.tick = dice.of([0, 50, 700, 20_000]);
      if (i % 10 === 0) await p.op("known", { bot: { id: 7001000, username: dice.text(70) }, api: v.telegram, updates: dice.of([["message", "edited_message", "callback_query"], ["message"], "x", [5, "callback_query"]]) });
      if (i % 10 === 1) {
        const { code } = (await p.op("pair")).result;
        for (let k = dice.int(7); k > 0; k--) await p.op("propose", { code: "wrong", user: 43, chat: 43, name: "x" });
        await p.op("propose", { code, user: 42, chat: 42, name: dice.text(80) });
        if (dice.yes(0.3)) await p.op("propose", { code, user: dice.of([42, 43]), chat: 42, name: "x" });
        await p.op("confirm", { user: 42 });
      }
      for (const [k, c] of Object.entries(await anyCalls(p, dice, 24, { hints, weights: { gather: 8, kept: 4, take: 5, went: 2, card: 5, tap: 6, close: 2, owe: 2, owed: 2, started: 2, ended: 2 } }))) all[k] = (all[k] ?? 0) + c;
      if (dice.yes(0.2)) p.at += dice.of([5000, 400_000, 90_000_000]);
    }
    console.log(all);
  },
});
