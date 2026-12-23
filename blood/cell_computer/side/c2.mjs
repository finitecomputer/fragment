// several accounts at one connection, a person's own keys, and a sign-in for one
import { shell, begun, back, named } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test"), b = await h.person("bob@e2e.test");
  const s = shell(h, a), t = shell(h, b), list = async (w) => (await s(w, "GET", "/api/connections")).json?.providers?.find((p) => p.provider === "several")?.accounts ?? [];
  const held = async () => h.note("held", await h.ctl({ do: "held", email: a.email, provider: "several" }));
  const connect = async (account, body, who = [a, s]) => { const g = await begun(h, who[1], "several", account, { body }); if (g.url) await back(h, who[0], `back as ${account}`, g.url, g.cookie); await held(); };
  await s("a disconnect with none", "DELETE", "/api/connections/several"); await s("one of none", "DELETE", "/api/connections/several?account=data_installation_9");
  await connect("acct-a", { access: "write" }); let ids = (await list("one of several")).map((x) => x.id);
  await connect("acct-b", { access: "write" }); await list("begun with no add");
  await connect("acct-b", { access: "write", add: true }); ids = (await list("two")).map((x) => x.id); h.note("ids", ids.length);
  await connect("acct-b", { access: "write", add: true }); await list("the same added again");
  await connect("acct-c", { access: "write", account: ids[1] }); await list("reconnected as another");
  await connect("acct-b", { access: "write", account: ids[1] }); await list("reconnected as itself");
  await connect("acct-c", { access: "write", add: true }); ids = (await list("three")).map((x) => x.id);
  await connect("acct-d", { access: "write", add: true }); await list("a fourth refused");
  const at = (id) => `/api/connections/several/accounts/${id}`;
  for (const body of [{ nickname: "Work" }, { nickname: "" }, { nickname: null }, { nickname: "x".repeat(200) }, { nickname: 5 }, { nickname: "a\nb" }, {}, { default: true }, { default: false }, { nickname: " Home\u00a0", default: true }, { more: 1 }, "not json", undefined]) { await s(`account set ${JSON.stringify(body)?.slice(0, 60)}`, "PUT", at(ids[1]), body); }
  await list("named"); await s("another's account", "PUT", at("data_installation_9"), { nickname: "x" }); await s("no account's id", "PUT", at("a%20b"), { nickname: "x" }); await s("at one", "PUT", "/api/connections/one/accounts/x", { nickname: "x" }); await t("bob at ann's", "PUT", at(ids[1]), { nickname: "x" });
  await s("disconnect, not said which", "DELETE", "/api/connections/several"); await s("bob's of ann's", "DELETE", "/api/connections/several?account=nothing"); await t("bob disconnects ann's", "DELETE", `/api/connections/several?account=${ids[0]}`);
  await h.ctl({ do: "fail_delete" }); await s("disconnect one, its delete failing", "DELETE", `/api/connections/several?account=${ids[1]}`); await held(); await list("one going"); await connect("acct-b", { access: "write", add: true }); await s("asked again", "DELETE", `/api/connections/several?account=${ids[1]}`); await held(); await list("gone"); await s("asked a third time", "DELETE", `/api/connections/several?account=${ids[1]}`);
  await h.ctl({ do: "limit", n: 2 }); await connect("acct-e", { access: "write", add: true }); await h.ctl({ do: "limit", n: null }); await list("limited at Pipes");
  await h.ctl({ do: "add", email: a.email, provider: "several", identifier: "out@of.band", label: "Out" }); await list("one added elsewhere");
  // a code its provider does not know, on a sign-in just begun
  { const g = await begun(h, s, "several", "acct-a", { body: { access: "write", account: ids[0] } }); if (g.url) await back(h, a, "a spoiled code", g.url.replace("code=", "code=x"), g.cookie); await held(); }
  // own keys
  const key = (p) => `/api/connections/${p}/key`;
  for (const body of [{ key: "a-key" }, { key: "" }, { key: " spaced " }, { key: "a key" }, { key: "x".repeat(9000) }, { key: 5 }, { key: "é" }, {}, "not json", undefined]) await s(`own key ${JSON.stringify(body)?.slice(0, 40)}`, "PUT", key("mail"), body);
  await list("a key kept"); await h.tell("own key by key", "PUT", key("mail"), { key: a, body: { key: "by-the-cli" } }); for (const p of ["search", "one", "nothing"]) await s(`own key of ${p}`, "PUT", key(p), { key: "x" });
  await t("bob removes his", "DELETE", key("mail")); await s("removed", "DELETE", key("mail")); await s("removed again", "DELETE", key("mail")); await s("own disconnected", "DELETE", "/api/connections/mail");
  const own = await begun(h, s, "openrouter", "acct-a", { body: {} }); h.note("own begun", [own.r.status, Object.keys(own.r.json ?? {}), own.url && new URL(own.url).pathname]);
  if (own.url) { await back(h, a, "own back, no cookie", own.url); await back(h, b, "own back as bob", own.url, own.cookie); await back(h, a, "own back", own.url, own.cookie); await back(h, a, "own back again", own.url, own.cookie); await list("signed in for a key"); await s("own removed", "DELETE", key("openrouter")); }
  await h.rows("the vault", a.id, "VAULT");
  named(h);
};
