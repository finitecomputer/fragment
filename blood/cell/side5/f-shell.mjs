// The shell's pages and files, as browsers and curls ask them.
import { Front, workos, answered, PLATFORM, vars } from "./front-side.mjs";
import { readdirSync, statSync } from "node:fs";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const T = 2_000_000_000_000;
const extra = JSON.parse(process.env.VARS ?? "{}");
const both = new Front(rust, blood, { ...vars, ...extra });
const plain = (extra.FRAGMENT_PLATFORM_URL ?? PLATFORM);
both.script((c) => null, (c) => (c.to === "http://workos.test" ? workos(c, T) : null));
const walk = (d, p = "") => readdirSync(d).flatMap((f) => (statSync(path.join(d, f)).isDirectory() ? walk(path.join(d, f), `${p}${f}/`) : [`${p}${f}`]));
try {
  await both.start();
  await both.clock(T);
  await both.signin("ann", "ann@x.test");
  const U = (p) => plain + p;
  const pages = ["/", "/settings", "/apps", "/brains", "/history", "/schedules", "/skills", "/welcome", "/move", "/auth/paired", `/vault/ask/${"ab".repeat(16)}`, "/vault/ask/nope", "/about", "/privacy", "/terms", "/llms.txt", "/llms-full.txt", "/healthz", "/healthz/objects", "/cli", "/cli/install.sh", "/cli/nope", "/nothing", "/sw.js", "/manifest.webmanifest", "/favicon.ico", "/robots.txt", "/apple-touch-icon.png"];
  const found = new Set();
  for (const p of pages) {
    for (const [how, o] of [["signed out", { page: true }], ["signed in", { page: true, as: "ann" }], ["framed", { headers: { accept: "text/html", "sec-fetch-dest": "iframe", "sec-fetch-mode": "navigate", "sec-fetch-site": "cross-site" }, as: "ann" }], ["curl", { headers: { accept: "*/*" } }]]) {
      const r = await both.go(`${p}, ${how}`, "GET", U(p), { ...o, quiet: 0 });
      if (process.env.LIST) console.log(p, how, r.status, r.headers.map(([k]) => k).join(","));
      for (const m of r.body.matchAll(/["'(](\/__shell\/[^"')\s]+)["')]/g)) found.add(m[1]);
      const tag = r.head("etag");
      if (tag) await both.go(`${p}, ${how}, held`, "GET", U(p), { ...o, headers: { ...(o.headers ?? {}), "if-none-match": tag }, quiet: 0 });
    }
    await both.go(`${p}, HEAD`, "HEAD", U(p), { quiet: 0 });
    await both.go(`${p}, POST`, "POST", U(p), { quiet: 0, body: "x" });
  }
  console.log(`${both.steps} compared, ${both.off} differ; ${found.size} files linked`);
  for (const f of walk(path.join(process.env.REPO, "cell/shell"))) found.add(`/__shell/${f}`);
  const css = new Set();
  let ok = 0;
  const again = async (list) => {
    for (const f of list) {
      const r = await both.go(`${f}`, "GET", U(f), { quiet: 0, bytes: true });
      if (r.status === 200) ok++;
      if (/\.(css|js|html|mjs)/.test(f)) for (const m of Buffer.from(r.body, "base64").toString("utf8").matchAll(/["'(](\/__shell\/[^"')\s$`]+)["')]/g)) if (!found.has(m[1])) css.add(m[1]);
      const tag = r.head("etag");
      if (tag) {
        for (const t of [tag, `W/${tag}`, `"x", ${tag}`, "*", '"other"']) await both.go(`${f}, if-none-match ${t}`, "GET", U(f), { quiet: 0, headers: { "if-none-match": t }, bytes: true });
        const bare = f.split("?")[0];
        await both.go(`${f}, another version`, "GET", U(`${bare}?v=0123456789abcdef`), { quiet: 0, bytes: true });
        await both.go(`${f}, no version`, "GET", U(bare), { quiet: 0, bytes: true });
      }
      await both.go(`${f}, HEAD`, "HEAD", U(f), { quiet: 0 });
      await both.go(`${f}, a range`, "GET", U(f), { quiet: 0, headers: { range: "bytes=0-9" }, bytes: true });
    }
  };
  if (process.env.PAGES) found.clear();
  await again([...found]);
  await again([...css]);
  await again(["/__shell/", "/__shell/../index.html", "/__shell/%2e%2e/x", "/__shell/index.html", "/__shell/nope.js"]);
  console.log(`${ok} files answered 200 of ${found.size + css.size}`);
  // hosts and forms of the platform's own
  for (const u of ["https://www.fragment.test/", "https://www.fragment.test/x?y=1", "http://fragment.test/", "https://nope--a1b2.fragment.test/", "https://nope--a1b2.fragment.test/__fragment.css", "https://nope.fragment.test/", "https://other.test/", "https://a.b.fragment.test/x", `${plain}/f/site--k3f9`, `${plain}/f/site--k3f9/a/b?c=d`, `${plain}/f/not%20one`, `${plain}/%ff`, `${plain}//`, `${plain}/?theme=dark`]) {
    for (const o of [{ page: true }, {}, { headers: { "x-forwarded-proto": "https" } }]) await both.go(`${u} ${JSON.stringify(o)}`, "GET", u, { ...o, quiet: 0 });
  }
  for (const s of ["one", "two", "x y"]) await both.go(`a test release ${s}`, "GET", U("/"), { page: true, headers: { cookie: `fragment_test_release=${s}` }, quiet: 0 });
} finally { console.log("resets", both.sides.map((s) => s.resets ?? 0)); await both.stop(); console.log(`${both.steps} compared, ${both.off} differ`); }
