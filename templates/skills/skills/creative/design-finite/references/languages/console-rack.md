# Design language: Console Rack

> A studio rack or control room wall: full-bleed modules, mono readouts, status lights, a keyboard legend.

## Structure (colours come only from the palette tokens)
- **Modules, edge to edge:** the screen is divided into full-bleed rack modules separated by `1px solid var(--rule)` hairlines (`--main-max: 100%`, no outer padding, no rounded cards, no shadows). Each module has a `12px+` mono label and a status light.
- **Where the colour block goes:** the top status module (or a left telemetry column) is `--block` with `--on-block` text and holds the live headline readouts. With a `night` or `deep` palette the whole page already is the block.
- **Density:** compact, `8px` and `12px` gaps, `13px–14px` text; charts fill their module.

## Signature craft (use at least 3)
1. **Live readouts:** key values in `JetBrains Mono` `2.5rem–4.5rem`, `tabular-nums`, in `--accent-ink` on the ground or `--block-accent` on the block, each with its unit in `--ink-2` and a small sparkline or meter.
2. **Status lights:** an `8px` round light before each module label in `--good`, `--warn` or `--bad`, with the state written beside it.
3. **Segmented meters:** levels drawn as rows of small blocks (`10px × 14px`, `2px` gap), filled ones in a `--series` colour.
4. **Keyboard legend:** a bottom strip listing shortcuts as `kbd` keycaps (`1px solid var(--rule)`, `border-radius: 4px`, mono `12px`).
5. **Segmented modes:** ranges and modes as segmented button rows, `min-height: 44px`.

## Typography
- `JetBrains Mono` for figures, labels and axes (`12px` minimum); `"Funnel Sans"` for sentences.

## Best fit
Live numbers and charts that update.
