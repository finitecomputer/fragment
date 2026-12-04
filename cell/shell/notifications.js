// The shell's Option B notification bell (top bar of the sidebar, beside the
// launcher) and its popover panel. Lists every active non-mustAnswer notice
// (both banner notices like computer updates / credit stopped and quiet ones
// like release announcements, low credit, and new connections), tracks unread
// count, marks notices read (`POST /api/notices/read`), dismisses dismissible
// notices (`POST /api/notices/dismiss`), and links to the deployment's
// changelog fragment when configured.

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

/** Active notices shown in the bell (excludes mustAnswer modals and expired countdowns). */
export function bellNotices(all, now = Date.now()) {
  return (all ?? []).filter((n) => !n.mustAnswer && !(n.until && n.until.at <= now));
}

/** Unread count for the bell badge. */
export function unreadCount(all, now = Date.now()) {
  return bellNotices(all, now).filter((n) => !n.read).length;
}

export function createNotifications({
  button,
  badge,
  popover,
  el,
  api,
  notices,
  changelog,
  act,
  openLink,
  load,
  now = () => Date.now(),
}) {
  let open = false;
  let busy = false;
  let lastRefresh = 0;

  function place() {
    if (!open || !button || !popover) return;
    const rect = button.getBoundingClientRect();
    const narrow = globalThis.innerWidth <= 760;
    if (narrow) {
      popover.style.left = "12px";
      popover.style.right = "12px";
      popover.style.top = `${Math.round(rect.bottom + 8)}px`;
    } else {
      const left = Math.min(Math.round(rect.right + 12), Math.max(12, globalThis.innerWidth - 352));
      popover.style.left = `${left}px`;
      popover.style.right = "";
      popover.style.top = `${Math.max(12, Math.round(rect.top - 4))}px`;
    }
  }

  function close() {
    if (!open) return;
    open = false;
    popover.hidden = true;
    button.setAttribute("aria-expanded", "false");
    button.classList.remove("is-open");
  }

  async function markAllRead(ids) {
    if (busy || !ids.length) return;
    busy = true;
    render();
    try {
      await api("POST", "/api/notices/read", { ids });
      await load(true).catch(() => {});
    } finally {
      busy = false;
      render();
    }
  }

  async function dismissOne(id) {
    if (busy) return;
    busy = true;
    render();
    try {
      await api("POST", "/api/notices/dismiss", { id });
      await load(true).catch(() => {});
    } finally {
      busy = false;
      render();
    }
  }

  function markOneRead(n) {
    if (n.read) return;
    api("POST", "/api/notices/read", { ids: [n.id] }).then(() => load(true).catch(() => {})).catch(() => {});
  }

  function itemRow(n, t) {
    const row = el("div", `notif-item${n.read ? "" : " unread"}`);
    row.dataset.id = n.id;
    row.dataset.kind = n.kind;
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
      x.setAttribute("aria-label", `Dismiss ${n.title}`);
      x.disabled = busy;
      x.replaceChildren(icon("x"));
      x.onclick = (e) => {
        e.stopPropagation();
        dismissOne(n.id);
      };
      top.append(x);
    }
    body.append(top);
    if (n.text) body.append(el("p", "notif-desc", n.text));
    if (n.actions?.length) {
      const actions = el("div", "notif-actions");
      n.actions.forEach((a, i) => {
        if (a.open) {
          const link = el("a", i === 0 ? "notif-action solid" : "notif-action", a.label);
          link.href = a.open;
          link.onclick = (e) => {
            markOneRead(n);
            if (openLink(a.open)) {
              e.preventDefault();
              close();
            }
          };
          const here = globalThis.location?.origin;
          if (!here || new URL(a.open, here).origin !== here) {
            link.target = "_blank";
            link.rel = "noopener";
          }
          actions.append(link);
        } else if (a.post) {
          const b = el("button", i === 0 ? "notif-action solid" : "notif-action", a.label);
          b.type = "button";
          b.disabled = busy;
          b.onclick = () => {
            markOneRead(n);
            close();
            act(n, a);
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
    const list = bellNotices(notices(), t);
    const unread = list.filter((n) => !n.read);
    badge.textContent = unread.length > 99 ? "99+" : String(unread.length);
    badge.hidden = unread.length === 0;
    button.setAttribute("aria-label", unread.length ? `Notifications (${unread.length} unread)` : "Notifications");
    if (!open) return;

    const head = el("div", "notif-head");
    head.append(el("strong", null, "Notifications"));
    if (unread.length) {
      const mark = el("button", "notif-mark-all", "Mark all read");
      mark.type = "button";
      mark.disabled = busy;
      mark.onclick = () => markAllRead(unread.map((n) => n.id));
      head.append(mark);
    }

    const body = el("div", "notif-list");
    if (list.length) body.append(...list.map((n) => itemRow(n, t)));
    else body.append(el("p", "notif-empty", "You’re all caught up."));

    const parts = [head, body];
    const logUrl = changelog();
    if (logUrl) {
      const foot = el("div", "notif-foot");
      const link = el("a", "notif-changelog-link", "View full changelog →");
      link.href = logUrl;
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
    popover.replaceChildren(...parts);
    place();
  }

  function toggle() {
    open = !open;
    popover.hidden = !open;
    button.setAttribute("aria-expanded", String(open));
    button.classList.toggle("is-open", open);
    if (open) {
      render();
      // Refresh on open (throttled) so recently published broadcasts appear without a page reload.
      const t = now();
      if (t - lastRefresh > 15_000) {
        lastRefresh = t;
        load(true).catch(() => {});
      }
    }
  }

  if (button && popover) {
    button.addEventListener("click", (e) => {
      e.stopPropagation();
      toggle();
    });
    document.addEventListener("click", (e) => {
      if (open && !popover.contains(e.target) && !button.contains(e.target)) close();
    });
    document.addEventListener("keydown", (e) => {
      if (open && e.key === "Escape") {
        e.preventDefault();
        close();
        button.focus();
      }
    });
    globalThis.addEventListener?.("resize", place);
    // Refresh notices when returning to the tab (at most once a minute) so broadcasts arrive promptly.
    document.addEventListener("visibilitychange", () => {
      if (!document.hidden && now() - lastRefresh > 60_000) {
        lastRefresh = now();
        load(true).catch(() => {});
      }
    });
  }

  return { render, close, toggle, isOpen: () => open };
}
