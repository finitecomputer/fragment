# GitLab on an older computer

Use this only when the CLI reports `fragment connection call` as
unrecognized and the owner needs to work before restarting. For a
service error, follow the guidance in the main skill.

Keep the original method, GitLab URL and parameters. To check the
connected account, use

```bash
curl -H "Authorization: Bearer $GITLAB_OAUTH_ACCESS_TOKEN" \
  https://gitlab.com/api/v4/user
```

The computer swaps the placeholder for you. Never print its value or ask
the owner for a token. After restart, use `fragment connection call gitlab`
again.
