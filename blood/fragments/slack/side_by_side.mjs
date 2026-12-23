// The Slack connector in Blood beside templates/slack/app.mjs.
//   VENDORS=<fragments/vendors, built> side_by_side.mjs SLACK.wasm
import assert from "node:assert/strict";
import { Dice, anyCalls, proof, refused } from "../../app/test/lab/proof.mjs";
import { steps, vendors } from "../../app/test/lab/vendor.mjs";

const v = await vendors();
const [TEAM, BOT, PAUL, MAPLE] = ["T0E2ETEAM", "U0E2EBOT", "U0PAUL", "U0MAPLE"];
const DOOR = { to: "npub1juniper", relayed: { via: "slack", for: "npub1paul", agent: "juniper--k3x9" } };
const RUN = { principal: "npub1self", via: "channel", door: DOOR };
const SECRETS = { SLACK_BOT_TOKEN: "xoxb-fake" };
const event = (e, team = TEAM) => ({ record: { seq: 1, body: { source: "external", payload: { type: "event_callback", team_id: team, event_id: `Ev${e.ts}`, event: e } } } });
const mention = (user, text, ts, extra = {}) => event({ type: "app_mention", user, text, ts, channel: "C0DEPLOY", channel_type: "channel", ...extra });
const dm = (user, text, ts, channel = `D${user}`) => event({ type: "message", user, text, ts, channel, channel_type: "im" });
const said = (body, more = {}) => ({ record: { seq: 9, channel: "chat", principal: DOOR.to, body, ...more } });
const work = (body, more = {}) => said(body, { channel: "work", ...more });

await v.ask("/slack/person", { id: PAUL, name: "Paul" });
await v.ask("/slack/person", { id: MAPLE, name: "Maple\u200b  O\u2019Hara" });

async function connected(p, answers = steps(SECRETS)) {
  const out = await p.job("connect", { api: `${v.slack}/ignored?path`, attempt: "one" }, { principal: "npub1paul" }, answers);
  assert.deepEqual(out.ok, { done: true, output: { connected: true, team: TEAM } });
}

async function paired(p, answers, ts = "1790000001.000100") {
  const { code } = (await p.op("pair", {})).result;
  const out = await p.job("intake", dm(PAUL, `\`pair ${code}\``, ts), RUN, answers);
  assert.deepEqual(out.ok.output, { proposed: true, conflict: false });
  await p.op("confirm", { user: PAUL });
}

/** Text as people write it in Slack, and as no one does. */
const slackText = (dice) => Array.from({ length: 1 + dice.int(6) }, () => dice.of([
  `<@${BOT}>`, `<@${BOT}|juniper>`, ` <@${BOT}>: `, `<@${PAUL}>`, `<@${MAPLE}|m>`, "<@U0NOBODY>", "<#C0DEPLOY>", "<#C0DEPLOY|old|x>", "<#C0NONE|general>", "<!here>", "<!subteam^S1|@devs>", "<!date^1^x>",
  "<https://a.example|a>", "<https://a.example>", "<https://a.example|https://a.example>", "<|x>", "<>", "<@>", "<", ">", "<<@U0PAUL>>", "&lt;b&gt;", "&amp;lt;", "&amp", "\n", "@U0", dice.text(20), dice.text(200)])).join(dice.of(["", " "]));

const REFUSALS = ["invalid_auth", "token_revoked", "not_in_channel", "is_archived", "ratelimited", ""];
/** Slack on a bad day: now and then a step that fails, or an answer of any shape. */
const badDay = (dice, p) => (kind, args) => {
  if (kind !== "fetch" || !dice.yes(p)) return null;
  const text = (x) => ({ value: { status: dice.of([200, 200, 200, 429, 500]), headers: {}, body: typeof x === "string" ? x : JSON.stringify(x) } });
  return dice.of([
    () => ({ error: "fetch: its tries ran out" }),
    () => text({ ok: false, error: dice.of(REFUSALS) }),
    () => text({ ok: true, ...dice.json(2) }),
    () => text(dice.json(2)),
    () => text(dice.of(["", "null", "[]", "5", "\"x\"", "{", "<html>"])),
    () => text({ ok: true, user: dice.of([null, "x", { name: dice.text(80) }, { real_name: 5, name: "n" }, { real_name: dice.text(9) }, { profile: { display_name: "", real_name: dice.text(90) } }, { profile: null }]), channel: dice.of([null, { name: dice.text(80) }, { name: 3 }]) }),
  ])();
};

const run = async (p, name, input, who, answers) => {
  const out = await p.job(name, input, who, answers);
  const { ok, threw } = out;
  return ok?.output ?? { failed: ok?.failed ?? threw ?? out.error };
};
const tally = (seen, out) => {
  const how = out.ignored ?? out.why ?? (out.failed ? `failed: ${String(out.failed).slice(0, 50)}` : Object.keys(out).filter((k) => out[k]).join(" "));
  seen[how] = (seen[how] ?? 0) + 1;
};

await proof("slack", process.argv[2], {
  "its fake workspace: connected, paired, heard and answered": async (p) => {
    const published = [];
    const answers = steps(SECRETS, { published });
    await v.ask("/slack/channel", { id: "C0DEPLOY", name: "deploys", messages: [{ ts: "1790000009.000100", user: MAPLE, text: "&lt;red&gt; <@U0PAUL>" }, { ts: "1790000008.000100", user: PAUL, text: "older" }] });
    assert.deepEqual((await p.job("connect", { api: v.slack }, {}, steps({}))).ok.output, { connected: false });
    assert.match((await p.op("state")).result.error, /invalid_auth/);
    await connected(p, answers);
    await paired(p, answers);
    assert.deepEqual((await p.op("state")).result.paired, { name: "Paul" });
    const heard = await run(p, "intake", mention(MAPLE, `<@${BOT}> is it green?`, "1790000010.000100"), RUN, answers);
    assert.equal(heard.heard, true);
    assert.deepEqual(published[0].body.context.map((c) => [c.name, c.text]), [["Paul", "older"], ["Maple O\u2019Hara", "<red> @Paul"]]);
    await p.swap();
    assert.deepEqual(await run(p, "mirror", said({ turn: heard.turn, text: "Green." }), RUN, answers), { sent: 1 });
    assert.deepEqual(await run(p, "mirror", work({ kind: "turn.end", turn: heard.turn, outcome: "error", error: "no credit." }), RUN, answers), { sent: 1, ended: true });
    assert.deepEqual(await run(p, "mirror", said({ turn: "t2", text: "x ".repeat(20_000), attachments: [{}] }), RUN, answers), { sent: 4 });
    const world = await v.ask("/slack");
    assert.deepEqual(world.sent.slice(1, 3), [{ channel: "C0DEPLOY", markdown_text: "Green.", thread_ts: "1790000010.000100" }, { channel: "C0DEPLOY", markdown_text: "juniper could not finish: no credit.", thread_ts: "1790000010.000100" }]);
    assert.equal(world.sent.at(-1).channel, `D${PAUL}`);
    assert.deepEqual(world.reactions.map((r) => [r.method, r.timestamp]), [["reactions.add", "1790000010.000100"], ["reactions.remove", "1790000010.000100"]]);
    refused(await p.op("pair", {}, { agent: "juniper--k3x9" }), "Error: its owner pairs it, in person");
  },
  "a refusal no retry mends, until its place reaches it again": async (p) => {
    const refuses = (error) => steps(SECRETS, { meddle: (kind, args) => (kind === "fetch" && args.url.endsWith("chat.postMessage") ? { value: { status: 200, headers: {}, body: JSON.stringify({ ok: false, error }) } } : null) });
    await connected(p);
    await paired(p, steps(SECRETS));
    for (const error of ["is_archived", "token_revoked", "odd"]) {
      const out = await run(p, "mirror", said({ turn: "t", text: "hi", room: "C0X" }), RUN, refuses(error));
      assert.ok(out.refused ?? out.failed);
      await p.op("state");
      await run(p, "intake", mention(MAPLE, "hi", `17900001${error.length}.1`, { channel: "C0X" }), RUN, steps(SECRETS));
      assert.equal((await p.op("state")).result.refused === null, error === "is_archived");
    }
  },
  "anything Slack delivers": async (p) => {
    const dice = new Dice(11);
    const seen = {};
    await v.ask("/slack/channel", { id: "C0DEPLOY", name: "deploys", messages: Array.from({ length: 40 }, (_, i) => ({ ts: dice.of([`17900${1000 + i * 9}.0001`, `${i}`, "x", " 17900003.5e2", "1e3", "-1", ".5"]), user: dice.of([PAUL, MAPLE, BOT, "U0NOBODY", "u v"]), text: slackText(dice), ...(dice.yes(0.1) ? { subtype: "x" } : {}), ...(dice.yes(0.1) ? { bot_id: "B" } : {}) })) });
    for (let i = 0; i < 900; i++) {
      if (i % 300 === 0) {
        await connected(p);
        if (i !== 300) await paired(p, steps(SECRETS), `17900${i}.1`);
      }
      if (i === 450) await p.swap();
      if (i % 40 === 0) p.at += 3600_000;
      const ts = dice.of([`${1790004000 + i}.${dice.int(1000)}`, `${1790004000 + i}`, "1790004001.1", "", "x", `${i}e3`]);
      const e = {
        type: dice.of(["message", "app_mention", "other"]),
        user: dice.of([PAUL, PAUL, MAPLE, MAPLE, "U0NOBODY", "5", BOT, "", 7]),
        channel: dice.of(["C0DEPLOY", "C0DEPLOY", "C0NONE", `D${PAUL}`, `D${PAUL}`, `D${MAPLE}`, "G1", "12", "a b"]),
        ts: dice.yes(0.97) ? ts : 5,
        text: dice.yes(0.95) ? slackText(dice) : dice.json(1),
        ...(dice.yes(0.7) ? { channel_type: dice.of(["im", "channel"]) } : {}),
        ...(dice.yes(0.3) ? { thread_ts: dice.of([ts, "1790000300.0001", "", null]) } : {}),
        ...(dice.yes(0.04) ? { bot_id: dice.of(["B1", "", null]) } : {}),
        ...(dice.yes(0.04) ? { subtype: dice.of(["message_changed", null]) } : {}),
      };
      // most are what Slack sends: a DM, or a mention in a channel
      if (dice.yes(0.75)) Object.assign(e, dice.yes(0.4) ? { type: "message", channel_type: "im", channel: dice.of([`D${PAUL}`, `D${PAUL}`, `D${MAPLE}`, "DOTHER"]) } : { type: "app_mention", channel_type: "channel", channel: dice.of(["C0DEPLOY", "C0NONE", "G1", "12"]) }, { user: dice.of([PAUL, PAUL, MAPLE, "U0NOBODY", "5"]) });
      let input = dice.yes(0.97) ? event(e, dice.yes(0.97) ? TEAM : dice.of([null, "T1", 5])) : dice.of([{}, { record: null }, { record: 5 }, { record: { body: { payload: { type: "url_verification", challenge: "x" } } } }, { record: { body: "x" } }]);
      if (dice.yes(0.06)) {
        const { code } = (await p.op("pair", {})).result;
        input = event({ ...e, type: "message", channel_type: "im", text: dice.of(["", " ", "`", "*_~\n"]) + dice.of(["pair ", "PAIR  ", "Pair\n", "pair", "pair \u00a0"]) + dice.of([code, code.toUpperCase(), `${code}0`, "0123456789abcdef"]) + dice.of(["", "`", " *"]) });
      }
      const who = { ...RUN, ...(dice.yes(0.04) ? { door: null } : {}), ...(dice.yes(0.02) ? { via: "call" } : {}) };
      tally(seen, await run(p, "intake", input, who, steps(SECRETS, { meddle: badDay(dice, 0.12) })));
      if (dice.yes(0.1)) await p.op("state");
    }
    console.log(seen);
  },
  "anything its agent posts": async (p) => {
    const dice = new Dice(12);
    const seen = {};
    const turns = ["none"];
    await connected(p);
    await paired(p, steps(SECRETS));
    for (let i = 0; i < 700; i++) {
      if (i === 350) await p.swap();
      if (i % 25 === 0) {
        const out = await run(p, "intake", dice.of([mention(MAPLE, "hi", `${1790005000 + i}.1`), dm(PAUL, "yes", `${1790005000 + i}.1`), dm(MAPLE, "yes", `${1790005000 + i}.1`)]), RUN, steps(SECRETS));
        if (out.turn) turns.push(out.turn);
      }
      if (i === 600) await p.op("unpair", {});
      const turn = dice.yes(0.95) ? dice.of(turns) : dice.json(1);
      const options = Array.from({ length: dice.int(4) }, () => (dice.yes(0.95) ? { id: dice.of(["yes", "no", "w"]), label: dice.of(["Yes", "No", 5]), ...(dice.yes(0.3) ? { words: dice.of([true, 1]) } : {}), ...(dice.yes(0.1) ? { computer: true } : {}) } : null));
      const body = dice.of([
        () => ({ turn, text: dice.yes(0.9) ? dice.text(300) : dice.json(1), ...(dice.yes(0.3) ? { room: dice.of(["C0DEPLOY", "C1", "", "a b", 5]) } : {}), ...(dice.yes(0.2) ? { kind: dice.of(["message", "other", null]) } : {}), ...(dice.yes(0.1) ? { interim: dice.of([true, 1]) } : {}), ...(dice.yes(0.2) ? { attachments: dice.of([[], [{}], "x"]) } : {}) }),
        () => ({ turn, text: `${dice.text(40)}${dice.of(["word ", "```\ncode\n", "\n\n", "é", "😀"]).repeat(dice.int(4000))}` }),
        () => ({ kind: "turn.prompt", turn, prompt: "p", text: dice.text(60), asks: dice.yes(0.9) ? "npub1paul" : dice.json(0), options: dice.yes(0.95) ? options : dice.json(1) }),
        () => ({ kind: "turn.end", turn, outcome: dice.of(["idle", "error", "error"]), error: dice.of([dice.text(50), "no credit. ", null]) }),
        () => ({ kind: "ask", agent: dice.of([DOOR.to, DOOR.to, "x"]), asks: dice.of(["npub1paul", "npub1paul", null]), what: dice.of(["accounts", "spend", "delete", "cap", "other"]), micros: dice.of([5e6, 1234567, null]), title: dice.of(["", "Notes", null]), fragment: "notes--1", elsewhere: dice.yes() }),
        () => ({ kind: dice.of(["turn.start", "turn.prompt.closed", "commands", "turn.step"]), turn }),
        () => dice.json(1),
      ])();
      const channel = body?.kind && body.kind !== "message" ? "work" : dice.of(["chat", "chat", "chat", "work"]);
      const principal = body?.kind === "ask" ? dice.of(["npub1self", "npub1self", DOOR.to]) : dice.of([DOOR.to, DOOR.to, DOOR.to, DOOR.to, "npub1x"]);
      const who = { ...RUN, ...(dice.yes(0.03) ? { door: null } : {}), ...(dice.yes(0.02) ? { via: "call" } : {}) };
      tally(seen, await run(p, "mirror", dice.yes(0.98) ? { record: { seq: i, channel, principal, body } } : {}, who, steps(SECRETS, { meddle: (kind, args) => (args.url?.endsWith("chat.postMessage") && dice.yes(0.08) ? { value: { status: 200, headers: {}, body: JSON.stringify({ ok: false, error: dice.of(REFUSALS) }) } } : badDay(dice, 0.06)(kind)) })));
      if (dice.yes(0.1)) await p.op("state");
    }
    console.log(seen);
  },
  "connect, whatever is there": async (p) => {
    const dice = new Dice(13);
    const seen = {};
    for (const api of [undefined, "", "x", "http://", "https://slack.com:443/x", "https://Slack.COM:8443", "ftp://a", "mailto:a@b", "https://bücher.example/", "http://[::1]:80/", "https://a b", "blob:https://a.b/c", "http://1.2.3/", "file:///x"]) {
      tally(seen, await run(p, "connect", { ...(api === undefined ? {} : { api }), attempt: "😀".repeat(40) }, {}, () => ({ value: { status: 200, headers: {}, body: JSON.stringify({ ok: true, team_id: "T1", user_id: "U1", team: "  A\u0000B ", user: dice.of(["", 5, "\u202ex"]) }) } })));
      await p.op("state");
      await p.op("route");
    }
    for (let i = 0; i < 100; i++) {
      tally(seen, await run(p, "connect", { attempt: dice.text(50) }, dice.yes(0.1) ? { agent: "x" } : {}, steps(SECRETS, { meddle: (kind) => (kind === "fetch" ? badDay(dice, 1)(kind) : null) })));
      await p.op("state");
    }
    console.log(seen);
  },
  "any calls at all": async (p) => {
    const dice = new Dice(14);
    const id = () => dice.of([PAUL, MAPLE, "C1", "U2", "5", "12", "a b", dice.text(6)]);
    const hints = {
      channel: () => dice.of(["C1", "C2"]), key: () => dice.of(["C1:1", "C1:2", dice.text(300)]), room: () => dice.of(["C1", "C2"]), user: () => dice.of([PAUL, MAPLE]), dm: () => dice.of(["D1", "D2"]), turn: () => dice.of(["t1", "t2", "t3"]),
      at: () => dice.of(["C1", "C2"]), "ids[]": id, names: () => Object.fromEntries(Array.from({ length: dice.int(9) }, () => [id(), dice.yes(0.8) ? dice.text(80) : dice.json(1)])),
      error: () => dice.of(["", "it failed", dice.text(300)]), api: () => "https://slack.example",
      bot: () => ({ team: dice.of(["T1", "T1", "T1", "T2", 5]), user: dice.of(["U1", "U1", "U1", "U2"]), teamName: dice.json(0), name: dice.text(70) }),
      code: () => code, record: () => ({ body: { payload: { type: dice.of(["url_verification", "x"]), challenge: dice.of(["abc", 5]) } } }),
    };
    let code = "none";
    const who = [{}, {}, {}, { agent: "juniper--k3x9" }];
    const weights = { room: 4, pair: 1, propose: 6, confirm: 4, known: 2, seen: 3, refused: 2, verified: 1 };
    const all = {};
    for (let i = 0; i < 100; i++) {
      for (const [k, n] of Object.entries(await anyCalls(p, dice, 16, { hints, who, weights }))) all[k] = (all[k] ?? 0) + n;
      code = (await p.op("state")).result.pairing?.code ?? code;
      if (dice.yes(0.3)) {
        const { code: fresh } = (await p.op("pair", {})).result ?? {};
        if (fresh) await p.op("propose", { code: fresh, user: PAUL, dm: "D1", name: dice.text(70) });
        await p.op("confirm", { user: PAUL });
      }
      if (i % 12 === 0) p.at += 3600_000;
    }
    console.log(all);
  },
});
