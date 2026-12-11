// The person's Session Archive (templates/sessions/README.md): its chats,
// newest first, as its chats' index lists them (`index/chat.json`, read
// with this page's session), which the History page lists with the
// person's chats (history-page.js; Paul, 2026-10-31: in place of a
// sidebar section of their own). One opens in the middle column,
// read-only: the archive's own page for it (`/?s=<key>`), framed as a chat
// is; the archive's page lists the rest, its scheduled runs and side tasks
// folded away. The archive is the one fragment of kind `sessions` the
// person owns; the shell makes none (`fragment session import` does).
//
// The index is read again as the person's list is read (each change it
// tells this page of) at most once a minute, at once when the archive is
// new to this page, and as the page comes back into view: an import moves
// the archive's files and not their list.
// `changed`: the index read again, or the conversation open in it moved.
//
// History's search asks the archive's own search too (`search`), which
// each import writes (templates/sessions/README.md, Search): its chats
// whose words hold the question, best first.
import { KIND } from "./frame-messages.js";

// Results a search asks the archive for (the API's most: RESULTS_MAX)
const SEARCH_LIMIT = 50;
const SESSION_SOURCE = /^sessions\/([^/]+)\.json$/;

// A search's results as the archive's conversations, best first: each
// once, its key from its source (`sessions/<key>.json`) and its best
// snippet; a result of any other source left out.
export function foundSessions(results) {
  const found = new Map();
  for (const r of results ?? []) {
    const key = typeof r?.source === "string" ? SESSION_SOURCE.exec(r.source)?.[1] : undefined;
    if (key && !found.has(key)) found.set(key, typeof r.snippet === "string" ? r.snippet : "");
  }
  return [...found].map(([key, snippet]) => ({ key, snippet }));
}

// Merges `index/chat.json` entries across one or more owned Session Archive
// shards, keeping the newest copy per key and tagging each entry with its
// owning shard (`_archive`) so `openSession` opens the exact shard holding it.
export function mergeArchiveEntries(shardLists) {
  const byKey = new Map();
  for (const { name, sessions } of shardLists ?? []) {
    for (const entry of sessions ?? []) {
      if (!entry?.key) continue;
      const prev = byKey.get(entry.key);
      const curAt = entry.ended_at || entry.started_at || "";
      const prevAt = prev ? (prev.ended_at || prev.started_at || "") : "";
      if (!prev || curAt >= prevAt) byKey.set(entry.key, { ...entry, _archive: name });
    }
  }
  return [...byKey.values()].sort((a, b) => (b.ended_at || b.started_at || "").localeCompare(a.ended_at || a.started_at || ""));
}

export function createSessionArchive({
  api, ui: { renderHeading }, data: { allFragments, own, seg },
  selection: { getFrame }, navigation: { openChat, leaveSidebar }, continuing, store, changed,
}) {
  const READ_EVERY_MS = 60_000;
  const read = { names: [], at: 0, asked: 0, partial: false, byShard: new Map(), entries: [] };
  let open = null;

  const archivesOf = () => allFragments().filter((f) => f.kind === "sessions" && own(f)).map((f) => f.name).sort();

  async function load(force = false) {
    const names = archivesOf();
    if (!names.length) {
      read.asked++;
      read.names = [];
      read.partial = false;
      read.byShard.clear();
      read.entries = [];
      return changed();
    }
    const same = names.length === read.names.length && names.every((n, i) => n === read.names[i]);
    if (!force && same && !read.partial && Date.now() - read.at < READ_EVERY_MS) return;
    const mine = ++read.asked;
    read.at = Date.now();
    // Track index results per shard so a temporarily unavailable shard keeps
    // its last successful entries instead of hiding healthy shards.
    const fetched = await Promise.all(names.map(async (name) => {
      const index = await api("GET", `/api/f/${seg(name)}/file?path=${encodeURIComponent("index/chat.json")}`).catch((e) => (e.status === 404 ? { sessions: [] } : null));
      return index ? { name, sessions: Array.isArray(index.sessions) ? index.sessions : [] } : null;
    }));
    if (mine !== read.asked) return;
    const active = new Set(names);
    for (const name of read.byShard.keys()) {
      if (!active.has(name)) read.byShard.delete(name);
    }
    let anyFailed = false;
    for (let i = 0; i < names.length; i++) {
      if (fetched[i]) read.byShard.set(names[i], fetched[i].sessions);
      else anyFailed = true;
    }
    read.partial = anyFailed;
    read.names = names;
    read.entries = mergeArchiveEntries([...read.byShard].map(([name, sessions]) => ({ name, sessions })));
    changed();
  }
  document.addEventListener("visibilitychange", () => {
    if (!document.hidden) load().catch(() => {});
  });

  // The archive's page says which conversation it shows (its `?s=`, or none
  // for its list) as it loads, the person moving in it too, answering the
  // theme this page sends each frame: the heading follows.
  // It asks to continue one (`continue`): the shell asks with which agent
  // (continue.js), as the person.
  addEventListener("message", (e) => {
    const d = e.data;
    if (d?.fragment !== KIND.sessionArchive || !read.names.length) return;
    const sender = read.names.find((n) => e.source === getFrame(n)?.contentWindow);
    if (!sender) return;
    if (typeof d.continue === "string") return void continuing.ask({ archive: sender, key: d.continue }, read.entries.find((x) => x.key === d.continue)?.title);
    open = typeof d.key === "string" ? d.key : null;
    renderHeading();
  });

  // its chats whose words hold `q`, as `{ hits: foundSessions(...), failed }`
  // (best first, plus any per-shard or per-batch errors so healthy hits stay
  // visible alongside partial failures); none without an archive, or on a host
  // without search (404). By their words alone (`lexical`), as History filters
  // the person's own chats: a search by meaning answers its nearest whatever
  // they hold, so it would filter out none.
  async function search(q) {
    if (!read.names.length) return { hits: [], failed: [] };
    if (read.names.length === 1) {
      const found = await api("POST", `/api/f/${seg(read.names[0])}/search`, { q, limit: SEARCH_LIMIT, mode: "lexical", fields: { kind: "chat" } }).catch((e) => (e.status === 404 ? null : Promise.reject(e)));
      return { hits: foundSessions(found?.results), failed: [] };
    }
    const groups = [];
    for (let i = 0; i < read.names.length; i += 32) groups.push(read.names.slice(i, i + 32));
    const settled = await Promise.allSettled(
      groups.map((names) =>
        api("POST", "/api/search", { q, in: names, limit: SEARCH_LIMIT, mode: "lexical", fields: { kind: "chat" } }).catch((e) => (e.status === 404 ? null : Promise.reject(e))),
      ),
    );
    const failed = [];
    const results = [];
    for (let i = 0; i < settled.length; i++) {
      const outcome = settled[i];
      if (outcome.status === "rejected") {
        failed.push(outcome.reason?.message ?? String(outcome.reason));
        continue;
      }
      const ans = outcome.value;
      if (!ans) continue;
      for (const f of ans.fragments ?? []) {
        if (f.state === "failed") failed.push(f.message ? `${f.name}: ${f.message}` : f.name);
      }
      if (Array.isArray(ans.results)) results.push(...ans.results);
    }
    results.sort((a, b) => (b.score ?? 0) - (a.score ?? 0));
    return { hits: foundSessions(results), failed };
  }

  // one conversation (its key), or with none the archive's list
  function openSession(key) {
    if (!read.names.length) return;
    const entry = key ? read.entries.find((x) => x.key === key) : null;
    const target = entry?._archive ?? read.names[0];
    open = key;
    openChat(target, true, key ? `/?s=${encodeURIComponent(key)}` : "/");
  }

  // what the middle column's heading says while the archive is open there
  const title = () => read.entries.find((e) => e.key === open)?.title || "Session Archive";

  return { load, title, archive: () => read.names[0] ?? null, archives: () => read.names, entries: () => read.entries, openSession, search };
}
