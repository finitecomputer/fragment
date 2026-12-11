# Outlook Calendar connector

A live **Calendar Source v1** (`docs/calendar-source.md`) app for Outlook
and Microsoft 365 calendars via Microsoft Graph v1.0.

Outlook stays the sole source of record: every `calendars`, `events`,
`add`, `change`, and `remove` call runs live through `job.fetch` using an
explicit connected-account lend (`MICROSOFT_TOKEN`, FIN-1101). Zero
external event data is mirrored, cached, or indexed in SQLite.

## Setup

In Schedules, open **Sources → Add calendar → Outlook**. Review the permissions
for the account and choose **Allow**. This creates a private connector.
The app can use the permissions of that connection, which may extend beyond
calendars. Revoke access in **Settings → Connections**.

### Manual setup

1. Create the connector as a private (**Only you**) app:

   ```sh
   fragment create my-outlook-cal --template outlook-calendar --visibility members
   ```

2. Lend one of your connected Microsoft 365 accounts (connected in
   **Settings → Connections → Microsoft 365**) as `MICROSOFT_TOKEN`:

   ```sh
   fragment connection lend microsoft my-outlook-cal--<suffix> MICROSOFT_TOKEN
   ```

   Or lend it from **Settings → Connections → Microsoft 365 → Apps**.

3. Open **Schedules** in the shell. Your Outlook calendars and events
   appear automatically alongside routines, app jobs, and other calendar
   sources.

## Permissions and invitations

- **Read-only Microsoft 365 connection (or tenant read-only policy):**
  listing calendars and events works; write calls return a clear prompt
  about reconnecting with **Read and write** or tenant permissions.
- **Read-and-write Microsoft 365 connection:** you and your authorized
  agent can create, update, and delete events on calendars where
  `canEdit` is true, with meeting invitations sent from the lent account
  when `attendees` are included.
- **Revoking access:** run
  `fragment connection unlend microsoft my-outlook-cal--<suffix> MICROSOFT_TOKEN`
  or click **Revoke** in **Settings → Connections → Microsoft 365**.
