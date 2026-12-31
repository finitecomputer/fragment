---
name: gwscli-slides
description: "Google Slides: Read and write presentations."
license: MIT
---

# Google Slides

Load `skill_view("google-workspace-finite")` first: it owns the account,
the connection and what needs your owner's approval.

When asked for only the command, return one shell code block and stop.
Apply corrections silently. If the user has not named a Google account,
start with `gwscli`; once they name one, prefix each command with that exact
selector, for example `GOOGLE_ACCOUNT="Editorial"`, until they change it.
Keep the deck ID when only the page or account changes.

## Commands

```bash
gwscli slides read_presentation --presentationId="DECK_ID"
gwscli slides read_slide_page --presentationId="DECK_ID" --pageId="PAGE_ID"
gwscli slides read_slide_page_thumbnail --presentationId="DECK_ID" --pageId="PAGE_ID" --thumbnailProperties='{"mimeType":"PNG"}'
gwscli slides update_presentation --presentationId="DECK_ID" --requests='[{"createSlide":{"slideLayoutReference":{"predefinedLayout":"TITLE_AND_BODY"}}}]'
```

- `--fields` on a read limits the answer to what you name, for example
  `--fields='slides.objectId' --fields='slides.pageElements.objectId'`.
- **A new deck:** `gwscli drive create_file --title="Q4 review"
  --contentMimeType=application/vnd.google-apps.presentation`, or upload a
  `.pptx` with `--filePath`, which Drive turns into Slides.
- `gwscli slides update_presentation --help` lists every request and its
  fields.

## Efficient edits

Read the affected slides first and reuse their object IDs. Group related
changes in one `update_presentation`, giving `--requests` a JSON list even
for one request. One command's arguments hold about 128 KB: split a longer
edit. Then read the changed slides back and look at their thumbnails or the
browser before you deliver the presentation's link.

## One slide at a time

To replace text on one slide, put its object ID in `pageObjectIds` inside
`replaceAllText`. Omitting the list applies the edit across the deck.

```bash
gwscli slides update_presentation --presentationId="deck_90" --requests='[{"replaceAllText":{"containsText":{"text":"Draft","matchCase":true},"replaceText":"Final","pageObjectIds":["cover_2"]}}]'
```
