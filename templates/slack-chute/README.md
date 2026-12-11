# Slack Channels Chute

A private (**Only you**) Brain Ingest v1 chute (`docs/brain-ingest.md`) that
polls a curated list of read-only Slack channels through your lent
`slack-user` connection (FIN-1101) and delivers normalized captures into a
target Brain's `<wiki>/raw/slack/`.

- **Curated narrow funnel:** Only channels you explicitly pick (e.g.,
  `#<customer>-finite` support channels) are ever read.
- **Strictly read-only:** Uses the `slack-user` OAuth connection
  (`deploy/providers/slack-user.jsonc`), which cannot post or edit in Slack.
- **Minimal retention in the chute:** Both `sync` and `list_channels` run as
  `ephemeral: true` jobs (scrubbing `runs.output` after the short delivery
  window), and this chute's own SQLite tables store only channel IDs, cursors,
  tracked thread IDs, user display names, and sync status — never raw message
  bodies. (The platform's Workflow supervisor temporarily holds step results
  for replay only while a run is executing and deletes them when the run
  finishes.)
- **Strict cursor discipline:** Per-channel cursors advance only after
  `job.invoke(brain, "ingest", { items }, { wait: true })` returns
  `rejected === 0` with confirmed non-null commits, and only once a paginated
  sweep finishes.

## Setup

1. Create the chute as a private (**Only you**) app:

   ```sh
   fragment create slack-chute --template slack-chute --visibility members
   ```

2. Connect **Slack** in **Settings → Connections** and lend it to this app as
   `SLACK_USER_TOKEN`:

   ```sh
   fragment connection lend slack-user slack-chute--<suffix> SLACK_USER_TOKEN
   ```

3. Grant the chute permission to call `ingest` on your target Brain:

   ```sh
   fragment grant add slack-chute--<suffix> <brain--suffix> ingest
   ```

4. Open the chute's page (or use `fragment call`):
   - Configure the target `brain` and `wiki`.
   - Click **Load Slack channels** (or run `watch_channel`) to pick specific
     channels.
   - Click **Sync now** (or wait for the `*/15 * * * *` cron tick).

## Revoking access

- **Stop reading Slack:** `fragment connection unlend slack-user <chute> SLACK_USER_TOKEN`
  or click **Revoke** in **Settings → Connections → Slack**.
- **Stop writing to the Brain:** `fragment grant rm <chute> <brain> ingest`.
