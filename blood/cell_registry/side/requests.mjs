// The requests pages.mjs makes: the operators' routes and the pages of
// orgs, billing, places and OAuth, each asked by an operator, another person,
// a key, or no one, with arguments drawn from the rows the Registry holds or,
// now and then, wrong on purpose.
import { createHash, createHmac } from "node:crypto";
import { OPERATOR, SECRETS } from "./config.mjs";
import { Signer } from "./signer.mjs";

const HOUR = 3600_000;
const AT = "https://finite.test";

export function* requests({ seed, world, only, vendors }) {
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

  const EMAILS = ["ada", "bob", "cy", "dee", "eve", "fay"].map((n) => `${n}@e2e.test`);
  const people = []; // { email, identity, session }, ada the operator
  const operator = new Signer("3".padStart(64, "0"));
  const other = new Signer("5".padStart(64, "0")); // bob's
  const stranger = new Signer("7".padStart(64, "0"));
  const place = new Signer(chance(50) ? "9".padStart(64, "0") : "b".padStart(64, "0")); // the key of ada's place
  const refreshes = []; // { client, token }

  let held = {};
  let registryId = hex(64);
  let tables = {};
  const all = (name) => (tables[name] ??= (held[name] ?? []).map((r) => JSON.parse(r)));
  const row = (name, f = () => true) => { const rows = all(name).filter(f); return rows.length ? pick(rows) : null; };
  const person = () => pick(people);
  const email = () => (chance(90) ? pick(EMAILS) : pick([" Ada@E2E.TEST ", "no address", "", "new@people.test", "é@e2e.test"]));
  const kind = () => pick(["seat", "seat_always_on", "seat_always_on", "none"]);
  const soon = () => world.now + pick([-HOUR, HOUR, 24 * HOUR, 30 * 24 * HOUR, 400 * 24 * HOUR]);
  const some = (v, percent = 50) => (chance(percent) ? v : undefined);
  const org = () => (chance(90) ? row("orgs")?.id : null) ?? pick(["org-none", "me", hex(8)]);
  const known = (identity) => people.find((p) => p.identity === identity);
  // someone who may: an org's admin with that org, or a person offered something
  const chief = () => { const m = row("org_members", (x) => x.admin && x.person); return m && chance(88) ? { org: m.org, who: known(m.person) } : { org: org(), who: undefined }; };
  const keeper = () => { const c = row("org_content", (x) => x.admin); return c && chance(88) ? { org: c.org, who: known(c.person), person: c.person } : { ...chief(), person: person().identity }; };
  const theirs = (o, f) => row("org_members", (m) => m.org === o && f(m))?.id ?? member();
  const member = (f) => row("org_members", f)?.id ?? "mem-none";
  const query = (o) => { const q = new URLSearchParams(Object.entries(o).filter(([, v]) => v !== undefined)).toString(); return q ? `?${q}` : ""; };

  const signedIn = (p, method, url, body) => ({ cookie: `__Host-fragment_session=${p.session}`, "x-fragment-shell": "1", "sec-fetch-site": "same-origin", ...(method === "GET" || method === "HEAD" ? {} : { origin: AT }), ...(body ? { "content-type": "application/json" } : {}) });
  // who asks, as what: most often one who may
  const asks = (whom, method, url, body) => {
    const n = below(100);
    if (n < 45 || (whom && whom !== people[0] && whom !== people[1] && n < 85)) return signedIn(whom ?? person(), method, url, body);
    if (n < 80) return { authorization: (whom === people[1] ? other : operator).header(method, url, body, world.now + (chance(3) ? 3 * HOUR : 0)) };
    if (n < 86) return { authorization: other.header(method, url, body, world.now) };
    if (n < 90) return { authorization: stranger.header(method, url, body, world.now) };
    if (n < 93) return signedIn({ session: hex(64) }, method, url, body);
    if (n < 95) return { ...signedIn(person(), method, url, body), "sec-fetch-site": "same-site" };
    if (n < 97) return { authorization: "Nostr bm90IGFuIGV2ZW50" };
    return signedIn(person(), method, url, body);
  };
  const ask = function* (as, method, path, value, whom) {
    const url = AT + path;
    const body = value === undefined ? null : typeof value === "string" ? value : JSON.stringify(value);
    return yield { as: `${method} ${as}`, method, url, headers: asks(whom, method, url, body), body };
  };

  const subscribe = (orgId, personId) => {
    const id = `sub_${hex(6)}`;
    const now = Math.floor(world.now / 1000);
    const status = pick(["active", "trialing", "trialing", "past_due"]);
    const customer = `cus_${hex(4)}`;
    const made = () => ({ id, object: "subscription", status, customer, cancel_at_period_end: false, trial_end: status === "trialing" ? now + 14 * 86400 : null,
      metadata: { fragment_deployment: AT, fragment_org: orgId, fragment_person: personId, fragment_kind: "seat_always_on" },
      items: { object: "list", has_more: false, data: [{ id: `si_${id}`, quantity: 1, current_period_end: now + 30 * 86400, price: { id: "price_seat", lookup_key: "fragment_seat_always_on_month", unit_amount: 20000, currency: "usd", active: true } }] } });
    both((v) => v.subscriptions.set(id, made()));
    const x = made();
    return { id, customer, status, items: [["seat_always_on", x.items.data[0].id, 1]], periodEnd: x.items.data[0].current_period_end * 1000, trialEnd: x.trial_end ? x.trial_end * 1000 : null, cancelAtEnd: false };
  };
  const stripe = function* (object, type) {
    const body = JSON.stringify({ id: `evt_${hex(8)}`, type, created: Math.floor(world.now / 1000), data: { object } });
    const t = Math.floor(world.now / 1000) - pick([0, 0, 0, 0, 5, 4000]);
    const v1 = createHmac("sha256", chance(95) ? SECRETS.STRIPE_WEBHOOK : "other").update(`${t}.${body}`).digest("hex");
    return yield { as: "POST /api/stripe/webhook", method: "POST", url: `${AT}/api/stripe/webhook`, headers: { "stripe-signature": pick([`t=${t},v1=${v1}`, `t=${t},v1=${v1}`, `t=${t},v1=${"0".repeat(64)},v1=${v1}`, chance(20) ? "nonsense" : `t=${t},v1=${v1}`]) }, body };
  };

  const token = function* (form) { return yield { as: "POST /oauth/token", method: "POST", url: `${AT}/oauth/token`, headers: { "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams(form).toString() }; };

  const a = "/api/admin";
  const ada = () => people[0];
  const routes = {
    "admin": function* () { yield { as: "GET /admin", method: "GET", url: `${AT}/admin`, headers: { cookie: `__Host-fragment_session=${chance(60) ? ada().session : pick([person().session, hex(64)])}` }, body: null }; },
    "admin/healthz": function* () { yield { as: "GET /healthz/admin", method: "GET", url: `${AT}/healthz/admin`, headers: {}, body: null }; },
    "admin/health": () => ask(`${a}/health`, "GET", `${a}/health`, undefined, ada()),
    "admin/seats/add": () => ask(`${a}/seats`, "POST", `${a}/seats`, chance(95) ? { email: email(), kind: kind(), ...(chance(40) ? { org: org() } : {}), ...(chance(30) ? { untilMs: soon() } : {}) } : pick(["", "{", "[]", '{"email":1}', '{"email":"a@b.c","kind":"seat","more":1}']), ada()),
    "admin/seats/kind": () => ask(`${a}/seats/{seat}`, "PATCH", `${a}/seats/${member((m) => m.seat)}`, { kind: kind() }, ada()),
    "admin/seats/end": () => ask(`${a}/seats/{seat}`, "DELETE", `${a}/seats/${member((m) => m.comped)}`, undefined, ada()),
    "admin/orgs": () => ask(`${a}/orgs`, "GET", `${a}/orgs${query({ after: some(org(), 40) })}`, undefined, ada()),
    "admin/org": () => { const o = org(); return ask(`${a}/orgs/{org}`, "GET", `${a}/orgs/${o}`, undefined, ada()); },
    "admin/people": () => ask(`${a}/people`, "GET", `${a}/people${query({ q: some(pick(["a", "e2e", "100%_", "", "é"])), after: some(person().identity, 30) })}`, undefined, ada()),
    "admin/person": () => ask(`${a}/people/{person}`, "GET", `${a}/people/${chance(90) ? person().identity : "nobody"}`, undefined, ada()),
    "admin/reach": () => ask(`${a}/people/{person}/reach`, "GET", `${a}/people/${chance(90) ? person().identity : "nobody"}/reach`, undefined, ada()),
    "admin/image": () => ask(`${a}/people/{person}/computer/image`, "PUT", `${a}/people/${person().identity}/computer/image`, pick([{ image: "stub" }, { image: "" }, { image: 3 }, {}]), ada()),
    "admin/start-from": () => ask(`${a}/people/{person}/computer/start-from`, "POST", `${a}/people/${person().identity}/computer/start-from`, pick([{ save: 1 }, { save: -1 }, {}]), ada()),
    "admin/log": () => ask(`${a}/log`, "GET", `${a}/log${query({ before: some(pick(["3", "100", "x", "-1"]), 40) })}`, undefined, ada()),
    "admin/migrations": () => ask(`${a}/migrations`, "GET", `${a}/migrations${pick(["", "/none", "/a/b/c"])}`, undefined, ada()),
    "admin/wake": () => ask(`${a}/objects/{class}/wake`, "POST", `${a}/objects/${pick(["registry", "Registry", "ledger", "REGISTRY", "none"])}/wake`, pick([{ id: registryId }, { id: registryId }, { id: registryId }, { id: hex(64) }, { id: "x" }, {}]), ada()),
    "admin/trials/new": () => ask(`${a}/trials`, "POST", `${a}/trials`, { name: pick(["Camp", " Büro ", ""]), ...(chance(60) ? { kind: kind() } : {}), days: pick([1, 14, 30, 0, 731]), capacity: pick([1, 2, 50, 0]), ...(chance(30) ? { expiresAt: soon() } : {}), ...(chance(30) ? { code: pick(["CAMP-2222", "camp 3333", "bad!"]) } : {}) }, ada()),
    "admin/trials": () => ask(`${a}/trials`, "GET", `${a}/trials`, undefined, ada()),
    "admin/trial": () => ask(`${a}/trials/{id}`, "GET", `${a}/trials/${row("trial_codes")?.id ?? "none"}`, undefined, ada()),
    "admin/trial/change": () => { const t = row("trial_codes"); return ask(`${a}/trials/{id}`, "PATCH", `${a}/trials/${t?.id ?? "none"}`, { revision: chance(85) ? (t?.revision ?? 1) : 9, ...pick([{ active: chance(60) }, { capacity: 5 }, { expiresAt: soon() }, { code: "CAMP-4444" }]) }, ada()); },
    "admin/trial/send": () => ask(`${a}/trials/{id}/send`, "POST", `${a}/trials/${row("trial_codes", (t) => t.active || chance(20))?.id ?? "none"}/send`, { email: email() }, ada()),
    "admin/notifications": () => ask(`${a}/notifications`, "GET", `${a}/notifications`, undefined, ada()),
    "admin/notifications/new": () => ask(`${a}/notifications`, "POST", `${a}/notifications`, { title: pick(["Hello", "", "é".repeat(90)]), ...(chance(50) ? { text: "Read **this**" } : {}), audience: pick(["all", "seats", "guests"]), level: pick(["info", "warn"]), quiet: chance(50), ...(chance(40) ? { expiresAt: soon() } : {}) }, ada()),
    "admin/notifications/end": () => ask(`${a}/notifications/{id}`, "DELETE", `${a}/notifications/${row("announcements")?.id ?? "none"}`, undefined, ada()),
    "admin/allowlist": () => ask(`${a}/allowlist`, "GET", `${a}/allowlist`, undefined, ada()),
    "admin/allowlist/add": () => ask(`${a}/allowlist`, "POST", `${a}/allowlist`, { email: email(), ...(chance(40) ? { note: "a guest" } : {}) }, ada()),
    "admin/allowlist/remove": () => ask(`${a}/allowlist`, "DELETE", `${a}/allowlist${query({ email: some(email(), 90) })}`, undefined, ada()),
    "admin/offers": () => ask(`${a}/orgs/{org}/content-admin-offers`, "POST", `${a}/orgs/${org()}/content-admin-offers`, { id: hex(16), email: email() }, ada()),
    "admin/content": () => ask(`${a}/orgs/{org}/content`, "GET", `${a}/orgs/${org()}/content${query({ before: some(pick(["5", "x", "40"]), 30) })}`, undefined, ada()),
    "admin/org-ledger": () => ask(`${a}/orgs/{org}/ledger`, "GET", `${a}/orgs/${org()}/ledger`, undefined, ada()),
    "admin/payer": () => ask(`${a}/orgs/{org}/payer`, "POST", `${a}/orgs/${org()}/payer`, { id: hex(16), person: person().identity }, ada()),
    "admin/invoiced": () => ask(`${a}/orgs/{org}/invoiced`, "PUT", `${a}/orgs/${org()}/invoiced`, { id: hex(16), invoiced: chance(70), ...(chance(50) ? { seats: 1 + below(9) } : {}) }, ada()),
    "admin/trial-end": () => ask(`${a}/orgs/{org}/trial`, "PUT", `${a}/orgs/${(row("orgs", (o) => o.status === "trialing") ?? row("orgs", (o) => o.subscription))?.id ?? org()}/trial`, { trialEnd: chance(70) ? world.now + pick([2, 26, 24 * 20]) * HOUR : soon() }, ada()),
    "admin/private-agent": () => {
      const said = pick([{ status: 200, body: { invite: `https://home.test/door/invite/${hex(64)}` } }, { status: 200, body: { signIn: "https://home.test/" } }, { status: 200, body: { signIn: "https://evil.test/" } }, { status: 200, body: {} }, { status: 403, body: { error: "not trusted" } }, { status: 500, body: "down" }]);
      both((v) => { v.platform = said; });
      return ask(`${a}/private-agent`, "POST", `${a}/private-agent`, some({}), ada());
    },
    "admin/none": () => ask(`${a}/none`, pick(["GET", "POST", "PUT"]), `${a}/${pick(["none", "seats/a/b", "orgs/x/y/z", ""])}`, undefined, ada()),
    "seat/leave": () => { const m = row("org_members", (x) => x.person); return ask("/api/seat/leave", "POST", "/api/seat/leave", some({}, 30), chance(70) ? known(m?.person) : undefined); },
    "seat": () => { const m = pick(["GET", "PUT", "PUT", "PATCH"]); return ask("/api/seat", m, "/api/seat", m === "PUT" ? pick([{ sleeps: chance(50) }, { sleeps: chance(50) }, {}]) : undefined, known(row("org_members", (x) => x.person && x.seat)?.person)); },
    "seat/offer": () => { const o = row("org_members", (m) => !m.person); const v = pick(["accept", "accept", "decline"]); return ask(`/api/seat/offers/{offer}/${v}`, "POST", `/api/seat/offers/${o?.id ?? "mem-none"}/${v}`, some(pick([{}, { a: 1 }]), 15), chance(85) ? people.find((p) => p.email === o?.email) : undefined); },
    "org": () => ask("/api/org", "GET", "/api/org", undefined, chief().who),
    "org/seats": () => ask("/api/org/seats", "POST", "/api/org/seats", { email: email(), ...(chance(70) ? { kind: kind() } : {}) }, chief().who),
    "org/seat": () => { const c = chief(); return ask("/api/org/seats/{seat}", "DELETE", `/api/org/seats/${theirs(c.org, (m) => m.seat)}`, undefined, c.who); },
    "org/admins": () => ask("/api/org/admins", "POST", "/api/org/admins", { email: email() }, chief().who),
    "org/admin": () => { const c = chief(); return ask("/api/org/admins/{member}", "DELETE", `/api/org/admins/${theirs(c.org, (m) => m.admin)}`, undefined, c.who); },
    "orgs/ledger": () => { const c = chief(); return ask("/api/orgs/{org}/ledger", "GET", `/api/orgs/${c.org}/ledger`, undefined, c.who); },
    "orgs/offers-to-me": () => ask("/api/orgs/offers", "GET", "/api/orgs/offers", undefined, people.find((p) => p.email === row("org_content_offers")?.email)),
    "orgs/content": () => { const c = keeper(); return ask("/api/orgs/{org}/content", "GET", `/api/orgs/${c.org}/content${query({ before: some(pick(["5", "x"]), 20) })}`, undefined, c.who); },
    "orgs/offers": () => { const c = pick([keeper, chief])(); return ask("/api/orgs/{org}/content-admin-offers", "POST", `/api/orgs/${c.org}/content-admin-offers`, { id: hex(16), email: email() }, c.who); },
    "orgs/offer": () => { const o = row("org_content_offers", (x) => !x.answer || chance(20)); const v = pick(["accept", "accept", "decline"]); return ask(`/api/orgs/{org}/content-admin-offers/{offer}/${v}`, "POST", `/api/orgs/${o?.org ?? org()}/content-admin-offers/${o?.id ?? "none"}/${v}`, undefined, people.find((p) => p.email === o?.email)); },
    "orgs/offer/withdraw": () => { const o = row("org_content_offers", (x) => !x.answer || chance(20)); return ask("/api/orgs/{org}/content-admin-offers/{offer}", "DELETE", `/api/orgs/${o?.org ?? org()}/content-admin-offers/${o?.id ?? "none"}`, undefined, known(row("org_content", (x) => x.admin && x.org === o?.org)?.person)); },
    "orgs/content-admin": () => { const c = keeper(); return ask("/api/orgs/{org}/content-admins/{person}", "DELETE", `/api/orgs/${c.org}/content-admins/${c.person}`, undefined, c.who); },
    "billing/checkout": () => ask("/api/billing/checkout", "POST", "/api/billing/checkout", pick([{}, { kind: "seat_always_on" }, { kind: "seat" }, { trialCode: row("trial_codes")?.code ?? "NONE" }, { kind: "seat_always_on", trialCode: row("trial_codes", (t) => t.active)?.code ?? "NONE" }, { more: 1 }])),
    // a card pays an open Checkout: its subscription is made, and its buyer returns, its webhook comes, or both
    "billing/pay": function* () {
      const open = [...vendors[0].sessions.values()].filter((s) => s.status === "open" || chance(15));
      if (!open.length) return;
      const { id, mode, status, metadata: m } = pick(open);
      if (status === "open") {
        const sub = `sub_${hex(6)}`, si = `si_${hex(6)}`, customer = `cus_${hex(6)}`, lost = chance(6);
        const now = Math.floor(world.now / 1000);
        both((v) => {
          const s = v.sessions.get(id);
          Object.assign(s, { status: "complete", payment_status: mode === "payment" ? (lost ? "unpaid" : "paid") : "paid", customer: s.customer ?? customer, subscription: mode === "subscription" ? sub : null });
          if (mode === "subscription") v.subscriptions.set(sub, { id: sub, object: "subscription", status: m.fragment_trial ? "trialing" : "active", customer: s.customer, cancel_at_period_end: false, trial_end: m.fragment_trial ? now + 14 * 86400 : null,
            metadata: { fragment_deployment: AT, fragment_org: lost ? "org-other" : m.fragment_org },
            items: { object: "list", has_more: false, data: [{ id: si, quantity: v.quantities.get(id), current_period_end: now + 30 * 86400, price: { id: "price_seat", lookup_key: "fragment_seat_always_on_month", unit_amount: 20000, currency: "usd", active: true } }] } });
        });
      }
      const buyer = people.find((p) => p.identity === (m.fragment_buyer ?? m.fragment_person));
      const s = () => vendors[0].sessions.get(id);
      const how = below(10);
      if (how < 6) yield* ask("/api/billing/sessions/{id}", "POST", `/api/billing/sessions/${id}`, undefined, chance(90) ? buyer : undefined);
      if (how > 3 && how < 9) yield* stripe(chance(95) ? s() : { ...s(), metadata: { ...m, fragment_kind: "none" } }, "checkout.session.completed");
      if (how === 9 && s().subscription) yield* stripe({ id: s().subscription, object: "subscription", metadata: { fragment_deployment: AT, fragment_org: m.fragment_org } }, "customer.subscription.updated"); // its Checkout's completion never came
    },
    "billing/moves": function* () { // what Stripe says of a subscription it changed by itself
      const o = row("orgs", (x) => x.subscription);
      if (!o) return;
      const to = pick(["active", "past_due", "canceled", "unpaid", "active"]), end = chance(30);
      both((v) => { const s = v.subscriptions.get(o.subscription); if (s) Object.assign(s, { status: to, cancel_at_period_end: end }); });
      yield* stripe({ id: o.subscription, object: "subscription", metadata: { fragment_deployment: AT, fragment_org: o.id } }, "customer.subscription.updated");
    },
    "billing/trouble": function* () { // Stripe not set up, or down
      const what = pick([(v) => { v.prices = []; }, (v) => { v.prices = [{ id: "price_x", unit_amount: 1, currency: "usd" }]; }, (v) => { v.noUrl = true; }, (v) => { v.down = "stripe.test"; }]);
      both(what);
      yield* routes[pick(["billing/checkout", "billing/packs", "billing/portal", "billing/session"])]();
      both((v) => { v.prices = null; v.noUrl = false; v.down = null; });
    },
    "billing/session": () => ask("/api/billing/sessions/{id}", "POST", `/api/billing/sessions/${pick(["cs_none", `cs_${hex(6)}`, "bad id"])}`),
    "billing/packs": () => ask("/api/billing/packs", "POST", "/api/billing/packs", pick([{}, { member: member() }, { member: member((m) => m.person) }, { member: 3 }]), chief().who),
    "billing/portal": () => ask("/api/billing/portal", "POST", "/api/billing/portal", undefined, chief().who),
    "stripe/subscription": () => { const o = row("orgs", (x) => x.subscription); const id = o?.subscription ?? "sub_none"; return stripe({ id, object: "subscription", metadata: { fragment_deployment: chance(90) ? AT : "https://other.test", ...(chance(95) ? { fragment_org: o?.id ?? "org-none" } : {}) } }, pick(["customer.subscription.created", "customer.subscription.updated", "customer.subscription.deleted"])); },
    "stripe/other": () => stripe(pick([{}, { id: 3 }, { id: "x", metadata: {} }]), pick(["invoice.paid", "checkout.session.completed", "customer.subscription.updated"])),
    "oauth/metadata": function* () { const p = pick(["/.well-known/oauth-protected-resource", "/.well-known/oauth-protected-resource/mcp", "/.well-known/oauth-authorization-server"]); yield { as: `GET ${p}`, method: pick(["GET", "HEAD"]), url: AT + p, headers: {}, body: null }; },
    "oauth/register": function* () { const body = JSON.stringify(pick([{ client_name: "Claude", redirect_uris: ["https://claude.ai/api/mcp/auth_callback"] }, { redirect_uris: ["http://127.0.0.1:1/cb"], token_endpoint_auth_method: "none", grant_types: ["authorization_code"] }, { redirect_uris: [] }, { client_name: 3 }, "x"])); yield { as: "POST /oauth/register", method: "POST", url: `${AT}/oauth/register`, headers: { "content-type": "application/json", "cf-connecting-ip": pick(["1.2.3.4", "::1"]) }, body }; },
    "oauth/authorize": function* () {
      const c = row("oauth_clients");
      const q = { response_type: chance(95) ? "code" : "token", client_id: c?.id ?? "none", redirect_uri: c ? pick(JSON.parse(c.redirect_uris)) : "https://x.test/", code_challenge: CHALLENGE, code_challenge_method: chance(95) ? "S256" : "plain", state: some("a b&c"), scope: some(pick(["read", "read write", "all"])), resource: some(`${AT}/mcp`, 90) };
      const url = `${AT}/oauth/authorize${query(q)}`;
      const p = person();
      const page = yield { as: "GET /oauth/authorize", method: "GET", url, headers: chance(85) ? { cookie: `__Host-fragment_session=${p.session}` } : {}, body: null };
      const form = /name="form" value="([^"]+)"/.exec(page.text ?? "")?.[1];
      const said = yield { as: "POST /oauth/authorize", method: "POST", url, headers: { cookie: `__Host-fragment_session=${chance(95) ? p.session : person().session}`, origin: chance(95) ? AT : "https://evil.test", "sec-fetch-site": "same-origin", "content-type": "application/x-www-form-urlencoded" }, body: new URLSearchParams({ ...(form && chance(95) ? { form } : {}), ...(chance(50) ? { write: "1" } : {}), answer: chance(85) ? "yes" : pick(["no", ""]) }).toString() };
      const at = (said.headers ?? []).find((h) => h.startsWith("location: "))?.slice(10);
      const code = at && URL.canParse(at) ? new URL(at).searchParams.get("code") : null;
      if (!code) return;
      const trade = { grant_type: "authorization_code", code, redirect_uri: q.redirect_uri, client_id: q.client_id, code_verifier: chance(92) ? "v".repeat(43) : "w".repeat(43), ...(chance(50) ? { resource: chance(90) ? `${AT}/mcp` : "https://x.test/mcp" } : {}) };
      const got = yield* token(trade);
      if (got.status === 200) refreshes.push({ client: q.client_id, token: JSON.parse(got.text).refresh_token });
      if (chance(15)) yield* token(trade);
    },
    "oauth/refresh": function* () {
      if (!refreshes.length) return;
      const r = pick(refreshes);
      const got = yield* token({ grant_type: "refresh_token", refresh_token: r.token, client_id: chance(92) ? r.client : "other" });
      if (got.status === 200 && chance(85)) r.token = JSON.parse(got.text).refresh_token;
    },
    "oauth/token": function* () { const form = new URLSearchParams(pick([{ grant_type: "authorization_code", code: hex(64), redirect_uri: "http://127.0.0.1:1/cb", client_id: row("oauth_clients")?.id ?? "none", code_verifier: "v".repeat(43) }, { grant_type: "refresh_token", refresh_token: hex(64), client_id: row("oauth_clients")?.id ?? "none" }, { grant_type: "password" }, {}])).toString(); yield { as: "POST /oauth/token", method: "POST", url: `${AT}/oauth/token`, headers: { "content-type": "application/x-www-form-urlencoded" }, body: form }; },
    "places/pair-page": function* () {
      const key = pick([place, place, place, stranger, other]);
      const url = `${AT}/places/pair${query({ for: chance(92) ? "https://home.test" : pick(["https://evil.test", "bad"]), key: some(chance(97) ? key.pubkey : "zz", 97), state: some(chance(95) ? hex(32) : "s p", 97) })}`;
      const p = chance(85) ? ada() : person();
      const got = yield { as: "GET /places/pair", method: "GET", url, headers: chance(92) ? { cookie: `__Host-fragment_session=${p.session}` } : {}, body: null };
      const ticket = /ticket=([0-9a-f]{64})/.exec((got.headers ?? []).join("\n"))?.[1];
      if (!ticket) return;
      if (chance(8)) world.now += 3 * 60_000;
      const signed = function* (path, value, by) { const body = value === undefined ? null : JSON.stringify(value); return yield { as: `POST ${path}`, method: "POST", url: AT + path, headers: { authorization: by.header("POST", AT + path, body, world.now), ...(chance(60) ? { origin: "https://home.test" } : {}), "content-type": "application/json" }, body }; };
      yield* signed("/api/places/pair", chance(95) ? { ticket } : { ticket, more: 1 }, chance(92) ? key : stranger);
      if (chance(20)) yield* signed("/api/places/pair", { ticket }, key);
      if (chance(70)) yield* signed("/api/fragments/watch/ticket", undefined, chance(90) ? key : other);
    },
    "places/pair": () => ask("/api/places/pair", "POST", "/api/places/pair", pick([{ ticket: hex(64) }, {}, { ticket: 1 }, { ticket: "short" }])),
    "places/preflight": function* () { const path = pick(["/api/fragments", "/api/seat", "/api/places/pair", "/healthz"]); yield { as: "OPTIONS a place's", method: "OPTIONS", url: AT + path, headers: { origin: pick(["https://home.test", "https://home.test", "https://evil.test"]), ...(chance(90) ? { "access-control-request-method": "GET" } : {}) }, body: null }; },
    "places/key": function* () {
      const said = pick([{ status: 200, body: {} }, { status: 200, body: {} }, { status: 409, body: { error: "conflict", message: "this key was revoked" } }, { status: 403, body: { message: "no" } }, { status: 500, body: "down" }]);
      both((v) => { v.platform = said; });
      const m = pick(["GET", "POST", "POST", "DELETE", "PUT"]);
      const at = `/api/places/key${m === "DELETE" ? query({ key: some(chance(80) ? (row("place_keys")?.pubkey ?? place.pubkey) : "zz", 95) }) : ""}`;
      yield* ask("/api/places/key", m, at, m === "POST" ? pick([{ ticket: hex(64) }, { ticket: hex(64) }, { ticket: hex(64) }, {}, { ticket: "x" }]) : undefined, ada());
    },
    "places/sign": () => ask("/api/places/sign", "POST", "/api/places/sign", pick([{ method: "GET", url: "https://platform.test/api/fragments" }, { method: "POST", url: "https://platform.test/api/fragments?a=b%20c", payload: hex(64) }, { method: "GET", url: `${AT}/api/fragments` }, { method: "PATCH", url: "https://platform.test/api/x" }, { method: "GET" }]), ada()),
    "places/frame": function* () {
      const said = pick([{ status: 200, body: { consentRequired: false, url: "https://notes--k8ew.platform.test/__signin?token=abc" } }, { status: 200, body: { consentRequired: true } }, { status: 200, body: { consentRequired: false, url: "https://evil.test/" } }, { status: 403, body: { message: "no" } }, { status: 409, body: { message: "why" } }, { status: 502, body: "x" }]);
      both((v) => { v.platform = said; });
      yield { as: "GET /auth/frame", method: "GET", url: `${AT}/auth/frame${query({ at: chance(92) ? "https://platform.test" : "https://evil.test", name: chance(97) ? "notes--k8ew" : "notes", return: pick(["/", "/a?b=c", "//evil.test"]) })}`, headers: { cookie: `__Host-fragment_session=${chance(90) ? ada().session : person().session}`, "sec-fetch-dest": "iframe", "sec-fetch-site": "same-origin", "sec-fetch-mode": "navigate" }, body: null };
    },
    "places/me": () => ask("/api/identities/me", "GET", "/api/identities/me", undefined, ada()),
    "places/watch": () => ask("/api/fragments/watch/ticket", "POST", "/api/fragments/watch/ticket"),
  };
  const CHALLENGE = createHash("sha256").update("v".repeat(43)).digest("base64url");

  const made = function* (gen) {
    let step = gen.next();
    while (!step.done) {
      world.now += pick([1, 7, 1000, 1000, 60_000, chance(5) ? HOUR : 5]);
      const got = yield step.value;
      if (got.held) { held = got.held.tables; tables = {}; registryId = got.registry; }
      step = gen.next(got);
    }
    return step.value;
  };
  const registry = function* (path, body) { return yield { path, body }; };
  const signIn = function* (address) {
    const got = yield* made(registry("/test", { e2eSignIn: { email: address, paidCalls: 0 } }));
    const v = JSON.parse(got.text);
    const p = { email: address, identity: v.identity.id ?? v.identity, session: v.token };
    const at = people.findIndex((x) => x.email === address);
    if (at < 0) people.push(p); else people[at] = p;
    return p;
  };
  for (const e of EMAILS) yield* signIn(e);
  yield* made(registry("/keys", { identity: people[0].identity, key: OPERATOR, by: { identity: people[0].identity } }));
  yield* made(registry("/keys", { identity: people[1].identity, key: other.pubkey, by: { identity: people[1].identity } }));
  const names = Object.keys(routes).filter((n) => !only || n.startsWith(only));
  for (;;) {
    if (chance(3)) yield* signIn(pick(EMAILS));
    if (chance(4)) { const m = row("org_members", (x) => x.person && x.admin); if (m) yield* made(registry("/billing/checked-out", { session: `cs_${hex(6)}`, org: m.org, person: m.person, kind: "seat_always_on", subscription: subscribe(m.org, m.person) })); }
    // what the pages of orgs and billing are about: seats, trials, Checkouts
    if (only && (!only.startsWith("admin") || only.length > 6) && !only.startsWith("places") && chance(12)) { yield* made(routes[pick(["admin/seats/add", "admin/trials/new", "billing/checkout", "billing/pay"])]()); continue; }
    yield* made(routes[pick(names)]());
  }
}
