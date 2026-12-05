// Isolated `env.LOADER` codemode sandbox and in-process Fragment host bridge
// for `FiniteAgent` (cell/entry.mjs, cell/src/finite_agent/object.rs).
//
// Security boundaries:
// - Every `run_code` snippet runs in a fresh dynamic Worker isolate via
//   `env.LOADER` with `globalOutbound: null` (zero ambient network) and
//   bounded `limits.cpuMs`.
// - All capabilities cross `FiniteSandboxHost` (a `WorkerEntrypoint` whose
//   `ctx.props` bind `agent`, `finiteId`, `chatId`, and `sharedChatOnly`
//   unforgeably outside the sandbox).
// - All Fragment API & One Pipe model calls route through `rs.ComputerEgress`,
//   so the agent fragment signs every call with Fragment's full mandate /
//   turns / `for=<owner>` / Ledger billing enforcement.
// - All `web.*` fetches validate URLs through `rs.FiniteEgress.check_url`
//   (`fragment_core::egress::check`) before touching the network.

const SANDBOX_CPU_MS = 2000;
const WEB_FETCH_MAX_BYTES = 512 * 1024;
const MAX_RPC_CALLS = 64;

export const SANDBOX_HARNESS_JS = `import runUser from './user.js';

function serialize(value) {
  if (typeof value === "string") return value;
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

export default {
  async fetch(_req, env) {
    const logs = [];
    let rpcCalls = 0;
    const origConsole = globalThis.console;
    const capture = (level) => (...args) => {
      if (logs.length < 64) {
        logs.push(level + args.map(serialize).join(" "));
      }
    };
    globalThis.console = {
      ...origConsole,
      log: capture(""),
      info: capture(""),
      warn: capture("[warn] "),
      error: capture("[error] "),
    };

    const call = async (ns, method, ...args) => {
      rpcCalls += 1;
      if (rpcCalls > ${MAX_RPC_CALLS}) {
        throw new Error("Exceeded max SDK RPC calls per run_code invocation (${MAX_RPC_CALLS})");
      }
      const res = await env.HOST.invoke(ns, method, args);
      if (res && res.__finite_error) {
        throw new Error(res.__finite_error);
      }
      return res;
    };

    const wrapPage = (snap) => {
      const id = snap.session_id;
      return {
        ...snap,
        id,
        snapshot: () => call("browser", "snapshot", id),
        click: (refOrSelector) => call("browser", "click", id, refOrSelector),
        type: (refOrSelector, text, opts) => call("browser", "type", id, refOrSelector, text, opts ?? {}),
        close: () => call("browser", "close", id),
      };
    };

    const sdk = {
      memory: {
        search: (query, opts) => call("memory", "search", query, opts ?? {}),
        sql: (query) => call("memory", "sql", query),
        zoom: (id, n) => call("memory", "zoom", id, n ?? 1),
        recent: (opts) => call("memory", "recent", opts ?? {}),
        chats: () => call("memory", "chats"),
        date: (id) => call("memory", "date", id),
      },
      web: {
        search: (query, opts) => call("web", "search", query, opts ?? {}),
        fetch: (url, opts) => call("web", "fetch", url, opts ?? {}),
      },
      browser: {
        read: (url, opts) => call("browser", "read", url, opts ?? {}),
        open: async (url, opts) => wrapPage(await call("browser", "open", url, opts ?? {})),
        snapshot: (sessionId) => call("browser", "snapshot", sessionId),
        click: (sessionId, refOrSelector) => call("browser", "click", sessionId, refOrSelector),
        type: (sessionId, refOrSelector, text, opts) => call("browser", "type", sessionId, refOrSelector, text, opts ?? {}),
        close: (sessionId) => call("browser", "close", sessionId),
      },
      brain: {
        search: (query, opts) => call("brain", "search", query, opts ?? {}),
        get: (id) => call("brain", "get", id),
        list: () => call("brain", "list"),
      },
      todo: {
        list: (opts) => call("todo", "list", opts ?? {}),
        get: (id) => call("todo", "get", id),
      },
      fragments: {
        list: () => call("fragments", "list"),
        ask: (name, query) => call("fragments", "ask", name, query),
      },
      gmail: {
        search: (query, opts) => call("gmail", "search", query, opts ?? {}),
        thread: (id) => call("gmail", "thread", id),
      },
      calendar: {
        list: (opts) => call("calendar", "list", opts ?? {}),
      },
      linear: {
        issues: (opts) => call("linear", "issues", opts ?? {}),
        issue: (id) => call("linear", "issue", id),
      },
      api: {
        fetch: (service, path) => call("api", "fetch", service, path),
      },
      help: (ns) => call("help", "topic", ns ?? ""),
    };

    try {
      const value = await runUser(sdk);
      const parts = [];
      if (logs.length > 0) {
        parts.push(logs.join("\\n"));
      }
      if (value !== undefined) {
        parts.push(serialize(value));
      }
      return Response.json({
        ok: true,
        text: parts.length > 0 ? parts.join("\\n") : "undefined",
        rpc_calls: rpcCalls,
      });
    } catch (err) {
      const message = err && err.message ? err.message : String(err);
      const prefix = logs.length > 0 ? logs.join("\\n") + "\\nError: " : "Error: ";
      return Response.json({
        ok: false,
        text: prefix + message,
        rpc_calls: rpcCalls,
      });
    } finally {
      globalThis.console = origConsole;
    }
  },
};
`;

function wrapUserCode(code) {
  return `export default async function(sdk) {\n  const { memory, web, browser, brain, todo, fragments, gmail, calendar, linear, api, help } = sdk;\n${code}\n}\n`;
}

// A lightweight WaitUntil context backed by a DurableObjectState or ExecutionContext.
function execCtx(ctx) {
  return { waitUntil: (p) => ctx.waitUntil(p) };
}

export async function agentApiFetch(env, ctx, rs, agent, method, path, bodyText) {
  const headers = new Headers();
  headers.set("x-fragment-agent", agent);
  const init = { method, headers };
  if (bodyText !== null && bodyText !== undefined && method !== "GET" && method !== "HEAD") {
    headers.set("content-type", "application/json");
    init.body = bodyText;
  }
  const req = new Request(`http://api.fragment.internal${path}`, init);
  return rs.ComputerEgress.handle(req, env, execCtx(ctx), `finite:${agent}`, "api", null);
}

export async function agentModelStream(env, ctx, rs, agent, bodyText, tier) {
  const headers = new Headers();
  headers.set("x-fragment-agent", agent);
  headers.set("content-type", "application/json");
  headers.set("accept", "text/event-stream");
  if (tier) {
    headers.set("x-fragment-tier", tier);
  }
  const req = new Request("http://model.fragment.internal/v1/chat/completions", {
    method: "POST",
    headers,
    body: bodyText,
  });
  return rs.ComputerEgress.handle(req, env, execCtx(ctx), `finite:${agent}`, "model", null);
}

export function createFiniteHost(ctx, env, rs) {
  let runSeq = 0;
  return {
    apiFetch(agent, method, path, bodyText) {
      return agentApiFetch(env, ctx, rs, agent, method, path, bodyText);
    },
    modelStream(agent, bodyText, tier) {
      return agentModelStream(env, ctx, rs, agent, bodyText, tier);
    },
    async runCode(code, props) {
      runSeq += 1;
      const sandboxId = `finite-sandbox-${props.finiteId}-${Date.now()}-${runSeq}`;
      const userModule = wrapUserCode(String(code ?? ""));
      const hostCap = ctx.exports.FiniteSandboxHost({ props });
      const worker = env.LOADER.get(sandboxId, () => ({
        compatibilityDate: "2026-01-01",
        mainModule: "harness.js",
        modules: {
          "harness.js": SANDBOX_HARNESS_JS,
          "user.js": userModule,
        },
        env: {
          HOST: hostCap,
        },
        globalOutbound: null,
        limits: { cpuMs: SANDBOX_CPU_MS },
      }));
      try {
        const resp = await worker.getEntrypoint().fetch(
          new Request("https://sandbox.internal/run", { method: "POST" }),
        );
        const data = await resp.json();
        return {
          ok: Boolean(data.ok),
          text: String(data.text ?? ""),
          rpc_calls: Number(data.rpc_calls ?? 0),
        };
      } catch (err) {
        return {
          ok: false,
          text: `Sandbox execution failed: ${err && err.message ? err.message : String(err)}`,
          rpc_calls: 0,
        };
      }
    },
  };
}

function decodeHtmlEntities(text) {
  return text
    .replace(/&nbsp;/gi, " ")
    .replace(/&amp;/gi, "&")
    .replace(/&lt;/gi, "<")
    .replace(/&gt;/gi, ">")
    .replace(/&quot;/gi, "\"")
    .replace(/&#39;/gi, "'");
}

function htmlToReadable(html, maxChars) {
  const titleMatch = /<title[^>]*>([\s\S]*?)<\/title>/i.exec(html);
  const title = titleMatch ? decodeHtmlEntities(titleMatch[1].replace(/\s+/g, " ").trim()) : "";
  const cleaned = html
    .replace(/<(?:script|style|noscript|svg)\b[\s\S]*?<\/(?:script|style|noscript|svg)>/gi, " ")
    .replace(/<\/(?:p|div|li|tr|h[1-6]|br|section|article)>/gi, "\n")
    .replace(/<[^>]+>/g, " ");
  const text = decodeHtmlEntities(cleaned)
    .replace(/[ \t]+/g, " ")
    .replace(/\n[ \t]+/g, "\n")
    .replace(/\n{3,}/g, "\n\n")
    .trim();
  const needsBrowserHint = text.length < 180 && /<div[^>]+id=["'](?:root|app|__next)["']/i.test(html);
  return {
    title,
    text: text.slice(0, maxChars),
    needsBrowserHint,
  };
}

async function readBoundedText(resp, maxBytes) {
  const buf = await resp.arrayBuffer();
  const slice = buf.byteLength > maxBytes ? buf.slice(0, maxBytes) : buf;
  return new TextDecoder().decode(slice);
}

async function handleWeb(env, rs, method, args) {
  if (method === "fetch") {
    const url = String(args[0] ?? "");
    const opts = args[1] ?? {};
    const maxChars = Math.min(Math.max(Number(opts.maxChars ?? 12000), 256), 64000);
    const err = rs.FiniteEgress.check_url(env, url);
    if (err) throw new Error(err);
    const resp = await fetch(url, {
      headers: { "user-agent": "FiniteAgent/1.0 (+https://fragment.club)" },
      redirect: "follow",
    });
    const finalUrl = resp.url || url;
    const finalErr = rs.FiniteEgress.check_url(env, finalUrl);
    if (finalErr) throw new Error(finalErr);
    const contentType = resp.headers.get("content-type") ?? "";
    const raw = await readBoundedText(resp, WEB_FETCH_MAX_BYTES);
    if (contentType.includes("text/html") || raw.trimStart().startsWith("<")) {
      const parsed = htmlToReadable(raw, maxChars);
      return { url: finalUrl, status: resp.status, ...parsed };
    }
    return { url: finalUrl, status: resp.status, title: "", text: raw.slice(0, maxChars), needsBrowserHint: false };
  }
  if (method === "search") {
    const query = String(args[0] ?? "").trim();
    const limit = Math.min(Math.max(Number(args[1]?.limit ?? 5), 1), 10);
    if (!query) return [];
    const customUrl = env.FRAGMENT_WEB_SEARCH_URL;
    const target = customUrl
      ? `${customUrl}?q=${encodeURIComponent(query)}&limit=${limit}`
      : `https://html.duckduckgo.com/html/?q=${encodeURIComponent(query)}`;
    const err = rs.FiniteEgress.check_url(env, target);
    if (err) throw new Error(err);
    const resp = await fetch(target, {
      headers: { "user-agent": "FiniteAgent/1.0 (+https://fragment.club)" },
    });
    if (!resp.ok) throw new Error(`web.search answered ${resp.status}`);
    if (customUrl) {
      const data = await resp.json();
      return Array.isArray(data) ? data.slice(0, limit) : (data.results ?? []).slice(0, limit);
    }
    const html = await readBoundedText(resp, WEB_FETCH_MAX_BYTES);
    const results = [];
    const linkRe = /<a[^>]+class="result__a"[^>]+href="([^"]+)"[^>]*>([\s\S]*?)<\/a>/gi;
    const snipRe = /<a[^>]+class="result__snippet"[^>]*>([\s\S]*?)<\/a>/gi;
    const snippets = [];
    let sm;
    while ((sm = snipRe.exec(html)) !== null) {
      snippets.push(decodeHtmlEntities(sm[1].replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim()));
    }
    let m;
    while ((m = linkRe.exec(html)) !== null && results.length < limit) {
      let href = decodeHtmlEntities(m[1]);
      const uddg = /[?&]uddg=([^&]+)/.exec(href);
      if (uddg) href = decodeURIComponent(uddg[1]);
      const title = decodeHtmlEntities(m[2].replace(/<[^>]+>/g, " ").replace(/\s+/g, " ").trim());
      results.push({ title, url: href, snippet: snippets[results.length] ?? "" });
    }
    return results;
  }
  throw new Error(`Unknown web.${method}`);
}

async function apiJson(env, ctx, rs, agent, method, path, body) {
  const resp = await agentApiFetch(env, ctx, rs, agent, method, path, body ? JSON.stringify(body) : null);
  const text = await resp.text();
  let parsed = null;
  try {
    parsed = text ? JSON.parse(text) : null;
  } catch {
    parsed = text;
  }
  if (!resp.ok) {
    const msg = parsed && typeof parsed === "object" && parsed.message ? parsed.message : `API ${method} ${path} answered ${resp.status}`;
    throw new Error(msg);
  }
  return parsed;
}

async function findFragmentByTemplate(env, ctx, rs, agent, kindOrPrefix) {
  const listed = await apiJson(env, ctx, rs, agent, "GET", "/api/fragments", null);
  const rows = Array.isArray(listed) ? listed : (listed?.fragments ?? []);
  return rows.find((f) => {
    const template = String(f.template ?? f.blessed ?? f.kind ?? "").toLowerCase();
    const name = String(f.name ?? "").toLowerCase();
    const title = String(f.title ?? "").toLowerCase();
    return template.includes(kindOrPrefix) || name.startsWith(kindOrPrefix) || title.includes(kindOrPrefix);
  });
}

export async function sandboxInvoke(ns, method, args, props, env, ctx, rs, askSelf) {
  try {
    const agent = props.agent;
    if (ns === "help") {
      const topic = String(args[0] ?? "").trim();
      if (topic === "browser") {
        return "browser.read(url) renders JS apps via headless CDP. For interactive flows: const p = await browser.open(url); inspect p.elements; await p.type('e1', 'text'); await p.click('e2'); await p.close().";
      }
      if (topic === "memory") {
        return "memory.search(query), memory.sql(SELECT...), memory.zoom(id, n), memory.recent(), memory.chats(), memory.date(id). Shared chats are automatically isolated to SingleChat scope.";
      }
      return "Namespaces: memory, web, browser, brain, todo, fragments, gmail, calendar, linear, api. Combine independent calls with Promise.allSettled([...]).";
    }
    if (ns === "memory") {
      return await askSelf("finite/sdk-memory", {
        method,
        args,
        shared_chat_only: props.sharedChatOnly ?? null,
      });
    }
    if (ns === "browser") {
      return await askSelf("finite/sdk-browser", { method, args });
    }
    if (ns === "web") {
      return await handleWeb(env, rs, method, args);
    }
    if (!agent) {
      throw new Error(`Namespace ${ns} requires an assigned Fragment agent`);
    }
    if (ns === "fragments") {
      if (method === "list") {
        const listed = await apiJson(env, ctx, rs, agent, "GET", "/api/fragments", null);
        const rows = Array.isArray(listed) ? listed : (listed?.fragments ?? []);
        return rows.map((f) => ({
          name: f.name,
          title: f.title ?? f.name,
          kind: f.kind ?? "app",
          description: f.description ?? f.title ?? "",
        }));
      }
      if (method === "ask") {
        const name = String(args[0] ?? "");
        const query = String(args[1] ?? "");
        if (!name || !query) throw new Error("fragments.ask(name, query) requires name and query");
        const id = `ask:${Date.now()}:${Math.random().toString(16).slice(2, 10)}`;
        const posted = await apiJson(env, ctx, rs, agent, "POST", `/api/f/${encodeURIComponent(name)}/channels/chat`, {
          id,
          body: { text: query },
        });
        return { fragment: name, posted: true, seq: posted?.seq ?? null };
      }
      throw new Error(`Unknown fragments.${method}`);
    }
    if (ns === "brain") {
      const frag = await findFragmentByTemplate(env, ctx, rs, agent, "brain");
      if (!frag) throw new Error("No brain fragment is shared with this agent");
      const name = frag.name;
      if (method === "search") {
        const q = String(args[0] ?? "");
        const limit = Number(args[1]?.limit ?? 8);
        return await apiJson(env, ctx, rs, agent, "GET", `/api/f/${encodeURIComponent(name)}/search?q=${encodeURIComponent(q)}&limit=${limit}`, null);
      }
      if (method === "list") {
        return await apiJson(env, ctx, rs, agent, "GET", `/api/f/${encodeURIComponent(name)}/files`, null);
      }
      if (method === "get") {
        const id = String(args[0] ?? "");
        return await apiJson(env, ctx, rs, agent, "GET", `/api/f/${encodeURIComponent(name)}/files/${encodeURIComponent(id)}`, null);
      }
      throw new Error(`Unknown brain.${method}`);
    }
    if (ns === "todo") {
      const frag = await findFragmentByTemplate(env, ctx, rs, agent, "todo");
      if (!frag) throw new Error("No todo fragment is shared with this agent");
      const name = frag.name;
      if (method === "list") {
        const status = args[0]?.status ?? "open";
        return await apiJson(env, ctx, rs, agent, "POST", `/api/f/${encodeURIComponent(name)}/ops/list`, { status });
      }
      if (method === "get") {
        const id = String(args[0] ?? "");
        return await apiJson(env, ctx, rs, agent, "POST", `/api/f/${encodeURIComponent(name)}/ops/get`, { id });
      }
      throw new Error(`Unknown todo.${method}`);
    }
    if (ns === "api" && method === "fetch") {
      const path = String(args[1] ?? args[0] ?? "");
      if (!path.startsWith("/api/") && !path.startsWith("/f/")) {
        throw new Error("api.fetch path must start with /api/ or /f/");
      }
      return await apiJson(env, ctx, rs, agent, "GET", path, null);
    }
    if (ns === "gmail" || ns === "calendar" || ns === "linear") {
      throw new Error(`${ns} integration is not connected for this Finite Agent yet`);
    }
    throw new Error(`Unknown SDK call ${ns}.${method}`);
  } catch (err) {
    return { __finite_error: err && err.message ? err.message : String(err) };
  }
}
