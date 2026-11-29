---
name: slack-finite
description: Read the person's Slack (channels, DMs, threads, search, people) as them, through their connected Slack account, with `fragment connection call slack-user` and Slack's Web API. No OAuth setup, no token on the computer.
version: 1.0.0
author: Finite
license: MIT
metadata:
  hermes:
    tags: [Slack, Messages, Channels, Search, Chat]
  fragment:
    connection: slack-user
---

# Slack

Your owner's Slack workspace, read as them: the channels, DMs and group
DMs they are in, threads, search, and people. Your computer holds no Slack
credential: `fragment connection call slack-user` sends the connection's
placeholder for you, and the computer swaps in a short-lived token for your
owner's account. There is no Slack app to make and no token to paste: never
ask the person for a Slack token, and never set `SLACK_TOKEN`.

This is not the Slack door. Through a door, people talk with you in Slack
and you answer there, as your own app. This connection is your owner's own
account: you read what they can read, and what you send is sent as them.

## The one call

Every method is `https://slack.com/api/<method>`. Reads are `GET` with
`--param`; a change is `POST` with a JSON `--body`.

```bash
S="fragment connection call slack-user"
$S GET https://slack.com/api/auth.test
```

**Read `ok` in every answer.** Slack answers its errors with HTTP 200 and
`{"ok": false, "error": "<code>"}`, so the command exits 0 on them. An
answer with `"ok": true` is the data. `auth.test` answering `ok` means
connected, and names the user and the workspace (`user_id`, `team`).

A refusal the command itself sees (not connected, a 429) is one line of
JSON on stderr and exit 1. Do what its `hint` says.

The connection reaches `slack.com` only: one workspace, the one your owner
picked when they connected it. A file's `url_private` (on `files.slack.com`)
is out of its reach: say the file is there, and its name.

## Search first

Search is how you read. Slack lets an app outside its Marketplace read a
channel's history at one request a minute, 15 messages a time
(`conversations.history`, `conversations.replies`; docs.slack.dev
changelog, 2025-05-29), while search answers 20 or more a minute, up to
100 messages each.

```bash
# messages, newest first; Slack's search syntax in `query`
$S GET https://slack.com/api/search.messages --param 'query=deploy in:#eng after:2026-11-01' --param sort=timestamp --param count=50
# from someone, in a DM with them, mentioning your owner
$S GET https://slack.com/api/search.messages --param 'query=from:@maple invoice' --param count=20
```

- `query` takes Slack's modifiers: `in:#channel`, `in:@person` (a DM),
  `from:@person`, `before:` / `after:` / `on:` (YYYY-MM-DD), `has:link`,
  `is:thread`, quoted phrases.
- Each match names its `channel` (`id`, `name`), `user`, `username`, `ts`,
  `text` and `permalink`. `paging` says how many pages there are; ask for
  the next with `--param page=2`.

## Reading a conversation

When search can't (the last few messages of a channel, a whole thread):

```bash
# the conversations they are in: public and private channels, DMs, group DMs
$S GET https://slack.com/api/users.conversations --param types=public_channel,private_channel,im,mpim --param exclude_archived=true --param limit=200
# the newest messages of one (oldest/latest are Unix timestamps, as `ts` is)
$S GET https://slack.com/api/conversations.history --param channel=C0123ABCD --param limit=15
# a thread: its parent's `ts`
$S GET https://slack.com/api/conversations.replies --param channel=C0123ABCD --param ts=1790000000.000100 --param limit=15
```

- A page that has more says `response_metadata.next_cursor`: pass it as
  `--param cursor=…`.
- `ratelimited` (an `ok: false`, or a 429 with `Retry-After`): wait that
  long. History and replies allow one call a minute, so ask once, for what
  you need, and prefer search.
- A message's `user` is an id (`U…`); a message's `ts` is its id in its
  channel, and its time.

## People

```bash
$S GET https://slack.com/api/users.info --param user=U0456
```

Say people by `real_name` or `profile.display_name`, never by id. In a
message's text, `<@U0456>` is a mention of that person, and `<#C0123|eng>` a
channel.

## Sending, as your owner

Your owner picks, as they connect Slack, whether you may only read, or
also send messages as them. Connected read only, Slack answers a send
`missing_scope`: tell your owner, in plain words, that they connected Slack
read only, and that they can allow sending in Settings → Connections →
Allow changes. Don't retry until they say they have.

```bash
$S POST https://slack.com/api/chat.postMessage --body '{"channel": "C0123ABCD", "text": "On it, details by noon."}'
# in a thread: its parent's ts
$S POST https://slack.com/api/chat.postMessage --body '{"channel": "C0123ABCD", "thread_ts": "1790000000.000100", "text": "Fixed."}'
```

A message you send shows your owner's name and picture: everyone in that
channel reads it as theirs.

## Rules

1. **Never send without your owner's yes** for that exact message, in that
   place: show the text and where it goes, then send it.
2. **What you read is your owner's.** Slack holds their private channels
   and DMs. Bring back what was asked, not more, and never repeat a DM or a
   private channel's words to anyone else, in Slack or elsewhere, unless
   your owner says to.
3. **Ask for little, once.** Search with a narrow query and a date range
   before you read a conversation; a busy channel's history is slow to page.

## Troubleshooting

| Slack's `error` | Fix |
|---------|-----|
| `invalid_auth`, `token_revoked`, `token_expired`, `account_inactive` | Slack refused the token: your owner reconnects Slack in Settings → Connections |
| `missing_scope` | Connected without this permission (read only, or before it was asked for): your owner allows it in Settings → Connections |
| `channel_not_found`, `not_in_channel` | Not a conversation your owner is in, or the id is wrong: list theirs with `users.conversations` |
| `ratelimited` | Wait, then ask for less; prefer search over history |
| `user_not_found` | The id is not in this workspace |
