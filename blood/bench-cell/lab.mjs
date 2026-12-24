// The cell's jobs, timed on two whole Rust cells and one of Blood, all up at
// once (rust, rust2, blood), asked one after another in rounds of changing
// order. rust2 is the same build as rust: what the two differ by is noise.
//   W=… ROUNDS=10 node bench.mjs OUT.json [job …]
import http from "node:http";
import { readFileSync, readdirSync, writeFileSync } from "node:fs";
import { execFileSync, spawn } from "node:child_process";
import { hand } from "./drive.mjs";
export const SIDES = (process.env.SIDES ?? "rust,rust2,blood").split(",");
export const sleep = (ms) => new Promise((r) => setTimeout(r, ms));
const words = "bread rain river stone paper lamp garden window coffee market island winter signal copper meadow harbor violet engine pocket ladder".split(" ");
const text = (i, n = 24) => Array.from({ length: n }, (_, k) => words[(i * 7 + k * ((i % 5) + 1)) % words.length]).join(" ");
const good = (r, what) => { if (r.status >= 300) throw new Error(`${what}: ${r.status} ${r.text.slice(0, 300)}`); return r; };

export const ready = async (side) => {
  const again = { n: 0 }, h = hand(side), { run } = h, agent = new http.Agent({ keepAlive: true, maxSockets: 64 });
  // one request on a kept connection
  const call = (method, url, headers = {}, body) => new Promise((ok, no) => {
    const u = new URL(url, run.base), bytes = body === undefined ? null : Buffer.from(JSON.stringify(body));
    const t = performance.now();
    const r = http.request({ agent, host: "127.0.0.1", port: run.port, method, path: u.pathname + u.search, headers: { host: u.host, ...(bytes ? { "content-type": "application/json", "content-length": bytes.length } : {}), ...headers } }, (resp) => {
      const parts = []; resp.on("data", (d) => parts.push(d)); resp.on("error", no);
      resp.on("end", () => { const b = Buffer.concat(parts); ok({ ms: performance.now() - t, status: resp.statusCode, bytes: b.length, text: resp.statusCode >= 300 ? b.toString() : "" }); });
    });
    // a kept connection the server had just closed for being idle: asked again on another, and counted
    r.on("error", (e) => { if (r.reusedSocket && e.code === "ECONNRESET") { again.n += 1; call(method, url, headers, body).then(ok, no); } else no(e); });
    r.end(bytes ?? undefined);
  });
  const a = await h.person("ann@e2e.test", run.op);
  const shell = { cookie: `fragment_session=${a.session}`, "x-fragment-shell": "1", "sec-fetch-site": "same-origin", origin: run.base };
  const api = async (method, p, body) => good(await h.ask(method, p, { headers: shell, body }), `${side} ${method} ${p}`).json;
  // what a person has: 100 fragments, a chat of 300 messages, a file, an index
  const make = async (body) => (await api("POST", "/api/fragments", body)).name;
  const chat = await make({ label: "talk", template: "chat", title: "Talk" }), todo = await make({ label: "todo", template: "todo", title: "To do" });
  const site = async (n) => { let r = await h.ask("GET", `/auth/fragment?name=${n}&return=/`, { headers: { cookie: shell.cookie } }); r = await h.ask("GET", r.headers.location); return (r.headers["set-cookie"] ?? []).map((c) => c.split(";")[0]).find((c) => c.startsWith("fragment_site=")); };
  for (let i = 0; i < 96; i++) await make({ label: `f${i}`, template: "todo", title: `Fragment ${i}: ${text(i, 4)}` });
  for (let i = 0; i < 300; i++) await api("POST", `/api/f/${chat}/channels/chat`, { id: `m${i}`, body: { text: text(i) } });
  for (let i = 0; i < 40; i++) await api("POST", `/api/f/${chat}/search/upsert`, { source: `doc${i}.md`, revision: "r1", sections: Array.from({ length: 25 }, (_, k) => ({ id: `s${k}`, text: text(i * 25 + k, 60) })) });
  await api("POST", `/api/f/${todo}/files`, { message: "a note", files: [{ path: "notes/one.md", text: text(3, 700) }] });
  // the agent on the platform, and a chat with it
  const juno = await make({ label: "juno", template: "agent", title: "Juno" });
  const on = good(await h.ask("PUT", `/api/platform/agents/${juno}`, { key: a }), "the platform agent").json;
  const room = await make({ label: "room", template: "chat", title: "Room" });
  await api("PUT", `/api/f/${room}/members/${on.identity}`, { role: "editor" });
  const cookie = await site(todo);
  // someone else: who makes fragments of their own, and is a member of the chat
  const b = await h.person("bob@e2e.test"), theirs = { ...shell, cookie: `fragment_session=${b.session}` };
  await api("POST", `/api/f/${chat}/invites`, { email: b.email, role: "viewer" });
  good(await h.ask("POST", `/api/invites/${chat}/accept`, { headers: theirs, body: {} }), `${side} bob accepts`);
  const of = (p, f) => { try { return readFileSync(`/proc/${p}/${f}`, "utf8"); } catch { return ""; } };
  const workerd = readdirSync("/proc").filter((p) => /^\d+$/.test(p)).find((p) => of(p, "comm").trim() === "workerd" && of(p, "stat").split(") ")[1]?.split(" ")[1] === String(run.pid));
  if (!workerd) throw new Error(`${side}: no workerd under ${run.pid}`);
  // the cells on half the cores, their client and fakes on the rest
  execFileSync("taskset", ["-acp", "0-3", workerd]);
  // milliseconds of CPU it has had: every thread's, from the scheduler (nanoseconds)
  const cpu = () => readdirSync(`/proc/${workerd}/task`).reduce((t, id) => t + Number(of(workerd, `task/${id}/schedstat`).split(" ")[0] || 0), 0) / 1e6;
  const rss = () => { const s = of(workerd, "status"); return Object.fromEntries(["VmRSS", "VmHWM"].map((k) => [k, Number(new RegExp(`${k}:\\s+(\\d+)`).exec(s)[1]) * 1024])); };
  const signs = (method, p, k) => h.ctl({ do: "signs", secret: a.secret, method, url: new URL(p, run.base).href, body: "", n: k });
  let n = 0;
  return { side, workerd: Number(workerd), again, h, call, api, a, shell, chat, todo, room, b, theirs, cookie, cpu, rss, signs, next: () => ++n, site: `http://${h.host(todo)}/` };
};

// Each job: `make(s, k)` readies k requests, and answers what sends the next one.
const get = (p, more = (s) => s.shell) => async (s) => { const u = typeof p === "function" ? p(s) : p, headers = more(s); return () => s.call("GET", u, headers); };
const asked = (i) => `${words[i % 20]} ${words[(i * 3 + 1) % 20]}`;
export const JOBS = {
  me: { says: "Who am I, from a browser", make: get("/api/identities/me") },
  signed: { says: "Who am I, with a signed key (the CLI and agents)", make: async (s, k) => { const hs = await s.signs("GET", "/api/identities/me", k); return () => s.call("GET", "/api/identities/me", { authorization: hs.pop() }); } },
  home: { says: "The home page", make: get("/", (s) => ({ cookie: s.shell.cookie })) },
  list: { says: "The sidebar's list of 100 fragments", make: get("/api/fragments") },
  chat: { says: "A chat's last 100 messages", make: get((s) => `/api/f/${s.chat}/channels/chat?before=301&limit=100`) },
  post: { says: "Post a message", make: async (s) => () => { const i = s.next(); return s.call("POST", `/api/f/${s.chat}/channels/chat`, s.shell, { id: `b${i}`, body: { text: text(i) } }); } },
  open: { says: "Open an app's page", make: get((s) => s.site, (s) => ({ cookie: s.cookie })) },
  op: { says: "An app's operation: add a to-do", make: async (s) => () => { const i = s.next(); return s.call("POST", `/api/f/${s.todo}/ops/add`, s.shell, { id: `o${i}`, input: { text: text(i, 6) } }); } },
  file: { says: "Read a file", make: get((s) => `/api/f/${s.todo}/file?path=notes/one.md`) },
  find: { says: "Search 1,000 passages by words", make: async (s) => () => s.call("POST", `/api/f/${s.chat}/search`, s.shell, { q: asked(s.next()), mode: "lexical", limit: 8 }) },
  both: { says: "Search them by words and meaning", make: async (s) => () => { const i = s.next(); return s.call("POST", `/api/f/${s.chat}/search`, s.shell, { q: `${asked(i)} ${i}`, limit: 8 }); } },
  mine: { says: "Search everything I can read", make: async (s) => () => s.call("GET", `/api/search?q=${asked(s.next()).replace(" ", "%20")}`, s.shell) },
  ledger: { says: "My usage", make: get("/api/ledger") },
  // (last: what they write is kept)
  member: { says: "A member's role changed", make: async (s) => () => s.call("PUT", `/api/f/${s.chat}/members/${s.b.id}`, s.shell, { role: s.next() % 2 ? "editor" : "viewer" }) },
  make: { says: "Make a fragment", few: 0.25, make: async (s) => () => s.call("POST", "/api/fragments", s.theirs, { label: `n${s.next()}`, template: "todo", title: "One more" }) },
};
export const some = async (s, job, k, wide) => {
  const one = await job.make(s, k), got = [], c0 = s.cpu(), t0 = performance.now(); let left = k;
  await Promise.all(Array.from({ length: wide }, async () => { while (left-- > 0) got.push(await one()); }));
  const ms = performance.now() - t0, cpu = s.cpu() - c0, bad = got.filter((r) => r.status >= 300);
  if (bad.length) throw new Error(`${s.side} ${job.says}: ${bad.length} of ${k} refused: ${bad[0].status} ${bad[0].text.slice(0, 300)}`);
  return { ms, cpu, all: got.map((r) => r.ms), bytes: got[0].bytes };
};
// A turn of the platform's agent, by its records' own times: from the message to the turn's start and end.
export const turn = async (s) => {
  const { record } = await s.api("POST", `/api/f/${s.room}/channels/chat`, { id: `t${s.next()}`, body: { text: "What is in the garden today?" } });
  for (let i = 0; i < 800; i++) {
    const { records } = await s.api("GET", `/api/f/${s.room}/channels/work?after=${s.work ?? 0}&limit=250`);
    const of = (kind) => records.find((r) => r.body.kind === kind && r.at >= record.at), end = of("turn.end");
    if (end) { s.work = end.seq; return { start: of("turn.start").at - record.at, end: end.at - record.at, outcome: end.body.outcome }; }
    await sleep(25);
  }
  throw new Error(`${s.side}: no end of a turn in 20 s`);
};
export const q = (v, p) => { const s = [...v].sort((a, b) => a - b); return s[Math.min(s.length - 1, Math.floor(p * s.length))]; };

export const PERF = process.env.PERF ?? "/usr/lib/linux-tools-6.8.0-117/perf";
/** Counts what `pid` runs from now until `stop()`: user instructions and cycles. */
export const counting = async (pid) => {
  const p = spawn(PERF, ["stat", "-x", ",", "-e", "instructions:u,cycles:u", "-p", String(pid)], { stdio: ["ignore", "ignore", "pipe"] });
  let said = ""; p.stderr.on("data", (d) => { said += d; });
  await sleep(150);
  return () => new Promise((ok) => { p.on("exit", () => { const at = (e) => Number(said.split("\n").find((l) => l.includes(e))?.split(",")[0]); ok({ ins: at("instructions"), cyc: at("cycles") }); }); p.kill("SIGINT"); });
};
