/// The shell's hand: a person's calls from settings, by their session.
export const shell = (h, who) => (what, method, path, body, more = {}) =>
  h.tell(`${who.email.split("@")[0]}: ${what}`, method, path, { body, headers: { cookie: [`fragment_session=${who.session}`, more.cookie].filter(Boolean).join("; "), "x-fragment-shell": "1", "sec-fetch-site": "same-origin", origin: h.run.base, ...more.headers } });


/// A sign-in at `provider` begun in the shell: where its provider sends the
/// person back to, and the cookie its browser holds.
export const begun = async (h, s, provider, account, { access = "read", grant, body } = {}) => {
  const r = await s(`authorize ${provider}`, "POST", `/api/connections/${provider}/authorize`, body ?? { access });
  if (r.status !== 200) return { r };
  const to = new URL(r.json.url);
  to.searchParams.append("account", account);
  if (grant !== undefined) to.searchParams.append("grant", grant);
  const consent = await fetch(to, { redirect: "manual" });
  const all = (r.headers["set-cookie"] ?? []).map((c) => c.split(";")[0]);
  return { r, url: consent.headers.get("location"), cookie: all.join("; ") };
};

/// The person's browser, back from the provider.
export const back = (h, who, what, url, cookie) => {
  const u = new URL(url);
  return h.tell(`${who.email.split("@")[0]}: ${what}`, "GET", u.pathname + u.search, { headers: { cookie: [`fragment_session=${who.session}`, cookie].filter(Boolean).join("; ") } });
};

/// What is random here and both.mjs does not name: PKCE's challenge, a port's
/// ticket, a tool's call's id. And serde's own words for a body cut short or
/// lacking a field, which are known to differ (RAW=1 keeps them).
export const named = (h) => {
  h.said.splice(0, h.said.length, ...h.said.map((s) => {
    const n = JSON.parse(JSON.stringify(s).replace(/code_challenge=[A-Za-z0-9_-]{43}/g, "code_challenge=<challenge>").replace(/([?&]t=)[0-9a-f]{48}/g, "$1<ticket>"));
    if (process.env.RAW || typeof n[4] !== "string" || !(n[2] === 400 || n[1].endsWith(" /mcp"))) return n;
    const serde = "(EOF|missing field|unknown field|unknown variant|the JSON ends early|invalid type|expected|key must|trailing)";
    const text = n[4].replace(new RegExp(`(body: |calls\\?\\}: |a JSON object: )${serde}.*?(\\)?"(,"type":"text"|\\}$))`), "$1<why>$3").replace(/a message is JSON: [^"]*/, "a message is JSON: <why>");
    return text === n[4] ? n : [n[0], n[1], n[2], { ...n[3], "content-length": "<n>" }, text];
  }));
};
