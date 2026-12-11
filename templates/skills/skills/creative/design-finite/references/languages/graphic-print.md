# Design language: Graphic Print

> A screen-printed broadsheet: thick ink rules, flat colour, hard offset shadows, a stamp. A risograph zine, a gig poster, a market flyer.

## Structure (colours come only from the palette tokens)
- **Flat ink:** `2px solid var(--ink)` borders, `border-radius: 0` (or `4px` at most), no gradients, no blur. Panels are `--surface` with a hard offset shadow: `box-shadow: 4px 4px 0 var(--ink)`.
- **Where the colour block goes:** a full-width band in `--block` with `--on-block` text carries the headline status or hero figure, at least a quarter of the first screen. With a `daylight` palette the band is the page's one flood of colour.
- **Full-width boards:** weeks, boards and schedules use the whole width (`--main-max: 100%`) as a grid of outlined columns.

## Signature craft (use at least 3)
1. **Halftone band:** a dot screen over the colour block: `background-image: radial-gradient(color-mix(in oklab, var(--on-block) 22%, transparent) 1.1px, transparent 1.2px); background-size: 9px 9px;`
2. **Misregistered numerals:** hero numbers at `3.2rem–5rem`, weight 900, `line-height: 0.95`, with `text-shadow: 3px 3px 0 var(--accent)`. Only on display numbers, never on body text.
3. **Rubber stamp:** one tilted label (`transform: rotate(-2deg)`, `2px dashed var(--accent-ink)`, mono `12px+`) for a status such as "ready" or "sold out". One or two per page.
4. **Press on tap:** buttons and cards shift on press: `transform: translate(2px, 2px); box-shadow: 2px 2px 0 var(--ink)`.
5. **Section numbers:** sections headed `01`, `02`, `03` in weight-900 `--accent-ink` beside a `2px` ink rule.

## Typography
- Display: heavy condensed sans (`"Arial Narrow"`, `"Helvetica Neue"`, Impact, sans-serif; weight 900; `letter-spacing: -0.02em`). Body: `"Funnel Sans"` or Georgia at `15px–16px`. Small labels: `JetBrains Mono`, `12px` minimum.

## Best fit
A board or schedule people gather round: a week, a sign-up sheet, a plan, a puzzle grid.
