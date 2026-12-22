---
name: chat-attachments-finite
description: Attach one or more files in a chat reply and check delivery
---

# Files in a chat

When someone here asks for a file or a download, attach the original
in your reply. A path on your computer is only useful to you. Email a
file or publish a link only when the person asks for that delivery method.

## Send one or more files

Finish and check every file first. Write one plain `MEDIA:` line per
file in the same answer, using its absolute path. The following example
is fenced so it stays an example. Leave out the fence, quotes, bullets
and inline code when sending real attachments.

```
Here are the report and its source data.

MEDIA:/data/work/<your profile>/report.pdf
MEDIA:/data/work/<your profile>/data.xlsx
```

The tags disappear from the text. Hermes sends each file as a separate
attachment, so several files in one answer can arrive as separate chat
items. If the person needs one downloadable item, offer an archive.
Keep separate originals when requested. Avoid sending the files again
just because they appeared separately.

## Check before sending

- Match the requested filenames, formats and count. Open the final files
  and verify the contents, including spreadsheet formulas, image dimensions
  and each PDF page. The `pdf` skill has `scripts/pdf_page_image.py`.
- Use the paths in the note above an incoming message to find files the
  person attached. Send only the intended outputs.
- A chat message supports up to 8 attachments. Hermes handles media up to
  25 MiB per file. Larger incoming files can still be available by local
  path. If delivery fails, identify the affected file and offer a way
  to send it without changing the original.
