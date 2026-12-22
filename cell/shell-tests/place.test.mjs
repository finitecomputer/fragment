// cell/shell/place.ts: the place that served the shell, called as the
// shell always called its API (the `api()` that was shell.js's). Valid: a
// call sends the session's request (its header, its body as JSON or as
// bytes, typed), answers the JSON, and counts its writes while they go.
// Invalid: a refusal throws its status, its code as sent (none: none), its
// message and its reason; a deploy going out says Updating. Run by `cargo
// xtask check` on the pinned Node (xtask/src/js_syntax.rs), which reads the
// TypeScript as it is, its types stripped.

import { test } from "node:test";
import assert from "node:assert/strict";
import { ApiError, UPDATING, servedFrom, signedAt } from "../shell/place.ts";

// fetch, answering `answer` (status and body) and keeping what was asked
function serving(answer) {
  const asked = [];
  const heard = [];
  let during = null;
  const was = globalThis.fetch;
  globalThis.fetch = async (path, init) => {
    asked.push({ path, ...init });
    during = place.writing();
    const { status = 200, body = "{}", statusText = "" } = typeof answer === "function" ? answer(path, init) : answer;
    return new Response(body, { status, statusText });
  };
  const place = servedFrom({ heard: (r) => heard.push(r.status), fragments: "https://{name}.example.test" });
  return { place, asked, heard, during: () => during, done: () => { globalThis.fetch = was; } };
}

test("a call sends the session's request and answers its JSON", async () => {
  const s = serving({ body: JSON.stringify({ ok: true }) });
  try {
    const signal = new AbortController().signal;
    assert.deepEqual(await s.place.api("POST", "/api/f/a/files", { x: 1 }, undefined, signal), { ok: true });
    const [r] = s.asked;
    assert.equal(r.path, "/api/f/a/files");
    assert.equal(r.method, "POST");
    assert.deepEqual(r.headers, { "x-fragment-shell": "1", "content-type": "application/json" });
    assert.equal(r.body, '{"x":1}');
    assert.equal(r.credentials, "same-origin");
    assert.equal(r.signal, signal);
    assert.deepEqual(s.heard, [200]);
    // a write counts while it goes, and not after
    assert.equal(s.during(), 1);
    assert.equal(s.place.writing(), 0);
    // a read sends no body and no type, and is no write
    await s.place.api("GET", "/api/seat");
    assert.deepEqual(s.asked[1].headers, { "x-fragment-shell": "1" });
    assert.equal(s.asked[1].body, undefined);
    assert.equal(s.during(), 0);
  } finally {
    s.done();
  }
});

test("bytes go as they are, typed as asked, else as their own type", async () => {
  const s = serving({});
  try {
    const blob = new Blob(["hi"], { type: "image/png" });
    await s.place.api("PUT", "/a", blob);
    assert.equal(s.asked[0].body, blob);
    assert.equal(s.asked[0].headers["content-type"], "image/png");
    const bytes = new Uint8Array([1, 2]);
    await s.place.api("PUT", "/b", bytes, "audio/webm");
    assert.equal(s.asked[1].body, bytes);
    assert.equal(s.asked[1].headers["content-type"], "audio/webm");
    // bytes that say their own type, as a Blob does
    const typed = Object.assign(new Uint8Array([3]), { type: "image/jpeg" });
    await s.place.api("PUT", "/c", typed);
    assert.equal(s.asked[2].headers["content-type"], "image/jpeg");
    // bytes with no type at all: none sent
    await s.place.api("PUT", "/d", new ArrayBuffer(2));
    assert.equal(s.asked[3].headers["content-type"], undefined);
  } finally {
    s.done();
  }
});

test("a refusal throws its status, its code as sent, its message and its reason", async () => {
  const s = serving((path) =>
    path === "/billing"
      ? { status: 402, body: JSON.stringify({ error: "payment_required", message: "Add credit", reason: "balance" }) }
      : path === "/deploy"
        ? { status: 503, body: JSON.stringify({ error: "deploying", message: "release r2 going out" }) }
        : { status: 502, body: "<html>bad gateway</html>", statusText: "Bad Gateway" },
  );
  const info = console.info;
  console.info = () => {};
  try {
    const refused = await s.place.api("POST", "/billing", {}).catch((e) => e);
    assert.ok(refused instanceof ApiError);
    assert.deepEqual([refused.status, refused.code, refused.message, refused.reason], [402, "payment_required", "Add credit", "balance"]);
    const updating = await s.place.api("GET", "/deploy").catch((e) => e);
    assert.deepEqual([updating.status, updating.code, updating.message, updating.reason], [503, "deploying", UPDATING, null]);
    // no JSON: no code (as the shell's `api()` always said it), the status's words
    const gateway = await s.place.api("GET", "/gateway").catch((e) => e);
    assert.deepEqual([gateway.status, gateway.code, gateway.message, gateway.reason], [502, undefined, "Bad Gateway", null]);
    // a write refused counts no more
    assert.equal(s.place.writing(), 0);
  } finally {
    console.info = info;
    s.done();
  }
});

// A private home's platform (`signedAt`): each call signed at the home,
// sent across origins with no cookie, its refusal of the key heard.
test("a place across origins: each call signed at the home, no cookie, a revoked key heard", async () => {
  const signed = [];
  const asked = [];
  const refused = [];
  const was = globalThis.fetch;
  globalThis.fetch = async (url, init) => {
    asked.push({ url, ...init });
    if (url.endsWith("/revoked")) return new Response(JSON.stringify({ error: "unauthenticated", message: "no key" }), { status: 401 });
    return new Response(JSON.stringify({ ok: url }), { status: 200 });
  };
  try {
    const place = signedAt({
      origin: "https://chat.example.test",
      fragments: "https://{name}.chat.example.test",
      sign: async (method, url, payload) => {
        signed.push({ method, url, payload });
        return { authorization: `Nostr signed:${method}` };
      },
      refused: (status) => refused.push(status),
    });
    assert.equal(place.origin, "https://chat.example.test");
    assert.equal(place.originAt("notes--abcd"), "https://notes--abcd.chat.example.test");
    assert.deepEqual(await place.api("GET", "/api/fragments"), { ok: "https://chat.example.test/api/fragments" });
    assert.deepEqual(signed[0], { method: "GET", url: "https://chat.example.test/api/fragments", payload: undefined });
    const get = asked[0];
    assert.equal(get.credentials, "omit");
    assert.equal(get.mode, "cors");
    assert.equal(get.headers.authorization, "Nostr signed:GET");
    assert.equal(get.headers["x-fragment-shell"], undefined, "no header the platform's CORS refuses");
    // a body's hash is what is signed, its bytes what is sent
    await place.api("POST", "/api/fragments", { name: "x" });
    const body = new TextEncoder().encode(JSON.stringify({ name: "x" }));
    const sha = [...new Uint8Array(await crypto.subtle.digest("SHA-256", body))].map((b) => b.toString(16).padStart(2, "0")).join("");
    assert.equal(signed[1].payload, sha);
    assert.deepEqual(new Uint8Array(asked[1].body), body);
    assert.equal(asked[1].headers["content-type"], "application/json");
    // the key refused there: heard, and the refusal thrown as it came
    await assert.rejects(place.api("GET", "/api/revoked"), (e) => e instanceof ApiError && e.status === 401);
    assert.deepEqual(refused, [401]);
    // its frames are minted by the home, at the home's own origin
    assert.equal(place.frame("notes--abcd", "/a b"), "/auth/frame?name=notes--abcd&return=%2Fa%20b&at=https%3A%2F%2Fchat.example.test");
  } finally {
    globalThis.fetch = was;
  }
});

test("a place across origins opens its live list by a ticket its key asks for", async () => {
  const was = { fetch: globalThis.fetch, WebSocket: globalThis.WebSocket };
  const opened = [];
  globalThis.fetch = async (url) => new Response(JSON.stringify({ ticket: "t".repeat(64), expiresAt: 1 }), { status: 200, headers: { "x-url": url } });
  globalThis.WebSocket = class {
    constructor(url) {
      opened.push(url);
    }
  };
  try {
    const place = signedAt({ origin: "http://127.0.0.1:9", fragments: "http://{name}.f.localhost:9", sign: async () => ({ authorization: "Nostr x" }), refused: () => {} });
    await place.watch();
    assert.deepEqual(opened, [`ws://127.0.0.1:9/api/fragments/watch?ticket=${"t".repeat(64)}`]);
  } finally {
    globalThis.fetch = was.fetch;
    globalThis.WebSocket = was.WebSocket;
  }
});
