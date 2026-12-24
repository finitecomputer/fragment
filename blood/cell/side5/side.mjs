// Runs one list of calls against Rust's three objects and against Blood's,
// and says every place they answer, call, keep or log otherwise.
import { createHash } from "node:crypto";
import { existsSync, mkdtempSync, readFileSync, readdirSync, rmSync } from "node:fs";
import { tmpdir } from "node:os";
import path from "node:path";
import { fileURLToPath, pathToFileURL } from "node:url";
const here = path.dirname(fileURLToPath(import.meta.url));
// A connection for each request: one kept is closed by workerd when it was idle
// a while, which a process busy with something else hears of only as it sends
// the next. (Node gives its dispatcher's class no other way.)
await fetch("data:,");
export const lone = { dispatcher: new globalThis[Symbol.for("undici.globalDispatcher.1")].constructor({ pipelining: 0 }) };
const { Miniflare, convertV4MiniflareOptions } = await import(pathToFileURL(path.join(process.env.NODE_MODULES, "miniflare", "dist", "src", "index.js")));
const text = (f) => readFileSync(f, "utf8");

/// The release's files by their hash, read from the repo they are built from.
const released = new Map();
const repo = process.env.REPO;
const gather = (dir) => {
  for (const e of readdirSync(dir, { withFileTypes: true })) {
    const p = path.join(dir, e.name);
    if (e.isDirectory()) { if (!/^(node_modules|target|build|\.git)$/.test(e.name)) gather(p); } else if (e.isFile()) { const b = readFileSync(p); released.set(createHash("sha256").update(b).digest("hex"), b); }
  }
};
for (const d of ["cell/shell", "cell/src", "cell/js", "templates", "applib", "docs", "crates/core/src", "crates/templates"]) if (repo && existsSync(path.join(repo, d))) gather(path.join(repo, d));

// and those a build makes (index.html and what is bundled): Rust's own build's
const made = process.env.ASSETS;
if (existsSync(made)) for (const f of readdirSync(made)) released.set(f, readFileSync(path.join(made, f)));

const letters = "qpzry9x8gf2tvdw0s3jn54khce6mua7l";
/// A key's npub, as `npub::encode` writes it.
export const npub = (hex) => {
  const five = [];
  let acc = 0, bits = 0;
  for (const b of Buffer.from(hex, "hex")) { acc = (acc << 8) | b; bits += 8; while (bits >= 5) { bits -= 5; five.push((acc >> bits) & 31); } acc &= 255; }
  if (bits) five.push((acc << (5 - bits)) & 31);
  const mod = (v) => { let c = 1; for (const x of v) { const top = c >>> 25; c = ((c & 0x1ffffff) << 5) ^ x; [0x3b6a57b2, 0x26508e6d, 0x1ea119fa, 0x3d4233dd, 0x2a1462b3].forEach((g, i) => { if ((top >>> i) & 1) c ^= g; }); } return c; };
  const hrp = "npub", ex = [...[...hrp].map((c) => c.charCodeAt(0) >> 5), 0, ...[...hrp].map((c) => c.charCodeAt(0) & 31)];
  const m = mod([...ex, ...five, 0, 0, 0, 0, 0, 0]) ^ 1;
  return `${hrp}1${[...five, ...[0, 1, 2, 3, 4, 5].map((i) => (m >>> (5 * (5 - i))) & 31)].map((x) => letters[x]).join("")}`;
};

export class Side {
  constructor(which, built, vars, secrets) { Object.assign(this, { which, built, vars, secrets, calls: [], logs: [], answer: () => null, vendor: () => null }); }
  async start(kept) {
    this.kept = kept ?? this.kept ?? mkdtempSync(path.join(tmpdir(), `side-${this.which}-`));
    const mods = readdirSync(this.built).filter((f) => /\.m?js$/.test(f)).map((f) => ({ type: "ESModule", path: f, contents: text(path.join(this.built, f)) }));
    const say = async (kind, request, answer) => {
      const url = new URL(request.url);
      const headers = Object.fromEntries([...request.headers].filter(([k]) => !/^(cf-|x-side|mf-|host$|content-length|accept-encoding|connection|x-forwarded|transfer-encoding|user-agent)/i.test(k)));
      const body = Buffer.from(await request.arrayBuffer());
      const call = { to: kind === "object" ? request.headers.get("x-side-to") : url.origin, method: request.method, path: url.pathname + url.search, headers, body: body.toString("utf8"), bytes: body };
      this.calls.push({ ...call, bytes: undefined });
      const said = await answer(call);
      if (said instanceof Error) throw said;
      return said ?? new Response(JSON.stringify({ error: "not_found", message: `nothing scripted for ${call.to} ${call.path}` }), { status: 404, headers: { "content-type": "application/json" } });
    };
    this.mf = new Miniflare(convertV4MiniflareOptions({
      host: "127.0.0.1", port: 0, cf: false,
      handleStructuredLogs: ({ message }) => this.logs.push(message),
      resourcePersistencePath: this.kept,
      workers: [{
        name: "cell",
        modules: [{ type: "ESModule", path: "entry.mjs", contents: this.entry() }, ...mods, { type: "CompiledWasm", path: "index_bg.wasm", contents: readFileSync(path.join(this.built, "index_bg.wasm")) }, ...(this.more?.() ?? [])],
        compatibilityDate: "2026-01-01", compatibilityFlags: ["nodejs_compat"],
        durableObjects: Object.fromEntries(Object.entries({ PRINCIPAL: "Principal", VAULT: "Vault", MIGRATIONS: "Migrations", REGISTRY: "Registry", LEDGER: "Ledger", FRAGMENT: "Fragment", COMPUTER: "Computer", SEARCH_INDEX: "SearchIndex" }).map(([b, className]) => [b, { className, useSQLite: true }])),
        r2Buckets: ["BLOBS", "STAGE"],
        serviceBindings: { ASSETS: (request) => { const b = released.get(new URL(request.url).pathname.slice(1)); return b ? new Response(b) : new Response("no such asset", { status: 404 }); }, SCRIPT: (request) => say("object", request, (c) => this.answer(c, this.which)) },
        outboundService: (request) => say("vendor", request, (c) => this.vendor(c, this.which)),
        bindings: this.vars, ...(this.also?.() ?? {}),
        secretsStoreSecrets: Object.fromEntries(Object.keys(this.secrets).map((k) => [k, { store_id: "side", secret_name: k }])),
      }],
    }));
    this.base = String(await this.mf.ready).replace(/\/$/, "");
    for (const [k, v] of Object.entries(this.secrets)) await (await this.mf.getSecretsStoreSecretAPI(k))().create(v);
  }
  entry() { return text(path.join(here, "entry.mjs")); }
  async stop(wipe) { await this.mf?.dispose(); if (wipe) rmSync(this.kept, { recursive: true, force: true }); }
  // What was never answered is sent again where twice is as once: what only
  // reads, and too large a body, hung up on while it is still being sent, as
  // nothing is done with one not read to its end.
  async get(p, init) {
    const reads = /^(GET|HEAD)$/.test(init?.method ?? "GET") && !p.startsWith("/__rang"), large = (init?.body?.length ?? 0) > 1_000_000;
    const again = (code) => (reads && ["ECONNRESET", "UND_ERR_SOCKET"].includes(code)) || (large && ["ECONNRESET", "EPIPE", "UND_ERR_SOCKET"].includes(code));
    for (let n = 0; ; n++) try { return await fetch(this.base + p, { redirect: "manual", ...lone, ...init }); } catch (e) { this.resets = (this.resets ?? 0) + 1; if (n === 5 || !again(e.cause?.code)) throw e; }
  }
  async json(p) { const r = await this.get(p); const t = await r.text(); try { return JSON.parse(t); } catch { return t; } }
}

export class Both {
  constructor(rust, blood, vars, secrets, Kind = Side) { this.sides = [new Kind("rust", rust, vars, secrets), new Kind("blood", blood, vars, secrets)]; this.steps = 0; this.off = 0; this.norm = (s) => s; }
  each(f) { return Promise.all(this.sides.map(f)); }
  start() { return this.each((s) => s.start()); }
  async restart() { await this.each(async (s) => { await s.stop(); await s.start(); }); }
  stop() { return this.each((s) => s.stop(true)); }
  clock(t) { return this.each((s) => s.get(`/__clock?t=${t}`)); }
  script(answer, vendor) { for (const s of this.sides) { if (answer) s.answer = answer; if (vendor) s.vendor = vendor; } }
  same(what, a, b) {
    this.steps += 1;
    const [x, y] = [a, b].map((v) => this.norm(typeof v === "string" ? v : JSON.stringify(v, null, 1)));
    if (x === y) { if (process.env.SHOW) console.log(`= ${what}: ${x.replace(/\s+/g, " ").slice(0, Number(process.env.SHOW) || 200)}`); return true; }
    this.off += 1;
    const [l, r] = [x.split("\n"), y.split("\n")];
    let i = 0;
    while (l[i] === r[i]) i++;
    let j = 0;
    const [p, q] = [l[i] ?? "", r[i] ?? ""];
    while (j < p.length && p[j] === q[j]) j++;
    console.log(`DIFFERS ${what} (line ${i + 1})\n  rust : ${p.slice(Math.max(0, j - 60), j + 240)}\n  blood: ${q.slice(Math.max(0, j - 60), j + 240)}${process.env.FULL ? `\n  RUST ${x.slice(0, 6000)}\n  BLOOD ${y.slice(0, 6000)}` : ""}`);
    return false;
  }
  /// One call on both; what each answered, called and logged is compared.
  async ask(what, binding, name, p, { method = "POST", body, headers = {} } = {}) {
    const said = await this.each(async (s) => {
      s.calls = []; s.logs = [];
      const h = { "x-fragment-release": "one", ...headers };
      const r = await s.get(`/__object?binding=${binding}&name=${encodeURIComponent(name)}&path=${encodeURIComponent(p)}`, { method, headers: h, body: body === undefined ? undefined : typeof body === "string" || Buffer.isBuffer(body) ? body : JSON.stringify(body) });
      const bytes = Buffer.from(await r.arrayBuffer());
      const heads = [...r.headers].filter(([k]) => !/^(date|connection|keep-alive|transfer-encoding|content-length|cf-|mf-)/i.test(k)).sort();
      return { status: r.status, headers: heads, body: bytes.toString("utf8") };
    });
    this.same(`${what}: answer`, said[0], said[1]);
    this.same(`${what}: calls`, ...this.sides.map((s) => s.calls));
    const logs = this.sides.map((s) => [...s.logs]);
    this.same(`${what}: logs`, logs[0], logs[1]);
    return said[0];
  }
  /// A socket on both: what each is told, and how it ends.
  async socket(what, binding, name, p, heads = {}) {
    const all = this.sides.map((s) => {
      const ws = new WebSocket(`${s.base.replace("http", "ws")}/__object?binding=${binding}&name=${encodeURIComponent(name)}&path=${encodeURIComponent(p)}&heads=${encodeURIComponent(JSON.stringify({ "x-fragment-release": "one", ...heads }))}`);
      const it = { ws, told: [], opened: null };
      ws.addEventListener("message", (m) => it.told.push(typeof m.data === "string" ? m.data : `bytes ${m.data.size}`));
      ws.addEventListener("close", (c) => it.told.push(`closed ${c.code} ${c.reason}`));
      it.opened = new Promise((ok) => { ws.addEventListener("open", () => ok(true)); ws.addEventListener("error", () => ok(false)); });
      return it;
    });
    const opened = await Promise.all(all.map((a) => a.opened));
    this.same(`${what}: opened`, String(opened[0]), String(opened[1]));
    return { all, told: async (say) => { await new Promise((ok) => setTimeout(ok, 120)); const got = all.map((a) => a.told.splice(0)); this.same(`${what}, ${say}: told`, got[0], got[1]); return got[0]; }, send: (m) => all.forEach((a) => a.ws.send(m)), close: () => all.forEach((a) => a.ws.close()) };
  }
  async held(what, binding, name) {
    const got = await this.each((s) => s.json(`/__held?binding=${binding}&name=${encodeURIComponent(name)}`));
    this.same(`${what}: kept`, got[0], got[1]);
    return got[0];
  }
  async rang(what, binding, name) {
    await this.each((s) => { s.calls = []; s.logs = []; return s.get(`/__rang?binding=${binding}&name=${encodeURIComponent(name)}`); });
    this.same(`${what}: alarm's calls`, ...this.sides.map((s) => s.calls));
    this.same(`${what}: alarm's logs`, ...this.sides.map((s) => s.logs));
  }
  async r2(what, bucket) {
    const got = await this.each((s) => s.json(`/__r2?bucket=${bucket}`));
    this.same(`${what}: ${bucket}`, got[0], got[1]);
    return got[0];
  }
}
export const answered = (v, status = 200, headers = {}) => new Response(typeof v === "string" || Buffer.isBuffer(v) ? v : JSON.stringify(v), { status, headers: { "content-type": "application/json", ...headers } });
