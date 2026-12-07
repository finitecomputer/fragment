# skills

The blessed skills template (docs/cloudflare-v1.md, decisions 17 and 40):
the managed skills every agent of a person has. Its repo here is the
managed set, versioned with the platform; each person has one skills
fragment on it (kind `skills`), which the shell makes at setup beside their
default agent. A fragment on it names it and holds nothing else:
`{"template": "skills"}`.

## The contract

- **Its files are the release's managed set.** Every file of this template
  but its manifest and this README is its *data*
  (crates/templates `blessed::is_data`). A fragment on the template lists
  and reads that data as its own files, from the platform's current
  release: `GET /api/f/{name}/files` (each such row `release: true`, its
  `lastCommitSha` the file's version, `release:<hash of its bytes>`), `GET
  …/file?path=`, and its site's `__files` and `__file`. One deploy of the
  platform updates every person's managed set; there is no copy to drift.
- **A file of its own wins.** A file the fragment holds at a managed path
  (`POST /api/f/{name}/files`) is listed and read in the release's place;
  removed, the release's is back. Forking (a `fragment.json` that names no
  template) makes the whole set its own.
- **A skill** is `skills/<category>/<name>/SKILL.md`, or
  `skills/<name>/SKILL.md` with no category, with the files its skill uses
  beside it. Its frontmatter's `name` is its directory's, and says what it
  is for (`description`). Its helpers are named from `${HERMES_SKILL_DIR}`,
  which Hermes fills in with the skill's directory.
- **Who reads it.** Its owner (the shell's Skills page, from settings), and
  their agents' computers: our Hermes image installs `skills/` into every
  profile, as the computer's first agent acting for its owner
  (docs/computers.md, "Skills and the CLI"). The platform knows nothing of
  Hermes: this template is data, served as any fragment's files are.
- Bounds: at most 1,000 files and 4 MiB of data, each file at most 256 KiB
  (`blessed::DATA_*`; a test holds the template to them).
- **The optional skills' catalog** is not in this template: the shell
  publishes it (`cell/shell/optional-skills-hermes.json`, at
  `/__shell/optional-skills-hermes.json`), so a skills fragment that left
  the template still has the library. It lists every optional skill of the
  Hermes image the computers run (id, name, description, licence, and a
  few labels chosen by hand), written by `cargo xtask skills-catalog` from
  the image images/hermes/Dockerfile pins. A test fails when the pin moves
  without it, its digest included. The skills themselves stay in the image
  (about 11 MB).
- **A switch** is a file of the fragment's own: `optional/hermes/<id>.on`
  for each optional skill its owner switched on (the shell's Skills page
  writes and removes it; what it holds is not read). One file a switch, so
  two pages never undo each other. Our Hermes image shows each to every
  profile from its own copy (docs/computers.md, "Skills and the CLI"); the
  platform keeps only the names, and other runtimes take none.

## The managed set

Eleven are Fragment platform contracts:

| Skill | Why it is ours |
|---|---|
| apps-finite | Fragment publishing, operations, channels and sharing |
| git-finite | Fragment repositories, sync, deploys and rollback |
| brain-finite | The brain template's files, search and wiki contract |
| calendar-finite | Routing across Finite native Calendar, Calendar Source v1 connectors (Google, Outlook, CalDAV), custom calendar apps, direct provider connections, timezone discipline, and agent routines |
| google-workspace-finite | Connected Google access through per-agent placeholders; gws, no local OAuth |
| image-generation-finite | Metered Workers AI images through a fragment job |
| model-council-finite | Fragment model tiers through the computer's model intercept |
| chat-attachments-finite | A file sent in a Fragment chat as an attachment (`MEDIA:` in a reply), not by email or a path |
| slides-finite | The slides template: a deck's build, its notes and presenting live |
| disk-space-finite | Room on a computer's 20 GB disk: caches cleared, big files moved to storage (`fragment offload`) and back |
| pdf-ocr-finite | 100% private local scanned-PDF OCR via `pymupdf` + on-demand `tesseract-ocr` (`0 MB` in base image, `$0`) |
| team-rooms | A door's shared rooms (a Slack channel or DM): everyone reads the reply, and the asker may not be the owner (what a room's turn is told: docs/chat-records.md) |

A connection's skill (Linear, Salesforce, Google) is not listed here: the
folder is the list. Each names its connection in its frontmatter
(`metadata: fragment: connection: <name>`), is docs alone, and calls its
service with `fragment connection call <name>`; its catalog row is
`deploy/providers/<name>.jsonc`, which a deployment names and never
copies (that folder's README says how one is added).

And nine are integrations Paul retains:

| Skill | Its prerequisites |
|---|---|
| cocod-finite | Cashu wallet / Lightning payments; initialized wallet required |
| nostr-agent-interface-cli-finite | Nostr CLI and schema discovery; signing material required for writes |
| x-api-finite | Read-only app-bearer X API helper; operator key required |
| official-records-finite | Firecrawl v2 Alexandria official records (OFAC/OpenSanctions, SEC/13F, FRED/Tiingo, FDA/ClinicalTrials, USPTO, CourtListener, eCFR, wider public catalog); operator key required |
| people-and-companies-finite | Firecrawl v2 Alexandria people, contacts, LinkedIn, and company enrichment with per-record cost estimation and privacy guardrails; operator key required |
| deep-web-research-finite | Firecrawl v2 `/map`, metered parallel `/scrape`, structured JSON, and prompt-injection checks; operator key required |
| music-generation-finite | Direct ElevenLabs/FAL music execution; operator key required |
| trading-agent-finite | Multi-source market analysis and charts; public reads are keyless |
| polymarket-finite | Deterministic public-data helper; no trading or key required |

`design-finite` distills Austin's design workflow into guidance on direction,
hierarchy, composition and review, with short references for charts and games.
It follows the project's visual system and checks contrast for readable text,
including placeholders. `apps-finite` points to it for art direction and keeps
the Fragment build, publish and sharing contract. Image generation follows
`image-generation-finite` and its platform limits.

`import-agent-home` brings an agent's home over from where it ran (a
folder, a zip, or a stage): the judgment around `fragment home` and
`fragment session import` (its SOUL, memories, skills and routines). A
platform's own paths and habits are a profile beside it,
`profiles/<layout>.md` and `profiles/<layout>.layout.json`, removed with
that platform's move.

`gws-docs` is Google Workspace CLI's Docs command guide,
pinned to v0.22.5 like the image's CLI (source and Apache-2.0 license in
the skill). It covers Docs method and schema discovery;
`google-workspace-finite` owns connected-account authentication. Its two
upstream sibling-skill links are adapted to the existing connection
skill and CLI help, so it needs no local OAuth setup or additional skills.

`gws-slides` complements the shared Google connection with Slides guidance
from Google Workspace CLI v0.22.5, adapted to `google-workspace-finite`
authentication. The deployment allows `slides.googleapis.com` and enables
the Slides API on its OAuth client's Cloud project.

Our Hermes image exposes its own pinned bundled skills to every profile,
read-only, with the agent's own skills and managed overrides winning by
name (docs/computers.md, Skills and the CLI). The image also installs the
PDF and Office helpers' pinned Python dependencies. Generic PDF, OCR,
Office, research and code workflows belong to Hermes and its hub;
they are not maintained as `-finite` forks here. Hermes' design skills stay
available alongside the managed `design-finite` workflow. Optional skills are
available for explicit installation through Hermes' hub, not enabled in
all profiles merely because the image contains them.

Google is the exception: Hermes' `google-workspace` teaches local OAuth
and token files, so the image omits it in favor of the managed connected
account skill. `GOOGLE_OAUTH_ACCESS_TOKEN` is the connection's placeholder;
the image's `gws` wrapper maps it to `GOOGLE_WORKSPACE_CLI_TOKEN`.

The retained model-council helper uses `FRAGMENT_MODEL` and
`FRAGMENT_AS_AGENT`, never a provider key. The image skill uses the
platform's `job.ai.image`, not Hermes' FAL tool (FAL is not offered by the
default catalog). Perplexity research uses Hermes' native web tools with
`PERPLEXITY_API_KEY`; the retained vendor/wallet integrations have narrow triggers and explicit prerequisites.

Agents improve a read-only managed skill by making a complete writable copy in
their own profile skills tree. The image's tool plugin does this before supported
`skill_manage` writes; that copy shadows the baseline and syncs to the agent's
fragment. A later managed release never overwrites it. Remove the copy to follow
the baseline again.

## Its page

The platform's files view (`fragment.json` `files.page`, as brains and
notes have): its folders and each skill's `SKILL.md`, read from the
fragment's own `__files` and `__file`, so it shows what its owner's agents
have. The shell's Skills page (`/skills`, cell/shell/skills-page.js) is
where a person browses them and switches the optional ones; its Files
opens this.
