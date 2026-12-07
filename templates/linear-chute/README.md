# Linear Board Chute

A private (**Only you**) Brain Ingest v1 chute (`docs/brain-ingest.md`) that
captures issues (with descriptions and recent comments) and/or documents from
one selected Linear team or project into a Brain's `<wiki>/raw/linear/`
archive.

## Read-only security posture

- **Read-only GraphQL queries only:** Every call to `https://api.linear.app/graphql`
  is validated against a static allowlist of read-only GraphQL `query`
  documents and never executes mutations or subscriptions.
- **Least-privilege Linear connection:** Linear supports connecting with
  **Read only** access (`read` scope) in **Settings → Connections → Linear**,
  which is all this chute requires. It also works if your Linear connection has
  **Read and write** access for your agents — the chute itself still executes
  read-only queries only.
- **Ephemeral jobs (`ephemeral: true`):** Both `discover` and `sync` are
  marked `ephemeral: true` so raw Linear content is not retained for 30 days in
  `runs.output`. SQLite holds only configuration, sync cursors, team/project
  picker labels, and sync counters.

## Setup

1. Create the chute (private / **Only you** by default):

   ```sh
   fragment create linear-support --template linear-chute
   ```

2. Lend your connected Linear account (connected in
   **Settings → Connections → Linear**) as `LINEAR_TOKEN`:

   ```sh
   fragment connection lend linear linear-support--<suffix> LINEAR_TOKEN
   ```

   Or lend it from **Settings → Connections → Linear → Apps**.

3. Grant this chute permission to invoke `ingest` on your target Brain:

   ```sh
   fragment grant add linear-support--<suffix> <brain--suffix> ingest
   ```

4. Open the chute's page in your browser:
   - Click **Load teams & projects** to pick one Linear team or project (for
     example, the `BIZ` customer support board).
   - Choose whether to capture **Issues** and/or **Documents**.
   - Enter your target **Brain** fragment name and **Wiki** folder (must
     already exist in the Brain, e.g. `support/index.md`).
   - Save and click **Sync now** (and leave **Auto-sync** on for 15-minute
     incremental polling).

## Mutable updates & cursor discipline

- Updating a Linear issue or document writes a new dated snapshot into
  `<wiki>/raw/linear/` via Brain `ingest`, keeping older snapshots immutable in
  git while automatically evicting superseded snapshots from search.
- Pagination cursors and `updatedAt` watermarks advance **only** after
  `job.invoke(brain, "ingest", { items }, { wait: true })` returns confirmed
  delivery (`rejected === 0` and confirmed commit SHAs).
- Revoking the Linear lend (`fragment connection unlend linear <chute> LINEAR_TOKEN`)
  or the Brain grant (`fragment grant rm <chute> <brain> ingest`) stops syncing
  immediately without losing your cursor position.
