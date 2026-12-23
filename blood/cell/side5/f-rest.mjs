// The levers, the Vault, an export and a wipe through the router, on both.
import { Town, shell, T, PLATFORM, answered } from "./people.mjs";
import { Key } from "./nostr.mjs";
import { createHash } from "node:crypto";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const sha = (b) => createHash("sha256").update(b).digest("hex");
const op = new Key("08".repeat(32));
const only = (process.env.ONLY ?? "levers,vault,export,wipe").split(",");
const t = await Town.made(rust, blood, { FRAGMENT_OPERATORS: op.npub, ...JSON.parse(process.env.VARS ?? "{}") });
t.who.op = { key: op };
const SECRET = "tok-SECRET-77aa";
let computer = () => null, vendor = () => null;
t.objects = (c, side) => (c.to.startsWith("COMPUTER") ? computer(c, side) : null);
t.vendors = (c, side) => vendor(c, side);
const H = { "x-fragment-test-secret": "side-test-secret-0123456789abcdef0123456789" };
const lever = (name, body, what = "", o = {}) => t.go(`lever ${name} ${what || (typeof body === "string" ? body : JSON.stringify(body)).slice(0, 90)}`, "POST", `/api/test/${name}`, { headers: H, body: typeof body === "string" ? body : JSON.stringify(body), quiet: 90, ...o });
const kept = async (what, who = ["ann", "bob"]) => { for (const n of who) for (const b of ["VAULT", "PRINCIPAL", "LEDGER"]) await t.held(`${what}: ${n}`, b, t.who[n].id); };
try {
  for (const [n, k] of [["ann", "01"], ["bob", "02"], ["cat", "04"]]) await t.person(n, k.repeat(32));
  const ada = await t.create("ann", "ada", { template: "agent", title: "Ada" });
  const adaId = ada.npub;
  t.who.ada = { id: adaId, key: new Key("03".repeat(32)), name: "ada" };
  await t.sql("REGISTRY", "registry", `INSERT OR IGNORE INTO identities (id, kind, owner, created_at) VALUES ('${adaId}', 'agent', '${t.who.ann.id}', ${T})`);
  await t.sql("REGISTRY", "registry", `INSERT INTO keys (key, identity, added_at, added_by) VALUES ('${t.who.ada.key.pub}', '${adaId}', ${T}, '${t.who.ada.key.pub}')`);
  await t.agent("bot", "bob", "05".repeat(32));
  await t.sql("REGISTRY", "registry", `INSERT INTO agent_fragments (identity, fragment) VALUES ('${adaId}', '${ada.name}')`);
  const site = await t.create("ann", "site", { template: "blank" }), bobs = await t.create("bob", "bobs", { template: "todo" });
  await t.at(T + 60_000);
  if (only.includes("levers")) {
    for (const [name, bodies] of Object.entries({
      signin: ["{", {}, { email: "x@y.z" }, { email: "one@e2e.fragment.test" }, { email: "zed@e2e.finite.test", paidCalls: 3 }, { email: "zed@example.com", paidCalls: 1e9 }, { email: "e", extra: 1 }],
      people: ["{", {}, { op: "list" }, { after: null }, { after: "" , limit: 2 }],
      ledger: ["{", {}, { op: "clock" }, { identity: "x", op: "totals" }, { identity: t.who.ann.id, op: "nope" }, { identity: t.who.ann.id, op: "clock" }, { identity: t.who.ann.id, op: "totals" }, { identity: t.who.ann.id, op: "schema" }, { identity: t.who.ann.id, op: "paid-calls", max: 3 }, { identity: t.who.ann.id, op: "entries", prefix: "" }, { identity: t.who.ann.id, op: "book" }, { identity: t.who.ann.id, op: "sweep" }, { identity: t.who.ann.id, op: "gate-heard" }, { identity: t.who.ann.id, op: "forget-gate" }, { identity: t.who.ann.id, op: "writes" }, { identity: "org:abc", op: "totals" }, { identity: t.who.ann.id, op: "clock", offsetMs: 1000 }],
      vault: ["{", {}, { person: "x", op: "bind" }, { person: t.who.ann.id, op: "bind" }, { person: t.who.ann.id, op: "as-before-lives" }, { person: t.who.ann.id, op: "x\"y" }, { person: t.who.ann.id, op: "bind", more: 1 }],
      list: ["{", {}, { identity: "x", op: "rows" }, { identity: t.who.ann.id, op: "ROWS" }, { identity: t.who.ann.id, op: "" }, { identity: t.who.ann.id, op: "nope" }, { identity: t.who.ann.id, op: "before-searched" }, { identity: t.who.ann.id, op: "schema" }, { identity: t.who.ann.id, op: "x", y: 1 }],
      export: ["{", {}, { identity: "x", op: "pace" }, { identity: t.who.ann.id, op: "nope" }, { identity: t.who.ann.id, op: "piece", steps: 3 }, { identity: t.who.ann.id, op: "piece", steps: 1024 }, { identity: t.who.ann.id, op: "piece" }, { identity: t.who.ann.id, op: "cap", steps: 5 }, { identity: t.who.ann.id, op: "cap" }, { identity: t.who.ann.id, op: "pace", steps: -1 }, { identity: t.who.ann.id, op: "pace", steps: 1, more: 1 }],
      keys: ["{", {}, { fragment: "x" }, { fragment: "nope--k3f9" }, { fragment: site.name }, { fragment: site.name, zeta: 1, op: "x", alpha: { z: 1, a: 2 } }],
      fragment: ["{", {}, { fragment: "x" }, { fragment: "nope--k3f9", op: "schema" }, { fragment: site.name }, { fragment: site.name, op: "nope" }, { fragment: site.name, op: "schema" }],
      computer: ["{", {}, { computer: "x", op: "y" }, { computer: "computer:" + "0".repeat(24), op: "y" }, { computer: "computer:" + "0".repeat(24), op: "exit" }, { computer: "computer:" + "0".repeat(24), op: "exit", generation: 4 }, { computer: "computer:" + "0".repeat(24), op: "legacy", times: 1, on: true, ms: 5, freeze: false, agent: "a", row: { z: 1, a: [2] }, provider: "p", key: "k", month: "m", total: 1, free: 2, data: 3, save: 4, path: "/p", head: "h", epoch: 5, step: "s", generation: 7 }, { computer: "computer:" + "0".repeat(24), op: "y", nope: 1 }],
      registry: ["{", {}, { op: "nope" }, { op: "e2e-is", identity: t.who.ann.id }, { op: "e2e-people" }, { op: "e2e-sign-in", email: "a@b.c", paidCalls: 1 }, { op: "schema" }],
      door: ["{", {}, { door: "x" }, { door: site.name, op: "state" }, { door: `${site.name}:0123456789abcdef`, op: "state", z: 1, a: 2 }],
      "blob-put": ["{", {}, { text: "hello", sha: "x" }, { text: "hello", sha: sha("hello") }, { text: "hello", sha: sha("other") }, { text: "", sha: sha("") }, { text: "hé", sha: sha("hé") }],
      mail: ["{", {}, { to: "a@b.c", subject: "s", text: "t" }, { to: "", subject: "s", text: "t" }, { to: "a@b.c", subject: "s\nx", text: "t", more: 1 }],
      nope: ["{}"],
      "": ["{}"],
    })) for (const b of bodies) { await t.go("quiet", "GET", "/api/version", { calls: false }); await lever(name, b); }
    await lever("ledger", Buffer.from([0x7b, 0xff]).toString("latin1"), "not utf-8"); await lever("signin/more", {}); await lever("ledger", `{"op":"totals"}${" ".repeat(9_000_000)}`, "too large");
    for (const m of ["GET", "PUT", "DELETE", "HEAD"]) await t.go(`lever by ${m}`, m, "/api/test/people", { headers: H, body: m === "GET" || m === "HEAD" ? undefined : "{}" });
    for (const [w, h] of [["none", {}], ["wrong", { "x-fragment-test-secret": "side-test-secret-0123456789abcdef012345678x" }], ["short", { "x-fragment-test-secret": "s" }], ["empty", { "x-fragment-test-secret": "" }]]) await t.go(`lever, the secret ${w}`, "POST", "/api/test/people", { headers: h, body: "{}" });
    await t.go("lever at a fragment's host", "POST", `https://${site.name}.fragment.test/api/test/people`, { headers: H, body: "{}" });
    // the release a cookie names
    for (const c of ["two", "", "a b", "x".repeat(200), "one%20"]) for (const p of ["/api/version", "/", "/health"]) await t.go(`release cookie ${c.slice(0, 10)} at ${p}`, "GET", p, { headers: { cookie: `fragment_e2e_release=${c}` }, page: p === "/" });
    await t.go("release cookie at a fragment", "GET", `https://${site.name}.fragment.test/`, { headers: { cookie: "fragment_e2e_release=two" }, page: true });
    await kept("levers");
    await lever("ledger", { identity: t.who.ann.id, op: "clock", offsetMs: 0 }); await lever("export", { identity: t.who.ann.id, op: "piece" }); await lever("export", { identity: t.who.ann.id, op: "cap" }); await lever("ledger", { identity: t.who.ann.id, op: "paid-calls", max: null });
  }
  if (only.includes("vault") || only.includes("wipe")) {
    const v = (what, as, method, p = "", body, o = {}) => t.api(`vault, ${what}`, as, method, `/api/vault${p}`, body, { quiet: 120, ...o });
    await t.go("vault, signed out", "GET", "/api/vault", {}); await v("ann's, none", "ann", "GET"); await t.signed("vault, by key", "ann", "GET", "/api/vault"); await t.signed("vault, by ada", "ada", "GET", "/api/vault"); await t.signed("vault, ada for ann", "ada", "GET", `/api/vault?for=${t.who.ann.id}`);
    await t.go("vault, another origin's", "PUT", "/api/vault/x", { as: "ann", headers: { ...shell, origin: "https://evil.test", "sec-fetch-site": "cross-site" }, body: { value: SECRET } });
    await v("put", "ann", "PUT", "/github", { value: `ghp_${SECRET}`, hosts: ["api.github.com"], agents: [ada.name] });
    await v("put for an app", "ann", "PUT", "/weather", { value: SECRET, hosts: ["api.weather.test"], place: { query: "key" }, apps: [{ app: site.name, key: "WEATHER_KEY" }] });
    await v("put, no life", "ann", "PUT", "/parked", { value: SECRET, agents: ["gone--k3f9"] }); await v("put bob's", "bob", "PUT", "/mine", { value: SECRET, hosts: ["x.test"], agents: [ada.name] });
    for (const [w, p, b] of [["bad name", "/Up", { value: "x" }], ["a percent", "/a%2Fb", { value: "x" }], ["a space", "/a%20b", { value: "x" }], ["not JSON", "/x", `{"value":"${SECRET}"`], ["a field unknown", "/x", { value: SECRET, [SECRET]: 1 }], ["a value of a type", "/x", { value: [SECRET] }], ["no body", "/x", ""], ["a host", "/x", { value: "x", hosts: ["*"] }], ["twice", "/x", `{"value":"a","value":"b"}`], ["named asks", "/asks", { value: SECRET, hosts: ["a.test"], agents: [ada.name] }], ["for no app", "/x/apps/nope", { key: "K" }]]) await v(`put, ${w}`, "ann", "PUT", p, b);
    const list = JSON.parse((await v("ann's", "ann", "GET")).body); console.log(JSON.stringify(list).slice(0, 500));
    await v("lend", "ann", "PUT", `/github/apps/${site.name}`, { key: "GITHUB_TOKEN", held: list.secrets?.find((s) => s.name === "github")?.revision }); await v("lend, none", "ann", "PUT", `/none/apps/${site.name}`, { key: "GITHUB_TOKEN" }); await v("lend, bob's app", "ann", "PUT", `/github/apps/${bobs.name}`, { key: "G" }); await v("lend, bad key", "ann", "PUT", `/github/apps/${site.name}`, { key: "a-b" }); await v("lend, off", "ann", "PUT", `/github/apps/${site.name}`, { key: null });
    await v("DELETE, held as another", "ann", "DELETE", "/asks?held=zz"); await v("DELETE", "ann", "DELETE", "/asks"); await v("DELETE again", "ann", "DELETE", "/asks"); await v("POST", "ann", "POST", "/github", {}); await v("more", "ann", "GET", "/github"); await v("PATCH", "ann", "PATCH", "/github", {});
    const ask = (what, who, method, p = "", body) => t.signed(`ask, ${what}`, who, method, `/api/vault/asks${p}`, body, { quiet: 150 });
    const made = JSON.parse((await ask("ada's", "ada", "POST", "", { name: "stripe", why: "to read <b>invoices</b>", hosts: ["api.stripe.com"] })).body); console.log(JSON.stringify(made));
    const two = JSON.parse((await ask("ada's second", "ada", "POST", "", { name: "github", why: "it was refused", replace: true })).body);
    await ask("bad", "ada", "POST", "", { name: "Stripe", why: "x" }); await ask("not JSON", "ada", "POST", "", "{"); await ask("by ann", "ann", "POST", "", { name: "x", why: "y" }); await ask("by bot, no fragment", "bot", "POST", "", { name: "x", why: "y" });
    await ask("read", "ada", "GET", `/${made.id}`); await ask("read by bot", "bot", "GET", `/${made.id}`); await ask("read, bad id", "ada", "GET", "/xyz"); await ask("read, none", "ada", "GET", `/${"0".repeat(32)}`); await ask("answered by ada", "ada", "POST", `/${made.id}`, { value: "x", held: "none" });
    await t.api("notices, ann's", "ann", "GET", "/api/notices"); await t.api("notices, linked", "ann", "GET", "/api/notices", undefined, { headers: { "x-fragment-shell": "0" } }); await t.go("its page", "GET", `/vault/ask/${made.id}`, { as: "ann", page: true }); await t.go("its page, bad", "GET", `/vault/ask/xyz`, { as: "ann", page: true });
    await v("asks, GET", "ann", "GET", "/asks"); await v("answer, bob", "bob", "POST", `/asks/${made.id}`, { value: SECRET, held: "none" }); await v("answer, wrong", "ann", "POST", `/asks/${made.id}`, { value: SECRET, held: "x" }); await v("answer, not JSON", "ann", "POST", `/asks/${made.id}`, `{"value":"${SECRET}`); await v("answer", "ann", "POST", `/asks/${made.id}`, { value: SECRET, held: "none" }); await v("answer again", "ann", "POST", `/asks/${made.id}`, { value: SECRET, held: "none" });
    await v("decline", "ann", "POST", `/asks/${two.id}/decline`, {}); await v("decline again", "ann", "POST", `/asks/${two.id}/decline`); await v("no verb", "ann", "POST", `/asks/${two.id}/maybe`, {}); await v("decline, bad id", "ann", "POST", `/asks/x/decline`, {});
    await ask("read, answered", "ada", "GET", `/${made.id}`); await ask("read, declined", "ada", "GET", `/${two.id}`); await v("ann's, after", "ann", "GET");
    await lever("vault", { person: t.who.ann.id, op: "as-before-lives" }); await lever("vault", { person: t.who.ann.id, op: "bind" });
    await kept("vault");
  }
  if (only.includes("export") || only.includes("wipe")) {
    const e = (what, as, method, p = "", body, o) => t.api(`export, ${what}`, as, method, `/api/export${p}`, body, { quiet: 250, ...o });
    computer = (c) => (c.path === "/computer/export-view" ? null : null);
    await t.go("export, signed out", "POST", "/api/export", {}); await e("none", "ann", "GET"); await e("with a body", "ann", "POST", "", { x: 1 }); await t.signed("export, by ada", "ada", "POST", "/api/export", undefined); await t.signed("export, ada for ann", "ada", "POST", `/api/export?for=${t.who.ann.id}`, undefined); await e("PUT", "ann", "PUT", "", {}); await e("more", "ann", "GET", "/x/y");
    const begun = JSON.parse((await e("begin", "ann", "POST", "", undefined)).body); console.log(JSON.stringify(begun));
    const id = begun.export?.id ?? begun.id;
    await e("begin again", "ann", "POST"); await t.signed("export, by her key", "ann", "GET", "/api/export");
    await e("download, building", "ann", "GET", `/${id}/download`);
    for (let i = 0; i < 40; i++) { await t.at(t.now + 11_000); await t.rang(`export ${i}`, "PRINCIPAL", t.who.ann.id); const s = JSON.parse((await e(`status ${i}`, "ann", "GET")).body); if ((s.export ?? s).state !== "building") { console.log(i, JSON.stringify(s).slice(0, 300)); break; } }
    await t.r2("export", "BLOBS");
    for (const [w, h, as] of [["whole", {}, "ann"], ["range", { range: "bytes=0-99" }, "ann"], ["a tail", { range: "bytes=-20" }, "ann"], ["past", { range: "bytes=99999999999-" }, "ann"], ["bob's", {}, "bob"]]) await e(`download, ${w}`, as, "GET", `/${id}/download`, undefined, { headers: h, bytes: true });
    await e("download, HEAD", "ann", "HEAD", `/${id}/download`); await t.signed("export, download by key", "ann", "GET", `/api/export/${id}/download`, undefined, { bytes: true }); await t.signed("export, download by ada", "ada", "GET", `/api/export/${id}/download`);
    await t.go("download, a link followed", "GET", `/api/export/${id}/download`, { as: "ann", page: true, headers: { "sec-fetch-site": "same-origin" }, bytes: true }); await t.go("download, another site's", "GET", `/api/export/${id}/download`, { as: "ann", page: true, headers: { "sec-fetch-site": "cross-site" } }); await t.go("download, typed", "GET", `/api/export/${id}/download`, { as: "ann", page: true, headers: { "sec-fetch-site": "none" } });
    await e("download, bad id", "ann", "GET", `/zz/download`); await e("download, none", "ann", "GET", `/${"0".repeat(16)}/download`); await e("download, POST", "ann", "POST", `/${id}/download`);
    await e("begin another", "ann", "POST");
    await kept("export", ["ann"]);
  }
  if (only.includes("wipe")) {
    await t.signed("bob invites ann", "bob", "POST", `/api/f/${bobs.name}/invites`, { email: "ann@x.test", role: "editor" }, { quiet: 250 }); await t.api("ann accepts", "ann", "POST", `/api/invites/${bobs.name}/accept`, {}, { quiet: 250 });
    await t.signed("ann puts ada in bobs", "ann", "PUT", `/api/f/${bobs.name}/members/${adaId}`, { role: "viewer" }, { quiet: 200 });
    const w = (what, who, method, person, body, o) => t.signed(`wipe, ${what}`, who, method, `/api/people/${person}/wipe`, body, { quiet: 250, ...o });
    const settle = { rust: 2, blood: 2 }; let down = null;
    computer = (c, side) => {
      if (down?.(c)) return answered({ error: "host_failed", message: "the computer is down" }, 500);
      if (c.path === "/computer/wipe-view") return answered({ wiped: false, made: true, phase: "running", saves: 2, backups: 1, more: false, snapshot: null, disk: 3, diskMore: false });
      if (c.path === "/computer/wipe") { settle[side] -= 1; return answered({ destroyed: true, records: 2, objects: settle[side] > 0 ? 5 : 0, more: settle[side] > 0, settleMs: 0 }); }
      return null;
    };
    const ann = t.who.ann.id;
    await t.go("wipe, unsigned", "GET", `/api/people/${ann}/wipe`, {}); await t.api("wipe, by session", "ann", "GET", `/api/people/${ann}/wipe`); await w("by ann", "ann", "GET", ann); await w("by ann for", "op", "GET", `${ann}`, undefined, { headers: { "x-fragment-mandate": "x" } });
    await t.signed("wipe, for", "op", "GET", `/api/people/${ann}/wipe?for=${ann}`); await w("no one", "op", "GET", "npub1x"); await w("no one by email", "op", "GET", "zz@x.test"); await w("an agent", "op", "GET", adaId);
    await w("look", "op", "GET", ann); await w("look by email", "op", "GET", "ann@x.test"); await w("DELETE", "op", "DELETE", ann); await w("PUT", "op", "PUT", ann, "{}");
    for (const [n, b] of [["no body", ""], ["none", {}], ["not JSON", "{"], ["the email", { confirm: "ann@x.test" }], ["another's", { confirm: t.who.bob.id }], ["more", { confirm: ann, force: true }], ["steps of a type", { confirm: ann, steps: "1" }], ["no steps", { confirm: ann, steps: 0 }]]) await w(`confirm, ${n}`, "op", "POST", ann, b);
    await t.held("before", "REGISTRY", "registry");
    down = (c) => c.path === "/computer/wipe"; await w("its computer down", "op", "POST", ann, { confirm: ann, steps: 1 }); down = null;
    await t.api("ann, locked", "ann", "GET", "/api/identities/me"); await t.go("ann, locked, a page", "GET", "/", { as: "ann", page: true }); await t.signed("ann's key, locked", "ann", "GET", "/api/identities/me");
    for (let i = 0; i < 14; i++) {
      if (i % 3 === 2) { await t.restart(); await t.clock(t.now); }
      await t.at(t.now + 60_000);
      const said = JSON.parse((await w(`step ${i}`, "op", "POST", ann, { confirm: ann, steps: 1 })).body);
      console.log(i, JSON.stringify(said.ran ?? said).slice(0, 330));
      for (const n of [site.name, ada.name]) await t.rang(`wipe ${i}: ${n}`, "FRAGMENT", n).catch((e) => console.log("rang", n, String(e).slice(0, 90)));
      await kept(`wipe ${i}`, ["ann"]);
      if (said.done === true || said.state === "wiped") break;
    }
    await w("look, after", "op", "GET", ann); await w("look by email, after", "op", "GET", "ann@x.test"); await w("again", "op", "POST", ann, { confirm: ann }); await w("again, one", "op", "POST", ann, { confirm: ann, steps: 1 });
    for (const [b, n] of [["REGISTRY", "registry"], ["FRAGMENT", site.name], ["FRAGMENT", ada.name], ["FRAGMENT", bobs.name], ["PRINCIPAL", adaId], ["PRINCIPAL", t.who.bob.id], ["VAULT", t.who.bob.id]]) await t.held("wiped", b, n);
    await t.r2("wiped", "BLOBS"); await t.go("ann signs in again?", "GET", "/api/identities/me", { as: "ann", headers: shell });
    await w("cat, whole", "op", "POST", t.who.cat.id, { confirm: t.who.cat.id }); await w("cat, after", "op", "GET", t.who.cat.id);
  }
} finally { console.log("a secret seen in", t.leaks ?? "no answer or log"); await t.done(); }
