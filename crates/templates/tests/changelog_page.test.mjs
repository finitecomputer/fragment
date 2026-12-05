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
  isVideoUrl,
  normalizeMediaItem,
  pickMediaSrc,
  findEntryForHash,
} = await import(new URL("../../../templates/changelog/site/changelog.js", import.meta.url).href);

test("safeMediaUrl resolves relative, blob, and https URLs and rejects unsafe schemes", () => {
  const hash = "0123456789abcdef".repeat(4);
  assert.equal(safeMediaUrl("media/hero.png", ""), "./media/hero.png");
  assert.equal(safeMediaUrl("../media/shot.webp", "entries"), "./media/shot.webp");
  assert.equal(safeMediaUrl(`./__blob/${hash}`, "entries"), `./__blob/${hash}`);
  assert.equal(safeMediaUrl(`/__blob/${hash}`, "entries"), `./__blob/${hash}`);
  assert.equal(safeMediaUrl("https://cdn.example.com/shot.png", "entries"), "https://cdn.example.com/shot.png");
  assert.equal(safeMediaUrl("http://cdn.example.com/shot.png", ""), null);
  assert.equal(safeMediaUrl("//evil.example.com/shot.png", ""), null);
  assert.equal(safeMediaUrl("ht\ttps://evil.example.com/shot.png", ""), null);
  assert.equal(safeMediaUrl("__blob/../index.html", "entries"), "./entries/index.html");
  assert.equal(safeMediaUrl("javascript:alert(1)", ""), null);
  assert.equal(safeMediaUrl("data:image/svg+xml,<svg/>", ""), null);
  assert.equal(safeMediaUrl("   ", ""), null);
});

test("isVideoUrl detects mp4, webm, and mov clips", () => {
  assert.equal(isVideoUrl("./media/demo.mp4"), true);
  assert.equal(isVideoUrl("./media/demo.WEBM?v=1"), true);
  assert.equal(isVideoUrl("./media/demo.mov#t=2"), true);
  assert.equal(isVideoUrl("./media/hero.svg"), false);
  assert.equal(isVideoUrl("./media/shot.png"), false);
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

  assert.equal(normalizeMediaItem({ src: "javascript:alert(1)" }), null);
});

test("findEntryForHash matches entry ids and covered computer image versions", () => {
  const entries = [
    { id: "2026-12-04", versions: ["0123456789ab", "2026-12-04"] },
    { id: "2026-11-20", versions: [] },
  ];
  assert.equal(findEntryForHash(entries, "#2026-12-04")?.id, "2026-12-04");
  assert.equal(findEntryForHash(entries, "#0123456789ab")?.id, "2026-12-04");
  assert.equal(findEntryForHash(entries, "#unknown"), null);
});

test("starter changelog index references existing local media and markdown files", () => {
  const siteRoot = new URL("../../../templates/changelog/site/", import.meta.url);
  const index = JSON.parse(fs.readFileSync(new URL("entries/index.json", siteRoot), "utf8"));
  assert.ok(Array.isArray(index.entries) && index.entries.length > 0);
  for (const entry of index.entries) {
    if (entry.file) {
      assert.ok(fs.existsSync(new URL(`entries/${entry.file}`, siteRoot)), `missing ${entry.file}`);
    }
    if (entry.hero?.src) {
      assert.ok(fs.existsSync(new URL(entry.hero.src, siteRoot)), `missing hero ${entry.hero.src}`);
    }
    for (const m of entry.media ?? []) {
      const src = typeof m === "string" ? m : m.src;
      assert.ok(fs.existsSync(new URL(src, siteRoot)), `missing media ${src}`);
    }
  }
});
