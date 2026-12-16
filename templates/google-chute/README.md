# Google Chute (`google-chute`)

Private (`only_you`) Brain ingest chute for **one curated Gmail label** and/or
**one curated Google Drive folder** (`FIN-1120`, `docs/brain-ingest.md`).

Captures normalized markdown into `<wiki>/raw/gmail/` and `<wiki>/raw/gdrive/`
via FIN-1121 `job.invoke(brain, "ingest")` without storing raw Google message
bodies or document contents in the chute's SQLite database.

## Security & CASA posture

- **Private (`only_you`) only:** Created with `visibility: "members"`. The
  Vault-lent Google connection (`FIN-1101`) is refused if the chute is opened by
  link or made public, and the Brain `ingest` grant (`FIN-1121`) stops
  immediately if the chute is shared or edited by another person.
- **Strictly read-only `GET`:** Every outbound Google API call uses HTTP `GET`
  against `gmail.googleapis.com` (`/gmail/v1/...`) and `www.googleapis.com`
  (`/drive/v3/...`) with `Authorization: Bearer {{GOOGLE_TOKEN}}`. Never sends,
  modifies, trashes, or writes back to Google. Connect Google with **Read only**
  access (`gmail.readonly`, `drive.readonly`).
- **Curated narrow funnel:** Requires selecting a specific Gmail label and/or a
  specific Google Drive folder ID. Unfiltered mailbox sync and Drive root sync
  (both the `"root"` alias and the account's canonical root folder ID) are
  explicitly refused.
- **Summary-only job outputs & no raw content cached in chute SQLite:** Both
  `discover` and `sync` return only counts and status metadata (never email
  bodies or Drive document contents). Chute application SQLite stores only
  configuration, revisioned cursors (`historyId`, Drive `changes` page token,
  opaque in-progress page IDs), picker label/folder metadata, and sync counts.
- **Prompt-injection boundary:** Every captured email and Drive file carries
  explicit `untrusted_source: true` metadata and guaranteed opening/closing
  `BEGIN/END UNTRUSTED EXTERNAL CONTENT` boundary markers for downstream
  Gardener agents (`docs/security/prompt-injection.md`).
- **Destination visibility & deletion posture (`FIN-646`):** Captured snapshots
  land in `<wiki>/raw/gmail/` and `<wiki>/raw/gdrive/` on the target Brain and
  **inherit the target Brain's visibility and member access** — use a private
  (`only_you`) Brain for confidential Gmail/Drive sources. Disconnecting Google
  revokes the OAuth grant and lent connection immediately; deleting captured
  files follows the Brain's deletion flow (`docs/security/google-oauth.md`).
  Note: Google Sheets CSV export captures the first worksheet.

## Setup

```sh
# 1. Create the private chute
fragment create google-chute --template google-chute --title "Google Chute"

# 2. Lend your connected Google account (Read-only recommended) through Vault as GOOGLE_TOKEN
#    (multi-account deployments require --account <account-id>; omit it on single-account deployments)
fragment vault set google-chute --connection google --account <account-id> --app <chute-name>=GOOGLE_TOKEN

# 3. Grant the chute permission to call `ingest` on your Brain
fragment grant add <chute-name> <brain-name> ingest
```

Then open the chute's web page, click **Load labels & folders**, pick one
Gmail label and/or one Google Drive folder, enter the target Brain and wiki,
save, and click **Sync now**.
