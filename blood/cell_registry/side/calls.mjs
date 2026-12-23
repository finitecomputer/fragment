// The calls a side by side run makes: every route of the Registry, its
// arguments drawn from what earlier answers named (so most calls mean
// something) or, now and then, wrong on purpose.
import { createHash } from "node:crypto";
import { token } from "./vendors.mjs";

const HOUR = 3600_000;
const ISSUER = "workos:client_side";

export function* rows({ seed, world, only, vendors }) {
  let s = seed | 0;
  const next = () => {
    s = (s + 0x9e3779b9) | 0;
    let t = s ^ (s >>> 16);
    t = Math.imul(t, 0x21f0aaad);
    t ^= t >>> 15;
    t = Math.imul(t, 0x735a2d97);
    return (t ^ (t >>> 15)) >>> 0;
  };
  const below = (n) => next() % n;
  const chance = (percent) => below(100) < percent;
  const pick = (xs) => xs[below(xs.length)];
  const hex = (n) => Array.from({ length: n }, () => "0123456789abcdef"[below(16)]).join("");
  const both = (f) => vendors.forEach(f);

  const THROUGH = [0, 1, 2, 3, 4, 5].map((n) => `w${n}@people.test`); // who sign in through WorkOS
  const EMAILS = ["ada", "bob", "cy", "dee", "eve", "fay", "gus", "hal"].map((n) => `${n}@e2e.test`);
  const NAMES = ["notes--2222", "todo--3333", "brain--4444", "chat--5555"];
  const TITLES = ["Notes", "A \"quoted\" title", "Büro 🗂", "", "x".repeat(200)];
  // what answers named, by the field that named it
  const seen = new Map();
  const keep = (k, v) => {
    const had = seen.get(k) ?? [];
    if (had.includes(v)) return;
    had.push(v);
    if (had.length > 40) had.shift();
    seen.set(k, had);
  };
  const learn = (v, k) => {
    if (Array.isArray(v)) v.forEach((x) => learn(x, k));
    else if (v && typeof v === "object") for (const [n, x] of Object.entries(v)) learn(x, n);
    else if (typeof v === "string" && v.length < 300) {
      keep(k, v);
      if (v.startsWith("npub1")) keep("npub", v);
    }
  };
  const known = (...ks) => ks.flatMap((k) => seen.get(k) ?? []);
  const one = (...ks) => {
    const all = known(...ks);
    return all.length && !chance(4) ? pick(all) : pick(["", "none", hex(8), hex(64)]);
  };
  const people = []; // { identity, session, email }
  const keys = [];
  const person = () => (people.length ? pick(people) : { identity: "npub1none", session: hex(64), email: EMAILS[0] });
  const key = () => (keys.length && !chance(5) ? pick(keys) : pick([hex(64), "NOT A KEY", ""]));
  const by = (p = person()) => pick([{ session: p.session }, { identity: p.identity }, { identity: p.identity }, { session: p.session }, { key: key() }, { session: hex(64) }]);
  const operator = () => pick(["npub1operator", person().identity]);
  const email = () => (chance(92) ? pick(chance(70) ? EMAILS : THROUGH) : pick([" Ada@E2E.TEST ", "no address", "", "@x", "new@e2e.test", "é@e2e.test", "\u00a0sp@e2e.test\u3000"]));
  const life = () => (known("npub").length ? pick(known("npub").slice(0, 4)) : "npub1none");
  const name = () => (chance(95) ? pick(NAMES) : pick(["nothing", "", "a--b"]));
  const kind = () => pick(["seat", "seat_always_on", "seat_always_on"]);
  const some = (v, percent = 50) => (chance(percent) ? v : null);
  const soon = () => world.now + pick([-HOUR, HOUR, 24 * HOUR, 30 * 24 * HOUR, 400 * 24 * HOUR, 1]);
  const provider = () => (chance(95) ? pick(["sample", "sample", "single"]) : "other");
  const org = () => one("org");
  const subscriptions = () => [...vendors[0].subscriptions.keys()];

  // a subscription as Stripe holds it, and as the platform sends it on
  const subscribe = (orgId, personId, kindOf = "seat_always_on") => {
    const id = `sub_${hex(6)}`;
    const status = pick(["active", "active", "active", "trialing", "trialing", "past_due", "incomplete"]);
    const now = Math.floor(world.now / 1000);
    const made = () => ({
      id, object: "subscription", status, customer: pick0, cancel_at_period_end: false, trial_end: status === "trialing" ? now + 14 * 86400 : null,
      metadata: { fragment_deployment: elsewhere ? "https://other.test" : "https://finite.test", fragment_org: orgId, fragment_person: personId, fragment_kind: kindOf },
      items: { object: "list", has_more: false, data: [{ id: `si_${id}`, quantity: 1, current_period_end: now + 30 * 86400, price: { id: "price_seat", lookup_key: "fragment_seat_always_on_month", unit_amount: 20000, currency: "usd", active: true } }] },
      ...(quiet ? { quiet } : {}), ...(refuses ? { refuses } : {}),
    });
    const pick0 = `cus_${hex(4)}`;
    const [elsewhere, quiet, refuses] = [chance(5), chance(20), chance(10)];
    both((v) => v.subscriptions.set(id, made()));
    return id;
  };
  const copyOf = (id) => {
    const x = vendors[0].subscriptions.get(id);
    if (!x) return { id, customer: "cus_none", status: "active", items: [["seat_always_on", "si_none", 1]], periodEnd: null, trialEnd: null, cancelAtEnd: false };
    return { id, customer: x.customer, status: x.status, items: [["seat_always_on", x.items.data[0].id, x.items.data[0].quantity]], periodEnd: x.items.data[0].current_period_end * 1000, trialEnd: x.trial_end ? x.trial_end * 1000 : null, cancelAtEnd: x.cancel_at_period_end };
  };
  const change = () => {
    const id = subscriptions().length ? pick(subscriptions()) : null;
    if (!id) return;
    const status = pick(["active", "past_due", "unpaid", "canceled", "trialing"]);
    const ends = chance(30);
    both((v) => {
      const x = v.subscriptions.get(id);
      x.status = status;
      x.cancel_at_period_end = ends;
    });
  };

  const verifier = "v".repeat(43);
  const CHALLENGE = createHash("sha256").update(verifier).digest("base64url");
  const REDIRECT = "https://claude.ai/api/mcp/auth_callback";

  const routes = {
    "/login/begin": () => ({ returnTo: pick(["/", "/f/notes--2222", "//evil.test", "https://evil.test/", "/a?b=c#d", "x".repeat(3000)]) }),
    "/login/exchange": () => {
      const n = below(6);
      const code = `code_${n}_${below(4)}`;
      const claims = { sid: `session_${n}`, auth_time: Math.floor(world.now / 1000) - pick([0, 10, 100000]) };
      const user = { id: `user_0${n}`, email: chance(80) ? THROUGH[n] : pick([EMAILS[n], THROUGH[n].toUpperCase(), ` ${THROUGH[n]}`]), email_verified: chance(93) };
      const said = chance(90) ? { status: 200, body: { user, access_token: chance(90) ? token(claims) : undefined, refresh_token: "r" } } : pick([{ status: 400, body: { error_description: "used" } }, { status: 500, body: {} }, { status: 200, body: { user: { id: "" } } }]);
      both((v) => v.codes.set(code, structuredClone(said)));
      return { state: one("state"), code: chance(97) ? code : "", clientId: "client_side", issuer: ISSUER, switching: chance(20) };
    },
    "/logout": () => (chance(15) ? { token: person().session } : { token: hex(64) }),
    "/session": () => ({ token: chance(80) ? person().session : one("token"), fragment: some(name(), 40), frame: chance(20) }),
    "/session/end": () => ({ site: some(one("token")), frame: some(one("token"), 20), fragment: name() }),
    "/session/forget": () => ({ fragment: name(), ended: some(life()) }),
    "/redeem/mint": () => ({ ...(chance(70) ? { token: person().session } : { key: key() }), fragment: name(), returnTo: pick(["/", "/x?y=z", "//evil"]), consent: pick(["remembered", "member", "given"]), embedder: some("https://finite.test", 20), inviteFirst: chance(20), life: some(life()) }),
    "/redeem": () => ({ redeem: one("redeem"), fragment: name(), framed: chance(20) }),
    "/view": () => ({ identity: some(chance(80) ? person().identity : one("npub")), by: by() }),
    "/resolve": () => ({ key: key() }),
    "/lookup": () => ({ who: pick([email(), key(), one("npub"), person().identity, "who"]) }),
    "/subject": () => ({ identity: person().identity, issuer: pick([ISSUER, ISSUER, "other"]) }),
    "/keys": () => { const k = hex(64); if (chance(90)) keys.push(k); return { identity: some(chance(70) ? person().identity : one("npub")), key: k, by: by() }; },
    "/check": () => ({ identity: some(person().identity), key: key(), by: by() }),
    "/revoke": () => ({ identity: some(chance(70) ? person().identity : one("npub")), key: chance(40) ? key() : hex(64), by: by() }),
    "/agents": () => { const k = hex(64); if (chance(80)) keys.push(k); return { owner: by(), key: k, fragment: some(name()) }; },
    "/agents/of": () => ({ person: person().identity }),
    "/agents/forget": () => ({ identity: one("npub"), fragment: name() }),
    "/held": () => ({ agent: one("npub"), held: some(pick(["viewer", "editor", "owner", "public"])), by: by() }),
    "/picture/set": () => ({ by: by(), sha: pick([hex(64), hex(64), "bad"]), mime: pick(["image/png", "image/jpeg", "text/html"]) }),
    "/picture/of": () => ({ identity: person().identity }),
    "/profiles": () => ({ ids: Array.from({ length: below(5) }, () => pick([person().identity, one("npub")])), emails_of: chance(50) ? [person().identity] : [] }),
    "/cli/begin": () => ({ key: chance(90) ? hex(64) : "bad", from: pick(["1.2.3.4", "::1", "5.6.7.8"]), asked: { atMs: world.now, place: some("Oslo, Norway"), agent: some("fragment-cli/1.2.3 (macOS)") } }),
    "/cli/code": () => ({ token: person().session, code: one("code") }),
    "/cli/add": () => ({ token: person().session, code: one("code") }),
    "/oauth/register": () => ({ name: pick(["Claude", "Cursor", "é".repeat(80), "", "a\nb"]), redirect_uris: pick([[REDIRECT], [REDIRECT, "http://127.0.0.1:1234/cb"], ["http://[::1]:1234/cb"], ["cursor://anysphere.cursor/cb"], [], ["javascript:x"]]), from: pick(["1.2.3.4", "9.9.9.9"]) }),
    "/oauth/client": () => ({ client_id: one("client_id") }),
    "/oauth/grant": () => ({ token: person().session, client_id: one("client_id"), redirect_uri: chance(90) ? REDIRECT : "https://evil.test/", challenge: CHALLENGE, write: chance(60) }),
    "/oauth/tokens": () => (chance(60) ? { grant: "code", code: one("code"), verifier: chance(90) ? verifier : "w".repeat(43), client_id: one("client_id"), redirect_uri: REDIRECT } : { grant: "refresh", refresh: one("refresh"), client_id: one("client_id") }),
    "/oauth/connected": () => ({ token: one("access", "access_token", "token") }),
    "/orgs/mine": () => ({ by: by() }),
    "/orgs/view": () => ({ by: some(by(), 70), org: some(org()) }),
    "/orgs/seats/add": () => ({ by: by(), email: email(), kind: kind() }),
    "/orgs/seats/remove": () => ({ by: by(), seat: one("seat", "id", "member") }),
    "/orgs/admins/add": () => ({ by: by(), email: email() }),
    "/orgs/admins/remove": () => ({ by: by(), member: one("member", "id") }),
    "/orgs/leave": () => ({ by: by() }),
    "/orgs/sleeps": () => ({ by: by(), sleeps: chance(50) }),
    "/orgs/sync": () => ({ person: person().identity }),
    "/orgs/offers/accept": () => ({ by: by(), offer: one("offer", "id") }),
    "/orgs/offers/decline": () => ({ by: by(), offer: one("offer", "id") }),
    "/orgs/comp": () => ({ by: operator(), comp: { email: email(), kind: kind(), org: some(org(), 40), ...(chance(40) ? { untilMs: soon() } : {}) } }),
    "/orgs/comp/end": () => ({ by: operator(), seat: one("seat", "id") }),
    "/orgs/comp/kind": () => ({ by: operator(), seat: one("seat", "id"), kind: kind() }),
    "/billing/checkout": () => ({ by: by(), kind: kind(), trial: some(one("code"), 30), until_ms: world.now + HOUR }),
    "/billing/pack": () => ({ by: by(), member: some(one("member", "id"), 30) }),
    "/billing/customer-of": () => ({ by: by() }),
    "/billing/checked-out": () => { const p = person(); const o = chance(60) ? org() : `org_${hex(8)}`; const id = subscribe(o, p.identity); return { session: `cs_${hex(6)}`, org: o, person: p.identity, kind: "seat_always_on", subscription: copyOf(id), ...(chance(20) ? { trial: one("attempt", "code") } : {}) }; },
    "/billing/subscription": () => { change(); const id = subscriptions().length ? pick(subscriptions()) : "sub_none"; const x = vendors[0].subscriptions.get(id); return { org: x && chance(92) ? x.metadata.fragment_org : org(), subscription: copyOf(id), at: some(Math.floor(world.now / 1000) - below(3)) }; },
    "/billing/orphan": () => ({ subscription: subscriptions().length ? pick(subscriptions()) : "sub_none", org: org() }),
    "/billing/trial-end": () => ({ operator: operator(), org: org(), set: { trialEnd: soon() } }),
    "/trials/new": () => ({ by: operator(), code: { name: pick(["Camp", " Büro ", "", "\u00a0nb\u3000"]), ...(chance(70) ? { kind: kind() } : {}), days: pick([1, 14, 30, 0, 731]), capacity: pick([1, 2, 50, 0]), ...(chance(40) ? { expiresAt: soon() } : {}), ...(chance(40) ? { code: pick(["CAMP-2222", "camp 3333", "bad!", "ABCDEFGH23"]) } : {}) } }),
    "/trials/list": () => ({}),
    "/trials/get": () => ({ id: one("id") }),
    "/trials/change": () => ({ by: operator(), id: one("id"), change: { revision: pick([0, 1, 1, 1, 2, 3]), ...(chance(50) ? { capacity: pick([1, 5, 100]) } : {}), ...(chance(40) ? { active: chance(50) } : {}), ...(chance(30) ? { code: pick(["CAMP-4444", "NEWCODE99"]) } : {}), ...(chance(30) ? { expiresAt: soon() } : {}) } }),
    "/trials/release": () => ({ person: person().identity, attempt: one("attempt", "hold", "id") }),
    "/content/view": () => ({ by: some(by(), 80), org: org(), before: some(below(20)) }),
    "/content/payer": () => ({ operator: operator(), org: org(), person: person().identity, request: hex(16) }),
    "/content/offer": () => ({ by: some(by(), 60), operator: some(operator(), 50), org: org(), email: email(), request: pick([hex(16), "same-request-1", ""]) }),
    "/content/offers": () => ({ by: by() }),
    "/content/answer": () => ({ by: by(), org: org(), offer: one("offer", "id"), answer: pick(["accepted", "accepted", "declined"]) }),
    "/content/withdraw": () => ({ by: by(), org: org(), offer: one("offer", "id") }),
    "/content/step-down": () => ({ by: by(), org: org(), person: person().identity }),
    "/content/invoiced": () => ({ operator: operator(), org: org(), set: { id: hex(16), invoiced: chance(60), ...(chance(50) ? { seats: below(10) } : {}) } }),
    "/invite": () => ({ email: chance(92) ? pick(EMAILS) : email(), fragment: name(), sharer: person().identity, role: pick(["viewer", "editor", "owner"]), title: pick(TITLES), expiresAt: soon() }),
    "/invites/waiting": () => ({ by: by(), acting_for: some(person().identity, 15) }),
    "/invites/answer": () => ({ by: by(), acting_for: some(person().identity, 10), fragment: name(), yes: chance(60) }),
    "/invites/at-site": () => ({ token: person().session, fragment: name() }),
    "/invites/notices": () => ({ person: person().identity, ...(chance(50) ? { changelog: "2030-12-24" } : {}) }),
    "/invites/forget": () => ({ email: some(pick(EMAILS), 80), fragment: name(), life: some(life(), 40) }),
    "/asks/ask": () => ({ by: by(), fragment: name(), life: life(), owner: person().identity, title: pick(TITLES) }),
    "/asks/dismiss": () => ({ by: by(), acting_for: some(person().identity, 10), fragment: name(), requester: chance(70) ? person().identity : one("requester", "npub") }),
    "/announcements/new": () => ({ by: operator(), announcement: { title: pick(["Hello", "", "é".repeat(90)]), ...(chance(50) ? { text: "Read **this**" } : {}), audience: pick(["all", "seats", "guests"]), level: pick(["info", "warn"]), quiet: chance(50), ...(chance(30) ? { actionLabel: "Open", actionOpen: pick(["/settings", "https://evil.test", "//x"]) } : {}), ...(chance(40) ? { expiresAt: soon() } : {}) } }),
    "/announcements/list": () => ({}),
    "/announcements/retract": () => ({ by: operator(), id: one("id") }),
    "/allowlist/add": () => ({ by: operator(), email: email(), ...(chance(50) ? { note: pick(["a guest", "", "n".repeat(600)]) } : {}) }),
    "/allowlist/list": () => ({}),
    "/allowlist/remove": () => ({ by: operator(), email: email() }),
    "/admin/note": () => ({ by: operator(), action: pick(["ledger-grant", "wake", "comp"]), target: person().identity, detail: pick(["did it", "é".repeat(600), "a\u0000b"]), ...(chance(40) ? { request: pick(["r1", "r2", hex(8)]) } : {}) }),
    "/admin/rows": () => ({ reads: Array.from({ length: 1 + below(4) }, () => pick([
      { read: "people", binds: [""] }, { read: "people-like", binds: ["", "%a%"] }, { read: "person", binds: [person().identity] }, { read: "newest", binds: [world.now - 24 * HOUR] },
      { read: "first-agents", binds: [world.now - 24 * HOUR] }, { read: "signups", binds: [world.now - 24 * HOUR, world.now - 48 * HOUR] }, { read: "orgs", binds: [""] }, { read: "billing", binds: [] },
      { read: "failing", binds: [] }, { read: "owners", binds: [] }, { read: "log", binds: [1000000] }, { read: "nothing", binds: [] }, { read: "log", binds: [1.5] }, { read: "log", binds: [[]] }, { read: "people", binds: [] },
    ])) }),
    "/address/claim": () => ({ address: { label: pick(["ada", "bob", "x", "Bad Label", "www"]), fragment: name(), npub: life() } }),
    "/address/of": () => (chance(50) ? { by: "label", label: pick(["ada", "bob", "x"]) } : { by: "fragment", fragment: name(), npub: life() }),
    "/places/pair/begin": () => ({ token: person().session, origin: pick(["https://home.test", "http://home.test", "https://home.test/x", "https://other.test"]), key: chance(90) ? hex(64) : key() }),
    "/places/pair": () => ({ key: chance(60) ? one("key") : hex(64), ticket: one("ticket") }),
    "/places/watch/mint": () => ({ key: key() }),
    "/places/watch/redeem": () => ({ ticket: one("ticket"), origin: pick(["https://home.test", "https://other.test"]) }),
    "/places/key": () => ({ place: pick(["https://finite.chat", "https://other.test", "bad"]), forget: some(one("pubkey", "npub", "key"), 20) }),
    "/places/key/paired": () => ({ place: "https://finite.chat", pubkey: one("pubkey", "npub") }),
    "/connection/begin": () => ({ session: person().session, provider: provider(), intent: pick(["connect", "connect", "add", { reconnect: `data_installation_user_0${below(6)}_${below(3)}` }]), access: pick(["read", "write"]) }),
    "/connection/finish": () => {
      const n = below(6);
      const code = `grant_${below(12)}`;
      const said = chance(88)
        ? { status: 200, body: { access_token: `at_${n}`, refresh_token: some(`rt_${n}`) ?? undefined, expires_in: pick([3600, undefined]), token_type: "Bearer", scope: pick(["openid mail.read", "openid mail.read mail.send", "openid files.read", "openid", undefined]), id_token: chance(80) ? token({ sub: `acct_${n}`, aud: pick(["sample-client", "single-client", ["sample-client"]]), email: EMAILS[n], email_verified: pick([true, false, "false", undefined]) }) : undefined } }
        : pick([{ status: 400, body: {} }, { status: 500, body: {} }, { status: 200, body: { token_type: "Bearer" } }]);
      both((v) => v.grants.set(code, structuredClone(said)));
      const p = person();
      return { state: one("connection_state", "state"), session: p.session, provider: provider(), code: some(code, 95) };
    },
    "/connection/fence": () => ({ identity: person().identity, issuer: ISSUER, provider: provider(), lasting: pick(["provider", { account: `data_installation_user_0${below(6)}_${below(3)}` }, "nothing"]), account: some(`data_installation_user_0${below(6)}_0`, 40) }),
    "/connection/fenced": () => ({ issuer: ISSUER, subject: `user_0${below(6)}` }),
    "/connection/disconnected": () => ({ identity: person().identity, issuer: ISSUER, provider: provider(), account: `data_installation_user_0${below(6)}_${below(3)}` }),
    "/connection/account-pref": () => ({ issuer: ISSUER, subject: `user_0${below(6)}`, provider: provider(), account: `data_installation_user_0${below(6)}_${below(2)}`, nickname: pick([{ op: "keep" }, { op: "clear" }, { op: "set", value: pick(["Work", "Büro", " ", "w".repeat(100)]) }]), default: pick([null, true, false]) }),
    "/wipe/look": () => ({ person: chance(80) ? person().identity : one("npub") }),
    "/wipe/begin": () => (chance(15) ? { identity: person().identity, by: operator() } : { identity: one("identity"), by: operator() }),
    "/wipe/step": () => ({ identity: person().identity, step: pick(["computer", "fragments", "memberships", "cleanup", "ledger", "lists", "pictures", "billing", "connections", "registry"]) }),
    "/wipe/billing": () => ({ identity: person().identity }),
    "/wipe/connections": () => ({ identity: person().identity, issuer: ISSUER }),
    "/wipe/revoke-noted": () => ({ identity: person().identity, provider: provider(), account: `data_installation_user_0${below(6)}_0`, ...(chance(50) ? { ended: world.now } : {}) }),
    "/test": () => pick([
      () => ({ e2eSignIn: { email: email(), paidCalls: below(3) } }), () => ({ e2ePeople: { ...(chance(50) ? { after: EMAILS[2] } : {}) } }), () => ({ e2eIs: person().identity }), () => "calls", () => "schema",
      () => ({ downFor: { path: pick(["/resolve", "/orgs/mine"]), times: 1 } }), () => ({ skewFor: { path: pick(["/resolve", "/session"]), times: 1 } }), () => ({ signins: "count" }), () => ({ signins: "sweep" }), () => ({ signins: "expire" }),
      () => ({ signins: { expireSession: person().session } }), () => ({ signins: { expireConnection: one("state") } }), () => ({ signins: { unfenceConnection: { email: pick(EMAILS), provider: provider() } } }), () => ({ signins: "forgetUncertainImports" }),
      () => ({ compEnds: one("seat", "id") }), () => ({ failWipeRows: 1 }), () => ({ vaultBinds: some(person().identity) }), () => ({ signins: { asBeforeLives: person().identity } }), () => ({ nothing: 1 }),
    ])(),
  };

  // the same routes, their arguments drawn from the rows the Registry holds,
  // so that most of them get past their first refusals. Each answers none
  // when there is no such row.
  let tables = {};
  const all = (name) => (tables[name] ??= (held[name] ?? []).map((r) => JSON.parse(r)));
  let held = {};
  const row = (name, f = () => true) => { const rows = all(name).filter(f); return rows.length ? pick(rows) : null; };
  const as = (identity) => { const live = people.filter((p) => p.identity === identity); return live.length && chance(50) ? { session: live[live.length - 1].session } : { identity }; };
  const at = (address) => row("subjects", (x) => x.email === address)?.identity;
  const latest = () => (people.length ? people[people.length - 1 - below(Math.min(3, people.length))] : person());
  const admin = (o) => row("org_members", (m) => m.org === o && m.admin === 1 && m.person)?.person ?? person().identity;
  const paying = () => row("orgs", (o) => o.subscription);
  const aware = {
    "/login/exchange": () => { const state = states.pop(); return state && { ...routes["/login/exchange"](), state }; },
    "/session": () => ({ token: chance(50) ? latest().session : one("site"), fragment: some(name(), 60), frame: chance(20) }),
    "/session/end": () => ({ site: some(one("site"), 80), frame: some(one("site"), 20), fragment: name() }),
    "/redeem/mint": () => { const life_ = life(); return { token: latest().session, fragment: name(), returnTo: "/x?y=z", ...pick([{ consent: "given", life: life_ }, { consent: "member", life: life_ }, { consent: "remembered", life: null }]), embedder: some("https://finite.test", 20), inviteFirst: chance(30) }; },
    "/redeem": () => { const r = redeems.pop(); return r && { redeem: r.redeem, fragment: r.fragment, framed: chance(10) }; },
    "/keys": () => { const k = hex(64); keys.push(k); const p = person().identity; return { identity: some(p), key: k, by: as(p) }; },
    "/check": () => { const k = row("keys", (x) => x.revoked_at === null); return k && { identity: some(k.identity), key: k.key, by: as(k.identity) }; },
    "/revoke": () => { const k = row("keys", (x) => x.revoked_at === null); if (!k) return null; const owner = row("identities", (i) => i.id === k.identity)?.owner; return { identity: k.identity, key: k.key, by: as(owner ?? k.identity) }; },
    "/held": () => { const a = row("identities", (i) => i.kind === "agent" && i.owner); return a && { agent: a.id, held: some(pick(["viewer", "editor"])), by: as(a.owner) }; },
    "/agents/forget": () => { const a = row("agent_fragments"); return a && { identity: a.identity, fragment: a.fragment }; },
    "/cli/code": () => { const c = codes[codes.length - 1]; return c && { token: latest().session, code: c }; },
    "/cli/add": () => { const c = codes.pop(); return c && { token: latest().session, code: pick([c, c.toLowerCase(), `${c.slice(0, 4)}-${c.slice(4)}`]) }; },
    "/oauth/grant": () => { const c = row("oauth_clients"); return c && { token: latest().session, client_id: c.id, redirect_uri: pick(JSON.parse(c.redirect_uris)), challenge: CHALLENGE, write: chance(60) }; },
    "/oauth/tokens": () => {
      const g = grants.length && (chance(40) || !refreshes.length) ? pick(grants.slice(-3)) : null;
      if (g) return { grant: "code", code: g.code, verifier, client_id: g.client_id, redirect_uri: g.redirect_uri };
      const r = refreshes.length ? pick(refreshes.slice(-4)) : null;
      return r && { grant: "refresh", refresh: r.refresh, client_id: r.client_id };
    },
    "/oauth/connected": () => { const r = refreshes.length ? pick(refreshes.slice(-4)) : null; return r && { token: r.access }; },
    "/orgs/seats/add": () => { const m = row("org_members", (x) => x.admin === 1 && x.person); return m && { by: as(m.person), email: email(), kind: kind() }; },
    "/orgs/seats/remove": () => { const m = row("org_members"); return m && { by: as(admin(m.org)), seat: m.id }; },
    "/orgs/admins/add": () => { const m = row("org_members", (x) => x.person); return m && { by: as(admin(m.org)), email: m.email }; },
    "/orgs/admins/remove": () => { const m = row("org_members", (x) => x.admin === 1); return m && { by: as(admin(m.org)), member: m.id }; },
    "/orgs/leave": () => { const m = row("org_members", (x) => x.person && (x.admin === 0 || chance(20))); return m && { by: as(m.person) }; },
    "/orgs/view": () => { const m = row("org_members", (x) => x.person); return m && { by: some(as(m.person), 80), org: some(m.org) }; },
    "/orgs/sleeps": () => { const m = row("org_members", (x) => x.person && x.seat); return m && { by: as(m.person), sleeps: chance(50) }; },
    "/orgs/offers/accept": () => { const m = row("org_members", (x) => !x.person); return m && { by: as(at(m.email) ?? person().identity), offer: m.id }; },
    "/orgs/offers/decline": () => { const m = row("org_members", (x) => !x.person); return m && { by: as(at(m.email) ?? person().identity), offer: m.id }; },
    "/orgs/comp/end": () => { const m = row("org_members", (x) => x.seat && x.comped === 1); return m && { by: operator(), seat: m.id }; },
    "/orgs/comp/kind": () => { const m = row("org_members", (x) => x.seat); return m && { by: operator(), seat: m.id, kind: kind() }; },
    "/billing/checkout": () => { const m = row("org_members", (x) => x.person); const t = row("trial_codes"); return m && { by: as(m.person), kind: kind(), trial: t && some(t.code, 60), until_ms: world.now + HOUR }; },
    "/billing/pack": () => { const m = row("org_members"); return m && { by: as(admin(m.org)), member: some(m.id, 60) }; },
    "/billing/customer-of": () => { const o = row("org_payers"); return o && { by: as(o.person) }; },
    "/billing/checked-out": () => {
      const m = row("org_members", (x) => x.person && x.admin === 1); if (!m) return null;
      const id = subscribe(m.org, m.person); const u = row("trial_uses");
      return { session: `cs_${hex(6)}`, org: m.org, person: m.person, kind: "seat_always_on", subscription: copyOf(id), ...(u?.attempts && chance(50) ? { trial: Object.keys(JSON.parse(u.attempts))[0] ?? u.code } : {}) };
    },
    "/billing/subscription": () => { change(); const o = paying(); return o && { org: o.id, subscription: copyOf(o.subscription), at: some(Math.floor(world.now / 1000) - below(3)) }; },
    "/billing/orphan": () => { const o = paying(); return o && { subscription: chance(50) ? o.subscription : (subscriptions().length ? pick(subscriptions()) : "sub_none"), org: o.id }; },
    "/billing/trial-end": () => { const o = paying(); return o && { operator: operator(), org: o.id, set: { trialEnd: soon() } }; },
    "/trials/get": () => { const t = row("trial_codes"); return t && { id: t.id }; },
    "/trials/change": () => { const t = row("trial_codes"); return t && { ...routes["/trials/change"](), id: t.id, change: { revision: t.revision, ...(chance(50) ? { capacity: pick([1, 5, 100]) } : { active: chance(70) }), ...(chance(20) ? { code: `CAMP-${1000 + below(9000)}`.replace(/[01]/g, "2") } : {}), ...(chance(30) ? { expiresAt: soon() } : {}) } }; },
    "/trials/release": () => { const u = row("trial_uses"); return u && { person: u.person, attempt: u.attempts ? (Object.keys(JSON.parse(u.attempts))[0] ?? "none") : "none" }; },
    "/content/view": () => { const o = row("orgs"); return o && { by: some(as(admin(o.id)), 60), org: o.id, before: some(1 + below(60), 30) }; },
    "/content/payer": () => { const o = paying() ?? row("orgs"); return o && { operator: operator(), org: o.id, person: admin(o.id), request: hex(16) }; },
    "/content/offer": () => { const o = row("orgs"); return o && { by: some(as(row("org_content", (x) => x.org === o.id)?.person ?? admin(o.id)), 60), operator: some("npub1operator", 50), org: o.id, email: email(), request: hex(16) }; },
    "/content/offers": () => { const o = row("org_content_offers"); return o && { by: as(at(o.email) ?? person().identity) }; },
    "/content/answer": () => { const o = row("org_content_offers", (x) => x.answer === null || chance(10)); return o && { by: as(at(o.email) ?? person().identity), org: o.org, offer: o.id, answer: pick(["accepted", "accepted", "declined"]) }; },
    "/content/withdraw": () => { const o = row("org_content_offers", (x) => x.answer === null || chance(10)); return o && { by: as(row("org_content", (x) => x.org === o.org && x.admin === 1)?.person ?? admin(o.org)), org: o.org, offer: o.id }; },
    "/content/step-down": () => { const c = row("org_content", (x) => x.admin === 1 || chance(10)); return c && { by: as(chance(70) ? c.person : admin(c.org)), org: c.org, person: c.person }; },
    "/content/invoiced": () => { const o = row("orgs"); return o && { operator: operator(), org: o.id, set: { id: hex(16), invoiced: chance(70), ...(chance(50) ? { seats: 1 + below(10) } : {}) } }; },
    "/invite": () => ({ email: pick(EMAILS), fragment: name(), sharer: person().identity, role: pick(["viewer", "editor"]), title: pick(TITLES), expiresAt: world.now + 30 * 24 * HOUR }),
    "/invites/waiting": () => { const i = row("invites_waiting"); const who = i && at(i.email); return who && { by: as(who), acting_for: null }; },
    "/invites/answer": () => { const i = row("invites_waiting"); const who = i && at(i.email); return who && { by: as(who), acting_for: null, fragment: i.fragment, yes: chance(60) }; },
    "/invites/at-site": () => (sites.length ? pick(sites.slice(-4)) : null),
    "/invites/notices": () => { const i = row("invites_waiting"); const who = (i && at(i.email)) ?? row("access_asks")?.owner; return who && { person: who, ...(chance(50) ? { changelog: "2030-12-24" } : {}) }; },
    "/asks/dismiss": () => { const a = row("access_asks"); return a && { by: as(a.owner), acting_for: null, fragment: a.fragment, requester: a.requester }; },
    "/announcements/retract": () => { const a = row("announcements"); return a && { by: operator(), id: a.id }; },
    "/address/of": () => { const a = row("public_addresses"); return a && (chance(50) ? { by: "label", label: a.label } : { by: "fragment", fragment: a.fragment, npub: a.npub }); },
    "/places/pair/begin": () => ({ token: latest().session, origin: pick(["https://home.test", "https://other.test"]), key: hex(64) }),
    "/places/pair": () => { const p = pairs.pop(); return p && { key: p.key, ticket: p.ticket }; },
    "/places/watch/mint": () => { const k = placed.length && pick(placed.slice(-3)); return k && { key: k.key }; },
    "/places/watch/redeem": () => { const w = watches.pop(); return w && { ticket: w.ticket, origin: placed.find((x) => x.key === w.key)?.origin ?? "https://home.test" }; },
    "/places/key/paired": () => { const p = row("place_keys"); return p && { place: p.place, pubkey: p.pubkey }; },
    "/connection/begin": () => { const s = signed(); return s && { ...routes["/connection/begin"](), session: s.session }; },
    "/connection/finish": () => { const c = begun.pop(); return c && { ...routes["/connection/finish"](), ...c }; },
    "/connection/fence": () => { const x = row("subjects"); return x && { ...routes["/connection/fence"](), identity: x.identity }; },
    "/connection/fenced": () => { const x = row("connection_fences") ?? row("connection_account_fences"); return x && { issuer: x.issuer, subject: x.subject }; },
    "/wipe/begin": () => (all("wipes").length < 3 ? { identity: person().identity, by: "npub1operator" } : null),
    "/wipe/step": () => { const w = row("wipes", (x) => x.finished_at === null); return w && { identity: w.identity, step: STEPS[Math.max(0, Math.min(9, w.done + (chance(90) ? 0 : below(3) - 1)))] }; },
    "/wipe/billing": () => { const w = row("wipes", (x) => x.done === 7 || chance(10)); return w && { identity: w.identity }; },
    "/wipe/connections": () => { const w = row("wipes", (x) => x.done === 8 || chance(10)); return w && { identity: w.identity, issuer: ISSUER }; },
    "/wipe/revoke-noted": () => { const w = row("wipe_revokes"); return w && { identity: w.identity, provider: w.provider, account: w.account, ...(chance(50) ? { ended: world.now } : {}) }; },
    "/test": () => { const m = row("org_members", (x) => x.comped === 1); return pick([m && { compEnds: m.id }, { signins: { expireSession: latest().session } }, { downFor: { path: pick(Object.keys(routes)), times: 1 } }, routes["/test"]()]); },
  };
  const STEPS = ["computer", "fragments", "memberships", "cleanup", "ledger", "lists", "pictures", "billing", "connections", "registry"];
  const redeems = [], grants = [], refreshes = [], pairs = [], watches = [], sites = [];
  const states = [], codes = [], placed = [], begun = [];
  // someone who signed in through WorkOS, and may connect an account
  const signed = () => { const through = people.filter((p) => p.workos); return through.length ? pick(through.slice(-4)) : null; };
  const take = (path, body, v) => {
    if (!v || typeof v !== "object") return;
    if (path === "/redeem/mint" && v.redeem) redeems.push({ redeem: v.redeem, fragment: body.fragment });
    if (path === "/redeem" && v.token) { sites.push({ token: v.token, fragment: body.fragment }); keep("site", v.token); }
    if (path === "/oauth/grant" && v.code) grants.push({ code: v.code, client_id: body.client_id, redirect_uri: body.redirect_uri });
    if (path === "/oauth/tokens" && v.refresh) refreshes.push({ refresh: v.refresh, access: v.access, client_id: body.client_id });
    if (path === "/places/pair/begin" && v.ticket) pairs.push({ ticket: v.ticket, key: body.key, origin: body.origin });
    if (path === "/places/pair") { const p = v && known(`paired ${body.key}`); placed.push({ key: body.key, origin: p?.[0] ?? "https://home.test" }); }
    if (path === "/login/begin" && v.state) states.push(v.state);
    if (path === "/cli/begin" && v.code) codes.push(v.code);
    if (path === "/connection/begin" && v.state) begun.push({ state: v.state, session: body.session, provider: body.provider });
    if (path === "/places/watch/mint" && v.ticket) watches.push({ ticket: v.ticket, key: body.key });
  };

  const sent = function* (path, body) {
    world.now += pick([1, 7, 1000, 1000, 60_000, chance(5) ? HOUR : 5, chance(1) ? 26 * HOUR : 5]);
    const a = yield { path, body };
    if (a.held) { held = a.held.tables; tables = {}; }
    if (a.status === 200) {
      let v = null;
      try { v = JSON.parse(a.text); } catch {}
      if (path === "/places/pair/begin") keep(`paired ${body.key}`, body.origin);
      take(path, body, v ?? {});
      learn(v, "answer");
      if (path === "/test" && v?.token && v?.identity) {
        const p = { email: body.e2eSignIn.email, identity: v.identity.id ?? v.identity, session: v.token };
        people.push(p);
        if (people.length > 14) people.shift();
        keep("identity", p.identity);
      }
      if (path === "/login/exchange") {
        const signed = v?.signedIn ?? v;
        const [session, id] = [signed?.token, row("subjects", (x) => x.subject === `user_0${body.code.split("_")[1]}`)?.identity];
        if (session && id) { people.push({ email: "", identity: id, session, workos: true }); if (people.length > 18) people.shift(); }
      }
      if (path === "/connection/begin" && v) for (const x of Object.values(v)) if (typeof x === "string") { const st = /[?&]state=([^&]+)/.exec(x); if (st) keep("connection_state", decodeURIComponent(st[1])); }
      if (path === "/login/begin" && typeof v === "object" && v) for (const x of Object.values(v)) if (typeof x === "string" && x.length > 20) keep("state", x);
    }
    return a;
  };

  // the first key made draws 16 bytes more on Blood's side (its maps' seed)
  yield { path: "/login/exchange", body: { state: "s", code: "none", clientId: "c", issuer: "i", switching: false }, once: true };
  // everyone signs in first
  for (const e of EMAILS) yield* sent("/test", { e2eSignIn: { email: e, paidCalls: 0 } });
  const then = {
    "/login/begin": "/login/exchange", "/cli/begin": "/cli/code", "/cli/code": "/cli/add", "/redeem/mint": "/redeem", "/oauth/register": "/oauth/grant", "/oauth/grant": "/oauth/tokens", "/oauth/tokens": "/oauth/connected",
    "/places/pair/begin": "/places/pair", "/places/pair": "/places/watch/mint", "/places/watch/mint": "/places/watch/redeem", "/connection/begin": "/connection/finish", "/connection/finish": "/connection/account-pref",
    "/wipe/begin": "/wipe/step", "/wipe/step": "/wipe/step", "/invite": "/invites/answer", "/asks/ask": "/asks/dismiss", "/content/offer": "/content/answer", "/orgs/seats/add": "/orgs/offers/accept",
  };
  const through = function* () {
    yield* sent("/login/begin", { returnTo: "/" });
    yield* sent("/login/exchange", { ...(aware["/login/exchange"]() ?? routes["/login/exchange"]()), switching: false });
  };
  for (let n = 0; n < 5; n++) yield* through();
  const paths = Object.keys(routes).filter((p) => !only || p.startsWith(only));
  const heavy = ["/login/begin", "/login/exchange", "/orgs/comp", "/orgs/seats/add", "/billing/checked-out", "/content/offer", "/content/answer", "/connection/begin", "/connection/finish", "/trials/new", "/billing/checkout", "/orgs/view", "/oauth/grant", "/oauth/tokens", "/cli/begin", "/cli/add", "/billing/subscription", "/wipe/step", "/redeem/mint", "/redeem"].filter((p) => paths.includes(p));
  for (;;) {
    if (chance(4)) {
      if (chance(10)) both((v) => { v.down = v.down ? null : "stripe.test"; });
      world.now += pick([0, 0, 60_000, HOUR, 25 * HOUR]);
      yield { wake: true };
      continue;
    }
    if (chance(3)) yield* through();
    if (chance(4)) yield* sent("/test", { e2eSignIn: { email: pick(EMAILS), paidCalls: 0 } });
    const path = heavy.length && chance(35) ? pick(heavy) : pick(paths);
    const a = yield* sent(path, (aware[path] && chance(70) ? aware[path]() : null) ?? routes[path]());
    // what comes after it, at once
    for (let [at, last] = [then[path], a]; at && last.status === 200 && chance(80); at = then[at]) last = yield* sent(at, aware[at]?.() ?? routes[at]());
  }
}
