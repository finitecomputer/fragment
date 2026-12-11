#!/usr/bin/env node
'use strict';

// Shared single-pass Playwright QA & screenshot helper for design-finite.
// Usage: node ${HERMES_SKILL_DIR}/scripts/check.cjs <live_url> [out_dir]

const fs = require('fs');
const http = require('http');
const net = require('net');
const path = require('path');

let playwright;
try {
  playwright = require('playwright');
} catch {
  playwright = require('/usr/local/lib/node_modules/playwright');
}

// The design languages the skill ships (references/languages/*.md).
const LANGUAGES = ['layered-product', 'swiss-ledger', 'tactile-hardware', 'archival-folio',
  'graphic-print', 'console-rack', 'poster-editorial', 'soft-playful'];
// Minimum share of the first desktop screen (1440x900, light) that must be strong colour or
// dark, by the palette's mood. Daylight asks only for its one colour block; the rest own the page.
const MOOD_FLOORS = { daylight: 10, tinted: 30, bold: 45, deep: 60, night: 60 };

const rawUrl = process.argv[2];
const outDir = process.argv[3] || '/tmp/design-check';

if (!rawUrl) {
  console.error('Usage: node check.cjs <url> [out_dir]');
  process.exit(2);
}

fs.mkdirSync(outDir, { recursive: true });

// Inside local Docker dev stacks, Chromium resolves *.fragment.localhost to container 127.0.0.1
// per RFC 6761, whereas the Fragment dev server listens on host.docker.internal:<port>.
// Bridge *.fragment.localhost transparently via a loopback proxy preserving Host headers.
async function resolveReachableUrl(inputUrl) {
  let target;
  try {
    target = new URL(inputUrl);
  } catch {
    return { url: inputUrl, close: () => {} };
  }
  if (!target.hostname.endsWith('.fragment.localhost')) {
    return { url: inputUrl, close: () => {} };
  }
  const sockets = new Set();
  const track = (s) => {
    sockets.add(s);
    s.on('close', () => sockets.delete(s));
  };
  const proxy = http.createServer((req, res) => {
    const headers = { ...req.headers, host: target.host };
    if (headers.origin && /^https?:\/\/(127\.0\.0\.1|localhost)(:\d+)?$/i.test(headers.origin)) {
      headers.origin = target.origin;
    }
    const up = http.request(
      {
        hostname: 'host.docker.internal',
        port: target.port || 80,
        path: req.url,
        method: req.method,
        headers,
      },
      (ures) => {
        const outHeaders = { ...ures.headers };
        if (outHeaders.location && outHeaders.location.startsWith(target.origin)) {
          outHeaders.location = outHeaders.location.slice(target.origin.length) || '/';
        }
        res.writeHead(ures.statusCode || 502, outHeaders);
        ures.pipe(res);
      }
    );
    up.on('error', (e) => {
      if (!res.headersSent) res.writeHead(502);
      res.end(String(e));
    });
    req.pipe(up);
  });
  proxy.on('connection', track);
  proxy.on('upgrade', (req, clientSocket, head) => {
    track(clientSocket);
    const upstream = net.connect(Number(target.port || 80), 'host.docker.internal', () => {
      const lines = [`${req.method || 'GET'} ${req.url || '/'} HTTP/1.1`];
      let sawHost = false;
      for (let i = 0; i < req.rawHeaders.length; i += 2) {
        const k = req.rawHeaders[i];
        const v = req.rawHeaders[i + 1];
        const kl = k.toLowerCase();
        if (kl === 'host') {
          lines.push(`Host: ${target.host}`);
          sawHost = true;
        } else if (kl === 'origin') {
          lines.push(`Origin: ${target.origin}`);
        } else {
          lines.push(`${k}: ${v}`);
        }
      }
      if (!sawHost) lines.push(`Host: ${target.host}`);
      upstream.write(lines.join('\r\n') + '\r\n\r\n');
      if (head && head.length) upstream.write(head);
      upstream.pipe(clientSocket);
      clientSocket.pipe(upstream);
    });
    track(upstream);
    upstream.on('error', () => { try { clientSocket.destroy(); } catch {} });
    clientSocket.on('error', () => { try { upstream.destroy(); } catch {} });
  });
  await new Promise((resolve) => proxy.listen(0, '127.0.0.1', resolve));
  const localUrl = `http://127.0.0.1:${proxy.address().port}${target.pathname}${target.search}${target.hash}`;
  return {
    url: localUrl,
    close: () => {
      for (const s of sockets) { try { s.destroy(); } catch {} }
      sockets.clear();
      try { if (typeof proxy.closeAllConnections === 'function') proxy.closeAllConnections(); } catch {}
      try { proxy.close(); } catch {}
    },
  };
}

const AUDIT_FN = ({ viewport, colorScheme }) => {
  const parseRgba = (str) => {
    if (!str || str === 'transparent') return [0, 0, 0, 0];
    const m = str.match(/rgba?\(\s*([\d.]+)\s*[,\s]\s*([\d.]+)\s*[,\s]\s*([\d.]+)(?:\s*[,/]\s*([\d.]+))?\s*\)/);
    if (!m) return null;
    return [parseFloat(m[1]), parseFloat(m[2]), parseFloat(m[3]), m[4] === undefined ? 1 : parseFloat(m[4])];
  };
  const composite = (fg, bg) => {
    const a = fg[3];
    const outA = a + bg[3] * (1 - a);
    if (outA <= 0) return [255, 255, 255, 1];
    return [
      (fg[0] * a + bg[0] * bg[3] * (1 - a)) / outA,
      (fg[1] * a + bg[1] * bg[3] * (1 - a)) / outA,
      (fg[2] * a + bg[2] * bg[3] * (1 - a)) / outA,
      outA,
    ];
  };
  const lum = (rgb) => {
    const lin = (c) => {
      const s = c / 255;
      return s <= 0.03928 ? s / 12.92 : Math.pow((s + 0.055) / 1.055, 2.4);
    };
    return 0.2126 * lin(rgb[0]) + 0.7152 * lin(rgb[1]) + 0.0722 * lin(rgb[2]);
  };
  const contrast = (c1, c2) => {
    const l1 = lum(c1), l2 = lum(c2);
    return (Math.max(l1, l2) + 0.05) / (Math.min(l1, l2) + 0.05);
  };
  const bgImgOpaque = (bgImg) => {
    if (!bgImg || bgImg === 'none') return false;
    if (bgImg.includes('url(')) return true;
    const stops = bgImg.match(/rgba?\([^)]+\)/g) || [];
    return stops.some((t) => { const c = parseRgba(t); return c && c[3] >= 0.35; });
  };
  const effectiveBg = (el) => {
    const layers = [];
    let indeterminate = false;
    let cur = el;
    while (cur && cur.nodeType === 1) {
      const st = getComputedStyle(cur);
      const rgba = parseRgba(st.backgroundColor);
      const hasBgImg = st.backgroundImage && st.backgroundImage !== 'none';
      if (hasBgImg && (!rgba || rgba[3] < 0.95 || bgImgOpaque(st.backgroundImage))) {
        indeterminate = true;
      }
      if (rgba && rgba[3] > 0) layers.push(rgba);
      if (rgba && rgba[3] >= 0.99 && !indeterminate) break;
      cur = cur.parentElement;
    }
    let acc = colorScheme === 'dark' ? [18, 18, 18, 1] : [255, 255, 255, 1];
    for (let i = layers.length - 1; i >= 0; i--) acc = composite(layers[i], acc);
    return { rgba: acc, indeterminate };
  };
  const effectiveOpacity = (el) => {
    let op = 1, cur = el;
    while (cur && cur.nodeType === 1) {
      const o = parseFloat(getComputedStyle(cur).opacity);
      if (!Number.isNaN(o)) op *= o;
      cur = cur.parentElement;
    }
    return op;
  };
  const isSrOnly = (st, r) => {
    if (r.width <= 2 && r.height <= 2 && (st.overflow === 'hidden' || st.overflowX === 'hidden')) return true;
    if (st.clip && /rect\(\s*0(?:px)?\s*,\s*0(?:px)?\s*,\s*0(?:px)?\s*,\s*0(?:px)?\s*\)/.test(st.clip)) return true;
    if (st.clipPath && st.clipPath.includes('inset(50%)')) return true;
    return false;
  };
  const isVisible = (el) => {
    const st = getComputedStyle(el);
    if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) <= 0.01) return false;
    const r = el.getBoundingClientRect();
    return r.width > 0.5 && r.height > 0.5;
  };
  const describe = (el) => {
    let s = el.tagName.toLowerCase();
    if (el.id) s += '#' + el.id;
    else if (typeof el.className === 'string' && el.className.trim()) {
      s += '.' + el.className.trim().split(/\s+/).slice(0, 2).join('.');
    }
    return s.slice(0, 56);
  };

  const docEl = document.documentElement;
  const scrollWidth = Math.max(docEl.scrollWidth, document.body ? document.body.scrollWidth : 0);
  const clientWidth = docEl.clientWidth || window.innerWidth;
  const overflowPx = Math.round(Math.max(0, scrollWidth - clientWidth) * 10) / 10;
  const overflowSamples = [];
  if (overflowPx > 1) {
    for (const el of Array.from(document.querySelectorAll('body *')).slice(0, 1500)) {
      if (!isVisible(el)) continue;
      const r = el.getBoundingClientRect();
      if (r.right > clientWidth + 2 && overflowSamples.length < 4) {
        overflowSamples.push({ selector: describe(el), rightPx: Math.round(r.right), clientWidth });
      }
    }
  }

  const mainEl = document.querySelector('main');
  const mainWidthPx = mainEl && isVisible(mainEl) ? Math.round(mainEl.getBoundingClientRect().width) : null;

  const brokenImages = Array.from(document.querySelectorAll('img'))
    .filter((img) => isVisible(img) && img.complete && img.naturalWidth === 0).length;

  const interactives = Array.from(document.querySelectorAll('a[href],button,input,select,textarea,[role="button"],[tabindex]')).filter(isVisible);
  let smallTargets = 0;
  const smallTargetSamples = [];
  if (viewport === 'mobile') {
    for (const el of interactives) {
      if (el.disabled) continue;
      const r = el.getBoundingClientRect();
      if (r.width < 40 || r.height < 40) {
        smallTargets++;
        if (smallTargetSamples.length < 6) {
          smallTargetSamples.push({ selector: describe(el), w: Math.round(r.width), h: Math.round(r.height) });
        }
      }
    }
  }

  let contrastFails = 0;
  const contrastSamples = [];
  let sub12px = 0;
  const sub12Samples = [];
  let squeezedBlocks = 0;
  const squeezedSamples = [];
  let clippedBlocks = 0;
  const clippedSamples = [];

  for (const el of Array.from(document.querySelectorAll('body *')).slice(0, 1500)) {
    if (!isVisible(el) || el.disabled || el.getAttribute('aria-disabled') === 'true') continue;
    const st = getComputedStyle(el);
    const rect = el.getBoundingClientRect();
    if (isSrOnly(st, rect)) continue;
    const directText = Array.from(el.childNodes).filter((n) => n.nodeType === 3).map((n) => (n.textContent || '').trim()).join(' ').trim();
    const fs = parseFloat(st.fontSize) || 16;
    const fw = parseInt(st.fontWeight, 10) || 400;
    const req = (fs >= 24 || (fs >= 18.66 && fw >= 700)) ? 3.0 : 4.5;

    if (directText.length > 0 && !['SCRIPT', 'STYLE', 'SVG', 'OPTION', 'BUTTON', 'INPUT', 'SELECT', 'TEXTAREA'].includes(el.tagName)) {
      const words = directText.split(/\s+/).filter(Boolean);
      const lh = parseFloat(st.lineHeight) || (fs * 1.35);
      if (words.length >= 3 && rect.width > 0 && rect.width < fs * 6.0 && rect.height >= lh * 2.5) {
        squeezedBlocks++;
        if (squeezedSamples.length < 6) {
          squeezedSamples.push({ selector: describe(el), w: Math.round(rect.width), h: Math.round(rect.height), text: directText.slice(0, 32) });
        }
      }
      if (el.clientWidth > 0 && el.scrollWidth > el.clientWidth + 3) {
        const ox = st.overflowX;
        let clipped = false;
        if ((ox === 'hidden' || ox === 'clip') && st.textOverflow !== 'ellipsis') clipped = true;
        else if (ox === 'visible' && el.parentElement) {
          const pst = getComputedStyle(el.parentElement);
          if ((pst.display.includes('grid') || pst.display.includes('flex')) && el.scrollWidth > el.clientWidth + 6) clipped = true;
        }
        if (clipped) {
          clippedBlocks++;
          if (clippedSamples.length < 6) {
            clippedSamples.push({ selector: describe(el), scrollW: el.scrollWidth, clientW: el.clientWidth, text: directText.slice(0, 32) });
          }
        }
      }
    } else if (el.clientWidth > 0 && el.scrollWidth > el.clientWidth + 6 && el.parentElement) {
      const ox = st.overflowX;
      if (ox !== 'auto' && ox !== 'scroll') {
        const pst = getComputedStyle(el.parentElement);
        if (pst.display.includes('grid') && rect.width < clientWidth * 0.45 && (el.innerText || '').trim().length >= 6) {
          clippedBlocks++;
          if (clippedSamples.length < 6) {
            clippedSamples.push({ selector: describe(el), scrollW: el.scrollWidth, clientW: el.clientWidth, text: (el.innerText || '').trim().slice(0, 32) });
          }
        }
      }
    }

    if (directText.length > 0) {
      if (fs < 11.9) {
        sub12px++;
        if (sub12Samples.length < 6) {
          sub12Samples.push({ selector: describe(el), px: Math.round(fs * 10) / 10, text: directText.slice(0, 32) });
        }
      }
      const fgRaw = parseRgba(st.color);
      if (fgRaw) {
        const bgInfo = effectiveBg(el);
        if (!bgInfo.indeterminate) {
          const fg = composite([fgRaw[0], fgRaw[1], fgRaw[2], fgRaw[3] * effectiveOpacity(el)], bgInfo.rgba);
          const ratio = contrast(fg, bgInfo.rgba);
          if (ratio < req) {
            contrastFails++;
            if (contrastSamples.length < 6) {
              contrastSamples.push({ selector: describe(el), text: directText.slice(0, 32), ratio: Math.round(ratio * 100) / 100, req });
            }
          }
        }
      }
    }

    if ((el.tagName === 'INPUT' || el.tagName === 'TEXTAREA') && el.placeholder) {
      const ph = getComputedStyle(el, '::placeholder');
      const phRaw = parseRgba(ph.color);
      if (phRaw) {
        const bgInfo = effectiveBg(el);
        if (!bgInfo.indeterminate) {
          const op = (parseFloat(ph.opacity) || 1) * effectiveOpacity(el);
          const fg = composite([phRaw[0], phRaw[1], phRaw[2], phRaw[3] * op], bgInfo.rgba);
          const ratio = contrast(fg, bgInfo.rgba);
          if (ratio < 4.5) {
            contrastFails++;
            if (contrastSamples.length < 6) {
              contrastSamples.push({ selector: describe(el) + '::placeholder', text: el.placeholder.slice(0, 32), ratio: Math.round(ratio * 100) / 100, req: 4.5 });
            }
          }
        }
      }
    }
  }

  // Colour-block share of the first screen: sample a grid of points and classify the
  // effective background under each. Strong colour = channel spread >= 45, or dark = every
  // channel <= 64. Pale paper (cream, off-white, alabaster, cool white) counts as neither.
  let blockHits = 0, samples = 0;
  const vw = window.innerWidth, vh = window.innerHeight;
  for (let yi = 0; yi < 20; yi++) {
    for (let xi = 0; xi < 32; xi++) {
      const x = Math.min(vw - 1, Math.round((xi + 0.5) * vw / 32));
      const y = Math.min(vh - 1, Math.round((yi + 0.5) * vh / 20));
      const el = document.elementFromPoint(x, y);
      if (!el) continue;
      samples++;
      const c = effectiveBg(el).rgba;
      const mx = Math.max(c[0], c[1], c[2]), mn = Math.min(c[0], c[1], c[2]);
      if (mx - mn >= 45 || mx <= 64) blockHits++;
    }
  }
  const colorBlockPct = samples ? Math.round((blockHits / samples) * 100) : 0;

  // The design palette.cjs picked for the app: its `<!-- design: <language> | <mood> | hue ... -->`
  // tag after the doctype, and its tokens on :root.
  let language = null;
  const walker = document.createTreeWalker(document, NodeFilter.SHOW_COMMENT);
  while (walker.nextNode()) {
    const m = /^\s*design:\s*([a-z0-9-]+)/i.exec(walker.currentNode.nodeValue || '');
    if (m) { language = m[1].toLowerCase(); break; }
  }
  const rootStyle = getComputedStyle(document.documentElement);
  const paletteLanguage = (rootStyle.getPropertyValue('--palette-language') || '').trim().toLowerCase() || null;
  const paletteMood = (rootStyle.getPropertyValue('--palette-mood') || '').trim().toLowerCase() || null;
  const paletteHue = (rootStyle.getPropertyValue('--palette-hue') || '').trim() || null;
  const bodyBg = effectiveBg(document.body).rgba;
  const creamGround = colorScheme === 'light'
    && ((bodyBg[0] - 0xf7) ** 2 + (bodyBg[1] - 0xf6) ** 2 + (bodyBg[2] - 0xf3) ** 2) <= 16 * 16;

  // Redundant top <header> banner check (Fragment's shell already displays the app title bar).
  const topHeaderEl = Array.from(document.querySelectorAll('header, [role="banner"]')).find((el) => {
    if (!isVisible(el)) return false;
    const r = el.getBoundingClientRect();
    return r.top < 24 && r.width > clientWidth * 0.7 && r.height >= 44;
  });
  const topHeader = topHeaderEl ? describe(topHeaderEl) : null;

  // Heading hierarchy check (no skipped levels like h1 -> h3).
  const headings = Array.from(document.querySelectorAll('h1,h2,h3,h4,h5,h6')).filter(isVisible);
  let headingSkips = 0;
  const headingSkipSamples = [];
  let prevLevel = 0;
  for (const h of headings) {
    const lvl = parseInt(h.tagName[1], 10);
    if (prevLevel > 0 && lvl > prevLevel + 1) {
      headingSkips++;
      if (headingSkipSamples.length < 4) {
        headingSkipSamples.push({ selector: describe(h), jumpedFrom: 'h' + prevLevel, to: 'h' + lvl });
      }
    }
    prevLevel = lvl;
  }

  // Anything modal left open and actually visible on-screen on first load hides the app.
  const onScreenArea = (r) => {
    const iw = Math.max(0, Math.min(r.right, vw) - Math.max(r.left, 0));
    const ih = Math.max(0, Math.min(r.bottom, vh) - Math.max(r.top, 0));
    return iw * ih;
  };
  const overlayOnLoad = [];
  const modalish = document.querySelectorAll('dialog[open],[role="dialog"],[role="alertdialog"],[aria-modal="true"]');
  for (const el of modalish) {
    if (!isVisible(el) || el.closest('[aria-hidden="true"],[inert],[hidden]')) continue;
    if (onScreenArea(el.getBoundingClientRect()) > 0 && overlayOnLoad.length < 4) overlayOnLoad.push(describe(el));
  }
  for (const el of Array.from(document.querySelectorAll('body *')).slice(0, 1500)) {
    if (overlayOnLoad.length >= 4) break;
    const st = getComputedStyle(el);
    if (st.position !== 'fixed' || !isVisible(el) || el.closest('[aria-hidden="true"],[inert],[hidden]')) continue;
    const id = (el.id + ' ' + (typeof el.className === 'string' ? el.className : '')).toLowerCase();
    if (!/modal|overlay|backdrop|lightbox|popup|scrim/.test(id)) continue;
    if (onScreenArea(el.getBoundingClientRect()) >= vw * vh * 0.25) overlayOnLoad.push(describe(el));
  }

  return {
    language,
    paletteLanguage,
    paletteMood,
    paletteHue,
    creamGround,
    colorBlockPct,
    topHeader,
    headingSkips,
    headingSkipSamples,
    overlayOnLoad,
    overflowPx,
    overflowSamples,
    mainWidthPx,
    clientWidth,
    brokenImages,
    smallTargets,
    smallTargetSamples,
    sub12px,
    sub12Samples,
    squeezedBlocks,
    squeezedSamples,
    clippedBlocks,
    clippedSamples,
    contrastFails,
    contrastSamples,
  };
};

(async () => {
  const watchdog = setTimeout(() => {
    console.error('check.cjs timed out after 180s');
    process.exit(1);
  }, 180000);
  watchdog.unref();

  const bridged = await resolveReachableUrl(rawUrl);
  const url = bridged.url;
  const browser = await playwright.chromium.launch({ headless: true });
  const views = {};
  const screenshots = {};
  let allOk = true;

  try {
    const passes = [
      { key: 'desktop_light', viewport: 'desktop', width: 1440, height: 900, colorScheme: 'light', shot: 'desktop-light.png' },
      { key: 'desktop_dark', viewport: 'desktop', width: 1440, height: 900, colorScheme: 'dark', shot: 'desktop-dark.png' },
      { key: 'mobile_light', viewport: 'mobile', width: 390, height: 844, colorScheme: 'light', shot: 'mobile-light.png' },
      { key: 'mobile_dark', viewport: 'mobile', width: 390, height: 844, colorScheme: 'dark', shot: null },
    ];

    for (const p of passes) {
      const ctx = await browser.newContext({
        viewport: { width: p.width, height: p.height },
        colorScheme: p.colorScheme,
        deviceScaleFactor: 2,
      });
      const page = await ctx.newPage();
      const errors = [];
      page.on('console', (msg) => {
        if (msg.type() !== 'error') return;
        const locUrl = msg.location ? (msg.location().url || '') : '';
        if (locUrl.endsWith('/favicon.ico')) return;
        errors.push(msg.text().slice(0, 200));
      });
      page.on('pageerror', (err) => errors.push(String(err).slice(0, 200)));

      await page.goto(url, { waitUntil: 'networkidle', timeout: 20000 }).catch(() => page.goto(url, { waitUntil: 'load', timeout: 20000 }));
      await page.waitForTimeout(350);

      const metrics = await page.evaluate(AUDIT_FN, { viewport: p.viewport, colorScheme: p.colorScheme });
      metrics.errors = errors;

      if (p.shot) {
        const shotPath = path.join(outDir, p.shot);
        await page.screenshot({ path: shotPath, fullPage: false });
        screenshots[p.key] = shotPath;
      }

      const failures = [];
      const isPlainFragment = metrics.language === 'fragment-plain';
      if (p.key === 'desktop_light') {
        if (!isPlainFragment) {
          if (!metrics.language || !LANGUAGES.includes(metrics.language)) {
            failures.push(`design tag missing or unknown (${metrics.language}): put the <!-- design: ... --> line that palette.cjs printed right after <!doctype html>`);
          } else if (metrics.paletteLanguage && metrics.paletteLanguage !== metrics.language) {
            failures.push(`the design tag says ${metrics.language} but palette.cjs picked ${metrics.paletteLanguage} for this app: use the tag it printed and build in ${metrics.paletteLanguage}`);
          }
          if (!metrics.paletteLanguage || !metrics.paletteMood || !(metrics.paletteMood in MOOD_FLOORS)) {
            failures.push('palette tokens not found on :root: run scripts/palette.cjs and paste its whole output at the top of the stylesheet, then colour everything with those tokens');
          } else if (metrics.colorBlockPct < MOOD_FLOORS[metrics.paletteMood]) {
            failures.push(`colorBlockPct ${metrics.colorBlockPct} is under ${MOOD_FLOORS[metrics.paletteMood]} for a ${metrics.paletteMood} palette: give --ground or --block more of the first screen (the language pack says where the colour block goes)`);
          }
          if (metrics.creamGround) {
            failures.push('the page ground is the default pale cream: set the page background to var(--ground) from the palette');
          }
        }
        if (metrics.topHeader) {
          failures.push(`redundant top <header> banner (${metrics.topHeader}): Fragment's shell already shows the title bar — use a <section> or <div> summary strip instead of <header> or role="banner"`);
        }
        if (metrics.headingSkips > 0) {
          failures.push(`heading level skipped (${metrics.headingSkipSamples.map((s) => `${s.selector}: ${s.jumpedFrom}->${s.to}`).join(', ')}): use sequential heading levels`);
        }
      }
      if (metrics.overlayOnLoad.length) {
        failures.push(`overlay open on first load (${metrics.overlayOnLoad.join(', ')}): reset test state so the app opens on its working screen`);
      }
      metrics.failures = failures;

      const passOk =
        failures.length === 0 &&
        errors.length === 0 &&
        metrics.overflowPx <= 1 &&
        metrics.brokenImages === 0 &&
        metrics.sub12px === 0 &&
        metrics.squeezedBlocks === 0 &&
        metrics.clippedBlocks === 0 &&
        metrics.contrastFails === 0 &&
        (p.viewport !== 'mobile' || metrics.smallTargets <= 2);

      if (!passOk) allOk = false;
      views[p.key] = { ok: passOk, ...metrics };
      await ctx.close();
    }
  } finally {
    await browser.close().catch(() => {});
    bridged.close();
  }

  console.log(JSON.stringify({ ok: allOk, screenshots, views }, null, 2));
  process.exit(0);
})().catch((err) => {
  console.error(err);
  process.exit(1);
});
