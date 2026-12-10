# Design language: Soft Playful

> Friendly and round: big soft shapes, chunky pills, large numerals, a little bounce. A good habit app, a family board, a party game.

## Structure (colours come only from the palette tokens)
- **Round and roomy:** panels are `--surface` with `border-radius: 24px` and no border; spacing is generous (`20px–32px`). One soft shadow on panels: `0 6px 0 color-mix(in oklab, var(--ink) 12%, transparent)`.
- **Where the colour block goes:** a large rounded hero panel in `--block` with `--on-block` text holds the headline number or today's state (`border-radius: 32px`, at least a quarter of the first screen). On a `tinted` or `bold` palette the coloured ground shows all around the panels.
- **One column on phones, a board on desktop:** the full width is used for weeks and boards; nothing is trapped in a narrow centre column.

## Signature craft (use at least 3)
1. **Big friendly numeral:** the key number (streak, score, count) at `3.5rem–5rem`, weight 800, inside a circle or blob (`border-radius: 50%` or `40% 60% 55% 45%`) filled with `--accent`, text `--on-accent`.
2. **Chunky pills:** tags, days and choices as pills `min-height: 44px`, `border-radius: 999px`, weight 600; the selected pill is `--accent` with `--on-accent`.
3. **Tap feedback:** buttons sink on press (`transform: translateY(3px)`, shadow removed), with a `120ms` ease.
4. **Progress you can count:** progress drawn as a row of dots or rounded segments, done ones in `--accent`, not a thin bar.
5. **Warm empty states:** one sentence of plain, friendly copy and one clear action; no illustrations required.

## Typography
- `"Funnel Sans"`, `"Nunito"`, `"Helvetica Neue"`, sans-serif; weight 800 for display, 500 for body; `16px` body, `12px` minimum.

## Best fit
One person's daily check-in, a streak or score, a quick casual game.
