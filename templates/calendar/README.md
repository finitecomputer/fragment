# calendar

A person's calendar, and their agents' (FIN-1066): its events live here,
by day, week or month, each calendar in its own colour. The shell shows
it as Schedules' first tab (the person's own app labelled `calendar`,
which Schedules' Set up makes).

- People and agents change it through the same operations: `events
  {from, to}`, `free {from, to, minutes, tz}`, `add`, `change`, `remove`,
  and `add_calendar` / `change_calendar` / `remove_calendar`
  (`fragment call <app> free --input '{…}'`).
- A calendar may be mirrored to a Google account its owner lends the app
  (Settings → Connections, or `fragment connection lend google <app>`):
  each change goes out to that account's primary calendar with
  `sendUpdates=all`, so Google sends the invitations. Nothing is read
  back. The `outbox` channel's trigger (`mirror`) sends it by `job.fetch`
  with `Authorization: Bearer {{connection:google:<account>}}`, filled at
  the platform's egress; `job.connections()` lists the accounts lent.
- The box at its foot ("Ask about your week") puts the words in the
  person's chat with their agent, for them to send (`ask-agent`).
- `calendar.json` (optional) names a stand-in for Google's API, as a dev
  stack's: `{"google": "http://127.0.0.1:8808/calendar/v3"}`.
