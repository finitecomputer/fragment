#!/usr/bin/env node
'use strict';

// Palette generator for design-finite. The agent offers the options that fit this app (two
// languages, three coloured objects from the subject, two moods); this script picks one of each
// from the app's name, so the choice does not follow any one model's favourites, and prints the
// design tag plus a contrast-checked light and dark CSS token block. Colours are built in OKLCH and
// every text/background pair is stepped until it meets its WCAG ratio, so the tokens can be used
// as given.
//
// Usage: node palette.cjs --app "<app name>" --languages <a>,<b>
//                         --hue "<0-360|name> <object>" --hue "..." --hue "..." --moods <a>,<b>
//                         [--chroma <muted|normal|vivid>]
//        node palette.cjs --fixed --language <a> --hue "<0-360|name> <object>" --mood <a>
//                         [--accent <0-360|name>]     (only when the user named the look)
//        node palette.cjs --list

const HUES = {
  rose: 10, crimson: 20, red: 27, tomato: 33, brick: 38, rust: 45, terracotta: 48, orange: 58,
  apricot: 65, amber: 78, honey: 85, gold: 92, yellow: 102, lemon: 108, olive: 115, lime: 128,
  moss: 135, green: 145, emerald: 158, mint: 168, sage: 150, teal: 190, cyan: 205, aqua: 198,
  sky: 232, blue: 255, cobalt: 262, navy: 265, indigo: 277, violet: 293, purple: 305,
  aubergine: 318, plum: 328, magenta: 342, pink: 355, slate: 250, graphite: 260, espresso: 55,
  sand: 80, clay: 42,
};
const MUTED_BY_NAME = new Set(['slate', 'graphite', 'espresso', 'sand', 'sage', 'olive', 'clay']);
const MOODS = ['daylight', 'tinted', 'bold', 'deep', 'night'];
const PALE = new Set(['daylight', 'tinted']);
const LANGUAGES = ['layered-product', 'swiss-ledger', 'tactile-hardware', 'archival-folio',
  'graphic-print', 'console-rack', 'poster-editorial', 'soft-playful'];
const MIN_HUE_GAP = 60;

function arg(name) {
  const i = process.argv.indexOf('--' + name);
  return i >= 0 ? process.argv[i + 1] : undefined;
}
function args(name) {
  const found = [];
  process.argv.forEach((v, i) => { if (v === '--' + name && process.argv[i + 1] !== undefined) found.push(process.argv[i + 1]); });
  return found;
}
function list(name) {
  return String(arg(name) || '').toLowerCase().split(/[\s,|]+/).filter(Boolean);
}
function fail(msg) { console.error(msg); process.exit(2); }

if (process.argv.includes('--list')) {
  console.log('languages: ' + LANGUAGES.join(', '));
  console.log('moods: ' + MOODS.join(', '));
  console.log('hue names: ' + Object.entries(HUES).map(([k, v]) => `${k}=${v}`).join(', '));
  console.log('or any angle 0-360 (OKLCH): 30 red, 60 orange, 100 yellow, 145 green, 190 teal, 255 blue, 305 purple, 350 pink');
  process.exit(0);
}

function parseHue(v, what) {
  if (v === undefined) return undefined;
  const key = String(v).toLowerCase().trim();
  if (key in HUES) return HUES[key];
  const n = Number(key);
  if (key === '' || !Number.isFinite(n)) fail(`unknown ${what} "${v}": pass 0-360 or one of ${Object.keys(HUES).join(', ')}`);
  return ((n % 360) + 360) % 360;
}
// A candidate is "<angle|name> <the object it comes from>".
function parseCandidate(v) {
  const m = /^\s*(\S+)\s*([\s\S]*)$/.exec(String(v)) || ['', '', ''];
  const object = m[2].replace(/--+/g, '-').replace(/\*\//g, '').replace(/[<>\r\n]+/g, ' ')
    .replace(/^[\s:=(]+|[\s)]+$/g, '').slice(0, 70);
  if (object.length < 3) fail(`--hue "${v}" needs the object the colour comes from, as in --hue "<angle|name> <object>"`);
  const key = m[1].toLowerCase().replace(/[,:=]+$/, '');
  return { hue: parseHue(key, 'hue'), key, object };
}
const gap = (a, b) => { const d = Math.abs(a - b) % 360; return d > 180 ? 360 - d : d; };
// FNV-1a over the app's name and the slot: the same app always gets the same pick.
function pick(seed, slot, n) {
  let h = 0x811c9dc5;
  for (const ch of seed + '|' + slot) { h ^= ch.codePointAt(0); h = Math.imul(h, 0x01000193) >>> 0; }
  h ^= h >>> 15; h = Math.imul(h, 0x2c1b3c6d) >>> 0; h ^= h >>> 12;
  return (h >>> 0) % n;
}

const USAGE = 'Usage: node palette.cjs --app "<app name>" --languages <a>,<b> --hue "<0-360|name> <object>" '
  + '--hue "..." --hue "..." --moods <a>,<b>   (moods: ' + MOODS.join(', ') + '; --list prints languages and hue names)';
const fixed = process.argv.includes('--fixed');
const candidates = args('hue').map(parseCandidate);
let language, mood, chosen, accentFrom = null, app = '';
if (fixed) {
  language = String(arg('language') || '').toLowerCase();
  mood = String(arg('mood') || '').toLowerCase();
  if (!LANGUAGES.includes(language) || !MOODS.includes(mood) || candidates.length !== 1) {
    fail('Usage: node palette.cjs --fixed --language <language> --hue "<0-360|name> <object>" --mood <mood>');
  }
  chosen = candidates[0];
} else {
  app = String(arg('app') || '').trim().toLowerCase().replace(/\s+/g, ' ').replace(/["*\/<>]+/g, '');
  const langs = [...new Set(list('languages'))];
  const moods = [...new Set(list('moods'))];
  if (!app || !langs.length || !candidates.length || !moods.length) fail(USAGE);
  const badLang = langs.find((l) => !LANGUAGES.includes(l));
  if (badLang) fail(`unknown language "${badLang}": use ${LANGUAGES.join(', ')}`);
  if (langs.length !== 2) fail('--languages needs two different languages that could both carry the main screen');
  const badMood = moods.find((m) => !MOODS.includes(m));
  if (badMood) fail(`unknown mood "${badMood}": use ${MOODS.join(', ')}`);
  if (moods.length !== 2) fail('--moods needs two different moods that both fit how the app should feel');
  if (moods.every((m) => PALE.has(m))) fail('--moods daylight and tinted are both pale: keep one and name night, deep or bold as the other');
  if (candidates.length !== 3) fail('pass --hue three times: three objects from the subject, each a different colour');
  for (let i = 0; i < 3; i++) {
    for (let j = i + 1; j < 3; j++) {
      const d = gap(candidates[i].hue, candidates[j].hue);
      if (d < MIN_HUE_GAP) {
        fail(`"${candidates[i].object}" (${Math.round(candidates[i].hue)}) and "${candidates[j].object}" (${Math.round(candidates[j].hue)}) are only ${Math.round(d)} degrees apart: `
          + `the three hues must be at least ${MIN_HUE_GAP} apart. Replace one with an object of a clearly different colour from the same subject.`);
      }
    }
  }
  // Sorted, so the order the options were written in does not change the pick.
  language = langs.sort()[pick(app, 'language', 2)];
  mood = moods.sort()[pick(app, 'mood', 2)];
  const byHue = candidates.slice().sort((a, b) => a.hue - b.hue);
  chosen = byHue[pick(app, 'hue', 3)];
  // The accent is another of the subject's own colours: the candidate furthest round the wheel.
  accentFrom = byHue.filter((c) => c !== chosen).sort((a, b) => gap(b.hue, chosen.hue) - gap(a.hue, chosen.hue))[0];
}
const H = chosen.hue;
let chromaArg = String(arg('chroma') || '').toLowerCase();
if (!chromaArg) chromaArg = MUTED_BY_NAME.has(chosen.key) ? 'muted' : 'normal';
if (!['muted', 'normal', 'vivid'].includes(chromaArg)) fail('--chroma must be muted, normal or vivid');
const CK = { muted: 0.4, normal: 1, vivid: 1.3 }[chromaArg];
// Daylight keeps block and accent in one hue. Otherwise the accent never dissolves into the
// ground: it is the subject's furthest other colour, or sits across the wheel.
const A = parseHue(arg('accent'), 'accent')
  ?? (mood === 'daylight' ? H : (accentFrom ? accentFrom.hue : (H + 165) % 360));

// ---- OKLCH -> sRGB with chroma reduction into gamut ----
function oklchToLinear(L, C, h) {
  const a = C * Math.cos((h * Math.PI) / 180), b = C * Math.sin((h * Math.PI) / 180);
  const l = (L + 0.3963377774 * a + 0.2158037573 * b) ** 3;
  const m = (L - 0.1055613458 * a - 0.0638541728 * b) ** 3;
  const s = (L - 0.0894841775 * a - 1.2914855480 * b) ** 3;
  return [
    4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
    -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
    -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
  ];
}
const inGamut = (rgb) => rgb.every((v) => v >= -0.0005 && v <= 1.0005);
const enc = (v) => { const c = Math.min(1, Math.max(0, v)); return c <= 0.0031308 ? 12.92 * c : 1.055 * c ** (1 / 2.4) - 0.055; };
function rgbOf(L, C, h) {
  let c = Math.max(0, C);
  let lin = oklchToLinear(L, c, h);
  while (!inGamut(lin) && c > 0.001) { c *= 0.95; lin = oklchToLinear(L, c, h); }
  return lin.map((v) => Math.round(enc(v) * 255));
}
const hex = (rgb) => '#' + rgb.map((v) => v.toString(16).padStart(2, '0')).join('');
const lum = (rgb) => {
  const f = (v) => { const c = v / 255; return c <= 0.04045 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * f(rgb[0]) + 0.7152 * f(rgb[1]) + 0.0722 * f(rgb[2]);
};
const ratio = (a, b) => { const x = lum(a), y = lum(b); return (Math.max(x, y) + 0.05) / (Math.min(x, y) + 0.05); };
const spread = (rgb) => Math.max(...rgb) - Math.min(...rgb);

// A colour that reaches `min` contrast against every background in `bgs`, starting at lightness
// L and stepping away from the backgrounds (darker on light ones, lighter on dark ones).
function on(bgs, L, C, h, min) {
  const dark = lum(bgs[0]) < 0.2;
  let l = L, c = C * CK;
  for (let i = 0; i < 200; i++) {
    const rgb = rgbOf(l, c, h);
    if (bgs.every((bg) => ratio(rgb, bg) >= min)) return rgb;
    l += dark ? 0.006 : -0.006;
    if (l < 0.02 || l > 0.995) break;
  }
  return dark ? [255, 255, 255] : [0, 0, 0];
}
// A ground that reads as real colour (channel spread >= 50) at the lightest value that allows it.
function colourGround(L, C, h, minSpread) {
  let l = L, c = C * CK;
  for (let i = 0; i < 60; i++) {
    const rgb = rgbOf(l, c, h);
    if (spread(rgb) >= minSpread) return rgb;
    c += 0.008; if (i % 2) l -= 0.006;
  }
  return rgbOf(l, c, h);
}

// The most saturated version of a hue that still carries 7.5:1 body text: goldenrod for yellow,
// cobalt for blue, a deep tomato for red. Mid lightness, where neither black nor white reads, is skipped.
function vividGround(h) {
  let best = null;
  for (let l = 0.30; l <= 0.88; l += 0.01) {
    let lo = 0, hi = 0.4;
    for (let i = 0; i < 18; i++) { const mid = (lo + hi) / 2; if (inGamut(oklchToLinear(l, mid, h))) lo = mid; else hi = mid; }
    // Capped so light grounds read as print ink, not neon.
    const c = Math.min(lo * 0.85, l > 0.7 ? 0.15 : 0.2) * Math.min(1, Math.max(CK, 0.75));
    const rgb = rgbOf(l, c, h);
    if (Math.max(ratio(rgb, [255, 255, 255]), ratio(rgb, [20, 20, 20])) < 7.5) continue;
    if (!best || c > best.C + 0.0005) best = { L: l, C: c, rgb };
  }
  return best;
}

function scheme(kind) {
  // kind: the mood for the light scheme, or 'dark' for the dark scheme of a light mood.
  const t = {};
  if (kind === 'daylight') {
    t.ground = [255, 255, 255];
    t.surface = rgbOf(0.968, 0.012 * CK, H);
    t.block = CK < 1 ? rgbOf(0.27, 0.15 * CK, H) : rgbOf(0.44, 0.15 * CK, H);
  } else if (kind === 'tinted') {
    t.ground = colourGround(0.905, 0.075, H, CK < 1 ? 26 : 50);
    t.surface = [255, 255, 255];
    t.block = rgbOf(0.30, 0.09 * CK, H);
  } else if (kind === 'bold') {
    const g = vividGround(H);
    t.ground = g.rgb;
    // A panel one step off the ground, on the same side as the ink, so one ink serves both.
    t.surface = g.L < 0.6 ? rgbOf(g.L - 0.055, g.C * 0.9, H) : rgbOf(Math.min(0.975, g.L + 0.07), g.C * 0.35, H);
    t.block = g.L < 0.6 ? rgbOf(Math.max(0.15, g.L - 0.22), g.C * 0.6, H) : rgbOf(0.34, 0.17, A);
  } else if (kind === 'deep') {
    t.ground = rgbOf(0.27, 0.085 * CK, H);
    t.surface = rgbOf(0.33, 0.09 * CK, H);
    t.block = rgbOf(0.20, 0.07 * CK, H);
  } else if (kind === 'night') {
    t.ground = rgbOf(0.155, 0.012 * CK, H);
    t.surface = rgbOf(0.205, 0.016 * CK, H);
    t.block = rgbOf(0.255, 0.03 * CK, H);
  } else { // dark scheme for daylight, tinted, bold
    t.ground = rgbOf(0.175, 0.022 * CK, H);
    t.surface = rgbOf(0.225, 0.028 * CK, H);
    t.block = rgbOf(0.31, 0.10 * CK, mood === 'bold' ? A : H);
  }
  const isDark = lum(t.ground) < 0.2;
  const both = [t.ground, t.surface];
  t.ink = on(both, isDark ? 0.975 : 0.19, 0.02, H, kind === 'bold' ? 7 : 10);
  t['ink-2'] = on(both, isDark ? 0.80 : 0.44, 0.03, H, kind === 'bold' ? 4.8 : 5.2);
  t.rule = isDark ? rgbOf(0.40, 0.03 * CK, H) : on([t.ground], 0.62, 0.03, H, kind === 'daylight' ? 1.9 : 2.3);
  t['accent-ink'] = on(both, isDark ? 0.82 : 0.46, 0.17, A, 4.8);
  t.accent = isDark ? rgbOf(0.80, 0.15 * CK, A) : rgbOf(0.47, 0.19 * CK, A);
  // The accent fill must stand out from the ground and the surface (3:1, non-text contrast).
  for (let i = 0, l = isDark ? 0.80 : 0.47; i < 80 && !both.every((bg) => ratio(t.accent, bg) >= 3); i++) {
    l += isDark ? 0.006 : -0.006; t.accent = rgbOf(l, (isDark ? 0.15 : 0.19) * CK, A);
  }
  t['on-accent'] = on([t.accent], lum(t.accent) < 0.2 ? 0.98 : 0.16, 0.01, A, 5);
  const blockDark = lum(t.block) < 0.2;
  t['on-block'] = on([t.block], blockDark ? 0.97 : 0.16, 0.012, H, 9);
  t['on-block-2'] = on([t.block], blockDark ? 0.84 : 0.36, 0.03, H, 5.2);
  t['block-accent'] = on([t.block], blockDark ? 0.86 : 0.36, 0.16, A === H ? (H + 165) % 360 : A, 5);
  t.good = on(both, isDark ? 0.82 : 0.45, 0.14, 150, 4.8);
  t.warn = on(both, isDark ? 0.84 : 0.47, 0.13, 70, 4.8);
  t.bad = on(both, isDark ? 0.78 : 0.47, 0.19, 25, 4.8);
  // Chart series: 3:1 against ground and surface (graphics), spaced round the wheel from the accent.
  [0, 95, 190, 265].forEach((off, i) => {
    t['series-' + (i + 1)] = on(both, isDark ? 0.76 : 0.56, 0.16, (A + off) % 360, 3.2);
  });
  return t;
}

const light = scheme(mood);
// Deep and night are one mood by design; so is a bold ground that is itself dark (cobalt, tomato).
const single = mood === 'deep' || mood === 'night' || (mood === 'bold' && lum(light.ground) < 0.2);
const dark = single ? null : scheme('dark');

const ORDER = ['ground', 'surface', 'block', 'ink', 'ink-2', 'rule', 'accent', 'on-accent', 'accent-ink',
  'on-block', 'on-block-2', 'block-accent', 'good', 'warn', 'bad', 'series-1', 'series-2', 'series-3', 'series-4'];
const decl = (t, pad) => ORDER.map((k) => `${pad}--${k}: ${hex(t[k])};`).join('\n');

const OPEN = '<!' + '--', CLOSE = '--' + '>';
const out = [];
out.push(`/* palette.cjs${fixed ? ' --fixed' : ` picked for "${app}"`}: ${language} | ${mood} | hue ${Math.round(H)} (${chosen.object})`
  + ` | accent ${Math.round(A)}${accentFrom && A === accentFrom.hue ? ` (${accentFrom.object})` : ''} | chroma ${chromaArg}`);
out.push('   1. Put this line right after <!doctype html> in site/index.html:');
out.push(`      ${OPEN} design: ${language} | ${mood} | hue ${Math.round(H)} (${chosen.object}) ${CLOSE}`);
out.push(`   2. skill_view references/languages/${language}.md and build in that language.`);
out.push('   3. Paste everything from :root down at the top of site/style.css.');
out.push('   Text pairs that are checked (use no others):');
out.push('   on --ground or --surface: --ink (7:1+), --ink-2, --accent-ink, --good, --warn, --bad (4.5:1+)');
out.push('   on --block: --on-block (7:1+), --on-block-2, --block-accent (4.5:1+)      on --accent: --on-accent (4.5:1+)');
out.push('   --rule is for borders and hairlines only. --series-1..4 are chart marks (3:1), not text. */');
out.push(':root {');
out.push(`  color-scheme: ${single ? 'dark' : 'light dark'};`);
out.push(`  --palette-language: ${language};`);
out.push(`  --palette-mood: ${mood};`);
out.push(`  --palette-hue: ${Math.round(H)};`);
out.push(decl(light, '  '));
out.push('}');
if (dark) {
  out.push('@media (prefers-color-scheme: dark) {');
  out.push('  :root {');
  out.push(decl(dark, '    '));
  out.push('  }');
  out.push('}');
} else {
  out.push(`/* This palette is one mood: it serves light and dark alike, so no dark block is needed. */`);
}
out.push('html, body { background: var(--ground); color: var(--ink); }');
console.log(out.join('\n'));
