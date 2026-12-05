import { test } from "node:test";
import assert from "node:assert/strict";
import { register } from "node:module";
import fs from "node:fs";

const MARKDOWN_URL = new URL("../../../cell/markdown.mjs", import.meta.url).href;
const HOOKS = `export async function resolve(specifier, context, next) {
  if (specifier === "./__markdown.js") return { url: ${JSON.stringify(MARKDOWN_URL)}, shortCircuit: true };
  return next(specifier, context);
}`;
register("data:text/javascript," + encodeURIComponent(HOOKS));

const {
  safeMediaUrl,
  safeEntryFileUrl,
  isVideoUrl,
  normalizeMediaItem,
  pickMediaSrc,
  findEntryForHash,
  displayVersion,
} = await import(new URL("../../../templates/changelog/site/changelog.js", import.meta.url).href);

test("safeMediaUrl resolves same-origin paths and blobs while rejecting all remote and unsafe URLs", () => {
  const hash = "0123456789abcdef".repeat(4);
  assert.equal(safeMediaUrl("media/hero.png", ""), "./media/hero.png");
  assert.equal(safeMediaUrl("../media/shot.webp", "entries"), "./media/shot.webp");
  assert.equal(safeMediaUrl(`./__blob/${hash}`, "entries"), `./__blob/${hash}`);
  assert.equal(safeMediaUrl(`/__blob/${hash}`, "entries"), `./__blob/${hash}`);
  // Zero remote loads: external https:// and http:// media must be rejected.
  assert.equal(safeMediaUrl("https://cdn.example.com/shot.png", "entries"), null);
  assert.equal(safeMediaUrl("http://cdn.example.com/shot.png", ""), null);
  assert.equal(safeMediaUrl("//evil.example.com/shot.png", ""), null);
  assert.equal(safeMediaUrl("ht\ttps://evil.example.com/shot.png", ""), null);
  assert.equal(safeMediaUrl("__blob/../index.html", "entries"), "./entries/index.html");
  assert.equal(safeMediaUrl("javascript:alert(1)", ""), null);
  assert.equal(safeMediaUrl("data:image/svg+xml,<svg/>", ""), null);
  assert.equal(safeMediaUrl("   ", ""), null);
});

test("safeEntryFileUrl resolves flat and nested entry files and rejects escapes or schemes", () => {
  assert.equal(safeEntryFileUrl("2026-12-04.md"), "./entries/2026-12-04.md");
  assert.equal(safeEntryFileUrl("2026/12-04.md"), "./entries/2026/12-04.md");
  assert.equal(safeEntryFileUrl("../index.html"), null);
  assert.equal(safeEntryFileUrl("https://evil.example/a.md"), null);
  assert.equal(safeEntryFileUrl("//evil.example/a.md"), null);
});

test("isVideoUrl and explicit media type detect videos including extensionless paths", () => {
  assert.equal(isVideoUrl("./media/demo.mp4"), true);
  assert.equal(isVideoUrl("./media/demo.WEBM?v=1"), true);
  assert.equal(isVideoUrl("./media/demo.mov#t=2"), true);
  assert.equal(isVideoUrl("./media/hero.svg"), false);
  assert.equal(isVideoUrl("./media/shot.png"), false);

  const hash = "0123456789abcdef".repeat(4);
  const blobVideo = normalizeMediaItem({ src: `./__blob/${hash}`, type: "video", alt: "Demo clip" });
  assert.equal(blobVideo?.isVideo, true);
  const extVideo = normalizeMediaItem("media/demo.mp4");
  assert.equal(extVideo?.isVideo, true);
  const img = normalizeMediaItem("media/hero.svg");
  assert.equal(img?.isVideo, false);
});

test("normalizeMediaItem and pickMediaSrc support string shorthand and light/dark pairs", () => {
  const simple = normalizeMediaItem("media/hero.svg");
  assert.equal(simple.src, "./media/hero.svg");
  assert.equal(pickMediaSrc(simple, "dark"), "./media/hero.svg");
  assert.equal(pickMediaSrc(simple, "light"), "./media/hero.svg");

  const themed = normalizeMediaItem({
    src: "media/fallback.png",
    lightSrc: "media/light.png",
    darkSrc: "media/dark.png",
    alt: "Overview",
    caption: "Theme-aware screenshot",
  });
  assert.equal(pickMediaSrc(themed, "light"), "./media/light.png");
  assert.equal(pickMediaSrc(themed, "dark"), "./media/dark.png");
  assert.equal(themed.alt, "Overview");
  assert.equal(themed.caption, "Theme-aware screenshot");

  assert.equal(normalizeMediaItem({ src: "https://cdn.example.com/remote.png" }), null);
  assert.equal(normalizeMediaItem({ src: "javascript:alert(1)" }), null);
});

test("findEntryForHash matches entry ids and covered computer image versions", () => {
  const entries = [
    { id: "2026-12-04", versions: ["0123456789ab"] },
    { id: "2026-11-20", versions: [] },
  ];
  assert.equal(findEntryForHash(entries, "#2026-12-04")?.id, "2026-12-04");
  assert.equal(findEntryForHash(entries, "#0123456789ab")?.id, "2026-12-04");
  assert.equal(findEntryForHash(entries, "#unknown"), null);
});

test("displayVersion suppresses date-duplicate versions and keeps distinct version labels", () => {
  assert.equal(displayVersion({ id: "2026-12-04", version: "v2026.12.04" }), "");
  assert.equal(displayVersion({ id: "2026-12-04", version: "2026-12-04" }), "");
  assert.equal(displayVersion({ id: "2026-12-04", version: "r18" }), "r18");
  assert.equal(displayVersion({ id: "2026-12-04" }), "");
});

test("markdown renderer preserves inline image title for changelog captions", async () => {
  const { markdown } = await import(MARKDOWN_URL);
  const prevDoc = globalThis.document;
  const make = (tag) => {
    const node = {
      tagName: tag.toUpperCase(),
      children: [],
      dataset: {},
      append(...kids) {
        for (const k of kids) if (k !== null && k !== undefined) node.children.push(k);
      },
    };
    return node;
  };
  globalThis.document = {
    createElement: make,
    createDocumentFragment: () => make("fragment"),
    createTextNode: (t) => ({ nodeType: 3, textContent: t }),
  };
  try {
    const frag = markdown('![Linear settings](../media/linear.png "Connect Linear in Settings")', {
      image: (src) => ({ src: safeMediaUrl(src, "entries") }),
    });
    const imgs = [];
    const walk = (n) => {
      if (n?.tagName === "IMG") imgs.push(n);
      for (const c of n?.children ?? []) walk(c);
    };
    walk(frag);
    assert.equal(imgs.length, 1);
    assert.equal(imgs[0].src, "./media/linear.png");
    assert.equal(imgs[0].alt, "Linear settings");
    assert.equal(imgs[0].title, "Connect Linear in Settings");
  } finally {
    globalThis.document = prevDoc;
  }
});

test("starter changelog index references existing local dark and light media and markdown files", () => {
  const siteRoot = new URL("../../../templates/changelog/site/", import.meta.url);
  const index = JSON.parse(fs.readFileSync(new URL("entries/index.json", siteRoot), "utf8"));
  assert.ok(Array.isArray(index.entries) && index.entries.length > 0);
  for (const entry of index.entries) {
    if (entry.file) {
      assert.ok(fs.existsSync(new URL(`entries/${entry.file}`, siteRoot)), `missing ${entry.file}`);
    }
    for (const key of ["src", "darkSrc", "lightSrc", "poster"]) {
      if (entry.hero?.[key]) {
        assert.ok(fs.existsSync(new URL(entry.hero[key], siteRoot)), `missing hero ${key} ${entry.hero[key]}`);
      }
      for (const m of entry.media ?? []) {
        const val = typeof m === "string" ? (key === "src" ? m : null) : m[key];
        if (val) {
          assert.ok(fs.existsSync(new URL(val, siteRoot)), `missing media ${key} ${val}`);
        }
      }
    }
  }
});
