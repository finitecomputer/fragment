// a person's connections: listed, begun, finished, narrowed, disconnected, and each vendor's failure
import { shell, begun, back, named } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test");
  const s = shell(h, a), t = shell(h, b), held = async (provider, email = a.email) => h.note(`held ${provider}`, await h.ctl({ do: "held", email, provider }));
  const list = (w = "listed") => s(w, "GET", "/api/connections");
  await list();
  await h.tell("listed by key", "GET", "/api/connections", { key: a });
  await h.tell("listed by none", "GET", "/api/connections");
  for (const [m, p, body] of [["GET", "one"], ["POST", ""], ["PUT", "one"], ["POST", "one/nothing"], ["GET", "one/authorize"], ["PUT", "nothing/key", { key: "x" }], ["DELETE", "nothing"], ["POST", "nothing/authorize", { access: "read" }]]) await s(`${m} ${p}`, m, `/api/connections${p && "/" + p}`, body);
  await h.tell("authorize by key", "POST", "/api/connections/one/authorize", { key: a, body: { access: "read" } });
  await h.tell("own sign-in by key", "POST", "/api/connections/openrouter/authorize", { key: a, body: {} });
  for (const p of ["search", "mail"]) await s(`authorize ${p}`, "POST", `/api/connections/${p}/authorize`, { access: "read" });
  for (const body of [undefined, "", "not json", {}, [], { access: "admin" }, { access: null }, { access: "write", add: true }, { access: "read", add: 1 }, { access: "read", reconnect: "x" }, { access: "read", more: 1 }]) await s(`authorize one with ${JSON.stringify(body)}`, "POST", "/api/connections/one/authorize", body);
  await s("authorize several read only", "POST", "/api/connections/several/authorize", { access: "read" });
  await s("authorize slack to write", "POST", "/api/connections/slack/authorize", { access: "write" });
  await s("authorize several again at none", "POST", "/api/connections/several/authorize", { access: "write", reconnect: "data_installation_9" });

  // one account
  const connect = async (provider, account, o = {}) => { const g = await begun(h, s, provider, account, o); if (g.url) await back(h, a, `back from ${provider} as ${account}`, g.url, g.cookie); await held(provider); return g; };
  const first = await connect("one", "acct-a");
  await list("one connected");
  await back(h, a, "the same code again", first.url, first.cookie);
  await connect("one", "acct-a", { access: "write" }); await list("read and write");
  await connect("one", "acct-a", { access: "write", grant: "mail.read files.read openid" }); await list("its write scope unticked");
  await connect("one", "acct-a", { grant: "openid" }); await list("nothing ticked");
  await connect("one", "acct-b"); await list("another account");
  // a callback that is not this browser's, nor this person's, nor whole
  let g = await begun(h, s, "one", "acct-a");
  await back(h, a, "with no cookie", g.url); await back(h, b, "as another person", g.url, g.cookie);
  await h.tell("signed out", "GET", new URL(g.url).pathname + new URL(g.url).search, { headers: { cookie: g.cookie } });
  await back(h, a, "with another state", g.url.replace(/state=.{4}/, "state=abcd"), g.cookie);
  await back(h, a, "with no code", g.url.replace(/code=[^&]*/, "code="), g.cookie);
  await back(h, a, "declined", g.url.replace(/code=[^&]*/, "error=access_denied"), g.cookie);
  await back(h, a, "at another provider", g.url.replace("/one/", "/several/"), g.cookie);
  await back(h, a, "at none", g.url.replace("/one/", "/nothing/"), g.cookie);
  await back(h, a, "with a spoiled code", g.url.replace("code=", "code=x"), g.cookie);
  await back(h, a, "at last", g.url, g.cookie);
  for (const w of ["elsewhere", "signed-out", "declined", "not-under-way", "code-refused", "no-scopes", "one-account", "account-limit", "finishing", "no-key", "nothing", ""]) await back(h, a, `refused as ${w}`, `${h.run.base}/api/connections/several/callback?refused=${w}`);
  await back(h, a, "its page", `${h.run.base}/api/connections/several/callback?connected=1`);
  // the vendors' failures
  for (const f of ["omit_id_token", "omit_expires_in", "fail_import", "refuse_more"]) { await h.ctl({ do: f, on: true }); await connect("one", "acct-c"); await list(`after ${f}`); }
  await h.ctl({ do: "refuse_more", on: false });
  await h.ctl({ do: "defer_import" }); await connect("one", "acct-d"); await list("an import under way"); await s("disconnect then", "DELETE", "/api/connections/one");
  h.note("landed", await h.ctl({ do: "land_import" })); await list("landed late");
  await s("disconnected", "DELETE", "/api/connections/one"); await held("one"); await list("none"); await s("disconnected again", "DELETE", "/api/connections/one");
  for (const f of ["fail_revoke", "fail_delete"]) { await connect("one", "acct-e"); await h.ctl({ do: f }); await s(`disconnected, ${f}`, "DELETE", "/api/connections/one"); await held("one"); await list(`after ${f}`); await s("disconnected after it", "DELETE", "/api/connections/one"); await held("one"); }
  await h.ctl({ do: "fail_list_after", reads: 0 }); await list("Pipes failing"); await list("Pipes well");
  for (const p of ["search", "mail"]) await s(`disconnect ${p}`, "DELETE", `/api/connections/${p}`);
  await s("disconnect one's account", "DELETE", "/api/connections/one?account=x");
  await connect("basic", "acct-f"); await connect("slack", "acct-g"); await connect("org", "acct-h"); await list("three more");
  await h.ctl({ do: "authorize", email: a.email, provider: "basic", id: "", authorized: false });
  await h.ctl({ do: "metadata", email: a.email, provider: "org", metadata: { instance_url: "https://other.my.oauth.test", b: 1, a: { d: 1, c: 2 } } }); await list("its metadata changed");
  for (const p of ["basic", "slack", "org"]) await s(`disconnect ${p}`, "DELETE", `/api/connections/${p}`);
  await t("bob's list", "GET", "/api/connections"); await h.rows("the vault", a.id, "VAULT");
  named(h);
};
