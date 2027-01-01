# Connecting Google, Salesforce and Slack

A connection lets your people's agents work in an outside account as that
person: read and send Gmail, read a Drive, query Salesforce, read Slack.
Each person connects their own account from **Settings → Connections**,
signing in at Google, Salesforce or Slack as they always do. Their agents
then use it without ever seeing a password or a token.

On your box, Fragment keeps every connection itself. Nothing goes through
Finite or any other service:

- **Tokens stay on your Mac.** Each person's tokens are encrypted and
  kept with their other secrets, in the box's data.
- **Fragment renews them.** An access token lasts an hour or so. Fragment
  gets a fresh one from the provider before it runs out, so an agent keeps
  working without its person signing in again.
- **Agents never hold them.** An agent's computer holds a stand-in. Fragment
  puts the real token in only on requests to that provider's own
  addresses.

You set each provider up once, for your whole organisation: you create an
app in your own account at that provider and give Fragment its client ID
and secret. This guide covers Google, Salesforce and Slack. Do the ones
you need, in any order.

## Before you start

- **The redirect URI.** Each provider asks where to send a person back
  after they sign in. For a provider named `<name>` below, it is:

  ```
  https://chat.<your domain>/api/connections/<name>/callback
  ```

  Use your platform's address exactly as people open it (Step 11's
  `platform_url`), with no slash at the end. It works on your tailnet:
  only the person's own browser follows it, so the provider never needs
  to reach your box.
- **Outbound internet.** The box calls each provider's token and API
  addresses over HTTPS, as [prepare.md](prepare.md#outbound-internet)
  describes. Nothing comes in from outside.
- **Each secret is a file.** You put each app's client secret in a file
  of its own, readable by the `fragment` user alone, as you did for the
  model key in [install.md](install.md#step-10-models).

## Google

Your agents can use Gmail, Calendar, Drive, Docs, Sheets and Contacts. You
create an **Internal** app in your Google Workspace. An Internal app is
for your own organisation's accounts only, needs no review by Google, and
its sign-ins don't expire after a week.

You need a Google Workspace super admin, or someone allowed to create
projects in Google Cloud.

1. Open [console.cloud.google.com](https://console.cloud.google.com),
   signed in with your organisation's Google account, and create a project
   named **Fragment**.
2. Turn on the APIs your agents use. In **APIs & Services → Library**,
   enable each of: **Gmail API**, **Google Calendar API**, **Google Drive
   API**, **Google Docs API**, **Google Sheets API**, **Google Slides
   API** and **People API**. Then enable the services Google has agents
   call: **Gmail MCP API**, **Calendar MCP API**, **Drive MCP API**,
   **Docs MCP API**, **Sheets MCP API** and **Slides MCP API**.
3. Set up the consent screen. Open **Google Auth Platform** (in older
   consoles, **OAuth consent screen**) and choose **Get started**:
   - App name: **Fragment**, and a support email of yours.
   - Audience: **Internal**.
   - Contact email: yours.
4. Add the scopes. In **Data Access**, choose **Add or remove scopes** and
   add every one of these:

   ```
   https://www.googleapis.com/auth/gmail.readonly
   https://www.googleapis.com/auth/gmail.send
   https://www.googleapis.com/auth/gmail.modify
   https://www.googleapis.com/auth/calendar
   https://www.googleapis.com/auth/calendar.readonly
   https://www.googleapis.com/auth/drive
   https://www.googleapis.com/auth/drive.readonly
   https://www.googleapis.com/auth/documents
   https://www.googleapis.com/auth/documents.readonly
   https://www.googleapis.com/auth/spreadsheets
   https://www.googleapis.com/auth/spreadsheets.readonly
   https://www.googleapis.com/auth/contacts.readonly
   openid
   https://www.googleapis.com/auth/userinfo.email
   https://www.googleapis.com/auth/userinfo.profile
   ```

   When a person connects, they choose **Read only** or **Read and
   write**, and Google asks them for that set alone. They can untick any
   permission on Google's screen.
5. Create the client. In **Clients**, choose **Create client**:
   - Application type: **Web application**.
   - Name: **Fragment**.
   - Authorized redirect URIs: add
     `https://chat.<your domain>/api/connections/google/callback`.
   - Select **Use this client for an AI-powered agent**. Without it,
     Google refuses every call your agents make.

   Choose **Create**. Copy the **Client ID** and the **Client secret**.
6. Decide about mail and files from outside your organisation. Google
   asks the person before an agent reads them, so an agent working on a
   schedule, with nobody there to answer, can't. To allow it for everyone,
   a Workspace admin opens the Admin console: **AI and agents → Agent
   access controls → User review for external agents → External data
   access**, and chooses **Allow**.

## Salesforce

Your agents can read and change your org's data through Salesforce's API,
as the person who connected. Salesforce has no read-only permission for
this: an agent can do what that user can do. To limit agents, have people
connect as a dedicated integration user with only the permissions the
agents need.

This works with a production org (people sign in at
`login.salesforce.com`, or through your My Domain from there). Sandboxes
aren't supported yet.

You need a Salesforce admin.

1. In **Setup**, search for **External Client App Manager** and choose
   **New External Client App**. If your org offers only **App Manager →
   New Connected App**, that works too, with the same settings.
2. Basic information: name it **Fragment**, with your contact email.
3. Under **API (Enable OAuth Settings)**, turn on **Enable OAuth**:
   - Callback URL:
     `https://chat.<your domain>/api/connections/salesforce/callback`
   - Selected OAuth scopes:
     - **Manage user data via APIs (api)**
     - **Perform requests at any time (refresh_token, offline_access)**
     - **Access unique user identifiers (openid)**
     - **Access the identity URL service (id, profile, email, address,
       phone)**
   - Turn on **Require Proof Key for Code Exchange (PKCE)**, **Require
     secret for Web Server Flow** and **Require secret for Refresh Token
     Flow**.
4. Save. Then, in the app's **Policies**:
   - **Permitted users:** "All users may self-authorize", or "Admin
     approved users are pre-authorized" with the profiles or permission
     sets of the people who will connect.
   - **Refresh token policy:** "Refresh token is valid until revoked", if
     Salesforce offers it. Newer External Client Apps may only offer
     "Expire refresh token if not used for specific time": keep the longest
     it allows. Then a person whose agents don't touch Salesforce for that
     long sees **Reconnect** in Settings, and connects again.
   - **IP relaxation:** if your org restricts logins by IP address, choose
     "Relax IP restrictions". Fragment calls Salesforce from your box's
     internet address.
5. In the app's **Settings → OAuth Settings**, choose **Consumer Key and
   Secret**. Copy the **Consumer Key** (Fragment's client ID) and the
   **Consumer Secret**.

A new app can take up to ten minutes before Salesforce lets anyone sign in
to it.

## Slack

Your agents can read the channels, direct messages and group messages the
connected person can read, list people, and search. They can't send
anything as that person.

You need a Slack workspace admin, or a member your workspace lets create
apps.

1. Open [api.slack.com/apps](https://api.slack.com/apps), choose **Create
   New App → From scratch**, name it **Fragment**, and pick your
   workspace.
2. In **OAuth & Permissions**:
   - **Redirect URLs:** add
     `https://chat.<your domain>/api/connections/slack-user/callback` and
     save.
   - **User Token Scopes** (not Bot Token Scopes): add `channels:read`,
     `channels:history`, `groups:read`, `groups:history`, `im:read`,
     `im:history`, `mpim:read`, `mpim:history`, `users:read` and
     `search:read`.
   - **Advanced token security via token rotation:** choose **Opt in**.
     Fragment needs this to renew access, and Slack doesn't let you turn
     it off later.
3. In **Basic Information → App Credentials**, copy the **Client ID** and
   the **Client Secret**.

If your workspace requires an admin to approve apps, approve Fragment in
Slack's app management page, or people's first connect asks an admin to.

The app stays in your workspace. You don't need to distribute it or list
it in Slack's directory.

## Give Fragment the client IDs and secrets

In the box, as the `fragment` user:

1. Put each client secret alone in a file, with nothing else on the line:

   ```sh
   umask 077
   read -rs SECRET && printf '%s' "$SECRET" > ~/fragment-box/secrets/google-oauth-secret; unset SECRET
   ```

   Paste the secret when it waits (nothing shows), then press Enter. Do the
   same for `salesforce-oauth-secret` and `slack-user-oauth-secret`. Check
   that each is mode 0600: `ls -l ~/fragment-box/secrets`.
2. Add a `connections` block to `/etc/fragment-box/box.jsonc`, naming
   each provider you set up, its client ID, and its secret's file:

   ```jsonc
   "connections": {
     "google": {
       "client_id": "<the Client ID>",
       "client_secret_file": "/home/fragment.guest/fragment-box/secrets/google-oauth-secret"
     },
     "salesforce": {
       "client_id": "<the Consumer Key>",
       "client_secret_file": "/home/fragment.guest/fragment-box/secrets/salesforce-oauth-secret"
     },
     "slack-user": {
       "client_id": "<the Client ID>",
       "client_secret_file": "/home/fragment.guest/fragment-box/secrets/slack-user-oauth-secret"
     }
   }
   ```

   Leave out any provider you didn't set up. To let people connect more
   than one account at a provider (two Google accounts of your Workspace,
   say), add `"accounts_max": 2` (up to 25) beside its client ID. An
   Internal Google app takes your Workspace's accounts only, never a
   personal Gmail.
3. Check, then restart only if the check passes:

   ```sh
   /opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc \
     && sudo systemctl restart fragment-box
   ```

   `check` refuses a provider it doesn't know, a missing client ID, and a
   secret file others can read.

**Check it:** sign in at `https://chat.<your domain>`, open **Settings →
Connections**, and connect each provider. You go to its sign-in page and
come back to a page that says it is connected. Then ask an agent to do
something there, such as "list my five newest emails".

## If connecting doesn't work

- **The provider says the redirect URI doesn't match.** It must be
  exactly `https://chat.<your domain>/api/connections/<name>/callback`,
  with the host people use and no slash at the end. Fix it in the app at
  the provider; nothing changes on the box.
- **You come back to a page that says the provider refused the sign-in's
  code.** The client secret in its file doesn't belong to that client ID.
  Put the right one in the file and restart.
- **Google says access is blocked because the app is restricted to users
  in its organisation.** The person signed in with an account outside your
  Workspace. An Internal app takes your organisation's accounts only.
- **Settings says Google is connected, but agents say an API is disabled
  or the connection isn't accepted.** The Google app was made for an
  older release. Enable the MCP services in [Google](#google) step 2, and
  select **Use this client for an AI-powered agent** on the client (step
  5). Nothing changes on the box.
- **Salesforce says the user isn't approved.** Check the app's
  **Permitted users** policy, and the person's profile or permission sets.
- **Slack asks for an admin's approval.** Approve Fragment in your
  workspace's app management page.
- **An agent keeps saying to try again in a moment.** The box can't renew
  the token at the provider. Check its outbound internet. The box's log
  names the provider and the provider's error word, never a token:

  ```sh
  journalctl -u fragment-box --since -1h | grep held-refresh
  ```

## Changing a secret

When you make a new client secret at the provider, put it in the same
file and restart: `sudo systemctl restart fragment-box`. People stay
connected. Delete the old secret at the provider once Fragment has
restarted.

## Rolling back to an older release

A release from before connections doesn't know the `connections` block,
and won't start with it in `box.jsonc`, even empty. Before you roll back
to one ([operate.md](operate.md)), copy `box.jsonc` aside and remove the
block. Your people's tokens stay in the box's data.

To come forward again, in this order, so the running release never reads
a block it doesn't know:

1. `sudo systemctl stop fragment-box` (the older release stops itself,
   saving its computers).
2. Switch to the newer release, as [operate.md](operate.md) upgrades
   to one (`sudo /opt/fragment-box/releases/<version>/bin/fragment-box activate`).
3. Put the `connections` block back in `box.jsonc`.
4. `/opt/fragment-box/current/bin/fragment-box check --config /etc/fragment-box/box.jsonc && sudo systemctl start fragment-box`.

## Disconnecting, and when a person leaves

- **A person disconnects** in **Settings → Connections**. For Google and
  Salesforce, Fragment also revokes its access at the provider. Slack
  offers no way for an app to do that: the person removes Fragment in
  Slack (their workspace's **Manage apps** page), or an admin does.
- **When an account needs signing in again,** Settings says **Reconnect**.
  That happens if the person changed their password at some providers,
  removed Fragment's access there, or an admin revoked it. Their agents
  can't use it until they reconnect.
- **When an operator removes a person** ([operate.md](operate.md#operator-tasks)),
  Fragment revokes each of their connections at Google and Salesforce, then
  deletes their tokens. If a provider doesn't answer, the removal tries
  again on its next run, and after a day it gives up and says so. Slack's
  connections are deleted, but Slack offers no way to revoke them: an admin
  removes Fragment for that person in Slack's **Manage apps**.
- **To stop a provider for everyone,** remove it from `connections` and
  restart, then delete or disable the app at the provider.
