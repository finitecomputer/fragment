// One build's router and its five objects, Rust's Registry beside them on
// both sides, a computer and a search index scripted; its queues real, its
// jobs' Workflow a stand-in.
import { DurableObject } from "cloudflare:workers";
import * as built from "./index.js";
import * as registry from "./registry/index.js";

const real = Date.now.bind(Date);
let fixed = null;
Date.now = () => fixed ?? real();
let drawn = 0, seed = 0;
const draws = [];
// Blood's FragmentCell draws its lock names' hash seed as it is made, as no
// Rust one does (its Worker is a plain object, the Rust's a class)
const isBlood = typeof built.default !== "function";
let making = false;
const fill = (into) => {
  const b = new Uint8Array(into.buffer, into.byteOffset, into.byteLength);
  if (making) return into;
  drawn += 1; draws.push([b.length, (new Error().stack ?? "").split("\n").slice(2, 9).map((l) => l.trim().slice(0, 90)).join(" < ")]);
  for (let i = 0; i < b.length; i++) b[i] = (drawn * 7 + (drawn >> 5) * 31 + i * (13 + (seed % 97)) + 5 + (seed >> (i % 5) * 5)) & 255;
  return into;
};
Object.defineProperty(crypto, "getRandomValues", { value: fill });
Object.defineProperty(crypto, "randomUUID", { value: () => { const b = fill(new Uint8Array(16)); b[6] = (b[6] & 15) | 64; b[8] = (b[8] & 63) | 128; const h = [...b].map((x) => x.toString(16).padStart(2, "0")).join(""); return `${h.slice(0, 8)}-${h.slice(8, 12)}-${h.slice(12, 16)}-${h.slice(16, 20)}-${h.slice(20)}`; } });

const jobs = [];
const JOBS = {
  async create(o) { jobs.push(["create", o]); return { id: o.id }; },
  async createBatch(o) { jobs.push(["batch", o]); return o.map((x) => ({ id: x.id })); },
  async get(id) { jobs.push(["get", id]); return { id, status: async () => ({ status: "unknown" }), terminate: async () => {}, sendEvent: async () => {} }; },
};
const seen = new WeakMap();
const lent = (env) => { if (!seen.has(env)) seen.set(env, new Proxy(env, { get: (t, k) => (k === "JOBS" ? JOBS : t[k]), has: (t, k) => k === "JOBS" || k in t })); return seen.get(env); };

const around = (Cell) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, env);
      making = isBlood && Cell === built.FragmentCell;
      try { this.it = new Cell(ctx, lent(env)); } finally { making = false; }
    }
    fetch(request) { return this.it.fetch(request); }
    async alarm(info) { await this.it.alarm(info); }
    webSocketMessage(ws, m) { return this.it.webSocketMessage(ws, m); }
    webSocketClose(ws, code, reason, clean) { return this.it.webSocketClose(ws, code, reason, clean); }
    webSocketError(ws, e) { return this.it.webSocketError(ws, e); }
    async rang() { await this.ctx.storage.deleteAlarm(); await this.it.alarm({ retryCount: 0, isRetry: false }); }
    async held() {
      const { sql } = this.ctx.storage;
      const out = { alarm: await this.ctx.storage.getAlarm() };
      for (const { name } of sql.exec("SELECT name FROM sqlite_master WHERE type = 'table' AND name NOT LIKE 'sqlite_%' AND name NOT LIKE '_cf_%' ORDER BY name").toArray()) {
        const hex = (v) => (v instanceof ArrayBuffer ? "x" + [...new Uint8Array(v)].map((x) => x.toString(16).padStart(2, "0")).join("") : v);
        const rows = sql.exec(`SELECT * FROM "${name}"`).toArray().map((r) => Object.fromEntries(Object.entries(r).map(([k, v]) => [k, hex(v)])));
        if (rows.length) out[name] = rows;
      }
      const kv = this.ctx.storage.kv ? [...this.ctx.storage.kv.list()] : [...(await this.ctx.storage.list())];
      if (kv.length) out.__kv = kv.map(([k, v]) => [k, v instanceof ArrayBuffer || ArrayBuffer.isView(v) ? "bytes" : v]);
      return out;
    }
    sql(q) { return this.ctx.storage.sql.exec(q).toArray(); }
  };
export class Fragment extends around(built.FragmentCell) {}
export class Principal extends around(built.PrincipalCell) {}
export class Ledger extends around(built.LedgerCell) {}
export class Vault extends around(built.VaultCell) {}
export class Migrations extends around(built.MigrationsCell) {}
export class Registry extends around(registry.RegistryCell) {}

const scripted = (binding) =>
  class extends DurableObject {
    async fetch(request) {
      const url = new URL(request.url);
      const headers = new Headers(request.headers);
      headers.set("x-side-to", `${binding}/${this.ctx.id.name}`);
      const body = request.body ? await request.arrayBuffer() : undefined;
      return this.env.SCRIPT.fetch("http://script" + url.pathname + url.search, { method: request.method, headers, body });
    }
  };
export class Computer extends scripted("COMPUTER") {}
export class SearchIndex extends scripted("SEARCH_INDEX") {}

export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    const q = url.searchParams;
    const at = () => env[q.get("binding")].getByName(q.get("name"));
    if (url.pathname === "/__clock") { fixed = Number(q.get("t")); drawn = 0; seed = Math.floor(fixed / 1000) % 1000003; return new Response("ok"); }
    if (url.pathname === "/__held") return Response.json(await at().held());
    if (url.pathname === "/__rang") { await at().rang(); return new Response("ok"); }
    if (url.pathname === "/__sql") return Response.json(await at().sql(q.get("q")));
    if (url.pathname === "/__draws") return Response.json(draws.splice(0));
    if (url.pathname === "/__jobs") return Response.json(jobs.splice(0));
    if (url.pathname === "/__r2") {
      const out = [];
      const list = await env[q.get("bucket")].list({ include: ["customMetadata", "httpMetadata"] });
      for (const o of list.objects) out.push([o.key, o.size, [...new Uint8Array(await crypto.subtle.digest("SHA-256", await (await env[q.get("bucket")].get(o.key)).arrayBuffer()))].slice(0, 8).join("."), o.customMetadata, o.httpMetadata?.contentType ?? null]);
      return Response.json(out);
    }
    if (url.pathname === "/__r2put") { await env[q.get("bucket")].put(q.get("key"), await request.arrayBuffer()); return new Response("ok"); }
    if (url.pathname === "/__object") {
      const to = new Request("https://object.internal" + q.get("path"), request);
      return at().fetch(to);
    }
    if (url.pathname === "/__front") {
      const heads = new Headers(JSON.parse(q.get("heads") ?? "{}"));
      const said = request.headers.get("content-length");
      if (said && request.body && !heads.has("content-length")) heads.set("content-length", said);
      const to = new Request(q.get("url"), { method: request.method, headers: heads, body: request.body ?? undefined, redirect: "manual" });
      const it = built.default;
      try {
        const answer = typeof it === "function" ? await new it(ctx, lent(env)).fetch(to) : await it.fetch(to, lent(env), ctx);
        // a redirect or a not-modified passes the test's own server as it is
        const h = new Headers(answer.headers);
        h.set("x-side-status", String(answer.status));
        if (answer.webSocket) return answer;
        return new Response(answer.body, { status: [101, 204, 205, 304].includes(answer.status) ? 200 : answer.status, headers: h, encodeBody: answer.headers.has("content-encoding") ? "manual" : "automatic" });
      } catch (e) {
        return new Response(`THREW ${e?.message ?? e}`, { status: 599 });
      }
    }
    return new Response("no", { status: 404 });
  },
};
