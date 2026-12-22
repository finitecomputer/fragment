# Jira on an older computer

Use this only after the CLI reports `fragment connection call` as
unrecognized and the owner needs to work before restarting.

Keep the same method, Atlassian API URL and parameters. For example,
to list the sites available to the connected account, use

```bash
curl -H "Authorization: Bearer $ATLASSIAN_OAUTH_ACCESS_TOKEN" \
  https://api.atlassian.com/oauth/token/accessible-resources
```

The computer swaps the placeholder for you. Never print it or ask for a
token. After restart, use `fragment connection call atlassian` again.
