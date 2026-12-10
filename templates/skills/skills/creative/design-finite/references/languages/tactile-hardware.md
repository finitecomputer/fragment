# Design language: Tactile Hardware

> A physical device on a desk: a display face above a control slab, round keys, a recessed readout. Braun, Teenage Engineering, a kitchen scale.

## Structure (colours come only from the palette tokens)
- **Face and slab:** the screen is one object, centred, `max-width: 880px–1040px`, `border-radius: 20px`, `1px solid var(--rule)`. The upper **face** (`--surface`) shows the display; the lower **slab** holds every control.
- **Where the colour block goes:** the slab is `--block` with `--on-block` labels, and it covers at least a third of the device. Controls never sit on the face.
- **Outside the device:** the page around it is `--ground`; history or logs sit below the device as a plain ruled list, not inside it.

## Signature craft (use at least 3)
1. **Recessed readout:** the key number in an inset window: `box-shadow: inset 0 2px 5px rgb(0 0 0 / 0.3)`, `border-radius: 8px`, `JetBrains Mono` at `2.5rem–4rem`, `tabular-nums`.
2. **Round keys:** circular buttons `48px–64px` with a `1px` inner ring (`box-shadow: inset 0 0 0 1px color-mix(in oklab, var(--on-block) 30%, transparent)`); the one primary key is `--accent` with `--on-accent`.
3. **Paired steppers:** minus and plus as two round keys either side of the value, `min-width: 44px`.
4. **Real switches:** toggles with a visible track (`44px × 24px`) and a round thumb, never a checkbox.
5. **Printed labels:** a `12px–13px` sentence-case label under each control in `--on-block-2`, like silk-screened text. Never all caps.

## Typography
- `"Funnel Sans"`, `"Helvetica Neue"`, Arial, sans-serif; readouts in `JetBrains Mono`.

## Best fit
One instrument with controls and a readout.
