// The Slack connector's setup page (templates/slack/site/setup.js), its
// first step, against a stand-in for the page's DOM and for its platform
// module (`__fragment.js`: its owner, its calls), the clock mocked (FIN-943):
// - the app its link makes takes Slack's events at its Request URL, this
//   chat's inbox, with Socket Mode off: no app-level token is asked for;
//   where the platform names an inbox origin (a self-hosted box's public
//   inbox, `me().inbox`), the Request URL is there, else on the platform;
// - each field says where in Slack its value is, in the order Slack shows
//   them (the app opens on Basic Information, its signing secret; then it
//   is installed, its bot token);
// - a value of another kind, pasted, is refused at once: its field's line
//   says which it is and where the right one is, and Connect sets nothing
//   while it stands; taken out, the line is where again, and Connect goes;
// - the right two are set as its secrets, then `connect` checks the token.
import { test, mock } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";

const FRAGMENT = "export const me = () => globalThis.__fragment.me(); export const call = (...a) => globalThis.__fragment.call(...a);";
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier.endsWith("/__fragment.js")) return { url: ${JSON.stringify("data:text/javascript," + encodeURIComponent(FRAGMENT))}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));

// a node as the page draws one: its tag, text, children and attributes
class El {
  constructor(tag) {
    Object.assign(this, { tag, className: "", textContent: "", children: [], attrs: {}, dataset: {}, listeners: {}, value: "" });
  }
  append(...c) {
    this.children.push(...c);
  }
  replaceChildren(...c) {
    this.children = [...c];
  }
  setAttribute(k, v) {
    this.attrs[k] = v;
  }
  addEventListener(type, f) {
    this.listeners[type] = f;
  }
}
const all = (n) => [n, ...n.children.flatMap(all)];

// framed in Settings' dialog, as Set up opens it, on its connector's host
globalThis.window = { parent: {} };
globalThis.document = { createElement: (t) => new El(t), createElementNS: (_, t) => new El(t), documentElement: { dataset: {} } };
globalThis.location = { search: "?name=Juniper", hostname: "juniper-slack--m4p7.fragment.localhost", href: "https://juniper-slack--m4p7.fragment.localhost/setup.html?name=Juniper" };
globalThis.addEventListener = () => {};

const { setup, manifest, createLink } = await import(new URL("../../../templates/slack/site/setup.js", import.meta.url).href);

const INBOX = "https://platform.example/api/f/juniper-slack--m4p7/inbox";
// what Slack's pages hold, each its own shape (none a real one)
const BOT_TOKEN = "xoxb-e2e-slack-bot-token";
const APP_TOKEN = "xapp-e2e-app-level-token";
const USER_TOKEN = "xoxp-e2e-user-token";
const SIGNING = "0f1e2d3c4b5a69788796a5b4c3d2e1f0";
const ROTATED_BOT_TOKEN = "xoxe.xoxb-1-e2e-rotating-bot-token";
const CLIENT_ID = "1790000000001.1790000000002";

const SIGNING_WHERE = "Signing secret: Basic Information → App Credentials → Signing Secret. Press Show, then copy it.";
const TOKEN_WHERE = "Bot token: install the app from OAuth & Permissions, then copy its Bot User OAuth Token (xoxb-…).";
const NOT_A_SECRET = (what) => `That's ${what}; we need the Signing Secret, under Basic Information → App Credentials.`;
const NOT_A_BOT_TOKEN = (what) => `That's ${what}; we need the Bot User OAuth Token (xoxb-…), under OAuth & Permissions.`;

// the page's promises run (the mocked clock leaves setImmediate be)
const settled = async () => {
  for (let i = 0; i < 5; i += 1) await new Promise((r) => setImmediate(r));
};

const NEW = { bot: null, verified: false, paired: null, pairing: null, answered: [] };
const PAIRED = { ...NEW, bot: { name: "juniper", team: "Acme" }, verified: true, paired: { user: "U0E2EROBIN", name: "Robin" } };

// a page opened by its owner (new, or as `state` says), its platform's
// hello less or more (`hello`); its calls and fetches kept
async function opened(state = NEW, hello = {}) {
  const w = { calls: [], fetched: [], root: new El("main"), state };
  globalThis.fetch = async (url, init) => {
    w.fetched.push(`${init?.method ?? "GET"} ${new URL(url).pathname}`);
    return new Response(JSON.stringify(String(url).includes("__door") ? { bound: { door: "slack", agent: "juniper--k3x9" } } : { ok: true }), { status: 200 });
  };
  globalThis.__fragment = {
    me: async () => ({ role: "owner", platform: "https://platform.example", ...hello }),
    call: async (op, input) => {
      w.calls.push(op);
      // its job checks the token, and answers this attempt
      if (op === "connect") w.state = { ...w.state, bot: { name: "juniper", team: "Acme" }, answered: [input.attempt] };
      return op === "state" ? w.state : { run: 1, status: "queued" };
    },
  };
  await setup(w.root);
  await settled();
  const nodes = () => all(w.root);
  // a field by its placeholder, and the line its input is described by
  w.field = (placeholder) => {
    const input = nodes().find((n) => n.tag === "input" && n.placeholder === placeholder);
    assert.ok(input, `a ${placeholder} field`);
    const note = nodes().find((n) => n.id && n.id === input.attrs["aria-describedby"]);
    assert.ok(note, `${placeholder}'s line`);
    return { input, note, said: { text: note.textContent, error: note.className === "setup-error", invalid: input.attrs["aria-invalid"] === "true" } };
  };
  // a value pasted into a field, as the browser tells its page
  w.paste = (placeholder, value) => {
    const { input } = w.field(placeholder);
    input.value = value;
    input.listeners.input?.();
    return w.field(placeholder).said;
  };
  w.press = async (text) => {
    const b = nodes().find((n) => n.tag === "button" && n.textContent === text);
    assert.ok(b, `a ${text} button`);
    // not awaited: Connect waits on its job's answer, on the mocked clock
    b.listeners.click();
    await settled();
  };
  // the step's text, its lines and its controls, in order
  w.shown = () => nodes().filter((n) => n.tag === "p" || n.tag === "a" || n.tag === "input" || n.tag === "button").map((n) => (n.tag === "input" ? `[${n.placeholder}]` : n.tag === "p" ? n.textContent : `<${n.textContent}>`));
  w.secrets = () => w.fetched.filter((f) => f.startsWith("PUT /__secrets/")).map((f) => f.slice("PUT /__secrets/".length));
  return w;
}

test("the app its link makes takes Slack's events at this chat's inbox, Socket Mode off: no app-level token to ask for", () => {
  const m = manifest("Juniper", INBOX);
  assert.equal(m.settings.socket_mode_enabled, false);
  assert.deepEqual(m.settings.event_subscriptions, { request_url: INBOX, bot_events: ["app_mention", "message.im"] });
  const link = new URL(createLink(m));
  assert.equal(`${link.origin}${link.pathname}`, "https://api.slack.com/apps");
  assert.equal(link.searchParams.get("new_app"), "1");
  assert.deepEqual(JSON.parse(link.searchParams.get("manifest_json")), m, "the manifest, whole");
});

test("its link's app takes Slack's events where outside senders reach this chat: a self-hosted box's public inbox where the platform names one, else the platform", async () => {
  const requestUrl = (w) => {
    const create = all(w.root).find((n) => n.tag === "a" && n.textContent.startsWith("Create"));
    assert.ok(create, "the link that makes the app");
    return JSON.parse(new URL(create.href).searchParams.get("manifest_json")).settings.event_subscriptions.request_url;
  };
  assert.equal(requestUrl(await opened()), INBOX, "hosted: the platform's, as before");
  assert.equal(requestUrl(await opened(NEW, { inbox: "https://inbox.tailnet.ts.net" })), "https://inbox.tailnet.ts.net/api/f/juniper-slack--m4p7/inbox");
  assert.equal(requestUrl(await opened(NEW, { inbox: null })), INBOX, "none named: the platform's");
  // framed by a private home: its hello's platform names the home, its inbox the platform's
  assert.equal(requestUrl(await opened(NEW, { platform: "https://home.example", inbox: "https://platform.example" })), INBOX, "in a home's frame: the platform's, never the home's");
});

test("each field says where in Slack its value is, in the order Slack shows them", async () => {
  const w = await opened();
  assert.deepEqual(w.shown(), [
    "Make the app in Slack, from this link. Slack then opens its Basic Information page.",
    "<Create Juniper's Slack app>",
    SIGNING_WHERE,
    "[Signing secret]",
    TOKEN_WHERE,
    "[Bot token]",
    "<Connect>",
  ]);
  for (const [field, where] of [["Signing secret", SIGNING_WHERE], ["Bot token", TOKEN_WHERE]]) {
    assert.deepEqual(w.field(field).said, { text: where, error: false, invalid: false }, `${field}'s line describes it`);
  }
  const link = all(w.root).find((n) => n.tag === "a");
  assert.deepEqual([new URL(link.href).searchParams.get("new_app"), link.target], ["1", "_blank"], "its link makes the app, in a tab of Slack's");
});

test("an app-level token pasted as the signing secret is refused at once, with where the signing secret is; Connect sets nothing until it's taken out", async () => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  try {
    const w = await opened();
    assert.deepEqual(w.paste("Signing secret", APP_TOKEN), { text: "That's the app-level token; we need the Signing Secret, under Basic Information → App Credentials.", error: true, invalid: true });
    assert.deepEqual(w.paste("Bot token", BOT_TOKEN), { text: TOKEN_WHERE, error: false, invalid: false });
    await w.press("Connect");
    assert.deepEqual([w.secrets(), w.calls.filter((c) => c !== "state")], [[], []], "no secret set, no connect");
    assert.equal(w.field("Signing secret").said.text, NOT_A_SECRET("the app-level token"), "still said, on the field it was pasted in");
    // the signing secret pasted over it: the line is where again, and Connect goes
    assert.deepEqual(w.paste("Signing secret", SIGNING), { text: SIGNING_WHERE, error: false, invalid: false });
    await w.press("Connect");
    assert.deepEqual(w.secrets(), ["SLACK_SIGNING_SECRET", "SLACK_BOT_TOKEN"]);
    assert.ok(w.calls.includes("connect"));
    mock.timers.tick(1000);
    await settled();
    assert.equal(w.shown()[0], "Connected to Acme as @juniper.", "on to Slack's check of its address");
  } finally {
    mock.timers.reset();
  }
});

test("any other value of the wrong kind is refused at once, either way round, with where the right one is", async () => {
  const w = await opened();
  for (const [field, value, said] of [
    ["Signing secret", BOT_TOKEN, NOT_A_SECRET("the bot token")],
    ["Signing secret", USER_TOKEN, NOT_A_SECRET("a user token")],
    ["Signing secret", ROTATED_BOT_TOKEN, NOT_A_SECRET("the bot token")],
    ["Signing secret", "xoxe-1-e2e-refresh-token", NOT_A_SECRET("another Slack token")],
    // App Credentials' other values, beside the Signing Secret
    ["Signing secret", CLIENT_ID, NOT_A_SECRET("the Client ID")],
    ["Signing secret", "A0E2EAPP123", NOT_A_SECRET("the App ID")],
    ["Signing secret", "e2eVerificationToken0123", NOT_A_SECRET("the Verification Token")],
    ["Bot token", APP_TOKEN, NOT_A_BOT_TOKEN("the app-level token")],
    ["Bot token", USER_TOKEN, NOT_A_BOT_TOKEN("a user token")],
    ["Bot token", "xoxe-1-e2e-refresh-token", NOT_A_BOT_TOKEN("another Slack token")],
    ["Bot token", SIGNING, NOT_A_BOT_TOKEN("not a bot token")],
    ["Bot token", CLIENT_ID, NOT_A_BOT_TOKEN("the Client ID")],
    ["Bot token", "  xapp-e2e-padded  ", NOT_A_BOT_TOKEN("the app-level token")],
  ]) {
    assert.deepEqual(w.paste(field, value), { text: said, error: true, invalid: true }, `${value} as ${field}`);
  }
  // a bot token of an app whose owner turned token rotation on is its bot token too
  assert.deepEqual(w.paste("Bot token", ROTATED_BOT_TOKEN), { text: TOKEN_WHERE, error: false, invalid: false });
  // the Client ID as its signing secret, with a right bot token: Connect writes neither
  w.paste("Signing secret", CLIENT_ID);
  await w.press("Connect");
  assert.deepEqual([w.field("Signing secret").said, w.secrets(), w.calls.filter((c) => c !== "state")], [{ text: NOT_A_SECRET("the Client ID"), error: true, invalid: true }, [], []]);
  // typed by hand, a bot token's start isn't yet wrong; Connect says so
  assert.deepEqual(w.paste("Bot token", "xox"), { text: TOKEN_WHERE, error: false, invalid: false });
  w.paste("Signing secret", SIGNING);
  await w.press("Connect");
  assert.deepEqual([w.field("Bot token").said, w.secrets()], [{ text: NOT_A_BOT_TOKEN("not a bot token"), error: true, invalid: true }, []]);
  // emptied, a field is where again: asked for only as Connect is pressed
  assert.deepEqual(w.paste("Bot token", ""), { text: TOKEN_WHERE, error: false, invalid: false });
});

test("New token on a connected app: its signing secret may stay empty and is kept; a wrong bot token is refused the same", async () => {
  mock.timers.enable({ apis: ["setTimeout", "Date"], now: 1_000_000 });
  try {
    const w = await opened(PAIRED);
    await w.press("New token");
    assert.deepEqual(w.shown().filter((s) => s.startsWith("[")), ["[Signing secret (unchanged if empty)]", "[Bot token]"]);
    assert.deepEqual(w.paste("Bot token", APP_TOKEN), { text: NOT_A_BOT_TOKEN("the app-level token"), error: true, invalid: true });
    await w.press("Connect");
    assert.deepEqual(w.secrets(), []);
    w.paste("Bot token", BOT_TOKEN);
    await w.press("Connect");
    assert.deepEqual(w.secrets(), ["SLACK_BOT_TOKEN"], "the bot token alone: its signing secret kept");
  } finally {
    mock.timers.reset();
  }
});
