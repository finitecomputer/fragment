// computers over the platform's API and at their own origin: made, listed, asked as others, their agents, connections, accounts and port tickets
import { shell, begun, back, named } from "./lib.mjs";
import { agent, socket } from "../../cell/side/lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), j = await agent(h, a, "a hand's agent");
  const at = "/api/computers", api = (w, m, p = "", body, key = a) => h.tell(w, m, at + p, { key, body });
  await api("none yet", "GET"); await h.tell("listed by none", "GET", at); await api("an agent's", "GET", "", undefined, j); await api("deleted", "DELETE"); await api("a body it has not", "POST", "", { more: 1 }); await api("not json", "POST", "", "{"); await api("for no agent's name", "POST", "", { agent: "Not A Name" }); await api("for an agent that is none", "POST", "", { agent: "nobody--ab2c" });
  const made = await api("made", "POST"), id = made.json.computer; h.note("made fields", Object.keys(made.json ?? {}));
  await api("made again", "POST", "", "  "); await api("listed", "GET"); await api("read", "GET", `/${id}`); await api("read by bob", "GET", `/${id}`, undefined, b); await api("bob's list", "GET", "", undefined, b);
  for (const p of ["/nothing", "/c-0000", `/${id}/nothing`, `/${id}/agents`, `/${id}/ports/80`, `/${id}/`, `/${"x".repeat(200)}`]) await api(`GET ${p.replace(id, "<id>").slice(0, 40)}`, "GET", p);
  for (const n of ["juno--ab2c", "rowan--ab2c"]) await h.tell(`create ${n}`, "POST", "/api/fragments", { key: a, body: { name: n, template: "agent", title: n.slice(0, 5) } });
  await h.tell("create todo", "POST", "/api/fragments", { key: a, body: { name: "todo--ab2c", template: "todo" } });
  const ag = (n) => `/${id}/agents/${n}`;
  for (const n of ["todo--ab2c", "nobody--ab2c", "Not A Name"]) await api(`${n} run`, "PUT", ag(encodeURIComponent(n)), {});
  await api("juno run", "PUT", ag("juno--ab2c"), {}); await api("juno run again", "PUT", ag("juno--ab2c")); await api("juno run by bob", "PUT", ag("juno--ab2c"), {}, b);
  // what an agent may use, and which accounts
  const s = shell(h, a), both = {};
  for (const [acct, add] of [["acct-a", undefined], ["acct-b", true]]) { const g = await begun(h, s, "several", acct, { body: { access: "write", ...(add && { add }) } }); await back(h, a, `back as ${acct}`, g.url, g.cookie); }
  const ids = (await s("accounts", "GET", "/api/connections")).json.providers.find((p) => p.provider === "several").accounts.map((x) => x.id); h.note("accounts held", ids.length);
  for (const body of [undefined, {}, { connections: null }, { connections: [] }, { connections: ["several", "one", "several"] }, { connections: ["nothing"] }, { connections: ["Not A Name"] }, { connections: "one" }, { connections: Array(300).fill("one") }, "{"]) await api(`connections ${JSON.stringify(body)?.slice(0, 50)}`, "PUT", `${ag("juno--ab2c")}/connections`, body);
  for (const [p, body] of [["several", { account: ids[0] }], ["several", { account: null }], ["several", { account: ids[1], accounts: [ids[1]] }], ["several", { account: ids[0], accounts: [ids[1]] }], ["several", { account: null, accounts: [ids[1], ids[0], ids[1]] }], ["several", { account: "data_installation_9" }], ["several", { account: null, accounts: ["data_installation_9"] }], ["several", { account: null, accounts: ["a b"] }], ["several", { account: null, accounts: [] }], ["several", {}], ["several", undefined], ["several", { account: null, accounts: Array(99).fill(ids[0]) }], ["one", { account: ids[0] }], ["one", { account: null }], ["mail", { account: null }], ["nothing", { account: null }]]) await api(`account at ${p} ${JSON.stringify(body)?.slice(0, 60)}`, "PUT", `${ag("juno--ab2c")}/accounts/${p}`, body);
  await api("rowan's connections, not run here", "PUT", `${ag("rowan--ab2c")}/connections`, { connections: null });
  await s("connections, juno's named", "GET", "/api/connections"); await s("one account disconnected", "DELETE", `/api/connections/several?account=${ids[1]}`); await api("read after it", "GET", `/${id}`);
  // rowan's own computer
  const own = await api("rowan's own", "POST", "", { agent: "rowan--ab2c" }), rid = own.json.computer; await api("rowan's own again", "POST", "", { agent: "rowan--ab2c" }); await api("rowan's own, bob", "POST", "", { agent: "rowan--ab2c" }, b); await api("todo's own", "POST", "", { agent: "todo--ab2c" }); await api("juno's own, while it runs elsewhere", "POST", "", { agent: "juno--ab2c" });
  await api("rowan on its own", "PUT", `/${rid}/agents/rowan--ab2c`, {}); await api("juno on rowan's", "PUT", `/${rid}/agents/juno--ab2c`, {}); await api("rowan off its own", "DELETE", `/${rid}/agents/rowan--ab2c`); await api("both listed", "GET");
  // its door, notices, image and disk
  for (const body of [{ door: "x", act: "link" }, {}, undefined, "{"]) await api(`door ${JSON.stringify(body)}`, "POST", `${ag("juno--ab2c")}/door`, body);
  await h.tell("notices", "GET", "/api/notices", { key: a }); for (const [p, m, body] of [["notices/seen", "POST", {}], ["notices/seen", "POST", undefined], ["notices/later", "POST", { version: "xyz" }], ["notices/later", "POST", { version: "0".repeat(12) }], ["awake/stop", "POST", { agent: a.id, since: 1 }], ["awake/stop", "POST", {}], ["image", "PUT", { image: "stub-next" }], ["image", "PUT", { image: "none" }], ["image", "PUT", {}], ["diagnose", "PUT", {}], ["files/delete", "POST", {}], ["files/delete", "POST", { path: "../x" }]]) await api(`${p} ${JSON.stringify(body)}`, m, `/${id}/${p}`, body);
  // a port's ticket, and its origin
  let t; for (const [port, body] of [["0", {}], ["70000", {}], ["x", {}], ["6080", { path: "x" }], ["6080", { path: "//x" }], ["6080", { path: "/a/../b" }], ["6080", { path: 5 }], ["6080", "{"], ["8080", undefined], ["6080", { path: "/?agent=juno--ab2c&b=%20" }]]) t = await api(`ticket at ${port} ${JSON.stringify(body)}`, "POST", `/${id}/ports/${port}/ticket`, body);
  await api("ticket for bob", "POST", `/${id}/ports/6080/ticket`, {}, b); h.note("ticket fields", Object.keys(t.json ?? {}));
  if (t.json?.url) {
    const u = new URL(t.json.url), o = u.origin, get = (w, p, headers = {}, m = "GET", more = {}) => h.tell(`origin: ${w}`, m, o + p, { headers, ...more });
    await get("its root", "/"); await get("a worker's script", "/p/6080/sw.js", { "service-worker": "script" }); await get("no ticket", "/__ticket"); await get("a ticket of none", "/__ticket?t=" + "a".repeat(48)); await get("a port with no session", "/p/6080/"); await get("no port", "/p/x/");
    const r = await get("the ticket", u.pathname + u.search), c = (r.headers["set-cookie"] ?? [])[0]?.split(";")[0]; await get("the ticket again", u.pathname + u.search);
    for (const [w, p, x, m, more] of [["a port asleep", "/p/6080/a?b=1", {}], ["its owner's key", "/p/6080/a", {}, "GET", { key: a }], ["bob's key", "/p/6080/a", {}, "GET", { key: b }], ["a post", "/p/8080/a", { origin: o }, "POST", { body: { x: 1 } }], ["from another site", "/p/6080/", { "sec-fetch-site": "cross-site", "sec-fetch-dest": "iframe", "sec-fetch-mode": "navigate" }], ["from another page", "/p/6080/", { origin: "https://evil.example", "sec-fetch-site": "cross-site", "sec-fetch-mode": "cors" }, "POST", { body: {} }]]) await get(w, p, { cookie: c ?? "", ...x }, m, more);
    for (const next of ["/p/6080/x", "//evil.example", "/p/x/", "/elsewhere"]) { const n = await api("another ticket", "POST", `/${id}/ports/6080/ticket`, {}); const v = new URL(n.json.url); v.searchParams.set("next", next); await get(`a ticket on to ${next}`, v.pathname + v.search, next === "/p/6080/x" ? { "sec-fetch-site": "cross-site", "sec-fetch-dest": "iframe", "sec-fetch-mode": "navigate" } : {}); }
    const n = u.host.split(".")[0]; for (const [w, origin, cookie] of [["its own page", o, c], ["another's", "https://evil.example", c], ["no session's", o, undefined]]) { const k = await socket(h, `a port's from ${w}`, n, { path: "p/6080/ws", host: true, origin, cookie: cookie ?? "x=1" }); if (!k.refused) await k.end(); }
    await h.tell("no such computer's origin", "GET", o.replace(/\/\/[^.]*/, "//c-0000000000000000") + "/p/6080/");
  }
  await api("juno off", "DELETE", ag("juno--ab2c")); await api("juno off again", "DELETE", ag("juno--ab2c")); await api("read at last", "GET", `/${id}`); await api("listed at last", "GET");
  await h.rows("the computer", id, "COMPUTER", ["_schema"]); await h.rows("rowan's", rid, "COMPUTER", ["_schema"]);
  named(h);
};
