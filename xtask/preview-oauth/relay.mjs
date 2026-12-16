// Only the dev account binds Register. The public Worker can look up a
// return, never issue one. Neither knows an OAuth client secret or verifier.
import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";

const headers = {
  "cache-control": "no-store",
  "referrer-policy": "no-referrer",
  "content-security-policy": "default-src 'none'; frame-ancestors 'none'",
};
function refused() {
  return new Response("This connection could not be returned. Start again from Settings.", {status: 400, headers});
}
function route(url) {
  if (url.origin !== "https://branch-connections.finite.build" || url.username || url.password || url.hash) return null;
  return /^\/api\/connections\/([a-z0-9](?:[a-z0-9-]{0,30}[a-z0-9])?)\/callback$/.exec(url.pathname)?.[1];
}
const isState = s => typeof s === "string" && /^[a-f0-9]{64}$/.test(s);
// Matches xtask/src/deploy/preview.rs::managed_branch (`sc-<12 hex>` or `pr-<1..=6 digits, no leading zero>`).
const isBranch = s => typeof s === "string" && /^(?:sc-[a-f0-9]{12}|pr-[1-9][0-9]{0,5})$/.test(s);

export class Register extends WorkerEntrypoint {
  async fetch(request) {
    const url = new URL(request.url);
    const provider = route(url);
    const branch = this.ctx.props?.branch;
    if (request.method !== "POST" || !provider || url.search || !isBranch(branch)) return refused();
    const state = await request.text();
    if (!isState(state)) return refused();
    const id = this.env.RETURNS.newUniqueId();
    await this.env.RETURNS.get(id).begin({branch, provider, state});
    return new Response(id.toString(), {headers});
  }
}

// One object per attempt. No code is stored. A delayed alarm can only
// delay deletion: lookup enforces the same ten-minute lifetime as Fragment.
export class Return extends DurableObject {
  async begin(record) {
    const expires = Date.now() + 600_000;
    await this.ctx.storage.setAlarm(expires);
    await this.ctx.storage.put("return", {...record, expires});
  }
  // Routing is repeatable. Only the branch, after it sees the right
  // browser cookie and live session, can consume an authorization.
  async lookup(provider) {
    const record = await this.ctx.storage.get("return");
    if (!record || record.provider !== provider || record.expires <= Date.now()) return null;
    return record;
  }
  async alarm() {
    await this.ctx.storage.deleteAll();
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    const provider = route(url);
    if (request.method !== "GET" || !provider) return refused();
    const params = url.searchParams;
    const states = params.getAll("state"), codes = params.getAll("code"), errors = params.getAll("error");
    // The same visible ASCII code as own_signin::valid_code. A refusal
    // forwards no vendor text. Extra Google fields never enter Location.
    if (states.length !== 1 || !isState(states[0]) || codes.length + errors.length !== 1 ||
        (codes.length && !/^[!-~]{1,512}$/.test(codes[0])) || (errors.length && !errors[0])) return refused();
    let id;
    try { id = env.RETURNS.idFromString(states[0]); } catch { return refused(); }
    const record = await env.RETURNS.get(id).lookup(provider);
    if (!record || !isBranch(record.branch) || !isState(record.state)) return refused();
    const target = new URL("https://" + record.branch + ".finite.build/api/connections/" + provider + "/callback");
    target.searchParams.set("state", record.state);
    if (codes.length) target.searchParams.set("code", codes[0]);
    else target.searchParams.set("error", "access_denied");
    return new Response(null, {status: 303, headers: {...headers, location: target.href}});
  },
};
