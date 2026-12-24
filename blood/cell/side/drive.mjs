// What a scenario drives the cell with.
import http from "node:http";
import { existsSync, readFileSync } from "node:fs";
import path from "node:path";
import { createRequire } from "node:module";
const require = createRequire(import.meta.url);
const { NODE_MODULES: nm } = process.env;
// pnpm keeps what the repo does not name itself a folder lower
export const WebSocket = require(existsSync(`${nm}/ws`) ? `${nm}/ws` : `${nm}/.pnpm/node_modules/ws`);
/// One side's hand on its cell, writing down all it is told (`said`).
export const hand = (side) => {
const run = JSON.parse(readFileSync(path.join(process.env.W, side, "run.json"), "utf8"));
const said = [];
const ctl = async (c) => { const r = await fetch(run.ctl, { method: "POST", body: JSON.stringify(c) }); const j = JSON.parse((await r.text()) || "null"); if (!r.ok) throw new Error(j); return j; };
const host = (name) => `${name}.fragment.localhost:${run.port}`;
/// One request: `url` a path of the platform's, or a whole URL on a fragment's host.
const asked = (method, url, { body, headers = {}, key, raw, unsigned } = {}) => new Promise(async (ok, no) => {
  const u = new URL(url, run.base);
  const bytes = body === undefined ? Buffer.alloc(0) : Buffer.isBuffer(body) ? body : Buffer.from(typeof body === "string" ? body : JSON.stringify(body));
  const h = { host: u.host, ...(body !== undefined && !raw ? { "content-type": "application/json" } : {}), "content-length": bytes.length, ...headers };
  if (key) h.authorization = await ctl({ do: "sign", secret: key.secret, method, url: u.href, body: unsigned ? "" : bytes.toString("base64") });
  const r = http.request({ agent: false, host: "127.0.0.1", port: run.port, method, path: u.pathname + u.search, headers: h }, (resp) => {
    const parts = []; resp.on("data", (d) => parts.push(d)); resp.on("error", no);
    resp.on("end", () => { const b = Buffer.concat(parts); const text = b.toString("utf8"); let json = null; try { json = JSON.parse(text); } catch {} ok({ status: resp.statusCode, headers: resp.headers, bytes: b, text, json }); });
  });
  r.setTimeout(60000, () => r.destroy(new Error(`${method} ${url}: no answer in 60 s`))); r.on("error", no); r.on("socket", (s) => s.on("error", () => {}));
  r.end(bytes);
});
/// Too large a body is answered and hung up on while it is still being sent, and
/// that answer can be lost. Nothing was done with a body not read to its end, so
/// it is sent again, a second later as the same second's signature is spent.
const ask = async (...what) => { for (let n = 0; ; n++) try { return await asked(...what); } catch (e) { if (n === 5 || e.syscall !== "write" || !["ECONNRESET", "EPIPE"].includes(e.code)) throw e; await new Promise((is) => setTimeout(is, 1100)); } };
const form = (o) => Object.entries(o).map(([k, v]) => `${k}=${encodeURIComponent(v)}`).join("&");
const cookies = (r) => (r.headers["set-cookie"] ?? []).map((c) => c.split(";")[0]);
/// A person signed in through the WorkOS fake with a CLI key they approved: a new one, or this (h.run.op is the operator's).
const person = async (email, key) => {
  key ??= await ctl({ do: "key" }); email ??= `p-${key.pubkey.slice(0, 12)}@e2e.test`;
  const begun = await ask("GET", `/auth/login?return=/&login_hint=${encodeURIComponent(email)}`);
  if (begun.status !== 302) throw new Error(`login: ${begun.status} ${begun.text}`);
  const bound = cookies(begun).find((c) => c.startsWith("fragment_login="));
  const there = await fetch(begun.headers.location, { redirect: "manual" });
  const back = await ask("GET", there.headers.get("location"), { headers: { cookie: bound } });
  const session = cookies(back).find((c) => c.startsWith("fragment_session="))?.slice("fragment_session=".length);
  if (!session) throw new Error(`callback: ${back.status} ${back.text}`);
  const cli = await ask("POST", "/cli/begin", { body: "{}", key, headers: { "user-agent": "fragment-cli/0.0.0 (hand)" } });
  if (cli.status !== 200) throw new Error(`cli/begin: ${cli.status} ${cli.text}`);
  const code = cli.json.code;
  const post = async (p, purpose, fields) => ask("POST", p, { raw: true, body: form({ form: await ctl({ do: "form", session, purpose }), ...fields }), headers: { "content-type": "application/x-www-form-urlencoded", cookie: `fragment_session=${session}`, origin: run.base } });
  const typed = await post("/cli", "cli", { code }); if (typed.status !== 200) throw new Error(`cli: ${typed.status} ${typed.text.slice(0, 300)}`);
  const kept = code.replace(/[^A-Za-z0-9]/g, "").toUpperCase();
  const added = await post("/cli/approve", `cli-approve:${kept}`, { code: kept }); if (added.status !== 200) throw new Error(`cli/approve: ${added.status} ${added.text.slice(0, 300)}`);
  const me = await ask("GET", "/api/identities/me", { key }); if (me.status !== 200) throw new Error(`me: ${me.status} ${me.text}`);
  return { ...key, email, session, id: me.json.id };
};
const sql = async (name, q, binds, binding = "FRAGMENT") => { const r = await ask("POST", `/__object?binding=${binding}&name=${encodeURIComponent(name)}&path=/__sql`, { body: { sql: q, binds } }); if (r.status !== 200) throw new Error(`sql: ${r.text}`); return r.json; };
const until = async (what, f, ms = 15000) => { const end = Date.now() + ms; for (;;) { const v = await f(); if (v) return v; if (Date.now() > end) { said.push(["GAVE UP", what]); return v; } await new Promise((r) => setTimeout(r, 100)); } };
const HEADERS = ["content-type", "cache-control", "etag", "location", "x-fragment-ref", "content-length", "content-security-policy", "x-content-type-options", "retry-after", "referrer-policy", "content-disposition", "set-cookie", "vary", "permissions-policy", "cross-origin-resource-policy", "x-frame-options", "accept-ranges", "content-range", "x-fragment-mode", "x-fragment-delay"];
/// A request written down: what was asked, and all that a client reads of its answer.
const tell = async (what, method, url, o = {}) => { const r = await ask(method, url, o); said.push([what, `${method} ${String(url).replace(/^https?:\/\/[^/]*/, "")}`, r.status, Object.fromEntries(HEADERS.filter((h) => r.headers[h] !== undefined).map((h) => [h, r.headers[h]])), r.text]); return r; };
const note = (what, v) => { said.push([what, v]); return v; };
/// Every row of an object, as SQLite keeps it.
const rows = async (what, name, binding = "FRAGMENT", but = []) => {
  const tables = (await sql(name, "SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%' ORDER BY name", [], binding)).map((t) => t.name);
  for (const t of tables) if (!but.includes(t)) said.push([`${what}: ${t}`, await sql(name, `SELECT * FROM "${t}"`, [], binding)]);
};
return { side, run, said, ctl, ask, person, sql, until, tell, note, rows, host };
};
