// Stripe, WorkOS, a connection's provider and the mail, for one side: what
// each answers follows from what it was asked and the state the driver put
// (the same on both sides), and every request is kept, whole, to compare.
const json = (status, body) => new Response(JSON.stringify(body), { status, headers: { "content-type": "application/json" } });
const b64 = (v) => Buffer.from(JSON.stringify(v)).toString("base64url");

export class Vendors {
  asked = [];
  now = 0;
  subscriptions = new Map(); // id -> Stripe's subscription
  items = []; // pending invoice items: { id, customer, subscription }
  codes = new Map(); // a WorkOS code -> { status, body }
  grants = new Map(); // a provider's code -> { status, body }
  accounts = new Map(); // `${user} ${provider}` -> [{ id, identifier, ... }]
  down = null; // a host that answers 500
  sessions = new Map(); // a Checkout's id -> Stripe's session
  prices = null; // what a price's lookup answers in place of the right one
  quantities = new Map(); // a Checkout's id -> how many seats
  noUrl = false; // a Checkout made with no page
  platform = { status: 200, body: {} }; // what a private home's platform answers it

  async answer(request) {
    const url = new URL(request.url);
    const body = request.method === "GET" ? "" : await request.text();
    const headers = ["authorization", "idempotency-key", "stripe-version", "content-type", "accept"].map((h) => `${h}: ${request.headers.get(h) ?? ""}`);
    this.asked.push([request.method, request.url, ...headers, body]);
    if (this.down === url.host) return json(500, { message: "down", error: { message: "down" } });
    if (url.host === "stripe.test") return this.stripe(request.method, url, new URLSearchParams(body));
    if (url.host === "workos.test") return this.workos(request.method, url, body);
    if (url.host === "platform.test" || url.host === "home.test") return typeof this.platform.body === "string" ? new Response(this.platform.body, { status: this.platform.status }) : json(this.platform.status, this.platform.body);
    if (url.host === "vendor.test") return this.vendor(url, new URLSearchParams(body));
    if (url.host === "mail.test") {
      const { to } = JSON.parse(body);
      return String(to).startsWith("gus") ? json(400, { code: "E_RECIPIENT_SUPPRESSED", message: "it bounced" }) : json(200, { messageId: `mail-${this.asked.length}` });
    }
    return json(404, { message: "no such vendor" });
  }

  stripe(method, url, form) {
    const none = json(404, { error: { type: "invalid_request_error", code: "resource_missing", message: "No such thing" } });
    const sub = /^\/v1\/subscriptions\/([^/]+)$/.exec(url.pathname);
    if (sub) {
      const s = this.subscriptions.get(sub[1]);
      if (!s) return none;
      if (method === "DELETE") {
        if (s.status === "canceled") return json(400, { error: { type: "invalid_request_error", message: "already canceled" } });
        s.status = "canceled";
      } else if (method === "POST") {
        if (s.refuses) return json(402, { error: { type: "card_error", code: "card_declined", message: "Your card was declined." } });
        const q = form.get("items[0][quantity]");
        if (q !== null) {
          s.items.data[0].quantity = Number(q);
          if (!s.quiet) this.items.push({ id: `ii_${this.items.length + 1}`, customer: s.customer, subscription: s.id });
        }
        const t = form.get("trial_end");
        if (t !== null) s.trial_end = t === "now" ? Math.floor(this.now / 1000) : Number(t);
      }
      return json(200, s);
    }
    if (url.pathname === "/v1/prices") {
      const key = url.searchParams.get("lookup_keys[]");
      const right = { fragment_seat_always_on_month: 20000, fragment_credit_pack: 2500 }[key];
      return json(200, { object: "list", has_more: false, data: this.prices ?? (right ? [{ id: `price_${key}`, lookup_key: key, unit_amount: right, currency: "usd", active: true }] : []) });
    }
    if (url.pathname === "/v1/checkout/sessions" && method === "POST") {
      const id = `cs_test_${this.sessions.size + 1}`;
      const metadata = Object.fromEntries([...form].map(([k, v]) => [/^metadata\[(.+)\]$/.exec(k)?.[1], v]).filter(([k]) => k));
      const session = { id, object: "checkout.session", mode: form.get("mode"), status: "open", payment_status: "unpaid", customer: form.get("customer"), subscription: null, client_reference_id: form.get("client_reference_id"), metadata, url: this.noUrl ? null : `https://checkout.test/pay/${id}` };
      this.sessions.set(id, session);
      this.quantities.set(id, Number(form.get("line_items[0][quantity]")));
      return json(200, session);
    }
    if (url.pathname === "/v1/checkout/sessions") {
      return json(200, { object: "list", has_more: false, data: [...this.sessions.values()].filter((s) => s.subscription === url.searchParams.get("subscription")).slice(0, 1) });
    }
    const session = /^\/v1\/checkout\/sessions\/([^/]+)$/.exec(url.pathname);
    if (session) return this.sessions.has(session[1]) ? json(200, this.sessions.get(session[1])) : none;
    if (url.pathname === "/v1/billing_portal/sessions") return json(200, { url: `https://billing.test/${form.get("customer")}` });
    if (url.pathname === "/v1/invoiceitems") {
      const all = this.items.filter((i) => i.customer === url.searchParams.get("customer"));
      const from = url.searchParams.get("starting_after");
      const at = from ? all.findIndex((i) => i.id === from) + 1 : 0;
      const page = all.slice(at, at + 3); // a small page, so there are several
      return json(200, { object: "list", has_more: at + 3 < all.length, data: page.map((i) => ({ id: i.id, parent: { type: "subscription_details", subscription_details: { subscription: i.subscription } } })) });
    }
    const item = /^\/v1\/invoiceitems\/([^/]+)$/.exec(url.pathname);
    if (item && method === "DELETE") {
      const had = this.items.some((i) => i.id === item[1]);
      this.items = this.items.filter((i) => i.id !== item[1]);
      return had ? json(200, { id: item[1], deleted: true }) : none;
    }
    return none;
  }

  workos(method, url, body) {
    if (url.pathname === "/user_management/authenticate") {
      const known = this.codes.get(JSON.parse(body).code);
      return known ? json(known.status, known.body) : json(400, { error: "invalid_grant", error_description: "The code is used or unknown" });
    }
    const listed = /^\/user_management\/users\/([^/]+)\/data_providers$/.exec(url.pathname);
    if (listed) {
      const data = [...this.accounts].filter(([k]) => k.startsWith(`${listed[1]} `)).map(([k, held]) => ({ slug: k.split(" ")[1], connected_accounts: held, connected_account: held[0] ?? null }));
      return json(200, { object: "list", data });
    }
    const one = /^\/user_management\/users\/([^/]+)\/connected_accounts\/([^/]+)$/.exec(url.pathname);
    if (one) {
      const key = `${one[1]} ${one[2]}`;
      const held = this.accounts.get(key) ?? [];
      if (method === "GET") return held.length ? json(200, held[0]) : json(404, { message: "none" });
      if (method === "DELETE") {
        const id = url.searchParams.get("connected_account_id");
        this.accounts.set(key, id ? held.filter((a) => a.id !== id) : []);
        return new Response(null, { status: 204 });
      }
      const asked = JSON.parse(body);
      if (method === "POST" && held.length && !asked.supports_multiple_connections) return json(409, { code: "connected_account_already_exists", message: "there" });
      if (method === "POST") held.push({ object: "connected_account", id: `data_installation_${one[1]}_${held.length}`, state: "connected", account_identifier: asked.account_identifier ?? null, external_user_identifier: asked.account_identifier ?? null, scopes: asked.scopes ?? [], created_at: "2031-01-01T00:00:00.000Z", updated_at: "2031-01-01T00:00:00.000Z" });
      this.accounts.set(key, held);
      return json(method === "POST" ? 201 : 200, held[held.length - 1] ?? {});
    }
    return json(404, { message: "no such route" });
  }

  vendor(url, form) {
    if (url.pathname === "/oauth/token") {
      const known = this.grants.get(form.get("code"));
      return known ? json(known.status, known.body) : json(400, { error: "invalid_grant" });
    }
    return json(200, {});
  }
}

// a token WorkOS or a provider signs, as far as its claims are read
export const token = (claims) => `${b64({ alg: "none" })}.${b64(claims)}.sig`;
