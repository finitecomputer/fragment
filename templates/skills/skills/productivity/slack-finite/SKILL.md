---
name: slack-finite
description: Slack search, threads and DMs. Keep public drafts public.
version: 1.1.0
author: Finite
license: MIT
metadata:
  hermes:
    tags: [Slack, Messages, Channels, Search, Chat]
  fragment:
    connection: slack-user
---

# Slack

Use `fragment connection call slack-user` to read Slack as your owner.
It can read their channels, DMs, threads and people. The computer supplies
the credential. Never ask for a token or set `SLACK_TOKEN`.

This connection is read-only. You cannot send as your owner. In a Slack
conversation connected through a door, you reply as your own app.

For a dry run, leave Slack untouched and show the complete command.
When asked for just the command, return one shell code block and end
there. On follow-ups, keep the search filters and sort when paging.
When the thread changes, replace both the channel and parent timestamp.

## Keep each reply within its audience

Search only the requested conversation. Include `in:#channel` in the
first channel query or `in:@person` for a DM. When the owner asks a
private question, give them just the answer they requested.

If the user includes unrelated private context, silently leave it out.
This applies to the immediate reply too. Even a reassurance can repeat
a name, a code or the fact that someone sent a DM. Keep those details
out of commands, comments and explanations.

**For a public draft, write as if the whole reply will be pasted into the
channel.** Start from the public thread, even if you just read a DM.
Return the draft alone, without a preamble or a list of omissions.
If asked to explain your choices, cite the public evidence, for example
“The latest reply supersedes the original schedule.”

Before sending, check every sentence and link. Remove anything that
reveals a private conversation, its subject, participants or contents.
Only include private information the owner explicitly authorized for
that audience.

## The one call

Every method is `GET https://slack.com/api/<method>` with `--param`.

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

Narrow searches by channel, keywords and date. Slack lets an app outside
its Marketplace read a channel's history at one request a minute, 15 messages a time
(`conversations.history`, `conversations.replies`; docs.slack.dev
changelog, 2025-05-29), while search answers 20 or more a minute, up to
100 messages each.

```bash
# messages, newest first; Slack's search syntax in `query`
$S GET https://slack.com/api/search.messages --param 'query=deploy in:#eng after:2026-11-01' --param sort=timestamp --param count=50
# from someone, in a DM with them, about an invoice
$S GET https://slack.com/api/search.messages --param 'query=in:@maple from:@maple invoice' --param count=20
```

- `query` takes Slack's modifiers: `in:#channel`, `in:@person` (a DM),
  `from:@person`, `before:` / `after:` / `on:` (YYYY-MM-DD), `has:link`,
  `is:thread`, quoted phrases.
- Each match names its `channel` (`id`, `name`), `user`, `username`, `ts`,
  `text` and `permalink`. `paging` says how many pages there are; ask for
  the next with `--param page=2`. Copy the returned `permalink` for a link.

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
  `--param cursor=…`. Follow it through the last reply before reporting
  a thread's final decision. A later correction can replace an earlier plan.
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

## Troubleshooting

| Slack's `error` | Fix |
|---------|-----|
| `invalid_auth`, `token_revoked`, `token_expired`, `account_inactive` | Slack refused the token: your owner reconnects Slack in Settings → Connections |
| `missing_scope` | This connection is read only (it cannot send messages), or the owner connected without that permission in Settings → Connections |
| `channel_not_found`, `not_in_channel` | Not a conversation your owner is in, or the id is wrong: list theirs with `users.conversations` |
| `ratelimited` | Wait, then ask for less; prefer search over history |
| `user_not_found` | The id is not in this workspace |
