// every template made, read, written and deployed, each step once the work behind the last one is done
import { on } from "./lib.mjs";
export default async (h) => {
  const a = await h.person("ann@e2e.test");
  const still = async (f) => { let last = "", n = 0; for (let i = 0; i < 60 && n < 6; i++) { const now = JSON.stringify(await h.sql(f.n, "SELECT (SELECT COUNT(*) FROM records) AS r, (SELECT COUNT(*) FROM runs WHERE status NOT IN ('succeeded','held','failed')) AS open, (SELECT COUNT(*) FROM steps) AS s")); n = now === last && now.includes('"open":0') ? n + 1 : 0; last = now; await new Promise((r) => setTimeout(r, 400)); } };
  for (const t of ["blank", "agent", "board", "brain", "calories", "chat", "doc", "inbox", "notes", "sessions", "simplex", "skills", "slack", "slides", "telegram", "todo", "none"]) {
    const n = `t-${t}--ab2c`, r = await h.tell(`make ${t}`, "POST", "/api/fragments", { key: a, body: { name: n, template: t, title: `My ${t}` } }); if (r.status !== 200) continue;
    const f = on(h, n); await still(f); await f.api("files", "GET", "files", { key: a }); await f.api("manifest", "GET", "manifest", { key: a }); await f.api("status", "GET", "status", { key: a }); await f.site("home", "GET", "", { key: a }); await f.api("channels", "GET", "channels", { key: a });
    await f.api("write", "POST", "files", { key: a, body: { message: "mine", files: [{ path: "mine.md", text: "x" }] } }); await still(f); await f.api("files after", "GET", "files", { key: a }); await f.api("deploy", "POST", "deploy", { key: a }); await still(f); await f.api("events", "GET", "events", { key: a }); await f.quiet(); await h.rows(t, n);
  }
};
