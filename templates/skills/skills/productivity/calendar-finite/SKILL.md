---
name: calendar-finite
description: Read, create, update, delete, check availability across, and copy/move events between all of the person's calendars on Finite — native Finite Calendar (`calendar`), connected Google/Outlook/iCloud/CalDAV Calendar Sources, custom read-only calendar apps, and direct Google (`google-workspace-finite`) or Microsoft 365 (`microsoft-finite`) connections. Use whenever the person asks about their schedule, availability, meetings, events, or calendar setup.
version: 1.0.0
author: Finite
license: MIT
metadata:
  hermes:
    tags: [Calendar, Schedules, Events, Availability, Google Calendar, Outlook, CalDAV, iCloud, Routines]
---

# Calendars on Finite

Your owner can have any combination of calendars:

1. **Finite Calendar Source v1 apps** (`fragment.json` declares `"calendar": { "version": 1 }`), which show up on `/schedules`:
   - **Native Finite Calendar** (`calendar` template — SQLite, synchronous `query`/`mutation` ops, supports sub-calendars and `free` slot queries).
   - **Live external connectors** (`google-calendar`, `outlook-calendar`, `caldav-calendar` for iCloud/Fastmail/Nextcloud — live ephemeral `job` ops, no mirrored SQLite copy).
   - **Custom Calendar Sources** (for example a read-only `Ship Dates` or team milestones app built by an agent).
2. **Direct connected accounts** (even when no connector fragment exists yet):
   - **Google** (`GOOGLE_OAUTH_ACCESS_TOKEN` set) → `skill_view("google-workspace-finite")` (`gws calendar`).
   - **Microsoft 365 / Outlook** (`MICROSOFT_OAUTH_ACCESS_TOKEN` set) → `skill_view("microsoft-finite")` (`fragment connection call microsoft`).
3. **Agent routines and app crons** (`fragment schedule list`) — recurring automated tasks that also appear on `/schedules`.

Never assume the person uses Google, and never assume they only use Finite's native calendar. Discover what they actually have first.

## 1. Discover the person's setup first

```bash
# 1) List non-archived app fragments and find Calendar Source v1 apps
#    (note: `fragment ... --json` wraps payloads in `{"ok": true, "data": ...}`)
fragment list --json | python3 -c '
import json, subprocess, sys
raw = json.load(sys.stdin)
data = raw.get("data", raw)
for f in data.get("fragments", []):
    if f.get("kind") != "app" or f.get("archived"):
        continue
    name = f["name"]
    r = subprocess.run(["fragment", "read", name, "fragment.json"], capture_output=True, text=True)
    if r.returncode != 0:
        continue
    try:
        m = json.loads(r.stdout)
    except Exception:
        continue
    if (m.get("calendar") or {}).get("version") == 1:
        ops = {k: v.get("kind") for k, v in (m.get("operations") or {}).items()}
        print(json.dumps({"name": name, "title": f.get("title") or (m.get("meta") or {}).get("title"), "role": f.get("role"), "ops": ops}))
'

# 2) Check direct provider connections (do not print token values)
test -n "${GOOGLE_OAUTH_ACCESS_TOKEN:-}" && echo "direct: google"
test -n "${MICROSOFT_OAUTH_ACCESS_TOKEN:-}" && echo "direct: microsoft"
```

### Routing rules (avoid contradictions and double-counting)

- **Google-only (no Calendar Source fragments, `direct: google` present):** Load `skill_view("google-workspace-finite")` and use `gws calendar`. Do not push the person to create a Finite calendar unless they ask.
- **Microsoft-only (no Calendar Source fragments, `direct: microsoft` present):** Load `skill_view("microsoft-finite")` and use Microsoft Graph (`/me/calendarView`, `/me/events`).
- **Native Finite Calendar, CalDAV / iCloud, custom read-only sources, or multiple sources:** Use Calendar Source v1 (`fragment call`, below). For CalDAV/iCloud, the `caldav-calendar` fragment is the only live interface.
- **Both a `google-calendar` (or `outlook-calendar`) fragment AND a direct connection exist for the same account:**
  - **Do not merge both** for reads or availability — that double-counts every event on that account. Prefer the Calendar Source v1 fragment for unified cross-calendar reads, or use `gws` / Graph directly while skipping the duplicate connector fragment.
  - **Drop down to `google-workspace-finite` (`gws calendar`) or `microsoft-finite` (Graph)** whenever the person needs provider-native features outside Calendar Source v1: **recurring rules (`RRULE`), Google Meet / Teams links, RSVP accept/decline, reminders/colors, coworker free/busy, creating secondary Google/Outlook calendars, or reading their account timezone**. Because `google-calendar` and `outlook-calendar` read live without mirroring, changes made via `gws` or Graph appear immediately in `/schedules` too.
- **No calendars at all yet:** Offer to create a private native Finite Calendar right away (`fragment create my-calendar --template calendar --visibility members --title "My Calendar"`) or let them connect Google / Microsoft / CalDAV in Settings → Connections.

## 2. Calling Calendar Source v1 fragments

Every Calendar Source v1 fragment speaks the same operations (`calendars`, `events`, and optionally `add`, `change`, `remove`; native `calendar` also has `free`, `add_calendar`, `change_calendar`, `remove_calendar`).

**Check the operation's `kind` from `fragment.json`:**

- **`query` / `mutation` (native `calendar`, custom SQLite apps):** `fragment call` returns the JSON result immediately.
- **`job` with `ephemeral: true` (`google-calendar`, `outlook-calendar`, `caldav-calendar`):** `fragment call` returns `{"run": <id>, "status": "running"}`. Poll `fragment runs <name> <id> --json` until `status` is `"succeeded"` (read `.output`) or `"held"` (read `.error`). Ephemeral outputs are scrubbed **60 seconds** after completion — read `.output` right away.

```bash
# Helper for calling either sync (query/mutation) or live job calendar ops
# (`fragment ... --json` returns `{"ok": true, "data": ...}`)
cal_op() {
  local frag="$1" op="$2" input="$3"
  local res run_id status
  res=$(fragment call "$frag" "$op" --input "$input" --json) || return 1
  run_id=$(printf '%s' "$res" | python3 -c 'import json,sys; d=json.load(sys.stdin); d=d.get("data",d); print((d.get("result") or {}).get("run", ""))')
  if [ -z "$run_id" ]; then
    printf '%s\n' "$res" | python3 -c 'import json,sys; d=json.load(sys.stdin); d=d.get("data",d); print(json.dumps(d["result"], indent=2))'
    return 0
  fi
  for _ in $(seq 1 30); do
    local out
    out=$(fragment runs "$frag" "$run_id" --json) || return 1
    status=$(printf '%s' "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); d=d.get("data",d); print(d.get("status",""))')
    if [ "$status" = "succeeded" ]; then
      printf '%s\n' "$out" | python3 -c 'import json,sys; d=json.load(sys.stdin); d=d.get("data",d); print(json.dumps(d.get("output"), indent=2))'
      return 0
    elif [ "$status" = "held" ] || [ "$status" = "failed" ]; then
      printf '%s\n' "$out" >&2
      return 1
    fi
    sleep 1
  done
  echo "timed out waiting for run $run_id on $frag" >&2
  return 1
}

# List sub-calendars and capabilities
cal_op my-calendar calendars '{}'

# Read events in [from, to) (UTC epoch ms, max 400 days)
cal_op my-calendar events '{"from":1796623200000,"to":1797228000000}'

# Create an event (native or connector)
cal_op my-calendar add '{"calendar":"personal","title":"Haircut","start":1796929200000,"end":1796932800000,"location":"Downtown Barber"}'

# Update an event (pass exact `id` returned by `events` — connectors use composite ids like `primary::abc123`)
cal_op my-calendar change '{"id":"ev_1","start":1796932800000,"end":1796936400000}'

# Remove an event
cal_op my-calendar remove '{"id":"ev_1"}'
```

### Important connector quirks

- **Read-only calendars:** Always check `writable` on the sub-calendar AND `capabilities` / declared ops in `fragment.json`. Never try to write to a read-only calendar (such as `Ship Dates`, Google Holidays, or iCloud Holidays) — explain that it is read-only and offer a writable calendar instead.
- **Composite IDs:** `google-calendar`, `outlook-calendar`, and `caldav-calendar` return composite IDs (`<calendarId>::<eventId>` or `<calendarId>::<resource>`). Always pass that exact string back to `change` or `remove`.
- **Google invite notifications:** On `google-calendar`, `add` with `attendees` sends invites unless `notify: false` or `sendUpdates: "none"`; `change` and `remove` default to silent unless `notify: true` or `sendUpdates` is set.
- **CalDAV recurring events:** `caldav-calendar` `change` and `remove` only modify single non-recurring VEVENTs (recurring/multi-VEVENT resources are refused). Explain cleanly rather than retrying.

## 3. Timezone and all-day rules (never guess UTC)

Never silently book a timed event in UTC when the person speaks in local wall-clock time.

Resolve their IANA timezone in this exact order:

1. **Stated in the conversation** — including the Schedules Ask box header (`About my schedules (..., America/New_York):`).
2. **Saved user memory / profile** if already known.
3. **Connected account setting** (check automatically before asking the user):
   - Google: `gws calendar settings get --params '{"setting":"timezone"}'`
   - Microsoft 365: `fragment connection call microsoft GET https://graph.microsoft.com/v1.0/me/mailboxSettings/timeZone`
4. **Ask once** before booking if none of the above is available. Never assume UTC.

Always convert local dates/times to UTC epoch ms using IANA `zoneinfo` (never hand-subtract fixed offsets that break DST):

```bash
python3 -c '
from datetime import datetime
from zoneinfo import ZoneInfo
tz = ZoneInfo("America/New_York")
s = int(datetime(2026, 12, 10, 14, 0, tzinfo=tz).timestamp() * 1000)
e = int(datetime(2026, 12, 10, 15, 0, tzinfo=tz).timestamp() * 1000)
print(s, e)
'
```

- **All-day events (`allDay: true`):** Calendar Source v1 requires **exact UTC midnight** boundaries (`YYYY-MM-DDT00:00:00Z` to exclusive end date `T00:00:00Z`), NOT local midnight converted to UTC. For a single all-day event on `2026-12-10`, pass `2026-12-10T00:00:00Z` to `2026-12-11T00:00:00Z`.
- **Always confirm back clearly:** After creating or changing an event, state the exact title, date, start–end time **with timezone**, and which calendar it landed on.

## 4. Judgment before writing (act cleanly, ask when it matters)

- **Just do it** when the person explicitly asks to add or update a personal event AND everything is clear:
  - One unambiguous target calendar (named by the user, or only one writable calendar exists).
  - Resolved timezone.
  - Checked for conflicts across **all** active calendars and found none.
  - No external attendees being emailed an invitation.
- **Ask first — in one short, grouped question — when any of these apply:**
  1. **Which calendar?** Multiple writable calendars exist (e.g., Personal Finite Calendar and Work Google Calendar) and the person did not say which one.
  2. **Conflict found:** Checking across all active calendars turns up an overlapping event at that time. Name the conflict and suggest 1–2 nearby open slots, or ask if they want to double-book.
  3. **Timezone unknown:** Could not resolve from the prompt, memory, or connected Google/Microsoft settings.
  4. **Other people / invitations:** If the person mentions someone else (*"Lunch with Maya"*), ask whether to email an invite (and confirm her address) or save it as a personal reminder. **Always pause and ask for explicit confirmation before creating any event with external `attendees` (even if the user wrote "and invite alex@example.com" in their initial request)** — emailing invitations to outside people cannot be undone.
  5. **Deleting an event:** Confirm the exact event title, time, and calendar unless they unambiguously named the single event to delete.

## 5. Cross-calendar availability, copy, and move

- **"Am I free...?" / scheduling across calendars:** Query **every** active Calendar Source (Native, Google, Outlook, CalDAV, custom read-only sources) plus direct `gws` / Graph if not already covered by a connector fragment. A free slot on Google is **not** free if there is an event on Native Finite Calendar or iCloud!
- **Copy between calendars** (e.g., Google ↔ Native Finite Calendar, or iCloud → Google):
  1. Read the source event to get exact `start`, `end`, `allDay`, `title`, `location`, and `notes`.
  2. Convert accurately between epoch ms (Calendar Source v1) and ISO 8601 / `date` (for `gws` or Graph), keeping all-day UTC-midnight rules intact.
  3. Write to the destination calendar and confirm the result.
- **Move between calendars:**
  1. Create the event on the destination calendar **first** and verify it succeeded.
  2. Only after the destination write succeeds, remove the original event from the source calendar (confirming first if the source event has external attendees who would receive a cancellation).

## 6. Calendar events vs. agent routines

Both appear on `/schedules`, but they do different jobs:

- **Calendar event:** Meetings, appointments, travel, focus blocks, deadlines.
- **Agent routine (`fragment schedule`):** Recurring work you should perform automatically (*"every Friday at 4pm send a team recap"*, *"every morning summarize my inbox"*). Manage these with `fragment schedule list`, `fragment schedule add --cron "..." --routine "..."`, `fragment schedule pause`, `fragment schedule resume`, and `fragment schedule rm`. Remember `fragment schedule` crons are evaluated in **UTC**, so convert from the person's local timezone carefully!
