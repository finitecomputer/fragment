# CalDAV Calendar connector

A live **Calendar Source v1** (`docs/calendar-source.md`) app for CalDAV
(RFC 4791) servers — Apple iCloud, Fastmail, Nextcloud, Radicale, Baïkal,
and any standards-compliant CalDAV host.

Your CalDAV server stays the sole source of record: every `calendars`,
`events`, `add`, `change`, and `remove` call runs live through
`job.fetch` (`PROPFIND`, `REPORT`, `GET`, `PUT`, `DELETE`). Zero external
event data is mirrored, cached, or indexed in SQLite.

## Setup

1. Create the connector as a private (**Only you**) app:

   ```sh
   fragment create my-caldav --template caldav-calendar --visibility members
   ```

2. Save your CalDAV calendar-home URL (and auth scheme: `basic` default,
   or `bearer`) in the app's setup page or via the CLI:

   ```sh
   fragment call my-caldav--<suffix> configure \
     '{"calendarHomeUrl":"https://caldav.fastmail.com/dav/calendars/user/you@fastmail.com/","authScheme":"basic"}'
   ```

3. Store your credentials in your Vault and lend them to this app for
   your CalDAV host:

   - **Basic auth** (iCloud, Fastmail, Nextcloud, Radicale, Baïkal):
     base64-encode `username:app-password` (no spaces) and lend it as
     `CALDAV_BASIC`:

     ```sh
     printf '%s' 'you@fastmail.com:your-app-password' | base64 \
       | fragment vault set caldav-basic \
           --to caldav.fastmail.com \
           --app my-caldav--<suffix>=CALDAV_BASIC
     ```

   - **Bearer auth** (OAuth / bearer CalDAV servers): set `authScheme` to
     `"bearer"` and lend `CALDAV_TOKEN` from your Vault or a connected
     account.

4. Open **Schedules** in the shell. Your CalDAV calendars and events
   appear automatically alongside routines, app jobs, and other calendar
   sources.

## Permissions and revoking access

- **Read-only calendars:** calendars whose `current-user-privilege-set`
  omits write permission are shown as read-only (`writable: false`), and
  any server `403` surfaces a clear refusal.
- **Revoking access:** delete or unlend the Vault secret (or connected
  account lend) and access stops immediately.
