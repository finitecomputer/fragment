# todo

A shared todo list on fragment's operation model: the reference app for
the author-facing API.

- `fragment.json` declares operations with input schemas (`add`,
  `toggle`, `remove` are mutations; `list` is a query) and two channels,
  `activity` and `asks`. Their role is `public`: anyone who can open the fragment
  can change the list, so its visibility decides who that is (the share
  link by default). For a list only members may change, set the
  mutations' role to `editor` and the visibility to `members`; browsers
  act as members once people sign in (phase 4).
- `app.mjs` is the `App` class: one method per operation over its own
  SQLite. Each mutation publishes a line to `activity`.
- `site/index.html` uses the browser library (`./__fragment.js`): `live`
  re-runs `list` whenever anything changes, `subscribe` follows
  `activity`, and `presence` shows who else has the page open.
- Who did what: each activity line carries `by: call.principal`, and the
  page shows that person by email from `__people` (a member's, to a
  member). The app keeps no names of its own.

- Ask…: shown when the list has another person in it. A member asks
  another to do a todo (`ask`), which publishes a
  `waiting` record on `asks` (docs/api.md, "Waiting on you"). It shows in
  that person's Finite as a wait with **Done**: their answer, a `done`
  record naming it, runs `done` through the channel's trigger, which marks
  the todo done. **Dismiss** runs `dismissed`, and `take_back` (or a new
  ask) withdraws the asker's ask. One ask at a time per asker; the asker's
  name in it is the one their page gives.

From the CLI: `fragment call <name> add --input '{"text":"milk"}'`,
`fragment call <name> list`, `fragment channel <name> activity --follow`.
