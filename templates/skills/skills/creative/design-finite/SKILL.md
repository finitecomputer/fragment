---
name: design-finite
description: Design apps, sites, charts and games. Review UI contrast.
metadata:
  hermes:
    tags: [Design, UI, Typography, Data Visualization]
    related_skills: [apps-finite, image-generation-finite]
---

# Design for Fragment

Follow the person's brief and existing brand. For a focused edit, keep what
works. For critique only, start with the element the person named, or else
the biggest obstacle to the task. Report the problem it creates for the user
and a concrete improvement. Use supplied colors or measurements directly.
Build or edit only when asked. Follow `apps-finite` for state, the first
reveal and sharing.

## Compose the working screen

What will someone come back to do? Open on the content that lets them do it.
The shell already names the app. Put the action beside the facts needed to
take it and show its effect there. Open secondary forms and details in context.

Let the subject shape the typography, proportions and one useful detail.
Use these as starting points.

- **Ledger** — ruled rows, aligned figures and a total that explains what changed.
- **Workspace** — a compact list beside a selected item. Open a real item on desktop.
- **Instrument** — a precise readout and tactile controls grouped by what they change.
- **Folio** — a quiet index, expressive type and a comfortable reading measure.
- **Graphic print** — bold numbers, flat color and strong divisions by time or place.
- **Console** — live signals on shared scales. See [Data visualization](references/dataviz.md).
- **Catalogue** — distinct silhouettes, materials and captions that invite comparison.
- **Play** — legible pieces and clear pressed, progress and outcome states. See [Games](references/games.md).

On a phone, keep names, deciding values and status together. Let long names
wrap and secondary details expand in place. Keep controls near the readout.
Use desktop space to show related views together. For generated imagery,
follow `image-generation-finite`.

## Set the palette and controls

Reuse existing tokens for edits. For a new custom palette, pick a hue from the subject and
a contrasting accent by name or OKLCH angle. Choose `daylight` for white with
strong ink, `tinted` for colored paper, `bold` for saturated print, or `deep`
or `night` for a dark canvas. For example, from the app directory run

```sh
node "${HERMES_SKILL_DIR}/scripts/palette.cjs" indigo tinted amber > site/palette.css
```

For plain Fragment styling, link `./__fragment.css` and replace all three
arguments with `fragment` to get just the layout and control rules.
Link `./palette.css` before your styles. With a custom palette, use `--ink` or `--ink-2` on
`--ground` and `--surface`. Use `data-fill="accent"` for the key action and
`data-fill="block"` for a field of color. Let children inherit the paired
text color. Wrap control groups with `data-actions`.

Use a main landmark, sequential headings, 15–17px body text and labels at
least 12px. Give each control its own 44 × 44px tap area, including toggles
and small icons. Keep bars in normal flow. Preserve keyboard focus, unsaved
input and reduced motion.

## Measure text contrast

Measure text contrast against every background the text role can appear on,
including interactive states and each shipped color mode. Normal text needs
at least 4.5:1, including muted labels, captions and placeholders. Use 3:1 only
for large text (at least 18 pt regular or 14 pt bold). A muted role still has to be
readable; reserve lower-contrast treatment for genuinely disabled controls or
pure decoration. Verify the actual foreground/background pairs, accounting for
opacity, rather than assuming a token name or lightness difference guarantees
contrast. For a contrast review, report each style’s ratio, its AA minimum
and whether it passes. Compare the unrounded ratio against the minimum.
Verify any suggested replacement on the same background.
See [WCAG text contrast](https://www.w3.org/WAI/WCAG22/Understanding/contrast-minimum.html).

## Check the result once

Use the browser pass in `apps-finite`. Keep the first reveal quick. When
checking the finished app, cover these together.

- **Layout.** Inspect desktop (1280px) and phone (390px) in both themes. Check
  real text contrast as above, wrapping without clipped or overflowing text,
  and reachable controls while scrolling. Look for errors rendered on the page
  as well as in the console.
- **Behavior.** Perform the main action and verify its visible result. For
  saved data, reload and find the same values in the list or history. Use
  disposable entries and clean up. On failure, keep the input and explain how to recover.
- **Access.** Test as the intended user. Keep edits restricted to editors by
  default. Offer read-only viewers a clear view without unusable edit controls.
  Never widen an operation's role or the app's visibility to make a test pass.

Fix concrete defects together, recheck what changed and share promptly.
Say what remains untested. Skip extra polish rounds.
