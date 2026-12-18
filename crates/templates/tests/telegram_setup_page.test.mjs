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

// Its pairing step watched (FIN-1286, Paul 12-18): the page against a
// connector its test moves (`now`: its pairing, its account), each `state`
// asked answered as the connector stood when it was asked, unless its test
// says (`plan`, one word an ask: "hold", answered when the test says; "fail",
// a request that never arrives)
const FIRST = { link: `https://t.me/maple_bot?start=${"a".repeat(32)}`, code: "048213", expires: Date.now() + 600_000, candidate: null };
const SECOND = { link: `https://t.me/maple_bot?start=${"b".repeat(32)}`, code: "731906", expires: Date.now() + 600_000, candidate: null };
const LINE = "Open @maple_bot in Telegram, or send it this code:";
async function watched(now) {
  const plan = [];
  const held = [];
  const asked = { state: 0 };
  globalThis.fetch = async () => new Response(JSON.stringify({ bound: { door: "telegram" } }), { status: 200 });
  globalThis.__fragment = {
    me: async () => ({ role: "owner", platform: "https://platform.example" }),
    call: async (op) => {
      if (op === "pair") now.pairing = now.pairs.shift();
      if (op !== "state") return {};
      asked.state += 1;
      const answer = { bot: { username: "maple_bot" }, error: null, paired: now.paired ?? null, pairing: now.pairing, answered: [], held: false };
      const how = plan.shift();
      if (how === "fail") throw new TypeError("Failed to fetch");
      if (how === "hold") return new Promise((r) => held.push(() => r(answer)));
      return answer;
    },
  };
  const root = new El("main");
  await setup(root);
  await settled();
  // what it shows: its line, then its row's parts (a link's address, else its words)
  const shown = () => [root.children.find((n) => n.tag === "p")?.textContent, ...(root.children.find((n) => n.className === "setup-row")?.children ?? []).map((n) => n.href ?? n.textContent)];
  const pressed = (words) => root.children.find((n) => n.className === "setup-row").children.find((n) => n.textContent === words);
  return { root, plan, held, asked, shown, pressed };
}
// one beat of its poll
const beat = async () => {
  mock.timers.tick(2000);
  await settled();
  await settled();
};

test("Pair pressed twice, the first press's answer held until the second pairing is drawn and polled: an answer to an older view is dropped, and the view shows the pairing `propose` takes (FIN-1286, review round 2)", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const now = { pairing: null, pairs: [FIRST, SECOND] };
    const { plan, held, shown, pressed } = await watched(now);
    assert.deepEqual(shown(), ["Connected as @maple_bot.", "Pair your Telegram", "New token"]);
    const pair = pressed("Pair your Telegram");
    // the first press: its pairing made, the answer that would draw it held
    plan.push("hold");
    pair.listeners.click();
    await settled();
    // the second, before the first is drawn: its pairing drawn, and polled
    pair.listeners.click();
    await settled();
    assert.deepEqual(shown(), [LINE, SECOND.link, "731 906"]);
    plan.push("hold");
    await beat();
    assert.equal(held.length, 2, "the first press's answer, and the poll's");
    // the first press's answer comes late, then the poll's
    held[0]();
    await settled();
    held[1]();
    await settled();
    for (let i = 0; i < 3; i += 1) await beat();
    assert.deepEqual(shown(), [LINE, SECOND.link, "731 906"]);
  } finally {
    mock.timers.reset();
  }
});

test("a poll that finds its pairing replaced draws the new one from that same answer, a failed ask is asked again next beat, and the new pairing's account is asked about as it comes (FIN-1286, review round 2)", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  const unhandled = [];
  const heard = (e) => unhandled.push(e);
  process.on("unhandledRejection", heard);
  try {
    const now = { pairing: FIRST };
    const { plan, shown } = await watched(now);
    assert.deepEqual(shown(), [LINE, FIRST.link, "048 213"]);
    // another tab's Pair: the poll's answer says so, and the ask after it fails
    now.pairing = SECOND;
    plan.push(undefined, "fail");
    await beat();
    assert.deepEqual(shown(), [LINE, SECOND.link, "731 906"]);
    await beat();
    assert.deepEqual([shown(), plan.length], [[LINE, SECOND.link, "731 906"], 0], "the failed ask made, the view kept");
    // the new pairing answered: its account asked about
    now.pairing = { ...SECOND, candidate: { user: 42, name: "Robin" } };
    await beat();
    assert.deepEqual(shown(), ["Is Robin your Telegram?", "Yes, it's me", "No"]);
    assert.deepEqual(unhandled, []);
  } finally {
    process.off("unhandledRejection", heard);
    mock.timers.reset();
  }
});

test("while its account is asked about the step is still watched: let go, replaced by another Pair, or confirmed in another tab, it is drawn as it stands; once paired the page asks no more (FIN-1286, Paul 12-18)", async () => {
  mock.timers.enable({ apis: ["setTimeout"] });
  try {
    const now = { pairing: { ...FIRST, candidate: { user: 42, name: "Robin" } } };
    const { asked, shown } = await watched(now);
    assert.deepEqual(shown(), ["Is Robin your Telegram?", "Yes, it's me", "No"]);
    // No, in another tab
    now.pairing = null;
    await beat();
    assert.deepEqual(shown(), ["Connected as @maple_bot.", "Pair your Telegram", "New token"]);
    // Pair there, answered by another account, then Pair again in its place
    now.pairing = { ...SECOND, candidate: { user: 77, name: "Sam" } };
    await beat();
    assert.deepEqual(shown(), ["Is Sam your Telegram?", "Yes, it's me", "No"]);
    now.pairing = FIRST;
    await beat();
    assert.deepEqual(shown(), [LINE, FIRST.link, "048 213"]);
    // answered by its owner's account, and Yes in the other tab
    now.pairing = { ...FIRST, candidate: { user: 42, name: "Robin" } };
    await beat();
    assert.deepEqual(shown(), ["Is Robin your Telegram?", "Yes, it's me", "No"]);
    now.pairing = null;
    now.paired = { name: "Robin" };
    await beat();
    assert.deepEqual(shown(), ["Connected as @maple_bot, paired with Robin.", "New token", "Unpair"]);
    // nothing left to wait for
    const asks = asked.state;
    for (let i = 0; i < 3; i += 1) await beat();
    assert.equal(asked.state, asks);
  } finally {
    mock.timers.reset();
  }
});
