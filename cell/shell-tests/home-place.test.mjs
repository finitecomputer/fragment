// cell/shell/home-place.ts: at a private home, its platform. Valid: a key
// never paired sends the tab to pair once, with a state of its own, and
// the ticket that comes back with that state is redeemed; a paired key
// whose account there is the home's owner's connects. Invalid: a ticket
// with another state (a link someone sent) is never redeemed; an account
// there that is someone else's is shown and nothing of it connected; a
// cell that is no home (404) or a person who is not its owner (403) has
// no other place. Replay: a key never paired is tried once a tab, then
// waits for a tap; a key revoked there waits for a tap, which forgets it
// and pairs the next. Run by `cargo xtask check` on the pinned Node.

import { test } from "node:test";
import assert from "node:assert/strict";
import { ApiError } from "../shell/place.ts";
import { createHomePlace } from "../shell/home-place.ts";

const KEY = { platform: "https://chat.example.test", fragments: "https://{name}.chat.example.test", email: "owner@example.test", key: "npub1old", paired: false };

// a page at the home: its address, its tab's storage, where it was sent
function page(path = "/", hash = "") {
  const store = new Map();
  const sent = [];
  globalThis.sessionStorage = { getItem: (k) => store.get(k) ?? null, setItem: (k, v) => store.set(k, String(v)), removeItem: (k) => store.delete(k) };
  globalThis.location = { origin: "https://home.example.test", pathname: path, search: "", hash, assign: (to) => sent.push(to) };
  globalThis.history = { replaceState: (_s, _t, to) => { globalThis.location.pathname = to; globalThis.location.hash = ""; } };
  return { store, sent };
}

// the home's own API: its key, its signing, what it was asked
function home(answers) {
  const asked = [];
  return {
    asked,
    api: async (method, path, body) => {
      asked.push({ method, path, body });
      const a = answers(method, path, body);
      if (a instanceof ApiError) throw a;
      return a;
    },
  };
}

// the platform's `me`, as its account answers it
function platform(answer) {
  const was = globalThis.fetch;
  globalThis.fetch = async () => answer();
  return () => { globalThis.fetch = was; };
}

test("a key never paired sends the tab to pair once, with a state of its own", async () => {
  const { sent } = page("/apps");
  const h = home(() => KEY);
  const seen = [];
  const hp = createHomePlace({ platform: KEY.platform, here: h, changed: (s) => seen.push(s.kind) });
  assert.equal(await hp.find(), false, "on its way");
  assert.equal(sent.length, 1);
  const to = new URL(sent[0]);
  assert.equal(to.origin + to.pathname, "https://chat.example.test/places/pair");
  assert.equal(to.searchParams.get("for"), "https://home.example.test");
  assert.equal(to.searchParams.get("key"), "npub1old");
  assert.match(to.searchParams.get("state"), /^[0-9a-f]{64}$/);
  assert.deepEqual(seen, ["pairing"]);
  // the same tab again (pairing refused, or abandoned): no second trip, a tap waits
  assert.equal(await hp.find(), true);
  assert.equal(sent.length, 1);
  assert.deepEqual(hp.status(), { kind: "unpaired", platform: KEY.platform, revoked: false });
});

test("the ticket that comes back with the tab's state is redeemed, and the tab goes back where it was", async () => {
  const { store, sent } = page("/apps");
  const h = home((method) => (method === "GET" ? KEY : { ...KEY, paired: true }));
  const hp = createHomePlace({ platform: KEY.platform, here: h, changed: () => {} });
  await hp.find();
  const state = new URL(sent[0]).searchParams.get("state");
  // the platform sends the browser back, with the ticket in the fragment
  const ticket = "ab".repeat(32);
  globalThis.location.pathname = "/auth/paired";
  globalThis.location.hash = `#ticket=${ticket}&state=${state}`;
  const done = platform(() => new Response(JSON.stringify({ email: "Owner@Example.test" }), { status: 200 }));
  try {
    const paired = home((method) => (method === "GET" ? { ...KEY, paired: true } : method === "POST" ? { ...KEY, paired: true } : { authorization: "Nostr x" }));
    const again = createHomePlace({ platform: KEY.platform, here: paired, changed: () => {} });
    for (const [k, v] of store) sessionStorage.setItem(k, v);
    assert.equal(await again.find(), true);
    assert.deepEqual(paired.asked[0], { method: "POST", path: "/api/places/key", body: { ticket } });
    assert.equal(globalThis.location.pathname, "/apps", "back where it was");
    assert.equal(again.status().kind, "connected", "its account the owner's, letters' case aside");
  } finally {
    done();
  }
});

test("a ticket with another state, or none asked for, is never redeemed", async () => {
  for (const kept of [{ state: "a".repeat(64), key: "npub1old", back: "/" }, null]) {
    page("/auth/paired", `#ticket=${"ab".repeat(32)}&state=${"b".repeat(64)}`);
    if (kept) sessionStorage.setItem("shell.place.pairing.v1", JSON.stringify(kept));
    sessionStorage.setItem("shell.place.tried.v1", "npub1old");
    const h = home(() => KEY);
    const hp = createHomePlace({ platform: KEY.platform, here: h, changed: () => {} });
    await hp.find();
    assert.ok(!h.asked.some((a) => a.method === "POST"), "nothing redeemed");
    assert.equal(globalThis.location.pathname, "/");
  }
});

test("an account there that is not the home's owner's is shown, and nothing of it connected", async () => {
  page("/");
  const h = home((method) => (method === "GET" ? { ...KEY, paired: true } : { authorization: "Nostr x" }));
  const done = platform(() => new Response(JSON.stringify({ email: "someone@else.test" }), { status: 200 }));
  try {
    const hp = createHomePlace({ platform: KEY.platform, here: h, changed: () => {} });
    await hp.find();
    assert.deepEqual(hp.status(), { kind: "mismatch", platform: KEY.platform, email: "someone@else.test", owner: KEY.email });
    assert.equal(hp.place(), null);
  } finally {
    done();
  }
});

test("a platform that doesn't say whose account it is shows nothing of it, whatever else answers, until it says the owner's", async () => {
  page("/");
  const h = home((method) => (method === "GET" ? { ...KEY, paired: true } : { authorization: "Nostr x" }));
  let me = () => new Response(JSON.stringify({ message: "deploying" }), { status: 503 });
  const done = platform(() => me());
  try {
    const hp = createHomePlace({ platform: KEY.platform, here: h, changed: () => {} });
    await hp.find();
    assert.equal(hp.status().kind, "unanswered");
    assert.equal(hp.place(), null, "its account unseen: nothing of it");
    // a read of its list going through says nothing of whose it is
    hp.answered(true);
    assert.equal(hp.status().kind, "unanswered");
    assert.equal(hp.place(), null);
    // asked again, someone else's: still nothing
    me = () => new Response(JSON.stringify({ email: "someone@else.test" }), { status: 200 });
    await hp.check();
    assert.equal(hp.status().kind, "mismatch");
    assert.equal(hp.place(), null);
    // the owner's: shown; then not answering for now, what it showed stays
    me = () => new Response(JSON.stringify({ email: KEY.email }), { status: 200 });
    await hp.check();
    assert.equal(hp.status().kind, "connected");
    const there = hp.place();
    assert.ok(there);
    me = () => new Response(JSON.stringify({ message: "deploying" }), { status: 503 });
    await hp.check();
    assert.equal(hp.status().kind, "unanswered");
    assert.equal(hp.place(), there);
    hp.answered(true);
    assert.equal(hp.status().kind, "connected");
  } finally {
    done();
  }
});

test("no home here, or not its owner: no other place, and nothing sent anywhere", async () => {
  for (const status of [404, 403]) {
    const { sent } = page("/");
    const hp = createHomePlace({ platform: KEY.platform, here: home(() => new ApiError(status, null, "no")), changed: () => {} });
    assert.equal(await hp.find(), true);
    assert.deepEqual(hp.status(), { kind: "none" });
    assert.deepEqual(sent, []);
  }
});

test("a cell whose page names no platform is no home: its page waits on nothing, and nothing is asked", async () => {
  const { sent } = page("/");
  let answer;
  const h = home(() => new Promise((r) => { answer = r; }));
  const hp = createHomePlace({ platform: "", here: h, changed: () => {} });
  // answered at once, before any request could be: finite.chat's page is drawn as its list is read
  const found = await Promise.race([hp.find(), new Promise((r) => setTimeout(() => r("waited"), 50))]);
  assert.equal(found, true);
  assert.deepEqual(hp.status(), { kind: "none" });
  assert.equal(hp.place(), null);
  assert.deepEqual(h.asked, [], "no key asked for");
  assert.deepEqual(sent, []);
  answer?.(KEY);
});

test("a key revoked there waits for a tap, which forgets it and pairs the next", async () => {
  const { sent } = page("/");
  const next = { ...KEY, key: "npub1new" };
  const h = home((method) => (method === "GET" ? { ...KEY, paired: true } : method === "DELETE" ? next : { authorization: "Nostr x" }));
  const done = platform(() => new Response(JSON.stringify({ error: "unauthenticated", message: "revoked" }), { status: 401 }));
  try {
    const hp = createHomePlace({ platform: KEY.platform, here: h, changed: () => {} });
    assert.equal(await hp.find(), true);
    assert.deepEqual(hp.status(), { kind: "unpaired", platform: KEY.platform, revoked: true });
    assert.deepEqual(sent, [], "a Disconnect there stays done until a tap");
    await hp.connect();
    assert.ok(h.asked.some((a) => a.method === "DELETE" && a.path === "/api/places/key?key=npub1old"));
    assert.equal(new URL(sent[0]).searchParams.get("key"), "npub1new");
  } finally {
    done();
  }
});
