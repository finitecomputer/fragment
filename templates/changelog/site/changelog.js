import { markdown, resolvePath, scheme, withoutFrontMatter } from "./__markdown.js";

const VIDEO_EXT = /\.(mp4|webm|mov)(?:[?#].*)?$/i;
const ISO_DATE = /^\d{4}-\d{2}-\d{2}$/;

/**
 * Safely resolve a same-origin media path for a changelog entry.
 * Accepts relative local paths (resolved against `baseDir`, e.g. "" or "entries")
 * and fragment blobs (`__blob/<64-hex>`). Rejects every scheme (`https:`, `http:`,
 * `javascript:`, `data:`, `blob:`, etc.) so viewing a release makes zero remote loads.
 */
export function safeMediaUrl(raw, baseDir = "") {
  const s = String(raw ?? "").trim();
  if (!s || /[\x00-\x20\x7f]/.test(s)) return null;
  if (scheme(s) !== null) return null;
  if (s.startsWith("//")) return null;
  const blobMatch = s.match(/^(?:\.?\/)?(__blob\/[0-9a-f]{64})$/i);
  if (blobMatch) return `./${blobMatch[1].toLowerCase()}`;
  const normalized = resolvePath(baseDir, s);
  if (!normalized) return null;
  return `./${normalized}`;
}

/**
 * Safely resolve a markdown entry file path under `entries/`, encoding each
 * path segment so subfolder entries (e.g. `2026/12-04.md`) work cleanly.
 */
export function safeEntryFileUrl(raw) {
  const s = String(raw ?? "").trim();
  if (!s || /[\x00-\x20\x7f]/.test(s) || scheme(s) !== null || s.startsWith("//")) return null;
  const normalized = resolvePath("entries", s);
  if (!normalized || !normalized.startsWith("entries/")) return null;
  return `./${normalized.split("/").map(encodeURIComponent).join("/")}`;
}

export function isVideoUrl(url) {
  return typeof url === "string" && VIDEO_EXT.test(url);
}

/**
 * Pick the active source for a media item given `"light"` or `"dark"` mode.
 * Items may be a plain string or `{ src, lightSrc?, darkSrc?, type?, alt?, caption?, poster? }`.
 */
export function normalizeMediaItem(raw, baseDir = "") {
  if (!raw) return null;
  const obj = typeof raw === "string" ? { src: raw } : raw;
  if (typeof obj !== "object") return null;
  const fallback = safeMediaUrl(obj.src, baseDir);
  const light = safeMediaUrl(obj.lightSrc, baseDir);
  const dark = safeMediaUrl(obj.darkSrc, baseDir);
  const any = fallback || dark || light;
  if (!any) return null;
  const declared = String(obj.type ?? obj.kind ?? "").trim().toLowerCase();
  const isVideo = declared === "video" || (declared !== "image" && isVideoUrl(any));
  return {
    src: fallback || any,
    lightSrc: light || fallback || any,
    darkSrc: dark || fallback || any,
    poster: safeMediaUrl(obj.poster, baseDir),
    isVideo,
    alt: String(obj.alt ?? obj.caption ?? "").trim(),
    caption: String(obj.caption ?? "").trim(),
  };
}

export function pickMediaSrc(item, mode) {
  if (!item) return null;
  return mode === "light" ? (item.lightSrc || item.src) : (item.darkSrc || item.src);
}

export function findEntryForHash(entries, rawHash) {
  const key = String(rawHash ?? "").replace(/^#/, "").trim();
  if (!key) return null;
  return entries.find((e) => e.id === key || (Array.isArray(e.versions) && e.versions.includes(key))) ?? null;
}

/** Whether `version` adds information beyond the entry's date / id. */
export function displayVersion(entry) {
  const v = String(entry?.version ?? "").trim();
  if (!v) return "";
  const norm = (s) => String(s ?? "").toLowerCase().replace(/^v/, "").replace(/[.\-/\s]/g, "");
  if (norm(v) === norm(entry?.id)) return "";
  return v;
}

function currentTheme() {
  const explicit = typeof document !== "undefined" ? document.documentElement.dataset.theme : "";
  if (explicit === "light" || explicit === "dark") return explicit;
  if (typeof matchMedia === "function" && matchMedia("(prefers-color-scheme: light)").matches) return "light";
  return "dark";
}

function el(tag, cls, text) {
  const node = document.createElement(tag);
  if (cls) node.className = cls;
  if (text !== undefined) node.textContent = text;
  return node;
}

function initChangelog() {
  const statusEl = document.getElementById("status");
  const entriesEl = document.getElementById("entries");
  const filtersEl = document.getElementById("filters");
  const mainEl = document.querySelector("main");
  const lightboxEl = document.getElementById("lightbox");
  const lightboxStage = lightboxEl?.querySelector(".lightbox-stage");
  const lightboxImg = document.getElementById("lightbox-img");
  const lightboxCaption = document.getElementById("lightbox-caption");
  const lightboxCounter = document.getElementById("lightbox-counter");
  const lightboxPrev = document.getElementById("lightbox-prev");
  const lightboxNext = document.getElementById("lightbox-next");
  const lightboxClose = document.getElementById("lightbox-close");
  if (!statusEl || !entriesEl) return;

  try {
    if (window.self !== window.top) document.body.classList.add("is-framed");
  } catch {
    document.body.classList.add("is-framed");
  }

  const themedNodes = [];
  let activeLightbox = { items: [], index: 0, opener: null };

  function syncThemedVisuals() {
    const mode = currentTheme();
    for (const ref of themedNodes) {
      const next = pickMediaSrc(ref.item, mode);
      if (next && ref.el.getAttribute("src") !== next) ref.el.src = next;
    }
    if (lightboxEl && !lightboxEl.hidden && activeLightbox.items.length) {
      const cur = activeLightbox.items[activeLightbox.index];
      const next = pickMediaSrc(cur, mode);
      if (next) lightboxImg.src = next;
    }
  }

  // Follow the shell's theme message when framed inside finite.chat.
  addEventListener("message", (event) => {
    const d = event.data;
    const mode = d?.mode ?? d?.theme;
    if (d?.fragment === "theme" && (mode === "light" || mode === "dark")) {
      document.documentElement.dataset.theme = mode;
      syncThemedVisuals();
    }
  });
  if (typeof matchMedia === "function") {
    matchMedia("(prefers-color-scheme: dark)").addEventListener?.("change", syncThemedVisuals);
  }

  function showLightboxItem() {
    const { items, index } = activeLightbox;
    const item = items[index];
    if (!item || !lightboxEl) return;
    lightboxImg.src = pickMediaSrc(item, currentTheme()) || item.src;
    lightboxImg.alt = item.alt || item.caption || "";
    lightboxCaption.textContent = item.caption || item.alt || "";
    lightboxCaption.hidden = !lightboxCaption.textContent;
    lightboxCounter.textContent = items.length > 1 ? `${index + 1} / ${items.length}` : "";
    lightboxPrev.hidden = items.length <= 1;
    lightboxNext.hidden = items.length <= 1;
    lightboxPrev.disabled = index <= 0;
    lightboxNext.disabled = index >= items.length - 1;
  }

  function openLightbox(items, index, opener) {
    if (!lightboxEl || !items.length) return;
    activeLightbox = { items, index, opener };
    showLightboxItem();
    if (mainEl) mainEl.inert = true;
    lightboxEl.hidden = false;
    lightboxClose?.focus();
  }

  function closeLightbox() {
    if (!lightboxEl || lightboxEl.hidden) return;
    lightboxEl.hidden = true;
    if (mainEl) mainEl.inert = false;
    lightboxImg.removeAttribute("src");
    activeLightbox.opener?.focus?.();
    activeLightbox = { items: [], index: 0, opener: null };
  }

  lightboxClose?.addEventListener("click", closeLightbox);
  lightboxPrev?.addEventListener("click", () => {
    if (activeLightbox.index > 0) {
      activeLightbox.index -= 1;
      showLightboxItem();
    }
  });
  lightboxNext?.addEventListener("click", () => {
    if (activeLightbox.index < activeLightbox.items.length - 1) {
      activeLightbox.index += 1;
      showLightboxItem();
    }
  });
  lightboxEl?.addEventListener("click", (ev) => {
    if (ev.target === lightboxEl || ev.target === lightboxStage) closeLightbox();
  });
  addEventListener("keydown", (ev) => {
    if (!lightboxEl || lightboxEl.hidden) return;
    if (ev.key === "Escape") closeLightbox();
    else if (ev.key === "ArrowLeft" && activeLightbox.index > 0) {
      activeLightbox.index -= 1;
      showLightboxItem();
    } else if (ev.key === "ArrowRight" && activeLightbox.index < activeLightbox.items.length - 1) {
      activeLightbox.index += 1;
      showLightboxItem();
    }
  });

  function buildVisualFigure(item, entryGallery, isHero = false) {
    const figure = el("figure", isHero ? "visual-figure entry-hero" : "visual-figure");
    const activeSrc = pickMediaSrc(item, currentTheme());
    if (item.isVideo || isVideoUrl(activeSrc)) {
      const frame = el("div", "visual-frame is-video");
      const video = document.createElement("video");
      video.src = activeSrc;
      video.controls = true;
      video.playsInline = true;
      video.preload = "metadata";
      if (item.poster) video.poster = item.poster;
      if (item.alt) video.setAttribute("aria-label", item.alt);
      frame.append(video);
      figure.append(frame);
    } else {
      const idx = entryGallery.length;
      entryGallery.push(item);
      const frame = el("button", "visual-frame");
      frame.type = "button";
      frame.setAttribute("aria-label", item.alt ? `Enlarge: ${item.alt}` : "Enlarge visual");
      const img = document.createElement("img");
      img.src = activeSrc;
      img.alt = item.alt;
      img.loading = isHero ? "eager" : "lazy";
      img.decoding = "async";
      themedNodes.push({ item, el: img });
      frame.append(img);
      frame.addEventListener("click", () => openLightbox(entryGallery, idx, frame));
      figure.append(frame);
    }
    if (item.caption) {
      figure.append(el("figcaption", "visual-caption", item.caption));
    }
    return figure;
  }

  /**
   * Upgrade standalone markdown `<p><img ...></p>` blocks into styled,
   * click-to-zoom `<figure class="visual-figure">` elements. Only renders a
   * visible `<figcaption>` when an explicit markdown title is provided.
   */
  function enhanceInlineImages(bodyEl, entryGallery) {
    const paragraphs = Array.from(bodyEl.querySelectorAll("p"));
    for (const p of paragraphs) {
      const meaningful = Array.from(p.childNodes).filter(
        (n) => !(n.nodeType === Node.TEXT_NODE && !n.textContent.trim()),
      );
      if (meaningful.length !== 1 || meaningful[0].nodeName !== "IMG") continue;
      const img = meaningful[0];
      const src = img.getAttribute("src");
      if (!src) continue;
      const item = {
        src,
        lightSrc: src,
        darkSrc: src,
        poster: null,
        isVideo: false,
        alt: img.alt || "",
        caption: img.title || "",
      };
      p.replaceWith(buildVisualFigure(item, entryGallery, false));
    }
  }

  function focusHash(entries) {
    for (const node of entriesEl.querySelectorAll(".entry.highlighted")) node.classList.remove("highlighted");
    const match = findEntryForHash(entries, location.hash);
    if (!match) return;
    const card = document.getElementById(match.id);
    if (!card) return;
    if (card.hidden) {
      // Clear any active tag filter if the deep-linked entry was filtered out.
      for (const c of entriesEl.querySelectorAll(".entry")) c.hidden = false;
      for (const btn of filtersEl?.querySelectorAll(".filter-tab") ?? []) {
        btn.setAttribute("aria-pressed", btn.dataset.tag === "" ? "true" : "false");
      }
    }
    card.classList.add("highlighted");
    card.scrollIntoView({ behavior: matchMedia("(prefers-reduced-motion: reduce)").matches ? "auto" : "smooth", block: "start" });
  }

  function renderFilters(entries) {
    if (!filtersEl) return;
    const tags = [];
    for (const entry of entries) {
      for (const t of Array.isArray(entry.tags) ? entry.tags : []) {
        const s = String(t).trim();
        if (s && !tags.includes(s)) tags.push(s);
      }
    }
    if (tags.length < 2 || entries.length < 2) {
      filtersEl.hidden = true;
      return;
    }
    let active = "";
    const apply = (tag) => {
      active = tag;
      for (const btn of filtersEl.querySelectorAll(".filter-tab")) {
        btn.setAttribute("aria-pressed", btn.dataset.tag === active ? "true" : "false");
      }
      for (const card of entriesEl.querySelectorAll(".entry")) {
        const cardTags = (card.dataset.tags || "").split("\n").filter(Boolean);
        card.hidden = Boolean(active) && !cardTags.includes(active);
      }
    };
    const makeTab = (label, value) => {
      const btn = el("button", "filter-tab", label);
      btn.type = "button";
      btn.dataset.tag = value;
      btn.setAttribute("aria-pressed", value === "" ? "true" : "false");
      btn.addEventListener("click", () => apply(value));
      return btn;
    };
    filtersEl.replaceChildren(makeTab("All", ""), ...tags.map((t) => makeTab(t, t)));
    filtersEl.hidden = false;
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
          if (!entry.file) return { ok: true, text: entry.body || "" };
          const fileUrl = safeEntryFileUrl(entry.file);
          if (!fileUrl) return { ok: false, text: "" };
          try {
            const r = await fetch(fileUrl, { cache: "no-cache" });
            if (!r.ok) return { ok: false, text: "" };
            return { ok: true, text: await r.text() };
          } catch {
            return { ok: false, text: "" };
          }
        }),
      );
      const cards = entries.map((entry, idx) => {
        const article = el("article", "entry");
        article.id = entry.id || `entry-${idx}`;
        const entryTags = (Array.isArray(entry.tags) ? entry.tags : []).map((t) => String(t).trim()).filter(Boolean);
        article.dataset.tags = entryTags.join("\n");

        const meta = el("div", "entry-meta");
        if (entry.date) {
          const time = el("time", "entry-date", entry.date);
          const iso = entry.datetime || (ISO_DATE.test(article.id) ? article.id : "");
          if (iso) time.setAttribute("datetime", iso);
          meta.append(time);
        }
        const ver = displayVersion(entry);
        if (ver) {
          if (meta.childNodes.length) meta.append(el("span", "entry-meta-sep", "·"));
          meta.append(el("span", "entry-version", ver));
        }
        if (entryTags.length) {
          if (meta.childNodes.length) meta.append(el("span", "entry-meta-sep", "·"));
          meta.append(el("span", "entry-tags", entryTags.join(" · ")));
        }

        const main = el("div", "entry-main");
        const titleText = entry.title || article.id;
        const heading = el("h2", "entry-heading");
        heading.append(el("span", null, titleText));
        const permalink = el("a", "anchor-link", "#");
        permalink.href = `#${encodeURIComponent(article.id)}`;
        permalink.setAttribute("aria-label", `Copy link to ${titleText}`);
        permalink.title = "Copy link";
        permalink.addEventListener("click", () => {
          const targetUrl = new URL(permalink.href, location.href).href;
          navigator.clipboard?.writeText?.(targetUrl).then(() => {
            permalink.textContent = "Copied";
            permalink.classList.add("is-copied");
            setTimeout(() => {
              permalink.textContent = "#";
              permalink.classList.remove("is-copied");
            }, 1400);
          }).catch(() => {});
        });
        heading.append(permalink);
        main.append(heading);
        if (entry.summary) main.append(el("p", "entry-summary", entry.summary));

        const entryGallery = [];
        const heroItem = normalizeMediaItem(entry.hero, "");
        if (heroItem) {
          main.append(buildVisualFigure(heroItem, entryGallery, true));
        }

        const loaded = bodies[idx];
        if (!loaded.ok) {
          main.append(el("p", "entry-unavailable", "Release details couldn’t be loaded."));
        } else {
          const body = el("div", "entry-body");
          const text = withoutFrontMatter(loaded.text || "");
          if (text.trim()) {
            const baseDir = entry.file ? `entries/${entry.file.includes("/") ? entry.file.slice(0, entry.file.lastIndexOf("/")) : ""}`.replace(/\/$/, "") : "";
            body.append(
              markdown(text, {
                image(rawSrc, kind) {
                  // Allow `![[file.png]]` to resolve directly from `media/`
                  const target = kind === "wiki" && !rawSrc.includes("/") ? `media/${rawSrc}` : rawSrc;
                  const resolved = safeMediaUrl(target, kind === "wiki" && !rawSrc.includes("/") ? "" : baseDir);
                  return resolved ? { src: resolved } : null;
                },
              }),
            );
            enhanceInlineImages(body, entryGallery);
            main.append(body);
          }
        }

        const mediaItems = (Array.isArray(entry.media) ? entry.media : [])
          .map((m) => normalizeMediaItem(m, ""))
          .filter(Boolean);
        if (mediaItems.length) {
          const cols = mediaItems.length >= 3 ? "cols-3" : mediaItems.length === 2 ? "cols-2" : "cols-1";
          const galleryEl = el("div", `entry-gallery ${cols}`);
          for (const item of mediaItems) {
            galleryEl.append(buildVisualFigure(item, entryGallery, false));
          }
          main.append(galleryEl);
        }

        article.append(meta, main);
        return article;
      });
      entriesEl.replaceChildren(...cards);
      renderFilters(entries);
      statusEl.hidden = true;
      focusHash(entries);
      addEventListener("hashchange", () => focusHash(entries));
    } catch (err) {
      statusEl.textContent = err?.message || "Could not load updates.";
    }
  }

  render();
}

if (typeof document !== "undefined") {
  initChangelog();
}
