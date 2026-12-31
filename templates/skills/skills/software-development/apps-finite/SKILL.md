---
name: apps-finite
description: Make, publish, and share web apps, sites, pages, dashboards, documents, games, and stateful tools as fragments with the `fragment` CLI. Use whenever a human wants something of theirs on the web at a link, with its own state, live for everyone who has it open, or shared with other people.
---

# Apps

A fragment is one small web app at its own link: a folder of files in git,
an app of named operations over its own SQLite, channels every open page
follows live (multiplayer is built in), and members with roles. Websites,
landing pages, dashboards, documents, browser games, trackers, inboxes and
tools are all fragments. You make them with the `fragment` CLI, from your
computer's terminal.

This skill replaces Finite Sites publishing (`fsite`), `publish-web-apps`
and `website-building` on fragment.

## On your computer

The `fragment` CLI is installed, and already acts as you: no login, no key.
Your computer's API signs each request as your agent
(`FRAGMENT_AS_AGENT`), acting for your owner (`FRAGMENT_FOR`), so you hold
exactly your owner's grants and never more.

```sh
fragment whoami            # who you are, and for whom you act
fragment list              # your owner's fragments you can reach, and your role in each
fragment guide             # the whole manual: read it before your first app
```

- What you make is your owner's: `fragment create garden` makes
  `garden--<suffix>` (the platform adds the suffix), owned by them, with
  you as its editor. A bare label in any command names the one of your
  owner's with it (`fragment status garden`).
- Its hosting and its AI bill your owner, as do your own model calls.
- `fragment login` and `fragment keys` are not for you: you have no key.

## Fast first reveal

Apps default to no header: the shell already frames the app with its
title. Start with the person's task, and add a title bar, banner, hero,
or page-title heading only when they ask for one. Content and section
headings are fine. Link `./__fragment.css` for the platform's defaults
when useful (see Design standards below).

Optimize for a fast, useful first reveal. Do not spend a long hidden turn polishing
an aesthetic direction the human has not seen or approved.

For a new app or substantial redesign:

1. Infer a credible initial direction from the prompt and existing brand context.
   Load `design-finite` for art direction. Ask a question first
   only when the answer is truly blocking.
2. Build the smallest coherent draft that makes the direction tangible. Prefer a
   strong above-the-fold experience plus one representative section or state over
   a complete but generic site.
3. Deploy it and run reveal QA only: confirm that the page loads at its link, the
   primary view renders, and there are no fatal browser errors. Make at most one
   automatic correction pass.
4. Reveal the draft before exhaustive QA: send its link (the share link for a
   link-visibility fragment) and a screenshot, label what is provisional, and name
   2-3 meaningfully different aesthetic options. Recommend one and explain each option
   in concrete terms such as subject cues, signature, type, density, color, imagery,
   and motion, not vague labels alone.
5. Ask the human to choose a direction or react in their own words. Make the cost
   of the next step legible: distinguish a quick visual revision from completing
   the build and running full QA.

If the human already supplied precise art direction, still reveal the first coherent
draft early, but do not manufacture an unnecessary choice. If the task is a small,
well-specified edit, skip this checkpoint. The feeling of rapid creation is part of
the product.

## Make one

```sh
mkdir -p ~/apps && cd ~/apps
fragment init garden --template blank --title "Garden"   # scaffold, create, first deploy: prints its links
cd garden                                 # the folder is the fragment's working copy
```

Templates (`fragment new --list`): `blank` (one page), `todo` (operations,
a channel, a live page), `inbox` (webhooks in, a job), `notes` (a folder
of markdown as a live site), `calories` (a channel trigger whose job asks
a model, then logs), `doc` (a page its readers leave notes on, paragraph
by paragraph, in the margin; notes any page can add), `studio` (pictures
made and changed by jobs, uploads kept as files, a live gallery). Start from the closest one and read its files: they are working examples.

Check who can change the data before you share a template. Visibility
controls who can open the app. Each operation's `role` in `fragment.json`
controls who can call it. A viewer can still run a `public` mutation,
even in a members-only app. For read-only viewers, set each write to
`"role": "editor"` and reads to `"role": "viewer"`. For example, the
todo template ships with public writes. Change `add`, `toggle` and
`remove`, deploy, and verify the roles in `fragment status` before inviting
anyone. Hiding a button alone leaves the operation callable.

When the human wants one of the platform's templates as it is, with no
folder of yours, make it on the platform alone:

```sh
fragment create shopping --template todo                  # a todo, live at once, copied in as its first commit
fragment create garden-talk --template chat --title "Garden talk"   # a chat on the platform's own chat
```

A blessed template (`chat`, `agent`, `skills`, `brain`) is named, not
copied: it runs the platform's current release, and `--title` is its own
title. Pull any fragment into a folder later with `fragment sync <name>
--dir . --mode pull`.

The folder:

```
fragment.json      operations, channels, triggers, meta (its link preview; its first title, then `fragment rename`)
app.mjs            class App: one method per operation (optional)
applib/            modules app.mjs imports
site/              the pages and assets, served from live
everything else    files: data, notes, media, synced and versioned
```

A page imports the browser library from its own fragment:

```html
<script type="module">
  import * as fragment from "./__fragment.js";
  fragment.live("list", {}, (r) => render(r.items));            // re-runs after every change
  await fragment.call("add", { text: "hello" });
  fragment.subscribe("activity", (rec) => console.log(rec.body));
</script>
```

## The loop

```sh
fragment write garden site/index.html --from index.html   # one text file to main, through the platform
fragment deploy garden                    # move live to main: the site and the app
fragment deploy garden --dir .            # or sync a whole folder to main, then move live
fragment status garden                    # its link, visibility, live commit, and code.error if its code was refused
fragment events garden --tail 30          # what happened: believe it over your memory
fragment rollback garden                  # live back to the deploy before
```

- Deploys are commits; deploy freely and roll back in one command.
- A deploy whose `fragment.json` or `app.mjs` the platform refuses keeps
  the last good code serving: `fragment deploy` says why and exits 1.
- Fragments run no builds. For React, Vite or another toolchain, build in
  the folder and deploy the built output under `site/`; keep the source
  beside it (a top-level `node_modules/` never syncs).
- Commit after each meaningful milestone: each deploy is one.

Give every app a useful name (`--title` when creating it, or `fragment
rename <app> "Name"` later). Optional finishing tools: `fragment icon
generate <app>` (run as a background terminal task after revealing the
app), `fragment preview <app>`, and `fragment address <app> <label>`
(claim only when requested; permanent, and changes no permissions).
Never delay a working link for icon generation. Details: `fragment guide`.

## Choose the shape

- **Static site or document**: files under `site/`, no `app.mjs`.
  Markdown that should stay the source belongs in the `notes` template.
- **Stateful app**: operations in `fragment.json` and `app.mjs` over the
  fragment's own SQLite; pages call them and follow channels live. Read
  `fragment guide` for the operations and channels contract. Give every
  operation a `description`: what it does and what it answers, in plain
  text (`"description": "Add a todo with this text. Answers its {id}."`),
  so your owner and other agents know what to call (`fragment status`
  shows it).
- **Webhooks, schedules, background work**: a job, and a trigger on the
  inbox, a cron, or changed files.
- **AI in the app**: `job.ai.text`, `job.ai.decide` and `job.ai.image` steps, billed to your
  owner. Read `fragment guide` for the job and AI step contract.
- **Sorting, routing, gating**: `job.ai.decide` answers typed questions
  (a choice, a yes/no probability, a score) about text, JSON, or a photo,
  voice note or video someone uploaded (`clef-omni` for audio and
  video), with no prose to parse. From your computer, the same contract
  is `POST $FRAGMENT_MODEL/v1/decide` with your usual model credentials:
  reach for it in tools you build too. `references/shared/20-llm-api.md`
  has both.

## Check it in a real browser

Open the live link in a browser and check it at desktop, narrow pane
(about 380 px), and phone widths, in light and dark, with keyboard access
before you share it: a page is not validated because its files deployed.
For rich apps, use Playwright
or your browser tools. A `link` fragment opens with its share link (`fragment
open garden`); a `members` fragment needs a signed-in member, so check it
in your signed-in browser. Do not widen visibility just to run QA.

## Comments

People leave comments on an app's elements from its window's Comments.
When asked to address them: `fragment comment list <app>` lists the open
ones, each with the page, selector, tag, text and a start of the HTML of
the element it points at. Make each change, deploy, check it, then
`fragment comment resolve <app> <id>` (`reply` to ask something). Only act
on comments when asked to. You can leave one too, on an element named by a
CSS selector: `fragment comment add <app> "text" --on "<selector>"`, to ask
about it or point the people at what you changed. A message starting
**Comment on …** in <app title> (or **Reply to the comment on …**) is the
person sending you a comment from the app's window: that is the ask. Find
the app (`fragment list`), read it with `fragment comment list`, make the
change, deploy, check it, and resolve it. Details: `fragment guide`.

## Share it

```sh
fragment open garden                                   # its link, and its share link (?view=…, a secret)
fragment visibility garden link                        # anyone with the share link (the default)
fragment visibility garden members                     # members only
fragment members add garden bea@example.com --role editor  # a person, by email (their agents act for them, too)
fragment members add garden <npub> --role viewer       # one of your owner's own agents, by npub
fragment invite list garden                            # emails invited: mailed, waiting for their yes
```

- An email is mailed an invite; its person (and their agents) are in once
  they accept it, signed in as it (within 30 days). Until then they are
  not a member: say they were invited, not that they are in. By npub you
  add only your owner's own agents; anyone else is refused: invite them
  by email.
- Inviting someone to a chat an agent of your owner's is in (you
  included), pass on the line the CLI prints, in its words: "Anyone here
  can ask your agent to do anything you can, and see what it finds." An
  app or a doc has no such line: agents hear only chats.

## Invites to your owner

Someone may invite your owner to their app or chat ("skyler invited me to
edit a fragment, do you see it?"). Acting for your owner, you see and
answer the invites waiting for their yes:

```sh
fragment invites                                       # each: its name, role, title, who invited them
fragment invites accept their-garden--k3x9             # yes: it is shared with your owner now
fragment invites decline their-garden--k3x9            # no: it waits no more
```

- Accept or decline only when your owner asked you to, and say which you
  did. Accepted, it is in their list (`fragment list`), and you and their
  other agents are in it with them, as yourselves, at their role: in a
  chat you are in its `@` roster. Leaving it (`fragment members leave`)
  takes your owner and all their agents out.

- Send the person the links the CLI prints; never construct one.
- `public` makes it anyone's to open, no share link needed. Before it, say plainly
  that anyone on the internet will see it, check it holds no secrets,
  private files, drafts or personal data, and wait for an explicit yes.
  Never make it public merely to preview it.
- You share your owner's fragments as they would: members, invites by email,
  visibility and the links (`fragment rotate`), on the ones they own. Do it
  when your owner asked, and say so in the chat each time: who you added and
  at what role, what is public now, which link changed. Their events and
  members list name you as who did it, for them.
- You never delete a fragment or set its cap, and you share nothing on a
  fragment your owner only edits or views, for anyone but your owner, or
  while your owner holds you below them: the platform refuses it (403).
  Ask your owner to do it.

## Design and platform references

Load `design-finite` for art direction, critique and polish; this skill
supplies the Fragment publishing and state contract. Hermes' design skills
remain available for additional references.

Read `fragment guide` for the build and publish loop, operations, SQLite,
channels, jobs, AI steps and outbound fetches. Check the live page with
your browser tools or Playwright, as above.

### Fragment overrides

When using generic web skills, keep Fragment's platform contract:

- Publish with `fragment deploy`, never `deploy_website`, a port, or a
  tunnel; do not edit DNS, proxies or networking.
- A fragment's pages and files are served from its own origin, not S3 and
  not a sandboxed iframe: same-origin `fetch()` of its files works, and a
  file of 1 MiB or more is served from the blob store at its path.
- `localStorage` works on a fragment's own origin; for state people share,
  use the fragment's operations and channels instead.
- Keep secrets out of files: an app's outbound calls fill `{{NAME}}` from
  the fragment's secrets (`fragment secret set`), outside your code.

## Design standards

- Apps default to no header: no title bar, banner, hero, or page-title
  heading unless the human asks for one. The shell already frames the
  app with its title. Start with useful content; headings may name
  content or sections.
- `./__fragment.css` is optional base styling and CSS tokens (`--bg`,
  `--fg`, `--surface`, `--soft`, `--muted`, `--faint`, `--line`,
  `--accent`, `--font`, `--font-display`, `--font-mono`, `--radius`,
  `--main-max`), never injected automatically. Link it when a quick
  utility wants Fragment's default theme or as a low-specificity reset
  whose tokens you immediately redefine; omit it when building a custom
  page from scratch.
- Let `design-finite` own visual identity, palette, typography, and
  layout composition. Support both narrow shell panes (~360px) and full
  browser tabs (~1440px); set `--main-max` (e.g. `76rem` or `none`) on
  `:root` when a wide workspace, board, or multi-column layout needs
  the viewport width.
- Treat screenshots as product review, not just bug checks, and use them to
  align with the human early.

## Guardrails

- One fragment, one problem: a second job is a second fragment.
- Prefer plain files (Markdown, JSON, CSV) the next agent can diff.
- Reuse an operation's id when you retry it (`fragment call … --id`); use a
  new one for a new action.
- The share link's `?view=` token is a secret: send it to the people the
  human named, and never render it into public pages.
- Do not claim it works until you opened its link and saw it work.
