---
name: gwscli-docs
description: "Read Google Docs across tabs and edit selected text."
license: MIT
---

# Google Docs

Load `skill_view("google-workspace-finite")` first: it owns the account,
the connection and what needs your owner's approval.

When asked for only the command, return one shell code block and stop.
Apply corrections silently. If the user has not named a Google account,
start with `gwscli`; once they name one, prefix each command with that exact
selector, for example `GOOGLE_ACCOUNT="Editorial"`, until they change it.

**Live work.** Follow the Workspace connection check
(`fragment connection accounts google`) and set `GOOGLE_ACCOUNT` on every
Google call, reads and retries included.

## Read every tab before editing

```bash
gwscli docs read_doc --documentId="DOC_ID"
```

The answer is Google's `documents.get` in JSON. A document can hold several
tabs: walk `tabs` in order, going into each tab's `childTabs`, read
`documentTab.body.content`, and keep each tab's title, path and `tabId`. If
the answer has no `tabs`, it shows one tab only: say so rather than call the
document read whole. When output is clipped, save it to a file and parse it
before deciding something is missing. Ask if the target is still ambiguous.

`gwscli drive read_file_content --fileId="DOC_ID"` gives the same document as
plain Markdown in `fileContent`: easier to summarize, with no positions to
edit by.

## Change only the requested text

Read again for each follow-up so you work from the latest revision. When
every exact match in one tab should change, use its ID and the revision
from that read. Give `--requests` a JSON list, even for one request.

```bash
gwscli docs update_doc --documentId="DOC_ID" \
  --writeControl='{"requiredRevisionId":"REVISION_ID"}' \
  --requests='[{"replaceAllText":{"containsText":{"text":"old","matchCase":true},"replaceText":"new","tabsCriteria":{"tabIds":["TAB_ID"]}}}]'
```

Omitting `tabsCriteria` replaces matches across **all tabs**. Never make a
broad edit and undo the extra changes. For selected occurrences within a
tab, use precise ranges with `tabId` on each range and location. Work
backwards by UTF-16 index inside each tab and preserve surrounding styles.

If the revision changed, reread and check whether the edit still applies.
After writing, compare the reported replacement count with what you
expected and read all tabs again. Report only what you verified.

## Other operations

- **Append:** `--requests='[{"insertText":{"text":"\nA new line","endOfSegmentLocation":{"tabId":"TAB_ID"}}}]'`.
- **A new document from text:** `gwscli drive create_file --title="Notes"
  --contentMimeType=text/plain --textContent="First line"`. Drive turns it
  into a Google Doc; `text/markdown` keeps headings and lists.
- **Large edits:** one command's arguments hold about 128 KB. Split a longer
  edit into several calls, reading the new revision between them.
- `gwscli docs update_doc --help` lists every request and its fields.

Google's [tabs guide](https://developers.google.com/workspace/docs/api/how-tos/tabs)
and [request reference](https://developers.google.com/workspace/docs/api/reference/rest/v1/documents/request)
say more.
