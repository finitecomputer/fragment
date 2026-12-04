# Changelog fragment

Public, visual release notes fragment for Finite. Point your deployment's
`changelog_fragment` config (`deploy/example.jsonc`) at this fragment's name
(or full `https://` URL) after publishing it with `visibility: public`.

## Publishing a new release entry

1. Drop screenshots or short clips (`.png`, `.webp`, `.jpg`, `.gif`, `.svg`, `.mp4`, `.webm`) into `site/media/` — or upload large binaries with `fragment blob put` and reference `./__blob/<sha256>`.
2. Add a markdown file under `site/entries/<id>.md` (for example `site/entries/2026-12-10.md`).
   - Inline screenshots work directly in markdown:
     ```markdown
     ![Linear connection settings](../media/2026-12-10-linear.png)
     ```
     or Obsidian-style embeds `![[2026-12-10-linear.png]]` (resolved from `site/media/`).
   - Standalone markdown images automatically upgrade to framed, captioned, click-to-zoom figures.
3. Prepend an entry to `site/entries/index.json`:
   ```json
   {
     "id": "2026-12-10",
     "date": "December 10, 2026",
     "version": "v2026.12.10",
     "title": "Short release headline",
     "summary": "One-line summary shown in the card header.",
     "tags": ["Platform", "Computer"],
     "versions": ["0123456789ab"],
     "hero": {
       "src": "media/2026-12-10-hero.png",
       "darkSrc": "media/2026-12-10-hero-dark.png",
       "lightSrc": "media/2026-12-10-hero-light.png",
       "alt": "Overview screenshot of the release",
       "caption": "Optional caption shown below the hero visual."
     },
     "media": [
       {
         "src": "media/2026-12-10-detail-1.png",
         "alt": "First detail screenshot",
         "caption": "Side-by-side gallery item with click-to-zoom lightbox."
       },
       {
         "src": "media/2026-12-10-demo.mp4",
         "poster": "media/2026-12-10-demo-poster.png",
         "alt": "Short walkthrough clip",
         "caption": "MP4 and WebM clips render as inline HTML5 video."
       }
     ],
     "file": "2026-12-10.md"
   }
   ```
   - `hero` and `media` are both optional; each item accepts either a plain path string or an object (`src`, optional `lightSrc`/`darkSrc` for theme-aware screenshots, `alt`, `caption`, `poster`).
   - `versions` lists any 12-hex computer image digests covered by that entry so computer update notifications (`#<version>`) jump straight to it.
4. Run `fragment deploy --dir . <changelog-name>`.
5. Optionally publish a broadcast notification in `/admin` (or with `fragment operator notify --title "..." --changelog 2026-12-10`).
