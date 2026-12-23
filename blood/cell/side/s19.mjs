// numbers a u32, a usize (32 bits in the Wasm), an i64, a u64 or a double does not hold, or only just: in credit, caps, quotes, the models' options, what a provider says it used, a job's waits and the search (slice 3). Not "-0": serde refuses it for a whole number, Blood takes it for 0
// Needs the harness's AI commands: patch -p1 < cell/side/models.patch in blood/. The objects alone get many more of these: cell_sides' "far numbers".
import { fix, on, agent } from "./lib.mjs";
import { lever, still } from "./s18.mjs";
const FAR = ["0", "-1", "1.0", "1.5", "1e2", "2147483648", "4294967295", "4294967296", "9007199254740993", "9223372036854775807", "9223372036854775808", "-9223372036854775808", "18446744073709551615", "18446744073709551616", "1e300"];
const settled = (t) => t.replace(/"(ms|first_ms|firstMs|created|dur)":\d+/g, '"$1":0').replace(/01FAKE\d{20}/g, "<log>");
const APP = `import { DurableObject } from "cloudflare:workers";
const tried = async (f) => { try { return { ok: await f() }; } catch (e) { return { name: e.name, message: e.message, code: e.code, status: e.status }; } };
export class App extends DurableObject {
  async wait(input, job) { return tried(() => job.sleep(input.ms)); }
  async text(input, job) { return tried(() => job.ai.text({ prompt: "hi", ...input })); }
  async post(input, job) { return tried(() => job.publish("chat", input)); }
  async write(input, job) { return tried(() => this.searchIndex.upsert(input)); }
}`;
export default async (h) => {
  const a = await h.person("ann@e2e.test"), op = h.run.op, f = on(h, "far--ab2c"), n = f.n, lev = lever(h, n), ai = (d, v) => h.ctl({ do: `ai_${d}`, n: v });
  await h.tell("create", "POST", "/api/fragments", { key: a, body: { name: n, visibility: "members" } });
  await f.ship("app", a, { "app.mjs": APP, "fragment.json": JSON.stringify({ operations: { wait: { kind: "job" }, text: { kind: "job" }, post: { kind: "job" }, write: { kind: "job" } }, channels: { chat: { read: "viewer", post: "viewer" } } }) }); await still(h, n);
  const j = await agent(h, a, "juno"); await f.api("juno in", "PUT", `members/${j.id}`, { key: a, body: { role: "editor" } });
  const tell = async (w, m, u, key, text) => { const r = await h.tell(w, m, u, { key, ...(text === undefined ? {} : { raw: true, body: Buffer.from(text), headers: { "content-type": "application/json" } }) }); const s = h.said.at(-1); s[4] = settled(s[4]); s[3] = { ...s[3], "content-length": undefined }; return r; };
  const each = async (w, m, u, key, text) => { let i = 0; for (const v of FAR) await tell(`${w} ${v}`, m, u, key, text.replace("#", v).replace("ID", `${w.replaceAll(" ", "-")}-${i += 1}`)); };
  const by = /npub1[a-z0-9]+/.exec((await h.ask("POST", `/api/ledger/${a.id}/grant`, { key: op, body: { id: "g0", micros: 1, by: "x", why: "x" } })).text)?.[0], money = (w) => tell(`${w}: the ledger`, "GET", "/api/ledger", a);
  // credit, caps, quotes
  await each("grant", "POST", `/api/ledger/${a.id}/grant`, op, `{"id":"ID","micros":#,"by":"${by}","why":"far"}`); await money("granted");
  await each("overdraft", "POST", `/api/ledger/${a.id}/overdraft`, op, `{"id":"ID","micros":#}`); await money("overdrafts"); await tell("an overdraft again", "POST", `/api/ledger/${a.id}/overdraft`, op, `{"id":"last","micros":1000000}`);
  await each("cap", "PUT", `/api/f/${n}/cap`, a, `{"id":"ID","micros":#}`); await tell("the default cap", "PUT", `/api/f/${n}/cap`, a, `{"id":"last","micros":null}`);
  for (const [w, item] of [["units", `{"key":"elevenlabs:character","units":#}`], ["calls", `{"key":"elevenlabs:character","units":1,"calls":#}`], ...["input", "cached_input", "cache_write", "output"].map((k) => [k, `{"usage":{"kind":"tokens","model":"@cf/zai-org/glm-5.3",${["input", "cached_input", "cache_write", "output"].map((o) => `"${o}":${o === k ? "#" : 1}`).join(",")}}}`]), ["neurons", `{"usage":{"kind":"neurons","milli":#}}`], ["awake", `{"usage":{"kind":"awake","instance":"2vcpu-6gib","ms":#}}`], ["count", `{"usage":{"kind":"requests","count":#}}`]]) await each(`quote ${w}`, "POST", "/api/ledger/quote", a, `{"items":[${item}]}`);
  for (const v of FAR) await tell(`uses/${v}`, "GET", `/api/ledger/uses/${encodeURIComponent(v)}`, a);
  // the models' options, and what a provider says was used
  const M = "/api/models/v1", said = `"messages":[{"role":"user","content":"hi"}]`;
  for (const k of ["max_tokens", "max_completion_tokens", "temperature", "top_p", "n", "seed"]) await each(k, "POST", `${M}/chat/completions`, j, `{"model":"cheap",${said},"${k}":#}`);
  await each("dimensions", "POST", `${M}/embeddings`, j, `{"input":"words","dimensions":#}`); await each("a token", "POST", `${M}/embeddings`, j, `{"input":[#]}`);
  const most = 9e18, used = [[0, 0, 0], [10, 10, 1], [1e15, 0, 0], [1e15 + 1, 0, 0], [0, 0, 1e15], [0, 0, 1e15 + 1], [4294967295, 4294967295, 4294967295], [4294967296, 0, 4294967296], [2 ** 53, 0, 2 ** 53], [most, 0, most], [most, most, 1]];
  for (const stream of [false, true]) for (const u of used) { await ai("usage", [u]); await tell(`used ${u}${stream ? ", streamed" : ""}`, "POST", `${M}/chat/completions`, j, `{"model":"medium",${said},"stream":${stream}}`); await tell("a grant after", "POST", `/api/ledger/${a.id}/grant`, op, `{"id":"after-${stream}-${u.join("-")}","micros":900000000,"by":"${by}","why":"far"}`); await lev("forget-standing"); }
  await ai("clear"); await new Promise((r) => setTimeout(r, 1500)); await money("used");
  // a job's steps
  let i = 0; const run = async (w, opn, input, wait = true) => { const r = await tell(`run ${w}`, "POST", `/api/f/${n}/ops/${opn}`, a, `{"id":"r${i += 1}","input":${input}}`); if (wait) { await still(h, n, 45000); const at = r.json?.result?.run; if (at) await tell(`${w} ran`, "GET", `/api/f/${n}/runs/${at}`, a); } };
  for (const v of FAR) { await run(`text max_tokens ${v}`, "text", `{"max_tokens":${v}}`); await run(`post ${v}`, "post", `{"n":${v}}`); }
  for (const [w, k] of [["at", `"at":#`], ["fence", `"fence":#`], ["a field", `"fields":{"n":#}`], ["a section's at", `"at":1,"sections":[{"id":"s","text":"words","at":#}]`]]) for (const v of FAR) await run(`write ${w} ${v}`, "write", `{"source":"s-${v}","revision":"r1","title":"t",${k.replace("#", v)}${k.includes("sections") ? "" : `,"sections":[{"id":"s","text":"words here"}]`}}`);
  // the search
  await each("limit", "POST", `/api/f/${n}/search`, a, `{"q":"words","limit":#}`); await each("after", "POST", `/api/f/${n}/search`, a, `{"q":"words","after":#}`); await each("before", "POST", `/api/f/${n}/search`, a, `{"q":"words","before":#}`); await each("across", "POST", "/api/search", a, `{"q":"words","limit":#}`);
  // records and guards a schedule keeps
  await each("schedule", "POST", `/api/f/${n}/schedules`, a, `{"cron":"0 8 * * *","channel":"chat","record":{"n":#}}`); await each("in a record", "POST", `/api/f/${n}/channels/chat`, a, `{"id":"ID","body":{"n":#}}`);
  // the waits last: some never end
  for (const v of FAR) await run(`wait ${v}`, "wait", `{"ms":${v}}`, false);
  await new Promise((r) => setTimeout(r, 4000)); await h.note("waits", await h.sql(n, "SELECT id, op, status, input, error FROM runs WHERE op = 'wait' ORDER BY id")); await tell("runs", "GET", `/api/f/${n}/runs?op=wait&limit=100`, a);
  await money("at the end"); await h.rows("far", n, "FRAGMENT", ["seen_requests"]); await h.rows("ann's ledger", a.id, "LEDGER", []);
};
