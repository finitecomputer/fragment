// The shell's notifications inbox (top bar of the sidebar, beside the
// launcher) and its popover panel. Lists every active non-mustAnswer notice
// (both banner notices like computer updates / credit stopped and quiet ones
// like release announcements, low credit, and new connections), tracks unread
// count (also reflected on `#toggle-left` when the sidebar is collapsed on
// mobile or desktop), marks notices read optimistically (`POST /api/notices/read`),
// dismisses dismissible notices (`POST /api/notices/dismiss`), routes field
// notices (Vault secret asks) to the banner's input, and links to the
// deployment's changelog fragment when configured. Above them, what any
// fragment waits on the person for (waiting.js), each drawn the same way
// whatever it is about: its title and line, the app it is in, its answers
// and Dismiss; pressing it opens where it says to look.

import { icon } from "./icons.js";

/** Relative time label for a notice timestamp (`2m`, `1h`, `3d`). */
export function agoShort(at, now = Date.now()) {
  if (!Number.isFinite(at)) return "";
  const delta = Math.max(0, now - at);
  const mins = Math.floor(delta / 60_000);
  if (mins < 1) return "now";
  if (mins < 60) return `${mins}m`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h`;
  return `${Math.floor(hours / 24)}d`;
}

/**
 * Opens the deployment's changelog at `href` as a stranger reads it (FIN-1111):
 * framed (`frame`) only where the browser has credentialless frames
 * (Chromium's), which send none of the person's cookies and change none;
 * anywhere else in a tab of its own (`tab`), never a frame that could carry
 * a session of theirs there, or a way to change one. `beside`: a frame of the
 * same fragment is open in the page (its app, signed in): one origin, so the
 * changelog's page could reach into it, and it opens in a tab then too.
 */
export function openChangelog(href, { frame, tab, iframe = globalThis.HTMLIFrameElement, beside = false }) {
  if (!beside && iframe && "credentialless" in iframe.prototype) frame(href);
  else tab(href);
}

/** Active notices shown in the inbox (excludes mustAnswer modals and expired countdowns). */
export function inboxNotices(all, now = Date.now()) {
  return (all ?? []).filter((n) => !n.mustAnswer && !(n.until && n.until.at <= now));
}

/** Unread count for the inbox badge. */
export function unreadCount(all, now = Date.now()) {
  return inboxNotices(all, now).filter((n) => !n.read).length;
}

export function createNotifications({
  button,
  badge,
  toggleButton = null,
  toggleBadge = null,
  popover,
  el,
  api,
  notices,
  changelog,
  act,
  noticeError = () => "",
  noticePending = () => false,
  focusBanner = () => {},
  openLink,
  canRefresh = () => true,
  refresh = null,
  load,
  timers = globalThis,
  now = () => Date.now(),
  waits = null,
  titleOf = (name) => name,
}) {
  const POLL_MS = 5 * 60_000;
  const MARK_READ_BATCH = 100;
  const doRefresh = refresh ?? (() => load(true));
  let open = false;
  let lastRefresh = now();
  let errorMsg = "";
  let pendingFocus = null;
  const optimisticRead = new Set();
  const optimisticDismissed = new Set();

  function effectiveList(t) {
    const raw = inboxNotices(notices(), t);
    // Prune optimistic entries once the server's list reflects them.
    const rawById = new Map(raw.map((n) => [n.id, n]));
    for (const id of optimisticRead) {
      if (!rawById.has(id) || rawById.get(id).read) optimisticRead.delete(id);
    }
    for (const id of optimisticDismissed) {
      if (!rawById.has(id)) optimisticDismissed.delete(id);
    }
    const out = [];
    for (const n of raw) {
      if (optimisticDismissed.has(n.id)) continue;
      out.push(optimisticRead.has(n.id) && !n.read ? { ...n, read: true } : n);
    }
    return out;
  }

  function place() {
    if (!open || !button || !popover) return;
    const rect = button.getBoundingClientRect();
    const narrow = globalThis.innerWidth <= 760;
    if (narrow) {
      popover.style.left = "12px";
      popover.style.right = "12px";
      popover.style.top = `${Math.round(rect.bottom + 8)}px`;
    } else {
      const sidebarRect = button.closest?.(".sidebar")?.getBoundingClientRect?.();
      const anchorRight = sidebarRect && Number.isFinite(sidebarRect.right) ? Math.max(rect.right, sidebarRect.right) : rect.right;
      const left = Math.min(Math.round(anchorRight + 10), Math.max(12, globalThis.innerWidth - 352));
      popover.style.left = `${left}px`;
      popover.style.right = "";
      popover.style.top = `${Math.max(12, Math.round(rect.top - 4))}px`;
    }
  }

  function close(restoreFocus = false) {
    if (!open) return;
    const hadFocus = Boolean(document.activeElement && popover.contains(document.activeElement));
    open = false;
    errorMsg = "";
    pendingFocus = null;
    popover.hidden = true;
    button.setAttribute("aria-expanded", "false");
    button.classList.remove("is-open");
    if (restoreFocus || hadFocus) button.focus?.();
  }

  async function markRead(ids) {
    const fresh = ids.filter((id) => !optimisticRead.has(id));
    if (!fresh.length) return;
    errorMsg = "";
    for (const id of fresh) optimisticRead.add(id);
    render();
    try {
      for (let i = 0; i < fresh.length; i += MARK_READ_BATCH) {
        await api("POST", "/api/notices/read", { ids: fresh.slice(i, i + MARK_READ_BATCH) });
      }
      lastRefresh = now();
      let refreshed = false;
      try {
        await doRefresh();
        refreshed = true;
      } catch {}
      if (refreshed) {
        // Authoritative refresh arrived: drop optimistic markers so an in-place
        // escalation (e.g. `credit` returning unread again) is never masked.
        for (const id of fresh) optimisticRead.delete(id);
        render();
      }
    } catch {
      for (const id of fresh) optimisticRead.delete(id);
      errorMsg = "Couldn’t update read status. Try again.";
      render();
    }
  }

  async function dismissOne(id) {
    if (optimisticDismissed.has(id)) return;
    errorMsg = "";
    optimisticDismissed.add(id);
    render();
    try {
      await api("POST", "/api/notices/dismiss", { id });
      lastRefresh = now();
      await doRefresh().catch(() => {});
    } catch {
      optimisticDismissed.delete(id);
      errorMsg = "Couldn’t dismiss notification. Try again.";
      render();
    }
  }

  // A wait on the person (waiting.js): unread until it is answered, which
  // takes it off their list. Its row opens where it says to look; its
  // answers wait for its record's read, Dismiss does not.
  function waitRow(w, t) {
    const row = el("div", "notif-item unread waiting");
    row.dataset.id = `wait:${w.key}`;
    row.setAttribute("tabindex", "0");
    row.title = `Open ${titleOf(w.name)}`;
    const go = () => {
      close();
      waits.open(w);
    };
    row.addEventListener("click", (e) => {
      if (e.target.closest("a, button")) return;
      go();
    });
    row.addEventListener("keydown", (e) => {
      if (e.target !== row || (e.key !== "Enter" && e.key !== " ")) return;
      e.preventDefault();
      go();
    });
    const dot = el("span", "notif-dot");
    dot.setAttribute("aria-hidden", "true");
    const body = el("div", "notif-body");
    const top = el("div", "notif-row");
    top.append(el("span", "notif-title", w.title));
    if (w.at) top.append(el("span", "notif-time", agoShort(w.at, t)));
    body.append(top);
    if (w.text) body.append(el("p", "notif-desc", w.text));
    body.append(el("p", "notif-detail", `In ${titleOf(w.name)}`));
    const err = waits.error(w);
    if (err) body.append(el("p", "notif-item-error", err));
    const actions = el("div", "notif-actions");
    const busy = waits.busy(w);
    const offered = waits.detail(w)?.actions ?? [];
    const press = (kind, label, i, solid) => {
      const b = el("button", solid ? "notif-action solid" : "notif-action", label);
      b.type = "button";
      b.dataset.focusRole = `action:${i}`;
      b.disabled = busy;
      b.onclick = (e) => {
        e.stopPropagation();
        waits.answer(w, kind);
      };
      actions.append(b);
    };
    offered.forEach((a, i) => press(a.op, a.label, i, i === 0));
    if (waits.unread(w)) {
      // its record not read: what it offers, read again
      const again = el("button", "notif-action", "Try again");
      again.type = "button";
      again.dataset.focusRole = "retry";
      again.onclick = (e) => {
        e.stopPropagation();
        waits.retry(w);
      };
      actions.append(again);
    }
    // Dismiss, as every answer, once its record is read (`answerable`)
    if (waits.answerable(w)) press("dismissed", "Dismiss", offered.length, false);
    body.append(actions);
    row.append(dot, body);
    return row;
  }

  function itemRow(n, t) {
    const row = el("div", `notif-item${n.read ? "" : " unread"}`);
    row.dataset.id = n.id;
    row.dataset.kind = n.kind;
    // Keep read rows programmatically focusable (`tabindex="-1"`) so marking an
    // unread row read via keyboard leaves focus safely on the row rather than
    // jumping onto its first action button (e.g. Restart or Dismiss).
    row.setAttribute("tabindex", n.read ? "-1" : "0");
    if (!n.read) {
      row.title = "Click to mark read";
      row.addEventListener("click", (e) => {
        if (e.target.closest("a, button")) return;
        markRead([n.id]);
      });
      row.addEventListener("keydown", (e) => {
        if (e.target !== row) return;
        if (e.key === "Enter" || e.key === " ") {
          e.preventDefault();
          markRead([n.id]);
        }
      });
    }
    const dot = el("span", `notif-dot${n.read ? " read" : n.level === "warn" ? " warn" : ""}`);
    dot.setAttribute("aria-hidden", "true");
    const body = el("div", "notif-body");
    const top = el("div", "notif-row");
    top.append(el("span", "notif-title", n.title));
    if (n.at) top.append(el("span", "notif-time", agoShort(n.at, t)));
    if (n.dismissible) {
      const x = el("button", "notif-dismiss");
      x.type = "button";
      x.title = "Dismiss";
      x.dataset.focusRole = "dismiss";
      x.setAttribute("aria-label", `Dismiss ${n.title}`);
      x.replaceChildren(icon("x"));
      x.onclick = (e) => {
        e.stopPropagation();
        dismissOne(n.id);
      };
      top.append(x);
    }
    body.append(top);
    if (n.text) body.append(el("p", "notif-desc", n.text));
    // Always display full platform-authored detail (e.g. Vault secret destination
    // hosts and sharing impact) before any approval actions.
    if (n.detail) body.append(el("p", "notif-detail", n.detail));
    const itemErr = noticeError(n.id);
    if (itemErr) body.append(el("p", "notif-item-error", itemErr));
    if (n.actions?.length) {
      const actions = el("div", "notif-actions");
      const busy = Boolean(noticePending(n.id));
      n.actions.forEach((a, i) => {
        if (a.open) {
          const link = el("a", i === 0 ? "notif-action solid" : "notif-action", a.label);
          link.href = a.open;
          link.dataset.focusRole = `action:${i}`;
          link.onclick = (e) => {
            if (!n.read) markRead([n.id]);
            if (!a.ownTab && openLink(a.open)) {
              e.preventDefault();
              close();
            }
          };
          const here = globalThis.location?.origin;
          let external = !here;
          if (here) {
            try {
              external = new URL(a.open, here).origin !== here;
            } catch {
              external = false;
            }
          }
          // in another site's page, a page where a grant is pressed opens in
          // this home's own tab (embedded.js `framedNotice`)
          if (a.ownTab) external = true;
          if (external) {
            link.target = "_blank";
            link.rel = "noopener";
          }
          actions.append(link);
        } else if (a.field) {
          // Vault secret asks take a masked password input rendered in the top banner:
          // jump straight to that input rather than submitting an empty value.
          const b = el("button", i === 0 ? "notif-action solid" : "notif-action", a.label);
          b.type = "button";
          b.dataset.focusRole = `action:${i}`;
          b.onclick = () => {
            if (!n.read) markRead([n.id]);
            close();
            focusBanner(n.id);
          };
          actions.append(b);
        } else if (a.post) {
          const b = el("button", i === 0 ? "notif-action solid" : "notif-action", a.label);
          b.type = "button";
          b.dataset.focusRole = `action:${i}`;
          b.disabled = busy;
          b.onclick = async () => {
            if (!n.read) markRead([n.id]);
            if (n.quiet) {
              // Keep the popover open while a quiet action runs so errors remain
              // visible inside the inbox with retry affordance.
              const ok = await act(n, a);
              if (ok !== false) close();
            } else {
              close();
              act(n, a);
            }
          };
          actions.append(b);
        }
      });
      body.append(actions);
    }
    row.append(dot, body);
    return row;
  }

  function render() {
    if (!button || !badge || !popover) return;
    const t = now();
    const list = effectiveList(t);
    const unread = list.filter((n) => !n.read);
    const waiting = waits?.list(t) ?? [];
    const count = unread.length + waiting.length;
    const countText = count > 99 ? "99+" : String(count);
    badge.textContent = countText;
    badge.hidden = count === 0;
    button.setAttribute("aria-label", count ? `Notifications (${count} unread)` : "Notifications");
    if (toggleBadge) {
      toggleBadge.textContent = countText;
      toggleBadge.hidden = count === 0;
    }
    if (toggleButton) {
      toggleButton.setAttribute("aria-label", count ? `Show sidebar (${count} unread notifications)` : "Show sidebar");
    }
    if (!open) return;

    const head = el("div", "notif-head");
    head.append(el("strong", null, "Notifications"));
    if (unread.length) {
      const mark = el("button", "notif-mark-all", "Mark all read");
      mark.type = "button";
      mark.dataset.focusRole = "mark-all";
      mark.onclick = () => markRead(unread.map((n) => n.id));
      head.append(mark);
    }

    const parts = [head];
    if (errorMsg) parts.push(el("p", "notif-error", errorMsg));

    const body = el("div", "notif-list");
    if (waiting.length) body.append(el("div", "notif-section", "Waiting for you"), ...waiting.map((w) => waitRow(w, t)));
    if (waiting.length && list.length) body.append(el("div", "notif-section", unread.length ? "Unread" : "Earlier"));
    if (list.length) {
      const read = list.filter((n) => n.read);
      if (unread.length && read.length) {
        body.append(
          ...(waiting.length ? [] : [el("div", "notif-section", "Unread")]),
          ...unread.map((n) => itemRow(n, t)),
          el("div", "notif-section", "Earlier"),
          ...read.map((n) => itemRow(n, t)),
        );
      } else {
        body.append(...list.map((n) => itemRow(n, t)));
      }
    } else if (!waiting.length) {
      const empty = el("div", "notif-empty");
      const mark = el("span", "notif-empty-icon");
      mark.setAttribute("aria-hidden", "true");
      mark.replaceChildren(icon("inbox"));
      empty.append(
        mark,
        el("strong", "notif-empty-title", "You’re all caught up"),
        el("p", "notif-empty-sub", "Updates, credit alerts, and new connections will appear here."),
      );
      body.append(empty);
    }
    parts.push(body);

    const logUrl = changelog();
    if (logUrl) {
      const foot = el("div", "notif-foot");
      const link = el("a", "notif-changelog-link", "View full changelog →");
      link.href = logUrl;
      link.dataset.focusRole = "changelog";
      link.target = "_blank";
      link.rel = "noopener";
      link.onclick = (e) => {
        if (openLink(logUrl)) {
          e.preventDefault();
          close();
        }
      };
      foot.append(link);
      parts.push(foot);
    }
    const active = document.activeElement;
    const hadFocus = Boolean(active && popover.contains(active));
    const focusId = hadFocus ? active.closest?.(".notif-item")?.dataset?.id ?? null : null;
    const focusRole = hadFocus ? active.dataset?.focusRole ?? null : null;
    if (!hadFocus || active !== popover) pendingFocus = null;
    popover.replaceChildren(...parts);
    if (hadFocus) {
      const esc = (s) => (typeof CSS !== "undefined" && typeof CSS.escape === "function" ? CSS.escape(s) : s.replace(/["\\]/g, "\\$&"));
      const findRole = (id, role) => {
        const scope = id ? popover.querySelector?.(`.notif-item[data-id="${esc(id)}"]`) : popover;
        return scope?.querySelector?.(`[data-focus-role="${esc(role)}"]`) ?? null;
      };
      let next = null;
      if (active === popover && pendingFocus) {
        const revived = findRole(pendingFocus.id, pendingFocus.role);
        if (revived && !revived.disabled) {
          next = revived;
          pendingFocus = null;
        } else if (revived) {
          next = popover;
        } else {
          pendingFocus = null;
        }
      }
      if (!next && focusId) {
        const item = popover.querySelector?.(`.notif-item[data-id="${esc(focusId)}"]`);
        if (item) {
          if (focusRole) {
            const target = item.querySelector?.(`[data-focus-role="${esc(focusRole)}"]`);
            if (target && !target.disabled) {
              next = target;
              pendingFocus = null;
            } else if (target?.disabled) {
              // Disabled buttons cannot hold browser focus; hold focus on the
              // dialog while pending and restore the control once re-enabled.
              pendingFocus = { id: focusId, role: focusRole };
              next = popover;
            } else {
              next = item;
            }
          } else {
            // Focus was on the row itself: keep it on the row, never jump to an action.
            next = item;
          }
        }
      } else if (!next && focusRole) {
        const target = popover.querySelector?.(`[data-focus-role="${esc(focusRole)}"]`);
        if (target && !target.disabled) next = target;
      }
      next ||= popover;
      next?.focus?.();
    }
    place();
  }

  function refreshSoon(minGapMs) {
    if (!canRefresh()) return;
    const t = now();
    if (t - lastRefresh > minGapMs) {
      lastRefresh = t;
      doRefresh().catch(() => {});
    }
  }

  function toggle() {
    open = !open;
    if (!open) {
      errorMsg = "";
      pendingFocus = null;
    }
    popover.hidden = !open;
    button.setAttribute("aria-expanded", String(open));
    button.classList.toggle("is-open", open);
    if (open) {
      popover.setAttribute?.("tabindex", "-1");
      render();
      popover.focus?.();
      refreshSoon(15_000);
    } else {
      button.focus?.();
    }
  }

  let pollTimer = null;
  if (button && popover) {
    button.addEventListener("click", (e) => {
      e.stopPropagation();
      toggle();
    });
    document.addEventListener("click", (e) => {
      if (!open) return;
      const path = typeof e.composedPath === "function" ? e.composedPath() : [];
      if (path.includes(popover) || path.includes(button)) return;
      if (popover.contains(e.target) || button.contains(e.target)) return;
      close();
    });
    document.addEventListener("keydown", (e) => {
      if (open && e.key === "Escape") {
        e.preventDefault();
        close(true);
      }
    });
    globalThis.addEventListener?.("resize", place);
    // Refresh notices when returning to the tab or window (at most once a minute),
    // and gently every 5 minutes while visible so live broadcasts reach active tabs.
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden) refreshSoon(60_000);
    });
    globalThis.addEventListener?.("focus", () => {
      if (!document.hidden) refreshSoon(60_000);
    });
    if (typeof timers?.setInterval === "function") {
      pollTimer = timers.setInterval(() => {
        if (!document.hidden) refreshSoon(POLL_MS - 5_000);
      }, POLL_MS);
    }
  }

  return {
    render,
    close,
    toggle,
    isOpen: () => open,
    dispose: () => {
      if (pollTimer !== null) timers?.clearInterval?.(pollTimer);
      pollTimer = null;
    },
  };
}
