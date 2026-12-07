// The launcher: one input for starting a chat or finding one again. The
// sidebar's +, the phone's top bar + and ⌘K open it (Skyler, 2026-10-12).
// A module of its own beside shell.js, so a launcher full of features
// leaves the shell small (Paul, 2026-10-24).
//
// Empty stays quiet. Words ask the person's search (`GET /api/search`:
// their chats and apps by title and label, then messages, newest first,
// archived ones included): a chat found opens in the middle column, an app
// in the desktop, a message its chat. They also ask what the person knows
// (FIN-238, decision 6: the launcher searches across brains), their brains'
// and Session Archive's own indexes as one (`POST /api/search`, as
// `fragment search --all` asks), and its best few show under Knowledge,
// each a page: a brain's opens at that page, the archive's conversation in
// its reader. It is its own question, asked once typing rests a little
// longer: its answer is drawn as it comes and never holds up the rest, and
// one that fails says so there alone. Enter sends those exact words, and
// the files dropped or pasted beside them, as the first message of a new
// chat with the agent the sidebar's New chat names (`newChatAgent`: the
// open chat's, else their main agent), or the one picked on its row, one
// record however often it is tried (its id, kept). A request for an app is a message like any other:
// their agent makes it. Before their agent runs, the words go to their
// first chat's composer instead (`firstChat`).
//
// Enter goes straight to the chat (`startFromSearch`): the launcher closes
// at once and the middle column is the new chat's while it is made; its
// page loads (`?sent=1`: no new chat's start, only the message once it is
// here) as its files are uploaded and its message posted. A message not
// sent opens the launcher again on its words and files, saying why. Once
// the person gives the middle column another view (a chat, settings,
// Back), the launch changes nothing on screen: its message is still sent,
// and one not sent is a notice, its words and files waiting in the
// launcher's next opening.

import { icon } from "./icons.js";
import { KIND } from "./frame-messages.js";
import { speakers } from "./session-text.js";
import { refusal } from "./limits.js";
import { avatar } from "./agent-identity.js";

// A connection dropped on a file's upload is tried again, as `fragment.blob` does.
const UPLOAD_TRIES = 3;
// The input grows with a long prompt to this, then scrolls; one line at rest.
const INPUT_MAX_PX = 200;
// The search API's hint: eight words, 256 bytes at most.
const HINT_WORDS = 8;
const HINT_MAX_BYTES = 256;
// The knowledge question: the fragments asked at most (proto's
// `search::IN_MAX`), its words' bytes at most (`search::QUERY_MAX_BYTES`;
// both held to theirs by xtask/src/guards.rs), the pages shown, and how long
// typing rests before it is asked (each question is embedded, paid as the
// person).
const KNOWLEDGE_IN_MAX = 32;
const KNOWLEDGE_Q_MAX_BYTES = 1024;
const KNOWLEDGE_SHOWN = 5;
// the hits asked for, so five pages fill once a page's other matches are
// folded into its best (`knownOf`)
const KNOWLEDGE_ASKED = 20;
// the fragments not indexed yet named at most, the rest counted
const UNINDEXED_NAMED = 3;
const KNOWLEDGE_WAIT_MS = 400;
// The agents' pill sliding to the one picked, as the names open and close
// beside it: a little longer than the iOS app's `.snappy(duration: 0.25)`,
// as the web's names move with it. Its curve is an ease-out cubic, the
// names' `cubic-bezier(.33, 1, .68, 1)` in shell.css (--agent-pick-ms too).
const PILL_SLIDE_MS = 300;
const pillEase = (t) => 1 - (1 - t) ** 3;

// What the knowledge question asks: the person's unarchived brains and
// Session Archive shards (including owned archived shards, which remain
// searchable after splitting/archiving), in their list's order. Batched in
// chunks of KNOWLEDGE_IN_MAX by `queryKnowledge` so no shard past 32 is dropped.
export const knowledgeIn = (fragments) =>
  fragments
    .filter((f) => (f.kind === "brain" && !f.archived) || (f.kind === "sessions" && (!f.archived || f.role === "owner" || f.owned === true)))
    .map((f) => f.name);

// Splits eligible knowledge destinations into `POST /api/search` batches of at
// most `KNOWLEDGE_IN_MAX` (proto's `search::IN_MAX`).
export function knowledgeBatches(names, size = KNOWLEDGE_IN_MAX) {
  const groups = [];
  for (let i = 0; i < names.length; i += size) groups.push(names.slice(i, i + size));
  return groups;
}

function compareKnowledgeHits(a, b) {
  const num = (v) => (typeof v === "number" && Number.isFinite(v) ? v : null);
  const sa = num(a.hit.score), sb = num(b.hit.score);
  if (sa !== null && sb !== null && sa !== sb) return sb - sa;
  const ca = num(a.hit.semantic?.cosine), cb = num(b.hit.semantic?.cosine);
  if (ca !== null && cb !== null && ca !== cb) return cb - ca;
  const ba = num(a.hit.lexical?.bm25), bb = num(b.hit.lexical?.bm25);
  if (ba !== null && bb !== null && ba !== bb) return bb - ba;
  const ra = num(a.hit.rank), rb = num(b.hit.rank);
  if (ra !== null && rb !== null && ra !== rb) return ra - rb;
  return a.order - b.order;
}

// Merges one or more `POST /api/search` (`FoundAcross`) batch answers into a
// single ranked answer for `knownOf`. Preserves exact server order for a single
// batch; across multiple batches ranks hits by score, then semantic cosine,
// lexical BM25, rank, and deterministic batch order.
export function mergeKnowledgeAnswers(answers) {
  const list = (answers ?? []).filter(Boolean);
  if (list.length === 0) return { results: [], fragments: [] };
  if (list.length === 1) {
    return {
      results: Array.isArray(list[0].results) ? list[0].results : [],
      fragments: Array.isArray(list[0].fragments) ? list[0].fragments : [],
    };
  }
  const ranked = [];
  const fragments = [];
  for (const ans of list) {
    if (Array.isArray(ans.fragments)) fragments.push(...ans.fragments);
    if (Array.isArray(ans.results)) {
      for (const hit of ans.results) ranked.push({ hit, order: ranked.length });
    }
  }
  ranked.sort(compareKnowledgeHits);
  return { results: ranked.map((entry) => entry.hit), fragments };
}

// Queries all eligible knowledge destinations across `<= KNOWLEDGE_IN_MAX`
// `POST /api/search` batches, merging hits and fragment states (failed batches
// mark their fragments unsearched while preserving hits from succeeded batches;
// if every batch fails, reports `{ failed }`).
export async function queryKnowledge(api, q, names, shown = KNOWLEDGE_SHOWN) {
  const groups = knowledgeBatches(names);
  if (!groups.length) return null;
  const settled = await Promise.allSettled(
    groups.map((batch) => api("POST", "/api/search", { q, in: batch, limit: KNOWLEDGE_ASKED })),
  );
  const answers = [];
  let firstError = null;
  for (let i = 0; i < settled.length; i++) {
    const res = settled[i];
    if (res.status === "fulfilled") {
      answers.push(res.value);
    } else {
      firstError ??= res.reason;
      const message = res.reason?.message ?? String(res.reason ?? "");
      answers.push({ results: [], fragments: groups[i].map((name) => ({ name, state: "failed", message })) });
    }
  }
  if (firstError && settled.every((r) => r.status === "rejected")) {
    return { failed: firstError?.message ?? String(firstError) };
  }
  return knownOf(mergeKnowledgeAnswers(answers), shown);
}
// What a knowledge answer says (`POST /api/search`'s `FoundAcross`): its
// hits, a page's (a fragment's source: a brain's page, an imported
// conversation) best alone, the first the merge ranked, with how many more
// of its sections matched (`more`), `shown` of them; the fragments it could
// not search, which Knowledge names (Alex on #885): one whose `state` is
// `failed` (its index did not answer, or refused), though the answer itself
// came; and those with no index yet (`no_index`: a brain before its pages
// are indexed), named too, quietly. One searched and holding nothing says
// nothing; one denied or missing has left the person's list since it was read.
export function knownOf(answer, shown = KNOWLEDGE_SHOWN) {
  const pages = new Map();
  for (const hit of answer?.results ?? []) {
    const page = JSON.stringify([hit.fragment, hit.source]);
    if (pages.has(page)) pages.get(page).more++;
    else pages.set(page, { ...hit, more: 0 });
  }
  const states = answer?.fragments ?? [];
  return {
    hits: [...pages.values()].slice(0, shown),
    unsearched: states.filter((f) => f.state === "failed").map((f) => ({ name: f.name, message: f.message ?? "" })),
    unindexed: states.filter((f) => f.state === "no_index").map((f) => f.name),
  };
}
// Where a knowledge hit opens: a Session Archive's conversation in the
// middle column, read-only (`/?s=<key>`, session-archive.js; its list when
// the source is no conversation of it); any other fragment's page (a
// brain's) in the desktop, at that page (its viewer's hash route).
export function knownAt(hit, kind) {
  if (kind === "sessions") {
    const key = hit.source.match(/^sessions\/(.+)\.json$/)?.[1];
    return { chat: key ? `/?s=${encodeURIComponent(key)}` : "/" };
  }
  return { app: `/#/${encodeURIComponent(hit.source)}` };
}

/**
 * Makes the launcher, its dialog `#search-dialog` (index.html), and opens it
 * from `#sidebar-new-chat`, `#new-chat` and ⌘K. `shell`: the shell's
 * helpers it uses, as shell.js names them (`$`, `el`, `api`, `seg`,
 * `state`, `byName`, `isChat`, `titleOf`, `chatTitle`, `mark`,
 * `iconOf`, `primaryAgent`, `newChatAgent`, `agentsOwnChat`, `UNTITLED`, `openChat`,
 * `openApp`, `chatFrame`, `composeIn`, `newChat`, `leaveSidebar`,
 * `closeMenu`, `notice`, `prewake`, `originOf`, `dropFrame`: a chat's frame
 * let go with its stand-in), `offers` (what an agent's runtime offers:
 * agent-runtimes.js), and three it reads late:
 * `views()` (how many views the middle column has been given: `openChat`
 * and `openSettings` count them), `busy(name)` (whether a chat's page holds
 * what no storage keeps: files chosen, a voice memo) and `setupChat()` (the
 * first run's chat, or null).
 *
 * Answers `{ open(trigger), agentsRead(), holds() }`: `agentsRead`, after
 * each read of the person's things (an agent read while the launcher is
 * open can start the chat now); `holds`, whether a message of its own is
 * not sent yet (a reload for a new release waits for it).
 */
export function createLauncher(shell) {
  const { $, el, api, seg, state, byName, isChat, titleOf, chatTitle, mark, faceOf, iconOf, primaryAgent, newChatAgent, agentsOwnChat, UNTITLED } = shell;
  const { openChat, openApp, chatFrame, composeIn, newChat, leaveSidebar, closeMenu, notice, prewake, originOf, offers } = shell;
  const input = $("workspace-search");
  const dialog = $("search-dialog");

  let asked = 0;
  let typing = null;
  // The last answers to the words typed: the person's search (`found`), and
  // their knowledge's (`known`: null, nothing to ask; `{pending}`, asked or
  // about to be; `{hits, unsearched}` (`knownOf`); `{failed}`, the question
  // refused whole), each drawn as it comes, the second
  // in a box of its own (`knownBox`) so its answer leaves the rows above it,
  // and the one focused, as they are.
  let found = { fragments: [], messages: [] };
  let known = null;
  let knowing = null;
  let knowAsked = 0;
  const knownBox = el("div", "search-known");
  // what `renderFound` drew: its rows, and the first chat a launch waits on
  let drawn = { count: 0, waiting: null };
  let searchIdentity = null;
  // The agent the person picked for this launch, over `newChatAgent`'s.
  let launchPick = null;
  let searchTrigger = null;
  let launching = false;
  let closingSearch = false;
  // Keep the same chat and record id after an uncertain send, so retry cannot
  // duplicate the first message. This is only the current dialog's draft.
  let pendingLaunch = null;
  // A first chat's words whose handoff lost the middle column while closing.
  let firstChatDraft = null;
  // Why the last send failed, said until the words change.
  let launchError = "";
  // The launcher's files, dropped on it or pasted: sent with its words as
  // the new chat's first message's attachments (docs/chat-records.md,
  // Attachments), each uploaded to the chat once it is made.
  let launchFiles = []; // { file, url }: url, an image's preview

  // Where a hit opens: a chat, or its page; an agent whose runtime offers no
  // page (a Claude agent: agent-runtimes.js) its own chat, and none when it
  // has none, so it is not listed.
  function opensTo(name) {
    if (isChat(name)) return { chat: name };
    if (byName(name)?.kind !== "agent" || offers(name, "profile")) return { app: name };
    const own = agentsOwnChat(name)?.name;
    return own ? { chat: own } : null;
  }
  function openFound(name) {
    const to = opensTo(name);
    closeSearch();
    // a chat picked, as from the sidebar: their computer's start is raced
    if (to?.chat) { openChat(to.chat); prewake(); }
    else if (to) openApp(to.app);
    leaveSidebar();
  }
  // A knowledge hit's page: a brain's in the desktop at that page (its
  // viewer's hash route), a Session Archive conversation in the middle
  // column, read-only (`/?s=<key>`, session-archive.js).
  function openKnown(hit) {
    closeSearch();
    const at = knownAt(hit, byName(hit.fragment)?.kind);
    if (at.chat) { openChat(hit.fragment, true, at.chat); prewake(); }
    else openApp(hit.fragment, at.app);
    leaveSidebar();
  }
  function knownRow(hit) {
    const row = el("button", "row search-result search-known");
    row.type = "button";
    row.dataset.fragment = hit.fragment;
    row.dataset.source = hit.source;
    const text = el("span", "agent-copy");
    text.append(el("span", "label", hit.heading && hit.heading !== hit.title ? `${hit.title} › ${hit.heading}` : hit.title || hit.source));
    // an imported conversation's words said for a person: You, and its agent by name
    const sessions = byName(hit.fragment)?.kind === "sessions";
    const key = sessions ? hit.source.match(/^sessions\/(.+)\.json$/)?.[1] : null;
    const snippet = key ? speakers(hit.snippet, shell.sessionAgent?.(key)) : hit.snippet;
    if (snippet) text.append(el("span", "agent-preview", snippet));
    // its other sections that matched, folded into this one (`knownOf`)
    if (hit.more) text.append(el("span", "search-known-more", `+${hit.more} more ${sessions ? "in this chat" : "on this page"}`));
    row.append(iconOf(hit.fragment), text, el("span", "meta", titleOf(hit.fragment)));
    row.onclick = () => openKnown(hit);
    return row;
  }
  function foundRow(name, preview, extra) {
    if (!opensTo(name)) return null;
    const f = byName(name);
    const row = el("button", "row search-result");
    row.type = "button";
    row.dataset.fragment = name;
    const text = el("span", "agent-copy");
    text.append(el("span", "label", chatTitle(name)));
    if (preview) text.append(el("span", "agent-preview", preview));
    row.append(isChat(name) ? mark(name, "small") : iconOf(name), text);
    if (f?.archived) row.append(el("span", "meta", "Archived"));
    if (extra) row.append(extra);
    row.onclick = () => openFound(name);
    return row;
  }
  const when = (at) => {
    const d = new Date(at);
    return d.toDateString() === new Date().toDateString() ? d.toLocaleTimeString(undefined, { hour: "numeric", minute: "2-digit" }) : d.toLocaleDateString(undefined, { month: "short", day: "numeric" });
  };
  function renderFound() {
    const { fragments, messages } = found;
    const results = $("search-results");
    results.replaceChildren();
    const q = input.value.trim();
    if (!q) return;
    // A new chat is the arrow's (its label names the agent: `sayWhom`, the
    // agents' row under the input picks it); before their agent runs, the
    // words go to their first chat, its row said here.
    const waiting = !canLaunch() && firstChat();
    if (waiting) {
      const action = el("button", "row search-result search-start");
      action.type = "button";
      const glyph = el("span", "search-action-icon");
      glyph.append(icon("newChat"));
      const copy = el("span", "agent-copy");
      copy.append(el("span", "label", `Say it in ${titleOf(waiting)}`), el("span", "agent-preview", q));
      const enter = el("span", "meta search-enter");
      enter.title = "Enter";
      enter.replaceChildren(icon("cornerDownLeft"));
      action.append(glyph, copy, enter);
      action.onclick = startFromSearch;
      results.append(action);
    }
    const groups = [
      ["Chats", fragments.filter((f) => f.kind === "chat").map((f) => foundRow(f.name, f.preview ?? ""))],
      // the desktop's apps and brains, as the Apps and Brains pages list them
      ["Apps", fragments.filter((f) => f.kind === "app").map((f) => foundRow(f.name, ""))],
      ["Brains", fragments.filter((f) => f.kind === "brain").map((f) => foundRow(f.name, ""))],
      // a message in a fragment the list has not shown yet is left out until it has
      ["Messages", messages.filter((m) => byName(m.fragment)).map((m) => {
        const row = foundRow(m.fragment, m.snippet, el("span", "meta", when(m.at)));
        row?.classList.add("search-message");
        if (row) row.dataset.seq = String(m.seq);
        return row;
      }).filter(Boolean)],
    ];
    let count = 0;
    for (const [heading, rows] of groups) {
      if (!rows.length) continue;
      count += rows.length;
      results.append(el("h3", null, heading), ...rows);
    }
    drawn = { count, waiting };
    renderKnown();
  }
  // What they know, below the rest, once it has answered: its hits, and
  // what was not searched (the question refused, or a fragment of it that
  // failed), said there alone. "Nothing found." only once both have
  // answered, all of it searched, and neither found anything.
  function renderKnown() {
    const results = $("search-results");
    const hits = (known?.hits ?? []).filter((h) => byName(h.fragment));
    const unsearched = known?.unsearched ?? [];
    const failed = known?.failed ? `Not searched: ${known.failed}` : unsearched.length ? `Not searched: ${unsearched.map((u) => titleOf(u.name)).join(", ")}` : "";
    const note = failed && el("p", "search-known-failed", failed);
    if (note && unsearched.length) note.title = unsearched.map((u) => `${titleOf(u.name)}: ${u.message}`).join("\n");
    // what holds no index yet (a brain before its pages are), named quietly
    const unindexed = (known?.unindexed ?? []).map(titleOf);
    const waits = unindexed.length > 0 && el("p", "search-known-failed", `Not indexed yet: ${unindexed.slice(0, UNINDEXED_NAMED).join(", ")}${unindexed.length > UNINDEXED_NAMED ? ` and ${unindexed.length - UNINDEXED_NAMED} more` : ""}`);
    const notes = [note, waits].filter(Boolean);
    const rows = hits.length || notes.length ? [el("h3", null, "Knowledge"), ...hits.map(knownRow), ...notes] : [];
    knownBox.replaceChildren(...rows);
    if (rows.length && input.value.trim()) results.append(knownBox);
    else knownBox.remove();
    const none = !drawn.count && !hits.length && !failed && !known?.pending && !canLaunch() && !drawn.waiting;
    $("search-status").textContent = [launchError, input.value.trim() && none ? "Nothing found." : ""].filter(Boolean).join(" ");
    fitSearch();
  }

  // The arrow's label: the agent a new chat is with, as the picked face says.
  function sayWhom() {
    const say = canLaunch() ? `Start a new chat with ${titleOf(state.agents.get(searchIdentity).fragment)}` : "Start a new chat";
    $("search-send").setAttribute("aria-label", say);
    $("search-send").title = say;
  }
  // With more than one agent, the pick of whom a new chat is with (the
  // arrow's label says so), for this launch alone, under the input; with
  // one, none. The iOS app's (HomeView.swift, AgentSegments): the agents'
  // faces in a row, the picked one on a pill with its name, the pill
  // sliding to the next one picked; a long row scrolls. A group of toggle
  // buttons: one tab stop (the picked one), the arrows between them, Enter
  // or Space to pick. Drawn again only when what it shows changes (the
  // agents, the one picked, a send on its way), so typing keeps the row,
  // its scroll and its focus.
  let picked = "";
  function renderPick() {
    const pick = $("search-agents");
    const mine = canLaunch() ? [...state.agents.values()].filter((a) => byName(a.fragment)?.role === "owner") : [];
    const now = mine.length < 2 ? "" : JSON.stringify([mine.map((a) => [a.identity, titleOf(a.fragment)]), searchIdentity, launching]);
    if (now === picked) return;
    picked = now;
    pick.replaceChildren();
    pick.hidden = !now;
    dialog.classList.toggle("has-agents", !!now);
    if (!now) return;
    const track = el("div", "search-agent-track");
    pick.append(track);
    const faces = mine.map((a) => {
      const face = el("button", "search-agent-face");
      face.type = "button";
      face.dataset.identity = a.identity;
      face.setAttribute("aria-label", titleOf(a.fragment));
      face.disabled = launching;
      // the name in a box that opens to it (shell.css): a grid column from
      // 0fr to 1fr, the words clipped inside
      const name = el("span", "search-agent-name");
      const clip = el("span", "search-agent-clip");
      clip.append(el("span", "search-agent-label", titleOf(a.fragment)));
      name.append(clip);
      face.append(avatar(faceOf(a.identity), "small"), name);
      face.onclick = () => choose(face);
      track.append(face);
      return face;
    });
    const shown = (face, on) => {
      face.classList.toggle("on", on);
      face.setAttribute("aria-pressed", String(on));
      face.tabIndex = on ? 0 : -1;
    };
    for (const face of faces) shown(face, face.dataset.identity === searchIdentity);
    // the pill on its way, and where it is drawn now: a pick before it lands
    // slides on from there
    let sliding = 0;
    let at = null;
    function choose(face) {
      const was = faces.find((f) => f.classList.contains("on"));
      if (face === was) return;
      launchPick = face.dataset.identity;
      canLaunch();
      picked = JSON.stringify([mine.map((a) => [a.identity, titleOf(a.fragment)]), searchIdentity, launching]);
      sayWhom();
      // the pill from where it was to the face picked, as the names open
      // and close (their CSS transition): each frame it eases from where it
      // started to where that face is now, so it lands on it as they settle
      const still = matchMedia("(prefers-reduced-motion: reduce)").matches;
      const from = at ?? (was && { left: was.offsetLeft, width: was.offsetWidth });
      for (const f of faces) shown(f, f === face);
      face.scrollIntoView({ block: "nearest", inline: "nearest", behavior: still ? "auto" : "smooth" });
      cancelAnimationFrame(sliding);
      at = null;
      track.querySelector(".search-agent-pill")?.remove();
      for (const f of faces) f.classList.remove("arriving");
      if (!from || still) return;
      const pill = el("span", "search-agent-pill");
      pill.setAttribute("aria-hidden", "true");
      track.prepend(pill);
      face.classList.add("arriving");
      // its width toward the face's once its name is open (the face's
      // padding, its avatar, its words' own width), so it never dips as
      // the names trade places; where it goes, toward where the face is now
      const open = face.offsetWidth - face.querySelector(".search-agent-clip").offsetWidth + face.querySelector(".search-agent-label").offsetWidth;
      const start = performance.now();
      const frame = (now) => {
        const e = pillEase(Math.min(1, (now - start) / PILL_SLIDE_MS));
        at = { left: from.left + (face.offsetLeft - from.left) * e, width: from.width + (open - from.width) * e };
        pill.style.transform = `translateX(${at.left}px)`;
        pill.style.width = `${at.width}px`;
        if (now - start < PILL_SLIDE_MS) sliding = requestAnimationFrame(frame);
        else { at = null; pill.remove(); face.classList.remove("arriving"); }
      };
      frame(start);
    }
    // the arrows move between the faces, Home and End to its ends
    pick.onkeydown = (e) => {
      const at = faces.indexOf(document.activeElement);
      if (at < 0) return;
      const to = { ArrowLeft: at - 1, ArrowRight: at + 1, Home: 0, End: faces.length - 1 }[e.key];
      if (to === undefined) return;
      e.preventDefault();
      const next = faces[Math.max(0, Math.min(faces.length - 1, to))];
      for (const f of faces) f.tabIndex = f === next ? 0 : -1;
      next.focus();
    };
    // leaving the row, its tab stop is the picked face again
    pick.onfocusout = (e) => {
      if (pick.contains(e.relatedTarget)) return;
      for (const f of faces) f.tabIndex = f.classList.contains("on") ? 0 : -1;
    };
  }
  // The person's agent for a new chat (`newChatAgent`, or the one picked),
  // asked again each time (their computer's agents may arrive after the
  // launcher opened); kept while a send is on its way.
  function canLaunch() {
    if (!launching) searchIdentity = (state.agents.has(launchPick) ? launchPick : newChatAgent()?.identity) ?? null;
    return !state.guest && !!searchIdentity && state.agents.has(searchIdentity);
  }
  // Before their agent runs (its first run, or its computer not read yet),
  // the words go to the person's first chat, in its composer, to send there:
  // the chat the first run makes, else their agent's own.
  function firstChat() {
    if (state.guest) return null;
    const setup = shell.setupChat();
    if (setup && byName(setup)) return setup;
    const primary = primaryAgent();
    return primary ? agentsOwnChat(primary.fragment)?.name ?? null : null;
  }
  const canSend = () => canLaunch() || !!firstChat();
  const sendable = () => canSend() && (!!input.value.trim() || (launchFiles.length > 0 && canLaunch()));

  // What a message carries, at most, as the chat's page takes it: the
  // platform's own word as its list last said it (`state.limits`;
  // limits.js), checked again as the files are sent.
  function addFiles(files) {
    launchError = "";
    const limits = state.limits;
    for (const file of files) {
      const why = refusal(limits, [file], launchFiles.length);
      if (why) {
        launchError = why;
        if (launchFiles.length >= limits.filesPerMessage) break;
        continue;
      }
      launchFiles.push({ file, url: file.type.startsWith("image/") ? URL.createObjectURL(file) : null });
    }
    renderFiles();
    updateSearch();
  }
  function dropFile(f) {
    if (f.url) URL.revokeObjectURL(f.url);
    launchFiles = launchFiles.filter((x) => x !== f);
  }
  function clearFiles() {
    for (const f of launchFiles) dropFile(f);
    renderFiles();
  }
  function renderFiles() {
    const box = $("search-files");
    box.hidden = !launchFiles.length;
    dialog.classList.toggle("has-files", !box.hidden);
    box.replaceChildren(...launchFiles.map((f) => {
      const name = f.file.name || "a file";
      const chip = el("span", "search-file");
      chip.title = name;
      if (f.url) {
        const img = el("img");
        img.src = f.url;
        img.alt = "";
        chip.append(img);
      } else {
        const glyph = el("span", "search-file-icon");
        glyph.append(icon("file"));
        chip.append(glyph);
      }
      const remove = el("button", "search-file-remove");
      remove.type = "button";
      remove.append(icon("x"));
      remove.setAttribute("aria-label", `Remove ${name}`);
      remove.onclick = () => {
        if (launching) return;
        dropFile(f);
        renderFiles();
        updateSearch();
        input.focus();
      };
      chip.append(el("span", "search-file-name", name), remove);
      return chip;
    }));
  }
  // One of the launcher's files as one of `chat`'s blobs (`PUT
  // /api/f/{chat}/blobs/{sha256}`, its bytes hashed here): what a record
  // names it by. A dropped connection is tried again: the same bytes under
  // the same hash store nothing twice.
  async function upload(chat, file) {
    const bytes = await file.arrayBuffer();
    const sha256 = [...new Uint8Array(await crypto.subtle.digest("SHA-256", bytes))].map((b) => b.toString(16).padStart(2, "0")).join("");
    const type = file.type || "application/octet-stream";
    for (let attempt = 1; ; attempt++) {
      try {
        await api("PUT", `/api/f/${seg(chat)}/blobs/${sha256}`, bytes, type);
        break;
      } catch (e) {
        // only a dropped connection (fetch's TypeError); an answer stands
        if (!(e instanceof TypeError) || attempt >= UPLOAD_TRIES) throw e;
        await new Promise((resolve) => setTimeout(resolve, 300 * attempt));
      }
    }
    return { sha256, size: bytes.byteLength, type, name: file.name || "" };
  }

  async function search() {
    const q = input.value.trim();
    const mine = ++asked;
    if (!q) {
      found = { fragments: [], messages: [] };
      return renderFound();
    }
    try {
      // A prompt can be longer than the search API's words and bytes. Only
      // the search hint is bounded; the complete prompt is sent to the chat.
      const hint = [...q.split(/\s+/).slice(0, HINT_WORDS).join(" ")];
      while (new TextEncoder().encode(hint.join("")).length > HINT_MAX_BYTES) hint.pop();
      const answer = await api("GET", `/api/search?q=${encodeURIComponent(hint.join(""))}`);
      // a slower answer to an older query never replaces a newer one's
      if (mine === asked) {
        found = { fragments: answer.fragments ?? [], messages: answer.messages ?? [] };
        renderFound();
      }
    } catch (e) {
      if (mine === asked) {
        $("search-status").textContent = e.message;
        fitSearch();
      }
    }
  }
  // What the person knows (`knowledgeIn`); none, nothing asked.
  async function searchKnowledge() {
    const mine = ++knowAsked;
    const names = knowledgeIn(state.fragments);
    const words = [...input.value.trim()];
    while (new TextEncoder().encode(words.join("")).length > KNOWLEDGE_Q_MAX_BYTES) words.pop();
    const q = words.join("").trim();
    if (!names.length || !q) {
      known = null;
      return renderKnown();
    }
    const answer = await queryKnowledge(api, q, names);
    // a slower answer to older words never replaces newer ones'
    if (mine !== knowAsked) return;
    known = answer;
    renderKnown();
  }
  // `text`: what a suggestion asks, in place of the last unsent one
  function openSearch(trigger, text = null) {
    if (dialog.open || launching) return;
    closeMenu(true);
    searchTrigger = trigger;
    // a pick is one launch's: one not sent yet keeps its own
    launchPick = pendingLaunch?.identity ?? null;
    input.value = text ?? pendingLaunch?.text ?? firstChatDraft ?? "";
    firstChatDraft = null;
    updateSearch();
    dialog.showModal();
    // measured once shown: a closed dialog's input has no height
    fitSearch();
    trigger?.setAttribute("aria-expanded", "true");
    input.focus();
  }
  // `launched`: the panel lifts away as the chat it started shows beneath.
  async function closeSearch(force = false, launched = false) {
    if (!dialog.open || closingSearch || launching && !force) return;
    closingSearch = true;
    ++asked;
    clearTimeout(typing);
    const panel = dialog.querySelector(".search-panel");
    // Start at the current visual state, even if Escape interrupts the entrance.
    const animations = matchMedia("(prefers-reduced-motion: reduce)").matches ? [] : [
      dialog.animate([{ opacity: getComputedStyle(dialog).opacity }, { opacity: 0 }], { duration: 280, easing: "cubic-bezier(.4, 0, 1, 1)", fill: "forwards" }),
      panel.animate([{ opacity: getComputedStyle(panel).opacity, transform: getComputedStyle(panel).transform }, { opacity: 0, transform: launched ? "translateY(-10px) scale(1.02)" : "translateY(8px)" }], { duration: launched ? 320 : 240, easing: "cubic-bezier(.4, 0, 1, 1)", fill: "forwards" }),
    ];
    dialog.inert = true;
    await Promise.allSettled(animations.map(animation => animation.finished));
    dialog.close();
    for (const animation of animations) animation.cancel();
    dialog.inert = false;
    closingSearch = false;
  }

  async function startFromSearch() {
    const text = input.value.trim();
    const files = launchFiles.map((f) => f.file);
    if ((!text && !files.length) || launching || closingSearch) return;
    if (!canLaunch()) {
      const chat = firstChat();
      if (!chat || !text) return;
      const view = shell.views();
      await closeSearch(true);
      if (view !== shell.views()) {
        firstChatDraft = text;
        return;
      }
      composeIn(chat, text);
      leaveSidebar();
      return;
    }
    // its files against the platform's word now (its list, read again since
    // they were taken: a deploy may have changed it): refused, they and the
    // words stay, saying why
    const why = refusal(state.limits, files);
    if (why) {
      launchError = why;
      $("search-status").textContent = launchError;
      return;
    }
    launching = true;
    renderPick();
    ++asked;
    clearTimeout(typing);
    const trigger = searchTrigger;
    const closed = closeSearch(true, true);
    if (!state.page) {
      for (const frame of state.frames.values()) frame.hidden = true;
      $("chat-title").textContent = UNTITLED;
    }
    // The middle column is the launch's until the person gives it another
    // view (a chat, settings, Back): from then on what it does late changes
    // nothing on screen, and its message is still sent. A view the launch
    // gives it itself is its own (`view`, taken again).
    let view = shell.views();
    const ours = () => view === shell.views();
    // A chat's frame let go, to load again: never one whose page holds what
    // no storage keeps (`busy`).
    const unload = (name) => {
      if (shell.busy(name)) return;
      // the frame and its stand-in (frame-standin.js), with no chat of it left
      shell.dropFrame(name);
    };
    let name = null;
    try {
      const same = pendingLaunch && pendingLaunch.text === text && pendingLaunch.identity === searchIdentity && pendingLaunch.files.length === files.length && pendingLaunch.files.every((f, i) => f === files[i]);
      if (!same) pendingLaunch = { text, files, identity: searchIdentity, id: crypto.randomUUID(), chat: null };
      pendingLaunch.chat ||= await newChat(searchIdentity, { quiet: true, open: false });
      if (!pendingLaunch.chat) throw new Error("Another new chat is being made; try again in a moment.");
      name = pendingLaunch.chat;
      if (ours()) {
        // a blank chat found again loads again so, its start never showing
        // (one holding a draft stays as it is)
        unload(name);
        chatFrame(name, "/?sent=1");
        openChat(name);
        leaveSidebar();
        view = shell.views();
      }
      // bounded: at most the platform's filesPerMessage (checked above), uploaded together
      const attachments = await Promise.all(files.map((f) => upload(name, f)));
      await api("POST", `/api/f/${seg(name)}/channels/chat`, { id: pendingLaunch.id, body: { text, ...(attachments.length ? { attachments } : {}) } });
      pendingLaunch = null;
      clearFiles();
    } catch (e) {
      // the chat stays, its start shown again (unless it holds a draft, or
      // the person opened it since), for the same message tried again
      const stayed = ours();
      if (name && (stayed || state.current !== name || state.page)) unload(name);
      if (stayed && state.current && !state.page) {
        openChat(state.current, false);
        view = shell.views();
      }
      // a view the person gives the middle column while the launcher still
      // closes (Back) is theirs too
      await closed;
      const mine = ours();
      launching = false;
      // a connection that dropped is fetch's TypeError, in each browser's words
      const unreached = e instanceof TypeError && /fetch|load failed|network/i.test(e.message);
      const why = unreached ? "Finite couldn't be reached: check your connection and try again." : e.message;
      launchError = `Your message wasn't sent. ${why}`;
      // the launcher again on its words where the person still is; moved
      // on, a notice, and its next opening has them
      if (mine) openSearch(trigger, text);
      else notice("Your message wasn't sent", why);
    } finally {
      launching = false;
    }
  }

  // One line at rest, whatever its placeholder; a long prompt grows it.
  function fitSearch() {
    if (!input.offsetParent) return;
    const status = $("search-status").offsetHeight;
    // Nonempty results keep their 16px padding and 1px border beside a status.
    const results = status && $("search-results").children.length ? 17 : 0;
    dialog.style.setProperty("--search-status-room", `${status + results}px`);
    input.style.height = "";
    if (!input.value) return;
    input.style.height = "auto";
    input.style.height = `${Math.min(input.scrollHeight, INPUT_MAX_PX)}px`;
  }
  function updateSearch() {
    ++asked; // Invalidate in-flight responses immediately, before the debounce.
    clearTimeout(typing);
    $("search-status").textContent = launchError;
    fitSearch();
    $("search-send").disabled = !sendable();
    renderPick();
    sayWhom();
    ++knowAsked;
    clearTimeout(knowing);
    found = { fragments: [], messages: [] };
    known = input.value.trim() && knowledgeIn(state.fragments).length ? { pending: true } : null;
    renderFound();
    if (input.value.trim()) {
      typing = setTimeout(search, 150);
      knowing = setTimeout(searchKnowledge, KNOWLEDGE_WAIT_MS);
    }
  }

  for (const id of ["sidebar-new-chat", "new-chat"]) {
    $(id).setAttribute("aria-keyshortcuts", "Meta+K Control+K");
    $(id).dataset.tooltip = "Search or start a new chat (⌘K)";
    $(id).setAttribute("aria-haspopup", "dialog");
    $(id).setAttribute("aria-controls", "search-dialog");
    $(id).setAttribute("aria-expanded", "false");
    $(id).onclick = () => openedByPerson($(id));
  }
  addEventListener("keydown", (e) => {
    if (e.isComposing || e.repeat || !(e.metaKey || e.ctrlKey) || e.altKey || e.shiftKey || e.code !== "KeyK" || $("layout").hidden) return;
    e.preventDefault();
    if (dialog.open) { input.focus(); return; }
    openedByPerson($("sidebar-new-chat"));
  });
  // The person's own opening, in the shell (its button, ⌘K): the
  // computer starts waking as they type, not when they send. A framed
  // page's ask (below) opens it and wakes nothing: a page may send it on
  // its own, late, with no key pressed.
  function openedByPerson(trigger) {
    openSearch(trigger);
    prewake();
  }
  // Keyboard events inside the chat iframe cannot bubble to the desktop.
  addEventListener("message", async event => {
    if (event.data?.fragment !== KIND.openLauncher || $("layout").hidden) return;
    const frame = [...document.querySelectorAll("iframe[data-fragment]")].find(f => f.contentWindow === event.source);
    const name = frame?.dataset.fragment;
    if (!name || !byName(name) || document.activeElement !== frame) return;
    try { if (event.origin !== await originOf(name)) return; } catch { return; }
    if (frame.contentWindow === event.source && document.activeElement === frame) openSearch($("sidebar-new-chat"));
  });
  // closed by a press on its empty space, begun and let go there: a
  // selection dragged across the box, either way, keeps what was typed
  let pressedOn = null;
  dialog.addEventListener("pointerdown", (e) => { pressedOn = e.target; }, true);
  dialog.addEventListener("click", (e) => {
    if (e.target === dialog && pressedOn === dialog && document.elementFromPoint(e.clientX, e.clientY) === dialog) closeSearch();
  });
  dialog.addEventListener("cancel", (e) => { e.preventDefault(); closeSearch(); });
  dialog.addEventListener("close", () => {
    // files are a draft of this opening's, as its words are, and what was
    // said of them (a send's, kept until it is sent)
    if (!launching && !pendingLaunch) {
      clearFiles();
      launchError = "";
    }
    ++asked;
    clearTimeout(typing);
    searchTrigger?.setAttribute("aria-expanded", "false");
  });
  // Files dragged over the launcher drop into it, for a person whose agent
  // runs (a new chat takes them); dropped anywhere else in it, they never
  // open in the page.
  let dragDepth = 0;
  const hasFiles = (e) => [...(e.dataTransfer?.types ?? [])].includes("Files");
  const takesFiles = () => canLaunch() && !launching;
  dialog.addEventListener("dragenter", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    if (dragDepth++ === 0 && takesFiles()) dialog.classList.add("dropping");
  });
  dialog.addEventListener("dragover", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    e.dataTransfer.dropEffect = takesFiles() ? "copy" : "none";
  });
  dialog.addEventListener("dragleave", (e) => {
    if (!hasFiles(e) || --dragDepth > 0) return;
    dragDepth = 0;
    dialog.classList.remove("dropping");
  });
  dialog.addEventListener("drop", (e) => {
    if (!hasFiles(e)) return;
    e.preventDefault();
    dragDepth = 0;
    dialog.classList.remove("dropping");
    if (takesFiles()) addFiles([...e.dataTransfer.files]);
    input.focus();
  });
  input.addEventListener("paste", (e) => {
    const files = [...(e.clipboardData?.files ?? [])];
    if (!files.length || !takesFiles()) return;
    e.preventDefault();
    addFiles(files);
  });
  $("search-form").onsubmit = (e) => { e.preventDefault(); startFromSearch(); };
  input.addEventListener("input", () => { launchError = ""; updateSearch(); });
  input.addEventListener("keydown", (e) => {
    if (e.isComposing) return;
    const first = $("search-results").querySelector("button");
    // down from the input's last line goes to the results; Shift+Enter is a new line
    if (e.key === "ArrowDown" && first && input.selectionEnd === input.value.length) { e.preventDefault(); first.focus(); }
    if (e.key === "Enter" && !e.shiftKey) { e.preventDefault(); if (sendable()) startFromSearch(); else first?.click(); }
  });
  $("search-results").addEventListener("keydown", (e) => {
    if (!["ArrowDown", "ArrowUp"].includes(e.key)) return;
    const rows = [...$("search-results").querySelectorAll("button")];
    const index = rows.indexOf(document.activeElement);
    if (index < 0) return;
    e.preventDefault();
    if (e.key === "ArrowUp" && index === 0) input.focus();
    else rows[Math.min(rows.length - 1, index + (e.key === "ArrowDown" ? 1 : -1))]?.focus();
  });

  return {
    open: openSearch,
    // Words typed elsewhere (the desktop's Ask for an app), to `identity`
    // (the agent that window names): sent as this input's Enter sends
    // them, a new chat's first message, or, before their agent runs, put
    // in their first chat's composer; one not sent opens the launcher on
    // them, saying why. Says "sent", "busy" (the launcher's own message is
    // on its way, or waiting: a message not sent, its files, opened here
    // to finish first, never mixed with these words, which stay where they
    // were typed) or "none" (no agent to ask). A first chat's words waiting
    // (`firstChatDraft`) are left as they are, for the launcher's next
    // opening: these words never touch them.
    send(text, identity) {
      if (dialog.open || launching || closingSearch) return "busy";
      if (pendingLaunch || launchFiles.length) {
        openSearch(null);
        return "busy";
      }
      launchPick = identity;
      searchTrigger = null;
      input.value = text;
      if (!canSend()) return "none";
      startFromSearch();
      return "sent";
    },
    agentsRead() {
      if (dialog.open && !launching) { $("search-send").disabled = !sendable(); renderPick(); sayWhom(); }
    },
    holds: () => !!(pendingLaunch || firstChatDraft),
  };
}
