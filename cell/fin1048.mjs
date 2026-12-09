// fin1048.mjs: FIN-1048's measurement on a branch preview (a draft PR's
// scratch, never merged). A computer on a disk, while the bucket's
// `fin1048/mode` names one of `fin1048/root.json`'s heads ("pack" or
// "nopack"), starts Cloudflare's managed image instead of its own, with a
// loader as its entrypoint. The loader (`fin1048/boot/loader.sh`, fetched
// here so it changes with no deploy) mounts the image's root, a read-only
// FPAC disk under `root.json`'s prefix, lays an overlay over it, pivots
// into it and execs the image's own entrypoint. "off" (or no mode) starts
// the image as ever.

export const MANAGED = "cloudflare/debian-trixie";
export const ROOT_HOST = "fpac-root.fragment.internal";

const RANGE = /^bytes=(\d{1,15})-(\d{1,15})$/;
const NAME = /^e\d{1,20}\/[a-z][a-z0-9.-]*$/;
const BOOT = /^[a-z0-9][a-z0-9.-]{0,63}$/;

// The managed image has node and no curl: node fetches the loader at the
// pin's address, naming the route's host, before /etc/hosts names it.
const FETCH_LOADER = `const http=require("http"),fs=require("fs");http.get({host:process.env.FRAGMENT_INTERNAL_PIN,port:80,path:"/boot/loader.sh",headers:{host:"${ROOT_HOST}"}},(r)=>{if(r.statusCode!==200){console.error("fin1048: the loader: "+r.statusCode);process.exit(1)}r.pipe(fs.createWriteStream("/run/fin1048/loader.sh")).on("finish",()=>process.exit(0))}).on("error",(e)=>{console.error("fin1048: "+e.message);process.exit(1)})`;
export const ENTRYPOINT = ["/bin/sh", "-c", `mkdir -p /run/fin1048 && date +%s%N > /run/fin1048/t0 && /usr/local/bin/node -e '${FETCH_LOADER}' && exec /bin/sh /run/fin1048/loader.sh`];

// The runtime disk a start on `disk` opens, or null (its own image).
export async function rootOf(bucket, disk) {
  if (!disk || !bucket) return null;
  const [mode, conf] = await Promise.all([bucket.get("fin1048/mode"), bucket.get("fin1048/root.json")]);
  if (!mode || !conf) return null;
  const m = (await mode.text()).trim();
  const c = await conf.json();
  const head = c.heads && c.heads[m];
  if (!head) return null;
  return { mode: m, prefix: c.prefix, volume: c.volume, head, epoch: Number(head.split(" ")[0]) + 1, name: "runtime" };
}

function text(status, body, headers = {}) {
  return new Response(body, { status, headers: { "content-type": "text/plain", ...headers } });
}

// Each runtime disk's objects' SHA-256 (`sums.json`, written beside them
// when they were uploaded), for a whole get's header; one read an isolate.
const sums = new Map();
async function sumOf(bucket, prefix, name) {
  if (!sums.has(prefix)) {
    const o = await bucket.get(`${prefix}sums.json`);
    sums.set(prefix, o ? await o.json() : {});
  }
  return sums.get(prefix)[name] || null;
}

// FPAC's contract, read-only: `/open` from the start's props, gets of the
// disk's objects, and the loader's files; every write refused.
export async function fin1048Route(request, bucket, root) {
  const url = new URL(request.url);
  if (request.method !== "GET") {
    await request.body?.cancel();
    return text(405, "a runtime disk is read-only\n");
  }
  if (url.pathname === "/open") {
    return text(200, "", { "x-fpac-disk": root.name, "x-fpac-epoch": String(root.epoch), "x-fpac-volume-bytes": String(root.volume), "x-fpac-head": root.head });
  }
  if (url.pathname.startsWith("/boot/")) {
    const name = url.pathname.slice(6);
    if (!BOOT.test(name)) return text(400, "no such file\n");
    const o = await bucket.get(`fin1048/boot/${name}`);
    if (!o) return text(404, "absent\n");
    return new Response(o.body, { headers: { "content-length": String(o.size) } });
  }
  const name = url.pathname.startsWith("/o/") ? url.pathname.slice(3) : null;
  if (name === null || name.length > 96 || !NAME.test(name)) return text(400, "a name outside the grammar\n");
  const key = `${root.prefix}${name}`;
  const range = request.headers.get("range");
  if (range === null) {
    const [o, sum] = await Promise.all([bucket.get(key), sumOf(bucket, root.prefix, name)]);
    if (o === null) return text(404, "absent\n");
    if (!sum) return text(409, "an object with no checksum, which is never served\n");
    return new Response(o.body, { status: 200, headers: { "content-length": String(o.size), "x-fpac-sha256": sum } });
  }
  const r = RANGE.exec(range);
  if (!r || Number(r[2]) < Number(r[1])) return text(400, "a range we do not serve\n");
  const first = Number(r[1]);
  let o;
  try {
    o = await bucket.get(key, { range: { offset: first, length: Number(r[2]) - first + 1 } });
  } catch (e) {
    let there;
    try {
      there = await bucket.head(key);
    } catch {
      return text(503, "the range\n");
    }
    if (there === null) return text(404, "absent\n");
    return text(first >= there.size ? 416 : 503, `the range: ${String((e && e.message) || e)}\n`);
  }
  if (o === null) return text(404, "absent\n");
  if (first >= o.size && o.size > 0) return text(416, "the range starts past the end\n");
  const length = Math.max(0, Math.min(Number(r[2]), o.size - 1) - first + 1);
  return new Response(o.body, { status: 206, headers: { "content-length": String(length), "content-range": `bytes ${first}-${first + length - 1}/${o.size}` } });
}
