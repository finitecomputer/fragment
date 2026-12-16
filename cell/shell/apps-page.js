// The Apps page (`/apps`) and the Brains page (`/brains`): every fragment
// in the person's list but their chats, agents and skills (apps, brains, a
// kind this page does not know), and any that reaches their accounts (a
// connector's chat), each on its shelf (`shelfOf`: a brain on Brains, the
// rest on Apps), with what they may change of it here, as the server says
// it is:
// - Dock: whether their own dock shows it (`PUT /api/fragments/{name}/dock`),
//   an app's or a brain's; the switch moves only once the list says so. A
//   brain on its own page is on the dock all the same until taken off.
// - New preview: its card shot again (`POST /api/f/{name}/card`), an
//   editor's; "Taking a new preview…" until the shot's report comes
//   (status's `page.at`), then the card read again.
// - Appearance: the inline icon editor (app-icon.js) and preview controls.
// - Who has access (`GET /api/access`, the owner's), and inline Sharing
//   (the owner's) or People (a member's), the platform's sharing view.
// - A display name edited inline, and the owner's optional public address.
// - Reaches (FIN-291; Paul, 2026-11-01), only on one that reaches their
//   accounts: the keys it holds, by name and the hosts each may go to
//   (never a value), with Remove; the agent it speaks to when it is a
//   connector's door (`/api/f/{name}/door`), with Unlink; their own agents
//   in it. Such an app has no share link and is not public for now: the
//   cell refuses them, and its share sheet (its Sharing here) says so, and
//   that the people added can use its keys (reach.rs, share.rs).
// - Archive (`PUT /api/fragments/{name}/archived`): their own view, any
//   role's; archived ones are folded at the end, each with Unarchive. Either
//   moves the row only once the list says so.
// - Delete (`DELETE /api/f/{name}`), the owner's alone: asked once more,
//   with its name typed back, saying what goes; the row leaves once the
//   list says it is gone (Paul, 2026-11-17).
//
// Its rows are on two tabs, Made by me (they own it: they control who is
// in it, and may delete it) and Shared with me (someone else owns it, each
// row saying what they may do in it: Can edit, Can view), the second with
// filters by that (`accessView`). The tabs show only when something is
// shared with them; until then the page is theirs alone, as before
// (Austin, 2026-11-22: the five layouts' second).
//
// The shell owns the page's place and its helpers (`h`): `api`, `el`,
// `icon`, `named`, `titleOf`, `art` (an app's icon, as the dock draws it),
// `retitle`, `originOf`, `openApp`, `reload` (the list again) and `state`.

import { activity } from "./activity.js";
import { createIconEditor } from "./app-icon.js";
import { EMBEDDED } from "./embedded.js";

// what a role lets them do, said beside one shared with them
const ROLE = { public: "Can view", viewer: "Can view", editor: "Can edit", owner: "Owner" };
const GENERAL = { members: ["lock", "Restricted"], link: ["link", "Anyone with the link"], public: ["globe", "Public"] };
// the list's kinds the dock shows, and a card is shot of (card::is_app)
const dockable = (f) => f.kind === "app" || f.kind === "brain";
// What the page lists: every fragment but their chats, agents, skills and
// Session Archives, and a chat that reaches their accounts (its row's
// `sharing.reach`: a connector, such as Telegram's chat, with its keys and
// its door), so what reaches them is in one place (Paul, 2026-11-01). An
// agent with a door (its SimpleX link) is not: that door is opened and
// closed in Settings, from its own page (Alex on #918).
export const listed = (f) => (f.kind !== "chat" && f.kind !== "agent" && f.kind !== "skills" && f.kind !== "sessions") || (f.kind === "chat" && f.sharing?.reach === true);
// The two pages of what is listed: a brain is a knowledge base, not a tool,
// so it is kept on a page of its own; everything else is an app. One
// module, so both pages act on a row the same way. `ask`, each visit's
// kind (asks.js); `noun`, what a row is called.
export const SHELVES = {
  apps: { title: "Apps", noun: "app", empty: "No apps yet.", ask: "apps" },
  brains: { title: "Brains", noun: "brain", empty: "No brains yet. Ask your agent to start one.", ask: "brains" },
};
export const shelfOf = (f) => (f.kind === "brain" ? "brains" : "apps");
export const GARDENER_CADENCES = [
  ["off", "Off"],
  ["hourly", "Hourly"],
  ["daily", "Daily"],
  ["weekly", "Weekly"],
];

// Live Gardener health (`FIN-720`): derived from `gardener_status` and the
// brain's current member list (matching `fragment_core::permit::decide`) so
// incomplete schedule installation, leaving, or losing editor access flags
// reassignment/recovery immediately.
export function gardenerHealth(status, members) {
  if (!status || status.error) return { state: "unknown", needsGardener: false, reason: null };
  if (status.cadence === "off") return { state: "off", needsGardener: false, reason: null };
  if (!status.agent) {
    return { state: "needs_gardener", needsGardener: true, reason: "No Gardener is assigned. Pick an agent to resume." };
  }
  if (status.scheduleId == null) {
    return {
      state: "incomplete",
      needsGardener: true,
      reason: "Gardener is configured, but its schedule is not installed yet. Save settings again to install it.",
    };
  }
  if (Array.isArray(members)) {
    const isEditor = (r) => r === "owner" || r === "editor";
    const ownerRow = status.agentOwner ? members.find((m) => m.principal === status.agentOwner) : null;
    const agentRow = status.agentIdentity ? members.find((m) => m.principal === status.agentIdentity) : null;
    if (status.agentOwner) {
      // Mirrors `as_whom` + `permit::decide`: when the owner is a member,
      // the agent acts for them and is capped by `ownerRow.role`; only when
      // the owner is not a member does the agent act on its own row.
      const effectiveRole = ownerRow ? ownerRow.role : agentRow?.role;
      if (!isEditor(effectiveRole)) {
        return {
          state: "needs_gardener",
          needsGardener: true,
          reason: "The Gardener's owner no longer has editor access to this brain. Pick a new Gardener.",
        };
      }
    } else if (status.agentIdentity && !isEditor(agentRow?.role)) {
      return {
        state: "needs_gardener",
        needsGardener: true,
        reason: "The designated Gardener agent no longer has editor access to this brain. Pick a new Gardener.",
      };
    }
  }
  return { state: "active", needsGardener: false, reason: null };
}

function relativeTime(at, now = Date.now()) {
  const diff = Math.max(0, now - at);
  const mins = Math.floor(diff / 60_000);
  if (mins < 1) return "just now";
  if (mins < 60) return `${mins}m ago`;
  const hours = Math.floor(mins / 60);
  if (hours < 24) return `${hours}h ago`;
  const days = Math.floor(hours / 24);
  return `${days}d ago`;
}

// Concise Gardener readout for a brain row and its Gardener panel:
// `"Last gardened 2h ago · 3 pending"`, `"Gardener needs reassignment · 3 pending"`,
// `"Gardener schedule not installed · 3 pending"`, or empty on a brand-new
// empty brain with Gardener off.
export function gardenerSummaryLine(status, health, now = Date.now()) {
  if (!status || status.error) return "";
  const pending = Number(status.pending ?? 0);
  const pendingText = `${pending} pending`;
  if (health?.state === "incomplete") return `Gardener schedule not installed · ${pendingText}`;
  if (health?.needsGardener) return `Gardener needs reassignment · ${pendingText}`;
  const last = typeof status.lastGardenedAt === "number" ? `Last gardened ${relativeTime(status.lastGardenedAt, now)}` : "Never gardened";
  if (status.cadence === "off") {
    if (pending === 0 && !status.lastGardenedAt) return "";
    return `Gardener off · ${pendingText}`;
  }
  return `${last} · ${pendingText}`;
}

// What a brain's Gardener answer may have the shell do. Any app may say it
// is a brain, so its answers are its own code's: the shell installs a
// schedule only on the agent the person chose, and only one guarded by this
// brain's own `gardener_check`; and it replaces or fires only a schedule it
// reads on that agent with that guard, never one the answer merely names (a
// schedule id on another fragment, or on an agent made again since).
const opId = (prefix) => `${prefix}-${Date.now().toString(36)}-${Math.random().toString(36).slice(2, 8)}`;
export const guardsGardenerOf = (schedule, brain) => schedule?.when?.fragment === brain && schedule?.when?.op === "gardener_check";
async function gardenerScheduleOn(api, agent, id, brain) {
  const list = await api("GET", `/api/f/${seg(agent)}/schedules`);
  return (list?.schedules ?? []).some((s) => s.id === id && guardsGardenerOf(s, brain));
}

// After `gardener_configure` answered `out` for `brain`, with `agent` the
// person's choice: installs and binds the new schedule, then removes the one
// it replaces. Answers what it installed, if anything.
export async function applyGardener(api, brain, agent, out) {
  let installed = null;
  if (out?.cadence !== "off" && out?.schedule && out?.agent) {
    if (out.agent !== agent || !guardsGardenerOf(out.schedule, brain)) {
      throw new Error("This brain answered with a schedule for another agent or brain; nothing was installed.");
    }
    // Install and bind the new schedule BEFORE removing the previous one so a
    // failed install never leaves an active brain without a fallback routine.
    const added = await api("POST", `/api/f/${seg(agent)}/schedules`, out.schedule);
    if (!added?.schedule?.id) throw new Error("Gardener schedule did not return an id.");
    try {
      await api("POST", `/api/f/${seg(brain)}/ops/gardener_configure`, {
        id: opId("gsid"),
        input: { brain, scheduleId: added.schedule.id, expectedRevision: out.revision },
      });
      installed = { agent, id: added.schedule.id };
    } catch (err) {
      await api("DELETE", `/api/f/${seg(agent)}/schedules/${added.schedule.id}`).catch(() => {});
      throw err;
    }
  }
  if (out?.previousAgent && out?.previousScheduleId) {
    const same = installed && installed.agent === out.previousAgent && installed.id === out.previousScheduleId;
    if (!same && (await gardenerScheduleOn(api, out.previousAgent, out.previousScheduleId, brain).catch(() => false))) {
      await api("DELETE", `/api/f/${seg(out.previousAgent)}/schedules/${out.previousScheduleId}`).catch(() => {});
    }
  }
  return installed;
}

// "Garden now": fires the brain's Gardener schedule, once it is read on its
// agent as this brain's.
export async function fireGardener(api, brain, agent, id, force) {
  if (!(await gardenerScheduleOn(api, agent, id, brain))) {
    throw new Error("This brain's Gardener schedule is not on its agent. Save its Gardener settings again.");
  }
  return api("POST", `/api/f/${seg(agent)}/schedules/${id}/fire`, { force });
}
// what a row is, said beside it where its page's title does not say so
const kindWord = (f) => (f.kind === "app" || f.kind === "brain" ? "" : "Other");
const owns = (f) => f.role === "owner";
const edits = (f) => f.role === "owner" || f.role === "editor";
// The page's tabs, by who owns it, and the Shared with me tab's filters, by
// what they may do in it.
export const TABS = [
  ["mine", "Made by me", owns],
  ["shared", "Shared with me", (f) => !owns(f)],
];
export const ACCESS_FILTERS = [
  ["any", "Any access", () => true],
  ["edit", "Can edit", edits],
  ["view", "Can view", (f) => !edits(f)],
];
// What the page shows of its rows (`live`, not archived; `archived`) on a
// tab (`null` until one is chosen: Made by me, unless they own none of the
// live ones) and, on Shared with me, under a filter: its rows in the list's
// order, its Archived, and each tab's and filter's count of the live ones.
// With nothing shared with them there is nothing to split: no tabs, every
// row, whatever was chosen before.
export function accessView(live, archived, { tab = null, access = "any" } = {}) {
  if (![...live, ...archived].some((f) => !owns(f))) return { tab: null, tabs: [], access: "any", accesses: [], rows: live, archived };
  const on = TABS.find(([k]) => k === tab) ?? TABS[live.some(owns) ? 0 : 1];
  const inTab = on[2];
  const tabs = TABS.map(([key, text, test]) => ({ key, text, count: live.filter(test).length }));
  if (on[0] === "mine") return { tab: "mine", tabs, access: "any", accesses: [], rows: live.filter(inTab), archived: archived.filter(inTab) };
  const shared = live.filter(inTab);
  const [key, , keep] = ACCESS_FILTERS.find(([k]) => k === access) ?? ACCESS_FILTERS[0];
  return {
    tab: "shared",
    tabs,
    access: key,
    accesses: ACCESS_FILTERS.map(([k, text, test]) => ({ key: k, text, count: shared.filter(test).length })),
    rows: shared.filter(keep),
    archived: archived.filter((f) => inTab(f) && keep(f)),
  };
}
// what a tab, or a filter on Shared with me, with nothing in it says
const EMPTY = { mine: "None of your own yet.", any: "Nothing shared with you outside Archived.", edit: "None you can edit.", view: "None you can only view." };
// Whether the platform shoots its card (docs/api.md, Cards): one the dock
// shows, unless its row says it is members only (its owner's row alone
// says), whose page no shot opens. Such a card comes only of an upload, or
// stays from before it was restricted: asked once, it is not asked again
// until its row changes (Paul's preview console, 2026-11-19: a members-only
// brain's card asked 65 times in a session, each a 404).
export const shoots = (f) => dockable(f) && !(owns(f) && f.sharing?.visibility === "members");
const seg = (s) => encodeURIComponent(s).replace(/%3A/gi, ":");
// how long a preview is waited for here, asked every second
const SHOT_WAIT_MS = 180_000;
// a card being generated is read at most this often per row and visit
const CARD_READS_MAX = 6;
// how many names a row says of who has access
const NAMES_SHOWN = 2;
// how long a row the dock's settings opened the page at is kept in view,
// and how long its flash lasts (shell.css `.app-row.flash`)
const AIM_HELD_MS = 5_000;
const FLASH_MS = 1_200;

// The Apps page's cards (`GET /api/f/<name>/card`), read with the page's
// session as the dock's are: every one on a visit's open; afterwards a new
// or changed row's, and one whose card is not there yet, asked again with
// bounded backoff and retries. A row whose card no shot makes (`shoots`)
// and that has none is asked once a visit (an upload shows on the next),
// never again within it while the row is the same. `visit()` is the
// page's visit now (a read
// made in an earlier one, or one a newer read of its row superseded,
// changes nothing), `shown()` whether the page is open, `rows()` the apps
// it may show a card for, `draw()` draws the page again. Its own function
// so its tests (cell/shell-tests/apps-cards.test.mjs) drive it as the page
// does; `fetch(path, {headers})` reads an app's card at its place (the
// shell's `read`, directory.ts), and `urls` and `timers` are the page's
// own, looked up as each is used.
export function createCards({ rows, visit, shown, draw, fetch, urls = URL, timers = globalThis }) {
  const cards = new Map();
  const reads = new Map();
  const attempts = new Map();
  const drawn = new Map();
  // a row no shot makes a card of and with none, as it was when it was
  // asked: no other read of the visit asks it again while its row is the
  // same, and only its 404 keeps it here (a card, a failure or a read of a
  // visit gone lets it go)
  const cardless = new Map();
  const load = { wait: 0, timer: null, batch: 0 };

  // its card: "new", "same", "none" (there is none), "failed" or "stale"
  // (a newer read or visit owns the row)
  async function read(name, mine) {
    const request = (reads.get(name) ?? 0) + 1;
    reads.set(name, request);
    const current = () => mine === visit() && reads.get(name) === request;
    const known = cards.get(name);
    // asked of the place the app is at (`fetch`: the shell's `read`, directory.ts)
    const r = await fetch(`/api/f/${seg(name)}/card`, { headers: known ? { "if-none-match": known.etag } : {} });
    if (!current()) return "stale";
    if (r.status === 304) return "same";
    if (r.status === 404) return "none";
    if (!r.ok) return "failed";
    const body = await r.blob();
    if (!current()) return "stale";
    const url = urls.createObjectURL(body);
    if (known) urls.revokeObjectURL(known.url);
    cards.set(name, { etag: r.headers.get("etag"), url });
    return "new";
  }

  async function loadAll(all = false) {
    if (!shown()) return;
    timers.clearTimeout(load.timer);
    const mine = visit();
    const batch = ++load.batch;
    let fresh = false;
    const asked = [];
    for (const f of rows()) {
      const fingerprint = JSON.stringify(f);
      if (!all && cardless.get(f.name) === fingerprint) continue;
      if (!all && cards.has(f.name) && drawn.get(f.name) === fingerprint) continue;
      if (all || attempts.get(f.name)?.fingerprint !== fingerprint) {
        attempts.set(f.name, { fingerprint, count: 0 });
        fresh = true;
      }
      const attempt = attempts.get(f.name);
      if (attempt.count < CARD_READS_MAX) {
        ++attempt.count;
        asked.push(f);
        if (!shoots(f) && !cards.has(f.name)) cardless.set(f.name, fingerprint);
      }
    }
    if (fresh) load.wait = 0;
    const got = await Promise.all(asked.map(async (f) => [f, await read(f.name, mine).catch(() => "failed")]));
    for (const [f, result] of got) if (result !== "none" && cardless.get(f.name) === JSON.stringify(f)) cardless.delete(f.name);
    if (mine !== visit()) return;
    // a card its read set is drawn, though a newer batch began: that one's
    // read asks with this card's etag and, told it is the same, draws nothing
    if (got.some(([, result]) => result === "new")) draw();
    if (batch !== load.batch) return;
    for (const [f, result] of got) if (result === "new" || result === "same") drawn.set(f.name, JSON.stringify(f));
    if (got.some(([f, result]) => (result === "none" && shoots(f)) || result === "failed") && load.wait < 60_000) {
      load.wait = Math.min(60_000, load.wait ? load.wait * 2 : 2_000);
      load.timer = timers.setTimeout(() => { if (mine === visit()) loadAll().catch(() => {}); }, load.wait);
    }
  }

  return {
    get: (name) => cards.get(name),
    read,
    load: loadAll,
    // a visit's open asks every card at once; its close lets every batch go
    opened() { load.wait = 0; },
    closed() {
      ++load.batch;
      timers.clearTimeout(load.timer);
    },
  };
}

export function createAppsPage(page, h, shelf = "apps") {
  if (!SHELVES[shelf]) throw new RangeError(`no shelf ${shelf}`);
  const { title, noun, empty, ask } = SHELVES[shelf];
  // what this page lists: the list's, on its shelf
  const onShelf = (f) => listed(f) && shelfOf(f) === shelf;
  // a visit of the page (its open, its close) is an ask (asks.js `apps`,
  // `brains`): what answers for an earlier visit changes nothing
  const { asks } = h;
  // per app: an action in flight ("dock", "card", "archive", "delete"), what the
  // last one said (a refusal, or a preview still being taken), and its card
  const busy = new Map();
  const said = new Map();
  const cards = createCards({
    rows: () => h.state.fragments.filter((f) => onShelf(f) && dockable(f)),
    visit: () => asks.now(ask),
    shown: () => shown,
    draw: () => render(),
    fetch: (path, { headers }) => h.read(path, headers),
  });
  const shots = new Map();
  const addresses = new Map();
  const addressInfo = new Map();
  const addressEditors = new Map();
  const emailInfo = new Map();
  const emailEditors = new Map();
  // What each app can reach (FIN-291, a design's prototype): its secrets by
  // name with the hosts each may go to (an editor's read, values never),
  // and the agent it speaks to for its owner when it is a door (the
  // owner's), as the server says now; and a removal asked (a second press)
  const reach = new Map();
  const gardeners = new Map();
  const gardenerDrafts = new Map();
  const confirming = new Map();
  // a delete's confirm: the name typed so far, kept across the row's redraws
  const typed = new Map();
  const expanded = new Map();
  const editing = new Map();
  const iconEditors = new Map();
  const sharingFrames = new Map();
  let access = null;
  let accessed = "";
  let accessRead = 0;
  let operation = 0;
  let shown = false;
  // the tab chosen (`TABS`; none yet) and Shared with me's filter
  // (`ACCESS_FILTERS`), kept across visits
  let tab = null;
  let accessFilter = "any";
  // the row the dock's settings opened the page at (`aim`)
  let aimed = null;

  const say = (name, text) => {
    if (text) said.set(name, text);
    else said.delete(name);
  };
  const beginBusy = (name, kind, to) => {
    const token = ++operation;
    busy.set(name, { kind, token, started: Date.now(), to });
    return token;
  };
  // an archive or unarchive in flight, said by which it is: the list may
  // move its row before the call's reload is done
  const archiving = (name) => {
    const b = busy.get(name);
    return b?.kind === "archive" ? (b.to ? "Archiving…" : "Unarchiving…") : null;
  };
  const endBusy = (name, token) => {
    if (busy.get(name)?.token === token) busy.delete(name);
  };

  async function loadAddresses(force = false) {
    const mine = asks.now(ask);
    const rows = h.state.fragments.filter(onShelf);
    // The server supplies the actual scheme, suffix and preview mark.
    // Eight at a time, rather than one request per app all at once.
    for (let offset = 0; offset < rows.length; offset += 8) {
      await Promise.all(rows.slice(offset, offset + 8).map(async (f) => {
        if (!force && addressInfo.has(f.name)) return;
        const [origin, info] = await Promise.all([
          h.originOf(f.name).catch(() => null),
          h.api("GET", `/api/f/${seg(f.name)}/address`).catch((error) => ({ error: error.message })),
        ]);
        if (!asks.current(mine)) return;
        if (origin) addresses.set(f.name, info.address?.url ?? origin);
        addressInfo.set(f.name, info);
        addressEditors.delete(f.name);
      }));
      if (!asks.current(mine)) return;
      render();
    }
  }

  // An app's reach, read now: its secrets (an editor's) and its door (its
  // owner's); what cannot be read is left unsaid.
  async function readReach(f) {
    const [secrets, door] = await Promise.all([
      h.api("GET", `/api/f/${seg(f.name)}/secrets`).then((r) => r.secrets ?? [], () => null),
      owns(f) ? h.api("GET", `/api/f/${seg(f.name)}/door`).then((r) => r.bound ?? null, () => null) : null,
    ]);
    return { secrets, door };
  }
  // Each app's reach, eight at a time.
  async function loadReach() {
    const mine = asks.now(ask);
    const rows = h.state.fragments.filter((f) => onShelf(f) && edits(f));
    for (let offset = 0; offset < rows.length; offset += 8) {
      await Promise.all(rows.slice(offset, offset + 8).map(async (f) => {
        const read = await readReach(f);
        if (!asks.current(mine)) return;
        reach.set(f.name, read);
      }));
      if (!asks.current(mine)) return;
      render();
    }
  }
  async function readGardener(f) {
    const [status, members] = await Promise.all([
      h.api("POST", `/api/f/${seg(f.name)}/ops/gardener_status`, { id: opId("gs"), input: { brain: f.name } })
        .then((r) => r.result ?? null, (e) => ({ error: e.message })),
      h.api("GET", `/api/f/${seg(f.name)}/members`).then((r) => r.members ?? null, () => null),
    ]);
    return { status, members };
  }
  async function loadGardeners() {
    if (shelf !== "brains") return;
    const mine = asks.now(ask);
    const rows = h.state.fragments.filter(onShelf);
    for (let offset = 0; offset < rows.length; offset += 8) {
      await Promise.all(rows.slice(offset, offset + 8).map(async (f) => {
        const read = await readGardener(f);
        if (!asks.current(mine)) return;
        gardeners.set(f.name, read);
      }));
      if (!asks.current(mine)) return;
      render();
    }
  }
  function ownAgentList() {
    const list = [...(h.state.agents?.values?.() ?? [])];
    const primary = h.primaryAgent?.()?.fragment;
    list.sort((a, b) => (a.fragment === primary ? -1 : b.fragment === primary ? 1 : a.fragment.localeCompare(b.fragment)));
    return list;
  }
  function defaultAgentForGardener() {
    return h.primaryAgent?.()?.fragment ?? ownAgentList()[0]?.fragment ?? "";
  }
  // Reads displayed Gardener values without creating a sticky draft during
  // passive renders, so live updates from teammates always show through on
  // fields the user has not explicitly edited.
  function gardenerValues(name, status) {
    const draft = gardenerDrafts.get(name);
    const edits = draft?.edits ?? {};
    const cadence = Object.hasOwn(edits, "cadence") ? edits.cadence : (status?.cadence ?? "off");
    const agent = Object.hasOwn(edits, "agent")
      ? edits.agent
      : (status?.agent ?? (cadence !== "off" ? defaultAgentForGardener() : ""));
    const digestChat = Object.hasOwn(edits, "digestChat") ? edits.digestChat : (status?.digestChat ?? "");
    return { cadence, agent, digestChat, draft };
  }
  function editGardener(name, status, patch) {
    const prev = gardenerDrafts.get(name);
    const baseRevision = prev ? prev.baseRevision : Number(status?.revision ?? 0);
    const edits = { ...(prev?.edits ?? {}), ...patch };
    const baseline = {
      cadence: status?.cadence ?? "off",
      agent: status?.agent ?? "",
      digestChat: status?.digestChat ?? "",
    };
    for (const key of Object.keys(edits)) {
      if (edits[key] === baseline[key]) delete edits[key];
    }
    if (Object.keys(edits).length === 0) gardenerDrafts.delete(name);
    else gardenerDrafts.set(name, { baseRevision, edits });
  }
  function gardenerLine(f) {
    if (shelf !== "brains") return null;
    const g = gardeners.get(f.name);
    if (!g?.status || g.status.error) return null;
    const health = gardenerHealth(g.status, g.members);
    const line = gardenerSummaryLine(g.status, health);
    if (!line) return null;
    return h.el("span", `app-row-meta app-gardener-line${health.needsGardener ? " warn" : ""}`, line);
  }
  function gardenerPanel(f) {
    const name = f.name;
    const box = h.el("section", "app-gardener");
    const g = gardeners.get(name);
    if (!g) {
      box.append(h.el("p", "muted", "Loading Gardener status…"));
      return box;
    }
    if (!g.status || g.status.error) {
      box.append(h.el("p", "muted", g.status?.error ?? "Gardener status could not be read."));
      return box;
    }
    const status = g.status;
    const health = gardenerHealth(status, g.members);
    const head = h.el("div", "app-gardener-head");
    head.append(h.el("h2", null, "Gardener"));
    const pending = Number(status.pending ?? 0);
    const last = typeof status.lastGardenedAt === "number" ? `Last gardened ${relativeTime(status.lastGardenedAt)}` : "Never gardened";
    head.append(h.el("span", "muted", `${last} · ${pending} pending`));
    box.append(head);
    if (status.lastSummary) box.append(h.el("p", "app-gardener-summary", status.lastSummary));
    if (health.needsGardener) box.append(h.el("p", "settings-warning", health.reason));

    if (!edits(f)) {
      const digest = status.digestChat ? h.titleOf(status.digestChat) : "None (quiet — wiki only)";
      const who = status.agent ? h.titleOf(status.agent) : "None";
      box.append(h.el("p", "muted", `Cadence: ${status.cadence} · Gardener: ${who} · Digest: ${digest}`));
      return box;
    }

    const values = gardenerValues(name, status);
    const doing = busy.get(name)?.kind;
    const disabled = doing === "gardener" || doing === "garden-now";

    const cadenceField = h.el("div", "app-gardener-field");
    cadenceField.append(h.el("span", null, "Cadence"));
    const cadenceRow = h.el("div", "app-gardener-cadence");
    cadenceRow.setAttribute("role", "group");
    cadenceRow.setAttribute("aria-label", "Gardener cadence");
    for (const [key, label] of GARDENER_CADENCES) {
      const b = h.el("button", null, label);
      b.type = "button";
      b.dataset.cadence = key;
      b.dataset.gardenerControl = `${name}:cadence:${key}`;
      b.setAttribute("aria-pressed", String(values.cadence === key));
      b.disabled = disabled;
      b.onclick = () => {
        const patch = { cadence: key };
        if (key !== "off" && !values.agent) patch.agent = defaultAgentForGardener();
        editGardener(name, status, patch);
        render();
      };
      cadenceRow.append(b);
    }
    cadenceField.append(cadenceRow);
    box.append(cadenceField);

    const controls = h.el("div", "app-gardener-controls");
    const agentField = h.el("label", "app-gardener-field");
    agentField.append(h.el("span", null, "Designated Gardener"));
    const agentSelect = h.el("select");
    agentSelect.dataset.gardenerAgent = name;
    agentSelect.dataset.gardenerControl = `${name}:agent`;
    agentSelect.disabled = disabled;
    const mine = ownAgentList();
    if (!values.agent) {
      const opt = h.el("option", null, mine.length ? "Pick an agent…" : "No agents available");
      opt.value = "";
      agentSelect.append(opt);
    }
    if (values.agent && !mine.some((a) => a.fragment === values.agent)) {
      const opt = h.el("option", null, `${h.titleOf(values.agent)} (teammate's agent)`);
      opt.value = values.agent;
      agentSelect.append(opt);
    }
    const primaryFrag = h.primaryAgent?.()?.fragment;
    for (const a of mine) {
      const opt = h.el("option", null, `${h.titleOf(a.fragment)}${a.fragment === primaryFrag ? " (primary)" : ""}`);
      opt.value = a.fragment;
      agentSelect.append(opt);
    }
    agentSelect.value = values.agent;
    agentSelect.onchange = () => { editGardener(name, status, { agent: agentSelect.value }); render(); };
    agentField.append(agentSelect);

    const chatField = h.el("label", "app-gardener-field");
    chatField.append(h.el("span", null, "Post digest to chat"));
    const chatSelect = h.el("select");
    chatSelect.dataset.gardenerChat = name;
    chatSelect.dataset.gardenerControl = `${name}:chat`;
    chatSelect.disabled = disabled;
    const quietOpt = h.el("option", null, "None (quiet — wiki only)");
    quietOpt.value = "";
    chatSelect.append(quietOpt);
    const chats = h.state.fragments.filter((x) => x.kind === "chat" && !x.archived);
    if (values.digestChat && !chats.some((c) => c.name === values.digestChat)) {
      const opt = h.el("option", null, h.titleOf(values.digestChat));
      opt.value = values.digestChat;
      chatSelect.append(opt);
    }
    for (const c of chats) {
      const opt = h.el("option", null, h.titleOf(c.name));
      opt.value = c.name;
      chatSelect.append(opt);
    }
    chatSelect.value = values.digestChat;
    chatSelect.onchange = () => { editGardener(name, status, { digestChat: chatSelect.value }); render(); };
    chatField.append(chatSelect);

    controls.append(agentField, chatField);
    box.append(controls);

    const dirty = Boolean(values.draft) || health.state === "incomplete";
    const actions = h.el("div", "app-gardener-actions");
    const saveLabel = doing === "gardener" ? "Saving…" : health.state === "incomplete" && !values.draft ? "Install schedule" : "Save";
    const save = button(saveLabel, "gardener-save", () => saveGardener(name), disabled || !dirty || (values.cadence !== "off" && !values.agent));
    save.className = "primary";
    save.dataset.gardenerControl = `${name}:save`;
    const runLabel = doing === "garden-now" ? "Triggering…" : pending > 0 ? "Garden now" : "Garden now (force)";
    const canRun = !disabled && !health.needsGardener && Boolean(status.agent || values.agent);
    const run = button(runLabel, "garden-now", () => gardenNow(name, pending === 0), !canRun);
    run.dataset.gardenerControl = `${name}:run`;
    actions.append(save, run);
    box.append(actions);
    box.append(h.el("p", "muted app-reach-note", "Runs only when new captures are pending ($0 on quiet days). One designated Gardener per brain avoids conflicting wiki edits."));
    return box;
  }
  async function saveGardener(name) {
    const f = h.state.fragments.find((x) => x.name === name);
    const g = gardeners.get(name);
    if (!f || !g?.status) return;
    const status = g.status;
    const health = gardenerHealth(status, g.members);
    const values = gardenerValues(name, status);
    const edits = values.draft?.edits ?? {};
    const baseRevision = values.draft ? values.draft.baseRevision : Number(status.revision ?? 0);
    const mine = ownAgentList();
    const operation = beginBusy(name, "gardener");
    say(name, "");
    render();
    try {
      const payload = { brain: name, expectedRevision: baseRevision };
      if (Object.hasOwn(edits, "cadence")) payload.cadence = edits.cadence;
      else if (health.state === "incomplete") payload.cadence = status.cadence;
      if (Object.hasOwn(edits, "digestChat")) payload.digestChat = edits.digestChat || null;
      const needsAgent = values.cadence !== "off" && !status.agent && values.agent;
      if (Object.hasOwn(edits, "agent") || needsAgent) {
        const nextAgent = Object.hasOwn(edits, "agent") ? edits.agent : values.agent;
        payload.agent = nextAgent || null;
        const chosen = mine.find((a) => a.fragment === nextAgent);
        if (chosen) {
          payload.agentIdentity = chosen.identity;
          payload.agentOwner = h.state.me?.id ?? null;
        }
      }
      const res = await h.api("POST", `/api/f/${seg(name)}/ops/gardener_configure`, { id: opId("gc"), input: payload });
      const out = res.result;
      // the agent the person chose here, or the one the panel showed them
      await applyGardener(h.api, name, Object.hasOwn(payload, "agent") ? payload.agent : status.agent, out);
      gardenerDrafts.delete(name);
      gardeners.set(name, await readGardener(f));
      say(name, out?.cadence === "off" ? "Gardener turned off." : "Gardener updated.");
    } catch (e) {
      if (/conflict:/i.test(String(e?.message ?? ""))) gardenerDrafts.delete(name);
      gardeners.set(name, await readGardener(f).catch(() => g));
      say(name, e.message);
    } finally {
      endBusy(name, operation);
      render();
    }
  }
  async function gardenNow(name, force = false) {
    const f = h.state.fragments.find((x) => x.name === name);
    const g = gardeners.get(name);
    if (!f || !g?.status) return;
    const status = g.status;
    const health = gardenerHealth(status, g.members);
    if (health.needsGardener) {
      say(name, health.reason);
      render();
      return;
    }
    const operation = beginBusy(name, "garden-now");
    say(name, "");
    render();
    try {
      if (status.agent && status.scheduleId) {
        const res = await fireGardener(h.api, name, status.agent, status.scheduleId, force);
        say(name, res.fired ? "Gardener triggered." : (res.reason ?? "No pending captures to garden."));
      } else {
        const agent = status.agent || gardenerValues(name, status).agent || defaultAgentForGardener();
        if (!agent) throw new Error("Pick a Gardener agent first.");
        if (!force && Number(status.pending ?? 0) === 0) {
          say(name, "No pending captures to garden.");
        } else {
          await h.api("POST", `/api/f/${seg(agent)}/channels/tasks`, { id: opId("garden"), body: status.manualRecord });
          say(name, "Gardener triggered.");
        }
      }
      gardeners.set(name, await readGardener(f));
    } catch (e) {
      say(name, e.message);
    } finally {
      endBusy(name, operation);
      render();
    }
  }
  // Whether an app reaches the person's accounts (Paul, 2026-11-01: only
  // then its Reaches tab and line show, and it stays theirs and their
  // agents' alone): a key it holds or a door it is, as their own row says
  // it (`sharing.reach`, the cell's own rule), else, on one shared with
  // them they edit, as read here.
  const reaches = (f) => {
    if (owns(f)) return f.sharing?.reach === true;
    const r = reach.get(f.name);
    return !!r && ((r.secrets?.length ?? 0) > 0 || !!r.door);
  };
  // Their own agents in it, by name and what they may do (Paul: a line of
  // its Reaches); none, nothing.
  function agentsLine(f) {
    const row = access?.fragments?.find((x) => x.name === f.name);
    const mine = (row?.members ?? []).filter((m) => m.kind === "agent" && m.owner === h.state.me?.id);
    const named = mine.map((m) => {
      const fragment = h.state.agents.get(m.principal)?.fragment;
      return `${fragment ? h.titleOf(fragment) : "An agent of yours"} (${m.role === "editor" ? "can edit" : "can view"})`;
    });
    return named.length ? h.el("p", "app-reach-agents", `Your agents in it: ${named.join(", ")}`) : null;
  }
  // what it reaches, in a line: the hosts its secrets go to, and whom it speaks to
  function reachLine(f) {
    const r = reach.get(f.name);
    const hosts = [...new Set((r?.secrets ?? []).flatMap((s) => s.hosts))];
    const parts = [hosts.length ? `Reaches ${hosts.join(", ")}` : "", r?.door ? `Speaks for you to ${h.titleOf(r.door.agent)}` : ""].filter(Boolean);
    return parts.length ? h.el("span", "app-row-meta app-reach-line", parts.join(" · ")) : null;
  }
  // the panel: each secret with its hosts and Remove; the door with Unlink;
  // a press asks once more before it acts
  function reachPanel(f) {
    const r = reach.get(f.name);
    const box = h.el("section", "app-reach");
    if (!r) {
      box.append(h.el("p", "muted", "Reading what it can reach…"));
      return box;
    }
    const ask = (key, label, act) => {
      const b = button(confirming.get(f.name) === key ? `${label}? Yes` : label, "reach", () => {
        if (confirming.get(f.name) !== key) {
          confirming.set(f.name, key);
          return render();
        }
        confirming.delete(f.name);
        act();
      }, busy.get(f.name)?.kind === "reach");
      b.classList.add("quiet");
      return b;
    };
    const keys = r.secrets ?? [];
    box.append(h.el("h2", null, "Keys it holds"));
    if (r.secrets === null) box.append(h.el("p", "muted", "Its keys could not be read."));
    else if (!keys.length) box.append(h.el("p", "muted", "None. It reaches none of your accounts by a key."));
    for (const k of keys) {
      const line = h.el("div", "app-reach-item");
      const what = h.el("div", "app-reach-what");
      what.append(h.el("code", null, k.name), h.el("span", "muted", `sent only to ${k.hosts.join(", ")}`));
      line.append(what, ask(`secret:${k.name}`, "Remove", () => revoke(f.name, "DELETE", `/api/f/${seg(f.name)}/secrets/${encodeURIComponent(k.name)}`)));
      box.append(line);
    }
    if (owns(f) && r.door) {
      box.append(h.el("h2", null, "Door"));
      const line = h.el("div", "app-reach-item");
      const what = h.el("div", "app-reach-what");
      what.append(h.el("span", null, `Speaks for you to ${h.titleOf(r.door.agent)}`), h.el("span", "muted", `through ${r.door.door}`));
      line.append(what, ask("door", "Unlink", () => revoke(f.name, "POST", `/api/f/${seg(f.name)}/door`, { act: "unlink" })));
      box.append(line);
    }
    const through = owns(f) && r.door ? "the keys and door above" : "the keys above";
    const agents = agentsLine(f);
    if (agents) box.append(agents);
    box.append(h.el("p", "muted app-reach-note", `Any app can read public web pages. It reaches your accounts only through ${keys.length || r.door ? through : "a key or a door"}.`));
    return box;
  }
  async function revoke(name, method, path, body) {
    const operation = beginBusy(name, "reach");
    say(name, "");
    render();
    try {
      await h.api(method, path, body);
    } catch (e) {
      say(name, e.message);
    } finally {
      endBusy(name, operation);
    }
    const f = h.state.fragments.find((x) => x.name === name);
    if (f) reach.set(name, await readReach(f));
    render();
  }

  async function loadAccess() {
    const mine = asks.now(ask);
    const request = ++accessRead;
    const fingerprint = sharingOf();
    const next = await h.api("GET", "/api/access").catch((e) => ({ error: e.message }));
    if (!asks.current(mine) || request !== accessRead) return false;
    access = next;
    accessed = fingerprint;
    return true;
  }
  // what the list says of who is in each of theirs: a change asks again
  const sharingOf = () => JSON.stringify(h.state.fragments.filter((f) => onShelf(f) && owns(f)).map((f) => [f.name, f.sharing ?? null]));

  // who may open one of the person's own, at a glance: "Only you" or
  // "Shared" (the list's word, `sharedWord`, current as the list is: the
  // access view, read after, can lag it), then what shares it: its link,
  // its people (the access view's), its invites
  function whoLine(f) {
    const line = h.el("span", "app-row-access");
    const row = access?.fragments?.find((r) => r.name === f.name);
    const visibility = f.sharing?.visibility ?? row?.sharing?.visibility;
    const [glyph, general] = GENERAL[visibility] ?? GENERAL.members;
    const word = h.sharedWord(f);
    line.append(h.icon(glyph), word ?? general);
    if (word !== "Shared") return line;
    if (visibility === "link" || visibility === "public") line.append(` · ${general}`);
    if (!row) {
      const n = (f.sharing?.guests ?? 0) + (f.sharing?.invites ?? 0);
      if (n) line.append(` · ${n} ${n === 1 ? "other" : "others"}`);
      return line;
    }
    // their own agents reach what they do, unnamed (decision 63)
    const people = (row.members ?? []).filter((m) => !(m.kind === "agent" && m.owner === h.state.me?.id));
    const names = people.map((m) => (m.kind === "agent" ? `${m.ownerEmail ?? "someone"}'s agent` : m.email ?? `${m.principal.slice(0, 9)}…`));
    const more = names.length - NAMES_SHOWN + (row.more ?? 0);
    if (names.length) line.append(` · ${names.slice(0, NAMES_SHOWN).join(", ")}${more > 0 ? ` +${more}` : ""}`);
    else if (!row.members && row.sharing?.guests) line.append(` · ${row.sharing.guests} ${row.sharing.guests === 1 ? "other" : "others"}`);
    const invited = row.invites?.length ?? row.sharing?.invites ?? 0;
    if (invited) line.append(` · ${invited} invited`);
    return line;
  }

  function button(text, action, onClick, disabled = false) {
    const b = h.el("button", "quiet", text);
    b.type = "button";
    b.dataset.action = action;
    b.disabled = disabled;
    b.onclick = onClick;
    return b;
  }

  function toggle(name, section) {
    if (expanded.get(name) === section) expanded.delete(name);
    else expanded.set(name, section);
    render();
    // its Reaches opened: what it reaches read again, so a key or a door
    // given it since the page was read shows
    const f = h.state.fragments.find((x) => x.name === name);
    if (expanded.get(name) === "reach" && f) {
      const mine = asks.now(ask);
      readReach(f).then((read) => {
        if (!asks.current(mine)) return;
        reach.set(name, read);
        render();
      });
    } else if (expanded.get(name) === "email" && f) {
      loadEmail(name, true);
    }
    if (expanded.get(name) === "gardener" && f) {
      const mine = asks.now(ask);
      readGardener(f).then((read) => {
        if (!asks.current(mine)) return;
        gardeners.set(name, read);
        render();
      });
    }
  }

  async function loadEmail(name, force = false) {
    if (!force && emailInfo.has(name)) return;
    const mine = asks.now(ask);
    const info = await h.api("GET", `/api/f/${seg(name)}/email`).catch((error) => ({ error: error.message }));
    if (!asks.current(mine)) return;
    emailInfo.set(name, info);
    emailEditors.delete(name);
    render();
  }

  function titleEditor(f) {
    const name = f.name;
    const edit = editing.get(name);
    const wrap = h.el("div", "app-title-line");
    if (!edit) {
      const title = button("", "open", () => h.openApp(name));
      title.className = "app-row-title";
      h.named(title, name);
      wrap.append(title);
      if (edits(f)) {
        const rename = button("", "rename", () => {
          editing.set(name, { draft: h.titleOf(name), saving: false });
          render();
          const input = page.querySelector(`[data-fragment="${CSS.escape(name)}"] .app-name-input`);
          input?.focus();
          input?.select();
        });
        rename.className = "app-title-edit";
        rename.setAttribute("aria-label", `Rename ${h.titleOf(name)}`);
        rename.append(h.icon("rename"));
        wrap.append(rename);
      }
      return wrap;
    }
    const form = h.el("form", "app-name-form");
    const input = h.el("input", "app-name-input");
    input.value = edit.draft;
    input.maxLength = 120;
    input.required = true;
    input.setAttribute("aria-label", `${noun[0].toUpperCase()}${noun.slice(1)} name`);
    input.disabled = edit.saving;
    input.oninput = () => { edit.draft = input.value; };
    const cancel = button("Cancel", "rename-cancel", () => { editing.delete(name); render(); }, edit.saving);
    const save = button(edit.saving ? "Saving…" : "Save", "rename-save", null, edit.saving);
    save.type = "submit";
    form.append(input, save, cancel);
    form.onsubmit = async (event) => {
      event.preventDefault();
      if (!edit.draft.trim() || edit.saving) return;
      edit.saving = true;
      say(name, "");
      render();
      try {
        await h.retitle(name, edit.draft.trim());
        editing.delete(name);
        await h.reload();
      } catch (error) { say(name, error.message); }
      finally { edit.saving = false; render(); }
    };
    input.onkeydown = (event) => {
      if (event.key === "Escape" && !edit.saving) { event.preventDefault(); editing.delete(name); render(); }
    };
    wrap.append(form);
    return wrap;
  }

  function row(f) {
    const name = f.name;
    const doing = busy.get(name)?.kind;
    // its Reaches closes with its reach (its last key removed, its door unlinked)
    const section = expanded.get(name) === "reach" && !reaches(f) ? null : expanded.get(name);
    const item = h.el("article", "app-row");
    item.dataset.key = name;
    item.dataset.fragment = name;
    // its flash goes on where it was in a row drawn anew
    const since = aimed?.name === name ? Date.now() - aimed.at : FLASH_MS;
    if (since < FLASH_MS) {
      item.classList.add("flash");
      item.style.animationDelay = `-${since}ms`;
    }
    const art = button("", "open", () => h.openApp(name));
    art.className = "app-row-art";
    art.setAttribute("aria-label", `Open ${h.titleOf(name)}`);
    art.append(h.art(name));
    const text = h.el("div", "app-row-text");
    text.append(titleEditor(f));
    const address = addresses.get(name);
    if (address) {
      const url = h.el("a", "app-row-url");
      url.append(h.el("span", null, new URL(address).host), h.icon("external"));
      url.href = address;
      url.target = "_blank";
      url.rel = "noopener";
      text.append(url);
    }
    const about = [kindWord(f), owns(f) ? "" : ROLE[f.role] ?? f.role].filter(Boolean).join(" · ");
    if (about) text.append(h.el("span", "app-row-meta", about));
    if (owns(f)) text.append(whoLine(f));
    const gardenerSaid = gardenerLine(f);
    if (gardenerSaid) text.append(gardenerSaid);
    const reachSaid = reaches(f) && reachLine(f);
    if (reachSaid) text.append(reachSaid);
    const head = h.el("div", "app-row-head");
    head.append(art, text);
    const card = cards.get(name);
    if (card) {
      const preview = button("", "open", () => h.openApp(name));
      preview.className = "app-preview-open";
      preview.setAttribute("aria-label", `Open ${h.titleOf(name)}`);
      const img = h.el("img", "app-row-card");
      img.alt = "";
      img.src = card.url;
      preview.append(img);
      head.append(preview);
    }
    if (f.archived) head.append(button(archiving(name) ?? "Unarchive", "unarchive", () => setArchived(name, false), !!doing));
    else if (dockable(f)) {
      const dock = h.el("button", "app-dock");
      dock.type = "button";
      dock.dataset.action = "dock";
      dock.setAttribute("role", "switch");
      dock.setAttribute("aria-label", `Show ${h.titleOf(name)} in dock`);
      dock.setAttribute("aria-checked", String(f.dock !== false));
      dock.disabled = !!doing;
      if (doing === "dock") dock.setAttribute("aria-busy", "true");
      dock.append(h.el("span", "app-dock-track"), h.el("span", null, "Dock"));
      dock.onclick = () => setDock(name, f.dock === false);
      head.append(dock);
    }
    item.append(head);
    const tools = h.el("div", "app-row-tools");
    const tab = (label, kind) => {
      const b = button(label, kind, () => toggle(name, kind));
      b.setAttribute("aria-expanded", String(section === kind));
      return b;
    };
    if (!f.archived && edits(f)) tools.append(tab("Appearance", "appearance"));
    if (shelf === "brains" && !f.archived) tools.append(tab("Gardener", "gardener"));
    if (edits(f) && reaches(f)) tools.append(tab("Reaches", "reach"));
    if (f.kind === "brain" && !f.archived) tools.append(tab("Email", "email"));
    tools.append(tab(owns(f) ? "Sharing" : "People", "sharing"));
    if (owns(f) && !f.archived) tools.append(tab("Address", "address"));
    const ends = h.el("span", "app-row-ends");
    if (!f.archived) ends.append(button(archiving(name) ?? "Archive", "archive", () => setArchived(name, true), !!doing));
    if (owns(f)) {
      const ask = button("Delete", "delete", () => askDelete(name), !!doing);
      ask.setAttribute("aria-expanded", String(confirming.get(name) === "delete"));
      ends.append(ask);
    }
    if (ends.childElementCount) tools.append(ends);
    item.append(tools);
    if (owns(f) && confirming.get(name) === "delete") item.append(deleteConfirm(f));
    if (section) {
      const panel = h.el("div", "app-row-panel");
      if (section === "appearance") {
        const editor = h.el("div");
        editor.dataset.iconEditor = name;
        panel.append(editor);
        if (shoots(f)) {
          const preview = h.el("section", "app-preview-editor");
          preview.append(h.el("h2", null, "Preview"));
          if (card) { const img = h.el("img", "app-preview-image"); img.alt = ""; img.src = card.url; preview.append(img); }
          preview.append(button(doing === "card" ? "Asking…" : shots.has(name) ? "Taking a new preview…" : "New preview", "card", () => newPreview(name), !!doing || shots.has(name)));
          panel.append(preview);
        }
      } else if (section === "sharing") {
        panel.dataset.shareEditor = name;
      } else if (section === "gardener") {
        panel.dataset.gardenerEditor = name;
        panel.append(gardenerPanel(f));
      } else if (section === "reach") {
        panel.append(reachPanel(f));
      } else if (section === "address") {
        panel.dataset.addressEditor = name;
        panel.append(h.el("p", "muted", "Loading address…"));
      } else if (section === "email") {
        panel.dataset.emailEditor = name;
        panel.append(h.el("p", "muted", "Loading email chute…"));
      }
      item.append(panel);
    }
    const shot = shots.get(name);
    if (shot || doing === "card") {
      const progress = h.el("div", "app-row-progress");
      progress.append(activity(shot ? "Taking a new preview…" : "Requesting preview…", shot?.started ?? busy.get(name).started));
      item.append(progress);
      item.setAttribute("aria-busy", "true");
    }
    const words = said.get(name);
    if (words) { const p = h.el("p", "app-row-said", words); p.setAttribute("role", "status"); item.append(p); }
    const edit = editing.get(name);
    item.dataset.shows = JSON.stringify([f, doing ?? null, archiving(name), words ?? null, card?.url ?? null, address ?? null, shots.has(name), section ?? null, edit ? [true, edit.saving] : null, item.querySelector(".app-row-access")?.textContent ?? null, reach.get(name) ?? null, gardeners.get(name) ?? null, gardenerDrafts.get(name) ?? null, confirming.get(name) ?? null]);
    item.dataset.art = artReadiness(item);
    return item;
  }

  // Delete's confirm, under its row: what goes, and its name typed back
  // before Delete is pressable
  // each delete asked, held at its name's place then (`h.held`, the
  // directory's): its confirm deletes there, or nothing
  const deleteAt = new Map();
  function askDelete(name) {
    if (confirming.get(name) === "delete") {
      confirming.delete(name);
      typed.delete(name);
      deleteAt.delete(name);
    } else {
      confirming.set(name, "delete");
      expanded.delete(name);
      deleteAt.set(name, h.held?.(name) ?? h);
    }
    render();
    page.querySelector(`[data-delete-confirm="${CSS.escape(name)}"] input`)?.focus();
  }
  function deleteConfirm(f) {
    const name = f.name;
    const deleting = busy.get(name)?.kind === "delete";
    const form = h.el("form", "app-delete");
    form.dataset.deleteConfirm = name;
    const matches = (text) => text.trim() === name;
    const field = h.el("label", "app-delete-field");
    const input = h.el("input");
    input.autocomplete = "off";
    input.spellcheck = false;
    input.setAttribute("autocapitalize", "off");
    input.value = typed.get(name) ?? "";
    input.disabled = deleting;
    // one line of words, read as one: its name in it
    const words = h.el("span");
    words.append("Type ", h.el("code", null, name), " to confirm");
    field.append(words, input);
    const sure = button(deleting ? "Deleting…" : "Delete", "delete-sure", null, deleting || !matches(input.value));
    sure.type = "submit";
    sure.classList.add("danger");
    const cancel = button("Cancel", "delete-cancel", () => askDelete(name), deleting);
    input.oninput = () => {
      typed.set(name, input.value);
      sure.disabled = !matches(input.value);
    };
    const actions = h.el("div", "app-delete-actions");
    actions.append(sure, cancel);
    form.append(h.el("p", "app-delete-title", `Delete ${h.titleOf(name)}?`), h.el("p", "muted", "Its pages, data and files go for everyone in it. This can't be undone."), field, actions);
    form.onsubmit = (event) => {
      event.preventDefault();
      if (matches(input.value) && !busy.has(name)) deleteFragment(name);
    };
    return form;
  }

  function sharingFrame(name) {
    const frame = h.el("iframe", "app-sharing-frame");
    frame.title = `Sharing ${h.titleOf(name)}`;
    frame.allow = "clipboard-write";
    frame.src = `/share/${encodeURIComponent(name)}`;
    return frame;
  }

  // In another site's page, the share sheet grants access and shows in no
  // frame of it: a link to the sheet in this home's own tab (embedded.js)
  // (and an app at another place is shared there, in a tab of its own)
  function sharingOwnTab(name) {
    const elsewhere = !!h.elsewhere?.(name);
    const said = h.el("p", "muted app-sharing-own-tab", elsewhere ? "It's shared where it is. " : "Sharing it works in this home's own tab. ");
    const tab = h.el("a", "", elsewhere ? "Open its sharing there" : "Open its sharing in a tab");
    const path = `/share/${encodeURIComponent(name)}`;
    Object.assign(tab, { href: h.atItsPlace ? h.atItsPlace(name, path) : path, target: "_blank", rel: "noopener" });
    said.append(tab);
    return said;
  }

  function mountEditors() {
    for (const host of page.querySelectorAll("[data-icon-editor]")) {
      const name = host.dataset.iconEditor;
      if (!iconEditors.has(name)) iconEditors.set(name, createIconEditor(h, name, h.titleOf(name), h.state.fragments.find((f) => f.name === name), true));
      const editor = iconEditors.get(name).element;
      if (editor.parentElement !== host) host.replaceChildren(editor);
    }
    for (const host of page.querySelectorAll("[data-share-editor]")) {
      const name = host.dataset.shareEditor;
      if (!sharingFrames.has(name)) sharingFrames.set(name, (h.embedded ?? EMBEDDED) || h.elsewhere?.(name) ? sharingOwnTab(name) : sharingFrame(name));
      const frame = sharingFrames.get(name);
      if (frame.parentElement !== host) host.replaceChildren(frame);
    }
    for (const host of page.querySelectorAll("[data-address-editor]")) {
      const name = host.dataset.addressEditor;
      if (!addressEditors.has(name)) addressEditors.set(name, addressEditor(name));
      const editor = addressEditors.get(name);
      if (editor.parentElement !== host) host.replaceChildren(editor);
    }
    for (const host of page.querySelectorAll("[data-email-editor]")) {
      const name = host.dataset.emailEditor;
      const f = h.state.fragments.find((x) => x.name === name);
      if (!f) continue;
      if (!emailEditors.has(name)) emailEditors.set(name, emailEditor(f));
      const editor = emailEditors.get(name);
      if (editor.parentElement !== host) host.replaceChildren(editor);
    }
  }

  function safeHttpsUrl(raw) {
    if (!raw || typeof raw !== "string") return null;
    try {
      const u = new URL(raw);
      return u.protocol === "https:" ? u.href : null;
    } catch {
      return null;
    }
  }

  function copyButton(value, label = "Copy") {
    const b = button(label, "copy-email", async () => {
      try {
        await navigator.clipboard?.writeText(value);
        b.textContent = "Copied";
        setTimeout(() => { if (b.isConnected) b.textContent = label; }, 1500);
      } catch {
        b.textContent = "Copy failed";
        setTimeout(() => { if (b.isConnected) b.textContent = label; }, 1500);
      }
    });
    return b;
  }

  function emailEditor(f) {
    const name = f.name;
    const info = emailInfo.get(name);
    const box = h.el("section", "app-email");
    box.append(h.el("h2", null, "Email chute"));
    if (!info) {
      box.append(h.el("p", "muted", "Loading email chute…"));
      return box;
    }
    if (info.error) {
      box.append(h.el("p", "muted", info.error));
      return box;
    }
    if (!info.configured) {
      box.append(h.el("p", "muted", "Inbound email is not configured on this deployment."));
      return box;
    }

    const addressRow = (labelText, addr, noteText) => {
      const block = h.el("div", "app-email-block");
      block.append(h.el("span", "app-email-label", labelText));
      const line = h.el("div", "app-email-addr");
      line.append(h.el("code", null, addr), copyButton(addr));
      block.append(line);
      if (noteText) block.append(h.el("p", "muted app-email-note", noteText));
      return block;
    };

    if (!owns(f)) {
      if (!info.enabled || !info.address) {
        box.append(h.el("p", "muted", "Email chute is off for this brain. Ask the owner to enable it."));
        return box;
      }
      box.append(addressRow(
        "Team email address",
        info.address,
        `Send from your verified Fragment email to capture into ${info.effectiveWiki ? `${info.effectiveWiki}/raw/email/` : "raw/email/"}.`,
      ));
      return box;
    }

    const message = h.el("p", "app-email-said");
    message.setAttribute("role", "status");
    let saving = false;
    const run = async (fn, working) => {
      if (saving) return;
      saving = true;
      message.replaceChildren(activity(working));
      try {
        const out = await fn();
        emailInfo.set(name, out);
        emailEditors.delete(name);
        render();
      } catch (error) {
        message.textContent = error.message;
        saving = false;
      }
    };

    // Enable / disable switch
    const toggleRow = h.el("div", "app-email-toggle");
    const toggleCopy = h.el("div", "app-email-toggle-copy");
    toggleCopy.append(
      h.el("strong", null, info.enabled ? "Inbound email is on" : "Inbound email is off"),
      h.el("span", "muted", "Emails land in raw/email/ and wait for the Gardener."),
    );
    const toggleBtn = button(info.enabled ? "Disable" : "Enable", "email-toggle", () =>
      run(() => h.api("PUT", `/api/f/${seg(name)}/email`, { enabled: !info.enabled }), info.enabled ? "Disabling…" : "Enabling…"),
    );
    toggleRow.append(toggleCopy, toggleBtn);
    box.append(toggleRow);

    if (info.address) {
      box.append(addressRow(
        "Clean team address",
        info.address,
        "Brain editors can send directly from their verified Fragment email.",
      ));
    }

    // Pending private Gmail forwarding confirmation (owner in person only)
    if (info.gmailConfirmation) {
      const c = info.gmailConfirmation;
      const callout = h.el("div", "app-email-confirm");
      callout.append(h.el("strong", null, "Gmail forwarding confirmation waiting"));
      const detail = [c.from ? `From ${c.from}` : "", c.subject ? `“${c.subject}”` : ""].filter(Boolean).join(" · ");
      if (detail) callout.append(h.el("p", "muted", detail));
      const actions = h.el("div", "app-email-actions");
      if (c.confirmationCode) {
        const codeChip = h.el("span", "app-email-code");
        codeChip.append("Code: ", h.el("code", null, c.confirmationCode));
        actions.append(codeChip, copyButton(c.confirmationCode, "Copy code"));
      }
      const safeUrl = safeHttpsUrl(c.confirmationUrl);
      if (safeUrl) {
        const verify = h.el("a", "quiet app-email-link", "Open Gmail confirmation");
        verify.href = safeUrl;
        verify.target = "_blank";
        verify.rel = "noopener noreferrer";
        actions.append(verify);
      }
      actions.append(button("Dismiss", "email-clear-confirm", () =>
        run(() => h.api("DELETE", `/api/f/${seg(name)}/email/confirmation`), "Dismissing…"),
      ));
      callout.append(actions);
      box.append(callout);
    }

    // Target wiki & extra allowed senders form
    const form = h.el("form", "app-email-form");
    const wikiField = h.el("label", "app-email-field");
    wikiField.append(h.el("span", "app-email-label", "Target wiki"));
    const wikiInput = h.el("input");
    wikiInput.type = "text";
    wikiInput.autocomplete = "off";
    wikiInput.spellcheck = false;
    wikiInput.value = info.wiki ?? "";
    wikiInput.placeholder = info.effectiveWiki ? `Auto (${info.effectiveWiki})` : "Auto (first wiki)";
    if (info.wikis?.length) {
      const listId = `email-wikis-${name.replace(/[^a-z0-9_-]/gi, "_")}`;
      wikiInput.setAttribute("list", listId);
      const dl = h.el("datalist");
      dl.id = listId;
      for (const w of info.wikis) {
        const opt = h.el("option");
        opt.value = w;
        dl.append(opt);
      }
      wikiField.append(wikiInput, dl);
    } else {
      wikiField.append(wikiInput);
    }
    form.append(wikiField);

    const allowField = h.el("label", "app-email-field");
    allowField.append(
      h.el("span", "app-email-label", "Extra allowed senders or domains (one per line)"),
    );
    const allowInput = h.el("textarea");
    allowInput.rows = 3;
    allowInput.spellcheck = false;
    allowInput.placeholder = "alice@example.org\n@partner.org";
    allowInput.value = (info.allowedSenders ?? []).join("\n");
    allowField.append(allowInput);
    form.append(allowField);

    const saveBtn = button("Save settings", "email-save", null);
    saveBtn.type = "submit";
    const formActions = h.el("div", "app-email-actions");
    formActions.append(saveBtn);
    form.append(formActions);
    form.onsubmit = (event) => {
      event.preventDefault();
      const senders = allowInput.value
        .split(/[\n,]+/)
        .map((s) => s.trim())
        .filter(Boolean);
      run(() => h.api("PUT", `/api/f/${seg(name)}/email`, {
        wiki: wikiInput.value.trim(),
        allowedSenders: senders,
      }), "Saving settings…");
    };
    box.append(form);

    // Rotatable forwarding address
    const fwd = h.el("div", "app-email-block app-email-fwd");
    fwd.append(
      h.el("span", "app-email-label", "Rotatable forwarding address"),
      h.el("p", "muted app-email-note", "Forward org inboxes or newsletters here. Rotating immediately revokes the old address."),
    );
    const aliasField = h.el("label", "app-email-field");
    aliasField.append(h.el("span", "app-email-label", "Optional org alias note"));
    const aliasInput = h.el("input");
    aliasInput.type = "text";
    aliasInput.autocomplete = "off";
    aliasInput.spellcheck = false;
    aliasInput.placeholder = "comms@org.example";
    aliasInput.value = info.forwardingAlias ?? "";
    aliasField.append(aliasInput);
    fwd.append(aliasField);

    if (info.forwardingEnabled && info.forwardingAddress) {
      const fwdLine = h.el("div", "app-email-addr");
      fwdLine.append(h.el("code", null, info.forwardingAddress), copyButton(info.forwardingAddress));
      fwd.append(fwdLine);
    }
    const fwdActions = h.el("div", "app-email-actions");
    fwdActions.append(button(
      info.forwardingEnabled ? "Rotate address" : "Enable forwarding address",
      "email-rotate",
      () => run(() => h.api("POST", `/api/f/${seg(name)}/email/rotate`, {
        forwardingAlias: aliasInput.value.trim() || undefined,
      }), info.forwardingEnabled ? "Rotating address…" : "Enabling forwarding…"),
    ));
    if (info.forwardingEnabled) {
      fwdActions.append(button("Save alias", "email-alias-save", () =>
        run(() => h.api("PUT", `/api/f/${seg(name)}/email`, {
          forwardingAlias: aliasInput.value.trim(),
        }), "Saving alias…"),
      ));
      const disableFwd = button("Disable forwarding", "email-fwd-disable", () =>
        run(() => h.api("DELETE", `/api/f/${seg(name)}/email/forwarding`), "Disabling forwarding…"),
      );
      disableFwd.classList.add("danger");
      fwdActions.append(disableFwd);
    }
    fwd.append(fwdActions);
    box.append(fwd);

    // Stats
    const st = info.stats ?? {};
    const statsParts = [
      `Received: ${st.received ?? 0}`,
      `Rejected: ${st.rejected ?? 0}`,
    ];
    box.append(h.el("p", "muted app-email-stats", statsParts.join(" · ")));
    if (st.lastError) box.append(h.el("p", "muted app-email-note", `Last issue: ${st.lastError}`));
    box.append(message);
    return box;
  }

  function addressEditor(name) {
    const info = addressInfo.get(name);
    const box = h.el("div", "app-address-editor");
    box.append(h.el("h2", null, "Public address"));
    if (!info || info.error) {
      box.append(h.el("p", "muted", info?.error ?? "Loading address…"));
      return box;
    }
    if (info.address) {
      const link = h.el("a", "app-address-kept", new URL(info.address.url).host);
      link.href = info.address.url;
      link.target = "_blank";
      link.rel = "noopener";
      box.append(link);
      return box;
    }
    const form = h.el("form", "app-address-form");
    const field = h.el("label", "app-address-field");
    const input = h.el("input");
    input.setAttribute("aria-label", "Public address");
    input.autocomplete = "off";
    input.spellcheck = false;
    input.pattern = "[a-z0-9]+(?:-[a-z0-9]+)*";
    input.maxLength = info.maxLength;
    input.required = true;
    input.value = h.titleOf(name).toLowerCase().replace(/[^a-z0-9]+/g, "-").replace(/^-|-$/g, "").slice(0, info.maxLength);
    field.append(input, h.el("span", null, info.suffix));
    const claim = button("Claim address", "claim-address", null);
    claim.type = "submit";
    const message = h.el("p", "app-address-said");
    message.setAttribute("role", "status");
    form.append(field, claim);
    box.append(form, h.el("p", "muted app-address-note", `First come, first served. This address stays with this ${noun}.`), message);
    form.onsubmit = async (event) => {
      event.preventDefault();
      if (claim.disabled) return;
      claim.disabled = true;
      input.disabled = true;
      message.replaceChildren(activity("Claiming address…"));
      try {
        const out = await h.api("PUT", `/api/f/${seg(name)}/address`, { label: input.value });
        addressInfo.set(name, out);
        addresses.set(name, out.address.url);
        addressEditors.delete(name);
        render();
      } catch (error) {
        message.textContent = error.message;
        claim.disabled = false;
        input.disabled = false;
      }
    };
    return box;
  }

  addEventListener("message", (event) => {
    if (event.origin !== location.origin) return;
    for (const [name, frame] of sharingFrames) {
      if (event.source !== frame.contentWindow) continue;
      if (Number.isFinite(event.data?.height)) frame.style.height = `${Math.max(160, Math.min(1600, event.data.height))}px`;
      if (event.data?.share === "done") {
        expanded.delete(name);
        sharingFrames.delete(name);
        render();
        h.reload().then(() => loadAccess()).then(() => render()).catch(() => {});
      }
    }
  });

  function artReadiness(item) {
    const picture = item.querySelector(".app-row-art .app-picture");
    return JSON.stringify(picture ? [picture.hasAttribute("data-unread"), !!picture.querySelector("img")] : null);
  }

  // Leave connected children in place. Removing/reinserting an iframe's
  // ancestor destroys its document, even when the element itself is reused.
  function updateChildren(parent, next) {
    const kept = new Set(next);
    for (const child of [...parent.childNodes]) if (!kept.has(child)) child.remove();
    let cursor = parent.firstChild;
    for (const child of next) {
      if (child === cursor) cursor = cursor.nextSibling;
      else parent.insertBefore(child, cursor);
    }
  }

  // rows put in place by key, an element kept while it shows the same; the
  // retained art's readiness is read now, not only when its row was made
  function place(box, rows) {
    const was = new Map([...box.children].filter((e) => e.dataset.key).map((e) => [e.dataset.key, e]));
    const next = rows.map((r) => {
      const old = was.get(r.dataset.key);
      if (!old) return r;
      if (old.dataset.shows === r.dataset.shows && artReadiness(old) === r.dataset.art) return old;
      const panel = old.querySelector(":scope > [data-share-editor]");
      const replacement = r.querySelector(":scope > [data-share-editor]");
      if (panel && replacement && panel.dataset.shareEditor === replacement.dataset.shareEditor) {
        // Patch the header/controls around an open sharing view. Its
        // browsing context, typed invite and focus belong to this visit.
        updateChildren(old, [...r.childNodes].map((child) => child === replacement ? panel : child));
        old.dataset.shows = r.dataset.shows;
        old.dataset.art = r.dataset.art;
        if (r.hasAttribute("aria-busy")) old.setAttribute("aria-busy", r.getAttribute("aria-busy"));
        else old.removeAttribute("aria-busy");
        return old;
      }
      return r;
    });
    updateChildren(box, next);
  }

  // a row of buttons, one pressed, drawn anew only when what it says changes
  function choices(box, items, chosen, make) {
    box.hidden = !items.length;
    if (box.dataset.shows !== JSON.stringify(items)) {
      box.dataset.shows = JSON.stringify(items);
      box.replaceChildren(...items.map(make));
    }
    for (const b of box.children) b.setAttribute(b.getAttribute("role") === "tab" ? "aria-selected" : "aria-pressed", String(b.dataset.key === chosen));
  }

  function render() {
    if (!shown) return;
    const all = h.state.fragments.filter(onShelf);
    const view = accessView(all.filter((f) => !f.archived), all.filter((f) => f.archived), { tab, access: accessFilter });
    let list = page.querySelector(".apps-layout > .apps-list");
    let folded = page.querySelector(".apps-archived");
    let tabs = page.querySelector(".apps-tabs");
    let chips = page.querySelector(".apps-filters");
    if (!list) {
      const wrap = h.el("div", "apps-layout");
      const head = h.el("header", "apps-intro");
      head.append(h.el("h1", null, title));
      tabs = h.el("div", "apps-tabs");
      tabs.setAttribute("role", "tablist");
      tabs.setAttribute("aria-label", `Whose ${noun}s`);
      chips = h.el("div", "apps-filters");
      chips.setAttribute("role", "group");
      chips.setAttribute("aria-label", "Your access");
      list = h.el("div", "apps-list");
      list.id = `${shelf}-list`;
      folded = h.el("details", "apps-archived");
      folded.append(h.el("summary"), h.el("div", "apps-list"));
      wrap.append(head, tabs, chips, list, folded);
      page.replaceChildren(wrap);
    }
    // a delete's name being typed or a Gardener control keeps its focus when its row is drawn anew
    const typing = document.activeElement?.closest?.("[data-delete-confirm]")?.dataset.deleteConfirm;
    const gardenerFocus = document.activeElement?.closest?.("[data-gardener-control]")?.dataset.gardenerControl;
    if (access?.error && !page.querySelector(".apps-access-failed")) page.querySelector(".apps-intro").after(h.el("p", "settings-warning apps-access-failed", `Who has access did not load: ${access.error}`));
    if (!access?.error) page.querySelector(".apps-access-failed")?.remove();
    choices(tabs, view.tabs, view.tab, ({ key, text, count }) => {
      const b = h.el("button", "apps-tab", text);
      b.type = "button";
      b.dataset.key = key;
      b.setAttribute("role", "tab");
      b.setAttribute("aria-controls", list.id);
      b.append(h.el("span", "apps-filter-count", String(count)));
      b.onclick = () => { tab = key; render(); };
      return b;
    });
    choices(chips, view.accesses, view.access, ({ key, text, count }) => {
      const b = h.el("button", "apps-filter", text);
      b.type = "button";
      b.dataset.key = key;
      b.append(h.el("span", "apps-filter-count", String(count)));
      b.onclick = () => { accessFilter = key; render(); };
      return b;
    });
    place(list, view.rows.map(row));
    if (!view.rows.length) list.replaceChildren(h.el("p", "muted apps-empty", view.tab === "mine" ? EMPTY.mine : view.tab ? EMPTY[view.access] : empty));
    folded.hidden = !view.archived.length;
    folded.querySelector("summary").textContent = `Archived (${view.archived.length})`;
    place(folded.querySelector(".apps-list"), view.archived.map(row));
    mountEditors();
    const input = typing && page.querySelector(`[data-delete-confirm="${CSS.escape(typing)}"] input`);
    if (input && document.activeElement !== input) input.focus();
    const gardenerControl = gardenerFocus && page.querySelector(`[data-gardener-control="${CSS.escape(gardenerFocus)}"]`);
    if (gardenerControl && !gardenerControl.disabled && document.activeElement !== gardenerControl) gardenerControl.focus();
    hold();
  }

  async function setDock(name, dock) {
    const operation = beginBusy(name, "dock");
    say(name, "");
    render();
    try {
      await h.api("PUT", `/api/fragments/${seg(name)}/dock`, { dock });
      await h.reload();
    } catch (e) {
      say(name, e.message);
    } finally {
      endBusy(name, operation);
      render();
    }
  }

  async function setArchived(name, archived) {
    const operation = beginBusy(name, "archive", archived);
    say(name, "");
    render();
    try {
      await h.api("PUT", `/api/fragments/${seg(name)}/archived`, { archived });
      await h.reload();
    } catch (e) {
      say(name, e.message);
    } finally {
      endBusy(name, operation);
      render();
    }
  }

  // deleted for everyone: its row leaves once the list no longer has it
  async function deleteFragment(name) {
    const operation = beginBusy(name, "delete");
    say(name, "");
    render();
    const at = deleteAt.get(name) ?? h;
    try {
      await at.api("DELETE", `/api/f/${seg(name)}`);
      await h.reload();
      confirming.delete(name);
      typed.delete(name);
      deleteAt.delete(name);
    } catch (e) {
      say(name, e.message);
      // its name another place's now: the confirm asked of the one before closes
      if (at.holds && !at.holds()) {
        confirming.delete(name);
        typed.delete(name);
        deleteAt.delete(name);
      }
    } finally {
      endBusy(name, operation);
      render();
    }
  }

  // a shot asked for: waited for by its report (status's `page.at` from
  // when it was wanted on), then its card read again
  async function newPreview(name) {
    const mine = asks.now(ask);
    const operation = beginBusy(name, "card");
    say(name, "");
    render();
    let asked;
    try {
      asked = await h.api("POST", `/api/f/${seg(name)}/card`);
    } catch (e) {
      if (asks.current(mine)) say(name, e.message);
      return;
    } finally {
      endBusy(name, operation);
      if (asks.current(mine)) render();
    }
    if (!asks.current(mine)) return;
    shots.set(name, { since: asked.since, started: Date.now() });
    render();
    const until = Date.now() + SHOT_WAIT_MS;
    let done = false;
    // bounded: until the report comes, the page closes, or SHOT_WAIT_MS
    while (shown && asks.current(mine) && Date.now() < until) {
      const status = await h.api("GET", `/api/f/${seg(name)}/status`).catch(() => null);
      if (status?.page && status.page.at >= asked.since) { done = true; break; }
      await new Promise((r) => setTimeout(r, 1_000));
    }
    if (!asks.current(mine)) return;
    shots.delete(name);
    await cards.read(name, mine).catch(() => "same");
    if (!asks.current(mine)) return;
    say(name, done ? "" : "The preview is still being taken.");
    render();
  }

  // The row of `name` (the dock's settings for it): its tab chosen, its
  // Appearance open where they may change it, and the row flashed once,
  // kept in view and focused while the rows above it fill in (their
  // addresses, their cards), until the person scrolls, presses or types,
  // or AIM_HELD_MS. One this page does not list, nothing.
  function aim(name) {
    const f = h.state.fragments.find((x) => x.name === name);
    if (!f || !onShelf(f)) return;
    tab = owns(f) ? "mine" : "shared";
    accessFilter = "any";
    if (!f.archived && edits(f)) expanded.set(name, "appearance");
    aimed = { name, at: Date.now(), held: true };
  }
  function hold() {
    if (!aimed?.held || Date.now() - aimed.at > AIM_HELD_MS) return;
    const item = page.querySelector(`.app-row[data-fragment="${CSS.escape(aimed.name)}"]`);
    if (!item) return;
    item.scrollIntoView({ block: "start" });
    // focus nowhere, or on what the page hid (the dock's settings pressed)
    const at = document.activeElement;
    if (!at || at === document.body || !at.checkVisibility()) item.querySelector(".app-row-title")?.focus({ preventScroll: true });
  }
  for (const type of ["wheel", "touchmove", "pointerdown", "keydown"]) page.addEventListener(type, () => { if (aimed) aimed.held = false; }, { passive: true });

  return {
    // shown at `/apps`: the list as it is, who has access, and each card;
    // `focus`, an app's name: its row shown (`aim`, `reveal`)
    async open(focus = null) {
      shown = true;
      asks.ask(ask);
      // preview presentation is a visit's; a Dock or archive mutation is
      // still the one server write this app may have in flight
      for (const [name, operation] of busy) if (operation.kind === "card") busy.delete(name);
      shots.clear();
      page.replaceChildren();
      cards.opened();
      aimed = null;
      if (focus) aim(focus);
      render();
      const reading = cards.load(true).catch(() => {});
      const urls = loadAddresses(true);
      loadReach().catch(() => {});
      loadGardeners().catch(() => {});
      if (await loadAccess()) render();
      await reading;
      await urls;
    },
    close() {
      shown = false;
      asks.ask(ask);
      aimed = null;
      cards.closed();
      shots.clear();
      for (const editor of iconEditors.values()) editor.dispose();
      iconEditors.clear();
      sharingFrames.clear();
      addressEditors.clear();
      emailEditors.clear();
      emailInfo.clear();
      gardenerDrafts.clear();
      editing.clear();
      confirming.clear();
      typed.clear();
    },
    // the list changed: drawn again, who has access asked again when the
    // list says that changed, and new or changed apps' cards read
    async listed() {
      if (!shown) return;
      render();
      cards.load().catch(() => {});
      loadAddresses().catch(() => {});
      if (sharingOf() !== accessed && await loadAccess()) render();
    },
    // a share sheet closed: who has access, and any changed cards, asked again
    async shared() {
      if (!shown) return;
      render();
      cards.load().catch(() => {});
      loadGardeners().catch(() => {});
      if (await loadAccess()) render();
    },
  };
}
