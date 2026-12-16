// cell/shell/directory.ts: where each of the person's things is, so which
// place each call is for. Valid: an item's call goes to the place that
// lists it; the person's own calls, and an item no list holds yet, to the
// place that served the page; the list is each place's together. Invalid:
// a route whose segment is no name goes where it always went. Replayed: a
// place's list read again replaces what it listed. Run by `cargo xtask
// check` on the pinned Node (xtask/src/js_syntax.rs), which reads the
// TypeScript as it is, its types stripped.

import { test } from "node:test";
import assert from "node:assert/strict";
import { createDirectory } from "../shell/directory.ts";

// a place that answers with its own name, and says what it was asked
function place(id, writes = 0) {
  return {
    id,
    api: async (method, path, body) => ({ at: id, method, path, body }),
    read: async (path, headers = {}) => ({ at: id, path, headers }),
    frame: (name, path = "/") => `${id}:${name}${path}`,
    watch: () => id,
    writing: () => writes,
  };
}
const row = (name, kind = "chat") => ({ name, kind, role: "owner" });

test("one place: every call is its own, and the list is the list it read", async () => {
  const here = place("here");
  const places = createDirectory(here);
  assert.deepEqual(places.all(), []);
  const rows = [row("maple-chat--p2m4"), row("todo--k3x9", "app")];
  places.listed(here, rows);
  // the list itself, as read: no copy to fall out of step
  assert.equal(places.all(), rows);
  assert.equal(places.find("todo--k3x9"), rows[1]);
  assert.equal(places.find("gone--a2b3"), undefined);
  for (const path of ["/api/f/todo--k3x9/status", "/api/fragments/todo--k3x9/archived", "/api/identities/me", "/api/seat", "/api/computers/computer:1/wake", "/api/search?q=hi", "/api/fragments"]) {
    assert.equal((await places.api("GET", path)).at, "here", path);
  }
  assert.equal(places.frame("todo--k3x9", "/a"), "here:todo--k3x9/a");
  assert.deepEqual(await places.read("/api/f/todo--k3x9/card", { "if-none-match": "x" }), { at: "here", path: "/api/f/todo--k3x9/card", headers: { "if-none-match": "x" } });
  assert.deepEqual(places.places(), [here]);
});

test("an item's call goes to the place that lists it; the person's to the page's own", async () => {
  const here = place("here", 1);
  const other = place("other", 2);
  const places = createDirectory(here);
  places.listed(here, [row("maple-chat--p2m4")]);
  places.listed(other, [row("notes--h7j8", "app"), row("fern--q4r5", "agent")]);
  assert.deepEqual(places.places(), [here, other]);
  assert.deepEqual(places.all().map((f) => f.name), ["maple-chat--p2m4", "notes--h7j8", "fern--q4r5"]);
  assert.equal(places.of("notes--h7j8"), other);
  assert.equal(places.of("maple-chat--p2m4"), here);
  const at = async (path) => (await places.api("PUT", path, { x: 1 })).at;
  assert.equal(await at("/api/f/notes--h7j8/members/agent:1"), "other");
  assert.equal(await at("/api/fragments/notes--h7j8/pinned"), "other");
  assert.equal(await at("/api/platform/agents/fern--q4r5"), "other");
  assert.equal(await at("/api/f/maple-chat--p2m4/cap"), "here");
  // the person's own, whatever their places list
  assert.equal(await at("/api/seat"), "here");
  assert.equal(await at("/api/billing/portal"), "here");
  // an item made a moment ago, before a read lists it
  assert.equal(await at("/api/f/new-chat--z9y8/channels/chat"), "here");
  assert.equal((await places.read("/api/f/notes--h7j8/file?path=SKILL.md")).at, "other");
  assert.equal(places.frame("fern--q4r5"), "other:fern--q4r5/");
  // a reload waits for every place's writes
  assert.equal(places.writing(), 3);
});

test("a segment as sent is read as the name it encodes", async () => {
  const here = place("here");
  const other = place("other");
  const places = createDirectory(here);
  places.listed(other, [row("a:b")]);
  assert.equal((await places.api("GET", "/api/f/a:b/status")).at, "other");
  assert.equal((await places.api("GET", "/api/f/a%3Ab/status")).at, "other");
});

test("a route whose segment is no name goes where it always went", async () => {
  const here = place("here");
  const other = place("other");
  const places = createDirectory(here);
  places.listed(other, [row("todo--k3x9", "app")]);
  // a malformed escape: nothing to decode, so the page's own place
  assert.equal((await places.api("GET", "/api/f/%E0%A4%A/status")).at, "here");
  // the live list's route names no item
  assert.equal((await places.api("GET", "/api/fragments/watch")).at, "here");
  // a look-alike route is no item's
  assert.equal((await places.api("GET", "/api/fx/todo--k3x9")).at, "here");
});

test("a place's list read again replaces what it listed", () => {
  const here = place("here");
  const other = place("other");
  const places = createDirectory(here);
  places.listed(other, [row("notes--h7j8", "app")]);
  places.listed(other, [row("fern--q4r5", "agent")]);
  assert.equal(places.find("notes--h7j8"), undefined);
  assert.equal(places.of("notes--h7j8"), here);
  assert.equal(places.of("fern--q4r5"), other);
  places.listed(here, [row("maple-chat--p2m4")]);
  places.listed(here, [row("maple-chat--p2m4")]);
  assert.deepEqual(places.all().map((f) => f.name), ["maple-chat--p2m4", "fern--q4r5"]);
});

test("a place goes with its rows; one made a moment ago is its place's until listed", async () => {
  const here = { ...place("here"), originAt: (n) => `https://${n}.home.test` };
  const other = { ...place("other"), originAt: (n) => `https://${n}.chat.test` };
  const places = createDirectory(here);
  places.listed(other, [row("notes--h7j8", "app")]);
  assert.equal(places.originAt("notes--h7j8"), "https://notes--h7j8.chat.test");
  assert.equal(places.originAt("maple-chat--p2m4"), "https://maple-chat--p2m4.home.test");
  // made at the other place: its calls go there before any read lists it
  places.expect("new-chat--a2b3", other);
  assert.equal((await places.api("GET", "/api/f/new-chat--a2b3/status")).at, "other");
  // listed now: the list says where it is
  places.listed(here, [row("new-chat--a2b3")]);
  assert.equal(places.of("new-chat--a2b3"), here);
  // a place not listed is expected nowhere; `here` is never dropped
  const third = place("third");
  places.expect("lost--c4d5", third);
  assert.equal(places.of("lost--c4d5"), here);
  places.drop(here);
  assert.deepEqual(places.places(), [here, other]);
  // the other place gone: its rows and what was made there go with it
  places.expect("made--e6f7", other);
  places.drop(other);
  assert.deepEqual(places.places(), [here]);
  assert.equal(places.find("notes--h7j8"), undefined);
  assert.equal(places.of("made--e6f7"), here);
});

test("a name two places hold is shown once, here's, and every call by it goes here", async () => {
  const here = place("here");
  const other = place("other");
  const places = createDirectory(here);
  const mine = row("notes--h7j8", "app");
  places.listed(here, [mine]);
  places.listed(other, [row("notes--h7j8", "app"), row("todo--k3x9", "app")]);
  // one row by the name, here's: nothing shown acts on the other's
  assert.deepEqual(places.all().map((f) => f.name), ["notes--h7j8", "todo--k3x9"]);
  assert.equal(places.all()[0], mine);
  assert.equal(places.find("notes--h7j8"), mine);
  assert.equal((await places.api("DELETE", "/api/fragments/notes--h7j8")).at, "here");
  assert.equal((await places.api("DELETE", "/api/fragments/todo--k3x9")).at, "other");
});

test("a place's own rows are its list alone", () => {
  const here = place("here");
  const other = place("other");
  const places = createDirectory(here);
  const mine = [row("notes--h7j8", "app")];
  places.listed(here, mine);
  places.listed(other, [row("skills--a2b3", "skills")]);
  assert.equal(places.rowsAt(here), mine);
  assert.deepEqual(places.rowsAt(other).map((f) => f.name), ["skills--a2b3"]);
  assert.deepEqual(places.rowsAt(place("third")), []);
});

test("a delete asked of one place's item goes there or nowhere: its name another place's by the confirm, it is refused, and no place is asked", async () => {
  const here = place("here");
  const there = place("there");
  const asked = [];
  for (const p of [here, there]) {
    const plain = p.api;
    p.api = async (...a) => (asked.push([p.id, ...a.slice(0, 2)]), plain(...a));
  }
  const places = createDirectory(here);
  places.listed(here, [row("notes--k3x9", "app")]);
  places.listed(there, [row("notes--k3x9", "app")]);
  // asked while it was here's
  const held = places.held("notes--k3x9");
  assert.equal(held.place, here);
  assert.ok(held.holds());
  // here's copy deleted elsewhere: the next read lists the name at there alone
  places.listed(here, []);
  assert.equal(places.of("notes--k3x9"), there, "by its name, a call now goes there");
  assert.equal(held.holds(), false);
  await assert.rejects(held.api("DELETE", "/api/f/notes--k3x9"), (e) => e.status === 409);
  assert.deepEqual(asked, [], "neither copy is deleted by an ask made of the other");
  // one still where it was asked goes there
  places.listed(here, [row("todo--m2p4", "app")]);
  const kept = places.held("todo--m2p4");
  places.listed(there, [row("todo--m2p4", "app")]);
  assert.equal((await kept.api("DELETE", "/api/f/todo--m2p4")).at, "here");
  assert.deepEqual(asked, [["here", "DELETE", "/api/f/todo--m2p4"]]);
});
