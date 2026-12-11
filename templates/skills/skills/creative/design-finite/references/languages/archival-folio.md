# Design language: Archival Folio

> A museum catalogue: an index rail beside an open reading page, large serif titles, no cards. A field guide, a monograph, a cellar book.

## Structure (colours come only from the palette tokens)
- **Rail and page:** a full-viewport split (`--main-max: 100%`, no outer padding). The left **rail** (`320px–400px`, full height) holds search, filters and the numbered index. The right **page** (`--ground`) shows the selected entry, with entry 01 open on load. Never an empty "select an entry" pane.
- **Where the colour block goes:** the rail is `--block` with `--on-block` and `--on-block-2` text; the active entry is marked with `--block-accent`.
- **No boxes:** the page has no cards. Sections are separated by space and `1px solid var(--rule)` hairlines; reading width `60ch–68ch`.

## Signature craft (use at least 3)
1. **Specimen title:** the entry title in italic serif `2.6rem–3.6rem`, `line-height: 1.05`, with a short `32px × 2px` `--accent` rule beneath.
2. **Metadata row:** `Season`, `Origin`, `Logged` as a borderless row of `13px` sentence-case labels over `15px` values. No all-caps eyebrows.
3. **Numbered index:** rail entries as `01 Name / secondary line`, the number in mono; the active row gets a `--block-accent` marker and a `color-mix(in oklab, var(--on-block) 10%, transparent)` fill.
4. **Plate:** one simple inline SVG illustration per entry (leaf, vessel, bottle, bird) drawn in `--ink` strokes with one `--accent` fill, framed by hairlines with a `12px` mono caption.
5. **Margin notes:** dates and scores set in the page margin in `--ink-2`, `tabular-nums`.

## Typography
- Titles and prose: `"Iowan Old Style"`, `"Palatino Linotype"`, Georgia, serif. Labels and controls: `"Funnel Sans"`, sans-serif, `12px` minimum.

## Best fit
An index of entries with one entry open to read.
