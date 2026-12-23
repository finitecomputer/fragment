// An app's own tables, read page by page and exported whole, on both.
import { Town, T } from "./people.mjs";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const t = await Town.made(rust, blood, { ...JSON.parse(process.env.VARS ?? "{}") });
t.objects = () => null;
const APP = `import { DurableObject } from "cloudflare:workers"; export class App extends DurableObject { constructor(ctx, env) { super(ctx, env); this.sql = ctx.storage.sql; this.fill(); }
  fill() { const x = (q, ...b) => this.sql.exec(q, ...b);
    if (!x("SELECT 1 FROM sqlite_master WHERE name = 'kinds'").toArray().length) {
      x('CREATE TABLE IF NOT EXISTS kinds (i INTEGER, r REAL, t TEXT, b BLOB, n)');
      x('INSERT INTO kinds VALUES (?,?,?,?,?)', 1, 1.5, 'é "q" \\n', new Uint8Array([0,1,255]).buffer, null);
      x('INSERT INTO kinds VALUES (9007199254740993, 1e300, ?, NULL, -0.0)', '');
      x('CREATE TABLE IF NOT EXISTS "odd ""name""" (zeta, alpha)'); x('INSERT INTO "odd ""name""" VALUES (1, 2)');
      x('CREATE TABLE IF NOT EXISTS empty (a)'); x('CREATE INDEX IF NOT EXISTS ix ON kinds (i)'); x('CREATE VIEW IF NOT EXISTS vw AS SELECT i FROM kinds');
      x('CREATE TABLE IF NOT EXISTS many (n INTEGER PRIMARY KEY, s TEXT)'); x("WITH RECURSIVE c(n) AS (SELECT 1 UNION ALL SELECT n+1 FROM c WHERE n < 2345) INSERT INTO many SELECT n, 'row ' || n FROM c");
      x('CREATE TABLE IF NOT EXISTS wide (s TEXT)'); for (let i = 0; i < 9; i++) x('INSERT INTO wide VALUES (?)', String(i).repeat(900000));
    } }
  async fetch() { return new Response('none', { status: 404 }); } }`;
try {
  for (const [n, k] of [["ann", "01"], ["bob", "02"], ["cat", "04"]]) await t.person(n, k.repeat(32));
  const page = await t.create("ann", "page", { template: "blank", title: "Tables" }), bare = await t.create("ann", "bare", { template: "blank" }), todo = await t.create("ann", "todo", { template: "todo" });
  await t.at(T + 60_000);
  await t.api("write", "ann", "POST", `/api/f/${page.name}/files`, { files: [{ path: "fragment.json", text: JSON.stringify({ meta: { title: "T" } }) }, { path: "site/index.html", text: "<p>x</p>" }, { path: "app.mjs", text: APP }], key: "w" }, { quiet: 600 });
  await t.api("deploy", "ann", "POST", `/api/f/${page.name}/deploy`, {}, { quiet: 1200 });
  await t.api("invite bob", "ann", "POST", `/api/f/${page.name}/invites`, { email: "bob@x.test", role: "editor" }, { quiet: 250 }); await t.api("bob accepts", "bob", "POST", `/api/invites/${page.name}/accept`, undefined, { quiet: 250 });
  await t.go("fill", "GET", `https://${page.name}.fragment.test/api/fill`, { as: "ann", quiet: 900 });
  const db = (what, as, q, name = page.name, method = "GET") => t.api(`database, ${what}`, as, method, `/api/f/${name}/database${q}`, method === "GET" ? undefined : {}, { quiet: 60 });
  await db("its tables", "ann", ""); await db("by an editor", "bob", ""); await db("by a stranger", "cat", ""); await db("no app", "ann", "", bare.name); await db("the todo's", "ann", "", todo.name); await db("posted", "ann", "", page.name, "POST");
  for (const n of ["kinds", 'odd "name"', "empty", "many", "wide", "vw", "ix", "none", "", "sqlite_master", "KINDS", "kinds; DROP TABLE kinds"]) await db(`table ${n}`, "ann", `?table=${encodeURIComponent(n)}`);
  for (const o of ["0", "+5", "1", "1000", "2000", "2344", "2345", "2346", "-1", "x", "", "1.5", "4294967295", "4294967296", "9007199254740993", "9223372036854775807", "9223372036854775808", "18446744073709551615", "18446744073709551616"]) await db(`from ${o}`, "ann", `?table=many&offset=${encodeURIComponent(o)}`);
  for (const o of [3, 4, 8, 9]) await db(`wide from ${o}`, "ann", `?table=wide&offset=${o}`);
  await db("offset alone", "ann", "?offset=x"); await db("by an editor, a table", "bob", "?table=kinds");
  // the whole of it, exported
  const begun = JSON.parse((await t.api("export", "ann", "POST", "/api/export", undefined, { quiet: 250 })).body), id = begun.export?.id ?? begun.id;
  for (let i = 0; i < 40; i++) { await t.at(t.now + 11_000); await t.rang(`export ${i}`, "PRINCIPAL", t.who.ann.id); const s = JSON.parse((await t.api(`export, status ${i}`, "ann", "GET", "/api/export")).body); if ((s.export ?? s).state !== "building") { console.log(i, JSON.stringify(s).slice(0, 300)); break; } }
  await t.r2("export", "BLOBS");
  await t.signed("export, downloaded", "ann", "GET", `/api/export/${id}/download`, undefined, { bytes: true });
} finally { await t.done(); }
