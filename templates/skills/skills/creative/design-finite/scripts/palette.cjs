#!/usr/bin/env node
'use strict';

// Emit a standalone stylesheet. Check contrast on the rounded sRGB colors the app will use.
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
const [base, tone = 'daylight', accent, ...extra] = process.argv.slice(2);
const usage = 'palette.cjs fragment | palette.cjs <hue> [' + MOODS.join('|') + '] [accent-hue]\n' + Object.keys(HUES).join(', ') + ' or 0–360';
if (base === '--list') { console.log(usage); process.exit(0); }
function hue(value) {
  if (Object.hasOwn(HUES, value)) return HUES[value];
  if (/^(?:\d+(?:\.\d+)?)$/.test(value) && Number(value) <= 360) return Number(value) % 360;
  throw new Error(usage);
}
if (!MOODS.includes(tone) || extra.length) throw new Error(usage);
// Use the same comfortable interaction sizing on platform and custom pages.
const controls = [
  // Let available container width decide the column count, including narrow shell panes.
  '[data-collection] { display: grid; gap: .75rem; grid-template-columns: repeat(auto-fill, minmax(min(100%, clamp(9rem, 21%, 16rem)), 1fr)); }',
  '[data-row] { display: flex; flex-wrap: wrap; align-items: center; gap: .5rem 1rem; }',
  '[data-row] > :first-child { flex: 1 1 12rem; }',
  ':is([data-collection], [data-row]) > * { min-inline-size: 0; overflow-wrap: anywhere; }',
  '[data-collection] :where(img, svg, video) { max-inline-size: 100%; }',
  // Reserve the actual height of a wrapping footer, even when fonts or safe areas change.
  'body[data-dock] { margin: 0; display: grid; grid-template: minmax(0, 1fr) auto / minmax(0, 1fr); block-size: 100dvh; box-sizing: border-box; }',
  'body[data-dock] > main { min-block-size: 0; overflow: auto; }',
  'body[data-dock] > footer { padding-block-end: env(safe-area-inset-bottom, 0px); }',
  '[data-actions] { display: flex; flex-wrap: wrap; align-items: center; gap: .5rem; }',
  '[data-actions] > :is(button, [role="button"]) { flex: none; max-inline-size: 100%; white-space: normal; overflow-wrap: anywhere; }',
  '[data-actions] > :is(input:not([type="radio"],[type="checkbox"]), select) { flex: 1 1 12rem; min-inline-size: min(100%, 12rem); }',
  '@media (max-width: 48rem), (pointer: coarse) {',
  '  :where(button, select, input:not([type="hidden"]), textarea, summary, [role="button"], [role="switch"], [role="tab"]) {',
  '    min-inline-size: 44px; min-block-size: 44px;',
  '  }',
  '  :where(select) { max-inline-size: 100%; }',
  '  :where(button, [role="button"]) { flex-shrink: 0; max-inline-size: 100%; overflow-wrap: anywhere; }',
  // Keep the input's own hit area even if an app styles only the glyph.
  '  :where(input:is([type="checkbox"], [type="radio"])) { flex: none; margin: 0; }',
  '  :where(label:has(> input:is([type="checkbox"], [type="radio"]))) { display: inline-flex; align-items: center; gap: .375rem; }',
  '  :where(input, select, textarea) { font-size: 16px; }',
  '}',
  '@media (prefers-reduced-motion: reduce) {',
  '  *, *::before, *::after { scroll-behavior: auto !important; animation-duration: .01ms !important; animation-iteration-count: 1 !important; transition-duration: .01ms !important; }',
  '}',
];
if (base === 'fragment' && process.argv.length === 3) {
  console.log(controls.join('\n'));
  process.exit(0);
}
const H = hue(base), mood = tone;
const A = accent == null ? (mood === 'daylight' ? H : (H + 165) % 360) : hue(accent);
const CK = MUTED_BY_NAME.has(base) ? 0.4 : 1;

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
  let l = L;
  const c = C * CK;
  for (let i = 0; i < 200; i++) {
    const rgb = rgbOf(l, c, h);
    if (bgs.every((bg) => ratio(rgb, bg) >= min)) return rgb;
    l += dark ? 0.006 : -0.006;
    if (l < 0.02 || l > 0.995) break;
  }
  return dark ? [255, 255, 255] : [0, 0, 0];
}
// Darken a pale ground just enough for the hue to show.
function colourGround(L, C, h, minSpread) {
  let l = L;
  let c = C * CK;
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
    // Keep the surface on the same side of the contrast range as the ground.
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
  // Status colors can be ink or a solid fill. Select the more legible polarity
  // for each rounded fill independently, including the alternate theme.
  for (const key of ['good', 'warn', 'bad']) {
    const paper = [255, 255, 255], black = [0, 0, 0];
    t['on-' + key] = ratio(t[key], paper) > ratio(t[key], black) ? paper : black;
  }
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
  'on-block', 'on-block-2', 'block-accent', 'good', 'warn', 'bad', 'on-good', 'on-warn', 'on-bad', 'series-1', 'series-2', 'series-3', 'series-4'];

const css = ORDER.map(key => {
  const value = dark ? 'light-dark(' + hex(light[key]) + ', ' + hex(dark[key]) + ')' : hex(light[key]);
  return '  --' + key + ': ' + value + ';';
});
console.log([
  ':root {', '  color-scheme: ' + (dark ? 'light dark' : 'dark') + ';', ...css, '}',
  ':where(html, body) { background: var(--ground); color: var(--ink); }',
  ':where(*, *::before, *::after) { box-sizing: border-box; }',
  ':where(body) { margin: 0; font-variant-numeric: tabular-nums; }',
  // Preserve native field colors and keyboard focus on contrasting surfaces.
  ':where(input, textarea, select, button) { font: inherit; }',
  ...['accent', 'block', 'good', 'warn', 'bad'].map(key =>
    '[data-fill="' + key + '"] { background: var(--' + key + '); color: var(--on-' + key + '); }'),
  // Full opacity keeps a placeholder at its field's text contrast; at .85, --ink-2 on --ground fell below 4.5:1.
  '::placeholder { color: inherit; opacity: 1; }',
  '[hidden] { display: none !important; }',
  ...controls,
].join('\n'));
