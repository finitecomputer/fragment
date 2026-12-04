# Changelog fragment

Public release notes fragment for Finite. Point your deployment's
`changelog_fragment` config (`deploy/example.jsonc`) at this fragment's name
(or full `https://` URL) after publishing it with `visibility: public`.

## Publishing a new release entry

1. Add a markdown file under `site/entries/<id>.md` (for example `site/entries/2026-12-10.md`).
2. Prepend an entry to `site/entries/index.json`:
   ```json
   {
     "id": "2026-12-10",
     "date": "December 10, 2026",
     "title": "Short release headline",
     "summary": "One-line summary shown in the card header.",
     "tags": ["Platform", "Computer"],
     "versions": ["0123456789ab"],
     "file": "2026-12-10.md"
   }
   ```
   Optional `versions` lists any 12-hex computer image digests covered by that
   entry so computer update notifications (`#<version>`) jump straight to it.
3. Run `fragment deploy`.
4. Optionally publish a broadcast notification in `/admin` (or with
   `fragment operator notify --title "..." --changelog 2026-12-10`).
