# Google Calendar connector

A live **Calendar Source v1** (`docs/calendar-source.md`) app for Google
Calendar.

Google Calendar stays the sole source of record: every `calendars`,
`events`, `add`, `change`, and `remove` call runs live through
`job.fetch` using an explicit connected-account lend (`GOOGLE_TOKEN`,
FIN-1101). Zero external event data is mirrored, cached, or indexed in
SQLite.

## Setup

In Schedules, open **Sources → Add calendar → Google**. Review the permissions
for the account and choose **Allow**. This creates a private connector.
The app can use the permissions of that connection, which may extend beyond
calendars. Revoke access in **Settings → Secrets**.

### Manual setup

1. Create the connector as a private (**Only you**) app:

   ```sh
   fragment create my-google-cal --template google-calendar --visibility members
   ```

2. Lend one of your connected Google accounts (connected in
   **Settings → Connections → Google**) to the app through your Vault as
   `GOOGLE_TOKEN`:

   ```sh
   fragment vault set google-calendar --connection google --account <account-id> --app my-google-cal--<suffix>=GOOGLE_TOKEN
   ```

   Or lend it from **Settings → Secrets → Lend connected account**.

3. Open **Schedules** in the shell. Your Google calendars and events
   appear automatically alongside routines, app jobs, and other calendar
   sources.

## Permissions and invitations

- **Read-only Google connection:** listing calendars and events works;
  creating, updating, or deleting events returns a clear prompt to
  reconnect Google with **Read and write**.
- **Read-and-write Google connection:** you and your authorized agent
  can create, update, move, and delete events on writable calendars,
  including inviting `attendees` from the lent Google account.
- **Revoking access:** run
  `fragment vault rm <vault-entry-name>`
  or remove the entry in **Settings → Secrets**.
