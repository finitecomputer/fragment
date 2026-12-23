// /mcp and the OAuth an MCP client connects by: found, registered, consented to, traded, refreshed, each tool called well and badly, disconnected
import { createHash, randomBytes } from "node:crypto";
import { named } from "./lib.mjs";
import { on, join } from "../../cell/side/lib.mjs";
const REDIRECT = "http://127.0.0.1:9/callback";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test"), base = h.run.base;
  const post = (w, p, body, headers = {}) => h.tell(w, "POST", p, { body, headers });
  const form = (o) => Object.entries(o).map(([k, v]) => `${k}=${encodeURIComponent(v)}`).join("&");
  const mcp = (w, token, body, headers = {}) => post(`mcp ${w}`, "/mcp", body, { accept: "application/json, text/event-stream", ...(token === undefined ? {} : { authorization: token }), ...headers });
  // refused before a token, and how a client finds its way
  for (const t of [undefined, "", "Bearer", "Bearer ", "Basic abc", "Bearer " + "a".repeat(64), "bearer\t" + "a".repeat(64), "Bearer  \u00a0x", "Nostr abc"]) { const r = await mcp(`with ${JSON.stringify(t)?.slice(0, 20)}`, t, { jsonrpc: "2.0", id: 1, method: "initialize" }); h.note("its challenge", r.headers["www-authenticate"]); }
  for (const m of ["GET", "DELETE", "OPTIONS", "PUT"]) { const r = await h.tell(`mcp ${m}`, m, "/mcp", { headers: { origin: "https://claude.example" } }); h.note("its headers", Object.fromEntries(Object.entries(r.headers).filter(([k]) => /^access-control|allow/.test(k)))); }
  for (const p of ["/.well-known/oauth-protected-resource/mcp", "/.well-known/oauth-protected-resource", "/.well-known/oauth-authorization-server"]) await h.tell(p, "GET", p);
  for (const body of [{ client_name: "Mock", redirect_uris: ["http://evil.example/cb"] }, { client_name: "Mock" }, {}, "{", { client_name: "x".repeat(500), redirect_uris: [REDIRECT] }]) await post(`register ${JSON.stringify(body).slice(0, 40)}`, "/oauth/register", body);
  const client = (await post("register", "/oauth/register", { client_name: "Mock Client", redirect_uris: [REDIRECT], token_endpoint_auth_method: "none", grant_types: ["authorization_code", "refresh_token"] })).json.client_id;
  const consent = async (w, who, write, answer = "yes") => {
    const verifier = randomBytes(32).toString("base64url"), q = form({ response_type: "code", client_id: client, redirect_uri: REDIRECT, code_challenge: createHash("sha256").update(verifier).digest("base64url"), code_challenge_method: "S256", state: "s1" }), cookie = `fragment_session=${who.session}`;
    const shown = await h.ask("GET", `/oauth/authorize?${q}`, { headers: { cookie } }), held = shown.text.match(/name="form" value="([^"]*)"/)?.[1].replaceAll("&amp;", "&"); h.note(`${w}: asked`, [shown.status, held !== undefined]);
    await new Promise((r) => setTimeout(r, 1200));
    const r = await h.ask("POST", `/oauth/authorize?${q}`, { raw: true, body: form({ form: held, answer, ...(write && { write: "1" }) }), headers: { cookie, origin: base, "content-type": "application/x-www-form-urlencoded" } });
    const to = new URL(r.headers.location ?? "http://none/"); h.note(`${w}: answered`, [r.status, to.searchParams.get("error"), to.searchParams.get("iss"), [...to.searchParams.keys()]]);
    return { code: to.searchParams.get("code"), verifier };
  };
  const token = (w, o) => h.tell(`token ${w}`, "POST", "/oauth/token", { raw: true, body: form(o), headers: { "content-type": "application/x-www-form-urlencoded" } });
  await consent("a no", a, false, "no");
  const connect = async (w, who, write) => { const c = await consent(w, who, write), o = { grant_type: "authorization_code", code: c.code, code_verifier: c.verifier, redirect_uri: REDIRECT, client_id: client }; const r = await token(w, o); await token(`${w}, its code again`, o); return r.json; };
  const reads = await connect("to read", a, false), writes = await connect("to write", a, true), bobs = await connect("bob's", b, true);
  const R = `Bearer ${reads.access_token}`, X = `bearer  ${writes.access_token} `, B = `Bearer ${bobs.access_token}`;
  // fragments for its tools to work on
  for (const [n, template] of [["todo--ab2c", "todo"], ["doc--ab2c", "doc"]]) await h.tell(`create ${n}`, "POST", "/api/fragments", { key: a, body: { name: n, template, title: "The " + template } });
  const todo = on(h, "todo--ab2c"); await join(h, todo, a, b, "viewer"); await h.until("listed", async () => (await h.ask("GET", "/api/fragments", { key: a })).json?.fragments?.length === 2);
  // messages, well and badly made
  for (const m of ["{", "", "[]", [], [{ jsonrpc: "2.0", id: 1, method: "ping" }], 5, {}, { id: 1, method: "ping" }, { jsonrpc: "1.0", id: 1, method: "ping" }, { jsonrpc: "2.0", method: "ping" }, { jsonrpc: "2.0", id: null, method: "ping" }, { jsonrpc: "2.0", id: "s", method: "ping" }, { jsonrpc: "2.0", id: 1.5, method: "ping" }, { jsonrpc: "2.0", id: {}, method: "ping" }, { jsonrpc: "2.0", id: 1 }, { jsonrpc: "2.0", id: 1, method: 5 }, { jsonrpc: "2.0", id: 1, result: {} }, { jsonrpc: "2.0", method: "notifications/initialized" }, { jsonrpc: "2.0", id: 1, method: "none/such" }, { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "2025-06-18" } }, { jsonrpc: "2.0", id: 1, method: "initialize", params: { protocolVersion: "1999-01-01" } }, { jsonrpc: "2.0", id: 1, method: "initialize", params: [] }, { jsonrpc: "2.0", id: 1, method: "resources/list" }, { jsonrpc: "2.0", id: 1, method: "tools/call" }, { jsonrpc: "2.0", id: 1, method: "tools/call", params: { name: "none" } }]) await mcp(`message ${JSON.stringify(m).slice(0, 70)}`, R, m);
  const tools = (await mcp("tools to write", X, { jsonrpc: "2.0", id: 2, method: "tools/list" })).json.result.tools; await mcp("tools to read", R, { jsonrpc: "2.0", id: 2, method: "tools/list" });
  let id = 10; const call = (w, t, name, args) => mcp(`${name} ${w}`, t, { jsonrpc: "2.0", id: ++id, method: "tools/call", params: { name, arguments: args } });
  // every tool with nothing, with a wrong field, and with what fits it
  const word = { fragment: "todo--ab2c", name: "todo--ab2c", op: "add", operation: "add", input: { text: "milk" }, path: "fragment.json", query: "milk", text: "milk", channel: "chat", kind: "say", data: { text: "hi" }, limit: 5, version: 1, id: "one" };
  for (const t of tools) { const props = Object.keys(t.inputSchema?.properties ?? {}), full = Object.fromEntries(props.filter((p) => p in word).map((p) => [p, word[p]])), least = Object.fromEntries((t.inputSchema?.required ?? []).filter((p) => p in word).map((p) => [p, word[p]]));
    h.note(`tool ${t.name}`, [props, t.inputSchema?.required ?? []]);
    await call("with nothing", X, t.name, {}); await call("with none", X, t.name, undefined); await call("with a field more", X, t.name, { ...least, nothing: 1 }); await call("with what it needs", X, t.name, least); await call("with all", X, t.name, full); await call("read only", R, t.name, least); await call("by bob", B, t.name, least); await call("at none", X, t.name, { ...least, ...(props.includes("fragment") && { fragment: "nobody--ab2c" }) }); await call("at no name", X, t.name, { ...least, ...(props.includes("fragment") && { fragment: "../api" }) }); }
  // and what each does for one that asks it right
  for (const [name, args] of [["fragment-query", { fragment: "todo--ab2c", operation: "list" }], ["fragment-query", { fragment: "todo--ab2c", operation: "list", input: {} }], ["fragment-query", { fragment: "todo--ab2c", operation: "none" }], ["fragment-search", { q: "milk", in: ["todo--ab2c"] }], ["fragment-search", { q: "milk", in: "all" }], ["fragment-search", { q: "milk", in: ["todo--ab2c"], limit: 1, mode: "text" }], ["fragment-search", { q: "", in: ["todo--ab2c"] }], ["fragment-search", { q: "milk", in: ["nobody--ab2c"] }], ["fragment-quote", { items: [] }], ["fragment-quote", { items: [{ key: "search", calls: 3 }] }], ["fragment-quote", { items: [{ key: "none", units: 1 }] }], ["fragment-quote", { items: [{ model: "none", input: 5 }] }], ["fragment-call", { fragment: "todo--ab2c", operation: "add", input: { text: "eggs" }, id: "my-own-id" }], ["fragment-call", { fragment: "todo--ab2c", operation: "add", input: { text: "eggs" }, id: "my-own-id" }], ["fragment-call", { fragment: "todo--ab2c", operation: "add", input: { text: "other" }, id: "my-own-id" }], ["fragment-call", { fragment: "todo--ab2c", operation: "none", input: {} }], ["fragment-create", { template: "none" }], ["fragment-create", { template: "todo", title: "Made by a client", label: "made" }], ["fragment-create", { template: "blank", label: "Not A Label" }]]) for (const [w, tok] of [["to write", X], ["to read", R], ["by bob", B]]) { const r = await call(`${w} ${JSON.stringify(args).slice(0, 60)}`, tok, name, args); const made = r.text.match(/made--([a-z0-9]{4})/); if (made) h.said.push(...h.said.splice(-1).map((s) => JSON.parse(JSON.stringify(s).replaceAll(made[0], "made--<four>")))); }
  await todo.quiet();
  // refreshed, and disconnected
  const again = (await token("refreshed", { grant_type: "refresh_token", refresh_token: reads.refresh_token, client_id: client })).json; await mcp("by the old token", R, { jsonrpc: "2.0", id: 3, method: "ping" }); await mcp("by the new", `Bearer ${again?.access_token}`, { jsonrpc: "2.0", id: 3, method: "ping" });
  await h.tell("its token at the API", "GET", "/api/fragments", { headers: { authorization: `Bearer ${again?.access_token}` } });
  const keys = (await h.tell("its keys", "GET", "/api/identities/me", { key: a })).json?.keys ?? []; h.note("keys", keys.length);
  named(h);
};
