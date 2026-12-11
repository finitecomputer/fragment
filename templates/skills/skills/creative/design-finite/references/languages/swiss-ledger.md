# Design language: Swiss Ledger

> A drafted sheet: a visible grid, square corners, ruled rows, big tabular figures. An engineer's title block, a printed timetable.

## Structure (colours come only from the palette tokens)
- **Grid you can see:** content hangs on a 12-column grid; sections are divided by `1px` or `2px solid var(--rule)` lines that run the full width. `border-radius: 0` everywhere. No shadows, no cards.
- **Where the colour block goes:** a title band (`<section>`, never a `<header>` banner) in `--block` with `--on-block` text holding the sheet title, the period and the headline total, or a fixed left column `280px–320px` wide.
- **Rows, not cards:** every collection is a ruled table or ledger: right-aligned numbers, left-aligned names, a `2px` rule under the header row.

## Signature craft (use at least 3)
1. **Title block:** a boxed grid of small labelled cells (`Sheet`, `Period`, `Rev`, `Total`) in the title band, `12px–13px` mono labels above `1.1rem` values.
2. **Oversized totals:** the one figure that matters at `clamp(3rem, 6vw, 5rem)`, weight 700, `tabular-nums`, `letter-spacing: -0.03em`.
3. **Row index:** rows numbered `01`, `02`, `03` in mono `--ink-2` in a narrow first column.
4. **Signal marks:** overdue or over-budget values get a `--accent` square marker (`8px`) before the number and `--bad` text; totals rows get a `2px` top rule.
5. **Drafting grid:** an optional faint grid on the colour block only: `background-image: linear-gradient(color-mix(in oklab, var(--on-block) 12%, transparent) 1px, transparent 1px), linear-gradient(90deg, color-mix(in oklab, var(--on-block) 12%, transparent) 1px, transparent 1px); background-size: 24px 24px;`

## Typography
- `"Funnel Sans"`, `"Helvetica Neue"`, Arial, sans-serif; all figures and labels in `JetBrains Mono` with `tabular-nums`, `12px` minimum.

## Best fit
A table of rows that add up: money, time, quantities, checklists with counts.
