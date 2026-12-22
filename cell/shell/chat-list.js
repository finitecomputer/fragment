import { avatar } from "./agent-identity.js";
import { icon } from "./icons.js";
import { ownRow, holdsView } from "./making.js";

// Newest first, with a newly made chat (no preview yet) before older ones.
export const newestChat = (a, b) => (b.previewAt ?? Infinity) - (a.previewAt ?? Infinity) || (a.name < b.name ? -1 : 1);
// A section's order: the person's pinned chats first, then the rest, the
// newest first (Paul, 2026-10-31). Pinned ones go by their titles as the
// rows say them (`title`), so they hold their places as messages come
// (FIN-722); two of one title, by name.
export const sectionOrder = (title) => (a, b) =>
  Number(!!b.pinned) - Number(!!a.pinned) ||
  (a.pinned ? title(a).localeCompare(title(b), undefined, { sensitivity: "base", numeric: true }) || (a.name < b.name ? -1 : 1) : newestChat(a, b));
// The sidebar's agents (Paul, 2026-11-07: ordering them is a sidebar
// matter, nothing deeper): the ones the person pinned first, then the rest,
// each in their computer's order (`mine`'s; the sort keeps it). Pinned is
// their own view of the agent's fragment, as a chat's is (`PUT …/pinned`),
// so every device of theirs reads the one order; their main agent stays the
// computer's first wherever it is drawn.
export const pinnedAgentsFirst = (mine, pinned) => [...mine].sort((a, b) => Number(pinned(b.fragment)) - Number(pinned(a.fragment)));
// What a section shows of its chats (in `sectionOrder`'s, by `title`):
// all of them unfolded; else its first `max`, every pinned one (FIN-722),
// the open one wherever it is, and each whose row says what its agent is
// doing (`busy`, names: waiting for them or working), so none is folded
// under More (Paul, 2026-11-02). `more`: whether folding leaves any out
// (More, Less).
export function sectionShown(list, { unfolded = false, current = null, max = 5, busy = new Set(), title = (f) => f.title ?? "" } = {}) {
  const sorted = [...list].sort(sectionOrder(title));
  const folded = sorted.filter((f, i) => i < max || f.pinned || f.name === current || busy.has(f.name));
  return { shown: unfolded ? sorted : folded, more: folded.length < sorted.length };
}

// What a chat's row says its agent is doing there (Paul, 2026-10-31): what
// its agents of theirs are doing in it (`doing`, the most pressing first),
// else whom it waits on (`waits`: a thread asked from it, still out, its own
// turn over: threads.js `waitingOn`), else nothing (null). Its row says it
// and its section never folds it away (`sectionShown`'s `busy`), both from
// this one answer, so they cannot disagree (Codex on #977).
export function rowStatus(doing, waits) {
  if (doing.length) return { doing: doing[0], seen: doing };
  return waits ? { waits, seen: [] } : null;
}

// Whom the ways to ask for an app ask (the desktop's, the dock's Add's),
// as their words name it (Paul, 2026-10-31: an agent's chosen name, every
// surface): a prompt goes into the open chat when it is the person's own
// (shell.js `promptChat`), so that chat's agent of theirs, the lead first;
// else their main agent's chat, so their main agent.
export function askedAgentOf({ open, own, agentsOf, mine, main }) {
  if (open?.kind !== "chat" || !own(open)) return main;
  return agentsOf(open.name).map((id) => mine.find((a) => a.identity === id)).find(Boolean) ?? main;
}

// The sections a device keeps unfolded (More), as its storage holds them:
// their keys, at most FOLDS_MAX; anything else is none.
export const FOLDS_MAX = 64;
export const foldsOf = (saved) => new Set(Array.isArray(saved) ? saved.filter((k) => typeof k === "string" && k.length <= 256).slice(-FOLDS_MAX) : []);

export function createChatList({ api, ui, data, selection, menus, navigation, listLive, load, store }) {
  const { $, el, patch, agentFace, notice } = ui;
  const { byName, own, chats, shown, titleOf, chatTitle, homeMark, isGroup, agentOfChat, agentsOf, agents, allFragments, computerFor, isGuest, personId, isThread, waitingOn, renderThreads, offers, firstAgentOffer } = data;
  // `onScreen`: the chat whose row is active (making.js `shownChat`);
  // `reading`: the chat whose messages are on screen (`readChat`), the one
  // alone marked seen and counted nothing unread (a chat being made's room
  // shows none)
  const { current, page, getFrame, making, onScreen, reading } = selection;
  const { menu, menuEdge, menuOwner, openMenu, closeMenu, shareItem, archiveItem, pinItem, micItem, deleteItems } = menus;
  const { newChat, rename, openChat, openApp, openScreen, leaveSidebar, seg } = navigation;
  // ---- chats: one flat list, newest first, the open one in the middle column ----
  function renderHeading() {
    // a chat its New chat is making, its room shown (making.js): its
    // title, nothing to do with it yet
    const m = holdsView(making()) ? making() : null;
    const open = !!m || (current() && byName(current()) && !page());
    // the session archive is read here, never a chat to add to or share
    const archive = !m && byName(current())?.kind === "sessions";
    $("chat-heading").hidden = !open;
    $("page-title").hidden = !page() || !!m;
    $("page-title").textContent = page() ?? "";
    $("new-chat").hidden = !!m || !open || archive || isGuest() || !primaryAgent()?.identity;
    $("chat-options").hidden = !!m || !open || archive;
    if (!open) return;
    if (m) {
      $("chat-title").textContent = m.title;
      $("chat-title").title = m.title;
      return;
    }
    const title = chatTitle(current());
    $("chat-title").textContent = title;
    $("chat-title").title = title;
    const frame = getFrame(current());
    if (frame) frame.setAttribute("aria-label", title);
  }
  // A chat's unread, as its row shows them: none on the open one (it is
  // being seen), and past the count's bound "99+" (the list counts at most
  // UNREAD_MAX: proto's `LISTED_UNREAD_MAX`, held to it by a host test,
  // xtask/src/guards.rs `the_shell_copies_its_limits`).
  const UNREAD_MAX = 100;
  function unreadMark(f) {
    const n = f.name === reading() ? 0 : f.unread ?? 0;
    if (!n) return [];
    const b = el("span", "unread", n >= UNREAD_MAX ? "99+" : String(n));
    b.setAttribute("aria-label", n >= UNREAD_MAX ? "More than 99 unread" : `${n} unread`);
    return [b];
  }
  // The person's agents: those of their computer's that are theirs, in the
  // order it took them (its view's order).
  const ownAgents = () => [...agents().values()].filter((a) => byName(a.fragment)?.role === "owner");
  // Their main agent (Paul, 2026-10-30: several agents, one of them main):
  // their first, the one the first run makes (`defaultAgent`), or, before
  // their computer took one, their agent fragment. New chats are with it
  // unless the person picks another agent's New chat; the sidebar shows it
  // first, and each of their other agents on a row of its own below it.
  // `at`: of the agent fragments it names alone (a home's first run: its own).
  function primaryAgent(at = () => true) {
    const first = ownAgents().find((a) => at(a.fragment));
    if (first) return { fragment: first.fragment, identity: first.identity };
    const f = allFragments().find((x) => x.kind === "agent" && own(x) && at(x.name));
    return f ? { fragment: f.name, identity: null } : null;
  }
  // What the person's agents are doing, from their chats' rows in the list
  // (docs/api.md, "Listed records"): each agent's newest record of a turn's
  // kind on a chat's `work` (docs/chat-records.md), which the shell reads as
  // the chat's page reads a turn. Started, a step, or a card answered is
  // working (a card closed any other way starts nothing: nothing); a card
  // open waits for the person (its owner answers its cards); a question
  // waits on whoever it asks (`asks`); an end is nothing. A message waiting
  // for its turn has no record yet, so queued is not said.
  // Working and waiting on someone else are none while their computer is
  // not awake (its turns stop with it); a card open still waits for them,
  // as it outlives its turn and its computer (docs/bridge.md, "A card
  // outlives its turn"). None while this page's list socket is shut (it
  // would not hear the change), and none past the bridge's own bound on a
  // turn that says nothing (15 minutes; a turn waiting on someone waits as
  // long as a card, an hour), each a minute more for the list's own lag.
  // Those three are copies, named as their sources name them (proto's
  // limits; images/bridge/src/limits.rs), each held to its source by a host
  // test (xtask/src/guards.rs, `the_shell_copies_its_limits`).
  // The list's turn kinds are the chat's records (docs/chat-records.md):
  // the shell reads them as the bridge writes them. A listed field's
  // value is any text an agent wrote (up to 128 characters): `asks` and
  // `outcome` are only compared here, never shown; what is shown is these
  // words and the chat's title, as text (`el`'s textContent), never markup.
  const DOING_SAYS = { you: "Waiting for you", waiting: "Waiting", working: "Working" };
  const DOING_ORDER = Object.keys(DOING_SAYS);
  const DOING_OF_KIND = { "turn.start": "working", "turn.step": "working", "turn.prompt.closed": "working", "turn.prompt": "you", "turn.asked": "asked" };
  const LISTED_FRESH_MS = 60_000;
  const TURN_IDLE_MS_MAX = 15 * 60_000;
  const PROMPT_TTL_MS_DEFAULT = 60 * 60_000;
  const DOING_QUIET_MS = { working: TURN_IDLE_MS_MAX + LISTED_FRESH_MS, waiting: PROMPT_TTL_MS_DEFAULT + LISTED_FRESH_MS };
  // the list socket (`watchList`, below): declared here, as the sidebar reads it

  // The most pressing first (waiting for the person, then on someone, then
  // working), the newest first within each.
  const pressing = (x, y) => DOING_ORDER.indexOf(x.doing) - DOING_ORDER.indexOf(y.doing) || y.at - x.at;
  // What agents `who` (identities) are doing in chat `f`, the most pressing
  // first, each with when it stops counting (`until`).
  function doingIn(f, who) {
    if (!who.length || !listLive()) return [];
    // each agent's own computer's word (a computer per agent: FIN-1223)
    const awake = (id) => computerFor(agents().get(id)?.fragment)?.phase === "awake";
    const now = Date.now();
    const out = [];
    for (const r of f.listed ?? []) {
      const kind = r.channel === "work" && who.includes(r.principal) ? DOING_OF_KIND[r.kind] : undefined;
      if (!kind) continue;
      if (r.kind === "turn.prompt.closed" && r.fields?.outcome !== "answered") continue;
      if (!awake(r.principal) && r.kind !== "turn.prompt") continue;
      const doing = kind === "asked" ? (r.fields?.asks === personId() ? "you" : "waiting") : kind;
      const until = r.at + DOING_QUIET_MS[doing === "working" ? "working" : "waiting"];
      if (until > now) out.push({ chat: f.name, doing, at: r.at, until });
    }
    return out.sort(pressing);
  }
  // The sidebar says it again as the first of what it shows stops counting.
  let doingTimer = 0;
  function doingAgain(doing) {
    clearTimeout(doingTimer);
    const next = Math.min(...doing.map((x) => x.until));
    if (Number.isFinite(next)) doingTimer = setTimeout(renderChats, Math.max(1000, next - Date.now()));
  }
  // How long ago a chat's newest message was said, as its row says it: now,
  // minutes, hours, days within the week, else its date; with how long until
  // that says something else.
  function ago(at, now) {
    const ms = Math.max(0, now - at);
    const steps = [[60_000, null], [3_600_000, 60_000, "m"], [86_400_000, 3_600_000, "h"], [7 * 86_400_000, 86_400_000, "d"]];
    for (const [under, unit, suffix] of steps) {
      if (ms >= under) continue;
      if (!unit) return ["now", under - ms];
      const n = Math.floor(ms / unit);
      return [`${n}${suffix}`, (n + 1) * unit - ms];
    }
    const d = new Date(at);
    return [d.toLocaleDateString([], { month: "short", day: "numeric", ...(d.getFullYear() === new Date(now).getFullYear() ? {} : { year: "numeric" }) }), Infinity];
  }
  // The sidebar is drawn again as the first row's time says something else.
  let agoTimer = 0;
  function agoAgain(next) {
    clearTimeout(agoTimer);
    if (Number.isFinite(next)) agoTimer = setTimeout(renderChats, Math.max(1000, next));
  }
  // A chat's row (Paul, 2026-10-31): its name, and how long ago its newest
  // message was said; under it what its agent is doing there, while it is,
  // else whom it waits on (a thread asked from here: threads.js), else that
  // message's first line; none of these, its name alone. Its section names
  // its agent. Its ⋯ (in the time's place on hover, always on touch) pins,
  // renames, archives or deletes it (`deleteItems`: where it is theirs to).
  function chatRow(f, status, now) {
    const active = f.name === onScreen();
    const row = el("div", `row chat-row${active ? " active" : ""}`);
    row.dataset.key = `chat:${f.name}`;
    const open = el("button", "chat-open");
    open.type = "button";
    open.setAttribute("aria-current", active ? "page" : "false");
    open.onclick = () => { openChat(f.name); leaveSidebar(); };
    const line = el("span", "chat-line");
    line.append(el("span", "label", chatTitle(f.name)), ...homeMark(f));
    if (f.pinned) {
      const pin = el("span", "pin-mark");
      pin.title = "Pinned";
      pin.append(icon("pin"));
      line.append(pin);
    }
    let next = Infinity;
    if (f.previewAt) {
      const [said, until] = ago(f.previewAt, now);
      const t = el("time", null, said);
      t.dateTime = new Date(f.previewAt).toISOString();
      line.append(t);
      next = until;
    }
    const sub = el("span", "chat-sub");
    const { doing, waits } = status ?? {};
    if (doing) sub.append(el("span", `agent-doing ${doing.doing}`, DOING_SAYS[doing.doing]));
    else if (waits) sub.append(el("span", "agent-doing waiting", `Waiting on ${titleOf(waits.fragment)}`));
    else if (f.preview) sub.append(el("span", "chat-preview", f.preview));
    sub.append(...unreadMark(f));
    // nothing said in it yet (a chat continued, its history alone): one line
    open.append(line, ...(sub.childElementCount ? [sub] : []));
    const more = el("button", "row-more", "⋯");
    more.type = "button";
    more.title = "Chat options";
    more.setAttribute("aria-label", `${chatTitle(f.name)}: chat options`);
    more.setAttribute("aria-haspopup", "menu");
    more.setAttribute("aria-controls", "menu");
    const shownMore = $("chats").querySelector(`[data-key="${CSS.escape(row.dataset.key)}"] .row-more`);
    more.setAttribute("aria-expanded", String(!!shownMore && menuOwner()?.button === shownMore));
    more.onclick = () => openMenu(more, [pinItem(f.name), { icon: "rename", text: "Rename…", onClick: () => rename(f.name) }, ...micItem(f.name), archiveItem(f.name), ...deleteItems(f.name)]);
    row.append(open, more);
    return [row, next];
  }
  // Whom the launcher's new chat is with unless the person picks another
  // (Paul, 2026-10-30): the open chat's agent (a group's lead) when it is one
  // of theirs, else their main agent.
  function newChatAgent() {
    const mine = ownAgents();
    const open = current() && !page() ? agentsOf(current()).map((id) => mine.find((a) => a.identity === id)).find(Boolean) : null;
    return open ?? primaryAgent();
  }
  // The launcher's key, as the person's keyboard names it.
  const LAUNCHER_KEY = /Mac|iPhone|iPad|iPod/.test(navigator.userAgentData?.platform ?? navigator.platform ?? "") ? "⌘K" : "Ctrl K";
  // An agent's hero (Paul, 2026-10-31: the sidebar is a section per agent,
  // each headed by the original pill): its face and its name. What it is
  // doing is said on its chats' rows alone, never here too (Paul,
  // 2026-11-02), each such row shown however many its section folds
  // (`sectionShown`'s `busy`). It opens its agent's menu, attached below
  // it; at its end, a new chat with its agent, as the iOS sidebar's
  // (Paul, 2026-11-24, FIN-722). Drawn again, it keeps the edge its pointer
  // lit and whether its menu is open, so it stays the same node unless what
  // it shows changed.
  function hero(agent) {
    const name = titleOf(agent.fragment);
    const row = el("div", "row agent-hero");
    row.dataset.key = `agent:${agent.fragment}`;
    const was = $("chats").querySelector(`[data-key="${CSS.escape(row.dataset.key)}"]`);
    // copied by the CSSOM: the page's CSP refuses a style attribute set
    // from a string (`style-src` has no 'unsafe-inline')
    for (const prop of was?.style ?? []) row.style.setProperty(prop, was.style.getPropertyValue(prop));
    const open = el("button", "agent-hero-open");
    open.type = "button";
    open.setAttribute("aria-label", `${name}: its menu`);
    open.setAttribute("aria-haspopup", "menu");
    open.setAttribute("aria-controls", "menu");
    const wasOpen = was?.querySelector(":scope > .agent-hero-open");
    open.setAttribute("aria-expanded", String(!!wasOpen && menuOwner()?.button === wasOpen));
    const face = el("span", "agent-hero-face");
    face.append(avatar(agentFace(agent.fragment, agent.identity), "small"));
    const named = el("span", "agent-hero-named");
    named.append(el("strong", "title", name));
    open.append(face, named);
    // pinned to the top (`pinnedAgentsFirst`), marked as a pinned chat is
    if (byName(agent.fragment)?.pinned) {
      const pin = el("span", "pin-mark");
      pin.title = "Pinned";
      pin.append(icon("pin"));
      open.append(pin);
    }
    // its agent as it is when pressed: a hero kept from an earlier drawing
    // (the same node) may have been drawn before its computer was read
    open.onclick = () => openAgentMenu(agentNow(agent.fragment), open);
    row.append(open);
    // its New chat, as its menu's: once their computer has the agent
    if (agent.identity && !isGuest()) {
      const add = el("button", "agent-new-chat");
      add.type = "button";
      add.title = `New chat with ${name}`;
      add.setAttribute("aria-label", `New chat with ${name}`);
      add.append(icon("newChat"));
      add.onclick = () => { newChat(agent.identity); leaveSidebar(); };
      row.append(add);
    }
    return row;
  }
  // An agent of theirs by its fragment, as the list and their computer say
  // now: its identity once their computer has it.
  const agentNow = (fragment) => ownAgents().find((a) => a.fragment === fragment) ?? (primaryAgent()?.fragment === fragment ? primaryAgent() : { fragment, identity: null });
  // An agent's menu: where it is doing something (each chat opens; read as
  // it opens, not from when its hero was drawn), a new chat with it, its
  // name, its Pin to top where pinning moves it (an agent already as high
  // as a pin would put it has none: FIN-722; pinned, its Unpin), and its profile and its screen
  // where its runtime offers them (`offers`: agent-runtimes.js). Its hero
  // is first scrolled up enough for the menu to hang below it in the
  // window, as far as the list scrolls.
  const DOING_LISTED = 5;
  function openAgentMenu(agent, trigger) {
    const doing = agent.identity ? chats().flatMap((f) => doingIn(f, [agent.identity])).sort(pressing).slice(0, DOING_LISTED) : [];
    // where it is drawn now, and where it would be pinned
    const pinned = (name) => !!byName(name)?.pinned;
    const at = (pin) => pinnedAgentsFirst(ownAgents(), pin).findIndex((a) => a.fragment === agent.fragment);
    const pins = !!byName(agent.fragment) && (pinned(agent.fragment) || at(pinned) !== at((name) => name === agent.fragment || pinned(name)));
    const items = [
      ...doing.map((x) => ({ icon: "agent", text: `${DOING_SAYS[x.doing]} in ${titleOf(x.chat)}`, onClick: () => { openChat(x.chat); leaveSidebar(); } })),
      ...(agent.identity && !isGuest() ? [{ icon: "newChat", text: "New chat", onClick: () => { newChat(agent.identity); leaveSidebar(); } }] : []),
      { icon: "rename", text: "Rename…", onClick: () => rename(agent.fragment) },
      ...(pins ? [pinItem(agent.fragment, "Pin to top")] : []),
      ...(offers(agent.fragment, "profile") ? [{ icon: "agent", text: "Its profile", onClick: () => openApp(agent.fragment) }] : []),
      ...(computerFor(agent.fragment) && offers(agent.fragment, "screen") ? [{ icon: "screen", text: "Its screen", onClick: () => openScreen(agent.fragment) }] : []),
    ];
    const nav = $("chats");
    const short = items.length * 34 + 16 - (innerHeight - (trigger.closest(".agent-hero") ?? trigger).getBoundingClientRect().bottom - 8);
    const room = Math.min(short, nav.scrollHeight - nav.clientHeight - nav.scrollTop);
    if (room > 0 && menuOwner()?.button !== trigger) {
      scrolledForMenu = true;
      nav.scrollTop += room;
    }
    openMenu(trigger, items);
  }
  // A hero's menu hangs from it where it was: the list scrolled by the
  // person (not for the menu's room, above), it closes.
  let scrolledForMenu = false;
  $("chats").addEventListener("scroll", () => {
    if (scrolledForMenu) scrolledForMenu = false;
    else if (menuOwner()?.button.closest(".agent-hero")) closeMenu(true);
  }, { passive: true });
  // A section's chats (`sectionShown`): its first five, its pinned ones
  // first, the open one wherever it is, and each whose row says what its
  // agent is doing (`busy`); then More, which shows the rest, and Less,
  // which folds them again. Which are unfolded is kept on this device
  // (FIN-722: whoever keeps a section open keeps it open), the newest
  // FOLDS_MAX, each by `fold`: an agent's by its fragment, which it has
  // before and after their computer is read. A press changes its own
  // section in what is stored now, so another tab's presses stay. Storage
  // is a convenience (`store`'s reads and writes never throw), so without
  // it a section starts folded.
  const FOLDS = "finite.sidebar.unfolded.v1";
  let unfolded = foldsOf(store.get(FOLDS, []));
  function foldAgain(fold, open) {
    unfolded = foldsOf(store.get(FOLDS, [...unfolded]));
    unfolded.delete(fold);
    if (open) unfolded.add(fold);
    unfolded = foldsOf([...unfolded]);
    store.set(FOLDS, [...unfolded]);
    renderChats();
  }
  function sectionRows(key, list, rowOf, busy, fold = key) {
    const open = unfolded.has(fold);
    const { shown, more: many } = sectionShown(list, { unfolded: open, current: onScreen(), busy, title: (f) => chatTitle(f.name) });
    const rows = shown.map(rowOf);
    if (many) {
      const more = el("button", "row more-row", open ? "Less" : "More");
      more.type = "button";
      more.dataset.key = `more:${key}`;
      more.setAttribute("aria-expanded", String(open));
      more.onclick = () => foldAgain(fold, !open);
      rows.push(more);
    }
    return rows;
  }
  // The sidebar's chats, a section per agent of the person's (Paul,
  // 2026-10-31): the ones they pinned first, then their main agent, then
  // the others as their computer took them (`pinnedAgentsFirst`), an order
  // nothing but they reshuffle; each its hero, then its chats
  // (a chat goes under its lead agent, else the first of theirs in it, else
  // their main agent), the newest first. Chats someone else shared with them
  // are the last section, Shared. Before their computer is read, their main
  // agent's fragment heads theirs.
  function renderChats() {
    // the launcher: a guest's searches; a seat's also starts a chat
    const launcherLabel = isGuest() ? "Search chats and apps" : "Search or start a new chat";
    $("launcher-key").textContent = LAUNCHER_KEY;
    for (const id of ["sidebar-new-chat", "new-chat"]) {
      $(id).title = `${launcherLabel} (${LAUNCHER_KEY})`;
      $(id).dataset.tooltip = `${launcherLabel} (${LAUNCHER_KEY})`;
      $(id).setAttribute("aria-label", launcherLabel);
    }
    const mine = pinnedAgentsFirst(ownAgents(), (name) => !!byName(name)?.pinned);
    const ids = new Map(mine.map((a) => [a.identity, a]));
    const sections = new Map(mine.map((a) => [a.identity, { agent: a, chats: [] }]));
    const main = primaryAgent();
    if (!mine.length && main) sections.set(main.fragment, { agent: main, chats: [] });
    const first = sections.keys().next().value;
    const loose = [], shared = [];
    // a delegation thread's chat is no chat of the list: its line, over the
    // chat it was asked from, opens it (threads.js)
    for (const f of shown(chats()).filter((x) => !isThread(x)).sort(newestChat)) {
      if (!own(f)) shared.push(f);
      else {
        // a chat with none of their agents in it (yet) is under none of
        // them: never filed under the first while its agent joins (Paul,
        // 2026-11-04); before their computer is read, all are the main agent's
        const lead = agentsOf(f.name).find((id) => ids.has(id)) ?? (mine.length ? undefined : first);
        if (lead === undefined) loose.push(f);
        else sections.get(lead).chats.push(f);
      }
    }
    const seen = [];
    const now = Date.now();
    let next = Infinity;
    // what each listed chat's row says, its row and its section's fold both from it
    const statuses = new Map([...sections.values()].flatMap((x) => x.chats).concat(loose, shared).map((f) => [f.name, rowStatus(doingIn(f, agentsOf(f.name).filter((id) => ids.has(id))), waitingOn(f.name))]));
    const busy = new Set([...statuses].filter(([, st]) => st).map(([name]) => name));
    const rowOf = (f) => {
      const status = statuses.get(f.name) ?? null;
      seen.push(...(status?.seen ?? []));
      const [row, until] = chatRow(f, status, now);
      next = Math.min(next, until);
      return row;
    };
    // the chat its agent's New chat is making, at once under it (open while
    // its room is shown), until the list has it (making.js)
    const makingRow = (key) => {
      const m = making();
      if (!ownRow(m, (name) => !!byName(name)) || m.agent !== key) return [];
      const active = holdsView(m);
      const row = el("div", `row chat-row${active ? " active" : ""} making`);
      row.dataset.key = `making:${m.agent}`;
      const open = el("button", "chat-open");
      open.type = "button";
      open.disabled = true;
      open.setAttribute("aria-current", active ? "page" : "false");
      const line = el("span", "chat-line");
      line.append(el("span", "label", m.title));
      // one line, as the chat it makes is with nothing said in it yet (`chatRow`)
      open.append(line);
      row.append(open);
      return [row];
    };
    const rows = [];
    for (const [key, { agent, chats: list }] of sections) rows.push(hero(agent), ...makingRow(key), ...sectionRows(key, list, rowOf, busy, `agent:${agent.fragment}`));
    rows.push(...sectionRows("own", loose, rowOf, busy));
    if (shared.length) {
      const head = el("div", "section-head", "Shared");
      head.dataset.key = "head:shared";
      rows.push(head, ...sectionRows("shared", shared, rowOf, busy));
    }
    if (!rows.some((r) => r.dataset.key.startsWith("chat:"))) {
      const empty = el("div", "empty-row", chats().length ? "Every chat is archived" : isGuest() ? "Chats shared with you show here" : "Your chats will appear here");
      // a seat with no chats, away from the page that makes its first agent
      empty.append(...firstAgentOffer("quiet first-agent-offer"));
      rows.push(empty);
    }
    doingAgain(seen);
    agoAgain(next);
    patch($("chats"), rows);
    renderThreads();
  }

  // Match the chat composer's edge reflection, including its 64px falloff.
  // The pointer's reflection on the launcher's button and each agent's hero,
  // as the chat composer's (its 64px falloff): each frame the pointer moved,
  // every box read, then only their custom properties written (no list
  // drawn, no read after a write). A hero whose menu is open lights the
  // menu's edge in its place, over the hero and its menu.
  const sidebarHoverPointer = matchMedia("(hover: hover) and (pointer: fine)");
  let sidebarEdgeFrame = 0;
  let sidebarEdgePointer = null;
  const sidebarEdgeControls = () => $("sidebar").querySelectorAll(".agent-hero, .sidebar-new-chat");
  const expandedEdge = (control) => !!control.querySelector(':scope > .agent-hero-open[aria-expanded="true"]') && !menu.hidden && menu.classList.contains("agent-menu");
  // whether it is lit is its own style's, so a hero drawn again with the
  // edge it kept (`hero`) goes dark as the pointer leaves
  function lightEdge(surface, x, y, light) {
    if (!light && !Number(surface.style.getPropertyValue("--edge-light"))) return;
    surface.style.setProperty("--edge-x", `${x}px`);
    surface.style.setProperty("--edge-y", `${y}px`);
    surface.style.setProperty("--edge-light", String(light));
  }
  function clearSidebarEdge() {
    cancelAnimationFrame(sidebarEdgeFrame);
    sidebarEdgeFrame = 0;
    for (const surface of [...sidebarEdgeControls(), menuEdge]) lightEdge(surface, 0, 0, 0);
  }
  function updateSidebarEdge() {
    if (!sidebarEdgePointer || !sidebarHoverPointer.matches) return;
    const controls = [...sidebarEdgeControls()];
    const menuBottom = controls.some(expandedEdge) ? menu.getBoundingClientRect().bottom : 0;
    const boxes = controls.map((control) => {
      const r = control.getBoundingClientRect();
      const open = expandedEdge(control);
      return { surface: open ? menuEdge : control, left: r.left, top: r.top, width: r.width, height: open ? menuBottom - r.top : r.height, radius: open ? 24 : Math.min(r.width, r.height) / 2 };
    });
    for (const { surface, left, top, width, height, radius } of boxes) {
      const x = sidebarEdgePointer.x - left, y = sidebarEdgePointer.y - top;
      const qx = Math.abs(x - width / 2) - width / 2 + radius;
      const qy = Math.abs(y - height / 2) - height / 2 + radius;
      const distance = Math.max(0, Math.hypot(Math.max(qx, 0), Math.max(qy, 0)) + Math.min(Math.max(qx, qy), 0) - radius);
      const proximity = Math.max(0, 1 - distance / 64);
      lightEdge(surface, x, y, proximity * proximity);
    }
  }
  document.addEventListener("pointermove", event => {
    if (!sidebarHoverPointer.matches || event.pointerType === "touch") return;
    sidebarEdgePointer = { x: event.clientX, y: event.clientY };
    if (sidebarEdgeFrame) return;
    sidebarEdgeFrame = requestAnimationFrame(() => {
      sidebarEdgeFrame = 0;
      updateSidebarEdge();
    });
  });
  document.addEventListener("pointerleave", clearSidebarEdge);
  sidebarHoverPointer.addEventListener("change", clearSidebarEdge);
  addEventListener("blur", clearSidebarEdge);
  // The open chat, on screen, is seen (`PUT /api/fragments/{name}/seen`): its
  // row counts nothing unread, here and in the person's other tabs and
  // devices (their list tells them). Asked again whenever the list counts
  // more on it (a reply that came while it was open), never while this page
  // is hidden; one ask at a time.
  let marking = null;
  function markSeen() {
    const f = byName(reading());
    if (!f || document.hidden || !f.unread || marking === f.name) return;
    marking = f.name;
    api("PUT", `/api/fragments/${seg(f.name)}/seen`)
      .then(() => {
        f.unread = 0;
        renderChats();
      })
      .catch(() => {})
      .finally(() => { marking = null; });
  }
  document.addEventListener("visibilitychange", markSeen);
  // The open chat's ⋯: its name, its pin (FIN-722), its people, its agents'
  // profiles and screens, archiving, and deleting where it is theirs to
  // (`deleteItems`). New chats are the launcher's, with the person's main
  // agent (`primaryAgent`), whichever chat is open, and each agent's
  // menu's, with that agent.
  $("chat-options").onclick = () => openChatMenu(current(), $("chat-options"));
  function openChatMenu(name, trigger) {
    const group = isGroup(name);
    const agent = agentOfChat(name);
    // a group's agents each have a profile; a direct chat's agent has one
    // (each where its runtime offers one: `offers`)
    const profiles = group
      ? agentsOf(name).map((id) => agents().get(id)?.fragment).filter((a) => a && offers(a, "profile")).map((a) => ({ icon: "agent", text: `${titleOf(a)}'s profile`, onClick: () => openApp(a) }))
      : agent && offers(agent, "profile") ? [{ icon: "agent", text: "Its profile", onClick: () => openApp(agent) }] : [];
    // each agent's own desktop: a group's agents each have one to pick from
    const screens = group
      ? agentsOf(name).map((id) => agents().get(id)?.fragment).filter((a) => a && computerFor(a) && offers(a, "screen")).map((a) => ({ icon: "screen", text: `${titleOf(a)}'s screen`, onClick: () => openScreen(a) }))
      : agent && computerFor(agent) && offers(agent, "screen") ? [{ icon: "screen", text: "Its screen", onClick: () => openScreen(agent) }] : [];
    openMenu(trigger, [
      { icon: "rename", text: "Rename…", onClick: () => rename(name) },
      pinItem(name),
      shareItem(name),
      ...profiles,
      ...screens,
      ...micItem(name),
      archiveItem(name),
      ...deleteItems(name),
    ]);
  }
  const askedAgent = () => askedAgentOf({ open: current() && !page() ? byName(current()) : null, own, agentsOf, mine: ownAgents(), main: primaryAgent() });
  // What agent `identity` is doing in any chat of theirs (`doingIn`); not
  // known (null) while the list is not live
  const doingOf = (identity) => (listLive() ? chats().flatMap((f) => doingIn(f, [identity])) : null);
  return { renderHeading, renderChats, primaryAgent, newChatAgent, askedAgent, ownAgents, markSeen, edgeAgain: updateSidebarEdge, doingOf };
}
