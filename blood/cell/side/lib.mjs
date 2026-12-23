import { readFileSync } from "node:fs";
export const FIX = new URL("../../../crates/e2e/fixtures/", import.meta.url).pathname;
export const fix = (n) => readFileSync(FIX + n, "utf8");
/// A fragment's hand: calls on its API, its site and its operations.
export const on = (h, n) => {
  const f = `/api/f/${n}`, api = (w, m, p, o) => h.tell(`${n} ${w}`, m, p.startsWith("/") ? p : p ? `${f}/${p}` : f, o);
  const site = (w, m, p, o = {}) => h.tell(`${n} ${w}`, m, `http://${h.host(n)}/${p}`, { ...o, headers: { ...(m === "GET" ? {} : { origin: `http://${h.host(n)}` }), ...o.headers } });
  const op = (w, key, op, id, input) => api(`op ${w}`, "POST", `ops/${op}`, { key, body: { id, input } });
  const ship = async (w, key, files, message) => { await api(`write ${w}`, "POST", "files", { key, body: { message: message ?? w, files: Object.entries(files).map(([path, text]) => text === null ? { path, delete: true } : { path, text }) } }); return api(`deploy ${w}`, "POST", "deploy", { key }); };
  const quiet = () => h.until(`${n}'s outboxes drained`, async () => (await h.sql(n, "SELECT (SELECT COUNT(*) FROM index_outbox) + (SELECT COUNT(*) FROM delivery_outbox) + (SELECT COUNT(*) FROM pending) + (SELECT COUNT(*) FROM meter_rows) AS n"))[0].n === 0);
  return { n, api, site, op, ship, quiet };
};
import { WebSocket } from "./drive.mjs";
/// A socket to a fragment's `path`: every frame it is told is written down, in order, when `end` is called.
export const socket = async (h, what, n, { path = "__live", key, cookie, origin, host, abs } = {}) => {
  const url = abs ? h.run.base + abs : host ? `http://${h.host(n)}/${path}` : `${h.run.base}/f/${n}/${path}`;
  const u = new URL(url), headers = { host: u.host };
  if (key) headers.authorization = await h.ctl({ do: "sign", secret: key.secret, method: "GET", url, body: "" });
  if (cookie) { headers.cookie = cookie; headers.origin = origin ?? `http://${h.host(n)}`; }
  const ws = new WebSocket(`ws://127.0.0.1:${h.run.port}${u.pathname}${u.search}`, { headers });
  const got = [], waits = []; let closed = null, at = 0, set = [];
  const wake = () => waits.splice(0).forEach((f) => f());
  ws.on("message", (d, bin) => { got.push(bin ? ["binary", d.length] : d.toString()); wake(); });
  ws.on("close", (c, r) => { closed = [c, r.toString()]; wake(); });
  ws.on("upgrade", (r) => { set = [(r.headers["set-cookie"] ?? []).map((c) => c.replace(/=[0-9a-f]{64}/, "=<64>")), (r.headers["server-timing"] ?? "").split(",").map((p) => p.split(";")[0].trim())]; });
  const opened = await new Promise((ok) => { ws.on("open", () => ok(null)); ws.on("unexpected-response", (_, r) => { let t = ""; r.on("data", (d) => t += d); r.on("end", () => ok([r.statusCode, t])); }); ws.on("error", (e) => ok(["error", String(e.message)])); });
  if (opened) { h.note(`socket ${what}: refused`, opened); return { refused: opened }; }
  const more = (ms) => new Promise((ok) => { waits.push(ok); setTimeout(ok, ms); });
  const s = {
    send: (v) => ws.send(typeof v === "string" ? v : JSON.stringify(v)),
    /// the next frame that is of `type`, passing over the others
    until: async (type, ms = 8000) => { const end = Date.now() + ms; for (;;) { while (at < got.length) { const g = got[at++]; const j = typeof g === "string" ? JSON.parse(g) : null; if (j?.type === type) return j; } if (closed || Date.now() > end) { got.push(`(no ${type}: ${closed ? "closed" : "nothing came"})`); at = got.length; return null; } await more(100); } },
    closed: async (ms = 8000) => { const end = Date.now() + ms; while (!closed && Date.now() < end) await more(100); return closed; },
    frames: got,
    end: async (keep = (g) => g) => { if (!closed) { ws.close(); await s.closed(2000); } h.note(`socket ${what}`, { set, frames: keep(got), closed }); },
    drop: () => ws.terminate(),
  };
  return s;
};
export const chat = async (h, n, key, more = {}) => {
  const f = on(h, n);
  await h.tell(`create ${n}`, "POST", "/api/fragments", { key, body: { name: n, visibility: "public", ...more } });
  await f.ship("chat", key, { "app.mjs": fix("chat.mjs"), "fragment.json": fix("chat.json"), "applib/format.mjs": fix("format.mjs") });
  return f;
};
export const join = async (h, f, owner, who, role) => {
  await f.api(`invite ${who.email}`, "POST", "invites", { key: owner, body: { email: who.email, role } });
  await h.tell(`${who.email} accepts`, "POST", `/api/invites/${f.n}/accept`, { key: who, body: {} });
};
import http from "node:http";
/// A receiver at a URL: what it was sent, in order; `status` answers the next ones.
export const listener = async () => { const got = [], answers = []; const s = http.createServer((q, r) => { let t = ""; q.on("data", (d) => t += d); q.on("end", () => { const a = answers.shift() ?? 200; got.push([q.method, q.url, a, q.headers["content-type"], q.headers["user-agent"] ?? null, Object.keys(q.headers).filter((k) => k.startsWith("x-") || k.startsWith("webhook")).sort(), t]); r.statusCode = a; r.end("ok"); }); }); await new Promise((ok) => s.listen(0, "127.0.0.1", ok)); return { got, answers, url: `http://127.0.0.1:${s.address().port}`, port: s.address().port, close: () => s.close() }; };
/// A person's cookie on a fragment's own origin.
export const site = async (h, who, n) => { const c = { cookie: `fragment_session=${who.session}` }; let r = await h.ask("GET", `/auth/fragment?name=${n}&return=/`, { headers: c }); if (r.status !== 302 && r.status !== 303) throw new Error(`auth/fragment ${r.status} ${r.text.slice(0, 200)}`); r = await h.ask("GET", r.headers.location); return (r.headers["set-cookie"] ?? []).map((c) => c.split(";")[0]).find((c) => c.startsWith("fragment_site=")); };
export const agent = async (h, owner, w = "agent") => { const k = await h.ctl({ do: "key" }); const proof = await h.ctl({ do: "proof", secret: k.secret, method: "POST", url: h.run.base + "/api/identities", signer: owner.pubkey }); const r = await h.tell(`${w} registered`, "POST", "/api/identities", { key: owner, body: { kind: "agent", proof } }); return { ...k, id: r.json?.id }; };
/// An object's internal call, asked as the cell's other objects ask it.
export const call = async (h, w, name, path, body, binding = "FRAGMENT") => { const r = await h.ask("POST", `/__object?binding=${binding}&name=${encodeURIComponent(name)}&path=${path}`, { body, headers: { "x-fragment-release": "hand-1", "x-fragment-call": "1" } }); h.note(`call ${w}`, [path, r.status, r.text]); return r; };
