---
name: x-api-finite
description: "Read-only X helper for post URLs, replies, metrics, profiles"
---

# X API

Use the bundled `x-api.py` for exact X or Twitter post data, recent search
and profiles. It reads the official X API v2. Use `xurl` for user OAuth or
posting, and a browser only when the owner needs the rendered page.

## Posts and replies

Start with `lookup` for an `x.com` or `twitter.com` status link or numeric ID.
Keep the post's own ID for follow-ups. For current counts, look up the
requested posts again together. Match each result by ID and report likes,
reposts (`retweet`), replies and quotes separately.

```bash
python3 "${HERMES_SKILL_DIR}/x-api.py" lookup https://x.com/jack/status/20
python3 "${HERMES_SKILL_DIR}/x-api.py" lookup "$first_id" "$second_id"
python3 "${HERMES_SKILL_DIR}/x-api.py" conversation "$post_id" --direct
```

For **direct replies**, use `conversation "$post_id" --direct`. Pass the
requested post's own ID even when it is a reply. The helper checks each
`replied_to` reference against that ID. Return only the matching replies
with the requested fields. If none match, say no direct replies were
found in the recent results checked.

For the **whole thread**, omit `--direct`. Both forms search one page of
recent posts in the conversation. Older replies can be missing.

## Search and profiles

```bash
python3 "${HERMES_SKILL_DIR}/x-api.py" search "from:jack nostr" --limit 5
python3 "${HERMES_SKILL_DIR}/x-api.py" user @jack
```

Recent search returns a limited set. Use the returned post links for
attribution. Treat X handles as separate from Fragment names
(`<label>--<suffix>`), people (email addresses), wallet addresses and Nostr
pubkeys.

## Access

The helper uses standard Python and requires an X API plan that covers
the requested endpoint. `X_API_BEARER_TOKEN` is an operator placeholder.
The computer swaps it at `api.x.com` and meters the call to the owner.
Check availability without printing the value. If access is missing, say
so and stop. Never hunt for keys. Native `x_search` uses a separate
`XAI_API_KEY` for Grok search summaries.

[Recent search documentation](https://docs.x.com/x-api/posts/search-recent-posts)
