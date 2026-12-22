---
name: gws-docs
description: "Read Google Docs across tabs and edit selected text."
license: Apache-2.0
metadata:
  version: 0.22.5
  openclaw:
    category: "productivity"
    requires:
      bins:
        - gws
    cliHelp: "gws docs --help"
---

# Google Docs

Load `skill_view("google-workspace-finite")` first.

When asked for only the command, return one shell code block and stop.
Apply corrections silently. Leave out account notes, previous values
and explanations.

**Drafts and dry runs.** Show only the requested command without looking
up accounts or sending requests. If the user has not named a Google
account, start with `gws` as below. Omit the account prefix entirely,
including placeholders. A document ID goes only in `--params`. Once the
user names an account, prefix each command with that exact selector,
for example `GOOGLE_ACCOUNT="Editorial"`, until they change it.

**Live work.** Follow the Workspace connection check
(`fragment connection accounts google`). Prefix every Google call,
including reads and retries, with `GOOGLE_ACCOUNT` set to the selected
email or ID. If the account is unavailable, stop and tell the user.

For live calls, remove `--dry-run` from the drafts below after selecting
the account.

## Read every tab before editing

Inspect `gws schema docs.documents.get`. Use this for the **first read**
and every readback, even for a document that looks like one page.

```bash
gws docs documents get --params '{"documentId":"DOC_ID","includeTabsContent":true}' --dry-run
```

Without `includeTabsContent`, the body can show only the first tab. With it,
walk `tabs` in order, recursing into each tab's `childTabs`. Read
`documentTab.body.content` and keep each tab's title, path and `tabId`.
If output is clipped, parse the full response locally before deciding
something is missing. Resolve the requested tab by path or ID and count
the intended matches. Ask if the target is still ambiguous.

## Change only the requested text

Read again for each follow-up so you work from the latest revision.
Inspect `gws schema docs.documents.batchUpdate`. When every exact match
in one tab should change, use its ID and the revision from that read.

```bash
gws docs documents batchUpdate \
  --params '{"documentId":"DOC_ID"}' \
  --json '{"writeControl":{"requiredRevisionId":"REVISION_ID"},"requests":[{"replaceAllText":{"containsText":{"text":"old","matchCase":true},"replaceText":"new","tabsCriteria":{"tabIds":["TAB_ID"]}}}]}' --dry-run
```

Omitting `tabsCriteria` replaces matches across **all tabs**. Never make
a broad edit and undo the extra changes. For selected occurrences within
a tab, use precise ranges with `tabId` on each range and location. Work
backwards by UTF-16 index inside each tab and preserve surrounding styles.

If the revision changed, reread and check whether the edit still applies.
After writing, compare the reported replacement count with your expected
count and read all tabs again. Verify the requested text and confirm unrelated text, formatting
and collaborators' changes survived. Report only what you verified.

## Other operations

Use `gws docs --help` to browse and `gws schema docs.documents.create`
before creating a blank document from a title. Add content separately.
For appending, inspect `gws docs +write --help` and check its destination
before using it. Use a tab-specific insertion when the destination matters.

See Google's [tabs guide](https://developers.google.com/workspace/docs/api/how-tos/tabs),
[replacement fields](https://developers.google.com/workspace/docs/api/reference/rest/v1/documents/request#ReplaceAllTextRequest)
and [revision controls](https://developers.google.com/workspace/docs/api/reference/rest/v1/documents/batchUpdate#WriteControl).

## Source

Adapted from Google Workspace CLI's [gws-docs v0.22.5](https://github.com/googleworkspace/cli/blob/705fb0ecac6f4249679958f6325b809b63fdde17/skills/gws-docs/SKILL.md), matching the image's pinned CLI. Apache-2.0; see [LICENSE](LICENSE).
Fragment adds connected account selection, scoped edits, verification and
license information. The append helper points to the CLI's own help.
