# Design language: Poster Editorial

> A magazine spread set like a poster: enormous type, one full-width band, an asymmetric grid, numbered items. No cards.

## Structure (colours come only from the palette tokens)
- **Type is the image:** the page's key word or number at `clamp(4rem, 9vw, 9rem)`, weight 800–900, `letter-spacing: -0.04em`, `line-height: 0.9`.
- **Where the colour block goes:** one full-bleed band in `--block` with `--on-block` text carries that giant type, the featured item or the main call to action. Keep it between a quarter and 45% of the first screen (about `225px–400px` tall at 1440×900): the first items must show above the fold.
- **Asymmetric 12-column grid:** content hangs off the grid with deliberate empty columns; `3px solid var(--ink)` rules divide sections. No cards, no shadows, no radius.

## Signature craft (use at least 3)
1. **Index numbers:** items numbered `01–12` in weight-800 figures (`2rem–3rem`) beside each row.
2. **Ruled item rows:** each item is a full-width row: number, name in `1.4rem–1.8rem` weight 700, one line of description, price or figure right-aligned in `tabular-nums`.
3. **Cropped type:** the giant word may run to the band's edge and crop slightly; nothing else overlaps.
4. **Underline links:** actions as bold text with a `2px` `--accent-ink` underline; the one primary action is a square `--accent` button.
5. **Small caps of information:** stock, dates and status as `13px` labels in `--ink-2`, with `--bad` or `--good` for sold out or available.

## Typography
- `"Funnel Sans"`, `"Helvetica Neue"`, Arial, sans-serif; body `16px–17px`; captions `13px`, never under `12px`.

## Best fit
A catalogue or announcement someone browses.
