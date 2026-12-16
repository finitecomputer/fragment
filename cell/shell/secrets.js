// Settings → Secrets: manage the person's Vault secrets in the browser
// (`GET /api/vault`, `PUT /api/vault/{name}`, `DELETE /api/vault/{name}`).
// Never reads or displays a secret value; a masked input is cleared once
// saved, and when its sheet closes.
import { icon } from "./icons.js";
import { closeOnOutsidePress } from "./dialog.js";
import { EMBEDDED } from "./embedded.js";

// A Vault secret's placement in plain words.
export function placeLabel(place) {
  if (place?.sign) return place.sign === "nip98" ? "NIP-98 signing" : `Sign (${place.sign})`;
  if (place?.query) return `Query: ${place.query}`;
  if (place?.basic) return `Basic auth (${place.basic})`;
  const bearer = place?.header?.toLowerCase() === "authorization" && (!place.format || place.format === "Bearer {}");
  if (place?.header && !bearer) return place.format && place.format !== "{}" ? `Header: ${place.header} (${place.format})` : `Header: ${place.header}`;
  return "Authorization: Bearer";
}

// Comma- or whitespace-separated DNS hostnames from a text field.
export function parseHosts(raw) {
  return [...new Set(String(raw ?? "").split(/[\s,]+/).map((h) => h.trim().toLowerCase()).filter(Boolean))];
}

// Whether `sec` grants `fragment` as its agent is now (FIN-678): named in
// its agents, and granted the life that agent acts as now (`identity`, the
// computer's view says), or no life recorded (a grant from before lives,
// bound by its first use). An agent made again since holds another life,
// so it has no access until its person turns it on again (`renew`).
export function grantsNow(sec, fragment, identity) {
  if (!(sec.agents ?? []).includes(fragment)) return false;
  const life = sec.lives?.agents?.[fragment];
  if (life === undefined) return true;
  return life !== null && life === identity;
}

// Whether `fragment`, an agent `sec` names, is one made again since it was
// granted: on the computer (`agents`) as another life than its grant's.
function remadeIn(sec, agents, fragment) {
  const now = agents.find((a) => a.fragment === fragment);
  return !!now && (sec.agents ?? []).includes(fragment) && !grantsNow(sec, fragment, now.identity);
}

function formatDate(ms) {
  if (!Number.isFinite(ms) || ms <= 0) return null;
  return new Date(ms).toLocaleDateString(undefined, { month: "short", day: "numeric", year: "numeric" });
}

// Lists connected accounts eligible to lend through Vault from `/api/connections`.
// Single-account providers omit `account`; multi-account providers require an
// explicit connected account id and never fall back to the default account.
export function availableConnections(linked) {
  const out = [];
  for (const p of linked?.providers ?? []) {
    if (p.kind !== "connection") continue;
    const title = p.name || p.provider;
    if (Array.isArray(p.accounts)) {
      for (const a of p.accounts) {
        if (a.disconnecting || a.state !== "connected" || !a.id) continue;
        const label = a.nickname || a.account || a.id;
        out.push({
          key: `${p.provider}:${a.id}`,
          provider: p.provider,
          providerName: title,
          account: a.id,
          label: `${title} · ${label}`,
          accountLabel: label,
          scopes: a.granted ?? [],
          suggestedKey: `${p.provider.replace(/[^a-z0-9]/gi, "_").toUpperCase()}_TOKEN`,
        });
      }
    } else if (p.state === "connected") {
      const label = p.account || title;
      out.push({
        key: p.provider,
        provider: p.provider,
        providerName: title,
        account: null,
        label: p.account ? `${title} · ${p.account}` : title,
        accountLabel: label,
        scopes: p.granted ?? [],
        suggestedKey: `${p.provider.replace(/[^a-z0-9]/gi, "_").toUpperCase()}_TOKEN`,
      });
    }
  }
  return out;
}

// Derives live presentation for a Vault connection entry from its derived
// `connectionState` and the existing `/api/connections` listing.
export function connectionStatus(sec, linked) {
  const conn = sec.connection;
  const prov = (linked?.providers ?? []).find((p) => p.provider === conn.provider) ?? null;
  const providerName = prov?.name || conn.provider;
  let accountObj = null;
  if (prov) {
    if (conn.account && Array.isArray(prov.accounts)) {
      accountObj = prov.accounts.find((a) => a.id === conn.account) ?? null;
    } else if (!conn.account) {
      accountObj = prov;
    }
  }
  const accountLabel = accountObj?.nickname || accountObj?.account || conn.account || null;
  const scopes = accountObj?.granted ?? [];
  const state = sec.connectionState ?? "unavailable";
  const labels = {
    active: "Connected",
    needs_reauthorization: "Reconnect required",
    review: "Review account access",
    provider_unavailable: "Provider unavailable",
    unavailable: "Couldn't check account",
  };
  return {
    providerName,
    accountLabel,
    scopes,
    state,
    active: state === "active",
    needsReview: state === "review",
    needsReconnect: state === "needs_reauthorization",
    unavailable: state === "unavailable",
    stateLabel: labels[state] ?? "Review account access",
  };
}

function suggestVaultName(provider, appName, kept) {
  const clean = (s) => String(s || "").toLowerCase().replace(/[^a-z0-9-]+/g, "-").replace(/^-+|-+$/g, "");
  const label = clean(String(appName || "").split("--")[0]);
  const base = clean(`${provider}${label ? `-${label}` : ""}`).slice(0, 28) || clean(provider).slice(0, 28) || "account";
  if (!kept.has(base)) return base;
  for (let i = 2; i < 100; i++) {
    const cand = `${base.slice(0, 28 - String(i).length)}-${i}`;
    if (!kept.has(cand)) return cand;
  }
  return base;
}

export function createSecrets({ api, el, section, named, computer, apps = () => [], asks, isOpen, reopenSettings, embedded = EMBEDDED }) {
  // Keep the open detail sheet across reloads in the same settings visit
  // (leaving Settings closes it: connections.js closes every provider-sheet).
  let openSheet = null;
  // This page's writes go one at a time, so each names the revision the
  // one before it left (`written`, below).
  let writing = Promise.resolve();
  // What went wrong is said where the person is looking: in the sheet it
  // belongs to (`ADD`: the Add form) while that sheet is open, and
  // otherwise as a line in the section. Each failure is kept (`told`),
  // through the page's redraws, until a sheet that showed it is closed or
  // the person acts in it again, or Settings is left: only in the Settings
  // visit its write began in (`visit`), never a later one. A stale write
  // (409) draws the page again with its sheet open, which says why.
  // Nothing else opens a sheet, so at most one is open.
  const ADD = "";
  const sheets = new Map(); // name -> the newest { sheet, said, showing } drawn
  let told = []; // { name, text, visit }, oldest first
  let lines = null; // the section's lines, as last drawn
  function say(name, text, visit) {
    if (!asks.current(visit)) return;
    told.push({ name, text, visit });
    tell();
  }
  const isShown = (entry) => entry?.sheet.isConnected && entry.sheet.open;
  // every place that says what went wrong, drawn from `told` again
  function tell() {
    told = told.filter((t) => asks.current(t.visit));
    for (const entry of sheets.values()) {
      if (!isShown(entry)) continue;
      entry.showing = told.filter((t) => t.name === entry.name);
      if (!entry.showing.length) continue;
      entry.said.textContent = entry.showing.map((t) => t.text).join(" ");
      entry.said.hidden = false;
    }
    if (!lines) return;
    lines.replaceChildren();
    for (const t of told) {
      if (isShown(sheets.get(t.name))) continue;
      const text = t.name === ADD ? `Add secret: ${t.text}` : t.text.startsWith(t.name) ? t.text : `${t.name}: ${t.text}`;
      const line = el("p", "form-error secret-said", text);
      line.dataset.secretSaid = t.name;
      lines.append(line);
    }
  }
  // what a sheet showed is read: closed, or the person acts in it again
  function read(entry) {
    told = told.filter((t) => !entry.showing.includes(t));
    entry.showing = [];
    entry.said.hidden = true;
    tell();
  }
  // a sheet just drawn, for `name`
  function sheetFor(name, sheet, said) {
    const entry = { name, sheet, said, showing: [] };
    sheets.set(name, entry);
    return entry;
  }

  // The section as last drawn, the Vault it was drawn from, and the
  // identities it drew the computer's agents as (`livesOf`)
  let drawn = null;
  const livesOf = () => (computer()?.agents ?? []).map((a) => `${a.fragment} ${a.identity}`).join(" ");

  function secretsSection(vault, linked = null) {
    const s = section("Secrets");
    s.id = "settings-secrets";
    drawn = { section: s, vault, linked, lives: livesOf() };
    lines = el("div", "secret-lines");
    if (!vault) {
      s.append(el("p", "muted", "Your secrets could not be read."), lines);
      tell();
      return s;
    }
    s.append(el("p", "muted", "Secrets and connected accounts you lend to your agents and apps without ever exposing raw tokens."));
    const list = vault.secrets ?? [];
    s.append(lines);
    const agents = computer()?.agents ?? [];
    const ownApps = apps() ?? [];
    // In another site's page, which could lay controls of its own over
    // these and steer a press, a secret is added, and what may use it and
    // where it goes are changed, in this home's own tab alone (embedded.js):
    // here the list reads, with a link there.
    if (embedded) s.append(ownTab());
    if (list.length) {
      const grid = el("div", "provider-grid");
      grid.append(...list.map((sec) => (sec.connection ? connectionCard(sec, linked, ownApps, embedded) : secretCard(sec, agents, embedded))));
      s.append(grid);
    } else {
      s.append(el("p", "muted", embedded ? "No secrets saved yet." : "No secrets saved yet. Add one here, lend a connected account to an app, or let an agent ask when it needs one."));
    }
    if (embedded) {
      tell();
      return s;
    }
    const kept = new Set(list.map((sec) => sec.name));
    const add = addSecretControl(agents, kept);
    const actionsRow = el("div", "secret-actions-row");
    actionsRow.append(add.button);
    const connectables = availableConnections(linked);
    const dialogs = [add.dialog];
    if (connectables.length) {
      const lend = addConnectionControl(connectables, ownApps, kept);
      actionsRow.append(lend.button);
      dialogs.push(lend.dialog);
    }
    s.append(actionsRow, ...dialogs);
    tell();
    return s;
  }

  function ownTab() {
    const said = el("p", "muted secret-own-tab", "Adding a secret, and changing what may use one, works in this home's own tab. ");
    const tab = el("a", "", "Open it in a tab");
    Object.assign(tab, { href: `${globalThis.location?.origin ?? ""}/settings`, target: "_blank", rel: "noopener" });
    said.append(tab);
    return said;
  }

  // A secret's card; in a frame (`readOnly`) what it says alone, with no
  // sheet to open and nothing to press
  function secretCard(sec, agents, readOnly = false) {
    const card = el("article", "provider secret-card");
    card.dataset.secret = sec.name;
    const active = (sec.hosts?.length ?? 0) > 0;
    const place = placeLabel(sec.place);
    const tile = (big) => {
      const t = el("span", `provider-tile${big ? " big" : ""}`);
      t.append(icon("lock"));
      return t;
    };
    const light = () => {
      const st = el("span", "provider-state");
      st.append(el("span", `provider-light${active ? " on" : ""}`));
      return st;
    };
    const body = el("span", "provider-body");
    const sub = el("span", "provider-sub", active ? sec.hosts.join(", ") : "Parked — sent nowhere yet");
    body.append(el("span", "provider-name", sec.name), sub);
    const count = (sec.agents ?? []).filter((f) => !remadeIn(sec, agents, f)).length;
    const appCount = sec.apps?.length ?? 0;
    const whoParts = [];
    if (count || !appCount) whoParts.push(`${count} ${count === 1 ? "agent" : "agents"}`);
    if (appCount) whoParts.push(`${appCount} ${appCount === 1 ? "app" : "apps"}`);
    const whoText = whoParts.join(" · ");
    const footText = place === "Authorization: Bearer" ? whoText : `${whoText} · ${place}`;
    const foot = el("span", "provider-foot", footText);

    const open = el("button", "provider-open");
    open.type = "button";
    open.dataset.action = "open";
    open.setAttribute("aria-haspopup", "dialog");
    open.setAttribute("aria-label", `${sec.name}: ${active ? sec.hosts.join(", ") : "Parked"}`);

    // Detail sheet
    const sheet = el("dialog", "provider-sheet secret-sheet");
    sheet.dataset.secretSheet = sec.name;
    sheet.setAttribute("aria-label", sec.name);
    sheet.tabIndex = -1;
    const show = () => {
      sheet.showModal();
      sheet.focus();
    };
    const top = el("div", "provider-sheet-head");
    const titled = el("div");
    titled.append(el("h3", null, sec.name), el("p", "provider-kind", `Vault secret · ${place}`));
    const close = el("button", "icon-button provider-close");
    close.type = "button";
    close.setAttribute("aria-label", "Close");
    close.append(icon("x"));
    close.onclick = () => sheet.close();
    top.append(tile(true), titled, close);

    const inner = el("div", "provider-sheet-body");

    // The secret as this sheet shows it. Every write is onto that one
    // (`held`): a change since (an agent's Allow, another tab, the CLI) is
    // refused (409), never taken in or written over, and the sheet is drawn
    // again from what the Vault now holds. A write's answer is the secret as
    // it now is, which the next one builds on.
    let shown = sec;
    const said = el("p", "form-error secret-said");
    said.hidden = true;
    const entry = sheetFor(sec.name, sheet, said);
    const dismiss = () => read(entry);
    // drawn again after a stale write, or after an edit made in it: open
    const reopen = openSheet?.secret === sec.name && asks.current(openSheet.visit) && isOpen();
    const path = `/api/vault/${encodeURIComponent(sec.name)}`;
    function written(write) {
      const run = writing.then(async () => {
        const saved = await write(shown);
        if (saved?.revision) shown = saved;
      });
      writing = run.catch(() => {});
      return run;
    }
    async function failed(e, fallback, visit) {
      const text = e?.message || fallback;
      if (e?.status !== 409) return say(sec.name, text, visit);
      // stale: drawn again from what the Vault holds, which says why, in
      // the visit its write began in alone
      if (!asks.current(visit)) return;
      say(sec.name, text, visit);
      openSheet = { secret: sec.name, visit };
      await reopenSettings();
    }

    // Status + two-step remove
    const status = el("div", "provider-status");
    const words = el("span", "provider-status-text");
    words.append(el("span", "provider-state-name", active ? "Active" : "Parked"));
    const when = formatDate(sec.setAt);
    if (when) words.append(el("span", "provider-account", `Value set ${when}`));
    const actions = el("div", "settings-actions");
    function renderRemove(confirming) {
      actions.replaceChildren();
      if (!confirming) {
        const rm = el("button", "quiet", "Remove");
        rm.type = "button";
        rm.dataset.action = "remove-secret";
        rm.onclick = () => renderRemove(true);
        actions.append(rm);
        return;
      }
      const yes = el("button", "quiet", `Remove ${sec.name}?`);
      yes.type = "button";
      yes.dataset.action = "confirm-remove-secret";
      const cancel = el("button", "quiet", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => {
        dismiss();
        renderRemove(false);
      };
      yes.onclick = async () => {
        const visit = asks.now("settings");
        yes.disabled = true;
        cancel.disabled = true;
        dismiss();
        try {
          await written((now) => api("DELETE", now.revision ? `${path}?held=${encodeURIComponent(now.revision)}` : path));
          openSheet = null;
          sheet.close();
          await reopenSettings();
        } catch (e) {
          yes.disabled = false;
          cancel.disabled = false;
          await failed(e, "Could not remove secret", visit);
        }
      };
      actions.append(yes, cancel);
    }
    renderRemove(false);
    status.append(light(), words, actions);
    inner.append(status, said);

    // Which agents may use it
    const knownFragments = new Set(agents.map((a) => a.fragment));
    const listedAgents = [
      ...agents.map((a) => a.fragment),
      ...(sec.agents ?? []).filter((f) => !knownFragments.has(f)),
    ];
    if (listedAgents.length) {
      const who = el("div", "provider-block provider-agents");
      who.append(el("h4", null, "Which agents may use it"));
      for (const fragment of listedAgents) {
        // granted to a fragment of its name made again since: not this one
        const remade = remadeIn(sec, agents, fragment);
        const allowed = (sec.agents ?? []).includes(fragment) && !remade;
        const row = el("div", remade ? "provider-agent made-again" : "provider-agent");
        const face = el("span", "settings-agent-name");
        face.dataset.agentFace = fragment;
        const flip = el("button", "provider-switch");
        flip.type = "button";
        flip.dataset.agent = fragment;
        flip.setAttribute("aria-pressed", String(allowed));
        named(flip, fragment, (t) => `${t} may use ${sec.name}`, "aria-label");
        flip.onclick = async () => {
          dismiss();
          if (allowed && (sec.agents ?? []).length === 1 && !(sec.apps?.length)) {
            said.textContent = "Keep at least one agent, or remove the secret instead.";
            said.hidden = false;
            return;
          }
          const visit = asks.now("settings");
          flip.disabled = true;
          openSheet = { secret: sec.name, visit };
          try {
            await written((now) => {
              const next = allowed ? now.agents.filter((x) => x !== fragment) : [...new Set([...now.agents, fragment])];
              const apps = now.apps ?? [];
              if (!next.length && !apps.length) throw new Error("Keep at least one agent, or remove the secret instead.");
              // turned on again: granted as it is now, its old grant not kept
              const renew = remade ? { renew: [fragment] } : {};
              return api("PUT", path, { hosts: now.hosts, place: now.place, agents: next, ...(apps.length ? { apps } : {}), ...renew, held: now.revision });
            });
            await reopenSettings();
          } catch (e) {
            flip.disabled = false;
            await failed(e, "That was not changed", visit);
          }
        };
        row.append(face, flip);
        if (remade) {
          // on a line of its own, under its name
          const note = el("span", "use", "Made again since: no access");
          note.dataset.remade = fragment;
          row.append(note);
        }
        who.append(row);
      }
      inner.append(who);
    }

    // Allowed hosts (keeps existing sealed value)
    const hostsBlock = el("div", "provider-block");
    hostsBlock.append(el("h4", null, "Allowed hosts"));
    const hostsForm = el("form", "provider-key secret-hosts-form");
    const hostsInput = el("input");
    hostsInput.type = "text";
    hostsInput.autocomplete = "off";
    hostsInput.spellcheck = false;
    hostsInput.value = (sec.hosts ?? []).join(", ");
    hostsInput.placeholder = "api.example.com (blank to park)";
    hostsInput.setAttribute("aria-label", `Allowed hosts for ${sec.name}`);
    const hostsSave = el("button", "quiet", "Save hosts");
    hostsSave.type = "submit";
    hostsForm.append(hostsInput, hostsSave);
    hostsForm.onsubmit = async (e) => {
      e.preventDefault();
      dismiss();
      const visit = asks.now("settings");
      const hosts = parseHosts(hostsInput.value);
      hostsSave.disabled = true;
      openSheet = { secret: sec.name, visit };
      try {
        await written((now) => api("PUT", path, { hosts, place: now.place, agents: now.agents, ...(now.apps?.length ? { apps: now.apps } : {}), held: now.revision }));
        await reopenSettings();
      } catch (err) {
        hostsSave.disabled = false;
        await failed(err, "Could not update hosts", visit);
      }
    };
    hostsBlock.append(hostsForm, el("p", "muted provider-detail", "Exact public DNS names, comma-separated (up to 8). Leave empty to park."));
    inner.append(hostsBlock);

    // Replace value (masked; never shows existing value)
    const replaceBlock = el("div", "provider-block");
    replaceBlock.append(el("h4", null, "Replace value"));
    const replaceForm = el("form", "provider-key secret-replace-form");
    const valueInput = el("input");
    valueInput.type = "password";
    valueInput.autocomplete = "off";
    valueInput.spellcheck = false;
    valueInput.dataset.lpignore = "true";
    valueInput.placeholder = "Paste a new value";
    valueInput.setAttribute("aria-label", `New value for ${sec.name}`);
    const replaceSave = el("button", "quiet", "Replace");
    replaceSave.type = "submit";
    replaceForm.append(valueInput, replaceSave);
    replaceForm.onsubmit = async (e) => {
      e.preventDefault();
      dismiss();
      const val = valueInput.value.trim();
      if (!val) {
        said.textContent = "Paste a new value first.";
        said.hidden = false;
        valueInput.focus();
        return;
      }
      const visit = asks.now("settings");
      replaceSave.disabled = true;
      openSheet = { secret: sec.name, visit };
      try {
        await written((now) => api("PUT", path, { value: val, hosts: now.hosts, place: now.place, agents: now.agents, ...(now.apps?.length ? { apps: now.apps } : {}), held: now.revision }));
        valueInput.value = "";
        await reopenSettings();
      } catch (err) {
        replaceSave.disabled = false;
        // refused as stale, it is pasted again onto what the sheet then shows
        if (err?.status === 409) valueInput.value = "";
        await failed(err, "Could not replace value", visit);
      }
    };
    replaceBlock.append(replaceForm);
    inner.append(replaceBlock);

    sheet.append(top, inner);
    closeOnOutsidePress(sheet);
    sheet.onclose = () => {
      valueInput.value = "";
      dismiss();
      if (openSheet?.secret === sec.name) openSheet = null;
    };
    open.onclick = () => {
      openSheet = { secret: sec.name, visit: asks.now("settings") };
      show();
      tell();
    };
    card.append(tile(false), body, light(), foot);
    if (readOnly) return card;
    card.append(open, sheet);

    if (reopen) {
      queueMicrotask(() => {
        if (!sheet.isConnected || sheet.open || !isOpen()) return;
        show();
        tell();
      });
    }
    return card;
  }

  // `kept`: the names already saved; a PUT sets a secret whole, so Add never
  // takes one of them (its own sheet changes it), nor one saved since
  // (`held: "none"`, which the Vault refuses for a name it keeps)
  function addSecretControl(agents, kept) {
    const button = el("button", "quiet agent-add-open");
    button.type = "button";
    button.dataset.action = "add-secret";
    button.append(icon("plus"), el("span", null, "Add secret"));

    const dialog = el("dialog", "provider-sheet secret-sheet");
    dialog.dataset.addSecret = "1";
    dialog.setAttribute("aria-label", "Add secret");
    dialog.tabIndex = -1;

    const top = el("div", "provider-sheet-head");
    const tile = el("span", "provider-tile big");
    tile.append(icon("lock"));
    const titled = el("div");
    titled.append(el("h3", null, "Add secret"), el("p", "provider-kind", "Stored sealed in your Vault — your agents never see the value."));
    const close = el("button", "icon-button provider-close");
    close.type = "button";
    close.setAttribute("aria-label", "Close");
    close.append(icon("x"));
    close.onclick = () => dialog.close();
    top.append(tile, titled, close);

    const form = el("form", "provider-sheet-body secret-add-form");
    const nameInput = el("input");
    nameInput.type = "text";
    nameInput.autocomplete = "off";
    nameInput.spellcheck = false;
    nameInput.placeholder = "github";
    nameInput.dataset.field = "name";
    const nameLabel = el("label", "secret-field-label");
    nameLabel.append(el("span", null, "Name (lowercase letters, digits, hyphens)"), nameInput);

    const valueInput = el("input");
    valueInput.type = "password";
    valueInput.autocomplete = "off";
    valueInput.spellcheck = false;
    valueInput.dataset.lpignore = "true";
    valueInput.placeholder = "Paste the token or key";
    valueInput.dataset.field = "value";
    const valueLabel = el("label", "secret-field-label");
    valueLabel.append(el("span", null, "Value"), valueInput);

    const hostsInput = el("input");
    hostsInput.type = "text";
    hostsInput.autocomplete = "off";
    hostsInput.spellcheck = false;
    hostsInput.placeholder = "api.github.com (optional; blank to park)";
    hostsInput.dataset.field = "hosts";
    const hostsLabel = el("label", "secret-field-label");
    hostsLabel.append(el("span", null, "Allowed hosts"), hostsInput);

    // Agent switches (default: first agent on when available)
    const selected = new Set(agents.length ? [agents[0].fragment] : []);
    const agentsBlock = el("div", "provider-block provider-agents");
    agentsBlock.append(el("h4", null, "Which agents may use it"));
    if (agents.length) {
      for (const a of agents) {
        const row = el("div", "provider-agent");
        const face = el("span", "settings-agent-name");
        face.dataset.agentFace = a.fragment;
        const flip = el("button", "provider-switch");
        flip.type = "button";
        flip.dataset.agent = a.fragment;
        flip.setAttribute("aria-pressed", String(selected.has(a.fragment)));
        named(flip, a.fragment, (t) => `Allow ${t}`, "aria-label");
        flip.onclick = () => {
          if (selected.has(a.fragment)) selected.delete(a.fragment);
          else selected.add(a.fragment);
          flip.setAttribute("aria-pressed", String(selected.has(a.fragment)));
        };
        row.append(face, flip);
        agentsBlock.append(row);
      }
    } else {
      agentsBlock.append(el("p", "muted provider-detail", "Create an agent first to grant it a secret."));
    }

    const said = el("p", "form-error secret-said");
    said.hidden = true;
    const entry = sheetFor(ADD, dialog, said);
    const dismiss = () => read(entry);
    const footer = el("div", "settings-actions secret-form-actions");
    const save = el("button", "primary", "Save secret");
    save.type = "submit";
    save.disabled = !agents.length;
    const cancel = el("button", "quiet", "Cancel");
    cancel.type = "button";
    cancel.onclick = () => dialog.close();
    footer.append(save, cancel);

    form.append(nameLabel, valueLabel, hostsLabel, agentsBlock, said, footer);
    form.onsubmit = async (e) => {
      e.preventDefault();
      dismiss();
      const name = nameInput.value.trim().toLowerCase();
      const value = valueInput.value.trim();
      const chosen = [...selected];
      if (!name) {
        said.textContent = "Enter a name for the secret.";
        said.hidden = false;
        nameInput.focus();
        return;
      }
      if (kept.has(name)) {
        said.textContent = `You already keep ${name}: open it to change it.`;
        said.hidden = false;
        nameInput.focus();
        return;
      }
      if (!value) {
        said.textContent = "Paste the secret value.";
        said.hidden = false;
        valueInput.focus();
        return;
      }
      if (!chosen.length) {
        said.textContent = "Choose at least one agent.";
        said.hidden = false;
        return;
      }
      const visit = asks.now("settings");
      save.disabled = true;
      try {
        await api("PUT", `/api/vault/${encodeURIComponent(name)}`, {
          value,
          hosts: parseHosts(hostsInput.value),
          agents: chosen,
          held: "none",
        });
        valueInput.value = "";
        nameInput.value = "";
        hostsInput.value = "";
        dialog.close();
        await reopenSettings();
      } catch (err) {
        save.disabled = false;
        say(ADD, err.message || "Could not save secret", visit);
      }
    };

    dialog.append(top, form);
    closeOnOutsidePress(dialog);
    dialog.onclose = () => {
      valueInput.value = "";
      dismiss();
    };
    button.onclick = () => {
      dialog.showModal();
      nameInput.focus();
      tell();
    };
    return { button, dialog };
  }

  // A Vault connected-account card and its detail sheet.
  function connectionCard(sec, linked, ownApps, readOnly = false) {
    const card = el("article", "provider secret-card connection-secret-card");
    card.dataset.secret = sec.name;
    card.dataset.connectionProvider = sec.connection.provider;
    const info = connectionStatus(sec, linked);
    const tile = (big) => {
      const t = el("span", `provider-tile${big ? " big" : ""}`);
      t.append(icon("link"));
      return t;
    };
    const light = () => {
      const st = el("span", "provider-state");
      const cls = info.active ? " on" : info.needsReview || info.needsReconnect ? " warn" : "";
      st.append(el("span", `provider-light${cls}`));
      return st;
    };
    const subParts = [info.providerName];
    if (info.accountLabel && info.accountLabel !== info.providerName) subParts.push(info.accountLabel);
    if (!info.active) subParts.push(info.stateLabel);
    const subText = subParts.join(" · ");
    const body = el("span", "provider-body");
    body.append(el("span", "provider-name", sec.name), el("span", "provider-sub", subText));
    const appCount = sec.apps?.length ?? 0;
    const foot = el("span", "provider-foot", `${appCount} ${appCount === 1 ? "app" : "apps"} · Connected account`);

    const open = el("button", "provider-open");
    open.type = "button";
    open.dataset.action = "open";
    open.setAttribute("aria-haspopup", "dialog");
    open.setAttribute("aria-label", `${sec.name}: ${subText}`);

    const sheet = el("dialog", "provider-sheet secret-sheet");
    sheet.dataset.secretSheet = sec.name;
    sheet.setAttribute("aria-label", sec.name);
    sheet.tabIndex = -1;
    const show = () => {
      sheet.showModal();
      sheet.focus();
    };
    const top = el("div", "provider-sheet-head");
    const titled = el("div");
    titled.append(el("h3", null, sec.name), el("p", "provider-kind", `Connected account · ${info.providerName}`));
    const close = el("button", "icon-button provider-close");
    close.type = "button";
    close.setAttribute("aria-label", "Close");
    close.append(icon("x"));
    close.onclick = () => sheet.close();
    top.append(tile(true), titled, close);

    const inner = el("div", "provider-sheet-body");
    let shown = sec;
    const said = el("p", "form-error secret-said");
    said.hidden = true;
    const entry = sheetFor(sec.name, sheet, said);
    const dismiss = () => read(entry);
    const reopen = openSheet?.secret === sec.name && asks.current(openSheet.visit) && isOpen();
    const path = `/api/vault/${encodeURIComponent(sec.name)}`;
    function written(write) {
      const run = writing.then(async () => {
        const saved = await write(shown);
        if (saved?.revision) shown = saved;
      });
      writing = run.catch(() => {});
      return run;
    }
    async function failed(e, fallback, visit) {
      const text = e?.message || fallback;
      if (e?.status !== 409) return say(sec.name, text, visit);
      if (!asks.current(visit)) return;
      say(sec.name, text, visit);
      openSheet = { secret: sec.name, visit };
      await reopenSettings();
    }

    // Status + repair/retry/remove actions
    const status = el("div", "provider-status");
    const words = el("span", "provider-status-text");
    words.append(el("span", "provider-state-name", info.stateLabel));
    if (info.accountLabel) words.append(el("span", "provider-account", info.accountLabel));
    if (info.scopes.length) words.append(el("span", "provider-account", `${info.scopes.length} ${info.scopes.length === 1 ? "permission" : "permissions"}`));
    const actions = el("div", "settings-actions");
    function renderActions(confirming) {
      actions.replaceChildren();
      if (!confirming) {
        if (info.needsReview) {
          const approve = el("button", "primary", "Approve again");
          approve.type = "button";
          approve.dataset.action = "approve-connection";
          approve.onclick = async () => {
            dismiss();
            const visit = asks.now("settings");
            approve.disabled = true;
            openSheet = { secret: sec.name, visit };
            try {
              await written((now) => api("PUT", path, { connection: now.connection, apps: now.apps, held: now.revision }));
              await reopenSettings();
            } catch (e) {
              approve.disabled = false;
              await failed(e, "Could not approve account access", visit);
            }
          };
          actions.append(approve);
        } else if (info.unavailable) {
          const retry = el("button", "quiet", "Retry");
          retry.type = "button";
          retry.dataset.action = "retry-connection";
          retry.onclick = async () => {
            retry.disabled = true;
            openSheet = { secret: sec.name, visit: asks.now("settings") };
            await reopenSettings();
          };
          actions.append(retry);
        }
        const rm = el("button", "quiet", "Remove");
        rm.type = "button";
        rm.dataset.action = "remove-secret";
        rm.onclick = () => renderActions(true);
        actions.append(rm);
        return;
      }
      const yes = el("button", "quiet", `Remove ${sec.name}?`);
      yes.type = "button";
      yes.dataset.action = "confirm-remove-secret";
      const cancel = el("button", "quiet", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => {
        dismiss();
        renderActions(false);
      };
      yes.onclick = async () => {
        const visit = asks.now("settings");
        yes.disabled = true;
        cancel.disabled = true;
        dismiss();
        try {
          await written((now) => api("DELETE", now.revision ? `${path}?held=${encodeURIComponent(now.revision)}` : path));
          openSheet = null;
          sheet.close();
          await reopenSettings();
        } catch (e) {
          yes.disabled = false;
          cancel.disabled = false;
          await failed(e, "Could not remove connected account access", visit);
        }
      };
      actions.append(yes, cancel);
    }
    renderActions(false);
    status.append(light(), words, actions);
    inner.append(status, said);

    if (info.needsReconnect) {
      inner.append(el("p", "muted provider-detail", `Reconnect ${info.providerName} in Settings → Connections to restore access.`));
    }

    // Apps bound to this connected account
    const appsBlock = el("div", "provider-block");
    appsBlock.append(
      el("h4", null, "Which apps may use it"),
      el("p", "muted provider-detail", "Anyone you share an app with can run its operations using this lent account, and editors can change how the app uses it."),
    );
    for (const binding of sec.apps ?? []) {
      const row = el("div", "secret-app-row");
      const meta = el("span", "secret-app-meta");
      const appName = el("span", "settings-agent-name", binding.app);
      const keyBadge = el("code", null, binding.key);
      meta.append(appName, keyBadge);
      const rowActions = el("span", "settings-actions");
      const lifeVal = sec.lives?.apps?.[binding.app];
      if (lifeVal === null) {
        meta.append(el("span", "use", "App missing or recreated: no access"));
        const grantAgain = el("button", "quiet", "Grant again");
        grantAgain.type = "button";
        grantAgain.dataset.action = "renew-app";
        grantAgain.dataset.app = binding.app;
        grantAgain.disabled = !info.active;
        grantAgain.onclick = async () => {
          if (!info.active) return;
          dismiss();
          const visit = asks.now("settings");
          grantAgain.disabled = true;
          openSheet = { secret: sec.name, visit };
          try {
            await written((now) => api("PUT", path, { connection: now.connection, apps: now.apps, renew: [binding.app], held: now.revision }));
            await reopenSettings();
          } catch (e) {
            grantAgain.disabled = !info.active;
            await failed(e, "Could not renew app access", visit);
          }
        };
        rowActions.append(grantAgain);
      }
      if ((sec.apps?.length ?? 0) > 1) {
        const unbind = el("button", "quiet", "Remove");
        unbind.type = "button";
        unbind.dataset.action = "remove-app";
        unbind.dataset.app = binding.app;
        unbind.onclick = async () => {
          dismiss();
          const visit = asks.now("settings");
          unbind.disabled = true;
          openSheet = { secret: sec.name, visit };
          try {
            await written((now) => {
              const nextApps = (now.apps ?? []).filter((a) => a.app !== binding.app);
              return api("PUT", path, { connection: now.connection, apps: nextApps, held: now.revision });
            });
            await reopenSettings();
          } catch (e) {
            unbind.disabled = false;
            await failed(e, "Could not remove app", visit);
          }
        };
        rowActions.append(unbind);
      }
      row.append(meta, rowActions);
      appsBlock.append(row);
    }

    // Add another app to this connected account (no app preselected).
    // Disabled while the account awaits review or is inactive so adding/renewing
    // one app can never silently approve other existing bindings.
    const boundNames = new Set((sec.apps ?? []).map((a) => a.app));
    const addableApps = ownApps.filter((f) => !boundNames.has(f.name));
    if (info.needsReview) {
      appsBlock.append(el("p", "muted provider-detail", "Approve account access above before adding or renewing apps."));
    }
    if (addableApps.length) {
      const addForm = el("form", "secret-app-form");
      const appSelect = el("select");
      appSelect.dataset.field = "app";
      appSelect.setAttribute("aria-label", "Choose an app");
      appSelect.disabled = !info.active;
      const blank = el("option", null, "Choose an app…");
      blank.value = "";
      appSelect.append(blank);
      for (const f of addableApps) {
        const opt = el("option", null, f.title ? `${f.title} (${f.name})` : f.name);
        opt.value = f.name;
        appSelect.append(opt);
      }
      const keyInput = el("input");
      keyInput.type = "text";
      keyInput.autocomplete = "off";
      keyInput.spellcheck = false;
      keyInput.dataset.field = "key";
      keyInput.placeholder = `${sec.connection.provider.replace(/[^a-z0-9]/gi, "_").toUpperCase()}_TOKEN`;
      keyInput.setAttribute("aria-label", "Placeholder key name");
      keyInput.disabled = !info.active;
      const addBtn = el("button", "quiet", "Add app");
      addBtn.type = "submit";
      let busy = false;
      const syncDisabled = () => {
        addBtn.disabled = !info.active || busy || !appSelect.value || !keyInput.value.trim();
      };
      appSelect.onchange = syncDisabled;
      keyInput.oninput = syncDisabled;
      syncDisabled();
      addForm.append(appSelect, keyInput, addBtn);
      addForm.onsubmit = async (e) => {
        e.preventDefault();
        if (!info.active) return;
        dismiss();
        const app = appSelect.value;
        const key = keyInput.value.trim();
        if (!app || !key || busy) return;
        const visit = asks.now("settings");
        busy = true;
        syncDisabled();
        openSheet = { secret: sec.name, visit };
        try {
          await written((now) => {
            const nextApps = [...(now.apps ?? []).filter((a) => a.app !== app), { app, key }];
            return api("PUT", path, { connection: now.connection, apps: nextApps, held: now.revision });
          });
          await reopenSettings();
        } catch (err) {
          busy = false;
          syncDisabled();
          await failed(err, "Could not add app", visit);
        }
      };
      appsBlock.append(addForm);
    }
    inner.append(appsBlock);

    sheet.append(top, inner);
    closeOnOutsidePress(sheet);
    sheet.onclose = () => {
      dismiss();
      if (openSheet?.secret === sec.name) openSheet = null;
    };
    open.onclick = () => {
      openSheet = { secret: sec.name, visit: asks.now("settings") };
      show();
      tell();
    };
    card.append(tile(false), body, light(), foot);
    if (readOnly) return card;
    card.append(open, sheet);
    if (reopen) {
      queueMicrotask(() => {
        if (!sheet.isConnected || sheet.open || !isOpen()) return;
        show();
        tell();
      });
    }
    return card;
  }

  // Dialog to lend a connected account to an app as a Vault entry.
  function addConnectionControl(connectables, ownApps, kept) {
    const button = el("button", "quiet agent-add-open");
    button.type = "button";
    button.dataset.action = "add-connection";
    button.append(icon("link"), el("span", null, "Lend connected account"));

    const dialog = el("dialog", "provider-sheet secret-sheet");
    dialog.dataset.addConnection = "1";
    dialog.setAttribute("aria-label", "Lend connected account");
    dialog.tabIndex = -1;

    const top = el("div", "provider-sheet-head");
    const tile = el("span", "provider-tile big");
    tile.append(icon("link"));
    const titled = el("div");
    titled.append(el("h3", null, "Lend connected account"), el("p", "provider-kind", "Let an app call this account's API without ever holding its tokens."));
    const close = el("button", "icon-button provider-close");
    close.type = "button";
    close.setAttribute("aria-label", "Close");
    close.append(icon("x"));
    close.onclick = () => dialog.close();
    top.append(tile, titled, close);

    const form = el("form", "provider-sheet-body secret-add-form");
    const accountSelect = el("select");
    accountSelect.dataset.field = "connection";
    for (const c of connectables) {
      const opt = el("option", null, c.label);
      opt.value = c.key;
      accountSelect.append(opt);
    }
    const accountLabel = el("label", "secret-field-label");
    accountLabel.append(el("span", null, "Connected account"), accountSelect);

    const appSelect = el("select");
    appSelect.dataset.field = "app";
    const blankApp = el("option", null, "Choose an app…");
    blankApp.value = "";
    appSelect.append(blankApp);
    for (const f of ownApps) {
      const opt = el("option", null, f.title ? `${f.title} (${f.name})` : f.name);
      opt.value = f.name;
      appSelect.append(opt);
    }
    const appLabel = el("label", "secret-field-label");
    appLabel.append(el("span", null, "App"), appSelect);

    const keyInput = el("input");
    keyInput.type = "text";
    keyInput.autocomplete = "off";
    keyInput.spellcheck = false;
    keyInput.dataset.field = "key";
    keyInput.value = connectables[0]?.suggestedKey ?? "";
    const keyLabel = el("label", "secret-field-label");
    keyLabel.append(el("span", null, "Placeholder name in app code (e.g. GOOGLE_TOKEN)"), keyInput);

    const nameInput = el("input");
    nameInput.type = "text";
    nameInput.autocomplete = "off";
    nameInput.spellcheck = false;
    nameInput.dataset.field = "name";
    let nameEdited = false;
    const nameLabel = el("label", "secret-field-label");
    nameLabel.append(el("span", null, "Vault entry name"), nameInput);

    const shareNote = el("p", "muted provider-detail", "Anyone you share this app with can run its operations using this lent account, and editors can change its code.");
    const said = el("p", "form-error secret-said");
    said.hidden = true;
    const entry = sheetFor(ADD, dialog, said);
    const dismiss = () => read(entry);

    const footer = el("div", "settings-actions secret-form-actions");
    const save = el("button", "primary", "Lend account");
    save.type = "submit";
    const cancel = el("button", "quiet", "Cancel");
    cancel.type = "button";
    cancel.onclick = () => dialog.close();
    footer.append(save, cancel);

    let busy = false;
    const chosenConn = () => connectables.find((c) => c.key === accountSelect.value) ?? connectables[0];
    const refreshSuggestion = () => {
      const c = chosenConn();
      if (!nameEdited && c) nameInput.value = suggestVaultName(c.provider, appSelect.value, kept);
    };
    const syncDisabled = () => {
      save.disabled = busy || !appSelect.value || !keyInput.value.trim() || !nameInput.value.trim();
    };
    accountSelect.onchange = () => {
      const c = chosenConn();
      if (c) keyInput.value = c.suggestedKey;
      refreshSuggestion();
      syncDisabled();
    };
    appSelect.onchange = () => {
      refreshSuggestion();
      syncDisabled();
    };
    nameInput.oninput = () => {
      nameEdited = true;
      syncDisabled();
    };
    keyInput.oninput = syncDisabled;
    refreshSuggestion();
    syncDisabled();

    form.append(accountLabel, appLabel, keyLabel, nameLabel, shareNote, said, footer);
    form.onsubmit = async (e) => {
      e.preventDefault();
      dismiss();
      if (busy) return;
      const c = chosenConn();
      const name = nameInput.value.trim().toLowerCase();
      const app = appSelect.value;
      const key = keyInput.value.trim();
      if (!c || !app || !key || !name) return;
      if (kept.has(name)) {
        said.textContent = `You already keep ${name}: open it to change it.`;
        said.hidden = false;
        nameInput.focus();
        return;
      }
      const visit = asks.now("settings");
      busy = true;
      syncDisabled();
      try {
        const connection = c.account ? { provider: c.provider, account: c.account } : { provider: c.provider };
        await api("PUT", `/api/vault/${encodeURIComponent(name)}`, {
          connection,
          apps: [{ app, key }],
          held: "none",
        });
        dialog.close();
        await reopenSettings();
      } catch (err) {
        busy = false;
        syncDisabled();
        say(ADD, err.message || "Could not lend connected account", visit);
      }
    };

    dialog.append(top, form);
    closeOnOutsidePress(dialog);
    dialog.onclose = () => dismiss();
    button.onclick = () => {
      dialog.showModal();
      appSelect.focus();
      tell();
    };
    return { button, dialog };
  }

  // The computer's agents read again while Settings are shown (settings.js
  // `agentsChanged`): one made again under its name holds another identity,
  // so the section is drawn again in place, from the Vault as it was read,
  // and no switch or count shows the old agent's access as the new one's
  // (FIN-678). A sheet open in it opens again (`openSheet`).
  function secretsChanged() {
    const d = drawn;
    if (!d?.section.isConnected || !isOpen() || livesOf() === d.lives) return;
    d.section.replaceWith(secretsSection(d.vault, d.linked));
  }

  return { secretsSection, secretsChanged };
}
