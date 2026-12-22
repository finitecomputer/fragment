// Settings → Secrets: manage the person's Vault secrets in the browser
// (`GET /api/vault`, `PUT /api/vault/{name}`, `DELETE /api/vault/{name}`),
// and, for an org's admin, its keys under Settings → Org (`orgKeys`: the
// same cards, at `/api/vault/org/{name}`, each for the org's people they
// choose; FIN-1299). A person an org's key names sees it under Secrets,
// from their org, with nothing to change. Never reads or displays a secret
// value; a masked input is cleared once saved, and when its sheet closes.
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

export function createSecrets({ api, el, section, named, computerAgents, asks, isOpen, reopenSettings, me = () => null, embedded = EMBEDDED }) {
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
  // an org's key is told apart from a secret of theirs by the same name
  const ORG = "org/";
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
      const shown = t.name.startsWith(ORG) ? t.name.slice(ORG.length) : t.name;
      const text = t.name === ADD ? `Add secret: ${t.text}` : t.name === ORG ? `Add key: ${t.text}` : t.text.startsWith(shown) ? t.text : `${shown}: ${t.text}`;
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
  // identities it drew their computers' agents as (`livesOf`)
  let drawn = null;
  const livesOf = () => computerAgents().map((a) => `${a.fragment} ${a.identity}`).join(" ");

  // `orgVault` (`GET /api/vault/org`): the org's keys that name them, shown
  // as their org's, with nothing to change
  function secretsSection(vault, orgVault) {
    const s = section("Secrets");
    s.id = "settings-secrets";
    drawn = { section: s, vault, orgVault, lives: livesOf() };
    lines = el("div", "secret-lines");
    if (!vault) {
      s.append(el("p", "muted", "Your secrets could not be read."), lines);
      tell();
      return s;
    }
    s.append(el("p", "muted", "Secrets your agents can send to specific hosts without ever seeing the values."));
    const list = vault.secrets ?? [];
    const from = orgVault?.org ? (orgVault.secrets ?? []).filter((sec) => (sec.people ?? []).includes(me()?.id)) : [];
    s.append(lines);
    const agents = computerAgents();
    // In another site's page, which could lay controls of its own over
    // these and steer a press, a secret is added, and what may use it and
    // where it goes are changed, in this home's own tab alone (embedded.js):
    // here the list reads, with a link there.
    if (embedded) s.append(ownTab());
    if (list.length || from.length) {
      const grid = el("div", "provider-grid");
      grid.append(...list.map((sec) => secretCard(sec, agents, embedded)), ...from.map((sec) => secretCard(sec, agents, true, { name: orgVault.org })));
      s.append(grid);
    } else {
      s.append(el("p", "muted", embedded ? "No secrets saved yet." : "No secrets saved yet. Add one here, or let an agent ask when it needs one."));
    }
    if (embedded) {
      tell();
      return s;
    }
    const add = addSecretControl(agents, new Set(list.map((sec) => sec.name)));
    s.append(add.button, add.dialog);
    tell();
    return s;
  }

  // Settings → Org's Keys, for its admin (`orgVault.admin`): every key of
  // the org's, each for the people of it its admin chooses (`org.members`,
  // `GET /api/org`'s, those who said yes), changed as a secret of theirs is
  function orgKeys(orgVault, org) {
    if (!orgVault?.admin || !orgVault.org) return null;
    // its keys and its people read apart: drawn only when both are the
    // same org's, so a key is never written for one org's people into
    // another's Vault (each write names `orgVault.id`, which the Vault
    // listed is)
    if (!orgVault.id || org?.id !== orgVault.id) return null;
    const box = el("div", "org-keys");
    box.id = "settings-org-keys";
    box.append(el("h3", null, "Keys"), el("p", "muted", "Keys and tokens your org's people's agents send to specific hosts, without ever seeing the values. Choose who may use each."));
    const whose = { name: orgVault.org, id: orgVault.id, members: (org?.members ?? []).filter((m) => m.person) };
    const list = orgVault.secrets ?? [];
    if (embedded) box.append(ownTab());
    if (list.length) {
      const grid = el("div", "provider-grid");
      grid.append(...list.map((sec) => secretCard(sec, [], embedded, whose)));
      box.append(grid);
    } else {
      box.append(el("p", "muted", "No keys yet."));
    }
    if (!embedded) {
      const add = addSecretControl([], new Set(list.map((sec) => sec.name)), whose);
      box.append(add.button, add.dialog);
    }
    return box;
  }

  function ownTab() {
    const said = el("p", "muted secret-own-tab", "Adding a secret, and changing what may use one, works in this home's own tab. ");
    const tab = el("a", "", "Open it in a tab");
    Object.assign(tab, { href: `${globalThis.location?.origin ?? ""}/settings`, target: "_blank", rel: "noopener" });
    said.append(tab);
    return said;
  }

  // A secret's card; in a frame (`readOnly`) what it says alone, with no
  // sheet to open and nothing to press. `org`: one of an org's keys (its
  // name), for the people of it its admin chooses (`org.members`), or, with
  // none, as a person it names sees it: their org's
  function secretCard(sec, agents, readOnly = false, org = null) {
    const card = el("article", "provider secret-card");
    card.dataset.secret = sec.name;
    if (org) card.dataset.org = org.name;
    const key = org ? `${ORG}${sec.name}` : sec.name;
    // whom a write sets it for, as it is now: its agents and apps, or those
    // of its people still in the org (one who left is let go as it is set)
    const inOrg = new Set((org?.members ?? []).map((m) => m.person));
    const whom = (now) => (org ? { people: (now.people ?? []).filter((p) => inOrg.has(p)) } : { agents: now.agents, ...(now.apps?.length ? { apps: now.apps } : {}) });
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
    // its people still in the org: one who left counts for no one
    const people = org ? whom(sec).people.length : 0;
    const whoText = !org ? whoParts.join(" · ") : org.members ? `${people} ${people === 1 ? "person" : "people"}` : `From ${org.name}`;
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
    titled.append(el("h3", null, sec.name), el("p", "provider-kind", `${org ? `${org.name}'s key` : "Vault secret"} · ${place}`));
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
    // a card with nothing to press opens no sheet: it never takes the place
    // of the one that does (an org's key its admin is named on, beside it)
    const entry = readOnly ? { name: key, sheet, said, showing: [] } : sheetFor(key, sheet, said);
    const dismiss = () => read(entry);
    // drawn again after a stale write, or after an edit made in it: open
    const reopen = openSheet?.secret === key && asks.current(openSheet.visit) && isOpen();
    // an org's key names the org its page was drawn for (`org.id`), so a
    // write from a page left open never lands in another org's Vault
    const at = (...query) => {
      const q = [...(org?.id ? [`org=${encodeURIComponent(org.id)}`] : []), ...query];
      return `/api/vault/${org ? "org/" : ""}${encodeURIComponent(sec.name)}${q.length ? `?${q.join("&")}` : ""}`;
    };
    const path = at();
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
      if (e?.status !== 409) return say(key, text, visit);
      // stale: drawn again from what the Vault holds, which says why, in
      // the visit its write began in alone
      if (!asks.current(visit)) return;
      say(key, text, visit);
      openSheet = { secret: key, visit };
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
          await written((now) => api("DELETE", now.revision ? at(`held=${encodeURIComponent(now.revision)}`) : path));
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
    if (org?.members) inner.append(peopleBlock());
    else if (listedAgents.length) {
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
          openSheet = { secret: key, visit };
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
      openSheet = { secret: key, visit };
      try {
        await written((now) => api("PUT", path, { hosts, place: now.place, ...whom(now), held: now.revision }));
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
      openSheet = { secret: key, visit };
      try {
        await written((now) => api("PUT", path, { value: val, hosts: now.hosts, place: now.place, ...whom(now), held: now.revision }));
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

    // Which of the org's people may use it: each that said yes, and any it
    // names who has left since (none may use it: named again only by
    // choosing them again once they are back)
    function peopleBlock() {
      const who = el("div", "provider-block provider-agents");
      who.append(el("h4", null, "Who may use it"));
      const rows = [...org.members.map((m) => [m.person, m.email]), ...(sec.people ?? []).filter((p) => !inOrg.has(p)).map((p) => [p, null])];
      if (!rows.length) who.append(el("p", "muted provider-detail", "No one in your org has said yes yet."));
      for (const [person, email] of rows) {
        const allowed = (sec.people ?? []).includes(person);
        const row = el("div", "provider-agent");
        row.append(el("span", "settings-agent-name", email ?? `${person.slice(0, 12)}…`));
        const flip = el("button", "provider-switch");
        flip.type = "button";
        flip.dataset.person = person;
        flip.setAttribute("aria-pressed", String(allowed));
        flip.setAttribute("aria-label", `${email ?? person} may use ${sec.name}`);
        flip.onclick = async () => {
          dismiss();
          const visit = asks.now("settings");
          flip.disabled = true;
          openSheet = { secret: key, visit };
          try {
            await written((now) => {
              const people = whom(now).people.filter((p) => p !== person);
              return api("PUT", path, { hosts: now.hosts, place: now.place, people: allowed ? people : [...people, person], held: now.revision });
            });
            await reopenSettings();
          } catch (e) {
            flip.disabled = false;
            await failed(e, "That was not changed", visit);
          }
        };
        row.append(flip);
        if (!email) row.append(el("span", "use", "Left your org: no access"));
        who.append(row);
      }
      return who;
    }

    sheet.append(top, inner);
    closeOnOutsidePress(sheet);
    sheet.onclose = () => {
      valueInput.value = "";
      dismiss();
      if (openSheet?.secret === key) openSheet = null;
    };
    open.onclick = () => {
      openSheet = { secret: key, visit: asks.now("settings") };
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
  // (`held: "none"`, which the Vault refuses for a name it keeps). `org`:
  // an org's key, for the people of it chosen (`secretCard`'s)
  function addSecretControl(agents, kept, org = null) {
    const noun = org ? "key" : "secret";
    const button = el("button", "quiet agent-add-open");
    button.type = "button";
    button.dataset.action = org ? "add-org-key" : "add-secret";
    button.append(icon("plus"), el("span", null, `Add ${noun}`));

    const dialog = el("dialog", "provider-sheet secret-sheet");
    dialog.dataset.addSecret = org ? "org" : "1";
    dialog.setAttribute("aria-label", `Add ${noun}`);
    dialog.tabIndex = -1;

    const top = el("div", "provider-sheet-head");
    const tile = el("span", "provider-tile big");
    tile.append(icon("lock"));
    const titled = el("div");
    titled.append(el("h3", null, `Add ${noun}`), el("p", "provider-kind", org ? `Stored sealed in ${org.name}'s Vault — no one's agents see the value.` : "Stored sealed in your Vault — your agents never see the value."));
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

    // Agent switches (default: first agent on when available); for an org's
    // key, its people's (none on: it may be for no one yet)
    const selected = new Set(agents.length ? [agents[0].fragment] : []);
    const agentsBlock = el("div", "provider-block provider-agents");
    agentsBlock.append(el("h4", null, org ? "Who may use it" : "Which agents may use it"));
    if (org) {
      for (const m of org.members) {
        const row = el("div", "provider-agent");
        row.append(el("span", "settings-agent-name", m.email));
        const flip = el("button", "provider-switch");
        flip.type = "button";
        flip.dataset.person = m.person;
        flip.setAttribute("aria-pressed", "false");
        flip.setAttribute("aria-label", `Allow ${m.email}`);
        flip.onclick = () => {
          if (selected.has(m.person)) selected.delete(m.person);
          else selected.add(m.person);
          flip.setAttribute("aria-pressed", String(selected.has(m.person)));
        };
        row.append(flip);
        agentsBlock.append(row);
      }
    } else if (agents.length) {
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
    const entry = sheetFor(org ? ORG : ADD, dialog, said);
    const dismiss = () => read(entry);
    const footer = el("div", "settings-actions secret-form-actions");
    const save = el("button", "primary", `Save ${noun}`);
    save.type = "submit";
    save.disabled = !org && !agents.length;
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
        said.textContent = `Enter a name for the ${noun}.`;
        said.hidden = false;
        nameInput.focus();
        return;
      }
      if (kept.has(name)) {
        said.textContent = `${org ? `${org.name} already keeps` : "You already keep"} ${name}: open it to change it.`;
        said.hidden = false;
        nameInput.focus();
        return;
      }
      if (!value) {
        said.textContent = `Paste the ${noun}'s value.`;
        said.hidden = false;
        valueInput.focus();
        return;
      }
      if (!org && !chosen.length) {
        said.textContent = "Choose at least one agent.";
        said.hidden = false;
        return;
      }
      const visit = asks.now("settings");
      save.disabled = true;
      try {
        await api("PUT", `/api/vault/${org ? `org/${encodeURIComponent(name)}?org=${encodeURIComponent(org.id ?? "")}` : encodeURIComponent(name)}`, {
          value,
          hosts: parseHosts(hostsInput.value),
          ...(org ? { people: chosen } : { agents: chosen }),
          held: "none",
        });
        valueInput.value = "";
        nameInput.value = "";
        hostsInput.value = "";
        dialog.close();
        await reopenSettings();
      } catch (err) {
        save.disabled = false;
        say(org ? ORG : ADD, err.message || `Could not save ${noun}`, visit);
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

  // The computer's agents read again while Settings are shown (settings.js
  // `agentsChanged`): one made again under its name holds another identity,
  // so the section is drawn again in place, from the Vault as it was read,
  // and no switch or count shows the old agent's access as the new one's
  // (FIN-678). A sheet open in it opens again (`openSheet`).
  function secretsChanged() {
    const d = drawn;
    if (!d?.section.isConnected || !isOpen() || livesOf() === d.lives) return;
    d.section.replaceWith(secretsSection(d.vault, d.orgVault));
  }

  return { secretsSection, secretsChanged, orgKeys };
}
