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

function safeHttps(raw) {
  try {
    const url = new URL(String(raw ?? ""));
    return url.protocol === "https:" ? url.toString() : null;
  } catch {
    return null;
  }
}

function slugifySecretName(raw) {
  return String(raw ?? "")
    .toLowerCase()
    .replace(/[^a-z0-9]+/g, "-")
    .replace(/^-+|-+$/g, "")
    .slice(0, 32)
    .replace(/-+$/, "");
}

export function createSecrets({ api, el, section, named, computer, asks, isOpen, reopenSettings, embedded = EMBEDDED }) {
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

  // The section as last drawn, the Vault and password manager sources it was
  // drawn from, and the identities it drew the computer's agents as (`livesOf`)
  let drawn = null;
  const livesOf = () => (computer()?.agents ?? []).map((a) => `${a.fragment} ${a.identity}`).join(" ");

  function secretsSection(vault, vaultSources = null) {
    const s = section("Secrets");
    s.id = "settings-secrets";
    drawn = { section: s, vault, vaultSources, lives: livesOf() };
    lines = el("div", "secret-lines");
    if (!vault) {
      s.append(el("p", "muted", "Your secrets could not be read."), lines);
      tell();
      return s;
    }
    s.append(el("p", "muted", "Secrets your agents can send to specific hosts without ever seeing the values."));
    const list = vault.secrets ?? [];
    const sourcesList = vaultSources?.sources ?? [];
    const disabledLinks = vaultSources?.disabled ?? [];
    const sourceMap = new Map(sourcesList.map((entry) => [entry.info.source, entry]));
    const connectedSources = sourcesList.filter((entry) => entry.link);
    s.append(lines);
    const agents = computer()?.agents ?? [];
    // In another site's page, which could lay controls of its own over
    // these and steer a press, a secret is added, and what may use it and
    // where it goes are changed, in this home's own tab alone (embedded.js):
    // here the list reads, with a link there.
    if (embedded) s.append(ownTab());
    if (list.length) {
      const grid = el("div", "provider-grid");
      grid.append(...list.map((sec) => secretCard(sec, agents, sourceMap, embedded)));
      s.append(grid);
    } else {
      s.append(el("p", "muted", embedded ? "No secrets saved yet." : "No secrets saved yet. Add one here, or let an agent ask when it needs one."));
    }
    if (embedded) {
      tell();
      return s;
    }
    const add = addSecretControl(agents, new Set(list.map((sec) => sec.name)), connectedSources);
    s.append(add.button, add.dialog);
    if (sourcesList.length || disabledLinks.length) {
      const block = el("div", "vault-sources-block");
      block.dataset.vaultSources = "1";
      block.append(el("h4", null, "Password managers"));
      const grid = el("div", "provider-grid");
      for (const entry of sourcesList) {
        grid.append(sourceCard(entry, (sourceId) => add.openWithSource(sourceId)));
      }
      for (const entry of disabledLinks) {
        grid.append(disabledSourceCard(entry));
      }
      block.append(grid);
      s.append(block);
    }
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
  function secretCard(sec, agents, sourceMap = new Map(), readOnly = false) {
    const card = el("article", "provider secret-card");
    card.dataset.secret = sec.name;
    const active = (sec.hosts?.length ?? 0) > 0;
    const place = placeLabel(sec.place);
    const fromSource = sec.from ? sourceMap.get(sec.from.source) : null;
    const sourceTitle = sec.from ? (fromSource?.info?.title || sec.from.source) : null;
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
    if (sourceTitle) whoParts.push(sourceTitle);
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
    titled.append(el("h3", null, sec.name), el("p", "provider-kind", `${sourceTitle || "Vault secret"} · ${place}`));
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
    if (sec.from) {
      words.append(el("span", "provider-account", `From ${sourceTitle}: ${sec.from.label || sec.from.ref}`));
      if (!fromSource?.link) {
        words.append(el("span", "provider-account", `Reconnect ${sourceTitle} to use this secret`));
      }
    } else {
      const when = formatDate(sec.setAt);
      if (when) words.append(el("span", "provider-account", `Value set ${when}`));
    }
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
    replaceBlock.append(el("h4", null, sec.from ? "Replace with a local value" : "Replace value"));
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

  function sourceCard(entry, onAddFrom) {
    const { info, link } = entry;
    const card = el("article", "provider vault-source-card");
    card.dataset.vaultSource = info.source;
    const connected = Boolean(link);
    const tile = (big) => {
      const t = el("span", `provider-tile${big ? " big" : ""}`);
      t.append(icon("lock"));
      return t;
    };
    const light = () => {
      const st = el("span", "provider-state");
      st.append(el("span", `provider-light${connected ? " on" : ""}`));
      return st;
    };
    const body = el("span", "provider-body");
    body.append(
      el("span", "provider-name", info.title),
      el("span", "provider-sub", connected ? link.label : "Not connected"),
    );
    const foot = el("span", "provider-foot", connected ? "Connected" : "Password manager");
    const open = el("button", "provider-open");
    open.type = "button";
    open.dataset.action = "open";
    open.setAttribute("aria-haspopup", "dialog");
    open.setAttribute("aria-label", `${info.title}: ${connected ? link.label : "Not connected"}`);

    const sheet = el("dialog", "provider-sheet secret-sheet");
    sheet.dataset.vaultSourceSheet = info.source;
    sheet.setAttribute("aria-label", info.title);
    sheet.tabIndex = -1;
    const top = el("div", "provider-sheet-head");
    const titled = el("div");
    titled.append(el("h3", null, info.title), el("p", "provider-kind", "Password manager source"));
    const close = el("button", "icon-button provider-close");
    close.type = "button";
    close.setAttribute("aria-label", "Close");
    close.append(icon("x"));
    close.onclick = () => sheet.close();
    top.append(tile(true), titled, close);

    const inner = el("div", "provider-sheet-body");
    const said = el("p", "form-error secret-said");
    said.hidden = true;
    const status = el("div", "provider-status");
    const words = el("span", "provider-status-text");
    words.append(el("span", "provider-state-name", connected ? "Connected" : "Not connected"));
    if (connected) {
      const when = formatDate(link.at);
      words.append(el("span", "provider-account", when ? `${link.label} · Connected ${when}` : link.label));
    }
    const actions = el("div", "settings-actions");
    if (connected) {
      const addFrom = el("button", "primary", `Add secret from ${info.title}`);
      addFrom.type = "button";
      addFrom.dataset.action = "add-from-source";
      addFrom.onclick = () => {
        sheet.close();
        onAddFrom(info.source);
      };
      const renderDisconnect = (confirming) => {
        actions.replaceChildren(addFrom);
        if (!confirming) {
          const disc = el("button", "quiet", "Disconnect");
          disc.type = "button";
          disc.dataset.action = "disconnect-source";
          disc.onclick = () => renderDisconnect(true);
          actions.append(disc);
          return;
        }
        const yes = el("button", "quiet", `Disconnect ${info.title}?`);
        yes.type = "button";
        yes.dataset.action = "confirm-disconnect-source";
        const cancel = el("button", "quiet", "Cancel");
        cancel.type = "button";
        cancel.onclick = () => renderDisconnect(false);
        yes.onclick = async () => {
          const visit = asks.now("settings");
          yes.disabled = true;
          cancel.disabled = true;
          said.hidden = true;
          try {
            const q = link.revision ? `?held=${encodeURIComponent(link.revision)}` : "";
            await api("DELETE", `/api/vault/links/${encodeURIComponent(info.source)}${q}`);
            sheet.close();
            await reopenSettings();
          } catch (e) {
            yes.disabled = false;
            cancel.disabled = false;
            if (e?.status === 409 && asks.current(visit)) {
              sheet.close();
              say(`source:${info.source}`, e.message || `${info.title} changed since you read it: look at it again`, visit);
              await reopenSettings();
              return;
            }
            said.textContent = e?.message || `Could not disconnect ${info.title}`;
            said.hidden = false;
          }
        };
        actions.append(yes, cancel);
      };
      renderDisconnect(false);
    }
    status.append(light(), words, actions);
    inner.append(status, said);

    if (connected && info.disconnect_note) {
      inner.append(el("p", "muted provider-detail", info.disconnect_note));
    }

    const setup = el("div", "provider-block");
    setup.append(el("h4", null, connected ? `Rotate ${info.title} token` : `Connect ${info.title}`));
    if (!connected && Array.isArray(info.setup_steps) && info.setup_steps.length) {
      const steps = el("ol", "vault-source-steps");
      for (const step of info.setup_steps) steps.append(el("li", null, step));
      setup.append(steps);
    }
    const safeUrl = safeHttps(info.setup_url);
    if (safeUrl) {
      const linkEl = el("a", "provider-manage", `Open ${info.title} setup`);
      linkEl.href = safeUrl;
      linkEl.target = "_blank";
      linkEl.rel = "noopener noreferrer";
      setup.append(linkEl);
    }
    const connectForm = el("form", "provider-key");
    const tokenInput = el("input");
    tokenInput.type = "password";
    tokenInput.autocomplete = "off";
    tokenInput.spellcheck = false;
    tokenInput.dataset.lpignore = "true";
    tokenInput.dataset.field = "token";
    tokenInput.placeholder = info.token_label || "Service account token";
    tokenInput.setAttribute("aria-label", info.token_label || `${info.title} token`);
    const submitBtn = el("button", connected ? "quiet" : "primary", connected ? "Save token" : `Connect ${info.title}`);
    submitBtn.type = "submit";
    connectForm.append(tokenInput, submitBtn);
    connectForm.onsubmit = async (e) => {
      e.preventDefault();
      said.hidden = true;
      const token = tokenInput.value.trim();
      if (!token) {
        said.textContent = `Paste your ${info.token_label || "token"} first.`;
        said.hidden = false;
        tokenInput.focus();
        return;
      }
      submitBtn.disabled = true;
      try {
        await api("PUT", `/api/vault/links/${encodeURIComponent(info.source)}`, { token });
        tokenInput.value = "";
        sheet.close();
        await reopenSettings();
      } catch (err) {
        submitBtn.disabled = false;
        said.textContent = err?.message || `Could not connect ${info.title}`;
        said.hidden = false;
      }
    };
    setup.append(connectForm);
    inner.append(setup);

    sheet.append(top, inner);
    closeOnOutsidePress(sheet);
    sheet.onclose = () => {
      tokenInput.value = "";
      said.hidden = true;
    };
    open.onclick = () => {
      sheet.showModal();
      sheet.focus();
    };
    card.append(tile(false), body, light(), foot, open, sheet);
    return card;
  }

  function disabledSourceCard(entry) {
    const card = el("article", "provider vault-source-card");
    card.dataset.vaultSourceDisabled = entry.source;
    const tile = (big) => {
      const t = el("span", `provider-tile${big ? " big" : ""}`);
      t.append(icon("lock"));
      return t;
    };
    const body = el("span", "provider-body");
    body.append(
      el("span", "provider-name", entry.source),
      el("span", "provider-sub", `${entry.label} · Unavailable on this deployment`),
    );
    const foot = el("span", "provider-foot", "Disabled");
    const open = el("button", "provider-open");
    open.type = "button";
    open.dataset.action = "open";
    open.setAttribute("aria-haspopup", "dialog");
    open.setAttribute("aria-label", `${entry.source}: Disabled`);

    const sheet = el("dialog", "provider-sheet secret-sheet");
    sheet.dataset.vaultSourceSheet = entry.source;
    sheet.setAttribute("aria-label", entry.source);
    sheet.tabIndex = -1;
    const top = el("div", "provider-sheet-head");
    const titled = el("div");
    titled.append(el("h3", null, entry.source), el("p", "provider-kind", "Retained connection (source disabled)"));
    const close = el("button", "icon-button provider-close");
    close.type = "button";
    close.setAttribute("aria-label", "Close");
    close.append(icon("x"));
    close.onclick = () => sheet.close();
    top.append(tile(true), titled, close);

    const inner = el("div", "provider-sheet-body");
    const said = el("p", "form-error secret-said");
    said.hidden = true;
    const status = el("div", "provider-status");
    const words = el("span", "provider-status-text");
    words.append(el("span", "provider-state-name", "Disabled"), el("span", "provider-account", entry.label));
    const actions = el("div", "settings-actions");
    const renderDisconnect = (confirming) => {
      actions.replaceChildren();
      if (!confirming) {
        const disc = el("button", "quiet", "Disconnect");
        disc.type = "button";
        disc.dataset.action = "disconnect-source";
        disc.onclick = () => renderDisconnect(true);
        actions.append(disc);
        return;
      }
      const yes = el("button", "quiet", `Disconnect ${entry.source}?`);
      yes.type = "button";
      yes.dataset.action = "confirm-disconnect-source";
      const cancel = el("button", "quiet", "Cancel");
      cancel.type = "button";
      cancel.onclick = () => renderDisconnect(false);
      yes.onclick = async () => {
        yes.disabled = true;
        cancel.disabled = true;
        said.hidden = true;
        try {
          const q = entry.revision ? `?held=${encodeURIComponent(entry.revision)}` : "";
          await api("DELETE", `/api/vault/links/${encodeURIComponent(entry.source)}${q}`);
          sheet.close();
          await reopenSettings();
        } catch (e) {
          yes.disabled = false;
          cancel.disabled = false;
          said.textContent = e?.message || `Could not disconnect ${entry.source}`;
          said.hidden = false;
        }
      };
      actions.append(yes, cancel);
    };
    renderDisconnect(false);
    status.append(words, actions);
    inner.append(status, said, el("p", "muted provider-detail", "This deployment no longer offers this source. Disconnect to remove the retained token from your Vault."));
    sheet.append(top, inner);
    closeOnOutsidePress(sheet);
    open.onclick = () => {
      sheet.showModal();
      sheet.focus();
    };
    card.append(tile(false), body, foot, open, sheet);
    return card;
  }

  // `kept`: the names already saved; a PUT sets a secret whole, so Add never
  // takes one of them (its own sheet changes it), nor one saved since
  // (`held: "none"`, which the Vault refuses for a name it keeps)
  function addSecretControl(agents, kept, connectedSources = []) {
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

    // Optional external source picker when at least one password manager is connected.
    let sourceSelect = null;
    let pickerBlock = null;
    let itemSelect = null;
    let fieldSelect = null;
    let pickerStatus = null;
    let loadedItems = [];
    let loadedFields = [];
    let pickerGen = 0;
    let lastAutoName = "";
    if (connectedSources.length) {
      sourceSelect = el("select");
      sourceSelect.dataset.field = "source";
      const localOpt = el("option", null, "Paste a value");
      localOpt.value = "";
      sourceSelect.append(localOpt);
      for (const entry of connectedSources) {
        const opt = el("option", null, `${entry.info.title} (${entry.link.label})`);
        opt.value = entry.info.source;
        sourceSelect.append(opt);
      }
      const sourceLabel = el("label", "secret-field-label");
      sourceLabel.append(el("span", null, "Source"), sourceSelect);

      pickerBlock = el("div", "vault-source-picker");
      pickerBlock.hidden = true;
      itemSelect = el("select");
      itemSelect.dataset.field = "item";
      const itemLabel = el("label", "secret-field-label");
      itemLabel.append(el("span", null, "Item"), itemSelect);
      fieldSelect = el("select");
      fieldSelect.dataset.field = "field";
      const fieldLabel = el("label", "secret-field-label");
      fieldLabel.append(el("span", null, "Field"), fieldSelect);
      pickerStatus = el("p", "muted provider-detail");
      pickerStatus.hidden = true;
      pickerBlock.append(itemLabel, fieldLabel, pickerStatus);
      form.append(sourceLabel);
    }

    const hostsInput = el("input");
    hostsInput.type = "text";
    hostsInput.autocomplete = "off";
    hostsInput.spellcheck = false;
    hostsInput.placeholder = "api.github.com (optional; blank to park)";
    hostsInput.dataset.field = "hosts";
    const hostsLabel = el("label", "secret-field-label");
    hostsLabel.append(el("span", null, "Allowed hosts"), hostsInput);

    async function loadItems(sourceId) {
      const gen = ++pickerGen;
      loadedItems = [];
      loadedFields = [];
      itemSelect.replaceChildren();
      fieldSelect.replaceChildren();
      pickerStatus.textContent = "Loading items…";
      pickerStatus.hidden = false;
      try {
        const res = await api("GET", `/api/vault/links/${encodeURIComponent(sourceId)}/items`);
        if (gen !== pickerGen) return;
        loadedItems = res?.items ?? [];
        const blank = el("option", null, loadedItems.length ? "Choose an item…" : "No items found");
        blank.value = "";
        itemSelect.append(blank);
        for (const it of loadedItems) {
          const opt = el("option", null, it.title || it.item);
          opt.value = it.item;
          itemSelect.append(opt);
        }
        pickerStatus.hidden = true;
      } catch (err) {
        if (gen !== pickerGen) return;
        pickerStatus.textContent = err?.message || "Could not load items";
        pickerStatus.hidden = false;
      }
    }

    async function loadFields(sourceId, itemId) {
      const gen = ++pickerGen;
      loadedFields = [];
      fieldSelect.replaceChildren();
      if (!itemId) {
        pickerStatus.hidden = true;
        return;
      }
      pickerStatus.textContent = "Loading fields…";
      pickerStatus.hidden = false;
      try {
        const res = await api("GET", `/api/vault/links/${encodeURIComponent(sourceId)}/items/${encodeURIComponent(itemId)}/fields`);
        if (gen !== pickerGen) return;
        loadedFields = res?.fields ?? [];
        const blank = el("option", null, loadedFields.length ? "Choose a field…" : "No bindable fields on this item");
        blank.value = "";
        fieldSelect.append(blank);
        for (const f of loadedFields) {
          const opt = el("option", null, f.label);
          opt.value = f.ref;
          fieldSelect.append(opt);
        }
        const hints = res?.hosts ?? [];
        if (hints.length && !hostsInput.value.trim()) {
          hostsInput.value = hints.join(", ");
        }
        pickerStatus.hidden = true;
      } catch (err) {
        if (gen !== pickerGen) return;
        pickerStatus.textContent = err?.message || "Could not load fields";
        pickerStatus.hidden = false;
      }
    }

    function applySourceChoice() {
      if (!sourceSelect) return;
      const src = sourceSelect.value;
      const external = Boolean(src);
      valueLabel.hidden = external;
      pickerBlock.hidden = !external;
      if (external) {
        valueInput.value = "";
        loadItems(src);
      } else {
        pickerGen++;
      }
    }

    if (sourceSelect) {
      sourceSelect.onchange = () => applySourceChoice();
      itemSelect.onchange = () => loadFields(sourceSelect.value, itemSelect.value);
      fieldSelect.onchange = () => {
        const chosenItem = loadedItems.find((it) => it.item === itemSelect.value);
        const chosenField = loadedFields.find((f) => f.ref === fieldSelect.value);
        if (!chosenField) return;
        const current = nameInput.value.trim();
        if (!current || current === lastAutoName) {
          const suggested = slugifySecretName(chosenItem?.title || chosenField.label);
          if (suggested) {
            nameInput.value = suggested;
            lastAutoName = suggested;
          }
        }
      };
    }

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

    form.append(nameLabel, ...(pickerBlock ? [pickerBlock] : []), valueLabel, hostsLabel, agentsBlock, said, footer);
    form.onsubmit = async (e) => {
      e.preventDefault();
      dismiss();
      const name = nameInput.value.trim().toLowerCase();
      const chosen = [...selected];
      const src = sourceSelect?.value || "";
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
      let payload;
      if (src) {
        const chosenItem = loadedItems.find((it) => it.item === itemSelect.value);
        const chosenField = loadedFields.find((f) => f.ref === fieldSelect.value);
        if (!chosenField) {
          said.textContent = "Choose an item and field first.";
          said.hidden = false;
          return;
        }
        const label = chosenItem?.title ? `${chosenItem.title} / ${chosenField.label}` : chosenField.label;
        payload = {
          from: { source: src, ref: chosenField.ref, label },
          hosts: parseHosts(hostsInput.value),
          agents: chosen,
          held: "none",
        };
      } else {
        const value = valueInput.value.trim();
        if (!value) {
          said.textContent = "Paste the secret value.";
          said.hidden = false;
          valueInput.focus();
          return;
        }
        payload = {
          value,
          hosts: parseHosts(hostsInput.value),
          agents: chosen,
          held: "none",
        };
      }
      if (!chosen.length) {
        said.textContent = "Choose at least one agent.";
        said.hidden = false;
        return;
      }
      const visit = asks.now("settings");
      save.disabled = true;
      try {
        await api("PUT", `/api/vault/${encodeURIComponent(name)}`, payload);
        valueInput.value = "";
        nameInput.value = "";
        hostsInput.value = "";
        lastAutoName = "";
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
      pickerGen++;
      dismiss();
    };
    button.onclick = () => {
      if (sourceSelect) {
        sourceSelect.value = "";
        applySourceChoice();
      }
      dialog.showModal();
      nameInput.focus();
      tell();
    };
    function openWithSource(sourceId) {
      if (sourceSelect) {
        sourceSelect.value = sourceId;
        applySourceChoice();
      }
      dialog.showModal();
      (itemSelect || nameInput).focus();
      tell();
    }
    return { button, dialog, openWithSource };
  }

  // The computer's agents read again while Settings are shown (settings.js
  // `agentsChanged`): one made again under its name holds another identity,
  // so the section is drawn again in place, from the Vault as it was read,
  // and no switch or count shows the old agent's access as the new one's
  // (FIN-678). A sheet open in it opens again (`openSheet`).
  function secretsChanged() {
    const d = drawn;
    if (!d?.section.isConnected || !isOpen() || livesOf() === d.lives) return;
    d.section.replaceWith(secretsSection(d.vault, d.vaultSources));
  }

  return { secretsSection, secretsChanged };
}
