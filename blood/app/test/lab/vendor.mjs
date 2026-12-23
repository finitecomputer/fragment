// A connector's vendors for a proof: `fragments/vendors` run as a program
// (the fakes the platform's own lanes use, crates/fakes in Blood), and a
// job's `fetch` steps taken to them as the platform's egress takes them.
import { spawn } from "node:child_process";
import { createHash } from "node:crypto";
import { once } from "node:events";

/** The program at VENDORS, started: its URLs, and `ask` for its control server. */
export async function vendors(program = process.env.VENDORS) {
  if (!program) throw new Error("VENDORS names the program built of fragments/vendors");
  const child = spawn(program, { stdio: ["ignore", "pipe", "inherit"] });
  process.on("exit", () => child.kill());
  const [line] = await once(child.stdout, "data");
  const urls = JSON.parse(String(line));
  const ask = async (path, body) => (await fetch(`${urls.control}${path}`, body ? { method: "POST", body: JSON.stringify(body) } : {})).json();
  return { ...urls, ask };
}

/**
 * How a job's steps are answered: `fetch` over HTTP, its secrets filled in
 * (`{NAME: value}`), and the rest as the platform's own answers look.
 * `published` keeps the records. A form's file is one of `blobs` (its
 * SHA-256 to its bytes, or any bytes), and an answer kept is put there.
 */
export function steps(secrets, { published = [], meddle = null, blobs = new Map() } = {}) {
  const filled = (s) => s.replace(/\{\{(\w+)\}\}/g, (_, name) => secrets[name] ?? "");
  return async (kind, args) => {
    const odd = await meddle?.(kind, args);
    if (odd) return odd;
    if (kind === "publish") {
      published.push(args);
      return { value: { seq: published.length } };
    }
    if (kind !== "fetch") return { value: null };
    const headers = Object.fromEntries(Object.entries(args.headers).map(([k, v]) => [k, filled(v)]));
    const r = await fetch(filled(args.url), { method: args.method, headers, body: args.form ? formed(args, blobs) : args.body });
    if (args.keep && r.ok) {
      const bytes = Buffer.from(await r.arrayBuffer());
      const sha256 = createHash("sha256").update(bytes).digest("hex");
      blobs.set(sha256, bytes);
      return { value: { status: r.status, headers: Object.fromEntries(r.headers), body: "", blob: { sha256, size: bytes.length, type: args.type ?? null } } };
    }
    return { value: { status: r.status, headers: Object.fromEntries(r.headers), body: await r.text() } };
  };
}

/** An upload, as the platform writes one: its fields, then its file. */
function formed({ form, blob }, blobs) {
  const out = new FormData();
  for (const [k, v] of Object.entries(form.fields)) out.append(k, v);
  out.append(form.file.field, new Blob([blobs.get(blob) ?? "bytes"], { type: form.file.type }), form.file.name);
  return out;
}
