import { markdown, withoutFrontMatter } from "./__markdown.js";

const statusEl = document.getElementById("status");
const entriesEl = document.getElementById("entries");

// Follow the shell's theme message when framed inside finite.chat.
addEventListener("message", (event) => {
  const d = event.data;
  const mode = d?.mode ?? d?.theme;
  if (d?.fragment === "theme" && (mode === "light" || mode === "dark")) {
    document.documentElement.dataset.theme = mode;
  }
});

function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

function findEntryForHash(entries, rawHash) {
  const key = rawHash.replace(/^#/, "").trim();
  if (!key) return null;
  return entries.find((e) => e.id === key || (Array.isArray(e.versions) && e.versions.includes(key))) ?? null;
}

function focusHash(entries) {
  for (const node of entriesEl.querySelectorAll(".entry.highlighted")) node.classList.remove("highlighted");
  const match = findEntryForHash(entries, location.hash);
  if (!match) return;
  const card = document.getElementById(match.id);
  if (!card) return;
  card.classList.add("highlighted");
  card.scrollIntoView({ behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth", block: "start" });
}

async function render() {
  try {
    const res = await fetch("./entries/index.json", { cache: "no-cache" });
    if (!res.ok) throw new Error(`Could not load entries (${res.status})`);
    const data = await res.json();
    const entries = Array.isArray(data?.entries) ? data.entries : [];
    if (!entries.length) {
      statusEl.textContent = "No updates published yet.";
      return;
    }
    const bodies = await Promise.all(
      entries.map(async (entry) => {
        if (!entry.file) return entry.body || "";
        const r = await fetch(`./entries/${encodeURIComponent(entry.file)}`, { cache: "no-cache" });
        return r.ok ? r.text() : "";
      }),
    );
    const cards = entries.map((entry, idx) => {
      const article = el("article", "entry");
      article.id = entry.id || `entry-${idx}`;
      const meta = el("div", "entry-meta");
      if (entry.date) meta.append(el("time", "entry-date", entry.date));
      for (const tag of Array.isArray(entry.tags) ? entry.tags : []) meta.append(el("span", "tag", String(tag)));
      const permalink = el("a", "anchor-link", `#${article.id}`);
      permalink.href = `#${encodeURIComponent(article.id)}`;
      meta.append(permalink);
      article.append(meta, el("h2", null, entry.title || article.id));
      if (entry.summary) article.append(el("p", "entry-summary", entry.summary));
      const body = el("div", "entry-body");
      const text = withoutFrontMatter(bodies[idx] || "");
      if (text.trim()) body.append(markdown(text));
      article.append(body);
      return article;
    });
    entriesEl.replaceChildren(...cards);
    statusEl.hidden = true;
    focusHash(entries);
    addEventListener("hashchange", () => focusHash(entries));
  } catch (err) {
    statusEl.textContent = err?.message || "Could not load updates.";
  }
}

render();
