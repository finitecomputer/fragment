// A person's Vault: every route of it, on both.
import { Both, answered } from "./side.mjs";
import path from "node:path";
import { createHash } from "node:crypto";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const T = 1_790_000_000_000;
const own = (extra) => ({ name: "e2e-mail", kind: "own", hosts: ["api.mail.test"], placements: [{ basic: "password" }], env: ["E2E_MAIL_KEY"], ...extra });
const providers = [
  { name: "x", kind: "operator", hosts: ["api.x.com", "api.twitter.com"], placements: [{ header: "authorization", format: "Bearer {}" }], env: ["X_API_BEARER_TOKEN"], deny: ["* /2/usage/**"] },
  { name: "openrouter", kind: "own", hosts: ["openrouter.ai"], placements: [{ header: "authorization", format: "Bearer {}" }], env: ["OPENROUTER_API_KEY"], oauth: { authorize: "https://openrouter.ai/auth", exchange: "https://openrouter.ai/api/v1/auth/keys", manage: "https://openrouter.ai/settings/keys" } },
  own({}),
  { name: "gitlab", kind: "connection", title: "GitLab", hosts: ["gitlab.com"], placements: [{ header: "authorization", format: "Bearer {}" }], connection_oauth: { client_id: "gl-client", authorize: "https://gitlab.com/oauth/authorize", exchange: "https://gitlab.com/oauth/token", revoke: "https://gitlab.com/oauth/revoke", access: { read: { scopes: ["read_api", "openid", "email"] }, write: { scopes: ["api", "openid", "email"] } } }, scope_names: { read_api: "API (read)", api: "API" }, env: ["GITLAB_OAUTH_ACCESS_TOKEN"], accounts_max: 3 },
];
const vars = {
  FRAGMENT_PLATFORM_URL: "http://127.0.0.1:8791", FRAGMENT_HOST_SUFFIX: "fragment.localhost", FRAGMENT_EGRESS_LOCAL: "allow", CODESTORAGE_ORG: "dev", CODESTORAGE_API_URL: "http://127.0.0.1:9", FRAGMENT_DEPLOY_ID: "one",
  FRAGMENT_PROVIDERS: JSON.stringify(providers), FRAGMENT_CONNECTION_TOKENS: "vault", WORKOS_API_URL: "http://workos.test", FRAGMENT_TEST_SECRET: "side-test-secret-0123456789abcdef0123456789",
};
const secrets = { HOST_SECRET: "a".repeat(20) + "0123456789abcdefghijklmnopqrstuv", WORKOS_CLIENT_ID: "client_side", WORKOS_API_KEY: "sk_side", ...Object.fromEntries((process.env.MORE_SECRETS ?? "").split(",").filter(Boolean).map((k) => [k, "gl-secret"])) };
const both = new Both(rust, blood, vars, secrets);
const P = "npub1" + "q".repeat(58);
const H = { "x-fragment-vault": "1" };
const lives = { "ada--k3f9": "npub1ada", "bob--k3f9": "npub1bob", "site--k3f9": "npub1site", "gone--k3f9": null };
let failing = null;
both.script((c) => {
  if (failing) return failing(c);
  if (c.path === "/call/life") return answered(JSON.stringify(lives[c.to.split("/")[1]] ?? null));
  return null;
});
const v = (what, p, body, o = {}) => both.ask(what, "VAULT", o.person ?? P, p, { body: body === undefined ? "null" : typeof body === "string" && o.raw ? body : JSON.stringify(body), headers: H, ...o });
const nsec = "7f7ff03d123792d6ac594bfa67bf6d0c0ab55b6b1fdb6249303fe861f1ccba9a";
try {
  await both.start();
  await both.clock(T);
  // the ways in
  await v("no marker", "/vault/list", undefined, { headers: {} });
  await v("no route", "/vault/nothing/here", undefined);
  await v("another release", "/vault/list", undefined, { headers: { ...H, "x-fragment-release": "two" } });
  await v("list, empty", "/vault/list");
  // put
  const put = (name, body, what) => v(what ?? `put ${name}`, `/vault/put/${name}`, body);
  await put("github", { value: "ghp_abc123", hosts: ["api.github.com"], agents: ["ada--k3f9", "bob--k3f9"] });
  await put("weather", { value: "  w-1 \n", hosts: ["api.weather.test", "b.weather.test"], place: { query: "key" }, agents: ["ada--k3f9"], apps: [{ app: "site--k3f9", key: "WEATHER_KEY" }] });
  await put("nostr", { value: nsec, hosts: ["relay.test"], place: { sign: "nip98" }, agents: ["ada--k3f9"] });
  await put("nostr2", { value: "not a key", hosts: ["relay.test"], place: { sign: "nip98" }, agents: ["ada--k3f9"] });
  await put("nostr3", { value: "zz".repeat(32), hosts: ["relay.test"], place: { sign: "nip98" }, agents: ["ada--k3f9"] });
  await put("parked", { value: "p-1", agents: ["gone--k3f9"] });
  await put("weather2", { value: "w-2", hosts: ["api.weather.test"], apps: [{ app: "site--k3f9", key: "WEATHER_KEY" }] }, "put binds a key twice");
  for (const [n, b] of [
    ["Bad", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"] }], ["none", { value: "x", hosts: ["a.test"] }], ["none", { value: "", hosts: ["a.test"], agents: ["ada--k3f9"] }],
    ["none", { value: "a b", hosts: ["a.test"], agents: ["ada--k3f9"] }], ["none", { value: "x", hosts: ["http://a.test"], agents: ["ada--k3f9"] }], ["none", { value: "x", hosts: ["*.a.test"], agents: ["ada--k3f9"] }],
    ["none", { value: "x", hosts: ["a.test", "a.test"], agents: ["ada--k3f9"] }], ["none", { value: "x", hosts: Array.from({ length: 9 }, (_, i) => `h${i}.test`), agents: ["ada--k3f9"] }],
    ["none", { value: "x", hosts: ["a.test"], agents: ["ada"] }], ["none", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"], place: { header: "Host" } }],
    ["none", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"], place: { header: "x-a", format: "no slot" } }], ["none", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"], place: { basic: "both" } }],
    ["none", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"], place: { header: "x-a", query: "b" } }], ["none", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"], place: { sign: "nip07" } }],
    ["none", { hosts: ["a.test"], agents: ["ada--k3f9"] }], ["none", { value: "x", hosts: ["a.test"], apps: [{ app: "site--k3f9", key: "lower" }] }], ["none", { value: "x", hosts: ["openrouter.ai"], agents: ["ada--k3f9"] }],
    ["none", { value: "x", hosts: ["é.test"], agents: ["ada--k3f9"] }], ["none", { value: "é", hosts: ["a.test"], agents: ["ada--k3f9"] }], ["none", { value: "x".repeat(20000), hosts: ["a.test"], agents: ["ada--k3f9"] }],
    ["none", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"], more: 1 }], ["none", { value: 7 }], ["none", []], ["none", "text"],
    ["none", { connection: { provider: "gitlab" }, value: "x", apps: [{ app: "site--k3f9", key: "GL" }] }], ["none", { connection: { provider: "nope" }, apps: [{ app: "site--k3f9", key: "GL" }] }],
    ["none", { connection: { provider: "gitlab" }, agents: ["ada--k3f9"] }], ["github", { connection: { provider: "gitlab" }, apps: [{ app: "site--k3f9", key: "GL" }] }],
  ]) await put(n, b, `put refused ${n} ${JSON.stringify(b).slice(0, 90)}`);
  await v("put, no JSON", "/vault/put/none", "{\"value\": ", { raw: true });
  await v("put, twice the member", "/vault/put/none", "{\"value\":\"a\",\"value\":\"b\"}", { raw: true });
  await both.clock(T + 1000);
  await put("github", { hosts: ["api.github.com", "uploads.github.com"], agents: ["ada--k3f9"] }, "put with no value keeps it");
  const list = JSON.parse((await v("list", "/vault/list")).body);
  const rev = Object.fromEntries((list.secrets ?? []).map((s) => [s.name, s.revision]));
  await put("github", { hosts: ["api.github.com"], agents: ["ada--k3f9", "bob--k3f9"], held: rev.github }, "put, held as read");
  await put("github", { hosts: ["api.github.com"], agents: ["ada--k3f9"], held: rev.github }, "put, held since changed");
  await put("github", { value: "x", hosts: ["api.github.com"], agents: ["ada--k3f9"], held: "none" }, "put, held for none");
  await put("fresh", { value: "x", hosts: ["api.fresh.test"], agents: ["ada--k3f9"], held: "none" }, "put, held none and none");
  failing = () => answered({ error: "host_failed", message: "the fragment is down" }, 500);
  await put("lost", { value: "x", hosts: ["api.lost.test"], agents: ["ada--k3f9"] }, "put, a life not answered");
  failing = null;
  await put("gl", { connection: { provider: "gitlab" }, apps: [{ app: "site--k3f9", key: "GITLAB_TOKEN" }] }, "put a connection");
  await both.clock(T + 2000);
  await put("gl", { connection: { provider: "gitlab", account: "held_00" }, apps: [{ app: "site--k3f9", key: "GITLAB_TOKEN" }, { app: "gone--k3f9", key: "GL" }] }, "put a connection again");
  await put("gl", { value: "x", hosts: ["gitlab.com"], agents: ["ada--k3f9"] }, "put a value over a connection");
  // a hand-off
  await v("hand-off", "/vault/handoff/moved", ["old-1 api_key", { value: "m-1", hosts: ["api.moved.test"], agents: ["bob--k3f9"] }]);
  await v("hand-off again", "/vault/handoff/moved", ["old-1 api_key", { value: "m-2", hosts: ["api.moved.test"], agents: ["bob--k3f9"] }]);
  await v("hand-off onto another's", "/vault/handoff/github", ["old-2 api_key", { value: "m-2", hosts: ["api.moved.test"], agents: ["bob--k3f9"] }]);
  await v("hand-off with no value", "/vault/handoff/moved2", ["old-3 api_key", { hosts: ["api.moved.test"], agents: ["bob--k3f9"] }]);
  await v("hand-off of a connection", "/vault/handoff/moved2", ["old-3 api_key", { connection: { provider: "gitlab" }, apps: [{ app: "site--k3f9", key: "G" }] }]);
  await v("hand-off, malformed", "/vault/handoff/moved2", { a: 1 });
  await both.held("after puts", "VAULT", P);
  // names, lend, lent, fill
  await v("names", "/vault/names", { agents: [["ada--k3f9", "npub1ada"], ["bob--k3f9", "npub1bob"], ["bob--k3f9", "npub1other"], ["gone--k3f9", "npub1gone"]] });
  await v("names, more", "/vault/names", { agents: [], x: 1 });
  await v("lend", "/vault/lend/github/site--k3f9", { key: "GITHUB_TOKEN" });
  await v("lend again, another key", "/vault/lend/github/site--k3f9", { key: "GH" });
  await v("lend a key taken", "/vault/lend/github/site--k3f9", { key: "WEATHER_KEY" });
  await v("lend what signs", "/vault/lend/nostr/site--k3f9", { key: "N" });
  await v("lend none held", "/vault/lend/nothing/site--k3f9", { key: "N" });
  await v("lend to no app", "/vault/lend/github/Site", { key: "N" });
  await v("lend, bad key", "/vault/lend/github/site--k3f9", { key: "a b" });
  for (const [w, a] of [["lent", ["site--k3f9", "npub1site", "WEATHER_KEY", "api.weather.test"]], ["lent, another host", ["site--k3f9", "npub1site", "WEATHER_KEY", "evil.test"]], ["lent, another life", ["site--k3f9", "npub1else", "WEATHER_KEY", "api.weather.test"]], ["lent, no such key", ["site--k3f9", "npub1site", "NOPE", "api.weather.test"]], ["lent a connection", ["site--k3f9", "npub1site", "GITLAB_TOKEN", "gitlab.com"]], ["lent a connection, elsewhere", ["site--k3f9", "npub1site", "GITLAB_TOKEN", "evil.test"]], ["lent, short", ["site--k3f9"]]]) await v(w, "/vault/lent", a);
  const fill = (what, o) => v(what, "/vault/fill", { agent: "ada--k3f9", life: "npub1ada", host: "api.github.com", names: ["github"], method: "GET", url: "https://api.github.com/user", bodySha256: null, ...o });
  await fill("fill", {});
  await fill("fill two, one elsewhere", { names: ["github", "weather"] });
  await fill("fill none", { names: [] });
  await fill("fill too many", { names: Array.from({ length: 40 }, () => "github") });
  await fill("fill, another's", { agent: "eve--k3f9" });
  await fill("fill, another life", { life: "npub1old" });
  await fill("fill parked", { agent: "gone--k3f9", life: "npub1gone", names: ["parked"] });
  await fill("fill a connection", { names: ["gl"] });
  await fill("fill none held", { names: ["nothing"] });
  const sig = (what, o) => fill(what, { names: ["nostr"], host: "relay.test", url: "https://relay.test/a?b=c%20d", method: "post", bodySha256: createHash("sha256").update("hi").digest("hex"), ...o });
  await sig("sign", {});
  await sig("sign, no body", { bodySha256: null, method: "GET", url: "https://relay.test" });
  await sig("sign, a port", { url: "https://relay.test:443/x/../y" });
  await sig("sign, http", { url: "http://relay.test/" });
  await sig("sign, elsewhere", { url: "https://evil.test/" });
  await sig("sign, no URL", { url: "relay.test" });
  await sig("sign, a method", { method: "BREW" });
  await sig("sign, a hash", { bodySha256: "AB" });
  // lives from before they were kept
  await v("as before lives", "/vault/as-before-lives");
  await fill("fill binds a legacy grant", {});
  await v("lent binds a legacy grant", "/vault/lent", ["site--k3f9", "npub1site", "WEATHER_KEY", "api.weather.test"]);
  await v("a life ended", "/vault/ended", ["bob--k3f9", "npub1bob"]);
  await v("a life ended again", "/vault/ended", ["bob--k3f9", "npub1bob"]);
  await v("no life ended", "/vault/ended", ["bob--k3f9", ""]);
  await v("no name ended", "/vault/ended", ["Bob", "x"]);
  await both.held("mid lives", "VAULT", P);
  await v("bind", "/vault/bind");
  await v("bind again", "/vault/bind");
  await both.held("after lives", "VAULT", P);
  // asks
  const ask = (what, a, by = ["ada--k3f9", "Ada", "https://pic.test/a.png"], life = "npub1ada") => v(what, "/vault/ask", [...by, a, life]);
  const a1 = JSON.parse((await ask("ask", { name: "stripe", why: "to read \"invoices\" <b>now</b>", hosts: ["api.stripe.com"] })).body);
  const a2 = JSON.parse((await ask("ask for one held", { name: "github", why: "for uploads", hosts: ["uploads.github.com"] }, ["bob--k3f9", "Bob", null], "npub1bob")).body);
  const a3 = JSON.parse((await ask("ask to replace", { name: "weather", why: "it was refused", replace: true })).body);
  await ask("ask, bad", { name: "Stripe", why: "x" });
  await ask("ask, no why", { name: "s", why: " " });
  await ask("ask, long why", { name: "s", why: "é".repeat(201) });
  await ask("ask, bad host", { name: "s", why: "x", hosts: ["*"] });
  await ask("ask, more", { name: "s", why: "x", nope: 1 });
  await v("notices", "/vault/notices");
  await v("notices, linked", "/vault/notices/linked");
  await v("asked", `/vault/asked/${a1.id}`, "ada--k3f9");
  await v("asked by another", `/vault/asked/${a1.id}`, "bob--k3f9");
  await v("asked, none", `/vault/asked/${"0".repeat(32)}`, "ada--k3f9");
  await v("answer, wrong held", `/vault/answer/${a1.id}`, { held: "x", value: "sk_1" });
  await v("answer, nothing", `/vault/answer/${a1.id}`, { held: "none" });
  await v("answer, allow for new", `/vault/answer/${a1.id}`, { held: "none", allow: true });
  await v("answer", `/vault/answer/${a1.id}`, { held: "none", value: "sk_1" });
  await v("answer again", `/vault/answer/${a1.id}`, { held: "none", value: "sk_1" });
  const now = JSON.parse((await v("list again", "/vault/list")).body);
  const rev2 = Object.fromEntries((now.secrets ?? []).map((s) => [s.name, s.revision]));
  await v("answer allow, with a value", `/vault/answer/${a2.id}`, { held: rev2.github, allow: true, value: "x" });
  await v("answer allow", `/vault/answer/${a2.id}`, { held: rev2.github, allow: true });
  await v("answer replace, no value", `/vault/answer/${a3.id}`, { held: rev2.weather, replace: true });
  await v("answer replace", `/vault/answer/${a3.id}`, { held: rev2.weather, replace: true, value: "w-9" });
  const a4 = JSON.parse((await ask("ask to decline", { name: "later", why: "soon" })).body);
  await v("decline", `/vault/decline/${a4.id}`);
  await v("decline again", `/vault/decline/${a4.id}`);
  await v("decline none", `/vault/decline/nothing`);
  const a5 = JSON.parse((await ask("ask by one made again", { name: "again", why: "soon" })).body);
  lives["ada--k3f9"] = "npub1ada2";
  await v("answer one made again since", `/vault/answer/${a5.id}`, { held: "none", value: "x" });
  lives["ada--k3f9"] = "npub1ada";
  const a6 = JSON.parse((await ask("ask to expire", { name: "again", why: "soon" })).body);
  await ask("ask again for the same", { name: "again", why: "sooner" });
  for (let i = 0; i < 22; i++) await ask(`ask ${i} of many`, { name: `many-${i}`, why: "x" });
  await both.held("after asks", "VAULT", P);
  await v("notices, many", "/vault/notices");
  await both.clock(T + 10 * 24 * 3600 * 1000);
  await v("asked, late", `/vault/asked/${a6.id}`, "ada--k3f9");
  await v("notices, late", "/vault/notices");
  await both.held("asks expired", "VAULT", P);
  // own keys
  const T2 = T + 10 * 24 * 3600 * 1000;
  await v("own key", "/vault/own/openrouter", { key: "sk-or-1" });
  await v("own key, spaced", "/vault/own/openrouter", { key: "sk or" });
  await v("own key, trimmed", "/vault/own/e2e-mail", { key: " mail-1\n" });
  await v("own key of none", "/vault/own/x", { key: "k" });
  await v("own key of nobody", "/vault/own/nothing", { key: "k" });
  await v("own keys", "/vault/own-keys", ["openrouter", "e2e-mail", "x"]);
  await v("own keys, too many", "/vault/own-keys", Array.from({ length: 40 }, () => "x"));
  await v("own key removed", "/vault/own/openrouter", null);
  await v("own keys, one removed", "/vault/own-keys", ["openrouter", "e2e-mail"]);
  await v("hand-over", "/vault/own-handover", [["openrouter", "sk-old", 5], ["Bad Name \"x\"\u0007é", "k", 6], ["mailer", "with space", 7], ["mailer", "ok", 8]]);
  await v("hand-over again", "/vault/own-handover", [["mailer", "ok2", 9]]);
  await v("hand-over, too many", "/vault/own-handover", Array.from({ length: 70 }, (_, i) => [`p${i}`, "k", i]));
  await v("names with own", "/vault/names", { agents: [] });
  const s1 = JSON.parse((await v("sign-in", "/vault/sign-in/openrouter")).body);
  await v("sign-in to none", "/vault/sign-in/e2e-mail");
  await v("signed in, another's", "/vault/signed-in/e2e-mail", s1[0]);
  await v("signed in, gone", "/vault/signed-in/openrouter", s1[0]);
  const s2 = JSON.parse((await v("sign-in 2", "/vault/sign-in/openrouter")).body);
  await v("signed in", "/vault/signed-in/openrouter", s2[0]);
  const s3 = JSON.parse((await v("sign-in 3", "/vault/sign-in/openrouter")).body);
  await v("expire sign-ins", "/vault/expire-sign-ins");
  await v("signed in, late", "/vault/signed-in/openrouter", s3[0]);
  for (let i = 0; i < 12; i++) await v(`sign-in many ${i}`, "/vault/sign-in/openrouter");
  // held connections
  const grant = (o = {}) => ({ import: "compatibility", grant: { access: "at-1", refresh: "rt-1" }, expires_in: 7200, scopes: ["read_api", "openid", "email"], label: "a@b.test", identifier: "sub-1", metadata: null, ...o });
  await v("held list, none", "/vault/held/list", ["gitlab", "x"]);
  await v("held list, bad", "/vault/held/list", ["Git Lab"]);
  await v("held state, none", "/vault/held/state/gitlab");
  await v("held import", "/vault/held/import/gitlab", grant());
  await v("held import, spaced", "/vault/held/import/gitlab", grant({ grant: { access: "a b", refresh: "r" } }));
  await v("held import, to none", "/vault/held/import/x", grant());
  await v("held import, add", "/vault/held/import/gitlab", grant({ import: "add", identifier: "sub-2", label: null, expires_in: null, grant: { access: "at-2", refresh: "rt-2" } }));
  await v("held import, add 3", "/vault/held/import/gitlab", grant({ import: "add", identifier: "sub-3", grant: { access: "at-3", refresh: "rt-3" } }));
  await v("held import, full", "/vault/held/import/gitlab", grant({ import: "add", identifier: "sub-4", grant: { access: "at-4", refresh: "rt-4" } }));
  const l = JSON.parse((await v("held list", "/vault/held/list", ["gitlab"])).body);
  await v("held state", "/vault/held/state/gitlab");
  const ids = [...JSON.stringify(l).matchAll(/held_[0-9a-f]+/g)].map((m) => m[0]).filter((x, i, a) => a.indexOf(x) === i);
  await v("held reauthorize", "/vault/held/import/gitlab", grant({ import: { reauthorize: ids[1] }, identifier: "sub-2", label: "again@b.test", grant: { access: "at-2b", refresh: "rt-2b" } }));
  await v("held reauthorize, another", "/vault/held/import/gitlab", grant({ import: { reauthorize: ids[1] }, identifier: "sub-9" }));
  await v("held token", "/vault/held/token/gitlab", { account: null, credential: false });
  await v("held token, credential", "/vault/held/token/gitlab", { account: ids[1], credential: true });
  await v("held token, none such", "/vault/held/token/gitlab", { account: "held_ff", credential: false });
  await v("held token, more", "/vault/held/token/gitlab", { account: null, credential: false, x: 1 });
  let token = answered({ access_token: "at-new", refresh_token: "rt-new", expires_in: 7200, scope: "read_api openid" });
  const vendor = [];
  both.script(null, (c) => vendor[0]?.(c) ?? null);
  vendor[0] = () => answered({ access_token: "at-new", refresh_token: "rt-new", expires_in: 7200, scope: "read_api openid" });
  await v("held expire", "/vault/held/expire/gitlab", 60000);
  await v("held token, refreshed", "/vault/held/token/gitlab", { account: null, credential: false });
  await v("held token, after", "/vault/held/token/gitlab", { account: null, credential: true });
  vendor[0] = () => answered({ error: "server_error" }, 503);
  await v("held token, alive though not refreshed", "/vault/held/token/gitlab", { account: ids[1], credential: false });
  await v("held token, resting", "/vault/held/token/gitlab", { account: ids[1], credential: false });
  await v("held expire now", "/vault/held/expire/gitlab", null);
  await both.clock(T2 + 1000);
  await v("held token, not refreshed", "/vault/held/token/gitlab", { account: ids[1], credential: false });
  await v("held token, resting and dead", "/vault/held/token/gitlab", { account: ids[1], credential: false });
  vendor[0] = () => answered({ error: "invalid_grant" }, 400);
  await v("held token, refused", "/vault/held/token/gitlab", { account: ids[2], credential: false });
  await v("held token, refused before", "/vault/held/token/gitlab", { account: ids[2], credential: false });
  vendor[0] = () => answered("not JSON", 200);
  await v("held token, no JSON", "/vault/held/token/gitlab", { account: ids[0], credential: false });
  await both.held("held", "VAULT", P);
  vendor[0] = () => answered("", 200);
  await v("held end", "/vault/held/end/gitlab", ids[2]);
  await v("held end, none", "/vault/held/end/gitlab", "held_ff");
  vendor[0] = () => answered("", 500);
  await v("held end, not confirmed", "/vault/held/end/gitlab", null);
  await v("held no route", "/vault/held/what/gitlab");
  await v("held list, after", "/vault/held/list", ["gitlab"]);
  // removed
  await v("delete, held changed", "/vault/delete/fresh", "nope");
  await v("delete", "/vault/delete/fresh", null);
  await v("delete none", "/vault/delete/fresh", null);
  await both.held("before the wipe", "VAULT", P);
  // kept over a restart
  await both.restart();
  await both.clock(T2 + 2000);
  await v("list after a restart", "/vault/list");
  await v("notices after a restart", "/vault/notices");
  // a wipe
  const W = { "x-fragment-wipe": "1" };
  await v("wipe, unmarked", "/wipe/view", undefined, { headers: H });
  for (const r of ["view", "begin", "end", "view", "nothing", "held/list", "held/token/gitlab", "held/delete/gitlab"]) await v(`wipe ${r}`, `/wipe/${r}`, r.startsWith("held/list") ? ["gitlab"] : r.startsWith("held/") ? ids[1] : undefined, { headers: { ...H, ...W } });
  await both.held("wiped", "VAULT", P);
  await v("put after a wipe", "/vault/put/github", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"] });
  await v("own key after a wipe", "/vault/own/openrouter", { key: "x" });
  await v("ask after a wipe", "/vault/ask", ["ada--k3f9", "Ada", null, { name: "s", why: "x" }, "npub1ada"]);
  await v("sign-in after a wipe", "/vault/sign-in/openrouter");
  await v("import after a wipe", "/vault/held/import/gitlab", grant());
  await v("list after a wipe", "/vault/list");
  await both.restart();
  await both.clock(T2 + 3000);
  await v("list, wiped and again", "/vault/list");
  await both.held("wiped and again", "VAULT", P);
  // a release from before asks wipes
  const Q = "npub1" + "z".repeat(58);
  await v("Q ask", "/vault/ask", ["ada--k3f9", "Ada", null, { name: "s", why: "x" }, "npub1ada"], { person: Q });
  await v("Q put", "/vault/put/github", { value: "x", hosts: ["a.test"], agents: ["ada--k3f9"] }, { person: Q });
  await v("Q import", "/vault/held/import/gitlab", grant(), { person: Q });
  await v("Q wiped as before", "/vault/wipe-as-before", undefined, { person: Q });
  await v("Q list", "/vault/list", undefined, { person: Q });
  await both.held("Q", "VAULT", Q);
} finally {
  await both.stop();
}
console.log(`${both.steps} compared, ${both.off} differ`);
process.exit(both.off ? 1 : 0);
