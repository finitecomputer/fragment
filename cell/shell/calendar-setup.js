// Only the trusted shell can approve account access. These setup choices
// ship with the release, never with a fragment the user happens to open.
import { calendarConnections } from "../../templates/calendar/src/connections.mjs";
import { closeOnOutsidePress } from "./dialog.js";
import { providerMark } from "./provider-marks.js";
import { icon } from "./icons.js";

function availableAccounts(p) {
  if (Array.isArray(p.accounts)) {
    return p.accounts.filter((a) => !a.disconnecting && a.state === "connected" && a.id);
  }
  return !p.disconnecting && p.state === "connected" ? [p] : [];
}

function vaultNameFor(appName) {
  return String(appName || "calendar")
    .toLowerCase()
    .replace(/[^a-z0-9-]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32)
    .replace(/-+$/g, "") || "calendar";
}

export function calendarSetup({ api, el, connect, onAdded }) {
  const sheet = el("dialog", "provider-sheet calendar-setup");
  sheet.setAttribute("aria-label", "Add calendar");
  const head = el("div", "provider-sheet-head");
  const title = el("h3", null, "Add calendar");
  const close = el("button", "quiet provider-close");
  close.setAttribute("aria-label", "Close");
  close.append(icon("x"));
  close.onclick = () => sheet.close();
  head.append(title, close);
  const body = el("div", "provider-sheet-body");
  const error = el("p", "form-error");
  error.setAttribute("role", "alert");
  sheet.append(head, body, error);
  closeOnOutsidePress(sheet);
  sheet.onclose = () => sheet.remove();
  document.body.append(sheet);
  sheet.showModal();

  function button(label, action, kind = "quiet") {
    const b = el("button", kind, label);
    b.type = "button";
    b.onclick = action;
    return b;
  }

  const created = new Map();

  async function choices(afterConnect) {
    if (!sheet.open) return;
    title.textContent = "Add calendar";
    error.textContent = "";
    const personal = button("Personal calendar", () => create(personal, { template: "calendar", title: "Calendar" }));
    body.replaceChildren(personal);
    try {
      const { providers } = await api("GET", "/api/connections");
      if (!sheet.open || !body.contains(personal) || personal.disabled) return;
      for (const recipe of calendarConnections) {
        const p = providers.find((p) => p.provider === recipe.provider && p.kind === "connection");
        if (!p) continue;
        if (recipe === afterConnect) return accounts(recipe, p);
        const row = button(recipe.label, () => accounts(recipe, p));
        const mark = providerMark(p.provider);
        if (mark) row.prepend(mark);
        row.dataset.provider = p.provider;
        body.append(row);
      }
    } catch (e) {
      if (body.contains(personal)) error.textContent = e.message;
    }
  }

  function accounts(recipe, p) {
    title.textContent = recipe.label;
    error.textContent = "";
    const available = availableAccounts(p);
    body.replaceChildren();
    if (available.length) {
      body.append(el("p", "provider-about", "Allow a new private " + recipe.title + " app to use this connection? Its access can include other services on the account. Revoke access in Settings → Secrets."));
      for (const a of available) {
        const row = el("div", "provider-status");
        const words = el("div", "provider-status-text");
        words.append(el("strong", "provider-account", a.account || a.id || p.name || recipe.label));
        const scopes = [...new Set((a.granted ?? []).map((s) => p.scopeNames?.[s]).filter(Boolean))];
        const access = { read: "Read only", write: "Read and write" }[a.access];
        words.append(el("span", "provider-access", [access, ...scopes].filter(Boolean).join(" · ") || "Current account permissions"));
        const allow = button("Allow", () => create(allow, recipe, a), "primary");
        allow.setAttribute("aria-label", "Allow " + (a.account || a.id || recipe.label));
        row.append(words, allow);
        body.append(row);
      }
    } else {
      body.append(el("p", "provider-about", "Connect your account first. You’ll choose whether to allow access when you return."));
      body.append(...connect(p, error, () => choices(recipe)));
      body.append(button("Check connection", () => choices(recipe)));
    }
    body.append(button("Back", () => choices()));
  }

  async function create(pressed, recipe, account) {
    if (pressed.disabled) return;
    const buttons = [...body.querySelectorAll("button")];
    for (const b of buttons) b.disabled = true;
    error.textContent = "";
    const label = pressed.textContent;
    pressed.textContent = "Adding…";
    try {
      // Retrying a refused grant in this sheet reuses the private app.
      const made = created.get(recipe) ?? await api("POST", "/api/fragments", {
        label: recipe.template, template: recipe.template, title: recipe.title, visibility: "members",
      });
      created.set(recipe, made);
      if (recipe.provider) {
        const connection = account?.id
          ? { provider: recipe.provider, account: account.id }
          : { provider: recipe.provider };
        await api("PUT", `/api/vault/${encodeURIComponent(vaultNameFor(made.name))}`, {
          connection,
          apps: [{ app: made.name, key: recipe.key }],
          held: "none",
        });
      }
      sheet.close();
      onAdded(made.name);
    } catch (e) {
      if (e.status === 409 && created.has(recipe)) await choices(recipe);
      error.textContent = (created.has(recipe) ? "Private app created. " : "") + e.message;
      pressed.textContent = label;
      for (const b of buttons) b.disabled = false;
    }
  }

  choices();
  return sheet;
}
