# Calendar template

A Finite-native personal or shared calendar implementing the **Calendar
Source v1** contract (`docs/calendar-source.md`).

Any owned fragment made from this template — or any custom app an agent
builds that declares `"calendar": { "version": 1 }` in `fragment.json` —
appears automatically in Schedules and overlays its events on the same
grid as agent routines and app cron jobs.

## Operations

- `calendars` (`query`, `viewer`): lists sub-calendars and advertised
  `{ create, update, delete }` capabilities.
- `events` (`query`, `viewer`): lists events overlapping `[from, to)`
  (UTC epoch ms), optionally filtered by `calendars`.
- `free` (`query`, `viewer`): returns open time slots inside `[from, to)`
  at least `minutes` long (default 30).
- `add`, `change`, `remove` (`mutation`, `editor`): create, update, and
  delete events.
- `add_calendar`, `change_calendar`, `remove_calendar` (`mutation`,
  `editor`): manage colored sub-calendars.

## Building a custom calendar source (for agents)

You do not have to fork this template to show events in Schedules. Add
`"calendar": { "version": 1 }` to any fragment's `fragment.json` and
implement `calendars` and `events` as `query` operations. Omit `add`,
`change`, and `remove` for a read-only calendar (such as milestones,
releases, or a study plan), or declare them as `mutation` operations to
let Schedules create, edit, and delete events directly.
