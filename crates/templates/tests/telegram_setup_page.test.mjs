// The Telegram connector's setup page (templates/telegram/site/setup.js),
// its token step, against a stand-in for the page's DOM and for its
// platform module (`__fragment.js`: its owner, its calls), the clock
// mocked: Connect sets its secrets, then asks its job to connect with the
// origin outside senders reach this chat (its webhook's), the hello's
// `inbox` where it names one, never the page that frames it (a private
// home's `platform`), else its `platform`.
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

// framed in a dialog, as Set up opens it, on its connector's host (no Vault offer)
globalThis.window = { parent: {} };
globalThis.document = { createElement: (t) => new El(t), createElementNS: (_, t) => new El(t), documentElement: { dataset: {} } };
globalThis.location = { search: "?name=Juniper", hostname: "juniper-telegram--m4p7.fragment.localhost", href: "https://juniper-telegram--m4p7.fragment.localhost/setup.html?name=Juniper" };
globalThis.addEventListener = () => {};
globalThis.removeEventListener = () => {};

const { setup } = await import(new URL("../../../templates/telegram/site/setup.js", import.meta.url).href);

// the page's promises run (the mocked clock leaves setImmediate be)
const settled = async () => {
  for (let i = 0; i < 5; i += 1) await new Promise((r) => setImmediate(r));
};

// its owner pastes a token and presses Connect, the hello as `hello` says:
// what its job was asked to connect with
async function connected(hello) {
  const asked = [];
  globalThis.fetch = async () => new Response(JSON.stringify({ ok: true }), { status: 200 });
  globalThis.__fragment = {
    me: async () => ({ role: "owner", ...hello }),
    call: async (op, input) => {
      if (op === "connect") asked.push(input.platform);
      return op === "state" ? { bot: null, paired: null, pairing: null, answered: [] } : { run: 1, status: "queued" };
    },
  };
  const root = new El("main");
  await setup(root);
  await settled();
  const input = all(root).find((n) => n.tag === "input" && n.placeholder === "Bot token");
  const go = all(root).find((n) => n.tag === "button" && n.textContent === "Connect");
  assert.ok(input && go, "the token step");
  input.value = "123:e2e-telegram-bot-token";
  // not awaited: Connect then waits on its job's answer, on the mocked clock
  go.listeners.click();
  await settled();
  return asked;
}

test("Connect's webhook goes where outside senders reach this chat: the hello's inbox where it names one, never a private home that frames the page, else the platform", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    assert.deepEqual(await connected({ platform: "https://platform.example" }), ["https://platform.example"], "hosted: the platform's, as before");
    assert.deepEqual(await connected({ platform: "https://home.example", inbox: "https://platform.example" }), ["https://platform.example"], "in a home's frame: the platform's, never the home's");
    assert.deepEqual(await connected({ platform: "https://platform.example", inbox: "https://inbox.tailnet.ts.net" }), ["https://inbox.tailnet.ts.net"], "a self-hosted box's public inbox");
  } finally {
    mock.timers.reset();
  }
});

// its pairing step, as `state` says a pairing waits: its line, and its
// row's parts (FIN-1286)
async function pairingStep(pairing) {
  globalThis.fetch = async () => new Response(JSON.stringify({ bound: { door: "telegram" } }), { status: 200 });
  globalThis.__fragment = {
    me: async () => ({ role: "owner", platform: "https://platform.example" }),
    call: async (op) => (op === "state" ? { bot: { username: "maple_bot" }, paired: null, pairing, answered: [] } : {}),
  };
  const root = new El("main");
  await setup(root);
  await settled();
  const parts = root.children.find((n) => n.className === "setup-row")?.children ?? [];
  return { line: root.children.find((n) => n.tag === "p")?.textContent, row: parts.map((n) => [n.tag, n.className, n.textContent, n.href ?? null]) };
}

test("its pairing step offers both ways at once: Open in Telegram, for a phone, and its code in two groups of three, to send the bot from a phone when it is set up on a computer (FIN-1286)", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const link = `https://t.me/maple_bot?start=${"a".repeat(32)}`;
    const expires = Date.now() + 60_000;
    assert.deepEqual(await pairingStep({ link, code: "048213", expires, candidate: null }), {
      line: "Open @maple_bot in Telegram, or send it this code:",
      row: [["a", "", "Open in Telegram", link], ["span", "setup-code", "048 213", null]],
    });
    // a pairing a release before made: its link alone, as it was
    assert.deepEqual(await pairingStep({ link, code: null, expires, candidate: null }), { line: "Open @maple_bot in Telegram and tap Start.", row: [["a", "", "Open in Telegram", link]] });
    // answered either way, the same question, its owner's to answer
    assert.deepEqual(await pairingStep({ link, code: "048213", expires, candidate: { user: 42, name: "Robin" } }), {
      line: "Is Robin your Telegram?",
      row: [["button", "", "Yes, it's me", null], ["button", "quiet", "No", null]],
    });
  } finally {
    mock.timers.reset();
  }
});

test("a pairing made again elsewhere (another tab's Pair, or a second press here) replaces the one a view shows: its poll draws the new link and code, never the old (FIN-1286, review)", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const expires = Date.now() + 60_000;
    const first = { link: `https://t.me/maple_bot?start=${"a".repeat(32)}`, code: "048213", expires, candidate: null };
    const second = { link: `https://t.me/maple_bot?start=${"b".repeat(32)}`, code: "731906", expires, candidate: null };
    let pairing = first;
    globalThis.fetch = async () => new Response(JSON.stringify({ bound: { door: "telegram" } }), { status: 200 });
    globalThis.__fragment = {
      me: async () => ({ role: "owner", platform: "https://platform.example" }),
      call: async (op) => (op === "state" ? { bot: { username: "maple_bot" }, paired: null, pairing, answered: [] } : {}),
    };
    const root = new El("main");
    await setup(root);
    await settled();
    const shown = () => (root.children.find((n) => n.className === "setup-row")?.children ?? []).map((n) => n.href ?? n.textContent);
    assert.deepEqual(shown(), [first.link, "048 213"]);
    // the same pairing still waiting: drawn as it was
    mock.timers.tick(2000);
    await settled();
    await settled();
    assert.deepEqual(shown(), [first.link, "048 213"]);
    // replaced by another Pair: the next poll draws the pairing `propose` takes
    pairing = second;
    mock.timers.tick(2000);
    await settled();
    await settled();
    assert.deepEqual(shown(), [second.link, "731 906"]);
  } finally {
    mock.timers.reset();
  }
});
