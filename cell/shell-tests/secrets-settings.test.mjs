// cell/shell/secrets.js's Settings → Secrets section: lists Vault secrets
// without values, toggles per-agent access (refusing to remove the last
// agent), edits allowed hosts keeping the sealed value, replaces a value
// through a masked input cleared once saved, adds a secret (never over one
// already kept), and removes one via two-step confirmation. Every write is
// onto the secret as its sheet shows it (`held`), one at a time.
// Run by `cargo xtask check` on the pinned Node (xtask/src/js_syntax.rs).

import { test } from "node:test";
import assert from "node:assert/strict";
import { createSecrets, parseHosts, placeLabel, availableConnections, connectionStatus } from "../shell/secrets.js";

class Node {
  constructor(tag, cls, text) {
    Object.assign(this, {
      tag,
      className: cls ?? "",
      textContent: text ?? "",
      value: "",
      children: [],
      dataset: {},
      attrs: {},
      hidden: false,
      disabled: false,
      open: false,
      isConnected: true,
    });
    this.classList = {
      add: (c) => (this.className += ` ${c}`),
      remove: (c) => (this.className = this.className.replace(c, "").trim()),
      toggle: () => {},
    };
    this.style = {};
  }
  append(...c) {
    this.children.push(...c);
  }
  replaceChildren(...c) {
    this.children = [...c];
  }
  replaceWith(n) {
    this.replacedBy = n;
    this.isConnected = false;
  }
  setAttribute(k, v) {
    this.attrs[k] = v;
  }
  getAttribute(k) {
    return this.attrs[k] ?? null;
  }
  setAttributeNS(_, k, v) {
    this.attrs[k] = v;
  }
  addEventListener() {}
  showModal() {
    this.open = true;
  }
  close() {
    this.open = false;
    this.onclose?.();
  }
  focus() {}
  querySelectorAll() {
    return [];
  }
}

const walk = (n) => (n && typeof n === "object" ? [n, ...(n.children ?? []).flatMap(walk)] : []);
// the section's line for `name` ("" for Add), or ""
const line = (page, name) => walk(page).find((x) => x.dataset?.secretSaid === name)?.textContent ?? "";
// what a sheet says, or ""
const sheetSays = (sheet) => walk(sheet).find((x) => x.className.includes("secret-said") && !x.hidden)?.textContent ?? "";

// `vault`: what `GET /api/vault` answers (the secret as it is now); `vaultApi`,
// in its place, a Vault of the test's own
function setup(vault = { secrets: [] }, agents = [{ fragment: "ada--k3x9" }, { fragment: "bea--k3x9" }], vaultApi = null, onReopen = null, asks = { now: () => 1, current: () => true }, embedded = false, apps = [], me = null) {
  globalThis.MutationObserver ??= class {
    observe() {}
    disconnect() {}
  };
  // every node drawn, so `dialog[open]` finds a sheet left open
  const made = [];
  const make = (tag, cls, text) => {
    const n = new Node(tag, cls, text);
    made.push(n);
    return n;
  };
  globalThis.document = {
    createElementNS: (_, tag) => make(tag),
    createElement: (tag) => make(tag),
    getElementById: () => null,
    querySelector: (q) => (q === "dialog[open]" ? (made.find((n) => n.tag === "dialog" && n.open && n.isConnected) ?? null) : null),
    addEventListener() {},
    removeEventListener() {},
  };
  const calls = [];
  let reopened = 0;
  const api = vaultApi ?? (async (method, path, body) => {
    if (method === "GET") return vault;
    calls.push({ method, path, body });
    return {};
  });
  const ui = createSecrets({
    api,
    el: (tag, cls, text) => make(tag, cls, typeof text === "string" ? text : ""),
    section: (title) => new Node("section", null, title),
    named: (node, fragment, make = (t) => t, attr = "text") => {
      const val = make(fragment);
      if (attr === "text") node.textContent = val;
      else node.setAttribute(attr, val);
      return node;
    },
    computerAgents: () => agents,
    apps: () => apps,
    asks,
    isOpen: () => true,
    embedded,
    me: () => me,
    reopenSettings: async () => {
      reopened++;
      await onReopen?.(ui);
    },
  });
  return { ...ui, calls, reopened: () => reopened };
}

class ApiError extends Error {
  constructor(status, message) {
    super(message);
    this.status = status;
  }
}

test("placeLabel and parseHosts format placements and normalize host lists", () => {
  assert.equal(placeLabel({}), "Authorization: Bearer");
  assert.equal(placeLabel({ header: "authorization", format: "Bearer {}" }), "Authorization: Bearer");
  assert.equal(placeLabel({ header: "x-api-key" }), "Header: x-api-key");
  assert.equal(placeLabel({ query: "key" }), "Query: key");
  assert.equal(placeLabel({ basic: "password" }), "Basic auth (password)");
  assert.equal(placeLabel({ sign: "nip98" }), "NIP-98 signing");
  assert.deepEqual(parseHosts(" API.GitHub.com, uploads.github.com api.github.com "), ["api.github.com", "uploads.github.com"]);
  assert.deepEqual(parseHosts("   "), []);
});

const github = () => ({ name: "github", hosts: ["api.github.com"], place: {}, agents: ["ada--k3x9"], setAt: 1700000000000, revision: "rev1" });

// In another site's page (embedded.js), which could lay controls of its
// own over these and steer a press: the list reads, and adding a secret or
// changing what may use one is a link to the home's own tab.
test("in a frame, Secrets reads, with nothing to press: no sheet, no switch, no Add, and a link to the home's own tab", () => {
  const { secretsSection, calls } = setup({ secrets: [github()] }, undefined, null, null, undefined, true);
  const s = secretsSection({ secrets: [github()] });
  const card = walk(s).find((n) => n.dataset?.secret === "github");
  assert.ok(card, "the secret is listed");
  assert.ok(walk(card).some((n) => n.className === "provider-name" && n.textContent === "github"), "its name");
  const pressable = walk(s).filter((n) => n.tag === "button" || n.tag === "dialog" || n.tag === "input" || n.className === "provider-switch");
  assert.deepEqual(pressable.map((n) => `${n.tag}.${n.className}`), [], "nothing to press in the frame");
  const tab = walk(s).find((n) => n.tag === "a");
  assert.deepEqual([tab?.href, tab?.target, tab?.rel], ["/settings", "_blank", "noopener"]);
  assert.equal(calls.length, 0);
});

test("toggling per-agent access sends PUT without value and refuses removing the last agent", async () => {
  const { secretsSection, calls, reopened } = setup({ secrets: [github()] });
  const s = secretsSection({ secrets: [github()] });
  const card = walk(s).find((n) => n.dataset?.secret === "github");
  assert.ok(card, "card rendered");
  const switches = walk(card).filter((n) => n.className === "provider-switch");
  assert.equal(switches.length, 2);
  assert.equal(switches[0].getAttribute("aria-pressed"), "true");
  assert.equal(switches[1].getAttribute("aria-pressed"), "false");

  // Removing the last agent is refused locally with no PUT
  await switches[0].onclick();
  assert.equal(calls.length, 0, "did not send PUT with empty agents");
  const err = walk(card).find((n) => n.className.includes("secret-said") && !n.hidden);
  assert.ok(err?.textContent.includes("Keep at least one agent"), err?.textContent);

  // Adding second agent sends PUT without value
  await switches[1].onclick();
  assert.equal(calls.length, 1);
  assert.equal(calls[0].method, "PUT");
  assert.equal(calls[0].path, "/api/vault/github");
  assert.equal("value" in calls[0].body, false, "keeps existing sealed value");
  assert.deepEqual(calls[0].body.agents, ["ada--k3x9", "bea--k3x9"]);
  assert.equal(reopened(), 1);
});

test("an edit is onto the secret as its sheet shows it: a change since is refused, never taken in or written over", async () => {
  // the Vault: an agent's Allow since the sheet was drawn added a host and an agent
  const now = { ...github(), hosts: ["api.github.com", "uploads.github.com"], agents: ["ada--k3x9", "cy--k3x9"], revision: "rev2" };
  const sent = [];
  const vaultApi = async (method, path, body) => {
    if (method === "GET") return { secrets: [now] };
    sent.push({ method, path, body });
    throw new ApiError(409, "github changed since you read it: look at it again");
  };
  const drawn = [];
  const { secretsSection, reopened } = setup(null, undefined, vaultApi, (ui) => drawn.push(ui.secretsSection({ secrets: [now] })));
  const card = walk(secretsSection({ secrets: [github()] })).find((n) => n.dataset?.secret === "github");
  await walk(card).find((n) => n.dataset?.agent === "bea--k3x9").onclick();
  // hosts and agents as the sheet showed them, onto the revision it showed
  assert.deepEqual(sent[0].body, { hosts: ["api.github.com"], place: {}, agents: ["ada--k3x9", "bea--k3x9"], held: "rev1" });
  // Replace and Save hosts the same: nothing taken from what changed since
  const replaceForm = walk(card).find((n) => n.className.includes("secret-replace-form"));
  const valueInput = walk(replaceForm).find((n) => n.tag === "input");
  valueInput.value = "ghp_new";
  await replaceForm.onsubmit({ preventDefault() {} });
  assert.deepEqual(sent[1].body, { value: "ghp_new", hosts: ["api.github.com"], place: {}, agents: ["ada--k3x9"], held: "rev1" });
  assert.equal(valueInput.value, "", "a refused paste is not kept");
  const hostsForm = walk(card).find((n) => n.className.includes("secret-hosts-form"));
  walk(hostsForm).find((n) => n.tag === "input").value = "api.github.com";
  await hostsForm.onsubmit({ preventDefault() {} });
  assert.deepEqual(sent[2].body, { hosts: ["api.github.com"], place: {}, agents: ["ada--k3x9"], held: "rev1" });
  // each refusal draws the page again from the Vault, whose sheet says why
  assert.equal(reopened(), 3);
  const newest = walk(drawn[2]).find((n) => n.dataset?.secret === "github");
  assert.deepEqual(walk(newest).find((n) => n.className === "provider-sub")?.textContent, "api.github.com, uploads.github.com", "the sheet shows what the Vault holds now");
  assert.match(walk(newest).find((n) => n.className.includes("secret-said") && !n.hidden)?.textContent ?? "", /changed since you read it/);
});

test("remove names the revision its sheet showed, and a change since is refused", async () => {
  const sent = [];
  const vaultApi = async (method, path) => {
    if (method === "GET") return { secrets: [github()] };
    sent.push({ method, path });
    throw new ApiError(409, "github changed since you read it: look at it again");
  };
  const drawn = [];
  const { secretsSection, reopened } = setup(null, undefined, vaultApi, (ui) => drawn.push(ui.secretsSection({ secrets: [github()] })));
  const card = walk(secretsSection({ secrets: [github()] })).find((n) => n.dataset?.secret === "github");
  walk(card).find((n) => n.dataset?.action === "remove-secret").onclick();
  await walk(card).find((n) => n.dataset?.action === "confirm-remove-secret").onclick();
  assert.deepEqual(sent, [{ method: "DELETE", path: "/api/vault/github?held=rev1" }]);
  assert.equal(reopened(), 1);
  const newest = walk(drawn[0]).find((n) => n.dataset?.secret === "github");
  assert.match(walk(newest).find((n) => n.className.includes("secret-said") && !n.hidden)?.textContent ?? "", /changed since/);
});

test("a write queued behind one that redrew the page says what went wrong in the sheet drawn since", async () => {
  let held = github();
  let n = 1;
  const vaultApi = async (method, _path, body) => {
    if (method === "GET") return { secrets: [structuredClone(held)] };
    await new Promise((r) => setTimeout(r, 5));
    if (body.hosts.length > 8) throw new ApiError(400, "your vault sends secrets to at most 8 hosts, and this would make 9");
    held = { ...held, agents: body.agents, revision: `rev${++n}` };
    return structuredClone(held);
  };
  const drawn = [];
  const { secretsSection } = setup(null, undefined, vaultApi, (ui) => drawn.push(ui.secretsSection({ secrets: [structuredClone(held)] })));
  const card = walk(secretsSection({ secrets: [github()] })).find((x) => x.dataset?.secret === "github");
  const hostsForm = walk(card).find((x) => x.className.includes("secret-hosts-form"));
  walk(hostsForm).find((x) => x.tag === "input").value = Array.from({ length: 9 }, (_, i) => `h${i}.example.com`).join(", ");
  await Promise.all([walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick(), hostsForm.onsubmit({ preventDefault() {} })]);
  assert.equal(drawn.length, 1, "the toggle landed and drew the page again");
  const newest = walk(drawn[0]).find((x) => x.dataset?.secretSheet === "github");
  assert.equal(newest.open, true, "the sheet its edit was made in, drawn again");
  assert.match(sheetSays(newest), /at most 8 hosts/);
  assert.equal(line(drawn[0], "github"), "");
});

test("a failure while the page is drawn again waits for the sheet drawn next", async () => {
  let held = github();
  let n = 1;
  const vaultApi = async (method, _path, body) => {
    if (method === "GET") return { secrets: [structuredClone(held)] };
    await new Promise((r) => setTimeout(r, 5));
    if (body.hosts.length > 8) throw new ApiError(400, "your vault sends secrets to at most 8 hosts, and this would make 9");
    held = { ...held, agents: body.agents, revision: `rev${++n}` };
    return structuredClone(held);
  };
  const drawn = [];
  let first;
  // the toggle's redraw takes the old page away at once, and draws the new one only later ("Loading…")
  const { secretsSection } = setup(null, undefined, vaultApi, async (ui) => {
    for (const x of walk(first)) x.isConnected = false;
    await new Promise((r) => setTimeout(r, 30));
    drawn.push(ui.secretsSection({ secrets: [structuredClone(held)] }));
  });
  first = secretsSection({ secrets: [github()] });
  const card = walk(first).find((x) => x.dataset?.secret === "github");
  const hostsForm = walk(card).find((x) => x.className.includes("secret-hosts-form"));
  walk(hostsForm).find((x) => x.tag === "input").value = Array.from({ length: 9 }, (_, i) => `h${i}.example.com`).join(", ");
  await Promise.all([walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick(), hostsForm.onsubmit({ preventDefault() {} })]);
  await new Promise((r) => setTimeout(r, 0));
  const newest = walk(drawn[0]).find((x) => x.dataset?.secretSheet === "github");
  assert.equal(newest.open, true);
  assert.match(sheetSays(newest), /at most 8 hosts/);
  assert.equal(line(drawn[0], "github"), "", "said once: in the sheet");
});

test("a write refused for a secret removed elsewhere says so in the section, with no sheet to say it", async () => {
  const vaultApi = async (method) => {
    if (method === "GET") return { secrets: [] };
    throw new ApiError(409, "github changed since you read it: look at it again");
  };
  const drawn = [];
  const { secretsSection } = setup(null, undefined, vaultApi, (ui) => drawn.push(ui.secretsSection({ secrets: [] })));
  const card = walk(secretsSection({ secrets: [github()] })).find((x) => x.dataset?.secret === "github");
  for (const x of walk(card)) x.isConnected = false;
  const replaceForm = walk(card).find((x) => x.className.includes("secret-replace-form"));
  walk(replaceForm).find((x) => x.tag === "input").value = "ghp_new";
  await replaceForm.onsubmit({ preventDefault() {} });
  assert.equal(drawn.length, 1);
  assert.match(walk(drawn[0]).find((x) => x.dataset?.secretSaid === "github")?.textContent ?? "", /changed since you read it/);
});

test("a refusal that comes after Settings was left says nothing, and opens nothing, on a later visit", async () => {
  let visit = 1;
  const asks = { now: () => visit, current: (v) => v === visit };
  let answer;
  const vaultApi = async (method) => {
    if (method === "GET") return { secrets: [github()] };
    await new Promise((r) => (answer = r));
    throw new ApiError(409, "github changed since you read it: look at it again");
  };
  const { secretsSection, reopened } = setup(null, undefined, vaultApi, null, asks);
  const card = walk(secretsSection({ secrets: [github()] })).find((x) => x.dataset?.secret === "github");
  const toggled = walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick();
  while (!answer) await new Promise((r) => setTimeout(r, 1));
  // Settings left and opened again before the Vault answered
  visit = 2;
  const later = secretsSection({ secrets: [github()] });
  answer();
  await toggled;
  assert.equal(reopened(), 0, "nothing drawn again for a visit that ended");
  const again = secretsSection({ secrets: [github()] });
  for (const page of [later, again]) {
    assert.equal(walk(page).some((x) => x.className.includes("secret-said") && !x.hidden), false);
    assert.equal(walk(page).some((x) => x.open), false);
  }
});

// Add's form, with a secret typed in, that fails once `fail()` is called
function failingAdd() {
  let fail;
  const vaultApi = async (method) => {
    if (method === "GET") return { secrets: [] };
    await new Promise((r) => (fail = r));
    throw new ApiError(400, "your vault sends secrets to at most 8 hosts, and this would make 9");
  };
  const ui = setup(null, undefined, vaultApi);
  const first = ui.secretsSection({ secrets: [] });
  const form = walk(walk(first).find((x) => x.dataset?.addSecret === "1")).find((x) => x.tag === "form");
  walk(form).find((x) => x.dataset?.field === "name").value = "stripe";
  walk(form).find((x) => x.dataset?.field === "value").value = "sk_test_123";
  return { ...ui, first, submit: () => form.onsubmit({ preventDefault() {} }), fail: async () => {
    while (!fail) await new Promise((r) => setTimeout(r, 1));
    fail();
  } };
}
const addOf = (page) => walk(page).find((x) => x.dataset?.addSecret === "1");
const openAdd = (page) => walk(page).find((x) => x.dataset?.action === "add-secret").onclick();

test("Add's failure in its open form is said there", async () => {
  const { first, submit, fail } = failingAdd();
  openAdd(first);
  const added = submit();
  await fail();
  await added;
  assert.match(sheetSays(addOf(first)), /at most 8 hosts/);
  assert.equal(line(first, ""), "");
});

test("Add's failure as the page is drawn again is said in the page drawn next", async () => {
  const { secretsSection, first, submit, fail } = failingAdd();
  openAdd(first);
  const added = submit();
  // another write's redraw takes the page away before Add's answer comes
  for (const x of walk(first)) x.isConnected = false;
  await fail();
  await added;
  const next = secretsSection({ secrets: [] });
  assert.match(line(next, ""), /at most 8 hosts/);
});

test("Add's failure after the page was drawn again is a line that stays through redraws until Add opens", async () => {
  const { secretsSection, first, submit, fail } = failingAdd();
  openAdd(first);
  const added = submit();
  for (const x of walk(first)) x.isConnected = false;
  const next = secretsSection({ secrets: [] });
  await fail();
  await added;
  assert.equal(addOf(next).open, false, "nothing opens by itself");
  assert.match(line(next, ""), /at most 8 hosts/);
  // another redraw (an edit saved elsewhere on the page) keeps it
  for (const x of walk(next)) x.isConnected = false;
  const again = secretsSection({ secrets: [] });
  assert.match(line(again, ""), /at most 8 hosts/);
  openAdd(again);
  assert.match(sheetSays(addOf(again)), /at most 8 hosts/, "it moves into the form as it opens");
  assert.equal(line(again, ""), "");
  addOf(again).close();
  openAdd(again);
  assert.equal(sheetSays(addOf(again)), "", "said once");
});

test("a failure that comes after Settings was left says nothing on a later visit; in its own, its sheet says it", async () => {
  let visit = 1;
  const asks = { now: () => visit, current: (v) => v === visit };
  let answer;
  const vaultApi = async (method) => {
    if (method === "GET") return { secrets: [github()] };
    await new Promise((r) => (answer = r));
    throw new ApiError(503, "the Vault could not be reached");
  };
  const { secretsSection } = setup(null, undefined, vaultApi, null, asks);
  const card = walk(secretsSection({ secrets: [github()] })).find((x) => x.dataset?.secret === "github");
  const toggled = walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick();
  while (!answer) await new Promise((r) => setTimeout(r, 1));
  visit = 2;
  const later = secretsSection({ secrets: [github()] });
  answer();
  await toggled;
  assert.equal(walk(later).some((x) => x.className.includes("secret-said") && !x.hidden && x.textContent), false);
  assert.equal(walk(later).some((x) => x.open), false);

  // in its own visit, with the sheet open, the sheet says it
  const now = walk(later).find((x) => x.dataset?.secret === "github");
  const sheet = walk(now).find((x) => x.dataset?.secretSheet === "github");
  walk(now).find((x) => x.dataset?.action === "open").onclick();
  answer = null;
  const toggledNow = walk(now).find((x) => x.dataset?.agent === "bea--k3x9").onclick();
  while (!answer) await new Promise((r) => setTimeout(r, 1));
  answer();
  await toggledNow;
  assert.match(sheetSays(sheet), /could not be reached/);
  assert.equal(line(later, "github"), "");

  // the sheet closed before the answer came: the section says it, and it is
  // the sheet's again when it opens
  answer = null;
  const toggledShut = walk(now).find((x) => x.dataset?.agent === "bea--k3x9").onclick();
  sheet.close();
  while (!answer) await new Promise((r) => setTimeout(r, 1));
  answer();
  await toggledShut;
  assert.match(line(later, "github"), /could not be reached/);
  walk(now).find((x) => x.dataset?.action === "open").onclick();
  assert.match(sheetSays(sheet), /could not be reached/);
  assert.equal(line(later, "github"), "");
});

test("a secret's refusal and Add's failure in one redraw open one sheet, and Add's is a line", async () => {
  let held = github();
  let gone;
  const away = new Promise((r) => (gone = r));
  const vaultApi = async (method, path) => {
    if (method === "GET") return { secrets: [structuredClone(held)] };
    if (path.endsWith("/github")) {
      held = { ...held, revision: "rev9" };
      throw new ApiError(409, "github changed since you read it: look at it again");
    }
    await away;
    throw new ApiError(400, "your vault sends secrets to at most 8 hosts, and this would make 9");
  };
  const drawn = [];
  let first;
  let add;
  const { secretsSection } = setup(null, undefined, vaultApi, async (ui) => {
    // Add fails while the page is away
    for (const x of walk(first)) x.isConnected = false;
    gone();
    await add;
    drawn.push(ui.secretsSection({ secrets: [structuredClone(held)] }));
    await new Promise((r) => setTimeout(r, 0));
  });
  first = secretsSection({ secrets: [github()] });
  const form = walk(addOf(first)).find((x) => x.tag === "form");
  walk(form).find((x) => x.dataset?.field === "name").value = "stripe";
  walk(form).find((x) => x.dataset?.field === "value").value = "sk_test_123";
  const card = walk(first).find((x) => x.dataset?.secret === "github");
  const toggled = walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick();
  add = form.onsubmit({ preventDefault() {} });
  await toggled;
  const page = drawn[0];
  const sheet = walk(page).find((x) => x.dataset?.secretSheet === "github");
  assert.equal(sheet.open, true, "the refused secret's sheet opens");
  assert.match(sheetSays(sheet), /changed since you read it/);
  assert.equal(addOf(page).open, false);
  assert.match(line(page, ""), /at most 8 hosts/);
});

test("a stale write whose redraw cannot read the Vault still says why, in the section", async () => {
  const vaultApi = async (method) => {
    if (method === "GET") return null;
    throw new ApiError(409, "github changed since you read it: look at it again");
  };
  const drawn = [];
  const { secretsSection } = setup(null, undefined, vaultApi, (ui) => drawn.push(ui.secretsSection(null)));
  const card = walk(secretsSection({ secrets: [github()] })).find((x) => x.dataset?.secret === "github");
  await walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick();
  assert.match(line(drawn[0], "github"), /changed since you read it/);
});

test("two failures for one secret while the page is away are both said", async () => {
  const errors = [new ApiError(503, "the Vault could not be reached"), new ApiError(400, "your vault sends secrets to at most 8 hosts, and this would make 9")];
  const vaultApi = async (method) => {
    if (method === "GET") return { secrets: [github()] };
    throw errors.shift();
  };
  const { secretsSection } = setup(null, undefined, vaultApi);
  const first = secretsSection({ secrets: [github()] });
  const card = walk(first).find((x) => x.dataset?.secret === "github");
  for (const x of walk(first)) x.isConnected = false;
  const hostsForm = walk(card).find((x) => x.className.includes("secret-hosts-form"));
  await Promise.all([walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick(), hostsForm.onsubmit({ preventDefault() {} })]);
  const next = secretsSection({ secrets: [github()] });
  const said = walk(next).filter((x) => x.dataset?.secretSaid === "github").map((x) => x.textContent).join(" | ");
  assert.match(said, /could not be reached/);
  assert.match(said, /at most 8 hosts/);
});

test("a failure said in an open sheet is said again in the sheet a redraw opens, until it is closed", async () => {
  const vaultApi = async (method) => {
    if (method === "GET") return { secrets: [github()] };
    throw new ApiError(503, "the Vault could not be reached");
  };
  const { secretsSection } = setup(null, undefined, vaultApi);
  const first = secretsSection({ secrets: [github()] });
  const card = walk(first).find((x) => x.dataset?.secret === "github");
  walk(card).find((x) => x.dataset?.action === "open").onclick();
  await walk(card).find((x) => x.dataset?.agent === "bea--k3x9").onclick();
  assert.match(sheetSays(walk(card).find((x) => x.dataset?.secretSheet === "github")), /could not be reached/);
  // a queued write's success draws the page again before the person reads it
  for (const x of walk(first)) x.isConnected = false;
  const next = secretsSection({ secrets: [github()] });
  await new Promise((r) => setTimeout(r, 0));
  const sheet = walk(next).find((x) => x.dataset?.secretSheet === "github");
  assert.equal(sheet.open, true);
  assert.match(sheetSays(sheet), /could not be reached/);
  sheet.close();
  assert.equal(line(next, "github"), "", "read once it closed");
  walk(next).find((x) => x.dataset?.action === "open").onclick();
  assert.equal(sheetSays(sheet), "");
});

test("two edits at once go one after the other, each onto what the last left", async () => {
  // the Vault: each PUT makes a new revision, and refuses one read before it
  let held = github();
  let n = 1;
  const refused = [];
  const vaultApi = async (method, _path, body) => {
    if (method === "GET") return { secrets: [structuredClone(held)] };
    await new Promise((r) => setTimeout(r, 5));
    if (body.held !== held.revision) {
      refused.push(body);
      throw new Error("changed");
    }
    held = { ...held, agents: body.agents, revision: `rev${++n}` };
    return structuredClone(held);
  };
  const { secretsSection } = setup(null, [{ fragment: "ada--k3x9" }, { fragment: "bea--k3x9" }, { fragment: "cy--k3x9" }], vaultApi);
  const card = walk(secretsSection({ secrets: [github()] })).find((x) => x.dataset?.secret === "github");
  const bea = walk(card).find((x) => x.dataset?.agent === "bea--k3x9");
  const cy = walk(card).find((x) => x.dataset?.agent === "cy--k3x9");
  await Promise.all([bea.onclick(), cy.onclick()]);
  assert.deepEqual(refused, []);
  assert.deepEqual(held.agents, ["ada--k3x9", "bea--k3x9", "cy--k3x9"], "neither grant lost");
});

test("updating hosts keeps value, replacing value clears masked input, and remove requires confirmation", async () => {
  const { secretsSection, calls } = setup({ secrets: [github()] });
  const s = secretsSection({ secrets: [github()] });
  const card = walk(s).find((n) => n.dataset?.secret === "github");

  // Update hosts
  const hostsForm = walk(card).find((n) => n.className.includes("secret-hosts-form"));
  const hostsInput = walk(hostsForm).find((n) => n.tag === "input");
  hostsInput.value = "api.github.com, uploads.github.com";
  await hostsForm.onsubmit({ preventDefault() {} });
  assert.equal(calls[0].method, "PUT");
  assert.equal("value" in calls[0].body, false);
  assert.deepEqual(calls[0].body.hosts, ["api.github.com", "uploads.github.com"]);

  // Replace value (masked; cleared once saved)
  const replaceForm = walk(card).find((n) => n.className.includes("secret-replace-form"));
  const valueInput = walk(replaceForm).find((n) => n.tag === "input");
  assert.equal(valueInput.type, "password");
  valueInput.value = "ghp_rotated_999";
  await replaceForm.onsubmit({ preventDefault() {} });
  assert.equal(calls[1].body.value, "ghp_rotated_999");
  assert.equal(valueInput.value, "", "masked input cleared once saved");

  // Two-step remove
  const rm = walk(card).find((n) => n.dataset?.action === "remove-secret");
  rm.onclick();
  assert.equal(calls.length, 2, "first click asks for confirmation");
  const confirm = walk(card).find((n) => n.dataset?.action === "confirm-remove-secret");
  assert.ok(confirm, "confirm button appeared");
  await confirm.onclick();
  assert.equal(calls[2].method, "DELETE");
  assert.equal(calls[2].path, "/api/vault/github?held=rev1");
});

test("Add secret submits name, masked value, hosts, and selected agents, then clears password input", async () => {
  const { secretsSection, calls, reopened } = setup();
  const s = secretsSection({ secrets: [] });
  const dialog = walk(s).find((n) => n.dataset?.addSecret === "1");
  const form = walk(dialog).find((n) => n.tag === "form");
  const nameInput = walk(form).find((n) => n.dataset?.field === "name");
  const valueInput = walk(form).find((n) => n.dataset?.field === "value");
  const hostsInput = walk(form).find((n) => n.dataset?.field === "hosts");
  assert.equal(valueInput.type, "password");
  nameInput.value = "stripe";
  valueInput.value = "sk_test_123";
  hostsInput.value = "api.stripe.com";
  await form.onsubmit({ preventDefault() {} });
  assert.equal(calls.length, 1);
  assert.equal(calls[0].method, "PUT");
  assert.equal(calls[0].path, "/api/vault/stripe");
  assert.deepEqual(calls[0].body, { value: "sk_test_123", hosts: ["api.stripe.com"], agents: ["ada--k3x9"], held: "none" }, "only as a new secret");
  assert.equal(valueInput.value, "", "value cleared after save");
  assert.equal(reopened(), 1);
});

test("Add secret never takes a name already kept: a PUT would set it whole", async () => {
  const { secretsSection, calls } = setup({ secrets: [github()] });
  const dialog = walk(secretsSection({ secrets: [github()] })).find((n) => n.dataset?.addSecret === "1");
  const form = walk(dialog).find((n) => n.tag === "form");
  walk(form).find((n) => n.dataset?.field === "name").value = "GitHub";
  walk(form).find((n) => n.dataset?.field === "value").value = "ghp_other";
  await form.onsubmit({ preventDefault() {} });
  assert.equal(calls.length, 0);
  const said = walk(form).find((n) => n.className.includes("secret-said") && !n.hidden);
  assert.match(said.textContent, /already keep github/);
});

test("edits preserve lent apps on every PUT and allow removing the last agent while an app uses the secret", async () => {
  const apps = [{ app: "telegram--k3x9", key: "TELEGRAM_BOT_TOKEN" }];
  const lent = () => ({ ...github(), name: "bot", hosts: ["api.telegram.org"], apps });
  const { secretsSection, calls } = setup({ secrets: [lent()] });
  const card = walk(secretsSection({ secrets: [lent()] })).find((n) => n.dataset?.secret === "bot");
  const foot = walk(card).find((n) => n.className === "provider-foot");
  assert.equal(foot.textContent, "1 agent · 1 app");

  // Save hosts keeps apps
  const hostsForm = walk(card).find((n) => n.className.includes("secret-hosts-form"));
  walk(hostsForm).find((n) => n.tag === "input").value = "api.telegram.org, uploads.telegram.org";
  await hostsForm.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls[0].body, {
    hosts: ["api.telegram.org", "uploads.telegram.org"],
    place: {},
    agents: ["ada--k3x9"],
    apps,
    held: "rev1",
  });

  // Replace value keeps apps
  const replaceForm = walk(card).find((n) => n.className.includes("secret-replace-form"));
  walk(replaceForm).find((n) => n.tag === "input").value = "bot_rotated";
  await replaceForm.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls[1].body, {
    value: "bot_rotated",
    hosts: ["api.telegram.org"],
    place: {},
    agents: ["ada--k3x9"],
    apps,
    held: "rev1",
  });

  // Toggling off the only agent is allowed when an app still uses the secret, and keeps apps
  await walk(card).find((n) => n.dataset?.agent === "ada--k3x9").onclick();
  assert.deepEqual(calls[2].body, {
    hosts: ["api.telegram.org"],
    place: {},
    agents: [],
    apps,
    held: "rev1",
  });
});

test("an agent made again since it was granted shows without access, and only turning it on grants it as it is now (FIN-678)", async () => {
  // bea--k3x9 was granted as an earlier life of its name; ada--k3x9 as the one it is
  const remade = () => ({ ...github(), agents: ["ada--k3x9", "bea--k3x9"], lives: { agents: { "ada--k3x9": "npub-ada", "bea--k3x9": "npub-bea-before" }, apps: {} } });
  const agents = [{ fragment: "ada--k3x9", identity: "npub-ada" }, { fragment: "bea--k3x9", identity: "npub-bea-now" }];
  const { secretsSection, calls } = setup({ secrets: [remade()] }, agents);
  const page = secretsSection({ secrets: [remade()] });
  const card = walk(page).find((n) => n.dataset?.secret === "github");
  assert.equal(walk(card).find((n) => n.className === "provider-foot")?.textContent, "1 agent", "the agent made again is not counted");
  assert.equal(walk(card).find((n) => n.dataset?.agent === "ada--k3x9").getAttribute("aria-pressed"), "true");
  const bea = walk(card).find((n) => n.dataset?.agent === "bea--k3x9");
  assert.equal(bea.getAttribute("aria-pressed"), "false", "made again since: no access");
  assert.equal(walk(card).find((n) => n.dataset?.remade)?.dataset.remade, "bea--k3x9");
  assert.equal(walk(card).find((n) => n.dataset?.remade === "ada--k3x9"), undefined);
  // an edit of its hosts names the agents as they are, and renews none
  const hostsForm = walk(card).find((n) => n.className.includes("secret-hosts-form"));
  walk(hostsForm).find((n) => n.tag === "input").value = "api.github.com, uploads.github.com";
  await hostsForm.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls[0].body, { hosts: ["api.github.com", "uploads.github.com"], place: {}, agents: ["ada--k3x9", "bea--k3x9"], held: "rev1" });
  // turning it on renews it: granted as it is now
  await bea.onclick();
  assert.deepEqual(calls[1].body, { hosts: ["api.github.com"], place: {}, agents: ["ada--k3x9", "bea--k3x9"], renew: ["bea--k3x9"], held: "rev1" });
  // turning off an agent granted as it is renews nothing
  await walk(card).find((n) => n.dataset?.agent === "ada--k3x9").onclick();
  assert.deepEqual(calls[2].body, { hosts: ["api.github.com"], place: {}, agents: ["bea--k3x9"], held: "rev1" });
});

test("Settings left open draw Secrets again when an agent is made again under its name, and only then (FIN-678)", () => {
  const sec = () => ({ ...github(), agents: ["ada--k3x9", "bea--k3x9"], lives: { agents: { "ada--k3x9": "npub-ada", "bea--k3x9": "npub-bea-before" }, apps: {} } });
  const agents = [{ fragment: "ada--k3x9", identity: "npub-ada" }, { fragment: "bea--k3x9", identity: "npub-bea-before" }];
  const { secretsSection, secretsChanged } = setup({ secrets: [sec()] }, agents);
  const page = secretsSection({ secrets: [sec()] });
  const switchOf = (root, f) => walk(root).find((n) => n.dataset?.agent === f);
  assert.equal(switchOf(page, "bea--k3x9").getAttribute("aria-pressed"), "true");
  // the computer read again, no agent changed: nothing drawn again
  secretsChanged();
  assert.equal(page.replacedBy, undefined);
  // bea made again under its name: the computer's view names another identity
  agents[1] = { fragment: "bea--k3x9", identity: "npub-bea-now" };
  secretsChanged();
  const next = page.replacedBy;
  assert.ok(next, "drawn again in place");
  assert.equal(switchOf(next, "bea--k3x9").getAttribute("aria-pressed"), "false", "the new bea has no access");
  assert.equal(walk(next).find((n) => n.dataset?.remade)?.dataset.remade, "bea--k3x9");
  assert.equal(walk(next).find((n) => n.className === "provider-foot")?.textContent, "1 agent");
  // once per change
  secretsChanged();
  assert.equal(next.replacedBy, undefined);
});

// An org's keys (FIN-1299): its admin keeps them under Settings → Org, each
// for the people of it they choose, at /api/vault/org; a person a key names
// sees it under Secrets as their org's, with nothing to change.
const ADA = "npub1ada";
const BEA = "npub1bea";
const GONE = "npub1gone";
const acme = { id: "org-0123456789abcdef", members: [{ id: "mem-1", person: ADA, email: "ada@example.com" }, { id: "mem-2", person: BEA, email: "bea@example.com" }, { id: "mem-3", person: null, email: "offered@example.com" }] };
const mailchimp = () => ({ name: "mailchimp", hosts: ["us1.api.mailchimp.com"], place: {}, agents: [], people: [ADA], setAt: 1700000000000, revision: "rev1" });
const orgVault = (secrets, admin = true, id = "org-0123456789abcdef") => ({ org: "Acme", id, admin, secrets });
// the org's Keys, drawn into its section (billing.js `withKeys`): here, into a box of its own
const section = (nodes) => (nodes ? Object.assign(new Node("section", "settings-section"), { children: nodes }) : null);

test("an org's admin chooses who of its people may use each key, at /api/vault/org, and never names an agent", async () => {
  const { orgKeys, calls, reopened } = setup();
  assert.equal(section(orgKeys(orgVault([mailchimp()], false), acme)), null, "a person who is no admin keeps no keys here");
  assert.equal(section(orgKeys(orgVault([mailchimp()], true, "org-fedcba9876543210"), acme)), null, "keys read for one org, people for another (moved between the reads): nothing to write with");
  const box = section(orgKeys(orgVault([mailchimp()]), acme));
  // Connections' pattern: its head, its cards, the row that adds one, each the section's own
  assert.deepEqual(box.children.map((n) => [n.tag, n.className]), [["header", "provider-group-head"], ["div", "provider-grid"], ["div", "add-row"], ["dialog", "provider-sheet secret-sheet"]]);
  assert.equal(box.children[0].id, "settings-org-keys");
  const card = walk(box).find((n) => n.dataset?.secret === "mailchimp");
  assert.equal(card.dataset.org, "Acme");
  assert.ok(walk(card).some((n) => n.className === "provider-foot" && n.textContent === "1 person"));
  // one it names who has left the org counts for no one
  const left = walk(section(orgKeys(orgVault([{ ...mailchimp(), people: [ADA, BEA, GONE] }]), acme))).find((n) => n.className === "provider-foot");
  assert.equal(left.textContent, "2 people", "its people still in the org");
  // one naming no one still in the org is in use by no one, and says so
  const none = walk(section(orgKeys(orgVault([{ ...mailchimp(), people: [GONE] }]), acme)));
  assert.equal(none.find((n) => n.className === "provider-foot").textContent, "No one selected");
  assert.equal(none.find((n) => n.className === "provider-state-name").textContent, "No one selected");
  assert.ok(none.some((n) => n.className === "provider-light"), "its light off");
  const switches = walk(card).filter((n) => n.className === "provider-switch");
  assert.deepEqual(switches.map((n) => [n.dataset.person, n.getAttribute("aria-pressed")]), [[ADA, "true"], [BEA, "false"]], "those who said yes, not an offer");
  await switches[1].onclick();
  assert.deepEqual(calls[0], { method: "PUT", path: "/api/vault/org/mailchimp?org=org-0123456789abcdef", body: { hosts: ["us1.api.mailchimp.com"], place: {}, people: [ADA, BEA], held: "rev1" } });
  await switches[0].onclick();
  assert.deepEqual(calls[1].body.people, [], "the last person let go: the key stays, for no one");
  // a new value, under the same name: the next use takes it
  const replace = walk(card).find((n) => n.className === "provider-key secret-replace-form");
  walk(replace).find((n) => n.tag === "input").value = "mc-key-2";
  await replace.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls[2], { method: "PUT", path: "/api/vault/org/mailchimp?org=org-0123456789abcdef", body: { value: "mc-key-2", hosts: ["us1.api.mailchimp.com"], place: {}, people: [ADA], held: "rev1" } });
  // removed, onto what its sheet showed
  walk(card).find((n) => n.dataset?.action === "remove-secret").onclick();
  await walk(card).find((n) => n.dataset?.action === "confirm-remove-secret").onclick();
  assert.deepEqual([calls[3].method, calls[3].path], ["DELETE", "/api/vault/org/mailchimp?org=org-0123456789abcdef&held=rev1"]);
  assert.equal(reopened(), 4);
});

test("an org's key is added for the people chosen, or for no one yet, never over one it keeps", async () => {
  const { orgKeys, calls } = setup();
  const box = section(orgKeys(orgVault([mailchimp()]), acme));
  const dialog = walk(box).find((n) => n.dataset?.addSecret === "org");
  const form = walk(dialog).find((n) => n.tag === "form");
  const field = (f) => walk(form).find((n) => n.dataset?.field === f);
  field("name").value = "mailchimp";
  field("value").value = "v";
  await form.onsubmit({ preventDefault() {} });
  assert.equal(calls.length, 0, "a name it keeps");
  assert.match(sheetSays(dialog), /Your org already keeps a key named mailchimp/);
  field("name").value = "sendgrid";
  field("hosts").value = "api.sendgrid.com";
  walk(form).find((n) => n.dataset?.person === BEA).onclick();
  await form.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls[0], { method: "PUT", path: "/api/vault/org/sendgrid?org=org-0123456789abcdef", body: { value: "v", hosts: ["api.sendgrid.com"], people: [BEA], held: "none" } });
  assert.equal(field("value").value, "", "cleared once saved");
});

test("one who left the org is shown without access, with no switch to show on, and let go as the key is next set", async () => {
  const { orgKeys, calls } = setup();
  const box = section(orgKeys(orgVault([{ ...mailchimp(), people: [ADA, GONE] }]), acme));
  const card = walk(box).find((n) => n.dataset?.secret === "mailchimp");
  assert.ok(walk(card).some((n) => n.textContent === "No longer in your org: their agents can't use it"));
  const gone = walk(card).find((n) => n.dataset?.person === GONE);
  assert.deepEqual([gone.className, gone.textContent, gone.getAttribute("aria-pressed")], ["quiet", "Remove", null], "a button to take them off, not a switch left on");
  const hosts = walk(card).find((n) => n.className === "provider-key secret-hosts-form");
  walk(hosts).find((n) => n.tag === "input").value = "us2.api.mailchimp.com";
  await hosts.onsubmit({ preventDefault() {} });
  assert.deepEqual(calls[0].body.people, [ADA], "the org's people alone: none it would refuse");
});

test("an org's admin named on its key is told why an edit is refused in the sheet they have open, not in the read-only row beside it", async () => {
  const vaultApi = async (method) => {
    if (method === "GET") return { secrets: [] };
    throw Object.assign(new Error("at most 8 hosts"), { status: 400 });
  };
  const { orgKeys, secretsSection } = setup(null, undefined, vaultApi, null, undefined, false, [], { id: ADA });
  const keys = section(orgKeys(orgVault([mailchimp()]), acme));
  // Settings draws its Secrets too, where the same key is theirs to read
  secretsSection({ secrets: [] }, null, orgVault([mailchimp()]));
  const card = walk(keys).find((n) => n.dataset?.secret === "mailchimp");
  walk(card).find((n) => n.dataset?.action === "open").onclick();
  const sheet = walk(card).find((n) => n.tag === "dialog");
  assert.equal(sheet.open, true);
  const hosts = walk(card).find((n) => n.className === "provider-key secret-hosts-form");
  walk(hosts).find((n) => n.tag === "input").value = "us2.api.mailchimp.com";
  await hosts.onsubmit({ preventDefault() {} });
  assert.match(sheetSays(sheet), /at most 8 hosts/);
});

test("a person an org's key names sees it under Secrets, apart, as their org's, with nothing to press; one naming others not at all", () => {
  const { secretsSection } = setup(undefined, undefined, null, null, undefined, false, [], { id: ADA });
  const other = { ...mailchimp(), name: "sendgrid", people: [BEA] };
  const hostless = { ...mailchimp(), name: "linear", hosts: [] };
  const s = secretsSection({ secrets: [github()] }, null, orgVault([mailchimp(), other, hostless]));
  const card = walk(s).find((n) => n.dataset?.secret === "mailchimp");
  assert.equal(card.dataset.org, "Acme");
  assert.ok(walk(card).some((n) => n.className === "provider-foot" && n.textContent === "Your agents can use it"));
  // one with no host yet goes nowhere, so it says so rather than "can use it"
  const idle = walk(s).find((n) => n.dataset?.secret === "linear");
  assert.equal(walk(idle).find((n) => n.className === "provider-foot").textContent, "Your agents can't use it yet");
  // under a head of its own, after their own secrets and the row that adds one
  const kids = s.children.map((n) => n.className);
  const head = s.children.find((n) => n.id === "settings-org-keys-yours");
  assert.equal(walk(head).find((n) => n.tag === "h3").textContent, "From your org");
  assert.ok(kids.indexOf("add-row") < s.children.indexOf(head) && s.children.indexOf(head) < s.children.indexOf(walk(s).find((n) => n.className === "provider-grid" && n.children.includes(card))));
  // straight after the row, so the space above a group's head applies (its sheets go last)
  assert.equal(s.children[s.children.indexOf(head) - 1].className, "add-row");
  assert.deepEqual(walk(card).filter((n) => n.tag === "button" || n.tag === "dialog" || n.tag === "input"), [], "no value, no edit");
  assert.equal(walk(s).find((n) => n.dataset?.secret === "sendgrid"), undefined);
  assert.ok(walk(s).find((n) => n.dataset?.secret === "github" && !n.dataset.org), "their own beside it");
});

const linkedAccounts = () => ({
  providers: [
    {
      provider: "google",
      name: "Google",
      kind: "connection",
      state: "connected",
      accounts: [
        { id: "acct_1", account: "alice@work.test", nickname: "Work", state: "connected", granted: ["gmail.readonly"] },
        { id: "acct_2", account: "alice@home.test", state: "needs_reauthorization", granted: ["gmail.readonly"] },
        { id: "acct_3", account: "alice@old.test", state: "not_connected" },
      ],
    },
    { provider: "linear", name: "Linear", kind: "connection", state: "connected", account: "alice@linear.test", granted: ["read"] },
    { provider: "openrouter", name: "OpenRouter", kind: "own", state: "set" },
  ],
});

test("availableConnections and connectionStatus read the account's state from the connections listing alone", () => {
  const avail = availableConnections(linkedAccounts());
  assert.deepEqual(avail.map((c) => [c.provider, c.account, c.label]), [
    ["google", "acct_1", "Google · Work"],
    ["linear", null, "Linear · alice@linear.test"],
  ]);
  const active = connectionStatus({ connection: { provider: "google", account: "acct_1" } }, linkedAccounts());
  assert.equal(active.active, true);
  assert.equal(active.accountLabel, "Work");
  assert.equal(active.stateLabel, "Connected");

  // a single-account lend is its provider's slot: connected again, it is the one used
  const single = connectionStatus({ connection: { provider: "linear" } }, linkedAccounts());
  assert.equal(single.active, true);

  const reauth = connectionStatus({ connection: { provider: "google", account: "acct_2" } }, linkedAccounts());
  assert.equal(reauth.needsConnect, true);
  assert.equal(reauth.stateLabel, "Reconnect required");

  // listed but not connected (its disconnect under way, or fenced): connecting it again revives it
  const fenced = connectionStatus({ connection: { provider: "google", account: "acct_3" } }, linkedAccounts());
  assert.equal(fenced.needsConnect, true);
  assert.equal(fenced.stateLabel, "Not connected");
  const off = linkedAccounts();
  off.providers[1].state = "not_connected";
  assert.equal(connectionStatus({ connection: { provider: "linear" } }, off).needsConnect, true, "a single-account lend waits for its provider's account");

  // one of several no longer listed: its disconnect ended it; connected again, it is a new account
  const gone = connectionStatus({ connection: { provider: "google", account: "acct_9" } }, linkedAccounts());
  assert.equal(gone.needsConnect, false);
  assert.equal(gone.gone, true);
  assert.equal(gone.stateLabel, "Account disconnected");

  assert.equal(connectionStatus({ connection: { provider: "gone" } }, linkedAccounts()).stateLabel, "Provider unavailable");
  assert.equal(connectionStatus({ connection: { provider: "linear" } }, null).stateLabel, "Couldn't check account");
});

test("Vault connected account card: an account of several disconnected says its lend ended with it", () => {
  const entry = {
    name: "google-old",
    hosts: [],
    place: {},
    agents: [],
    apps: [{ app: "cal--k3x9", key: "GOOGLE_TOKEN" }],
    connection: { provider: "google", account: "acct_9" },
    lives: { agents: {}, apps: { "cal--k3x9": "npub-cal" } },
    setAt: 1700000000000,
    revision: "rev-conn-9",
  };
  const { secretsSection } = setup({ secrets: [entry] }, undefined, null, null, undefined, false, [{ name: "cal--k3x9", title: "Calendar" }]);
  const card = walk(secretsSection({ secrets: [entry] }, linkedAccounts())).find((n) => n.dataset?.secret === "google-old");
  assert.ok(card, "card rendered");
  assert.ok(walk(card).some((n) => n.className === "provider-light warn"), "warned");
  assert.ok(walk(card).some((n) => n.textContent.includes("Account disconnected")), "says so");
  const sheet = walk(card).find((n) => n.dataset?.secretSheet === "google-old");
  assert.ok(walk(sheet).some((n) => n.textContent.includes("adds it as a new account")), "and that connecting it again is a new account");
  assert.ok(!walk(sheet).some((n) => n.textContent.includes("its apps use the account as soon as it is")), "never promises it comes back");
});

test("Vault connected account card: lend dialog (no preselected app), app removal, per-app renewal, embedded read-only", async () => {
  const apps = [
    { name: "cal--k3x9", title: "Calendar" },
    { name: "chute--k3x9", title: "Chute" },
    { name: "extra--k3x9", title: "Extra" },
  ];
  const entry = {
    name: "google-cal",
    hosts: [],
    place: {},
    agents: [],
    apps: [
      { app: "cal--k3x9", key: "GOOGLE_TOKEN" },
      { app: "chute--k3x9", key: "GOOGLE_TOKEN" },
    ],
    connection: { provider: "google", account: "acct_1" },
    lives: { agents: {}, apps: { "cal--k3x9": "npub-cal", "chute--k3x9": null } },
    setAt: 1700000000000,
    revision: "rev-conn-1",
  };

  // Embedded frame is strictly read-only for connected accounts too
  const emb = setup({ secrets: [entry] }, undefined, null, null, undefined, true, apps);
  const embSec = emb.secretsSection({ secrets: [entry] }, linkedAccounts());
  assert.ok(walk(embSec).some((n) => n.dataset?.secret === "google-cal"));
  assert.deepEqual(walk(embSec).filter((n) => n.tag === "button" || n.tag === "dialog" || n.tag === "select"), []);

  const { secretsSection, calls } = setup({ secrets: [entry] }, undefined, null, null, undefined, false, apps);
  const page = secretsSection({ secrets: [entry] }, linkedAccounts());
  const card = walk(page).find((n) => n.dataset?.secret === "google-cal");
  assert.ok(card, "connection card rendered");
  assert.ok(walk(card).some((n) => n.className === "provider-light on"), "lit while its account is connected");
  assert.ok(walk(card).some((n) => n.textContent.includes("Anyone you share an app with")), "sharing notice shown");
  assert.ok(!walk(card).some((n) => n.dataset?.action === "approve-connection"), "nothing to approve again");

  // Remove one app
  const rmApp = walk(card).find((n) => n.dataset?.action === "remove-app" && n.dataset?.app === "chute--k3x9");
  await rmApp.onclick();
  assert.deepEqual(calls[0].body, { connection: { provider: "google", account: "acct_1" }, apps: [{ app: "cal--k3x9", key: "GOOGLE_TOKEN" }], held: "rev-conn-1" });

  // Grant again: an app made again since, as it is now
  const renew = walk(card).find((n) => n.dataset?.action === "renew-app" && n.dataset?.app === "chute--k3x9");
  assert.equal(renew.disabled, false);
  await renew.onclick();
  assert.deepEqual(calls[1].body.renew, ["chute--k3x9"]);

  // Its account not connected: amber, told where to connect it, and its apps still editable
  const lapsed = setup({ secrets: [entry] }, undefined, null, null, undefined, false, apps);
  const lapsedLinked = linkedAccounts();
  lapsedLinked.providers[0].accounts[0].state = "needs_reauthorization";
  const lapsedCard = walk(lapsed.secretsSection({ secrets: [entry] }, lapsedLinked)).find((n) => n.dataset?.secret === "google-cal");
  assert.ok(walk(lapsedCard).some((n) => n.className === "provider-light warn"));
  assert.ok(walk(lapsedCard).some((n) => n.textContent.includes("Connect Google again in Settings → Connections")));
  const addSelect = walk(walk(lapsedCard).find((n) => n.className === "secret-app-form")).find((n) => n.dataset?.field === "app");
  assert.equal(addSelect.disabled, false);

  // Lend connected account dialog never preselects an app
  const dialog = walk(page).find((n) => n.dataset?.addConnection === "1");
  assert.ok(dialog, "lend connected account dialog rendered");
  const appSel = walk(dialog).find((n) => n.dataset?.field === "app");
  const submit = walk(dialog).find((n) => n.tag === "button" && n.type === "submit");
  assert.equal(appSel.value, "", "no app preselected");
  assert.equal(submit.disabled, true, "submit disabled until app chosen");
  appSel.value = "cal--k3x9";
  appSel.onchange();
  assert.equal(submit.disabled, false);
  const form = walk(dialog).find((n) => n.tag === "form");
  await form.onsubmit({ preventDefault() {} });
  assert.equal(calls[2].method, "PUT");
  assert.equal(calls[2].path, "/api/vault/google-cal-2");
  assert.deepEqual(calls[2].body, {
    connection: { provider: "google", account: "acct_1" },
    apps: [{ app: "cal--k3x9", key: "GOOGLE_TOKEN" }],
    held: "none",
  });
});
