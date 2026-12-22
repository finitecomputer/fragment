# monday.com on an older computer

Use this only if the CLI reports `fragment connection call` as
unrecognized and the owner needs to work before restarting. For a
service error, follow the guidance in the main skill.

Send the same GraphQL document and variables in one JSON body. To
check the connected account, use this read-only POST request.

```bash
curl -sS https://api.monday.com/v2 \
  -H "Authorization: Bearer $MONDAY_OAUTH_ACCESS_TOKEN" \
  -H "API-Version: 2026-10" \
  -H "Content-Type: application/json" \
  -d '{"query":"query { me { id name } }"}'
```

The computer swaps the placeholder. Never print its value or ask the
owner for a token. Check the response for GraphQL `errors` even on HTTP
200. After restarting, use `fragment connection call monday-com` again.
