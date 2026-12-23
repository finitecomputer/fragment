// The SimpleX connector in Blood beside templates/simplex/app.mjs.   side_by_side.mjs SIMPLEX.wasm
import assert from "node:assert/strict";
import { Dice, anyCalls, proof } from "../../app/test/lab/proof.mjs";
import { Door, sha256 } from "./door.mjs";

const DOOR = "juniper-sx--k3x9--0123456789ab";
const BOUND = { to: "npub1juniper", relayed: { via: "simplex", for: "npub1paul", agent: "juniper--k3x9" } };
const RUN = { principal: "npub1self", via: "channel", door: BOUND };
const SHA = ["a", "b", "c"].map((c) => c.repeat(64));
const delivered = (m) => ({ record: { seq: 3, body: { source: "simplex", payload: { id: "m1", kind: "text", text: "hello", at: "2026-11-21T00:00:00Z", file: null, door: DOOR, ...m } } } });
const reply = (body, more = {}) => ({ record: { seq: 7, channel: "chat", principal: BOUND.to, body: { text: "It'll be sunny.", turn: "t1", ...body }, ...more } });

const run = async (p, name, input, who, answers) => {
  const { ok, threw, error } = await p.job(name, input, who, answers);
  return ok?.output ?? { failed: ok?.failed ?? threw ?? error };
};
const tally = (seen, out) => {
  const how = out.ignored ?? out.why ?? out.error ?? (out.failed ? `failed: ${out.failed}` : Object.keys(out).filter((k) => out[k]).join(" "));
  seen[String(how).slice(0, 60)] = (seen[String(how).slice(0, 60)] ?? 0) + 1;
};

/** A door on a bad day: damaged on the way, silent, or saying anything. */
const badDay = (dice, door, p) => (kind, args) => {
  const good = () => door.step(kind, args);
  if (kind !== "fetch" || !dice.yes(p)) return good();
  const said = (status, x, blob) => {
    const body = typeof x === "string" ? x : JSON.stringify(x);
    return { value: { status, headers: { "x-door-sha256": sha256(body) }, body, ...(blob ? { blob } : {}) } };
  };
  return dice.of([
    () => ({ error: "fetch: its tries ran out" }),
    () => ({ value: { ...good().value, status: 422 } }),
    () => ({ value: { ...good().value, headers: dice.of([{}, { "x-door-sha256": SHA[0] }]) } }),
    () => said(dice.of([200, 202, 409, 410, 500]), dice.json(2)),
    () => said(dice.of([200, 202]), dice.of(["", "null", "{", "5", "[]"])),
    () => said(dice.of([400, 409, 503]), { error: dice.of(["no_file", "no_files", "no_doors", dice.text(60), 5]), message: dice.of([dice.text(300), null, { a: 1 }, [1, null, "x"], true, 1.5]) }),
    () => said(200, { door: dice.of([{ door: DOOR }, null, DOOR]), started: dice.json(1), runner: runnerOf(dice) }),
    () => said(200, "bytes", dice.of([null, { sha256: SHA[0], size: 5, type: null }, { sha256: SHA[1], size: 0, type: "image/png" }])),
  ])();
};
const runnerOf = (dice) => dice.of([null, 5, {}, { phase: "linked", name: dice.of(["Paul", dice.text(300), 5]) }, { phase: "inviting", link: dice.of(["simplex:/x", "", null, dice.text(30), "x".repeat(1990)]), short: dice.of(["", null, "https://s.example"]), qr: dice.of([null, "x", { size: 21, dark: "1".repeat(441) }, { size: 21, dark: "2".repeat(441) }, { size: 20, dark: "0".repeat(400) }, { size: 21.5, dark: "" }, { dark: 5 }]) }, { phase: dice.of(["idle", null]) }]);

await proof("simplex", process.argv[2], {
  "connected, linked, heard and answered": async (p) => {
    const door = new Door(DOOR);
    const answers = (kind, args) => door.step(kind, args);
    assert.deepEqual(await run(p, "connect", { name: "juniper" }, {}, answers), { connected: true, started: true });
    door.staged = true;
    assert.match((await run(p, "connect", { name: "juniper" }, {}, answers)).error, /^the door answered 409: its owner's SimpleX chat/);
    assert.deepEqual((await p.op("state")).result.why.code, "staged");
    await run(p, "connect", { name: "juniper", keep: true }, {}, answers);
    const waiting = Array.from({ length: 58 }, () => ({ phase: "inviting", link: "simplex:/invitation#1", short: "https://smp.example/i#1", qr: { size: 21, dark: "0".repeat(441) } }));
    door.looks = [{ phase: "inviting" }, ...waiting, { phase: "linked", name: "Paul's phone" }];
    assert.deepEqual(await run(p, "link", {}, {}, answers), { linked: true });
    door.runner = { phase: "linked", name: "Paul's phone", files: true };
    assert.deepEqual((await p.op("state")).result.linked.name, "Paul's phone");
    await p.swap();
    door.files.set(SHA[0], { size: 5, type: "audio/ogg" });
    assert.deepEqual(await run(p, "intake", delivered({ file: { sha256: SHA[0], name: "voice.ogg" } }), RUN, answers), { relayed: true, file: true });
    assert.deepEqual(await run(p, "intake", delivered({}), RUN, answers), { ignored: "taken already" });
    door.hold = 7;
    assert.deepEqual(await run(p, "mirror", reply({ attachments: [{ sha256: SHA[1], name: "a.png", type: "image/png", size: 4 }] }), RUN, answers), { sent: 1 });
    assert.deepEqual(door.replies.at(-1).files, [{ sha256: SHA[1], name: "a.png", type: "image/png", size: 4 }]);
    door.hold = 0;
    door.runner.files = false;
    assert.deepEqual(await run(p, "mirror", reply({ attachments: SHA.map((sha256) => ({ sha256 })) }, { seq: 8 }), RUN, answers), { sent: 1 });
    assert.equal(door.replies.at(-1).text, "It'll be sunny.\n\n(I sent 3 files in our chat.)");
    door.hold = 99;
    assert.deepEqual(await run(p, "mirror", reply({}, { seq: 9 }), RUN, answers), { sent: 0, why: "the door still holds it unsent" });
    assert.deepEqual(await run(p, "unlink", {}, {}, answers), { unlinked: true });
    assert.deepEqual(await run(p, "check", {}, {}, answers), { linked: false });
    assert.deepEqual(door.kept, ["m1"]);
  },
  "a link watched for, whatever its door says": async (p) => {
    const dice = new Dice(21);
    const seen = {};
    for (let i = 0; i < 140; i++) {
      if (i === 70) await p.swap();
      const door = new Door(DOOR);
      Object.assign(door, { begun: true, looks: Array.from({ length: dice.int(35) }, () => (dice.yes(0.8) ? { phase: dice.of(["idle", "inviting"]) } : runnerOf(dice))) });
      if (dice.yes(0.5)) door.looks.push(...Array.from({ length: dice.int(80) }, () => ({ phase: "inviting", link: "simplex:/x" })), runnerOf(dice));
      const op = dice.of(["link", "link", "link", "check", "unlink", "connect"]);
      const between = dice.int(60);
      let n = 0;
      const meddling = badDay(dice, door, dice.of([0, 0, 0.03]));
      const answers = async (kind, args) => {
        // another link or an unlink asked meanwhile
        if (++n === between && dice.yes(0.3)) await p.op("asking", dice.yes() ? { unlink: true } : {});
        return meddling(kind, args);
      };
      tally(seen, await run(p, op, op === "connect" ? { name: dice.text(30) || "x", ...(dice.yes(0.3) ? { keep: dice.yes() } : {}) } : {}, {}, answers));
      if (dice.yes(0.3)) await p.op("state");
    }
    console.log(seen);
  },
  "anything the door delivers": async (p) => {
    const dice = new Dice(22);
    const door = new Door(DOOR);
    const seen = {};
    Object.assign(door, { begun: true, runner: { phase: "linked", files: true } });
    door.files.set(SHA[0], { size: 5, type: "audio/ogg" }).set(SHA[1], {});
    for (let i = 0; i < 500; i++) {
      if (i === 40) await p.op("connected", { door: dice.of([DOOR, DOOR]) });
      if (i === 250) await p.swap();
      const file = dice.yes(0.6) ? null : dice.of([undefined, "x", {}, { sha256: "x" }, ...SHA.map((sha256) => ({ sha256, name: dice.of([dice.text(300), "", 5]), type: dice.of([undefined, "", "image/png", "x".repeat(200)]) }))]);
      const m = { id: dice.of([`m${i}`, `m${i}`, `m${i}`, `m${dice.int(i + 1)}`, "", 5, "é".repeat(40), "😀".repeat(33)]), text: dice.of([dice.text(200), dice.text(20), "", "  ", 5, `${"é".repeat(40_000)}`]), file, door: dice.of([DOOR, DOOR, DOOR, DOOR, DOOR, DOOR, "another", null]) };
      const who = { ...RUN, ...(dice.yes(0.05) ? { door: null } : {}), ...(dice.yes(0.02) ? { via: "call" } : {}) };
      tally(seen, await run(p, "intake", dice.yes(0.97) ? delivered(m) : dice.of([{}, { record: null }, { record: { body: 5 } }]), who, badDay(dice, door, 0.1)));
    }
    console.log(seen);
  },
  "anything its agent posts": async (p) => {
    const dice = new Dice(23);
    const door = new Door(DOOR);
    const seen = {};
    Object.assign(door, { begun: true });
    for (let i = 0; i < 500; i++) {
      door.runner = { phase: dice.yes(0.9) ? "linked" : "idle", files: dice.yes(0.8) };
      door.hold = dice.of([0, 0, 0, 1, 5]);
      const file = () => dice.of([{ sha256: dice.of(SHA), name: dice.of([dice.text(300), "", undefined]), type: dice.of([undefined, 5, "image/png", "x".repeat(200)]), size: dice.of([undefined, 5, 5.5, "5", 1e21]) }, null, "x", { sha256: SHA[0].toUpperCase() }]);
      const body = dice.of([
        () => ({ turn: dice.yes(0.95) ? "t1" : 5, text: dice.of([dice.text(200), "", " x ", 5]), ...(dice.yes(0.5) ? { attachments: dice.of([[], "x", Array.from({ length: dice.int(12) }, file)]) } : {}), ...(dice.yes(0.2) ? { kind: dice.of(["message", "x", null]) } : {}), ...(dice.yes(0.1) ? { interim: dice.of([true, 1]) } : {}) }),
        () => ({ kind: "turn.prompt", turn: "t1", text: dice.text(60), asks: "npub1paul", options: [{ id: "yes", label: "Yes" }, { id: "w", words: dice.yes() }] }),
        () => ({ kind: dice.of(["turn.end", "turn.start", "commands"]), turn: "t1", outcome: dice.of(["idle", "error"]), error: dice.text(50) }),
        () => ({ kind: "ask", agent: BOUND.to, asks: "npub1paul", what: "spend", title: "Notes" }),
        () => dice.json(1),
      ])();
      const input = { record: { seq: dice.of([i, i, "x", undefined]), channel: body?.kind && body.kind !== "message" ? "work" : "chat", principal: body?.kind === "ask" ? "npub1self" : dice.of([BOUND.to, BOUND.to, BOUND.to, BOUND.to, "npub1x"]), body } };
      const who = { ...RUN, ...(dice.yes(0.03) ? { door: null } : {}), ...(dice.yes(0.02) ? { via: "call" } : {}) };
      tally(seen, await run(p, "mirror", input, who, badDay(dice, door, 0.08)));
    }
    console.log(seen);
  },
  "any calls at all": async (p) => {
    const dice = new Dice(24);
    let n = 1;
    const hints = {
      n: () => dice.of([n, n, n, n - 1, n + 1]), door: () => dice.of([DOOR, DOOR, "other"]), id: () => `m${dice.int(40)}`,
      qr: () => dice.of([null, { size: 21, dark: "01".repeat(221).slice(0, 441) }, { size: 21, dark: "x" }, { size: 22 }, { size: 21, dark: "1".repeat(441), more: 5 }]),
      link: () => dice.of(["simplex:/x", dice.text(1990)]), name: () => dice.text(190), code: () => dice.of([null, "staged", dice.text(40)]), why: () => dice.text(300),
    };
    const all = {};
    for (let i = 0; i < 60; i++) {
      for (const [k, c] of Object.entries(await anyCalls(p, dice, 20, { hints, weights: { linked: 3, invited: 3, seen: 6 } }))) all[k] = (all[k] ?? 0) + c;
      n = (await p.op("current")).result.n;
      if (dice.yes(0.3)) await p.op("linked", { n, name: dice.text(200) });
      if (dice.yes(0.3)) await p.op("invited", { n, link: "simplex:/x", short: dice.text(20), qr: { size: 25, dark: "1".repeat(625) } });
      await p.op("state");
    }
    console.log(all);
  },
});
