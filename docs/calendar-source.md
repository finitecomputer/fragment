# Calendar Source contract (v1)

Any Fragment app can act as a **Calendar Source** that appears in the
Schedules rail and overlays its events on the same Day / Week / Month
grid as agent routines and app cron jobs.

Sources own their own event data, enforce their own permissions through
Fragment's standard roles (`fragment_core::permit`), and work identically
whether the source is Finite's native `calendar` template, a custom
agent-maintained app, or a future external-calendar connector.

## 1. Declaration and discovery

Declare `"calendar": { "version": 1 }` in `fragment.json` alongside the
required operations:

```json
{
  "calendar": { "version": 1 },
  "operations": {
    "calendars": { "kind": "query", "role": "viewer", ... },
    "events":    { "kind": "query", "role": "viewer", ... },
    "add":       { "kind": "mutation", "role": "editor", ... },
    "change":    { "kind": "mutation", "role": "editor", ... },
    "remove":    { "kind": "mutation", "role": "editor", ... }
  }
}
```

At deploy time `fragment_core::manifest::parse` checks that:

- `calendar` is `{ "version": 1 }`.
- `operations.calendars` and `operations.events` are declared as `query`
  or `job` operations.
- Any declared `operations.add`, `operations.change`, or
  `operations.remove` is a `mutation` or `job`.

Native SQLite calendars use `query` and `mutation` (synchronous answers).
Live external calendar connectors (such as `google-calendar`, Outlook, or
CalDAV) declare `job` operations with `"ephemeral": true` so each read and
write calls the external API live through `job.fetch` and a lent credential
(FIN-1101) without mirroring external events into SQLite, and the platform
scrubs `runs.output` after its short 60-second delivery window (readable
only by the run's initiator).

When the person opens Schedules, the shell reads `GET /api/f/{name}/manifest`
on the person's own non-chat, non-skills, non-sessions fragments. Any
fragment declaring `"calendar": { "version": 1 }` is discovered
automatically — no template name or special platform list is checked.

## 2. Standard operations

All operations are invoked through the normal operation route
`POST /api/f/{name}/ops/{op}` with `{ "id": "<idempotency-id>", "input": { ... } }`.
- For `query` / `mutation` operations, the call answers `{ "result": ..., "replayed": bool }` immediately.
- For `job` operations, the call answers `{ "result": { "run": <n>, "status": ... }, "replayed": bool }` and the caller reads `GET /api/f/{name}/runs/{id}` until `status === "succeeded"` (using `run.output`) or `status === "held"` (surfacing `run.error`).

### `calendars` (required `query`)

- **Input:** `{}`
- **Result:**
  ```json
  {
    "calendars": [
      {
        "id": "personal",
        "name": "Personal",
        "color": "#80afe9",
        "shown": true,
        "writable": true
      }
    ],
    "capabilities": {
      "create": true,
      "update": true,
      "delete": true,
      "notify": false
    }
  }
  ```
  - `id` and `name` are required strings.
  - `color` is an optional `#rrggbb` hex string (Schedules falls back to
    a deterministic non-red palette color if omitted).
  - `shown` (optional boolean, default `true`) is the source's default
    visibility before the person toggles it in the rail.
  - `writable` (optional boolean) states whether events can be written to
    that sub-calendar.
  - `capabilities` (optional object) further narrows source-wide
    `create` / `update` / `delete` support. Schedules intersects it with
    the manifest's declared `add` / `change` / `remove` mutations.

### `events` (required `query`)

- **Input:** `{ "from": <utc_ms>, "to": <utc_ms>, "calendars"?: [<id>, ...] }`
  - `from` and `to` are UTC epoch milliseconds (`from < to`).
  - Returns events overlapping `[from, to)`: `end > from && start < to`
    (or `start >= from && start < to` for zero-duration markers).
- **Result:**
  ```json
  {
    "events": [
      {
        "id": "ev_1",
        "calendar": "personal",
        "title": "Design review",
        "start": 1775480400000,
        "end": 1775484000000,
        "allDay": false,
        "location": "Studio",
        "notes": "Bring mockups",
        "attendees": ["alex@example.com"],
        "writable": true
      }
    ]
  }
  ```
  - Required fields: `id`, `calendar`, `title`, `start`, `end`.
  - Optional fields: `allDay`, `location`, `notes`, `attendees`, `writable`.
  - For `allDay: true`, use UTC midnight boundaries (`YYYY-MM-DDT00:00:00Z` to
    exclusive end date `T00:00:00Z`) so the event maps to the same calendar
    day across every viewer's timezone.

### `add` (optional `mutation` — advertises `create`)

- **Input:** `{ "calendar": "<id>", "title": "...", "start": <ms>, "end": <ms>, "allDay"?: bool, "location"?: "...", "notes"?: "...", "attendees"?: [...] }`
- **Result:** `{ "id": "<id>", "event": { ... } }`

### `change` (optional `mutation` — advertises `update`)

- **Input:** `{ "id": "<id>", "calendar"?: "<id>", "title"?: "...", "start"?: <ms>, "end"?: <ms>, "allDay"?: bool, "location"?: "...", "notes"?: "...", "attendees"?: [...] }`
- **Result:** `{ "event": { ... } }`

### `remove` (optional `mutation` — advertises `delete`)

- **Input:** `{ "id": "<id>" }`
- **Result:** `{ "removed": 1 }` (or `{ "ok": true }`)

## 3. Permissions and agents

- Keep personal calendars `visibility: "members"`, with `role: "viewer"`
  on queries and `role: "editor"` on mutations.
- An authorized agent added as a `viewer` or `editor` on the calendar
  fragment calls the exact same `calendars`, `events`, `add`, `change`,
  and `remove` operations via `fragment op` or `fragment mcp`, seeing the
  same events as Schedules.
- Read-only sources (for example an agent-maintained milestones or
  release calendar) simply omit `add`, `change`, and `remove` from
  `fragment.json`; Schedules renders their events cleanly with no edit or
  delete actions.
