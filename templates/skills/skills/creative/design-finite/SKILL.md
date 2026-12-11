---
name: design-finite
description: Art-directed visual design for Fragment web apps, tools, planners, dashboards, instruments, archives, and interactive experiences. Pairs 8 structural design languages (`references/languages/*.md`) with a palette generator (`scripts/palette.cjs`) that picks among the languages, subject colours and moods that fit the app and prints contrast-checked light and dark tokens, plus anti-slop calibration, interactive software craft, and single-pass Playwright + vision verification. Load alongside `apps-finite` whenever building or redesigning a web app.
---

# Design for Fragment — a language and a palette for each subject

Build every app so it looks designed for its exact subject: its own structure, its own colour. Never a generic template, and never the same costume twice.

**Five required steps. The app is not finished until all five are done, even for a small or simple app:**
1. **Honour explicit style requests first:** if the user asks for Fragment's plain/clean look, link `./__fragment.css`, put `<!-- design: fragment-plain -->` right after `<!doctype html>`, and skip `palette.cjs` (jump straight to step 4 after building). If the user named a colour, mood or style, run `palette.cjs --fixed`. Otherwise, name the options that fit this app (section 2: two languages, three coloured objects, two moods) and run `palette.cjs` — it picks one of each and prints the design tag and colour tokens.
2. `skill_view` the pack of the language it picked before writing any CSS.
3. Put the tag it printed right after `<!doctype html>` in `site/index.html`, and its tokens at the top of the stylesheet.
4. After deploying, run `check.cjs` (section 4), look at its screenshots once with `vision_analyze`, fix every defect reported, redeploy once, and confirm `check.cjs` prints `"ok": true`.
5. Leave the app on its working screen (no dialog, summary, win screen or confirm open on load, no leftover test entries) and **stop and share the link immediately** once `check.cjs` is `"ok": true`.

## 1. Break the 4 AI-slop defaults first

Without deliberate steering, generated web apps collapse into the same four tells:
1. **Pale-paper SaaS cards everywhere:** a cream or off-white page + rounded white cards + muted terracotta or forest green + identical card grids.
2. **Tiny ALL-CAPS eyebrow clutter:** tracked-out `10px–11px` uppercase eyebrows above every heading, middle-dot meta chains (`A · B · C`), and arrow-suffixed buttons. (Tiny `<12px` labels also fail accessibility.)
3. **Narrow floating columns & empty split panes:** trapping multi-column planners/boards in `40rem`, or leaving the right pane of a master-detail view empty with *"Select an item..."* on first open.
4. **One costume for everything:** the same colour and the same layout whatever the subject. A sourdough log, a wine cellar and a solar monitor should not look related.

## 2. You name the options, the script picks

Structure and colour are chosen separately, so any language can wear any palette. You do not make the final choice yourself: left to choose, every builder reaches for the same few favourites and the apps come out alike. Name the options that truly fit this app, and `palette.cjs` picks one of each from the app's name. Every option you name must be one you would be glad to build.

### 2a. Two design languages (structure, type, craft — no colours)

Judge by the shape of the app's **main screen**, not by its topic, and name the **two** languages that could carry that screen.

| Language | What it looks like | The main screen is |
|---|---|---|
| `layered-product` | Quiet layers, hairlines, a nav rail or summary header, one accent | A list with filters and a detail view; records someone manages every day |
| `swiss-ledger` | Visible grid, square corners, ruled rows, a title block, big totals | A table of rows that add up: money, time, quantities, checklists with counts |
| `tactile-hardware` | One device: display face above a control slab, round keys, recessed readout | One instrument with controls and a readout |
| `archival-folio` | Index rail beside an open reading page, serif titles, no cards | An index of entries and one entry open to read |
| `graphic-print` | Thick ink rules, flat colour, hard offset shadows, halftone band, a stamp | A board or schedule people gather round: a week, a sign-up sheet, a plan, a puzzle grid |
| `console-rack` | Full-bleed modules, mono readouts, status lights, keyboard legend | Live numbers and charts that update |
| `poster-editorial` | Giant type, one full-width band, asymmetric grid, numbered rows | A catalogue or announcement someone browses |
| `soft-playful` | Round panels, chunky pills, big friendly numerals, tap bounce | One person's daily check-in, a streak or score, a quick casual game |

### 2b. Three coloured objects and two moods, from the subject

- **Three objects:** name three real, specific objects from *this* subject's world, each a clearly different colour, and give each one's hue as an angle (`0–360`) or a name (`palette.cjs --list` prints the names and where the colours sit). Each must be an object only this subject has: if the same object could describe a different app, choose a more specific one. The script refuses hues less than 60 degrees apart, so three shades of one colour will not pass. One object becomes the page's colour and another becomes the accent.
- **Two moods:** name the two that fit how the app should feel in use, not its category. At most one of them may be `daylight` or `tinted`.

| Mood | The page becomes | The app should feel |
|---|---|---|
| `night` | Near-black, the hue as glow | Watched live, or used in low light |
| `deep` | A dark, rich version of the hue with light text | Slow, focused, a little ceremonial; about things people treasure |
| `bold` | The hue at full strength as the page itself | Loud, energetic, celebratory, competitive, or selling something |
| `tinted` | A clear pastel of the hue, white panels on top | Gentle and personal; a quiet daily routine |
| `daylight` | A white page with the hue as one strong block and accent | Like paperwork: dense tables, long reading |

```sh
node "${HERMES_SKILL_DIR}/scripts/palette.cjs" --app "<the app's name>" \
  --languages <language>,<language> \
  --hue "<angle|name> <object>" --hue "<angle|name> <object>" --hue "<angle|name> <object>" \
  --moods <mood>,<mood>
```

Run it once and build what it picks; do not rerun it with other options to get a different answer. Its first lines give the design tag to paste and the language pack to `skill_view` (plus `references/dataviz.md` for charts or `references/games.md` for games) before writing CSS.

If the user asked for Fragment's plain/clean look, link `./__fragment.css`, put `<!-- design: fragment-plain -->` after `<!doctype html>`, and skip `palette.cjs`. If the user named a colour, mood or style, follow the user with `palette.cjs --fixed --language <language> --hue "<angle|name> <object>" --mood <mood>`.

Paste everything from `:root` down at the top of `site/style.css`. Then:
- **Colour only with the tokens.** `--ground` is the page, `--surface` a panel, `--block` the language's big colour block. Text is `--ink` or `--ink-2` (also `--accent-ink`, `--good`, `--warn`, `--bad`) on ground and surface, `--on-block`, `--on-block-2` or `--block-accent` on the block, and `--on-accent` on `--accent`. Those pairs are contrast-checked; any other text pairing is not.
- **No hand-picked hex values** for text or backgrounds. For a softer fill, mix tokens: `color-mix(in oklab, var(--accent) 14%, var(--surface))`, and keep text on it `--ink`.
- **Charts** use `--series-1` to `--series-4` for marks and `--ink-2` for axes and labels.
- The output already includes the dark scheme (or says the palette is one mood), so do not write your own.

**Colour floor:** `check.cjs` measures `colorBlockPct`, the share of the first desktop screen (1440x900, light scheme) that is strong colour or dark. White and pale panels count as neither. The floor follows the mood: `night` and `deep` 60%, `bold` 45%, `tinted` 30%, `daylight` 10%. Each language pack says where its colour block goes; a `night`, `deep` or `bold` palette colours the whole page, not just a header.

## 3. Interactive software craft (non-negotiable floor)

- **Compose for the real workflow:** Compare two distinct functional layouts mentally (e.g., full 7-day board + live grocery rail vs tabbed stack; two-pane reader vs list) and build the one that puts the user's primary task front and center. Always pre-select and render the first entry in any master-detail view.
- **No redundant top header:** Fragment's shell already displays the app title bar. Start directly with useful content; use `<section>` or `<div>` for summary strips or title bands, never a `<header>` or `role="banner"` bar unless asked for a banner.
- **Sequential headings:** never skip heading levels (use `h1` → `h2` → `h3`, not `h1` → `h3`).
- **Full viewport when earned:** If linking `./__fragment.css`, immediately override `--main-max` (`78rem`–`100%` for wide boards/split-panes; `48rem`–`56rem` for focused utilities) and colour everything from the palette tokens — or omit `./__fragment.css` completely for full bespoke control.
- **Keep every mechanical detail clean on the first write:**
  - **Every text node `>= 12px`** (never `10px` or `11px` micro-labels!).
  - **Every interactive control `>= 40px` tall/wide on mobile** (including small `×` delete, swap, mute, and stepper buttons — use `min-width: 40px; min-height: 40px` or expanded touch padding!).
  - **Custom checkboxes:** always set explicit `width: 20px; height: 20px; flex-shrink: 0;` (never let flex stretch a checkbox into a tall oval!).
  - **Both light and dark modes >= 4.5:1 text contrast**, including muted captions and input `::placeholder` (use `--ink-2` for both).
  - Include `@media (prefers-reduced-motion: reduce) { *, *::before, *::after { animation-duration: 0.01ms !important; transition-duration: 0.01ms !important; } }`.
  - Use `font-variant-numeric: tabular-nums` on every number, timer, and date.

## 4. Build fast, inspect once with real eyes, fix once, then stop

Keep the implementation clean and concise (`site/index.html`, `site/style.css`, `site/app.js` + minimal `app.js` operations) so you finish quickly and **always** have time to inspect and fix before finishing:

1. Deploy with `fragment deploy` and grab the live share URL (`?view=...`).
2. Run the shared QA script once:
   ```sh
   node "${HERMES_SKILL_DIR}/scripts/check.cjs" "<live_share_url>" /tmp/design-qa
   ```
   `check.cjs` already bridges local `*.fragment.localhost` HTTP and WebSocket traffic and prints exact element selectors for every failure (`contrastSamples`, `smallTargetSamples`, `clippedSamples`, `squeezedSamples`, `sub12Samples`, `overflowSamples`, `failures`).
3. Read the JSON summary **and** inspect `/tmp/design-qa/desktop-light.png` plus `/tmp/design-qa/desktop-dark.png` (or `mobile-light.png`) with `vision_analyze`.
   - Fix every line in `failures`, every reported defect, and any visual weakness you spot in the PNGs (generic feel, empty pane, cramped column, weak focal point).
4. Reset any test state (dialogs, win screens, test entries), redeploy once, confirm `check.cjs` prints `"ok": true`, and **stop and share the link immediately**.
   - **Hard stop rule:** do **not** write custom Playwright test harnesses or local proxy scripts, do **not** run extra visual passes once `check.cjs` is `"ok": true`, and do **not** call `skill_manage` during an app build.
