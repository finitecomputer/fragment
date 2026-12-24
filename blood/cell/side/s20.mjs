// an agent the platform runs (the finite agent's module): put there, asked in a chat, its tools, a turn whose model fails, and taken off
import { on } from "./lib.mjs";

export default async (h) => {
  const a = await h.person("ann@e2e.test", h.run.op), b = await h.person("bob@e2e.test");
  const make = async (label, template) => (await h.tell(`make ${label}`, "POST", "/api/fragments", { key: a, body: { name: `${label}--ab2c`, template, title: `My ${label}` } })).json.name;
  const juno = await make("juno", "agent"), brain = await make("bees", "brain"), todo = await make("list", "todo"), room = await make("room", "chat");
  const at = `/api/platform/agents/${juno}`;
  await h.tell("where it runs", "GET", at, { key: a });
  await h.tell("put there by another", "PUT", at, { key: b });
  const put = await h.tell("put there", "PUT", at, { key: a });
  await h.tell("put there again", "PUT", at, { key: a });
  await h.tell("where it runs now", "GET", at, { key: a });
  const f = on(h, room);
  await f.api("the agent added", "PUT", `members/${put.json.identity}`, { key: a, body: { role: "editor" } });
  await on(h, brain).ship("a page", a, { "hives/queen.md": "# The queen\n\nThe queen's paint is blue this year.\n" });
  await on(h, brain).quiet();
  let seen = 0;
  const records = async (channel, after = 0) => (await h.ask("GET", `/api/f/${room}/channels/${channel}?after=${after}&limit=250`, { key: a })).json?.records ?? [];
  // one ask, and all that came of it: the turn's work and what the agent said
  const asked = async (id, text) => {
    const posted = await f.api(`ask ${id}`, "POST", "channels/chat", { key: a, body: { id, body: { text } } });
    const end = await h.until(`${id}'s turn ended`, async () => (await records("work", seen)).find((r) => r.body.kind === "turn.end"), 20000);
    if (!end) throw new Error(`${id}: no turn, so none after it`);
    const work = (await records("work", seen)).filter((r) => !/^(text|thinking)\.delta$/.test(r.body.kind));
    h.note(`${id}: its work`, work.map((r) => [r.body, r.principal]));
    h.note(`${id}: what was said`, JSON.parse(JSON.stringify((await records("chat", posted.json?.record?.seq ?? 0)).map((r) => [r.body, r.principal])).replace(/…[\d:.T-]*Z/g, "…Z")));
    seen = end.seq;
  };
  const tool = async (id, name, args) => { await h.ctl({ do: "ai_tools", text: "Let me look.", n: [[name, args]] }); await asked(id, `use ${name}`); };
  await asked("t1", "What is in the garden today?");
  await asked("t2", "And tomorrow? Say it in **bold**, with a list:\n- one\n- two");
  await tool("t3", "fragment-list", {});
  await tool("t4", "fragment-describe", { fragment: todo });
  await tool("t5", "fragment-describe", { fragment: "nobody--aaaa" });
  await tool("t6", "fragment-read", { fragment: brain, path: "hives/queen.md" });
  await tool("t7", "fragment-search", { q: "queen paint", in: [brain] });
  await tool("t8", "fragment-call", { fragment: todo, op: "add", input: { text: "feed the bees" } });
  await tool("t9", "fragment-query", { fragment: todo, query: "list", input: {} });
  await tool("t10", "fragment-create", { template: "todo", title: "Made by Juno" });
  await tool("t11", "fragment-search-messages", { q: "garden" });
  await tool("t12", "no-such-tool", { a: 1 });
  await h.ctl({ do: "ai_fail", n: [500, 500, 500, 500, 500, 500] });
  await asked("t13", "Its model is down");
  await h.ctl({ do: "ai_clear" });
  await asked("t14", "Are you back?");
  await h.tell("taken off by another", "DELETE", at, { key: b });
  await h.tell("taken off", "DELETE", at, { key: a });
  await h.tell("where it ran", "GET", at, { key: a });
  await h.rows("the agent's fragment", juno, "FRAGMENT", ["_schema", "meta"]);
};
