import { KIND } from "./frame-messages.js";
import { icon } from "./icons.js";
import { providerMark } from "./provider-marks.js";
import { closeOnOutsidePress } from "./dialog.js";

// A provider's name for people: the platform's (`ProviderView.name`), or
// its id where an older release answered without one (a deploy going out,
// rolled back): the wire adds fields, so a reader takes each as optional.
export const providerLabel = (p) => p.name || p.provider;

// Provider/account UI keeps failed removals for the current settings visit.
export function createConnections({ signal, api, el, section, named, seg, computer, getAgents, computerIs, asks, isOpen, reopenSettings }) {
  // ---- connections (decisions 22, 37 and 44): every provider the platform
  // offers, one row each: what it is, its state, which of the person's agents
  // may use it (all by default; a list narrows one agent), and this month's
  // calls by each agent, with an operator key's cost. Their agents use them
  // through the computer's swap, each with a placeholder of its own.
  const PROVIDER_STATE = {
    connected: "Connected",
    needs_reauthorization: "Needs reauthorization",
    not_connected: "Not connected",
    offered: "Offered",
    set: "Key set",
    not_set: "No key yet",
  };
  // a connection's scope for people: the name its provider's row gives it
  // (`scopeNames`). The shell knows no scope of its own: one a row leaves
  // unnamed is no chip (a sign-in's is never named), and a missing one,
  // which is never a sign-in's, shows by its last path segment
  // what a connection's account lets its agents do, picked as the person
  // connects it (`access`): its name for people, on a button and as said
  const ACCESS = { read: "read only", write: "read and write" };
  const ACCESS_NAME = { read: "Read only", write: "Read and write" };
  const scopeName = (p, scope) => p.scopeNames?.[scope] ?? scope.split("/").pop();
  // micro-dollars, to a hundredth of a cent under a dollar (a call is often less than a cent)
  const money = (micros) => (micros / 1_000_000).toLocaleString(undefined, { style: "currency", currency: "USD", minimumFractionDigits: 2, maximumFractionDigits: micros < 1_000_000 ? 4 : 2 });
  // Connect: a window opened by the press itself, before any await, and only
  // then sent to the provider's page (#442): one opened once the authorize
  // call answers is a popup Safari blocks, as Chrome does once the press is
  // 5 s old. One attempt at a time: each start replaces the browser's one
  // binding cookie. The section reads again when the person comes back to it
  // (`focus`), never by watching `w.closed`: the shell's COOP has that read
  // true once the window is at the provider, still open. `body`, where the
  // person connects several accounts: `{add: true}` for another, `{account}`
  // for one of theirs again.
  function connectButton(p, label, said, body = {}) {
    const go = el("button", "quiet", label);
    go.type = "button";
    go.onclick = async () => {
      // In another site's page (the home embedded: docs/api.md, Embedded), a
      // window opened here is the home's own, top-level: it holds neither the
      // frame's session nor its sign-in's binding (both kept for the
      // embedder alone), so the connection could not finish there.
      if (window.top !== window) {
        said.textContent = "Connecting an account works in this home's own tab. ";
        const tab = el("a", "", "Open it in a tab");
        Object.assign(tab, { href: `${location.origin}/settings`, target: "_blank", rel: "noopener" });
        said.append(tab);
        return;
      }
      const w = window.open("", "_blank", "popup,width=520,height=720");
      if (!w) {
        said.textContent = "Your browser blocked the window. Allow pop-ups for this site, then try again.";
        return;
      }
      go.disabled = true;
      said.textContent = "";
      try {
        const { url } = await api("POST", `/api/connections/${encodeURIComponent(p.provider)}/authorize`, body);
        w.location = url;
        addEventListener("focus", () => reopenSettings().catch(() => {}), { once: true });
      } catch (e) {
        w.close();
        said.textContent = e.message;
      } finally {
        go.disabled = false;
      }
    };
    return go;
  }
  // The accesses a connection offers (`accesses`): read only and read and
  // write, read and write alone (where its provider has no read-only scope),
  // or read only alone (where the platform only reads).
  const offered = (p) => p.accesses ?? ["read", "write"];
  const offers = (p, access) => offered(p).includes(access);
  // an account's access to connect it again with: its own (if still offered),
  // else the one its row offers, else read only (the lesser)
  const accessFor = (p, access) => (access && offers(p, access) ? access : offered(p).length === 1 ? offered(p)[0] : "read");
  // A connect for each access the person may pick, read only and read and
  // write (the platform never picks for them): `verb` and the access in
  // words, each its own press (its window opened by that press); of a row
  // that offers one, one press, `verb` alone. `body` as `connectButton`'s;
  // each button's `data-access` is its access.
  function accessButtons(p, verb, said, body = {}, action = "connect") {
    const accesses = offered(p);
    return accesses.map((access) => {
      const go = connectButton(p, accesses.length > 1 ? `${verb} ${ACCESS[access]}` : verb, said, { ...body, access });
      go.dataset.action = action;
      go.dataset.access = access;
      return go;
    });
  }
  // What a connected account lets its agents do, said beside its state.
  const accessSaid = (access) => {
    const said = el("span", "provider-access", ACCESS_NAME[access]);
    said.dataset.access = access;
    return said;
  };
  // A read-only account's Allow changes: a reconnect asking for read and
  // write (of several, that account). Going back to read only is a
  // disconnect and a connect: a provider may keep what it granted before.
  function allowChanges(p, said, body = {}) {
    const go = connectButton(p, "Allow changes", said, { ...body, access: "write" });
    go.dataset.action = "allow-changes";
    return go;
  }
  const readOnlyHow = () => el("span", "muted provider-detail provider-access-how", "To make it read only again, disconnect it, then connect it read only.");
  // The own keys whose last Disconnect or Remove did not go through, each
  // with the visit of settings it was pressed in: said in their row by
  // whichever load of settings renders in that visit, while the row still
  // has the key, until the next press; in another visit, never (#439).
  const unremoved = new Map();
  // Disconnect: the account goes from Pipes, so no agent's call gets its token
  // again, and its grant is revoked at the provider where the platform can;
  // when it could not, settings says where the person removes it themselves.
  // Of several accounts, the one `account` is.
  function disconnectButton(p, said, account = null) {
    const off = el("button", "quiet", "Disconnect");
    off.type = "button";
    off.dataset.action = "disconnect";
    const which = account ? `?account=${encodeURIComponent(account.id)}` : "";
    off.onclick = async () => {
      off.disabled = true;
      said.textContent = "";
      let revoked;
      try {
        ({ revoked } = await api("DELETE", `/api/connections/${encodeURIComponent(p.provider)}${which}`));
      } catch (e) {
        said.textContent = e.message;
        off.disabled = false;
        return;
      }
      const name = providerLabel(p);
      await reopenSettings(revoked ? null : [`${name} is disconnected`, `Your agents can no longer use it. ${name} may still list this platform's access to your account: remove it in your ${name} account's security settings.`]).catch(() => {});
    };
    return off;
  }
  // What the person left unticked when they connected an account, in words.
  const notAllowed = (p, missing) => el("span", "provider-detail provider-missing", `Not allowed: ${[...new Set(missing.map((s) => scopeName(p, s)))].join(", ")}`);
  // An account of several, for people: its label, or the provider's name.
  const accountLabel = (p, a) => a.account ?? `A ${providerLabel(p)} account`;
  const accountDisplay = (p, a) => (a.nickname ? `${a.nickname} · ${accountLabel(p, a)}` : accountLabel(p, a));
  // A connection that takes several accounts: each of the person's, oldest
  // first, with its optional nickname, default badge, label and state, what
  // it was not allowed with a Reconnect to add (that account), and its own
  // Rename, Make default and Disconnect. One whose disconnect did not finish
  // (Pipes holds it still) says so, with Disconnect again, and nothing else.
  function accountsList(p, theirs) {
    const list = el("div", "provider-accounts");
    for (const a of p.accounts) {
      const item = el("div", "provider-account-row");
      item.dataset.accountId = a.id;
      item.dataset.state = a.disconnecting ? "disconnecting" : a.state;
      const head = el("div", "provider-head");
      const who = el("div", "provider-identity");
      const stateName = a.disconnecting ? "Disconnecting didn't finish" : PROVIDER_STATE[a.state] ?? a.state;
      if (!a.disconnecting && a.nickname) {
        const nick = el("span", "provider-account-nickname", a.nickname);
        nick.dataset.nickname = a.nickname;
        who.append(nick);
      }
      who.append(el("span", "provider-account", accountLabel(p, a)));
      const meta = el("span", "provider-account-meta");
      meta.append(el("span", `provider-state ${a.disconnecting ? "disconnecting" : a.state}`, stateName));
      if (!a.disconnecting && a.default && theirs.length >= 2) {
        const def = el("span", "provider-account-default", "Default");
        def.dataset.default = "true";
        meta.append(def);
      }
      who.append(meta);
      if (!a.disconnecting && a.access) who.append(accessSaid(a.access));
      const actions = el("div", "settings-actions");
      const said = el("span", "muted provider-detail provider-said");
      const details = [];
      if (a.disconnecting) {
        const again = disconnectButton(p, said, a);
        again.textContent = "Disconnect again";
        actions.append(again);
        head.append(who, actions);
        item.append(head, said);
        list.append(item);
        continue;
      }
      // connected again as it was (if still offered), or as the person picks
      if (a.state !== "connected") actions.append(...(a.access && offers(p, a.access) ? [connectButton(p, "Connect again", said, { account: a.id, access: a.access })] : accessButtons(p, "Connect again", said, { account: a.id })));
      if (a.state === "connected" && a.missing?.length) {
        const again = connectButton(p, "Reconnect to add", said, { account: a.id, access: accessFor(p, a.access) });
        again.dataset.action = "reconnect";
        actions.append(again);
        details.push(notAllowed(p, a.missing));
      }
      if (a.state === "connected" && a.access === "read" && offers(p, "write")) actions.append(allowChanges(p, said, { account: a.id }));
      if (a.state === "connected" && a.access === "write" && offers(p, "read")) details.push(readOnlyHow());
      if (a.state === "connected" && theirs.length >= 2 && !a.default) {
        const setDef = el("button", "quiet", "Make default");
        setDef.type = "button";
        setDef.dataset.action = "set-default";
        setDef.onclick = async () => {
          const visit = asks.now("settings");
          setDef.disabled = true;
          said.textContent = "";
          openSheet = { provider: p.provider, visit };
          try {
            await api("PUT", `/api/connections/${encodeURIComponent(p.provider)}/accounts/${encodeURIComponent(a.id)}`, { default: true });
            await reopenSettings();
          } catch (e) {
            said.textContent = e.message;
            setDef.disabled = false;
          }
        };
        actions.append(setDef);
      }
      // Inline nickname editor (optional, max 40 chars)
      const nickForm = el("form", "provider-nickname-form");
      nickForm.hidden = true;
      const nickInput = el("input");
      nickInput.type = "text";
      nickInput.maxLength = 40;
      nickInput.placeholder = "Nickname (e.g. Work, Personal)";
      nickInput.setAttribute("aria-label", `Nickname for ${accountLabel(p, a)}`);
      nickInput.value = a.nickname ?? "";
      const nickSave = el("button", "quiet", "Save");
      nickSave.type = "submit";
      const nickCancel = el("button", "quiet", "Cancel");
      nickCancel.type = "button";
      nickCancel.dataset.action = "cancel-nickname";
      nickForm.append(nickInput, nickSave, nickCancel);
      if (a.nickname) {
        const nickClear = el("button", "quiet", "Clear");
        nickClear.type = "button";
        nickClear.dataset.action = "clear-nickname";
        nickClear.onclick = async () => {
          const visit = asks.now("settings");
          nickClear.disabled = true;
          nickSave.disabled = true;
          nickCancel.disabled = true;
          said.textContent = "";
          openSheet = { provider: p.provider, visit };
          try {
            await api("PUT", `/api/connections/${encodeURIComponent(p.provider)}/accounts/${encodeURIComponent(a.id)}`, { nickname: null });
            await reopenSettings();
          } catch (e) {
            said.textContent = e.message;
            nickClear.disabled = false;
            nickSave.disabled = false;
            nickCancel.disabled = false;
          }
        };
        nickForm.append(nickClear);
      }
      nickForm.onsubmit = async (e) => {
        e.preventDefault();
        const visit = asks.now("settings");
        nickSave.disabled = true;
        nickCancel.disabled = true;
        said.textContent = "";
        openSheet = { provider: p.provider, visit };
        const value = nickInput.value.trim();
        try {
          await api("PUT", `/api/connections/${encodeURIComponent(p.provider)}/accounts/${encodeURIComponent(a.id)}`, { nickname: value || null });
          await reopenSettings();
        } catch (err) {
          said.textContent = err.message;
          nickSave.disabled = false;
          nickCancel.disabled = false;
        }
      };
      const rename = el("button", "quiet", a.nickname ? "Rename" : "Add nickname");
      rename.type = "button";
      rename.dataset.action = "nickname";
      const closeNick = () => {
        nickForm.hidden = true;
        nickInput.value = a.nickname ?? "";
        said.textContent = "";
      };
      nickCancel.onclick = () => {
        closeNick();
        rename.focus();
      };
      nickInput.addEventListener("keydown", (e) => {
        if (e.key === "Escape") {
          e.preventDefault();
          e.stopPropagation();
          closeNick();
          rename.focus();
        }
      });
      rename.onclick = () => {
        nickForm.hidden = !nickForm.hidden;
        if (!nickForm.hidden) {
          nickInput.focus();
          nickInput.select();
        }
      };
      actions.append(rename, disconnectButton(p, said, a));
      head.append(who, actions);
      item.append(head, nickForm, ...details, said);
      list.append(item);
    }
    return list;
  }
  // Short, always-distinct labels for accounts in chips and dropdown options:
  // nickname alone when unique, adding the email when labels collide (including
  // a nickname colliding with another account's email), then adding connection
  // status and appending the account id if rendered labels still collide.
  function shortLabels(p, theirs) {
    const countOf = (list) => {
      const m = new Map();
      for (const s of list) m.set(s.toLowerCase(), (m.get(s.toLowerCase()) ?? 0) + 1);
      return m;
    };
    const base = theirs.map((c) => c.nickname?.trim() || accountLabel(p, c));
    const baseCounts = countOf(base);
    const withEmail = theirs.map((c, i) => (baseCounts.get(base[i].toLowerCase()) > 1 ? accountDisplay(p, c) : base[i]));
    const emailCounts = countOf(withEmail);
    const plain = new Map(theirs.map((c, i) => [c.id, emailCounts.get(withEmail[i].toLowerCase()) > 1 ? `${withEmail[i]} (${c.id})` : withEmail[i]]));
    const withStatus = theirs.map((c) => (c.state === "connected" ? plain.get(c.id) : `${plain.get(c.id)} (needs reconnecting)`));
    const statusCounts = countOf(withStatus);
    const full = new Map(theirs.map((c, i) => [c.id, statusCounts.get(withStatus[i].toLowerCase()) > 1 ? `${withStatus[i]} (${c.id})` : withStatus[i]]));
    return { plain, full };
  }
  // Effective accounts an agent may use at `p`, mirroring the server's
  // `Grants::allowed_accounts`: an explicit `accountSets` list is filtered
  // to live accounts; a legacy single `accounts` pick stays `[pick]` while
  // held and falls back to the single owner-default connected account once
  // disconnected (never widening); neither means every account.
  function effectiveAllowed(p, a, theirs) {
    const explicitSet = a.accountSets?.[p.provider];
    if (Array.isArray(explicitSet)) {
      const allowed = theirs.filter((c) => explicitSet.includes(c.id));
      return { allowed, ids: allowed.map((c) => c.id) };
    }
    const legacyPick = a.accounts?.[p.provider];
    if (legacyPick) {
      const held = theirs.find((c) => c.id === legacyPick);
      if (held) return { allowed: [held], ids: [held.id] };
      const fallback = theirs.find((c) => c.default && c.state === "connected") ?? theirs.find((c) => c.state === "connected") ?? null;
      return { allowed: fallback ? [fallback] : [], ids: fallback ? [fallback.id] : [] };
    }
    return { allowed: theirs, ids: theirs.map((c) => c.id) };
  }
  // Shared per-(agent, provider) save lock: `pendingAccountSaves` tracks the
  // Settings visit of an in-flight account/default PUT so redraws during the
  // same visit keep chips and picker disabled, while opening Settings anew
  // (a new visit) or retrying after failure (`finally` clears before reload)
  // never leaves controls stuck disabled.
  const pendingAccountSaves = new Map();
  let agentLocks = new WeakMap();
  function lockFor(a, provider) {
    const key = `${a.fragment}\0${provider}`;
    let byProvider = agentLocks.get(a);
    if (!byProvider) {
      byProvider = new Map();
      agentLocks.set(a, byProvider);
    }
    let lock = byProvider.get(provider);
    if (!lock) {
      const pendingNow = () => {
        const v = pendingAccountSaves.get(key);
        return v !== undefined && asks.current(v);
      };
      lock = {
        busy: false,
        controls: [],
        add(node, accountControl = false) {
          this.controls.push(node);
          if (accountControl && pendingNow()) node.disabled = true;
        },
        take(visit) {
          if (this.busy || (visit !== undefined && pendingNow())) return false;
          this.busy = true;
          if (visit !== undefined) pendingAccountSaves.set(key, visit);
          for (const node of this.controls) node.disabled = true;
          return true;
        },
        release(visit) {
          if (visit !== undefined && pendingAccountSaves.get(key) === visit) pendingAccountSaves.delete(key);
        },
      };
      byProvider.set(provider, lock);
    }
    return lock;
  }
  // Which of the agent's allowed accounts it uses by default: Default (the
  // owner's chosen default among allowed accounts, else oldest connected)
  // first, then each allowed account, its state said where it is not
  // connected, and any saved pick that is no longer held so it can be cleared.
  function accountPick(p, a, theirs) {
    const pick = el("select", "provider-account-pick");
    pick.dataset.agent = a.fragment;
    named(pick, a.fragment, (t) => `${t}'s default ${providerLabel(p)} account`, "aria-label");
    const option = (value, text) => {
      const o = el("option", "", text);
      o.value = value;
      pick.append(o);
    };
    const { plain: plainLabels, full: fullLabels } = shortLabels(p, theirs);
    const { allowed: choices, ids } = effectiveAllowed(p, a, theirs);
    const first = choices.find((c) => c.default && c.state === "connected") ?? choices.find((c) => c.state === "connected");
    option("", first ? `Default (${plainLabels.get(first.id)})` : "Default");
    for (const c of choices) option(c.id, fullLabels.get(c.id));
    const mine = a.accounts?.[p.provider];
    if (mine && !choices.some((c) => c.id === mine)) option(mine, "An account no longer connected (the default is used)");
    pick.value = mine ?? "";
    const lock = lockFor(a, p.provider);
    lock.add(pick, true);
    pick.onchange = async () => {
      const visit = asks.now("settings");
      if (!lock.take(visit)) return;
      openSheet = { provider: p.provider, visit };
      // Preserve the agent's allowlist policy when changing only its default:
      // - If an explicit `accountSets` exists, only clear back to unrestricted
      //   when `Default` is chosen, there are 2+ live accounts, every live
      //   account is allowed, and no disconnected id was dropped from the set.
      // - If no explicit set exists, clearing a legacy pin with 2+ accounts
      //   keeps the single-account restriction; with 1 account it restores
      //   unrestricted access.
      const account = pick.value || null;
      const existingSet = a.accountSets?.[p.provider];
      let clearAll = false;
      if (account === null) {
        if (Array.isArray(existingSet)) {
          const hasStale = existingSet.some((id) => !theirs.some((c) => c.id === id));
          clearAll = !hasStale && theirs.length >= 2 && theirs.every((c) => ids.includes(c.id));
        } else {
          clearAll = !mine || theirs.length <= 1;
        }
      }
      const payload = clearAll ? { account: null, accounts: null } : { account, accounts: ids };
      let refused = null;
      try {
        computerIs(await api("PUT", `/api/computers/${seg(computer().computer)}/agents/${seg(a.fragment)}/accounts/${encodeURIComponent(p.provider)}`, payload));
      } catch (e) {
        refused = e;
      } finally {
        lock.release(visit);
      }
      const failed = refused && asks.current(visit);
      if (failed) openSheet = null;
      await reopenSettings(failed ? ["That was not changed", refused.message] : null);
    };
    return pick;
  }
  // Per-account access toggles for an agent when two or more accounts are
  // connected: lets the owner allow one, several, or all accounts for that
  // agent while keeping un-narrowed agents automatically open to new ones.
  function agentAccountsToggle(p, a, theirs) {
    const wrap = el("div", "provider-agent-accounts");
    wrap.dataset.agent = a.fragment;
    wrap.setAttribute("role", "group");
    named(wrap, a.fragment, (t) => `${t}'s ${providerLabel(p)} accounts`, "aria-label");
    const { full: labels } = shortLabels(p, theirs);
    const { ids } = effectiveAllowed(p, a, theirs);
    const current = new Set(ids);
    const legacyPick = a.accounts?.[p.provider];
    const lock = lockFor(a, p.provider);
    for (const c of theirs) {
      const on = current.has(c.id);
      const chip = el("button", "provider-account-chip", labels.get(c.id));
      chip.type = "button";
      chip.dataset.agent = a.fragment;
      chip.dataset.accountId = c.id;
      chip.setAttribute("aria-pressed", String(on));
      const lastOn = on && current.size === 1;
      if (lastOn) {
        chip.disabled = true;
        chip.title = "Use the switch above to turn off access";
      } else {
        chip.title = accountDisplay(p, c);
      }
      lock.add(chip, true);
      chip.onclick = async () => {
        if (chip.disabled) return;
        const visit = asks.now("settings");
        if (!lock.take(visit)) return;
        openSheet = { provider: p.provider, visit };
        const nextIds = theirs.map((x) => x.id).filter((id) => (id === c.id ? !on : current.has(id)));
        const nextDefault = legacyPick && nextIds.includes(legacyPick) ? legacyPick : null;
        const allOn = theirs.every((x) => nextIds.includes(x.id)) && nextDefault === null;
        const payload = allOn ? { account: null, accounts: null } : { account: nextDefault, accounts: nextIds };
        let refused = null;
        try {
          computerIs(await api("PUT", `/api/computers/${seg(computer().computer)}/agents/${seg(a.fragment)}/accounts/${encodeURIComponent(p.provider)}`, payload));
        } catch (e) {
          refused = e;
        } finally {
          lock.release(visit);
        }
        const failed = refused && asks.current(visit);
        if (failed) openSheet = null;
        await reopenSettings(failed ? ["That was not changed", refused.message] : null);
      };
      wrap.append(chip);
    }
    return wrap;
  }
  // ---- the section (Skyler's design, 2026-11-04): a card per provider, in
  // two groups (the person's own accounts and keys; the platform's keys,
  // included with their seat), each opening its sheet: its state and what
  // changes it, which agents may use it, and its details. A press reloads
  // settings, and the sheet open in this visit is shown again (`openSheet`),
  // but after a Disconnect or Remove, whose notice is the page's.
  let openSheet = null;
  // a sheet is Settings': leaving them (for a chat, Apps or History) closes it
  const settingsPage = document.getElementById("settings-page");
  new MutationObserver(() => {
    if (settingsPage.hidden) for (const d of settingsPage.querySelectorAll("dialog.provider-sheet[open]")) d.close();
  }).observe(settingsPage, { attributes: true, attributeFilter: ["hidden"] });
  // "2026-11" as people say it: November
  const monthName = (month) => {
    const [y, m] = (month ?? "").split("-").map(Number);
    return y && m ? new Date(Date.UTC(y, m - 1, 1)).toLocaleString(undefined, { month: "long", timeZone: "UTC" }) : "this month";
  };
  const callsSaid = (n) => `${n} ${n === 1 ? "call" : "calls"}`;
  // what a call is charged (an operator key's `charged`, as the ledger charges it)
  const perCall = (c) => (c ? money(Math.ceil(c.micros / c.per)) : null);
  // its light: on while their agents may use it; amber while it waits on the
  // person (connect again, or something they did not allow)
  const lightOf = (p) => {
    if (p.state === "needs_reauthorization" || (p.state === "connected" && p.missing?.length)) return "warn";
    return ["connected", "set", "offered"].includes(p.state) ? "on" : "";
  };
  function connectionsSection(linked, uses) {
    agentLocks = new WeakMap();
    const s = section("Connections");
    s.id = "settings-connections";
    const offered = linked?.providers ?? [];
    const hasSignal = linked?.signalReader === true;
    if (!offered.length && !hasSignal) {
      s.append(el("p", "muted", linked ? "This platform offers none yet." : "Your connections could not be read."));
      return s;
    }
    s.append(el("p", "muted", "Your agents use these to act, but can't see the credentials."));
    const agents = computer()?.agents ?? [];
    const month = monthName(uses?.month);
    const groups = [
      ["Your accounts", null, offered.filter((p) => p.kind !== "operator")],
      ["Included with your seat", "On the platform's keys, metered to your credit.", offered.filter((p) => p.kind === "operator")],
    ];
    for (const [title, sub, list] of groups) {
      const personal = !sub && hasSignal;
      if (!list.length && !personal) continue;
      const head = el("header", "provider-group-head");
      head.append(el("h3", null, title), ...(sub ? [el("p", null, sub)] : []));
      const grid = el("div", "provider-grid");
      grid.append(...list.map((p) => providerCard(p, offered, agents, uses, month)));
      s.append(head, grid);
      // Signal is not a swap credential. Never add it to an agent's
      // connection list, or advertise it on fleets without the reader.
      if (personal) {
        api("GET", "/api/signal/state").then(state => {
          grid.append(providerCard({ provider: "signal", name: "Signal", kind: "connection",
            state: state.offer?.state === "linked" ? "connected" : "not_connected", signalState: state }, offered, agents, uses, month));
        }).catch(error => {
          if (error.status !== 404) grid.append(el("p", "muted", "Couldn’t check Signal. Reopen Settings to try again."));
          else if (!list.length) { head.remove(); grid.remove(); }
        });
      }
    }
    return s;
  }
  // `providers`, every provider listed; named so as not to hide `offered(p)`,
  // one provider's accesses
  function providerCard(p, providers, agents, uses, month) {
    const name = providerLabel(p);
    const card = el("article", "provider");
    card.dataset.provider = p.provider;
    card.dataset.kind = p.kind;
    card.dataset.state = p.state;
    const several = Array.isArray(p.accounts);
    // an own key signed in to is the person's account there
    const kind = p.kind === "operator" ? "Included with your seat" : p.signIn || p.kind === "connection" ? (several ? "Your accounts" : "Your account") : "Your key";
    const stateName =
      p.kind === "operator" ? "On for your agents" : p.signIn ? (p.state === "set" ? "Connected" : "Not connected") : PROVIDER_STATE[p.state] ?? p.state;
    const price = p.kind === "operator" ? perCall(p.charged) : null;
    // this month's calls through the swap, by agent, and an operator key's charge
    const mine = (uses?.uses ?? []).filter((u) => u.provider === p.provider);
    const calls = mine.reduce((n, u) => n + u.calls, 0);
    const micros = mine.reduce((n, u) => n + u.micros, 0);
    const charge = p.kind === "operator" && calls ? ` · ${money(micros)}` : "";
    // its mark (provider-marks.js), else its name's first letter
    const tile = (big) => {
      const mark = providerMark(p.provider);
      const t = el("span", `provider-tile${big ? " big" : ""}`, mark ? "" : name.slice(0, 1));
      if (mark) t.append(mark);
      return t;
    };
    const light = () => {
      const st = el("span", "provider-state");
      st.append(el("span", `provider-light ${lightOf(p)}`));
      return st;
    };
    // the card: its name, a key's price, its light, and this month's calls;
    // the whole card opens its sheet, which alone says the row's note (Paul,
    // 2026-11-20: no explaining on the list)
    const body = el("span", "provider-body");
    body.append(el("span", "provider-name", name));
    if (price) body.append(el("span", "provider-sub provider-price", `${price} a call`));
    const foot = el("span", "provider-foot", calls ? `${callsSaid(calls)} in ${month}${charge}` : `No calls in ${month}`);
    const open = el("button", "provider-open");
    open.type = "button";
    open.dataset.action = "open";
    open.setAttribute("aria-haspopup", "dialog");
    open.setAttribute("aria-label", `${name}: ${stateName}`);
    // the sheet
    const sheet = el("dialog", "provider-sheet");
    sheet.setAttribute("aria-label", name);
    // focused itself as it opens (`show`), not its X, whose ring and tooltip
    // would show: Chrome's dialog focusing skips a dialog's own autofocus
    sheet.tabIndex = -1;
    let onShow;
    const show = () => {
      sheet.showModal();
      sheet.focus();
      onShow?.();
    };
    const top = el("div", "provider-sheet-head");
    const titled = el("div");
    titled.append(el("h3", null, name), el("p", "provider-kind", p.signalState ? "Your account · Read only" : kind));
    const close = el("button", "icon-button provider-close");
    close.type = "button";
    close.setAttribute("aria-label", "Close");
    close.append(icon("x"));
    close.onclick = () => sheet.close();
    top.append(tile(true), titled, close);
    const inner = el("div", "provider-sheet-body");
    const indicator = light();
    function mount() {
      sheet.append(top, inner);
      // closed by its X, Escape or a press outside it (its backdrop)
      closeOnOutsidePress(sheet);
      sheet.addEventListener("close", () => {
        // (not one a reload took away: its replacement is shown)
        if (openSheet?.provider === p.provider && sheet.isConnected) openSheet = null;
      });
      open.onclick = () => {
        openSheet = { provider: p.provider, visit: asks.now("settings") };
        show();
      };
      // the sheet open before this reload, shown again once the page has it
      if (openSheet?.provider === p.provider && asks.current(openSheet.visit)) {
        queueMicrotask(() => {
          if (sheet.isConnected && !sheet.open) show();
        });
      }
      card.append(tile(false), body, indicator, foot, open, sheet);
      return card;
    }
    if (p.signalState) {
      const badge = accessSaid("read");
      badge.classList.add("signal-badge");
      body.append(badge);
      onShow = signalSheet({ api, el, signal, seg, open, sheet, inner, state: p.signalState, update(state) {
        const connected = state.offer?.state === "linked";
        const revoked = state.offer?.state === "revoked";
        const count = state.chats.filter(c => c.optedIn).length;
        p.state = card.dataset.state = connected ? "connected" : revoked ? "needs_reauthorization" : "not_connected";
        foot.textContent = connected ? `Connected · ${count} ${count === 1 ? "chat" : "chats"} shared` : revoked ? "Reconnect Signal" : "Not connected";
        open.setAttribute("aria-label", "Signal, read only, " + foot.textContent);
        indicator.replaceChildren(el("span", "provider-light " + lightOf(p)));
      } });
      return mount();
    }
    if (p.note) inner.append(el("p", "provider-about provider-note", p.note));
    // what a connection's account allows, in words: each granted scope its
    // row names for people
    const granted = !several && p.kind === "connection" && p.state === "connected" ? p.granted ?? [] : [];
    const scopes = [...new Set(granted.map((g) => p.scopeNames?.[g]).filter(Boolean))];
    if (scopes.length) {
      const chips = el("div", "provider-chips");
      chips.append(...scopes.map((g) => el("span", null, g)));
      inner.append(chips);
    }
    // its state, with what changes it
    const status = el("div", "provider-status");
    const words = el("span", "provider-status-text");
    words.append(el("span", "provider-state-name", stateName));
    if (p.account && !several) {
      const account = el("span", "provider-account", p.account);
      account.dataset.account = p.account;
      words.append(account);
    }
    if (!several && p.kind === "connection" && p.state === "connected" && p.access) words.append(accessSaid(p.access));
    const actions = el("div", "settings-actions");
    status.append(light(), words, actions);
    const details = [];
    // what a Connect press says: a blocked window, or a start refused; and
    // a Disconnect or Remove that did not go through
    const said = el("span", "muted provider-detail provider-said");
    // Disconnect or Remove: settings then reload, and the row they show says
    // whether the key is still there; one that failed says so in it
    const removeKey = (button) => async () => {
      const visit = asks.now("settings");
      button.disabled = true;
      unremoved.delete(p.provider);
      openSheet = null;
      try {
        await api("DELETE", `/api/connections/${encodeURIComponent(p.provider)}/key`);
      } catch {
        // kept only while its visit is the one shown: an older visit's
        // answer never replaces a newer one's
        if (asks.current(visit) && isOpen()) {
          unremoved.set(p.provider, visit);
          openSheet = { provider: p.provider, visit };
        }
      }
      await reopenSettings();
    };
    // a provider whose app an admin installs in an account before anyone
    // there connects (`install`): its page for that, beside a connect, a
    // step of its own (it comes back to nothing here)
    const install = () => {
      const a = el("a", "provider-manage provider-install", `Install in ${name}`);
      a.href = p.install;
      a.target = "_blank";
      a.rel = "noopener";
      a.dataset.action = "install";
      return a;
    };
    // Connect, read only or read and write, as the person picks; connected
    // again as it was where its access is known and still offered
    if (p.kind === "connection" && p.state !== "connected" && !(several && p.accounts.some((a) => !a.disconnecting))) {
      const again = p.state === "needs_reauthorization";
      actions.append(...(again && p.access && offers(p, p.access) ? [connectButton(p, "Connect again", said, { access: p.access })] : accessButtons(p, again ? "Connect again" : "Connect", said)));
      if (p.install) details.push(install());
      details.push(said);
    }
    // of several, another while the platform takes more; each account is
    // reconnected and disconnected in its own row
    // theirs to use: none they disconnected (which Pipes may hold still)
    const theirs = several ? p.accounts.filter((a) => !a.disconnecting) : [];
    if (several && theirs.length && theirs.length < (p.accountsMax ?? 1)) {
      if (p.install) details.push(install());
      actions.append(...accessButtons(p, offered(p).length > 1 ? "Add" : "Add account", said, { add: true }, "add-account"));
      details.push(said);
    }
    // what the person left unticked when they connected it: a reconnect
    // asks for it again (the provider keeps what they allowed before)
    if (!several && p.kind === "connection" && p.state === "connected" && p.missing?.length) {
      const again = connectButton(p, "Reconnect to add", said, { access: accessFor(p, p.access) });
      again.dataset.action = "reconnect";
      actions.append(again);
      details.push(notAllowed(p, p.missing), said);
    }
    // read only: Allow changes (when write is offered); read and write: how to go back (when read is offered)
    if (!several && p.kind === "connection" && p.state === "connected" && p.access === "read" && offers(p, "write")) {
      actions.append(allowChanges(p, said));
      if (!details.includes(said)) details.push(said);
    }
    if (!several && p.kind === "connection" && p.state === "connected" && p.access === "write" && offers(p, "read")) details.push(readOnlyHow());
    if (!several && p.kind === "connection" && p.state !== "not_connected") {
      const off = disconnectButton(p, said);
      const press = off.onclick;
      off.onclick = () => {
        openSheet = null;
        return press();
      };
      actions.append(off);
      if (!details.includes(said)) details.push(said);
    }
    if (p.kind === "own" && p.signIn) {
      // connected through the provider's own page (never a key pasted here):
      // it makes a key of the person's, which their computer keeps sealed
      if (p.state !== "set") {
        const go = connectButton(p, "Connect", said);
        go.dataset.action = "sign-in";
        actions.append(go);
        details.push(said);
        if (p.models?.length) details.push(el("span", "muted provider-detail", `Your ${name} account pays for its models; then pick one for an agent under Agents.`));
      } else {
        const off = el("button", "quiet", "Disconnect");
        off.type = "button";
        off.dataset.action = "disconnect";
        off.onclick = removeKey(off);
        const manage = el("a", "provider-manage", `Revoke the key at ${name}`);
        manage.href = p.signIn.manage;
        manage.target = "_blank";
        manage.rel = "noopener";
        actions.append(off);
        details.push(manage);
      }
    } else if (p.kind === "own") {
      const form = el("form", "provider-key");
      const input = el("input");
      input.type = "password";
      input.autocomplete = "off";
      input.placeholder = p.state === "set" ? "Replace your key" : `Your ${name} key`;
      input.setAttribute("aria-label", `Your ${name} key`);
      const save = el("button", "quiet", "Save");
      save.type = "submit";
      form.append(input, save);
      form.onsubmit = async (e) => {
        e.preventDefault();
        save.disabled = true;
        try {
          await api("PUT", `/api/connections/${encodeURIComponent(p.provider)}/key`, { key: input.value });
          await reopenSettings();
        } catch (err) {
          save.textContent = err.message;
          save.disabled = false;
        }
      };
      details.unshift(form);
      if (p.state === "set") {
        const remove = el("button", "quiet", "Remove");
        remove.type = "button";
        remove.dataset.action = "remove-key";
        remove.onclick = removeKey(remove);
        actions.append(remove);
      }
    }
    if (p.state === "set" && asks.current(unremoved.get(p.provider))) {
      said.textContent = "That didn't go through. Try again.";
      details.push(said);
    } else unremoved.delete(p.provider);
    inner.append(status);
    const more = el("div", "provider-details");
    more.append(...new Set(details));
    if (more.childElementCount) inner.append(more);
    if (several && p.accounts.length) inner.append(accountsList(p, theirs));
    // which agents may use it: all by default; one narrowed to a list uses
    // those; of two or more accounts, or a pick saved, which each uses
    if (agents.length) {
      const who = el("div", "provider-block provider-agents");
      if (!lightOf(p)) who.classList.add("dim");
      who.append(el("h4", null, "Which agents may use it"));
      for (const a of agents) {
        const allowed = a.connections == null || a.connections.includes(p.provider);
        const line = el("div", "provider-agent");
        const face = el("span", "settings-agent-name");
        face.dataset.agentFace = a.fragment;
        const used = mine.find((u) => u.agent === a.fragment);
        const use = el("span", "use", used ? (p.kind === "operator" ? `${callsSaid(used.calls)}, ${money(used.micros)}` : callsSaid(used.calls)) : "No calls");
        if (used) {
          use.dataset.use = used.agent;
          use.dataset.calls = String(used.calls);
          use.dataset.micros = String(used.micros);
        }
        const flip = el("button", "provider-switch");
        flip.type = "button";
        flip.dataset.agent = a.fragment;
        flip.setAttribute("aria-pressed", String(allowed));
        named(flip, a.fragment, (t) => `${t} may use ${name}`, "aria-label");
        const lock = lockFor(a, p.provider);
        lock.add(flip);
        flip.onclick = async () => {
          if (!lock.take()) return;
          const visit = asks.now("settings");
          openSheet = { provider: p.provider, visit };
          const all = providers.map((x) => x.provider);
          const now = a.connections ?? all;
          const next = allowed ? now.filter((x) => x !== p.provider) : [...new Set([...now, p.provider])];
          const list = all.every((x) => next.includes(x)) ? null : next;
          let refused = null;
          try {
            computerIs(await api("PUT", `/api/computers/${seg(computer().computer)}/agents/${seg(a.fragment)}/connections`, { connections: list }));
          } catch (e) {
            refused = e;
          }
          // a failure is said by the reload, in the visit it was pressed in,
          // while the agent may use it or not as before (a newer press may
          // have changed it since)
          const was = getAgents().get(a.identity) ?? a;
          const unchanged = (was.connections == null || was.connections.includes(p.provider)) === allowed;
          const failed = refused && unchanged && asks.current(visit);
          // said over settings, the sheet closed so it is seen
          if (failed) openSheet = null;
          await reopenSettings(failed ? ["That was not changed", refused.message] : null);
        };
        line.append(face, use, flip);
        who.append(line);
        if (allowed && several && (theirs.length >= 2 || a.accounts?.[p.provider] || Array.isArray(a.accountSets?.[p.provider]))) {
          const { allowed: allowedList } = effectiveAllowed(p, a, theirs);
          const mine = a.accounts?.[p.provider];
          const showChips = theirs.length >= 2 || Array.isArray(a.accountSets?.[p.provider]);
          const showPick = allowedList.length >= 2 || !!mine;
          if (showChips || showPick) {
            const controls = el("div", "provider-agent-controls");
            if (showChips) {
              const row = el("div", "provider-agent-control");
              row.append(el("span", "provider-agent-control-label", "Accounts"), agentAccountsToggle(p, a, theirs));
              controls.append(row);
            }
            if (showPick) {
              const row = el("div", "provider-agent-control");
              row.append(el("span", "provider-agent-control-label", "Default"), accountPick(p, a, theirs));
              controls.append(row);
            }
            who.append(controls);
          }
        }
      }
      inner.append(who);
    }
    // its details: this month's use, what a call is charged, where it
    // reaches, the variable an agent names it by, and an own key's models
    const facts = el("dl", "provider-facts");
    const fact = (term, ...value) => {
      const dd = el("dd");
      dd.append(...value);
      facts.append(el("dt", null, term), dd);
    };
    const codes = (list) => list.flatMap((x, i) => [...(i ? [", "] : []), el("code", null, x)]);
    fact(`In ${month}`, calls ? `${callsSaid(calls)}${p.kind === "operator" ? `, ${money(micros)} charged to your credit` : ""}` : "No calls yet");
    if (price) fact("Price", `${price} a call, metered to your credit`);
    if (p.models?.length) fact("Models", ...p.models.map((m) => el("span", "provider-model", m.name)));
    if (p.hosts?.length) fact("Reaches", ...codes(p.hosts));
    if (p.env?.length) fact("Variable", ...codes(p.env.map((v) => `$${v}`)));
    const block = el("div", "provider-block");
    block.append(el("h4", null, "Details"), facts);
    inner.append(block);
    return mount();
  }
  return { connectionsSection };
}

// Home reads and writes share the agent.json writer with model settings.
export function createAgentHomes({ el, icon, named, actionLine, settingLabel, modelOption, savePick, agents, chats, own, labelOf, byName, titleOf, agentsOwnChat, agentJson, writeAgentJson, renderChats, readDoor = async () => null, onHomeChange = () => {}, now = () => Date.now() }) {
  // An agent's SimpleX chat: the person's chat labelled `<label>-simplex`,
  // which the agent's computer makes for them as its SimpleX is linked, and
  // which mirrors their SimpleX app both ways (docs/bridge.md, "SimpleX").
  // Titled "SimpleX" (`SIMPLEX_TITLE`), it is shown as "<agent> · SimpleX":
  // its title is its own, never the agent's name, which a rename changes.
  const SIMPLEX_TITLE = "SimpleX";
  // (with the agent in it: a chat of its label an earlier agent left is none)
  const simplexChatOf = (agent) => {
    const id = [...agents().values()].find((a) => a.fragment === agent)?.identity;
    return chats().find((f) => own(f) && labelOf(f.name) === `${labelOf(agent)}-simplex` && !!id && (f.agents ?? []).includes(id)) ?? null;
  };
  const simplexAgentOf = (name) => [...agents().values()].find((a) => simplexChatOf(a.fragment)?.name === name)?.fragment ?? null;
  // ---- the chat bound as an agent's SimpleX door (a connector set up
  // from Settings), found as its computer's bridge finds it (images/bridge
  // api.rs `door_candidates`), so a SimpleX home offered here is the chat
  // its routines run in: of the person's own chats it is in, those
  // labelled as SimpleX chats (`…-simplex`, `…-simplex-<n>`, as Settings
  // labels a connector), its own label's first, then by name, at most
  // HOME_DOORS_MAX; the first whose binding (`GET …/door`, `readDoor`) is
  // its SimpleX door. Each agent read alone, the first time something asks
  // (its pick drawn, its home SimpleX); a look that failed is asked again
  // DOOR_LOOK_AGAIN_MS after, as the page draws again; `forgetDoors` (a
  // binding Settings made) has them read anew. ----
  const HOME_DOORS_MAX = 8;
  const DOOR_LOOK_AGAIN_MS = 30_000;
  const simplexLabelled = (label) => /-simplex(-\d+)?$/.test(label);
  // each agent's look: {door, failed, at}, or one under way
  const doorLooks = new Map();
  const looking = new Set();
  function doorCandidates(agent) {
    const id = [...agents().values()].find((a) => a.fragment === agent)?.identity;
    const sx = `${labelOf(agent)}-simplex`;
    const mine = (f) => !labelOf(f.name).startsWith(sx);
    return chats()
      .filter((f) => own(f) && f.kind === "chat" && !!id && (f.agents ?? []).includes(id) && simplexLabelled(labelOf(f.name)))
      .sort((a, b) => mine(a) - mine(b) || (a.name < b.name ? -1 : a.name > b.name ? 1 : 0))
      .slice(0, HOME_DOORS_MAX);
  }
  function lookForDoor(agent) {
    const was = doorLooks.get(agent);
    if (looking.has(agent) || (was && (!was.failed || now() - was.at < DOOR_LOOK_AGAIN_MS))) return;
    looking.add(agent);
    (async () => {
      let failed = false;
      for (const c of doorCandidates(agent)) {
        try {
          const b = await readDoor(c.name);
          if (b?.door === "simplex" && b.agent === agent) return { door: c.name, failed: false };
        } catch {
          failed = true;
        }
      }
      return { door: null, failed };
    })().then((look) => {
      looking.delete(agent);
      doorLooks.set(agent, { ...look, at: now() });
      renderChats();
      paintHomes();
      onHomeChange();
    });
  }
  function forgetDoors() {
    doorLooks.clear();
    paintHomes();
  }
  // The chat its SimpleX home is, as its bridge picks it (api.rs
  // `home_chat`): the chat bound as its SimpleX door, else its computer's
  // SimpleX chat, else none (its door looked for while unknown)
  const simplexHomeOf = (agent) => {
    lookForDoor(agent);
    const door = doorLooks.get(agent)?.door;
    return (door ? (chats().find((f) => f.name === door) ?? null) : null) ?? simplexChatOf(agent);
  };
  function chatTitle(name) {
    const agent = byName(name)?.title === SIMPLEX_TITLE ? simplexAgentOf(name) : null;
    return agent ? `${titleOf(agent)} · ${SIMPLEX_TITLE}` : titleOf(name);
  }
  // ---- an agent's home: where it reaches its person (Paul, 2026-10-26):
  // its own chat, or its SimpleX chat, as its agent.json's `home` says
  // (`"simplex"`; absent, its chat). Its routines without a chat run there,
  // and its computer tells it so (docs/api.md, "An agent's home").
  // One value per agent, `homes`, which the sidebar's bell and
  // Settings' pick both render from (`homeIs`): read from agent.json while
  // unknown (`readHome`), and set by each write that lands (`setHome`: a pick,
  // a link's box, an unlink), each through the agent's one writer. A read is
  // let go when a write began or ended after it was asked (`homeWrites`), so
  // it never undoes one. One that fails leaves it unknown and says so in
  // Settings, with Try again (`homeUnread`); Settings shown read it again.
  // That line stays while a read is out (a list's refresh reads it too), so
  // it never jumps from under a hand: an answer takes it away. Reads may
  // overlap (Try again reads afresh): only the newest one's answer applies,
  // success or failure (`homeReads`, each read's number), so an older one
  // never puts back what a newer one replaced. ----
  const homes = new Map();
  const homeWrites = new Map();
  const homeReads = new Map();
  let homeReadsAsked = 0;
  const homeUnread = new Set();
  const wrote = (agent) => homeWrites.set(agent, (homeWrites.get(agent) ?? 0) + 1);
  // (`afresh`: a read of its own, whatever read is out)
  function readHome(agent, afresh = false) {
    if (!afresh && homeReads.has(agent)) return;
    const mine = ++homeReadsAsked;
    homeReads.set(agent, mine);
    const asked = homeWrites.get(agent) ?? 0;
    agentJson(agent)
      .catch((e) => (e.status === 404 ? {} : null))
      .then((j) => {
        if (homeReads.get(agent) !== mine) return;
        homeReads.delete(agent);
        if ((homeWrites.get(agent) ?? 0) !== asked) return;
        if (j) {
          homeUnread.delete(agent);
          return homeIs(agent, j.home);
        }
        homeUnread.add(agent);
        paintHomes();
      });
  }
  function loadHomes() {
    for (const a of agents().values()) {
      if (!homes.has(a.fragment) && own(byName(a.fragment) ?? {})) readHome(a.fragment);
    }
    paintHomes();
  }
  function homeIs(agent, home) {
    homes.set(agent, home === "simplex" ? "simplex" : "chat");
    renderChats();
    paintHomes();
    onHomeChange();
  }
  // the chat an agent's home names: its SimpleX chat when picked and there,
  // else its own chat
  const homeChatOf = (agent) => (homes.get(agent) === "simplex" && simplexHomeOf(agent)) || agentsOwnChat(agent);
  // ---- the chats a move's import runs in (FIN-702), each with the agent
  // in it (a chat of its label an earlier agent left is none). ----
  const inIt = (agent, f) => {
    const id = [...agents().values()].find((a) => a.fragment === agent)?.identity;
    return !!f && !!id && (f.agents ?? []).includes(id);
  };
  const ownChatOf = (agent) => chats().find((f) => own(f) && labelOf(f.name) === `${labelOf(agent)}-chat` && inIt(agent, f)) ?? null;
  // Where a routine of `agent`'s naming no chat runs now, as its bridge
  // homes one (`driver.rs` `home_of`): its home chat, once its home is
  // known (read from agent.json while unknown) and, a SimpleX home, its
  // door found or found to be none; null until then, and while a look
  // that failed is asked again, never a guess. A move whose Yes named no
  // chat ran there. Each answer draws `/move` again (`onHomeChange`).
  const routineChatOf = (agent) => {
    if (!homes.has(agent)) {
      if (own(byName(agent) ?? {})) readHome(agent);
      return null;
    }
    if (homes.get(agent) === "simplex") {
      lookForDoor(agent);
      const look = doorLooks.get(agent);
      if (!look || look.failed || looking.has(agent)) return null;
      const door = look.door ? (chats().find((f) => f.name === look.door) ?? null) : null;
      const sx = (inIt(agent, door) ? door : null) ?? simplexChatOf(agent);
      if (sx) return sx;
    }
    return ownChatOf(agent);
  };
  // The chat a Yes into `agent`, one of the person's, names for its import
  // to run in: its own chat (`<label>-chat`), else where its routines run.
  const moveChatOf = (agent) => ownChatOf(agent) ?? routineChatOf(agent);
  function homeMark(f) {
    const agent = [...agents().values()].find((a) => homes.has(a.fragment) && homeChatOf(a.fragment)?.name === f.name)?.fragment;
    if (!agent) return [];
    const m = el("span", "home-mark");
    m.replaceChildren(icon("bell"));
    m.title = `${titleOf(agent)} reaches you here`;
    m.setAttribute("role", "img");
    m.setAttribute("aria-label", m.title);
    return [m];
  }
  // Its home set on agent.json as it is now, through its writer whatever is
  // shown (`writeAgentJson`: nothing written when it is so already), then
  // shown; a write that fails has it read again.
  async function setHome(agent, simplex) {
    wrote(agent);
    try {
      await writeAgentJson(agent, (next) => {
        if ((next.home === "simplex") === simplex) return null;
        if (simplex) next.home = "simplex";
        else delete next.home;
        return `its home: ${simplex ? "its SimpleX chat" : "its chat"}`;
      });
    } catch (e) {
      wrote(agent);
      readHome(agent, true);
      throw e;
    }
    wrote(agent);
    homeIs(agent, simplex ? "simplex" : null);
  }

  // ---- where an agent reaches its person (its home, above): its own chat,
  // or its SimpleX chat once it has one. Always shown, so where its
  // reminders go is never a guess: read again while unknown, and a read that
  // failed says so under it, with Try again. ----
  const homeUnreadLines = new WeakMap();
  function homePicker(a, said) {
    const pick = el("select", "agent-model");
    pick.dataset.homeFor = a.fragment;
    named(pick, a.fragment, (t) => `Where ${t} reaches you`, "aria-label");
    pick.disabled = true;
    pick.onchange = async () => {
      const value = pick.value;
      pick.dataset.saving = "1";
      await savePick(pick, value, said, setHome(a.fragment, value === "simplex"), "Saved.");
      delete pick.dataset.saving;
      paintHome(pick);
    };
    const again = el("button", "quiet", "Try again");
    again.type = "button";
    // a read of its own, whatever read is out: that one was asked before
    again.onclick = () => readHome(a.fragment, true);
    const unread = actionLine(el("span", "muted", "Couldn't read where it reaches you."), again);
    unread.dataset.homeUnread = a.fragment;
    homeUnreadLines.set(pick, unread);
    paintHome(pick);
    if (!homes.has(a.fragment)) readHome(a.fragment);
    return [settingLabel("Reaches you in", pick), unread];
  }
  // A home pick shows its agent's home as the shell knows it (`homes`),
  // with its own chat and, once it has one (`simplexHomeOf`: its computer's,
  // or the chat bound as its SimpleX door), its SimpleX chat to pick; while
  // its home is unknown it waits (or says its read failed), and while its own
  // pick saves it is left be.
  function paintHome(pick) {
    const agent = pick.dataset.homeFor;
    const home = homes.get(agent);
    const unread = homeUnreadLines.get(pick);
    if (unread) unread.hidden = Boolean(home) || !homeUnread.has(agent);
    if (!home || pick.dataset.saving) return;
    const chat = agentsOwnChat(agent);
    const options = [modelOption("", chat ? chatTitle(chat.name) : "Its chat")];
    // (its door looked for either way: its bell reads the same)
    const simplex = simplexHomeOf(agent);
    if (home === "simplex" || simplex) options.push(modelOption("simplex", SIMPLEX_TITLE));
    pick.replaceChildren(...options);
    pick.value = pick.dataset.was = home === "simplex" ? "simplex" : "";
    pick.disabled = false;
    pick.dataset.read = "1";
  }
  const paintHomes = () => document.querySelectorAll("select[data-home-for]").forEach(paintHome);
  return { chatTitle, moveChatOf, routineChatOf, homeMark, loadHomes, homePicker, paintHomes, setHome, simplexChatOf, forgetDoors };
}

// The computer port UI owns its frame-message listener and origin checks.
export function createSimplex({ api, el, actionLine, named, seg, computer, titleOf, frameOf, pressSetup, openSetup, simplexChatOf, openChat, notice, setHome, markOffer, refresh }) {
  // ---- an agent's SimpleX: its link page, a port of its computer's own
  // origin as its screen is, through a ticket (docs/bridge.md, "SimpleX"):
  // the one-time QR code, and whom it is linked to. Shown in the connector
  // setup dialog (connector-setup.js), as Telegram's setup is (FIN-393);
  // linking again (Unlink, then Link) is how a person reconnects ----
  const opening = new Set();
  async function openSimplex(agent) {
    if (!computer()?.simplex || !agent || opening.has(agent)) return;
    opening.add(agent);
    const pressed = pressSetup();
    try {
      const t = await api("POST", `/api/computers/${seg(computer().computer)}/ports/6080/ticket`, { path: `/simplex/?agent=${encodeURIComponent(agent)}` });
      const frame = named(frameOf(t.url, `${titleOf(agent)} on SimpleX`), agent, (n) => `${n} on SimpleX`, "aria-label");
      frame.dataset.simplex = agent;
      frame.addEventListener("load", () => nameSimplex(frame));
      // its invitation's QR code, whole, on a wide screen (connector-setup.js)
      openSetup({ pressed, frame, agent, title: "SimpleX", tall: true, onClose: refresh });
    } catch (e) {
      notice("SimpleX did not open", e.message);
    } finally {
      opening.delete(agent);
    }
  }
  // Its page knows the agent by its label: told its name as it loads, and
  // again on a rename (`renderNames`), as a screen is (`nameScreen`).
  function nameSimplex(frame) {
    const agent = frame.dataset.simplex;
    try {
      frame.contentWindow?.postMessage({ fragment: KIND.simplex, agent, name: titleOf(agent) }, new URL(frame.dataset.src).origin);
    } catch {}
  }
  // The link page asks for a ticket to link, unlink or adopt (FIN-463: keep
  // its owner's SimpleX chat with their old agent) for its agent (`{fragment:
  // "simplex", agent, want}`): only a frame of Settings' dialog onto its computer's
  // port, for its own agent. The platform makes it for the agent's owner
  // alone, signed (an unlink's closes the agent's door at once), and the
  // page hands it to the computer, which takes nothing else (docs/api.md,
  // "An agent's doors"). A link's ask may say whether the agent is to reach
  // its person there (`home`: the page asks as the link starts, yes by
  // default), which sets its home as the ticket is made (`setHome`); an
  // unlink's takes its home back to its own chat.
  const onMessage = async (e) => {
    const m = e.data;
    if (m?.fragment !== KIND.simplex || !["link", "unlink", "adopt"].includes(m.want) || !computer()?.simplex) return;
    const frame = [...document.querySelectorAll("iframe[data-simplex]")].find((f) => f.contentWindow === e.source);
    if (!frame || frame.dataset.simplex !== m.agent || e.origin !== new URL(frame.dataset.src).origin) return;
    const reply = { fragment: KIND.simplex, agent: m.agent, for: m.want };
    try {
      reply.ticket = await api("POST", `/api/computers/${seg(computer().computer)}/agents/${seg(m.agent)}/door`, { door: "simplex", act: m.want });
    } catch (err) {
      reply.error = err.message;
    }
    // an adoption (its chat with their old agent kept) leaves its home be
    const home = m.want === "link" ? (typeof m.home === "boolean" ? m.home : null) : m.want === "unlink" ? false : null;
    if (reply.ticket && home !== null) {
      await setHome(m.agent, home).then(() => { reply.home = home; }, (err) => { reply.homeError = err.message; });
    }
    frame.contentWindow?.postMessage(reply, e.origin);
  };
  addEventListener("message", onMessage);
  // An agent's SimpleX link on its computer, made before doors, where its
  // computer keeps it until it moves to a door (D4): an always-on computer
  // whose image does SimpleX (its view's `simplex`: its bridge said so),
  // and the agent's SimpleX chat its computer made as that link was made
  // (the list says so, never a guess). Its row: Open, its chat, and Set
  // up, its computer's link page (whom it is linked to, Unlink, Link again
  // to reconnect, and a chat moved from finite.computer to keep, FIN-463).
  // A new SimpleX link is a door (FIN-947): every other agent's row is its
  // connector's (createConnector's `SIMPLEX`), whatever its Sleep setting.
  const onComputer = () => !!(computer()?.simplex && computer()?.alwaysOn);
  function computerRow(a) {
    const chat = onComputer() ? simplexChatOf(a.fragment) : null;
    if (!chat) return null;
    const go = el("button", "row", "Set up");
    go.type = "button";
    go.dataset.simplexFor = a.fragment;
    go.dataset.simplexComputer = "";
    go.onclick = () => openSimplex(a.fragment);
    const open = el("button", "row", "Open");
    open.type = "button";
    open.dataset.simplexOpen = chat.name;
    open.onclick = () => openChat(chat.name);
    return markOffer(actionLine(named(el("span"), a.fragment), open, go), a.fragment, "doors");
  }
  // what its rows are drawn from: a change redraws the section
  const computerKey = () => JSON.stringify([onComputer(), (computer()?.agents ?? []).map((a) => [a.fragment, simplexChatOf(a.fragment)?.name ?? null])]);
  return { computerRow, computerKey, nameSimplex, dispose: () => removeEventListener("message", onMessage) };
}

// Settings' connectors, Telegram's, Slack's and SimpleX's (templates/telegram,
// templates/slack, templates/simplex: their READMEs): each agent's chat on that messenger,
// a connector of the person's own and a hosted door (docs/api.md, "An
// agent's doors"), for an agent whose runtime takes one (agent-runtimes.js
// `doors`), on any seat. Its row: Set up, its connector's own setup page in
// the connector setup dialog (connector-setup.js), a connector made first
// and bound as the agent's door when it has none; and, with one, Open, its
// chat. Setting up again is how a person reconnects (a new token, a new
// link, on that page). Where its computer keeps an agent's SimpleX link
// made before doors (createSimplex `computerRow`), its row is that one
// instead.
// Which chat is whose is read, never assumed: each of the person's own
// chats with reach (a door is reach: reach.rs) and each this page bound,
// its door as its owner reads it (`GET /api/f/{name}/door`), once for
// every connector, as Settings opens, as the list's chats with reach
// change, and again as Set up is pressed, the list read anew first
// (another tab may have made one since, which this page's list may not
// show yet). Its doors are the latest read's, whole, or none: while that
// read failed (or the list was not read) its rows say Try again, which
// reads the list again first.
// A connector Set up makes whose binding is refused (a 4xx) is deleted
// again; one whose binding's answer was lost is read: bound to its agent,
// it is set up; bound to another meanwhile (its owner, elsewhere), kept as
// theirs; not bound, deleted; unreadable, kept (its row finds it once its
// door reads). So a press never deletes one it could not account for.

// Each connector: its door (its template's), its name, its section's line,
// what it is (a tag each, beside "Experimental": Paul, 2026-10-31,
// literally so), and its setup page for an agent (`name`, as Settings
// names it). Telegram's offers a bot its owner's Vault holds (`vault`: its
// host); SimpleX's page shows a QR code, and Slack's first step two
// fields under its link and its line (`tall`).
export const TELEGRAM = {
  door: "telegram",
  title: "Telegram",
  said: "Message your agents from Telegram.",
  tag: ["Less secure", "Telegram's servers can read these messages"],
  setup: () => "/setup.html",
  vault: { host: "api.telegram.org", key: "TELEGRAM_BOT_TOKEN" },
};
// Slack's page makes the agent's own Slack app, named as Settings names
// the agent (`name`).
export const SLACK = {
  door: "slack",
  title: "Slack",
  said: "Bring your agents into your team's Slack.",
  tag: ["Less secure", "Slack's servers, and everyone in a room it's in, can read these messages"],
  setup: (name) => `/setup.html?name=${encodeURIComponent(name)}`,
  tall: true,
};
export const SIMPLEX = {
  door: "simplex",
  title: "SimpleX",
  said: "Message your agents from SimpleX Chat.",
  tag: ["Secure", "SimpleX's servers can't read these messages"],
  setup: (name) => `/setup.html?name=${encodeURIComponent(name)}`,
  tall: true,
};

export function createConnectors({ api, el, section, actionLine, named, seg, computer, fragments, listed, own, connectorLabel, markOffer, framed, frameOf, originAt, pressSetup, openSetup, openChat, notice, load, titleOf, computerRow = () => null, computerKey = () => "", doorsRead = () => {} }) {
  // each read connector's door by its name ({door, agent}, or null), as the
  // latest read says; null while it has not answered whole
  let doors = null;
  let reads = 0;
  const bound = new Set();
  // the chats with reach the last read asked about
  let asked = "";
  // each Set up under way: its door and its agent
  const making = new Set();
  const agentsNow = () => computer()?.agents ?? [];
  const reaching = () => [...new Set([...fragments().filter((f) => own(f) && f.kind === "chat" && f.sharing?.reach === true).map((f) => f.name), ...bound])].sort();
  // Its doors read now; whether that read answered whole (and is the latest).
  async function readDoors() {
    const mine = ++reads;
    // a list not read is no word that no chat is a connector
    if (!listed()) {
      doors = null;
      return false;
    }
    const names = reaching();
    asked = JSON.stringify(names);
    // a connector deleted since binds nothing
    const answers = await Promise.all(names.map((name) => api("GET", `/api/f/${seg(name)}/door`).then((r) => [name, r.bound ?? null], (e) => [name, e.status === 404 ? null : undefined])));
    if (mine !== reads) return false;
    const whole = answers.every(([, b]) => b !== undefined);
    doors = whole ? new Map(answers) : null;
    // what reads a binding (an agent's SimpleX home) reads it again
    doorsRead();
    return whole;
  }
  // the connector bound as `agent`'s `door`, if any
  const boundOf = (door, agent) => [...(doors ?? [])].find(([, b]) => b?.door === door && b.agent === agent)?.[0] ?? null;
  // its setup page, offering the bot token its owner's Vault holds for
  // `agent` where its kind takes one (Telegram's, a bot moved from
  // finite.computer, FIN-463 F11): a secret bound to it toward that host
  // alone. A Vault not read offers none
  async function openConnector(kind, pressed, name, agent) {
    const vault = kind.vault ? await api("GET", "/api/vault").then((v) => v.secrets ?? [], () => []) : [];
    const bot = vault.find((v) => v.hosts?.length === 1 && v.hosts[0] === kind.vault.host && v.agents?.includes(agent));
    const page = kind.setup(titleOf(agent));
    const src = bot ? `${page}${page.includes("?") ? "&" : "?"}vault=${encodeURIComponent(bot.name)}` : page;
    const frame = frameOf(framed(name, src), `${kind.title} setup`, name);
    const opened = openSetup({ pressed, src: framed(name, src), name, agent, frame, title: kind.title, tall: !!kind.tall, onClose: () => { offers.delete(frame); refreshConnectors(true); } });
    // the offer its page's Use it asks the shell to lend (`onVaultLend`)
    if (opened && bot) offers.set(frame, { name, bot, key: kind.vault.key });
  }
  // Each setup frame's offer: the Vault bot Settings found for its agent
  // and the connector it opened. A page may not write a Vault (its routes
  // are its person's alone, docs/secrets.md), since a page runs its
  // authors' code with its visitor's session; so its Use it asks here
  // (`KIND.vaultLend`), and the shell lends only what it offered that
  // frame, to that connector, under the name its code fills, and nothing
  // else of the secret changes (`PUT /api/vault/{secret}/apps/{app}`; FIN-615,
  // PR 12: a person's secret never moves). The connector's own token of
  // that name goes, or it would fill first. The page names nothing it
  // could change.
  const offers = new Map();
  const onVaultLend = async (e) => {
    if (e.data?.fragment !== KIND.vaultLend) return;
    const frame = [...offers.keys()].find((f) => f.contentWindow === e.source);
    const offer = frame && offers.get(frame);
    if (!offer || e.origin !== originAt(offer.name)) return;
    const reply = { fragment: KIND.vaultLend, nonce: e.data.nonce, ok: false };
    const { bot, name, key } = offer;
    try {
      await api("PUT", `/api/vault/${seg(bot.name)}/apps/${seg(name)}`, { key });
      await api("DELETE", `/api/f/${seg(name)}/secrets/${key}`);
      reply.ok = true;
    } catch (err) {
      reply.status = err.status;
      reply.error = err.message;
    }
    frame.contentWindow?.postMessage(reply, e.origin);
  };
  addEventListener("message", onVaultLend);
  // Its binding, as `POST …/door` answers or, its answer lost, as its door
  // reads: the binding to `agent`; a refusal, or no binding, throws (the
  // connector deleted), and so do a read that fails and a binding to
  // another agent (`keep`: the connector is left be).
  async function bind(door, name, agent) {
    try {
      return await api("POST", `/api/f/${seg(name)}/door`, { act: "link", agent });
    } catch (e) {
      if (e.status >= 400 && e.status < 500) throw e;
      const now = await api("GET", `/api/f/${seg(name)}/door`).then((r) => r.bound ?? null, () => undefined);
      if (now === undefined) throw Object.assign(new Error("Couldn't tell whether it was set up. Try again."), { keep: true });
      if (now?.door === door && now.agent === agent) return now;
      if (now) throw Object.assign(new Error("It was linked to another agent meanwhile."), { keep: true });
      throw e;
    }
  }
  async function setUp(kind, agent) {
    const key = `${kind.door} ${agent}`;
    if (making.has(key)) return;
    making.add(key);
    const pressed = pressSetup();
    refreshConnectors();
    let made = null;
    try {
      // the list read anew, then its doors: a connector another tab made is
      // found, whatever this page's list said (a list that fails, none made)
      await load().catch(() => {});
      if (!(await readDoors())) throw new Error(`Couldn't read your ${kind.title} chats. Try again.`);
      const connector = boundOf(kind.door, agent);
      if (connector) {
        await openConnector(kind, pressed, connector, agent);
        return;
      }
      made = await api("POST", "/api/fragments", { label: connectorLabel(agent, kind.door), template: kind.door });
      bound.add(made.name);
      const door = await bind(kind.door, made.name, agent);
      reads++;
      doors = new Map(doors ?? []);
      doors.set(made.name, { door: door.door, agent: door.agent });
      // the list read first, so its chat is under its agent as its setup opens
      await load().catch(() => {});
      await openConnector(kind, pressed, made.name, agent);
    } catch (e) {
      if (made && !e.keep) {
        bound.delete(made.name);
        await api("DELETE", `/api/f/${seg(made.name)}`).catch(() => {});
      }
      notice(`${kind.title} was not set up`, e.message);
    } finally {
      making.delete(key);
      await refreshConnectors();
    }
  }
  // Try again: the list first when it was not read, then the doors
  async function again() {
    if (!listed()) await load().catch(() => {});
    await refreshConnectors(true);
  }
  const sectionId = (kind) => `settings-${kind.door}`;
  function sectionOf(kind) {
    const s = section(kind.title);
    s.id = sectionId(kind);
    // hidden, nav link and all, with none of its rows shown (agent-runtimes.js `renderOffers`)
    s.dataset.offers = "";
    fill(kind, s);
    return s;
  }
  const keyOf = (kind) => JSON.stringify([agentsNow().map((a) => a.fragment), doors && [...doors], [...making], kind === SIMPLEX ? computerKey() : ""]);
  function fill(kind, s) {
    s.replaceChildren(...s.querySelectorAll(":scope > h2"));
    s.dataset.key = keyOf(kind);
    const tags = el("div", "connector-tags");
    const what = el("span", "role-tag connector-tag", kind.tag[0]);
    what.title = kind.tag[1];
    tags.append(el("span", "role-tag connector-tag", "Experimental"), what);
    s.append(tags, el("p", "muted", doors ? kind.said : `Couldn't read your ${kind.title} chats.`));
    // every chat with reach the list holds now read whole: a connector is
    // labelled as its computer's SimpleX chat is, and is no link there, so
    // until its binding is read (its read failed, or under way: another
    // tab made it) no agent's row is its computer's
    const read = !!doors && reaching().every((name) => doors.has(name));
    const rows = agentsNow().map((a) => {
      // an agent whose SimpleX is a connector's (its computer's moved into
      // one: docs/bridge.md, "SimpleX") has that connector's row
      const its = kind === SIMPLEX && read && !boundOf(kind.door, a.fragment) ? computerRow(a) : null;
      if (its) return its;
      const connector = boundOf(kind.door, a.fragment);
      const busy = making.has(`${kind.door} ${a.fragment}`);
      const go = el("button", "row", busy ? "Setting up…" : doors ? "Set up" : "Try again");
      go.type = "button";
      go.disabled = busy;
      go.dataset[`${kind.door}For`] = a.fragment;
      go.onclick = () => (doors ? setUp(kind, a.fragment) : again());
      const actions = [go];
      if (connector) {
        const open = el("button", "row", "Open");
        open.type = "button";
        open.dataset[`${kind.door}Open`] = connector;
        open.onclick = () => openChat(connector);
        actions.unshift(open);
      }
      return markOffer(actionLine(named(el("span"), a.fragment), ...actions), a.fragment, "doors");
    });
    s.append(...rows);
    s.hidden = !rows.some((r) => !r.hidden);
    const jump = document.querySelector(`.settings-nav-link[data-section="${sectionId(kind)}"]`);
    if (jump) jump.hidden = s.hidden;
  }
  // The sections drawn again as their view and doors now say, while
  // Settings show them; the doors read first when asked (`read`) or when
  // the list's chats with reach changed since they were.
  async function refreshConnectors(read = false) {
    const shown = [TELEGRAM, SLACK, SIMPLEX].filter((kind) => document.getElementById(sectionId(kind)));
    if (!shown.length) return;
    if (read || (listed() && JSON.stringify(reaching()) !== asked)) await readDoors();
    for (const kind of shown) {
      const s = document.getElementById(sectionId(kind));
      if (s && s.dataset.key !== keyOf(kind)) fill(kind, s);
    }
  }
  return { telegramSection: () => sectionOf(TELEGRAM), slackSection: () => sectionOf(SLACK), simplexSection: () => sectionOf(SIMPLEX), refreshConnectors, readConnectors: readDoors };
}

function signalQr({ size, dark }, label) {
  const QUIET = 4;
  const SVG_NS = "http://www.w3.org/2000/svg";
  const side = size + 2 * QUIET;
  const svg = document.createElementNS(SVG_NS, "svg");
  svg.setAttribute("viewBox", `0 0 ${side} ${side}`);
  svg.setAttribute("class", "signal-qr");
  svg.setAttribute("role", "img");
  svg.setAttribute("aria-label", label);
  svg.setAttribute("shape-rendering", "crispEdges");
  svg.setAttribute("stroke", "none");
  const back = document.createElementNS(SVG_NS, "rect");
  back.setAttribute("width", String(side));
  back.setAttribute("height", String(side));
  back.setAttribute("fill", "#fff");
  back.setAttribute("stroke", "none");
  const d = [];
  for (let y = 0; y < size; y += 1) {
    for (let x = 0; x < size; x += 1) {
      if (dark[y * size + x] !== "1") continue;
      let run = 1;
      while (x + run < size && dark[y * size + x + run] === "1") run += 1;
      d.push(`M${x + QUIET} ${y + QUIET}h${run}v1h-${run}z`);
      x += run - 1;
    }
  }
  const path = document.createElementNS(SVG_NS, "path");
  path.setAttribute("d", d.join(""));
  path.setAttribute("fill", "#000");
  path.setAttribute("stroke", "none");
  svg.append(back, path);
  return svg;
}

function signalSheet({ api, el, signal, seg, open, sheet, inner, state, update }) {
  let visit = 0;
  let timer, warming, painting, busy = false;
  let fastUntil = 0;
  let search = "", brainOpen = false, draft, pendingRevoke;
  const alert = el("p", "provider-said signal-error");
  alert.setAttribute("role", "alert");
  const call = (action, body = {}) => action === "state" ? api("GET", "/api/signal/state") : api("POST", "/api/signal/" + action, body);
  const archivePath = name => `/api/f/${seg(name)}`;
  const operation = async (name, op, input = {}) => {
    const answer = await api("POST", `${archivePath(name)}/ops/${op}`, { id: crypto.randomUUID(), input });
    return answer.result;
  };

  // The reader knows the directory. Only the private archive knows which
  // of those conversations go to a Brain, and where.
  async function withArchive(next) {
    if (!next.fragment || next.offer?.state !== "linked") return next;
    try {
      const { config, chats } = await operation(next.fragment, "owner_state");
      const syncing = new Set(chats.filter(c => c.sendToBrain).map(c => c.chatId));
      return { ...next, brain: config, chats: next.chats.map(c => ({ ...c, sendToBrain: syncing.has(c.chatId) })) };
    } catch (error) {
      // Losing access to the archive must not hide the device controls.
      return { ...next, archiveError: error.message };
    }
  }

  async function saveDestination(input) {
    const name = state.fragment;
    const previous = state.brain.brain;
    const grants = archivePath(name) + "/grants";
    async function revoke(target) {
      try {
        await api("DELETE", `${grants}/${seg(target)}/ingest`);
      } catch (error) {
        if (error.status !== 404) {
          const message = `Couldn’t revoke access to ${target}. ${error.message} Save again to retry.`;
          pendingRevoke = { name, target, message };
          throw new Error(message);
        }
      }
      pendingRevoke = null;
    }
    // A poll may already show the new destination after the old DELETE failed.
    if (pendingRevoke?.name === name && pendingRevoke.target !== previous && pendingRevoke.target !== input.brain) {
      await revoke(pendingRevoke.target);
    }
    if (!input.brain) {
      if (previous) await revoke(previous);
      await operation(name, "configure", { brain: null, wiki: null });
    } else {
      // PUT also renews an existing grant against the current target life.
      await api("PUT", grants, { target: input.brain, op: "ingest" });
      try {
        await operation(name, "configure", input);
      } catch (error) {
        let committed = false;
        try {
          const live = await operation(name, "owner_state");
          committed = live?.config?.brain === input.brain && live?.config?.wiki === input.wiki;
          if (!committed && input.brain !== previous && live?.config?.brain !== input.brain) {
            try { await revoke(input.brain); }
            catch (rollback) { throw new Error(`${error.message} ${rollback.message}`); }
          }
        } catch (checkError) {
          if (checkError.message?.startsWith(error.message)) throw checkError;
        }
        if (!committed) throw error;
      }
      if (previous && previous !== input.brain) await revoke(previous);
    }
    pendingRevoke = null;
    return call("state");
  }

  const active = id => id === visit && sheet.open && sheet.isConnected;
  update(state);
  const warm = () => {
    if (!warming && !state.offer && !sheet.open) warming = call("warm").catch(() => {}).finally(() => { warming = null; });
  };
  open.addEventListener("pointerenter", warm);
  open.addEventListener("focus", warm);
  sheet.addEventListener("close", () => {
    ++visit;
    clearTimeout(timer);
    inner.replaceChildren();
    painting = null;
    fastUntil = 0;
    search = "";
    brainOpen = false;
    draft = null;
  });

  function button(label, click, cls = "quiet") {
    const b = el("button", cls, label);
    b.type = "button";
    b.onclick = click;
    return b;
  }

  function spinner() {
    const spin = el("span", "activity-spinner");
    spin.setAttribute("aria-hidden", "true");
    return spin;
  }

  function generating(box, label = "Generating QR code…") {
    box.setAttribute("role", "status");
    box.replaceChildren(spinner(), el("span", null, label));
  }

  function schedule(id) {
    clearTimeout(timer);
    const linked = state.offer?.state === "linked";
    if (state.warning || ["revoked", "expired", "error"].includes(state.offer?.state)) return;
    const fast = Date.now() < fastUntil || !state.chats.length;
    timer = setTimeout(() => read(id, "state"), linked ? (fast ? 800 : 6000) : 600);
  }

  async function read(id, action) {
    if (!active(id) || busy) return;
    try {
      const wasLinked = state.offer?.state === "linked";
      const next = await withArchive(await call(action));
      if (!active(id) || busy) return;
      if (!wasLinked && next.offer?.state === "linked") fastUntil = Math.max(fastUntil, Date.now() + 45_000);
      state = next;
      alert.textContent = pendingRevoke && pendingRevoke.name === state.fragment ? pendingRevoke.message : "";
      render();
    } catch (error) {
      if (!active(id)) return;
      alert.textContent = error.message;
      if (action === "start") {
        const box = inner.querySelector(".signal-code");
        const retry = button("Try again", () => {
          alert.textContent = "";
          painting = null;
          if (box) generating(box);
          return read(id, "start");
        });
        if (box) box.replaceChildren(retry);
        else alert.append(retry);
        return;
      }
    }
    if (active(id) && !busy) schedule(id);
  }

  async function refreshDirectory(control) {
    const id = visit;
    control.disabled = true;
    control.setAttribute("aria-busy", "true");
    control.textContent = "Refreshing…";
    control.prepend(spinner());
    alert.textContent = "";
    try {
      // Only the regular state poll should paint the result. A share may
      // have landed while the daemon was accepting this request.
      await api("POST", "/api/signal/refresh", {}, undefined, AbortSignal.timeout(8_000));
      if (active(id)) {
        fastUntil = Math.max(fastUntil, Date.now() + 15_000);
        if (!busy) schedule(id);
      }
    } catch (error) {
      if (active(id)) alert.textContent = error.message;
    } finally {
      control.disabled = false;
      control.removeAttribute("aria-busy");
      control.textContent = "Refresh";
    }
  }

  async function change(control, progress, action, body = {}) {
    if (busy) return;
    busy = true;
    const id = ++visit;
    clearTimeout(timer);
    alert.textContent = "";
    // Keep search, scrolling, archive navigation and closing available during a write.
    const paused = inner.querySelectorAll?.(".signal-list, .signal-fields, .provider-status button, .signal-heading button") ?? [];
    for (const field of paused) field.disabled = true;
    const label = control.textContent;
    control.disabled = true;
    control.setAttribute("aria-busy", "true");
    if (progress) {
      control.textContent = progress;
      control.prepend(spinner());
    }
    try {
      let next = action === "destination" ? await saveDestination(body) : await call(action, body);
      if (next.confirm) {
        if (!active(id) || !confirm("Stop sharing this conversation and delete its archived messages, reactions and attachments?")) return;
        next = await call(action, { ...body, confirm: true });
      }
      state = await withArchive(next);
      update(state);
      if (!active(id)) return;
      if (action === "unlink") {
        pendingRevoke = null;
        if (!next.warning) return sheet.close();
        alert.textContent = next.warning;
        inner.replaceChildren(alert, button("Done", () => sheet.close()));
        return;
      }
      if (action === "destination") draft = null;
      render();
    } catch (error) {
      if (active(id)) alert.textContent = error.message;
    } finally {
      busy = false;
      for (const field of paused) field.disabled = false;
      control.disabled = false;
      control.removeAttribute("aria-busy");
      if (progress) control.textContent = label;
      if (active(id)) schedule(id);
      else if (sheet.open && sheet.isConnected) read(visit, "state");
    }
  }

  function chatList(list, brain = false) {
    list.replaceChildren();
    for (const c of state.chats) {
      if (brain ? !c.optedIn : !c.name.toLowerCase().includes(search.toLowerCase())) continue;
      const row = el("div", "provider-agent");
      const name = el("span", "settings-agent-name", c.name);
      if (c.kind === "group") name.append(el("span", "signal-group", "Group"));
      const flip = button("", async () => {
        if (busy) return;
        const pending = el("span", "signal-pending", !state.fragment && !c.optedIn ? "Creating archive…" : "Saving…");
        pending.setAttribute("role", "status");
        pending.prepend(spinner());
        row.append(pending);
        await change(flip, "", "chat", {
          chatId: c.chatId, optedIn: brain || !c.optedIn, sendToBrain: brain && !c.sendToBrain,
        });
        pending.remove();
      }, "provider-switch");
      flip.setAttribute("aria-label", (brain ? "Sync to Brain, " : "Share ") + c.name);
      flip.setAttribute("aria-pressed", String(brain ? c.sendToBrain : c.optedIn));
      row.append(name, flip);
      list.append(row);
    }
    if (!list.children.length) list.append(el("p", "signal-hint", brain ? "Share a conversation above to sync it here." : "No matching conversations."));
  }

  function brainSettings(brains) {
    const saved = state.brain?.brain || "";
    const fold = el("details", "signal-brain");
    fold.open = brainOpen;
    fold.ontoggle = () => { brainOpen = fold.open; };
    const summary = el("summary", null, "Brain sync");
    if (saved) summary.append(el("span", null, " · " + signal.titleOf(saved)));
    fold.append(summary, el("p", "signal-hint", "Choose which shared conversations to sync to a folder in your Brain."));

    if (state.brain.paused) fold.append(el("p", "signal-hint", "Brain sync is paused in the archive."));
    const fields = el("fieldset", "signal-fields");
    const destination = el("label", null, "Destination Brain");
    const select = el("select");
    const option = (value, name) => {
      const opt = el("option", null, name);
      opt.value = value;
      select.append(opt);
    };
    option("", "Off");
    for (const f of brains) option(f.name, signal.titleOf(f.name));
    if (saved && !brains.some(f => f.name === saved)) option(saved, signal.titleOf(saved));
    select.value = draft?.brain ?? saved;
    destination.append(select);
    const folder = el("label", null, "Wiki folder");
    const wiki = el("input");
    wiki.value = draft?.wiki ?? state.brain?.wiki ?? "wiki";
    folder.append(wiki);
    const save = button("Save", () => change(save, "Saving…", "destination", select.value ? { brain: select.value, wiki: wiki.value.trim() } : { brain: null, wiki: null }));
    fields.append(destination, folder, save);
    const chats = el("fieldset", "signal-list");
    chats.setAttribute("aria-label", "Sync to Brain");
    if (saved) chatList(chats, true);
    function showFields() {
      folder.hidden = !select.value;
      save.disabled = pendingRevoke?.name !== state.fragment && select.value === saved && (!saved || wiki.value === state.brain.wiki);
      // Chat switches write immediately, so never send to an unsaved destination.
      chats.hidden = !saved || !save.disabled;
    }
    select.onchange = wiki.oninput = () => {
      draft = { brain: select.value, wiki: wiki.value };
      showFields();
    };
    showFields();
    fold.append(fields, chats);
    return fold;
  }

  function syncing(refresh) {
    const sync = el("div", "signal-sync");
    const heading = el("div", "signal-heading");
    const title = el("h4", null, "Syncing conversations…");
    title.setAttribute("role", "status");
    title.prepend(spinner());
    heading.append(title, refresh);
    sync.append(heading, el("p", "signal-hint", "Signal is loading contacts and groups from your phone. The first sync can take a few seconds."));
    const rows = el("div", "signal-skeleton");
    rows.setAttribute("aria-hidden", "true");
    for (let i = 0; i < 3; ++i) rows.append(el("div"));
    inner.append(sync, rows);
  }

  function conversations(refresh, scrollTop, brainScrollTop, wasSearching) {
    const heading = el("div", "signal-heading");
    const title = el("h4", null, "Conversations");
    title.append(el("span", null, state.chats.filter(c => c.optedIn).length + " shared"));
    heading.append(title, refresh);
    const filter = el("input", "signal-search");
    filter.type = "search";
    filter.placeholder = "Search conversations";
    filter.setAttribute("aria-label", filter.placeholder);
    filter.value = search;
    const list = el("fieldset", "signal-list");
    list.setAttribute("aria-label", "Share conversations");
    filter.oninput = () => { search = filter.value; chatList(list); };
    chatList(list);
    inner.append(heading, filter, list);
    const brains = signal.brains();
    if (state.brain && (brains.length || state.brain.brain)) inner.append(brainSettings(brains));
    list.scrollTop = scrollTop;
    const brainList = inner.querySelector?.(".signal-brain .signal-list");
    if (brainList) brainList.scrollTop = brainScrollTop;
    if (wasSearching) filter.focus();
  }

  function render() {
    update(state);
    const key = JSON.stringify(state);
    if (painting === key) return;
    painting = key;
    const focused = document.activeElement;
    const wasSearching = focused?.className === "signal-search";
    const scrollTop = inner.querySelector?.(".signal-list")?.scrollTop ?? 0;
    const brainScrollTop = inner.querySelector?.(".signal-brain .signal-list")?.scrollTop ?? 0;
    const offer = state.offer;
    const linked = offer?.state === "linked";
    inner.replaceChildren(alert);
    const disconnect = event => {
      if (confirm("Disconnect Signal and delete the private archive’s chats? Remove Finite Signal from Linked Devices on your phone too.")) return change(event.currentTarget, "Disconnecting…", "unlink");
    };
    if (offer?.state === "revoked") {
      inner.append(el("p", null, offer.message || "This device was removed from Signal."),
        button("Reconnect", event => change(event.currentTarget, "Reconnecting…", "reconnect")), button("Disconnect", disconnect));
      return;
    }
    if (!linked) {
      inner.append(el("p", "provider-about", "Link Signal so your agent can read only the chats you choose. It can never send messages as you."));
      const box = el("div", "signal-code");
      if (offer?.state === "qr" && offer.qr) box.append(signalQr(offer.qr, "Scan this QR code with Signal"));
      else if (offer?.state === "linking") generating(box, "Linking your Signal account…");
      else if (["expired", "error"].includes(offer?.state)) {
        box.append(el("span", null, offer.message || "The QR code expired."), button("Try again", () => {
          painting = null;
          generating(box);
          return read(visit, "start");
        }));
      } else generating(box);
      const steps = el("ol", "signal-steps");
      for (const step of ["Open Signal settings on your phone.", "Tap Linked Devices, then Link New Device.", "Scan the code and confirm on your phone."]) steps.append(el("li", null, step));
      inner.append(box, steps);
      return;
    }
    const status = el("div", "provider-status");
    const off = button("Disconnect", disconnect);
    off.dataset.action = "disconnect";
    status.append(el("span", "provider-light on"), el("span", "provider-status-text", "Connected" + (state.accountHint ? " · •••• " + state.accountHint : "")), off);
    inner.append(status, el("p", "signal-hint", "Your agents can read shared conversations in your private archive."));
    if (state.archiveError) inner.append(el("p", "signal-error", "Couldn’t read Brain settings. " + state.archiveError));
    const refresh = button("Refresh", () => refreshDirectory(refresh));
    if (state.chats.length) conversations(refresh, scrollTop, brainScrollTop, wasSearching);
    else syncing(refresh);
    if (state.fragment) inner.append(el("p", "signal-hint", "Stopping sync, changing the destination or removing a conversation leaves files already delivered to your Brain in place."), button("Open archive", () => {
      sheet.close();
      signal.openArchive(state.fragment);
    }, "quiet signal-archive"));
  }

  return async () => {
    const id = ++visit;
    alert.textContent = "";
    render();
    await warming;
    if (active(id)) await read(id, state.offer ? "state" : "start");
  };
}
