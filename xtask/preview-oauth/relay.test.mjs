import assert from "node:assert/strict";
import { after, test } from "node:test";
import { readFileSync } from "node:fs";
import { Miniflare, convertV4MiniflareOptions } from "miniflare";

const read = name => readFileSync(new URL(name, import.meta.url), "utf8");
const origin = "https://branch-connections.finite.build";
const callback = origin + "/api/connections/google/callback";
const a = "sc-012345abcdef", b = "sc-fedcba543210", pr = "pr-1894";
const state = "a".repeat(64);
const worker = { modules: true, compatibilityDate: "2026-01-01" };
function options(script = read("relay.mjs")) {
  // Wrangler's pinned Miniflare on real workerd, with no provider traffic.
  return convertV4MiniflareOptions({
    cf: false,
    logRequests: false,
    workers: [
      { ...worker, name: "relay", script, durableObjects: { RETURNS: { className: "Return", useSQLite: true } } },
      ...[a, b, "preview", "sc-012345abcdef.other", pr, "pr-0", "pr-01894", "pr-1234567", "pr-1894.other"].map((branch, i) => ({
        ...worker,
        name: "caller" + i,
        script: "export default {fetch(r, env) {return env.SERVICE.fetch(r)}}",
        serviceBindings: { SERVICE: { name: "relay", entrypoint: "Register", props: { branch } } },
      })),
    ],
  });
}
const mf = new Miniflare(options());
after(() => mf.dispose());
const post = { method: "POST", body: state };
async function mint(i, path = callback) {
  return (await mf.getWorker("caller"+i)).fetch(path, post);
}
const visit = url => mf.dispatchFetch(url, { redirect: "manual" });
const invalid = async response => {
  assert.equal(response.status, 400);
  assert.equal(response.headers.get("location"), null);
  assert.equal(response.headers.get("cache-control"), "no-store");
  assert.ok(!(await response.text()).includes(state));
};

test("only the private binding can issue a ticket for a managed preview", async () => {
  await invalid(await mf.dispatchFetch(callback,post));
  await invalid(await mint(2));
  await invalid(await mint(3));
  for (const badPr of [5, 6, 7, 8]) await invalid(await mint(badPr));
  await invalid(await mint(0,callback+"?branch="+b));
  await invalid(await mint(0,callback.replace("branch-connections","untrusted")));
  const caller = await mf.getWorker("caller0");
  await invalid(await caller.fetch(callback,{method:"POST",body:"short"}));
});

test("parallel previews return only to their bound host and path, even on a retry", async () => {
  const [x, y] = await Promise.all([0, 1].map(async i => (await mint(i)).text()));
  assert.match(x,/^[a-f0-9]{64}$/);
  assert.notEqual(x, y);
  assert.notEqual(x, state);
  const url = callback+"?code=c%2B%2F%3D&state="+x+"&next=https://example.org&scope=untrusted";
  const results = await Promise.all([visit(url),visit(url)]);
  assert.deepEqual(results.map(r => r.status), [303, 303]);
  const [accepted] = results;
  assert.equal(accepted.headers.get("location"),"https://"+a+".finite.build/api/connections/google/callback?state="+state+"&code=c%2B%2F%3D");
  assert.equal(accepted.headers.get("referrer-policy"),"no-referrer");
  assert.equal(accepted.headers.get("cache-control"),"no-store");
  assert.equal(results[1].headers.get("location"), accepted.headers.get("location"));
  const declined = await visit(callback+"?state="+y+"&error=access_denied&error_description=private");
  assert.equal(declined.headers.get("location"),"https://"+b+".finite.build/api/connections/google/callback?state="+state+"&error=access_denied");
});

test("malformed responses and provider mixups never redirect", async () => {
  const ticket = await (await mint(0)).text();
  const url = callback+"?state="+ticket;
  for (const bad of [url,url+"&code=a&code=b",url+"&code=a&error=no",url+"&code=a&state="+ticket,url+"&code=%0d%0a",
    url.replace("/google/","/linear/")+"&code=a",url.replace("https:", "http:")+"&code=a",
    url.replace("branch-connections","other")+"&code=a",callback+"?state="+state+"&code=a"]) {
    await invalid(await visit(bad));
  }
  assert.equal((await visit(url+"&code=ok")).status,303);
});

test("another browser cannot burn the route, and restart preserves it only until expiry", async () => {
  const ticket = await (await mint(0)).text();
  const url = callback + "?state=" + ticket + "&code=ok";
  // The first browser has no session or cookie at the branch. It must
  // still be possible to finish there in the browser that started it.
  const first = (await visit(url)).headers.get("location");
  assert.ok(first);
  await mf.setOptions(options());
  assert.equal((await visit(url)).headers.get("location"), first);
  // Restart ten minutes later while the original alarm is still pending.
  // Expiry must be checked on the read as well as by storage cleanup.
  const later = "const now = Date.now; Date.now = () => now() + 600_000;";
  await mf.setOptions(options(read("relay.mjs") + "\n" + later));
  try {
    await invalid(await visit(url + "&branch=" + b));
  } finally {
    await mf.setOptions(options());
  }
});

test("PR preview branches (pr-<number>) register and return to their own host", async () => {
  const ticketRes = await mint(4);
  assert.equal(ticketRes.status, 200);
  const ticket = await ticketRes.text();
  assert.match(ticket, /^[a-f0-9]{64}$/);
  const back = await visit(callback + "?state=" + ticket + "&code=pr_ok_123");
  assert.equal(back.status, 303);
  assert.equal(
    back.headers.get("location"),
    "https://" + pr + ".finite.build/api/connections/google/callback?state=" + state + "&code=pr_ok_123",
  );
  assert.equal(back.headers.get("referrer-policy"), "no-referrer");
  assert.equal(back.headers.get("cache-control"), "no-store");
});

test("provider names follow the catalog", async () => {
  const path = name => callback.replace("/google/", "/" + name + "/");
  for (const name of ["-a","bad_thing","a-","a".repeat(33)]) await invalid(await mint(0,path(name)));
  const token = await (await mint(0,path("1-service"))).text();
  assert.equal((await visit(path("1-service")+"?code=ok&state="+token)).status,303);
});
