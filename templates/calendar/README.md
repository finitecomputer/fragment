# calendar

Every calendar of the Google and Microsoft accounts its owner lends it
(FIN-1066), side by side: by day, week or month, each calendar in its
own colour. Add an event to any of them and invite people (their
calendars send the invitations), or ask your agent about your week from
the box at its foot.

- Lend it an account in Settings → Connections ("Lend to an app…"), or
  `fragment connection lend google <app>`. Its jobs reach each account
  through `job.fetch` with `Authorization: Bearer
  {{connection:google:<account>}}`, which the platform fills at its
  egress; `job.connections()` lists the accounts lent.
- `refresh` reads the range a page or an agent looks at, fresh; what it
  keeps of it is a day's at most, so the page and the queries answer at
  once. Google and Microsoft stay the one home of the events.
- For agents: `events {from, to}`, `free {from, to, minutes, tz}`, `add`,
  `change`, `remove` (`fragment call <app> free --input '{…}'`).
- `calendar.json` (optional) names a stand-in for a provider's API, as a
  dev stack's: `{"google": "http://127.0.0.1:8808/calendar/v3"}`.
