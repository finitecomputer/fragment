import { readFileSync } from "node:fs";
for (const f of process.argv.slice(2)) for (const p of readFileSync(f, "utf8").split("\n\n")) { let j; try { j = JSON.parse(p); } catch { console.log("?? " + p.slice(0, 100)); continue; }
  if (typeof j[1] === "string" && typeof j[2] === "number") console.log(j[2], j[0], "|", (j[4] ?? "").slice(0, 150)); else console.log("--", j[0], JSON.stringify(j[1]).slice(0, 130)); }
