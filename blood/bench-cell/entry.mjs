// cell/entry.mjs's classes around one side's modules (made from
// blood/cell/side/entry.mjs); computers and doors are not here.
import { DurableObject, WorkerEntrypoint, WorkflowEntrypoint } from "cloudflare:workers";
import { memories } from "./probe.mjs";
import * as rs from "./main/index.js";
import * as reg from "./registry/index.js";
import * as si from "./search-index/index.js";
import * as fa from "./finite-agent/index.js";

class Fetcher { #v; constructor(v) { this.#v = v; } async get() { return this.#v; } }
const kept = new Map();
// a secret bound from the Secrets Store: `get()` answers it
const keyed = (env) => {
  if (kept.has(env)) return kept.get(env);
  const out = {};
  for (const k of Object.keys(env)) out[k] = env[k];
  for (const [k, v] of Object.entries(env.__SECRETS)) out[k] = new Fetcher(v);
  delete out.__SECRETS;
  kept.set(env, out);
  return out;
};
const around = (Cell) =>
  class extends DurableObject {
    constructor(ctx, env) {
      super(ctx, keyed(env));
      this.rs = new Cell(ctx, keyed(env));
    }
    fetch(request) {
      const url = new URL(request.url);
      if (url.pathname === "/__sql") return request.json().then(({ sql, binds }) => Response.json(this.ctx.storage.sql.exec(sql, ...(binds ?? [])).toArray()));
      if (url.pathname === "/__alarm") return this.ctx.storage.getAlarm().then((at) => Response.json({ at }));
      if (url.pathname === "/__abort") { this.ctx.waitUntil(this.ctx.storage.sync().then(() => this.ctx.abort("a restart"))); return new Response("{}"); }
      return this.rs.fetch(request);
    }
    alarm(info) { return this.rs.alarm(info); }
    webSocketMessage(ws, message) { return this.rs.webSocketMessage(ws, message); }
    webSocketClose(ws, code, reason, clean) { return this.rs.webSocketClose(ws, code, reason, clean); }
    webSocketError(ws, error) { return this.rs.webSocketError(ws, error); }
  };
export class Fragment extends around(rs.FragmentCell) {}
export class Principal extends around(rs.PrincipalCell) {}
export class Ledger extends around(rs.LedgerCell) {}
export class Vault extends around(rs.VaultCell) {}
export class Migrations extends around(rs.MigrationsCell) {}
export class Registry extends around(reg.RegistryCell) {}
class Absent extends DurableObject {
  fetch(request) { console.warn("absent object asked: " + new URL(request.url).pathname); return Response.json({ error: "host_failed", message: "not in this build" }, { status: 503 }); }
}
export class SearchIndex extends around(si.SearchIndexCell) {}
export class Computer extends Absent {}
export class SimplexDoor extends Absent {}
export class FiniteAgent extends DurableObject {
  constructor(ctx, env) {
    super(ctx, keyed(env));
    const egress = (request, route) => rs.PlatformEgress.handle(request, keyed(env), { waitUntil: (p) => ctx.waitUntil(p) }, route);
    Object.defineProperty(ctx, "platform", { value: { egress } });
    this.rs = new fa.FiniteAgentCell(ctx, keyed(env));
  }
  fetch(request) { return this.rs.fetch(request); }
  alarm(info) { return this.rs.alarm(info); }
}

async function refusal(resp) {
  const text = await resp.text().catch(() => "");
  let body = {};
  try {
    body = JSON.parse(text) ?? {};
  } catch {}
  const said = rs.InternalRoute.refused(resp.headers, text);
  return said === undefined ? body : { ...body, message: said };
}

export class Files extends WorkerEntrypoint {
  async #ask(op, body) {
    const { fragment } = this.ctx.props;
    return this.env.FRAGMENT.getByName(fragment).fetch(rs.InternalRoute.request(this.env, `call/files/${op}`, JSON.stringify(body)));
  }

  async #answer(op, body) {
    const resp = await this.#ask(op, body);
    if (resp.status === 404 && op === "read") return null;
    if (!resp.ok) {
      const e = await refusal(resp);
      throw new Error(e.message || `files.${op} answered ${resp.status}`);
    }
    return op === "read" ? new Uint8Array(await resp.arrayBuffer()) : resp.json();
  }

  read(path) { return this.#answer("read", { path: String(path) }); }
  list(prefix = "") { return this.#answer("list", { prefix: String(prefix) }); }
  stat(path) { return this.#answer("stat", { path: String(path) }); }
}

export class Search extends WorkerEntrypoint {
  async #answer(op, body) {
    const { fragment } = this.ctx.props;
    const resp = await this.env.FRAGMENT.getByName(fragment).fetch(rs.InternalRoute.request(this.env, `call/search/${op}`, JSON.stringify(body)));
    if (resp.ok) return { answer: await resp.json().catch(() => ({})) };
    const answer = await refusal(resp);
    return {
      error: {
        message: answer.message || `search.${op} answered ${resp.status}`,
        code: answer.error ?? null,
        status: resp.status,
        // a write's: whether it emptied an index of another embeddings space
        // first, the newer fence that refused it, and the wait a 429 asks for
        cleared: answer.cleared === true,
        fence: answer.fence ?? null,
        retry_after_ms: answer.retry_after_ms ?? null,
      },
    };
  }

  upsert(source) { return this.#answer("upsert", source); }
  // `{source, fence?}`, or a source's name alone
  delete(d) {
    const asked = typeof d === "string" ? { source: d } : { source: String(d?.source), fence: d?.fence };
    return this.#answer("delete", asked);
  }
  query(question) { return this.#answer("query", question); }
  status() { return this.#answer("status", {}); }
}

export class Job extends WorkflowEntrypoint {
  async run(event, step) {
    const { fragment, incarnation, run, attempt } = event.payload;
    const delay = Math.max(1, Number(this.env.FRAGMENT_JOB_RETRY_DELAY_S) || 10);
    const retrying = { retries: { limit: 4, delay: `${delay} seconds`, backoff: "exponential" }, timeout: "5 minutes" };
    const post = async (path, body) => {
      const call = JSON.stringify({ incarnation, run, attempt, ...body });
      const resp = await this.env.FRAGMENT.getByName(fragment).fetch(rs.InternalRoute.request(this.env, `call/job/${path}`, call));
      const out = await resp.json().catch(() => ({}));
      if (!resp.ok) throw new Error(out.message || `call/job/${path} answered ${resp.status}`);
      return out;
    };
    // the step before this round, when it ran out of retries
    let failed = null;
    try {
      for (let i = 0; ; i++) {
        const next = await step.do(`advance ${i}`, retrying, () => post("advance", { count: i, failed }));
        if (!next.step) return next; // done, failed, or stop: the supervisor has recorded it
        failed = null;
        const { kind, args } = next.step;
        if (kind === "sleep") {
          // the supervisor kept the sleep's answer as it handed the step out
          await step.sleep(`sleep ${i}`, args.ms);
          continue;
        }
        try {
          // `try`: this step's try, from 1 (a text step's timing says it)
          // a video's call waits while its model makes it (ai.rs `step_video`):
          // its try outlasts a making (Workflows advise 30 minutes at most), so
          // it is not tried again meanwhile
          const tries = kind === "ai.video" ? { ...retrying, timeout: "15 minutes" } : retrying;
          let waitRun = null;
          for (let waited = 0; ; waited++) {
            const label = waited === 0 ? `${kind} ${i}` : `${kind} ${i} wait ${waited}`;
            const payload = { index: i, kind, args, try: undefined, waited };
            if (waitRun != null) payload.wait_run = waitRun;
            const done = await step.do(label, tries, (ctx) => post("effect", { ...payload, try: ctx?.attempt }));
            if (done.stop) return done;
            if (!done.wait_ms) break;
            if (done.wait_run != null) waitRun = done.wait_run;
            await step.sleep(`${kind} ${i} sleep ${waited}`, done.wait_ms);
          }
        } catch (e) {
          failed = { index: i, kind, error: String((e && e.message) || e) };
        }
      }
    } catch (e) {
      const error = String((e && e.message) || e);
      await step.do("finish", retrying, () => post("finish", { error }));
      return { failed: error };
    }
  }
}

// workers-rs' default is a WorkerEntrypoint; Blood's a plain handler
const on = (env, ctx) => (typeof rs.default === "function" ? new rs.default(ctx, keyed(env)) : rs.default);
export default {
  async fetch(request, env, ctx) {
    const url = new URL(request.url);
    if (url.pathname === "/__object") {
      const to = new Request("https://object.internal" + url.searchParams.get("path"), request);
      return env[url.searchParams.get("binding")].getByName(url.searchParams.get("name")).fetch(to);
    }
    if (url.pathname === "/__stats") return Response.json({ memory: memories(), main: rs.stats?.() ?? null, registry: reg.stats?.() ?? null });
    return on(env, ctx).fetch(request, keyed(env), ctx);
  },
  queue(batch, env, ctx) { return on(env, ctx).queue(batch, keyed(env), ctx); },
};
