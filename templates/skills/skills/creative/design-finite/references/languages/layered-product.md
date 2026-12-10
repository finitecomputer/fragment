# Design language: Layered Product

> A calm, precise product interface: quiet layers, hairline borders, one confident accent. Linear, Stripe, a well-made settings screen.

## Structure (colours come only from the palette tokens)
- **Layers, not boxes:** the page is `--ground`; panels are `--surface` with `1px solid var(--rule)` and `border-radius: 10px`. At most two layers deep. One soft shadow only on things that float (menus, the detail drawer): `0 8px 24px rgb(0 0 0 / 0.12)`.
- **Where the colour block goes:** a full-height navigation rail (`240px–280px`) or a full-width summary strip (`<section>` or `<div>`, never a `<header>` banner) in `--block`, with `--on-block` text. It holds the app's key figure or the main navigation, never decoration.
- **Density:** rows `44px–48px` tall, `13px–14px` labels, `15px` body, `8px` spacing steps (8, 16, 24, 32).

## Signature craft (use at least 3)
1. **Summary strip:** 3–4 key figures in a row, each a `1.75rem–2.25rem` weight-650 number with `tabular-nums` and a `13px` sentence-case label beneath. No card around each one; hairline dividers between them.
2. **Segmented filters:** filters as one segmented control (`min-height: 40px`, `--surface` track, active segment `--accent` with `--on-accent`), not a row of loose pills.
3. **List + detail:** a list on the left, the selected item's detail on the right, first item selected on load. The active row has a `3px` `--accent` left edge and a `--surface` fill.
4. **Status as form:** states shown as a small dot plus word in `--good`, `--warn` or `--bad`, never colour alone.
5. **Primary action once:** exactly one filled `--accent` button per screen; every other action is a bordered or text button.

## Typography
- `"Funnel Sans"`, `"Inter"`, system-ui, sans-serif for everything; numbers `tabular-nums`; `JetBrains Mono` only for ids and codes. Headings weight 600–650, `letter-spacing: -0.01em`. Sentence case throughout.

## Best fit
A list with filters and a detail view; records someone manages every day.
