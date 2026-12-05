# Changelog fragment

Public, visual release notes fragment for Finite. Publish this fragment publicly with `fragment visibility <name> public`, then point your deployment's `changelog_fragment` config (`deploy/example.jsonc`) at the fragment's name (or full `https://` URL).

## Publishing a new release entry

1. Drop screenshots or short clips (`.png`, `.webp`, `.jpg`, `.gif`, `.svg`, `.mp4`, `.webm`) into `site/media/`. Because the changelog opens anonymously for every reader, keep all public release media in `site/media/` (same-origin files only; external URLs are blocked so viewing a release makes zero remote loads).
2. Add a markdown file under `site/entries/<id>.md` (for example `site/entries/2026-12-10.md`).
   - Inline screenshots work directly in markdown:
     ```markdown
     ![Linear connection settings](../media/2026-12-10-linear.png "Optional visible caption")
     ```
     or Obsidian-style embeds `![[2026-12-10-linear.png]]` (resolved from `site/media/`).
   - Standalone markdown images automatically upgrade to framed, click-to-zoom figures (with a visible caption only when a title is given).
3. Prepend an entry to `site/entries/index.json`:
   ```json
   {
     "id": "2026-12-10",
     "date": "December 10, 2026",
     "title": "Short release headline",
     "summary": "One-sentence lede shown beneath the headline.",
     "tags": ["Platform", "Computer"],
     "versions": ["0123456789ab"],
     "hero": {
       "src": "media/2026-12-10-hero-dark.png",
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
         "type": "video",
         "poster": "media/2026-12-10-demo-poster.png",
         "alt": "Short walkthrough clip",
         "caption": "MP4 and WebM clips render as inline HTML5 video."
       }
     ],
     "file": "2026-12-10.md"
   }
   ```
   - `hero` and `media` are both optional; each item accepts either a plain path string or an object (`src`, optional `lightSrc`/`darkSrc` for theme-aware screenshots, optional `type: "video"` for clips without a video extension, `alt`, `caption`, `poster`).
   - `versions` lists any 12-hex computer image digests covered by that entry so computer update notifications (`#<version>`) jump straight to it.
4. Run `fragment deploy --dir . <changelog-name>` and ensure public visibility (`fragment visibility <changelog-name> public`).
5. Optionally publish a broadcast notification in `/admin#notifications` (or with `fragment operator notify --title "..." --changelog 2026-12-10`).
