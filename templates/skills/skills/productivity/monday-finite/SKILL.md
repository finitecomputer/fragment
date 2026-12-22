---
name: monday-finite
description: List monday.com boards, columns and items, page through results by cursor, manage owners and post updates. Use the connected monday.com account through `fragment connection call monday-com` and GraphQL.
version: 1.0.0
author: Finite
license: MIT
metadata:
  hermes:
    tags: [monday.com, Boards, Items, Columns, Owners, Pagination, Tasks, Project Management, Work Management]
  fragment:
    connection: monday-com
---

# monday.com

Your owner's monday.com account: its boards, the items on them (tasks,
deals, requests: whatever a board tracks), their column values, and the
updates (comments) on them. Your computer holds no monday.com credential:
`fragment connection call monday-com` sends the connection's placeholder
for you, and the computer swaps in a short-lived token for your owner's
account. Never ask the person for a monday.com password or API token.

What you do in monday.com is done as your owner: an item you create or an
update you post shows their name. You see the boards they see, no more.

For a dry run, show the full `fragment connection call monday-com`
command, including the API version, query and variables. Leave the account
untouched. When asked for just the command, reply with one shell code
block and nothing else, including on follow-ups.

If the board changes, discard the old cursor and start on the new board
with `items_page`. For the next page, pass the returned cursor to
`next_items_page` and keep the requested page size and fields.

When revising a draft to add owners, start from the original column
values. Keep existing people and teams with their kinds and include only
the requested additions. If the snapshot is missing during a dry run,
ask for it before drafting the change.

## The one call

monday.com is one GraphQL endpoint. Every read and change is this command
with another document:

```bash
M="fragment connection call monday-com POST https://api.monday.com/v2 --header API-Version:2026-10"
$M --query 'query { me { id name email } }'
```

The answer is monday's JSON on stdout (`{"data": …}`): a `me` means
connected. Pass values as `--variables '{…}'`, never pasted into the
document. Always send the `API-Version` header, as above.

A refusal is one line of JSON on stderr and exit 1. Do what its `hint`
says; its `body` is monday's own answer. monday answers most errors with
status 200 and an `errors` list, which is a refusal too
(`graphql_errors`): `message` is the first error's, and each error's
`extensions.code` in `body` says which.

The connection reaches `api.monday.com` only, and this skill covers
boards, items, updates and people. It asks no scope for monday docs.
Files are not this skill's: never write to a file column (a change there
can remove its files for good), and upload none.

## Read only

Your owner picks, as they connect monday.com, whether you may only read or
read and write (create and change items, post updates). Connected read
only, monday refuses every change with an error about missing permissions
(`missingRequiredPermissions`), while reads work. Tell your owner, in
plain words, that they may have connected monday.com read only, and that
they can allow changes in Settings → Connections → Allow changes. Do not
retry it until they say they have; go on reading.

## Reading

Ask for the fields you need, and no more than 50 items at a time.

```bash
# boards, most recently used first: each one's id and name
$M --query 'query { boards(limit: 25, order_by: used_at, state: active) { id name url } }'

# a board's columns (id, title, type) and groups: read these before filtering or writing
$M --query 'query($b: [ID!]) { boards(ids: $b) { name columns { id title type } groups { id title } } }' --variables '{"b": [1234567890]}'

# a board's items, a page at a time
$M --query 'query($b: [ID!]) { boards(ids: $b) { items_page(limit: 50) { cursor items { id name group { title } column_values { id text } } } } }' --variables '{"b": [1234567890]}'
# … then, while cursor is not null:
$M --query 'query($c: String!) { next_items_page(cursor: $c, limit: 50) { cursor items { id name column_values { id text } } } }' --variables '{"c": "<cursor>"}'

# items whose column has a value: a status's label, a name's text
$M --query 'query($b: ID!) { items_page_by_column_values(board_id: $b, limit: 50, columns: [{column_id: "status", column_values: ["Stuck"]}]) { cursor items { id name } } }' --variables '{"b": 1234567890}'

# one item: match board column titles to item values by column ID
$M --query 'query($i: [ID!]) {
  items(ids: $i) {
    id name url group { id title }
    board { id name columns { id title } }
    column_values { id type text value ... on PeopleValue { persons_and_teams { id kind } } }
  }
}' --variables '{"i": [9876543210]}'

# latest updates on that item
$M --query 'query($i: [ID!]) { items(ids: $i) { updates(limit: 10) { id text_body created_at creator { name } } } }' --variables '{"i": [9876543210]}'

# look up one or more people by email in a single users field
$M --query 'query($e: [String!]) { users(emails: $e) { id name email } }' --variables '{"e": ["ada@example.com"]}'

# different filters in one query need distinct aliases
$M --query 'query($ids: [ID!], $emails: [String!]) {
  byId: users(ids: $ids) { id name }
  byEmail: users(emails: $emails) { id name email }
}' --variables '{"ids": [4012], "emails": ["ada@example.com"]}'
```

- Match the people in `data.byId` and `data.byEmail` by ID or email,
  regardless of their order. Pass numeric IDs as numbers or strings.
- For assignments, only person IDs go to `users`. Keep team IDs with
  their team kind.
- `text` is a column's value as people read it. Never write back a
  `value` you read: some types read `null` while they hold something (a
  connected boards column), and writing that clears it.
- A board's items come a page at a time: follow `cursor` with
  `next_items_page` until it is null. A cursor lasts 60 minutes.

## Changing

A change names ids, not words, so read the board's columns and groups
first. Column values go as one JSON string, keyed by column id.

```bash
# create an item in a group, with column values
$M --query 'mutation($b: ID!, $g: String, $n: String!, $v: JSON) { create_item(board_id: $b, group_id: $g, item_name: $n, column_values: $v) { id url } }' \
  --variables '{"b": 1234567890, "g": "topics", "n": "Call Ada about the grant", "v": "{\"status\": {\"label\": \"Working on it\"}, \"date4\": {\"date\": \"2026-12-15\"}}"}'

# change column values: a status by its label, text, and who is assigned (the whole list)
$M --query 'mutation($b: ID!, $i: ID!, $v: JSON!) { change_multiple_column_values(board_id: $b, item_id: $i, column_values: $v) { id } }' \
  --variables '{"b": 1234567890, "i": 9876543210, "v": "{\"status\": {\"label\": \"Done\"}, \"text_mkx1\": \"Signed\", \"person\": {\"personsAndTeams\": [{\"id\": 4012, \"kind\": \"person\"}]}}"}'

# move an item to another group
$M --query 'mutation($i: ID!, $g: String!) { move_item_to_group(item_id: $i, group_id: $g) { id } }' --variables '{"i": 9876543210, "g": "done"}'

# post an update (a comment) on an item
$M --query 'mutation($i: ID!, $body: String!) { create_update(item_id: $i, body: $body) { id } }' --variables '{"i": 9876543210, "body": "Called Ada: they sign Friday."}'
```

- A status takes `{"label": "Done"}` and a dropdown `{"labels":
  ["Marketing"]}`, each a label that exists on the board (its column's
  settings list them); a date `{"date": "YYYY-MM-DD"}`; a text column a
  plain string. Any other type's shape is in monday's column types
  reference (https://developer.monday.com/api-reference/reference/column-types-reference):
  read it before you write one.
- A people column and a dropdown take their whole list: what you send
  replaces what they held, so sending one person unassigns everyone else.
  To add one, read what the column holds first and send it all, plus the
  new one:
  `items(ids: $i) { column_values(ids: ["person", "dropdown"]) { id ... on PeopleValue { persons_and_teams { id kind } } ... on DropdownValue { values { label } } } }`.
  The read gives each id as a string; write it as a number, with its
  `kind` kept: holding `[{"id": "4012", "kind": "person"}]` and adding
  team 51, send `{"personsAndTeams": [{"id": 4012, "kind": "person"}, {"id": 51, "kind": "team"}]}`.
- An update's body is HTML: `<p>`, `<b>`, `<a href>` and line breaks.

Anything else on boards (subitems, groups, other columns) is another
document on the same call. monday's API reference is at
https://developer.monday.com/api-reference, and the schema answers
introspection.

## Rules

1. **Confirm before you create, change or move an item, or post an
   update**, for your owner, unless they asked for exactly that: show the
   item and what you will write.
2. **Never archive or delete** unless asked for that item by name; never
   change many items at once.
3. **Ask for less**: monday counts each account's calls a day (a few
   hundred on its free plan) and the complexity of each query. Ask for the
   fields you need in one query rather than many calls.

## Troubleshooting

| monday's `extensions.code`, or its status | Fix |
|---------|-----|
| CLI reports `fragment connection call` as unrecognized | Restarting the computer picks up the newer image. If the owner needs to work before restarting, read [Older computers](references/older-computers.md). |
| 401, `NOT_AUTHENTICATED` | monday refused the token (the person removed the app, say): your owner reconnects monday.com in Settings → Connections |
| `missingRequiredPermissions` | Read only (they allow changes in Settings → Connections) |
| `ResourceNotFoundException`, `InvalidArgumentException` | The id is wrong, or not on a board your owner sees |
| `ColumnValueException` | A column value's shape or label is wrong: read the column's settings and an item's `value` |
| 429, `COMPLEXITY_BUDGET_EXHAUSTED`, `DAILY_LIMIT_EXCEEDED` | Wait `retry_in_seconds`, then ask for less in one query; the daily limit resets at midnight UTC |
