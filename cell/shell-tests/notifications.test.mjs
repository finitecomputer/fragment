// cell/shell/notifications.js: the notifications inbox, unread count,
// relative time formatting, quiet/banner inclusion, optimistic mark-read and
// dismiss (with rollback on failure), Vault field-notice routing, mobile
// sidebar toggle badge sync, and changelog link behavior. Run by `cargo xtask check`.

import { test } from "node:test";
import assert from "node:assert/strict";
import { agoShort, inboxNotices, unreadCount, createNotifications, openChangelog } from "../shell/notifications.js";
import { framedNotice, OWN_TAB } from "../shell/embedded.js";

test("agoShort formats relative notice timestamps cleanly", () => {
  const now = 1_700_000_000_000;
  assert.equal(agoShort(now - 10_000, now), "now");
  assert.equal(agoShort(now - 5 * 60_000, now), "5m");
  assert.equal(agoShort(now - 3 * 3_600_000, now), "3h");
  assert.equal(agoShort(now - 2 * 86_400_000, now), "2d");
  assert.equal(agoShort(undefined, now), "");
});

test("inboxNotices includes both banner and quiet notices, excludes mustAnswer and expired", () => {
  const now = 10_000;
  const all = [
    { id: "update:abc", kind: "update", quiet: false, read: false },
    { id: "announce:1", kind: "release", quiet: true, read: false },
    { id: "credit_low:2026-12", kind: "credit_low", quiet: true, read: true },
    { id: "move:old", kind: "move_offer", mustAnswer: true, read: false },
    { id: "spending", kind: "spending", until: { at: 9_000, said: "Clears" }, read: false },
    { id: "spending2", kind: "spending", until: { at: 20_000, said: "Clears" }, read: false },
  ];
  const shown = inboxNotices(all, now);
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
      const parts = sel.split(",").map((s) => s.trim());
      let cur = node;
      while (cur) {
        if (parts.some((p) => (p.startsWith(".") ? cur.classList.contains(p.slice(1)) : cur.tagName === p.toUpperCase()))) return cur;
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
      const path = [];
      let cur = target;
      while (cur) {
        path.push(cur);
        cur = cur.parentNode;
      }
      let stopped = false;
      const ev = {
        target,
        stopPropagation() { stopped = true; },
        preventDefault() {},
        composedPath: () => path,
      };
      if (typeof node.onclick === "function") node.onclick(ev);
      for (const fn of listeners.get("click") ?? []) fn(ev);
      if (!stopped) {
        for (const fn of globalThis.document?._listeners?.get("click") ?? []) fn(ev);
      }
    },
    focus() {
      // Model real browser behavior: disabled buttons cannot receive focus.
      if (node.disabled) return;
      if (globalThis.document) globalThis.document.activeElement = node;
    },
    keydown(key) {
      const ev = { key, target: node, preventDefault() {} };
      for (const fn of listeners.get("keydown") ?? []) fn(ev);
    },
    querySelector(sel) {
      const idMatch = sel.match(/\.notif-item\[data-id="([^"]+)"\]/);
      if (idMatch) return findAll(node, (n) => n.classList.contains("notif-item") && n.dataset.id === idMatch[1])[0] ?? null;
      const roleMatch = sel.match(/\[data-focus-role="([^"]+)"\]/);
      if (roleMatch) return findAll(node, (n) => n.dataset.focusRole === roleMatch[1])[0] ?? null;
      return findAll(node, (n) => {
        if (sel.includes("button") && n.tagName === "BUTTON") return true;
        if (sel.includes("a") && n.tagName === "A") return true;
        if (sel.includes("[tabindex") && n.getAttribute("tabindex") !== null) return true;
        return false;
      })[0] ?? null;
    },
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
  const docListeners = new Map();
  globalThis.document = {
    hidden: false,
    activeElement: null,
    _listeners: docListeners,
    createElement: (tag) => makeNode(tag),
    createElementNS: (_ns, tag) => makeNode(tag),
    addEventListener: (type, fn) => {
      const list = docListeners.get(type) ?? [];
      list.push(fn);
      docListeners.set(type, list);
    },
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

    const inbox = createNotifications({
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
      load: async () => inbox.render(),
      timers: { setInterval: () => 1, clearInterval: () => {} },
      now: () => 1_700_000_000_000,
    });

    inbox.render();
    assert.equal(badge.textContent, "2");
    assert.equal(badge.hidden, false);
    assert.equal(toggleBadge.textContent, "2");
    assert.equal(toggleBadge.hidden, false);
    assert.equal(toggleButton.getAttribute("aria-label"), "Show sidebar (2 unread notifications)");

    // Open popover: focuses first control, no internal "Banner" pill,
    // and all unread -> no Unread/Earlier section headers yet.
    inbox.toggle();
    assert.equal(findAll(popover, (n) => n.classList.contains("notif-pill")).length, 0);
    assert.equal(findAll(popover, (n) => n.classList.contains("notif-section")).length, 0);
    assert.ok(popover.contains(globalThis.document.activeElement), "opening moves focus into popover");

    // Click unread plain broadcast row directly -> marks it read optimistically,
    // stays OPEN even though the row was re-rendered and detached before document click ran,
    // and mixed read/unread list now splits into Unread and Earlier sections.
    const plainRow = findAll(popover, (n) => n.dataset.id === "announce:1")[0];
    plainRow.click(plainRow);
    assert.equal(inbox.isOpen(), true, "clicking unread row must keep popover open");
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
    assert.equal(inbox.isOpen(), false);
    assert.deepEqual(focused, ["vault:1"]);
    assert.equal(acted.length, 0);

    // Failed dismiss rolls back item and shows inline error.
    inbox.toggle();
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
    inbox.render();
    assert.equal(findAll(popover, (n) => n.classList.contains("notif-empty-title"))[0]?.textContent, "You’re all caught up");
    inbox.dispose();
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
    const inbox = createNotifications({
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

    // Mark all read on 125 items splits into 100 + 25 batches and keeps popover open.
    inbox.toggle();
    const markAll = findAll(popover, (n) => n.classList.contains("notif-mark-all"))[0];
    markAll.click();
    assert.equal(inbox.isOpen(), true, "clicking Mark all read keeps popover open");
    await new Promise((r) => setTimeout(r, 0));
    assert.deepEqual(batches, [100, 25]);
    inbox.dispose();
  });
});

test("createNotifications renders full Vault detail before Allow and keeps failed quiet actions visible with retry", async () => {
  await withFakeDom(async () => {
    const el = (tag, cls, text) => makeNode(tag, cls || "", text ?? "");
    const button = makeNode("button");
    const badge = makeNode("span");
    const popover = makeNode("div");
    popover.hidden = true;
    const errors = new Map();
    const pending = new Set();
    let actResult = false;
    const current = [
      {
        id: "vault_ask:abc",
        kind: "vault_ask",
        quiet: false,
        read: false,
        dismissible: false,
        title: "Scout asks to use github",
        text: "Need GitHub access for PR reviews.",
        detail: "You already keep github for api.github.com. Allowing shares it with Scout and sends it to uploads.github.com too.",
        actions: [{ label: "Allow", post: "/api/vault/asks/abc", body: { allow: true } }],
      },
      {
        id: "credit_low:2026-12",
        kind: "credit_low",
        quiet: true,
        read: false,
        dismissible: true,
        title: "Running low on credit",
        text: "You have $20 or less left.",
        actions: [{ label: "Buy $25 of credit", post: "/api/billing/packs", body: {} }],
      },
    ];
    let inbox = null;
    inbox = createNotifications({
      button,
      badge,
      popover,
      el,
      api: async () => ({ ok: true }),
      notices: () => current,
      changelog: () => null,
      act: async (n) => {
        pending.add(n.id);
        inbox.render();
        await Promise.resolve();
        pending.delete(n.id);
        if (!actResult) errors.set(n.id, "Card declined. Try again.");
        else errors.delete(n.id);
        inbox.render();
        return actResult;
      },
      noticeError: (id) => errors.get(id) ?? "",
      noticePending: (id) => pending.has(id),
      openLink: () => false,
      load: async () => inbox.render(),
      timers: { setInterval: () => 1, clearInterval: () => {} },
      now: () => 1_700_000_000_000,
    });
    inbox.toggle();
    const vaultRow = findAll(popover, (n) => n.dataset.id === "vault_ask:abc")[0];
    const detail = findAll(vaultRow, (n) => n.classList.contains("notif-detail"))[0];
    assert.ok(detail?.textContent.includes("uploads.github.com"), "platform-authored Vault detail shown before Allow");

    // Failed quiet POST action keeps popover open, holds focus on popover while
    // button is disabled, and restores focus to the retry button once re-enabled.
    const buyBtn = findAll(popover, (n) => n.tagName === "BUTTON" && n.textContent === "Buy $25 of credit")[0];
    buyBtn.focus();
    buyBtn.click();
    assert.equal(globalThis.document.activeElement, popover, "pending disabled button holds focus on dialog");
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(inbox.isOpen(), true, "popover stays open when quiet POST action fails");
    const errEl = findAll(popover, (n) => n.classList.contains("notif-item-error"))[0];
    assert.equal(errEl?.textContent, "Card declined. Try again.");
    const retryBtn = findAll(popover, (n) => n.tagName === "BUTTON" && n.textContent === "Buy $25 of credit")[0];
    assert.equal(globalThis.document.activeElement, retryBtn, "retry button regains focus once re-enabled");

    // Marking an unread row read via Enter keeps focus on the read row (never jumps onto an action button).
    const vaultBefore = findAll(popover, (n) => n.dataset.id === "vault_ask:abc")[0];
    vaultBefore.focus();
    vaultBefore.keydown("Enter");
    const vaultAfter = findAll(popover, (n) => n.dataset.id === "vault_ask:abc")[0];
    assert.equal(globalThis.document.activeElement, vaultAfter, "focus stays on the read row, never jumps onto Allow");
    assert.equal(vaultAfter.getAttribute("tabindex"), "-1");

    // Retry succeeds -> closes popover.
    actResult = true;
    const retryBtn2 = findAll(popover, (n) => n.tagName === "BUTTON" && n.textContent === "Buy $25 of credit")[0];
    retryBtn2.click();
    await new Promise((r) => setTimeout(r, 0));
    assert.equal(inbox.isOpen(), false, "popover closes once quiet POST action succeeds");
    inbox.dispose();
  });
});

// In another site's page (embedded.js), a person's ask for access is
// answered in the home's own tab: no Share in the frame, and its link opens
// a tab of its own, never the shell's own navigation in the frame.
test("createNotifications, in a frame, answers an ask for access in the home's own tab", async () => {
  await withFakeDom(async () => {
    const el = (tag, cls, text) => makeNode(tag, cls || "", text ?? "");
    const popover = makeNode("div");
    popover.hidden = true;
    const opened = [];
    const asked = {
      id: "asked:notes--k3x9:npub1kit",
      kind: "access_asked",
      quiet: true,
      read: false,
      dismissible: false,
      title: "kit@example.com asks for access to Notes",
      actions: [
        { label: "Share as viewer", post: "/api/f/notes--k3x9/invites", body: { email: "kit@example.com", role: "view" }, grants: true },
        { label: "Share as editor", post: "/api/f/notes--k3x9/invites", body: { email: "kit@example.com", role: "edit" }, grants: true },
        { label: "Dismiss", post: "/api/access-requests/notes--k3x9/dismiss", body: { requester: "npub1kit" } },
      ],
    };
    const current = [framedNotice(asked, "https://home.example", true)];
    let inbox = null;
    inbox = createNotifications({
      button: makeNode("button"),
      badge: makeNode("span"),
      popover,
      el,
      api: async () => ({ ok: true }),
      notices: () => current,
      changelog: () => null,
      act: () => assert.fail("nothing is posted from the frame"),
      openLink: (to) => {
        opened.push(to);
        return true;
      },
      load: async () => inbox.render(),
      timers: { setInterval: () => 1, clearInterval: () => {} },
      now: () => 1_700_000_000_000,
    });
    inbox.toggle();
    const row = findAll(popover, (n) => n.dataset.id === asked.id)[0];
    const answers = findAll(row, (n) => (n.tagName === "BUTTON" || n.tagName === "A") && n.classList.contains("notif-action")).map((n) => [n.tagName, n.textContent]);
    assert.deepEqual(answers, [["A", OWN_TAB], ["BUTTON", "Dismiss"]], "no Share in the frame");
    const link = findAll(row, (n) => n.tagName === "A")[0];
    assert.deepEqual([link.href, link.target, link.rel], ["https://home.example/", "_blank", "noopener"]);
    let prevented = false;
    link.onclick({ preventDefault: () => (prevented = true) });
    assert.deepEqual([opened, prevented], [[], false], "the browser opens its tab; the shell never navigates the frame");
    inbox.dispose();
  });
});

test("openChangelog frames the changelog only where the browser has credentialless frames, else opens a tab of its own", () => {
  const href = "https://changelog--k3x9.finite.place/#0123456789ab";
  const opened = (iframe) => {
    const seen = [];
    openChangelog(href, { iframe, frame: (u) => seen.push(["frame", u]), tab: (u) => seen.push(["tab", u]) });
    return seen;
  };
  // Chromium's: a frame that sends none of the person's cookies, at the changelog itself
  const With = function () {};
  With.prototype.credentialless = false;
  assert.deepEqual(opened(With), [["frame", href]]);
  // Safari's, Firefox's: no such frame, so no frame at all: a tab, and no cookie of theirs touched
  assert.deepEqual(opened(function () {}), [["tab", href]]);
  // no iframes at all (a page with no DOM): a tab
  assert.deepEqual(opened(undefined), [["tab", href]]);
  // a frame of the same fragment open beside it (its app, signed in): one
  // origin, so the changelog's page could reach into it: a tab, even here
  const beside = [];
  openChangelog(href, { iframe: With, beside: true, frame: (u) => beside.push(["frame", u]), tab: (u) => beside.push(["tab", u]) });
  assert.deepEqual(beside, [["tab", href]]);
});
