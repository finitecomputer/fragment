// The finite agent's object of one build alone in its isolate: woken with a
// message, it runs the turn, and all it asks through the platform's egress
// (the chat, the brain, its tools, its model) is answered from
// finite-turns.json: what a cell of the Rust's answered it in a scenario like
// cell/side's s20, with other words and tools (its PlatformEgress.handle's
// answers, logged), made-up people and a model that echoes. Its alarm is rung here as soon as
// it sets one, so no wait of workerd's timer is in the number.
import { DurableObject } from "cloudflare:workers";
import { FiniteAgentCell } from "./finite-agent/index.js";
import turns from "./finite-turns.json";

let turn = null, used = new Map(), calls = 0, unknown = [];
const answers = turns.map(({ answers }) => { const by = new Map(); for (const a of answers) { const k = `${a.m} ${a.at}`; by.set(k, [...(by.get(k) ?? []), a]); } return by; });
const egress = async (request) => {
  const k = `${request.method} ${request.url.replace("http://", "")}`, all = answers[turn].get(k), n = used.get(k) ?? 0;
  if (request.body) await request.text();
  used.set(k, n + 1);
  if (!k.includes("/draft?")) calls += 1; // (how many drafts a reply has is the clock's to say)
  if (!all) { unknown.push(k); return new Response("{}", { status: 404 }); }
  const a = all[Math.min(n, all.length - 1)];
  return new Response(a.said, { status: a.status, headers: { "content-type": a.type } });
};
export class FiniteAgent extends DurableObject {
  constructor(ctx, env) {
    super(ctx, env);
    this.due = null;
    Object.defineProperty(ctx, "platform", { value: { egress } });
    for (const [name, value] of Object.entries({ setAlarm: async (at) => { this.due = Number(at); }, getAlarm: async () => this.due, deleteAlarm: async () => { this.due = null; } })) Object.defineProperty(ctx.storage, name, { value });
    this.cell = new FiniteAgentCell(ctx, env);
  }
  async told(path, body) {
    const r = await this.cell.fetch(new Request(`https://object.internal${path}`, { method: "POST", headers: { "content-type": "application/json", "x-fragment-release": this.env.FRAGMENT_DEPLOY_ID }, body: JSON.stringify(body) }));
    const said = await r.text();
    if (!r.ok) throw new Error(`${path}: ${r.status} ${said.slice(0, 200)}`);
  }
  /** Turns over a memory of their own, each to its end. */
  async run(list) {
    await this.told("/finite/forget", {});
    for (const n of list) {
      turn = n; used = new Map(); calls = 0;
      await this.told("/finite/wake", turns[n].wake);
      for (let i = 0; this.due !== null && i < 9; i++) { this.due = null; await this.cell.alarm({ isRetry: false, retryCount: 0 }); }
      const wanted = turns[n].answers.filter((a) => !a.at.includes("/draft?")).length;
      if (calls !== wanted || unknown.length) return [`turn ${n + 1}`, `${calls} calls, the Rust's were ${wanted}`, unknown.splice(0).slice(0, 3)];
    }
    return null;
  }
}
const JOBS = { mix: turns.map((_, i) => i), "a turn, words alone": [0], "a turn that reads a page": [2], "a turn that searches a brain": [4] };
export default {
  async fetch(request, env) {
    const asked = await request.json();
    if (asked.do === "take") return Response.json(Object.keys(JOBS));
    const it = env.AGENT.getByName("one"); let bad = 0, other = null;
    for (let n = 0; n < asked.n; n++) { const r = await it.run(JOBS[asked.do]); if (r) { bad += 1; other ??= r; } }
    return Response.json({ bad, other });
  },
};
