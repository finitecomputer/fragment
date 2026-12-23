// A person's list: every route of it but the export's, on both.
import { Both, answered, npub } from "./side.mjs";
import path from "node:path";
const [rust, blood] = process.argv.slice(2).map((p) => path.resolve(p));
const T = 1_790_000_000_000;
const vars = {
  FRAGMENT_PLATFORM_URL: "http://127.0.0.1:8791", FRAGMENT_HOST_SUFFIX: "fragment.localhost", FRAGMENT_EGRESS_LOCAL: "allow", CODESTORAGE_ORG: "dev", CODESTORAGE_API_URL: "http://127.0.0.1:9", FRAGMENT_DEPLOY_ID: "one",
  WORKOS_API_URL: "http://workos.test", ...(process.env.NO_LEVERS ? {} : { FRAGMENT_TEST_SECRET: "side-test-secret-0123456789abcdef0123456789" }), ...(process.env.SHARING ? { FRAGMENT_SHARING: process.env.SHARING } : {}),
};
const secrets = { HOST_SECRET: "a".repeat(20) + "0123456789abcdefghijklmnopqrstuv", WORKOS_CLIENT_ID: "client_side", WORKOS_API_KEY: "sk_side" };
const both = new Both(rust, blood, vars, secrets);
const P = npub("11".repeat(32)), A = npub("22".repeat(32)), B = npub("33".repeat(32));
both.script(() => null);
const l = (what, p, body, o = {}) => both.ask(what, "PRINCIPAL", o.person ?? P, p, { body: typeof body === "string" && o.raw ? body : JSON.stringify(body ?? {}), ...o });
const change = (fragment, version, o = {}) => ({ fragment, role: "owner", left: false, chat_grant: null, departure: null, incarnation: 1000, version, sharing: null, face: null, searched: null, listed: [], ...o });
const kept = (what, person = P) => both.held(what, "PRINCIPAL", person);
const list = (what, agent = false, person = P) => l(what, "/list", { agent }, { person });
const entry = (n, text, o = {}) => ({ n, channel: "chat", seq: n, at: T + n, text, ...o });
try {
  await both.start();
  await both.clock(T);
  await list("list, empty");
  await list("list, an agent's", true, A);
  await l("no route", "/nothing", {});
  await l("another release", "/list", { agent: false }, { headers: { "x-fragment-release": "two" } });
  await l("no body", "/list", "", { raw: true });
  const ws = await both.socket("watch", "PRINCIPAL", P, "/watch", {});
  await ws.told("at first");
  await l("watch, no upgrade", "/watch", undefined, { method: "GET", body: undefined });
  // changes to its rows
  const face = (o) => ({ kind: "app", title: "A thing", ...o });
  const sharing = (o) => ({ visibility: "members", members: 1, guests: 0, ...o });
  const rec = (o) => ({ channel: "chat", principal: A, kind: "turn.start", fields: { asks: "x" }, at: T, ...o });
  for (const [what, c] of [
    ["one", change("site--k3f9", 1, { sharing: sharing(), face: face(), searched: ["notes"] })],
    ["the same again", change("site--k3f9", 1, { role: null })],
    ["an older one", change("site--k3f9", 0, { role: null })],
    ["a chat", change("talk--k3f9", 1, { role: "editor", face: face({ kind: "chat", title: "Talk", chatRelease: true, agents: [A, B] }), searched: ["chat"], chat_grant: 1, listed: [rec(), rec({ principal: B, kind: "turn.end", fields: {} })] })],
    ["an agent", change("ada--k3f9", 1, { face: face({ kind: "agent", title: "Ada", picture: "/p/a", role: "Cook" }), searched: [] })],
    ["another chat", change("room--k3f9", 1, { face: face({ kind: "chat", title: "Ünïcode Räum" }), searched: ["chat", "work"], sharing: sharing({ visibility: "public", members: 3, guests: 2, invites: 1, reach: true }) })],
    ["no face, no role", change("bare--k3f9", 1, { role: null, left: true })],
    ["too many channels", change("site--k3f9", 5, { searched: Array.from({ length: 33 }, (_, i) => `c${i}`) })],
    ["a bad channel", change("site--k3f9", 5, { searched: ["Not A Channel!"] })],
    ["a bad agent", change("site--k3f9", 5, { face: face({ agents: ["npub1nope"] }) })],
    ["too many agents", change("site--k3f9", 5, { face: face({ agents: Array.from({ length: 17 }, () => A) }) })],
    ["a bad record", change("site--k3f9", 5, { listed: [rec({ kind: "" })] })],
    ["too many records", change("site--k3f9", 5, { listed: Array.from({ length: 17 }, () => rec()) })],
    ["records and no role", change("site--k3f9", 5, { role: null, listed: [rec()] })],
    ["a bad grant", change("talk--k3f9", 5, { chat_grant: 2, departure: { grant: 0, entries: [] } })],
    ["a grant not closed", change("talk--k3f9", 5, { chat_grant: 2, departure: { grant: 2, entries: [] } })],
    ["a departure of another channel", change("talk--k3f9", 5, { chat_grant: 3, departure: { grant: 2, entries: [entry(1, "x", { channel: "work" })] } })],
    ["a departure's bad entry", change("talk--k3f9", 5, { chat_grant: 3, departure: { grant: 2, entries: [entry(0, "x")] } })],
    ["no name", change("not a name", 1)],
  ]) await l(`index, ${what}`, "/index", c);
  await l("index, a role unknown", "/index", { ...change("site--k3f9", 7), role: "king" });
  await l("index, short", "/index", { fragment: "site--k3f9" });
  await ws.told("after the changes");
  await kept("after the changes");
  await list("list, five");
  await list("list, five, an agent's", true);
  // messages for its search
  const batch = (fragment, entries, o = {}) => ({ fragment, incarnation: 1000, chat_grant: null, entries, ...o });
  for (const [what, b] of [
    ["to a chat", batch("talk--k3f9", [entry(1, "hello there, general kenobi"), entry(2, "The quick brown fox\njumps   over"), entry(3, "héllo wörld naïve café", { subject: B })], { chat_grant: 1 })],
    ["the same again", batch("talk--k3f9", [entry(1, "hello there, general kenobi"), entry(4, "a fourth, " + "long ".repeat(200))], { chat_grant: 1 })],
    ["another grant", batch("talk--k3f9", [entry(9, "nine")], { chat_grant: 2 })],
    ["another life", batch("talk--k3f9", [entry(9, "nine")], { chat_grant: 1, incarnation: 1 })],
    ["to a room", batch("room--k3f9", [entry(1, "hello room"), entry(2, "work words hello", { channel: "work" }), entry(3, "not searched", { channel: "notes" })])],
    ["to an app", batch("site--k3f9", [entry(1, "a note says hello", { channel: "notes" }), entry(2, "a chat", {})])],
    ["to one not theirs", batch("nope--k3f9", [entry(1, "x")])],
    ["to a row that names none", batch("bare--k3f9", [entry(1, "x")])],
    ["no name", batch("nope", [entry(1, "x")])],
    ["too many", batch("talk--k3f9", Array.from({ length: 101 }, (_, i) => entry(i + 1, "x")), { chat_grant: 1 })],
    ["too long", batch("talk--k3f9", [entry(20, "x".repeat(4097))], { chat_grant: 1 })],
    ["a subject that is none", batch("talk--k3f9", [entry(20, "x", { subject: "npub1x" })], { chat_grant: 1 })],
    ["a subject off a chat", batch("room--k3f9", [entry(20, "x", { subject: A, channel: "work" })])],
    ["no time", batch("talk--k3f9", [entry(20, "x", { at: -1 })], { chat_grant: 1 })],
    ["none", batch("talk--k3f9", [], { chat_grant: 1 })],
  ]) await l(`entries, ${what}`, "/search/entries", b);
  await ws.told("after the messages");
  await list("list, with messages");
  for (const q of ["hello", "hel", "HELLO there", "quick fox", "talk", "site", "ada", "a", "", "  ", "\"", "hello\" OR \"x", "wörld", "world", "café", "räum", "unicode", "k3f9", "nothing at all", "one two three four five six seven eight", "one two three four five six seven eight nine", "x".repeat(257), "NEAR(a b)", "*", "-", "long", "work words", "kenobi general"]) await l(`search ${JSON.stringify(q).slice(0, 40)}`, "/search", { q });
  await l("search, no q", "/search", {});
  const pm = (o) => ({ q: "hello", chat: "talk--k3f9", seq: 100, context: true, subject: null, ...o });
  for (const [what, o] of [["with context", {}], ["no context", { context: false }], ["before it", { seq: 2 }], ["at the first", { seq: 1 }], ["another chat's", { chat: "room--k3f9" }], ["none", { chat: "" }], ["a subject's", { subject: B, q: "wörld" }], ["another subject's", { subject: A }], ["nothing", { q: "zzz" }], ["empty", { q: " " }], ["too long", { q: "x".repeat(300) }]]) await l(`private messages, ${what}`, "/private-messages", pm(o));
  // the person's own flags
  for (const own of ["archived", "dock", "pinned", "microphone"]) for (const [f, on] of [["site--k3f9", true], ["site--k3f9", true], ["talk--k3f9", true], ["room--k3f9", false], ["bare--k3f9", true], ["none--k3f9", true], ["Bad", true]]) await l(`own ${own} ${f} ${on}`, "/own", { fragment: f, own, on });
  await l("own, unknown", "/own", { fragment: "site--k3f9", own: "loud", on: true });
  await ws.told("after their flags");
  await list("list, with flags");
  for (const f of ["talk--k3f9", "talk--k3f9", "room--k3f9", "site--k3f9", "ada--k3f9", "bare--k3f9", "none--k3f9", "Bad\"name"]) await l(`seen ${f}`, "/seen", { fragment: f });
  await ws.told("after seen");
  await list("list, seen");
  await l("entries, after seen", "/search/entries", batch("talk--k3f9", [entry(30, "new since seen"), entry(31, "   \n  ")], { chat_grant: 1 }));
  await list("list, unread");
  await kept("with messages");
  // leaving, rejoining, reborn
  for (const [what, c] of [
    ["leaves with a page", change("talk--k3f9", 2, { role: null, left: true, departure: { grant: 1, entries: [entry(32, "last words"), entry(33, "really last")] } })],
    ["the page again", change("talk--k3f9", 2, { role: null, left: true, departure: { grant: 1, entries: [entry(33, "really last"), entry(34, "one more")] } })],
    ["rejoins", change("talk--k3f9", 3, { role: "editor", chat_grant: 2, searched: ["chat"], face: face({ kind: "chat", title: "Talk", chatRelease: true }) })],
    ["a leave and a rejoin in one", change("talk--k3f9", 4, { role: "editor", chat_grant: 3, searched: ["chat"], face: face({ kind: "chat", title: "Talk" }), departure: { grant: 2, entries: [entry(40, "under two")] } })],
    ["a departure, chat not searched", change("talk--k3f9", 5, { role: "editor", chat_grant: 4, searched: ["work"], face: face({ kind: "chat" }), departure: { grant: 3, entries: [entry(50, "under three")] } })],
    ["tightened", change("room--k3f9", 2, { searched: ["work"], face: face({ kind: "chat", title: "Room" }) })],
    ["reborn", change("room--k3f9", 1, { incarnation: 2000, searched: ["chat"], face: null })],
    ["ended", change("site--k3f9", 9, { role: null })],
  ]) { await l(`index, ${what}`, "/index", c); await kept(what); await list(`list, ${what}`); }
  await l("search retained", "/search", { q: "words" });
  await l("search hello, after", "/search", { q: "hello" });
  await ws.told("after the leaves");
  await l("changed", "/changed", {});
  await l("changed, no body", "/changed", "nope", { raw: true });
  await ws.told("after changed");
  // notices
  await l("acks, none", "/notices/acks", {});
  await l("read", "/notices/read", { ids: ["a", "b/1", "c:2"] });
  await l("read again", "/notices/read", { ids: ["a"] });
  await both.clock(T + 5000);
  await l("read later", "/notices/read", { ids: ["a", "d"] });
  for (const [what, b] of [["none", { ids: [] }], ["a bad id", { ids: ["ok", "é\"x"] }], ["an empty id", { ids: [""] }], ["too many", { ids: Array.from({ length: 101 }, (_, i) => `n${i}`) }]]) await l(`read, ${what}`, "/notices/read", b);
  for (const id of ["a", "a", "new", "", "bad id", "x".repeat(257)]) await l(`dismiss ${id.slice(0, 9)}`, "/notices/dismiss", { id });
  await both.clock(T + 9000);
  await l("dismiss again later", "/notices/dismiss", { id: "a" });
  await l("acks", "/notices/acks", {});
  await l("forget", "/notices/forget", { stale: [{ id: "a", read_at: T + 9000 }, { id: "b/1", read_at: T }, { id: "c:2", read_at: 5 }, { id: "bad id", read_at: 1 }] });
  await l("forget, too many", "/notices/forget", { stale: Array.from({ length: 1001 }, (_, i) => ({ id: `n${i}`, read_at: 1 })) });
  await l("acks, forgotten", "/notices/acks", {});
  for (let k = 0; k < 6; k++) { await both.clock(T + 10000 + k); await l(`read a hundred, ${k}`, "/notices/read", { ids: Array.from({ length: 100 }, (_, i) => `m${k}-${i}`) }); }
  await ws.told("after the notices");
  await kept("after the notices");
  // sockets: the most there are, a message, a close
  const more = [];
  for (let i = 0; i < 16; i++) more.push(await both.socket(`socket ${i}`, "PRINCIPAL", P, "/watch"));
  await ws.told("the most there are");
  ws.send("hello?"); ws.send(new Uint8Array(3));
  await ws.told("after its words");
  more[0].close();
  await l("changed, many told", "/changed", {});
  await ws.told("many");
  await more[3].told("many");
  // levers
  await l("lever, schema", "/test/list", { op: "schema" });
  await l("lever, none", "/test/list", { op: "nope" });
  // a wipe
  await l("wipe view", "/wipe/view", { after: null });
  await l("wipe view, after", "/wipe/view", { after: "room--k3f9" });
  await l("wipe view, short", "/wipe/view", {});
  await l("wipe exports, no person", "/wipe/exports", { person: "x" });
  await l("wipe exports", "/wipe/exports", { person: P });
  await kept("before the end");
  await l("wipe end", "/wipe/end", {});
  await ws.told("wiped"); await more[3].told("wiped");
  await kept("wiped");
  await l("wipe end again", "/wipe/end", {});
  for (const [p, b] of [["/index", change("site--k3f9", 99)], ["/list", { agent: false }], ["/search/entries", batch("talk--k3f9", [entry(1, "x")])], ["/search", { q: "x" }], ["/private-messages", pm({})], ["/notices/acks", {}], ["/own", {}], ["/seen", {}], ["/export/start", { person: P }], ["/wipe/view", { after: null }], ["/wipe/exports", { person: P }], ["/changed", {}]]) await l(`wiped, ${p}`, p, b);
  await l("wiped, watch", "/watch", undefined, { method: "GET", body: undefined });
  await l("wiped, lever schema", "/test/list", { op: "schema" });
  await both.restart(); await both.clock(T + 70_000);
  await both.clock(T + 60_000);
  await list("wiped, after a restart");
  await kept("wiped, after a restart");
  // a wipe's pages
  for (let i = 0; i < 260; i++) await Promise.all(both.sides.map((s) => s.get(`/__object?binding=PRINCIPAL&name=${B}&path=/index`, { method: "POST", headers: { "x-fragment-release": "one" }, body: JSON.stringify(change(`f${i}--k3f9`, 1, { role: i % 3 ? "editor" : null, face: face({ title: `File ${i}` }) })) })));
  let after = null;
  for (;;) { const page = JSON.parse((await l(`wipe page after ${after}`, "/wipe/view", { after }, { person: B })).body); if (!page.more) break; after = page.rows.at(-1).fragment; }
  await l("search, the most", "/search", { q: "file" }, { person: B });
  await l("wipe end, many", "/wipe/end", {}, { person: B });
  // a list from before a column
  await l("a list", "/index", change("site--k3f9", 1), { person: A });
  await l("lever, before-searched", "/test/list", { op: "before-searched" }, { person: A });
  await l("a list from before, a change", "/index", change("site--k3f9", 2), { person: A });
  await both.restart(); await both.clock(T + 70_000);
  await list("a list from before, started again", false, A);
  await l("its schema", "/test/list", { op: "schema" }, { person: A });
  await l("a wipe ends one refused", "/wipe/end", {}, { person: A });
  await list("and it answers as wiped", false, A);
} catch (e) { console.log("STOPPED", e); } finally { console.log(`${both.steps} compared, ${both.off} differ`); await both.stop(); process.exit(0); }
