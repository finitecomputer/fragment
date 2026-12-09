// FIN-1048 PR 0, part 1: does an image built FROM Cloudflare's managed base
// start as warm as the managed image itself? A scratch Worker, never the cell.
// Each run starts one container in a fresh Durable Object (its location
// hinted), and times start() until the guest's first request reaches its
// intercept. Variant a: FROM the managed image's source by digest + a fresh
// 7 MB layer. b: the same base bytes under a new digest + a fresh 7 MB layer.
// c: cloudflare/debian-trixie itself, fetching the 7 MB from this Worker.
import { DurableObject, WorkerEntrypoint } from "cloudflare:workers";

const HOST = "probe.internal";
const PIN = "11.9.0.1";
const UP_MS_MAX = 150_000;

// The guest: one node -e script for all three variants.
const GUEST = `
const http=require("http"),fs=require("fs"),crypto=require("crypto"),os=require("os");
const g0=Date.now();
function req(path,body){return new Promise((res,rej)=>{const r=http.request({host:"${PIN}",port:80,path,method:body?"POST":"GET",headers:{host:"${HOST}"}},(s)=>{const c=[];s.on("data",d=>c.push(d));s.on("end",()=>res(Buffer.concat(c)))});r.on("error",rej);r.setTimeout(60000,()=>r.destroy(new Error("timeout")));if(body)r.write(body);r.end();});}
(async()=>{
  let bytes=0,fetchMs=0,sum="";
  if(process.env.VARIANT==="c"){const f0=Date.now();const b=await req("/blob");fs.writeFileSync("/tmp/boot.bin",b);bytes=b.length;sum=crypto.createHash("sha256").update(b).digest("hex").slice(0,16);fetchMs=Date.now()-f0;}
  else{const b=fs.readFileSync("/opt/probe/boot.bin");bytes=b.length;sum=crypto.createHash("sha256").update(b).digest("hex").slice(0,16);}
  const mounts=fs.readFileSync("/proc/mounts","utf8").split("\\n");
  const root=mounts.find(l=>l.split(" ")[1]==="/")||"";
  await req("/up",JSON.stringify({variant:process.env.VARIANT,bytes,sum,fetchMs,guestMs:Date.now()-g0,uptime:os.uptime(),root}));
  try{const t=await (await fetch("https://cloudflare.com/cdn-cgi/trace")).text();await req("/where",JSON.stringify({trace:t}));}catch(e){await req("/where",JSON.stringify({error:String(e)})).catch(()=>{});}
  setInterval(()=>{},1e9);
})().catch(e=>{req("/up",JSON.stringify({error:String(e&&e.stack||e)})).catch(()=>{});});
`;

export class ProbeEgress extends WorkerEntrypoint {
  async fetch(request) {
    const url = new URL(request.url);
    const stub = this.env.WARM.get(this.env.WARM.idFromString(this.ctx.props.id));
    if (url.pathname === "/blob") return this.env.ASSETS.fetch("https://assets.invalid/boot.bin");
    if (url.pathname === "/up") {
      await stub.up(Date.now(), await request.text());
      return new Response("ok");
    }
    if (url.pathname === "/where") {
      await stub.where(await request.text());
      return new Response("ok");
    }
    return new Response("no", { status: 404 });
  }
}

export class WarmProbe extends DurableObject {
  #waiter = null;
  #where = null;
  up(t, body) {
    if (this.#waiter) this.#waiter({ t, body });
  }
  where(body) {
    if (this.#where) this.#where(body);
  }
  async run(variant, label) {
    const c = this.ctx.container;
    if (c.running) await c.destroy().catch(() => {});
    let doColo = null;
    try {
      const t = await (await fetch("https://cloudflare.com/cdn-cgi/trace")).text();
      doColo = /colo=(\w+)/.exec(t)?.[1] ?? null;
    } catch {}
    await c.interceptOutboundHttp(HOST, this.ctx.exports.ProbeEgress({ props: { id: this.ctx.id.toString() } }));
    const upP = new Promise((res) => (this.#waiter = res));
    const whereP = new Promise((res) => (this.#where = res));
    const opts = {
      entrypoint: ["/usr/local/bin/node", "-e", GUEST],
      env: { VARIANT: variant },
      enableInternet: true,
      instance: { vcpu: 2, memoryMib: 6144, diskMb: 20000 },
      labels: { probe: label.slice(0, 64) },
    };
    opts.image = variant === "c" ? "cloudflare/debian-trixie" : c.images[variant];
    let monitorErr = null;
    const t0 = Date.now();
    c.start(opts);
    c.monitor().catch((e) => (monitorErr = String(e?.message || e)));
    const timeout = new Promise((res) => setTimeout(() => res(null), UP_MS_MAX));
    const got = await Promise.race([upP, timeout]);
    const upMs = got ? got.t - t0 : null;
    let guest = null;
    try { guest = got ? JSON.parse(got.body) : null; } catch { guest = { raw: got.body }; }
    const where = await Promise.race([whereP, new Promise((res) => setTimeout(() => res(null), 15_000))]);
    let colo = null;
    try { colo = /colo=(\w+)/.exec(JSON.parse(where).trace)?.[1] ?? null; } catch {}
    await c.destroy().catch(() => {});
    return { variant, label, upMs, doColo, colo, guest, monitorErr };
  }
}

export default {
  async fetch(request, env) {
    const url = new URL(request.url);
    if (url.searchParams.get("token") !== env.PROBE_TOKEN) return new Response("no", { status: 403 });
    if (url.pathname !== "/run") return new Response("no", { status: 404 });
    const variant = url.searchParams.get("variant");
    const hint = url.searchParams.get("hint");
    const round = url.searchParams.get("round");
    if (!["a", "b", "c"].includes(variant)) return new Response("variant", { status: 400 });
    const label = `${variant}-${hint}-${round}`;
    const stub = env.WARM.get(env.WARM.idFromName(label), { locationHint: hint });
    return Response.json(await stub.run(variant, label));
  },
};
