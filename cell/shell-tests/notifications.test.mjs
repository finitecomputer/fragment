// cell/shell/notifications.js: the Option B notification bell, unread count,
// relative time formatting, quiet/banner inclusion, optimistic mark-read and
// dismiss (with rollback on failure), Vault field-notice routing, mobile
// sidebar toggle badge sync, and changelog link behavior. Run by `cargo xtask check`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { agoShort, bellNotices, unreadCount, createNotifications } from "../shell/notifications.js";

test("agoShort formats relative notice timestamps cleanly", () => {
  const now = 1_700_000_000_000;
  assert.equal(agoShort(now - 10_000, now), "now");
  assert.equal(agoShort(now - 5 * 60_000, now), "5m");
  assert.equal(agoShort(now - 3 * 3_600_000, now), "3h");
  assert.equal(agoShort(now - 2 * 86_400_000, now), "2d");
  assert.equal(agoShort(undefined, now), "");
});

test("bellNotices includes both banner and quiet notices, excludes mustAnswer and expired", () => {
  const now = 10_000;
  const all = [
    { id: "update:abc", kind: "update", quiet: false, read: false },
    { id: "announce:1", kind: "release", quiet: true, read: false },
    { id: "credit_low:2026-12", kind: "credit_low", quiet: true, read: true },
    { id: "move:old", kind: "move_offer", mustAnswer: true, read: false },
    { id: "spending", kind: "spending", until: { at: 9_000, said: "Clears" }, read: false },
    { id: "spending2", kind: "spending", until: { at: 20_000, said: "Clears" }, read: false },
  ];
  const shown = bellNotices(all, now);
  assert.deepEqual(shown.map((n) => n.id), ["update:abc", "announce:1", "credit_low:2026-12", "spending2"]);
  assert.equal(unreadCount(all, now), 3);
});

// Minimal DOM harness for testing createNotifications behavior without a browser.
function makeNode(tag, cls = "", text = "") {
  const listeners = new Map();
  const classes = new Set(cls ? cls.split(/\s+/).filter(Boolean) : []);
  const attrs = new Map();
  const node = {
    tagName: tag.toUpperCase(),
    className: cls || "",
    textContent: text ?? "",
    hidden: false,
    disabled: false,
    dataset: {},
    style: {},
    children: [],
    parentNode: null,
    classList: {
      add: (c) => classes.add(c),
      remove: (c) => classes.delete(c),
      toggle: (c, on) => (on ? classes.add(c) : classes.delete(c)),
      contains: (c) => classes.has(c),
    },
    setAttribute: (k, v) => attrs.set(k, String(v)),
    getAttribute: (k) => attrs.get(k) ?? null,
    getBoundingClientRect: () => ({ left: 160, right: 192, top: 16, bottom: 48 }),
    contains: (other) => {
      if (other === node) return true;
      return node.children.some((c) => c.contains?.(other));
    },
    closest: (sel) => {
      const tags = sel.split(",").map((s) => s.trim().toUpperCase());
      let cur = node;
      while (cur) {
        if (tags.includes(cur.tagName)) return cur;
        cur = cur.parentNode;
      }
      return null;
    },
    append(...kids) {
      for (const k of kids) {
        if (!k) continue;
        k.parentNode = node;
        node.children.push(k);
      }
    },
    replaceChildren(...kids) {
      node.children = [];
      node.append(...kids);
    },
    addEventListener(type, fn) {
      const list = listeners.get(type) ?? [];
      list.push(fn);
      listeners.set(type, list);
    },
    click(target = node) {
      const ev = { target, stopPropagation() {}, preventDefault() {} };
      if (typeof node.onclick === "function") node.onclick(ev);
      for (const fn of listeners.get("click") ?? []) fn(ev);
    },
    focus() {},
  };
  return node;
}

function findAll(root, pred, out = []) {
  if (pred(root)) out.push(root);
  for (const c of root.children ?? []) findAll(c, pred, out);
  return out;
}

function withFakeDom(fn) {
  const prevDoc = globalThis.document;
  const prevWidth = globalThis.innerWidth;
  globalThis.innerWidth = 1280;
  globalThis.document = {
    hidden: false,
    createElement: (tag) => makeNode(tag),
    createElementNS: (_ns, tag) => makeNode(tag),
    addEventListener: () => {},
  };
  return Promise.resolve()
    .then(fn)
    .finally(() => {
      globalThis.document = prevDoc;
      globalThis.innerWidth = prevWidth;
    });
}

test("createNotifications syncs sidebar toggle badge, routes Vault field actions to banner, and rolls back failed dismiss", async () => {
  await withFakeDom(async () => {
    const el = (tag, cls, text) => makeNode(tag, cls || "", text ?? "");
    const button = makeNode("button");
    const badge = makeNode("span");
    const toggleButton = makeNode("button");
    const toggleBadge = makeNode("span");
    const popover = makeNode("div");
    popover.hidden = true;

    let failDismiss = false;
    const calls = [];
    const focused = [];
    const acted = [];
    let current = [
      { id: "vault:1", kind: "vault_ask", quiet: false, read: false, dismissible: false, title: "Secret needed", field: { placeholder: "Paste key" }, actions: [{ label: "Save", post: "/api/vault/set", field: true }] },
      { id: "announce:1", kind: "announcement", quiet: true, read: false, dismissible: true, title: "Plain broadcast", text: "Hello everyone." },
    ];

    const bell = createNotifications({
      button,
      badge,
      toggleButton,
      toggleBadge,
      popover,
      el,
      api: async (method, path, body) => {
        calls.push({ method, path, body });
        if (path === "/api/notices/dismiss" && failDismiss) throw new Error("network");
        if (path === "/api/notices/read") {
          for (const id of body.ids) {
            const hit = current.find((n) => n.id === id);
            if (hit) hit.read = true;
          }
        }
        if (path === "/api/notices/dismiss") {
          current = current.filter((n) => n.id !== body.id);
        }
        return { ok: true };
      },
      notices: () => current,
      changelog: () => "https://changelog.example.test",
      act: (n, a) => acted.push({ n, a }),
      focusBanner: (id) => focused.push(id),
      openLink: () => false,
      load: async () => bell.render(),
      timers: { setInterval: () => 1, clearInterval: () => {} },
      now: () => 1_700_000_000_000,
    });

    bell.render();
    assert.equal(badge.textContent, "2");
    assert.equal(badge.hidden, false);
    assert.equal(toggleBadge.textContent, "2");
    assert.equal(toggleBadge.hidden, false);
    assert.equal(toggleButton.getAttribute("aria-label"), "Show sidebar (2 unread notifications)");

    // Open popover: non-quiet notice shows Banner pill, quiet notice does not.
    // All unread -> no Unread/Earlier section headers yet.
    bell.toggle();
    const pills = findAll(popover, (n) => n.classList.contains("notif-pill"));
    assert.equal(pills.length, 1);
    assert.equal(pills[0].textContent, "Banner");
    assert.equal(findAll(popover, (n) => n.classList.contains("notif-section")).length, 0);

    // Click unread plain broadcast row directly -> marks it read optimistically,
    // and mixed read/unread list now splits into Unread and Earlier sections.
    const plainRow = findAll(popover, (n) => n.dataset.id === "announce:1")[0];
    plainRow.click(plainRow);
    assert.equal(badge.textContent, "1");
    assert.equal(toggleBadge.textContent, "1");
    assert.deepEqual(
      findAll(popover, (n) => n.classList.contains("notif-section")).map((n) => n.textContent),
      ["Unread", "Earlier"],
    );
    await new Promise((r) => setTimeout(r, 0));
    assert.deepEqual(calls[0], { method: "POST", path: "/api/notices/read", body: { ids: ["announce:1"] } });

    // Click Vault field action -> closes popover and calls focusBanner instead of act().
    const saveBtn = findAll(popover, (n) => n.tagName === "BUTTON" && n.textContent === "Save")[0];
    saveBtn.click();
    assert.equal(bell.isOpen(), false);
    assert.deepEqual(focused, ["vault:1"]);
    assert.equal(acted.length, 0);

    // Failed dismiss rolls back item and shows inline error.
    bell.toggle();
    failDismiss = true;
    const dismissBtn = findAll(popover, (n) => n.classList.contains("notif-dismiss"))[0];
    dismissBtn.click();
    assert.equal(findAll(popover, (n) => n.dataset.id === "announce:1").length, 0, "optimistically hidden");
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(findAll(popover, (n) => n.dataset.id === "announce:1").length, 1, "rolled back on error");
    const err = findAll(popover, (n) => n.classList.contains("notif-error"));
    assert.equal(err.length, 1);

    // Empty state renders title and subline when all notices are gone.
    current = [];
    bell.render();
    assert.equal(findAll(popover, (n) => n.classList.contains("notif-empty-title"))[0]?.textContent, "You’re all caught up");
    bell.dispose();
  });
});

test("createNotifications skips background refresh when signed out and chunks >100 mark-all-read batches", async () => {
  await withFakeDom(async () => {
    const el = (tag, cls, text) => makeNode(tag, cls || "", text ?? "");
    const button = makeNode("button");
    const badge = makeNode("span");
    const popover = makeNode("div");
    popover.hidden = true;
    let pollCb = null;
    let refreshes = 0;
    const batches = [];
    const many = Array.from({ length: 125 }, (_, i) => ({
      id: `announce:${i}`,
      kind: "announcement",
      quiet: true,
      read: false,
      dismissible: true,
      title: `Item ${i}`,
    }));
    let tick = 1_000_000;
    const bell = createNotifications({
      button,
      badge,
      popover,
      el,
      api: async (_method, path, body) => {
        if (path === "/api/notices/read") batches.push(body.ids.length);
        return { ok: true };
      },
      notices: () => many,
      changelog: () => null,
      act: () => {},
      openLink: () => false,
      canRefresh: () => false,
      refresh: async () => { refreshes += 1; },
      load: async () => { refreshes += 1; },
      timers: {
        setInterval: (fn) => { pollCb = fn; return 1; },
        clearInterval: () => {},
      },
      now: () => tick,
    });
    // Background poll while signed out (`canRefresh() === false`) makes zero requests.
    tick += 10 * 60_000;
    pollCb?.();
    assert.equal(refreshes, 0);

    // Mark all read on 125 items splits into 100 + 25 batches.
    bell.toggle();
    const markAll = findAll(popover, (n) => n.classList.contains("notif-mark-all"))[0];
    markAll.click();
    await new Promise((r) => setTimeout(r, 0));
    assert.deepEqual(batches, [100, 25]);
    bell.dispose();
  });
});
