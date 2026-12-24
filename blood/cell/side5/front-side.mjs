// Both builds' whole Worker, asked as a browser, a CLI or the mover asks it.
import { Both, Side, answered, lone } from "./side.mjs";
import { readFileSync, readdirSync } from "node:fs";
import path from "node:path";
import { fileURLToPath } from "node:url";
import { spawn } from "node:child_process";
/// Two code.storage fakes (Rust's own, crates/fakes), one a side, and their org's key.
export const stores = async () => {
  const child = spawn(process.env.FAKES, { stdio: ["pipe", "pipe", "inherit"] });
  let said = "";
  for await (const b of child.stdout) { said += b; if (said.split("\n").length > 3) break; }
  const [rust, blood, key] = said.split("\n");
  return { urls: { rust, blood }, key: key.replaceAll("\\n", "\n"), stop: () => { child.stdin.end(); child.kill(); } };
};
/// A call to code.storage, passed to its side's own fake.
export const passed = async (call, base) => {
  const h = new Headers(call.headers);
  const r = await fetch(base + call.path, { method: call.method, headers: h, body: call.bytes.length ? call.bytes : undefined, redirect: "manual", ...lone });
  return new Response(await r.arrayBuffer(), { status: r.status, headers: [...r.headers].filter(([k]) => !/^(content-length|transfer-encoding|connection|content-encoding)$/.test(k)) });
};
const here = path.dirname(fileURLToPath(import.meta.url));
export const PLATFORM = "https://fragment.test";
export const vars = {
  FRAGMENT_PLATFORM_URL: PLATFORM, FRAGMENT_HOST_SUFFIX: "fragment.test", FRAGMENT_EGRESS_LOCAL: "allow", CODESTORAGE_ORG: "dev", CODESTORAGE_API_URL: "http://code.test", FRAGMENT_DEPLOY_ID: "one",
  FRAGMENT_POLL_INTERVAL_S: "60", FRAGMENT_JOB_RETRY_DELAY_S: "1", FRAGMENT_PLATFORM_AGENTS: "on", FRAGMENT_COMPUTER_IMAGE: "stub",
  FRAGMENT_MAIL_URL: "http://mail.test", FRAGMENT_MAIL_FROM: "Fragment <hello@fragment.test>", FRAGMENT_AI_URL: "http://ai.test", FRAGMENT_CLI_VERSION: "0.9.1",
  WORKOS_API_URL: "http://workos.test", FRAGMENT_TEST_SECRET: "side-test-secret-0123456789abcdef0123456789",
};
export const secrets = { HOST_SECRET: "a".repeat(20) + "0123456789abcdefghijklmnopqrstuv", WORKOS_CLIENT: "client_side", WORKOS_KEY: "sk_side" };

export class FrontSide extends Side {
  /// With the entrypoints an app's code is lent, the repo's own (cell/entry.mjs).
  entry() {
    const own = readFileSync(path.join(process.env.REPO, "cell/entry.mjs"), "utf8");
    const lent = own.slice(own.indexOf("// A refusal the fragment answered one of its app's"), own.indexOf("export class Job extends"));
    return `${readFileSync(path.join(here, "front-entry.mjs"), "utf8").replace("import { DurableObject }", "import { DurableObject, WorkerEntrypoint }")}\nconst rs = built;\n${lent.slice(0, lent.lastIndexOf("}\n") + 2)}`;
  }
  /// Rust's Registry, on both sides.
  more() {
    const at = path.join(path.resolve(process.argv[2]), "registry");
    return [{ type: "ESModule", path: "registry/index.js", contents: readFileSync(path.join(at, "index.js"), "utf8") }, { type: "CompiledWasm", path: "registry/index_bg.wasm", contents: readFileSync(path.join(at, "index_bg.wasm")) }];
  }
  also() { return { queueProducers: { DELIVERIES: "deliveries", METERS: "meters" }, workerLoaders: { LOADER: {} } }; }
}
export class Front extends Both {
  constructor(rust, blood, v = vars, s = secrets) { super(rust, blood, v, s, FrontSide); this.jars = new Map(); }
  /// One request on both, its cookies those of `as` (a browser's name).
  async go(what, method, url, { as, headers = {}, body, quiet = 40, calls = true, bytes = false, page = false } = {}) {
    if (url.startsWith("/")) url = PLATFORM + url;
    const host = new URL(url).host;
    const said = await this.each(async (s, i) => {
      s.calls = []; s.logs = [];
      const jar = as ? (this.jars.get(`${as}|${i}`) ?? this.jars.set(`${as}|${i}`, new Map()).get(`${as}|${i}`)) : null;
      const h = { ...headers };
      if (page) Object.assign(h, { accept: "text/html,application/xhtml+xml", "sec-fetch-mode": "navigate", "sec-fetch-dest": "document" }, headers);
      const mine = jar ? [...jar].filter(([k]) => k.split("|")[0] === host).map(([k, v]) => `${k.split("|")[1]}=${v}`).join("; ") : "";
      if (mine) h.cookie = h.cookie ? `${mine}; ${h.cookie}` : mine;
      const b = typeof body === "function" ? body(i) : body;
      const u = typeof url === "function" ? url(i) : url;
      const r = await s.get(`/__front?url=${encodeURIComponent(u)}&heads=${encodeURIComponent(JSON.stringify(h))}`, { method, body: b === undefined ? undefined : typeof b === "string" || Buffer.isBuffer(b) ? b : JSON.stringify(b), headers: { "accept-encoding": "identity" } });
      const got = Buffer.from(await r.arrayBuffer());
      const heads = [...r.headers].filter(([k]) => !/^(date|connection|keep-alive|transfer-encoding|cf-|mf-)/i.test(k)).sort();
      if (jar) for (const [k, v] of heads) if (k === "set-cookie") { const [pair, ...rest] = v.split(";"); const at = pair.indexOf("="); const [n, val] = [pair.slice(0, at), pair.slice(at + 1)]; if (/max-age=0/i.test(rest.join(";"))) jar.delete(`${host}|${n}`); else jar.set(`${host}|${n}`, val); }
      await new Promise((ok) => setTimeout(ok, quiet));
      return { status: r.status, headers: heads, body: bytes ? got.toString("base64") : got.toString("utf8"), raw: undefined };
    });
    this.same(`${what}: answer`, said[0], said[1]);
    if (process.env.WORDS) { const w = said.map((r) => `${r.status} ${r.headers.find(([k]) => k === "location")?.[1] ?? ""}${r.body.slice(0, +process.env.WORDS)}`); console.log(w[0] === w[1] ? `  ${what}: ${w[0]}` : `X ${what}:\n    ${w[0]}\n    ${w[1]}`); const [x, y] = said.map((r) => r.body); if (x !== y) { let k = 0; while (x[k] === y[k]) k += 1; console.log(`  AT ${k}: rust  …${x.slice(Math.max(0, k - 80), k + 60)}\n  AT ${k}: blood …${y.slice(Math.max(0, k - 80), k + 60)}`); } }
    said.forEach((r, i) => { for (const [where, text] of [["answer", JSON.stringify(r)], ["logs", this.sides[i].logs.join("\n")]]) if (text.includes("SECRET-")) (this.leaks ??= new Set()).add(`${this.sides[i].which}: ${what}: ${where}`); });
    if (calls) { const c = this.sides.map((s) => [...s.calls]); this.same(`${what}: calls`, ...c); }
    this.same(`${what}: logs`, ...this.sides.map((s) => [...s.logs]));
    return { ...said[0], both: said, head: (n) => said[0].headers.find(([k]) => k === n)?.[1] };
  }
  async sql(binding, name, q) { return this.each((s) => s.json(`/__sql?binding=${binding}&name=${encodeURIComponent(name)}&q=${encodeURIComponent(q)}`)); }
  async jobs(what) { const got = await this.each((s) => s.json("/__jobs")); this.same(`${what}: jobs`, got[0], got[1]); return got[0]; }
  /// Signs `as` in through WorkOS's stand-in.
  async signin(as, email) {
    const a = await this.go(`sign-in of ${as}, begun`, "GET", "/auth/login", { as });
    const state = new URL(a.head("location")).searchParams.get("state");
    this.coming = email;
    const states = a.both.map((x) => new URL(x.headers.find(([k]) => k === "location")[1]).searchParams.get("state"));
    if (states[0] !== states[1]) console.log("states differ", states);
    return this.go(`sign-in of ${as}, back`, "GET", `/auth/callback?code=code-${encodeURIComponent(email)}&state=${encodeURIComponent(state)}`, { as });
  }
}
const b64 = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");
/// WorkOS: the code names the email.
export const workos = (call, now) => {
  if (call.path === "/user_management/authenticate") {
    const { code, client_id } = JSON.parse(call.body);
    const email = code.slice(5);
    const id = `user_${Buffer.from(email).toString("hex").slice(0, 20)}`;
    return answered({ user: { object: "user", id, email, email_verified: true, first_name: null, last_name: null }, organization_id: null, access_token: `${b64({ alg: "RS256" })}.${b64({ iss: "https://api.workos.com", sub: id, sid: `session_${id}`, auth_time: Math.floor(now / 1000), client_id })}.sig`, refresh_token: "never kept" });
  }
  return null;
};
export { answered };
