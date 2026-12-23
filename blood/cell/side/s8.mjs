// agents: questions, listed records, asks and mandates, hand-offs, lends, confirms
import { fix, on, join, agent, socket } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), x = await h.person("xan@e2e.test"), v = await h.person("vic@e2e.test");
  const j = await agent(h, a, "juniper"), r2 = await agent(h, a, "rowan"), fred = await agent(h, x, "fred");
  // juniper is juno--ab2c's agent, as if a computer had run it
  await h.tell("create juno", "POST", "/api/fragments", { key: a, body: { name: "juno--ab2c", template: "agent", title: "Juno" } });
  await h.sql("registry", "INSERT INTO agent_fragments (identity, fragment) VALUES (?, 'juno--ab2c')", [j.id], "REGISTRY");
  const juno = on(h, "juno--ab2c"); await h.sql(juno.n, "INSERT OR REPLACE INTO meta (key, value) VALUES ('agent_identity', ?)", [j.id]);
  await juno.api("status", "GET", "status", { key: a });
  // questions
  const q = on(h, "quiz--ab2c"), make = async (f, w, json, more = {}) => { await h.tell(`create ${f.n}`, "POST", "/api/fragments", { key: a, body: { name: f.n, ...more } }); if (json) await f.ship(w, a, { "fragment.json": json }); };
  await make(q, "quiz", `{"channels":{"work":{"read":"viewer","post":"editor","from":"agent"},"chat":{"read":"viewer","post":"viewer"},"desk":{"read":"editor","post":"editor"},"open":{"read":"public","post":"public"}}}`);
  await join(h, q, a, b, "editor"); await join(h, q, a, v, "viewer");
  const put = (f, w, key, id, role) => f.api(`member ${w}`, "PUT", `members/${id}`, { key, body: { role } });
  await put(q, "juniper", a, j.id, "editor"); await put(q, "rowan", a, r2.id, "viewer"); await put(q, "fred by ann", a, fred.id, "editor");
  const post = (f, w, key, c, id, body, o = {}) => f.api(`post ${w}`, "POST", `channels/${c}${o.q ?? ""}`, { key, body: { id, body }, headers: o.mandate ? { "x-fragment-mandate": o.mandate } : {} });
  const seq = (r) => r.json?.record?.seq ?? 0;
  const card = seq(await post(q, "card", j, "work", "card", { kind: "turn.prompt", prompt: "p1", text: "Delete it?", asks: a.id })), step = seq(await post(q, "step", j, "work", "step", { kind: "turn.step", text: "asks no one" }));
  const dv = seq(await post(q, "asks a viewer", j, "desk", "av", { text: "Viewer, may I?", asks: v.id })), de = seq(await post(q, "asks an editor", j, "desk", "ae", { text: "Editor?", asks: b.id }));
  await post(q, "work by a person", a, "work", "wp", { text: "no" });
  const ans = (channel, seq) => ({ kind: "prompt_response", option: "yes", answers: { channel, seq } });
  let i = 0; for (const [w, key, body, o] of [["editor answers the owner's", b, ans("work", card)], ["the agent itself", j, ans("work", card)], ["the agent for her", j, ans("work", card), { q: `?for=${a.id}` }], ["the owner", a, ans("work", card)], ["the viewer, who can't read it", v, ans("desk", dv)], ["the editor", b, ans("desk", de)], ["no one", a, ans("work", step)], ["nothing", a, ans("work", 999)], ["nowhere", a, ans("nowhere", 1)], ["a shape", a, { answers: { channel: "work", seq: "1" } }], ["a quiz", a, { answers: { q1: "b" } }], ["no channel", a, { answers: { seq: 1 } }], ["another's name", a, { asks: "nobody" }], ["asks many", a, { asks: [a.id, b.id] }]]) await post(q, `answers: ${w}`, key, "chat", `an${i++}`, body, o);
  await q.api("held", "POST", "channels/chat/held", { key: a, body: { ids: ["an3"] } }); await q.quiet();
  // listed
  const l = on(h, "listed--ab2c"); await make(l, "listed", `{"channels":{"work":{"read":"viewer","post":"editor","from":"agent","listed":{"kinds":["turn.start","turn.asked","turn.end"],"fields":["asks"]},"newest":["turn.helpers"]},"desk":{"read":"editor","post":"editor","listed":{"kinds":["note"],"fields":["text"]}}}}`);
  await join(h, l, a, b, "editor"); await join(h, l, a, v, "viewer"); await put(l, "juniper", a, j.id, "editor");
  const list = async (w) => { await new Promise((r) => setTimeout(r, 2500)); for (const [who, key] of [["ann", a], ["bob", b], ["vic", v], ["juniper", j]]) { const r = await h.ask("GET", "/api/fragments", { key }); h.note(`${w}: ${who} lists`, r.json?.fragments?.find((f) => f.name === l.n)?.listed ?? r.json?.fragments?.find((f) => f.name === l.n) ?? r.status); } };
  await post(l, "start", j, "work", "w1", { kind: "turn.start", turn: "t1", agent: j.id, asker: v.id }); await list("a start");
  await post(l, "step", j, "work", "w2", { kind: "turn.step", text: "x" }); await post(l, "asked", j, "work", "w3", { kind: "turn.asked", turn: "t1", asks: v.id, text: "never listed" }); await post(l, "note", b, "desk", "d1", { kind: "note", text: "for editors", more: 1 }); await post(l, "long note", a, "desk", "d2", { kind: "note", text: "n".repeat(500) }); await post(l, "helpers", j, "work", "w4", { kind: "turn.helpers", n: 1 }); await list("asked and noted");
  for (const key of [a, v, x]) await l.api("newest", "GET", "channels/work/newest", { key });
  await l.api("vic up", "PUT", `members/${v.id}`, { key: a, body: { role: "editor" } }); await list("vic an editor");
  await l.api("bob goes", "DELETE", `members/${b.id}`, { key: a }); await list("bob gone");
  await l.ship("no desk", a, { "fragment.json": `{"channels":{"work":{"read":"editor","post":"editor","from":"agent","listed":{"kinds":["turn.start","turn.asked","turn.end"],"fields":["asks"]}}}}` }); await list("no desk"); await l.quiet(); await h.rows("listed", l.n);
  // asks: whose turn an agent's is
  const c = on(h, "carry--ab2c"); await make(c, "carry", `{"channels":{"chat":{"read":"viewer","post":"viewer"},"work":{"read":"viewer","post":"viewer","from":"agent"}}}`);
  await join(h, c, a, b, "viewer"); for (const [w, id] of [["juniper", j.id], ["rowan", r2.id]]) await put(c, w, a, id, "editor");
  await put(c, "juniper again", a, j.id, "editor");
  await c.api("lend", "PUT", `members/${j.id}/lend`, { key: a, body: { spend: true, accounts: false } }); await c.api("lend by bob", "PUT", `members/${j.id}/lend`, { key: b, body: { spend: true, accounts: true } }); await c.api("lend itself", "PUT", `members/${j.id}/lend`, { key: j, body: { spend: true, accounts: true } });
  await post(c, "ann asks", a, "chat", "a1", { text: "Juniper, ask Rowan for me", to: [j.id] }); await post(c, "bob asks", b, "chat", "b1", { text: "Juniper, have Rowan look", to: [j.id] }); await post(c, "to all", b, "chat", "b2", { text: "anyone?" });
  const mask = (r) => r.text.replace(/fm1\.[^"]*/g, (m) => { const p = m.split("."); return ["fm1", p[1], p[2], p[3], p[4], p[5], "<until>", "<mark>"].join("."); });
  const read = async (w, key, qs = "after=0") => { const r = await h.ask("GET", `/api/f/${c.n}/channels/chat?${qs}`, { key }); h.note(`${w} reads`, [r.status, mask(r)]); return r.json?.records ?? []; };
  const jr = await read("juniper", j), beside = (rs, t) => rs.find((r) => r.body.text === t)?.mandate; const anas = beside(jr, "Juniper, ask Rowan for me"), bobs = beside(jr, "Juniper, have Rowan look");
  h.note("mandates", [Boolean(anas), Boolean(bobs)]); await h.rows("asks after a read", c.n, "FRAGMENT", (await h.sql(c.n, "SELECT name FROM sqlite_master")).map((t) => t.name).filter((n) => !n.startsWith("asks")));
  await post(c, "hand off for ann", j, "chat", "j1", { text: "Rowan: this, for Ann", to: [r2.id] }, { mandate: anas }); await post(c, "hand off for bob", j, "chat", "j2", { text: "Rowan: over to you", to: [r2.id] }, { mandate: bobs }); await post(c, "hand off for none", j, "chat", "j3", { text: "Rowan: just me", to: [r2.id] });
  await post(c, "a mandate not theirs", r2, "chat", "j4", { text: "mine now" }, { mandate: anas }); await post(c, "a bad mandate", j, "chat", "j5", { text: "x" }, { mandate: "fm1.x" }); await post(c, "a person's mandate", a, "chat", "j6", { text: "x" }, { mandate: anas });
  await read("rowan", r2); await read("juniper back", j, "before=100"); await read("bob", b);
  await post(c, "claims", j, "work", "c1", { kind: "turn.start", turn: "t1", agent: j.id, asker: a.id, record: { channel: "chat", seq: 1 }, seq: 1 }); await post(c, "claims bob's", j, "work", "c2", { kind: "turn.start", turn: "t2", agent: j.id, asker: b.id, record: { channel: "chat", seq: 2 }, seq: 2, trigger: { channel: "chat", seq: 2 } });
  h.note("asks", await h.sql(c.n, "SELECT * FROM asks ORDER BY rowid")); h.note("told", await h.sql(c.n, "SELECT agent, fragment, version, gate, told, attempts, handed FROM asks_told ORDER BY rowid").catch((e) => String(e).slice(0, 90)));
  h.note("juno's turns", await h.sql(juno.n, "SELECT * FROM turns ORDER BY rowid"));
  // what an agent does for someone: a confirm, on a card in the chat
  const forr = (w, m, p, body, o = {}) => c.api(w, m, `${p}?for=${o.of ?? a.id}`, { key: o.key ?? j, body, headers: o.mandate ? { "x-fragment-mandate": o.mandate } : {} });
  await forr("deletes for ann", "DELETE", ""); await forr("deletes for ann, proven", "DELETE", "", undefined, { mandate: anas }); await forr("cap for ann", "PUT", "cap", { id: "k1", micros: 5000000 }, { mandate: anas }); await forr("cap for bob", "PUT", "cap", { id: "k1", micros: 5000000 }, { of: b.id, mandate: bobs }); await forr("public for ann", "PUT", "visibility", { visibility: "public" }, { mandate: anas }); await forr("deletes by rowan", "DELETE", "", undefined, { key: r2 });
  await forr("status for ann", "GET", "status", undefined, { mandate: anas }); await forr("status for bob", "GET", "status", undefined, { of: b.id, mandate: bobs });
  const cards = (await h.ask("GET", `/api/f/${c.n}/channels/work?after=0`, { key: a })); h.note("work", mask(cards)); const asks = (cards.json?.records ?? []).filter((r) => r.body.kind === "ask"); h.note("cards", asks.length);
  for (const [w, key, option, k] of [["bob", b, "allow", 0], ["ann", a, "allow", 0], ["ann again", a, "allow", 0], ["ann otherwise", a, "deny", 0], ["ann denies", a, "deny", 1], ["ann nonsense", a, "zebra", 1]]) if (asks[k]) await post(c, `answers a card: ${w}`, key, "chat", `ac-${w.replace(/ /g, "-")}`, { kind: "prompt_response", option, answers: { channel: "work", seq: asks[k].seq } });
  await forr("deletes, answered", "DELETE", "", undefined, { mandate: anas }); await c.api("status", "GET", "status", { key: a });
  await post(c, "ends", j, "work", "c3", { kind: "turn.end", turn: "t1", outcome: "done" }); await post(c, "ends bob's", j, "work", "c4", { kind: "turn.end", turn: "t2", outcome: "done" });
  // live: an ask handed on a socket
  const s = await socket(h, "juniper listens", c.n, { key: j }); await s.until("hello"); s.send({ type: "subscribe", channel: "chat", last: 1 }); await s.until("subscribed"); await post(c, "live ask", b, "chat", "b9", { text: "Juniper, live", to: [j.id] }); await s.until("record"); await s.end((g) => g.map((t) => mask({ text: t })));
  h.note("asks at the end", await h.sql(c.n, "SELECT * FROM asks ORDER BY rowid")); await c.api("juniper goes", "DELETE", `members/${j.id}`, { key: a }); h.note("asks once gone", await h.sql(c.n, "SELECT * FROM asks ORDER BY rowid"));
  await c.api("events", "GET", "events", { key: a }); await juno.api("events", "GET", "events", { key: a });
  await c.quiet(); await h.rows("carry", c.n, "FRAGMENT", ["seen_requests"]); await h.rows("juno", juno.n);
};
